//! The newest output of a session, up to a byte bound, for the next client
//! to attach.

use std::collections::VecDeque;

use crate::modes::Modes;

pub struct Ring {
    bytes: VecDeque<u8>,
    cap: usize,
    truncated: bool,
    /// Every byte ever pushed, so a client can name where it left off.
    written: u64,
    /// The modes in force where the kept bytes begin: every dropped byte is
    /// read on its way out.
    front: Modes,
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
            return;
        }
        let excess = (self.bytes.len() + chunk.len()).saturating_sub(self.cap);
        self.front.evict(&mut self.bytes, excess);
        self.bytes.extend(chunk);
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
