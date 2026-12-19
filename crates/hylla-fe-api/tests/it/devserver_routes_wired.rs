//! The declaration surface is only real if the ROUTER carries it. Handler-level
//! tests call the functions directly and stay green with every `.route()`
//! deleted, so this drives the REAL binary over a bound socket instead.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

/// Kills the devserver on scope exit; a leaked child holds the port and the
/// next run reads as a bind failure rather than the real defect.
struct ServerGuard(Child);

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill(); // best-effort reap: nothing useful to do if it already exited
        let _ = self.0.wait();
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

/// One request, one connection, status code out. `Connection: close` so the read
/// terminates on the server's own EOF without parsing a body length.
fn status(addr: SocketAddr, method: &str, target: &str, body: Option<&str>) -> u16 {
    let mut stream = TcpStream::connect(addr).expect("devserver accepts connections");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("read timeout is settable");
    let mut req = format!("{method} {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n");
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
    let head = String::from_utf8_lossy(&raw);
    let line = head.lines().next().unwrap_or_default().to_owned();
    line.split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("no status code in response line {line:?}"))
}

/// Starts the real `devserver` bin on a free loopback port with a COMPLETE
/// embedding declaration — Hylla ships no default route, so an incomplete one is
/// a refusal to start, not a fallback.
fn start_devserver() -> (ServerGuard, SocketAddr) {
    let port = free_port();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("literal addr");
    let child = crate::devserver_command()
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
    let mut guard = ServerGuard(child);

    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if let Ok(Some(st)) = guard.0.try_wait() {
            panic!("devserver exited before binding: {st}");
        }
        if TcpStream::connect(addr).is_ok() {
            return (guard, addr);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("devserver never bound {addr}");
}

mod real_program {
    use super::*;

    /// Every workflow/route declaration endpoint answers FROM THE ROUTER.
    ///
    /// The oracle is routed-vs-unrouted, not handler success: an empty body or a
    /// missing query parameter yields a handler/extractor 400, which only a
    /// REGISTERED path can produce. Deleting any one `.route()` turns those into a
    /// router 404 and this red.
    #[test]
    fn devserver_routes_are_wired_over_http() {
        let (_server, addr) = start_devserver();

        let cases: &[(&str, &str, Option<&str>, u16)] = &[
            ("GET", "/workflow", None, 200),
            ("POST", "/workflow", Some("{}"), 400),
            ("GET", "/workflow_def", None, 400),
            ("GET", "/workflow_events", None, 200),
            ("GET", "/routes", None, 200),
            ("POST", "/routes", Some("{}"), 400),
            ("DELETE", "/routes", None, 400),
        ];

        for (method, target, body, want) in cases {
            let got = status(addr, method, target, *body);
            assert_eq!(
                got, *want,
                "{method} {target}: expected {want} from a REGISTERED route, got {got} \
             (404/405 = the .route() registration is missing)"
            );
        }
    }
}
