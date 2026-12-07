//! The music's ubiquitous language: one table of section roles, layers and
//! energy levels, in English: ids, names, and the aliases a region may use. Code, styles, REAPER
//! regions, the Studio and the apps read the same words from here
//! (`soundtrack vocab` prints it as JSON for Swift, the web and Python).
//!
//! Roles stay open strings in documents (an unknown role round-trips); this
//! table says what a known one means.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Form {
    /// Parts of a song.
    Song,
    /// Beats of an ad's dramaturgy.
    Ad,
    /// Film-shaped sections (a card, a talk, a view).
    Film,
}

#[derive(Clone, Debug, Serialize)]
pub struct Role {
    pub id: &'static str,
    pub form: Form,
    /// 0..1, where the arc sits by default.
    pub energy: f64,
    /// Tempo factor of the section in a song form (the legacy arranger's).
    pub tempo: f64,
    /// A low, unsettled section: may borrow a chord from the parallel mode.
    pub tension: bool,
    /// Semitones the key moves by default (a bridge goes to the subdominant).
    pub key_move: i32,
    pub en: &'static str,
    /// Other names a region or a script may use, lower case.
    pub aliases: &'static [&'static str],
}

const fn r(
    id: &'static str,
    form: Form,
    energy: f64,
    en: &'static str,
    aliases: &'static [&'static str],
) -> Role {
    Role {
        id,
        form,
        energy,
        tempo: 1.0,
        tension: false,
        key_move: 0,
        en,
        aliases,
    }
}

pub static ROLES: &[Role] = &[
    Role {
        tempo: 0.94,
        ..r("intro", Form::Song, 0.4, "Intro", &[])
    },
    r("interlude", Form::Song, 0.5, "Interlude", &["instrumental"]),
    r("verse", Form::Song, 0.55, "Verse", &[]),
    r(
        "pre",
        Form::Song,
        0.7,
        "Pre-chorus",
        &["pre-chorus", "prechorus"],
    ),
    r("build", Form::Song, 0.7, "Build", &["buildup", "rise"]),
    Role {
        tempo: 1.05,
        ..r("chorus", Form::Song, 0.9, "Chorus", &["refrain"])
    },
    r("drop", Form::Song, 1.0, "Drop", &[]),
    r("break", Form::Song, 0.45, "Break", &["breakdown"]),
    Role {
        tempo: 0.92,
        tension: true,
        key_move: 5,
        ..r("bridge", Form::Song, 0.55, "Bridge", &[])
    },
    r(
        "final",
        Form::Song,
        1.0,
        "Final chorus",
        &["final-chorus", "last chorus"],
    ),
    Role {
        tempo: 0.9,
        ..r("outro", Form::Song, 0.4, "Outro", &["coda", "ending"])
    },
    r("hook", Form::Ad, 0.7, "Hook", &[]),
    Role {
        tension: true,
        ..r("problem", Form::Ad, 0.55, "Problem", &["pain"])
    },
    r("reveal", Form::Ad, 1.0, "Reveal", &["solution"]),
    r("proof", Form::Ad, 0.8, "Proof", &["proof points"]),
    r(
        "cta",
        Form::Ad,
        0.7,
        "Call to action",
        &["call to action", "call-to-action"],
    ),
    r("hit", Form::Ad, 1.0, "Hit", &["impact"]),
    r("hold", Form::Ad, 0.55, "Hold", &[]),
    r("card", Form::Film, 0.7, "Card", &["title"]),
    Role {
        energy: 0.4,
        ..r("talk", Form::Film, 0.4, "Talk", &["dialogue", "speech"])
    },
    r("view", Form::Film, 0.8, "View", &["b-roll"]),
];

/// Layers a pattern can belong to (open strings too: `fx`, a new texture…).
pub static LAYERS: &[(&str, &str)] = &[
    ("harmony", "Harmony"),
    ("bass", "Bass"),
    ("melody", "Melody"),
    ("drums", "Drums"),
    ("accomp", "Accompaniment"),
    ("arp", "Arpeggio"),
    ("counter", "Counter-line"),
    ("drone", "Drone"),
    ("acid", "Acid ostinato"),
    ("stab", "Stabs"),
    ("riser", "Riser"),
    ("impact", "Impact"),
];

/// Energy levels a style's palette and drums are written for: (id, from, to).
pub static LEVELS: &[(&str, f64, f64)] =
    &[("low", 0.0, 0.5), ("mid", 0.5, 0.85), ("high", 0.85, 1.01)];

/// Which role a style's tables fall back to when they say nothing about a
/// role: a pre-chorus plays like a build (and the reverse), a final chorus like
/// a chorus. One relation for every consumer (styles, the Studio, the apps).
pub static PLAYS_LIKE: &[(&str, &str)] = &[
    ("interlude", "intro"),
    ("pre", "build"),
    ("build", "pre"),
    ("final", "chorus"),
    ("drop", "chorus"),
    ("break", "bridge"),
    ("hook", "chorus"),
    ("reveal", "drop"),
    ("proof", "chorus"),
    ("cta", "outro"),
    ("hit", "drop"),
    ("hold", "bridge"),
    ("problem", "verse"),
    ("card", "intro"),
    ("talk", "verse"),
    ("view", "chorus"),
];

