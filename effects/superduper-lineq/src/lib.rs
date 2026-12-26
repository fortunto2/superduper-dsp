//! SuperDuper LinPhase EQ — 3-band linear-phase mastering EQ.
//!
//! Same band layout as SuperDuper EQ (low-shelf + mid-bell +
//! high-shelf + HP/LP cuts) but the response is a FIR convolved
//! version of the biquad target. Result: phase is constant across
//! the spectrum (no group-delay smearing through the bands).
//!
//! Cost: latency of `FIR_LEN/2` samples (≈ 21 ms at 48 kHz with
//! FIR_LEN=2048). Reported to the host via the CLAP `latency`
//! extension so PDC keeps tracks aligned.
//!
//! Best used as a SECOND-stage EQ on the master bus where you want
//! phase-coherent tonal balance (e.g. wide low-shelf for kick body
//! without smearing the transient relative to the snare on top).
//! Don't use as a tracking EQ — the 21 ms feedback through headphones
//! is uncomfortable.

#![allow(clippy::missing_safety_doc)]

pub mod gui;
pub mod presets;

use atomic_float::AtomicF32;
use clack_common::utils::ClapId;
use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
    PluginAudioPortsImpl,
};
use clack_extensions::latency::{PluginLatency, PluginLatencyImpl};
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
use superduper_synth_core::dsp_blocks::{Biquad, LatencyDelay};
use superduper_synth_core::linphase::{design_linear_phase_fir, DirectFirConvolver};

fn init_logging() { superduper_dsp_sdk::log::init("lineq"); }
use superduper_dsp_sdk::slog;

/// FIR length — 1024 taps gives ~11 ms latency at 48 kHz, fine
/// resolution down to ~50 Hz. 2048 = ~21 ms, 25 Hz. Mastering pref
/// = quality > latency.
pub const FIR_LEN: usize = 2048;

// ---------------------------------------------------------------------------
// Param table (same shape as SuperDuper EQ for muscle memory).
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"Low Freq",  min: 30.0,   max: 500.0,   default: 120.0,  unit: "Hz" },
    ParamDef { id: 1, name: b"Low Gain",  min: -15.0,  max: 15.0,    default: 0.0,    unit: "dB" },
    ParamDef { id: 2, name: b"Mid Freq",  min: 200.0,  max: 5000.0,  default: 1000.0, unit: "Hz" },
    ParamDef { id: 3, name: b"Mid Gain",  min: -15.0,  max: 15.0,    default: 0.0,    unit: "dB" },
    ParamDef { id: 4, name: b"Mid Q",     min: 0.3,    max: 6.0,     default: 0.7,    unit: ""   },
    ParamDef { id: 5, name: b"High Freq", min: 2000.0, max: 18000.0, default: 8000.0, unit: "Hz" },
    ParamDef { id: 6, name: b"High Gain", min: -15.0,  max: 15.0,    default: 0.0,    unit: "dB" },
    ParamDef { id: 7, name: b"HP",        min: 0.0,    max: 500.0,   default: 0.0,    unit: "Hz" },
    ParamDef { id: 8, name: b"LP",        min: 0.0,    max: 22000.0, default: 0.0,    unit: "Hz" },
    ParamDef { id: 9, name: b"Output",    min: -12.0,  max: 12.0,    default: 0.0,    unit: "dB" },
];

pub const P_LOW_FREQ: usize = 0;
pub const P_LOW_GAIN: usize = 1;
pub const P_MID_FREQ: usize = 2;
pub const P_MID_GAIN: usize = 3;
pub const P_MID_Q: usize = 4;
pub const P_HIGH_FREQ: usize = 5;
pub const P_HIGH_GAIN: usize = 6;
pub const P_HP: usize = 7;
pub const P_LP: usize = 8;
pub const P_OUTPUT: usize = 9;

