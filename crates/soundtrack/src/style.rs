//! Genre styles are data (`styles/<genre>.toml`), not code: progressions by
//! section role and mode, cadences, borrowed chords, bass rhythms, melody
//! rhythm cells, drum patterns by energy. Thirteen ship (`STOCK`, `soundtrack styles`); each has a palette, so each renders.

use std::collections::BTreeMap;

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize)]
pub struct Style {
    pub name: String,
    #[serde(default)]
    pub description: String,
    /// What it is for, in the words a film brief would use (`soundtrack styles`).
    #[serde(default)]
    pub tags: Vec<String>,
    pub progressions: BTreeMap<String, BTreeMap<String, Vec<Vec<String>>>>,
    /// Where a role without an entry in `progressions` gets its chords before
    /// `default`: a statistical model by name (`"billboard"`, see `progressions`).
    #[serde(default)]
    pub progressions_from: Option<String>,
    #[serde(default)]
    pub cadences: BTreeMap<String, Vec<Vec<String>>>,
    #[serde(default)]
    pub borrowed: BTreeMap<String, Vec<String>>,
    pub bass: BassStyle,
    pub melody: MelodyStyle,
    pub drums: BTreeMap<String, DrumLevel>,
    /// Extra layers (see `textures`) by section role, else by energy level
    /// (`low` | `mid` | `high`): `reveal = ["counter", "arp"]`.
    #[serde(default)]
    pub textures: BTreeMap<String, Vec<String>>,
    /// How each layer sounds on SuperDuper DSP, by energy level; `any` is the fallback.
    #[serde(default)]
    pub palette: BTreeMap<String, BTreeMap<String, Voice>>,
    #[serde(default)]
    pub mix: MixStyle,
    /// Fixed per-bar figures for a texture instead of the generated one:
    /// `arp = [[beat, tone, octave], …]`, tone 0 = root, 1 = third, 2 = fifth, 3 = the bass (a slash chord's, else the root)
    /// of the chord in force, octave added in octaves.
    #[serde(default)]
    pub figures: BTreeMap<String, Vec<[f64; 3]>>,
    /// The performance over the notes (see `humanize`); absent = on the grid.
    #[serde(default)]
    pub humanize: Option<crate::humanize::Humanize>,
}

/// The drums of one energy level: the parts' hit beats written out
/// (`kick = [0.0, 1.0]`), or a groove from the library (`grooves`) realised per
/// bar. Explicit parts are laid down as written; a groove adds to them.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct DrumLevel {
    /// A groove id of the library (`soundtrack grooves`), or `gmd:<style>`.
    #[serde(default)]
    pub groove: Option<String>,
    /// Morph the groove towards another: `{ with = "breakbeat", t = 0.3 }`.
    #[serde(default)]
    pub mix: Option<GrooveMix>,
    /// 0..1, 0.5 = the groove's own numbers; absent = by energy level.
    #[serde(default)]
    pub density: Option<f64>,
    /// A groove id whose swing, microtiming and accents are laid over the hits.
    #[serde(default)]
    pub feel: Option<String>,
    #[serde(flatten)]
    pub parts: BTreeMap<String, Vec<f64>>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct GrooveMix {
    pub with: String,
    pub t: f64,
}

/// One layer's sound: an sdsp-chain instrument, its preset or params, level,
/// octave shift and effect stages.
#[derive(Clone, Debug, Default, Deserialize, serde::Serialize)]
pub struct Voice {
    pub instrument: String,
    #[serde(default)]
    pub preset: Option<u32>,
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
    /// Drum only: the sample pack the kit is filled from, by name
    /// (`kit = "kshmr"`, `"TR909"`). The plugin resolves the name; without it
    /// the kit plays its synth voices.
    #[serde(default)]
    pub kit: Option<String>,
    #[serde(default)]
    pub gain_db: f64,
    /// Semitones added to every note (12 = an octave up).
    #[serde(default)]
    pub shift: i32,
    #[serde(default)]
    pub fx: Vec<Stage>,
    /// Duck under the kick (a compressor keyed by the kick stem).
    #[serde(default)]
    pub pump: bool,
    /// A low-pass that follows the arc: cutoff (0..127) at energy 0 and at 1,
    /// gliding over the bars before each section (the "build").
    #[serde(default)]
    pub ride: Option<[f64; 2]>,
    /// More voices on the same notes (a bass = kubyz + an 808 sub).
    #[serde(default)]
    pub also: Vec<Voice>,
}

#[derive(Clone, Debug, Default, Deserialize, serde::Serialize)]
pub struct Stage {
    pub plugin: String,
    #[serde(default)]
    pub params: BTreeMap<String, f64>,
    /// `[[seconds-from-section-start…]]` is not here: automation is written by the renderer.
    #[serde(default)]
    pub automate: BTreeMap<String, Vec<[f64; 2]>>,
    /// A parameter that follows the arc: its value at energy 0 and at 1, glided
    /// into each louder section (`follow = { Distance = [0.0, 0.9] }`).
    #[serde(default)]
    pub follow: BTreeMap<String, [f64; 2]>,
}

