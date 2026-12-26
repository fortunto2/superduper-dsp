//! Sens is a threshold ABOVE the baseline: a flat spectrum is not a
//! resonance and must not be cut (review 2026-12-02, soothe lib.rs:475 —
//! `- sens` with Sens ≤ 0 put the trigger 6 dB *below* baseline, so white
//! noise lost 1.4 dB at default settings and silence opened all 24 cuts).

use superduper_soothe::{BlockParams, Engine, N_BANDS};

const SR: f32 = 48_000.0;
const BLOCK: usize = 512;

fn noise(n: usize, amp: f32) -> Vec<f32> {
    let mut s = 0x2545_F491u32;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s as f32 / u32::MAX as f32 * 2.0 - 1.0) * amp
        })
        .collect()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
}

fn defaults() -> (Engine, BlockParams) {
    use superduper_soothe::*;
    let v = |i: usize| PARAMS[i].default as f32;
    let e = Engine::new(SR, v(P_LO), v(P_HI), v(P_Q), v(P_AMOUNT), v(P_SENS), v(P_MIX), v(P_OUTPUT));
    let p = BlockParams { amount: v(P_AMOUNT), sens: v(P_SENS), mix: v(P_MIX), output_db: v(P_OUTPUT),
        ratio: 3.0, attack_ms: v(P_ATTACK), release_ms: v(P_RELEASE) };
    (e, p)
}

fn render(e: &mut Engine, p: &BlockParams, x: &[f32]) -> Vec<f32> {
    let mut out = vec![0.0; x.len()];
    let mut scratch = vec![0.0; BLOCK];
    let key = [0.0; N_BANDS];
    for (xi, oi) in x.chunks(BLOCK).zip(out.chunks_mut(BLOCK)) {
        e.process_block(xi, xi, oi, Some(&mut scratch[..xi.len()]), p, &key, None);
    }
    out
}

#[test]
fn white_noise_passes_nearly_untouched_at_defaults() {
    let (mut e, p) = defaults();
    let x = noise(2 * SR as usize, 0.3);
    let y = render(&mut e, &p, &x);
    let skip = SR as usize / 2;
    let g = 20.0 * (rms(&y[skip..]) / rms(&x[skip..])).log10();
    println!("white noise through default Soothe: {g:+.2} dB");
    assert!(g > -0.5, "flat noise lost {g:.2} dB at default settings");
}

#[test]
fn silence_opens_no_cuts() {
    let (mut e, p) = defaults();
    let x = vec![0.0; SR as usize / 2];
    let _ = render(&mut e, &p, &x);
    let worst = e.cut_db().iter().fold(0.0f32, |m, &c| m.min(c));
    assert!(worst > -0.01, "silence cut a band by {worst} dB");
}

#[test]
fn a_real_resonance_is_still_cut() {
    // A strong 2 kHz tone in noise must engage Hard mode.
    let mut e = Engine::new(SR, 300.0, 10_000.0, 5.0, 12.0, -1.0, 1.0, 0.0);
    let p = BlockParams { amount: 12.0, sens: -1.0, mix: 1.0, output_db: 0.0, ratio: 30.0 / 7.0, attack_ms: 5.0, release_ms: 80.0 };
    let n = 2 * SR as usize;
    let nz = noise(n, 0.05);
    let x: Vec<f32> = (0..n).map(|i| nz[i] + 0.3 * (core::f32::consts::TAU * 2000.0 * i as f32 / SR).sin()).collect();
    let _ = render(&mut e, &p, &x);
    let worst = e.cut_db().iter().fold(0.0f32, |m, &c| m.min(c));
    assert!(worst < -3.0, "a 2 kHz resonance was cut only {worst} dB");
}

/// Output is a trim on the whole output, Mix 0 included (review minor,
/// soothe lib.rs:508 — it scaled only the wet part).
#[test]
fn output_trim_applies_at_mix_zero() {
    let mut e = Engine::new(SR, 300.0, 10_000.0, 5.0, 6.0, -6.0, 0.0, -6.0);
    let p = BlockParams { amount: 6.0, sens: -6.0, mix: 0.0, output_db: -6.0, ratio: 3.0, attack_ms: 5.0, release_ms: 80.0 };
    let x = noise(SR as usize / 4, 0.3);
    let y = render(&mut e, &p, &x);
    let g = 20.0 * (rms(&y) / rms(&x)).log10();
    assert!((g + 6.0).abs() < 0.1, "Mix 0, Output -6 dB measured {g:+.2} dB");
}

/// One NaN/Inf input sample does not kill the plugin (review minor,
/// soothe lib.rs:504).
#[test]
fn a_nan_sample_does_not_latch() {
    let (mut e, p) = defaults();
    let mut x = noise(SR as usize / 2, 0.3);
    x[1000] = f32::NAN;
    x[2000] = f32::INFINITY;
    let y = render(&mut e, &p, &x);
    assert!(y[3000..].iter().all(|v| v.is_finite()), "output went non-finite after the glitch");
    assert!(rms(&y[10_000..]) > 0.05);
}

#[test]
fn ring_hunter_restarts_identically() {
    let mut e = Engine::new(SR, 1000.0, 8000.0, 11.0, 7.0, -6.0, 1.0, 0.0);
    let p = BlockParams { amount: 7.0, sens: -6.0, mix: 1.0, output_db: 0.0,
        ratio: 3.0, attack_ms: 4.0, release_ms: 50.0 };
    let x: Vec<_> = (0..24000).map(|i| (i as f32 * std::f32::consts::TAU * 2350.0 / SR).sin()).collect();
    let first = render(&mut e, &p, &x);
    assert!(rms(&first[12000..]) < 0.55 * rms(&x[12000..]));
    e.reset();
    assert_eq!(render(&mut e, &p, &x), first);
}
