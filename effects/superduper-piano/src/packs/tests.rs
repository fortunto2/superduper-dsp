use super::*;
use crate::PluginShared;
use std::{
    io::Write,
    net::{TcpListener, TcpStream},
    time::Instant,
};

// Tests exercising the process-wide download slot must run one at a time.
static SLOT: Mutex<()> = Mutex::new(());

fn archive(bad: Option<&str>) -> Vec<u8> {
    let gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::none());
    let mut tar = tar::Builder::new(gzip);
    for path in ["root/A.sfz", "root/sub/Salamander Grand Piano V3.sfz"]
        .into_iter()
        .chain(bad)
    {
        let mut h = tar::Header::new_gnu();
        h.set_mode(0o644);
        h.set_size(65536);
        // Write bytes directly so the builder doesn't reject the attack first.
        h.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
        if path.ends_with("link") {
            h.set_entry_type(tar::EntryType::Symlink);
            h.set_link_name("../../outside").unwrap();
        }
        h.set_cksum();
        tar.append(&h, &vec![0u8; 65536][..]).unwrap();
    }
    tar.into_inner().unwrap().finish().unwrap()
}

fn wait(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "timeout");
        thread::sleep(Duration::from_millis(10));
    }
}

struct Server {
    listener: TcpListener,
    root: PathBuf,
    body: Vec<u8>,
    part: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Server {
    fn new(bad: Option<&str>) -> (Self, PluginShared) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let root =
            std::env::temp_dir().join(format!("piano-{}-{}", std::process::id(), addr.port()));
        fs::create_dir(&root).unwrap();
        let shared = PluginShared::with_root(root.clone());
        let body = archive(bad);
        let mut p = parse(BUILTIN).unwrap().remove(0);
        p.url = format!("http://{addr}/pack");
        p.bytes = Some(body.len() as u64);
        p.sha256 = format!("{:x}", Sha256::digest(&body));
        let part = root.join(format!(".salamander-{}.tar.gz.part", p.commit));
        shared.downloads.state.lock().packs = vec![p];
        (
            Self {
                listener,
                root,
                body,
                part,
            },
            shared,
        )
    }

    fn reply(&self, range: Option<usize>, refuse: bool, stall: bool) -> TcpStream {
        let mut client = None;
        wait(|| {
            client = self.listener.accept().ok();
            client.is_some()
        });
        let (mut stream, _) = client.unwrap();
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            let mut b = [0];
            stream.read_exact(&mut b).unwrap();
            request.push(b[0]);
        }
        let request = String::from_utf8(request).unwrap().to_lowercase();
        let len = self.body.len();
        let mut start = 0;
        if let Some(n) = range {
            assert!(request.contains(&format!("range: bytes={n}-")), "{request}");
            if !refuse {
                start = n;
            }
        } else {
            assert!(!request.contains("range:"));
        }
        let status = if start == 0 {
            "200 OK".into()
        } else {
            format!(
                "206 Partial Content\r\nContent-Range: bytes {start}-{}/{len}",
                len - 1
            )
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            len - start
        )
        .unwrap();
        let sent = stream.write_all(&self.body[start..if stall { 65536 } else { len }]);
        // A refused range still gets the whole body, as from a real server: curl
        // 8.5 (Ubuntu 24.04) notices the refusal only there. It may hang up midway.
        assert!(refuse || sent.is_ok(), "{sent:?}");
        stream
    }
}

/// The other side is gone. Windows reports a killed process as a reset.
fn hung_up(stream: &mut TcpStream) -> bool {
    match stream.read(&mut [0]) {
        Ok(n) => n == 0,
        Err(e) => e.kind() == io::ErrorKind::ConnectionReset,
    }
}

fn start(s: &PluginShared) {
    handle(s, "packs", "set", json!({"download":"salamander"})).unwrap();
}

fn done(s: &PluginShared) -> Option<String> {
    wait(|| s.downloads.snapshot().active.is_none());
    crate::loader_step(s);
    s.downloads.snapshot().error
}

#[test]
fn compiled_catalog() {
    let packs = parse(BUILTIN).unwrap();
    assert!(packs.iter().any(|p| p.default && p.id == "salamander"));
    assert_eq!(
        packs.len(),
        serde_json::from_str::<Value>(BUILTIN).unwrap()["packs"]
            .as_array()
            .unwrap()
            .len()
    );
}

