//! The progression library and model in the generator: what wins, and that a
//! style which does not opt in is untouched.
mod common;
use common::*;
use serde_json::json;
use soundtrack::generate::{self, Theme};
use soundtrack::style::{self, Style};
use soundtrack::theory::{parse_roman, Key};

fn chords(
    role: &str,
    bars: u32,
    key: &Key,
    st: &Style,
    th: &Theme,
    last: bool,
    seed: u64,
) -> Vec<String> {
    generate::harmony("h1", role, bars, 0.6, key, st, th, last, seed)
        .chords
        .into_iter()
        .map(|c| c.degree)
        .collect()
}

/// Pop, with the bridge entry taken out of the table.
fn pop_without_bridge(from: Option<&str>) -> Style {
    let mut st = style::load("pop").unwrap();
    for t in st.progressions.values_mut() {
        t.remove("bridge");
    }
    st.progressions_from = from.map(String::from);
    st
}

#[test]
fn a_style_that_does_not_opt_in_is_unchanged() {
    let key = Key::new("G", "major");
    let th = theme_g();
    let plain = style::load("pop").unwrap();
    let mut opted = plain.clone();
    opted.progressions_from = Some("billboard".into());
    for role in ["intro", "verse", "chorus", "bridge", "final", "outro"] {
        for seed in 0..12 {
            // the style's own table has an entry for these roles: the model is not asked
            assert_eq!(
                chords(role, 8, &key, &plain, &th, seed % 2 == 0, seed),
                chords(role, 8, &key, &opted, &th, seed % 2 == 0, seed),
                "{role} {seed}"
            );
        }
    }
    // without an entry and without opting in, the style's default answers
    let st = pop_without_bridge(None);
    let defaults = st.progressions_for("major", "bridge");
    for seed in 0..12 {
        let c = chords("bridge", 8, &key, &st, &th, false, seed);
        assert!(defaults.iter().any(|d| d[..] == c[..]), "{c:?}");
    }
}

#[test]
fn a_style_that_opts_in_asks_the_model_for_a_role_it_is_silent_about() {
    let key = Key::new("G", "major");
    let th = theme_g();
    let st = pop_without_bridge(Some("billboard"));
    let defaults = st.progressions_for("major", "bridge");
    let mut off_default = 0;
    for seed in 0..20 {
        let c = chords("bridge", 8, &key, &st, &th, false, seed);
        assert_eq!(c.len(), 8);
        for x in &c {
            parse_roman(x).unwrap();
        }
        assert_eq!(
            c,
            chords("bridge", 8, &key, &st, &th, false, seed),
            "deterministic"
        );
        if !defaults.iter().any(|d| d[..] == c[..4.min(c.len())]) {
            off_default += 1;
        }
    }
    assert!(
        off_default >= 15,
        "{off_default} of 20 differ from the style default"
    );
}

#[test]
fn the_theme_progression_wins_over_the_style_and_the_model() {
    let key = Key::new("D", "minor");
    let st = pop_without_bridge(Some("billboard"));
    let mut th = theme_dm();
    th.chords.clear();
    th.progression = Some("andalusian".into());
    for role in ["verse", "bridge", "chorus"] {
        for seed in 0..6 {
            // `last` too: no style cadence is laid over a chosen progression
            assert_eq!(
                chords(role, 8, &key, &st, &th, seed % 2 == 0, seed),
                ["i", "VII", "VI", "V"],
                "{role} {seed}"
            );
        }
    }
    // but the theme's own chords still beat it
    th.chords = vec!["Dm".into(), "Bb".into()];
    assert_eq!(chords("verse", 8, &key, &st, &th, false, 1), ["i", "VI"]);
}

#[test]
fn a_mood_picks_from_the_library_in_the_keys_mode() {
    let st = style::load("pop").unwrap();
    let mut th = theme_dm();
    th.chords.clear();
    th.mood = Some("epic".into());
    let key = Key::new("D", "minor");
    let epic: Vec<Vec<String>> = soundtrack::progressions::by_mood("epic")
        .iter()
        .filter(|p| p.fits_mode("minor"))
        .map(|p| p.numerals.clone())
        .collect();
    for seed in 0..10 {
        let c = chords("chorus", 8, &key, &st, &th, false, seed);
        assert!(
            epic.iter().any(|e| e[..] == c[..e.len().min(c.len())]),
            "{c:?}"
        );
    }
    // a mood with nothing in this mode falls through to the style
    th.mood = Some("epic".into());
    let major = Key::new("G", "major");
    let c = chords("verse", 8, &major, &st, &th, false, 1);
    assert!(st
        .progressions_for("major", "verse")
        .iter()
        .any(|d| d[..] == c[..]));
}

#[test]
fn a_theme_file_names_its_progression_or_mood_and_a_typo_is_refused() {
    let ok = Theme::from_value(
        &json!({"key": "A", "mode": "minor", "progression": "axis", "mood": "epic"}),
    )
    .unwrap();
    assert_eq!(
        (ok.progression.as_deref(), ok.mood.as_deref()),
        (Some("axis"), Some("epic"))
    );
    let e = Theme::from_value(&json!({"progression": "axiss"}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("axiss") && e.contains("andalusian"), "{e}");
    let e = Theme::from_value(&json!({"mood": "sparkly"}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("sparkly") && e.contains("epic"), "{e}");
}

#[test]
fn a_style_naming_an_unknown_model_is_refused() {
    let dir = tmp("model");
    let pop = include_str!("../styles/pop.toml");
    let bad = format!("progressions_from = \"nope\"\n{pop}");
    let p = dir.join("bad.toml");
    std::fs::write(&p, bad).unwrap();
    let e = style::load(p.to_str().unwrap()).unwrap_err().to_string();
    assert!(e.contains("nope") && e.contains("billboard"), "{e}");
    let good = format!("progressions_from = \"billboard\"\n{pop}");
    std::fs::write(&p, good).unwrap();
    assert_eq!(
        style::load(p.to_str().unwrap())
            .unwrap()
            .progressions_from
            .as_deref(),
        Some("billboard")
    );
}

#[test]
fn regen_harmony_keeps_the_themes_progression_choice() {
    use soundtrack::commands::{apply, Command};
    let axis = soundtrack::progressions::by_id("axis")
        .unwrap()
        .numerals
        .clone();
    let mut th = theme_dm();
    th.chords.clear();
    th.progression = Some("axis".into());
    let mut arr = song(&th);
    assert_eq!(arr.choices.progression.as_deref(), Some("axis"));
    for seed in [5, 6] {
        apply(
            &mut arr,
            &Command::RegenLayer {
                layer: "harmony".into(),
                seed: Some(seed),
            },
        )
        .unwrap();
        let used: Vec<String> = arr
            .patterns
            .values()
            .filter(|p| p.layer == "harmony")
            .flat_map(|p| p.chords.iter().map(|c| c.degree.clone()))
            .collect();
        assert!(!used.is_empty());
        assert!(
            used.iter().all(|d| axis.contains(d)),
            "after regen {seed}: {used:?} is not the axis {axis:?}"
        );
    }
    // and it survives the file: the choice is stored in the arrangement
    let back: soundtrack::model::Arrangement =
        serde_json::from_str(&serde_json::to_string(&arr).unwrap()).unwrap();
    assert_eq!(back.choices, arr.choices);
}
