//! Layered generation: harmony → bass → melody → drums, a seed and a lock per layer.
mod common;
use common::*;
use soundtrack::commands::{apply, Command};
use soundtrack::model::valence;
use soundtrack::theory::parse_roman;

fn chord_pcs(arr: &soundtrack::model::Arrangement, beat: f64) -> [i32; 3] {
    let c = arr
        .chords_at()
        .into_iter()
        .rev()
        .find(|c| c.0 <= beat + 1e-9)
        .unwrap();
    parse_roman(&c.2).unwrap().pcs(&c.3)
}

#[test]
fn bass_plays_the_root_on_every_downbeat() {
    for th in [theme_dm(), theme_g()] {
        let arr = song(&th);
        let notes = arr.realise();
        let mut n = 0;
        for b in notes.iter().filter(|n| n.layer == "bass") {
            if (b.beat % 4.0).abs() < 1e-9 {
                let c = arr
                    .chords_at()
                    .into_iter()
                    .rev()
                    .find(|c| c.0 <= b.beat + 1e-9)
                    .unwrap();
                let root = parse_roman(&c.2).unwrap().root_pc(&c.3);
                assert_eq!(
                    b.pitch.rem_euclid(12),
                    root,
                    "bass at beat {} is not the root of {}",
                    b.beat,
                    c.2
                );
                n += 1;
            }
        }
        assert!(n as u32 >= arr.total_bars());
    }
}

#[test]
fn melody_puts_chord_tones_on_strong_beats() {
    for th in [theme_dm(), theme_g()] {
        let arr = song(&th);
        let strong: Vec<_> = arr
            .realise()
            .into_iter()
            .filter(|n| n.layer == "melody" && soundtrack::generate::is_strong(n.beat % 4.0))
            .collect();
        let hit = strong
            .iter()
            .filter(|n| chord_pcs(&arr, n.beat).contains(&n.pitch.rem_euclid(12)))
            .count();
        assert!(
            hit as f64 >= 0.8 * strong.len() as f64,
            "{}: {hit}/{}",
            th.name,
            strong.len()
        );
    }
}

#[test]
fn regenerating_the_melody_leaves_harmony_and_bass_byte_identical() {
    let mut arr = song(&theme_dm());
    let layer_json = |a: &soundtrack::model::Arrangement, l: &str| {
        serde_json::to_string(
            &a.patterns
                .values()
                .filter(|p| p.layer == l)
                .collect::<Vec<_>>(),
        )
        .unwrap()
    };
    let (h, b, m) = (
        layer_json(&arr, "harmony"),
        layer_json(&arr, "bass"),
        layer_json(&arr, "melody"),
    );
    apply(
        &mut arr,
        &Command::RegenLayer {
            layer: "melody".into(),
            seed: Some(77),
        },
    )
    .unwrap();
    assert_eq!(h, layer_json(&arr, "harmony"));
    assert_eq!(b, layer_json(&arr, "bass"));
    assert_ne!(m, layer_json(&arr, "melody"));
    assert_eq!(arr.seeds.melody, 77);
}

#[test]
fn regen_skips_locked_patterns() {
    let mut arr = song(&theme_g());
    let locked = arr
        .patterns
        .values()
        .find(|p| p.layer == "melody")
        .unwrap()
        .id
        .clone();
    let before = serde_json::to_string(&arr.patterns[&locked]).unwrap();
    apply(
        &mut arr,
        &Command::Lock {
            pattern: locked.clone(),
        },
    )
    .unwrap();
    apply(
        &mut arr,
        &Command::RegenLayer {
            layer: "melody".into(),
            seed: Some(5),
        },
    )
    .unwrap();
    let mut after = arr.patterns[&locked].clone();
    assert!(after.lock);
    after.lock = false;
    assert_eq!(before, serde_json::to_string(&after).unwrap());
    let others_changed = arr
        .patterns
        .values()
        .any(|p| p.layer == "melody" && p.id != locked);
    assert!(others_changed);
}

#[test]
fn a_key_change_moves_every_layer_by_the_same_interval() {
    let mut arr = song(&theme_dm());
    let before = arr.realise();
    apply(
        &mut arr,
        &Command::SetKey {
            tonic: "F".into(),
            mode: None,
        },
    )
    .unwrap();
    let after = arr.realise();
    assert_eq!(before.len(), after.len());
    for (a, b) in before.iter().zip(&after) {
        let want = if a.layer == "drums" { 0 } else { 3 };
        assert_eq!(b.pitch - a.pitch, want, "{} at {}", a.layer, a.beat);
        assert_eq!(
            (a.beat, a.dur.to_bits(), a.vel),
            (b.beat, b.dur.to_bits(), b.vel)
        );
    }
}

