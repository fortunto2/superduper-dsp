//! `ui-gallery film <plugin> <recipe.toml> <rendered.wav> <out_dir> [fps] [dry.wav] [--key key.wav]`: the plugin's own
//! window, frame by frame, at work on a render — the "capture" door for a plugin's promo film.
//!
//! The recipe is the sdsp-chain TOML that made `rendered.wav`: the window takes its instrument track's or stage's
//! `preset` and `params` and follows its `automate` breakpoints (the same `[[seconds, value]]` notation,
//! linear, clamped), so a knob turns on screen exactly as it turned in the render, and the
//! window's analyzer is fed that render's samples at the frame's time (and, for a window that
//! meters its input too, a compressor's, the dry input's: `dry.wav`). Writes
//! `frame-00000.png`… and `film.json` (`{fps, frames, seconds, width, height}`).
//!
//! Supply an aligned sidechain WAV at the render rate with `--key`. Short keys continue
//! as silence. Formant follows the voice and Compressor meters key-driven reduction.
//! Vocoder displays the main modulator (`dry.wav`), with the key as its external carrier.
//! Example: `ui-gallery film formant follow.toml wet.wav frames 30 --key voice.wav`.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use egui_kittest::Harness;
use superduper_dsp_sdk::clap_helpers::ParamDef;
use superduper_synth_core::wav::parse_wav_file;

type Analyze = Box<dyn FnMut(&[f32], &[f32])>;

/// A plugin's factory presets: `recall(i)` puts number i on the window and returns its values.
struct Presets {
    count: usize,
    recall: Box<dyn Fn(usize) -> Vec<f32>>,
}

/// One plugin as the film sees it: its param table, where its values live, its scope, its window.
pub(super) struct Window {
    pub(super) defs: &'static [ParamDef],
    pub(super) set: Box<dyn Fn(usize, f32)>,
    presets: Option<Presets>,
    /// One sample of the render (wet) and of the stage's input (dry; the wet one when none is given).
    pub(super) push: Box<dyn Fn(f32, f32, Option<(f32, f32)>)>,
    /// Replay the main input and key through the plugin for its live display.
    analyze: Option<Analyze>,
    /// Called once per frame after the params are set (a plugin's own GUI flags, e.g. a learned profile).
    tick: Box<dyn Fn(&[f32], &[f32])>,
    pub(super) draw: Box<dyn FnMut(&egui::Context)>,
    pub(super) style: fn(&egui::Context),
    pub(super) size: (u32, u32),
}

// Film and stills share the same constructors. Only stills select a demo preset.
type Factory = fn(bool) -> Window;

/// The presets of a window: how many there are and what recalls one. With nothing after the `;` a preset
/// is its parameter values and the name the header shows, as in most effects.
macro_rules! presets {
    ($module:ident, $shared:expr, $gui:expr; $count:expr, $apply:expr) => {{
        let (target, editor, apply) = ($shared.clone(), $gui.clone(), $apply);
        Presets {
            count: $count,
            recall: Box::new(move |i| {
                apply(&target, i);
                // Headless snapshots the selected name and waveform at construction.
                *editor.borrow_mut() = $module::gui::Headless::new(target.clone());
                target.params.iter().map(|p| p.load(Ordering::Relaxed)).collect()
            }),
        }
    }};
    ($module:ident, $shared:expr, $gui:expr;) => {
        presets!($module, $shared, $gui; $module::presets::PRESETS.len(), |s: &$module::SharedParams, i: usize| {
            $module::presets::apply(s, &$module::presets::PRESETS[i]);
            s.active_preset.store(i as u32, Ordering::Relaxed);
        })
    };
}

macro_rules! plugin {
    ($slug:literal, $module:ident, $setup:expr $(, presets($($custom:tt)*))? $(; analyze $analysis:expr)?) => {
        ($slug, |demo| {
            use $module as d;
            let shared = d::PluginShared::default().shared_handle();
            if demo { ($setup)(&shared); }
            let params = shared.clone();
            let gui = Rc::new(RefCell::new(d::gui::Headless::new(shared.clone())));
            let presets: Option<Presets> = None;
            $(let presets = presets.or_else(|| Some(presets!(d, shared, gui; $($custom)*)));)?
            Window {
                presets,
                defs: d::PARAMS,
                set: Box::new(move |i, v| params.params[i].store(v, Ordering::Relaxed)),
                analyze: {
                    let analyze: Option<Analyze> = None;
                    $(let analyze = analyze.or_else(|| Some($analysis(shared.clone())));)?
                    analyze
                },
                push: Box::new(move |x, _, _| shared.scope.push(x)),
                tick: Box::new(|_, _| {}),
                draw: Box::new(move |ctx| gui.borrow_mut().draw(ctx)),
                style: d::gui::Headless::style,
                size: d::gui::Headless::size(),
            }
        })
    };
    ($slug:literal, $module:ident $(; $extra:expr)?) => {
        plugin!($slug, $module, |s: &d::SharedParams| {
            d::presets::apply(s, &d::presets::PRESETS[1]);
            s.active_preset.store(1, Ordering::Relaxed);
            $(($extra)(s);)?
        }, presets())
    };
}

