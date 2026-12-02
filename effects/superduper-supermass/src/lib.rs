//! SuperDuper Supermass — standalone CLAP plugin wrapping the Supermassive-style
//! cascade reverb from `synth-core`. Long shimmering ambient tail intended for
//! pads, cinematic textures, vocals over Trance/ambient productions.
//!
//! The reverb network itself is fixed-geometry (size/decay are baked at
//! activation time — fundsp graphs can't be resized in the audio thread
//! without reallocating). Runtime-tweakable parameters are:
//!
//!   - Mix    (dry/wet blend)
//!   - Width  (stereo width of the wet)
//!   - Drive  (input saturation feeding the reverb)
//!   - Tilt   (high-shelf tilt on the wet, brightness control)
//!   - Duck Amount / Attack / Release (same ducker as superduper-reverb)
//!
//! That keeps the heavy fundsp graph immutable during process() while still
//! giving the user enough control to sound-design without rebuilding.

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
    ParamDisplayWriter, ParamInfoWriter, PluginAudioProcessorParams,
    PluginMainThreadParams, PluginParams,
};
use clack_common::stream::{InputStream, OutputStream};
use clack_extensions::state::{PluginState, PluginStateImpl};

use clack_plugin::plugin::features::*;
use clack_plugin::prelude::*;
use fundsp::prelude::Net;
use std::ffi::CStr;
use std::sync::atomic::Ordering;
use superduper_dsp_sdk::{build_date, build_num, plugin_display_name, version_string};
use superduper_synth_core::dsp_blocks::{DcBlocker, Ducker, SmoothedParam, Tilt};
use superduper_synth_core::supermass;

// ---------------------------------------------------------------------------
// File-based debug logging (Dock-launched DAW swallows stderr).
// ---------------------------------------------------------------------------

fn init_logging() { superduper_dsp_sdk::log::init("supermass"); }
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Parameter table.
// ---------------------------------------------------------------------------

use superduper_dsp_sdk::clap_helpers::{ParamDef, SidechainSnapshot};

pub const PARAMS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"Mix",          min: 0.0, max: 1.0,  default: 0.3,  unit: ""   },
    ParamDef { id: 1, name: b"Width",        min: 0.0, max: 1.0,  default: 1.0,  unit: ""   },
    ParamDef { id: 2, name: b"Drive",        min: 0.0, max: 1.0,  default: 0.0,  unit: ""   },
    ParamDef { id: 3, name: b"Tilt",         min: -1.0, max: 1.0, default: 0.0,  unit: ""   },
    ParamDef { id: 4, name: b"Duck Amount",  min: 0.0, max: 24.0, default: 0.0,  unit: "dB" },
    ParamDef { id: 5, name: b"Duck Attack",  min: 1.0, max: 200.0, default: 5.0, unit: "ms" },
    ParamDef { id: 6, name: b"Duck Release", min: 10.0, max: 1000.0, default: 200.0, unit: "ms" },
];

pub const P_MIX: usize = 0;
pub const P_WIDTH: usize = 1;
pub const P_DRIVE: usize = 2;
pub const P_TILT: usize = 3;
pub const P_DUCK_AMOUNT: usize = 4;
pub const P_DUCK_ATTACK: usize = 5;
pub const P_DUCK_RELEASE: usize = 6;


// Ducker, Tilt, DcBlocker and SmoothedParam come from synth-core/dsp_blocks
// (imported above). Two-line types here used to be 60 lines duplicated
// between reverb and supermass — moved out once we had ≥2 effects sharing them.

// ---------------------------------------------------------------------------
// CLAP plugin
// ---------------------------------------------------------------------------

/// Atomics in Arc so the GUI thread holds its own clone (same pattern as
/// superduper-reverb).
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
    fn new() -> Self {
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

pub struct PluginMainThread<'a> {
    track_watch: superduper_synth_core::gui::TrackInfoWatch<'a>,
    shared: &'a PluginShared,
    gui_handle: Option<baseview::WindowHandle>,
    gui_resize: gui::ResizeBridge,
}

impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    net: Net,
    // DC blockers in front of the fundsp graph — same rationale as in the
    // Dattorro plate: a few sustained seconds of DC offset accumulates in the
    // FDN feedback loops and drowns the tail in a static hum.
    dc_l: DcBlocker,
    dc_r: DcBlocker,
    tilt_l: Tilt,
    tilt_r: Tilt,
    ducker: Ducker,
    smooth_mix: SmoothedParam,
    smooth_width: SmoothedParam,
    smooth_drive: SmoothedParam,
    smooth_tilt: SmoothedParam,
    smooth_duck: SmoothedParam,
    sc: SidechainSnapshot,
    sample_rate: f32,
}

