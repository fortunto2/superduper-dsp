//! Extreme time-stretch smear — the PaulStretch algorithm, live.
//!
//! Paul Nasca's insight: to stretch by 8× you do **not** need to preserve phase
//! relationships. Take a long window, keep its magnitude spectrum, throw the
//! phases away and replace them with noise, resynthesise, and overlap-add at a
//! larger hop than you read with. Because the phases are random the frames can't
//! cancel or comb; the result is the famous smooth, glassy smear rather than the
//! metallic flanging a phase vocoder gives at extreme ratios.
//!
//! ```text
//!   input ──▶ capture ring ──▶ [read hop = out_hop / stretch]
//!                                   │
//!                        long Hann window → FFT
//!                                   │
//!                   |X| kept ──▶ smoothing ──▶ spectral pitch shift
//!                                   │
//!                     phase := random  (blended toward the original by Tonal)
//!                                   │
//!                        iFFT → window → overlap-add ──▶ out
//! ```
//!
//! ## Live vs Freeze
//! Stretching by N× consumes input N times slower than it produces output, so a
//! real-time stretcher has to decide what to do when the read head falls too far
//! behind. Two honest answers, both provided:
//!
//! - **Live** — the read head trails the write head and, when it would fall off
//!   the end of the ring, jumps forward to half a buffer behind. You hear a
//!   continuous smear of the recent past with an occasional skip. Good for pads
//!   under a live source.
//! - **Freeze** — capture stops and the read head circles the last `Length`
//!   seconds forever. Sing one note, freeze it, and it becomes an infinite pad.
//!
//! ## Latency
//! Reported as zero on purpose: a stretched output is not sample-aligned with its
//! input in any meaningful sense, so PDC has nothing sensible to compensate.
//! Don't use this on a parallel bus expecting phase coherence.
//!
//! **RT-safe:** FFT plans for *every* selectable window size are built in
//! [`PaulStretch::new`], so changing `Window` at runtime allocates nothing.
//! [`process`](PaulStretch::process) never allocates, locks, or panics.

use crate::dsp_blocks::Xorshift;
use crate::spectral::smooth_proportional;
use realfft::num_complex::Complex;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex};
use std::sync::Arc;

/// Selectable window sizes. At 48 kHz: 85 ms … 1.37 s. Longer = smoother and
/// more washed out; shorter keeps more rhythm and transient identity.
pub const WINDOW_SIZES: [usize; 5] = [4096, 8192, 16384, 32768, 65536];
pub const MAX_WINDOW: usize = 65536;

/// Capture ring length in seconds.
pub const BUFFER_SECONDS: f32 = 12.0;

/// Make-up for incoherent overlap-add. With randomised phase, overlapping frames
/// add in power rather than amplitude, so the COLA normalisation that's correct
/// for a phase-coherent STFT leaves the output ~√2 quiet. Applied in proportion
/// to how much the phase was actually randomised.
const INCOHERENT_MAKEUP: f32 = std::f32::consts::SQRT_2;

#[derive(Clone, Copy)]
pub struct StretchParams {
    /// Time-stretch factor (1 = none, 50 = glacial).
    pub stretch: f32,
    /// Index into [`WINDOW_SIZES`].
    pub window: usize,
    /// 0 = fully randomised phase (classic PaulStretch smear), 1 = keep the
    /// analysed phase (a plain, more tonal slow-down).
    pub tonal: f32,
    /// Spectral-envelope smoothing (0 = none, 1 = heavy) — blurs timbre.
    pub smooth: f32,
    /// Spectral pitch shift in semitones.
    pub pitch_semi: f32,
    /// Stop capturing and circle the last `length_s` seconds forever.
    pub freeze: bool,
    /// Length of the frozen region in seconds.
    pub length_s: f32,
    pub mix: f32,
    pub output_lin: f32,
    pub bypassed: bool,
}

impl Default for StretchParams {
    fn default() -> Self {
        Self {
            stretch: 8.0,
            window: 2,
            tonal: 0.0,
            smooth: 0.0,
            pitch_semi: 0.0,
            freeze: false,
            length_s: 6.0,
            mix: 1.0,
            output_lin: 1.0,
            bypassed: false,
        }
    }
}

// One slot every 1/64 hop, finishing halfway through the hop so
// Freeze can re-seat the head. Each FFT plan call is indivisible.
const SLOTS: usize = 32;

