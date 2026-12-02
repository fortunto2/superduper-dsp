//! Host tempo comes from `process.transport` and only counts with HAS_TEMPO
//! (review 2026-12-02, filter lib.rs:321).

use crate::transport_bpm;
use clack_plugin::events::event_types::{TransportEvent, TransportFlags};

fn transport(flags: TransportFlags, tempo: f64) -> TransportEvent {
    // SAFETY: TransportEvent is a repr(C) POD (clap_event_transport); all-zero is valid.
    let mut t: TransportEvent = unsafe { std::mem::zeroed() };
    t.flags = flags;
    t.tempo = tempo;
    t
}

#[test]
fn reads_tempo_when_flagged() {
    let t = transport(TransportFlags::HAS_TEMPO, 140.0);
    assert_eq!(transport_bpm(Some(&t)), Some(140.0));
}

#[test]
fn ignores_tempo_without_flag_or_transport() {
    let t = transport(TransportFlags::empty(), 0.0);
    assert_eq!(transport_bpm(Some(&t)), None);
    assert_eq!(transport_bpm(None), None);
    let z = transport(TransportFlags::HAS_TEMPO, 0.0);
    assert_eq!(transport_bpm(Some(&z)), None);
}
