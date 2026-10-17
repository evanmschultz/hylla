//! Binary frames of the phone↔desktop RPC link. Ids, channels and indices are
//! big-endian u32. A JSON or raw body runs to the end of its frame, so one
//! frame carries exactly one message and nothing may follow it.
//!
//! The two directions reuse tag values, so a frame only means something once
//! its direction is known; each direction has its own decoder.

use std::fmt;

use serde::de::{DeserializeOwned, Error as _};
use serde::ser::Serializer;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    PhoneToDesktop,
    DesktopToPhone,
}

impl fmt::Display for Direction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PhoneToDesktop => "phone→desktop",
            Self::DesktopToPhone => "desktop→phone",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameKind {
    Call,
    CallRaw,
    OkJson,
    OkRaw,
    Error,
    /// The answer is larger than one part: the desktop holds it, and the
    /// phone reads it part by part with `rpc_part`.
    OkSplit,
    ChJson,
    ChRaw,
    ChEnd,
    Event,
}

impl FrameKind {
    pub const fn tag(self) -> u8 {
        match self {
            Self::Call | Self::OkJson => 0x10,
            Self::CallRaw | Self::OkRaw => 0x11,
            Self::Error => 0x12,
            Self::OkSplit => 0x13,
            Self::ChJson => 0x20,
            Self::ChRaw => 0x21,
            Self::ChEnd => 0x22,
            Self::Event => 0x30,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Call => "CALL",
            Self::CallRaw => "CALL_RAW",
            Self::OkJson => "OK_JSON",
            Self::OkRaw => "OK_RAW",
            Self::Error => "ERR",
            Self::OkSplit => "OK_SPLIT",
            Self::ChJson => "CH_JSON",
            Self::ChRaw => "CH_RAW",
            Self::ChEnd => "CH_END",
            Self::Event => "EVENT",
        }
    }

    fn of(direction: Direction, tag: u8) -> Option<Self> {
        let kind = match (direction, tag) {
            (Direction::PhoneToDesktop, 0x10) => Self::Call,
            (Direction::PhoneToDesktop, 0x11) => Self::CallRaw,
            (Direction::DesktopToPhone, 0x10) => Self::OkJson,
            (Direction::DesktopToPhone, 0x11) => Self::OkRaw,
            (Direction::DesktopToPhone, 0x12) => Self::Error,
            (Direction::DesktopToPhone, 0x13) => Self::OkSplit,
            (Direction::DesktopToPhone, 0x20) => Self::ChJson,
            (Direction::DesktopToPhone, 0x21) => Self::ChRaw,
            (Direction::DesktopToPhone, 0x22) => Self::ChEnd,
            (Direction::DesktopToPhone, 0x30) => Self::Event,
            _ => return None,
        };
        Some(kind)
    }
}

impl fmt::Display for FrameKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Debug)]
pub enum FrameError {
    Empty {
        direction: Direction,
    },
    UnknownKind {
        direction: Direction,
        tag: u8,
    },
    Truncated {
        kind: FrameKind,
        needed: usize,
        available: usize,
    },
    Trailing {
        kind: FrameKind,
        extra: usize,
    },
    Json {
        kind: FrameKind,
        source: serde_json::Error,
    },
    /// CALL_RAW's header length is a u16 on the wire.
    HeaderTooLong {
        len: usize,
    },
    Oversized {
        kind: FrameKind,
        len: usize,
        limit: usize,
    },
}

impl FrameError {
    /// `None` when the frame never got as far as naming a kind.
    pub fn kind(&self) -> Option<FrameKind> {
        match self {
            Self::Empty { .. } | Self::UnknownKind { .. } => None,
            Self::HeaderTooLong { .. } => Some(FrameKind::CallRaw),
            Self::Truncated { kind, .. }
            | Self::Trailing { kind, .. }
            | Self::Json { kind, .. }
            | Self::Oversized { kind, .. } => Some(*kind),
        }
    }
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty { direction } => write!(f, "empty {direction} rpc frame"),
            Self::UnknownKind { direction, tag } => {
                write!(f, "unknown {direction} rpc frame kind 0x{tag:02x}")
            }
            Self::Truncated {
                kind,
                needed,
                available,
            } => write!(
                f,
                "{kind} frame truncated: needs {needed} bytes, has {available}"
            ),
            Self::Trailing { kind, extra } => {
                write!(f, "{kind} frame has {extra} trailing bytes")
            }
            Self::Json { kind, source } => write!(f, "{kind} frame JSON is invalid: {source}"),
            Self::HeaderTooLong { len } => write!(
                f,
                "{} header JSON is {len} bytes; its length field holds at most {}",
                FrameKind::CallRaw,
                u16::MAX
            ),
            Self::Oversized { kind, len, limit } => {
                write!(f, "{kind} frame is {len} bytes; the limit is {limit}")
            }
        }
    }
}

