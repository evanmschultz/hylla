//! A W3C WebDriver session on a lane app built with the `wdio` feature, over plain HTTP/1.1 on
//! loopback. Only the requests the collector makes; every one bounded by the declared timeout.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

const SCRIPT_TIMEOUT_MARGIN: Duration = Duration::from_secs(5);

pub struct WebDriver {
    addr: SocketAddr,
    host: String,
    session: String,
    timeout: Duration,
}

impl WebDriver {
    /// Opens a session on the driver at `base`, `http://<host>:<port>`.
    pub fn open(base: &str, timeout: Duration) -> Result<Self> {
        let (host, port) = parse_base(base)?;
        let addr = (host.as_str(), port)
            .to_socket_addrs()
            .with_context(|| format!("resolving {base}"))?
            .next()
            .ok_or_else(|| anyhow!("{base} resolves to no address"))?;
        let mut wd = Self {
            addr,
            host: format!("{host}:{port}"),
            session: String::new(),
            timeout,
        };
        let reply = wd.call(
            "POST",
            "/session",
            Some(&json!({"capabilities": {"alwaysMatch": {}, "firstMatch": [{}]}})),
        )?;
        wd.session = reply
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("no session id from {base}: {reply}"))?
            .to_owned();
        let ms = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
        // A page script may run as long as one request may wait.
        wd.call(
            "POST",
            &format!("/session/{}/timeouts", wd.session),
            Some(&json!({"script": ms})),
        )?;
        Ok(wd)
    }

    pub fn close(&self) -> Result<()> {
        self.call("DELETE", &format!("/session/{}", self.session), None)
            .map(|_| ())
    }

    /// Runs `script` in the page and returns what it returns.
    pub fn run(&self, script: &str, args: &[Value]) -> Result<Value> {
        self.call(
            "POST",
            &format!("/session/{}/execute/sync", self.session),
            Some(&json!({"script": script, "args": args})),
        )
    }

    /// Runs `script`, which answers by calling its last argument.
    pub fn run_async(&self, script: &str, args: &[Value]) -> Result<Value> {
        self.call(
            "POST",
            &format!("/session/{}/execute/async", self.session),
            Some(&json!({"script": script, "args": args})),
        )
    }

    pub fn window_handles(&self) -> Result<Vec<String>> {
        let v = self.call(
            "GET",
            &format!("/session/{}/window/handles", self.session),
            None,
        )?;
        serde_json::from_value(v).context("window handles are not a list of strings")
    }

    pub fn switch_to(&self, handle: &str) -> Result<()> {
        self.call(
            "POST",
            &format!("/session/{}/window", self.session),
            Some(&json!({"handle": handle})),
        )
        .map(|_| ())
    }

    pub fn url(&self) -> Result<String> {
        let v = self.call("GET", &format!("/session/{}/url", self.session), None)?;
        v.as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("the current URL is not a string: {v}"))
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let body = body.map(Value::to_string).unwrap_or_default();
        let raw = self
            .exchange(method, path, &body)
            .with_context(|| format!("WebDriver {method} {path}"))?;
        let (status, payload) =
            parse_response(&raw).with_context(|| format!("WebDriver {method} {path}"))?;
        reply_value(status, &payload).with_context(|| format!("WebDriver {method} {path}"))
    }

    fn exchange(&self, method: &str, path: &str, body: &str) -> Result<Vec<u8>> {
        let mut s = TcpStream::connect_timeout(&self.addr, self.timeout)?;
        // Past the page script's own timeout, so a script that runs out is answered by the
        // driver's error, not lost to this socket's.
        s.set_read_timeout(Some(self.timeout + SCRIPT_TIMEOUT_MARGIN))?;
        s.set_write_timeout(Some(self.timeout))?;
        let head = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            self.host,
            body.len()
        );
        s.write_all(head.as_bytes())?;
        s.write_all(body.as_bytes())?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw)?;
        Ok(raw)
    }
}

fn parse_base(base: &str) -> Result<(String, u16)> {
    let rest = base
        .strip_prefix("http://")
        .ok_or_else(|| anyhow!("{base:?} is not an http:// WebDriver address"))?;
    let rest = rest.strip_suffix('/').unwrap_or(rest);
    let (host, port) = rest
        .rsplit_once(':')
        .ok_or_else(|| anyhow!("{base:?} names no port"))?;
    if host.is_empty() || rest.contains('/') {
        bail!("{base:?} is not http://<host>:<port>");
    }
    let port = port
        .parse()
        .with_context(|| format!("{base:?}: the port is not a number"))?;
    Ok((host.to_owned(), port))
}

