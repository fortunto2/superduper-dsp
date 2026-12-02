//! Regression tests for the 2026-12-02 review findings.

use super::*;
use clack_plugin::events::event_types::TransportFlags;

#[test]
fn tempo_is_read_only_when_the_transport_has_one() {
    assert_eq!(host_tempo(TransportFlags::HAS_TEMPO, 90.0), Some(90.0));
    assert_eq!(host_tempo(TransportFlags::empty(), 0.0), None);
    assert_eq!(host_tempo(TransportFlags::HAS_TEMPO, 0.0), None);
    assert_eq!(host_tempo(TransportFlags::HAS_TEMPO, f64::NAN), None);
}

/// 1/4 at 120 BPM is 500 ms; the old 200 ms cap pinned it.
#[test]
fn synced_predelay_is_not_pinned_at_200_ms() {
    assert!((sync_predelay_ms(4, 120.0) - 500.0).abs() < 0.01);
    assert!((sync_predelay_ms(7, 120.0) - 250.0).abs() < 0.01);
    assert!((sync_predelay_ms(4, 90.0) - 666.67).abs() < 0.1);
}

/// A NaN key must not latch the wet path.
#[test]
fn nan_sidechain_key_does_not_kill_the_wet() {
    let mut state = Box::<PlateState>::default();
    let mut ducker = plate::Ducker::default();
    let mut sm: [SmoothedParam; 8] = [1.0, 1.0, 6.0, 0.7, 0.7, 0.4, 10.0, 0.3].map(SmoothedParam::new);
    let mut key = key::KeyEnvelope::default();
    let n = 9600;
    let inp: Vec<f32> = (0..n).map(|i| if i % 960 == 0 { 0.5 } else { 0.0 }).collect();
    let mut sc_l = vec![0.0f32; n];
    sc_l[0] = f32::NAN;
    let sc_r = sc_l.clone();
    let (mut ol, mut or) = (vec![0.0; n], vec![0.0; n]);
    let [a, b, c, d, e, f, g, h] = &mut sm;
    stereo_process(
        &mut state, &mut ducker, a, b, c, d, e, f, g, h,
        &inp, &mut ol, Some((&inp, &mut or)), Some((&sc_l, &sc_r)), 48_000.0,
        0.7, 0.7, 0.4, 10.0, 0.3, 1.0, 1.0, 6.0, 5.0, 200.0, false, (&mut key, 0.0),
    );
    assert!(ol.iter().chain(or.iter()).all(|x| x.is_finite()), "NaN in output");
    assert!(ol[n / 2..].iter().any(|x| x.abs() > 1e-6), "wet is dead");
}
