//! What every OpenSoundtrack file shares: the version field, the `summary`
//! line written for agents, labels beside numbers, unknown keys kept.
//!
//! Semver (after PMF 1.0): a minor version adds optional fields, a major one
//! renames or removes. A reader refuses another major and warns on another
//! minor.

use serde_json::{Map, Value};

pub const VERSION: &str = "0.1";
pub const ENGINE: &str = "soundtrack";
pub const ENGINE_MAJOR: u32 = 0;

pub type Extra = Map<String, Value>;

pub fn version() -> String {
    VERSION.to_string()
}

/// Check a file's `opensoundtrack` field. Ok(Some(warning)) on a minor mismatch.
pub fn check_version(v: &str) -> Result<Option<String>, String> {
    let (maj, min) = v.split_once('.').unwrap_or((v, "0"));
    let (my_maj, my_min) = VERSION.split_once('.').unwrap_or((VERSION, "0"));
    if maj != my_maj {
        return Err(format!(
            "opensoundtrack {v}: this reader speaks {VERSION} (major {my_maj}); refusing"
        ));
    }
    if min != my_min {
        return Ok(Some(format!("opensoundtrack {v} read by a {VERSION} reader: unknown fields are kept, not interpreted")));
    }
    Ok(None)
}

pub fn bpm_label(bpm: f64) -> &'static str {
    match bpm {
        b if b < 70.0 => "slow",
        b if b < 100.0 => "moderate",
        b if b < 130.0 => "upbeat",
        _ => "fast",
    }
}

pub fn energy_label(e: f64) -> &'static str {
    match e {
        x if x < 0.35 => "low",
        x if x < 0.65 => "medium",
        x if x < 0.9 => "high",
        _ => "peak",
    }
}

pub fn words(s: &str) -> usize {
    s.split_whitespace().count()
}

/// Trim a summary to at most 80 words.
pub fn clip_summary(s: String) -> String {
    if words(&s) <= 80 {
        return s;
    }
    s.split_whitespace().take(80).collect::<Vec<_>>().join(" ")
}

/// Read a JSON file into `T`, checking the version first.
pub fn read<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> anyhow::Result<T> {
    let text =
        std::fs::read_to_string(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    let v: Value =
        serde_json::from_str(&text).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    if let Some(ver) = v.get("opensoundtrack").and_then(Value::as_str) {
        if let Some(w) =
            check_version(ver).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?
        {
            eprintln!("warning: {}: {w}", path.display());
        }
    }
    serde_json::from_value(v).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))
}

pub fn write<T: serde::Serialize>(path: &std::path::Path, v: &T) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    std::fs::write(path, to_string(v)? + "\n")?;
    Ok(())
}

pub fn to_string<T: serde::Serialize>(v: &T) -> anyhow::Result<String> {
    Ok(serde_json::to_string_pretty(v)?)
}
