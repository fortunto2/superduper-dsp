//! Drive must saturate, not attenuate, and must move away from dry
//! continuously (review 2026-12-02, filter lib.rs:210).

use crate::apply_drive;

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

fn sine(amp: f32) -> Vec<f32> {
    (0..4800).map(|n| amp * (n as f32 * 0.0654).sin()).collect()
}

#[test]
fn tiny_drive_is_continuous_with_zero() {
    for curve in 1..=3 {
        for &x in &[-1.0f32, -0.5, -0.1, 0.0, 0.1, 0.5, 1.0] {
            let d0 = apply_drive(curve, x, 0.0);
            let d1 = apply_drive(curve, x, 0.001);
            assert!((d0 - d1).abs() < 0.02, "curve {curve} x {x}: {d0} vs {d1}");
        }
    }
}

#[test]
fn drive_does_not_cut_the_wet_level() {
    let x = sine(0.5);
    for curve in 1..=3 {
        for &d in &[0.2f32, 0.35, 0.5, 1.0] {
            let y: Vec<f32> = x.iter().map(|&v| apply_drive(curve, v, d)).collect();
            let gain_db = 20.0 * (rms(&y) / rms(&x)).log10();
            assert!(gain_db > -6.5 && gain_db < 6.5, "curve {curve} drive {d}: {gain_db:.1} dB");
            assert!(y.iter().all(|v| v.is_finite()));
        }
    }
}

#[test]
fn more_drive_means_more_saturation() {
    // Crest factor of a driven sine falls as it squares up.
    let x = sine(0.5);
    let crest = |d: f32| {
        let y: Vec<f32> = x.iter().map(|&v| apply_drive(1, v, d)).collect();
        y.iter().fold(0.0f32, |m, v| m.max(v.abs())) / rms(&y)
    };
    let (c0, c1) = (crest(0.0), crest(1.0));
    assert!(c1 < c0 - 0.2, "drive 1 crest {c1} vs dry {c0}");
}

/// Tube drive leaves silence at zero (review minor, lib.rs:386: tube_clip's
/// bias left a static DC offset with no blocker after it).
#[test]
fn tube_has_no_static_dc() {
    for &d in &[0.01f32, 0.35, 1.0] {
        assert_eq!(apply_drive(3, 0.0, d), 0.0, "drive {d}");
    }
}
