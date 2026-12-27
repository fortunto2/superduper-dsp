//! Mandatory transport checks on real CLAP instances, independent of snapshot updates.
use crate::{host::render_case, PluginUnderTest};
use clack_common::events::{event_types::NoteOnEvent, Pckn};
use std::cell::Cell;
use superduper_dsp_sdk::clap_helpers::ParamDef;

// Existing suites supply P at render time and PARAMS at record_table time.
// Bridge just those calls on this test thread. Store a function, never a
// plugin instance. The host guards process and the reset probe.
type Probe = fn(&str, &[ParamDef]);
thread_local! { static PROBE: Cell<Option<Probe>> = const { Cell::new(None) }; }

pub(crate) fn begin() {
    PROBE.set(None);
}
pub(crate) fn rendered<P: PluginUnderTest>() {
    PROBE.set(Some(check::<P>));
}
pub(crate) fn run(name: &str, params: &[ParamDef]) {
    PROBE
        .take()
        .expect("render through the kit before recording parameters")(name, params);
}

type Audio = (Vec<f32>, Vec<f32>);
fn db(v: f32) -> f32 {
    20. * v.max(1e-9).log10()
}
fn peak(a: &Audio, start: usize, end: usize) -> f32 {
    a.0[start..end]
        .iter()
        .chain(&a.1[start..end])
        .map(|v| v.abs())
        .fold(0., f32::max)
}

// Second differences straddling the switch, relative to uninterrupted controls.
fn corner(a: &Audio, t: usize) -> f32 {
    [&a.0, &a.1]
        .into_iter()
        .flat_map(|x| x[t - 2..t + 2].windows(3))
        .map(|w| (w[0] - 2. * w[1] + w[2]).abs())
        .fold(0., f32::max)
}

// Only intentional content survives. These checks start with no loop or hold.
fn check_reset(name: &str, tail: f32) {
    eprintln!("{name} reset peak {tail:.2} dBFS");
    let reason = match name {
        "ambient" => {
            // Autonomous soundscape. No input or note needed to start it.
            assert!(tail > -60., "ambient generator stopped on reset");
            return;
        }
        "looper" => "preserve recorded tracks, empty looper must be silent",
        "granular" | "stretch" => "preserve complete frozen captures, discard live input",
        "reverb" | "supermass" | "delay" => "tails decay during playback, clear on host reset",
        _ => "silence after reset",
    };
    assert!(tail <= -60., "{name}: reset {tail:.2} dBFS, {reason}");
}

