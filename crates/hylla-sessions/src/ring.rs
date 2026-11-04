//! The newest output of a session, up to a byte bound, for the next client
//! to attach.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::modes::Modes;

/// The terminal's size from byte `at` of some output on, until the next one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SizeAt {
    pub at: u64,
    pub cols: u16,
    pub rows: u16,
}

pub struct Ring {
    bytes: VecDeque<u8>,
    cap: usize,
    truncated: bool,
    /// Every byte ever pushed, so a client can name where it left off.
    written: u64,
    /// The modes in force where the kept bytes begin: every dropped byte is
    /// read on its way out.
    front: Modes,
    /// Each size the terminal took, `at` counted in `written`. The first is
    /// the size where the kept bytes begin, even when it was taken earlier.
    sizes: VecDeque<SizeAt>,
}

impl Ring {
    pub fn new(cap: usize) -> Self {
        Self::restore(cap, false, 0, Vec::new(), Modes::default())
    }

    /// A ring another daemon kept, exactly as it was.
    pub fn restore(
        cap: usize,
        truncated: bool,
        written: u64,
        bytes: Vec<u8>,
        front: Modes,
    ) -> Self {
        Self {
            bytes: bytes.into(),
            cap,
            truncated,
            written,
            front,
            sizes: VecDeque::new(),
        }
    }

    /// Afterwards the ring holds exactly the newest `min(written, cap)` bytes.
    pub fn push(&mut self, chunk: &[u8]) {
        self.written += chunk.len() as u64;
        if self.bytes.len() + chunk.len() > self.cap {
            self.truncated = true;
        }
        if chunk.len() >= self.cap {
            let (gone, kept) = chunk.split_at(chunk.len() - self.cap);
            let all = self.bytes.len();
            self.front.evict(&mut self.bytes, all);
            self.front.feed(gone);
            self.bytes.extend(kept);
        } else {
            let excess = (self.bytes.len() + chunk.len()).saturating_sub(self.cap);
            self.front.evict(&mut self.bytes, excess);
            self.bytes.extend(chunk);
        }
        let start = self.start();
        while self.sizes.get(1).is_some_and(|next| next.at <= start) {
            self.sizes.pop_front();
        }
    }

    /// The terminal is `cols` x `rows` from the next byte pushed on.
    pub fn resized(&mut self, cols: u16, rows: u16) {
        let at = self.written;
        if self
            .sizes
            .back()
            .is_some_and(|s| (s.cols, s.rows) == (cols, rows))
        {
            return;
        }
        // A size no byte was drawn at says nothing about the replay.
        if self.sizes.back().is_some_and(|s| s.at == at) {
            self.sizes.pop_back();
        }
        if self
            .sizes
            .back()
            .is_some_and(|s| (s.cols, s.rows) == (cols, rows))
        {
            return;
        }
        self.sizes.push_back(SizeAt { at, cols, rows });
    }

    /// The sizes another daemon kept, `at` counted in `written` as here.
    pub fn restore_sizes(&mut self, sizes: Vec<SizeAt>) {
        self.sizes = sizes.into();
    }

    /// Every size kept, `at` counted in `written`, for a handover.
    pub fn sizes(&self) -> Vec<SizeAt> {
        self.sizes.iter().copied().collect()
    }

    /// The size each part of the output from offset `from` on was drawn at,
    /// `at` counted from `from`: the first is the size at `from` itself.
    /// Empty when no size was ever recorded.
    pub fn sizes_from(&self, from: u64) -> Vec<SizeAt> {
        let mut out = Vec::new();
        for s in &self.sizes {
            let at = s.at.saturating_sub(from);
            if at == 0 {
                out.clear();
            }
            out.push(SizeAt { at, ..*s });
        }
        out
    }

    /// The offset of the first kept byte.
    pub fn start(&self) -> u64 {
        self.written - self.bytes.len() as u64
    }

    /// Marks output as lost before this ring's first byte: a ring started from
    /// a replay that was itself cut.
    pub fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    /// Borrowed rather than copied: a ring may be far larger than one frame,
    /// and the replay goes out in chunks straight from here.
    pub fn contents(&mut self) -> &[u8] {
        self.bytes.make_contiguous()
    }

    /// The kept bytes in order, as two runs, for a holder that may not move
    /// them.
    pub fn as_slices(&self) -> (&[u8], &[u8]) {
        self.bytes.as_slices()
    }

    /// Everything from offset `from` on, when the ring still holds all of
    /// it; `None` when some of it was dropped or `from` is past the end.
    pub fn since(&mut self, from: u64) -> Option<&[u8]> {
        let start = self.written - self.bytes.len() as u64;
        if from < start || from > self.written {
            return None;
        }
        let skip = usize::try_from(from - start).ok()?;
        Some(&self.contents()[skip..])
    }

