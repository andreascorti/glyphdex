//! Network access. Requests go through the `curl` that ships with macOS: one
//! TLS stack less, and resume and conditional requests for free (ADR 0015).
//! The `Fetcher` trait keeps everything else testable without a network.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::error::{Error, Result};
use crate::manifest::url_allowed;

/// A manifest or signature larger than this is refused.
pub const SMALL_BODY_MAX: u64 = 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Fetched {
    NotModified,
    Body {
        bytes: Vec<u8>,
        etag: Option<String>,
    },
}

pub trait Fetcher {
    /// GET a small document, with `If-None-Match` when `etag` is given.
    fn get(&self, url: &str, etag: Option<&str>) -> Result<Fetched>;
    /// Download `url` to `dest`, resuming a partial `<dest>.part` when possible.
    /// `progress(done, total)` is called now and then with `total` = `expected`.
    fn download(
        &self,
        url: &str,
        dest: &Path,
        expected: u64,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<()>;
}

pub struct CurlFetcher {
    curl: PathBuf,
}

impl Default for CurlFetcher {
    fn default() -> Self {
        CurlFetcher {
            curl: PathBuf::from("/usr/bin/curl"),
        }
    }
}

impl CurlFetcher {
    fn base(&self, url: &str) -> Result<Command> {
        if !url_allowed(url) {
            return Err(Error::Network(format!("url not allowed: {url}")));
        }
        let loopback = !url.starts_with("https://");
        let mut c = Command::new(&self.curl);
        c.args([
            "--silent",
            "--show-error",
            "--location",
            "--max-redirs",
            "5",
        ]);
        // Redirects may only stay on HTTPS, except for a local test server.
        c.args(["--proto", if loopback { "=https,http" } else { "=https" }]);
        c.args([
            "--proto-redir",
            if loopback { "=https,http" } else { "=https" },
        ]);
        c.args([
            "--user-agent",
            concat!("glyphdex-update/", env!("CARGO_PKG_VERSION")),
        ]);
        c.stdin(Stdio::null());
        Ok(c)
    }
}

impl Fetcher for CurlFetcher {
    fn get(&self, url: &str, etag: Option<&str>) -> Result<Fetched> {
        let dir = scratch_dir()?;
        let (body_path, head_path) = (dir.join("body"), dir.join("head"));
        let mut c = self.base(url)?;
        c.args(["--max-time", "30", "--max-filesize"])
            .arg(SMALL_BODY_MAX.to_string());
        c.arg("--output").arg(&body_path);
        c.arg("--dump-header").arg(&head_path);
        c.args(["--write-out", "%{http_code}"]);
        if let Some(etag) = etag.filter(|e| !e.contains(['\r', '\n'])) {
            c.arg("--header").arg(format!("If-None-Match: {etag}"));
        }
        c.arg(url);
        let out = c
            .output()
            .map_err(|e| Error::Network(format!("curl: {e}")))?;
        let code = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let result = if !out.status.success() {
            Err(Error::Network(
                String::from_utf8_lossy(&out.stderr).trim().to_string(),
            ))
        } else if code == "304" {
            Ok(Fetched::NotModified)
        } else if code == "200" {
            let bytes = std::fs::read(&body_path)?;
            let head = std::fs::read_to_string(&head_path).unwrap_or_default();
            Ok(Fetched::Body {
                bytes,
                etag: last_header(&head, "etag"),
            })
        } else {
            Err(Error::Network(format!("HTTP {code} for {url}")))
        };
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    fn download(
        &self,
        url: &str,
        dest: &Path,
        expected: u64,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<()> {
        let part = part_path(dest);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if have > expected {
            std::fs::remove_file(&part)?;
        }
        let mut resumed = have > 0 && have <= expected;
        loop {
            let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
            if have != expected {
                let status = self.run_download(url, &part, expected, resumed, progress)?;
                if !status && resumed {
                    // The server refused the range: start again from zero.
                    let _ = std::fs::remove_file(&part);
                    resumed = false;
                    continue;
                }
                if !status {
                    return Err(Error::Network(format!("download of {url} failed")));
                }
            }
            break;
        }
        let got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if got != expected {
            let _ = std::fs::remove_file(&part);
            return Err(Error::Integrity(format!(
                "expected {expected} bytes, got {got}"
            )));
        }
        progress(expected, expected);
        std::fs::rename(&part, dest)?;
        Ok(())
    }
}

impl CurlFetcher {
    /// Runs curl and reports progress by watching the partial file grow.
    /// Returns whether curl succeeded.
    fn run_download(
        &self,
        url: &str,
        part: &Path,
        expected: u64,
        resume: bool,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<bool> {
        let mut c = self.base(url)?;
        c.args([
            "--fail",
            "--connect-timeout",
            "20",
            "--speed-time",
            "30",
            "--speed-limit",
            "1",
        ]);
        if resume {
            c.args(["--continue-at", "-"]);
        }
        c.arg("--output").arg(part).arg(url);
        c.stdout(Stdio::null()).stderr(Stdio::null());
        let mut child = c
            .spawn()
            .map_err(|e| Error::Network(format!("curl: {e}")))?;
        let mut last = u64::MAX;
        loop {
            let size = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0);
            if size != last {
                progress(size.min(expected), expected);
                last = size;
            }
            match child.try_wait()? {
                Some(status) => return Ok(status.success()),
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        }
    }
}

pub fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

/// The value of the last header called `name` (the last response after redirects).
fn last_header(head: &str, name: &str) -> Option<String> {
    head.lines()
        .filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case(name)
                .then(|| v.trim().to_string())
        })
        .next_back()
}

fn scratch_dir() -> Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "glyphdex-update-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// A one thread HTTP server: `/doc` (ETag "v1", 304 when matched), `/file`
    /// (with Range support unless `ranges` is false) and 404 otherwise.
    fn serve(file: Vec<u8>, ranges: bool) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                let lower = req.to_ascii_lowercase();
                let resp: Vec<u8> = if path == "/doc" {
                    if lower.contains("if-none-match: \"v1\"") {
                        b"HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    } else {
                        b"HTTP/1.1 200 OK\r\nETag: \"v1\"\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec()
                    }
                } else if path == "/file" {
                    let start = lower
                        .lines()
                        .find_map(|l| l.strip_prefix("range: bytes="))
                        .and_then(|r| r.split('-').next()?.parse::<usize>().ok())
                        .filter(|_| ranges);
                    match start {
                        Some(st) => {
                            let body = &file[st..];
                            let mut r = format!(
                                "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {st}-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                file.len() - 1, file.len(), body.len()
                            ).into_bytes();
                            r.extend_from_slice(body);
                            r
                        }
                        None => {
                            let mut r = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                file.len()
                            ).into_bytes();
                            r.extend_from_slice(&file);
                            r
                        }
                    }
                } else {
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_vec()
                };
                let _ = s.write_all(&resp);
            }
        });
        format!("http://127.0.0.1:{}", addr.port())
    }

    #[test]
    fn get_with_etag_and_304() {
        let base = serve(vec![], true);
        let f = CurlFetcher::default();
        let first = f.get(&format!("{base}/doc"), None).unwrap();
        assert_eq!(
            first,
            Fetched::Body {
                bytes: b"hello".to_vec(),
                etag: Some("\"v1\"".into())
            }
        );
        assert_eq!(
            f.get(&format!("{base}/doc"), Some("\"v1\"")).unwrap(),
            Fetched::NotModified
        );
        assert!(f.get(&format!("{base}/missing"), None).is_err());
    }

    #[test]
    fn refuses_plain_http_to_other_hosts() {
        assert!(
            CurlFetcher::default()
                .get("http://example.com/x", None)
                .is_err()
        );
    }

    #[test]
    fn download_reports_progress_and_resumes() {
        let data: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        let base = serve(data.clone(), true);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("a.bin");
        // A partial file from an interrupted earlier attempt.
        std::fs::write(part_path(&dest), &data[..70_000]).unwrap();
        let mut seen = Vec::new();
        CurlFetcher::default()
            .download(
                &format!("{base}/file"),
                &dest,
                data.len() as u64,
                &mut |d, t| seen.push((d, t)),
            )
            .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data);
        assert_eq!(*seen.last().unwrap(), (200_000, 200_000));
        assert!(!part_path(&dest).exists());
    }

    #[test]
    fn download_restarts_when_the_server_ignores_ranges() {
        let data: Vec<u8> = (0..50_000u32).map(|i| (i % 7) as u8).collect();
        let base = serve(data.clone(), false);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("a.bin");
        std::fs::write(part_path(&dest), &data[..10_000]).unwrap();
        CurlFetcher::default()
            .download(
                &format!("{base}/file"),
                &dest,
                data.len() as u64,
                &mut |_, _| {},
            )
            .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), data);
    }

    #[test]
    fn download_with_wrong_size_fails_and_leaves_nothing() {
        let base = serve(vec![1; 100], true);
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("a.bin");
        let err = CurlFetcher::default()
            .download(&format!("{base}/file"), &dest, 999, &mut |_, _| {})
            .unwrap_err();
        assert!(matches!(err, Error::Integrity(_)));
        assert!(!dest.exists() && !part_path(&dest).exists());
    }
}
