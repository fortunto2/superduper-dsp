//! The operations on grooves: realise, mix, euclid, layer, apply_feel.
//! Pure functions; randomness only from the seed.

use std::collections::BTreeMap;

use super::{Groove, Part};
use crate::generate::Rng;

/// A drum hit: position in quarter notes from the start, part, MIDI velocity.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub beat: f64,
    pub part: String,
    pub vel: u8,
}

fn unit(r: &mut Rng) -> f64 {
    (r.next() >> 11) as f64 / (1u64 << 53) as f64
}

/// The chance a step really plays at a density knob (0..1, 0.5 = the numbers
/// as written). Above 0.5 the threshold drops: more steps fire, and at 1.0
/// every step with any probability does. Below 0.5 the unlikely steps (ghost
/// notes, maybes) go first and the certain ones only under 0.2, so a thin
/// groove still keeps its backbone; at 0 nothing plays.
fn effective(p: f64, density: f64) -> f64 {
    if p <= 0.0 {
        return 0.0;
    }
    let s = (density.clamp(0.0, 1.0) - 0.5) * 2.0;
    if s >= 0.0 {
        (p + s).min(1.0)
    } else {
        let backbone = (density.clamp(0.0, 1.0) * 5.0).min(1.0);
        (p + s * (1.0 - p) * 2.0).max(0.0) * backbone
    }
}

/// `bars` bars of hits from a groove (which loops if shorter), deterministic
/// by `seed`. `density` 0..1: see [`effective`]. No fills.
pub fn realise(g: &Groove, bars: usize, seed: u64, density: f64) -> Vec<Hit> {
    realise_filled(g, bars, seed, density, 0)
}

/// As [`realise`], and every `fill_every`-th bar (0 = never) ends in a snare
/// roll over its last beat instead of what the groove plays there.
pub fn realise_filled(
    g: &Groove,
    bars: usize,
    seed: u64,
    density: f64,
    fill_every: usize,
) -> Vec<Hit> {
    let mut rng = Rng::new(seed, &g.id);
    let sb = g.step_beats();
    let per_beat = (g.steps as f64 / g.beats).round().max(1.0) as usize;
    let mut hits = vec![];
    for bar in 0..bars {
        let (gb, t0) = (bar % g.bars, bar as f64 * g.beats);
        let fill = fill_every > 0 && (bar + 1) % fill_every == 0;
        for (name, part) in &g.parts {
            for s in 0..g.steps {
                let i = gb * g.steps + s;
                // both draws happen for every step, so a density change keeps the
                // pattern of the steps that stay
                let (r, jitter) = (unit(&mut rng), unit(&mut rng));
                if fill && s + per_beat >= g.steps {
                    continue;
                }
                if r >= effective(part.p[i], density) {
                    continue;
                }
                let swing = if s % 2 == 1 { g.swing } else { 0.0 };
                let beat = (t0 + (s as f64 + part.t[i] + swing) * sb).max(0.0);
                hits.push(hit(beat, name, part.v[i] + (jitter - 0.5) * 0.06));
            }
        }
        if fill {
            for k in 0..per_beat {
                let s = g.steps - per_beat + k;
                if unit(&mut rng) < 0.85 {
                    let v = 0.55 + 0.45 * (k + 1) as f64 / per_beat as f64;
                    hits.push(hit(t0 + s as f64 * sb, "snare", v));
                }
            }
        }
    }
    hits.sort_by(|a, b| a.beat.total_cmp(&b.beat).then(a.part.cmp(&b.part)));
    hits
}

/// MIDI velocity of a groove velocity of 1.0: leaves headroom for a performance layer.
pub const VEL_MAX: f64 = 112.0;

fn hit(beat: f64, part: &str, v: f64) -> Hit {
    Hit {
        beat,
        part: part.to_string(),
        vel: (v * VEL_MAX).round().clamp(1.0, 127.0) as u8,
    }
}

fn gcd(a: usize, b: usize) -> usize {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}
fn lcm(a: usize, b: usize) -> usize {
    a / gcd(a, b) * b
}

