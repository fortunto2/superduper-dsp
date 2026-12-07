//! OpenSoundtrack 0.1: a brand's whole sound in one file. This version holds
//! the identity, the music themes and the arc; sounds, beds, the audio logo,
//! stingers and mix rules are in docs/open-soundtrack.md under "Next".
//! Schema: `schema/opensoundtrack.json`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::arc::Arc;
use crate::doc::{self, Extra};
use crate::model::MotifNote;
use crate::theory::Key;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyFamily {
    pub tonic: String,
    pub mode: String,
    /// The family lock (after Motif): themes and external tracks must sit in
    /// this key or its relative major/minor.
    #[serde(default)]
    pub lock: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sdsp: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gm: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clap: Option<serde_json::Value>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Identity {
    pub name: String,
    pub key_family: KeyFamily,
    /// The brand's rhythm cell in beats (e.g. [1, 0.5, 0.5, 2]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rhythm_cell: Vec<f64>,
    /// Palette by role (lead, bass, pad, drums, …) with a binding per renderer.
    #[serde(default)]
    pub palette: BTreeMap<String, Binding>,
    /// Integrated loudness per destination, LUFS (web, broadcast, social, …).
    #[serde(default)]
    pub loudness: BTreeMap<String, f64>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub name: String,
    pub key: String,
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm_label: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chords: Vec<String>,
    /// A library progression id (`soundtrack progressions`): wins over the style.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progression: Option<String>,
    /// A mood tag of the progression library: picks an entry of the key's mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mood: Option<String>,
    /// A drum groove id (`soundtrack grooves`): replaces the style's drums.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groove: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub motif: Vec<MotifNote>,
    /// ABC notation of the motif for people and LLMs; the degrees win.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abc: Option<String>,
    /// Genre style id (styles/<id>.toml) or sdsp-score style overrides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<serde_json::Value>,
    /// Emotion tags (after Motif): open strings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenSoundtrack {
    pub opensoundtrack: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "brand")]
    pub kind: String,
    pub identity: Identity,
    #[serde(default)]
    pub themes: Vec<Theme>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arc: Option<Arc>,
    #[serde(default, skip_serializing_if = "Extra::is_empty")]
    pub extensions: Extra,
    #[serde(flatten)]
    pub extra: Extra,
}

fn brand() -> String {
    "brand".into()
}

/// Is `key` in the family (same key, or its relative major/minor)?
pub fn in_family(fam: &KeyFamily, key: &Key) -> bool {
    let f = Key::new(&fam.tonic, &fam.mode);
    if f.pc() == key.pc() && f.mode == key.mode {
        return true;
    }
    let rel = if f.minor() {
        (f.pc() + 3).rem_euclid(12)
    } else {
        (f.pc() - 3).rem_euclid(12)
    };
    key.mode != f.mode && key.pc() == rel
}

impl OpenSoundtrack {
    /// Refuse what breaks the family lock.
    pub fn validate(&self) -> Result<(), String> {
        for t in &self.themes {
            crate::legacy::theme::key_pc(&t.key)?;
            if self.identity.key_family.lock
                && !in_family(&self.identity.key_family, &Key::new(&t.key, &t.mode))
            {
                return Err(format!(
                    "theme «{}» in {} {} is off the locked family {} {}",
                    t.name,
                    t.key,
                    t.mode,
                    self.identity.key_family.tonic,
                    self.identity.key_family.mode
                ));
            }
        }
        Ok(())
    }

    /// An external track in `key` may join only if it is in the family.
    pub fn admit(&self, key: &Key) -> Result<(), String> {
        if self.identity.key_family.lock && !in_family(&self.identity.key_family, key) {
            return Err(format!(
                "{} is off the locked family {} {}: refused",
                key.label(),
                self.identity.key_family.tonic,
                self.identity.key_family.mode
            ));
        }
        Ok(())
    }

    pub fn refresh(&mut self) {
        for t in self.themes.iter_mut() {
            t.bpm_label = t.bpm.map(|b| doc::bpm_label(b).to_string());
        }
        let themes: Vec<String> = self
            .themes
            .iter()
            .map(|t| format!("{} ({} {})", t.name, t.key, t.mode))
            .collect();
        self.summary = doc::clip_summary(format!(
            "The sound of {}: key family {} {}{}, {} theme{}: {}{}.",
            self.identity.name,
            self.identity.key_family.tonic,
            self.identity.key_family.mode,
            if self.identity.key_family.lock {
                " (locked)"
            } else {
                ""
            },
            self.themes.len(),
            if self.themes.len() == 1 { "" } else { "s" },
            themes.join(", "),
            self.arc
                .as_ref()
                .map(|a| format!("; arc {}", a.id))
                .unwrap_or_default()
        ));
    }

    /// A theme as the generator's input.
    pub fn gen_theme(&self, name: Option<&str>) -> Option<crate::generate::Theme> {
        let t = match name {
            Some(n) => self.themes.iter().find(|t| t.name == n)?,
            None => self.themes.first()?,
        };
        Some(crate::generate::Theme {
            name: t.name.clone(),
            key: Some(Key::new(&t.key, &t.mode)),
            bpm: t.bpm,
            chords: t.chords.clone(),
            progression: t.progression.clone(),
            mood: t.mood.clone(),
            groove: t.groove.clone(),
            motif: t.motif.clone(),
        })
    }
}
