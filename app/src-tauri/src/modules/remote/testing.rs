//! Test fixtures: a desktop served over a temp-dir link store, and a phone
//! driving it through the client the phone itself ships.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use futures_util::{SinkExt, StreamExt};
use hylla_config::Cascade;
use hylla_remote_link::client::{ClientError, PinnedDesktop, SealedClient};
use hylla_remote_link::handshake::{match_code, Initiator, StaticKeypair, KEY_LEN};
use hylla_remote_link::link::PairingLink;
use hylla_remote_link::record::Inbound;
use tauri::{AppHandle, Runtime};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

use super::link_store::{LinkStore, LinkTtls};
use super::server::{start_if_declared, ParkLog, ParkSeen, RemoteError, RemoteServer};

/// What each held phone's waits have come to, by its key ([`RemoteServer::park_seen`]), and
/// how many of each phone's waits the test has already been shown.
pub(crate) struct ParkBook {
    seen: tokio::sync::watch::Receiver<HashMap<[u8; KEY_LEN], ParkLog>>,
    shown: HashMap<[u8; KEY_LEN], usize>,
}

impl ParkBook {
    /// Shows the test only the waits that begin from now on.
    pub(crate) fn new(seen: tokio::sync::watch::Receiver<HashMap<[u8; KEY_LEN], ParkLog>>) -> Self {
        let shown = seen
            .borrow()
            .iter()
            .map(|(public, log)| (*public, log.waits))
            .collect();
        Self { seen, shown }
    }

    /// The newest record of `public`'s waits.
    pub(crate) fn latest(&self, public: &[u8; KEY_LEN]) -> Option<ParkSeen> {
        self.seen.borrow().get(public).map(|log| log.latest)
    }
}

/// Returns once the dial of the phone holding `public` has waited in the pause's hold: a
/// wait the test has not been shown yet, even one that has already ended. A dial that ends
/// with no wait fails the test with how it ended, so a refusal is named at once.
pub(crate) async fn held_by_the_pause<T: fmt::Debug>(
    book: &mut ParkBook,
    public: &[u8; KEY_LEN],
    dial: &mut tokio::task::JoinHandle<T>,
) {
    let shown = book.shown.get(public).copied().unwrap_or(0);
    let seen = &mut book.seen;
    let held = async {
        tokio::select! {
            // The record first, so a dial whose wait and end both came before this look
            // counts as held.
            biased;
            waited = seen.wait_for(|log| log.get(public).is_some_and(|log| log.waits > shown)) => {
                waited
                    .map(|log| log.get(public).map_or(shown, |log| log.waits))
                    .map_err(|_| "the server stopped".to_owned())
            }
            ended = &mut *dial => Err(format!("the dial ended before it was held: {ended:?}")),
        }
    };
    // The test's own patience for the dial to reach the hold, not a bound under test.
    match tokio::time::timeout(Duration::from_secs(10), held).await {
        Ok(Ok(waits)) => {
            book.shown.insert(*public, waits);
        }
        Ok(Err(why)) => panic!("{why}"),
        Err(_) => panic!("the dial was not held within 10 s"),
    }
}

pub(crate) const TTLS: LinkTtls = LinkTtls {
    offer: Duration::from_secs(600),
    device: Duration::from_secs(3600),
};

/// The remote module keeps who is connected, who waits to pair and who types
/// where in process-wide statics, as one app has one of each. A runner that
/// puts every test in one process would let two tests see each other's
/// phones and terminals, so the tests that touch them take turns.
static TURN: Mutex<()> = Mutex::new(());

/// Process environment a turn-holding test sets for itself. It must be back
/// as the first turn found it when the turn ends, as the statics must be, or
/// every later test in the process inherits it.
const ENV: [&str; 3] = ["HOME", "HISTFILE", "XDG_DATA_HOME"];
static ENV_AT_FIRST_TURN: OnceLock<Vec<Option<OsString>>> = OnceLock::new();

/// One test's turn at the remote module's statics. They are as a launch finds
/// them while it is held, and go back to that as it drops, panicking or not.
pub(crate) struct Fresh {
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl Drop for Fresh {
    fn drop(&mut self) {
        super::presence::reset();
        super::requests::reset();
        super::rpc::reset_terminals();
        super::share::reset();
        super::awake::reset();
    }
}

/// Takes the turn, after any test holding it ends. A static found changed is
/// one a test touched without taking the turn, and is named here, since that
/// test and this one could have run at the same time.
pub(crate) fn fresh() -> Fresh {
    let fresh = Fresh {
        // A test that panicked holding the turn still put everything back.
        _turn: TURN
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    };
    ENV_AT_FIRST_TURN.get_or_init(|| ENV.iter().map(std::env::var_os).collect());
    refuse_touched();
    fresh
}

/// Panics naming every remote static not as a launch finds it.
pub(super) fn refuse_touched() {
    let touched = touched();
    assert!(
        touched.is_empty(),
        "a test changed {} without testing::fresh(), or left it changed; every \
         test that touches the remote module's process-wide state takes its \
         turn first and puts back what it set",
        touched.join(", ")
    );
}

fn touched() -> Vec<&'static str> {
    let mut found = Vec::new();
    super::presence::touched(&mut found);
    super::requests::touched(&mut found);
    super::rpc::touched_terminals(&mut found);
    super::share::touched(&mut found);
    super::awake::touched(&mut found);
    if let Some(first) = ENV_AT_FIRST_TURN.get() {
        for (name, was) in ENV.iter().zip(first) {
            if std::env::var_os(name) != *was {
                found.push(*name);
            }
        }
    }
    found
}

/// A running server whose link store lives in a temp dir that lives as long.
pub(crate) struct Served {
    server: RemoteServer,
    dir: tempfile::TempDir,
}