impl std::error::Error for FrameError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Json { source, .. } => Some(source),
            Self::Empty { .. }
            | Self::UnknownKind { .. }
            | Self::Truncated { .. }
            | Self::Trailing { .. }
            | Self::HeaderTooLong { .. }
            | Self::Oversized { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PhoneFrame {
    Call {
        id: u32,
        cmd: String,
        args: Map<String, Value>,
    },
    /// Header order is kept: it is what the phone sent.
    CallRaw {
        id: u32,
        cmd: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum DesktopFrame {
    OkJson {
        id: u32,
        value: Value,
    },
    OkRaw {
        id: u32,
        bytes: Vec<u8>,
    },
    Error {
        id: u32,
        message: String,
    },
    OkSplit {
        id: u32,
        split: Split,
    },
    ChJson {
        channel: u32,
        index: u32,
        payload: Value,
    },
    ChRaw {
        channel: u32,
        index: u32,
        bytes: Vec<u8>,
    },
    ChEnd {
        channel: u32,
        index: u32,
    },
    /// Tauri's `Event` shape, addressed to the phone's listener `handler`.
    Event {
        handler: u32,
        event: String,
        id: u32,
        payload: Value,
    },
}

/// What an answer held for reading in parts is: JSON text, or raw bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SplitKind {
    Json,
    Raw,
}

/// An answer the desktop holds because it is larger than one part. The phone
/// reads `total_bytes` from offset 0 in parts of at most `part_bytes`, checks
/// the SHA-256 of the whole, and only then takes it as the answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Split {
    pub token: u32,
    pub kind: SplitKind,
    pub total_bytes: u64,
    pub part_bytes: u64,
    /// Lower-case hex.
    pub sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CallBody {
    cmd: String,
    args: Map<String, Value>,
}

#[derive(Serialize)]
struct CallBodyRef<'a> {
    cmd: &'a str,
    args: &'a Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawHead {
    cmd: String,
    headers: Map<String, Value>,
}

#[derive(Serialize)]
struct RawHeadRef<'a> {
    cmd: &'a str,
    headers: HeadersRef<'a>,
}

struct HeadersRef<'a>(&'a [(String, String)]);

impl Serialize for HeadersRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.iter().map(|(name, value)| (name, value)))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventBody {
    event: String,
    id: u32,
    payload: Value,
}

#[derive(Serialize)]
struct EventBodyRef<'a> {
    event: &'a str,
    id: u32,
    payload: &'a Value,
}

impl PhoneFrame {
    pub fn kind(&self) -> FrameKind {
        match self {
            Self::Call { .. } => FrameKind::Call,
            Self::CallRaw { .. } => FrameKind::CallRaw,
        }
    }

    /// Reads one frame no longer than the link's declared `max_frame`.
    pub fn decode_within(frame: &[u8], max_frame: usize) -> Result<Self, FrameError> {
        let mut r = Reader::open(Direction::PhoneToDesktop, frame, max_frame)?;
        let kind = r.kind;
        match kind {
            FrameKind::Call => {
                let id = r.u32()?;
                let CallBody { cmd, args } = r.json()?;
                Ok(Self::Call { id, cmd, args })
            }
            FrameKind::CallRaw => {
                let id = r.u32()?;
                let len = usize::from(r.u16()?);
                let RawHead { cmd, headers } = parse(kind, r.take(len)?)?;
                let headers = headers
                    .into_iter()
                    .map(|(name, value)| match value {
                        Value::String(value) => Ok((name, value)),
                        _ => Err(FrameError::Json {
                            kind,
                            source: serde_json::Error::custom(format!(
                                "header {name:?} is not a string"
                            )),
                        }),
                    })
                    .collect::<Result<_, _>>()?;
                Ok(Self::CallRaw {
                    id,
                    cmd,
                    headers,
                    body: r.rest().to_vec(),
                })
            }
            FrameKind::OkJson
            | FrameKind::OkRaw
            | FrameKind::Error
            | FrameKind::OkSplit
            | FrameKind::ChJson
            | FrameKind::ChRaw
            | FrameKind::ChEnd
            | FrameKind::Event => Err(FrameError::UnknownKind {
                direction: Direction::PhoneToDesktop,
                tag: kind.tag(),
            }),
        }
    }

