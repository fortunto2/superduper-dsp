//! `Form`: the film's time as the music sees it (seconds).
//!
//! Sections on a time line plus what the music must respect: cuts, speech
//! windows, holes, accents and named marks (hook end, reveal, end card). Read
//! from sdsp-score's form.json (same keys) or from an OTIO timeline
//! ([`crate::otio::form_from_otio`]). Unknown keys round-trip untouched.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::legacy::pyrand::round_n;

pub const SONG_KINDS: [&str; 5] = ["intro", "verse", "chorus", "bridge", "outro"];
pub const FILM_KINDS: [&str; 3] = ["card", "talk", "view"];
pub const DEFAULT_FORM: &str =
    "intro:8,verse:16,chorus:16,verse:16,chorus:16,bridge:8,chorus:16,outro:8";
pub const BPM_RANGE: (f64, f64) = (40.0, 200.0);

fn is_zero_f(x: &f64) -> bool {
    *x == 0.0
}
fn is_zero_u(x: &u32) -> bool {
    *x == 0
}
fn is_one(x: &u32) -> bool {
    *x == 1
}
fn one() -> u32 {
    1
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FormSection {
    pub start: f64,
    pub end: f64,
    pub kind: String,
    #[serde(default, alias = "chapter", skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "is_zero_u")]
    pub bars: u32,
    #[serde(default, skip_serializing_if = "is_zero_f")]
    pub bpm: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub theme: u32,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl FormSection {
    pub fn new(start: f64, end: f64, kind: &str, name: &str) -> Self {
        FormSection {
            start,
            end,
            kind: kind.into(),
            name: name.into(),
            bars: 0,
            bpm: 0.0,
            theme: 1,
            extra: Map::new(),
        }
    }
}

/// A named point in film time: a reveal, the end card, the logo.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Mark {
    pub name: String,
    pub t: f64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Form {
    #[serde(default)]
    pub length: f64,
    pub sections: Vec<FormSection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cuts: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub speech: Vec<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<(f64, f64)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accents: Vec<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<Mark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_audio: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub theme2_for: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tempo_map: Vec<(f64, f64, f64)>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Form {
    pub fn is_song(&self) -> bool {
        self.sections
            .iter()
            .all(|s| SONG_KINDS.contains(&s.kind.as_str()))
    }

    pub fn load(path: &std::path::Path) -> anyhow::Result<Form> {
        let text = std::fs::read_to_string(path)?;
        let mut f: Form =
            serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        if f.sections.is_empty() {
            anyhow::bail!("{}: the form has no sections", path.display());
        }
        for s in &f.sections {
            if s.end <= s.start {
                anyhow::bail!("{}: section {}–{} is empty", path.display(), s.start, s.end);
            }
            if s.bpm != 0.0 {
                check_bpm(s.bpm, &format!("section {}", s.name))?;
            }
        }
        for (lo, hi, bpm) in &f.tempo_map {
            check_bpm(*bpm, &format!("tempo_map {lo}-{hi}"))?;
        }
        if f.length == 0.0 {
            f.length = f.sections.last().map(|s| s.end).unwrap_or(0.0);
        }
        Ok(f)
    }

    /// Every time a section change must land on: section starts after the
    /// first, cuts, marks. Sorted, deduplicated within 1 ms.
    pub fn targets(&self) -> Vec<f64> {
        let mut v: Vec<f64> = self.sections.iter().skip(1).map(|s| s.start).collect();
        v.extend(self.marks.iter().map(|m| m.t));
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
        v
    }
}

pub fn check_bpm(bpm: f64, where_: &str) -> anyhow::Result<f64> {
    if !(BPM_RANGE.0..=BPM_RANGE.1).contains(&bpm) {
        anyhow::bail!("{where_}: tempo {bpm} outside 40..200 (вне 40..200)");
    }
    Ok(bpm)
}

/// The sketch's form: any section role (build, drop, hook…) and any bar count,
/// «intro:8,verse:4,build:2,chorus:8». The legacy `arrange` keeps [`parse_spec`].
pub fn parse_sketch_spec(spec: &str) -> anyhow::Result<Vec<(String, u32)>> {
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (role, bars) = part
            .split_once(':')
            .ok_or_else(|| anyhow::anyhow!("--form: «{part}» needs bars, «verse:16»"))?;
        let role = role.trim().to_lowercase();
        if role.is_empty() || !role.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            anyhow::bail!("--form: «{part}»: a role is one word, «build:2»");
        }
        let n: u32 = bars
            .trim()
            .parse()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| anyhow::anyhow!("--form: «{part}» needs a positive bar count"))?;
        out.push((role, n));
    }
    if out.is_empty() {
        anyhow::bail!("--form is empty");
    }
    Ok(out)
}

/// «intro:8,verse:16,…» → [(kind, bars)]; bars a positive multiple of 4.
pub fn parse_spec(spec: &str) -> anyhow::Result<Vec<(String, u32)>> {
    let mut out = Vec::new();
    for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (kind, bars) = part.split_once(':').unwrap_or((part, ""));
        let kind = kind.trim().to_lowercase();
        if !SONG_KINDS.contains(&kind.as_str()) {
            anyhow::bail!(
                "--form: unknown section «{kind}» (known: {})",
                SONG_KINDS.join(", ")
            );
        }
        let n: i64 = bars
            .trim()
            .parse()
            .map_err(|_| anyhow::anyhow!("--form: «{part}» needs bars, «verse:16»"))?;
        if n <= 0 || n % 4 != 0 {
            anyhow::bail!("--form: «{part}» bars must be a multiple of 4");
        }
        out.push((kind, n as u32));
    }
    if out.is_empty() {
        anyhow::bail!("--form is empty");
    }
    Ok(out)
}

