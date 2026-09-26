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

/// The newest output, byte for byte, up to a byte bound. Not synchronised:
/// every holder wraps it in the lock that orders its publishes against its
/// snapshots.
pub struct ReplayRing {
    bytes: VecDeque<u8>,
    cap: usize,
    truncated: bool,
}

/// Longest line-start search at the front of a truncated replay. A cut lands
/// mid-line; skipping to the next line feed drops at most this much, one
/// ordinary terminal line with its colour codes, never a large share of the
/// ring however long the cut line runs.
const LINE_START_WINDOW: usize = 1024;

/// A UTF-8 character carries at most three continuation bytes.
const UTF8_CONTINUATION_MAX: usize = 3;

impl ReplayRing {
    pub fn new(cap: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            cap,
            truncated: false,
        }
    }

    /// Afterwards the ring holds exactly the newest `min(written, cap)` bytes.
    pub fn push(&mut self, chunk: &[u8]) {
        if self.bytes.len() + chunk.len() > self.cap {
            self.truncated = true;
        }
        if chunk.len() >= self.cap {
            self.bytes.clear();
            self.bytes.extend(&chunk[chunk.len() - self.cap..]);
            return;
        }
        let excess = (self.bytes.len() + chunk.len()).saturating_sub(self.cap);
        self.bytes.drain(..excess);
        self.bytes.extend(chunk);
    }

    /// A truncated replay opens at [`clean_start`]; an untruncated one is
    /// everything written, as written.
    pub fn snapshot(&self) -> Replay {
        let (front, back) = self.bytes.as_slices();
        let mut bytes = Vec::with_capacity(self.bytes.len());
        bytes.extend_from_slice(front);
        bytes.extend_from_slice(back);
        if self.truncated {
            let start = clean_start(&bytes);
            bytes.drain(..start);
        }
        Replay {
            bytes,
            truncated: self.truncated,
        }
    }
}

/// Where a replay cut at an arbitrary byte begins. First choice: just past a
/// line feed within the first `min(LINE_START_WINDOW, len / 16)` bytes, so it
/// opens on a line start and drops at most 1/16 of what is kept even in a
/// small ring. Else the first UTF-8 lead byte within reach, so no character is
/// split. Else the raw start. The window is shorter than `kept`, so a replay
/// of written bytes is never empty.
fn clean_start(kept: &[u8]) -> usize {
    let window = LINE_START_WINDOW.min(kept.len() / 16);
    if let Some(lf) = kept[..window].iter().position(|&b| b == b'\n') {
        return lf + 1;
    }
    let continuation = |b: u8| b & 0xC0 == 0x80;
    kept.iter()
        .take(UTF8_CONTINUATION_MAX + 1)
        .position(|&b| !continuation(b))
        .unwrap_or(0)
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
        ring.replay.push(&chunk);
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

    fn pushed(cap: usize, chunks: &[&[u8]]) -> Replay {
        let mut ring = ReplayRing::new(cap);
        for chunk in chunks {
            ring.push(chunk);
        }
        ring.snapshot()
    }

    #[test]
    fn ring_burst_then_prompt_keeps_the_prompt_and_the_bursts_newest_bytes() {
        let cap = 16 * 1024;
        let line = b"\x1b[31mred\x1b[0m line \xc3\xa9\n";
        let big = burst(4 * 1024 * 1024, line);
        let prompt = b"\x1b[1;32muser@host\x1b[0m:\x1b[34m~/src\x1b[0m$ ";
        let got = pushed(cap, &[&big, prompt]);
        let written = [&big[..], &prompt[..]].concat();
        assert!(got.truncated);
        assert!(written.ends_with(&got.bytes));
        assert!(got.bytes.len() <= cap && cap - got.bytes.len() < line.len());
        assert!(got.bytes.starts_with(b"\x1b[31mred"), "cut at a line start");
    }

    #[test]
    fn ring_full_plus_one_byte_drops_only_the_oldest_byte() {
        let got = pushed(16, &[b"0123456789abcdef", b"!"]);
        assert_eq!(
            (got.bytes.as_slice(), got.truncated),
            (&b"123456789abcdef!"[..], true)
        );
    }

    #[test]
    fn ring_exact_capacity_push_into_an_empty_ring_is_whole_and_not_truncated() {
        // Opens on a line feed a truncated replay would skip.
        let chunk = [&b"\n"[..], &b"line\n".repeat(8)].concat();
        let got = pushed(chunk.len(), &[&chunk]);
        assert_eq!((got.bytes.as_slice(), got.truncated), (&chunk[..], false));
    }

    #[test]
    fn ring_line_longer_than_the_ring_ending_in_a_line_feed_is_not_replayed_empty() {
        for cap in [16, 64, 16 * 1024] {
            let line = [vec![b'x'; 3 * cap], vec![b'\n']].concat();
            let got = pushed(cap, &[&line]);
            assert!(got.truncated);
            assert_eq!(got.bytes, line[line.len() - cap..], "cap {cap}");
        }
    }

    #[test]
    fn ring_long_line_then_prompt_keeps_nearly_the_whole_ring() {
        let cap = 16 * 1024;
        let got = pushed(cap, &[&vec![b'x'; 100_000], b"\n$ "]);
        assert!(got.truncated);
        assert_eq!(got.bytes.len(), cap);
        assert!(got.bytes.ends_with(b"x\n$ "));
    }

    #[test]
    fn ring_holds_exactly_the_newest_bytes_after_any_push_sequence() {
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = move |bound: usize| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % bound
        };
        for cap in [1, 7, 64, 4096] {
            let mut ring = ReplayRing::new(cap);
            let mut written = Vec::new();
            for step in 0..400 {
                let len = next(cap * 3 + 2);
                let chunk: Vec<u8> = (0..len).map(|_| next(256) as u8).collect();
                ring.push(&chunk);
                written.extend_from_slice(&chunk);
                let keep = written.len().min(cap);
                assert_eq!(ring.bytes.len(), keep, "cap {cap} step {step}");
                assert!(
                    ring.bytes.iter().eq(written[written.len() - keep..].iter()),
                    "cap {cap} step {step}"
                );
                assert_eq!(ring.truncated, written.len() > cap, "cap {cap} step {step}");
                let replay = ring.snapshot();
                assert!(replay.bytes.len() <= cap);
                assert_eq!(replay.bytes.is_empty(), written.is_empty());
                if !replay.truncated {
                    assert_eq!(replay.bytes, written, "cap {cap} step {step}");
                }
            }
        }
    }

    #[test]
    fn ring_tail_without_a_line_feed_never_splits_a_character() {
        let mut ring = ReplayRing::new(5);
        // "éééé" is 8 bytes; the last 5 start mid-character.
        ring.push("éééé".as_bytes());
        let got = ring.snapshot();
        assert_eq!(
            (got.bytes.as_slice(), got.truncated),
            ("éé".as_bytes(), true)
        );
    }

    #[test]
    fn ring_tail_of_bare_continuation_bytes_is_still_kept() {
        let mut ring = ReplayRing::new(3);
        ring.push(&[0x80u8; 10]);
        assert_eq!(ring.snapshot().bytes, vec![0x80; 3]);
        // No character is that long, so the search stops rather than skip it.
        let got = pushed(8, &[&[0x80u8; 20], b"ab"]);
        assert_eq!(got.bytes, [&[0x80u8; 6][..], b"ab"].concat());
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