pub struct PaulStretch {
    sr: f32,
    cap: usize,
    buf_l: Box<[f32]>,
    buf_r: Box<[f32]>,
    write: usize,
    /// Fractional read position (f64 — at 50× stretch the per-frame increment is
    /// tiny and f32 would quantise it).
    read: f64,
    /// One forward/inverse plan + Hann window per selectable size.
    fwd: Vec<Arc<dyn RealToComplex<f32>>>,
    inv: Vec<Arc<dyn ComplexToReal<f32>>>,
    windows: Vec<Box<[f32]>>,
    scratch_fwd: Box<[Complex<f32>]>,
    scratch_inv: Box<[Complex<f32>]>,
    time_l: Box<[f32]>,
    time_r: Box<[f32]>,
    // The inverse destroys its input. Keep the original analysis available
    // until commit so spectral edits never have to repeat either forward FFT.
    input_l: Box<[Complex<f32>]>,
    input_r: Box<[Complex<f32>]>,
    spec_l: Box<[Complex<f32>]>,
    spec_r: Box<[Complex<f32>]>,
    mag_l: Box<[f32]>,
    mag_r: Box<[f32]>,
    smooth_l: Box<[f32]>,
    smooth_r: Box<[f32]>,
    /// Prefix-sum scratch for the O(n) magnitude smoother.
    smooth_prefix: Box<[f64]>,
    accum_l: Box<[f32]>,
    accum_r: Box<[f32]>,
    /// How far into the current hop the drain has got. Zero means the previous
    /// hop is spent and the next frame is due — one counter, not a
    /// `ready`/`position` pair that has to be kept complementary by hand.
    out_pos: usize,
    rng: Xorshift,
    // Build in time/spec while draining accum. Publish both phase
    // sequence and overlap only at the hop boundary.
    slot: usize,
    edits: u8,
    #[cfg(test)]
    eager: bool,
    priming: usize,
    pending_rng: Xorshift,
    params: StretchParams,
    #[cfg(test)]
    work: usize,
    #[cfg(test)]
    forwards: usize,
    /// Window size in use — a change forces the accumulator to be rebuilt.
    cur_window: usize,
    was_frozen: bool,
    /// Freeze as actually applied this block (see `process`) — `render_frame`
    /// must agree with the capture path about whether the ring is frozen.
    frozen: bool,
    /// Write position captured when Freeze engaged (end of the frozen region).
    anchor: usize,
    /// Number of input samples captured since reset.
    primed_samples: usize,
    /// Whether the read head has been placed relative to the write head yet.
    read_seeded: bool,
    bypassed: bool,
}

impl PaulStretch {
    pub fn new(sr: f32) -> Self {
        let cap = ((sr * BUFFER_SECONDS) as usize).max(MAX_WINDOW * 2);
        let mut planner = RealFftPlanner::<f32>::new();
        let mut fwd = Vec::with_capacity(WINDOW_SIZES.len());
        let mut inv = Vec::with_capacity(WINDOW_SIZES.len());
        let mut windows = Vec::with_capacity(WINDOW_SIZES.len());
        for &n in WINDOW_SIZES.iter() {
            fwd.push(planner.plan_fft_forward(n));
            inv.push(planner.plan_fft_inverse(n));
            windows.push(
                (0..n)
                    .map(|k| 0.5 - 0.5 * (core::f32::consts::TAU * k as f32 / n as f32).cos())
                    .collect::<Vec<_>>()
                    .into_boxed_slice(),
            );
        }
        // Scratch sized for the largest plan so no size change ever allocates.
        let scratch_fwd = fwd[WINDOW_SIZES.len() - 1]
            .make_scratch_vec()
            .into_boxed_slice();
        let scratch_inv = inv[WINDOW_SIZES.len() - 1]
            .make_scratch_vec()
            .into_boxed_slice();
        let half = MAX_WINDOW / 2 + 1;
        Self {
            sr,
            cap,
            buf_l: vec![0.0; cap].into_boxed_slice(),
            buf_r: vec![0.0; cap].into_boxed_slice(),
            write: 0,
            read: 0.0,
            fwd,
            inv,
            windows,
            scratch_fwd,
            scratch_inv,
            time_l: vec![0.0; MAX_WINDOW].into_boxed_slice(),
            time_r: vec![0.0; MAX_WINDOW].into_boxed_slice(),
            input_l: vec![Complex::new(0., 0.); half].into_boxed_slice(),
            input_r: vec![Complex::new(0., 0.); half].into_boxed_slice(),
            spec_l: vec![Complex::new(0.0, 0.0); half].into_boxed_slice(),
            spec_r: vec![Complex::new(0.0, 0.0); half].into_boxed_slice(),
            mag_l: vec![0.0; half].into_boxed_slice(),
            mag_r: vec![0.0; half].into_boxed_slice(),
            smooth_l: vec![0.0; half].into_boxed_slice(),
            smooth_r: vec![0.0; half].into_boxed_slice(),
            smooth_prefix: vec![0.0; half + 1].into_boxed_slice(),
            accum_l: vec![0.0; MAX_WINDOW].into_boxed_slice(),
            accum_r: vec![0.0; MAX_WINDOW].into_boxed_slice(),
            out_pos: 0,
            rng: Xorshift::new(0x9E37_79B9),
            slot: 0,
            edits: 0,
            #[cfg(test)]
            eager: false,
            priming: 0,
            pending_rng: Xorshift::new(0x9E37_79B9),
            params: StretchParams::default(),
            #[cfg(test)]
            work: 0,
            #[cfg(test)]
            forwards: 0,
            cur_window: usize::MAX,
            was_frozen: false,
            frozen: false,
            anchor: 0,
            primed_samples: 0,
            read_seeded: false,
            bypassed: false,
        }
    }

