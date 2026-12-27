//! sdsp-chain — headless renderer for SuperDuper plugin chains.
//!
//! Statically links the plugins (no dynamic `.clap` loading), so a render is
//! reproducible from a single TOML file and needs no DAW. This is the engine the
//! GUI app is meant to sit on top of, so everything the app will need is here:
//! multi-track mixing, per-stage sidechains, time-varying parameters, parameters
//! addressed by name, and introspection of what exists.
//!
//! ```text
//! sdsp-chain <config.toml> [<input.wav> <output.wav>]
//! sdsp-chain --list                 # every plugin the binary can render
//! sdsp-chain --params <plugin>      # that plugin's parameter table
//! ```
//!
//! Exit code: 0 done, 1 error. `verify` alone answers with it: 0 KEEP, 1 UNDO,
//! 2 UNKNOWN, 3 no verdict (a usage error, a file it cannot read).
//!
//! # Single chain (the simple case)
//! ```toml
//! [[stage]]
//! plugin = "eq"
//! params = { Low = 1.0, High = -1.0 }     # by name, or by numeric id
//!
//! [[stage]]
//! plugin = "limiter"
//! params = { Ceiling = -1.0 }
//! ```
//!
//! # Multi-track mix (what the app needs)
//! ```toml
//! out = "render.wav"
//! bpm = 100.0                              # what tempo-synced parameters follow
//! tail_s = 3.0                             # let reverbs/pads ring out
//! sidechain = "voice.wav"                  # default key for every stage
//!
//! [[track]]
//! name = "kubyz"
//! input = "kubyz.wav"
//! gain_db = -2.0
//!
//!   [[track.stage]]
//!   plugin = "formant"
//!   params = { Mode = 1.0, Follow = 1.0, Glide = 22.0 }
//!   # Time-varying: [[seconds, value], …], linearly interpolated.
//!   automate = { Mix = [[0.0, 0.0], [4.0, 0.95]] }
//!
//! [[track]]
//! name = "voice pad"
//! input = "voice.wav"
//! gain_db = -6.0
//! gain_automate = [[0.0, -60.0], [6.0, -6.0]]
//!
//!   [[track.stage]]
//!   plugin = "stretch"
//!   params = { Stretch = 14.0, Window = 3.0, Tonal = 0.22 }
//!
//! [[master]]
//! plugin = "limiter"
//! params = { Ceiling = -1.0 }
//! ```
//!
//! Parameter values are in each parameter's own units (Hz, dB, ms, semitones) —
//! the same numbers the plugin GUI shows, not normalised 0..1. Run
//! `--params <plugin>` to see them.

pub mod check;
mod clash;
mod nelder_mead;
mod opt;
mod opt_dsp;
mod opt_spec;
mod piano;
mod render;
mod verify;
mod verify_print;
#[cfg(test)]
mod verify_e2e;
#[cfg(test)]
mod opt_e2e;

pub use render::{session, Session, SessionError, Stem};
use render::render;
use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

use clack_common::events::event_types::{NoteOffEvent, NoteOnEvent, ParamValueEvent, TransportEvent, TransportFlags};
use clack_common::events::{EventFlags, EventHeader, Pckn};
use clack_common::utils::{BeatTime, ClapId, Cookie, SecondsTime};
use clack_extensions::log::{HostLog, HostLogImpl, LogSeverity};
use clack_extensions::params::PluginParams;
use clack_host::events::io::{EventBuffer, InputEvents, OutputEvents};
use clack_host::prelude::*;

/// Host side of `clap.preset-load/2`: recall the plugin's own preset `key`
/// (index or name). False when the plugin has no such preset or extension.
fn load_plugin_preset(
    plugin: &mut PluginMainThreadHandle,
    ext: &superduper_dsp_sdk::preset_load::PluginPresetLoad,
    key: &CStr,
) -> bool {
    match plugin.use_extension(&ext.0).from_location {
        // SAFETY: the plugin handle is live and `key` outlives the call.
        Some(f) => unsafe { f(plugin.as_raw(), superduper_dsp_sdk::preset_load::LOCATION_PLUGIN, std::ptr::null(), key.as_ptr()) },
        None => false,
    }
}
use clack_host::process::audio_buffers::{
    AudioPortBuffer, AudioPortBufferType, AudioPorts, InputChannel,
};
use clack_host::process::{StartedPluginAudioProcessor, StoppedPluginAudioProcessor};
use clack_plugin::entry::SinglePluginEntry;
use serde::Deserialize;

use superduper_dsp_sdk::clap_helpers::ParamDef;
use superduper_synth_core::loudness::{LoudnessMeter, TruePeakDetector};
use superduper_synth_core::wav::{parse_wav_file, write_stereo_f32_wav};

/// Processing block size. Plugins are activated with this as both min and max
/// frames, so a render is bit-identical regardless of host buffer settings.
const BLOCK: u32 = 256;

// ===========================================================================
// Host boilerplate
// ===========================================================================

/// What a plugin has asked its host for.
#[derive(Default)]
struct Asked {
    /// Its main-thread callback, served by `on_audio_thread`.
    callback: AtomicBool,
    /// A restart: its latency moved while it played, even if it has moved back.
    restart: AtomicBool,
}
struct TS(Arc<Asked>);
impl SharedHandler<'_> for TS {
    fn request_restart(&self) {
        self.0.restart.store(true, Ordering::Release);
    }
    fn request_process(&self) {}
    fn request_callback(&self) {
        self.0.callback.store(true, Ordering::Release);
    }
}
mod track;
use track::TrackName;
struct TH;
impl HostHandlers for TH {
    type Shared<'a> = TS;
    type MainThread<'a> = TrackName;
    type AudioProcessor<'a> = ();
    fn declare_extensions(b: &mut HostExtensions<Self>, _: &Self::Shared<'_>) {
        b.register::<HostLog>();
        b.register::<clack_extensions::track_info::HostTrackInfo>();
    }
}

// ===========================================================================
// Audio buffers
// ===========================================================================

/// A stereo signal at a known sample rate.
#[derive(Clone)]
pub struct Audio {
    pub l: Vec<f32>,
    pub r: Vec<f32>,
    pub sr: f64,
}

impl Audio {
    fn silence(frames: usize, sr: f64) -> Audio {
        Audio { l: vec![0.0; frames], r: vec![0.0; frames], sr }
    }

    fn load(path: &Path) -> Result<Audio, String> {
        let w = parse_wav_file(path).map_err(|e| format!("{}: {e:?}", path.display()))?;
        let frames = w.frame_count();
        let mut l = Vec::with_capacity(frames);
        let mut r = Vec::with_capacity(frames);
        for i in 0..frames {
            let (a, b) = w.read_stereo_at(i);
            l.push(a);
            r.push(b);
        }
        Ok(Audio { l, r, sr: w.sample_rate as f64 })
    }

    pub fn frames(&self) -> usize {
        self.l.len().min(self.r.len())
    }

    /// Zero-pad (or truncate) to `frames`.
    fn resize(&mut self, frames: usize) {
        self.l.resize(frames, 0.0);
        self.r.resize(frames, 0.0);
    }

