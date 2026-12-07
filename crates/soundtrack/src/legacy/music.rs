//! Port of sdsp-score `music.py`: sections, phrases, the texture writers,
//! speech/hole enforcement, the diversity metric. Arithmetic is kept in the
//! Python's order so the notes come out bit-identical (tests/parity.rs).

use std::f64::consts::PI;

use super::pyrand::{pmod, round4, round_int, PyRandom};
use super::theme::{deg_to_midi, Theme};

pub const MELODIC: [&str; 3] = ["lead", "arp", "ostinato"];
pub const EXEMPT: [&str; 2] = ["thread", "accent"];
pub const QUIET_VEL: i64 = 48;
pub const PAUSE: f64 = 1.5;
pub const LONG_TALK: f64 = 60.0;
pub const THREAD_TALK: f64 = 45.0;

pub type Chord = (i64, bool);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub at: f64,
    pub dur: f64,
    pub pitch: i64,
    pub vel: i64,
}

#[derive(Clone, Debug)]
pub struct Section {
    pub start: f64,
    pub end: f64,
    pub kind: String,
    pub chapter: String,
    pub bpm: f64,
    /// Index into the theme arena: identity is the index (Python's `is`).
    pub theme: usize,
}

impl Section {
    pub fn length(&self) -> f64 {
        self.end - self.start
    }
}

#[derive(Clone, Debug)]
pub struct Phrase {
    pub start: f64,
    pub end: f64,
    pub beat: f64,
    pub texture: String,
    pub var: i64,
    pub section: usize,
    pub intensity: f64,
    pub changes: Vec<(f64, Chord)>,
    pub note: String,
    pub layers: Vec<String>,
    pub lift: Vec<(String, f64)>,
    pub drums: String,
}

impl Phrase {
    pub fn new(
        start: f64,
        end: f64,
        beat: f64,
        texture: &str,
        var: i64,
        section: usize,
        intensity: f64,
    ) -> Self {
        Phrase {
            start,
            end,
            beat,
            texture: texture.into(),
            var,
            section,
            intensity,
            changes: vec![],
            note: String::new(),
            layers: vec![],
            lift: vec![],
            drums: String::new(),
        }
    }
    pub fn bar(&self) -> f64 {
        self.beat * 4.0
    }
}

/// Everything the writers read: sections and the theme arena.
pub struct Ctx<'a> {
    pub sections: &'a [Section],
    pub themes: &'a [Theme],
}

impl Ctx<'_> {
    pub fn theme(&self, ph: &Phrase) -> &Theme {
        &self.themes[self.sections[ph.section].theme]
    }
    pub fn theme_idx(&self, ph: &Phrase) -> usize {
        self.sections[ph.section].theme
    }
}

pub fn register(inst: &str) -> (i64, i64) {
    match inst {
        "wave" => (60, 88),
        "kubyz" => (50, 74),
        "pad" => (55, 86),
        _ => (60, 88),
    }
}

pub fn track_of(theme: &Theme, role: &str) -> String {
    let (inst, preset) = theme
        .style
        .inst(if EXEMPT.contains(&role) { "lead" } else { role });
    format!("{role}-{inst}{preset}")
}

pub fn role_of(track: &str) -> &str {
    track.split('-').next().unwrap_or(track)
}

pub fn merge_spans(spans: &[(f64, f64)], gap: f64) -> Vec<(f64, f64)> {
    let mut v = spans.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (lo, hi) in v {
        if let Some(last) = out.last_mut() {
            if lo - last.1 < gap {
                last.1 = last.1.max(hi);
                continue;
            }
        }
        out.push((lo, hi));
    }
    out
}

