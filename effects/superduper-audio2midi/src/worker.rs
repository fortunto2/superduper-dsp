//! The worker thread: drains the capture rings into takes, reacts to the Analyse trigger (the
//! parameter's rising edge, the GUI, the end of a take with Auto on) and runs the transcription
//! on a thread of its own so capture never stalls behind inference.

use crate::capture::{Recorder, Rx};
use crate::notes::{NoteSet, Record};
use crate::{export, Inner, Settings, P_ANALYSE, P_FRAME_THR, P_MAX_FRET, P_CAPO, P_MODE, P_ONSET_THR};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use superduper_dsp_sdk::slog;
use superduper_transcribe::Transcriber;

/// Analyses finished in this process: lets a test wait for the worker.
pub static ANALYSES_COMPLETED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn settings_from_params(p: impl Fn(usize) -> f32) -> Settings {
    Settings {
        mode: if p(P_MODE) >= 0.5 { superduper_transcribe::Mode::Guitar } else { superduper_transcribe::Mode::Any },
        capo: p(P_CAPO).round().clamp(0.0, 12.0) as u8,
        max_fret: p(P_MAX_FRET).round().clamp(3.0, 24.0) as u8,
        onset_thr: p(P_ONSET_THR),
        frame_thr: p(P_FRAME_THR),
    }
}

pub fn spawn(shared: &Arc<Inner>) {
    let weak = Arc::downgrade(shared);
    let spawned = std::thread::Builder::new().name("sdsp-a2m-worker".into()).spawn(move || {
        let mut w = Worker::default();
        while let Some(inner) = weak.upgrade() {
            w.step(&inner);
            drop(inner);
            // Woken early by the audio thread when the capture ring passes half full.
            std::thread::park_timeout(std::time::Duration::from_millis(20));
        }
    });
    if let Ok(h) = spawned {
        *shared.worker_thread.lock() = Some(h.thread().clone());
    }
}

#[derive(Default)]
struct Worker {
    rx: Option<Rx>,
    rec: Recorder,
    handled_req: u32,
    handled_clear: u32,
}

impl Worker {
    fn step(&mut self, s: &Arc<Inner>) {
        // Order matters: read the request counters first, then drain, so a take closed just
        // before the request is in `rec` when the request is acted on.
        let req = s.analyse_req.load(Ordering::Acquire);
        let clear = s.clear_req.load(Ordering::Acquire);
        if let Some(fresh) = s.rx_slot.lock().take() {
            self.rx = Some(fresh);
            self.rec.reset_counters();
        }
        if let Some(rx) = self.rx.as_mut() {
            self.rec.drain(rx);
        }
        s.captured_secs.store(self.rec.total_seconds() as f32, Ordering::Relaxed);
        s.takes_n.store(self.rec.takes.len() as u32, Ordering::Relaxed);
        if self.rec.truncated {
            *s.status.lock() = format!("take longer than {} s: the rest is not kept", crate::capture::MAX_TAKE_SECONDS as u32);
        }

        if clear != self.handled_clear {
            self.handled_clear = clear;
            self.rec = Recorder::default();
            self.rec.reset_counters();
            // A repeat asked for before the Clear was about the audio just forgotten.
            s.rerun.store(false, Ordering::Relaxed);
            s.publish(None, Arc::new(NoteSet::default()));
            *s.status.lock() = "cleared".into();
        }

        // Analyse parameter: a stored toggle that acts on its rising edge (the host sets it back to 0 to re-arm); a state load that restores 1 marks the edge as seen, so it never fires on load.
        let high = s.params[P_ANALYSE].load(Ordering::Relaxed) >= 0.5;
        let mut want = req != self.handled_req;
        self.handled_req = req;
        if high && !s.analyse_seen_high.load(Ordering::Relaxed) {
            want = true;
        }
        s.analyse_seen_high.store(high, Ordering::Relaxed);
        if want {
            self.start_analysis(s);
        }
    }

    fn start_analysis(&mut self, s: &Arc<Inner>) {
        if s.analysing.swap(true, Ordering::AcqRel) {
            s.rerun.store(true, Ordering::Relaxed);
            return;
        }
        let Some(take) = self.rec.best_take().cloned() else {
            s.analysing.store(false, Ordering::Release);
            *s.status.lock() = if s.record.lock().is_some() {
                "no audio captured in this session (notes are from the project); play the transport to capture".into()
            } else {
                "nothing captured yet: start the transport on a track with audio".into()
            };
            return;
        };
        self.rec.fresh_session_pending = true;
        // Keep the audio for a re-analysis with other settings: the next take replaces it.
        let settings = settings_from_params(|i| s.params[i].load(Ordering::Relaxed));
        let inner = Arc::clone(s);
        let clears = self.handled_clear;
        let spawned = std::thread::Builder::new().name("sdsp-a2m-analyse".into()).spawn(move || {
            struct Done<'a>(&'a Inner);
            impl Drop for Done<'_> {
                fn drop(&mut self) {
                    self.0.analysing.store(false, Ordering::Release);
                    // Asked for meanwhile: also when this one failed or a Clear cancelled it.
                    if self.0.rerun.swap(false, Ordering::Relaxed) {
                        self.0.analyse_req.fetch_add(1, Ordering::Release);
                    }
                }
            }
            let _done = Done(&inner);
            run_analysis(&inner, &take, settings, clears);
        });
        if spawned.is_err() {
            s.analysing.store(false, Ordering::Release);
        }
    }
}