    /// Sum `src` in at a per-sample gain, with an equal-power pan.
    ///
    /// `pan` is −1 (hard left) … +1 (hard right); the constant-power law keeps
    /// perceived loudness steady across the sweep, which a plain linear crossfade
    /// does not — a part panned to 0.5 would otherwise drop in level.
    fn mix_from(&mut self, src: &Audio, gain: &[f32], pan: f32) {
        let theta = (pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
        let (gl, gr) = (theta.cos() * std::f32::consts::SQRT_2, theta.sin() * std::f32::consts::SQRT_2);
        for i in 0..self.frames().min(src.frames()) {
            // A constant gain is stored as a one-element curve, and automation
            // ends before the tail does — in both cases the right value is the
            // last one, NOT 1.0. Falling back to unity here silently ignored
            // every static `gain_db` in every mix.
            let g = gain.get(i).or_else(|| gain.last()).copied().unwrap_or(1.0);
            self.l[i] += src.l[i] * g * gl;
            self.r[i] += src.r[i] * g * gr;
        }
    }
}

// ===========================================================================
// Plugin registry — one row per renderable plugin. `--list`, `--params` and the
// render dispatch all read this same table, so they can't disagree.
// ===========================================================================

/// Resolved parameter settings for one stage: (param id, value).
type ParamSet = Vec<(u32, f64)>;
/// Resolved automation: (param id, breakpoints as (seconds, value)).
type AutoSet = Vec<(u32, Vec<(f32, f64)>)>;

struct StageIo<'a> {
    track: &'a str,
    input: &'a Audio,
    sidechain: Option<&'a Audio>,
    bpm: Option<f64>,
}

type RenderFn = fn(&ParamSet, &AutoSet, StageIo<'_>) -> Result<Audio, String>;

/// One scheduled note, resolved to absolute sample positions.
#[derive(Clone, Copy)]
struct NoteEv {
    on: usize,
    off: usize,
    key: u16,
    /// CLAP velocity, 0..1.
    vel: f64,
}

/// Params given as text in the TOML (`"Kit Pack" = "kshmr"`), resolved by the
/// plugin's own `text_to_value` once it exists — the plugin owns its names.
type TextParams = Vec<(u32, String)>;
type InstRenderFn = fn(&ParamSet, &TextParams, &InstrumentMotion, &[NoteEv], usize, f64) -> Result<Audio, String>;

struct PluginSpec {
    key: &'static str,
    params: &'static [ParamDef],
    /// Factory preset names, in index order — what a `Preset` param addresses.
    presets: fn() -> Vec<&'static str>,
    /// Preset N as a value per parameter, in table order.
    preset_values: fn(usize) -> Option<Vec<f32>>,
    render: RenderFn,
    /// Whether the plugin reads input port 1 (so we can warn when a sidechain is wasted).
    sidechain: bool,
    /// The plugin itself, to hold the row against what it declares.
    #[cfg(test)]
    open: fn() -> Plugin,
}

type Plugin = PluginInstance<TH>;

/// A plugin and what it asks of its host.
fn instantiate(entry: &PluginEntry, id: &CStr, track: &str) -> Result<(Plugin, Arc<Asked>), String> {
    let host_info = HostInfo::new("sdsp-chain", "SuperDuperAI", "https://superduperai.co", "0.1").unwrap();
    let asked = Arc::new(Asked::default());
    let shared = TS(Arc::clone(&asked));
    let name = TrackName(track.to_owned());
    let plugin = Plugin::new(move |_| shared, move |_| name, entry, id, &host_info)
        .map_err(|e| format!("{id:?}: instantiate: {e}"))?;
    Ok((plugin, asked))
}

/// An instrument, from its factory state when it plays a preset. A new Kubyz
/// opens with the user's last edit and its presets write only part of that, so
/// the same config sounded different on every machine.
fn instantiate_instrument(
    entry: &PluginEntry, id: &CStr, motion: &InstrumentMotion,
) -> Result<(Plugin, Arc<Asked>), String> {
    const FACTORY: &str = "SUPERDUPER_KUBYZ_FACTORY";
    // The switch is the process's: one instrument opens at a time.
    static OPENING: Mutex<()> = Mutex::new(());
    let _one = OPENING.lock().unwrap_or_else(|e| e.into_inner());
    let kubyz = id.to_bytes() == b"co.superduperai.kubyz";
    let switch = kubyz && !motion.preset.is_empty() && std::env::var_os(FACTORY).is_none();
    if switch { std::env::set_var(FACTORY, "1"); }
    let opened = instantiate(entry, id, &motion.track);
    if switch { std::env::remove_var(FACTORY); }
    opened
}

fn param_event(events: &mut EventBuffer, id: u32, value: f64) {
    events.push(&ParamValueEvent::new(0, ClapId::new(id),
        Pckn::new(0u16, 0u16, 0u16, 0u32), value, Cookie::empty()));
}

/// The song's tempo and nothing else: a playing transport with a seconds timeline
/// would make the plugins read their bus key from whatever the live bus holds.
fn tempo(bpm: f64) -> TransportEvent {
    let (beat, second) = (BeatTime::from_float(0.0), SecondsTime::from_float(0.0));
    TransportEvent {
        header: EventHeader::new_core(0, EventFlags::empty()),
        flags: TransportFlags::HAS_TEMPO,
        song_pos_beats: beat, song_pos_seconds: second,
        tempo: bpm, tempo_inc: 0.0,
        loop_start_beats: beat, loop_end_beats: beat,
        loop_start_seconds: second, loop_end_seconds: second,
        bar_start: beat, bar_number: 0,
        time_signature_numerator: 4, time_signature_denominator: 4,
    }
}

/// The parameter that ties a plugin to the song's tempo (Wave's `Sync` is
/// oscillator sync and is not one).
const TEMPO_SYNC: &[(&str, &str)] = &[
    ("delay", "Time Sync"), ("reverb", "PD Sync"), ("filter", "LFO Sync"), ("formant", "Sync"),
    ("granular", "Sync"), ("wave", "LFO Sync"), ("kubyz", "M Sync"),
];

/// Whether a parameter ever holds a value that passes `test`: any of its
/// automation points, else its last setting, else its default.
fn ever<'a>(
    defs: &[ParamDef], name: &str, params: &ParamSet,
    points: impl Fn(u32) -> Option<&'a [(f32, f64)]>, test: impl Fn(f64) -> bool,
) -> bool {
    let Some(d) = defs.iter().find(|d| param_name(d) == name) else { return false };
    match points(d.id) {
        Some(points) => points.iter().any(|p| test(p.1)),
        None => test(params.iter().rev().find(|p| p.0 == d.id).map_or(d.default, |p| p.1)),
    }
}

/// The sync parameter of `key` that is on, if any.
fn tempo_synced<'a>(
    key: &str, defs: &[ParamDef], params: &ParamSet, points: impl Fn(u32) -> Option<&'a [(f32, f64)]>,
) -> Option<&'static str> {
    let (_, name) = TEMPO_SYNC.iter().find(|(plugin, _)| *plugin == key)?;
    ever(defs, name, params, points, |v| v >= 0.5).then_some(name)
}

fn warn_no_bpm(key: &str, name: &str) {
    eprintln!("  warning: {key}.{name} follows the tempo and the config sets no `bpm`: it plays at 120 BPM");
}

/// Settings go in before `activate()`: that is where a plugin designs its FIR,
/// loads its samples, sets its smoothers and fixes the latency it reports.
fn flush_params(plugin: &mut Plugin, values: &ParamSet) {
    let mut events = EventBuffer::new();
    for (id, v) in values {
        param_event(&mut events, *id, *v);
    }
    let mut replies = EventBuffer::new();
    let mut handle = plugin.inactive_plugin_handle().expect("flushed before activate");
    if let Some(ext) = handle.get_extension::<PluginParams>() {
        ext.flush(&mut handle, &InputEvents::from_buffer(&events), &mut OutputEvents::from_buffer(&mut replies));
    }
}

fn activate(plugin: &mut Plugin, id: &CStr, sr: f64) -> Result<StoppedPluginAudioProcessor<TH>, String> {
    let config = PluginAudioConfiguration { sample_rate: sr, min_frames_count: BLOCK, max_frames_count: BLOCK };
    plugin.activate(|_, _| (), config).map_err(|e| format!("{id:?}: activate: {e}"))
}

fn latency(plugin: &mut Plugin) -> usize {
    let mut handle = plugin.plugin_handle();
    handle.get_extension::<clack_extensions::latency::PluginLatency>()
        .map_or(0, |ext| ext.get(&mut handle) as usize)
}

