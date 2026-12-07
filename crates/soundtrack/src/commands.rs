//! Every edit is a typed command; the arrangement JSON is the state and the
//! history is `<file>.history.jsonl` (one line per command with the state
//! before it, so undo restores the file byte for byte).

use serde::{Deserialize, Serialize};

use crate::generate::{self, Theme};
use crate::model::*;
use crate::style::Style;
use crate::tempo::{fit_to_hits, HitTarget};
use crate::theory::Key;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Command {
    AddPattern {
        pattern: Pattern,
    },
    DuplicatePattern {
        id: String,
        new_id: String,
    },
    SplitPattern {
        id: String,
        at_bar: u32,
        new_id: String,
    },
    DerivePattern {
        source: String,
        transform: String,
        new_id: String,
    },
    SetPatternNotes {
        id: String,
        notes: Vec<PNote>,
    },
    PlaceClip {
        section: String,
        layer: String,
        clip: Clip,
    },
    RemoveClip {
        section: String,
        layer: String,
        index: usize,
    },
    MoveClip {
        section: String,
        layer: String,
        index: usize,
        at: f64,
    },
    SetRepeats {
        section: String,
        layer: String,
        index: usize,
        repeats: u32,
    },
    AddSection {
        section: Section,
        index: Option<usize>,
    },
    DuplicateSection {
        id: String,
        new_id: String,
    },
    MoveSection {
        id: String,
        to: usize,
    },
    ResizeSection {
        id: String,
        bars: u32,
    },
    SetChords {
        pattern: String,
        chords: Vec<String>,
    },
    RegenLayer {
        layer: String,
        seed: Option<u64>,
    },
    Lock {
        pattern: String,
    },
    Unlock {
        pattern: String,
    },
    SetKey {
        tonic: String,
        mode: Option<String>,
    },
    SetBpm {
        bar: u32,
        bpm: f64,
    },
    RampTempo {
        from_bar: u32,
        to_bar: u32,
        bpm: f64,
    },
    SetSig {
        bar: u32,
        sig: String,
    },
    NudgeSectionTempo {
        section: String,
        factor: f64,
    },
    FitTempoToHits {
        hits: Vec<(String, f64)>,
        ramps: bool,
        min: Option<f64>,
        max: Option<f64>,
    },
    AddMarker {
        marker: Marker,
    },
}

fn lane<'a>(
    arr: &'a mut Arrangement,
    section: &str,
    layer: &str,
) -> Result<&'a mut Vec<Clip>, String> {
    let s = arr
        .section_mut(section)
        .ok_or_else(|| format!("no section «{section}»"))?;
    Ok(s.lanes.entry(layer.to_string()).or_default())
}

fn style_of(arr: &Arrangement) -> Result<Style, String> {
    crate::style::load(if arr.style.is_empty() {
        "pop"
    } else {
        &arr.style
    })
    .map_err(|e| e.to_string())
}

/// Apply one command. On error the arrangement is unchanged.
pub fn apply(arr: &mut Arrangement, cmd: &Command) -> Result<Vec<String>, String> {
    let before = arr.clone();
    let r = apply_inner(arr, cmd);
    match r {
        Ok(notes) => match arr.validate() {
            Ok(mut v) => {
                arr.refresh_labels();
                v.splice(0..0, notes);
                Ok(v)
            }
            Err(e) => {
                *arr = before;
                Err(e)
            }
        },
        Err(e) => {
            *arr = before;
            Err(e)
        }
    }
}

