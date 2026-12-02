//! Sample-playback voice. One voice = one MIDI note in flight,
//! reading through the active sample at the right pitch ratio.

use std::sync::Arc;
use superduper_synth_core::dsp_blocks::{
    AdsrEnvelope, AdsrParams, SvfFilter, SvfMode, VoiceSlot,
};
use crate::bank::SampleData;

pub const NOTE_FREE: u8 = 0xff;

/// Fade applied to a sounding voice before it is reused for a new note
/// (deferred steal): 4 ms at 48 kHz. Reusing it in place dropped the old note
/// from full level to zero in one sample.
pub const STEAL_FADE_SECONDS: f32 = 0.004;

/// A note waiting for its stolen voice to finish fading out.
#[derive(Clone)]
pub struct PendingNote {
    pub key: u8,
    pub velocity: f32,
    pub note_id: i32,
    pub age_stamp: u64,
    pub sample: Arc<SampleData>,
}

#[derive(Clone)]
pub struct SampleVoice {
    pub key: u8,
    pub note_id: i32,
    pub velocity: f32,
    pub age_stamp: u64,
    /// Per-voice fractional read position in frames.
    pub frame_pos: f64,
    pub env: AdsrEnvelope,
    /// Cached pitch ratio so the audio thread doesn't recompute it
    /// per sample. Filled in on trigger. Stored unsigned — direction
    /// of motion is in `direction`.
    pub pitch_ratio: f64,
    /// +1.0 = forward (normal), -1.0 = reverse. Captured at trigger
    /// time so a mid-note tweak of the Reverse param doesn't flip the
    /// already-playing voice (which would jump-cut audibly).
    pub direction: f64,
    /// Cached active-sample reference. Held until the voice releases.
    pub sample: Arc<SampleData>,
    /// One filter per channel — stateful, kept across the voice's
    /// lifetime so cutoff modulation glides instead of jumping. Reset
    /// in `gate_on` so a freshly-stolen voice doesn't ring the prior
    /// note's tail through the filter.
    pub filter_l: SvfFilter,
    pub filter_r: SvfFilter,
    /// One-shot mode (reverse playback). NoteOff is queued silently —
    /// the voice keeps playing through to trim_lo and only THEN does
    /// the env release fire. Without this, a short MIDI hit fires
    /// NoteOff before the cursor has walked from trim_hi back to
    /// trim_lo, so the user only hears the back third of the reversed
    /// sample. Most samplers behave this way in reverse mode.
    pub one_shot: bool,
    /// Frames left in a steal fade (0 = not fading) and its length.
    pub choke_remaining: u32,
    pub choke_len: u32,
    /// The note that starts when the steal fade ends.
    pub pending: Option<PendingNote>,
    /// Released while the sustain pedal was down: the release waits for
    /// pedal-up.
    pub sustained: bool,
}

impl Default for SampleVoice {
    fn default() -> Self {
        Self {
            key: NOTE_FREE,
            note_id: -1,
            velocity: 0.0,
            age_stamp: 0,
            frame_pos: 0.0,
            env: AdsrEnvelope::default(),
            pitch_ratio: 1.0,
            direction: 1.0,
            sample: crate::bank::empty_sample(),
            filter_l: SvfFilter::default(),
            filter_r: SvfFilter::default(),
            one_shot: false,
            choke_remaining: 0,
            choke_len: 0,
            pending: None,
            sustained: false,
        }
    }
}

#[derive(Copy, Clone)]
pub struct VoiceParams {
    pub host_sr: f32,
    pub root_key: f32,
    pub tune_st: f32,
    pub fine_cents: f32,
    pub loop_on: bool,
    pub loop_start_frac: f32,
    pub loop_end_frac: f32,
    /// Playback trim — only frames between `trim_start_frac` and
    /// `trim_end_frac` (both as fractions of total length) are read.
    pub trim_start_frac: f32,
    pub trim_end_frac: f32,
    pub env: AdsrParams,
    pub output_lin: f32,
    /// True = play backwards (Trim End → Trim Start). Snapshotted at
    /// trigger; not re-checked per sample. Loop is forced off in reverse.
    pub reverse: bool,
    /// Filter mode (None disables filtering entirely).
    pub filter_mode: Option<SvfMode>,
    /// Base cutoff in Hz, before env/velocity modulation.
    pub cutoff_hz: f32,
    pub resonance: f32,
    /// Semitones of cutoff modulation per unit of envelope level.
    /// Positive = brighter on attack, negative = darker on attack.
    pub env_to_cutoff_st: f32,
    /// Velocity-to-amp depth: 0 = ignore velocity (always full),
    /// 1 = full velocity scaling.
    pub vel_to_amp: f32,
    /// Velocity-to-cutoff in semitones at velocity = 1.0. Negative
    /// makes harder hits darker (rare but musical).
    pub vel_to_cutoff_st: f32,
}

