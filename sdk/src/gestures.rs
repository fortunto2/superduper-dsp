//! One bounded edit history per instance. Window, main and bus threads produce.
//! Audio tries once. No parked waiter, heap growth or heap drop in the consumer.
use super::clap_helpers::ParamDef;
use atomic_float::AtomicF32;
use clack_common::events::Pckn;
use clack_common::utils::{ClapId, Cookie};
use clack_plugin::events::event_types::{ParamGestureBeginEvent, ParamGestureEndEvent, ParamValueEvent};
use clack_plugin::events::io::{InputEvents, OutputEvents};
use parking_lot::{Mutex, MutexGuard};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::time::{Duration, Instant};

/// How a gesture is spread over time, as a real hand spreads it.
///
/// REAPER 7.80 in Touch noticed the hand 10 to 25 ms after Begin (2026-12-26). Until then it still sent
/// the lane's old value, and when ours had left before that, it held the old one for the whole gesture:
/// 25 to 55 % of single edits. Hence `lead`, on the clock and in calls for long blocks. `hold` keeps the hand on the control after its last move, so wheel
/// steps, key repeats and an agent's quick edits are one gesture and not a queue of them.
struct Timing { lead: Duration, calls: u32, hold: Duration }

const TIMING: Timing = Timing { lead: Duration::from_millis(50), calls: 2, hold: Duration::from_millis(200) };

/// No block for this long: the sound stopped. The longest usual block, 16384 at 44.1 kHz, is 372 ms.
const ASLEEP: Duration = Duration::from_millis(500);

/// What of a control the host has not heard yet, for `apply_host_value`.
const NOTHING: u8 = 0;
const EDIT: u8 = 1;
/// The hand is still on it.
const DRAG: u8 = 2;

#[derive(Clone, Copy)]
enum Event { Begin, Value(f64), Follow(f64), End }

struct Param {
    min: f64,
    max: f64,
    drag: bool,
    host_open: bool,
    /// When the host got the open gesture's Begin, and in which call.
    begun: Option<(Instant, u32)>,
    /// When it got the gesture's last value.
    moved: Option<Instant>,
    seen: bool,
}

struct History {
    params: Vec<Param>,
    events: VecDeque<(usize, Event)>,
    latest: Vec<(usize, Event)>,
    generation: u64,
    calls: u32,
    timing: Timing,
}

impl History {
    /// The hand on the control: a gesture that is about to end goes on, or a new one begins.
    fn open(&mut self, i: usize) {
        match self.events.iter().rposition(|e| e.0 == i) {
            Some(k) if matches!(self.events[k].1, Event::End) => { self.events.remove(k); }
            _ => self.events.push_back((i, Event::Begin)),
        }
    }

    /// Values of `i` the host has not heard: a newer edit replaces them.
    fn forget(&mut self, i: usize) {
        self.events.retain(|&(j, event)| j != i || matches!(event, Event::Begin | Event::End));
    }

    fn end(&mut self, i: usize) {
        if std::mem::take(&mut self.params[i].drag) {
            self.events.push_back((i, Event::End));
        }
    }

    // At most four entries per ID after compaction: an owed End and a
    // replayed triple (or Begin + movement). Only Copy data in both buffers.
    fn compact(&mut self) {
        for &(i, event) in self.events.iter().rev() {
            if matches!(event, Event::Value(_) | Event::Follow(_)) && !self.params[i].seen {
                self.params[i].seen = true;
                self.latest.push((i, event));
            }
        }
        self.events.clear();
        for (i, p) in self.params.iter().enumerate() {
            if p.host_open { self.events.push_back((i, Event::End)); }
        }
        while let Some((i, event)) = self.latest.pop() {
            let p = &mut self.params[i];
            if let Event::Follow(_) = event {
                self.events.push_back((i, event));
                p.seen = false;
            } else {
                self.events.push_back((i, Event::Begin));
                self.events.push_back((i, event));
                if !p.drag { self.events.push_back((i, Event::End)); }
            }
        }
        for (i, p) in self.params.iter_mut().enumerate() {
            if p.drag && !p.seen { self.events.push_back((i, Event::Begin)); }
            p.seen = false;
        }
    }

    // Space beyond the limit holds one complete action (up to four
    // events, or one End per ID on close) before we reduce the history.
    fn limit(&self) -> usize { 4 * self.params.len() + 512 }

    fn trim(&mut self) {
        if self.events.len() >= self.limit() { self.compact(); }
    }
}

