use atomic_float::AtomicF32;
use clack_plugin::events::io::{EventBuffer, OutputEventBuffer, OutputEvents, TryPushError};
use sdsp_test_kit::alloc::*;
use superduper_dsp_sdk::{clap_helpers::ParamDef, gestures::{Edits, emit_param_edits}};

#[global_allocator]
static ALLOC: CountingAllocator = CountingAllocator;

struct Full;
impl OutputEventBuffer for Full {
    fn try_push(&mut self, _: &clack_plugin::events::UnknownEvent) -> Result<(), TryPushError> {
        Err(TryPushError::new())
    }
}

#[test]
fn edit_queue_never_allocates_on_pressure_restart_refusal_or_delivery() {
    let p = [AtomicF32::new(0.)];
    let q = Edits::new(&[ParamDef { id: 0, name: b"Mix", min: 0., max: 1., default: 0., unit: "" }]);
    q.set_lead(std::time::Duration::ZERO);
    let mut out = EventBuffer::with_capacity(512);
    reset();
    q.restore(|| {
        enter_rt();
        emit_param_edits(&q, &p, &mut out.as_output());
        exit_rt();
        Ok::<_, ()>(())
    }).unwrap();
    enter_rt();
    for _ in 0..10000 { q.set(&p, 0, 1.); }
    q.restart();
    emit_param_edits(&q, &p, &mut OutputEvents::from_buffer(&mut Full));
    emit_param_edits(&q, &p, &mut out.as_output());
    exit_rt();
    assert_rt_clean("editor queue", 3);
    assert_eq!(out.iter().count(), 3);
}
