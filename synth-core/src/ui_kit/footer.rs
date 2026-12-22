//! The strip at the bottom of every plugin window: which release this is, and
//! whether a newer one exists.
//!
//! No network call happens by itself (Rustam, 2026-12-22: privacy first; this
//! replaced a planned daily check). A click on "Check for updates" makes one
//! GET of GitHub's latest-release record, with no id and no body. The answer
//! is kept in `~/.superduper-dsp/update.json`, so one click in one plugin
//! informs every SuperDuper window; reading that file is all they do.
//! Nothing is downloaded: the notice links to the release page.
//!
//! The request is a child process polled once a frame, not a thread: a host
//! may unload the plugin's dylib while it runs, and a thread would then
//! execute unmapped code.

use std::path::{Path, PathBuf};
use std::process::Child;

use egui::RichText;
use parking_lot::Mutex;

use super::tokens;

const LATEST_API: &str = "https://api.github.com/repos/fortunto2/superduper-dsp/releases/latest";
/// Compiled in: a link never comes from the answer.
const RELEASE_PAGE: &str = "https://github.com/fortunto2/superduper-dsp/releases/latest";
const HEIGHT: f32 = 20.0;

/// The release this binary was built as; `None` in a local build. The release
/// scripts set `SDSP_RELEASE_VERSION` for the plugin build.
const THIS_RELEASE: Option<&str> = option_env!("SDSP_RELEASE_VERSION");

type Version = (u32, u32, u32);

/// `v0.21.3` / `0.21.3` → numbers; anything else (a pre-release, HTML) is refused.
fn parse_version(s: &str) -> Option<Version> {
    let mut it = s.trim().trim_start_matches('v').split('.').map(|p| p.parse::<u32>().ok());
    let v = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(v)
}

/// The version named by a GitHub release record, or by our own cache file.
fn latest_in(json: &str) -> Option<Version> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    parse_version(v.get("tag_name")?.as_str()?)
}

fn read_latest(path: &Path) -> Option<Version> {
    latest_in(&std::fs::read_to_string(path).ok()?)
}

#[derive(Default)]
enum Check {
    #[default]
    Idle,
    Running { child: Child, answer: PathBuf },
    Failed,
    /// Asked in this session; `latest` is fresh.
    Done,
}

#[derive(Default)]
struct Updates {
    /// `None` until the cache file was looked at.
    loaded: bool,
    latest: Option<Version>,
    check: Check,
}

static UPDATES: Mutex<Updates> = Mutex::new(Updates { loaded: false, latest: None, check: Check::Idle });

impl Updates {
    fn start(&mut self, url: &str, answer: PathBuf) {
        if let Some(dir) = answer.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let child = superduper_dsp_sdk::fetch::curl(url).and_then(|mut c| {
            c.args(["--max-time", "15", "--max-filesize", "4000000", "-o"]).arg(&answer);
            c.stderr(std::process::Stdio::null());
            c.spawn().map_err(|e| e.to_string())
        });
        self.check = match child {
            Ok(child) => Check::Running { child, answer },
            Err(_) => Check::Failed,
        };
    }

    /// Collect a finished request. Never blocks.
    fn poll(&mut self, cache: &Path) {
        let Check::Running { child, answer } = &mut self.check else { return };
        let ok = match child.try_wait() {
            Ok(None) => return,
            Ok(Some(status)) => status.success(),
            Err(_) => false,
        };
        let latest = if ok { read_latest(answer) } else { None };
        let _ = std::fs::remove_file(answer);
        self.check = match latest {
            Some((a, b, c)) => {
                self.latest = latest;
                let _ = std::fs::write(cache, serde_json::json!({ "tag_name": format!("v{a}.{b}.{c}") }).to_string());
                Check::Done
            }
            None => Check::Failed,
        };
    }
}

/// The notice for a known latest release: `Some(text)` only when it is newer
/// than this build. A local build has no version to compare, so it stays quiet
/// until the user asks.
fn notice(this: Option<Version>, latest: Option<Version>, asked: bool) -> Option<String> {
    let (a, b, c) = latest?;
    match this {
        Some(t) if t < (a, b, c) => Some(format!("v{a}.{b}.{c} available")),
        None if asked => Some(format!("latest release: v{a}.{b}.{c}")),
        _ => None,
    }
}

