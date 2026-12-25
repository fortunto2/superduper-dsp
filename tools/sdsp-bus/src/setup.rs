//! `sdsp-bus setup` — register the bus gateway as an MCP server in every agent
//! client this user has, and link the skills that teach them to mix with it.
//!
//! Run by the macOS installer's postinstall (as the console user) and by hand.
//! Only touches a client whose config directory already exists, only its own
//! `superduper-bus` entry, and never a skill folder it did not create;
//! `--uninstall` takes back exactly that.

use std::fs;
use std::path::{Path, PathBuf};

pub const SERVER: &str = "superduper-bus";

pub struct Setup {
    pub home: PathBuf,
    /// The gateway binary the clients will start.
    pub bin: PathBuf,
    /// Folder of skill folders (`<name>/SKILL.md`); None = skip skills.
    pub skills: Option<PathBuf>,
    pub uninstall: bool,
    pub dry_run: bool,
}

/// Where each JSON client keeps its servers, relative to home.
/// (name, config file, the directory that proves the client is installed)
const JSON_CLIENTS: &[(&str, &str, &str)] = &[
    ("Claude Code", ".claude.json", ".claude"),
    CLAUDE_DESKTOP,
    ("Cursor", ".cursor/mcp.json", ".cursor"),
    ("Windsurf", ".codeium/windsurf/mcp_config.json", ".codeium/windsurf"),
];

#[cfg(target_os = "macos")]
const CLAUDE_DESKTOP: (&str, &str, &str) =
    ("Claude Desktop", "Library/Application Support/Claude/claude_desktop_config.json", "Library/Application Support/Claude");
#[cfg(windows)]
const CLAUDE_DESKTOP: (&str, &str, &str) =
    ("Claude Desktop", "AppData/Roaming/Claude/claude_desktop_config.json", "AppData/Roaming/Claude");
#[cfg(not(any(target_os = "macos", windows)))]
const CLAUDE_DESKTOP: (&str, &str, &str) = ("Claude Desktop", ".config/Claude/claude_desktop_config.json", ".config/Claude");

impl Setup {
    pub fn run(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (name, file, dir) in JSON_CLIENTS {
            out.push(format!("{name}: {}", self.json_client(&self.home.join(file), &self.home.join(dir))));
        }
        out.push(format!("Codex: {}", self.codex()));
        if let Some(src) = &self.skills {
            for (name, root) in [("Claude Code skills", ".claude/skills"), ("Codex skills", ".codex/skills")] {
                out.push(format!("{name}: {}", self.link_skills(src, root)));
            }
        }
        out
    }

    fn entry(&self) -> serde_json::Value {
        serde_json::json!({ "command": self.bin.to_string_lossy(), "args": ["serve", "--stdio"] })
    }

    fn json_client(&self, file: &Path, installed: &Path) -> String {
        if !installed.is_dir() {
            return "not installed, skipped".into();
        }
        let mut doc: serde_json::Value = match fs::read_to_string(file) {
            Ok(s) if !s.trim().is_empty() => match serde_json::from_str(&s) {
                Ok(v) => v,
                Err(e) => return format!("{} is not valid JSON ({e}), left alone", file.display()),
            },
            // UTF-16 from an old PowerShell, no permission: never replace what we could not read.
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return format!("{} cannot be read ({e}), left alone", file.display()),
            _ => serde_json::json!({}),
        };
        let Some(obj) = doc.as_object_mut() else {
            return format!("{} is not a JSON object, left alone", file.display());
        };
        let servers = obj.entry("mcpServers").or_insert_with(|| serde_json::json!({}));
        let Some(servers) = servers.as_object_mut() else {
            return "mcpServers is not an object, left alone".into();
        };
        let changed = if self.uninstall {
            servers.remove(SERVER).is_some()
        } else if servers.get(SERVER) == Some(&self.entry()) {
            false
        } else {
            servers.insert(SERVER.into(), self.entry());
            true
        };
        if !changed {
            return if self.uninstall { "nothing to remove".into() } else { "already set".into() };
        }
        if !self.dry_run {
            if let Err(e) = write_with_backup(file, &(serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n")) {
                return format!("write failed: {e}");
            }
        }
        format!("{} {}", if self.uninstall { "removed from" } else { "added to" }, file.display())
    }

    fn codex(&self) -> String {
        let dir = self.home.join(".codex");
        if !dir.is_dir() {
            return "not installed, skipped".into();
        }
        let file = dir.join("config.toml");
        let text = match fs::read_to_string(&file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return format!("{} cannot be read ({e}), left alone", file.display()),
            t => t.unwrap_or_default(),
        };
        let header = format!("[mcp_servers.{SERVER}]");
        let stripped = strip_toml_table(&text, &header);
        let had = stripped != text;
        let new = if self.uninstall {
            if !had {
                return "nothing to remove".into();
            }
            stripped
        } else {
            let block = format!(
                "{header}\ncommand = {}\nargs = [\"serve\", \"--stdio\"]\n",
                toml_str(&self.bin.to_string_lossy())
            );
            let sep = if stripped.is_empty() || stripped.ends_with("\n\n") { "" } else if stripped.ends_with('\n') { "\n" } else { "\n\n" };
            let new = format!("{stripped}{sep}{block}");
            if new == text {
                return "already set".into();
            }
            new
        };
        if !self.dry_run {
            if let Err(e) = write_with_backup(&file, &new) {
                return format!("write failed: {e}");
            }
        }
        format!("{} {}", if self.uninstall { "removed from" } else if had { "updated in" } else { "added to" }, file.display())
    }

    fn link_skills(&self, src: &Path, root: &str) -> String {
        let client = self.home.join(root.split('/').next().unwrap_or(root));
        if !client.is_dir() {
            return "not installed, skipped".into();
        }
        let dest = self.home.join(root);
        let Ok(entries) = fs::read_dir(src) else {
            return format!("no skills at {}", src.display());
        };
        let mut names: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.join("SKILL.md").is_file()).collect();
        names.sort();
        let (mut done, mut kept) = (Vec::new(), Vec::new());
        for skill in names {
            let Some(name) = skill.file_name() else { continue };
            let link = dest.join(name);
            let ours = fs::read_link(&link).map(|t| t == skill).unwrap_or(false);
            let name = name.to_string_lossy().into_owned();
            if self.uninstall {
                if ours && (self.dry_run || unlink(&link).is_ok()) {
                    done.push(name);
                }
            } else if ours {
                continue;
            } else if link.symlink_metadata().is_ok() {
                kept.push(name);
            } else if self.dry_run || (fs::create_dir_all(&dest).is_ok() && symlink(&skill, &link).is_ok()) {
                done.push(name);
            }
        }
        let mut msg = if done.is_empty() {
            if self.uninstall { "nothing to remove".to_string() } else { "already linked".to_string() }
        } else {
            format!("{} {}", if self.uninstall { "unlinked" } else { "linked" }, done.join(", "))
        };
        if !kept.is_empty() {
            msg += &format!(" (yours, left alone: {})", kept.join(", "));
        }
        msg
    }
}

