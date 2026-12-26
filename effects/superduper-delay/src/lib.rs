//! SuperDuper Delay — stereo delay with proper analog character.
//!
//! Algorithm (per channel, then crossed):
//!
//! ```text
//!   in_L → delay_L(time_L) ──┐
//!                            ├→ tap_L ─→ tone_L (1-pole LP)
//!                            │            │
//!                            │            ↓
//!                            │         tape_clip (saturation)
//!                            │            │
//!                            │            ↓
//!                          feedback ←──── × feedback gain
//!                            │
//!                            ↓
//!   write into delay_L: in_L + cross_R_to_L  (cross-feedback from R tap)
//!
//!   …mirror for R.
//! ```
//!
//! Mode controls who feeds whom:
//!   - **Stereo**: in_L → delay_L, in_R → delay_R, feedback stays per-side.
//!   - **Ping-pong**: in summed mono → delay_L only; delay_L's tap feeds
//!     delay_R's input (×feedback); delay_R's tap feeds delay_L's input.
//!     Classic L-R-L-R bouncing.
//!   - **Slap**: short fixed delay on one side only (Haas-style), no feedback.
//!
//! Key DSP touches (informed by Valhalla Delay + Smith's PASP):
//!   - 3rd-order Lagrange interpolation in the delay tap (`synth_core::dsp_blocks::DelayLine`).
//!     Linear interp dulls the repeats; Lagrange-3 keeps them flat.
//!   - 2-pole slew on the Time parameter so a knob sweep produces the
//!     classic tape pitch doppler (instead of a click).
//!   - `tape_clip` lives INSIDE the feedback loop, so each repeat softens
//!     progressively — the "every echo gets warmer" character of analog
//!     gear, not a static gain × feedback ring.
//!   - One-pole LP tone control in the feedback path too, so high
//!     frequencies disappear over generations (like real tape head wear).
//!   - DC blocker on the input — without it the feedback loop accumulates
//!     offset and the tail dies into a hum.

#![allow(clippy::missing_safety_doc)]

pub mod gui;
pub mod key;
pub mod presets;
#[cfg(test)]
mod key_tests;
#[cfg(test)]
mod fix_tests;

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
use superduper_dsp_sdk::clap_helpers::{ParamDef, SidechainSnapshot};
use superduper_dsp_sdk::{build_date, build_num, plugin_display_name, version_string};
use superduper_synth_core::dsp_blocks::{
    tape_clip, DcBlocker, DelayLine, Ducker, OnePoleLp, SlewLimiter2Pole, SmoothedParam,
};

// ---------------------------------------------------------------------------
// Logging
// ---------------------------------------------------------------------------