/// Called automatically by quality snapshots. Also available to a plugin
/// without a snapshot (Space). Frame positions are aligned to host blocks.
pub fn check<P: PluginUnderTest>(name: &str, params: &[ParamDef]) {
    assert_eq!(P::ID.to_str().unwrap().rsplit('.').next(), Some(name));
    const B: usize = 48;
    // Avoid a drum retrigger at either seam. Pitch in Track mode exercises
    // the wet path. Rotate the tone so its delayed path is away from zero.
    let alternate = matches!(name, "drum" | "pitch");
    let t = if alternate { 99 * 256 } else { 96 * 256 };
    let back = 2 * t + B;
    let key = if name == "drum" { 36u16 } else { 60 };
    let p = [
        "Output",
        "Input",
        "Makeup",
        "Master",
        "Drive",
        "Mix",
        "Smoothing",
        "Capo",
    ]
    .iter()
    .find_map(|k| params.iter().find(|p| p.name == k.as_bytes()))
    .expect("choose a driven control for this plugin");
    let raised = (p.default + if p.max <= 1. { 0.35 } else { 9. }).min(p.max);
    let mut edits = vec![(p.id as usize, raised)];
    if name == "pitch" {
        edits.push((4, 1.));
    }
    if name == "audio2midi" { edits.push((6, 0.25)); }
    let render = |reset: bool, changes: &[(usize, bool)], shift: usize| {
        // A live grain at the default position can start after half a second.
        let at = if name == "granular" { 2 * t } else { t };
        let n = if reset { at + 4 * t } else { 3 * t };
        let input: Vec<_> = (0..n)
            .map(|i| {
                if reset && i >= at {
                    return 0.;
                }
                let phase = (i + shift + if alternate { 41 } else { 0 }) % 256;
                let a = std::f32::consts::TAU * phase as f32 / 256.;
                (if reset { 0.71 } else if name == "nam" { 0.06 } else { 0.23 }) * (a.cos() + 0.19 * (a * 3.).cos())
            })
            .collect();
        let mut settings = edits.clone();
        if !reset && name == "stretch" { settings.extend([(1, 0.), (5, 1.), (6, 0.25)]); }
        if reset {
            match name {
                "eq" => settings.extend([(2, 200.), (3, 15.), (4, 6.)]),
                "vocal" => settings.extend([(17, 1.), (18, 60.), (19, 1.)]),
                "midside" => settings.push((5, 200.)),
                _ => (),
            }
        }
        let right: Vec<_> = input.iter().map(|x| if name == "midside" { -0.4 * x } else { *x }).collect();
        let (output, latency) = render_case::<P>(
            48000.,
            B,
            &input,
            Some(&right),
            reset.then_some(at),
            &[],
            |i, events| {
                if i == 0 || (name == "drum" && i % 6144 == 0 && (!reset || i < at)) {
                    events.push(&NoteOnEvent::new(0, Pckn::new(0u16, 0u16, key, 0u32), 0.92));
                }
            },
            false,
            &settings,
            changes, B,
        );
        assert!(
            output.0.iter().chain(&output.1).all(|v| v.is_finite()),
            "{name}: non-finite"
        );
        let synth = matches!(name, "ambient" | "drum" | "kubyz" | "pad" | "piano" | "sampler" | "wave" | "wind");
        if !reset && changes.len() == 1 && changes[0].1 && !synth {
            delayed::<P>(name, &settings, latency);
        }
        if reset {
            assert!(peak(&output, 0, at) > 0.001, "{name}: silent reset fixture");
            check_reset(name, db(peak(&output, at, n)));
        }
        output
    };
    let wet = render(false, &[(0, false)], 0);
    let dry = render(false, &[(0, true)], 0);
    let switched = render(false, &[(0, false), (t, true), (back, false)], 0);
    // A sleeping DSP advanced exactly 48 frames before it paused. The
    // gap is an integral number of input periods. Compare at the same
    // DSP time, including modulation phase. Reverb restarts its tank.
    let fresh = matches!(name, "reverb" | "midside").then(|| render(false, &[(0, false)], back));
    let (reference, start) = match name {
        "ambient" | "chorus" | "delay" | "filter" | "formant" | "granular" | "harmonic"
        | "multiband" | "nam" | "soothe" | "stretch" | "supermass" | "vocal"
        | "eq" | "looper" => (&wet, t + B),
        "reverb" | "midside" => (fresh.as_ref().unwrap(), 0),
        _ => (&wet, back),
    };
    shape(name, &switched, t, &wet, t, &dry, true);
    shape(name, &switched, back, reference, start, &dry, false);
    let steady = db(peak(&wet, t / 2, 3 * t).max(peak(&dry, t / 2, 3 * t)));
    assert!(peak(&wet, 0, 3 * t) > 0.001, "{name}: silent wet fixture");
    // Native gain smoothers get 100 ms (200 for Morph). All others
    // must null from the end of the first 48 frames.
    let settle = match name {
        "double" | "limiter" | "pad" | "vocoder" => 4800,
        "morph" => 9600,
        _ => B,
    };
    let len = 3*t-back-settle;
    let difference = |x: &Audio, a: usize, y: &Audio, b: usize, n: usize| {
        [&x.0, &x.1].into_iter().zip([&y.0, &y.1])
            .flat_map(|(l, r)| l[a..a+n].iter().zip(&r[b..b+n]))
            .map(|(x, y)| (x - y).abs()).fold(0., f32::max)
    };
    let off = db(difference(&dry, t+settle, &switched, t+settle, back-t-settle));
    let on = db(difference(reference, start+settle, &switched, back+settle, len));
    let contrast = db(difference(&wet, back+settle, &dry, back+settle, len));
    eprintln!("{name} settle {settle} dry {off:.2} wet {on:.2} contrast {contrast:.2}");
    // Spectrum passes the input unchanged in both states.
    assert!(name == "spectrum" || contrast > -50., "{name}: bypass indistinguishable");
    assert!(off <= -80. && on <= -80., "{name}: dry error {off:.2}, return {on:.2} dBFS");
    for i in [t, back] {
        let excess = db(peak(&switched, i, i + 1024)) - steady;
        let edge = db(corner(&switched, i));
        let control = db(corner(&wet, i).max(corner(&dry, i)));
        eprintln!("{name} bypass {i} excess {excess:.2} dB, corner {edge:.2}, control {control:.2} dBFS");
        assert!(excess <= 1., "{name}: bypass +{excess:.2} dB at {i}");
        assert!(edge <= -30. || edge <= control + 12., "{name}: bypass corner {edge:.2} dBFS at {i}");
    }
    render(true, &[(0, false)], 0);
    if name == "eq" { flat_eq::<P>(); }
    edges::<P>(name, &edits);
}

