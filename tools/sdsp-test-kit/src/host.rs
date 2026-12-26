//! An in-process CLAP host, once, instead of once per plugin.
//!
//! This is the harness that every `clap_e2e.rs` was carrying its own copy of.
//! Nothing here is clever — it is the same activate / start_processing / block
//! loop — but having it in one place is what makes a quality suite per plugin
//! cheap enough that all thirty can have one.

use clack_host::events::io::{EventBuffer, OutputEvents};
use clack_host::prelude::*;
use clack_host::process::audio_buffers::{
    AudioPortBuffer, AudioPortBufferType, AudioPorts, InputChannel,
};
use clack_plugin::entry::SinglePluginEntry;

/// What the kit needs to know to drive a plugin.
pub trait PluginUnderTest {
    /// The plugin type, as passed to `SinglePluginEntry`.
    type Plugin: clack_plugin::prelude::DefaultPluginFactory + 'static;
    /// Its CLAP id, e.g. `c"co.superduperai.saturator"`.
    const ID: &'static std::ffi::CStr;
}

struct KitHostShared;

impl SharedHandler<'_> for KitHostShared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}

impl clack_extensions::log::HostLogImpl for KitHostShared {
    fn log(&self, severity: clack_extensions::log::LogSeverity, message: &str) {
        eprintln!("[plugin {severity}] {message}");
    }
}

struct KitHost;

impl HostHandlers for KitHost {
    type Shared<'a> = KitHostShared;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();

    fn declare_extensions(
        builder: &mut HostExtensions<Self>,
        _: &Self::Shared<'_>,
    ) {
        builder.register::<clack_extensions::log::HostLog>();
    }
}

/// Run a stereo signal through a plugin and return its output.
///
/// `events` is called once per block with the block's start frame, so a caller
/// can inject notes or parameter changes at a known position.
pub fn render_with<P: PluginUnderTest>(
    sr: f64,
    block: usize,
    input_l: &[f32],
    input_r: &[f32],
    events: impl FnMut(usize, &mut EventBuffer) + Send,
) -> (Vec<f32>, Vec<f32>) {
    render_layout::<P>(sr, block, input_l, Some(input_r), None, events)
}

/// Exercise the actual mono port or a transport reset between blocks.
pub fn render_layout<P: PluginUnderTest>(
    sr: f64,
    block: usize,
    input_l: &[f32],
    input_r: Option<&[f32]>,
    reset_at: Option<usize>,
    events: impl FnMut(usize, &mut EventBuffer) + Send,
) -> (Vec<f32>, Vec<f32>) {
    render_with_callbacks::<P>(sr, block, input_l, input_r, reset_at, events, false)
}

/// Service requested main-thread work between audio blocks in tests.
pub fn render_with_callbacks<P: PluginUnderTest>(
    sr: f64,
    block: usize,
    input_l: &[f32],
    input_r: Option<&[f32]>,
    reset_at: Option<usize>,
    events: impl FnMut(usize, &mut EventBuffer) + Send,
    callbacks: bool,
) -> (Vec<f32>, Vec<f32>) {
    render_layout_with_flush::<P>(sr, block, input_l, input_r, reset_at, &[], events, callbacks)
}

/// Flush these parameter changes immediately before reset, with no process
/// call between them. Models a stopped transport and a GUI or host edit.
pub fn render_layout_with_flush<P: PluginUnderTest>(
    sr: f64,
    block: usize,
    input_l: &[f32],
    input_r: Option<&[f32]>,
    reset_at: Option<usize>,
    before_reset: &[(u32, f64)],
    events: impl FnMut(usize, &mut EventBuffer) + Send,
    callbacks: bool,
) -> (Vec<f32>, Vec<f32>) {
    crate::transitions::rendered::<P>();
    render_case::<P>(sr, block, input_l, input_r, reset_at, before_reset, events, callbacks, &[], &[], block).0
}

// Bypass is persisted state. Use the plugin's own schema between blocks.
fn edited_state(instance: &mut PluginInstance<KitHost>, edits: &[(usize, f64)]) -> serde_json::Value {
    use clack_extensions::state::PluginState;
    let mut handle = instance.plugin_handle();
    let mut bytes = Vec::new();
    handle.get_extension::<PluginState>().expect("state").save(&mut handle, &mut bytes).unwrap();
    let mut state: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert!(state["bypass"].is_boolean());
    for &(id, v) in edits { state["params"][id] = v.into(); }
    state
}