/// Run `work` on an audio thread while this one stays the plugin's main thread.
/// `work` calls its argument between blocks: when the plugin has asked for its
/// main-thread callback, or `work` says it is due, the audio waits there until the
/// callback has run. What a plugin does in it lands on the same sample on any machine.
fn on_audio_thread<T: Send>(
    plugin: &mut Plugin, asked: &Asked, work: impl FnOnce(&dyn Fn(bool)) -> T + Send,
) -> T {
    let (ask, calls) = mpsc::channel::<()>();
    let (done, served) = mpsc::channel::<()>();
    std::thread::scope(|s| {
        let audio = s.spawn(move || {
            work(&|due| {
                if (asked.callback.swap(false, Ordering::AcqRel) || due) && ask.send(()).is_ok() {
                    let _ = served.recv();
                }
            })
        });
        for () in calls {
            plugin.call_on_main_thread_callback();
            let _ = done.send(());
        }
        audio.join().expect("audio thread")
    })
}

/// One block through the plugin. `inputs` are its stereo input ports in order:
/// the main one, then the sidechain key.
fn run_block(
    proc: &mut StartedPluginAudioProcessor<TH>, ports: &mut (AudioPorts, AudioPorts),
    inputs: &mut [[&mut [f32]; 2]], mut output: [&mut [f32]; 2], events: &EventBuffer, bpm: Option<f64>,
) {
    let input_audio = ports.0.with_input_buffers(inputs.iter_mut().map(|[l, r]| AudioPortBuffer {
        latency: 0,
        channels: AudioPortBufferType::f32_input_only(
            [InputChannel::variable(&mut **l), InputChannel::variable(&mut **r)].into_iter()),
    }));
    let mut output_audio = ports.1.with_output_buffers([AudioPortBuffer {
        latency: 0,
        channels: AudioPortBufferType::f32_output_only(output.iter_mut().map(|b| &mut **b)),
    }]);
    let mut replies = EventBuffer::new();
    proc.process(&input_audio, &mut output_audio, &InputEvents::from_buffer(events),
        &mut OutputEvents::from_buffer(&mut replies), None, bpm.map(tempo).as_ref()).expect("process");
}

fn stereo_ports() -> (AudioPorts, AudioPorts) {
    (AudioPorts::with_capacity(2, 2), AudioPorts::with_capacity(2, 1))
}

/// One effect stage over its whole input.
fn render_effect(
    entry: &PluginEntry, id: &CStr, defs: &[ParamDef], params: &ParamSet, auto: &AutoSet, io: StageIo<'_>,
) -> Result<Audio, String> {
    let (mut plugin, asked) = instantiate(entry, id, io.track)?;
    let moving = |t: f32| auto.iter().map(move |(id, points)| (*id, clamped(defs, *id, interp_at(points, t))));
    let mut opening = params.clone();
    opening.extend(moving(0.0));
    flush_params(&mut plugin, &opening);
    let (sr, frames, block) = (io.input.sr, io.input.frames(), BLOCK as usize);
    let stopped = activate(&mut plugin, id, sr)?;
    // A plugin that looks ahead (LinEq, Denoise) reports its delay; feed that
    // many extra samples and drop as many from the front, so a stage's output
    // lines up with its input as it does in a DAW with delay compensation.
    let lat = latency(&mut plugin);
    // Round UP: dropping the final partial block would silently shorten every
    // render by up to BLOCK-1 samples.
    let padded = (frames + lat).div_ceil(block) * block;
    let mut inputs = vec![io.input.clone()];
    inputs.extend(io.sidechain.cloned());
    for a in &mut inputs {
        a.resize(padded);
    }
    // A plugin takes its key port as routed from the first non-zero sample, and
    // keys off its own input until then. The routing is known here, so say it at
    // sample 0: -180 dBFS opens the port and moves no detector.
    if let Some(first) = inputs.get_mut(1).and_then(|key| key.l.first_mut()).filter(|x| **x == 0.0) {
        *first = 1e-9;
    }
    let mut out = Audio::silence(padded, sr);
    let (stopped, mut out) = on_audio_thread(&mut plugin, &asked, move |serve_callback| {
        let mut proc = stopped.start_processing().expect("start_processing");
        let mut ports = stereo_ports();
        for start in (0..padded).step_by(block) {
            let end = start + block;
            // One automation event per automated param per block. A block is
            // 5.3 ms at 48 kHz: finer than a DAW's own automation grid, and
            // enough for Freeze to land on the beat you asked for.
            let mut events = EventBuffer::new();
            // Granular takes the tempo from an event, the others from the transport.
            if let Some(bpm) = io.bpm.filter(|_| start == 0) {
                events.push(&tempo(bpm));
            }
            for (id, v) in moving(start as f32 / sr as f32) {
                param_event(&mut events, id, v);
            }
            let mut bufs: Vec<_> = inputs.iter_mut()
                .map(|a| [&mut a.l[start..end], &mut a.r[start..end]]).collect();
            run_block(&mut proc, &mut ports, &mut bufs, [&mut out.l[start..end], &mut out.r[start..end]], &events, io.bpm);
            serve_callback(false);
        }
        (proc.stop_processing(), out)
    });
    let moved = asked.restart.load(Ordering::Acquire) || latency(&mut plugin) != lat;
    plugin.deactivate(stopped);
    if moved {
        return Err(format!(
            "{id:?}: its latency moved during the render (it began at {lat} samples), so the part would \
             slide against the rest of the mix. Set the parameter that moves it (compressor: Lookahead, \
             Ceiling, OS) once in `params` instead of automating it"
        ));
    }
    out.l.drain(..lat);
    out.r.drain(..lat);
    out.resize(frames);
    Ok(out)
}

/// The factory preset, through `clap.preset-load/2` (the Preset param is a
/// label; a param event recalls nothing). Ambient has no such extension: its
/// patch goes in as parameters.
fn recall_preset(plugin: &mut Plugin, id: &CStr, motion: &InstrumentMotion, index: Option<usize>) -> Result<(), String> {
    let Some(index) = index.filter(|_| !motion.ambient) else { return Ok(()) };
    let key = CString::new(index.to_string()).unwrap();
    let mut handle = plugin.plugin_handle();
    let loaded = handle
        .get_extension::<superduper_dsp_sdk::preset_load::PluginPresetLoad>()
        .is_some_and(|ext| load_plugin_preset(&mut handle, &ext, &key));
    loaded.then_some(()).ok_or_else(|| format!("{id:?}: preset {index} did not load (no clap.preset-load or unknown index)"))
}

/// Text values go through the plugin's own parser (pack names, key names); an
/// unknown text is an error, not a silent default.
fn parse_texts(plugin: &mut Plugin, id: &CStr, texts: &TextParams) -> Result<ParamSet, String> {
    let mut handle = plugin.plugin_handle();
    let ext = handle.get_extension::<PluginParams>().ok_or_else(|| format!("{id:?}: no params extension"))?;
    texts.iter().map(|(param, text)| {
        let c = CString::new(text.as_str()).unwrap_or_default();
        ext.text_to_value(&mut handle, ClapId::new(*param), &c).map(|v| (*param, v))
            .ok_or_else(|| format!("{id:?}: param {param} does not understand \"{text}\""))
    }).collect()
}

