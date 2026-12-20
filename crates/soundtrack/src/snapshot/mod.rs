//! `soundtrack style-from-snapshot`: a REAPER project snapshot (JSON, read through the
//! REAPER MCP) → an OpenSoundtrack style (TOML) and a theme (JSON).
//!
//! Everything the music says is read from the snapshot: chords from the notes sounding under
//! each chord item (the bass track's lowest note, the upper voices of a picking track, a pedal
//! when the upper voices hold one triad while the bass walks), bass / kick / melody rhythms per
//! energy level, one bar of a picked line as a figure, each layer's instrument and FX with its
//! knobs (REAPER's normalised value → the plugin's real unit through `sdsp-chain --params`),
//! the kick's sidechain as `pump`, a riser with its Space envelope, the master chain.
//!
//! What is specific to a song (which track plays which layer, which region stands for which
//! energy level, textures) is the **map** (`--map map.toml`, see [`SnapMap`]): data next to the
//! snapshot, never in this crate.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, Context, Result};
use serde_json::Value as Json;
use toml::{Table, Value};

use crate::legacy::theme::{key_pc, parse_chord};
use crate::theory::{estimate_key, roman_of_name, Key};
use crate::vocab::parse_region;

mod model;
pub use model::*;
use model::{round, INSTRUMENTS};

// ---------------------------------------------------------------- the song

struct Ctx<'a> {
    snap: &'a Snapshot,
    map: &'a SnapMap,
    ranges: Ranges,
    skipped: BTreeSet<String>,
    key: Key,
    /// Beats counted from the first tempo point, minus the bar alignment.
    downbeat: f64,
    /// The triad the upper voices hold under every chord, when they hold one.
    pedal: Option<BTreeSet<i32>>,
}

/// A chord item read from the notes under it.
struct Chord {
    /// Spelled for the key, with a slash when the bass is not the root: `Ab/G`.
    name: String,
    roman: String,
    root: i32,
    bass: i32,
}

struct ChordItem {
    start: f64,
    len: f64,
    name: String,
}

pub struct Output {
    pub style: Table,
    pub theme: Json,
    pub skipped: Vec<String>,
}

