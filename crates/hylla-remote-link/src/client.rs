//! Phone-side WebSocket adapter: one binary WebSocket message carries exactly one Noise message,
//! handshake or transport. The link is usable only once the desktop's sealed ADMIT has arrived;
//! everything the caller sends or receives is sealed.
//!
//! The phone compiles no bound of its own: the handshake bound comes from the pairing link (then
//! from the desktop's last ADMIT), and the frame bound and keystroke pacing from each ADMIT.
//!
//! A frame small enough for one paced record leaves on the desktop's declared tick, and chaff
//! follows it for a random tail (see [`crate::pacing`]). [`SealedClient::send`] returns once its
//! frame has left; [`SealedClient::recv`] keeps the tail's chaff flowing while it waits.

use std::net::SocketAddr;
use std::time::Duration;

use futures::{SinkExt, StreamExt};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

use crate::handshake::{Initiator, KEY_LEN, LinkError, MAX_NOISE_MESSAGE, Session, StaticKeypair};
use crate::link::PairingLink;
use crate::pacing::{InputPacer, OsTail, PacingError};
use crate::record::{Inbound, LinkBounds, PAIRING_APPROVED, RecordCodec, RecordError};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Everything the phone keeps to RESUME: where the desktop is, the key it authenticated, and
/// the handshake bound it last declared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinnedDesktop {
    pub addr: SocketAddr,
    pub public: [u8; KEY_LEN],
    pub handshake_timeout: Duration,
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("endpoint path {0:?} does not start with /")]
    BadPath(String),
    #[error("handshake did not finish within {0:?}")]
    HandshakeTimeout(Duration),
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
        let (initiator, hello) = Initiator::pair(
            local,
            link.desktop_key(),
            link.secret().as_bytes(),
            device_label,
            path.as_bytes(),
        )
        .map_err(ClientError::Handshake)?;
        Self::establish(
            link.addr(),
            path,
            link.handshake_timeout(),
            initiator,
            hello,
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
        let (initiator, hello) = Initiator::resume(local, &desktop.public, path.as_bytes())
            .map_err(ClientError::Handshake)?;
        Self::establish(
            desktop.addr,
            path,
            desktop.handshake_timeout,
            initiator,
            hello,
        )
        .await
    }

    /// `handshake_timeout` bounds connect, both handshake messages, CONFIRM and ADMIT together;
    /// a silent desktop is otherwise an unbounded hang.
    async fn establish(
        addr: SocketAddr,
        path: &str,
        handshake_timeout: Duration,
        initiator: Initiator,
        hello: Vec<u8>,
    ) -> Result<Self, ClientError> {
        let url = format!("ws://{addr}{path}");
        let attempt = async {
            // One WebSocket message is one Noise message, so nothing larger is ever legitimate.
            let ws_config = WebSocketConfig::default()
                .max_message_size(Some(MAX_NOISE_MESSAGE))
                .max_frame_size(Some(MAX_NOISE_MESSAGE));
            let (mut ws, _) =
                tokio_tungstenite::connect_async_with_config(url, Some(ws_config), true)
                    .await
                    .map_err(ClientError::WebSocket)?;
            send_binary(&mut ws, hello).await?;
            let reply = next_binary(&mut ws, Phase::Handshake).await?;
            let (session, confirm) = initiator
                .read_reply(&reply)
                .map_err(ClientError::Handshake)?;
            send_binary(&mut ws, confirm).await?;
            // The desktop refuses after CONFIRM with the uniform close, so only ADMIT proves
            // admission.
            let admit = next_binary(&mut ws, Phase::Handshake).await?;
            let (codec, bounds) =
                RecordCodec::admitted(session, &admit).map_err(ClientError::Record)?;
            Ok::<_, ClientError>((ws, codec, bounds))
        };
        let (ws, codec, bounds) = tokio::time::timeout(handshake_timeout, attempt)
            .await
            .map_err(|_| ClientError::HandshakeTimeout(handshake_timeout))??;
        let tail = OsTail::new().map_err(ClientError::Pacing)?;
        Ok(Self {
            ws,
            codec,
            pacer: InputPacer::new(bounds.keystrokes, Box::new(tail)),
            addr,
            bounds,
        })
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
            public: *self.session().remote_static(),
            handshake_timeout: self.bounds.handshake_timeout,
        }
    }

    /// Returns once the frame has left. A paced frame waits for its tick, at most one tick plus
    /// one per frame queued ahead of it; a bulk frame leaves at once, after anything queued.
    /// NOT cancel-safe: a caller that cancels it must end the link.
    pub async fn send(&mut self, frame: &[u8]) -> Result<(), ClientError> {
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
        self.pacer.enqueue(frame.to_vec(), now());
        while self.pacer.has_queued() {
            self.tick().await?;
        }
        Ok(())
    }

    /// Waits for the next paced record's tick and sends it.
    async fn tick(&mut self) -> Result<(), ClientError> {
        if let Some(due) = self.pacer.deadline() {
            tokio::time::sleep_until(tokio::time::Instant::from_std(due)).await;
        }
        if let Some(record) = self
            .pacer
            .on_tick(now(), &mut self.codec)
            .map_err(ClientError::Pacing)?
        {
            send_binary(&mut self.ws, record).await?;
        }
        Ok(())
    }

    /// Next complete app frame, or the desktop's sealed CLOSE. Unbounded in time on purpose: an
    /// idle terminal is not a failure. Sends the chaff tail while it waits. Cancel-safe: a chaff
    /// record is sealed only once the socket can take it, in the same poll, so cancelling never
    /// strands a sealed record and never skips a nonce.
    pub async fn recv(&mut self) -> Result<Inbound, ClientError> {
        loop {
            let record = match self.pacer.deadline() {
                None => next_binary(&mut self.ws, Phase::Admitted).await?,
                Some(due) => {
                    let due = tokio::time::Instant::from_std(due);
                    tokio::select! {
                        record = next_binary(&mut self.ws, Phase::Admitted) => record?,
                        () = tokio::time::sleep_until(due) => {
                            self.chaff().await?;
                            continue;
                        }
                    }
                }
            };
            if let Some(inbound) = self.codec.open(&record).map_err(ClientError::Record)? {
                return Ok(inbound);
            }
        }
    }

    /// After [`Self::pair`]: the owner's answer on the desktop. Unbounded in time on purpose: the
    /// owner may be across the room, and the phone's user ends the wait by dropping this. `Ok`
    /// only for [`PAIRING_APPROVED`]; any other close is `Rejected` carrying its own code.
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

    async fn chaff(&mut self) -> Result<(), ClientError> {
        let Self {
            ws, codec, pacer, ..
        } = self;
        std::future::poll_fn(|cx| {
            futures::ready!(ws.poll_ready_unpin(cx)).map_err(ClientError::WebSocket)?;
            let sealed = pacer.on_tick(now(), codec).map_err(ClientError::Pacing)?;
            if let Some(record) = sealed {
                ws.start_send_unpin(Message::binary(record))
                    .map_err(ClientError::WebSocket)?;
            }
            std::task::Poll::Ready(Ok::<_, ClientError>(()))
        })
        .await?;
        // A cancelled flush leaves the record buffered for the next write to flush.
        ws.flush().await.map_err(ClientError::WebSocket)
    }

    /// Sends anything still queued, the sealed CLOSE, then a bare 1000 WebSocket close; the
    /// closing handshake is bounded by the desktop's declared handshake timeout.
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
        for record in records {
            send_binary(&mut self.ws, record).await?;
        }
        let bare = CloseFrame {
            code: CloseCode::Normal,
            reason: "".into(),
        };
        let bound = self.bounds.handshake_timeout;
        let finish = async {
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