/// One instrument track: its notes, `frames` long. `n_in` is how many audio
/// input ports it declares (fed silence).
#[allow(clippy::too_many_arguments)]
fn render_instrument(
    entry: &PluginEntry, id: &CStr, n_in: usize, params: &ParamSet, texts: &TextParams,
    motion: &InstrumentMotion, notes: &[NoteEv], frames: usize, sr: f64,
) -> Result<Audio, String> {
    let (mut plugin, asked) = instantiate_instrument(entry, id, motion)?;
    let mut params = params.clone();
    params.extend(parse_texts(&mut plugin, id, texts)?);
    let block = BLOCK as usize;
    let n_blocks = frames.div_ceil(block);
    let time = |blk: usize| (blk * block) as f32 / sr as f32;
    // What a preset index means as parameters: Ambient's patch, then the user's
    // own values, which win over any preset.
    let settings = |index: Option<usize>| -> ParamSet {
        let patch = index.filter(|_| motion.ambient).map(|i| &superduper_ambient::presets::PRESETS[i]);
        patch.into_iter()
            .flat_map(|p| superduper_ambient::PARAMS.iter().zip(p.values).map(|(d, v)| (d.id, v as f64)))
            .chain(params.iter().copied())
            .collect()
    };
    // Piano hears of its next pack one block early: the callback between the two
    // blocks loads it, so it plays from the block the curve names.
    let is_pack = |d: &ParamDef| piano::is(id) && d.id == piano::INSTRUMENT;
    let value = |d: &ParamDef, points: &[(f32, f64)], blk: usize| interp_at(points, time(blk)).clamp(d.min, d.max);
    let told = |d: &ParamDef, blk: usize| if is_pack(d) { (blk + 1).min(n_blocks.saturating_sub(1)) } else { blk };
    let curves = |blk: usize| motion.curves.iter().map(move |(d, points)| (d.id, value(d, points, told(d, blk))));
    // The pack that plays in a block.
    let pack = |blk: usize| motion.curves.iter().find(|(d, _)| is_pack(d)).map(|(d, points)| piano::index(value(d, points, blk)));

    // The preset first, so explicit params win.
    recall_preset(&mut plugin, id, motion, motion.index(0.0))?;
    let mut opening = settings(motion.index(0.0));
    let start: ParamSet = opening.iter().copied()
        .chain(motion.curves.iter().map(|(d, points)| (d.id, value(d, points, 0)))).collect();
    let first_pack = if piano::is(id) {
        Some(piano::open(&mut plugin, &start, (0..n_blocks).filter_map(pack))?)
    } else {
        None
    };
    flush_params(&mut plugin, &start);
    let mut stopped = activate(&mut plugin, id, sr)?;

    // Setup pass: one block carries every param, then the main-thread callback
    // finishes what the audio thread may not do itself (Drum's kit, Sampler's
    // file). The render pass sends the user params again.
    let silence = vec![[vec![0.0f32; block], vec![0.0f32; block]]; n_in];
    stopped = on_audio_thread(&mut plugin, &asked, |_| {
        let mut proc = stopped.start_processing().expect("start_processing");
        let mut events = EventBuffer::new();
        for (id, v) in &start {
            param_event(&mut events, *id, *v);
        }
        let mut input = silence.clone();
        let mut bufs: Vec<_> = input.iter_mut().map(|[l, r]| [&mut l[..], &mut r[..]]).collect();
        let (mut l, mut r) = (vec![0.0; block], vec![0.0; block]);
        run_block(&mut proc, &mut stereo_ports(), &mut bufs, [&mut l, &mut r], &events, motion.bpm);
        proc.stop_processing()
    });
    plugin.call_on_main_thread_callback();
    drop(first_pack); // the plugin holds its samples now

    let mut out = Audio::silence(n_blocks * block, sr);
    // Stop only at a selector change. Recall on the host thread with the same
    // activated instance so held voices and tails survive.
    let mut first = 0;
    while first < n_blocks {
        let index = motion.index(time(first));
        let limit = if motion.preset.len() <= 1 {
            n_blocks
        } else {
            (first + 1..n_blocks).find(|&b| motion.index(time(b)) != index).unwrap_or(n_blocks)
        };
        if first != 0 {
            recall_preset(&mut plugin, id, motion, index)?;
            opening = settings(index);
        }
        let (opening, out) = (&opening, &mut out);
        stopped = on_audio_thread(&mut plugin, &asked, |serve_callback| {
            let mut proc = stopped.start_processing().expect("start_processing");
            let mut ports = stereo_ports();
            for blk in first..limit {
                let (start, end) = (blk * block, (blk + 1) * block);
                let mut events = EventBuffer::new();
                if blk == first {
                    for (id, v) in opening {
                        param_event(&mut events, *id, *v);
                    }
                }
                for (id, v) in curves(blk) {
                    param_event(&mut events, id, v);
                }
                push_notes(&mut events, notes, start, end);
                let mut input = silence.clone();
                let mut bufs: Vec<_> = input.iter_mut().map(|[l, r]| [&mut l[..], &mut r[..]]).collect();
                run_block(&mut proc, &mut ports, &mut bufs, [&mut out.l[start..end], &mut out.r[start..end]], &events, motion.bpm);
                serve_callback(blk + 1 < n_blocks && pack(blk + 1) != pack(blk));
            }
            proc.stop_processing()
        });
        first = limit;
    }
    plugin.deactivate(stopped);
    out.resize(frames);
    Ok(out)
}

/// The note events that fall in `start..end`, in time order as CLAP wants them.
fn push_notes(events: &mut EventBuffer, notes: &[NoteEv], start: usize, end: usize) {
    let mut timed: Vec<(u32, usize, bool)> = Vec::new();
    for (i, n) in notes.iter().enumerate() {
        if n.on >= start && n.on < end {
            timed.push(((n.on - start) as u32, i, true));
        }
        if n.off >= start && n.off < end {
            timed.push(((n.off - start) as u32, i, false));
        }
    }
    // At one instant the ends come first, or a key's end would cut the note that follows it.
    timed.sort_by_key(|e| (e.0, e.2));
    for (off, i, is_on) in timed {
        let pckn = Pckn::new(0u16, 0u16, notes[i].key, 0u32);
        if is_on {
            events.push(&NoteOnEvent::new(off, pckn, notes[i].vel));
        } else {
            events.push(&NoteOffEvent::new(off, pckn, 1.0));
        }
    }
}

macro_rules! impl_instrument {
    ($fn_name:ident, $plugin_ty:path, $bundle_id:literal, $entry_path:literal, $n_in:expr) => {
        fn $fn_name(params: &ParamSet, texts: &TextParams, motion: &InstrumentMotion,
                    notes: &[NoteEv], frames: usize, sr: f64) -> Result<Audio, String> {
            let entry = PluginEntry::load_from_clack::<SinglePluginEntry<$plugin_ty>>(concat_cstr!($entry_path))
                .expect("plugin entry");
            render_instrument(&entry, concat_cstr!($bundle_id), $n_in, params, texts, motion, notes, frames, sr)
        }
    };
}

/// `&'static CStr` from a literal — the `c"…"` macro's lifetime doesn't satisfy
/// the clack-host APIs.
macro_rules! concat_cstr {
    ($($lit:literal)+) => {{
        // SAFETY: the literals are ASCII and we append the NUL ourselves.
        unsafe { CStr::from_bytes_with_nul_unchecked(concat!($($lit,)+ "\0").as_bytes()) }
    }};
}

impl_instrument!(inst_wave,    superduper_wave::SuperDuperWave,       "co.superduperai.wave",    "/sdsp-chain/iwav", 0);
impl_instrument!(inst_kubyz,   superduper_kubyz::SuperDuperKubyz,     "co.superduperai.kubyz",   "/sdsp-chain/ikub", 0);
impl_instrument!(inst_pad,     superduper_pad::SuperDuperPad,         "co.superduperai.pad",     "/sdsp-chain/ipad", 0);
impl_instrument!(inst_drum,    superduper_drum::SuperDuperDrum,       "co.superduperai.drum",    "/sdsp-chain/idrm", 0);
impl_instrument!(inst_sampler, superduper_sampler::SuperDuperSampler, "co.superduperai.sampler", "/sdsp-chain/ismp", 0);
impl_instrument!(inst_ambient, superduper_ambient::SuperDuperAmbient, "co.superduperai.ambient", "/sdsp-chain/iamb", 0);
// Wind declares one in-place stereo pair (Overlay mode reads it) — feed silence.
impl_instrument!(inst_piano,   superduper_piano::SuperDuperPiano,     "co.superduperai.piano",   "/sdsp-chain/ipno", 0);
impl_instrument!(inst_wind,    superduper_wind::SuperDuperWind,       "co.superduperai.wind",    "/sdsp-chain/iwnd", 1);

