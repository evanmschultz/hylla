//! Second consumer of a session's filtered output, beside the desktop
//! Channel: a bounded replay ring plus a broadcast, so a remote viewer can
//! attach at any moment without a second PTY reader.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use hylla_config::{Cascade, ConfigError};
use hylla_sessions::modes::Modes;
use hylla_sessions::ring::{behind, Ring as KeptOutput, SizeAt};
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
    /// The size each part of `bytes` was drawn at, `at` counted in `bytes`.
    /// A shell draws a wrapped line for the width it has, and a part read at
    /// another width can erase rows it drew. Empty when no size is known.
    pub sizes: Vec<SizeAt>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Delivery {
    Output(Arc<[u8]>),
    /// The subscriber fell behind; discard what it rendered and replay this.
    Resync(Replay),
}

/// The newest output, byte for byte, up to a byte bound: the session daemon's
/// own ring, cut for a viewer. Not synchronised: every holder wraps it in the
/// lock that orders its publishes against its snapshots.
pub struct ReplayRing(KeptOutput);

/// Longest line-start search at the front of a truncated replay. A cut lands
/// mid-line; skipping to the next line feed drops at most this much, one
/// ordinary terminal line with its colour codes, never a large share of the
/// ring however long the cut line runs.
const LINE_START_WINDOW: usize = 1024;

/// A UTF-8 character carries at most three continuation bytes.
const UTF8_CONTINUATION_MAX: usize = 3;

impl ReplayRing {
    pub fn new(cap: usize) -> Self {
        Self(KeptOutput::new(cap))
    }

    /// Afterwards the ring holds exactly the newest `min(written, cap)` bytes.
    pub fn push(&mut self, chunk: &[u8]) {
        self.0.push(chunk);
    }

    /// Starts from a replay another holder kept. A replay that holder had
    /// already cut stays marked cut, so the next snapshot opens at a clean
    /// start and says older output is gone; the modes its header names are
    /// read like any other bytes, so they come through however this ring
    /// cuts them again.
    pub fn seed(&mut self, replay: &[u8], truncated: bool, sizes: &[SizeAt]) {
        let mut done = 0;
        for size in sizes {
            let at = usize::try_from(size.at)
                .unwrap_or(usize::MAX)
                .clamp(done, replay.len());
            self.0.push(&replay[done..at]);
            done = at;
            self.0.resized(size.cols, size.rows);
        }
        self.0.push(&replay[done..]);
        if truncated {
            self.0.mark_truncated();
        }
    }

    /// The terminal is `cols` x `rows` from the next byte pushed on.
    pub fn resized(&mut self, cols: u16, rows: u16) {
        self.0.resized(cols, rows);
    }

    /// An untruncated replay is everything written, as written. A truncated
    /// one opens at [`clean_start`], after the modes in force there and any
    /// sequence the cut left open, so a viewer reading it from a reset
    /// terminal scrolls and types as the session does.
    pub fn snapshot(&self) -> Replay {
        let (front, back) = self.0.as_slices();
        let mut kept = Vec::with_capacity(front.len() + back.len());
        kept.extend_from_slice(front);
        kept.extend_from_slice(back);
        if !self.0.truncated() {
            return Replay {
                bytes: kept,
                truncated: false,
                sizes: self.0.sizes_from(self.0.start()),
            };
        }
        let start = clean_start(&kept);
        let mut modes = self.0.front().clone();
        modes.feed(&kept[..start]);
        let mut bytes = modes.header();
        let sizes = behind(
            self.0.sizes_from(self.0.start() + start as u64),
            bytes.len(),
        );
        bytes.extend_from_slice(&kept[start..]);
        Replay {
            bytes,
            truncated: true,
            sizes,
        }
    }
}

impl Replay {
    /// A cut replay of a full-screen program shows only the program's newest
    /// changes to its screen, not the screen itself.
    pub fn cut_on_alternate_screen(&self) -> bool {
        if !self.truncated {
            return false;
        }
        let mut modes = Modes::default();
        modes.feed(&self.bytes);
        modes.alternate_screen()
    }