#[test]
fn rejects_entire_bad_catalog() {
    let mut c: Value = serde_json::from_str(BUILTIN).unwrap();
    for (field, bad) in [
        ("url", json!("http://localhost")),
        ("url", json!("https:///no-host")),
        ("strip_components", json!(0)),
        ("sha256", json!("x".repeat(64))),
        ("sha256", json!("ab")),
    ] {
        let mut invalid = c.clone();
        invalid["packs"][1][field] = bad;
        assert!(parse(&invalid.to_string()).is_err(), "{field}");
    }
    for key in ["id", "folder", "commit"] {
        for name in [
            "", ".a", "..", "a..b", "a/b", "a\\b", "a:b", "x|", "a?", "*", "<", ">", "a\"",
            "con.txt", "COM1", "x.",
        ] {
            let mut invalid = c.clone();
            invalid["packs"][1][key] = json!(name);
            assert!(parse(&invalid.to_string()).is_err(), "{key} {name}");
        }
    }
    c["schema"] = json!(2);
    assert!(parse(&c.to_string()).is_err());
}

#[test]
fn cache_and_fallback() {
    let (server, _) = Server::new(None);
    let cache = server.root.join(CACHE);
    fs::write(&cache, BUILTIN.replace("Yamaha C5", "Cached")).unwrap();
    assert!(Downloads::new(&server.root).snapshot().packs[0]
        .about
        .contains("Cached"));
    let old = BUILTIN.replace("Yamaha C5", "Cached").replace("\"checked\": \"20", "\"checked\": \"19");
    fs::write(&cache, old).unwrap();
    let state = Downloads::new(&server.root).snapshot();
    assert!(state.error.is_none() && state.packs[0].about.contains("Yamaha C5"));
    fs::write(cache, "bad").unwrap();
    let state = Downloads::new(&server.root).snapshot();
    assert!(state.error.is_some() && state.packs[0].about.contains("Yamaha C5"));
}

#[test]
fn success_selects_and_reports_installed() {
    let _slot = SLOT.lock();
    let (server, s) = Server::new(None);
    let (old, busy) = (server.root.join(".piano-salamander-1"), server.root.join(".piano-salamander-2"));
    fs::create_dir(&old).unwrap();
    fs::create_dir(&busy).unwrap();
    let own = server.root.join(".piano-salamander-backup");
    fs::create_dir(&own).unwrap();
    // Windows does not open a folder as a file, so nothing is backdated there.
    #[cfg(unix)]
    let long_ago = std::time::SystemTime::now() - Duration::from_secs(7200);
    #[cfg(unix)]
    for dir in [&old, &own] {
        fs::File::open(dir).unwrap().set_modified(long_ago).unwrap();
    }
    start(&s);
    server.reply(None, false, false);
    assert_eq!(done(&s), None);
    let path = server
        .root
        .join("SalamanderGrandPiano/sub/Salamander Grand Piano V3.sfz");
    assert!(path.exists() && !server.part.exists());
    assert!(own.exists() && busy.exists() && old.exists() != cfg!(unix));
    assert_eq!(*s.requested_path.lock(), Some(path));
    assert_eq!(
        handle(&s, "packs", "get", Value::Null).unwrap()["packs"][0]["status"],
        "installed"
    );
    start(&s);
    assert_eq!(done(&s), None);
}

#[test]
fn mismatch_deletes_partial() {
    let _slot = SLOT.lock();
    let (server, s) = Server::new(None);
    s.downloads.state.lock().packs[0].sha256 = "0".repeat(64);
    start(&s);
    server.reply(None, false, false);
    assert!(done(&s).unwrap().contains("SHA256"));
    assert_eq!(server.root.read_dir().unwrap().count(), 0);
}

#[test]
fn unsafe_archive_cleans_stage() {
    let _slot = SLOT.lock();
    for bad in [
        "root/../evil.sfz",
        "root/link",
        "/absolute.sfz",
        "second/file",
    ] {
        let (server, s) = Server::new(Some(bad));
        start(&s);
        server.reply(None, false, false);
        let error = done(&s).unwrap();
        assert!(
            error.contains(if bad.starts_with("second") {
                "one folder"
            } else {
                "Unsafe"
            }),
            "{error}"
        );
        assert!(server
            .root
            .read_dir()
            .unwrap()
            .all(|e| e.unwrap().path() == server.part));
    }
}

