//! Granular feedback must stay bounded (review 2026-12-02): with Spray 0,
//! Jitter 0 and dense long grains the coherent loop gain passed 1 and the
//! capture ring ran away to Inf/NaN.
use superduper_synth_core::granular::{GrainParams, GranularCloud};

#[test]
fn dense_coherent_feedback_stays_finite_and_bounded() {
    let sr = 48_000.0;
    let mut g = GranularCloud::new(sr);
    let p = GrainParams {
        density: 200.0,
        size_ms: 200.0,
        spray: 0.0,
        jitter_semi: 0.0,
        spread: 0.0,
        position: 0.01,
        feedback: 0.95,
        mix: 1.0,
        ..GrainParams::default()
    };
    let block = 512;
    let mut peak = 0.0f32;
    let mut t = 0usize;
    for _ in 0..(sr as usize * 20 / block) {
        let inp: Vec<f32> = (0..block)
            .map(|k| 0.5 * (2.0 * std::f32::consts::PI * 110.0 * (t + k) as f32 / sr).sin())
            .collect();
        t += block;
        let mut ol = vec![0.0f32; block];
        let mut or = vec![0.0f32; block];
        g.process(&inp, &inp, &mut ol, &mut or, &p);
        for s in ol.iter().chain(or.iter()) {
            assert!(s.is_finite(), "non-finite output at t={t}");
            peak = peak.max(s.abs());
        }
    }
    assert!(peak < 20.0, "feedback ran away: peak {peak}");
}
