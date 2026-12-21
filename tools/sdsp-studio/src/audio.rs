use crate::session::Take;
use atomic_float::AtomicF32;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SampleRate, SupportedStreamConfigRange};
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    Arc,
};
use superduper_synth_core::{
    gui::LiveScope,
    loudness::{LoudnessMeter, TruePeakDetector},
};

pub struct Strip {
    pub mute: AtomicBool,
    pub solo: AtomicBool,
    pub db: AtomicF32,
    pub peak: AtomicF32,
    pub scope: LiveScope,
}
fn scope(sr: f32) -> LiveScope {
    let s = LiveScope::new(4096);
    s.set_sample_rate(sr);
    s
}
pub struct Bank {
    pub take: Take,
    pub strips: Vec<Strip>,
    pub integrated: f32,
    pub tp: f32,
}
impl Bank {
    pub fn soloed(&self) -> bool {
        self.strips.iter().any(|s| s.solo.load(Relaxed))
    }
    /// True when the strips still hold the written balance: no solo, mute as written, no trim.
    pub fn clean(&self) -> bool {
        self.strips
            .iter()
            .zip(&self.take.session.stems)
            .all(|(c, s)| {
                !c.solo.load(Relaxed) && c.mute.load(Relaxed) == s.muted && c.db.load(Relaxed) == 0.
            })
    }
    /// The one rule for what plays: the exact mastered render at the written balance; any
    /// solo, mute or trim edit switches to pre-master stem audition. Engine, snapshot and UI read it.
    pub fn master_bypassed(&self) -> bool {
        !self.take.session.master.is_empty() && !self.clean()
    }
    pub fn frame(&self, seconds: f64) -> Result<usize, String> {
        let m = &self.take.session.mix;
        let end = m.frames() as f64 / m.sr;
        if !(0.0..=end).contains(&seconds) {
            return Err(format!(
                "expected finite seconds in 0..={end} for take {}",
                self.take.letter
            ));
        }
        Ok((seconds * m.sr).round() as usize)
    }
}
pub struct Deck {
    pub banks: Vec<Bank>,
    pub selected: AtomicUsize,
    pub pos: AtomicUsize,
    pub seek: AtomicUsize,
    pub playing: AtomicBool,
    pub looping: AtomicBool,
    pub matched: AtomicBool,
    pub volume: AtomicF32,
    pub scope: LiveScope,
    pub momentary: AtomicF32,
    pub integrated: AtomicF32,
    pub tp: AtomicF32,
    pub failed: AtomicBool,
}
impl Deck {
    pub fn new(takes: Vec<Take>) -> Arc<Self> {
        let sr = takes[0].session.mix.sr as f32;
        let banks = takes
            .into_iter()
            .map(|take| {
                let (integrated, tp) = sdsp_chain::levels(&take.session.mix);
                let strips = take
                    .session
                    .stems
                    .iter()
                    .map(|s| Strip {
                        mute: s.muted.into(),
                        solo: false.into(),
                        db: 0f32.into(),
                        peak: 0f32.into(),
                        scope: scope(sr),
                    })
                    .collect();
                Bank {
                    take,
                    strips,
                    integrated,
                    tp,
                }
            })
            .collect();
        Arc::new(Self {
            banks,
            selected: 0.into(),
            pos: 0.into(),
            seek: usize::MAX.into(),
            playing: false.into(),
            looping: false.into(),
            matched: false.into(),
            volume: 0f32.into(),
            scope: scope(sr),
            momentary: (-100f32).into(),
            integrated: (-100f32).into(),
            tp: (-100f32).into(),
            failed: false.into(),
        })
    }
    pub fn bank(&self) -> &Bank {
        &self.banks[self.selected.load(Relaxed)]
    }
    pub fn select(&self, letter: char) -> Result<(), String> {
        let i = self
            .banks
            .iter()
            .position(|b| b.take.letter == letter)
            .ok_or("unknown take")?;
        self.selected.store(i, Relaxed);
        Ok(())
    }
    pub fn jump(&self, seconds: f64) {
        let m = &self.bank().take.session.mix;
        self.seek
            .store(((seconds * m.sr) as usize).min(m.frames() - 1), Relaxed)
    }
    pub fn output(self: &Arc<Self>) -> Result<cpal::Stream, String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("no output device")?;
        let rate = self.bank().take.session.mix.sr as u32;
        let ranges = device
            .supported_output_configs()
            .map_err(|e| e.to_string())?
            .collect::<Vec<_>>();
        let supported = select_config(&ranges, rate)?;
        let config = supported.config();
        let stream = match supported.sample_format() {
            SampleFormat::F32 => self.stream::<f32>(&device, config),
            SampleFormat::I16 => self.stream::<i16>(&device, config),
            SampleFormat::U16 => self.stream::<u16>(&device, config),
            _ => unreachable!(),
        }
        .map_err(|e| format!("audio output at {rate} Hz: {e}"))?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(stream)
    }
    fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
        self: &Arc<Self>,
        device: &cpal::Device,
        config: cpal::StreamConfig,
    ) -> Result<cpal::Stream, cpal::BuildStreamError> {
        let channels = config.channels as usize;
        let mut engine = Engine::new(self.clone());
        let status = self.clone();
        device.build_output_stream(
            &config,
            move |out: &mut [T], _| engine.write(out, channels),
            move |_| status.failed.store(true, Relaxed),
            None,
        )
    }
}

