//! Phone-side WebSocket adapter: one binary WebSocket message carries exactly one Noise message,
//! handshake or transport. The link is usable only once the desktop's sealed ADMIT has arrived;
//! everything the caller sends or receives is sealed.
//!
//! The phone compiles no bound of its own: the handshake bound comes from the pairing link (then
//! from the desktop's last ADMIT), and the frame bound and keystroke pacing from each ADMIT.
//!
//! A typed frame small enough for one paced record leaves on the desktop's declared tick, and
//! chaff follows it for a random tail (see [`crate::pacing`]); a quiet one starts no burst.
//! [`SealedClient::send`] returns once its frame has left; [`SealedClient::recv`] keeps the
//! tail's chaff flowing while it waits.

use std::net::SocketAddr;
use std::time::Duration;

use futures::{FutureExt, SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};

use crate::handshake::{Initiator, KEY_LEN, LinkError, MAX_NOISE_MESSAGE, Session, StaticKeypair};
use crate::link::PairingLink;
use crate::pacing::{InputPacer, OsTail, Pace, PacingError};
use crate::record::{Inbound, LinkBounds, PAIRING_APPROVED, RecordCodec, RecordError};

/// Bound the device's wait by the time left on the original offer. Check
/// both before polling and after a reply: the device may have slept. A short
/// wake interval also catches wall-clock jumps on a completely silent socket.
async fn within_pairing_budget<T>(
    work: impl std::future::Future<Output = T>,
    remaining: impl Fn() -> Duration,
) -> Option<T> {
    use std::future::Future;
    use std::task::Poll;
    let mut work = std::pin::pin!(work);
    let interval = || remaining().min(Duration::from_secs(1));
    let mut wake = std::pin::pin!(tokio::time::sleep(interval()));
    std::future::poll_fn(|cx| {
        if remaining().is_zero() {
            return Poll::Ready(None);
        }
        if let Poll::Ready(value) = work.as_mut().poll(cx) {
            return Poll::Ready((!remaining().is_zero()).then_some(value));
        }
        if wake.as_mut().poll(cx).is_ready() {
            wake.as_mut().set(tokio::time::sleep(interval()));
            cx.waker().wake_by_ref();
        }
        Poll::Pending
    })
    .await
}

type Socket = WebSocketStream<Stream>;

/// The byte stream the link reads and writes: the TCP stream itself. A build with the
/// `test-responder` feature, which only dev-dependencies turn on, puts the same stream behind a
/// valve a test can hold, so a write that cannot finish is given to the test, not timed.
#[cfg(not(feature = "test-responder"))]
type Stream = tokio_tungstenite::MaybeTlsStream<TcpStream>;
#[cfg(feature = "test-responder")]
type Stream = crate::test_responder::PhoneStream;

#[cfg(not(feature = "test-responder"))]
fn stream(tcp: TcpStream) -> Stream {
    tokio_tungstenite::MaybeTlsStream::Plain(tcp)
}

#[cfg(feature = "test-responder")]
fn stream(tcp: TcpStream) -> Stream {
    crate::test_responder::PhoneStream::new(tcp)
}

/// Everything the phone keeps to RESUME: where the desktop is, the key it authenticated, and
/// the handshake bound it last declared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedDesktop {
    pub addr: SocketAddr,
    /// Tried alongside `addr`: the desktop's other networks, as its pairing link listed them.
    pub also: Vec<SocketAddr>,
    pub public: [u8; KEY_LEN],
    pub handshake_timeout: Duration,
}

impl PinnedDesktop {
    pub fn addrs(&self) -> Vec<SocketAddr> {
        std::iter::once(self.addr)
            .chain(self.also.iter().copied())
            .collect()
    }
}

/// One address that did not take a connection, with the OS's own reason.
#[derive(Debug)]
pub struct Unreached {
    pub addr: SocketAddr,
    pub error: std::io::Error,
}

