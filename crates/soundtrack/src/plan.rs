//! The slot plan: where the shots go, derived from a Grid (music first).
//!
//! Each section is cut into slots in bars: its own layout when the template
//! gives one (count, holds, hits), else by energy — 8 bars quiet, 4 in the
//! middle, 2 where it peaks. Every section change and every hit is a slot
//! boundary by construction. Slot ids are `<section>.<n>`, so a re-derived plan
//! keeps ids (and the shots filled into them) while only the times move.

use serde::{Deserialize, Serialize};

use crate::arc::SlotLayout;
use crate::doc::{self, Extra};
use crate::grid::{GPoint, Grid};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slot {
    pub id: String,
    pub section: String,
    pub role: String,
    pub bar: u32,
    pub bars: u32,
    /// shot | hold (one shot held while the motif plays).
    pub kind: String,
    /// The slot opens on a hit.
    #[serde(default)]
    pub hit: bool,
    pub t0: f64,
    pub t1: f64,
    /// Filled by Studio: the shot placed in this slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shot: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub opensoundtrack: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default = "plan_kind")]
    pub kind: String,
    #[serde(default)]
    pub source: String,
    pub length_s: f64,
    pub slots: Vec<Slot>,
    #[serde(default)]
    pub marks: Vec<GPoint>,
    #[serde(flatten)]
    pub extra: Extra,
}

fn plan_kind() -> String {
    "plan".into()
}

fn default_size(energy: f64) -> u32 {
    if energy >= 0.85 {
        2
    } else if energy >= 0.6 {
        4
    } else {
        8
    }
}

/// Split `bars` into slot sizes with boundaries at `cuts` (bar offsets) and
/// `count` slots overall (at least one per segment).
fn split(bars: u32, cuts: &[u32], count: u32) -> Vec<u32> {
    let mut edges = vec![0];
    edges.extend(cuts.iter().copied().filter(|c| *c > 0 && *c < bars));
    edges.push(bars);
    edges.sort();
    edges.dedup();
    let segs: Vec<u32> = edges.windows(2).map(|w| w[1] - w[0]).collect();
    let count = count.clamp(segs.len() as u32, bars.max(1));
    // largest remainder: every segment at least one slot
    let mut n: Vec<u32> = vec![1; segs.len()];
    let mut left = count - segs.len() as u32;
    while left > 0 {
        let i = (0..segs.len())
            .filter(|&i| n[i] < segs[i])
            .max_by(|&a, &b| {
                (segs[a] as f64 / n[a] as f64)
                    .total_cmp(&(segs[b] as f64 / n[b] as f64))
                    .then(b.cmp(&a))
            });
        let Some(i) = i else { break };
        n[i] += 1;
        left -= 1;
    }
    let mut out = vec![];
    for (seg, k) in segs.iter().zip(n) {
        let (q, r) = (seg / k, seg % k);
        for j in 0..k {
            out.push(q + u32::from(j < r));
        }
    }
    out
}

impl Plan {
    pub fn from_grid(g: &Grid, shots: Option<u32>) -> Plan {
        let mut slots = vec![];
        for s in &g.sections {
            let layout = s.slots.clone().unwrap_or_default();
            let mut cuts: Vec<u32> = layout.hits.clone();
            for h in &g.hits {
                if h.bar > s.bar && h.bar < s.bar + s.bars && h.beat.abs() < 1e-6 {
                    cuts.push(h.bar - s.bar);
                }
            }
            let count = layout
                .count
                .unwrap_or_else(|| s.bars.div_ceil(default_size(s.energy)));
            let sizes = split(s.bars, &cuts, count);
            let mut b = 0;
            for (k, size) in sizes.into_iter().enumerate() {
                let bar = s.bar + b;
                let motif_here = g
                    .motif_onsets
                    .iter()
                    .any(|o| o.bar == bar && o.beat.abs() < 1e-6);
                let hold = layout.hold.contains(&(k as u32))
                    || (layout.hold.is_empty()
                        && layout.count.is_none()
                        && motif_here
                        && s.energy < 0.6);
                let hit = (b > 0 && cuts.contains(&b)) || (b == 0 && layout.hits.contains(&0));
                slots.push(Slot {
                    id: format!("{}.{}", s.id, k + 1),
                    section: s.id.clone(),
                    role: s.role.clone(),
                    bar,
                    bars: size,
                    kind: if hold { "hold".into() } else { "shot".into() },
                    hit,
                    t0: 0.0,
                    t1: 0.0,
                    shot: None,
                    extra: Extra::new(),
                });
                b += size;
            }
        }
        if let Some(n) = shots {
            reshape(&mut slots, n as usize);
        }
        let mut p = Plan {
            opensoundtrack: doc::version(),
            summary: String::new(),
            kind: plan_kind(),
            source: g.source.clone(),
            length_s: g.length_s,
            slots,
            marks: g.hits.clone(),
            extra: Extra::new(),
        };
        p.retime(g);
        p
    }

