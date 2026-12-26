//! SuperDuper Spectrum — pass-through audio analyzer.
//!
//! Routes input straight to output (no DSP modification) and pushes the
//! audio buffer into a lock-free SPSC ring buffer that the GUI thread reads
//! to draw a live spectrum. Will become the visualization layer for the
//! upcoming SuperDuper EQ when DSP knobs land.
//!
//! Three knobs:
//!   - **FFT Size** — 1024 / 2048 / 4096 / 8192 (stepped)
//!   - **Smoothing** — 0..1 (one-pole on each bin, 0 = none, 1 = frozen)
//!   - **Tilt** — visual only, slope in dB/octave, like FabFilter Pro-Q's
//!     reference line (gives "pink-noise = flat" feel)

#![allow(clippy::missing_safety_doc)]

pub mod gui;
pub mod palette;
pub mod ring;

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

// ---------------------------------------------------------------------------
// Per-plugin file log (stderr is swallowed on Dock-launched plugin hosts).
// ---------------------------------------------------------------------------

fn init_logging() { superduper_dsp_sdk::log::init("spectrum"); }
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Parameter table
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"FFT Size",  min: 1024.0, max: 8192.0, default: 2048.0, unit: "" },
    ParamDef { id: 1, name: b"Smoothing", min: 0.0,    max: 1.0,    default: 0.7,    unit: "" },
    ParamDef { id: 2, name: b"Tilt",      min: -6.0,   max: 6.0,    default: 4.5,    unit: "dB/oct" },
    // 0 = Spectrum (line), 1 = Spectrogram (waterfall), 2 = Split view
    ParamDef { id: 3, name: b"Mode",      min: 0.0,    max: 2.0,    default: 0.0,    unit: "" },
    // 0 = Phosphor (green), 1 = Heat (blue→red), 2 = Mono (grey)
    ParamDef { id: 4, name: b"Palette",   min: 0.0,    max: 2.0,    default: 0.0,    unit: "" },
    // Spectrogram time window in seconds (controls scroll speed).
    ParamDef { id: 5, name: b"Window",    min: 0.5,    max: 30.0,   default: 5.0,    unit: "s" },
];

/// Params that are discrete: enums, booleans, the preset selector. Declared to
/// the host with IS_STEPPED so it quantises automation instead of sweeping
/// through the intermediate values — a ramp across a preset selector otherwise
/// recalls every kit between the two endpoints.
// Mode is a choice; Window is seconds (0.5..30), continuous — flagging it
// stepped with non-integer bounds failed every clap-validator param test.
const STEPPED_PARAMS: &[u32] = &[3];

pub const P_FFT_SIZE: usize = 0;
pub const P_SMOOTHING: usize = 1;
pub const P_TILT: usize = 2;
pub const P_MODE: usize = 3;
pub const P_PALETTE: usize = 4;
pub const P_WINDOW: usize = 5;

// ---------------------------------------------------------------------------
// SharedParams — same Arc pattern used by reverb / supermass for GUI access.
// ---------------------------------------------------------------------------

pub type SharedParams = std::sync::Arc<SharedParamsInner>;

pub struct SharedParamsInner {
    pub params: [AtomicF32; PARAMS.len()],
    /// GUI-side changes to report to the host (effect::begin_events emits them).
    pub dirty_params: [std::sync::atomic::AtomicBool; PARAMS.len()],
    pub gesture_begin: [std::sync::atomic::AtomicBool; PARAMS.len()],
    pub gesture_end: [std::sync::atomic::AtomicBool; PARAMS.len()],
    pub bypass: std::sync::atomic::AtomicBool,
    pub ab_snapshot: superduper_synth_core::gui::AbSnapshot,
    pub scope: superduper_synth_core::gui::LiveScope,
    /// Currently-selected preset index — persisted via simple_state.
    pub active_preset: std::sync::atomic::AtomicU32,
    /// Latest LUFS / dBTP readings — audio thread updates whenever a
    /// 20 ms block rolls over. Integrated updates on each 100 ms gate hop.
    pub lufs_momentary: AtomicF32,
    pub lufs_short_term: AtomicF32,
    pub lufs_integrated: AtomicF32,
    pub true_peak_dbtp: AtomicF32,
    /// GUI "reset" → the audio thread clears LUFS-I and the true-peak hold.
    pub meter_reset: std::sync::atomic::AtomicBool,
}

pub struct PluginShared {
    pub inner: SharedParams,
}