fn f(x: f64) -> Value {
    Value::Float(x)
}
fn list(xs: &[f64]) -> Value {
    Value::Array(xs.iter().map(|x| f(*x)).collect())
}
fn params_value(p: &Params) -> Value {
    Value::Table(p.iter().map(|(k, v)| (k.clone(), f(*v))).collect())
}
fn db(vol: f64) -> f64 {
    round(20.0 * vol.log10(), 2)
}
fn clip(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Snapshot {
    fn track(&self, prefix: &str) -> Result<&Track> {
        self.tracks
            .iter()
            .find(|t| t.name.starts_with(prefix))
            .ok_or_else(|| anyhow!("no track starts with «{prefix}»"))
    }
    fn arr(&self, prefix: &str) -> Result<&Arr> {
        self.arrangement
            .iter()
            .find(|t| t.name.starts_with(prefix))
            .ok_or_else(|| anyhow!("no arrangement track starts with «{prefix}»"))
    }
    fn notes_of(&self, t: &Track) -> &[[f64; 4]] {
        self.notes
            .get(&t.i.to_string())
            .map(|n| n.notes.as_slice())
            .unwrap_or(&[])
    }
    fn region(&self, s: &SecRef) -> Result<(f64, f64)> {
        self.regions
            .iter()
            .find(|(_, _, n)| parse_region(n).is_some_and(|(r, k)| r.id == s.role && k == s.n))
            .map(|(a, b, _)| (*a, *b))
            .ok_or_else(|| anyhow!("no region reads as {} {}", s.role, s.n))
    }
}

impl Arr {
    /// Unmuted items as (start, length, name); item times are rounded to 10 ms.
    fn chord_items(&self) -> Vec<ChordItem> {
        self.items
            .iter()
            .filter(|it| it.len() >= 5 && it[3].as_f64().unwrap_or(0.0) == 0.0)
            .map(|it| ChordItem {
                start: it[0].as_f64().unwrap_or(0.0),
                len: it[1].as_f64().unwrap_or(0.0),
                name: it[4].as_str().unwrap_or("").to_string(),
            })
            .collect()
    }
}

/// The triad a set of pitch classes holds: (root, minor).
fn triad_of(set: &BTreeSet<i32>) -> Option<(i32, bool)> {
    set.iter().find_map(|&r| {
        let has = |d: i32| set.contains(&(r + d).rem_euclid(12));
        match (has(4), has(3), has(7)) {
            (true, _, true) => Some((r, false)),
            (_, true, true) => Some((r, true)),
            _ => None,
        }
    })
}

impl<'a> Ctx<'a> {
    fn new(snap: &'a Snapshot, map: &'a SnapMap, ranges: Ranges) -> Result<Self> {
        let key = match &map.key {
            Some(k) => {
                let (t, m) = k.split_once(' ').unwrap_or((k, "major"));
                Key::new(t, m)
            }
            None => {
                let mut ns = vec![];
                let names = map.layers.values().chain([&map.tracks.chords]);
                for n in names {
                    ns.extend(
                        snap.notes_of(snap.track(n)?)
                            .iter()
                            .map(|n| (n[2] as i32, n[1])),
                    );
                }
                estimate_key(&ns).ok_or_else(|| anyhow!("no pitched notes to read the key from"))?
            }
        };
        let mut c = Ctx {
            snap,
            map,
            ranges,
            skipped: BTreeSet::new(),
            key,
            downbeat: 0.0,
            pedal: None,
        };
        let start = snap.region(&map.downbeat)?.0;
        c.downbeat = c.beat_raw(start).rem_euclid(4.0);
        c.pedal = c.find_pedal()?;
        Ok(c)
    }

    // ---- time

    fn beat_raw(&self, t: f64) -> f64 {
        let b: Vec<f64> = self.snap.tempo.iter().map(|p| p[0]).collect();
        let i = (b.partition_point(|x| *x <= t) as i64 - 1).clamp(0, b.len() as i64 - 2) as usize;
        i as f64 + (t - b[i]) / (b[i + 1] - b[i])
    }
    fn beat(&self, t: f64) -> f64 {
        self.beat_raw(t) - self.downbeat
    }
    /// Position in the bar, rounded to `1/grid` of a beat, as ticks (Python's `round`: ties even).
    fn ticks(&self, t: f64, grid: f64) -> i64 {
        ((self.beat(t).rem_euclid(4.0)) * grid).round_ties_even() as i64
    }

    /// The bar pattern that repeats most in a region, positions in beats from the bar line.
    fn rhythm(&self, times: &[f64], region: (f64, f64), grid: f64) -> Vec<f64> {
        let bar = (4.0 * grid) as i64;
        let mut bars: Vec<(i64, BTreeSet<i64>)> = vec![];
        for &t in times.iter().filter(|t| region.0 <= **t && **t < region.1) {
            let tk = self.ticks(t, grid);
            let n = (self.beat(t) / 4.0).floor() as i64 + (tk >= bar) as i64;
            match bars.iter_mut().find(|(k, _)| *k == n) {
                Some((_, s)) => {
                    s.insert(tk % bar);
                }
                None => bars.push((n, BTreeSet::from([tk % bar]))),
            }
        }
        let mut count: Vec<(&BTreeSet<i64>, usize)> = vec![];
        for (_, s) in &bars {
            match count.iter_mut().find(|(c, _)| *c == s) {
                Some((_, k)) => *k += 1,
                None => count.push((s, 1)),
            }
        }
        // the first of the most common wins a tie
        let best = count
            .iter()
            .fold(None::<&(&BTreeSet<i64>, usize)>, |b, c| match b {
                Some(b) if b.1 >= c.1 => Some(b),
                _ => Some(c),
            });
        best.map(|(s, _)| s.iter().map(|t| *t as f64 / grid).collect())
            .unwrap_or_default()
    }

    /// Bar rhythms of a line (each starts on the bar line), as note lengths in beats.
    fn melody_rhythms(&self) -> Result<Vec<Vec<f64>>> {
        let m = &self.map.melody;
        let (a, b) = self.snap.region(&m.section)?;
        let mut bars: Vec<(i64, Vec<i64>)> = vec![];
        for n in self.snap.notes_of(self.snap.track(&m.track)?) {
            if n[0] < a || n[0] >= b {
                continue;
            }
            let (tk, bar) = (
                self.ticks(n[0], 4.0),
                (self.beat(n[0]) / 4.0).floor() as i64,
            );
            match bars.iter_mut().find(|(k, _)| *k == bar) {
                Some((_, v)) => v.push(tk),
                None => bars.push((bar, vec![tk])),
            }
        }
        let mut out: Vec<Vec<f64>> = vec![];
        for (_, on) in bars {
            let on: Vec<i64> = on
                .into_iter()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let ends = on.iter().skip(1).copied().chain([16]);
            let durs: Vec<f64> = on
                .iter()
                .zip(ends)
                .map(|(x, y)| (y - x) as f64 / 4.0)
                .collect();
            if on.first() == Some(&0) && durs.iter().all(|d| *d > 0.0) && !out.contains(&durs) {
                out.push(durs);
            }
        }
        out.truncate(4);
        Ok(out)
    }

    // ---- chords

    fn notes_in(&self, prefix: &str, a: f64, b: f64) -> Result<Vec<[f64; 4]>> {
        let t = self.snap.track(prefix)?;
        Ok(self
            .snap
            .notes_of(t)
            .iter()
            .filter(|n| a - 0.01 <= n[0] && n[0] < b - 0.01)
            .copied()
            .collect())
    }

    fn pcs(ns: &[[f64; 4]]) -> BTreeSet<i32> {
        ns.iter().map(|n| (n[2] as i32).rem_euclid(12)).collect()
    }

    /// The triad the upper voices hold under most chords, if one does (a pedal).
    fn find_pedal(&self) -> Result<Option<BTreeSet<i32>>> {
        let tr = &self.map.tracks;
        let mut sets: Vec<BTreeSet<i32>> = vec![];
        for it in self.snap.arr(&tr.chords)?.chord_items() {
            let s = Self::pcs(&self.notes_in(&tr.upper, it.start, it.start + it.len)?);
            if !s.is_empty() {
                sets.push(s);
            }
        }
        let top = sets
            .iter()
            .max_by_key(|s| sets.iter().filter(|x| x == s).count());
        Ok(top
            .filter(|s| {
                triad_of(s).is_some()
                    && sets.iter().filter(|x| x == s).count() * 10 >= sets.len() * 8
            })
            .cloned())
    }

    /// One chord item → its triad and bass, from the notes sounding in its span.
    ///
    /// Upper voices: the upper track's notes under it, else the pedal, else the chord track's own
    /// notes, else the item's name. Bass: the lowest note of the bass track, else the name's bass.
    fn chord_of(&self, it: &ChordItem) -> Result<Option<Chord>> {
        let (a, b) = (it.start, it.start + it.len);
        let tr = &self.map.tracks;
        let named = parse_chord(it.name.split('/').next().unwrap_or("")).ok();
        let named_bass = it
            .name
            .split_once('/')
            .and_then(|(_, b)| key_pc(b.trim()).ok())
            .map(|p| p as i32);
        let own = Self::pcs(&self.notes_in(&tr.chords, a, b)?);
        let mut set = Self::pcs(&self.notes_in(&tr.upper, a, b)?);
        if set.is_empty() {
            set = self.pedal.clone().unwrap_or(own);
        }
        let triad = triad_of(&set).or(named.map(|(r, m)| (r as i32, m)));
        let Some((root, minor)) = triad else {
            return Ok(None);
        };
        let low = |ns: Vec<[f64; 4]>| {
            ns.iter()
                .map(|n| n[2] as i32)
                .min()
                .map(|p| p.rem_euclid(12))
        };
        let bass = low(self.notes_in(&tr.bass, a, b)?)
            .or(named_bass)
            .or(named.map(|(r, _)| r as i32))
            .unwrap_or(root);
        let k = &self.key;
        let mut name = format!("{}{}", k.spell(root), if minor { "m" } else { "" });
        if bass != root {
            name = format!("{name}/{}", k.spell(bass));
        }
        let roman = roman_of_name(&name, k).map_err(|e| anyhow!(e))?;
        Ok(Some(Chord {
            name,
            roman,
            root,
            bass,
        }))
    }

    /// The chords of the items starting in a region (item times are 10 ms off).
    fn chords_in(&mut self, region: (f64, f64)) -> Result<Vec<Chord>> {
        let mut out = vec![];
        for it in self.snap.arr(&self.map.tracks.chords)?.chord_items() {
            if region.0 - 0.1 <= it.start && it.start < region.1 - 0.1 {
                match self.chord_of(&it)? {
                    Some(c) => out.push(c),
                    None => {
                        self.skipped
                            .insert(format!("chord item «{}» at {:.2}s", it.name, it.start));
                    }
                }
            }
        }
        Ok(out)
    }

    /// Four-chord groups (a bar each); fewer than four chords repeat the first.
    fn progression(&mut self, region: (f64, f64)) -> Result<Value> {
        let degs: Vec<String> = self
            .chords_in(region)?
            .into_iter()
            .map(|c| c.roman)
            .collect();
        let mut groups: Vec<Vec<String>> = degs.chunks_exact(4).map(|c| c.to_vec()).collect();
        if groups.is_empty() {
            let d = degs.first().cloned().unwrap_or_else(|| "I".into());
            groups.push(vec![d; 4]);
        }
        Ok(Value::Array(
            groups
                .into_iter()
                .map(|g| Value::Array(g.into_iter().map(Value::String).collect()))
                .collect(),
        ))
    }

    /// One bar of a picked line as `[beat, tone, octave]` over the bar's chord:
    /// tone 0/1/2 = root/third/fifth, 3 = the chord's bass when it is not the root.
    /// Octave 0 is the root (the bass: the one at or below it) at or below the bar's first note.
    fn figure(&mut self) -> Result<Vec<[f64; 3]>> {
        let fm = &self.map.figure;
        let (a, b) = self.snap.region(&fm.section)?;
        for it in self.snap.arr(&self.map.tracks.chords)?.chord_items() {
            if !(a - 0.1 <= it.start && it.start < b) {
                continue;
            }
            let ns = self.notes_in(&fm.track, it.start, it.start + it.len)?;
            let mut bar: Vec<(f64, i32)> = ns
                .iter()
                .map(|n| (self.ticks(n[0], 4.0) as f64 / 4.0, n[2] as i32))
                .collect();
            bar.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
            let Some(&(_, first)) = bar.first() else {
                continue;
            };
            let Some(ch) = self.chord_of(&it)? else {
                continue;
            };
            let base = first - (first - ch.root).rem_euclid(12);
            let bass_base = base - (base - ch.bass).rem_euclid(12);
            return Ok(bar
                .iter()
                .filter_map(|&(beat, n)| {
                    let iv = (n - base).rem_euclid(12);
                    match iv {
                        0 | 3 | 4 | 7 => {
                            let tone = [(0, 0), (3, 1), (4, 1), (7, 2)]
                                .iter()
                                .find(|(i, _)| *i == iv)?
                                .1;
                            Some([beat, tone as f64, (n - base - iv).div_euclid(12) as f64])
                        }
                        _ if ch.bass != ch.root && n.rem_euclid(12) == ch.bass => {
                            Some([beat, 3.0, (n - bass_base).div_euclid(12) as f64])
                        }
                        _ => None,
                    }
                })
                .collect());
        }
        Ok(vec![])
    }

    // ---- sound

    fn values(&mut self, key: &str, params: &BTreeMap<String, Param>) -> Result<Params> {
        Ok(real_values(self.ranges.get(key)?, params))
    }

    /// (instrument, stages) of a track's enabled FX, in order; what sdsp-chain cannot play is noted.
    fn chain_of(&mut self, t: &Track) -> Result<(Option<(String, Params)>, Vec<(String, Params)>)> {
        let (mut inst, mut stages) = (None, vec![]);
        for fx in t.fx.iter().filter(|fx| fx.on) {
            let key = sdsp_key(&fx.name);
            if fx.name.contains("LA-2A") {
                // UADx, not ours: an RMS compressor stands in
                stages.push(("compressor".to_string(), self.map.la2a.clone()));
                self.skipped
                    .insert(format!("{}: LA-2A → compressor RMS", clip(&t.name, 24)));
                continue;
            }
            let Some(key) = key else {
                self.skipped
                    .insert(format!("{}: {}", clip(&t.name, 24), clip(&fx.name, 40)));
                continue;
            };
            if INSTRUMENTS.contains(&key) {
                if inst.is_none() {
                    inst = Some((key.to_string(), self.values(key, &fx.params)?));
                }
                continue;
            }
            let mut p = self.values(key, &fx.params)?;
            if key == "space" {
                // the chain's own Stereo layout; REAPER's layout index differs
                p.remove("Layout");
                p.remove("Monitor");
            }
            stages.push((key.to_string(), p));
        }
        Ok((inst, stages))
    }

    fn stage(plugin: &str, p: &Params) -> Table {
        Table::from_iter([
            ("plugin".to_string(), Value::String(plugin.into())),
            ("params".to_string(), params_value(p)),
        ])
    }

    /// A layer's voice: instrument and preset, knobs, level, kick pump, FX.
    fn voice(&mut self, prefix: &str, keyed: &BTreeSet<String>) -> Result<Table> {
        let snap = self.snap;
        let t = snap.track(prefix)?;
        let (inst, stages) = self.chain_of(t)?;
        let (name, mut params) = inst.ok_or_else(|| anyhow!("{}: no instrument", t.name))?;
        let mut v = Table::new();
        v.insert("instrument".into(), Value::String(name));
        if let Some(p) = params.remove("Preset") {
            v.insert("preset".into(), Value::Integer(p as i64));
        }
        v.insert("params".into(), params_value(&params));
        v.insert("gain_db".into(), f(db(t.vol.max(1e-4))));
        let pump = keyed.contains(&t.name);
        if pump {
            v.insert("pump".into(), Value::Boolean(true));
        }
        let fx = stages
            .iter()
            .filter(|(k, p)| !(pump && is_key_comp(k, p)))
            .map(|(k, p)| Value::Table(Self::stage(k, p)))
            .collect();
        v.insert("fx".into(), Value::Array(fx));
        Ok(v)
    }

    /// The riser: a wind instrument with its own FX; a Space stage follows the track's envelope.
    fn riser(&mut self) -> Result<Table> {
        let snap = self.snap;
        let t = snap.track(&self.map.tracks.riser)?;
        let (_, stages) = self.chain_of(t)?;
        let wind =
            t.fx.iter()
                .find(|x| x.name.contains("Wind"))
                .ok_or_else(|| anyhow!("{}: no Wind", t.name))?;
        let mut params = self.values("wind", &wind.params)?;
        params.remove("Preset");
        // the Space envelope rises over the pre and snaps back: [start, peak] per parameter
        let mut follow: BTreeMap<String, [f64; 2]> = BTreeMap::new();
        for e in &snap.arr(&self.map.tracks.riser)?.env {
            if e.name.contains("Space") && e.pts.len() > 1 {
                let peak = e.pts.iter().map(|p| p[1]).fold(f64::MIN, f64::max);
                let name = e.name.split(" / ").next().unwrap_or("").to_string();
                follow.insert(name, [e.pts[0][1], peak]);
            }
        }
        let mut fx = vec![];
        for (k, p) in stages.iter().filter(|(k, _)| k != "wind") {
            let mut p = p.clone();
            let mut st = Self::stage(k, &p);
            if k == "space" && !follow.is_empty() {
                // the snapshot reads these at REAPER's cursor; the envelope's start is the value
                for (n, v) in &follow {
                    if p.contains_key(n) {
                        p.insert(n.clone(), v[0]);
                    }
                }
                st = Self::stage(k, &p);
                let fl = follow.iter().map(|(n, v)| (n.clone(), list(v))).collect();
                st.insert("follow".into(), Value::Table(fl));
            }
            fx.push(Value::Table(st));
        }
        Ok(Table::from_iter([
            ("instrument".to_string(), Value::String("wind".into())),
            ("params".to_string(), params_value(&params)),
            ("gain_db".to_string(), f(db(t.vol))),
            ("fx".to_string(), Value::Array(fx)),
        ]))
    }

    /// `pump`: the settings of the kick-keyed compressor on the pump track.
    fn pump(&mut self) -> Result<Params> {
        let snap = self.snap;
        let t = snap.track(&self.map.tracks.pump)?;
        let comp =
            t.fx.iter()
                .find(|x| x.on && x.name.contains("Compressor"))
                .ok_or_else(|| anyhow!("{}: no compressor to read the pump from", t.name))?;
        let cp = self.values("compressor", &comp.params)?;
        let mut out: Params = ["Threshold", "Ratio", "Attack", "Release", "Range"]
            .iter()
            .filter_map(|k| cp.get(*k).map(|v| (k.to_string(), *v)))
            .collect();
        out.insert("Key".into(), 0.0); // 0 = the side-chain port (the kick stem); 1 is the slow plugin bus, silent offline
        Ok(out)
    }

    fn master(&mut self) -> Result<Value> {
        let snap = self.snap;
        let mut out = vec![];
        for fx in snap.master.iter().filter(|x| x.on) {
            let Some(k) = sdsp_key(&fx.name) else {
                continue;
            };
            let mut p = self.values(k, &fx.params)?;
            if let Some(o) = self.map.master_override.get(k) {
                p.extend(o.iter().map(|(a, b)| (a.clone(), *b)));
            }
            out.push(Value::Table(Self::stage(k, &p)));
        }
        Ok(Value::Array(out))
    }
}

/// His kick-keyed compressor (Classic detector), not the LA-2A stand-in (RMS).
fn is_key_comp(key: &str, p: &Params) -> bool {
    key == "compressor" && p.get("Detector").copied().unwrap_or(0.0) == 0.0
}

fn merge(base: &mut Table, over: Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(Value::Table(b)), Value::Table(o)) => merge(b, o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

fn sub<'t>(t: &'t mut Table, key: &str) -> Result<&'t mut Table> {
    t.entry(key.to_string())
        .or_insert_with(|| Value::Table(Table::new()))
        .as_table_mut()
        .ok_or_else(|| anyhow!("«{key}» is not a table in the map's static part"))
}

