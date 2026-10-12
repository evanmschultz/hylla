//! An admitted connection: every app frame travels sealed, fragmented and
//! reassembled by the record codec. The WebSocket close is a bare 1000; the
//! real code and reason ride inside a sealed CLOSE record.
//!
//! While the phone is typing, output waits for the declared keystroke tick
//! before it leaves, so the shell's echo cannot replay the rhythm the phone's
//! paced input hid.

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::SinkExt;
use hylla_remote_link::handshake::Session;
use hylla_remote_link::pacing::{EchoPacer, KeystrokePolicy};
use hylla_remote_link::record::{Inbound, RecordBuckets, RecordCodec};
use tokio::time::Instant;

use super::auth::AUTH_TIMEOUT;

const BARE_NORMAL: u16 = 1000;

pub(super) enum Incoming {
    Frame(Vec<u8>),
    /// A text message: the link carries only sealed binary records.
    Unsupported,
    /// The phone closed, sealed or bare; [`SealedSocket::finish`] completes
    /// the closing handshake.
    Closed,
    /// Transport error, end of stream, or a record that failed to open.
    Gone,
}

/// The connection is over; nothing more reaches the phone.
#[derive(Debug)]
pub(super) struct LinkDown;

pub(super) struct SealedSocket {
    socket: WebSocket,
    codec: RecordCodec,
    keystrokes: KeystrokePolicy,
    echo: EchoPacer,
    saw_bare_close: bool,
    max_frame: usize,
}

impl SealedSocket {
    /// Both ends bound one reassembled frame by the declared `max_frame`, so
    /// the largest frame the desktop may send is also the largest it accepts;
    /// `buckets` is the declared padding and `keystrokes` the declared pacing.
    /// ADMIT carries all three to the phone.
    pub(super) fn new(
        socket: WebSocket,
        session: Session,
        max_frame: usize,
        buckets: RecordBuckets,
        keystrokes: KeystrokePolicy,
    ) -> Self {
        Self {
            socket,
            codec: RecordCodec::new(session, max_frame, buckets),
            echo: EchoPacer::new(&keystrokes),
            keystrokes,
            saw_bare_close: false,
            max_frame,
        }
    }

    /// The largest app frame this link carries.
    pub(super) fn max_frame(&self) -> usize {
        self.max_frame
    }

    /// The first record after admission: tells the phone it was admitted and declares this
    /// desktop's frame bound, record buckets, keystroke pacing and admission timeout, sealed so
    /// no one between can alter them.
    pub(super) async fn admit(&mut self) -> Result<(), LinkDown> {
        let record = self
            .codec
            .seal_admit(AUTH_TIMEOUT, &self.keystrokes)
            .map_err(|e| {
                log::debug!("remote link: the admission did not seal: {e}");
                LinkDown
            })?;
        self.socket
            .send(Message::Binary(record.into()))
            .await
            .map_err(|_| LinkDown)
    }

    /// Cancel-safe: the only await is the socket read, and a partial frame
    /// waits in the codec, not here.
    pub(super) async fn recv(&mut self) -> Incoming {
        loop {
            let record = match self.socket.recv().await {
                Some(Ok(Message::Binary(record))) => record,
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(Message::Text(_))) => return Incoming::Unsupported,
                Some(Ok(Message::Close(_))) => {
                    self.saw_bare_close = true;
                    return Incoming::Closed;
                }
                // The link died under us: no close code exists to report.
                Some(Err(_)) | None => {
                    log::info!("remote link: the link dropped without a close");
                    return Incoming::Gone;
                }
            };
            let opened = self.codec.open(&record);
            self.echo
                .observe(self.codec.peer_in_burst(), Instant::now().into_std());
            match opened {
                Ok(None) => {}
                Ok(Some(Inbound::Frame(frame))) => return Incoming::Frame(frame),
                Ok(Some(Inbound::Close { .. })) => return Incoming::Closed,
                Err(e) => {
                    log::debug!("remote link: a record did not open: {e}");
                    return Incoming::Gone;
                }
            }
        }
    }

    /// While the phone types, waits for the next keystroke tick first: at most
    /// one tick, and every frame ready on the same tick leaves on it.
    /// NOT cancel-safe for a frame of several records: a caller that cancels
    /// it must end the connection, as every caller does.
    pub(super) async fn send(&mut self, frame: &[u8]) -> Result<(), LinkDown> {
        let release = self.echo.release_at(Instant::now().into_std());
        tokio::time::sleep_until(Instant::from_std(release)).await;
        let records = self.codec.seal_frame(frame).map_err(|e| {
            log::debug!("remote link: a frame did not seal: {e}");
            LinkDown
        })?;
        for record in records {
            self.socket
                .send(Message::Binary(record.into()))
                .await
                .map_err(|_| LinkDown)?;
        }
        Ok(())
    }

    /// The sealed CLOSE, then the bare 1000, then the closing handshake.
    pub(super) async fn close(mut self, (code, reason): (u16, &str)) {
        // Every desktop-side close funnels here, so one line covers them all.
        log::info!("remote link: desktop closed the link: {code} {reason}");
        match self.codec.seal_close(code, reason) {
            // A peer that already hung up has nothing left to be told.
            Ok(record) => {
                let _ = self.socket.send(Message::Binary(record.into())).await;
            }
            Err(e) => log::debug!("remote link: the close did not seal: {e}"),
        }
        let bare = Message::Close(Some(CloseFrame {
            code: BARE_NORMAL,
            reason: "".into(),
        }));
        let _ = self.socket.send(bare).await;
        settle(&mut self.socket).await;
    }

    /// After the phone's close: waits for its bare close if only the sealed
    /// one came, bounded, then flushes the reply so its handshake completes.
    pub(super) async fn finish(mut self) {
        log::info!("remote link: the phone closed the link");
        if !self.saw_bare_close {
            let drain = async {
                while let Some(Ok(message)) = self.socket.recv().await {
                    if matches!(message, Message::Close(_)) {
                        break;
                    }
                }
            };
            // A phone that never sends its bare close is dropped at the bound.
            let _ = tokio::time::timeout(AUTH_TIMEOUT, drain).await;
        }
        // The peer asked to close; a failure here means it already has.
        let _ = SinkExt::close(&mut self.socket).await;
    }
}

/// Flushes what was sent, then reads to the peer's own close or the end of the
/// stream, bounded. The desktop's half of the closing handshake, which the
/// phone's own client already does.
///
/// A socket let go with bytes it never read IS reset, not closed — observed, not
/// a hazard in theory — and the RST discards whatever the peer had buffered,
/// including the close frame saying WHY. Without this a phone refused on
/// revocation has only a bare transport failure to explain itself with.
pub(super) async fn settle(socket: &mut WebSocket) {
    let _ = SinkExt::flush(socket).await;
    let drain = async {
        while let Some(Ok(message)) = socket.recv().await {
            if matches!(message, Message::Close(_)) {
                break;
            }
        }
    };
    // A peer that answers nothing is let go at the bound rather than held open.
    let _ = tokio::time::timeout(AUTH_TIMEOUT, drain).await;
}
