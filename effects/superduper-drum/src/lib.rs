//! SuperDuper Drum — analog-synthesis drum machine.
//!
//! Six voices (Kick, Snare, Hat Closed, Hat Open, Clap, Cowbell) all
//! synthesised — no samples, no fixtures. Each voice has its own
//! tiny synthesis recipe in `synth_core::drum_voices` (shared with iOS);
//! this file is the CLAP glue: param table, MIDI routing, voice trigger
//! logic, audio mixdown.
//!
//! ## Ecosystem integration: note passthrough
//!
//! Standard MIDI drum mapping (General MIDI Percussion) triggers the
//! drum voices when notes 35-57 land on the input port. Anything
//! OUTSIDE that range — typical bass notes around C2 = MIDI 36... wait,
//! that's a kick — outside-drum-map notes get forwarded to the CLAP
//! note output port. The user routes that output into Wave or Kubyz
//! on another track and gets bass synth fired by the same MIDI clip
//! that drives the drums.
//!
//! Recommended pattern in REAPER: drum MIDI item on this plugin,
//! route plugin's note output to a second track holding Wave with
//! its own bass MIDI on a higher octave. The drum kicks + the wave
//! bassline lock together because they share the same clip.

#![allow(clippy::missing_safety_doc)]

pub mod gui;
pub mod pads;
pub mod presets;
pub mod mail;
// Drum voice DSP lives in synth-core (so iOS/live2play reuses it). Re-export
// under the old `voices` path so every reference keeps working.
pub use superduper_synth_core::drum_voices as voices;

use atomic_float::AtomicF32;
use clack_common::events::{Match, Pckn};
use clack_common::events::event_types::{NoteOffEvent, NoteOnEvent};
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

use clack_plugin::plugin::features::*;
use clack_plugin::prelude::*;
use clack_plugin::events::spaces::CoreEventSpace;
use std::ffi::CStr;
use std::sync::atomic::Ordering;
use superduper_dsp_sdk::clap_helpers::{output_slice, ParamDef};
use superduper_dsp_sdk::{build_date, build_num, plugin_display_name, version_string};

use voices::{
    resolve_note, Clap as ClapVoice, Cowbell, DrumParams, Hit, HiHat, Kick, NoteMap, Snare, Tom,
    VoiceKind, TOM_KEYS,
};
use presets::{PRESETS, PRESET_COUNT};
use superduper_synth_core::drumlib::SampleHit;

// ---------------------------------------------------------------------------
// Logging
// ---------------------------------------------------------------------------

fn init_logging() { superduper_dsp_sdk::log::init("drum"); }
use superduper_dsp_sdk::slog;

// ---------------------------------------------------------------------------
// Param table — 4 params per voice × 6 voices = 24, plus 3 master = 27.
// Voice ordering matches VoiceKind so we can index params[base+offset].
// ---------------------------------------------------------------------------

pub const PARAMS_PER_VOICE: usize = 4;
const VOICE_NAMES: [&[u8]; 6] = [b"Kick", b"Snare", b"HHc", b"HHo", b"Clap", b"Cowb"];

const fn pidx(voice: usize, offset: usize) -> u32 { (voice * PARAMS_PER_VOICE + offset) as u32 }