fn apply_inner(arr: &mut Arrangement, cmd: &Command) -> Result<Vec<String>, String> {
    let mut said = vec![];
    match cmd {
        Command::AddPattern { pattern } => {
            if arr.patterns.contains_key(&pattern.id) {
                return Err(format!("pattern «{}» exists", pattern.id));
            }
            arr.patterns.insert(pattern.id.clone(), pattern.clone());
        }
        Command::DuplicatePattern { id, new_id } => {
            let mut p = arr
                .patterns
                .get(id)
                .cloned()
                .ok_or_else(|| format!("no pattern «{id}»"))?;
            p.id = new_id.clone();
            p.origin = Origin::Derived {
                from: id.clone(),
                transform: "copy".into(),
            };
            p.reaper = None;
            arr.patterns.insert(new_id.clone(), p);
        }
        Command::SplitPattern { id, at_bar, new_id } => {
            let p = arr
                .patterns
                .get_mut(id)
                .ok_or_else(|| format!("no pattern «{id}»"))?;
            if *at_bar == 0 || *at_bar >= p.bars {
                return Err(format!("split at bar {at_bar} outside 1..{}", p.bars));
            }
            let cut = *at_bar as f64 * 4.0;
            let mut b = p.clone();
            b.id = new_id.clone();
            b.bars = p.bars - at_bar;
            b.notes = p
                .notes
                .iter()
                .filter(|n| n.beat >= cut)
                .map(|n| PNote {
                    beat: n.beat - cut,
                    ..n.clone()
                })
                .collect();
            b.chords = p
                .chords
                .iter()
                .filter(|c| c.beat >= cut)
                .map(|c| ChordEv {
                    beat: c.beat - cut,
                    ..c.clone()
                })
                .collect();
            b.origin = Origin::Derived {
                from: id.clone(),
                transform: format!("split@{at_bar}"),
            };
            b.reaper = None;
            p.bars = *at_bar;
            p.notes.retain(|n| n.beat < cut);
            p.chords.retain(|c| c.beat < cut);
            arr.patterns.insert(new_id.clone(), b);
        }
        Command::DerivePattern {
            source,
            transform,
            new_id,
        } => {
            let p = arr
                .patterns
                .get(source)
                .cloned()
                .ok_or_else(|| format!("no pattern «{source}»"))?;
            let key = arr.key.clone();
            let mut d = p.clone();
            d.id = new_id.clone();
            d.notes = transform_notes(&p, transform, &key, p.beats());
            d.origin = Origin::Derived {
                from: source.clone(),
                transform: transform.clone(),
            };
            d.lock = false;
            d.reaper = None;
            arr.patterns.insert(new_id.clone(), d);
        }
        Command::SetPatternNotes { id, notes } => {
            let p = arr
                .patterns
                .get_mut(id)
                .ok_or_else(|| format!("no pattern «{id}»"))?;
            p.notes = notes.clone();
        }
        Command::PlaceClip {
            section,
            layer,
            clip,
        } => {
            if !arr.patterns.contains_key(&clip.pattern) {
                return Err(format!("no pattern «{}»", clip.pattern));
            }
            let l = lane(arr, section, layer)?;
            l.push(clip.clone());
            l.sort_by(|a, b| a.at.total_cmp(&b.at));
        }
        Command::RemoveClip {
            section,
            layer,
            index,
        } => {
            let l = lane(arr, section, layer)?;
            if *index >= l.len() {
                return Err(format!("{section}/{layer}: no clip {index}"));
            }
            l.remove(*index);
        }
        Command::MoveClip {
            section,
            layer,
            index,
            at,
        } => {
            let l = lane(arr, section, layer)?;
            l.get_mut(*index)
                .ok_or_else(|| format!("{section}/{layer}: no clip {index}"))?
                .at = *at;
            l.sort_by(|a, b| a.at.total_cmp(&b.at));
        }
        Command::SetRepeats {
            section,
            layer,
            index,
            repeats,
        } => {
            let l = lane(arr, section, layer)?;
            let c = l
                .get_mut(*index)
                .ok_or_else(|| format!("{section}/{layer}: no clip {index}"))?;
            c.repeats = *repeats;
            c.length = None;
        }
        Command::AddSection { section, index } => {
            if arr.section(&section.id).is_some() {
                return Err(format!("section «{}» exists", section.id));
            }
            let i = index.unwrap_or(arr.sections.len()).min(arr.sections.len());
            arr.sections.insert(i, section.clone());
        }
        Command::DuplicateSection { id, new_id } => {
            if arr.section(new_id).is_some() {
                return Err(format!("section «{new_id}» exists"));
            }
            let i = arr
                .sections
                .iter()
                .position(|s| s.id == *id)
                .ok_or_else(|| format!("no section «{id}»"))?;
            let mut s = arr.sections[i].clone();
            s.id = new_id.clone();
            s.reaper = None;
            for clips in s.lanes.values_mut() {
                for c in clips.iter_mut() {
                    c.reaper = None;
                }
            }
            arr.sections.insert(i + 1, s);
            said.push(format!("section {new_id} after {id}, sharing its patterns"));
        }
        Command::MoveSection { id, to } => {
            let i = arr
                .sections
                .iter()
                .position(|s| s.id == *id)
                .ok_or_else(|| format!("no section «{id}»"))?;
            let s = arr.sections.remove(i);
            let to = (*to).min(arr.sections.len());
            arr.sections.insert(to, s);
        }
        Command::ResizeSection { id, bars } => {
            if *bars == 0 {
                return Err("a section needs at least one bar".into());
            }
            let b0 = {
                let i = arr
                    .sections
                    .iter()
                    .position(|s| s.id == *id)
                    .ok_or_else(|| format!("no section «{id}»"))?;
                arr.section_bars()[i]
            };
            let tm = arr.tempo.clone();
            let pats = arr.patterns.clone();
            let s = arr
                .section_mut(id)
                .ok_or_else(|| format!("no section «{id}»"))?;
            s.bars = *bars;
            let beats = tm.bar_to_beats(b0 + bars) - tm.bar_to_beats(b0);
            for clips in s.lanes.values_mut() {
                for c in clips.iter_mut() {
                    if let Some(p) = pats.get(&c.pattern) {
                        let pl = p.bars as f64 * 4.0;
                        let reps = ((beats - c.at) / pl).ceil().max(1.0) as u32;
                        c.repeats = reps;
                        c.length = if (reps as f64 * pl - (beats - c.at)).abs() > 1e-9 {
                            Some(beats - c.at)
                        } else {
                            None
                        };
                        if let Some(v) = c.variation.as_mut() {
                            if v.transform == "fill" {
                                v.every = reps;
                            }
                        }
                    }
                }
            }
        }
        Command::SetChords { pattern, chords } => {
            let st = style_of(arr)?;
            let p = arr
                .patterns
                .get_mut(pattern)
                .ok_or_else(|| format!("no pattern «{pattern}»"))?;
            if p.lock {
                return Err(format!("pattern «{pattern}» is locked"));
            }
            for c in chords {
                crate::theory::parse_roman(c)?;
            }
            p.bars = (chords.len() as u32).max(1);
            p.chords = chords
                .iter()
                .enumerate()
                .map(|(i, d)| ChordEv {
                    beat: i as f64 * 4.0,
                    beats: 4.0,
                    degree: d.clone(),
                    name: String::new(),
                    label: String::new(),
                })
                .collect();
            p.origin = Origin::Hand;
            let theme = generate::theme_of(arr);
            let re = generate::rederive_over(arr, pattern, &st, &theme);
            said.push(format!(
                "chords of {pattern} set; re-derived {}",
                if re.is_empty() {
                    "nothing".into()
                } else {
                    re.join(", ")
                }
            ));
        }
        Command::RegenLayer { layer, seed } => {
            let st = style_of(arr)?;
            let theme: Theme = generate::theme_of(arr);
            let locked: Vec<String> = arr
                .patterns
                .values()
                .filter(|p| p.layer == *layer && p.lock)
                .map(|p| p.id.clone())
                .collect();
            let done = generate::regen(arr, layer, *seed, &st, &theme);
            said.push(format!("regenerated {}", done.join(", ")));
            if !locked.is_empty() {
                said.push(format!("kept locked {}", locked.join(", ")));
            }
        }
        Command::Lock { pattern } | Command::Unlock { pattern } => {
            let p = arr
                .patterns
                .get_mut(pattern)
                .ok_or_else(|| format!("no pattern «{pattern}»"))?;
            p.lock = matches!(cmd, Command::Lock { .. });
        }
        Command::SetKey { tonic, mode } => {
            crate::legacy::theme::key_pc(tonic)?;
            let new = Key::new(tonic, mode.as_deref().unwrap_or(&arr.key.mode));
            let shift = new.pc() - arr.key.pc();
            for s in arr.sections.iter_mut() {
                if let Some(k) = s.key.as_mut() {
                    *k = Key {
                        mode: new.mode.clone(),
                        ..k.moved(shift)
                    };
                }
            }
            arr.key = new;
        }
        Command::SetBpm { bar, bpm } => {
            crate::form::check_bpm(*bpm, "set-bpm").map_err(|e| e.to_string())?;
            arr.tempo.set_bpm(*bar, *bpm);
        }
        Command::RampTempo {
            from_bar,
            to_bar,
            bpm,
        } => {
            if to_bar <= from_bar {
                return Err("a ramp needs to_bar > from_bar".into());
            }
            arr.tempo.ramp(*from_bar, *to_bar, *bpm);
        }
        Command::SetSig { bar, sig } => arr.tempo.set_sig(*bar, sig)?,
        Command::NudgeSectionTempo { section, factor } => {
            let i = arr
                .sections
                .iter()
                .position(|s| s.id == *section)
                .ok_or_else(|| format!("no section «{section}»"))?;
            let b0 = arr.section_bars()[i];
            let b1 = b0 + arr.sections[i].bars;
            arr.tempo.nudge(b0, b1, *factor);
        }
        Command::FitTempoToHits {
            hits,
            ramps,
            min,
            max,
        } => {
            let mut targets = vec![];
            for (name, t) in hits {
                let m = arr
                    .markers
                    .iter()
                    .find(|m| m.name == *name || m.id == *name)
                    .ok_or_else(|| format!("no marker «{name}»"))?;
                let beats = m.beat.ok_or_else(|| {
                    format!("marker «{name}» is pinned to film time, not to a beat")
                })?;
                targets.push(HitTarget {
                    name: name.clone(),
                    beats,
                    t: *t,
                });
            }
            let base = arr.tempo.points.first().map(|p| p.bpm).unwrap_or(arr.bpm);
            let (map, res) = fit_to_hits(
                &arr.tempo,
                &targets,
                base,
                (min.unwrap_or(40.0), max.unwrap_or(200.0)),
                0.08,
                *ramps,
            )?;
            arr.tempo = map;
            for r in res {
                said.push(format!(
                    "{} lands at {:.4} s ({:+.3} ms), {:.2} bpm ({:+.1}%)",
                    r.name, r.landed, r.residual_ms, r.bpm, r.deviation_pct
                ));
            }
        }
        Command::AddMarker { marker } => arr.markers.push(marker.clone()),
    }
    Ok(said)
}