    /// Times from the grid's bars (the only place seconds come from).
    pub fn retime(&mut self, g: &Grid) {
        let t_of = |bar: u32| {
            g.bars
                .iter()
                .find(|b| b.bar == bar)
                .map(|b| b.t)
                .unwrap_or(g.length_s)
        };
        for s in self.slots.iter_mut() {
            s.t0 = t_of(s.bar);
            s.t1 = t_of(s.bar + s.bars);
        }
        self.length_s = g.length_s;
        let shots = self.slots.iter().filter(|s| s.kind == "shot").count();
        self.summary = doc::clip_summary(format!(
            "Cut plan from {}: {} slots ({} shots, {} holds) over {:.1} s; every section change and hit is a slot boundary.",
            self.source,
            self.slots.len(),
            shots,
            self.slots.len() - shots,
            self.length_s
        ));
    }

    /// Bar positions where a slot starts.
    pub fn boundaries(&self) -> Vec<u32> {
        self.slots.iter().map(|s| s.bar).collect()
    }
}

/// Bring the slot count to `n`: split the longest slots, or merge the
/// shortest neighbours inside one section where no hit separates them.
fn reshape(slots: &mut Vec<Slot>, n: usize) {
    while slots.len() < n {
        let Some(i) = (0..slots.len())
            .filter(|&i| slots[i].bars >= 2)
            .max_by_key(|&i| (slots[i].bars, usize::MAX - i))
        else {
            break;
        };
        let s = slots[i].clone();
        let half = s.bars / 2;
        let mut a = s.clone();
        a.bars = half;
        let mut b = s;
        b.bar += half;
        b.bars -= half;
        b.hit = false;
        slots[i] = a;
        slots.insert(i + 1, b);
    }
    while slots.len() > n {
        let Some(i) = (0..slots.len().saturating_sub(1))
            .filter(|&i| slots[i].section == slots[i + 1].section && !slots[i + 1].hit)
            .min_by_key(|&i| (slots[i].bars + slots[i + 1].bars, i))
        else {
            break;
        };
        let nb = slots[i + 1].bars;
        slots[i].bars += nb;
        slots.remove(i + 1);
    }
    // renumber inside each section
    let mut count: std::collections::BTreeMap<String, u32> = Default::default();
    for s in slots.iter_mut() {
        let k = count.entry(s.section.clone()).or_insert(0);
        *k += 1;
        s.id = format!("{}.{}", s.section, k);
    }
}

/// What moved between two plans.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rederive {
    pub kept: Vec<String>,
    pub moved: Vec<(String, f64, f64)>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

/// Re-derive a plan after the sketch changed: slots keep their ids and the
/// shots placed in them; the report lists what moved.
pub fn rederive(old: &Plan, mut new: Plan) -> (Plan, Rederive) {
    let mut r = Rederive::default();
    for s in new.slots.iter_mut() {
        match old.slots.iter().find(|o| o.id == s.id) {
            Some(o) => {
                s.shot = o.shot.clone();
                s.extra = o.extra.clone();
                if (o.t0 - s.t0).abs() > 1e-6 || (o.t1 - s.t1).abs() > 1e-6 {
                    r.moved.push((s.id.clone(), o.t0, s.t0));
                } else {
                    r.kept.push(s.id.clone());
                }
            }
            None => r.added.push(s.id.clone()),
        }
    }
    for o in &old.slots {
        if !new.slots.iter().any(|s| s.id == o.id) {
            r.removed.push(o.id.clone());
        }
    }
    (new, r)
}

pub fn layout_of(g: &Grid, section: &str) -> SlotLayout {
    g.sections
        .iter()
        .find(|s| s.id == section)
        .and_then(|s| s.slots.clone())
        .unwrap_or_default()
}