fn set_bypass(instance: &mut PluginInstance<KitHost>, state: &mut serde_json::Value, changes: &[(usize, bool)], pos: usize) {
    use clack_extensions::state::PluginState;
    if let Some(&(_, bypass)) = changes.iter().find(|(at, _)| *at == pos) {
        state["bypass"] = bypass.into();
        let bytes = serde_json::to_vec(state).unwrap();
        let mut h = instance.plugin_handle();
        h.get_extension::<PluginState>().unwrap().load(&mut h, &mut bytes.as_slice()).unwrap();
    }
}

pub fn render_case<P: PluginUnderTest>(
    sr: f64,
    block: usize,
    input_l: &[f32],
    input_r: Option<&[f32]>,
    reset_at: Option<usize>,
    before_reset: &[(u32, f64)],
    mut events: impl FnMut(usize, &mut EventBuffer) + Send,
    callbacks: bool,
    edits: &[(usize, f64)],
    changes: &[(usize, bool)],
    advertised: usize,
) -> ((Vec<f32>, Vec<f32>), usize) {
    let channels = if input_r.is_some() { 2 } else { 1 };
    let input_r = input_r.unwrap_or(input_l);
    let entry =
        PluginEntry::load_from_clack::<SinglePluginEntry<P::Plugin>>(c"/in/process/sdsp-test-kit")
            .expect("plugin entry loads");
    let host_info =
        HostInfo::new("SuperDuper Test Kit", "SuperDuperAI", "https://superduperai.co", "0.1")
            .unwrap();
    let mut instance =
        PluginInstance::<KitHost>::new(|_| KitHostShared, |_| (), &entry, P::ID, &host_info)
            .expect("plugin instantiates");

    let mut state = if changes.is_empty() { serde_json::Value::Null } else { edited_state(&mut instance, edits) };
    set_bypass(&mut instance, &mut state, changes, 0);
    let frames = input_l.len().min(input_r.len());
    let cfg = PluginAudioConfiguration {
        sample_rate: sr,
        min_frames_count: 1,
        max_frames_count: advertised as u32,
    };
    let stopped = instance.activate(|_, _| (), cfg).expect("activate");

    let latency = {
        let mut h = instance.plugin_handle();
        h.get_extension::<clack_extensions::latency::PluginLatency>().map_or(0, |e| e.get(&mut h) as usize)
    };
    let mut out_l = vec![0.0_f32; frames];
    let mut out_r = vec![0.0_f32; frames];

    // The API insists start_processing happens in an audio-thread context.
    let (ol, or) = (&mut out_l, &mut out_r);
    let stopped = std::thread::scope(|s| {
        let (tick, ticks) = std::sync::mpsc::sync_channel(0);
        let (done, resume) = std::sync::mpsc::sync_channel(0);
        let audio = s.spawn(move || {
            let mut proc = stopped.start_processing().expect("start_processing");
            let mut in_ports = AudioPorts::with_capacity(2, 1);
            let mut out_ports = AudioPorts::with_capacity(2, 1);

            // Allocated once, with room to grow, and cleared per block. Created
            // fresh inside the loop they grew on their first push — which
            // happens *inside* the plugin's process(), so the allocation
            // counter blamed the plugin for the harness's own buffer growth.
            let mut ev_buf = EventBuffer::with_capacity(256);
            let mut out_ev = EventBuffer::with_capacity(256);

            let mut pos = 0;
            while pos < frames {
                // Split at a state change, e.g. 47 frames then one more.
                let block = changes.iter().map(|c| c.0).filter(|&at| at > pos)
                    .min().unwrap_or(frames).min(pos + block).min(frames) - pos;
                let mut in_l: Vec<f32> = input_l[pos..pos + block].to_vec();
                let mut in_r: Vec<f32> = input_r[pos..pos + block].to_vec();
                let mut chans: [&mut [f32]; 2] = [&mut in_l, &mut in_r];

                if reset_at == Some(pos) {
                    if !before_reset.is_empty() {
                        use clack_common::events::{event_types::ParamValueEvent, Pckn};
                        use clack_common::utils::{ClapId, Cookie};
                        use clack_extensions::params::PluginParams;
                        ev_buf.clear();
                        out_ev.clear();
                        for &(id, value) in before_reset {
                            ev_buf.push(&ParamValueEvent::new(0, ClapId::new(id), Pckn::match_all(), value, Cookie::empty()));
                        }
                        let mut handle = proc.plugin_handle();
                        let params = handle.get_extension::<PluginParams>().expect("params");
                        params.flush_active(&mut handle, &ev_buf.as_input(), &mut OutputEvents::from_buffer(&mut out_ev));
                    }
                    crate::alloc::check_reset(!changes.is_empty(), || proc.reset());
                }
                ev_buf.clear();
                out_ev.clear();
                events(pos, &mut ev_buf);
                let input_events = ev_buf.as_input();
                let mut output_events = OutputEvents::from_buffer(&mut out_ev);

                let audio_in = in_ports.with_input_buffers([AudioPortBuffer {
                    latency: 0,
                    channels: AudioPortBufferType::f32_input_only(
                        chans[..channels].iter_mut().map(|b| InputChannel::variable(*b)),
                    ),
                }]);

                let mut blk_l = vec![0.0_f32; block];
                let mut blk_r = vec![0.0_f32; block];
                let mut out_chans: [&mut [f32]; 2] = [&mut blk_l, &mut blk_r];
                let mut audio_out = out_ports.with_output_buffers([AudioPortBuffer {
                    latency: 0,
                    channels: AudioPortBufferType::f32_output_only(
                        out_chans[..channels].iter_mut().map(|b| &mut **b),
                    ),
                }]);

                // Only the plugin's own process() is inside the bracket; the
                // buffer shuffling above and below is the host's business.
                //
                // The first two blocks are not counted. Plugins legitimately do
                // one-time work on the first callback — Wave swaps in its
                // initial wavetable, the Sampler settles its library — and
                // those frees are not the per-block churn this is looking for.
                let counting = pos >= 2 * block;
                if counting {
                    crate::alloc::enter_rt();
                }
                let status = proc.process(
                    &audio_in, &mut audio_out, &input_events, &mut output_events, None, None,
                );
                if counting {
                    crate::alloc::exit_rt();
                }
                status.expect("process");

                ol[pos..pos + block].copy_from_slice(&blk_l);
                or[pos..pos + block].copy_from_slice(&blk_r);
                pos += block;
                if callbacks || changes.iter().any(|&(at, _)| pos == at) {
                    tick.send(pos).unwrap();
                    resume.recv().unwrap();
                }
            }
            proc.stop_processing()
        });
        while let Ok(pos) = ticks.recv() {
            if callbacks { instance.call_on_main_thread_callback(); }
            set_bypass(&mut instance, &mut state, changes, pos);
            done.send(()).unwrap();
        }
        audio.join()
        .expect("audio thread")
    });
    drop(stopped);
    ((out_l, out_r), latency)
}

