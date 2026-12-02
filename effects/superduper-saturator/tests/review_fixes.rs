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