    /// Writes one frame, refused past the link's declared `max_frame`.
    pub fn encode_within(&self, max_frame: usize) -> Result<Vec<u8>, FrameError> {
        let w = Writer::new(self.kind(), max_frame);
        match self {
            Self::Call { id, cmd, args } => w.u32(*id).json(&CallBodyRef { cmd, args })?.finish(),
            Self::CallRaw {
                id,
                cmd,
                headers,
                body,
            } => {
                let head = serde_json::to_vec(&RawHeadRef {
                    cmd,
                    headers: HeadersRef(headers),
                })
                .map_err(|source| FrameError::Json {
                    kind: FrameKind::CallRaw,
                    source,
                })?;
                let len = u16::try_from(head.len())
                    .map_err(|_| FrameError::HeaderTooLong { len: head.len() })?;
                w.u32(*id)
                    .bytes(&len.to_be_bytes())
                    .bytes(&head)
                    .bytes(body)
                    .finish()
            }
        }
    }
}

impl DesktopFrame {
    pub fn kind(&self) -> FrameKind {
        match self {
            Self::OkJson { .. } => FrameKind::OkJson,
            Self::OkRaw { .. } => FrameKind::OkRaw,
            Self::Error { .. } => FrameKind::Error,
            Self::OkSplit { .. } => FrameKind::OkSplit,
            Self::ChJson { .. } => FrameKind::ChJson,
            Self::ChRaw { .. } => FrameKind::ChRaw,
            Self::ChEnd { .. } => FrameKind::ChEnd,
            Self::Event { .. } => FrameKind::Event,
        }
    }

    /// Reads one frame no longer than the link's declared `max_frame`.
    pub fn decode_within(frame: &[u8], max_frame: usize) -> Result<Self, FrameError> {
        let mut r = Reader::open(Direction::DesktopToPhone, frame, max_frame)?;
        let kind = r.kind;
        match kind {
            FrameKind::OkJson => Ok(Self::OkJson {
                id: r.u32()?,
                value: r.json()?,
            }),
            FrameKind::OkRaw => Ok(Self::OkRaw {
                id: r.u32()?,
                bytes: r.rest().to_vec(),
            }),
            FrameKind::Error => Ok(Self::Error {
                id: r.u32()?,
                message: r.json()?,
            }),
            FrameKind::OkSplit => Ok(Self::OkSplit {
                id: r.u32()?,
                split: r.json()?,
            }),
            FrameKind::ChJson => Ok(Self::ChJson {
                channel: r.u32()?,
                index: r.u32()?,
                payload: r.json()?,
            }),
            FrameKind::ChRaw => Ok(Self::ChRaw {
                channel: r.u32()?,
                index: r.u32()?,
                bytes: r.rest().to_vec(),
            }),
            FrameKind::ChEnd => {
                let channel = r.u32()?;
                let index = r.u32()?;
                r.end()?;
                Ok(Self::ChEnd { channel, index })
            }
            FrameKind::Event => {
                let handler = r.u32()?;
                let EventBody { event, id, payload } = r.json()?;
                Ok(Self::Event {
                    handler,
                    event,
                    id,
                    payload,
                })
            }
            FrameKind::Call | FrameKind::CallRaw => Err(FrameError::UnknownKind {
                direction: Direction::DesktopToPhone,
                tag: kind.tag(),
            }),
        }
    }

