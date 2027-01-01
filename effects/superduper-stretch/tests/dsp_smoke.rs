//! DSP tests for SuperDuper Stretch.
//!
//! The claims worth proving: the read head really crawls at 1/Stretch, the
//! magnitude spectrum survives phase randomisation (a 440 Hz tone stays a 440 Hz
//! tone), the incoherent-OLA make-up keeps the level sane, Freeze sustains with
//! no input, and Pitch transposes.
//!
//! Run: `cargo test --release -p superduper-stretch --test dsp_smoke -- --nocapture`

use superduper_synth_core::analysis::spectrum_with_freq;
use superduper_synth_core::paulstretch::{PaulStretch, StretchParams, BUFFER_SECONDS};

const SR: f32 = 48_000.0;

fn sine(hz: f32, n: usize, amp: f32) -> Vec<f32> {
    (0..n)
        .map(|i| (std::f32::consts::TAU * hz * i as f32 / SR).sin() * amp)
        .collect()
}

fn run(fx: &mut PaulStretch, input: &[f32], p: &StretchParams) -> (Vec<f32>, Vec<f32>) {
    let mut l = vec![0.0f32; input.len()];
    let mut r = vec![0.0f32; input.len()];
    const BLOCK: usize = 512;
    let mut pos = 0;
    while pos < input.len() {
        let end = (pos + BLOCK).min(input.len());
        fx.process(
            &input[pos..end],
            &input[pos..end],
            &mut l[pos..end],
            &mut r[pos..end],
            p,
        );
        pos = end;
    }
    (l, r)
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|v| v * v).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

/// Frequency of the loudest spectral peak above 40 Hz.
fn peak_hz(x: &[f32]) -> f32 {
    let tail = &x[x.len().saturating_sub(16384)..];
    let spec = spectrum_with_freq(tail, SR);
    spec.iter()
        .filter(|(f, _)| *f > 40.0 && *f < 16_000.0)
        .fold((0.0f32, f32::NEG_INFINITY), |acc, &(f, db)| {
            if db > acc.1 {
                (f, db)
            } else {
                acc
            }
        })
        .0
}

#[test]
fn silence_stays_silent() {
    let mut fx = PaulStretch::new(SR);
    let p = StretchParams::default();
    let (l, _) = run(&mut fx, &vec![0.0; (SR * 2.0) as usize], &p);
    assert!(l.iter().all(|v| v.is_finite()), "NaN/Inf on silence");
    assert!(rms(&l) < 1e-6, "stretching silence produced sound");
}

#[test]
fn bypass_and_mix_zero_pass_dry() {
    let src = sine(220.0, 24_000, 0.4);
    for (label, p) in [
        ("bypass", StretchParams { bypassed: true, ..StretchParams::default() }),
        ("mix=0", StretchParams { mix: 0.0, ..StretchParams::default() }),
    ] {
        let mut fx = PaulStretch::new(SR);
        let (l, _) = run(&mut fx, &src, &p);
        let dev = src
            .iter()
            .zip(l.iter())
            .map(|(a, b)| (a - b).abs())
            .fold(0.0f32, f32::max);
        assert!(dev < 1e-6, "{label} must pass dry (dev {dev})");
    }
}

/// The core of the algorithm: the read head must advance at `1/Stretch` of real
/// time. Measured in Freeze so no catch-up jump can muddy the reading.
#[test]
fn read_head_crawls_at_one_over_stretch() {
    for stretch in [2.0f32, 10.0, 30.0] {
        let mut fx = PaulStretch::new(SR);
        let tone = sine(220.0, (SR * 1.5) as usize, 0.4);
        let live = StretchParams { stretch, window: 1, ..StretchParams::default() };
        let _ = run(&mut fx, &tone, &live);

        let frozen = StretchParams { freeze: true, length_s: 10.0, ..live };
        // One block to latch the freeze anchor, then measure over exactly 1 s.
        let _ = run(&mut fx, &vec![0.0; 512], &frozen);
        let before = fx.read_phase();
        let _ = run(&mut fx, &vec![0.0; SR as usize], &frozen);
        let after = fx.read_phase();

        let moved_frac = (after - before).rem_euclid(1.0);
        let moved_s = moved_frac * BUFFER_SECONDS;
        let want_s = 1.0 / stretch;
        eprintln!("stretch {stretch:>4.0}× → read head moved {moved_s:.4} s in 1 s (want {want_s:.4})");
        assert!(
            (moved_s - want_s).abs() < want_s * 0.25 + 0.01,
            "at {stretch}× the read head should advance ~{want_s:.3} s per second, moved {moved_s:.3}"
        );
    }
}

