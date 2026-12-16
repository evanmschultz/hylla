//! The LAN server is a network boundary, so its admission rule is proven over a
//! real loopback socket with a real WebSocket client and the phone's own link
//! client, never by calling the handshake function directly.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use futures_util::{SinkExt, StreamExt};
use hylla_app_lib::modules::remote::{
    decide_pair_request, pair_requests, start_if_declared, LinkStore, LinkTtls, PairDecided,
};
use hylla_config::{Cascade, Layer};
use hylla_remote_link::client::SealedClient;
use hylla_remote_link::handshake::{match_code, Initiator, StaticKeypair};
use hylla_remote_link::link::PairingLink;
use hylla_remote_link::pacing::KeystrokePolicy;
use hylla_remote_link::record::{Inbound, LinkBounds, RecordBuckets};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

const REJECTED: u16 = 4000;
/// The desktop's frame bound and admission window, as a phone must learn them from it.
const MAX_FRAME: usize = 4 * 1024 * 1024;
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
/// The declared record padding; uneven sizes, so a pass proves the phone read the declaration.
const BUCKETS: &str = "61,700,9001,65519";

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    /// Upgrade answered 101, then the server's first frame was a Close.
    Close(u16, String),
    /// Upgrade answered 101, then a binary message came back: handshake message 2.
    Replied,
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

fn pair_hello(link: &PairingLink, psk: &[u8; 32]) -> Message {
    let phone = StaticKeypair::generate().expect("a phone key");
    let (_, hello) =
        Initiator::pair(&phone, link.desktop_key(), psk, "probe", b"/ws").expect("a hello");
    Message::Binary(hello.into())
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
        Ok(Some(Ok(Message::Binary(_)))) => Outcome::Replied,
        Ok(Some(Ok(other))) => Outcome::Nothing(format!("unexpected frame {other:?}")),
    }
}

