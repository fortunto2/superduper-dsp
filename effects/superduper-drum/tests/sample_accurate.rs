//! A hit lands on its event's sample offset, not on frame 0 of the block.
//! Before the fix every NoteOn in a block fired at the block start.

use clack_host::events::event_types::NoteOnEvent;
use clack_host::events::Pckn;
use sdsp_test_kit::host::render_with;
use sdsp_test_kit::PluginUnderTest;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = superduper_drum::SuperDuperDrum;
    const ID: &'static std::ffi::CStr = c"co.superduperai.drum";
}

#[test]
fn kick_starts_at_its_event_offset() {
    let block = 1024;
    let at = 700usize;
    let silence = vec![0.0_f32; block * 4];
    let (l, r) = render_with::<Target>(48_000.0, block, &silence, &silence, move |pos, buf| {
        if pos == 0 {
            // Key 36 = kick in both the white-key and GM layouts.
            buf.push(&NoteOnEvent::new(at as u32, Pckn::new(0u16, 0u16, 36u16, 0u32), 1.0));
        }
    });
    let before = l[..at].iter().chain(&r[..at]).fold(0.0_f32, |m, x| m.max(x.abs()));
    let after = l[at..at + 512].iter().fold(0.0_f32, |m, x| m.max(x.abs()));
    assert!(before < 1e-6, "hit fired before its offset (peak {before} in frames 0..{at})");
    assert!(after > 0.01, "no hit after the offset (peak {after})");
}