pub fn assign_tempo(
    sections: &mut [Section],
    themes: &[Theme],
    tempo_map: &[(f64, f64, f64)],
) -> Result<(), String> {
    let mut count: Vec<((usize, String), usize)> = Vec::new();
    for s in sections.iter_mut() {
        let th = &themes[s.theme];
        let mid = (s.start + s.end) / 2.0;
        let hit: Vec<f64> = tempo_map
            .iter()
            .filter(|(lo, hi, _)| *lo <= mid && mid < *hi)
            .map(|x| x.2)
            .collect();
        let key = (s.theme, s.kind.clone());
        let n = match count.iter_mut().find(|(k, _)| *k == key) {
            Some((_, c)) => {
                *c += 1;
                *c - 1
            }
            None => {
                count.push((key, 1));
                0
            }
        };
        if let Some(&b) = hit.first() {
            if !(40.0..=200.0).contains(&b) {
                return Err(format!(
                    "tempo {b} in tempo_map outside 40..200 (вне 40..200)"
                ));
            }
            s.bpm = b;
        } else if s.kind == "view" || s.kind == "talk" {
            let f = th.style.floats(&format!("{}_tempo", s.kind));
            let x = f[n % f.len()];
            s.bpm = th.bpm * 0.85f64.max(1.15f64.min(x));
        } else {
            s.bpm = th.bpm;
        }
    }
    Ok(())
}

struct Chooser {
    used: Vec<(String, i64)>,
    last: Vec<String>,
    chapter_seen: Vec<String>,
    n: usize,
    nt: usize,
}

impl Chooser {
    fn used(&self, t: &str) -> i64 {
        self.used
            .iter()
            .find(|(k, _)| k == t)
            .map(|x| x.1)
            .unwrap_or(0)
    }
    fn bump(&mut self, t: &str) {
        match self.used.iter_mut().find(|(k, _)| k == t) {
            Some((_, c)) => *c += 1,
            None => self.used.push((t.to_string(), 1)),
        }
    }
    fn pick(
        &mut self,
        sec: &Section,
        theme: &Theme,
        bars: f64,
        first: bool,
        force: Option<&str>,
    ) -> String {
        let style = &theme.style;
        let last1: Vec<String> = self.last.last().cloned().into_iter().collect();
        let tex: String = if let Some(f) = force {
            f.into()
        } else if sec.kind == "card" {
            "card".into()
        } else if sec.kind == "talk" {
            let all = style.list("talk_pool");
            let pool: Vec<String> = all.iter().filter(|t| !last1.contains(t)).cloned().collect();
            let pool = if pool.is_empty() { all } else { pool };
            let t = pool[self.nt % pool.len()].clone();
            self.nt += 1;
            t
        } else if !self.chapter_seen.contains(&sec.chapter) && !last1.iter().any(|x| x == "motif") {
            "motif".into()
        } else if !first
            && self.n % 4 == 3
            && bars >= 4.0
            && self.last.last().map(String::as_str) != Some("rest")
        {
            "rest".into()
        } else {
            let pool = style.list("pool");
            let recent: Vec<String> = self.last.iter().rev().take(2).cloned().collect();
            let c: Vec<String> = pool
                .iter()
                .filter(|t| !recent.contains(t))
                .cloned()
                .collect();
            let cands = if c.is_empty() { pool } else { c };
            let k = self.n % cands.len();
            let rot: Vec<String> = cands[k..]
                .iter()
                .chain(cands[..k].iter())
                .cloned()
                .collect();
            let mut best = rot[0].clone();
            for t in &rot {
                if self.used(t) < self.used(&best) {
                    best = t.clone();
                }
            }
            best
        };
        if sec.kind == "view" {
            if !self.chapter_seen.contains(&sec.chapter) {
                self.chapter_seen.push(sec.chapter.clone());
            }
            self.n += 1;
        }
        self.bump(&tex);
        self.last.push(tex.clone());
        tex
    }
}

