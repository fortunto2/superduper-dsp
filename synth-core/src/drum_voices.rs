//! Drum voice DSP — six analog-synthesis instruments. Each voice is
//! a tiny state machine triggered by `trigger(velocity)` and run per
//! sample by `process(sr)` until the envelope decays to silence.
//!
//! The voices are designed to *play nice with each other* — same
//! Tune / Decay / Level / Pan API across all six so the GUI can
//! render them as identical channel strips. The synthesis under each
//! is what differs.

use std::f32::consts::TAU;

/// Parameters every voice accepts.
#[derive(Copy, Clone)]
pub struct DrumParams {
    /// Pitch offset in semitones from the voice's native centre.
    pub tune_st: f32,
    /// Decay time in seconds (envelope tau).
    pub decay_s: f32,
    /// Linear level multiplier 0..1.
    pub level: f32,
    /// -1 = full L, +1 = full R, 0 = centre.
    pub pan: f32,
}

impl Default for DrumParams {
    fn default() -> Self {
        Self { tune_st: 0.0, decay_s: 0.3, level: 0.8, pan: 0.0 }
    }
}

/// One-shot exponential envelope. Reset to 1.0 on trigger, decays to
/// zero with the configured tau. RT-safe — no heap.
#[derive(Copy, Clone, Default)]
pub struct OneShotEnv {
    pub level: f32,
}

impl OneShotEnv {
    #[inline]
    pub fn trigger(&mut self, amp: f32) { self.level = amp; }
    /// Apply exponential decay one sample at a time. Returns the
    /// current level after the step.
    #[inline]
    pub fn step(&mut self, sr: f32, decay_s: f32) -> f32 {
        let tau = (decay_s.max(0.005) * sr).max(1.0);
        let coef = (-1.0 / tau).exp();
        self.level *= coef;
        if self.level < 1e-5 { self.level = 0.0; }
        self.level
    }
    #[inline]
    pub fn is_idle(&self) -> bool { self.level <= 1e-5 }
}

/// White-noise generator using a fast xorshift32 PRNG.
#[derive(Copy, Clone)]
pub struct Noise { state: u32 }
impl Default for Noise { fn default() -> Self { Self { state: 0xDEADBEEF } } }
impl Noise {
    #[inline]
    pub fn next(&mut self) -> f32 {
        let mut s = self.state;
        s ^= s << 13; s ^= s >> 17; s ^= s << 5;
        self.state = s;
        (s as f32) / (u32::MAX as f32) * 2.0 - 1.0
    }
}