/// Effects: signal in, signal out, no events.
pub fn render_effect<P: PluginUnderTest>(
    sr: f64,
    input_l: &[f32],
    input_r: &[f32],
) -> (Vec<f32>, Vec<f32>) {
    render_with::<P>(sr, 512, input_l, input_r, |_, _| {})
}

/// Instruments: silence in, one note held for `hold_s` of a `total_s` render.
pub fn render_instrument<P: PluginUnderTest>(
    sr: f64,
    key: u8,
    hold_s: f64,
    total_s: f64,
) -> (Vec<f32>, Vec<f32>) {
    use clack_host::events::event_types::{NoteOffEvent, NoteOnEvent};
    use clack_host::events::Pckn;

    let frames = (sr * total_s) as usize;
    let block = 512;
    let silence = vec![0.0_f32; frames];
    let off_at = (sr * hold_s) as usize;

    render_with::<P>(sr, block, &silence, &silence, move |pos, buf| {
        if pos == 0 {
            buf.push(&NoteOnEvent::new(0, Pckn::new(0u16, 0u16, key as u16, 0u32), 0.8));
        }
        if pos <= off_at && off_at < pos + block {
            buf.push(&NoteOffEvent::new(
                (off_at - pos) as u32,
                Pckn::new(0u16, 0u16, key as u16, 0u32),
                0.8,
            ));
        }
    })
}

/// What the host tells the plugin about the transport for one block.
#[derive(Debug, Clone, Copy)]
pub struct TransportSpec {
    pub playing: bool,
    pub pos_seconds: f64,
    pub tempo: f64,
}

