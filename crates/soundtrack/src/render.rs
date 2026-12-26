//! `soundtrack render`: an arrangement played on SuperDuper DSP through
//! `sdsp-chain`. No second renderer: this writes the chain's TOML (one
//! instrument track per layer and energy level, the style's voice and effects),
//! then runs it.
//!
//! What the style adds around the parts:
//! - `pump`: the layer is keyed by the kick stem (a compressor with the kick
//!   as sidechain), rendered first in its own pass;
//! - `ride`: a low-pass that follows the arc, gliding open over the bars
//!   before a louder section;
//! - `riser` into the peak section and an `impact` on its first beat;
//! - the master chain, then the loudness: a second pass moves the limiter's
//!   input by the measured miss.
//!
//! Outputs in `out/`: `song.toml` (edit it and run `sdsp-chain song.toml` to
//! re-mix without regenerating notes), `kick.wav`, `song.wav`, `render.json`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::model::Arrangement;
use crate::style::{level, Stage, Style, Voice};

pub struct Rendered {
    pub wav: PathBuf,
    pub toml: PathBuf,
    pub lufs: Option<f64>,
    pub tracks: Vec<String>,
}

/// Explicit override, shared release build, then PATH.
pub fn chain_bin() -> PathBuf {
    if let Ok(p) = std::env::var("SDSP_CHAIN") {
        return PathBuf::from(p);
    }
    let built = superduper_dsp_sdk::home_dir().join(".cargo-target/release")
        .join(format!("sdsp-chain{}", std::env::consts::EXE_SUFFIX));
    if built.exists() {
        return built;
    }
    PathBuf::from("sdsp-chain")
}

/// A path as the inside of a TOML basic string. Windows paths carry backslashes
/// (and `\\?\` verbatim prefixes), which TOML reads as escapes unless doubled.
pub fn toml_str(p: &Path) -> String {
    p.display()
        .to_string()
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
}

fn fmt_params(p: &BTreeMap<String, f64>) -> String {
    let inner: Vec<String> = p.iter().map(|(k, v)| format!("\"{k}\" = {v}")).collect();
    format!("{{ {} }}", inner.join(", "))
}

fn stage_toml(s: &Stage, sidechain: Option<&Path>) -> String {
    let mut t = format!("  [[track.stage]]\n  plugin = \"{}\"\n", s.plugin);
    if let Some(sc) = sidechain {
        let _ = writeln!(t, "  sidechain = \"{}\"", toml_str(sc));
    } else if matches!(
        s.plugin.as_str(),
        "compressor" | "reverb" | "supermass" | "delay" | "formant"
    ) {
        t.push_str("  sidechain = \"\"\n");
    }
    if !s.params.is_empty() {
        let _ = writeln!(t, "  params = {}", fmt_params(&s.params));
    }
    if !s.automate.is_empty() {
        let a: Vec<String> = s
            .automate
            .iter()
            .map(|(k, pts)| {
                let p: Vec<String> = pts
                    .iter()
                    .map(|[t, v]| format!("[{t:.4}, {v:.3}]"))
                    .collect();
                format!("\"{k}\" = [{}]", p.join(", "))
            })
            .collect();
        let _ = writeln!(t, "  automate = {{ {} }}", a.join(", "));
    }
    t
}

struct Track<'a> {
    name: String,
    voice: &'a Voice,
    notes: Vec<[f64; 4]>,
    gain_automate: Vec<[f64; 2]>,
    extra_stages: Vec<Stage>,
}

fn track_toml(
    t: &Track,
    pump: Option<(&Path, &BTreeMap<String, f64>)>,
    arc: &[(f64, f64, String)],
    glide: f64,
) -> String {
    let v = t.voice;
    let mut s = format!(
        "[[track]]\nname = \"{}\"\ninstrument = \"{}\"\n",
        t.name, v.instrument
    );
    if let Some(p) = v.preset {
        let _ = writeln!(s, "preset = {p}");
    }
    let mut params: Vec<String> = v
        .params
        .iter()
        .map(|(k, x)| format!("\"{k}\" = {x}"))
        .collect();
    if let Some(kit) = &v.kit {
        params.push(format!("\"Kit Pack\" = \"{kit}\""));
    }
    if !params.is_empty() {
        let _ = writeln!(s, "params = {{ {} }}", params.join(", "));
    }
    let _ = writeln!(s, "gain_db = {:.2}", v.gain_db);
    if !t.gain_automate.is_empty() {
        let p: Vec<String> = t
            .gain_automate
            .iter()
            .map(|[a, b]| format!("[{a:.4}, {b:.2}]"))
            .collect();
        let _ = writeln!(s, "gain_automate = [{}]", p.join(", "));
    }
    let n: Vec<String> = t
        .notes
        .iter()
        .map(|[a, d, k, vel]| format!("[{a:.4}, {d:.4}, {}, {}]", *k as i32, *vel as i32))
        .collect();
    let _ = writeln!(s, "notes = [{}]", n.join(", "));
    for st in t.extra_stages.iter().chain(&v.fx) {
        s.push_str(&stage_toml(&with_follow(st, arc, glide), None));
    }
    if let (true, Some((kick, comp))) = (v.pump, pump) {
        s.push_str(&stage_toml(
            &Stage {
                plugin: "compressor".into(),
                params: comp.clone(),
                ..Default::default()
            },
            Some(kick),
        ));
    }
    s.push('\n');
    s
}

