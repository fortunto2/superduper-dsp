//! SuperDuper Kubyz — physical-model jaw-harp synth.
//!
//! Architecture mirrors Pad/Wave: 8-voice pool, sample-accurate batching,
//! click-free voice steal, soft-fade choke. DSP is additive-16-harmonics
//! plus a 1–6 band formant bank (3 by default, matching KubizBeat's
//! KubyzVoice.swift; the GUI's formant editor adds / removes bands).
//!
//! Harmonic amplitudes are kept in a `Mutex<[f32; N_HARMONICS]>` on the
//! Shared so the GUI can let the user draw them live. Presets ship as
//! Rust consts (see `presets.rs`).

#![allow(clippy::missing_safety_doc)]

pub mod formant_editor; // direct-manipulation formant shapes (drag / stretch / add / remove)
pub mod formants; // the 1–6 band formant set: model + atomics + persistence glue
pub mod gui;
pub mod mail; // harmonics + formants as a bus-mailbox document for agents
pub mod presets;
pub mod user_extra;
// Kubyz voice + trajectory DSP moved to synth-core (so iOS/live2play reuses it). Re-export under the
// old paths so every reference keeps working; the old src/voice.rs + src/trajectory.rs are now dead.
pub use superduper_synth_core::kubyz::trajectory as trajectory;
pub use superduper_synth_core::kubyz::voice as voice;

use atomic_float::AtomicF32;
use clack_common::events::Match;
use clack_common::events::Pckn;
use clack_common::events::event_types::ParamValueEvent;
use clack_common::events::spaces::CoreEventSpace;
use clack_common::utils::{ClapId, Cookie};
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
use clack_extensions::state::{PluginState, PluginStateImpl};
use clack_common::stream::{InputStream, OutputStream};
use clack_plugin::plugin::features::*;
use clack_plugin::prelude::*;

use std::ffi::CStr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use superduper_dsp_sdk::clap_helpers::ParamDef;
use superduper_dsp_sdk::{build_date, build_num, plugin_display_name, version_string};
use superduper_dsp_sdk::slog;

/// Per-plugin log file: `~/.superduper-dsp/kubyz.log`. Idempotent.
fn init_logging() { superduper_dsp_sdk::log::init("kubyz"); }
use superduper_synth_core::dsp_blocks::{AdsrEnvelope, AdsrParams, SmoothedParam, midi_note_to_hz};

use presets::{presets, KubyzPreset, N_HARMONICS, PRESET_COUNT};
use superduper_synth_core::kubyz::formant_bank::FormantBands;
use voice::{KubyzParams, KubyzVoice, NOTE_FREE};

// ---------------------------------------------------------------------------
// Params
// ---------------------------------------------------------------------------

pub const PARAMS: &[ParamDef] = &[
    ParamDef { id: 0, name: b"F1",        min: 80.0,   max: 1500.0, default: 705.0,  unit: "Hz" },
    ParamDef { id: 1, name: b"F2",        min: 200.0,  max: 3500.0, default: 1301.0, unit: "Hz" },
    ParamDef { id: 2, name: b"F3",        min: 600.0,  max: 6000.0, default: 2165.0, unit: "Hz" },
    ParamDef { id: 3, name: b"VoxMix",    min: 0.0,    max: 1.0,    default: 1.0,    unit: ""   },
    ParamDef { id: 4, name: b"Vel Shift", min: 0.0,    max: 0.5,    default: 0.15,   unit: ""   },
    ParamDef { id: 5, name: b"Bright",    min: 0.0,    max: 2.0,    default: 1.0,    unit: ""   },
    // Tongue Pitch — shifts the fundamental in semitones away from the
    // MIDI note. Real kubyz/khomus instruments have a fixed tongue
    // frequency (≈ 80–300 Hz across the family); use this to dial in
    // the "physical" pitch of the instrument you want to model.
    // Range = ±36 ST (3 octaves either way) is generous and covers
    // every Bashkir-to-Yakut variant.
    ParamDef { id: 6, name: b"Attack",    min: 0.001,  max: 2.0,    default: 0.003,  unit: "s"  },
    ParamDef { id: 7, name: b"Decay",     min: 0.01,   max: 4.0,    default: 1.2,   unit: "s"  },
    ParamDef { id: 8, name: b"Sustain",   min: 0.0,    max: 1.0,    default: 0.0,   unit: ""   },
    ParamDef { id: 9, name: b"Release",   min: 0.01,   max: 4.0,    default: 0.3,   unit: "s"  },
    ParamDef { id: 10, name: b"Output",   min: -36.0,  max: 6.0,    default: -8.0,   unit: "dB" },
    ParamDef { id: 11, name: b"Tongue ST",min: -36.0,  max: 36.0,   default: 0.0,    unit: "ST" },
    // ---- Mouth trajectory (formant motion) ----
    // Pick a path shape — the cursor auto-walks around the F1/F2 centre
    // along it at MouthRate Hz, modulating the formant in real time the
    // way a player's tongue/mouth moves on a real kubyz.
    ParamDef { id: 12, name: b"Mouth Shp",min: 0.0,    max: 4.0,    default: 0.0,    unit: ""   },
    ParamDef { id: 13, name: b"Mouth Rate", min: 0.05, max: 20.0,   default: 1.5,    unit: "Hz" },
    ParamDef { id: 14, name: b"Mouth Dep", min: 0.0,   max: 1.0,    default: 0.0,    unit: ""   },
    // Trajectory X position as an equal-power pan. 0 = formant stereo
    // only (cursor moves in mono), 1 = the cursor literally pans the
    // sound around the stereo field. Combine with a circle for a
    // surround-style rotation, or with a line for ping-pong.
    ParamDef { id: 15, name: b"Mouth Stereo", min: 0.0, max: 1.0,   default: 0.0,    unit: ""   },
    // Pitch-bend range in semitones — applied symmetrically (±N ST).
    // 2 ST is the General MIDI default; 12 ST = whole octave bend.
    ParamDef { id: 16, name: b"Bend Range",   min: 0.0, max: 24.0,  default: 2.0,    unit: "ST" },
    // Tempo-sync the Mouth Rate to the host BPM. 0 = free Hz (use Mouth
    // Rate above), 1 = sync (use Mouth Div).
    ParamDef { id: 17, name: b"M Sync",        min: 0.0, max: 1.0,   default: 0.0,    unit: ""   },
    // Note division — see synth_core::dsp_blocks::sync_division_label.
    // 0=1/1, 4=1/4, 7=1/8, 10=1/16, etc.
    ParamDef { id: 18, name: b"M Div",         min: 0.0, max: 11.0,  default: 4.0,    unit: ""   },
    // Preset / voice selector — stepped 0..N-1. Set from the host or an
    // agent (producer-pal / MCP) to recall a whole preset (harmonics +
    // formant + envelope) without opening the GUI. The recall (apply_preset)
    // touches the formant Mutexes / harmonic table, so it runs on the main
    // thread — see PluginMainThreadParams::flush + on_main_thread. Default
    // 1.0 = Bashkir, matching active_preset's initial value.
    ParamDef { id: 19, name: b"Preset",        min: 0.0, max: (PRESET_COUNT - 1) as f64, default: 1.0, unit: "" },
];

/// Params that are discrete: enums, booleans, the preset selector. Declared to
/// the host with IS_STEPPED so it quantises automation instead of sweeping
/// through the intermediate values — a ramp across a preset selector otherwise
/// recalls every kit between the two endpoints.
const STEPPED_PARAMS: &[u32] = &[19];

