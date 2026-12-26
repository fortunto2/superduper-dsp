//! ITU-R BS.1770-4 loudness measurement — K-weighted LUFS + true-peak.
//!
//! Reference: ITU-R BS.1770-4 "Algorithms to measure audio programme
//! loudness and true-peak audio level" (2015 + 2017 corrigenda).
//!
//! K-weighting uses a high shelf and a high pass at the stream rate.
//!
//! Provides:
//! - `KWeighting` — per-channel two-biquad pre-filter
//! - `LoudnessMeter` — Momentary (400 ms) + Short-term (3 s) +
//!   Integrated (gated full-program) loudness, all in LUFS
//! - `TruePeakDetector` — 4× sinc upsample + max sample,
//!   results in dBTP
//!
//! No third-party dependencies on purpose (only the dependency-free
//! `superduper-dsp-core` for its `Biquad`): the plugins reach it through
//! `superduper_synth_core::loudness` (a re-export), and offline/video tools
//! use this crate directly without pulling fundsp/realfft/wide.

pub use superduper_dsp_core::Biquad;

/// K-weighting filter — two biquads per channel: stage 1 is a
/// high-shelf at 1681 Hz (+4 dB), stage 2 is a high-pass at 38 Hz.
#[derive(Default, Clone)]
pub struct KWeighting {
    pub stage1: Biquad,
    pub stage2: Biquad,
}

impl KWeighting {
    pub fn for_sample_rate(sr: f32) -> Self {
        let mut k = KWeighting::default();
        k.set_sample_rate(sr);
        k
    }

    pub fn set_sample_rate(&mut self, sr: f32) {
        // Same bilinear transform as sdsp-chain check. RLB uses [1, -2, 1].
        let k = (std::f64::consts::PI * 1681.974450955533 / sr as f64).tan();
        let v = 10f64.powf(3.999843853973347 / 20.0);
        let u = v.powf(0.4996667741545416);
        let d = k / 0.7071752369554196;
        self.stage1.normalise(
            (v + u*d + k*k) as f32, (2.0*(k*k-v)) as f32, (v - u*d + k*k) as f32,
            (1.0 + d + k*k) as f32, (2.0*(k*k-1.0)) as f32, (1.0 - d + k*k) as f32,
        );
        let k = (std::f64::consts::PI * 38.13547087602444 / sr as f64).tan();
        let d = k / 0.5003270373238773;
        let a = 1.0 + d + k*k;
        self.stage2.normalise(1.0, -2.0, 1.0, 1.0,
            (2.0*(k*k-1.0)/a) as f32, ((1.0 - d + k*k)/a) as f32);
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        self.stage2.process(self.stage1.process(x))
    }
}

/// Mean-square loudness measurement — a sliding window of K-weighted
/// power that the meter samples each block to produce Momentary
/// (400 ms) and Short-term (3 s) loudness.
///
/// 20 ms updates for momentary maxima, 400 ms gating windows every 100 ms.
pub struct LoudnessMeter {
    sr: f32,
    k_l: KWeighting,
    k_r: KWeighting,
    /// Per-20 ms accumulator: sum of squared K-weighted samples
    /// across L + R. Resets every 20 ms worth of samples.
    block_sum: f64,
    block_samples_remaining: u32,
    block_size: u32,
    /// Circular buffer of the last 150 × 20 ms block sums (covers the
    /// 3 s short-term window). Block 149 = newest, block 0 = oldest.
    block_history: Vec<f64>,
    /// Sub-block index in the 100 ms gate hop.
    hop_phase: usize,
    /// Total K-weighted power accumulator across the entire program
    /// (for integrated loudness). Gated at -70 LUFS absolute + -10 LU
    /// relative.
    /// Integrated loudness as a histogram of block levels, not a list of them.
    ///
    /// The list version pushed one f64 per 100 ms block and grew to 288 KB over
    /// an hour — and every push that hit the Vec's capacity allocated, on the
    /// audio thread, inside process(). A histogram is what libebur128 and
    /// ffmpeg use: fixed memory, no allocation, and the gating maths works the
    /// same because it only ever needs sums and counts.
    ///
    /// One bin per 0.1 LU from -70 (the absolute gate) to +20 LUFS.
    histogram: [u32; HISTOGRAM_BINS],
}

