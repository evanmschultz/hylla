//! The LAN server is a network boundary, so its admission rule is proven over a
//! real loopback socket with a real WebSocket client, never by calling the
//! handshake function directly.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use hylla_config::{Cascade, Layer};
use terax_lib::modules::remote::{start_if_declared, RemoteAuth};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

const REJECTED: u16 = 4000;

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// Upgrade answered 101, then the server's first frame was a Close.
    Close(u16, String),
    /// Upgrade answered 101, then a data frame arrived.
    Data(Vec<u8>),
    /// No 101, a transport error, or a stream ending with no frame: never a
    /// uniform refusal, so it must fail every Close row.
    Nothing(String),
}

type Captured = Arc<Mutex<Vec<(String, log::Level, String)>>>;

struct Capture(Captured);

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }
    fn log(&self, record: &log::Record) {
        self.0.lock().expect("capture lock").push((
            record.target().to_owned(),
            record.level(),
            record.args().to_string(),
        ));
    }
    fn flush(&self) {}
}

fn cascade(pairs: &[(&str, &str)]) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::from_pairs(
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    ));
    cascade
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn auth_frame(version: u8, token_hex: &str) -> Message {
    let mut frame = vec![0x01, version];
    frame.extend_from_slice(token_hex.as_bytes());
    Message::Binary(frame.into())
}

async fn attempt(addr: SocketAddr, origin: Option<&str>, first: Option<Message>) -> Outcome {
    let mut request = format!("ws://{addr}/ws")
        .into_client_request()
        .expect("a client request");
    if let Some(origin) = origin {
        request
            .headers_mut()
            .insert("Origin", origin.parse().expect("an origin header value"));
    }
    let (mut ws, response) = match tokio_tungstenite::connect_async(request).await {
        Ok(pair) => pair,
        Err(e) => return Outcome::Nothing(format!("handshake failed: {e}")),
    };
    if response.status().as_u16() != 101 {
        return Outcome::Nothing(format!("status {}", response.status()));
    }
    if let Some(first) = first {
        if let Err(e) = ws.send(first).await {
            return Outcome::Nothing(format!("send failed: {e}"));
        }
    }
    match tokio::time::timeout(Duration::from_secs(15), ws.next()).await {
        Err(_) => Outcome::Nothing("no frame within 15 s".to_owned()),
        Ok(None) => Outcome::Nothing("stream ended with no frame".to_owned()),
        Ok(Some(Err(e))) => Outcome::Nothing(format!("transport error: {e}")),
        Ok(Some(Ok(Message::Close(Some(frame))))) => {
            Outcome::Close(u16::from(frame.code), frame.reason.to_string())
        }
        Ok(Some(Ok(Message::Close(None)))) => Outcome::Nothing("close without code".to_owned()),
        Ok(Some(Ok(Message::Binary(bytes)))) => Outcome::Data(bytes.to_vec()),
        Ok(Some(Ok(other))) => Outcome::Nothing(format!("unexpected frame {other:?}")),
    }
}

/// One process per test under nextest, so the once-only logger is safe here.
#[tokio::test]
async fn lan_server_admits_only_the_token_from_an_allowed_origin_and_is_off_when_undeclared() {
    let captured: Captured = Arc::new(Mutex::new(Vec::new()));
    log::set_boxed_logger(Box::new(Capture(captured.clone()))).expect("the only logger");
    log::set_max_level(log::LevelFilter::Trace);

    let secret: [u8; 32] = std::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(11));
    let token = hex(&secret);

    let app = tauri::test::mock_app();
    let undeclared = start_if_declared(
        &cascade(&[("HYLLA_REMOTE_TERMINAL__ORIGINS", "tauri://localhost")]),
        RemoteAuth::from_bytes(secret),
        app.handle(),
    )
    .await
    .expect("an undeclared bind is not an error");
    assert!(
        undeclared.is_none(),
        "no bind was declared, yet the server started"
    );

    let server = start_if_declared(
        &cascade(&[
            ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
            ("HYLLA_REMOTE_TERMINAL__ORIGINS", "tauri://localhost"),
            ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "65536"),
            ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "64"),
            ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
            ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "4096"),
            ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "64"),
            ("HYLLA_REMOTE_TERMINAL__COMMANDS", "pty_list_shells"),
            ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
            ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8"),
        ]),
        RemoteAuth::from_bytes(secret),
        app.handle(),
    )
    .await
    .expect("a declared bind starts")
    .expect("a declared bind yields a server");
    let addr = server.addr();
    let same_origin = format!("http://{addr}");
    let foreign = format!("http://evil.example:{}", addr.port());

    let mut wrong = token.clone();
    let last = wrong.pop().expect("a non-empty token");
    wrong.push(if last == '0' { '1' } else { '0' });

    let rejected = Outcome::Close(REJECTED, "rejected".to_owned());
    // An admitted client's first frame is SESSIONS; no PTY is open here.
    let admitted = Outcome::Data(b"\x03[]".to_vec());
    let rows: Vec<(&str, Option<&str>, Option<Message>, &Outcome)> = vec![
        (
            "right token, ios webview origin",
            Some("tauri://localhost"),
            Some(auth_frame(1, &token)),
            &admitted,
        ),
        (
            "right token, same origin",
            Some(same_origin.as_str()),
            Some(auth_frame(1, &token)),
            &admitted,
        ),
        (
            "wrong token",
            Some("tauri://localhost"),
            Some(auth_frame(1, &wrong)),
            &rejected,
        ),
        (
            "short token",
            Some("tauri://localhost"),
            Some(auth_frame(1, &token[..62])),
            &rejected,
        ),
        (
            "wrong version",
            Some("tauri://localhost"),
            Some(auth_frame(2, &token)),
            &rejected,
        ),
        (
            "text frame",
            Some("tauri://localhost"),
            Some(Message::Text(token.clone().into())),
            &rejected,
        ),
        (
            "foreign origin",
            Some(foreign.as_str()),
            Some(auth_frame(1, &token)),
            &rejected,
        ),
        ("no origin", None, Some(auth_frame(1, &token)), &rejected),
        (
            "silent past the auth timeout",
            Some("tauri://localhost"),
            None,
            &rejected,
        ),
    ];
    for (name, origin, first, expected) in rows {
        let got = attempt(addr, origin, first).await;
        assert_eq!(&got, expected, "row {name:?}");
    }

    // tungstenite traces every frame payload; the app's log plugin pins that
    // target to Debug, so only its Trace records are outside the product.
    let leaked: Vec<String> = captured
        .lock()
        .expect("capture lock")
        .iter()
        .filter(|(target, level, _)| {
            !(target.starts_with("tungstenite") && *level == log::Level::Trace)
        })
        .filter(|(_, _, line)| line.contains(&token))
        .map(|(target, _, line)| format!("{target}: {line}"))
        .collect();
    assert!(leaked.is_empty(), "the token reached the log: {leaked:?}");
    drop(server);
}