    /// The stretch of ring that Freeze loops: `Length`, and at least two windows,
    /// so a frame always has neighbours.
    fn freeze_region(&self, p: &StretchParams) -> usize {
        let n_window = WINDOW_SIZES[p.window.min(WINDOW_SIZES.len() - 1)];
        ((p.length_s.clamp(0.05, BUFFER_SECONDS) * self.sr) as usize)
            .max(n_window * 2)
            .min(self.cap)
    }

    /// The loop a frozen take plays: `Length`, or all that was recorded.
    fn loop_len(&self, p: &StretchParams) -> usize {
        ((p.length_s.clamp(0.05, BUFFER_SECONDS) * self.sr) as usize)
            .min(self.primed_samples)
            .min(self.cap)
            .max(1)
    }

    /// Freeze is on and its whole region has been recorded. A loop that plays ends only
    /// with Freeze: Length or Window raised past the take loop what there is. This one
    /// rule decides what loops, and what a seek or a bypass must keep.
    pub fn holds_loop(&self, p: &StretchParams) -> bool {
        p.freeze && (self.was_frozen || self.primed_samples >= self.freeze_region(p))
    }

    /// A seek keeps a completed frozen take but never an unfinished FFT.
    pub fn discard_frame(&mut self) {
        self.slot = 0;
        self.edits = 0;
        self.priming = 0;
    }

    pub fn reset(&mut self) {
        // Invalidate in constant time. Until the first wrap, only indices
        // below primed_samples are valid. The next frame replaces overlap.
        self.discard_frame();
        self.bypassed = false;
        self.write = 0;
        self.read = 0.0;
        self.out_pos = 0;
        self.cur_window = usize::MAX;
        self.was_frozen = false;
        self.frozen = false;
        self.primed_samples = 0;
        self.read_seeded = false;
        self.rng = Xorshift::new(0x9E37_79B9);
    }

    /// Read position as a fraction of the ring — for a GUI playhead.
    #[inline]
    pub fn read_phase(&self) -> f32 {
        (self.read as f32 / self.cap as f32).rem_euclid(1.0)
    }
    #[inline]
    pub fn write_phase(&self) -> f32 {
        self.write as f32 / self.cap as f32
    }

    /// Largest safe distance behind the write head, in samples. The ring only
    /// holds what has been written into it, so seating the read head half a ring
    /// back on a freshly-inserted plugin would read pure silence — and at 8×
    /// stretch it would take ~30 s of playback to crawl out of it.
    #[inline]
    fn max_back(&self, window: usize) -> f64 {
        let available = self.primed_samples.min(self.cap) as f64;
        (available - window as f64).max(window as f64)
    }



    /// Linear interpolation of the smoothed magnitude at a fractional bin.
    #[inline]
    fn mag_at(mag: &[f32], bin: f32) -> f32 {
        if bin < 0.0 {
            return 0.0;
        }
        let i = bin.floor() as usize;
        if i + 1 >= mag.len() {
            return 0.0;
        }
        let f = bin - i as f32;
        mag[i] * (1.0 - f) + mag[i + 1] * f
    }

    // The first half of the first window is unwritten. Window the second
    // as it arrives. For fully random phase even the phase factors are
    // independent of the input, and accum is still free until the first hop.
    fn prime(&mut self, p: &StretchParams, n: usize, l: f32, r: f32) {
        let k = self.primed_samples - 1;
        if k == 0 {
            self.priming = n;
            self.pending_rng = self.rng;
        }
        if self.priming != n || k >= n / 2 {
            self.priming = 0;
            return;
        }
        let j = k + n / 2;
        let w = self.windows[p.window.min(WINDOW_SIZES.len() - 1)][j];
        self.time_l[k] = 0.;
        self.time_r[k] = 0.;
        self.time_l[j] = l * w;
        self.time_r[j] = r * w;
        if p.tonal.clamp(0., 1.) == 0. {
            let rnd = self.pending_rng.next_f32() * core::f32::consts::TAU;
            // Keep both results together like from_polar in phases.
            // Splitting them across stores can round differently on macOS.
            #[inline(never)]
            fn pair(a: f32) -> (f32, f32) { a.sin_cos() }
            let (sin, cos) = pair(rnd);
            self.accum_l[k] = cos;
            self.accum_r[k] = sin;
        }
        if j + 1 == n { self.slot = 1; }
    }

