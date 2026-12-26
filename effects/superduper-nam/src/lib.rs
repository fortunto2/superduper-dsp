//! SuperDuper NAM — Neural Amp Modeler plugin.
//!
//! Runs a small WaveNet (built into [`superduper_synth_core::nam`]) per
//! sample on each channel. Ships with a built-in hand-tuned "Warm Tube"
//! model so the plugin sounds like something out of the box — community
//! `.nam` loading is wired up but the canonical weight-fanout from the
//! NAM 0.5.x format is still in progress (parsing succeeds, weights are
//! validated, but full population of all layer tensors is a future
//! revision).
//!
//! Signal chain (per channel, per sample):
//!   in → Input gain → WaveNet (4 layers, 8 channels, dilations 1/2/4/8)
//!      → Output gain → Mix(dry/wet)

#![allow(clippy::missing_safety_doc)]

pub mod gui;
pub mod presets;

use atomic_float::AtomicF32;
use clack_common::stream::{InputStream, OutputStream};
use clack_common::utils::ClapId;
use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
    PluginAudioPortsImpl,
};
use clack_extensions::params::{
    ParamDisplayWriter, ParamInfoWriter, PluginAudioProcessorParams, PluginMainThreadParams,
    PluginParams,
};
use clack_extensions::state::{PluginState, PluginStateImpl};

use clack_plugin::plugin::features::*;
use clack_plugin::prelude::*;
use std::ffi::CStr;
use std::sync::atomic::Ordering;
use superduper_dsp_sdk::clap_helpers::ParamDef;
use superduper_dsp_sdk::{build_date, build_num, plugin_display_name, version_string};
use superduper_synth_core::dsp_blocks::{DcBlocker, SmoothedParam};
use superduper_synth_core::nam::{Activation, LayerArrayParams, NamModel, WaveNet};

fn init_logging() {
    superduper_dsp_sdk::log::init("nam");
}
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Built-in model dimensions. Mirrors NAM "Lite" topology (channels=8,
// 4 dilations × 2 stacks) — ~1100 weights, well under 1% CPU at 48 kHz.
// ---------------------------------------------------------------------------

fn make_default_net() -> NamModel {
    let stacks = vec![
        LayerArrayParams {
            input_size: 1,
            condition_size: 1,
            channels: 8,
            bottleneck: 8,
            head_size: 4,
            head_kernel_size: 1,
            head_bias: false,
            kernel: 3,
            dilations: vec![1, 2, 4, 8],
            gating_mode: superduper_synth_core::nam::GatingMode::None,
            activation: Activation::Tanh,
            secondary_activation: Activation::Sigmoid,
            layer1x1_active: true,
            head1x1_out_channels: None,
        },
        LayerArrayParams {
            input_size: 8,
            condition_size: 1,
            channels: 8,
            bottleneck: 8,
            head_size: 1,
            head_kernel_size: 1,
            head_bias: true,
            kernel: 3,
            dilations: vec![1, 2, 4, 8],
            gating_mode: superduper_synth_core::nam::GatingMode::None,
            activation: Activation::Tanh,
            secondary_activation: Activation::Sigmoid,
            layer1x1_active: true,
            head1x1_out_channels: None,
        },
    ];
    let mut n = WaveNet::from_params(1, &stacks, 0.5);
    n.hand_tune_tube_preamp();
    NamModel::WaveNet(n)
}

/// Try to load a `.nam` file off the main thread. Returns the parsed
/// model (WaveNet or LSTM) plus a user-friendly name (the file stem).
pub fn try_load_nam(
    path: &std::path::Path,
) -> Result<(NamModel, String, f32), Box<dyn std::error::Error>> {
    let text = std::fs::read_to_string(path)?;
    let file = superduper_synth_core::nam::load_from_json(&text)?;
    let model = NamModel::from_nam_file(&file)?;
    let rate = file.training_rate().unwrap_or(DEFAULT_MODEL_RATE);
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("model")
        .to_string();
    Ok((model, name, rate))
}

pub const DEFAULT_MODEL_RATE: f32 = 48_000.0;

/// The model runs at the host rate with no resampling, so a capture trained at another
/// rate plays with its time constants and frequency response scaled by host/model.
/// Returns the warning the GUI shows, `None` when the rates agree.
pub fn rate_mismatch(model_sr: f32, host_sr: f32) -> Option<String> {
    if model_sr <= 0.0 || host_sr <= 0.0 || (model_sr - host_sr).abs() < 1.0 {
        return None;
    }
    let pct = (host_sr / model_sr - 1.0) * 100.0;
    Some(format!(
        "model trained at {:.1} kHz, project runs {:.1} kHz: tone shifted {:+.0}% (no resampling)",
        model_sr / 1000.0,
        host_sr / 1000.0,
        pct
    ))
}

// ---------------------------------------------------------------------------
// Params (FROZEN once shipped — order/IDs cannot change)
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"Input",  min: -24.0, max: 24.0, default: 0.0,  unit: "dB" },
    // Scales the WaveNet input projection weights, pushing the network
    // further into its non-linear region without changing the model
    // weights themselves. 1 = nominal, >1 = harder drive, <1 = clean.
    ParamDef { id: 1, name: b"Drive",  min: 0.0,   max: 12.0, default: 3.0,  unit: "dB" },
    ParamDef { id: 2, name: b"Output", min: -24.0, max: 24.0, default: 0.0,  unit: "dB" },
    ParamDef { id: 3, name: b"Mix",    min: 0.0,   max: 1.0,  default: 1.0,  unit: ""   },
    // Tone tilt applied after the network — same one-pole shelf as the
    // saturator's Tilt block. Positive = brighter, negative = darker.
    ParamDef { id: 4, name: b"Tone",   min: -1.0,  max: 1.0,  default: 0.0,  unit: ""   },
];