fn init_logging() { superduper_dsp_sdk::log::init("delay"); }
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Param table — 7 total (one knob fewer than supermass, six DSP + Mode)
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"Time",     min: 1.0,    max: 2000.0, default: 350.0, unit: "ms" },
    // Width offsets the R-channel delay relative to L (-100..+100 ms). 0 = both equal.
    ParamDef { id: 1, name: b"Width",    min: -100.0, max: 100.0,  default: 30.0,  unit: "ms" },
    ParamDef { id: 2, name: b"Feedback", min: 0.0,    max: 0.95,   default: 0.45,  unit: ""   },
    // Tone = LP cutoff inside the feedback loop. 200 Hz = very dark, 20 kHz = bright/digital.
    ParamDef { id: 3, name: b"Tone",     min: 200.0,  max: 20000.0, default: 6500.0, unit: "Hz" },
    // Drive applies tape-style saturation IN the feedback path — each repeat is degraded.
    ParamDef { id: 4, name: b"Drive",    min: 0.0,    max: 12.0,   default: 1.0,   unit: "dB" },
    ParamDef { id: 5, name: b"Mix",      min: 0.0,    max: 1.0,    default: 0.35,  unit: ""   },
    // 0 = Stereo, 1 = Ping-Pong, 2 = Slap (Haas)
    ParamDef { id: 6, name: b"Mode",     min: 0.0,    max: 2.0,    default: 0.0,   unit: ""   },
    // Ducking — sidechain port if routed, else dry input as key.
    ParamDef { id: 7, name: b"Duck Amount",  min: 0.0,    max: 24.0,   default: 0.0,   unit: "dB" },
    ParamDef { id: 8, name: b"Duck Attack",  min: 1.0,    max: 200.0,  default: 5.0,   unit: "ms" },
    ParamDef { id: 9, name: b"Duck Release", min: 10.0,   max: 1000.0, default: 200.0, unit: "ms" },
    // Tempo sync — when on, Time is computed from host BPM × Time Div.
    // Width still operates as a ms offset on top of the synced base.
    ParamDef { id: 10, name: b"Time Sync", min: 0.0, max: 1.0,  default: 0.0, unit: "" },
    // 0 = 1/1, 1 = 1/2d, 2 = 1/2, 3 = 1/2t, 4 = 1/4, 5 = 1/4d, 6 = 1/4t,
    // 7 = 1/8, 8 = 1/8d, 9 = 1/8t, 10 = 1/16, 11 = 1/16t — same enum
    // shape as Wave LFO Div / Kubyz Mouth Div for consistency.
    ParamDef { id: 11, name: b"Time Div",  min: 0.0, max: 11.0, default: 7.0, unit: "" },
    // Bus key (Mixing Secrets ch17: duck long effect returns from the lead
    // vocal): with a key track picked, the echoes drop by up to Key Duck
    // while the key plays and come back between phrases. Slow by nature
    // (the key is 50–100 ms late); dry untouched; 0 = off. Separate from
    // Duck Amount, which keys off the sidechain port or the dry input.
    ParamDef { id: 12, name: b"Key Duck",  min: 0.0, max: 24.0, default: 0.0, unit: "dB" },
    // How far above −50 dB the key must be for the full duck.
    ParamDef { id: 13, name: b"Key Range", min: 6.0, max: 40.0, default: 24.0, unit: "dB" },
];

/// Params that are discrete: enums, booleans, the preset selector. Declared to
/// the host with IS_STEPPED so it quantises automation instead of sweeping
/// through the intermediate values — a ramp across a preset selector otherwise
/// recalls every kit between the two endpoints.
const STEPPED_PARAMS: &[u32] = &[6, 10, 11];

pub const P_TIME: usize = 0;
pub const P_WIDTH: usize = 1;
pub const P_FEEDBACK: usize = 2;
pub const P_TONE: usize = 3;
pub const P_DRIVE: usize = 4;
pub const P_MIX: usize = 5;
pub const P_MODE: usize = 6;
pub const P_DUCK_AMOUNT: usize = 7;
pub const P_DUCK_ATTACK: usize = 8;
pub const P_DUCK_RELEASE: usize = 9;
pub const P_TIME_SYNC: usize = 10;
pub const P_TIME_DIV: usize = 11;
pub const P_KEY_DUCK: usize = 12;
pub const P_KEY_RANGE: usize = 13;

// ---------------------------------------------------------------------------
// Shared params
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
    /// Host transport BPM — updated from TransportEvent so Time can run
    /// in sync mode at a musical division (1/4, 1/8 etc.).
    pub host_bpm: AtomicF32,
}

pub struct PluginShared {
    pub inner: SharedParams,
}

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
                host_bpm: AtomicF32::new(120.0),
                ab_snapshot: superduper_synth_core::gui::AbSnapshot::new(PARAMS.len()),
                scope: superduper_synth_core::gui::LiveScope::new(4096),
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
// Audio processor — owns the two delay lines + per-channel filters.
// ---------------------------------------------------------------------------

const MAX_DELAY_SECONDS: f32 = 2.5;

