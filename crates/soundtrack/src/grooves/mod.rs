//! Drum grooves as data, and the operations that make music from them.
//!
//! A [`Groove`] is one or two bars on a step grid (16 or 32 steps for
//! straight feels, 12 or 24 for triplet ones). Per part (kick, snare, hat, …)
//! and per step it holds three numbers: a hit **probability** 0..1, a
//! **velocity** 0..1 and a **microtiming** offset (a fraction of a step).
//! Plus a groove-level **swing** (0..0.5 of a step, pushing the off-steps
//! later), the meter and tags.
//!
//! Two sources, both compiled in (`include_str!`, no IO at run time, so the
//! path runs unchanged on iOS and in wasm):
//!
//! * the **library** (`library/grooves/common.toml`): hand-written classics as
//!   numbers, written as step strings (see [`parse_steps`]);
//! * the **statistics** (`library/grooves/gmd.stats.json`): per-style averages
//!   from the Groove MIDI Dataset (CC BY 4.0), built by `tools/grooves/build.py`;
//!   each style loads as `gmd:<style>`.
//!
//! Everything here is pure and deterministic by seed. The operations are in
//! [`ops`]: [`realise`], [`mix`], [`euclid`], [`with_part`], [`layer`],
//! [`apply_feel`].

mod ops;

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

pub use ops::{
    apply_feel, euclid, euclid_part, layer, mix, realise, realise_filled, with_part, Hit,
};

const COMMON: &str = include_str!("../../library/grooves/common.toml");
const GMD: &str = include_str!("../../library/grooves/gmd.stats.json");

/// Parts a groove may carry, in the order a grid prints them.
pub const PARTS: [&str; 10] = [
    "kick", "snare", "clap", "rim", "hat", "open", "ride", "crash", "perc", "tom",
];

/// One drum part over the whole groove: `steps * bars` numbers each.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Part {
    /// Hit probability 0..1 (0 = never).
    pub p: Vec<f64>,
    /// Velocity 0..1 of a hit.
    pub v: Vec<f64>,
    /// Microtiming: offset of the hit in steps (+ = late), about -0.5..0.5.
    pub t: Vec<f64>,
}