pub const P_INPUT: usize = 0;
pub const P_DRIVE: usize = 1;
pub const P_OUTPUT: usize = 2;
pub const P_MIX: usize = 3;
pub const P_TONE: usize = 4;

// ---------------------------------------------------------------------------
// Shared (Arc to GUI thread)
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
    /// Last NAM file the user picked. GUI displays it; the audio
    /// thread doesn't read it (loading happens off-thread on the main
    /// thread and swaps the WaveNet via the message channel below).
    pub current_model_name: parking_lot::Mutex<String>,
    /// Drop-box for a freshly-loaded model. Main thread parses a
    /// `.nam` file and `lock + store` here. Audio thread `try_lock`s
    /// once per `process()`; if `Some`, swap into the live net.
    pub pending_net: parking_lot::Mutex<Option<NamModel>>,
    /// The model the audio thread swapped out. Freeing it there (megabytes of weight
    /// Vecs) would xrun, so it parks here and is dropped by the next `queue_model` call
    /// on the main/GUI thread, or with the plugin.
    pub retired_net: parking_lot::Mutex<Option<NamModel>>,
    /// File of the model the user chose (`None` = the built-in preamp). Saved in the
    /// project and reloaded by `activate`, so a reopened project, a sample-rate change
    /// or an offline render keeps the model instead of reverting to the default.
    pub current_model_path: parking_lot::Mutex<Option<std::path::PathBuf>>,
    /// With no path set, `activate` may take the library default. False once a model was
    /// queued, a state chose one, or `activate` settled on the built-in preamp.
    use_library: std::sync::atomic::AtomicBool,
    loaded_stamp: parking_lot::Mutex<Option<(u64, std::time::SystemTime)>>,
    /// Rate the current model was trained at, and the host's, for the mismatch warning.
    pub model_sr: AtomicF32,
    pub host_sr: AtomicF32,
}

fn stamp(path: &std::path::Path) -> Option<(u64, std::time::SystemTime)> {
    let m = path.metadata().ok()?;
    Some((m.len(), m.modified().ok()?))
}

const BUILTIN_NAME: &str = "Warm Tube (built-in)";

/// No key predates model recall. JSON null is an explicit choice of Warm Tube.
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum ModelChoice {
    Saved(Option<std::path::PathBuf>),
    #[default]
    #[serde(skip)]
    Legacy,
}

impl ModelChoice {
    fn is_legacy(&self) -> bool {
        matches!(self, Self::Legacy)
    }
}

fn library_default() -> Option<std::path::PathBuf> {
    if std::env::var_os("SUPERDUPER_NAM_FACTORY").is_some() {
        return None;
    }
    let path = superduper_synth_core::home_dir()
        .join(".superduper-dsp/nam/wavenet_a1_standard.nam");
    path.exists().then_some(path)
}

#[derive(serde::Serialize, serde::Deserialize)]
struct NamState {
    #[serde(flatten)]
    base: superduper_dsp_sdk::clap_helpers::SimpleState,
    #[serde(default, skip_serializing_if = "ModelChoice::is_legacy")]
    model_path: ModelChoice,
}

fn fallback_name(path: &std::path::Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("model");
    let reason = if path.exists() { "not supported" } else { "not found" };
    format!("{BUILTIN_NAME}: {stem} {reason}")
}

impl SharedParamsInner {
    /// Hand a freshly parsed model to the audio thread (main/GUI thread only). The model
    /// the previous swap retired is freed here, off the audio thread.
    pub fn queue_model(&self, net: NamModel, name: String, path: Option<std::path::PathBuf>, rate: f32) {
        self.use_library.store(false, Ordering::Relaxed);
        *self.loaded_stamp.lock() = path.as_deref().and_then(stamp);
        self.model_sr.store(rate, Ordering::Relaxed);
        drop(self.retired_net.lock().take());
        *self.pending_net.lock() = Some(net);
        *self.current_model_name.lock() = name;
        *self.current_model_path.lock() = path;
    }

