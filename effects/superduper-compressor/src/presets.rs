use crate::{P_ATTACK, P_CURVE, P_KNEE, P_MAKEUP, P_MIX, P_RANGE, P_RATIO, P_RELEASE, P_SC_HPF, P_THRESHOLD, PARAMS};

superduper_dsp_sdk::define_preset!(PARAMS);

pub static PRESETS: &[Preset] = &[
    Preset::from_overrides("Default", &[(P_MAKEUP, 4.2)]),

    // Transparent vocal — gentle ratio, soft knee, medium release.
    Preset::from_overrides("Vocal Lead", &[
        (P_THRESHOLD, -18.0),
        (P_RATIO, 3.5),
        (P_ATTACK, 8.0),
        (P_RELEASE, 120.0),
        (P_KNEE, 8.0),
        (P_MAKEUP, 3.0),
        (P_SC_HPF, 1.0), // 80 Hz
        (P_MIX, 1.0),
    ]),

    // Bus glue — low ratio, slow attack, fast release, very soft knee.
    Preset::from_overrides("Bus Glue", &[
        (P_THRESHOLD, -12.0),
        (P_RATIO, 2.0),
        (P_ATTACK, 30.0),
        (P_RELEASE, 200.0),
        (P_KNEE, 12.0),
        (P_MAKEUP, 1.5),
        (P_SC_HPF, 2.0), // 150 Hz
        (P_MIX, 1.0),
    ]),

    // Drum smash — hard ratio, fast attack, fast release. Hard knee for "punch".
    Preset::from_overrides("Drum Smash", &[
        (P_THRESHOLD, -16.0),
        (P_RATIO, 8.0),
        (P_ATTACK, 1.0),
        (P_RELEASE, 60.0),
        (P_KNEE, 0.0),
        (P_MAKEUP, 4.0),
        (P_SC_HPF, 0.0),
        (P_MIX, 0.7), // NY-style parallel
    ]),

    // Bass tame — slow attack lets transient through, then squashes body.
    Preset::from_overrides("Bass Tame", &[
        (P_THRESHOLD, -20.0),
        (P_RATIO, 5.0),
        (P_ATTACK, 15.0),
        (P_RELEASE, 80.0),
        (P_KNEE, 4.0),
        (P_MAKEUP, 4.4),
        (P_SC_HPF, 0.0), // No HPF for bass — we want it triggering.
        (P_MIX, 1.0),
    ]),

    // Sidechain Pump — route kick into SC port. Heavy ratio, fast attack,
    // fast release. Mix 100% so the pump is obvious.
    Preset::from_overrides("Sidechain Pump", &[
        (P_THRESHOLD, -24.0),
        (P_RATIO, 12.0),
        (P_ATTACK, 0.5),
        (P_RELEASE, 180.0),
        (P_KNEE, 0.0),
        (P_MAKEUP, 0.0),
        (P_SC_HPF, 0.0),
        (P_MIX, 1.0),
    ]),

    // Voice Duck — music under a voice, the job a broadcast ducker does.
    // The point is Range: it caps how far the bed can drop no matter how loud
    // the take got, so the mix never breathes. ReaComp and the UAD emulations
    // have no such control — there you set depth by guessing threshold and
    // ratio, and a shouted line ducks twice as deep as a spoken one.
    // Slow-ish attack keeps consonants from punching a hole, the long release
    // brings the bed back between phrases instead of per syllable, and the
    // HPF stops the singer's chest notes from doing the triggering.
    Preset::from_overrides("Voice Duck", &[
        (P_THRESHOLD, -30.0),
        (P_RATIO, 10.0),
        (P_ATTACK, 12.0),
        (P_RELEASE, 350.0),
        (P_KNEE, 6.0),
        (P_MAKEUP, 0.0),
        (P_SC_HPF, 100.0),
        (P_MIX, 1.0),
        (P_RANGE, 3.0),
        (P_CURVE, 2.0),
    ]),

    // Parallel "NY" — heavy compression at 50/50 mix for thickness on drums.
    Preset::from_overrides("NY Parallel", &[
        (P_THRESHOLD, -28.0),
        (P_RATIO, 10.0),
        (P_ATTACK, 2.0),
        (P_RELEASE, 100.0),
        (P_KNEE, 2.0),
        (P_MAKEUP, 15.0),
        (P_SC_HPF, 1.0),
        (P_MIX, 0.5),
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
        // Stored as 100 on a 0..=3 selector, which switches the filter off.
        // The value is how sessions sound today (the owner's call), and the
        // host never hears it: clamped to 3 it would be the 300 Hz filter.
        let known = &[("Voice Duck", "SC HPF")];
        sdsp_test_kit::params::check_presets("superduper-compressor", crate::PARAMS, &table, known, |i| {
            let s = crate::PluginShared::new().shared_handle();
            super::apply(&s, &super::PRESETS[i]);
            sdsp_test_kit::params::heard_by_host(crate::PARAMS, &s.params, &s.dirty_params)
        });
    }
}

#[test]
fn factory_makeup_settings() {
    assert_eq!(crate::PARAMS[crate::P_MAKEUP].default as f32, 0.0);
    let expected = [
        [4.2],
        [3.0],
        [1.5],
        [4.0],
        [4.4],
        [0.0],
        [0.0],
        [15.0],
    ];
    assert_eq!(PRESETS.len(), expected.len());
    for (preset, target) in PRESETS.iter().zip(expected) {
        let values = preset.values;
        let actual = [values[crate::P_MAKEUP]];
        assert_eq!(actual, target, "{}", preset.name);
    }
}
