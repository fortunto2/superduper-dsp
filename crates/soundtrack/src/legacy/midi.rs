//! Port of sdsp-score `midi.py`: score.mid in seconds through a step tempo map.

use super::arrange::Score;
use super::drums::Hit;
use super::music::role_of;
use super::pyrand::round_int;
use crate::smf::{self, Ev, DRUM_CH, PPQ};

pub struct SecTempo {
    secs: Vec<f64>,
    bpms: Vec<f64>,
    ticks: Vec<f64>,
}

impl SecTempo {
    pub fn new(changes: &[(f64, f64)]) -> Self {
        let mut m = SecTempo {
            secs: vec![],
            bpms: vec![],
            ticks: vec![],
        };
        let mut tick = 0.0;
        for &(t, bpm) in changes {
            if m.bpms.last().is_some_and(|b: &f64| (bpm - b).abs() < 1e-6) {
                continue;
            }
            if let (Some(s), Some(b)) = (m.secs.last(), m.bpms.last()) {
                tick += (t - s) * b / 60.0 * PPQ as f64;
            }
            m.secs.push(t);
            m.bpms.push(bpm);
            m.ticks.push(tick);
        }
        m
    }
    pub fn tick(&self, t: f64) -> i64 {
        let i = self.secs.iter().rposition(|s| *s <= t).unwrap_or(0);
        round_int(self.ticks[i] + (t - self.secs[i]) * self.bpms[i] / 60.0 * PPQ as f64)
    }
}

pub fn tempo_changes(score: &Score) -> Vec<(f64, f64)> {
    let mut ch = vec![(
        0.0,
        score
            .phrases
            .first()
            .map(|p| 60.0 / p.beat)
            .unwrap_or(120.0),
    )];
    ch.extend(score.phrases.iter().map(|p| (p.start, 60.0 / p.beat)));
    ch
}

fn gm_drum(part: &str) -> u8 {
    match part {
        "kick" => 36,
        "soft" => 35,
        "rim" => 38,
        "clap" => 39,
        "hat" => 42,
        "open" => 46,
        "tom" => 45,
        "crash" => 49,
        _ => 42,
    }
}

/// score.mid bytes and the track names in file order.
pub fn write(score: &Score, hits: &[Hit], subs: &[(f64, f64, i64, i64)]) -> (Vec<u8>, Vec<String>) {
    let tm = SecTempo::new(&tempo_changes(score));
    let mut tempo_ev: Vec<Ev> = vec![
        smf::name_event("tempo"),
        (0, 0, vec![0xff, 0x58, 4, 4, 2, 24, 8]),
    ];
    for (bpm, tk) in tm.bpms.iter().zip(&tm.ticks) {
        tempo_ev.push(smf::tempo_event(round_int(*tk) as u64, *bpm));
    }
    let mut tracks = vec![smf::track(tempo_ev)];
    let mut names = vec![];
    let mut parts: Vec<(String, Vec<(f64, f64, i64, i64)>)> = score
        .notes
        .iter()
        .filter(|(_, ns)| !ns.is_empty())
        .map(|(t, ns)| {
            (
                t.clone(),
                ns.iter().map(|n| (n.at, n.dur, n.pitch, n.vel)).collect(),
            )
        })
        .collect();
    if !subs.is_empty() {
        parts.push(("sub808".into(), subs.to_vec()));
    }
    let mut ch = 0u8;
    for (name, notes) in parts {
        if ch == DRUM_CH {
            ch += 1;
        }
        let c = ch % 16;
        ch += 1;
        let mut ev = vec![
            smf::name_event(&name),
            (0, 0, vec![0xc0 | c, smf::gm_program(role_of(&name))]),
        ];
        for (at, dur, p, v) in notes {
            let a = tm.tick(at);
            let b = (a + 1).max(tm.tick(at + dur));
            ev.push((
                a as u64,
                2,
                vec![0x90 | c, (p & 0x7f) as u8, v.clamp(1, 127) as u8],
            ));
            ev.push((b as u64, 1, vec![0x80 | c, (p & 0x7f) as u8, 0]));
        }
        tracks.push(smf::track(ev));
        names.push(name);
    }
    if !hits.is_empty() {
        let mut ev = vec![smf::name_event("drums")];
        for h in hits {
            let part = h.part.rsplit(':').next().unwrap_or("");
            let note = if part == "tom" {
                [45, 47, 48][((h.t * 8.0) as i64 % 3) as usize]
            } else {
                gm_drum(part)
            };
            let a = tm.tick(h.t) as u64;
            ev.push((a, 2, vec![0x90 | DRUM_CH, note, h.vel.clamp(1, 127) as u8]));
            ev.push((a + (PPQ / 8) as u64, 1, vec![0x80 | DRUM_CH, note, 0]));
        }
        tracks.push(smf::track(ev));
        names.push("drums".into());
    }
    (smf::file(tracks), names)
}