pub const PARAMS: &[ParamDef] = &[
    // Kick
    ParamDef { id: pidx(0, 0), name: b"Kick Tune",   min: -24.0, max: 24.0, default: 0.0,  unit: "ST" },
    ParamDef { id: pidx(0, 1), name: b"Kick Decay",  min: 0.05,  max: 1.5,  default: 0.42, unit: "s"  },
    ParamDef { id: pidx(0, 2), name: b"Kick Level",  min: 0.0,   max: 1.0,  default: 0.9,  unit: ""   },
    ParamDef { id: pidx(0, 3), name: b"Kick Pan",    min: -1.0,  max: 1.0,  default: 0.0,  unit: ""   },
    // Snare
    ParamDef { id: pidx(1, 0), name: b"Snare Tune",  min: -24.0, max: 24.0, default: 0.0,  unit: "ST" },
    ParamDef { id: pidx(1, 1), name: b"Snare Decay", min: 0.05,  max: 1.0,  default: 0.18, unit: "s"  },
    ParamDef { id: pidx(1, 2), name: b"Snare Level", min: 0.0,   max: 1.0,  default: 0.75, unit: ""   },
    ParamDef { id: pidx(1, 3), name: b"Snare Pan",   min: -1.0,  max: 1.0,  default: 0.0,  unit: ""   },
    // Hat Closed
    ParamDef { id: pidx(2, 0), name: b"HHc Tune",    min: -24.0, max: 24.0, default: 0.0,  unit: "ST" },
    ParamDef { id: pidx(2, 1), name: b"HHc Decay",   min: 0.02,  max: 0.5,  default: 0.08, unit: "s"  },
    ParamDef { id: pidx(2, 2), name: b"HHc Level",   min: 0.0,   max: 1.0,  default: 0.55, unit: ""   },
    ParamDef { id: pidx(2, 3), name: b"HHc Pan",     min: -1.0,  max: 1.0,  default: 0.3,  unit: ""   },
    // Hat Open
    ParamDef { id: pidx(3, 0), name: b"HHo Tune",    min: -24.0, max: 24.0, default: 0.0,  unit: "ST" },
    ParamDef { id: pidx(3, 1), name: b"HHo Decay",   min: 0.1,   max: 1.5,  default: 0.45, unit: "s"  },
    ParamDef { id: pidx(3, 2), name: b"HHo Level",   min: 0.0,   max: 1.0,  default: 0.5,  unit: ""   },
    ParamDef { id: pidx(3, 3), name: b"HHo Pan",     min: -1.0,  max: 1.0,  default: 0.3,  unit: ""   },
    // Clap
    ParamDef { id: pidx(4, 0), name: b"Clap Tune",   min: -24.0, max: 24.0, default: 0.0,  unit: "ST" },
    ParamDef { id: pidx(4, 1), name: b"Clap Decay",  min: 0.05,  max: 1.0,  default: 0.22, unit: "s"  },
    ParamDef { id: pidx(4, 2), name: b"Clap Level",  min: 0.0,   max: 1.0,  default: 0.7,  unit: ""   },
    ParamDef { id: pidx(4, 3), name: b"Clap Pan",    min: -1.0,  max: 1.0,  default: -0.2, unit: ""   },
    // Cowbell
    ParamDef { id: pidx(5, 0), name: b"Cowb Tune",   min: -24.0, max: 24.0, default: 0.0,  unit: "ST" },
    ParamDef { id: pidx(5, 1), name: b"Cowb Decay",  min: 0.05,  max: 1.5,  default: 0.4,  unit: "s"  },
    ParamDef { id: pidx(5, 2), name: b"Cowb Level",  min: 0.0,   max: 1.0,  default: 0.55, unit: ""   },
    ParamDef { id: pidx(5, 3), name: b"Cowb Pan",    min: -1.0,  max: 1.0,  default: 0.2,  unit: ""   },
    // Master
    ParamDef { id: 24, name: b"Drive",   min: 0.0,   max: 1.0,   default: 0.0,  unit: ""   },
    ParamDef { id: 25, name: b"Master",  min: -36.0, max: 6.0,   default: -8.0, unit: "dB" },
    // Note Passthrough toggle — when on, MIDI notes outside the drum
    // map (35-57 GM percussion range) are forwarded to the CLAP note
    // output so chained synths can be played from the same MIDI clip.
    ParamDef { id: 26, name: b"Note Out", min: 0.0,   max: 1.0,   default: 1.0,  unit: ""   },
    // Preset / drum-kit selector — stepped 0..N-1. Set from the host or an
    // agent (producer-pal / MCP) to recall a whole kit without opening the
    // GUI. The recall (apply_preset) allocates, so it runs on the main
    // thread — see PluginMainThreadParams::flush + on_main_thread.
    ParamDef { id: 27, name: b"Preset",   min: 0.0,   max: (PRESET_COUNT - 1) as f64, default: 0.0, unit: "" },
    // Which note layout the kit answers to: 0 Auto (GM, white keys as the
    // fallback) / 1 White Keys / 2 GM. Appended AFTER Preset on purpose —
    // Preset's index is published (27) and relied on by hosts, agents and the
    // docs, so it must not move. Default is Auto: before this existed the kit
    // understood white keys only, so every drum pattern written outside this
    // project — a GM loop, an exported Ableton clip — silently lost its hats
    // and its clap, because GM's 42/46/39 land on no white key at all.
    ParamDef { id: 28, name: b"Note Map", min: 0.0,   max: 2.0, default: 0.0, unit: "" },
    // Per pad: what sounds — 0 Synth (the voice above), 1 Sample, 2 Layer
    // (both). Appended, so every existing project keeps its synth kit.
    ParamDef { id: 29, name: b"Kick Src",  min: 0.0, max: 2.0, default: 0.0, unit: "" },
    ParamDef { id: 30, name: b"Snare Src", min: 0.0, max: 2.0, default: 0.0, unit: "" },
    ParamDef { id: 31, name: b"HHc Src",   min: 0.0, max: 2.0, default: 0.0, unit: "" },
    ParamDef { id: 32, name: b"HHo Src",   min: 0.0, max: 2.0, default: 0.0, unit: "" },
    ParamDef { id: 33, name: b"Clap Src",  min: 0.0, max: 2.0, default: 0.0, unit: "" },
    ParamDef { id: 34, name: b"Cowb Src",  min: 0.0, max: 2.0, default: 0.0, unit: "" },
    // Per pad: index into that pad's slice of the library (kicks for Kick,
    // hats for the hat pads …), so an agent stepping it never lands a snare
    // on the kick pad.
    ParamDef { id: 35, name: b"Kick Smp",  min: 0.0, max: 4095.0, default: 0.0, unit: "" },
    ParamDef { id: 36, name: b"Snare Smp", min: 0.0, max: 4095.0, default: 0.0, unit: "" },
    ParamDef { id: 37, name: b"HHc Smp",   min: 0.0, max: 4095.0, default: 0.0, unit: "" },
    ParamDef { id: 38, name: b"HHo Smp",   min: 0.0, max: 4095.0, default: 0.0, unit: "" },
    ParamDef { id: 39, name: b"Clap Smp",  min: 0.0, max: 4095.0, default: 0.0, unit: "" },
    ParamDef { id: 40, name: b"Cowb Smp",  min: 0.0, max: 4095.0, default: 0.0, unit: "" },
    // Whole-kit control for agents and automation. Kit Pack: 0 = leave the
    // pads alone, N = fill every pad from the N-th pack (accepts a pack name
    // as text). Kit Dice: 0 = the first sound of each type, anything else =
    // a random kit with that seed. Kit File: N = load the N-th saved kit.
    // Applied when the value CHANGES, so reopening a project never rebuilds
    // the kit over the pads someone tweaked by hand.
    ParamDef { id: 41, name: b"Kit Pack",  min: 0.0, max: 511.0,  default: 0.0, unit: "" },
    ParamDef { id: 42, name: b"Kit Dice",  min: 0.0, max: 1023.0, default: 0.0, unit: "" },
    ParamDef { id: 43, name: b"Kit File",  min: 0.0, max: 511.0,  default: 0.0, unit: "" },
    // Song key for the tonal pads (kick / 808, toms): 0 Off, 1-12 = C..B,
    // 13 Auto (the song-key bus file, else the notes this kit passes on).
    // Each sample moves to the key by the shortest way (±6 st); Tune stays
    // the user's offset on top.
    ParamDef { id: 44, name: b"Key",       min: 0.0, max: 13.0,   default: 0.0, unit: "" },
    // The six GM toms (41 43 45 47 48 50) share one strip: the note sets each
    // tom's pitch, these move and shape the set. Appended: ids above stay put.
    ParamDef { id: 45, name: b"Tom Tune",  min: -24.0, max: 24.0, default: 0.0,  unit: "ST" },
    ParamDef { id: 46, name: b"Tom Decay", min: 0.05,  max: 1.5,  default: 0.35, unit: "s"  },
    ParamDef { id: 47, name: b"Tom Level", min: 0.0,   max: 1.0,  default: 0.8,  unit: ""   },
    ParamDef { id: 48, name: b"Tom Pan",   min: -1.0,  max: 1.0,  default: 0.0,  unit: ""   },
];