/// One-pole bandpass — biquad-equivalent in a smaller package. Used
/// for cowbell / clap / hat resonance tuning.
#[derive(Copy, Clone, Default)]
pub struct OnePoleBp { z1: f32, z2: f32, b0: f32, b1: f32, b2: f32, a1: f32, a2: f32 }
impl OnePoleBp {
    pub fn set(&mut self, sr: f32, freq: f32, q: f32) {
        // Below Nyquist, whatever the host's rate: an 8 kHz hat band-pass at a
        // 1234 Hz rate put the pole outside the unit circle and the output hit
        // -inf within 180 samples (clap-validator, 2026-10-21).
        let w0 = TAU * freq.clamp(20.0, sr * 0.49) / sr;
        let alpha = w0.sin() / (2.0 * q.max(0.1));
        let cos_w0 = w0.cos();
        let b0 = alpha;
        let b1 = 0.0;
        let b2 = -alpha;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha;
        self.b0 = b0 / a0; self.b1 = b1 / a0; self.b2 = b2 / a0;
        self.a1 = a1 / a0; self.a2 = a2 / a0;
    }
    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

// ---------------------------------------------------------------------------
// KICK — triangle / sine pitched osc with a fast pitch-drop envelope
// + click transient. The classic 808 "boom" recipe.
// ---------------------------------------------------------------------------

#[derive(Copy, Clone, Default)]
pub struct Kick {
    pitch_env: OneShotEnv,
    amp_env: OneShotEnv,
    click_env: OneShotEnv,
    phase: f32,
    noise: Noise,
}

impl Kick {
    pub fn trigger(&mut self, velocity: f32) {
        self.amp_env.trigger(velocity);
        self.pitch_env.trigger(1.0);
        self.click_env.trigger(velocity * 0.4);
        self.phase = 0.0;
    }
    pub fn is_idle(&self) -> bool { self.amp_env.is_idle() && self.click_env.is_idle() }
    pub fn process(&mut self, sr: f32, p: DrumParams) -> f32 {
        // Pitch drops from ~3× base down to base over ~50 ms.
        let pitch_level = self.pitch_env.step(sr, 0.05);
        let base_hz = 55.0 * 2f32.powf(p.tune_st / 12.0);
        let freq = base_hz * (1.0 + pitch_level * 2.0);
        self.phase += freq / sr;
        if self.phase >= 1.0 { self.phase -= 1.0; }
        let sine = (self.phase * TAU).sin();
        // Soft-saturate the sine slightly for body.
        let body = (sine * 1.3).tanh();
        let amp = self.amp_env.step(sr, p.decay_s);
        // Click transient — short noise burst, 5 ms tau, HPF'd via
        // ratio-of-decays trick (subtract slow envelope from fast).
        let click_amp = self.click_env.step(sr, 0.005);
        let click = self.noise.next() * click_amp;
        (body * amp + click) * p.level
    }
}

// ---------------------------------------------------------------------------
// SNARE — noise + two pitched tones with separate envelopes.
// ---------------------------------------------------------------------------

#[derive(Copy, Clone, Default)]
pub struct Snare {
    tone_env: OneShotEnv,
    noise_env: OneShotEnv,
    phase_a: f32,
    phase_b: f32,
    noise: Noise,
    noise_bp: OnePoleBp,
    cached_freq: f32,
}

impl Snare {
    pub fn trigger(&mut self, velocity: f32) {
        self.tone_env.trigger(velocity * 0.7);
        self.noise_env.trigger(velocity);
    }
    pub fn is_idle(&self) -> bool {
        self.tone_env.is_idle() && self.noise_env.is_idle()
    }
    pub fn process(&mut self, sr: f32, p: DrumParams) -> f32 {
        let fa = 180.0 * 2f32.powf(p.tune_st / 12.0);
        let fb = fa * 1.5;  // 5th up — Linn / 808 voice trick
        self.phase_a += fa / sr;
        self.phase_b += fb / sr;
        if self.phase_a >= 1.0 { self.phase_a -= 1.0; }
        if self.phase_b >= 1.0 { self.phase_b -= 1.0; }
        let tone = ((self.phase_a * TAU).sin() + (self.phase_b * TAU).sin()) * 0.5;
        let tone_amp = self.tone_env.step(sr, p.decay_s * 0.5);
        // Noise band centred ~2.5 kHz × tune ratio.
        let bp_freq = 2500.0 * 2f32.powf(p.tune_st / 12.0);
        if (bp_freq - self.cached_freq).abs() > 5.0 {
            self.noise_bp.set(sr, bp_freq, 0.9);
            self.cached_freq = bp_freq;
        }
        let n = self.noise.next();
        let bandpassed = self.noise_bp.process(n);
        let n_amp = self.noise_env.step(sr, p.decay_s);
        (tone * tone_amp + bandpassed * n_amp * 1.4) * p.level
    }
}

// ---------------------------------------------------------------------------
// HI-HAT (CLOSED / OPEN) — six square oscs mixed to make metallic
// noise then bandpassed at 8 kHz. Same voice, only decay differs.
// ---------------------------------------------------------------------------

#[derive(Copy, Clone, Default)]
pub struct HiHat {
    env: OneShotEnv,
    phases: [f32; 6],
    bp: OnePoleBp,
    cached_freq: f32,
}

impl HiHat {
    pub fn trigger(&mut self, velocity: f32) { self.env.trigger(velocity); }
    pub fn is_idle(&self) -> bool { self.env.is_idle() }
    pub fn process(&mut self, sr: f32, p: DrumParams) -> f32 {
        // 808-style: 6 hi-frequency square waves mixed → metallic noise.
        let base = 800.0 * 2f32.powf(p.tune_st / 12.0);
        let ratios: [f32; 6] = [1.0, 1.4471, 1.892, 2.503, 3.213, 4.157];
        let mut sum = 0.0_f32;
        for (i, r) in ratios.iter().enumerate() {
            self.phases[i] += base * r / sr;
            if self.phases[i] >= 1.0 { self.phases[i] -= 1.0; }
            sum += if self.phases[i] < 0.5 { 1.0 } else { -1.0 };
        }
        let metallic = sum * 0.16;
        // BP around 8 kHz × tune ratio for sizzle.
        let bp_freq = 8000.0 * 2f32.powf(p.tune_st / 12.0);
        if (bp_freq - self.cached_freq).abs() > 50.0 {
            self.bp.set(sr, bp_freq.min(sr * 0.45), 1.4);
            self.cached_freq = bp_freq;
        }
        let band = self.bp.process(metallic);
        let amp = self.env.step(sr, p.decay_s);
        band * amp * p.level
    }
}

// ---------------------------------------------------------------------------
// CLAP — burst of three noise hits 7 ms apart then a longer noise tail.
// ---------------------------------------------------------------------------

#[derive(Copy, Clone)]
pub struct Clap {
    burst_env: OneShotEnv,
    tail_env: OneShotEnv,
    burst_count: u32,
    burst_samples_remaining: u32,
    burst_total: u32,
    noise: Noise,
    bp: OnePoleBp,
    cached_freq: f32,
}

/// Not derived: a derived Default has `burst_count = 0`, which `process()`
/// reads as "a clap is starting" — every fresh instance clapped once on its
/// first block with no note at all (−23 dB, found 2026-10-20). A new Clap is
/// one whose bursts are already spent.
impl Default for Clap {
    fn default() -> Self {
        Self {
            burst_env: OneShotEnv::default(),
            tail_env: OneShotEnv::default(),
            burst_count: 3,
            burst_samples_remaining: 0,
            burst_total: 0,
            noise: Noise::default(),
            bp: OnePoleBp::default(),
            cached_freq: 0.0,
        }
    }
}

impl Clap {
    pub fn trigger(&mut self, velocity: f32) {
        self.burst_env.trigger(velocity);
        self.tail_env.trigger(velocity * 0.45);
        self.burst_count = 0;
        self.burst_samples_remaining = 0;
        self.burst_total = 0;
    }
    pub fn is_idle(&self) -> bool {
        self.burst_env.is_idle() && self.tail_env.is_idle() && self.burst_count >= 3
    }
    pub fn process(&mut self, sr: f32, p: DrumParams) -> f32 {
        let bp_freq = 1300.0 * 2f32.powf(p.tune_st / 12.0);
        if (bp_freq - self.cached_freq).abs() > 5.0 {
            self.bp.set(sr, bp_freq, 1.2);
            self.cached_freq = bp_freq;
        }
        let n = self.noise.next();
        let bandpassed = self.bp.process(n);

        // Three quick bursts at trigger time, ~7 ms apart.
        if self.burst_count < 3 {
            if self.burst_samples_remaining == 0 {
                self.burst_env.trigger(1.0);
                self.burst_total = (sr * 0.007) as u32;
                self.burst_samples_remaining = self.burst_total;
                self.burst_count += 1;
            }
            self.burst_samples_remaining = self.burst_samples_remaining.saturating_sub(1);
        }
        // Tail decays slower → the "open" half of the clap envelope.
        let burst_amp = self.burst_env.step(sr, 0.004);
        let tail_amp = self.tail_env.step(sr, p.decay_s);
        bandpassed * (burst_amp + tail_amp) * p.level
    }
}

// ---------------------------------------------------------------------------
// COWBELL — two square oscs slightly detuned + bandpass. Same Latin-
// percussion trick the 808 uses.
// ---------------------------------------------------------------------------

#[derive(Copy, Clone, Default)]
pub struct Cowbell {
    env: OneShotEnv,
    phase_a: f32,
    phase_b: f32,
    bp: OnePoleBp,
    cached_freq: f32,
}

impl Cowbell {
    pub fn trigger(&mut self, velocity: f32) { self.env.trigger(velocity); }
    pub fn is_idle(&self) -> bool { self.env.is_idle() }
    pub fn process(&mut self, sr: f32, p: DrumParams) -> f32 {
        let fa = 540.0 * 2f32.powf(p.tune_st / 12.0);
        let fb = fa * 1.4781;  // classic 808 ratio
        self.phase_a += fa / sr;
        self.phase_b += fb / sr;
        if self.phase_a >= 1.0 { self.phase_a -= 1.0; }
        if self.phase_b >= 1.0 { self.phase_b -= 1.0; }
        let s_a = if self.phase_a < 0.5 { 1.0 } else { -1.0 };
        let s_b = if self.phase_b < 0.5 { 1.0 } else { -1.0 };
        let bp_freq = (fa + fb) * 0.5;
        if (bp_freq - self.cached_freq).abs() > 5.0 {
            self.bp.set(sr, bp_freq, 2.5);
            self.cached_freq = bp_freq;
        }
        let mix = (s_a + s_b) * 0.5;
        let band = self.bp.process(mix);
        let amp = self.env.step(sr, p.decay_s);
        band * amp * p.level
    }
}

// ---------------------------------------------------------------------------
// TOM — a pitched sine with a short pitch drop, a quieter inharmonic partial
// and a stick click. One instance per GM tom note; the note sets the pitch.
// ---------------------------------------------------------------------------

/// The GM tom notes the kit answers to, low to high. Index = `Tom` instance.
pub const TOM_KEYS: [u8; 6] = [41, 43, 45, 47, 48, 50];

#[derive(Copy, Clone, Default)]
pub struct Tom {
    pitch_env: OneShotEnv,
    amp_env: OneShotEnv,
    click_env: OneShotEnv,
    phase: f32,
    phase_hi: f32,
    noise: Noise,
}

impl Tom {
    pub fn trigger(&mut self, velocity: f32) {
        self.amp_env.trigger(velocity);
        self.pitch_env.trigger(1.0);
        self.click_env.trigger(velocity * 0.3);
        self.phase = 0.0;
        self.phase_hi = 0.0;
    }
    pub fn is_idle(&self) -> bool { self.amp_env.is_idle() && self.click_env.is_idle() }
    /// `key` is the GM note: it sets the pitch (A2 = 110 Hz for 45, a semitone
    /// per key), `tune_st` moves the whole set.
    pub fn process(&mut self, sr: f32, key: u8, p: DrumParams) -> f32 {
        let base_hz = 110.0 * 2f32.powf((key as f32 - 45.0 + p.tune_st) / 12.0);
        // Falls from 1.5x to the base over ~35 ms: the head relaxing after the stick.
        let drop = self.pitch_env.step(sr, 0.035);
        let freq = base_hz * (1.0 + drop * 0.5);
        self.phase += freq / sr;
        if self.phase >= 1.0 { self.phase -= 1.0; }
        self.phase_hi += freq * 1.59 / sr;
        if self.phase_hi >= 1.0 { self.phase_hi -= 1.0; }
        let amp = self.amp_env.step(sr, p.decay_s);
        let body = (self.phase * TAU).sin() + 0.25 * (self.phase_hi * TAU).sin() * amp;
        let click = self.noise.next() * self.click_env.step(sr, 0.004);
        (body * amp + click) * p.level
    }
}

// ---------------------------------------------------------------------------
// Voice index — must match the GUI order and the GM drum-key map.
// ---------------------------------------------------------------------------

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum VoiceKind {
    Kick = 0,
    Snare = 1,
    HatClosed = 2,
    HatOpen = 3,
    Clap = 4,
    Cowbell = 5,
}

/// Which note layout the kit answers to.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum NoteMap {
    /// GM first, white keys as the fallback. See [`note_to_voice_auto`].
    #[default]
    Auto = 0,
    /// Six consecutive white keys only — the original layout.
    WhiteKeys = 1,
    /// GM percussion only.
    Gm = 2,
}