#[test]
fn incomplete_destination_is_untouched() {
    let _slot = SLOT.lock();
    let (server, s) = Server::new(None);
    let dir = server.root.join("SalamanderGrandPiano");
    fs::create_dir(&dir).unwrap();
    start(&s);
    assert!(done(&s).unwrap().contains("exists without an SFZ"));
    assert_eq!(dir.read_dir().unwrap().count(), 0);
}

#[test]
fn cancel_resume() {
    let _slot = SLOT.lock();
    let (server, s) = Server::new(None);
    start(&s);
    let mut stalled = server.reply(None, false, true);
    wait(|| s.downloads.snapshot().progress > 0.);
    let other = PluginShared::with_root(server.root.clone());
    assert!(other.downloads.start(Some("unknown")).is_err());
    other.downloads.state.lock().packs = s.downloads.snapshot().packs;
    assert!(other.downloads.start(Some("salamander")).is_err());
    handle(&s, "packs", "set", json!({"cancel":true})).unwrap();
    assert_eq!(done(&s), None);
    assert!(hung_up(&mut stalled));
    let offset = server.part.metadata().unwrap().len() as usize;
    assert!(offset > 0);
    start(&s);
    server.reply(Some(offset), false, false);
    assert_eq!(done(&s), None);
}

#[test]
fn range_refused_restarts() {
    let _slot = SLOT.lock();
    let (server, s) = Server::new(None);
    fs::write(&server.part, b"junk").unwrap();
    start(&s);
    server.reply(Some(4), true, false);
    server.reply(None, false, false);
    assert_eq!(done(&s), None);
}

#[test]
fn dropping_shared_stops_curl() {
    let _slot = SLOT.lock();
    let (server, s) = Server::new(None);
    start(&s);
    let mut stalled = server.reply(None, false, true);
    wait(|| s.downloads.snapshot().progress > 0.);
    // The loader or the bus thread may hold the state while the host unloads.
    let held = s.inner.clone();
    drop(s);
    assert!(held.downloads.start(Some("salamander")).is_err());
    assert!(!BUSY.load(SeqCst));
    assert!(hung_up(&mut stalled));
    assert!(server.part.exists());
}

#[test]
fn complete_part_installs_without_a_request() {
    let _slot = SLOT.lock();
    let (server, s) = Server::new(None);
    fs::write(&server.part, &server.body).unwrap();
    start(&s);
    // Nobody answers on the socket: a request would time out here.
    assert_eq!(done(&s), None);
    assert!(server.root.join("SalamanderGrandPiano/A.sfz").exists());
}

/// The real thing, by hand: `cargo test -p superduper-piano live -- --ignored`.
/// Refreshes the catalog and installs the two smallest packs (~35 MB) into a
/// temporary folder.
#[test]
#[ignore = "goes online"]
fn live_refresh_and_two_small_packs() {
    let _slot = SLOT.lock();
    let root = std::env::temp_dir().join(format!("piano-live-{}", std::process::id()));
    let s = PluginShared::with_root(root.clone());
    let idle = |s: &PluginShared| {
        while s.downloads.snapshot().active.is_some() {
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(s.downloads.snapshot().error, None);
        crate::loader_step(s);
    };
    s.downloads.start(None).unwrap();
    idle(&s);
    assert!(root.join(CACHE).exists());
    for id in ["jrhodes3c", "e-pianos"] {
        s.downloads.start(Some(id)).unwrap();
        idle(&s);
        let picked = s.requested_path.lock().take().expect("selected");
        println!("{id}: {}", picked.display());
        let inst = crate::load_instrument(&picked, 4, None).expect("loads");
        assert!(inst.missing.is_empty() && !inst.def.regions.is_empty(), "{id}");
    }
    fs::remove_dir_all(root).unwrap();
}

// Elsewhere `publish` is a plain rename, which may replace an empty folder.
#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn publication_refuses_existing_empty_directory() {
    let (server, _) = Server::new(None);
    let source = server.root.join("source");
    let dest = server.root.join("dest");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&dest).unwrap();
    assert!(publish(&source, &dest).is_err());
    assert!(source.is_dir());
}

#[test]
fn disk_full_message_survives_archive_context() {
    let error = io::Error::new(io::ErrorKind::StorageFull, "failed to unpack sample");
    assert!(error_line(error).contains("free disk space"));
}
