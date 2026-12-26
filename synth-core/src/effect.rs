//! The front half of every effect's `process()`, once.
//!
//! Each of the 31 effects repeated the same forty lines: denormal guard,
//! parameter events in, dirty / gesture events out, walk the ports, split
//! each channel into read and write halves, and a bypass path that copied
//! dry and returned — *before* the bus scope was fed, so a bypassed plugin
//! read as silence on the bus (measured 2026-10-21: `prefer: Morph` lost the
//! whole 808). `stereo_block` does all of it, and the scope always sees
//! what leaves the plugin, bypassed or not. The plugin supplies only its DSP
//! as a closure over `(l_in, l_out, Option<(r_in, r_out)>)`.
//!
//! ```ignore
//! fn process(&mut self, process: Process, mut audio: Audio, mut events: Events) -> Result<ProcessStatus, PluginError> {
//!     let shared = self.shared;
//!     let _denormals = effect::begin_events(&**shared, &process, &mut events);   // song time, params in, dirty/gesture out, FTZ on
//!     let p = self.settings();                        // one snapshot of the atomics per block
//!     effect::run_ports(&**shared, &mut audio, |l_in, l_out, r| {
//!         self.dsp.run(&p, l_in, l_out, r);
//!     })
//! }
//! ```

use atomic_float::AtomicF32;
use clack_plugin::prelude::*;
use clack_plugin::process::audio::PortPair;
use std::sync::atomic::{AtomicBool, Ordering};
use superduper_dsp_sdk::clap_helpers::{apply_param_events, emit_param_edits, split_io, ParamDef};

use crate::gui::LiveScope;

/// What the block runner needs from a plugin's shared state. Every plugin
/// already has these fields under these names; `impl_shared_host!` wires them.
pub trait SharedHost {
    fn defs(&self) -> &'static [ParamDef];
    fn params(&self) -> &[AtomicF32];
    fn dirty_params(&self) -> &[AtomicBool];
    fn gesture_begin(&self) -> &[AtomicBool];
    fn gesture_end(&self) -> &[AtomicBool];
    fn bypass(&self) -> &AtomicBool;
    fn scope(&self) -> &LiveScope;
}

/// `impl SharedHost` for a struct with the conventional fields, next to the
/// plugin's `PARAMS` table.
#[macro_export]
macro_rules! impl_shared_host {
    ($ty:ty) => {
        impl $crate::effect::SharedHost for $ty {
            fn defs(&self) -> &'static [::superduper_dsp_sdk::clap_helpers::ParamDef] { PARAMS }
            fn params(&self) -> &[::atomic_float::AtomicF32] { &self.params }
            fn dirty_params(&self) -> &[::std::sync::atomic::AtomicBool] { &self.dirty_params }
            fn gesture_begin(&self) -> &[::std::sync::atomic::AtomicBool] { &self.gesture_begin }
            fn gesture_end(&self) -> &[::std::sync::atomic::AtomicBool] { &self.gesture_end }
            fn bypass(&self) -> &::std::sync::atomic::AtomicBool { &self.bypass }
            fn scope(&self) -> &$crate::gui::LiveScope { &self.scope }
        }
    };
}

/// One block of a stereo (or mono) effect: [`begin_events`] then
/// [`run_ports`]. For a plugin whose DSP reads the parameters itself (EQ).
pub fn stereo_block<S, F>(shared: &S, process: &Process, audio: &mut Audio, events: &mut Events, dsp: F) -> Result<ProcessStatus, PluginError>
where
    S: SharedHost,
    F: FnMut(&[f32], &mut [f32], Option<(&[f32], &mut [f32])>),
{
    let _denormals = begin_events(shared, process, events);
    run_ports(shared, audio, dsp)
}

