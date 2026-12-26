//! Shared true-peak detection and lookahead gain for Limiter and Compressor.

// ---------------------------------------------------------------------------
// 4× FIR upsampler — stencil for inter-sample peak detection.
//
// The old half-phase grid missed raw samples and under-read bright attacks.
// Check the raw sample plus quarter phases at both 0.92 Nyquist (meter
// bandwidth) and full bandwidth. Either interpolation can peak higher.
// Generated with python3 scripts/gen_os_coefs.py 24.
const OS_TAPS_PER_PHASE: usize = 24;
const OS_COEFS: [[f32; OS_TAPS_PER_PHASE]; 6] = [
    [0.00001630, -0.00026617, 0.00025891, 0.00096937, -0.00454897, 0.01163299, -0.02330300, 0.04063813, -0.06521264, 0.10094469, -0.16232606, 0.34767819, 0.84117164, -0.11254873, 0.02826262, 0.00255262, -0.01506979, 0.01844370, -0.01682995, 0.01282263, -0.00823392, 0.00426805, -0.00156284, 0.00024222],
    [0.00011469, -0.00101121, 0.00252397, -0.00392571, 0.00404856, -0.00133693, -0.00613077, 0.02082408, -0.04663620, 0.09237504, -0.18981753, 0.62897200, 0.62897200, -0.18981753, 0.09237504, -0.04663620, 0.02082408, -0.00613077, -0.00133693, 0.00404856, -0.00392571, 0.00252397, -0.00101121, 0.00011469],
    [0.00024222, -0.00156284, 0.00426805, -0.00823392, 0.01282263, -0.01682995, 0.01844370, -0.01506979, 0.00255262, 0.02826262, -0.11254873, 0.84117164, 0.34767819, -0.16232606, 0.10094469, -0.06521264, 0.04063813, -0.02330300, 0.01163299, -0.00454897, 0.00096937, 0.00025891, -0.00026617, 0.00001630],
    [-0.00017869, 0.00066337, -0.00165962, 0.00344839, -0.00639157, 0.01095994, -0.01780772, 0.02797097, -0.04342463, 0.06890437, -0.12002413, 0.29635467, 0.89913053, -0.17384417, 0.08919225, -0.05438800, 0.03484433, -0.02238456, 0.01404690, -0.00843744, 0.00474934, -0.00243441, 0.00108171, -0.00037184],
    [-0.00037418, 0.00120883, -0.00285662, 0.00574152, -0.01040856, 0.01757437, -0.02826172, 0.04415972, -0.06866334, 0.11047900, -0.20171923, 0.63312020, 0.63312020, -0.20171923, 0.11047900, -0.06866334, 0.04415972, -0.02826172, 0.01757437, -0.01040856, 0.00574152, -0.00285662, 0.00120883, -0.00037418],
    [-0.00037184, 0.00108171, -0.00243441, 0.00474934, -0.00843744, 0.01404690, -0.02238456, 0.03484433, -0.05438800, 0.08919225, -0.17384417, 0.89913053, 0.29635467, -0.12002413, 0.06890437, -0.04342463, 0.02797097, -0.01780772, 0.01095994, -0.00639157, 0.00344839, -0.00165962, 0.00066337, -0.00017869],
];

// ---------------------------------------------------------------------------
// Smoothed gain limiter.
//
// Hard-clipping in an oversampled domain does NOT hold a true-peak ceiling:
// the clip generates wideband harmonics, the decimation filter removes them,
// and the reconstructed waveform overshoots. Measured here: clipping at -6.0
// dBFS gave -4.64 dBTP, and three iterations only reached -5.33.
//
// What does hold it: ask for a gain per sample from the true-peak reading,
// take the MINIMUM over a lookahead window so the gain is already down before
// the peak arrives, then smooth that curve with two box filters (a triangular
// window). A smooth gain generates no wideband content of its own, so the
// output peak is the input peak times the gain. Modelled overshoot: +0.05 dB.
// ---------------------------------------------------------------------------

/// Lookahead window for the gain minimum, in samples. 64 at 48 kHz is 1.3 ms —
/// the model shows 32 is already enough, longer only softens the curve.
const LIM_WIN: usize = 64;
const LIM_HALF: usize = LIM_WIN / 2;
/// The three fractional phases span samples DET_DELAY and DET_DELAY + 1 back.
pub const DET_DELAY: usize = (OS_TAPS_PER_PHASE - 1) / 2;
/// A request holds the minimum for steps 0..=63. Both 32-point averages
/// therefore fully include it at steps 62 and 63, one per bracketing sample.
pub const LIM_DELAY: usize = DET_DELAY + LIM_WIN - 1;
pub struct GainSmoother {
    req: [f32; LIM_WIN],
    sub_min: [f32; LIM_WIN / 16],
    w: usize,
    b1: [f32; LIM_HALF],
    b1w: usize,
    b1sum: f64,
    b2: [f32; LIM_HALF],
    b2w: usize,
    b2sum: f64,
}

impl Default for GainSmoother {
    fn default() -> Self {
        Self {
            req: [1.0; LIM_WIN],
            sub_min: [1.0; LIM_WIN / 16],
            w: 0,
            b1: [1.0; LIM_HALF], b1w: 0, b1sum: LIM_HALF as f64,
            b2: [1.0; LIM_HALF], b2w: 0, b2sum: LIM_HALF as f64,
        }
    }
}

