//! Offline catalog and explicit, user-initiated installs. The worker owns
//! only a root path and its mailbox. The loader consumes completed installs.
use crate::SharedParamsInner;
use flate2::read::GzDecoder;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering::SeqCst},
        Arc,
    },
    thread,
    time::Duration,
};
use superduper_dsp_sdk::fetch;

const BUILTIN: &str = include_str!("../../../packs/piano.json");
const URL: &str =
    "https://raw.githubusercontent.com/fortunto2/superduper-dsp/main/packs/piano.json";
const CACHE: &str = ".piano-catalog.json";
static BUSY: AtomicBool = AtomicBool::new(false);

#[derive(Deserialize)]
struct Catalog {
    schema: u32,
    packs: Vec<Pack>,
}

#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Pack {
    pub id: String,
    pub name: String,
    pub about: String,
    pub author: String,
    pub license: String,
    pub license_url: String,
    pub default: bool,
    pub approx_mb: u64,
    bytes: Option<u64>,
    folder: String,
    commit: String,
    url: String,
    sha256: String,
    strip_components: u32,
}

fn component(s: &str) -> bool {
    let stem = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !s.is_empty()
        && !s.starts_with('.')
        && !s.ends_with(['.', ' '])
        && !s.contains("..")
        && !s.contains(|c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c))
        && !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
}

fn parse(text: &str) -> Result<Vec<Pack>, String> {
    let c: Catalog = serde_json::from_str(text).map_err(|e| format!("Invalid catalog: {e}"))?;
    if c.schema != 1 {
        return Err("Unsupported piano catalog schema".into());
    }
    let mut ids = std::collections::HashSet::new();
    for (i, p) in c.packs.iter().enumerate() {
        let host = p
            .url
            .strip_prefix("https://")
            .and_then(|s| s.split(['/', '?', '#']).next())
            .unwrap_or("");
        if host.is_empty()
            || host.contains(['@', '\\'])
            || p.url.contains(char::is_whitespace)
            || !component(&p.id)
            || !component(&p.folder)
            || !component(&p.commit)
            || !ids.insert(p.id.to_lowercase())
            || p.sha256.len() != 64
            || !p.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            || p.strip_components != 1
        {
            return Err(format!("Invalid piano catalog entry {}", i + 1));
        }
    }
    Ok(c.packs)
}

#[derive(Clone, Default)]
pub(crate) struct State {
    pub packs: Vec<Pack>,
    pub active: Option<String>,
    pub progress: f32,
    pub error: Option<String>,
    completed: Option<String>,
}

pub(crate) struct Downloads {
    root: PathBuf,
    state: Arc<Mutex<State>>,
    cancel: Arc<AtomicBool>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
}

impl Drop for Downloads {
    fn drop(&mut self) {
        self.cancel();
        if let Some(h) = self.worker.get_mut().take() {
            let _ = h.join();
        }
    }
}

impl Downloads {
    pub fn new(root: &Path) -> Self {
        let mut state = State::default();
        let cached = fs::read_to_string(root.join(CACHE)).ok();
        state.packs = parse(cached.as_deref().unwrap_or(BUILTIN)).unwrap_or_else(|e| {
            state.error = Some(e);
            parse(BUILTIN).unwrap_or_default()
        });
        Self {
            root: root.into(),
            state: Arc::new(Mutex::new(state)),
            cancel: Arc::default(),
            worker: Mutex::default(),
        }
    }

    pub fn snapshot(&self) -> State {
        self.state.lock().clone()
    }
    pub fn cancel(&self) {
        self.cancel.store(true, SeqCst);
    }

    pub fn start(&self, id: Option<&str>) -> Result<(), String> {
        let result = self.launch(id);
        if let Err(e) = &result {
            self.state.lock().error = Some(e.clone());
        }
        result
    }

    fn launch(&self, id: Option<&str>) -> Result<(), String> {
        let pack = id
            .map(|id| {
                self.state
                    .lock()
                    .packs
                    .iter()
                    .find(|p| p.id == id)
                    .cloned()
                    .ok_or_else(|| "Unknown piano pack".to_string())
            })
            .transpose()?;
        if BUSY.swap(true, SeqCst) {
            return Err("Another piano download or refresh is running".into());
        }
        let previous = self.worker.lock().take();
        if let Some(h) = previous {
            let _ = h.join();
        }
        self.cancel.store(false, SeqCst);
        {
            let mut s = self.state.lock();
            s.active = Some(id.unwrap_or("").into());
            s.error = None;
            s.progress = 0.;
        }
        let (root, state, cancel) = (self.root.clone(), self.state.clone(), self.cancel.clone());
        // Publish the handle before another launch can take it, even when
        // the worker finishes immediately (already installed).
        let mut slot = self.worker.lock();
        let job = thread::Builder::new()
            .name("sdsp-piano-download".into())
            .spawn(move || {
                let result = match pack {
                    Some(p) => install(&root, &p, &cancel, &state)
                        .map(|_| state.lock().completed = Some(p.folder)),
                    None => refresh(&root).map(|packs| state.lock().packs = packs),
                };
                let mut s = state.lock();
                s.active = None;
                s.error = result
                    .err()
                    .filter(|_| !cancel.load(SeqCst))
                    .map(error_line);
                BUSY.store(false, SeqCst);
            });
        match job {
            Ok(h) => {
                *slot = Some(h);
                Ok(())
            }
            Err(e) => {
                self.state.lock().active = None;
                BUSY.store(false, SeqCst);
                Err(e.to_string())
            }
        }
    }
}

