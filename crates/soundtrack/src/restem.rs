//! restem: a finished song's REAPER stems, re-arranged on bars to a target
//! length, then mixed and mastered through sdsp-chain.
//!
//! What the trailer bed needed by hand (kubiz.RPP, 19 stems -> 2:05): the
//! project gives the track names, the tempo and the stem files (REAPER's
//! `RENDER_PATTERN` + `-NNN.wav`, NNN = track number); an edit list on bars
//! picks the song's pieces; every stem is spliced the same way; a duck keys
//! one track (a sub bass) off another (the kick); the master is saturated and
//! limited. Out come the cut stems, the sdsp-chain recipe, the mix, and a
//! Grid (`grid.json` + `grid.otio`) whose bars, sections and splice points
//! the film can cut to.
//!
//! Bars are counted from 0 at the project start, as in `grid.json`. Splices
//! are equal-gain linear crossfades centred on the bar line, so each piece
//! keeps its exact length and the output stays on the bar grid.
//!
//! AI-NOTE: lives as a `#[path]` module of the `soundtrack-restem` binary
//! because lib.rs / main.rs had another session's uncommitted work when this
//! landed (2026-12-20). Moving it into the library is `pub mod restem;` plus
//! a `restem` arm in main.rs; the code only uses `soundtrack::` paths.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use soundtrack::doc::{self, Extra};
use soundtrack::grid::{GBar, GPhrase, GPoint, GSection, Grid, PHRASE_BARS};
use soundtrack::tempo::TempoMap;
use soundtrack::theory::Key;

/// One track of the project and the stem REAPER rendered for it.
#[derive(Clone, Debug, PartialEq)]
pub struct StemTrack {
    /// 1-based track number, as REAPER numbers tracks and stems.
    pub num: u32,
    /// The track's name in the project ("" when unnamed).
    pub name: String,
    /// `NNN-slug`: the stem's name in the cut, the recipe and the mix.
    pub id: String,
    pub wav: PathBuf,
}

#[derive(Clone, Debug)]
pub struct Project {
    pub path: PathBuf,
    pub tracks: Vec<StemTrack>,
    pub bpm: f64,
    /// Beats per bar (quarter notes).
    pub beats_per_bar: f64,
    pub key: Key,
}

impl Project {
    pub fn bar_s(&self) -> f64 {
        self.beats_per_bar * 60.0 / self.bpm
    }

    /// A track by its number or its id / name (case-insensitive).
    pub fn track(&self, r: &str) -> Result<&StemTrack> {
        let r = r.trim();
        if let Ok(n) = r.parse::<u32>() {
            return self
                .tracks
                .iter()
                .find(|t| t.num == n)
                .ok_or_else(|| anyhow!("no track {n} in the project"));
        }
        let lo = r.to_lowercase();
        self.tracks
            .iter()
            .find(|t| t.id == lo || t.name.to_lowercase() == lo || t.id[4..] == lo)
            .ok_or_else(|| anyhow!("no track «{r}» in the project"))
    }
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() {
        "track".into()
    } else {
        out
    }
}

fn unquote(s: &str) -> String {
    let s = s.trim();
    for q in ['"', '\'', '`'] {
        if s.len() >= 2 && s.starts_with(q) && s.ends_with(q) {
            return s[1..s.len() - 1].to_string();
        }
    }
    s.to_string()
}

