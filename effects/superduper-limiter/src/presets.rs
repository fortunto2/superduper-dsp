use crate::{P_CEILING, P_INPUT, P_RELEASE, P_TRUE_PEAK, PARAMS};

superduper_dsp_sdk::define_preset!(PARAMS);

pub static PRESETS: &[Preset] = &[
    Preset::from_overrides("Default", &[]),
    // Mastering — gentle, longer release, TP detector on, -1.0 dB ceiling.
    Preset::from_overrides("Mastering", &[
        (P_INPUT, 0.0),
        (P_CEILING, -1.0),
        (P_RELEASE, 80.0),
        (P_TRUE_PEAK, 1.0),
    ]),
    // Loud mastering — push input, fast release for max loudness.
    Preset::from_overrides("Loud Master", &[
        (P_INPUT, 6.0),
        (P_CEILING, -0.3),
        (P_RELEASE, 30.0),
        (P_TRUE_PEAK, 1.0),
    ]),
    // Transparent — heavy lookahead, slow release, low input drive.
    Preset::from_overrides("Transparent", &[
        (P_INPUT, 0.0),
        (P_CEILING, -0.3),
        (P_RELEASE, 150.0),
        (P_TRUE_PEAK, 1.0),
    ]),
    // Brickwall safety — final-stage broadcast limiter, -1.0 dBTP for streaming.
    Preset::from_overrides("Broadcast -1 dBTP", &[
        (P_INPUT, 0.0),
        (P_CEILING, -1.0),
        (P_RELEASE, 50.0),
        (P_TRUE_PEAK, 1.0),
    ]),
    // Drum bus tame — fast release, no TP (track use, not master).
    Preset::from_overrides("Drum Bus", &[
        (P_INPUT, 2.0),
        (P_CEILING, -0.3),
        (P_RELEASE, 15.0),
        (P_TRUE_PEAK, 0.0),
    ]),
];

/// Recall a preset: every value into the shared atomics, and to the host.
pub fn apply(shared: &crate::SharedParamsInner, preset: &Preset) {
    superduper_synth_core::gui::recall_params(&shared.params, &preset.values, &shared.dirty_params);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering::Relaxed;

    #[test]
    fn factory_presets_fit_the_table_and_reach_the_host() {
        let table: Vec<_> = super::PRESETS.iter().map(|p| (p.name, &p.values[..])).collect();
        let known = &[];
        sdsp_test_kit::params::check_presets("superduper-limiter", crate::PARAMS, &table, known, |i| {
            let s = crate::PluginShared::new().shared_handle();
            super::apply(&s, &super::PRESETS[i]);
            s.params.iter().zip(&s.dirty_params).map(|(v, d)| (v.load(Relaxed), d.load(Relaxed))).collect()
        });
    }
}
