//! In-process desktop responder for client acceptance tests: real sockets, real tungstenite, real
//! snow, no desktop app. It is the desktop's side of the handshake reduced to what a client can
//! observe — uniform 4000 refusal, one-time offer, enrolled-key RESUME, the sealed ADMIT carrying
//! its declared bounds — plus a per-connection
//! handle the test drives. One shared responder so the crate's tests and the phone shell's tests
//! exercise the same desktop behaviour. Test-only: it panics on harness failures and is compiled
//! only under the `test-responder` feature.
//!
//! Under that feature the client also writes through [`PhoneStream`], so a test can hold the
//! phone's writes ([`DesktopLink::phone_writes`]) and know a send is stuck without timing it.

use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

use crate::handshake::{HASH_LEN, KEY_LEN, Mode, PSK_LEN, Responder, StaticKeypair};
use crate::link::{PairingLink, PairingSecret};
use crate::record::{Inbound, LinkBounds, RecordCodec};

/// The desktop's uniform pre-admission refusal.
pub const REJECT_CODE: u16 = 4000;
pub const REJECT_REASON: &str = "rejected";
/// Bounds every wait on the responder so a broken client fails the test instead of hanging it.
const WAIT: Duration = Duration::from_secs(5);
/// Far above what a kernel queues for one unread socket, so a sample reports the whole queue.
const UNREAD_SAMPLE: usize = 64 * 1024 * 1024;
/// A peek on an empty queue waits for data; this is how long it takes to mean "nothing queued".
const UNREAD_WAIT: Duration = Duration::from_millis(100);

/// One admitted connection, reported once CONFIRM has been verified.
#[derive(Debug)]
pub struct Admitted {
    pub mode: Mode,
    pub phone: [u8; KEY_LEN],
    pub label: Option<String>,
    pub handshake_hash: [u8; HASH_LEN],
    pub link: DesktopLink,
}

#[derive(Debug, Default)]
pub struct DesktopState {
    pub offer: Option<[u8; PSK_LEN]>,
    pub enrolled: Vec<[u8; KEY_LEN]>,
    /// Refuses every connection after a valid CONFIRM, as the desktop does when the offer was
    /// consumed by a racing phone or the enrollment write failed.
    pub refuse_admission: bool,
    /// The owner's answer to a PAIR, sent sealed the moment the phone waits for it. `None`
    /// leaves the PAIR link open for the test to drive.
    pub pair_answer: Option<(u16, String)>,
}

#[derive(Debug)]
enum Command {
    Frame(Vec<u8>),
    Close { code: u16, reason: String },
    StopReading(oneshot::Sender<()>),
    SilentAfterClose(oneshot::Sender<()>),
    ReadAgain,
    UnreadBytes(oneshot::Sender<usize>),
}

/// What [`DesktopLink::next_within`] saw.
#[derive(Debug, PartialEq, Eq)]
pub enum PhoneRecord {
    Inbound(Inbound),
    /// The phone's end of the socket is gone.
    Ended,
    /// The socket is still up and nothing arrived within the wait.
    Silent,
}

/// One record the phone sent, as the desktop opened it, so a test can see the pacing on the wire.
#[derive(Debug, PartialEq, Eq)]
pub struct SeenRecord {
    /// Ciphertext length.
    pub len: usize,
    /// The desktop codec's `peer_in_burst` after it.
    pub flagged: bool,
    /// The frame it completed; `None` for chaff, a fragment or a CLOSE.
    pub frame: Option<Vec<u8>>,
}

/// The desktop end of one admitted link. Dropping it leaves the connection open and serving.
#[derive(Debug)]
pub struct DesktopLink {
    commands: mpsc::UnboundedSender<Command>,
    inbound: mpsc::UnboundedReceiver<Inbound>,
    records: mpsc::UnboundedReceiver<SeenRecord>,
    /// How many records the desktop read and ignored after a close, before it let the socket go.
    drained: mpsc::UnboundedReceiver<usize>,
    /// The phone's address and this desktop's, as the phone's own stream names them.
    ends: Option<(SocketAddr, SocketAddr)>,
}

impl DesktopLink {
    /// Seals and sends one app frame to the phone.
    pub fn send(&self, frame: &[u8]) {
        self.commands
            .send(Command::Frame(frame.to_vec()))
            .expect("responder connection alive");
    }

