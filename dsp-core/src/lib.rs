//! SuperDuper DSP core: the primitives shared by synth-core (every plugin), the loudness meter
//! and the restoration DSP, so each lives in exactly one place.
//!
//! - [`Biquad`]: RBJ cookbook biquad, DF2T.
//! - [`LatencyDelay`]: fixed integer-sample delay for latency-matched dry paths.
//! - [`finite_or_zero`]: the input guard of every block that keeps state.
//! - [`spectral`] (feature `stft`): the streaming STFT overlap-add processor on realfft.

mod biquad;
mod delay;
#[cfg(feature = "stft")]
pub mod spectral;

pub use biquad::Biquad;
pub use delay::LatencyDelay;

/// `x`, or 0 when it is NaN or infinite. Put it where audio enters a block with memory: one bad
/// sample stays in a filter, envelope or phase accumulator until the plugin is reactivated.
/// A finite sample passes through bit for bit.
#[inline]
pub fn finite_or_zero(x: f32) -> f32 {
    if x.is_finite() { x } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::finite_or_zero;

    #[test]
    fn finite_or_zero_drops_only_the_non_finite() {
        for x in [f32::NAN, -f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert_eq!(finite_or_zero(x).to_bits(), 0.0f32.to_bits());
        }
        for x in [0.0, -0.0, 0.3, -1.0, f32::MIN_POSITIVE / 2.0, f32::MAX, f32::MIN] {
            assert_eq!(finite_or_zero(x).to_bits(), x.to_bits(), "{x} must pass bit for bit");
        }
    }
}