/// A note event the plugin emitted, at a global frame position.
#[derive(Debug, Clone, PartialEq)]
pub struct OutNote {
    pub frame: usize,
    pub on: bool,
    pub channel: u16,
    pub key: u16,
    pub velocity: f64,
}

fn transport_event(t: &TransportSpec) -> clack_plugin::events::event_types::TransportEvent {
    use clap_sys::events::*;
    const SEC: f64 = (1u64 << 31) as f64;
    let mut flags = CLAP_TRANSPORT_HAS_TEMPO | CLAP_TRANSPORT_HAS_SECONDS_TIMELINE;
    if t.playing {
        flags |= CLAP_TRANSPORT_IS_PLAYING;
    }
    let raw = clap_event_transport {
        header: clap_event_header {
            size: std::mem::size_of::<clap_event_transport>() as u32,
            time: 0,
            space_id: CLAP_CORE_EVENT_SPACE_ID,
            type_: CLAP_EVENT_TRANSPORT,
            flags: 0,
        },
        flags,
        song_pos_beats: 0,
        song_pos_seconds: (t.pos_seconds * SEC) as i64,
        tempo: t.tempo,
        tempo_inc: 0.0,
        loop_start_beats: 0,
        loop_end_beats: 0,
        loop_start_seconds: 0,
        loop_end_seconds: 0,
        bar_start: 0,
        bar_number: 0,
        tsig_num: 4,
        tsig_denom: 4,
    };
    clack_plugin::events::event_types::TransportEvent::from_raw(&raw)
}

/// Like [`render_with`], with a transport per block and the plugin's note output collected.
/// `transport(start_frame)` is asked once per block; `None` = no transport info at all.
/// `process()` runs inside the allocation counter's bracket from the third block on.
pub fn render_session<P: PluginUnderTest>(
    sr: f64,
    block: usize,
    input_l: &[f32],
    input_r: &[f32],
    mut events: impl FnMut(usize, &mut EventBuffer) + Send,
    mut transport: impl FnMut(usize) -> Option<TransportSpec> + Send,
) -> (Vec<f32>, Vec<f32>, Vec<OutNote>) {
    use clack_host::events::spaces::CoreEventSpace;
    let entry =
        PluginEntry::load_from_clack::<SinglePluginEntry<P::Plugin>>(c"/in/process/sdsp-test-kit")
            .expect("plugin entry loads");
    let host_info =
        HostInfo::new("SuperDuper Test Kit", "SuperDuperAI", "https://superduperai.co", "0.1").unwrap();
    let mut instance =
        PluginInstance::<KitHost>::new(|_| KitHostShared, |_| (), &entry, P::ID, &host_info)
            .expect("plugin instantiates");
    let frames = input_l.len().min(input_r.len());
    let cfg = PluginAudioConfiguration { sample_rate: sr, min_frames_count: block as u32, max_frames_count: block as u32 };
    let stopped = instance.activate(|_, _| (), cfg).expect("activate");
    let mut out_l = vec![0.0_f32; frames];
    let mut out_r = vec![0.0_f32; frames];
    let mut notes: Vec<OutNote> = Vec::new();

    let (ol, or, nt) = (&mut out_l, &mut out_r, &mut notes);
    let stopped = std::thread::scope(|s| {
        s.spawn(move || {
            let mut proc = stopped.start_processing().expect("start_processing");
            let mut in_ports = AudioPorts::with_capacity(2, 1);
            let mut out_ports = AudioPorts::with_capacity(2, 1);
            let mut ev_buf = EventBuffer::with_capacity(256);
            let mut out_ev = EventBuffer::with_capacity(1024);
            let mut pos = 0;
            while pos + block <= frames {
                let mut in_l: Vec<f32> = input_l[pos..pos + block].to_vec();
                let mut in_r: Vec<f32> = input_r[pos..pos + block].to_vec();
                let mut chans: [&mut [f32]; 2] = [&mut in_l, &mut in_r];
                ev_buf.clear();
                out_ev.clear();
                events(pos, &mut ev_buf);
                let tr = transport(pos).map(|t| transport_event(&t));
                let input_events = ev_buf.as_input();
                let mut output_events = OutputEvents::from_buffer(&mut out_ev);
                let audio_in = in_ports.with_input_buffers([AudioPortBuffer {
                    latency: 0,
                    channels: AudioPortBufferType::f32_input_only(chans.iter_mut().map(|b| InputChannel::variable(*b))),
                }]);
                let mut blk_l = vec![0.0_f32; block];
                let mut blk_r = vec![0.0_f32; block];
                let mut out_chans: [&mut [f32]; 2] = [&mut blk_l, &mut blk_r];
                let mut audio_out = out_ports.with_output_buffers([AudioPortBuffer {
                    latency: 0,
                    channels: AudioPortBufferType::f32_output_only(out_chans.iter_mut().map(|b| &mut **b)),
                }]);
                let counting = pos >= 2 * block;
                if counting {
                    crate::alloc::enter_rt();
                }
                let status = proc.process(&audio_in, &mut audio_out, &input_events, &mut output_events, None, tr.as_ref());
                if counting {
                    crate::alloc::exit_rt();
                }
                status.expect("process");
                for ev in out_ev.iter() {
                    match ev.as_core_event() {
                        Some(CoreEventSpace::NoteOn(n)) => nt.push(OutNote {
                            frame: pos + n.header().time() as usize,
                            on: true,
                            channel: n.channel().into_specific().unwrap_or(0),
                            key: n.key().into_specific().unwrap_or(0),
                            velocity: n.velocity(),
                        }),
                        Some(CoreEventSpace::NoteOff(n)) => nt.push(OutNote {
                            frame: pos + n.header().time() as usize,
                            on: false,
                            channel: n.channel().into_specific().unwrap_or(0),
                            key: n.key().into_specific().unwrap_or(0),
                            velocity: n.velocity(),
                        }),
                        _ => {}
                    }
                }
                ol[pos..pos + block].copy_from_slice(&blk_l);
                or[pos..pos + block].copy_from_slice(&blk_r);
                pos += block;
            }
            proc.stop_processing()
        })
        .join()
        .expect("audio thread")
    });
    drop(stopped);
    (out_l, out_r, notes)
}

