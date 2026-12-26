//! Rendering a config: tracks (WAV or instrument) through their chains, keyed
//! sidechains, gain/pan, the master chain; and the library entry `session`
//! that sdsp-studio auditions.

use super::*;

/// Println only when the render reports (CLI); library renders stay silent.
macro_rules! progress {
    ($report:expr) => { if $report { println!(); } };
    ($report:expr, $($arg:tt)*) => { if $report { println!($($arg)*); } };
}


/// Load every distinct sidechain path once — a chain often keys several stages
/// off the same voice take.
///
/// A key can also be another track in the same config, written `track:<name>`.
/// That is what makes ducking possible headlessly: the kick's finished render
/// becomes the key that pulls the bass down, with no DAW routing involved.
pub(crate) struct SidechainCache {
    files: BTreeMap<String, Audio>,
    /// Tracks already rendered this run, by name, for `track:` keys.
    tracks: BTreeMap<String, Audio>,
}

impl SidechainCache {
    pub(crate) fn new() -> Self {
        Self { files: BTreeMap::new(), tracks: BTreeMap::new() }
    }
    /// Publish a finished track so later tracks can key off it.
    pub(crate) fn publish(&mut self, name: &str, audio: &Audio) {
        self.tracks.insert(name.to_string(), audio.clone());
    }
    fn get(&mut self, path: &str, frames: usize, sr: f64) -> Result<&Audio, String> {
        if let Some(name) = path.strip_prefix("track:") {
            return self.tracks.get(name).ok_or_else(|| {
                format!(
                    "sidechain 'track:{name}' — no track called '{name}' has been rendered yet. \
                     Tracks render in config order, so the key has to be declared above the \
                     track that ducks off it."
                )
            });
        }
        if !self.files.contains_key(path) {
            let mut a = Audio::load(Path::new(path))?;
            if (a.sr - sr).abs() > 1.0 {
                return Err(format!(
                    "sidechain {path} is {} Hz but the render is {sr} Hz — resample it first",
                    a.sr
                ));
            }
            check_finite(&format!("sidechain {path}"), &a)?;
            a.resize(frames);
            self.files.insert(path.to_string(), a);
        }
        Ok(self.files.get(path).unwrap())
    }
}

pub(crate) fn run_chain(
    label: &str,
    track: &str,
    mut cur: Audio,
    stages: &[ResolvedStage],
    default_sc: Option<&str>,
    sc_cache: &mut SidechainCache,
    bpm: Option<f64>,
    report: bool,
) -> Result<Audio, String> {
    for (i, st) in stages.iter().enumerate() {
        // Per-stage sidechain wins; "" disables; otherwise the chain default.
        let sc_path = match st.sidechain.as_deref() {
            Some("") => None,
            Some(p) => Some(p),
            None => default_sc,
        };
        let sc = match sc_path {
            Some(p) if st.spec.sidechain => Some(sc_cache.get(p, cur.frames(), cur.sr)?.clone()),
            Some(p) => {
                // Only worth reporting when the user named it on THIS stage; a
                // chain-level default is meant to land on every stage that can
                // use one and be ignored by the rest.
                if st.sidechain.as_deref().is_some_and(|x| !x.is_empty()) {
                    eprintln!(
                        "  note: {} has no sidechain input — ignoring '{p}' for this stage",
                        st.spec.key
                    );
                }
                None
            }
            None => None,
        };
        if bpm.is_none() {
            if let Some(name) = tempo_synced(st.spec.key, st.spec.params, &st.params, |id| st.points(id)) {
                warn_no_bpm(st.spec.key, name);
            }
        }
        if st.spec.key == "morph" {
            check_morph_target(st, sc.is_some(), &cur)?;
        }
        let io = StageIo { track, input: &cur, sidechain: sc.as_ref(), bpm };
        cur = (st.spec.render)(&st.params, &st.auto, io)?;
        check_finite(&format!("stage {} ({})", i + 1, st.spec.key), &cur)?;
        let mut tag = format!("{label}{}. {}", i + 1, st.spec.key);
        if sc.is_some() {
            tag.push_str(" +sc");
        }
        if report { measure(&tag, &cur); }
    }
    Ok(cur)
}

