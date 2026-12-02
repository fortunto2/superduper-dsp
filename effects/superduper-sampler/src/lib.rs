//! SuperDuper Sampler — polyphonic WAV player. Scans known sample
//! folders on activate (~/Music/SuperDuper Samples/ +
//! ~/Music/Favorite 808s/) and plays the active WAV polyphonically
//! with pitch, ADSR and optional loop.
//!
//! Use case: load any one-shot — 808 kicks, vocal phrases,
//! breakbeats, percussion — and play across the keyboard.
//! Out-of-the-box bass synth too: pitch a low note + long Decay
//! and you get a hard-hit 808-style sub.

#![allow(clippy::missing_safety_doc)]

pub mod bank;
pub mod gui;
pub mod presets;
pub mod mail;
pub mod voice;

use atomic_float::AtomicF32;
use clack_common::events::Match;
use clack_common::utils::ClapId;
use clack_extensions::audio_ports::{
    AudioPortFlags, AudioPortInfo, AudioPortInfoWriter, AudioPortType, PluginAudioPorts,
    PluginAudioPortsImpl,
};
use clack_extensions::note_ports::{
    NoteDialect, NoteDialects, NotePortInfo, NotePortInfoWriter, PluginNotePorts,
    PluginNotePortsImpl,
};
use clack_extensions::params::{
    ParamDisplayWriter, ParamInfoWriter, PluginAudioProcessorParams, PluginMainThreadParams,
    PluginParams,
};
use clack_common::stream::{InputStream, OutputStream};
use clack_extensions::state::{PluginState, PluginStateImpl};

use clack_plugin::events::spaces::CoreEventSpace;
use clack_plugin::plugin::features::*;
use clack_plugin::prelude::*;
use std::ffi::CStr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;
use parking_lot::Mutex;
use superduper_dsp_sdk::clap_helpers::{output_slice, ParamDef};
use superduper_dsp_sdk::{build_date, build_num, plugin_display_name, version_string};
use superduper_synth_core::dsp_blocks::{AdsrParams, SvfMode};

/// Map the P_FILTER_TYPE param value to the SVF mode the voice uses.
/// 0 = Off (filter bypassed), 1 = LP, 2 = HP, 3 = BP, 4 = Notch.
#[inline]
pub fn filter_mode_from_param(v: f32) -> Option<SvfMode> {
    match v.round() as i32 {
        1 => Some(SvfMode::Lp),
        2 => Some(SvfMode::Hp),
        3 => Some(SvfMode::Bp),
        4 => Some(SvfMode::Notch),
        _ => None,
    }
}

/// Map the P_CUTOFF "MIDI-style" param (0..127) to Hz, log-spaced
/// from 20 Hz to 20 kHz so the slider feels musical (one octave
/// per ~18 units). Mirror in the GUI's value_to_text formatter so
/// the readout shows real Hz instead of the raw param value.
#[inline]
pub fn cutoff_units_to_hz(v: f32) -> f32 {
    let v = v.clamp(0.0, 127.0) / 127.0;
    20.0 * 1000f32.powf(v)
}

use bank::{empty_sample, load_sample, scan_folders, SampleData};
use voice::{PendingNote, SampleVoice, VoiceParams, NOTE_FREE};

const VOICE_COUNT: usize = 8;
/// Room in the retire lists; pushes past it wait for the next block.
const RETIRE_CAPACITY: usize = 64;

// ---------------------------------------------------------------------------
// Logging
// ---------------------------------------------------------------------------