const ABSOLUTE_GATE_LUFS: f32 = -70.0;
const RELATIVE_GATE_LU: f32 = -10.0;

impl LoudnessMeter {
    pub fn new(sample_rate: f32) -> Self {
        let block_size = (sample_rate * 0.02).round() as u32; // 20 ms
        Self {
            sr: sample_rate,
            k_l: KWeighting::for_sample_rate(sample_rate),
            k_r: KWeighting::for_sample_rate(sample_rate),
            block_sum: 0.0,
            block_samples_remaining: block_size,
            block_size,
            block_history: Vec::with_capacity(150),
            hop_phase: 0,
            histogram: [0; HISTOGRAM_BINS],
        }
    }

    pub fn reset(&mut self) {
        self.k_l.stage1.clear();
        self.k_l.stage2.clear();
        self.k_r.stage1.clear();
        self.k_r.stage2.clear();
        self.block_sum = 0.0;
        self.block_samples_remaining = self.block_size;
        self.block_history.clear();
        self.hop_phase = 0;
        self.histogram = [0; HISTOGRAM_BINS];
    }

    pub fn sample_rate(&self) -> f32 {
        self.sr
    }

    /// Returns true when a 20 ms block
    /// boundary just rolled over (caller can poll meters at this rate
    /// to avoid per-sample read overhead).
    /// Mono feed — one K-filter, one channel of power.
    /// Exists because the limiter's mono branch used to call
    /// `process_stereo(x, x)` and pay for two identical filter chains.
    #[inline]
    pub fn process_mono(&mut self, x: f32) -> bool {
        let k = self.k_l.process(x);
        self.block_sum += (k as f64) * (k as f64);
        self.block_samples_remaining -= 1;
        if self.block_samples_remaining == 0 {
            self.commit_block();
            true
        } else {
            false
        }
    }

    #[inline]
    pub fn process_stereo(&mut self, l: f32, r: f32) -> bool {
        let kl = self.k_l.process(l);
        let kr = self.k_r.process(r);
        // BS.1770-4 §5.6 — sum-of-squares across channels with
        // per-channel weighting (L = R = 1.0 for stereo).
        self.block_sum += (kl * kl + kr * kr) as f64;
        self.block_samples_remaining -= 1;
        if self.block_samples_remaining == 0 {
            self.commit_block();
            true
        } else {
            false
        }
    }

    fn commit_block(&mut self) {
        // BS.1770-4 §5.6: per-channel mean squares are SUMMED (G_L = G_R = 1),
        // not averaged — divide by samples-per-channel only. The old `* 2.0`
        // (channel averaging) read 3.01 dB low on stereo and mis-calibrated
        // every master chain downstream (EBU 3341 case 1 regression test).
        let mean_square = self.block_sum / self.block_size as f64;
        // History buffer of the most recent 150 blocks (Short-term).
        if self.block_history.len() >= 150 {
            self.block_history.remove(0);
        }
        self.block_history.push(mean_square);
        self.hop_phase = (self.hop_phase + 1) % 5;
        let n = self.block_history.len();
        if self.gate_complete() {
            let power = self.block_history[n-20..].iter().sum::<f64>() / 20.0;
            if let Some(bin) = histogram_bin(power) {
                self.histogram[bin] = self.histogram[bin].saturating_add(1);
            }
        }
        self.block_sum = 0.0;
        self.block_samples_remaining = self.block_size;
    }

    /// Check immediately after process_mono/stereo returns true.
    /// The first complete gate spans 400 ms, further gates hop by 100 ms.
    pub fn gate_complete(&self) -> bool {
        self.hop_phase == 0 && self.block_history.len() >= 20
    }

    /// Momentary loudness — last 400 ms (20 blocks), LUFS. Returns
    /// `-100.0` when no samples have been processed yet.
    pub fn momentary_lufs(&self) -> f32 {
        let n = self.block_history.len().min(20);
        if n == 0 {
            return -100.0;
        }
        let start = self.block_history.len() - n;
        let sum: f64 = self.block_history[start..].iter().sum();
        let avg = sum / n as f64;
        mean_square_to_lufs(avg)
    }