impl VoiceSlot for SampleVoice {
    fn is_idle(&self) -> bool { self.is_idle() }
    fn age_stamp(&self) -> u64 { self.age_stamp }
}

impl SampleVoice {
    pub fn is_idle(&self) -> bool {
        self.key == NOTE_FREE && self.env.is_idle() && self.choke_remaining == 0 && self.pending.is_none()
    }

    /// Key this voice answers a NoteOff for: the parked note while a steal
    /// fade runs, otherwise the sounding one.
    pub fn live_key(&self) -> u8 {
        self.pending.as_ref().map_or(self.key, |p| p.key)
    }

    /// Reuse this voice for a new note. A silent voice starts at once; a
    /// sounding one fades out over `fade_frames` and the note is parked until
    /// then. Returns the sample Arc this voice let go of, so the caller can
    /// drop it off the audio thread.
    pub fn start_or_steal(&mut self, note: PendingNote, fade_frames: u32, params: VoiceParams) -> Option<Arc<SampleData>> {
        let sounding = !self.env.is_idle() && self.env.level() > 1e-4;
        if sounding && fade_frames > 0 {
            if self.choke_remaining == 0 {
                self.choke_len = fade_frames;
                self.choke_remaining = fade_frames;
            }
            self.key = NOTE_FREE;
            self.sustained = false;
            self.age_stamp = note.age_stamp;
            self.pending.replace(note).map(|p| p.sample)
        } else {
            let leftover = self.pending.take().map(|p| p.sample);
            self.choke_remaining = 0;
            let old = self.gate_on(note.key, note.velocity, note.note_id, note.age_stamp, note.sample, params);
            // At most one of them is something; hand back the one that is.
            leftover.or(Some(old))
        }
    }

    /// NoteOff for a parked note: it never starts.
    pub fn cancel_pending(&mut self) -> Option<Arc<SampleData>> {
        self.pending.take().map(|p| p.sample)
    }

    pub fn gate_on(
        &mut self,
        key: u8,
        velocity: f32,
        note_id: i32,
        age_stamp: u64,
        sample: Arc<SampleData>,
        params: VoiceParams,
    ) -> Arc<SampleData> {
        self.sustained = false;
        self.key = key;
        self.note_id = note_id;
        self.velocity = velocity;
        self.age_stamp = age_stamp;
        let total = sample.frame_count() as f64;
        let trim_lo = (params.trim_start_frac.clamp(0.0, 0.99) as f64) * total;
        let trim_hi = (params.trim_end_frac.clamp(0.0, 1.0) as f64) * total;
        let trim_hi = trim_hi.max(trim_lo + 1.0).min(total);
        // Reverse: start at the right edge of the trim window and read
        // backwards. Forward: start at trim_start so the transient hits
        // immediately. Direction is locked in here — flipping Reverse
        // mid-note doesn't re-direct an already-playing voice.
        if params.reverse {
            self.frame_pos = trim_hi - 1.0;
            self.direction = -1.0;
        } else {
            self.frame_pos = trim_lo;
            self.direction = 1.0;
        }
        self.pitch_ratio = compute_pitch_ratio(
            key as f32, params.root_key, params.tune_st, params.fine_cents,
            params.host_sr, sample.sample_rate as f32,
        );
        let old = std::mem::replace(&mut self.sample, sample);
        // Reset filter integrators on a fresh note so a voice-stolen
        // slot doesn't ring the previous note's tail through.
        self.filter_l.reset();
        self.filter_r.reset();
        // Reverse playback = one-shot. User's NoteOff will be ignored
        // and the env stays in sustain until the cursor reaches
        // trim_lo, at which point the natural end-of-sample release
        // fires from inside `process()`.
        self.one_shot = params.reverse;
        self.env.gate_on();
        old
    }