pub const P_F1: usize = 0;
pub const P_F2: usize = 1;
pub const P_F3: usize = 2;
pub const P_VOX_MIX: usize = 3;
pub const P_VEL_SHIFT: usize = 4;
pub const P_BRIGHT: usize = 5;
pub const P_ATTACK: usize = 6;
pub const P_DECAY: usize = 7;
pub const P_SUSTAIN: usize = 8;
pub const P_RELEASE: usize = 9;
pub const P_OUTPUT: usize = 10;
pub const P_TONGUE_ST: usize = 11;
pub const P_MOUTH_SHAPE: usize = 12;
pub const P_MOUTH_RATE: usize = 13;
pub const P_MOUTH_DEPTH: usize = 14;
pub const P_MOUTH_STEREO: usize = 15;
pub const P_BEND_RANGE: usize = 16;
pub const P_MOUTH_SYNC: usize = 17;
pub const P_MOUTH_DIV: usize = 18;
pub const P_PRESET: usize = 19;

pub const VOICE_COUNT: usize = 8;

// ---------------------------------------------------------------------------
// Shared
// ---------------------------------------------------------------------------

pub type SharedParams = std::sync::Arc<SharedParamsInner>;

pub struct SharedParamsInner {
    pub params: [AtomicF32; PARAMS.len()],
    pub bypass: AtomicBool,
    pub active_voices: AtomicU32,
    /// Active 16-harmonic amplitude table. Atomic per slot so the GUI's
    /// harmonic-bar editor can scribble into it without a lock and the
    /// audio thread can read directly per render call.
    pub harmonics: [AtomicF32; N_HARMONICS],
    /// Formant bandwidths / gains. Atomics, not a Mutex: the audio thread read
    /// these twice per event batch, and the GUI writes them during preset
    /// apply and state load — so a preset recall while notes were playing
    /// could block the callback. Same treatment `harmonics` above already had,
    /// and the codebase's own rule: atomics only inside process().
    ///
    /// Sized for the editor's maximum of six bands; slots ≥ `formant_count`
    /// are kept (so removing and re-adding restores a band) but not heard.
    pub formant_bw: [AtomicF32; formants::MAX_FORMANTS],
    pub formant_gain: [AtomicF32; formants::MAX_FORMANTS],
    /// Centres of formant bands 4–6. Bands 1–3 are the F1/F2/F3 params.
    pub formant_hi_f: [AtomicF32; formants::MAX_FORMANTS - formants::PARAM_BANDS],
    /// Live formant bands, 1..=6. 3 for every pre-editor project and preset.
    pub formant_count: AtomicU32,
    /// MIDI key of the most recent note (written by the audio thread on
    /// NoteOn). The formant editor draws the 16 harmonics at this pitch.
    pub last_key: AtomicU32,
    /// Continuously-advanced LFO phase for the mouth trajectory — the
    /// audio thread bumps it once per sample at MouthRate, the GUI reads
    /// it to animate the cursor on the vowel pad.
    pub mouth_phase: AtomicF32,
    /// Per-param dirty flag — the GUI sets it whenever the user moves a
    /// slider / drags the vowel pad / picks a preset. The audio thread
    /// turns each `true` into a `ParamValueEvent` in the host's output
    /// queue so REAPER records the move into the automation lane.
    pub dirty_params: [AtomicBool; PARAMS.len()],
    pub gesture_begin: [AtomicBool; PARAMS.len()],
    pub gesture_end: [AtomicBool; PARAMS.len()],
    /// Live pitch-bend in semitones (signed). Updated by MIDI 0xE0
    /// pitch-bend events and consumed by the audio thread when computing
    /// each voice's frequency.
    pub pitch_bend_st: AtomicF32,
    /// Live MIDI CC7 (Channel Volume) 0..1, default 1.0 (full). Drives a
    /// smoothed output VCA so a breath controller / mod wheel rig can swell
    /// volume expressively without touching the Output param.
    pub cc_volume: AtomicF32,
    /// Live host tempo in BPM — written from TransportEvents, read by
    /// the audio thread when computing tempo-synced rates.
    pub host_bpm: AtomicF32,
    /// A/B snapshot pair — two memorised states of every CLAP param.
    /// User flips between them to compare tweaks without losing either.
    pub ab_snapshot: superduper_synth_core::gui::AbSnapshot,
    /// Live oscilloscope ring buffer — audio thread pushes the L/R-summed
    /// output, GUI draws the last ~512 samples.
    pub scope: superduper_synth_core::gui::LiveScope,
    /// Right-click → MIDI Learn map (CC → param idx).
    pub midi_learn: superduper_synth_core::gui::MidiLearnState,
    /// Currently-selected preset index — persisted via KubyzState so the
    /// dropdown survives project reopens.
    pub active_preset: AtomicU32,
}

pub struct PluginShared {
    pub inner: SharedParams,
}

/// Band `i` of a 3-band preset, with the free-slot defaults above it.
fn init_band(p: &KubyzPreset, i: usize) -> formants::Band {
    if i < formants::PARAM_BANDS {
        formants::Band { f: p.formant.f[i], bw: p.formant.bw[i], gain: p.formant.gain[i] }
    } else {
        formants::FREE_DEFAULTS[i - formants::PARAM_BANDS]
    }
}