/// The whole conversion: a snapshot and its map → a style table and a theme.
pub fn style_from_snapshot(snap: &Snapshot, map: &SnapMap, ranges: Ranges) -> Result<Output> {
    let mut c = Ctx::new(snap, map, ranges)?;
    let mut st = Table::new();
    st.insert("name".into(), Value::String(map.name.clone()));
    st.insert("description".into(), Value::String(map.description.clone()));
    let mode = if c.key.minor() { "minor" } else { "major" };
    for (role, sec) in &map.sections {
        let r = snap.region(sec)?;
        let prog = c.progression(r)?;
        let p = sub(&mut st, "progressions")?;
        sub(p, mode)?.insert(role.clone(), prog);
    }
    let kick = snap.track(&map.tracks.kick)?;
    let kicks = &snap
        .notes
        .get(&kick.i.to_string())
        .map(|n| n.starts.clone())
        .unwrap_or_default();
    let bass_t = snap.track(&map.tracks.bass)?;
    let bass_on: Vec<f64> = snap.notes_of(bass_t).iter().map(|n| n[0]).collect();
    let mut drums = Table::new();
    for (lvl, sec) in &map.levels {
        let r = snap.region(sec)?;
        let bass = c.rhythm(&bass_on, r, 4.0);
        sub(&mut st, "bass")?.insert(
            lvl.clone(),
            list(&if bass.is_empty() { vec![0.0] } else { bass }),
        );
        let k = c.rhythm(kicks, r, 8.0);
        let mut d = Table::new();
        d.insert(
            "kick".into(),
            list(&if k.is_empty() { vec![0.0] } else { k }),
        );
        for (name, src) in [("hat", &map.hats), ("open", &map.open)] {
            if let Some(h) = src.get(lvl).filter(|h| !h.is_empty()) {
                d.insert(name.into(), list(h));
            }
        }
        drums.insert(lvl.clone(), Value::Table(d));
    }
    st.insert("drums".into(), Value::Table(drums));
    let mut rhythms = c.melody_rhythms()?;
    if rhythms.is_empty() {
        rhythms = vec![vec![1.0; 4]];
    }
    let rh = rhythms.iter().map(|r| list(r)).collect();
    let mut mel = Table::new();
    mel.insert("rhythms".into(), Value::Array(rh));
    st.insert("melody".into(), Value::Table(mel));
    let fig = c.figure()?;
    if !fig.is_empty() {
        let rows = fig.iter().map(|r| list(r)).collect();
        sub(&mut st, "figures")?.insert(map.figure.layer.clone(), Value::Array(rows));
    }
    let tx = map.textures.iter().map(|(k, v)| {
        (
            k.clone(),
            Value::Array(v.iter().cloned().map(Value::String).collect()),
        )
    });
    st.insert("textures".into(), Value::Table(tx.collect()));
    palette(&mut c, &mut st, kick)?;
    let mut mix = Table::new();
    mix.insert("lufs".into(), f(map.lufs));
    mix.insert("riser_bars".into(), Value::Integer(map.riser_bars as i64));
    mix.insert("pump".into(), params_value(&c.pump()?));
    mix.insert("riser".into(), Value::Table(c.riser()?));
    mix.insert("master".into(), c.master()?);
    st.insert("mix".into(), Value::Table(mix));
    let theme = theme_json(&mut c)?;
    let mut style = map.static_style.clone();
    merge(&mut style, st);
    Ok(Output {
        style,
        theme,
        skipped: c.skipped.into_iter().collect(),
    })
}

