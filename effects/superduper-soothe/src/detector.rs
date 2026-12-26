//! Streaming Soothe side analysis. Pass one stereo mid per audio frame.
//! All lengths and clocks derive from the integer host rate. No lookahead.
use std::f64::consts::TAU;

pub const BANDS: usize = 24;
const HOP_HZ: u64 = 200;
const TICK_HZ: u64 = 3000;
const TICKS_PER_HOP: u64 = TICK_HZ / HOP_HZ;
const RAMP_HOPS: u64 = HOP_HZ / 10;
const HALO: usize = 18;
// Cover 100 Hz through 16 kHz and the two 3/4-octave margins.
const FIRST: i32 = -80 - HALO as i32;
const CELLS: usize = 96 + HALO + 1 + (-FIRST) as usize;
pub type Gains = [f32; BANDS];

/// The adapter owns its plan, output and scratch. No allocation or scaling.
/// Write |DFT[k]|^2 for k = 0..=N/2. Input may be destroyed.
pub trait PowerFft {
    fn powers(&mut self, input: &mut [f32], bins: &mut [f64]);
}

/// Nearest integer to 42 2/3 ms (16/375 seconds).
pub fn window_len(sr: u32) -> usize {
    ((sr as u64 * 16 + 187) / 375) as usize
}

#[derive(Clone, Copy)]
pub struct Controls {
    /// Positive per-bell ceiling in dB. Mix and output remain in the host.
    pub amount: f32,
    /// Signed threshold in dB, e.g. -6.
    pub sens: f32,
    /// Set to 3.0 for all seven factory presets (Sharp).
    pub ratio: f32,
}
impl Controls {
    #[cfg(test)]
    pub const RING_HUNTER: Self = Self {
        amount: 7.,
        sens: -6.,
        ratio: 3.,
    };
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Hold,
    Tick,
    /// Tick 15 of 15. Read gains here for the CSV, before the next FFT.
    HopEnd,
}

#[derive(Clone, Copy)]
struct Edge {
    k: usize,
    frac: f64,
}
impl Edge {
    fn new(bin: f64, n: usize) -> Self {
        let x = (bin + 0.5).clamp(1., (n / 2) as f64);
        Self {
            k: x as usize,
            frac: x.fract(),
        }
    }
    fn at(self, sum: &[f64], bins: &[f64]) -> f64 {
        sum[self.k] + self.frac * bins[self.k]
    }
}
#[derive(Clone, Copy, Default)]
struct Projection {
    cell: usize,
    left: usize,
    weights: [f64; 2],
}

pub struct Detector<F> {
    fft: F,
    sr: u32,
    history: Vec<f32>,
    win: Vec<f32>,
    frame: Vec<f32>,
    bins: Vec<f64>,
    prefix: Vec<f64>,
    edges: [(Edge, Edge); CELLS],
    scale: f64,
    retention: f64,
    power: [f64; CELLS],
    map: [Projection; CELLS],
    used: usize,
    centres: [f64; BANDS],
    head: usize,
    origin: usize,
    sample: u64,
    tick: u64,
    next: u64,
    first: u64,
    goal: [f64; BANDS],
    state: [f64; BANDS],
    db: Gains,
    attack: f64,
    release: f64,
}
fn hz(i: usize) -> f64 {
    1000. * ((i as i32 + FIRST) as f64 / 24.).exp2()
}

/// Positive attenuation of a -1 dB peaking EQ evaluated on the unit circle.
fn response(f: f64, centre: f64, q: f64, rate: f64) -> f64 {
    let w = TAU * centre / rate;
    let (s, c) = (TAU * f / rate).sin_cos();
    let re2 = (c - w.cos()).powi(2);
    let im2 = (s * w.sin() / (2. * q)).powi(2);
    let a2 = 10f64.powf(-1. / 20.);
    10. * ((re2 + im2 / a2) / (re2 + im2 * a2)).log10()
}

