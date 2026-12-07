//! Arrange-core parity with sdsp-score: the Rust port, run on the inputs of
//! the checked-in fixtures, produces the Python's notes, phrases, drum hits and
//! sub notes exactly. `tools/sdsp-score/tests/test_parity.py` holds the Python
//! to the same files.

use serde_json::Value;
use soundtrack::form::{self, Form};
use soundtrack::legacy::{arrange, drums, theme::Theme};

fn fixtures() -> Vec<(String, Value)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/parity");
    let mut v: Vec<_> = std::fs::read_dir(&dir)
        .expect("fixtures")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    v.sort();
    assert!(v.len() >= 7, "parity fixtures missing in {}", dir.display());
    v.into_iter()
        .map(|p| {
            (
                p.file_stem().unwrap().to_string_lossy().into(),
                serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap(),
            )
        })
        .collect()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

#[test]
fn every_fixture_arranges_note_for_note() {
    for (name, fx) in fixtures() {
        let input = &fx["input"];
        let theme = Theme::from_value(&input["theme"]).unwrap();
        let theme2 =
            (!input["theme2"].is_null()).then(|| Theme::from_value(&input["theme2"]).unwrap());
        let form: Form = serde_json::from_value(input["form"].clone()).unwrap();
        let score = arrange::build_score(&form, &theme, theme2.as_ref(), None).unwrap();
        let out = &fx["output"];

        let phrases = out["phrases"].as_array().unwrap();
        assert_eq!(phrases.len(), score.phrases.len(), "{name}: phrase count");
        for (p, w) in score.phrases.iter().zip(phrases) {
            assert_eq!(
                (p.start, p.end, p.texture.as_str(), p.var),
                (
                    f(&w[0]),
                    f(&w[1]),
                    w[2].as_str().unwrap(),
                    w[3].as_i64().unwrap()
                ),
                "{name}: phrase"
            );
            assert!(
                (60.0 / p.beat - f(&w[4])).abs() < 1e-9,
                "{name}: phrase tempo"
            );
        }

        let want = out["notes"].as_array().unwrap();
        let names: Vec<&str> = score.notes.iter().map(|(t, _)| t.as_str()).collect();
        let want_names: Vec<&str> = want.iter().map(|t| t[0].as_str().unwrap()).collect();
        assert_eq!(names, want_names, "{name}: parts in order");
        for ((track, ns), w) in score.notes.iter().zip(want) {
            let wn = w[1].as_array().unwrap();
            assert_eq!(ns.len(), wn.len(), "{name}/{track}: note count");
            for (n, x) in ns.iter().zip(wn) {
                let got = (n.at, n.dur, n.pitch, n.vel);
                let exp = (
                    f(&x[0]),
                    f(&x[1]),
                    x[2].as_i64().unwrap(),
                    x[3].as_i64().unwrap(),
                );
                assert_eq!(got, exp, "{name}/{track}");
            }
        }

        let (hits, subs) = drums::drum_score(&score, None, &form.holes);
        let wh = out["hits"].as_array().unwrap();
        assert_eq!(hits.len(), wh.len(), "{name}: hit count");
        for (h, x) in hits.iter().zip(wh) {
            assert_eq!(
                (h.t, h.part.as_str(), h.vel),
                (f(&x[0]), x[1].as_str().unwrap(), x[2].as_i64().unwrap()),
                "{name}: hit"
            );
        }
        let ws = out["subs"].as_array().unwrap();
        assert_eq!(subs.len(), ws.len(), "{name}: sub count");
        for (s, x) in subs.iter().zip(ws) {
            assert_eq!(
                (s.0, s.1, s.2, s.3),
                (
                    f(&x[0]),
                    f(&x[1]),
                    x[2].as_i64().unwrap(),
                    x[3].as_i64().unwrap()
                ),
                "{name}: sub"
            );
        }
    }
}

#[test]
fn song_forms_are_built_like_the_python() {
    for (name, fx) in fixtures() {
        if !name.starts_with("song-") {
            continue;
        }
        let input = &fx["input"];
        let theme = Theme::from_value(&input["theme"]).unwrap();
        let want: Form = serde_json::from_value(input["form"].clone()).unwrap();
        let spec: Vec<(String, u32)> = want
            .sections
            .iter()
            .map(|s| (s.kind.clone(), s.bars))
            .collect();
        let got = form::song_form(&spec, theme.bpm, None).unwrap();
        assert_eq!(got.length, want.length, "{name}");
        for (a, b) in got.sections.iter().zip(&want.sections) {
            assert_eq!(
                (a.start, a.end, &a.kind, &a.name, a.bars, a.bpm),
                (b.start, b.end, &b.kind, &b.name, b.bars, b.bpm),
                "{name}"
            );
        }
        assert_eq!(got.cuts, want.cuts, "{name}");
    }
}

#[test]
fn no_eight_bar_window_repeats_the_previous() {
    for (name, fx) in fixtures() {
        let input = &fx["input"];
        if !name.starts_with("song-") {
            continue;
        }
        let theme = Theme::from_value(&input["theme"]).unwrap();
        let form: Form = serde_json::from_value(input["form"].clone()).unwrap();
        let score = arrange::build_score(&form, &theme, None, None).unwrap();
        let d = arrange::diversity(&score);
        assert!(
            d.windows >= 2 && d.repeat_share == 0.0 && d.gaps.is_empty(),
            "{name}"
        );
    }
}
