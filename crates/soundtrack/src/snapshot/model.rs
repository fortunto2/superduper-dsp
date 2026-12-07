//! `soundtrack style-from-snapshot`: a REAPER project snapshot (JSON, read through the
//! The snapshot, the map and sdsp-chain's parameter tables.

use std::collections::{BTreeMap, HashMap};

use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::Value as Json;
use toml::Table;

// ---------------------------------------------------------------- the snapshot

#[derive(Debug, Deserialize)]
pub struct Snapshot {
    /// One point per beat: `[time, bpm, num, den]`.
    pub tempo: Vec<Vec<f64>>,
    pub regions: Vec<(f64, f64, String)>,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub master: Vec<Fx>,
    #[serde(default)]
    pub notes: BTreeMap<String, NoteTrack>,
    #[serde(default)]
    pub arrangement: Vec<Arr>,
}

#[derive(Debug, Deserialize)]
pub struct Track {
    pub i: i64,
    pub name: String,
    pub vol: f64,
    #[serde(default)]
    pub sends: Vec<Send>,
    #[serde(default)]
    pub fx: Vec<Fx>,
}

#[derive(Debug, Deserialize)]
pub struct Send {
    pub dst: String,
}

#[derive(Debug, Deserialize)]
pub struct Fx {
    pub name: String,
    pub on: bool,
    #[serde(default)]
    pub params: BTreeMap<String, Param>,
}

#[derive(Debug, Deserialize)]
pub struct Param {
    pub norm: f64,
}

#[derive(Debug, Default, Deserialize)]
pub struct NoteTrack {
    /// `[start, duration, pitch, velocity]`
    #[serde(default)]
    pub notes: Vec<[f64; 4]>,
    #[serde(default)]
    pub starts: Vec<f64>,
}

#[derive(Debug, Deserialize)]
pub struct Arr {
    pub name: String,
    #[serde(default)]
    pub items: Vec<Vec<Json>>,
    #[serde(default)]
    pub env: Vec<Env>,
}

#[derive(Debug, Deserialize)]
pub struct Env {
    pub name: String,
    pub pts: Vec<[f64; 2]>,
}

// ---------------------------------------------------------------- the map

/// A section of the song as the vocabulary names it: `{ role = "chorus", n = 1 }`.
#[derive(Clone, Debug, Deserialize)]
pub struct SecRef {
    pub role: String,
    #[serde(default = "one")]
    pub n: u32,
}

fn one() -> u32 {
    1
}

/// Everything song-specific. Track names are prefixes (the start of the track's name).
#[derive(Debug, Deserialize)]
pub struct SnapMap {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// A region that starts on a bar line: aligns the beat grid to the bar.
    pub downbeat: SecRef,
    /// Style layer → the track that plays it.
    pub layers: BTreeMap<String, String>,
    /// Style layer → one more track on the same notes (`also`): a bass's sub.
    #[serde(default)]
    pub stack: BTreeMap<String, String>,
    pub tracks: TrackNames,
    /// Energy level (`low` | `mid` | `high`) → the section it is drawn from.
    pub levels: BTreeMap<String, SecRef>,
    /// Style section role → the song's section it is drawn from.
    pub sections: BTreeMap<String, SecRef>,
    #[serde(default)]
    pub textures: BTreeMap<String, Vec<String>>,
    /// Hat / open-hat positions per level (a hat track is audio, not read).
    #[serde(default)]
    pub hats: BTreeMap<String, Vec<f64>>,
    #[serde(default)]
    pub open: BTreeMap<String, Vec<f64>>,
    pub figure: FigureMap,
    pub melody: MelodyMap,
    pub theme: ThemeMap,
    /// Params of the compressor that stands in for a UAD LA-2A.
    #[serde(default = "la2a")]
    pub la2a: BTreeMap<String, f64>,
    #[serde(default = "lufs")]
    pub lufs: f64,
    #[serde(default = "two")]
    pub riser_bars: u32,
    /// Params forced on a master stage, by plugin key (a param whose range changed since).
    #[serde(default)]
    pub master_override: BTreeMap<String, BTreeMap<String, f64>>,
    /// `"Ab major"`: set when the key must not be estimated.
    #[serde(default)]
    pub key: Option<String>,
    /// Raw style tables merged in first (cadences, borrowed, the default progression…).
    #[serde(default, rename = "static")]
    pub static_style: Table,
}

#[derive(Debug, Deserialize)]
pub struct TrackNames {
    /// Audio-item kick: its onsets are the kick rhythm, its sends key the sidechains.
    pub kick: String,
    /// Track whose items are the chords (named `Ab`, `Eb/G`, `Fm`…).
    pub chords: String,
    /// MIDI bass: its onsets are the bass rhythm, its lowest note under a chord is the bass.
    pub bass: String,
    /// The upper voices (a picking, a pad): a held triad over a walking bass is a pedal.
    pub upper: String,
    pub riser: String,
    /// The track whose kick-keyed compressor sets the style's `pump`.
    pub pump: String,
}

