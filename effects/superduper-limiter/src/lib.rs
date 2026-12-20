//! SuperDuper Limiter — lookahead brickwall with true-peak detection.
//!
//! Algorithm:
//!   1. Boost the input by `gain_db` (input drive).
//!   2. Take the per-sample max(|L|, |R|) — stereo-linked detector.
//!   3. Detect inter-sample peaks via 4× FIR upsampling of the detector
//!      only (the audio itself stays at native rate — cheap).
//!   4. Ask for gain per sample from the true-peak reading, take the MINIMUM
//!      over a 64-sample lookahead window, smooth with two box filters
//!      (a triangular window) — a smooth curve adds no wideband content.
//!   5. Exponential release only lengthens recovery; attack is the window.
//!   6. Delay the signal by the fixed LIM_DELAY and apply the curve.
//!   7. Sample clamp at the ceiling as a last-resort safety.
//!
//! See: FabFilter Pro-L docs (true-peak limiting), iZotope true-peak intro,
//! and the discussion of sigmoid release shaping on KVR.

#![allow(clippy::missing_safety_doc)]

pub mod gui;
pub mod presets;

use atomic_float::AtomicF32;
use clack_common::utils::ClapId;
use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
    PluginAudioPortsImpl,
};
use clack_extensions::params::{
    ParamDisplayWriter, ParamInfoWriter, PluginAudioProcessorParams, PluginMainThreadParams,
    PluginParams,
};
use clack_extensions::state::PluginState;

use clack_plugin::plugin::features::*;
use clack_plugin::prelude::*;
use std::ffi::CStr;
use std::sync::atomic::Ordering;
use superduper_dsp_sdk::clap_helpers::ParamDef;
use superduper_dsp_sdk::{build_date, build_num, plugin_display_name, version_string};
use superduper_synth_core::dsp_blocks::{DelayLine, SmoothedParam};

// ---------------------------------------------------------------------------
// Logging
// ---------------------------------------------------------------------------

fn init_logging() { superduper_dsp_sdk::log::init("limiter"); }
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Params
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    // Input drive (boost-into-limiter, makes ratio implicit).
    ParamDef { id: 0, name: b"Input",     min: -12.0, max: 24.0,  default: 0.0,  unit: "dB" },
    // Output ceiling — actual limit, almost always -0.1 to -1.0 dBTP.
    ParamDef { id: 1, name: b"Ceiling",   min: -6.0,  max: 0.0,   default: -0.3, unit: "dB" },
    // Release time of the smoothing envelope.
    ParamDef { id: 2, name: b"Release",   min: 1.0,   max: 500.0, default: 50.0, unit: "ms" },
    // INERT since the smoothed-gain engine (2026-09-20): the delay is the
    // fixed LIM_DELAY and moving the signal by this knob would misalign gain
    // and audio. Kept only because CLAP param ids are frozen (lesson 10);
    // not drawn in the GUI, not set by presets.
    ParamDef { id: 3, name: b"Lookahead", min: 0.5,   max: 10.0,  default: 3.0,  unit: "ms" },
    // 0 = off, 1 = 4× true-peak detector
    ParamDef { id: 4, name: b"True Peak", min: 0.0,   max: 1.0,   default: 1.0,  unit: ""   },
    // 0 = off, 1 = TPDF dither at the ceiling (±0.5 LSB @ 16-bit
    // equivalent). Apply *after* the ceiling clip so the dither sits
    // at the actual output target and the host's bit-depth reduction
    // gets a properly randomised quantisation error.
    ParamDef { id: 5, name: b"Dither",    min: 0.0,   max: 1.0,   default: 0.0,  unit: ""   },
];

/// Params that are discrete: enums, booleans, the preset selector. Declared to
/// the host with IS_STEPPED so it quantises automation instead of sweeping
/// through the intermediate values — a ramp across a preset selector otherwise
/// recalls every kit between the two endpoints.
const STEPPED_PARAMS: &[u32] = &[4, 5];

pub const P_INPUT: usize = 0;
pub const P_CEILING: usize = 1;
pub const P_RELEASE: usize = 2;
pub const P_LOOKAHEAD: usize = 3;
pub const P_TRUE_PEAK: usize = 4;
pub const P_DITHER: usize = 5;

// ---------------------------------------------------------------------------
// Shared params + GR atom for the meter
// ---------------------------------------------------------------------------

pub type SharedParams = std::sync::Arc<SharedParamsInner>;

