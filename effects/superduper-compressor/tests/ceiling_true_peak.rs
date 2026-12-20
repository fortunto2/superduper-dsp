//! Meter the rendered CLAP output independently of the gain detector.
use clack_common::events::{event_types::ParamValueEvent, Pckn};
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::{host::render_with, probes, PluginUnderTest};
use superduper_compressor::{
    SuperDuperCompressor, P_CEILING, P_MAKEUP, P_MIX, P_MS_MODE, P_OS, P_RATIO, P_THRESHOLD,
};
use superduper_synth_core::loudness::TruePeakDetector;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = SuperDuperCompressor;
    const ID: &'static std::ffi::CStr = c"co.superduperai.compressor";
}

fn render(input: &[f32], params: &[(usize, f64)]) -> (Vec<f32>, Vec<f32>) {
    let right: Vec<_> = input.iter().map(|x| x * 0.25).collect();
    render_with::<Target>(48_000.0, 128, input, &right, |block, events| {
        if block == 0 {
            for &(id, value) in params {
                events.push(&ParamValueEvent::new(
                    0,
                    ClapId::new(id as u32),
                    Pckn::new(0u16, 0u16, 0u16, 0u32),
                    value,
                    Cookie::empty(),
                ));
            }
        }
    })
}

#[test]
fn ceiling_holds_after_mix_and_decode() {
    let mut input = probes::noise(48_000, 1.0);
    for (i, x) in input.iter_mut().enumerate() {
        let t = (i % 6000) as f32 / 48_000.0;
        *x = 2.0 * (*x + (t * 380.0).sin()) * (-45.0 * t).exp();
    }
    let ceiling = 10f32.powf(-1.0 / 20.0);
    for os in [0, 1, 2] {
        for mix in [1.0, 0.5] {
            for ms in [0.0, 1.0] {
                let (left, right) = render(
                    &input,
                    &[
                        (P_THRESHOLD, -12.0),
                        (P_RATIO, 2.0),
                        (P_MAKEUP, 24.0),
                        (P_CEILING, -1.0),
                        (P_OS, os as f64),
                        (P_MIX, mix),
                        (P_MS_MODE, ms),
                    ],
                );
                let mut meter = TruePeakDetector::new();
                for (&l, &r) in left.iter().zip(&right) {
                    meter.process_stereo(l, r);
                }
                let peak = probes::peak(&left).max(probes::peak(&right));
                let tp = meter.dbtp();
                let case = format!("OS {os}, Mix {mix}, MS {ms}: peak {peak}, {tp} dBTP");
                assert!(peak > 0.5 && peak <= ceiling, "{case}");
                assert!(os == 0 || tp <= -0.8, "{case}");
            }
        }
    }
}

#[test]
fn impulse_delay_includes_lookahead_filters_and_guard() {
    let mut input = vec![0.0; 4096];
    input[2048] = 0.1;
    // Default 2 ms lookahead at 48 kHz, plus the halfband pair and guard.
    for (os, extra) in [(0, 0), (1, 27 + 74), (2, 41 + 74)] {
        for mix in [1.0, 0.5] {
            let (left, _) = render(
                &input,
                &[(P_CEILING, -1.0), (P_OS, os as f64), (P_MIX, mix)],
            );
            let amplitude = probes::peak(&left);
            let peak = left.iter().position(|x| x.abs() == amplitude);
            assert_eq!(peak, Some(2048 + 96 + extra), "OS {os}, Mix {mix}");
        }
    }
}
