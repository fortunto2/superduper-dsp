use super::chain_bin;
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
use superduper_synth_core::wav::write_mono_f32_wav;

const H: usize = 2048;

struct Set(PathBuf);

impl Set {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("sdsp-clash-{}-{label}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn tone(&self, file: &str, n: usize, active: std::ops::Range<usize>, gain: f32) {
        // Bin 144 at 48 kHz, well inside the 1500–1861 Hz band.
        let x: Vec<_> = (0..n * H)
            .map(|i| {
                if active.contains(&(i / H)) {
                    gain * (i as f64 * std::f64::consts::TAU * 144. / 4096.).sin() as f32
                } else {
                    0.
                }
            })
            .collect();
        write_mono_f32_wav(&self.0.join(file), &x, 48000).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(chain_bin())
            .args(args)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let out = self.run(args);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice(&out.stdout).unwrap()
    }
}

impl Drop for Set {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn exact_shares_stable_ranking_no_scratch_files() {
    let s = Set::new("rank");
    s.tone("key.wav", 101, 0..60, 0.1);
    s.tone("late.wav", 101, 70..90, 0.1);
    s.tone("short.wav", 101, 0..3, 0.1);
    s.tone("long.wav", 101, 0..40, 0.1);
    let mut cmd = vec!["clash", "key.wav", "late.wav", "short.wav", "long.wav"];
    let text = String::from_utf8(s.run(&cmd).stdout).unwrap();
    assert_eq!(text.lines().count(), 3);
    assert!(text.contains("short.wav") && text.contains("no overlap"));
    cmd.push("--json");
    let rows = s.json(&cmd)["suspects"].take();
    // 100 frames. The last half-filled window is within 6 dB of the full tone.
    for (i, (name, share)) in [("long.wav", 0.40), ("short.wav", 0.03), ("late.wav", 0.)]
        .iter()
        .enumerate()
    {
        assert_eq!(rows[i]["name"], *name);
        assert_eq!(rows[i]["share"], *share);
    }
    assert_eq!(rows[0]["band_hz"], json!([1500, 1861]));
    assert_eq!(rows[2]["score"], 0.);
    assert!(rows[2]["worst"].is_null() && rows[2]["band_hz"].is_null());
    assert_eq!(fs::read_dir(&s.0).unwrap().count(), 4);
}

#[test]
fn six_second_peak_and_original_file_levels() {
    let s = Set::new("time");
    s.tone("a.wav", 300, 0..300, 0.1);
    s.tone("b.wav", 300, 150..300, 0.1);
    s.tone("quiet.wav", 300, 150..300, 0.01);
    let p = s.json(&["clash", "a.wav", "quiet.wav", "b.wav", "--json"]);
    let w = &p["suspects"][0]["worst"];
    assert!((w[0].as_f64().unwrap() - 6.4).abs() < 0.05);
    assert!((w[1].as_f64().unwrap() - w[0].as_f64().unwrap() - 6.).abs() < 1e-9);
    assert_eq!(p["suspects"][1]["score"], 0.);
    let r = s.json(&["clash", "a.wav", "b.wav", "--span", "8:9", "--json"]);
    assert_eq!(r["suspects"][0]["share"], 1.);
    assert_eq!(r["suspects"][0]["worst"], json!([8., 9.]));

    // The best final frame can fit even when the nominal six seconds
    // would run a fraction of a hop past the end.
    s.tone("end.wav", 300, 170..300, 0.1);
    let p = s.json(&["clash", "a.wav", "end.wav", "--json"]);
    let end = p["suspects"][0]["worst"][1].as_f64().unwrap();
    assert!((end - 12.8).abs() < 1e-9, "{end}");
}

#[test]
fn alignment_and_span_errors_do_not_look_like_silence() {
    let s = Set::new("alignment");
    s.tone("a.wav", 10, 0..10, 0.1);
    s.tone("b.wav", 11, 0..10, 0.1);
    let cmd = ["clash", "a.wav", "b.wav"];
    assert!(s.run(&cmd).status.success());
    for span in ["42:48", "0:1", "1:1", "-1:1", "NaN:0.2"] {
        let out = s.run(&["clash", "a.wav", "b.wav", "--span", span, "--json"]);
        assert!(!out.status.success() && out.stdout.is_empty());
        if span == "42:48" {
            let msg = String::from_utf8(out.stderr).unwrap();
            assert!(msg.contains("a.wav ends") && msg.contains("nothing to compare in 42:48"));
        }
    }
    s.tone("b.wav", 11, 10..11, 0.00009);
    assert!(s.run(&cmd).status.success());
    s.tone("b.wav", 11, 0..11, 0.1);
    assert!(!s.run(&cmd).status.success());
    write_mono_f32_wav(&s.0.join("b.wav"), &vec![0.; 10 * H], 44100).unwrap();
    assert!(!s.run(&cmd).status.success());
    let stamp = |file, origin: u64| {
        let mut data = fs::read(s.0.join("a.wav")).unwrap();
        let mut chunk = [0u8; 602];
        chunk[338..346].copy_from_slice(&origin.to_le_bytes());
        data.extend(b"bext");
        data.extend(602u32.to_le_bytes());
        data.extend(chunk);
        let size = (data.len() - 8) as u32;
        data[4..8].copy_from_slice(&size.to_le_bytes());
        fs::write(s.0.join(file), data).unwrap();
    };
    stamp("b.wav", 0);
    assert!(s.run(&cmd).status.success());
    stamp("b.wav", 88);
    assert!(!s.run(&cmd).status.success());
    stamp("c.wav", 89);
    assert!(!s.run(&["clash", "b.wav", "c.wav"]).status.success());
    stamp("c.wav", 88);
    assert!(s.run(&["clash", "b.wav", "c.wav"]).status.success());
}

#[test]
fn mono_gain_uses_the_stereo_render_level() {
    let s = Set::new("mono");
    s.tone("m.wav", 50, 0..50, 0.1);
    let p = s.json(&["check", "m.wav", "--json"]);
    let stereo = p["lufs_as_stereo"].as_f64().unwrap();
    assert!((stereo - p["lufs_integrated"].as_f64().unwrap() - 3.0103).abs() < 0.001);
    assert!(String::from_utf8(s.run(&["check", "m.wav"]).stdout)
        .unwrap()
        .contains("mono: as stereo"));
    fs::write(s.0.join("flat.toml"), "[[stage]]\nplugin = \"eq\"\n").unwrap();
    assert!(s.run(&["flat.toml", "m.wav", "out.wav"]).status.success());
    let out = s.json(&["check", "out.wav", "--json"]);
    assert!(out.get("lufs_as_stereo").is_none());
    for (a, b) in [("m.wav", "out.wav"), ("out.wav", "m.wav")] {
        let p = s.json(&["check", a, "--ref", b, "--json"]);
        assert!(p["reference"]["delta_lu"].as_f64().unwrap().abs() < 0.05);
        assert_eq!(p["reference"]["compared_as_stereo"], true);
        let line = String::from_utf8(s.run(&["check", a, "--ref", b]).stdout).unwrap();
        assert!(line.contains("both as stereo"));
    }
    assert!((out["lufs_integrated"].as_f64().unwrap() - stereo).abs() < 0.05);
}

#[test]
fn replay_final_impulse_and_exact_end() {
    let s = Set::new("last");
    let mut x = vec![0.; 288_768];
    x[287_600] = 1.;
    write_mono_f32_wav(&s.0.join("i.wav"), &x, 48000).unwrap();
    let p = s.json(&["clash", "i.wav", "i.wav", "--json"]);
    let w = &p["suspects"][0]["worst"];
    let span = format!("{}:{}", w[0], w[1]);
    let q = s.json(&["clash", "i.wav", "i.wav", "--span", &span, "--json"]);
    assert!(q["suspects"][0]["score"].as_f64().unwrap() > 0., "{span}");
    assert_eq!(p["suspects"][0]["worst_score"], q["suspects"][0]["score"]);
}

#[test]
fn decimal_span_keeps_last_frame() {
    let s = Set::new("decimal");
    s.tone("x.wav", 27, 26..27, 0.1);
    let p = s.json(&["clash", "x.wav", "x.wav", "--span", "0:1.152", "--json"]);
    assert!(p["suspects"][0]["score"].as_f64().unwrap() > 0.);
    let p = s.json(&["check", "x.wav", "--end", "1.152", "--json"]);
    assert_eq!(p["seconds"], 1.152);
}

// Read back the actual printed span. Every displayed digit after the
// timestamp (band, share and window score) must survive a second run.
#[test]
fn printed_cues_replay_on_random_files() {
    let s = Set::new("replay");
    let mut seed = 799_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    for rate in [44100, 48000, 96000] {
        for extra in [0, 1, 7] {
            let n = rate * (6 + extra) + next() as usize % H;
            let mut x = vec![0.; n];
            for _ in 0..90 {
                x[next() as usize % n] = 0.8;
            }
            write_mono_f32_wav(&s.0.join("x.wav"), &x, rate as u32).unwrap();
            let args = ["clash", "x.wav", "x.wav"];
            let line = String::from_utf8(s.run(&args).stdout).unwrap();
            assert!(line.contains("song score ") && line.contains("window score "));
            let cue = line.split_once("worst ").unwrap().1;
            let span = cue.split_whitespace().next().unwrap();
            let out = s.run(&["clash", "x.wav", "x.wav", "--span", span]);
            assert!(out.status.success(), "{span}");
            assert_eq!(
                cue,
                String::from_utf8(out.stdout)
                    .unwrap()
                    .split_once("span ")
                    .unwrap()
                    .1
            );
        }
    }
}