pub(super) const WINDOWS: &[(&str, Factory)] = &[
    plugin!("ambient", superduper_ambient, |s: &d::SharedParams| {
        d::presets::apply(s, &d::presets::PRESETS[1]);
        s.active_preset.store(1, Ordering::Relaxed);
    }, presets()),
    plugin!("audio2midi", superduper_audio2midi, crate::shots::midi),
    plugin!("chorus", superduper_chorus, |s: &d::SharedParams| {
        d::presets::apply(s, &d::presets::PRESETS[6]);
        s.active_preset.store(6, Ordering::Relaxed);
    }, presets()),
    ("compressor", compressor),
    plugin!("delay", superduper_delay),
    ("denoise", denoise),
    plugin!("double", superduper_double; crate::shots::double),
    plugin!("drum", superduper_drum, |s: &d::SharedParams| {
        d::presets::apply(s, &d::presets::PRESETS[1]);
        s.active_preset.store(1, Ordering::Relaxed);
    }, presets(d::presets::PRESETS.len(), d::apply_preset)),
    plugin!("eq", superduper_eq),
    plugin!("filter", superduper_filter),
    plugin!("formant", superduper_formant, |s| d::apply_preset_idx(s, 1), presets(d::presets::PRESETS.len(), d::apply_preset_idx); analyze formant),
    plugin!("granular", superduper_granular, crate::shots::granular, presets(d::presets::PRESETS.len(), d::apply_preset_idx)),
    plugin!("harmonic", superduper_harmonic; crate::shots::harmonic),
    plugin!("kubyz", superduper_kubyz, |s| d::apply_preset_idx(s, 1), presets(d::presets::PRESET_COUNT, d::apply_preset_idx); analyze kubyz_mouth),
    ("limiter", limiter),
    plugin!("lineq", superduper_lineq),
    plugin!("looper", superduper_looper, crate::shots::looper),
    plugin!("midside", superduper_midside),
    plugin!("morph", superduper_morph; crate::shots::morph),
    plugin!("multiband", superduper_multiband),
    plugin!("nam", superduper_nam),
    plugin!("pad", superduper_pad, |s: &d::SharedParams| {
        d::presets::apply(s, &d::presets::PRESETS[1]);
        s.active_preset.store(1, Ordering::Relaxed);
    }, presets(d::presets::PRESETS.len(), d::apply_preset)),
    plugin!("piano", superduper_piano, |s: &d::SharedParams| { d::refresh_library(s); }),
    plugin!("pitch", superduper_pitch),
    plugin!("reverb", superduper_reverb),
    plugin!("sampler", superduper_sampler, crate::shots::sampler, presets(d::presets::PRESETS.len(), d::apply_preset)),
    plugin!("saturator", superduper_saturator),
    plugin!("soothe", superduper_soothe; crate::shots::soothe),
    plugin!("space", superduper_space),
    ("spectrum", spectrum),
    plugin!("stretch", superduper_stretch, crate::shots::stretch, presets(d::presets::PRESETS.len(), d::apply_preset_idx)),
    plugin!("supermass", superduper_supermass),
    plugin!("tune", superduper_tune; crate::shots::tune),
    plugin!("vocal", superduper_vocal),
    plugin!("vocoder", superduper_vocoder, |s: &d::SharedParams| {
        d::presets::apply(s, &d::presets::PRESETS[1]);
        s.active_preset.store(1, Ordering::Relaxed);
        crate::shots::vocoder(s);
    }, presets(); analyze vocoder),
    plugin!("wave", superduper_wave, |s| d::apply_preset(s, 10), presets(d::presets::PRESETS.len(), d::apply_preset)),
    plugin!("wind", superduper_wind, |s| d::apply_preset_idx(s, 1), presets(d::presets::PRESETS.len(), d::apply_preset_idx)),
];

pub(super) fn window(plugin: &str, demo: bool) -> Result<Window, String> {
    WINDOWS.iter().find(|(name, _)| *name == plugin)
        .map(|(_, make)| make(demo))
        .ok_or_else(|| format!("no window for `{plugin}`"))
}

fn formant(shared: superduper_formant::SharedParams) -> Analyze {
    let mut fx = superduper_formant::FormantFx::new(RATE.load(Ordering::Relaxed) as f32);
    Box::new(move |dry, key| {
        let mut out = vec![0.0; dry.len()];
        fx.process_stereo(dry, dry, &mut out, &mut [], key, key, &shared.dsp_params());
        shared.publish_activity(&fx);
    })
}