// ---------------------------------------------------------------------------
// Shared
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
    /// Set whenever a param that affects the FIR moves — the audio
    /// thread checks this once per block and asks for a rebuild.
    pub fir_dirty: std::sync::atomic::AtomicBool,
    /// Audio thread → main thread: "the curve moved, design a new FIR".
    pub fir_request: std::sync::atomic::AtomicBool,
    /// Main thread → audio thread: freshly designed coefficients waiting to be
    /// swapped in. The audio thread only ever `try_lock`s this, so a main
    /// thread mid-design can never block the callback.
    pub pending_fir: parking_lot::Mutex<Vec<f32>>,
    /// Cached at activate() so the main thread can design against the host's
    /// actual rate without reaching into the audio processor.
    pub sample_rate: AtomicF32,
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
                fir_dirty: std::sync::atomic::AtomicBool::new(true),
                fir_request: std::sync::atomic::AtomicBool::new(false),
                pending_fir: parking_lot::Mutex::new(Vec::new()),
                sample_rate: AtomicF32::new(48_000.0),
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
impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {
    /// Woken by the audio thread's request_callback when the EQ curve moved.
    /// This is where the 2048-tap design actually happens — allocations and
    /// all — and the result is parked for the audio thread to pick up.
    fn on_main_thread(&mut self) {
        if self.shared.fir_request.swap(false, Ordering::AcqRel) {
            let sr = self.shared.sample_rate.load(Ordering::Relaxed);
            let fir = build_fir(self.shared, sr);
            *self.shared.pending_fir.lock() = fir;
        }
    }
}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    host: HostAudioProcessorHandle<'a>,
    conv_l: DirectFirConvolver,
    conv_r: DirectFirConvolver,
    /// Bypass path: the dry signal FIR_LEN/2 late, so bypass keeps the
    /// reported latency (review 2026-12-02: copy_dry moved the track 21 ms).
    dry_l: LatencyDelay,
    dry_r: LatencyDelay,
    sample_rate: f32,
    /// Last param values the FIR was designed for. The dirty_params array
    /// cannot be used for this: emit_param_edits clears it at the top
    /// of every block, so by the time the rebuild check ran, every flag was
    /// already false and host automation never triggered a redesign at all.
    last_params: [f32; PARAMS.len()],
}

fn apply_param_events(shared: &PluginShared, events: &InputEvents) {
    superduper_dsp_sdk::clap_helpers::apply_param_events(&shared.params, events);
}

/// Build the FIR coefficients from current param values. Samples the
/// target magnitude at FIR_LEN/2 + 1 bins by chaining the same RBJ
/// biquads the minimum-phase EQ uses, evaluating
/// `magnitude_db_at(freq)` per bin, converting to linear, then
/// designing a linear-phase FIR.
fn build_fir(shared: &PluginShared, sr: f32) -> Vec<f32> {
    let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
    // Set up biquads matching the param table — same as SuperDuper EQ.
    let mut low = Biquad::default();
    low.set_low_shelf(sr, load(P_LOW_FREQ), 0.5, load(P_LOW_GAIN));
    let mut mid = Biquad::default();
    mid.set_peaking(sr, load(P_MID_FREQ), load(P_MID_Q), load(P_MID_GAIN));
    let mut high = Biquad::default();
    high.set_high_shelf(sr, load(P_HIGH_FREQ), 0.5, load(P_HIGH_GAIN));
    let hp_hz = load(P_HP);
    let lp_hz = load(P_LP);
    let mut hp = Biquad::default();
    let mut lp = Biquad::default();
    if hp_hz > 5.0 {
        hp.set_hpf(sr, hp_hz, 0.707);
    }
    if lp_hz > 100.0 && lp_hz < sr * 0.49 {
        lp.set_lpf(sr, lp_hz, 0.707);
    }
    // Sample target magnitude.
    let n_bins = FIR_LEN / 2 + 1;
    let nyq = sr * 0.5;
    let mut target = Vec::with_capacity(n_bins);
    let out_lin = 10f32.powf(load(P_OUTPUT) / 20.0);
    for k in 0..n_bins {
        let f = (k as f32 / (n_bins - 1) as f32) * nyq;
        let f = f.max(1.0); // avoid log(0)
        let mut db = low.magnitude_db_at(f, sr)
            + mid.magnitude_db_at(f, sr)
            + high.magnitude_db_at(f, sr);
        if hp_hz > 5.0 {
            db += hp.magnitude_db_at(f, sr);
        }
        if lp_hz > 100.0 && lp_hz < sr * 0.49 {
            db += lp.magnitude_db_at(f, sr);
        }
        let lin = 10f32.powf(db / 20.0) * out_lin;
        target.push(lin);
    }
    design_linear_phase_fir(&target, FIR_LEN)
}

