use super::*;

impl Vocoder {
    pub fn reset(&mut self) {
        for bank in [&mut self.ana_a, &mut self.ana_b, &mut self.syn_a_l, &mut self.syn_b_l,
                     &mut self.syn_a_r, &mut self.syn_b_r] {
            for filter in bank { filter.clear(); }
        }
        for env in &mut self.env { env.reset(); }
        self.carriers.fill(Carrier::default());
        self.voice_gain.fill(0.);
        self.voice_freq.fill(110.);
        self.tracker.reset();
        self.pitch_hist.fill(110.);
        self.pitch_hist_i = 0;
        self.pitch_median = 110.;
        self.pitch_glide = 110.;
        for stft in &mut self.spectral.stft { stft.reset(); }
        self.spectral.env.fill(0.);
        self.spectral.car_env.fill(0.);
        self.spectral.env_smooth.fill(0.);
        self.spectral.noise_gate.fill(0.);
        for delay in self.dry_delay.iter_mut().chain(&mut self.wet_cl_delay) { delay.reset(); }
        self.viz_bars.fill(0.);
    }
}