/// Film forms: card / talk / view phrases (port of `make_phrases`).
pub fn make_phrases(sections: &[Section], themes: &[Theme], cuts: &[f64]) -> Vec<Phrase> {
    let mut chooser = Chooser {
        used: vec![],
        last: vec![],
        chapter_seen: vec![],
        n: 0,
        nt: 0,
    };
    let mut out: Vec<Phrase> = Vec::new();
    let mut ci: Vec<(usize, usize)> = Vec::new();
    let mut chapters: Vec<(String, (f64, f64))> = Vec::new();
    for s in sections {
        match chapters.iter_mut().find(|(c, _)| *c == s.chapter) {
            Some((_, (lo, hi))) => {
                *lo = lo.min(s.start);
                *hi = hi.max(s.end);
            }
            None => chapters.push((s.chapter.clone(), (s.start, s.end))),
        }
    }
    let lengths = [8.0, 6.0, 8.0, 4.0];
    let mut prev: Option<&Section> = None;
    for (si, s) in sections.iter().enumerate() {
        let th = &themes[s.theme];
        let after_long = prev.is_some_and(|p| p.kind == "talk" && p.length() >= LONG_TALK);
        prev = Some(s);
        let beat = 60.0 / s.bpm;
        let bar = beat * 4.0;
        let (mut t, mut k) = (s.start, 0usize);
        while s.end - t > 0.05 {
            let left = (s.end - t) / bar;
            let mut want = if s.kind == "view" {
                lengths[(out.len() + k) % lengths.len()]
            } else {
                8.0
            };
            let force = if after_long && k == 0 && s.kind == "view" {
                Some("motif")
            } else {
                None
            };
            let tex = chooser.pick(s, th, left, k == 0, force);
            if tex == "rest" {
                want = 2.0;
            }
            let n = if left < want + 2.0 { left } else { want };
            let end = s.end.min(t + n * bar);
            let var = chooser.used(&tex) - 1;
            let (lo, hi) = chapters
                .iter()
                .find(|(c, _)| *c == s.chapter)
                .map(|x| x.1)
                .unwrap_or((s.start, s.end));
            let pos = ((t + end) / 2.0 - lo) / (hi - lo).max(1e-6);
            let mut ph = Phrase::new(t, end, beat, &tex, var, si, 0.8 + 0.25 * (PI * pos).sin());
            if force.is_some() {
                ph.intensity = 1.1;
                ph.lift = vec![("pad".into(), 4.0)];
                ph.note = "после длинной речи".into();
            }
            if s.kind == "talk" && s.length() >= THREAD_TALK && k >= 1 {
                ph.layers.push("thread".into());
            }
            let hr =
                if ["bed", "drone", "halo", "motif_aug"].contains(&tex.as_str()) || var % 3 == 2 {
                    2.0
                } else {
                    1.0
                };
            let mut tc = t;
            while tc < end - beat * 0.5 {
                let slot = match ci.iter_mut().find(|(id, _)| *id == s.theme) {
                    Some(x) => x,
                    None => {
                        ci.push((s.theme, 0));
                        ci.last_mut().expect("pushed")
                    }
                };
                let i = slot.1;
                ph.changes.push((tc, th.chords[i % th.chords.len()]));
                slot.1 = i + 1;
                tc += hr * bar;
            }
            snap_changes(&mut ph, cuts);
            out.push(ph);
            t = end;
            k += 1;
        }
    }
    modulate(&mut out, sections, themes);
    out
}

/// A theme change goes through the new key's dominant in the bar before it.
pub fn modulate(phrases: &mut [Phrase], sections: &[Section], themes: &[Theme]) {
    for i in 1..phrases.len() {
        let (a, b) = phrases.split_at_mut(i);
        let prev = &mut a[i - 1];
        let ph = &mut b[0];
        let (tp, tn) = (sections[prev.section].theme, sections[ph.section].theme);
        if tp == tn || prev.changes.is_empty() {
            continue;
        }
        let th = &themes[tn];
        let dom = (pmod(th.key + 7, 12), false);
        let at = prev.start.max(prev.end - prev.bar());
        prev.changes.retain(|c| c.0 < at - 1e-6);
        prev.changes.push((at, dom));
        if let Some(c) = ph.changes.first_mut() {
            c.1 = (th.key, th.minor);
        }
        ph.note = format!("модуляция → {}", th.label());
    }
}