pub fn form_tempo_factor(kind: &str, factors: Option<&Map<String, Value>>) -> f64 {
    if let Some(f) = factors.and_then(|m| m.get(kind)).and_then(Value::as_f64) {
        return f;
    }
    match kind {
        "intro" => 0.94,
        "verse" => 1.0,
        "chorus" => 1.05,
        "bridge" => 0.92,
        "outro" => 0.9,
        _ => 1.0,
    }
}

pub fn tempo_of(kind: &str, bpm: f64, factors: Option<&Map<String, Value>>) -> anyhow::Result<f64> {
    check_bpm(
        round_n(bpm * form_tempo_factor(kind, factors), 2),
        &format!("section {kind}"),
    )
}

/// Sections on the time line, each at its own tempo; names count repeats.
pub fn song_form(
    spec: &[(String, u32)],
    bpm: f64,
    factors: Option<&Map<String, Value>>,
) -> anyhow::Result<Form> {
    check_bpm(bpm, "theme")?;
    let mut t = 0.0;
    let mut secs = Vec::new();
    let mut seen: Vec<(String, u32)> = Vec::new();
    for (kind, bars) in spec {
        let sb = tempo_of(kind, bpm, factors)?;
        let n = match seen.iter_mut().find(|(k, _)| k == kind) {
            Some((_, c)) => {
                *c += 1;
                *c
            }
            None => {
                seen.push((kind.clone(), 1));
                1
            }
        };
        let end = t + (bars * 4) as f64 * 60.0 / sb;
        let mut s = FormSection::new(round_n(t, 4), round_n(end, 4), kind, &format!("{kind} {n}"));
        s.bars = *bars;
        s.bpm = sb;
        secs.push(s);
        t = end;
    }
    let cuts = secs.iter().skip(1).map(|s| s.start).collect();
    Ok(Form {
        length: round_n(t, 4),
        sections: secs,
        cuts,
        ..Default::default()
    })
}

/// The default form scaled to `seconds` (port of sdsp-score `spec_for_length`).
pub fn spec_for_length(
    seconds: f64,
    bpm: f64,
    factors: Option<&Map<String, Value>>,
) -> anyhow::Result<Vec<(String, u32)>> {
    if seconds < 20.0 {
        anyhow::bail!("--length {seconds}: no form shorter than 20 s");
    }
    let sp = |v: &[(&str, u32)]| {
        v.iter()
            .map(|(k, b)| (k.to_string(), *b))
            .collect::<Vec<_>>()
    };
    let templates = [
        parse_spec(DEFAULT_FORM)?,
        sp(&[
            ("intro", 8),
            ("verse", 16),
            ("chorus", 16),
            ("bridge", 8),
            ("chorus", 16),
            ("outro", 8),
        ]),
        sp(&[
            ("intro", 4),
            ("verse", 8),
            ("chorus", 8),
            ("verse", 8),
            ("chorus", 8),
            ("outro", 4),
        ]),
        sp(&[("intro", 4), ("verse", 8), ("chorus", 8), ("outro", 4)]),
    ];
    let secs = |s: &[(String, u32)]| song_form(s, bpm, factors).map(|f| f.length);
    let mut chosen = None;
    for tpl in &templates {
        let floor: Vec<_> = tpl.iter().map(|(k, _)| (k.clone(), 4)).collect();
        if secs(&floor)? <= seconds {
            chosen = Some(tpl.clone());
            break;
        }
    }
    let Some(tpl) = chosen else {
        return Ok(sp(&[("intro", 4), ("chorus", 4), ("outro", 4)]));
    };
    let scale = seconds / secs(&tpl)?;
    let mut spv: Vec<(String, u32)> = tpl
        .iter()
        .map(|(k, b)| {
            (
                k.clone(),
                ((*b as f64 * scale / 4.0).round_ties_even() as u32 * 4).max(4),
            )
        })
        .collect();
    let grow: Vec<usize> = spv
        .iter()
        .enumerate()
        .filter(|(_, (k, _))| k == "chorus" || k == "verse")
        .map(|(i, _)| i)
        .collect();
    for step in 0..64 {
        let cur = secs(&spv)?;
        let total: u32 = spv.iter().map(|(_, b)| b).sum();
        let block = cur / total as f64 * 4.0;
        if (cur - seconds).abs() <= block / 2.0 {
            break;
        }
        let i = grow[step % grow.len()];
        if cur < seconds {
            spv[i].1 += 4;
        } else if spv[i].1 > 4 {
            spv[i].1 -= 4;
        }
    }
    Ok(spv)
}

#[cfg(test)]
mod sketch_spec_tests {
    #[test]
    fn a_two_bar_build_is_a_section() {
        let s = super::parse_sketch_spec("verse:4, build:2,chorus:8").unwrap();
        assert_eq!(s[1], ("build".to_string(), 2));
        assert!(super::parse_sketch_spec("verse:0").is_err());
        assert!(super::parse_sketch_spec("verse").is_err());
    }
}