/// Randomising phase must not move energy in frequency: a 440 Hz tone stretched
/// 8× is still a 440 Hz tone (that's the whole reason the trick works).
#[test]
fn spectrum_survives_phase_randomisation() {
    let mut fx = PaulStretch::new(SR);
    let tone = sine(440.0, (SR * 3.0) as usize, 0.4);
    let p = StretchParams {
        stretch: 8.0,
        window: 2,
        tonal: 0.0,
        mix: 1.0,
        ..StretchParams::default()
    };
    let (l, _) = run(&mut fx, &tone, &p);
    let hz = peak_hz(&l);
    eprintln!("440 Hz stretched 8× → peak at {hz:.1} Hz, rms {:.4}", rms(&l[l.len() / 2..]));
    assert!(l.iter().all(|v| v.is_finite()), "NaN/Inf in output");
    assert!(
        (hz - 440.0).abs() < 25.0,
        "stretched tone should still peak at 440 Hz, got {hz:.1} Hz"
    );
}

/// Level sanity: the incoherent-OLA make-up should land the wet output within a
/// few dB of the input instead of √2 quiet (or loud).
#[test]
fn output_level_is_in_the_same_ballpark_as_input() {
    let tone = sine(220.0, (SR * 3.0) as usize, 0.4);
    let in_rms = rms(&tone);
    for tonal in [0.0f32, 1.0] {
        let mut fx = PaulStretch::new(SR);
        let p = StretchParams {
            stretch: 6.0,
            window: 2,
            tonal,
            mix: 1.0,
            ..StretchParams::default()
        };
        let (l, _) = run(&mut fx, &tone, &p);
        let out_rms = rms(&l[l.len() / 2..]);
        let db = 20.0 * (out_rms / in_rms.max(1e-9)).log10();
        eprintln!("tonal {tonal}: in {in_rms:.4} → out {out_rms:.4} ({db:+.1} dB)");
        assert!(
            db.abs() < 7.0,
            "tonal={tonal} output is {db:+.1} dB off the input — OLA normalisation is wrong"
        );
    }
}

/// Freeze must sustain with no input at all — the "sing one note, hold it
/// forever" behaviour, and it must stay tonal rather than decaying to noise.
#[test]
fn freeze_sustains_without_input() {
    let mut fx = PaulStretch::new(SR);
    let tone = sine(330.0, (SR * 2.0) as usize, 0.4);
    let live = StretchParams { stretch: 10.0, window: 2, ..StretchParams::default() };
    let _ = run(&mut fx, &tone, &live);

    let frozen = StretchParams { freeze: true, length_s: 1.5, ..live };
    let (l, _) = run(&mut fx, &vec![0.0; (SR * 4.0) as usize], &frozen);
    let tail = &l[l.len() / 2..];
    let level = rms(tail);
    let hz = peak_hz(tail);
    eprintln!("frozen 4 s with no input: rms {level:.4}, peak {hz:.1} Hz");
    assert!(level > 1e-3, "frozen output went silent (rms {level})");
    assert!(
        (hz - 330.0).abs() < 30.0,
        "frozen pad should still be the captured 330 Hz tone, got {hz:.1} Hz"
    );
}