    fn analyse(&mut self, wi: usize) {
        let n = WINDOW_SIZES[wi];
        let base = self.read.floor() as isize;
        // A frozen take is a circle: a frame that starts near its end goes on from
        // its start. Read past the end and it finds zeros or the ring's oldest audio.
        let (start, len) = if self.frozen {
            let len = self.loop_len(&self.params) as isize;
            (self.anchor as isize - len, len)
        } else {
            (base, isize::MAX)
        };
        let win = &self.windows[wi];
        let mut at = (base - start).rem_euclid(len);
        for k in 0..n {
            let idx = (start + at).rem_euclid(self.cap as isize) as usize;
            at = if at + 1 == len { 0 } else { at + 1 };
            if idx < self.primed_samples {
                self.time_l[k] = self.buf_l[idx] * win[k];
                self.time_r[k] = self.buf_r[idx] * win[k];
            } else {
                self.time_l[k] = 0.;
                self.time_r[k] = 0.;
            }
        }
    }

    fn phases(&mut self, p: &StretchParams, half: usize, start: usize, end: usize) {
        let ratio = (p.pitch_semi / 12.0).exp2().clamp(0.03, 32.0);
        let tonal = p.tonal.clamp(0.0, 1.0);
        let shifting = (ratio - 1.0).abs() > 1e-4;
        let (left, right) = if p.smooth.clamp(0., 1.) > 0.001 {
            (&self.smooth_l, &self.smooth_r)
        } else {
            (&self.mag_l, &self.mag_r)
        };
        for b in start..end {
            let (m_l, m_r) = if shifting {
                let src = b as f32 / ratio;
                (
                    Self::mag_at(&left[..=half], src),
                    Self::mag_at(&right[..=half], src),
                )
            } else {
                (left[b], right[b])
            };
            if self.priming != 0 && tonal == 0. && b < half {
                let unit = Complex::new(self.accum_l[b], self.accum_r[b]);
                self.spec_l[b] = unit * m_l;
                self.spec_r[b] = unit * m_r;
                continue;
            }
            // Random phase, pulled back toward the analysed phase by Tonal. The
            // two channels get the SAME random phase per bin so the stereo image
            // survives (independent phases collapse it into decorrelated mush).
            let rnd = self.pending_rng.next_f32() * core::f32::consts::TAU;
            let ph_l = self.input_l[b].arg();
            let ph_r = self.input_r[b].arg();
            let a_l = ph_l * tonal + rnd * (1.0 - tonal);
            let a_r = ph_r * tonal + rnd * (1.0 - tonal);
            self.spec_l[b] = Complex::from_polar(m_l, a_l);
            self.spec_r[b] = Complex::from_polar(m_r, a_r);
        }
    }

    fn overlap(&mut self, wi: usize, tonal: f32) {
        let n = WINDOW_SIZES[wi];
        let hop = n / 2;
        let win = &self.windows[wi];
        // Hann² at half overlap averages 0.75, inverse FFT gain is n.
        let mut scale = 1.0 / (n as f32 * 0.75);
        scale *= 1.0 + (INCOHERENT_MAKEUP - 1.0) * (1.0 - tonal.clamp(0., 1.));
        // Window moved: the playing tail fades over the shorter of the two halves, and the
        // new frame takes up exactly what it leaves, so nothing drops out.
        let old = WINDOW_SIZES.iter().position(|&s| s == self.cur_window && s != n).map(|i| &self.windows[i]);
        for (time, prev) in [(&mut self.time_l, &self.accum_l), (&mut self.time_r, &self.accum_r)] {
            let time = &mut time[..n];
            if let Some(old) = old {
                let half = self.cur_window / 2;
                for k in 0..hop {
                    let (tail, left) = if k < half { (prev[half + k], win[hop + k]) } else { (0., 0.) };
                    let held = if k < half { old[half + k] * left } else { 0. };
                    time[k] = tail * left + time[k] * (1. - held) * scale;
                }
                for (x, w) in time[hop..].iter_mut().zip(&win[hop..]) { *x = *x * w * scale; }
                continue;
            }
            for (x, w) in time.iter_mut().zip(win.iter()) {
                *x = *x * w * scale;
            }
            if n == self.cur_window {
                for (x, v) in time[..hop].iter_mut().zip(&prev[hop..n]) { *x += v; }
                // Preserve the original zero-initialised tail, including signed zero.
                for x in &mut time[hop..] { *x += 0.; }
            }
        }
    }