    /// The model `activate` starts with (main thread): one queued by the GUI or a state
    /// load, else the saved file, else the library default, else the built-in preamp.
    /// The GUI name always matches what is returned.
    pub fn startup_model(&self) -> NamModel {
        if let Some(net) = self.pending_net.lock().take() {
            return net;
        }
        let chosen = self.current_model_path.lock().clone();
        if let Some(path) = chosen {
            *self.loaded_stamp.lock() = None;
            match try_load_nam(&path) {
                Ok((net, name, rate)) => {
                    *self.loaded_stamp.lock() = stamp(&path);
                    *self.current_model_name.lock() = name;
                    self.model_sr.store(rate, Ordering::Relaxed);
                    return net;
                }
                Err(e) => {
                    slog!("activate: saved model {:?} failed: {}", path, e);
                    *self.current_model_name.lock() = fallback_name(&path);
                    self.model_sr.store(DEFAULT_MODEL_RATE, Ordering::Relaxed);
                    return make_default_net();
                }
            }
        }
        // `SUPERDUPER_NAM_FACTORY=1` skips the library so the plugin always boots on
        // the built-in preamp. Tests set it: a snapshot recorded with a model from one
        // machine's ~/.superduper-dsp fails on every machine without it.
        if let Some(lib) = library_default().filter(|_| self.use_library.load(Ordering::Relaxed)) {
            if let Ok((net, name, rate)) = try_load_nam(&lib) {
                slog!("activate: loaded {} ({} params)", name, net.param_count());
                *self.current_model_name.lock() = name;
                self.model_sr.store(rate, Ordering::Relaxed);
                // Remember it, so the project recalls this file and not whatever the
                // library default is on the machine that reopens it.
                *self.loaded_stamp.lock() = stamp(&lib);
                *self.current_model_path.lock() = Some(lib);
                return net;
            }
            slog!("activate: failed to load {:?}", lib);
        }
        self.use_library.store(false, Ordering::Relaxed);
        *self.current_model_name.lock() = BUILTIN_NAME.into();
        // The built-in preamp was hand-tuned at 48 kHz.
        self.model_sr.store(DEFAULT_MODEL_RATE, Ordering::Relaxed);
        make_default_net()
    }

    pub fn save_state_json(&self) -> String {
        let state = NamState {
            base: superduper_dsp_sdk::clap_helpers::SimpleState::capture(
                &self.params,
                self.bypass.load(Ordering::Relaxed),
                self.active_preset.load(Ordering::Relaxed),
                &self.scope.key_track.lock(),
            ),
            // Saved before `activate` chose: leave the choice to the next one.
            model_path: match self.current_model_path.lock().clone() {
                None if self.use_library.load(Ordering::Relaxed) => ModelChoice::Legacy,
                path => ModelChoice::Saved(path),
            },
        };
        serde_json::to_string(&state).unwrap_or_default()
    }

    /// Restore a saved state (main thread). The saved model is parsed here and queued
    /// for the audio thread (or for `activate`, if processing has not started).
    pub fn load_state_json(&self, json: &str) -> Result<(), &'static str> {
        let state: NamState = serde_json::from_str(json).map_err(|_| "state JSON read error")?;
        state.base.restore_params(&self.params)?;
        self.bypass.store(state.base.bypass, Ordering::Relaxed);
        self.active_preset.store(state.base.active_preset, Ordering::Relaxed);
        *self.scope.key_track.lock() = state.base.key_track;
        self.use_library.store(state.model_path.is_legacy(), Ordering::Relaxed);
        let path = match state.model_path {
            ModelChoice::Saved(path) => path,
            // Activation chooses the library for an old project. Replace a live
            // or queued model now, since activation would take that one first.
            ModelChoice::Legacy if self.current_model_path.lock().is_some()
                || self.pending_net.lock().is_some() => library_default(),
            ModelChoice::Legacy => None,
        };
        let Some(path) = path else {
            // Replace a pending capture too, even if the audio thread hasn't taken it.
            if self.current_model_path.lock().is_some() {
                self.queue_model(make_default_net(), BUILTIN_NAME.into(), None, DEFAULT_MODEL_RATE);
            }
            return Ok(());
        };
        let before = stamp(&path);
        if before.is_some() && before == *self.loaded_stamp.lock()
            && self.current_model_path.lock().as_ref() == Some(&path) {
            return Ok(());
        }
        match try_load_nam(&path) {
            Ok((net, name, rate)) => {
                self.queue_model(net, name, Some(path), rate);
                *self.loaded_stamp.lock() = before;
            }
            Err(e) => {
                // Keep the path, so saving again on this machine does not lose it.
                slog!("state: model {:?} failed: {}", path, e);
                self.queue_model(make_default_net(), fallback_name(&path), Some(path), DEFAULT_MODEL_RATE);
                *self.loaded_stamp.lock() = None;
            }
        }
        Ok(())
    }
}

/// Audio-thread half of a model swap. Nothing is ever dropped here: the outgoing model
/// goes to `retired_net`, and while that slot is busy or still full it waits in `held`
/// and no new model is taken.
fn swap_pending_model(shared: &SharedParamsInner, net: &mut NamModel, held: &mut Option<NamModel>) {
    fn retire(shared: &SharedParamsInner, held: &mut Option<NamModel>) {
        if held.is_none() {
            return;
        }
        if let Some(mut slot) = shared.retired_net.try_lock() {
            if slot.is_none() {
                *slot = held.take();
            }
        }
    }
    retire(shared, held);
    if held.is_some() {
        return;
    }
    if let Some(mut guard) = shared.pending_net.try_lock() {
        if let Some(new_net) = guard.take() {
            *held = Some(std::mem::replace(net, new_net));
        }
    }
    retire(shared, held);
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
                current_model_name: parking_lot::Mutex::new(BUILTIN_NAME.into()),
                pending_net: parking_lot::Mutex::new(None),
                retired_net: parking_lot::Mutex::new(None),
                current_model_path: parking_lot::Mutex::new(None),
                use_library: std::sync::atomic::AtomicBool::new(true),
                loaded_stamp: parking_lot::Mutex::new(None),
                model_sr: AtomicF32::new(DEFAULT_MODEL_RATE),
                host_sr: AtomicF32::new(DEFAULT_MODEL_RATE),
            }),
        }
    }
    pub fn shared_handle(&self) -> SharedParams {
        std::sync::Arc::clone(&self.inner)
    }
}