pub struct SharedParamsInner {
    pub params: [AtomicF32; PARAMS.len()],
    pub bypass: std::sync::atomic::AtomicBool,
    pub ab_snapshot: superduper_synth_core::gui::AbSnapshot,
    pub scope: superduper_synth_core::gui::LiveScope,
    pub dirty_params: [std::sync::atomic::AtomicBool; PARAMS.len()],
    pub gesture_begin: [std::sync::atomic::AtomicBool; PARAMS.len()],
    pub gesture_end: [std::sync::atomic::AtomicBool; PARAMS.len()],
    /// Currently-selected preset index — persisted via simple_state
    /// so the dropdown survives project reopens.
    pub active_preset: std::sync::atomic::AtomicU32,
    pub gain_reduction_db: AtomicF32,
    /// Distance in dB between the most recent output peak and the
    /// ceiling. Positive = headroom remaining; near zero = brickwall
    /// is engaged. Updated each block, read by the GUI for a meter.
    pub headroom_db: AtomicF32,
    /// Reported to the host via CLAP latency extension for PDC. Fixed at
    /// LIM_DELAY (detector group delay + gain window) — the engine delay is
    /// constant, so PDC never moves.
    pub latency_samples: std::sync::atomic::AtomicU32,
    /// BS.1770 meters on the OUTPUT — a mastering limiter is where "am I at
    /// target" gets asked, and this session answered it with offline scripts
    /// all day. Published every 100 ms block.
    pub lufs_short_term: AtomicF32,
    pub lufs_integrated: AtomicF32,
    pub true_peak_dbtp: AtomicF32,
    /// GUI sets it, the processor swaps it false and resets the integrated
    /// measurement + true-peak hold.
    pub meter_reset: std::sync::atomic::AtomicBool,
}

pub struct PluginShared { pub inner: SharedParams }

impl PluginShared {
    pub fn new() -> Self {
        Self {
            inner: std::sync::Arc::new(SharedParamsInner {
                params: std::array::from_fn(|i| AtomicF32::new(PARAMS[i].default as f32)),
                bypass: std::sync::atomic::AtomicBool::new(false),
                dirty_params: std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)),
                gesture_begin: std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)),
                gesture_end: std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)),
                active_preset: std::sync::atomic::AtomicU32::new(0),
                ab_snapshot: superduper_synth_core::gui::AbSnapshot::new(PARAMS.len()),
                scope: superduper_synth_core::gui::LiveScope::new(4096),
                gain_reduction_db: AtomicF32::new(0.0),
                headroom_db: AtomicF32::new(0.3),
                latency_samples: std::sync::atomic::AtomicU32::new(0),
                lufs_short_term: AtomicF32::new(-100.0),
                lufs_integrated: AtomicF32::new(-100.0),
                true_peak_dbtp: AtomicF32::new(f32::NEG_INFINITY),
                meter_reset: std::sync::atomic::AtomicBool::new(false),
            }),
        }
    }
    pub fn shared_handle(&self) -> SharedParams { std::sync::Arc::clone(&self.inner) }
}

impl Default for PluginShared { fn default() -> Self { Self::new() } }
impl std::ops::Deref for PluginShared {
    type Target = SharedParamsInner;
    fn deref(&self) -> &SharedParamsInner { &self.inner }
}
superduper_synth_core::impl_shared_host!(SharedParamsInner);
impl<'a> clack_plugin::plugin::PluginShared<'a> for PluginShared {}