/// A chord change on the beat nearest a cut inside the phrase.
pub fn snap_changes(ph: &mut Phrase, cuts: &[f64]) {
    for &c in cuts {
        if !(ph.start + ph.beat < c && c < ph.end - ph.beat) {
            continue;
        }
        let bt = ph.start + round_int((c - ph.start) / ph.beat) as f64 * ph.beat;
        let mut j: Option<usize> = None;
        for i in 1..ph.changes.len() {
            if j.is_none_or(|jj| (ph.changes[i].0 - bt).abs() < (ph.changes[jj].0 - bt).abs()) {
                j = Some(i);
            }
        }
        let Some(j) = j else { continue };
        if (ph.changes[j].0 - bt).abs() > 2.0 * ph.beat + 1e-9 {
            continue;
        }
        let prev_t = ph.changes[j - 1].0;
        let next_t = if j + 1 < ph.changes.len() {
            ph.changes[j + 1].0
        } else {
            ph.end
        };
        if prev_t < bt && bt < next_t {
            ph.changes[j].0 = bt;
        }
    }
}

pub struct Writer {
    pub rng: PyRandom,
    pub notes: Vec<(String, Vec<Note>)>,
    pub speech: Vec<(f64, f64)>,
    /// Motif statements: (seconds, role) — the onsets the Grid reports.
    pub motif_onsets: Vec<(f64, String)>,
}

pub const ARP_PATTERNS: [&[usize]; 4] = [
    &[0, 1, 2, 3],
    &[0, 1, 2, 3, 2, 1],
    &[0, 2, 1, 3],
    &[3, 2, 1, 0, 1, 2],
];
pub const OSTINATO_PATTERNS: [&[(f64, f64, i64, bool)]; 3] = [
    &[
        (0.0, 0.75, 0, true),
        (0.75, 0.25, 0, false),
        (1.0, 0.5, 7, false),
        (1.5, 0.5, 0, false),
        (2.0, 0.75, 0, true),
        (2.75, 0.25, 0, false),
        (3.0, 1.0, 12, false),
    ],
    &[
        (0.0, 0.5, 0, true),
        (0.5, 0.5, 0, false),
        (1.0, 0.5, 0, false),
        (1.5, 0.5, 10, false),
        (2.0, 0.5, 0, true),
        (2.5, 0.5, 7, false),
        (3.0, 0.5, 0, false),
        (3.5, 0.5, 5, false),
    ],
    &[
        (0.0, 1.5, 0, true),
        (1.5, 0.5, 7, false),
        (2.0, 1.0, 0, true),
        (3.0, 0.25, 0, false),
        (3.25, 0.25, 0, false),
        (3.5, 0.5, 12, false),
    ],
];

impl Writer {
    pub fn new(seed: u64, speech: &[(f64, f64)]) -> Self {
        Writer {
            rng: PyRandom::new(seed),
            notes: vec![],
            speech: speech.to_vec(),
            motif_onsets: vec![],
        }
    }

    pub fn vel(&mut self, cx: &Ctx, ph: &Phrase, t: f64, base: f64, accent: bool) -> i64 {
        let pos = (t - ph.start) / (ph.end - ph.start).max(1e-6);
        let mut v = base
            * ph.intensity
            * cx.theme(ph).style.num("energy", 1.0)
            * (0.9 + 0.15 * (PI * pos).sin());
        v += (if accent { 7.0 } else { 0.0 }) + self.rng.uniform(-4.0, 4.0);
        20.max(118.min(round_int(v)))
    }