impl PluginAudioProcessor<'_> {
    /// Silence the fundsp tails, filters and envelopes and snap the
    /// smoothers. The Net is ordered and allocated in activate(), so its
    /// reset() only clears buffers.
    fn clear_state(&mut self) {
        use fundsp::audiounit::AudioUnit;
        self.net.reset();
        self.dc_l = DcBlocker::default();
        self.dc_r = DcBlocker::default();
        self.tilt_l = Tilt::default();
        self.tilt_r = Tilt::default();
        self.ducker = Ducker::default();
        let load = |i: usize| self.shared.params[i].load(Ordering::Relaxed);
        self.smooth_mix = SmoothedParam::new(load(P_MIX));
        self.smooth_width = SmoothedParam::new(load(P_WIDTH));
        self.smooth_drive = SmoothedParam::new(load(P_DRIVE));
        self.smooth_tilt = SmoothedParam::new(load(P_TILT));
        self.smooth_duck = SmoothedParam::new(load(P_DUCK_AMOUNT));
    }
}

#[inline]
fn finite(x: f32) -> f32 { if x.is_finite() { x } else { 0.0 } }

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
        audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        shared.scope.set_sample_rate(audio_config.sample_rate as f32);
        slog!(
            "activate sr={}, frames={}..={}",
            audio_config.sample_rate, audio_config.min_frames_count, audio_config.max_frames_count
        );
        let mut net = supermass::build_wet();
        // Critical: tell the fundsp graph the actual sample rate. Without
        // this its reverb delay lines are sized for fundsp's default 44100.
        use fundsp::audiounit::AudioUnit;
        net.set_sample_rate(audio_config.sample_rate);
        // set_sample_rate orders the graph only when the rate differs from
        // fundsp's 44100 default; at 44.1 kHz the first tick() did it on the
        // audio thread, allocating. allocate() orders it (and pre-sizes every
        // unit) here instead.
        net.allocate();

        let max_frames = audio_config.max_frames_count as usize;
        // Snap smoothers to host-loaded values so first block isn't a fade-in.
        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
        Ok(Self {
            shared,
            net,
            dc_l: DcBlocker::default(),
            dc_r: DcBlocker::default(),
            tilt_l: Tilt::default(),
            tilt_r: Tilt::default(),
            ducker: Ducker::default(),
            smooth_mix: SmoothedParam::new(load(P_MIX)),
            smooth_width: SmoothedParam::new(load(P_WIDTH)),
            smooth_drive: SmoothedParam::new(load(P_DRIVE)),
            smooth_tilt: SmoothedParam::new(load(P_TILT)),
            smooth_duck: SmoothedParam::new(load(P_DUCK_AMOUNT)),
            sc: SidechainSnapshot::new(max_frames),
            sample_rate: audio_config.sample_rate as f32,
        })
    }

    /// Host reset (stop, relocate, render start): no tail from before.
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

        let mix = shared.params[P_MIX].load(Ordering::Relaxed);
        let width = shared.params[P_WIDTH].load(Ordering::Relaxed);
        let drive = shared.params[P_DRIVE].load(Ordering::Relaxed);
        let tilt = shared.params[P_TILT].load(Ordering::Relaxed);
        let duck_amount = shared.params[P_DUCK_AMOUNT].load(Ordering::Relaxed);
        let duck_attack = shared.params[P_DUCK_ATTACK].load(Ordering::Relaxed);
        let duck_release = shared.params[P_DUCK_RELEASE].load(Ordering::Relaxed);
        let sr = self.sample_rate;

        // ---- Step 1: snapshot sidechain (port 1). Never routed → dry key
        // fallback below; once routed, key silence means "no duck".
        let n_frames = (audio.frames_count() as usize).min(self.sc.l.len());
        let sc_present = self.sc.capture(&mut audio, 1)?;

        // ---- Step 2: process main port ----
        superduper_synth_core::effect::run_main_port(&**shared, &mut audio, |l_read, l_write, r| {
            let sc = if sc_present {
                Some((&self.sc.l[..n_frames], &self.sc.r[..n_frames]))
            } else {
                None
            };
            stereo_process(
                &mut self.net,
                &mut self.dc_l,
                &mut self.dc_r,
                &mut self.tilt_l,
                &mut self.tilt_r,
                &mut self.ducker,
                &mut self.smooth_mix,
                &mut self.smooth_width,
                &mut self.smooth_drive,
                &mut self.smooth_tilt,
                &mut self.smooth_duck,
                l_read, l_write, r, sc,
                sr, mix, width, drive, tilt,
                duck_amount, duck_attack, duck_release,
            );
        })?;

        Ok(ProcessStatus::Continue)
    }
}