    /// Writes one frame, refused past the link's declared `max_frame`.
    pub fn encode_within(&self, max_frame: usize) -> Result<Vec<u8>, FrameError> {
        let w = Writer::new(self.kind(), max_frame);
        match self {
            Self::OkJson { id, value } => w.u32(*id).json(value)?.finish(),
            Self::OkRaw { id, bytes } => w.u32(*id).bytes(bytes).finish(),
            Self::Error { id, message } => w.u32(*id).json(message)?.finish(),
            Self::OkSplit { id, split } => w.u32(*id).json(split)?.finish(),
            Self::ChJson {
                channel,
                index,
                payload,
            } => w.u32(*channel).u32(*index).json(payload)?.finish(),
            Self::ChRaw {
                channel,
                index,
                bytes,
            } => w.u32(*channel).u32(*index).bytes(bytes).finish(),
            Self::ChEnd { channel, index } => w.u32(*channel).u32(*index).finish(),
            Self::Event {
                handler,
                event,
                id,
                payload,
            } => w
                .u32(*handler)
                .json(&EventBodyRef {
                    event,
                    id: *id,
                    payload,
                })?
                .finish(),
        }
    }
}

/// An answer frame's one-byte tag and four-byte call id: the head the settings check sizes reply
/// parts against, read from there so the two cannot disagree.
pub(super) const ANSWER_HEAD: usize = hylla_settings::ANSWER_HEAD_BYTES as usize;

/// The most raw bytes one `OK_RAW` answer carries on a link whose frames are
/// at most `max_frame` bytes.
pub(super) fn max_raw_reply(max_frame: usize) -> usize {
    max_frame.saturating_sub(ANSWER_HEAD)
}

fn within_limit(kind: FrameKind, len: usize, limit: usize) -> Result<(), FrameError> {
    if len > limit {
        return Err(FrameError::Oversized { kind, len, limit });
    }
    Ok(())
}

/// The frame bound this build ships (`seed/phone_link.json`), for tests that
/// speak frames outside a served link.
#[cfg(test)]
pub(crate) fn shipped_max_frame() -> usize {
    let shipped = hylla_settings::shipped_phone_link().expect("the shipped phone link parses");
    usize::try_from(shipped.tuning.max_frame_bytes).expect("the shipped bound fits")
}

#[cfg(test)]
impl PhoneFrame {
    /// [`Self::decode_within`] at the shipped bound.
    pub fn decode(frame: &[u8]) -> Result<Self, FrameError> {
        Self::decode_within(frame, shipped_max_frame())
    }

    /// [`Self::encode_within`] at the shipped bound.
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        self.encode_within(shipped_max_frame())
    }
}

#[cfg(test)]
impl DesktopFrame {
    /// [`Self::decode_within`] at the shipped bound.
    pub fn decode(frame: &[u8]) -> Result<Self, FrameError> {
        Self::decode_within(frame, shipped_max_frame())
    }

    /// [`Self::encode_within`] at the shipped bound.
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        self.encode_within(shipped_max_frame())
    }
}

fn parse<T: DeserializeOwned>(kind: FrameKind, body: &[u8]) -> Result<T, FrameError> {
    serde_json::from_slice(body).map_err(|source| FrameError::Json { kind, source })
}

struct Reader<'a> {
    kind: FrameKind,
    frame: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn open(direction: Direction, frame: &'a [u8], limit: usize) -> Result<Self, FrameError> {
        let Some(&tag) = frame.first() else {
            return Err(FrameError::Empty { direction });
        };
        let kind =
            FrameKind::of(direction, tag).ok_or(FrameError::UnknownKind { direction, tag })?;
        within_limit(kind, frame.len(), limit)?;
        Ok(Self {
            kind,
            frame,
            pos: 1,
        })
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], FrameError> {
        let end = self.pos + n;
        let Some(bytes) = self.frame.get(self.pos..end) else {
            return Err(FrameError::Truncated {
                kind: self.kind,
                needed: end,
                available: self.frame.len(),
            });
        };
        self.pos = end;
        Ok(bytes)
    }

    fn u16(&mut self) -> Result<u16, FrameError> {
        let mut be = [0; 2];
        be.copy_from_slice(self.take(2)?);
        Ok(u16::from_be_bytes(be))
    }

    fn u32(&mut self) -> Result<u32, FrameError> {
        let mut be = [0; 4];
        be.copy_from_slice(self.take(4)?);
        Ok(u32::from_be_bytes(be))
    }

    fn rest(self) -> &'a [u8] {
        &self.frame[self.pos..]
    }

    /// An absent body is a cut frame, not a malformed document.
    fn json<T: DeserializeOwned>(self) -> Result<T, FrameError> {
        let kind = self.kind;
        if self.pos == self.frame.len() {
            return Err(FrameError::Truncated {
                kind,
                needed: self.pos + 1,
                available: self.frame.len(),
            });
        }
        parse(kind, self.rest())
    }

    fn end(self) -> Result<(), FrameError> {
        let extra = self.frame.len() - self.pos;
        if extra > 0 {
            return Err(FrameError::Trailing {
                kind: self.kind,
                extra,
            });
        }
        Ok(())
    }
}