/// The status and body of one HTTP/1.1 response read to its close.
pub(super) fn parse_response(raw: &[u8]) -> Result<(u16, Vec<u8>)> {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| anyhow!("the reply has no end of headers ({} bytes)", raw.len()))?;
    let head = std::str::from_utf8(&raw[..split]).context("the reply's headers are not UTF-8")?;
    let body = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| anyhow!("bad status line {status_line:?}"))?;
    let mut chunked = false;
    let mut length = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let (name, value) = (name.trim().to_ascii_lowercase(), value.trim());
        if name == "transfer-encoding" && value.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        } else if name == "content-length" {
            length = Some(
                value
                    .parse::<usize>()
                    .with_context(|| format!("bad content-length {value:?}"))?,
            );
        }
    }
    let body = if chunked {
        dechunk(body)?
    } else if let Some(n) = length {
        if body.len() < n {
            bail!("the reply ended after {} of {n} body bytes", body.len());
        }
        body[..n].to_vec()
    } else {
        body.to_vec()
    };
    Ok((status, body))
}

fn dechunk(mut body: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let end = body
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| anyhow!("a chunk has no size line"))?;
        let size_text = std::str::from_utf8(&body[..end]).context("a chunk size is not text")?;
        let size_text = size_text.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_text, 16)
            .with_context(|| format!("bad chunk size {size_text:?}"))?;
        body = &body[end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if body.len() < size + 2 {
            bail!("a chunk of {size} bytes was cut short");
        }
        out.extend_from_slice(&body[..size]);
        body = &body[size + 2..];
    }
}

