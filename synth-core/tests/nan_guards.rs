//! One NaN or infinite input sample must not outlive itself: each block below keeps recursive
//! state (biquads, a phase accumulator) that would hold it until the plugin is reactivated.
//! The guard is `finite_or_zero` where the audio enters; its own test is in dsp-core.

use superduper_synth_core::formant_fx::{FmtParams, FormantFx, MODE_FOLLOW};
use superduper_synth_core::psola::PitchParams;
use superduper_synth_core::pvoc::{PhaseVocoder, LATENCY};
use superduper_synth_core::swiftf0::SwiftF0Tracker;

const SR: f32 = 48_000.0;
const N: usize = 96_000;
/// Where the bad sample goes; the checks read the second half, one second after it.
const BAD_AT: usize = N / 4;
const BAD: [f32; 2] = [f32::NAN, f32::INFINITY];

fn saw(hz: f32) -> Vec<f32> {
    let mut phase = 0.0f32;
    (0..N).map(|_| { phase = (phase + hz / SR).fract(); 0.6 * (2.0 * phase - 1.0) }).collect()
}

fn poisoned(x: &[f32], bad: f32) -> Vec<f32> {
    let mut y = x.to_vec();
    y[BAD_AT] = bad;
    y
}

fn rms_tail(x: &[f32]) -> f32 {
    let t = &x[N / 2..];
    (t.iter().map(|v| v * v).sum::<f32>() / t.len() as f32).sqrt()
}

/// Both channels as loud in the second half as the run without `bad`, and finite throughout.
fn assert_plays_on(out: &[Vec<f32>; 2], clean: &[Vec<f32>; 2], bad: f32) {
    for (o, c) in out.iter().zip(clean) {
        let (after, level) = (rms_tail(o), rms_tail(c));
        assert!(level > 0.01, "the clean run is silent: {level}");
        assert!((after / level - 1.0).abs() < 0.05, "after {bad}: rms {after}, clean run {level}");
        assert!(o.iter().all(|v| v.is_finite()), "{bad} reached the output");
    }
}

#[test]
fn formant_resonators_and_voice_key_survive_a_non_finite_sample() {
    let x = saw(110.0);
    let run = |x: &[f32]| {
        let mut fx = FormantFx::new(SR);
        let p = FmtParams { mode: MODE_FOLLOW, ..FmtParams::default() };
        let mut out = [vec![0.0; N], vec![0.0; N]];
        let [l, r] = &mut out;
        fx.process_stereo(x, x, l, r, x, x, &p);
        out
    };
    let clean = run(&x);
    for bad in BAD {
        assert_plays_on(&run(&poisoned(&x, bad)), &clean, bad);
    }
}

#[test]
fn phase_vocoder_survives_a_non_finite_sample() {
    let x = saw(220.0);
    let run = |x: &[f32]| {
        let mut pv = PhaseVocoder::new(SR, LATENCY);
        let p = PitchParams { pitch_st: 3.0, formant_st: 0.0, mix: 1.0, output_lin: 1.0, bypassed: false };
        let mut out = [vec![0.0; N], vec![0.0; N]];
        let [l, r] = &mut out;
        pv.process(x, x, l, r, &p);
        out
    };
    let clean = run(&x);
    for bad in BAD {
        assert_plays_on(&run(&poisoned(&x, bad)), &clean, bad);
    }
}

#[test]
fn swiftf0_keeps_tracking_after_a_non_finite_sample() {
    let x = saw(220.0);
    for bad in BAD {
        let mut tr = SwiftF0Tracker::new(SR, 150.0);
        let mut voiced = Vec::new();
        for (i, &v) in poisoned(&x, bad).iter().enumerate() {
            if tr.push(v) && i >= N / 2 && tr.confidence() > 0.5 {
                voiced.push(tr.current_hz());
            }
        }
        assert!(voiced.len() > 40, "after {bad}: {} voiced estimates of about 62", voiced.len());
        voiced.sort_by(f32::total_cmp);
        let median = voiced[voiced.len() / 2];
        assert!((median - 220.0).abs() < 1.5, "after {bad}: median {median:.2} Hz, want 220");
    }
}
