//! Generation in layers, harmony first; each layer reads only the layers below.
//!
//! 1. harmony — a progression per section from its role, the mode and the style;
//! 2. bass — chord roots on every downbeat, the style's rhythm, approach notes;
//! 3. melody — the motif in scale degrees, restated per bar group and varied,
//!    chord tones on strong beats, the motif's own notes (passing) on weak ones;
//! 4. drums — the style's pattern for the section's energy, a fill on the last
//!    bar before every section change.
//!
//! Every layer has its own seed; a locked pattern is never rewritten.

use crate::arc::Arc;
use crate::model::*;
use crate::style::{self, Style};
use crate::theory::{parse_roman, roman_of_name, Key};

/// SplitMix64: small, seedable, stable across platforms.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64, salt: &str) -> Self {
        let mut h = seed ^ 0x9E37_79B9_7F4A_7C15;
        for b in salt.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01B3);
        }
        Rng(h)
    }
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
}

/// Input of the melody layer: a theme's motif or none (then one is made).
#[derive(Clone, Debug, Default)]
pub struct Theme {
    pub name: String,
    pub key: Option<Key>,
    pub bpm: Option<f64>,
    pub chords: Vec<String>,
    /// A library progression by id (`progressions::by_id`): wins over the style.
    pub progression: Option<String>,
    /// A mood tag: one library entry of the key's mode, preferring the section's role.
    pub mood: Option<String>,
    /// A groove id (`grooves::by_id`): replaces the style's groove on every energy level.
    pub groove: Option<String>,
    pub motif: Vec<MotifNote>,
}

impl Theme {
    /// sdsp-score theme.json (or an OpenSoundtrack theme): key, mode, bpm, chords, motif.
    pub fn from_value(v: &serde_json::Value) -> anyhow::Result<Theme> {
        let key = v
            .get("key")
            .and_then(|k| k.as_str())
            .map(|k| Key::new(k, v.get("mode").and_then(|m| m.as_str()).unwrap_or("minor")));
        if let Some(k) = &key {
            crate::legacy::theme::key_pc(&k.tonic).map_err(anyhow::Error::msg)?;
        }
        let chords = v
            .get("chords")
            .and_then(|c| c.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let motif: Vec<MotifNote> = match v.get("motif") {
            Some(m) => serde_json::from_value(m.clone())?,
            None => vec![],
        };
        let text = |k: &str| v.get(k).and_then(|x| x.as_str()).map(String::from);
        let (progression, mood) = (text("progression"), text("mood"));
        let groove = text("groove");
        if let Some(g) = &groove {
            crate::grooves::require(g).map_err(|e| anyhow::anyhow!("theme {e}"))?;
        }
        if let Some(p) = &progression {
            if crate::progressions::by_id(p).is_none() {
                let ids: Vec<&str> = crate::progressions::library()
                    .iter()
                    .map(|p| p.id.as_str())
                    .collect();
                anyhow::bail!(
                    "theme progression «{p}» is not in the library ({})",
                    ids.join(", ")
                );
            }
        }
        if let Some(m) = &mood {
            if crate::progressions::by_mood(m).is_empty() {
                anyhow::bail!(
                    "theme mood «{m}» is not a library mood ({})",
                    crate::progressions::moods().join(", ")
                );
            }
        }
        Ok(Theme {
            name: v
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("theme")
                .into(),
            key,
            bpm: v.get("bpm").and_then(|b| b.as_f64()),
            chords,
            progression,
            mood,
            groove,
            motif,
        })
    }
}

fn mode(key: &Key) -> &'static str {
    if key.minor() {
        "minor"
    } else {
        "major"
    }
}

/// Where a section's progression came from; decides what is laid over it.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    Chords,
    Library,
    Model,
    Style,
}

/// The theme's own choice from the progression library: `progression` (an id),
/// else `mood` (an entry of the key's mode that suits the role).
fn theme_progression(theme: &Theme, mode: &str, role: &str, rng: &mut Rng) -> Option<Vec<String>> {
    if let Some(p) = theme
        .progression
        .as_deref()
        .and_then(crate::progressions::by_id)
    {
        return Some(p.numerals.clone());
    }
    let mood = theme.mood.as_deref()?;
    crate::progressions::pick_by_mood(mood, mode, role, rng).map(|p| p.numerals.clone())
}

