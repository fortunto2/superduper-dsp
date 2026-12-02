//! Regressions from the 2026-12-02 plugin review, through the real CLAP
//! plugin (sdsp-test-kit host).

use clack_common::events::{event_types::ParamValueEvent, Pckn};
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::host::render_with;
use sdsp_test_kit::PluginUnderTest;
use superduper_saturator as sat;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = sat::SuperDuperSaturator;
    const ID: &'static std::ffi::CStr = c"co.superduperai.saturator";
}

fn sine(sr: f64, hz: f32, amp: f32, n: usize) -> Vec<f32> {
    (0..n).map(|i| amp * (core::f32::consts::TAU * hz * i as f32 / sr as f32).sin()).collect()
}

/// Render with `params` set at frame 0 and `later` set at block start `at`.
fn render(sr: f64, l: &[f32], r: &[f32], params: &[(usize, f64)], at: usize, later: &[(usize, f64)]) -> (Vec<f32>, Vec<f32>) {
    let (params, later) = (params.to_vec(), later.to_vec());
    render_with::<Target>(sr, 256, l, r, move |pos, buf| {
        let set = if pos == 0 { &params } else if pos == at { &later } else { return };
        for &(i, v) in set {
            buf.push(&ParamValueEvent::new(0, ClapId::new(i as u32), Pckn::match_all(), v, Cookie::empty()));
        }
    })
}

#[test]
fn one_nan_sample_does_not_poison_the_wet_path() {
    let sr = 48_000.0;
    let mut x = sine(sr, 440.0, 0.5, 48_000);
    x[1000] = f32::NAN;
    x[1001] = f32::INFINITY;
    let (l, _) = render(sr, &x, &x, &[(sat::P_MIX, 0.5)], usize::MAX, &[]);
    let tail = &l[4096..];
    assert!(tail.iter().all(|v| v.is_finite()), "NaN kept coming out after one bad sample");
    assert!(tail.iter().map(|v| v.abs()).fold(0.0, f32::max) > 0.1, "wet path went silent");
}

fn mean(x: &[f32]) -> f32 { x.iter().sum::<f32>() / x.len() as f32 }
fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt() }

#[test]
fn tube_leaves_no_dc_at_the_output() {
    // tube_clip is asymmetric: the old blocker sat before it, so the wet
    // path carried +0.06 DC at 18 dB drive.
    let sr = 48_000.0;
    let x = sine(sr, 100.0, 0.5, 96_000);
    let (l, _) = render(sr, &x, &x, &[(sat::P_TYPE, 1.0), (sat::P_DRIVE, 18.0)], usize::MAX, &[]);
    let m = mean(&l[48_000..]);
    eprintln!("tube 18 dB: output mean {m:.5}");
    assert!(m.abs() < 0.002, "DC at the output: {m}");
}

#[test]
fn wet_low_end_survives_at_192k() {
    // The fixed-pole blocker cut 40 Hz by several dB at 192 kHz.
    let sr = 192_000.0;
    let lo = sine(sr, 40.0, 0.05, 192_000);
    let hi = sine(sr, 1000.0, 0.05, 192_000);
    let p = [(sat::P_DRIVE, 0.0), (sat::P_TYPE, 2.0)];
    let (lo_out, _) = render(sr, &lo, &lo, &p, usize::MAX, &[]);
    let (hi_out, _) = render(sr, &hi, &hi, &p, usize::MAX, &[]);
    let g = |i: &[f32], o: &[f32]| 20.0 * (rms(&o[96_000..]) / rms(&i[96_000..])).log10();
    let (glo, ghi) = (g(&lo, &lo_out), g(&hi, &hi_out));
    eprintln!("192 k: 40 Hz {glo:.2} dB, 1 kHz {ghi:.2} dB");
    assert!((glo - ghi).abs() < 0.3, "wet low end thinned at 192 k: {glo:.2} vs {ghi:.2} dB");
}

#[test]
fn left_and_right_follow_the_same_parameter_ramp() {
    // Identical input on both channels, Output and Drive moved mid-render:
    // with one shared smoother set R ran ahead of L, so they differed.
    let sr = 48_000.0;
    let x = sine(sr, 440.0, 0.3, 24_576);
    let (l, r) = render(sr, &x, &x, &[], 8192, &[(sat::P_OUTPUT, -12.0), (sat::P_DRIVE, 24.0)]);
    let worst = l.iter().zip(&r).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-6, "L and R diverged by {worst} on a parameter move");
}
