//! Same-key retrigger must restart the filter envelope, not only the amp one.
//! A repeated bass note landing while the previous one is still releasing used
//! to keep its filter closed: the pluck vanished on every repeat.

use clack_common::events::event_types::{NoteOffEvent, NoteOnEvent, ParamValueEvent};
use clack_common::events::Pckn;
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::probes;
use sdsp_test_kit::PluginUnderTest;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = superduper_wave::SuperDuperWave;
    const ID: &'static std::ffi::CStr = c"co.superduperai.wave";
}

const SR: f64 = 48_000.0;

/// Crude brightness: RMS of the first difference over RMS of the signal.
fn brightness(x: &[f32]) -> f32 {
    let d: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
    probes::rms(&d) / probes::rms(x).max(1e-12)
}

#[test]
fn repeated_note_reopens_filter() {
    std::env::set_var("SUPERDUPER_WAVE_FACTORY", "1");
    let total = (SR * 1.0) as usize;
    let silence = vec![0.0_f32; total];
    let key = 36u16;
    let on1 = 0usize;
    let off1 = (SR * 0.25) as usize;
    let on2 = (SR * 0.40) as usize; // amp release 2 s: voice still sounding
    let block = 256;
    let set = |buf: &mut clack_host::events::io::EventBuffer, id: u32, v: f64| {
        buf.push(&ParamValueEvent::new(0, ClapId::new(id), Pckn::match_all(), v, Cookie::empty()));
    };
    let (l, _) = sdsp_test_kit::host::render_with::<Target>(SR, block, &silence, &silence, move |pos, buf| {
        if pos == 0 {
            set(buf, 4, 120.0); // Cutoff low
            set(buf, 14, 1.0); // Noise: broadband, so the filter is audible
            set(buf, 5, 0.0); // Resonance
            set(buf, 11, 2.0); // Release long
            set(buf, 15, 6.0); // FEnv Amt +6 oct
            set(buf, 16, 0.001); // FEnv A
            set(buf, 17, 0.08); // FEnv D
            set(buf, 18, 0.0); // FEnv S
            set(buf, 19, 0.02); // FEnv R
        }
        for (at, on) in [(on1, true), (off1, false), (on2, true)] {
            if pos <= at && at < pos + block {
                let t = (at - pos) as u32;
                let p = Pckn::new(0u16, 0u16, key, 0u32);
                if on {
                    buf.push(&NoteOnEvent::new(t, p, 0.9));
                } else {
                    buf.push(&NoteOffEvent::new(t, p, 0.9));
                }
            }
        }
    });
    let win = (SR * 0.03) as usize;
    let first = brightness(&l[on1 + 64..on1 + 64 + win]);
    let second = brightness(&l[on2 + 64..on2 + 64 + win]);
    let closed = brightness(&l[on2 - win..on2]);
    eprintln!("brightness first {first:.4} second {second:.4} closed-before {closed:.4}");
    assert!(
        second > closed * 5.0,
        "repeat did not reopen the filter: first {first:.4}, second {second:.4}, before {closed:.4}"
    );
}