pub struct Edits {
    queue: Mutex<History>,
    flushed: Vec<AtomicBool>,
    /// `NOTHING`, `EDIT` or `DRAG` per control: see [`apply_host_value`].
    waiting: Vec<AtomicU8>,
    born: Instant,
    /// The last block, in nanoseconds since `born`; 0 until the first one after a (re)start.
    called: AtomicU64,
    invalid: AtomicBool,
    restart: AtomicBool,
}

impl Edits {
    pub fn new(defs: &[ParamDef]) -> Self {
        let params = defs.iter().map(|d| Param {
            min: d.min, max: d.max, drag: false, host_open: false, begun: None, moved: None, seen: false,
        }).collect();
        let n = defs.len();
        Self {
            queue: Mutex::new(History {
                generation: 0, calls: 0, timing: TIMING,
                params, events: VecDeque::with_capacity(5 * n + 516), latest: Vec::with_capacity(n),
            }),
            flushed: (0..n).map(|_| AtomicBool::new(false)).collect(),
            waiting: (0..n).map(|_| AtomicU8::new(NOTHING)).collect(),
            born: Instant::now(),
            called: AtomicU64::new(0),
            invalid: AtomicBool::new(false),
            restart: AtomicBool::new(false),
        }
    }

    pub fn flush_main(&self, input: &InputEvents, apply: impl FnOnce()) {
        self.flush(Some(self.writer()), input, apply);
    }

    pub fn flush_audio(&self, input: &InputEvents, apply: impl FnOnce()) {
        // Try once. If busy, store and leave marks. An edit in that same
        // microsecond can disagree with the host until the next movement.
        self.flush(self.queue.try_lock(), input, apply);
    }

    fn flush(&self, mut gate: Option<MutexGuard<'_, History>>, input: &InputEvents, apply: impl FnOnce()) {
        apply();
        for ev in input {
            let Some(id) = ev.as_event::<ParamValueEvent>().and_then(|v| v.param_id()) else { continue };
            if let Some(mark) = self.flushed.get(id.get() as usize) {
                mark.store(true, Ordering::Release);
                self.invalid.store(true, Ordering::Release);
            }
        }
        if let Some(q) = gate.as_mut() { self.cancel_flushed(q); }
    }

    /// For tests of what is sent and in which order, not when.
    #[doc(hidden)]
    pub fn send_at_once(&self) {
        self.writer().timing = Timing { lead: Duration::ZERO, calls: 0, hold: Duration::ZERO };
    }

    /// `waiting` as the queue has it now.
    fn settle(&self, q: &mut History) {
        q.trim();
        for &(i, event) in &q.events {
            if let Event::Value(_) = event { q.params[i].seen = true; }
        }
        for (p, waiting) in q.params.iter_mut().zip(&self.waiting) {
            let state = if !std::mem::take(&mut p.seen) { NOTHING } else if p.drag { DRAG } else { EDIT };
            waiting.store(state, Ordering::Release);
        }
    }

    pub fn restart(&self) {
        self.restart.store(true, Ordering::Release);
        self.called.store(0, Ordering::Release);
    }

    fn asleep(&self) -> bool {
        let last = self.called.load(Ordering::Acquire);
        last == 0 || self.born.elapsed().saturating_sub(Duration::from_nanos(last)) > ASLEEP
    }