    /// Whether a viewer of this replay is missing output it could scroll back
    /// to: older output was dropped, and nothing kept here erased the screen
    /// and its history afterwards. Once both are erased, as `clear` and a
    /// full-screen redraw do, nothing older is on the computer either, so a
    /// viewer told otherwise is told something false.
    pub fn history_cut(&self) -> bool {
        self.truncated && !erases_everything_before(&self.bytes)
    }
}

const ESC: u8 = 0x1b;

/// Whether `bytes` leave the normal screen and its history holding only what
/// `bytes` themselves wrote: a full reset; a history erase while the screen
/// holds only what came after a screen erase; or a screen erase while the
/// history is erased and nothing has scrolled into it since. Erases on the
/// alternate screen leave the normal one alone, so they do not count.
fn erases_everything_before(bytes: &[u8]) -> bool {
    let mut alternate = false;
    let mut screen_fresh = false;
    let mut history_empty = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != ESC {
            // Anything written can scroll a line of the screen into history.
            if !alternate {
                history_empty = false;
            }
            i += 1;
            continue;
        }
        match bytes.get(i + 1) {
            Some(b'c') => return true,
            Some(b'[') => {
                let params = i + 2;
                let Some(len) = bytes[params..]
                    .iter()
                    .position(|b| (0x40..=0x7e).contains(b))
                else {
                    return false;
                };
                let end = params + len;
                match (&bytes[params..end], bytes[end]) {
                    ([b'?', modes @ ..], last @ (b'h' | b'l')) => {
                        let switches = modes
                            .split(|&b| b == b';')
                            .any(|m| matches!(m, b"1049" | b"1047" | b"47"));
                        if switches {
                            alternate = last == b'h';
                        }
                    }
                    (b"2", b'J') if !alternate => {
                        if history_empty {
                            return true;
                        }
                        screen_fresh = true;
                    }
                    (b"3", b'J') if !alternate => {
                        if screen_fresh {
                            return true;
                        }
                        history_empty = true;
                    }
                    _ => {}
                }
                i = end + 1;
            }
            _ => i += 2,
        }
    }
    false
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
    ring_bytes: usize,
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
            ring_bytes: limits.ring_bytes,
        }
    }

    /// The declared replay size: every ring that feeds this one must keep at
    /// least this much, or the smaller one decides what a viewer gets.
    pub fn ring_bytes(&self) -> usize {
        self.ring_bytes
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

    /// Fills the ring from a replay before any viewer can attach; nothing is
    /// broadcast, since nobody has seen the bytes live.
    pub fn seed(&self, replay: &[u8], truncated: bool, sizes: &[SizeAt]) {
        lock(&self.ring).replay.seed(replay, truncated, sizes);
    }

    /// The terminal is `cols` x `rows` from the next byte published on.
    pub fn resized(&self, cols: u16, rows: u16) {
        lock(&self.ring).replay.resized(cols, rows);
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

/// The replay the doc comments promise, derived from every byte written and
/// never from the ring's state or constants, so a drifted constant disagrees.
#[cfg(test)]
pub(crate) mod model {
    use super::Replay;
    use hylla_sessions::modes::{Modes, HEADER_MAX};

    /// A truncated replay opens with the modes everything before its start
    /// left in force, read from that whole prefix at once.
    pub(crate) fn replay(written: &[u8], cap: usize) -> Replay {
        let kept = &written[written.len().saturating_sub(cap)..];
        if written.len() <= cap {
            return Replay {
                bytes: kept.to_vec(),
                truncated: false,
                sizes: Vec::new(),
            };
        }
        let line_window = std::cmp::min(1024, kept.len() / 16);
        let start = match (0..line_window).find(|&i| kept[i] == b'\n') {
            Some(lf) => lf + 1,
            None => (0..4)
                .take_while(|&i| i < kept.len())
                .find(|&i| !(0x80..=0xBF).contains(&kept[i]))
                .unwrap_or(0),
        };
        let mut modes = Modes::default();
        modes.feed(&written[..written.len() - kept.len() + start]);
        Replay {
            bytes: [modes.header(), kept[start..].to_vec()].concat(),
            truncated: true,
            sizes: Vec::new(),
        }
    }

    /// Stated bounds any replay must meet, independent of the exact start:
    /// a header of at most [`HEADER_MAX`] bytes, then the newest output.
    pub(crate) fn assert_bounds(got: &Replay, written: &[u8], cap: usize, at: &str) {
        let kept = written.len().min(cap);
        assert_eq!(got.bytes.is_empty(), written.is_empty(), "{at}: emptiness");
        assert!(got.bytes.len() <= cap + HEADER_MAX, "{at}: over cap");
        // The shortest header that leaves a suffix: a sequence the cut left
        // open ends the header with bytes the output also holds.
        let header = (0..=HEADER_MAX.min(got.bytes.len()))
            .find(|&h| written.ends_with(&got.bytes[h..]))
            .unwrap_or_else(|| panic!("{at}: no header then a suffix"));
        let dropped = kept.saturating_sub(got.bytes.len() - header);
        let allowed = (kept / 16).clamp(3, 1024);
        assert!(dropped <= allowed, "{at}: dropped {dropped} > {allowed}");
    }

    /// SplitMix64: fixed seed, identical sequence on every run.
    pub(crate) struct Seeded(u64);

    impl Seeded {
        pub(crate) fn new(seed: u64) -> Self {
            Self(seed)
        }

        pub(crate) fn below(&mut self, bound: usize) -> usize {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) % bound as u64) as usize
        }

        /// Chunk lengths that sit on the ring's edges as often as between them.
        pub(crate) fn chunk_len(&mut self, cap: usize) -> usize {
            match self.below(8) {
                0 => 0,
                1 => 1,
                2 => cap - 1,
                3 => cap,
                4 => cap + 1,
                _ => self.below(3 * cap + 1),
            }
        }

        /// Bytes weighted toward what moves the start: line feeds (one in
        /// `lf_one_in`, none when 0), UTF-8 lead and continuation bytes, ESC.
        pub(crate) fn bytes(&mut self, len: usize, lf_one_in: usize) -> Vec<u8> {
            (0..len)
                .map(|_| {
                    if lf_one_in != 0 && self.below(lf_one_in) == 0 {
                        return b'\n';
                    }
                    match self.below(5) {
                        0 => 0x80 + self.below(0x40) as u8,
                        1 => 0xC2 + self.below(0x33) as u8,
                        2 => 0x1B,
                        _ => b'a' + self.below(26) as u8,
                    }
                })
                .collect()
        }
    }

    /// Line-feed densities from dense text to one line longer than the window.
    pub(crate) const LF_DENSITIES: [usize; 5] = [0, 8, 64, 1500, 6000];
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_config::Layer;
    use hylla_sessions::modes::HEADER_MAX;

    const MIB: usize = 1024 * 1024;

    /// Every ring size class: tiny, the `len / 16` range, the 16 KiB floor
    /// where both terms meet, the 1 KiB range above 32 KiB, and the default.
    const MODEL_CAPS: [usize; 20] = [
        1,
        2,
        3,
        4,
        5,
        15,
        16,
        17,
        31,
        32,
        33,
        64,
        1023,
        1024,
        16 * 1024,
        16 * 1024 + 1,
        17 * 1024,
        32 * 1024,
        64 * 1024,
        MIB,
    ];

    fn pushes_for(cap: usize) -> usize {
        match cap {
            c if c >= MIB => 6,
            c if c >= 16 * 1024 => 14,
            _ => 40,
        }
    }

    #[test]
    fn ring_and_fanout_replays_match_the_model_after_every_push() {
        let rt = runtime();
        let mut rng = model::Seeded::new(0x5EED_0001);
        for cap in MODEL_CAPS {
            for lf in model::LF_DENSITIES {
                let mut ring = ReplayRing::new(cap);
                // One slot: two publishes lag the subscriber into a resync.
                let fanout = Fanout::new(limits(cap, 1));
                let (_, mut sub) = fanout.attach();
                let mut unread = 0;
                let mut written = Vec::new();
                for step in 0..pushes_for(cap) {
                    let len = rng.chunk_len(cap);
                    let chunk = rng.bytes(len, lf);
                    ring.push(&chunk);
                    fanout.publish(&chunk);
                    unread += usize::from(!chunk.is_empty());
                    written.extend_from_slice(&chunk);
                    let at = format!("cap {cap} lf 1/{lf} step {step}");
                    let want = model::replay(&written, cap);
                    let got = ring.snapshot();
                    model::assert_bounds(&got, &written, cap, &at);
                    assert_eq!(got, want, "ring {at}");
                    assert_eq!(fanout.attach().0, want, "fanout attach {at}");
                    if unread >= 2 {
                        let resync = rt.block_on(sub.recv());
                        assert_eq!(resync, Some(Delivery::Resync(want)), "lag {at}");
                        unread = 0;
                    }
                }
            }
        }
    }

    fn both_replays(cap: usize, written: &[u8]) -> (Replay, Replay) {
        let mut ring = ReplayRing::new(cap);
        ring.push(written);
        let fanout = Fanout::new(limits(cap, 8));
        fanout.publish(written);
        (ring.snapshot(), fanout.attach().0)
    }

    /// `written` overflows `cap` by a few bytes so the kept tail is `body`.
    fn tail_with_lf_at(cap: usize, lf: usize) -> (Vec<u8>, Vec<u8>) {
        let mut body = vec![b'x'; cap];
        body[lf] = b'\n';
        ([&b"older"[..], &body].concat(), body)
    }

    #[test]
    fn large_rings_look_for_a_line_start_in_the_first_kib_only() {
        for cap in [32 * 1024, 64 * 1024, MIB] {
            let (written, body) = tail_with_lf_at(cap, 1023);
            let taken = model::replay(&written, cap);
            assert_eq!(taken.bytes, body[1024..], "cap {cap}: lf at 1023 taken");
            assert_eq!(both_replays(cap, &written), (taken.clone(), taken));

            let (written, body) = tail_with_lf_at(cap, 1024);
            let ignored = model::replay(&written, cap);
            assert_eq!(ignored.bytes, body, "cap {cap}: lf at 1024 ignored");
            assert_eq!(both_replays(cap, &written), (ignored.clone(), ignored));
        }
    }

    #[test]
    fn small_rings_look_for_a_line_start_in_the_first_sixteenth_only() {
        for cap in [64, 320, 4096] {
            let edge = cap / 16;
            let (written, body) = tail_with_lf_at(cap, edge - 1);
            let taken = model::replay(&written, cap);
            assert_eq!(taken.bytes, body[edge..], "cap {cap}: lf at {}", edge - 1);
            assert_eq!(both_replays(cap, &written), (taken.clone(), taken));

            let (written, body) = tail_with_lf_at(cap, edge);
            let ignored = model::replay(&written, cap);
            assert_eq!(ignored.bytes, body, "cap {cap}: lf at {edge}");
            assert_eq!(both_replays(cap, &written), (ignored.clone(), ignored));
        }
    }

    #[test]
    fn a_four_byte_character_cut_at_every_offset_replays_valid_utf8() {
        let caps = (16..=80).chain((0..4).map(|k| 32 * 1024 + k));
        for cap in caps {
            let written = "\u{1F600}".repeat(cap / 4 + 2).into_bytes();
            let (ring, fanout) = both_replays(cap, &written);
            assert!(
                std::str::from_utf8(&ring.bytes).is_ok(),
                "cap {cap}: split character"
            );
            model::assert_bounds(&ring, &written, cap, &format!("cap {cap}"));
            assert_eq!(ring, model::replay(&written, cap), "cap {cap}");
            assert_eq!(fanout, ring, "cap {cap}");
        }
    }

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
                truncated: false,
                sizes: Vec::new(),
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
                truncated: true,
                sizes: Vec::new(),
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

    /// What Claude Code switches on as it starts in fullscreen mode.
    const FULLSCREEN_START: &[u8] =
        b"\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?2004h\x1b[?1004h\x1b[?25l";
    /// The same modes as a reset viewer must read them, in the header's order.
    const FULLSCREEN_HEADER: &[u8] =
        b"\x1b[?1049h\x1b[?1002h\x1b[?1006h\x1b[?1004h\x1b[?2004h\x1b[?25l";

    fn modes_after(bytes: &[u8]) -> Vec<u8> {
        let mut modes = Modes::default();
        modes.feed(bytes);
        modes.header()
    }

    /// The phone's cut replay of a fullscreen program: the switches that put
    /// the terminal in the alternate screen with the mouse on are long gone
    /// from the ring, and without them a drag scrolled only what the phone saw.
    #[test]
    fn a_cut_replay_opens_in_the_modes_its_lost_start_switched_on() {
        let cap = 16 * 1024;
        let body = burst(4 * cap, b"\x1b[2K\x1b[38;5;245mhistory line\x1b[0m\r\n");
        let written = [&b"$ claude\r\n"[..], FULLSCREEN_START, &body].concat();
        let fanout = Fanout::new(limits(cap, 8));
        for chunk in [&b"$ claude\r\n"[..], FULLSCREEN_START, &body] {
            fanout.publish(chunk);
        }
        let replays = [
            (
                "ring",
                pushed(cap, &[b"$ claude\r\n", FULLSCREEN_START, &body]),
            ),
            ("fanout", fanout.attach().0),
        ];
        for (name, replay) in replays {
            let body = &replay.bytes[FULLSCREEN_HEADER.len().min(replay.bytes.len())..];
            assert_eq!(
                (
                    replay.truncated,
                    replay.bytes.starts_with(FULLSCREEN_HEADER),
                    written.ends_with(body),
                    modes_after(&replay.bytes),
                ),
                (true, true, true, modes_after(&written)),
                "{name}: {:?}",
                String::from_utf8_lossy(&replay.bytes[..64.min(replay.bytes.len())]),
            );
        }
    }

    /// Only a cut replay that leaves the viewer on the alternate screen is
    /// missing the program's screen: a whole replay drew it, and a shell's
    /// cut replay is its own newest lines.
    #[test]
    fn only_a_cut_replay_of_a_full_screen_program_needs_a_repaint() {
        let cut = |bytes: &[u8]| {
            Replay {
                bytes: bytes.to_vec(),
                truncated: true,
                sizes: Vec::new(),
            }
            .cut_on_alternate_screen()
        };
        let whole = Replay {
            bytes: FULLSCREEN_START.to_vec(),
            truncated: false,
            sizes: Vec::new(),
        };
        assert_eq!(
            (
                cut(FULLSCREEN_START),
                whole.cut_on_alternate_screen(),
                cut(b"$ ls\r\n"),
                cut(&[FULLSCREEN_START, b"\x1b[?1049l$ "].concat()),
            ),
            (true, false, false, false)
        );
    }

    /// A ring started from another holder's cut replay, as the desktop's
    /// rings start from the daemon's: whether that replay's header is cut
    /// off again, skipped to a line start, or kept, the modes come through.
    #[test]
    fn a_ring_seeded_from_a_cut_replay_keeps_its_modes_however_it_is_cut_again() {
        let tail = burst(8 * 1024, b"line\r\n");
        let from_daemon = [FULLSCREEN_HEADER, &tail].concat();
        for cap in [4 * 1024, from_daemon.len(), 64 * 1024] {
            let mut ring = ReplayRing::new(cap);
            ring.seed(&from_daemon, true, &[]);
            let replay = ring.snapshot();
            assert_eq!(
                (replay.truncated, modes_after(&replay.bytes)),
                (true, FULLSCREEN_HEADER.to_vec()),
                "cap {cap}"
            );
        }
    }

    fn size(at: u64, cols: u16) -> SizeAt {
        SizeAt { at, cols, rows: 24 }
    }

    /// The bytes after each size, before and after a cut: a part read at
    /// another size than it was drawn at loses the rows a shell wrapped.
    fn parts(replay: &Replay) -> Vec<(u16, Vec<u8>)> {
        let ends = replay.sizes.iter().skip(1).map(|s| s.at as usize);
        replay
            .sizes
            .iter()
            .zip(ends.chain([replay.bytes.len()]))
            .map(|(s, end)| (s.cols, replay.bytes[s.at as usize..end].to_vec()))
            .collect()
    }

    /// A ring started from the daemon's replay keeps the sizes it was drawn
    /// at, adds the sizes the app sets, and counts them past the header a cut
    /// opens with.
    #[test]
    fn a_seeded_ring_replays_each_part_at_the_size_it_was_drawn_at() {
        let mut ring = ReplayRing::new(64);
        ring.seed(
            b"narrow-part|wide-part|",
            false,
            &[size(0, 30), size(12, 90)],
        );
        ring.resized(50, 24);
        ring.push(b"middle|");
        assert_eq!(
            parts(&ring.snapshot()),
            [
                (30, b"narrow-part|".to_vec()),
                (90, b"wide-part|".to_vec()),
                (50, b"middle|".to_vec())
            ]
        );

        // The cut drops exactly the mode switch, which the header then puts
        // back in front of the narrow part.
        let mut cut = ReplayRing::new(32);
        cut.seed(b"\x1b[?2004h-narrow\n", false, &[size(0, 30)]);
        cut.resized(90, 24);
        cut.push(b"wide-part-wide-part-wid\n");
        let replay = cut.snapshot();
        assert!(replay.truncated);
        assert_eq!(
            parts(&replay),
            [
                (30, b"\x1b[?2004h-narrow\n".to_vec()),
                (90, b"wide-part-wide-part-wid\n".to_vec())
            ]
        );
    }

    /// Mode switches on and off at every distance from the cut, in random
    /// chunks: a viewer reading the replay from a reset terminal ends in the
    /// modes the session is in, and the bytes after the header are the
    /// session's own newest ones.
    #[test]
    fn every_replay_leaves_a_reset_viewer_in_the_sessions_modes() {
        const PIECES: [&[u8]; 10] = [
            FULLSCREEN_START,
            b"\x1b[?1049l\x1b[?1002l",
            b"\x1b[?1000h",
            b"\x1b[?1006l\x1b[?25h",
            b"\x1b[?1h\x1b[?2004l",
            b"\x1bc",
            b"\x1b[!p",
            b"plain text\r\n",
            b"\x1b[?1049;1003;1016h",
            b"\x1b[?47h",
        ];
        let mut rng = model::Seeded::new(0x5EED_0488);
        for cap in [64, 1024, 16 * 1024] {
            let mut ring = ReplayRing::new(cap);
            let fanout = Fanout::new(limits(cap, 64));
            let mut written = Vec::new();
            for step in 0..300 {
                let mut chunk = Vec::new();
                for _ in 0..rng.below(6) {
                    chunk.extend_from_slice(PIECES[rng.below(PIECES.len())]);
                    let filler = rng.below(cap / 2 + 1);
                    chunk.extend(rng.bytes(filler, 32));
                }
                // Cut anywhere, mid-sequence included.
                let at = rng.below(chunk.len() + 1);
                for part in [&chunk[..at], &chunk[at..]] {
                    ring.push(part);
                    fanout.publish(part);
                }
                written.extend_from_slice(&chunk);
                let want = modes_after(&written);
                for (name, got) in [("ring", ring.snapshot()), ("fanout", fanout.attach().0)] {
                    let at = format!("cap {cap} step {step} {name}");
                    if !got.truncated {
                        assert_eq!(got.bytes, written, "{at}: whole, as written");
                    }
                    let header = (0..=HEADER_MAX.min(got.bytes.len()))
                        .find(|&h| written.ends_with(&got.bytes[h..]));
                    assert!(
                        got.bytes.len() <= cap + HEADER_MAX && header.is_some(),
                        "{at}: not a header of at most {HEADER_MAX} bytes and then the newest output"
                    );
                    assert_eq!(modes_after(&got.bytes), want, "{at}");
                }
            }
        }
    }

    /// A cut replay says older output is on the computer only while some is:
    /// once the screen and its history were both erased after the cut, as
    /// `clear` and Claude Code's full redraws do, nothing older is anywhere.
    #[test]
    fn a_cut_says_history_is_missing_only_until_the_screen_and_history_are_erased() {
        let cap = 16 * 1024;
        let old = burst(4 * cap, b"old line\r\n");
        let after: &[u8] = b"new line\r\n$ ";
        let cut = |tail: &[&[u8]]| {
            let replay = pushed(cap, &[&old, &tail.concat()]);
            (replay.truncated, replay.history_cut())
        };
        let cases = [
            ("no erase", cut(&[after]), (true, true)),
            (
                "clear: home, screen, history",
                cut(&[b"\x1b[H\x1b[2J\x1b[3J", after]),
                (true, false),
            ),
            (
                "history, home, screen",
                cut(&[b"\x1b[3J\x1b[H\x1b[2J", after]),
                (true, false),
            ),
            ("full reset", cut(&[b"\x1bc", after]), (true, false)),
            (
                "screen, then lines, then history: the screen held only new lines",
                cut(&[b"\x1b[2J", b"shown\r\n", b"\x1b[3J", after]),
                (true, false),
            ),
            (
                "history only: the screen still holds old lines",
                cut(&[b"\x1b[3J", after]),
                (true, true),
            ),
            (
                "screen only: the history still holds old lines",
                cut(&[b"\x1b[2J", after]),
                (true, true),
            ),
            (
                "history, then lines that scroll old ones into it, then screen",
                cut(&[b"\x1b[3J", b"pushed\r\n", b"\x1b[2J", after]),
                (true, true),
            ),
            (
                "erased on the alternate screen: the shell's history is untouched",
                cut(&[b"\x1b[?1049h\x1b[H\x1b[2J\x1b[3J", after, b"\x1b[?1049l"]),
                (true, true),
            ),
            (
                "erased after leaving the alternate screen",
                cut(&[
                    b"\x1b[?1049h",
                    after,
                    b"\x1b[?1049l\x1b[H\x1b[2J\x1b[3J",
                    after,
                ]),
                (true, false),
            ),
            (
                "whole",
                {
                    let whole = pushed(cap, &[after]);
                    (whole.truncated, whole.history_cut())
                },
                (false, false),
            ),
        ];
        for (name, got, want) in cases {
            assert_eq!(got, want, "{name}");
        }
    }

    /// The modes header a cut replay opens with is read too: a replay cut
    /// while a full-screen program ran opens on the alternate screen, so an
    /// erase there leaves the shell's own history missing.
    #[test]
    fn a_cut_replay_opening_on_the_alternate_screen_keeps_the_shells_history_missing() {
        let cap = 16 * 1024;
        let body = burst(4 * cap, b"\x1b[2Kframe\r\n");
        let replay = pushed(
            cap,
            &[
                FULLSCREEN_START,
                &body,
                b"\x1b[H\x1b[2J\x1b[3J",
                b"frame\r\n",
            ],
        );
        assert_eq!(
            (
                replay.bytes.starts_with(FULLSCREEN_HEADER),
                replay.history_cut()
            ),
            (true, true)
        );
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
                let (front, back) = ring.0.as_slices();
                assert_eq!(front.len() + back.len(), keep, "cap {cap} step {step}");
                assert!(
                    front
                        .iter()
                        .chain(back)
                        .eq(written[written.len() - keep..].iter()),
                    "cap {cap} step {step}"
                );
                assert_eq!(
                    ring.0.truncated(),
                    written.len() > cap,
                    "cap {cap} step {step}"
                );
                let replay = ring.snapshot();
                assert!(replay.bytes.len() <= cap + HEADER_MAX);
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
