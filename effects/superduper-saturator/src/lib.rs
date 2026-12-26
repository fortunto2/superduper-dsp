//! SuperDuper Saturator — analog-style warmth / drive.
//!
//! Three saturation curves (selectable via the Type param):
//!   - Tape (algebraic soft-clip, soft top)
//!   - Tube (asymmetric, strong 2nd harmonic)
//!   - Soft (tanh, classic clean limiter-like)
//!
//! Signal chain (per sample):
//!   in → DCblock → Drive (linear gain from dB knob) → saturate(curve)
//!      [at 1×/2×/4× via the shared halfband oversampler]
//!      → pad to SAT_LATENCY → Tilt (one-pole high-shelf, ±6 dB at ±1.0)
//!      → Output gain → Mix with dry (dry delayed by SAT_LATENCY too)
//!
//! Latency is constant (SAT_LATENCY = the 4× path's delay) whatever the OS
//! mode, and reported to the host — so switching OS never moves PDC and the
//! Mix knob always blends two time-aligned signals. Before 2026-10-20 the
//! wet path was late by the oversampler while dry was not, and the
//! oversampler itself was broken (see dsp_blocks::Oversampler2x): a vocal at
//! Drive 8 / Mix 0.4 lost 10 dB at 2.5-6 kHz.
//!
//! Mono signal-path math; the same chain runs on each channel with its
//! own per-channel state (DcBlocker / Tilt). No cross-channel coupling.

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
use superduper_synth_core::dsp_blocks::{
    oversample_apply, inflate, tanh_drive, tape_clip, tube_clip, LatencyDelay, Oversampler2x,
    SmoothedParam, Tilt, OVERSAMPLE_LATENCY,
};

/// Constant plugin latency in samples: the 4× oversampling path's delay.
/// The 1× / 2× paths are padded up to it.
pub const SAT_LATENCY: usize = OVERSAMPLE_LATENCY[2];

// ---------------------------------------------------------------------------
// Logging — file in ~/.superduper-dsp/saturator.log
// ---------------------------------------------------------------------------

fn init_logging() { superduper_dsp_sdk::log::init("saturator"); }
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Param table
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"Drive",  min: 0.0,   max: 36.0, default: 6.0,  unit: "dB" },
    // 0 = Tape, 1 = Tube, 2 = Soft (tanh), 3 = Inflate (mastering loudness:
    // lifts low/mid levels, full scale stays full scale)
    ParamDef { id: 1, name: b"Type",   min: 0.0,   max: 3.0,  default: 0.0,  unit: ""   },
    ParamDef { id: 2, name: b"Tone",   min: -1.0,  max: 1.0,  default: 0.0,  unit: ""   },
    ParamDef { id: 3, name: b"Output", min: -24.0, max: 12.0, default: 0.0,  unit: "dB" },
    ParamDef { id: 4, name: b"Mix",    min: 0.0,   max: 1.0,  default: 1.0,  unit: ""   },
    // Oversampling — 0 = off (cheap, aliasing at high drive), 1 = 2× (good
    // for most cases), 2 = 4× (mastering-grade, ≥80 dB aliasing rejection).
    ParamDef { id: 5, name: b"OS",     min: 0.0,   max: 2.0,  default: 1.0,  unit: ""   },
    // Inflate's curve: −50 = clean (0 dB lift), 0 = +3.5 dB on quiet parts,
    // +50 = +6 dB and the densest. Its input gain is Drive − 6 dB (unity at
    // the default Drive: a master at −3 dBFS keeps its peaks), Mix its Effect.
    ParamDef { id: 6, name: b"Curve",  min: -50.0, max: 50.0, default: 0.0,  unit: ""   },
];

/// Inflate's input gain is Drive minus this, so the default Drive is unity.
/// The curve clamps at full scale; with Drive's +6 dB default on top a
/// master peaking at −3 dBFS came out flat-topped.
pub const INFLATE_DRIVE_OFFSET_DB: f32 = 6.0;

/// Params that are discrete: enums, booleans, the preset selector. Declared to
/// the host with IS_STEPPED so it quantises automation instead of sweeping
/// through the intermediate values — a ramp across a preset selector otherwise
/// recalls every kit between the two endpoints.
const STEPPED_PARAMS: &[u32] = &[1, 5];

pub const P_DRIVE: usize = 0;
pub const P_TYPE: usize = 1;
pub const P_TONE: usize = 2;
pub const P_OUTPUT: usize = 3;
pub const P_MIX: usize = 4;
pub const P_OS: usize = 5;
pub const P_CURVE: usize = 6;

// ---------------------------------------------------------------------------
// Shared params (Arc pattern shared with the GUI thread)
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
                ab_snapshot: superduper_synth_core::gui::AbSnapshot::new(PARAMS.len()),
                scope: superduper_synth_core::gui::LiveScope::new(4096),
            }),
        }
    }
    pub fn shared_handle(&self) -> SharedParams { std::sync::Arc::clone(&self.inner) }
}

impl Default for PluginShared {
    fn default() -> Self { Self::new() }
}

