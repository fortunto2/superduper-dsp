use sdsp_chain::Session;
use serde::Deserialize;
use std::{fs, path::Path};

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct Grid {
    pub bpm: f64,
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
impl Grid {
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
        (
            i + 1,
            1 + (((s - start) * self.bpm / 60.).max(0.) as usize).min(3),
        )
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
        let session = sdsp_chain::session(&file)?;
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
            .map(|s| serde_json::from_str(&s))
            .transpose()
            .map_err(|e| format!("grid.json: {e}"))?
            .unwrap_or_default();
        if grid.bpm == 0. {
            grid.bpm = 120.
        }
        if !(1.0..=999.).contains(&grid.bpm) || grid.downbeats.windows(2).any(|w| w[0] >= w[1]) {
            return Err("invalid grid".into());
        }
        let end = session.mix.frames() as f64 / session.mix.sr;
        let step = 240. / grid.bpm;
        if grid.downbeats.is_empty() {
            grid.downbeats.push(grid.beat0.rem_euclid(step))
        }
        while let Some(&last) = grid.downbeats.last() {
            if last + step >= end {
                break;
            }
            if last + step <= last || grid.downbeats.len() > 100000 {
                return Err("invalid grid extent".into());
            }
            grid.downbeats.push(last + step)
        }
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