/// The statistical model a style opts into, for a role its own table is silent about.
fn model_for(st: &Style, mode: &str, role: &str) -> Option<&'static crate::progressions::Model> {
    if st.has_entry(mode, role) {
        return None;
    }
    crate::progressions::model(st.progressions_from.as_deref()?)
}

/// Harmony pattern for a section, one chord per bar. Precedence: the theme's
/// `chords`, its `progression` / `mood` from the library, the style's table for
/// this role (through its like chain), the model the style opts into with
/// `progressions_from`, the style's `default`.
pub fn harmony(
    id: &str,
    role: &str,
    bars: u32,
    energy: f64,
    key: &Key,
    st: &Style,
    theme: &Theme,
    last: bool,
    seed: u64,
) -> Pattern {
    let mut rng = Rng::new(seed, id);
    let m = mode(key);
    let (mut prog, source) = if !theme.chords.is_empty() {
        let chords = theme
            .chords
            .iter()
            .filter_map(|c| roman_of_name(c, key).ok())
            .collect();
        (chords, Source::Chords)
    } else if let Some(p) = theme_progression(theme, m, role, &mut rng) {
        (p, Source::Library)
    } else if let Some(model) = model_for(st, m, role) {
        let n = if bars >= 8 {
            8
        } else if bars >= 4 {
            4
        } else {
            bars.max(1)
        };
        let s = rng.next();
        (
            model.sample_with(role, m, n as usize, s, last),
            Source::Model,
        )
    } else {
        let opts = st.progressions_for(m, role);
        (opts[rng.below(opts.len())].clone(), Source::Style)
    };
    if prog.is_empty() {
        prog = vec!["I".into()];
    }
    let pb = bars.clamp(1, prog.len().min(8) as u32);
    prog.truncate(pb as usize);
    if source == Source::Style
        && energy < 0.6
        && pb >= 3
        && crate::vocab::role(role).is_some_and(|r| r.tension)
    {
        if let Some(b) = st.borrowed.get(m).filter(|b| !b.is_empty()) {
            prog[2] = b[rng.below(b.len())].clone();
        }
    }
    // a picked progression and a sampled one are whole: no cadence laid over them
    if last && pb >= 2 && matches!(source, Source::Chords | Source::Style) {
        if let Some(c) = st.cadences.get(m).filter(|c| !c.is_empty()) {
            let cad = &c[rng.below(c.len())];
            let n = prog.len();
            for (i, ch) in cad.iter().rev().enumerate() {
                if i < n {
                    prog[n - 1 - i] = ch.clone();
                }
            }
        }
    }
    let mut p = Pattern::new(id, "harmony", pb, Origin::Generated);
    p.seed = seed;
    p.chords = prog
        .iter()
        .enumerate()
        .map(|(i, d)| ChordEv {
            beat: i as f64 * 4.0,
            beats: 4.0,
            degree: d.clone(),
            name: String::new(),
            label: String::new(),
        })
        .collect();
    p
}

/// The bass note of a chord: its slash bass, else its root.
fn root_deg(degree: &str) -> (i32, i32) {
    parse_roman(degree)
        .map(|r| r.bass_degree())
        .unwrap_or((1, 0))
}

/// Chord at a beat inside a harmony pattern.
pub fn chord_at<'a>(h: &'a Pattern, beat: f64) -> Option<&'a ChordEv> {
    h.chords
        .iter()
        .rev()
        .find(|c| c.beat <= beat + 1e-9)
        .or(h.chords.first())
}

