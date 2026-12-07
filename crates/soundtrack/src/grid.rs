//! `Grid`: the music's time as the film sees it — tempo map, bars and
//! downbeats in seconds, phrases, sections with role / energy / layers / key /
//! chords, hits, motif onsets. Derived exactly from an arrangement (or from
//! the sdsp-score arranger's phrases); written as JSON beside every render
//! and as OTIO markers. Seconds here are derived, never the source.

use serde::{Deserialize, Serialize};

use crate::arc::SlotLayout;
use crate::doc::{self, Extra};
use crate::model::{Arrangement, MarkerKind};
use crate::tempo::TempoMap;
use crate::theory::{parse_roman, Key};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GBar {
    pub bar: u32,
    pub beat: f64,
    pub t: f64,
    pub sig: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GPhrase {
    pub section: String,
    pub bar: u32,
    pub bars: u32,
    pub t0: f64,
    pub t1: f64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GChord {
    pub bar: u32,
    pub beat: f64,
    pub degree: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GSection {
    pub id: String,
    pub role: String,
    pub energy: f64,
    pub energy_label: String,
    pub bar: u32,
    pub bars: u32,
    pub t0: f64,
    pub t1: f64,
    pub key: Key,
    pub scale: Vec<i32>,
    pub layers: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chords: Vec<GChord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<SlotLayout>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GPoint {
    pub name: String,
    pub bar: u32,
    /// Quarter notes into the bar.
    pub beat: f64,
    pub t: f64,
    /// music (pinned to the beat) or film (pinned to the second).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub opensoundtrack: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "grid_kind")]
    pub kind: String,
    #[serde(default)]
    pub source: String,
    pub key: Key,
    pub bpm: f64,
    pub bpm_label: String,
    pub length_s: f64,
    pub length_bars: u32,
    pub tempo: TempoMap,
    pub sections: Vec<GSection>,
    pub phrases: Vec<GPhrase>,
    #[serde(default)]
    pub hits: Vec<GPoint>,
    #[serde(default)]
    pub motif_onsets: Vec<GPoint>,
    pub downbeats: Vec<f64>,
    pub bars: Vec<GBar>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn grid_kind() -> String {
    "grid".into()
}

pub const PHRASE_BARS: u32 = 4;

impl Grid {
    pub fn from_arrangement(arr: &Arrangement) -> Grid {
        let tm = &arr.tempo;
        let starts = arr.section_bars();
        let total = arr.total_bars();
        let point = |name: &str, qn: f64, kind: &str| {
            let (bar, beat) = tm.beats_to_bar(qn);
            GPoint {
                name: name.into(),
                bar,
                beat,
                t: tm.beats_to_secs(qn),
                kind: kind.into(),
            }
        };
        let mut sections = vec![];
        let mut phrases = vec![];
        let mut onsets = vec![];
        for (i, s) in arr.sections.iter().enumerate() {
            let b0 = starts[i];
            let key = arr.key_of(s);
            let mut chords = vec![];
            for c in s.lanes.get("harmony").into_iter().flatten() {
                let Some(p) = arr.patterns.get(&c.pattern) else {
                    continue;
                };
                let plen = arr.pattern_beats(p, b0);
                let total_b = arr.clip_beats(c, b0);
                let reps = (total_b / plen - 1e-9).ceil().max(1.0) as u32;
                for r in 0..reps {
                    for ch in &p.chords {
                        let rel = c.at + r as f64 * plen + ch.beat;
                        if rel >= arr.section_beats(i) - 1e-9 || rel >= c.at + total_b - 1e-9 {
                            continue;
                        }
                        let (bar, beat) = tm.beats_to_bar(tm.bar_to_beats(b0) + rel);
                        let name = parse_roman(&ch.degree)
                            .map(|r| r.name(&key))
                            .unwrap_or_default();
                        chords.push(GChord {
                            bar,
                            beat,
                            degree: ch.degree.clone(),
                            name,
                        });
                    }
                }
            }
            for c in s.lanes.get("melody").into_iter().flatten() {
                let Some(p) = arr.patterns.get(&c.pattern) else {
                    continue;
                };
                let plen = arr.pattern_beats(p, b0);
                let total_b = arr.clip_beats(c, b0);
                let stmts: Vec<f64> = p
                    .extra
                    .get("statements")
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_else(|| vec![0.0]);
                let reps = (total_b / plen - 1e-9).ceil().max(1.0) as u32;
                for r in 0..reps {
                    for st in &stmts {
                        let rel = c.at + r as f64 * plen + st;
                        if rel < c.at + total_b - 1e-9 && rel < arr.section_beats(i) - 1e-9 {
                            onsets.push(point(&s.id, tm.bar_to_beats(b0) + rel, "music"));
                        }
                    }
                }
            }
            let mut b = 0;
            while b < s.bars {
                let n = PHRASE_BARS.min(s.bars - b);
                phrases.push(GPhrase {
                    section: s.id.clone(),
                    bar: b0 + b,
                    bars: n,
                    t0: tm.bars_to_secs(b0 + b),
                    t1: tm.bars_to_secs(b0 + b + n),
                    extra: Extra::new(),
                });
                b += n;
            }
            sections.push(GSection {
                id: s.id.clone(),
                role: s.role.clone(),
                energy: s.energy,
                energy_label: doc::energy_label(s.energy).into(),
                bar: b0,
                bars: s.bars,
                t0: tm.bars_to_secs(b0),
                t1: tm.bars_to_secs(b0 + s.bars),
                scale: key.scale().to_vec(),
                key,
                layers: s.lanes.keys().cloned().collect(),
                chords,
                slots: s
                    .extra
                    .get("slots")
                    .and_then(|v| serde_json::from_value(v.clone()).ok()),
                extra: Extra::new(),
            });
        }
        let mut hits = vec![];
        for m in &arr.markers {
            if m.id.starts_with("m-") {
                continue; // section starts are in `sections`
            }
            match (&m.kind, m.beat, m.secs) {
                (MarkerKind::Music, Some(qn), _) => hits.push(point(&m.name, qn, "music")),
                (MarkerKind::Film, _, Some(t)) => {
                    let qn = tm.secs_to_beats(t);
                    let (bar, beat) = tm.beats_to_bar(qn);
                    hits.push(GPoint {
                        name: m.name.clone(),
                        bar,
                        beat,
                        t,
                        kind: "film".into(),
                    });
                }
                _ => {}
            }
        }
        for (i, s) in arr.sections.iter().enumerate() {
            if let Some(l) = s
                .extra
                .get("slots")
                .and_then(|v| serde_json::from_value::<SlotLayout>(v.clone()).ok())
            {
                for h in l.hits {
                    hits.push(point(
                        &format!("{}-hit", s.id),
                        tm.bar_to_beats(starts[i] + h),
                        "music",
                    ));
                }
            }
        }
        hits.sort_by(|a, b| a.t.total_cmp(&b.t));
        let bars: Vec<GBar> = (0..=total)
            .map(|b| {
                let sig = tm.sig_at_bar(b);
                GBar {
                    bar: b,
                    beat: tm.bar_to_beats(b),
                    t: tm.bars_to_secs(b),
                    sig: format!("{}/{}", sig.0, sig.1),
                }
            })
            .collect();
        let mut g = Grid {
            opensoundtrack: doc::version(),
            summary: String::new(),
            kind: grid_kind(),
            source: arr.arc.clone().unwrap_or_else(|| "arrangement".into()),
            key: arr.key.clone(),
            bpm: arr.bpm,
            bpm_label: doc::bpm_label(arr.bpm).into(),
            length_s: arr.length_secs(),
            length_bars: total,
            tempo: arr.tempo.clone(),
            sections,
            phrases,
            hits,
            motif_onsets: onsets,
            downbeats: bars.iter().take(total as usize).map(|b| b.t).collect(),
            bars,
            extra: Extra::new(),
        };
        g.summary = g.make_summary();
        g
    }

    /// The Grid of the sdsp-score arranger: sections and phrase tempi from its
    /// phrases, bars counted in each phrase's own tempo.
    pub fn from_legacy(score: &crate::legacy::arrange::Score, key: Key) -> Grid {
        let mut tempo = TempoMap { points: vec![] };
        let mut bar = 0u32;
        let mut bars = vec![];
        let mut sections: Vec<GSection> = vec![];
        let mut phrases = vec![];
        for ph in &score.phrases {
            let bpm = 60.0 / ph.beat;
            if tempo
                .points
                .last()
                .is_none_or(|p| (p.bpm - bpm).abs() > 1e-9)
            {
                tempo.points.push(crate::tempo::TempoPoint {
                    bar,
                    beat: 0.0,
                    bpm,
                    shape: crate::tempo::Shape::Step,
                    sig: if bar == 0 { Some("4/4".into()) } else { None },
                });
            }
            let n = (((ph.end - ph.start) / ph.bar()) - 1e-6).ceil().max(1.0) as u32;
            let sec = &score.sections[ph.section];
            let id = sec.chapter.clone();
            let th = &score.themes[sec.theme];
            match sections.last_mut() {
                Some(s) if s.id == id && (s.t1 - ph.start).abs() < 1e-6 => {
                    s.bars += n;
                    s.t1 = ph.end;
                }
                _ => sections.push(GSection {
                    id: id.clone(),
                    role: sec.kind.clone(),
                    energy: ph.intensity,
                    energy_label: doc::energy_label(ph.intensity).into(),
                    bar,
                    bars: n,
                    t0: ph.start,
                    t1: ph.end,
                    key: Key::new(
                        crate::legacy::theme::NAMES[th.key as usize],
                        if th.minor { "minor" } else { "major" },
                    ),
                    scale: th.scale().iter().map(|x| *x as i32).collect(),
                    layers: vec![ph.texture.clone()],
                    chords: vec![],
                    slots: None,
                    extra: Extra::new(),
                }),
            }
            for k in 0..n {
                let t = ph.start + k as f64 * ph.bar();
                bars.push(GBar {
                    bar: bar + k,
                    beat: 0.0,
                    t,
                    sig: "4/4".into(),
                });
            }
            phrases.push(GPhrase {
                section: id,
                bar,
                bars: n,
                t0: ph.start,
                t1: ph.end,
                extra: Extra::new(),
            });
            bar += n;
        }
        for (i, b) in bars.iter_mut().enumerate() {
            b.beat = i as f64 * 4.0;
        }
        let onsets = score
            .motif_onsets
            .iter()
            .map(|(t, role)| {
                let bi = bars.iter().rposition(|b| b.t <= t + 1e-9).unwrap_or(0);
                let beat_len = score
                    .phrases
                    .iter()
                    .find(|p| p.start - 1e-9 <= *t && *t < p.end)
                    .map(|p| p.beat)
                    .unwrap_or(1.0);
                GPoint {
                    name: role.clone(),
                    bar: bars[bi].bar,
                    beat: (t - bars[bi].t) / beat_len,
                    t: *t,
                    kind: "music".into(),
                }
            })
            .collect();
        let bpm = tempo.points.first().map(|p| p.bpm).unwrap_or(120.0);
        let mut g = Grid {
            opensoundtrack: doc::version(),
            summary: String::new(),
            kind: grid_kind(),
            source: "sdsp-score arranger".into(),
            key,
            bpm,
            bpm_label: doc::bpm_label(bpm).into(),
            length_s: score.length,
            length_bars: bar,
            tempo,
            sections,
            phrases,
            hits: vec![],
            motif_onsets: onsets,
            downbeats: bars.iter().map(|b| b.t).collect(),
            bars,
            extra: Extra::new(),
        };
        g.summary = g.make_summary();
        g
    }

    fn make_summary(&self) -> String {
        let secs: Vec<String> = self
            .sections
            .iter()
            .map(|s| format!("{} at {:.1} s", s.role, s.t0))
            .collect();
        doc::clip_summary(format!(
            "Music grid, {} in {}, {:.0} bpm ({}), {} bars over {:.1} s; sections: {}.",
            self.source,
            self.key.label(),
            self.bpm,
            self.bpm_label,
            self.length_bars,
            self.length_s,
            secs.join(", ")
        ))
    }

    /// Nearest downbeat to `t`: (bar, seconds).
    pub fn nearest_downbeat(&self, t: f64) -> Option<(u32, f64)> {
        self.bars
            .iter()
            .filter(|b| b.bar < self.length_bars.max(1))
            .map(|b| (b.bar, b.t))
            .min_by(|a, b| (a.1 - t).abs().total_cmp(&(b.1 - t).abs()))
    }
}