/// Discard two extremes on either side without subtracting large peaks
/// from a running total. Only the four outer order statistics are retained.
fn trimmed(x: &[f64]) -> f64 {
    let mut ends = [x[0], x[2], x[4], x[6]];
    ends.sort_unstable_by(f64::total_cmp);
    let [mut lo, mut l, mut h, mut hi] = ends;
    let mut sum = 0.;
    for &v in x[8..37].iter().step_by(2) {
        sum += v.max(l).min(h);
        l = l.min(lo.max(v));
        lo = lo.min(v);
        h = h.max(hi.min(v));
        hi = hi.max(v);
    }
    sum / 15.
}

impl<F: PowerFft> Detector<F> {
    /// Starts at Ring Hunter geometry and timing. Set other presets before frame 0.
    pub fn new(sr: u32, fft: F) -> Self {
        assert!(sr >= 8000);
        let n = window_len(sr);
        let m = n / 2 + 1;
        let width = 2f64.powf(1. / 24.) - 2f64.powf(-1. / 24.);
        let edges = std::array::from_fn(|i| {
            let f = hz(i) * n as f64 / sr as f64;
            (
                Edge::new(f * (1. - 0.5 * width), n),
                Edge::new(f * (1. + 0.5 * width), n),
            )
        });
        let mut d = Self {
            sr,
            fft,
            history: vec![0.; n],
            frame: vec![0.; n],
            bins: vec![0.; m],
            prefix: vec![0.; m],
            win: (0..n)
                .map(|k| (0.5 - 0.5 * (TAU * k as f64 / (n - 1) as f64).cos()) as f32)
                .collect(),
            scale: 1. / (0.1875 * (n * n) as f64),
            retention: (-0.005_f64 / 0.320).exp(),
            edges,
            power: [0.; CELLS],
            map: [Projection::default(); CELLS],
            used: 0,
            centres: [0.; BANDS],
            head: 0,
            origin: 0,
            sample: 0,
            tick: 0,
            next: 0,
            first: 0,
            goal: [0.; BANDS],
            state: [0.; BANDS],
            db: [0.; BANDS],
            attack: 0.,
            release: 0.,
        };
        while (d.first * sr as u64 + HOP_HZ / 2) / HOP_HZ + 1 < n as u64 {
            d.first += 1;
        }
        d.geometry(1000., 8000., 11.);
        d.times(4., 50.);
        d
    }
    pub fn reset(&mut self) {
        self.history.fill(0.);
        self.power.fill(0.);
        self.goal.fill(0.);
        self.state.fill(0.);
        self.db.fill(0.);
        self.head = 0;
        self.origin = 0;
        self.frame.fill(0.);
        self.sample = 0;
        self.tick = 0;
        self.next = 0;
    }
    pub fn times(&mut self, attack_ms: f32, release_ms: f32) {
        let pole = |ms: f32| (-1000. / (TICK_HZ as f64 * ms.max(0.01) as f64)).exp();
        self.attack = pole(attack_ms);
        self.release = pole(release_ms);
    }
    /// Update only when the host changes the band geometry. Preserve history.
    pub fn geometry(&mut self, lo: f32, hi: f32, q: f32) {
        let sr = self.sr as f64;
        let lo = lo.clamp(100., 2000.) as f64;
        let hi = (hi.clamp(700., 16000.) as f64).max(lo + 1.).min(0.45 * sr);
        let q = q.clamp(2., 12.) as f64;
        self.centres = std::array::from_fn(|i| lo * (hi / lo).powf(i as f64 / 23.));
        self.used = 0;
        for i in HALO..CELLS - HALO {
            let f = hz(i);
            if !(lo..=hi).contains(&f) {
                continue;
            }
            let pos = (23. * (f / lo).ln() / (hi / lo).ln()).clamp(0., 23.);
            let b = (pos as usize).min(22);
            let t = pos - b as f64;
            let norm = (1. - t) * response(f, self.centres[b], q, sr)
                + t * response(f, self.centres[b + 1], q, sr);
            self.map[self.used] = Projection {
                cell: i,
                left: b,
                weights: [(1. - t) / norm, t / norm],
            };
            self.used += 1;
        }
    }
    pub fn centres(&self) -> &[f64; BANDS] {
        &self.centres
    }
    pub fn gains(&self) -> &Gains {
        &self.db
    }