/// Bass from the chords: the root on every downbeat, the style's rhythm, an
/// approach step into the next chord.
pub fn bass(id: &str, h: &Pattern, energy: f64, st: &Style, seed: u64) -> Pattern {
    let mut rng = Rng::new(seed, id);
    let rhythm = st.bass_rhythm(energy).to_vec();
    let mut p = Pattern::new(id, "bass", h.bars, Origin::Generated);
    p.seed = seed;
    p.over = Some(h.id.clone());
    let fold = |d: i32| if d >= 6 { d - 7 } else { d };
    for bar in 0..h.bars {
        let b0 = bar as f64 * 4.0;
        let Some(ch) = chord_at(h, b0) else { continue };
        let (deg, acc) = root_deg(&ch.degree);
        let next = chord_at(h, b0 + 4.0)
            .filter(|n| n.beat > b0 + 1e-9)
            .or_else(|| h.chords.first());
        for (i, &on) in rhythm.iter().enumerate() {
            let dur = rhythm.get(i + 1).copied().unwrap_or(4.0) - on;
            let last = i + 1 == rhythm.len() && i > 0;
            let (d, a) = if on == 0.0 {
                (fold(deg), acc)
            } else if last && st.bass.approach {
                let (nd, _) = next.map(|n| root_deg(&n.degree)).unwrap_or((deg, acc));
                (fold(nd) - 1, 0)
            } else if rng.below(3) == 0 {
                (fold(deg) + 4, acc)
            } else {
                (fold(deg), acc)
            };
            p.notes.push(PNote {
                beat: b0 + on,
                dur: dur * 0.9,
                deg: d,
                acc: a,
                vel: if on == 0.0 { 100 } else { 84 },
                gm: None,
            });
        }
    }
    p
}

fn motif_for(theme: &Theme, st: &Style, rng: &mut Rng) -> Vec<MotifNote> {
    if !theme.motif.is_empty() {
        return theme.motif.clone();
    }
    let cell = &st.melody.rhythms[rng.below(st.melody.rhythms.len())];
    let mut d = [1, 3, 5][rng.below(3)];
    cell.iter()
        .map(|b| {
            let n = MotifNote { deg: d, beats: *b };
            d = (d + [-2, -1, 1, 2][rng.below(4)]).clamp(-1, 8);
            n
        })
        .collect()
}

/// Chord-tone degree nearest `deg` for a chord in `key` (with an accidental
/// when the chord borrows a tone, e.g. the raised 7th of V in minor).
fn snap_to_chord(deg: i32, ch: &ChordEv, key: &Key) -> (i32, i32) {
    let Ok(r) = parse_roman(&ch.degree) else {
        return (deg, 0);
    };
    let pcs = r.pcs(key);
    for off in [0, -1, 1, -2, 2, -3, 3] {
        let d = deg + off;
        let pc = (key.pc() + key.degree_semis(d)).rem_euclid(12);
        if pcs.contains(&pc) {
            return (d, 0);
        }
        for acc in [1, -1] {
            if pcs.contains(&(pc + acc).rem_euclid(12)) && off == 0 {
                return (d, acc);
            }
        }
    }
    (deg, 0)
}

/// [`snap_to_chord`] for the texture generators.
pub fn snap_to_chord_pub(deg: i32, ch: &ChordEv, key: &Key) -> (i32, i32) {
    snap_to_chord(deg, ch, key)
}

pub fn is_strong(beat_in_bar: f64) -> bool {
    (beat_in_bar - 0.0).abs() < 1e-9 || (beat_in_bar - 2.0).abs() < 1e-9
}

/// Melody from the chords and the scale: the motif restated every bar group,
/// varied (sequence, inversion) per statement, chord tones on strong beats.
pub fn melody(id: &str, h: &Pattern, key: &Key, theme: &Theme, st: &Style, seed: u64) -> Pattern {
    let mut rng = Rng::new(seed, id);
    let motif = motif_for(theme, st, &mut rng);
    let mut p = Pattern::new(id, "melody", h.bars, Origin::Generated);
    p.seed = seed;
    p.over = Some(h.id.clone());
    let len: f64 = motif.iter().map(|m| m.beats).sum();
    let span = ((len / 4.0).ceil().max(1.0)) * 4.0;
    let total = h.beats();
    let step = if rng.below(2) == 0 { 1 } else { -1 };
    let mut k = 0;
    let mut t0 = 0.0;
    let mut statements = vec![];
    while t0 < total - 1e-9 {
        statements.push(t0);
        let first = motif[0].deg;
        let mut t = t0;
        for m in &motif {
            if t >= total - 1e-9 {
                break;
            }
            let d = match k % 3 {
                0 => m.deg,
                1 => m.deg + step,
                _ => 2 * first - m.deg,
            };
            let (deg, acc) = match chord_at(h, t) {
                Some(ch) if is_strong(t % 4.0) => snap_to_chord(d, ch, key),
                _ => (d, 0),
            };
            // one spelling per pitch: an accidental only off the scale
            let (deg, acc) = key.to_degree(key.degree_semis(deg) + acc);
            p.notes.push(PNote {
                beat: t,
                dur: (m.beats * 0.95).min(total - t),
                deg,
                acc,
                vel: if (t % 4.0).abs() < 1e-9 { 96 } else { 84 },
                gm: None,
            });
            t += m.beats;
        }
        k += 1;
        t0 += span;
    }
    p.extra
        .insert("statements".into(), serde_json::json!(statements));
    p
}