#[allow(clippy::too_many_arguments)]
fn stereo_process(
    net: &mut Net,
    dc_l: &mut DcBlocker,
    dc_r: &mut DcBlocker,
    tilt_l: &mut Tilt,
    tilt_r: &mut Tilt,
    ducker: &mut Ducker,
    smooth_mix: &mut SmoothedParam,
    smooth_width: &mut SmoothedParam,
    smooth_drive: &mut SmoothedParam,
    smooth_tilt: &mut SmoothedParam,
    smooth_duck: &mut SmoothedParam,
    l_read: &[f32],
    l_write: &mut [f32],
    r: Option<(&[f32], &mut [f32])>,
    sc: Option<(&[f32], &[f32])>,
    sr: f32,
    mix_target: f32, width_target: f32, drive_target: f32, tilt_target: f32,
    duck_amount_target: f32, duck_attack: f32, duck_release: f32,
) {
    // Mono case.
    let Some((r_read, r_write)) = r else {
        let mut in_buf = [0.0_f32; 2];
        let mut out_buf = [0.0_f32; 2];
        use fundsp::audiounit::AudioUnit;
        for (i, (inp, o)) in l_read.iter().zip(l_write.iter_mut()).enumerate() {
            let mix = smooth_mix.step(mix_target, sr);
            let width = smooth_width.step(width_target, sr);
            let drive = smooth_drive.step(drive_target, sr);
            let tilt = smooth_tilt.step(tilt_target, sr);
            let duck_amount = smooth_duck.step(duck_amount_target, sr);

            let dry = finite(*inp);
            let key = finite(sc.map(|(s, _)| s.get(i).copied().unwrap_or(0.0)).unwrap_or(dry));
            let duck_gain = ducker.process(key, key, sr, duck_amount, duck_attack, duck_release);
            // DC block first, then drive — order matters because tanh on a
            // DC offset adds harmonics around DC that ALSO accumulate in the FDN.
            let cleaned = dc_l.process(dry);
            let driven = drive_sample(cleaned, drive);
            in_buf[0] = driven; in_buf[1] = driven;
            net.tick(&in_buf, &mut out_buf);
            if !(out_buf[0].is_finite() && out_buf[1].is_finite()) {
                recover(net, dc_l, dc_r, tilt_l, tilt_r, &mut out_buf);
            }
            let wet = tilt_l.process((out_buf[0] + out_buf[1]) * 0.5, sr, tilt);
            let final_out = dry * (1.0 - mix) + wet * width * duck_gain * mix;
            *o = final_out;
        }
        return;
    };

    let n = l_read.len().min(r_read.len());
    let mut in_buf = [0.0_f32; 2];
    let mut out_buf = [0.0_f32; 2];
    use fundsp::audiounit::AudioUnit;
    for i in 0..n {
        let mix = smooth_mix.step(mix_target, sr);
        let width = smooth_width.step(width_target, sr);
        let drive = smooth_drive.step(drive_target, sr);
        let tilt = smooth_tilt.step(tilt_target, sr);
        let duck_amount = smooth_duck.step(duck_amount_target, sr);

        // A non-finite sample would latch in the DC blocker and the FDN
        // loops forever (and NaN × (1 − Mix) kills the dry even at Mix 0).
        let dl = finite(l_read[i]);
        let dr = finite(r_read[i]);
        let (key_l, key_r) = match sc {
            Some((sl, sr_buf)) => (
                finite(sl.get(i).copied().unwrap_or(0.0)),
                finite(sr_buf.get(i).copied().unwrap_or(0.0)),
            ),
            None => (dl, dr),
        };
        let duck_gain = ducker.process(key_l, key_r, sr, duck_amount, duck_attack, duck_release);

        // DC block per channel, then drive.
        let cl = dc_l.process(dl);
        let cr = dc_r.process(dr);
        in_buf[0] = drive_sample(cl, drive);
        in_buf[1] = drive_sample(cr, drive);
        net.tick(&in_buf, &mut out_buf);
        if !(out_buf[0].is_finite() && out_buf[1].is_finite()) {
            recover(net, dc_l, dc_r, tilt_l, tilt_r, &mut out_buf);
        }

        let wet_l = tilt_l.process(out_buf[0], sr, tilt);
        let wet_r = tilt_r.process(out_buf[1], sr, tilt);

        let mono_w = (wet_l + wet_r) * 0.5;
        let final_wl = wet_l * width + mono_w * (1.0 - width);
        let final_wr = wet_r * width + mono_w * (1.0 - width);

        let out_l_sample = dl * (1.0 - mix) + final_wl * duck_gain * mix;
        l_write[i] = out_l_sample;
        let out_r_sample = dr * (1.0 - mix) + final_wr * duck_gain * mix;
        r_write[i] = out_r_sample;
    }
}

