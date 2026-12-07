//! Textures: the layers a style adds over harmony, bass and melody, each read
//! from the chords only (so editing the harmony re-derives them).
//!
//! - `accomp`: the left hand of a piano: broken chords (Alberti 1-5-3-5) in eighths;
//! - `arp`: the chord climbing in sixteenths over two octaves;
//! - `counter`: a slow line on the chord's third and fifth, moving against the melody;
//! - `drone`: the tonic and fifth held through every bar;
//! - `acid`: a sixteenth ostinato bass with octave jumps (techno);
//! - `stab`: the chord on the offbeats, short.
//!
//! A style says which textures play at which energy (`[textures]`), so the
//! problem is thin and the reveal is full by construction.

use crate::generate::{chord_at, snap_to_chord_pub as snap};
use crate::model::{Origin, PNote, Pattern};
use crate::theory::{parse_roman, Key};

pub const KINDS: [&str; 6] = ["accomp", "arp", "counter", "drone", "acid", "stab"];

/// The chord's tones as scale degrees (root, third, fifth, bass), spelled for `key`.
fn tones(h: &Pattern, beat: f64, key: &Key) -> Vec<(i32, i32)> {
    let Some(ch) = chord_at(h, beat) else {
        return vec![(1, 0), (3, 0), (5, 0), (1, 0)];
    };
    let r = parse_roman(&ch.degree).ok();
    let root = r.as_ref().map(|r| r.degree).unwrap_or(1);
    let mut t: Vec<(i32, i32)> = [root, root + 2, root + 4]
        .iter()
        .map(|d| snap(*d, ch, key))
        .collect();
    // tone 3: the bass (a slash chord's bass, else the root), at or below the root
    let (bd, ba) = r.map(|r| r.bass_degree()).unwrap_or((1, 0));
    t.push((if bd > root { bd - 7 } else { bd }, ba));
    t
}

fn note(beat: f64, dur: f64, (deg, acc): (i32, i32), vel: u8) -> PNote {
    PNote {
        beat,
        dur,
        deg,
        acc,
        vel,
        gm: None,
    }
}

/// One texture pattern over the harmony `h`. `None` for an unknown kind.
pub fn texture(kind: &str, id: &str, h: &Pattern, key: &Key, energy: f64) -> Option<Pattern> {
    texture_with(kind, id, h, key, energy, None)
}

/// As [`texture`], or the style's fixed figure for this kind when it has one:
/// `[[beat, tone, octave]]` per bar, each tone taken from the chord in force.
pub fn texture_with(
    kind: &str,
    id: &str,
    h: &Pattern,
    key: &Key,
    energy: f64,
    figure: Option<&[[f64; 3]]>,
) -> Option<Pattern> {
    let mut p = Pattern::new(id, kind, h.bars, Origin::Generated);
    p.over = Some(h.id.clone());
    let lift = |v: f64| (v + 24.0 * energy).round().min(120.0) as u8;
    if let Some(fig) = figure.filter(|f| !f.is_empty()) {
        for bar in 0..h.bars {
            let b0 = bar as f64 * 4.0;
            for (i, [beat, tone, oct]) in fig.iter().enumerate() {
                // a chord in the figure is rows on one beat: each lasts to the next beat
                let next = fig[i + 1..]
                    .iter()
                    .map(|n| n[0])
                    .find(|n| *n > *beat)
                    .unwrap_or(4.0);
                let t = tones(h, b0 + beat, key);
                let (d, a) = t[(*tone as usize).min(3)];
                let v = if beat.fract() == 0.0 {
                    lift(70.0)
                } else {
                    lift(56.0)
                };
                p.notes.push(note(
                    b0 + beat,
                    (next - beat) * 0.9,
                    (d + 7 * *oct as i32, a),
                    v,
                ));
            }
        }
        return Some(p);
    }
    for bar in 0..h.bars {
        let b0 = bar as f64 * 4.0;
        match kind {
            "accomp" => {
                for half in [0.0, 2.0] {
                    let t = tones(h, b0 + half, key);
                    let (r, th, fi) = (t[0], t[1], t[2]);
                    for (k, tone) in [r, (fi.0, fi.1), th, (fi.0, fi.1)].iter().enumerate() {
                        let v = if k == 0 { lift(70.0) } else { lift(54.0) };
                        p.notes
                            .push(note(b0 + half + k as f64 * 0.5, 0.5, *tone, v));
                    }
                }
            }
            "arp" => {
                for k in 0..16 {
                    let t = tones(h, b0 + k as f64 * 0.25, key);
                    let (d, a) = t[k % 3];
                    let up = 7 * ((k / 3) % 2) as i32;
                    p.notes.push(note(
                        b0 + k as f64 * 0.25,
                        0.22,
                        (d + up, a),
                        lift(if k % 4 == 0 { 70.0 } else { 52.0 }),
                    ));
                }
            }
            "counter" => {
                for half in [0.0, 2.0] {
                    let t = tones(h, b0 + half, key);
                    // third on the first half of the bar, fifth on the second: a line that moves
                    let tone = if half == 0.0 { t[1] } else { t[2] };
                    p.notes.push(note(b0 + half, 1.9, tone, lift(58.0)));
                }
            }
            "drone" => {
                p.notes.push(note(b0, 4.0, (1, 0), lift(50.0)));
                p.notes.push(note(b0, 4.0, (5, 0), lift(44.0)));
            }
            "acid" => {
                let t = tones(h, b0, key);
                let root = t[0];
                // root, root, octave, root | flat-ish third, root, fifth, octave …
                let shape: [(i32, i32); 16] = [
                    (0, 0),
                    (0, 0),
                    (7, 0),
                    (0, 0),
                    (2, 0),
                    (0, 0),
                    (4, 0),
                    (7, 0),
                    (0, 0),
                    (0, 0),
                    (7, 0),
                    (4, 0),
                    (0, 0),
                    (2, 0),
                    (7, 0),
                    (0, 0),
                ];
                for (k, (step, _)) in shape.iter().enumerate() {
                    let accent = matches!(k, 0 | 3 | 6 | 10 | 14);
                    p.notes.push(note(
                        b0 + k as f64 * 0.25,
                        if accent { 0.2 } else { 0.12 },
                        (root.0 + step, root.1),
                        if accent { 112 } else { 78 },
                    ));
                }
            }
            "stab" => {
                for off in [0.5, 1.5, 2.5, 3.5] {
                    for tone in tones(h, b0 + off, key) {
                        p.notes.push(note(b0 + off, 0.18, tone, lift(72.0)));
                    }
                }
            }
            _ => return None,
        }
    }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ChordEv;

    #[test]
    fn a_figure_from_the_style_replaces_the_generated_arp() {
        let mut h = Pattern::new("h", "harmony", 1, Origin::Generated);
        h.chords.push(
            serde_json::from_value::<ChordEv>(
                serde_json::json!({"beat": 0.0, "beats": 4.0, "degree": "I"}),
            )
            .unwrap(),
        );
        let key = Key::new("Ab", "major");
        let fig = [
            [0.0, 0.0, 0.0],
            [0.25, 2.0, -1.0],
            [0.5, 0.0, 0.0],
            [0.75, 2.0, -1.0],
        ];
        let p = texture_with("arp", "a", &h, &key, 0.5, Some(&fig)).unwrap();
        assert_eq!(p.notes.len(), 4);
        assert_eq!((p.notes[1].deg, p.notes[1].beat), (5 - 7, 0.25));
        assert!(
            texture_with("arp", "a", &h, &key, 0.5, None)
                .unwrap()
                .notes
                .len()
                == 16
        );
    }
}
