//! Keystroke-timing protection, modelled on OpenSSH 9.5's `ObscureKeystrokeTiming`
//! (release notes: "sending interactive traffic at fixed intervals (default: every 20ms) ... It
//! also sends fake "chaff" keystrokes for a random interval after the last real keystroke").
//! Song, Wagner and Tian (USENIX Security 2001) showed per-keystroke packet timing leaks what is
//! typed, and padding alone cannot hide WHEN a record left.
//!
//! Sans-IO: every call takes `now`, so a test drives a virtual clock and the socket adapters
//! supply the real one. The phone's [`InputPacer`] lets a small frame out only on a tick, one
//! fixed-size record per tick, real or chaff, for a random tail after the last real record. The
//! desktop's [`EchoPacer`] holds output to the same tick while the phone is in a burst, because
//! a shell's echo would otherwise replay the keystroke rhythm the phone just hid.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use crate::record::{Fragment, RECORD_HEADER_LEN, RecordBuckets, RecordCodec, RecordError};

/// The desktop's declared pacing, carried to the phone in ADMIT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeystrokePolicy {
    tick_ms: u64,
    tail_min_ms: u64,
    tail_max_ms: u64,
    record: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PolicyError {
    #[error("keystroke tick must be at least 1 ms")]
    ZeroTick,
    #[error("keystroke chaff tail minimum {min_ms} ms exceeds its maximum {max_ms} ms")]
    TailInverted { min_ms: u64, max_ms: u64 },
    #[error("keystroke record size {record} is not a declared record bucket")]
    NotABucket { record: usize },
}

impl KeystrokePolicy {
    /// `record` is the one plaintext size every paced record is padded to, so it must be a
    /// declared bucket: the receiver refuses any other length.
    pub fn from_millis(
        tick_ms: u64,
        tail_min_ms: u64,
        tail_max_ms: u64,
        record: usize,
        buckets: &RecordBuckets,
    ) -> Result<Self, PolicyError> {
        if tick_ms == 0 {
            return Err(PolicyError::ZeroTick);
        }
        if tail_min_ms > tail_max_ms {
            return Err(PolicyError::TailInverted {
                min_ms: tail_min_ms,
                max_ms: tail_max_ms,
            });
        }
        if !buckets.sizes().contains(&record) {
            return Err(PolicyError::NotABucket { record });
        }
        Ok(Self {
            tick_ms,
            tail_min_ms,
            tail_max_ms,
            record,
        })
    }

    pub fn tick(&self) -> Duration {
        Duration::from_millis(self.tick_ms)
    }

    pub fn tick_ms(&self) -> u64 {
        self.tick_ms
    }

    pub fn tail_min_ms(&self) -> u64 {
        self.tail_min_ms
    }

    pub fn tail_max_ms(&self) -> u64 {
        self.tail_max_ms
    }

    /// Plaintext size of every paced record.
    pub fn record(&self) -> usize {
        self.record
    }

    /// Frame bytes one paced record carries. A larger frame is bulk and is not paced.
    pub fn record_body(&self) -> usize {
        self.record - RECORD_HEADER_LEN
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PacingError {
    #[error("no OS randomness for the keystroke chaff tail")]
    NoRandomness,
    #[error("paced record failed")]
    Record(#[source] RecordError),
}

/// Draws the chaff tail. Production uses [`OsTail`]; a test supplies a fixed sequence.
pub trait TailSource: Send {
    fn tail(&mut self, policy: &KeystrokePolicy) -> Result<Duration, PacingError>;
}

/// Uniform over the declared range, from snow's OS randomness, so no second RNG is linked.
pub struct OsTail(Box<dyn snow::types::Random>);

impl OsTail {
    pub fn new() -> Result<Self, PacingError> {
        use snow::resolvers::CryptoResolver;
        snow::resolvers::DefaultResolver
            .resolve_rng()
            .map(Self)
            .ok_or(PacingError::NoRandomness)
    }
}

impl std::fmt::Debug for OsTail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OsTail")
    }
}

impl TailSource for OsTail {
    fn tail(&mut self, policy: &KeystrokePolicy) -> Result<Duration, PacingError> {
        let mut bytes = [0u8; 8];
        self.0
            .try_fill_bytes(&mut bytes)
            .map_err(|_| PacingError::NoRandomness)?;
        // A 64-bit draw over a span of milliseconds: the modulo bias is below 2^-40.
        let span = policy.tail_max_ms - policy.tail_min_ms;
        let offset = match span.checked_add(1) {
            Some(n) => u64::from_be_bytes(bytes) % n,
            None => u64::from_be_bytes(bytes),
        };
        Ok(Duration::from_millis(policy.tail_min_ms + offset))
    }
}

/// Phone side. While a burst runs, exactly one `policy.record()`-byte record leaves per tick:
/// the next fragment of a queued frame, or chaff. The burst starts on the first small frame,
/// whose first record leaves at once, and ends one chaff tail after the last real record with
/// an unflagged chaff record that tells the desktop to stop pacing its echo.
pub struct InputPacer {
    policy: KeystrokePolicy,
    tail: Box<dyn TailSource>,
    queue: VecDeque<Vec<u8>>,
    /// Bytes of the front frame already sent.
    sent: usize,
    /// `Some` while a burst runs.
    next_tick: Option<Instant>,
    chaff_until: Instant,
}

impl std::fmt::Debug for InputPacer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InputPacer")
            .field("policy", &self.policy)
            .field("queued", &self.queue.len())
            .field("next_tick", &self.next_tick)
            .finish_non_exhaustive()
    }
}

