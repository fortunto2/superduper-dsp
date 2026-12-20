//! Issue #5: meter the rendered CLAP output independently of the gain detector.
use clack_common::events::{event_types::ParamValueEvent, Pckn};
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::{host::render_with, probes, PluginUnderTest};
use superduper_limiter::{SuperDuperLimiter, P_DITHER, P_INPUT, P_TRUE_PEAK};
use superduper_synth_core::loudness::TruePeakDetector;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = SuperDuperLimiter;
    const ID: &'static std::ffi::CStr = c"co.superduperai.limiter";
}

fn drums() -> Vec<f32> {
    let mut audio = probes::noise(96_000, 1.0);
    for i in 0..audio.len() {
        let t = (i % 24_000) as f32 / 48_000.0;
        let hat = t % 0.125;
        let kick = (std::f32::consts::TAU * (55.0 * t - 2.0 * (-80.0 * t).exp())).sin();
        audio[i] = 0.19 * kick * (-18.0 * t).exp() + 0.22 * audio[i] * (-95.0 * hat).exp();
        // Short, diffuse feedback tail at three unrelated delays.
        for delay in [1487, 1999, 2381] {
            if i >= delay {
                audio[i] += 0.24 * audio[i - delay];
            }
        }
    }
    audio
}

fn render(input: &[f32], params: &[(usize, f64)]) -> (Vec<f32>, Vec<f32>) {
    render_with::<Target>(48_000.0, 128, input, input, |block, events| {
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

fn check_sweep(name: &str, input: &[f32]) {
    let mut worst = f32::NEG_INFINITY;
    for drive in 0..=24 {
        let (left, right) = render(input, &[(P_INPUT, drive as f64)]);
        let mut meter = TruePeakDetector::new();
        for (&l, &r) in left.iter().zip(&right) {
            meter.process_stereo(l, r);
        }
        let tp = meter.dbtp();
        assert!(
            tp.is_finite() && (drive < 15 || tp > -1.0),
            "{name} +{drive}: {tp}"
        );
        assert!(tp <= -0.3 + 0.02, "{name} +{drive}: {tp} dBTP");
        worst = worst.max(tp);
    }
    eprintln!("{name}: worst {worst:.5} dBTP");
}

#[test]
fn drum_true_peak_stays_below_ceiling() {
    check_sweep("drums", &drums());
}

#[test]
fn alternating_pattern_and_noise_stay_below_ceiling() {
    let pattern = [1., 1., 1., -1., 1., -1., 1., -1., 1., -1., -1., -1.];
    check_sweep("pattern", &pattern.map(|x| x * 0.637).repeat(2048));
    for level in [0.125, 0.35, 0.637, 1.0] {
        check_sweep(&format!("noise {level}"), &probes::noise(48_000, level));
    }
}

#[test]
fn dither_cannot_push_impulses_over_the_sample_ceiling() {
    let mut input = vec![0.0; 8192];
    for x in input.iter_mut().step_by(256) {
        *x = 1.0;
    }
    let (left, right) = render(&input, &[(P_DITHER, 1.0), (P_TRUE_PEAK, 0.0)]);
    let ceiling = 10f32.powf(-0.3 / 20.0);
    for channel in [left, right] {
        assert!(channel[..64].iter().any(|&x| x != 0.0));
        assert_eq!(probes::peak(&channel), ceiling);
    }
}
