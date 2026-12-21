//! The OpenSoundtrack 0.1 schema against every example that ships with the
//! crate: the brand example as a whole document, each stock template as an
//! `arc`. The validator below covers exactly the keywords the schema uses and
//! fails on any other, so a keyword added to the schema without support here
//! is an error, not a silent pass. Known-bad documents prove it can fail.
use regex::Regex;
use serde_json::{json, Value};

const SCHEMA: &str = include_str!("../schema/opensoundtrack.json");
const SPEC: &str = include_str!("../SPEC.md");
const BRAND: &str = include_str!("../examples/brand.opensoundtrack.json");

const KNOWN: &[&str] = &[
    "$schema", "$id", "$ref", "$defs", "title", "description", "type", "required", "properties",
    "additionalProperties", "items", "const", "pattern", "minimum", "maximum", "exclusiveMinimum",
    "minItems",
];

fn check(root: &Value, s: &Value, v: &Value, path: &str, errs: &mut Vec<String>) {
    let Some(s) = s.as_object() else { return };
    for k in s.keys() {
        assert!(KNOWN.contains(&k.as_str()), "schema keyword «{k}» at {path} has no check here");
    }
    if let Some(r) = s.get("$ref").and_then(Value::as_str) {
        let target = root.pointer(r.trim_start_matches('#')).unwrap_or_else(|| panic!("bad $ref {r}"));
        check(root, target, v, path, errs);
    }
    if let Some(t) = s.get("type").and_then(Value::as_str) {
        let ok = match t {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "string" => v.is_string(),
            "number" => v.is_number(),
            "integer" => v.as_f64().is_some_and(|x| x.fract() == 0.0),
            "boolean" => v.is_boolean(),
            other => panic!("type {other} not handled"),
        };
        if !ok {
            errs.push(format!("{path}: not {t}"));
            return;
        }
    }
    if let Some(c) = s.get("const") {
        if v != c {
            errs.push(format!("{path}: must be {c}"));
        }
    }
    if let (Some(p), Some(x)) = (s.get("pattern").and_then(Value::as_str), v.as_str()) {
        if !Regex::new(p).unwrap().is_match(x) {
            errs.push(format!("{path}: «{x}» does not match {p}"));
        }
    }
    if let Some(x) = v.as_f64() {
        let bound = |k| s.get(k).and_then(Value::as_f64);
        if bound("minimum").is_some_and(|m| x < m)
            || bound("maximum").is_some_and(|m| x > m)
            || bound("exclusiveMinimum").is_some_and(|m| x <= m)
        {
            errs.push(format!("{path}: {x} out of range"));
        }
    }
    if let Some(a) = v.as_array() {
        if s.get("minItems").and_then(Value::as_u64).is_some_and(|m| (a.len() as u64) < m) {
            errs.push(format!("{path}: too few items"));
        }
        if let Some(it) = s.get("items") {
            for (i, e) in a.iter().enumerate() {
                check(root, it, e, &format!("{path}/{i}"), errs);
            }
        }
    }
    if let Some(o) = v.as_object() {
        for r in s.get("required").and_then(Value::as_array).into_iter().flatten() {
            if !o.contains_key(r.as_str().unwrap()) {
                errs.push(format!("{path}: lacks {r}"));
            }
        }
        let props = s.get("properties").and_then(Value::as_object);
        for (k, e) in o {
            match props.and_then(|p| p.get(k)) {
                Some(ps) => check(root, ps, e, &format!("{path}/{k}"), errs),
                None => match s.get("additionalProperties") {
                    Some(Value::Bool(false)) => errs.push(format!("{path}: unknown key {k}")),
                    Some(ap @ Value::Object(_)) => check(root, ap, e, &format!("{path}/{k}"), errs),
                    _ => {}
                },
            }
        }
    }
}

fn errors(schema_at: &str, doc: &Value) -> Vec<String> {
    let root: Value = serde_json::from_str(SCHEMA).unwrap();
    let s = root.pointer(schema_at).unwrap().clone();
    let mut errs = vec![];
    check(&root, &s, doc, "", &mut errs);
    errs
}

fn templates() -> Vec<(String, Value)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/templates");
    let mut out: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".template.json"))
        .map(|p| {
            let v = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            (p.file_name().unwrap().to_string_lossy().into_owned(), v)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn every_shipped_example_validates_against_the_schema() {
    let brand: Value = serde_json::from_str(BRAND).unwrap();
    assert_eq!(errors("", &brand), Vec::<String>::new(), "examples/brand.opensoundtrack.json");
    let t = templates();
    assert!(t.len() >= 4, "stock templates missing: {}", t.len());
    for (name, v) in t {
        assert_eq!(errors("/$defs/arc", &v), Vec::<String>::new(), "templates/{name}");
    }
}

#[test]
fn the_validator_fails_on_known_bad_documents() {
    let brand: Value = serde_json::from_str(BRAND).unwrap();
    let mut cases = vec![];
    let mut no_identity = brand.clone();
    no_identity.as_object_mut().unwrap().remove("identity");
    cases.push(("no identity", no_identity));
    let mut bad_key = brand.clone();
    bad_key["themes"][0]["key"] = json!("H");
    cases.push(("key H", bad_key));
    let mut bad_bpm = brand.clone();
    bad_bpm["themes"][0]["bpm"] = json!(400);
    cases.push(("bpm 400", bad_bpm));
    let mut major_1 = brand.clone();
    major_1["opensoundtrack"] = json!("1.0");
    cases.push(("version 1.0", major_1));
    let mut wrong_kind = brand;
    wrong_kind["kind"] = json!("arrangement");
    cases.push(("kind arrangement", wrong_kind));
    for (what, v) in cases {
        assert!(!errors("", &v).is_empty(), "{what} passed the schema");
    }
    let (_, mut arc) = templates().remove(0);
    arc["sections"] = json!([]);
    assert!(!errors("/$defs/arc", &arc).is_empty(), "an arc with no sections passed");
    arc["sections"] = json!([{"id": "a", "role": "intro", "bars": 0, "energy": 0.5}]);
    assert!(!errors("/$defs/arc", &arc).is_empty(), "a 0-bar section passed");
}

#[test]
fn spec_schema_and_reader_name_the_same_version() {
    let v = soundtrack::doc::VERSION;
    let root: Value = serde_json::from_str(SCHEMA).unwrap();
    assert_eq!(root["title"], json!(format!("OpenSoundtrack {v}")));
    assert!(SPEC.starts_with(&format!("# OpenSoundtrack {v}")), "SPEC.md title");
    for t in templates() {
        assert_eq!(t.1["opensoundtrack"], json!(v), "{}", t.0);
    }
}