    fn step(&mut self, p: &StretchParams) {
        let wi = p.window.min(WINDOW_SIZES.len() - 1);
        let n = WINDOW_SIZES[wi];
        let h = n / 2;
        #[cfg(test)]
        { self.work += 1; }
        match self.slot {
            0 => {
                self.pending_rng = self.rng;
                self.analyse(wi);
            }
            1 | 2 => {
                #[cfg(test)]
                { self.forwards += 1; }
                let (time, spec) = if self.slot == 1 { (&mut self.time_l, &mut self.input_l) }
                    else { (&mut self.time_r, &mut self.input_r) };
                let _ = self.fwd[wi].process_with_scratch(&mut time[..n], &mut spec[..=h], &mut self.scratch_fwd);
            }
            3 => {
                for b in 0..=h {
                    self.mag_l[b] = self.input_l[b].norm();
                    self.mag_r[b] = self.input_r[b].norm();
                }
            }
            4 | 5 => {
                let smooth = p.smooth.clamp(0., 1.);
                if smooth > 0.001 {
                    let (mag, dst) = if self.slot == 4 { (&self.mag_l, &mut self.smooth_l) }
                        else { (&self.mag_r, &mut self.smooth_r) };
                    smooth_proportional(&mag[..=h], &mut dst[..=h], 0.02 + smooth * 0.25, &mut self.smooth_prefix);
                }
            }
            6..=28 => {
                let split = |i: usize| (h + 1) * (i - 6) / 23;
                self.phases(p, h, split(self.slot), split(self.slot + 1));
            }
            29 | 30 => {
                let (time, spec) = if self.slot == 29 { (&mut self.time_l, &mut self.spec_l) }
                    else { (&mut self.time_r, &mut self.spec_r) };
                spec[0].im = 0.;
                spec[h].im = 0.;
                let _ = self.inv[wi].process_with_scratch(&mut spec[..=h], &mut time[..n], &mut self.scratch_inv);
            }
            _ => self.overlap(wi, p.tonal),
        }
        self.slot += 1;
    }

    /// The size of the frame that is due. Up goes one size per frame, once its whole input
    /// is there: a Tonal frame is quiet at its head, and the old tail covers only the head
    /// of the next size.
    fn next_window(&self, target: usize) -> usize {
        match WINDOW_SIZES.iter().position(|&n| n == self.cur_window) {
            Some(i) if target > i => if self.primed_samples >= WINDOW_SIZES[i + 1] { i + 1 } else { i },
            _ => target,
        }
    }

    fn render_frame(&mut self, p: &StretchParams) {
        let n = WINDOW_SIZES[p.window.min(WINDOW_SIZES.len() - 1)];
        if n > self.cur_window && !self.frozen {
            self.read = self.write as f64 - n as f64;
        }
        if self.cur_window != usize::MAX && n < self.cur_window && !self.frozen {
            // A large first window reads from before the first sample: a smaller one
            // would play that silence, so it starts at what was recorded.
            let w = self.write as f64;
            let gap = (w - self.read).rem_euclid(self.cap as f64);
            self.read = w - gap.min(self.primed_samples as f64);
        }
        // A cold window needs the newest input. A late edit may also
        // have cancelled work. Never advance the read head speculatively.
        while self.slot < SLOTS { self.step(p); }
        std::mem::swap(&mut self.accum_l, &mut self.time_l);
        std::mem::swap(&mut self.accum_r, &mut self.time_r);
        self.cur_window = n;
        self.rng = self.pending_rng;
        self.discard_frame();
        self.advance_read(p, n);
    }

    /// Move the read head by one hop of output, `hop / stretch` input samples, and keep it
    /// inside what the ring holds.
    fn advance_read(&mut self, p: &StretchParams, n: usize) {
        let hop = n / 2;
        let stretch = p.stretch.max(0.05) as f64;
        self.read += hop as f64 / stretch;

        // Keep the read head inside a sane region.
        let cap = self.cap as f64;
        if self.frozen {
            // Circle the frozen region: [anchor − length, anchor). Clamped to
            // what the ring holds — a longer Length than the take would wrap the
            // read head into never-written samples.
            let len = self.loop_len(p) as f64;
            let end = self.anchor as f64;
            let start = end - len;
            if self.read >= end || self.read < start - 1.0 {
                self.read = start;
            }
        } else {
            // Live: stay behind the write head. Stretching consumes input slower
            // than it emits, so the gap grows without bound — when it reaches
            // most of the ring, skip forward (a jump is audible but honest;
            // the alternative is reading samples that were overwritten).
            let w = self.write as f64;
            let mut gap = w - self.read;
            if gap < 0.0 {
                gap += cap;
            }
            let guard = n as f64 + 64.0;
            if gap > cap * 0.85 {
                // Fallen too far behind — skip forward into fresher audio, but
                // never past what has actually been captured.
                self.read = w - (cap * 0.5).min(self.max_back(n));
            } else if gap < guard {
                // Caught up with (or overtaken) the write head: back off so a
                // whole window of already-written audio sits ahead of us.
                // The first frame has only one window of history.
                self.read = w - (guard * 2.0).min(self.max_back(n));
            }
        }
    }

    fn update_frame(&mut self, p: &StretchParams) {
        let q = self.params;
        self.params = *p;
        if self.frozen != self.was_frozen || p.bypassed || p.window != q.window {
            self.discard_frame();
            return;
        }
        // Stretch is read only by advance_read at commit. A tonal change
        // during capture invalidates the precomputed cold phase factors.
        if self.priming != 0 && p.tonal != q.tonal {
            self.priming = 0;
        }
        let first = if p.smooth != q.smooth { 4 }
            else if p.tonal != q.tonal || p.pitch_semi != q.pitch_semi { 6 }
            else { return };
        if self.slot > first {
            self.slot = first;
            self.pending_rng = self.rng;
            // One retry per hop. After a second invalidation, finish the
            // dependent stages once with the settings at the boundary.
            self.edits = (self.edits + 1).min(2);
        }
    }

