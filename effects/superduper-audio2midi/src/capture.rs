//! Audio thread -> worker: mono samples through a lock-free ring, take boundaries through a second
//! ring of markers stamped with the number of samples pushed so far. Nothing here allocates,
//! locks or does I/O on the audio side.

use rtrb::{Consumer, Producer, RingBuffer};

/// Smallest ring, samples (~5 s at 48 kHz).
pub const MIN_RING_SAMPLES: usize = 1 << 18;
/// Seconds of audio the ring holds at any sample rate.
const RING_SECONDS: f64 = 8.0;
// The worker drains every 20 ms, or sooner when the audio thread wakes it (a ring
// past half full: an offline render running many times faster than realtime).

/// Ring size for a sample rate: at least `RING_SECONDS` of audio, so 192 kHz has the same
/// headroom against a stalled worker as 48 kHz.
pub fn ring_samples(sr: u32) -> usize {
    ((RING_SECONDS * sr.max(1) as f64).ceil() as usize).next_power_of_two().max(MIN_RING_SAMPLES)
}
const MARKER_SLOTS: usize = 256;
/// Longest take kept, seconds. A longer one stops growing (the status says so).
pub const MAX_TAKE_SECONDS: f64 = 600.0;
/// A song-position step bigger than this is a jump (loop, locate), not a block boundary.
const JUMP_SECONDS: f64 = 0.05;

#[derive(Debug, Clone, Copy)]
pub enum Marker {
    /// A take begins with the next sample, at song position `song_pos` seconds.
    Start { at: u64, song_pos: f64, sr: u32, tempo: f64 },
    Stop { at: u64 },
}

impl Marker {
    pub fn at(&self) -> u64 {
        match *self {
            Marker::Start { at, .. } | Marker::Stop { at } => at,
        }
    }
}

pub struct Tx {
    samples: Producer<f32>,
    markers: Producer<Marker>,
    pushed: u64,
    in_take: bool,
    expected: f64,
    sr: u32,
    /// The worker thread, woken when the ring passes half full (`Thread::unpark` does not
    /// block or allocate).
    waker: Option<std::thread::Thread>,
}

pub struct Rx {
    pub samples: Consumer<f32>,
    pub markers: Consumer<Marker>,
}

pub fn channel(sr: u32) -> (Tx, Rx) {
    let (sp, sc) = RingBuffer::new(ring_samples(sr));
    let (mp, mc) = RingBuffer::new(MARKER_SLOTS);
    (
        Tx { samples: sp, markers: mp, pushed: 0, in_take: false, expected: 0.0, sr, waker: None },
        Rx { samples: sc, markers: mc },
    )
}

/// What one block did to the capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    None,
    /// The transport stopped (or capture was switched off) and a take was closed: the one edge
    /// that starts an Auto analysis.
    Stopped,
    /// A take was closed while the transport keeps playing (a loop wrap, a locate, a block the
    /// full ring had to drop). The next take starts at once; this never triggers an analysis, or
    /// a looped region would re-run inference on every wrap.
    Split,
}

impl Tx {
    pub fn in_take(&self) -> bool {
        self.in_take
    }

    pub fn set_waker(&mut self, worker: Option<std::thread::Thread>) {
        self.waker = worker;
    }

    pub fn capacity(&self) -> usize {
        self.samples.buffer().capacity()
    }

    /// One block. `playing_pos` is the song position at the block start when the transport is
    /// playing with a seconds timeline, `None` otherwise (which closes any open take).
    pub fn block(&mut self, playing_pos: Option<f64>, tempo: f64, l: &[f32], r: &[f32]) -> Edge {
        let n = l.len().min(r.len());
        let Some(pos) = playing_pos else {
            return self.close(Edge::Stopped);
        };
        if n == 0 {
            // An empty block (a host flushing params) carries no audio and moves no time.
            return Edge::None;
        }
        let jumped = self.in_take && (pos - self.expected).abs() > JUMP_SECONDS;
        let mut edge = Edge::None;
        if jumped {
            edge = self.close(Edge::Split);
        }
        if !self.in_take {
            let m = Marker::Start { at: self.pushed, song_pos: pos, sr: self.sr, tempo };
            if self.markers.push(m).is_err() {
                return edge;
            }
            self.in_take = true;
        }
        match self.samples.write_chunk_uninit(n) {
            Ok(chunk) => {
                chunk.fill_from_iter((0..n).map(|i| 0.5 * (l[i] + r[i])));
                self.pushed += n as u64;
                self.expected = pos + n as f64 / self.sr as f64;
                if self.samples.slots() < self.capacity() / 2 {
                    if let Some(w) = &self.waker {
                        w.unpark();
                    }
                }
            }
            Err(_) => {
                // The worker is behind: drop this block and restart the take after the gap, so
                // the timeline of what was kept stays honest.
                edge = self.close(Edge::Split);
            }
        }
        edge
    }