// ---------------------------------------------------------------------------
// 4× FIR upsampler — stencil for inter-sample peak detection.
//
// The old half-phase grid missed raw samples and under-read bright attacks.
// Check the raw sample plus quarter phases at both 0.92 Nyquist (meter
// bandwidth) and full bandwidth. Either interpolation can peak higher.
// Generated with python3 scripts/gen_os_coefs.py 24.
const OS_TAPS_PER_PHASE: usize = 24;
const OS_COEFS: [[f32; OS_TAPS_PER_PHASE]; 6] = [
    [0.00001630, -0.00026617, 0.00025891, 0.00096937, -0.00454897, 0.01163299, -0.02330300, 0.04063813, -0.06521264, 0.10094469, -0.16232606, 0.34767819, 0.84117164, -0.11254873, 0.02826262, 0.00255262, -0.01506979, 0.01844370, -0.01682995, 0.01282263, -0.00823392, 0.00426805, -0.00156284, 0.00024222],
    [0.00011469, -0.00101121, 0.00252397, -0.00392571, 0.00404856, -0.00133693, -0.00613077, 0.02082408, -0.04663620, 0.09237504, -0.18981753, 0.62897200, 0.62897200, -0.18981753, 0.09237504, -0.04663620, 0.02082408, -0.00613077, -0.00133693, 0.00404856, -0.00392571, 0.00252397, -0.00101121, 0.00011469],
    [0.00024222, -0.00156284, 0.00426805, -0.00823392, 0.01282263, -0.01682995, 0.01844370, -0.01506979, 0.00255262, 0.02826262, -0.11254873, 0.84117164, 0.34767819, -0.16232606, 0.10094469, -0.06521264, 0.04063813, -0.02330300, 0.01163299, -0.00454897, 0.00096937, 0.00025891, -0.00026617, 0.00001630],
    [-0.00017869, 0.00066337, -0.00165962, 0.00344839, -0.00639157, 0.01095994, -0.01780772, 0.02797097, -0.04342463, 0.06890437, -0.12002413, 0.29635467, 0.89913053, -0.17384417, 0.08919225, -0.05438800, 0.03484433, -0.02238456, 0.01404690, -0.00843744, 0.00474934, -0.00243441, 0.00108171, -0.00037184],
    [-0.00037418, 0.00120883, -0.00285662, 0.00574152, -0.01040856, 0.01757437, -0.02826172, 0.04415972, -0.06866334, 0.11047900, -0.20171923, 0.63312020, 0.63312020, -0.20171923, 0.11047900, -0.06866334, 0.04415972, -0.02826172, 0.01757437, -0.01040856, 0.00574152, -0.00285662, 0.00120883, -0.00037418],
    [-0.00037184, 0.00108171, -0.00243441, 0.00474934, -0.00843744, 0.01404690, -0.02238456, 0.03484433, -0.05438800, 0.08919225, -0.17384417, 0.89913053, 0.29635467, -0.12002413, 0.06890437, -0.04342463, 0.02797097, -0.01780772, 0.01095994, -0.00639157, 0.00344839, -0.00165962, 0.00066337, -0.00017869],
];

// ---------------------------------------------------------------------------
// Smoothed gain limiter.
//
// Hard-clipping in an oversampled domain does NOT hold a true-peak ceiling:
// the clip generates wideband harmonics, the decimation filter removes them,
// and the reconstructed waveform overshoots. Measured here: clipping at -6.0
// dBFS gave -4.64 dBTP, and three iterations only reached -5.33.
//
// What does hold it: ask for a gain per sample from the true-peak reading,
// take the MINIMUM over a lookahead window so the gain is already down before
// the peak arrives, then smooth that curve with two box filters (a triangular
// window). A smooth gain generates no wideband content of its own, so the
// output peak is the input peak times the gain. Modelled overshoot: +0.05 dB.
// ---------------------------------------------------------------------------

/// Lookahead window for the gain minimum, in samples. 64 at 48 kHz is 1.3 ms —
/// the model shows 32 is already enough, longer only softens the curve.
const LIM_WIN: usize = 64;
const LIM_HALF: usize = LIM_WIN / 2;
/// The three fractional phases span samples DET_DELAY and DET_DELAY + 1 back.
const DET_DELAY: usize = (OS_TAPS_PER_PHASE - 1) / 2;
/// A request holds the minimum for steps 0..=63. Both 32-point averages
/// therefore fully include it at steps 62 and 63, one per bracketing sample.
const LIM_DELAY: usize = DET_DELAY + LIM_WIN - 1;
/// DelayLine advances its cursor on write, so read_int(1) returns the sample just written.
const READ_AFTER_WRITE: usize = LIM_DELAY + 1;

struct GainSmoother {
    req: [f32; LIM_WIN],
    sub_min: [f32; LIM_WIN / 16],
    w: usize,
    b1: [f32; LIM_HALF],
    b1w: usize,
    b1sum: f64,
    b2: [f32; LIM_HALF],
    b2w: usize,
    b2sum: f64,
}

impl Default for GainSmoother {
    fn default() -> Self {
        Self {
            req: [1.0; LIM_WIN],
            sub_min: [1.0; LIM_WIN / 16],
            w: 0,
            b1: [1.0; LIM_HALF], b1w: 0, b1sum: LIM_HALF as f64,
            b2: [1.0; LIM_HALF], b2w: 0, b2sum: LIM_HALF as f64,
        }
    }
}

