use std::collections::BTreeSet;

use soundtrack::generate::{self, Theme};
use soundtrack::grooves::{self as gr, Groove, Hit};
use soundtrack::style;

fn g(id: &str) -> &'static Groove {
    gr::by_id(id).unwrap_or_else(|| panic!("no groove {id}"))
}

fn cells(gv: &Groove) -> usize {
    gv.parts
        .values()
        .map(|p| p.p.iter().filter(|x| **x > 0.0).count())
        .sum()
}

fn text(v: &[bool]) -> String {
    v.iter().map(|b| if *b { 'x' } else { '.' }).collect()
}

#[test]
fn it_loads_the_library_with_unique_ids_and_valid_grids() {
    let lib = gr::library();
    assert!(lib.len() >= 25, "{} grooves", lib.len());
    let ids: BTreeSet<&str> = gr::all().map(|g| g.id.as_str()).collect();
    assert_eq!(ids.len(), gr::all().count(), "ids are unique");
    for gv in gr::all() {
        gv.validate().unwrap();
        assert!(!gv.parts.is_empty(), "{} has no parts", gv.id);
        assert!(!gv.tags.genre.is_empty(), "{} has no genre", gv.id);
    }
    assert!(gr::library().iter().all(|g| !g.id.starts_with("gmd:")));
    assert!(gr::statistical().iter().all(|g| g.id.starts_with("gmd:")));
    assert!(
        gr::statistical().len() >= 20,
        "the dataset statistics are shipped"
    );
}

#[test]
fn it_parses_step_strings() {
    let v = gr::parse_steps("X.x | o?g9").unwrap();
    assert_eq!(v.len(), 7);
    assert_eq!(v[0], (1.0, 1.0));
    assert_eq!(v[1], (0.0, 0.0));
    assert_eq!(v[5], (0.6, 0.3));
    assert_eq!(v[6], (1.0, 1.0));
    assert!(gr::parse_steps("x!x").is_err());
    assert_eq!(gr::meter_beats("6/8"), Some(3.0));
    assert_eq!(gr::meter_beats("12/8"), Some(6.0));
    assert_eq!(gr::meter_beats("nope"), None);
}

#[test]
fn it_realises_the_same_hits_for_the_same_seed() {
    let gv = g("breakbeat");
    let a = gr::realise(gv, 4, 7, 0.5);
    assert_eq!(a, gr::realise(gv, 4, 7, 0.5));
    assert_ne!(a, gr::realise(gv, 4, 8, 0.5), "a seed changes the ghosts");
    assert!(a.windows(2).all(|w| w[0].beat <= w[1].beat));
    assert!(a
        .iter()
        .all(|h| (0.0..16.0).contains(&h.beat) && h.vel >= 1));
}

#[test]
fn it_follows_the_density_knob() {
    for gv in gr::library() {
        assert!(gr::realise(gv, 2, 3, 0.0).is_empty(), "{} at 0", gv.id);
        let full = gr::realise(gv, 2, 3, 1.0);
        assert_eq!(full.len(), cells(gv) * 2 / gv.bars, "{} at 1", gv.id);
        let counts: Vec<usize> = [0.1, 0.3, 0.5, 0.7, 0.9]
            .iter()
            .map(|d| gr::realise(gv, 4, 5, *d).len())
            .collect();
        assert!(
            counts.windows(2).all(|w| w[0] <= w[1]),
            "{}: {counts:?}",
            gv.id
        );
    }
    // the numbers as written: certain hits always play at 0.5
    let kicks = gr::realise(g("house-four-floor"), 1, 1, 0.5)
        .iter()
        .filter(|h| h.part == "kick")
        .count();
    assert_eq!(kicks, 4);
}

#[test]
fn it_keeps_the_backbone_when_thinned() {
    let h = gr::realise(g("breakbeat"), 8, 2, 0.3);
    let ghosts = gr::realise(g("breakbeat"), 8, 2, 0.5);
    assert!(h.iter().any(|h| h.part == "kick"));
    assert!(h.len() < ghosts.len());
}