    /// Short-term loudness — last 3 s (150 blocks), LUFS.
    pub fn short_term_lufs(&self) -> f32 {
        let n = self.block_history.len();
        if n == 0 {
            return -100.0;
        }
        let sum: f64 = self.block_history.iter().sum();
        let avg = sum / n as f64;
        mean_square_to_lufs(avg)
    }

    /// Integrated loudness — gated full-program LUFS-I. Implements
    /// the two-stage gate from BS.1770-4 §5.7: drop blocks below the
    /// absolute gate (-70 LUFS), compute mean, then drop blocks below
    /// `mean - 10 LU`, recompute. Empty / silent inputs → -100.0.
    pub fn integrated_lufs(&self) -> f32 {
        // Stage 1: everything above the absolute gate. Each bin contributes its
        // centre's mean-square, weighted by how many blocks landed in it.
        let (sum1, count1) = self.histogram_sum_above(0);
        if count1 == 0 {
            return -100.0;
        }
        let stage1_lufs = mean_square_to_lufs(sum1 / count1 as f64);

        // Stage 2: re-gate at 10 LU below that mean.
        let rel_gate_lufs = stage1_lufs + RELATIVE_GATE_LU;
        let first_bin = match histogram_bin(lufs_to_mean_square(rel_gate_lufs)) {
            Some(b) => b,
            // Gate below the histogram's floor — nothing more to drop.
            None if rel_gate_lufs < ABSOLUTE_GATE_LUFS => 0,
            None => return stage1_lufs,
        };
        let (sum2, count2) = self.histogram_sum_above(first_bin);
        if count2 == 0 {
            return stage1_lufs;
        }
        mean_square_to_lufs(sum2 / count2 as f64)
    }

    /// (sum of mean-squares, block count) for every bin from `first` up.
    fn histogram_sum_above(&self, first: usize) -> (f64, u64) {
        let mut sum = 0.0;
        let mut count = 0u64;
        for (bin, &n) in self.histogram.iter().enumerate().skip(first) {
            if n == 0 {
                continue;
            }
            sum += bin_mean_square(bin) * n as f64;
            count += n as u64;
        }
        (sum, count)
    }
}

/// Bin width in LU, and the range covered. -70 LUFS is the absolute gate, so
/// anything below it is dropped rather than binned.
const HISTOGRAM_BIN_LU: f64 = 0.1;
const HISTOGRAM_BINS: usize = 900; // -70 .. +20 LUFS

/// Which bin a block's mean-square falls in, or None if below the gate.
fn histogram_bin(mean_square: f64) -> Option<usize> {
    if mean_square <= 0.0 {
        return None;
    }
    let lufs = mean_square_to_lufs(mean_square) as f64;
    if lufs < ABSOLUTE_GATE_LUFS as f64 {
        return None;
    }
    let idx = ((lufs - ABSOLUTE_GATE_LUFS as f64) / HISTOGRAM_BIN_LU) as usize;
    Some(idx.min(HISTOGRAM_BINS - 1))
}

/// The mean-square at the centre of a bin.
fn bin_mean_square(bin: usize) -> f64 {
    let lufs = ABSOLUTE_GATE_LUFS as f64 + (bin as f64 + 0.5) * HISTOGRAM_BIN_LU;
    lufs_to_mean_square(lufs as f32)
}

#[inline]
fn mean_square_to_lufs(ms: f64) -> f32 {
    if ms <= 1e-12 {
        return -100.0;
    }
    -0.691 + 10.0 * (ms.log10() as f32)
}

#[inline]
fn lufs_to_mean_square(lufs: f32) -> f64 {
    10f64.powf(((lufs + 0.691) / 10.0) as f64)
}