fn palette(c: &mut Ctx, st: &mut Table, kick: &Track) -> Result<()> {
    let keyed: BTreeSet<String> = kick.sends.iter().map(|s| s.dst.clone()).collect();
    let mut pal = Table::new();
    let drums = Table::from_iter([
        ("instrument".to_string(), Value::String("drum".into())),
        ("preset".to_string(), Value::Integer(0)),
        ("gain_db".to_string(), f(db(kick.vol))),
    ]);
    pal.insert(
        "drums".into(),
        Value::Table(Table::from_iter([("any".to_string(), Value::Table(drums))])),
    );
    let map = c.map;
    for (layer, prefix) in &map.layers {
        let mut v = c.voice(prefix, &keyed)?;
        if let Some(extra) = map.stack.get(layer) {
            let mut s = c.voice(extra, &keyed)?;
            s.remove("pump");
            v.insert("also".into(), Value::Array(vec![Value::Table(s)]));
        }
        pal.insert(
            layer.clone(),
            Value::Table(Table::from_iter([("any".to_string(), Value::Table(v))])),
        );
    }
    st.insert("palette".into(), Value::Table(pal));
    Ok(())
}

fn theme_json(c: &mut Ctx) -> Result<Json> {
    let r = c.snap.region(&c.map.theme.section)?;
    let names: Vec<String> = c.chords_in(r)?.into_iter().map(|ch| ch.name).collect();
    let bpm = c.snap.tempo.first().map(|p| p[1]).unwrap_or(120.0);
    Ok(serde_json::json!({
        "name": c.map.name,
        "key": c.key.tonic,
        "mode": c.key.mode,
        "bpm": bpm.round() as i64,
        "chords": names.into_iter().take(c.map.theme.chords).collect::<Vec<_>>(),
    }))
}

/// The CLI: read a snapshot and a map, write the style and the theme.
pub fn run(
    snapshot: &str,
    map: &str,
    chain: &str,
    out: Option<&str>,
    theme_out: Option<&str>,
) -> Result<()> {
    let snap: Snapshot = serde_json::from_str(
        &std::fs::read_to_string(snapshot).with_context(|| snapshot.to_string())?,
    )
    .with_context(|| format!("{snapshot}: not a REAPER snapshot"))?;
    let m: SnapMap =
        toml::from_str(&std::fs::read_to_string(map).with_context(|| map.to_string())?)
            .with_context(|| format!("{map}: not a snapshot map"))?;
    let o = style_from_snapshot(&snap, &m, Ranges::from_chain(chain))?;
    let text = toml::to_string(&o.style)?;
    match out {
        Some(p) => {
            std::fs::write(p, &text)?;
            println!("{p}");
        }
        None => print!("{text}"),
    }
    if let Some(p) = theme_out {
        std::fs::write(p, format!("{}\n", serde_json::to_string(&o.theme)?))?;
        println!("{p} {}", o.theme["chords"]);
    }
    for s in &o.skipped {
        eprintln!("skipped: {s}");
    }
    Ok(())
}