/// One NaN or infinity stays in every filter it meets and in the file, while the render reads as finished.
/// So it stops here, at the first signal that carries one.
fn check_finite(what: &str, a: &Audio) -> Result<(), String> {
    let first = |ch: &[f32]| ch.iter().position(|x| !x.is_finite());
    match first(&a.l).into_iter().chain(first(&a.r)).min() {
        None => Ok(()),
        Some(at) => Err(format!("{what}: a sample is not a number or is infinite, first at {:.3} s", at as f64 / a.sr)),
    }
}

/// Morph without a target timbre passes the voice through untouched, which reads as a finished render.
/// Source is a choice of three, so a curve is judged by every value the stage will be sent, one per
/// block: a ramp from 2 to 0 stops at 1 on the way.
fn check_morph_target(st: &ResolvedStage, keyed: bool, input: &Audio) -> Result<(), String> {
    let id = superduper_morph::P_SOURCE as u32;
    let blocks = (input.frames() + superduper_morph::engine::LATENCY).div_ceil(BLOCK as usize);
    let played: Option<Vec<(f32, f64)>> = st.points(id).map(|points| (0..blocks).map(|b| {
        let t = (b * BLOCK as usize) as f32 / input.sr as f32;
        (t, clamped(st.spec.params, id, interp_at(points, t)))
    }).collect());
    let takes = |source: f64| ever(st.spec.params, "Source", &st.params, |_| played.as_deref(), |v| f64::from((v as f32).round()) == source);
    if takes(0.0) && !keyed {
        return Err("morph: Source 0 takes its timbre from the sidechain and this stage has none; \
                    set `sidechain`, or Source = 2 (the Kubyz model)".into());
    }
    if takes(1.0) {
        return Err("morph: Source 1 is a timbre captured in the plugin window, and a render has none; \
                    use Source 0 with a `sidechain`, or 2 (the Kubyz model). A curve between 0 and 2 passes 1: \
                    make it a step, two points at the same second".into());
    }
    Ok(())
}

/// dB breakpoints → a per-sample linear gain curve. With no breakpoints this is
/// a single-element curve holding the static gain; `mix_from` reads past the end
/// by holding the last value, so one element behaves as a constant.
fn gain_curve(points: &[[f64; 2]], base_db: f64, frames: usize, sr: f64) -> Vec<f32> {
    if points.is_empty() {
        return vec![10f64.powf(base_db / 20.0) as f32; 1];
    }
    let pts: Vec<(f32, f64)> = points.iter().map(|p| (p[0] as f32, p[1])).collect();
    (0..frames)
        .map(|i| {
            let db = interp_at(&pts, i as f32 / sr as f32);
            10f64.powf(db / 20.0) as f32
        })
        .collect()
}
pub struct Stem {
    pub name: String,
    /// Post-chain, post-gain/pan audio this stem contributes when audible.
    pub audio: Audio,
    /// Muted in the written session. Audio remains available for audition.
    pub muted: bool,
    pub notes: Vec<(f64, f64, u16, f64)>,
    pub chain: Vec<String>,
}

