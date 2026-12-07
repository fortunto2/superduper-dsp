//! Film ↔ music: fit-music lands section changes on the film, fit-cuts snaps
//! cuts onto the music.
mod common;
use common::*;
use soundtrack::fit::{duck_speech, fit_cuts, fit_music};
use soundtrack::form::{Form, FormSection, Mark};
use soundtrack::grid::Grid;
use soundtrack::style;

fn film() -> Form {
    Form {
        length: 47.3,
        sections: vec![
            FormSection::new(0.0, 6.1, "card", "Opening"),
            FormSection::new(6.1, 21.7, "talk", "Interview"),
            FormSection::new(21.7, 38.4, "view", "Valley"),
            FormSection::new(38.4, 47.3, "card", "End"),
        ],
        cuts: vec![3.05, 13.9, 30.2],
        speech: vec![(7.0, 19.5)],
        marks: vec![Mark {
            name: "reveal".into(),
            t: 29.0,
            extra: Default::default(),
        }],
        ..Default::default()
    }
}

#[test]
fn fit_music_lands_every_section_change_within_a_beat() {
    let f = film();
    let (arr, rep) = fit_music(
        &f,
        &theme_dm(),
        &style::load("cinematic").unwrap(),
        110.0,
        seeds(),
    )
    .unwrap();
    let starts: Vec<f64> = (0..arr.sections.len())
        .map(|i| arr.tempo.beats_to_secs(arr.section_start_beats(i)))
        .collect();
    let targets: Vec<f64> = f
        .sections
        .iter()
        .skip(1)
        .map(|s| s.start)
        .chain(f.marks.iter().map(|m| m.t))
        .collect();
    for t in targets {
        let near = starts
            .iter()
            .map(|s| (s - t).abs())
            .fold(f64::INFINITY, f64::min);
        let beat = 60.0 / arr.tempo.bpm_at_beats(arr.tempo.secs_to_beats(t));
        assert!(
            near <= beat + 1e-9,
            "change at {t} s is {near:.3} s from the nearest section start (a beat is {beat:.3} s)"
        );
    }
    assert!((arr.length_secs() - f.length).abs() <= 60.0 / 100.0);
    for s in &rep.spans {
        assert!(
            s.deviation_pct.abs() <= 8.0 + 1e-9,
            "{} at {:.1} bpm",
            s.section,
            s.bpm
        );
    }
    // marks: one musical (on the beat) and one film (on the second)
    assert!(arr
        .markers
        .iter()
        .any(|m| m.id == "mark-reveal" && m.beat.is_some()));
    assert!(arr
        .markers
        .iter()
        .any(|m| m.id == "film-reveal" && m.secs == Some(29.0)));
    assert_eq!(rep.cuts.len(), 3);
}

#[test]
fn fit_music_ducks_speech() {
    let mut f = film();
    f.speech = vec![(23.0, 33.0)]; // a voice-over over the valley, which carries the melody
    let (arr, rep) = fit_music(
        &f,
        &theme_dm(),
        &style::load("pop").unwrap(),
        110.0,
        seeds(),
    )
    .unwrap();
    assert_eq!(rep.ducks.len(), 1);
    let all = arr.realise();
    let under = |n: &soundtrack::model::RNote| {
        let (a, b) = (
            arr.tempo.beats_to_secs(n.beat),
            arr.tempo.beats_to_secs(n.beat + n.dur),
        );
        a < 33.0 && b > 23.0
    };
    assert!(
        all.iter().any(|n| n.layer == "melody" && under(n)),
        "the test needs melody under the speech to start with"
    );
    let ducked = duck_speech(&arr, all);
    for n in ducked.iter().filter(|n| under(n)) {
        assert_ne!(
            n.layer, "melody",
            "melody plays under speech at beat {}",
            n.beat
        );
        assert!(n.vel <= 48);
    }
    assert!(
        ducked.iter().any(|n| under(n)),
        "the bed under speech must stay, quietly"
    );
}

#[test]
fn fit_cuts_snaps_a_near_cut_and_keeps_a_far_one_with_a_reason() {
    let arr = song(&theme_dm()); // 120 bpm, a bar is 2 s, phrases every 8 s
    let g = Grid::from_arrangement(&arr);
    let r = fit_cuts(&g, &[8.2, 13.0], 0.25);
    let near = &r.cuts[0];
    assert!(near.moved && (near.to - 8.0).abs() < 1e-9, "{near:?}");
    let far = &r.cuts[1];
    assert!(!far.moved && far.to == 13.0 && far.bar.is_none());
    assert!(far.reason.contains("tolerance"), "{}", far.reason);
    // section changes nobody cut on get a cut proposed
    assert!(!r.added.is_empty());
    let total: f64 = r.shots.iter().map(|s| s.to - s.from).sum();
    assert!((total - g.length_s).abs() < 1e-9);
}
