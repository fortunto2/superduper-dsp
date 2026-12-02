//! Regression tests for the 2026-12-02 review findings.

use super::*;

const SR: f32 = 48_000.0;

/// One NaN / Inf input sample used to latch the DC blockers and fb_* — the
/// output stayed NaN until deactivate, even at Feedback 0.
#[test]
fn non_finite_input_does_not_latch() {
    let shared = PluginShared::new();
    let mut p = PluginAudioProcessor::new(&shared, SR);
    let n = 9600;
    let mut inp: Vec<f32> = (0..n).map(|i| 0.3 * (i as f32 * 0.05).sin()).collect();
    inp[10] = f32::NAN;
    inp[11] = f32::INFINITY;
    let (mut ol, mut or) = (vec![0.0; n], vec![0.0; n]);
    stereo_process(&mut p, &inp, &mut ol, &inp, &mut or, SR, 0.8, 0.5, 12.0, 0.5, 1.0, 0.0, 0.5);
    assert!(ol.iter().chain(or.iter()).all(|x| x.is_finite()), "non-finite output");
    let mut om = vec![0.0; n];
    mono_process(&mut p, &inp, &mut om, SR, 0.8, 0.5, 12.0, 0.0, 0.5);
    assert!(om.iter().all(|x| x.is_finite()), "non-finite mono output");
}