impl GainSmoother {
    /// Push the gain this sample asks for, return the smoothed gain to apply.
    #[inline]
    fn step(&mut self, requested: f32) -> f32 {
        self.req[self.w] = requested;
        // Hierarchical minimum: refresh only the 16-sample sub-block the new
        // value landed in, then take min of the four sub-minima. ~5 compares
        // amortized against the old 64-long serial minss chain (which LLVM
        // cannot vectorize on f32 without fast-math).
        let blk = self.w / 16;
        let base = blk * 16;
        let mut bm = f32::MAX;
        for v in &self.req[base..base + 16] {
            if *v < bm { bm = *v; }
        }
        self.sub_min[blk] = bm;
        self.w = (self.w + 1) % LIM_WIN;
        let mut m = f32::MAX;
        for v in &self.sub_min {
            if *v < m { m = *v; }
        }
        // Accumulate in f64 so rounding error cannot build up over a long session.
        self.b1sum += m as f64 - self.b1[self.b1w] as f64;
        self.b1[self.b1w] = m;
        self.b1w = (self.b1w + 1) % LIM_HALF;
        let s1 = (self.b1sum / LIM_HALF as f64) as f32;
        self.b2sum += s1 as f64 - self.b2[self.b2w] as f64;
        self.b2[self.b2w] = s1;
        self.b2w = (self.b2w + 1) % LIM_HALF;
        (self.b2sum / LIM_HALF as f64) as f32
    }
}

struct Upsampler4x {
    history: [f32; OS_TAPS_PER_PHASE],
    write: usize,
}

impl Default for Upsampler4x {
    fn default() -> Self {
        Self { history: [0.0; OS_TAPS_PER_PHASE], write: 0 }
    }
}

impl Upsampler4x {
    /// Push one sample, return the peak of the 4 upsampled outputs.
    /// We don't need the full upsampled signal — only the inter-sample peak.
    #[inline]
    fn peak(&mut self, x: f32) -> f32 {
        self.history[self.write] = x;
        let len = self.history.len();
        let w = self.write;
        let mut max = 0.0_f32;
        for phase in OS_COEFS.iter() {
            let mut acc = 0.0_f32;
            for (i, c) in phase.iter().enumerate() {
                let idx = (w + len - i) % len;
                acc += c * self.history[idx];
            }
            let mag = acc.abs();
            if mag > max { max = mag; }
        }
        self.write = (self.write + 1) % len;
        // The first three phases match the meter's Hann interpolator.
        // Keep 0.1 dB for gain variation across the reconstruction window.
        let raw = self.history[(w + len - DET_DELAY) % len].abs();
        raw.max(max * 1.011_579_5)
    }
}

// ---------------------------------------------------------------------------
// Audio processor
// ---------------------------------------------------------------------------

pub struct PluginMainThread<'a> {
    track_watch: superduper_synth_core::gui::TrackInfoWatch<'a>,
    shared: &'a PluginShared,
    gui_handle: Option<baseview::WindowHandle>,
    gui_resize: gui::ResizeBridge,
}
impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    look_l: DelayLine,
    look_r: DelayLine,
    /// Asymmetric envelope: instant attack via lookahead, smoothed release
    /// drives the actual gain coefficient toward 1.0 between peaks.
    gain_env: f32,
    upsampler_l: Upsampler4x,
    upsampler_r: Upsampler4x,
    /// Smoothed limiter gain: requested per-sample from the true-peak
    /// reading, min over LIM_WIN, then two box filters. One instance —
    /// channels share a single gain so the image never tilts.
    smooth_gain: GainSmoother,
    loudness: superduper_synth_core::loudness::LoudnessMeter,
    out_tp: superduper_synth_core::loudness::TruePeakDetector,
    smooth_input: SmoothedParam,
    meter_smooth: f32,
    /// Two xorshift32 seeds for TPDF dither. Two independent uniform
    /// streams summed give a triangular probability density — the
    /// statistical floor that decorrelates quantisation noise from
    /// signal at the output bit-depth.
    dither_rng_a: u32,
    dither_rng_b: u32,
    sample_rate: f32,
}

fn apply_param_events(shared: &PluginShared, events: &InputEvents) {
    superduper_dsp_sdk::clap_helpers::apply_param_events(&shared.params, events);
}

impl PluginAudioProcessor<'_> {
    /// Bypass: dry out, LIM_DELAY late like the active path, every stage
    /// fed so nothing is stale on un-bypass.
    fn bypass_block(&mut self, l_read: &[f32], l_write: &mut [f32], r: Option<(&[f32], &mut [f32])>) {
        for (i, o) in l_read.iter().zip(l_write.iter_mut()) {
            let x = if i.is_finite() { *i } else { 0.0 };
            self.upsampler_l.peak(x);
            self.look_l.write(x);
            *o = self.look_l.read_int(READ_AFTER_WRITE);
        }
        if let Some((r_read, r_write)) = r {
            for (i, o) in r_read.iter().zip(r_write.iter_mut()) {
                let x = if i.is_finite() { *i } else { 0.0 };
                self.upsampler_r.peak(x);
                self.look_r.write(x);
                *o = self.look_r.read_int(READ_AFTER_WRITE);
            }
        }
        for _ in 0..l_read.len() {
            self.smooth_gain.step(1.0);
        }
        self.gain_env = 1.0;
    }

    /// One TPDF dither sample: two independent xorshift32 uniforms summed.
    #[inline]
    fn tpdf(&mut self) -> f32 {
        let mut a = self.dither_rng_a; a ^= a << 13; a ^= a >> 17; a ^= a << 5; self.dither_rng_a = a;
        let mut b = self.dither_rng_b; b ^= b << 13; b ^= b >> 17; b ^= b << 5; self.dither_rng_b = b;
        (a as f32) / (u32::MAX as f32) + (b as f32) / (u32::MAX as f32) - 1.0
    }
}