/// Seconds of each section's start, and its energy.
fn sections(arr: &Arrangement) -> Vec<(f64, f64, String)> {
    let starts = arr.section_bars();
    arr.sections
        .iter()
        .enumerate()
        .map(|(i, s)| {
            (
                arr.tempo.beats_to_secs(arr.tempo.bar_to_beats(starts[i])),
                s.energy,
                s.role.clone(),
            )
        })
        .collect()
}

/// The low-pass that follows the arc: each section's cutoff from its energy,
/// gliding over `glide` seconds into a section that opens up.
fn ride(secs: &[(f64, f64, String)], [lo, hi]: [f64; 2], glide: f64) -> Stage {
    let at = |e: f64| lo + (hi - lo) * e.clamp(0.0, 1.0);
    let mut pts: Vec<[f64; 2]> = vec![];
    for (i, (t, e, _)) in secs.iter().enumerate() {
        let v = at(*e);
        if i == 0 {
            pts.push([0.0, v]);
            continue;
        }
        let prev = at(secs[i - 1].1);
        if v > prev {
            pts.push([(t - glide).max(secs[i - 1].0), prev]);
        } else {
            pts.push([(t - 0.01).max(0.0), prev]);
        }
        pts.push([*t, v]);
    }
    let mut params = BTreeMap::new();
    params.insert("Reso".into(), 0.45);
    let mut automate = BTreeMap::new();
    automate.insert("Cutoff".into(), pts);
    Stage {
        plugin: "filter".into(),
        params,
        automate,
        ..Default::default()
    }
}

/// A stage whose `follow` parameters ride the arc gets their automation here.
fn with_follow(st: &Stage, secs: &[(f64, f64, String)], glide: f64) -> Stage {
    let mut s = st.clone();
    for (param, range) in &st.follow {
        if let Some(pts) = ride(secs, *range, glide).automate.remove("Cutoff") {
            s.automate.insert(param.clone(), pts);
        }
    }
    s
}

pub fn run_chain(bin: &Path, toml: &Path) -> anyhow::Result<String> {
    let o = Command::new(bin)
        .arg(toml)
        .output()
        .map_err(|e| anyhow::anyhow!("{}: {e}", bin.display()))?;
    let text = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    if !o.status.success() {
        anyhow::bail!(
            "sdsp-chain {} failed:\n{}",
            toml.display(),
            text.lines().rev().take(8).collect::<Vec<_>>().join("\n")
        );
    }
    Ok(text)
}

/// The integrated loudness of the last master stage sdsp-chain printed.
pub fn master_lufs(printout: &str) -> Option<f64> {
    let master = printout.split("── master").nth(1)?;
    master
        .lines()
        .filter_map(|l| {
            l.split("LUFS-I")
                .nth(1)?
                .split_whitespace()
                .next()?
                .parse::<f64>()
                .ok()
        })
        .last()
}

/// Play `arr` in `st` into `out/`.
pub fn render(arr: &Arrangement, st: &Style, out: &Path, bin: &Path) -> anyhow::Result<Rendered> {
    let error = match render_once(arr, st, out, bin) {
        Ok(rendered) => return Ok(rendered),
        Err(error) => error,
    };

    // Kit Pack (Drum parameter 41) names a local sample library. Only retry
    // that specific lookup failure. Rebuild both passes so the sidechain
    // and the mix use the same factory drum sound, including on re-mix.
    let message = error.to_string();
    let mut fallback = st.clone();
    let mut retry = false;
    for voice in fallback.palette.values_mut().flat_map(|v| v.values_mut()) {
        if let ("drum", Some(kit)) = (voice.instrument.as_str(), &voice.kit) {
            if message.contains(&format!(
                "co.superduperai.drum: param 41 does not understand \"{kit}\""
            )) {
                eprintln!("Drum pack {kit} unavailable, using the built-in drum preset");
                voice.kit = None;
                retry = true;
            }
        }
    }
    if !retry {
        return Err(error);
    }
    render_once(arr, &fallback, out, bin)
}

