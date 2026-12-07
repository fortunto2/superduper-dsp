//! REAPER `.rpp` export / import / diff, no REAPER needed (plain text).
//!
//! | Ours        | REAPER                                                  |
//! |-------------|---------------------------------------------------------|
//! | Pattern     | pooled MIDI source (`POOLEDEVTS` guid)                  |
//! | Clip        | media item (`POSITION`, `LENGTH`, `LOOP 1`, `SOFFS`)    |
//! | Lane        | track `<section>-<layer>` in a folder track per layer   |
//! | Section     | region (name = section id)                              |
//! | Marker      | marker, `♪` musical (beat) / `▶` film (seconds)         |
//! | Tempo map   | `TEMPO` + `TEMPOENVEX` PT lines                         |
//! | Arrangement | project; our meaning as JSON in the project `<NOTES>`   |
//!
//! Every chunk we read keeps a template: the lines as REAPER wrote them, with
//! our fields as `@SLOT` lines. A slot whose value we would still write the
//! same way as at import is written back with REAPER's own bytes; anything we
//! do not model (FX chains, envelopes, foreign tracks) passes through untouched.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::commands::Command;
use crate::model::*;
use crate::tempo::{parse_sig, Shape, TempoMap, TempoPoint};
use crate::theory::Key;

pub const PPQ: f64 = 960.0;
const IND: &str = "  ";
/// Velocity of chord triads written for a chords-only harmony pattern.
const CHORD_VEL: u8 = 80;

// ---------- small helpers ----------