pub struct PluginMainThread<'a> {
    track_watch: superduper_synth_core::gui::TrackInfoWatch<'a>,
    shared: &'a PluginShared,
    gui_handle: Option<baseview::WindowHandle>,
    gui_resize: gui::ResizeBridge,
}

impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    delay_l: DelayLine,
    delay_r: DelayLine,
    dc_l: DcBlocker,
    dc_r: DcBlocker,
    tone_l: OnePoleLp,
    tone_r: OnePoleLp,
    /// Per-channel feedback state (output of last sample, fed into next write).
    fb_l: f32,
    fb_r: f32,
    /// 2-pole slew on the Time parameter — produces tape doppler on sweep.
    first_audio: bool,
    slew_time_l: SlewLimiter2Pole,
    slew_time_r: SlewLimiter2Pole,
    smooth_feedback: SmoothedParam,
    smooth_tone: SmoothedParam,
    smooth_drive: SmoothedParam,
    smooth_mix: SmoothedParam,
    smooth_duck: SmoothedParam,
    ducker: Ducker,
    /// Bus-key duck of the wet signal: smoothed factor, and this block's depth.
    key: key::KeyEnvelope,
    key_duck: f32,
    /// Sidechain scratch + routed latch (port 1). Never routed → fall back
    /// to dry as the ducking key (works on plain insert use); once routed,
    /// silence in the key means "no duck", never "re-key off dry".
    sc: SidechainSnapshot,
    sample_rate: f32,
}

fn apply_param_events(shared: &PluginShared, events: &InputEvents) {
    superduper_dsp_sdk::clap_helpers::apply_param_events(&shared.params, events);
    // Also capture host BPM out of the transport stream so tempo-sync
    // mode tracks tempo changes inside a block.
    for event in events {
        if let Some(core) = event.as_core_event() {
            if let clack_plugin::events::spaces::CoreEventSpace::Transport(t) = core {
                store_host_tempo(shared, t);
            }
        }
    }
}

/// The host tempo a transport carries, if it carries one (HAS_TEMPO, finite,
/// positive). A transport without tempo has `tempo == 0`, which used to be
/// stored and read back as 20 BPM.
pub(crate) fn host_tempo(flags: clack_plugin::events::event_types::TransportFlags, tempo: f64) -> Option<f32> {
    use clack_plugin::events::event_types::TransportFlags;
    (flags.contains(TransportFlags::HAS_TEMPO) && tempo.is_finite() && tempo > 0.0).then_some(tempo as f32)
}

fn store_host_tempo(shared: &PluginShared, t: &clack_plugin::events::event_types::TransportEvent) {
    if let Some(bpm) = host_tempo(t.flags, t.tempo) {
        shared.host_bpm.store(bpm, Ordering::Relaxed);
    }
}

impl<'a> PluginAudioProcessor<'a> {
    fn initial_times(shared: &PluginShared, sr: f32) -> (f32, f32) {
        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
        if load(P_MODE).round() == 2.0 {
            return (0.025 * sr, 0.025 * sr);
        }
        let time = load(P_TIME);
        (time * 0.001 * sr, (time + load(P_WIDTH)).max(1.0) * 0.001 * sr)
    }

