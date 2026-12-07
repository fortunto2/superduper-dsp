//! The time contract both ways.
//!
//! - **Music → film** ([`fit_music`]): the film's form gives the times; every
//!   section change and mark becomes a span the music fills with whole bars
//!   (whole beats and a shorter last bar when a span is too short), at a
//!   constant tempo per span within ±8% of the theme's. Speech windows duck.
//! - **Film → music** ([`fit_cuts`]): the grid gives the bars; proposed cuts
//!   move onto a phrase start or downbeat within the tolerance, or stay and
//!   say why; a section change without a cut gets one.

use serde::{Deserialize, Serialize};

use crate::arc::{default_energy, slug, Arc, ArcSection, SlotLayout, TempoRange};
use crate::doc::{self, Extra};
use crate::form::Form;
use crate::generate::{self, Theme};
use crate::grid::Grid;
use crate::model::{Arrangement, Marker, MarkerKind, RNote, Seeds};
use crate::style::Style;
use crate::tempo::{TempoMap, TempoPoint};

pub const MAX_DEV: f64 = 0.08;
pub const SPEECH_VEL: u8 = 48;
pub const SPEECH_DUCK_DB: f64 = -9.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub section: String,
    pub role: String,
    pub start: f64,
    pub end: f64,
    pub bars: u32,
    pub beats: u32,
    pub bpm: f64,
    pub deviation_pct: f64,
    pub landed: f64,
    pub residual_ms: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutDistance {
    pub t: f64,
    pub bar: u32,
    pub downbeat: f64,
    pub distance_s: f64,
    pub distance_beats: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Duck {
    pub start: f64,
    pub end: f64,
    pub gain_db: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FitMusicReport {
    pub opensoundtrack: String,
    pub summary: String,
    pub base_bpm: f64,
    pub spans: Vec<Span>,
    pub cuts: Vec<CutDistance>,
    pub ducks: Vec<Duck>,
}

/// Music under a film: an arrangement whose section changes land on the
/// form's section changes and marks.
pub fn fit_music(
    form: &Form,
    theme: &Theme,
    st: &Style,
    base: f64,
    seeds: Seeds,
) -> anyhow::Result<(Arrangement, FitMusicReport)> {
    let length = form
        .length
        .max(form.sections.last().map(|s| s.end).unwrap_or(0.0));
    let mut edges: Vec<(f64, Option<String>)> = form
        .sections
        .iter()
        .skip(1)
        .map(|s| (s.start, None))
        .collect();
    for m in &form.marks {
        if m.t > 1e-6 && m.t < length - 1e-6 {
            edges.push((m.t, Some(m.name.clone())));
        }
    }
    edges.sort_by(|a, b| a.0.total_cmp(&b.0));
    edges.dedup_by(|b, a| {
        if (a.0 - b.0).abs() < 1e-3 {
            if a.1.is_none() {
                a.1 = b.1.take();
            }
            true
        } else {
            false
        }
    });
    edges.push((length, None));
    let lo = (base * (1.0 - MAX_DEV)).max(40.0);
    let hi = (base * (1.0 + MAX_DEV)).min(200.0);
    let mut tempo = TempoMap { points: vec![] };
    let mut sections: Vec<ArcSection> = vec![];
    let mut spans = vec![];
    let mut marks: Vec<(String, f64, u32)> = vec![];
    let (mut t, mut bar) = (0.0f64, 0u32);
    let mut prev_partial = false;
    let mut seen: std::collections::BTreeMap<String, u32> = Default::default();
    for (end, mark) in &edges {
        let d = end - t;
        if d <= 1e-6 {
            continue;
        }
        let fs = form
            .sections
            .iter()
            .rev()
            .find(|s| s.start <= t + 1e-6)
            .unwrap_or(&form.sections[0]);
        let pick = |unit: f64| -> Option<(u32, f64)> {
            let x = d * base / unit;
            [x.floor(), x.ceil()]
                .into_iter()
                .filter(|n| *n >= 1.0)
                .map(|n| (n as u32, n * unit / d))
                .filter(|(_, b)| *b >= lo - 1e-9 && *b <= hi + 1e-9)
                .min_by(|a, b| (a.1 - base).abs().total_cmp(&(b.1 - base).abs()))
        };
        let (beats, bpm) = match pick(240.0) {
            Some((n, b)) => (n * 4, b),
            None => match pick(60.0) {
                Some(x) => x,
                None => {
                    let k = ((d * base / 60.0).round() as u32).max(1);
                    (k, (k as f64 * 60.0 / d).clamp(lo, hi))
                }
            },
        };
        let (full, rest) = (beats / 4, beats % 4);
        let bars = full + u32::from(rest > 0);
        tempo.points.push(TempoPoint {
            bar,
            beat: 0.0,
            bpm,
            shape: Default::default(),
            sig: if bar == 0 || prev_partial {
                Some("4/4".into())
            } else {
                None
            },
        });
        if rest > 0 {
            if full > 0 {
                tempo.points.push(TempoPoint {
                    bar: bar + full,
                    beat: 0.0,
                    bpm,
                    shape: Default::default(),
                    sig: Some(format!("{rest}/4")),
                });
            } else if let Some(p) = tempo.points.last_mut() {
                p.sig = Some(format!("{rest}/4"));
            }
        }
        prev_partial = rest > 0;
        let base_id = if fs.name.is_empty() {
            fs.kind.clone()
        } else {
            slug(&fs.name)
        };
        let n = seen.entry(base_id.clone()).or_insert(0);
        *n += 1;
        let id = if *n == 1 {
            base_id.clone()
        } else {
            format!("{base_id}-{n}")
        };
        let landed = t + beats as f64 * 60.0 / bpm;
        spans.push(Span {
            section: id.clone(),
            role: fs.kind.clone(),
            start: t,
            end: *end,
            bars,
            beats,
            bpm,
            deviation_pct: (bpm / base - 1.0) * 100.0,
            landed,
            residual_ms: (landed - end) * 1000.0,
        });
        sections.push(ArcSection {
            id,
            role: fs.kind.clone(),
            bars,
            energy: default_energy(&fs.kind),
            energy_label: String::new(),
            layers: vec![],
            key_move: 0,
            slots: SlotLayout::default(),
            text: None,
            extra: Extra::new(),
        });
        bar += bars;
        if let Some(m) = mark {
            marks.push((m.clone(), *end, bar));
        }
        t = landed;
    }
    let arc = Arc {
        opensoundtrack: doc::version(),
        summary: String::new(),
        kind: "arc".into(),
        id: "fit-music".into(),
        title: "music fitted to a film form".into(),
        tempo: TempoRange {
            min: lo,
            max: hi,
            prefer: base,
        },
        length_targets: vec![length],
        sections,
        marks: vec![],
        extra: Extra::new(),
    };
    let mut arr = generate::build_with_tempo(&arc, theme, st, tempo, seeds);
    for (name, t, bar) in &marks {
        let qn = arr.tempo.bar_to_beats(*bar);
        arr.markers.push(Marker {
            id: format!("mark-{name}"),
            kind: MarkerKind::Music,
            name: name.clone(),
            beat: Some(qn),
            secs: None,
            reaper: None,
            extra: Extra::new(),
        });
        let _ = t;
    }
    for (i, c) in form.cuts.iter().enumerate() {
        arr.markers.push(Marker {
            id: format!("cut-{}", i + 1),
            kind: MarkerKind::Film,
            name: "cut".into(),
            beat: None,
            secs: Some(*c),
            reaper: None,
            extra: Extra::new(),
        });
    }
    for m in &form.marks {
        arr.markers.push(Marker {
            id: format!("film-{}", m.name),
            kind: MarkerKind::Film,
            name: m.name.clone(),
            beat: None,
            secs: Some(m.t),
            reaper: None,
            extra: Extra::new(),
        });
    }
    if !form.speech.is_empty() {
        arr.extensions
            .insert("speech".into(), serde_json::json!(form.speech));
    }
    arr.refresh_labels();
    let grid = Grid::from_arrangement(&arr);
    let cuts = form
        .cuts
        .iter()
        .filter_map(|&c| {
            grid.nearest_downbeat(c).map(|(bar, db)| {
                let bpm = arr.tempo.bpm_at_beats(arr.tempo.secs_to_beats(c));
                CutDistance {
                    t: c,
                    bar,
                    downbeat: db,
                    distance_s: db - c,
                    distance_beats: (db - c) * bpm / 60.0,
                }
            })
        })
        .collect();
    let ducks = form
        .speech
        .iter()
        .map(|(a, b)| Duck {
            start: *a,
            end: *b,
            gain_db: SPEECH_DUCK_DB,
        })
        .collect();
    let worst = spans
        .iter()
        .map(|s| s.residual_ms.abs())
        .fold(0.0, f64::max);
    let summary = doc::clip_summary(format!(
        "Music fitted to a {:.1} s form at {base:.1} bpm ±8%: {} spans, worst landing {worst:.1} ms off its cut or mark, {} speech windows ducked {SPEECH_DUCK_DB} dB.",
        length,
        spans.len(),
        form.speech.len()
    ));
    Ok((
        arr,
        FitMusicReport {
            opensoundtrack: doc::version(),
            summary,
            base_bpm: base,
            spans,
            cuts,
            ducks,
        },
    ))
}

/// Under speech the melody is silent and the rest plays quietly (the rule of
/// sdsp-score's `enforce`), on realised notes.
pub fn duck_speech(arr: &Arrangement, notes: Vec<RNote>) -> Vec<RNote> {
    let speech: Vec<(f64, f64)> = arr
        .extensions
        .get("speech")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default();
    if speech.is_empty() {
        return notes;
    }
    notes
        .into_iter()
        .filter_map(|mut n| {
            let (a, b) = (
                arr.tempo.beats_to_secs(n.beat),
                arr.tempo.beats_to_secs(n.beat + n.dur),
            );
            let under = speech.iter().any(|(lo, hi)| a < *hi && b > *lo);
            if !under {
                return Some(n);
            }
            if n.layer == "melody" {
                return None;
            }
            n.vel = n.vel.min(SPEECH_VEL);
            Some(n)
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutMove {
    pub t: f64,
    pub to: f64,
    pub moved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bar: Option<u32>,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shot {
    pub from: f64,
    pub to: f64,
    pub bars: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FitCuts {
    pub opensoundtrack: String,
    pub summary: String,
    pub tolerance: f64,
    pub cuts: Vec<CutMove>,
    pub added: Vec<CutMove>,
    pub shots: Vec<Shot>,
}

/// Film → music: snap proposed cuts to the grid within `tol` seconds.
pub fn fit_cuts(g: &Grid, cuts: &[f64], tol: f64) -> FitCuts {
    let phrase_starts: Vec<(u32, f64)> = g.phrases.iter().map(|p| (p.bar, p.t0)).collect();
    let nearest = |list: &[(u32, f64)], t: f64| {
        list.iter()
            .copied()
            .min_by(|a, b| (a.1 - t).abs().total_cmp(&(b.1 - t).abs()))
    };
    let downbeats: Vec<(u32, f64)> = g.bars.iter().map(|b| (b.bar, b.t)).collect();
    let mut out = vec![];
    let mut sorted = cuts.to_vec();
    sorted.sort_by(f64::total_cmp);
    for &c in &sorted {
        let ph = nearest(&phrase_starts, c).filter(|(_, t)| (t - c).abs() <= tol + 1e-9);
        let db = nearest(&downbeats, c);
        let m = match (ph, db) {
            (Some((bar, t)), _) => CutMove { t: c, to: t, moved: (t - c).abs() > 1e-9, bar: Some(bar), reason: format!("{:+.3} s onto the phrase start at bar {}", t - c, bar + 1) },
            (None, Some((bar, t))) if (t - c).abs() <= tol + 1e-9 => {
                CutMove { t: c, to: t, moved: (t - c).abs() > 1e-9, bar: Some(bar), reason: format!("{:+.3} s onto the downbeat of bar {}", t - c, bar + 1) }
            }
            (None, Some((bar, t))) => CutMove {
                t: c,
                to: c,
                moved: false,
                bar: None,
                reason: format!("stays: the nearest downbeat (bar {}, {:.3} s) is {:.3} s away, beyond the {:.3} s tolerance", bar + 1, t, (t - c).abs(), tol),
            },
            (None, None) => CutMove { t: c, to: c, moved: false, bar: None, reason: "stays: the grid has no bars".into() },
        };
        out.push(m);
    }
    let mut added = vec![];
    for s in g.sections.iter().skip(1) {
        if !out.iter().any(|m| (m.to - s.t0).abs() <= tol + 1e-9) {
            added.push(CutMove {
                t: s.t0,
                to: s.t0,
                moved: false,
                bar: Some(s.bar),
                reason: format!(
                    "a cut on the section change into {} at bar {}",
                    s.role,
                    s.bar + 1
                ),
            });
        }
    }
    let mut times: Vec<f64> = vec![0.0];
    times.extend(out.iter().map(|m| m.to));
    times.extend(added.iter().map(|m| m.to));
    times.push(g.length_s);
    times.sort_by(f64::total_cmp);
    times.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    let bars_at = |t: f64| {
        let qn = g.tempo.secs_to_beats(t);
        let (bar, off) = g.tempo.beats_to_bar(qn);
        bar as f64 + off / crate::tempo::bar_qn(g.tempo.sig_at_bar(bar))
    };
    let shots = times
        .windows(2)
        .map(|w| Shot {
            from: w[0],
            to: w[1],
            bars: ((bars_at(w[1]) - bars_at(w[0])) * 1000.0).round() / 1000.0,
        })
        .collect();
    let moved = out.iter().filter(|m| m.moved).count();
    let summary = doc::clip_summary(format!(
        "{} proposed cuts against a {} bar grid: {} moved onto the grid, {} stayed with a reason, {} added on section changes; tolerance {:.2} s.",
        out.len(),
        g.length_bars,
        moved,
        out.iter().filter(|m| !m.moved && m.bar.is_none()).count(),
        added.len(),
        tol
    ));
    FitCuts {
        opensoundtrack: doc::version(),
        summary,
        tolerance: tol,
        cuts: out,
        added,
        shots,
    }
}
