//! Second consumer of a session's filtered output, beside the desktop
//! Channel: a bounded replay ring plus a broadcast, so a remote viewer can
//! attach at any moment without a second PTY reader.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use hylla_config::{Cascade, ConfigError};
use tokio::sync::broadcast::{self, error::RecvError};

/// Replay ring bound in bytes; absent = no fanout for new sessions.
pub const RING_BYTES_KEY: &str = "remote_terminal.replay_ring_bytes";
/// Chunks a subscriber may fall behind before it is resynced from the ring.
pub const BROADCAST_CHUNKS_KEY: &str = "remote_terminal.broadcast_chunks";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FanoutLimits {
    pub ring_bytes: usize,
    pub broadcast_chunks: usize,
}

#[derive(Debug)]
pub enum FanoutConfigError {
    Config(ConfigError),
    /// One bound without the other would leave the missing one compiled in.
    Partial {
        declared: &'static str,
        missing: &'static str,
    },
    Zero {
        key: &'static str,
    },
}

impl fmt::Display for FanoutConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(e) => write!(f, "terminal fanout declaration unreadable: {e}"),
            Self::Partial { declared, missing } => {
                write!(f, "{declared} is declared but {missing} is not")
            }
            Self::Zero { key } => write!(f, "{key} = 0; it must be at least 1"),
        }
    }
}

impl std::error::Error for FanoutConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Config(e) => Some(e),
            Self::Partial { .. } | Self::Zero { .. } => None,
        }
    }
}

impl FanoutLimits {
    /// `Ok(None)` when neither bound is declared.
    pub fn declared(cascade: &Cascade) -> Result<Option<Self>, FanoutConfigError> {
        let read = |key: &'static str| {
            let value = cascade
                .resolve_optional::<usize>(key)
                .map_err(FanoutConfigError::Config)?
                .map(|r| r.value);
            match value {
                // tokio's broadcast::channel panics on 0, and a 0-byte ring
                // would replay nothing while claiming a replay.
                Some(0) => Err(FanoutConfigError::Zero { key }),
                other => Ok(other),
            }
        };
        match (read(RING_BYTES_KEY)?, read(BROADCAST_CHUNKS_KEY)?) {
            (None, None) => Ok(None),
            (Some(ring_bytes), Some(broadcast_chunks)) => Ok(Some(Self {
                ring_bytes,
                broadcast_chunks,
            })),
            (Some(_), None) => Err(FanoutConfigError::Partial {
                declared: RING_BYTES_KEY,
                missing: BROADCAST_CHUNKS_KEY,
            }),
            (None, Some(_)) => Err(FanoutConfigError::Partial {
                declared: BROADCAST_CHUNKS_KEY,
                missing: RING_BYTES_KEY,
            }),
        }
    }
}

/// Bytes a viewer must render from a reset terminal before any live chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replay {
    pub bytes: Vec<u8>,
    /// The ring evicted output, so `bytes` is not the session's whole history.
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    Output(Arc<[u8]>),
    /// The subscriber fell behind; discard what it rendered and replay this.
    Resync(Replay),
}

/// The most recent output up to a byte bound. Not synchronised: every holder
/// wraps it in the lock that orders its publishes against its snapshots.
pub struct ReplayRing {
    chunks: VecDeque<Arc<[u8]>>,
    bytes: usize,
    cap: usize,
    truncated: bool,
}

impl ReplayRing {
    pub fn new(cap: usize) -> Self {
        Self {
            chunks: VecDeque::new(),
            bytes: 0,
            cap,
            truncated: false,
        }
    }

    /// Evicts whole chunks, since slicing one could split an escape sequence.
    /// A chunk larger than the ring is the exception: its newest `cap` bytes
    /// are kept, cut at [`tail_start`], so output written is never lost whole.
    pub fn push(&mut self, chunk: Arc<[u8]>) {
        if chunk.len() > self.cap {
            let cut = chunk.len() - self.cap;
            let tail: Arc<[u8]> = Arc::from(&chunk[tail_start(&chunk, cut)..]);
            self.chunks.clear();
            self.bytes = tail.len();
            self.chunks.push_back(tail);
            self.truncated = true;
            return;
        }
        self.bytes += chunk.len();
        self.chunks.push_back(chunk);
        while self.bytes > self.cap {
            let Some(old) = self.chunks.pop_front() else {
                break;
            };
            self.bytes -= old.len();
            self.truncated = true;
        }
    }

