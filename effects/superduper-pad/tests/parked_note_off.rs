//! All 8 voices busy, a 9th note steals one and is parked behind a 4 ms fade.
//! Its NoteOff arrives inside the fade. Before the fix the NoteOff matched
//! nothing and the parked note started afterwards and never stopped.

use clack_host::events::event_types::{NoteOffEvent, NoteOnEvent, ParamValueEvent};
use clack_host::events::Pckn;
use clack_host::utils::{ClapId, Cookie};
use sdsp_test_kit::host::render_with;
use sdsp_test_kit::PluginUnderTest;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = superduper_pad::SuperDuperPad;
    const ID: &'static std::ffi::CStr = c"co.superduperai.pad";
}

fn on(t: u32, k: u16) -> NoteOnEvent { NoteOnEvent::new(t, Pckn::new(0u16, 0u16, k, 0u32), 0.9) }
fn off(t: u32, k: u16) -> NoteOffEvent { NoteOffEvent::new(t, Pckn::new(0u16, 0u16, k, 0u32), 0.0) }

#[test]
fn noteoff_during_steal_fade_does_not_hang_the_parked_note() {
    let sr = 48_000.0;
    let block = 512;
    let frames = (sr as usize) * 3;
    let silence = vec![0.0_f32; frames];
    let (l, _) = render_with::<Target>(sr, block, &silence, &silence, |pos, buf| {
        if pos == 0 {
            // Short attack + release so the tail is gone well inside the render.
            buf.push(&ParamValueEvent::new(0, ClapId::new(5), Pckn::match_all(), 0.005, Cookie::empty()));
            buf.push(&ParamValueEvent::new(0, ClapId::new(8), Pckn::match_all(), 0.05, Cookie::empty()));
            for k in 0..8 { buf.push(&on(0, 48 + k)); }
        }
        if pos == block * 20 {
            buf.push(&on(0, 70));   // steals a voice, parked
            buf.push(&off(10, 70)); // released inside the 4 ms fade
        }
        if pos == block * 40 {
            for k in 0..8 { buf.push(&off(0, 48 + k)); }
        }
    });
    let tail = &l[frames - block * 4..];
    let peak = tail.iter().fold(0.0_f32, |m, x| m.max(x.abs()));
    assert!(peak < 1e-4, "a note is still sounding at the end: peak {peak}");
}