/// One process per test under nextest, so the once-only logger is safe here.
#[tokio::test]
async fn lan_server_admits_only_a_sealed_handshake_from_an_allowed_origin_and_is_off_when_undeclared(
) {
    let captured: Captured = Arc::new(Mutex::new(Vec::new()));
    log::set_boxed_logger(Box::new(Capture(captured.clone()))).expect("the only logger");
    log::set_max_level(log::LevelFilter::Trace);

    let dir = tempfile::tempdir().expect("a temp dir");
    let ttls = LinkTtls {
        offer: Duration::from_secs(600),
        device: Duration::from_secs(3600),
    };
    let store = || LinkStore::load_or_create_at(dir.path(), ttls).expect("the link store");

    let app = tauri::test::mock_app();
    let undeclared = start_if_declared(
        &cascade(&[("HYLLA_REMOTE_TERMINAL__ORIGINS", "tauri://localhost")]),
        store(),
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
            ("HYLLA_REMOTE_TERMINAL__TYPING_HOLD_MS", "400"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_WAIT_LIMIT_MS", "10000"),
            ("HYLLA_REMOTE_TERMINAL__TYPING_QUEUE_MAX", "256"),
            ("HYLLA_REMOTE_TERMINAL__REPAINT_HOLD_MS", "100"),
            ("HYLLA_REMOTE_TERMINAL__REPAINT_WAIT_LIMIT_MS", "2000"),
            ("HYLLA_REMOTE_TERMINAL__COMMANDS", "pty_list_shells"),
            ("HYLLA_REMOTE_TERMINAL__OUTBOUND_FRAMES", "256"),
            ("HYLLA_REMOTE_TERMINAL__MAX_FRAME_BYTES", "4194304"),
            ("HYLLA_REMOTE_TERMINAL__REPLY_PART_BYTES", "262144"),
            ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_BYTES", "67108864"),
            ("HYLLA_REMOTE_TERMINAL__BOARD_START_WAIT_MS", "60000"),
            ("HYLLA_REMOTE_TERMINAL__HELD_REPLY_IDLE_MS", "60000"),
            ("HYLLA_REMOTE_TERMINAL__CONCURRENT_CALLS", "8"),
            ("HYLLA_REMOTE_TERMINAL__PENDING_HANDSHAKES", "8"),
            ("HYLLA_REMOTE_TERMINAL__HANDSHAKES_PER_SOURCE", "64"),
            ("HYLLA_REMOTE_TERMINAL__HANDSHAKE_WINDOW_SECS", "60"),
            ("HYLLA_REMOTE_TERMINAL__FAILED_AUTHS_BEFORE_REVOKE", "3"),
            ("HYLLA_REMOTE_TERMINAL__RECORD_BUCKETS", BUCKETS),
            ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_TICK_MS", "7"),
            ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MIN_MS", "11"),
            ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MAX_MS", "29"),
            ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_RECORD_BYTES", "700"),
        ]),
        store(),
        app.handle(),
    )
    .await
    .expect("a declared bind starts")
    .expect("a declared bind yields a server");
    let addr = server.addr();
    let same_origin = format!("http://{addr}");
    let foreign = format!("http://evil.example:{}", addr.port());
    let shown = server.pairing(SystemTime::now()).expect("a pairing").link();
    let link = PairingLink::parse(&shown).expect("the shown link is v2");
    let secret = *link.secret().as_bytes();
    let token = hex(&secret);
    let mut wrong = secret;
    wrong[31] ^= 1;

    let rejected = Outcome::Close(REJECTED, "rejected".to_owned());
    let replied = Outcome::Replied;
    let rows: Vec<(&str, Option<&str>, Option<Message>, &Outcome)> = vec![
        (
            "pair hello, ios webview origin",
            Some("tauri://localhost"),
            Some(pair_hello(&link, &secret)),
            &replied,
        ),
        (
            "pair hello, same origin",
            Some(same_origin.as_str()),
            Some(pair_hello(&link, &secret)),
            &replied,
        ),
        (
            "pair hello, no origin: the phone's native client",
            None,
            Some(pair_hello(&link, &secret)),
            &replied,
        ),
        (
            "pair hello, foreign origin",
            Some(foreign.as_str()),
            Some(pair_hello(&link, &secret)),
            &rejected,
        ),
        (
            "pair hello, wrong secret",
            Some("tauri://localhost"),
            Some(pair_hello(&link, &wrong)),
            &rejected,
        ),
        (
            "plaintext v1 AUTH naming the secret",
            Some("tauri://localhost"),
            Some(auth_frame(1, &token)),
            &rejected,
        ),
        (
            "plaintext AUTH, any version",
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

    // A reply is not admission: only CONFIRM admits, the desktop says so with a
    // sealed ADMIT carrying its declared bounds, and the phone then waits for
    // the owner. Only after Allow does a RESUME get SESSIONS, sealed. No PTY is
    // open here.
    let phone = StaticKeypair::generate().expect("a phone key");
    let mut waiting = SealedClient::pair(&link, &phone, "integration phone", "/ws")
        .await
        .expect("the genuine pairing admits it to wait");
    let asked = pair_requests();
    let own_code = match_code(waiting.session().handshake_hash()).expect("a match code");
    assert_eq!(
        asked
            .iter()
            .map(|r| (r.label.as_str(), r.code.as_str()))
            .collect::<Vec<_>>(),
        vec![("integration phone", own_code.as_str())]
    );
    assert_eq!(
        decide_pair_request(&asked[0].id, true)
            .await
            .expect("the phone is waiting"),
        PairDecided::Paired
    );
    tokio::time::timeout(Duration::from_secs(10), waiting.owner_answer())
        .await
        .expect("the answer in time")
        .expect("the owner's Allow");
    let bounds = waiting.bounds().clone();
    let mut client = SealedClient::resume(&waiting.pinned(), &phone, "/ws")
        .await
        .expect("the allowed phone resumes");
    assert_eq!(&bounds, client.bounds());
    let buckets = RecordBuckets::new(vec![61, 700, 9001, 65519]).expect("buckets");
    let declared = LinkBounds {
        max_frame: MAX_FRAME,
        handshake_timeout: AUTH_TIMEOUT,
        keystrokes: KeystrokePolicy::from_millis(7, 11, 29, 700, &buckets).expect("pacing"),
        buckets,
    };
    assert_eq!(
        (link.handshake_timeout(), client.bounds()),
        (AUTH_TIMEOUT, &declared)
    );
    let first = tokio::time::timeout(Duration::from_secs(10), client.recv())
        .await
        .expect("a first frame in time")
        .expect("a sealed frame");
    assert_eq!(first, Inbound::Frame(b"\x03[]".to_vec()));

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
    assert!(leaked.is_empty(), "the secret reached the log: {leaked:?}");
    drop(server);
}