    pub fn snapshot(&self) -> Replay {
        let mut bytes = Vec::with_capacity(self.bytes);
        for chunk in &self.chunks {
            bytes.extend_from_slice(chunk);
        }
        Replay {
            bytes,
            truncated: self.truncated,
        }
    }
}

/// Where a kept tail begins, at or after `cut`. First choice: just past the
/// first line feed, so the replay opens on a line start rather than inside an
/// escape sequence or a half-drawn line. With no line feed that leaves bytes,
/// the first byte that is not a UTF-8 continuation, so no character is split.
/// With neither, `cut` itself: the tail is never empty.
fn tail_start(chunk: &[u8], cut: usize) -> usize {
    let tail = &chunk[cut..];
    if let Some(lf) = tail.iter().position(|&b| b == b'\n') {
        if lf + 1 < tail.len() {
            return cut + lf + 1;
        }
    }
    let continuation = |b: u8| b & 0xC0 == 0x80;
    match tail.iter().position(|&b| !continuation(b)) {
        Some(i) => cut + i,
        None => cut,
    }
}

struct Ring {
    replay: ReplayRing,
    tx: broadcast::Sender<Arc<[u8]>>,
}

impl Ring {
    // Snapshot and subscribe under the caller's lock: a concurrent publish
    // lands wholly in the snapshot or wholly in the receiver.
    fn attach(&self) -> (Replay, broadcast::Receiver<Arc<[u8]>>) {
        (self.replay.snapshot(), self.tx.subscribe())
    }
}

pub struct Fanout {
    ring: Arc<Mutex<Ring>>,
}

// A panic elsewhere must not take terminal output down with it; the ring's
// fields are only mutated in short sections that cannot panic midway.
fn lock(ring: &Mutex<Ring>) -> MutexGuard<'_, Ring> {
    ring.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Fanout {
    pub fn new(limits: FanoutLimits) -> Self {
        let (tx, _) = broadcast::channel(limits.broadcast_chunks);
        Self {
            ring: Arc::new(Mutex::new(Ring {
                replay: ReplayRing::new(limits.ring_bytes),
                tx,
            })),
        }
    }

    /// Never blocks on a subscriber: broadcast::Sender::send is synchronous
    /// and overwrites the oldest slot instead of waiting.
    pub fn publish(&self, chunk: &[u8]) {
        if chunk.is_empty() {
            return;
        }
        let chunk: Arc<[u8]> = Arc::from(chunk);
        let mut ring = lock(&self.ring);
        ring.replay.push(chunk.clone());
        // Err only means nobody is attached; the ring already holds the bytes.
        let _ = ring.tx.send(chunk);
    }

    pub fn attach(&self) -> (Replay, Subscriber) {
        let (replay, rx) = lock(&self.ring).attach();
        let subscriber = Subscriber {
            ring: Arc::downgrade(&self.ring),
            rx,
        };
        (replay, subscriber)
    }
}

/// Holds no strong reference, so a live viewer never keeps a dead session's
/// channel open.
pub struct Subscriber {
    ring: Weak<Mutex<Ring>>,
    rx: broadcast::Receiver<Arc<[u8]>>,
}