pub struct Session {
    pub stems: Vec<Stem>,
    pub mix: Audio,
    pub master: Vec<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum SessionError {
    #[error("{field}: expected a finite value in {min}..={max}, got {value}")]
    Range { field: String, value: f64, min: f64, max: f64 },
    #[error("{0}")]
    Render(String),
}

impl From<String> for SessionError {
    fn from(message: String) -> Self { Self::Render(message) }
}

fn check_field(field: String, value: f64, min: f64, max: f64) -> Result<(), SessionError> {
    if !(min..=max).contains(&value) {
        return Err(SessionError::Range { field, value, min, max });
    }
    Ok(())
}

/// File-relative session inputs, including auditionable stems for muted tracks.
pub fn session(path: &Path) -> Result<Session, SessionError> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let value: toml::Value = toml::from_str(&raw).map_err(|e| format!("{e}"))?;
    let cfg: Config = opt_spec::absolutise(&value, path.parent().unwrap_or(Path::new(".")))
        .try_into().map_err(|e| format!("{e}"))?;
    if cfg.sample_rate.is_some_and(|sr| !sr.is_finite() || sr < 8000.0 || sr.fract() != 0.0)
        || !cfg.tail_s.is_finite()
        || cfg.track.iter().any(|t| t.duration_s.is_some_and(|d| !d.is_finite())) {
        return Err(SessionError::Render("invalid session rate or duration".into()));
    }
    // Points past the end are allowed (a hold point after the tail); times must be finite.
    let point = |field: String, time: f64, value: f64, min: f64, max: f64| {
        check_field(format!("{field}.time"), time, 0., f32::MAX as f64)?;
        check_field(format!("{field}.value"), value, min, max)?;
        Ok::<_, SessionError>(())
    };
    for (i, t) in cfg.track.iter().enumerate() {
        check_field(format!("track[{i}].gain_db"), t.gain_db.unwrap_or_default(), -60., 12.)?;
        check_field(format!("track[{i}].pan"), t.pan.unwrap_or_default(), -1., 1.)?;
        for (j, &[time, db]) in t.gain_automate.iter().enumerate() {
            point(format!("track[{i}].gain_automate[{j}]"), time, db, -60., 12.)?;
        }
    }
    let mut curves = |path: String, table: &toml::Table, defs: &[ParamDef], resolve: &dyn Fn(&str) -> Result<u32, String>| {
        for (key, list) in table {
            let id = resolve(key)?;
            let def = defs.iter().find(|d| d.id == id).ok_or_else(|| format!("{path}.automate.{key}: unknown parameter"))?;
            for (j, pair) in list.as_array().into_iter().flatten().enumerate() {
                let (time, value) = automation_point(&path, key, pair)?;
                point(format!("{path}.automate.{key}[{j}]"), time, value, def.min, def.max)?;
            }
        }
        Ok::<_, SessionError>(())
    };
    for (i, t) in cfg.track.iter().enumerate().filter(|(_, t)| !t.automate.is_empty()) {
        let spec = instruments().into_iter().find(|s| Some(s.key) == t.instrument.as_deref())
            .ok_or_else(|| format!("track[{i}].automate requires an instrument"))?;
        curves(format!("track[{i}]"), &t.automate, spec.params, &|k| spec.param(k))?;
    }
    for stage in cfg.track.iter().flat_map(|t| &t.stage).chain(&cfg.master).chain(&cfg.stage)
        .filter(|s| !s.automate.is_empty()) {
        let spec = spec_for(&stage.plugin)?;
        curves(stage.plugin.clone(), &stage.automate, spec.params, &|k| resolve_param(spec, k))?;
    }
    let mut stems = Vec::new();
    let mix = render(&cfg, None, Some(&mut stems))?;
    if mix.frames() == 0 { return Err(SessionError::Render("empty session".into())); }
    Ok(Session { stems, mix, master: cfg.master.iter().map(|s| s.plugin.clone()).collect() })
}

/// An instrument track, rendered once the mix length and rate are known.
pub(crate) struct InstrJob {
    key: String,
    render: InstRenderFn,
    params: ParamSet,
    texts: TextParams,
    motion: InstrumentMotion,
    /// (start_s, dur_s, midi key, CLAP velocity 0..1)
    notes: Vec<(f64, f64, u16, f64)>,
    duration_s: Option<f64>,
}

struct Track {
    name: String,
    audio: Audio,
    /// Present when this track is an instrument render rather than a WAV.
    /// The audio is rendered once the mix length and rate are known.
    instr: Option<InstrJob>,
    stages: Vec<ResolvedStage>,
    sidechain: Option<String>,
    gain_db: f64,
    pan: f32,
    gain_automate: Vec<[f64; 2]>,
    mute: bool,
}