impl Part {
    pub fn silent(n: usize) -> Part {
        Part {
            p: vec![0.0; n],
            v: vec![0.0; n],
            t: vec![0.0; n],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Tags {
    #[serde(default)]
    pub genre: Vec<String>,
    /// low | mid | high.
    #[serde(default)]
    pub energy: String,
    /// straight | swing | shuffle.
    #[serde(default)]
    pub feel: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Groove {
    pub id: String,
    pub name: String,
    /// "4/4", "6/8", …
    pub meter: String,
    /// Quarter notes in one bar (derived from the meter).
    pub beats: f64,
    /// Steps in one bar.
    pub steps: usize,
    pub bars: usize,
    /// How late the off-steps (odd step numbers) fall, in steps, 0..0.5.
    pub swing: f64,
    pub tags: Tags,
    pub source: String,
    pub note: String,
    pub parts: BTreeMap<String, Part>,
}

impl Groove {
    /// Steps over the whole groove.
    pub fn len(&self) -> usize {
        self.steps * self.bars
    }
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
    /// Length of one step in quarter notes.
    pub fn step_beats(&self) -> f64 {
        self.beats / self.steps as f64
    }
    /// Checks the invariants: every part is as long as the grid, numbers in range.
    pub fn validate(&self) -> Result<(), String> {
        if self.steps == 0 || self.bars == 0 || self.beats <= 0.0 {
            return Err(format!("{}: empty grid", self.id));
        }
        if !(0.0..=0.5).contains(&self.swing) {
            return Err(format!("{}: swing {} outside 0..0.5", self.id, self.swing));
        }
        let n = self.len();
        for (name, p) in &self.parts {
            if !PARTS.contains(&name.as_str()) {
                return Err(format!("{}: unknown part «{name}»", self.id));
            }
            if p.p.len() != n || p.v.len() != n || p.t.len() != n {
                return Err(format!(
                    "{}: part «{name}» has {}/{}/{} numbers, the grid has {n}",
                    self.id,
                    p.p.len(),
                    p.v.len(),
                    p.t.len()
                ));
            }
            let bad = p.p.iter().chain(&p.v).any(|x| !(0.0..=1.0).contains(x))
                || p.t.iter().any(|x| !(-4.0..=4.0).contains(x));
            if bad {
                return Err(format!(
                    "{}: part «{name}» has a number out of range",
                    self.id
                ));
            }
        }
        Ok(())
    }
}

/// Quarter notes in a bar of a meter like "6/8" (a number of beats of 1/denominator).
pub fn meter_beats(meter: &str) -> Option<f64> {
    let (n, d) = meter.split_once('/')?;
    let (n, d): (f64, f64) = (n.trim().parse().ok()?, d.trim().parse().ok()?);
    (n > 0.0 && d > 0.0).then(|| n * 4.0 / d)
}

/// A step string: one character per step; whitespace and `|` only group.
/// `.` rest, `X` accent (v 1.0), `x` hit (0.75), `o` soft (0.5), `g` ghost
/// (p 0.6, v 0.3), `?` maybe (p 0.5, v 0.7), `1`-`9` a certain hit of that
/// velocity (v = d/9).
pub fn parse_steps(s: &str) -> Result<Vec<(f64, f64)>, String> {
    s.chars()
        .filter(|c| !c.is_whitespace() && *c != '|')
        .map(|c| match c {
            '.' | '-' => Ok((0.0, 0.0)),
            'X' => Ok((1.0, 1.0)),
            'x' => Ok((1.0, 0.75)),
            'o' => Ok((1.0, 0.5)),
            'g' => Ok((0.6, 0.3)),
            '?' => Ok((0.5, 0.7)),
            '1'..='9' => Ok((1.0, c.to_digit(10).unwrap() as f64 / 9.0)),
            _ => Err(format!("step character «{c}»")),
        })
        .collect()
}

/// A part as the files write it: a step string, or the three number lists.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum PartDef {
    Steps(String),
    Numbers {
        p: Vec<f64>,
        #[serde(default)]
        v: Option<Vec<f64>>,
        #[serde(default)]
        t: Option<Vec<f64>>,
    },
    /// A step string with an offset in steps for every hit of the part
    /// (`{ steps = "x...", push = -0.1 }`: a hat that rushes).
    Pushed {
        steps: String,
        push: f64,
    },
}

#[derive(Clone, Debug, Deserialize)]
struct GrooveDef {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default = "four_four")]
    meter: String,
    #[serde(default = "sixteen")]
    steps: usize,
    #[serde(default = "one")]
    bars: usize,
    #[serde(default)]
    swing: f64,
    #[serde(default)]
    genre: Vec<String>,
    #[serde(default)]
    energy: String,
    #[serde(default)]
    feel: String,
    #[serde(default)]
    source: String,
    #[serde(default)]
    note: String,
    #[serde(flatten)]
    parts: BTreeMap<String, PartDef>,
}

fn four_four() -> String {
    "4/4".into()
}
fn sixteen() -> usize {
    16
}
fn one() -> usize {
    1
}

impl GrooveDef {
    fn build(self) -> Result<Groove, String> {
        let beats =
            meter_beats(&self.meter).ok_or(format!("{}: meter «{}»", self.id, self.meter))?;
        let n = self.steps * self.bars;
        let mut parts = BTreeMap::new();
        for (name, def) in self.parts {
            let part = match def {
                PartDef::Steps(s) => from_steps(&s, 0.0, n, &self.id, &name)?,
                PartDef::Pushed { steps, push } => from_steps(&steps, push, n, &self.id, &name)?,
                PartDef::Numbers { p, v, t } => Part {
                    v: v.unwrap_or_else(|| {
                        p.iter()
                            .map(|x| if *x > 0.0 { 0.75 } else { 0.0 })
                            .collect()
                    }),
                    t: t.unwrap_or_else(|| vec![0.0; p.len()]),
                    p,
                },
            };
            parts.insert(name, part);
        }
        let g = Groove {
            id: self.id,
            name: self.name,
            meter: self.meter,
            beats,
            steps: self.steps,
            bars: self.bars,
            swing: self.swing,
            tags: Tags {
                genre: self.genre,
                energy: self.energy,
                feel: self.feel,
            },
            source: self.source,
            note: self.note,
            parts,
        };
        g.validate()?;
        Ok(g)
    }
}

fn from_steps(s: &str, push: f64, n: usize, id: &str, part: &str) -> Result<Part, String> {
    let pv = parse_steps(s).map_err(|e| format!("{id}.{part}: {e}"))?;
    if pv.len() != n {
        return Err(format!("{id}.{part}: {} steps, the grid has {n}", pv.len()));
    }
    Ok(Part {
        p: pv.iter().map(|x| x.0).collect(),
        v: pv.iter().map(|x| x.1).collect(),
        t: pv
            .iter()
            .map(|x| if x.0 > 0.0 { push } else { 0.0 })
            .collect(),
    })
}

#[derive(Deserialize)]
struct Library {
    groove: Vec<GrooveDef>,
}

/// The hand-written grooves, in file order.
pub fn library() -> &'static [Groove] {
    static LIB: OnceLock<Vec<Groove>> = OnceLock::new();
    LIB.get_or_init(|| {
        let lib: Library = toml::from_str(COMMON)
            .expect("library/grooves/common.toml is part of the build and is tested");
        lib.groove
            .into_iter()
            .map(|d| d.build().expect("library groove is valid (tested)"))
            .collect()
    })
}