/// The mouth's trajectory phase, advanced at Mouth Rate as the audio thread does: the vowel pad's
/// cursor runs its circle or figure eight on film (it stood still: nothing advanced the phase).
fn kubyz_mouth(shared: superduper_kubyz::SharedParams) -> Analyze {
    Box::new(move |dry, _| {
        let sr = RATE.load(Ordering::Relaxed) as f32;
        let rate = shared.params[superduper_kubyz::P_MOUTH_RATE].load(Ordering::Relaxed);
        let phase = shared.mouth_phase.load(Ordering::Relaxed) + rate * dry.len() as f32 / sr;
        shared.mouth_phase.store(phase.fract(), Ordering::Relaxed);
    })
}

fn vocoder(shared: superduper_vocoder::SharedParams) -> Analyze {
    use superduper_vocoder::{dsp, Vocoder};
    let mut voc = Box::new(Vocoder::new(RATE.load(Ordering::Relaxed) as f32));
    Box::new(move |dry, key| {
        let params = shared.dsp_params([-1; dsp::MAX_VOICES]);
        let mut out = vec![0.0; dry.len()];
        voc.process_stereo(dry, dry, &mut out, &mut [], key, key, &params);
        shared.publish_activity(&voc, &params);
    })
}

fn spectrum(demo: bool) -> Window {
    use superduper_spectrum as d;
    let shared = d::PluginShared::default().shared_handle();
    if demo { crate::shots::spectrum(&shared); }
    let params = shared.clone();
    let mut gui = d::gui::Headless::new(shared.clone());
    let producer = RefCell::new(gui.connect());
    Window {
        presets: None,
        analyze: None,
        defs: d::PARAMS,
        set: Box::new(move |i, v| params.params[i].store(v, Ordering::Relaxed)),
        push: Box::new(move |x, _, _| {
            shared.scope.push(x);
            let _ = producer.borrow_mut().push(x);
        }),
        tick: Box::new(|_, _| {}),
        draw: Box::new(move |ctx| gui.draw(ctx)),
        style: d::gui::Headless::style,
        size: d::gui::Headless::size(),
    }
}

fn denoise(demo: bool) -> Window {
    use superduper_denoise as d;
    let shared = d::PluginShared::new().shared_handle();
    if demo {
        d::presets::apply(&shared, &d::presets::PRESETS[1]);
        shared.active_preset.store(1, Ordering::Relaxed);
    }
    let (s1, s2, s3) = (shared.clone(), shared.clone(), shared.clone());
    let gui = Rc::new(RefCell::new(d::gui::Headless::new(shared.clone())));
    Window {
        presets: Some(presets!(d, shared, gui;)),
        analyze: None,
        defs: d::PARAMS,
        set: Box::new(move |i, v| s1.params[i].store(v, Ordering::Relaxed)),
        push: Box::new(move |x, _, _| s2.scope.push(x)),
        // Learn going off freezes the profile: the window says it is in use from then on.
        tick: Box::new(move |prev, now| {
            if prev[d::P_LEARN] >= 0.5 && now[d::P_LEARN] < 0.5 {
                s3.has_profile.store(true, Ordering::Relaxed);
            }
        }),
        draw: Box::new(move |ctx| gui.borrow_mut().draw(ctx)),
        style: d::gui::Headless::style,
        size: d::gui::Headless::size(),
    }
}