impl Served {
    /// The link store as persisted now, read back beside the running server:
    /// the only route to the desktop's private key a leak check can compare.
    pub(crate) fn on_disk(&self) -> LinkStore {
        store_in(self.dir.path())
    }

    /// Drops the server and keeps its store's directory, so a write that
    /// races the stop is refused by the server rather than by a missing disk.
    pub(crate) fn stop(self) -> tempfile::TempDir {
        let Self { server, dir } = self;
        drop(server);
        dir
    }

    /// Stops the server as a settings save does before serving again.
    pub(crate) fn stop_to_restart(self) -> tempfile::TempDir {
        let Self { server, dir } = self;
        server.stop_to_restart();
        dir
    }
}

impl Deref for Served {
    type Target = RemoteServer;
    fn deref(&self) -> &RemoteServer {
        &self.server
    }
}

impl fmt::Debug for Served {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.server.fmt(f)
    }
}

pub(crate) fn store_in(dir: &std::path::Path) -> LinkStore {
    LinkStore::load_or_create_at(dir, TTLS).expect("a temp link store opens")
}

pub(crate) async fn serve<R: Runtime>(
    cascade: &Cascade,
    app: &AppHandle<R>,
) -> Result<Option<Served>, RemoteError> {
    let dir = tempfile::tempdir().expect("a temp dir");
    let store = store_in(dir.path());
    Ok(start_if_declared(cascade, store, app)
        .await?
        .map(|server| Served { server, dir }))
}

/// The pin a phone holds after pairing with `desktop` at `addr`. The bound is the tests' own
/// patience, not the desktop's declaration, so a slow test host is not read as a refusal.
pub(crate) fn pinned(addr: SocketAddr, desktop: &[u8; KEY_LEN]) -> PinnedDesktop {
    PinnedDesktop {
        addr,
        also: Vec::new(),
        public: *desktop,
        handshake_timeout: Duration::from_secs(10),
    }
}

/// The link the pairing panel would show now.
pub(crate) fn pairing_link(server: &RemoteServer) -> PairingLink {
    let shown = server
        .pairing(SystemTime::now())
        .expect("a pairing link")
        .link();
    PairingLink::parse(&shown).expect("the shown link parses")
}

/// A sealed close's code and reason; any other end is code 0 and the error.
pub(crate) type Ended = (u16, String);

fn ended(e: ClientError) -> Ended {
    match e {
        ClientError::Rejected { code, reason } => (code, reason),
        other => (0, other.to_string()),
    }
}

pub(crate) struct Phone {
    client: SealedClient,
    pub(crate) key: StaticKeypair,
}

/// Held by one whole pairing at a time: see [`Phone::try_pair`].
static PAIRING_TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

impl Phone {
    /// A fresh phone key PAIRed from the server's current pairing link.
    pub(crate) async fn pair(server: &RemoteServer, path: &str) -> Phone {
        let key = StaticKeypair::generate().expect("a phone key");
        Self::try_pair(&pairing_link(server), key, path)
            .await
            .unwrap_or_else(|e| panic!("the pairing was refused: {e:?}"))
    }

    /// PAIRs, has the owner allow it on the desktop, then RESUMEs as the phone
    /// app does: the pairing connection itself never serves.
    ///
    /// The owner's answer ends every phone waiting in the process
    /// (`requests::decide`), and the tests in one process share it, so each
    /// pairing takes its turn from the ask to the answer: another test's
    /// Allow never ends this one's phone.
    pub(crate) async fn try_pair(
        link: &PairingLink,
        key: StaticKeypair,
        path: &str,
    ) -> Result<Phone, Ended> {
        {
            let _turn = PAIRING_TURN.lock().await;
            let waiting = Self::try_ask(link, key.clone(), path).await?;
            waiting.answer(true).await?;
        }
        Self::try_resume(link.addr(), link.desktop_key(), key, path).await
    }

    /// PAIRs and stops where the phone waits for the owner.
    pub(crate) async fn try_ask(
        link: &PairingLink,
        key: StaticKeypair,
        path: &str,
    ) -> Result<Phone, Ended> {
        let client = SealedClient::pair(link, &key, "test phone", path)
            .await
            .map_err(ended)?;
        Ok(Phone { client, key })
    }

    /// The owner's Allow or Deny for this waiting phone, then how the desktop
    /// ended the pairing connection: `pairing_approved` is the only `Ok`.
    pub(crate) async fn answer(mut self, allow: bool) -> Result<(), Ended> {
        let id = self
            .request()
            .expect("the phone is waiting for the owner")
            .id;
        super::requests::decide(&id, allow)
            .await
            .expect("the request is answered");
        self.ended().await
    }

    /// This phone's request as the desktop lists it, found by the match code
    /// its own end of the handshake derives.
    pub(crate) fn request(&self) -> Option<super::requests::PairRequest> {
        let code = self.code();
        super::requests::waiting()
            .into_iter()
            .find(|r| r.code == code)
    }

    /// The match code this phone would show.
    pub(crate) fn code(&self) -> String {
        match_code(self.client.session().handshake_hash()).expect("a match code")
    }

    /// How the desktop ended this waiting connection: `pairing_approved` is the
    /// only `Ok`.
    pub(crate) async fn ended(&mut self) -> Result<(), Ended> {
        match self.recv().await {
            Err((code, reason)) if (code, reason.as_str()) == super::server::CLOSE_APPROVED => {
                Ok(())
            }
            Err(ended) => Err(ended),
            Ok(frame) => panic!("a waiting phone was served a frame: {frame:?}"),
        }
    }