/// The groove on another grid: `steps` per bar (a multiple of its own) and
/// `bars` (a multiple of its own, looped). Swing is baked into the offsets,
/// since the off-steps of the new grid are not the old ones.
fn regrid(g: &Groove, steps: usize, bars: usize) -> Groove {
    if steps == g.steps && bars == g.bars {
        return g.clone();
    }
    let f = steps / g.steps;
    let mut parts = BTreeMap::new();
    for (name, p) in &g.parts {
        let mut q = Part::silent(steps * bars);
        for j in 0..steps * bars {
            let (nb, s) = (j / steps, j % steps);
            if s % f != 0 {
                continue;
            }
            let (so, i) = (s / f, (nb % g.bars) * g.steps + s / f);
            q.p[j] = p.p[i];
            q.v[j] = p.v[i];
            let swing = if so % 2 == 1 { g.swing } else { 0.0 };
            q.t[j] = (p.t[i] + swing) * f as f64;
        }
        parts.insert(name.clone(), q);
    }
    Groove {
        steps,
        bars,
        swing: 0.0,
        parts,
        ..g.clone()
    }
}

/// Both grooves on the smallest grid that holds them, or why they cannot share one.
fn common(a: &Groove, b: &Groove) -> Result<(Groove, Groove), String> {
    if (a.beats - b.beats).abs() > 1e-9 {
        return Err(format!(
            "{} ({}) and {} ({}) have different meters",
            a.id, a.meter, b.id, b.meter
        ));
    }
    let (steps, bars) = (lcm(a.steps, b.steps), lcm(a.bars, b.bars));
    if steps > 96 || bars > 4 {
        return Err(format!(
            "{} and {} share no small grid ({} and {} steps)",
            a.id, b.id, a.steps, b.steps
        ));
    }
    Ok((regrid(a, steps, bars), regrid(b, steps, bars)))
}

/// Morph between two grooves: `t` 0 is `a`, 1 is `b`. Probabilities and
/// offsets blend linearly; a velocity follows whichever side is likelier to
/// play there. A part only one groove has fades in or out with `t`.
pub fn mix(a: &Groove, b: &Groove, t: f64) -> Result<Groove, String> {
    let t = t.clamp(0.0, 1.0);
    let (a2, b2) = common(a, b)?;
    let n = a2.len();
    let mut parts = BTreeMap::new();
    let names: std::collections::BTreeSet<&String> =
        a2.parts.keys().chain(b2.parts.keys()).collect();
    for name in names {
        let silent = Part::silent(n);
        let (pa, pb) = (
            a2.parts.get(name).unwrap_or(&silent),
            b2.parts.get(name).unwrap_or(&silent),
        );
        let mut q = Part::silent(n);
        for i in 0..n {
            let (wa, wb) = ((1.0 - t) * pa.p[i], t * pb.p[i]);
            q.p[i] = pa.p[i] * (1.0 - t) + pb.p[i] * t;
            let (vb, tb) = if wa + wb > 0.0 {
                (wb / (wa + wb), wb / (wa + wb))
            } else {
                (t, t)
            };
            q.v[i] = pa.v[i] * (1.0 - vb) + pb.v[i] * vb;
            q.t[i] = pa.t[i] * (1.0 - tb) + pb.t[i] * tb;
        }
        parts.insert(name.clone(), q);
    }
    let mut genre = a2.tags.genre.clone();
    for g in &b2.tags.genre {
        if !genre.contains(g) {
            genre.push(g.clone());
        }
    }
    let side = if t < 0.5 { &a2 } else { &b2 };
    Ok(Groove {
        id: format!("mix({},{},{t:.2})", a.id, b.id),
        name: format!("{} / {}", a.name, b.name),
        swing: a2.swing * (1.0 - t) + b2.swing * t,
        tags: super::Tags {
            genre,
            energy: side.tags.energy.clone(),
            feel: side.tags.feel.clone(),
        },
        source: "mix".into(),
        note: String::new(),
        parts,
        ..a2
    })
}

/// Take one part from `from` and put it into `base` (replacing its own).
pub fn with_part(base: &Groove, from: &Groove, part: &str) -> Result<Groove, String> {
    let (mut a, b) = common(base, from)?;
    let p = b
        .parts
        .get(part)
        .ok_or_else(|| format!("{} has no part «{part}»", from.id))?;
    a.parts.insert(part.to_string(), p.clone());
    a.id = format!("{}+{}:{part}", base.id, from.id);
    a.source = "mix".into();
    Ok(a)
}

