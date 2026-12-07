//! Chord progressions as domain data, and a small statistical generator.
//!
//! Two sources, both compiled in (`include_str!`, no IO at run time, so this
//! runs unchanged on iOS and in wasm):
//!
//! * the **library** (`library/progressions/common.toml`): ~25 named
//!   progressions with mode, mood tags and the roles they suit;
//! * the **model** (`library/progressions/billboard.ngram.json`): chord-per-bar
//!   transition counts per (mode, role) derived from the McGill Billboard
//!   annotations (CC0; Burgoyne, Wild & Fujinaga, ISMIR 2011) by
//!   `tools/progressions/build.py`. Only aggregate counts are shipped.
//!
//! A [`Model`] is an order-2 Markov chain over roman numerals with backoff:
//! (role, previous two chords) → the roles the role plays like (see
//! `vocab::like_chain`) → role-agnostic; then the same with one chord of
//! history. Sampling is deterministic by seed.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::generate::Rng;

const COMMON: &str = include_str!("../library/progressions/common.toml");
const BILLBOARD: &str = include_str!("../library/progressions/billboard.ngram.json");

/// The model's name for the role-agnostic table.
const ANY: &str = "_any";
/// A trigram context needs this many observations to be trusted; below it we back off.
const MIN_O2: u32 = 4;
const MIN_O1: u32 = 3;
/// The data is a chord per bar and half of all bars hold the previous chord;
/// a sample that only repeats is not a progression, so a repeat is discounted
/// (x0.5), a third bar of the same chord more (x0.1 in all).
const REPEAT_WEIGHT: f64 = 0.5;
const THIRD_REPEAT_WEIGHT: f64 = 0.2;

// ---------------------------------------------------------------- library

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Progression {
    pub id: String,
    pub name: String,
    /// One roman numeral per bar, in the section's key.
    pub numerals: Vec<String>,
    /// "major" | "minor" | "any".
    pub mode: String,
    #[serde(default)]
    pub moods: Vec<String>,
    /// Section roles it suits (vocab ids).
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub note: String,
}

#[derive(Deserialize)]
struct Library {
    progression: Vec<Progression>,
}

/// Every progression of the library, in file order.
pub fn library() -> &'static [Progression] {
    static LIB: OnceLock<Vec<Progression>> = OnceLock::new();
    LIB.get_or_init(|| {
        toml::from_str::<Library>(COMMON)
            .expect("library/progressions/common.toml is part of the build and is tested")
            .progression
    })
}

pub fn by_id(id: &str) -> Option<&'static Progression> {
    library().iter().find(|p| p.id == id)
}

/// Entries carrying a mood tag (case-insensitive).
pub fn by_mood(mood: &str) -> Vec<&'static Progression> {
    let m = mood.trim().to_lowercase();
    library()
        .iter()
        .filter(|p| p.moods.iter().any(|x| x.to_lowercase() == m))
        .collect()
}

/// Entries that suit a role (directly or through the role it plays like).
pub fn by_role(role: &str) -> Vec<&'static Progression> {
    let chain = crate::vocab::like_chain(role);
    library()
        .iter()
        .filter(|p| p.roles.iter().any(|r| chain.contains(r)))
        .collect()
}

/// Every mood tag of the library, sorted.
pub fn moods() -> Vec<String> {
    let mut v: Vec<String> = library()
        .iter()
        .flat_map(|p| p.moods.iter().cloned())
        .collect();
    v.sort();
    v.dedup();
    v
}

impl Progression {
    pub fn fits_mode(&self, mode: &str) -> bool {
        self.mode == "any" || self.mode == mode
    }
}

/// One entry of a mood for a key's mode and a role: those that suit the role
/// when there are any, else any of the mood in this mode. `None` when the mood
/// has nothing in this mode.
pub fn pick_by_mood(
    mood: &str,
    mode: &str,
    role: &str,
    rng: &mut Rng,
) -> Option<&'static Progression> {
    let all: Vec<&Progression> = by_mood(mood)
        .into_iter()
        .filter(|p| p.fits_mode(mode))
        .collect();
    let chain = crate::vocab::like_chain(role);
    let suited: Vec<&Progression> = all
        .iter()
        .copied()
        .filter(|p| p.roles.iter().any(|r| chain.contains(r)))
        .collect();
    let pool = if suited.is_empty() { all } else { suited };
    if pool.is_empty() {
        None
    } else {
        Some(pool[rng.below(pool.len())])
    }
}

// ------------------------------------------------------------------ model

type Counts = BTreeMap<String, u32>;

#[derive(Debug, Default, Deserialize)]
struct Table {
    /// First chord of a section.
    #[serde(default)]
    start: Counts,
    /// previous chord → next chord.
    #[serde(default)]
    o1: BTreeMap<String, Counts>,
    /// "previous2>previous" → next chord.
    #[serde(default)]
    o2: BTreeMap<String, Counts>,
}

/// An order-2 chord model: counts per (mode, role) plus a role-agnostic table.
#[derive(Debug, Deserialize)]
pub struct Model {
    #[serde(default)]
    pub songs: u32,
    modes: BTreeMap<String, BTreeMap<String, Table>>,
}

