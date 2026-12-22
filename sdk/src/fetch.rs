//! The one way a plugin reaches the internet, and only after the user clicked.
//!
//! Plugins make no network call on their own (Rustam, 2026-12-22: privacy
//! first). A button — "Check for updates", "Get piano" — may; it goes through
//! the system `curl`, which macOS, Windows 10+ and Linux all ship, so no HTTP
//! client or TLS stack is linked into the plugin binaries.
//!
//! Poll the child or wait on a worker thread; never block the GUI or audio one.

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
    fn the_body_arrives_and_an_http_error_is_an_error() {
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
        let get = || curl(&url).expect("loopback").args(["--max-time", "5"]).output().expect("curl");
        let ok = get();
        assert!(ok.status.success());
        assert_eq!(ok.stdout, b"hi");
        assert!(!get().status.success());
        h.join().expect("server");
    }
}
