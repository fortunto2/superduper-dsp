//! Port of sdsp-score `arrange.py`: form + theme → phrases → notes.

use super::music::*;
use super::pyrand::{pmod, round_int};
use super::theme::{Theme, NAMES};
use crate::form::{Form, FILM_KINDS, SONG_KINDS};

pub const SEED_NOTES: u64 = 7;
pub const SEED_DRUMS: u64 = 11;
pub const BRIDGE_SHIFT: i64 = 5;

pub struct SongSpec {
    pub pool: &'static [&'static str],
    pub head: Option<&'static str>,
    pub energy: f64,
    pub drums: &'static str,
    pub bars: usize,
    pub layers: &'static [&'static str],
}

pub fn song_spec(kind: &str) -> Option<SongSpec> {
    Some(match kind {
        "intro" => SongSpec {
            pool: &["halo", "drone"],
            head: None,
            energy: 0.62,
            drums: "none",
            bars: 8,
            layers: &["thread"],
        },
        "verse" => SongSpec {
            pool: &["ostinato", "arp", "motif_seq", "motif_retro"],
            head: None,
            energy: 0.85,
            drums: "light",
            bars: 8,
            layers: &[],
        },
        "chorus" => SongSpec {
            pool: &["motif_inv", "motif_seq", "motif_aug"],
            head: Some("motif"),
            energy: 1.02,
            drums: "full",
            bars: 8,
            layers: &[],
        },
        "bridge" => SongSpec {
            pool: &["motif_inv", "motif_retro"],
            head: None,
            energy: 0.9,
            drums: "half",
            bars: 8,
            layers: &[],
        },
        "outro" => SongSpec {
            pool: &["motif_aug", "halo", "drone"],
            head: None,
            energy: 0.72,
            drums: "soft",
            bars: 4,
            layers: &[],
        },
        _ => return None,
    })
}

pub fn transposed(theme: &Theme, shift: i64, name: &str) -> Theme {
    let mut t = theme.clone();
    t.key = pmod(theme.key + shift, 12);
    t.name = name.into();
    t.chords = theme
        .chords
        .iter()
        .map(|(r, m)| (pmod(r + shift, 12), *m))
        .collect();
    t
}

pub fn song_phrases(sections: &[Section], themes: &[Theme]) -> Vec<Phrase> {
    let mut out: Vec<Phrase> = Vec::new();
    let mut occ: Vec<(String, usize)> = vec![];
    let mut used: Vec<(String, i64)> = vec![];
    for (si, s) in sections.iter().enumerate() {
        let Some(spec) = song_spec(&s.kind) else {
            continue;
        };
        let n_occ = match occ.iter_mut().find(|(k, _)| *k == s.kind) {
            Some((_, c)) => {
                *c += 1;
                *c - 1
            }
            None => {
                occ.push((s.kind.clone(), 1));
                0
            }
        };
        let theme = &themes[s.theme];
        let beat = 60.0 / s.bpm;
        let bar = beat * 4.0;
        let bars = 1.max(round_int(s.length() / bar)) as usize;
        let (mut sizes, mut left) = (vec![], bars);
        while left > 0 {
            let size = if left >= spec.bars + 4 || left == spec.bars {
                spec.bars
            } else {
                left
            };
            sizes.push(size);
            left -= size;
        }
        let mut t = s.start;
        for (k, &size) in sizes.iter().enumerate() {
            let pool = spec.pool;
            let tex: &str = if k == 0 && spec.head.is_some() {
                spec.head.unwrap_or("motif")
            } else {
                let mut x = pool[(n_occ * 2 + k) % pool.len()];
                if out.last().is_some_and(|p| p.texture == x) {
                    x = pool[(n_occ * 2 + k + 1) % pool.len()];
                }
                x
            };
            let var = match used.iter_mut().find(|(k2, _)| k2 == tex) {
                Some((_, c)) => {
                    *c += 1;
                    *c - 1
                }
                None => {
                    used.push((tex.to_string(), 1));
                    0
                }
            };
            let end = if k == sizes.len() - 1 {
                s.end
            } else {
                t + size as f64 * bar
            };
            let mut energy = spec.energy;
            if s.kind == "chorus" {
                energy += 0.06 * n_occ as f64;
            }
            if s.kind == "outro" && sizes.len() > 1 {
                energy *= 1.0 - 0.45 * k as f64 / (sizes.len() - 1) as f64;
            }
            let mut ph = Phrase::new(t, end, beat, tex, var, si, energy);
            ph.drums = spec.drums.into();
            if ["halo", "drone", "bed"].contains(&tex) {
                ph.layers.extend(spec.layers.iter().map(|x| x.to_string()));
            }
            let hr = if ["halo", "drone", "motif_aug"].contains(&tex) || var % 3 == 2 {
                2.0
            } else {
                1.0
            };
            let mut tc = t;
            let mut ci: usize = out
                .iter()
                .filter(|p| p.section == si)
                .map(|p| p.changes.len())
                .sum();
            while tc < end - beat * 0.5 {
                ph.changes.push((tc, theme.chords[ci % theme.chords.len()]));
                ci += 1;
                tc += hr * bar;
            }
            out.push(ph);
            t = end;
        }
    }
    modulate(&mut out, sections, themes);
    out
}