/// A registry row: the effect's crate and type, and whether it reads input port 1.
macro_rules! effect {
    ($key:literal, $krate:ident, $ty:ident, $sidechain:literal) => {
        effect!($key, $krate, $ty, $sidechain, |p| p.values.to_vec())
    };
    ($key:literal, $krate:ident, $ty:ident, $sidechain:literal, $values:expr) => {
        PluginSpec {
            key: $key,
            params: $krate::PARAMS,
            presets: || $krate::presets::PRESETS.iter().map(|p| p.name).collect(),
            preset_values: |i| $krate::presets::PRESETS.get(i).map($values),
            render: |params, auto, io| {
                let entry = PluginEntry::load_from_clack::<SinglePluginEntry<$krate::$ty>>(concat_cstr!("/sdsp-chain/" $key))
                    .expect("plugin entry");
                render_effect(&entry, concat_cstr!("co.superduperai." $key), $krate::PARAMS, params, auto, io)
            },
            sidechain: $sidechain,
            #[cfg(test)]
            open: || {
                let entry = PluginEntry::load_from_clack::<SinglePluginEntry<$krate::$ty>>(concat_cstr!("/sdsp-chain/" $key))
                    .expect("plugin entry");
                instantiate(&entry, concat_cstr!("co.superduperai." $key), "").unwrap().0
            },
        }
    };
}

fn registry() -> &'static [PluginSpec] {
    &[
        effect!("eq",         superduper_eq,          SuperDuperEq,         false),
        effect!("lineq",      superduper_lineq,       SuperDuperLinEq,      false),
        effect!("compressor", superduper_compressor,  SuperDuperCompressor, true),
        // Saturator declares a second input that its DSP never reads.
        effect!("saturator",  superduper_saturator,   SuperDuperSaturator,  false),
        effect!("limiter",    superduper_limiter,     SuperDuperLimiter,    false),
        effect!("midside",    superduper_midside,     SuperDuperMidSide,    false),
        effect!("vocal",      superduper_vocal,       SuperDuperVocal,      true),
        effect!("filter",     superduper_filter,      SuperDuperFilter,     false),
        effect!("reverb",     superduper_reverb,      SuperDuperReverb,     true),
        effect!("supermass",  superduper_supermass,   SuperDuperSupermass,  true),
        effect!("delay",      superduper_delay,       SuperDuperDelay,      true),
        effect!("chorus",     superduper_chorus,      SuperDuperChorus,     false, |p| p.default_values().to_vec()),
        effect!("formant",    superduper_formant,     SuperDuperFormant,    true),
        effect!("granular",   superduper_granular,    SuperDuperGranular,   false),
        effect!("stretch",    superduper_stretch,     SuperDuperStretch,    false),
        // Pitch/Tune matter here because two takes can only be merged musically
        // once they share a fundamental; Vocoder's sidechain is its Carrier.
        effect!("pitch",      superduper_pitch,       SuperDuperPitch,      false),
        effect!("tune",       superduper_tune,        SuperDuperTune,       true),
        effect!("vocoder",    superduper_vocoder,     SuperDuperVocoder,    true),
        effect!("harmonic",   superduper_harmonic,    SuperDuperHarmonic,   false),
        effect!("wind",       superduper_wind,        SuperDuperWind,       false),
        effect!("soothe",     superduper_soothe,      SuperDuperSoothe,     false),
        effect!("space",      superduper_space,       SuperDuperSpace,      false),
        effect!("multiband",  superduper_multiband,   SuperDuperMultiband,  false),
        // Morph's sidechain is the target timbre; Double is a vocal doubler.
        effect!("morph",      superduper_morph,       SuperDuperMorph,      true),
        effect!("double",     superduper_double,      SuperDuperDouble,     false),
        // Learn offline = automate it: `automate = { Learn = [[0.0, 1.0], [1.5, 1.0], [1.51, 0.0]] }`
        // learns the first 1.5 s (noise only) and freezes that profile for the rest.
        effect!("denoise",    superduper_denoise,     SuperDuperDenoise,    false),
    ]
}

/// A playable instrument: `[[track]] instrument = "<key>"` + `notes` renders it
/// headlessly — the note events go down the same per-block event path the
/// automation already uses. Introspection (`--params`/`--presets`) reads the
/// same tables.
struct InstrumentSpec {
    key: &'static str,
    params: &'static [ParamDef],
    presets: fn() -> Vec<&'static str>,
    render: InstRenderFn,
}

// Ambient has factory patches but no CLAP selector or preset-load extension.
const AMBIENT_PRESET: u32 = u32::MAX;

impl InstrumentSpec {
    fn param(&self, key: &str) -> Result<u32, String> {
        if self.key == "ambient" && key.eq_ignore_ascii_case("Preset") {
            return Ok(AMBIENT_PRESET);
        }
        resolve_param_in(self.key, self.params, key)
    }
}

#[derive(Default)]
struct InstrumentMotion {
    track: String,
    preset: Vec<(f32, f64)>,
    last_index: usize,
    ambient: bool,
    /// The song's tempo, for a synced LFO.
    bpm: Option<f64>,
    curves: Vec<(&'static ParamDef, Vec<(f32, f64)>)>,
}

impl InstrumentMotion {
    fn resolve(spec: &InstrumentSpec, fixed: Option<f64>, params: &mut ParamSet,
               table: &toml::Table) -> Result<Self, String> {
        let mut curves = automation(spec.key, table, spec.params, |k| spec.param(k))?;
        let selector = spec.param("Preset").ok();
        if fixed.is_some() && selector.is_none() {
            return Err(format!("{} has no Preset param", spec.key));
        }
        let mut preset = fixed.map(|v| vec![(0., v)]).unwrap_or_default();
        params.retain(|&(id, value)| {
            if Some(id) != selector { return true; }
            preset = vec![(0., value)];
            false
        });
        if let Some(i) = curves.iter().position(|(id, _)| Some(*id) == selector) {
            preset = curves.remove(i).1;
        }
        Ok(Self {
            track: String::new(),
            last_index: if preset.is_empty() { 0 } else { (spec.presets)().len().saturating_sub(1) },
            ambient: spec.key == "ambient",
            bpm: None,
            preset,
            curves: curves.into_iter().map(|(id, points)| {
                let def = spec.params.iter().find(|d| d.id == id).expect("resolved param");
                (def, points)
            }).collect(),
        })
    }

