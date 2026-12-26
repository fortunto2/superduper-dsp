use crate::{PARAMS, P_AMOUNT, P_SENS, P_Q, P_LO, P_HI, P_ATTACK, P_RELEASE, P_MIX, P_OUTPUT, P_MODE, P_KEY_DEPTH, P_KEY_RANGE};

superduper_dsp_sdk::define_preset!(PARAMS);

pub static PRESETS: &[Preset] = &[
    Preset::from_overrides("Init", &[]),
    Preset::from_overrides("Vocal Resonance", &[
        (P_AMOUNT, 4.5),
        (P_SENS, -6.0),
        (P_Q, 10.0),
        (P_LO, 2000.0),
        (P_HI, 11000.0),
        (P_ATTACK, 4.0),
        (P_RELEASE, 50.0),
        (P_MIX, 0.8),
        (P_OUTPUT, 0.0),
        (P_MODE, 1.0),
        (P_KEY_DEPTH, 0.0),
        (P_KEY_RANGE, 24.0),
    ]),
    Preset::from_overrides("Low Mud", &[
        (P_AMOUNT, 5.0),
        (P_SENS, -5.0),
        (P_Q, 5.0),
        (P_LO, 150.0),
        (P_HI, 700.0),
        (P_ATTACK, 12.0),
        (P_RELEASE, 110.0),
        (P_MIX, 0.85),
        (P_OUTPUT, 0.0),
        (P_MODE, 1.0),
        (P_KEY_DEPTH, 0.0),
        (P_KEY_RANGE, 24.0),
    ]),
    Preset::from_overrides("Russian Voice", &[
        (P_AMOUNT, 5.0),
        (P_SENS, -5.5),
        (P_Q, 9.0),
        (P_LO, 1200.0),
        (P_HI, 9000.0),
        (P_ATTACK, 3.0),
        (P_RELEASE, 45.0),
        (P_MIX, 0.85),
        (P_OUTPUT, 0.0),
        (P_MODE, 1.0),
        (P_KEY_DEPTH, 0.0),
        (P_KEY_RANGE, 24.0),
    ]),
    Preset::from_overrides("Tame Anything", &[
        (P_AMOUNT, 8.0),
        (P_SENS, -5.5),
        (P_Q, 7.0),
        (P_LO, 700.0),
        (P_HI, 12000.0),
        (P_ATTACK, 3.0),
        (P_RELEASE, 55.0),
        (P_MIX, 1.0),
        (P_OUTPUT, 0.0),
        (P_MODE, 1.0),
        (P_KEY_DEPTH, 0.0),
        (P_KEY_RANGE, 24.0),
    ]),
    Preset::from_overrides("Master Polish", &[
        (P_AMOUNT, 1.5),
        (P_SENS, -8.0),
        (P_Q, 9.0),
        (P_LO, 800.0),
        (P_HI, 12000.0),
        (P_ATTACK, 12.0),
        (P_RELEASE, 120.0),
        (P_MIX, 0.4),
        (P_OUTPUT, 0.0),
        (P_MODE, 1.0),
        (P_KEY_DEPTH, 0.0),
        (P_KEY_RANGE, 24.0),
    ]),
    Preset::from_overrides("Ring Hunter", &[
        (P_AMOUNT, 7.0),
        (P_SENS, -6.0),
        (P_Q, 11.0),
        (P_LO, 1000.0),
        (P_HI, 8000.0),
        (P_ATTACK, 4.0),
        (P_RELEASE, 50.0),
        (P_MIX, 1.0),
        (P_OUTPUT, 0.0),
        (P_MODE, 1.0),
        (P_KEY_DEPTH, 0.0),
        (P_KEY_RANGE, 24.0),
    ]),
];
pub fn apply(shared: &crate::SharedParamsInner, preset: &Preset) {
    use std::sync::atomic::Ordering;
    for (i, v) in preset.values.iter().enumerate() {
        if let Some(atom) = shared.params.get(i) {
            atom.store(*v, Ordering::Relaxed);
            if let Some(d) = shared.dirty_params.get(i) {
                d.store(true, Ordering::Relaxed);
            }
        }
    }
}