    /// Fresh state at `sr`, smoothers snapped to the current params (also the
    /// tests' way in, without a host).
    fn new(shared: &'a PluginShared, sr: f32, max_frames: usize) -> Self {
        let max_samples = (sr * MAX_DELAY_SECONDS) as usize;

        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
        let (time_l, time_r) = Self::initial_times(shared, sr);

        Self {
            shared,
            delay_l: DelayLine::new(max_samples),
            delay_r: DelayLine::new(max_samples),
            dc_l: DcBlocker::default(),
            dc_r: DcBlocker::default(),
            tone_l: OnePoleLp::default(),
            tone_r: OnePoleLp::default(),
            fb_l: 0.0,
            fb_r: 0.0,
            first_audio: true,
            slew_time_l: SlewLimiter2Pole::new(time_l),
            slew_time_r: SlewLimiter2Pole::new(time_r),
            smooth_feedback: SmoothedParam::new(load(P_FEEDBACK)),
            smooth_tone: SmoothedParam::new(load(P_TONE)),
            smooth_drive: SmoothedParam::new(load(P_DRIVE)),
            smooth_mix: SmoothedParam::new(load(P_MIX)),
            smooth_duck: SmoothedParam::new(load(P_DUCK_AMOUNT)),
            ducker: Ducker::default(),
            key: key::KeyEnvelope::default(),
            key_duck: 0.0,
            sc: SidechainSnapshot::new(max_frames),
            sample_rate: sr,
        }
    }
}

impl PluginAudioProcessor<'_> {
    /// Zero both delay lines and every filter / envelope in place (no
    /// allocation), and snap the smoothers and time slews to the params.
    fn clear_state(&mut self) {
        self.delay_l.clear();
        self.delay_r.clear();
        self.dc_l = DcBlocker::default();
        self.dc_r = DcBlocker::default();
        self.tone_l = OnePoleLp::default();
        self.tone_r = OnePoleLp::default();
        self.fb_l = 0.0;
        self.fb_r = 0.0;
        self.ducker = Ducker::default();
        self.key = key::KeyEnvelope::default();
        let sr = self.sample_rate;
        let load = |i: usize| self.shared.params[i].load(Ordering::Relaxed);
        let (l, r) = Self::initial_times(self.shared, sr);
        self.first_audio = true;
        self.slew_time_l = SlewLimiter2Pole::new(l);
        self.slew_time_r = SlewLimiter2Pole::new(r);
        self.smooth_feedback = SmoothedParam::new(load(P_FEEDBACK));
        self.smooth_tone = SmoothedParam::new(load(P_TONE));
        self.smooth_drive = SmoothedParam::new(load(P_DRIVE));
        self.smooth_mix = SmoothedParam::new(load(P_MIX));
        self.smooth_duck = SmoothedParam::new(load(P_DUCK_AMOUNT));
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
        slog!("activate sr={}", audio_config.sample_rate);
        let sr = audio_config.sample_rate as f32;
        Ok(Self::new(shared, sr, audio_config.max_frames_count as usize))
    }

    /// Host reset (stop, relocate, render start): no echoes from before.
    fn reset(&mut self) {
        self.clear_state();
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
        // Hosts deliver tempo in process.transport, not as events.
        if let Some(t) = process.transport { store_host_tempo(shared, t); }

        let sr = self.sample_rate;

        // Tempo sync: if Time Sync is on, derive ms from host BPM × Time Div
        // (musical note value). Width still operates as a ms offset on top.
        let time_sync = shared.params[P_TIME_SYNC]
            .load(Ordering::Relaxed) >= 0.5;
        let time_ms = if time_sync {
            let div = shared.params[P_TIME_DIV]
                .load(Ordering::Relaxed) as u32;
            let bpm = shared.host_bpm.load(Ordering::Relaxed);
            let hz = superduper_synth_core::dsp_blocks::sync_division_hz(div, bpm);
            (1000.0 / hz.max(0.5)).clamp(1.0, 2000.0)
        } else {
            shared.params[P_TIME].load(Ordering::Relaxed)
        };
        let width_ms = shared.params[P_WIDTH].load(Ordering::Relaxed);
        let target_l = time_ms * 0.001 * sr;
        let target_r = (time_ms + width_ms).max(1.0) * 0.001 * sr;

        let mode = shared.params[P_MODE]
            .load(Ordering::Relaxed)
            .round() as u32;
        let feedback_target = shared.params[P_FEEDBACK].load(Ordering::Relaxed);
        let tone_target = shared.params[P_TONE].load(Ordering::Relaxed);
        let drive_target = shared.params[P_DRIVE].load(Ordering::Relaxed);
        let mix_target = shared.params[P_MIX].load(Ordering::Relaxed);
        let duck_amount_target = shared.params[P_DUCK_AMOUNT].load(Ordering::Relaxed);
        let duck_attack = shared.params[P_DUCK_ATTACK].load(Ordering::Relaxed);
        let duck_release = shared.params[P_DUCK_RELEASE].load(Ordering::Relaxed);
        self.key_duck = shared.params[P_KEY_DUCK].load(Ordering::Relaxed);
        let key_range = shared.params[P_KEY_RANGE].load(Ordering::Relaxed);
        self.key.update(&shared.scope, self.key_duck, key_range, sr);

        // ---- Snapshot the sidechain (port 1) ----
        let sc_present = self.sc.capture(&mut audio, 1)?;

        // ---- Process main port ----
        superduper_synth_core::effect::run_main_port(&**shared, &mut audio, |l_read, l_write, r| {
            stereo_process(
                self,
                l_read, l_write, r, sr, mode,
                target_l, target_r,
                feedback_target, tone_target, drive_target, mix_target,
                sc_present, duck_amount_target, duck_attack, duck_release,
            );
        })?;

        Ok(ProcessStatus::Continue)
    }
}