/// Reserve the bottom strip of `ui` and draw the footer in it. Call it before
/// the window's own content, which then gets the height that is left.
pub fn footer(ui: &mut egui::Ui) {
    let t = tokens();
    let frame = egui::Frame::NONE;
    egui::TopBottomPanel::bottom(ui.id().with("sdsp_footer"))
        .frame(frame)
        .exact_height(HEIGHT)
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let small = |s: String| RichText::new(s).monospace().size(10.5);
                ui.label(small(THIS_RELEASE.map_or("local build".into(), |v| format!("v{v}"))).color(t.text3));
                let home = crate::gui::superduper_home();
                let cache = home.join("update.json");
                let mut u = UPDATES.lock();
                if !u.loaded {
                    u.loaded = true;
                    u.latest = read_latest(&cache);
                }
                u.poll(&cache);
                let asked = matches!(u.check, Check::Done);
                if let Some(text) = notice(THIS_RELEASE.and_then(parse_version), u.latest, asked) {
                    let r = ui.add(egui::Button::new(small(text).color(t.accent)).frame(false));
                    if r.on_hover_text(format!("Open {RELEASE_PAGE}")).clicked() {
                        crate::gui::open_url(RELEASE_PAGE);
                    }
                    return;
                }
                let label = match u.check {
                    Check::Running { .. } => {
                        ui.label(small("checking...".into()).color(t.text3));
                        return;
                    }
                    Check::Done => "up to date",
                    Check::Failed => "check failed, try again",
                    Check::Idle => "Check for updates",
                };
                let r = ui.add(egui::Button::new(small(label.into()).color(t.text2)).frame(false));
                if r.on_hover_text("Asks GitHub for the latest release number. Plugins never go online unless you click.").clicked() {
                    // Several plugin dylibs share one process: the static's address tells them apart.
                    let name = format!(".update-{}-{:p}.json", std::process::id(), &UPDATES);
                    u.start(LATEST_API, home.join(name));
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn versions_compare_as_numbers_and_junk_is_refused() {
        assert_eq!(parse_version("v0.21.3"), Some((0, 21, 3)));
        assert!(parse_version("0.21.10") > parse_version("0.21.9"));
        for bad in ["", "v1", "1.2", "1.2.3.4", "1.2.3-rc1", "<html>"] {
            assert_eq!(parse_version(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_notice_appears_only_for_a_newer_release() {
        let v = |c| Some((0, 21, c));
        assert_eq!(notice(v(2), v(3), false).as_deref(), Some("v0.21.3 available"));
        assert_eq!(notice(v(3), v(3), true), None);
        assert_eq!(notice(v(4), v(3), true), None, "a newer build than the release is not nagged");
        assert_eq!(notice(v(2), None, true), None);
        assert_eq!(notice(None, v(3), false), None, "a local build stays quiet");
        assert!(notice(None, v(3), true).is_some());
    }

    fn run_check(reply: &'static str) -> (Updates, Option<Version>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = server.local_addr().expect("addr").port();
        let dir = std::env::temp_dir().join(format!("sdsp-footer-{}-{port}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let h = std::thread::spawn(move || {
            let (mut s, _) = server.accept().expect("accept");
            let _ = s.read(&mut [0u8; 2048]);
            s.write_all(reply.as_bytes()).expect("reply");
        });
        let mut u = Updates::default();
        let cache = dir.join("update.json");
        u.start(&format!("http://127.0.0.1:{port}/"), dir.join("answer.json"));
        for _ in 0..500 {
            u.poll(&cache);
            if !matches!(u.check, Check::Running { .. }) { break; }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        h.join().expect("server");
        let cached = read_latest(&cache);
        assert!(!dir.join("answer.json").exists(), "the raw answer is not kept");
        std::fs::remove_dir_all(&dir).ok();
        (u, cached)
    }

    #[test]
    fn a_check_stores_the_version_for_every_other_window() {
        let (u, cached) = run_check("HTTP/1.1 200 OK\r\nContent-Length: 38\r\nConnection: close\r\n\r\n{\"tag_name\":\"v0.21.3\",\"body\":\"notes\"} ");
        assert!(matches!(u.check, Check::Done));
        assert_eq!(cached, Some((0, 21, 3)));
    }

    #[test]
    fn a_failed_check_says_so_and_writes_nothing() {
        let (u, cached) = run_check("HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        assert!(matches!(u.check, Check::Failed));
        assert_eq!(cached, None);
    }

    /// Drawing the window must not go online, and must leave the rest of the
    /// window the height above the strip.
    #[test]
    fn drawing_starts_no_request_and_reserves_the_bottom() {
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0))),
            ..Default::default()
        };
        let mut heights = (0.0, 0.0);
        for _ in 0..3 {
            let _ = ctx.run(input.clone(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    heights.0 = ui.available_height();
                    footer(ui);
                    heights.1 = ui.available_height();
                });
            });
        }
        assert!(matches!(UPDATES.lock().check, Check::Idle), "no click, no request");
        assert!(heights.0 - heights.1 >= HEIGHT, "content keeps clear of the strip: {heights:?}");
    }
}