    /// Sends a sealed CLOSE, then ends the connection.
    pub fn close(&self, code: u16, reason: &str) {
        self.commands
            .send(Command::Close {
                code,
                reason: reason.to_owned(),
            })
            .expect("responder connection alive");
    }

    /// Next frame or CLOSE the phone sent; `None` once the connection has ended.
    pub async fn next(&mut self) -> Option<Inbound> {
        tokio::time::timeout(WAIT, self.inbound.recv())
            .await
            .expect("phone record reached the responder within the bound")
    }

    /// Leaves the socket open and unread, so what the phone writes piles up in the kernel's
    /// buffers until its writes can no longer finish, as with a peer that accepted and went quiet.
    /// Returns only once the connection has taken this, because its select may otherwise read
    /// what the phone writes next.
    pub async fn stop_reading(&self) {
        let (ack, acked) = oneshot::channel();
        self.commands
            .send(Command::StopReading(ack))
            .expect("responder connection alive");
        tokio::time::timeout(WAIT, acked)
            .await
            .expect("responder stopped reading within the bound")
            .expect("responder connection alive");
    }

    /// Reads on until the phone's sealed CLOSE, then leaves the socket open, unread and unanswered,
    /// as with a peer that never finishes the closing handshake. Returns only once the connection
    /// has taken this, for the same reason as [`Self::stop_reading`].
    pub async fn silent_after_close(&self) {
        let (ack, acked) = oneshot::channel();
        self.commands
            .send(Command::SilentAfterClose(ack))
            .expect("responder connection alive");
        tokio::time::timeout(WAIT, acked)
            .await
            .expect("responder took the silent close within the bound")
            .expect("responder connection alive");
    }

    /// The writes of the phone at the other end of this link, for the test to hold.
    pub fn phone_writes(&self) -> PhoneWrites {
        let ends = self
            .ends
            .expect("the responder read both ends of its socket");
        phones()
            .iter()
            .find(|(listed, _)| *listed == ends)
            .map(|(_, valve)| PhoneWrites(valve.clone()))
            .expect("the phone dialled through PhoneStream, so its writes are listed")
    }

    /// Bytes the kernel holds for this socket, unread. A queue that stops growing while the phone
    /// keeps writing is what a test can see of the phone's writes running out of room.
    pub async fn unread_bytes(&self) -> usize {
        let (reply, sampled) = oneshot::channel();
        self.commands
            .send(Command::UnreadBytes(reply))
            .expect("responder connection alive");
        tokio::time::timeout(WAIT, sampled)
            .await
            .expect("responder sampled its socket within the bound")
            .expect("responder connection alive")
    }

    /// Reads the socket again, buffered bytes first. A connection that already ended has nothing
    /// left to read, so that is not a failure here.
    pub fn read_again(&self) {
        let _ = self.commands.send(Command::ReadAgain);
    }

    /// The next record the phone sent, every kind, in order.
    pub async fn next_record(&mut self) -> SeenRecord {
        tokio::time::timeout(WAIT, self.records.recv())
            .await
            .expect("phone record reached the responder within the bound")
            .expect("responder connection alive")
    }

    /// How many records the phone wrote that the desktop read after the link closed, before it let
    /// the socket go. Waits for the desktop to let it go: the phone's own close or the end of its
    /// stream.
    pub async fn drained(&mut self) -> usize {
        tokio::time::timeout(WAIT, self.drained.recv())
            .await
            .expect("the desktop let the socket go within the bound")
            .expect("the link closed")
    }

    /// Like [`Self::next`], for a test that must tell a socket that ended from one still up.
    pub async fn next_within(&mut self, wait: Duration) -> PhoneRecord {
        match tokio::time::timeout(wait, self.inbound.recv()).await {
            Ok(Some(inbound)) => PhoneRecord::Inbound(inbound),
            Ok(None) => PhoneRecord::Ended,
            Err(_) => PhoneRecord::Silent,
        }
    }
}

pub struct InProcessDesktop {
    addr: SocketAddr,
    keys: StaticKeypair,
    bounds: LinkBounds,
    state: Arc<Mutex<DesktopState>>,
    admitted: mpsc::UnboundedReceiver<Admitted>,
}