impl PluginShared {
    pub fn new() -> Self {
        // Bashkir as the default landing patch — it's the most representative
        // jaw-harp tone in the library and the one the user reaches for first.
        let init = &presets()[1];
        // PARAMS defaults equal this preset (CLAP: default_value = what a fresh
        // instance reads; clap-validator checks it) — the stores below keep the
        // two in step if the preset changes.
        let params = std::array::from_fn(|i| AtomicF32::new(PARAMS[i].default as f32));
        // Pre-load the preset's formant / envelope so the loaded plugin
        // already sounds like Bashkir without the user having to pick it.
        params[P_F1].store(init.formant.f[0], Ordering::Relaxed);
        params[P_F2].store(init.formant.f[1], Ordering::Relaxed);
        params[P_F3].store(init.formant.f[2], Ordering::Relaxed);
        params[P_VOX_MIX].store(init.default_vox_mix, Ordering::Relaxed);
        params[P_VEL_SHIFT].store(init.velocity_formant_shift, Ordering::Relaxed);
        params[P_ATTACK].store(init.attack_s, Ordering::Relaxed);
        params[P_DECAY].store(init.decay_s, Ordering::Relaxed);
        params[P_SUSTAIN].store(init.sustain, Ordering::Relaxed);
        params[P_RELEASE].store(init.release_s, Ordering::Relaxed);
        let harmonics = std::array::from_fn(|i| AtomicF32::new(init.harmonics[i]));
        Self {
            inner: std::sync::Arc::new(SharedParamsInner {
                params,
                bypass: AtomicBool::new(false),
                active_voices: AtomicU32::new(0),
                harmonics,
                formant_bw: std::array::from_fn(|i| AtomicF32::new(init_band(init, i).bw)),
                formant_gain: std::array::from_fn(|i| AtomicF32::new(init_band(init, i).gain)),
                formant_hi_f: std::array::from_fn(|j| AtomicF32::new(formants::FREE_DEFAULTS[j].f)),
                formant_count: AtomicU32::new(formants::DEFAULT_COUNT as u32),
                // D2 — the typical kubyz pitch — until the first note arrives.
                last_key: AtomicU32::new(50),
                mouth_phase: AtomicF32::new(0.0),
                dirty_params: std::array::from_fn(|_| AtomicBool::new(false)),
                gesture_begin: std::array::from_fn(|_| AtomicBool::new(false)),
                gesture_end: std::array::from_fn(|_| AtomicBool::new(false)),
                pitch_bend_st: AtomicF32::new(0.0),
                cc_volume: AtomicF32::new(1.0),
                host_bpm: AtomicF32::new(120.0),
                ab_snapshot: superduper_synth_core::gui::AbSnapshot::new(PARAMS.len()),
                scope: superduper_synth_core::gui::LiveScope::new(4096),
                midi_learn: {
                    let m = superduper_synth_core::gui::MidiLearnState::new();
                    // 128 CCs max: with the capacity reserved up front, a
                    // Learn insert on the audio thread never allocates
                    // (`replace` clears, which keeps the capacity).
                    m.mappings.lock().reserve(128);
                    m
                },
                // Default to preset index 1 (Bashkir) — matches the harmonic /
                // formant defaults loaded above.
                active_preset: AtomicU32::new(1),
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
impl<'a> clack_plugin::plugin::PluginShared<'a> for PluginShared {}

/// Push every field of `preset` into Shared — used by the GUI when the
/// user picks a preset.
pub fn apply_preset(shared: &SharedParamsInner, preset: &KubyzPreset) {
    shared.params[P_F1].store(preset.formant.f[0], Ordering::Relaxed);
    shared.params[P_F2].store(preset.formant.f[1], Ordering::Relaxed);
    shared.params[P_F3].store(preset.formant.f[2], Ordering::Relaxed);
    shared.params[P_ATTACK].store(preset.attack_s, Ordering::Relaxed);
    shared.params[P_DECAY].store(preset.decay_s, Ordering::Relaxed);
    shared.params[P_SUSTAIN].store(preset.sustain, Ordering::Relaxed);
    shared.params[P_RELEASE].store(preset.release_s, Ordering::Relaxed);
    shared.params[P_VEL_SHIFT].store(preset.velocity_formant_shift, Ordering::Relaxed);
    shared.params[P_BRIGHT].store(1.0, Ordering::Relaxed);
    shared.params[P_VOX_MIX].store(preset.default_vox_mix, Ordering::Relaxed);
    for i in 0..N_HARMONICS {
        shared.harmonics[i].store(preset.harmonics[i], Ordering::Relaxed);
    }
    for i in 0..3 {
        shared.formant_bw[i].store(preset.formant.bw[i], Ordering::Relaxed);
        shared.formant_gain[i].store(preset.formant.gain[i], Ordering::Relaxed);
    }
    // Factory presets are 3-band: recalling one drops any added bands (they
    // stay in their slots, silent, until the editor adds a band again).
    shared.formant_count.store(formants::DEFAULT_COUNT as u32, Ordering::Relaxed);
    // Tell the audio thread every CLAP param changed so it emits a
    // ParamValue event to the host — preset picks become automation too.
    for flag in shared.dirty_params.iter() {
        flag.store(true, Ordering::Relaxed);
    }
}

/// Index-based wrapper around `apply_preset` so the shared SDK preset-recall
/// helpers (which work in preset *indices*) can drive Kubyz's reference-based
/// `apply_preset`. Recalls preset `idx`, then reflects the selection back into
/// the Preset selector param + the `active_preset` atomic so the host and any
/// agent reading params observe the active index. Allocation/locks are fine
/// here — this only ever runs on the main thread (on_main_thread / flush),
/// never in `process()`.
pub fn apply_preset_idx(shared: &SharedParamsInner, idx: usize) {
    let all = presets();
    let Some(preset) = all.get(idx) else { return };
    apply_preset(shared, preset);
    // Reflect the recalled index into the selector param so host/MCP read the
    // re-firing. apply_preset already marked every dirty flag (incl. P_PRESET).
    if let Some(atom) = shared.params.get(P_PRESET) {
        atom.store(idx as f32, Ordering::Relaxed);
    }
    shared.active_preset.store(idx as u32, Ordering::Relaxed);
}

/// GUI helper — write into a param atomic and signal that the host should
/// be told about the change (so REAPER's automation lane records it).
pub fn write_param(shared: &SharedParamsInner, idx: usize, value: f32) {
    if let Some(atom) = shared.params.get(idx) {
        atom.store(value, Ordering::Relaxed);
        if let Some(flag) = shared.dirty_params.get(idx) {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

// ---------------------------------------------------------------------------
// Main-thread + audio processor
// ---------------------------------------------------------------------------

pub struct PluginMainThread<'a> {
    track_watch: superduper_synth_core::gui::TrackInfoWatch<'a>,
    shared: &'a PluginShared,
    gui_handle: Option<baseview::WindowHandle>,
    gui_resize: gui::ResizeBridge,
}
impl<'a> clack_plugin::plugin::PluginMainThread<'a, PluginShared> for PluginMainThread<'a> {
    /// Host main-thread callback — the audio thread calls request_callback()
    /// when the Preset param moved; here (main thread) the allocating /
    /// Mutex-locking recall is legal.
    fn on_main_thread(&mut self) {
    }
}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    /// Host handle — used to wake the main thread (request_callback) when a
    /// Preset param change needs the (locking/allocating) apply_preset recall.
    host: HostAudioProcessorHandle<'a>,
    voices: [KubyzVoice; VOICE_COUNT],
    next_age: u64,
    smooth_f1: SmoothedParam,
    smooth_f2: SmoothedParam,
    smooth_f3: SmoothedParam,
    smooth_vox: SmoothedParam,
    smooth_bright: SmoothedParam,
    smooth_output: SmoothedParam,
    smooth_cc_vol: SmoothedParam,
    /// Slewed formant gains (6) and band 4–6 centres (3). Gains of bands
    /// beyond `formant_count` slew to 0 before the band is dropped, so
    /// removing a formant in the editor fades instead of clicking.
    formant_gain_s: [f32; formants::MAX_FORMANTS],
    formant_hi_s: [f32; formants::MAX_FORMANTS - formants::PARAM_BANDS],
    sample_rate: f32,
}

/// Formant targets read once per event batch (atomics only), handed to
/// `render_subblock`. Bands 1–3 centres travel as the F1–F3 params.
#[derive(Clone, Copy)]
struct FormantTargets {
    hi_f: [f32; formants::MAX_FORMANTS - formants::PARAM_BANDS],
    bw: [f32; formants::MAX_FORMANTS],
    gain: [f32; formants::MAX_FORMANTS],
    count: usize,
}

#[inline]
fn matches_key(target: Match<u16>, key: u8) -> bool {
    match target {
        Match::All => true,
        Match::Specific(k) => k as u8 == key,
    }
}
#[inline]
fn matches_note_id(target: Match<u32>, note_id: i32) -> bool {
    match target {
        Match::All => true,
        Match::Specific(id) => id as i32 == note_id,
    }
}

impl<'a> PluginAudioProcessor<'a> {
    fn allocate_voice(&mut self, key: u8, velocity: f32, note_id: i32) {
        self.next_age = self.next_age.wrapping_add(1);
        let stamp = self.next_age;
        let sr = self.sample_rate;
        // 1. Retrigger — legato re-attack from the current level. `retrigger`
        // (not `gate_on`) avoids the PreDelay level=0 drop, and we deliberately
        // DON'T call `on_note_on` here: it rescatters the 16 oscillator phases
        // and restarts the note fade, both of which step a still-sounding voice
        // when the same key is replayed over a sustained drone → a click.
        for v in self.voices.iter_mut() {
            if v.key == key && v.note_id == note_id {
                v.env.retrigger();
                v.velocity = velocity;
                v.age_stamp = stamp;
                v.choke_remaining = 0;
                return;
            }
        }
        // 2. Free
        if let Some(v) = self.voices.iter_mut().find(|v| v.env.is_idle() && v.choke_remaining == 0) {
            v.key = key;
            v.note_id = note_id;
            v.velocity = velocity;
            v.age_stamp = stamp;
            v.env = AdsrEnvelope::default();
            v.env.gate_on();
            v.choke_remaining = 0;
            v.on_note_on(sr);
            self.shared.last_key.store(key as u32, Ordering::Relaxed);
            return;
        }
        self.shared.last_key.store(key as u32, Ordering::Relaxed);
        // 3. Steal — quietest releasing, else oldest. Skip voices already in a
        // deferred-steal fade (`choke_remaining > 0`): re-choking one resets its
        // ramp (a click) and clobbers the note parked on it. It frees in ~4 ms.
        let mut steal_idx = 0usize;
        let mut steal_score = f32::INFINITY;
        let mut found_release = false;
        for (i, v) in self.voices.iter().enumerate() {
            if v.choke_remaining > 0 {
                continue;
            }
            if v.env.is_releasing() {
                let lvl = v.env.level();
                if lvl < steal_score {
                    steal_score = lvl;
                    steal_idx = i;
                    found_release = true;
                }
            }
        }
        if !found_release {
            let mut oldest = u64::MAX;
            let mut found = false;
            for (i, v) in self.voices.iter().enumerate() {
                if v.choke_remaining > 0 {
                    continue;
                }
                if v.age_stamp < oldest {
                    oldest = v.age_stamp;
                    steal_idx = i;
                    found = true;
                }
            }
            if !found {
                let mut oldest = u64::MAX;
                for (i, v) in self.voices.iter().enumerate() {
                    if v.age_stamp < oldest {
                        oldest = v.age_stamp;
                        steal_idx = i;
                    }
                }
            }
        }
        // Deferred steal — choke-fade the OLD note to silence over ~4 ms (it
        // keeps sounding at its old pitch during the fade) and park the new one.
        // The render loop starts the parked note from silence when the fade
        // ends → the join is 0→0, click-free.
        let fade_samples = ((sr * 0.004) as u32).max(1);
        let v = &mut self.voices[steal_idx];
        v.choke_level = v.env.level();
        v.choke_total = fade_samples;
        v.choke_remaining = fade_samples;
        v.pending_key = key;
        v.pending_note_id = note_id;
        v.pending_velocity = velocity;
        v.age_stamp = stamp;
    }

    fn release_voice(&mut self, key_match: Match<u16>, note_id_match: Match<u32>) {
        for v in self.voices.iter_mut() {
            // A note parked behind a choke-fade has not reached `key` yet, so
            // it needs matching separately. Without this the NoteOff is eaten
            // by the note being faded out and the parked note drones forever.
            if v.pending_key != NOTE_FREE
                && matches_key(key_match, v.pending_key)
                && matches_note_id(note_id_match, v.pending_note_id)
            {
                v.pending_released = true;
            }
            if v.key == NOTE_FREE { continue; }
            if matches_key(key_match, v.key) && matches_note_id(note_id_match, v.note_id) {
                v.env.gate_off();
            }
        }
    }

    fn choke_voice(&mut self, key_match: Match<u16>, note_id_match: Match<u32>) {
        let fade_samples = (self.sample_rate * 0.005) as u32;
        for v in self.voices.iter_mut() {
            if v.key == NOTE_FREE && v.choke_remaining == 0 { continue; }
            if matches_key(key_match, v.key) && matches_note_id(note_id_match, v.note_id) {
                // Choking the old note must not hand its slot to a parked note
                // the player never got to release.
                v.pending_key = NOTE_FREE;
                v.pending_released = false;
                v.choke_level = v.env.level();
                v.choke_total = fade_samples.max(1);
                v.choke_remaining = v.choke_total;
            }
        }
    }

    fn handle_midi_event(&mut self, data: [u8; 3]) {
        let status = data[0] & 0xf0;
        let key = data[1];
        let raw_velocity = data[2];
        match status {
            0x90 => {
                if raw_velocity == 0 {
                    self.release_voice(Match::Specific(key as u16), Match::All);
                } else {
                    self.allocate_voice(key, raw_velocity as f32 / 127.0, -1);
                }
            }
            0x80 => self.release_voice(Match::Specific(key as u16), Match::All),
            // Pitch bend — 14-bit value (LSB | MSB << 7), 8192 = center.
            // Normalise to ±1 then scale by the user's Bend Range param
            // (semitones). Live value sits in shared.pitch_bend_st so the
            // audio thread sees it without an extra Mutex round-trip.
            0xe0 => {
                let raw = (key as i32) | ((raw_velocity as i32) << 7);
                let centered = raw - 8192;
                let normalised = (centered as f32) / 8191.0;
                let range = self.shared.params[P_BEND_RANGE].load(Ordering::Relaxed);
                self.shared
                    .pitch_bend_st
                    .store(normalised * range, Ordering::Relaxed);
            }
            0xb0 if key == 123 => self.release_voice(Match::All, Match::All),
            0xb0 if key == 120 => self.choke_voice(Match::All, Match::All),
            // Expressive MIDI CC mapping. NOTE: these intentionally write
            // directly into the param atomics WITHOUT raising the dirty
            // flag — otherwise the plugin would echo every CC back as a
            // ParamValueEvent, which REAPER would then re-record into the
            // FX automation lane, causing a feedback loop. CC moves stay
            // in the MIDI clip; GUI mouse moves go to FX envelopes.
            //   CC 1  ModWheel    → Mouth Depth
            //   CC 2  Breath      → Mouth Stereo
            //   CC 11 Expression  → F1   (open / close)
            //   CC 71 Resonance   → F3
            //   CC 74 Brightness  → F2   (front / back)
            0xb0 => {
                let v = raw_velocity as f32 / 127.0;
                let map_to = |idx: usize, frac: f32| {
                    // A learned index comes from saved state: never index blind.
                    let (Some(def), Some(slot)) = (PARAMS.get(idx), self.shared.params.get(idx))
                    else {
                        return;
                    };
                    let val = def.min as f32 + frac * (def.max - def.min) as f32;
                    slot.store(val, Ordering::Relaxed);
                };
                // CC7 (Channel Volume) → output VCA, independent of any
                // learned/legacy CC route. Neutral (1.0) until it arrives.
                if key == 7 {
                    self.shared.cc_volume.store(v, Ordering::Relaxed);
                }
                // User Learn mappings win over the hardcoded defaults
                // (and a pending Learn consumes the CC without applying).
                if let Some(idx) = learn_cc_rt(&self.shared.midi_learn, key) {
                    map_to(idx, v);
                } else {
                    match key {
                        1 => map_to(P_MOUTH_DEPTH, v),
                        2 => map_to(P_MOUTH_STEREO, v),
                        11 => map_to(P_F1, v),
                        74 => map_to(P_F2, v),
                        71 => map_to(P_F3, v),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_note_event(&mut self, ev: &CoreEventSpace<'_>) {
        match ev {
            CoreEventSpace::NoteOn(n) => {
                let key = match n.key() {
                    Match::Specific(k) => k as u8,
                    Match::All => return,
                };
                let note_id = match n.note_id() {
                    Match::Specific(id) => id as i32,
                    Match::All => -1,
                };
                self.allocate_voice(key, n.velocity().clamp(0.0, 1.0) as f32, note_id);
            }
            CoreEventSpace::NoteOff(n) => self.release_voice(n.key(), n.note_id()),
            CoreEventSpace::NoteChoke(n) => self.choke_voice(n.key(), n.note_id()),
            CoreEventSpace::Midi(m) => self.handle_midi_event(m.data()),
            CoreEventSpace::Transport(t) => store_host_bpm(&self.shared.host_bpm, t),
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_subblock(
        &mut self,
        out_l: &mut [f32],
        out_r: &mut [f32],
        f1_target: f32, f2_target: f32, f3_target: f32,
        vox_target: f32, bright_target: f32, output_target: f32,
        attack_s: f32, decay_s: f32, sustain: f32, release_s: f32,
        vel_shift: f32,
        ft: FormantTargets,
    ) {
        let sr = self.sample_rate;
        // Same 5 ms one-pole as SmoothedParam, coefficient hoisted out of the
        // sample loop (nine more `exp` per sample would be pure waste).
        let slew = (-1.0 / (0.005 * sr)).exp();
        // Snapshot current harmonic table and scale by Bright.
        let mut harmonics = [0.0_f32; N_HARMONICS];
        for i in 0..N_HARMONICS {
            harmonics[i] = self.shared.harmonics[i].load(Ordering::Relaxed);
        }

        // Mouth trajectory state — read once per sub-block. Phase lives on
        // Shared so the GUI can animate the cursor at the same rate.
        let mouth_shape = trajectory::MouthShape::from_index(
            self.shared.params[P_MOUTH_SHAPE].load(Ordering::Relaxed) as u32,
        );
        let mouth_rate = {
            let sync = self.shared.params[P_MOUTH_SYNC]
                .load(Ordering::Relaxed)
                >= 0.5;
            if sync {
                let div = self.shared.params[P_MOUTH_DIV]
                    .load(Ordering::Relaxed) as u32;
                let bpm = self.shared.host_bpm.load(Ordering::Relaxed);
                superduper_synth_core::dsp_blocks::sync_division_hz(div, bpm)
            } else {
                self.shared.params[P_MOUTH_RATE].load(Ordering::Relaxed)
            }
        };
        let mouth_depth = self.shared.params[P_MOUTH_DEPTH].load(Ordering::Relaxed).clamp(0.0, 1.0);
        let mouth_stereo = self.shared.params[P_MOUTH_STEREO]
            .load(Ordering::Relaxed)
            .clamp(0.0, 1.0);
        // Formant excursion in Hz at depth=1. Tuned so a circle on the
        // pad covers roughly a half-octave around the centre — audible
        // without leaping clean across the vowel space on every cycle.
        let mouth_excursion_f1 = 220.0_f32;
        let mouth_excursion_f2 = 600.0_f32;

        let mut mouth_phase = self.shared.mouth_phase.load(Ordering::Relaxed);
        let cc_vol_target = self.shared.cc_volume.load(Ordering::Relaxed);

        for i in 0..out_l.len() {
            mouth_phase += mouth_rate / sr;
            if mouth_phase >= 1.0 {
                mouth_phase -= 1.0;
            }
            let (tx, ty) = mouth_shape.point(mouth_phase);
            let dx = tx * mouth_depth * mouth_excursion_f2;
            let dy = ty * mouth_depth * mouth_excursion_f1;

            let f1_c = self.smooth_f1.step(f1_target, sr);
            let f2_c = self.smooth_f2.step(f2_target, sr);
            let f3 = self.smooth_f3.step(f3_target, sr);
            let f1 = (f1_c + dy).clamp(80.0, 1500.0);
            let f2 = (f2_c + dx).clamp(200.0, 3500.0);
            let formant_bands = self.step_formants(&ft, [f1, f2, f3], slew);
            let vox = self.smooth_vox.step(vox_target, sr).clamp(0.0, 1.0);
            let bright = self.smooth_bright.step(bright_target, sr).max(0.0);
            let output_db = self.smooth_output.step(output_target, sr);

            // Apply brightness: bright > 1 emphasises higher harmonics
            // (multiplies harmonic n by `bright^((n-1)/4)`), <1 mutes.
            let mut h_scaled = [0.0_f32; N_HARMONICS];
            for (n, slot) in h_scaled.iter_mut().enumerate() {
                let exp = (n as f32) / 4.0;
                *slot = harmonics[n] * bright.powf(exp);
            }

            let adsr = AdsrParams::adsr(sr, attack_s, decay_s, sustain, release_s);
            let mut mix_l = 0.0_f32;
            let mut mix_r = 0.0_f32;
            for v in self.voices.iter_mut() {
                if v.key == NOTE_FREE && v.env.is_idle() && v.choke_remaining == 0 {
                    continue;
                }
                let tongue_st = self.shared.params[P_TONGUE_ST].load(Ordering::Relaxed);
                let bend_st = self.shared.pitch_bend_st.load(Ordering::Relaxed);
                let root = midi_note_to_hz(v.key as f32 + tongue_st + bend_st)
                    .clamp(1.0, 0.45 * sr);
                let h_voice = band_limit_harmonics(&h_scaled, root, sr);
                let params = KubyzParams {
                    sr,
                    root_hz: root,
                    harmonics: &h_voice,
                    formants: formant_bands,
                    formant_mix: vox,
                    velocity_formant_shift: vel_shift,
                };
                if v.choke_remaining > 0 {
                    let fade = (v.choke_remaining as f32) / (v.choke_total as f32);
                    let (l, r) = v.process(params);
                    let amp = fade * v.choke_level * v.velocity;
                    mix_l += l * amp;
                    mix_r += r * amp;
                    v.choke_remaining -= 1;
                    if v.choke_remaining == 0 {
                        if v.pending_key != NOTE_FREE {
                            // Deferred steal fade done — start the parked note
                            // from silence (env attacks from 0 + note fade).
                            v.key = v.pending_key;
                            v.note_id = v.pending_note_id;
                            v.velocity = v.pending_velocity;
                            v.pending_key = NOTE_FREE;
                            v.env = AdsrEnvelope::default();
                            v.env.gate_on();
                            v.on_note_on(sr);
                            // Released while parked: start it and let it go
                            // straight into release, so a short note stays short.
                            if v.pending_released {
                                v.env.gate_off();
                                v.pending_released = false;
                            }
                        } else {
                            v.env = AdsrEnvelope::default();
                            v.key = NOTE_FREE;
                        }
                    }
                    continue;
                }
                let env = v.env.process(adsr);
                if env <= 1e-5 && v.env.is_idle() {
                    v.key = NOTE_FREE;
                    continue;
                }
                let (l, r) = v.process(params);
                let amp = env * v.velocity;
                mix_l += l * amp;
                mix_r += r * amp;
            }
            let voice_scale = 0.5_f32;
            let out_lin = 10f32.powf(output_db / 20.0);
            let raw_l = mix_l * voice_scale * out_lin;
            let raw_r = mix_r * voice_scale * out_lin;

            // Trajectory-driven panner. Crossfade between the formant's
            // native stereo (stereo=0, voices keep their L/R formant
            // colour) and a mono-summed signal panned by the cursor's
            // X position (stereo=1, the sound rides the trajectory
            // around the stereo field). At full depth/stereo, a Circle
            // trajectory produces a continuous L↔R rotation; a Line
            // gives ping-pong; Sine = horizontal wash.
            let pan = (tx * mouth_depth).clamp(-1.0, 1.0);
            let angle = (pan + 1.0) * core::f32::consts::PI * 0.25;
            let pan_l = angle.cos();
            let pan_r = angle.sin();
            let mono = (raw_l + raw_r) * 0.5;
            // sqrt(2) makes the pan-only path land at the same loudness
            // as the dry stereo path when pan = 0 (equal-power compensation).
            let panned_l = mono * pan_l * core::f32::consts::SQRT_2;
            let panned_r = mono * pan_r * core::f32::consts::SQRT_2;
            let final_l = raw_l * (1.0 - mouth_stereo) + panned_l * mouth_stereo;
            let final_r = raw_r * (1.0 - mouth_stereo) + panned_r * mouth_stereo;
            let cc_vol = self.smooth_cc_vol.step(cc_vol_target, sr);
            out_l[i] = final_l * cc_vol;
            out_r[i] = final_r * cc_vol;
            // Feed the live oscilloscope with the mono mix-down so the GUI
            // can show what the listener hears (post CC7 VCA).
            self.shared.scope.push((out_l[i] + out_r[i]) * 0.5);
        }
        // Write the advanced phase back so the GUI can read where the
        // cursor should sit right now.
        self.shared.mouth_phase.store(mouth_phase, Ordering::Relaxed);
    }

    /// Advance the formant slews one sample and assemble the bank's input.
    /// The rendered band count is the live count, extended while a removed
    /// band's gain is still fading out.
    #[inline]
    fn step_formants(&mut self, ft: &FormantTargets, f123: [f32; 3], slew: f32) -> FormantBands {
        let mut render = ft.count;
        for i in 0..formants::MAX_FORMANTS {
            let target = if i < ft.count { ft.gain[i] } else { 0.0 };
            let g = &mut self.formant_gain_s[i];
            *g = target + (*g - target) * slew;
            if i >= ft.count && g.abs() > 1e-4 {
                render = i + 1;
            }
        }
        for (s, t) in self.formant_hi_s.iter_mut().zip(ft.hi_f) {
            *s = t + (*s - t) * slew;
        }
        let mut f = [0.0_f32; formants::MAX_FORMANTS];
        f[..3].copy_from_slice(&f123);
        f[3..].copy_from_slice(&self.formant_hi_s);
        FormantBands { f, bw: ft.bw, gain: self.formant_gain_s, count: render }
    }

    fn count_active(&self) -> u32 {
        self.voices
            .iter()
            .filter(|v| !v.env.is_idle() || v.key != NOTE_FREE || v.choke_remaining > 0)
            .count() as u32
    }
}

impl<'a> clack_plugin::plugin::PluginAudioProcessor<'a, PluginShared, PluginMainThread<'a>>
    for PluginAudioProcessor<'a>
{
    fn activate(
        host: HostAudioProcessorHandle<'a>,
        _main_thread: &mut PluginMainThread<'a>,
        shared: &'a PluginShared,
        audio_config: PluginAudioConfiguration,
    ) -> Result<Self, PluginError> {
        shared.scope.set_sample_rate(audio_config.sample_rate as f32);
        let sr = audio_config.sample_rate as f32;
        slog!("activate sr={}", sr);
        let load = |i: usize| shared.params[i].load(Ordering::Relaxed);
        Ok(Self {
            shared,
            host,
            voices: std::array::from_fn(|_| KubyzVoice::default()),
            next_age: 0,
            smooth_f1: SmoothedParam::new(load(P_F1)),
            smooth_f2: SmoothedParam::new(load(P_F2)),
            smooth_f3: SmoothedParam::new(load(P_F3)),
            smooth_vox: SmoothedParam::new(load(P_VOX_MIX)),
            smooth_bright: SmoothedParam::new(load(P_BRIGHT)),
            smooth_output: SmoothedParam::new(load(P_OUTPUT)),
            smooth_cc_vol: SmoothedParam::new(1.0),
            formant_gain_s: std::array::from_fn(|i| {
                if i < formants::count(shared) {
                    shared.formant_gain[i].load(Ordering::Relaxed)
                } else {
                    0.0
                }
            }),
            formant_hi_s: std::array::from_fn(|j| shared.formant_hi_f[j].load(Ordering::Relaxed)),
            sample_rate: sr,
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
        // Hosts deliver tempo here, almost never as a Transport event.
        if let Some(t) = process.transport {
            store_host_bpm(&self.shared.host_bpm, t);
        }
        // Flush denormals to zero — long decays / feedback loops
        // otherwise generate ≈10⁻³⁸ floats that murder CPU and cause
        // periodic ticks at the buffer rate. RAII restores host CSR.
        let _denormals = superduper_dsp_sdk::denormals::Guard::new();
        // Flush any GUI-driven param changes into the host's output queue
        // FIRST so REAPER sees them at the start of this block and records
        // them into the automation lane.
        for (i, flag) in self.shared.dirty_params.iter().enumerate() {
            if flag.swap(false, Ordering::AcqRel) {
                let value = self.shared.params[i].load(Ordering::Relaxed) as f64;
                let ev = ParamValueEvent::new(
                    0,
                    ClapId::new(i as u32),
                    Pckn::new(0u16, 0u16, 0u16, 0u32),
                    value,
                    Cookie::empty(),
                );
                let _ = events.output.try_push(&ev);
            }
        }
        superduper_dsp_sdk::clap_helpers::emit_gesture_events(
            &self.shared.gesture_begin, &self.shared.gesture_end, events.output);
        let bypassed = self.shared.bypass.load(Ordering::Relaxed);

        for mut port_pair in &mut audio {
            let Some(channel_pairs) = port_pair.channels()?.into_f32() else {
                continue;
            };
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
            if bypassed {
                out_l[..frames].fill(0.0);
                out_r[..frames].fill(0.0);
                continue;
            }

            for batch in events.input.batch() {
                for ev in batch.events() {
                    if let Some(core) = ev.as_core_event() {
                        match core {
                            CoreEventSpace::ParamValue(pv) => {
                                if let Some(id) = pv.param_id() {
                                    let idx = id.get() as usize;
                                    if let Some(atom) = self.shared.params.get(idx) {
                                        atom.store(pv.value() as f32, Ordering::Relaxed);
                                    }
                                }
                            }
                            _ => self.handle_note_event(&core),
                        }
                    }
                }
                let start = batch.first_sample().min(frames);
                let end = batch.next_batch_first_sample().unwrap_or(frames).min(frames);
                if end <= start { continue; }

                let f1 = self.shared.params[P_F1].load(Ordering::Relaxed);
                let f2 = self.shared.params[P_F2].load(Ordering::Relaxed);
                let f3 = self.shared.params[P_F3].load(Ordering::Relaxed);
                let vox = self.shared.params[P_VOX_MIX].load(Ordering::Relaxed);
                let bright = self.shared.params[P_BRIGHT].load(Ordering::Relaxed);
                let output = self.shared.params[P_OUTPUT].load(Ordering::Relaxed);
                let attack = self.shared.params[P_ATTACK].load(Ordering::Relaxed);
                let decay = self.shared.params[P_DECAY].load(Ordering::Relaxed);
                let sustain = self.shared.params[P_SUSTAIN].load(Ordering::Relaxed);
                let release = self.shared.params[P_RELEASE].load(Ordering::Relaxed);
                let vel_shift = self.shared.params[P_VEL_SHIFT].load(Ordering::Relaxed);
                let ft = FormantTargets {
                    hi_f: std::array::from_fn(|j| self.shared.formant_hi_f[j].load(Ordering::Relaxed)),
                    bw: std::array::from_fn(|i| self.shared.formant_bw[i].load(Ordering::Relaxed)),
                    gain: std::array::from_fn(|i| self.shared.formant_gain[i].load(Ordering::Relaxed)),
                    count: formants::count(self.shared),
                };

                self.render_subblock(
                    &mut out_l[start..end],
                    &mut out_r[start..end],
                    f1, f2, f3, vox, bright, output,
                    attack, decay, sustain, release,
                    vel_shift,
                    ft,
                );
            }
            // Anything past the first two channels gets silence. The
            // iterator already sits past them, so no length check is needed.
            for extra in writers {
                extra.fill(0.0);
            }
        }
        self.shared.active_voices.store(self.count_active(), Ordering::Relaxed);
        Ok(ProcessStatus::Continue)
    }
}

// ---------------------------------------------------------------------------
// CLAP extensions
// ---------------------------------------------------------------------------

impl PluginAudioPortsImpl for PluginMainThread<'_> {
    fn count(&mut self, is_input: bool) -> u32 { if is_input { 0 } else { 1 } }
    fn get(&mut self, index: u32, is_input: bool, writer: &mut AudioPortInfoWriter) {
        if is_input || index != 0 { return; }
        writer.set(&AudioPortInfo {
            id: ClapId::new(0),
            name: b"Output",
            channel_count: 2,
            flags: AudioPortFlags::IS_MAIN,
            port_type: Some(AudioPortType::STEREO),
            in_place_pair: None,
        });
    }
}

impl PluginNotePortsImpl for PluginMainThread<'_> {
    fn count(&mut self, is_input: bool) -> u32 { if is_input { 1 } else { 0 } }
    fn get(&mut self, index: u32, is_input: bool, writer: &mut NotePortInfoWriter) {
        if !is_input || index != 0 { return; }
        writer.set(&NotePortInfo {
            id: ClapId::new(0),
            name: b"Notes",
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
        // Preset selector: show the preset name ("Bashkir Kubyz", …) instead
        // of the raw index so the DAW's param readout is readable.
        if pid == P_PRESET {
            if let Some(r) = superduper_dsp_sdk::clap_helpers::preset_value_to_text(
                |i| presets().get(i).map(|p| p.name),
                v,
                w,
            ) {
                return r;
            }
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
        // Let "Bashkir Kubyz" / "Khomus Sample" etc. resolve to the index too.
        if id.get() as usize == P_PRESET {
            if let Some(v) = superduper_dsp_sdk::clap_helpers::preset_text_to_value(
                PRESET_COUNT,
                |i| presets().get(i).map(|p| p.name),
                t,
            ) {
                return Some(v);
            }
        }
        superduper_dsp_sdk::clap_helpers::ParamDef::text_to_value_by_display(PARAMS, id, t, |v, s| self.display_text(id, v, s))
    }
    fn flush(&mut self, ev: &InputEvents, _out: &mut OutputEvents) {
        superduper_dsp_sdk::clap_helpers::apply_param_events(&self.shared.params, ev);
    }
}

impl PluginAudioProcessorParams for PluginAudioProcessor<'_> {
    fn flush(&mut self, ev: &InputEvents, _out: &mut OutputEvents) {
        superduper_dsp_sdk::clap_helpers::apply_param_events(&self.shared.params, ev);
    }
}

// ---------------------------------------------------------------------------
// CLAP state — without this REAPER drops everything that isn't a CLAP param
// (harmonics, formant_bw/gain). JSON keeps the format debuggable + open to
// future field additions.
// ---------------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize)]
struct KubyzState {
    /// Schema version — bump when format breaks; old saves are then
    /// ignored cleanly rather than silently corrupting state.
    version: u32,
    params: Vec<f32>,
    harmonics: Vec<f32>,
    formant_bw: [f32; 3],
    formant_gain: [f32; 3],
    bypass: bool,
    /// MIDI Learn map as (cc, param_idx) pairs. Default = empty (no
    /// user-learned bindings). Optional in JSON for backward compat
    /// with v1 saves.
    #[serde(default)]
    midi_learn: Vec<(u8, usize)>,
    /// Selected factory-preset index — restored to the dropdown on
    /// project reopen. Optional in JSON for backward compat with v1/v2.
    #[serde(default)]
    active_preset: u32,
    /// Live formant bands (1..=6). Absent in pre-editor saves → 3.
    #[serde(default = "formants::default_count")]
    formant_count: u32,
    /// Bands 4–6 (centre/bw/gain). Absent in pre-editor saves → slots keep
    /// their defaults. `formant_bw` / `formant_gain` above stay 3 long so a
    /// project saved here still opens in an older build (it ignores these).
    #[serde(default)]
    formant_free: Vec<formants::Band>,
}

const STATE_VERSION: u32 = 2;

impl PluginStateImpl for PluginMainThread<'_> {
    fn save(&mut self, output: &mut OutputStream) -> Result<(), PluginError> {
        let params: Vec<f32> = self.shared.params.iter()
            .map(|a| a.load(Ordering::Relaxed)).collect();
        let harmonics: Vec<f32> = self.shared.harmonics.iter()
            .map(|a| a.load(Ordering::Relaxed)).collect();
        let state = KubyzState {
            version: STATE_VERSION,
            params,
            harmonics,
            formant_bw: std::array::from_fn(|i| self.shared.formant_bw[i].load(Ordering::Relaxed)),
            formant_gain: std::array::from_fn(|i| self.shared.formant_gain[i].load(Ordering::Relaxed)),
            bypass: self.shared.bypass.load(Ordering::Relaxed),
            midi_learn: self.shared.midi_learn.snapshot(),
            active_preset: self.shared.active_preset.load(Ordering::Relaxed),
            formant_count: formants::count(&self.shared.inner) as u32,
            formant_free: formants::snapshot_free(&self.shared.inner),
        };
        serde_json::to_writer(output, &state).map_err(|_| PluginError::Message("state JSON error"))
    }

    fn load(&mut self, input: &mut InputStream) -> Result<(), PluginError> {
        let state: KubyzState = serde_json::from_reader(input)
            .map_err(|_| PluginError::Message("state JSON error"))?;
        // Accept v1 (no midi_learn) AND the current v2 — the field has
        // serde(default) so v1 JSONs deserialise with an empty map.
        if state.version != STATE_VERSION && state.version != 1 {
            return Err(PluginError::Message("state version mismatch"));
        }
        for (i, v) in state.params.iter().enumerate() {
            if let Some(slot) = self.shared.params.get(i) {
                slot.store(*v, Ordering::Relaxed);
            }
        }
        for (i, v) in state.harmonics.iter().enumerate() {
            if let Some(slot) = self.shared.harmonics.get(i) {
                slot.store(*v, Ordering::Relaxed);
            }
        }
        for i in 0..3 {
            self.shared.formant_bw[i].store(state.formant_bw[i], Ordering::Relaxed);
            self.shared.formant_gain[i].store(state.formant_gain[i], Ordering::Relaxed);
        }
        self.shared.bypass.store(state.bypass, Ordering::Relaxed);
        // Drop pairs that point past the param table (corrupt state or a
        // newer build): the audio thread would otherwise index with them.
        let learn: Vec<(u8, usize)> = state
            .midi_learn
            .iter()
            .copied()
            .filter(|&(cc, idx)| cc < 128 && idx < PARAMS.len())
            .collect();
        self.shared.midi_learn.replace(&learn);
        self.shared.active_preset.store(state.active_preset, Ordering::Relaxed);
        formants::restore_free(&self.shared.inner, state.formant_count, &state.formant_free);
        self.track_watch.rescan_param_values();
        Ok(())
    }
}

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
            else if cfg!(target_os = "windows") { GuiApiType::WIN32 } else { GuiApiType::X11 };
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
        self.gui_resize.0.store(w, Ordering::Relaxed);
        self.gui_resize.1.store(h, Ordering::Relaxed);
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

pub struct SuperDuperKubyz;

impl Plugin for SuperDuperKubyz {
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

impl DefaultPluginFactory for SuperDuperKubyz {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new(
            "co.superduperai.kubyz",
            plugin_display_name!("SuperDuper Kubyz"),
        )
        .with_vendor("SuperDuperAI")
        .with_version(version_string!("0.1"))
        .with_description("Bashkir/Yakut jaw-harp synth — additive 16-harmonic + 1–6 band formant")
        .with_features([INSTRUMENT, STEREO, SYNTHESIZER])
    }
    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: Kubyz — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        // Try the auto-saved "last edited" snapshot — overridden by
        // PluginStateImpl::load if the host provides project state.
        // `SUPERDUPER_KUBYZ_FACTORY=1` skips the last user preset so tests and
        // the CLAP validator see the factory Bashkir state (same switch as Wave).
        let factory_only = std::env::var_os("SUPERDUPER_KUBYZ_FACTORY").is_some();
        if let Some(preset) = (!factory_only).then(|| user_extra::repo().load_last(PARAMS.len())).flatten() {
            for (i, v) in preset.params.iter().enumerate() {
                if let Some(slot) = shared.params.get(i) {
                    slot.store(*v, Ordering::Relaxed);
                }
            }
            for (i, h) in preset.extra.harmonics.iter().enumerate() {
                if let Some(slot) = shared.harmonics.get(i) {
                    slot.store(*h, Ordering::Relaxed);
                }
            }
            for i in 0..3 {
                shared.formant_bw[i].store(preset.extra.formant_bw[i], Ordering::Relaxed);
                shared.formant_gain[i].store(preset.extra.formant_gain[i], Ordering::Relaxed);
            }
            formants::restore_free(&shared.inner, preset.extra.formant_count, &preset.extra.formant_free);
        }
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Kubyz", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), Some(mail::handle));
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

clack_export_entry!(SinglePluginEntry<SuperDuperKubyz>);

#[allow(dead_code)]
fn _meta() -> (&'static str, &'static str) {
    (build_num!(), build_date!())
}

/// `clap.preset-load/2`: a host recalls a factory preset by index or name
/// (sdsp-chain's `preset = …`). The Preset param itself is only a label.
impl superduper_dsp_sdk::preset_load::PluginPresetLoadImpl for PluginMainThread<'_> {
    fn from_location(&mut self, kind: u32, _location: Option<&CStr>, key: Option<&CStr>) -> bool {
        let names = presets().iter().map(|p| p.name).collect::<Vec<_>>();
        superduper_dsp_sdk::preset_load::load_named(kind, key, &names, |i| apply_preset_idx(&self.shared.inner, i))
    }
}

impl clack_extensions::track_info::PluginTrackInfoImpl for PluginMainThread<'_> {
    fn changed(&self) {
        self.track_watch.refresh();
    }
}

#[cfg(test)]
mod state_tests {
    use super::*;

    /// A project saved before the formant editor: no count, no free bands.
    #[test]
    fn pre_editor_state_loads_as_three_bands() {
        let json = r#"{"version":2,"params":[705.0,1301.0,2165.0],"harmonics":[1.0],
            "formant_bw":[200.0,300.0,400.0],"formant_gain":[1.0,0.9,0.75],"bypass":false}"#;
        let st: KubyzState = serde_json::from_str(json).expect("old state parses");
        assert_eq!(st.formant_count, 3);
        assert!(st.formant_free.is_empty());
        let shared = PluginShared::new();
        shared.formant_count.store(5, Ordering::Relaxed);
        formants::restore_free(&shared.inner, st.formant_count, &st.formant_free);
        assert_eq!(formants::count(&shared.inner), 3);
    }

    /// New state survives save → load, and still parses as the old shape
    /// (the 3-long arrays are untouched, extra fields are just ignored there).
    #[test]
    fn six_band_state_round_trips() {
        let shared = PluginShared::new();
        let mut set = formants::load(&shared.inner);
        set.insert_sorted(formants::Band { f: 2900.0, bw: 350.0, gain: 0.6 }).unwrap();
        set.insert_sorted(formants::Band { f: 4100.0, bw: 500.0, gain: 0.4 }).unwrap();
        formants::store(&shared.inner, &set);
        let st = KubyzState {
            version: STATE_VERSION,
            params: shared.params.iter().map(|a| a.load(Ordering::Relaxed)).collect(),
            harmonics: vec![],
            formant_bw: std::array::from_fn(|i| shared.formant_bw[i].load(Ordering::Relaxed)),
            formant_gain: std::array::from_fn(|i| shared.formant_gain[i].load(Ordering::Relaxed)),
            bypass: false,
            midi_learn: vec![],
            active_preset: 1,
            formant_count: formants::count(&shared.inner) as u32,
            formant_free: formants::snapshot_free(&shared.inner),
        };
        let json = serde_json::to_string(&st).unwrap();
        let back: KubyzState = serde_json::from_str(&json).unwrap();
        let fresh = PluginShared::new();
        for (i, v) in back.params.iter().enumerate() {
            fresh.params[i].store(*v, Ordering::Relaxed);
        }
        for i in 0..3 {
            fresh.formant_bw[i].store(back.formant_bw[i], Ordering::Relaxed);
            fresh.formant_gain[i].store(back.formant_gain[i], Ordering::Relaxed);
        }
        formants::restore_free(&fresh.inner, back.formant_count, &back.formant_free);
        assert_eq!(formants::load(&fresh.inner), set);
    }
}

/// Fade every harmonic out as it approaches Nyquist so a high note (key,
/// Tongue ST, bend) never folds back as inharmonic alias. Linear taper from
/// 0.40·sr to 0.50·sr so a pitch bend does not step a partial's level; above
/// that the slot is 0, which the voice skips (its phase stops advancing, so
/// it cannot run away when the per-sample increment exceeds 1).
pub fn band_limit_harmonics(
    h: &[f32; N_HARMONICS],
    root_hz: f32,
    sr: f32,
) -> [f32; N_HARMONICS] {
    let lo = 0.40 * sr;
    let hi = 0.50 * sr;
    let mut out = [0.0_f32; N_HARMONICS];
    for (n, slot) in out.iter_mut().enumerate() {
        let f = root_hz * (n + 1) as f32;
        let g = ((hi - f) / (hi - lo)).clamp(0.0, 1.0);
        *slot = h[n] * g;
    }
    out
}

#[cfg(test)]
mod band_limit_tests {
    use super::*;

    #[test]
    fn band_limit_zeroes_partials_above_nyquist() {
        let h = [1.0_f32; N_HARMONICS];
        let out = band_limit_harmonics(&h, 4186.0, 48_000.0);
        assert_eq!(out[0], 1.0);
        for (n, a) in out.iter().enumerate() {
            if 4186.0 * (n + 1) as f32 >= 24_000.0 {
                assert_eq!(*a, 0.0, "harmonic {} not muted", n + 1);
            }
        }
    }
}

/// Take the host tempo only when the host says it has one: a transport
/// without HAS_TEMPO carries tempo 0, which `sync_division_hz` floors to
/// 20 BPM and the synced mouth LFO crawls.
fn store_host_bpm(bpm: &AtomicF32, t: &clack_common::events::event_types::TransportEvent) {
    if let Some(v) = host_tempo(t.flags, t.tempo) {
        bpm.store(v, Ordering::Relaxed);
    }
}

fn host_tempo(
    flags: clack_common::events::event_types::TransportFlags,
    tempo: f64,
) -> Option<f32> {
    use clack_common::events::event_types::TransportFlags;
    (flags.contains(TransportFlags::HAS_TEMPO) && tempo.is_finite() && tempo > 0.0)
        .then_some(tempo as f32)
}

#[cfg(test)]
mod tempo_tests {
    use super::*;
    use clack_common::events::event_types::TransportFlags;

    #[test]
    fn tempo_needs_has_tempo_flag() {
        assert_eq!(host_tempo(TransportFlags::empty(), 0.0), None);
        assert_eq!(host_tempo(TransportFlags::empty(), 87.0), None);
        assert_eq!(host_tempo(TransportFlags::HAS_TEMPO, 0.0), None);
        assert_eq!(host_tempo(TransportFlags::HAS_TEMPO, 87.0), Some(87.0));
    }
}

/// Audio-thread version of `MidiLearnState::handle_cc`: never blocks. The
/// GUI locks the same map every frame, so a mod-wheel stream would contend
/// with it; on contention this CC falls back to the default route (the next
/// one, ~ms later, lands), and a pending Learn stays armed for the next CC.
fn learn_cc_rt(learn: &superduper_synth_core::gui::MidiLearnState, cc: u8) -> Option<usize> {
    let pending = learn.pending.load(Ordering::Relaxed);
    let Some(mut map) = learn.mappings.try_lock() else {
        return None;
    };
    if pending >= 0 {
        if (pending as usize) < PARAMS.len() {
            map.insert(cc, pending as usize);
        }
        learn.pending.store(-1, Ordering::Relaxed);
        return None;
    }
    map.get(&cc).copied().filter(|&i| i < PARAMS.len())
}

#[cfg(test)]
mod learn_tests {
    use super::*;

    #[test]
    fn learned_index_past_table_is_ignored() {
        let m = superduper_synth_core::gui::MidiLearnState::new();
        m.replace(&[(20, 99), (21, P_F1)]);
        assert_eq!(learn_cc_rt(&m, 20), None);
        assert_eq!(learn_cc_rt(&m, 21), Some(P_F1));
    }

    #[test]
    fn learn_does_not_block_when_gui_holds_the_map() {
        let m = superduper_synth_core::gui::MidiLearnState::new();
        m.replace(&[(1, P_F2)]);
        let _gui = m.mappings.lock();
        assert_eq!(learn_cc_rt(&m, 1), None); // returns instead of deadlocking
    }
}
