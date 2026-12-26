use super::*;
use clack_common::events::{event_types::ParamValueEvent, Pckn};
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::PluginUnderTest;

thread_local! {
    pub(super) static LAST: std::cell::RefCell<Option<SharedParams>> = const { std::cell::RefCell::new(None) };
}

struct Target;
impl PluginUnderTest for Target {
    type Plugin = SuperDuperCompressor;
    const ID: &'static std::ffi::CStr = c"co.superduperai.compressor";
}

fn render(x: &[f32], block: usize, mono: bool, reset: Option<usize>, drive: bool) -> (Vec<f32>, SharedParams) {
    let (l, _) = sdsp_test_kit::host::render_layout::<Target>(
        48000., block, x, (!mono).then_some(x), reset, |pos, buf| {
            if pos == 0 && drive {
                for (i, v) in [(0, -60.), (1, 20.), (2, 0.1), (3, 5.), (6, 0.)] {
                    buf.push(&ParamValueEvent::new(0, ClapId::new(i), Pckn::match_all(), v, Cookie::empty()));
                }
            }
        });
    (l, LAST.with(|v| v.take().unwrap()))
}

fn driven(block: usize, quiet: usize) -> (f32, f32) {
    let mut x = sdsp_test_kit::probes::tone(48000., 1000., 2., 49152);
    x.resize(x.len() + quiet, 0.);
    let (y, s) = render(&x, block, false, None, true);
    let gain = sdsp_test_kit::probes::gain_db(&x[43008..49152], &y[43008..49152]);
    (gain as f32, s.gain_reduction_db.load(Ordering::Relaxed))
}

#[test]
fn reduction_beyond_bar_range() {
    let (gain, meter) = driven(512, 0);
    let display = gr_readout(meter);
    assert!(gain < -25. && (gain - display).abs() < 1., "audio {gain}, display {display}");
}

#[test]
fn meter_decay_follows_elapsed_time() {
    for block in [64, 512] {
        let (_, held) = driven(block, 0);
        let (_, released) = driven(block, 49152);
        assert!(held < -25. && released.abs() < 1., "block {block}: {held} to {released}");
    }
}
