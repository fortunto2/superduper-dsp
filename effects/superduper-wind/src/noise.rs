//! Cheap noise primitives for SuperDuper Wind's stochastic breath layer.
//!
//! Spectral Modeling Synthesis splits a sound into a deterministic
//! (harmonic) part and a stochastic (noise residual) part — this module is
//! the stochastic side: RT-safe pseudo-random generators, no heap, no
//! syscalls, safe to call once per sample from `process()`.

use superduper_synth_core::dsp_blocks::Xorshift;

/// The shared RT-safe PRNG under its historical local name. Wind used to carry
/// its own copy of xorshift32 with a lossy `x as f32 / u32::MAX` conversion
/// (which throws away the low bits above 2^24); `dsp_blocks::Xorshift` is the
/// one implementation the whole codebase now draws from.
pub type Xorshift32 = Xorshift;

/// Paul Kellet's "economy" pink-noise filter — three cascaded one-pole
/// filters on white noise, the standard cheap 1/f approximation (roughly
/// -3 dB/octave down to a few Hz). CLAUDE.md calls this out explicitly as
/// the intended implementation for the dark/brown "Color" end of Wind's
/// breath noise.
#[derive(Clone, Copy, Default)]
pub struct PinkFilter {
    b0: f32,
    b1: f32,
    b2: f32,
}

impl PinkFilter {
    #[inline]
    pub fn next(&mut self, white: f32) -> f32 {
        self.b0 = 0.997_65 * self.b0 + white * 0.099_046_0;
        self.b1 = 0.963_00 * self.b1 + white * 0.296_516_4;
        self.b2 = 0.570_00 * self.b2 + white * 1.052_691_3;
        (self.b0 + self.b1 + self.b2 + white * 0.1848) * 0.115
    }
}

/// One channel's stochastic noise source: xorshift white noise blended
/// with its pink-filtered derivative by `color` (0 = pink/dark/wind-like,
/// 1 = white/airy). This feeds the formant bandpass to make the "wind"
/// layer.
#[derive(Clone, Copy)]
pub struct ColorNoise {
    rng: Xorshift32,
    pink: PinkFilter,
}

impl ColorNoise {
    pub fn new(seed: u32) -> Self {
        Self {
            rng: Xorshift32::new(seed),
            pink: PinkFilter::default(),
        }
    }

    #[inline]
    pub fn next(&mut self, color: f32) -> f32 {
        let white = self.rng.next_bipolar();
        let pink = self.pink.next(white);
        let color = color.clamp(0.0, 1.0);
        pink * (1.0 - color) + white * color
    }
}

/// Slow random-wander generator for Jitter (pitch), Shimmer (amplitude), the
/// shared Gust swell and the howl bands' random walk. White noise through two
/// cascaded one-pole lowpasses at `rate_hz` (−12 dB/oct above it, so it reads
/// as an organic wobble, not audio-rate roughness), then scaled by the
/// cascade's exact noise gain so the output has a standard deviation of
/// `WOBBLE_STD` at ANY rate and sample rate.
///
/// It used to be pink noise → one pole × 3.2: the one-pole at 0.05-0.5 Hz
/// passes so little of the pink signal that the output std was 0.02-0.07
/// (and ~35 % lower again at 96 kHz), so Gust swung the bed ±0.3 dB, the
/// howl walk contributed nothing and Jitter=1 was ~8 cents, not ~40.
#[derive(Clone, Copy)]
pub struct WobbleGen {
    rng: Xorshift32,
    z1: f32,
    z2: f32,
    /// (sr, rate) the cached `a` / `gain` were computed for.
    key: (f32, f32),
    a: f32,
    gain: f32,
}

/// Output standard deviation: ±1 at 2σ, so `[-1, 1]` holds ~95 % of the time.
pub const WOBBLE_STD: f32 = 0.5;