pub(crate) fn render(cfg: &Config, cli_input: Option<PathBuf>, capture: Option<&mut Vec<Stem>>) -> Result<Audio, String> {
    // Library renders never write protocol-breaking progress to stdout.
    let report = capture.is_none();
    check_shape(cfg)?;
    if cli_input.is_some() && !cfg.track.is_empty() && cfg.track.iter().all(|t| t.input.is_some() || t.instrument.is_some()) {
        eprintln!("  note: no track reads the input file from the command line");
    }
    let mut tracks = build_tracks(cfg, cli_input)?;
    let sr = render_rate(cfg, &tracks)?;
    let frames = mix_frames(cfg, &tracks, sr);
    let written_notes = render_instruments(&mut tracks, frames, sr, report)?;
    progress!(
        report,
        "Rate: {sr:.0} Hz   Length: {:.2} s ({} tracks, {} master stages)",
        frames as f64 / sr,
        tracks.len(),
        cfg.master.len()
    );
    if tail_frames(cfg, sr) > 0 {
        progress!(report, "Tail: {:.2} s of silence appended", cfg.tail_s);
    }
    if let Some(sc) = cfg.sidechain.as_deref() {
        progress!(report, "Default sidechain: {sc}");
    }
    progress!(report);

    let mut sc_cache = SidechainCache::new();
    let multiple = tracks.len() > 1;
    let master = mix_tracks(cfg, tracks, frames, sr, written_notes, &mut sc_cache, capture)?;
    check_finite("the mix of the tracks", &master)?;

    if multiple || !cfg.master.is_empty() {
        progress!(report, "── master");
        if report { measure("mix", &master); }
    }
    let mut master_stages = Vec::new();
    for st in &cfg.master {
        master_stages.push(resolve_stage(st)?);
    }
    run_chain(
        "  ",
        "",
        master,
        &master_stages,
        cfg.sidechain.as_deref().filter(|p| !p.is_empty()),
        &mut sc_cache, cfg.bpm, report,
    )
}

/// How long a mix renders, at which rate, and what each track asks for before the tail.
pub(crate) struct Extent {
    pub sr: f64,
    /// Every track is padded or rendered to this, tail included.
    pub frames: usize,
    pub tracks: BTreeMap<String, usize>,
}

pub(crate) fn extent(cfg: &Config) -> Result<Extent, String> {
    let tracks = build_tracks(cfg, None)?;
    let sr = render_rate(cfg, &tracks)?;
    let frames = mix_frames(cfg, &tracks, sr);
    let tracks = tracks.iter().map(|t| (t.name.clone(), needed_frames(t, sr))).collect();
    Ok(Extent { sr, frames, tracks })
}

fn tail_frames(cfg: &Config, sr: f64) -> usize {
    (cfg.tail_s.max(0.0) * sr) as usize
}

fn mix_frames(cfg: &Config, tracks: &[Track], sr: f64) -> usize {
    tracks.iter().map(|t| needed_frames(t, sr)).max().unwrap_or(0) + tail_frames(cfg, sr)
}

/// Refuse what parses but that nothing would read.
pub(crate) fn check_shape(cfg: &Config) -> Result<(), String> {
    if let Some(bpm) = cfg.bpm.filter(|bpm| !(20.0..=999.0).contains(bpm)) {
        return Err(format!("bpm = {bpm}: expected 20..999"));
    }
    if !cfg.stage.is_empty() && !cfg.track.is_empty() {
        return Err("[[stage]] is the chain of a config without tracks, and this one has [[track]]: \
                    move those stages to [[track.stage]] or [[master]]".into());
    }
    for (i, t) in cfg.track.iter().enumerate().filter(|(_, t)| t.instrument.is_none()) {
        let instrument_only = [
            ("notes", !t.notes.is_empty()), ("preset", t.preset.is_some()), ("params", !t.params.is_empty()),
            ("automate", !t.automate.is_empty()), ("duration_s", t.duration_s.is_some()),
        ];
        if let Some((key, _)) = instrument_only.iter().find(|(_, set)| *set) {
            let name = t.name.clone().unwrap_or_else(|| format!("track {}", i + 1));
            return Err(format!("track '{name}': `{key}` is for `instrument` tracks and this one plays a WAV; \
                                an effect's settings go in its [[track.stage]]"));
        }
    }
    Ok(())
}