struct Writer {
    kind: FrameKind,
    buf: Vec<u8>,
    limit: usize,
}

impl Writer {
    fn new(kind: FrameKind, limit: usize) -> Self {
        Self {
            kind,
            buf: vec![kind.tag()],
            limit,
        }
    }

    fn u32(mut self, n: u32) -> Self {
        self.buf.extend_from_slice(&n.to_be_bytes());
        self
    }

    fn json<T: Serialize>(mut self, value: &T) -> Result<Self, FrameError> {
        let kind = self.kind;
        serde_json::to_writer(&mut self.buf, value)
            .map_err(|source| FrameError::Json { kind, source })?;
        Ok(self)
    }

    fn bytes(mut self, bytes: &[u8]) -> Self {
        self.buf.extend_from_slice(bytes);
        self
    }

    fn finish(self) -> Result<Vec<u8>, FrameError> {
        within_limit(self.kind, self.buf.len(), self.limit)?;
        Ok(self.buf)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    const VECTORS: &str = include_str!("../../../../../src/lib/remote/rpc-vectors.json");

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Vectors {
        /// The phone's codec reads its bound from here, so it must be this crate's.
        max_frame_bytes: usize,
        accepted: Vec<Accepted>,
        refused: Vec<Refused>,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Accepted {
        name: String,
        direction: String,
        hex: String,
        frame: Golden,
    }

    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Refused {
        name: String,
        direction: String,
        hex: String,
        kind: Option<String>,
        reason: String,
    }

    #[derive(Deserialize)]
    #[serde(tag = "kind")]
    enum Golden {
        #[serde(rename = "CALL")]
        Call {
            id: u32,
            cmd: String,
            args: Map<String, Value>,
        },
        #[serde(rename = "CALL_RAW")]
        CallRaw {
            id: u32,
            cmd: String,
            headers: Map<String, Value>,
            body_hex: String,
        },
        #[serde(rename = "OK_JSON")]
        OkJson { id: u32, value: Value },
        #[serde(rename = "OK_RAW")]
        OkRaw { id: u32, bytes_hex: String },
        #[serde(rename = "ERR")]
        Error { id: u32, message: String },
        #[serde(rename = "OK_SPLIT")]
        OkSplit { id: u32, split: Split },
        #[serde(rename = "CH_JSON")]
        ChJson {
            channel: u32,
            index: u32,
            payload: Value,
        },
        #[serde(rename = "CH_RAW")]
        ChRaw {
            channel: u32,
            index: u32,
            bytes_hex: String,
        },
        #[serde(rename = "CH_END")]
        ChEnd { channel: u32, index: u32 },
        #[serde(rename = "EVENT")]
        Event {
            handler: u32,
            event: String,
            id: u32,
            payload: Value,
        },
    }

    #[derive(Debug, PartialEq)]
    enum Frame {
        Phone(PhoneFrame),
        Desktop(DesktopFrame),
    }

    impl Frame {
        fn kind(&self) -> FrameKind {
            match self {
                Self::Phone(f) => f.kind(),
                Self::Desktop(f) => f.kind(),
            }
        }

        fn encode(&self) -> Result<Vec<u8>, FrameError> {
            match self {
                Self::Phone(f) => f.encode(),
                Self::Desktop(f) => f.encode(),
            }
        }
    }

    fn unhex(s: &str) -> Vec<u8> {
        assert!(s.len().is_multiple_of(2), "odd hex length: {s}");
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).expect("hex digit"))
            .collect()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn decode(direction: &str, bytes: &[u8]) -> Result<Frame, FrameError> {
        match direction {
            "phone" => PhoneFrame::decode(bytes).map(Frame::Phone),
            "desktop" => DesktopFrame::decode(bytes).map(Frame::Desktop),
            other => panic!("unknown direction {other}"),
        }
    }

    fn reason(e: &FrameError) -> &'static str {
        match e {
            FrameError::Empty { .. } => "empty",
            FrameError::UnknownKind { .. } => "unknown_kind",
            FrameError::Truncated { .. } => "truncated",
            FrameError::Trailing { .. } => "trailing",
            FrameError::Json { .. } => "json",
            FrameError::HeaderTooLong { .. } => "header_too_long",
            FrameError::Oversized { .. } => "oversized",
        }
    }

