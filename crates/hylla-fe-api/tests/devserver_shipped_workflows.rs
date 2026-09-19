//! A fresh devserver holds the shipped default workflow, and a restart never reverts a user's
//! edit to it. Drives the REAL binary over a bound socket: seeding is a startup property, so
//! only a started process can show it.

#![cfg(feature = "devserver")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hylla_settings::SettingsDb;
use serde_json::{Value, json};

const SHIPPED_ID: &str = "plan-build-review";

/// Kills the devserver on scope exit; a leaked child holds the port and the settings.db lock.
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

/// One GET, body parsed as JSON. `Connection: close` so the read ends on the server's EOF.
fn get_json(addr: SocketAddr, target: &str) -> Value {
    let mut stream = TcpStream::connect(addr).expect("devserver accepts connections");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("read timeout is settable");
    let req = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).expect("request writes");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("devserver responds");
    let text = String::from_utf8(raw).expect("utf8 response");
    let (head, body) = text.split_once("\r\n\r\n").expect("header/body split");
    assert!(head.starts_with("HTTP/1.1 200"), "GET {target}: {head}");
    serde_json::from_str(body).unwrap_or_else(|e| panic!("GET {target} body {body:?}: {e}"))
}

/// Starts the devserver over a persistent settings.db under a fresh data dir.
fn start_devserver(data_dir: &Path) -> (ServerGuard, SocketAddr) {
    let port = free_port();
    let addr: SocketAddr = format!("127.0.0.1:{port}").parse().expect("literal addr");
    let settings = data_dir.join("settings.db");
    let child = Command::new(env!("CARGO_BIN_EXE_devserver"))
        .args(["--settings-db", settings.to_str().expect("utf8 tempdir")])
        .env("HYLLA_DATA_DIR", data_dir)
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

fn lists_shipped(listing: &Value) -> bool {
    listing.to_string().contains(&format!("\"{SHIPPED_ID}\""))
}

#[tokio::test]
async fn fresh_devserver_lists_the_shipped_default_and_keeps_an_edit() {
    let data = tempfile::tempdir().expect("tempdir");
    {
        let (_server, addr) = start_devserver(data.path());
        let listing = get_json(addr, "/workflow");
        assert!(lists_shipped(&listing), "{listing}");
    }

    let db = SettingsDb::open(
        data.path()
            .join("settings.db")
            .to_str()
            .expect("utf8 tempdir"),
    )
    .await
    .expect("open the served settings.db");
    let mut row = db
        .workflow_get(SHIPPED_ID)
        .await
        .expect("read")
        .expect("seeded row");
    row.definition["name"] = json!("my edited process");
    db.workflow_upsert(
        SHIPPED_ID,
        "my edited process",
        row.schema_version,
        &row.definition,
    )
    .await
    .expect("edit");
    drop(db);

    let (_server, addr) = start_devserver(data.path());
    let def = get_json(addr, &format!("/workflow_def?id={SHIPPED_ID}"));
    assert_eq!(def["name"], json!("my edited process"), "{def}");
}