fn render_once(arr: &Arrangement, st: &Style, out: &Path, bin: &Path) -> anyhow::Result<Rendered> {
    std::fs::create_dir_all(out)?;
    let out = out.canonicalize()?;
    let secs = sections(arr);
    let energy_of: BTreeMap<String, f64> = arr
        .sections
        .iter()
        .map(|s| (s.id.clone(), s.energy))
        .collect();
    let bar_secs = arr.tempo.beats_to_secs(arr.tempo.bar_to_beats(1));
    let tonic = arr.key.pc();

    // notes per (layer, level), in seconds
    let mut groups: BTreeMap<(String, &'static str), Vec<[f64; 4]>> = BTreeMap::new();
    for n in arr.realise() {
        let e = energy_of.get(&n.section).copied().unwrap_or(0.5);
        let t0 = arr.tempo.beats_to_secs(n.beat);
        let t1 = arr.tempo.beats_to_secs(n.beat + n.dur);
        groups
            .entry((n.layer.clone(), level(e)))
            .or_default()
            .push([t0, (t1 - t0).max(0.03), n.pitch as f64, n.vel as f64]);
    }

    let peak = secs
        .iter()
        .enumerate()
        .skip(1)
        .max_by(|a, b| a.1 .1.total_cmp(&b.1 .1))
        .map(|(i, s)| (i, s.0));

    let mut tracks: Vec<Track> = vec![];
    for ((layer, lvl), mut notes) in groups {
        let e = match lvl {
            "low" => 0.3,
            "mid" => 0.6,
            _ => 0.95,
        };
        if let Some(h) = &st.humanize {
            crate::humanize::apply(h, &layer, &mut notes, arr.seeds.melody, bar_secs);
        }
        let Some(voice) = st.voice(&layer, e) else {
            continue;
        };
        for n in notes.iter_mut() {
            if layer != "drums" {
                n[2] += voice.shift as f64;
            }
        }
        if layer == "drums" {
            if let Some((_, tp)) = peak {
                notes.push([tp, 1.5, 49.0, 120.0]); // a crash on the drop
            }
        }
        let glide = st.mix.riser_bars as f64 * bar_secs;
        // the voice and every voice stacked on it play the same notes
        for (k, v) in std::iter::once(voice).chain(voice.also.iter()).enumerate() {
            let mut notes = notes.clone();
            if k > 0 && layer != "drums" {
                for n in notes.iter_mut() {
                    n[2] += (v.shift - voice.shift) as f64;
                }
            }
            tracks.push(Track {
                name: if k == 0 {
                    format!("{layer}-{lvl}")
                } else {
                    format!("{layer}-{lvl}-{k}")
                },
                voice: v,
                notes,
                gain_automate: vec![],
                extra_stages: v
                    .ride
                    .map(|r| vec![ride(&secs, r, glide)])
                    .unwrap_or_default(),
            });
        }
    }

    anyhow::ensure!(
        !tracks.is_empty(),
        "style «{}» has no palette voices for the notes in this arrangement",
        st.name
    );

    // the riser into the peak section and the impact on it
    let (riser, impact);
    if let Some((_, tp)) = peak {
        if let Some(v) = &st.mix.riser {
            let len = st.mix.riser_bars as f64 * bar_secs;
            let t0 = (tp - len).max(0.0);
            riser = Some(Track {
                name: "riser".into(),
                voice: v,
                notes: vec![[t0, tp - t0, (60 + tonic) as f64, 100.0]],
                gain_automate: vec![[0.0, -60.0], [t0, -40.0], [tp - 0.02, 0.0], [tp, -80.0]],
                extra_stages: v
                    .ride
                    .map(|[a, b]| {
                        let mut automate = BTreeMap::new();
                        automate.insert("Cutoff".into(), vec![[0.0, a], [t0, a], [tp, b]]);
                        vec![Stage {
                            plugin: "filter".into(),
                            params: BTreeMap::new(),
                            automate,
                            ..Default::default()
                        }]
                    })
                    .unwrap_or_default(),
            });
        } else {
            riser = None;
        }
        impact = st.mix.impact.as_ref().map(|v| Track {
            name: "impact".into(),
            voice: v,
            notes: vec![[tp, 2.5, (24 + tonic) as f64, 127.0]],
            gain_automate: vec![],
            extra_stages: vec![],
        });
    } else {
        riser = None;
        impact = None;
    }
    tracks.extend(riser);
    tracks.extend(impact);

    // pass 1: the kick alone, the key for every pumped layer
    let kick = out.join("kick.wav");
    let pumped = tracks.iter().any(|t| t.voice.pump);
    let kick_notes: Vec<[f64; 4]> = tracks
        .iter()
        .filter(|t| t.name.starts_with("drums-"))
        .flat_map(|t| t.notes.iter().filter(|n| n[2] as i32 == 36).copied())
        .collect();
    let pump = if pumped && !kick_notes.is_empty() {
        let drum = tracks
            .iter()
            .find(|t| t.name.starts_with("drums-"))
            .map(|t| t.voice)
            .unwrap();
        let k = Track {
            name: "kick".into(),
            voice: drum,
            notes: kick_notes,
            gain_automate: vec![],
            extra_stages: vec![],
        };
        let toml = format!(
            "sample_rate = 48000\ntail_s = 0.5\nout = \"{}\"\n\n{}",
            toml_str(&kick),
            track_toml(&k, None, &secs, 0.0)
        );
        let p = out.join("kick.toml");
        std::fs::write(&p, toml)?;
        run_chain(bin, &p)?;
        Some((kick.as_path(), &st.mix.pump))
    } else {
        None
    };

    // pass 2 (and 3): the song, then the loudness
    let wav = out.join("song.wav");
    let toml_path = out.join("song.toml");
    // loudness is set at a limiter: the style's last one, else one added at the end
    let glide = st.mix.riser_bars as f64 * bar_secs;
    let mut master = st.mix.master.clone();
    if !master.iter().any(|m| m.plugin == "limiter") {
        let mut p = BTreeMap::new();
        p.insert("Ceiling".to_string(), -1.0);
        master.push(Stage {
            plugin: "limiter".into(),
            params: p,
            ..Default::default()
        });
    }
    let lim = master
        .iter()
        .rposition(|m| m.plugin == "limiter")
        .unwrap_or(0);
    let base_input = master[lim].params.get("Input").copied().unwrap_or(0.0);
    let mut input_db = 0.0f64;
    let mut lufs = None;
    for _ in 0..3 {
        let mut s = format!(
            "# {}\n# soundtrack render, style {} — edit and run `sdsp-chain song.toml` to re-mix\nsample_rate = 48000\ntail_s = 3.0\nout = \"{}\"\n\n",
            arr.title,
            st.name,
            toml_str(&wav)
        );
        for t in &tracks {
            s += &track_toml(t, pump, &secs, glide);
        }
        for (i, m) in master.iter().enumerate() {
            let mut m = with_follow(m, &secs, glide);
            if i == lim {
                m.params
                    .insert("Input".into(), (base_input + input_db).clamp(-12.0, 24.0));
            }
            s += &stage_toml(&m, None)
                .replace("[[track.stage]]", "[[master]]")
                .replace("\n  ", "\n")
                .trim_start()
                .to_string();
            s.push('\n');
        }
        std::fs::write(&toml_path, &s)?;
        let printed = run_chain(bin, &toml_path)?;
        lufs = master_lufs(&printed);
        match lufs {
            Some(l) if (l - st.mix.lufs).abs() > 0.4 => input_db += st.mix.lufs - l,
            _ => break,
        }
    }
    let names: Vec<String> = tracks
        .iter()
        .map(|t| format!("{} ({})", t.name, t.voice.instrument))
        .collect();
    std::fs::write(
        out.join("render.json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "style": st.name, "lufs": lufs, "target_lufs": st.mix.lufs, "tracks": names,
            "song": wav, "toml": toml_path, "kick": pump.map(|_| kick.clone()),
        }))?,
    )?;
    Ok(Rendered {
        wav,
        toml: toml_path,
        lufs,
        tracks: names,
    })
}