    /// Process one block. `write_r` may be empty for a mono track.
    pub fn process(
        &mut self,
        read_l: &[f32],
        read_r: &[f32],
        write_l: &mut [f32],
        write_r: &mut [f32],
        p: &StretchParams,
    ) {
        let n_frames = read_l.len().min(write_l.len());
        // Start a new live take on bypass, or when a loop ends during or on leaving it (Freeze
        // released). Never replay pre-bypass overlap or stop recording while dry. Frozen material stays put.
        if !self.holds_loop(p) && ((p.bypassed && !self.bypassed) || (self.bypassed && self.was_frozen)) {
            self.reset();
        }
        self.bypassed = p.bypassed;

        let mix = p.mix.clamp(0.0, 1.0);

        // Freeze can only loop material that exists. A fresh instance recalling
        // the "Freeze Pad" preset has an empty ring, and gating the capture also
        // gates the priming counter, so Freeze used to lock the plugin onto
        // silence permanently. It is therefore a no-op — capture continues, the
        // plugin runs live — until the region it is asked to loop is actually in
        // the ring.
        let freeze = self.holds_loop(p);
        self.frozen = freeze;
        // A frozen take gets no longer: play it with the largest window it fills.
        let mut window = p.window.min(WINDOW_SIZES.len() - 1);
        while freeze && window > 0 && self.primed_samples < WINDOW_SIZES[window] { window -= 1; }
        let p = &StretchParams { window, ..*p };
        let n_window = WINDOW_SIZES[window];

        // Freeze edge: remember where the recording stopped and start the loop
        // one region-length behind it.
        if freeze && !self.was_frozen {
            self.anchor = self.write;
            let len = (p.length_s.clamp(0.05, BUFFER_SECONDS) * self.sr) as f64;
            self.read = self.anchor as f64 - len.min(self.max_back(n_window));
        }
        if !freeze && self.was_frozen {
            // Back to live: re-seat the read head behind the write head — again,
            // bounded by what the ring actually holds. A larger Window may still wait for
            // its input: the one that plays on counts.
            self.read = self.write as f64 - (self.cap as f64 * 0.5).min(self.max_back(n_window.min(self.cur_window)));
        }
        self.update_frame(p);
        self.was_frozen = freeze;

        for i in 0..n_frames {
            let finite = |v: f32| if v.is_finite() { v } else { 0. };
            let dry_l = finite(read_l[i]);
            let dry_r = if i < read_r.len() { finite(read_r[i]) } else { dry_l };

            if !freeze {
                self.buf_l[self.write] = dry_l;
                self.buf_r[self.write] = dry_r;
                self.write += 1;
                if self.write >= self.cap {
                    self.write = 0;
                }
                self.primed_samples = self.primed_samples.saturating_add(1);
            }

            if p.bypassed {
                write_l[i] = dry_l;
                if i < write_r.len() { write_r[i] = dry_r; }
                if !freeze {
                    self.read_seeded = false;
                    self.cur_window = usize::MAX;
                    self.out_pos = 0;
                }
                continue;
            }
            if !self.read_seeded && !freeze {
                self.prime(p, n_window, dry_l, dry_r);
            }
            // No wet frame yet. Keep only the requested dry contribution.
            if !self.read_seeded && self.primed_samples < n_window / 2 {
                write_l[i] = dry_l * (1.0 - mix) * p.output_lin;
                if !write_r.is_empty() && i < write_r.len() {
                    write_r[i] = dry_r * (1.0 - mix) * p.output_lin;
                }
                continue;
            }

            if !self.read_seeded {
                // Unwritten history reads as silence on the first frame.
                // Sample zero now lands on the peak of the analysis window.
                if !freeze { self.read = self.write as f64 - n_window as f64; }
                self.read_seeded = true;
            }
            // out_pos == 0 means the last hop is spent, so a frame is due.
            if self.out_pos == 0 {
                let window = self.next_window(window);
                self.render_frame(&StretchParams { window, ..*p });
            }

            let hop = self.cur_window / 2;
            let left = hop - self.out_pos;
            let ahead = self.edits < 2 && self.slot < SLOTS && self.cur_window == n_window;
            #[cfg(test)]
            let ahead = ahead && !self.eager;
            if ahead && self.out_pos > 0 && self.out_pos % (hop / 64) == 0 {
                // Only snapshot a complete window that cannot be overwritten
                // before its original read time, even at ring wrap.
                let gap = (self.write as f64 - self.read.floor()).rem_euclid(self.cap as f64) as usize;
                if self.slot > 0 || freeze || (gap >= n_window && gap + left <= self.cap) {
                    self.step(p);
                }
            }
            let wet_l = self.accum_l[self.out_pos];
            let wet_r = self.accum_r[self.out_pos];
            self.out_pos += 1;
            if self.out_pos == hop { self.out_pos = 0; }

            write_l[i] = (dry_l * (1.0 - mix) + wet_l * mix) * p.output_lin;
            if !write_r.is_empty() && i < write_r.len() {
                write_r[i] = (dry_r * (1.0 - mix) + wet_r * mix) * p.output_lin;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_step_per_stride_even_when_blocks_change() {
        let mut fx = PaulStretch::new(48000.);
        for (window, n) in WINDOW_SIZES.into_iter().enumerate() {
            let hop = n / 2;
            for stretch in [1., 1.01, 50.] {
                fx.reset();
                let p = StretchParams { window, stretch, smooth: 0.45, ..Default::default() };
                let x = vec![0.25; hop];
                let mut y = vec![0.; hop];
                fx.process(&x, &[], &mut y, &mut [], &p);
                let start = fx.work;
                let mut left = 3 * hop;
                for frames in [1, 32, 64, 512, 17].into_iter().cycle() {
                    let m = frames.min(left);
                    let before = fx.work;
                    fx.process(&x[..m], &[], &mut y[..m], &mut [], &p);
                    assert!(fx.work - before <= m.div_ceil(hop / 64), "size {n} block {m}");
                    left -= m;
                    if left == 0 { break; }
                }
                assert_eq!(fx.work - start, 3 * SLOTS);
            }
        }
    }

    /// Record a tone, freeze it, and send silence: the loop holds nothing but the tone.
    fn frozen_tone(before: f32, length_s: f32) -> Vec<f32> {
        let sr = 48_000.0;
        let mut fx = PaulStretch::new(sr);
        let tone = |i: usize| (i as f32 * core::f32::consts::TAU * 440.0 / sr).sin() * 0.5;
        let live = StretchParams { window: 0, stretch: 1.0, mix: 1.0, length_s, ..Default::default() };
        let x: Vec<f32> = (0..(before * sr) as usize).map(tone).collect();
        let mut y = vec![0.0; x.len()];
        fx.process(&x, &[], &mut y, &mut [], &live);
        let quiet = vec![0.0; 4800];
        let mut out = vec![];
        for block in 0..80 {
            let p = StretchParams { freeze: true, ..live };
            let mut y = vec![0.0; quiet.len()];
            fx.process(&quiet, &[], &mut y, &mut [], &p);
            if block >= 12 { out.extend(y); }
        }
        out
    }

    fn quietest_window(y: &[f32]) -> f32 {
        y.chunks(4096).map(|c| (c.iter().map(|v| v * v).sum::<f32>() / c.len() as f32).sqrt()).fold(f32::MAX, f32::min)
    }

    #[test]
    fn a_frozen_loop_never_reads_past_its_end() {
        // Length shorter than the window: half of every frame used to be zeros.
        let level = quietest_window(&frozen_tone(2.0, 0.5));
        let short = quietest_window(&frozen_tone(2.0, 0.05));
        assert!(short > level * 0.5, "short loop {short}, long loop {level}");
    }

    #[test]
    fn discarded_work_does_not_advance_phase_or_replay_old_samples() {
        let mut fx = PaulStretch::new(48000.);
        let p = StretchParams { window: 1, ..Default::default() };
        let x = vec![0.3; 8192];
        let mut y = vec![0.; x.len()];
        let edit = StretchParams { window: 0, ..p };
        fx.reset();
        fx.process(&x[..5000], &[], &mut y, &mut [], &p);
        assert!((7..SLOTS).contains(&fx.slot));
        let mut next = fx.rng;
        fx.process(&x[..1], &[], &mut y, &mut [], &edit);
        assert_eq!(fx.slot, 0);
        let mut actual = fx.rng;
        assert_eq!(actual.next_u32(), next.next_u32());
        fx.process(&x[..1024], &[], &mut y, &mut [], &p);
        assert!(fx.slot > 0);
        fx.process(&[0.], &[], &mut y, &mut [], &StretchParams { bypassed: true, ..p });
        assert_eq!(fx.slot, 0);
        fx.process(&[0.; 8192], &[], &mut y, &mut [], &p);
        assert!(y.iter().all(|v| *v == 0.));
        fx.process(&x[..5000], &[], &mut y, &mut [], &p);
        fx.reset();
        fx.process(&[0.; 8192], &[], &mut y, &mut [], &p);
        assert!(y.iter().all(|v| *v == 0.));
    }

    #[test]
    fn last_sample_window_edit_keeps_the_playing_tail() {
        let mut fx = PaulStretch::new(48000.);
        let p = StretchParams { window: 1, ..Default::default() };
        let mut y = [0.; 8192];
        fx.process(&[0.3; 8191], &[], &mut y, &mut [], &p);
        let tail = fx.accum_l[4096];
        assert!(tail.abs() > 1e-5);
        fx.process(&[0.], &[], &mut y, &mut [], &StretchParams { window: 0, ..p });
        assert_eq!(y[0], tail);
    }
    #[test]
    fn automation_has_a_fixed_budget_per_hop() {
        let mut fx = PaulStretch::new(48000.);
        let x = [0.2; 64];
        let mut y = x;
        for block in [1, 64] {
            for window in [0, 4] {
                let hop = WINDOW_SIZES[window] / 2;
                for spectral in [false, true] {
                    fx.reset();
                    let mut p = StretchParams { window, ..Default::default() };
                    let mut start = fx.work;
                    let mut forwards = fx.forwards;
                    for i in 0..4 * hop / block {
                        let v = (i % 23) as f32 * 0.04;
                        p.stretch = 2. + v;
                        if spectral {
                            p.smooth = v;
                            p.tonal = 1. - v;
                            p.pitch_semi = 12. * v;
                        }
                        fx.process(&x[..block], &[], &mut y, &mut [], &p);
                        if (i + 1) * block % hop == 0 {
                            // One pass, one retry from smoothing at the earliest,
                            // then one final suffix at the boundary.
                            let bound = if spectral { SLOTS + 2 * (SLOTS - 4) } else { SLOTS };
                            assert!(fx.work - start <= bound, "block {block}, window {window}");
                            assert_eq!(fx.forwards - forwards, 2);
                            forwards = fx.forwards;
                            start = fx.work;
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn tonal_edit_at_sample_one_matches_an_unprimed_first_frame() {
        let render = |prepare: bool| {
            let mut fx = PaulStretch::new(48000.);
            let mut p = StretchParams { window: 0, tonal: 0., ..Default::default() };
            let mut out = [0.; 4096];
            fx.process(&[0.2], &[], &mut out[..1], &mut [], &p);
            // The reference computes the first frame from the ring at the hop.
            if !prepare { fx.discard_frame(); }
            p.tonal = 0.5;
            fx.process(&[0.2; 4095], &[], &mut out[1..], &mut [], &p);
            out
        };
        let (actual, reference) = (render(true), render(false));
        assert!(reference[2048..].iter().any(|x| x.abs() > 1e-6));
        for i in 0..4096 {
            assert_eq!(actual[i].to_bits(), reference[i].to_bits(), "sample {i}");
        }
    }

    #[test]
    fn split_matches_unsplit_across_wrap_and_edits() {
        // At 8 kHz the largest window fills half the ring. At 2.5x the
        // writer can overwrite the start of a snapshot before it is due.
        for window in [0, 4] {
            for automate in [false, true] {
                let mut a = PaulStretch::new(8000.);
                let mut b = PaulStretch::new(8000.);
                b.eager = true;
                let mut p = StretchParams { window, stretch: 2.5, ..Default::default() };
                let mut rng = Xorshift::new(987);
                let (mut x, mut y) = ([0.; 512], [0.; 512]);
                let (mut l, mut r, mut u, mut v) = (x, x, x, x);
                let mut pos = 0;
                for (i, block) in [1, 32, 64, 17, 512].into_iter().cycle().enumerate() {
                    if automate {
                        let val = (i % 17) as f32 / 17.;
                        p.stretch = 1. + val;
                        match (pos / 13000) % 3 {
                            0 => p.smooth = val,
                            1 => p.tonal = val,
                            _ => p.pitch_semi = val * 7.,
                        }
                    }
                    for j in 0..block {
                        x[j] = rng.next_f32();
                        y[j] = rng.next_f32();
                    }
                    a.process(&x[..block], &y[..block], &mut l, &mut r, &p);
                    b.process(&x[..block], &y[..block], &mut u, &mut v, &p);
                    for j in 0..block {
                        assert_eq!([l[j].to_bits(), r[j].to_bits()], [u[j].to_bits(), v[j].to_bits()],
                            "window {window}, automated {automate}, sample {}", pos + j);
                    }
                    pos += block;
                    if pos > 2 * a.cap { break; }
                }
            }
        }
    }

    #[test]
    fn rewind_keeps_the_analysis_even_after_both_inverses() {
        let mut fx = PaulStretch::new(48000.);
        let p = StretchParams { window: 0, ..Default::default() };
        let mut y = [0.; 3100];
        fx.process(&[0.2; 3100], &[], &mut y, &mut [], &p);
        assert_eq!(fx.slot, SLOTS);
        fx.update_frame(&StretchParams { stretch: 1., ..p });
        assert_eq!(fx.slot, SLOTS);
        fx.update_frame(&StretchParams { pitch_semi: 3., ..p });
        assert_eq!(fx.slot, 6);
        let q = StretchParams { pitch_semi: 3., smooth: 0.4, ..p };
        fx.process(&[0.; 800], &[], &mut y, &mut [], &q);
        assert_eq!(fx.slot, 4);
        assert_eq!(fx.edits, 2);
    }
}