fn init_logging() { superduper_dsp_sdk::log::init("sampler"); }
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Param table
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    // Sample index — clamped at runtime to the actual scan results.
    // We expose 256 as the max so the host can record sample changes
    // without us re-broadcasting the param table on every scan.
    ParamDef { id: 0,  name: b"Sample",  min: 0.0,   max: 255.0,  default: 0.0,  unit: ""   },
    // Pitch root — MIDI key at which the sample plays at its original speed.
    ParamDef { id: 1,  name: b"Root",    min: 0.0,   max: 127.0,  default: 60.0, unit: ""   },
    ParamDef { id: 2,  name: b"Tune",    min: -24.0, max: 24.0,   default: 0.0,  unit: "ST" },
    ParamDef { id: 3,  name: b"Fine",    min: -100.0, max: 100.0, default: 0.0,  unit: "ct" },
    // Loop
    ParamDef { id: 4,  name: b"Loop",       min: 0.0, max: 1.0, default: 0.0, unit: "" },
    ParamDef { id: 5,  name: b"Loop Start", min: 0.0, max: 1.0, default: 0.0, unit: "" },
    ParamDef { id: 6,  name: b"Loop End",   min: 0.0, max: 1.0, default: 1.0, unit: "" },
    // ADSR
    ParamDef { id: 7,  name: b"Attack",  min: 0.0,   max: 4.0,  default: 0.001, unit: "s" },
    ParamDef { id: 8,  name: b"Decay",   min: 0.01,  max: 8.0,  default: 0.5,   unit: "s" },
    ParamDef { id: 9,  name: b"Sustain", min: 0.0,   max: 1.0,  default: 1.0,   unit: ""  },
    ParamDef { id: 10, name: b"Release", min: 0.01,  max: 8.0,  default: 0.4,   unit: "s" },
    // Output
    ParamDef { id: 11, name: b"Output",  min: -36.0, max: 6.0,  default: -3.0,  unit: "dB" },
    // Playback trim — the slice of the sample that actually plays.
    // Both expressed as fractions of total sample length.
    ParamDef { id: 12, name: b"Start",   min: 0.0, max: 1.0, default: 0.0, unit: "" },
    ParamDef { id: 13, name: b"End",     min: 0.0, max: 1.0, default: 1.0, unit: "" },
    // Reverse — flip playback direction. Reads the slice backwards
    // from Trim End to Trim Start. Loop is disabled while reverse.
    ParamDef { id: 14, name: b"Reverse", min: 0.0, max: 1.0, default: 0.0, unit: "" },
    // Multi-mode filter. Type: 0 = Off, 1 = LP, 2 = HP, 3 = BP, 4 = Notch.
    ParamDef { id: 15, name: b"Filter",      min: 0.0,   max: 4.0,    default: 0.0,     unit: "" },
    // Cutoff stored in MIDI-like log units so the slider feels musical;
    // 0 = 20 Hz, 127 = 20 kHz, mapping `20 * 1000^(v/127)` (≈ 7 octaves).
    ParamDef { id: 16, name: b"Cutoff",      min: 0.0,   max: 127.0,  default: 95.0,    unit: "" },
    ParamDef { id: 17, name: b"Reso",        min: 0.0,   max: 0.97,   default: 0.1,     unit: "" },
    // Env→Cutoff in semitones. Positive = brighter on attack, negative
    // = darker. Driven by the amplitude ADSR — keeps the param table
    // compact instead of adding a dedicated filter envelope.
    ParamDef { id: 18, name: b"Env>Cutoff",  min: -60.0, max: 60.0,   default: 0.0,     unit: "ST" },
    // Velocity → amp. 0 = ignore velocity entirely (always full level),
    // 1 = velocity scales amp linearly (classic behaviour).
    ParamDef { id: 19, name: b"Vel>Amp",     min: 0.0,   max: 1.0,    default: 1.0,     unit: "" },
    // Velocity → cutoff in semitones. velocity * P_VEL_CUTOFF gets
    // added to the cutoff before the envelope. Positive = harder hit
    // is brighter; negative = harder hit is darker (rare but musical).
    ParamDef { id: 20, name: b"Vel>Cut",     min: -60.0, max: 60.0,   default: 0.0,     unit: "ST" },

    // Stepped preset selector, appended last (the same recall pattern as
    // Wave/Pad/Drum/Kubyz). apply_preset allocates nothing here but still
    // runs on the main thread for consistency.
    ParamDef { id: 21, name: b"Preset", min: 0.0, max: (presets::PRESET_COUNT - 1) as f64, default: 0.0, unit: "" },
];

pub const P_SAMPLE: usize = 0;
pub const P_ROOT: usize = 1;
pub const P_TUNE: usize = 2;
pub const P_FINE: usize = 3;
pub const P_LOOP: usize = 4;
pub const P_LOOP_START: usize = 5;
pub const P_LOOP_END: usize = 6;
pub const P_ATTACK: usize = 7;
pub const P_DECAY: usize = 8;
pub const P_SUSTAIN: usize = 9;
pub const P_RELEASE: usize = 10;
pub const P_OUTPUT: usize = 11;
pub const P_TRIM_START: usize = 12;
pub const P_TRIM_END: usize = 13;
pub const P_REVERSE: usize = 14;
pub const P_FILTER_TYPE: usize = 15;
pub const P_CUTOFF: usize = 16;
pub const P_RESO: usize = 17;
pub const P_ENV_CUTOFF: usize = 18;
pub const P_VEL_AMP: usize = 19;
pub const P_VEL_CUTOFF: usize = 20;
pub const P_PRESET: usize = 21;

// ---------------------------------------------------------------------------
// Shared params + sample library
// ---------------------------------------------------------------------------

pub type SharedParams = std::sync::Arc<SharedParamsInner>;

pub struct SharedParamsInner {
    pub params: [AtomicF32; PARAMS.len()],
    pub bypass: AtomicBool,
    pub ab_snapshot: superduper_synth_core::gui::AbSnapshot,
    pub scope: superduper_synth_core::gui::LiveScope,
    pub dirty_params: [AtomicBool; PARAMS.len()],
    pub gesture_begin: [AtomicBool; PARAMS.len()],
    pub gesture_end: [AtomicBool; PARAMS.len()],
    /// Currently-selected preset index — persisted via simple_state.
    pub active_preset: std::sync::atomic::AtomicU32,
    /// Active sample currently loaded — atomically swapped by the
    /// GUI thread when the user picks a different file. Audio thread
    /// clones the Arc when triggering a new voice; existing voices
    /// keep playing the previous sample until they finish.
    pub active_sample: Mutex<Arc<SampleData>>,
    /// Samples the audio thread let go of. Dropped (freed) by the loader /
    /// main thread, never inside process().
    pub retired: Mutex<Vec<Arc<SampleData>>>,
    /// Snapshot of the discovered sample files, each tagged with its
    /// pack (first subfolder). The GUI picks an index from this list
    /// and triggers a load; the audio thread never touches it.
    pub library: Mutex<Vec<bank::PackedSample>>,
    /// User-editable list of root folders scanned for WAV samples.
    /// Persisted to `~/.superduper-dsp/sampler-config.json` so the
    /// next session picks them up. Audio thread doesn't read it.
    pub sample_roots: Mutex<Vec<PathBuf>>,
    /// Currently-loaded library index. -1 = no sample yet.
    pub current_index: std::sync::atomic::AtomicI32,
    /// Plugin sample rate, captured at activate() so the GUI can show
    /// it in the status line.
    pub host_sr: AtomicF32,
    /// GUI-driven audition trigger. Stores a MIDI key (0..127) when
    /// the user clicks the waveform or Play button; the audio thread
    /// reads + clears it at the top of the next process() block and
    /// fires a NoteOn at that key. -1 = no pending trigger.
    pub audition_request: std::sync::atomic::AtomicI32,
}