pub struct Score {
    pub length: f64,
    pub sections: Vec<Section>,
    pub themes: Vec<Theme>,
    pub phrases: Vec<Phrase>,
    pub notes: Vec<(String, Vec<Note>)>,
    pub speech: Vec<(f64, f64)>,
    pub holes: Vec<(f64, f64)>,
    pub lifts: Vec<(String, f64, f64, f64)>,
    pub motif_onsets: Vec<(f64, String)>,
}

impl Score {
    pub fn ctx(&self) -> Ctx<'_> {
        Ctx {
            sections: &self.sections,
            themes: &self.themes,
        }
    }
}

pub fn build_score(
    form: &Form,
    theme: &Theme,
    theme2: Option<&Theme>,
    seed: Option<u64>,
) -> Result<Score, String> {
    if form.sections.is_empty() {
        return Err("the form has no sections (в форме нет секций)".into());
    }
    for fs in &form.sections {
        if !SONG_KINDS.contains(&fs.kind.as_str()) && !FILM_KINDS.contains(&fs.kind.as_str()) {
            return Err(format!(
                "unknown section kind «{}» for the sdsp-score arranger",
                fs.kind
            ));
        }
    }
    let seed = seed.unwrap_or(SEED_NOTES);
    let mut themes = vec![theme.clone()];
    if let Some(t2) = theme2 {
        themes.push(t2.clone());
    }
    let mut sections: Vec<Section> = form
        .sections
        .iter()
        .map(|fs| {
            let hit = theme2.is_some()
                && (fs.theme == 2
                    || form
                        .theme2_for
                        .iter()
                        .any(|w| fs.kind == *w || fs.name.starts_with(w.as_str())));
            Section {
                start: fs.start,
                end: fs.end,
                kind: fs.kind.clone(),
                chapter: fs.name.clone(),
                bpm: 0.0,
                theme: usize::from(hit),
            }
        })
        .collect();
    assign_tempo(&mut sections, &themes, &form.tempo_map)?;
    for (fs, s) in form.sections.iter().zip(sections.iter_mut()) {
        if fs.bpm != 0.0 {
            s.bpm = fs.bpm;
        }
    }
    let mut phrases = if form.is_song() {
        for s in sections.iter_mut() {
            if s.kind == "bridge" {
                let base = themes[s.theme].clone();
                themes.push(transposed(
                    &base,
                    BRIDGE_SHIFT,
                    &format!("{} · бридж", base.name),
                ));
                s.theme = themes.len() - 1;
            }
        }
        let mut ph = song_phrases(&sections, &themes);
        for p in ph.iter_mut() {
            snap_changes(p, &form.cuts);
        }
        ph
    } else {
        make_phrases(&sections, &themes, &form.cuts)
    };
    for th in &themes {
        if th.chords.is_empty() || th.motif.is_empty() {
            return Err(format!("theme «{}» needs chords and a motif", th.name));
        }
    }
    let mut w = Writer::new(seed, &form.speech);
    {
        let cx = Ctx {
            sections: &sections,
            themes: &themes,
        };
        for ph in &phrases {
            write_phrase(&mut w, &cx, ph);
        }
    }
    let mut lifts: Vec<(String, f64, f64, f64)> = phrases
        .iter()
        .flat_map(|ph| {
            ph.lift
                .iter()
                .map(move |(r, db)| (r.clone(), ph.start, ph.end, *db))
        })
        .collect();
    for &t in &form.accents {
        let Some(i) = phrases.iter().position(|p| p.start <= t && t < p.end) else {
            continue;
        };
        let mut wide = phrases[i].clone();
        wide.end = wide.end.max(t + 30.0);
        let cx = Ctx {
            sections: &sections,
            themes: &themes,
        };
        let motif = cx.theme(&wide).motif.clone();
        let end = w.motif_line(&cx, &wide, &motif, t, 88.0, 0, 1.0, None, "accent");
        lifts.push(("pad".into(), t, end, 4.0));
        let ph = &mut phrases[i];
        let add = format!("акцент {t:.1} с: мотив в полный голос");
        ph.note = if ph.note.is_empty() {
            add
        } else {
            format!("{}; {add}", ph.note)
        };
    }
    let notes = enforce(&w.notes, &form.speech, &form.holes);
    let length = form
        .length
        .max(sections.last().map(|s| s.end).unwrap_or(0.0));
    Ok(Score {
        length,
        sections,
        themes,
        phrases,
        notes,
        speech: form.speech.clone(),
        holes: form.holes.clone(),
        lifts,
        motif_onsets: w.motif_onsets,
    })
}