/// The track list: one `input` track for the single-chain form, else one per
/// `[[track]]` in config order.
fn build_tracks(cfg: &Config, cli_input: Option<PathBuf>) -> Result<Vec<Track>, String> {
    if cfg.track.is_empty() {
        let input = cli_input
            .clone()
            .ok_or("no input WAV — pass one on the command line or use [[track]] entries")?;
        let mut stages = Vec::new();
        for st in &cfg.stage {
            stages.push(resolve_stage(st)?);
        }
        return Ok(vec![Track {
            name: "input".into(),
            audio: Audio::load(&input)?,
            instr: None,
            stages,
            sidechain: None,
            gain_db: 0.0,
            pan: 0.0,
            gain_automate: Vec::new(),
            mute: false,
        }]);
    }
    let mut tracks = Vec::new();
    for (i, t) in cfg.track.iter().enumerate() {
        let mut track = build_track(i, t, cli_input.as_ref())?;
        if let Some(job) = &mut track.instr {
            job.motion.bpm = cfg.bpm;
            let curve = |id: u32| job.motion.curves.iter().find(|(d, _)| d.id == id).map(|(_, points)| points.as_slice());
            if let Some(name) = instruments().iter().find(|s| s.key == job.key).filter(|_| cfg.bpm.is_none())
                .and_then(|s| tempo_synced(s.key, s.params, &job.params, curve)) {
                warn_no_bpm(&job.key, name);
            }
        }
        tracks.push(track);
    }
    Ok(tracks)
}

fn build_track(i: usize, t: &TrackCfg, cli_input: Option<&PathBuf>) -> Result<Track, String> {
    let tname = t.name.clone().unwrap_or_else(|| format!("track {}", i + 1));
    let (audio, instr) = if let Some(ikey) = &t.instrument {
        if t.input.is_some() {
            return Err(format!(
                "track '{tname}': `instrument` and `input` are mutually exclusive"
            ));
        }
        (Audio::silence(0, 0.0), Some(instrument_job(t, &tname, ikey)?))
    } else {
        let path = match (&t.input, cli_input) {
            (Some(p), _) => PathBuf::from(p),
            (None, Some(p)) => p.clone(),
            (None, None) => {
                return Err(format!(
                    "track '{tname}' has no `input`, no `instrument`, and no CLI input"
                ))
            }
        };
        (Audio::load(&path)?, None)
    };
    let mut stages = Vec::new();
    for st in &t.stage {
        stages.push(resolve_stage(st)?);
    }
    if let Some(key) = &t.duck_from {
        stages.push(duck_stage(t, key)?);
    }
    if t.gain_db.is_some() && !t.gain_automate.is_empty() {
        eprintln!("  note: track '{tname}' sets gain_db and gain_automate; the curve is the level and gain_db is not added");
    }
    let mut gain_automate = t.gain_automate.clone();
    gain_automate.sort_by(|a, b| a[0].total_cmp(&b[0]));
    Ok(Track {
        name: tname,
        audio,
        instr,
        stages,
        sidechain: t.sidechain.clone(),
        gain_db: t.gain_db.unwrap_or(0.0),
        pan: t.pan.unwrap_or(0.0) as f32,
        gain_automate,
        mute: t.mute,
    })
}

pub(crate) fn instrument_job(t: &TrackCfg, tname: &str, ikey: &String) -> Result<InstrJob, String> {
    let ispec = instruments()
        .into_iter()
        .find(|s| s.key == ikey.as_str())
        .ok_or_else(|| {
            let keys: Vec<&str> = instruments().iter().map(|s| s.key).collect();
            format!(
                "track '{tname}': unknown instrument '{ikey}'. Available: {}",
                keys.join(", ")
            )
        })?;
    let notes = parse_notes(&t.notes, tname)?;
    if notes.is_empty() && ikey != "ambient" {
        return Err(format!(
            "track '{tname}': instrument '{ikey}' needs \
             `notes = [[start_s, dur_s, midi, velocity], …]`"
        ));
    }
    if ikey == "ambient" && t.duration_s.is_none() {
        return Err(format!(
            "track '{tname}': ambient plays without notes — set `duration_s`"
        ));
    }
    let mut params = ParamSet::new();
    let mut texts = TextParams::new();
    for (key, val) in t.params.iter() {
        if let Some(text) = val.as_str() {
            let id = ispec.param(key)?;
            if ispec.param("Preset").ok() == Some(id) {
                // A name for the recall, not for the label the plugin's parser would set.
                let index = (ispec.presets)().iter().position(|n| n.eq_ignore_ascii_case(text.trim()));
                let index = index.ok_or_else(|| format!("{ikey}: no preset called \"{text}\", see `--presets {ikey}`"))?;
                params.push((id, index as f64));
            } else {
                texts.push((id, text.to_string()));
            }
            continue;
        }
        let v = val
            .as_float()
            .or_else(|| val.as_integer().map(|x| x as f64))
            .or_else(|| val.as_bool().map(|b| if b { 1.0 } else { 0.0 }))
            .ok_or_else(|| format!("{ikey}.{key}: expected a number"))?;
        let id = ispec.param(key)?;
        params.push((id, in_range(ikey, ispec.params, id, v)?));
    }
    let mut motion = InstrumentMotion::resolve(&ispec, t.preset, &mut params, &t.automate)?;
    motion.track = tname.to_owned();
    if ["wave", "kubyz"].contains(&ikey.as_str()) && motion.preset.is_empty() {
        eprintln!("  note: {ikey} without a preset uses ~/.superduper-dsp/{ikey}/last.json");
    }
    Ok(InstrJob {
        key: ikey.clone(),
        render: ispec.render,
        params,
        texts,
        motion,
        notes,
        duration_s: t.duration_s,
    })
}