#[derive(Debug, Deserialize)]
pub struct FigureMap {
    /// The texture kind the figure is for (`arp`).
    pub layer: String,
    pub track: String,
    pub section: SecRef,
}

#[derive(Debug, Deserialize)]
pub struct MelodyMap {
    pub track: String,
    pub section: SecRef,
}

#[derive(Debug, Deserialize)]
pub struct ThemeMap {
    pub section: SecRef,
    #[serde(default = "eight")]
    pub chords: usize,
}

fn eight() -> usize {
    8
}
fn two() -> u32 {
    2
}
fn lufs() -> f64 {
    -14.0
}
fn la2a() -> BTreeMap<String, f64> {
    [
        ("Threshold", -20.0),
        ("Ratio", 3.0),
        ("Attack", 10.0),
        ("Release", 500.0),
        ("Detector", 1.0),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

// ---------------------------------------------------------------- sdsp-chain's parameter tables

pub type Params = BTreeMap<String, f64>;

/// `sdsp-chain --params <key>` rows: lower-case name → (min, max).
pub fn parse_param_table(text: &str) -> BTreeMap<String, (f64, f64)> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        let rest = line.trim_start();
        let Some((id, rest)) = rest.split_once(char::is_whitespace) else {
            continue;
        };
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        // the name ends at the first run of 2+ spaces followed by min max default
        let mut from = 0;
        while let Some(p) = rest[from..].find("  ") {
            let at = from + p;
            let nums: Vec<f64> = rest[at..]
                .split_whitespace()
                .take(3)
                .filter_map(|t| t.parse().ok())
                .collect();
            if nums.len() == 3 {
                out.insert(rest[..at].trim().to_lowercase(), (nums[0], nums[1]));
                break;
            }
            from = at + 2;
        }
    }
    out
}

/// REAPER's normalised CLAP values → real units: `min + norm * (max - min)`.
/// The displayed text is not used: some params show a frequency where the plugin stores a step.
pub fn real_values(
    ranges: &BTreeMap<String, (f64, f64)>,
    params: &BTreeMap<String, Param>,
) -> Params {
    params
        .iter()
        .filter_map(|(name, p)| {
            let (lo, hi) = *ranges.get(&name.to_lowercase())?;
            Some((name.clone(), round(lo + p.norm * (hi - lo), 4)))
        })
        .collect()
}

/// Python's `round(x, n)` as far as ties go: to even.
pub(super) fn round(x: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (x * k).round_ties_even() / k
}

/// Where parameter tables come from: the `sdsp-chain` binary, or a function (tests).
pub struct Ranges {
    load: Box<dyn FnMut(&str) -> Result<String>>,
    cache: HashMap<String, BTreeMap<String, (f64, f64)>>,
}

impl Ranges {
    pub fn from_chain(bin: &str) -> Self {
        let bin = bin.to_string();
        Self::from_fn(move |key| {
            let out = std::process::Command::new(&bin)
                .args(["--params", key])
                .output()
                .with_context(|| format!("{bin} --params {key}"))?;
            if !out.status.success() {
                bail!("{bin} --params {key}: {}", out.status);
            }
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        })
    }
    pub fn from_fn(f: impl FnMut(&str) -> Result<String> + 'static) -> Self {
        Ranges {
            load: Box::new(f),
            cache: HashMap::new(),
        }
    }
    pub(super) fn get(&mut self, key: &str) -> Result<&BTreeMap<String, (f64, f64)>> {
        if !self.cache.contains_key(key) {
            let t = parse_param_table(&(self.load)(key)?);
            self.cache.insert(key.to_string(), t);
        }
        Ok(&self.cache[key])
    }
}

/// A word in the REAPER FX name → the sdsp-chain plugin key.
const PLUGINS: [(&str, &str); 17] = [
    ("Wave", "wave"),
    ("Kubyz", "kubyz"),
    ("Pad", "pad"),
    ("EQ", "eq"),
    ("Compressor", "compressor"),
    ("Saturator", "saturator"),
    ("Soothe", "soothe"),
    ("Delay", "delay"),
    ("Reverb", "reverb"),
    ("Mid/Side", "midside"),
    ("Limiter", "limiter"),
    ("Supermass", "supermass"),
    ("Vocoder", "vocoder"),
    ("Stretch", "stretch"),
    ("Morph", "morph"),
    ("Wind", "wind"),
    ("Space", "space"),
];
pub(super) const INSTRUMENTS: [&str; 3] = ["wave", "kubyz", "pad"];

/// `CLAP: SuperDuper EQ [b82506] (…)` → `eq`; anything that is not ours → `None`.
pub fn sdsp_key(fx_name: &str) -> Option<&'static str> {
    let rest = ["CLAPi: ", "CLAP: ", "VST3: ", "VST: ", "AU: "]
        .iter()
        .find_map(|p| fx_name.strip_prefix(p))?
        .strip_prefix("SuperDuper ")?;
    let word: String = rest
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '/')
        .collect();
    PLUGINS.iter().find(|(w, _)| *w == word).map(|(_, k)| *k)
}