/// A real processor and the same controls its editor uses. Each plugin with a
/// note output supplies its own note source. Both must release C4 at frame 81.
#[macro_export]
macro_rules! check_note_priority {
    ($lib:ident, $ty:ident, $param:ident, |$s:ident| $init:block) => {
        $crate::check_edits_in_process!(four_slots_leave_room_for_note_off_before_two_edits, four_slots, $lib, $ty, $param, |$s| $init);
    };
}

/// The editor's value against the lane's old one that a host still sends: `hand_wins`.
#[macro_export]
macro_rules! check_hand_wins {
    ($lib:ident, $ty:ident, $param:ident) => {
        $crate::check_edits_in_process!(an_edit_wins_over_the_value_the_host_still_sends, hand_wins, $lib, $ty, $param, |_s| {});
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! check_edits_in_process {
    ($test:ident, $drive:ident, $lib:ident, $ty:ident, $param:ident, |$s:ident| $init:block) => {
        #[test]
        fn $test() {
            use clack_plugin::prelude::{DefaultPluginFactory, HostMainThreadHandle, HostSharedHandle, Plugin, PluginDescriptor, PluginError};
            use $lib::{PluginShared, PluginMainThread, PluginAudioProcessor, SharedParams, $ty as Instrument, $param};
            thread_local! {
                static CONTROLS: std::cell::RefCell<Option<SharedParams>> = const { std::cell::RefCell::new(None) };
            }
            struct Probe;
            impl Plugin for Probe {
                type AudioProcessor<'a> = PluginAudioProcessor<'a>;
                type Shared<'a> = PluginShared;
                type MainThread<'a> = PluginMainThread<'a>;
            }
            impl DefaultPluginFactory for Probe {
                fn get_descriptor() -> PluginDescriptor { Instrument::get_descriptor() }
                fn new_shared(_: HostSharedHandle<'_>) -> Result<PluginShared, PluginError> {
                    let s = PluginShared::new();
                    let $s = &s.inner;
                    $init
                    CONTROLS.with(|v| v.replace(Some(s.inner.clone())));
                    Ok(s)
                }
                fn new_main_thread<'a>(host: HostMainThreadHandle<'a>, s: &'a PluginShared) -> Result<PluginMainThread<'a>, PluginError> {
                    Instrument::new_main_thread(host, s)
                }
            }
            $crate::host::$drive::<Probe>(<Target as $crate::PluginUnderTest>::ID, $param, |editor| {
                CONTROLS.with(|v| {
                    let controls = v.borrow();
                    let s = controls.as_ref().unwrap();
                    editor(&s.dirty_params, &s.params);
                });
            });
            CONTROLS.with(|v| v.take());
        }
    };
}

/// What an editor does with the queue and the parameters, run on the instance under test.
#[doc(hidden)]
pub type Editor<'a> = &'a dyn Fn(&superduper_dsp_sdk::gestures::Edits, &[atomic_float::AtomicF32]);

/// The timing is the real one, and every block brings the lane's old value again.
#[doc(hidden)]
pub fn hand_wins<Probe: clack_plugin::prelude::DefaultPluginFactory + 'static>(id: &'static std::ffi::CStr, param: usize, with: impl Fn(Editor)) {
    use clack_common::{events::Pckn, utils::{ClapId, Cookie}};
    use clack_host::events::event_types::ParamValueEvent;
    use clack_plugin::events::event_types::{ParamGestureBeginEvent, ParamGestureEndEvent};
    use std::{cell::Cell, sync::atomic::Ordering, time::{Duration, Instant}};
    const LANE: f32 = 1.;
    const HAND: f32 = 2.;
    let entry = PluginEntry::load_from_clack::<SinglePluginEntry<Probe>>(c"/in/process/hand-wins").unwrap();
    let info = HostInfo::new("t", "t", "t", "0").unwrap();
    let mut plugin = PluginInstance::<KitHost>::new(|_| KitHostShared, |_| (), &entry, id, &info).unwrap();
    let stopped = plugin.activate(|_, _| (), PluginAudioConfiguration {
        sample_rate: 48000., min_frames_count: 64, max_frames_count: 64,
    }).unwrap();
    let mut proc = stopped.start_processing().unwrap();
    let (mut ins, mut outs) = (AudioPorts::with_capacity(2, 1), AudioPorts::with_capacity(2, 1));
    // What the host hears in one block of 64 frames, and what the control stands at after it.
    let mut block = |proc: &mut StartedPluginAudioProcessor<KitHost>| {
        let mut ev = EventBuffer::new();
        ev.push(&ParamValueEvent::new(0, ClapId::new(param as u32), Pckn::match_all(), LANE as f64, Cookie::empty()));
        let (mut samples, mut chans) = ([[0f32; 64]; 2], [[0f32; 64]; 2]);
        let input = ins.with_input_buffers([AudioPortBuffer {
            latency: 0, channels: AudioPortBufferType::f32_input_only(samples.iter_mut().map(|x| InputChannel::variable(&mut x[..]))),
        }]);
        let mut output = outs.with_output_buffers([AudioPortBuffer {
            latency: 0, channels: AudioPortBufferType::f32_output_only(chans.iter_mut().map(|x| &mut x[..])),
        }]);
        let mut out = EventBuffer::new();
        proc.process(&input, &mut output, &ev.as_input(), &mut out.as_output(), None, None).unwrap();
        let heard: Vec<_> = out.iter().filter_map(|e| {
            if e.as_event::<ParamGestureBeginEvent>().is_some() { return Some("begin".to_string()); }
            if e.as_event::<ParamGestureEndEvent>().is_some() { return Some("end".to_string()); }
            e.as_event::<ParamValueEvent>().map(|v| v.value().to_string())
        }).collect();
        let at = Cell::new(0.);
        with(&|_, params| at.set(params[param].load(Ordering::Relaxed)));
        (heard, at.get())
    };
    assert_eq!(block(&mut proc), (vec![], LANE), "without an edit the host is heard");
    let pressed = Instant::now();
    with(&|edits, params| edits.set(params, param, HAND));
    assert_eq!(block(&mut proc), (vec!["begin".to_string()], HAND), "the hand first");
    let mut calls = 0;
    loop {
        // An agent or a wheel goes on: the same gesture, and nothing piles up behind it.
        with(&|edits, params| edits.set(params, param, HAND));
        let (heard, at) = block(&mut proc);
        assert_eq!(at, HAND, "call {calls} played the lane's old value");
        calls += 1;
        if !heard.is_empty() { assert_eq!(heard, [HAND.to_string()]); break; }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(calls >= 2 && pressed.elapsed() >= Duration::from_millis(50), "the value left after {calls} calls");
    assert_eq!(block(&mut proc), (vec![], LANE), "the host has our value: its word counts again");
    let moved = Instant::now();
    while block(&mut proc).0.is_empty() { std::thread::sleep(Duration::from_millis(5)); }
    assert!(moved.elapsed() >= Duration::from_millis(150), "the hand left at once");
    assert!(block(&mut proc).0.is_empty());
    // A renderer recalls a preset between two passes and sends its own settings with the first block.
    let stopped = proc.stop_processing();
    with(&|edits, params| edits.set(params, param, HAND));
    let mut proc = stopped.start_processing().unwrap();
    assert_eq!(block(&mut proc), (vec![], LANE), "the first block after a start is newer than the edit");
    plugin.deactivate(proc.stop_processing());
}

#[doc(hidden)]
pub fn four_slots<Probe: clack_plugin::prelude::DefaultPluginFactory + 'static>(id: &'static std::ffi::CStr, param: usize, with: impl Fn(Editor)) {
    use clack_common::events::Pckn;
    use clack_host::events::event_types::{NoteOnEvent, NoteOffEvent, ParamValueEvent};
    use clack_host::events::io::{OutputEventBuffer, TryPushError};
    struct Four(EventBuffer);
    impl OutputEventBuffer for Four {
        fn try_push(&mut self, e: &clack_common::events::UnknownEvent) -> Result<(), TryPushError> {
            if self.0.iter().count() == 4 { return Err(TryPushError::new()); }
            OutputEventBuffer::try_push(&mut self.0, e)
        }
    }

    let entry = PluginEntry::load_from_clack::<SinglePluginEntry<Probe>>(c"/in/process/note-priority").unwrap();
    let info = HostInfo::new("t", "t", "t", "0").unwrap();
    let mut plugin = PluginInstance::<KitHost>::new(|_| KitHostShared, |_| (), &entry, id, &info).unwrap();
    let stopped = plugin.activate(|_, _| (), PluginAudioConfiguration {
        sample_rate: 48000., min_frames_count: 64, max_frames_count: 64,
    }).unwrap();
    let mut proc = stopped.start_processing().unwrap();
    let mut ins = AudioPorts::with_capacity(2, 1);
    let mut outs = AudioPorts::with_capacity(2, 1);
    let key = Pckn::new(0u16, 0u16, 60u16, 0u32);
    for block in 0..3 {
        let mut ev = EventBuffer::new();
        if block == 0 { ev.push(&NoteOnEvent::new(0, key, 1.)); }
        if block == 1 {
            with(&|edits, params| {
                edits.send_at_once();
                edits.begin(param);
                edits.drag_to(params, param, 0.5);
                edits.drag_to(params, param, 0.25);
                edits.end(param);
            });
            ev.push(&NoteOffEvent::new(17, key, 0.));
        }
        let mut samples = [[0f32; 64]; 2];
        let input = ins.with_input_buffers([AudioPortBuffer {
            latency: 0, channels: AudioPortBufferType::f32_input_only(samples.iter_mut().map(|x| InputChannel::variable(&mut x[..]))),
        }]);
        let tr = transport_event(&TransportSpec { playing: true, pos_seconds: (block * 64) as f64 / 48000., tempo: 120. });
        let mut chans = [[0f32; 64]; 2];
        let mut output = outs.with_output_buffers([AudioPortBuffer {
            latency: 0, channels: AudioPortBufferType::f32_output_only(chans.iter_mut().map(|x| &mut x[..])),
        }]);
        let mut buf = Four(EventBuffer::new());
        proc.process(&input, &mut output, &ev.as_input(), &mut OutputEvents::from_buffer(&mut buf), None, Some(&tr)).unwrap();
        let events: Vec<_> = buf.0.iter().collect();
        if block == 0 { assert!(events[0].as_event::<NoteOnEvent>().is_some()); continue; }
        if block == 1 {
            assert_eq!(events.len(), 4);
            assert_eq!(events[0].as_event::<NoteOffEvent>().expect("note-off first").header().time(), 17);
        }
        let values: Vec<_> = events.iter().filter_map(|e| e.as_event::<ParamValueEvent>()).map(|v| (v.header().time(), v.value())).collect();
        let (left, last): (&[_], _) = if block == 1 { (&[(63, 0.5), (63, 0.25)], 4) } else { (&[], 1) };
        assert_eq!((&values[..], events.len()), (left, last), "block {block}");
    }
    plugin.deactivate(proc.stop_processing());
}