/// Drop `header` and its keys up to the next table header.
fn strip_toml_table(text: &str, header: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        if t == header {
            skipping = true;
            continue;
        }
        if skipping && t.starts_with('[') {
            skipping = false;
        }
        if !skipping {
            out.push_str(line);
        }
    }
    out
}

fn toml_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Keep the user's original once as `<file>.sdsp-bak`, then replace atomically.
/// A symlinked config (dotfiles) stays a symlink: the file behind it is replaced, and a link
/// to nowhere is an error. The new file keeps the old one's mode: agent configs hold tokens (0600).
fn write_with_backup(file: &Path, text: &str) -> std::io::Result<()> {
    let real = if file.is_symlink() { fs::canonicalize(file)? } else { file.to_path_buf() };
    let file = real.as_path();
    let bak = file.with_extension(format!("{}sdsp-bak", file.extension().map(|e| format!("{}.", e.to_string_lossy())).unwrap_or_default()));
    if file.exists() && !bak.exists() {
        fs::copy(file, &bak)?;
    }
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("sdsp-tmp");
    fs::write(&tmp, "")?;
    if let Ok(old) = fs::metadata(file) {
        fs::set_permissions(&tmp, old.permissions())?;
    }
    fs::write(&tmp, text)?;
    replace(&tmp, file)
}