/// Both grooves played together: parts only one has are kept; a part both have
/// takes the likelier hit (and its velocity and offset) at every step.
pub fn layer(a: &Groove, b: &Groove) -> Result<Groove, String> {
    let (mut a, b) = common(a, b)?;
    for (name, pb) in b.parts {
        match a.parts.get_mut(&name) {
            None => {
                a.parts.insert(name, pb);
            }
            Some(pa) => {
                for i in 0..pa.p.len() {
                    if pb.p[i] > pa.p[i] {
                        (pa.p[i], pa.v[i], pa.t[i]) = (pb.p[i], pb.v[i], pb.t[i]);
                    }
                }
            }
        }
    }
    a.id = format!("{}&{}", a.id, b.id);
    a.source = "mix".into();
    Ok(a)
}

/// Euclidean rhythm: `k` hits spread as evenly as possible over `n` steps,
/// shifted `rotate` steps later. `euclid(3, 8, 0)` is `x..x..x.`.
pub fn euclid(k: usize, n: usize, rotate: usize) -> Vec<bool> {
    if n == 0 {
        return vec![];
    }
    let k = k.min(n);
    (0..n)
        .map(|i| ((i + n - rotate % n) % n * k) % n < k)
        .collect()
}

/// A part of `steps` steps from a euclidean pattern (looped if `n` is shorter), certain hits at `vel`.
pub fn euclid_part(k: usize, n: usize, rotate: usize, steps: usize, vel: f64) -> Part {
    let e = euclid(k, n, rotate);
    let mut p = Part::silent(steps);
    for i in 0..steps {
        if !e.is_empty() && e[i % e.len()] {
            p.p[i] = 1.0;
            p.v[i] = vel;
        }
    }
    p
}

/// Groove quantize: put hits on `feel`'s step grid and give them its swing,
/// its microtiming (the part's own offset at that step, else the mean of the
/// parts that play there) and its accents (a hit's velocity scaled by how
/// strong the feel plays that step against its own average). A hit that is
/// not near a step (a fill's 1/32 roll) is left alone.
pub fn apply_feel(hits: &[Hit], feel: &Groove) -> Vec<Hit> {
    let sb = feel.step_beats();
    let mut out: Vec<Hit> = hits
        .iter()
        .map(|h| {
            let (bar, within) = ((h.beat / feel.beats).floor(), h.beat % feel.beats);
            let pos = within / sb;
            let s = pos.round();
            if (pos - s).abs() > 0.45 {
                return h.clone();
            }
            let (s, bar) = if s as usize >= feel.steps {
                (0, bar + 1.0)
            } else {
                (s as usize, bar)
            };
            let i = (bar as usize % feel.bars) * feel.steps + s;
            let (t, accent) = template(feel, &h.part, i);
            let swing = if s % 2 == 1 { feel.swing } else { 0.0 };
            let beat = (bar * feel.beats + (s as f64 + swing + t) * sb).max(0.0);
            let vel = (h.vel as f64 * accent).round().clamp(1.0, 127.0) as u8;
            Hit {
                beat,
                part: h.part.clone(),
                vel,
            }
        })
        .collect();
    out.sort_by(|a, b| a.beat.total_cmp(&b.beat).then(a.part.cmp(&b.part)));
    out
}

/// (offset in steps, velocity factor) the feel gives a part at step `i`.
fn template(feel: &Groove, part: &str, i: usize) -> (f64, f64) {
    if let Some(p) = feel.parts.get(part) {
        let on: Vec<f64> =
            p.p.iter()
                .zip(&p.v)
                .filter(|x| *x.0 > 0.0)
                .map(|x| *x.1)
                .collect();
        let mean = on.iter().sum::<f64>() / on.len().max(1) as f64;
        let accent = if p.p[i] > 0.0 && mean > 0.0 {
            p.v[i] / mean
        } else {
            1.0
        };
        return (p.t[i], accent.clamp(0.5, 1.4));
    }
    let here: Vec<&Part> = feel.parts.values().filter(|p| p.p[i] > 0.0).collect();
    if here.is_empty() {
        return (0.0, 1.0);
    }
    let t = here.iter().map(|p| p.t[i]).sum::<f64>() / here.len() as f64;
    (t, 1.0)
}
