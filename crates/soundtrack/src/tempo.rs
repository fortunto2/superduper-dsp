//! The tempo map: the only bridge between the two clocks.
//!
//! Music lives in beats (quarter notes, "qn") and bars; the film lives in
//! seconds. Every conversion goes through [`TempoMap::beats_to_secs`] /
//! [`TempoMap::secs_to_beats`]; nothing musical stores seconds.
//!
//! A point sits at `bar` + `beat` (quarter notes into the bar) and holds a
//! `bpm` until the next point: `step` keeps it, `linear` ramps the tempo
//! linearly in time to the next point's bpm (REAPER's linear tempo shape),
//! `curve` ramps it linearly in beats. `sig` changes the time signature from
//! that bar on. REAPER twin: `TEMPO` + the `TEMPOENVEX` PT lines.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Shape {
    #[default]
    Step,
    Linear,
    Curve,
}

fn is_zero(x: &f64) -> bool {
    *x == 0.0
}
fn is_step(s: &Shape) -> bool {
    *s == Shape::Step
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoPoint {
    pub bar: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub beat: f64,
    pub bpm: f64,
    #[serde(default, skip_serializing_if = "is_step")]
    pub shape: Shape,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sig: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TempoMap {
    pub points: Vec<TempoPoint>,
}

pub fn parse_sig(s: &str) -> Result<(u32, u32), String> {
    let (a, b) = s
        .split_once('/')
        .ok_or_else(|| format!("time signature «{s}» is not n/d"))?;
    let (n, d): (u32, u32) = (
        a.trim().parse().map_err(|_| format!("bad sig «{s}»"))?,
        b.trim().parse().map_err(|_| format!("bad sig «{s}»"))?,
    );
    if n == 0 || !matches!(d, 1 | 2 | 4 | 8 | 16 | 32) {
        return Err(format!("time signature «{s}» out of range"));
    }
    Ok((n, d))
}

/// Quarter notes in one bar of `sig`.
pub fn bar_qn(sig: (u32, u32)) -> f64 {
    sig.0 as f64 * 4.0 / sig.1 as f64
}

struct Seg {
    qn0: f64,
    t0: f64,
    bpm0: f64,
    bpm1: f64,
    qn1: f64,
    shape: Shape,
}

impl TempoMap {
    pub fn constant(bpm: f64) -> Self {
        TempoMap {
            points: vec![TempoPoint {
                bar: 0,
                beat: 0.0,
                bpm,
                shape: Shape::Step,
                sig: Some("4/4".into()),
            }],
        }
    }

    fn sorted(&mut self) {
        self.points.sort_by(|a, b| {
            (a.bar, a.beat)
                .partial_cmp(&(b.bar, b.beat))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }

    /// Signature changes as (bar, sig), first at bar 0.
    pub fn sigs(&self) -> Vec<(u32, (u32, u32))> {
        let mut out = vec![(0, (4, 4))];
        for p in &self.points {
            if let Some(s) = &p.sig {
                if let Ok(sig) = parse_sig(s) {
                    if out.last().is_some_and(|l| l.0 == p.bar) {
                        out.pop();
                    }
                    out.push((p.bar, sig));
                }
            }
        }
        out
    }

    pub fn sig_at_bar(&self, bar: u32) -> (u32, u32) {
        self.sigs()
            .iter()
            .rev()
            .find(|(b, _)| *b <= bar)
            .map(|x| x.1)
            .unwrap_or((4, 4))
    }

    /// Quarter notes from the start to the downbeat of `bar` (0-based).
    pub fn bar_to_beats(&self, bar: u32) -> f64 {
        let sigs = self.sigs();
        let mut qn = 0.0;
        for (i, (b0, sig)) in sigs.iter().enumerate() {
            let b1 = sigs.get(i + 1).map(|x| x.0).unwrap_or(u32::MAX);
            if bar <= *b0 {
                break;
            }
            qn += (bar.min(b1) - b0) as f64 * bar_qn(*sig);
        }
        qn
    }

    /// (bar, quarter notes into it) of a beat position.
    pub fn beats_to_bar(&self, qn: f64) -> (u32, f64) {
        let sigs = self.sigs();
        let mut base = 0.0;
        for (i, (b0, sig)) in sigs.iter().enumerate() {
            let len = bar_qn(*sig);
            let next = sigs.get(i + 1);
            let span = next
                .map(|n| (n.0 - b0) as f64 * len)
                .unwrap_or(f64::INFINITY);
            if qn < base + span - 1e-9 || next.is_none() {
                let k = ((qn - base) / len + 1e-9).floor().max(0.0);
                return (b0 + k as u32, qn - base - k * len);
            }
            base += span;
        }
        (0, qn)
    }

    pub fn point_beats(&self, p: &TempoPoint) -> f64 {
        self.bar_to_beats(p.bar) + p.beat
    }

    fn segs(&self) -> Vec<Seg> {
        let mut out: Vec<Seg> = vec![];
        let mut t = 0.0;
        for (i, p) in self.points.iter().enumerate() {
            let qn0 = self.point_beats(p);
            let next = self.points.get(i + 1);
            let (qn1, bpm1) = match next {
                Some(n) => (self.point_beats(n), n.bpm),
                None => (f64::INFINITY, p.bpm),
            };
            let shape = if next.is_none() || (bpm1 - p.bpm).abs() < 1e-12 {
                Shape::Step
            } else {
                p.shape
            };
            let seg = Seg {
                qn0,
                t0: t,
                bpm0: p.bpm,
                bpm1,
                qn1,
                shape,
            };
            if qn1.is_finite() {
                t += seg.dur_secs();
            }
            out.push(seg);
        }
        if out.first().is_none_or(|s| s.qn0 > 0.0) {
            let bpm = self.points.first().map(|p| p.bpm).unwrap_or(120.0);
            let qn1 = out.first().map(|s| s.qn0).unwrap_or(f64::INFINITY);
            let lead = Seg {
                qn0: 0.0,
                t0: 0.0,
                bpm0: bpm,
                bpm1: bpm,
                qn1,
                shape: Shape::Step,
            };
            let d = if qn1.is_finite() {
                lead.dur_secs()
            } else {
                0.0
            };
            for s in out.iter_mut() {
                s.t0 += d;
            }
            out.insert(0, lead);
        }
        out
    }

    pub fn beats_to_secs(&self, qn: f64) -> f64 {
        let segs = self.segs();
        let s = segs
            .iter()
            .rev()
            .find(|s| s.qn0 <= qn + 1e-12)
            .unwrap_or(&segs[0]);
        s.t0 + s.secs_in(qn - s.qn0)
    }

    pub fn secs_to_beats(&self, t: f64) -> f64 {
        let segs = self.segs();
        let s = segs
            .iter()
            .rev()
            .find(|s| s.t0 <= t + 1e-12)
            .unwrap_or(&segs[0]);
        s.qn0 + s.beats_in(t - s.t0)
    }

    pub fn bpm_at_beats(&self, qn: f64) -> f64 {
        let segs = self.segs();
        let s = segs
            .iter()
            .rev()
            .find(|s| s.qn0 <= qn + 1e-12)
            .unwrap_or(&segs[0]);
        match s.shape {
            Shape::Step => s.bpm0,
            Shape::Curve => s.bpm0 + (s.bpm1 - s.bpm0) * (qn - s.qn0) / (s.qn1 - s.qn0),
            Shape::Linear => {
                let tau = s.secs_in(qn - s.qn0);
                s.bpm0 + (s.bpm1 - s.bpm0) * tau / s.dur_secs()
            }
        }
    }

    pub fn bars_to_secs(&self, bar: u32) -> f64 {
        self.beats_to_secs(self.bar_to_beats(bar))
    }

    fn upsert(&mut self, bar: u32, beat: f64) -> usize {
        if let Some(i) = self
            .points
            .iter()
            .position(|p| p.bar == bar && (p.beat - beat).abs() < 1e-9)
        {
            return i;
        }
        let bpm = self.bpm_at_beats(self.bar_to_beats(bar) + beat);
        self.points.push(TempoPoint {
            bar,
            beat,
            bpm,
            shape: Shape::Step,
            sig: None,
        });
        self.sorted();
        self.points
            .iter()
            .position(|p| p.bar == bar && (p.beat - beat).abs() < 1e-9)
            .unwrap_or(0)
    }

    /// Set the tempo from `bar` on (a step).
    pub fn set_bpm(&mut self, bar: u32, bpm: f64) {
        let i = self.upsert(bar, 0.0);
        self.points[i].bpm = bpm;
        self.points[i].shape = Shape::Step;
    }

    /// Ramp linearly (in time) from the tempo at `from` to `bpm` at `to`.
    /// Signature changes inside the ramp stay, as points on the ramp curve.
    pub fn ramp(&mut self, from: u32, to: u32, bpm: f64) {
        let inner_sigs: Vec<(u32, String)> = self
            .points
            .iter()
            .filter(|p| p.bar > from && p.bar < to)
            .filter_map(|p| p.sig.clone().map(|s| (p.bar, s)))
            .collect();
        let a = self.upsert(from, 0.0);
        self.points[a].shape = Shape::Linear;
        self.points.retain(|p| !(p.bar > from && p.bar < to));
        let b = self.upsert(to, 0.0);
        self.points[b].bpm = bpm;
        self.points[b].shape = Shape::Step;
        if inner_sigs.is_empty() {
            return;
        }
        // Bar positions need the signatures back first; tempo along the ramp
        // is read from the plain ramp, then the points are added on it.
        let mut with_sigs = self.clone();
        for (bar, s) in &inner_sigs {
            with_sigs.points.push(TempoPoint {
                bar: *bar,
                beat: 0.0,
                bpm: 0.0,
                shape: Shape::Linear,
                sig: Some(s.clone()),
            });
        }
        with_sigs.sorted();
        let ramp_only = TempoMap {
            points: with_sigs
                .points
                .iter()
                .filter(|p| p.bpm > 0.0)
                .cloned()
                .collect(),
        };
        let bpms: Vec<f64> = inner_sigs
            .iter()
            .map(|(bar, _)| ramp_only.bpm_at_beats_with(&with_sigs, *bar))
            .collect();
        for ((bar, s), v) in inner_sigs.into_iter().zip(bpms) {
            self.points.push(TempoPoint {
                bar,
                beat: 0.0,
                bpm: v,
                shape: Shape::Linear,
                sig: Some(s),
            });
        }
        self.sorted();
    }

    /// Tempo at a bar of `bars` (which knows the signatures) on this map's curve.
    fn bpm_at_beats_with(&self, bars: &TempoMap, bar: u32) -> f64 {
        let qn = bars.bar_to_beats(bar);
        // Segments of `self`, but bar positions from `bars`.
        let pts: Vec<(f64, f64, Shape)> = self
            .points
            .iter()
            .map(|p| (bars.bar_to_beats(p.bar) + p.beat, p.bpm, p.shape))
            .collect();
        let i = pts.iter().rposition(|p| p.0 <= qn + 1e-12).unwrap_or(0);
        let (q0, b0, sh) = pts[i];
        let Some(&(q1, b1, _)) = pts.get(i + 1) else {
            return b0;
        };
        match sh {
            Shape::Step => b0,
            Shape::Curve => b0 + (b1 - b0) * (qn - q0) / (q1 - q0),
            Shape::Linear => {
                // linear in time: b(q)² = b0² + (b1² − b0²)·(q − q0)/(q1 − q0)
                (b0 * b0 + (b1 * b1 - b0 * b0) * (qn - q0) / (q1 - q0)).sqrt()
            }
        }
    }

    pub fn set_sig(&mut self, bar: u32, sig: &str) -> Result<(), String> {
        parse_sig(sig)?;
        let i = self.upsert(bar, 0.0);
        self.points[i].sig = Some(sig.to_string());
        Ok(())
    }

    /// Multiply the tempo over bars [from, to) by `factor` (sdsp-score's form_tempo).
    pub fn nudge(&mut self, from: u32, to: u32, factor: f64) {
        let end = self.upsert(to, 0.0);
        let keep = self.points[end].clone();
        self.upsert(from, 0.0);
        for p in self.points.iter_mut() {
            if p.bar >= from && p.bar < to {
                p.bpm *= factor;
            }
        }
        if let Some(p) = self
            .points
            .iter_mut()
            .find(|p| p.bar == keep.bar && p.beat == keep.beat)
        {
            p.bpm = keep.bpm;
        }
    }
}

impl Seg {
    fn dur_secs(&self) -> f64 {
        self.secs_in(self.qn1 - self.qn0)
    }
    fn secs_in(&self, d: f64) -> f64 {
        match self.shape {
            Shape::Step => d * 60.0 / self.bpm0,
            Shape::Linear => {
                let total = 120.0 * (self.qn1 - self.qn0) / (self.bpm0 + self.bpm1);
                let a = (self.bpm1 - self.bpm0) / total;
                120.0 * d / (self.bpm0 + (self.bpm0 * self.bpm0 + 120.0 * a * d).max(0.0).sqrt())
            }
            Shape::Curve => {
                let k = (self.bpm1 - self.bpm0) / (self.qn1 - self.qn0);
                60.0 / k * ((self.bpm0 + k * d) / self.bpm0).ln()
            }
        }
    }
    fn beats_in(&self, tau: f64) -> f64 {
        match self.shape {
            Shape::Step => tau * self.bpm0 / 60.0,
            Shape::Linear => {
                let total = 120.0 * (self.qn1 - self.qn0) / (self.bpm0 + self.bpm1);
                let a = (self.bpm1 - self.bpm0) / total;
                (self.bpm0 * tau + a * tau * tau / 2.0) / 60.0
            }
            Shape::Curve => {
                let k = (self.bpm1 - self.bpm0) / (self.qn1 - self.qn0);
                self.bpm0 * ((k * tau / 60.0).exp_m1()) / k
            }
        }
    }
}

/// A musical position that must land on a film time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HitTarget {
    pub name: String,
    pub beats: f64,
    pub t: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HitResidual {
    pub name: String,
    pub t: f64,
    pub landed: f64,
    pub residual_ms: f64,
    pub bpm: f64,
    pub deviation_pct: f64,
}

/// Solve the tempo so each target's beat lands on its second: a constant tempo
/// per span first; with `ramps`, linear ramps that continue from the previous
/// span's end tempo, falling back to a constant span where a ramp would leave
/// the range. Every tempo stays within `max_dev` of `base` and inside `range`.
pub fn fit_to_hits(
    sigs_from: &TempoMap,
    hits: &[HitTarget],
    base: f64,
    range: (f64, f64),
    max_dev: f64,
    ramps: bool,
) -> Result<(TempoMap, Vec<HitResidual>), String> {
    let mut hs = hits.to_vec();
    hs.sort_by(|a, b| a.beats.total_cmp(&b.beats));
    let ok = |bpm: f64| {
        (bpm / base - 1.0).abs() <= max_dev + 1e-12
            && bpm >= range.0 - 1e-9
            && bpm <= range.1 + 1e-9
    };
    let mut map = TempoMap { points: vec![] };
    let sig_points: Vec<(u32, (u32, u32))> = sigs_from.sigs();
    let at = |qn: f64| sigs_from.beats_to_bar(qn);
    let (mut qn_p, mut t_p, mut bpm_p) = (0.0, 0.0, base);
    let mut first = true;
    for h in &hs {
        let (dq, dt) = (h.beats - qn_p, h.t - t_p);
        if dq <= 0.0 || dt <= 0.0 {
            return Err(format!(
                "hit «{}» at {:.3} s comes before the previous one",
                h.name, h.t
            ));
        }
        let constant = 60.0 * dq / dt;
        let (bar, beat) = at(qn_p);
        let ramp_end = 120.0 * dq / dt - bpm_p;
        if ramps && !first && ok(ramp_end) && ok(bpm_p) {
            if let Some(last) = map.points.last_mut() {
                last.shape = Shape::Linear;
            }
            bpm_p = ramp_end;
        } else {
            if !ok(constant) {
                return Err(format!(
                    "hit «{}» at {:.3} s needs {:.2} bpm, {:+.1}% from {:.2}: beyond ±{:.0}% (range {}..{})",
                    h.name,
                    h.t,
                    constant,
                    (constant / base - 1.0) * 100.0,
                    base,
                    max_dev * 100.0,
                    range.0,
                    range.1
                ));
            }
            match map.points.last_mut() {
                Some(last)
                    if (sigs_from.bar_to_beats(last.bar) + last.beat - qn_p).abs() < 1e-9 =>
                {
                    last.bpm = constant;
                    last.shape = Shape::Step;
                }
                _ => map.points.push(TempoPoint {
                    bar,
                    beat,
                    bpm: constant,
                    shape: Shape::Step,
                    sig: None,
                }),
            }
            bpm_p = constant;
        }
        let (hb, hbeat) = at(h.beats);
        map.points.push(TempoPoint {
            bar: hb,
            beat: hbeat,
            bpm: bpm_p,
            shape: Shape::Step,
            sig: None,
        });
        qn_p = h.beats;
        t_p = h.t;
        first = false;
    }
    if map.points.is_empty() {
        map.points.push(TempoPoint {
            bar: 0,
            beat: 0.0,
            bpm: base,
            shape: Shape::Step,
            sig: None,
        });
    }
    for (bar, sig) in sig_points {
        let s = format!("{}/{}", sig.0, sig.1);
        match map
            .points
            .iter_mut()
            .find(|p| p.bar == bar && p.beat == 0.0)
        {
            Some(p) => p.sig = Some(s),
            None => {
                let qn = sigs_from.bar_to_beats(bar);
                let bpm = map.bpm_at_beats(qn);
                map.points.push(TempoPoint {
                    bar,
                    beat: 0.0,
                    bpm,
                    shape: Shape::Step,
                    sig: Some(s),
                });
                map.sorted();
                // a sig point inside a ramp must keep the ramp going
                if let Some(i) = map
                    .points
                    .iter()
                    .position(|p| p.bar == bar && p.beat == 0.0)
                {
                    if i > 0 && map.points[i - 1].shape == Shape::Linear {
                        map.points[i].shape = Shape::Linear;
                    }
                }
            }
        }
    }
    map.sorted();
    let res = hs
        .iter()
        .map(|h| {
            let landed = map.beats_to_secs(h.beats);
            let bpm = map.bpm_at_beats(h.beats - 1e-6);
            HitResidual {
                name: h.name.clone(),
                t: h.t,
                landed,
                residual_ms: (landed - h.t) * 1000.0,
                bpm,
                deviation_pct: (bpm / base - 1.0) * 100.0,
            }
        })
        .collect();
    Ok((map, res))
}