#[test]
fn pitch_shifts_the_spectrum() {
    let tone = sine(220.0, (SR * 3.0) as usize, 0.4);
    let base = StretchParams {
        stretch: 8.0,
        window: 2,
        mix: 1.0,
        ..StretchParams::default()
    };
    let mut up = PaulStretch::new(SR);
    let (l_up, _) = run(&mut up, &tone, &StretchParams { pitch_semi: 12.0, ..base });
    let mut down = PaulStretch::new(SR);
    let (l_dn, _) = run(&mut down, &tone, &StretchParams { pitch_semi: -12.0, ..base });

    let (hz_up, hz_dn) = (peak_hz(&l_up), peak_hz(&l_dn));
    eprintln!("220 Hz: +12 st → {hz_up:.1} Hz, −12 st → {hz_dn:.1} Hz");
    assert!(
        (hz_up - 440.0).abs() < 40.0,
        "+12 st should land near 440 Hz, got {hz_up:.1}"
    );
    assert!(
        (hz_dn - 110.0).abs() < 25.0,
        "−12 st should land near 110 Hz, got {hz_dn:.1}"
    );
}

/// A window-size change mid-stream must not produce a discontinuity burst — the
/// accumulator is reset, so the worst case is a short gap, never a click.
#[test]
fn window_change_does_not_blow_up() {
    let mut fx = PaulStretch::new(SR);
    let tone = sine(220.0, (SR * 1.5) as usize, 0.4);
    let mut p = StretchParams { stretch: 6.0, window: 1, ..StretchParams::default() };
    let _ = run(&mut fx, &tone, &p);
    for w in [3usize, 0, 4, 2] {
        p.window = w;
        let (l, _) = run(&mut fx, &tone, &p);
        assert!(l.iter().all(|v| v.is_finite()), "NaN/Inf after window→{w}");
        let peak = l.iter().map(|v| v.abs()).fold(0.0f32, f32::max);
        assert!(peak < 4.0, "window→{w} produced a {peak:.1} peak — accumulator not reset");
    }
}

/// Regression: recalling "Freeze Pad" on a fresh instance used to output dry
/// forever — gating the capture also gated the priming counter, so the plugin
/// never had a window to stretch and Freeze locked it onto an empty ring.
#[test]
fn freeze_from_the_first_sample_still_produces_audio() {
    let mut fx = PaulStretch::new(SR);
    let p = StretchParams {
        freeze: true,
        stretch: 8.0,
        window: 1,
        mix: 1.0,
        ..StretchParams::default()
    };
    let tone = sine(330.0, (SR * 3.0) as usize, 0.4);
    let (l, _) = run(&mut fx, &tone, &p);
    let level = rms(&l[l.len() / 2..]);
    let hz = peak_hz(&l);
    eprintln!("freeze-from-boot: rms {level:.4}, peak {hz:.1} Hz");
    assert!(
        level > 1e-3,
        "Freeze on a fresh instance must fall back to capturing, not loop silence (rms {level})"
    );
    assert!((hz - 330.0).abs() < 30.0, "should be stretching the captured tone, got {hz:.1} Hz");
}

/// Regression: leaving Freeze re-seated the read head half a ring (6 s) back,
/// which on a 2-second-old instance is pure silence — and at 8x stretch it takes
/// ~30 s of playback to crawl out of it.
#[test]
fn unfreezing_stays_inside_what_was_captured() {
    let mut fx = PaulStretch::new(SR);
    let live = StretchParams { stretch: 8.0, window: 1, mix: 1.0, ..StretchParams::default() };
    let tone = sine(220.0, (SR * 2.0) as usize, 0.4);
    let _ = run(&mut fx, &tone, &live);
    // Freeze briefly...
    let _ = run(&mut fx, &vec![0.0; 4096], &StretchParams { freeze: true, ..live });
    // ...then back to live with real input again.
    let (l, _) = run(&mut fx, &tone, &live);
    let level = rms(&l[l.len() / 2..]);
    eprintln!("after un-freeze: rms {level:.4}");
    assert!(
        level > 1e-3,
        "un-freezing must not seat the read head in the never-written part of the ring (rms {level})"
    );
}

