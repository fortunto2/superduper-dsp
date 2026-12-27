
//! End-to-end for `sdsp-chain verify`: the controls of tools/test_mixverify.py, run on the real binary.
//! `cargo build -p sdsp-chain` first: a missing binary fails the test instead of skipping it. (An integration
//! test target would not build here: cargo then resolves the plugin crates against a second clack-plugin.)
//! bass + chord, an EQ cut on the chord at 300 Hz, and a bus log that says the clash fell 72 % -> 30 %.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

use crate::tests::chain_bin;

const SR: u32 = 48000;

fn tones(parts: &[(f64, f64)]) -> Vec<f64> {
    (0..(4 * SR) as usize).map(|i| parts.iter().map(|(hz, a)| a * (2.0 * std::f64::consts::PI * hz * i as f64 / SR as f64).sin()).sum()).collect()
}

fn write_wav(path: &Path, x: &[f64]) {
    let mut d = Vec::new();
    let data_len = (x.len() * 4) as u32;
    d.extend(b"RIFF");
    d.extend((36 + data_len).to_le_bytes());
    d.extend(b"WAVEfmt ");
    d.extend(16u32.to_le_bytes());
    d.extend(1u16.to_le_bytes());
    d.extend(2u16.to_le_bytes());
    d.extend(SR.to_le_bytes());
    d.extend((SR * 4).to_le_bytes());
    d.extend(4u16.to_le_bytes());
    d.extend(16u16.to_le_bytes());
    d.extend(b"data");
    d.extend(data_len.to_le_bytes());
    for v in x {
        let s = ((v * 32767.0) as i16).to_le_bytes();
        d.extend(s);
        d.extend(s);
    }
    std::fs::write(path, d).unwrap();
}

const BEFORE: &str = "[[track]]\nname = \"bass\"\ninput = \"bass.wav\"\n\n[[track]]\nname = \"chord\"\ninput = \"chord.wav\"\n\n[[master]]\nplugin = \"eq\"\n";
const CUT_300: &str = "  [[track.stage]]\n  plugin = \"eq\"\n  params = { \"Mid Freq\" = 300.0, \"Mid Gain\" = -6.0, \"Mid Q\" = 2.0 }\n";

