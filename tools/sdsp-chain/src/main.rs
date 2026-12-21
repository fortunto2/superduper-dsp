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
mod nelder_mead;
mod opt;
mod opt_dsp;
mod opt_spec;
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
use std::path::{Path, PathBuf};

use clack_common::events::event_types::{NoteOffEvent, NoteOnEvent, ParamValueEvent};
use clack_common::events::Pckn;
use clack_common::utils::{ClapId, Cookie};
use clack_extensions::log::{HostLog, HostLogImpl, LogSeverity};
use clack_extensions::params::PluginParams;
use clack_host::events::io::{EventBuffer, InputEvents, OutputEvents};
use clack_host::prelude::*;
use clack_host::extensions::prelude::*;

/// Host side of `clap.preset-load/2`: recall the plugin's own preset `key`
/// (index or name). False when the plugin has no such preset or extension.
fn load_plugin_preset(
    plugin: &mut PluginMainThreadHandle,
    ext: &superduper_dsp_sdk::preset_load::PluginPresetLoad,
    key: &std::ffi::CStr,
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

struct TS;
impl SharedHandler<'_> for TS {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    /// Plugins ask for this when a Preset param moves; the recall itself runs in
    /// the plugin's own `flush`, which clack calls for us.
    fn request_callback(&self) {}
}
impl HostLogImpl for TS {
    fn log(&self, severity: LogSeverity, msg: &str) {
        // Plugin-side warnings are worth seeing in a render log.
        if matches!(severity, LogSeverity::Error | LogSeverity::Warning) {
            eprintln!("  [plugin {severity}] {msg}");
        }
    }
}
struct TH;
impl HostHandlers for TH {
    type Shared<'a> = TS;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
    fn declare_extensions(b: &mut HostExtensions<Self>, _: &Self::Shared<'_>) {
        b.register::<HostLog>();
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
    input: &'a Audio,
    sidechain: Option<&'a Audio>,
}

type RenderFn = fn(&ParamSet, &AutoSet, StageIo<'_>) -> Audio;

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
    render: RenderFn,
    /// Whether input port 1 exists (so we can warn when a sidechain is wasted).
    sidechain: bool,
}

macro_rules! impl_stage {
    ($fn_name:ident, $plugin_ty:path, $bundle_id:literal, $entry_path:literal) => {
        fn $fn_name(params: &ParamSet, auto: &AutoSet, io: StageIo<'_>) -> Audio {
            let entry = PluginEntry::load_from_clack::<SinglePluginEntry<$plugin_ty>>(
                concat_cstr!($entry_path),
            )
            .expect("plugin entry");
            let host_info =
                HostInfo::new("sdsp-chain", "SuperDuperAI", "https://superduperai.co", "0.1")
                    .unwrap();
            let mut plugin = PluginInstance::<TH>::new(
                |_| TS,
                |_| (),
                &entry,
                concat_cstr!($bundle_id),
                &host_info,
            )
            .expect("instantiate");

            let sr = io.input.sr;
            let frames = io.input.frames();
            let block = BLOCK as usize;
            let stopped = plugin
                .activate(
                    |_, _| (),
                    PluginAudioConfiguration {
                        sample_rate: sr,
                        min_frames_count: BLOCK,
                        max_frames_count: BLOCK,
                    },
                )
                .expect("activate");
            // A plugin that looks ahead (LinEq, Denoise) reports its delay; feed
            // that many extra samples and drop as many from the front, so a
            // stage's output lines up with its input as it does in a DAW with
            // delay compensation.
            let lat = {
                let mut handle = plugin.plugin_handle();
                handle
                    .get_extension::<clack_extensions::latency::PluginLatency>()
                    .map(|ext| ext.get(&mut handle) as usize)
                    .unwrap_or(0)
            };
            // Round UP: dropping the final partial block would silently shorten
            // every render by up to BLOCK-1 samples.
            let n_blocks = (frames + lat).div_ceil(block);
            let padded = n_blocks * block;

            let mut in_l = io.input.l.clone();
            let mut in_r = io.input.r.clone();
            in_l.resize(padded, 0.0);
            in_r.resize(padded, 0.0);
            let (sc_l, sc_r) = match io.sidechain {
                Some(sc) => {
                    let mut a = sc.l.clone();
                    let mut b = sc.r.clone();
                    a.resize(padded, 0.0);
                    b.resize(padded, 0.0);
                    (a, b)
                }
                None => (Vec::new(), Vec::new()),
            };
            let has_sc = io.sidechain.is_some();

            let mut out_l = vec![0.0f32; padded];
            let mut out_r = vec![0.0f32; padded];

            // Initial param values, applied on the first block.
            let mut init_events = EventBuffer::new();
            for (id, v) in params.iter() {
                init_events.push(&ParamValueEvent::new(
                    0,
                    ClapId::new(*id),
                    Pckn::new(0u16, 0u16, 0u16, 0u32),
                    *v,
                    Cookie::empty(),
                ));
            }

            let in_l_ref = &in_l;
            let in_r_ref = &in_r;
            let sc_l_ref = &sc_l;
            let sc_r_ref = &sc_r;
            let out_l_ref = &mut out_l;
            let out_r_ref = &mut out_r;
            let events_ref = &init_events;
            let auto_ref = auto;

            let stopped_back = std::thread::scope(|s| {
                s.spawn(move || {
                    let mut proc = stopped.start_processing().expect("start_processing");
                    let mut in_ports = AudioPorts::with_capacity(2, 2);
                    let mut out_ports = AudioPorts::with_capacity(2, 1);

                    for blk in 0..n_blocks {
                        let start = blk * block;
                        let end = start + block;

                        let mut chunk_l = in_l_ref[start..end].to_vec();
                        let mut chunk_r = in_r_ref[start..end].to_vec();
                        let mut key_l = if has_sc { sc_l_ref[start..end].to_vec() } else { Vec::new() };
                        let mut key_r = if has_sc { sc_r_ref[start..end].to_vec() } else { Vec::new() };

                        let mut bufs = Vec::with_capacity(2);
                        bufs.push(AudioPortBuffer {
                            latency: 0,
                            channels: AudioPortBufferType::f32_input_only(
                                [
                                    InputChannel::variable(chunk_l.as_mut_slice()),
                                    InputChannel::variable(chunk_r.as_mut_slice()),
                                ]
                                .into_iter(),
                            ),
                        });
                        if has_sc {
                            bufs.push(AudioPortBuffer {
                                latency: 0,
                                channels: AudioPortBufferType::f32_input_only(
                                    [
                                        InputChannel::variable(key_l.as_mut_slice()),
                                        InputChannel::variable(key_r.as_mut_slice()),
                                    ]
                                    .into_iter(),
                                ),
                            });
                        }
                        let input_audio = in_ports.with_input_buffers(bufs);

                        let l_buf = &mut out_l_ref[start..end];
                        let r_buf = &mut out_r_ref[start..end];
                        let mut out_chans: [&mut [f32]; 2] = [l_buf, r_buf];
                        let mut output_audio = out_ports.with_output_buffers([AudioPortBuffer {
                            latency: 0,
                            channels: AudioPortBufferType::f32_output_only(
                                out_chans.iter_mut().map(|b| &mut **b),
                            ),
                        }]);

                        // One automation event per automated param per block. A
                        // block is 5.3 ms at 48 kHz — finer than a DAW's own
                        // automation grid, and enough for Freeze to land on the
                        // beat you asked for.
                        let mut blk_events = EventBuffer::new();
                        if blk == 0 {
                            for ev in events_ref.iter() {
                                blk_events.push(ev);
                            }
                        }
                        let t = start as f32 / sr as f32;
                        for (id, points) in auto_ref.iter() {
                            blk_events.push(&ParamValueEvent::new(
                                0,
                                ClapId::new(*id),
                                Pckn::new(0u16, 0u16, 0u16, 0u32),
                                interp_at(points, t),
                                Cookie::empty(),
                            ));
                        }

                        let inputs = InputEvents::from_buffer(&blk_events);
                        let mut out_evs = EventBuffer::new();
                        let mut outputs = OutputEvents::from_buffer(&mut out_evs);
                        proc.process(
                            &input_audio,
                            &mut output_audio,
                            &inputs,
                            &mut outputs,
                            None,
                            None,
                        )
                        .expect("process");
                    }
                    proc.stop_processing()
                })
                .join()
                .expect("audio thread")
            });
            plugin.deactivate(stopped_back);

            out_l.drain(..lat);
            out_r.drain(..lat);
            out_l.truncate(frames);
            out_r.truncate(frames);
            Audio { l: out_l, r: out_r, sr }
        }
    };
}

/// `&'static CStr` from a literal — the `c"…"` macro's lifetime doesn't satisfy
/// the clack-host APIs.
macro_rules! concat_cstr {
    ($lit:literal) => {{
        // SAFETY: the literal is ASCII and we append the NUL ourselves.
        unsafe { std::ffi::CStr::from_bytes_with_nul_unchecked(concat!($lit, "\0").as_bytes()) }
    }};
}

impl_stage!(stage_eq,         superduper_eq::SuperDuperEq,                 "co.superduperai.eq",         "/sdsp-chain/eq");
impl_stage!(stage_lineq,      superduper_lineq::SuperDuperLinEq,           "co.superduperai.lineq",      "/sdsp-chain/lineq");
impl_stage!(stage_compressor, superduper_compressor::SuperDuperCompressor, "co.superduperai.compressor", "/sdsp-chain/comp");
impl_stage!(stage_saturator,  superduper_saturator::SuperDuperSaturator,   "co.superduperai.saturator",  "/sdsp-chain/sat");
impl_stage!(stage_limiter,    superduper_limiter::SuperDuperLimiter,       "co.superduperai.limiter",    "/sdsp-chain/lim");
impl_stage!(stage_midside,    superduper_midside::SuperDuperMidSide,       "co.superduperai.midside",    "/sdsp-chain/ms");
impl_stage!(stage_vocal,      superduper_vocal::SuperDuperVocal,           "co.superduperai.vocal",      "/sdsp-chain/voc");
impl_stage!(stage_filter,     superduper_filter::SuperDuperFilter,         "co.superduperai.filter",     "/sdsp-chain/flt");
impl_stage!(stage_reverb,     superduper_reverb::SuperDuperReverb,         "co.superduperai.reverb",     "/sdsp-chain/rev");
impl_stage!(stage_supermass,  superduper_supermass::SuperDuperSupermass,   "co.superduperai.supermass",  "/sdsp-chain/sm");
impl_stage!(stage_delay,      superduper_delay::SuperDuperDelay,           "co.superduperai.delay",      "/sdsp-chain/dly");
impl_stage!(stage_chorus,     superduper_chorus::SuperDuperChorus,         "co.superduperai.chorus",     "/sdsp-chain/cho");
impl_stage!(stage_formant,    superduper_formant::SuperDuperFormant,       "co.superduperai.formant",    "/sdsp-chain/fmt");
impl_stage!(stage_granular,   superduper_granular::SuperDuperGranular,     "co.superduperai.granular",   "/sdsp-chain/gran");
impl_stage!(stage_stretch,    superduper_stretch::SuperDuperStretch,       "co.superduperai.stretch",    "/sdsp-chain/str");
impl_stage!(stage_pitch,      superduper_pitch::SuperDuperPitch,           "co.superduperai.pitch",      "/sdsp-chain/pit");
impl_stage!(stage_tune,       superduper_tune::SuperDuperTune,             "co.superduperai.tune",       "/sdsp-chain/tun");
impl_stage!(stage_vocoder,    superduper_vocoder::SuperDuperVocoder,       "co.superduperai.vocoder",    "/sdsp-chain/voc2");
impl_stage!(stage_harmonic,   superduper_harmonic::SuperDuperHarmonic,     "co.superduperai.harmonic",   "/sdsp-chain/harm");
impl_stage!(stage_wind,       superduper_wind::SuperDuperWind,             "co.superduperai.wind",       "/sdsp-chain/wind");
impl_stage!(stage_soothe,     superduper_soothe::SuperDuperSoothe,         "co.superduperai.soothe",     "/sdsp-chain/sth");
impl_stage!(stage_space,      superduper_space::SuperDuperSpace,           "co.superduperai.space",      "/sdsp-chain/spc");
impl_stage!(stage_multiband,  superduper_multiband::SuperDuperMultiband,   "co.superduperai.multiband",  "/sdsp-chain/mb");
impl_stage!(stage_morph,      superduper_morph::SuperDuperMorph,           "co.superduperai.morph",      "/sdsp-chain/mrf");
impl_stage!(stage_double,     superduper_double::SuperDuperDouble,         "co.superduperai.double",     "/sdsp-chain/dbl");
impl_stage!(stage_denoise,    superduper_denoise::SuperDuperDenoise,       "co.superduperai.denoise",    "/sdsp-chain/dns");

fn param_event(events: &mut EventBuffer, id: u32, value: f64) {
    events.push(&ParamValueEvent::new(0, ClapId::new(id),
        Pckn::new(0u16, 0u16, 0u16, 0u32), value, Cookie::empty()));
}

macro_rules! impl_instrument {
    ($fn_name:ident, $plugin_ty:path, $bundle_id:literal, $entry_path:literal, $n_in:expr) => {
        fn $fn_name(
            params: &ParamSet,
            texts: &TextParams,
            motion: &InstrumentMotion,
            notes: &[NoteEv],
            frames: usize,
            sr: f64,
        ) -> Result<Audio, String> {
            let entry = PluginEntry::load_from_clack::<SinglePluginEntry<$plugin_ty>>(
                concat_cstr!($entry_path),
            )
            .expect("plugin entry");
            let host_info =
                HostInfo::new("sdsp-chain", "SuperDuperAI", "https://superduperai.co", "0.1")
                    .unwrap();
            let mut plugin = PluginInstance::<TH>::new(
                |_| TS,
                |_| (),
                &entry,
                concat_cstr!($bundle_id),
                &host_info,
            )
            .expect("instantiate");

            // Text values go through the plugin's own parser (pack names,
            // key names); an unknown text is an error, not a silent default.
            let mut params: ParamSet = params.clone();
            if !texts.is_empty() {
                let mut handle = plugin.plugin_handle();
                let ext = handle.get_extension::<PluginParams>().expect("params extension");
                for (id, text) in texts {
                    let c = std::ffi::CString::new(text.as_str()).unwrap_or_default();
                    match ext.text_to_value(&mut handle, ClapId::new(*id), &c) {
                        Some(v) => params.push((*id, v)),
                        None => return Err(format!("{}: param {id} does not understand \"{text}\"", $bundle_id)),
                    }
                }
            }
            let params = &params;

            // The factory preset, through `clap.preset-load/2` (the Preset
            // param is a label; a param event recalls nothing). Before
            // activate(), so the first block already plays the preset.
            let recall = |plugin: &mut PluginInstance<TH>, index: Option<usize>| {
                let Some(pval) = index else { return };
                if motion.ambient { return; }
                let key = std::ffi::CString::new(pval.to_string()).unwrap();
                let mut handle = plugin.plugin_handle();
                let loaded = handle
                    .get_extension::<superduper_dsp_sdk::preset_load::PluginPresetLoad>()
                    .map(|ext| load_plugin_preset(&mut handle, &ext, &key))
                    .unwrap_or(false);
                assert!(loaded, "{}: preset {} did not load (no clap.preset-load or unknown index)", $bundle_id, pval);
            };
            recall(&mut plugin, motion.index(0.));

            let block = BLOCK as usize;
            let n_blocks = (frames + block - 1) / block;
            let padded = n_blocks * block;
            let n_in: usize = $n_in; // audio input ports the plugin declares (fed silence)

            let mut stopped = plugin
                .activate(
                    |_, _| (),
                    PluginAudioConfiguration {
                        sample_rate: sr,
                        min_frames_count: BLOCK,
                        max_frames_count: BLOCK,
                    },
                )
                .expect("activate");

            // Setup pass: sample loading is a main-thread operation by
            // design — the audio thread only detects the param move and
            // requests a callback (pending-sample). One block carries every
            // param, then the main-thread callback applies them. The render
            // pass re-sends the user params so they override whatever the
            // preset loaded.
            {
                let stopped_in = stopped;
                let stopped_back = std::thread::scope(|s| {
                    s.spawn(move || {
                        let mut proc =
                            stopped_in.start_processing().expect("start_processing");
                        let mut in_ports = AudioPorts::with_capacity(2, n_in.max(1));
                        let mut out_ports = AudioPorts::with_capacity(2, 1);
                        let mut evs = EventBuffer::new();
                        for (id, v) in params.iter() {
                            param_event(&mut evs, *id, *v);
                        }
                        let inputs = InputEvents::from_buffer(&evs);
                        let mut out_evs = EventBuffer::new();
                        let mut outputs = OutputEvents::from_buffer(&mut out_evs);
                        let mut z_l = vec![0.0f32; block];
                        let mut z_r = vec![0.0f32; block];
                        let mut bufs = Vec::with_capacity(n_in);
                        if n_in > 0 {
                            bufs.push(AudioPortBuffer {
                                latency: 0,
                                channels: AudioPortBufferType::f32_input_only(
                                    [
                                        InputChannel::variable(z_l.as_mut_slice()),
                                        InputChannel::variable(z_r.as_mut_slice()),
                                    ]
                                    .into_iter(),
                                ),
                            });
                        }
                        let input_audio = in_ports.with_input_buffers(bufs);
                        let mut o_l = vec![0.0f32; block];
                        let mut o_r = vec![0.0f32; block];
                        let mut out_chans: [&mut [f32]; 2] = [&mut o_l, &mut o_r];
                        let mut output_audio =
                            out_ports.with_output_buffers([AudioPortBuffer {
                                latency: 0,
                                channels: AudioPortBufferType::f32_output_only(
                                    out_chans.iter_mut().map(|b| &mut **b),
                                ),
                            }]);
                        proc.process(
                            &input_audio,
                            &mut output_audio,
                            &inputs,
                            &mut outputs,
                            None,
                            None,
                        )
                        .expect("process");
                        proc.stop_processing()
                    })
                    .join()
                    .expect("setup thread")
                });
                stopped = stopped_back;
                plugin.call_on_main_thread_callback();
            }

            let mut out_l = vec![0.0f32; padded];
            let mut out_r = vec![0.0f32; padded];
            // Stop only at a selector change. Recall on the host thread with
            // the same activated instance so held voices and tails survive.
            let mut first = 0;
            while first < n_blocks {
                let at = |blk: usize| motion.index((blk * block) as f32 / sr as f32);
                let index = at(first);
                let limit = if motion.preset.len() <= 1 {
                    n_blocks
                } else {
                    (first + 1..n_blocks).find(|&b| at(b) != index).unwrap_or(n_blocks)
                };
                if first != 0 { recall(&mut plugin, index); }
                let out_l_ref = &mut out_l;
                let out_r_ref = &mut out_r;
                stopped = std::thread::scope(|s| {
                    s.spawn(move || {
                        let mut proc = stopped.start_processing().expect("start_processing");
                        let mut in_ports = AudioPorts::with_capacity(2, n_in.max(1));
                        let mut out_ports = AudioPorts::with_capacity(2, 1);

                        for blk in first..limit {
                            let start = blk * block;
                            let end = start + block;

                            // CLAP wants events in time order within the block.
                            let mut timed: Vec<(u32, usize, bool)> = Vec::new();
                            for (i, n) in notes.iter().enumerate() {
                                if n.on >= start && n.on < end {
                                    timed.push(((n.on - start) as u32, i, true));
                                }
                                if n.off >= start && n.off < end {
                                    timed.push(((n.off - start) as u32, i, false));
                                }
                            }
                            timed.sort_by_key(|e| e.0);

                            let mut evs = EventBuffer::new();
                            if blk == first {
                                if motion.ambient {
                                    if let Some(i) = index {
                                        let patch = &superduper_ambient::presets::PRESETS[i];
                                        for (d, v) in superduper_ambient::PARAMS.iter().zip(patch.values) {
                                            param_event(&mut evs, d.id, v as f64);
                                        }
                                    }
                                }
                                for (id, v) in params.iter() {
                                    param_event(&mut evs, *id, *v);
                                }
                            }
                            for (d, points) in &motion.curves {
                                let v = interp_at(points, start as f32 / sr as f32);
                                param_event(&mut evs, d.id, v.clamp(d.min, d.max));
                            }
                            for (off, i, is_on) in timed {
                                let n = &notes[i];
                                let pckn = Pckn::new(0u16, 0u16, n.key, 0u32);
                                if is_on {
                                    evs.push(&NoteOnEvent::new(off, pckn, n.vel));
                                } else {
                                    evs.push(&NoteOffEvent::new(off, pckn, 1.0));
                                }
                            }
                            let inputs = InputEvents::from_buffer(&evs);
                            let mut out_evs = EventBuffer::new();
                            let mut outputs = OutputEvents::from_buffer(&mut out_evs);

                            let mut z_l = vec![0.0f32; block];
                            let mut z_r = vec![0.0f32; block];
                            let mut bufs = Vec::with_capacity(n_in);
                            if n_in > 0 {
                                bufs.push(AudioPortBuffer {
                                    latency: 0,
                                    channels: AudioPortBufferType::f32_input_only(
                                        [
                                            InputChannel::variable(z_l.as_mut_slice()),
                                            InputChannel::variable(z_r.as_mut_slice()),
                                        ]
                                        .into_iter(),
                                    ),
                                });
                            }
                            let input_audio = in_ports.with_input_buffers(bufs);

                            let l_buf = &mut out_l_ref[start..end];
                            let r_buf = &mut out_r_ref[start..end];
                            let mut out_chans: [&mut [f32]; 2] = [l_buf, r_buf];
                            let mut output_audio =
                                out_ports.with_output_buffers([AudioPortBuffer {
                                    latency: 0,
                                    channels: AudioPortBufferType::f32_output_only(
                                        out_chans.iter_mut().map(|b| &mut **b),
                                    ),
                                }]);
                            proc.process(
                                &input_audio,
                                &mut output_audio,
                                &inputs,
                                &mut outputs,
                                None,
                                None,
                            )
                            .expect("process");
                        }
                        proc.stop_processing()
                    })
                    .join()
                    .expect("audio thread")
                });
                first = limit;
            }
            plugin.deactivate(stopped);

            out_l.truncate(frames);
            out_r.truncate(frames);
            Ok(Audio { l: out_l, r: out_r, sr })
        }
    };
}

impl_instrument!(inst_wave,    superduper_wave::SuperDuperWave,       "co.superduperai.wave",    "/sdsp-chain/iwav", 0);
impl_instrument!(inst_kubyz,   superduper_kubyz::SuperDuperKubyz,     "co.superduperai.kubyz",   "/sdsp-chain/ikub", 0);
impl_instrument!(inst_pad,     superduper_pad::SuperDuperPad,         "co.superduperai.pad",     "/sdsp-chain/ipad", 0);
impl_instrument!(inst_drum,    superduper_drum::SuperDuperDrum,       "co.superduperai.drum",    "/sdsp-chain/idrm", 0);
impl_instrument!(inst_sampler, superduper_sampler::SuperDuperSampler, "co.superduperai.sampler", "/sdsp-chain/ismp", 0);
impl_instrument!(inst_ambient, superduper_ambient::SuperDuperAmbient, "co.superduperai.ambient", "/sdsp-chain/iamb", 0);
// Wind declares one in-place stereo pair (Overlay mode reads it) — feed silence.
// The piano loads its SFZ pack inside activate() (prepare_activation waits for
// the loader), so the first rendered block already has the samples.
impl_instrument!(inst_piano,   superduper_piano::SuperDuperPiano,     "co.superduperai.piano",   "/sdsp-chain/ipno", 0);
impl_instrument!(inst_wind,    superduper_wind::SuperDuperWind,       "co.superduperai.wind",    "/sdsp-chain/iwnd", 1);

fn registry() -> &'static [PluginSpec] {
    &[
        PluginSpec { key: "eq",         params: superduper_eq::PARAMS,         presets: || superduper_eq::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_eq,         sidechain: false },
        PluginSpec { key: "lineq",      params: superduper_lineq::PARAMS,      presets: || superduper_lineq::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_lineq,      sidechain: false },
        PluginSpec { key: "compressor", params: superduper_compressor::PARAMS, presets: || superduper_compressor::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_compressor, sidechain: true  },
        PluginSpec { key: "saturator",  params: superduper_saturator::PARAMS,  presets: || superduper_saturator::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_saturator,  sidechain: false },
        PluginSpec { key: "limiter",    params: superduper_limiter::PARAMS,    presets: || superduper_limiter::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_limiter,    sidechain: false },
        PluginSpec { key: "midside",    params: superduper_midside::PARAMS,    presets: || superduper_midside::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_midside,    sidechain: false },
        PluginSpec { key: "vocal",      params: superduper_vocal::PARAMS,      presets: || superduper_vocal::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_vocal,      sidechain: false },
        PluginSpec { key: "filter",     params: superduper_filter::PARAMS,     presets: || superduper_filter::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_filter,     sidechain: false },
        PluginSpec { key: "reverb",     params: superduper_reverb::PARAMS,     presets: || superduper_reverb::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_reverb,     sidechain: true  },
        PluginSpec { key: "supermass",  params: superduper_supermass::PARAMS,  presets: || superduper_supermass::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_supermass,  sidechain: true  },
        PluginSpec { key: "delay",      params: superduper_delay::PARAMS,      presets: || superduper_delay::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_delay,      sidechain: true  },
        PluginSpec { key: "chorus",     params: superduper_chorus::PARAMS,     presets: || superduper_chorus::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_chorus,     sidechain: false },
        PluginSpec { key: "formant",    params: superduper_formant::PARAMS,    presets: || superduper_formant::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_formant,    sidechain: true  },
        PluginSpec { key: "granular",   params: superduper_granular::PARAMS,   presets: || superduper_granular::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_granular,   sidechain: false },
        PluginSpec { key: "stretch",    params: superduper_stretch::PARAMS,    presets: || superduper_stretch::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_stretch,    sidechain: false },
        // Pitch/Tune matter here because two takes can only be merged musically
        // once they share a fundamental; Vocoder's sidechain is its Carrier.
        PluginSpec { key: "pitch",      params: superduper_pitch::PARAMS,      presets: || superduper_pitch::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_pitch,      sidechain: false },
        PluginSpec { key: "tune",       params: superduper_tune::PARAMS,       presets: || superduper_tune::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_tune,       sidechain: true  },
        PluginSpec { key: "vocoder",    params: superduper_vocoder::PARAMS,    presets: || superduper_vocoder::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_vocoder,    sidechain: true  },
        PluginSpec { key: "harmonic",   params: superduper_harmonic::PARAMS,   presets: || superduper_harmonic::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_harmonic,   sidechain: false },
        PluginSpec { key: "wind",       params: superduper_wind::PARAMS,       presets: || superduper_wind::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_wind,       sidechain: false },
        PluginSpec { key: "soothe",     params: superduper_soothe::PARAMS,     presets: || superduper_soothe::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_soothe,     sidechain: false },
        PluginSpec { key: "space",      params: superduper_space::PARAMS,      presets: || superduper_space::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_space,      sidechain: false },
        PluginSpec { key: "multiband",  params: superduper_multiband::PARAMS,  presets: || superduper_multiband::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_multiband,  sidechain: false },
        // Morph's sidechain is the target timbre; Double is a vocal doubler.
        PluginSpec { key: "morph",      params: superduper_morph::PARAMS,      presets: || superduper_morph::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_morph,      sidechain: true  },
        PluginSpec { key: "double",     params: superduper_double::PARAMS,     presets: || superduper_double::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_double,     sidechain: false },
        // Learn offline = automate it: `automate = { Learn = [[0.0, 1.0], [1.5, 1.0], [1.51, 0.0]] }`
        // learns the first 1.5 s (noise only) and freezes that profile for the rest.
        PluginSpec { key: "denoise",    params: superduper_denoise::PARAMS,    presets: || superduper_denoise::presets::PRESETS.iter().map(|p| p.name).collect(), render: stage_denoise,    sidechain: false },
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
    preset: Vec<(f32, f64)>,
    last_index: usize,
    ambient: bool,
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
            last_index: if preset.is_empty() { 0 } else { (spec.presets)().len().saturating_sub(1) },
            ambient: spec.key == "ambient",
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
                         presets: piano_packs,
                         render: inst_piano },
        // Wind is also a registry effect (Overlay mode); as an instrument it
        // plays its 8-voice poly engine.
        InstrumentSpec { key: "wind",  params: superduper_wind::PARAMS,
                         presets: || superduper_wind::presets::PRESETS.iter().map(|p| p.name).collect(),
                         render: inst_wind },
    ]
}