/// In-memory history: each entry holds the state before its command.
#[derive(Default)]
pub struct History {
    pub entries: Vec<(Command, String)>,
}

impl History {
    pub fn run(&mut self, arr: &mut Arrangement, cmd: Command) -> Result<Vec<String>, String> {
        let before = arr.to_json();
        let said = apply(arr, &cmd)?;
        self.entries.push((cmd, before));
        Ok(said)
    }
    pub fn undo(&mut self, arr: &mut Arrangement) -> Option<Command> {
        let (cmd, before) = self.entries.pop()?;
        *arr = serde_json::from_str(&before).ok()?;
        Some(cmd)
    }
}

#[derive(Serialize, Deserialize)]
struct Line {
    cmd: Command,
    before: String,
}

pub fn history_path(file: &std::path::Path) -> std::path::PathBuf {
    let mut s = file.as_os_str().to_owned();
    s.push(".history.jsonl");
    s.into()
}

/// Apply a command to a file and append it to its history.
pub fn run_on_file(file: &std::path::Path, cmd: Command) -> anyhow::Result<Vec<String>> {
    let text = std::fs::read_to_string(file)?;
    let mut arr: Arrangement = serde_json::from_str(&text)?;
    let said = apply(&mut arr, &cmd).map_err(anyhow::Error::msg)?;
    use std::io::Write;
    let mut h = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(history_path(file))?;
    writeln!(h, "{}", serde_json::to_string(&Line { cmd, before: text })?)?;
    std::fs::write(file, arr.to_json() + "\n")?;
    Ok(said)
}

/// Undo the last command on a file: the file returns to its bytes before it.
pub fn undo_file(file: &std::path::Path) -> anyhow::Result<Command> {
    let hp = history_path(file);
    let text = std::fs::read_to_string(&hp)?;
    let mut lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let last = lines
        .pop()
        .ok_or_else(|| anyhow::anyhow!("nothing to undo"))?;
    let l: Line = serde_json::from_str(last)?;
    std::fs::write(file, &l.before)?;
    std::fs::write(
        &hp,
        lines.iter().map(|x| format!("{x}\n")).collect::<String>(),
    )?;
    Ok(l.cmd)
}
