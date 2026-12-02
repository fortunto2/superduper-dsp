//! Mono Below side high-pass: no frozen stage on a slope switch, no NaN
//! latch (review 2026-12-02, midside lib.rs:261/264, minor, verified here).

use crate::bass_mono_step;
use superduper_synth_core::dsp_blocks::Biquad;

fn pair(sr: f32, hz: f32) -> (Biquad, Biquad) {
    let mut a = Biquad::default();
    let mut b = Biquad::default();
    a.set_hpf(sr, hz, core::f32::consts::FRAC_1_SQRT_2);
    b.set_hpf(sr, hz, core::f32::consts::FRAC_1_SQRT_2);
    (a, b)
}

fn bass(i: usize) -> f32 {
    0.5 * (i as f32 * core::f32::consts::TAU * 60.0 / 48_000.0).sin()
}

#[test]
fn switching_to_24_db_matches_a_chain_that_was_24_db_all_along() {
    let (mut a1, mut a2) = pair(48_000.0, 120.0);
    let (mut b1, mut b2) = pair(48_000.0, 120.0);
    for i in 0..48_000 {
        let _ = bass_mono_step(&mut a1, &mut a2, bass(i), true);
        let _ = bass_mono_step(&mut b1, &mut b2, bass(i), false);
    }
    for i in 48_000..49_000 {
        let ya = bass_mono_step(&mut a1, &mut a2, bass(i), true);
        let yb = bass_mono_step(&mut b1, &mut b2, bass(i), true);
        assert_eq!(ya, yb, "sample {i}: the second stage resumed from stale state");
    }
}

#[test]
fn one_nan_does_not_poison_the_filter() {
    let (mut h1, mut h2) = pair(48_000.0, 120.0);
    for i in 0..1000 {
        let _ = bass_mono_step(&mut h1, &mut h2, bass(i), true);
    }
    let y = bass_mono_step(&mut h1, &mut h2, f32::NAN, true);
    assert!(y.is_finite());
    let _ = bass_mono_step(&mut h1, &mut h2, f32::INFINITY, true);
    for i in 0..1000 {
        let y = bass_mono_step(&mut h1, &mut h2, bass(i), true);
        assert!(y.is_finite(), "sample {i} after the glitch is {y}");
    }
}
