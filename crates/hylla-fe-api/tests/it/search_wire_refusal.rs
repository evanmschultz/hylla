//! `POST /search` must never answer a question it was not asked. A wire key the
//! surface cannot honour is a REFUSAL naming the key, not a silent drop, so this
//! drives the REAL devserver binary over a bound loopback socket: a handler-level
//! call stays green with `deny_unknown_fields` deleted, and only the wire can
//! show a dropped field.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use tempfile::TempDir;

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

mod real_program {
    use super::*;

    /// The CONTROL: a body carrying only known keys is served, so a refusal below is
    /// attributable to the offending key rather than to the route being broken.
    #[test]
    fn search_serves_a_body_whose_every_key_is_known() {
        let server = start_devserver();
        let (status, body) = server.request(
        "POST",
        "/search",
        Some(r#"{"query":"probe","fields":[],"imports":null,"language":null,"kind":null,"scope":null,"snapshot":null,"after":null}"#),
    );
        assert_eq!(status, 200, "a fully-known search body must serve: {body}");
    }

    /// An unknown key is a caller BELIEF the surface silently discards. Closing the
    /// class means the refusal is the deserializer's, so every future field is
    /// covered without anyone remembering to add it to a list.
    #[test]
    fn search_refuses_an_unknown_wire_key_naming_it() {
        let server = start_devserver();
        let (status, body) = server.request(
            "POST",
            "/search",
            Some(r#"{"query":"probe","fields":[],"limit":20}"#),
        );
        assert_eq!(
            status, 400,
            "an unknown `limit` key must be refused, not dropped; got {status}: {body}"
        );
        assert!(
            body.contains("limit"),
            "the refusal must NAME the refused key: {body}"
        );
    }

    /// A declared vector mode whose query cannot be embedded answers with keyword
    /// hits, and says so: the body carries the `limited` mark naming the failure.
    #[test]
    fn search_answers_a_vector_mode_the_model_cannot_embed_with_keyword_hits_marked_limited() {
        let server = start_devserver();
        let (status, body) = server.request(
            "POST",
            "/search",
            Some(r#"{"query":"probe","fields":[],"mode":{"k":5}}"#),
        );
        assert_eq!(
            status, 200,
            "a model that is down never empties a search: {body}"
        );
        // The declaration this harness gives the devserver routes to a dead port, so
        // the vector leg's own embed is what fails. That the named cause is an LLM
        // TRANSPORT error is the evidence the request reached vector retrieval
        // before it fell back: a plain keyword answer could never produce it.
        let answer: serde_json::Value = serde_json::from_str(&body).expect("a JSON answer");
        assert_eq!(
            answer["limited"]["reason"], "meaning-search-failed",
            "{body}"
        );
        assert_eq!(answer["limited"]["kind"], "model-unreachable", "{body}");
        assert!(
            answer["limited"]["cause"]
                .as_str()
                .is_some_and(|cause| cause.contains("llm transport error")),
            "the mark must name the embed's own failure: {body}"
        );
        assert!(
            answer["items"].is_array(),
            "the hits stay a flat page: {body}"
        );
    }

    /// `"mode": "mixed"` reaches the API, and a mode and `k` that name no search
    /// are refused as a bad request saying what to change.
    #[test]
    fn search_reads_the_mode_by_name_and_refuses_one_that_names_no_search() {
        let server = start_devserver();
        for (case, payload, needle) in [
            (
                "mixed with no scope",
                r#"{"query":"probe","mode":"mixed","k":5}"#,
                "scope",
            ),
            (
                "mixed with no k",
                r#"{"query":"probe","mode":"mixed"}"#,
                "needs `k`",
            ),
            (
                "keyword with k",
                r#"{"query":"probe","k":5}"#,
                "pages instead",
            ),
            (
                "k twice",
                r#"{"query":"probe","mode":{"k":5},"k":5}"#,
                "give `k` once",
            ),
        ] {
            let (status, body) = server.request("POST", "/search", Some(payload));
            assert_eq!(status, 400, "{case}: {body}");
            assert!(body.contains(needle), "{case}: {body}");
        }
    }

    /// Every inventoried input vector retrieval cannot carry is REFUSED naming it,
    /// not dropped. Ranges over the inventory, so a param added to the refusal set
    /// without a wire refusal is caught here rather than shipping as a silent drop.
    #[test]
    fn search_refuses_every_input_vector_mode_cannot_carry_naming_it() {
        let server = start_devserver();
        for (param, extra) in [
            ("fields", r#""fields":["name"]"#),
            ("imports", r#""imports":"serde""#),
            ("language", r#""language":"rust""#),
            ("kind", r#""kind":"code.Function""#),
            ("snapshot", r#""snapshot":{"At":1000000}"#),
            ("after", r#""after":"opaque-cursor""#),
        ] {
            let payload = format!(r#"{{"query":"probe","mode":{{"k":5}},{extra}}}"#);
            let (status, body) = server.request("POST", "/search", Some(&payload));
            assert_eq!(status, 400, "`{param}` must be refused: {status} {body}");
            assert!(
                body.contains(param),
                "the refusal must NAME `{param}`: {body}"
            );
        }
    }

    /// A zero neighbour count is not a bound. Defaulting or clamping it is the
    /// forbidden silent cap, so it is a named refusal.
    #[test]
    fn search_refuses_a_zero_neighbour_count() {
        let server = start_devserver();
        let (status, body) = server.request(
            "POST",
            "/search",
            Some(r#"{"query":"probe","mode":{"k":0}}"#),
        );
        assert_eq!(status, 400, "k=0 must be refused: {status} {body}");
        assert!(
            body.contains("mode.k"),
            "the refusal must name the bound: {body}"
        );
    }

    /// A misspelled key INSIDE `mode` is a tuning knob the caller believes it set.
    #[test]
    fn search_refuses_an_unknown_key_inside_mode() {
        let server = start_devserver();
        let (status, body) = server.request(
            "POST",
            "/search",
            Some(r#"{"query":"probe","mode":{"k":5,"kk":9}}"#),
        );
        assert_eq!(status, 400, "an unknown inner key must be refused: {body}");
        assert!(body.contains("kk"), "the refusal must NAME the key: {body}");
    }
}
