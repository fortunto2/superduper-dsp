//! CPU per sample of the engine (review 2026-12-02, soothe lib.rs:492: 48
//! RBJ redesigns + 24 exp + 24 log10 per sample). Prints the cost; the
//! assertion is a loose ceiling that only means anything in --release.

use std::time::Instant;
use superduper_soothe::{BlockParams, Engine, N_BANDS};

#[test]
fn engine_cost_per_sample() {
    let sr = 48_000.0;
    let mut e = Engine::new(sr, 300.0, 10_000.0, 5.0, 6.0, -6.0, 1.0, 0.0);
    let p = BlockParams { amount: 6.0, sens: -6.0, mix: 1.0, output_db: 0.0, ratio: 0.7, attack_ms: 5.0, release_ms: 80.0 };
    let key = [0.0; N_BANDS];
    let mut s = 0x1234_5678u32;
    let x: Vec<f32> = (0..sr as usize)
        .map(|i| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            0.05 * (s as f32 / u32::MAX as f32 - 0.5) + 0.3 * (i as f32 * 0.26).sin()
        })
        .collect();
    let mut out = vec![0.0; x.len()];
    let mut r = vec![0.0; 512];
    let t = Instant::now();
    for (xi, oi) in x.chunks(512).zip(out.chunks_mut(512)) {
        e.process_block(xi, xi, oi, Some(&mut r[..xi.len()]), &p, &key, None);
    }
    let secs = t.elapsed().as_secs_f64();
    println!("soothe engine: 1 s of 48 kHz stereo in {:.1} ms ({:.0} ns/sample)", secs * 1e3, secs * 1e9 / x.len() as f64);
    assert!(out.iter().all(|v| v.is_finite()));
    if !cfg!(debug_assertions) {
        assert!(secs < 0.1, "engine took {secs:.3} s for 1 s of audio (> 10 % of a core)");
    }
}
