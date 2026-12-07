//! Every stock style can be played: a palette voice for every layer and energy level
//! its notes land on, so `render` never fails with "no input WAV". Score-level only
//! (no audio), cheap enough for CI.
mod common;
use common::*;
use soundtrack::arc::Arc;
use soundtrack::generate;
use soundtrack::style::{self, level, STOCK};
use std::collections::BTreeSet;

#[test]
fn it_gives_every_stock_style_a_voice_for_every_note_it_writes() {
    for (id, _) in STOCK {
        let st = style::load(id).unwrap();
        assert_eq!(st.name, id, "file name and `name` agree");
        assert!(st.description.len() > 20, "{id}: says what it is");
        assert!(!st.tags.is_empty(), "{id}: has tags");
        assert!(st.mix.lufs <= -13.0 && st.mix.lufs >= -15.0, "{id}: lufs");
        for template in ["ad-30", "reel-60"] {
            for theme in [theme_dm(), theme_g()] {
                let arc = Arc::load(template).unwrap();
                let (arc, bpm) = arc.fit_length(30.0).unwrap_or_else(|_| {
                    let a = Arc::load(template).unwrap();
                    a.fit_length(60.0).unwrap()
                });
                let arr = generate::build(&arc, &theme, &st, bpm, seeds());
                let energy: std::collections::BTreeMap<String, f64> = arr
                    .sections
                    .iter()
                    .map(|s| (s.id.clone(), s.energy))
                    .collect();
                let mut played = BTreeSet::new();
                for n in arr.realise() {
                    let e = energy.get(&n.section).copied().unwrap_or(0.5);
                    let lv = level(e);
                    // render picks the voice at the level's representative energy
                    let rep = match lv {
                        "low" => 0.3,
                        "mid" => 0.6,
                        _ => 0.95,
                    };
                    // a style with no drum parts at all (piano-warm, ambient) plays no drums
                    let drumless = n.layer == "drums"
                        && st
                            .drums
                            .values()
                            .all(|d| d.groove.is_none() && d.parts.values().all(|p| p.is_empty()));
                    assert!(
                        drumless || st.voice(&n.layer, rep).is_some(),
                        "{id}/{template}: layer «{}» has notes at {lv} but no palette voice",
                        n.layer
                    );
                    if !drumless {
                        played.insert((n.layer.clone(), lv));
                    }
                }
                assert!(
                    played.len() >= 2,
                    "{id}/{template}: renders a non-empty track list, got {played:?}"
                );
                assert!(
                    played.iter().any(|(l, _)| l == "harmony" || l == "melody"),
                    "{id}: something pitched plays"
                );
            }
        }
    }
}

#[test]
fn it_keeps_electronic_drums_off_the_humanizer() {
    for (id, _) in STOCK {
        let st = style::load(id).unwrap();
        if let Some(h) = &st.humanize {
            assert!(
                h.skip.iter().any(|l| l == "drums"),
                "{id}: humanize skips drums"
            );
        }
    }
}
