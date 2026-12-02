//! Bypass must keep the reported latency: a bypassed Denoise is the input
//! delayed by exactly `latency()` samples, and toggling bypass never replays
//! audio from before it was engaged (review 2026-12-02, denoise lib.rs:292).

use superduper_denoise::{settings_for, PARAMS};
use superduper_restore::Restorer;

fn noise(n: usize, seed: u32) -> Vec<f32> {
    let mut s = seed;
    (0..n)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            (s as f32 / u32::MAX as f32 - 0.5) * 0.6
        })
        .collect()
}

#[test]
fn bypass_is_latency_aligned_dry_after_active_processing() {
    let sr = 48_000.0;
    let block = 512;
    let mut r = Restorer::new(sr, 2);
    let lat = r.latency();
    let input = noise(block * 40, 7);
    let mut out = vec![0.0f32; input.len()];
    let load = |i: usize| PARAMS[i].default as f32;
    for (k, (src, dst)) in input.chunks(block).zip(out.chunks_mut(block)).enumerate() {
        // Active for 20 blocks, bypassed after.
        r.set(settings_for(load, k >= 20));
        let mut l = src.to_vec();
        let mut rr = src.to_vec();
        r.process(&mut [&mut l, &mut rr]);
        dst.copy_from_slice(&l);
    }
    // Once bypass has been engaged for longer than the latency, the output is
    // exactly the delayed input: same PDC as active, no stale material.
    let from = 20 * block + lat;
    for n in from..input.len() {
        let want = input[n - lat];
        assert!((out[n] - want).abs() < 1e-6, "sample {n}: {} vs delayed dry {want}", out[n]);
    }
}

#[test]
fn settings_for_only_forces_mix() {
    let load = |i: usize| PARAMS[i].default as f32;
    let a = settings_for(load, false);
    let b = settings_for(load, true);
    assert_eq!(b.mix_pct, 0.0);
    assert_eq!(a.mode, b.mode);
    assert_eq!(a.reduction_db, b.reduction_db);
}