/// The SFZ packs the piano would see, in its own index order.
fn piano_packs() -> Vec<&'static str> {
    superduper_synth_core::sfz::load::scan_packs(&superduper_synth_core::sfz::load::default_pack_root())
        .into_iter()
        .map(|e| &*Box::leak(format!("{} / {}", e.pack, e.name).into_boxed_str()))
        .collect()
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
    if let Some(d) = spec
        .params
        .iter()
        .find(|d| param_name(d).eq_ignore_ascii_case(key))
    {
        return Ok(d.id);
    }
    if let Ok(id) = key.parse::<u32>() {
        if spec.params.iter().any(|d| d.id == id) {
            return Ok(id);
        }
        return Err(format!(
            "'{}' has no param id {id} (it has {})",
            spec.key,
            spec.params.len()
        ));
    }
    let names: Vec<&str> = spec.params.iter().map(param_name).collect();
    Err(format!(
        "'{}' has no param named '{key}'. Params: {}",
        spec.key,
        names.join(", ")
    ))
}

/// Warn when a value sits outside the parameter's declared range — the plugin
/// will clamp it, and a silently clamped value looks like the config was ignored.
fn check_range(label: &str, defs: &[ParamDef], id: u32, v: f64) {
    if let Some(d) = defs.iter().find(|d| d.id == id) {
        if v < d.min || v > d.max {
            eprintln!(
                "  warning: {}.{} = {v} is outside {}..{} and will be clamped",
                label,
                param_name(d),
                d.min,
                d.max
            );
        }
    }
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
        if start < 0.0 || dur <= 0.0 {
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
struct Config {
    /// Output path; the CLI argument wins if both are given.
    #[serde(default)]
    out: Option<String>,
    /// Extra silence appended to every input so reverbs, pads and frozen clouds
    /// ring out instead of being cut at the last input sample.
    #[serde(default)]
    tail_s: f64,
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
}

#[derive(Debug, Deserialize)]
struct TrackCfg {
    /// Duck this track off another one — `duck_from = "kick"`.
    ///
    /// Appends a compressor at the end of the chain keyed off that track's
    /// finished render. This is the single most load-bearing move in a mix
    /// with both a kick and a bass: they share 40-120 Hz, they sum, and the
    /// limiter eats the result. Ducking the bass 3-6 dB for ~90 ms gives the
    /// kick its own moment and hands back the headroom.
    duck_from: Option<String>,
    /// How hard to duck, in dB of gain reduction. Default 5.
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
struct StageCfg {
    plugin: String,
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
        let list = val
            .as_array()
            .ok_or_else(|| format!("{}.automate.{key}: expected [[seconds, value], …]", label))?;
        let mut points = Vec::new();
        for item in list {
            let (t, v) = automation_point(label, key, item)?;
            check_range(label, defs, id, v);
            points.push((t as f32, v));
        }
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !points.is_empty() {
            auto.push((id, points));
        }
    }
    Ok(auto)
}

fn resolve_stage(cfg: &StageCfg) -> Result<ResolvedStage, String> {
    let spec = spec_for(&cfg.plugin)?;
    let mut params = ParamSet::new();
    for (key, val) in cfg.params.iter() {
        let v = val
            .as_float()
            .or_else(|| val.as_integer().map(|i| i as f64))
            .or_else(|| val.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
            .ok_or_else(|| format!("{}.{key}: expected a number", cfg.plugin))?;
        let id = resolve_param(spec, key)?;
        check_range(spec.key, spec.params, id, v);
        params.push((id, v));
    }
    // the chain renders stereo: Space defaults to its Stereo layout here, not 7.1
    if spec.key == "space" && !params.iter().any(|(id, _)| *id == 0) {
        params.insert(0, (0, 0.0));
    }
    let auto = automation(&cfg.plugin, &cfg.automate, spec.params, |k| resolve_param(spec, k))?;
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
    (meter.integrated_lufs(), tp.dbtp())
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
        std::process::exit(1);
    }
}

fn real_main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();

    match args.first().map(|s| s.as_str()) {
        None | Some("-h") | Some("--help") => {
            println!("Usage:");
            println!("  sdsp-chain <config.toml> [<input.wav> <output.wav>]");
            println!("  sdsp-chain --list");
            println!("  sdsp-chain --params <plugin>");
            println!("  sdsp-chain --presets <plugin>");
            println!("  sdsp-chain --template [<name>]   ready-made chain configs");
            println!("  sdsp-chain verify <before.toml> <after.toml> [--question masking|balance|loudness|mono] [--labels a,b] [--json]   keep a mix change only if render and bus agree");
            println!("  sdsp-chain opt <base.toml> --vary \"track.stage.param:lo:hi\" --loss \"ref:ref.wav,masking\" [--iters 60] [--out best.toml]   search parameters against a measured loss");
            println!("  sdsp-chain check <mix.wav> [--ref ref.wav] [--json] ...   measure a mix (see: sdsp-chain check --help)");
            return Ok(());
        }
        Some("check") => return check::run(&args[1..]),
        Some("verify") => return verify::run(&args[1..]),
        Some("opt") => return opt::run(&args[1..]),
        Some("--template") => {
            // The stage ORDER encoded in these is the point; the numbers are
            // starting values. Kept in tools/sdsp-chain/templates/. The
            // listing blurb is the file's own chain-order line (line 3 by
            // convention) so it can never drift from the template it ships.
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
            println!("{key} — {} presets. Set the `Preset` param to the INDEX (a real", names.len());
            println!("value, not 0..1) — over MCP that is track_fx_set_param(track, fx, <Preset id>, index).");
            for (i, n) in names.iter().enumerate() {
                println!("  {i:<3} {n}");
            }
            return Ok(());
        }
        Some("--params") => {
            let key = args.get(1).ok_or("--params needs a plugin key")?;
            let (params, presets) = tables_for(key)?;
            println!("{key} — {} params", params.len());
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
