//! One loop-track — owns a STACK OF LAYER BUFFERS + its state machine.
//! RT-safe: every layer buffer is pre-allocated at activate(), no heap is
//! touched in process().
//!
//! Unlike a classic single-buffer looper, each overdub pass records into its
//! OWN buffer (a "layer"), so layers can be seen, undone, and volume-mixed
//! independently — the whole point of this looper.
//!
//! State machine (Mobius-style, so muscle memory transfers):
//!
//! ```text
//!   Empty ── Rec ─► Recording ── Rec ─► Playing   (layer 0 locked)
//!   Playing ── Overdub ─► Overdubbing ── Overdub ─► Playing  (+1 layer)
//!   Any ── Stop ─► Stopped       Any ── Clear ─► Empty (all layers wiped)
//!   Any ── Undo ─► drop the last layer (cancels an in-progress overdub)
//! ```

use std::sync::atomic::{AtomicU32, Ordering};

/// Max overdub layers per track. Each is a pre-allocated full-length buffer,
/// so this × MAX_LOOP_SECONDS × TRACK_COUNT bounds the looper's RAM.
pub const MAX_LAYERS: usize = 6;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TrackState {
    Empty = 0,
    Recording = 1,
    Playing = 2,
    Overdubbing = 3,
    Stopped = 4,
}

impl TrackState {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => TrackState::Recording,
            2 => TrackState::Playing,
            3 => TrackState::Overdubbing,
            4 => TrackState::Stopped,
            _ => TrackState::Empty,
        }
    }
}

/// Pending button event submitted by the GUI / MIDI handlers. The audio
/// thread consumes one per process() call.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum TrackCommand {
    None = 0,
    Rec = 1,
    PlayStop = 2,
    Overdub = 3,
    Clear = 4,
    Undo = 5,
}

impl TrackCommand {
    pub fn from_u32(v: u32) -> Self {
        match v {
            1 => TrackCommand::Rec,
            2 => TrackCommand::PlayStop,
            3 => TrackCommand::Overdub,
            4 => TrackCommand::Clear,
            5 => TrackCommand::Undo,
            _ => TrackCommand::None,
        }
    }
}

/// Per-track persistent state. `layers[i]` is interleaved L/R (L,R,L,R…),
/// each `capacity_frames × 2` long. `layer_count` is how many are FINALISED;
/// while overdubbing, the in-progress layer is `layers[layer_count]`.
///
/// AI-NOTE: layers are never memset on the audio thread. A layer's content is
/// only the circular range `[start, start + written)` of the loop; everything
/// else reads as silence. Clear / Undo / a new overdub reset `written` (O(1))
/// instead of zeroing up to 11.5 MB per layer inside the callback (and
/// page-faulting calloc'd memory in on the first touch).
pub struct LoopTrack {
    pub layers: Vec<Vec<f32>>,
    /// Loop frame where each layer's recording began.
    pub start: [usize; MAX_LAYERS],
    /// Frames of each layer that hold recorded audio, counted from `start`.
    pub written: [usize; MAX_LAYERS],
    /// Finalised (audible, undoable) layer count.
    pub layer_count: usize,
    /// Locked loop length in frames (set when recording stops).
    pub length_frames: usize,
    /// Playback / record cursor in frames.
    pub cursor: usize,
    /// True while a fresh layer is being recorded under Overdubbing.
    pub overdub_active: bool,
    /// With Sync on and Bars = Auto, the second Rec arms a stop at the next
    /// multiple of this many frames.
    pub pending_quantize_stop: Option<usize>,
    pub state_atom: AtomicU32,
    pub command_atom: AtomicU32,
}

impl LoopTrack {
    pub fn new(capacity_frames: usize) -> Self {
        Self {
            layers: (0..MAX_LAYERS).map(|_| vec![0.0; capacity_frames * 2]).collect(),
            start: [0; MAX_LAYERS],
            written: [0; MAX_LAYERS],
            layer_count: 0,
            length_frames: 0,
            cursor: 0,
            overdub_active: false,
            pending_quantize_stop: None,
            state_atom: AtomicU32::new(TrackState::Empty as u32),
            command_atom: AtomicU32::new(TrackCommand::None as u32),
        }
    }

    #[inline]
    pub fn capacity(&self) -> usize { self.layers[0].len() / 2 }

    #[inline]
    pub fn state(&self) -> TrackState {
        TrackState::from_u32(self.state_atom.load(Ordering::Relaxed))
    }

    #[inline]
    pub fn submit(&self, cmd: TrackCommand) {
        self.command_atom.store(cmd as u32, Ordering::Release);
    }