    pub fn add(
        &mut self,
        cx: &Ctx,
        role: &str,
        at: f64,
        dur: f64,
        pitch: i64,
        vel: i64,
        ph: &Phrase,
    ) {
        let dur = dur.min(ph.end + 2.5 - at);
        if dur > 0.04 && at < ph.end {
            let track = track_of(cx.theme(ph), role);
            let n = Note {
                at: round4(at),
                dur: round4(dur),
                pitch,
                vel,
            };
            match self.notes.iter_mut().find(|(t, _)| *t == track) {
                Some((_, v)) => v.push(n),
                None => self.notes.push((track, vec![n])),
            }
        }
    }

    pub fn segments(cx: &Ctx, ph: &Phrase) -> Vec<(f64, f64, Chord)> {
        let th = cx.theme(ph);
        let ch = if ph.changes.is_empty() {
            vec![(ph.start, (th.key, th.minor))]
        } else {
            ph.changes.clone()
        };
        (0..ch.len())
            .map(|i| {
                (
                    ch[i].0,
                    if i + 1 < ch.len() {
                        ch[i + 1].0
                    } else {
                        ph.end
                    },
                    ch[i].1,
                )
            })
            .collect()
    }

    pub fn chord_at(ph: &Phrase, t: f64) -> Chord {
        let mut c = ph.changes.first().map(|x| x.1).unwrap_or((0, false));
        for (tc, cc) in &ph.changes {
            if *tc <= t + 1e-9 {
                c = *cc;
            }
        }
        c
    }

    pub fn triad(chord: Chord, base: i64, inv: i64) -> Vec<i64> {
        let (root, minor) = chord;
        let r = base + pmod(root - base, 12);
        let mut tones = vec![r, r + if minor { 3 } else { 4 }, r + 7];
        for _ in 0..pmod(inv, 3) {
            let first = tones.remove(0);
            tones.push(first + 12);
        }
        tones
    }

    fn lead_tonic(cx: &Ctx, ph: &Phrase) -> i64 {
        let th = cx.theme(ph);
        let (lo, _) = register(&th.style.inst("lead").0);
        lo + pmod(th.key - lo, 12)
    }

    pub fn bass(&mut self, cx: &Ctx, ph: &Phrase, base_vel: f64, octave: i64, sparse: bool) {
        for (a, b, (root, _)) in Self::segments(cx, ph) {
            let dur = if sparse { ph.beat * 1.5 } else { b - a + 0.3 };
            let v = self.vel(cx, ph, a, base_vel, true);
            self.add(cx, "bass", a, dur, 36 + pmod(root, 12) + octave, v, ph);
        }
    }

