//! `soundtrack`: music and sound under a film. See `soundtrack help`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;
use soundtrack::arc::Arc;
use soundtrack::commands::{self, Command};
use soundtrack::form::{self, Form};
use soundtrack::generate::{self, Theme};
use soundtrack::grid::Grid;
use soundtrack::model::{Arrangement, Seeds};
use soundtrack::ost::OpenSoundtrack;
use soundtrack::plan::{self, Plan};
use soundtrack::{doc, fit, legacy, otio, rpp, smf, snapshot, style};

const HELP: &str = "soundtrack — one dramaturgy drives the music and the cuts

  soundtrack styles                                      the stock styles: what each is and when to use it
  soundtrack templates                                   stock and local templates
  soundtrack themes                                      shared theme and brand files
  soundtrack arc <template-id|file> | --from-script <script.json|md> [--bpm N] [--out F]
  soundtrack realise <template|arc> --theme <theme.json|brand.json> [--style pop] [--length S] [--out DIR]
  soundtrack sketch <theme.json> [--form \"intro:8,verse:16,…\" | --length S] [--style pop] [--out DIR]
  soundtrack plan --grid grid.json [--shots N] [--old plan.json] [--out plan.json]
  soundtrack plan <arrangement.json|template> [--length S] [--old plan.json] [--out plan.json]
  soundtrack fit-music --form <form.json|timeline.otio> --theme <theme.json> [--bpm N] [--style pop] [--out DIR]
  soundtrack fit-cuts --grid grid.json --cuts cuts.json [--tolerance 0.25] [--out F]
  soundtrack regen <arrangement.json> --layer <harmony|bass|melody|drums> [--seed N]
  soundtrack cmd <arrangement.json> '<command json>'      any typed command (with history)
  soundtrack undo <arrangement.json>
  soundtrack grooves [--tag T] [--json]    the drum groove library (hand-written + gmd:<style> statistics)
  soundtrack grooves show <id>             a step grid of one groove
  soundtrack grooves sample <id> [--with <id2> --t 0.5] [--bars 4] [--seed 3] [--density 0.5] [--feel <id>] [--fill N]
  soundtrack progressions [--mood M] [--role R] [--mode major|minor] [--json]   the progression library
  soundtrack progressions sample [--role chorus] [--mode major] [--bars 8] [--seed 3] [--key C] [--cadence]
                                                         a chord sequence from the Billboard n-gram model
  soundtrack vocab                                       section roles, layers, levels (ru/en) as JSON
  soundtrack restyle <arrangement.json> <style> [--out DIR]   same theme (harmony, melody) in another style
  soundtrack render <arrangement.json> [--style S] [--out dir]   play it on SuperDuper DSP (sdsp-chain)
  soundtrack midi <arrangement.json> [--out score.mid]
  soundtrack midi-import <file.mid> --key D [--mode minor] [--out arrangement.json]
  soundtrack rpp export <arrangement.json> [--out project.rpp]
  soundtrack rpp import <project.rpp> [--out arrangement.json]
  soundtrack rpp diff <project.rpp>
  soundtrack arrange <theme.json> [--form SPEC | --form-file form.json | --length S] [--theme2 t.json] [--out DIR]
                                                         the sdsp-score arranger (parity engine)
  soundtrack style-from-snapshot <snapshot.json> --map <map.toml> [--out style.toml] [--theme-out theme.json] [--chain sdsp-chain]
                                                         a REAPER snapshot → a style (+ theme); the map names the song's tracks and sections
  soundtrack validate <file.json>

DIR outputs: arrangement.json, grid.json, grid.otio, plan.json, plan.otio, score.mid.";

struct Args {
    pos: Vec<String>,
    flags: BTreeMap<String, String>,
}

fn parse(args: &[String]) -> Args {
    let mut pos = vec![];
    let mut flags = BTreeMap::new();
    let mut i = 0;
    while i < args.len() {
        if let Some(k) = args[i].strip_prefix("--") {
            let v = args.get(i + 1).filter(|v| !v.starts_with("--")).cloned();
            if v.is_some() {
                i += 1;
            }
            flags.insert(k.to_string(), v.unwrap_or_else(|| "true".into()));
        } else {
            pos.push(args[i].clone());
        }
        i += 1;
    }
    Args { pos, flags }
}

impl Args {
    fn get(&self, k: &str) -> Option<&str> {
        self.flags.get(k).map(String::as_str)
    }
    fn num(&self, k: &str) -> Result<Option<f64>> {
        self.get(k)
            .map(|v| {
                v.parse::<f64>()
                    .map_err(|_| anyhow!("--{k}: «{v}» is not a number"))
            })
            .transpose()
    }
    fn need(&self, i: usize, what: &str) -> Result<&str> {
        self.pos
            .get(i)
            .map(String::as_str)
            .ok_or_else(|| anyhow!("missing {what}\n\n{HELP}"))
    }
}

fn load_theme(path: &str, name: Option<&str>) -> Result<(Theme, Option<String>)> {
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(soundtrack::library::resolve(path)?).with_context(|| path.to_string())?)?;
    if v.get("identity").is_some() {
        let o: OpenSoundtrack = serde_json::from_value(v)?;
        o.validate().map_err(|e| anyhow!(e))?;
        let selected = match name {
            Some(n) => o.themes.iter().find(|t| t.name == n),
            None => o.themes.first(),
        };
        let st = selected
            .and_then(|t| t.style.as_ref())
            .and_then(|s| s.as_str())
            .map(String::from);
        return Ok((
            o.gen_theme(name)
                .ok_or_else(|| anyhow!("{path}: no theme"))?,
            st,
        ));
    }
    let st = v.get("style").and_then(|s| s.as_str()).map(String::from);
    Ok((Theme::from_value(&v)?, st))
}

