//! restem at its seams: the project read, the edit list, the splice, the
//! recipe and the grid, on a synthetic project whose stems the test writes.

#[path = "../src/restem.rs"]
#[allow(dead_code)]
mod restem;

use std::path::{Path, PathBuf};

const SR: u32 = 1000; // 1 kHz: a bar at 120 bpm is 2000 samples, easy to count

fn fixture_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("restem-test-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/restem/song.RPP");
    std::fs::copy(src, d.join("song.RPP")).unwrap();
    // 20 s stems (10 bars): track 1 a ramp (sample = its own index), 2 DC, 3 DC; 4 missing
    let n = 20 * SR as usize;
    let ramp: Vec<f32> = (0..n).map(|i| i as f32 / n as f32).collect();
    restem::write_wav(&d.join("song-mix-001.wav"), &[ramp.clone(), ramp], SR).unwrap();
    for k in [2, 3] {
        restem::write_wav(
            &d.join(format!("song-mix-{k:03}.wav")),
            &[vec![0.5; n], vec![0.5; n]],
            SR,
        )
        .unwrap();
    }
    d
}

#[test]
fn reads_tracks_stems_and_tempo() {
    let d = fixture_dir("read");
    let p = restem::read_project(&d.join("song.RPP")).unwrap();
    let ids: Vec<&str> = p.tracks.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(
        ids,
        ["001-vocal", "002-sub-bass", "003-track"],
        "FX names are not track names; unrendered tracks left out"
    );
    assert_eq!(p.bpm, 120.0);
    assert_eq!(p.bar_s(), 2.0);
    assert_eq!(p.track("sub bass").unwrap().num, 2);
    assert_eq!(p.track("2").unwrap().id, "002-sub-bass");
    assert!(p.track("9").is_err());
}

#[test]
fn tempo_changes_are_refused() {
    let d = fixture_dir("tempo");
    let t = std::fs::read_to_string(d.join("song.RPP"))
        .unwrap()
        .replace("PT 0 120 0", "PT 0 120 0\n    PT 8 140 0");
    std::fs::write(d.join("song.RPP"), t).unwrap();
    assert!(restem::read_project(&d.join("song.RPP")).is_err());
}

#[test]
fn edit_list_parses_and_rejects() {
    let e = restem::parse_edits("drop=2-6; repeat=2-4 mute 1 2; 6-end").unwrap();
    assert_eq!(e.len(), 3);
    assert_eq!(
        (e[0].name.as_str(), e[0].from, e[0].to),
        ("drop", 2, Some(6))
    );
    assert_eq!(e[1].mute, ["1", "2"]);
    assert_eq!((e[2].name.as_str(), e[2].to), ("edit-3", None));
    for bad in ["", "4-2", "x-3", "1-3 loud", "1-3 mute"] {
        assert!(restem::parse_edits(bad).is_err(), "{bad:?} should fail");
    }
}

#[test]
fn auto_edits_meet_the_length_in_phrases() {
    let bar = 2.0;
    for (song, target) in [(105.2, 125.0), (105.2, 89.0), (105.2, 104.0), (40.0, 90.0)] {
        let e = restem::auto_edits(song, bar, target);
        let lay = restem::layout(&e, bar, song).unwrap();
        let len = lay.last().map(|&(o, _, l)| o + l).unwrap();
        assert!(
            (len - target).abs() <= 4.0 * bar,
            "{song} -> {target}: {len}"
        );
        for x in &e {
            assert!(
                x.to.map_or(true, |t| t % 4 == 0 || x.from % 4 == 0),
                "phrase lines: {x:?}"
            );
        }
    }
}

#[test]
fn splice_keeps_samples_and_sums_fades_to_one() {
    let n = 20_000usize;
    let ramp: Vec<f32> = (0..n).map(|i| i as f32).collect();
    let dc = vec![1.0f32; n];
    let e = restem::parse_edits("2-6; 2-4; 6-end").unwrap();
    let lay = restem::layout(&e, 2.0, 20.0).unwrap();
    assert_eq!(lay, [(0.0, 4.0, 8.0), (8.0, 4.0, 4.0), (12.0, 12.0, 8.0)]);
    let out = restem::splice(
        &[ramp.clone(), dc.clone()],
        SR as f64,
        &lay,
        &[1.0, 1.0, 1.0],
        4,
    );
    assert_eq!(
        out[0].len(),
        20_000,
        "length is the pieces' sum: the grid does not drift"
    );
    // DC through every fade stays 1: the fades are complementary
    assert!(
        out[1].iter().all(|v| (v - 1.0).abs() < 1e-6),
        "a fade dips or bumps"
    );
    // away from the joins, every sample comes from where the edit says
    for (o, a) in [(100usize, 4100usize), (9000, 5000), (15000, 15000)] {
        assert_eq!(out[0][o], ramp[a], "output {o}");
    }
    // muted piece: silence between the fades
    let m = restem::splice(&[dc], SR as f64, &lay, &[1.0, 0.0, 1.0], 4);
    assert_eq!(m[0][10_000], 0.0);
    assert!(m[0][7_000] == 1.0 && m[0][13_000] == 1.0);
}