impl WobbleGen {
    pub fn new(seed: u32) -> Self {
        Self { rng: Xorshift32::new(seed), z1: 0.0, z2: 0.0, key: (-1.0, -1.0), a: 0.0, gain: 0.0 }
    }

    /// Returns a smoothly-wandering value with std `WOBBLE_STD`, clamped to
    /// `[-1.5, 1.5]`. `rate_hz` sets how fast it wanders — a few Hz sounds
    /// like natural breath instability, tens of Hz starts to sound like tremolo.
    #[inline]
    pub fn next(&mut self, sr: f32, rate_hz: f32) -> f32 {
        if self.key != (sr, rate_hz) {
            self.key = (sr, rate_hz);
            (self.a, self.gain) = Self::coefs(sr, rate_hz);
        }
        let white = self.rng.next_bipolar();
        self.z1 += self.a * (white - self.z1);
        self.z2 += self.a * (self.z1 - self.z2);
        (self.z2 * self.gain).clamp(-1.5, 1.5)
    }

    fn coefs(sr: f32, rate_hz: f32) -> (f32, f32) {
        let sr = sr.max(1.0) as f64;
        let rate = (rate_hz as f64).clamp(0.001, sr * 0.45);
        // a = 1 − c with c = exp(−2π f / sr), via expm1 so a 0.05 Hz rate at
        // 192 kHz keeps its precision.
        let a = -(-core::f64::consts::TAU * rate / sr).exp_m1();
        let c = 1.0 - a;
        // Variance of white (uniform ±1, σ² = 1/3) through two identical
        // one-poles: σ²·(1−c)(1+c²)/(1+c)³.
        let var = (1.0 / 3.0) * a * (1.0 + c * c) / ((1.0 + c) * (1.0 + c) * (1.0 + c));
        (a as f32, (WOBBLE_STD as f64 / var.sqrt()) as f32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn std_and_range(rate: f32, sr: f32, secs: f32) -> (f32, f32) {
        let mut w = WobbleGen::new(0x7F4A_7C15);
        let n = (sr * secs) as usize;
        // Skip the warm-up (the state starts at 0): ~5 time constants.
        let warm = ((5.0 * sr / (core::f32::consts::TAU * rate)) as usize).min(n / 2);
        let (mut s, mut s2, mut lo, mut hi) = (0.0f64, 0.0f64, f32::MAX, f32::MIN);
        for i in 0..n {
            let v = w.next(sr, rate);
            if i >= warm {
                s += v as f64;
                s2 += (v as f64).powi(2);
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        let m = (n - warm) as f64;
        (((s2 / m) - (s / m).powi(2)).sqrt() as f32, hi - lo)
    }

    #[test]
    fn wobble_has_rate_and_sr_independent_depth() {
        for (rate, secs) in [(0.05, 600.0), (0.275, 200.0), (0.5, 120.0), (5.5, 20.0)] {
            for sr in [44_100.0, 96_000.0] {
                let (std, range) = std_and_range(rate, sr, secs);
                assert!(
                    (0.3..0.7).contains(&std),
                    "rate {rate} Hz @ {sr}: std {std:.3}, want ~{WOBBLE_STD}"
                );
                assert!(range > 1.5, "rate {rate} Hz @ {sr}: range {range:.3}");
            }
        }
    }

    #[test]
    fn gust_swell_really_swings() {
        // lib.rs maps the gust wobble to swell = 0.5 + 0.5·w, clamped 0..1.
        let (sr, rate) = (48_000.0f32, 0.275f32);
        let mut w = WobbleGen::new(0x7F4A_7C15);
        let (mut lo, mut hi) = (1.0f32, 0.0f32);
        for i in 0..(sr * 120.0) as usize {
            let swell = (0.5 + 0.5 * w.next(sr, rate)).clamp(0.0, 1.0);
            if i > (sr * 10.0) as usize {
                lo = lo.min(swell);
                hi = hi.max(swell);
            }
        }
        assert!(hi - lo > 0.5, "gust swell only spans {lo:.3}..{hi:.3}");
    }
}