fn seeds(a: &Args) -> Result<Seeds> {
    let s = a.num("seed")?.map(|x| x as u64).unwrap_or(1);
    Ok(Seeds {
        harmony: s,
        bass: s + 1,
        melody: s + 2,
        drums: s + 3,
    })
}

fn write_all(dir: &Path, arr: &Arrangement, shots: Option<u32>) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    doc::write(&dir.join("arrangement.json"), arr)?;
    let g = Grid::from_arrangement(arr);
    doc::write(&dir.join("grid.json"), &g)?;
    doc::write(&dir.join("grid.otio"), &otio::grid_to_otio(&g, 24.0))?;
    let p = Plan::from_grid(&g, shots);
    doc::write(&dir.join("plan.json"), &p)?;
    doc::write(&dir.join("plan.otio"), &otio::plan_to_otio(&p, 24.0))?;
    let notes = fit::duck_speech(arr, arr.realise());
    std::fs::write(dir.join("score.mid"), smf::arrangement_midi(arr, &notes))?;
    println!("{}", arr.summary);
    println!("{}", p.summary);
    println!(
        "wrote {}/{{arrangement,grid,plan}}.json, grid.otio, plan.otio, score.mid",
        dir.display()
    );
    Ok(())
}

fn out_dir(a: &Args) -> PathBuf {
    PathBuf::from(a.get("out").unwrap_or("out"))
}

fn print_or_write<T: serde::Serialize>(a: &Args, v: &T) -> Result<()> {
    match a.get("out") {
        Some(p) => {
            doc::write(Path::new(p), v)?;
            println!("wrote {p}");
        }
        None => println!("{}", doc::to_string(v)?),
    }
    Ok(())
}

fn realise_arc(
    arc: &Arc,
    length: Option<f64>,
    theme: &Theme,
    st: &style::Style,
    seeds: Seeds,
) -> Result<Arrangement> {
    let target = length.or_else(|| arc.length_targets.first().copied());
    // a theme's tempo is the piece's tempo: the template's range moves to it
    // (±15 %); when no bar count fits there, the template's range, nearest to it
    let mut near = arc.clone();
    let mut at = arc.clone();
    if let Some(b) = theme.bpm {
        near.tempo.prefer = b;
        at.tempo.prefer = b;
        at.tempo.min = b * 0.85;
        at.tempo.max = b * 1.15;
    }
    let (arc, bpm) = match target {
        Some(t) => at
            .fit_length(t)
            .or_else(|_| near.fit_length(t))
            .map_err(|e| anyhow!(e))?,
        None => (at.clone(), at.tempo.prefer),
    };
    Ok(generate::build(&arc, theme, st, bpm, seeds))
}