pub fn finish(shared: &SharedParamsInner) {
    let folder = shared.downloads.state.lock().completed.take();
    if let Some(folder) = folder {
        crate::refresh_library(shared);
        let index = shared
            .library
            .lock()
            .iter()
            .enumerate()
            .filter(|(_, e)| e.pack == folder)
            .min_by_key(|(_, e)| e.name != "Salamander Grand Piano V3")
            .map(|(i, _)| i);
        if let Some(i) = index {
            crate::pick_instrument(shared, i);
        }
    }
}

fn error_line(error: io::Error) -> String {
    // tar wraps the OS error with a path and preserves its kind.
    if error.kind() == io::ErrorKind::StorageFull {
        return "Not enough free disk space to install the piano pack.".into();
    }
    error.to_string().replace(['\n', '\r'], " ")
}

fn refresh(root: &Path) -> io::Result<Vec<Pack>> {
    let text = fetch::text(URL, 10, 512 * 1024).map_err(io::Error::other)?;
    let packs = parse(&text).map_err(io::Error::other)?;
    fs::create_dir_all(root)?;
    let temp = root.join(format!("{CACHE}.{}", std::process::id()));
    use io::Write;
    let mut file = fs::File::create_new(&temp)?;
    let written = file.write_all(text.as_bytes());
    drop(file);
    if let Err(error) = written.and_then(|_| fs::rename(&temp, root.join(CACHE))) {
        let _ = fs::remove_file(temp);
        return Err(error);
    }
    Ok(packs)
}

fn check(cancel: &AtomicBool) -> io::Result<()> {
    if cancel.load(SeqCst) {
        Err(io::Error::other("Cancelled"))
    } else {
        Ok(())
    }
}

fn download(p: &Pack, part: &Path, cancel: &AtomicBool, state: &Mutex<State>) -> io::Result<()> {
    let total = p
        .bytes
        .unwrap_or_else(|| p.approx_mb.saturating_mul(1 << 20))
        .max(1);
    for resume in [true, false] {
        check(cancel)?;
        let mut cmd = fetch::curl(&p.url).map_err(io::Error::other)?;
        #[cfg(test)]
        cmd.args(["--noproxy", "*", "--max-redirs", "0"]);
        if resume {
            cmd.args(["-C", "-"]);
        }
        let mut child = cmd
            .args(["--globoff", "-o"])
            .arg(part)
            .stderr(Stdio::piped())
            .spawn()?;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if !cancel.load(SeqCst) => {
                    let size = part.metadata().map_or(0, |m| m.len());
                    state.lock().progress = (size as f32 / total as f32).min(1.);
                    thread::sleep(Duration::from_millis(40));
                }
                result => {
                    let _ = child.kill();
                    let _ = child.wait();
                    result?;
                    return Err(io::Error::other("Cancelled"));
                }
            }
        };
        if status.success() {
            return Ok(());
        }
        if resume && status.code() == Some(33) {
            fs::remove_file(part)?;
            continue;
        }
        let mut message = String::new();
        if let Some(mut err) = child.stderr {
            let _ = err.read_to_string(&mut message);
        }
        if status.code() == Some(23) {
            return Err(io::Error::other(
                "Cannot write piano archive. Check free disk space and permissions.",
            ));
        }
        return Err(io::Error::other(format!(
            "Download failed ({status}) {}",
            message.trim()
        )));
    }
    Err(io::Error::other("Could not resume download"))
}

fn matches(file: &Path, sha256: &str, cancel: &AtomicBool) -> io::Result<bool> {
    let mut hash = Sha256::new();
    let mut file = fs::File::open(file)?;
    let mut buf = vec![0; 128 * 1024];
    loop {
        check(cancel)?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            return Ok(format!("{:x}", hash.finalize()).eq_ignore_ascii_case(sha256));
        }
        hash.update(&buf[..n]);
    }
}