    #[inline]
    pub fn take_command(&self) -> TrackCommand {
        TrackCommand::from_u32(self.command_atom.swap(0, Ordering::AcqRel))
    }

    #[inline]
    pub fn set_state(&mut self, s: TrackState) {
        self.state_atom.store(s as u32, Ordering::Release);
    }

    /// The index of the layer currently being recorded into (layer 0 for the
    /// first record, `layer_count` during an overdub), if any.
    #[inline]
    pub fn recording_layer(&self) -> Option<usize> {
        match self.state() {
            TrackState::Recording => Some(0),
            TrackState::Overdubbing if self.overdub_active => Some(self.layer_count),
            _ => None,
        }
    }

    /// Mark one layer silent. O(1): the samples stay, but nothing reads them.
    #[inline]
    fn wipe(&mut self, layer: usize) {
        if let Some(w) = self.written.get_mut(layer) { *w = 0; }
    }

    /// Recorded sample pair of `layer` at loop frame `frame`, silence outside
    /// what that layer recorded.
    #[inline]
    pub fn read(&self, layer: usize, frame: usize) -> (f32, f32) {
        let (Some(&w), Some(&st), Some(buf)) = (self.written.get(layer), self.start.get(layer), self.layers.get(layer)) else {
            return (0.0, 0.0);
        };
        if w == 0 { return (0.0, 0.0); }
        let len = self.length_frames.max(1);
        let off = if layer == 0 && self.state() == TrackState::Recording { frame } else { (frame + len - st % len) % len };
        if off >= w { return (0.0, 0.0); }
        match (buf.get(frame * 2), buf.get(frame * 2 + 1)) {
            (Some(&l), Some(&r)) => (l, r),
            _ => (0.0, 0.0),
        }
    }

    /// Reset everything to Empty (all layers silent).
    pub fn clear(&mut self) {
        for i in 0..MAX_LAYERS { self.wipe(i); }
        self.layer_count = 0;
        self.length_frames = 0;
        self.cursor = 0;
        self.overdub_active = false;
        self.pending_quantize_stop = None;
        self.set_state(TrackState::Empty);
    }

    /// Start a fresh recording into layer 0.
    pub fn begin_record(&mut self) {
        self.clear();
        self.cursor = 0;
        self.set_state(TrackState::Recording);
    }

    /// Lock layer 0 at `length` frames and start playing it from the top.
    fn lock_loop(&mut self, length: usize) {
        let length = length.clamp(1, self.capacity().max(1));
        self.written[0] = self.written[0].min(length);
        self.start[0] = 0;
        self.length_frames = length;
        self.cursor = 0;
        self.layer_count = 1; // layer 0 finalised
        self.pending_quantize_stop = None;
        self.set_state(TrackState::Playing);
    }

    /// Begin an overdub pass: a new layer at `layer_count` (if room).
    /// Returns false (and stays Playing) when the layer stack is full.
    pub fn begin_overdub(&mut self) -> bool {
        if self.layer_count >= MAX_LAYERS {
            return false;
        }
        self.wipe(self.layer_count);   // fresh empty layer to record into
        self.start[self.layer_count] = self.cursor;
        self.overdub_active = true;
        self.set_state(TrackState::Overdubbing);
        true
    }

    /// Finalise the in-progress overdub layer into the mix.
    pub fn finalize_overdub(&mut self) {
        if self.overdub_active && self.layer_count < MAX_LAYERS {
            self.layer_count += 1;
        }
        self.overdub_active = false;
        self.set_state(TrackState::Playing);
    }

    /// Drop the most recent layer. Cancels an in-progress overdub first;
    /// otherwise pops the last finalised layer. Becomes Empty at zero layers.
    pub fn undo(&mut self) {
        self.pending_quantize_stop = None;
        match self.state() {
            TrackState::Overdubbing => {
                if self.overdub_active { self.wipe(self.layer_count); }
                self.overdub_active = false;
                self.set_state(TrackState::Playing);
                return;
            }
            TrackState::Recording => {
                self.clear();
                return;
            }
            _ => {}
        }
        self.overdub_active = false;
        if self.layer_count > 0 {
            self.layer_count -= 1;
            self.wipe(self.layer_count);
        }
        if self.layer_count == 0 {
            self.length_frames = 0;
            self.cursor = 0;
            self.set_state(TrackState::Empty);
        }
    }

