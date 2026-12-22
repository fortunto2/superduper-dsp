//! The one way a plugin reaches the internet, and only after the user clicked.
//!
//! Plugins make no network call on their own (Rustam, 2026-12-22: privacy
//! first). A button — "Check for updates", "Get piano" — may; it goes through
//! the system `curl`, which macOS, Windows 10+ and Linux all ship, so no HTTP
//! client or TLS stack is linked into the plugin binaries.
//!
//! Every call blocks: run it on a worker thread, never the GUI or audio one.

use std::process::{Command, Stdio};

/// A `curl` command for `url` with the rules every request shares: HTTPS only
/// (plain HTTP to loopback is allowed, for tests), redirects stay on the same
/// protocol, the user's `.curlrc` is ignored, HTTP errors fail, a generic
/// User-Agent, no console window on Windows. The caller adds output and limits.
pub fn curl(url: &str) -> Result<Command, String> {
    let proto = if url.starts_with("https://") {
        "=https"
    } else if url.starts_with("http://127.0.0.1:") {
        "=http"
    } else {
        return Err(format!("refused: {url} is not https"));
    };
    let mut c = Command::new("curl");
    // `-q` only counts as the first argument.
    c.args(["-q", "-fsSL", "--proto", proto, "--proto-redir", proto]);
    c.args(["--connect-timeout", "10", "-A", "superduper-dsp", "--url", url]);
    c.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    Ok(c)
}

/// GET a small text document (a JSON catalog, a release record).
pub fn text(url: &str, max_secs: u32, max_bytes: usize) -> Result<String, String> {
    let out = curl(url)?
        .args(["--max-time", &max_secs.to_string()])
        .args(["--max-filesize", &max_bytes.to_string()])
        .output()
        .map_err(|e| format!("curl did not start: {e}"))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(why.lines().last().unwrap_or("download failed").trim().to_string());
    }
    if out.stdout.len() > max_bytes {
        return Err("the answer is too large".into());
    }
    String::from_utf8(out.stdout).map_err(|_| "the answer is not text".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn only_https_or_loopback_is_asked() {
        for bad in ["http://example.com/x", "file:///etc/passwd", "ftp://example.com", "-o/tmp/x"] {
            assert!(curl(bad).is_err(), "{bad} must be refused");
        }
        assert!(curl("https://example.com").is_ok());
    }

    #[test]
    fn text_returns_the_body_and_an_http_error_is_an_error() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://127.0.0.1:{}/", server.local_addr().expect("addr").port());
        let h = std::thread::spawn(move || {
            for reply in ["HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi",
                          "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"] {
                let (mut s, _) = server.accept().expect("accept");
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                s.write_all(reply.as_bytes()).expect("reply");
            }
        });
        assert_eq!(text(&url, 5, 100).as_deref(), Ok("hi"));
        assert!(text(&url, 5, 100).is_err());
        h.join().expect("server");
    }
}
