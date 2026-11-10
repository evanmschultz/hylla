//! Sealed record codec: application frames over an established [`Session`].
//!
//! One wire message is one Noise transport message; its plaintext is
//! `[kind][u16 BE body_len][body][zero pad]`, padded to the smallest DECLARED bucket that holds
//! it, so a record's length reveals a bucket and never a body length (Noise rev 34
//! §"Application responsibilities" recommends a padded payload format for this). Padding must be
//! zero: a peer that pads with anything else is refused rather than trusted to mean nothing.
//! snow owns every nonce, so a replayed, reordered or tampered record fails to decrypt. snow
//! leaves its receive nonce unchanged on a failed decrypt, so the codec itself goes dead on the
//! first error: otherwise an attacker could probe with forgeries and the link would carry on.

use std::time::Duration;

use crate::handshake::{CONFIRM_KIND, LinkError, MAX_RECORD_PLAINTEXT, Session};
use crate::link::whole_millis;
use crate::pacing::{KeystrokePolicy, PolicyError};

pub const KIND_FRAME_LAST: u8 = 0x00;
pub const KIND_FRAME_MORE: u8 = 0x01;
/// Body `[u16 BE code][UTF-8 reason]`; the real close reason travels sealed, not in the
/// WebSocket close frame.
pub const KIND_CLOSE: u8 = 0x02;
/// Same byte the handshake seals, so the two layers cannot disagree on it.
pub const KIND_CONFIRM: u8 = CONFIRM_KIND;
/// The desktop's first record after admission. Body
/// `[u64 BE max_frame][u64 BE handshake ms][u64 BE tick ms][u64 BE tail min ms]
/// [u64 BE tail max ms][u16 BE paced record][u16 BE n][u16 BE bucket; n]`: its arrival is the
/// phone's only proof it was admitted, and its values are the desktop's declared bounds,
/// authenticated by the channel they arrive on.
pub const KIND_ADMIT: u8 = 0x05;
/// Chaff: an empty body the receiver discards. On the wire it is the same size as a paced
/// keystroke, which is the point.
pub const KIND_PAD: u8 = 0x06;
/// Set on every record a sender seals while it is in an input burst. The desktop paces its
/// output while the phone's latest record carries it. Inside the seal, so it costs no size.
pub const BURST_FLAG: u8 = 0x80;
/// The desktop's sealed CLOSE answering a PAIR once its owner chose. The code alone enrolls
/// nothing: a PAIR is admitted only to wait, and only `PAIRING_APPROVED` means the phone was
/// enrolled.
pub const PAIRING_APPROVED: (u16, &str) = (4008, "pairing_approved");
pub const PAIRING_DECLINED: (u16, &str) = (4009, "pairing_declined");
/// `[kind][u16 BE body_len]`.
pub const RECORD_HEADER_LEN: usize = 3;
const CLOSE_CODE_LEN: usize = 2;
const ADMIT_FIXED_LEN: usize = 8 * 5 + 2 + 2;
const ADMIT_BUCKET_LEN: usize = 2;

/// One piece of a frame for [`RecordCodec::seal_fixed`].
#[derive(Clone, Copy, Debug)]
pub struct Fragment<'a> {
    pub body: &'a [u8],
    /// Completes the frame.
    pub last: bool,
}

/// The declared plaintext sizes every record is padded to: strictly ascending, each larger than
/// the header, none past Noise's plaintext ceiling, and the largest able to carry ADMIT.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordBuckets(Vec<usize>);

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BucketError {
    #[error("no record bucket declared")]
    Empty,
    #[error("record bucket {bucket} does not exceed the {RECORD_HEADER_LEN}-byte record header")]
    TooSmall { bucket: usize },
    #[error("record bucket {bucket} exceeds the {MAX_RECORD_PLAINTEXT}-byte Noise plaintext limit")]
    TooLarge { bucket: usize },
    #[error("record buckets must be strictly ascending; {next} follows {previous}")]
    NotAscending { previous: usize, next: usize },
    #[error("largest record bucket {largest} cannot carry ADMIT, which needs {needed}")]
    AdmitDoesNotFit { largest: usize, needed: usize },
}

