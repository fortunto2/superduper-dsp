//! Arc → arrangement → grid → plan: the music first, the cuts from it.
mod common;
use common::*;
use soundtrack::arc::{Arc, STOCK};
use soundtrack::commands::{apply, Command};
use soundtrack::grid::Grid;
use soundtrack::plan::{rederive, Plan};

#[test]
fn every_stock_template_realises_at_every_length_target() {
    for (id, _) in STOCK {
        let arc = Arc::load(id).unwrap();
        assert!(!arc.length_targets.is_empty(), "{id} has no length targets");
        for &secs in &arc.length_targets {
            let arr = realise(id, secs, &theme_dm());
            assert!(
                (arr.length_secs() - secs).abs() < 1e-6,
                "{id} @ {secs}: lasts {}",
                arr.length_secs()
            );
            let g = Grid::from_arrangement(&arr);
            let p = Plan::from_grid(&g, None);
            let starts = arr.section_bars();
            for b in &starts {
                assert!(
                    p.boundaries().contains(b),
                    "{id} @ {secs}: section change at bar {b} is not a slot boundary"
                );
            }
            for h in g.hits.iter().filter(|h| h.beat.abs() < 1e-9) {
                assert!(
                    p.boundaries().contains(&h.bar),
                    "{id} @ {secs}: hit {} at bar {} inside a slot",
                    h.name,
                    h.bar
                );
            }
            assert!((p.slots.last().unwrap().t1 - secs).abs() < 1e-6);
        }
    }
}

#[test]
fn two_themes_on_one_template_give_the_same_slot_plan() {
    let strip = |p: &Plan| {
        p.slots
            .iter()
            .map(|s| (s.id.clone(), s.bar, s.bars, s.kind.clone(), s.hit))
            .collect::<Vec<_>>()
    };
    for (id, _) in STOCK {
        let a = Plan::from_grid(
            &Grid::from_arrangement(&realise(
                id,
                30.0_f64.min(Arc::load(id).unwrap().length_targets[0]),
                &theme_dm(),
            )),
            None,
        );
        let b = Plan::from_grid(
            &Grid::from_arrangement(&realise(
                id,
                30.0_f64.min(Arc::load(id).unwrap().length_targets[0]),
                &theme_g(),
            )),
            None,
        );
        assert_eq!(strip(&a), strip(&b), "{id}");
    }
}

#[test]
fn a_sketch_grid_equals_the_arrangement() {
    let arr = song(&theme_dm());
    let g = Grid::from_arrangement(&arr);
    assert_eq!(g.length_bars, arr.total_bars());
    assert!((g.length_s - arr.length_secs()).abs() < 1e-9);
    assert_eq!(g.sections.len(), arr.sections.len());
    let starts = arr.section_bars();
    for (i, (gs, s)) in g.sections.iter().zip(&arr.sections).enumerate() {
        assert_eq!(
            (gs.id.as_str(), gs.role.as_str(), gs.bar, gs.bars),
            (s.id.as_str(), s.role.as_str(), starts[i], s.bars)
        );
        assert!((gs.t0 - arr.tempo.bars_to_secs(starts[i])).abs() < 1e-9);
    }
    assert_eq!(
        g.bars.len() as u32,
        arr.total_bars() + 1,
        "every downbeat plus the end"
    );
    for b in &g.bars {
        assert!((b.t - arr.tempo.bars_to_secs(b.bar)).abs() < 1e-9);
    }
    // the grid's chords are the arrangement's chords
    let chords: Vec<(f64, String)> = arr
        .chords_at()
        .into_iter()
        .map(|c| (arr.tempo.beats_to_secs(c.0), c.2))
        .collect();
    let gchords: Vec<(f64, String)> = g
        .sections
        .iter()
        .flat_map(|s| {
            s.chords.iter().map(|c| {
                (
                    g.tempo.beats_to_secs(g.tempo.bar_to_beats(c.bar) + c.beat),
                    c.degree.clone(),
                )
            })
        })
        .collect();
    assert_eq!(chords.len(), gchords.len());
    for (a, b) in chords.iter().zip(&gchords) {
        assert!((a.0 - b.0).abs() < 1e-9 && a.1 == b.1, "{a:?} vs {b:?}");
    }
}

