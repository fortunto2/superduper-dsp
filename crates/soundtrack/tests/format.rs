//! OpenSoundtrack 0.1: unknown keys survive, every file says its version,
//! summaries stay short, the brand's key family is enforced.
mod common;
use common::*;
use serde_json::{json, Value};
use soundtrack::arc::{Arc, STOCK};
use soundtrack::doc;
use soundtrack::grid::Grid;
use soundtrack::model::Arrangement;
use soundtrack::ost::OpenSoundtrack;
use soundtrack::plan::Plan;
use soundtrack::theory::Key;

const BRAND: &str = include_str!("../examples/brand.opensoundtrack.json");
const SCHEMA: &str = include_str!("../schema/opensoundtrack.json");

/// Plant an unknown key on the document and on every entity it holds
/// (sections, clips, patterns, markers, slots, themes, identity).
fn plant(v: &mut Value) -> usize {
    let tag = || json!({"shot": "A12", "notes": ["keep me"]});
    let mut n = 0;
    let Value::Object(m) = v else { return 0 };
    m.insert("x-studio".into(), tag());
    n += 1;
    for k in ["sections", "slots", "themes", "markers", "phrases"] {
        for e in m
            .get_mut(k)
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            if let Value::Object(o) = e {
                o.insert("x-studio".into(), tag());
                n += 1;
                for clips in o
                    .get_mut("lanes")
                    .and_then(Value::as_object_mut)
                    .into_iter()
                    .flat_map(|l| l.values_mut())
                {
                    for c in clips.as_array_mut().into_iter().flatten() {
                        c.as_object_mut().unwrap().insert("x-studio".into(), tag());
                        n += 1;
                    }
                }
            }
        }
    }
    for p in m
        .get_mut("patterns")
        .and_then(Value::as_object_mut)
        .into_iter()
        .flat_map(|p| p.values_mut())
    {
        p.as_object_mut().unwrap().insert("x-studio".into(), tag());
        n += 1;
    }
    if let Some(Value::Object(o)) = m.get_mut("identity") {
        o.insert("x-studio".into(), tag());
        n += 1;
    }
    n
}

fn count(v: &Value) -> usize {
    match v {
        Value::Object(m) => {
            m.get("x-studio")
                .is_some_and(|x| x["notes"][0] == "keep me") as usize
                + m.values().map(count).sum::<usize>()
        }
        Value::Array(a) => a.iter().map(count).sum(),
        _ => 0,
    }
}

/// Everything in `a` is in `b`, unchanged (`b` may add defaults).
fn subset(path: &str, a: &Value, b: &Value, lost: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                match y.get(k) {
                    Some(w) => subset(&format!("{path}.{k}"), v, w, lost),
                    None => lost.push(format!("{path}.{k}")),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (v, w)) in x.iter().zip(y).enumerate() {
                subset(&format!("{path}[{i}]"), v, w, lost);
            }
        }
        _ if a != b => lost.push(format!("{path}: {a} → {b}")),
        _ => {}
    }
}

/// 90 and 90.0 are one number.
fn num(v: Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(a) => Value::Array(a.into_iter().map(num).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, num(v))).collect()),
        x => x,
    }
}

fn roundtrips<T: serde::Serialize + serde::de::DeserializeOwned>(v: &Value) {
    let mut planted = v.clone();
    let n = plant(&mut planted);
    let back = serde_json::to_value(serde_json::from_value::<T>(planted.clone()).unwrap()).unwrap();
    assert_eq!(count(&back), n, "planted {n}, survived {}", count(&back));
    let mut lost = vec![];
    subset("", &num(planted), &num(back), &mut lost);
    assert!(
        lost.is_empty(),
        "changed or lost on the way through: {lost:?}"
    );
}

#[test]
fn unknown_keys_round_trip_through_every_document() {
    let arr = song(&theme_dm());
    let g = Grid::from_arrangement(&arr);
    roundtrips::<Arrangement>(&serde_json::to_value(&arr).unwrap());
    roundtrips::<Grid>(&serde_json::to_value(&g).unwrap());
    roundtrips::<Plan>(&serde_json::to_value(Plan::from_grid(&g, None)).unwrap());
    roundtrips::<Arc>(&serde_json::from_str(STOCK[1].1).unwrap());
    roundtrips::<OpenSoundtrack>(&serde_json::from_str(BRAND).unwrap());
}

