//! The granularity surface is only real if the ROUTER carries it and the FULL
//! `(prompt_group, node_type)` key survives the round trip. Handler-level calls
//! stay green with every `.route()` deleted, so this drives the REAL devserver
//! binary over a bound loopback socket against its own isolated settings db.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use tempfile::TempDir;

/// Two user-named groups, so the group axis has two real values to be
/// discriminated by.
const MATH: &str = "math-books";
const PROSE: &str = "prose";

/// A running devserver plus the tempdir holding its settings db. Dropping it
/// kills the child; a leaked one holds the port and the next run reads as a bind
/// failure rather than the real defect.
struct Server {
    child: Child,
    addr: SocketAddr,
    _settings_dir: TempDir,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill(); // best-effort reap: nothing useful to do if it already exited
        let _ = self.child.wait();
    }
}

impl Server {
    /// One request, one connection, `(status, body)` out. `Connection: close` so
    /// the read terminates on the server's own EOF without parsing a body
    /// length.
    fn request(&self, method: &str, target: &str, body: Option<&str>) -> (u16, String) {
        let mut stream = TcpStream::connect(self.addr).expect("devserver accepts connections");
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .expect("read timeout is settable");
        let mut req =
            format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
        if let Some(b) = body {
            req.push_str("Content-Type: application/json\r\n");
            req.push_str(&format!("Content-Length: {}\r\n", b.len()));
        }
        req.push_str("\r\n");
        if let Some(b) = body {
            req.push_str(b);
        }
        stream
            .write_all(req.as_bytes())
            .expect("request writes to an open socket");
        let mut raw = Vec::new();
        stream
            .read_to_end(&mut raw)
            .expect("devserver responds and closes");
        let response = String::from_utf8_lossy(&raw).into_owned();
        let line = response.lines().next().unwrap_or_default().to_owned();
        let status: u16 = line
            .split_whitespace()
            .nth(1)
            .and_then(|c| c.parse().ok())
            .unwrap_or_else(|| panic!("no status code in response line {line:?}"));
        // Split on the header terminator rather than counting lines: a JSON body
        // may itself contain blank-looking content once decoded.
        let body = response
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_owned())
            .unwrap_or_default();
        (status, body)
    }
}

/// A port the OS just confirmed free. Binding then dropping leaves a small race,
/// which is why the caller still waits for the child to answer.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("loopback bind for port selection")
        .local_addr()
        .expect("bound listener has an address")
        .port()
}

