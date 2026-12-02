//! Notes must sound at their own sample offset, not at block start.

use clack_common::events::event_types::NoteOnEvent;
use clack_common::events::Pckn;
use sdsp_test_kit::PluginUnderTest;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = superduper_wind::SuperDuperWind;
    const ID: &'static std::ffi::CStr = c"co.superduperai.wind";
}

#[test]
fn note_on_lands_at_its_sample_offset() {
    let sr = 48_000.0;
    let block = 1024;
    let at = 3 * block + 700; // mid-block
    let silence = vec![0.0_f32; (sr * 0.5) as usize];
    let (l, r) = sdsp_test_kit::host::render_with::<Target>(sr, block, &silence, &silence, move |pos, buf| {
        if pos <= at && at < pos + block {
            buf.push(&NoteOnEvent::new((at - pos) as u32, Pckn::new(0u16, 0u16, 60u16, 0u32), 0.9));
        }
    });
    let early = l[..at].iter().chain(&r[..at]).fold(0.0f32, |m, v| m.max(v.abs()));
    assert_eq!(early, 0.0, "sound before the note's sample offset (peak {early})");
    let after = l[at..at + 4800].iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert!(after > 1e-4, "note never sounded (peak {after})");
}