impl std::ops::Deref for PluginShared {
    type Target = SharedParamsInner;
    fn deref(&self) -> &SharedParamsInner { &self.inner }
}

superduper_synth_core::impl_shared_host!(SharedParamsInner);
impl<'a> clack_plugin::plugin::PluginShared<'a> for PluginShared {}

// ---------------------------------------------------------------------------
// Main thread / audio processor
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
    dc_l: WetDcBlocker,
    dc_r: WetDcBlocker,
    tilt_l: Tilt,
    tilt_r: Tilt,
    // Cascaded 2× upsamplers — running them both gives 4× total. The
    // OS param selects how many stages we actually use.
    os1_l: Oversampler2x,
    os1_r: Oversampler2x,
    os2_l: Oversampler2x,
    os2_r: Oversampler2x,
    /// Pads the 1× / 2× wet paths up to SAT_LATENCY ([mode 0, mode 1]).
    pad_l: [LatencyDelay; 2],
    pad_r: [LatencyDelay; 2],
    /// Dry path for Mix, delayed by SAT_LATENCY.
    dry_l: LatencyDelay,
    dry_r: LatencyDelay,
    /// Drive / Tone / Output / Mix smoothers, one set per channel: a shared
    /// set was stepped through the block by L and then again by R, so R ran
    /// ahead of L on every move (review 2026-12-02). Same targets, same start,
    /// so both sets produce identical ramps.
    smooth_l: [SmoothedParam; 4],
    smooth_r: [SmoothedParam; 4],
    sample_rate: f32,
}

fn apply_param_events(shared: &PluginShared, events: &InputEvents) {
    superduper_dsp_sdk::clap_helpers::apply_param_events(&shared.params, events);
}

/// Pick the curve by Type param value.
#[inline]
fn saturate(curve_idx: u32, x: f32, drive: f32, inflate_curve: f32) -> f32 {
    match curve_idx {
        1 => tube_clip(x, drive),
        2 => tanh_drive(x, drive),
        3 => inflate(x * drive, inflate_curve),
        _ => tape_clip(x, drive),
    }
}

/// One-pole DC blocker with its corner in Hz, not a fixed pole: the shared
/// `DcBlocker` (R = 0.995) sits at 38 Hz at 48 k and 153 Hz at 192 k, which
/// thinned the wet low end against the unfiltered dry path. 5 Hz at any rate.
/// Runs AFTER the curve, because tube_clip is asymmetric and makes the DC.
#[derive(Clone, Copy, Default)]
struct WetDcBlocker { r: f32, x1: f32, y1: f32 }

const WET_DC_HZ: f32 = 5.0;

impl WetDcBlocker {
    fn new(sr: f32) -> Self {
        Self { r: (-core::f32::consts::TAU * WET_DC_HZ / sr.max(1.0)).exp(), x1: 0.0, y1: 0.0 }
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let y = x - self.x1 + self.r * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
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
        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
        Ok(Self {
            shared,
            dc_l: WetDcBlocker::new(audio_config.sample_rate as f32),
            dc_r: WetDcBlocker::new(audio_config.sample_rate as f32),
            tilt_l: Tilt::default(),
            tilt_r: Tilt::default(),
            os1_l: Oversampler2x::default(),
            os1_r: Oversampler2x::default(),
            os2_l: Oversampler2x::default(),
            os2_r: Oversampler2x::default(),
            pad_l: [0, 1].map(|m| LatencyDelay::new(SAT_LATENCY - OVERSAMPLE_LATENCY[m])),
            pad_r: [0, 1].map(|m| LatencyDelay::new(SAT_LATENCY - OVERSAMPLE_LATENCY[m])),
            dry_l: LatencyDelay::new(SAT_LATENCY),
            dry_r: LatencyDelay::new(SAT_LATENCY),
            smooth_l: [P_DRIVE, P_TONE, P_OUTPUT, P_MIX].map(|i| SmoothedParam::new(load(i))),
            smooth_r: [P_DRIVE, P_TONE, P_OUTPUT, P_MIX].map(|i| SmoothedParam::new(load(i))),
            sample_rate: audio_config.sample_rate as f32,
        })
    }