/// The compressor meters what went in, what came out and the gain it took away. Without a key
/// there is no detector to ask, so the film measures them the way the meter shows them: the
/// peak of each `SCOPE_HOP` samples in and out, and the gain reduction as the ratio of the two
/// envelopes (10 ms) less the makeup gain, never above 0 dB.
fn compressor(demo: bool) -> Window {
    use superduper_compressor as c;
    let shared = c::PluginShared::new().shared_handle();
    if demo {
        c::presets::apply(&shared, &c::presets::PRESETS[1]);
        shared.active_preset.store(1, Ordering::Relaxed);
    }
    let (s1, s2) = (shared.clone(), shared.clone());
    let gui = Rc::new(RefCell::new(c::gui::Headless::new(shared.clone())));
    // peak in, peak out, deepest GR this hop, samples in the hop, envelope in, envelope out
    let acc = RefCell::new((0f32, 0f32, 0f32, 0usize, 0f32, 0f32));
    let sr = RATE.load(Ordering::Relaxed) as f32;
    let detector = RefCell::new(c::Reduction::default());
    let k = (-1.0f32 / (0.010 * sr)).exp();
    let db = |x: f32| 20.0 * x.max(1e-7).log10();
    Window {
        presets: Some(presets!(c, shared, gui;)),
        analyze: None,
        defs: c::PARAMS,
        set: Box::new(move |i, v| s1.params[i].store(v, Ordering::Relaxed)),
        push: Box::new(move |wet, dry, key| {
            let mut a = acc.borrow_mut();
            let (i, o) = (dry.abs(), wet.abs());
            a.4 = i.max(a.4 * k);
            a.5 = o.max(a.5 * k);
            let makeup = s2.params[c::P_MAKEUP].load(Ordering::Relaxed);
            let gr = if let Some(key) = key {
                detector.borrow_mut().keyed(key, sr, &s2).gr_db
            } else if a.4 > 1e-4 { (db(a.5) - db(a.4) - makeup).min(0.0) } else { 0.0 };
            a.0 = a.0.max(i);
            a.1 = a.1.max(o);
            a.2 = a.2.min(gr);
            a.3 += 1;
            s2.scope.push(wet);
            if a.3 >= c::SCOPE_HOP {
                s2.meter.push(db(a.0), db(a.1), a.2);
                for g in [&s2.gain_reduction_db, &s2.gr_rms_db, &s2.gr_peak_db] {
                    g.store(a.2, Ordering::Relaxed);
                }
                (a.0, a.1, a.2, a.3) = (0.0, 0.0, 0.0, 0);
            }
        }),
        tick: Box::new(|_, _| {}),
        draw: Box::new(move |ctx| gui.borrow_mut().draw(ctx)),
        style: c::gui::Headless::style,
        size: c::gui::Headless::size(),
    }
}

/// The sample rate of the render being filmed: a meter that integrates over time (the limiter's
/// BS.1770 loudness) has to know it, and the window is built before the render is read.
static RATE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(48_000);

/// The limiter's readouts come from its processor (BS.1770 loudness and true peak of the output,
/// the gain it takes, the headroom left). Off a render the film measures them itself: loudness and
/// true peak of the render as it plays, the gain reduction as the ratio of the output's envelope to
/// the input's (10 ms) less the input gain, never above 0 dB, and the headroom from the output's peak
/// to the ceiling, each published every 100 ms as the plugin does.
fn limiter(demo: bool) -> Window {
    use superduper_limiter as d;
    use superduper_synth_core::loudness::{LoudnessMeter, TruePeakDetector};
    let shared = d::PluginShared::new().shared_handle();
    if demo {
        d::presets::apply(&shared, &d::presets::PRESETS[1]);
        shared.active_preset.store(1, Ordering::Relaxed);
        crate::shots::limiter(&shared);
    }
    let (s1, s2) = (shared.clone(), shared.clone());
    let gui = Rc::new(RefCell::new(d::gui::Headless::new(shared.clone())));
    let sr = RATE.load(Ordering::Relaxed) as f32;
    let hop = (sr * 0.1) as usize;
    let k = (-1.0f32 / (0.010 * sr)).exp();
    let db = |x: f32| 20.0 * x.max(1e-7).log10();
    // meter, true peak, envelope in, envelope out, deepest GR this hop, peak out this hop, samples
    let acc = RefCell::new((LoudnessMeter::new(sr), TruePeakDetector::new(), 0f32, 0f32, 0f32, 0f32, 0usize));
    Window {
        presets: Some(presets!(d, shared, gui;)),
        analyze: None,
        defs: d::PARAMS,
        set: Box::new(move |i, v| s1.params[i].store(v, Ordering::Relaxed)),
        push: Box::new(move |wet, dry, _| {
            let mut a = acc.borrow_mut();
            a.0.process_mono(wet);
            a.1.process_mono(wet);
            a.2 = dry.abs().max(a.2 * k);
            a.3 = wet.abs().max(a.3 * k);
            let input = s2.params[d::P_INPUT].load(Ordering::Relaxed);
            let gr = if a.2 > 1e-4 { (db(a.3) - db(a.2) - input).min(0.0) } else { 0.0 };
            a.4 = a.4.min(gr);
            a.5 = a.5.max(wet.abs());
            a.6 += 1;
            s2.scope.push(wet);
            if a.6 >= hop {
                let ceiling = s2.params[d::P_CEILING].load(Ordering::Relaxed);
                s2.gain_reduction_db.store(a.4, Ordering::Relaxed);
                s2.headroom_db.store((ceiling - db(a.5)).max(0.0), Ordering::Relaxed);
                s2.lufs_short_term.store(a.0.short_term_lufs(), Ordering::Relaxed);
                s2.lufs_integrated.store(a.0.integrated_lufs(), Ordering::Relaxed);
                s2.true_peak_dbtp.store(a.1.dbtp(), Ordering::Relaxed);
                (a.4, a.5, a.6) = (0.0, 0.0, 0);
            }
        }),
        tick: Box::new(|_, _| {}),
        draw: Box::new(move |ctx| gui.borrow_mut().draw(ctx)),
        style: d::gui::Headless::style,
        size: d::gui::Headless::size(),
    }
}

