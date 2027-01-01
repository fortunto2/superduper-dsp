//! Regressions from the 2026-12-02 plugin review, through the CLAP plugin.

use clack_common::events::event_types::ParamValueEvent;
use clack_common::events::Pckn;
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::host::render_with;
use sdsp_test_kit::{probes, PluginUnderTest};

struct Target;
impl PluginUnderTest for Target {
    type Plugin = superduper_eq::SuperDuperEq;
    const ID: &'static std::ffi::CStr = c"co.superduperai.eq";
}

const SR: f64 = 48_000.0;

/// `set` at frame 0, `later` at block `at`.
fn render(x: &[f32], set: &[(usize, f64)], at: usize, later: &[(usize, f64)]) -> Vec<f32> {
    let (set, later) = (set.to_vec(), later.to_vec());
    render_with::<Target>(SR, 512, x, x, move |pos, buf| {
        let s = if pos == 0 { &set } else if pos == at { &later } else { return };
        for &(id, v) in s {
            buf.push(&ParamValueEvent::new(0, ClapId::new(id as u32), Pckn::match_all(), v, Cookie::empty()));
        }
    })
    .0
}

#[test]
fn out_of_range_param_does_not_poison_the_filters() {
    let x = probes::tone(SR as f32, 1000.0, 0.3, 1 << 15);
    let out = render(&x, &[(superduper_eq::P_MID_GAIN, 1000.0)], 8192, &[(superduper_eq::P_MID_GAIN, 0.0)]);
    let tail = &out[16384..];
    assert!(tail.iter().all(|v| v.is_finite()), "NaN after Mid Gain went back in range");
    assert!(probes::rms(tail) > 0.1, "EQ stayed silent");
}

#[test]
fn one_nan_sample_does_not_kill_the_eq() {
    let mut x = probes::tone(SR as f32, 1000.0, 0.3, 1 << 15);
    x[700] = f32::NAN;
    x[701] = f32::INFINITY;
    // Self-keyed dynamic band on, so its detector sees the NaN too.
    let set = [(superduper_eq::P_DYN_GAIN, -6.0), (superduper_eq::P_DYN_SOURCE, 1.0)];
    let out = render(&x, &set, usize::MAX, &[]);
    let tail = &out[4096..];
    assert!(tail.iter().all(|v| v.is_finite()), "NaN kept coming out after one bad sample");
    assert!(probes::rms(tail) > 0.05, "EQ went silent");
}

#[test]
fn a_moving_output_gain_is_the_same_left_and_right() {
    let x = probes::tone(SR as f32, 1000.0, 0.3, 1 << 14);
    let (l, r) = render_with::<Target>(SR, 512, &x, &x, |pos, buf| {
        if pos == 4096 {
            buf.push(&ParamValueEvent::new(0, ClapId::new(superduper_eq::P_OUTPUT as u32), Pckn::match_all(), -12.0, Cookie::empty()));
        }
    });
    let apart = l.iter().zip(&r).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(apart == 0.0, "left and right differ by {apart}");
    assert!(probes::rms(&l[12288..]) < 0.5 * probes::rms(&l[..4096]), "Output did not move");
}