/// Regression: the GUI used to call `presets::apply`, which writes the preset's
/// own `Preset` slot (table default = 0) and left recall detection thinking the
/// host wanted preset 0 — so every GUI pick instantly reverted to Default.
#[test]
fn preset_recall_names_the_preset_and_the_mailbox_door_recalls_it() {
    use superduper_stretch::{apply_preset_idx, mail, PluginShared, P_PRESET};
    use std::sync::atomic::Ordering;

    let shared = PluginShared::new();
    apply_preset_idx(&shared.inner, 2);
    let stored = shared.params[P_PRESET].load(Ordering::Relaxed);
    assert_eq!(stored.round() as usize, 2, "P_PRESET must name the recalled preset");
    assert_eq!(shared.active_preset.load(Ordering::Relaxed), 2);

    // The Preset param is a label: moving it recalls nothing.
    shared.params[P_PRESET].store(0.0, Ordering::Relaxed);
    assert_eq!(shared.active_preset.load(Ordering::Relaxed), 2, "a param move must not recall");

    // The `preset` document is the agent's door; it names and recalls.
    let got = mail::handle(&shared.inner, "preset", "set", serde_json::json!({"index": 0})).expect("set");
    assert_eq!(got["index"], 0);
    assert_eq!(shared.active_preset.load(Ordering::Relaxed), 0);
    let name = superduper_stretch::presets::PRESETS[2].name;
    let got = mail::handle(&shared.inner, "preset", "set", serde_json::json!({"name": name})).expect("set by name");
    assert_eq!(got["index"], 2);
    assert_eq!(shared.params[P_PRESET].load(Ordering::Relaxed).round() as usize, 2);
    let g = mail::handle(&shared.inner, "preset", "get", serde_json::json!({})).expect("get");
    assert_eq!(g["name"], name);
}

