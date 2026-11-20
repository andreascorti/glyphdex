//! MCP over local HTTP (ADR 0012): the "Streamable HTTP" transport reduced to
//! what a tools-only, stateless server needs. One endpoint, `POST /mcp`, takes
//! one JSON-RPC message and answers with one JSON body (or `202` for a
//! notification). No sessions, no SSE stream (`GET` answers `405`, which the
//! spec allows).
//!
//! The listener is loopback only and every request is checked, in this order:
//! `Host` must be a loopback name with our port (DNS rebinding), `Origin`, when
//! present, must be a loopback origin, and `Authorization: Bearer <token>` must
//! match. Only std is used: a small hand written HTTP/1.1 subset, one request
//! per connection.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::protocol::Server;

/// Largest request body accepted.
const MAX_BODY: usize = 4 * 1024 * 1024;
/// Largest request head (request line and headers).
const MAX_HEAD: usize = 16 * 1024;
/// Connections handled at once; more are answered `503`.
const MAX_CONNECTIONS: usize = 16;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

pub struct HttpConfig {
    /// Loopback port; `0` picks a free one (tests).
    pub port: u16,
    /// The bearer token every request must carry. Must not be empty.
    pub token: String,
}

/// A running server. Dropping it stops the listener and waits for it.
pub struct Handle {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Handle {
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Bind `127.0.0.1:port` and serve `server` on a background thread.
pub fn start(server: Server, config: HttpConfig) -> std::io::Result<Handle> {
    if config.token.is_empty() {
        return Err(std::io::Error::other("an empty token would allow anyone"));
    }
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, config.port))?;
    listener.set_nonblocking(true)?;
    let addr = listener.local_addr()?;
    let stop = Arc::new(AtomicBool::new(false));
    let shared = Arc::new(Shared {
        server: Mutex::new(server),
        token: config.token,
        port: addr.port(),
        active: AtomicUsize::new(0),
    });
    let flag = stop.clone();
    let thread = std::thread::spawn(move || accept_loop(listener, shared, flag));
    Ok(Handle {
        addr,
        stop,
        thread: Some(thread),
    })
}

struct Shared {
    server: Mutex<Server>,
    token: String,
    port: u16,
    active: AtomicUsize,
}