pub struct PluginShared { pub inner: SharedParams }

impl PluginShared {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(SharedParamsInner {
                params: std::array::from_fn(|i| AtomicF32::new(PARAMS[i].default as f32)),
                bypass: AtomicBool::new(false),
                dirty_params: std::array::from_fn(|_| AtomicBool::new(false)),
                gesture_begin: std::array::from_fn(|_| AtomicBool::new(false)),
                gesture_end: std::array::from_fn(|_| AtomicBool::new(false)),
                active_preset: std::sync::atomic::AtomicU32::new(0),
                ab_snapshot: superduper_synth_core::gui::AbSnapshot::new(PARAMS.len()),
                scope: superduper_synth_core::gui::LiveScope::new(4096),
                active_sample: Mutex::new(empty_sample()),
                retired: Mutex::new(Vec::with_capacity(RETIRE_CAPACITY)),
                library: Mutex::new(Vec::new()),
                sample_roots: Mutex::new(bank::load_folders_config()),
                current_index: std::sync::atomic::AtomicI32::new(-1),
                host_sr: AtomicF32::new(48000.0),
                audition_request: std::sync::atomic::AtomicI32::new(-1),
            }),
        }
    }
    pub fn shared_handle(&self) -> SharedParams { Arc::clone(&self.inner) }
}

impl Default for PluginShared { fn default() -> Self { Self::new() } }
impl std::ops::Deref for PluginShared {
    type Target = SharedParamsInner;
    fn deref(&self) -> &SharedParamsInner { &self.inner }
}
impl<'a> clack_plugin::plugin::PluginShared<'a> for PluginShared {}

/// Recall a factory preset — playback character only: the `Sample` slot is
/// never touched (which sample is loaded belongs to the session, not to the
/// preset), and the selector itself is written last so the host and MCP read
/// the active index. Marks everything dirty (lesson 21d). Main thread only.
pub fn apply_preset(shared: &SharedParamsInner, preset_idx: usize) {
    let Some(preset) = presets::PRESETS.get(preset_idx) else { return };
    for (i, &v) in preset.values.iter().enumerate() {
        if i == P_PRESET || i == P_SAMPLE { continue; }
        if let Some(atom) = shared.params.get(i) {
            atom.store(v, Ordering::Relaxed);
            shared.dirty_params[i].store(true, Ordering::Relaxed);
        }
    }
    if let Some(atom) = shared.params.get(P_PRESET) {
        atom.store(preset_idx as f32, Ordering::Relaxed);
    }
    shared.dirty_params[P_PRESET].store(true, Ordering::Relaxed);
    shared.active_preset.store(preset_idx as u32, Ordering::Relaxed);
}

/// GUI helper: pick the i-th sample, decode it, swap the active_sample Arc
/// and point the `Sample` param at it. Called by the GUI when the user
/// clicks a dropdown entry.
pub fn pick_sample(shared: &SharedParamsInner, idx: usize) -> Result<String, String> {
    let label = load_sample_index(shared, idx)?;
    shared.params[P_SAMPLE].store(idx as f32, Ordering::Relaxed);
    shared.dirty_params[P_SAMPLE].store(true, Ordering::Relaxed);
    Ok(label)
}

/// Decode library entry `idx` and make it the active sample. The `Sample`
/// param is left alone: when the host set it, writing a clamped index back
/// made the value depend on which path (flush or process) delivered it —
/// clap-validator param-set-events, flaky with the library size (2026-10-21).
fn load_sample_index(shared: &SharedParamsInner, idx: usize) -> Result<String, String> {
    let lib = shared.library.lock();
    let entry = lib.get(idx)
        .cloned()
        .ok_or_else(|| format!("sample index {} out of range ({})", idx, lib.len()))?;
    drop(lib);
    let data = load_sample(&entry.path).map_err(|e| e.to_string())?;
    let label = format!("{} / {}", entry.pack, data.display_name);
    // Swap under the lock, free the old sample after releasing it: the audio
    // thread's try_lock must never wait behind a multi-MB dealloc.
    let old = std::mem::replace(&mut *shared.active_sample.lock(), Arc::new(data));
    drop(old);
    shared.current_index.store(idx as i32, Ordering::Relaxed);
    Ok(label)
}