/// Every address and why, in the order the desktop listed them.
fn tried(all: &[Unreached]) -> String {
    all.iter()
        .map(|t| format!("{}: {}", t.addr, t.error))
        .collect::<Vec<_>>()
        .join("; ")
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("endpoint path {0:?} does not start with /")]
    BadPath(String),
    #[error("handshake did not finish within {0:?}")]
    HandshakeTimeout(Duration),
    /// No address took a TCP connection.
    #[error("no desktop address answered: {}", tried(.0))]
    Unreachable(Vec<Unreached>),
    /// The desktop's pre-admission refusal; deliberately uniform, so it names no cause.
    #[error("desktop refused the link: {code} {reason:?}")]
    Rejected { code: u16, reason: String },
    /// After admission the reason travels sealed; a bare WebSocket close carries none.
    #[error("desktop closed the WebSocket without a sealed CLOSE (code {code})")]
    UnsealedClose { code: u16 },
    #[error("connection ended without any close")]
    Disconnected,
    #[error("desktop sent a text message; the link carries only binary records")]
    UnexpectedText,
    #[error("websocket failed")]
    WebSocket(#[source] tokio_tungstenite::tungstenite::Error),
    #[error("noise handshake failed")]
    Handshake(#[source] LinkError),
    #[error("sealed record failed")]
    Record(#[source] RecordError),
    #[error("keystroke pacing failed")]
    Pacing(#[source] PacingError),
}

/// A link the desktop has admitted: keys derived, CONFIRM sent, ADMIT received.
#[derive(Debug)]
pub struct SealedClient {
    ws: Socket,
    codec: RecordCodec,
    pacer: InputPacer,
    addr: SocketAddr,
    also: Vec<SocketAddr>,
    /// The address this link actually runs over.
    reached: SocketAddr,
    bounds: LinkBounds,
}

impl SealedClient {
    /// PAIR from a v2 link: pins the link's desktop key and proves the one-time secret. `path`
    /// is bound into the handshake prologue, so it must match the desktop's byte for byte.
    pub async fn pair(
        link: &PairingLink,
        local: &StaticKeypair,
        device_label: &str,
        path: &str,
    ) -> Result<Self, ClientError> {
        check_path(path)?;
        Self::establish(
            (link.addr(), link.addrs().skip(1).collect()),
            path,
            link.handshake_timeout(),
            || {
                Initiator::pair(
                    local,
                    link.desktop_key(),
                    link.secret().as_bytes(),
                    device_label,
                    path.as_bytes(),
                )
            },
        )
        .await
    }

    /// RESUME an enrolled phone against the desktop pinned at pairing.
    pub async fn resume(
        desktop: &PinnedDesktop,
        local: &StaticKeypair,
        path: &str,
    ) -> Result<Self, ClientError> {
        check_path(path)?;
        Self::establish(
            (desktop.addr, desktop.also.clone()),
            path,
            desktop.handshake_timeout,
            || Initiator::resume(local, &desktop.public, path.as_bytes()),
        )
        .await
    }

    /// Every address still untried is dialled at once and one that took TCP carries one
    /// handshake: the earliest-listed among those that answer within [`connect_first`]'s grace,
    /// so the order the desktop listed its networks in is the preference, and a black-holed
    /// network costs no more than a refused one. A failure before
    /// the reply proves the desktop's key — another host holding that address, a stale route, a
    /// silent peer — passes over to the rest with a fresh handshake. Once the key is proven the
    /// desktop has answered as itself, and its refusal or silence is final: re-dialling it over
    /// another network would only ask it the same question twice. `handshake_timeout` bounds
    /// each attempt — connect, both handshake messages, CONFIRM and ADMIT together — so a silent
    /// host costs one bound, never an unbounded hang.
    async fn establish(
        (addr, also): (SocketAddr, Vec<SocketAddr>),
        path: &str,
        handshake_timeout: Duration,
        start: impl Fn() -> Result<(Initiator, Vec<u8>), LinkError>,
    ) -> Result<Self, ClientError> {
        let listed: Vec<SocketAddr> = std::iter::once(addr).chain(also.iter().copied()).collect();
        let mut untried = listed.clone();
        let mut unreached: Vec<Unreached> = Vec::new();
        let mut last: Option<ClientError> = None;
        let ((ws, codec, bounds), reached) = loop {
            let deadline = tokio::time::Instant::now() + handshake_timeout;
            let Some((tcp, reached)) = connect_first(&untried, deadline, &mut unreached).await
            else {
                unreached.sort_by_key(|t| listed.iter().position(|a| *a == t.addr));
                return Err(last.unwrap_or(ClientError::Unreachable(unreached)));
            };
            untried.retain(|a| *a != reached && !unreached.iter().any(|t| t.addr == *a));
            let (initiator, hello) = start().map_err(ClientError::Handshake)?;
            let mut proven = false;
            let outcome = tokio::time::timeout_at(
                deadline,
                handshake(tcp, reached, path, initiator, hello, &mut proven),
            )
            .await
            .unwrap_or(Err(ClientError::HandshakeTimeout(handshake_timeout)));
            match outcome {
                Ok(linked) => break (linked, reached),
                Err(e) if proven || untried.is_empty() => return Err(e),
                Err(e) => last = Some(e),
            }
        };
        let tail = OsTail::new().map_err(ClientError::Pacing)?;
        Ok(Self {
            ws,
            codec,
            pacer: InputPacer::new(bounds.keystrokes, Box::new(tail)),
            addr,
            also,
            reached,
            bounds,
        })
    }

    /// The address this link runs over: which of the desktop's networks answered.
    pub fn reached(&self) -> SocketAddr {
        self.reached
    }

    /// Remote static key and handshake hash, for pinning and channel binding.
    pub fn session(&self) -> &Session {
        self.codec.session()
    }

    /// The bounds the desktop declared in its ADMIT.
    pub fn bounds(&self) -> &LinkBounds {
        &self.bounds
    }

    /// What to pin to RESUME this desktop: the key the handshake authenticated and the handshake
    /// bound its ADMIT declared.
    pub fn pinned(&self) -> PinnedDesktop {
        PinnedDesktop {
            addr: self.addr,
            also: self.also.clone(),
            public: *self.session().remote_static(),
            handshake_timeout: self.bounds.handshake_timeout,
        }
    }

    /// [`Self::send_with`] for a keystroke: [`Pace::Typed`].
    ///
    /// # Errors
    ///
    /// As [`Self::send_with`].
    pub async fn send(&mut self, frame: &[u8]) -> Result<(), ClientError> {
        self.send_with(frame, Pace::Typed).await
    }

    /// Returns once the frame has left. A paced frame waits for its tick, at most one tick plus
    /// one per frame queued ahead of it; a bulk frame leaves at once, after anything queued,
    /// whatever its `pace`. A small [`Pace::Quiet`] frame waits for a tick only inside a burst
    /// and never extends it; outside one it leaves at once. NOT cancel-safe: a caller that
    /// cancels it must end the link.
    ///
    /// # Errors
    ///
    /// [`ClientError::Record`] or [`ClientError::Pacing`] when a record cannot be sealed, and
    /// [`ClientError::WebSocket`] when the socket refuses one.
    pub async fn send_with(&mut self, frame: &[u8], pace: Pace) -> Result<(), ClientError> {
        if !self.pacer.paces(frame) {
            let mut records = self
                .pacer
                .drain(&mut self.codec)
                .map_err(ClientError::Pacing)?;
            records.extend(self.codec.seal_frame(frame).map_err(ClientError::Record)?);
            for record in records {
                send_binary(&mut self.ws, record).await?;
            }
            return Ok(());
        }
        match pace {
            Pace::Typed => self.pacer.enqueue(frame.to_vec(), now()),
            Pace::Quiet => {
                let records = self
                    .pacer
                    .quiet(frame.to_vec(), &mut self.codec)
                    .map_err(ClientError::Pacing)?;
                for record in records {
                    send_binary(&mut self.ws, record).await?;
                }
            }
        }
        while self.pacer.has_queued() {
            self.tick().await?;
        }
        Ok(())
    }

    /// Waits for the next paced record's tick and sends what is due: one record, or the burst's
    /// last and every quiet frame still queued behind it.
    async fn tick(&mut self) -> Result<(), ClientError> {
        if let Some(due) = self.pacer.deadline() {
            tokio::time::sleep_until(tokio::time::Instant::from_std(due)).await;
        }
        let records = self
            .pacer
            .on_tick(now(), &mut self.codec)
            .map_err(ClientError::Pacing)?;
        for record in records {
            send_binary(&mut self.ws, record).await?;
        }
        Ok(())
    }

    /// Next complete app frame, or the desktop's sealed CLOSE. Unbounded in time on purpose: an
    /// idle terminal is not a failure. Sends the chaff tail while it waits. A desktop that has gone
    /// fails a chaff write, but what it sent before it went, its CLOSE most of all, is read first:
    /// the write's error ends the link only when the socket holds nothing more. Cancel-safe: a
    /// chaff record is sealed only once the socket can take it, in the same poll, so cancelling
    /// never strands a sealed record and never skips a nonce.
    pub async fn recv(&mut self) -> Result<Inbound, ClientError> {
        loop {
            let record = match self.pacer.deadline() {
                None => next_binary(&mut self.ws, Phase::Admitted).await?,
                Some(due) => {
                    let due = tokio::time::Instant::from_std(due);
                    tokio::select! {
                        record = next_binary(&mut self.ws, Phase::Admitted) => record?,
                        () = tokio::time::sleep_until(due) => match self.chaff().await {
                            Ok(()) => continue,
                            Err(failed) => self.held_record().await.ok_or(failed)?,
                        }
                    }
                }
            };
            if let Some(inbound) = self.codec.open(&record).map_err(ClientError::Record)? {
                return Ok(inbound);
            }
        }
    }

    /// After [`Self::pair`], wait only for the offer's remaining lifetime.
    /// `None` means the deadline passed; only a sealed approval returns `Some(Ok(()))`.
    pub async fn owner_answer_within(
        &mut self,
        remaining: impl Fn() -> Duration,
    ) -> Option<Result<(), ClientError>> {
        within_pairing_budget(self.owner_answer(), remaining).await
    }

    /// Read a sealed answer when the caller supplies its own outer timeout.
    pub async fn owner_answer(&mut self) -> Result<(), ClientError> {
        loop {
            match self.recv().await? {
                Inbound::Frame(_) => {}
                Inbound::Close { code, reason } if (code, reason.as_str()) == PAIRING_APPROVED => {
                    return Ok(());
                }
                Inbound::Close { code, reason } => {
                    return Err(ClientError::Rejected { code, reason });
                }
            }
        }
    }

    /// The next record the socket already holds, without waiting for the peer to send more. One
    /// yield first lets the runtime see bytes that arrived since the socket was last read.
    async fn held_record(&mut self) -> Option<Vec<u8>> {
        tokio::task::yield_now().await;
        next_binary(&mut self.ws, Phase::Admitted)
            .now_or_never()?
            .ok()
    }

    async fn chaff(&mut self) -> Result<(), ClientError> {
        let Self {
            ws, codec, pacer, ..
        } = self;
        std::future::poll_fn(|cx| {
            futures::ready!(ws.poll_ready_unpin(cx)).map_err(ClientError::WebSocket)?;
            // Every record sealed here is handed over in this poll: tokio-tungstenite queues a
            // message even when the socket would block, and the write buffer has no cap.
            for record in pacer.on_tick(now(), codec).map_err(ClientError::Pacing)? {
                ws.start_send_unpin(Message::binary(record))
                    .map_err(ClientError::WebSocket)?;
            }
            std::task::Poll::Ready(Ok::<_, ClientError>(()))
        })
        .await?;
        // A cancelled flush leaves the record buffered for the next write to flush.
        ws.flush().await.map_err(ClientError::WebSocket)
    }

    /// Sends anything still queued, the sealed CLOSE, then a bare 1000 WebSocket close. The
    /// desktop's declared handshake timeout bounds all of that and the closing handshake as one
    /// budget, because a caller that has dropped the link has nothing else to end a peer that
    /// stopped reading. Past the bound the socket drops with `self`, with no close finished.
    pub async fn close(mut self, code: u16, reason: &str) -> Result<(), ClientError> {
        let mut records = self
            .pacer
            .drain(&mut self.codec)
            .map_err(ClientError::Pacing)?;
        records.push(
            self.codec
                .seal_close(code, reason)
                .map_err(ClientError::Record)?,
        );
        let bare = CloseFrame {
            code: CloseCode::Normal,
            reason: "".into(),
        };
        let bound = self.bounds.handshake_timeout;
        let finish = async {
            for record in records {
                send_binary(&mut self.ws, record).await?;
            }
            self.ws
                .close(Some(bare))
                .await
                .map_err(ClientError::WebSocket)?;
            while let Some(msg) = self.ws.next().await {
                match msg {
                    Ok(_) => {}
                    Err(tokio_tungstenite::tungstenite::Error::ConnectionClosed) => break,
                    Err(e) => return Err(ClientError::WebSocket(e)),
                }
            }
            Ok(())
        };
        tokio::time::timeout(bound, finish)
            .await
            .map_err(|_| ClientError::HandshakeTimeout(bound))?
    }
}

#[derive(Clone, Copy)]
enum Phase {
    Handshake,
    Admitted,
}

/// Tokio's clock, so a paused test runtime drives pacing.
fn now() -> std::time::Instant {
    tokio::time::Instant::now().into_std()
}

/// One handshake on one connection. `proven` turns true once the reply proves the desktop's
/// key, and stays readable when the caller's bound cancels this mid-flight.
async fn handshake(
    tcp: TcpStream,
    reached: SocketAddr,
    path: &str,
    initiator: Initiator,
    hello: Vec<u8>,
    proven: &mut bool,
) -> Result<(Socket, RecordCodec, LinkBounds), ClientError> {
    tcp.set_nodelay(true)
        .map_err(|e| ClientError::WebSocket(e.into()))?;
    // One WebSocket message is one Noise message, so nothing larger is ever legitimate.
    let ws_config = WebSocketConfig::default()
        .max_message_size(Some(MAX_NOISE_MESSAGE))
        .max_frame_size(Some(MAX_NOISE_MESSAGE));
    let (mut ws, _) = tokio_tungstenite::client_async_with_config(
        format!("ws://{reached}{path}"),
        stream(tcp),
        Some(ws_config),
    )
    .await
    .map_err(ClientError::WebSocket)?;
    send_binary(&mut ws, hello).await?;
    let reply = next_binary(&mut ws, Phase::Handshake).await?;
    let (session, confirm) = initiator
        .read_reply(&reply)
        .map_err(ClientError::Handshake)?;
    *proven = true;
    send_binary(&mut ws, confirm).await?;
    // The desktop refuses after CONFIRM with the uniform close, so only ADMIT proves admission.
    let admit = next_binary(&mut ws, Phase::Handshake).await?;
    let (codec, bounds) = RecordCodec::admitted(session, &admit).map_err(ClientError::Record)?;
    Ok((ws, codec, bounds))
}

/// Every address dialled at once; the earliest-listed one to take TCP wins. Once any address
/// answers, an earlier-listed one still dialling is waited for only as long again as the first
/// answer took, so a preferred network that is there wins and one that is not costs at most the
/// time the fastest network already showed. Every address that failed lands in `failed` with its
/// own OS reason; past `deadline`, with nothing connected, every address still dialling is added
/// as timed out, so a caller learns every network's own answer.
async fn connect_first(
    addrs: &[SocketAddr],
    deadline: tokio::time::Instant,
    failed: &mut Vec<Unreached>,
) -> Option<(TcpStream, SocketAddr)> {
    race(addrs, deadline, failed, TcpStream::connect).await
}

/// [`connect_first`] over any dial, so the choice it makes can be driven on a schedule.
async fn race<T, F, Fut>(
    addrs: &[SocketAddr],
    deadline: tokio::time::Instant,
    failed: &mut Vec<Unreached>,
    dial: F,
) -> Option<(T, SocketAddr)>
where
    F: Fn(SocketAddr) -> Fut,
    Fut: std::future::Future<Output = std::io::Result<T>>,
{
    let started = tokio::time::Instant::now();
    let dial = &dial;
    let mut dialling: futures::stream::FuturesUnordered<_> = addrs
        .iter()
        .enumerate()
        .map(|(rank, &addr)| async move { (rank, addr, dial(addr).await) })
        .collect();
    let mut pending: Vec<usize> = (0..addrs.len()).collect();
    let mut best: Option<(usize, T, SocketAddr)> = None;
    let mut grace: Option<tokio::time::Instant> = None;
    loop {
        if let Some((rank, ..)) = &best
            && pending.iter().all(|p| p > rank)
        {
            return best.map(|(_, tcp, addr)| (tcp, addr));
        }
        let until = grace.map_or(deadline, |g| g.min(deadline));
        match tokio::time::timeout_at(until, dialling.next()).await {
            Ok(Some((rank, addr, outcome))) => {
                pending.retain(|p| *p != rank);
                match outcome {
                    Ok(tcp) => {
                        if grace.is_none() {
                            let now = tokio::time::Instant::now();
                            grace = Some(now + (now - started));
                        }
                        if best.as_ref().is_none_or(|(r, ..)| rank < *r) {
                            best = Some((rank, tcp, addr));
                        }
                    }
                    Err(error) => failed.push(Unreached { addr, error }),
                }
            }
            Ok(None) => return best.map(|(_, tcp, addr)| (tcp, addr)),
            Err(_) if best.is_some() => return best.map(|(_, tcp, addr)| (tcp, addr)),
            Err(_) => {
                for &addr in addrs {
                    if !failed.iter().any(|t| t.addr == addr) {
                        failed.push(Unreached {
                            addr,
                            error: std::io::ErrorKind::TimedOut.into(),
                        });
                    }
                }
                return None;
            }
        }
    }
}

fn check_path(path: &str) -> Result<(), ClientError> {
    if path.starts_with('/') {
        Ok(())
    } else {
        Err(ClientError::BadPath(path.to_owned()))
    }
}

async fn send_binary(ws: &mut Socket, bytes: Vec<u8>) -> Result<(), ClientError> {
    ws.send(Message::binary(bytes))
        .await
        .map_err(ClientError::WebSocket)
}

async fn next_binary(ws: &mut Socket, phase: Phase) -> Result<Vec<u8>, ClientError> {
    loop {
        let Some(msg) = ws.next().await else {
            return Err(ClientError::Disconnected);
        };
        match msg.map_err(ClientError::WebSocket)? {
            Message::Binary(bytes) => return Ok(bytes.to_vec()),
            Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
            Message::Text(_) => return Err(ClientError::UnexpectedText),
            Message::Close(frame) => {
                let (code, reason) = frame
                    .map(|f| (u16::from(f.code), f.reason.as_str().to_owned()))
                    .unwrap_or((u16::from(CloseCode::Status), String::new()));
                return Err(match phase {
                    Phase::Handshake => ClientError::Rejected { code, reason },
                    Phase::Admitted => ClientError::UnsealedClose { code },
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn pairing_budget_ends_silent_waits_and_refuses_late_replies() {
        use std::cell::Cell;
        let left = Cell::new(Duration::from_secs(1));
        let silent = std::future::pending::<()>();
        let mut wait = std::pin::pin!(within_pairing_budget(silent, || left.get()));
        assert!(futures::poll!(&mut wait).is_pending());
        left.set(Duration::ZERO);
        assert_eq!(futures::poll!(&mut wait), std::task::Poll::Ready(None));
        left.set(Duration::from_secs(1));
        let late = async {
            left.set(Duration::ZERO);
            true
        };
        assert_eq!(within_pairing_budget(late, || left.get()).await, None);
        assert_eq!(
            within_pairing_budget(async { true }, || Duration::from_secs(1)).await,
            Some(true)
        );
    }

    /// Two networks on a schedule: index 0 is the one listed first (home Wi-Fi), index 1 the
    /// other (Tailscale). Each answers after its delay, or fails then when `None`.
    async fn pick(answers: [(u64, bool); 2]) -> (Option<usize>, Duration) {
        let addrs: Vec<SocketAddr> = vec![
            "192.168.1.20:4960".parse().expect("addr"),
            "100.64.0.9:4960".parse().expect("addr"),
        ];
        let started = tokio::time::Instant::now();
        let mut failed = Vec::new();
        let won = race(
            &addrs,
            started + Duration::from_secs(5),
            &mut failed,
            |addr| {
                let rank = usize::from(addr != addrs[0]);
                let (after, ok) = answers[rank];
                async move {
                    tokio::time::sleep(Duration::from_millis(after)).await;
                    if ok {
                        Ok(rank)
                    } else {
                        Err(std::io::ErrorKind::HostUnreachable.into())
                    }
                }
            },
        )
        .await;
        (won.map(|(rank, _)| rank), started.elapsed())
    }

    /// Both answer: the first-listed wins even when the other answered first, as long as it
    /// answers within as long again as the first answer took.
    #[tokio::test]
    async fn the_first_listed_network_wins_when_both_answer() {
        let (won, _) = pick([(300, true), (200, true)]).await;
        assert_eq!(won, Some(0));
    }

    /// The first-listed network is gone (left home): the other wins, and the wait for the first
    /// costs no more than the other's own answer time again.
    #[tokio::test]
    async fn a_silent_first_network_costs_at_most_the_others_answer_time_again() {
        let (won, took) = pick([(4_000, true), (200, true)]).await;
        assert_eq!(won, Some(1));
        assert!(
            took < Duration::from_millis(1_500),
            "waited {took:?} for a network that was not there"
        );
    }

    /// A first-listed network that fails outright is not waited for at all.
    #[tokio::test]
    async fn a_failed_first_network_hands_over_at_once() {
        let (won, took) = pick([(50, false), (200, true)]).await;
        assert_eq!(won, Some(1));
        assert!(took < Duration::from_millis(390), "took {took:?}");
    }

    /// The first-listed network answering first is taken without waiting for the other.
    #[tokio::test]
    async fn the_first_listed_network_answering_first_is_taken_at_once() {
        let (won, took) = pick([(50, true), (2_000, true)]).await;
        assert_eq!(won, Some(0));
        assert!(took < Duration::from_millis(1_000), "took {took:?}");
    }
}