/// The compressor `duck_from` appends, keyed off the named track.
fn duck_stage(t: &TrackCfg, key: &str) -> Result<ResolvedStage, String> {
    // Fast attack so the duck lands on the transient, no lookahead
    // (ducking early sounds like a mistake), and the sidechain HPF
    // off — the key here IS low end, filtering it would deafen the
    // detector. The depth is Range, a hard floor on the reduction; the
    // threshold lies far enough below a -20 dBFS key that the steep ratio
    // always reaches that floor, so a louder key ducks no deeper.
    let depth = t.duck_db.unwrap_or(5.0).clamp(1.0, 24.0);
    let release = t.duck_release_ms.unwrap_or(90.0).clamp(5.0, 1000.0);
    let mut params: BTreeMap<String, f64> = BTreeMap::new();
    params.insert("Threshold".into(), -22.0 - 1.1 * depth);
    params.insert("Ratio".into(), 20.0);
    params.insert("Range".into(), depth);
    params.insert("Attack".into(), 0.5);
    params.insert("Release".into(), release);
    params.insert("Knee".into(), 3.0);
    params.insert("SC HPF".into(), 0.0);
    params.insert("Auto Rel".into(), 0.0);
    params.insert("Lookahead".into(), 0.0);
    params.insert("Mix".into(), 1.0);
    let cfg_stage = StageCfg {
        _name: None,
        plugin: "compressor".into(),
        preset: None,
        params: params
            .into_iter()
            .map(|(k, v)| (k, toml::Value::Float(v)))
            .collect(),
        automate: toml::Table::new(),
        sidechain: Some(format!("track:{key}")),
    };
    resolve_stage(&cfg_stage)
}

/// Instrument tracks have no rate of their own: the first WAV's rate wins,
/// and an all-instrument config falls back to `sample_rate` (default 48k).
fn render_rate(cfg: &Config, tracks: &[Track]) -> Result<f64, String> {
    let sr = tracks
        .iter()
        .find(|t| t.instr.is_none())
        .map(|t| t.audio.sr)
        .unwrap_or_else(|| cfg.sample_rate.unwrap_or(48_000.0));
    for t in tracks {
        if t.instr.is_none() && (t.audio.sr - sr).abs() > 1.0 {
            return Err(format!(
                "track '{}' is {} Hz but the render is {sr} Hz — all inputs must share a rate",
                t.name, t.audio.sr
            ));
        }
    }
    Ok(sr)
}

/// Frames a track needs before the tail: its WAV, or its last note / duration.
fn needed_frames(t: &Track, sr: f64) -> usize {
    match &t.instr {
        Some(j) => {
            let end = j
                .notes
                .iter()
                .map(|n| n.0 + n.1)
                .fold(0.0f64, f64::max)
                .max(j.duration_s.unwrap_or(0.0));
            (end * sr).ceil() as usize
        }
        None => t.audio.frames(),
    }
}

