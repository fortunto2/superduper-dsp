//! Local OpenSoundtrack documents shared with Studio. Resolve an explicit
//! lib: reference in the project override before the user's shared library.
use std::collections::BTreeSet;
use std::path::{Component, Path, PathBuf};

fn roots() -> impl Iterator<Item = PathBuf> {
    let dir = |key| {
        std::env::var_os(key)
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
    };
    dir("STUDIO_LIBRARY")
        .into_iter()
        .chain(dir("HOME").map(|h| h.join(".local/share/superduper/library")))
}

pub fn resolve(name: &str) -> anyhow::Result<PathBuf> {
    let Some(item) = name.strip_prefix("lib:") else {
        return Ok(PathBuf::from(name));
    };
    if item.is_empty()
        || Path::new(item)
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        anyhow::bail!("invalid library reference {name}");
    }
    for root in roots() {
        for path in [root.join(item), root.join(format!("{item}.json"))] {
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    anyhow::bail!("{name} not found. See soundtrack templates or soundtrack themes")
}

/// Return the same references the Studio CLI accepts, once per logical name.
pub fn references(folder: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for root in roots() {
        let dir = root.join("soundtrack").join(folder);
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let file = entry.path();
            if file.is_file() && file.extension().is_some_and(|e| e == "json") {
                if let Some(id) = file.file_stem().and_then(|s| s.to_str()) {
                    names.insert(format!("lib:soundtrack/{folder}/{id}"));
                }
            }
        }
    }
    names
}
