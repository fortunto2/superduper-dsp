//! The domain model: patterns looped in sections (how a REAPER + FM-1 session
//! is built: a 1–3 bar piece copied and looped through a part).
//!
//! - [`Pattern`] (entity): one layer, 1–8 bars, notes in scale degrees (drums:
//!   GM notes). Lives in the pool, used by reference: edit it and every place
//!   that uses it changes (REAPER pooled MIDI).
//! - [`Clip`] (value): a use of a pattern in a lane — repeats, transpose, a
//!   variation every n repeats.
//! - [`Section`] (entity): role, bars, energy, key; one lane per layer.
//! - [`Arrangement`] (aggregate root): sections + tempo map + pattern pool +
//!   markers. Invariants in [`Arrangement::validate`].
//!
//! Beats are quarter notes. No musical entity stores seconds.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::doc::{self, Extra};
use crate::tempo::{bar_qn, TempoMap};
use crate::theory::{parse_roman, Key};

pub const LAYERS: [&str; 5] = ["harmony", "bass", "melody", "drums", "fx"];

fn is_zero_i(x: &i32) -> bool {
    *x == 0
}
fn is_zero_f(x: &f64) -> bool {
    *x == 0.0
}
fn is_false(x: &bool) -> bool {
    !*x
}
fn is_one(x: &u32) -> bool {
    *x == 1
}
fn one() -> u32 {
    1
}