fn install(root: &Path, p: &Pack, cancel: &AtomicBool, state: &Mutex<State>) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let dest = root.join(&p.folder);
    if dest.try_exists()? {
        if dest.is_dir() && has_sfz(&dest) {
            return Ok(());
        }
        return Err(io::Error::other(format!(
            "{} exists without an SFZ. Move it aside first.",
            dest.display()
        )));
    }
    let part = root.join(format!(".{}-{}.tar.gz.part", p.id, p.commit));
    if part.is_symlink() {
        return Err(io::Error::other("Refusing linked partial download"));
    }
    // A complete part (cancelled while it was being checked or unpacked) is
    // not asked for again: resuming past the end is an HTTP 416, every time.
    if !(part.exists() && matches(&part, &p.sha256, cancel)?) {
        download(p, &part, cancel, state)?;
        state.lock().progress = 1.;
        if !matches(&part, &p.sha256, cancel)? {
            fs::remove_file(part)?;
            return Err(io::Error::other("SHA256 mismatch. Please download again."));
        }
    }
    let stage = root.join(format!(".piano-{}-{}", p.id, std::process::id()));
    fs::create_dir(&stage)?;
    let result = unpack(&part, &stage, cancel).and_then(|top| {
        check(cancel)?;
        if dest.try_exists()? || dest.is_symlink() {
            return Err(io::Error::other("Destination already exists"));
        }
        publish(&top, &dest)
    });
    let _ = fs::remove_dir_all(stage);
    result?;
    let _ = fs::remove_file(part);
    Ok(())
}

// A plain Unix rename can replace an empty directory created between the
// final existence check and publication. Ask the OS to reject that race.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn publish(top: &Path, dest: &Path) -> io::Result<()> {
    use std::ffi::{c_char, CString};
    use std::os::unix::ffi::OsStrExt;
    let from = CString::new(top.as_os_str().as_bytes())?;
    let to = CString::new(dest.as_os_str().as_bytes())?;
    // SAFETY: both NUL-terminated paths live through the call. No pointers
    // are retained. Use RENAME_EXCL on Darwin and RENAME_NOREPLACE on Linux.
    #[cfg(target_os = "macos")]
    let rc = unsafe {
        extern "C" {
            fn renamex_np(from: *const c_char, to: *const c_char, flags: u32) -> i32;
        }
        renamex_np(from.as_ptr(), to.as_ptr(), 4)
    };
    #[cfg(target_os = "linux")]
    let rc = unsafe {
        extern "C" {
            fn renameat2(
                fd: i32,
                from: *const c_char,
                fd2: i32,
                to: *const c_char,
                flags: u32,
            ) -> i32;
        }
        const AT_FDCWD: i32 = -100;
        renameat2(AT_FDCWD, from.as_ptr(), AT_FDCWD, to.as_ptr(), 1)
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn publish(top: &Path, dest: &Path) -> io::Result<()> {
    fs::rename(top, dest)
}

fn unpack(part: &Path, stage: &Path, cancel: &AtomicBool) -> io::Result<PathBuf> {
    let mut archive = tar::Archive::new(GzDecoder::new(fs::File::open(part)?));
    for item in archive.entries()? {
        check(cancel)?;
        let mut entry = item?;
        let kind = entry.header().entry_type();
        if kind.is_pax_global_extensions() {
            continue;
        }
        if !(kind.is_file() || kind.is_dir())
            || entry
                .path()?
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
            || !entry.unpack_in(stage)?
        {
            return Err(io::Error::other("Unsafe piano archive entry"));
        }
    }
    let mut entries = stage.read_dir()?;
    let top = entries
        .next()
        .transpose()?
        .ok_or_else(|| io::Error::other("Empty piano archive"))?
        .path();
    if entries.next().is_some() || !top.is_dir() || !has_sfz(&top) {
        return Err(io::Error::other("Expected one folder containing an SFZ"));
    }
    Ok(top)
}

/// Asks the library's own scan, so "installed" means "in the list".
fn has_sfz(dir: &Path) -> bool {
    !crate::scan_packs(dir).is_empty()
}

impl State {
    pub fn status(&self, s: &SharedParamsInner, p: &Pack) -> &'static str {
        if self.active.as_ref() == Some(&p.id) {
            "downloading"
        } else if s.library.lock().iter().any(|e| e.pack == p.folder) {
            "installed"
        } else {
            "available"
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Download(String),
    Cancel(bool),
}

pub fn handle(s: &SharedParamsInner, doc: &str, op: &str, value: Value) -> Result<Value, String> {
    match (doc, op) {
        ("", "list") => Ok(
            json!([{"doc":"packs","get":"packs with status, progress and error","set":"{download: id} or {cancel: true}"}]),
        ),
        ("packs", "set") => {
            match serde_json::from_value(value).map_err(|e| e.to_string())? {
                Action::Download(id) => s.downloads.start(Some(&id))?,
                Action::Cancel(true) => s.downloads.cancel(),
                Action::Cancel(false) => return Err("Expected cancel: true".into()),
            }
            Ok(json!({"ok":true}))
        }
        ("packs", "get") => {
            let state = s.downloads.snapshot();
            let rows = state
                .packs
                .iter()
                .map(|p| {
                    let mut row = json!(p);
                    let status = state.status(s, p);
                    row["status"] = json!(status);
                    row["progress"] = json!(match status {
                        "downloading" => state.progress,
                        "installed" => 1.,
                        _ => 0.,
                    });
                    row
                })
                .collect::<Vec<_>>();
            Ok(json!({"packs":rows,"error":state.error}))
        }
        _ => Err("Expected packs get or set".into()),
    }
}

#[cfg(test)]
mod tests;