impl<'a> clack_plugin::plugin::PluginAudioProcessor<'a, PluginShared, PluginMainThread<'a>>
    for PluginAudioProcessor<'a>
{
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        _main_thread: &mut PluginMainThread<'a>,
        shared: &'a PluginShared,
        audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        shared.scope.set_sample_rate(audio_config.sample_rate as f32);
        let sr = audio_config.sample_rate as f32;
        slog!("activate sr={}", sr);
        // The engine delay is the fixed LIM_DELAY; DelayLine::new applies its
        // own power-of-two/1024 floor, so no local rounding needed.
        let cap = LIM_DELAY + 4;

        // The engine delay is fixed: detector group delay plus the gain
        // window (LIM_DELAY), independent of the (inert) Lookahead knob.
        // Report exactly that — the old worst-case 10 ms figure made PDC
        // hosts shift this track ~411 samples early against everything else.
        shared
            .latency_samples
            .store(LIM_DELAY as u32, Ordering::Relaxed);

        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
        Ok(Self {
            shared,
            look_l: DelayLine::new(cap),
            look_r: DelayLine::new(cap),
            gain_env: 1.0,
            dither_rng_a: 0x1234_5678,
            dither_rng_b: 0xABCD_EF01,
            upsampler_l: Upsampler4x::default(),
            upsampler_r: Upsampler4x::default(),
            smooth_gain: GainSmoother::default(),
            loudness: superduper_synth_core::loudness::LoudnessMeter::new(sr),
            out_tp: superduper_synth_core::loudness::TruePeakDetector::new(),
            smooth_input: SmoothedParam::new(load(P_INPUT)),
            meter_smooth: 0.0,
            sample_rate: sr,
        })
    }

    fn process(
        &mut self,
        process: Process,
        mut audio: Audio,
        mut events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        // Events, dirty/gesture flags, bypass (which still feeds the bus
        // scope) and the port walk live in synth-core::effect.
        let shared = self.shared;
        let _denormals = superduper_synth_core::effect::begin_events(&**shared, &process, &mut events);
        let bypassed = shared.bypass.load(Ordering::Relaxed);
        let sr = self.sample_rate;

        let input_target = shared.params[P_INPUT].load(Ordering::Relaxed);
        let ceiling_db = self.shared.params[P_CEILING].load(Ordering::Relaxed);
        let release_target = self.shared.params[P_RELEASE].load(Ordering::Relaxed);
        // Release coefficient once per block — `exp()` per sample was ~1.5 M
        // cycles/s spent recomputing a block-constant (the meter's own decay
        // three screens down always did it this way).
        let release_coef = (-1.0 / (release_target.max(1.0) * 0.001 * sr)).exp();
        let true_peak_on = self.shared.params[P_TRUE_PEAK].load(Ordering::Relaxed) > 0.5;
        let dither_on = self.shared.params[P_DITHER].load(Ordering::Relaxed) >= 0.5;
        // TPDF dither = sum of two uniform RVs; LSB at 16-bit is
        // 1/32768 of full scale. ±0.5 LSB → amplitude 1/65536.
        let dither_amp = if dither_on { 1.0 / 65536.0 } else { 0.0 };

        let ceiling_lin = 10f32.powf(ceiling_db / 20.0);
        let mut max_gr_db: f32 = 0.0;
        if self.shared.meter_reset.swap(false, Ordering::Relaxed) {
            self.loudness.reset();
            self.out_tp.reset();
        }
        let mut meter_rolled = false;

        // Bypassed: the dry signal still goes through the LIM_DELAY lines so
        // bypass never moves PDC, and the detector / window are fed unity so
        // un-bypass starts clean (review 2026-12-02); the meter reads 0.
        if bypassed {
            shared.gain_reduction_db.store(0.0, Ordering::Relaxed);
        }
        superduper_synth_core::effect::run_ports_with(&**shared, &mut audio, |bypassed, l_read, l_write, r| {
            if bypassed {
                self.bypass_block(l_read, l_write, r);
                return;
            }
            let Some((r_read, r_write)) = r else {
                // Mono — same engine, single-channel meters (process_mono
                // exists because feeding x,x paid two identical convolutions).
                let n = l_read.len();
                for i in 0..n {
                    let input_db = self.smooth_input.step(input_target, sr);
                    let input_lin = 10f32.powf(input_db / 20.0);

                    let x = l_read[i] * input_lin;
                    // Upsampler always fed, so toggling True Peak on finds warm history.
                    let tp = self.upsampler_l.peak(x);
                    let peak = if true_peak_on { tp } else { self.look_l.read_int(DET_DELAY).abs() };
                    let requested = if peak > ceiling_lin { ceiling_lin / peak } else { 1.0 };
                    let req = self.smooth_gain.step(requested);
                    // Release only lengthens the recovery; the window handles attack.
                    self.gain_env = if req > self.gain_env {
                        req + (self.gain_env - req) * release_coef
                    } else {
                        req
                    };
                    let g = self.gain_env;
                    // The gain curve belongs to the sample LIM_DELAY back —
                    // detector group delay plus the minimum window. (Lookahead
                    // knob is inert: moving the signal by it would misalign
                    // gain and audio.)
                    self.look_l.write(x);
                    let delayed = self.look_l.read_int(READ_AFTER_WRITE);
                    let mut out = (delayed * g).max(-ceiling_lin).min(ceiling_lin);
                    if dither_amp > 0.0 {
                        out = (out + self.tpdf() * dither_amp).max(-ceiling_lin).min(ceiling_lin);
                    }
                    l_write[i] = out;
                    self.out_tp.process_mono(out);
                    meter_rolled |= self.loudness.process_mono(out);

                    let gr_db = 20.0 * g.max(1e-9).log10();
                    if gr_db < max_gr_db { max_gr_db = gr_db; }
                }
                return;
            };

            let n = l_read.len().min(r_read.len());
            for i in 0..n {
                let input_db = self.smooth_input.step(input_target, sr);
                let input_lin = 10f32.powf(input_db / 20.0);

                let xl = l_read[i] * input_lin;
                let xr = r_read[i] * input_lin;

                // Upsamplers always fed, so toggling True Peak on finds warm history.
                let (tp_l, tp_r) = (self.upsampler_l.peak(xl), self.upsampler_r.peak(xr));
                let peak_l = if true_peak_on { tp_l } else { self.look_l.read_int(DET_DELAY).abs() };
                let peak_r = if true_peak_on { tp_r } else { self.look_r.read_int(DET_DELAY).abs() };
                let peak = peak_l.max(peak_r);

                let requested = if peak > ceiling_lin { ceiling_lin / peak } else { 1.0 };
                let req = self.smooth_gain.step(requested);
                self.gain_env = if req > self.gain_env {
                    req + (self.gain_env - req) * release_coef
                } else {
                    req
                };
                let g = self.gain_env;

                // The gain curve belongs to the sample LIM_DELAY back —
                // detector group delay plus the minimum window. (Lookahead
                // knob is inert: moving the signal by it would misalign gain
                // and audio.)
                self.look_l.write(xl);
                self.look_r.write(xr);
                let delayed_l = self.look_l.read_int(READ_AFTER_WRITE);
                let delayed_r = self.look_r.read_int(READ_AFTER_WRITE);
                let mut out_l = (delayed_l * g).max(-ceiling_lin).min(ceiling_lin);
                let mut out_r = (delayed_r * g).max(-ceiling_lin).min(ceiling_lin);
                if dither_amp > 0.0 {
                    let d = self.tpdf() * dither_amp;
                    out_l = (out_l + d).max(-ceiling_lin).min(ceiling_lin);
                    out_r = (out_r + d).max(-ceiling_lin).min(ceiling_lin);
                }
                l_write[i] = out_l;
                r_write[i] = out_r;
                self.out_tp.process_stereo(out_l, out_r);
                meter_rolled |= self.loudness.process_stereo(out_l, out_r);
                let gr_db = 20.0 * g.max(1e-9).log10();
                if gr_db < max_gr_db { max_gr_db = gr_db; }
            }        })?;

        // Meter smoothing — show the strongest GR with 150 ms decay.
        let release_coef = (-1.0 / (0.15 * sr)).exp();
        if max_gr_db < self.meter_smooth {
            self.meter_smooth = max_gr_db;
        } else {
            self.meter_smooth = max_gr_db + (self.meter_smooth - max_gr_db) * release_coef;
        }
        self.shared
            .gain_reduction_db
            .store(self.meter_smooth, Ordering::Relaxed);
        if meter_rolled {
            self.shared.lufs_short_term.store(self.loudness.short_term_lufs(), Ordering::Relaxed);
            self.shared.lufs_integrated.store(self.loudness.integrated_lufs(), Ordering::Relaxed);
            self.shared.true_peak_dbtp.store(self.out_tp.dbtp(), Ordering::Relaxed);
        }
        // Headroom = ceiling - (ceiling × gain_env). With the limiter
        // engaged the ratio collapses to ceiling × 1 = ceiling and
        // headroom → 0. When idle gain_env = 1 → effectively no
        // limiting → headroom = ceiling - input_peak. We approximate
        // it from the smoothed GR meter: headroom ≈ -(GR_db) since
        // the ceiling clip caps output magnitude.
        let headroom = (-self.meter_smooth).max(0.0);
        self.shared.headroom_db.store(headroom, Ordering::Relaxed);

        Ok(ProcessStatus::Continue)
    }
}