    fn index(&self, t: f32) -> Option<usize> {
        (!self.preset.is_empty()).then(|| (interp_at(&self.preset, t).round() as usize).min(self.last_index))
    }
}

fn instruments() -> Vec<InstrumentSpec> {
    vec![
        InstrumentSpec { key: "wave",  params: superduper_wave::PARAMS,
                         presets: || superduper_wave::presets::PRESETS.iter().map(|p| p.name).collect(),
                         render: inst_wave },
        InstrumentSpec { key: "kubyz", params: superduper_kubyz::PARAMS,
                         presets: || superduper_kubyz::presets::presets().iter().map(|p| p.name).collect(),
                         render: inst_kubyz },
        InstrumentSpec { key: "pad",   params: superduper_pad::PARAMS,
                         presets: || superduper_pad::presets::PRESETS.iter().map(|p| p.name).collect(),
                         render: inst_pad },
        InstrumentSpec { key: "drum",  params: superduper_drum::PARAMS,
                         presets: || superduper_drum::presets::PRESETS.iter().map(|p| p.name).collect(),
                         render: inst_drum },
        // The sampler scans its bank at instantiation and decodes the `Sample`
        // slot on the main-thread callback — both happen inside the render's
        // setup pass, so it plays headlessly too.
        InstrumentSpec { key: "sampler", params: superduper_sampler::PARAMS,
                         presets: || superduper_sampler::presets::PRESETS.iter().map(|p| p.name).collect(),
                         render: inst_sampler },
        // Autonomous drone — ignores notes, needs `duration_s` on the track.
        InstrumentSpec { key: "ambient", params: superduper_ambient::PARAMS,
                         presets: || superduper_ambient::presets::PRESETS.iter().map(|p| p.name).collect(),
                         render: inst_ambient },
        // SFZ multisample player (packs under ~/Music/SFZ, Salamander Grand by
        // default). No factory presets: `--presets piano` lists the packs, and
        // `params = { Instrument = <index> }` picks one.
        InstrumentSpec { key: "piano", params: superduper_piano::PARAMS,
                         presets: piano::packs,
                         render: inst_piano },
        // Wind is also a registry effect (Overlay mode); as an instrument it
        // plays its 8-voice poly engine.
        InstrumentSpec { key: "wind",  params: superduper_wind::PARAMS,
                         presets: || superduper_wind::presets::PRESETS.iter().map(|p| p.name).collect(),
                         render: inst_wind },
    ]
}

/// resolve_param over a bare table (instruments aren't PluginSpecs).
fn resolve_param_in(label: &str, table: &'static [ParamDef], key: &str) -> Result<u32, String> {
    if let Some(d) = table.iter().find(|d| param_name(d).eq_ignore_ascii_case(key)) {
        return Ok(d.id);
    }
    if let Ok(id) = key.parse::<u32>() {
        if table.iter().any(|d| d.id == id) {
            return Ok(id);
        }
        return Err(format!("'{label}' has no param id {id} (it has {})", table.len()));
    }
    let names: Vec<&str> = table.iter().map(param_name).collect();
    Err(format!("'{label}' has no param named '{key}'. Params: {}", names.join(", ")))
}

/// Params + presets for anything we know about, effect or instrument.
fn tables_for(key: &str) -> Result<(&'static [ParamDef], Vec<&'static str>), String> {
    if let Some(s) = registry().iter().find(|s| s.key == key) {
        return Ok((s.params, (s.presets)()));
    }
    if let Some(i) = instruments().into_iter().find(|i| i.key == key) {
        return Ok((i.params, (i.presets)()));
    }
    let mut keys: Vec<&str> = registry().iter().map(|s| s.key).collect();
    keys.extend(instruments().iter().map(|i| i.key));
    Err(format!("unknown plugin '{key}'. Available: {}", keys.join(", ")))
}

fn spec_for(key: &str) -> Result<&'static PluginSpec, String> {
    registry().iter().find(|s| s.key == key).ok_or_else(|| {
        let keys: Vec<&str> = registry().iter().map(|s| s.key).collect();
        format!("unknown plugin '{key}'. Available: {}", keys.join(", "))
    })
}

fn param_name(d: &ParamDef) -> &str {
    std::str::from_utf8(d.name).unwrap_or("?")
}

/// Resolve a config key to a param id: either the parameter's name
/// (case-insensitive) or its numeric id. An unknown key is an error rather than
/// a silent no-op — a typo'd knob that quietly does nothing is worse than a
/// failed render.
fn resolve_param(spec: &PluginSpec, key: &str) -> Result<u32, String> {
    resolve_param_in(spec.key, spec.params, key)
}

/// `v` held to the parameter's declared range, with a warning when that changes
/// it: the plugins store what they are sent, so nobody else clamps it.
fn in_range(label: &str, defs: &[ParamDef], id: u32, v: f64) -> Result<f64, String> {
    if !v.is_finite() {
        return Err(format!("{label}: parameter {id} is {v}, not a number it can hold"));
    }
    if let Some(d) = defs.iter().find(|d| d.id == id) {
        if v < d.min || v > d.max {
            eprintln!(
                "  warning: {}.{} = {v} is outside {}..{} and is clamped",
                label,
                param_name(d),
                d.min,
                d.max
            );
        }
    }
    Ok(clamped(defs, id, v))
}

fn clamped(defs: &[ParamDef], id: u32, v: f64) -> f64 {
    defs.iter().find(|d| d.id == id).map_or(v, |d| v.clamp(d.min, d.max))
}

/// Value of a breakpoint list at time `t` (seconds), linearly interpolated,
/// clamped at both ends.
fn interp_at(points: &[(f32, f64)], t: f32) -> f64 {
    match points.first() {
        None => 0.0,
        Some(&(t0, v0)) if t <= t0 => v0,
        _ => {
            let last = points[points.len() - 1];
            if t >= last.0 {
                return last.1;
            }
            for w in points.windows(2) {
                let (ta, va) = w[0];
                let (tb, vb) = w[1];
                if t >= ta && t <= tb {
                    let f = if (tb - ta).abs() < 1e-9 {
                        0.0
                    } else {
                        ((t - ta) / (tb - ta)) as f64
                    };
                    return va + (vb - va) * f;
                }
            }
            last.1
        }
    }
}

