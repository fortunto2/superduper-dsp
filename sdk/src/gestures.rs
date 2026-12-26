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
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// A host in Touch or Latch takes a block or two to notice the hand: until then it still sends the
/// lane's old value, and then holds that value for the whole gesture. So the hand comes first and
/// moves this much later, as a real one does.
const LEAD: Duration = Duration::from_millis(50);

#[derive(Clone, Copy)]
enum Event { Begin, Value(f64), Follow(f64), End }

struct Param {
    min: f64,
    max: f64,
    drag: bool,
    host_open: bool,
    /// When the host got the open gesture's Begin.
    begun: Option<Instant>,
    seen: bool,
}

struct History {
    params: Vec<Param>,
    events: VecDeque<(usize, Event)>,
    latest: Vec<(usize, Event)>,
    generation: u64,
    lead: Duration,
}

impl History {
    fn end(&mut self, i: usize) {
        if std::mem::take(&mut self.params[i].drag) {
            self.events.push_back((i, Event::End));
        }
    }

    /// What the host is told about `v`. A value outside the range stays inside the plugin, and an
    /// older one still waiting must not come back over it.
    fn host_value(&mut self, i: usize, v: f32) -> Option<f64> {
        let p = &self.params[i];
        if (p.min as f32..=p.max as f32).contains(&v) { return Some((v as f64).max(p.min).min(p.max)); }
        self.events.retain(|&(j, event)| j != i || matches!(event, Event::Begin | Event::End));
        None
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
    invalid: AtomicBool,
    restart: AtomicBool,
}

impl Edits {
    pub fn new(defs: &[ParamDef]) -> Self {
        let params = defs.iter().map(|d| Param {
            min: d.min, max: d.max, drag: false, host_open: false, begun: None, seen: false,
        }).collect();
        let n = defs.len();
        Self {
            queue: Mutex::new(History {
                generation: 0,
                lead: LEAD,
                params, events: VecDeque::with_capacity(5 * n + 516), latest: Vec::with_capacity(n),
            }),
            flushed: (0..n).map(|_| AtomicBool::new(false)).collect(),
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
    pub fn set_lead(&self, lead: Duration) { self.writer().lead = lead; }

    pub fn restart(&self) { self.restart.store(true, Ordering::Release); }

    fn acquire(&self) -> Option<MutexGuard<'_, History>> {
        let mut q = self.queue.try_lock()?;
        self.cancel_flushed(&mut q);
        if self.restart.swap(false, Ordering::Acquire) && q.events.len() > 3 * q.params.len() {
            q.compact();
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
            events.retain(|&(i, _)| !params[i].seen);
            for i in 0..q.params.len() {
                if std::mem::take(&mut q.params[i].seen) {
                    q.params[i].drag = false;
                    if q.params[i].host_open {
                        q.events.push_front((i, Event::End));
                    }
                }
            }
            q.trim();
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
        q.end(i);
        q.params[i].drag = true;
        q.events.push_back((i, Event::Begin));
        q.trim();
    }

    pub fn end(&self, i: usize) {
        let mut q = self.writer();
        q.end(i);
        q.trim();
    }

    /// Ends the live drags and nothing more: a host may close the old
    /// window after it has opened the new one (AU does), so a "closed"
    /// state here would leave the new window dead.
    pub fn close(&self) {
        let mut q = self.writer();
        q.generation = q.generation.wrapping_add(1);
        let n = q.params.len();
        for i in 0..n { q.end(i); }
        q.trim();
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
        params[i].store(v, Ordering::Relaxed);
        if let Some(v) = q.host_value(i, v) { q.events.push_back((i, Event::Value(v))); }
        q.trim();
    }

    /// A discrete edit always supersedes a drag, including a cancelled one.
    pub fn set(&self, params: &[AtomicF32], i: usize, v: f32) {
        let Some(slot) = params.get(i) else { return };
        let mut q = self.writer();
        q.end(i);
        slot.store(v, Ordering::Relaxed);
        if let Some(v) = q.host_value(i, v) {
            q.events.push_back((i, Event::Begin));
            q.events.push_back((i, Event::Value(v)));
            q.events.push_back((i, Event::End));
        }
        q.trim();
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
        if let Some(v) = q.host_value(i, v) { q.events.push_back((i, Event::Follow(v))); }
        q.trim();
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
            if p.host_open { events.push_back((i, Event::End)); }
        }
        Ok(value)
    }

    #[doc(hidden)]
    pub fn pending(&self, id: usize) -> bool {
        self.writer().events.iter().any(|(i, _)| *i == id)
    }
}

pub fn emit_param_edits(edits: &Edits, params: &[AtomicF32], output: &mut OutputEvents) {
    emit_param_edits_at(edits, params, output, 0);
}

/// Note producers spend output slots on notes first. Stamp remaining
/// edits at the last frame so CLAP timestamps stay in order.
pub fn emit_after_notes(edits: &Edits, params: &[AtomicF32], output: &mut OutputEvents, frames: usize) {
    emit_param_edits_at(edits, params, output, frames.saturating_sub(1) as u32);
}

/// A failed push leaves the exact event and all successors queued. A value whose gesture the host
/// has only just seen waits for `LEAD`, and what follows it for the same control waits behind it.
fn emit_param_edits_at(edits: &Edits, slots: &[AtomicF32], output: &mut OutputEvents, time: u32) {
    let Some(mut q) = edits.acquire() else { return };
    if q.events.is_empty() { return; }
    let now = Instant::now();
    let mut room = 512;
    let History { params, events, lead, .. } = &mut *q;
    events.retain(|&(i, event)| {
        let (id, p) = (ClapId::new(i as u32), &mut params[i]);
        if matches!(event, Event::Value(_)) && p.begun.is_some_and(|t| now.duration_since(t) < *lead) { p.seen = true; }
        // The hand wins over what the host sent before it noticed: the control stays where it was put.
        if let (Event::Value(v), _) | (Event::Follow(v), true) = (event, p.seen) {
            if let Some(slot) = slots.get(i) { slot.store(v as f32, Ordering::Relaxed); }
        }
        if room == 0 || p.seen { return true; }
        let sent = match event {
            Event::Begin => output.try_push(&ParamGestureBeginEvent::new(time, id)),
            Event::Value(v) | Event::Follow(v) => output.try_push(&ParamValueEvent::new(time, id, Pckn::match_all(), v, Cookie::empty())),
            Event::End => output.try_push(&ParamGestureEndEvent::new(time, id)),
        };
        if sent.is_err() { room = 0; return true; }
        room -= 1;
        match event {
            Event::Begin => (p.host_open, p.begun) = (true, Some(now)),
            Event::End => (p.host_open, p.begun) = (false, None),
            _ => (),
        }
        false
    });
    for p in params { p.seen = false; }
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


    fn drain(q: &Edits, room: usize) -> Vec<String> { drain_into(q, &[], room) }

    fn drain_into(q: &Edits, params: &[AtomicF32], room: usize) -> Vec<String> {
        let mut out = Queue(EventBuffer::new(), room);
        emit_param_edits(q, params, &mut OutputEvents::from_buffer(&mut out));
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
        let q = Edits::new(PARAMS);
        q.set_lead(Duration::ZERO);
        (q, [AtomicF32::new(0.5), AtomicF32::new(0.0)])
    }

    // REAPER 7.80 in Touch: the lane's old value arrives 10 to 25 ms after a Begin, and REAPER then
    // holds it for the whole gesture if ours was sent before it.
    #[test]
    fn the_hand_comes_first_and_wins_over_the_value_the_host_still_sends() {
        let (q, p) = setup();
        q.set_lead(Duration::from_secs(600));
        q.set(&p, 0, 0.25);
        q.set(&p, 1, 3.);
        q.begin(0);
        q.drag_to(&p, 0, 0.75);
        assert_eq!(drain_into(&q, &p, 9), ["begin 0", "begin 1"], "one control does not hold up another");
        p[0].store(0.5, Ordering::Relaxed);
        p[1].store(0., Ordering::Relaxed);
        assert!(drain_into(&q, &p, 9).is_empty(), "neither the value nor what follows it");
        assert_eq!([&p[0], &p[1]].map(|p| p.load(Ordering::Relaxed)), [0.75, 3.], "the control stays where it was put");
        q.set_lead(Duration::ZERO);
        assert_eq!(drain_into(&q, &p, 9), ["0 = 0.25", "end 0", "1 = 3", "end 1", "begin 0", "0 = 0.75"]);
        p[0].store(0.5, Ordering::Relaxed);
        assert!(drain_into(&q, &p, 9).is_empty());
        assert_eq!(p[0].load(Ordering::Relaxed), 0.5, "sent: the host's word counts again");
        q.set(&p, 1, 2.);
        q.set(&p, 1, 100.);
        drain_into(&q, &p, 9);
        assert_eq!(p[1].load(Ordering::Relaxed), 100., "a waiting value does not undo a later one the host cannot hold");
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
        assert_eq!(got, ["begin 1","1 = 2","end 1","begin 0","0 = 0.25","end 0","begin 1","1 = 3","end 1"]);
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
        assert_eq!(drain(&q, 8), ["end 0","begin 0","0 = 0.25","0 = 0.5","end 0"]);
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
        assert_eq!(drain(&q, 6), ["end 0","begin 0","0 = 1","end 0"]);
    }

    #[test]
    fn busy_returns_and_backlog_is_bounded_per_callback() {
        let (q, p) = setup();
        for _ in 0..172 { q.set(&p, 0, 1.); }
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
        assert_eq!(drain(&q, 10), ["end 0","begin 1","1 = 3","end 1","begin 0","0 = 0.5","end 0"]);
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
