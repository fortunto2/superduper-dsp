//! SuperDuper Mid/Side — stereo width + per-channel gain via the
//! L-R sum/difference matrix.
//!
//! Math (per sample):
//!   M = (L + R) * 0.5         ← centre / mono content
//!   S = (L - R) * 0.5         ← stereo difference / sides
//!   M_out = M * mid_gain
//!   S_out = S * side_gain * width
//!   L = M_out + S_out
//!   R = M_out - S_out
//!
//! - `Width` = 0.0 → mono (sides cancelled)
//! - `Width` = 1.0 → identity (with mid/side gains = 1.0)
//! - `Width` = 2.0 → double sides — wide / "expanded" stereo
//! - `Mid` / `Side` gains let you boost the centre (vocal/kick) or
//!   sides (reverb tail) independently for mastering-grade balance.
//!
//! Used as a single insert on the master bus or any stereo source.
//! For TRUE Mid/Side processing (i.e. EQ only the mid channel),
//! chain two instances: one in "Encode" mode at the top (turns L/R
//! into M/S), then your processor (stereo EQ → L processes mid, R
//! processes side), then this plugin in "Decode" mode at the end.

#![allow(clippy::missing_safety_doc)]

pub mod gui;
pub mod presets;
#[cfg(test)]
mod bass_mono_tests;

use superduper_synth_core::dsp_blocks::Biquad;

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
use superduper_synth_core::dsp_blocks::SmoothedParam;

fn init_logging() { superduper_dsp_sdk::log::init("midside"); }
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Param table
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    // Mode: 0 = Width/Process (L/R in → L/R out, manipulated via M/S),
    //       1 = Encode (L/R in → L=Mid, R=Side out, for inserting a
    //                   stereo processor between encode+decode),
    //       2 = Decode (L=Mid, R=Side in → L/R out)
    ParamDef { id: 0, name: b"Mode",     min: 0.0,  max: 2.0,  default: 0.0,  unit: "" },
    ParamDef { id: 1, name: b"Width",    min: 0.0,  max: 2.0,  default: 1.0,  unit: "" },
    ParamDef { id: 2, name: b"Mid Gain", min: -24.0, max: 24.0, default: 0.0, unit: "dB" },
    ParamDef { id: 3, name: b"Sid Gain", min: -24.0, max: 24.0, default: 0.0, unit: "dB" },
    ParamDef { id: 4, name: b"Output",   min: -24.0, max: 12.0, default: 0.0, unit: "dB" },
    // Frequency below which the sides are summed to mono (2nd-order HP on
    // the side signal). 0 = off. The one knob that answers "is my low end
    // club-safe" — added 2026-09-20 after hand-measuring a mix whose sub
    // stereo turned out to live entirely in return tails.
    ParamDef { id: 5, name: b"Mono Below", min: 0.0, max: 400.0, default: 0.0, unit: "Hz" },
    // 0 = 12 dB/oct (one biquad), 1 = 24 dB/oct (two cascaded — Linkwitz-Riley
    // shape, for club material where second order leaves audible side rumble).
    ParamDef { id: 6, name: b"MB Slope", min: 0.0, max: 1.0, default: 0.0, unit: "" },
];

/// Params that are discrete: enums, booleans, the preset selector. Declared to
/// the host with IS_STEPPED so it quantises automation instead of sweeping
/// through the intermediate values — a ramp across a preset selector otherwise
/// recalls every kit between the two endpoints.
const STEPPED_PARAMS: &[u32] = &[0, 6];

pub const P_MODE: usize = 0;
pub const P_WIDTH: usize = 1;
pub const P_MID: usize = 2;
pub const P_SIDE: usize = 3;
pub const P_OUTPUT: usize = 4;
pub const P_MONO_BELOW: usize = 5;
pub const P_MB_SLOPE: usize = 6;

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
    pub active_preset: std::sync::atomic::AtomicU32,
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
                ab_snapshot: superduper_synth_core::gui::AbSnapshot::new(PARAMS.len()),
                scope: superduper_synth_core::gui::LiveScope::new(4096),
                active_preset: std::sync::atomic::AtomicU32::new(0),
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
// Audio processor
// ---------------------------------------------------------------------------

