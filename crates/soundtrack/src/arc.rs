//! `Arc`: the dramaturgy both the film and the music follow — beats (hook,
//! problem, reveal, proof, cta, or song roles) with energy, length in bars,
//! layers, a key move, a slot layout for the shots, marks, a tempo range and
//! length targets. A stock template is an Arc in a file
//! (`templates/<id>.template.json`); a film's script gives its own Arc.
//! It names no theme and no footage.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::doc::{self, Extra};
use crate::model::Arrangement;

pub const KNOWN_ROLES: [&str; 17] = [
    "intro", "verse", "chorus", "drop", "bridge", "outro", "hook", "problem", "reveal", "proof",
    "cta", "build", "hit", "hold", "card", "talk", "view",
];

pub fn default_energy(role: &str) -> f64 {
    match role {
        "intro" | "outro" | "talk" => 0.4,
        "verse" | "problem" | "hold" | "bridge" => 0.55,
        "hook" | "build" | "card" | "cta" => 0.7,
        "proof" | "view" => 0.8,
        "chorus" => 0.9,
        "reveal" | "drop" | "hit" => 1.0,
        _ => 0.6,
    }
}

fn is_zero_i(x: &i32) -> bool {
    *x == 0
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SlotLayout {
    /// Shots in this section (default: from energy).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// Slot indices that hold one shot while the motif plays.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hold: Vec<u32>,
    /// Bars (from the section start) where a hit lands: a slot boundary.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hits: Vec<u32>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArcSection {
    pub id: String,
    pub role: String,
    pub bars: u32,
    pub energy: f64,
    #[serde(default)]
    pub energy_label: String,
    /// Layers that play (harmony, bass, melody, drums); default by energy.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<String>,
    /// Semitones away from the home key.
    #[serde(default, skip_serializing_if = "is_zero_i")]
    pub key_move: i32,
    #[serde(default)]
    pub slots: SlotLayout,
    /// From a script: the beat's text, for people.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl ArcSection {
    pub fn layers_or_default(&self) -> Vec<String> {
        if !self.layers.is_empty() {
            return self.layers.clone();
        }
        let mut v = vec!["harmony".to_string(), "bass".into()];
        if self.energy >= 0.5 {
            v.push("melody".into());
        }
        if self.energy >= 0.45 {
            v.push("drums".into());
        }
        v
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArcMark {
    pub name: String,
    /// The section it sits in, and the bar from that section's start;
    /// `at: "end"` puts it on the last downbeat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default)]
    pub bar: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoRange {
    pub min: f64,
    pub max: f64,
    pub prefer: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Arc {
    pub opensoundtrack: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "arc_kind")]
    pub kind: String,
    pub id: String,
    #[serde(default)]
    pub title: String,
    pub tempo: TempoRange,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub length_targets: Vec<f64>,
    pub sections: Vec<ArcSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<ArcMark>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn arc_kind() -> String {
    "template".into()
}

pub const STOCK: [(&str, &str); 4] = [
    ("ad-15", include_str!("../templates/ad-15.template.json")),
    ("ad-30", include_str!("../templates/ad-30.template.json")),
    (
        "reel-60",
        include_str!("../templates/reel-60.template.json"),
    ),
    (
        "product-reveal",
        include_str!("../templates/product-reveal.template.json"),
    ),
];

impl Arc {
    /// A stock template id or a path to an arc / template file.
    pub fn load(id_or_path: &str) -> anyhow::Result<Arc> {
        if let Some((_, t)) = STOCK.iter().find(|(n, _)| *n == id_or_path) {
            return Ok(serde_json::from_str(t)?);
        }
        let p = std::path::Path::new(id_or_path);
        if !p.exists() {
            anyhow::bail!(
                "template «{id_or_path}»: not a stock id ({}) and not a file",
                STOCK.map(|x| x.0).join(", ")
            );
        }
        doc::read(p)
    }

    pub fn total_bars(&self) -> u32 {
        self.sections.iter().map(|s| s.bars).sum()
    }

    /// Scale to a length: every section's bars × m (an integer) and a bpm in
    /// range so the piece lasts exactly `seconds`. Prefers the bpm nearest the
    /// template's preferred tempo. Err when no multiplier fits the range.
    pub fn fit_length(&self, seconds: f64) -> Result<(Arc, f64), String> {
        // multipliers as (num, den): halving only when every section has even bars
        let mut cands: Vec<(u32, u32)> = (1..=8).map(|m| (m, 1)).collect();
        if self.sections.iter().all(|s| s.bars % 2 == 0) {
            cands.insert(0, (1, 2));
        }
        let mut best: Option<((u32, u32), f64)> = None;
        for (num, den) in cands {
            let beats = (self.total_bars() * num / den * 4) as f64;
            let bpm = beats * 60.0 / seconds;
            if bpm >= self.tempo.min - 1e-9
                && bpm <= self.tempo.max + 1e-9
                && best.is_none_or(|(_, b)| {
                    (bpm - self.tempo.prefer).abs() < (b - self.tempo.prefer).abs()
                })
            {
                best = Some(((num, den), bpm));
            }
        }
        let Some(((num, den), bpm)) = best else {
            return Err(format!(
                "{}: {} bars cannot last {seconds} s within {}..{} bpm",
                self.id,
                self.total_bars(),
                self.tempo.min,
                self.tempo.max
            ));
        };
        let sc = |x: u32| x * num / den;
        let mut a = self.clone();
        for s in a.sections.iter_mut() {
            s.bars = sc(s.bars).max(1);
            if let Some(c) = s.slots.count.as_mut() {
                *c = sc(*c).max(1);
            }
            s.slots.hits = s.slots.hits.iter().map(|h| sc(*h)).collect();
            s.slots.hits.dedup();
            let mut hold: Vec<u32> = s
                .slots
                .hold
                .iter()
                .flat_map(|h| (0..num.div_ceil(den)).map(move |k| h * num / den + k))
                .collect();
            hold.dedup();
            s.slots.hold = hold;
        }
        for mk in a.marks.iter_mut() {
            mk.bar = sc(mk.bar);
        }
        a.length_targets = vec![seconds];
        a.refresh();
        Ok((a, bpm))
    }

    pub fn refresh(&mut self) {
        for s in self.sections.iter_mut() {
            s.energy_label = doc::energy_label(s.energy).into();
        }
        let beats: Vec<String> = self
            .sections
            .iter()
            .map(|s| format!("{} {} bars {}", s.role, s.bars, doc::energy_label(s.energy)))
            .collect();
        self.summary = doc::clip_summary(format!(
            "{}: {}; {}..{} bpm{}.",
            if self.title.is_empty() {
                &self.id
            } else {
                &self.title
            },
            beats.join(", "),
            self.tempo.min,
            self.tempo.max,
            if self.length_targets.is_empty() {
                String::new()
            } else {
                format!(
                    ", targets {}",
                    self.length_targets
                        .iter()
                        .map(|t| format!("{t} s"))
                        .collect::<Vec<_>>()
                        .join(" / ")
                )
            }
        ));
    }

    /// Beat position of a mark in an arrangement realised from this arc.
    pub fn mark_beats(&self, m: &ArcMark, arr: &Arrangement) -> Option<f64> {
        if m.at.as_deref() == Some("end") {
            return Some(arr.tempo.bar_to_beats(arr.total_bars().saturating_sub(1)));
        }
        let starts = arr.section_bars();
        let i = match &m.section {
            Some(id) => arr.sections.iter().position(|s| &s.id == id)?,
            None => 0,
        };
        Some(arr.tempo.bar_to_beats(starts[i] + m.bar))
    }

    /// An arc from a Studio script or storyboard: JSON `{beats|scenes: [{role,
    /// text?, seconds?, energy?}]}` or markdown headings `## Hook (3s)`.
    pub fn from_script(path: &std::path::Path, bpm: f64) -> anyhow::Result<Arc> {
        let text = std::fs::read_to_string(path)?;
        let mut beats: Vec<(String, Option<String>, Option<f64>, Option<f64>)> = vec![];
        let is_json =
            path.extension().is_some_and(|e| e == "json") || text.trim_start().starts_with('{');
        if is_json {
            let v: Value = serde_json::from_str(&text)?;
            let list = v
                .get("beats")
                .or_else(|| v.get("scenes"))
                .or_else(|| v.get("sections"))
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for b in list {
                let role = b
                    .get("role")
                    .or_else(|| b.get("beat"))
                    .or_else(|| b.get("kind"))
                    .and_then(Value::as_str)
                    .unwrap_or("view");
                let secs = b
                    .get("seconds")
                    .or_else(|| b.get("duration"))
                    .and_then(Value::as_f64);
                beats.push((
                    slug(role),
                    b.get("text").and_then(Value::as_str).map(String::from),
                    secs,
                    b.get("energy").and_then(Value::as_f64),
                ));
            }
        } else {
            // Sections are the headings of one level: the level carrying "(Ns)"
            // durations, else the deepest one; a shallower heading is the title.
            let level = |l: &str| l.chars().take_while(|c| *c == '#').count();
            let heads: Vec<(usize, &str)> = text
                .lines()
                .map(str::trim)
                .filter(|l| l.starts_with('#'))
                .map(|l| (level(l), l))
                .collect();
            let timed = heads
                .iter()
                .filter(|(_, l)| l.contains('(') && l.contains("s)"))
                .map(|h| h.0)
                .min();
            let want = timed
                .or_else(|| heads.iter().map(|h| h.0).max())
                .unwrap_or(1);
            let mut inside = false;
            for line in text.lines() {
                let l = line.trim();
                if !l.starts_with('#') {
                    if let Some(last) = beats.last_mut() {
                        if inside && !l.is_empty() && last.1.is_none() {
                            last.1 = Some(l.to_string());
                        }
                    }
                    continue;
                }
                inside = level(l) == want;
                let head = l.trim_start_matches('#').trim();
                if head.is_empty() || !inside {
                    continue;
                }
                let secs = head
                    .find('(')
                    .and_then(|i| {
                        head[i + 1..]
                            .split(|c: char| !(c.is_ascii_digit() || c == '.'))
                            .next()
                    })
                    .and_then(|x| x.parse().ok());
                let role = head
                    .split(|c: char| c == '(' || c == ':' || c == '—' || c == '-')
                    .next()
                    .unwrap_or(head)
                    .trim();
                beats.push((slug(role), None, secs, None));
            }
        }
        if beats.is_empty() {
            anyhow::bail!(
                "{}: no beats found (JSON beats/scenes, or markdown headings)",
                path.display()
            );
        }
        let mut seen: std::collections::BTreeMap<String, u32> = Default::default();
        let mut sections = vec![];
        let mut total_secs = 0.0;
        for (role, text, secs, energy) in beats {
            let n = seen.entry(role.clone()).or_insert(0);
            *n += 1;
            let bars = secs
                .map(|s| ((s * bpm / 240.0).round() as u32).max(1))
                .unwrap_or(4);
            total_secs += secs.unwrap_or(bars as f64 * 240.0 / bpm);
            sections.push(ArcSection {
                id: if *n == 1 {
                    role.clone()
                } else {
                    format!("{role}-{n}")
                },
                energy: energy.unwrap_or_else(|| default_energy(&role)),
                role,
                bars,
                energy_label: String::new(),
                layers: vec![],
                key_move: 0,
                slots: SlotLayout::default(),
                text,
                extra: Extra::new(),
            });
        }
        let mut a = Arc {
            opensoundtrack: doc::version(),
            summary: String::new(),
            kind: "arc".into(),
            id: path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "script".into()),
            title: format!(
                "arc from {}",
                path.file_name()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            ),
            tempo: TempoRange {
                min: (bpm * 0.75).max(40.0),
                max: (bpm * 1.25).min(200.0),
                prefer: bpm,
            },
            length_targets: vec![(total_secs * 10.0).round() / 10.0],
            sections,
            marks: vec![],
            extra: Extra::new(),
        };
        a.refresh();
        Ok(a)
    }

    /// An arc from a song form spec («intro:8,verse:16,…»), for sketches.
    pub fn from_spec(spec: &[(String, u32)], bpm: f64) -> Arc {
        let mut seen: std::collections::BTreeMap<String, u32> = Default::default();
        let sections = spec
            .iter()
            .map(|(role, bars)| {
                let n = seen.entry(role.clone()).or_insert(0);
                *n += 1;
                ArcSection {
                    id: format!("{role}-{n}"),
                    role: role.clone(),
                    bars: *bars,
                    energy: default_energy(role),
                    energy_label: String::new(),
                    layers: vec![],
                    key_move: if role == "bridge" { 5 } else { 0 },
                    slots: SlotLayout::default(),
                    text: None,
                    extra: Extra::new(),
                }
            })
            .collect();
        let mut a = Arc {
            opensoundtrack: doc::version(),
            summary: String::new(),
            kind: "arc".into(),
            id: "sketch".into(),
            title: "sketch".into(),
            tempo: TempoRange {
                min: 40.0,
                max: 200.0,
                prefer: bpm,
            },
            length_targets: vec![],
            sections,
            marks: vec![],
            extra: Extra::new(),
        };
        a.refresh();
        a
    }
}

pub fn slug(s: &str) -> String {
    let out: String = s
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let out = out.trim_matches('-').to_string();
    if out.is_empty() {
        "beat".into()
    } else {
        out
    }
}