/// Track names (top-level `<TRACK` chunks, in order), `RENDER_PATTERN`,
/// `TEMPO`, and whether a tempo envelope moves the tempo.
fn scan(text: &str) -> (Vec<String>, Option<String>, (f64, u32, u32), bool) {
    let mut names = vec![];
    let mut pattern = None;
    let mut tempo = (120.0, 4, 4);
    let mut moves = false;
    let mut depth = 0usize;
    let mut track_depth: Option<usize> = None;
    let mut in_tempo_env = false;
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('<') {
            depth += 1;
            if t.starts_with("<TRACK") && track_depth.is_none() {
                track_depth = Some(depth);
                names.push(String::new());
            }
            in_tempo_env = t.starts_with("<TEMPOENVEX");
            continue;
        }
        if t == ">" {
            if track_depth == Some(depth) {
                track_depth = None;
            }
            in_tempo_env = false;
            depth = depth.saturating_sub(1);
            continue;
        }
        if track_depth == Some(depth) {
            if let Some(n) = t.strip_prefix("NAME ") {
                if let Some(last) = names.last_mut() {
                    *last = unquote(n);
                }
            }
        }
        if depth == 1 {
            if let Some(p) = t.strip_prefix("RENDER_PATTERN ") {
                pattern = Some(unquote(p));
            }
            if let Some(v) = t.strip_prefix("TEMPO ") {
                let tk: Vec<&str> = v.split_whitespace().collect();
                tempo = (
                    tk.first().and_then(|x| x.parse().ok()).unwrap_or(120.0),
                    tk.get(1).and_then(|x| x.parse().ok()).unwrap_or(4),
                    tk.get(2).and_then(|x| x.parse().ok()).unwrap_or(4),
                );
            }
        }
        if in_tempo_env && t.starts_with("PT ") {
            let bpm: f64 = t
                .split_whitespace()
                .nth(2)
                .and_then(|x| x.parse().ok())
                .unwrap_or(0.0);
            if (bpm - tempo.0).abs() > 1e-6 {
                moves = true;
            }
        }
    }
    (names, pattern, tempo, moves)
}

/// Read a project and find its rendered stems beside it.
pub fn read_project(path: &Path) -> Result<Project> {
    let text = std::fs::read_to_string(path).with_context(|| path.display().to_string())?;
    let (names, pattern, (bpm, num, den), moves) = scan(&text);
    if names.is_empty() {
        bail!("{}: no tracks", path.display());
    }
    if moves {
        bail!(
            "{}: the tempo changes inside the song; restem handles one tempo only",
            path.display()
        );
    }
    let dir = path.parent().unwrap_or(Path::new(".")).to_path_buf();
    let project = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let base = pattern
        .unwrap_or_else(|| "$project".into())
        .replace("$project", &project);
    let mut tracks = vec![];
    let mut missing = vec![];
    for (i, name) in names.iter().enumerate() {
        let num = i as u32 + 1;
        let wav = dir.join(format!("{base}-{num:03}.wav"));
        if !wav.exists() {
            missing.push(wav.display().to_string());
            continue;
        }
        tracks.push(StemTrack {
            num,
            name: name.clone(),
            id: format!("{num:03}-{}", slug(name)),
            wav,
        });
    }
    if tracks.is_empty() {
        bail!(
            "no stems beside {}: render them from REAPER as stems (expected e.g. {})",
            path.display(),
            missing.first().cloned().unwrap_or_default()
        );
    }
    for m in &missing {
        eprintln!("restem: no stem {m} (track left out: silent, or not rendered)");
    }
    // the key, as the soundtrack importer reads it (MIDI estimate, else C)
    let key = soundtrack::rpp::import(&text)
        .map(|i| i.arrangement.key)
        .unwrap_or_else(|_| Key::new("C", "major"));
    Ok(Project {
        path: path.to_path_buf(),
        tracks,
        bpm,
        beats_per_bar: num as f64 * 4.0 / den as f64,
        key,
    })
}

// ---------- the edit list ----------

/// One piece of the song: bars `from..to` (`to` None = the song's end),
/// with these tracks muted in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub name: String,
    pub from: u32,
    pub to: Option<u32>,
    pub mute: Vec<String>,
}