pub fn select_config(
    ranges: &[SupportedStreamConfigRange],
    rate: u32,
) -> Result<cpal::SupportedStreamConfig, String> {
    for range in ranges {
        if range.channels() >= 2
            && matches!(
                range.sample_format(),
                SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16
            )
        {
            if let Some(config) = range.try_with_sample_rate(SampleRate(rate)) {
                return Ok(config);
            }
        }
    }
    let mut rates = ranges
        .iter()
        .map(|r| {
            let (lo, hi) = (r.min_sample_rate().0, r.max_sample_rate().0);
            if lo == hi {
                lo.to_string()
            } else {
                format!("{lo}–{hi}")
            }
        })
        .collect::<Vec<_>>();
    rates.sort_unstable();
    rates.dedup();
    let rates = if rates.is_empty() {
        "none".into()
    } else {
        rates.join(", ")
    };
    Err(format!("no compatible output at {rate} Hz (need >=2 channels, f32/i16/u16). Device supported rates (Hz): {rates}"))
}

pub struct Engine {
    deck: Arc<Deck>,
    last: usize,
    meter: LoudnessMeter,
    tp: TruePeakDetector,
    gains: Vec<f32>,
    peaks: Vec<f32>,
}
impl Engine {
    pub fn new(deck: Arc<Deck>) -> Self {
        let n = deck
            .banks
            .iter()
            .map(|b| b.strips.len())
            .max()
            .unwrap_or_default();
        let meter = LoudnessMeter::new(deck.bank().take.session.mix.sr as f32);
        Self {
            deck,
            last: usize::MAX,
            meter,
            tp: TruePeakDetector::new(),
            gains: vec![0.; n],
            peaks: vec![0.; n],
        }
    }
    pub fn fill(&mut self, out: &mut [f32]) {
        self.write(out, 2)
    }
    pub fn write<T: cpal::Sample + cpal::FromSample<f32>>(
        &mut self,
        out: &mut [T],
        channels: usize,
    ) {
        out.fill(T::EQUILIBRIUM);
        let d = &self.deck;
        let id = d.selected.load(Relaxed);
        let Some(bank) = d.banks.get(id) else {
            return;
        };
        let mix = &bank.take.session.mix;
        let seek = d.seek.swap(usize::MAX, Relaxed);
        // All banks share a sample rate, so the frame index preserves seconds.
        let cursor = if seek == usize::MAX {
            d.pos.load(Relaxed)
        } else {
            seek
        };
        let mut pos = cursor.min(mix.frames());
        if pos == mix.frames() && (seek != usize::MAX || id != self.last) {
            d.playing.store(false, Relaxed);
        }
        let playing = d.playing.load(Relaxed);
        if id != self.last || seek != usize::MAX || (playing && pos == mix.frames()) {
            self.last = id;
            self.meter.reset();
            self.tp.reset();
            if playing && pos == mix.frames() {
                pos = 0
            }
            d.pos.store(pos, Relaxed);
            d.momentary.store(-100., Relaxed);
            d.tp.store(-100., Relaxed);
            d.integrated.store(-100., Relaxed);
        }
        if !playing {
            return;
        }
        let any = bank.soloed();
        let mastered = !bank.take.session.master.is_empty() && !bank.master_bypassed();
        for (c, g) in bank.strips.iter().zip(&mut self.gains) {
            let mute = c.mute.load(Relaxed);
            let db = c.db.load(Relaxed);
            *g = if mute || (any && !c.solo.load(Relaxed)) {
                0.
            } else {
                10f32.powf(db / 20.)
            };
        }
        let offset = if d.matched.load(Relaxed) {
            d.banks
                .first()
                .map_or(0., |b| (b.integrated - bank.integrated).clamp(-18., 18.))
        } else {
            0.
        };
        let gain = 10f32.powf((offset + d.volume.load(Relaxed)) / 20.);
        self.peaks.fill(0.);
        for frame in out.chunks_exact_mut(channels) {
            if pos >= mix.frames() {
                if d.looping.load(Relaxed) {
                    pos = 0
                } else {
                    break;
                }
            }
            let (mut l, mut r) = (0., 0.);
            for (((s, c), &g), peak) in bank
                .take
                .session
                .stems
                .iter()
                .zip(&bank.strips)
                .zip(&self.gains)
                .zip(&mut self.peaks)
            {
                if let (Some(a), Some(b)) = (s.audio.l.get(pos), s.audio.r.get(pos)) {
                    let (x, y) = (a * g, b * g);
                    l += x;
                    r += y;
                    c.scope.push((x + y) * 0.5);
                    *peak = peak.max(x.abs()).max(y.abs());
                }
            }
            if mastered {
                if let (Some(&x), Some(&y)) = (mix.l.get(pos), mix.r.get(pos)) {
                    l = x;
                    r = y
                }
            }
            l *= gain;
            r *= gain;
            frame[0] = T::from_sample(l);
            frame[1] = T::from_sample(r);
            self.tp.process_stereo(l, r);
            if self.meter.process_stereo(l, r) {
                d.momentary.store(self.meter.momentary_lufs(), Relaxed);
                d.integrated.store(self.meter.integrated_lufs(), Relaxed);
            }
            d.scope.push((l + r) * 0.5);
            pos += 1;
        }
        for (c, &p) in bank.strips.iter().zip(&self.peaks) {
            c.peak.store(p.max(c.peak.load(Relaxed) * 0.92), Relaxed)
        }
        d.tp.store(self.tp.dbtp(), Relaxed);
        if pos == mix.frames() && d.looping.load(Relaxed) {
            pos = 0;
        }
        d.pos.store(pos, Relaxed);
        if pos >= mix.frames() && !d.looping.load(Relaxed) {
            d.playing.store(false, Relaxed)
        }
    }
}