// ---------------------------------------------------------------------------
// CLAP extensions (same shape as the other effects)
// ---------------------------------------------------------------------------

impl PluginAudioPortsImpl for PluginMainThread<'_> {
    fn count(&mut self, _is_input: bool) -> u32 { 1 }
    fn get(&mut self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        if index != 0 { return; }
        writer.set(&AudioPortInfo {
            id: ClapId::new(0),
            name: if is_input { b"Input" } else { b"Output" },
            channel_count: 2,
            flags: AudioPortFlags::IS_MAIN,
            port_type: Some(AudioPortType::STEREO),
            // No in-place — see the note in the sibling plugins: it existed
            // only to let split_io alias one buffer as both input and output.
            in_place_pair: None,
        });
    }
}

impl PluginMainThread<'_> {
    /// What a parameter value reads as — the one place for it, so the host's
    /// text entry (`text_to_value`) accepts exactly what the display shows.
    fn display_text<W: core::fmt::Write>(&mut self, id: ClapId, v: f64, w: &mut W) -> core::fmt::Result {
        let pid = id.get() as usize;
        if pid == P_TRUE_PEAK || pid == P_DITHER {
            return write!(w, "{}", if v >= 0.5 { "On" } else { "Off" });
        }
        ParamDef::write_display(PARAMS, id, v, w)
    }
}

