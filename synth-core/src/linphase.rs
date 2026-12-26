//! Linear-phase FIR design and direct convolution.
//!
//! Used by the LinPhase EQ for mastering — where phase coherence
//! across the spectrum matters more than the millisecond of latency
//! a long FIR introduces.
//!
//! Design pipeline:
//! 1. Caller samples desired magnitude response at `N/2 + 1` bins
//!    (where N is the FIR length). Magnitudes are LINEAR, not dB.
//! 2. `design_linear_phase_fir` builds the complex spectrum (real
//!    magnitude × zero phase), inverse-FFTs to a real impulse, then
//!    applies a Hann window to suppress sidelobes.
//! 3. The result is a symmetric (linear-phase) FIR of length N. Group
//!    delay = `N/2` samples (constant across the spectrum — that's
//!    the whole point).
//!
//! DirectFirConvolver accumulates across successive output samples so
//! each lane sees the same tap order as single-sample convolution.

use realfft::num_complex::Complex;
use realfft::RealFftPlanner;

/// Build a symmetric linear-phase FIR of length `fir_len` from a
/// target magnitude response sampled at `fir_len/2 + 1` evenly-spaced
/// frequency bins (0 Hz, sr/fir_len, 2·sr/fir_len, …, Nyquist).
///
/// The magnitudes are LINEAR (not dB) — convert before calling.
/// Hann window applied at the end to keep sidelobes at -32 dB.
///
/// Group delay of the result = `fir_len / 2` samples (constant across
/// all frequencies — that's what "linear phase" means).
pub fn design_linear_phase_fir(target_mag: &[f32], fir_len: usize) -> Vec<f32> {
    let n_bins = fir_len / 2 + 1;
    assert_eq!(
        target_mag.len(),
        n_bins,
        "target_mag must have fir_len/2 + 1 entries"
    );
    // Build complex spectrum: magnitude × zero phase (real positive).
    let mut planner = RealFftPlanner::<f32>::new();
    let ifft = planner.plan_fft_inverse(fir_len);
    let mut spectrum: Vec<Complex<f32>> =
        target_mag.iter().map(|&m| Complex::new(m, 0.0)).collect();
    let mut impulse = vec![0.0f32; fir_len];
    ifft.process(&mut spectrum, &mut impulse)
        .expect("ifft input shape always correct");
    // Normalize the inverse FFT (realfft doesn't scale by 1/N).
    let inv_n = 1.0 / fir_len as f32;
    for x in impulse.iter_mut() {
        *x *= inv_n;
    }
    // The zero-phase impulse comes out centred on sample 0 with the
    // tail wrapping around to the end of the buffer. Shift by N/2
    // to centre it (now it's symmetric around sample N/2 — true
    // linear phase with group delay N/2).
    let half = fir_len / 2;
    impulse.rotate_left(half);
    // Hann window to taper the edges — without this, truncating the
    // theoretically-infinite impulse at fir_len gives Gibbs ringing
    // ~13 dB into the passband.
    let denom = (fir_len - 1).max(1) as f32;
    for (i, x) in impulse.iter_mut().enumerate() {
        let phase = std::f32::consts::PI * 2.0 * i as f32 / denom;
        let w = 0.5 - 0.5 * phase.cos();
        *x *= w;
    }
    impulse
}

/// Direct FIR with space for the previous taps and one input tile.
pub struct DirectFirConvolver {
    fir: Vec<f32>,
    history: Vec<f32>,
}

impl DirectFirConvolver {
    pub fn new(fir: Vec<f32>) -> Self {
        let n = fir.len();
        Self {
            fir,
            history: vec![0.0; n + 64],
        }
    }

    /// Swap in new coefficients. Called from the audio thread, so a length
    /// mismatch keeps the old FIR instead of panicking — a panic here would
    /// take down the host's audio callback, and the rule against panicking in
    /// `process()` does not have an exception for "this should never happen".
    pub fn replace_fir(&mut self, fir: impl AsRef<[f32]>) -> bool {
        let fir = fir.as_ref();
        if fir.len() != self.fir.len() {
            return false;
        }
        self.fir.copy_from_slice(fir);
        // Don't clear history — would click. Coefficient swap is
        // generally smooth as long as the response shape is similar.
        true
    }

    pub fn clear(&mut self) {
        for s in self.history.iter_mut() {
            *s = 0.0;
        }
    }

    pub fn fir_len(&self) -> usize {
        self.fir.len()
    }

    /// Latency in samples for a linear-phase FIR (group delay = N/2).
    pub fn latency_samples(&self) -> u32 {
        (self.fir.len() / 2) as u32
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let mut y = [0.];
        self.process_block(&[x], &mut y);
        y[0]
    }