/// Transcribe one take and publish the result. Blocking. `clears` is the count of Clear requests
/// already carried out when the take was picked: a later one cancels the analysis and its result.
fn run_analysis(s: &Inner, take: &crate::capture::Take, settings: Settings, clears: u32) {
    let wanted = || s.clear_req.load(Ordering::Acquire) == clears;
    let cancelled = || *s.status.lock() = "cleared".into();
    s.progress.store(0.0, Ordering::Relaxed);
    *s.status.lock() = format!("analysing {:.1} s…", take.seconds());
    let t0 = std::time::Instant::now();
    let result = Transcriber::new().and_then(|t| {
        t.transcribe(&take.samples, take.sr, &settings, |f| {
            s.progress.store(f, Ordering::Relaxed);
            wanted()
        })
    });
    let analysis = match result {
        Ok(Some(a)) if wanted() => a,
        Ok(_) => return cancelled(),
        Err(e) => {
            slog!("analysis failed: {e}");
            *s.status.lock() = format!("analysis failed: {e}");
            return;
        }
    };
    let mut notes = analysis.notes;
    for n in &mut notes {
        n.start += take.song_start;
        n.end += take.song_start;
    }
    let mut rec = Record {
        settings,
        take_start: take.song_start,
        duration: analysis.seconds,
        tempo: take.tempo,
        notes,
        midi_path: None,
        json_path: None,
    };
    export_record(s, &mut rec);
    let n = rec.notes.len();
    let set = Arc::new(NoteSet::from_notes(&rec.notes));
    let msg = match &rec.midi_path {
        Some(p) => format!("{n} notes in {:.1} s, saved {}", t0.elapsed().as_secs_f64(), p.display()),
        None => format!("{n} notes in {:.1} s (export failed)", t0.elapsed().as_secs_f64()),
    };
    if !s.publish_if(wanted, Some(Arc::new(rec)), set) {
        return cancelled();
    }
    *s.status.lock() = msg;
    ANALYSES_COMPLETED.fetch_add(1, Ordering::SeqCst);
}

fn export_record(s: &Inner, rec: &mut Record) {
    let dir = s.out_dir.clone();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let track = s.scope.track.lock().0.clone();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let mid = export::next_path(&dir, &track, now);
    if std::fs::write(&mid, superduper_transcribe::midi::write_smf(&rec.notes, rec.tempo)).is_ok() {
        rec.midi_path = Some(mid.clone());
    }
    let json = mid.with_extension("json");
    if std::fs::write(&json, serde_json::to_vec_pretty(&rec.to_json()).unwrap_or_default()).is_ok() {
        rec.json_path = Some(json);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Take;

    fn tone(song_start: f64) -> Take {
        let samples = (0..96_000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5).collect();
        Take { song_start, sr: 48_000, tempo: 120.0, samples }
    }

    /// Clear while an analysis runs: its notes must not come back when it finishes, and an
    /// Analyse asked for after the Clear must still run.
    #[test]
    fn clear_during_an_analysis_sticks() {
        let out_dir = std::env::temp_dir().join(format!("sdsp-a2m-clear-{}", std::process::id()));
        let mut inner = crate::PluginShared::new().inner;
        Arc::get_mut(&mut inner).expect("no other handle yet").out_dir = out_dir.clone();
        let mut w = Worker::default();
        let wait = |s: &Inner| {
            let t0 = std::time::Instant::now();
            while s.analysing.load(Ordering::Acquire) {
                assert!(t0.elapsed().as_secs() < 120, "the analysis never ended");
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };

        w.rec.takes = vec![tone(10.0)];
        crate::request_analyse(&inner);
        w.step(&inner);
        assert!(inner.analysing.load(Ordering::Acquire), "the analysis must be running for this test to mean anything");
        crate::request_clear(&inner);
        w.step(&inner);
        wait(&inner);
        assert!(inner.record.lock().is_none(), "the cleared notes came back");
        assert_eq!(inner.note_count.load(Ordering::Relaxed), 0);
        assert!(inner.pending.lock().as_ref().is_some_and(|set| set.ev.is_empty()), "the player got the cleared notes");

        // cleared again mid-analysis, then new audio and a new request while the old one winds down
        w.rec.takes = vec![tone(10.0)];
        crate::request_analyse(&inner);
        w.step(&inner);
        crate::request_clear(&inner);
        w.step(&inner);
        w.rec.takes = vec![tone(50.0)];
        crate::request_analyse(&inner);
        let t0 = std::time::Instant::now();
        while inner.record.lock().is_none() && t0.elapsed().as_secs() < 120 {
            w.step(&inner);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(inner.record.lock().as_ref().map(|r| r.take_start), Some(50.0));
        let _ = std::fs::remove_dir_all(&out_dir);
    }
}