    fn expected(golden: Golden) -> Frame {
        match golden {
            Golden::Call { id, cmd, args } => Frame::Phone(PhoneFrame::Call { id, cmd, args }),
            Golden::CallRaw {
                id,
                cmd,
                headers,
                body_hex,
            } => Frame::Phone(PhoneFrame::CallRaw {
                id,
                cmd,
                headers: headers
                    .into_iter()
                    .map(|(k, v)| (k, v.as_str().expect("string header").to_owned()))
                    .collect(),
                body: unhex(&body_hex),
            }),
            Golden::OkJson { id, value } => Frame::Desktop(DesktopFrame::OkJson { id, value }),
            Golden::OkRaw { id, bytes_hex } => Frame::Desktop(DesktopFrame::OkRaw {
                id,
                bytes: unhex(&bytes_hex),
            }),
            Golden::Error { id, message } => Frame::Desktop(DesktopFrame::Error { id, message }),
            Golden::OkSplit { id, split } => Frame::Desktop(DesktopFrame::OkSplit { id, split }),
            Golden::ChJson {
                channel,
                index,
                payload,
            } => Frame::Desktop(DesktopFrame::ChJson {
                channel,
                index,
                payload,
            }),
            Golden::ChRaw {
                channel,
                index,
                bytes_hex,
            } => Frame::Desktop(DesktopFrame::ChRaw {
                channel,
                index,
                bytes: unhex(&bytes_hex),
            }),
            Golden::ChEnd { channel, index } => {
                Frame::Desktop(DesktopFrame::ChEnd { channel, index })
            }
            Golden::Event {
                handler,
                event,
                id,
                payload,
            } => Frame::Desktop(DesktopFrame::Event {
                handler,
                event,
                id,
                payload,
            }),
        }
    }

    /// Where the frame's body starts: every shorter prefix lacks a field.
    fn body_start(kind: FrameKind, bytes: &[u8]) -> usize {
        match kind {
            FrameKind::Call
            | FrameKind::OkJson
            | FrameKind::OkRaw
            | FrameKind::Error
            | FrameKind::OkSplit
            | FrameKind::Event => 5,
            FrameKind::ChJson | FrameKind::ChRaw | FrameKind::ChEnd => 9,
            FrameKind::CallRaw => 7 + usize::from(u16::from_be_bytes([bytes[5], bytes[6]])),
        }
    }

    /// A raw body cut short is still a whole, shorter body.
    fn every_prefix_is_cut(kind: FrameKind) -> bool {
        matches!(
            kind,
            FrameKind::Call
                | FrameKind::OkJson
                | FrameKind::Error
                | FrameKind::OkSplit
                | FrameKind::ChJson
                | FrameKind::ChEnd
                | FrameKind::Event
        )
    }

