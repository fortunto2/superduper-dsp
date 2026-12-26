//! Built-in presets for SuperDuper Supermass.
//!
//! The cascade reverb has a 28-second second-stage T60, so most presets are
//! conservative on mix — anything past ~0.5 turns whatever you feed it into
//! a giant wash. Drive + Tilt are the main tone-shapers; ducking keeps the
//! wash out of the way of rhythmic content.

use crate::{P_DRIVE, P_DUCK_AMOUNT, P_DUCK_ATTACK, P_DUCK_RELEASE, P_MIX, P_TILT, P_WIDTH, PARAMS};

superduper_dsp_sdk::define_preset!(PARAMS);

pub static PRESETS: &[Preset] = &[
    Preset::from_overrides("Default", &[]),

    // Cinematic pad: full width, bright tilt, big mix. Letterboxed-movie wash.
    Preset::from_overrides("Cinematic Pad", &[
        (P_MIX, 0.28),
        (P_WIDTH, 1.0),
        (P_DRIVE, 0.1),
        (P_TILT, 0.25),
    ]),

    // Dark cave: heavy tilt down, slight drive — sounds like a tunnel.
    Preset::from_overrides("Dark Cave", &[
        (P_MIX, 0.28),
        (P_WIDTH, 0.85),
        (P_DRIVE, 0.25),
        (P_TILT, -0.5),
    ]),

    // Vocal wash: light mix, neutral tilt, narrow width so the dry stays
    // centered.
    Preset::from_overrides("Vocal Wash", &[
        (P_MIX, 0.28),
        (P_WIDTH, 0.7),
        (P_DRIVE, 0.0),
        (P_TILT, 0.1),
    ]),

    // Synth pad shimmer: bright tilt, full width, moderate mix.
    Preset::from_overrides("Synth Shimmer", &[
        (P_MIX, 0.28),
        (P_WIDTH, 1.0),
        (P_DRIVE, 0.15),
        (P_TILT, 0.6),
    ]),

    // EDM ducked: heavy ducking with kick → side-chain. Lets reverb live
    // between every bass hit without smearing the groove.
    Preset::from_overrides("EDM Ducked", &[
        (P_MIX, 0.28),
        (P_WIDTH, 1.0),
        (P_DRIVE, 0.05),
        (P_TILT, 0.2),
        (P_DUCK_AMOUNT, 10.0),
        (P_DUCK_ATTACK, 5.0),
        (P_DUCK_RELEASE, 250.0),
    ]),

    // Drone bed: maximum mix, slightly dark tilt, no drive. Ambient layers.
    Preset::from_overrides("Drone Bed", &[
        (P_MIX, 0.28),
        (P_WIDTH, 1.0),
        (P_DRIVE, 0.0),
        (P_TILT, -0.2),
    ]),

    // Vocal send ducked: aux send + vocal into sidechain. Big cinematic
    // wash that gets out of the way the moment the vocal speaks.
    Preset::from_overrides("Vocal Send Ducked", &[
        (P_MIX, 1.0),
        (P_WIDTH, 1.0),
        (P_DRIVE, 0.05),
        (P_TILT, 0.1),
        (P_DUCK_AMOUNT, 14.0),
        (P_DUCK_ATTACK, 5.0),
        (P_DUCK_RELEASE, 300.0),
    ]),
];

/// Recall a preset: every value into the shared atomics, and to the host.
pub fn apply(shared: &crate::SharedParamsInner, preset: &Preset) {
    superduper_synth_core::gui::recall_params(&shared.params, &preset.values, &shared.dirty_params);
}

#[cfg(test)]
mod tests {
    #[test]
    fn factory_presets_fit_the_table_and_reach_the_host() {
        let table: Vec<_> = super::PRESETS.iter().map(|p| (p.name, &p.values[..])).collect();
        let known = &[];
        sdsp_test_kit::params::check_presets("superduper-supermass", crate::PARAMS, &table, known, |i| {
            let s = crate::PluginShared::new().shared_handle();
            super::apply(&s, &super::PRESETS[i]);
            sdsp_test_kit::params::heard_by_host(crate::PARAMS, &s.params, &s.dirty_params)
        });
    }
}

#[test]
fn factory_mix_settings() {
    assert_eq!(crate::PARAMS[crate::P_MIX].default as f32, 0.155);
    let expected = [
        [0.155],
        [0.28],
        [0.28],
        [0.28],
        [0.28],
        [0.28],
        [0.28],
        [1.0],
    ];
    assert_eq!(PRESETS.len(), expected.len());
    for (preset, target) in PRESETS.iter().zip(expected) {
        let values = preset.values;
        let actual = [values[crate::P_MIX]];
        assert_eq!(actual, target, "{}", preset.name);
    }
}
