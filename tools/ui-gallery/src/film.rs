//! `ui-gallery film <plugin> <recipe.toml> <rendered.wav> <out_dir> [fps] [dry.wav]`: the plugin's own
//! window, frame by frame, at work on a render — the "capture" door for a plugin's promo film.
//!
//! The recipe is the sdsp-chain TOML that made `rendered.wav`: the window takes its stage's
//! `params` and follows its `automate` breakpoints (the same `[[seconds, value]]` notation,
//! linear, clamped), so a knob turns on screen exactly as it turned in the render, and the
//! window's analyzer is fed that render's samples at the frame's time (and, for a window that
//! meters its input too, a compressor's, the dry input's: `dry.wav`). Writes
//! `frame-00000.png`… and `film.json` (`{fps, frames, seconds, width, height}`).

use std::path::Path;
use std::sync::atomic::Ordering;

use egui_kittest::Harness;
use superduper_dsp_sdk::clap_helpers::ParamDef;
use superduper_synth_core::wav::parse_wav_file;

/// One plugin as the film sees it: its param table, where its values live, its scope, its window.
pub(super) struct Window {
    defs: &'static [ParamDef],
    set: Box<dyn Fn(usize, f32)>,
    /// One sample of the render (wet) and of the stage's input (dry; the wet one when none is given).
    pub(super) push: Box<dyn Fn(f32, f32)>,
    /// Called once per frame after the params are set (a plugin's own GUI flags, e.g. a learned profile).
    tick: Box<dyn Fn(&[f32], &[f32])>,
    pub(super) draw: Box<dyn FnMut(&egui::Context)>,
    pub(super) style: fn(&egui::Context),
    pub(super) size: (u32, u32),
}

// Film and stills share the same constructors. Only stills select a demo preset.
type Factory = fn(bool) -> Window;