    #[test]
    fn every_frame_matches_the_golden_vectors_and_a_truncated_frame_is_refused() {
        let vectors: Vectors = serde_json::from_str(VECTORS).expect("rpc-vectors.json parses");
        let mut failures = Vec::new();
        let mut covered = BTreeSet::new();
        let max_frame = shipped_max_frame();
        if vectors.max_frame_bytes != max_frame {
            failures.push(format!(
                "max_frame_bytes {} != the shipped tuning.max_frame_bytes {max_frame}",
                vectors.max_frame_bytes
            ));
        }

        for vector in vectors.accepted {
            let bytes = unhex(&vector.hex);
            let want = expected(vector.frame);
            let kind = want.kind();
            covered.insert(kind.name());
            if bytes.first() != Some(&kind.tag()) {
                failures.push(format!("{}: tag is not {kind}'s", vector.name));
            }
            match decode(&vector.direction, &bytes) {
                Ok(got) if got == want => {}
                other => failures.push(format!("{}: decoded {other:?}", vector.name)),
            }
            match want.encode() {
                Ok(got) if got == bytes => {}
                Ok(got) => failures.push(format!("{}: encoded {}", vector.name, hex(&got))),
                Err(e) => failures.push(format!("{}: encode refused: {e}", vector.name)),
            }
            let start = body_start(kind, &bytes);
            for cut in 1..bytes.len() {
                if cut >= start && !every_prefix_is_cut(kind) {
                    continue;
                }
                match decode(&vector.direction, &bytes[..cut]) {
                    Err(e) if e.kind() == Some(kind) && e.to_string().contains(kind.name()) => {
                        if cut < start && reason(&e) != "truncated" {
                            failures.push(format!("{}[..{cut}]: {e}", vector.name));
                        }
                    }
                    other => failures.push(format!("{}[..{cut}]: {other:?}", vector.name)),
                }
            }
        }

        for vector in vectors.refused {
            match decode(&vector.direction, &unhex(&vector.hex)) {
                Err(e)
                    if reason(&e) == vector.reason
                        && e.kind().map(FrameKind::name) == vector.kind.as_deref()
                        && vector
                            .kind
                            .as_deref()
                            .is_none_or(|name| e.to_string().contains(name)) => {}
                other => failures.push(format!(
                    "{}: want {:?}/{}, got {other:?}",
                    vector.name, vector.kind, vector.reason
                )),
            }
        }

        let fits = DesktopFrame::OkRaw {
            id: 1,
            bytes: vec![0; max_raw_reply(max_frame)],
        }
        .encode();
        let over = DesktopFrame::OkRaw {
            id: 1,
            bytes: vec![0; max_raw_reply(max_frame) + 1],
        };
        let mut over_wire = vec![0; max_frame + 1];
        over_wire[0] = FrameKind::OkRaw.tag();
        let long_head = PhoneFrame::CallRaw {
            id: 1,
            cmd: "x".repeat(usize::from(u16::MAX)),
            headers: Vec::new(),
            body: Vec::new(),
        };
        let bounds = (
            fits.as_ref().map(Vec::len).ok(),
            over.encode().map_err(|e| reason(&e)).err(),
            DesktopFrame::decode(&over_wire)
                .map_err(|e| (reason(&e), e.kind()))
                .err(),
            long_head.encode().map_err(|e| reason(&e)).err(),
        );
        if bounds
            != (
                Some(max_frame),
                Some("oversized"),
                Some(("oversized", Some(FrameKind::OkRaw))),
                Some("header_too_long"),
            )
        {
            failures.push(format!("size bounds: {bounds:?}"));
        }

        let all: BTreeSet<_> = [
            FrameKind::Call,
            FrameKind::CallRaw,
            FrameKind::OkJson,
            FrameKind::OkRaw,
            FrameKind::Error,
            FrameKind::OkSplit,
            FrameKind::ChJson,
            FrameKind::ChRaw,
            FrameKind::ChEnd,
            FrameKind::Event,
        ]
        .into_iter()
        .map(FrameKind::name)
        .collect();
        if covered != all {
            failures.push(format!("vectors cover {covered:?}, kinds are {all:?}"));
        }

        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    /// The bound is the one declared, not one compiled in: a link declaring a
    /// smaller frame refuses what the shipped bound would take, both ways.
    #[test]
    fn a_declared_frame_bound_is_the_one_both_directions_honour() {
        let declared = 4096;
        let at = |n| DesktopFrame::OkRaw {
            id: 1,
            bytes: vec![7; n],
        };
        let fits = at(max_raw_reply(declared)).encode_within(declared);
        let over = at(max_raw_reply(declared) + 1);
        let wire = over.encode().expect("the shipped bound takes it");
        assert_eq!(
            (
                fits.map(|b| b.len()).ok(),
                over.encode_within(declared).map_err(|e| reason(&e)).err(),
                DesktopFrame::decode_within(&wire, declared)
                    .map_err(|e| reason(&e))
                    .err(),
                DesktopFrame::decode_within(&wire, declared + 1).is_ok(),
            ),
            (Some(declared), Some("oversized"), Some("oversized"), true)
        );
    }
}