#[inline]
fn finite(x: f32) -> f32 { if x.is_finite() { x } else { 0.0 } }

#[allow(clippy::too_many_arguments)]
fn stereo_process(
    p: &mut PluginAudioProcessor<'_>,
    l_read: &[f32],
    l_write: &mut [f32],
    r: Option<(&[f32], &mut [f32])>,
    sr: f32,
    mode: u32,
    target_l: f32,
    target_r: f32,
    feedback_target: f32,
    tone_target: f32,
    drive_target: f32,
    mix_target: f32,
    sc_present: bool,
    duck_amount_target: f32,
    duck_attack: f32,
    duck_release: f32,
) {
    // Slap mode: short fixed delay (~25 ms) on one side, no feedback.
    let slap_mode = mode == 2;
    let pingpong_mode = mode == 1;
    // Automation can arrive after activate/reset, before the first sound.
    if p.first_audio && !l_read.is_empty() {
        p.first_audio = false;
        p.slew_time_l = SlewLimiter2Pole::new(if slap_mode { 0.025 * sr } else { target_l });
        p.slew_time_r = SlewLimiter2Pole::new(if slap_mode { 0.025 * sr } else { target_r });
    }

    let Some((r_read, r_write)) = r else {
        // Mono fallback.
        let n = l_read.len();
        for i in 0..n {
            let dry = finite(l_read[i]);
            let mix = p.smooth_mix.step(mix_target, sr);
            let feedback = p.smooth_feedback.step(feedback_target, sr);
            let tone = p.smooth_tone.step(tone_target, sr);
            let drive = p.smooth_drive.step(drive_target, sr);
            let duck_amount = p.smooth_duck.step(duck_amount_target, sr);
            let drive_lin = 10f32.powf(drive / 20.0);

            // Ducking key: external sidechain if routed, otherwise dry.
            let key = if sc_present {
                finite(p.sc.l.get(i).copied().unwrap_or(0.0))
            } else { dry };
            let duck_gain = p.ducker.process(key, key, sr, duck_amount, duck_attack, duck_release)
                * key::duck_gain(p.key.tick(), p.key_duck);

            let time_l = p.slew_time_l.step(if slap_mode { 0.025 * sr } else { target_l }, sr, 30.0);
            let cleaned = p.dc_l.process(dry);
            let tap_l = p.delay_l.read_lagrange3(time_l);
            let filtered = p.tone_l.process(tap_l, sr, tone);
            let saturated = tape_clip(filtered, drive_lin);
            // The loop sees the clip at unity small-signal gain (÷ drive), so
            // repeats decay whenever Feedback < 1; the wet tap keeps the drive.
            let fb_signal = if slap_mode { 0.0 } else { saturated / drive_lin * feedback };
            p.delay_l.write(finite(cleaned + fb_signal));
            p.fb_l = saturated;

            // Duck applies to WET only — dry passes through clean.
            let final_out = dry * (1.0 - mix) + saturated * duck_gain * mix;
            l_write[i] = final_out;
        }
        return;
    };

    let n = l_read.len().min(r_read.len());
    for i in 0..n {
        // A non-finite input would latch in the delay line and the IIR
        // states forever (and NaN × (1 − Mix) kills the dry even at Mix 0).
        let dry_l = finite(l_read[i]);
        let dry_r = finite(r_read[i]);

        // Per-sample smoothing of every user-facing knob.
        let mix = p.smooth_mix.step(mix_target, sr);
        let feedback = p.smooth_feedback.step(feedback_target, sr);
        let tone = p.smooth_tone.step(tone_target, sr);
        let drive = p.smooth_drive.step(drive_target, sr);
        let duck_amount = p.smooth_duck.step(duck_amount_target, sr);
        let drive_lin = 10f32.powf(drive / 20.0);

        // Ducking key — sidechain if routed, else dry stereo.
        let (key_l, key_r) = if sc_present {
            (
                finite(p.sc.l.get(i).copied().unwrap_or(0.0)),
                finite(p.sc.r.get(i).copied().unwrap_or(0.0)),
            )
        } else {
            (dry_l, dry_r)
        };
        let duck_gain = p.ducker.process(
            key_l, key_r, sr, duck_amount, duck_attack, duck_release,
        ) * key::duck_gain(p.key.tick(), p.key_duck);

        // Time slew — gives tape pitch sweep on knob movement.
        let time_l = p.slew_time_l.step(target_l, sr, 30.0);
        // In slap mode, force a short fixed time on R (Haas).
        let r_target = if slap_mode { 0.025 * sr } else { target_r };
        let time_r = p.slew_time_r.step(r_target, sr, 30.0);

        // DC-block dry input before it enters the feedback loop.
        let in_l = p.dc_l.process(dry_l);
        let in_r = p.dc_r.process(dry_r);

        // Read taps first.
        let tap_l = p.delay_l.read_lagrange3(time_l);
        let tap_r = p.delay_r.read_lagrange3(time_r);

        // In-loop tone + saturation (per channel). This is where the
        // "every repeat degrades" character lives — the LP cuts highs
        // each iteration, tape_clip rounds the peaks.
        let toned_l = p.tone_l.process(tap_l, sr, tone);
        let toned_r = p.tone_r.process(tap_r, sr, tone);
        let sat_l = tape_clip(toned_l, drive_lin);
        let sat_r = tape_clip(toned_r, drive_lin);
        // What goes back into the loop: the clip at unity small-signal gain
        // (tape_clip(x, d) / d = x / (1 + |x·d|)), so loop gain is ≤ Feedback
        // and repeats always decay. The wet tap above keeps the drive.
        let inv_drive = 1.0 / drive_lin;
        let (lp_l, lp_r) = (sat_l * inv_drive, sat_r * inv_drive);

        // Determine what feeds each delay line's input next sample.
        let (write_l_input, write_r_input);
        match (pingpong_mode, slap_mode) {
            (true, _) => {
                // Ping-pong: input goes into L only (summed). L's tap feeds R.
                // R's tap feeds L. Cross-feedback = signature L-R-L-R bouncing.
                let mono_in = (in_l + in_r) * 0.5;
                write_l_input = mono_in + lp_r * feedback;
                write_r_input = lp_l * feedback;
            }
            (_, true) => {
                // Slap (Haas): no feedback at all, L straight in, R = delayed L.
                write_l_input = in_l;
                write_r_input = in_l; // R delay reads its own buffer
            }
            _ => {
                // Stereo: each channel keeps its own loop, with a tiny dose of
                // cross-feedback so big feedback values still feel like one
                // unified reverb-ish wash. 80% own + 20% cross — classic feel.
                write_l_input = in_l + (lp_l * 0.8 + lp_r * 0.2) * feedback;
                write_r_input = in_r + (lp_r * 0.8 + lp_l * 0.2) * feedback;
            }
        }

        p.delay_l.write(finite(write_l_input));
        p.delay_r.write(finite(write_r_input));
        p.fb_l = sat_l;
        p.fb_r = sat_r;

        // Final mix — dry passes through unaffected; wet is ducked by the
        // sidechain envelope so a loud vocal pushes the delay tail back.
        // Slap keeps L at zero delay. The R line already carries delayed L.
        let out_l = if slap_mode { dry_l } else { dry_l * (1.0 - mix) + sat_l * duck_gain * mix };
        let out_r = dry_r * (1.0 - mix) + sat_r * duck_gain * mix;
        l_write[i] = out_l;
        r_write[i] = out_r;
    }
}