/// `[[seconds, value]]` breakpoints, linear, clamped outside — as sdsp-chain applies them.
fn at(points: &[(f32, f32)], t: f32) -> f32 {
    let (first, last) = (points[0], points[points.len() - 1]);
    if t <= first.0 {
        return first.1;
    }
    if t >= last.0 {
        return last.1;
    }
    let k = points.windows(2).position(|w| t < w[1].0).unwrap_or(0);
    let (a, b) = (points[k], points[k + 1]);
    a.1 + (b.1 - a.1) * (t - a.0) / (b.0 - a.0).max(1e-6)
}

fn index(defs: &[ParamDef], name: &str) -> Result<usize, String> {
    defs.iter()
        .position(|d| std::str::from_utf8(d.name).is_ok_and(|n| n.eq_ignore_ascii_case(name)))
        .ok_or_else(|| format!("no param `{name}`"))
}

#[derive(Default)]
struct Motion {
    fixed: Vec<(usize, f32)>,
    curves: Vec<(usize, Vec<(f32, f32)>)>,
    preset: Vec<(f32, f32)>,
    current: Option<usize>,
    base: Vec<f32>,
}

impl Motion {
    fn parse(doc: &toml::Value, plugin: &str, w: &Window) -> Result<Self, String> {
        let matches = |entry: &toml::Value, key: &str| entry.get(key).and_then(|p| p.as_str()) == Some(plugin);
        let mut tracks = doc.get("track").and_then(|v| v.as_array()).into_iter().flatten();
        let stage = |parent| {
            toml::Value::get(parent, "stage").and_then(|v| v.as_array()).into_iter().flatten()
                .find(|s| matches(s, "plugin"))
        };
        let track = w.presets.as_ref().and_then(|_| tracks.clone().find(|t| matches(t, "instrument")));
        let st = track.or_else(|| stage(doc)).or_else(|| tracks.find_map(stage))
            .ok_or_else(|| format!("recipe: no track or stage for `{plugin}`"))?;
        let num = |v: &toml::Value| v.as_float().or_else(|| v.as_integer().map(|i| i as f64))
            .map(|f| f as f32).filter(|f| f.is_finite()).ok_or_else(|| format!("{plugin}: expected a number"));
        let mut m = Motion {
            base: w.defs.iter().map(|d| d.default as f32).collect(),
            ..Default::default()
        };
        if let Some(v) = st.get("preset") {
            let index = num(v)?;
            let count = w.presets.as_ref().map_or(0, |p| p.count);
            // A stage's preset is a whole number the chain has checked; a track's is rounded and held to the list.
            if track.is_none() && !(index >= 0. && index.fract() == 0. && (index as usize) < count) {
                return Err(format!("{plugin}: no preset {index}, there are {count}"));
            }
            m.preset = vec![(0., index)];
        }
        let selector = |k: &str| track.is_some() && k.eq_ignore_ascii_case("Preset");
        for (k, v) in st.get("params").and_then(|p| p.as_table()).into_iter().flatten() {
            if selector(k) {
                m.preset = vec![(0., num(v)?)];
            } else {
                let value = match v.as_bool() { Some(b) => b as u8 as f32, None => num(v)? };
                m.fixed.push((index(w.defs, k)?, value));
            }
        }
        for (k, v) in st.get("automate").and_then(|p| p.as_table()).into_iter().flatten() {
            let invalid = || format!("automate `{k}`: [[seconds, value], …]");
            let mut pts = vec![];
            for p in v.as_array().ok_or_else(invalid)? {
                let pair = p.as_array().filter(|p| p.len() == 2).ok_or_else(invalid)?;
                pts.push((num(&pair[0])?, num(&pair[1])?));
            }
            if pts.is_empty() { continue; }
            pts.sort_by(|a, b| a.0.total_cmp(&b.0));
            if selector(k) {
                m.preset = pts;
            } else {
                m.curves.push((index(w.defs, k)?, pts));
            }
        }
        Ok(m)
    }

    fn values(&mut self, t: f32, defs: &[ParamDef], presets: Option<&Presets>) -> Vec<f32> {
        if !self.preset.is_empty() {
            let presets = presets.expect("parse() found them");
            let next = (at(&self.preset, t).round() as usize).min(presets.count - 1);
            if self.current != Some(next) {
                self.base = (presets.recall)(next);
                self.current = Some(next);
            }
        }
        let mut v = self.base.clone();
        for &(i, x) in &self.fixed { v[i] = x; }
        for (i, pts) in &self.curves { v[*i] = at(pts, t); }
        for (x, d) in v.iter_mut().zip(defs) { *x = x.clamp(d.min as f32, d.max as f32); }
        v
    }
}

