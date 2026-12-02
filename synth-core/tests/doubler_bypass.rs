//! Bypass keeps the dry on the latency delay and keeps the rings running
//! (review 2026-12-02: bypass used to copy input straight through, moving PDC
//! and replaying stale audio on un-bypass).
use superduper_synth_core::doubler::{Doubler, DoublerParams};

#[test]
fn bypass_is_delayed_by_latency_and_rings_keep_running() {
    let sr = 48_000.0;
    let block = 256;
    let mut d = Doubler::new(sr, block);
    let lat = d.latency_samples() as usize;
    assert!(lat > 0);
    let p = DoublerParams { bypassed: true, ..DoublerParams::default() };
    // Feed an impulse at sample 0 of a long bypassed run.
    let total = lat + 4 * block;
    let mut input = vec![0.0f32; total];
    input[0] = 1.0;
    let mut out = vec![0.0f32; total];
    for (i, o) in input.chunks(block).zip(out.chunks_mut(block)) {
        let mut r = vec![0.0f32; i.len()];
        d.process(i, i, o, &mut r, &p);
    }
    let peak = out.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap();
    assert_eq!(peak.0, lat, "bypassed impulse must come out after `latency` samples");
    assert!((peak.1 - 1.0).abs() < 1e-6);

    // Un-bypass: Mix 0 so the output is the delayed dry only. A steady
    // input of 0.5 has been flowing for > latency, so no stale zeros/impulse.
    let p2 = DoublerParams { bypassed: false, mix: 0.0, ..DoublerParams::default() };
    let steady = vec![0.5f32; block];
    let mut o = vec![0.0f32; block];
    let mut r = vec![0.0f32; block];
    let p_b = DoublerParams { bypassed: true, ..DoublerParams::default() };
    for _ in 0..(lat / block + 2) {
        d.process(&steady, &steady, &mut o, &mut r, &p_b);
    }
    d.process(&steady, &steady, &mut o, &mut r, &p2);
    for (k, s) in o.iter().enumerate() {
        assert!((s - 0.5).abs() < 1e-4, "sample {k} after un-bypass = {s}, expected 0.5");
    }
}
