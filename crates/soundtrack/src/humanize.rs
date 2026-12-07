//! A person does not play on the grid: a performance layer over the notes,
//! applied at render time, deterministic by seed. A style switches it on
//! (`[humanize]`); techno leaves it off, a repeated loop is the point there.
//!
//! - `time_ms`: each note early or late, roughly normal, this much spread;
//! - `roll_ms`: notes struck together are rolled low to high (a hand, not a block);
//! - `vel`: velocity spread, plus `swell`: a slow rise and fall over `swell_bars`,
//!   so phrases breathe instead of every bar hitting the same.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Humanize {
    #[serde(default = "d_time")]
    pub time_ms: f64,
    #[serde(default = "d_roll")]
    pub roll_ms: f64,
    #[serde(default = "d_vel")]
    pub vel: f64,
    #[serde(default)]
    pub swell: f64,
    #[serde(default = "d_bars")]
    pub swell_bars: f64,
    /// Layers left on the grid (drums by default).
    #[serde(default = "d_skip")]
    pub skip: Vec<String>,
}

fn d_time() -> f64 {
    8.0
}
fn d_roll() -> f64 {
    10.0
}
fn d_vel() -> f64 {
    6.0
}
fn d_bars() -> f64 {
    2.0
}
fn d_skip() -> Vec<String> {
    vec!["drums".into()]
}

fn mix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Uniform in -1..1 from a seed and a key.
fn unit(seed: u64, key: u64) -> f64 {
    (mix(seed ^ mix(key)) >> 11) as f64 / (1u64 << 52) as f64 - 1.0
}

/// Roughly normal, unit spread, clamped at ±2.5.
fn gauss(seed: u64, key: u64) -> f64 {
    let s: f64 = (0..3)
        .map(|k| unit(seed, key.wrapping_mul(3).wrapping_add(k)))
        .sum();
    (s / 1.0).clamp(-2.5, 2.5)
}

fn layer_key(layer: &str) -> u64 {
    layer.bytes().fold(1469598103934665603u64, |h, b| {
        (h ^ b as u64).wrapping_mul(1099511628211)
    })
}

/// Notes of one layer as `[start_s, dur_s, pitch, vel]`, in place. `bar_s` is
/// the bar length for the swell. Same seed, same notes → same performance.
pub fn apply(h: &Humanize, layer: &str, notes: &mut [[f64; 4]], seed: u64, bar_s: f64) {
    if h.skip.iter().any(|s| s == layer) || notes.is_empty() {
        return;
    }
    let lk = layer_key(layer);
    notes.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[2].total_cmp(&b[2])));
    let mut i = 0;
    while i < notes.len() {
        // a group struck together (within 1 ms on the grid)
        let t = notes[i][0];
        let mut j = i;
        while j < notes.len() && (notes[j][0] - t).abs() < 1e-3 {
            j += 1;
        }
        let gk = lk ^ ((t * 1000.0).round() as u64).wrapping_mul(0x100000001B3);
        let shift = gauss(seed, gk) * h.time_ms / 1000.0;
        let roll = h.roll_ms / 1000.0 * (0.6 + 0.4 * unit(seed, gk ^ 7).abs());
        let phase = if h.swell_bars > 0.0 && bar_s > 0.0 {
            t / (bar_s * h.swell_bars)
        } else {
            0.0
        };
        let swell = h.swell * (std::f64::consts::TAU * phase).sin();
        for (k, n) in notes[i..j].iter_mut().enumerate() {
            let start = (n[0] + shift + roll * k as f64).max(0.0);
            let end = n[0] + n[1];
            n[0] = start;
            n[1] = (end - start).max(0.03);
            let v = n[3] + swell + h.vel * gauss(seed, gk ^ (k as u64 + 11));
            n[3] = v.round().clamp(1.0, 127.0);
        }
        i = j;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h() -> Humanize {
        toml::from_str("swell = 6.0").unwrap()
    }

    #[test]
    fn it_moves_notes_a_little_the_same_way_every_time_and_leaves_drums() {
        let grid: Vec<[f64; 4]> = (0..64)
            .map(|i| [i as f64 * 0.25, 0.2, 60.0, 80.0])
            .collect();
        let mut a = grid.clone();
        apply(&h(), "arp", &mut a, 42, 2.0);
        let mut b = grid.clone();
        apply(&h(), "arp", &mut b, 42, 2.0);
        assert_eq!(a, b, "deterministic by seed");
        let off: Vec<f64> = a
            .iter()
            .zip(&grid)
            .map(|(x, g)| (x[0] - g[0]) * 1000.0)
            .collect();
        let rms = (off.iter().map(|o| o * o).sum::<f64>() / off.len() as f64).sqrt();
        assert!(rms > 3.0 && rms < 20.0, "timing spread {rms:.1} ms");
        assert!(a.iter().any(|n| n[3] != 80.0));
        let mut d = grid.clone();
        apply(&h(), "drums", &mut d, 42, 2.0);
        assert_eq!(d, grid, "drums stay on the grid");
    }

    #[test]
    fn a_chord_is_rolled_low_to_high() {
        let mut c = vec![
            [1.0, 1.0, 67.0, 80.0],
            [1.0, 1.0, 60.0, 80.0],
            [1.0, 1.0, 64.0, 80.0],
        ];
        apply(&h(), "accomp", &mut c, 7, 2.0);
        assert!(c[0][2] < c[1][2] && c[1][2] < c[2][2]);
        assert!(c[0][0] < c[1][0] && c[1][0] < c[2][0], "{c:?}");
    }
}