    fn close(&mut self, why: Edge) -> Edge {
        if !self.in_take {
            return Edge::None;
        }
        self.in_take = false;
        let _ = self.markers.push(Marker::Stop { at: self.pushed });
        why
    }
}

/// One contiguous stretch of audio and where it sat on the song timeline.
#[derive(Debug, Clone)]
pub struct Take {
    pub song_start: f64,
    pub sr: u32,
    pub tempo: f64,
    pub samples: Vec<f32>,
}

impl Take {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / self.sr.max(1) as f64
    }
}

/// Worker side: drains the rings into takes.
#[derive(Default)]
pub struct Recorder {
    pub takes: Vec<Take>,
    open: bool,
    consumed: u64,
    /// Set after an analysis: the next take starts a fresh session and drops the old ones.
    pub fresh_session_pending: bool,
    pub truncated: bool,
}

impl Recorder {
    /// A new pair of rings starts counting from zero again.
    pub fn reset_counters(&mut self) {
        self.consumed = 0;
        self.open = false;
    }

    /// Forget every take. The count of samples read from the ring stays: the markers still to
    /// come are stamped with it, and from zero the next take lost as much audio as had been
    /// read before the Clear.
    pub fn clear(&mut self) {
        *self = Self { consumed: self.consumed, ..Self::default() };
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn drain(&mut self, rx: &mut Rx) {
        loop {
            let avail = rx.samples.slots();
            let next = rx.markers.peek().ok().copied();
            let limit = match next {
                Some(m) => m.at().saturating_sub(self.consumed) as usize,
                None => avail,
            };
            let n = limit.min(avail);
            if n > 0 {
                if let Ok(chunk) = rx.samples.read_chunk(n) {
                    let (a, b) = chunk.as_slices();
                    if let (true, Some(t)) = (self.open, self.takes.last_mut()) {
                        let room = ((MAX_TAKE_SECONDS * t.sr as f64) as usize).saturating_sub(t.samples.len());
                        if room < a.len() + b.len() {
                            self.truncated = true;
                        }
                        let take_a = a.len().min(room);
                        t.samples.extend_from_slice(&a[..take_a]);
                        t.samples.extend_from_slice(&b[..b.len().min(room - take_a)]);
                    }
                    chunk.commit_all();
                    self.consumed += n as u64;
                }
            }
            match next {
                Some(m) if self.consumed >= m.at() => {
                    let _ = rx.markers.pop();
                    self.apply(m);
                }
                _ if n == 0 => break,
                None => {}
                _ => {}
            }
        }
    }

    fn apply(&mut self, m: Marker) {
        match m {
            Marker::Start { song_pos, sr, tempo, .. } => {
                if self.fresh_session_pending {
                    self.takes.clear();
                    self.fresh_session_pending = false;
                    self.truncated = false;
                }
                self.prune();
                self.takes.push(Take { song_start: song_pos, sr, tempo, samples: Vec::new() });
                self.open = true;
            }
            Marker::Stop { .. } => self.open = false,
        }
    }

    /// Drop the closed takes `best_take` can no longer return: it compares each take only with
    /// the best one before it, so the best so far stands for all of them. The last one stays
    /// too, whatever its length. Without this a looping transport kept every pass (about
    /// 690 MB an hour at 48 kHz).
    fn prune(&mut self) {
        let (best, last) = (self.best_index(), self.takes.len().saturating_sub(1));
        let mut i = 0;
        self.takes.retain(|_| {
            let keep = i == last || Some(i) == best;
            i += 1;
            keep
        });
    }

    /// The take worth analysing: the longest, the latest of near-equal ones (a looped section
    /// recorded several times: the last full pass, not the partial one at the end).
    pub fn best_take(&self) -> Option<&Take> {
        self.best_index().map(|i| &self.takes[i])
    }

    fn best_index(&self) -> Option<usize> {
        let mut best: Option<(usize, f64)> = None;
        for (i, t) in self.takes.iter().enumerate() {
            let secs = t.seconds();
            if secs >= 0.5 && best.is_none_or(|(_, b)| secs >= b * 0.98) {
                best = Some((i, secs));
            }
        }
        best.map(|(i, _)| i)
    }

    pub fn total_seconds(&self) -> f64 {
        self.best_take().map_or(0.0, |t| t.seconds())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(tx: &mut Tx, rx: &mut Rx, rec: &mut Recorder, pos: Option<f64>, n: usize, v: f32) -> Edge {
        let l = vec![v; n];
        let e = tx.block(pos, 120.0, &l, &l);
        rec.drain(rx);
        e
    }

    #[test]
    fn contiguous_blocks_make_one_take() {
        let (mut tx, mut rx) = channel(48000);
        let mut rec = Recorder::default();
        for i in 0..10 {
            run(&mut tx, &mut rx, &mut rec, Some(5.0 + i as f64 * 0.01), 480, 0.5);
        }
        assert_eq!(run(&mut tx, &mut rx, &mut rec, None, 480, 0.0), Edge::Stopped);
        assert_eq!(rec.takes.len(), 1);
        assert_eq!(rec.takes[0].samples.len(), 4800);
        assert!((rec.takes[0].song_start - 5.0).abs() < 1e-9);
        assert!(!rec.is_open());
    }

    #[test]
    fn a_jump_starts_a_new_take_at_the_new_position() {
        let (mut tx, mut rx) = channel(48000);
        let mut rec = Recorder::default();
        for i in 0..5 {
            run(&mut tx, &mut rx, &mut rec, Some(1.0 + i as f64 * 0.01), 480, 1.0);
        }
        // loop back to 0
        for i in 0..3 {
            run(&mut tx, &mut rx, &mut rec, Some(i as f64 * 0.01), 480, 2.0);
        }
        assert_eq!(rec.takes.len(), 2);
        assert_eq!(rec.takes[0].samples.len(), 2400);
        assert_eq!(rec.takes[1].samples.len(), 1440);
        assert!(rec.takes[0].samples.iter().all(|&s| s == 1.0) && rec.takes[1].samples.iter().all(|&s| s == 2.0));
    }

    /// Only a stop may start an Auto analysis: a loop wrap, an empty block and a dropped block
    /// split the take silently.
    #[test]
    fn only_a_stop_reports_stopped() {
        let (mut tx, mut rx) = channel(48000);
        let mut rec = Recorder::default();
        for i in 0..5 {
            assert_eq!(run(&mut tx, &mut rx, &mut rec, Some(1.0 + i as f64 * 0.01), 480, 1.0), Edge::None);
        }
        // empty block while playing: no edge, the take stays open
        assert_eq!(run(&mut tx, &mut rx, &mut rec, Some(1.05), 0, 1.0), Edge::None);
        assert!(tx.in_take());
        // loop wrap
        assert_eq!(run(&mut tx, &mut rx, &mut rec, Some(0.0), 480, 1.0), Edge::Split);
        assert!(tx.in_take());
        // ring overflow while playing
        let big = vec![0.1f32; tx.capacity() + 1];
        assert_eq!(tx.block(Some(0.01), 120.0, &big, &big), Edge::Split);
        // transport stops
        assert_eq!(run(&mut tx, &mut rx, &mut rec, None, 480, 0.0), Edge::None, "no take was open after the drop");
        run(&mut tx, &mut rx, &mut rec, Some(3.0), 480, 1.0);
        assert_eq!(run(&mut tx, &mut rx, &mut rec, None, 480, 0.0), Edge::Stopped);
    }

    #[test]
    fn a_full_ring_drops_the_block_and_restarts_cleanly() {
        let (mut tx, mut rx) = channel(48000);
        let mut rec = Recorder::default();
        let block = tx.capacity() / 3;
        let big = vec![0.1f32; block];
        let mut pos = 0.0;
        for _ in 0..5 {
            tx.block(Some(pos), 120.0, &big, &big);
            pos += block as f64 / 48000.0;
        }
        rec.drain(&mut rx);
        let kept: usize = rec.takes.iter().map(|t| t.samples.len()).sum();
        assert!(kept > 0 && kept < 5 * block, "kept {kept}");
        assert!(rec.takes.len() >= 2, "a gap must split the take");
    }

    /// The ring holds the same number of seconds at every rate, and an offline burst far
    /// faster than realtime fits between two 20 ms worker polls.
    #[test]
    fn ring_scales_with_sample_rate() {
        for sr in [44_100u32, 48_000, 96_000, 192_000] {
            let secs = ring_samples(sr) as f64 / sr as f64;
            assert!(secs >= RING_SECONDS, "{sr} Hz: ring holds only {secs:.2} s");
        }
        // 30x realtime at 192 kHz for one 20 ms poll = 0.6 s of audio: no drop
        let (mut tx, mut rx) = channel(192_000);
        let mut rec = Recorder::default();
        let block = vec![0.2f32; 1024];
        let mut pos = 0.0;
        for _ in 0..(0.6 * 192_000.0 / 1024.0) as usize {
            assert_eq!(tx.block(Some(pos), 120.0, &block, &block), Edge::None);
            pos += 1024.0 / 192_000.0;
        }
        rec.drain(&mut rx);
        assert_eq!(rec.takes.len(), 1);
    }

    /// Past half full the audio thread wakes the worker instead of waiting for its poll.
    #[test]
    fn a_filling_ring_wakes_the_worker() {
        let (mut tx, _rx) = channel(48_000);
        let woke = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = woke.clone();
        let worker = std::thread::spawn(move || {
            std::thread::park_timeout(std::time::Duration::from_secs(10));
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        });
        tx.set_waker(Some(worker.thread().clone()));
        let t0 = std::time::Instant::now();
        let big = vec![0.1f32; tx.capacity() / 2 + 1];
        tx.block(Some(0.0), 120.0, &big, &big);
        worker.join().unwrap();
        assert!(woke.load(std::sync::atomic::Ordering::SeqCst));
        assert!(t0.elapsed() < std::time::Duration::from_secs(5), "worker was not woken");
    }

    #[test]
    fn best_take_prefers_the_last_full_pass() {
        let mut rec = Recorder::default();
        let mk = |s: f64, secs: f64| Take { song_start: s, sr: 1000, tempo: 120.0, samples: vec![0.0; (secs * 1000.0) as usize] };
        rec.takes = vec![mk(0.0, 8.0), mk(0.0, 8.0), mk(0.0, 3.0)];
        let best = rec.best_take().unwrap();
        assert!((best.seconds() - 8.0).abs() < 1e-9);
        assert!(std::ptr::eq(best, &rec.takes[1]));
    }

    #[test]
    fn a_take_after_clear_keeps_all_its_audio() {
        let (mut tx, mut rx) = channel(1000);
        let mut rec = Recorder::default();
        run(&mut tx, &mut rx, &mut rec, Some(0.0), 5000, 1.0);
        run(&mut tx, &mut rx, &mut rec, None, 0, 0.0);
        rec.clear();
        assert!(rec.takes.is_empty() && !rec.is_open());
        run(&mut tx, &mut rx, &mut rec, Some(0.0), 2000, 2.0);
        run(&mut tx, &mut rx, &mut rec, None, 0, 0.0);
        assert_eq!(rec.takes.len(), 1);
        assert_eq!(rec.takes[0].samples, vec![2.0; 2000]);
    }

    /// A looping transport closes a take on every wrap. Memory must stay bounded, and the take
    /// chosen must be the one that would be chosen had every pass been kept.
    #[test]
    fn looping_keeps_few_takes_and_the_same_best_one() {
        let sr = 1000;
        let (mut tx, mut rx) = channel(sr);
        let mut rec = Recorder::default();
        let mut all = Recorder::default();
        // partial, near-equal, slowly shrinking, too short and longer passes
        let passes = [300usize, 2000, 1980, 1945, 1910, 700, 100, 1900, 3000, 2950, 2000, 100, 200, 2900, 400];
        for (i, &n) in passes.iter().cycle().take(200).enumerate() {
            let v = i as f32;
            run(&mut tx, &mut rx, &mut rec, Some(0.0), n, v);
            all.takes.push(Take { song_start: 0.0, sr, tempo: 120.0, samples: vec![v; n] });
            assert!(rec.takes.len() <= 3, "{} takes held after pass {i}", rec.takes.len());
            assert_eq!(
                rec.best_take().map(|t| (t.samples[0], t.samples.len())),
                all.best_take().map(|t| (t.samples[0], t.samples.len())),
                "pass {i}"
            );
        }
    }
}