impl<'a> clack_plugin::plugin::PluginAudioProcessor<'a, PluginShared, PluginMainThread<'a>>
    for PluginAudioProcessor<'a>
{
    fn activate(
        host: HostAudioProcessorHandle<'a>,
        _main_thread: &mut PluginMainThread<'a>,
        shared: &'a PluginShared,
        cfg: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        shared.scope.set_sample_rate(cfg.sample_rate as f32);
        let sr = cfg.sample_rate as f32;
        slog!("activate sr={}", sr);
        shared.pending_fir.lock().clear();
        let fir = build_fir(shared, sr);
        let conv_l = DirectFirConvolver::new(fir.clone());
        let conv_r = DirectFirConvolver::new(fir);
        shared.fir_dirty.store(false, Ordering::Release);
        shared.sample_rate.store(sr, Ordering::Relaxed);
        Ok(Self {
            shared,
            host,
            last_params: std::array::from_fn(|i| shared.params[i].load(Ordering::Relaxed)),
            conv_l,
            conv_r,
            dry_l: LatencyDelay::new(FIR_LEN / 2),
            dry_r: LatencyDelay::new(FIR_LEN / 2),
            sample_rate: sr,
        })
    }

    fn reset(&mut self) {
        self.shared.scope.reset_fade();
        self.conv_l.clear();
        self.conv_r.clear();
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

        // Designing the FIR means an FFT plan, three Vec allocations and two
        // deallocations — ~30 ms by this crate's own estimate, against a 2.7 ms
        // block budget at 128 frames. It used to run right here, so dragging a
        // band gain dropped audio for the length of the drag. Now the audio
        // thread only notices the change and asks; the main thread designs.
        // A moved parameter shows up as a changed value below, whoever moved
        // it (host automation, state load, the GUI), so no event-level change
        // flag is needed; begin_events has already applied this block's events.
        let mut curve_moved = shared.fir_dirty.swap(false, Ordering::AcqRel);
        for (i, last) in self.last_params.iter_mut().enumerate() {
            let now = shared.params[i].load(Ordering::Relaxed);
            if *last != now {
                *last = now;
                curve_moved = true;
            }
        }
        if curve_moved {
            shared.fir_request.store(true, Ordering::Release);
            self.host.shared().request_callback();
        }
        // Copy into the existing taps. Only the producer drops the buffer
        // when it posts the next curve. Never wait for it here.
        if let Some(mut fir) = shared.pending_fir.try_lock() {
            if !fir.is_empty() {
                self.conv_l.replace_fir(&*fir);
                self.conv_r.replace_fir(&*fir);
                fir.clear();
            }
        }

        let (conv_l, conv_r) = (&mut self.conv_l, &mut self.conv_r);
        let (dry_l, dry_r) = (&mut self.dry_l, &mut self.dry_r);
        // Bypassed, the convolvers keep running (history fresh for
        // un-bypass) and the output is the dry signal, equally late.
        superduper_synth_core::effect::run_ports_with(&**shared, &mut audio, |bypassed, l_read, l_write, r| {
            let fade = shared.scope.fade(bypassed, l_read.len());
            let run = |i, x: f32, conv: &mut DirectFirConvolver, dry: &mut LatencyDelay| {
                let wet = conv.process(x);
                let d = dry.process(x);
                fade.mix(i, d, wet)
            };
            match r {
                Some((r_read, r_write)) => {
                    let n = l_read.len().min(r_read.len());
                    for i in 0..n {
                        l_write[i] = run(i, l_read[i], conv_l, dry_l);
                        r_write[i] = run(i, r_read[i], conv_r, dry_r);
                    }
                }
                None => {
                    for i in 0..l_read.len() {
                        l_write[i] = run(i, l_read[i], conv_l, dry_l);
                    }
                }
            }
        })
    }
}

// ---------------------------------------------------------------------------
// CLAP extensions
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
        ParamDef::write_display(PARAMS, id, v, w)
    }
}

impl PluginMainThreadParams for PluginMainThread<'_> {
    fn count(&mut self) -> u32 { PARAMS.len() as u32 }
    fn get_info(&mut self, idx: u32, info: &mut ParamInfoWriter) {
        ParamDef::write_info(PARAMS, idx, info);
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
        self.shared.fir_dirty.store(true, Ordering::Release);
    }
}

impl PluginAudioProcessorParams for PluginAudioProcessor<'_> {
    fn flush(&mut self, ev: &InputEvents, _out: &mut OutputEvents) {
        apply_param_events(self.shared, ev);
        self.shared.fir_dirty.store(true, Ordering::Release);
    }
}

impl PluginLatencyImpl for PluginMainThread<'_> {
    fn get(&mut self) -> u32 {
        // Group delay of a symmetric linear-phase FIR = FIR_LEN/2.
        (FIR_LEN / 2) as u32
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

pub struct SuperDuperLinEq;

impl Plugin for SuperDuperLinEq {
    type AudioProcessor<'a> = PluginAudioProcessor<'a>;
    type Shared<'a> = PluginShared;
    type MainThread<'a> = PluginMainThread<'a>;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _: Option<&Self::Shared<'_>>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginParams>()
            .register::<PluginState>()
            .register::<PluginLatency>()
            .register::<clack_extensions::gui::PluginGui>()
            .register::<clack_extensions::track_info::PluginTrackInfo>();
    }
}

impl DefaultPluginFactory for SuperDuperLinEq {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.lineq",
            plugin_display_name!("SuperDuper LinEq"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.1"))
        .with_description("Linear-phase 3-band mastering EQ via FIR convolution")
        .with_features([AUDIO_EFFECT, STEREO, EQUALIZER, MASTERING])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: LinEq — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper LinEq", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), None);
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

clack_export_entry!(SinglePluginEntry<SuperDuperLinEq>);

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}