fn accept_loop(listener: TcpListener, shared: Arc<Shared>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                if shared.active.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                    shared.active.fetch_sub(1, Ordering::SeqCst);
                    let _ = respond(&stream, 503, "Service Unavailable", &[], b"");
                    continue;
                }
                let shared = shared.clone();
                std::thread::spawn(move || {
                    let _ = handle(&stream, &shared);
                    shared.active.fetch_sub(1, Ordering::SeqCst);
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

enum ReadError {
    Io,
    Status(u16, &'static str),
}

fn read_request(mut stream: &TcpStream) -> Result<Request, ReadError> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if buf.len() > MAX_HEAD {
            return Err(ReadError::Status(431, "Request Header Fields Too Large"));
        }
        let n = stream.read(&mut chunk).map_err(|_| ReadError::Io)?;
        if n == 0 {
            return Err(ReadError::Io);
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = std::str::from_utf8(&buf[..head_end])
        .map_err(|_| ReadError::Status(400, "Bad Request"))?
        .to_string();
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or("").split(' ');
    let (Some(method), Some(path), Some(version)) = (first.next(), first.next(), first.next())
    else {
        return Err(ReadError::Status(400, "Bad Request"));
    };
    if !version.starts_with("HTTP/1.") {
        return Err(ReadError::Status(400, "Bad Request"));
    }
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let mut req = Request {
        method: method.to_string(),
        path: path.to_string(),
        headers,
        body: Vec::new(),
    };
    if req.header("transfer-encoding").is_some() {
        return Err(ReadError::Status(411, "Length Required"));
    }
    let len = match req.header("content-length") {
        None => 0,
        Some(v) => v
            .parse::<usize>()
            .map_err(|_| ReadError::Status(400, "Bad Request"))?,
    };
    let mut body = buf[head_end + 4..].to_vec();
    if len > MAX_BODY {
        // Read what the client is still sending (bounded) so the refusal
        // arrives instead of a connection reset.
        let mut left = len.min(2 * MAX_BODY).saturating_sub(body.len());
        while left > 0 {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => left = left.saturating_sub(n),
            }
        }
        return Err(ReadError::Status(413, "Payload Too Large"));
    }
    while body.len() < len {
        let n = stream.read(&mut chunk).map_err(|_| ReadError::Io)?;
        if n == 0 {
            return Err(ReadError::Io);
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(len);
    req.body = body;
    Ok(req)
}

fn respond(
    mut stream: &TcpStream,
    code: u16,
    reason: &str,
    extra: &[(&str, &str)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\n",
        body.len()
    );
    if !body.is_empty() {
        head.push_str("Content-Type: application/json\r\n");
    }
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("Cache-Control: no-store\r\nConnection: close\r\n\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

/// `host` or `host:port` of a loopback name with our port.
fn host_ok(host: &str, port: u16) -> bool {
    let want = [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ];
    want.iter().any(|w| w.eq_ignore_ascii_case(host))
}

/// An `Origin` header from a page served by this machine.
fn origin_ok(origin: &str) -> bool {
    let rest = origin
        .strip_prefix("http://")
        .or_else(|| origin.strip_prefix("https://"));
    let Some(rest) = rest else { return false };
    let host = rest.split(':').next().unwrap_or("");
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || rest.starts_with("[::1]")
}

/// Compare without stopping at the first difference.
fn token_ok(given: &str, token: &str) -> bool {
    let (a, b) = (given.as_bytes(), token.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

fn handle(stream: &TcpStream, shared: &Shared) -> std::io::Result<()> {
    // A socket accepted from a non-blocking listener is non-blocking on macOS.
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let req = match read_request(stream) {
        Ok(r) => r,
        Err(ReadError::Io) => return Ok(()),
        Err(ReadError::Status(code, reason)) => {
            return respond(stream, code, reason, &[], b"");
        }
    };
    if !req.header("host").is_some_and(|h| host_ok(h, shared.port)) {
        return respond(stream, 403, "Forbidden", &[], b"");
    }
    if req.header("origin").is_some_and(|o| !origin_ok(o)) {
        return respond(stream, 403, "Forbidden", &[], b"");
    }
    let bearer = req.header("authorization").and_then(|v| {
        v.strip_prefix("Bearer ")
            .or_else(|| v.strip_prefix("bearer "))
    });
    if !bearer.is_some_and(|t| token_ok(t.trim(), &shared.token)) {
        return respond(
            stream,
            401,
            "Unauthorized",
            &[("WWW-Authenticate", "Bearer")],
            b"",
        );
    }
    if req.path != "/mcp" {
        return respond(stream, 404, "Not Found", &[], b"");
    }
    if req.method != "POST" {
        return respond(stream, 405, "Method Not Allowed", &[("Allow", "POST")], b"");
    }
    let Ok(line) = std::str::from_utf8(&req.body) else {
        return respond(stream, 400, "Bad Request", &[], b"");
    };
    // The server answers one message per line; a JSON body holds no raw
    // newline outside strings, so collapse whitespace-only structure first.
    let compact = match serde_json::from_str::<serde_json::Value>(line) {
        Ok(v) if v.is_object() => v.to_string(),
        Ok(_) => return respond(stream, 400, "Bad Request", &[], b""),
        Err(_) => line.replace(['\r', '\n'], " "),
    };
    let reply = match shared.server.lock() {
        Ok(mut s) => s.handle_line(&compact),
        Err(_) => return respond(stream, 500, "Internal Server Error", &[], b""),
    };
    match reply {
        Some(body) => respond(stream, 200, "OK", &[], body.as_bytes()),
        None => respond(stream, 202, "Accepted", &[], b""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::Tools;
    use serde_json::{Value, json};

    const TOKEN: &str = "s3cret";

    fn serve() -> (tempfile::TempDir, Handle) {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.md"), "# A\n").unwrap();
        let v = glyphdex_core::Vault::open(d.path()).unwrap();
        let h = start(
            Server::new(Tools::new(v, false)),
            HttpConfig {
                port: 0,
                token: TOKEN.into(),
            },
        )
        .unwrap();
        (d, h)
    }

    /// Send a raw request, return (status, body).
    fn raw(h: &Handle, head: &str, body: &str) -> (u16, String) {
        let mut s = TcpStream::connect(h.addr()).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let req = format!("{head}\r\nContent-Length: {}\r\n\r\n{body}", body.len());
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        let _ = s.read_to_string(&mut out);
        let code = out.split(' ').nth(1).unwrap().parse().unwrap();
        let body = out.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
        (code, body)
    }

    fn post(h: &Handle, extra: &str, body: &Value) -> (u16, String) {
        let port = h.addr().port();
        raw(
            h,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json{extra}"
            ),
            &body.to_string(),
        )
    }

    #[test]
    fn serves_the_same_tools_as_stdio() {
        let (d, h) = serve();
        let (code, body) = post(
            &h,
            "",
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        );
        assert_eq!(code, 200);
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["result"]["serverInfo"]["name"], "glyphdex");
        let (code, body) = post(
            &h,
            "",
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        );
        assert_eq!((code, body.as_str()), (202, ""));
        let (_, body) = post(
            &h,
            "",
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        );
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["result"]["tools"].as_array().unwrap().len(), 16);
        let (_, body) = post(
            &h,
            "",
            &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"create_note","arguments":{"path":"B","content":"# B"}}}),
        );
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["result"]["isError"], false);
        assert!(d.path().join("B.md").exists());
    }

    #[test]
    fn refuses_without_the_token_or_from_another_host_or_origin() {
        let (_d, h) = serve();
        let port = h.addr().port();
        let body = json!({"jsonrpc":"2.0","id":1,"method":"ping"}).to_string();
        let call = |head: String| raw(&h, &head, &body).0;
        let good = format!(
            "POST /mcp HTTP/1.1\r\nHost: localhost:{port}\r\nAuthorization: Bearer {TOKEN}"
        );
        assert_eq!(call(good.clone()), 200);
        // No token, wrong token, other scheme.
        assert_eq!(
            call(format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}")),
            401
        );
        assert_eq!(
            call(format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer nope"
            )),
            401
        );
        assert_eq!(
            call(format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Basic {TOKEN}"
            )),
            401
        );
        // DNS rebinding: a foreign Host, even with the right token.
        assert_eq!(
            call(format!(
                "POST /mcp HTTP/1.1\r\nHost: evil.example:{port}\r\nAuthorization: Bearer {TOKEN}"
            )),
            403
        );
        assert_eq!(
            call(format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:1\r\nAuthorization: Bearer {TOKEN}"
            )),
            403
        );
        // A web page on another origin.
        assert_eq!(call(format!("{good}\r\nOrigin: https://evil.example")), 403);
        assert_eq!(
            call(format!("{good}\r\nOrigin: http://localhost:3000")),
            200
        );
    }

    #[test]
    fn only_post_to_mcp_and_bad_input_is_rejected() {
        let (_d, h) = serve();
        let port = h.addr().port();
        let auth = format!("Host: 127.0.0.1:{port}\r\nAuthorization: Bearer {TOKEN}");
        assert_eq!(raw(&h, &format!("GET /mcp HTTP/1.1\r\n{auth}"), "").0, 405);
        assert_eq!(
            raw(&h, &format!("DELETE /mcp HTTP/1.1\r\n{auth}"), "").0,
            405
        );
        assert_eq!(
            raw(&h, &format!("POST /other HTTP/1.1\r\n{auth}"), "{}").0,
            404
        );
        let (code, body) = raw(&h, &format!("POST /mcp HTTP/1.1\r\n{auth}"), "{not json");
        assert_eq!(code, 200, "a parse error is a JSON-RPC error");
        assert!(body.contains("-32700"), "{body}");
        assert_eq!(
            raw(&h, &format!("POST /mcp HTTP/1.1\r\n{auth}"), "[]").0,
            400
        );
        let big = "x".repeat(MAX_BODY + 1);
        assert_eq!(
            raw(&h, &format!("POST /mcp HTTP/1.1\r\n{auth}"), &big).0,
            413
        );
        assert_eq!(
            raw(
                &h,
                &format!("POST /mcp HTTP/1.1\r\n{auth}\r\nTransfer-Encoding: chunked"),
                ""
            )
            .0,
            411
        );
    }

    #[test]
    fn dropping_the_handle_frees_the_port_and_an_empty_token_is_refused() {
        let (_d, h) = serve();
        let addr = h.addr();
        drop(h);
        assert!(TcpListener::bind(addr).is_ok(), "port is free again");
        let d = tempfile::tempdir().unwrap();
        let v = glyphdex_core::Vault::open(d.path()).unwrap();
        assert!(
            start(
                Server::new(Tools::new(v, true)),
                HttpConfig {
                    port: 0,
                    token: String::new()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn token_compare_and_host_origin_rules() {
        assert!(token_ok("abc", "abc"));
        assert!(!token_ok("abc", "abd") && !token_ok("ab", "abc") && !token_ok("", "abc"));
        assert!(host_ok("LOCALHOST:5", 5) && !host_ok("localhost", 5));
        assert!(origin_ok("http://127.0.0.1:9") && origin_ok("http://[::1]:9"));
        assert!(!origin_ok("null") && !origin_ok("http://localhost.evil.com"));
    }
}