// ---------------------------------------------------------------------------
// CLAP extensions (same shape as the other effects)
// ---------------------------------------------------------------------------

impl PluginAudioPortsImpl for PluginMainThread<'_> {
    fn count(&mut self, is_input: bool) -> u32 {
        if is_input { 2 } else { 1 }
    }
    fn get(&mut self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        match (index, is_input) {
            (0, _) => writer.set(&AudioPortInfo {
                id: ClapId::new(0),
                name: if is_input { b"Input" } else { b"Output" },
                channel_count: 2,
                flags: AudioPortFlags::IS_MAIN,
                port_type: Some(AudioPortType::STEREO),
                // No in-place: the host must hand us separate input and output
                // buffers. With in-place allowed, split_io had to return a
                // &[f32] and a &mut [f32] over the SAME memory to keep the
                // "read x[i], write y[i]" style working — two noalias slices
                // aliasing each other, which is undefined behaviour whatever
                // the access order. The host's own copy costs the same as the
                // scratch buffer we would otherwise keep per plugin.
                in_place_pair: None,
            }),
            (1, true) => writer.set(&AudioPortInfo {
                id: ClapId::new(1),
                name: b"Sidechain",
                channel_count: 2,
                flags: AudioPortFlags::empty(),
                port_type: Some(AudioPortType::STEREO),
                in_place_pair: None,
            }),
            _ => {}
        }
    }
}