#[test]
fn it_mixes_from_one_groove_to_the_other() {
    let (a, b) = (g("house-four-floor"), g("breakbeat"));
    let m0 = gr::mix(a, b, 0.0).unwrap();
    let m1 = gr::mix(a, b, 1.0).unwrap();
    for (name, p) in &a.parts {
        assert_eq!(&m0.parts[name], p, "t=0 keeps {name}");
    }
    for (name, p) in &b.parts {
        assert_eq!(&m1.parts[name], p, "t=1 gives {name}");
    }
    assert_eq!(m0.swing, a.swing);
    let half = gr::mix(a, b, 0.5).unwrap();
    assert_eq!(half.parts["kick"].p[0], 1.0);
    assert!(
        (half.parts["snare"].p[4] - 0.5).abs() < 1e-9,
        "a part only one has fades in"
    );
    assert_eq!(half.parts["clap"].p[4], 0.5);
    half.validate().unwrap();
}

#[test]
fn it_mixes_across_grids_and_refuses_across_meters() {
    let m = gr::mix(g("house-four-floor"), g("shuffle"), 0.5).unwrap();
    assert_eq!((m.steps, m.bars), (48, 1));
    m.validate().unwrap();
    // 16 steps sit on every third step of the 48-step grid
    assert_eq!(m.parts["kick"].p[3], 0.0);
    assert_eq!(m.parts["kick"].p[0], 1.0);
    assert!(gr::mix(g("house-four-floor"), g("waltz"), 0.5).is_err());
    let two = gr::mix(g("rock-8th"), g("backbeat-two-bar"), 0.5).unwrap();
    assert_eq!(two.bars, 2);
}

#[test]
fn it_bakes_the_swing_when_the_grids_differ() {
    let m = gr::mix(g("boom-bap"), g("shuffle"), 0.0).unwrap();
    assert_eq!(m.swing, 0.0);
    // boom-bap hat on step 1 (swing 0.18 of a 16th) lands at 0.18 * 3 steps of the 48 grid
    let t = m.parts["hat"].t[3];
    assert!((t - 0.54).abs() < 1e-9, "{t}");
}

#[test]
fn it_makes_euclidean_rhythms() {
    assert_eq!(text(&gr::euclid(3, 8, 0)), "x..x..x.");
    assert_eq!(text(&gr::euclid(4, 16, 0)), "x...x...x...x...");
    assert_eq!(text(&gr::euclid(3, 8, 1)), ".x..x..x");
    assert_eq!(gr::euclid(5, 8, 0).iter().filter(|b| **b).count(), 5);
    assert_eq!(text(&gr::euclid(0, 4, 0)), "....");
    assert_eq!(text(&gr::euclid(9, 4, 0)), "xxxx");
    let p = gr::euclid_part(3, 8, 0, 16, 0.8);
    assert_eq!(
        p.p.iter().filter(|x| **x > 0.0).count(),
        6,
        "looped over 16 steps"
    );
    assert_eq!(p.v[3], 0.8);
}

#[test]
fn it_takes_one_part_from_another_groove() {
    let mut base = g("house-four-floor").clone();
    base.id = "base".into();
    let m = gr::with_part(&base, g("techno-minimal"), "hat").unwrap();
    assert_eq!(m.parts["hat"], g("techno-minimal").parts["hat"]);
    assert_eq!(m.parts["kick"], base.parts["kick"]);
    assert!(gr::with_part(&base, g("techno-minimal"), "ride").is_err());
    let both = gr::layer(g("house-four-floor"), g("dembow")).unwrap();
    assert!(both.parts.contains_key("snare") && both.parts.contains_key("open"));
    assert_eq!(
        both.parts["hat"].p,
        g("dembow").parts["hat"]
            .p
            .iter()
            .zip(&g("house-four-floor").parts["hat"].p)
            .map(|(a, b)| a.max(*b))
            .collect::<Vec<_>>()
    );
}

fn sixteenths(part: &str) -> Vec<Hit> {
    (0..16)
        .map(|i| Hit {
            beat: i as f64 * 0.25,
            part: part.into(),
            vel: 80,
        })
        .collect()
}