    // Prepare one fifteenth of the upcoming window at each tick. At
    // phase j only the remaining ~5 ms of input is incomplete. Because the
    // window is longer than a hop, every index we read has already arrived.
    // origin is the ring index of the upcoming window's first sample.
    fn prepare(&mut self, phase: u64) {
        let n = self.frame.len();
        let part = if phase == 0 { TICKS_PER_HOP } else { phase } as usize;
        let a = n * (part - 1) / TICKS_PER_HOP as usize;
        let b = n * part / TICKS_PER_HOP as usize;
        let offset = (self.origin + a) % n;
        let split = a + (n - offset).min(b - a);
        self.frame[a..split].copy_from_slice(&self.history[offset..offset + split - a]);
        self.frame[split..b].copy_from_slice(&self.history[..b - split]);
        for (v, w) in self.frame[a..b].iter_mut().zip(&self.win[a..b]) {
            *v *= w;
        }
    }

    fn analyze(&mut self, p: Controls) {
        self.fft.powers(&mut self.frame, &mut self.bins);
        let mut sum = 0.;
        for (s, v) in self.prefix.iter_mut().zip(&mut self.bins) {
            *s = sum;
            if !v.is_finite() {
                *v = 0.;
            }
            sum += *v;
        }
        for (e, &(lo, hi)) in self.power.iter_mut().zip(&self.edges) {
            let v = (hi.at(&self.prefix, &self.bins) - lo.at(&self.prefix, &self.bins)).max(0.);
            *e = self.retention * *e + (1. - self.retention) * self.scale * v;
        }
        self.goal.fill(0.);
        let hop = self.tick / TICKS_PER_HOP;
        if hop <= self.first {
            return;
        }
        let ramp = ((hop - self.first) as f64 / (RAMP_HOPS - self.first) as f64).min(1.);
        let cap = p.amount.max(0.) as f64;
        for m in &self.map[..self.used] {
            let band = self.power[m.cell].max(1e-18);
            let base = trimmed(&self.power[m.cell - HALO..=m.cell + HALO]).max(1e-18);
            let contrast = 10. * (band / base).log10() + p.sens as f64;
            let depth = (p.ratio as f64 * contrast).max(0.).min(cap);
            for (j, w) in m.weights.iter().enumerate() {
                let g = &mut self.goal[m.left + j];
                *g = g.max(depth * w);
            }
        }
        for v in &mut self.goal {
            *v = v.min(cap) * ramp;
        }
    }

    /// Call before filtering the same frame. A signed key cut enters the
    /// one shared follower on every tick, independent of the startup ramp.
    #[inline]
    pub fn push(&mut self, mid: f32, p: Controls, key: &Gains) -> Step {
        self.history[self.head] = if mid.is_finite() { mid } else { 0. };
        self.head += 1;
        if self.head == self.history.len() {
            self.head = 0;
        }
        self.sample += 1;
        if self.sample - 1 != self.next {
            return Step::Hold;
        }
        let phase = self.tick % TICKS_PER_HOP;
        if self.tick != 0 {
            self.prepare(phase);
        }
        if phase == 0 {
            // The initial frame is all zero (the last Hann weight is zero).
            self.analyze(p);
            let next_end = ((self.tick + TICKS_PER_HOP) * self.sr as u64 + TICK_HZ / 2) / TICK_HZ;
            self.origin = ((next_end + 1) % self.history.len() as u64) as usize;
        }
        for (i, &k) in key.iter().enumerate() {
            let duck = if k.is_finite() { k.min(0.) } else { 0. };
            let target = (duck as f64 - self.goal[i]).max(-48.);
            let v = &mut self.state[i];
            let a = if target < *v {
                self.attack
            } else {
                self.release
            };
            *v = target + (*v - target) * a;
            self.db[i] = *v as f32;
        }
        self.tick += 1;
        self.next = (self.tick * self.sr as u64 + TICK_HZ / 2) / TICK_HZ;
        if self.tick % TICKS_PER_HOP == 0 {
            Step::HopEnd
        } else {
            Step::Tick
        }
    }
}