impl NoteMap {
    /// From the `Note Map` param value (stepped 0..2).
    pub fn from_param(v: f32) -> Self {
        match v.round() as i32 {
            1 => NoteMap::WhiteKeys,
            2 => NoteMap::Gm,
            _ => NoteMap::Auto,
        }
    }
}

/// Map a MIDI note number to a drum voice. We use **six consecutive
/// white keys** so a player can sweep across the keyboard left-to-
/// right and hit every voice in order — much easier to find than the
/// spread GM Percussion layout that puts the kit on alternating
/// white and black keys.
///
/// Mapping (class within an octave), works in any octave (mod 12):
///   C  →  Kick
///   D  →  Snare
///   E  →  HH Closed
///   F  →  HH Open
///   G  →  Clap
///   A  →  Cowbell
///
/// Black keys (C#, D#, F#, G#, A#) and B fall through to the
/// note-output port for chained Wave/Kubyz bass — bass parts in
/// minor / major / blues all play cleanly without colliding with a
/// drum hit.
/// Map a MIDI note number to a drum voice. We use **six consecutive
/// white keys** so a player can sweep across the keyboard left-to-
/// right and hit every voice in order — much easier to find than the
/// spread GM Percussion layout that puts the kit on alternating
/// white and black keys.
///
/// Mapping (class within an octave), works in any octave (mod 12):
///   C  →  Kick
///   D  →  Snare
///   E  →  HH Closed
///   F  →  HH Open
///   G  →  Clap
///   A  →  Cowbell
///
/// Black keys (C#, D#, F#, G#, A#) and B fall through to the
/// note-output port for chained Wave/Kubyz bass — bass parts in
/// minor / major / blues all play cleanly without colliding with a
/// drum hit.
pub fn note_to_voice(key: u8) -> Option<VoiceKind> {
    if !(12..=108).contains(&key) { return None; }
    match key % 12 {
        0 => Some(VoiceKind::Kick),       // C
        2 => Some(VoiceKind::Snare),      // D
        4 => Some(VoiceKind::HatClosed),  // E
        5 => Some(VoiceKind::HatOpen),    // F
        7 => Some(VoiceKind::Clap),       // G
        9 => Some(VoiceKind::Cowbell),    // A
        _ => None,
    }
}