fn reply_value(status: u16, body: &[u8]) -> Result<Value> {
    let parsed: Value = serde_json::from_slice(body).with_context(|| {
        format!(
            "status {status}: the body is not JSON: {}",
            String::from_utf8_lossy(body)
        )
    })?;
    let value = parsed
        .get("value")
        .cloned()
        .ok_or_else(|| anyhow!("status {status}: the reply has no value: {parsed}"))?;
    if status >= 400 {
        let error = value.get("error").and_then(Value::as_str).unwrap_or("?");
        let message = value.get("message").and_then(Value::as_str).unwrap_or("?");
        bail!("status {status}: {error}: {message}");
    }
    Ok(value)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::net::TcpListener;

    #[test]
    fn a_reply_with_a_length_reads_its_value() {
        let raw = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 13\r\n\r\n{\"value\":42}\n";
        let (status, body) = parse_response(raw).unwrap();
        assert_eq!(status, 200);
        assert_eq!(reply_value(status, &body).unwrap(), json!(42));
    }

    #[test]
    fn a_chunked_reply_is_joined() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n6\r\n{\"valu\r\n7;x=y\r\ne\":[1]}\r\n0\r\n\r\n";
        let (_, body) = parse_response(raw).unwrap();
        assert_eq!(body, b"{\"value\":[1]}");
    }

    #[test]
    fn a_short_or_broken_reply_fails_loud() {
        assert!(parse_response(b"HTTP/1.1 200 OK\r\ncontent-length: 50\r\n\r\n{}").is_err());
        assert!(parse_response(b"HTTP/1.1 200 OK\r\n").is_err());
        assert!(parse_response(b"nonsense\r\n\r\n").is_err());
    }

    #[test]
    fn a_driver_error_names_its_code_and_message() {
        let body = br#"{"value":{"error":"no such window","message":"gone","stacktrace":""}}"#;
        let err = format!("{:#}", reply_value(404, body).unwrap_err());
        assert!(err.contains("no such window: gone"), "{err}");
    }

    #[test]
    fn only_a_plain_http_host_and_port_is_taken() {
        assert_eq!(
            parse_base("http://127.0.0.1:4444").unwrap(),
            ("127.0.0.1".into(), 4444)
        );
        assert!(parse_base("https://127.0.0.1:4444").is_err());
        assert!(parse_base("http://127.0.0.1").is_err());
        assert!(parse_base("http://127.0.0.1:4444/wd").is_err());
    }

    #[test]
    fn a_chunk_cut_short_fails_loud_and_one_that_fits_reads_whole() {
        let err = |raw: &[u8]| format!("{:#}", dechunk(raw).unwrap_err());
        // Exactly the chunk and its CRLF, then nothing: the chunk fits, the size line after it
        // is what is missing.
        assert!(err(b"5\r\nhello\r\n").contains("no size line"));
        // One byte short of the CRLF, and short of the chunk itself.
        assert!(err(b"5\r\nhello\r").contains("5 bytes was cut short"));
        assert!(err(b"5\r\nhel").contains("5 bytes was cut short"));
        assert!(err(b"5\r\n").contains("5 bytes was cut short"));
        assert_eq!(dechunk(b"5\r\nhello\r\n0\r\n\r\n").unwrap(), b"hello");
        assert_eq!(dechunk(b"1\r\na\r\n2\r\nbc\r\n0\r\n\r\n").unwrap(), b"abc");
    }

    #[test]
    fn a_chunked_header_in_any_case_is_dechunked_and_no_other_encoding_is() {
        let raw = b"HTTP/1.1 200 OK\r\ntransfer-encoding: Chunked\r\n\r\n2\r\n{}\r\n0\r\n\r\n";
        assert_eq!(parse_response(raw).unwrap().1, b"{}");
        // A transfer-encoding that is not chunked leaves the body as it came.
        let raw = b"HTTP/1.1 200 OK\r\ntransfer-encoding: identity\r\n\r\n2\r\n{}";
        assert_eq!(parse_response(raw).unwrap().1, b"2\r\n{}");
    }

    #[test]
    fn a_base_with_no_host_or_a_path_is_refused() {
        assert!(parse_base("http://:4444").is_err());
        assert!(parse_base("http://h/x:4444").is_err());
    }

    /// One request as the server saw it: its request line and its body.
    pub(in crate::perf_terminals) type Seen = (String, String);

    /// A real loopback socket answering as the app's driver does, one connection per request,
    /// each with the next of `replies`.
    pub(in crate::perf_terminals) fn serve(
        replies: Vec<&'static str>,
    ) -> (u16, std::thread::JoinHandle<Vec<Seen>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in replies {
                let (mut c, _) = listener.accept().unwrap();
                let mut buf = vec![0u8; 65536];
                let mut got = Vec::new();
                loop {
                    let n = c.read(&mut buf).unwrap();
                    got.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&got).to_string();
                    if let Some(at) = text.find("\r\n\r\n") {
                        let len: usize = text
                            .lines()
                            .find_map(|l| l.strip_prefix("Content-Length: "))
                            .unwrap()
                            .trim()
                            .parse()
                            .unwrap();
                        if got.len() >= at + 4 + len {
                            break;
                        }
                    }
                }
                let text = String::from_utf8_lossy(&got).to_string();
                let (head, body) = text.split_once("\r\n\r\n").unwrap();
                seen.push((head.lines().next().unwrap().to_owned(), body.to_owned()));
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n{reply}",
                    reply.len()
                );
                c.write_all(resp.as_bytes()).unwrap();
            }
            seen
        });
        (port, server)
    }

    pub(in crate::perf_terminals) const SESSION: &str =
        r#"{"value":{"sessionId":"s1","capabilities":{}}}"#;
    pub(in crate::perf_terminals) const NULL: &str = r#"{"value":null}"#;

    fn lines(seen: &[Seen]) -> Vec<&str> {
        seen.iter().map(|(l, _)| l.as_str()).collect()
    }

    #[test]
    fn a_session_opens_runs_a_script_and_closes_over_a_socket() {
        let (port, server) = serve(vec![SESSION, NULL, r#"{"value":{"answer":7}}"#, NULL]);
        let wd =
            WebDriver::open(&format!("http://127.0.0.1:{port}"), Duration::from_secs(5)).unwrap();
        let v = wd.run("return 7", &[json!(1)]).unwrap();
        wd.close().unwrap();
        assert_eq!(v, json!({"answer": 7}));
        let seen = server.join().unwrap();
        assert_eq!(
            lines(&seen),
            vec![
                "POST /session HTTP/1.1",
                "POST /session/s1/timeouts HTTP/1.1",
                "POST /session/s1/execute/sync HTTP/1.1",
                "DELETE /session/s1 HTTP/1.1",
            ]
        );
        let timeouts: Value = serde_json::from_str(&seen[1].1).unwrap();
        assert_eq!(timeouts, json!({"script": 5000}));
        let script: Value = serde_json::from_str(&seen[2].1).unwrap();
        assert_eq!(script, json!({"script": "return 7", "args": [1]}));
    }

    #[test]
    fn windows_are_listed_switched_read_and_scripted_async() {
        let (port, server) = serve(vec![
            SESSION,
            NULL,
            r#"{"value":["main","settings"]}"#,
            NULL,
            r#"{"value":"http://localhost:1/"}"#,
            r#"{"value":{"ok":3}}"#,
        ]);
        let wd =
            WebDriver::open(&format!("http://127.0.0.1:{port}"), Duration::from_secs(5)).unwrap();
        assert_eq!(wd.window_handles().unwrap(), vec!["main", "settings"]);
        wd.switch_to("settings").unwrap();
        assert_eq!(wd.url().unwrap(), "http://localhost:1/");
        assert_eq!(
            wd.run_async("done(3)", &[json!("a")]).unwrap(),
            json!({"ok": 3})
        );
        let seen = server.join().unwrap();
        assert_eq!(
            lines(&seen)[2..],
            [
                "GET /session/s1/window/handles HTTP/1.1",
                "POST /session/s1/window HTTP/1.1",
                "GET /session/s1/url HTTP/1.1",
                "POST /session/s1/execute/async HTTP/1.1",
            ]
        );
        let switch: Value = serde_json::from_str(&seen[3].1).unwrap();
        assert_eq!(switch, json!({"handle": "settings"}));
        let script: Value = serde_json::from_str(&seen[5].1).unwrap();
        assert_eq!(script, json!({"script": "done(3)", "args": ["a"]}));
    }

    #[test]
    fn a_reply_of_the_wrong_shape_is_refused() {
        let (port, server) = serve(vec![SESSION, NULL, r#"{"value":[1]}"#, r#"{"value":4}"#]);
        let wd =
            WebDriver::open(&format!("http://127.0.0.1:{port}"), Duration::from_secs(5)).unwrap();
        assert!(wd.window_handles().is_err());
        assert!(wd.url().is_err());
        server.join().unwrap();
    }
}