/// One bar of drums from the style's pattern for this energy.
pub fn drums(id: &str, energy: f64, st: &Style, seed: u64) -> Pattern {
    drums_with(id, energy, st, seed, None)
}

/// As [`drums`], with a theme's groove (a library id) in place of the style's
/// own for every level: the style's explicit parts then do not play.
pub fn drums_with(
    id: &str,
    energy: f64,
    st: &Style,
    seed: u64,
    theme_groove: Option<&str>,
) -> Pattern {
    let mut p = Pattern::new(id, "drums", 1, Origin::Generated);
    p.seed = seed;
    let mut rng = Rng::new(seed, id);
    let level = style::level(energy);
    let lv = st.drums.get(level);
    // a theme groove that is not in the library is ignored, never silence
    let theme_groove = theme_groove.filter(|g| crate::grooves::by_id(g).is_some());
    if let Some(lv) = lv.filter(|_| theme_groove.is_none()) {
        for (part, beats) in &lv.parts {
            for &b in beats {
                let base: u8 = match part.as_str() {
                    "kick" => 100,
                    "snare" | "clap" => 92,
                    "crash" | "tom" | "tom_low" | "tom_high" => 96,
                    _ => 64,
                };
                let vel = base.saturating_add((rng.below(9) as u8).saturating_sub(4));
                p.notes.push(PNote {
                    beat: b,
                    dur: 0.25,
                    deg: 0,
                    acc: 0,
                    vel,
                    gm: Some(style::drum_gm(part)),
                });
            }
        }
    }
    let gid = theme_groove.or(lv.and_then(|l| l.groove.as_deref()));
    if let Some(g) = gid.and_then(crate::grooves::by_id) {
        let hits = groove_hits(g, lv, level, rng.next());
        p.bars = g.bars as u32;
        p.notes.extend(hits.into_iter().map(|h| PNote {
            beat: h.beat,
            dur: 0.25,
            deg: 0,
            acc: 0,
            vel: h.vel,
            gm: Some(style::drum_gm(&h.part)),
        }));
    }
    p.notes
        .sort_by(|a, b| a.beat.total_cmp(&b.beat).then(a.gm.cmp(&b.gm)));
    p
}

/// A level's groove realised for one pass: morphed towards its `mix`, thinned
/// or thickened by `density` (by energy level when the style says nothing),
/// dressed with its `feel`.
fn groove_hits(
    g: &crate::grooves::Groove,
    lv: Option<&style::DrumLevel>,
    level: &str,
    seed: u64,
) -> Vec<crate::grooves::Hit> {
    use crate::grooves as gr;
    let mut g = g.clone();
    if let Some(m) = lv.and_then(|l| l.mix.as_ref()) {
        if let Some(Ok(mixed)) = gr::by_id(&m.with).map(|w| gr::mix(&g, w, m.t)) {
            g = mixed;
        }
    }
    let by_energy = match level {
        "low" => 0.4,
        "mid" => 0.5,
        _ => 0.7,
    };
    let density = lv.and_then(|l| l.density).unwrap_or(by_energy);
    let hits = gr::realise(&g, g.bars, seed, density);
    match lv.and_then(|l| l.feel.as_deref()).and_then(gr::by_id) {
        Some(feel) => gr::apply_feel(&hits, feel),
        None => hits,
    }
}