impl InProcessDesktop {
    /// Binds 127.0.0.1 on an ephemeral port. `path` is the endpoint the client must name
    /// identically; `bounds` is this desktop's declaration, carried to the phone by the link and
    /// ADMIT; `offer` is the open one-time pairing secret, if any.
    pub async fn start(path: &str, bounds: LinkBounds, offer: Option<[u8; PSK_LEN]>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let keys = StaticKeypair::generate().expect("desktop key");
        let state = Arc::new(Mutex::new(DesktopState {
            offer,
            ..DesktopState::default()
        }));
        let (tx, admitted) = mpsc::unbounded_channel();
        let (k, s, p, b) = (keys.clone(), state.clone(), path.to_owned(), bounds.clone());
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                tokio::spawn(serve(
                    tcp,
                    k.clone(),
                    s.clone(),
                    p.clone(),
                    b.clone(),
                    tx.clone(),
                ));
            }
        });
        Self {
            addr,
            keys,
            bounds,
            state,
            admitted,
        }
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn public(&self) -> &[u8; KEY_LEN] {
        self.keys.public()
    }

    pub fn state(&self) -> MutexGuard<'_, DesktopState> {
        self.state.lock().expect("state")
    }

    /// A v2 link to this desktop naming `desktop_key` — the genuine one or a foreign one.
    pub fn link(&self, desktop_key: [u8; KEY_LEN], secret: [u8; PSK_LEN]) -> PairingLink {
        PairingLink::new(
            self.addr,
            desktop_key,
            PairingSecret::from_bytes(secret),
            self.bounds.handshake_timeout,
        )
        .expect("link")
    }

    pub async fn next_admitted(&mut self) -> Admitted {
        tokio::time::timeout(WAIT, self.admitted.recv())
            .await
            .expect("responder admitted within the bound")
            .expect("responder alive")
    }

    /// The next admission within `wait`, or `None`: how a test shows a phone did NOT get in.
    pub async fn admitted_within(&mut self, wait: Duration) -> Option<Admitted> {
        tokio::time::timeout(wait, self.admitted.recv())
            .await
            .ok()
            .flatten()
    }
}

/// One open phone stream: its own address and the desktop's, and its valve.
type Phone = ((SocketAddr, SocketAddr), Arc<Valve>);

/// Every phone stream still open, so a desktop link finds the writes of the phone at the other
/// end of its socket.
static PHONES: Mutex<Vec<Phone>> = Mutex::new(Vec::new());

/// A panic in one test leaves the list valid, and a stream must still leave it when dropped.
fn phones() -> MutexGuard<'static, Vec<Phone>> {
    PHONES.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Default)]
struct Valve {
    state: Mutex<ValveState>,
    changed: Notify,
    /// A second handle on the phone's socket, so a test can see what has arrived unread. The
    /// phone's stream takes it back when dropped, so it never holds the socket open.
    #[cfg(unix)]
    socket: Mutex<Option<std::net::TcpStream>>,
}

#[derive(Debug, Default)]
struct ValveState {
    held: bool,
    /// Every write, flush and shutdown fails from now on, as with a peer that has gone.
    failed: bool,
    /// The phone tried a write since the last hold.
    entered: bool,
    /// Every task with a write, flush or shutdown waiting on the hold, each once.
    writers: Vec<Waker>,
}

impl Valve {
    fn state(&self) -> MutexGuard<'_, ValveState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// True while held: the caller's write waits for the release, and the test hears it tried.
    fn holds(&self, cx: &Context<'_>) -> bool {
        let mut state = self.state();
        if !state.held {
            return false;
        }
        let waker = cx.waker();
        if !state.writers.iter().any(|w| w.will_wake(waker)) {
            state.writers.push(waker.clone());
        }
        if !state.entered {
            state.entered = true;
            self.changed.notify_waiters();
        }
        true
    }

    /// The error every write, flush and shutdown gets once failed; `None` while not.
    fn failure(&self) -> Option<std::io::Error> {
        self.state()
            .failed
            .then(|| std::io::ErrorKind::BrokenPipe.into())
    }

    /// Opens the valve and wakes every waiting write, flush and shutdown.
    fn open(&self) {
        let writers = {
            let mut state = self.state();
            state.held = false;
            std::mem::take(&mut state.writers)
        };
        writers.into_iter().for_each(Waker::wake);
    }
}

/// The phone's writes on one link. Held, every write, flush and shutdown the phone tries stays
/// pending until [`Self::release`], as with a peer whose socket has no room left; failed
/// ([`Self::fail`]), each one fails. Reads pass either way.
#[derive(Clone, Debug)]
pub struct PhoneWrites(Arc<Valve>);

