use crate::{P_CUTOFF, P_DRIVE, P_MODULATION, P_OUTPUT, P_RESONANCE, P_ROOT,
            P_VOICE2, P_VOICE3, P_VOICE4, P_WIDTH, PARAMS};

superduper_dsp_sdk::define_preset!(PARAMS);

pub static PRESETS: &[Preset] = &[
    Preset::from_overrides("Default", &[]),

    // Cinematic bed — root A1, perfect fifth, octave, octave+5th. Wide.
    Preset::from_overrides("Cinematic Bed", &[
        (P_ROOT, 55.0),
        (P_VOICE2, 7.0),
        (P_VOICE3, 12.0),
        (P_VOICE4, 19.0),
        (P_CUTOFF, 2200.0),
        (P_RESONANCE, 0.18),
        (P_MODULATION, 10.0),
        (P_DRIVE, 0.25),
        (P_WIDTH, 12.0),
        (P_OUTPUT, -10.0),
    ]),

    // Dark drone — root very low, minor third on top, almost no drive.
    Preset::from_overrides("Dark Drone", &[
        (P_ROOT, 41.2), // E1
        (P_VOICE2, 3.0),  // minor third
        (P_VOICE3, 7.0),  // fifth
        (P_VOICE4, 15.0), // octave + minor third
        (P_CUTOFF, 800.0),
        (P_RESONANCE, 0.35),
        (P_MODULATION, 4.0),
        (P_DRIVE, 0.1),
        (P_WIDTH, 5.0),
        (P_OUTPUT, -8.0),
    ]),

    // Ethereal — high root, major triad voicing, lots of modulation,
    // bright cutoff, gentle width drift.
    Preset::from_overrides("Ethereal", &[
        (P_ROOT, 220.0), // A3
        (P_VOICE2, 4.0),   // major third
        (P_VOICE3, 7.0),   // fifth
        (P_VOICE4, 12.0),  // octave
        (P_CUTOFF, 4500.0),
        (P_RESONANCE, 0.10),
        (P_MODULATION, 18.0),
        (P_DRIVE, 0.2),
        (P_WIDTH, 18.0),
        (P_OUTPUT, -14.0),
    ]),

    // Warm bass pad — sub root, fifth on top, very mellow filter.
    Preset::from_overrides("Warm Sub", &[
        (P_ROOT, 32.7), // C1
        (P_VOICE2, 7.0),
        (P_VOICE3, 12.0),
        (P_VOICE4, 14.0), // ninth
        (P_CUTOFF, 500.0),
        (P_RESONANCE, 0.05),
        (P_MODULATION, 3.0),
        (P_DRIVE, 0.4),
        (P_WIDTH, 4.0),
        (P_OUTPUT, -6.0),
    ]),

    // Suspended chord — root + 4 + 7 + 11 (sus4 with maj7 colour).
    Preset::from_overrides("Sus Magic", &[
        (P_ROOT, 110.0), // A2
        (P_VOICE2, 5.0),  // fourth
        (P_VOICE3, 7.0),  // fifth
        (P_VOICE4, 11.0), // major seventh
        (P_CUTOFF, 2800.0),
        (P_RESONANCE, 0.15),
        (P_MODULATION, 12.0),
        (P_DRIVE, 0.2),
        (P_WIDTH, 10.0),
        (P_OUTPUT, -12.0),
    ]),

    // Solo drone (one note, no chord, useful for layering elsewhere).
    Preset::from_overrides("Solo Drone", &[
        (P_ROOT, 110.0),
        (P_VOICE2, 0.0),
        (P_VOICE3, 0.0),
        (P_VOICE4, 0.0),
        (P_CUTOFF, 1800.0),
        (P_RESONANCE, 0.25),
        (P_MODULATION, 6.0),
        (P_DRIVE, 0.3),
        (P_WIDTH, 6.0),
        (P_OUTPUT, -16.0),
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
        sdsp_test_kit::params::check_presets("superduper-ambient", crate::PARAMS, &table, known, |i| {
            let s = crate::PluginShared::new().shared_handle();
            super::apply(&s, &super::PRESETS[i]);
            sdsp_test_kit::params::heard_by_host(crate::PARAMS, &s.params, &s.dirty_params)
        });
    }
}

#[test]
fn factory_output_settings() {
    let expected = [
        [-12.0],
        [-10.0],
        [-8.0],
        [-14.0],
        [-6.0],
        [-12.0],
        [-16.0],
    ];
    assert_eq!(PRESETS.len(), expected.len());
    for (preset, target) in PRESETS.iter().zip(expected) {
        let values = preset.values;
        let actual = [values[crate::P_OUTPUT]];
        assert_eq!(actual, target, "{}", preset.name);
    }
}
