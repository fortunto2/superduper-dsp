//! clap-validator once warned that the Saturator is 2.5x slower on subnormal
//! input (2026-12-22, one run in three, on a loaded machine). This measures
//! the same thing fairly: the two inputs alternate and the fastest of many
//! passes counts, so another process stealing the CPU cannot decide it.

use sdsp_test_kit::{probes, render_effect, PluginUnderTest};
use std::time::Instant;

struct Saturator;
impl PluginUnderTest for Saturator {
    type Plugin = superduper_saturator::SuperDuperSaturator;
    const ID: &'static std::ffi::CStr = c"co.superduperai.saturator";
}

#[test]
fn subnormal_input_costs_the_same_as_noise() {
    let noise = probes::noise(1 << 16, 0.5);
    // Every value below f32::MIN_POSITIVE, both signs.
    let subnormal: Vec<f32> = noise.iter().map(|x| f32::from_bits(x.to_bits() & 0x807f_ffff)).collect();
    assert!(subnormal.iter().all(|x| x.abs() < f32::MIN_POSITIVE));
    let time = |x: &[f32]| {
        let t0 = Instant::now();
        std::hint::black_box(render_effect::<Saturator>(48_000.0, x, x));
        t0.elapsed().as_secs_f64()
    };
    let (mut t_noise, mut t_sub) = (f64::MAX, f64::MAX);
    for _ in 0..25 {
        t_noise = t_noise.min(time(&noise));
        t_sub = t_sub.min(time(&subnormal));
    }
    let ratio = t_sub / t_noise;
    eprintln!("saturator: noise {:.2} ms, subnormals {:.2} ms, ratio {ratio:.2}", t_noise * 1e3, t_sub * 1e3);
    assert!(ratio < 1.5, "subnormal input is {ratio:.2}x slower: a denormal path with no FTZ");
}