/// `name=2-20; repeat=8-20 mute 1 18; 20-end` (bars from 0; names optional).
pub fn parse_edits(spec: &str) -> Result<Vec<Edit>> {
    let mut out = vec![];
    for (i, part) in spec
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .enumerate()
    {
        let (name, rest) = match part.split_once('=') {
            Some((n, r)) => (n.trim().to_string(), r.trim()),
            None => (format!("edit-{}", i + 1), part),
        };
        let mut words = rest.split_whitespace();
        let range = words.next().ok_or_else(|| anyhow!("empty edit «{part}»"))?;
        let (a, b) = range
            .split_once('-')
            .ok_or_else(|| anyhow!("edit «{part}»: bars as from-to (to may be «end»)"))?;
        let from: u32 = a
            .trim()
            .parse()
            .map_err(|_| anyhow!("edit «{part}»: bad bar «{a}»"))?;
        let to = match b.trim() {
            "end" => None,
            x => Some(
                x.parse::<u32>()
                    .map_err(|_| anyhow!("edit «{part}»: bad bar «{x}»"))?,
            ),
        };
        if to.is_some_and(|t| t <= from) {
            bail!("edit «{part}»: ends before it starts");
        }
        let mut mute = vec![];
        match words.next() {
            None => {}
            Some("mute") => mute.extend(
                words
                    .flat_map(|w| w.split(','))
                    .filter(|w| !w.is_empty())
                    .map(String::from),
            ),
            Some(w) => bail!("edit «{part}»: «{w}» — only «mute <tracks>» may follow the bars"),
        }
        if mute.is_empty() && rest.split_whitespace().nth(1) == Some("mute") {
            bail!("edit «{part}»: «mute» names no track");
        }
        out.push(Edit {
            name,
            from,
            to,
            mute,
        });
    }
    if out.is_empty() {
        bail!("an empty edit list");
    }
    Ok(out)
}

/// The edit list the length asks for when none is given: the whole song, and
/// the difference made up in whole phrases (4 bars) at the phrase line nearest
/// the song's middle — repeated before it when the target is longer, cut
/// after it when shorter.
pub fn auto_edits(song_s: f64, bar_s: f64, target_s: f64) -> Vec<Edit> {
    let phrase_s = PHRASE_BARS as f64 * bar_s;
    let phrases = ((target_s - song_s) / phrase_s).round() as i64;
    let song_bars = (song_s / bar_s).floor() as u32;
    let mid = ((song_bars as f64 / 2.0 / PHRASE_BARS as f64).round() as u32 * PHRASE_BARS)
        .max(PHRASE_BARS);
    let e = |name: &str, from: u32, to: Option<u32>| Edit {
        name: name.into(),
        from,
        to,
        mute: vec![],
    };
    if phrases == 0 || mid >= song_bars {
        return vec![e("song", 0, None)];
    }
    if phrases > 0 {
        let span = (phrases as u32 * PHRASE_BARS).min(mid);
        let mut out = vec![e("first-half", 0, Some(mid))];
        let mut left = phrases as u32 * PHRASE_BARS;
        while left > 0 {
            let n = left.min(span);
            out.push(e("repeat", mid - n, Some(mid)));
            left -= n;
        }
        out.push(e("second-half", mid, None));
        out
    } else {
        let cut = ((-phrases) as u32 * PHRASE_BARS).min(song_bars - mid);
        vec![
            e("first-half", 0, Some(mid)),
            e("second-half", mid + cut, None),
        ]
    }
}

/// Where each edit lands: (output start, source start, length), seconds.
pub fn layout(edits: &[Edit], bar_s: f64, song_s: f64) -> Result<Vec<(f64, f64, f64)>> {
    let mut t = 0.0;
    let mut out = vec![];
    for (i, e) in edits.iter().enumerate() {
        let a = e.from as f64 * bar_s;
        let b = e.to.map(|x| x as f64 * bar_s).unwrap_or(song_s);
        if a >= song_s - 1e-9 || b > song_s + bar_s * 0.5 {
            bail!(
                "edit {} (bars {}-{}) runs past the song's {:.2} s",
                e.name,
                e.from,
                e.to.map(|x| x.to_string()).unwrap_or("end".into()),
                song_s
            );
        }
        if e.to.is_none() && i + 1 != edits.len() {
            eprintln!("restem: edit {} runs to the song's end but is not the last; the next one starts off the bar grid", e.name);
        }
        let b = b.min(song_s);
        out.push((t, a, b - a));
        t += b - a;
    }
    Ok(out)
}