#[test]
fn every_document_carries_the_version_and_a_short_summary() {
    let arr = song(&theme_dm());
    let g = Grid::from_arrangement(&arr);
    let p = Plan::from_grid(&g, None);
    let mut brand: OpenSoundtrack = serde_json::from_str(BRAND).unwrap();
    brand.refresh();
    let docs: Vec<Value> = vec![
        serde_json::to_value(&arr).unwrap(),
        serde_json::to_value(&g).unwrap(),
        serde_json::to_value(&p).unwrap(),
        serde_json::to_value(&brand).unwrap(),
        serde_json::to_value(realise("reel-60", 60.0, &theme_g())).unwrap(),
    ];
    for v in docs.iter().chain(
        STOCK
            .iter()
            .map(|(_, t)| serde_json::from_str::<Value>(t).unwrap())
            .collect::<Vec<_>>()
            .iter(),
    ) {
        assert_eq!(v["opensoundtrack"], "0.1");
        let s = v["summary"].as_str().unwrap_or("");
        assert!(
            !s.is_empty() || v["kind"] == "template",
            "{} has no summary",
            v["kind"]
        );
        assert!(doc::words(s) <= 80, "{} words: {s}", doc::words(s));
    }
    // number + label pairs
    assert!(!arr.bpm_label.is_empty());
    assert!(arr.sections.iter().all(|s| !s.energy_label.is_empty()));
}

#[test]
fn versions_another_major_is_refused_another_minor_warned() {
    assert!(doc::check_version("0.1").unwrap().is_none());
    assert!(doc::check_version("0.2").unwrap().is_some());
    assert!(doc::check_version("1.0").is_err());
}

#[test]
fn the_locked_key_family_refuses_an_off_family_theme_and_track() {
    let brand: OpenSoundtrack = serde_json::from_str(BRAND).unwrap();
    brand.validate().unwrap();
    assert!(
        brand.admit(&Key::new("F", "major")).is_ok(),
        "relative major is family"
    );
    assert!(brand.admit(&Key::new("E", "minor")).is_err());
    let mut off: Value = serde_json::from_str(BRAND).unwrap();
    off["themes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "stranger", "key": "E", "mode": "major"}));
    let off: OpenSoundtrack = serde_json::from_value(off).unwrap();
    let e = off.validate().unwrap_err();
    assert!(e.contains("stranger"), "{e}");
}

#[test]
fn the_example_brand_has_every_key_the_schema_requires() {
    let schema: Value = serde_json::from_str(SCHEMA).unwrap();
    let brand: Value = serde_json::from_str(BRAND).unwrap();
    for k in schema["required"].as_array().unwrap() {
        assert!(
            brand.get(k.as_str().unwrap()).is_some(),
            "example lacks {k}"
        );
    }
    for (def, path) in [("identity", "/identity"), ("theme", "/themes/0")] {
        let obj = brand.pointer(path).unwrap();
        for k in schema["$defs"][def]["required"]
            .as_array()
            .into_iter()
            .flatten()
        {
            assert!(obj.get(k.as_str().unwrap()).is_some(), "{path} lacks {k}");
        }
    }
}

#[test]
fn a_render_key_names_what_must_match_for_the_same_audio() {
    let arr = song(&theme_dm());
    let rk = arr.render_key.as_ref().expect("render_key");
    assert_eq!(rk.engine, "soundtrack");
    assert!(rk.sample_rate > 0);
}

#[test]
fn the_cli_writes_the_whole_set() {
    let d = tmp("cli");
    let theme = d.join("theme.json");
    std::fs::write(&theme, r#"{"key":"D","mode":"minor","bpm":110,"chords":["Dm","Bb","F","C"],"motif":[{"deg":5,"beats":1},{"deg":3,"beats":1},{"deg":1,"beats":2}]}"#).unwrap();
    let bin = env!("CARGO_BIN_EXE_soundtrack");
    let out = d.join("out");
    let st = std::process::Command::new(bin)
        .args([
            "realise",
            "ad-30",
            "--theme",
            theme.to_str().unwrap(),
            "--length",
            "30",
            "--out",
            out.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(st.success());
    for f in [
        "arrangement.json",
        "grid.json",
        "grid.otio",
        "plan.json",
        "plan.otio",
        "score.mid",
    ] {
        assert!(out.join(f).exists(), "no {f}");
    }
    let st = std::process::Command::new(bin)
        .args(["validate", out.join("arrangement.json").to_str().unwrap()])
        .status()
        .unwrap();
    assert!(st.success());
    let o = std::process::Command::new(bin)
        .args(["templates"])
        .output()
        .unwrap();
    let s = String::from_utf8_lossy(&o.stdout);
    for (id, _) in STOCK {
        assert!(s.contains(id));
    }
}

#[test]
fn the_same_file_gives_the_same_output() {
    let a = realise("ad-15", 15.0, &theme_dm());
    let b = realise("ad-15", 15.0, &theme_dm());
    assert_eq!(a.to_json(), b.to_json());
    assert_eq!(a.render_key, b.render_key);
    let mid = |x: &Arrangement| soundtrack::smf::arrangement_midi(x, &x.realise());
    assert_eq!(mid(&a), mid(&b));
    let back: Arrangement = serde_json::from_str(&a.to_json()).unwrap();
    assert_eq!(
        mid(&a),
        mid(&back),
        "a file read back renders the same notes"
    );
}
