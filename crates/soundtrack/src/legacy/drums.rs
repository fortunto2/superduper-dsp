//! Port of the pure half of sdsp-score `drums.py`: drum hits per phrase and
//! the 808 sub notes. The sample rendering stays in Python (see Next).

use super::arrange::{Score, SEED_DRUMS};
use super::music::{Ctx, Phrase};
use super::pyrand::{round4, round_int, PyRandom};

const GROOVES: [(&[f64], &[f64]); 3] = [
    (&[0.0, 2.5], &[1.0, 3.0]),
    (&[0.0, 0.75, 2.5], &[1.0, 3.0]),
    (&[0.0, 2.0, 2.75], &[3.0]),
];
const TALK_TEX: [&str; 3] = ["bed", "halo", "drone"];

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub t: f64,
    pub part: String,
    pub vel: i64,
}

fn swing(off: f64, step: f64, amount: f64) -> f64 {
    let k = round_int(off / step);
    off + if k.rem_euclid(2) == 1 {
        amount * step
    } else {
        0.0
    }
}

pub fn phrase_hits(
    cx: &Ctx,
    ph: &Phrase,
    nxt: Option<&Phrase>,
    rng: &mut PyRandom,
) -> Vec<(f64, String, i64)> {
    let st = &cx.theme(ph).style;
    if !st.flag("drums", true) {
        return vec![];
    }
    let (tex, var, beat) = (ph.texture.as_str(), ph.var, ph.beat);
    let gain = ph.intensity * st.num("energy", 1.0);
    let mut out: Vec<(f64, String, i64)> = vec![];
    let hit =
        |out: &mut Vec<(f64, String, i64)>, t: f64, part: &str, v: f64, rng: &mut PyRandom| {
            if ph.start - 1e-6 <= t && t < ph.end - 0.02 {
                let x = v * gain + rng.uniform(-5.0, 5.0);
                out.push((round4(t), part.to_string(), 1f64.max(127f64.min(x)) as i64));
            }
        };
    let mut bars = vec![];
    let mut t = ph.start;
    while t < ph.end - 0.05 {
        bars.push(t);
        t += ph.bar();
    }
    if ph.drums == "none" {
        return out;
    }
    if TALK_TEX.contains(&tex) || ph.drums == "soft" {
        if var % 2 == 0 || ph.drums == "soft" {
            for (i, b) in bars.iter().enumerate() {
                if i % 2 == 0 {
                    hit(&mut out, *b, "soft", 40.0, rng);
                }
            }
        }
        return out;
    }
    if tex == "card" {
        hit(&mut out, ph.start, "crash", 70.0, rng);
        let n = 4.max(((ph.end - ph.start) / (beat / 4.0)) as i64);
        for i in 0..n {
            hit(
                &mut out,
                ph.start + beat + i as f64 * beat / 4.0,
                "tom",
                40.0 + 50.0 * i as f64 / n as f64,
                rng,
            );
        }
        return out;
    }
    if tex == "rest" {
        return out;
    }
    let double = st.text("feel", "double") == "double";
    let mut hstep = if double { 0.25 } else { 0.5 };
    let swing_amt = st.num("swing", 0.12);
    let (mut kicks, mut backs) = (
        GROOVES[(var % 3) as usize].0.to_vec(),
        GROOVES[(var % 3) as usize].1.to_vec(),
    );
    let half = tex == "motif_aug" || ph.drums == "half";
    if half {
        kicks = vec![0.0];
        backs = vec![2.0];
        hstep = 1.0;
    }
    let light = tex == "ostinato" || ph.drums == "light";
    if ph.drums == "full" && ph.start <= cx.sections[ph.section].start + 1e-6 {
        hit(&mut out, ph.start, "crash", 74.0, rng);
    }
    for (i, &b) in bars.iter().enumerate() {
        let ks: &[f64] = if light {
            &kicks[..kicks.len().min(2)]
        } else {
            &kicks
        };
        for &k in ks {
            hit(
                &mut out,
                b + k * beat,
                "kick",
                if k == 0.0 { 96.0 } else { 78.0 },
                rng,
            );
        }
        for &k in &backs {
            hit(
                &mut out,
                b + k * beat,
                if (var + i as i64) % 3 != 0 {
                    "rim"
                } else {
                    "clap"
                },
                74.0,
                rng,
            );
        }
        if i == 0 && var % 2 == 0 && !half {
            continue;
        }
        let mut off = 0.0;
        while off < 4.0 - 1e-6 {
            if !(light && off % 1.0 == 0.0) {
                let v = if off % 1.0 == 0.0 {
                    66.0
                } else if off % 0.5 == 0.0 {
                    52.0
                } else {
                    40.0
                };
                hit(
                    &mut out,
                    b + swing(off, hstep, swing_amt) * beat,
                    "hat",
                    v,
                    rng,
                );
            }
            off += hstep;
        }
        if var % 3 == 1 && i % 2 == 1 {
            hit(&mut out, b + 3.5 * beat, "open", 50.0, rng);
        }
    }
    let into_chorus = !ph.drums.is_empty()
        && nxt.is_some_and(|n| n.section != ph.section && cx.sections[n.section].kind == "chorus");
    if let Some(n) = nxt {
        if (n.texture == "card" || cx.theme_idx(n) != cx.theme_idx(ph) || into_chorus)
            && !bars.is_empty()
        {
            let last = bars[bars.len() - 1];
            out.retain(|h| h.0 < last + 2.0 * beat);
            for j in 0..8 {
                hit(
                    &mut out,
                    last + 2.0 * beat + j as f64 * beat / 4.0,
                    "tom",
                    45.0 + 6.0 * j as f64,
                    rng,
                );
            }
        }
    }
    out
}