/// True-peak detector — per ITU-R BS.1770-4 Annex 2: 4× oversampling
/// with a polyphase windowed-sinc FIR (24 taps per phase), tracks the max
/// absolute interpolated sample in dBTP.
///
/// The first implementation "interpolated" linearly — but a linear
/// interpolation between two samples is bounded by their maximum, so it
/// could never see an inter-sample peak at all (it was a plain sample-peak
/// meter). Heavily limited masters true-peak 0.5–1 dB above their sample
/// ceiling, which is exactly what it missed.
///
/// 12 taps was the second try, and it UNDER-reported — the dangerous
/// direction, because the listener gets the clipping the meter promised
/// wasn't there. Measured against a ×32 band-limited reconstruction
/// (deviation from truth, minus = under-report):
///
/// ```text
///                            12@0.92  12@1.0   24@0.92  48@1.0
/// tanh clip, 0.94 Nyquist     -0.230   -0.067   +0.203   -0.876
/// a real limited master       -0.041   -0.068   -0.028   +0.086
/// sine fs/4 (analytic oracle) +0.005   -0.041   -0.004   +0.000
/// ```
///
/// 24 taps at the same 0.92 bandwidth is the closest of the eight tested,
/// and a second seat (an independent C++ implementation on a different
/// signal) put it at -0.162 dB against a ×32 band-limited reconstruction,
/// versus -0.572 for 12 taps.
///
/// Read the table as "these signals", not "these filters". The 48-tap
/// column above under-reports by 0.876 dB here, yet over-reports by
/// 2.296 dB on the other seat's aliased clip — same filter, opposite
/// sign, because the signal differs. What survives across both stands is
/// narrower and is the only claim worth trusting: **12 taps errs
/// downward on high-frequency material**, and downward is the dangerous
/// direction, since the listener gets clipping the meter promised was
/// not there.
///
/// A cheap-plus-wide two-arm scheme (switch filters when energy above
/// 0.92 Nyquist is high) was proposed and rejected: 24 taps costs twice
/// 12 and a seventh of 48, and a switching threshold is one more thing
/// to calibrate wrong. Revisit if a signal turns up where 24@0.92
/// under-reports by more than 0.3 dB; none of those tested does.
const TP_TAPS: usize = 24;

pub struct TruePeakDetector {
    peak: f32,
    // Polyphase taps for fractional offsets k/4, k = 1..3 (k = 0 is the raw
    // sample itself). Windowed sinc, DC-normalized per phase.
    phases: [[f32; TP_TAPS]; 3],
    hist_l: [f32; TP_TAPS],
    hist_r: [f32; TP_TAPS],
    pos: usize,
}

impl TruePeakDetector {
    pub fn new() -> Self {
        let mut phases = [[0.0f32; TP_TAPS]; 3];
        for (k, phase) in phases.iter_mut().enumerate() {
            let frac = (k + 1) as f64 * 0.25;
            let mut sum = 0.0f64;
            for (m, tap) in phase.iter_mut().enumerate() {
                // Interpolation point sits `frac` after the centre tap
                // (newest sample = index 0 in read order, see process_stereo).
                let x = m as f64 - (TP_TAPS as f64 / 2.0 - 1.0 + frac);
                // Slightly band-limited sinc (0.92 × Nyquist): a full-band
                // short windowed sinc rings > +1 dB on synthetic Nyquist
                // content; 0.92 tames the ringing with negligible effect on
                // program material (matches ffmpeg ebur128 within ~0.2 dB).
                // Kept at 24 taps: see the table above — widening the band
                // helps the synthetic clip and hurts real masters, so the
                // bandwidth stays and the length is what changed.
                const BW: f64 = 0.92;
                let sinc = if x.abs() < 1e-12 {
                    BW
                } else {
                    (core::f64::consts::PI * BW * x).sin() / (core::f64::consts::PI * x)
                };
                // Hann window over the 12-tap span, centred on the
                // interpolation point.
                let u = x / (TP_TAPS as f64 / 2.0);
                let w = if u.abs() >= 1.0 {
                    0.0
                } else {
                    0.5 * (1.0 + (core::f64::consts::PI * u).cos())
                };
                *tap = (sinc * w) as f32;
                sum += sinc * w;
            }
            for tap in phase.iter_mut() {
                *tap /= sum as f32;
            }
        }
        Self {
            peak: 0.0,
            phases,
            hist_l: [0.0; TP_TAPS],
            hist_r: [0.0; TP_TAPS],
            pos: 0,
        }
    }