impl PhoneWrites {
    /// Holds every write from now on and forgets any earlier try, so [`Self::entered`] waits for
    /// a new one. The valve cannot see record bounds, so call it while the client is idle: a hold
    /// that lands between two partial writes of one record splits that record on the wire.
    pub fn hold(&self) {
        let mut state = self.0.state();
        state.held = true;
        state.entered = false;
    }

    /// Returns once the phone has tried a write since [`Self::hold`]: that write is now stuck.
    pub async fn entered(&self) {
        let tried = async {
            loop {
                let changed = self.0.changed.notified();
                let mut changed = std::pin::pin!(changed);
                changed.as_mut().enable();
                if self.0.state().entered {
                    return;
                }
                changed.await;
            }
        };
        tokio::time::timeout(WAIT, tried)
            .await
            .expect("the phone tried a write within the bound");
    }

    /// Lets every write through again and wakes every one waiting.
    pub fn release(&self) {
        self.0.open();
    }

    /// Fails every write, flush and shutdown from now on with a broken pipe, the ones waiting on
    /// a hold too, as with a desktop that has gone; reads still pass.
    pub fn fail(&self) {
        self.0.state().failed = true;
        self.0.open();
    }

    /// Returns once the phone's socket holds bytes the phone has not read. A desktop's send can
    /// finish before its bytes reach the phone's socket, since loopback may deliver them later.
    #[cfg(unix)]
    pub async fn unread(&self) {
        let socket = self
            .0
            .socket
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .expect("the phone's socket is open")
            .try_clone()
            .expect("a third handle on the phone's socket");
        let socket = TcpStream::from_std(socket).expect("register the second handle");
        tokio::time::timeout(WAIT, socket.peek(&mut [0u8; 1]))
            .await
            .expect("bytes reached the phone's socket within the bound")
            .expect("peek at the phone's socket");
    }
}

/// The phone's TCP stream as the client writes through it under this feature: the same stream,
/// behind a valve a test reaches through [`DesktopLink::phone_writes`]. Open, it passes every
/// call straight through.
#[derive(Debug)]
pub(crate) struct PhoneStream {
    tcp: TcpStream,
    valve: Arc<Valve>,
}

impl PhoneStream {
    pub(crate) fn new(tcp: TcpStream) -> Self {
        let valve = Arc::new(Valve::default());
        #[cfg(unix)]
        if let Ok(socket) = std::os::fd::AsFd::as_fd(&tcp).try_clone_to_owned() {
            *valve.socket.lock().unwrap_or_else(PoisonError::into_inner) = Some(socket.into());
        }
        if let (Ok(phone), Ok(desktop)) = (tcp.local_addr(), tcp.peer_addr()) {
            phones().push(((phone, desktop), valve.clone()));
        }
        Self { tcp, valve }
    }
}

impl Drop for PhoneStream {
    fn drop(&mut self) {
        phones().retain(|(_, valve)| !Arc::ptr_eq(valve, &self.valve));
        #[cfg(unix)]
        self.valve
            .socket
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        self.valve.open();
    }
}

impl AsyncRead for PhoneStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().tcp).poll_read(cx, buf)
    }
}

impl AsyncWrite for PhoneStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        if let Some(failure) = this.valve.failure() {
            return Poll::Ready(Err(failure));
        }
        if this.valve.holds(cx) {
            return Poll::Pending;
        }
        Pin::new(&mut this.tcp).poll_write(cx, buf)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        if let Some(failure) = this.valve.failure() {
            return Poll::Ready(Err(failure));
        }
        if this.valve.holds(cx) {
            return Poll::Pending;
        }
        Pin::new(&mut this.tcp).poll_flush(cx)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        if let Some(failure) = this.valve.failure() {
            return Poll::Ready(Err(failure));
        }
        if this.valve.holds(cx) {
            return Poll::Pending;
        }
        Pin::new(&mut this.tcp).poll_shutdown(cx)
    }
}

