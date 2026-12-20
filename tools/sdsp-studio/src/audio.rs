use crate::session::Take;
use atomic_float::AtomicF32;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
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
    pub fn clean(&self) -> bool {
        self.strips
            .iter()
            .zip(&self.take.session.stems)
            .all(|(c, s)| {
                !c.solo.load(Relaxed) && c.mute.load(Relaxed) == s.muted && c.db.load(Relaxed) == 0.
            })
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
        let config = cpal::StreamConfig {
            channels: 2,
            sample_rate: cpal::SampleRate(rate),
            buffer_size: cpal::BufferSize::Default,
        };
        let mut engine = Engine::new(self.clone());
        let status = self.clone();
        let stream = device
            .build_output_stream(
                &config,
                move |out: &mut [f32], _| engine.fill(out),
                move |_| status.failed.store(true, Relaxed),
                None,
            )
            .map_err(|e| format!("stereo {rate} Hz: {e}"))?;
        stream.play().map_err(|e| e.to_string())?;
        Ok(stream)
    }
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
        let d = &self.deck;
        let id = d.selected.load(Relaxed);
        let Some(bank) = d.banks.get(id) else {
            out.fill(0.);
            return;
        };
        let mix = &bank.take.session.mix;
        let seek = d.seek.swap(usize::MAX, Relaxed);
        let mut pos = d.pos.load(Relaxed).min(mix.frames());
        let playing = d.playing.load(Relaxed);
        if seek != usize::MAX {
            pos = seek.min(mix.frames() - 1)
        }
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
            out.fill(0.);
            return;
        }
        let any = bank.strips.iter().any(|s| s.solo.load(Relaxed));
        let mut mastered = !bank.take.session.master.is_empty() && !any;
        for ((c, s), g) in bank
            .strips
            .iter()
            .zip(&bank.take.session.stems)
            .zip(&mut self.gains)
        {
            let mute = c.mute.load(Relaxed);
            let db = c.db.load(Relaxed);
            mastered &= mute == s.muted && db == 0.;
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
        out.fill(0.);
        for frame in out.as_chunks_mut::<2>().0 {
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
            *frame = [l, r];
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