/// Starts the real `devserver` bin on a free loopback port with a COMPLETE
/// embedding declaration — Hylla ships no default route, so an incomplete one is
/// a refusal to start, not a fallback — and its OWN settings db, so no test can
/// read a sibling's declarations.
fn start_devserver() -> Server {
    let settings_dir = TempDir::new().expect("tempdir for the isolated settings db");
    let settings_db = settings_dir.path().join("settings.db");
    let port = free_port();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("literal addr");
    let child = crate::devserver_command()
        .arg("--settings-db")
        .arg(&settings_db)
        .env("HYLLA_FE_API_ADDR", addr.to_string())
        .env("HYLLA_MODELS__EMBED_CONTENT__MODEL", "fixture/embed")
        .env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", "8")
        .env("HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS", "32768")
        .env("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0")
        .env("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base")
        .env("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "split")
        .env(
            "HYLLA_PROVIDERS__FIXTURE__BASE_URL",
            "http://127.0.0.1:1/v1",
        )
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000")
        .stdout(Stdio::null())
        .spawn()
        .expect("devserver binary spawns");
    let mut server = Server {
        child,
        addr,
        _settings_dir: settings_dir,
    };

    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Ok(Some(st)) = server.child.try_wait() {
            panic!("devserver exited before binding: {st}");
        }
        if TcpStream::connect(addr).is_ok() {
            return server;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("devserver never bound {addr}");
}

/// Declares one granularity over HTTP.
fn declare(server: &Server, group: &str, node_type: &str, granularity: &str) {
    let body = serde_json::json!({
        "prompt_group": group,
        "node_type": node_type,
        "granularity": granularity,
    });
    let (status, resp) = server.request("POST", "/granularity", Some(&body.to_string()));
    assert_eq!(
        status, 204,
        "POST /granularity for ({group:?}, {node_type:?}) must be accepted, got {status}: {resp}"
    );
}

/// Reads one granularity back over HTTP.
fn read_back(server: &Server, group: &str, node_type: &str) -> (u16, String) {
    server.request(
        "GET",
        &format!("/granularity?prompt_group={group}&node_type={node_type}"),
        None,
    )
}

/// The `granularity` field of a successful read, or a panic naming the body —
/// an absent field must never be silently read as an empty declaration.
fn declared_value(body: &str) -> String {
    let parsed: serde_json::Value =
        serde_json::from_str(body).unwrap_or_else(|e| panic!("response is not JSON ({e}): {body}"));
    parsed
        .get("granularity")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_else(|| panic!("response carries no granularity string: {body}"))
        .to_owned()
}

mod real_program {
    use super::*;

    /// Clause 1: BOTH halves of the `(group, node type)` key discriminate.
    ///
    /// TWO pairs, and neither alone is the oracle. Pair A — two node types in ONE
    /// group — goes red only when the node-type half stops discriminating; pair B —
    /// the SAME node type under TWO groups — goes red only when the group half
    /// does. A lookup that dropped either half keeps the other pair green, which is
    /// why both are asserted here.
    ///
    /// STATED COVERAGE LIMIT: this proves the key survives the HTTP round trip. It
    /// says nothing about what any consumer does with the value.
    #[test]
    fn granularity_http_honours_both_halves_of_the_key() {
        let server = start_devserver();

        // Pair A: two node types, one group.
        declare(&server, PROSE, "function", "one paragraph");
        declare(&server, PROSE, "module", "one sentence per public item");
        // Pair B: one node type, two groups.
        declare(&server, MATH, "function", "  Fine-Grained  ");

        let expected = [
            (PROSE, "function", "one paragraph"),
            (PROSE, "module", "one sentence per public item"),
            (MATH, "function", "  Fine-Grained  "),
        ];
        for (group, node_type, want) in expected {
            let (status, body) = read_back(&server, group, node_type);
            assert_eq!(
                status, 200,
                "GET ({group:?}, {node_type:?}) must find its own declaration, got {status}: {body}"
            );
            assert_eq!(
                declared_value(&body),
                want,
                "({group:?}, {node_type:?}) must read back its OWN value, not a sibling's"
            );
        }
    }

    /// Clause 2: a declaration returns verbatim, and a second write replaces it.
    ///
    /// The two values are chosen so a trim, a case fold or an ASCII assumption each
    /// changes the bytes, so "verbatim" is asserted rather than assumed.
    #[test]
    fn granularity_http_returns_a_declaration_verbatim_and_a_rewrite_replaces_it() {
        let server = start_devserver();

        let first = "  Fine-Grained  ";
        let second = "по абзацу на каждое утверждение";

        declare(&server, MATH, "theorem", first);
        let (status, body) = read_back(&server, MATH, "theorem");
        assert_eq!(status, 200, "first read: {body}");
        assert_eq!(
            declared_value(&body),
            first,
            "the first declaration must return byte-identical"
        );

        declare(&server, MATH, "theorem", second);
        let (status, body) = read_back(&server, MATH, "theorem");
        assert_eq!(status, 200, "second read: {body}");
        assert_eq!(
            declared_value(&body),
            second,
            "the second write must be what the next read returns"
        );
    }

    /// Clause 3: a key the user never set is reported UNSET, distinguishably from
    /// one deliberately set.
    ///
    /// The two SIBLINGS are what stop this passing for the wrong reason — the same
    /// node type in ANOTHER group and another node type in the SAME group are both
    /// present, so a lookup that dropped either key half would answer with a value.
    ///
    /// STATED COVERAGE LIMIT: this is about what the SURFACE reports. It does not
    /// reach any consumer's handling of an unset value.
    #[test]
    fn granularity_http_reports_an_undeclared_key_as_unset() {
        let server = start_devserver();

        declare(&server, PROSE, "theorem", "the prose group's theorem rule");
        declare(&server, MATH, "function", "the math group's function rule");

        let (status, body) = read_back(&server, MATH, "theorem");
        assert_eq!(
            status, 404,
            "an undeclared key must be reported UNSET, not answered as a user choice; got {status}: {body}"
        );
        let parsed: serde_json::Value = serde_json::from_str(&body)
            .unwrap_or_else(|e| panic!("response is not JSON ({e}): {body}"));
        assert!(
            parsed.get("granularity").is_none(),
            "the UNSET report must carry no granularity value: {body}"
        );
        assert!(
            body.contains(MATH) && body.contains("theorem"),
            "the UNSET report must name BOTH key halves so the caller knows WHICH declaration is missing: {body}"
        );
    }

    /// No route picks a group for the caller: a declaration or read naming no
    /// `prompt_group` is refused 400, and the refused write left nothing behind —
    /// the same key read WITH a group is still unset.
    #[test]
    fn granularity_http_refuses_a_call_naming_no_group() {
        let server = start_devserver();

        let body = serde_json::json!({"node_type": "theorem", "granularity": "one line"});
        let (status, resp) = server.request("POST", "/granularity", Some(&body.to_string()));
        assert_eq!(status, 400, "a declaration naming no group: {resp}");
        assert!(
            resp.contains("prompt_group"),
            "the refusal must name the field: {resp}"
        );

        let (status, resp) = server.request("GET", "/granularity?node_type=theorem", None);
        assert_eq!(status, 400, "a read naming no group: {resp}");

        for group in ["default", MATH] {
            let (status, resp) = read_back(&server, group, "theorem");
            assert_eq!(
                status, 404,
                "the refused write stored something under {group}: {resp}"
            );
        }
    }

    /// GUARD, not an oracle: the granularity routes answer FROM THE ROUTER.
    ///
    /// 400 is producible only by a REGISTERED route's extractor — a missing required
    /// query parameter, an empty JSON body. An unrouted path is a router 404 and an
    /// unrouted method a 405, so deleting either `.route()` registration turns these
    /// red. It covers registration only, never handler correctness.
    #[test]
    fn granularity_http_routes_answer_from_the_router() {
        let server = start_devserver();

        let cases: &[(&str, &str, Option<&str>)] = &[
            ("GET", "/granularity", None),
            ("POST", "/granularity", Some("{}")),
        ];

        for (method, target, body) in cases {
            let (status, resp) = server.request(method, target, *body);
            assert_eq!(
                status, 400,
                "{method} {target}: expected 400 from a REGISTERED route, got {status} ({resp}) \
             (404/405 = the .route() registration is missing)"
            );
        }
    }
}
