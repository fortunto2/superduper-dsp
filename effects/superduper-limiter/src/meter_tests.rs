use super::*;
use clack_common::events::{event_types::ParamValueEvent, Pckn};
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::PluginUnderTest;

thread_local! {
    pub(super) static LAST: std::sync::Arc<std::sync::Mutex<Option<SharedParams>>> = Default::default();
}

struct Target;
impl PluginUnderTest for Target {
    type Plugin = SuperDuperLimiter;
    const ID: &'static std::ffi::CStr = c"co.superduperai.limiter";
}

fn render(x: &[f32], block: usize, mono: bool, reset: Option<usize>, drive: bool) -> (Vec<f32>, SharedParams) {
    let (l, _) = sdsp_test_kit::host::render_layout::<Target>(
        48000., block, x, (!mono).then_some(x), reset, |pos, buf| {
            if pos == 0 && drive {
                for (i, v) in [(0, 24.), (1, -6.), (2, 1.)] {
                    buf.push(&ParamValueEvent::new(0, ClapId::new(i), Pckn::match_all(), v, Cookie::empty()));
                }
            }
        });
    (l, LAST.with(|v| v.lock().unwrap().take().unwrap()))
}

fn driven(block: usize, quiet: usize) -> (f32, f32) {
    let mut x = sdsp_test_kit::probes::tone(48000., 1000., 2., 49152);
    x.resize(x.len() + quiet, 0.);
    let (y, s) = render(&x, block, false, None, true);
    let gain = sdsp_test_kit::probes::gain_db(&x[43008..49152], &y[43008..49152]);
    (gain as f32 - 24., s.gain_reduction_db.load(Ordering::Relaxed))
}

#[test]
fn reduction_beyond_bar_range() {
    let (gain, meter) = driven(512, 0);
    let display = gr_readout(meter);
    assert!(gain < -25. && (gain - display).abs() < 1., "audio {gain}, display {display}");
}

#[test]
fn meter_decay_follows_elapsed_time() {
    // First frame of a block. Read while the meter is still falling.
    let mut x = vec![0.; 16384];
    x[8192..8256].fill(2.);
    let meters = [64, 512, 4096].map(|block| {
        let (_, s) = render(&x, block, false, None, true);
        s.gain_reduction_db.load(Ordering::Relaxed)
    });
    println!("after burst: {meters:?}");
    for v in meters {
        assert!(v < -2. && (v - meters[0]).abs() < 0.1, "{meters:?}");
    }
    let (_, released) = driven(512, 49152);
    assert!(released.abs() < 1.);
}

#[test]
fn seek_clears_the_delay() {
    let mut x = vec![0.; 1024];
    x[511] = 0.5;
    let (y, _) = render(&x, 512, false, Some(512), false);
    assert!(y[512..].iter().all(|&v| v == 0.), "old audio after seek");
}

#[test]
fn nonfinite_input_is_silence() {
    for mono in [false, true] {
        let mut x = vec![0.; 1024];
        x[256] = f32::NAN;
        let (y, _) = render(&x, 512, mono, None, false);
        assert!(y.iter().all(|&v| v == 0.), "NaN became a click");
    }
}

#[test]
fn mono_counts_one_channel() {
    let x = sdsp_test_kit::probes::tone(48000., 1000., 0.1, 65536);
    let level = |mono| render(&x, 512, mono, None, false).1.lufs_integrated.load(Ordering::Relaxed);
    let (m, s) = (level(true), level(false));
    assert!((m + 23.).abs() < 0.1 && (s - m - 3.01).abs() < 0.1, "mono {m}, stereo {s}");
}

#[test]
fn bypass_crossfades_two_aligned_lines() {
    for (sr, block) in [(48000.,32), (48000.,1), (48000.,4096), (192000.,1), (192000.,4096)] {
        for mono in [true, false] {
            let n = 8192;
            let mut x = vec![0.5; n*3];
            x[n+2048] = 0.25;
            let shared = LAST.with(Clone::clone);
            let (l,r) = sdsp_test_kit::host::render_layout::<Target>(
                sr, block, &x, (!mono).then_some(x.as_slice()), None, |pos, buf| {
                    if pos == 0 {
                        for (id,value) in [(0,24.), (1,-3.)] {
                            buf.push(&ParamValueEvent::new(0,ClapId::new(id),Pckn::match_all(),value,Cookie::empty()));
                        }
                    }
                    if pos == n || pos == n*2 {
                        shared.lock().unwrap().as_ref().unwrap().bypass.store(pos == n, Ordering::Relaxed);
                    }
                });
            for y in [&l,&r].into_iter().take(if mono {1} else {2}) {
                let peak = y.iter().fold(0f32, |m,v|m.max(v.abs()));
                assert!(peak <= 10f32.powf(-3./20.)+1e-6, "{sr}/{block}: peak {peak}");
                let end = n+(sr*0.005) as usize;
                assert_eq!(&y[end..n*2], &x[end-LIM_DELAY..n*2-LIM_DELAY]);
                assert!(y[end+n] > 0.65);
                for edge in [n,2*n] {
                    assert!(y[edge-1..edge+1024].windows(2).all(|v|(v[0]-v[1]).abs()<0.01));
                }
            }
        }
    }
}

#[test]
fn seek_preserves_loudness_and_peak_hold() {
    let mut x = sdsp_test_kit::probes::tone(48000.,1000.,0.25,49152);
    x.resize(98304,0.);
    let (_,s) = render(&x,512,false,Some(49152),false);
    let peak = s.true_peak_dbtp.load(Ordering::Relaxed);
    let lu = s.lufs_integrated.load(Ordering::Relaxed);
    assert!(peak > -13. && lu > -20., "peak {peak}, loudness {lu}");
}