/// The GM Percussion layout, restricted to the six voices we actually have.
///
/// This is what every drum pattern written anywhere else in the world uses —
/// a loop exported from Ableton, an Addictive Drums MIDI pack, a groove off
/// the internet. Notes GM assigns to instruments we don't model (toms, ride,
/// crash, tambourine…) return `None` and fall through to the note output,
/// same as any other unmapped key.
pub fn note_to_voice_gm(key: u8) -> Option<VoiceKind> {
    match key {
        35 | 36 => Some(VoiceKind::Kick),        // Acoustic / Bass Drum 1
        38 | 40 => Some(VoiceKind::Snare),       // Acoustic / Electric Snare
        37 => Some(VoiceKind::Snare),            // Side Stick — closest voice we have
        39 => Some(VoiceKind::Clap),             // Hand Clap
        42 | 44 => Some(VoiceKind::HatClosed),   // Closed / Pedal Hi-Hat
        46 => Some(VoiceKind::HatOpen),          // Open Hi-Hat
        56 => Some(VoiceKind::Cowbell),          // Cowbell
        _ => None,
    }
}

/// The tom a GM note plays: the index into [`TOM_KEYS`] (and the plugin's
/// `Tom` array), `None` for any other note.
pub fn note_to_tom_gm(key: u8) -> Option<usize> {
    TOM_KEYS.iter().position(|k| *k == key)
}

