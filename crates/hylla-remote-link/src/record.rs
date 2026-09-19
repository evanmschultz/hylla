//! Sealed record codec: application frames over an established [`Session`].
//!
//! One wire message is one Noise transport message; its plaintext is `[kind][body]`. snow owns
//! every nonce, so a replayed, reordered or tampered record fails to decrypt. snow leaves its
//! receive nonce unchanged on a failed decrypt, so the codec itself goes dead on the first
//! error: otherwise an attacker could probe with forgeries and the link would carry on.

use crate::handshake::{CONFIRM_KIND, LinkError, MAX_RECORD_PLAINTEXT, Session};

pub const KIND_FRAME_LAST: u8 = 0x00;
pub const KIND_FRAME_MORE: u8 = 0x01;
/// Body `[u16 BE code][UTF-8 reason]`; the real close reason travels sealed, not in the
/// WebSocket close frame.
pub const KIND_CLOSE: u8 = 0x02;
/// Same byte the handshake seals, so the two layers cannot disagree on it.
pub const KIND_CONFIRM: u8 = CONFIRM_KIND;
pub const MAX_FRAGMENT_BODY: usize = MAX_RECORD_PLAINTEXT - 1;
const CLOSE_CODE_LEN: usize = 2;
pub const MAX_CLOSE_REASON_BYTES: usize = MAX_FRAGMENT_BODY - CLOSE_CODE_LEN;

#[derive(Debug, thiserror::Error)]
pub enum RecordError {
    #[error("record failed to open")]
    Open(#[source] LinkError),
    #[error("record failed to seal")]
    Seal(#[source] LinkError),
    #[error("link is dead after an earlier record error")]
    Dead,
    #[error("link is closed")]
    Closed,
    #[error("record carried no kind byte")]
    Empty,
    #[error("unknown record kind {0:#04x}")]
    UnknownKind(u8),
    /// Admission already consumed CONFIRM; a second one is a forgery or a confused peer.
    #[error("CONFIRM record after admission")]
    UnexpectedConfirm,
    #[error("CLOSE record shorter than its code")]
    CloseTruncated,
    #[error("CLOSE reason is not UTF-8")]
    CloseReasonNotUtf8,
    #[error("CLOSE reason is {len} bytes, limit {MAX_CLOSE_REASON_BYTES}")]
    CloseReasonTooLong { len: usize },
    #[error("frame reached {len} bytes, limit {limit}")]
    FrameTooLarge { len: usize, limit: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inbound {
    Frame(Vec<u8>),
    Close { code: u16, reason: String },
}

/// Both directions of one admitted link. Every error is fatal: after one, every call returns
/// [`RecordError::Dead`].
#[derive(Debug)]
pub struct RecordCodec {
    session: Session,
    max_frame: usize,
    pending: Vec<u8>,
    dead: bool,
    sent_close: bool,
    received_close: bool,
}

impl RecordCodec {
    /// `max_frame` bounds one reassembled app frame in both directions; the peer MUST use the
    /// same bound or its larger frames kill the link.
    pub fn new(session: Session, max_frame: usize) -> Self {
        Self {
            session,
            max_frame,
            pending: Vec::new(),
            dead: false,
            sent_close: false,
            received_close: false,
        }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Wire records for one app frame, in send order. Sending them out of order kills the link.
    pub fn seal_frame(&mut self, frame: &[u8]) -> Result<Vec<Vec<u8>>, RecordError> {
        self.writable()?;
        if frame.len() > self.max_frame {
            return Err(RecordError::FrameTooLarge {
                len: frame.len(),
                limit: self.max_frame,
            });
        }
        let mut chunks = frame.chunks(MAX_FRAGMENT_BODY).peekable();
        if chunks.peek().is_none() {
            return Ok(vec![self.seal(KIND_FRAME_LAST, &[])?]);
        }
        let mut records = Vec::with_capacity(frame.len().div_ceil(MAX_FRAGMENT_BODY));
        while let Some(chunk) = chunks.next() {
            let kind = if chunks.peek().is_some() {
                KIND_FRAME_MORE
            } else {
                KIND_FRAME_LAST
            };
            records.push(self.seal(kind, chunk)?);
        }
        Ok(records)
    }

    /// The last record this side may send.
    pub fn seal_close(&mut self, code: u16, reason: &str) -> Result<Vec<u8>, RecordError> {
        self.writable()?;
        let len = reason.len();
        if len > MAX_CLOSE_REASON_BYTES {
            return Err(RecordError::CloseReasonTooLong { len });
        }
        let mut body = Vec::with_capacity(CLOSE_CODE_LEN + len);
        body.extend_from_slice(&code.to_be_bytes());
        body.extend_from_slice(reason.as_bytes());
        let record = self.seal(KIND_CLOSE, &body)?;
        self.sent_close = true;
        Ok(record)
    }

    /// `Ok(None)` for a fragment that did not complete a frame.
    pub fn open(&mut self, record: &[u8]) -> Result<Option<Inbound>, RecordError> {
        if self.dead {
            return Err(RecordError::Dead);
        }
        if self.received_close {
            return Err(RecordError::Closed);
        }
        let result = self.open_live(record);
        if result.is_err() {
            self.dead = true;
            self.pending = Vec::new();
        }
        result
    }

    fn open_live(&mut self, record: &[u8]) -> Result<Option<Inbound>, RecordError> {
        let plain = self.session.open(record).map_err(RecordError::Open)?;
        let Some((&kind, body)) = plain.split_first() else {
            return Err(RecordError::Empty);
        };
        match kind {
            KIND_FRAME_MORE | KIND_FRAME_LAST => {
                let len = self.pending.len() + body.len();
                if len > self.max_frame {
                    return Err(RecordError::FrameTooLarge {
                        len,
                        limit: self.max_frame,
                    });
                }
                self.pending.extend_from_slice(body);
                if kind == KIND_FRAME_MORE {
                    return Ok(None);
                }
                Ok(Some(Inbound::Frame(std::mem::take(&mut self.pending))))
            }
            KIND_CLOSE => {
                let [hi, lo, reason @ ..] = body else {
                    return Err(RecordError::CloseTruncated);
                };
                let reason = std::str::from_utf8(reason)
                    .map_err(|_| RecordError::CloseReasonNotUtf8)?
                    .to_owned();
                self.received_close = true;
                self.pending = Vec::new();
                Ok(Some(Inbound::Close {
                    code: u16::from_be_bytes([*hi, *lo]),
                    reason,
                }))
            }
            KIND_CONFIRM => Err(RecordError::UnexpectedConfirm),
            other => Err(RecordError::UnknownKind(other)),
        }
    }

    fn writable(&self) -> Result<(), RecordError> {
        if self.dead {
            return Err(RecordError::Dead);
        }
        if self.sent_close {
            return Err(RecordError::Closed);
        }
        Ok(())
    }

    fn seal(&mut self, kind: u8, body: &[u8]) -> Result<Vec<u8>, RecordError> {
        let mut plain = Vec::with_capacity(1 + body.len());
        plain.push(kind);
        plain.extend_from_slice(body);
        self.session.seal(&plain).map_err(|e| {
            // A failed seal may have consumed a nonce; the peer cannot follow after it.
            self.dead = true;
            RecordError::Seal(e)
        })
    }
}