/// The event half: the block's song time to the bus key
/// (`LiveScope::begin_block`), parameter events in, dirty / gesture events
/// out. Call it
/// **before** snapshotting parameters for the block, or the block runs on
/// last block's values (one block of automation lag; chorus/filter/midside
/// had it for an hour on 2026-10-21).
///
/// Returns the denormal guard for the whole `process()` — hold it
/// (`let _denormals = …`). The runners flush denormals too, but work a
/// plugin does *between* this and the runner (the Looper applying a
/// record / overdub command to a buffer of subnormals) ran without FTZ and
/// clap-validator measured it 26–65× slower on subnormal input (2026-10-21).
#[must_use = "hold the guard for the whole process(): let _denormals = begin_events(..)"]
pub fn begin_events<S: SharedHost>(shared: &S, process: &Process, events: &mut Events) -> superduper_dsp_sdk::denormals::Guard {
    let guard = superduper_dsp_sdk::denormals::Guard::new();
    shared.scope().begin_block(process.transport);
    apply_param_events(shared.params(), events.input);
    emit_param_edits(shared.defs(), shared.params(), shared.dirty_params(), shared.gesture_begin(), shared.gesture_end(), events.output);
    guard
}

/// The audio half, every port pair. Denormals flushed for the block.
/// After the fade to dry the DSP sleeps and the input feeds the scope. Otherwise the
/// closure runs once per port and the scope gets the output. Mono ports hand
/// the closure `None` for the right channel.
pub fn run_ports<S, F>(shared: &S, audio: &mut Audio, mut dsp: F) -> Result<ProcessStatus, PluginError>
where
    S: SharedHost,
    F: FnMut(&[f32], &mut [f32], Option<(&[f32], &mut [f32])>),
{
    let fade = shared.scope().fade(shared.bypass().load(Ordering::Relaxed), audio.frames_count() as usize);
    run_ports_latched(shared, audio, false, |_, l, o, right| fade.render(l, o, right, |bypassed, l_in, l_out, r| {
        if bypassed { copy_dry(l_in, l_out, r) } else { dsp(l_in, l_out, r) }
    }))
}

/// [`run_ports`] where the closure sees the bypass flag and writes the
/// bypassed output itself — for a plugin whose bypass must keep its latency
/// delay running (Saturator, Double, Vocoder: bypass must not move PDC).
/// The scope is still fed from whatever the closure wrote.
pub fn run_ports_with<S, F>(shared: &S, audio: &mut Audio, dsp: F) -> Result<ProcessStatus, PluginError>
where
    S: SharedHost,
    F: FnMut(bool, &[f32], &mut [f32], Option<(&[f32], &mut [f32])>),
{
    run_ports_latched(shared, audio, shared.bypass().load(Ordering::Relaxed), dsp)
}

fn run_ports_latched<S: SharedHost, F>(shared: &S, audio: &mut Audio, bypassed: bool, mut dsp: F) -> Result<ProcessStatus, PluginError>
where F: FnMut(bool, &[f32], &mut [f32], Option<(&[f32], &mut [f32])>),
{
    let _denormals = superduper_dsp_sdk::denormals::Guard::new();
    let scope = shared.scope();
    for port_pair in audio {
        one_port(scope, bypassed, port_pair, &mut dsp)?;
    }
    scope.end_block();
    Ok(ProcessStatus::Continue)
}

/// [`run_ports`] for a plugin with a side-chain input: port 0 only. The key
/// port was read before (`KeyCapture::capture`), so walking every pair would
/// hand the closure the key as if it were audio to process.
pub fn run_main_port<S, F>(shared: &S, audio: &mut Audio, mut dsp: F) -> Result<ProcessStatus, PluginError>
where
    S: SharedHost,
    F: FnMut(&[f32], &mut [f32], Option<(&[f32], &mut [f32])>),
{
    run_main_fading(shared, audio, |bypassed, l_in, l_out, r| {
        if bypassed { copy_dry(l_in, l_out, r) } else { dsp(l_in, l_out, r) }
    })
}

/// [`run_main_port`] with the bypass flag handed to the closure (see
/// [`run_ports_with`]).
pub fn run_main_port_with<S, F>(shared: &S, audio: &mut Audio, mut dsp: F) -> Result<ProcessStatus, PluginError>
where
    S: SharedHost,
    F: FnMut(bool, &[f32], &mut [f32], Option<(&[f32], &mut [f32])>),
{
    let _denormals = superduper_dsp_sdk::denormals::Guard::new();
    let bypassed = shared.bypass().load(Ordering::Relaxed);
    if let Some(port_pair) = audio.port_pair(0) {
        one_port(shared.scope(), bypassed, port_pair, &mut dsp)?;
    }
    shared.scope().end_block();
    Ok(ProcessStatus::Continue)
}