    pub fn reset(&mut self) {
        self.peak = 0.0;
        self.hist_l = [0.0; TP_TAPS];
        self.hist_r = [0.0; TP_TAPS];
        self.pos = 0;
    }

    #[inline]
    pub fn process_stereo(&mut self, l: f32, r: f32) {
        self.feed(l, r, false, true, true)
    }

    /// Mono feed — same interpolator, half the MACs of `process_stereo(x, x)`.
    /// Exists because the limiter's mono branch used to pay for two identical
    /// convolutions of the same sample.
    #[inline]
    pub fn process_mono(&mut self, x: f32) {
        self.feed(x, 0.0, true, true, true)
    }

    #[inline]
    fn feed(&mut self, l: f32, r: f32, mono: bool, sample: bool, interpolate: bool) {
        // Raw-sample peak (phase 0 of the interpolator).
        let raw = if mono { l.abs() } else { l.abs().max(r.abs()) };
        if sample && raw > self.peak {
            self.peak = raw;
        }
        // Push into the ring history.
        self.hist_l[self.pos] = l;
        self.hist_r[self.pos] = if mono { 0.0 } else { r };
        self.pos = (self.pos + 1) % TP_TAPS;
        if !interpolate { return; }
        // Inter-sample estimates at t = 1/4, 2/4, 3/4 between history
        // samples via the polyphase FIR. Read order: m = 0 is the newest.
        for phase in &self.phases {
            let mut al = 0.0f32;
            let mut ar = 0.0f32;
            for (m, tap) in phase.iter().enumerate() {
                let idx = (self.pos + TP_TAPS - 1 - m) % TP_TAPS;
                al += self.hist_l[idx] * tap;
                if !mono {
                    ar += self.hist_r[idx] * tap;
                }
            }
            let p = if mono { al.abs() } else { al.abs().max(ar.abs()) };
            if p > self.peak {
                self.peak = p;
            }
        }
    }

    /// End of a finite stream. Complete delayed intervals with silence.
    pub fn finish(mut self) -> f32 {
        for _ in 0..TP_TAPS / 2 { self.process_stereo(0., 0.); }
        self.dbtp()
    }

    /// Score [start, end) in a file. A phase emitted at frame t belongs to
    /// the interval starting at t - delay. Neither shoulder contributes raw peaks.
    pub fn section(l: &[f64], r: &[f64], start: usize, end: usize) -> f32 {
        let mut tp = Self::new();
        let delay = TP_TAPS / 2;
        if start == 0 && end == l.len() && end == r.len() {
            for (&a, &b) in l.iter().zip(r) { tp.process_stereo(a as f32, b as f32); }
            return tp.finish();
        }
        for i in start.saturating_sub(delay - 1)..end + delay {
            let at = |x: &[f64]| x.get(i).copied().unwrap_or_default() as f32;
            tp.feed(at(l), at(r), false, (start..end).contains(&i), start == 0 || i >= start + delay);
        }
        tp.dbtp()
    }

    /// Current true-peak in dBTP (decibels relative to full scale,
    /// true-peak weighted). Returns `-INF` for never-non-zero input.
    pub fn dbtp(&self) -> f32 {
        if self.peak <= 1e-9 {
            f32::NEG_INFINITY
        } else {
            20.0 * self.peak.log10()
        }
    }

    pub fn reset_peak(&mut self) {
        self.peak = 0.0;
    }
}