#[cfg(test)]
mod toml_str_tests {
    use super::*;

    #[test]
    fn windows_path_survives_toml() {
        let p = Path::new(r"\\?\C:\Users\kid\Temp\lv\kick.wav");
        let doc = format!("out = \"{}\"\n", toml_str(p));
        let v: toml::Value = toml::from_str(&doc).expect("valid TOML");
        assert_eq!(
            v["out"].as_str(),
            Some(r"\\?\C:\Users\kid\Temp\lv\kick.wav")
        );
    }
}

#[test]
fn chain_under_userprofile_without_home() {
    if std::env::var_os("SDSP_CHAIN_HOME_CHILD").is_some() {
        let profile = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
        assert_eq!(chain_bin(), profile.join(".cargo-target/release")
            .join(format!("sdsp-chain{}", std::env::consts::EXE_SUFFIX)));
        return;
    }
    let dir = std::env::temp_dir().join(format!("soundtrack-profile-{}", std::process::id()));
    let release = dir.join(".cargo-target/release");
    std::fs::create_dir_all(&release).unwrap();
    std::fs::write(release.join(format!("sdsp-chain{}", std::env::consts::EXE_SUFFIX)), []).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("chain_under_userprofile_without_home")
        .env("SDSP_CHAIN_HOME_CHILD", "1").env_remove("HOME").env_remove("SDSP_CHAIN")
        .env("USERPROFILE", &dir).status().unwrap();
    let _ = std::fs::remove_dir_all(dir);
    assert!(status.success());
}
