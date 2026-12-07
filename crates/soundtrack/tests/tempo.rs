//! Two clocks: beats_to_secs / secs_to_beats are inverse under every shape,
//! musical markers move with the tempo, film markers stay put.
use soundtrack::tempo::{fit_to_hits, HitTarget, Shape, TempoMap, TempoPoint};

fn mixed() -> TempoMap {
    let mut m = TempoMap::constant(120.0);
    m.set_sig(4, "7/8").unwrap();
    m.set_sig(8, "4/4").unwrap();
    m.ramp(2, 6, 150.0);
    m.points.push(TempoPoint {
        bar: 10,
        beat: 0.0,
        bpm: 100.0,
        shape: Shape::Curve,
        sig: None,
    });
    m.points.push(TempoPoint {
        bar: 14,
        beat: 0.0,
        bpm: 140.0,
        shape: Shape::Step,
        sig: None,
    });
    m.points.sort_by_key(|p| p.bar);
    m
}

#[test]
fn clocks_are_inverse_under_ramps_curves_and_odd_meters() {
    let m = mixed();
    for i in 0..400 {
        let q = i as f64 * 0.173;
        let t = m.beats_to_secs(q);
        assert!(
            (m.secs_to_beats(t) - q).abs() < 1e-9,
            "q {q} → t {t} → {}",
            m.secs_to_beats(t)
        );
    }
    // 7/8 bars are 3.5 quarter notes long.
    assert!((m.bar_to_beats(5) - m.bar_to_beats(4) - 3.5).abs() < 1e-12);
    let (bar, into) = m.beats_to_bar(m.bar_to_beats(6) + 1.0);
    assert_eq!(bar, 6);
    assert!((into - 1.0).abs() < 1e-9);
}

#[test]
fn a_linear_ramp_has_the_closed_form_duration() {
    let mut m = TempoMap::constant(100.0);
    m.ramp(0, 4, 140.0);
    // 16 quarter notes, tempo linear in time from 100 to 140: T = 120·Δq/(b0+b1).
    assert!(
        (m.bars_to_secs(4) - 120.0 * 16.0 / 240.0).abs() < 1e-9,
        "{}",
        m.bars_to_secs(4)
    );
}

#[test]
fn musical_markers_move_film_markers_stay() {
    let mut m = TempoMap::constant(120.0);
    let beat = 32.0;
    let film_t = 16.0;
    let before = m.beats_to_secs(beat);
    m.set_bpm(4, 96.0);
    let after = m.beats_to_secs(beat);
    assert!((before - 16.0).abs() < 1e-12);
    assert!(
        after > before + 1.0,
        "a beat-pinned marker moves later under a slower tempo"
    );
    // The film marker keeps its second; its beat is what moves.
    assert!(m.secs_to_beats(film_t) < beat);
}

#[test]
fn tempo_fits_three_hits_within_a_millisecond() {
    let hits = vec![
        HitTarget {
            name: "reveal".into(),
            beats: 16.0,
            t: 8.0,
        },
        HitTarget {
            name: "logo".into(),
            beats: 32.0,
            t: 15.8,
        },
        HitTarget {
            name: "end".into(),
            beats: 48.0,
            t: 23.5,
        },
    ];
    for ramps in [false, true] {
        let (m, res) = fit_to_hits(
            &TempoMap::constant(120.0),
            &hits,
            120.0,
            (60.0, 200.0),
            0.08,
            ramps,
        )
        .unwrap();
        for (h, r) in hits.iter().zip(&res) {
            assert!(
                (m.beats_to_secs(h.beats) - h.t).abs() < 1e-3,
                "{} ramps={ramps}",
                h.name
            );
            assert!(r.residual_ms.abs() < 1.0);
            assert!(r.deviation_pct.abs() <= 8.0 + 1e-9);
        }
        if ramps {
            assert!(
                m.points.iter().any(|p| p.shape == Shape::Linear),
                "ramps asked for and none used"
            );
        }
    }
}

#[test]
fn tempo_fit_refuses_beyond_eight_percent_with_a_reason() {
    let hits = vec![HitTarget {
        name: "reveal".into(),
        beats: 16.0,
        t: 6.0,
    }];
    let e = fit_to_hits(
        &TempoMap::constant(120.0),
        &hits,
        120.0,
        (40.0, 300.0),
        0.08,
        true,
    )
    .unwrap_err();
    assert!(e.contains("reveal"), "{e}");
}