async fn serve(
    tcp: TcpStream,
    keys: StaticKeypair,
    state: Arc<Mutex<DesktopState>>,
    path: String,
    bounds: LinkBounds,
    admitted: mpsc::UnboundedSender<Admitted>,
) {
    let ends = tcp.peer_addr().ok().zip(tcp.local_addr().ok());
    let expected = path.clone();
    // The signature is tungstenite's `Callback`; the large error type is theirs.
    #[allow(clippy::result_large_err)]
    let only_path = move |req: &Request, res: Response| -> Result<Response, ErrorResponse> {
        if req.uri().path() == expected {
            Ok(res)
        } else {
            let mut refusal = ErrorResponse::new(None);
            *refusal.status_mut() = 404u16.try_into().expect("status");
            Err(refusal)
        }
    };
    let Ok(mut ws) = tokio_tungstenite::accept_hdr_async(tcp, only_path).await else {
        return;
    };
    let Some(hello) = next_binary(&mut ws).await else {
        return;
    };
    let offer = state.lock().expect("state").offer;
    let responder = match Responder::read_hello(&keys, path.as_bytes(), &hello, offer.as_ref()) {
        Ok(r) => r,
        Err(_) => return reject(ws).await,
    };
    let phone = *responder.initiator_static();
    if responder.mode() == Mode::Resume && !state.lock().expect("state").enrolled.contains(&phone) {
        return reject(ws).await;
    }
    let Ok((awaiting, reply)) = responder.respond() else {
        return reject(ws).await;
    };
    if ws.send(Message::binary(reply)).await.is_err() {
        return;
    }
    let Some(confirm) = next_binary(&mut ws).await else {
        return;
    };
    let Ok(session) = awaiting.admit(&confirm) else {
        return reject(ws).await;
    };
    if state.lock().expect("state").refuse_admission {
        return reject(ws).await;
    }
    if session.mode() == Mode::Pair {
        // One offer, one phone: a second PAIR racing on the same secret is refused.
        let enrolled = {
            let mut s = state.lock().expect("state");
            let consumed = s.offer.take().is_some();
            if consumed {
                s.enrolled.push(phone);
            }
            consumed
        };
        if !enrolled {
            return reject(ws).await;
        }
    }
    let (commands_tx, mut commands) = mpsc::unbounded_channel();
    let (inbound_tx, inbound) = mpsc::unbounded_channel();
    let (records_tx, records) = mpsc::unbounded_channel();
    let (drained_tx, drained) = mpsc::unbounded_channel();
    let mode = session.mode();
    let label = session.device_label().map(str::to_owned);
    let handshake_hash = *session.handshake_hash();
    let mut codec = RecordCodec::new(session, bounds.max_frame, bounds.buckets.clone());
    let admit = codec
        .seal_admit(bounds.handshake_timeout, &bounds.keystrokes)
        .expect("seal admit");
    if ws.send(Message::binary(admit)).await.is_err() {
        return;
    }
    let answer = state.lock().expect("state").pair_answer.clone();
    if let (Mode::Pair, Some((code, reason))) = (mode, answer) {
        let close = codec.seal_close(code, &reason).expect("seal close");
        let _ = ws.send(Message::binary(close)).await;
        let _ = ws.close(Some(bare_normal_close())).await;
    }
    // A dropped receiver means the test already finished with this desktop.
    let _ = admitted.send(Admitted {
        mode,
        phone,
        label,
        handshake_hash,
        link: DesktopLink {
            commands: commands_tx,
            inbound,
            records,
            drained,
            ends,
        },
    });
    let mut driven = true;
    let mut reading = true;
    let mut silent_after_close = false;
    loop {
        tokio::select! {
            command = commands.recv(), if driven => match command {
                Some(Command::Frame(frame)) => {
                    for r in codec.seal_frame(&frame).expect("seal frame") {
                        if ws.send(Message::binary(r)).await.is_err() {
                            return;
                        }
                    }
                }
                Some(Command::Close { code, reason }) => {
                    let close = codec.seal_close(code, &reason).expect("seal close");
                    let _ = ws.send(Message::binary(close)).await;
                    let _ = ws.close(Some(bare_normal_close())).await;
                    // The link ends for the test now; the socket stays until the phone is done.
                    drop((inbound_tx, records_tx));
                    // The test may already have finished with this link.
                    let _ = drained_tx.send(settle(&mut ws).await);
                    return;
                }
                Some(Command::StopReading(ack)) => {
                    reading = false;
                    // The test may already have failed and stopped listening.
                    let _ = ack.send(());
                }
                Some(Command::SilentAfterClose(ack)) => {
                    silent_after_close = true;
                    // The test may already have failed and stopped listening.
                    let _ = ack.send(());
                }
                Some(Command::ReadAgain) => reading = true,
                Some(Command::UnreadBytes(reply)) => {
                    let mut unread = vec![0u8; UNREAD_SAMPLE];
                    let peeked =
                        tokio::time::timeout(UNREAD_WAIT, ws.get_ref().peek(&mut unread)).await;
                    let bytes = match peeked {
                        Ok(read) => read.expect("peek at the responder's socket"),
                        Err(_) => 0,
                    };
                    // The test may already have failed and stopped listening.
                    let _ = reply.send(bytes);
                }
                // Nothing can ask to read again once the handle is gone, and a dropped handle
                // leaves the connection serving.
                None => {
                    driven = false;
                    reading = true;
                }
            },
            record = next_binary(&mut ws), if reading => {
                let Some(record) = record else { return };
                let opened = codec.open(&record);
                if let Ok(inbound) = &opened {
                    let frame = match inbound {
                        Some(Inbound::Frame(frame)) => Some(frame.clone()),
                        _ => None,
                    };
                    let flagged = codec.peer_in_burst();
                    // A test that reads only frames leaves these unread.
                    let _ = records_tx.send(SeenRecord { len: record.len(), flagged, frame });
                }
                match opened {
                    Ok(None) => {}
                    Ok(Some(frame @ Inbound::Frame(_))) => {
                        let _ = inbound_tx.send(frame);
                    }
                    Ok(Some(close @ Inbound::Close { .. })) => {
                        let _ = inbound_tx.send(close);
                        if silent_after_close {
                            reading = false;
                        } else {
                            let _ = ws.close(Some(bare_normal_close())).await;
                            drop((inbound_tx, records_tx));
                            // The test may already have finished with this link.
                            let _ = drained_tx.send(settle(&mut ws).await);
                            return;
                        }
                    }
                    Err(_) => {
                        let _ = ws.close(Some(bare_normal_close())).await;
                        return;
                    }
                }
            }
        }
    }
}