/// The role and the roles it falls back to, in order, stopping at a repeat:
/// `pre` → [pre, build]; `reveal` → [reveal, drop, chorus]; unknown → [it].
pub fn like_chain(id: &str) -> Vec<String> {
    let mut out = vec![id.to_string()];
    let mut cur = PLAYS_LIKE.iter().find(|(a, _)| *a == id).map(|(_, b)| *b);
    while let Some(next) = cur {
        if out.iter().any(|x| x == next) {
            break;
        }
        out.push(next.to_string());
        cur = PLAYS_LIKE.iter().find(|(a, _)| *a == next).map(|(_, b)| *b);
    }
    out
}

pub fn role(id: &str) -> Option<&'static Role> {
    ROLES.iter().find(|r| r.id == id)
}

/// A role's default energy; 0.6 for a role this table does not know.
pub fn energy(id: &str) -> f64 {
    role(id).map(|r| r.energy).unwrap_or(0.6)
}

pub fn level(energy: f64) -> &'static str {
    LEVELS
        .iter()
        .find(|(_, a, b)| energy >= *a && energy < *b)
        .map(|l| l.0)
        .unwrap_or("high")
}

/// A word (id, name or alias, any case) → the role it names.
pub fn role_of_word(word: &str) -> Option<&'static Role> {
    let w = word.trim().to_lowercase();
    ROLES
        .iter()
        .find(|r| r.id == w || r.en.to_lowercase() == w || r.aliases.contains(&w.as_str()))
}

/// A region or section name as people write it → (role, number):
/// «Chorus 1 · lead + backing» → (chorus, 1), «chorus-2» → (chorus, 2),
/// «Pre-chorus» → (pre, 1). Words after `·`, `—`, `(` or `:` are a description.
pub fn parse_region(name: &str) -> Option<(&'static Role, u32)> {
    let head = name.split(['·', '—', '(', ':', '|']).next()?.trim();
    // the longest prefix of words that is a role, then an optional number
    let words: Vec<&str> = head
        .split(|c: char| c.is_whitespace() || c == '_')
        .filter(|w| !w.is_empty())
        .collect();
    for take in (1..=words.len().min(3)).rev() {
        let phrase = words[..take].join(" ");
        let (word, num) = match phrase.rsplit_once('-') {
            Some((w, n)) if n.chars().all(|c| c.is_ascii_digit()) && !n.is_empty() => {
                (w.to_string(), n.parse().ok())
            }
            _ => (phrase.clone(), None),
        };
        if let Some(r) = role_of_word(&word) {
            let n = num
                .or_else(|| words.get(take).and_then(|w| w.parse().ok()))
                .unwrap_or(1);
            return Some((r, n));
        }
    }
    None
}

/// The whole vocabulary as one JSON document.
pub fn to_json() -> serde_json::Value {
    serde_json::json!({
        "roles": ROLES.iter().map(|r| {
            let mut v = serde_json::to_value(r).unwrap_or_default();
            v["like"] = serde_json::json!(PLAYS_LIKE.iter().find(|(a, _)| *a == r.id).map(|(_, b)| *b));
            v
        }).collect::<Vec<_>>(),
        "layers": LAYERS.iter().map(|(id, en)| serde_json::json!({"id": id, "en": en})).collect::<Vec<_>>(),
        "plays_like": PLAYS_LIKE.iter().map(|(a, b)| serde_json::json!({"role": a, "like": b})).collect::<Vec<_>>(),
        "levels": LEVELS.iter().map(|(id, a, b)| serde_json::json!({"id": id, "from": a, "to": b.min(1.0)})).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn region_names_read_as_roles() {
        let p = |s| parse_region(s).map(|(r, n)| (r.id, n));
        assert_eq!(p("Chorus 1 · lead + backing"), Some(("chorus", 1)));
        assert_eq!(p("Pre 2 · the line before the chorus"), Some(("pre", 2)));
        assert_eq!(p("Interlude · violin and flute"), Some(("interlude", 1)));
        assert_eq!(p("chorus-2"), Some(("chorus", 2)));
        assert_eq!(p("Pre-chorus"), Some(("pre", 1)));
        assert_eq!(p("Final chorus"), Some(("final", 1)));
        assert_eq!(p("Bridge · solo"), Some(("bridge", 1)));
        assert_eq!(p("Dialogue · how are you"), Some(("talk", 1)));
        assert_eq!(p("call to action"), Some(("cta", 1)));
        assert_eq!(p("Lyrical digression"), None);
    }

    #[test]
    fn a_role_falls_back_to_the_one_it_plays_like() {
        assert_eq!(like_chain("pre"), ["pre", "build"]);
        assert_eq!(like_chain("final"), ["final", "chorus"]);
        assert_eq!(like_chain("reveal"), ["reveal", "drop", "chorus"]);
        assert_eq!(like_chain("solo"), ["solo"]);
        for (a, b) in PLAYS_LIKE {
            assert!(role(a).is_some() && role(b).is_some(), "{a} → {b}");
        }
    }

    #[test]
    fn every_role_is_unique_and_levels_cover_zero_to_one() {
        let mut ids: Vec<&str> = ROLES.iter().map(|r| r.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), ROLES.len());
        for e in [0.0, 0.49, 0.5, 0.84, 0.85, 1.0] {
            assert!(LEVELS.iter().any(|(_, a, b)| e >= *a && e < *b));
        }
        assert_eq!(
            (level(0.3), level(0.6), level(0.95)),
            ("low", "mid", "high")
        );
    }
}