/// Params that are discrete: enums, booleans, the preset selector. Declared to
/// the host with IS_STEPPED so it quantises automation instead of sweeping
/// through the intermediate values — a ramp across a preset selector otherwise
/// recalls every kit between the two endpoints.
const STEPPED_PARAMS: &[u32] = &[26, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, 42, 43, 44];

pub const fn voice_param_idx(voice: usize, offset: usize) -> usize {
    voice * PARAMS_PER_VOICE + offset
}

pub const P_DRIVE: usize = 24;
pub const P_MASTER: usize = 25;
pub const P_NOTE_OUT: usize = 26;
pub const P_PRESET: usize = 27;
pub const P_NOTE_MAP: usize = 28;
/// First of the six `<Pad> Src` params (pad order = voice order).
pub const P_SRC0: usize = 29;
/// First of the six `<Pad> Smp` params.
pub const P_SMP0: usize = 35;
pub const P_KIT_PACK: usize = 41;
pub const P_KIT_DICE: usize = 42;
pub const P_KIT_FILE: usize = 43;
pub const P_KEY: usize = 44;
/// First of the four Tom params (Tune, Decay, Level, Pan).
pub const P_TOM0: usize = 45;
pub const KEY_AUTO: i32 = 13;
/// The synth kick sits on 55 Hz = A.
const SYNTH_KICK_KEY: u8 = 9;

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
    /// Per-voice "currently firing" flag for the GUI pad-light strip.
    /// Atomically pulsed on trigger and decayed by the GUI.
    pub voice_pulse: [AtomicF32; 6],
    /// GUI → audio thread trigger bridge. The pads in the GUI set a
    /// non-zero velocity here (8-bit, fits in an AtomicF32) and the
    /// audio thread reads + zeros it at the top of every process()
    /// block, firing the corresponding voice. Atomic instead of a
    /// channel so we don't allocate or block on the audio thread.
    pub voice_trigger_request: [AtomicF32; 6],
    /// Sample pads: library, loading, retired samples.
    pub pads: pads::PadBank,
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
                voice_pulse: std::array::from_fn(|_| AtomicF32::new(0.0)),
                voice_trigger_request: std::array::from_fn(|_| AtomicF32::new(0.0)),
                pads: pads::PadBank::default(),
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
impl<'a> clack_plugin::plugin::PluginShared<'a> for PluginShared {}

/// Recall a factory preset by index — writes its param defaults, marks
/// every changed param dirty (lesson 21d, so the host/LOM/agent sees the
/// recall), reflects the index back into the Preset selector param, and
/// records the active preset. Runs ONLY on the main thread (it's cheap
/// here but kept off the audio thread for consistency with Wave + because
/// preset recall is a main-thread concept).
pub fn apply_preset(shared: &SharedParamsInner, preset_idx: usize) {
    let Some(preset) = PRESETS.get(preset_idx) else { return };
    for (i, &v) in preset.values.iter().enumerate() {
        // Never clobber the selector itself, nor the note layout: which keys
        // the kit answers to is a property of the session's MIDI, not of the
        // kit's sound, so swapping Trap for Boom Bap must not silently move
        // the hats back onto a different key.
        // Pad sources and samples belong to the session too: a factory kit
        // is a synth sound and must not throw away the samples on the pads.
        if i == P_PRESET || i == P_NOTE_MAP || i >= P_SRC0 { continue; }
        if let Some(atom) = shared.params.get(i) {
            atom.store(v, Ordering::Relaxed);
            // Mark dirty so the audio thread emits the new value back to the
            // host — otherwise the DAW's LOM/automation never sees the recall
            // (lesson 21d), and an agent reading params can't observe it.
            shared.dirty_params[i].store(true, Ordering::Relaxed);
        }
    }
    // Reflect the recalled preset back into the selector param so the host
    // and producer-pal/MCP read the active index, and record the switch.
    if let Some(atom) = shared.params.get(P_PRESET) {
        atom.store(preset_idx as f32, Ordering::Relaxed);
    }
    shared.dirty_params[P_PRESET].store(true, Ordering::Relaxed);
    shared.active_preset.store(preset_idx as u32, Ordering::Relaxed);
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
    /// Host main-thread callback — the audio thread calls request_callback()
    /// when the Preset param moved; here (main thread) the recall is legal.
    /// Also where a kit asked for by param events lands before an offline
    /// render's first block (sdsp-chain calls this after its setup block).
    fn on_main_thread(&mut self) {
        if pads::needs_load(&self.shared.inner) { pads::loader_step(&self.shared.inner); }
    }
}