impl Subscriber {
    /// `None` once the session's fanout is gone.
    pub async fn recv(&mut self) -> Option<Delivery> {
        match self.rx.recv().await {
            Ok(chunk) => Some(Delivery::Output(chunk)),
            Err(RecvError::Closed) => None,
            Err(RecvError::Lagged(skipped)) => {
                log::debug!("terminal fanout subscriber lagged {skipped} chunks; resyncing");
                let ring = self.ring.upgrade()?;
                let (replay, rx) = lock(&ring).attach();
                self.rx = rx;
                Some(Delivery::Resync(replay))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_config::Layer;

    fn limits(ring_bytes: usize, broadcast_chunks: usize) -> FanoutLimits {
        FanoutLimits {
            ring_bytes,
            broadcast_chunks,
        }
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime")
    }

    fn cascade(pairs: &[(&str, &str)]) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())),
        ));
        cascade
    }

    #[test]
    fn fanout_attach_between_publishes_splits_replay_and_live() {
        let fanout = Fanout::new(limits(1024, 8));
        fanout.publish(b"first");
        let (replay, mut sub) = fanout.attach();
        fanout.publish(b"second");
        assert_eq!(
            replay,
            Replay {
                bytes: b"first".to_vec(),
                truncated: false
            }
        );
        let next = runtime().block_on(sub.recv());
        assert_eq!(next, Some(Delivery::Output(Arc::from(&b"second"[..]))));
    }

    #[test]
    fn fanout_ring_bound_marks_replay_truncated() {
        let fanout = Fanout::new(limits(64, 8));
        for i in 0..10u8 {
            fanout.publish(&[i; 16]);
        }
        let (replay, _sub) = fanout.attach();
        let tail: Vec<u8> = (6..10u8).flat_map(|i| [i; 16]).collect();
        assert_eq!(
            replay,
            Replay {
                bytes: tail,
                truncated: true
            }
        );
    }

    /// One flush can carry up to the pending cap; `line` repeats past it.
    fn burst(total: usize, line: &[u8]) -> Vec<u8> {
        line.iter().copied().cycle().take(total).collect()
    }

    #[test]
    fn fanout_burst_larger_than_the_ring_keeps_its_newest_bytes_from_a_line_start() {
        let cap = 16 * 1024;
        let fanout = Fanout::new(limits(cap, 8));
        fanout.publish(b"older");
        let line = b"\x1b[31mred\x1b[0m line \xc3\xa9\n";
        let big = burst(4 * 1024 * 1024, line);
        fanout.publish(&big);
        let (replay, _sub) = fanout.attach();
        assert!(replay.truncated);
        assert!(!replay.bytes.is_empty() && replay.bytes.len() <= cap);
        assert!(big.ends_with(&replay.bytes));
        assert!(
            replay.bytes.starts_with(b"\x1b[31mred"),
            "cut at a line start"
        );
        assert!(
            cap - replay.bytes.len() < line.len(),
            "at most one line lost"
        );
    }

    #[test]
    fn ring_tail_without_a_line_feed_never_splits_a_character() {
        let mut ring = ReplayRing::new(5);
        // "éééé" is 8 bytes; the last 5 start mid-character.
        ring.push(Arc::from("éééé".as_bytes()));
        let got = ring.snapshot();
        assert_eq!(
            (got.bytes.as_slice(), got.truncated),
            ("éé".as_bytes(), true)
        );
    }

    #[test]
    fn ring_tail_of_bare_continuation_bytes_is_still_kept() {
        let mut ring = ReplayRing::new(3);
        ring.push(Arc::from(&[0x80u8; 10][..]));
        assert_eq!(ring.snapshot().bytes, vec![0x80; 3]);
    }

    #[test]
    fn fanout_subscriber_ends_when_fanout_drops() {
        let fanout = Fanout::new(limits(64, 2));
        let (_, mut sub) = fanout.attach();
        for i in 0..5u8 {
            fanout.publish(&[i]);
        }
        drop(fanout);
        assert_eq!(runtime().block_on(sub.recv()), None);
    }

    #[test]
    fn fanout_limits_are_declared_together_or_not_at_all() {
        assert_eq!(FanoutLimits::declared(&cascade(&[])).unwrap(), None);
        let both = cascade(&[
            ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "4096"),
            ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "16"),
        ]);
        assert_eq!(
            FanoutLimits::declared(&both).unwrap(),
            Some(limits(4096, 16))
        );
        let partial = cascade(&[("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "4096")]);
        assert!(matches!(
            FanoutLimits::declared(&partial),
            Err(FanoutConfigError::Partial {
                missing: BROADCAST_CHUNKS_KEY,
                ..
            })
        ));
        let zero = cascade(&[
            ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "4096"),
            ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "0"),
        ]);
        assert!(matches!(
            FanoutLimits::declared(&zero),
            Err(FanoutConfigError::Zero {
                key: BROADCAST_CHUNKS_KEY
            })
        ));
        let negative = cascade(&[
            ("HYLLA_REMOTE_TERMINAL__REPLAY_RING_BYTES", "-1"),
            ("HYLLA_REMOTE_TERMINAL__BROADCAST_CHUNKS", "16"),
        ]);
        assert!(matches!(
            FanoutLimits::declared(&negative),
            Err(FanoutConfigError::Config(_))
        ));
    }
}