macro_rules! plugin {
    ($slug:literal, $module:ident, $setup:expr) => {
        ($slug, |demo| {
            use $module as d;
            let shared = d::PluginShared::default().shared_handle();
            if demo { ($setup)(&shared); }
            let params = shared.clone();
            let mut gui = d::gui::Headless::new(shared.clone());
            Window {
                defs: d::PARAMS,
                set: Box::new(move |i, v| params.params[i].store(v, Ordering::Relaxed)),
                push: Box::new(move |x, _| shared.scope.push(x)),
                tick: Box::new(|_, _| {}),
                draw: Box::new(move |ctx| gui.draw(ctx)),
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
        })
    };
}

pub(super) const WINDOWS: &[(&str, Factory)] = &[
    plugin!("ambient", superduper_ambient),
    plugin!("audio2midi", superduper_audio2midi, crate::shots::midi),
    plugin!("chorus", superduper_chorus, |s: &d::SharedParams| {
        d::presets::apply(s, &d::presets::PRESETS[6]);
        s.active_preset.store(6, Ordering::Relaxed);
    }),
    ("compressor", compressor),
    plugin!("delay", superduper_delay),
    ("denoise", denoise),
    plugin!("double", superduper_double; crate::shots::double),
    plugin!("drum", superduper_drum),
    plugin!("eq", superduper_eq),
    plugin!("filter", superduper_filter),
    plugin!("formant", superduper_formant, |s| d::apply_preset_idx(s, 1)),
    plugin!("granular", superduper_granular, crate::shots::granular),
    plugin!("harmonic", superduper_harmonic; crate::shots::harmonic),
    plugin!("kubyz", superduper_kubyz, |s| d::apply_preset_idx(s, 1)),
    ("limiter", limiter),
    plugin!("lineq", superduper_lineq),
    plugin!("looper", superduper_looper, crate::shots::looper),
    plugin!("midside", superduper_midside),
    plugin!("morph", superduper_morph; crate::shots::morph),
    plugin!("multiband", superduper_multiband),
    plugin!("nam", superduper_nam),
    plugin!("pad", superduper_pad),
    plugin!("pitch", superduper_pitch),
    plugin!("reverb", superduper_reverb),
    plugin!("sampler", superduper_sampler, crate::shots::sampler),
    plugin!("saturator", superduper_saturator),
    plugin!("soothe", superduper_soothe; crate::shots::soothe),
    plugin!("space", superduper_space),
    ("spectrum", spectrum),
    plugin!("stretch", superduper_stretch, crate::shots::stretch),
    plugin!("supermass", superduper_supermass),
    plugin!("tune", superduper_tune; crate::shots::tune),
    plugin!("vocal", superduper_vocal),
    plugin!("vocoder", superduper_vocoder; crate::shots::vocoder),
    plugin!("wave", superduper_wave, |s| d::apply_preset(s, 10)),
    plugin!("wind", superduper_wind, |s| d::apply_preset_idx(s, 1)),
];

pub(super) fn window(plugin: &str, demo: bool) -> Result<Window, String> {
    WINDOWS.iter().find(|(name, _)| *name == plugin)
        .map(|(_, make)| make(demo))
        .ok_or_else(|| format!("no window for `{plugin}`"))
}

fn spectrum(demo: bool) -> Window {
    use std::cell::RefCell;
    use superduper_spectrum as d;
    let shared = d::PluginShared::default().shared_handle();
    if demo { crate::shots::spectrum(&shared); }
    let params = shared.clone();
    let mut gui = d::gui::Headless::new(shared.clone());
    let producer = RefCell::new(gui.connect());
    Window {
        defs: d::PARAMS,
        set: Box::new(move |i, v| params.params[i].store(v, Ordering::Relaxed)),
        push: Box::new(move |x, _| {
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
    let mut gui = d::gui::Headless::new(shared);
    Window {
        defs: d::PARAMS,
        set: Box::new(move |i, v| s1.params[i].store(v, Ordering::Relaxed)),
        push: Box::new(move |x, _| s2.scope.push(x)),
        // Learn going off freezes the profile: the window says it is in use from then on.
        tick: Box::new(move |prev, now| {
            if prev[d::P_LEARN] >= 0.5 && now[d::P_LEARN] < 0.5 {
                s3.has_profile.store(true, Ordering::Relaxed);
            }
        }),
        draw: Box::new(move |ctx| gui.draw(ctx)),
        style: d::gui::Headless::style,
        size: d::gui::Headless::size(),
    }
}

/// The compressor meters what went in, what came out and the gain it took away. Off a render
/// there is no detector to ask, so the film measures them the way the meter shows them: the
/// peak of each `SCOPE_HOP` samples in and out, and the gain reduction as the ratio of the two
/// envelopes (10 ms) less the makeup gain, never above 0 dB.
fn compressor(demo: bool) -> Window {
    use std::cell::RefCell;
    use superduper_compressor as c;
    let shared = c::PluginShared::new().shared_handle();
    if demo {
        c::presets::apply(&shared, &c::presets::PRESETS[1]);
        shared.active_preset.store(1, Ordering::Relaxed);
    }
    let (s1, s2) = (shared.clone(), shared.clone());
    let mut gui = c::gui::Headless::new(shared);
    if demo { gui.set_scope_visible(false); }
    // peak in, peak out, deepest GR this hop, samples in the hop, envelope in, envelope out
    let acc = RefCell::new((0f32, 0f32, 0f32, 0usize, 0f32, 0f32));
    let k = (-1.0f32 / (0.010 * 48_000.0)).exp();
    let db = |x: f32| 20.0 * x.max(1e-7).log10();
    Window {
        defs: c::PARAMS,
        set: Box::new(move |i, v| s1.params[i].store(v, Ordering::Relaxed)),
        push: Box::new(move |wet, dry| {
            let mut a = acc.borrow_mut();
            let (i, o) = (dry.abs(), wet.abs());
            a.4 = i.max(a.4 * k);
            a.5 = o.max(a.5 * k);
            let makeup = s2.params[c::P_MAKEUP].load(Ordering::Relaxed);
            let gr = if a.4 > 1e-4 { (db(a.5) - db(a.4) - makeup).min(0.0) } else { 0.0 };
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
        draw: Box::new(move |ctx| gui.draw(ctx)),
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
    use std::cell::RefCell;
    use superduper_limiter as d;
    use superduper_synth_core::loudness::{LoudnessMeter, TruePeakDetector};
    let shared = d::PluginShared::new().shared_handle();
    if demo {
        d::presets::apply(&shared, &d::presets::PRESETS[1]);
        shared.active_preset.store(1, Ordering::Relaxed);
        crate::shots::limiter(&shared);
    }
    let (s1, s2) = (shared.clone(), shared.clone());
    let mut gui = d::gui::Headless::new(shared);
    let sr = RATE.load(Ordering::Relaxed) as f32;
    let hop = (sr * 0.1) as usize;
    let k = (-1.0f32 / (0.010 * sr)).exp();
    let db = |x: f32| 20.0 * x.max(1e-7).log10();
    // meter, true peak, envelope in, envelope out, deepest GR this hop, peak out this hop, samples
    let acc = RefCell::new((LoudnessMeter::new(sr), TruePeakDetector::new(), 0f32, 0f32, 0f32, 0f32, 0usize));
    Window {
        defs: d::PARAMS,
        set: Box::new(move |i, v| s1.params[i].store(v, Ordering::Relaxed)),
        push: Box::new(move |wet, dry| {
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
        draw: Box::new(move |ctx| gui.draw(ctx)),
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

/// The plugin's stage of the recipe: fixed values and automation curves, by param index.
type Curves = Vec<(usize, Vec<(f32, f32)>)>;
fn stage(recipe: &Path, plugin: &str, defs: &[ParamDef]) -> Result<(Vec<(usize, f32)>, Curves), String> {
    let text = std::fs::read_to_string(recipe).map_err(|e| format!("{}: {e}", recipe.display()))?;
    let doc: toml::Value = text.parse().map_err(|e| format!("{}: {e}", recipe.display()))?;
    let stages = doc.get("stage").and_then(|s| s.as_array()).ok_or("recipe: no [[stage]]")?;
    let st = stages
        .iter()
        .find(|s| s.get("plugin").and_then(|p| p.as_str()) == Some(plugin))
        .ok_or_else(|| format!("recipe: no stage for `{plugin}`"))?;
    let num = |v: &toml::Value| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)).map(|f| f as f32);
    let mut fixed = vec![];
    for (k, v) in st.get("params").and_then(|p| p.as_table()).into_iter().flatten() {
        fixed.push((index(defs, k)?, num(v).ok_or_else(|| format!("param `{k}`: a number"))?));
    }
    let mut curves = vec![];
    for (k, v) in st.get("automate").and_then(|p| p.as_table()).into_iter().flatten() {
        let pts: Vec<(f32, f32)> = v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let p = p.as_array()?;
                Some((num(p.first()?)?, num(p.get(1)?)?))
            })
            .collect();
        if pts.is_empty() {
            return Err(format!("automate `{k}`: [[seconds, value], …]"));
        }
        curves.push((index(defs, k)?, pts));
    }
    Ok((fixed, curves))
}

pub fn run(args: &[String]) -> Result<(), String> {
    let [plugin, recipe, wav, out, rest @ ..] = args else {
        return Err("usage: ui-gallery film <plugin> <recipe.toml> <rendered.wav> <out_dir> [fps] [dry.wav]".into());
    };
    let fps: f32 = rest.first().map(|f| f.parse().map_err(|_| "fps: a number")).transpose()?.unwrap_or(30.0);
    let out = Path::new(out);
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let audio = parse_wav_file(Path::new(wav)).map_err(|e| format!("{wav}: {e}"))?;
    let dry = rest.get(1).map(|d| parse_wav_file(Path::new(d)).map_err(|e| format!("{d}: {e}"))).transpose()?;
    let sr = audio.sample_rate as f32;
    let seconds = audio.frame_count() as f32 / sr;
    RATE.store(audio.sample_rate, Ordering::Relaxed);
    let w = window(plugin, false)?;
    let defs = w.defs;
    let (fixed, curves) = stage(Path::new(recipe), plugin, defs)?;
    let values = |t: f32| -> Vec<f32> {
        let mut v: Vec<f32> = defs.iter().map(|d| d.default as f32).collect();
        for &(i, x) in &fixed {
            v[i] = x;
        }
        for (i, pts) in &curves {
            v[*i] = at(pts, t);
        }
        v
    };
    let frames = (seconds * fps).floor() as usize;
    let (ww, wh) = w.size;
    let (set, push, tick, style) = (w.set, w.push, w.tick, w.style);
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
            let dry = dry.as_ref().filter(|d| pushed < d.frame_count()).map_or(wet, |d| d.read_mono_at(pushed));
            push(wet, dry);
            pushed += 1;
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
    fn breakpoints_are_linear_and_clamped_like_sdsp_chain() {
        let p = [(1.0, 0.0), (3.0, 30.0)];
        assert_eq!(at(&p, 0.0), 0.0);
        assert_eq!(at(&p, 2.0), 15.0);
        assert_eq!(at(&p, 9.0), 30.0);
    }
}