// Exercise both actual host channels at arbitrary frames, including reversals.
fn flat_eq<P: PluginUnderTest>() {
    let mut seed = 0x1866u32;
    let mut random = || { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); seed };
    let mut changes = vec![(0, false)];
    let mut t = 0;
    for i in 0..20 {
        t += 1 + (random() >> 24) as usize;
        changes.push((t, i % 2 == 0));
    }
    for k in 0..3 {
        let x: Vec<f32> = (0..t+64).map(|i| match k {
            0 => 0.5 * (std::f32::consts::TAU * (i % 16) as f32 / 16.).sin(),
            1 => [0., 0.5, 0., -0.5][i % 4],
            _ => random() as i32 as f32 / 4294967296.,
        }).collect();
        let (l,r) = render_case::<P>(48000., 1, &x, Some(&x), None, &[], |_,_| {}, false, &[], &changes, 1).0;
        for ch in [l,r] {
            for (i,(a,b)) in ch.iter().zip(&x).enumerate() {
                assert_eq!(a.to_bits(), b.to_bits(), "flat EQ probe {k}, frame {i}");
            }
        }
    }
    eprintln!("flat EQ 3 x 20 switches bit-exact");
    for block in [1, 32, 256] {
        let x = vec![0.125; 512*block.min(4)];
        let a = block * 2;
        let render = |changes: &[(usize, bool)]| render_case::<P>(48000., block, &x, None, None,
            &[], |_,_| {}, false, &[(9, 9.)], changes, block).0.0;
        let wet = render(&[(0,false)]);
        let out = render(&[(0,false),(a,true),(a+block,false),(a+2*block,true)]);
        let mut w = 48i32;
        for (i,y) in out.iter().enumerate() {
            let dry = (a..a+block).contains(&i) || i >= a+2*block;
            w = (w + if dry { -1 } else { 1 }).clamp(0,48);
            let expected = x[i] + (wet[i]-x[i]) * (w as f32 / 48.);
            assert!((y-expected).abs() < 1e-6, "reversal, block {block}, frame {i}");
        }
        eprintln!("EQ reversal block {block} ok");
    }
}


// Check each sample against independent renders, in both directions.
fn shape(name: &str, switched: &Audio, at: usize, wet: &Audio, start: usize, dry: &Audio, off: bool) {
    let len = if matches!(name, "pad" | "limiter") { 240 } else { 48 };
    let mut error = 0f32;
    let mut distance = 0f32;
    let mut between = 0f32;
    for (out, active, input) in [(&switched.0, &wet.0, &dry.0), (&switched.1, &wet.1, &dry.1)] {
        for i in 0..len {
            let w = (i+1) as f32 / len as f32;
            let d = input[at+i];
            let delta = active[start+i] - d;
            between = between.max((out[at+i]-d).abs().min((out[at+i]-active[start+i]).abs()));
            let expected = d + (if off { 1.-w } else { w }) * delta;
            error = error.max((out[at+i]-expected).abs());
            distance = distance.max(delta.abs());
        }
    }
    eprintln!("{name} shape {off} error {error:.8} span {distance:.8}");
    // Native parameter smoothers change several controls together. There is
    // no linear target for them, but a splice only ever picks an endpoint.
    eprintln!("{name} interior {off} {between:.8}");
    if matches!(name, "double" | "morph" | "vocoder") {
        assert!(between > distance * 0.01, "{name}: hard switch at {at}");
    } else {
        assert!(error <= 1e-5, "{name}: ramp {error} at {at}");
    }
}