pub struct PluginMainThread<'a> {
    track_watch: superduper_synth_core::gui::TrackInfoWatch<'a>,
    shared: &'a PluginShared,
    gui_handle: Option<baseview::WindowHandle>,
    gui_resize: gui::ResizeBridge,
}
impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {}

/// One sample of the Mono Below side high-pass. Both stages run whatever the
/// slope (the slope only picks the tap), so a slope switch never resumes a
/// stage from frozen state; a non-finite side sample clears both instead of
/// latching NaN into the recursive filters for good.
#[inline]
pub fn bass_mono_step(hp1: &mut Biquad, hp2: &mut Biquad, s: f32, slope24: bool) -> f32 {
    if !s.is_finite() {
        hp1.clear();
        hp2.clear();
        return 0.0;
    }
    let a = hp1.process(s);
    let b = hp2.process(a);
    if slope24 { b } else { a }
}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    smooth_width: SmoothedParam,
    smooth_mid: SmoothedParam,
    smooth_side: SmoothedParam,
    smooth_output: SmoothedParam,
    /// HP on the SIDE channel for Mono Below. One biquad, mono — the side
    /// signal is a single lane by construction.
    side_hp: Biquad,
    side_hp2: Biquad,
    side_hp_freq: f32,
    sample_rate: f32,
}

fn apply_param_events(shared: &PluginShared, events: &InputEvents) {
    superduper_dsp_sdk::clap_helpers::apply_param_events(&shared.params, events);
}