    fn reset(&mut self) {
        self.shared.scope.reset_fade();
        self.dc_l = WetDcBlocker::new(self.sample_rate);
        self.dc_r = WetDcBlocker::new(self.sample_rate);
        self.tilt_l = Default::default();
        self.tilt_r = Default::default();
        self.os1_l = Default::default();
        self.os1_r = Default::default();
        self.os2_l = Default::default();
        self.os2_r = Default::default();
        for pad in self.pad_l.iter_mut().chain(&mut self.pad_r) { pad.reset(); }
        self.dry_l.reset();
        self.dry_r.reset();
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

        let curve = shared.params[P_TYPE].load(Ordering::Relaxed).round() as u32;
        let inflate_curve = shared.params[P_CURVE].load(Ordering::Relaxed);
        let os_mode = shared.params[P_OS].load(Ordering::Relaxed).round() as u32;
        let drive_db_target = shared.params[P_DRIVE].load(Ordering::Relaxed);
        let tone_target = shared.params[P_TONE].load(Ordering::Relaxed);
        let output_db_target = shared.params[P_OUTPUT].load(Ordering::Relaxed);
        let mix_target = shared.params[P_MIX].load(Ordering::Relaxed);
        let sr = self.sample_rate;

        // Bypass stays the DSP's own: the dry signal keeps going through the
        // latency delay, so bypass never moves PDC (run_ports_with hands the
        // flag in; the scope is fed from whatever comes out).
        superduper_synth_core::effect::run_ports_with(&**shared, &mut audio, |off, l_read, l_write, r| {
            let fade = shared.scope.fade(off, l_read.len());
            process_channel(
                &mut self.dc_l, &mut self.tilt_l, &mut self.os1_l, &mut self.os2_l, &mut self.pad_l, &mut self.dry_l,
                &mut self.smooth_l,
                l_read, l_write, sr, curve, inflate_curve, os_mode,
                drive_db_target, tone_target, output_db_target, mix_target,
                fade,
            );
            if let Some((r_read, r_write)) = r {
                process_channel(
                    &mut self.dc_r, &mut self.tilt_r, &mut self.os1_r, &mut self.os2_r, &mut self.pad_r, &mut self.dry_r,
                    &mut self.smooth_r,
                    r_read, r_write, sr, curve, inflate_curve, os_mode,
                    drive_db_target, tone_target, output_db_target, mix_target,
                    fade,
                );
            }
        })
    }
}

#[allow(clippy::too_many_arguments)]
fn process_channel(
    dc: &mut WetDcBlocker,
    tilt: &mut Tilt,
    os1: &mut Oversampler2x,
    os2: &mut Oversampler2x,
    pad: &mut [LatencyDelay; 2],
    dry_delay: &mut LatencyDelay,
    smooth: &mut [SmoothedParam; 4],
    read: &[f32],
    write: &mut [f32],
    sr: f32,
    curve: u32,
    inflate_curve: f32,
    os_mode: u32,
    drive_db_target: f32,
    tone_target: f32,
    output_db_target: f32,
    mix_target: f32,
    fade: superduper_synth_core::bypass::Fade,
) {
    for (frame, (i, o)) in read.iter().zip(write.iter_mut()).enumerate() {
        // One NaN/inf sample would latch the DC blocker and Tilt (IIR) and
        // leave the wet path NaN until deactivate (review 2026-12-02).
        let input = if i.is_finite() { *i } else { 0.0 };
        let dry = dry_delay.process(input);

        let [smooth_drive, smooth_tone, smooth_output, smooth_mix] = &mut *smooth;
        let drive_db = smooth_drive.step(drive_db_target, sr);
        let tone = smooth_tone.step(tone_target, sr);
        let out_db = smooth_output.step(output_db_target, sr);
        let mix = smooth_mix.step(mix_target, sr);
        // Inflate takes Drive − 6 dB (unity at the default); the Classic
        // curves take Drive as it is.
        let drive_lin = if curve == 3 {
            10f32.powf((drive_db - INFLATE_DRIVE_OFFSET_DB) / 20.0)
        } else {
            10f32.powf(drive_db / 20.0)
        };
        let out_lin = 10f32.powf(out_db / 20.0);

        // Saturate at the oversampled rate so the harmonics produced by the
        // non-linearity fold cleanly back into the original Nyquist, then pad
        // the 1× / 2× paths so every mode leaves SAT_LATENCY late.
        let mode = os_mode.min(2);
        let sat = oversample_apply(input, mode, os1, os2, |x| saturate(curve, x, drive_lin, inflate_curve));
        let saturated = dc.process(match pad.get_mut(mode as usize) {
            Some(p) => p.process(sat),
            None => sat,
        });

        let toned = tilt.process(saturated, sr, tone);
        let wet = toned * out_lin;

        let final_out = dry * (1.0 - mix) + wet * mix;
        *o = fade.mix(frame, dry, final_out);
    }
}

// ---------------------------------------------------------------------------
// CLAP extensions
// ---------------------------------------------------------------------------

impl PluginAudioPortsImpl for PluginMainThread<'_> {
    fn count(&mut self, is_input: bool) -> u32 {
        // Sidechain on saturator is rare but enables "dynamic drive" tricks
        // (e.g. kick triggers extra grit on bass). Plumbed but currently
        // unused by the DSP — wired in a future revision.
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


// ---------------------------------------------------------------------------
// CLAP GUI extension
// ---------------------------------------------------------------------------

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

impl clack_extensions::latency::PluginLatencyImpl for PluginMainThread<'_> {
    fn get(&mut self) -> u32 {
        SAT_LATENCY as u32
    }
}

pub struct SuperDuperSaturator;

impl Plugin for SuperDuperSaturator {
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

impl DefaultPluginFactory for SuperDuperSaturator {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.saturator",
            plugin_display_name!("SuperDuper Saturator"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.2"))
        .with_description("Analog warmth — tape / tube / soft-clip saturation")
        .with_features([AUDIO_EFFECT, STEREO, DISTORTION])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: Saturator — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Saturator", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), None);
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

clack_export_entry!(SinglePluginEntry<SuperDuperSaturator>);

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}