/// 808 sub on every kick: the chord root in the first octave, until the next kick.
pub fn sub_notes(cx: &Ctx, hits: &[Hit], phrases: &[Phrase]) -> Vec<(f64, f64, i64, i64)> {
    let mut kicks: Vec<(f64, i64)> = hits
        .iter()
        .filter(|h| matches!(h.part.rsplit(':').next(), Some("kick" | "soft")))
        .map(|h| (h.t, h.vel))
        .collect();
    kicks.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let _ = cx;
    let mut out = vec![];
    for (i, &(t, v)) in kicks.iter().enumerate() {
        let Some(ph) = phrases.iter().find(|p| p.start - 1e-6 <= t && t < p.end) else {
            continue;
        };
        if ph.changes.is_empty() {
            continue;
        }
        let mut root = ph.changes[0].1 .0;
        for (tc, (r, _)) in &ph.changes {
            if *tc <= t + 1e-6 {
                root = *r;
            }
        }
        let nxt = if i + 1 < kicks.len() {
            kicks[i + 1].0
        } else {
            t + 2.2
        };
        out.push((t, 2.2f64.min(nxt - t), 24 + root.rem_euclid(12), v));
    }
    out
}

pub fn drum_score(
    score: &Score,
    seed: Option<u64>,
    holes: &[(f64, f64)],
) -> (Vec<Hit>, Vec<(f64, f64, i64, i64)>) {
    let cx = score.ctx();
    let mut rng = PyRandom::new(seed.unwrap_or(SEED_DRUMS));
    let mut hits: Vec<Hit> = vec![];
    for (i, ph) in score.phrases.iter().enumerate() {
        let kit = cx.theme(ph).style.text("kit", "cassette");
        for (t, part, v) in phrase_hits(&cx, ph, score.phrases.get(i + 1), &mut rng) {
            hits.push(Hit {
                t,
                part: format!("{kit}:{part}"),
                vel: v,
            });
        }
    }
    hits.retain(|h| !holes.iter().any(|(lo, hi)| lo - 0.05 <= h.t && h.t < *hi));
    hits.sort_by(|a, b| {
        a.t.total_cmp(&b.t)
            .then(a.part.cmp(&b.part))
            .then(a.vel.cmp(&b.vel))
    });
    let mut subs = vec![];
    for (t, d, m, v) in sub_notes(&cx, &hits, &score.phrases) {
        let edge = holes
            .iter()
            .filter(|(lo, _)| *lo > t)
            .map(|x| x.0)
            .fold(t + d, f64::min);
        subs.push((t, d.min(edge - t), m, v));
    }
    (hits, subs)
}