    fn acquire(&self) -> Option<MutexGuard<'_, History>> {
        let mut q = self.queue.try_lock()?;
        self.cancel_flushed(&mut q);
        if self.restart.swap(false, Ordering::Acquire) && q.events.len() > 3 * q.params.len() {
            q.compact();
            self.settle(&mut q);
        }
        Some(q)
    }

    fn cancel_flushed(&self, q: &mut History) {
        if self.invalid.swap(false, Ordering::Acquire) {
            let History { params, events, .. } = &mut *q;
            for (p, mark) in params.iter_mut().zip(&self.flushed) {
                p.seen = mark.swap(false, Ordering::Acquire);
            }
            // Replace an accepted gesture's pending End, even
            // when its Begin was the last event the host accepted.
            events.retain(|&(i, e)| !params[i].seen || (params[i].drag && matches!(e, Event::Begin | Event::End)));
            for p in params { p.seen &= !p.drag; }
            for i in 0..q.params.len() {
                if std::mem::take(&mut q.params[i].seen) {
                    q.params[i].moved = None;
                    if q.params[i].host_open {
                        q.events.push_front((i, Event::End));
                    }
                }
            }
            self.settle(q);
        }
    }

    // Never called by audio. No waiter parks, so unlocking on audio
    // cannot require waking a blocked writer.
    fn writer(&self) -> MutexGuard<'_, History> {
        loop {
            if let Some(q) = self.acquire() { return q; }
            std::thread::yield_now();
        }
    }

    pub fn begin(&self, i: usize) {
        let mut q = self.writer();
        if !q.params[i].drag { q.open(i); }
        q.params[i].drag = true;
        self.settle(&mut q);
    }

    pub fn end(&self, i: usize) {
        let mut q = self.writer();
        q.end(i);
        self.settle(&mut q);
    }

    /// Ends the live drags and nothing more: a host may close the old
    /// window after it has opened the new one (AU does), so a "closed"
    /// state here would leave the new window dead.
    pub fn close(&self) {
        let mut q = self.writer();
        q.generation = q.generation.wrapping_add(1);
        let n = q.params.len();
        for i in 0..n { q.end(i); }
        self.settle(&mut q);
    }

    /// Companion controls without a host ID (e.g. formant bandwidth)
    /// belong to the same editor session and project as the press.
    pub fn generation(&self) -> u64 { self.writer().generation }

    pub fn drag_aux(&self, generation: u64, id: Option<usize>, store: impl FnOnce()) {
        let q = self.writer();
        if q.generation == generation && id.is_none_or(|i| q.params[i].drag) { store(); }
    }

    pub fn drag_to(&self, params: &[AtomicF32], i: usize, v: f32) {
        let mut q = self.writer();
        if !q.params[i].drag { return; }
        match q.params[i].host_value(v) {
            Some(v) => {
                self.waiting[i].store(DRAG, Ordering::Release);
                q.events.push_back((i, Event::Value(v)));
            }
            None => { q.forget(i); self.settle(&mut q); }
        }
        params[i].store(v, Ordering::Relaxed);
        if q.events.len() >= q.limit() { self.settle(&mut q); }
    }

    /// A discrete edit always supersedes a drag, including a cancelled one, and what the host has
    /// not heard of this control yet: the queue holds one such edit per control, however fast they come.
    pub fn set(&self, params: &[AtomicF32], i: usize, v: f32) {
        let Some(slot) = params.get(i) else { return };
        let mut q = self.writer();
        q.forget(i);
        if let Some(v) = q.params[i].host_value(v) {
            if !std::mem::take(&mut q.params[i].drag) { q.open(i); }
            self.waiting[i].store(EDIT, Ordering::Release);
            q.events.push_back((i, Event::Value(v)));
            q.events.push_back((i, Event::End));
        } else {
            q.end(i);
            self.settle(&mut q);
        }
        slot.store(v, Ordering::Relaxed);
        if q.events.len() >= q.limit() { self.settle(&mut q); }
    }

    /// Automatic changes never begin a latch gesture. A library rescan
    /// may require the host's slot to still equal its old selection.
    pub fn follow(&self, params: &[AtomicF32], i: usize, v: f32, expected: Option<f32>) {
        let mut q = self.writer();
        if let Some(old) = expected {
            if params[i].compare_exchange(old, v, Ordering::AcqRel, Ordering::Relaxed).is_err() { return; }
        } else {
            params[i].store(v, Ordering::Relaxed);
        }
        q.end(i);
        if let Some(v) = q.params[i].host_value(v) { q.events.push_back((i, Event::Follow(v))); }
        self.settle(&mut q);
    }

    /// Keep the stores and cancellation indivisible to other producers.
    /// Validate before writing. Never call the host while holding this gate.
    pub fn restore<T, E>(&self, store: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
        let mut q = self.writer();
        let value = store()?;
        q.generation = q.generation.wrapping_add(1);
        let History { params, events, .. } = &mut *q;
        events.clear();
        for (i, p) in params.iter_mut().enumerate() {
            p.drag = false;
            p.moved = None;
            if p.host_open { events.push_back((i, Event::End)); }
        }
        self.settle(&mut q);
        Ok(value)
    }

    #[doc(hidden)]
    pub fn pending(&self, id: usize) -> bool {
        self.writer().events.iter().any(|(i, _)| *i == id)
    }
}

impl Param {
    fn host_value(&self, v: f32) -> Option<f64> {
        (self.min as f32..=self.max as f32).contains(&v).then(|| (v as f64).max(self.min).min(self.max))
    }
}

/// The host's values for this block, before `emit_param_edits`.
pub fn apply_host_values(edits: &Edits, params: &[AtomicF32], input: &InputEvents) {
    for event in input {
        if let Some(value) = event.as_event::<ParamValueEvent>() { apply_host_value(edits, params, value); }
    }
}