/// `[[start_s, dur_s, midi, velocity?], …]` → (start, dur, key, CLAP vel 0..1).
/// Velocity is MIDI 0..127, default 100.
fn parse_notes(raw: &[toml::Value], label: &str) -> Result<Vec<(f64, f64, u16, f64)>, String> {
    let num = |x: &toml::Value| x.as_float().or_else(|| x.as_integer().map(|i| i as f64));
    let mut out = Vec::new();
    for (i, item) in raw.iter().enumerate() {
        let row = item.as_array().ok_or_else(|| {
            format!("track '{label}': notes[{i}] must be [start_s, dur_s, midi, velocity?]")
        })?;
        if row.len() < 3 || row.len() > 4 {
            return Err(format!(
                "track '{label}': notes[{i}] has {} values, expected 3 or 4",
                row.len()
            ));
        }
        let vals: Option<Vec<f64>> = row.iter().map(num).collect();
        let vals = vals.ok_or_else(|| {
            format!("track '{label}': notes[{i}] values must be numbers")
        })?;
        let (start, dur, midi) = (vals[0], vals[1], vals[2]);
        let vel = vals.get(3).copied().unwrap_or(100.0);
        if !(0.0..=127.0).contains(&midi) || midi.fract() != 0.0 {
            return Err(format!(
                "track '{label}': notes[{i}] midi note {midi} must be an integer 0..127"
            ));
        }
        if !(start >= 0.0 && dur > 0.0 && (start + dur).is_finite()) {
            return Err(format!(
                "track '{label}': notes[{i}] needs start ≥ 0 and dur > 0 (got {start}, {dur})"
            ));
        }
        out.push((start, dur, midi as u16, (vel / 127.0).clamp(0.0, 1.0)));
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    Ok(out)
}

// ===========================================================================
// Config
// ===========================================================================

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    /// Output path; the CLI argument wins if both are given.
    #[serde(default)]
    out: Option<String>,
    /// Extra silence appended to every input so reverbs, pads and frozen clouds
    /// ring out instead of being cut at the last input sample.
    #[serde(default)]
    tail_s: f64,
    /// The song's tempo, for every parameter that syncs to it. Without it they
    /// run at 120 BPM.
    #[serde(default)]
    bpm: Option<f64>,
    /// Render rate when NO track reads a WAV (instrument-only configs).
    /// With any WAV in the mix, the WAV's rate wins. Default 48000.
    #[serde(default)]
    sample_rate: Option<f64>,
    /// Default sidechain key for every sidechain-capable stage.
    #[serde(default)]
    sidechain: Option<String>,
    /// Single-chain form: stages applied to the CLI input.
    #[serde(default)]
    stage: Vec<StageCfg>,
    /// Multi-track form: each track has its own input and chain, then they're
    /// summed.
    #[serde(default)]
    track: Vec<TrackCfg>,
    /// Stages applied to the summed mix.
    #[serde(default)]
    master: Vec<StageCfg>,
    #[serde(default, rename = "studio")] _studio: toml::Table, // SuperDuper Studio's own notes: accepted, not read
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrackCfg {
    /// Duck this track off another one — `duck_from = "kick"`.
    ///
    /// Appends a compressor at the end of the chain keyed off that track's
    /// finished render. This is the single most load-bearing move in a mix
    /// with both a kick and a bass: they share 40-120 Hz, they sum, and the
    /// limiter eats the result. Ducking the bass 3-6 dB for ~90 ms gives the
    /// kick its own moment and hands back the headroom.
    duck_from: Option<String>,
    /// How hard to duck, in dB of gain reduction (1..24), the same for any key
    /// above about -20 dBFS. Default 5.
    duck_db: Option<f64>,
    /// How long to stay down, in ms. Default 90 — recovered before the next
    /// beat at anything from 100 to 150 BPM.
    duck_release_ms: Option<f64>,
    #[serde(default)]
    name: Option<String>,
    /// WAV for this track; omitted means the CLI input.
    #[serde(default)]
    input: Option<String>,
    /// Play a bundled instrument instead of reading a WAV: wave / kubyz / pad /
    /// drum / sampler / ambient / wind. Mutually exclusive with `input`.
    #[serde(default)]
    instrument: Option<String>,
    /// Factory preset INDEX for the instrument (see `--presets <key>`).
    #[serde(default)]
    preset: Option<f64>,
    /// Notes: `[[start_s, dur_s, midi_note, velocity], …]` — velocity 0..127,
    /// optional (default 100). Ambient ignores notes.
    #[serde(default)]
    notes: Vec<toml::Value>,
    /// Instrument params, by name in real units — same rules as a stage's.
    #[serde(default)]
    params: toml::Table,
    #[serde(default)]
    automate: toml::Table,
    /// Track length in seconds. Required for ambient (it has no notes to
    /// derive one from); for other instruments it extends past the last note.
    #[serde(default)]
    duration_s: Option<f64>,
    #[serde(default)]
    sidechain: Option<String>,
    #[serde(default)]
    gain_db: Option<f64>,
    /// Stereo placement, −1 (left) … +1 (right). Equal-power, so panning a part
    /// off-centre doesn't change how loud it seems.
    #[serde(default)]
    pan: Option<f64>,
    /// Time-varying track gain in dB: `[[seconds, dB], …]`.
    #[serde(default)]
    gain_automate: Vec<[f64; 2]>,
    #[serde(default)]
    mute: bool,
    #[serde(default)]
    stage: Vec<StageCfg>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StageCfg {
    #[serde(default, rename = "name")] _name: Option<String>, // a label; Studio finds its trim stage by it
    plugin: String,
    /// Factory preset INDEX (see `--presets <plugin>`); `params` win over it.
    #[serde(default)]
    preset: Option<f64>,
    #[serde(default)]
    params: toml::Table,
    /// `automate = { Mix = [[0.0, 0.0], [4.0, 1.0]] }`
    #[serde(default)]
    automate: toml::Table,
    /// Per-stage sidechain. `""` means "no sidechain for this stage".
    #[serde(default)]
    sidechain: Option<String>,
}

/// A stage with everything resolved against the plugin's param table.
struct ResolvedStage {
    spec: &'static PluginSpec,
    params: ParamSet,
    auto: AutoSet,
    sidechain: Option<String>,
}

impl ResolvedStage {
    /// The automation of one parameter, if it has any.
    fn points(&self, id: u32) -> Option<&[(f32, f64)]> {
        self.auto.iter().find(|a| a.0 == id).map(|a| a.1.as_slice())
    }
}

fn automation_point(label: &str, key: &str, item: &toml::Value) -> Result<(f64, f64), String> {
    let Some([time, value]) = item.as_array().map(Vec::as_slice) else {
        return Err(format!("{label}.automate.{key}: each entry must be [seconds, value]"));
    };
    let number = |x: &toml::Value| x.as_float().or_else(|| x.as_integer().map(|i| i as f64));
    number(time).zip(number(value))
        .ok_or_else(|| format!("{label}.automate.{key}: seconds and value must be numbers"))
}

fn automation(label: &str, table: &toml::Table,
    defs: &[ParamDef], resolve: impl Fn(&str) -> Result<u32, String>,
) -> Result<AutoSet, String> {
    let mut auto = AutoSet::new();
    for (key, val) in table.iter() {
        let id = resolve(key)?;
        if auto.iter().any(|curve| curve.0 == id) {
            return Err(format!("{label}.automate.{key}: this parameter already has a curve (names ignore case)"));
        }
        let list = val
            .as_array()
            .ok_or_else(|| format!("{}.automate.{key}: expected [[seconds, value], …]", label))?;
        let mut points = Vec::new();
        for item in list {
            let (t, v) = automation_point(label, key, item)?;
            // The line between two points is clamped as it plays, so a ramp that
            // overshoots reaches the limit where it would have crossed it.
            in_range(label, defs, id, v)?;
            if !t.is_finite() {
                return Err(format!("{label}.automate.{key}: {t} is not a time"));
            }
            points.push((t as f32, v));
        }
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !points.is_empty() {
            auto.push((id, points));
        }
    }
    Ok(auto)
}

/// A stage's factory preset as plain parameter values.
fn preset_params(spec: &PluginSpec, index: f64) -> Result<ParamSet, String> {
    let values = (index >= 0.0 && index.fract() == 0.0).then(|| (spec.preset_values)(index as usize)).flatten()
        .ok_or_else(|| format!("{0}.preset = {index}: no such preset, see `--presets {0}`", spec.key))?;
    spec.params.iter().zip(values).filter(|(d, _)| param_name(d) != "Preset")
        .map(|(d, v)| Ok((d.id, in_range(spec.key, spec.params, d.id, v as f64)?))).collect()
}

fn resolve_stage(cfg: &StageCfg) -> Result<ResolvedStage, String> {
    let spec = spec_for(&cfg.plugin)?;
    // In order, the last word wins: the preset, then the stage's own params.
    let mut params = cfg.preset.map_or(Ok(ParamSet::new()), |index| preset_params(spec, index))?;
    // the chain renders stereo: Space defaults to its Stereo layout here, not 7.1
    if spec.key == "space" {
        params.push((0, 0.0));
    }
    let label = spec.params.iter().find(|d| param_name(d) == "Preset").map(|d| d.id);
    let named = cfg.params.keys().chain(cfg.automate.keys());
    if named.map(|k| resolve_param(spec, k)).any(|id| id.ok().is_some_and(|id| Some(id) == label)) {
        return Err(format!(
            "{}: the `Preset` parameter only names a preset and changes no sound; write `preset = <index>` \
             on the stage itself (see `--presets {}`)", spec.key, spec.key
        ));
    }
    for (key, val) in cfg.params.iter() {
        let v = val
            .as_float()
            .or_else(|| val.as_integer().map(|i| i as f64))
            .or_else(|| val.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
            .ok_or_else(|| format!("{}.{key}: expected a number", cfg.plugin))?;
        let id = resolve_param(spec, key)?;
        params.push((id, in_range(spec.key, spec.params, id, v)?));
    }
    let auto = automation(&cfg.plugin, &cfg.automate, spec.params, |k| resolve_param(spec, k))?;
    // Every move of its curve is a new FIR, swapped in with a step in the sound.
    if spec.key == "lineq" && !auto.is_empty() {
        return Err("lineq.automate: LinEq cannot move while it plays; set it in `params`, or automate `eq`".into());
    }
    Ok(ResolvedStage { spec, params, auto, sidechain: cfg.sidechain.clone() })
}

// ===========================================================================
// Measurement
// ===========================================================================

/// Integrated LUFS and true peak in dBTP for the rendered stereo signal.
pub fn levels(a: &Audio) -> (f32, f32) {
    let mut meter = LoudnessMeter::new(a.sr as f32);
    let mut tp = TruePeakDetector::new();
    for (l, r) in a.l.iter().zip(a.r.iter()) {
        meter.process_stereo(*l, *r);
        tp.process_stereo(*l, *r);
    }
    (meter.integrated_lufs(), tp.finish())
}

fn measure(label: &str, a: &Audio) {
    let (integrated, tp_db) = levels(a);
    let n = (a.l.len() + a.r.len()).max(1) as f32;
    let sum_sq: f32 =
        a.l.iter().map(|x| x * x).sum::<f32>() + a.r.iter().map(|x| x * x).sum::<f32>();
    let rms = (sum_sq / n).sqrt();
    let tp_disp = if tp_db.is_finite() { format!("{tp_db:>6.1}") } else { "  -inf".into() };
    println!(
        "  [{label:>22}]  LUFS-I {:>7.2}   TP {tp_disp} dBTP   RMS {rms:.4}",
        integrated
    );
}

pub fn cli() {
    if let Err(e) = real_main() {
        eprintln!("sdsp-chain: {e}");
        // `verify` answers with its exit code (0 KEEP, 1 UNDO, 2 UNKNOWN): a
        // question it could not take must not read as one of the answers.
        let verify = std::env::args().nth(1).is_some_and(|a| a == "verify");
        if verify { eprintln!("sdsp-chain verify: no verdict (exit 3)"); }
        std::process::exit(if verify { 3 } else { 1 });
    }
}

fn real_main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let subcommand = |usage: &str, run: fn(&[String]) -> Result<(), String>| {
        if args.len() != 2 || !matches!(args[1].as_str(), "-h" | "--help") { return run(&args[1..]); }
        println!("{usage}");
        Ok(())
    };
    match args.first().map(|s| s.as_str()) {
        None | Some("-h") | Some("--help") => {
            println!("Usage:\n  sdsp-chain <config.toml> [<input.wav> <output.wav>]");
            println!("  sdsp-chain --version | --list | --params <plugin> | --presets <plugin>");
            println!("  sdsp-chain --template [<name>]   ready-made chain configs");
            println!("  sdsp-chain verify <before.toml> <after.toml> [--question masking|balance|loudness|mono] [--labels a,b] [--json]   keep a mix change only if render and bus agree");
            println!("  sdsp-chain opt <base.toml> --vary \"track.stage.param:lo:hi\" --loss \"ref:ref.wav,masking\" [--iters 60] [--out best.toml]   search parameters against a measured loss");
            println!("  sdsp-chain clash <target.wav> <suspect.wav> ... [--span A:B] [--json]   rank band overlap");
            println!("  sdsp-chain check <mix.wav> [--ref ref.wav] [--json] ...   measure a mix (see: sdsp-chain check --help)");
            return Ok(());
        }
        Some("clash") => return subcommand(clash::USAGE, clash::run),
        Some("check") => return subcommand(check::USAGE, check::run),
        Some("verify") => return subcommand(verify::USAGE, verify::run),
        Some("opt") => return subcommand(opt::USAGE, opt::run),
        Some("--template") => {
            // The stage order matters. Read each template’s own description from line 3.
            let templates: &[(&str, &str)] =
                &[("vocal", include_str!("../templates/vocal-chain.toml"))];
            match args.get(1).map(|s| s.as_str()) {
                None => {
                    println!("Templates (sdsp-chain --template <name> > my.toml):");
                    for (k, body) in templates {
                        let blurb = body
                            .lines()
                            .nth(2)
                            .map(|l| l.trim_start_matches(['#', ' ']))
                            .unwrap_or("");
                        println!("  {k:<8} {blurb}");
                    }
                }
                Some(k) => {
                    let (_, body) = templates
                        .iter()
                        .find(|(n, _)| *n == k)
                        .ok_or_else(|| format!("no template {k:?} — run --template to list"))?;
                    print!("{body}");
                }
            }
            return Ok(());
        }
        Some("--list") => {
            println!("Renderable effects ({}):", registry().len());
            for s in registry() {
                println!(
                    "  {:<11} {:>2} params{}",
                    s.key,
                    s.params.len(),
                    if s.sidechain { "   (has sidechain input)" } else { "" }
                );
            }
            println!("\nInstruments ([[track]] instrument = \"<key>\" + notes = [[start_s, dur_s, midi, vel], …]):");
            for i in instruments() {
                println!("  {:<11} {:>2} params, {} presets", i.key, i.params.len(), (i.presets)().len());
            }
            return Ok(());
        }
        Some("--presets") => {
            let key = args.get(1).ok_or("--presets needs a plugin key")?;
            let (_, names) = tables_for(key)?;
            if names.is_empty() {
                println!("{key} has no factory presets");
                return Ok(());
            }
            println!("{key} — {} presets", names.len());
            println!("{}", match key.as_str() {
                "piano" => "These are SFZ packs: params = { Instrument = <index> } on the [[track]].",
                _ => "In a chain: preset = <index> on the stage (effect) or on the [[track]] (instrument).\n\
                      In a DAW: plugin_set(<track>, <plugin>, \"preset\", {\"name\": \"<name>\"}) over sdsp-bus.\n\
                      The `Preset` parameter is a label: setting it recalls nothing.",
            });
            for (i, n) in names.iter().enumerate() {
                println!("  {i:<3} {n}");
            }
            return Ok(());
        }
        Some("--params") => {
            let key = args.get(1).ok_or("--params needs a plugin key")?;
            let (params, presets) = tables_for(key)?;
            let params: Vec<_> = params.iter().filter(|d| spec_for(key).is_err() || param_name(d) != "Preset").collect();
            println!("{key} — {} params", params.len()); // no `Preset` on an effect: resolve_stage refuses it
            println!("  {:<4} {:<12} {:>10} {:>10} {:>10}  unit", "id", "name", "min", "max", "default");
            for d in params {
                println!(
                    "  {:<4} {:<12} {:>10.3} {:>10.3} {:>10.3}  {}",
                    d.id,
                    param_name(d),
                    d.min,
                    d.max,
                    d.default,
                    d.unit
                );
            }
            if !presets.is_empty() {
                println!("\n  {} presets — see `--presets {key}`", presets.len());
            }
            return Ok(());
        }
        _ => {}
    }

    let config_path = PathBuf::from(&args[0]);
    let cli_input = args.get(1).map(PathBuf::from);
    let cli_output = args.get(2).map(PathBuf::from);

    let cfg: Config = toml::from_str(
        &std::fs::read_to_string(&config_path)
            .map_err(|e| format!("read {}: {e}", config_path.display()))?,
    )
    .map_err(|e| format!("parse {}: {e}", config_path.display()))?;

    let out_path = cli_output
        .or_else(|| cfg.out.as_ref().map(PathBuf::from))
        .ok_or("no output path — pass one on the command line or set `out` in the config")?;

    println!("══ sdsp-chain ══");
    println!("Config: {}", config_path.display());

    let final_mix = render(&cfg, cli_input, None)?;
    let sr = final_mix.sr;
    write_stereo_f32_wav(&out_path, &final_mix.l, &final_mix.r, sr as u32)
        .map_err(|e| format!("write {}: {e:?}", out_path.display()))?;
    println!("\nWrote {} ({:.2} s)", out_path.display(), final_mix.frames() as f64 / sr);
    Ok(())
}

#[cfg(test)]
mod tests;