impl Default for PluginShared {
    fn default() -> Self {
        Self::new()
    }
}

impl std::ops::Deref for PluginShared {
    type Target = SharedParamsInner;
    fn deref(&self) -> &SharedParamsInner {
        &self.inner
    }
}

superduper_synth_core::impl_shared_host!(SharedParamsInner);
impl<'a> clack_plugin::plugin::PluginShared<'a> for PluginShared {}

// ---------------------------------------------------------------------------
// Plugin audio processor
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
    /// Two independent network instances — one per channel. Each holds
    /// its own ring-buffer state so left/right run truly in parallel
    /// without phasing artefacts from shared internal history.
    net_l: NamModel,
    /// Outgoing model waiting for a free `retired_net` slot (see `swap_pending_model`).
    held_net: Option<NamModel>,
    dc_l: DcBlocker,
    dc_r: DcBlocker,
    /// Tilt EQ post-network for tone shaping.
    tilt_l: superduper_synth_core::dsp_blocks::Tilt,
    tilt_r: superduper_synth_core::dsp_blocks::Tilt,
    smooth_input: SmoothedParam,
    smooth_drive: SmoothedParam,
    smooth_output: SmoothedParam,
    smooth_mix: SmoothedParam,
    smooth_tone: SmoothedParam,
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
        audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        shared.scope.set_sample_rate(audio_config.sample_rate as f32);
        slog!("activate sr={}", audio_config.sample_rate);
        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
        // The user's model (queued, or saved in the project), not a fresh default:
        // a sample-rate change or an offline render re-activates the plugin.
        let net = shared.startup_model();
        shared.host_sr.store(audio_config.sample_rate as f32, Ordering::Relaxed);
        if let Some(w) = rate_mismatch(shared.model_sr.load(Ordering::Relaxed), audio_config.sample_rate as f32) {
            slog!("activate: {w}");
        }
        Ok(Self {
            shared,
            net_l: net,
            held_net: None,
            dc_l: DcBlocker::default(),
            dc_r: DcBlocker::default(),
            tilt_l: superduper_synth_core::dsp_blocks::Tilt::default(),
            tilt_r: superduper_synth_core::dsp_blocks::Tilt::default(),
            smooth_input: SmoothedParam::new(load(P_INPUT)),
            smooth_drive: SmoothedParam::new(load(P_DRIVE)),
            smooth_output: SmoothedParam::new(load(P_OUTPUT)),
            smooth_mix: SmoothedParam::new(load(P_MIX)),
            smooth_tone: SmoothedParam::new(load(P_TONE)),
            sample_rate: audio_config.sample_rate as f32,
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

        // Swap in a freshly loaded model if the main thread dropped one
        // into the pending box (try_lock: a GUI mid-load keeps the current net).
        // The old model is parked, never freed here.
        swap_pending_model(shared, &mut self.net_l, &mut self.held_net);

        let input_target = shared.params[P_INPUT].load(Ordering::Relaxed);
        let drive_target = shared.params[P_DRIVE].load(Ordering::Relaxed);
        let output_target = shared.params[P_OUTPUT].load(Ordering::Relaxed);
        let mix_target = shared.params[P_MIX].load(Ordering::Relaxed);
        let tone_target = shared.params[P_TONE].load(Ordering::Relaxed);
        let sr = self.sample_rate;

        // Run the network ONCE per sample on a mono sum (L+R)/2 and
        // copy the wet result back to both channels. NAM models are
        // trained on mono guitar / vocal feeds — sdatkinson's own
        // plugin does the same. Halves CPU (was 2× independent net
        // instances per sample) and matches expected behaviour:
        // dropping a stereo bus into a guitar amp doesn't give you a
        // wider stereo amp, it gives you a mono amp on summed signal.
        // Dry path stays stereo so Mix < 1 preserves the original
        // image untouched.
        superduper_synth_core::effect::run_ports(&**shared, &mut audio, |read_l, write_l, r| {
            process_stereo_mono_net(
                &mut self.net_l,
                &mut self.dc_l,
                &mut self.dc_r,
                &mut self.tilt_l,
                &mut self.tilt_r,
                &mut self.smooth_input,
                &mut self.smooth_drive,
                &mut self.smooth_output,
                &mut self.smooth_mix,
                &mut self.smooth_tone,
                read_l, write_l, r,
                sr,
                input_target,
                drive_target,
                output_target,
                mix_target,
                tone_target,
            );
        })
    }

    fn reset(&mut self) {
        self.clear_state();
    }
}