    /// The modes in force where [`Ring::contents`] begins. A client reading
    /// the contents from a reset terminal reads [`Modes::header`] first.
    pub fn front(&self) -> &Modes {
        &self.front
    }

    /// True once any byte has been dropped to stay within the bound.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// The bound the session was opened with.
    pub fn cap(&self) -> usize {
        self.cap
    }

    pub fn written(&self) -> u64 {
        self.written
    }
}

/// `sizes` for output that now follows `lead` bytes of its own, as a replay
/// follows its header: the lead is read at the first size.
pub fn behind(mut sizes: Vec<SizeAt>, lead: usize) -> Vec<SizeAt> {
    for s in sizes.iter_mut().filter(|s| s.at > 0) {
        s.at += lead as u64;
    }
    sizes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(ring: &mut Ring) -> (Vec<u8>, bool) {
        (ring.contents().to_vec(), ring.truncated())
    }

    #[test]
    fn keeps_everything_until_full_then_the_newest_bytes() {
        let mut ring = Ring::new(8);
        ring.push(b"abc");
        ring.push(b"def");
        assert_eq!(snapshot(&mut ring), (b"abcdef".to_vec(), false));
        ring.push(b"ghij");
        assert_eq!(snapshot(&mut ring), (b"cdefghij".to_vec(), true));
        ring.push(b"0123456789");
        assert_eq!(snapshot(&mut ring), (b"23456789".to_vec(), true));
    }

    #[test]
    fn an_offset_still_held_resumes_exactly_and_one_dropped_does_not() {
        let mut ring = Ring::new(8);
        ring.push(b"abcdef");
        assert_eq!(ring.since(2), Some(&b"cdef"[..]));
        assert_eq!(ring.since(6), Some(&b""[..]));
        assert_eq!(ring.since(7), None, "past the end");
        ring.push(b"ghij");
        assert_eq!(ring.written(), 10);
        assert_eq!(ring.since(2), Some(&b"cdefghij"[..]));
        assert_eq!(ring.since(1), None, "b was dropped");
        let mut moved = Ring::restore(8, true, 10, b"cdefghij".to_vec(), Modes::default());
        assert_eq!(moved.since(5), Some(&b"fghij"[..]));
    }

    fn size(at: u64, cols: u16) -> SizeAt {
        SizeAt { at, cols, rows: 24 }
    }

    #[test]
    fn each_size_is_kept_from_the_byte_it_began_at_until_its_bytes_are_dropped() {
        let mut ring = Ring::new(8);
        ring.resized(30, 24);
        ring.push(b"abc");
        ring.resized(50, 24);
        // Never drawn at: replaced, so no empty part is replayed at it.
        ring.resized(90, 24);
        ring.push(b"def");
        ring.resized(90, 24);
        assert_eq!(ring.sizes_from(0), [size(0, 30), size(3, 90)]);
        assert_eq!(ring.sizes_from(4), [size(0, 90)]);
        ring.push(b"gh");
        assert_eq!(ring.sizes_from(ring.start()), [size(0, 30), size(3, 90)]);
        // "abc" leaves; the size its bytes were drawn at goes with them.
        ring.push(b"ijk");
        assert_eq!(ring.start(), 3);
        assert_eq!(ring.sizes_from(ring.start()), [size(0, 90)]);
        assert_eq!(ring.sizes(), [size(3, 90)]);
        ring.resized(30, 24);
        ring.resized(90, 24);
        assert_eq!(ring.sizes(), [size(3, 90)], "back where it was: no change");
    }

    /// Both ways a byte leaves: pushed out by a later chunk, and never kept
    /// at all because its own chunk was larger than the ring.
    #[test]
    fn the_front_modes_are_read_from_exactly_the_bytes_dropped() {
        let switch = b"\x1b[?1049h";
        for chunks in [
            vec![&switch[..], b"0123456789abcdef"],
            vec![&[&switch[..], b"0123456789abcdef"].concat()[..]],
            vec![&switch[..4], &switch[4..], b"0123456789abcdef"],
        ] {
            let mut ring = Ring::new(16);
            for chunk in &chunks {
                ring.push(chunk);
            }
            assert_eq!(
                (ring.front().header(), ring.contents()),
                (switch.to_vec(), &b"0123456789abcdef"[..]),
                "{chunks:?}"
            );
        }
        let mut ring = Ring::new(16);
        ring.push(switch);
        ring.push(b"01234567");
        assert_eq!(ring.front().header(), b"", "nothing dropped yet");
        // Two bytes dropped: the switch the cut opened goes first.
        ring.push(b"89");
        assert_eq!(ring.front().header(), b"\x1b[");
    }
}