    pub(crate) async fn try_resume(
        addr: SocketAddr,
        desktop: &[u8; KEY_LEN],
        key: StaticKeypair,
        path: &str,
    ) -> Result<Phone, Ended> {
        let client = SealedClient::resume(&pinned(addr, desktop), &key, path)
            .await
            .map_err(ended)?;
        Ok(Phone { client, key })
    }

    pub(crate) fn desktop(&self) -> [u8; KEY_LEN] {
        *self.client.session().remote_static()
    }

    pub(crate) async fn send(&mut self, frame: &[u8]) {
        self.client.send(frame).await.expect("the frame is sent");
    }

    /// The next whole frame, or how the link ended. Unbounded, like the
    /// phone's own read: callers bound it.
    pub(crate) async fn recv(&mut self) -> Result<Vec<u8>, Ended> {
        match self.client.recv().await {
            Ok(Inbound::Frame(frame)) => Ok(frame),
            Ok(Inbound::Close { code, reason }) => Err((code, reason)),
            Err(e) => Err(ended(e)),
        }
    }

    pub(crate) async fn close(self) {
        self.client
            .close(1000, "done")
            .await
            .expect("the close handshake completes");
    }
}

/// A raw WebSocket carrying `origin`, then a RESUME hello: what a browser
/// page holding an enrolled key would see. `Ok` is the desktop's reply.
pub(crate) async fn resume_hello_from(
    addr: SocketAddr,
    path: &str,
    origin: &str,
    key: &StaticKeypair,
    desktop: &[u8; KEY_LEN],
) -> Result<(), Ended> {
    let mut request = format!("ws://{addr}{path}")
        .into_client_request()
        .expect("a request");
    request
        .headers_mut()
        .insert("Origin", origin.parse().expect("an origin"));
    let (mut ws, _) = tokio_tungstenite::connect_async(request)
        .await
        .expect("the upgrade");
    let (_, hello) = Initiator::resume(key, desktop, path.as_bytes()).expect("a hello");
    ws.send(Message::Binary(hello.into()))
        .await
        .expect("the hello");
    first_answer(&mut ws).await
}

/// A genuine RESUME hello for `key`, then a CONFIRM that does not open: what a
/// replayed recording of that phone looks like to the desktop, which names the
/// phone and then cannot finish proving it. `Ok` is how the desktop ended it.
pub(crate) async fn resume_then_bad_confirm(
    addr: SocketAddr,
    path: &str,
    key: &StaticKeypair,
    desktop: &[u8; KEY_LEN],
) -> Ended {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{path}"))
        .await
        .expect("the upgrade");
    let (_, hello) = Initiator::resume(key, desktop, path.as_bytes()).expect("a hello");
    ws.send(Message::Binary(hello.into()))
        .await
        .expect("the hello");
    if let Err(refused) = first_answer(&mut ws).await {
        return refused;
    }
    // Right length for a sealed CONFIRM, wrong bytes: only the phone that ran
    // this exchange can produce the one that opens.
    ws.send(Message::Binary(vec![0u8; 17].into()))
        .await
        .expect("the confirm");
    match tokio::time::timeout(Duration::from_secs(15), ws.next()).await {
        Ok(Some(Ok(Message::Close(Some(f))))) => (u16::from(f.code), f.reason.to_string()),
        other => (0, format!("{other:?}")),
    }
}

/// What the desktop answers a genuine RESUME hello for `key` with, and nothing
/// after it: what a replayed recording of that hello looks like. `Ok` is a reply.
pub(crate) async fn resume_hello(
    addr: SocketAddr,
    path: &str,
    key: &StaticKeypair,
    desktop: &[u8; KEY_LEN],
) -> Result<(), Ended> {
    let (_, hello) = Initiator::resume(key, desktop, path.as_bytes()).expect("a hello");
    answer_to(addr, path, Message::Binary(hello.into())).await
}

/// What the desktop answers `first` with, sent as the first message.
pub(crate) async fn answer_to(addr: SocketAddr, path: &str, first: Message) -> Result<(), Ended> {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{path}"))
        .await
        .expect("the upgrade");
    ws.send(first).await.expect("the first message");
    first_answer(&mut ws).await
}

/// `first` and then `filler` the desktop will never read, so its socket still
/// holds unread bytes when it lets go. A socket dropped in that state closes
/// ABORTIVELY on macOS, and the RST discards whatever the peer had buffered —
/// including the refusal this returns.
pub(crate) async fn answer_to_still_talking(
    addr: SocketAddr,
    path: &str,
    first: Message,
    filler: usize,
) -> Result<(), Ended> {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{path}"))
        .await
        .expect("the upgrade");
    ws.send(first).await.expect("the first message");
    // A send that fails is the peer having gone already; what matters is what
    // this end can still READ, which is what the phone's user is told.
    for _ in 0..filler {
        if ws
            .send(Message::Binary(vec![0u8; 4096].into()))
            .await
            .is_err()
        {
            break;
        }
    }
    first_answer(&mut ws).await
}

/// A connection that sends nothing: what the desktop does at its bound.
pub(crate) async fn answer_to_silence(addr: SocketAddr, path: &str) -> Result<(), Ended> {
    let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{path}"))
        .await
        .expect("the upgrade");
    first_answer(&mut ws).await
}

