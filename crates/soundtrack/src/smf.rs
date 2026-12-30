//! Standard MIDI files, no dependencies: write sdsp-score's `score.mid`
//! layout (type 1, 480 PPQ, tempo track first, a track per part, GM drums on
//! channel 10), read them back, and import a plain MIDI file into patterns by
//! finding repeated 1–4 bar windows.

use std::collections::BTreeMap;

use crate::model::{Arrangement, Clip, Origin, PNote, Pattern, RNote, Section};
use crate::tempo::TempoMap;
use crate::theory::Key;

pub const PPQ: u32 = 480;
pub const DRUM_CH: u8 = 9;

fn vlq(mut n: u32) -> Vec<u8> {
    let mut out = vec![(n & 0x7f) as u8];
    n >>= 7;
    while n > 0 {
        out.push(((n & 0x7f) | 0x80) as u8);
        n >>= 7;
    }
    out.reverse();
    out
}

fn meta(typ: u8, data: &[u8]) -> Vec<u8> {
    let mut v = vec![0xff, typ];
    v.extend(vlq(data.len() as u32));
    v.extend_from_slice(data);
    v
}

/// (tick, order, message): order puts note-offs before note-ons at one tick.
pub type Ev = (u64, u8, Vec<u8>);

pub fn track(mut events: Vec<Ev>) -> Vec<u8> {
    events.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
    let mut body = vec![];
    let mut last = 0;
    for (tick, _, msg) in events {
        body.extend(vlq((tick - last) as u32));
        body.extend(msg);
        last = tick;
    }
    body.extend([0x00, 0xff, 0x2f, 0x00]);
    let mut out = b"MTrk".to_vec();
    out.extend((body.len() as u32).to_be_bytes());
    out.extend(body);
    out
}

pub fn file(tracks: Vec<Vec<u8>>) -> Vec<u8> {
    let mut out = b"MThd".to_vec();
    out.extend(6u32.to_be_bytes());
    out.extend(1u16.to_be_bytes());
    out.extend((tracks.len() as u16).to_be_bytes());
    out.extend((PPQ as u16).to_be_bytes());
    for t in tracks {
        out.extend(t);
    }
    out
}

pub fn tempo_event(tick: u64, bpm: f64) -> Ev {
    let us = (60e6 / bpm).round() as u32;
    (tick, 1, meta(0x51, &us.to_be_bytes()[1..]))
}

pub fn name_event(name: &str) -> Ev {
    (0, 0, meta(0x03, name.as_bytes()))
}

pub fn gm_program(layer: &str) -> u8 {
    match layer {
        "melody" | "lead" | "thread" | "accent" => 73,
        "ostinato" => 108,
        "arp" => 46,
        "harmony" | "pad" => 89,
        "bass" | "sub808" => 38,
        _ => 0,
    }
}

/// Tempo track of an arrangement: one event per tempo point; a ramp is
/// written as one event per beat holding that beat's mean tempo, so every
/// beat lands where the map puts it.
pub fn tempo_track(tm: &TempoMap, length_beats: f64) -> Vec<u8> {
    let mut ev = vec![name_event("tempo")];
    let mut sig_ev = vec![];
    for (bar, (n, d)) in tm.sigs() {
        let tick = (tm.bar_to_beats(bar) * PPQ as f64).round() as u64;
        sig_ev.push((
            tick,
            0,
            meta(0x58, &[n as u8, d.trailing_zeros() as u8, 24, 8]),
        ));
    }
    ev.extend(sig_ev);
    let pts: Vec<(f64, f64, bool)> = tm
        .points
        .iter()
        .map(|p| {
            (
                tm.point_beats(p),
                p.bpm,
                p.shape != crate::tempo::Shape::Step,
            )
        })
        .collect();
    for (i, (qn, bpm, ramp)) in pts.iter().enumerate() {
        let next = pts.get(i + 1).map(|p| p.0).unwrap_or(length_beats);
        if *ramp && next > *qn {
            let mut b = *qn;
            while b < next - 1e-9 {
                let e = (b + 1.0).min(next);
                let mean = 60.0 * (e - b) / (tm.beats_to_secs(e) - tm.beats_to_secs(b));
                ev.push(tempo_event((b * PPQ as f64).round() as u64, mean));
                b = e;
            }
        } else {
            ev.push(tempo_event((qn * PPQ as f64).round() as u64, *bpm));
        }
    }
    track(ev)
}