/// One of them, for instruments that take each event at its own sample.
///
/// While an edit of the control waits to be sent, the host still speaks of the time before the hand,
/// and is not heard. The other way round when the sound starts: what the host sends with the first
/// block is newer than an edit from before it (an offline render after a recall), and the edit goes.
/// Not while the hand is on the control with a move still unsent.
pub fn apply_host_value(edits: &Edits, params: &[AtomicF32], value: &ParamValueEvent) {
    let Some(i) = value.param_id().map(|id| id.get() as usize) else { return };
    let Some(slot) = params.get(i) else { return };
    match edits.waiting.get(i).map_or(NOTHING, |w| w.load(Ordering::Acquire)) {
        NOTHING => {}
        EDIT if edits.asleep() => {
            edits.flushed[i].store(true, Ordering::Release);
            edits.invalid.store(true, Ordering::Release);
        }
        _ => return,
    }
    slot.store(value.value() as f32, Ordering::Relaxed);
}

pub fn emit_param_edits(edits: &Edits, output: &mut OutputEvents) {
    emit_param_edits_at(edits, output, 0);
}

/// Note producers spend output slots on notes first. Stamp remaining
/// edits at the last frame so CLAP timestamps stay in order.
pub fn emit_after_notes(edits: &Edits, output: &mut OutputEvents, frames: usize) {
    emit_param_edits_at(edits, output, frames.saturating_sub(1) as u32);
}

/// A failed push leaves the exact event and all successors queued. An event that is early (see
/// [`Timing`]) waits, and so does what follows it for the same control; the others go on.
fn emit_param_edits_at(edits: &Edits, output: &mut OutputEvents, time: u32) {
    edits.called.store((edits.born.elapsed().as_nanos() as u64).max(1), Ordering::Release);
    let Some(mut q) = edits.acquire() else { return };
    if q.events.is_empty() { return; }
    let now = Instant::now();
    let mut room = 512;
    let History { params, events, calls, timing, .. } = &mut *q;
    *calls = calls.wrapping_add(1);
    events.retain(|&(i, event)| {
        let (id, p) = (ClapId::new(i as u32), &mut params[i]);
        p.seen |= match event {
            Event::Value(_) => p.begun.is_some_and(|(t, call)| now - t < timing.lead || calls.wrapping_sub(call) < timing.calls),
            Event::End => p.moved.is_some_and(|t| now - t < timing.hold),
            _ => false,
        };
        if room == 0 || p.seen { return true; }
        let sent = match event {
            Event::Begin => output.try_push(&ParamGestureBeginEvent::new(time, id)),
            Event::Value(v) | Event::Follow(v) => output.try_push(&ParamValueEvent::new(time, id, Pckn::match_all(), v, Cookie::empty())),
            Event::End => output.try_push(&ParamGestureEndEvent::new(time, id)),
        };
        if sent.is_err() { room = 0; return true; }
        room -= 1;
        match event {
            Event::Begin => (p.host_open, p.begun) = (true, Some((now, *calls))),
            Event::Value(_) => p.moved = Some(now),
            Event::End => (p.host_open, p.begun, p.moved) = (false, None, None),
            Event::Follow(_) => (),
        }
        false
    });
    for p in params { p.seen = false; }
    edits.settle(&mut q);
}

#[cfg(test)]
mod tests {
    use super::*;
    use clack_plugin::events::io::{EventBuffer, OutputEventBuffer, TryPushError};
    use clack_plugin::events::UnknownEvent;

    const PARAMS: &[ParamDef] = &[
        ParamDef { id: 0, name: b"Mix", min: 0.0, max: 1.0, default: 0.5, unit: "" },
        ParamDef { id: 1, name: b"Mode", min: 0.0, max: 3.0, default: 0.0, unit: "" },
    ];

    struct Queue(EventBuffer, usize);
    impl OutputEventBuffer for Queue {
        fn try_push(&mut self, event: &UnknownEvent) -> Result<(), TryPushError> {
            self.1 = self.1.checked_sub(1).ok_or(TryPushError::new())?;
            OutputEventBuffer::try_push(&mut self.0, event)
        }
    }


    fn drain(q: &Edits, room: usize) -> Vec<String> {
        let mut out = Queue(EventBuffer::new(), room);
        emit_param_edits(q, &mut OutputEvents::from_buffer(&mut out));
        let id = |p: Option<ClapId>| p.map_or(u32::MAX, |i| i.get());
        // clack's `as_core_event` does not know the gesture events: ask by type.
        out.0.iter()
            .map(|e| {
                if let Some(b) = e.as_event::<ParamGestureBeginEvent>() {
                    format!("begin {}", id(b.param_id()))
                } else if let Some(v) = e.as_event::<ParamValueEvent>() {
                    format!("{} = {}", id(v.param_id()), v.value())
                } else if let Some(x) = e.as_event::<ParamGestureEndEvent>() {
                    format!("end {}", id(x.param_id()))
                } else {
                    "?".to_string()
                }
            })
            .collect()
    }