    pub fn pad(&mut self, cx: &Ctx, ph: &Phrase, base_vel: f64, inv: i64, base: i64) {
        for (a, b, chord) in Self::segments(cx, ph) {
            for p in Self::triad(chord, base, inv) {
                let v = self.vel(cx, ph, a, base_vel, false);
                self.add(cx, "pad", a, b - a + 0.6, p, v, ph);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn motif_line(
        &mut self,
        cx: &Ctx,
        ph: &Phrase,
        degs: &[(i64, f64)],
        mut t: f64,
        base_vel: f64,
        octave: i64,
        stretch: f64,
        limit: Option<f64>,
        role: &str,
    ) -> f64 {
        let end = match limit {
            Some(x) if x != 0.0 => x,
            _ => ph.end,
        };
        let th = cx.theme(ph);
        let (lo, hi) = register(&th.style.inst("lead").0);
        let tonic = Self::lead_tonic(cx, ph);
        let scale = th.scale();
        if role == "lead" || role == "accent" {
            self.motif_onsets.push((t, role.to_string()));
        }
        for (i, (d, beats)) in degs.iter().enumerate() {
            let dur = beats * ph.beat * stretch;
            if t >= end - 0.05 {
                break;
            }
            let mut pitch = deg_to_midi(*d, tonic, scale) + octave;
            while pitch > hi {
                pitch -= 12;
            }
            while pitch < lo {
                pitch += 12;
            }
            let v = self.vel(cx, ph, t, base_vel, i == 0);
            self.add(cx, role, t, (dur * 0.95).min(end - t), pitch, v, ph);
            t += dur;
        }
        t
    }

    fn statements(
        &mut self,
        cx: &Ctx,
        ph: &Phrase,
        tex: &str,
        base_vel: f64,
        octave: i64,
        stretch: f64,
    ) {
        let (mut k, mut t) = (0i64, ph.start);
        while t < ph.end - ph.beat {
            let degs = motif_variant(cx.theme(ph), tex, ph.var, k);
            let length = degs.iter().fold(0.0, |s, (_, b)| s + b) * stretch;
            self.motif_line(cx, ph, &degs, t, base_vel, octave, stretch, None, "lead");
            t += ((length + 1.0) / 4.0).ceil() * ph.bar();
            k += 1;
        }
    }

    fn fills(&mut self, cx: &Ctx, ph: &Phrase) {
        let th = cx.theme(ph);
        if !th.style.flag("fills", true) {
            return;
        }
        let mut edges = vec![ph.start];
        for (a, b) in &self.speech {
            if *b > ph.start && *a < ph.end {
                edges.push(*a);
                edges.push(*b);
            }
        }
        edges.push(ph.end);
        let head: Vec<(i64, f64)> = th.motif.iter().take(4).cloned().collect();
        for pair in edges.chunks(2) {
            if pair.len() < 2 {
                break;
            }
            let (lo, hi) = (pair[0], pair[1]);
            if hi - lo >= PAUSE {
                self.motif_line(
                    cx,
                    ph,
                    &head,
                    lo + 0.25,
                    64.0,
                    0,
                    1.0,
                    Some(hi - 0.25),
                    "lead",
                );
            }
        }
    }

    fn thread(&mut self, cx: &Ctx, ph: &Phrase) {
        let m = cx.theme(ph).motif.clone();
        let (mut i, mut t) = (ph.var * 3, ph.start);
        let per: i64 = if ph.var % 2 == 0 { 1 } else { 2 };
        while t < ph.end - 0.5 {
            for j in 0..per {
                let d = m[pmod(i + j, m.len() as i64) as usize].0;
                let at = t + j as f64 * ph.bar() / per as f64;
                self.motif_line(
                    cx,
                    ph,
                    &[(d, 4.0 / per as f64)],
                    at,
                    40.0,
                    -12,
                    1.0,
                    Some(ph.end),
                    "thread",
                );
            }
            i += per;
            t += ph.bar();
        }
    }
}

/// The k-th statement of a motif texture (port of `motif_variants`).
pub fn motif_variant(theme: &Theme, kind: &str, var: i64, k: i64) -> Vec<(i64, f64)> {
    let m = &theme.motif;
    let first = m[0].0;
    let inv: Vec<(i64, f64)> = m.iter().map(|(d, b)| (2 * first - d, *b)).collect();
    let retro: Vec<(i64, f64)> = m
        .iter()
        .rev()
        .map(|x| x.0)
        .zip(m.iter().map(|x| x.1))
        .collect();
    let last = m[m.len() - 1];
    let mut resolved: Vec<(i64, f64)> = m[..m.len() - 1].to_vec();
    resolved.push((if last.0 < 5 { 1 } else { 8 }, 2.0f64.max(last.1)));
    let step = if var % 2 == 0 { 1 } else { -1 };
    let even = k % 2 == 0;
    match kind {
        "motif" => {
            if even {
                m.clone()
            } else {
                resolved
            }
        }
        "motif_seq" => m.iter().map(|(d, b)| (d + step * k, *b)).collect(),
        "motif_inv" => {
            if even {
                inv
            } else {
                m.clone()
            }
        }
        "motif_retro" => {
            if even {
                retro
            } else {
                let r0 = retro[0].0;
                retro.iter().map(|(d, b)| (2 * r0 - d, *b)).collect()
            }
        }
        _ => {
            if even {
                m.clone()
            } else {
                inv
            }
        }
    }
}

fn write_talk(w: &mut Writer, cx: &Ctx, ph: &Phrase) {
    let var = ph.var;
    match ph.texture.as_str() {
        "bed" => {
            w.bass(cx, ph, 44.0, 12 * (var % 2), false);
            w.pad(cx, ph, 40.0, var, 55);
        }
        "halo" => w.pad(cx, ph, 36.0, var % 2, 57),
        "drone" => {
            let v = w.vel(cx, ph, ph.start, 42.0, false);
            w.add(
                cx,
                "bass",
                ph.start,
                ph.end - ph.start + 0.5,
                36 + cx.theme(ph).key + 12 * (var % 2),
                v,
                ph,
            );
        }
        _ => {}
    }
    if ph.layers.iter().any(|l| l == "thread") {
        w.thread(cx, ph);
    }
    w.fills(cx, ph);
}

fn write_arp(w: &mut Writer, cx: &Ctx, ph: &Phrase, base: f64, layer: bool) {
    let var = ph.var;
    let pat = ARP_PATTERNS[(var as usize) % ARP_PATTERNS.len()];
    let step = [0.5, 1.0 / 3.0, if ph.beat >= 0.75 { 0.25 } else { 0.5 }][(var % 3) as usize];
    if !layer {
        w.bass(cx, ph, 70.0, 0, var % 2 == 1);
    }
    let (mut t, mut i) = (ph.start, 0usize);
    while t < ph.end - 0.05 {
        let mut tones = Writer::triad(Writer::chord_at(ph, t), 57 + 12 * (var % 2), var / 2);
        tones.push(tones[0] + 12);
        let p = tones[pat[i % pat.len()] % tones.len()];
        let v = w.vel(cx, ph, t, base, i % pat.len() == 0);
        w.add(cx, "arp", t, step * ph.beat * 1.8, p, v, ph);
        t += step * ph.beat;
        i += 1;
    }
    if var % 2 != 0 && !layer {
        let head: Vec<(i64, f64)> = cx.theme(ph).motif.iter().take(3).cloned().collect();
        w.motif_line(
            cx,
            ph,
            &head,
            ph.end - 2.0 * ph.bar(),
            64.0,
            0,
            1.0,
            None,
            "lead",
        );
    }
}

fn write_ostinato(w: &mut Writer, cx: &Ctx, ph: &Phrase, base: f64, layer: bool) {
    let var = ph.var;
    let pat = OSTINATO_PATTERNS[(var as usize) % OSTINATO_PATTERNS.len()];
    let pedal = var % 2 == 0;
    let mut bt = ph.start;
    while bt < ph.end - 0.05 {
        let root = if pedal {
            cx.theme(ph).key
        } else {
            Writer::chord_at(ph, bt).0
        };
        for &(off, dur, iv, acc) in pat {
            let at = bt + off * ph.beat;
            let v = w.vel(cx, ph, at, base, acc);
            w.add(
                cx,
                "ostinato",
                at,
                dur * ph.beat * 0.9,
                48 + pmod(root - 48, 12) + iv,
                v,
                ph,
            );
        }
        bt += ph.bar();
    }
    if layer {
        return;
    }
    w.bass(cx, ph, 62.0, 0, true);
    if var % 3 == 1 {
        w.pad(cx, ph, 44.0, var, 55);
    }
}

pub fn write_phrase(w: &mut Writer, cx: &Ctx, ph: &Phrase) {
    let (tex, var) = (ph.texture.as_str(), ph.var);
    match tex {
        "rest" => {}
        "bed" | "halo" | "drone" => write_talk(w, cx, ph),
        "card" => {
            w.pad(cx, ph, 58.0, var, 55);
            w.bass(cx, ph, 68.0, 0, false);
            let m = cx.theme(ph).motif.clone();
            w.motif_line(
                cx,
                ph,
                &m,
                ph.start,
                80.0,
                if var % 2 != 0 { -12 } else { 0 },
                1.0,
                None,
                "lead",
            );
        }
        "arp" => write_arp(w, cx, ph, 66.0, false),
        "ostinato" | "kubyz" => write_ostinato(w, cx, ph, 72.0, false),
        _ => {
            let octave = if tex == "motif" {
                if var % 2 == 0 {
                    0
                } else {
                    -12
                }
            } else {
                [0, -12, 0, 12][(var % 4) as usize]
            };
            let stretch = if tex == "motif_aug" { 2.0 } else { 1.0 };
            w.statements(cx, ph, tex, 84.0, octave, stretch);
            w.bass(cx, ph, 64.0, if tex == "motif_aug" { 12 } else { 0 }, false);
            let under = cx.theme(ph).style.text("under_motif", "pad");
            if under == "ostinato" {
                write_ostinato(w, cx, ph, 56.0, true);
                w.pad(cx, ph, 40.0, var, 55);
            } else if under == "arp" {
                write_arp(w, cx, ph, 50.0, true);
            } else if tex == "motif" || tex == "motif_aug" || var % 2 == 0 {
                w.pad(cx, ph, 46.0, var, 55);
            } else {
                for (a, _b, chord) in Writer::segments(cx, ph) {
                    for p in Writer::triad(chord, 60, var) {
                        let v = w.vel(cx, ph, a, 54.0, false);
                        w.add(cx, "arp", a, ph.beat * 1.5, p, v, ph);
                    }
                }
            }
        }
    }
}

fn cut(a: f64, b: f64, v: i64, lo: f64, hi: f64, quiet: Option<i64>) -> Vec<(f64, f64, i64)> {
    if b <= lo || a >= hi {
        return vec![(a, b, v)];
    }
    let mut out = vec![];
    if a < lo {
        out.push((a, lo, v));
    }
    if let Some(q) = quiet {
        out.push((a.max(lo), b.min(hi), q));
    }
    if b > hi {
        out.push((hi, b, v));
    }
    out
}

fn cmp_note(a: &Note, b: &Note) -> std::cmp::Ordering {
    a.at.total_cmp(&b.at)
        .then(a.dur.total_cmp(&b.dur))
        .then(a.pitch.cmp(&b.pitch))
        .then(a.vel.cmp(&b.vel))
}

/// Under speech the melody is silent and bass/pad quiet; in a hole nothing.
pub fn enforce(
    notes: &[(String, Vec<Note>)],
    speech: &[(f64, f64)],
    holes: &[(f64, f64)],
) -> Vec<(String, Vec<Note>)> {
    let sp: Vec<(f64, f64)> = speech.iter().map(|(a, b)| (a - 0.2, b + 0.2)).collect();
    notes
        .iter()
        .map(|(track, ns)| {
            let role = role_of(track);
            let melodic = MELODIC.contains(&role);
            let free = EXEMPT.contains(&role);
            let mut res = vec![];
            for n in ns {
                let mut pieces = vec![(n.at, n.at + n.dur, n.vel)];
                for (lo, hi) in holes {
                    pieces = pieces
                        .into_iter()
                        .flat_map(|(a, b, vv)| cut(a, b, vv, *lo, *hi, None))
                        .collect();
                }
                if !free {
                    for (lo, hi) in &sp {
                        pieces = pieces
                            .into_iter()
                            .flat_map(|(a, b, vv)| {
                                cut(
                                    a,
                                    b,
                                    vv,
                                    *lo,
                                    *hi,
                                    if melodic {
                                        None
                                    } else {
                                        Some(vv.min(QUIET_VEL))
                                    },
                                )
                            })
                            .collect();
                    }
                }
                for (a, b, vv) in pieces {
                    if b - a > if vv == n.vel { 0.15 } else { 1.0 } {
                        res.push(Note {
                            at: round4(a),
                            dur: round4(b - a),
                            pitch: n.pitch,
                            vel: vv,
                        });
                    }
                }
            }
            res.sort_by(cmp_note);
            (track.clone(), res)
        })
        .collect()
}
