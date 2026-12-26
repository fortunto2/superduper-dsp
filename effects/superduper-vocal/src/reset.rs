use super::*;

impl PluginAudioProcessor<'_> {
    pub(super) fn clear_signal(&mut self) {
        self.shared.scope.reset_fade();
        for f in [&mut self.ess_hpf_l, &mut self.ess_hpf_r, &mut self.lo_hpf_l, &mut self.lo_hpf_r,
            &mut self.plos_lpf_l, &mut self.plos_lpf_r, &mut self.plos_hpf_l, &mut self.plos_hpf_r,
            &mut self.track_bp_mid_l, &mut self.track_bp_mid_r, &mut self.track_bp_high_l, &mut self.track_bp_high_r,
            &mut self.ess_cut_l, &mut self.ess_cut_r, &mut self.lo_cut_l, &mut self.lo_cut_r]
            .into_iter().chain(&mut self.hum_notches_l).chain(&mut self.hum_notches_r) { f.clear(); }
        for env in [&mut self.ess_env, &mut self.lo_env, &mut self.plos_env, &mut self.track_env_mid,
            &mut self.track_env_high, &mut self.click_fast_l, &mut self.click_fast_r, &mut self.click_slow_l,
            &mut self.click_slow_r] { *env = EnvelopeDetector::default(); }
        self.rider = rider::Rider::default();
        self.click_gain = 1.;
        self.track_freq_smoothed = 6000.;
        // Force fresh notch coefficients even if the first target is zero.
        self.ess_cut_freq_state = -1.;
        self.lo_cut_freq_state = -1.;
    }
}