impl RecordBuckets {
    pub fn new(sizes: Vec<usize>) -> Result<Self, BucketError> {
        let mut previous = None;
        for &bucket in &sizes {
            if bucket <= RECORD_HEADER_LEN {
                return Err(BucketError::TooSmall { bucket });
            }
            if bucket > MAX_RECORD_PLAINTEXT {
                return Err(BucketError::TooLarge { bucket });
            }
            if let Some(previous) = previous.filter(|&p| p >= bucket) {
                return Err(BucketError::NotAscending {
                    previous,
                    next: bucket,
                });
            }
            previous = Some(bucket);
        }
        let largest = previous.ok_or(BucketError::Empty)?;
        let needed = RECORD_HEADER_LEN + admit_body_len(sizes.len());
        if largest < needed {
            return Err(BucketError::AdmitDoesNotFit { largest, needed });
        }
        Ok(Self(sizes))
    }

    pub fn sizes(&self) -> &[usize] {
        &self.0
    }

    /// Body bytes one record carries; a frame fragments at this.
    pub fn max_body(&self) -> usize {
        self.largest() - RECORD_HEADER_LEN
    }

    pub fn max_close_reason(&self) -> usize {
        self.max_body() - CLOSE_CODE_LEN
    }

    /// Construction refuses an empty set, so there is always a largest.
    fn largest(&self) -> usize {
        self.0.last().copied().unwrap_or_default()
    }

    fn fit(&self, plain_len: usize) -> Option<usize> {
        self.0.iter().copied().find(|&b| b >= plain_len)
    }

    fn contains(&self, plain_len: usize) -> bool {
        self.0.binary_search(&plain_len).is_ok()
    }
}

fn admit_body_len(buckets: usize) -> usize {
    ADMIT_FIXED_LEN + ADMIT_BUCKET_LEN * buckets
}