/// Last line of defence (a non-finite param reached the graph): clear the
/// tails rather than recirculate NaN until the next activate().
#[cold]
fn recover(net: &mut Net, dc_l: &mut DcBlocker, dc_r: &mut DcBlocker, tilt_l: &mut Tilt, tilt_r: &mut Tilt, out: &mut [f32; 2]) {
    use fundsp::audiounit::AudioUnit;
    net.reset();
    *dc_l = DcBlocker::default();
    *dc_r = DcBlocker::default();
    *tilt_l = Tilt::default();
    *tilt_r = Tilt::default();
    *out = [0.0; 2];
}

#[inline]
fn drive_sample(x: f32, amount: f32) -> f32 {
    if amount <= 0.001 { return x; }
    let g = 1.0 + amount * 4.0;
    (x * g).tanh() / (1.0 + 0.5 * amount)
}

// ---------------------------------------------------------------------------
// Audio ports (main I/O + sidechain) and params extensions.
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
    fn display_text<W: core::fmt::Write>(&mut self, param_id: ClapId, value: f64, writer: &mut W) -> core::fmt::Result {
        ParamDef::write_display(PARAMS, param_id, value, writer)
    }
}

impl PluginMainThreadParams for PluginMainThread<'_> {
    fn count(&mut self) -> u32 { PARAMS.len() as u32 }

    fn get_info(&mut self, param_index: u32, info: &mut ParamInfoWriter) {
        ParamDef::write_info(PARAMS, param_index, info);
    }

    fn get_value(&mut self, param_id: ClapId) -> Option<f64> {
        let i = param_id.get() as usize;
        self.shared.params.get(i).map(|a| a.load(Ordering::Relaxed) as f64)
    }

    fn value_to_text(&mut self, param_id: ClapId, value: f64, writer: &mut ParamDisplayWriter) -> core::fmt::Result {
        self.display_text(param_id, value, writer)
    }

    fn text_to_value(&mut self, param_id: ClapId, text: &CStr) -> Option<f64> {
        superduper_dsp_sdk::clap_helpers::ParamDef::text_to_value_by_display(PARAMS, param_id, text, |v, s| self.display_text(param_id, v, s))
    }

    fn flush(&mut self, input_events: &InputEvents, _output_events: &mut OutputEvents) {
        apply_param_events(self.shared, input_events);
    }
}

impl PluginAudioProcessorParams for PluginAudioProcessor<'_> {
    fn flush(&mut self, input_events: &InputEvents, _output_events: &mut OutputEvents) {
        apply_param_events(self.shared, input_events);
    }
}

// ---------------------------------------------------------------------------
// CLAP state — params + bypass through the shared SDK helper. Without this
// REAPER drops everything when saving the project / FX chain preset.
// ---------------------------------------------------------------------------

superduper_dsp_sdk::simple_state_impl!(PluginMainThread<'_>);


// ---------------------------------------------------------------------------
// Factory
// ---------------------------------------------------------------------------

pub struct SuperDuperSupermass;

impl Plugin for SuperDuperSupermass {
    type AudioProcessor<'a> = PluginAudioProcessor<'a>;
    type Shared<'a> = PluginShared;
    type MainThread<'a> = PluginMainThread<'a>;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _shared: Option<&Self::Shared<'_>>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginParams>()
            .register::<PluginState>()
            .register::<clack_extensions::gui::PluginGui>()
            .register::<clack_extensions::track_info::PluginTrackInfo>();
    }
}