impl PluginMainThreadParams for PluginMainThread<'_> {
    fn count(&mut self) -> u32 { PARAMS.len() as u32 }
    fn get_info(&mut self, idx: u32, info: &mut ParamInfoWriter) {
        ParamDef::write_info_stepped(PARAMS, idx, info, STEPPED_PARAMS);
    }
    fn get_value(&mut self, id: ClapId) -> Option<f64> {
        let i = id.get() as usize;
        self.shared.params.get(i).map(|a| a.load(Ordering::Relaxed) as f64)
    }
    fn value_to_text(&mut self, id: ClapId, v: f64, w: &mut ParamDisplayWriter) -> core::fmt::Result {
        self.display_text(id, v, w)
    }
    fn text_to_value(&mut self, id: ClapId, t: &CStr) -> Option<f64> {
        superduper_dsp_sdk::clap_helpers::ParamDef::text_to_value_by_display(PARAMS, id, t, |v, s| self.display_text(id, v, s))
    }
    fn flush(&mut self, ev: &InputEvents, _out: &mut OutputEvents) {
        apply_param_events(self.shared, ev);
    }
}

impl PluginAudioProcessorParams for PluginAudioProcessor<'_> {
    fn flush(&mut self, ev: &InputEvents, _out: &mut OutputEvents) {
        apply_param_events(self.shared, ev);
    }
}

// ---------------------------------------------------------------------------
// CLAP state — params + bypass through the shared SDK helper. Without this
// REAPER drops everything when saving the project / FX chain preset.
// ---------------------------------------------------------------------------