/// Main-thread: if the `Sample` param points at a different library index
/// than the one currently loaded, decode that file and swap it in. This is
/// what makes the sampler **headless-selectable** — host automation, MCP, or
/// producer-pal can move the Sample param and get the audio to follow with no
/// GUI. Woken by the audio thread's `request_callback()` (→ `on_main_thread`)
/// and also driven by the main-thread param flush, so it works whether or not
/// the transport is running. Decoding allocates + does file I/O → main-thread
/// only, never call from `process()`. The param index is clamped to the
/// scanned library so an out-of-range automation value loads the last sample
/// instead of silently doing nothing.
pub fn maybe_load_pending_sample(shared: &SharedParamsInner) {
    // Free what the audio thread retired (off the audio thread).
    let freed = std::mem::take(&mut *shared.retired.lock());
    drop(freed);
    shared.retired.lock().reserve(RETIRE_CAPACITY);
    let want = shared.params[P_SAMPLE].load(Ordering::Relaxed).round() as i32;
    if want < 0 {
        return;
    }
    let lib_len = shared.library.lock().len();
    if lib_len == 0 {
        return;
    }
    let idx = (want as usize).min(lib_len - 1);
    if idx as i32 == shared.current_index.load(Ordering::Relaxed) {
        return;
    }
    match load_sample_index(shared, idx) {
        Ok(name) => slog!("headless sample load: idx {} -> {}", idx, name),
        Err(e) => slog!("headless sample load idx {} failed: {}", idx, e),
    }
}

/// GUI helper: rerun the folder scan using the user's edited folder
/// list and refresh the library. Returns the new entry count.
pub fn refresh_library(shared: &SharedParamsInner) -> usize {
    let folders = shared.sample_roots.lock().clone();
    let entries = scan_folders(&folders);
    let count = entries.len();
    *shared.library.lock() = entries;
    count
}

/// GUI helper: add a new sample root, persist the config, and rescan.
/// Skips paths that are empty, missing, or already in the list.
pub fn add_sample_root(shared: &SharedParamsInner, raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() { return Err("empty path".into()); }
    // Expand `~` to the home directory — by-far the most common form
    // a user types.
    let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .ok_or_else(|| "HOME not set".to_string())?;
        home.join(rest)
    } else {
        PathBuf::from(trimmed)
    };
    if !expanded.exists() {
        return Err(format!("path doesn't exist: {}", expanded.display()));
    }
    {
        let mut roots = shared.sample_roots.lock();
        if roots.iter().any(|p| p == &expanded) {
            return Err("already in the list".into());
        }
        roots.push(expanded.clone());
        let _ = bank::save_folders_config(&roots);
    }
    refresh_library(shared);
    Ok(expanded.display().to_string())
}

/// Remove an entry by index, persist, rescan.
pub fn remove_sample_root(shared: &SharedParamsInner, idx: usize) {
    {
        let mut roots = shared.sample_roots.lock();
        if idx < roots.len() {
            roots.remove(idx);
            let _ = bank::save_folders_config(&roots);
        }
    }
    refresh_library(shared);
}

/// Reset folder list to the built-in defaults, persist, rescan.
pub fn reset_sample_roots(shared: &SharedParamsInner) {
    {
        let defaults = bank::default_sample_folders();
        *shared.sample_roots.lock() = defaults.clone();
        let _ = bank::save_folders_config(&defaults);
    }
    refresh_library(shared);
}

// ---------------------------------------------------------------------------
// Main thread + audio processor
// ---------------------------------------------------------------------------

