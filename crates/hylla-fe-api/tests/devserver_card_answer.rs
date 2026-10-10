//! A devserver with no declared data dir has no run's stores to answer into. Answers over a
//! declared data dir, which resume a run whose agent reaches the real `hylla serve`, are proven in
//! `hylla-cli`'s `devserver_card_answer`, the crate that builds that binary.

#![cfg(feature = "devserver")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Kills the devserver on scope exit; a leaked child holds the port and the stores.
struct ServerGuard(Child);

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.0.kill(); // best-effort reap: nothing useful to do if it already exited
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .expect("loopback bind for port selection")
        .local_addr()
        .expect("bound listener has an address")
        .port()
}

/// One JSON POST, `(status, body)` out. `Connection: close` so the read ends on the server's EOF.
fn post(addr: SocketAddr, target: &str, body: &Value) -> (u16, Value) {
    let body = body.to_string();
    let mut stream = TcpStream::connect(addr).expect("devserver accepts connections");
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .expect("read timeout is settable");
    let req = format!(
        "POST {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).expect("request writes");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("devserver responds");
    let text = String::from_utf8(raw).expect("utf8 response");
    let (head, body) = text.split_once("\r\n\r\n").expect("header/body split");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("no status code in {head:?}"));
    let json = serde_json::from_str(body).unwrap_or_else(|e| panic!("body {body:?}: {e}"));
    (status, json)
}

/// Starts the devserver with a complete embedding declaration and no data dir.
fn start_devserver() -> (ServerGuard, SocketAddr) {
    let port = free_port();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("literal addr");
    let mut command = Command::new(env!("CARGO_BIN_EXE_devserver"));
    command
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
        .stdout(Stdio::null());
    let mut guard = ServerGuard(command.spawn().expect("devserver binary spawns"));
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

/// A devserver whose cascade declares no data dir has no run stores open, so an answer is
/// refused 501 naming the declaration to add; nothing on the real data dir is opened.
#[test]
fn devserver_without_a_declared_data_dir_refuses_answers_naming_the_key() {
    let (_server, addr) = start_devserver();
    let to = hylla_settings::shipped_board_recipients()
        .expect("shipped recipients")
        .default;
    let (status, body) = post(
        addr,
        "/card_answer",
        &json!({"card_id": "c", "question_id": "q", "text": "t", "to": [to[0]]}),
    );
    assert_eq!(status, 501, "{body}");
    let message = body["error"].as_str().expect("typed body");
    assert!(
        message.contains("data_dir") && message.contains("HYLLA_DATA_DIR"),
        "{message}"
    );
}
