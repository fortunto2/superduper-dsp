//! Issue #5: meter the rendered CLAP output independently of the gain detector.
use clack_common::events::{event_types::ParamValueEvent, Pckn};
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::{host::render_with, probes, PluginUnderTest};
use superduper_limiter::{SuperDuperLimiter, P_INPUT};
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

#[test]
fn drum_true_peak_stays_below_ceiling() {
    let input = drums();
    let mut worst = f32::NEG_INFINITY;
    for drive in 0..=24 {
        let (left, right) =
            render_with::<Target>(48_000.0, 128, &input, &input, |block, events| {
                if block == 0 {
                    events.push(&ParamValueEvent::new(
                        0,
                        ClapId::new(P_INPUT as u32),
                        Pckn::new(0u16, 0u16, 0u16, 0u32),
                        drive as f64,
                        Cookie::empty(),
                    ));
                }
            });
        let mut meter = TruePeakDetector::new();
        for (&l, &r) in left.iter().zip(&right) {
            meter.process_stereo(l, r);
        }
        let tp = meter.dbtp();
        eprintln!(
            "+{drive} dB: sample {:.3} dBFS, {tp:.3} dBTP, rms {:.3} dB",
            probes::db(probes::peak(&left)),
            probes::db(probes::rms(&left))
        );
        assert!(tp.is_finite() && (drive < 15 || tp > -1.0));
        worst = worst.max(tp);
    }
    assert!(worst <= -0.3 + 0.05, "worst true peak {worst} dBTP");
}