#[test]
fn doubling_a_chorus_keeps_the_old_slot_ids() {
    let mut arr = song(&theme_dm());
    let old = Plan::from_grid(&Grid::from_arrangement(&arr), None);
    let chorus = arr
        .sections
        .iter()
        .find(|s| s.role == "chorus")
        .unwrap()
        .id
        .clone();
    apply(
        &mut arr,
        &Command::DuplicateSection {
            id: chorus.clone(),
            new_id: format!("{chorus}-x2"),
        },
    )
    .unwrap();
    let (new, r) = rederive(&old, Plan::from_grid(&Grid::from_arrangement(&arr), None));
    assert!(r.removed.is_empty(), "{:?}", r.removed);
    for s in &old.slots {
        assert!(new.slots.iter().any(|n| n.id == s.id), "lost {}", s.id);
    }
    assert!(
        r.added
            .iter()
            .all(|id| id.starts_with(&format!("{chorus}-x2."))),
        "{:?}",
        r.added
    );
    assert!(!r.added.is_empty());
}

#[test]
fn a_tempo_change_moves_times_and_keeps_ids_and_order() {
    let mut arr = song(&theme_dm());
    let mut old = Plan::from_grid(&Grid::from_arrangement(&arr), None);
    old.slots[3].shot = Some("shot-0042".into());
    apply(
        &mut arr,
        &Command::SetBpm {
            bar: 12,
            bpm: 100.0,
        },
    )
    .unwrap();
    let (new, r) = rederive(&old, Plan::from_grid(&Grid::from_arrangement(&arr), None));
    let ids = |p: &Plan| p.slots.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&old), ids(&new));
    assert_eq!(new.slots[3].shot.as_deref(), Some("shot-0042"));
    assert!(!r.moved.is_empty() && r.added.is_empty() && r.removed.is_empty());
    for (o, n) in old.slots.iter().zip(&new.slots) {
        if o.bar + o.bars <= 12 {
            assert!(
                (o.t1 - n.t1).abs() < 1e-9,
                "{} before the change moved",
                o.id
            );
        } else {
            assert!(n.t1 > o.t1 + 1e-6, "{} after the change did not move", o.id);
        }
    }
}

#[test]
fn shots_reshape_the_plan_and_keep_section_boundaries() {
    let arr = realise("ad-30", 30.0, &theme_dm());
    let g = Grid::from_arrangement(&arr);
    for n in [8, 12, 20] {
        let p = Plan::from_grid(&g, Some(n));
        for b in arr.section_bars() {
            assert!(
                p.boundaries().contains(&b),
                "{n} shots: lost section boundary {b}"
            );
        }
        assert!(p.slots.len() as u32 >= n.min(arr.sections.len() as u32));
    }
}

#[test]
fn an_arc_from_a_script() {
    let d = tmp("script");
    let md = d.join("script.md");
    std::fs::write(&md, "# Spot\n\n## Hook (3s)\nA hand opens.\n\n## Problem (8s)\nRain.\n\n## Reveal (10s)\nThe bottle.\n\n## CTA (4s)\nLogo.\n").unwrap();
    let a = Arc::from_script(&md, 120.0).unwrap();
    assert_eq!(
        a.sections
            .iter()
            .map(|s| s.role.as_str())
            .collect::<Vec<_>>(),
        ["hook", "problem", "reveal", "cta"]
    );
    assert!(a.sections.iter().all(|s| s.bars >= 1));
    let js = d.join("script.json");
    std::fs::write(&js, r#"{"beats":[{"role":"hook","seconds":2,"text":"x"},{"role":"reveal","seconds":8,"energy":0.9},{"role":"cta","seconds":4}]}"#).unwrap();
    let b = Arc::from_script(&js, 120.0).unwrap();
    assert_eq!(b.sections.len(), 3);
    assert_eq!(b.sections[1].energy, 0.9);
    assert_eq!(b.sections[1].bars, 4); // 8 s at 120 bpm
}