fn is_kind(p: &str, kind: &str) -> bool {
    std::fs::read_to_string(p)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .is_some_and(|v| v.get("kind").and_then(Value::as_str) == Some(kind))
}

fn load_form(p: &str) -> Result<Form> {
    if p.ends_with(".otio") {
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p)?)?;
        return otio::form_from_otio(&v);
    }
    Form::load(Path::new(p))
}

fn grooves_cmd(a: &Args) -> Result<()> {
    use soundtrack::grooves as gr;
    let get = |id: &str| gr::require(id).map_err(|e| anyhow!(e));
    match a.pos.first().map(String::as_str) {
        Some("show") => {
            let g = get(a.need(1, "a groove id")?)?;
            print!("{}", gr::ascii(g));
            println!("{}", g.name);
            if !g.note.is_empty() {
                println!("{}", g.note);
            }
        }
        Some("sample") => {
            let mut g = get(a.need(1, "a groove id")?)?.clone();
            if let Some(w) = a.get("with") {
                g = gr::mix(&g, get(w)?, a.num("t")?.unwrap_or(0.5)).map_err(|e| anyhow!(e))?;
                print!("{}", gr::ascii(&g));
            }
            let bars = a.num("bars")?.unwrap_or(4.0).clamp(1.0, 64.0) as usize;
            let seed = a.num("seed")?.unwrap_or(1.0) as u64;
            let density = a.num("density")?.unwrap_or(0.5);
            let fill = a.num("fill")?.unwrap_or(0.0) as usize;
            let mut hits = gr::realise_filled(&g, bars, seed, density, fill);
            if let Some(f) = a.get("feel") {
                hits = gr::apply_feel(&hits, get(f)?);
            }
            for h in hits {
                println!("{:8.4} {:6} {:3}", h.beat, h.part, h.vel);
            }
        }
        _ => {
            let list: Vec<&gr::Groove> = match a.get("tag") {
                Some(t) => gr::by_tag(t),
                None => gr::all().collect(),
            };
            if a.get("json").is_some() {
                println!("{}", serde_json::to_string_pretty(&list)?);
                return Ok(());
            }
            for g in list {
                println!(
                    "{:22} {:5} {:2}x{:<2} {:5.2} {:6} {:28} [{}]",
                    g.id,
                    g.meter,
                    g.steps,
                    g.bars,
                    g.swing,
                    g.tags.energy,
                    g.name,
                    g.tags.genre.join(", ")
                );
            }
        }
    }
    Ok(())
}

fn progressions_cmd(a: &Args) -> Result<()> {
    use soundtrack::progressions as pr;
    if a.pos.first().map(String::as_str) == Some("sample") {
        let role = a.get("role").unwrap_or("verse");
        let mode = a.get("mode").unwrap_or("major");
        let bars = a.num("bars")?.unwrap_or(4.0).clamp(1.0, 64.0) as usize;
        let seed = a.num("seed")?.unwrap_or(1.0) as u64;
        let model = pr::model(a.get("model").unwrap_or("billboard"))
            .ok_or_else(|| anyhow!("--model: one of {}", pr::MODELS.join(", ")))?;
        let seq = model.sample_with(role, mode, bars, seed, a.get("cadence").is_some());
        println!("{}", seq.join(" "));
        if let Some(k) = a.get("key") {
            let key = soundtrack::theory::Key::new(k, mode);
            let names: Result<Vec<String>> = seq
                .iter()
                .map(|c| {
                    soundtrack::theory::parse_roman(c)
                        .map(|r| r.name(&key))
                        .map_err(|e| anyhow!(e))
                })
                .collect();
            println!("{}", names?.join(" "));
        }
        return Ok(());
    }
    let mut list: Vec<&pr::Progression> = match (a.get("mood"), a.get("role")) {
        (Some(m), Some(r)) => {
            let by_role = pr::by_role(r);
            pr::by_mood(m)
                .into_iter()
                .filter(|p| by_role.contains(p))
                .collect()
        }
        (Some(m), None) => pr::by_mood(m),
        (None, Some(r)) => pr::by_role(r),
        (None, None) => pr::library().iter().collect(),
    };
    if let Some(mode) = a.get("mode") {
        list.retain(|p| p.fits_mode(mode));
    }
    if a.get("json").is_some() {
        println!("{}", serde_json::to_string_pretty(&list)?);
        return Ok(());
    }
    for p in list {
        println!(
            "{:20} {:5} {:28} {}  [{}]",
            p.id,
            p.mode,
            p.numerals.join(" "),
            p.name,
            p.moods.join(", ")
        );
    }
    Ok(())
}