#[test]
fn it_moves_off_steps_by_the_feels_swing() {
    let feel = g("two-step-garage"); // swing 0.25 of a sixteenth
    let out = gr::apply_feel(&sixteenths("hat"), feel);
    assert_eq!(out.len(), 16);
    for (i, h) in out.iter().enumerate() {
        let want = i as f64 * 0.25 + if i % 2 == 1 { 0.25 * 0.25 } else { 0.0 };
        assert!(
            (h.beat - want).abs() < 1e-9,
            "step {i}: {} vs {want}",
            h.beat
        );
    }
    // a straight feel puts everything back on the grid
    let straight = gr::apply_feel(&out, g("rock-8th"));
    for (i, h) in straight.iter().enumerate() {
        assert!((h.beat - i as f64 * 0.25).abs() < 1e-9);
    }
}

#[test]
fn it_lays_the_feels_microtiming_and_accents_over_hits() {
    let late = gr::apply_feel(
        &[Hit {
            beat: 1.0,
            part: "snare".into(),
            vel: 90,
        }],
        g("boom-bap"),
    );
    assert!(
        (late[0].beat - (1.0 + 0.12 * 0.25)).abs() < 1e-9,
        "{}",
        late[0].beat
    );
    // funk's hat accents: step 0 is louder than step 1
    let out = gr::apply_feel(&sixteenths("hat")[..2], g("funk-sixteenth"));
    assert!(out[0].vel > out[1].vel);
    // a roll off the grid is left alone
    let roll = Hit {
        beat: 0.125,
        part: "hat".into(),
        vel: 70,
    };
    assert_eq!(
        gr::apply_feel(std::slice::from_ref(&roll), g("boom-bap"))[0],
        roll
    );
}

#[test]
fn it_ends_a_fill_bar_in_a_snare_roll() {
    let hits = gr::realise_filled(g("rock-8th"), 4, 1, 0.5, 4);
    let last: Vec<&Hit> = hits.iter().filter(|h| h.beat >= 15.0).collect();
    assert!(
        last.len() >= 2 && last.iter().all(|h| h.part == "snare"),
        "{last:?}"
    );
    assert!(
        hits.iter()
            .any(|h| h.beat >= 2.0 && h.beat < 3.0 && h.part == "kick"),
        "other bars play on"
    );
    let no = gr::realise_filled(g("rock-8th"), 4, 1, 0.5, 0);
    assert_eq!(no, gr::realise(g("rock-8th"), 4, 1, 0.5));
}

#[test]
fn it_loops_a_short_groove_and_reads_a_two_bar_one() {
    let two = gr::realise(g("backbeat-two-bar"), 2, 1, 1.0);
    let k: Vec<f64> = two
        .iter()
        .filter(|h| h.part == "kick")
        .map(|h| h.beat)
        .collect();
    assert_eq!(k, vec![0.0, 2.0, 2.5, 4.0, 5.5, 6.0, 6.5, 7.25]);
    let looped = gr::realise(g("rock-8th"), 3, 1, 1.0);
    let k: Vec<f64> = looped
        .iter()
        .filter(|h| h.part == "kick")
        .map(|h| h.beat)
        .collect();
    assert_eq!(k, vec![0.0, 2.0, 2.5, 4.0, 6.0, 6.5, 8.0, 10.0, 10.5]);
}

#[test]
fn it_prints_a_grid_and_lists_by_tag() {
    let s = gr::ascii(g("techno-drive"));
    assert!(s.contains("kick X... X... X... X..."), "{s}");
    assert!(gr::by_tag("techno").len() >= 2);
    assert!(gr::by_tag("low").iter().all(|g| g.tags.energy == "low"));
    assert!(gr::by_tag("nothing-like-this").is_empty());
}

// ------------------------------------------------------------ in a style