#[test]
fn dry_run_writes_stems_recipe_and_grid() {
    let d = fixture_dir("run");
    restem::write_wav(
        &d.join("part.wav"),
        &[vec![0.25; 5_000], vec![0.25; 5_000]],
        SR,
    )
    .unwrap();
    let o = restem::Opts {
        project: d.join("song.RPP"),
        edits: Some("intro=0-4; again=0-4 mute vocal; rest=4-end".into()),
        length: Some(28.0),
        out: d.join("out"),
        mix: restem::Mix {
            ducks: vec![restem::parse_duck("sub bass:3:6").unwrap()],
            adds: vec![
                restem::parse_add(&format!("{}:4.5", d.join("part.wav").display())).unwrap(),
            ],
            ..Default::default()
        },
        xfade_ms: 4.0,
        fps: 24.0,
        dry: true,
        chain: None,
        mute: vec![],
    };
    let r = restem::run(&o).unwrap();
    assert_eq!(r.length_s, 28.0);
    let (part, _) = restem::read_wav(&d.join("out/stems/add-part.wav")).unwrap();
    assert_eq!(
        part[0].len(),
        28_000,
        "an added part is fitted to the cut, not cut"
    );
    assert_eq!((part[0][4_999], part[0][5_000]), (0.25, 0.0));
    let (voc, sr) = restem::read_wav(&d.join("out/stems/001-vocal.wav")).unwrap();
    assert_eq!((sr, voc[0].len()), (SR, 28_000));
    assert_eq!(voc[0][12_000], 0.0, "vocal muted in the repeat");
    assert!(voc[0][4_000] > 0.0 && voc[0][20_000] > 0.0);
    let toml = std::fs::read_to_string(&r.toml).unwrap();
    let key_at = toml.find("name = \"003-track\"").unwrap();
    let sub_at = toml.find("name = \"002-sub-bass\"").unwrap();
    assert!(key_at < sub_at, "the key renders before the track it ducks");
    assert!(toml.contains("duck_from = \"003-track\"\nduck_db = 6.0"));
    assert!(toml.contains("plugin = \"limiter\""));
    let v: toml::Value = toml::from_str(&toml).unwrap();
    let tracks = v["track"].as_array().unwrap();
    assert_eq!(tracks.len(), 4);
    assert_eq!(
        tracks[3]["gain_db"].as_float(),
        Some(-8.0 + 4.5),
        "headroom plus the part's own gain"
    );
    // the grid: a bar every 2 s, a section per edit, a splice hit at each join
    let g = &r.grid;
    assert_eq!(g.length_bars, 14);
    assert_eq!(g.downbeats[..3], [0.0, 2.0, 4.0]);
    let secs: Vec<(&str, u32, f64)> = g
        .sections
        .iter()
        .map(|s| (s.id.as_str(), s.bar, s.t0))
        .collect();
    assert_eq!(
        secs,
        [("intro", 0, 0.0), ("again", 4, 8.0), ("rest", 8, 16.0)]
    );
    let hits: Vec<f64> = g.hits.iter().map(|h| h.t).collect();
    assert_eq!(hits, [8.0, 16.0]);
    let otio: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(d.join("out/grid.otio")).unwrap()).unwrap();
    assert_eq!(otio["OTIO_SCHEMA"], "Timeline.1");
    let grid: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(d.join("out/grid.json")).unwrap()).unwrap();
    assert_eq!(grid["sections"][1]["muted"][0], "001-vocal");
}

#[test]
fn a_length_the_edits_miss_fails_before_any_audio() {
    let d = fixture_dir("miss");
    let o = restem::Opts {
        project: d.join("song.RPP"),
        edits: Some("0-4; 4-end".into()),
        length: Some(30.0),
        out: d.join("out"),
        mix: restem::Mix::default(),
        xfade_ms: 4.0,
        fps: 24.0,
        dry: true,
        chain: None,
        mute: vec![],
    };
    let e = restem::run(&o)
        .err()
        .expect("20 s of edits for a 30 s target");
    assert!(e.to_string().contains("target"), "{e}");
    assert!(!d.join("out/stems").exists());
    let bad = restem::Opts {
        edits: Some("0-4 mute nobody".into()),
        length: None,
        ..o
    };
    assert!(restem::run(&bad).is_err());
}

#[test]
fn global_mute_makes_the_instrumental() {
    let d = fixture_dir("mute");
    let o = restem::Opts {
        project: d.join("song.RPP"),
        edits: Some("0-4; 4-end".into()),
        length: None,
        out: d.join("out"),
        mix: restem::Mix::default(),
        xfade_ms: 4.0,
        fps: 24.0,
        dry: true,
        chain: None,
        mute: vec!["vocal".into()],
    };
    restem::run(&o).unwrap();
    let (voc, _) = restem::read_wav(&d.join("out/stems/001-vocal.wav")).unwrap();
    assert!(voc[0].iter().all(|&v| v == 0.0));
    let (sub, _) = restem::read_wav(&d.join("out/stems/002-sub-bass.wav")).unwrap();
    assert_eq!(sub[0][10_000], 0.5);
}