    /// External release request from the host (NoteOff). One-shot
    /// voices ignore it — they're already on the rails to trim_lo
    /// where the natural end-of-sample release will fire.
    pub fn gate_off(&mut self) {
        if !self.one_shot {
            self.env.gate_off();
        }
    }

    /// Render one stereo sample. A steal fade that ends here starts the
    /// parked note; the sample Arc it replaced goes to `retired`.
    pub fn process(&mut self, params: VoiceParams, retired: &mut Option<Arc<SampleData>>) -> (f32, f32) {
        if self.choke_remaining > 0 {
            let g = self.choke_remaining as f32 / self.choke_len.max(1) as f32;
            self.choke_remaining -= 1;
            let (l, r) = self.render(params);
            if self.choke_remaining == 0 {
                self.env = AdsrEnvelope::default();
                self.key = NOTE_FREE;
                if let Some(n) = self.pending.take() {
                    let old = self.gate_on(n.key, n.velocity, n.note_id, n.age_stamp, n.sample, params);
                    *retired = Some(old);
                }
            }
            return (l * g, r * g);
        }
        self.render(params)
    }

    fn render(&mut self, params: VoiceParams) -> (f32, f32) {
        if self.env.is_idle() && self.key == NOTE_FREE { return (0.0, 0.0); }
        let env_level = self.env.process(params.env);
        if env_level < 1e-5 && self.env.is_idle() {
            self.key = NOTE_FREE;
            return (0.0, 0.0);
        }
        let total = self.sample.frame_count() as f64;
        let trim_lo = (params.trim_start_frac.clamp(0.0, 0.99) as f64) * total;
        let trim_hi = (params.trim_end_frac.clamp(0.0, 1.0) as f64) * total;
        let trim_hi = trim_hi.max(trim_lo + 1.0).min(total);

        // Read with direction-aware bounds. In forward we silence past
        // trim_hi, in reverse we silence past trim_lo. Either way the
        // cursor parks so no further reads wander outside the window.
        let in_bounds = if self.direction >= 0.0 {
            self.frame_pos < trim_hi && self.frame_pos >= trim_lo
        } else {
            self.frame_pos > trim_lo && self.frame_pos <= trim_hi
        };
        let (raw_l, raw_r) = if in_bounds {
            self.sample.read_stereo_lerp(self.frame_pos)
        } else {
            (0.0, 0.0)
        };

        // Filter post-read. Cutoff modulated by ENV → cutoff_st +
        // velocity → cutoff_st (both in semitones, summed). Filter
        // disabled (Off) bypasses the filter entirely so it doesn't
        // even cost the 4-mul SVF per sample.
        let (l, r) = if let Some(mode) = params.filter_mode {
            let mod_st = env_level * params.env_to_cutoff_st
                + self.velocity * params.vel_to_cutoff_st;
            let cutoff_modulated = params.cutoff_hz * 2f32.powf(mod_st / 12.0);
            let lf = self.filter_l.process(raw_l, mode, cutoff_modulated, params.resonance, params.host_sr);
            let rf = self.filter_r.process(raw_r, mode, cutoff_modulated, params.resonance, params.host_sr);
            (lf, rf)
        } else {
            (raw_l, raw_r)
        };

        // Advance with sign — direction is +/-1.0 so we go forwards
        // or backwards by `pitch_ratio` samples per audio sample.
        self.frame_pos += self.pitch_ratio * self.direction;

        // Loop / end handling. Loop currently only honoured in forward
        // playback; reversing a loop is musically rare and adds branch
        // complexity, so we skip it for now.
        if params.loop_on && !params.reverse && total > 1.0 {
            let lo = (params.loop_start_frac.clamp(0.0, 0.99) as f64) * total;
            let hi = (params.loop_end_frac.clamp(0.0, 1.0) as f64) * total;
            let lo = lo.max(trim_lo).min(trim_hi - 1.0);
            let hi = hi.max(lo + 1.0).min(trim_hi);
            if self.frame_pos >= hi {
                self.frame_pos = lo + (self.frame_pos - hi);
            }
        } else if self.direction >= 0.0 && self.frame_pos >= trim_hi {
            self.frame_pos = trim_hi;
            self.env.gate_off();
        } else if self.direction < 0.0 && self.frame_pos <= trim_lo {
            self.frame_pos = trim_lo;
            self.env.gate_off();
        }

        // Velocity → amp. vel_to_amp = 0 ignores velocity (always full);
        // = 1 scales amp by velocity linearly. Interpolate so partial
        // values give partial sensitivity.
        let vel_gain = 1.0 - params.vel_to_amp + params.vel_to_amp * self.velocity;
        let g = env_level * vel_gain * params.output_lin;
        (l * g, r * g)
    }
}