#[inline]
fn finite_or_zero(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

#[allow(clippy::too_many_arguments)]
fn process_stereo_mono_net(
    net: &mut NamModel,
    dc_l: &mut DcBlocker,
    dc_r: &mut DcBlocker,
    tilt_l: &mut superduper_synth_core::dsp_blocks::Tilt,
    tilt_r: &mut superduper_synth_core::dsp_blocks::Tilt,
    smooth_input: &mut SmoothedParam,
    smooth_drive: &mut SmoothedParam,
    smooth_output: &mut SmoothedParam,
    smooth_mix: &mut SmoothedParam,
    smooth_tone: &mut SmoothedParam,
    // Takes the iterator itself: collecting into a Vec allocated once per
    // block for no reason other than to call .into_iter() on it again.
    read_l: &[f32],
    write_l: &mut [f32],
    r: Option<(&[f32], &mut [f32])>,
    sr: f32,
    input_target: f32,
    drive_target: f32,
    output_target: f32,
    mix_target: f32,
    tone_target: f32,
) {
    let (read_r, write_r): (&[f32], Option<&mut [f32]>) = match r {
        Some((rr, rw)) => (rr, Some(rw)),
        None => (read_l, None),
    };

    let n = read_l.len();
    let mut maybe_write_r = write_r;
    for i in 0..n {
        // A non-finite input sample (a broken upstream plugin) is treated as
        // silence: the DC blocker, tilt and recurrent model state are IIR and
        // would otherwise hold the NaN forever, even at Mix 0.
        let dry_l = finite_or_zero(read_l[i]);
        let dry_r = if read_r.len() == n { finite_or_zero(read_r[i]) } else { dry_l };

        let in_db = smooth_input.step(input_target, sr);
        let drv_db = smooth_drive.step(drive_target, sr);
        let out_db = smooth_output.step(output_target, sr);
        let mix = smooth_mix.step(mix_target, sr);
        let tone = smooth_tone.step(tone_target, sr);
        let in_lin = 10f32.powf(in_db / 20.0);
        let drv_lin = 10f32.powf(drv_db / 20.0);
        let out_lin = 10f32.powf(out_db / 20.0);

        // Mono inference path — sum L+R, DC-block, drive into network.
        let dry_mid = (dry_l + dry_r) * 0.5;
        let cleaned = dc_l.process(dry_mid);
        let _ = dc_r.process(dry_mid); // keep state in sync (zero-input idle)
        let x_in = cleaned * in_lin * drv_lin;
        let mut y_net = net.process_wet(x_in);
        if !y_net.is_finite() {
            // The model itself blew up (a bad .nam, an unstable LSTM): restart
            // it from silence rather than latch NaN into everything after it.
            net.reset();
            *dc_l = DcBlocker::default();
            *dc_r = DcBlocker::default();
            *tilt_l = Default::default();
            *tilt_r = Default::default();
            y_net = 0.0;
        }

        // Tone tilt + output gain applied per channel so a future stereo
        // tone control still works; today they're identical because both
        // tilts see the same input.
        let wet_l = tilt_l.process(y_net, sr, tone) * out_lin;
        let wet_r = tilt_r.process(y_net, sr, tone) * out_lin;

        let mixed_l = dry_l * (1.0 - mix) + wet_l * mix;
        let mixed_r = dry_r * (1.0 - mix) + wet_r * mix;

        write_l[i] = mixed_l;
        if let Some(ref mut w) = maybe_write_r {
            w[i] = mixed_r;
        }
    }
}

// ---------------------------------------------------------------------------
// CLAP extensions
// ---------------------------------------------------------------------------

impl PluginAudioPortsImpl for PluginMainThread<'_> {
    fn count(&mut self, _is_input: bool) -> u32 {
        1
    }
    fn get(&mut self, _index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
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
    fn count(&mut self) -> u32 {
        PARAMS.len() as u32
    }
    fn get_info(&mut self, idx: u32, info: &mut ParamInfoWriter) {
        ParamDef::write_info(PARAMS, idx, info);
    }
    fn get_value(&mut self, id: ClapId) -> Option<f64> {
        let i = id.get() as usize;
        self.shared
            .params
            .get(i)
            .map(|a| a.load(Ordering::Relaxed) as f64)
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

impl PluginAudioProcessor<'_> {
    /// Zero every bit of DSP state (CLAP `reset`, transport restarts).
    fn clear_state(&mut self) {
        self.net_l.reset();
        self.dc_l = DcBlocker::default();
        self.dc_r = DcBlocker::default();
        self.tilt_l = Default::default();
        self.tilt_r = Default::default();
    }
}

impl PluginAudioProcessorParams for PluginAudioProcessor<'_> {
    fn flush(&mut self, ev: &InputEvents, _out: &mut OutputEvents) {
        apply_param_events(self.shared, ev);
    }
}

impl PluginStateImpl for PluginMainThread<'_> {
    fn save(&mut self, output: &mut OutputStream) -> Result<(), PluginError> {
        use std::io::Write;
        output
            .write_all(self.shared.save_state_json().as_bytes())
            .map_err(|_| PluginError::Message("state write error"))
    }

    fn load(&mut self, input: &mut InputStream) -> Result<(), PluginError> {
        use std::io::Read;
        let mut json = String::new();
        input.read_to_string(&mut json).map_err(|_| PluginError::Message("state read error"))?;
        self.shared.load_state_json(&json).map_err(PluginError::Message)?;
        // The values changed under the host: tell it (CLAP state contract).
        self.track_watch.rescan_param_values();
        Ok(())
    }
}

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
        if c.is_floating {
            return false;
        }
        c.api_type == GuiApiType::COCOA
            || c.api_type == GuiApiType::WIN32
            || c.api_type == GuiApiType::X11
    }
    fn get_preferred_api(&mut self) -> Option<GuiConfiguration<'_>> {
        let api_type = if cfg!(target_os = "macos") {
            GuiApiType::COCOA
        } else if cfg!(target_os = "windows") {
            GuiApiType::WIN32
        } else {
            GuiApiType::X11
        };
        Some(GuiConfiguration {
            api_type,
            is_floating: false,
        })
    }
    fn create(&mut self, _: GuiConfiguration) -> Result<(), PluginError> {
        Ok(())
    }
    fn destroy(&mut self) {
        self.gui_handle = None;
    }
    fn set_scale(&mut self, _: f64) -> Result<(), PluginError> {
        Ok(())
    }
    fn get_size(&mut self) -> Option<GuiSize> {
        Some(GuiSize {
            width: self.gui_resize.0.load(AtomicOrdering::Relaxed),
            height: self.gui_resize.1.load(AtomicOrdering::Relaxed),
        })
    }
    fn can_resize(&mut self) -> bool {
        true
    }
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
    fn set_transient(&mut self, _: ClapGuiWindow) -> Result<(), PluginError> {
        Ok(())
    }
    fn show(&mut self) -> Result<(), PluginError> {
        Ok(())
    }
    fn hide(&mut self) -> Result<(), PluginError> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Factory