    fn setup() -> (Edits, [AtomicF32; 2]) {
        let (q, p) = live();
        q.send_at_once();
        (q, p)
    }

    /// With the timing a host gets, and the sound running.
    fn live() -> (Edits, [AtomicF32; 2]) {
        let q = Edits::new(PARAMS);
        drain(&q, 9);
        (q, [AtomicF32::new(0.5), AtomicF32::new(0.0)])
    }

    fn from_host(q: &Edits, p: &[AtomicF32], i: u32, v: f64) {
        let mut host = EventBuffer::new();
        host.push(&ParamValueEvent::new(0, ClapId::new(i), Pckn::match_all(), v, Cookie::empty()));
        apply_host_values(q, p, &host.as_input());
    }

    #[test]
    fn compaction_releases_the_lane_before_drain() {
        let (q, p) = live();
        q.set(&p, 0, 0.25);
        q.follow(&p, 0, 0.5, None);
        let remaining = { let h = q.writer(); h.limit() - h.events.len() };
        for _ in 0..remaining { q.follow(&p, 1, 3., None); }
        from_host(&q, &p, 0, 1.);
        assert_eq!(p[0].load(Ordering::Relaxed), 1.);
    }

    const LEAD: Duration = TIMING.lead;
    const HOLD: Duration = TIMING.hold;

    #[test]
    fn the_hand_comes_first_and_the_lane_waits() {
        let (q, p) = live();
        q.set(&p, 0, 0.25);
        q.begin(1);
        q.drag_to(&p, 1, 3.);
        assert_eq!(drain(&q, 9), ["begin 0", "begin 1"], "one control does not hold up another");
        std::thread::sleep(LEAD);
        for i in 0..2 { from_host(&q, &p, i, 1.); }
        assert!(drain(&q, 9).is_empty(), "long blocks: the clock alone is not enough");
        assert_eq!([&p[0], &p[1]].map(|p| p.load(Ordering::Relaxed)), [0.25, 3.], "the lane's old value is not taken");
        assert_eq!(drain(&q, 9), ["0 = 0.25", "1 = 3"], "nor does the hand leave with the value");
        for i in 0..2 { from_host(&q, &p, i, 1.); }
        assert_eq!([&p[0], &p[1]].map(|p| p.load(Ordering::Relaxed)), [1., 1.], "sent: the host's word counts again");
        std::thread::sleep(HOLD);
        assert_eq!(drain(&q, 9), ["end 0"], "the drag goes on");
        q.end(1);
        assert_eq!(drain(&q, 9), ["end 1"]);
    }

    #[test]
    fn a_drag_holds_the_lane_off_at_every_step() {
        let (q, p) = live();
        q.begin(0);
        q.drag_to(&p, 0, 0.25);
        drain(&q, 9);
        std::thread::sleep(LEAD);
        drain(&q, 9);
        assert_eq!(drain(&q, 9), ["0 = 0.25"], "the first value is out, the hand is still on");
        q.drag_to(&p, 0, 0.75);
        from_host(&q, &p, 0, 0.25);
        assert_eq!(p[0].load(Ordering::Relaxed), 0.75, "a move the host has not heard");
        assert_eq!(drain(&q, 9), ["0 = 0.75"]);
    }

    #[test]
    fn when_the_sound_starts_the_host_is_newer_than_an_edit_from_before() {
        for (heard, by_clock) in [(false, false), (true, false), (false, true)] {
            let (mut q, p) = live();
            q.set(&p, 0, 0.25);
            q.set(&p, 1, 3.);
            if heard { assert_eq!(drain(&q, 9), ["begin 0", "begin 1"]); }
            if by_clock {
                // A host that stops calling without a word: the last block is long ago.
                q.born -= 2 * ASLEEP;
            } else {
                q.restart();
            }
            from_host(&q, &p, 0, 1.);
            assert_eq!([&p[0], &p[1]].map(|p| p.load(Ordering::Relaxed)), [1., 3.]);
            assert_eq!(drain(&q, 9), [if heard { "end 0" } else { "begin 1" }], "that edit goes, the other stays");
            from_host(&q, &p, 1, 1.);
            assert_eq!(p[1].load(Ordering::Relaxed), 3., "the sound runs: the lane waits again");
        }
    }