#[test]
fn startup_obeys_mix_and_never_returns_to_an_empty_ring() {
    for (window, stretch) in [(2, 8.0), (3, 20.0)] {
        let n = superduper_synth_core::paulstretch::WINDOW_SIZES[window];
        let input = sine(330.0, 6 * n, 0.25);
        let mut fx = PaulStretch::new(SR);
        for mix in [1.0, 0.25] {
            fx.reset();
            let p = StretchParams { window, stretch, mix, ..StretchParams::default() };
            let (l, r) = run(&mut fx, &input, &p);
            for out in [&l, &r] {
                for (&y, &x) in out[..n / 2 - 1].iter().zip(&input) {
                    assert!((y - x * (1.0 - mix)).abs() < 1e-6);
                }
                if mix == 1.0 {
                    for hop in out[n / 2..].chunks_exact(n / 2) {
                        assert!(rms(hop) > 1e-3, "empty hop at window {window}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_first_sample_hit_survives_and_reset_empties_the_tail() {
    struct Target;
    impl sdsp_test_kit::PluginUnderTest for Target {
        type Plugin = superduper_stretch::SuperDuperStretch;
        const ID: &'static std::ffi::CStr = c"co.superduperai.stretch";
    }
    let mut x = vec![0.; 65536];
    x[0] = 1.;
    let (hit, _) = sdsp_test_kit::render_effect::<Target>(48000., &x, &x);
    assert!(rms(&hit[8192..16384]) > 1e-5, "lost first hit");
}

#[test]
fn reset_discards_stretch_history() {
    struct Target;
    impl sdsp_test_kit::PluginUnderTest for Target {
        type Plugin = superduper_stretch::SuperDuperStretch;
        const ID: &'static std::ffi::CStr = c"co.superduperai.stretch";
    }
    let mut x = sine(330., 32768, 0.25);
    x.resize(65536, 0.);
    let (y, _) = sdsp_test_kit::host::render_layout::<Target>(48000., 512, &x, Some(&x), Some(32768), |_, _| {});
    assert!(rms(&y[..32768]) > 0.001 && rms(&y[32768..]) == 0.);
}


#[test]
fn frozen_pad_survives_host_reset() {
    use clack_common::events::{event_types::ParamValueEvent, Pckn};
    use clack_common::utils::{ClapId, Cookie};
    struct Target;
    impl sdsp_test_kit::PluginUnderTest for Target {
        type Plugin = superduper_stretch::SuperDuperStretch;
        const ID: &'static std::ffi::CStr = c"co.superduperai.stretch";
    }
    let mut x = sine(330., 65536, 0.25);
    x.resize(131072,0.);
    let (l,_) = sdsp_test_kit::host::render_layout::<Target>(
        48000.,512,&x,None,Some(65536),|pos,buf| {
            if pos == 49152 {
                for (id,v) in [(5,1.),(6,1.)] {
                    buf.push(&ParamValueEvent::new(0,ClapId::new(id),Pckn::match_all(),v,Cookie::empty()));
                }
            }
        });
    assert!(rms(&l[98304..])>0.01, "lost pad after seek");
}

#[test]
fn bypass_captures_the_new_take() {
    let mut fx = PaulStretch::new(SR);
    let p = StretchParams { window: 0, mix: 1., ..Default::default() };
    let a = sine(330., 32768, 0.25);
    run(&mut fx,&a,&p);
    let z = vec![0.;32768];
    let dry = StretchParams { bypassed: true, ..p };
    run(&mut fx,&z,&dry);
    let (gone,_) = run(&mut fx,&z,&p);
    assert_eq!(rms(&gone),0., "stale sound on return");
    run(&mut fx,&a,&dry);
    let (back,_) = run(&mut fx,&z,&p);
    assert!(rms(&back[..4096])>0.001);
}

/// Freeze asked for more than was recorded is still a live take, so bypass drops it.
/// A take that covers `Length` is a loop, and bypass keeps it.
#[test]
fn bypass_drops_an_unfinished_freeze_and_keeps_a_finished_one() {
    for (length_s, finished) in [(6., false), (0.5, true)] {
        let mut fx = PaulStretch::new(SR);
        let on = StretchParams { window: 0, mix: 1., freeze: true, length_s, ..Default::default() };
        let live = StretchParams { freeze: false, ..on };
        let z = vec![0.; SR as usize * 7];
        run(&mut fx, &sine(330., SR as usize * 2, 0.25), &live);
        run(&mut fx, &z[..512], &on);
        assert_eq!(fx.holds_loop(&on), finished);
        run(&mut fx, &z, &StretchParams { bypassed: true, ..on });
        let (back, _) = run(&mut fx, &z[..SR as usize], &on);
        assert_eq!(rms(&back) > 0.001, finished, "Length {length_s}: {}", rms(&back));
    }
}

/// Only Freeze ends a loop: a Length or Window beyond the take goes on with what was
/// recorded, and nothing new is written over it, playing or bypassed.
#[test]
fn raising_length_or_window_keeps_the_frozen_take() {
    let on = StretchParams { window: 0, mix: 1., freeze: true, length_s: 0.5, ..Default::default() };
    let z = vec![0.; SR as usize * 7];
    for (name, more) in [
        ("Length", StretchParams { length_s: 6., ..on }),
        ("Window", StretchParams { window: 4, ..on }),
    ] {
        for bypassed in [false, true] {
            let mut fx = PaulStretch::new(SR);
            run(&mut fx, &sine(330., SR as usize * 2, 0.25), &StretchParams { freeze: false, ..on });
            run(&mut fx, &z[..512], &on);
            run(&mut fx, &z, &StretchParams { bypassed, ..more });
            assert!(fx.holds_loop(&more), "{name}, bypassed {bypassed}");
            let (y, _) = run(&mut fx, &z, &more);
            let tail = &y[SR as usize * 5..];
            assert!(rms(tail) > 0.01 && (peak_hz(tail) - 330.).abs() < 20., "{name}, bypassed {bypassed}: {}", rms(tail));
        }
    }
}

/// A take shorter than half the new window plays with the largest one that fits.
#[test]
fn a_short_frozen_take_still_sounds_with_the_largest_window() {
    let live = StretchParams { window: 0, mix: 1., length_s: 0.25, ..Default::default() };
    let on = StretchParams { freeze: true, ..live };
    let z = vec![0.; SR as usize * 4];
    for bypassed in [false, true] {
        let mut fx = PaulStretch::new(SR);
        run(&mut fx, &sine(330., 16384, 0.25), &StretchParams { bypassed, ..live });
        run(&mut fx, &z[..512], &StretchParams { bypassed, ..on });
        let (y, _) = run(&mut fx, &z, &StretchParams { window: 4, ..on });
        let tail = &y[SR as usize * 2..];
        assert!(rms(tail) > 0.01, "recorded bypassed {bypassed}: {}", rms(tail));
        // Released, it goes on live without a hole, though the large window still waits for input.
        let (y, _) = run(&mut fx, &sine(330., SR as usize * 4, 0.25), &StretchParams { window: 4, ..live });
        let quiet = y.chunks(1024).map(rms).fold(f32::MAX, f32::min);
        assert!(quiet > 0.01, "released, recorded bypassed {bypassed}: {quiet}");
    }
}

/// The old window hands over to the new one: the level neither drops out nor jumps.
#[test]
fn changing_window_leaves_no_gap() {
    for (from, to, tonal) in [(0, 4, 0.), (4, 0, 0.), (1, 3, 0.), (3, 2, 0.), (0, 4, 1.), (4, 0, 1.)] {
        let a = StretchParams { window: from, mix: 1., stretch: 2., tonal, ..Default::default() };
        let mut fx = PaulStretch::new(SR);
        let noise: Vec<f32> = {
            let mut s = 1u32;
            (0..SR as usize * 4).map(|_| { s = s.wrapping_mul(1664525).wrapping_add(1013904223); (s as i32 as f32) / (1u64 << 32) as f32 }).collect()
        };
        // Long after the start, while the ring is still shorter than the new window, and
        // during the first frame of the largest window.
        for lead in [noise.len(), 16384, 61440] {
            // The first window has to be sounding already: random phase fades in from half a
            // window, a Tonal frame is silent up to the first sample in its middle.
            if lead <= if tonal > 0. { 4096 } else { 2048 } << from { continue; }
            fx.reset();
            run(&mut fx, &noise[..lead], &a);
            let (after, _) = run(&mut fx, &noise, &StretchParams { window: to, ..a });
            let level = rms(&after[SR as usize * 2..]);
            let quiet = after.chunks(1024).map(rms).fold(f32::MAX, f32::min) / level;
            let loud = after.chunks(1024).map(rms).fold(0., f32::max) / level;
            println!("window {from} to {to}, tonal {tonal}, after {lead}: quietest {quiet:.2}, loudest {loud:.2}");
            // Tonal frames keep the shape of the analysis window: 0.48 between two equal ones.
            let floor = if tonal > 0. { 0.2 } else { 0.35 };
            assert!(quiet > floor && loud < 2.0, "window {from} to {to}, tonal {tonal}, after {lead}: quietest {quiet:.2}, loudest {loud:.2}");
        }
    }
}

/// A loop that Freeze ends while bypassed takes its recording with it.
#[test]
fn a_loop_that_ends_during_bypass_leaves_nothing_behind() {
    let on = StretchParams { window: 0, mix: 1., freeze: true, length_s: 0.5, ..Default::default() };
    let end = StretchParams { freeze: false, ..on };
    let z = vec![0.; SR as usize * 7];
    let mut fx = PaulStretch::new(SR);
    run(&mut fx, &sine(330., SR as usize * 2, 0.25), &end);
    run(&mut fx, &z[..512], &on);
    run(&mut fx, &z[..512], &StretchParams { bypassed: true, ..on });
    assert!(fx.holds_loop(&on) && !fx.holds_loop(&end));
    run(&mut fx, &z, &StretchParams { bypassed: true, ..end });
    let (back, _) = run(&mut fx, &z, &StretchParams { length_s: 9., ..on });
    assert_eq!(rms(&back), 0.);
}

/// The plugin's reset asks this with the current knobs, so Freeze switched on while
/// the host was stopped already protects the take.
#[test]
fn a_finished_take_counts_as_a_loop_before_the_next_block() {
    let mut fx = PaulStretch::new(SR);
    let live = StretchParams { window: 0, length_s: 1., ..Default::default() };
    run(&mut fx, &sine(330., SR as usize * 2, 0.25), &live);
    assert!(!fx.holds_loop(&live));
    assert!(fx.holds_loop(&StretchParams { freeze: true, ..live }));
}

#[test]
fn nonfinite_samples_are_silent_in_dry_and_capture() {
    for bypassed in [false,true] {
        let mut fx = PaulStretch::new(SR);
        let mut x = vec![0.; 16384];
        x[500] = f32::NAN;
        x[16000] = f32::INFINITY;
        let p = StretchParams { window: 0, mix: 0.5, bypassed, ..Default::default() };
        let (l,r) = run(&mut fx,&x,&p);
        assert!(l.iter().chain(&r).all(|v|*v==0.));
        let (y,_) = run(&mut fx,&vec![0.;32768],&StretchParams { bypassed: false, ..p });
        assert!(y.iter().all(|v|*v==0.));
    }
}

#[test]
fn incomplete_freeze_clears_on_seek() {
    use clack_common::events::{event_types::ParamValueEvent, Pckn};
    use clack_common::utils::{ClapId, Cookie};
    struct Target;
    impl sdsp_test_kit::PluginUnderTest for Target {
        type Plugin = superduper_stretch::SuperDuperStretch;
        const ID: &'static std::ffi::CStr = c"co.superduperai.stretch";
    }
    let mut x = sine(330., 96000, 0.25);
    x.resize(192000,0.);
    let (l,_) = sdsp_test_kit::host::render_layout::<Target>(
        48000.,128,&x,None,Some(96000),|pos,buf| {
            if pos == 0 {
                for (id,v) in [(5,1.),(6,6.)] {
                    buf.push(&ParamValueEvent::new(0,ClapId::new(id),Pckn::match_all(),v,Cookie::empty()));
                }
            }
        });
    assert!(rms(&l[..96000]) > 0.01);
    assert_eq!(rms(&l[96000..]), 0., "live audio survived seek");
}

#[test]
fn a_loop_ending_on_exit_from_bypass_starts_a_new_take() {
    let mut fx = PaulStretch::new(SR);
    let live = StretchParams { window: 0, mix: 1., length_s: 0.5, ..Default::default() };
    run(&mut fx, &sine(330., SR as usize * 2, 0.25), &live);
    let z = vec![0.; SR as usize * 3];
    run(&mut fx, &z[..512], &StretchParams { freeze: true, bypassed: true, ..live });
    let (back, _) = run(&mut fx, &z, &live);
    assert_eq!(rms(&back), 0., "the old loop played after bypass");
}

#[test]
fn freeze_after_last_block_survives_host_reset() {
    struct Target;
    impl sdsp_test_kit::PluginUnderTest for Target {
        type Plugin = superduper_stretch::SuperDuperStretch;
        const ID: &'static std::ffi::CStr = c"co.superduperai.stretch";
    }
    let mut x = sine(330., 65536, 0.25);
    x.resize(131072, 0.);
    let (l, _) = sdsp_test_kit::host::render_layout_with_flush::<Target>(
        48000., 512, &x, None, Some(65536), &[(5, 1.), (6, 1.)], |_, _| {}, false);
    assert!(rms(&l[98304..]) > 0.01, "lost the take frozen immediately before reset");
}