impl DefaultPluginFactory for SuperDuperSupermass {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.supermass",
            plugin_display_name!("SuperDuper Supermass"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.1"))
        .with_description("Valhalla Supermassive-style cascade reverb")
        .with_features([AUDIO_EFFECT, STEREO, REVERB])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: Supermass — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Supermass", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), None);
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

// ===========================================================================
// CLAP GUI extension — embedded egui_baseview window.
// ===========================================================================

use clack_extensions::gui::{
    AspectRatioStrategy, GuiApiType, GuiConfiguration, GuiResizeHints, GuiSize, PluginGuiImpl,
    Window as ClapGuiWindow,
};
use std::sync::atomic::Ordering as AtomicOrdering;

impl PluginGuiImpl for PluginMainThread<'_> {
    fn is_api_supported(&mut self, config: GuiConfiguration) -> bool {
        if config.is_floating { return false; }
        config.api_type == GuiApiType::COCOA
            || config.api_type == GuiApiType::WIN32
            || config.api_type == GuiApiType::X11
    }

    fn get_preferred_api(&mut self) -> Option<GuiConfiguration<'_>> {
        let api_type = if cfg!(target_os = "macos") {
            GuiApiType::COCOA
        } else if cfg!(target_os = "windows") {
            GuiApiType::WIN32
        } else {
            GuiApiType::X11
        };
        Some(GuiConfiguration { api_type, is_floating: false })
    }

    fn create(&mut self, _config: GuiConfiguration) -> Result<(), PluginError> {
        slog!("gui::create");
        Ok(())
    }

    fn destroy(&mut self) {
        slog!("gui::destroy");
        self.gui_handle = None;
    }

    fn set_scale(&mut self, _scale: f64) -> Result<(), PluginError> { Ok(()) }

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

    fn adjust_size(&mut self, size: GuiSize) -> Option<GuiSize> {
        Some(GuiSize {
            width: size.width.clamp(gui::MIN_WIDTH, gui::MAX_WIDTH),
            height: size.height.clamp(gui::MIN_HEIGHT, gui::MAX_HEIGHT),
        })
    }

    fn set_size(&mut self, size: GuiSize) -> Result<(), PluginError> {
        let w = size.width.clamp(gui::MIN_WIDTH, gui::MAX_WIDTH);
        let h = size.height.clamp(gui::MIN_HEIGHT, gui::MAX_HEIGHT);
        self.gui_resize.0.store(w, AtomicOrdering::Relaxed);
        self.gui_resize.1.store(h, AtomicOrdering::Relaxed);
        Ok(())
    }

    fn set_parent(&mut self, window: ClapGuiWindow) -> Result<(), PluginError> {
        slog!("gui::set_parent (api={:?})", window.api_type());
        let shared = self.shared.shared_handle();
        let handle = gui::open_window(&window, shared, self.gui_resize.clone());
        self.gui_handle = Some(handle);
        Ok(())
    }

    fn set_transient(&mut self, _window: ClapGuiWindow) -> Result<(), PluginError> { Ok(()) }
    fn show(&mut self) -> Result<(), PluginError> { slog!("gui::show"); Ok(()) }
    fn hide(&mut self) -> Result<(), PluginError> { slog!("gui::hide"); Ok(()) }
}

clack_export_entry!(SinglePluginEntry<SuperDuperSupermass>);

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}

#[cfg(test)]
mod fix_tests {
    use super::*;
    use fundsp::audiounit::AudioUnit;

    /// reset() (clear_state) silences the 15 s / 28 s tails.
    #[test]
    fn clear_state_silences_the_tail() {
        let shared = PluginShared::new();
        let mut net = supermass::build_wet();
        net.set_sample_rate(48_000.0);
        net.allocate();
        let mut p = PluginAudioProcessor {
            shared: &shared, net,
            dc_l: DcBlocker::default(), dc_r: DcBlocker::default(),
            tilt_l: Tilt::default(), tilt_r: Tilt::default(), ducker: Ducker::default(),
            smooth_mix: SmoothedParam::new(1.0), smooth_width: SmoothedParam::new(1.0),
            smooth_drive: SmoothedParam::new(0.0), smooth_tilt: SmoothedParam::new(0.0),
            smooth_duck: SmoothedParam::new(0.0),
            sc: SidechainSnapshot::new(512), sample_rate: 48_000.0,
        };
        let mut out = [0.0f32; 2];
        for i in 0..4800 {
            let x = if i % 2 == 0 { 0.5 } else { -0.5 } * if i < 2400 { 1.0 } else { 0.0 };
            p.net.tick(&[x, x], &mut out);
        }
        let mut tail = 0.0f32;
        for _ in 0..96_000 { p.net.tick(&[0.0, 0.0], &mut out); tail = tail.max(out[0].abs()); }
        assert!(tail > 1e-4, "no tail to clear ({tail})");
        p.clear_state();
        for _ in 0..4800 {
            p.net.tick(&[0.0, 0.0], &mut out);
            assert!(out[0].abs() < 1e-9 && out[1].abs() < 1e-9, "tail survived reset: {out:?}");
        }
    }
}
