//! sdsp-score's theme: key, mode, bpm, chords, motif in scale degrees, style.

use serde_json::{Map, Value};

pub const NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
pub const MAJOR: [i64; 7] = [0, 2, 4, 5, 7, 9, 11];
pub const MINOR: [i64; 7] = [0, 2, 3, 5, 7, 8, 10];

pub fn scale(minor: bool) -> &'static [i64; 7] {
    if minor {
        &MINOR
    } else {
        &MAJOR
    }
}

fn flat(name: &str) -> &str {
    match name {
        "Db" => "C#",
        "Eb" => "D#",
        "Gb" => "F#",
        "Ab" => "G#",
        "Bb" => "A#",
        "Cb" => "B",
        "Fb" => "E",
        "B#" => "C",
        "E#" => "F",
        other => other,
    }
}

/// "C#", "Eb" → pitch class.
pub fn key_pc(name: &str) -> Result<i64, String> {
    let n = flat(name.trim());
    NAMES
        .iter()
        .position(|x| *x == n)
        .map(|i| i as i64)
        .ok_or_else(|| format!("unknown key «{name}»"))
}

/// "Dm", "A#", "Cmaj7" → (root pc, minor).
pub fn parse_chord(name: &str) -> Result<(i64, bool), String> {
    let s = name.trim();
    let mut chars = s.chars();
    let letter = chars
        .next()
        .filter(|c| ('A'..='G').contains(c))
        .ok_or_else(|| format!("unknown chord «{name}»"))?;
    let rest: String = chars.collect();
    let (acc, tail) = match rest.chars().next() {
        Some(c @ ('#' | 'b')) => (c.to_string(), &rest[1..]),
        _ => (String::new(), rest.as_str()),
    };
    let root = key_pc(&format!("{letter}{acc}")).map_err(|_| format!("unknown chord «{name}»"))?;
    let minor = tail.starts_with('m') && !tail.starts_with("maj");
    Ok((root, minor))
}

pub fn deg_to_midi(deg: i64, tonic: i64, scale: &[i64; 7]) -> i64 {
    let (o, r) = super::pyrand::pdivmod(deg - 1, 7);
    tonic + 12 * o + scale[r as usize]
}

#[derive(Clone, Debug)]
pub struct Style {
    pub raw: Map<String, Value>,
}

fn default_style() -> Map<String, Value> {
    let v = serde_json::json!({
        "lead": ["wave", 14],
        "ostinato": ["kubyz", 1],
        "arp": ["pad", 6],
        "pad": ["pad", 9],
        "bass": ["wave", 3],
        "pool": ["motif", "arp", "ostinato", "motif_seq", "motif_inv", "arp", "motif_retro", "motif_aug"],
        "talk_pool": ["bed", "halo", "drone", "bed", "halo"],
        "view_tempo": [1.12, 1.06, 1.15, 1.09],
        "talk_tempo": [0.88, 0.9],
        "energy": 1.0,
        "fills": true,
        "under_motif": "pad",
        "gains": {}
    });
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

impl Style {
    pub fn from_overrides(over: Option<&Map<String, Value>>) -> Self {
        let mut raw = default_style();
        if let Some(o) = over {
            for (k, v) in o {
                raw.insert(k.clone(), v.clone());
            }
        }
        Style { raw }
    }
    /// `[instrument, preset]` of a role.
    pub fn inst(&self, role: &str) -> (String, String) {
        match self.raw.get(role).and_then(Value::as_array) {
            Some(a) if a.len() >= 2 => (py_str(&a[0]), py_str(&a[1])),
            _ => (role.to_string(), "0".into()),
        }
    }
    pub fn list(&self, key: &str) -> Vec<String> {
        self.raw
            .get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().map(py_str).collect())
            .unwrap_or_default()
    }
    pub fn floats(&self, key: &str) -> Vec<f64> {
        self.raw
            .get(key)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_f64).collect())
            .unwrap_or_default()
    }
    pub fn num(&self, key: &str, default: f64) -> f64 {
        self.raw.get(key).and_then(Value::as_f64).unwrap_or(default)
    }
    pub fn text(&self, key: &str, default: &str) -> String {
        self.raw
            .get(key)
            .map(py_str)
            .unwrap_or_else(|| default.to_string())
    }
    pub fn flag(&self, key: &str, default: bool) -> bool {
        self.raw.get(key).map(truthy).unwrap_or(default)
    }
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub key: i64,
    pub minor: bool,
    pub bpm: f64,
    pub chords: Vec<(i64, bool)>,
    pub motif: Vec<(i64, f64)>,
    pub style: Style,
    pub name: String,
}

impl Theme {
    pub fn scale(&self) -> &'static [i64; 7] {
        scale(self.minor)
    }
    pub fn label(&self) -> String {
        format!(
            "{} ({}{})",
            self.name,
            NAMES[self.key as usize],
            if self.minor { "m" } else { "" }
        )
    }
    pub fn from_value(d: &Value) -> Result<Self, String> {
        let chords = d
            .get("chords")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|c| parse_chord(c.as_str().unwrap_or("")))
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()?
            .unwrap_or_default();
        let motif = d
            .get("motif")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|n| {
                        (
                            n.get("deg").and_then(Value::as_f64).unwrap_or(1.0) as i64,
                            n.get("beats").and_then(Value::as_f64).unwrap_or(1.0),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Theme {
            key: key_pc(d.get("key").and_then(Value::as_str).unwrap_or("C"))?,
            minor: d.get("mode").and_then(Value::as_str).unwrap_or("minor") == "minor",
            bpm: d.get("bpm").and_then(Value::as_f64).unwrap_or(72.0),
            chords,
            motif,
            style: Style::from_overrides(d.get("style").and_then(Value::as_object)),
            name: d
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("тема")
                .to_string(),
        })
    }
}