impl InputPacer {
    pub fn new(policy: KeystrokePolicy, tail: Box<dyn TailSource>) -> Self {
        Self {
            policy,
            tail,
            queue: VecDeque::new(),
            sent: 0,
            next_tick: None,
            chaff_until: Instant::now(),
        }
    }

    pub fn policy(&self) -> &KeystrokePolicy {
        &self.policy
    }

    /// Small enough to ride one paced record; anything larger is bulk.
    pub fn paces(&self, frame: &[u8]) -> bool {
        frame.len() <= self.policy.record_body()
    }

    /// Queues a frame [`Self::paces`] accepted; a burst not yet running starts with its first
    /// tick due `now`.
    pub fn enqueue(&mut self, frame: Vec<u8>, now: Instant) {
        self.queue.push_back(frame);
        self.next_tick.get_or_insert(now);
    }

    /// When the next record is due, while a burst runs.
    pub fn deadline(&self) -> Option<Instant> {
        self.next_tick
    }

    /// Whether frames still wait for a tick.
    pub fn has_queued(&self) -> bool {
        !self.queue.is_empty()
    }

    /// The record due at `now`, if one is.
    pub fn on_tick(
        &mut self,
        now: Instant,
        codec: &mut RecordCodec,
    ) -> Result<Option<Vec<u8>>, PacingError> {
        let Some(due) = self.next_tick.filter(|&due| due <= now) else {
            return Ok(None);
        };
        // A late caller skips the missed ticks rather than bursting to catch up, so records
        // stay on the grid the burst started.
        let tick = self.policy.tick();
        let mut next = due + tick;
        while next <= now {
            next += tick;
        }
        if self.has_queued() {
            let record = self.seal_next_fragment(codec)?;
            self.chaff_until = due + self.tail.tail(&self.policy)?;
            self.next_tick = Some(next);
            return Ok(Some(record));
        }
        if due < self.chaff_until {
            self.next_tick = Some(next);
            return self.seal_next_fragment(codec).map(Some);
        }
        self.next_tick = None;
        codec
            .seal_fixed(None, self.policy.record, false)
            .map(Some)
            .map_err(PacingError::Record)
    }

    /// Every queued fragment sealed at once, in order, for when a bulk frame or a close must
    /// follow them. The burst keeps running.
    pub fn drain(&mut self, codec: &mut RecordCodec) -> Result<Vec<Vec<u8>>, PacingError> {
        let mut records = Vec::new();
        while self.has_queued() {
            records.push(self.seal_next_fragment(codec)?);
        }
        Ok(records)
    }

    fn seal_next_fragment(&mut self, codec: &mut RecordCodec) -> Result<Vec<u8>, PacingError> {
        let Some(front) = self.queue.front() else {
            return codec
                .seal_fixed(None, self.policy.record, true)
                .map_err(PacingError::Record);
        };
        let end = front.len().min(self.sent + self.policy.record_body());
        let last = end == front.len();
        let record = codec
            .seal_fixed(
                Some(Fragment {
                    body: &front[self.sent..end],
                    last,
                }),
                self.policy.record,
                true,
            )
            .map_err(PacingError::Record)?;
        if last {
            self.queue.pop_front();
            self.sent = 0;
        } else {
            self.sent = end;
        }
        Ok(record)
    }
}

/// Desktop side. While the phone's records carry the burst flag, output leaves only on a tick
/// of a grid anchored where the burst was first seen; otherwise it leaves at once.
#[derive(Debug)]
pub struct EchoPacer {
    tick: Duration,
    anchor: Option<Instant>,
}

impl EchoPacer {
    pub fn new(policy: &KeystrokePolicy) -> Self {
        Self {
            tick: policy.tick(),
            anchor: None,
        }
    }

    /// After every record opened: `peer_in_burst` is the codec's view of the phone.
    pub fn observe(&mut self, peer_in_burst: bool, now: Instant) {
        if !peer_in_burst {
            self.anchor = None;
        } else if self.anchor.is_none() {
            self.anchor = Some(now);
        }
    }

    /// The earliest instant output ready at `now` may leave: `now` outside a burst, else the
    /// first grid tick at or after it, so the added delay is under one tick.
    pub fn release_at(&self, now: Instant) -> Instant {
        let Some(anchor) = self.anchor else {
            return now;
        };
        let tick = self.tick.as_nanos();
        let ticks = now
            .saturating_duration_since(anchor)
            .as_nanos()
            .div_ceil(tick);
        let offset = ticks.saturating_mul(tick);
        // A burst long enough to overflow u64 nanoseconds (584 years) releases at once.
        u64::try_from(offset)
            .map(|nanos| anchor + Duration::from_nanos(nanos))
            .unwrap_or(now)
    }
}