impl Default for TruePeakDetector {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// BS.1770-4 calibration: a 1 kHz sine at -23 dBFS RMS **per channel**
    /// on both channels sums across channels (§5.6, G_L = G_R = 1) →
    /// -23 + 3.01 ≈ -20 LUFS. (The old expectation of -23 encoded the
    /// channel-averaging bug; EBU 3341's "-23 dBFS stereo sine → -23 LUFS"
    /// uses the AES-17 convention where -23 dBFS means amplitude 10^(-23/20),
    /// i.e. -26 dBFS RMS per channel — see the tests/dsp_blocks.rs case.)
    #[test]
    fn calibration_1khz_minus23_dbfs() {
        let sr = 48000.0;
        let mut meter = LoudnessMeter::new(sr);
        // Sine at -23 dBFS RMS → peak = -20 dBFS = 0.1
        let amp = 10f32.powf(-20.0 / 20.0);
        // Run 3 seconds.
        let n = (sr * 3.0) as usize;
        for i in 0..n {
            let s = (i as f32 / sr * std::f32::consts::TAU * 1000.0).sin() * amp;
            meter.process_stereo(s, s);
        }
        let stl = meter.short_term_lufs();
        assert!(
            (stl - (-20.0)).abs() < 0.5,
            "expected ~-20 LUFS for stereo 1 kHz / -23 dBFS RMS per channel, got {stl}"
        );
    }

    #[test]
    fn silence_reads_neg_infinity_then_lo() {
        let mut meter = LoudnessMeter::new(48000.0);
        for _ in 0..48000 {
            meter.process_stereo(0.0, 0.0);
        }
        let m = meter.momentary_lufs();
        assert!(m < -90.0, "silence should be ≤ -90 LUFS, got {m}");
    }

    #[test]
    fn true_peak_above_sample_peak() {
        // A high-frequency square wave alternating ±1.0 will have
        // sample peak = 1.0 but true peak should exceed it via the
        // 4× upsample.
        let mut tp = TruePeakDetector::new();
        for i in 0..1000 {
            let s = if i % 2 == 0 { 1.0 } else { -1.0 };
            tp.process_stereo(s, s);
        }
        // A ±1 Nyquist square is pathological: its bandlimited
        // reconstruction peaks at exactly 1.0, but every finite
        // interpolator rings some. Require: never UNDER the sample peak,
        // and ringing bounded (≤ +1 dB with the 0.92-band sinc).
        let db = tp.dbtp();
        assert!(
            (-0.1..=1.0).contains(&db),
            "Nyquist square should read 0..+1 dBTP, got {db}"
        );
    }

    #[test]
    fn integrated_gates_silence() {
        let sr = 48000.0;
        let mut meter = LoudnessMeter::new(sr);
        // 1 s of -23 dBFS sine.
        let amp = 10f32.powf(-20.0 / 20.0);
        for i in 0..(sr as usize) {
            let s = (i as f32 / sr * std::f32::consts::TAU * 1000.0).sin() * amp;
            meter.process_stereo(s, s);
        }
        // Then 1 s of silence.
        for _ in 0..(sr as usize) {
            meter.process_stereo(0.0, 0.0);
        }
        let i_lufs = meter.integrated_lufs();
        // Silence is below the -70 LUFS absolute gate → integrated
        // should still reflect the loud sine portion (≈ -20 LUFS with
        // correct BS.1770 channel summation).
        assert!(
            (i_lufs - (-20.0)).abs() < 1.5,
            "integrated should ignore silence, expected ~-20 LUFS, got {i_lufs}"
        );
    }

    #[test]
    fn staggered_tone_and_long_pause() {
        let mut m = LoudnessMeter::new(48000.0);
        let mut peak = -100.0_f32;
        for n in 0..48000 {
            let x = if (1920..21120).contains(&n) {
                10f32.powf(-23.0/20.0) * (std::f32::consts::TAU*(n%48) as f32/48.0).sin()
            } else { 0.0 };
            if m.process_stereo(x,x) { peak = peak.max(m.momentary_lufs()); }
        }
        assert!((peak + 23.0).abs() < 0.1);
        m.reset();
        for n in 0..(28*48000) {
            let db = match n {
                144000..=148799 => -23.0,
                1108800..=1132799 => -30.0,
                _ => -200.0,
            };
            let x = 10f32.powf(db/20.0) * (std::f32::consts::TAU*(n%48) as f32/48.0).sin();
            m.process_stereo(x,x);
        }
        assert!((m.integrated_lufs() + 30.786).abs() < 0.1);
    }
}