impl PluginShared {
    pub fn new() -> Self {
        Self {
            inner: std::sync::Arc::new(SharedParamsInner {
                params: std::array::from_fn(|i| AtomicF32::new(PARAMS[i].default as f32)),
                dirty_params: std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)),
                gesture_begin: std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)),
                gesture_end: std::array::from_fn(|_| std::sync::atomic::AtomicBool::new(false)),
                bypass: std::sync::atomic::AtomicBool::new(false),
                ab_snapshot: superduper_synth_core::gui::AbSnapshot::new(PARAMS.len()),
                scope: superduper_synth_core::gui::LiveScope::new(4096),
                active_preset: std::sync::atomic::AtomicU32::new(0),
                lufs_momentary: AtomicF32::new(-100.0),
                lufs_short_term: AtomicF32::new(-100.0),
                lufs_integrated: AtomicF32::new(-100.0),
                true_peak_dbtp: AtomicF32::new(f32::NEG_INFINITY),
                meter_reset: std::sync::atomic::AtomicBool::new(false),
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
// Main thread + audio processor
// ---------------------------------------------------------------------------

pub struct PluginMainThread<'a> {
    track_watch: superduper_synth_core::gui::TrackInfoWatch<'a>,
    shared: &'a PluginShared,
    /// Receiver half of the audio → GUI ring buffer, shared with the open
    /// window. Every `activate` puts a fresh one here and the window reads
    /// whatever is here each frame: taking it once at `set_parent` left the
    /// window on a dead ring after REAPER re-activated the plugin.
    consumer: gui::ConsumerSlot,
    gui_handle: Option<baseview::WindowHandle>,
    gui_resize: gui::ResizeBridge,
}

impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    /// Producer half of the ring buffer (audio side).
    producer: Option<rtrb::Producer<f32>>,
    sample_rate: f32,
    /// BS.1770 K-weighted loudness meter — fed from the stereo input
    /// per sample; readings published to shared atomics on every
    /// 20 ms boundary, with integrated updates on complete gate windows.
    loudness: superduper_synth_core::loudness::LoudnessMeter,
    true_peak: superduper_synth_core::loudness::TruePeakDetector,
}

fn apply_param_events(shared: &PluginShared, events: &InputEvents) {
    superduper_dsp_sdk::clap_helpers::apply_param_events(&shared.params, events);
}

impl<'a> clack_plugin::plugin::PluginAudioProcessor<'a, PluginShared, PluginMainThread<'a>>
    for PluginAudioProcessor<'a>
{
    fn activate(
        _host: HostAudioProcessorHandle<'a>,
        main_thread: &mut PluginMainThread<'a>,
        shared: &'a PluginShared,
        audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        shared.scope.set_sample_rate(audio_config.sample_rate as f32);
        slog!(
            "activate sr={}, frames=..{}",
            audio_config.sample_rate, audio_config.max_frames_count
        );
        // Ring buffer sized for ~4 max-blocks. Audio thread overwrites stale
        // data if GUI gets behind, which is what we want — we draw "latest".
        let cap = (audio_config.max_frames_count as usize * 4).max(8192);
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(cap);
        *main_thread.consumer.lock() = Some(consumer);
        let sr = audio_config.sample_rate as f32;
        Ok(Self {
            shared,
            producer: Some(producer),
            sample_rate: sr,
            loudness: superduper_synth_core::loudness::LoudnessMeter::new(sr),
            true_peak: superduper_synth_core::loudness::TruePeakDetector::new(),
        })
    }

    fn process(
        &mut self,
        process: Process,
        mut audio: Audio,
        mut events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        // Events and the port walk live in synth-core::effect; the runner
        // copies the input through and feeds the bus scope. Spectrum is a
        // pass-through, so bypass changes nothing here: the meters always
        // measure. (Bypass was once the GUI's freeze flag and is still in old
        // saved states — honouring it left a plugin that metered nothing.)
        let shared = self.shared;
        let _denormals = superduper_synth_core::effect::begin_events(&**shared, &process, &mut events);
        let (true_peak, loudness, producer) = (&mut self.true_peak, &mut self.loudness, &mut self.producer);
        if take_meter_reset(&shared.meter_reset, loudness, true_peak) {
            shared.lufs_momentary.store(-100.0, Ordering::Relaxed);
            shared.lufs_short_term.store(-100.0, Ordering::Relaxed);
            shared.lufs_integrated.store(-100.0, Ordering::Relaxed);
            shared.true_peak_dbtp.store(f32::NEG_INFINITY, Ordering::Relaxed);
        }
        superduper_synth_core::effect::run_ports_with(&**shared, &mut audio, |_bypassed, left, l_out, r| {
            l_out.copy_from_slice(left);
            let mono = r.is_none();
            let right: &[f32] = match r {
                Some((r_in, r_out)) => { r_out.copy_from_slice(r_in); r_in }
                None => left,
            };
            let mut block_rolled_over = false;
            let mut gate_ready = false;
            let n = left.len().min(right.len());
            for i in 0..n {
                // A non-finite sample would latch NaN in the K-filter and
                // the integrated histogram for the session: meter it as 0.
                let fin = |v: f32| if v.is_finite() { v } else { 0.0 };
                let (l, r) = (fin(left[i]), fin(right[i]));
                true_peak.process_stereo(l, r);
                if loudness.process_stereo(l, if mono { 0.0 } else { r }) {
                    block_rolled_over = true;
                    gate_ready |= loudness.gate_complete();
                }
            }
            if block_rolled_over {
                shared.lufs_momentary.store(loudness.momentary_lufs(), Ordering::Relaxed);
                shared.lufs_short_term.store(loudness.short_term_lufs(), Ordering::Relaxed);
                if gate_ready {
                    shared.lufs_integrated.store(loudness.integrated_lufs(), Ordering::Relaxed);
                }
                shared.true_peak_dbtp.store(true_peak.dbtp(), Ordering::Relaxed);
            }
            push_mid_to_ring(producer, &left[..n], &right[..n]);
        })
    }
}