pub fn run(args: &[String]) -> Result<(), String> {
    let [plugin, recipe, wav, out, rest @ ..] = args else {
        return Err("usage: ui-gallery film <plugin> <recipe.toml> <rendered.wav> <out_dir> [fps] [dry.wav] [--key key.wav]".into());
    };
    let (rest, key_path) = match rest {
        [pos @ .., flag, path] if flag == "--key" => (pos, Some(path)),
        _ => (rest, None),
    };
    if rest.len() > 2 || rest.iter().any(|a| a == "--key") {
        return Err("expected [fps] [dry.wav] [--key key.wav]".into());
    }
    let fps: f32 = rest.first().map(|f| f.parse().map_err(|_| "fps: a number")).transpose()?.unwrap_or(30.0);
    let out = Path::new(out);
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let audio = parse_wav_file(Path::new(wav)).map_err(|e| format!("{wav}: {e}"))?;
    let dry = rest.get(1).map(|d| parse_wav_file(Path::new(d)).map_err(|e| format!("{d}: {e}"))).transpose()?;
    if plugin == "vocoder" && dry.as_ref().is_some_and(|d| d.sample_rate != audio.sample_rate) {
        return Err("vocoder: modulator must match render sample rate".into());
    }
    let key = key_path.map(|path| {
        let wav = parse_wav_file(Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
        if wav.sample_rate != audio.sample_rate {
            return Err(format!("{path}: key must match render rate ({} Hz)", audio.sample_rate));
        }
        Ok(wav)
    }).transpose()?;
    let sr = audio.sample_rate as f32;
    let seconds = audio.frame_count() as f32 / sr;
    RATE.store(audio.sample_rate, Ordering::Relaxed);
    let w = window(plugin, false)?;
    let defs = w.defs;
    let text = std::fs::read_to_string(recipe).map_err(|e| format!("{recipe}: {e}"))?;
    let doc: toml::Value = text.parse().map_err(|e| format!("{recipe}: {e}"))?;
    let mut motion = Motion::parse(&doc, plugin, &w)?;
    let mut values = |t| motion.values(t, defs, w.presets.as_ref());
    let frames = (seconds * fps).floor() as usize;
    let (ww, wh) = w.size;
    let (set, push, tick, style) = (w.set, w.push, w.tick, w.style);
    let mut analyze = w.analyze.filter(|_| match plugin.as_str() {
        "vocoder" => dry.is_some(),
        "kubyz" => true, // its "analysis" is the mouth's phase, no key needed
        _ => key.is_some(),
    });
    let mut main_block = Vec::new();
    let mut key_block = Vec::new();
    let mut draw = w.draw;
    let mut styled = false;
    let mut h = Harness::builder()
        .with_size(egui::vec2(ww as f32, wh as f32))
        .with_pixels_per_point(2.0)
        .with_step_dt(1.0 / fps)
        .wgpu()
        .build_state(
            move |ctx, _: &mut ()| {
                if !styled {
                    style(ctx);
                    styled = true;
                }
                draw(ctx)
            },
            (),
        );
    let mut prev = values(0.0);
    let mut pushed = 0usize;
    for k in 0..frames {
        let t = k as f32 / fps;
        let now = values(t);
        for (i, x) in now.iter().enumerate() {
            set(i, *x);
        }
        tick(&prev, &now);
        prev = now;
        let upto = ((t * sr) as usize).min(audio.frame_count());
        while pushed < upto {
            let wet = audio.read_mono_at(pushed);
            let dry = dry.as_ref().map_or(wet, |d| d.read_mono_at(pushed));
            let side = key.as_ref().map(|k| k.read_stereo_at(pushed));
            push(wet, dry, side);
            if analyze.is_some() {
                main_block.push(dry);
                key_block.push(side.map_or(0.0, |(l, r)| (l + r) * 0.5));
            }
            pushed += 1;
        }
        if let Some(feed) = &mut analyze {
            if !main_block.is_empty() {
                feed(&main_block, &key_block);
                main_block.clear();
                key_block.clear();
            }
        }
        h.step();
        let img = h.render().map_err(|e| format!("render: {e}"))?;
        img.save(out.join(format!("frame-{k:05}.png"))).map_err(|e| e.to_string())?;
    }
    let meta = format!(
        "{{\"fps\": {fps}, \"frames\": {frames}, \"seconds\": {seconds:.3}, \"width\": {}, \"height\": {}}}\n",
        ww * 2,
        wh * 2
    );
    std::fs::write(out.join("film.json"), meta).map_err(|e| e.to_string())?;
    println!("{} frames ({seconds:.2} s at {fps} fps) in {}", frames, out.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follow_displays_the_key_vowel_and_holds_it_in_silence() {
        use superduper_formant as f;
        use superduper_synth_core::formant::{Formant, FORMANT_PRESETS};
        let shared = f::PluginShared::default().shared_handle();
        let doc = r#"
            [[track]]
            instrument = "kubyz"
            [[track.stage]]
            plugin = "formant"
            params = { Mode = 1, Follow = 1, Glide = 22 }
        "#.parse().unwrap();
        let w = window("formant", false).unwrap();
        let mut motion = Motion::parse(&doc, "formant", &w).unwrap();
        for (param, value) in shared.params.iter().zip(motion.values(0.0, w.defs, None)) {
            param.store(value, Ordering::Relaxed);
        }
        let mut feed = formant(shared.clone());
        let mut voice = Formant::default();
        let silence = [0.0; 1600];
        let mut vowel = |idx: usize| {
            let v = &FORMANT_PRESETS[idx];
            for _ in 0..30 {
                let key: Vec<_> = (0..1600).map(|i| {
                    let phase = std::f32::consts::TAU * i as f32 / 320.0;
                    let x = (1..=33).map(|k| (phase * k as f32).sin() / k as f32).sum::<f32>() * 0.3;
                    voice.process(x, x, 48_000.0, v.f, v.bw, v.gain, 1.0).0
                }).collect();
                feed(&silence, &key);
            }
            assert!(shared.track_active.load(Ordering::Relaxed));
            assert!(shared.track_level_db.load(Ordering::Relaxed) > -60.0);
            shared.live_f[1].load(Ordering::Relaxed)
        };
        let a = vowel(1);
        let i = vowel(3);
        eprintln!("Follow F2: /a/ {a:.0} Hz, /i/ {i:.0} Hz");
        assert!(i > a + 500.0);
        for _ in 0..10 { feed(&silence, &silence); }
        assert!(!shared.track_active.load(Ordering::Relaxed));
        assert!((shared.live_f[1].load(Ordering::Relaxed) - i).abs() < 100.0);
    }

    #[test]
    fn compressor_reacts_to_the_external_key() {
        use superduper_compressor as c;
        let shared = c::PluginShared::new().shared_handle();
        shared.params[c::P_THRESHOLD].store(-24.0, Ordering::Relaxed);
        shared.params[c::P_RATIO].store(4.0, Ordering::Relaxed);
        let mut detector = c::Reduction::default();
        let mut gr = 0.0;
        for n in 0..24_000 {
            let x = (n as f32 * std::f32::consts::TAU / 48.0).sin();
            gr = detector.keyed((x, -x), 48_000.0, &shared).gr_db;
        }
        assert!(gr < -6.0, "stereo key cancelled: {gr}");
        for _ in 0..144_000 {
            gr = detector.keyed((0.0, 0.0), 48_000.0, &shared).gr_db;
        }
        assert!(gr > -1.0, "silent key did not release: {gr}");
    }

    #[test]
    fn vocoder_shows_the_dry_modulator() {
        use superduper_vocoder as v;
        let shared = v::PluginShared::default().shared_handle();
        let mut feed = vocoder(shared.clone());
        let voice: Vec<_> = (0..4800).map(|n| (n as f32 * 0.1).sin()).collect();
        let silence = vec![0.0; voice.len()];
        let mut bars = [0.0; v::dsp::MAX_BANDS];
        feed(&silence, &voice);
        shared.viz.read_bars(&mut bars);
        assert!(bars.iter().all(|&x| x == 0.0));
        feed(&voice, &silence);
        shared.viz.read_bars(&mut bars);
        assert!(bars.iter().any(|&x| x > 0.0));
        shared.params[v::P_MODE].store(v::dsp::MODE_SPECTRAL as f32, Ordering::Relaxed);
        feed(&voice, &silence);
        let mut curve = [0.0; v::viz::VIZ_CURVE];
        shared.viz.read_curve(&mut curve);
        assert!(curve.iter().any(|&x| x > 0.0));
    }

    #[test]
    fn wave_values_follow_preset_steps_and_overrides() {
        use superduper_wave::{P_CUTOFF, P_DETUNE, P_PRESET, P_UNISON, P_WT_POS};
        let mut w = window("wave", false).unwrap();
        let doc = r#"
            [[track]]
            instrument = "wave"
            params = { Unison = 2 }
            automate = { Preset = [[0,1],[0.999,1],[1,9]], Cutoff = [[0,200],[2,8000]] }
        "#.parse().unwrap();
        let mut m = Motion::parse(&doc, "wave", &w).unwrap();
        let mut values = |t| m.values(t, w.defs, w.presets.as_ref());
        let ctx = egui::Context::default();
        (w.style)(&ctx);
        let mut shows = |name: &str| {
            let frame = ctx.run(egui::RawInput::default(), |ctx| (w.draw)(ctx));
            frame.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Text(text) if text.galley.text() == name))
        };
        let a = values(0.999);
        assert!(shows("Saw"));
        assert_eq!((a[P_PRESET], a[P_UNISON], a[P_WT_POS]), (1., 2., 0.));
        let b = values(1.);
        assert!(shows("Reese Bass"));
        assert_eq!((b[P_PRESET], b[P_UNISON], b[P_CUTOFF]), (9., 2., 4100.));
        let c = values(2.);
        assert_eq!((c[P_WT_POS], c[P_DETUNE], c[P_CUTOFF]), (0.3, 18., 8000.));
    }

    #[test]
    fn instrument_tracks_recall_fixed_factory_values() {
        for plugin in ["wave", "kubyz", "pad", "drum", "sampler", "wind", "ambient"] {
            let w = window(plugin, false).unwrap();
            let doc = format!("[[track]]\ninstrument='{plugin}'\npreset=0.8").parse().unwrap();
            let mut m = Motion::parse(&doc, plugin, &w).unwrap();
            let v = m.values(0., w.defs, w.presets.as_ref());
            if plugin == "ambient" {
                assert_eq!(v[superduper_ambient::P_ROOT], 55.);
            } else {
                assert_eq!(v[index(w.defs, "Preset").unwrap()], 1., "{plugin}");
            }
        }
    }

    #[test]
    fn a_stage_preset_is_on_the_window_as_in_the_render() {
        let film = |plugin: &str, stage: &str| {
            let w = window(plugin, false).unwrap();
            let doc = format!("[[stage]]\nplugin='{plugin}'\n{stage}").parse().unwrap();
            Motion::parse(&doc, plugin, &w).map(|mut m| m.values(0., w.defs, w.presets.as_ref()))
        };
        // Every effect sdsp-chain renders.
        for plugin in ["eq", "lineq", "compressor", "saturator", "limiter", "midside", "vocal", "filter", "reverb",
            "supermass", "delay", "chorus", "formant", "granular", "stretch", "pitch", "tune", "vocoder", "harmonic",
            "wind", "soothe", "space", "multiband", "morph", "double", "denoise"] {
            let count = window(plugin, false).unwrap().presets.unwrap_or_else(|| panic!("{plugin} has no presets")).count;
            let init = film(plugin, "").unwrap();
            assert!((0..count).any(|n| film(plugin, &format!("preset={n}")).unwrap() != init), "{plugin}: no preset moves a knob");
            assert!(film(plugin, &format!("preset={count}")).is_err(), "{plugin}: preset {count} does not exist");
        }
        let formant = film("formant", "preset=3\nparams={Mix=0.25}").unwrap();
        for (i, v) in superduper_formant::presets::PRESETS[3].values.iter().enumerate() {
            match superduper_formant::PARAMS[i].name {
                b"Mix" => assert_eq!(formant[i], 0.25),
                b"Preset" => assert_eq!(formant[i], 3.),
                _ => assert_eq!(formant[i], *v),
            }
        }
    }

    #[test]
    fn captures_fit_without_scrolling() {
        let mut overflow = vec![];
        for &(name, make) in WINDOWS {
            for demo in [false, true] {
                let mut w = make(demo);
                let ctx = egui::Context::default();
                (w.style)(&ctx);
                let (width, height) = w.size;
                let size = egui::vec2(width as f32, height as f32);
                let mut input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                    events: vec![egui::Event::PointerMoved(egui::pos2(20., size.y - 30.))],
                    ..Default::default()
                };
                input.viewports.get_mut(&egui::ViewportId::ROOT).unwrap().native_pixels_per_point = Some(2.);
                let _ = ctx.run(input.clone(), |ctx| (w.draw)(ctx));
                // ScrollArea clips its children to the viewport, hiding overflow
                // from used_rect. It consumes a wheel step only if it can scroll.
                let _ = ctx.run(input, |ctx| {
                    ctx.input_mut(|i| i.smooth_scroll_delta.y = -0.1);
                    (w.draw)(ctx);
                    if ctx.input(|i| i.smooth_scroll_delta.y == 0.) || ctx.used_rect().bottom() > size.y {
                        overflow.push((name, demo, width, height));
                    }
                });
            }
        }
        assert!(overflow.is_empty(), "{overflow:?}");
    }

    #[test]
    fn breakpoints_are_linear_and_clamped_like_sdsp_chain() {
        let p = [(1.0, 0.0), (3.0, 30.0)];
        assert_eq!(at(&p, 0.0), 0.0);
        assert_eq!(at(&p, 2.0), 15.0);
        assert_eq!(at(&p, 9.0), 30.0);
    }
}