// ---------------------------------------------------------------------------

pub struct SuperDuperNam;

impl Plugin for SuperDuperNam {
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

impl DefaultPluginFactory for SuperDuperNam {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.nam",
            plugin_display_name!("SuperDuper NAM"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.1"))
        .with_description("Neural Amp Modeler — WaveNet inference tube/preamp emulation.")
        .with_features([AUDIO_EFFECT, STEREO, DISTORTION])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!(
            "new_shared: NAM — build {} ({})",
            build_num!(),
            build_date!()
        );
        let shared = PluginShared::new();
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper NAM", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), None);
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

clack_export_entry!(SinglePluginEntry<SuperDuperNam>);

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model swap must never drop the outgoing model on the audio thread: it lands in
    /// `retired_net`, and while that slot is full the swap waits.
    #[test]
    fn model_swap_parks_the_old_model_instead_of_dropping_it() {
        let shared = PluginShared::new();
        let mut net = make_default_net();
        let mut held = None;
        let before = net.param_count();
        shared.queue_model(make_default_net(), "a".into(), None, DEFAULT_MODEL_RATE);
        swap_pending_model(&shared, &mut net, &mut held);
        assert!(held.is_none());
        assert!(shared.pending_net.lock().is_none(), "the new model was taken");
        assert_eq!(shared.retired_net.lock().as_ref().map(|m| m.param_count()), Some(before));

        // Second model while the first retiree is still parked: the outgoing model waits
        // in `held` (not dropped), and a third model is not taken until it has moved on.
        *shared.pending_net.lock() = Some(make_default_net());
        swap_pending_model(&shared, &mut net, &mut held);
        assert!(held.is_some(), "retired slot full: the old model must wait in held");
        *shared.pending_net.lock() = Some(make_default_net());
        swap_pending_model(&shared, &mut net, &mut held);
        assert!(shared.pending_net.lock().is_some(), "no new swap while a model is held");
        // The GUI's next queue_model frees the parked retiree off the audio thread.
        let next = shared.pending_net.lock().take().unwrap();
        shared.queue_model(next, "b".into(), None, DEFAULT_MODEL_RATE);
        swap_pending_model(&shared, &mut net, &mut held);
        assert!(shared.retired_net.lock().is_some() && held.is_some());
        assert!(shared.pending_net.lock().is_none());
    }

    fn run(net: &mut NamModel, st: &mut (DcBlocker, DcBlocker, superduper_synth_core::dsp_blocks::Tilt, superduper_synth_core::dsp_blocks::Tilt), input: &[f32], mix: f32) -> Vec<f32> {
        let mut out = vec![0.0; input.len()];
        let (mut a, mut b, mut c, mut d, mut e) =
            (SmoothedParam::new(0.0), SmoothedParam::new(3.0), SmoothedParam::new(0.0), SmoothedParam::new(mix), SmoothedParam::new(0.0));
        process_stereo_mono_net(net, &mut st.0, &mut st.1, &mut st.2, &mut st.3, &mut a, &mut b, &mut c, &mut d, &mut e,
            input, &mut out, None, 48_000.0, 0.0, 3.0, 0.0, mix, 0.0);
        out
    }

    /// One NaN or Inf sample must not poison the plugin: later blocks stay finite and
    /// still carry the signal.
    #[test]
    fn a_nan_input_sample_does_not_latch() {
        let mut net = make_default_net();
        let mut st = Default::default();
        let mut x: Vec<f32> = (0..512).map(|i| (i as f32 * 0.06).sin() * 0.3).collect();
        x[10] = f32::NAN;
        x[20] = f32::INFINITY;
        for mix in [1.0, 0.0] {
            let y = run(&mut net, &mut st, &x, mix);
            assert!(y.iter().all(|v| v.is_finite()), "non-finite output at mix {mix}");
            let clean: Vec<f32> = (0..512).map(|i| (i as f32 * 0.06).sin() * 0.3).collect();
            let y2 = run(&mut net, &mut st, &clean, mix);
            assert!(y2.iter().all(|v| v.is_finite()));
            assert!(y2.iter().map(|v| v.abs()).fold(0.0, f32::max) > 0.01, "signal gone after the NaN");
        }
    }

    fn linear_nam(dir: &std::path::Path) -> std::path::PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join("tiny.nam");
        std::fs::write(&p, r#"{"version":"0.5.0","architecture":"Linear","config":{"receptive_field":2,"bias":false},"weights":[0.5,0.25]}"#).unwrap();
        p
    }

    /// The chosen model round-trips through the project state, and `activate` reuses it
    /// instead of rebuilding the default.
    #[test]
    fn chosen_model_survives_state_and_reactivate() {
        let dir = std::env::temp_dir().join(format!("sdsp-nam-state-{}", std::process::id()));
        let path = linear_nam(&dir);
        let a = PluginShared::new();
        let (net, name, rate) = try_load_nam(&path).unwrap();
        a.queue_model(net, name, Some(path.clone()), rate);
        let json = a.save_state_json();

        let b = PluginShared::new();
        b.load_state_json(&json).unwrap();
        assert_eq!(b.current_model_path.lock().as_deref(), Some(path.as_path()));
        assert_eq!(*b.current_model_name.lock(), "tiny");
        assert_eq!(b.startup_model().param_count(), 2, "activate must take the saved model");
        // re-activate (sample-rate change): nothing pending, the file is reloaded
        assert_eq!(b.startup_model().param_count(), 2);
        assert_eq!(*b.current_model_name.lock(), "tiny");

        // A project saved before the field existed still loads.
        let old = r#"{"version":1,"params":[0.0,3.0,0.0,1.0,0.0],"bypass":false,"active_preset":0}"#;
        let c = PluginShared::new();
        c.load_state_json(old).unwrap();
        assert!(c.current_model_path.lock().is_none());

        // The file is gone on this machine: built-in sound, but the name says so and
        // the path is kept for the next save.
        std::fs::remove_file(&path).unwrap();
        let d = PluginShared::new();
        d.load_state_json(&json).unwrap();
        assert!(d.current_model_name.lock().contains("not found"));
        assert!(d.save_state_json().contains("tiny.nam"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refused_restore_replaces_the_running_amp() {
        let dir = std::env::temp_dir().join(format!("sdsp-nam-refused-{}", std::process::id()));
        let path = linear_nam(&dir);
        let s = PluginShared::new();
        let (mut net, name, rate) = try_load_nam(&path).unwrap();
        s.queue_model(make_default_net(), name, Some(path.clone()), rate);
        let json = s.save_state_json();
        drop(s.pending_net.lock().take());
        std::fs::write(&path, r#"{"architecture":"Unknown","config":{},"weights":[]}"#).unwrap();
        s.load_state_json(&json).unwrap();
        swap_pending_model(&s, &mut net, &mut None);
        assert_eq!(net.param_count(), make_default_net().param_count());
        assert!(s.current_model_name.lock().contains("not supported"));
        assert!(s.save_state_json().contains("tiny.nam"));
        assert_eq!(s.startup_model().param_count(), make_default_net().param_count());
        assert!(s.current_model_name.lock().contains("not supported"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn refused_file_is_distinct_from_a_missing_file() {
        let dir = std::env::temp_dir().join(format!("sdsp-nam-label-{}", std::process::id()));
        let path = linear_nam(&dir);
        let s = PluginShared::new();
        *s.current_model_path.lock() = Some(path.clone());
        let json = s.save_state_json();
        std::fs::write(&path, "{}").unwrap();
        let t = PluginShared::new();
        t.load_state_json(&json).unwrap();
        assert!(t.current_model_name.lock().contains("not supported"));
        assert_eq!(t.startup_model().param_count(), make_default_net().param_count());
        std::fs::remove_file(&path).unwrap();
        t.load_state_json(&json).unwrap();
        assert!(t.current_model_name.lock().contains("not found"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A project saved with the built-in preamp chosen.
    fn builtin_state() -> String {
        let s = PluginShared::new();
        s.queue_model(make_default_net(), BUILTIN_NAME.into(), None, DEFAULT_MODEL_RATE);
        s.save_state_json()
    }

    #[test]
    fn legacy_state_uses_the_library_but_explicit_builtin_does_not() {
        // Use a private home without changing the environment of other tests.
        if std::env::var_os("SDSP_TEST_LEGACY_CHILD").is_none() {
            let dir = std::env::temp_dir().join(format!("sdsp-legacy-{}", std::process::id()));
            let root = dir.join(".superduper-dsp/nam");
            std::fs::create_dir_all(&root).unwrap();
            let run = || std::process::Command::new(std::env::current_exe().unwrap())
                .arg("legacy_state_uses_the_library_but_explicit_builtin_does_not")
                .env("SDSP_TEST_LEGACY_CHILD", "1").env_remove("SUPERDUPER_NAM_FACTORY")
                .env("HOME", &dir).env("USERPROFILE", &dir).status().unwrap().success();
            let absent = run();
            std::fs::rename(linear_nam(&root), root.join("wavenet_a1_standard.nam")).unwrap();
            let present = run();
            let _ = std::fs::remove_dir_all(dir);
            assert!(absent && present);
            return;
        }
        let builtin = builtin_state();
        let mut old: serde_json::Value = serde_json::from_str(&builtin).unwrap();
        old.as_object_mut().unwrap().remove("model_path").unwrap();
        // Saved again before activation, the open choice stays open.
        let unopened = PluginShared::new();
        unopened.load_state_json(&old.to_string()).unwrap();
        let resaved = unopened.save_state_json();
        assert!(!resaved.contains("model_path"), "{resaved}");
        let s = PluginShared::new();
        s.load_state_json(&resaved).unwrap();
        let present = superduper_synth_core::home_dir()
            .join(".superduper-dsp/nam/wavenet_a1_standard.nam").exists();
        let tube = make_default_net().param_count();
        let mut live = s.startup_model();
        assert_eq!(live.param_count(), if present { 2 } else { tube });
        // The same over a built-in preamp that was queued and never played.
        let queued = PluginShared::new();
        queued.queue_model(make_default_net(), BUILTIN_NAME.into(), None, DEFAULT_MODEL_RATE);
        queued.load_state_json(&resaved).unwrap();
        assert_eq!(queued.startup_model().param_count(), live.param_count());
        assert!(s.save_state_json().contains("model_path"), "activation settles the choice");
        s.load_state_json(&builtin).unwrap();
        swap_pending_model(&s, &mut live, &mut None);
        assert_eq!(live.param_count(), tube);
        assert_eq!(s.startup_model().param_count(), tube);
    }

    #[test]
    fn nonfinite_settled_output_is_not_supported() {
        let path = std::env::temp_dir().join(format!("sdsp-overflow-{}.nam", std::process::id()));
        // Finite weights, but the head overflows on the settled hidden state.
        let mut weights = vec![1.0f32; 16];
        weights[14] = f32::MAX;
        weights[15] = f32::MAX;
        let file = serde_json::json!({"architecture":"LSTM","version":"0.5.0",
            "config":{"input_size":1,"hidden_size":1,"num_layers":1},"weights":weights});
        std::fs::write(&path, file.to_string()).unwrap();
        let s = PluginShared::new();
        let mut state: serde_json::Value = serde_json::from_str(&s.save_state_json()).unwrap();
        state["model_path"] = serde_json::json!(path);
        s.load_state_json(&state.to_string()).unwrap();
        let _ = std::fs::remove_file(path);
        assert!(s.current_model_name.lock().contains("not supported"));
        assert_eq!(s.startup_model().param_count(), make_default_net().param_count());
    }

    #[test]
    fn pathless_restore_replaces_live_and_pending_capture() {
        let dir = std::env::temp_dir().join(format!("sdsp-pathless-{}",std::process::id()));
        let p = linear_nam(&dir);
        let s = PluginShared::new();
        let (mut live,name,rate) = try_load_nam(&p).unwrap();
        s.queue_model(try_load_nam(&p).unwrap().0,name,Some(p),rate);
        let builtin = builtin_state();
        let json: serde_json::Value = serde_json::from_str(&builtin).unwrap();
        assert_eq!(json.get("model_path"), Some(&serde_json::Value::Null));
        s.load_state_json(&builtin).unwrap();
        swap_pending_model(&s, &mut live, &mut None);
        assert!(s.current_model_path.lock().is_none());
        assert_eq!(*s.current_model_name.lock(),BUILTIN_NAME);
        assert_eq!(live.param_count(),make_default_net().param_count());
        assert!(s.pending_net.lock().is_none());
        assert_eq!(s.startup_model().param_count(),live.param_count());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unchanged_running_file_keeps_history_but_a_rewrite_reloads() {
        let dir = std::env::temp_dir().join(format!("sdsp-unchanged-{}",std::process::id()));
        let p = linear_nam(&dir);
        let s = PluginShared::new();
        let (net,name,rate) = try_load_nam(&p).unwrap();
        s.queue_model(net,name,Some(p.clone()),rate);
        let json = s.save_state_json();
        let mut live = s.startup_model();
        live.process(1.);
        s.load_state_json(&json).unwrap();
        assert!(s.pending_net.lock().is_none(),"same file requeued");
        assert!(live.process(0.).abs() > 0.1);
        let text = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p,format!("{text} ")).unwrap();
        s.load_state_json(&json).unwrap();
        assert!(s.pending_net.lock().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Report a mismatch with the host.
    #[test]
    fn model_rate_mismatch_is_reported() {
        let dir = std::env::temp_dir().join(format!("sdsp-nam-rate-{}", std::process::id()));
        let path = linear_nam(&dir);
        let mut file: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        file["sample_rate"] = 44100.into();
        file["metadata"] = serde_json::json!({"sample_rate": 96000});
        std::fs::write(&path, file.to_string()).unwrap();
        let rate = try_load_nam(&path).unwrap().2;
        let _ = std::fs::remove_dir_all(dir);
        assert_eq!(rate, 44100.);
        assert!(rate_mismatch(48_000.0, 48_000.0).is_none());
        let w = rate_mismatch(48_000.0, 44_100.0).unwrap();
        assert!(w.contains("48.0") && w.contains("44.1") && w.contains("-8%"), "{w}");
        assert!(rate_mismatch(48_000.0, 96_000.0).unwrap().contains("+100%"));
    }
}