#[derive(Deserialize)]
struct Stats {
    #[serde(default)]
    source: String,
    styles: BTreeMap<String, StatStyle>,
}

#[derive(Deserialize)]
struct StatStyle {
    bars: u64,
    #[serde(default)]
    beat_type: String,
    #[serde(default)]
    tempo: Option<[f64; 2]>,
    parts: BTreeMap<String, Part>,
}

/// The dataset-derived grooves (`gmd:<style>`), sorted by id.
pub fn statistical() -> &'static [Groove] {
    static LIB: OnceLock<Vec<Groove>> = OnceLock::new();
    LIB.get_or_init(|| {
        let stats: Stats = serde_json::from_str(GMD)
            .expect("library/grooves/gmd.stats.json is part of the build and is tested");
        stats
            .styles
            .into_iter()
            .map(|(style, s)| Groove {
                id: format!("gmd:{style}"),
                name: format!("{style} (average of {} bars, {})", s.bars, s.beat_type),
                meter: "4/4".into(),
                beats: 4.0,
                steps: 16,
                bars: 1,
                swing: 0.0,
                tags: Tags {
                    genre: vec![style.split('-').next().unwrap_or(&style).to_string()],
                    energy: String::new(),
                    feel: String::new(),
                },
                source: stats.source.clone(),
                note: s
                    .tempo
                    .map(|t| format!("tempo {:.0}..{:.0} bpm", t[0], t[1]))
                    .unwrap_or_default(),
                parts: s.parts,
            })
            .collect()
    })
}

/// Library and statistical grooves together.
pub fn all() -> impl Iterator<Item = &'static Groove> {
    library().iter().chain(statistical().iter())
}

/// A groove by id: the library's, or `gmd:<style>`.
pub fn by_id(id: &str) -> Option<&'static Groove> {
    all().find(|g| g.id == id)
}

/// Grooves carrying a tag in genre, energy or feel (case-insensitive).
pub fn by_tag(tag: &str) -> Vec<&'static Groove> {
    let t = tag.trim().to_lowercase();
    all()
        .filter(|g| {
            g.tags.energy.to_lowercase() == t
                || g.tags.feel.to_lowercase() == t
                || g.tags.genre.iter().any(|x| x.to_lowercase() == t)
        })
        .collect()
}

/// Like [`by_id`] with the error a user should read.
pub fn require(id: &str) -> Result<&'static Groove, String> {
    by_id(id).ok_or_else(|| {
        format!(
            "groove «{id}» is not in the library (soundtrack grooves lists {} ids)",
            all().count()
        )
    })
}

/// One groove as a text grid: a row per part, `X` loud (v >= 0.85), `x` (>= 0.6),
/// `o` softer, `,` a hit that happens less than half the time, `.` never.
pub fn ascii(g: &Groove) -> String {
    let mut out = format!(
        "{}  {}  {} steps x {} bar, swing {:.2}\n",
        g.id, g.meter, g.steps, g.bars, g.swing
    );
    let order = PARTS.iter().filter_map(|n| g.parts.get_key_value(*n));
    for (name, p) in order {
        out.push_str(&format!("{name:>6} "));
        for (i, (&pr, &v)) in p.p.iter().zip(&p.v).enumerate() {
            if i > 0 && i % 4 == 0 {
                out.push(' ');
            }
            if i > 0 && i % g.steps == 0 {
                out.push_str("| ");
            }
            out.push(cell(pr, v));
        }
        out.push('\n');
    }
    out
}

fn cell(p: f64, v: f64) -> char {
    if p < 0.05 {
        '.'
    } else if p < 0.5 {
        ','
    } else if v >= 0.85 {
        'X'
    } else if v >= 0.6 {
        'x'
    } else {
        'o'
    }
}
