//! Regression tests for the 2026-12-02 review findings, through the real
//! per-sample path (`stereo_process`).

use super::*;

const SR: f32 = 48_000.0;

/// Mode / feedback / drive / mix for a run.
#[derive(Clone, Copy)]
pub(crate) struct Run { pub mode: u32, pub feedback: f32, pub drive: f32, pub mix: f32 }

/// Feed `input` (same on L and R) in 512-sample blocks; returns L output.
pub(crate) fn run(p: &mut PluginAudioProcessor<'_>, input: &[f32], r: Run) -> Vec<f32> {
    let mut out = Vec::with_capacity(input.len());
    let (tl, tr) = (0.25 * SR, 0.27 * SR);
    for chunk in input.chunks(512) {
        let (mut ol, mut or) = (vec![0.0; chunk.len()], vec![0.0; chunk.len()]);
        stereo_process(
            p, chunk, ol.as_mut_slice(), Some((chunk, or.as_mut_slice())),
            SR, r.mode, tl, tr, r.feedback, 6500.0, r.drive, r.mix, false, 0.0, 5.0, 200.0,
        );
        out.extend_from_slice(&ol);
    }
    out
}

fn rms(x: &[f32]) -> f32 { (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt() }

fn burst_then_silence(secs: f32) -> Vec<f32> {
    let n = (secs * SR) as usize;
    let mut seed = 7u32;
    (0..n).map(|i| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        if i < (0.05 * SR) as usize { 0.3 * ((seed >> 8) as f32 / 8_388_608.0 - 1.0) } else { 0.0 }
    }).collect()
}

/// Tape Wash (Feedback 0.85, Drive 6 dB) used to ring forever at about −8 dBFS:
/// loop gain was Feedback × drive = 1.70. Repeats must now decay.
#[test]
fn driven_feedback_decays() {
    for mode in [0u32, 1] {
        let shared = PluginShared::new();
        let mut p = PluginAudioProcessor::new(&shared, SR, 512);
        let out = run(&mut p, &burst_then_silence(12.0), Run { mode, feedback: 0.85, drive: 6.0, mix: 1.0 });
        let early = rms(&out[(0.2 * SR) as usize..(1.2 * SR) as usize]);
        let late = rms(&out[(11.0 * SR) as usize..]);
        assert!(late < early * 0.1, "mode {mode}: late {late} vs early {early} — repeats do not decay");
    }
}

#[test]
fn tempo_is_read_only_when_the_transport_has_one() {
    use clack_plugin::events::event_types::TransportFlags;
    assert_eq!(host_tempo(TransportFlags::HAS_TEMPO, 90.0), Some(90.0));
    assert_eq!(host_tempo(TransportFlags::empty(), 0.0), None);
    assert_eq!(host_tempo(TransportFlags::HAS_TEMPO, 0.0), None);
}

/// Lesson 21d: a preset pick must reach the host.
#[test]
fn preset_apply_marks_every_param_dirty() {
    let shared = PluginShared::new();
    presets::apply(&shared, &presets::PRESETS[1]);
    assert!(shared.dirty_params.iter().all(|d| d.load(Ordering::Relaxed)));
}

/// One NaN / Inf sample used to poison the loop and the output (even dry).
#[test]
fn non_finite_input_does_not_latch() {
    let shared = PluginShared::new();
    let mut p = PluginAudioProcessor::new(&shared, SR, 512);
    let mut inp = burst_then_silence(2.0);
    inp[10] = f32::NAN;
    inp[11] = f32::INFINITY;
    let out = run(&mut p, &inp, Run { mode: 0, feedback: 0.5, drive: 1.0, mix: 0.5 });
    assert!(out.iter().all(|x| x.is_finite()), "non-finite output");
    assert!(out[(0.2 * SR) as usize..].iter().any(|x| x.abs() > 1e-4), "echoes went dead");
}

/// reset() clears the echoes: silence in, silence out.
#[test]
fn reset_clears_echoes() {
    let shared = PluginShared::new();
    let mut p = PluginAudioProcessor::new(&shared, SR, 512);
    run(&mut p, &burst_then_silence(0.1), Run { mode: 0, feedback: 0.8, drive: 1.0, mix: 1.0 });
    p.clear_state(); // what reset() calls
    let out = run(&mut p, &vec![0.0; (1.0 * SR) as usize], Run { mode: 0, feedback: 0.8, drive: 1.0, mix: 1.0 });
    assert!(out.iter().all(|x| *x == 0.0), "echo survived reset");
}

#[test]
fn haas_keeps_left_direct_and_delays_only_right() {
    let shared = PluginShared::new();
    presets::apply(&shared, &presets::PRESETS[5]);
    let mut p = PluginAudioProcessor::new(&shared, SR, 512);
    let mut x = vec![0.0; 3072];
    let t = 0;
    x[t] = 0.5;
    let (mut l, mut r) = (vec![0.0; x.len()], vec![0.0; x.len()]);
    for ((input, left), right) in x.chunks(512).zip(l.chunks_mut(512)).zip(r.chunks_mut(512)) {
        stereo_process(
            &mut p, input, left, Some((input, right)), SR, 2,
            1200.0, 2640.0, 0.0, 12000.0, 0.0, 0.5, false, 0.0, 5.0, 200.0,
        );
    }
    assert_eq!(l, x, "Haas delayed the left side");
    assert!((r[t] - 0.25).abs() < 1e-6);
    assert!(r[t + 1..t + 1197].iter().all(|v| v.abs() < 1e-6));
    assert!(r[t + 1197..=t + 1203].iter().any(|v| v.abs() > 0.05));
}

#[test]
fn slap_ducks_only_the_echo() {
    let first_echo = |amount| {
        let shared = PluginShared::new();
        shared.params[P_MODE].store(2., Ordering::Relaxed);
        shared.params[P_DUCK_AMOUNT].store(amount, Ordering::Relaxed);
        shared.params[P_MIX].store(1., Ordering::Relaxed);
        let mut p = PluginAudioProcessor::new(&shared, SR, 2048);
        let (x, mut l, mut r) = ([0.8; 2048], [0.; 2048], [0.; 2048]);
        stereo_process(&mut p, &x, &mut l, Some((&x, &mut r)), SR, 2,
            24000., 24000., 0., 12000., 0., 1., false, amount, 1., 200.);
        assert_eq!(l, x);
        assert!(r[..1200].iter().all(|v| v.abs() < 1e-6));
        r[1200].abs()
    };
    let full = first_echo(0.);
    let ducked = first_echo(24.);
    assert!(full > 0.05 && ducked > 0. && ducked < full * 0.5, "{full} -> {ducked}");
}

#[test]
fn mono_slap_after_reset_ignores_time() {
    let shared = PluginShared::new();
    let mut p = PluginAudioProcessor::new(&shared, SR, 512);
    shared.params[P_MODE].store(2., Ordering::Relaxed);
    shared.params[P_TIME].store(500., Ordering::Relaxed);
    shared.params[P_MIX].store(1., Ordering::Relaxed);
    p.clear_state();
    let mut x = vec![0.; 2048];
    x[0] = 0.5;
    let mut y = vec![0.; x.len()];
    stereo_process(&mut p, &x, &mut y, None, SR, 2,
        24000., 24000., 0., 12000., 0., 1., false, 0., 5., 200.);
    assert!(y[1199..=1201].iter().any(|v| v.abs() > 0.05));
}