/// Pattern ids are shared by sections with the same role and length: two
/// choruses use one pooled chorus pattern, as in REAPER.
fn pid(role: &str, pb: u32, layer: &str) -> String {
    if pb == 4 {
        format!("{role}-{layer}")
    } else {
        format!("{role}{pb}-{layer}")
    }
}

/// Realise an Arc with a theme in a style at a tempo: the whole Arrangement.
pub fn build(arc: &Arc, theme: &Theme, st: &Style, bpm: f64, seeds: Seeds) -> Arrangement {
    build_with_tempo(arc, theme, st, crate::tempo::TempoMap::constant(bpm), seeds)
}

/// As [`build`], on a given tempo map (signature changes included).
pub fn build_with_tempo(
    arc: &Arc,
    theme: &Theme,
    st: &Style,
    tempo: crate::tempo::TempoMap,
    seeds: Seeds,
) -> Arrangement {
    build_keeping(arc, theme, st, tempo, seeds, &Default::default())
}

/// The same piece in another style: the old arrangement's harmony and melody
/// patterns (the theme: its key, chords and motif) are kept as they are, and
/// the style re-derives only what plays around them (bass, textures, drums)
/// and how it sounds. The tempo map stays the old one.
pub fn restyle(old: &Arrangement, arc: &Arc, st: &Style) -> Arrangement {
    let keep: std::collections::BTreeMap<String, Pattern> = old
        .patterns
        .iter()
        .filter(|(_, p)| p.layer == "harmony" || p.layer == "melody")
        .map(|(k, p)| (k.clone(), p.clone()))
        .collect();
    let theme = Theme {
        name: old.title.clone(),
        key: Some(old.key.clone()),
        bpm: None,
        chords: old.choices.chords.clone(),
        progression: old.choices.progression.clone(),
        mood: old.choices.mood.clone(),
        groove: old.choices.groove.clone(),
        motif: old.motif.clone(),
    };
    let mut arr = build_keeping(arc, &theme, st, old.tempo.clone(), old.seeds.clone(), &keep);
    // the melody plays where it played before, whatever the style's energy rule says
    for (s, o) in arr.sections.iter_mut().zip(&old.sections) {
        if let Some(m) = o.lanes.get("melody") {
            s.lanes.entry("melody".into()).or_insert_with(|| m.clone());
        }
    }
    arr.title = old.title.clone();
    arr
}

