use clack_common::events::{event_types::ParamValueEvent, Pckn};
use clack_common::utils::{ClapId, Cookie};
use sdsp_test_kit::{alloc, host::render_with_callbacks, PluginUnderTest};

#[global_allocator]
static ALLOC: alloc::CountingAllocator = alloc::CountingAllocator;

struct Target;
impl PluginUnderTest for Target {
    type Plugin = superduper_lineq::SuperDuperLinEq;
    const ID: &'static std::ffi::CStr = c"co.superduperai.lineq";
}

#[test]
fn automation_replaces_coefficients_without_heap_traffic() {
    let x = sdsp_test_kit::probes::tone(48000., 1000., 0.5, 48).repeat(171);
    alloc::reset();
    let (l, r) = render_with_callbacks::<Target>(48000., 512, &x, Some(&x), None, |pos, events| {
        if pos == 3072 {
            let id = superduper_lineq::PARAMS[superduper_lineq::P_OUTPUT].id;
            events.push(&ParamValueEvent::new(0, ClapId::new(id),
                Pckn::new(0u16, 0u16, 0u16, 0u32), -6., Cookie::empty()));
        }
    }, true);
    assert_eq!(l, r);
    let ratio = 10.0_f32.powf(-6. / 20.);
    for i in 2048..3008 {
        assert!((l[i + 3840] - l[i] * ratio).abs() < 1e-6);
    }
    alloc::assert_rt_clean("automated LinEQ", 16);
}