pub struct PluginAudioProcessor<'a> {
    shared: &'a PluginShared,
    /// Host handle — used to wake the main thread (request_callback) when a
    /// Preset param change needs the apply_preset recall.
    host: HostAudioProcessorHandle<'a>,
    kick: Kick,
    snare: Snare,
    hat_closed: HiHat,
    hat_open: HiHat,
    clap_voice: ClapVoice,
    cowbell: Cowbell,
    /// One per GM tom note, in `TOM_KEYS` order.
    toms: [Tom; TOM_KEYS.len()],
    sample_rate: f32,
    /// The sample each pad plays (None = not loaded yet).
    pad_sample: [Option<std::sync::Arc<superduper_synth_core::sfz::SampleBuf>>; 6],
    /// Four overlapping hits per pad, round-robin.
    hits: [[SampleHit; HITS_PER_PAD]; 6],
    next_hit: [usize; 6],
    /// A replaced sample the retired list had no room or lock for yet.
    graveyard: [Option<std::sync::Arc<superduper_synth_core::sfz::SampleBuf>>; 6],
}

const HITS_PER_PAD: usize = 4;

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
        init_logging();
        slog!("activate sr={}", audio_config.sample_rate);
        shared.pads.activated.store(true, Ordering::Relaxed);
        // A re-activation starts with empty pads: ask for every loaded
        // sample again (the decode is cheap, one-shots are small).
        for pad in 0..pads::PADS {
            if shared.pads.pending[pad].lock().is_none() {
                if let Some(p) = shared.pads.loaded_path[pad].lock().take() {
                    *shared.pads.requested_path[pad].lock() = Some(p);
                }
            }
        }
        // An offline render (sdsp-chain, a DAW's render) starts processing
        // right after activate: the 20 ms loader would miss it and the kit
        // would play its synth voices. Load what the params ask for now.
        if pads::needs_load(&shared.inner) { pads::loader_step(&shared.inner); }
        Ok(Self {
            shared,
            host,
            kick: Kick::default(),
            snare: Snare::default(),
            hat_closed: HiHat::default(),
            hat_open: HiHat::default(),
            clap_voice: ClapVoice::default(),
            cowbell: Cowbell::default(),
            toms: Default::default(),
            sample_rate: audio_config.sample_rate as f32,
            pad_sample: Default::default(),
            hits: Default::default(),
            next_hit: [0; 6],
            graveyard: Default::default(),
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

        let bypassed = self.shared.bypass.load(Ordering::Relaxed);
        let sr = self.sample_rate;
        let note_passthrough = self.shared.params[P_NOTE_OUT].load(Ordering::Relaxed) >= 0.5;
        // Read once per block: the layout must not change mid-batch, or a
        // note-on and its note-off could resolve to different voices.
        let note_map = NoteMap::from_param(self.shared.params[P_NOTE_MAP].load(Ordering::Relaxed));

        self.swap_in_samples();

        // Drain GUI-triggered hits — the pads in the GUI write a
        // non-zero velocity here when clicked. We zero each slot
        // after firing so the next click re-arms it.
        for (idx, slot) in self.shared.voice_trigger_request.iter().enumerate() {
            let vel = slot.swap(0.0, Ordering::AcqRel);
            if vel > 0.0 {
                let voice = match idx {
                    0 => VoiceKind::Kick,
                    1 => VoiceKind::Snare,
                    2 => VoiceKind::HatClosed,
                    3 => VoiceKind::HatOpen,
                    4 => VoiceKind::Clap,
                    5 => VoiceKind::Cowbell,
                    _ => continue,
                };
                self.trigger(voice, vel.clamp(0.0, 1.0));
            }
        }

        // Sample-accurate: render up to each event batch, then fire its hits.
        // Rendering the whole block after all events put every hit on frame 0
        // (quantised to the host buffer, and drifting against the forwarded
        // notes, which kept their time).
        let mut handled = false;
        for mut port_pair in &mut audio {
            let Some(channel_pairs) = port_pair.channels()?.into_f32() else { continue };
            // Take the two channels straight off the iterator. This used to
            // `.collect()` them into a Vec — one heap allocation per block, in
            // the audio callback, in five instruments. The lexical rt_safety
            // scan missed it because `.collect()` does not look like `vec![`.
            let mut writers = channel_pairs.into_iter().filter_map(output_slice);
            let (Some(out_l), Some(out_r)) = (writers.next(), writers.next()) else {
                continue;
            };
            let frames = out_l.len().min(out_r.len());
            if handled {
                out_l[..frames].fill(0.0);
                out_r[..frames].fill(0.0);
                continue;
            }
            handled = true;
            for batch in events.input.batch() {
                for ev in batch.events() {
                    if let Some(core) = ev.as_core_event() {
                        self.handle_event(core, note_map, note_passthrough, events.output);
                    }
                }
                let start = batch.first_sample().min(frames);
                let end = batch.next_batch_first_sample().unwrap_or(frames).min(frames);
                if end <= start { continue; }
                if bypassed {
                    out_l[start..end].fill(0.0);
                    out_r[start..end].fill(0.0);
                } else {
                    self.render_block(&mut out_l[start..end], &mut out_r[start..end], end - start, sr);
                }
            }
        }
        if !handled {
            for ev in events.input {
                if let Some(core) = ev.as_core_event() {
                    self.handle_event(core, note_map, note_passthrough, events.output);
                }
            }
        }

        Ok(ProcessStatus::Continue)
    }
}