fn build_keeping(
    arc: &Arc,
    theme: &Theme,
    st: &Style,
    tempo: crate::tempo::TempoMap,
    seeds: Seeds,
    keep: &std::collections::BTreeMap<String, Pattern>,
) -> Arrangement {
    let bpm = tempo.points.first().map(|p| p.bpm).unwrap_or(120.0);
    let key = theme.key.clone().unwrap_or_else(|| Key::new("C", "minor"));
    let mut arr = Arrangement::new(&arc.title, key.clone(), bpm);
    arr.tempo = tempo;
    arr.arc = Some(arc.id.clone());
    arr.style = st.name.clone();
    arr.seeds = seeds;
    arr.motif = theme.motif.clone();
    arr.choices = ThemeChoices {
        chords: theme.chords.clone(),
        progression: theme.progression.clone(),
        mood: theme.mood.clone(),
        groove: theme.groove.clone(),
    };
    arr.patterns
        .extend(keep.iter().map(|(k, p)| (k.clone(), p.clone())));
    arr.render_key = Some(RenderKey {
        seed: arr.seeds.melody,
        engine: crate::doc::ENGINE.into(),
        engine_major: crate::doc::ENGINE_MAJOR,
        sample_rate: 48000,
        palette_version: crate::doc::VERSION.into(),
    });
    let n = arc.sections.len();
    let mut bar0 = 0u32;
    for (i, s) in arc.sections.iter().enumerate() {
        let sec_beats = arr.tempo.bar_to_beats(bar0 + s.bars) - arr.tempo.bar_to_beats(bar0);
        bar0 += s.bars;
        let skey = if s.key_move != 0 {
            Some(key.moved(s.key_move))
        } else {
            None
        };
        let k = skey.clone().unwrap_or_else(|| key.clone());
        let pb_h = s
            .bars
            .min(if theme.chords.is_empty() {
                4
            } else {
                theme.chords.len().min(8) as u32
            })
            .max(1);
        let hid = pid(&s.role, pb_h, "harmony");
        if !arr.patterns.contains_key(&hid) {
            let h = harmony(
                &hid,
                &s.role,
                s.bars,
                s.energy,
                &k,
                st,
                theme,
                i + 1 == n,
                arr.seeds.harmony,
            );
            arr.patterns.insert(hid.clone(), h);
        }
        let h = arr.patterns[&hid].clone();
        let mut lanes = std::collections::BTreeMap::new();
        let layers = s.layers_or_default();
        let fit = |pb: u32| -> Clip {
            let reps = s.bars.div_ceil(pb);
            let mut c = Clip::of("", reps);
            if reps * pb != s.bars || (sec_beats - s.bars as f64 * 4.0).abs() > 1e-9 {
                c.length = Some(sec_beats);
            }
            c
        };
        for layer in &layers {
            let (pid_, pat) = match layer.as_str() {
                "harmony" => (hid.clone(), None),
                "bass" => {
                    let id = pid(&s.role, h.bars, "bass");
                    (
                        id.clone(),
                        Some(bass(&id, &h, s.energy, st, arr.seeds.bass)),
                    )
                }
                "melody" => {
                    let id = pid(&s.role, h.bars, "melody");
                    (
                        id.clone(),
                        Some(melody(&id, &h, &k, theme, st, arr.seeds.melody)),
                    )
                }
                "drums" => {
                    let id = format!("drums-{}", style::level(s.energy));
                    (
                        id.clone(),
                        Some(drums_with(
                            &id,
                            s.energy,
                            st,
                            arr.seeds.drums,
                            theme.groove.as_deref(),
                        )),
                    )
                }
                _ => continue,
            };
            if let Some(p) = pat {
                arr.patterns.entry(pid_.clone()).or_insert(p);
            }
            let pb = arr.patterns[&pid_].bars;
            let mut c = fit(pb);
            c.pattern = pid_;
            if layer == "drums" && i + 1 < n {
                c.variation = Some(Variation {
                    every: c.repeats,
                    transform: "fill".into(),
                });
            }
            lanes.insert(layer.clone(), vec![c]);
        }
        // the style's textures for this section's role (else its energy level)
        for kind in st.textures_for(&s.role, s.energy) {
            if lanes.contains_key(&kind) {
                continue;
            }
            let id = pid(&s.role, h.bars, &kind);
            let fig = st.figures.get(&kind).map(Vec::as_slice);
            let Some(p) = crate::textures::texture_with(&kind, &id, &h, &k, s.energy, fig) else {
                continue;
            };
            arr.patterns.entry(id.clone()).or_insert(p);
            let mut c = fit(h.bars);
            c.pattern = id;
            lanes.insert(kind, vec![c]);
        }
        arr.sections.push(Section {
            id: s.id.clone(),
            role: s.role.clone(),
            bars: s.bars,
            energy: s.energy,
            energy_label: String::new(),
            key: skey,
            lanes,
            reaper: None,
            extra: {
                let mut e = s.extra.clone();
                if s.slots != crate::arc::SlotLayout::default() {
                    e.insert(
                        "slots".into(),
                        serde_json::to_value(&s.slots).unwrap_or_default(),
                    );
                }
                e
            },
        });
    }
    let starts = arr.section_bars();
    for (i, s) in arr.sections.iter().enumerate() {
        arr.markers.push(Marker {
            id: format!("m-{}", s.id),
            kind: MarkerKind::Music,
            name: s.role.clone(),
            beat: Some(arr.tempo.bar_to_beats(starts[i])),
            secs: None,
            reaper: None,
            extra: Default::default(),
        });
    }
    for m in &arc.marks {
        if let Some(beat) = arc.mark_beats(m, &arr) {
            arr.markers.push(Marker {
                id: format!("mark-{}", m.name),
                kind: MarkerKind::Music,
                name: m.name.clone(),
                beat: Some(beat),
                secs: None,
                reaper: None,
                extra: Default::default(),
            });
        }
    }
    arr.refresh_labels();
    arr
}