/// Clear the loudness meter and the true-peak hold if the GUI asked.
/// Returns whether it did. Allocation-free: both resets zero fixed state.
pub fn take_meter_reset(
    flag: &std::sync::atomic::AtomicBool,
    loudness: &mut superduper_synth_core::loudness::LoudnessMeter,
    true_peak: &mut superduper_synth_core::loudness::TruePeakDetector,
) -> bool {
    if !flag.swap(false, Ordering::AcqRel) {
        return false;
    }
    loudness.reset();
    true_peak.reset();
    true
}

/// Push the mid signal (L+R)/2 into the GUI ring: the analyser must see a
/// hard-right source too. Mono ports pass `right == left`, which is L.
#[inline]
pub fn push_mid_to_ring(producer: &mut Option<rtrb::Producer<f32>>, left: &[f32], right: &[f32]) {
    let Some(p) = producer.as_mut() else { return };
    for (&l, &r) in left.iter().zip(right) {
        // push fails when full — drop the newest samples and let the GUI
        // catch up. No locking, no realloc, no blocking.
        if p.push(0.5 * (l + r)).is_err() {
            break;
        }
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
    fn get_info(&mut self, param_index: u32, info: &mut ParamInfoWriter) {
        ParamDef::write_info_stepped(PARAMS, param_index, info, STEPPED_PARAMS);
    }
    fn get_value(&mut self, param_id: ClapId) -> Option<f64> {
        let i = param_id.get() as usize;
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
        let shared = self.shared.shared_handle();
        let handle = gui::open_window(&window, shared, self.consumer.clone(), self.gui_resize.clone());
        self.gui_handle = Some(handle);
        Ok(())
    }
    fn set_transient(&mut self, _: ClapGuiWindow) -> Result<(), PluginError> { Ok(()) }
    fn show(&mut self) -> Result<(), PluginError> { slog!("gui::show"); Ok(()) }
    fn hide(&mut self) -> Result<(), PluginError> { slog!("gui::hide"); Ok(()) }
}

// ---------------------------------------------------------------------------
// Factory
// ---------------------------------------------------------------------------

pub struct SuperDuperSpectrum;

impl Plugin for SuperDuperSpectrum {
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

impl DefaultPluginFactory for SuperDuperSpectrum {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.spectrum",
            plugin_display_name!("SuperDuper Spectrum"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.1"))
        .with_description("Real-time spectrum analyzer (pass-through)")
        .with_features([ANALYZER, AUDIO_EFFECT, STEREO])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: Spectrum — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Spectrum", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: None }), None);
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
            consumer: Default::default(),
            gui_handle: None,
            gui_resize: gui::new_resize_bridge(),
        })
    }
}

clack_export_entry!(SinglePluginEntry<SuperDuperSpectrum>);

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}

#[cfg(test)]
mod ring_tests {
    use super::push_mid_to_ring;

    /// A hard-right source reaches the analyser (review 2026-12-02,
    /// spectrum lib.rs:241 — only L was pushed).
    #[test]
    fn ring_gets_the_mid_not_the_left() {
        let (p, mut c) = rtrb::RingBuffer::<f32>::new(16);
        let mut p = Some(p);
        push_mid_to_ring(&mut p, &[0.0, 0.0, 0.4], &[1.0, -1.0, 0.4]);
        let got: Vec<f32> = std::iter::from_fn(|| c.pop().ok()).collect();
        assert_eq!(got, vec![0.5, -0.5, 0.4]);
    }
}

#[cfg(test)]
mod reset_tests {
    use super::take_meter_reset;
    use std::sync::atomic::{AtomicBool, Ordering};
    use superduper_synth_core::loudness::{LoudnessMeter, TruePeakDetector};

    /// A stray spike no longer pins TP for the session (review 2026-12-02,
    /// spectrum gui.rs:191 — loudness_row got `reset: None`).
    #[test]
    fn reset_clears_true_peak_and_integrated() {
        let sr = 48_000.0;
        let mut lm = LoudnessMeter::new(sr);
        let mut tp = TruePeakDetector::new();
        for i in 0..sr as usize {
            let x = if i == 1000 { 1.0 } else { 0.3 * (i as f32 * 0.13).sin() };
            tp.process_stereo(x, x);
            lm.process_stereo(x, x);
        }
        assert!(tp.dbtp() > -1.0);
        let flag = AtomicBool::new(false);
        assert!(!take_meter_reset(&flag, &mut lm, &mut tp), "no request, no reset");
        assert!(tp.dbtp() > -1.0);
        flag.store(true, Ordering::Relaxed);
        assert!(take_meter_reset(&flag, &mut lm, &mut tp));
        assert!(!flag.load(Ordering::Relaxed));
        assert_eq!(tp.dbtp(), f32::NEG_INFINITY);
        assert!(lm.integrated_lufs() < -90.0, "integrated after reset: {}", lm.integrated_lufs());
    }
}