    /// One button press. `bar_samples` is one bar at the host tempo.
    pub fn apply(&mut self, cmd: TrackCommand, sync_on: bool, bars_target: u32, bar_samples: usize) {
        let state = self.state();
        match cmd {
            TrackCommand::Rec => match state {
                TrackState::Empty | TrackState::Stopped => self.begin_record(),
                TrackState::Recording => {
                    if sync_on && bars_target > 0 {
                        // Hard length — fixed bars from the start. Frames
                        // past what was recorded play as silence.
                        self.lock_loop((bars_target as usize).saturating_mul(bar_samples));
                    } else if sync_on {
                        // Auto-quantise to the NEXT bar boundary.
                        self.pending_quantize_stop = Some(bar_samples.max(1));
                    } else {
                        self.lock_loop(self.cursor.max(1));
                    }
                }
                _ => {} // Rec is a no-op while playing/overdubbing
            },
            TrackCommand::PlayStop => match state {
                TrackState::Overdubbing => {
                    // Keep the take: an unfinished pass left active would be
                    // lost on Play and turn the next Undo into "start playing".
                    self.finalize_overdub();
                    self.set_state(TrackState::Stopped);
                }
                TrackState::Playing => self.set_state(TrackState::Stopped),
                TrackState::Stopped => {
                    self.cursor = 0;
                    self.set_state(TrackState::Playing);
                }
                _ => {}
            },
            TrackCommand::Overdub => match state {
                TrackState::Playing => { self.begin_overdub(); }
                TrackState::Overdubbing => self.finalize_overdub(),
                _ => {}
            },
            TrackCommand::Clear => self.clear(),
            TrackCommand::Undo => self.undo(),
            TrackCommand::None => {}
        }
    }