/// Context a pattern was generated in: the first section that uses it.
fn context(arr: &Arrangement, pid: &str) -> Option<(usize, String)> {
    for (i, s) in arr.sections.iter().enumerate() {
        for (layer, clips) in &s.lanes {
            if clips.iter().any(|c| c.pattern == pid) {
                return Some((i, layer.clone()));
            }
        }
    }
    None
}

/// Regenerate one layer with a new seed; layers below stay byte-identical,
/// locked patterns are skipped. Regenerating the harmony re-derives the
/// bass and melody over it (they read it). Returns the ids rewritten.
pub fn regen(
    arr: &mut Arrangement,
    layer: &str,
    seed: Option<u64>,
    st: &Style,
    theme: &Theme,
) -> Vec<String> {
    let new_seed = seed.unwrap_or_else(|| arr.seeds.of(layer).wrapping_add(1));
    arr.seeds.set(layer, new_seed);
    let ids: Vec<String> = arr
        .patterns
        .values()
        .filter(|p| p.layer == layer && !p.lock && p.origin == Origin::Generated)
        .map(|p| p.id.clone())
        .collect();
    let mut done = vec![];
    for id in ids {
        let Some((si, _)) = context(arr, &id) else {
            continue;
        };
        let s = arr.sections[si].clone();
        let key = arr.key_of(&s);
        let old = arr.patterns[&id].clone();
        let newp = match layer {
            "harmony" => {
                let last = si + 1 == arr.sections.len();
                let mut h = harmony(
                    &id, &s.role, old.bars, s.energy, &key, st, theme, last, new_seed,
                );
                h.bars = old.bars;
                h
            }
            "bass" | "melody" => {
                let Some(h) = old.over.as_ref().and_then(|o| arr.patterns.get(o)).cloned() else {
                    continue;
                };
                if layer == "bass" {
                    bass(&id, &h, s.energy, st, new_seed)
                } else {
                    melody(&id, &h, &key, theme, st, new_seed)
                }
            }
            "drums" => drums_with(&id, s.energy, st, new_seed, theme.groove.as_deref()),
            _ => continue,
        };
        arr.patterns.insert(
            id.clone(),
            Pattern {
                reaper: old.reaper.clone(),
                extra: old.extra.clone(),
                ..newp
            },
        );
        done.push(id.clone());
        if layer == "harmony" {
            done.extend(rederive_over(arr, &id, st, theme));
        }
    }
    arr.refresh_labels();
    done
}

/// After the chords of `harmony_id` change: rewrite the bass and melody built
/// over it (unless locked), each with its own seed, so the melody keeps its
/// motif rhythm and only its chord tones move.
pub fn rederive_over(
    arr: &mut Arrangement,
    harmony_id: &str,
    st: &Style,
    theme: &Theme,
) -> Vec<String> {
    let Some(h) = arr.patterns.get(harmony_id).cloned() else {
        return vec![];
    };
    let over: Vec<String> = arr
        .patterns
        .values()
        .filter(|p| p.over.as_deref() == Some(harmony_id) && !p.lock)
        .map(|p| p.id.clone())
        .collect();
    let mut out = vec![];
    for id in over {
        let Some((si, _)) = context(arr, &id) else {
            continue;
        };
        let s = arr.sections[si].clone();
        let key = arr.key_of(&s);
        let old = arr.patterns[&id].clone();
        let newp = match old.layer.as_str() {
            "bass" => bass(&id, &h, s.energy, st, old.seed),
            "melody" => melody(&id, &h, &key, theme, st, old.seed),
            _ => continue,
        };
        arr.patterns.insert(
            id.clone(),
            Pattern {
                reaper: old.reaper.clone(),
                extra: old.extra.clone(),
                ..newp
            },
        );
        out.push(id);
    }
    out
}

/// The theme a stored arrangement was made with (its motif and choices), for regen.
pub fn theme_of(arr: &Arrangement) -> Theme {
    Theme {
        name: arr.title.clone(),
        key: Some(arr.key.clone()),
        bpm: Some(arr.bpm),
        chords: arr.choices.chords.clone(),
        progression: arr.choices.progression.clone(),
        mood: arr.choices.mood.clone(),
        groove: arr.choices.groove.clone(),
        motif: arr.motif.clone(),
    }
}