/// Stretch must keep recording dry input, even while fully bypassed.
pub fn run_main_fading<S: SharedHost, F>(shared: &S, audio: &mut Audio, mut dsp: F) -> Result<ProcessStatus, PluginError>
where F: FnMut(bool, &[f32], &mut [f32], Option<(&[f32], &mut [f32])>),
{
    run_main_port_with(shared, audio, |off, l, o, r| shared.scope().fade(off, l.len()).render(l, o, r, &mut dsp))
}

impl LiveScope {
    /// No pre-seek weight crosses a transport boundary.
    pub fn reset_fade(&self) { self.wet_frames.store(u8::MAX, Ordering::Relaxed); }

    /// Read before the runner advances the weight. Only a full bypass restarts a path.
    pub fn was_dry(&self) -> bool { self.wet_frames.load(Ordering::Relaxed) == 0 }

    pub fn fade(&self, off: bool, frames: usize) -> crate::bypass::Fade {
        let f = crate::bypass::Fade::new(self.wet_frames.load(Ordering::Relaxed), off);
        if frames != 0 { self.wet_frames.store(f.after(frames), Ordering::Relaxed); }
        f
    }

    /// Finish after all note batches so offsets are relative to the host block.
    pub fn instrument(&self, fade: crate::bypass::Fade, l: &mut [f32], r: &mut [f32]) {
        for (i, (a, b)) in l.iter_mut().zip(r).enumerate() {
            *a = fade.mix(i, 0., *a);
            *b = fade.mix(i, 0., *b);
            self.push((*a + *b) * 0.5);
        }
    }
}

impl crate::bypass::Fade {
    // Snapshot dry before the effect writes in place. Never pass a second
    // port's sidechain through the effect or advance a ramp per channel.
    fn render<F>(self, l: &[f32], o: &mut [f32], mut r: Option<(&[f32], &mut [f32])>, mut dsp: F)
    where F: FnMut(bool, &[f32], &mut [f32], Option<(&[f32], &mut [f32])>),
    {
        use crate::bypass::FRAMES;
        if self.wet() || self.dry() { return dsp(self.dry(), l, o, r); }
        let k = self.active_len(l.len());
        let n = k.min(FRAMES);
        let mut dl = [0.; FRAMES];
        let mut dr = [0.; FRAMES];
        dl[..n].copy_from_slice(&l[..n]);
        if let Some((ri, _)) = &r { dr[..n].copy_from_slice(&ri[..n]); }
        dsp(false, &l[..k], &mut o[..k], r.as_mut().map(|(a,b)| (&a[..k], &mut b[..k])));
        for i in 0..n { o[i] = self.mix(i, dl[i], o[i]); }
        if let Some((_, ro)) = &mut r {
            for i in 0..n { ro[i] = self.mix(i, dr[i], ro[i]); }
        }
        // The dry edge is an event even when the last ramp frame ends the block.
        // Stretch starts a fresh live take here, including for an empty dry slice.
        if self.going_dry() && self.after(k) == 0 { dsp(true, &l[k..], &mut o[k..], r.map(|(a,b)| (&a[k..], &mut b[k..]))); }
    }
}

fn copy_dry(l_in: &[f32], l_out: &mut [f32], r: Option<(&[f32], &mut [f32])>) {
    l_out.copy_from_slice(l_in);
    if let Some((r_in, r_out)) = r { r_out.copy_from_slice(r_in); }
}