fn run(argv: &[String]) -> Result<()> {
    let Some(cmd) = argv.first() else {
        println!("{HELP}");
        return Ok(());
    };
    let a = parse(&argv[1..]);
    match cmd.as_str() {
        "help" | "--help" | "-h" => println!("{HELP}"),
        "styles" => {
            for (id, _) in style::STOCK {
                let st = style::load(id)?;
                println!("{id:14} {}  [{}]", st.description, st.tags.join(", "));
            }
        }
        "templates" => {
            for (id, _) in soundtrack::arc::STOCK {
                let arc = Arc::load(id)?;
                println!("{id:16} {:?} s  {}", arc.length_targets, arc.summary);
            }
            for id in soundtrack::library::references("templates") {
                match Arc::load(&id) {
                    Ok(arc) => println!("{id}  {:?} s  {}", arc.length_targets, arc.summary),
                    Err(e) => eprintln!("{id}: {e}"),
                }
            }
        }
        "themes" => {
            for id in soundtrack::library::references("themes") {
                match load_theme(&id, None) {
                    Ok((theme, style)) => println!(
                        "{id}  {}  {}  {}",
                        theme.name,
                        theme.bpm.map(|v| format!("{v} bpm")).unwrap_or_default(),
                        style.unwrap_or_default()
                    ),
                    Err(e) => eprintln!("{id}: {e}"),
                }
            }
        }
        "arc" => {
            let arc = match a.get("from-script") {
                Some(p) => Arc::from_script(Path::new(p), a.num("bpm")?.unwrap_or(120.0))?,
                None => Arc::load(a.need(0, "a template id or --from-script")?)?,
            };
            print_or_write(&a, &arc)?;
        }
        "realise" | "realize" => {
            let arc = Arc::load(a.need(0, "a template")?)?;
            let (theme, tst) = load_theme(
                a.get("theme").ok_or_else(|| anyhow!("--theme needed"))?,
                a.get("theme-name"),
            )?;
            let st = style::load(a.get("style").or(tst.as_deref()).unwrap_or("pop"))?;
            let arr = realise_arc(&arc, a.num("length")?, &theme, &st, seeds(&a)?)?;
            write_all(&out_dir(&a), &arr, a.num("shots")?.map(|x| x as u32))?;
        }
        "sketch" => {
            let (theme, tst) = load_theme(a.need(0, "a theme")?, None)?;
            let bpm = a.num("bpm")?.or(theme.bpm).unwrap_or(120.0);
            let spec = match (a.get("form"), a.num("length")?) {
                (Some(f), _) => form::parse_sketch_spec(f)?,
                (None, Some(l)) => form::spec_for_length(l, bpm, None)?,
                (None, None) => form::parse_spec(form::DEFAULT_FORM)?,
            };
            let arc = Arc::from_spec(&spec, bpm);
            let st = style::load(a.get("style").or(tst.as_deref()).unwrap_or("pop"))?;
            let arr = generate::build(&arc, &theme, &st, bpm, seeds(&a)?);
            write_all(&out_dir(&a), &arr, a.num("shots")?.map(|x| x as u32))?;
        }
        "plan" => {
            let shots = a.num("shots")?.map(|x| x as u32);
            let g: Grid = match (a.get("grid"), a.pos.first()) {
                (Some(g), _) => doc::read(Path::new(g))?,
                (None, Some(t))
                    if t.ends_with(".json")
                        && Path::new(t).exists()
                        && is_kind(t, "arrangement") =>
                {
                    // straight from the music, so the plan never reads a stale grid
                    Grid::from_arrangement(&doc::read::<Arrangement>(Path::new(t))?)
                }
                (None, Some(t)) => {
                    let arr = realise_arc(
                        &Arc::load(t)?,
                        a.num("length")?,
                        &Theme::default(),
                        &style::load("pop")?,
                        Seeds::default(),
                    )?;
                    Grid::from_arrangement(&arr)
                }
                (None, None) => bail!("plan needs --grid grid.json or a template\n\n{HELP}"),
            };
            let mut p = Plan::from_grid(&g, shots);
            if let Some(old) = a.get("old") {
                let old: Plan = doc::read(Path::new(old))?;
                let (np, r) = plan::rederive(&old, p);
                p = np;
                for (id, t0, t1) in &r.moved {
                    eprintln!("moved  {id}: {t0:.3} s → {t1:.3} s");
                }
                for id in &r.added {
                    eprintln!("added  {id}");
                }
                for id in &r.removed {
                    eprintln!("gone   {id}");
                }
                eprintln!("kept   {} slots in place", r.kept.len());
            }
            if let Some(o) = a.get("otio") {
                doc::write(
                    Path::new(o),
                    &otio::plan_to_otio(&p, a.num("fps")?.unwrap_or(24.0)),
                )?;
            }
            print_or_write(&a, &p)?;
        }
        "fit-music" => {
            let f = load_form(a.get("form").ok_or_else(|| anyhow!("--form needed"))?)?;
            let (theme, tst) = load_theme(
                a.get("theme").ok_or_else(|| anyhow!("--theme needed"))?,
                a.get("theme-name"),
            )?;
            let base = a.num("bpm")?.or(theme.bpm).unwrap_or(120.0);
            let st = style::load(a.get("style").or(tst.as_deref()).unwrap_or("pop"))?;
            let (arr, report) = fit::fit_music(&f, &theme, &st, base, seeds(&a)?)?;
            let dir = out_dir(&a);
            write_all(&dir, &arr, None)?;
            doc::write(&dir.join("fit.json"), &report)?;
            println!("{}", report.summary);
            for c in &report.cuts {
                println!(
                    "cut {:8.3} s → downbeat of bar {:3} at {:8.3} s ({:+.3} s, {:+.2} beats)",
                    c.t,
                    c.bar + 1,
                    c.downbeat,
                    c.distance_s,
                    c.distance_beats
                );
            }
        }
        "fit-cuts" => {
            let g: Grid = doc::read(Path::new(
                a.get("grid").ok_or_else(|| anyhow!("--grid needed"))?,
            ))?;
            let cv: Value = serde_json::from_str(&std::fs::read_to_string(
                a.get("cuts").ok_or_else(|| anyhow!("--cuts needed"))?,
            )?)?;
            let cuts: Vec<f64> = serde_json::from_value(cv.get("cuts").cloned().unwrap_or(cv))?;
            let tol = a
                .get("tolerance")
                .map(|t| t.trim_end_matches('s').parse::<f64>())
                .transpose()?
                .unwrap_or(0.25);
            let r = fit::fit_cuts(&g, &cuts, tol);
            for m in r.cuts.iter().chain(&r.added) {
                eprintln!("{:8.3} → {:8.3}  {}", m.t, m.to, m.reason);
            }
            print_or_write(&a, &r)?;
        }
        "regen" => {
            let f = a.need(0, "an arrangement")?;
            let layer = a
                .get("layer")
                .ok_or_else(|| anyhow!("--layer needed"))?
                .to_string();
            let said = commands::run_on_file(
                Path::new(f),
                Command::RegenLayer {
                    layer,
                    seed: a.num("seed")?.map(|x| x as u64),
                },
            )?;
            said.iter().for_each(|s| println!("{s}"));
        }
        "cmd" => {
            let f = a.need(0, "an arrangement")?;
            let c: Command = serde_json::from_str(a.need(1, "a command")?)?;
            let said = commands::run_on_file(Path::new(f), c)?;
            said.iter().for_each(|s| println!("{s}"));
        }
        "undo" => {
            let c = commands::undo_file(Path::new(a.need(0, "an arrangement")?))?;
            println!("undid {}", serde_json::to_string(&c)?);
        }
        "progressions" => progressions_cmd(&a)?,
        "grooves" => grooves_cmd(&a)?,
        "vocab" => println!(
            "{}",
            serde_json::to_string_pretty(&soundtrack::vocab::to_json())?
        ),
        "restyle" => {
            let old: Arrangement = doc::read(Path::new(a.need(0, "an arrangement")?))?;
            let st = style::load(a.need(1, "a style")?)?;
            let id = old
                .arc
                .clone()
                .ok_or_else(|| anyhow!("the arrangement names no arc to restyle"))?;
            let mut arc = Arc::load(&id)?;
            // the old section lengths, whatever the template's own are
            for (s, o) in arc.sections.iter_mut().zip(&old.sections) {
                s.bars = o.bars;
            }
            let arr = generate::restyle(&old, &arc, &st);
            write_all(&out_dir(&a), &arr, a.num("shots")?.map(|x| x as u32))?;
        }
        "render" => {
            let arr: Arrangement = doc::read(Path::new(a.need(0, "an arrangement")?))?;
            let st = style::load(a.get("style").unwrap_or(if arr.style.is_empty() {
                "pop"
            } else {
                &arr.style
            }))?;
            let out = PathBuf::from(a.get("out").unwrap_or("render"));
            let r = soundtrack::render::render(&arr, &st, &out, &soundtrack::render::chain_bin())?;
            println!(
                "wrote {} ({} tracks, {} LUFS)",
                r.wav.display(),
                r.tracks.len(),
                r.lufs.map(|l| format!("{l:.1}")).unwrap_or("?".into())
            );
            println!("re-mix: sdsp-chain {}", r.toml.display());
        }
        "midi" => {
            let arr: Arrangement = doc::read(Path::new(a.need(0, "an arrangement")?))?;
            let out = a.get("out").unwrap_or("score.mid");
            std::fs::write(
                out,
                smf::arrangement_midi(&arr, &fit::duck_speech(&arr, arr.realise())),
            )?;
            println!("wrote {out}");
        }
        "midi-import" => {
            let data = std::fs::read(a.need(0, "a MIDI file")?)?;
            let key = soundtrack::theory::Key::new(
                a.get("key").unwrap_or("C"),
                a.get("mode").unwrap_or("major"),
            );
            let arr = smf::import(&data, &key, a.get("title").unwrap_or("imported"))?;
            print_or_write(&a, &arr)?;
        }
        "rpp" => {
            let sub = a.need(0, "export|import|diff")?;
            let f = a.need(1, "a file")?;
            match sub {
                "export" => {
                    let mut arr: Arrangement = doc::read(Path::new(f))?;
                    let text = rpp::export(&mut arr);
                    let out = a
                        .get("out")
                        .map(String::from)
                        .unwrap_or_else(|| f.trim_end_matches(".json").to_string() + ".rpp");
                    std::fs::write(&out, text)?;
                    doc::write(Path::new(f), &arr)?;
                    println!("wrote {out} (REAPER ids stored back into {f})");
                }
                "import" | "diff" => {
                    let im = rpp::import(&std::fs::read_to_string(f)?)?;
                    for n in &im.notes {
                        eprintln!("{n}");
                    }
                    let said = rpp::describe(&im.commands, &im.arrangement);
                    if said.is_empty() {
                        println!("no changes since the export");
                    }
                    for d in said {
                        println!("{d}");
                    }
                    if sub == "import" {
                        let out = a
                            .get("out")
                            .map(String::from)
                            .unwrap_or_else(|| f.trim_end_matches(".rpp").to_string() + ".json");
                        doc::write(Path::new(&out), &im.arrangement)?;
                        println!("wrote {out}");
                    }
                }
                other => bail!("rpp {other}: export | import | diff"),
            }
        }
        "arrange" => {
            let tv: Value = serde_json::from_str(&std::fs::read_to_string(a.need(0, "a theme")?)?)?;
            let theme = legacy::theme::Theme::from_value(&tv).map_err(|e| anyhow!(e))?;
            let theme2 = a
                .get("theme2")
                .map(|p| -> Result<_> {
                    legacy::theme::Theme::from_value(&serde_json::from_str(
                        &std::fs::read_to_string(p)?,
                    )?)
                    .map_err(|e| anyhow!(e))
                })
                .transpose()?;
            let factors = tv
                .get("style")
                .and_then(|s| s.get("form_tempo"))
                .and_then(Value::as_object);
            let f = match (a.get("form-file"), a.get("form"), a.num("length")?) {
                (Some(p), _, _) => Form::load(Path::new(p))?,
                (None, Some(s), _) => form::song_form(&form::parse_spec(s)?, theme.bpm, factors)?,
                (None, None, Some(l)) => form::song_form(
                    &form::spec_for_length(l, theme.bpm, factors)?,
                    theme.bpm,
                    factors,
                )?,
                (None, None, None) => {
                    form::song_form(&form::parse_spec(form::DEFAULT_FORM)?, theme.bpm, factors)?
                }
            };
            let score = legacy::arrange::build_score(
                &f,
                &theme,
                theme2.as_ref(),
                a.num("seed")?.map(|x| x as u64),
            )
            .map_err(|e| anyhow!(e))?;
            let (hits, subs) = legacy::drums::drum_score(&score, None, &f.holes);
            let dir = out_dir(&a);
            std::fs::create_dir_all(&dir)?;
            let (mid, names) = legacy::midi::write(&score, &hits, &subs);
            std::fs::write(dir.join("score.mid"), mid)?;
            doc::write(&dir.join("form.json"), &f)?;
            let notes: BTreeMap<&str, Vec<[f64; 4]>> = score
                .notes
                .iter()
                .map(|(t, ns)| {
                    (
                        t.as_str(),
                        ns.iter()
                            .map(|n| [n.at, n.dur, n.pitch as f64, n.vel as f64])
                            .collect(),
                    )
                })
                .collect();
            doc::write(
                &dir.join("notes.json"),
                &serde_json::json!({"notes": notes, "hits": hits.iter().map(|h| (h.t, &h.part, h.vel)).collect::<Vec<_>>(), "subs": subs}),
            )?;
            let key = soundtrack::theory::Key::new(
                legacy::theme::NAMES[theme.key as usize],
                if theme.minor { "minor" } else { "major" },
            );
            doc::write(&dir.join("grid.json"), &Grid::from_legacy(&score, key))?;
            println!(
                "{} parts: {}; wrote {}/score.mid, notes.json, grid.json, form.json",
                names.len(),
                names.join(", "),
                dir.display()
            );
        }
        "style-from-snapshot" => snapshot::run(
            a.need(0, "a snapshot.json")?,
            a.get("map")
                .ok_or_else(|| anyhow!("style-from-snapshot needs --map map.toml"))?,
            a.get("chain").unwrap_or("sdsp-chain"),
            a.get("out"),
            a.get("theme-out"),
        )?,
        "validate" => {
            let p = a.need(0, "a file")?;
            let v: Value = serde_json::from_str(&std::fs::read_to_string(p)?)?;
            let ver = v
                .get("opensoundtrack")
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("{p}: no \"opensoundtrack\" field"))?;
            if let Some(w) = doc::check_version(ver).map_err(|e| anyhow!(e))? {
                eprintln!("warning: {w}");
            }
            match v
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or(if v.get("identity").is_some() {
                    "brand"
                } else {
                    ""
                }) {
                "brand" => serde_json::from_value::<OpenSoundtrack>(v)?
                    .validate()
                    .map_err(|e| anyhow!(e))?,
                "template" | "arc" => {
                    serde_json::from_value::<Arc>(v)?;
                }
                "arrangement" => {
                    for n in serde_json::from_value::<Arrangement>(v)?
                        .validate()
                        .map_err(|e| anyhow!(e))?
                    {
                        eprintln!("note: {n}");
                    }
                }
                "grid" => {
                    serde_json::from_value::<Grid>(v)?;
                }
                "plan" => {
                    serde_json::from_value::<Plan>(v)?;
                }
                other => bail!("{p}: unknown kind «{other}»"),
            }
            println!("{p}: ok");
        }
        other => bail!("unknown command «{other}»\n\n{HELP}"),
    }
    Ok(())
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&argv) {
        eprintln!("soundtrack: {e:#}");
        std::process::exit(2);
    }
}
