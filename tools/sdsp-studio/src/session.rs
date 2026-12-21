use sdsp_chain::Session;
use serde::Deserialize;
use std::{fs, path::Path};

#[derive(Deserialize)]
#[serde(default)]
pub struct Grid {
    pub bpm: f64,
    pub beats_per_bar: usize,
    pub beat0: f64,
    pub downbeats: Vec<f64>,
    pub sections: Vec<Section>,
    pub key: Option<Key>,
}
#[derive(Deserialize)]
#[serde(untagged)]
pub enum Key {
    Text(String),
    Parts { tonic: String, mode: String },
}
#[derive(Deserialize)]
pub struct Section {
    pub id: String,
    pub t0: f64,
}
impl Default for Grid {
    fn default() -> Self {
        Self {
            bpm: 120.,
            beats_per_bar: 4,
            beat0: 0.,
            downbeats: vec![],
            sections: vec![],
            key: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("grid.json: invalid {0}")]
pub struct GridError(&'static str);

impl Grid {
    pub fn prepare(&mut self, end: f64) -> Result<(), GridError> {
        if self.bpm == 0. {
            self.bpm = 120.;
        }
        if !(1.0..=999.).contains(&self.bpm) {
            return Err(GridError("bpm"));
        }
        if self.beats_per_bar == 0 {
            return Err(GridError("beats_per_bar"));
        }
        if !self.beat0.is_finite() {
            return Err(GridError("beat0"));
        }
        if self.sections.iter().any(|s| !(0.0..=end).contains(&s.t0)) {
            return Err(GridError("sections[].t0"));
        }
        if self.downbeats.iter().any(|s| !s.is_finite())
            || self.downbeats.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(GridError("downbeats"));
        }
        if self.downbeats.is_empty() {
            let step = self.beats_per_bar as f64 * 60. / self.bpm;
            let first = self.beat0.rem_euclid(step);
            for i in 0.. {
                let time = first + i as f64 * step;
                if time >= end {
                    break;
                }
                if i >= 100000 {
                    return Err(GridError("downbeats extent"));
                }
                self.downbeats.push(time);
            }
        }
        Ok(())
    }

    pub fn key(&self) -> String {
        match &self.key {
            Some(Key::Text(s)) => s.clone(),
            Some(Key::Parts { tonic, mode }) => format!("{tonic} {mode}"),
            None => "—".into(),
        }
    }
    pub fn position(&self, s: f64) -> (usize, usize) {
        let i = self
            .downbeats
            .partition_point(|&t| t <= s)
            .saturating_sub(1);
        let start = self.downbeats.get(i).copied().unwrap_or(self.beat0);
        let duration = match self.downbeats.get(i + 1) {
            Some(next) => next - start,
            None if i > 0 => start - self.downbeats[i - 1],
            None => self.beats_per_bar as f64 * 60. / self.bpm,
        };
        let beat = ((s - start) / duration * self.beats_per_bar as f64) as usize;
        (i + 1, 1 + beat.min(self.beats_per_bar - 1))
    }
}
pub struct Take {
    pub letter: char,
    pub grid: Grid,
    pub notes: String,
    pub session: Session,
}
pub fn load(path: &Path) -> Result<Vec<Take>, String> {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().ok_or("missing folder")?
    };
    let mut takes = Vec::new();
    for letter in 'A'..='F' {
        let file = if path.is_file() {
            if letter != 'A' {
                break;
            }
            path.to_owned()
        } else {
            let name = format!("take{letter}");
            let mut paths = vec![
                dir.join(&name).join("mix.toml"),
                dir.join(format!("{name}.toml")),
            ];
            if letter == 'A' {
                paths.insert(0, dir.join("mix.toml"))
            }
            let Some(p) = paths.into_iter().find(|p| p.is_file()) else {
                continue;
            };
            p
        };
        let session = sdsp_chain::session(&file).map_err(|e| e.to_string())?;
        let local = file.parent().ok_or("missing take directory")?;
        let read = |name: &str| -> Result<Option<String>, String> {
            for p in [local.join(name), dir.join(name)] {
                if p.is_file() {
                    return fs::read_to_string(p).map(Some).map_err(|e| e.to_string());
                }
            }
            Ok(None)
        };
        let mut grid: Grid = read("grid.json")?
            .map(|s| {
                let mut de = serde_json::Deserializer::from_str(&s);
                let grid = serde_path_to_error::deserialize(&mut de)
                    .map_err(|e| format!("grid.json: {e}"))?;
                de.end().map_err(|e| format!("grid.json: {e}"))?;
                Ok::<Grid, String>(grid)
            })
            .transpose()?
            .unwrap_or_default();
        grid.prepare(session.mix.frames() as f64 / session.mix.sr)
            .map_err(|e| e.to_string())?;
        let notes = read("notes.md")?.or(read("notes.txt")?).unwrap_or_default();
        takes.push(Take {
            letter,
            grid,
            notes,
            session,
        });
    }
    let first = takes.first().ok_or("expected mix.toml or takeA/mix.toml")?;
    if takes
        .iter()
        .any(|t| t.session.mix.sr != first.session.mix.sr)
    {
        return Err("takes need the same sample rate".into());
    }
    Ok(takes)
}