    #[test]
    fn a_hand_on_the_control_when_the_sound_starts_keeps_it() {
        let (q, p) = live();
        q.begin(0);
        q.drag_to(&p, 0, 0.25);
        q.restart();
        from_host(&q, &p, 0, 1.);
        assert_eq!(p[0].load(Ordering::Relaxed), 0.25);
        q.drag_to(&p, 0, 0.75);
        assert_eq!(p[0].load(Ordering::Relaxed), 0.75, "the drag is alive");
        q.end(0);
        q.restart();
        from_host(&q, &p, 0, 1.);
        assert_eq!(p[0].load(Ordering::Relaxed), 1., "let go before the start: an edit like any other");
    }

    #[test]
    fn a_click_and_a_grab_before_the_sound_starts_leave_the_drag_alive() {
        let (q, p) = live();
        q.set(&p, 0, 0.25);
        q.begin(0);
        q.restart();
        from_host(&q, &p, 0, 1.);
        drain(&q, 9);
        q.drag_to(&p, 0, 0.75);
        assert_eq!(p[0].load(Ordering::Relaxed), 0.75);
        // Let go by closing the window, or by a library change: an edit like any other.
        for close in [true, false] {
            let (q, p) = live();
            q.begin(0);
            q.drag_to(&p, 0, 0.25);
            if close { q.close(); } else { q.follow(&p, 0, 0.5, None); }
            q.restart();
            from_host(&q, &p, 0, 1.);
            assert_eq!(p[0].load(Ordering::Relaxed), 1., "close: {close}");
        }
    }

    #[test]
    fn a_second_of_wheel_is_one_gesture_without_a_backlog() {
        let (q, p) = live();
        let mut heard = vec![];
        for step in 1..=60 {
            q.set(&p, 0, step as f32 / 64.);
            std::thread::sleep(Duration::from_millis(2));
            heard.extend(drain(&q, 9));
            assert!(q.writer().events.len() <= 3);
        }
        std::thread::sleep(LEAD);
        heard.extend(drain(&q, 9));
        assert_eq!((&*heard[0], heard.last().unwrap().as_str()), ("begin 0", "0 = 0.9375"));
        assert!(heard[1..].iter().all(|e| e.starts_with("0 = ")), "{heard:?}");
        std::thread::sleep(HOLD);
        assert_eq!(drain(&q, 9), ["end 0"]);
    }

    #[test]
    fn what_did_not_come_through_the_queue_stays() {
        let (q, p) = live();
        q.set(&p, 0, 0.25);
        q.set(&p, 1, 1.);
        // A MIDI controller, and a value a library rescan chose.
        p[0].store(0.75, Ordering::Relaxed);
        q.follow(&p, 1, 3., None);
        for _ in 0..3 { drain(&q, 9); std::thread::sleep(LEAD); }
        assert_eq!([&p[0], &p[1]].map(|p| p.load(Ordering::Relaxed)), [0.75, 3.]);
        std::thread::sleep(HOLD);
        assert_eq!(drain(&q, 9), ["end 0", "end 1", "1 = 3"]);
    }

    #[test]
    fn the_host_is_heard_again_when_a_waiting_edit_is_dropped() {
        for how in 0..3 {
            let (q, p) = live();
            q.set(&p, 1, 2.);
            match how {
                0 => q.set(&p, 1, 100.),
                1 => q.restore(|| Ok::<_, ()>(())).unwrap(),
                _ => {
                    let mut host = EventBuffer::new();
                    host.push(&ParamValueEvent::new(0, ClapId::new(1), Pckn::match_all(), 0., Cookie::empty()));
                    q.flush_main(&host.as_input(), || ());
                }
            }
            from_host(&q, &p, 1, 1.);
            assert_eq!(p[1].load(Ordering::Relaxed), 1., "{how}");
        }
    }

    #[test]
    fn refused_recall_precedes_later_clicks_despite_host_automation() {
        let (q, p) = setup();
        q.set(&p, 1, 2.);
        assert!(drain(&q, 0).is_empty());
        q.set(&p, 0, 0.25);
        q.set(&p, 1, 3.);
        p[1].store(1., Ordering::Relaxed);
        let got: Vec<_> = (0..10).flat_map(|_| drain(&q, 1)).collect();
        assert_eq!(got, ["begin 1","begin 0","0 = 0.25","end 0","1 = 3","end 1"]);
    }

    #[test]
    fn release_and_press_between_callbacks() {
        let (q, p) = setup();
        q.begin(0);
        assert_eq!(drain(&q, 2), ["begin 0"]);
        q.end(0);
        q.begin(0);
        q.drag_to(&p, 0, 0.25);
        q.drag_to(&p, 0, 0.5);
        q.end(0);
        assert_eq!(drain(&q, 8), ["0 = 0.25","0 = 0.5","end 0"]);
    }