pub struct PluginMainThread<'a> {
    track_watch: superduper_synth_core::gui::TrackInfoWatch<'a>,
    shared: &'a PluginShared,
    gui_handle: Option<baseview::WindowHandle>,
    gui_resize: gui::ResizeBridge,
}
impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {
    /// Host main-thread callback — the audio thread calls `request_callback()`
    /// when the Sample param moved; here (off the RT thread) we decode + swap.
    fn on_main_thread(&mut self) {
        maybe_load_pending_sample(&self.shared.inner);
    }
}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    /// Host handle — used to wake the main thread (request_callback) when
    /// the Sample param is moved by host automation / MCP / producer-pal,
    /// so the (allocating, file-I/O) decode runs off the audio thread.
    host: HostAudioProcessorHandle<'a>,
    voices: [SampleVoice; VOICE_COUNT],
    next_age: u64,
    sample_rate: f32,
    /// Audition state. When the user clicks Play / the waveform, we
    /// trigger a NoteOn at the Root key and remember it here so we
    /// can deliver a matching NoteOff `audition_release_in` blocks
    /// later. Without that the voice's Sustain holds forever (at the
    /// default Sustain = 1.0) and the user has no way to stop it.
    audition_key: u8,
    audition_release_in: u32,
    /// The active sample as of this block (refreshed with try_lock, so a
    /// NoteOn never waits on the loader's lock).
    current: Arc<SampleData>,
    /// Arcs a voice let go of, waiting to move to `shared.retired`.
    /// Pre-allocated; never grows on the audio thread.
    retire_local: Vec<Arc<SampleData>>,
    /// CC 64 is down: NoteOffs are held until pedal-up.
    sustain_down: bool,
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
        init_logging();
        let sr = cfg.sample_rate as f32;
        slog!("activate sr={}", sr);
        shared.host_sr.store(sr, Ordering::Relaxed);
        // Decode the project's sample here, on the main thread, so the first
        // notes of an offline render or of playback right after project load
        // do not hit the empty placeholder.
        maybe_load_pending_sample(shared);
        let current = Arc::clone(&shared.active_sample.lock());
        Ok(Self {
            shared,
            host,
            voices: std::array::from_fn(|_| SampleVoice::default()),
            next_age: 0,
            sample_rate: sr,
            audition_key: 0,
            audition_release_in: 0,
            current,
            retire_local: Vec::with_capacity(RETIRE_CAPACITY),
            sustain_down: false,
        })
    }

    fn process(
        &mut self,
        process: Process,
        mut audio: Audio,
        events: Events,
    ) -> Result<ProcessStatus, PluginError> {
        // Song time for the bus key frames; their flush runs when this drops.
        let _block = self.shared.scope.block(process.transport);
        // Flush denormals to zero — long decays / feedback loops
        // otherwise generate ≈10⁻³⁸ floats that murder CPU and cause
        // periodic ticks at the buffer rate. RAII restores host CSR.
        let _denormals = superduper_dsp_sdk::denormals::Guard::new();
        superduper_dsp_sdk::clap_helpers::apply_param_events(&self.shared.params, events.input);
        superduper_dsp_sdk::clap_helpers::emit_dirty_param_events(
            &self.shared.params, &self.shared.dirty_params, events.output);
        superduper_dsp_sdk::clap_helpers::emit_gesture_events(
            &self.shared.gesture_begin, &self.shared.gesture_end, events.output);

        // If the Sample param was moved by the host / MCP / producer-pal to a
        // different library index than what's loaded, wake the main thread to
        // decode + swap it in. load_sample allocates + reads the file, so it's
        // forbidden here — we only request the callback (cheap, lock-free).
        let want = self.shared.params[P_SAMPLE].load(Ordering::Relaxed).round() as i32;
        if want >= 0 && want != self.shared.current_index.load(Ordering::Relaxed) {
            self.host.shared().request_callback();
        }

        let bypassed = self.shared.bypass.load(Ordering::Relaxed);
        let sr = self.sample_rate;

        // GUI audition — fire one NoteOn for whichever key the GUI
        // requested (waveform click or Play button), then schedule a
        // matching NoteOff a few blocks later so the voice doesn't
        // hold forever on Sustain = 1.0.
        let req = self.shared.audition_request.swap(-1, Ordering::AcqRel);
        if req >= 0 && req < 128 {
            self.trigger(req as u8, 0.85, -1);
            self.audition_key = req as u8;
            // ~80 ms of attack/decay before we hand off to Release,
            // long enough for the user to perceive the transient body
            // of a percussion sample and for sustained samples to
            // start fading cleanly via the ADSR release tail.
            self.audition_release_in = 4;
        }
        if self.audition_release_in > 0 {
            self.audition_release_in -= 1;
            if self.audition_release_in == 0 {
                self.release(self.audition_key);
            }
        }

        // Audio render.
        let load = |i: usize| self.shared.params[i].load(Ordering::Relaxed);
        let params = VoiceParams {
            host_sr: sr,
            root_key: load(P_ROOT),
            tune_st: load(P_TUNE),
            fine_cents: load(P_FINE),
            loop_on: load(P_LOOP) >= 0.5,
            loop_start_frac: load(P_LOOP_START),
            loop_end_frac: load(P_LOOP_END),
            trim_start_frac: load(P_TRIM_START),
            trim_end_frac: load(P_TRIM_END),
            env: AdsrParams::adsr(sr, load(P_ATTACK), load(P_DECAY), load(P_SUSTAIN), load(P_RELEASE)),
            output_lin: 10f32.powf(load(P_OUTPUT) / 20.0),
            reverse: load(P_REVERSE) >= 0.5,
            filter_mode: filter_mode_from_param(load(P_FILTER_TYPE)),
            cutoff_hz: cutoff_units_to_hz(load(P_CUTOFF)),
            resonance: load(P_RESO),
            env_to_cutoff_st: load(P_ENV_CUTOFF),
            vel_to_amp: load(P_VEL_AMP),
            vel_to_cutoff_st: load(P_VEL_CUTOFF),
        };

        // Pick up a new active sample without ever blocking on the lock.
        if let Some(g) = self.shared.active_sample.try_lock() {
            if !Arc::ptr_eq(&g, &self.current) {
                let fresh = Arc::clone(&g);
                drop(g);
                let old = std::mem::replace(&mut self.current, fresh);
                self.retire(old);
            }
        }

        let mut rendered = false;
        for mut port_pair in &mut audio {
            let Some(channel_pairs) = port_pair.channels()?.into_f32() else { continue };
            // Two channels straight off the iterator. This used to `.collect()`
            // into a Vec — one heap allocation per block on the audio thread,
            // in five instruments. `.collect()` does not look like `vec![`, so
            // the lexical rt_safety scan never saw it; the counting allocator
            // in sdsp-test-kit did.
            let mut writers = channel_pairs
                .into_iter()
                .filter_map(superduper_dsp_sdk::clap_helpers::output_slice);
            let (Some(out_l), Some(out_r)) = (writers.next(), writers.next()) else {
                continue;
            };
            let frames = out_l.len().min(out_r.len());

            if rendered {
                out_l[..frames].fill(0.0);
                out_r[..frames].fill(0.0);
                continue;
            }
            rendered = true;
            // Sample-accurate: render up to each event batch, then apply it.
            for batch in events.input.batch() {
                for ev in batch.events() {
                    if let Some(core) = ev.as_core_event() {
                        self.handle_event(core);
                    }
                }
                let start = batch.first_sample().min(frames);
                let end = batch.next_batch_first_sample().unwrap_or(frames).min(frames);
                if end > start {
                    self.render(&mut out_l[start..end], &mut out_r[start..end], params, bypassed);
                }
            }
        }
        if !rendered {
            // No output port this block: still apply the events.
            for ev in events.input {
                if let Some(core) = ev.as_core_event() { self.handle_event(core); }
            }
        }
        self.flush_retired();

        Ok(ProcessStatus::Continue)
    }
}