/// What a note plays: one of the six pad voices, or a tom.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Hit {
    Voice(VoiceKind),
    Tom(usize),
}

/// Resolve a note through the selected layout. In Auto the order is GM voices,
/// GM toms, then the white keys: a note in the percussion octave almost
/// certainly came from a GM pattern (see [`note_to_voice_auto`]).
pub fn resolve_note(map: NoteMap, key: u8) -> Option<Hit> {
    let gm = || note_to_voice_gm(key).map(Hit::Voice).or_else(|| note_to_tom_gm(key).map(Hit::Tom));
    match map {
        NoteMap::Auto => gm().or_else(|| note_to_voice(key).map(Hit::Voice)),
        NoteMap::WhiteKeys => note_to_voice(key).map(Hit::Voice),
        NoteMap::Gm => gm(),
    }
}

/// GM first, white keys as the fallback — the default, and the one layout
/// that does not surprise anybody.
///
/// The two layouts only genuinely collide on **40** (GM Electric Snare vs.
/// white-key E = closed hat). GM wins there, because a note in the GM
/// percussion octave almost certainly came from a GM pattern; a player using
/// the white-key layout has 34 other octaves in which E is still a hat.
/// Outside GM's 35-56 window the white-key mapping applies unchanged, so
/// playing the kit from a keyboard works exactly as it always did.
pub fn note_to_voice_auto(key: u8) -> Option<VoiceKind> {
    note_to_voice_gm(key).or_else(|| note_to_voice(key))
}