    #[test]
    fn restore_only_closes_begins_the_host_accepted() {
        for room in 0..=3 {
            let (q, p) = setup();
            q.set(&p, 1, 3.);
            q.set(&p, 0, 1.);
            assert_eq!(drain(&q, room).len(), room);
            q.restore(|| Ok::<_, ()>(())).unwrap();
            q.restore(|| Ok::<_, ()>(())).unwrap();
            let expected = if room == 1 || room == 2 { vec!["end 1"] } else { vec![] };
            assert_eq!(drain(&q, 9), expected);
        }
    }

    #[test]
    fn cancelled_drag_cannot_overwrite_loaded_value() {
        let (q, p) = setup();
        q.begin(0);
        q.drag_to(&p, 0, 1.);
        assert_eq!(drain(&q, 1), ["begin 0"]);
        p[0].store(0.5, Ordering::Relaxed);
        q.restore(|| Ok::<_, ()>(())).unwrap();
        q.drag_to(&p, 0, 0.25);
        q.end(0);
        assert_eq!(p[0].load(Ordering::Relaxed), 0.5);
        q.set(&p, 0, 1.);
        assert_eq!(drain(&q, 6), ["0 = 1","end 0"]);
    }

    #[test]
    fn busy_returns_and_backlog_is_bounded_per_callback() {
        let (q, p) = setup();
        q.begin(0);
        for _ in 0..514 { q.drag_to(&p, 0, 1.); }
        q.end(0);
        let guard = q.writer();
        assert!(drain(&q, 600).is_empty());
        drop(guard);
        assert_eq!(drain(&q, 600).len(), 512);
        assert_eq!(drain(&q, 600).len(), 4);
        q.set(&p, 0, f32::NAN);
        q.set(&p, 1, 4.);
        assert!(drain(&q, 6).is_empty());
    }

    #[test]
    fn load_holds_gate_from_store_through_cancel() {
        let (q, p) = setup();
        q.begin(0);
        assert_eq!(drain(&q, 1), ["begin 0"]);
        let (go, ready) = std::sync::mpsc::sync_channel(0);
        let (seen, locked) = std::sync::mpsc::sync_channel::<bool>(0);
        std::thread::scope(|t| {
            let (edits, params) = (&q, &p);
            t.spawn(move || {
                edits.restore(|| {
                    params[0].store(0.5, Ordering::Relaxed);
                    go.send(()).unwrap();
                    assert!(locked.recv().unwrap(), "a movement could enter after the store");
                    Ok::<_, ()>(())
                }).unwrap();
            });
            ready.recv().unwrap();
            seen.send(q.queue.try_lock().is_none()).unwrap();
            q.drag_to(&p, 0, 0.9);
        });
        assert_eq!(p[0].load(Ordering::Relaxed), 0.5);
        assert_eq!(drain(&q, 5), ["end 0"]);
    }

    #[test]
    fn teardown_is_idempotent_and_failed_load_keeps_live_drag() {
        let (q, p) = setup();
        q.begin(0);
        q.begin(1);
        assert_eq!(drain(&q, 1), ["begin 0"]);
        q.restore(|| Err::<(), _>("invalid")).unwrap_err();
        q.drag_to(&p, 1, 2.);
        q.close();
        q.close();
        q.drag_to(&p, 0, 0.9);
        q.end(1);
        assert_eq!(drain(&q, 9), ["begin 1","1 = 2","end 0","end 1"]);
        assert_eq!(p[0].load(Ordering::Relaxed), 0.5);
    }

    #[test]
    fn capacity_keeps_last_actions_in_order_and_owed_end() {
        let (q, p) = setup();
        let cap = q.writer().events.capacity();
        q.begin(0);
        assert_eq!(drain(&q, 1), ["begin 0"]);
        q.drag_to(&p, 0, 0.25);
        let limit = q.writer().limit();
        for _ in 1..limit - 1 { q.follow(&p, 1, 3., None); }
        assert!(drain(&q, 0).is_empty());
        q.drag_to(&p, 0, 0.75);
        assert_eq!(drain(&q, 8), ["end 0","1 = 3","begin 0","0 = 0.75"]);
        q.end(0);
        assert_eq!(drain(&q, 8), ["end 0"]);
        assert_eq!(q.writer().events.capacity(), cap);
    }

    #[test]
    fn restart_compresses_clicks_but_a_later_follow_does_not_latch() {
        let (q, p) = setup();
        q.set(&p, 0, 0.25);
        q.set(&p, 1, 3.);
        q.follow(&p, 0, 1., Some(0.25));
        q.follow(&p, 0, 0., Some(0.25));
        q.restart();
        assert_eq!(drain(&q, 10), ["begin 1","1 = 3","end 1","0 = 1"]);
        assert_eq!(p[0].load(Ordering::Relaxed), 1.);
    }