/// Notes in samples. A key has one note-off for all it holds, so notes that meet
/// or overlap on one key share it: the last of them ends the key, and the ones
/// before it have none (`usize::MAX`). A note that starts where another ends
/// comes after that end, whichever way the two times round.
pub(crate) fn note_events(notes: &[(f64, f64, u16, f64)], frames: usize, sr: f64) -> Vec<NoteEv> {
    let last = frames.saturating_sub(1);
    let at = |t: f64| (t * sr).round() as usize;
    let mut evs: Vec<NoteEv> = notes.iter()
        .map(|&(s, d, key, vel)| NoteEv { on: at(s), off: at(s + d).max(at(s) + 1).min(last), key, vel })
        .collect();
    evs.sort_by_key(|n| n.on);
    let mut sounding: BTreeMap<u16, usize> = BTreeMap::new();
    for i in 0..evs.len() {
        if let Some(j) = sounding.insert(evs[i].key, i) {
            if evs[j].off > evs[i].on {
                evs[i].off = evs[i].off.max(evs[j].off);
                evs[j].off = usize::MAX;
            }
        }
    }
    evs
}

/// Render every instrument track to `frames`, pad every WAV track to it.
/// Returns the notes of each instrument track by index (library renders only).
fn render_instruments(
    tracks: &mut [Track],
    frames: usize,
    sr: f64,
    report: bool,
) -> Result<BTreeMap<usize, Vec<(f64, f64, u16, f64)>>, String> {
    let mut written_notes = BTreeMap::new();
    for (index, t) in tracks.iter_mut().enumerate() {
        if let Some(job) = t.instr.take() {
            let evs = note_events(&job.notes, frames, sr);
            progress!(report, "── {} ← {} ({} notes)", t.name, job.key, evs.len());
            t.audio = (job.render)(&job.params, &job.texts, &job.motion, &evs, frames, sr)?;
            if !report { written_notes.insert(index, job.notes); }
        } else {
            t.audio.resize(frames);
        }
    }
    Ok(written_notes)
}

/// Each track through its chain, published as a key, then gain/pan into the
/// master bus; with `capture`, also kept as an auditionable stem.
fn mix_tracks(
    cfg: &Config,
    tracks: Vec<Track>,
    frames: usize,
    sr: f64,
    mut written_notes: BTreeMap<usize, Vec<(f64, f64, u16, f64)>>,
    sc_cache: &mut SidechainCache,
    mut capture: Option<&mut Vec<Stem>>,
) -> Result<Audio, String> {
    let report = capture.is_none();
    let mut master = Audio::silence(frames, sr);
    for (index, t) in tracks.into_iter().enumerate() {
        if t.mute {
            progress!(report, "── {} (muted — rendered as a key only)", t.name);
        } else if report {
            progress!(report, "── {}", t.name);
            measure("in", &t.audio);
        }
        let in_track = |e: String| format!("track '{}': {e}", t.name);
        check_finite("its audio before the chain", &t.audio).map_err(in_track)?;
        let default_sc = t.sidechain.as_deref().or(cfg.sidechain.as_deref());
        let rendered = run_chain(
            "  ",
            &t.name,
            t.audio,
            &t.stages,
            default_sc.filter(|p| !p.is_empty()),
            sc_cache, cfg.bpm, report,
        )?;
        // Publish before gain/pan: a key should follow the part's sound, not
        // the fader move the engineer makes afterwards.
        sc_cache.publish(&t.name, &rendered);
        if report && t.mute { continue; }
        let curve = gain_curve(&t.gain_automate, t.gain_db, frames, sr);
        if !t.gain_automate.is_empty() {
            let lo = t.gain_automate.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
            let hi = t.gain_automate.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
            progress!(report, "  gain automated {lo:+.1} … {hi:+.1} dB over {} points", t.gain_automate.len());
        } else if t.gain_db != 0.0 {
            progress!(report, "  gain {:+.1} dB", t.gain_db);
        }
        if t.pan.abs() > 0.001 {
            progress!(report, "  pan {:+.2} ({})", t.pan, if t.pan < 0.0 { "left" } else { "right" });
        }
        if !t.mute {
            master.mix_from(&rendered, &curve, t.pan);
        }
        if let Some(stems) = capture.as_mut() {
            let source = &cfg.track[index];
            let mut audio = Audio::silence(frames, sr);
            audio.mix_from(&rendered, &curve, t.pan);
            let mut chain: Vec<_> = source.instrument.iter().cloned()
                .chain(source.stage.iter().map(|s| s.plugin.clone())).collect();
            if source.duck_from.is_some() { chain.push("compressor".into()); }
            stems.push(Stem { name: t.name.clone(), muted: t.mute, audio, chain,
                notes: written_notes.remove(&index).unwrap_or_default() });
        }
    }
    Ok(master)
}