impl GainSmoother {
    /// Push the gain this sample asks for, return the smoothed gain to apply.
    #[inline]
    pub fn step(&mut self, requested: f32) -> f32 {
        self.req[self.w] = requested;
        // Hierarchical minimum: refresh only the 16-sample sub-block the new
        // value landed in, then take min of the four sub-minima. ~5 compares
        // amortized against the old 64-long serial minss chain (which LLVM
        // cannot vectorize on f32 without fast-math).
        let blk = self.w / 16;
        let base = blk * 16;
        let mut bm = f32::MAX;
        for v in &self.req[base..base + 16] {
            if *v < bm { bm = *v; }
        }
        self.sub_min[blk] = bm;
        self.w = (self.w + 1) % LIM_WIN;
        let mut m = f32::MAX;
        for v in &self.sub_min {
            if *v < m { m = *v; }
        }
        // Accumulate in f64 so rounding error cannot build up over a long session.
        self.b1sum += m as f64 - self.b1[self.b1w] as f64;
        self.b1[self.b1w] = m;
        self.b1w = (self.b1w + 1) % LIM_HALF;
        let s1 = (self.b1sum / LIM_HALF as f64) as f32;
        self.b2sum += s1 as f64 - self.b2[self.b2w] as f64;
        self.b2[self.b2w] = s1;
        self.b2w = (self.b2w + 1) % LIM_HALF;
        (self.b2sum / LIM_HALF as f64) as f32
    }
}

pub struct Upsampler4x {
    history: [f32; OS_TAPS_PER_PHASE],
    write: usize,
}

impl Default for Upsampler4x {
    fn default() -> Self {
        Self { history: [0.0; OS_TAPS_PER_PHASE], write: 0 }
    }
}

impl Upsampler4x {
    /// Push one sample, return the peak of the 4 upsampled outputs.
    /// We don't need the full upsampled signal — only the inter-sample peak.
    #[inline]
    pub fn peak(&mut self, x: f32) -> f32 {
        self.history[self.write] = x;
        let len = self.history.len();
        let w = self.write;
        let mut max = 0.0_f32;
        for phase in OS_COEFS.iter() {
            let mut acc = 0.0_f32;
            for (i, c) in phase.iter().enumerate() {
                let idx = (w + len - i) % len;
                acc += c * self.history[idx];
            }
            let mag = acc.abs();
            if mag > max { max = mag; }
        }
        self.write = (self.write + 1) % len;
        // The first three phases match the meter's Hann interpolator.
        // Keep 0.1 dB for gain variation across the reconstruction window.
        let raw = self.history[(w + len - DET_DELAY) % len].abs();
        raw.max(max * 1.011_579_5)
    }

    /// Limiter only. Check the four odd eighths in the same history.
    /// The existing quarter-phase margin stays on those phases alone.
    #[inline]
    pub fn peak8(&mut self, x: f32) -> f32 {
        let w = self.write;
        let mut peak = self.peak(x);
        for phase in &ODD_EIGHTHS {
            let mut acc = 0.0_f32;
            for (i, c) in phase.iter().enumerate() {
                acc += c * self.history[(w + OS_TAPS_PER_PHASE - i) % OS_TAPS_PER_PHASE];
            }
            peak = peak.max(acc.abs());
        }
        peak
    }
}

// Unity-DC sinc at i - 11 - phase, continuous Kaiser window (radius 12,
// beta 6). Same delay as the quarter phases. No additional audio buffer.
#[rustfmt::skip]
const ODD_EIGHTHS: [[f32; OS_TAPS_PER_PHASE]; 4] = [
    [-0.000443895, 0.001046000, -0.002053039, 0.003619285, -0.005942351, 0.009295927, -0.014110098, 0.021179871, -0.032286451, 0.052583556, -0.105713420, 0.974343028, 0.137219284, -0.060753014, 0.036139202, -0.023468140, 0.015621343, -0.010340242, 0.006670946, -0.004120089, 0.002385353, -0.001254347, 0.000563698, -0.000182406],
    [-0.000824642, 0.002083383, -0.004238817, 0.007643346, -0.012743104, 0.020141160, -0.030752085, 0.046194907, -0.069914311, 0.111162327, -0.206369185, 0.782362953, 0.467190609, -0.172130899, 0.098167010, -0.062878007, 0.041743215, -0.027727915, 0.018033868, -0.011279908, 0.006652711, -0.003597946, 0.001696788, -0.000615458],
    [-0.000615458, 0.001696788, -0.003597946, 0.006652711, -0.011279908, 0.018033868, -0.027727915, 0.041743215, -0.062878007, 0.098167010, -0.172130899, 0.467190609, 0.782362953, -0.206369185, 0.111162327, -0.069914311, 0.046194907, -0.030752085, 0.020141160, -0.012743104, 0.007643346, -0.004238817, 0.002083383, -0.000824642],
    [-0.000182406, 0.000563698, -0.001254347, 0.002385353, -0.004120089, 0.006670946, -0.010340242, 0.015621343, -0.023468140, 0.036139202, -0.060753014, 0.137219284, 0.974343028, -0.105713420, 0.052583556, -0.032286451, 0.021179871, -0.014110098, 0.009295927, -0.005942351, 0.003619285, -0.002053039, 0.001046000, -0.000443895],
];

#[test]
fn eighths_catch_asymmetric_click_at_existing_latency() {
    let mut old = Upsampler4x::default();
    let mut new = Upsampler4x::default();
    let mut best = (0.0_f32, 0);
    let mut quarter = 0.0_f32;
    for i in 0..32 {
        let x = match i { 0 => 0.98, 2 => -0.65, _ => 0.0 };
        quarter = quarter.max(old.peak(x));
        let v = new.peak8(x);
        if v > best.0 { best = (v, i); }
    }
    // The overshoot is between samples zero and one. The raw peak is
    // at DET_DELAY and the interpolated interval ends one sample later.
    assert_eq!(best.1, DET_DELAY + 1);
    assert!((best.0 - 0.994346).abs() < 0.00001);
    assert!(best.0 > quarter * 1.012);
    assert_eq!(LIM_DELAY, 74);
}