fn style_with(drums: &str) -> style::Style {
    let base = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/styles/techno-drive.toml"
    ))
    .unwrap();
    let cut = base.find("[drums.low]").unwrap();
    let end = base.find("[textures]").unwrap();
    let text = format!("{}{}\n{}", &base[..cut], drums, &base[end..]);
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("groove-style-{}.toml", drums.len()));
    std::fs::write(&path, text).unwrap();
    style::load(path.to_str().unwrap()).unwrap()
}

fn beats(p: &soundtrack::model::Pattern, gm: u8) -> Vec<f64> {
    p.notes
        .iter()
        .filter(|n| n.gm == Some(gm))
        .map(|n| n.beat)
        .collect()
}

#[test]
fn it_renders_drums_from_a_styles_groove() {
    let st = style_with("[drums.high]\ngroove = \"techno-drive\"\n");
    let p = generate::drums("d", 0.9, &st, 1);
    assert_eq!(beats(&p, 36), vec![0.0, 1.0, 2.0, 3.0]);
    assert!(!beats(&p, 46).is_empty(), "open hat");
    assert_eq!(p.bars, 1);
    assert_eq!(
        p,
        generate::drums("d", 0.9, &st, 1),
        "same seed, same pattern"
    );
    let thin = style_with("[drums.high]\ngroove = \"breakbeat\"\ndensity = 0.0\n");
    assert!(generate::drums("d", 0.9, &thin, 1).notes.is_empty());
    let morph = style_with(
        "[drums.high]\ngroove = \"techno-drive\"\nmix = { with = \"breakbeat\", t = 1.0 }\n",
    );
    assert!(
        !beats(&generate::drums("d", 0.9, &morph, 1), 38).is_empty(),
        "snare from the breakbeat"
    );
    let felt = style_with(
        "[drums.high]\ngroove = \"two-step-garage\"\ndensity = 1.0\nfeel = \"boom-bap\"\n",
    );
    assert!(!generate::drums("d", 0.9, &felt, 1).notes.is_empty());
}

#[test]
fn it_adds_a_groove_to_explicit_parts_and_leaves_old_styles_alone() {
    let st = style::load("techno-drive").unwrap();
    let p = generate::drums("d", 0.9, &st, 1);
    assert_eq!(beats(&p, 36), vec![0.0, 1.0, 2.0, 3.0]);
    assert_eq!(beats(&p, 39), vec![1.0, 3.0]);
    assert_eq!(beats(&p, 42).len(), 12);
    assert_eq!(beats(&p, 46), vec![0.5, 1.5, 2.5, 3.5]);
    let both = style_with("[drums.high]\nkick = [0.0]\ngroove = \"dembow\"\n");
    assert!(beats(&generate::drums("d", 0.9, &both, 1), 36).len() > 1);
}

#[test]
fn it_refuses_a_style_naming_a_missing_groove() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let base = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/styles/techno-drive.toml"
    ))
    .unwrap();
    let bad = base.replace("[drums.low]", "[drums.low]\ngroove = \"no-such-groove\"");
    let path = dir.join("groove-bad.toml");
    std::fs::write(&path, bad).unwrap();
    let err = style::load(path.to_str().unwrap()).unwrap_err().to_string();
    assert!(
        err.contains("no-such-groove") && err.contains("drums.low"),
        "{err}"
    );
}

#[test]
fn it_lets_a_theme_pick_the_groove() {
    let st = style::load("techno-drive").unwrap();
    let p = generate::drums_with("d", 0.9, &st, 1, Some("dembow"));
    assert_eq!(
        beats(&p, 38).len(),
        4,
        "the dembow snare, not the style's clap"
    );
    assert!(beats(&p, 39).is_empty());
    let unknown = generate::drums_with("d", 0.9, &st, 1, Some("nope"));
    assert_eq!(
        unknown,
        generate::drums("d", 0.9, &st, 1),
        "an unknown id falls back to the style"
    );
    let t = Theme::from_value(&serde_json::json!({"name": "t", "key": "C", "groove": "dembow"}))
        .unwrap();
    assert_eq!(t.groove.as_deref(), Some("dembow"));
    assert!(
        Theme::from_value(&serde_json::json!({"name": "t", "key": "C", "groove": "nope"})).is_err()
    );
}
