//! Genre styles are data (`styles/<genre>.toml`), not code: progressions by
//! section role and mode, cadences, borrowed chords, bass rhythms, melody
//! rhythm cells, drum patterns by energy. Three ship: pop, cinematic, lofi.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Style {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub progressions: BTreeMap<String, BTreeMap<String, Vec<Vec<String>>>>,
    #[serde(default)]
    pub cadences: BTreeMap<String, Vec<Vec<String>>>,
    #[serde(default)]
    pub borrowed: BTreeMap<String, Vec<String>>,
    pub bass: BassStyle,
    pub melody: MelodyStyle,
    pub drums: BTreeMap<String, BTreeMap<String, Vec<f64>>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct BassStyle {
    pub low: Vec<f64>,
    pub mid: Vec<f64>,
    pub high: Vec<f64>,
    #[serde(default)]
    pub approach: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct MelodyStyle {
    pub rhythms: Vec<Vec<f64>>,
}

pub const STOCK: [(&str, &str); 3] = [
    ("pop", include_str!("../styles/pop.toml")),
    ("cinematic", include_str!("../styles/cinematic.toml")),
    ("lofi", include_str!("../styles/lofi.toml")),
];

/// A stock style by name, or a path to a `.toml`.
pub fn load(name_or_path: &str) -> anyhow::Result<Style> {
    let text = match STOCK.iter().find(|(n, _)| *n == name_or_path) {
        Some((_, t)) => t.to_string(),
        None => std::fs::read_to_string(name_or_path).map_err(|e| {
            anyhow::anyhow!(
                "style «{name_or_path}»: not a stock style ({}) and not a file: {e}",
                STOCK.map(|x| x.0).join(", ")
            )
        })?,
    };
    Ok(toml::from_str(&text)?)
}

pub fn level(energy: f64) -> &'static str {
    if energy < 0.5 {
        "low"
    } else if energy < 0.85 {
        "mid"
    } else {
        "high"
    }
}

pub fn drum_gm(part: &str) -> u8 {
    match part {
        "kick" => 36,
        "snare" => 38,
        "clap" => 39,
        "hat" => 42,
        "open" => 46,
        "tom" => 45,
        "crash" => 49,
        "rim" => 37,
        _ => 42,
    }
}

impl Style {
    pub fn progressions_for(&self, mode: &str, role: &str) -> Vec<Vec<String>> {
        let m = self
            .progressions
            .get(mode)
            .or_else(|| self.progressions.get("major"));
        m.and_then(|m| m.get(role).or_else(|| m.get("default")))
            .cloned()
            .unwrap_or_else(|| vec![vec!["I".into()]])
    }
    pub fn bass_rhythm(&self, energy: f64) -> &[f64] {
        match level(energy) {
            "low" => &self.bass.low,
            "mid" => &self.bass.mid,
            _ => &self.bass.high,
        }
    }
}