/// Model names a style may ask for (`progressions_from`).
pub const MODELS: [&str; 1] = ["billboard"];

/// A shipped model by name.
pub fn model(name: &str) -> Option<&'static Model> {
    static BB: OnceLock<Model> = OnceLock::new();
    match name {
        "billboard" => Some(BB.get_or_init(|| {
            serde_json::from_str(BILLBOARD).expect(
                "library/progressions/billboard.ngram.json is part of the build and is tested",
            )
        })),
        _ => None,
    }
}

fn total(c: &Counts) -> u32 {
    c.values().sum()
}

/// The chords a section may end on so that a cadence lands: tonic or dominant
/// side, in the mode's own numerals.
fn cadence_chords(mode: &str) -> &'static [&'static str] {
    if mode == "minor" {
        &["i", "V", "v", "VII"]
    } else {
        &["I", "V", "IV"]
    }
}

impl Model {
    fn table(&self, mode: &str, role: &str) -> Option<&Table> {
        self.modes.get(mode)?.get(role)
    }

    /// The roles to look in, nearest first, ending with the role-agnostic table.
    fn chain(role: &str) -> Vec<String> {
        let mut c = crate::vocab::like_chain(role);
        c.push(ANY.to_string());
        c
    }

    /// The counts to draw the next chord from, by backoff.
    fn next_counts(&self, mode: &str, chain: &[String], hist: &[String]) -> Option<&Counts> {
        let n = hist.len();
        if n == 0 {
            return chain
                .iter()
                .filter_map(|r| self.table(mode, r))
                .map(|t| &t.start)
                .find(|c| total(c) >= MIN_O1);
        }
        if n >= 2 {
            let key = format!("{}>{}", hist[n - 2], hist[n - 1]);
            let hit = chain
                .iter()
                .filter_map(|r| self.table(mode, r)?.o2.get(&key))
                .find(|c| total(c) >= MIN_O2);
            if hit.is_some() {
                return hit;
            }
        }
        chain
            .iter()
            .filter_map(|r| self.table(mode, r)?.o1.get(&hist[n - 1]))
            .find(|c| total(c) >= MIN_O1)
    }

    /// `bars` chords for a section role in a mode: one numeral per bar.
    /// Deterministic by `seed`.
    pub fn sample(&self, role: &str, mode: &str, bars: usize, seed: u64) -> Vec<String> {
        self.sample_with(role, mode, bars, seed, false)
    }

    /// Like [`Model::sample`]; with `cadence` the last chord is one a cadence
    /// can land on (tonic or dominant side), chosen from what the model offers
    /// at that point, else the tonic.
    pub fn sample_with(
        &self,
        role: &str,
        mode: &str,
        bars: usize,
        seed: u64,
        cadence: bool,
    ) -> Vec<String> {
        let mode = if mode == "minor" { "minor" } else { "major" };
        let tonic = if mode == "minor" { "i" } else { "I" };
        let chain = Self::chain(role);
        let mut rng = Rng::new(seed, &format!("progression:{role}:{mode}"));
        let mut out: Vec<String> = Vec::with_capacity(bars);
        for i in 0..bars {
            let last = cadence && i + 1 == bars;
            let counts = self.next_counts(mode, &chain, &out);
            let mut cand: Vec<(&str, f64)> = counts
                .into_iter()
                .flatten()
                .map(|(c, n)| (c.as_str(), *n as f64))
                .collect();
            let n = out.len();
            for (c, w) in cand.iter_mut() {
                if n >= 1 && out[n - 1] == *c {
                    *w *= REPEAT_WEIGHT;
                    if n >= 2 && out[n - 2] == *c {
                        *w *= THIRD_REPEAT_WEIGHT;
                    }
                }
            }
            if last {
                cand.retain(|(c, _)| cadence_chords(mode).contains(c));
            }
            let sum: f64 = cand.iter().map(|(_, w)| w).sum();
            let pick = if cand.is_empty() || sum <= 0.0 {
                tonic.to_string()
            } else {
                // a draw in millionths of the total weight: stable on every platform
                let mut r = (rng.next() % 1_000_000) as f64 / 1_000_000.0 * sum;
                let mut chosen = cand[cand.len() - 1].0;
                for (c, w) in &cand {
                    if r < *w {
                        chosen = c;
                        break;
                    }
                    r -= w;
                }
                chosen.to_string()
            };
            out.push(pick);
        }
        out
    }