#[test]
fn drums_fill_before_every_section_change() {
    let arr = song(&theme_dm());
    let notes = arr.realise();
    let starts = arr.section_bars();
    let mut checked = 0;
    for i in 0..arr.sections.len() - 1 {
        let last_bar = arr.tempo.bar_to_beats(starts[i + 1] - 1);
        let bar_before = arr.tempo.bar_to_beats(starts[i + 1].saturating_sub(2));
        let count = |b0: f64| {
            notes
                .iter()
                .filter(|n| n.layer == "drums" && n.beat >= b0 - 1e-9 && n.beat < b0 + 4.0 - 1e-9)
                .count()
        };
        if arr.sections[i].bars >= 2 && arr.sections[i].lanes.contains_key("drums") {
            checked += 1;
            assert!(
                count(last_bar) > count(bar_before),
                "no fill before {}",
                arr.sections[i + 1].id
            );
        }
    }
    assert!(checked >= 3);
}

#[test]
fn darken_lowers_valence_and_keeps_rhythm() {
    let mut arr = song(&theme_g());
    let src = arr
        .patterns
        .values()
        .find(|p| p.layer == "melody")
        .unwrap()
        .clone();
    apply(
        &mut arr,
        &Command::DerivePattern {
            source: src.id.clone(),
            transform: "darken".into(),
            new_id: "dark".into(),
        },
    )
    .unwrap();
    let d = &arr.patterns["dark"];
    let key = arr.key.clone();
    assert!(valence(&d.notes, &key) < valence(&src.notes, &key));
    let rhythm = |ns: &[soundtrack::model::PNote]| {
        ns.iter()
            .map(|n| (n.beat.to_bits(), n.dur.to_bits()))
            .collect::<Vec<_>>()
    };
    assert_eq!(rhythm(&d.notes), rhythm(&src.notes));
}

#[test]
fn a_pooled_pattern_edit_reaches_every_use() {
    let mut arr = song(&theme_dm());
    let pid = arr
        .sections
        .iter()
        .find(|s| s.role == "chorus")
        .unwrap()
        .lanes["melody"][0]
        .pattern
        .clone();
    let uses = arr
        .sections
        .iter()
        .filter(|s| {
            s.lanes
                .get("melody")
                .is_some_and(|l| l.iter().any(|c| c.pattern == pid))
        })
        .count();
    assert!(
        uses >= 2,
        "chorus melody should be pooled across both choruses"
    );
    let mut notes = arr.patterns[&pid].notes.clone();
    notes[0].deg += 1;
    apply(
        &mut arr,
        &Command::SetPatternNotes {
            id: pid.clone(),
            notes,
        },
    )
    .unwrap();
    let starts: Vec<f64> = arr
        .sections
        .iter()
        .enumerate()
        .filter(|(_, s)| s.role == "chorus")
        .map(|(i, _)| arr.section_start_beats(i))
        .collect();
    let real = arr.realise();
    let first: Vec<i32> = starts
        .iter()
        .map(|s| {
            real.iter()
                .find(|n| n.layer == "melody" && (n.beat - s).abs() < 1e-9)
                .unwrap()
                .pitch
        })
        .collect();
    assert!(first.windows(2).all(|w| w[0] == w[1]));
}

#[test]
fn a_three_bar_pattern_repeated_four_times_fills_only_bars_ten_to_twelve() {
    use soundtrack::model::{Clip, Origin, PNote, Pattern, Variation};
    let mut arr =
        soundtrack::model::Arrangement::new("t", soundtrack::theory::Key::new("C", "major"), 120.0);
    let mut s: soundtrack::model::Section = serde_json::from_value(
        serde_json::json!({"id": "a", "role": "verse", "bars": 12, "energy": 0.6}),
    )
    .unwrap();
    let mut p = Pattern::new("beat", "drums", 3, Origin::Hand);
    for b in 0..12 {
        p.notes.push(PNote {
            beat: b as f64,
            dur: 0.25,
            deg: 0,
            acc: 0,
            vel: 90,
            gm: Some(36),
        });
    }
    arr.patterns.insert("beat".into(), p);
    let mut c = Clip::of("beat", 4);
    c.variation = Some(Variation {
        every: 4,
        transform: "fill".into(),
    });
    s.lanes.insert("drums".into(), vec![c]);
    arr.sections.push(s);
    let real = arr.realise();
    let per_bar = |bar: usize| {
        real.iter()
            .filter(|n| n.beat >= bar as f64 * 4.0 && n.beat < bar as f64 * 4.0 + 4.0)
            .count()
    };
    for bar in 0..9 {
        assert_eq!(per_bar(bar), 4, "bar {} changed", bar + 1);
    }
    assert!(
        (9..12).map(per_bar).sum::<usize>() > 12,
        "bars 10-12 carry no fill"
    );
}