impl<'a> PluginAudioProcessor<'a> {
    /// One note / MIDI event: drum-map keys trigger voices, anything else
    /// passes through to the note output (when enabled), keeping its time.
    fn handle_event(&mut self, core: CoreEventSpace<'_>, note_map: NoteMap, note_passthrough: bool, output: &mut OutputEvents) {
        match core {
            CoreEventSpace::NoteOn(n) => {
                let key = match n.key() {
                    Match::Specific(k) => k as u8,
                    Match::All => return,
                };
                let velocity = n.velocity().clamp(0.0, 1.0) as f32;
                // No logging on this path: slog! takes a mutex and
                // writes to a file, and a 16th-note hat pattern is
                // ~9 events a second. sdk/src/log.rs says outright
                // that it is not RT-safe.
                let hit = resolve_note(note_map, key);
                if let Some(hit) = hit {
                    self.trigger_hit(hit, velocity);
                } else if note_passthrough {
                    self.shared.pads.note_hist[key as usize % 12].fetch_add(1, Ordering::Relaxed);
                    // Forward — same timing, same channel, same key.
                    let fwd = NoteOnEvent::new(
                        n.header().time(),
                        Pckn::new(0u16, 0u16, key as u16, 0u32),
                        velocity as f64,
                    );
                    let _ = output.try_push(&fwd);
                }
            }
            CoreEventSpace::NoteOff(n) => {
                // Drums don't sustain — only forward off events
                // for non-drum keys so chained synths release.
                let key = match n.key() {
                    Match::Specific(k) => k as u8,
                    _ => return,
                };
                if resolve_note(note_map, key).is_none() && note_passthrough {
                    let fwd = NoteOffEvent::new(
                        n.header().time(),
                        Pckn::new(0u16, 0u16, key as u16, 0u32),
                        1.0,
                    );
                    let _ = output.try_push(&fwd);
                }
            }
            CoreEventSpace::Midi(m) => {
                // Raw MIDI 1.0 path. Status 0x90 = NoteOn,
                // 0x80 = NoteOff. Anything else (CC, PB, …)
                // passes through verbatim.
                let data = m.data();
                let status = data[0] & 0xF0;
                match status {
                    0x90 if data[2] > 0 => {
                        let key = data[1];
                        let vel = data[2] as f32 / 127.0;
                        if let Some(hit) = resolve_note(note_map, key) {
                            self.trigger_hit(hit, vel);
                        } else if note_passthrough {
                            self.shared.pads.note_hist[key as usize % 12].fetch_add(1, Ordering::Relaxed);
                            let fwd = NoteOnEvent::new(
                                m.header().time(),
                                Pckn::new(0u16, 0u16, key as u16, 0u32),
                                vel as f64,
                            );
                            let _ = output.try_push(&fwd);
                        }
                    }
                    0x90 | 0x80 => {
                        let key = data[1];
                        if resolve_note(note_map, key).is_none() && note_passthrough {
                            let fwd = NoteOffEvent::new(
                                m.header().time(),
                                Pckn::new(0u16, 0u16, key as u16, 0u32),
                                1.0,
                            );
                            let _ = output.try_push(&fwd);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn swap_in_samples(&mut self) {
        for pad in 0..pads::PADS {
            if let Some(old) = self.graveyard[pad].take() { self.retire(pad, old); }
            let fresh = self.shared.pads.pending[pad].try_lock().and_then(|mut g| g.take());
            if let Some(new) = fresh {
                if let Some(old) = self.pad_sample[pad].replace(new) { self.retire(pad, old); }
                if self.shared.pads.audition_after_load[pad].swap(false, Ordering::Relaxed) {
                    self.shared.voice_trigger_request[pad].store(0.9, Ordering::Release);
                }
            }
        }
    }

    /// Park a replaced sample for the loader to free. Never allocates.
    fn retire(&mut self, pad: usize, old: std::sync::Arc<superduper_synth_core::sfz::SampleBuf>) {
        match self.shared.pads.retired.try_lock() {
            Some(mut list) if list.len() < list.capacity() => list.push(old),
            _ => self.graveyard[pad] = Some(old),
        }
    }

    /// Semitones that move a pad's note to the song key, 0 when Key is off,
    /// the pad is not tonal (only kick and the tom/perc pad are) or the note
    /// is unknown (`key` < 0).
    fn key_shift_for(&self, pad: usize, key: i32) -> f32 {
        if (pad != 0 && pad != 5) || key < 0 { return 0.0; }
        match pads::effective_key(&self.shared) {
            Some(song) => superduper_synth_core::drumlib::key_shift(key as u8, song) as f32,
            None => 0.0,
        }
    }

    fn trigger_hit(&mut self, hit: Hit, velocity: f32) {
        match hit {
            Hit::Voice(v) => self.trigger(v, velocity),
            Hit::Tom(i) => self.toms[i].trigger(velocity),
        }
    }

    fn trigger(&mut self, voice: VoiceKind, velocity: f32) {
        let pad = voice as usize;
        let src = self.shared.params[P_SRC0 + pad].load(Ordering::Relaxed).round() as u8;
        if src != pads::src::SYNTH {
            if voice == VoiceKind::HatClosed {
                for h in self.hits[3].iter_mut() { h.choke(self.sample_rate); }
            }
            if let Some(s) = self.pad_sample[pad].as_ref() {
                let p = |o: usize| self.shared.params[voice_param_idx(pad, o)].load(Ordering::Relaxed);
                let slot = self.next_hit[pad];
                self.next_hit[pad] = (slot + 1) % HITS_PER_PAD;
                let shift = self.key_shift_for(pad, self.shared.pads.pad_key[pad].load(Ordering::Relaxed));
                self.hits[pad][slot].start(std::sync::Arc::clone(s), self.sample_rate, p(0) + shift, p(1), p(2) * velocity);
            }
            if src == pads::src::SAMPLE {
                self.shared.voice_pulse[pad].store(1.0, Ordering::Relaxed);
                return;
            }
        }
        match voice {
            VoiceKind::Kick => self.kick.trigger(velocity),
            VoiceKind::Snare => self.snare.trigger(velocity),
            VoiceKind::HatClosed => {
                // Closing the open hat when a closed hat fires — classic
                // 808 choke group behaviour.
                self.hat_open = HiHat::default();
                self.hat_closed.trigger(velocity);
            }
            VoiceKind::HatOpen => self.hat_open.trigger(velocity),
            VoiceKind::Clap => self.clap_voice.trigger(velocity),
            VoiceKind::Cowbell => self.cowbell.trigger(velocity),
        }
        self.shared.voice_pulse[voice as usize].store(1.0, Ordering::Relaxed);
    }

    fn render_block(&mut self, out_l: &mut [f32], out_r: &mut [f32], n: usize, sr: f32) {
        let load = |i: usize| self.shared.params[i].load(Ordering::Relaxed);
        let kick_shift = self.key_shift_for(0, SYNTH_KICK_KEY as i32);
        let p_kick = DrumParams {
            tune_st: load(voice_param_idx(0, 0)) + kick_shift,
            decay_s: load(voice_param_idx(0, 1)),
            level: load(voice_param_idx(0, 2)),
            pan: load(voice_param_idx(0, 3)),
        };
        let p_snare = DrumParams {
            tune_st: load(voice_param_idx(1, 0)),
            decay_s: load(voice_param_idx(1, 1)),
            level: load(voice_param_idx(1, 2)),
            pan: load(voice_param_idx(1, 3)),
        };
        let p_hhc = DrumParams {
            tune_st: load(voice_param_idx(2, 0)),
            decay_s: load(voice_param_idx(2, 1)),
            level: load(voice_param_idx(2, 2)),
            pan: load(voice_param_idx(2, 3)),
        };
        let p_hho = DrumParams {
            tune_st: load(voice_param_idx(3, 0)),
            decay_s: load(voice_param_idx(3, 1)),
            level: load(voice_param_idx(3, 2)),
            pan: load(voice_param_idx(3, 3)),
        };
        let p_clap = DrumParams {
            tune_st: load(voice_param_idx(4, 0)),
            decay_s: load(voice_param_idx(4, 1)),
            level: load(voice_param_idx(4, 2)),
            pan: load(voice_param_idx(4, 3)),
        };
        let p_cow = DrumParams {
            tune_st: load(voice_param_idx(5, 0)),
            decay_s: load(voice_param_idx(5, 1)),
            level: load(voice_param_idx(5, 2)),
            pan: load(voice_param_idx(5, 3)),
        };
        let p_tom = DrumParams {
            tune_st: load(P_TOM0),
            decay_s: load(P_TOM0 + 1),
            level: load(P_TOM0 + 2),
            pan: load(P_TOM0 + 3),
        };
        let drive = self.shared.params[P_DRIVE].load(Ordering::Relaxed);
        let master_db = self.shared.params[P_MASTER].load(Ordering::Relaxed);
        let master_lin = 10f32.powf(master_db / 20.0);

        for i in 0..n {
            let mut l = 0.0_f32;
            let mut r = 0.0_f32;

            // Helper: mix a voice's mono sample into L/R with constant-
            // power-ish pan (-1..+1).
            #[inline]
            fn pan_mix(sample: f32, pan: f32, l: &mut f32, r: &mut f32) {
                let p = pan.clamp(-1.0, 1.0);
                let lg = (1.0 - p).max(0.0).min(1.0);
                let rg = (1.0 + p).max(0.0).min(1.0);
                *l += sample * lg.sqrt();
                *r += sample * rg.sqrt();
            }

            pan_mix(self.kick.process(sr, p_kick), p_kick.pan, &mut l, &mut r);
            pan_mix(self.snare.process(sr, p_snare), p_snare.pan, &mut l, &mut r);
            pan_mix(self.hat_closed.process(sr, p_hhc), p_hhc.pan, &mut l, &mut r);
            pan_mix(self.hat_open.process(sr, p_hho), p_hho.pan, &mut l, &mut r);
            pan_mix(self.clap_voice.process(sr, p_clap), p_clap.pan, &mut l, &mut r);
            pan_mix(self.cowbell.process(sr, p_cow), p_cow.pan, &mut l, &mut r);
            let mut tom_sum = 0.0;
            for (tom, key) in self.toms.iter_mut().zip(TOM_KEYS) {
                tom_sum += tom.process(sr, key, p_tom);
            }
            pan_mix(tom_sum, p_tom.pan, &mut l, &mut r);

            // Sample hits, panned like their pad's synth voice.
            for (pad, pan) in [p_kick.pan, p_snare.pan, p_hhc.pan, p_hho.pan, p_clap.pan, p_cow.pan].into_iter().enumerate() {
                let p = pan.clamp(-1.0, 1.0);
                let (lg, rg) = ((1.0 - p).clamp(0.0, 1.0).sqrt(), (1.0 + p).clamp(0.0, 1.0).sqrt());
                for h in self.hits[pad].iter_mut() {
                    if h.is_active() {
                        let (sl, sr2) = h.process();
                        l += sl * lg;
                        r += sr2 * rg;
                    }
                }
            }

            // Drive — soft saturation on the bus for that "808 through
            // an SP-1200" colour.
            if drive > 0.001 {
                let g = 1.0 + drive * 3.0;
                l = (l * g).tanh();
                r = (r * g).tanh();
            }

            out_l[i] = l * master_lin;
            out_r[i] = r * master_lin;
            self.shared.scope.push((out_l[i] + out_r[i]) * 0.5);
        }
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
    fn count(&mut self, _is_input: bool) -> u32 { 1 }
    fn get(&mut self, index: u32, is_input: bool, writer: &mut NotePortInfoWriter) {
        if index != 0 { return; }
        writer.set(&NotePortInfo {
            id: ClapId::new(0),
            name: if is_input { b"MIDI In" } else { b"Bass / Pass-thru" },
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
        if pid == P_NOTE_OUT {
            return write!(w, "{}", if v >= 0.5 { "On" } else { "Off" });
        }
        if (P_SRC0..P_SRC0 + 6).contains(&pid) {
            return write!(w, "{}", ["Synth", "Sample", "Layer"][(v.round() as usize).min(2)]);
        }
        if pid == P_KIT_PACK {
            let i = v.round() as usize;
            if i == 0 { return write!(w, "manual"); }
            if let Some(p) = pads::packs(&self.shared.inner).get(i - 1) { return write!(w, "{p}"); }
        }
        if pid == P_KEY {
            const N: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
            let k = v.round() as i32;
            return match k {
                0 => write!(w, "Off"),
                KEY_AUTO => match pads::song_key(&self.shared.inner) {
                    Some(r) => write!(w, "Auto ({})", N[r as usize]),
                    None => write!(w, "Auto (–)"),
                },
                _ => write!(w, "{}", N[(k.clamp(1, 12) - 1) as usize]),
            };
        }
        if pid == P_KIT_DICE {
            return if v.round() as i64 == 0 { write!(w, "first") } else { write!(w, "random #{}", v.round() as i64) };
        }
        if pid == P_KIT_FILE {
            let i = v.round() as usize;
            if i == 0 { return write!(w, "none"); }
            if let Some(f) = pads::kit_files(&pads::kits_dir()).get(i - 1).and_then(|f| f.file_stem()) {
                return write!(w, "{}", f.to_string_lossy());
            }
        }
        if (P_SMP0..P_SMP0 + 6).contains(&pid) {
            if let Some(e) = pads::pad_entry(&self.shared.inner, pid - P_SMP0, v.round().max(0.0) as usize) {
                return write!(w, "{} / {}", e.pack, e.name);
            }
        }
        if pid == P_PRESET {
            if let Some(r) = superduper_dsp_sdk::clap_helpers::preset_value_to_text(
                |i| PRESETS.get(i).map(|p| p.name),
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
        // Kit Pack / Kit File by name: "kshmr" → that pack's number.
        let pid = id.get() as usize;
        if pid == P_KEY {
            if let Ok(q) = t.to_str() {
                let q = q.trim();
                // "Auto (C)" is what the display prints — it must not read as key C.
                if q.to_ascii_lowercase().starts_with("auto") { return Some(KEY_AUTO as f64); }
                if q.eq_ignore_ascii_case("off") { return Some(0.0); }
                if let Some(k) = superduper_synth_core::drumlib::parse_key_name(q) { return Some(k as f64 + 1.0); }
            }
        }
        if pid == P_KIT_PACK || pid == P_KIT_FILE {
            if let Ok(q) = t.to_str() {
                let q = q.trim().to_lowercase();
                if !q.is_empty() && q.parse::<f64>().is_err() {
                    let names: Vec<String> = if pid == P_KIT_PACK {
                        // A host may ask before the loader's first scan
                        // (sdsp-chain resolves "kshmr" right after instantiate).
                        if !self.shared.pads.scanned.load(Ordering::Relaxed) { pads::rescan(&self.shared.inner); }
                        pads::packs(&self.shared.inner)
                    } else {
                        pads::kit_files(&pads::kits_dir()).iter().filter_map(|f| f.file_stem().map(|s| s.to_string_lossy().into_owned())).collect()
                    };
                    if let Some(i) = names.iter().position(|n| n.to_lowercase().contains(&q)) { return Some((i + 1) as f64); }
                }
            }
        }
        // Let "Trap" / "808 Sub" etc. resolve to the preset index too.
        if id.get() as usize == P_PRESET {
            if let Some(v) = superduper_dsp_sdk::clap_helpers::preset_text_to_value(
                PRESETS.len(),
                |i| PRESETS.get(i).map(|p| p.name),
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

/// The simple-state JSON plus each pad's sample path. Same `version`, and
/// `pad_samples` is optional, so projects saved before sample pads load
/// unchanged and new ones still open in an older build (it ignores the field).
#[derive(serde::Serialize, serde::Deserialize)]
struct DrumState {
    version: u32,
    params: Vec<f32>,
    bypass: bool,
    #[serde(default)]
    active_preset: u32,
    #[serde(default)]
    pad_samples: Vec<Option<std::path::PathBuf>>,
}

impl PluginStateImpl for PluginMainThread<'_> {
    fn save(&mut self, output: &mut OutputStream) -> Result<(), PluginError> {
        let pads = &self.shared.pads;
        let state = DrumState {
            version: superduper_dsp_sdk::clap_helpers::SIMPLE_STATE_VERSION,
            params: self.shared.params.iter().map(|a| a.load(Ordering::Relaxed)).collect(),
            bypass: self.shared.bypass.load(Ordering::Relaxed),
            active_preset: self.shared.active_preset.load(Ordering::Relaxed),
            pad_samples: (0..pads::PADS)
                .map(|i| pads.requested_path[i].lock().clone().or_else(|| pads.loaded_path[i].lock().clone()))
                .collect(),
        };
        serde_json::to_writer(output, &state).map_err(|_| PluginError::Message("state JSON write error"))
    }

    fn load(&mut self, input: &mut InputStream) -> Result<(), PluginError> {
        let state: DrumState = serde_json::from_reader(input).map_err(|_| PluginError::Message("state JSON read error"))?;
        if state.version != superduper_dsp_sdk::clap_helpers::SIMPLE_STATE_VERSION {
            return Err(PluginError::Message("state version mismatch"));
        }
        for (i, v) in state.params.iter().enumerate() {
            if let Some(slot) = self.shared.params.get(i) { slot.store(*v, Ordering::Relaxed); }
        }
        self.shared.bypass.store(state.bypass, Ordering::Relaxed);
        self.shared.active_preset.store(state.active_preset, Ordering::Relaxed);
        pads::mark_kit_applied(&self.shared.inner);
        for (i, p) in state.pad_samples.into_iter().enumerate().take(pads::PADS) {
            if let Some(p) = p { *self.shared.pads.requested_path[i].lock() = Some(p); }
        }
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
        let api_type = if cfg!(target_os = "macos") {
            GuiApiType::COCOA
        } else if cfg!(target_os = "windows") {
            GuiApiType::WIN32
        } else {
            GuiApiType::X11
        };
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
    fn show(&mut self) -> Result<(), PluginError> { Ok(()) }
    fn hide(&mut self) -> Result<(), PluginError> { Ok(()) }
    fn set_transient(&mut self, _: ClapGuiWindow) -> Result<(), PluginError> { Ok(()) }
}

pub struct SuperDuperDrum;

impl Plugin for SuperDuperDrum {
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

impl DefaultPluginFactory for SuperDuperDrum {
    fn get_descriptor() -> PluginDescriptor {
        PluginDescriptor::new("co.superduperai.drum", plugin_display_name!("SuperDuper Drum"))
            .with_vendor("SuperDuperAI")
            .with_version(version_string!("0.3"))
            .with_description("Analog-synthesis drum machine — 6 voices, MIDI-driven, note passthrough for chained synths")
            .with_features([INSTRUMENT, STEREO, DRUM_MACHINE])
    }

    fn new_shared(_host: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
        init_logging();
        slog!("new_shared: Drum — build {} ({})", build_num!(), build_date!());
        let shared = PluginShared::new();
        pads::spawn_loader(&shared.inner);
        superduper_synth_core::gui::spawn_bus_publisher_mcp("SuperDuper Drum", &shared.inner, |s| &s.scope, Some(superduper_synth_core::gui::ParamsAccess { defs: PARAMS, values: |s| &s.params, dirty: Some(|s| &s.dirty_params) }), Some(mail::handle));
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

clack_export_entry!(SinglePluginEntry<SuperDuperDrum>);

/// Pub re-exports for GUI / tests to reach voice names.
pub fn voice_name(i: usize) -> &'static str {
    match i {
        0 => "Kick", 1 => "Snare", 2 => "HH Closed",
        3 => "HH Open", 4 => "Clap", 5 => "Cowbell",
        _ => "?",
    }
}

pub fn voice_short(i: usize) -> &'static str {
    std::str::from_utf8(VOICE_NAMES[i]).unwrap_or("?")
}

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