pub fn guid_of(s: &str) -> String {
    let mut a = crate::generate::Rng::new(0x5eed, s);
    let (x, y) = (a.next(), a.next());
    let h = format!("{x:016X}{y:016X}");
    format!(
        "{{{}-{}-{}-{}-{}}}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

fn num(x: f64) -> String {
    let s = format!("{x:.14}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

fn quote(s: &str) -> String {
    if s.contains('"') {
        format!("'{s}'")
    } else {
        format!("\"{s}\"")
    }
}

fn indent_of(l: &str) -> &str {
    &l[..l.len() - l.trim_start().len()]
}

/// Split a REAPER line into tokens, honouring "…" / '…' quoting.
fn tokens(l: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut q: Option<char> = None;
    let mut had = false;
    for c in l.trim().chars() {
        match q {
            Some(qc) if c == qc => {
                q = None;
            }
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' || c == '`' => {
                q = Some(c);
                had = true;
            }
            None if c.is_whitespace() => {
                if !cur.is_empty() || had {
                    out.push(std::mem::take(&mut cur));
                    had = false;
                }
            }
            None => cur.push(c),
        }
    }
    if !cur.is_empty() || had {
        out.push(cur);
    }
    out
}

/// Index of the `>` closing the chunk that opens at `i`.
fn chunk_end(lines: &[&str], i: usize) -> usize {
    let mut depth = 0;
    for (j, l) in lines.iter().enumerate().skip(i) {
        let t = l.trim();
        if t.starts_with('<') {
            depth += 1;
        } else if t == ">" {
            depth -= 1;
            if depth == 0 {
                return j;
            }
        }
    }
    lines.len() - 1
}

fn notes_chunk(json: &str) -> Vec<String> {
    vec!["<NOTES 0 2".into(), format!("{IND}|{json}"), ">".into()]
}

fn notes_text(lines: &[&str]) -> String {
    lines
        .iter()
        .filter_map(|l| l.trim_start().strip_prefix('|'))
        .collect::<Vec<_>>()
        .join("\n")
}

fn meaning(v: &impl serde::Serialize) -> Value {
    let mut v = serde_json::to_value(v).unwrap_or(Value::Null);
    strip(&mut v);
    v
}

/// Drop what only the editor view needs (templates, raw bytes) from meaning.
fn strip(v: &mut Value) {
    match v {
        Value::Object(m) => {
            if let Some(Value::Object(r)) = m.get_mut("reaper") {
                r.remove("template");
                r.remove("raw");
                r.remove("gen");
                r.remove("tracks");
            }
            for x in m.values_mut() {
                strip(x);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(strip),
        _ => {}
    }
}

// ---------- the editor view of an arrangement ----------

/// One chunk of ours: its slot texts and, when it was read from a file, its
/// template and the bytes REAPER wrote for each slot.
#[derive(Clone, Debug, Default)]
struct View {
    template: Option<String>,
    raw: BTreeMap<String, String>,
    gen: BTreeMap<String, String>,
}

impl View {
    fn of(r: Option<&ReaperIds>) -> View {
        let Some(r) = r else { return View::default() };
        let map = |k: &str| -> BTreeMap<String, String> {
            r.extra
                .get(k)
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default()
        };
        View {
            template: r.template.clone(),
            raw: map("raw"),
            gen: map("gen"),
        }
    }
    /// Lines of the chunk: the template with slots filled.
    fn render(
        &self,
        default: &[&str],
        slots: &BTreeMap<String, Vec<String>>,
        extra_after: &str,
    ) -> Vec<String> {
        let tpl: Vec<String> = match &self.template {
            Some(t) => t.lines().map(String::from).collect(),
            None => default.iter().map(|s| s.to_string()).collect(),
        };
        let mut seen = std::collections::BTreeSet::new();
        let mut out = vec![];
        for l in &tpl {
            let t = l.trim_start();
            if let Some(key) = t.strip_prefix('@') {
                let ind = indent_of(l);
                seen.insert(key.to_string());
                let now = slots.get(key).cloned().unwrap_or_default();
                let joined = now.join("\n");
                let text: Vec<String> = match (self.raw.get(key), self.gen.get(key)) {
                    (Some(raw), Some(g)) if *g == joined => {
                        if raw.is_empty() {
                            vec![]
                        } else {
                            raw.lines().map(String::from).collect()
                        }
                    }
                    _ => now.into_iter().map(|x| format!("{ind}{x}")).collect(),
                };
                out.extend(text);
                if key == extra_after {
                    for (k, v) in slots {
                        if !seen.contains(k)
                            && !tpl.iter().any(|l| l.trim_start() == format!("@{k}"))
                        {
                            out.extend(v.iter().map(|x| format!("{ind}{x}")));
                            seen.insert(k.clone());
                        }
                    }
                }
            } else {
                out.push(l.clone());
            }
        }
        out
    }
}

struct Ctx<'a> {
    arr: &'a Arrangement,
    starts: Vec<u32>,
}

impl Ctx<'_> {
    fn sec_beats(&self, i: usize) -> f64 {
        self.arr.tempo.bar_to_beats(self.starts[i])
    }
    fn secs(&self, qn: f64) -> f64 {
        self.arr.tempo.beats_to_secs(qn)
    }
}

/// The pool guid an item plays: the pattern's own in its home key, a derived
/// one where the section key or the clip's transposition differ.
fn pool_of(arr: &Arrangement, p: &Pattern, key: &Key, transpose: i32) -> (String, bool) {
    let home = home_key(arr, &p.id);
    let g = p
        .reaper
        .as_ref()
        .and_then(|r| r.guid.clone())
        .unwrap_or_else(|| guid_of(&format!("pool:{}", p.id)));
    if home.as_ref().is_none_or(|h| h == key) && transpose == 0 {
        (g, true)
    } else {
        (
            guid_of(&format!("pool:{}:{}:{}", p.id, key.label(), transpose)),
            false,
        )
    }
}

fn home_key(arr: &Arrangement, pid: &str) -> Option<Key> {
    for s in &arr.sections {
        for clips in s.lanes.values() {
            for c in clips {
                if c.pattern == pid && c.transpose == 0 {
                    return Some(arr.key_of(s));
                }
            }
        }
    }
    None
}

fn events(p: &Pattern, key: &Key, transpose: i32) -> Vec<String> {
    let drums = p.layer == "drums";
    let ch: u8 = if drums { 9 } else { 0 };
    let mut ev: Vec<(i64, u8, u8, u8, u8)> = vec![];
    for n in &crate::model::sounding_notes(p, key, CHORD_VEL) {
        let pitch = match n.gm {
            Some(g) => g as i32,
            None => pitch_of(key, &p.layer, n.deg + transpose, n.acc),
        }
        .clamp(0, 127) as u8;
        let a = (n.beat * PPQ).round() as i64;
        let b = ((n.beat + n.dur) * PPQ).round().max(a as f64 + 1.0) as i64;
        ev.push((a, 1, 0x90 | ch, pitch, n.vel.max(1)));
        ev.push((b, 0, 0x80 | ch, pitch, 0));
    }
    ev.sort_by_key(|e| (e.0, e.1, e.3));
    let end = (p.beats() * PPQ).round() as i64;
    let mut out = vec![];
    let mut last = 0;
    for (t, _, st, a, b) in ev {
        out.push(format!("E {} {st:02x} {a:02x} {b:02x}", t - last));
        last = t;
    }
    out.push(format!("E {} b{ch:x} 7b 00", (end - last).max(0)));
    out
}

fn item_slots(cx: &Ctx, si: usize, layer: &str, c: &Clip) -> BTreeMap<String, Vec<String>> {
    let arr = cx.arr;
    let s = &arr.sections[si];
    let mut m = BTreeMap::new();
    let Some(p) = arr.patterns.get(&c.pattern) else {
        return m;
    };
    let key = arr.key_of(s);
    let start = cx.sec_beats(si) + c.at;
    let len = arr.clip_beats(c, cx.starts[si]);
    let t0 = cx.secs(start);
    m.insert("POSITION".into(), vec![format!("POSITION {}", num(t0))]);
    m.insert(
        "LENGTH".into(),
        vec![format!("LENGTH {}", num(cx.secs(start + len) - t0))],
    );
    m.insert("LOOP".into(), vec!["LOOP 1".into()]);
    if c.offset != 0.0 {
        let bpm = arr.tempo.bpm_at_beats(start);
        m.insert(
            "SOFFS".into(),
            vec![format!("SOFFS {}", num(c.offset * 60.0 / bpm))],
        );
    }
    let r = c.reaper.clone().unwrap_or_default();
    m.insert(
        "IGUID".into(),
        vec![format!("IGUID {}", r.iguid.unwrap_or_default())],
    );
    m.insert(
        "GUID".into(),
        vec![format!("GUID {}", r.guid.unwrap_or_default())],
    );
    m.insert("NAME".into(), vec![format!("NAME {}", quote(&p.id))]);
    let mut clip_meaning = meaning(c);
    if let Value::Object(o) = &mut clip_meaning {
        o.insert("section".into(), json!(s.id));
        o.insert("layer".into(), json!(layer));
        o.remove("reaper");
        o.remove("at");
    }
    m.insert("NOTES".into(), notes_chunk(&clip_meaning.to_string()));
    let (pool, _) = pool_of(arr, p, &key, c.transpose);
    m.insert(
        "HASDATA".into(),
        vec![format!("HASDATA 1 {} QN", PPQ as u32)],
    );
    m.insert("POOLEDEVTS".into(), vec![format!("POOLEDEVTS {pool}")]);
    m.insert("EVENTS".into(), events(p, &key, c.transpose));
    m
}

const ITEM_DEFAULT: [&str; 14] = [
    "<ITEM",
    "  @POSITION",
    "  @LENGTH",
    "  @LOOP",
    "  @SOFFS",
    "  @IGUID",
    "  @GUID",
    "  @NAME",
    "  @NOTES",
    "  <SOURCE MIDIPOOL",
    "    @HASDATA",
    "    @POOLEDEVTS",
    "    @EVENTS",
    "  >",
];

fn item_lines(cx: &Ctx, si: usize, layer: &str, c: &Clip) -> Vec<String> {
    let mut d: Vec<&str> = ITEM_DEFAULT.to_vec();
    d.push(">");
    View::of(c.reaper.as_ref()).render(&d, &item_slots(cx, si, layer, c), "LENGTH")
}

struct TrackDef {
    name: String,
    folder: bool,
    isbus: String,
    items: Vec<(usize, String, Clip)>,
}

fn track_defs(arr: &Arrangement) -> Vec<TrackDef> {
    let mut layers: Vec<String> = LAYERS.iter().map(|s| s.to_string()).collect();
    for s in &arr.sections {
        for l in s.lanes.keys() {
            if !layers.contains(l) {
                layers.push(l.clone());
            }
        }
    }
    let mut out = vec![];
    for l in layers {
        let lanes: Vec<(usize, &Section)> = arr
            .sections
            .iter()
            .enumerate()
            .filter(|(_, s)| s.lanes.get(&l).is_some_and(|c| !c.is_empty()))
            .collect();
        if lanes.is_empty() {
            continue;
        }
        out.push(TrackDef {
            name: l.clone(),
            folder: true,
            isbus: "ISBUS 1 1".into(),
            items: vec![],
        });
        let n = lanes.len();
        for (k, (i, s)) in lanes.into_iter().enumerate() {
            let items = s.lanes[&l]
                .iter()
                .map(|c| (i, l.clone(), c.clone()))
                .collect();
            out.push(TrackDef {
                name: format!("{}-{l}", s.id),
                folder: false,
                isbus: if k + 1 == n {
                    "ISBUS 2 -1".into()
                } else {
                    "ISBUS 0 0".into()
                },
                items,
            });
        }
    }
    out
}

fn track_views(arr: &Arrangement) -> BTreeMap<String, ReaperIds> {
    arr.reaper
        .as_ref()
        .and_then(|r| r.extra.get("tracks"))
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn track_lines(cx: &Ctx, t: &TrackDef, views: &BTreeMap<String, ReaperIds>) -> Vec<String> {
    let r = views.get(&t.name);
    let guid = r
        .and_then(|r| r.guid.clone())
        .unwrap_or_else(|| guid_of(&format!("track:{}", t.name)));
    let mut slots = BTreeMap::new();
    slots.insert("HEAD".into(), vec![format!("<TRACK {guid}")]);
    slots.insert("NAME".into(), vec![format!("NAME {}", quote(&t.name))]);
    slots.insert("ISBUS".into(), vec![t.isbus.clone()]);
    let mut items = vec![];
    for (si, layer, c) in &t.items {
        items.extend(item_lines(cx, *si, layer, c));
    }
    slots.insert("ITEMS".into(), items);
    let _ = t.folder;
    View::of(r).render(
        &["@HEAD", "  @NAME", "  @ISBUS", "  @ITEMS", ">"],
        &slots,
        "",
    )
}

fn sig_code(sig: &str) -> Option<u32> {
    parse_sig(sig).ok().map(|(n, d)| (d << 16) | n)
}

fn region_color(role: &str) -> u32 {
    let h = role
        .bytes()
        .fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    0x0100_0000 | (h & 0x00ff_ffff)
}

fn project_slots(
    cx: &Ctx,
    tracks: &[TrackDef],
    views: &BTreeMap<String, ReaperIds>,
) -> BTreeMap<String, Vec<String>> {
    let arr = cx.arr;
    let mut m = BTreeMap::new();
    m.insert(
        "NOTES".into(),
        notes_chunk(
            &json!({"opensoundtrack": arr.opensoundtrack, "soundtrack": meaning(arr)}).to_string(),
        ),
    );
    let first = arr.tempo.points.first();
    let sig0 = arr.tempo.sig_at_bar(0);
    m.insert(
        "TEMPO".into(),
        vec![format!(
            "TEMPO {} {} {}",
            num(first.map(|p| p.bpm).unwrap_or(120.0)),
            sig0.0,
            sig0.1
        )],
    );
    let mut env = vec!["<TEMPOENVEX".to_string(), format!("{IND}ACT 1 -1")];
    for p in &arr.tempo.points {
        let shape = match p.shape {
            Shape::Step => 1,
            Shape::Linear => 0,
            Shape::Curve => 2,
        };
        let t = arr.tempo.beats_to_secs(arr.tempo.point_beats(p));
        let mut l = format!("{IND}PT {} {} {shape}", num(t), num(p.bpm));
        if let Some(c) = p.sig.as_deref().and_then(sig_code) {
            l += &format!(" {c}");
        }
        env.push(l);
    }
    env.push(">".into());
    m.insert("TEMPOENVEX".into(), env);
    let mut mk = vec![];
    for (i, s) in arr.sections.iter().enumerate() {
        let a = cx.secs(cx.sec_beats(i));
        let b = cx.secs(arr.tempo.bar_to_beats(cx.starts[i] + s.bars));
        mk.push(format!(
            "MARKER {} {} {} 1 {}",
            i + 1,
            num(a),
            quote(&s.id),
            region_color(&s.role)
        ));
        mk.push(format!("MARKER {} {} \"\" 1", i + 1, num(b)));
    }
    let mut k = 0;
    for m_ in arr.markers.iter().filter(|m| !m.id.starts_with("m-")) {
        let (tag, t) = match (&m_.kind, m_.beat, m_.secs) {
            (MarkerKind::Music, Some(b), _) => ("♪", cx.secs(b)),
            (MarkerKind::Film, _, Some(s)) => ("▶", s),
            _ => continue,
        };
        k += 1;
        mk.push(format!(
            "MARKER {k} {} {} 0",
            num(t),
            quote(&format!("{tag}{}", m_.name))
        ));
    }
    m.insert("MARKERS".into(), mk);
    for t in tracks {
        m.insert(
            format!("TRACK:{}", t.name),
            track_lines(cx, t, views)
                .into_iter()
                .map(|l| l.to_string())
                .collect(),
        );
    }
    m
}

/// Give every entity its REAPER ids (stable, derived from our ids) before export.
pub fn assign_ids(arr: &mut Arrangement) {
    for p in arr.patterns.values_mut() {
        let r = p.reaper.get_or_insert_with(Default::default);
        if r.guid.is_none() {
            r.guid = Some(guid_of(&format!("pool:{}", p.id)));
        }
    }
    for s in arr.sections.iter_mut() {
        let sid = s.id.clone();
        for (layer, clips) in s.lanes.iter_mut() {
            for (k, c) in clips.iter_mut().enumerate() {
                let r = c.reaper.get_or_insert_with(Default::default);
                if r.guid.is_none() {
                    r.guid = Some(guid_of(&format!("item:{sid}:{layer}:{k}:{}", c.pattern)));
                    r.iguid = Some(guid_of(&format!("iguid:{sid}:{layer}:{k}:{}", c.pattern)));
                }
            }
        }
    }
}

/// The project text. Assigns REAPER ids first (stored back into `arr`).
pub fn export(arr: &mut Arrangement) -> String {
    assign_ids(arr);
    let cx = Ctx {
        arr,
        starts: arr.section_bars(),
    };
    let tracks = track_defs(arr);
    let views = track_views(arr);
    let slots = project_slots(&cx, &tracks, &views);
    let mut default: Vec<String> = vec![
        "<REAPER_PROJECT 0.1 \"7.0/soundtrack\" 0".into(),
        "  @NOTES".into(),
        "  @TEMPO".into(),
        "  @TEMPOENVEX".into(),
        "  @MARKERS".into(),
    ];
    for t in &tracks {
        default.push(format!("  @TRACK:{}", t.name));
    }
    default.push(">".into());
    let d: Vec<&str> = default.iter().map(String::as_str).collect();
    let view = View::of(arr.reaper.as_ref());
    // tracks added since import go after the last track we know
    let last_track = view.template.as_ref().and_then(|t| {
        t.lines()
            .filter_map(|l| l.trim_start().strip_prefix("@TRACK:").map(String::from))
            .last()
    });
    let mut lines = view.render(&d, &slots, "");
    if view.template.is_some() {
        let tpl = view.template.clone().unwrap_or_default();
        let missing: Vec<&TrackDef> = tracks
            .iter()
            .filter(|t| {
                !tpl.lines()
                    .any(|l| l.trim_start() == format!("@TRACK:{}", t.name))
            })
            .collect();
        if !missing.is_empty() {
            let at = match &last_track {
                Some(name) => {
                    let mut idx = lines.len() - 1;
                    let head = format!("NAME {}", quote(name));
                    if let Some(p) = lines.iter().position(|l| l.trim() == head) {
                        let start = lines[..p]
                            .iter()
                            .rposition(|l| l.trim_start().starts_with("<TRACK"))
                            .unwrap_or(p);
                        let ls: Vec<&str> = lines.iter().map(String::as_str).collect();
                        idx = chunk_end(&ls, start) + 1;
                    }
                    idx
                }
                None => lines.len() - 1,
            };
            let mut add = vec![];
            for t in missing {
                add.extend(
                    track_lines(&cx, t, &views)
                        .into_iter()
                        .map(|l| format!("{IND}{l}")),
                );
            }
            lines.splice(at..at, add);
        }
    }
    let mut s = lines.join("\n");
    s.push('\n');
    s
}

// ---------- import ----------

/// What an import found: the arrangement, the commands that turn the
/// exported state into it, and what had to be interpreted.
pub struct Imported {
    pub arrangement: Arrangement,
    pub commands: Vec<Command>,
    pub notes: Vec<String>,
}

/// Lines of a chunk (relative indentation), known lines replaced by slots.
fn templatize(
    lines: &[&str],
    start: usize,
    end: usize,
    slot_of: &dyn Fn(usize, &str, &[String]) -> Option<String>,
) -> (String, BTreeMap<String, String>) {
    let base = indent_of(lines[start]).len();
    let mut tpl = vec![];
    let mut raw: BTreeMap<String, String> = BTreeMap::new();
    let mut ctx: Vec<String> = vec![];
    let mut i = start;
    while i <= end {
        let l = lines[i];
        let rel = if l.len() >= base {
            &l[base.min(l.len() - l.trim_start().len())..]
        } else {
            l
        };
        let t = l.trim();
        if let Some(key) = slot_of(i, t, &ctx) {
            let chunk = t.starts_with('<');
            let last = if chunk { chunk_end(lines, i) } else { i };
            let text: Vec<&str> = lines[i..=last]
                .iter()
                .map(|x| &x[base.min(indent_of(x).len())..])
                .collect();
            let ind = indent_of(rel);
            let e = raw.entry(key.clone()).or_default();
            let fresh = !tpl
                .iter()
                .any(|x: &String| x.trim_start() == format!("@{key}"));
            if !e.is_empty() {
                e.push('\n');
            }
            e.push_str(&text.join("\n"));
            if fresh {
                tpl.push(format!("{ind}@{key}"));
            }
            i = last + 1;
            continue;
        }
        if i != start && i != end {
            if t.starts_with('<') {
                ctx.push(
                    t.split_whitespace()
                        .next()
                        .unwrap_or("")
                        .trim_start_matches('<')
                        .to_string(),
                );
            } else if t == ">" {
                ctx.pop();
            }
        }
        tpl.push(rel.to_string());
        i += 1;
    }
    (tpl.join("\n"), raw)
}

fn parse_events(lines: &[&str]) -> Vec<(i64, u8, u8, u8)> {
    let mut t = 0i64;
    let mut out = vec![];
    for l in lines {
        let tk = tokens(l);
        if tk.len() >= 5 && (tk[0] == "E" || tk[0] == "e") {
            t += tk[1].parse::<i64>().unwrap_or(0);
            let b = |s: &str| u8::from_str_radix(s, 16).unwrap_or(0);
            out.push((t, b(&tk[2]), b(&tk[3]), b(&tk[4])));
        }
    }
    out
}

fn notes_from_events(
    ev: &[(i64, u8, u8, u8)],
    layer: &str,
    key: &Key,
    transpose: i32,
) -> Vec<PNote> {
    let mut on: BTreeMap<u8, Vec<(i64, u8)>> = BTreeMap::new();
    let mut out = vec![];
    let r6 = |x: f64| (x * 1e6).round() / 1e6;
    for &(t, st, a, b) in ev {
        let hi = st & 0xf0;
        if hi == 0x90 && b > 0 {
            on.entry(a).or_default().push((t, b));
        } else if hi == 0x80 || hi == 0x90 {
            if let Some(v) = on.get_mut(&a).filter(|v| !v.is_empty()) {
                let (t0, vel) = v.remove(0);
                let (beat, dur) = (r6(t0 as f64 / PPQ), r6((t - t0) as f64 / PPQ));
                if layer == "drums" {
                    out.push(PNote {
                        beat,
                        dur,
                        deg: 0,
                        acc: 0,
                        vel,
                        gm: Some(a),
                    });
                } else {
                    let (deg, acc) = key.to_degree(a as i32 - layer_base(layer) - key.pc());
                    out.push(PNote {
                        beat,
                        dur,
                        deg: deg - transpose,
                        acc,
                        vel,
                        gm: None,
                    });
                }
            }
        }
    }
    out.sort_by(|x, y| {
        x.beat
            .total_cmp(&y.beat)
            .then(x.gm.cmp(&y.gm))
            .then(x.deg.cmp(&y.deg))
    });
    out
}

/// Same sounding notes: compared by pitch, so two spellings of one pitch
/// (degree 3 vs degree 2 sharp) are equal.
fn same_notes(a: &[PNote], b: &[PNote], key: &Key) -> bool {
    let k = |v: &[PNote]| {
        let mut x: Vec<(i64, i64, i32, u8, Option<u8>)> = v
            .iter()
            .map(|n| {
                (
                    (n.beat * 1e6).round() as i64,
                    (n.dur * 1e6).round() as i64,
                    if n.gm.is_some() {
                        0
                    } else {
                        key.degree_semis(n.deg) + n.acc
                    },
                    n.vel,
                    n.gm,
                )
            })
            .collect();
        x.sort();
        x
    };
    k(a) == k(b)
}

/// Read a project. Our meaning comes from its `<NOTES>`; positions, notes,
/// regions, markers and tempo from REAPER's own fields, so what the human
/// did in REAPER wins and nothing they did is dropped.
pub fn import(text: &str) -> anyhow::Result<Imported> {
    let lines: Vec<&str> = text.lines().collect();
    let root = lines
        .iter()
        .position(|l| l.trim_start().starts_with("<REAPER_PROJECT"))
        .ok_or_else(|| anyhow::anyhow!("not a REAPER project"))?;
    let root_end = chunk_end(&lines, root);
    let mut said = vec![];
    // our meaning, as exported
    let mut old: Option<Arrangement> = None;
    let mut i = root + 1;
    let mut top: Vec<(usize, usize)> = vec![];
    while i < root_end {
        let t = lines[i].trim();
        let end = if t.starts_with('<') {
            chunk_end(&lines, i)
        } else {
            i
        };
        top.push((i, end));
        i = end + 1;
    }
    for &(a, b) in &top {
        if lines[a].trim().starts_with("<NOTES") {
            let txt = notes_text(&lines[a + 1..b]);
            if let Ok(v) = serde_json::from_str::<Value>(&txt) {
                if let Some(s) = v.get("soundtrack") {
                    old = serde_json::from_value(s.clone()).ok();
                }
            }
        }
    }
    let old = old.unwrap_or_else(|| {
        // a project we did not write: guess the key from its MIDI, not "C"
        let mut pitched = vec![];
        for l in &lines {
            let tk = tokens(l);
            if tk.len() >= 5 && (tk[0] == "E" || tk[0] == "e") {
                let st = u8::from_str_radix(&tk[2], 16).unwrap_or(0);
                let vel = u8::from_str_radix(&tk[4], 16).unwrap_or(0);
                if st & 0xf0 == 0x90 && st & 0x0f != 9 && vel > 0 {
                    pitched.push((u8::from_str_radix(&tk[3], 16).unwrap_or(0) as i32, 1.0));
                }
            }
        }
        let key = crate::theory::estimate_key(&pitched).unwrap_or_else(|| Key::new("C", "major"));
        said.push(format!(
            "no soundtrack meaning in the project notes: everything read as new, key {} {} estimated from {} MIDI notes",
            key.tonic, key.mode, pitched.len()
        ));
        Arrangement::new("imported", key, 120.0)
    });
    // tempo
    let mut pts: Vec<(f64, f64, i32, Option<u32>)> = vec![];
    let mut tempo_line: Option<(f64, u32, u32)> = None;
    for &(a, b) in &top {
        let t = lines[a].trim();
        if t.starts_with("TEMPO ") {
            let tk = tokens(t);
            tempo_line = Some((
                tk[1].parse().unwrap_or(120.0),
                tk.get(2).and_then(|x| x.parse().ok()).unwrap_or(4),
                tk.get(3).and_then(|x| x.parse().ok()).unwrap_or(4),
            ));
        }
        if t.starts_with("<TEMPOENVEX") {
            for l in &lines[a + 1..b] {
                let tk = tokens(l);
                if tk.first().map(String::as_str) == Some("PT") && tk.len() >= 3 {
                    pts.push((
                        tk[1].parse().unwrap_or(0.0),
                        tk[2].parse().unwrap_or(120.0),
                        tk.get(3).and_then(|x| x.parse().ok()).unwrap_or(1),
                        tk.get(4).and_then(|x| x.parse().ok()),
                    ));
                }
            }
        }
    }
    let tempo = tempo_from_pts(&pts, tempo_line);
    // regions and markers
    let mut regions: BTreeMap<u32, (f64, Option<f64>, String)> = BTreeMap::new();
    let mut markers: Vec<(f64, String)> = vec![];
    for &(a, _) in &top {
        let tk = tokens(lines[a]);
        if tk.first().map(String::as_str) == Some("MARKER") && tk.len() >= 5 {
            let idx: u32 = tk[1].parse().unwrap_or(0);
            let pos: f64 = tk[2].parse().unwrap_or(0.0);
            let flags: u32 = tk[4].parse().unwrap_or(0);
            if flags & 1 == 1 {
                let e = regions.entry(idx).or_insert((pos, None, tk[3].clone()));
                if tk[3].is_empty() && e.0 != pos {
                    e.1 = Some(pos);
                }
            } else {
                markers.push((pos, tk[3].clone()));
            }
        }
    }
    let r6 = |x: f64| (x * 1e6).round() / 1e6;
    let mut regs: Vec<(f64, f64, String)> = regions
        .into_values()
        .map(|(a, b, n)| (a, b.unwrap_or(a), n))
        .collect();
    regs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut arr = old.clone();
    arr.tempo = tempo.clone();
    let mut sections = vec![];
    for (a, b, name) in &regs {
        let (ba, _) = tempo.beats_to_bar(r6(tempo.secs_to_beats(*a)));
        let (bb, _) = tempo.beats_to_bar(r6(tempo.secs_to_beats(*b)));
        let mut s = old.section(name).cloned().unwrap_or_else(|| {
            // the vocabulary reads «Припев 1 · …» as chorus; an unknown name stays its own role
            let role = crate::vocab::parse_region(name)
                .map(|(r, _)| r.id.to_string())
                .unwrap_or_else(|| name.clone());
            said.push(format!(
                "region «{name}» is new: a section with role {role}"
            ));
            Section {
                id: name.clone(),
                energy: crate::vocab::energy(&role),
                role,
                bars: 1,
                energy_label: String::new(),
                key: None,
                lanes: BTreeMap::new(),
                reaper: None,
                extra: Default::default(),
            }
        });
        s.bars = bb.saturating_sub(ba).max(1);
        s.lanes = BTreeMap::new();
        sections.push(s);
    }
    // a project that never saw us: one section per region, else one for all
    let foreign = old.sections.is_empty();
    if foreign && sections.is_empty() {
        sections.push(Section {
            id: "imported".into(),
            role: "verse".into(),
            bars: 1,
            energy: 0.6,
            energy_label: String::new(),
            key: None,
            lanes: BTreeMap::new(),
            reaper: None,
            extra: Default::default(),
        });
    }
    if !sections.is_empty() {
        arr.sections = sections;
    }
    let starts = arr.section_bars();
    // markers: musical by beat, film by second, matched to ours by name in order
    let mut new_markers: Vec<Marker> = old
        .markers
        .iter()
        .filter(|m| m.id.starts_with("m-"))
        .cloned()
        .collect();
    for m in new_markers.iter_mut() {
        if let Some(i) = arr
            .sections
            .iter()
            .position(|s| format!("m-{}", s.id) == m.id)
        {
            m.beat = Some(tempo.bar_to_beats(starts[i]));
        }
    }
    let mut pool_old: Vec<&Marker> = old
        .markers
        .iter()
        .filter(|m| !m.id.starts_with("m-"))
        .collect();
    for (pos, name) in &markers {
        let (kind, bare) = if let Some(n) = name.strip_prefix('♪') {
            (MarkerKind::Music, n)
        } else if let Some(n) = name.strip_prefix('▶') {
            (MarkerKind::Film, n)
        } else {
            (MarkerKind::Film, name.as_str())
        };
        let found = pool_old
            .iter()
            .position(|m| m.name == bare && m.kind == kind);
        let mut m = match found {
            Some(k) => pool_old.remove(k).clone(),
            None => {
                said.push(format!("marker «{name}» is new"));
                Marker {
                    id: format!("rpp-{}", arc_slug(bare)),
                    kind: kind.clone(),
                    name: bare.into(),
                    beat: None,
                    secs: None,
                    reaper: None,
                    extra: Default::default(),
                }
            }
        };
        match kind {
            MarkerKind::Music => m.beat = Some(r6(tempo.secs_to_beats(*pos))),
            MarkerKind::Film => m.secs = Some(*pos),
        }
        new_markers.push(m);
    }
    arr.markers = new_markers;
    // tracks
    let section_ids: Vec<String> = arr.sections.iter().map(|s| s.id.clone()).collect();
    let mut known_layers: Vec<String> = LAYERS.iter().map(|s| s.to_string()).collect();
    for s in &old.sections {
        known_layers.extend(s.lanes.keys().cloned());
    }
    let mut pools: BTreeMap<String, String> = BTreeMap::new(); // pool guid -> pattern id
    for p in old.patterns.values() {
        if let Some(g) = p.reaper.as_ref().and_then(|r| r.guid.clone()) {
            pools.insert(g, p.id.clone());
        }
    }
    let mut alt_pools: BTreeMap<String, String> = BTreeMap::new();
    for s in &old.sections {
        for clips in s.lanes.values() {
            for c in clips {
                if let Some(p) = old.patterns.get(&c.pattern) {
                    let (g, home) = pool_of(&old, p, &old.key_of(s), c.transpose);
                    if !home {
                        alt_pools.insert(g, p.id.clone());
                    }
                }
            }
        }
    }
    let mut patterns_seen: BTreeMap<String, bool> = BTreeMap::new();
    let mut new_patterns: BTreeMap<String, Pattern> = BTreeMap::new();
    let mut track_views: BTreeMap<String, ReaperIds> = BTreeMap::new();
    let mut project_tpl: Vec<String> = vec![];
    let mut project_raw: BTreeMap<String, String> = BTreeMap::new();
    let base = indent_of(lines[root]).len();
    project_tpl.push(lines[root][base..].to_string());
    let mut markers_slot = false;
    for &(a, b) in &top {
        let t = lines[a].trim();
        let rel_ind = &indent_of(lines[a])[base.min(indent_of(lines[a]).len())..];
        let raw_block = lines[a..=b].join("\n");
        let slot = if t.starts_with("<NOTES") {
            Some("NOTES".to_string())
        } else if t.starts_with("TEMPO ") {
            Some("TEMPO".into())
        } else if t.starts_with("<TEMPOENVEX") {
            Some("TEMPOENVEX".into())
        } else if t.starts_with("MARKER ") {
            Some("MARKERS".into())
        } else if t.starts_with("<TRACK") {
            let name = lines[a..=b].iter().find_map(|l| {
                let tk = tokens(l);
                (tk.first().map(String::as_str) == Some("NAME"))
                    .then(|| tk.get(1).cloned().unwrap_or_default())
            });
            let name = name.unwrap_or_default();
            let mut lane = section_ids
                .iter()
                .filter(|sid| name.starts_with(&format!("{sid}-")))
                .max_by_key(|s| s.len())
                .map(|sid| (sid.clone(), name[sid.len() + 1..].to_string()));
            let has_items = lines[a..=b].iter().any(|l| l.trim() == "<ITEM");
            if foreign && lane.is_none() && has_items {
                let drums = lines[a..=b].iter().any(|l| {
                    let tk = tokens(l);
                    (tk.first().map(String::as_str) == Some("E")
                        || tk.first().map(String::as_str) == Some("e"))
                        && tk
                            .get(2)
                            .is_some_and(|st| st.len() == 2 && st.ends_with('9') && st != "b9")
                });
                let layer = if drums {
                    "drums".to_string()
                } else if name.is_empty() {
                    format!("track{}", a)
                } else {
                    arc_slug(&name)
                };
                lane = Some((section_ids.first().cloned().unwrap_or_default(), layer));
                said.push(format!(
                    "track «{name}» read as the {} lane",
                    lane.as_ref().map(|l| l.1.as_str()).unwrap_or("")
                ));
            }
            let is_folder = known_layers.contains(&name)
                && lines[a..=b].iter().any(|l| l.trim() == "ISBUS 1 1");
            if lane.is_some() || is_folder {
                // our track: template + items
                let (tpl, raw) = templatize(&lines, a, b, &|i, t, ctx| {
                    if i == a {
                        return Some("HEAD".into());
                    }
                    if ctx.is_empty() {
                        if t.starts_with("NAME ") {
                            return Some("NAME".into());
                        }
                        if t.starts_with("ISBUS ") {
                            return Some("ISBUS".into());
                        }
                        if t.starts_with("<ITEM") {
                            return Some("ITEMS".into());
                        }
                    }
                    None
                });
                let guid = t.split_whitespace().nth(1).map(String::from);
                let mut ids = ReaperIds {
                    guid,
                    ..Default::default()
                };
                ids.template = Some(tpl);
                ids.extra.insert("raw".into(), json!(raw));
                track_views.insert(name.clone(), ids);
                if let Some((sid, layer)) = lane {
                    let home = arr.sections.iter().position(|s| s.id == sid).unwrap_or(0);
                    let mut j = a + 1;
                    while j < b {
                        let tj = lines[j].trim();
                        if tj.starts_with('<') {
                            let e = chunk_end(&lines, j);
                            if tj.starts_with("<ITEM") {
                                // a foreign item goes to the section (region) it starts in
                                let si = if foreign {
                                    item_section(&lines, j, e, &arr).unwrap_or(home)
                                } else {
                                    home
                                };
                                let clip = read_item(
                                    &lines,
                                    j,
                                    e,
                                    &mut arr,
                                    si,
                                    &layer,
                                    &old,
                                    &pools,
                                    &alt_pools,
                                    &mut patterns_seen,
                                    &mut new_patterns,
                                    &mut said,
                                );
                                if let Some(c) = clip {
                                    arr.sections[si]
                                        .lanes
                                        .entry(layer.clone())
                                        .or_default()
                                        .push(c);
                                }
                            }
                            j = e + 1;
                        } else {
                            j += 1;
                        }
                    }
                }
                Some(format!("TRACK:{name}"))
            } else {
                if !name.is_empty() {
                    said.push(format!("track «{name}» is not ours: kept as it is"));
                }
                None
            }
        } else {
            None
        };
        match slot {
            Some(k) if k == "MARKERS" => {
                if !markers_slot {
                    project_tpl.push(format!("{rel_ind}@MARKERS"));
                    markers_slot = true;
                }
                let e = project_raw.entry(k).or_default();
                if !e.is_empty() {
                    e.push('\n');
                }
                e.push_str(&raw_block);
            }
            Some(k) => {
                project_tpl.push(format!("{rel_ind}@{k}"));
                if !k.starts_with("TRACK:") {
                    project_raw.insert(k, raw_block);
                }
            }
            None => {
                for l in &lines[a..=b] {
                    project_tpl.push(l[base.min(indent_of(l).len())..].to_string());
                }
            }
        }
    }
    project_tpl.push(lines[root_end][base.min(indent_of(lines[root_end]).len())..].to_string());
    for (id, p) in new_patterns {
        arr.patterns.insert(id, p);
    }
    if foreign && arr.sections.len() == 1 {
        // the one section lasts as long as its longest lane
        let end = arr.sections[0]
            .lanes
            .values()
            .flatten()
            .map(|c| c.at + arr.clip_beats(c, 0))
            .fold(0.0, f64::max);
        arr.sections[0].bars = tempo.beats_to_bar(end - 1e-6).0 + 1;
    }
    for s in arr.sections.iter_mut() {
        for clips in s.lanes.values_mut() {
            clips.sort_by(|a, b| a.at.total_cmp(&b.at));
        }
    }
    let mut pr = ReaperIds {
        template: Some(project_tpl.join("\n")),
        ..Default::default()
    };
    pr.extra.insert("raw".into(), json!(project_raw));
    pr.extra.insert(
        "tracks".into(),
        serde_json::to_value(&track_views).unwrap_or_default(),
    );
    arr.reaper = Some(pr);
    arr.refresh_labels();
    record_gen(&mut arr);
    let commands = diff(&old, &arr);
    Ok(Imported {
        arrangement: arr,
        commands,
        notes: said,
    })
}

fn arc_slug(s: &str) -> String {
    crate::arc::slug(s)
}

#[allow(clippy::too_many_arguments)]
/// The section an item starts in, from its POSITION.
fn item_section(lines: &[&str], a: usize, b: usize, arr: &Arrangement) -> Option<usize> {
    let pos: f64 = lines[a..b].iter().find_map(|l| {
        let tk = tokens(l);
        (tk.first().map(String::as_str) == Some("POSITION"))
            .then(|| tk.get(1).and_then(|x| x.parse().ok()))
            .flatten()
    })?;
    let q = arr.tempo.secs_to_beats(pos) + 1e-6;
    let starts = arr.section_bars();
    (0..arr.sections.len())
        .rev()
        .find(|&i| arr.tempo.bar_to_beats(starts[i]) <= q)
}

fn read_item(
    lines: &[&str],
    a: usize,
    b: usize,
    arr: &mut Arrangement,
    si: usize,
    layer: &str,
    old: &Arrangement,
    pools: &BTreeMap<String, String>,
    alt_pools: &BTreeMap<String, String>,
    seen: &mut BTreeMap<String, bool>,
    new_patterns: &mut BTreeMap<String, Pattern>,
    said: &mut Vec<String>,
) -> Option<Clip> {
    let mut f: BTreeMap<String, String> = BTreeMap::new();
    let mut note_meaning: Option<Value> = None;
    let mut pool = String::new();
    let mut ev_lines: Vec<&str> = vec![];
    let mut j = a + 1;
    let mut depth_src = false;
    while j < b {
        let t = lines[j].trim();
        if t.starts_with("<NOTES") {
            let e = chunk_end(lines, j);
            note_meaning = serde_json::from_str(&notes_text(&lines[j + 1..e])).ok();
            j = e + 1;
            continue;
        }
        if t.starts_with("<SOURCE") {
            depth_src = true;
        } else if t == ">" {
            depth_src = false;
        }
        let tk = tokens(t);
        if let Some(k) = tk.first() {
            if depth_src {
                if k == "POOLEDEVTS" {
                    pool = tk.get(1).cloned().unwrap_or_default();
                }
                if k == "E" || k == "e" {
                    ev_lines.push(lines[j]);
                }
            } else if tk.len() >= 2 {
                f.insert(k.clone(), tk[1].clone());
            }
        }
        j += 1;
    }
    let tm = arr.tempo.clone();
    let r6 = |x: f64| (x * 1e6).round() / 1e6;
    let pos: f64 = f.get("POSITION")?.parse().ok()?;
    let len: f64 = f.get("LENGTH").and_then(|x| x.parse().ok()).unwrap_or(0.0);
    let soffs: f64 = f.get("SOFFS").and_then(|x| x.parse().ok()).unwrap_or(0.0);
    let start = r6(tm.secs_to_beats(pos));
    let length = r6(tm.secs_to_beats(pos + len) - start);
    let s0 = tm.bar_to_beats(arr.section_bars()[si]);
    let key = arr.key_of(&arr.sections[si]);
    let mut clip: Clip = note_meaning
        .clone()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_else(|| Clip::of("", 1));
    clip.extra.remove("section");
    clip.extra.remove("layer");
    let named = clip.pattern.clone();
    let ev = parse_events(&ev_lines);
    let pid = if let Some(id) = pools.get(&pool) {
        id.clone()
    } else if let Some(id) = alt_pools.get(&pool) {
        id.clone()
    } else if let Some(id) = new_patterns
        .values()
        .find(|p| p.reaper.as_ref().and_then(|r| r.guid.as_deref()) == Some(pool.as_str()))
        .map(|p| p.id.clone())
    {
        id
    } else {
        // a new pool: an item un-pooled (or added) in REAPER
        let from = (!named.is_empty() && old.patterns.contains_key(&named)).then(|| named.clone());
        let stem = from
            .clone()
            .unwrap_or_else(|| format!("{}-{layer}", arr.sections[si].id));
        let mut n = 2;
        let mut id = if from.is_some() {
            format!("{stem}.{n}")
        } else {
            stem.clone()
        };
        while old.patterns.contains_key(&id) || new_patterns.contains_key(&id) {
            n += 1;
            id = format!("{stem}.{n}");
        }
        let bars = (ev.last().map(|e| e.0 as f64 / PPQ / 4.0).unwrap_or(1.0))
            .round()
            .max(1.0) as u32;
        let mut p = match &from {
            Some(f0) => {
                let mut p = old.patterns[f0].clone();
                p.id = id.clone();
                p.origin = Origin::RppEdit { from: f0.clone() };
                p.lock = false;
                said.push(format!(
                    "{f0} was unpooled in REAPER → new pattern {id}, linked"
                ));
                p
            }
            None => {
                said.push(format!(
                    "a new MIDI pool on {}-{layer} → new pattern {id}",
                    arr.sections[si].id
                ));
                Pattern::new(
                    &id,
                    if layer == "drums" { "drums" } else { layer },
                    bars,
                    Origin::RppImport,
                )
            }
        };
        p.reaper = Some(ReaperIds {
            guid: Some(pool.clone()),
            ..Default::default()
        });
        p.notes = notes_from_events(&ev, &p.layer, &key, clip.transpose);
        if p.notes.iter().any(|x| x.acc != 0) {
            said.push(format!(
                "{id}: notes outside the scale kept as degree + accidental"
            ));
        }
        new_patterns.insert(id.clone(), p);
        seen.insert(id.clone(), true);
        id
    };
    if !seen.contains_key(&pid) {
        seen.insert(pid.clone(), true);
        if let Some(p) = arr.patterns.get_mut(&pid) {
            let notes = notes_from_events(&ev, &p.layer.clone(), &key, clip.transpose);
            if !same_notes(
                &notes,
                &crate::model::sounding_notes(p, &key, CHORD_VEL),
                &key,
            ) {
                p.notes = notes;
            }
        }
    }
    clip.pattern = pid.clone();
    clip.at = r6(start - s0);
    let pbeats = arr
        .patterns
        .get(&pid)
        .or_else(|| new_patterns.get(&pid))
        .map(|p| p.beats())
        .unwrap_or(4.0);
    clip.offset = r6(soffs * tm.bpm_at_beats(start) / 60.0);
    let reps = (length + clip.offset) / pbeats;
    if (reps - reps.round()).abs() < 1e-6 && clip.offset == 0.0 {
        clip.repeats = (reps.round() as u32).max(1);
        clip.length = None;
    } else {
        clip.repeats = (reps - 1e-9).ceil().max(1.0) as u32;
        clip.length = Some(length);
        said.push(format!(
            "{}/{layer}: an item of {pid} cut mid-bar → a clip with length {length} beats{}",
            arr.sections[si].id,
            if clip.offset != 0.0 {
                format!(", offset {}", clip.offset)
            } else {
                String::new()
            }
        ));
    }
    let (tpl, raw) = templatize(lines, a, b, &|_, t, ctx| {
        let k = t.split_whitespace().next().unwrap_or("");
        let in_src = ctx.iter().any(|c| c == "SOURCE");
        if ctx.is_empty() && t.starts_with("<NOTES") {
            return Some("NOTES".into());
        }
        if ctx.is_empty()
            && matches!(
                k,
                "POSITION" | "LENGTH" | "LOOP" | "SOFFS" | "IGUID" | "GUID" | "NAME"
            )
        {
            return Some(k.into());
        }
        if in_src && matches!(k, "HASDATA" | "POOLEDEVTS") {
            return Some(k.into());
        }
        if in_src && (k == "E" || k == "e") {
            return Some("EVENTS".into());
        }
        None
    });
    let r = clip.reaper.get_or_insert_with(Default::default);
    r.guid = f.get("GUID").cloned();
    r.iguid = f.get("IGUID").cloned();
    r.template = Some(tpl);
    r.extra.insert("raw".into(), json!(raw));
    Some(clip)
}

fn tempo_from_pts(pts: &[(f64, f64, i32, Option<u32>)], line: Option<(f64, u32, u32)>) -> TempoMap {
    let r6 = |x: f64| (x * 1e6).round() / 1e6;
    if pts.is_empty() {
        let (bpm, n, d) = line.unwrap_or((120.0, 4, 4));
        let mut m = TempoMap::constant(bpm);
        m.points[0].sig = Some(format!("{n}/{d}"));
        return m;
    }
    let mut map = TempoMap { points: vec![] };
    for (k, &(t, bpm, shape, sig)) in pts.iter().enumerate() {
        let shape = match shape {
            0 => Shape::Linear,
            2 => Shape::Curve,
            _ => Shape::Step,
        };
        let qn = if k == 0 {
            0.0
        } else {
            let (t0, b0) = (pts[k - 1].0, pts[k - 1].1);
            let q0 = map.point_beats(&map.points[k - 1]);
            let dt = t - t0;
            let d = match map.points[k - 1].shape {
                Shape::Step => dt * b0 / 60.0,
                Shape::Linear => dt * (b0 + bpm) / 120.0,
                Shape::Curve => {
                    if (bpm - b0).abs() < 1e-12 {
                        dt * b0 / 60.0
                    } else {
                        dt * (bpm - b0) / (60.0 * (bpm / b0).ln())
                    }
                }
            };
            r6(q0 + d)
        };
        let (bar, beat) = map.beats_to_bar(qn);
        let sig = sig.map(|c| format!("{}/{}", c & 0xffff, c >> 16));
        map.points.push(TempoPoint {
            bar,
            beat: r6(beat),
            bpm,
            shape,
            sig,
        });
    }
    map
}

/// After import: what we would write now for each slot, so an export that
/// changes nothing writes REAPER's own bytes back.
fn record_gen(arr: &mut Arrangement) {
    let snapshot = arr.clone();
    let cx = Ctx {
        arr: &snapshot,
        starts: snapshot.section_bars(),
    };
    let tracks = track_defs(&snapshot);
    let views = track_views(&snapshot);
    let flat = |m: BTreeMap<String, Vec<String>>| -> BTreeMap<String, String> {
        m.into_iter().map(|(k, v)| (k, v.join("\n"))).collect()
    };
    for (si, s) in arr.sections.iter_mut().enumerate() {
        for (layer, clips) in s.lanes.iter_mut() {
            for c in clips.iter_mut() {
                let g = flat(item_slots(&cx, si, layer, c));
                if let Some(r) = c.reaper.as_mut() {
                    r.extra.insert("gen".into(), json!(g));
                }
            }
        }
    }
    let mut tv = views.clone();
    for t in &tracks {
        if let Some(r) = tv.get_mut(&t.name) {
            let mut slots: BTreeMap<String, Vec<String>> = BTreeMap::new();
            let guid = r.guid.clone().unwrap_or_default();
            slots.insert("HEAD".into(), vec![format!("<TRACK {guid}")]);
            slots.insert("NAME".into(), vec![format!("NAME {}", quote(&t.name))]);
            slots.insert("ISBUS".into(), vec![t.isbus.clone()]);
            let mut items = vec![];
            for (si, layer, c) in &t.items {
                items.extend(item_lines(&cx, *si, layer, c));
            }
            slots.insert("ITEMS".into(), items);
            r.extra.insert("gen".into(), json!(flat(slots)));
        }
    }
    let mut ps = project_slots(&cx, &tracks, &views);
    // the project's track slots carry their own raw/gen inside: compare whole
    for t in &tracks {
        ps.remove(&format!("TRACK:{}", t.name));
    }
    let g = flat(ps);
    if let Some(r) = arr.reaper.as_mut() {
        r.extra.insert("gen".into(), json!(g));
        r.extra.insert(
            "tracks".into(),
            serde_json::to_value(&tv).unwrap_or_default(),
        );
    }
}

/// The edits made in REAPER, as our commands (patterns first, then clips).
pub fn diff(old: &Arrangement, new: &Arrangement) -> Vec<Command> {
    let mut out = vec![];
    for (id, p) in &new.patterns {
        match old.patterns.get(id) {
            None => out.push(Command::AddPattern {
                pattern: Pattern {
                    reaper: None,
                    ..p.clone()
                },
            }),
            Some(o) if !same_notes(&o.notes, &p.notes, &new.key) => {
                out.push(Command::SetPatternNotes {
                    id: id.clone(),
                    notes: p.notes.clone(),
                })
            }
            _ => {}
        }
    }
    for s in &new.sections {
        let os = old.section(&s.id);
        for (layer, clips) in &s.lanes {
            let oclips: Vec<Clip> = os
                .and_then(|o| o.lanes.get(layer))
                .cloned()
                .unwrap_or_default();
            let gid = |c: &Clip| c.reaper.as_ref().and_then(|r| r.guid.clone());
            for c in clips {
                match oclips
                    .iter()
                    .position(|o| gid(o).is_some() && gid(o) == gid(c))
                {
                    Some(k) => {
                        let o = &oclips[k];
                        if o.pattern != c.pattern {
                            out.push(Command::RemoveClip {
                                section: s.id.clone(),
                                layer: layer.clone(),
                                index: k,
                            });
                            out.push(Command::PlaceClip {
                                section: s.id.clone(),
                                layer: layer.clone(),
                                clip: strip_clip(c),
                            });
                        } else if (o.at - c.at).abs() > 1e-6 {
                            out.push(Command::MoveClip {
                                section: s.id.clone(),
                                layer: layer.clone(),
                                index: k,
                                at: c.at,
                            });
                        } else if o.repeats != c.repeats
                            || o.length != c.length
                            || o.offset != c.offset
                        {
                            out.push(Command::SetRepeats {
                                section: s.id.clone(),
                                layer: layer.clone(),
                                index: k,
                                repeats: c.repeats,
                            });
                        }
                    }
                    None => out.push(Command::PlaceClip {
                        section: s.id.clone(),
                        layer: layer.clone(),
                        clip: strip_clip(c),
                    }),
                }
            }
            for (k, o) in oclips.iter().enumerate() {
                if !clips.iter().any(|c| gid(c).is_some() && gid(c) == gid(o)) {
                    out.push(Command::RemoveClip {
                        section: s.id.clone(),
                        layer: layer.clone(),
                        index: k,
                    });
                }
            }
        }
    }
    out
}

fn strip_clip(c: &Clip) -> Clip {
    let mut c = c.clone();
    if let Some(r) = c.reaper.as_mut() {
        r.template = None;
        r.extra.clear();
    }
    c
}

/// Say the commands in our words.
pub fn describe(cmds: &[Command], arr: &Arrangement) -> Vec<String> {
    let mut gained: BTreeMap<String, u32> = BTreeMap::new();
    let mut out = vec![];
    for c in cmds {
        match c {
            Command::SetPatternNotes { id, notes } => {
                let n = arr.patterns.get(id).map(|p| p.notes.len()).unwrap_or(0);
                out.push(format!(
                    "pattern {id}: notes changed ({} now, {n} in the file)",
                    notes.len()
                ));
            }
            Command::AddPattern { pattern } => {
                out.push(format!("new pattern {} ({:?})", pattern.id, pattern.origin))
            }
            Command::PlaceClip { section, .. } => *gained.entry(section.clone()).or_default() += 1,
            Command::MoveClip {
                section, layer, at, ..
            } => out.push(format!("{section}/{layer}: a clip moved to beat {at}")),
            Command::RemoveClip { section, layer, .. } => {
                out.push(format!("{section}/{layer}: a clip removed"))
            }
            Command::SetRepeats {
                section,
                layer,
                repeats,
                ..
            } => out.push(format!(
                "{section}/{layer}: a clip now {repeats} repeats (or trimmed)"
            )),
            other => out.push(format!("{other:?}")),
        }
    }
    for (s, n) in gained {
        out.push(format!(
            "{s} gained {n} clip{}",
            if n == 1 { "" } else { "s" }
        ));
    }
    out
}