    /// One frame: record/overdub `dry`, return this track's playback (before
    /// its level). The playhead advances whether or not the track is muted, so
    /// unmuting comes back in phase with the other tracks.
    #[inline]
    pub fn tick(&mut self, dry_l: f32, dry_r: f32, fb: f32, mute: bool) -> (f32, f32) {
        match self.state() {
            TrackState::Recording => {
                let cap = self.capacity();
                if self.cursor < cap {
                    let c = self.cursor;
                    if let Some(s) = self.layers[0].get_mut(c * 2..c * 2 + 2) {
                        s[0] = dry_l;
                        s[1] = dry_r;
                    }
                    self.cursor += 1;
                    self.written[0] = self.cursor;
                    self.length_frames = self.cursor;
                }
                if let Some(bar) = self.pending_quantize_stop {
                    let bar = bar.max(1);
                    if self.cursor > 0 && self.cursor.is_multiple_of(bar) {
                        self.lock_loop(self.cursor);
                        return (0.0, 0.0);
                    }
                }
                if self.cursor >= cap {
                    // Buffer full: lock instead of recording silence forever.
                    // A pending bar-quantised stop snaps to the last whole bar.
                    let len = match self.pending_quantize_stop {
                        Some(bar) if bar > 0 && cap >= bar => cap / bar * bar,
                        _ => cap,
                    };
                    self.lock_loop(len);
                }
                (0.0, 0.0)
            }
            TrackState::Playing => {
                if self.length_frames == 0 { return (0.0, 0.0); }
                let c = self.cursor % self.length_frames;
                let (mut l, mut r) = (0.0, 0.0);
                if !mute {
                    for k in 0..self.layer_count.min(MAX_LAYERS) {
                        let (a, b) = self.read(k, c);
                        l += a;
                        r += b;
                    }
                }
                self.cursor = (c + 1) % self.length_frames;
                (l, r)
            }
            TrackState::Overdubbing => {
                if self.length_frames == 0 { return (0.0, 0.0); }
                let c = self.cursor % self.length_frames;
                let (mut l, mut r) = (0.0, 0.0);
                for k in 0..self.layer_count.min(MAX_LAYERS) {
                    let (a, b) = self.read(k, c);
                    l += a;
                    r += b;
                }
                if self.overdub_active {
                    // Record into the fresh layer at `layer_count` (feedback
                    // attenuates its own prior content so passes can fade).
                    let od = self.layer_count.min(MAX_LAYERS - 1);
                    let (pl, pr) = self.read(od, c);
                    if let Some(s) = self.layers[od].get_mut(c * 2..c * 2 + 2) {
                        s[0] = (pl * fb + dry_l).clamp(-1.5, 1.5);
                        s[1] = (pr * fb + dry_r).clamp(-1.5, 1.5);
                    }
                    if self.written[od] < self.length_frames { self.written[od] += 1; }
                }
                self.cursor = (c + 1) % self.length_frames;
                if mute { (0.0, 0.0) } else { (l, r) }
            }
            _ => (0.0, 0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &mut LoopTrack, frames: usize, x: f32, mute: bool) -> Vec<f32> {
        (0..frames).map(|_| t.tick(x, x, 0.0, mute).0).collect()
    }

    /// Record `len` frames of a ramp and lock (free mode).
    fn recorded(len: usize) -> LoopTrack {
        let mut t = LoopTrack::new(1000);
        t.apply(TrackCommand::Rec, false, 0, 100);
        for i in 0..len { t.tick(i as f32 + 1.0, 0.0, 0.0, false); }
        t.apply(TrackCommand::Rec, false, 0, 100);
        assert_eq!(t.state(), TrackState::Playing);
        t
    }

    #[test]
    fn clear_and_rerecord_never_replays_old_audio() {
        let mut t = recorded(50);
        t.apply(TrackCommand::Clear, false, 0, 100);
        // Hard-length lock longer than what was recorded: the tail must be
        // silence, not the previous take (no memset happens any more).
        t.apply(TrackCommand::Rec, false, 0, 100);
        for _ in 0..10 { t.tick(0.5, 0.5, 0.0, false); }
        t.apply(TrackCommand::Rec, true, 1, 100);
        let out = run(&mut t, 100, 0.0, false);
        assert!(out[..10].iter().all(|&v| v == 0.5));
        assert!(out[10..].iter().all(|&v| v == 0.0), "stale take leaked: {:?}", &out[10..20]);
    }

    #[test]
    fn undo_then_overdub_starts_from_silence() {
        let mut t = recorded(20);
        t.apply(TrackCommand::Overdub, false, 0, 100);
        run(&mut t, 20, 1.0, false);
        t.apply(TrackCommand::Overdub, false, 0, 100);
        assert_eq!(t.layer_count, 2);
        t.apply(TrackCommand::Undo, false, 0, 100);
        assert_eq!(t.layer_count, 1);
        // A new overdub of silence for half a pass, committed: layer 1 must be
        // silent everywhere, including the half never visited.
        t.apply(TrackCommand::Overdub, false, 0, 100);
        run(&mut t, 10, 0.0, false);
        t.apply(TrackCommand::Overdub, false, 0, 100);
        t.cursor = 0;
        let out = run(&mut t, 20, 0.0, false);
        let want: Vec<f32> = (0..20).map(|i| i as f32 + 1.0).collect();
        assert_eq!(out, want);
    }

    #[test]
    fn muted_track_keeps_its_playhead_moving() {
        let mut t = recorded(40);
        run(&mut t, 5, 0.0, false);
        run(&mut t, 13, 0.0, true);
        assert_eq!(t.cursor, 18, "muting froze the playhead");
    }

    #[test]
    fn clear_disarms_pending_quantize_stop() {
        let mut t = LoopTrack::new(1000);
        t.apply(TrackCommand::Rec, true, 0, 100);
        run(&mut t, 30, 0.1, false);
        t.apply(TrackCommand::Rec, true, 0, 100); // arms the auto-stop
        t.apply(TrackCommand::Clear, true, 0, 100);
        t.apply(TrackCommand::Rec, true, 0, 100);
        run(&mut t, 250, 0.1, false);
        assert_eq!(t.state(), TrackState::Recording, "locked without a second press");
    }

    #[test]
    fn full_buffer_locks_instead_of_recording_silence_forever() {
        // Capacity 1000 is not a multiple of a 300-frame bar.
        let mut t = LoopTrack::new(1000);
        t.apply(TrackCommand::Rec, true, 0, 300);
        run(&mut t, 950, 0.1, false);
        t.apply(TrackCommand::Rec, true, 0, 300); // next bar would be 1200 > cap
        run(&mut t, 100, 0.1, false);
        assert_eq!(t.state(), TrackState::Playing);
        assert_eq!(t.length_frames, 900);

        let mut u = LoopTrack::new(1000);
        u.apply(TrackCommand::Rec, false, 0, 300);
        run(&mut u, 1200, 0.1, false);
        assert_eq!(u.state(), TrackState::Playing);
        assert_eq!(u.length_frames, 1000);
    }

    #[test]
    fn stop_during_overdub_keeps_the_take_and_undo_removes_it() {
        let mut t = recorded(20);
        t.apply(TrackCommand::Overdub, false, 0, 100);
        run(&mut t, 20, 1.0, false);
        t.apply(TrackCommand::PlayStop, false, 0, 100);
        assert_eq!(t.state(), TrackState::Stopped);
        assert!(!t.overdub_active);
        assert_eq!(t.layer_count, 2);
        t.apply(TrackCommand::Undo, false, 0, 100);
        assert_eq!(t.state(), TrackState::Stopped, "Undo started playback");
        assert_eq!(t.layer_count, 1);
    }
}
