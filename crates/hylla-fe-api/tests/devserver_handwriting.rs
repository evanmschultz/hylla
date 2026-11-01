//! The devserver seeds `input.handwriting` and serves it to the front end,
//! refusing a declaration that is absent or does not read. Drives the REAL
//! binary over a bound socket: seeding is a startup property, so only a
//! started process can show it.

#![cfg(feature = "devserver")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use hylla_settings::{HANDWRITING_KEY, Handwriting, SettingsDb, shipped_handwriting};
use serde_json::{Value, json};

const ROUTE: &str = "/handwriting_settings";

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

/// One GET: the status code and the body. `Connection: close` so the read ends
/// on the server's EOF.
fn get(addr: SocketAddr, target: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(addr).expect("devserver accepts connections");
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .expect("read timeout is settable");
    let req = format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).expect("request writes");
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).expect("devserver responds");
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n").expect("header/body split");
    let line = head.lines().next().unwrap_or_default();
    let status = line
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .unwrap_or_else(|| panic!("no status code in {line:?}"));
    (status, body.to_owned())
}

/// Starts the devserver over a persistent settings.db under `data_dir`.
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

async fn settings_of(data_dir: &Path) -> SettingsDb {
    SettingsDb::open(data_dir.join("settings.db").to_str().expect("utf8 tempdir"))
        .await
        .expect("open the served settings.db")
}

#[tokio::test]
async fn a_fresh_devserver_seeds_handwriting_off_and_a_restart_keeps_an_edit() {
    let data = tempfile::tempdir().expect("tempdir");
    drop(start_devserver(data.path()));

    let db = settings_of(data.path()).await;
    assert_eq!(
        db.handwriting().await.expect("read"),
        Some(shipped_handwriting().expect("the seed parses")),
    );
    let edited = Handwriting { keep_ink: true };
    db.handwriting_set(&edited).await.expect("edit");
    drop(db);

    drop(start_devserver(data.path()));
    let db = settings_of(data.path()).await;
    assert_eq!(db.handwriting().await.expect("read"), Some(edited));
}

#[tokio::test]
async fn the_route_answers_the_declared_start_state() {
    let data = tempfile::tempdir().expect("tempdir");
    {
        let (_server, addr) = start_devserver(data.path());
        let (status, body) = get(addr, ROUTE);
        assert_eq!(status, 200, "{body}");
        let body: Value = serde_json::from_str(&body).expect("json");
        assert_eq!(body, json!({"keep_ink": false}));
    }

    let db = settings_of(data.path()).await;
    db.handwriting_set(&Handwriting { keep_ink: true })
        .await
        .expect("edit");
    drop(db);

    let (_server, addr) = start_devserver(data.path());
    let (status, body) = get(addr, ROUTE);
    assert_eq!(status, 200, "{body}");
    let body: Value = serde_json::from_str(&body).expect("json");
    assert_eq!(body, json!({"keep_ink": true}));
}

/// A removal survives the next start, as a seed runs once, so the route meets
/// a truly absent row. Neither case may read as a default.
#[tokio::test]
async fn the_route_refuses_an_absent_or_malformed_declaration_naming_it() {
    let data = tempfile::tempdir().expect("tempdir");
    drop(start_devserver(data.path()));

    let db = settings_of(data.path()).await;
    db.setting_delete(HANDWRITING_KEY).await.expect("remove");
    drop(db);
    {
        let (_server, addr) = start_devserver(data.path());
        let (status, body) = get(addr, ROUTE);
        assert_eq!(status, 500, "absent: {body}");
        assert!(body.contains(HANDWRITING_KEY), "absent: {body}");
    }

    for malformed in [
        json!({}),
        json!({"keep_ink": "false"}),
        json!({"keep_ink": false, "unknown": true}),
    ] {
        let db = settings_of(data.path()).await;
        db.setting_set(HANDWRITING_KEY, &malformed)
            .await
            .expect("store the row as written");
        drop(db);
        let (_server, addr) = start_devserver(data.path());
        let (status, body) = get(addr, ROUTE);
        assert_eq!(status, 500, "{malformed}: {body}");
        assert!(body.contains(HANDWRITING_KEY), "{malformed}: {body}");
    }
}