superduper_dsp_sdk::simple_state_impl!(PluginMainThread<'_>);


use clack_extensions::gui::{
    AspectRatioStrategy, GuiApiType, GuiConfiguration, GuiResizeHints, GuiSize, PluginGuiImpl,
    Window as ClapGuiWindow,
};
use std::sync::atomic::Ordering as AtomicOrdering;

impl PluginGuiImpl for PluginMainThread<'_> {
    fn is_api_supported(&mut self, c: GuiConfiguration) -> bool {
        if c.is_floating { return false; }
        c.api_type == GuiApiType::COCOA
            || c.api_type == GuiApiType::WIN32
            || c.api_type == GuiApiType::X11
    }
    fn get_preferred_api(&mut self) -> Option<GuiConfiguration<'_>> {
        let api_type = if cfg!(target_os = "macos") { GuiApiType::COCOA }
            else if cfg!(target_os = "windows") { GuiApiType::WIN32 }
            else { GuiApiType::X11 };
        Some(GuiConfiguration { api_type, is_floating: false })
    }
    fn create(&mut self, _: GuiConfiguration) -> Result<(), PluginError> { slog!("gui::create"); Ok(()) }
    fn destroy(&mut self) { slog!("gui::destroy"); self.gui_handle = None; }
    fn set_scale(&mut self, _: f64) -> Result<(), PluginError> { Ok(()) }
    fn get_size(&mut self) -> Option<GuiSize> {
        Some(GuiSize {
            width: self.gui_resize.0.load(AtomicOrdering::Relaxed),
            height: self.gui_resize.1.load(AtomicOrdering::Relaxed),
        })
    }
    fn can_resize(&mut self) -> bool { true }
    fn get_resize_hints(&mut self) -> Option<GuiResizeHints> {
        Some(GuiResizeHints {
            can_resize_horizontally: true,
            can_resize_vertically: true,
            strategy: AspectRatioStrategy::Disregard,
        })
    }
    fn adjust_size(&mut self, s: GuiSize) -> Option<GuiSize> {
        Some(GuiSize {
            width: s.width.clamp(gui::MIN_WIDTH, gui::MAX_WIDTH),
            height: s.height.clamp(gui::MIN_HEIGHT, gui::MAX_HEIGHT),
        })
    }
    fn set_size(&mut self, s: GuiSize) -> Result<(), PluginError> {
        let w = s.width.clamp(gui::MIN_WIDTH, gui::MAX_WIDTH);
        let h = s.height.clamp(gui::MIN_HEIGHT, gui::MAX_HEIGHT);
        self.gui_resize.0.store(w, AtomicOrdering::Relaxed);
        self.gui_resize.1.store(h, AtomicOrdering::Relaxed);
        Ok(())
    }
    fn set_parent(&mut self, window: ClapGuiWindow) -> Result<(), PluginError> {
        slog!("gui::set_parent");
        let handle = gui::open_window(&window, self.shared.shared_handle(), self.gui_resize.clone());
        self.gui_handle = Some(handle);
        Ok(())
    }
    fn set_transient(&mut self, _: ClapGuiWindow) -> Result<(), PluginError> { Ok(()) }
    fn show(&mut self) -> Result<(), PluginError> { Ok(()) }
    fn hide(&mut self) -> Result<(), PluginError> { Ok(()) }
}

// ---------------------------------------------------------------------------
// Factory
// ---------------------------------------------------------------------------

pub struct SuperDuperLimiter;

impl Plugin for SuperDuperLimiter {
    type AudioProcessor<'a> = PluginAudioProcessor<'a>;
    type Shared<'a> = PluginShared;
    type MainThread<'a> = PluginMainThread<'a>;
    fn declare_extensions(builder: &mut PluginExtensions<Self>, _: Option<&Self::Shared<'_>>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginParams>()
            .register::<PluginState>()
            .register::<clack_extensions::gui::PluginGui>()
            .register::<clack_extensions::track_info::PluginTrackInfo>()
            .register::<clack_extensions::latency::PluginLatency>();
    }
}

impl clack_extensions::latency::PluginLatencyImpl for PluginMainThread<'_> {
    fn get(&mut self) -> u32 {
        self.shared.latency_samples.load(Ordering::Relaxed)
    }
}

impl DefaultPluginFactory for SuperDuperLimiter {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.limiter",
            plugin_display_name!("SuperDuper Limiter"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.2"))
        .with_description("Lookahead brickwall limiter with 4× true-peak detection")
        .with_features([AUDIO_EFFECT, STEREO, LIMITER, MASTERING])
    }
    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: Limiter — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Limiter", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), None);
        Ok(shared)
    }
    fn new_main_thread<'a>(
        host: HostMainThreadHandle<'a>,
        shared: &'a PluginShared,
    ) -> Result<PluginMainThread<'a>, PluginError> {
        let track_watch = superduper_synth_core::gui::TrackInfoWatch::new(host, &shared.scope);
        Ok(PluginMainThread {
            track_watch,
            shared,
            gui_handle: None,
            gui_resize: gui::new_resize_bridge(),
        })
    }
}

clack_export_entry!(SinglePluginEntry<SuperDuperLimiter>);

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}
