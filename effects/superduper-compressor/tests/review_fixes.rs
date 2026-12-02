//! Regressions from the 2026-12-02 plugin review, driven through the real
//! CLAP plugin (sdsp-test-kit host).

use clack_common::events::{event_types::ParamValueEvent, Pckn};
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::host::render_with;
use sdsp_test_kit::PluginUnderTest;
use superduper_compressor as comp;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = comp::SuperDuperCompressor;
    const ID: &'static std::ffi::CStr = c"co.superduperai.compressor";
}

const SR: f64 = 48_000.0;

fn tone(amp: f32, n: usize, start: usize) -> Vec<f32> {
    (0..n)
        .map(|i| amp * (core::f32::consts::TAU * 1000.0 * (i + start) as f32 / SR as f32).sin())
        .collect()
}

fn render(x: &[f32], params: &[(usize, f64)]) -> Vec<f32> {
    let params: Vec<(usize, f64)> = params.to_vec();
    render_with::<Target>(SR, 256, x, x, move |pos, buf| {
        if pos == 0 {
            for &(i, v) in &params {
                buf.push(&ParamValueEvent::new(0, ClapId::new(i as u32), Pckn::match_all(), v, Cookie::empty()));
            }
        }
    })
    .0
}

fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt() }

/// Loud tone then a quiet one below threshold: with Hold the quiet part right
/// after the step stays reduced by the held GR; without it the GR releases.
#[test]
fn hold_keeps_the_gain_reduction_after_the_signal_drops() {
    let loud = (SR * 0.5) as usize;
    let quiet = (SR * 0.5) as usize;
    let mut x = tone(0.9, loud, 0);
    x.extend(tone(0.003, quiet, loud)); // ~ -50 dBFS, far below threshold
    let base = [
        (comp::P_THRESHOLD, -30.0), (comp::P_RATIO, 20.0), (comp::P_RELEASE, 10.0),
        (comp::P_AUTO_REL, 0.0), (comp::P_KNEE, 0.0),
    ];
    let mut held = base.to_vec();
    held.push((comp::P_HOLD, 300.0));
    let mut none = base.to_vec();
    none.push((comp::P_HOLD, 0.0));
    let out_hold = render(&x, &held);
    let out_none = render(&x, &none);
    // 60..160 ms after the step: release (10 ms) is long done, hold (300 ms) is not.
    let a = loud + (SR * 0.06) as usize;
    let b = loud + (SR * 0.16) as usize;
    let g_hold = 20.0 * (rms(&out_hold[a..b]) / rms(&x[a..b])).log10();
    let g_none = 20.0 * (rms(&out_none[a..b]) / rms(&x[a..b])).log10();
    eprintln!("gain after drop: hold {g_hold:.1} dB, no hold {g_none:.1} dB");
    assert!(g_none > -1.0, "without hold the GR should have released, got {g_none}");
    assert!(g_hold < -10.0, "Hold 300 ms must keep the GR latched, got {g_hold}");
    // and it lets go eventually, without a step
    let c = loud + (SR * 0.42) as usize;
    let g_late = 20.0 * (rms(&out_hold[c..]) / rms(&x[c..])).log10();
    assert!(g_late > -1.0, "hold must release after the window, got {g_late}");
}

/// One NaN and one Inf sample used to latch the SC HPF / detector state:
/// the output went finite again after the lookahead but never compressed.
#[test]
fn a_nan_input_sample_does_not_switch_compression_off() {
    let n = (SR * 1.0) as usize;
    let mut x = tone(0.9, n, 0);
    x[1000] = f32::NAN;
    x[1001] = f32::INFINITY;
    let p = [(comp::P_THRESHOLD, -30.0), (comp::P_RATIO, 10.0)];
    let out = render(&x, &p);
    let tail = &out[n / 2..];
    assert!(tail.iter().all(|v| v.is_finite()), "NaN kept coming out");
    let g = 20.0 * (rms(tail) / rms(&x[n / 2..])).log10();
    assert!(g < -10.0, "compression died after one NaN sample: {g:.1} dB");
}