/// score.mid of an arrangement: a track per layer, drums on channel 10.
pub fn arrangement_midi(arr: &Arrangement, notes: &[RNote]) -> Vec<u8> {
    let mut by: BTreeMap<&str, Vec<&RNote>> = BTreeMap::new();
    for n in notes {
        by.entry(n.layer.as_str()).or_default().push(n);
    }
    let mut tracks = vec![tempo_track(&arr.tempo, arr.length_beats())];
    let mut ch = 0u8;
    for (layer, ns) in by {
        let c = if layer == "drums" {
            DRUM_CH
        } else {
            if ch == DRUM_CH {
                ch += 1;
            }
            let c = ch % 16;
            ch += 1;
            c
        };
        let mut ev = vec![name_event(layer)];
        if c != DRUM_CH {
            ev.push((0, 0, vec![0xc0 | c, gm_program(layer)]));
        }
        for n in ns {
            let a = (n.beat * PPQ as f64).round() as u64;
            let b = ((n.beat + n.dur) * PPQ as f64).round().max(a as f64 + 1.0) as u64;
            ev.push((
                a,
                2,
                vec![0x90 | c, (n.pitch.clamp(0, 127)) as u8, n.vel.clamp(1, 127)],
            ));
            ev.push((b, 1, vec![0x80 | c, (n.pitch.clamp(0, 127)) as u8, 0]));
        }
        tracks.push(track(ev));
    }
    file(tracks)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MTrack {
    pub name: String,
    pub channels: Vec<u8>,
    /// (tick on, tick off, pitch, vel)
    pub notes: Vec<(u64, u64, u8, u8)>,
    pub tempi: Vec<(u64, f64)>,
}

fn rvlq(d: &[u8], p: &mut usize) -> Option<u32> {
    let mut n = 0u32;
    loop {
        let b = *d.get(*p)?;
        *p += 1;
        n = (n << 7) | (b & 0x7f) as u32;
        if b & 0x80 == 0 {
            return Some(n);
        }
    }
}

/// Read every track: names, channels, notes with their off ticks, tempi.
pub fn read(data: &[u8]) -> anyhow::Result<(u16, Vec<MTrack>)> {
    if data.len() < 14 || &data[..4] != b"MThd" {
        anyhow::bail!("not a MIDI file");
    }
    let hlen = u32::from_be_bytes(data[4..8].try_into()?) as usize;
    let ntrk = u16::from_be_bytes(data[10..12].try_into()?);
    let div = u16::from_be_bytes(data[12..14].try_into()?);
    let mut pos = 8 + hlen;
    let mut out = vec![];
    for n in 0..ntrk {
        if data.len() < pos + 8 {
            anyhow::bail!("the file declares {ntrk} tracks and ends after {n}");
        }
        let ln = u32::from_be_bytes(data[pos + 4..pos + 8].try_into()?) as usize;
        let end = pos + 8 + ln;
        // Everything below reads this one track; a file cut short ends in an error, not a panic.
        let truncated = || anyhow::anyhow!("truncated");
        let data = data.get(..end).ok_or_else(truncated)?;
        let mut p = pos + 8;
        let (mut tick, mut status) = (0u64, 0u8);
        let mut tr = MTrack::default();
        let mut on: BTreeMap<(u8, u8), Vec<(u64, u8)>> = BTreeMap::new();
        while p < end {
            tick += rvlq(data, &mut p).ok_or_else(truncated)? as u64;
            let b = *data.get(p).ok_or_else(truncated)?;
            if b == 0xff {
                let typ = *data.get(p + 1).ok_or_else(truncated)?;
                p += 2;
                let l = rvlq(data, &mut p).ok_or_else(truncated)? as usize;
                let body = data.get(p..p + l).ok_or_else(truncated)?;
                match typ {
                    0x03 => tr.name = String::from_utf8_lossy(body).into(),
                    0x51 if l == 3 => tr.tempi.push((
                        tick,
                        60e6 / u32::from_be_bytes([0, body[0], body[1], body[2]]) as f64,
                    )),
                    _ => {}
                }
                p += l;
                continue;
            }
            if b == 0xf0 || b == 0xf7 {
                p += 1;
                let l = rvlq(data, &mut p).ok_or_else(truncated)? as usize;
                p += l;
                continue;
            }
            if b & 0x80 != 0 {
                status = b;
                p += 1;
            }
            let hi = status & 0xf0;
            let one = hi == 0xc0 || hi == 0xd0;
            let a = *data.get(p).ok_or_else(truncated)?;
            let c = if one { 0 } else { *data.get(p + 1).ok_or_else(truncated)? };
            p += if one { 1 } else { 2 };
            let chn = status & 0x0f;
            if hi == 0x90 && c > 0 {
                if !tr.channels.contains(&chn) {
                    tr.channels.push(chn);
                }
                on.entry((chn, a)).or_default().push((tick, c));
            } else if hi == 0x80 || hi == 0x90 {
                if let Some(v) = on.get_mut(&(chn, a)) {
                    if !v.is_empty() {
                        let (t0, vel) = v.remove(0);
                        tr.notes.push((t0, tick, a, vel));
                    }
                }
            }
        }
        tr.notes.sort();
        out.push(tr);
        pos = end;
    }
    Ok((div, out))
}

/// Import a plain MIDI file: per track, cut the bars into the window size
/// (1–4 bars) that covers most of the track with repeats; every distinct
/// window becomes a pattern, each run of a window a clip with its repeats.
pub fn import(data: &[u8], key: &Key, title: &str) -> anyhow::Result<Arrangement> {
    let (div, tracks) = read(data)?;
    let div = div.max(1) as f64;
    let bpm = tracks
        .iter()
        .flat_map(|t| t.tempi.first())
        .map(|x| x.1)
        .next()
        .unwrap_or(120.0);
    let mut arr = Arrangement::new(title, key.clone(), bpm);
    let bar_ticks = div * 4.0;
    let mut lanes: Vec<(String, Vec<Clip>, u32)> = vec![];
    for (ti, tr) in tracks.iter().enumerate() {
        if tr.notes.is_empty() {
            continue;
        }
        let drums = tr.channels.contains(&DRUM_CH);
        let layer = if drums {
            "drums".to_string()
        } else if tr.name.is_empty() {
            format!("track{ti}")
        } else {
            tr.name.clone()
        };
        let last = tr.notes.iter().map(|n| n.1).max().unwrap_or(0) as f64;
        let nbars = ((last / bar_ticks) - 1e-9).ceil().max(1.0) as u32;
        let tonic = crate::model::layer_base(&layer) + key.pc();
        let to_note = |n: &(u64, u64, u8, u8), origin_tick: f64| -> PNote {
            let beat = (n.0 as f64 - origin_tick) / div;
            let dur = (n.1 - n.0) as f64 / div;
            if drums {
                PNote {
                    beat,
                    dur,
                    deg: 0,
                    acc: 0,
                    vel: n.3,
                    gm: Some(n.2),
                }
            } else {
                let (deg, acc) = key.to_degree(n.2 as i32 - tonic);
                PNote {
                    beat,
                    dur,
                    deg,
                    acc,
                    vel: n.3,
                    gm: None,
                }
            }
        };
        let window = |b0: u32, w: u32| -> Vec<(i64, i64, u8, u8)> {
            let (a, b) = (b0 as f64 * bar_ticks, (b0 + w) as f64 * bar_ticks);
            tr.notes
                .iter()
                .filter(|n| (n.0 as f64) >= a && (n.0 as f64) < b)
                .map(|n| ((n.0 as f64 - a) as i64, (n.1 - n.0) as i64, n.2, n.3))
                .collect()
        };
        let mut clips = vec![];
        let mut seen: Vec<(Vec<(i64, i64, u8, u8)>, String)> = vec![];
        let mut b = 0;
        while b < nbars {
            let mut best = (1u32, 1u32);
            for w in 1..=4u32 {
                if b + w > nbars {
                    break;
                }
                let first = window(b, w);
                let mut r = 1;
                while b + (r + 1) * w <= nbars && window(b + r * w, w) == first {
                    r += 1;
                }
                if r * w > best.0 * best.1 {
                    best = (w, r);
                }
            }
            let (w, r) = best;
            let fp = window(b, w);
            let id = match seen.iter().find(|(f, _)| *f == fp) {
                Some((_, id)) => id.clone(),
                None => {
                    let id = format!("{layer}-{}", seen.len() + 1);
                    let mut p = Pattern::new(
                        &id,
                        if drums { "drums" } else { "melody" },
                        w,
                        Origin::MidiImport,
                    );
                    p.layer = if drums { "drums".into() } else { layer.clone() };
                    let a = b as f64 * bar_ticks;
                    p.notes = tr
                        .notes
                        .iter()
                        .filter(|n| (n.0 as f64) >= a && (n.0 as f64) < a + w as f64 * bar_ticks)
                        .map(|n| to_note(n, a))
                        .collect();
                    arr.patterns.insert(id.clone(), p);
                    seen.push((fp, id.clone()));
                    id
                }
            };
            let mut c = Clip::of(&id, r);
            c.at = b as f64 * 4.0;
            clips.push(c);
            b += w * r;
        }
        lanes.push((layer, clips, nbars));
    }
    let bars = lanes.iter().map(|l| l.2).max().unwrap_or(1);
    let mut s = Section {
        id: "imported".into(),
        role: "verse".into(),
        bars,
        energy: 0.6,
        energy_label: String::new(),
        key: None,
        lanes: BTreeMap::new(),
        reaper: None,
        extra: Default::default(),
    };
    for (layer, clips, _) in lanes {
        s.lanes.insert(layer, clips);
    }
    arr.sections.push(s);
    arr.refresh_labels();
    Ok(arr)
}

#[cfg(test)]
mod broken_files {
    #[test]
    fn a_cut_or_lying_file_is_an_error_and_never_a_panic() {
        let track: &[u8] = &[
            0, 0xff, 3, 2, b'h', b'i', // name
            0, 0xff, 0x51, 3, 7, 0xa1, 0x20, // tempo
            0, 0xf0, 2, 1, 0xf7, // sysex
            0, 0xc0, 5, 0, 0x90, 60, 100, 96, 60, 0, // program, note on, running status off
            0, 0xff, 0x2f, 0,
        ];
        let file = |body: &[u8]| {
            let mut f = b"MThd\0\0\0\x06\0\x01\0\x01\0\x60MTrk".to_vec();
            f.extend((body.len() as u32).to_be_bytes());
            f.extend(body);
            f
        };
        let whole = file(track);
        assert_eq!(super::read(&whole).unwrap().1[0].notes, vec![(0, 96, 60, 100)]);
        // The file cut anywhere, and the track cut anywhere with its length made to agree.
        for n in 0..whole.len() { let _ = super::read(&whole[..n]); }
        for n in 0..track.len() { let _ = super::read(&file(&track[..n])); }
        assert!(super::read(&whole[..whole.len() - 1]).is_err());
        let mut two_declared = whole.clone();
        two_declared[11] = 2;
        assert!(super::read(&two_declared).is_err());
        assert!(super::read(&file(&[0])).is_err());
        assert!(super::read(&file(&[0, 0xff, 0x51, 3, 7])).is_err());
    }
}