/// The desktop's declared link bounds, as ADMIT carries them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkBounds {
    /// Largest reassembled app frame in either direction.
    pub max_frame: usize,
    /// Bounds connect, both handshake messages, CONFIRM and ADMIT, and on its own budget the whole
    /// of a client's close: its drain, sealed CLOSE, bare close and closing handshake.
    pub handshake_timeout: Duration,
    /// Plaintext sizes both directions pad every record to.
    pub buckets: RecordBuckets,
    /// How the phone paces small frames and the desktop its echo.
    pub keystrokes: KeystrokePolicy,
}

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
    #[error("record plaintext is {len} bytes, not a declared bucket")]
    NotABucket { len: usize },
    #[error("record plaintext is {len} bytes, shorter than its header")]
    HeaderTruncated { len: usize },
    #[error("record header claims {body_len} body bytes, only {room} follow it")]
    BodyOverrun { body_len: usize, room: usize },
    #[error("record padding is not all zero")]
    NonzeroPadding,
    #[error("a {len}-byte record plaintext fits no declared bucket")]
    NoBucket { len: usize },
    #[error("unknown record kind {0:#04x}")]
    UnknownKind(u8),
    /// Admission already consumed CONFIRM; a second one is a forgery or a confused peer.
    #[error("CONFIRM record after admission")]
    UnexpectedConfirm,
    /// Only the desktop sends ADMIT, and only as its first record.
    #[error("ADMIT record after admission")]
    UnexpectedAdmit,
    #[error("first record after CONFIRM is kind {0:#04x}, not ADMIT")]
    NotAdmitted(u8),
    #[error("ADMIT body is {len} bytes, not {ADMIT_FIXED_LEN} plus 2 per declared bucket")]
    AdmitLength { len: usize },
    #[error("ADMIT declares an unusable {0}")]
    AdmitBound(&'static str),
    #[error("ADMIT declares unusable record buckets")]
    AdmitBuckets(#[source] BucketError),
    #[error("ADMIT declares an unusable keystroke policy")]
    AdmitKeystrokes(#[source] PolicyError),
    #[error("chaff record carries {len} body bytes")]
    PadBody { len: usize },
    #[error("CLOSE record shorter than its code")]
    CloseTruncated,
    #[error("CLOSE reason is not UTF-8")]
    CloseReasonNotUtf8,
    #[error("CLOSE reason is {len} bytes, limit {limit}")]
    CloseReasonTooLong { len: usize, limit: usize },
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
    buckets: RecordBuckets,
    pending: Vec<u8>,
    dead: bool,
    sent_close: bool,
    received_close: bool,
    /// Set by the last [`Self::seal_fixed`]; every seal carries it.
    sending_burst: bool,
    /// Whether the peer's latest record carried [`BURST_FLAG`].
    peer_burst: bool,
}

impl RecordCodec {
    /// `max_frame` bounds one reassembled app frame in both directions and `buckets` the
    /// plaintext sizes; the peer MUST use the same of both or its records kill the link.
    pub fn new(session: Session, max_frame: usize, buckets: RecordBuckets) -> Self {
        Self {
            session,
            max_frame,
            buckets,
            pending: Vec::new(),
            dead: false,
            sent_close: false,
            received_close: false,
            sending_burst: false,
            peer_burst: false,
        }
    }

    /// Whether the peer's latest record said it is in an input burst.
    pub fn peer_in_burst(&self) -> bool {
        self.peer_burst
    }

    /// Phone side: `record` must be the desktop's ADMIT. Returns the codec bounded by the
    /// desktop's declared frame size and buckets, and the declared bounds themselves. ADMIT's own
    /// length is checked against the buckets it declares, since none are known before it.
    pub fn admitted(
        mut session: Session,
        record: &[u8],
    ) -> Result<(Self, LinkBounds), RecordError> {
        let plain = session.open(record).map_err(RecordError::Open)?;
        let (kind, body) = unpad(&plain)?;
        if kind != KIND_ADMIT {
            return Err(RecordError::NotAdmitted(kind));
        }
        let length = || RecordError::AdmitLength { len: body.len() };
        let mut rest = body;
        let mut u64_field = || {
            take::<8>(&mut rest)
                .map(u64::from_be_bytes)
                .ok_or_else(length)
        };
        let frame = u64_field()?;
        let ms = u64_field()?;
        let tick_ms = u64_field()?;
        let tail_min_ms = u64_field()?;
        let tail_max_ms = u64_field()?;
        let mut u16_field = || {
            take::<2>(&mut rest)
                .map(u16::from_be_bytes)
                .ok_or_else(length)
        };
        let paced = usize::from(u16_field()?);
        let count = usize::from(u16_field()?);
        if body.len() != admit_body_len(count) {
            return Err(length());
        }
        let listed = rest;
        let max_frame = usize::try_from(frame)
            .ok()
            .filter(|&n| n > 0)
            .ok_or(RecordError::AdmitBound("max_frame"))?;
        if ms == 0 {
            return Err(RecordError::AdmitBound("handshake timeout"));
        }
        // The length check above leaves no remainder.
        let (pairs, _) = listed.as_chunks::<ADMIT_BUCKET_LEN>();
        let sizes = pairs
            .iter()
            .map(|b| usize::from(u16::from_be_bytes(*b)))
            .collect();
        let buckets = RecordBuckets::new(sizes).map_err(RecordError::AdmitBuckets)?;
        if !buckets.contains(plain.len()) {
            return Err(RecordError::NotABucket { len: plain.len() });
        }
        let keystrokes =
            KeystrokePolicy::from_millis(tick_ms, tail_min_ms, tail_max_ms, paced, &buckets)
                .map_err(RecordError::AdmitKeystrokes)?;
        let bounds = LinkBounds {
            max_frame,
            handshake_timeout: Duration::from_millis(ms),
            buckets: buckets.clone(),
            keystrokes,
        };
        Ok((Self::new(session, max_frame, buckets), bounds))
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Desktop side, the first record after admission: declares this codec's frame bound,
    /// buckets, `handshake_timeout` and keystroke pacing to the phone.
    pub fn seal_admit(
        &mut self,
        handshake_timeout: Duration,
        keystrokes: &KeystrokePolicy,
    ) -> Result<Vec<u8>, RecordError> {
        self.writable()?;
        let ms =
            whole_millis(handshake_timeout).ok_or(RecordError::AdmitBound("handshake timeout"))?;
        let frame = u64::try_from(self.max_frame)
            .ok()
            .filter(|&n| n > 0)
            .ok_or(RecordError::AdmitBound("max_frame"))?;
        if !self.buckets.contains(keystrokes.record()) {
            return Err(RecordError::AdmitKeystrokes(PolicyError::NotABucket {
                record: keystrokes.record(),
            }));
        }
        let sizes = self.buckets.sizes();
        let mut body = Vec::with_capacity(admit_body_len(sizes.len()));
        for n in [
            frame,
            ms,
            keystrokes.tick_ms(),
            keystrokes.tail_min_ms(),
            keystrokes.tail_max_ms(),
        ] {
            body.extend_from_slice(&n.to_be_bytes());
        }
        // Construction bounds every bucket, and so their count, by the u16 plaintext ceiling.
        for n in [keystrokes.record(), sizes.len()]
            .into_iter()
            .chain(sizes.iter().copied())
        {
            let n = u16::try_from(n).map_err(|_| RecordError::NoBucket { len: n })?;
            body.extend_from_slice(&n.to_be_bytes());
        }
        self.seal(KIND_ADMIT, &body)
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
        let max_body = self.buckets.max_body();
        let mut chunks = frame.chunks(max_body).peekable();
        if chunks.peek().is_none() {
            return Ok(vec![self.seal(KIND_FRAME_LAST, &[])?]);
        }
        let mut records = Vec::with_capacity(frame.len().div_ceil(max_body));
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

    /// One record padded to exactly `bucket`: a frame fragment, or chaff for `None`. `burst`
    /// becomes the flag on this and every later record until the next call.
    pub fn seal_fixed(
        &mut self,
        fragment: Option<Fragment<'_>>,
        bucket: usize,
        burst: bool,
    ) -> Result<Vec<u8>, RecordError> {
        self.writable()?;
        if !self.buckets.contains(bucket) {
            return Err(RecordError::NotABucket { len: bucket });
        }
        let (kind, body) = match fragment {
            None => (KIND_PAD, &[][..]),
            Some(Fragment { body, last: true }) => (KIND_FRAME_LAST, body),
            Some(Fragment { body, last: false }) => (KIND_FRAME_MORE, body),
        };
        let used = RECORD_HEADER_LEN + body.len();
        if used > bucket {
            return Err(RecordError::NoBucket { len: used });
        }
        self.sending_burst = burst;
        self.seal_sized(kind, body, bucket)
    }

    /// The last record this side may send.
    pub fn seal_close(&mut self, code: u16, reason: &str) -> Result<Vec<u8>, RecordError> {
        self.writable()?;
        let len = reason.len();
        let limit = self.buckets.max_close_reason();
        if len > limit {
            return Err(RecordError::CloseReasonTooLong { len, limit });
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
        if !self.buckets.contains(plain.len()) {
            return Err(RecordError::NotABucket { len: plain.len() });
        }
        let (flagged, body) = unpad(&plain)?;
        self.peer_burst = flagged & BURST_FLAG != 0;
        match flagged & !BURST_FLAG {
            KIND_PAD if body.is_empty() => Ok(None),
            KIND_PAD => Err(RecordError::PadBody { len: body.len() }),
            KIND_FRAME_MORE | KIND_FRAME_LAST => {
                let kind = flagged & !BURST_FLAG;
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
            KIND_ADMIT => Err(RecordError::UnexpectedAdmit),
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

    /// Refuses before the session is touched when no bucket fits, so no nonce is spent.
    fn seal(&mut self, kind: u8, body: &[u8]) -> Result<Vec<u8>, RecordError> {
        let used = RECORD_HEADER_LEN + body.len();
        let size = self
            .buckets
            .fit(used)
            .ok_or(RecordError::NoBucket { len: used })?;
        self.seal_sized(kind, body, size)
    }

    /// `size` is a declared bucket that holds the header and `body`.
    fn seal_sized(&mut self, kind: u8, body: &[u8], size: usize) -> Result<Vec<u8>, RecordError> {
        let body_len = u16::try_from(body.len()).map_err(|_| RecordError::NoBucket {
            len: RECORD_HEADER_LEN + body.len(),
        })?;
        let kind = if self.sending_burst {
            kind | BURST_FLAG
        } else {
            kind
        };
        let mut plain = Vec::with_capacity(size);
        plain.push(kind);
        plain.extend_from_slice(&body_len.to_be_bytes());
        plain.extend_from_slice(body);
        plain.resize(size, 0);
        self.session.seal(&plain).map_err(|e| {
            // A failed seal may have consumed a nonce; the peer cannot follow after it.
            self.dead = true;
            RecordError::Seal(e)
        })
    }
}

fn take<const N: usize>(rest: &mut &[u8]) -> Option<[u8; N]> {
    let (head, tail) = rest.split_first_chunk::<N>()?;
    *rest = tail;
    Some(*head)
}

/// `(kind, body)` of a padded plaintext. The plaintext is already authenticated, so the padding
/// check need not be constant-time.
fn unpad(plain: &[u8]) -> Result<(u8, &[u8]), RecordError> {
    let [kind, hi, lo, rest @ ..] = plain else {
        return Err(RecordError::HeaderTruncated { len: plain.len() });
    };
    let body_len = usize::from(u16::from_be_bytes([*hi, *lo]));
    if body_len > rest.len() {
        return Err(RecordError::BodyOverrun {
            body_len,
            room: rest.len(),
        });
    }
    let (body, pad) = rest.split_at(body_len);
    if pad.iter().any(|&b| b != 0) {
        return Err(RecordError::NonzeroPadding);
    }
    Ok((*kind, body))
}