impl<'a> PluginAudioProcessor<'a> {
    fn trigger(&mut self, key: u8, velocity: f32, note_id: i32) {
        self.next_age = self.next_age.wrapping_add(1);
        let stamp = self.next_age;
        // Find an idle voice or steal the oldest.
        let load = |i: usize| self.shared.params[i].load(Ordering::Relaxed);
        let params = VoiceParams {
            host_sr: self.sample_rate,
            root_key: load(P_ROOT),
            tune_st: load(P_TUNE),
            fine_cents: load(P_FINE),
            loop_on: load(P_LOOP) >= 0.5,
            loop_start_frac: load(P_LOOP_START),
            loop_end_frac: load(P_LOOP_END),
            trim_start_frac: load(P_TRIM_START),
            trim_end_frac: load(P_TRIM_END),
            env: AdsrParams::adsr(self.sample_rate, load(P_ATTACK), load(P_DECAY), load(P_SUSTAIN), load(P_RELEASE)),
            output_lin: 10f32.powf(load(P_OUTPUT) / 20.0),
            reverse: load(P_REVERSE) >= 0.5,
            filter_mode: filter_mode_from_param(load(P_FILTER_TYPE)),
            cutoff_hz: cutoff_units_to_hz(load(P_CUTOFF)),
            resonance: load(P_RESO),
            env_to_cutoff_st: load(P_ENV_CUTOFF),
            vel_to_amp: load(P_VEL_AMP),
            vel_to_cutoff_st: load(P_VEL_CUTOFF),
        };
        let note = PendingNote { key, velocity, note_id, age_stamp: stamp, sample: Arc::clone(&self.current) };
        let slot_idx = pick_steal_slot(&self.voices);
        let fade = (self.sample_rate * voice::STEAL_FADE_SECONDS) as u32;
        if let Some(old) = self.voices[slot_idx].start_or_steal(note, fade, params) {
            self.retire(old);
        }
    }

    fn render(&mut self, out_l: &mut [f32], out_r: &mut [f32], params: VoiceParams, bypassed: bool) {
        for i in 0..out_l.len().min(out_r.len()) {
            let mut l = 0.0_f32;
            let mut r = 0.0_f32;
            for v in 0..VOICE_COUNT {
                let mut gone = None;
                let (vl, vr) = self.voices[v].process(params, &mut gone);
                if let Some(old) = gone { self.retire(old); }
                l += vl;
                r += vr;
            }
            if bypassed { l = 0.0; r = 0.0; }
            out_l[i] = l;
            out_r[i] = r;
            self.shared.scope.push((l + r) * 0.5);
        }
    }