    #[test]
    fn audio_flush_keeps_the_drag_alive() {
        for busy in [false, true] {
            let (q, p) = setup();
            q.begin(0);
            q.drag_to(&p, 0, 0.25);
            let mut host = EventBuffer::new();
            for i in 0..2 { host.push(&ParamValueEvent::new(0, ClapId::new(i), Pckn::match_all(), 0.5, Cookie::empty())); }
            let held = busy.then(|| q.writer());
            q.flush_audio(&host.as_input(), || crate::clap_helpers::apply_param_events(&p, &host.as_input()));
            drop(held);
            q.drag_to(&p, 0, 0.75);
            assert_eq!([&p[0], &p[1]].map(|v| v.load(Ordering::Relaxed)), [0.75, 0.5]);
            q.end(0);
            assert_eq!(drain(&q, 9), ["begin 0", "0 = 0.75", "end 0"]);
        }
    }

    #[test]
    fn busy_audio_flush_overrides_only_older_edits_for_that_id() {
        let (q, p) = setup();
        q.set(&p, 0, 0.25);
        q.set(&p, 1, 3.);
        assert_eq!(drain(&q, 1), ["begin 0"]);
        let mut host = EventBuffer::new();
        host.push(&ParamValueEvent::new(0, ClapId::new(0), Pckn::match_all(), 1., Cookie::empty()));
        let held = q.writer();
        q.flush_audio(&host.as_input(), || crate::clap_helpers::apply_param_events(&p, &host.as_input()));
        q.restart();
        assert!(drain(&q, 8).is_empty());
        drop(held);
        assert_eq!(p[0].load(Ordering::Relaxed), 1.);
        q.set(&p, 0, 0.5);
        assert_eq!(drain(&q, 10), ["begin 1","1 = 3","end 1","0 = 0.5","end 0"]);
    }

    #[test]
    fn restart_progresses_one_slot_at_a_time_even_during_a_drag() {
        let (q, p) = setup();
        q.set(&p, 0, 0.25);
        q.begin(1);
        q.drag_to(&p, 1, 2.);
        for expected in ["begin 0", "0 = 0.25", "end 0", "begin 1", "1 = 2"] {
            q.restart();
            assert_eq!(drain(&q, 1), [expected]);
        }
        q.drag_to(&p, 1, 3.);
        q.end(1);
        q.restart();
        assert_eq!(drain(&q, 5), ["1 = 3", "end 1"]);
    }

    #[test]
    fn a_window_opened_before_the_old_one_closes_can_drag() {
        let (q, p) = setup();
        q.begin(1);
        q.close();
        assert_eq!(drain(&q, 5), ["begin 1", "end 1"]);
        let generation = q.generation();
        q.begin(0);
        q.drag_to(&p, 0, 0.75);
        q.drag_aux(generation, Some(0), || p[1].store(3., Ordering::Relaxed));
        q.end(0);
        assert_eq!(drain(&q, 5), ["begin 0", "0 = 0.75", "end 0"]);
        assert_eq!((p[0].load(Ordering::Relaxed), p[1].load(Ordering::Relaxed)), (0.75, 3.));
    }

    #[test]
    fn flush_cannot_cancel_a_newer_editor_set() {
        for audio in [false, true] { set_during_flush(audio); }
    }

    fn set_during_flush(audio: bool) {
        let (q, p) = setup();
        q.set(&p, 0, 0.25);
        let (go, ready) = std::sync::mpsc::sync_channel(0);
        let (seen, locked) = std::sync::mpsc::sync_channel::<bool>(0);
        std::thread::scope(|t| {
            let (edits, params) = (&q, &p);
            t.spawn(move || {
                let mut host = EventBuffer::new();
                host.push(&ParamValueEvent::new(0, ClapId::new(0), Pckn::match_all(), 0.5, Cookie::empty()));
                let apply = || {
                    crate::clap_helpers::apply_param_events(params, &host.as_input());
                    go.send(()).unwrap();
                    assert!(locked.recv().unwrap(), "writer admitted after host store");
                };
                if audio { edits.flush_audio(&host.as_input(), apply); }
                else { edits.flush_main(&host.as_input(), apply); }
            });
            ready.recv().unwrap();
            seen.send(q.acquire().is_none()).unwrap();
            q.set(&p, 0, 0.75);
        });
        assert_eq!(p[0].load(Ordering::Relaxed), 0.75);
        assert_eq!(drain(&q, 5), ["begin 0", "0 = 0.75", "end 0"]);
    }
}
