//! Regression tests for the 2026-12-02 review findings, through the real
//! CLAP plugin: the de-ess cut follows Ess Freq while clamped, the hum bank
//! keeps its state across knob moves, and a NaN input does not kill the plugin.

use clack_common::events::{event_types::ParamValueEvent, Pckn};
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::host::render_with;
use sdsp_test_kit::PluginUnderTest;
use superduper_vocal as voc;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = voc::SuperDuperVocal;
    const ID: &'static std::ffi::CStr = c"co.superduperai.vocal";
}

const SR: f64 = 48_000.0;
const BLOCK: usize = 512;

fn sine(hz: f32, amp: f32, n: usize) -> Vec<f32> {
    (0..n).map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / SR as f32).sin()).collect()
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-12).log10()
}

fn set(buf: &mut clack_host::events::io::EventBuffer, i: usize, v: f64) {
    buf.push(&ParamValueEvent::new(0, ClapId::new(i as u32), Pckn::match_all(), v, Cookie::empty()));
}

/// A loud sustained 7 kHz "s" holds the de-esser in its clamp (constant
/// −Ess Amt). Moving Ess Freq from 3 kHz to 7 kHz must move the cut there;
/// the dead frequency condition left it at 3 kHz, cutting nothing at 7 kHz.
#[test]
fn ess_cut_follows_frequency_while_clamped() {
    let n = (SR * 1.5) as usize;
    let x = sine(7000.0, 0.5, n);
    let half = n / 2;
    let (out, _) = render_with::<Target>(SR, BLOCK, &x, &x, move |pos, buf| {
        if pos == 0 {
            set(buf, voc::P_ESS_THR, -60.0);
            set(buf, voc::P_ESS_AMT, 9.0);
            set(buf, voc::P_ESS_FREQ, 3000.0);
            set(buf, voc::P_CLK_AMT, 0.0);
        }
        if pos == half / BLOCK * BLOCK {
            set(buf, voc::P_ESS_FREQ, 7000.0);
        }
    });
    let tail = &out[n - n / 6..];
    let cut = db(rms(tail)) - db(rms(&x[n - n / 6..]));
    println!("7 kHz after Ess Freq → 7 kHz: {cut:.2} dB");
    assert!(cut < -4.0, "the cut must follow Ess Freq to 7 kHz while clamped ({cut:.2} dB)");
}

/// Dragging Hum Str on a hum-only input must not let the hum back in. The
/// bank used to be rebuilt from zeroed filters on every step.
#[test]
fn hum_drag_keeps_the_notch() {
    let n = (SR * 1.5) as usize;
    let x = sine(50.0, 0.5, n);
    let render = |drag: bool| {
        render_with::<Target>(SR, BLOCK, &x, &x, move |pos, buf| {
            if pos == 0 {
                set(buf, voc::P_HUM_ON, 1.0);
                set(buf, voc::P_HUM_FREQ, 50.0);
                set(buf, voc::P_HUM_STR, 0.5);
            }
            if drag && pos > 0 {
                let k = pos / BLOCK;
                set(buf, voc::P_HUM_STR, if k % 2 == 0 { 0.5 } else { 0.55 });
            }
        })
        .0
    };
    let (still, dragged) = (render(false), render(true));
    let from = n / 2;
    let (a, b) = (db(rms(&still[from..])), db(rms(&dragged[from..])));
    println!("hum residual: still {a:.1} dBFS, dragging Hum Str {b:.1} dBFS");
    assert!(b < a + 6.0, "dragging Hum Str lets the hum back in ({b:.1} vs {a:.1} dBFS)");
}

/// One NaN and one Inf sample: the output stays finite and the plugin still
/// passes audio afterwards (it used to output NaN until reactivated).
#[test]
fn nan_input_recovers() {
    let n = (SR * 1.0) as usize;
    let mut x = sine(440.0, 0.3, n);
    x[1000] = f32::NAN;
    x[1001] = f32::INFINITY;
    let (l, r) = render_with::<Target>(SR, BLOCK, &x, &x, |pos, buf| {
        if pos == 0 {
            set(buf, voc::P_HUM_ON, 1.0);
            set(buf, voc::P_PLOS_ON, 1.0);
            set(buf, voc::P_LO_AMT, 6.0);
            set(buf, voc::P_RIDER, 1.0);
        }
    });
    assert!(l.iter().chain(&r).all(|v| v.is_finite()), "NaN reached the output");
    let level = db(rms(&l[n / 2..]));
    println!("after NaN: {level:.1} dBFS");
    assert!(level > -30.0, "plugin went silent after a NaN ({level:.1} dBFS)");
}