    /// Tile across time, never across taps. The inner loop vectorizes
    /// without reassociating the sum or changing the reported latency.
    pub fn process_block(&mut self, input: &[f32], output: &mut [f32]) {
        let n = self.fir.len();
        for (x, y) in input.chunks(64).zip(output.chunks_mut(64)) {
            let m = x.len().min(y.len());
            self.history[n..n + m].copy_from_slice(&x[..m]);
            // For short remainders a scalar dot avoids a one-lane inner loop.
            if m < 4 {
                for (j, out) in y[..m].iter_mut().enumerate() {
                    let history = &self.history[j + 1..j + 1 + n];
                    *out = self.fir.iter().zip(history.iter().rev()).fold(0., |sum, (h, v)| sum + h * v);
                }
            } else {
                y[..m].fill(0.);
                for (k, &h) in self.fir.iter().enumerate() {
                    let window = &self.history[n - k..n - k + m];
                    for (out, &v) in y.iter_mut().zip(window) { *out += h * v; }
                }
            }
            self.history.copy_within(m..m + n, 0);
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_match_scalar_before_and_after_a_curve_change() {
        let mut taps: Vec<f32> = (0..2051).map(|i| (i as f32).sin()).collect();
        let mut c = DirectFirConvolver::new(taps.clone());
        let mut history = vec![0.; taps.len()];
        for size in [1, 2, 3, 7, 64, 129, 4096, 17] {
            taps.reverse();
            assert!(c.replace_fir(&taps));
            let x: Vec<f32> = (0..size).map(|i| (i as f32).cos()).collect();
            let mut y = vec![0.; size];
            c.process_block(&x, &mut y);
            for (v, got) in x.into_iter().zip(y) {
                history.rotate_right(1);
                history[0] = v;
                let want = taps.iter().zip(&history).fold(0f32, |a,(h,x)| a + h * x);
                assert_eq!(got.to_bits(), want.to_bits());
            }
        }
        c.clear();
        assert_eq!(c.process(0.), 0.);
    }

    #[test]
    fn fir_design_round_trip_flat_passes_through() {
        // Target = flat unity magnitude. FIR should be a centred
        // impulse (after windowing — Hann smooths slightly).
        let fir_len = 256;
        let target: Vec<f32> = vec![1.0; fir_len / 2 + 1];
        let fir = design_linear_phase_fir(&target, fir_len);
        assert_eq!(fir.len(), fir_len);
        // The peak should be at the centre (group delay = N/2).
        let peak_idx = fir
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
            .unwrap()
            .0;
        assert_eq!(peak_idx, fir_len / 2, "peak should be at FIR centre");
    }

    #[test]
    fn fir_is_symmetric() {
        let fir_len = 256;
        let target: Vec<f32> = (0..fir_len / 2 + 1)
            .map(|i| 1.0 + 0.5 * (i as f32 / (fir_len / 2) as f32))
            .collect();
        let fir = design_linear_phase_fir(&target, fir_len);
        // For an even-length linear-phase FIR with the peak at
        // index N/2 (our rotation strategy), the symmetry axis is
        // index N/2 itself: fir[N/2 + k] = fir[N/2 - k] for k>=1.
        // Index 0 has no mirror (it's the lone "tail" sample).
        let centre = fir_len / 2;
        for k in 1..centre {
            let a = fir[centre + k];
            let b = fir[centre - k];
            assert!(
                (a - b).abs() < 1e-4,
                "asymmetry at k={k}: fir[{}]={a}, fir[{}]={b}",
                centre + k,
                centre - k
            );
        }
    }

    #[test]
    fn convolver_impulse_response_matches_fir() {
        // Feed an impulse, output should equal the FIR samples in order.
        let fir = vec![0.1, 0.3, 0.5, 0.3, 0.1];
        let mut conv = DirectFirConvolver::new(fir.clone());
        let mut out = Vec::new();
        out.push(conv.process(1.0));
        for _ in 1..fir.len() {
            out.push(conv.process(0.0));
        }
        for (i, (a, b)) in fir.iter().zip(out.iter()).enumerate() {
            assert!((a - b).abs() < 1e-6, "impulse mismatch at {i}: {a} vs {b}");
        }
    }

    #[test]
    fn convolver_silence_in_silence_out() {
        let fir = vec![0.1, 0.3, 0.5, 0.3, 0.1];
        let mut conv = DirectFirConvolver::new(fir);
        for _ in 0..100 {
            assert_eq!(conv.process(0.0), 0.0);
        }
    }
}