/// One stem's channels spliced by `layout`, a centred linear crossfade of
/// `xfade` samples at every splice; `gains[k]` scales piece k (0 = muted).
pub fn splice(
    src: &[Vec<f32>],
    sr: f64,
    lay: &[(f64, f64, f64)],
    gains: &[f32],
    xfade: usize,
) -> Vec<Vec<f32>> {
    let s = |x: f64| (x * sr).round() as i64;
    let total = lay.last().map(|&(o, _, l)| s(o + l)).unwrap_or(0).max(0) as usize;
    let half = (xfade / 2) as i64;
    let n = (2 * half).max(1) as f32;
    let mut out = vec![vec![0.0f32; total]; src.len()];
    for (k, &(o, a, l)) in lay.iter().enumerate() {
        let g = gains.get(k).copied().unwrap_or(1.0);
        if g == 0.0 {
            continue;
        }
        let (o0, o1) = (s(o), s(o + l));
        let first = k == 0;
        let last = k + 1 == lay.len();
        let lo = if first { o0 } else { o0 - half };
        let hi = if last { o1 } else { o1 + half };
        let shift = s(a) - o0;
        for j in lo.max(0)..hi.min(total as i64) {
            let mut w = g;
            if !first && j < o0 + half {
                w *= (j - (o0 - half)) as f32 / n;
            }
            if !last && j >= o1 - half {
                w *= 1.0 - (j - (o1 - half)) as f32 / n;
            }
            let si = j + shift;
            for (c, ch) in src.iter().enumerate() {
                if si >= 0 && (si as usize) < ch.len() {
                    out[c][j as usize] += w * ch[si as usize];
                }
            }
        }
    }
    out
}

// ---------- audio files ----------

pub fn read_wav(p: &Path) -> Result<(Vec<Vec<f32>>, u32)> {
    let mut r = hound::WavReader::open(p).with_context(|| p.display().to_string())?;
    let spec = r.spec();
    let ch = spec.channels.max(1) as usize;
    let flat: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            r.samples::<i32>()
                .map(|x| x.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()?
        }
    };
    let mut out = vec![Vec::with_capacity(flat.len() / ch); ch];
    for (i, v) in flat.into_iter().enumerate() {
        out[i % ch].push(v);
    }
    Ok((out, spec.sample_rate))
}

pub fn write_wav(p: &Path, chans: &[Vec<f32>], sr: u32) -> Result<()> {
    let spec = hound::WavSpec {
        channels: chans.len() as u16,
        sample_rate: sr,
        bits_per_sample: 32,
        sample_format: hound::SampleFormat::Float,
    };
    let mut w = hound::WavWriter::create(p, spec).with_context(|| p.display().to_string())?;
    let n = chans.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..n {
        for c in chans {
            w.write_sample(c.get(i).copied().unwrap_or(0.0))?;
        }
    }
    w.finalize()?;
    Ok(())
}

// ---------- the mix ----------

/// `sub:key[:dB[:release ms]]` — `sub` ducks under `key`.
#[derive(Clone, Debug, PartialEq)]
pub struct Duck {
    pub track: String,
    pub key: String,
    pub db: f64,
    pub release_ms: f64,
}

pub fn parse_duck(s: &str) -> Result<Duck> {
    let p: Vec<&str> = s.split(':').collect();
    if p.len() < 2 || p.len() > 4 {
        bail!("--duck «{s}»: track:key[:dB[:release ms]]");
    }
    let num = |i: usize, d: f64| -> Result<f64> {
        p.get(i)
            .map(|x| {
                x.parse::<f64>()
                    .map_err(|_| anyhow!("--duck «{s}»: «{x}» is not a number"))
            })
            .unwrap_or(Ok(d))
    };
    Ok(Duck {
        track: p[0].into(),
        key: p[1].into(),
        db: num(2, 5.0)?,
        release_ms: num(3, 110.0)?,
    })
}