fn run_line(label: &str, share: f64, chord_db: f64) -> String {
    let clashes = if share > 0.0 { format!(r#"[{{"a":"bass","b":"chord","low_hz":250.0,"high_hz":340.0,"share":{share},"louder":"bass","by_db":2.3}}]"#) } else { "[]".into() };
    format!(r#"{{"label":"{label}","seconds":4.0,"tracks":["bass","chord"],"clashes":{clashes},"buried":[],"levels":[{{"track":"Master","rms_db":-12.0}},{{"track":"bass","rms_db":-13.0}},{{"track":"chord","rms_db":{chord_db}}}]}}"#)
}

fn fixture(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sdsp-verify-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    write_wav(&d.join("bass.wav"), &tones(&(1..=6).map(|k| (55.0 * k as f64, 0.4 / k as f64)).collect::<Vec<_>>()));
    write_wav(&d.join("chord.wav"), &tones(&[(300.0, 0.08), (450.0, 0.08), (600.0, 0.08)]));
    std::fs::write(d.join("before.toml"), BEFORE).unwrap();
    std::fs::write(d.join("after.toml"), BEFORE.replace("input = \"chord.wav\"\n", &format!("input = \"chord.wav\"\n{CUT_300}"))).unwrap();
    std::fs::write(d.join("same.toml"), BEFORE).unwrap();
    let log = [run_line("before", 0.72, -31.8), run_line("after", 0.30, -32.9), run_line("same-a", 0.72, -31.8), run_line("same-b", 0.72, -31.8)].join("\n") + "\n";
    std::fs::write(d.join("mix-log.jsonl"), log).unwrap();
    d
}

fn verify(d: &Path, before: &str, after: &str, extra: &[&str]) -> (i32, Value, String) {
    let out = Command::new(chain_bin())
        .arg("verify")
        .arg(d.join(before))
        .arg(d.join(after))
        .args(["--mix-log"])
        .arg(d.join("mix-log.jsonl"))
        .args(extra)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let json = serde_json::from_str(&text).unwrap_or(Value::Null);
    (out.status.code().unwrap_or(-1), json, text)
}

#[test]
fn verify_controls_and_table() {
    let d = fixture("controls");

    // KEEP: the bus fell 42 pt, the stems' separation at 250-340 Hz grew ~6 dB, the bass did not move there.
    let (code, res, _) = verify(&d, "before.toml", "after.toml", &["--labels", "before,after", "--json"]);
    assert_eq!(res["verdict"], "KEEP", "{}", res["reasons"]);
    assert_eq!(code, 0);
    let bus_delta = res["bus"]["reading"]["delta"].as_f64().unwrap();
    assert!((bus_delta + 0.42).abs() < 1e-6, "{bus_delta}");
    let rd = res["render"]["reading"]["delta"].as_f64().unwrap();
    assert!(rd > 4.0 && rd < 8.0, "{rd}");
    let band = |side: &str, t: &str| res["render"][side]["stems"][t]["band_db"].as_f64().unwrap();
    let (chord_d, bass_d) = (band("after", "chord") - band("before", "chord"), band("after", "bass") - band("before", "bass"));
    assert!(chord_d > -8.0 && chord_d < -4.0 && bass_d.abs() < 0.2, "{chord_d} {bass_d}");
    assert_eq!(res["guards"].as_array().unwrap().len(), 0);

    // UNKNOWN: nothing changed on either instrument.
    let (code, res, _) = verify(&d, "before.toml", "same.toml", &["--labels", "same-a,same-b", "--json"]);
    assert_eq!(res["verdict"], "UNKNOWN");
    assert_eq!(code, 2);
    assert!(res["reasons"].as_array().unwrap().iter().any(|r| r.as_str().unwrap().contains("no change on either instrument")));
    assert!(res["render"]["reading"]["delta"].as_f64().unwrap().abs() < 1e-9);

    // UNDO: the bus claims a win the render cannot see.
    let (code, res, _) = verify(&d, "before.toml", "same.toml", &["--labels", "before,after", "--json"]);
    assert_eq!(res["verdict"], "UNDO");
    assert_eq!(code, 1);
    assert!(res["reasons"].as_array().unwrap().iter().any(|r| r.as_str().unwrap().contains("disagree")));
    assert_eq!((res["bus"]["reading"]["move"].as_i64(), res["render"]["reading"]["move"].as_i64()), (Some(1), Some(0)));

    // No labels: never KEEP on one instrument.
    let (_, res, _) = verify(&d, "before.toml", "after.toml", &["--json"]);
    assert_eq!(res["verdict"], "UNKNOWN");
    assert!(res["reasons"][0].as_str().unwrap().contains("one instrument is not an argument"));

    // Mono has no bus instrument.
    let (_, res, _) = verify(&d, "before.toml", "after.toml", &["--labels", "before,after", "--question", "mono", "--json"]);
    assert_eq!(res["verdict"], "UNKNOWN");
    assert!(res["reasons"][0].as_str().unwrap().contains("mix_phase"));

    assert!(res["reasons"].to_string().contains("sdsp-chain check"));

    // The table form prints both instruments and the verdict; the JSON thresholds are the documented ones.
    let (code, _, text) = verify(&d, "before.toml", "after.toml", &["--labels", "before,after"]);
    assert_eq!(code, 0);
    assert!(text.contains("instrument 1") && text.contains("instrument 2") && text.contains("VERDICT: KEEP"), "{text}");
    let (_, res, _) = verify(&d, "before.toml", "after.toml", &["--labels", "before,after", "--json"]);
    assert_eq!(res["thresholds"], serde_json::json!({"level_db": 1.0, "band_db": 1.5, "share": 0.1}));
    let _ = std::fs::remove_dir_all(&d);
}

/// `track = [{...}]` is the same mix as `[[track]]`, and a part the mix mutes contributes nothing.
#[test]
fn a_stem_is_one_part_however_the_tracks_are_written() {
    let d = fixture("stems");
    let inline = "track = [{ name = \"bass\", input = \"bass.wav\" }, { name = \"chord\", input = \"chord.wav\" }]\nmaster = [{ plugin = \"eq\" }]\n";
    std::fs::write(d.join("inline.toml"), inline).unwrap();
    std::fs::write(d.join("muted.toml"), BEFORE.replace("input = \"chord.wav\"\n", "input = \"chord.wav\"\nmute = true\n")).unwrap();
    let rms = |after: &str, part: &str| {
        let (_, res, _) = verify(&d, "before.toml", after, &["--question", "masking", "--pair", "bass,chord", "--band", "250", "340", "--json"]);
        let read = |side: &str| res["render"][side]["stems"][part]["rms_db"].as_f64().unwrap_or_else(|| panic!("{res}"));
        (read("before"), read("after"))
    };
    for part in ["bass", "chord"] {
        let (blocks, inline) = rms("inline.toml", part);
        assert!((blocks - inline).abs() < 1e-6, "{part}: {blocks} dB as [[track]], {inline} dB inline");
    }
    let (heard, muted) = rms("muted.toml", "chord");
    assert!(heard > -40.0 && muted < -100.0, "chord {heard} dB, muted {muted} dB");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn check_inter_sample_peak() {
    let d = fixture("peak");
    let wav = d.join("phase.wav");
    write_wav(&wav, &[0.5, 0.5, -0.5, -0.5].repeat(SR as usize / 4));
    let out = Command::new(chain_bin()).arg("check").arg(&wav).arg("--json").output().unwrap();
    let p: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!((p["peak_db"].as_f64().unwrap() + 6.02).abs() < 0.01);
    let tp = p["true_peak_dbtp"].as_f64().expect("missing true peak");
    assert!((tp + 3.01).abs() < 0.5, "{tp}");
    let text = Command::new(chain_bin()).arg("check").arg(wav).output().unwrap();
    assert!(String::from_utf8_lossy(&text.stdout).contains(&format!("{tp:+6.2} dBTP")));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn check_reference_and_bars() {
    let d = fixture("bars");
    let mut x = tones(&[(1000.0, 0.2)]);
    for v in &mut x[(2 * SR) as usize..] { *v *= 0.5; }
    write_wav(&d.join("step.wav"), &x);
    let mut cmd = Command::new(chain_bin());
    cmd.current_dir(&d).args(["check", "step.wav", "--ref", "step.wav", "--ref-start", "2",
                              "--ref-end", "4", "--bpm", "120", "--bars", "1,2"]);
    let text = String::from_utf8(cmd.output().unwrap().stdout).unwrap();
    let out = cmd.arg("--json").output().unwrap();
    let p: Value = serde_json::from_slice(&out.stdout).unwrap();
    let r = &p["reference"];
    let delta = r["delta_lu"].as_f64().expect("missing reference");
    assert!((delta - 3.98).abs() < 0.2 && text.contains(&format!("{delta:+.1} LU")));
    assert_eq!(r["delta_db"].as_object().unwrap().len(), 8);
    assert_eq!(p["bars"][0]["start_bar"], 0);
    assert!(p["bars"][0]["delta_db"].is_null());
    assert_eq!(p["bars"][1]["end_bar"], 2);
    let change = p["bars"][1]["delta_db"].as_f64().unwrap();
    assert!((change + 6.02).abs() < 0.01 && text.contains(&format!("{change:+.1} dB vs bars 0-1")));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn finite_file_edges_and_empty_bars() {
    let d = fixture("edges");
    let wav = d.join("edges.wav");
    let mut x = tones(&[(100., 0.5)]);
    x.rotate_left(120); // 1 s and 2 s are crests
    let n = x.len();
    x[n-4800..].fill(0.);
    x[n-2..].fill(0.9);
    write_wav(&wav, &x);
    let mut cmd = Command::new(chain_bin());
    cmd.arg("check").arg(&wav).args(["--bpm", "120", "--bars", "2,3"]);
    let text = String::from_utf8(cmd.output().unwrap().stdout).unwrap();
    let report = |extra: &[&str]| -> Value {
        let out = Command::new(chain_bin()).arg("check").arg(&wav).arg("--json").args(extra).output().unwrap();
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let p = report(&["--bpm", "120", "--bars", "2,3"]);
    assert!((p["true_peak_dbtp"].as_f64().unwrap() - 1.08).abs() < 0.03);
    let cut = report(&["--start", "1", "--end", "2"]);
    assert!((cut["true_peak_dbtp"].as_f64().unwrap() + 6.02).abs() < 0.02);
    let last = &p["bars"][1];
    assert!(last["rms_db"].is_null() && last["delta_db"].is_null() && text.contains("no audio"));
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn check_band_rms_covers_short_bursts_and_quiet_sections() {
    let d = fixture("band_level");
    // All three bursts fall between the sparse profile's frames.
    let mut x = vec![0.0; SR as usize];
    for i in 4800..9600 {
        x[i] = 0.2 * (2.0 * std::f64::consts::PI * 7500.0 * i as f64 / SR as f64).sin();
    }
    for scale in [1.0, 0.5, 0.0] {
        let wav = d.join("burst.wav");
        write_wav(&wav, &x.iter().map(|v| v * scale).collect::<Vec<_>>());
        let out = Command::new(chain_bin()).arg("check").arg(&wav).arg("--json").output().unwrap();
        let p: Value = serde_json::from_slice(&out.stdout).unwrap();
        let air = &p["band_rms_db"]["air"];
        if scale == 0.0 { assert!(air.is_null()); }
        else {
            let expected = 10.0 * (0.002_f64 * scale * scale).log10();
            assert!((air.as_f64().expect("missing absolute air level") - expected).abs() < 0.02);
        }
    }
    std::fs::remove_dir_all(d).unwrap();
}