impl PluginMainThread<'_> {
    /// What a parameter value reads as — the one place for it, so the host's
    /// text entry (`text_to_value`) accepts exactly what the display shows.
    fn display_text<W: core::fmt::Write>(&mut self, id: ClapId, v: f64, w: &mut W) -> core::fmt::Result {
        if id.get() as usize == P_TIME_DIV {
            return write!(w, "{}", superduper_synth_core::dsp_blocks::sync_division_label(v.round() as u32));
        }
        if id.get() as usize == P_TIME_SYNC {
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

pub struct SuperDuperDelay;

impl Plugin for SuperDuperDelay {
    type AudioProcessor<'a> = PluginAudioProcessor<'a>;
    type Shared<'a> = PluginShared;
    type MainThread<'a> = PluginMainThread<'a>;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _: Option<&Self::Shared<'_>>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginParams>()
            .register::<PluginState>()
            .register::<clack_extensions::gui::PluginGui>()
            .register::<clack_extensions::track_info::PluginTrackInfo>();
    }
}

impl DefaultPluginFactory for SuperDuperDelay {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.delay",
            plugin_display_name!("SuperDuper Delay"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.1"))
        .with_description("Stereo delay with Lagrange interp and tape-style feedback")
        .with_features([AUDIO_EFFECT, STEREO, DELAY])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: Delay — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Delay", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), None);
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

clack_export_entry!(SinglePluginEntry<SuperDuperDelay>);

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}