#[cfg(unix)]
fn replace(tmp: &Path, file: &Path) -> std::io::Result<()> {
    fs::rename(tmp, file)
}
/// A plain rename would drop the old file's access list; ReplaceFileW carries it over.
#[cfg(windows)]
fn replace(tmp: &Path, file: &Path) -> std::io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::{null, null_mut};
    #[link(name = "kernel32")]
    extern "system" {
        fn ReplaceFileW(to: *const u16, from: *const u16, backup: *const u16, flags: u32, a: *mut c_void, b: *mut c_void) -> i32;
    }
    if !file.exists() {
        return fs::rename(tmp, file);
    }
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (to, from) = (wide(file), wide(tmp));
    // SAFETY: both strings end in NUL and outlive the call; every other pointer may be null.
    match unsafe { ReplaceFileW(to.as_ptr(), from.as_ptr(), null(), 0, null_mut(), null_mut()) } {
        0 => Err(std::io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(unix)]
fn symlink(src: &Path, link: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(src, link)
}
#[cfg(unix)]
fn unlink(link: &Path) -> std::io::Result<()> {
    fs::remove_file(link)
}
#[cfg(windows)]
fn symlink(src: &Path, link: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    // A symlink needs Developer Mode or admin; a junction needs neither.
    std::os::windows::fs::symlink_dir(src, link).or_else(|e| {
        let done = std::process::Command::new("cmd")
            .raw_arg(format!("/C mklink /J \"{}\" \"{}\"", link.display(), src.display()))
            .stdout(std::process::Stdio::null())
            .status()?;
        if done.success() { Ok(()) } else { Err(e) }
    })
}
#[cfg(windows)]
fn unlink(link: &Path) -> std::io::Result<()> {
    fs::remove_dir(link) // a directory link: removes the link, never what it points at
}

/// The MCP clients that hold our entry after a run, as slugs (`claude-code`), read from
/// `Setup::run`'s lines. Skill lines are not clients and are skipped.
pub fn registered_clients(lines: &[String]) -> Vec<String> {
    let clients: Vec<&str> = JSON_CLIENTS.iter().map(|c| c.0).chain(["Codex"]).collect();
    lines
        .iter()
        .filter_map(|l| l.split_once(": "))
        .filter(|(name, state)| {
            clients.contains(name) && ["added to", "updated in", "already set"].iter().any(|p| state.starts_with(p))
        })
        .map(|(name, _)| name.to_lowercase().replace(' ', "-"))
        .collect()
}

/// `mcp_registered` for superduper-analytics: which clients, the release, the OS. No id, no path.
pub fn stats_event(clients: &[String]) -> serde_json::Value {
    let platform = if cfg!(target_os = "macos") { "macos" } else if cfg!(windows) { "windows" } else { "linux" };
    let version = option_env!("SDSP_RELEASE_VERSION").unwrap_or(env!("CARGO_PKG_VERSION"));
    let clients = if clients.is_empty() { "none".to_string() } else { clients.join(",") };
    serde_json::json!({ "events": [{
        "source": "superduper-dsp", "platform": platform, "name": "mcp_registered",
        "version": version, "props": { "clients": clients },
    }]})
}

/// One fire-and-forget POST (curl, 3 s cap, answer ignored). Nothing with `SDSP_NO_STATS`
/// set; with `SDSP_STATS_OUT=<file>` the event is written there instead, so the macOS
/// installer can send it only if its "anonymous install count" box stays ticked.
fn report(event: &serde_json::Value) {
    if std::env::var("SDSP_NO_STATS").is_ok_and(|v| !v.is_empty() && v != "0") {
        return;
    }
    if let Some(out) = std::env::var_os("SDSP_STATS_OUT") {
        // The bare event object: the installer splices it into its own batch.
        let _ = fs::write(out, event["events"][0].to_string());
        return;
    }
    let url = std::env::var("SDSP_STATS_URL").unwrap_or_else(|_| "https://analytics.superduperai.co/e".into());
    let _ = std::process::Command::new("curl")
        .args(["-fsS", "-m", "3", "-o", if cfg!(windows) { "NUL" } else { "/dev/null" }])
        .args(["-H", "content-type: application/json", "--data"])
        .arg(event.to_string())
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// Default skills folder next to the binary: `<prefix>/bin/sdsp-bus` → `<prefix>/skills`.
pub fn default_skills(bin: &Path) -> Option<PathBuf> {
    let p = bin.parent()?.parent()?.join("skills");
    p.is_dir().then_some(p)
}

/// `HOME`, else `USERPROFILE`: Windows sets no `HOME`. Never relative.
fn home_dir() -> PathBuf {
    ["HOME", "USERPROFILE"].iter().filter_map(std::env::var_os).map(PathBuf::from).find(|h| h.is_absolute()).unwrap_or_else(std::env::temp_dir)
}

pub fn main(args: &[String]) -> i32 {
    let flag = |f: &str| args.iter().any(|a| a == f);
    let opt = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(PathBuf::from);
    if flag("--help") || flag("-h") {
        println!("sdsp-bus setup [--uninstall] [--dry-run] [--home DIR] [--bin PATH] [--skills DIR | --no-skills]\n\
                  Registers `{SERVER}` (this binary, `serve --stdio`) with Claude Code, Claude Desktop,\n\
                  Cursor, Windsurf and Codex, and links the skills into ~/.claude/skills and ~/.codex/skills.\n\
                  Clients that are not installed are skipped; nothing of yours is overwritten.\n\
                  Sends one anonymous count (which clients, version, OS; no id). SDSP_NO_STATS=1 sends nothing.");
        return 0;
    }
    let home = opt("--home").unwrap_or_else(home_dir);
    let bin = opt("--bin").or_else(|| std::env::current_exe().ok().and_then(|p| p.canonicalize().ok())).unwrap_or_else(|| PathBuf::from("sdsp-bus"));
    // Windows canonicalizes to a verbatim path (`\\?\C:\...`), which not every agent app can start.
    let bin = bin.to_str().and_then(|b| b.strip_prefix(r"\\?\")).map(PathBuf::from).unwrap_or(bin);
    let skills = if flag("--no-skills") { None } else { opt("--skills").or_else(|| default_skills(&bin)) };
    let s = Setup { home, bin, skills, uninstall: flag("--uninstall"), dry_run: flag("--dry-run") };
    let lines = s.run();
    for line in &lines {
        println!("{line}");
    }
    if !s.uninstall && !s.dry_run {
        report(&stats_event(&registered_clients(&lines)));
    }
    if !s.uninstall {
        println!("\nRestart the agent app to pick up `{SERVER}`. REAPER control is a separate MCP server\n\
                  (total-reaper-mcp) — the superduper-song skill walks through it.");
    }
    0
}