#[inline]
fn compute_pitch_ratio(
    key: f32, root_key: f32, tune_st: f32, fine_cents: f32,
    host_sr: f32, sample_sr: f32,
) -> f64 {
    let semis = (key - root_key) + tune_st + fine_cents / 100.0;
    let pitch = 2f32.powf(semis / 12.0);
    // Sample-rate ratio so a 44.1 k WAV plays at the right pitch on a
    // 48 k host.
    let sr_ratio = sample_sr.max(1.0) / host_sr.max(1.0);
    (pitch * sr_ratio) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use superduper_synth_core::dsp_blocks::AdsrParams;

    fn dc(level: f32, frames: usize) -> Arc<SampleData> {
        Arc::new(SampleData {
            display_name: "dc".into(),
            source_path: Default::default(),
            sample_rate: 48_000,
            channels: 1,
            samples: vec![level; frames],
            peaks: Vec::new(),
            detected_pitch_hz: None,
        })
    }

    fn params() -> VoiceParams {
        VoiceParams {
            host_sr: 48_000.0, root_key: 60.0, tune_st: 0.0, fine_cents: 0.0,
            loop_on: true, loop_start_frac: 0.0, loop_end_frac: 1.0,
            trim_start_frac: 0.0, trim_end_frac: 1.0,
            env: AdsrParams::adsr(48_000.0, 0.0005, 0.1, 1.0, 0.5),
            output_lin: 1.0, reverse: false, filter_mode: None,
            cutoff_hz: 20_000.0, resonance: 0.0, env_to_cutoff_st: 0.0,
            vel_to_amp: 0.0, vel_to_cutoff_st: 0.0,
        }
    }

    #[test]
    fn stealing_a_sounding_voice_fades_instead_of_cutting() {
        let p = params();
        let mut v = SampleVoice::default();
        let note = |key, s| PendingNote { key, velocity: 1.0, note_id: -1, age_stamp: 1, sample: s };
        v.start_or_steal(note(60, dc(0.8, 48_000)), 192, p);
        let mut gone = None;
        let mut prev = 0.0;
        for _ in 0..2000 { prev = v.process(p, &mut gone).0; }
        assert!(prev > 0.7, "voice not sounding: {prev}");
        // Steal it for a new note.
        let old = v.start_or_steal(note(64, dc(0.8, 48_000)), 192, p);
        assert!(old.is_none(), "parked note must not hand anything back yet");
        let mut max_step = 0.0_f32;
        for _ in 0..3000 {
            let x = v.process(p, &mut gone).0;
            assert!(x.is_finite());
            max_step = max_step.max((x - prev).abs());
            prev = x;
        }
        assert!(max_step < 0.05, "steal clicked: step {max_step}");
        assert_eq!(v.key, 64, "parked note never started");
        assert!(gone.is_some(), "old sample Arc must come back for retirement");
    }

    #[test]
    fn noteoff_during_steal_fade_cancels_the_parked_note() {
        let p = params();
        let mut v = SampleVoice::default();
        let note = |key| PendingNote { key, velocity: 1.0, note_id: -1, age_stamp: 1, sample: dc(0.5, 48_000) };
        v.start_or_steal(note(60), 192, p);
        let mut gone = None;
        for _ in 0..500 { v.process(p, &mut gone); }
        v.start_or_steal(note(64), 192, p);
        assert_eq!(v.live_key(), 64);
        assert!(v.cancel_pending().is_some());
        for _ in 0..500 { v.process(p, &mut gone); }
        assert!(v.is_idle(), "cancelled note started anyway");
    }
}