/// The mix around the parts: a riser into the peak section, an impact on it,
/// the pump depth, the master loudness.
#[derive(Clone, Debug, Deserialize, serde::Serialize)]
pub struct MixStyle {
    #[serde(default)]
    pub riser: Option<Voice>,
    /// Bars the riser takes before the peak section.
    #[serde(default = "two")]
    pub riser_bars: u32,
    #[serde(default)]
    pub impact: Option<Voice>,
    /// Compressor settings for `pump` layers (Threshold, Ratio, Attack, Release).
    #[serde(default)]
    pub pump: BTreeMap<String, f64>,
    #[serde(default = "lufs")]
    pub lufs: f64,
    #[serde(default)]
    pub master: Vec<Stage>,
}

fn two() -> u32 {
    2
}
fn lufs() -> f64 {
    -14.0
}

impl Default for MixStyle {
    fn default() -> Self {
        MixStyle {
            riser: None,
            riser_bars: 2,
            impact: None,
            pump: BTreeMap::new(),
            lufs: -14.0,
            master: vec![],
        }
    }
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

pub const STOCK: [(&str, &str); 13] = [
    ("pop", include_str!("../styles/pop.toml")),
    ("cinematic", include_str!("../styles/cinematic.toml")),
    ("lofi", include_str!("../styles/lofi.toml")),
    ("piano-warm", include_str!("../styles/piano-warm.toml")),
    ("techno-drive", include_str!("../styles/techno-drive.toml")),
    ("house", include_str!("../styles/house.toml")),
    ("hiphop", include_str!("../styles/hiphop.toml")),
    ("ambient", include_str!("../styles/ambient.toml")),
    ("epic-trailer", include_str!("../styles/epic-trailer.toml")),
    ("corporate", include_str!("../styles/corporate.toml")),
    ("synthwave", include_str!("../styles/synthwave.toml")),
    ("afro", include_str!("../styles/afro.toml")),
    ("folk-kubyz", include_str!("../styles/folk-kubyz.toml")),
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
    let st: Style = toml::from_str(&text)?;
    if let Some(m) = &st.progressions_from {
        if crate::progressions::model(m).is_none() {
            anyhow::bail!(
                "style «{name_or_path}»: progressions_from «{m}» is not a model ({})",
                crate::progressions::MODELS.join(", ")
            );
        }
    }
    st.check_grooves(name_or_path)?;
    Ok(st)
}

pub fn level(energy: f64) -> &'static str {
    crate::vocab::level(energy)
}

pub fn drum_gm(part: &str) -> u8 {
    match part {
        "kick" => 36,
        "snare" => 38,
        "clap" => 39,
        "hat" => 42,
        "open" => 46,
        // GM toms: low floor, low (the plain `tom`), high
        "tom_low" => 41,
        "tom" => 45,
        "tom_high" => 50,
        "crash" => 49,
        "rim" => 37,
        "ride" => 51,
        "perc" => 56,
        _ => 42,
    }
}

impl Style {
    /// Every groove a drum level names is in the library and fits its partner.
    fn check_grooves(&self, name: &str) -> anyhow::Result<()> {
        use crate::grooves;
        for (lv, d) in &self.drums {
            let at = format!("style «{name}» drums.{lv}");
            if let Some(g) = &d.groove {
                let g = grooves::require(g).map_err(|e| anyhow::anyhow!("{at}: {e}"))?;
                if let Some(m) = &d.mix {
                    let w = grooves::require(&m.with).map_err(|e| anyhow::anyhow!("{at}: {e}"))?;
                    grooves::mix(g, w, m.t).map_err(|e| anyhow::anyhow!("{at}: {e}"))?;
                }
            } else if d.mix.is_some() {
                anyhow::bail!("{at}: mix needs a groove");
            }
            if let Some(f) = &d.feel {
                grooves::require(f).map_err(|e| anyhow::anyhow!("{at}: feel {e}"))?;
            }
        }
        Ok(())
    }

    /// Does the style's own table say something about this role (itself or a
    /// role it plays like), not counting `default`?
    pub fn has_entry(&self, mode: &str, role: &str) -> bool {
        let m = self
            .progressions
            .get(mode)
            .or_else(|| self.progressions.get("major"));
        m.is_some_and(|m| {
            crate::vocab::like_chain(role)
                .iter()
                .any(|r| m.contains_key(r))
        })
    }
    pub fn progressions_for(&self, mode: &str, role: &str) -> Vec<Vec<String>> {
        let m = self
            .progressions
            .get(mode)
            .or_else(|| self.progressions.get("major"));
        m.and_then(|m| {
            crate::vocab::like_chain(role)
                .iter()
                .find_map(|r| m.get(r))
                .or_else(|| m.get("default"))
        })
        .cloned()
        .unwrap_or_else(|| vec![vec!["I".into()]])
    }
    /// The textures of a section: its role's list, else its energy level's.
    pub fn textures_for(&self, role: &str, energy: f64) -> Vec<String> {
        crate::vocab::like_chain(role)
            .iter()
            .find_map(|r| self.textures.get(r))
            .or_else(|| self.textures.get(level(energy)))
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|k| crate::textures::KINDS.contains(&k.as_str()))
            .collect()
    }

    /// The voice of a layer at an energy: its level's, else `any`.
    pub fn voice(&self, layer: &str, energy: f64) -> Option<&Voice> {
        let by = self.palette.get(layer)?;
        by.get(level(energy)).or_else(|| by.get("any"))
    }

    pub fn bass_rhythm(&self, energy: f64) -> &[f64] {
        match level(energy) {
            "low" => &self.bass.low,
            "mid" => &self.bass.mid,
            _ => &self.bass.high,
        }
    }
}