    /// How often each chord opens a section of this role (relative, sums to 1).
    pub fn start_distribution(&self, role: &str, mode: &str) -> BTreeMap<String, f64> {
        let chain = Self::chain(role);
        let Some(c) = self.next_counts(mode, &chain, &[]) else {
            return BTreeMap::new();
        };
        let t = total(c) as f64;
        c.iter().map(|(k, v)| (k.clone(), *v as f64 / t)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theory::parse_roman;

    #[test]
    fn the_library_loads_and_every_numeral_parses() {
        let lib = library();
        assert!(lib.len() >= 25, "{} entries", lib.len());
        let mut ids: Vec<&str> = lib.iter().map(|p| p.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), lib.len(), "ids are unique");
        for p in lib {
            assert!(
                ["major", "minor", "any"].contains(&p.mode.as_str()),
                "{}",
                p.id
            );
            assert!(
                (2..=8).contains(&p.numerals.len()),
                "{}: {} bars",
                p.id,
                p.numerals.len()
            );
            assert!(!p.moods.is_empty() && !p.roles.is_empty(), "{}", p.id);
            for n in &p.numerals {
                parse_roman(n).unwrap_or_else(|e| panic!("{}: {n}: {e}", p.id));
            }
            for r in &p.roles {
                assert!(crate::vocab::role(r).is_some(), "{}: role {r}", p.id);
            }
        }
        assert_eq!(by_id("axis").unwrap().numerals, ["I", "V", "vi", "IV"]);
        assert_eq!(
            by_id("andalusian").unwrap().numerals,
            ["i", "VII", "VI", "V"]
        );
        assert!(by_mood("Epic").iter().any(|p| p.id == "minor-loop"));
        assert!(by_role("final").iter().any(|p| p.id == "axis"));
    }

    #[test]
    fn the_model_loads_and_every_chord_in_it_parses() {
        let m = model("billboard").unwrap();
        assert!(m.songs >= 800);
        let mut n = 0;
        for tables in m.modes.values() {
            for t in tables.values() {
                for (k, c) in t.o2.iter() {
                    for x in k.split('>').chain(c.keys().map(String::as_str)) {
                        parse_roman(x).unwrap_or_else(|e| panic!("{x}: {e}"));
                        n += 1;
                    }
                }
                for k in t.start.keys().chain(t.o1.keys()) {
                    parse_roman(k).unwrap_or_else(|e| panic!("{k}: {e}"));
                    n += 1;
                }
            }
        }
        assert!(n > 1000, "{n}");
        assert!(model("nope").is_none());
    }

    #[test]
    fn sampling_is_deterministic_and_every_chord_parses() {
        let m = model("billboard").unwrap();
        for role in [
            "verse",
            "chorus",
            "bridge",
            "pre",
            "final",
            "reveal",
            "unknown-role",
        ] {
            for mode in ["major", "minor"] {
                let a = m.sample(role, mode, 8, 3);
                assert_eq!(a, m.sample(role, mode, 8, 3));
                assert_eq!(a.len(), 8);
                for c in &a {
                    parse_roman(c).unwrap_or_else(|e| panic!("{role}/{mode}: {c}: {e}"));
                }
            }
        }
        let seeds: std::collections::BTreeSet<Vec<String>> =
            (0..40).map(|s| m.sample("chorus", "major", 4, s)).collect();
        assert!(seeds.len() >= 15, "only {} distinct of 40", seeds.len());
        assert!(m.sample("verse", "major", 0, 1).is_empty());
    }

    #[test]
    fn a_cadence_ends_on_the_tonic_or_dominant_side() {
        let m = model("billboard").unwrap();
        for s in 0..60 {
            let maj = m.sample_with("chorus", "major", 4, s, true);
            assert!(["I", "V", "IV"].contains(&maj[3].as_str()), "{maj:?}");
            let min = m.sample_with("verse", "minor", 4, s, true);
            assert!(["i", "V", "v", "VII"].contains(&min[3].as_str()), "{min:?}");
        }
    }

    #[test]
    fn the_role_shows_in_what_a_section_opens_with() {
        let m = model("billboard").unwrap();
        let verse = m.start_distribution("verse", "major");
        let bridge = m.start_distribution("bridge", "major");
        let get = |d: &BTreeMap<String, f64>, k: &str| d.get(k).copied().unwrap_or(0.0);
        // verses open on the tonic far more often than bridges, which open on IV
        assert!(
            get(&verse, "I") > get(&bridge, "I") + 0.2,
            "{verse:?} / {bridge:?}"
        );
        assert!(
            get(&bridge, "IV") > get(&verse, "IV") + 0.1,
            "{verse:?} / {bridge:?}"
        );
        // and it shows in samples: the share of bridges opening on IV
        let share = |role: &str| {
            (0..400)
                .filter(|s| m.sample(role, "major", 4, *s)[0] == "IV")
                .count()
        };
        assert!(
            share("bridge") > share("verse") + 40,
            "{} vs {}",
            share("bridge"),
            share("verse")
        );
        // a role the model does not know falls back through like_chain: final -> chorus
        assert_eq!(
            m.start_distribution("final", "major"),
            m.start_distribution("chorus", "major")
        );
    }

    #[test]
    fn a_mood_picks_an_entry_of_the_mode_and_prefers_the_role() {
        let mut rng = Rng::new(1, "t");
        let p = pick_by_mood("epic", "minor", "chorus", &mut rng).unwrap();
        assert!(p.fits_mode("minor") && p.moods.iter().any(|m| m == "epic"));
        assert!(pick_by_mood("epic", "major", "chorus", &mut rng).is_none());
        assert!(pick_by_mood("no-such-mood", "major", "verse", &mut rng).is_none());
        assert!(moods().contains(&"epic".to_string()));
    }
}