fn one_port<F>(scope: &LiveScope, bypassed: bool, mut port_pair: PortPair<'_>, dsp: &mut F) -> Result<(), PluginError>
where
    F: FnMut(bool, &[f32], &mut [f32], Option<(&[f32], &mut [f32])>),
{
    let Some(channel_pairs) = port_pair.channels()?.into_f32() else { return Ok(()) };
    let mut chans = channel_pairs.into_iter();
    let Some((l_in, l_out)) = chans.next().and_then(split_io) else { return Ok(()) };
    let mut r = chans.next().and_then(split_io);
    dsp(bypassed, l_in, l_out, r.as_mut().map(|(ri, ro)| (*ri, &mut **ro)));
    match r {
        Some((_, r_out)) => for (a, b) in l_out.iter().zip(r_out.iter()) { scope.push(0.5 * (a + b)); },
        None => for a in l_out.iter() { scope.push(*a); },
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clack_plugin::events::event_types::{ParamGestureBeginEvent, ParamGestureEndEvent, ParamValueEvent};
    use clack_plugin::events::io::{EventBuffer, OutputEventBuffer, TryPushError};
    use clack_plugin::events::UnknownEvent;
    use clack_plugin::utils::ClapId;

    #[test]
    fn empty_return_does_not_restart_the_dry_take() {
        let mut edges = 0;
        for (start, off, n) in [(48, true, 48), (0, false, 0)] {
            crate::bypass::Fade::new(start, off).render(&[0.;48][..n], &mut [0.;48][..n], None,
                |dry, _, _, _| edges += usize::from(dry));
        }
        assert_eq!(edges, 1);
    }

    const PARAMS: &[ParamDef] = &[
        ParamDef { id: 0, name: b"Mix", min: 0.0, max: 1.0, default: 0.5, unit: "" },
        ParamDef { id: 1, name: b"Mode", min: 0.0, max: 3.0, default: 0.0, unit: "" },
    ];

    struct Shared {
        params: [AtomicF32; 2],
        dirty_params: [AtomicBool; 2],
        gesture_begin: [AtomicBool; 2],
        gesture_end: [AtomicBool; 2],
        bypass: AtomicBool,
        scope: LiveScope,
    }
    crate::impl_shared_host!(Shared);

    /// A host queue with room for so many events.
    struct Queue(EventBuffer, usize);
    impl OutputEventBuffer for Queue {
        fn try_push(&mut self, event: &UnknownEvent) -> Result<(), TryPushError> {
            self.1 = self.1.checked_sub(1).ok_or(TryPushError::new())?;
            OutputEventBuffer::try_push(&mut self.0, event)
        }
    }

    /// One block's front half, as the host sees it.
    fn block(s: &Shared) -> Vec<String> {
        block_with_room(s, usize::MAX)
    }

    fn block_with_room(s: &Shared, room: usize) -> Vec<String> {
        let (input, mut out) = (EventBuffer::new(), Queue(EventBuffer::new(), room));
        let process = Process { transport: None, steady_time: None };
        {
            let (input, mut output) = (input.as_input(), OutputEvents::from_buffer(&mut out));
            let mut events = Events { input: &input, output: &mut output };
            let _denormals = begin_events(s, &process, &mut events);
        }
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

    fn shared() -> Shared {
        Shared {
            params: [AtomicF32::new(0.25), AtomicF32::new(0.5)],
            dirty_params: Default::default(),
            gesture_begin: Default::default(),
            gesture_end: Default::default(),
            bypass: AtomicBool::new(false),
            scope: LiveScope::new(64),
        }
    }

    /// The window and the audio thread really run at once: whichever store of
    /// an edit a block lands between, the host gets Begin, Value, End.
    #[test]
    fn a_click_during_a_block_is_still_a_whole_gesture() {
        let s = shared();
        let idle = || [&s.gesture_end[1], &s.dirty_params[1], &s.gesture_begin[1]].iter().all(|f| !f.load(Ordering::Acquire));
        let (done, blocks) = (AtomicBool::new(false), std::sync::atomic::AtomicUsize::new(0));
        const EDITS: usize = 100_000;
        let heard = std::thread::scope(|t| {
            let host = t.spawn(|| {
                let mut heard = Vec::new();
                while !done.load(Ordering::Acquire) {
                    heard.extend(block(&s));
                    blocks.fetch_add(1, Ordering::Release);
                }
                heard.extend(block(&s));
                heard
            });
            let ctl = crate::ui_kit::Ctl::new(&s.params, PARAMS, &s.dirty_params, &s.gesture_begin, &s.gesture_end);
            for i in 0..EDITS {
                // Without the wait every edit would fall at the same point of a block.
                for _ in 0..i * 7 % 512 { std::hint::spin_loop(); }
                ctl.set(1, (i % 4) as f32);
                while !idle() { std::hint::spin_loop(); }
                // The flags fall while their block is still reading. An edit begun inside it is a second click
                // nanoseconds after the first, and its Begin would leave with the first one's End.
                let seen = blocks.load(Ordering::Acquire);
                while blocks.load(Ordering::Acquire) == seen { std::hint::spin_loop(); }
            }
            done.store(true, Ordering::Release);
            host.join().unwrap()
        });
        for (i, edit) in heard.chunks(3).enumerate() {
            assert_eq!(edit, ["begin 1".to_string(), format!("1 = {}", i % 4), "end 1".to_string()], "edit {i}");
        }
        assert_eq!(heard.len(), 3 * EDITS);
    }

    /// A stored value the table does not allow (Compressor's Voice Duck keeps
    /// SC HPF at 100 on a 0..=3 selector) is a different setting once a host
    /// clamps it and plays it back.
    #[test]
    fn a_value_outside_its_range_never_reaches_the_host() {
        let s = shared();
        for bad in [100.0, -1.0, f32::NAN] {
            crate::gui::recall_params(&s.params, &[0.75, bad], &s.dirty_params);
            assert_eq!(block(&s), ["0 = 0.75"]);
        }
        crate::gui::recall_params(&s.params, &[1.0, 3.0], &s.dirty_params);
        assert_eq!(block(&s), ["0 = 1", "1 = 3"], "the ends of the range are in it");
    }

    #[test]
    fn the_ends_of_a_range_reach_the_host_inside_it() {
        // As f32 the first is below 0.01 and the second above 0.3.
        let defs = [ParamDef { id: 0, name: b"Decay", min: 0.01, max: 0.3, default: 0.1, unit: "" }];
        for end in [0.01f32, 0.3] {
            let (params, dirty, idle) = ([AtomicF32::new(end)], [AtomicBool::new(true)], [AtomicBool::new(false)]);
            let mut out = Queue(EventBuffer::new(), 1);
            emit_param_edits(&defs, &params, &dirty, &idle, &idle, &mut OutputEvents::from_buffer(&mut out));
            let sent = out.0.iter().find_map(|e| e.as_event::<ParamValueEvent>()).expect("no value sent").value();
            assert!((0.01..=0.3).contains(&sent), "{end} went out as {sent}");
        }
    }

    #[test]
    fn a_full_queue_delays_the_rest_of_the_edits_in_order() {
        let s = shared();
        let ctl = crate::ui_kit::Ctl::new(&s.params, PARAMS, &s.dirty_params, &s.gesture_begin, &s.gesture_end);
        ctl.set(0, 1.0);
        ctl.set(1, 2.0);
        assert_eq!(block_with_room(&s, 1), ["begin 0"]);
        assert_eq!(block_with_room(&s, 3), ["0 = 1", "end 0", "begin 1"]);
        assert_eq!(block(&s), ["1 = 2", "end 1"]);
    }

    #[test]
    fn an_edit_reaches_the_host_as_begin_value_end() {
        let s = shared();
        let raise = |f: &AtomicBool| f.store(true, Ordering::Relaxed);
        // A click on a choice raises all three within one block.
        raise(&s.dirty_params[1]);
        raise(&s.gesture_begin[1]);
        raise(&s.gesture_end[1]);
        assert_eq!(block(&s), ["begin 1", "1 = 0.5", "end 1"]);
        assert!(block(&s).is_empty(), "each edit is sent once");
        // A drag over several blocks.
        raise(&s.gesture_begin[0]);
        raise(&s.dirty_params[0]);
        assert_eq!(block(&s), ["begin 0", "0 = 0.25"]);
        raise(&s.dirty_params[0]);
        raise(&s.gesture_end[0]);
        assert_eq!(block(&s), ["0 = 0.25", "end 0"]);
    }
}