fn noise(n: usize) -> Vec<f32> {
    let mut seed = 5281u32;
    (0..n).map(|_| {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as i32 as f32 * 1.0e-10
    }).collect()
}

// Do not let a broken bypass certify itself. Avoid any periodic ambiguity.
fn delayed<P: PluginUnderTest>(name: &str, edits: &[(usize, f64)], latency: usize) {
    let mut x = noise(2 * (latency + 16384));
    let r = x.split_off(x.len()/2);
    let (a, _) = render_case::<P>(48000., 48, &x, Some(&r), None, &[], |_,_| {}, false, edits, &[(0,true)],48);
    for (src, out) in [(&x,a.0), (&r,a.1)] {
        let error = out.iter().enumerate().skip(9600 + latency)
            .map(|(i,y)| (y-src[i-latency]).abs()).fold(0f32,f32::max);
        eprintln!("{name} declared delay {latency} error {error:.8}");
        assert!(out.len() > 9600 + latency && error < 1e-4, "{name}: wrong dry delay {latency}, error {error}");
    }
}

fn edges<P: PluginUnderTest>(name: &str, edits: &[(usize, f64)]) {
    if name == "denoise" {
        let x = noise(8192);
        let render = |max| render_case::<P>(48000.,1024,&x,Some(&x),None,&[],|_,_| {},
            false,edits,&[(0,false),(3072,true),(6144,false)],max).0;
        assert_eq!(render(1024), render(16));
    }
    if matches!(name, "midside" | "reverb" | "stretch") {
        for b in [48,47] {
            let t = b * 512;
            let mut x = noise(t + 48);
            x.resize(t + 48 + 32768, 0.);
            let y: Vec<_> = x.iter().map(|a| -0.45 * a).collect();
            let mut p = edits.to_vec();
            if name == "midside" { p.push((5,200.)); }
            let (a,_) = render_case::<P>(48000., b, &x, Some(&y), None, &[], |_,_| {}, false,
                &p, &[(0,false),(t,true),(t+48,false)],b);
            let level = db(peak(&a,t+48,x.len()));
            eprintln!("{name} edge {b} {level:.2} dBFS");
            assert!(level <= -80., "{name}: stale return after {b} at {level:.2} dBFS");
        }
    }
    {
        let high = matches!(name, "double" | "vocoder");
        let x = noise(if high { 32768 } else { 8192 });
        let sr = if high { 192000. } else { 48000. };
        let (a,delay) = render_case::<P>(sr,16,&x,Some(&x),Some(2064),&[],|i,events| {
            if i == 2064 {
                let key = if name == "drum" { 36u16 } else { 60 };
                events.push(&NoteOnEvent::new(0,Pckn::new(0u16,0u16,key,0u32),0.92));
            }
        },false,edits,&[(0,false),(2048,true)],16);
        let error = if matches!(name, "wave" | "wind" | "sampler" | "piano" | "drum" | "kubyz" | "pad" | "ambient") {
            peak(&a,2064,x.len())
        } else if matches!(name, "morph" | "limiter" | "audio2midi") {
            return; // native smoothers
        } else {
            // Include the first real signal after a latency line restarts.
            let first = 2064 + delay;
            assert!(first + 48 <= x.len());
            [&a.0, &a.1].into_iter().flat_map(|ch| ch[first..first+48].iter().zip(&x[2064..]))
                .map(|(v,input)| (v-input).abs()).fold(0f32,f32::max)
        };
        eprintln!("{name} reset in ramp {error:.8}");
        assert!(error <= 1e-5, "{name}: unfinished ramp on reset {error}");
    }
}