    fn handle_event(&mut self, core: CoreEventSpace<'_>) {
        match core {
            CoreEventSpace::NoteOn(n) => {
                let Match::Specific(k) = n.key() else { return };
                let velocity = n.velocity().clamp(0.0, 1.0) as f32;
                let note_id = match n.note_id() {
                    Match::Specific(id) => id as i32,
                    _ => -1,
                };
                self.trigger(k as u8, velocity, note_id);
            }
            CoreEventSpace::NoteOff(n) => match n.key() {
                Match::Specific(k) => self.release(k as u8),
                // Wildcard: the host releases everything.
                _ => self.release_all(),
            },
            CoreEventSpace::NoteChoke(n) => match n.key() {
                Match::Specific(k) => self.release(k as u8),
                _ => self.release_all(),
            },
            CoreEventSpace::Midi(m) => {
                let d = m.data();
                match d[0] & 0xF0 {
                    0x90 if d[2] > 0 => self.trigger(d[1], d[2] as f32 / 127.0, -1),
                    0x90 | 0x80 => self.release(d[1]),
                    0xB0 => match d[1] {
                        64 => self.set_sustain(d[2] >= 64),
                        120 | 123 => { self.sustain_down = false; self.release_all(); }
                        _ => {}
                    },
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn release(&mut self, key: u8) {
        let held = self.sustain_down;
        let mut gone: [Option<Arc<SampleData>>; VOICE_COUNT] = Default::default();
        for (v, slot) in self.voices.iter_mut().zip(gone.iter_mut()) {
            if v.pending.as_ref().is_some_and(|p| p.key == key) {
                // Released before its steal fade ended: it never starts.
                *slot = v.cancel_pending();
            } else if v.key == key {
                if held { v.sustained = true; } else { v.gate_off(); v.key = NOTE_FREE; }
            }
        }
        for old in gone.into_iter().flatten() { self.retire(old); }
    }

    fn release_all(&mut self) {
        let mut gone: [Option<Arc<SampleData>>; VOICE_COUNT] = Default::default();
        for (v, slot) in self.voices.iter_mut().zip(gone.iter_mut()) {
            *slot = v.cancel_pending();
            v.sustained = false;
            if v.key != NOTE_FREE { v.gate_off(); v.key = NOTE_FREE; }
        }
        for old in gone.into_iter().flatten() { self.retire(old); }
    }

    fn set_sustain(&mut self, down: bool) {
        self.sustain_down = down;
        if !down {
            for v in self.voices.iter_mut() {
                if v.sustained {
                    v.sustained = false;
                    v.gate_off();
                    v.key = NOTE_FREE;
                }
            }
        }
    }

    /// Keep an Arc a voice let go of until a non-audio thread can drop it.
    fn retire(&mut self, old: Arc<SampleData>) {
        if self.retire_local.len() < self.retire_local.capacity() {
            self.retire_local.push(old);
        } else {
            // Pathological (64 swaps in one block): better a free here than
            // a growing Vec.
            drop(old);
        }
    }

    fn flush_retired(&mut self) {
        if self.retire_local.is_empty() { return; }
        if let Some(mut list) = self.shared.retired.try_lock() {
            while list.len() < list.capacity() {
                match self.retire_local.pop() {
                    Some(a) => list.push(a),
                    None => break,
                }
            }
        }
    }
}

/// Victim for a new note: an idle voice, else the oldest releasing one, else
/// the oldest that is not already fading out, else the oldest.
fn pick_steal_slot(voices: &[SampleVoice]) -> usize {
    let oldest = |pred: &dyn Fn(&SampleVoice) -> bool| {
        voices.iter().enumerate().filter(|(_, v)| pred(v)).min_by_key(|(_, v)| v.age_stamp).map(|(i, _)| i)
    };
    oldest(&|v| v.is_idle())
        .or_else(|| oldest(&|v| v.choke_remaining == 0 && v.pending.is_none() && v.env.is_releasing()))
        .or_else(|| oldest(&|v| v.choke_remaining == 0 && v.pending.is_none()))
        .or_else(|| oldest(&|_| true))
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// CLAP extensions
// ---------------------------------------------------------------------------

impl PluginAudioPortsImpl for PluginMainThread<'_> {
    fn count(&mut self, is_input: bool) -> u32 { if is_input { 0 } else { 1 } }
    fn get(&mut self, index: u32, is_input: bool, w: &mut AudioPortInfoWriter) {
        if is_input || index != 0 { return; }
        w.set(&AudioPortInfo {
            id: ClapId::new(0), name: b"Output", channel_count: 2,
            flags: AudioPortFlags::IS_MAIN, port_type: Some(AudioPortType::STEREO),
            in_place_pair: None,
        });
    }
}

impl PluginNotePortsImpl for PluginMainThread<'_> {
    fn count(&mut self, is_input: bool) -> u32 { if is_input { 1 } else { 0 } }
    fn get(&mut self, index: u32, is_input: bool, w: &mut NotePortInfoWriter) {
        if !is_input || index != 0 { return; }
        w.set(&NotePortInfo {
            id: ClapId::new(0), name: b"MIDI In",
            supported_dialects: NoteDialects::CLAP | NoteDialects::MIDI,
            preferred_dialect: Some(NoteDialect::Clap),
        });
    }
}

impl PluginMainThread<'_> {
    /// What a parameter value reads as — the one place for it, so the host's
    /// text entry (`text_to_value`) accepts exactly what the display shows.
    fn display_text<W: core::fmt::Write>(&mut self, id: ClapId, v: f64, w: &mut W) -> core::fmt::Result {
        let pid = id.get() as usize;
        if pid == P_LOOP {
            return write!(w, "{}", if v >= 0.5 { "On" } else { "Off" });
        }
        if pid == P_PRESET {
            if let Some(r) = superduper_dsp_sdk::clap_helpers::preset_value_to_text(
                |i| presets::PRESETS.get(i).map(|p| p.name),
                v,
                w,
            ) {
                return r;
            }
        }
        if pid == P_SAMPLE {
            // Show "Pack / file stem" instead of a number.
            let lib = self.shared.library.lock();
            if let Some(entry) = lib.get(v.round() as usize) {
                if let Some(stem) = entry.path.file_stem() {
                    return write!(w, "{} / {}", entry.pack, stem.to_string_lossy());
                }
            }
        }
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
        if id.get() as usize == P_PRESET {
            if let Some(v) = superduper_dsp_sdk::clap_helpers::preset_text_to_value(
                presets::PRESETS.len(),
                |i| presets::PRESETS.get(i).map(|p| p.name),
                t,
            ) {
                return Some(v);
            }
        }
        superduper_dsp_sdk::clap_helpers::ParamDef::text_to_value_by_display(PARAMS, id, t, |v, s| self.display_text(id, v, s))
    }
    fn flush(&mut self, ev: &InputEvents, _: &mut OutputEvents) {
        superduper_dsp_sdk::clap_helpers::apply_param_events(&self.shared.params, ev);
        // Main-thread flush (transport stopped / idle track): the audio
        // thread may never run its request_callback, so honour a Sample-param
        // change right here too, off the RT path.
        maybe_load_pending_sample(&self.shared.inner);
    }
}

impl PluginAudioProcessorParams for PluginAudioProcessor<'_> {
    fn flush(&mut self, ev: &InputEvents, _: &mut OutputEvents) {
        superduper_dsp_sdk::clap_helpers::apply_param_events(&self.shared.params, ev);
    }
}

superduper_dsp_sdk::simple_state_impl!(PluginMainThread<'_>);

use clack_extensions::gui::{
    AspectRatioStrategy, GuiApiType, GuiConfiguration, GuiResizeHints, GuiSize, PluginGuiImpl,
    Window as ClapGuiWindow,
};

impl PluginGuiImpl for PluginMainThread<'_> {
    fn is_api_supported(&mut self, c: GuiConfiguration) -> bool {
        if c.is_floating { return false; }
        c.api_type == GuiApiType::COCOA || c.api_type == GuiApiType::WIN32 || c.api_type == GuiApiType::X11
    }
    fn get_preferred_api(&mut self) -> Option<GuiConfiguration<'_>> {
        let api_type = if cfg!(target_os = "macos") { GuiApiType::COCOA }
        else if cfg!(target_os = "windows") { GuiApiType::WIN32 }
        else { GuiApiType::X11 };
        Some(GuiConfiguration { api_type, is_floating: false })
    }
    fn create(&mut self, _: GuiConfiguration) -> Result<(), PluginError> { Ok(()) }
    fn destroy(&mut self) { self.gui_handle = None; }
    fn set_scale(&mut self, _: f64) -> Result<(), PluginError> { Ok(()) }
    fn get_size(&mut self) -> Option<GuiSize> {
        Some(GuiSize {
            width: self.gui_resize.0.load(Ordering::Relaxed),
            height: self.gui_resize.1.load(Ordering::Relaxed),
        })
    }
    fn can_resize(&mut self) -> bool { true }
    fn get_resize_hints(&mut self) -> Option<GuiResizeHints> {
        Some(GuiResizeHints {
            can_resize_horizontally: true, can_resize_vertically: true,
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
        self.gui_resize.0.store(w, Ordering::Relaxed);
        self.gui_resize.1.store(h, Ordering::Relaxed);
        Ok(())
    }
    fn set_parent(&mut self, window: ClapGuiWindow) -> Result<(), PluginError> {
        let handle = gui::open_window(&window, self.shared.shared_handle(), self.gui_resize.clone());
        self.gui_handle = Some(handle);
        Ok(())
    }
    fn show(&mut self) -> Result<(), PluginError> { Ok(()) }
    fn hide(&mut self) -> Result<(), PluginError> { Ok(()) }
    fn set_transient(&mut self, _: ClapGuiWindow) -> Result<(), PluginError> { Ok(()) }
}

pub struct SuperDuperSampler;

impl Plugin for SuperDuperSampler {
    type AudioProcessor<'a> = PluginAudioProcessor<'a>;
    type Shared<'a> = PluginShared;
    type MainThread<'a> = PluginMainThread<'a>;

    fn declare_extensions(builder: &mut PluginExtensions<Self>, _: Option<&Self::Shared<'_>>) {
        builder
            .register::<PluginAudioPorts>()
            .register::<PluginNotePorts>()
            .register::<PluginParams>()
            .register::<PluginState>()
            .register::<clack_extensions::gui::PluginGui>()
            .register::<clack_extensions::track_info::PluginTrackInfo>()
            .register::<superduper_dsp_sdk::preset_load::PluginPresetLoad>();
    }
}

impl DefaultPluginFactory for SuperDuperSampler {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new("co.superduperai.sampler", plugin_display_name!("SuperDuper Sampler"))
            .with_vendor("SuperDuperAI")
            .with_version(version_string!("0.2"))
            .with_description("Polyphonic WAV sampler — scans known folders, plays any one-shot with pitch + ADSR + loop")
            .with_features([INSTRUMENT, STEREO, SAMPLER])
    }
    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        let shared = PluginShared::new();
        // Scan folders eagerly so the GUI dropdown is populated the
        // moment the user opens the window. Decoding is lazy — we
        // don't load any audio until they pick something.
        let count = refresh_library(&shared.inner);
        slog!("Sampler new_shared: found {} samples in default folders", count);
        // Background decoder thread: watches the `Sample` param and loads the
        // file off the RT thread whenever it changes. This is what makes the
        // sampler reliably **headless-selectable** (host automation / MCP /
        // producer-pal), independent of whether the host services
        // request_callback/on_main_thread — REAPER routes param flushes for an
        // active plugin to the audio thread, where decoding is forbidden, so
        // the callback path alone never fired. Holds a `Weak` so the thread
        // exits on its own when this plugin instance is dropped. The decode
        // (file I/O + resample) happens here; only the finished Arc is swapped
        // into `active_sample` under a brief lock — the audio thread never
        // blocks on I/O.
        let weak = std::sync::Arc::downgrade(&shared.inner);
        let _ = std::thread::Builder::new()
            .name("sdsp-sampler-loader".into())
            .spawn(move || loop {
                match weak.upgrade() {
                    Some(inner) => {
                        maybe_load_pending_sample(&inner);
                        drop(inner);
                    }
                    None => break,
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            });
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Sampler", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), Some(mail::handle));
        Ok(shared)
    }
    fn new_main_thread<'a>(host: HostMainThreadHandle<'a>, shared: &'a PluginShared)
        -> Result<PluginMainThread<'a>, PluginError>
    {
        let track_watch = superduper_synth_core::gui::TrackInfoWatch::new(host, &shared.scope);
        Ok(PluginMainThread {
            track_watch,
            shared, gui_handle: None, gui_resize: gui::new_resize_bridge(),
        })
    }
}

clack_export_entry!(SinglePluginEntry<SuperDuperSampler>);

/// `clap.preset-load/2`: a host recalls a factory preset by index or name
/// (sdsp-chain's `preset = …`). The Preset param itself is only a label.
impl superduper_dsp_sdk::preset_load::PluginPresetLoadImpl for PluginMainThread<'_> {
    fn from_location(&mut self, kind: u32, _location: Option<&CStr>, key: Option<&CStr>) -> bool {
        let names = presets::PRESETS.iter().map(|p| p.name).collect::<Vec<_>>();
        superduper_dsp_sdk::preset_load::load_named(kind, key, &names, |i| apply_preset(&self.shared.inner, i))
    }
}

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}