#[derive(Clone, Debug)]
pub struct Mix {
    /// Every stem's gain into the sum (the stems usually sum hot).
    pub headroom_db: f64,
    pub saturate_drive: f64,
    pub saturate_mix: f64,
    pub limit_in_db: f64,
    pub ceiling_db: f64,
    pub ducks: Vec<Duck>,
    /// Tracks already in the cut's time (parts made for the new arrangement),
    /// mixed at the stems' headroom plus their own gain, before the master.
    pub adds: Vec<Added>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Added {
    pub wav: PathBuf,
    pub gain_db: f64,
}

/// `part.wav[:gain dB]` (the gain is over the stems' headroom).
pub fn parse_add(s: &str) -> Result<Added> {
    if let Some((path, g)) = s.rsplit_once(':') {
        if let Ok(gain_db) = g.trim().parse::<f64>() {
            return Ok(Added {
                wav: PathBuf::from(path),
                gain_db,
            });
        }
    }
    Ok(Added {
        wav: PathBuf::from(s),
        gain_db: 0.0,
    })
}

impl Default for Mix {
    /// The trailer bed's mix (kubiz.RPP, 2026-12-20): -8 dB a stem, light
    /// tape saturation, limiter at +4.5 dB in, -1 dBTP: about -15 LUFS.
    fn default() -> Self {
        Mix {
            headroom_db: -8.0,
            saturate_drive: 2.0,
            saturate_mix: 0.35,
            limit_in_db: 4.5,
            ceiling_db: -1.0,
            ducks: vec![],
            adds: vec![],
        }
    }
}

/// The sdsp-chain recipe: one track per cut stem, keys before the tracks
/// they duck (a key must be rendered before its user), then the master.
/// Each stem is (id, wav, gain over the headroom).
pub fn chain_toml(
    stems: &[(String, PathBuf, f64)],
    mix: &Mix,
    sr: u32,
    out: &Path,
) -> Result<String> {
    let q = |p: &Path| soundtrack::render::toml_str(p);
    let keys: Vec<&str> = mix.ducks.iter().map(|d| d.key.as_str()).collect();
    let mut order: Vec<&(String, PathBuf, f64)> = stems.iter().collect();
    order.sort_by_key(|(id, _, _)| !keys.contains(&id.as_str()));
    for d in &mix.ducks {
        for id in [&d.track, &d.key] {
            if !stems.iter().any(|(s, _, _)| s == id) {
                bail!("--duck names {id}, which has no stem");
            }
        }
        if keys.contains(&d.track.as_str()) {
            bail!(
                "{} both ducks and keys a duck; sdsp-chain renders keys first",
                d.track
            );
        }
    }
    let mut t = format!("sample_rate = {sr}\nout = \"{}\"\n", q(out));
    for (id, wav, gain) in order {
        let _ = write!(
            t,
            "\n[[track]]\nname = \"{id}\"\ninput = \"{}\"\ngain_db = {:?}\n",
            q(wav),
            mix.headroom_db + gain
        );
        if let Some(d) = mix.ducks.iter().find(|d| &d.track == id) {
            let _ = write!(
                t,
                "duck_from = \"{}\"\nduck_db = {:?}\nduck_release_ms = {:?}\n",
                d.key, d.db, d.release_ms
            );
        }
    }
    let _ = write!(
        t,
        "\n[[master]]\nplugin = \"saturator\"\nparams = {{ \"Drive\" = {:?}, \"Mix\" = {:?} }}\n\n[[master]]\nplugin = \"limiter\"\nparams = {{ \"Ceiling\" = {:?}, \"Input\" = {:?} }}\n",
        mix.saturate_drive, mix.saturate_mix, mix.ceiling_db, mix.limit_in_db
    );
    Ok(t)
}

// ---------- the grid ----------

/// The cut's Grid: a section per edit, phrases of 4 bars inside each, a
/// `splice` hit at every join, one bar line every bar.
/// `muted[k]` are the track ids silent in edit k.
pub fn grid(p: &Project, edits: &[Edit], lay: &[(f64, f64, f64)], muted: &[Vec<String>]) -> Grid {
    let bar_s = p.bar_s();
    let length_s = lay.last().map(|&(o, _, l)| o + l).unwrap_or(0.0);
    let length_bars = (length_s / bar_s - 1e-6).ceil().max(0.0) as u32;
    let bar_at = |t: f64| (t / bar_s + 1e-6).floor() as u32;
    let mut sections = vec![];
    let mut phrases = vec![];
    let mut hits = vec![];
    for (k, (e, &(o, a, l))) in edits.iter().zip(lay).enumerate() {
        let bar = bar_at(o);
        let bars = ((l / bar_s) - 1e-6).ceil().max(1.0) as u32;
        let mut ex = Extra::new();
        ex.insert("song_bars".into(), serde_json::json!([e.from, e.to]));
        ex.insert("song_t0".into(), serde_json::json!(a));
        if let Some(m) = muted.get(k).filter(|m| !m.is_empty()) {
            ex.insert("muted".into(), serde_json::json!(m));
        }
        sections.push(GSection {
            id: e.name.clone(),
            role: e.name.clone(),
            energy: 0.5,
            energy_label: doc::energy_label(0.5).into(),
            bar,
            bars,
            t0: o,
            t1: o + l,
            key: p.key.clone(),
            scale: p.key.scale().to_vec(),
            layers: vec![],
            chords: vec![],
            slots: None,
            extra: ex,
        });
        let mut b = 0;
        while b < bars {
            let n = PHRASE_BARS.min(bars - b);
            phrases.push(GPhrase {
                section: e.name.clone(),
                bar: bar + b,
                bars: n,
                t0: o + b as f64 * bar_s,
                t1: (o + (b + n) as f64 * bar_s).min(o + l),
                extra: Extra::new(),
            });
            b += n;
        }
        if k > 0 {
            hits.push(GPoint {
                name: format!("splice {}", e.name),
                bar,
                beat: 0.0,
                t: o,
                kind: "music".into(),
            });
        }
    }
    let bars: Vec<GBar> = (0..=length_bars)
        .map(|b| GBar {
            bar: b,
            beat: b as f64 * p.beats_per_bar,
            t: b as f64 * bar_s,
            sig: format!("{}/4", p.beats_per_bar),
        })
        .collect();
    let mut tempo = TempoMap::constant(p.bpm);
    if let Some(pt) = tempo.points.first_mut() {
        pt.sig = Some(format!("{}/4", p.beats_per_bar));
    }
    let source = format!(
        "{}, {} stems re-arranged by soundtrack restem",
        p.path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("project"),
        p.tracks.len()
    );
    let mut g = Grid {
        opensoundtrack: doc::version(),
        summary: String::new(),
        kind: "grid".into(),
        source,
        key: p.key.clone(),
        bpm: p.bpm,
        bpm_label: doc::bpm_label(p.bpm).into(),
        length_s,
        length_bars,
        tempo,
        sections,
        phrases,
        hits,
        motif_onsets: vec![],
        downbeats: bars
            .iter()
            .take(length_bars as usize)
            .map(|b| b.t)
            .collect(),
        bars,
        extra: Extra::new(),
    };
    let secs: Vec<String> = g
        .sections
        .iter()
        .map(|s| format!("{} at {:.1} s", s.role, s.t0))
        .collect();
    g.summary = doc::clip_summary(format!(
        "Music grid, {}, {:.0} bpm, {} bars over {:.1} s; sections: {}.",
        g.source,
        g.bpm,
        g.length_bars,
        g.length_s,
        secs.join(", ")
    ));
    g
}

// ---------- the command ----------

pub struct Opts {
    pub project: PathBuf,
    pub edits: Option<String>,
    pub length: Option<f64>,
    pub out: PathBuf,
    pub mix: Mix,
    pub xfade_ms: f64,
    pub fps: f64,
    /// Write stems, recipe and grid; do not run sdsp-chain.
    pub dry: bool,
    pub chain: Option<PathBuf>,
    /// Tracks silent through the whole cut (an instrumental: the vocals).
    pub mute: Vec<String>,
}

pub struct Report {
    pub length_s: f64,
    pub toml: PathBuf,
    pub mix: Option<PathBuf>,
    pub lufs: Option<f64>,
    pub grid: Grid,
}

pub fn run(o: &Opts) -> Result<Report> {
    let p = read_project(&o.project)?;
    let bar_s = p.bar_s();
    let mut song_s: f64 = 0.0;
    let mut sr = 0;
    for t in &p.tracks {
        let r = hound::WavReader::open(&t.wav).with_context(|| t.wav.display().to_string())?;
        let spec = r.spec();
        if sr != 0 && spec.sample_rate != sr {
            bail!(
                "{}: {} Hz, the other stems {sr} Hz",
                t.wav.display(),
                spec.sample_rate
            );
        }
        sr = spec.sample_rate;
        song_s = song_s.max(r.duration() as f64 / sr as f64);
    }
    let edits = match (&o.edits, o.length) {
        (Some(e), _) => parse_edits(e)?,
        (None, Some(len)) => auto_edits(song_s, bar_s, len),
        (None, None) => bail!("give --edits, --length, or both"),
    };
    let lay = layout(&edits, bar_s, song_s)?;
    let length_s = lay.last().map(|&(o, _, l)| o + l).unwrap_or(0.0);
    if let Some(target) = o.length {
        if (length_s - target).abs() > bar_s / 2.0 {
            bail!(
                "the edit list makes {length_s:.2} s, the target is {target:.2} s (more than half a bar off); adjust the edits"
            );
        }
    }
    // mutes resolve to track ids up front, so a typo fails before any audio work
    let mut muted: Vec<Vec<String>> = vec![];
    for e in &edits {
        let mut m: Vec<String> = e
            .mute
            .iter()
            .chain(&o.mute)
            .map(|m| p.track(m).map(|t| t.id.clone()))
            .collect::<Result<_>>()?;
        m.dedup();
        muted.push(m);
    }
    let mut mix = o.mix.clone();
    for d in &mut mix.ducks {
        d.track = p.track(&d.track)?.id.clone();
        d.key = p.track(&d.key)?.id.clone();
    }
    let stem_dir = o.out.join("stems");
    std::fs::create_dir_all(&stem_dir).with_context(|| stem_dir.display().to_string())?;
    let xfade = ((o.xfade_ms / 1000.0) * sr as f64).round() as usize;
    let mut stems = vec![];
    for t in &p.tracks {
        let (chans, _) = read_wav(&t.wav)?;
        let gains: Vec<f32> = muted
            .iter()
            .map(|m| if m.contains(&t.id) { 0.0 } else { 1.0 })
            .collect();
        let cut = splice(&chans, sr as f64, &lay, &gains, xfade);
        let dst = stem_dir.join(format!("{}.wav", t.id));
        write_wav(&dst, &cut, sr)?;
        stems.push((t.id.clone(), dst.canonicalize()?, 0.0));
    }
    // added parts are already in the cut's time: fitted to its length, not cut
    let frames = (length_s * sr as f64).round() as usize;
    for a in &mix.adds {
        let (mut chans, asr) = read_wav(&a.wav)?;
        if asr != sr {
            bail!("{}: {asr} Hz, the stems {sr} Hz", a.wav.display());
        }
        let id = format!(
            "add-{}",
            slug(a.wav.file_stem().and_then(|s| s.to_str()).unwrap_or("part"))
        );
        if stems.iter().any(|(s, _, _)| *s == id) {
            bail!("two added parts named {id}");
        }
        for c in &mut chans {
            c.resize(frames, 0.0);
        }
        let dst = stem_dir.join(format!("{id}.wav"));
        write_wav(&dst, &chans, sr)?;
        stems.push((id, dst.canonicalize()?, a.gain_db));
    }
    let out_abs = std::fs::canonicalize(&o.out)?;
    let mix_wav = out_abs.join("mix.wav");
    let toml = o.out.join("mix.toml");
    std::fs::write(&toml, chain_toml(&stems, &mix, sr, &mix_wav)?)?;
    let g = grid(&p, &edits, &lay, &muted);
    doc::write(&o.out.join("grid.json"), &serde_json::to_value(&g)?)?;
    doc::write(
        &o.out.join("grid.otio"),
        &soundtrack::otio::grid_to_otio(&g, o.fps),
    )?;
    let (mix_out, lufs) = if o.dry {
        (None, None)
    } else {
        let bin = o
            .chain
            .clone()
            .unwrap_or_else(soundtrack::render::chain_bin);
        let text = soundtrack::render::run_chain(&bin, &toml)?;
        std::fs::write(o.out.join("chain.log"), &text)?;
        (Some(mix_wav), soundtrack::render::master_lufs(&text))
    };
    Ok(Report {
        length_s,
        toml,
        mix: mix_out,
        lufs,
        grid: g,
    })
}