async fn next_binary(ws: &mut WebSocketStream<TcpStream>) -> Option<Vec<u8>> {
    loop {
        match ws.next().await? {
            Ok(Message::Binary(b)) => return Some(b.to_vec()),
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            _ => return None,
        }
    }
}

/// Reads to the phone's own close, the end of the stream or an error, bounded, and ignores what it
/// reads, as the real desktop does before it lets a socket go. A socket let go with bytes it never
/// read is reset, and the phone's next write then fails before it can read the close. Returns how
/// many records it read.
async fn settle(ws: &mut WebSocketStream<TcpStream>) -> usize {
    let mut records = 0;
    let drain = async {
        while let Some(Ok(message)) = ws.next().await {
            match message {
                Message::Close(_) => break,
                Message::Binary(_) => records += 1,
                _ => {}
            }
        }
    };
    // A phone that never closes is let go at the bound.
    let _ = tokio::time::timeout(WAIT, drain).await;
    records
}

fn bare_normal_close() -> CloseFrame {
    CloseFrame {
        code: CloseCode::Normal,
        reason: "".into(),
    }
}

/// Teardown sends here and above ignore errors: the peer may already be gone, and every
/// assertion is made on the client side.
async fn reject(mut ws: WebSocketStream<TcpStream>) {
    let _ = ws
        .close(Some(CloseFrame {
            code: CloseCode::Library(REJECT_CODE),
            reason: REJECT_REASON.into(),
        }))
        .await;
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::task::Wake;

    use super::*;

    /// Counts its wakes.
    #[derive(Default)]
    struct Counter(AtomicUsize);

    impl Wake for Counter {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn release_wakes_a_held_write_and_a_held_flush_polled_by_two_tasks() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let tcp = TcpStream::connect(listener.local_addr().expect("addr"))
            .await
            .expect("connect");
        let mut stream = PhoneStream::new(tcp);
        let writes = PhoneWrites(stream.valve.clone());
        writes.hold();

        let (writer, flusher) = (Arc::new(Counter::default()), Arc::new(Counter::default()));
        let writer_waker = Waker::from(writer.clone());
        let flusher_waker = Waker::from(flusher.clone());
        let write = Pin::new(&mut stream).poll_write(&mut Context::from_waker(&writer_waker), b"x");
        assert!(write.is_pending(), "a held write waits");
        let flush = Pin::new(&mut stream).poll_flush(&mut Context::from_waker(&flusher_waker));
        assert!(flush.is_pending(), "a held flush waits");

        writes.release();
        assert_eq!(
            writer.0.load(Ordering::SeqCst),
            1,
            "the held write was woken"
        );
        assert_eq!(
            flusher.0.load(Ordering::SeqCst),
            1,
            "the held flush was woken"
        );
    }
}