pub fn bars_of(score: &Score) -> Vec<(f64, f64, f64)> {
    let mut out = vec![];
    for ph in &score.phrases {
        let mut t = ph.start;
        while t < ph.end - 1e-6 {
            out.push((t, ph.end.min(t + ph.bar()), ph.beat));
            t += ph.bar();
        }
    }
    out
}

pub fn silent_gaps(score: &Score, longest: f64) -> Vec<(f64, f64)> {
    let mut spans: Vec<(f64, f64)> = score
        .notes
        .iter()
        .flat_map(|(_, ns)| ns.iter().map(|n| (n.at, n.at + n.dur)))
        .collect();
    spans.extend(score.holes.iter().cloned());
    let spans = merge_spans(&spans, 0.0);
    let mut edges = vec![0.0];
    for (a, b) in spans {
        edges.push(a);
        edges.push(b);
    }
    edges.push(score.length);
    edges
        .chunks(2)
        .filter(|p| p.len() == 2 && p[1] - p[0] > longest)
        .map(|p| (p[0], p[1]))
        .collect()
}

pub struct Diversity {
    pub windows: usize,
    pub repeat_share: f64,
    pub textures: Vec<String>,
    pub gaps: Vec<(f64, f64)>,
}

/// Fingerprint every 8-bar window; the share that equals the one before.
pub fn diversity(score: &Score) -> Diversity {
    let mut all: Vec<(f64, &str, f64, i64)> = score
        .notes
        .iter()
        .flat_map(|(t, ns)| ns.iter().map(move |n| (n.at, t.as_str(), n.dur, n.pitch)))
        .collect();
    all.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then(a.1.cmp(b.1))
            .then(a.2.total_cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });
    let bars = bars_of(score);
    let mut fps: Vec<Vec<(String, usize, i64, i64, i64)>> = vec![];
    let mut i = 0;
    while i + 8 <= bars.len() {
        let mut fp = vec![];
        for (bi, (t0, t1, beat)) in bars[i..i + 8].iter().enumerate() {
            for (at, tr, dur, p) in all.iter().filter(|n| n.0 >= t0 - 1e-6 && n.0 < t1 - 1e-6) {
                fp.push((
                    tr.to_string(),
                    bi,
                    round_int((at - t0) / beat * 4.0),
                    *p,
                    round_int(dur / beat * 4.0),
                ));
            }
        }
        fp.sort();
        fps.push(fp);
        i += 8;
    }
    let rep = (1..fps.len()).filter(|&i| fps[i] == fps[i - 1]).count();
    let mut textures: Vec<String> = score.phrases.iter().map(|p| p.texture.clone()).collect();
    textures.sort();
    textures.dedup();
    Diversity {
        windows: fps.len(),
        repeat_share: rep as f64 / (fps.len().max(2) - 1) as f64,
        textures,
        gaps: silent_gaps(score, 20.0),
    }
}

pub fn chord_name(c: (i64, bool)) -> String {
    format!("{}{}", NAMES[c.0 as usize], if c.1 { "m" } else { "" })
}