/// REAPER ids of an entity when it has been in a project.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReaperIds {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iguid: Option<String>,
    /// The chunk as REAPER wrote it, with our fields as `@SLOT` lines: what
    /// we do not model is written back untouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PNote {
    pub beat: f64,
    pub dur: f64,
    /// Scale degree in the section key, signed (1 tonic, 8 the octave above, 0 the 7th below).
    #[serde(default, skip_serializing_if = "is_zero_i")]
    pub deg: i32,
    /// Semitones off the scale: an out-of-scale note is kept, never rounded away.
    #[serde(default, skip_serializing_if = "is_zero_i")]
    pub acc: i32,
    pub vel: u8,
    /// Drums: a GM note instead of a degree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gm: Option<u8>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChordEv {
    pub beat: f64,
    pub beats: f64,
    /// Roman numeral in the section key: what the engine reads.
    pub degree: String,
    /// Chord name in the key it was last realised in, for people and agents.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Origin {
    Generated,
    Hand,
    MidiImport,
    RppImport,
    /// A copy un-pooled and edited in REAPER, linked to its source.
    RppEdit {
        from: String,
    },
    Fm1 {
        pattern: u32,
    },
    Derived {
        from: String,
        transform: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub id: String,
    /// harmony | bass | melody | drums | fx | any open string.
    pub layer: String,
    pub bars: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chords: Vec<ChordEv>,
    #[serde(default)]
    pub notes: Vec<PNote>,
    /// ABC notation body beside the degrees, for people and LLMs; the degrees win.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abc: Option<String>,
    #[serde(default)]
    pub seed: u64,
    #[serde(default, skip_serializing_if = "is_false")]
    pub lock: bool,
    pub origin: Origin,
    /// The harmony pattern a bass/melody pattern was derived from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaper: Option<ReaperIds>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Pattern {
    pub fn new(id: &str, layer: &str, bars: u32, origin: Origin) -> Self {
        Pattern {
            id: id.into(),
            layer: layer.into(),
            bars,
            chords: vec![],
            notes: vec![],
            abc: None,
            seed: 0,
            lock: false,
            origin,
            over: None,
            reaper: None,
            extra: Extra::new(),
        }
    }
    pub fn beats(&self) -> f64 {
        self.bars as f64 * 4.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variation {
    /// Applies on every n-th repeat (1-based: every 4 → repeats 4, 8, …).
    pub every: u32,
    /// fill | thin | densify | darken | brighten | open string.
    pub transform: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub pattern: String,
    /// Beats from the section's start.
    #[serde(default, skip_serializing_if = "is_zero_f")]
    pub at: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub repeats: u32,
    /// Diatonic transposition in scale steps.
    #[serde(default, skip_serializing_if = "is_zero_i")]
    pub transpose: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variation: Option<Variation>,
    /// Beats into the pattern where the clip starts (an item trimmed at its head).
    #[serde(default, skip_serializing_if = "is_zero_f")]
    pub offset: f64,
    /// Explicit length in beats (an item cut mid-bar); default repeats × pattern.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaper: Option<ReaperIds>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Clip {
    pub fn of(pattern: &str, repeats: u32) -> Self {
        Clip {
            pattern: pattern.into(),
            at: 0.0,
            repeats,
            transpose: 0,
            variation: None,
            offset: 0.0,
            length: None,
            reaper: None,
            extra: Extra::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub id: String,
    /// intro, verse, chorus, drop, bridge, outro, hook, problem, reveal, proof, cta, … (open).
    pub role: String,
    pub bars: u32,
    pub energy: f64,
    #[serde(default)]
    pub energy_label: String,
    /// Key of this section when it moves away from the arrangement's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<Key>,
    #[serde(default)]
    pub lanes: BTreeMap<String, Vec<Clip>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaper: Option<ReaperIds>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MarkerKind {
    /// Pinned to a beat: moves in seconds when the tempo changes (♪ in REAPER).
    Music,
    /// Pinned to seconds: a cut, a reveal, the logo (▶ in REAPER).
    Film,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: String,
    pub kind: MarkerKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secs: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaper: Option<ReaperIds>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Seeds {
    pub harmony: u64,
    pub bass: u64,
    pub melody: u64,
    pub drums: u64,
}

impl Seeds {
    pub fn of(&self, layer: &str) -> u64 {
        match layer {
            "harmony" => self.harmony,
            "bass" => self.bass,
            "melody" => self.melody,
            "drums" => self.drums,
            _ => self.harmony ^ 0x5bd1,
        }
    }
    pub fn set(&mut self, layer: &str, v: u64) {
        match layer {
            "harmony" => self.harmony = v,
            "bass" => self.bass = v,
            "melody" => self.melody = v,
            "drums" => self.drums = v,
            _ => {}
        }
    }
}

/// What must stay equal for the same audio: same file + same key → same render.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderKey {
    pub seed: u64,
    pub engine: String,
    pub engine_major: u32,
    pub sample_rate: u32,
    pub palette_version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MotifNote {
    pub deg: i32,
    #[serde(default = "one_f")]
    pub beats: f64,
}
fn one_f() -> f64 {
    1.0
}

/// What the theme asked of the harmony and the drums, kept so a regen of one
/// layer makes the same choice again instead of falling back to the style.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ThemeChoices {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chords: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progression: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mood: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groove: Option<String>,
}

impl ThemeChoices {
    pub fn is_empty(&self) -> bool {
        *self == ThemeChoices::default()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arrangement {
    pub opensoundtrack: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "arr_kind")]
    pub kind: String,
    #[serde(default)]
    pub title: String,
    /// The arc or template this was realised from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<String>,
    pub key: Key,
    #[serde(default)]
    pub style: String,
    #[serde(default)]
    pub bpm: f64,
    #[serde(default)]
    pub bpm_label: String,
    pub tempo: TempoMap,
    #[serde(default)]
    pub seeds: Seeds,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub motif: Vec<MotifNote>,
    #[serde(default, skip_serializing_if = "ThemeChoices::is_empty")]
    pub choices: ThemeChoices,
    pub sections: Vec<Section>,
    #[serde(default)]
    pub patterns: BTreeMap<String, Pattern>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<Marker>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_key: Option<RenderKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reaper: Option<ReaperIds>,
    #[serde(default, skip_serializing_if = "Extra::is_empty")]
    pub extensions: Extra,
    #[serde(flatten)]
    pub extra: Extra,
}

fn arr_kind() -> String {
    "arrangement".into()
}

/// A realised note: absolute beats, MIDI pitch.
#[derive(Clone, Debug, PartialEq)]
pub struct RNote {
    pub layer: String,
    pub section: String,
    pub pattern: String,
    pub beat: f64,
    pub dur: f64,
    pub pitch: i32,
    pub vel: u8,
}

/// Where each layer's tonic sits (MIDI) before the key's pitch class is added.
pub fn layer_base(layer: &str) -> i32 {
    match layer {
        "bass" | "drone" | "acid" => 36,
        "harmony" | "accomp" => 48,
        "melody" | "counter" | "stab" => 60,
        "arp" => 72,
        _ => 60,
    }
}

impl Arrangement {
    pub fn new(title: &str, key: Key, bpm: f64) -> Self {
        Arrangement {
            opensoundtrack: doc::version(),
            summary: String::new(),
            kind: arr_kind(),
            title: title.into(),
            arc: None,
            key,
            style: String::new(),
            bpm,
            bpm_label: doc::bpm_label(bpm).into(),
            tempo: TempoMap::constant(bpm),
            seeds: Seeds {
                harmony: 1,
                bass: 2,
                melody: 3,
                drums: 4,
            },
            motif: vec![],
            choices: ThemeChoices::default(),
            sections: vec![],
            patterns: BTreeMap::new(),
            markers: vec![],
            render_key: None,
            reaper: None,
            extensions: Extra::new(),
            extra: Extra::new(),
        }
    }

    pub fn section(&self, id: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.id == id)
    }
    pub fn section_mut(&mut self, id: &str) -> Option<&mut Section> {
        self.sections.iter_mut().find(|s| s.id == id)
    }
    pub fn key_of(&self, s: &Section) -> Key {
        s.key.clone().unwrap_or_else(|| self.key.clone())
    }

    /// First bar of each section.
    pub fn section_bars(&self) -> Vec<u32> {
        let mut out = vec![];
        let mut b = 0;
        for s in &self.sections {
            out.push(b);
            b += s.bars;
        }
        out
    }
    pub fn total_bars(&self) -> u32 {
        self.sections.iter().map(|s| s.bars).sum()
    }
    pub fn section_start_beats(&self, i: usize) -> f64 {
        self.tempo.bar_to_beats(self.section_bars()[i])
    }
    pub fn section_beats(&self, i: usize) -> f64 {
        let b0 = self.section_bars()[i];
        self.tempo.bar_to_beats(b0 + self.sections[i].bars) - self.tempo.bar_to_beats(b0)
    }
    pub fn length_beats(&self) -> f64 {
        self.tempo.bar_to_beats(self.total_bars())
    }
    pub fn length_secs(&self) -> f64 {
        self.tempo.beats_to_secs(self.length_beats())
    }

    pub fn pattern_beats(&self, p: &Pattern, at_bar: u32) -> f64 {
        p.bars as f64 * bar_qn(self.tempo.sig_at_bar(at_bar))
    }

    /// Beats a clip covers.
    pub fn clip_beats(&self, c: &Clip, at_bar: u32) -> f64 {
        match (c.length, self.patterns.get(&c.pattern)) {
            (Some(l), _) => l,
            (None, Some(p)) => self.pattern_beats(p, at_bar) * c.repeats as f64,
            (None, None) => 0.0,
        }
    }

    /// Invariants: every referenced pattern exists; clips end on bar lines
    /// (a clip with an explicit `length`, cut in REAPER, is reported, not refused).
    pub fn validate(&self) -> Result<Vec<String>, String> {
        let mut notes = vec![];
        let starts = self.section_bars();
        for (i, s) in self.sections.iter().enumerate() {
            let s0 = self.tempo.bar_to_beats(starts[i]);
            for (layer, clips) in &s.lanes {
                for (k, c) in clips.iter().enumerate() {
                    let Some(p) = self.patterns.get(&c.pattern) else {
                        return Err(format!(
                            "section {} lane {layer} clip {k}: pattern «{}» does not exist",
                            s.id, c.pattern
                        ));
                    };
                    if c.repeats == 0 {
                        return Err(format!(
                            "section {} lane {layer} clip {k}: zero repeats",
                            s.id
                        ));
                    }
                    let end = s0 + c.at + self.clip_beats(c, starts[i]);
                    let (_, off) = self.tempo.beats_to_bar(end);
                    if off.abs() > 1e-6
                        && (bar_qn(self.tempo.sig_at_bar(self.tempo.beats_to_bar(end).0)) - off)
                            .abs()
                            > 1e-6
                    {
                        if c.length.is_some() || c.offset != 0.0 {
                            notes.push(format!(
                                "{}/{layer}: clip of {} ends mid-bar (cut in REAPER)",
                                s.id, p.id
                            ));
                        } else {
                            return Err(format!(
                                "section {} lane {layer}: clip of {} does not end on a bar line",
                                s.id, p.id
                            ));
                        }
                    }
                }
            }
        }
        for p in self.patterns.values() {
            for c in &p.chords {
                parse_roman(&c.degree).map_err(|e| format!("pattern {}: {e}", p.id))?;
            }
        }
        Ok(notes)
    }

    /// Expand the arrangement into notes (the realiser). Sorted by beat, layer, pitch.
    pub fn realise(&self) -> Vec<RNote> {
        let mut out = vec![];
        let starts = self.section_bars();
        for (i, s) in self.sections.iter().enumerate() {
            let s0 = self.tempo.bar_to_beats(starts[i]);
            let s_end = s0 + self.section_beats(i);
            let key = self.key_of(s);
            for (layer, clips) in &s.lanes {
                for c in clips {
                    let Some(p) = self.patterns.get(&c.pattern) else {
                        continue;
                    };
                    let plen = self.pattern_beats(p, starts[i]);
                    if plen <= 0.0 {
                        continue;
                    }
                    let total = self.clip_beats(c, starts[i]);
                    let c0 = s0 + c.at;
                    let c1 = (c0 + total).min(s_end + 1e-9);
                    let reps = ((total + c.offset) / plen - 1e-9).ceil().max(1.0) as u32;
                    for r in 0..reps {
                        let varied = c
                            .variation
                            .as_ref()
                            .filter(|v| v.every > 0 && (r + 1) % v.every == 0);
                        let notes = match varied {
                            Some(v) => transform_notes(p, &v.transform, &key, plen),
                            None => p.notes.clone(),
                        };
                        let base = c0 - c.offset + r as f64 * plen;
                        for n in &notes {
                            let b = base + n.beat;
                            if b < c0 - 1e-9 || b >= c1 - 1e-9 {
                                continue;
                            }
                            let dur = n.dur.min(c1 - b);
                            let pitch = match n.gm {
                                Some(g) => g as i32,
                                None => {
                                    pitch_of(&key, layer_of(p, layer), n.deg + c.transpose, n.acc)
                                }
                            };
                            out.push(RNote {
                                layer: layer.clone(),
                                section: s.id.clone(),
                                pattern: p.id.clone(),
                                beat: b,
                                dur,
                                pitch,
                                vel: n.vel,
                            });
                        }
                        if p.layer == "harmony" && p.notes.is_empty() {
                            for ch in &p.chords {
                                let b = base + ch.beat;
                                if b < c0 - 1e-9 || b >= c1 - 1e-9 {
                                    continue;
                                }
                                let Ok(r) = parse_roman(&ch.degree) else {
                                    continue;
                                };
                                let root = pitch_of(&key, "harmony", r.degree, r.acc);
                                let third = if r.minor || r.dim { 3 } else { 4 };
                                let mut tones =
                                    vec![root, root + third, root + if r.dim { 6 } else { 7 }];
                                tones.sort();
                                for t in tones {
                                    out.push(RNote {
                                        layer: layer.clone(),
                                        section: s.id.clone(),
                                        pattern: p.id.clone(),
                                        beat: b,
                                        dur: ch.beats.min(c1 - b),
                                        pitch: t,
                                        vel: (56.0 + 30.0 * s.energy).round() as u8,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        out.sort_by(|a, b| {
            a.beat
                .total_cmp(&b.beat)
                .then(a.layer.cmp(&b.layer))
                .then(a.pitch.cmp(&b.pitch))
        });
        out
    }

    /// Chord in force at an absolute beat (for analysis and tests).
    pub fn chords_at(&self) -> Vec<(f64, f64, String, Key)> {
        let mut out = vec![];
        let starts = self.section_bars();
        for (i, s) in self.sections.iter().enumerate() {
            let s0 = self.tempo.bar_to_beats(starts[i]);
            let s_end = s0 + self.section_beats(i);
            for c in s.lanes.get("harmony").into_iter().flatten() {
                let Some(p) = self.patterns.get(&c.pattern) else {
                    continue;
                };
                let plen = self.pattern_beats(p, starts[i]);
                let total = self.clip_beats(c, starts[i]);
                let reps = (total / plen - 1e-9).ceil().max(1.0) as u32;
                for r in 0..reps {
                    for ch in &p.chords {
                        let b = s0 + c.at + r as f64 * plen + ch.beat;
                        if b < s_end - 1e-9 {
                            out.push((
                                b,
                                (b + ch.beats).min(s_end),
                                ch.degree.clone(),
                                self.key_of(s),
                            ));
                        }
                    }
                }
            }
        }
        out
    }

    /// Fill in the labels beside the numbers and the summary line.
    pub fn refresh_labels(&mut self) {
        self.bpm = self.tempo.points.first().map(|p| p.bpm).unwrap_or(self.bpm);
        self.bpm_label = doc::bpm_label(self.bpm).into();
        for s in self.sections.iter_mut() {
            s.energy_label = doc::energy_label(s.energy).into();
        }
        let keys: Vec<(String, Key)> = self
            .sections
            .iter()
            .map(|s| {
                (
                    s.id.clone(),
                    s.key.clone().unwrap_or_else(|| self.key.clone()),
                )
            })
            .collect();
        let users: BTreeMap<String, Key> = {
            let mut m = BTreeMap::new();
            for s in &self.sections {
                let k = keys
                    .iter()
                    .find(|(id, _)| *id == s.id)
                    .map(|x| x.1.clone())
                    .unwrap_or_else(|| self.key.clone());
                for clips in s.lanes.values() {
                    for c in clips {
                        m.entry(c.pattern.clone()).or_insert_with(|| k.clone());
                    }
                }
            }
            m
        };
        for p in self.patterns.values_mut() {
            let key = users
                .get(&p.id)
                .cloned()
                .unwrap_or_else(|| self.key.clone());
            for c in p.chords.iter_mut() {
                if let Ok(r) = parse_roman(&c.degree) {
                    c.name = r.name(&key);
                    c.label = r.label().into();
                }
            }
        }
        self.summary = self.make_summary();
    }

    fn make_summary(&self) -> String {
        let roles: Vec<String> = self
            .sections
            .iter()
            .map(|s| {
                format!(
                    "{} ({} bars, {})",
                    s.role,
                    s.bars,
                    doc::energy_label(s.energy)
                )
            })
            .collect();
        let layers: std::collections::BTreeSet<&str> = self
            .sections
            .iter()
            .flat_map(|s| s.lanes.keys().map(String::as_str))
            .collect();
        doc::clip_summary(format!(
            "{} in {}, {} at {:.0} bpm, {:.0} s: {}. Layers: {}.",
            if self.title.is_empty() {
                "A soundtrack".to_string()
            } else {
                self.title.clone()
            },
            self.key.label(),
            self.bpm_label,
            self.bpm,
            self.length_secs(),
            roles.join(", "),
            layers.into_iter().collect::<Vec<_>>().join(", ")
        ))
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

fn layer_of<'a>(p: &'a Pattern, lane: &'a str) -> &'a str {
    if LAYERS.contains(&p.layer.as_str()) {
        &p.layer
    } else {
        lane
    }
}

/// The notes a pattern sounds: its notes, or for a harmony pattern that has
/// only chords, each chord as a root-position triad (degrees + accidentals).
pub fn sounding_notes(p: &Pattern, key: &Key, vel: u8) -> Vec<PNote> {
    if !(p.layer == "harmony" && p.notes.is_empty()) {
        return p.notes.clone();
    }
    let mut out = vec![];
    for ch in &p.chords {
        let Ok(r) = parse_roman(&ch.degree) else {
            continue;
        };
        let root = key.degree_semis(r.degree) + r.acc;
        let third = if r.minor || r.dim { 3 } else { 4 };
        let fifth = if r.dim { 6 } else { 7 };
        for semis in [root, root + third, root + fifth] {
            let (deg, acc) = key.to_degree(semis);
            out.push(PNote {
                beat: ch.beat,
                dur: ch.beats,
                deg,
                acc,
                vel,
                gm: None,
            });
        }
    }
    out
}

pub fn pitch_of(key: &Key, layer: &str, deg: i32, acc: i32) -> i32 {
    layer_base(layer) + key.pc() + key.degree_semis(deg) + acc
}

/// A pattern's notes under a named transform (the clip variations and the
/// `derive` command share these). Rhythm-keeping transforms: darken, brighten.
pub fn transform_notes(p: &Pattern, transform: &str, key: &Key, plen: f64) -> Vec<PNote> {
    let mut notes = p.notes.clone();
    match transform {
        "fill" => {
            let last_bar = plen - 4.0;
            if p.layer == "drums" {
                notes.retain(|n| n.beat < last_bar + 2.0 || n.gm == Some(36));
                for j in 0..8 {
                    notes.push(PNote {
                        beat: last_bar + 2.0 + j as f64 * 0.25,
                        dur: 0.25,
                        deg: 0,
                        acc: 0,
                        vel: 70 + 6 * j as u8,
                        gm: Some([45, 47, 48][j % 3]),
                    });
                }
            } else {
                notes.retain(|n| n.beat < last_bar + 2.0);
                let top = notes.last().map(|n| n.deg).unwrap_or(5);
                for j in 0..4 {
                    notes.push(PNote {
                        beat: last_bar + 2.0 + j as f64 * 0.5,
                        dur: 0.45,
                        deg: top + j,
                        acc: 0,
                        vel: 80,
                        gm: None,
                    });
                }
            }
        }
        "thin" => {
            notes.retain(|n| (n.beat % 1.0).abs() < 1e-9);
        }
        "densify" => {
            let extra: Vec<PNote> = notes
                .iter()
                .filter(|n| n.dur >= 1.0)
                .map(|n| PNote {
                    beat: n.beat + n.dur / 2.0,
                    dur: n.dur / 2.0,
                    ..n.clone()
                })
                .collect();
            for n in notes.iter_mut() {
                if n.dur >= 1.0 {
                    n.dur /= 2.0;
                }
            }
            notes.extend(extra);
        }
        "darken" | "brighten" => {
            let dark = transform == "darken";
            for n in notes.iter_mut().filter(|n| n.gm.is_none()) {
                let r = (n.deg - 1).rem_euclid(7) + 1;
                // the mode's colour tones: 3, 6, 7 lowered (darken) or raised (brighten)
                if matches!(r, 3 | 6 | 7) {
                    let semis = key.degree_semis(r) - key.degree_semis(1);
                    let major_tone =
                        [4, 9, 11][[3, 6, 7].iter().position(|x| *x == r).unwrap_or(0)];
                    let minor_tone = major_tone - 1;
                    let now = semis + n.acc;
                    if dark && now == major_tone {
                        n.acc -= 1;
                    } else if !dark && now == minor_tone {
                        n.acc += 1;
                    }
                }
            }
        }
        _ => {}
    }
    notes.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    notes
}

/// Valence of notes in a key: +1 for every major colour tone (3, 6, 7 as in
/// major), −1 for every minor one, over the count of colour tones.
pub fn valence(notes: &[PNote], key: &Key) -> f64 {
    let (mut s, mut n) = (0.0, 0.0);
    for x in notes.iter().filter(|x| x.gm.is_none()) {
        let r = (x.deg - 1).rem_euclid(7) + 1;
        if let Some(i) = [3, 6, 7].iter().position(|y| *y == r) {
            let semis = key.degree_semis(r) - key.degree_semis(1) + x.acc;
            let major_tone = [4, 9, 11][i];
            s += if semis == major_tone { 1.0 } else { -1.0 };
            n += 1.0;
        }
    }
    if n == 0.0 {
        0.0
    } else {
        s / n
    }
}

/// Unknown-key check helper for tests: JSON → model → JSON keeps `extra`.
pub fn roundtrip_value<T: Serialize + serde::de::DeserializeOwned>(
    v: &Value,
) -> serde_json::Result<Value> {
    let t: T = serde_json::from_value(v.clone())?;
    serde_json::to_value(t)
}