/// Resolve a note through the selected layout.
pub fn note_to_voice_with(map: NoteMap, key: u8) -> Option<VoiceKind> {
    match map {
        NoteMap::Auto => note_to_voice_auto(key),
        NoteMap::WhiteKeys => note_to_voice(key),
        NoteMap::Gm => note_to_voice_gm(key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_voices_are_silent_until_triggered() {
        let p = DrumParams { tune_st: 0.0, decay_s: 0.3, level: 1.0, pan: 0.0 };
        let mut clap = Clap::default();
        let peak = (0..4800).map(|_| clap.process(48_000.0, p).abs()).fold(0f32, f32::max);
        assert_eq!(peak, 0.0, "an untriggered clap made sound");
        clap.trigger(1.0);
        let peak = (0..4800).map(|_| clap.process(48_000.0, p).abs()).fold(0f32, f32::max);
        assert!(peak > 0.05, "a triggered clap is silent: {peak}");
    }

    /// Zero crossings per second over the body of a hit, after the pitch drop.
    fn tom_hz(key: u8) -> f32 {
        let sr = 48_000.0;
        let p = DrumParams { tune_st: 0.0, decay_s: 0.5, level: 1.0, pan: 0.0 };
        let mut tom = Tom::default();
        tom.trigger(1.0);
        let hit: Vec<f32> = (0..24_000).map(|_| tom.process(sr, key, p)).collect();
        assert!(hit.iter().fold(0f32, |m, x| m.max(x.abs())) > 0.5, "tom {key} is silent");
        // 150..350 ms: the drop is over and the tail has not died
        let body = &hit[7_200..16_800];
        let crossings = body.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        crossings as f32 / (body.len() as f32 / sr)
    }

    #[test]
    fn a_tom_note_sounds_at_its_pitch_and_rises_across_the_set() {
        let hz: Vec<f32> = TOM_KEYS.iter().map(|k| tom_hz(*k)).collect();
        // GM 45 is A2 = 110 Hz
        assert!((hz[2] - 110.0).abs() < 12.0, "mid tom at {} Hz", hz[2]);
        assert!(hz.windows(2).all(|w| w[1] > w[0]), "pitches do not rise: {hz:?}");
    }

    #[test]
    fn toms_resolve_in_gm_and_auto_but_not_on_the_white_key_layout() {
        for (i, k) in TOM_KEYS.iter().enumerate() {
            assert_eq!(resolve_note(NoteMap::Gm, *k), Some(Hit::Tom(i)));
            assert_eq!(resolve_note(NoteMap::Auto, *k), Some(Hit::Tom(i)));
        }
        assert_eq!(resolve_note(NoteMap::WhiteKeys, 45), Some(Hit::Voice(VoiceKind::Cowbell)));
        assert_eq!(resolve_note(NoteMap::Auto, 36), Some(Hit::Voice(VoiceKind::Kick)));
        assert_eq!(resolve_note(NoteMap::Auto, 69), Some(Hit::Voice(VoiceKind::Cowbell)));
    }
}