async fn first_answer(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Result<(), Ended> {
    match tokio::time::timeout(Duration::from_secs(15), ws.next()).await {
        Ok(Some(Ok(Message::Binary(_)))) => Ok(()),
        Ok(Some(Ok(Message::Close(Some(f))))) => Err((u16::from(f.code), f.reason.to_string())),
        other => Err((0, format!("{other:?}"))),
    }
}

/// Every byte one proxied TCP connection carried, per direction.
#[derive(Clone, Debug, Default)]
pub(crate) struct Transcript {
    pub(crate) up: Vec<u8>,
    pub(crate) down: Vec<u8>,
}

/// A passive TCP proxy that records what a network sniffer between phone and
/// desktop would see, byte for byte, before forwarding it.
pub(crate) struct Recorder {
    addr: SocketAddr,
    connections: Arc<Mutex<Vec<Arc<Mutex<Transcript>>>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Recorder {
    pub(crate) async fn start(upstream: SocketAddr) -> Recorder {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a recorder port");
        let addr = listener.local_addr().expect("the recorder address");
        let connections: Arc<Mutex<Vec<Arc<Mutex<Transcript>>>>> = Arc::default();
        let into = connections.clone();
        let task = tokio::spawn(async move {
            while let Ok((phone, _)) = listener.accept().await {
                let desktop = tokio::net::TcpStream::connect(upstream)
                    .await
                    .expect("the desktop answers the recorder");
                let log: Arc<Mutex<Transcript>> = Arc::default();
                into.lock().expect("recorder lock").push(log.clone());
                let (phone_read, phone_write) = phone.into_split();
                let (desktop_read, desktop_write) = desktop.into_split();
                tokio::spawn(pump(phone_read, desktop_write, log.clone(), Direction::Up));
                tokio::spawn(pump(desktop_read, phone_write, log, Direction::Down));
            }
        });
        Recorder {
            addr,
            connections,
            task,
        }
    }

    pub(crate) fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub(crate) fn transcripts(&self) -> Vec<Transcript> {
        self.connections
            .lock()
            .expect("recorder lock")
            .iter()
            .map(|t| t.lock().expect("transcript lock").clone())
            .collect()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Up,
    Down,
}

/// Records before forwarding, so nothing the peer reacts to is missing from
/// the transcript when the reaction is observed.
async fn pump(
    mut from: tokio::net::tcp::OwnedReadHalf,
    mut to: tokio::net::tcp::OwnedWriteHalf,
    log: Arc<Mutex<Transcript>>,
    direction: Direction,
) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = vec![0u8; 16 * 1024];
    loop {
        let n = match from.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        {
            let mut t = log.lock().expect("transcript lock");
            match direction {
                Direction::Up => t.up.extend_from_slice(&buf[..n]),
                Direction::Down => t.down.extend_from_slice(&buf[..n]),
            }
        }
        if to.write_all(&buf[..n]).await.is_err() {
            break;
        }
    }
    // The other side is gone; the half-close is all that is left to pass on.
    let _ = to.shutdown().await;
}

/// The WebSocket messages after the HTTP upgrade in one direction of a
/// transcript, unmasked: a client masks every frame (RFC 6455 §5.3), so a
/// search of the raw bytes alone would miss a plaintext the phone sent.
pub(crate) fn ws_messages(stream: &[u8]) -> Result<Vec<(u8, Vec<u8>)>, String> {
    let head_end = stream
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("no HTTP upgrade in the transcript")?;
    let mut rest = &stream[head_end + 4..];
    let mut out: Vec<(u8, Vec<u8>)> = Vec::new();
    while !rest.is_empty() {
        let short = || format!("a frame is cut short with {} bytes left", rest.len());
        let (&b0, &b1) = (
            rest.first().ok_or_else(short)?,
            rest.get(1).ok_or_else(short)?,
        );
        let opcode = b0 & 0x0f;
        let (len, mut at) = match b1 & 0x7f {
            126 => {
                let b = rest.get(2..4).ok_or_else(short)?;
                (usize::from(u16::from_be_bytes([b[0], b[1]])), 4)
            }
            127 => {
                let b: [u8; 8] = rest
                    .get(2..10)
                    .ok_or_else(short)?
                    .try_into()
                    .map_err(|_| short())?;
                (
                    usize::try_from(u64::from_be_bytes(b)).map_err(|_| short())?,
                    10,
                )
            }
            n => (usize::from(n), 2),
        };
        let mask: Option<[u8; 4]> = if b1 & 0x80 != 0 {
            let m = rest.get(at..at + 4).ok_or_else(short)?;
            at += 4;
            Some([m[0], m[1], m[2], m[3]])
        } else {
            None
        };
        let mut payload = rest.get(at..at + len).ok_or_else(short)?.to_vec();
        if let Some(mask) = mask {
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }
        match (opcode, out.last_mut()) {
            (0, Some(last)) => last.1.extend_from_slice(&payload),
            _ => out.push((opcode, payload)),
        }
        rest = &rest[at + len..];
    }
    Ok(out)
}

#[cfg(unix)]
mod proofs {
    use std::path::Path;
    use std::time::Instant;

    use hylla_config::Layer;
    use hylla_remote_link::handshake::{fingerprint, Responder};
    use hylla_remote_link::link::PairingSecret;
    use portable_pty::CommandBuilder;
    use tauri::ipc::Channel;
    use tokio::sync::mpsc;
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
    use tokio_tungstenite::tungstenite::Error as WsError;

    use super::*;
    use crate::modules::pty::test_support;

    const WS: &str = "/ws";
    const BINARY: u8 = 0x02;

    fn rejected() -> Ended {
        (4000, "rejected".to_owned())
    }

    /// What a phone that proved a key this desktop unpaired is told.
    fn removed() -> Ended {
        (4011, "device_removed".to_owned())
    }

    async fn server() -> Served {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            [
                ("HYLLA_REMOTE_TERMINAL__BIND", "127.0.0.1:0"),
                ("HYLLA_REMOTE_TERMINAL__ORIGINS", "tauri://localhost"),
                ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "1048576"),
                ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "256"),
                ("HYLLA_REMOTE_TERMINAL__OSC_SELECTORS", "0,2,8"),
                ("HYLLA_REMOTE_TERMINAL__OSC_MAX_BYTES", "65536"),
                ("HYLLA_REMOTE_TERMINAL__REPLY_HOLD_MAX", "256"),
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
                ("HYLLA_REMOTE_TERMINAL__RECORD_BUCKETS", "64,256,1024,65519"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_TICK_MS", "1"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MIN_MS", "2"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_CHAFF_MAX_MS", "5"),
                ("HYLLA_REMOTE_TERMINAL__KEYSTROKE_RECORD_BYTES", "256"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned())),
        ));
        serve(&cascade, &crate::modules::remote::mock_app_handle())
            .await
            .expect("server starts")
            .expect("bind declared")
    }

    /// The child appends what it reads to `typed`, so the file counts exactly
    /// how many times input reached the PTY; the tty's echo still goes back to
    /// the phone.
    fn appending_pty(id: u32, typed: &Path) -> test_support::Spawned {
        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.arg("-c");
        cmd.arg(format!("exec /bin/cat >> '{}'", typed.display()));
        test_support::spawn(id, cmd, Channel::new(|_| Ok(())))
    }

    fn cat(id: u32) -> test_support::Spawned {
        test_support::spawn(
            id,
            CommandBuilder::new("/bin/cat"),
            Channel::new(|_| Ok(())),
        )
    }

    fn count(hay: &[u8], needle: &[u8]) -> usize {
        hay.windows(needle.len()).filter(|w| *w == needle).count()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    async fn next(phone: &mut Phone) -> Result<Vec<u8>, Ended> {
        tokio::time::timeout(Duration::from_secs(10), phone.recv())
            .await
            .unwrap_or_else(|_| Err((0, "nothing within 10 s".to_owned())))
    }

    async fn sessions(phone: &mut Phone) -> serde_json::Value {
        let frame = next(phone).await.expect("SESSIONS, not a close");
        assert_eq!(frame.first(), Some(&0x03), "the first frame is SESSIONS");
        serde_json::from_slice(&frame[1..]).expect("SESSIONS json")
    }

    /// Admitted means the desktop sent SESSIONS over the sealed link.
    async fn admitted(attempt: Result<Phone, Ended>) -> Result<(), Ended> {
        let mut phone = attempt?;
        match next(&mut phone).await {
            Ok(frame) if frame.first() == Some(&0x03) => Ok(()),
            Ok(other) => Err((0, format!("admitted without SESSIONS: {other:?}"))),
            Err(e) => Err(e),
        }
    }

    async fn attach(phone: &mut Phone, id: u32) {
        let mut frame = vec![0x02];
        frame.extend(id.to_string().into_bytes());
        phone.send(&frame).await;
        loop {
            match next(phone).await.expect("attached").as_slice() {
                [0x02, 0x02] => return,
                _ => continue,
            }
        }
    }

    fn input(bytes: &[u8]) -> Vec<u8> {
        let mut frame = vec![0x00];
        frame.extend_from_slice(bytes);
        frame
    }

    fn device_id(server: &RemoteServer, key: &StaticKeypair) -> String {
        let print = fingerprint(key.public()).expect("a fingerprint");
        server
            .pairing(SystemTime::now())
            .expect("a pairing")
            .devices()
            .iter()
            .find(|d| d.fingerprint == print)
            .expect("the phone is enrolled")
            .id
            .clone()
    }

    type Bytes = Arc<Mutex<Vec<u8>>>;

    /// An attached phone whose reads run in their own task: collects Output,
    /// types what it is handed, and yields how its link ended.
    struct Viewer {
        typist: mpsc::UnboundedSender<Vec<u8>>,
        output: Bytes,
        ended: tokio::task::JoinHandle<Ended>,
    }

    fn view(mut phone: Phone) -> Viewer {
        let (typist, mut typed) = mpsc::unbounded_channel::<Vec<u8>>();
        let output: Bytes = Arc::default();
        let into = output.clone();
        let ended = tokio::spawn(async move {
            loop {
                tokio::select! {
                    frame = phone.recv() => match frame {
                        Ok(b) if b.first() == Some(&0x00) => {
                            into.lock().expect("output lock").extend_from_slice(&b[1..]);
                        }
                        Ok(_) => {}
                        Err(ended) => return ended,
                    },
                    Some(frame) = typed.recv() => phone.send(&frame).await,
                }
            }
        });
        Viewer {
            typist,
            output,
            ended,
        }
    }

    async fn wait_for(what: &str, bytes: &Bytes, needle: &[u8], times: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while count(&bytes.lock().expect("output lock"), needle) < times {
            assert!(Instant::now() < deadline, "{what}: never saw it {times}x");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn ended(viewer: Viewer) -> Ended {
        tokio::time::timeout(Duration::from_secs(10), viewer.ended)
            .await
            .unwrap_or_else(|_| Ok((0, "still open after 10 s".to_owned())))
            .expect("the viewer task")
    }

    fn file_count(path: &Path, needle: &[u8]) -> usize {
        count(&std::fs::read(path).unwrap_or_default(), needle)
    }

    /// `Some` once the connection is over, carrying its close if it had one.
    fn verdict(
        message: Option<Result<Message, WsError>>,
        replies: &mut usize,
    ) -> Option<Option<Ended>> {
        match message {
            Some(Ok(Message::Binary(_))) => {
                *replies += 1;
                None
            }
            Some(Ok(Message::Close(f))) => {
                Some(f.map(|f| (u16::from(f.code), f.reason.to_string())))
            }
            Some(Ok(_)) => None,
            Some(Err(_)) | None => Some(None),
        }
    }

    /// Sends `messages` in order to a fresh `/ws` connection, pausing after
    /// each for the desktop's answer, as an attacker replaying a capture would.
    /// Returns how many binary messages came back and the close, if any.
    async fn replay(addr: SocketAddr, messages: Vec<Vec<u8>>) -> (usize, Option<Ended>) {
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}{WS}"))
            .await
            .expect("the upgrade");
        let mut replies = 0;
        for message in messages {
            if ws.send(Message::Binary(message.into())).await.is_err() {
                break;
            }
            while let Ok(message) =
                tokio::time::timeout(Duration::from_millis(500), ws.next()).await
            {
                if let Some(close) = verdict(message, &mut replies) {
                    return (replies, close);
                }
            }
        }
        loop {
            match tokio::time::timeout(Duration::from_secs(15), ws.next()).await {
                Ok(message) => {
                    if let Some(close) = verdict(message, &mut replies) {
                        return (replies, close);
                    }
                }
                Err(_) => return (replies, None),
            }
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sniffed_session_transcript_holds_no_secret_and_replaying_it_is_refused() {
        let _fresh = super::fresh();
        const ID: u32 = 4646;
        let dir = tempfile::tempdir().expect("a temp dir");
        let typed = dir.path().join("typed");
        let pty = appending_pty(ID, &typed);
        let server = server().await;
        let recorder = Recorder::start(server.addr()).await;
        let shown = pairing_link(&server);
        let through = PairingLink::new(
            recorder.addr(),
            *shown.desktop_key(),
            shown.secret().clone(),
            shown.handshake_timeout(),
        )
        .expect("a link through the recorder");
        let key = StaticKeypair::generate().expect("a phone key");
        let canary = format!("canary-{}", uuid::Uuid::new_v4().simple());

        let mut paired = Phone::try_pair(&through, key.clone(), WS)
            .await
            .expect("the pairing admits through the recorder");
        let listed = sessions(&mut paired).await;
        let pid = listed
            .as_array()
            .expect("an array")
            .iter()
            .find(|s| s["id"] == ID)
            .and_then(|s| s["shell_pid"].as_u64())
            .expect("the session and its shell pid are listed")
            .to_string();
        paired.close().await;

        let mut resumed = Phone::try_resume(recorder.addr(), shown.desktop_key(), key.clone(), WS)
            .await
            .expect("the resume admits through the recorder");
        sessions(&mut resumed).await;
        attach(&mut resumed, ID).await;
        let mut echoed = Vec::new();
        resumed.send(&input(format!("{canary}\n").as_bytes())).await;
        while count(&echoed, canary.as_bytes()) == 0 {
            if let Some((0x00, bytes)) = next(&mut resumed).await.expect("the echo").split_first() {
                echoed.extend_from_slice(bytes);
            }
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while file_count(&typed, canary.as_bytes()) == 0 {
            assert!(
                Instant::now() < deadline,
                "the canary never reached the PTY"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        resumed.close().await;

        let transcripts = recorder.transcripts();
        let desktop_private = *server.on_disk().keypair().private();
        let secret = *shown.secret().as_bytes();
        let mut payloads: Vec<u8> = Vec::new();
        let mut replays: Vec<Vec<Vec<u8>>> = Vec::new();
        for t in &transcripts {
            let up = ws_messages(&t.up).expect("the phone's side parses");
            let down = ws_messages(&t.down).expect("the desktop's side parses");
            for (_, payload) in up.iter().chain(&down) {
                payloads.extend_from_slice(payload);
            }
            replays.push(
                up.into_iter()
                    .filter(|(op, _)| *op == BINARY)
                    .map(|(_, p)| p)
                    .collect(),
            );
        }
        let raw: Vec<u8> = transcripts
            .iter()
            .flat_map(|t| t.up.iter().chain(&t.down).copied())
            .collect();
        let anywhere = |needle: &[u8]| count(&raw, needle) + count(&payloads, needle);
        let leaks: Vec<(&str, usize)> = [
            ("offer secret", anywhere(&secret)),
            ("offer secret hex", anywhere(hex(&secret).as_bytes())),
            (
                "offer secret HEX",
                anywhere(hex(&secret).to_uppercase().as_bytes()),
            ),
            ("phone private key", anywhere(key.private())),
            (
                "phone private key hex",
                anywhere(hex(key.private()).as_bytes()),
            ),
            ("desktop private key", anywhere(&desktop_private)),
            (
                "desktop private key hex",
                anywhere(hex(&desktop_private).as_bytes()),
            ),
            ("canary", anywhere(canary.as_bytes())),
            ("shell pid", count(&payloads, pid.as_bytes())),
            ("SESSIONS field", anywhere(b"shell_pid")),
        ]
        .into_iter()
        .filter(|(_, n)| *n > 0)
        .collect();

        let refusals = {
            let mut out = Vec::new();
            for messages in replays.clone() {
                out.push(replay(server.addr(), messages).await);
            }
            out
        };
        tokio::time::sleep(Duration::from_millis(500)).await;

        assert_eq!(
            (
                transcripts.len(),
                replays
                    .iter()
                    .map(Vec::len)
                    .map(|n| n >= 2)
                    .collect::<Vec<_>>(),
                count(&echoed, canary.as_bytes()) > 0,
                anywhere(b"GET /ws") > 0,
                leaks,
                refusals,
                file_count(&typed, canary.as_bytes()),
                pty.alive(),
            ),
            (
                // The pairing, the RESUME that follows the owner's Allow, and
                // the RESUME after it.
                3,
                vec![true, true, true],
                true,
                true,
                vec![],
                vec![
                    (0, Some(rejected())),
                    (1, Some(rejected())),
                    (1, Some(rejected()))
                ],
                1,
                true,
            ),
        );
    }

    /// What an active relay holding its own static key achieved with one
    /// intercepted phone connection.
    #[derive(Debug, PartialEq, Eq)]
    struct Relayed {
        /// It opened the phone's hello and completed the phone's handshake.
        phone_leg: bool,
        /// The desktop's answer to the phone's hello forwarded verbatim, then,
        /// if the desktop replied, a CONFIRM the relay forged.
        forwarded: (usize, Option<Ended>),
        /// The desktop's answer to a PAIR in the relay's own key, keyed with the
        /// only secret it can have: a guess.
        own_pair: Result<(), Ended>,
        /// The desktop's answer to a RESUME in the relay's own key.
        own_resume: Result<(), Ended>,
    }

    /// Terminates one phone connection as a desktop with `relay`'s key, and
    /// tries everything it can against the real desktop with what it holds:
    /// its own keys, every byte on the wire, and the desktop's public key.
    async fn relay_once(
        listener: tokio::net::TcpListener,
        relay: StaticKeypair,
        desktop: SocketAddr,
        desktop_key: [u8; KEY_LEN],
    ) -> Relayed {
        let (stream, _) = listener.accept().await.expect("the phone connects");
        let mut phone = tokio_tungstenite::accept_async(stream)
            .await
            .expect("the phone's upgrade");
        let hello = loop {
            match phone.next().await {
                Some(Ok(Message::Binary(b))) => break b.to_vec(),
                Some(Ok(_)) => continue,
                other => panic!("the phone sent no hello: {other:?}"),
            }
        };
        let guess = *StaticKeypair::generate().expect("random bytes").public();

        let phone_leg = match Responder::read_hello(&relay, WS.as_bytes(), &hello, Some(&guess)) {
            Ok(responder) => {
                let (awaiting, reply) = responder.respond().expect("message 2");
                phone
                    .send(Message::Binary(reply.into()))
                    .await
                    .expect("the reply");
                match phone.next().await {
                    Some(Ok(Message::Binary(confirm))) => awaiting.admit(&confirm).is_ok(),
                    _ => false,
                }
            }
            Err(_) => false,
        };

        let forwarded = {
            let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{desktop}{WS}"))
                .await
                .expect("the desktop's upgrade");
            ws.send(Message::Binary(hello.into()))
                .await
                .expect("the forwarded hello");
            let mut replies = 0;
            let close = loop {
                match tokio::time::timeout(Duration::from_secs(15), ws.next()).await {
                    Ok(Some(Ok(Message::Binary(_)))) => {
                        replies += 1;
                        let forged = vec![0x5a; 17];
                        if ws.send(Message::Binary(forged.into())).await.is_err() {
                            break None;
                        }
                    }
                    Ok(Some(Ok(Message::Close(f)))) => {
                        break f.map(|f| (u16::from(f.code), f.reason.to_string()))
                    }
                    Ok(Some(Ok(_))) => {}
                    _ => break None,
                }
            };
            (replies, close)
        };

        let own_pair = admitted(
            Phone::try_pair(
                &PairingLink::new(
                    desktop,
                    desktop_key,
                    PairingSecret::from_bytes(guess),
                    Duration::from_secs(10),
                )
                .expect("a link"),
                relay.clone(),
                WS,
            )
            .await,
        )
        .await;
        let own_resume = admitted(Phone::try_resume(desktop, &desktop_key, relay, WS).await).await;

        // The phone is owed nothing; a close it may not wait for is best effort.
        let _ = phone
            .close(Some(CloseFrame {
                code: 4000.into(),
                reason: "rejected".into(),
            }))
            .await;
        Relayed {
            phone_leg,
            forwarded,
            own_pair,
            own_resume,
        }
    }

    async fn relay(
        server: &RemoteServer,
        relay: &StaticKeypair,
    ) -> (SocketAddr, tokio::task::JoinHandle<Relayed>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a relay port");
        let addr = listener.local_addr().expect("the relay address");
        let desktop_key = *pairing_link(server).desktop_key();
        let task = tokio::spawn(relay_once(
            listener,
            relay.clone(),
            server.addr(),
            desktop_key,
        ));
        (addr, task)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_active_relay_with_its_own_keys_completes_neither_side() {
        let _fresh = super::fresh();
        let server = server().await;
        let shown = pairing_link(&server);
        let relay_key = StaticKeypair::generate().expect("a relay key");

        // PAIR: the phone was handed a link whose k is the relay's key.
        let (relay_addr, relayed) = relay(&server, &relay_key).await;
        let tampered = PairingLink::new(
            relay_addr,
            *relay_key.public(),
            shown.secret().clone(),
            shown.handshake_timeout(),
        )
        .expect("a tampered link");
        let victim = StaticKeypair::generate().expect("a phone key");
        let phone_pair = admitted(Phone::try_pair(&tampered, victim.clone(), WS).await).await;
        let on_pair = relayed.await.expect("the relay task");

        // The offer the relay tried to ride is still open: the genuine phone
        // pairs with it directly.
        let genuine = admitted(Phone::try_pair(&shown, victim.clone(), WS).await).await;

        // RESUME: the enrolled phone pins the real desktop key but its route
        // runs through the relay.
        let (relay_addr, relayed) = relay(&server, &relay_key).await;
        let phone_resume =
            admitted(Phone::try_resume(relay_addr, shown.desktop_key(), victim.clone(), WS).await)
                .await;
        let on_resume = relayed.await.expect("the relay task");

        let enrolled: Vec<[u8; KEY_LEN]> = server
            .on_disk()
            .devices()
            .iter()
            .map(|d| d.public)
            .collect();

        let refused = |r: &Result<(), Ended>| r.is_err();
        assert_eq!(
            (
                refused(&phone_pair),
                on_pair,
                genuine,
                refused(&phone_resume),
                on_resume,
                enrolled,
            ),
            (
                true,
                Relayed {
                    phone_leg: false,
                    forwarded: (0, Some(rejected())),
                    own_pair: Err(rejected()),
                    own_resume: Err(rejected()),
                },
                Ok(()),
                true,
                Relayed {
                    phone_leg: false,
                    forwarded: (1, Some(rejected())),
                    own_pair: Err(rejected()),
                    own_resume: Err(rejected()),
                },
                vec![*victim.public()],
            ),
            "phone pair {phone_pair:?}, phone resume {phone_resume:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn revoking_a_device_ends_its_live_session_and_refuses_its_next_handshake_while_the_other_device_stays(
    ) {
        let _fresh = super::fresh();
        const A_ID: u32 = 4647;
        const B_ID: u32 = 4648;
        let a_pty = cat(A_ID);
        let b_pty = cat(B_ID);
        let server = server().await;
        let desktop = *pairing_link(&server).desktop_key();

        let mut a = Phone::pair(&server, WS).await;
        sessions(&mut a).await;
        attach(&mut a, A_ID).await;
        let a_key = a.key.clone();
        let a = view(a);
        let mut b = Phone::pair(&server, WS).await;
        sessions(&mut b).await;
        attach(&mut b, B_ID).await;
        let b_key = b.key.clone();
        let b = view(b);

        a.typist.send(input(b"a-before\n")).expect("a types");
        wait_for("a is live", &a.output, b"a-before\r\n", 2).await;

        server
            .revoke(&device_id(&server, &a_key))
            .expect("the revoke lands");
        let a_ended = ended(a).await;

        b.typist.send(input(b"b-after\n")).expect("b types");
        wait_for("b stays live", &b.output, b"b-after\r\n", 2).await;
        let b_still_open = !b.ended.is_finished();

        let addr = server.addr();
        let a_resume = admitted(Phone::try_resume(addr, &desktop, a_key.clone(), WS).await).await;
        let b_resume = admitted(Phone::try_resume(addr, &desktop, b_key.clone(), WS).await).await;
        let listed: Vec<[u8; KEY_LEN]> = server
            .on_disk()
            .devices()
            .iter()
            .map(|d| d.public)
            .collect();

        assert_eq!(
            (
                a_ended,
                b_still_open,
                a_resume,
                b_resume,
                listed,
                a_pty.alive(),
            ),
            (
                removed(),
                true,
                Err(removed()),
                Ok(()),
                vec![*b_key.public()],
                true,
            ),
        );
        drop((b_pty, b));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rotating_the_desktop_key_refuses_every_enrolled_phone_until_it_pairs_again() {
        let _fresh = super::fresh();
        const ID: u32 = 4649;
        let pty = cat(ID);
        let server = server().await;
        let old = pairing_link(&server);

        let mut a = Phone::pair(&server, WS).await;
        sessions(&mut a).await;
        attach(&mut a, ID).await;
        let a_key = a.key.clone();
        let a = view(a);
        let mut b = Phone::pair(&server, WS).await;
        sessions(&mut b).await;
        let b_key = b.key.clone();

        server.rotate().expect("the rotation lands");
        let a_ended = ended(a).await;
        let b_ended = next(&mut b).await;

        let addr = server.addr();
        let new = pairing_link(&server);
        let resume = |desktop: [u8; KEY_LEN], key: &StaticKeypair| {
            let key = key.clone();
            async move { admitted(Phone::try_resume(addr, &desktop, key, WS).await).await }
        };
        let before = (
            resume(*old.desktop_key(), &a_key).await,
            resume(*old.desktop_key(), &b_key).await,
            resume(*new.desktop_key(), &a_key).await,
            resume(*new.desktop_key(), &b_key).await,
            admitted(Phone::try_pair(&old, StaticKeypair::generate().expect("a key"), WS).await)
                .await,
        );

        let a_repaired = admitted(Phone::try_pair(&new, a_key.clone(), WS).await).await;
        let after_a = (
            resume(*new.desktop_key(), &a_key).await,
            resume(*new.desktop_key(), &b_key).await,
        );
        let b_repaired =
            admitted(Phone::try_pair(&pairing_link(&server), b_key.clone(), WS).await).await;
        let after_b = resume(*new.desktop_key(), &b_key).await;

        assert_eq!(
            (
                new.desktop_key() != old.desktop_key(),
                a_ended,
                b_ended,
                before,
                (a_repaired, after_a),
                (b_repaired, after_b),
                pty.alive(),
            ),
            (
                true,
                // Both links proved their phones, so each is told it was removed; a later dial
                // under either desktop key cannot prove the pairing and is refused uniformly.
                removed(),
                Err(removed()),
                (
                    Err(rejected()),
                    Err(rejected()),
                    Err(rejected()),
                    Err(rejected()),
                    Err(rejected()),
                ),
                (Ok(()), (Ok(()), Err(rejected()))),
                (Ok(()), Ok(())),
                true,
            ),
        );
    }

    /// Two tests in one process each pair a phone with their own desktop at
    /// the same moment. The owner's answer ends every waiting request in the
    /// process, so without a turn each takes, one test's Allow ends the other
    /// test's phone.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn phones_paired_at_once_on_their_own_desktops_all_pair() {
        // The turn keeps other tests out; the eight pairings here still race.
        let _fresh = super::fresh();
        const AT_ONCE: usize = 8;
        let mut desktops = Vec::new();
        for _ in 0..AT_ONCE {
            desktops.push(server().await);
        }
        let paired = futures_util::future::join_all(desktops.iter().map(|d| async move {
            let link = pairing_link(d);
            let key = StaticKeypair::generate().expect("a phone key");
            admitted(Phone::try_pair(&link, key, WS).await).await
        }))
        .await;
        let enrolled: Vec<usize> = desktops
            .iter()
            .map(|d| d.on_disk().devices().len())
            .collect();
        assert_eq!(
            (paired, enrolled),
            (vec![Ok(()); AT_ONCE], vec![1; AT_ONCE]),
        );
    }
}