impl<'a> clack_plugin::plugin::PluginAudioProcessor<'a, PluginShared, PluginMainThread<'a>>
    for PluginAudioProcessor<'a>
{
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        _main_thread: &mut PluginMainThread<'a>,
        shared: &'a PluginShared,
        cfg: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        shared.scope.set_sample_rate(cfg.sample_rate as f32);
        let sr = cfg.sample_rate as f32;
        slog!("activate sr={}", sr);
        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
        Ok(Self {
            shared,
            smooth_width: SmoothedParam::new(load(P_WIDTH)),
            smooth_mid: SmoothedParam::new(load(P_MID)),
            smooth_side: SmoothedParam::new(load(P_SIDE)),
            smooth_output: SmoothedParam::new(load(P_OUTPUT)),
            side_hp: Default::default(),
            side_hp2: Default::default(),
            side_hp_freq: 0.0,
            sample_rate: sr,
        })
    }

    fn reset(&mut self) {
        self.shared.scope.reset_fade();
        self.side_hp.clear();
        self.side_hp2.clear();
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

        let sr = self.sample_rate;
        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
        let mode = load(P_MODE).round() as u32;
        let width_t = load(P_WIDTH);
        let mid_db_t = load(P_MID);
        let side_db_t = load(P_SIDE);
        let output_db_t = load(P_OUTPUT);
        let mono_below_t = load(P_MONO_BELOW);
        let slope24 = load(P_MB_SLOPE) >= 0.5;
        // Coefficients follow the knob outside the sample loop; 20 Hz is the
        // audible floor, anything under it means "off".
        // Both biquads always carry the same coefficients and both always
        // run (see `bass_mono_step`), so switching the slope finds the
        // second stage's state current, not frozen minutes ago. (If a second plugin ever wants this bass-mono block,
        // lift THIS cache/cascade assembly into dsp_blocks, not just Biquad.)
        if mono_below_t < 20.0 {
            if self.side_hp_freq != 0.0 {
                self.side_hp.clear();
                self.side_hp2.clear();
                self.side_hp_freq = 0.0;
            }
        } else if (mono_below_t - self.side_hp_freq).abs() > 0.5 {
            self.side_hp.set_hpf(sr, mono_below_t, core::f32::consts::FRAC_1_SQRT_2);
            self.side_hp2.set_hpf(sr, mono_below_t, core::f32::consts::FRAC_1_SQRT_2);
            self.side_hp_freq = mono_below_t;
        }

        // Encode/Decode skip the filters: clear them so coming
        // back to Width does not replay a stale low-frequency history.
        if mode == 1 || mode == 2 || shared.scope.was_dry() {
            self.side_hp.clear();
            self.side_hp2.clear();
        }

        superduper_synth_core::effect::run_ports(&**shared, &mut audio, |l_read, l_write, r| {
            // Mid/side needs both channels; a mono port passes through.
            let Some((r_read, r_write)) = r else { l_write.copy_from_slice(l_read); return };
            let n = l_read.len().min(r_read.len());
            for i in 0..n {
                let width = self.smooth_width.step(width_t, sr).max(0.0);
                let mid_lin = 10f32.powf(self.smooth_mid.step(mid_db_t, sr) / 20.0);
                let side_lin = 10f32.powf(self.smooth_side.step(side_db_t, sr) / 20.0);
                let out_lin = 10f32.powf(self.smooth_output.step(output_db_t, sr) / 20.0);

                let li = l_read[i];
                let ri = r_read[i];
                let (lo, ro) = match mode {
                    // Encode: L/R → L=M, R=S (no width / mid/side gain
                    // applied — those belong in the processor between
                    // encode and decode).
                    1 => {
                        let m = (li + ri) * 0.5;
                        let s = (li - ri) * 0.5;
                        (m, s)
                    }
                    // Decode: L=M, R=S → L/R. Same gains apply for
                    // symmetry with Encode at the chain edges.
                    2 => {
                        let m = li;
                        let s = ri;
                        (m + s, m - s)
                    }
                    // Default / Width: encode → scale → decode.
                    _ => {
                        let m = (li + ri) * 0.5 * mid_lin;
                        let mut s = (li - ri) * 0.5 * side_lin * width;
                        if self.side_hp_freq > 0.0 {
                            s = bass_mono_step(&mut self.side_hp, &mut self.side_hp2, s, slope24);
                        }
                        (m + s, m - s)
                    }
                };
                l_write[i] = lo * out_lin;
                r_write[i] = ro * out_lin;
            }        })?;
        Ok(ProcessStatus::Continue)
    }
}

// ---------------------------------------------------------------------------
// CLAP extensions
// ---------------------------------------------------------------------------

impl PluginAudioPortsImpl for PluginMainThread<'_> {
    fn count(&mut self, is_input: bool) -> u32 { if is_input { 1 } else { 1 } }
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
        c.api_type == GuiApiType::COCOA || c.api_type == GuiApiType::WIN32 || c.api_type == GuiApiType::X11
    }
    fn get_preferred_api(&mut self) -> Option<GuiConfiguration<'_>> {
        let api_type = if cfg!(target_os = "macos") { GuiApiType::COCOA }
            else if cfg!(target_os = "windows") { GuiApiType::WIN32 } else { GuiApiType::X11 };
        Some(GuiConfiguration { api_type, is_floating: false })
    }
    fn create(&mut self, _: GuiConfiguration) -> Result<(), PluginError> { Ok(()) }
    fn destroy(&mut self) { self.gui_handle = None; }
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

pub struct SuperDuperMidSide;

impl Plugin for SuperDuperMidSide {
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

impl DefaultPluginFactory for SuperDuperMidSide {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.midside",
            plugin_display_name!("SuperDuper Mid/Side"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.1"))
        .with_description("Stereo width + mid/side gain via L-R sum/difference matrix")
        .with_features([AUDIO_EFFECT, STEREO, UTILITY])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: MidSide — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Mid/Side", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), None);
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

clack_export_entry!(SinglePluginEntry<SuperDuperMidSide>);

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}
