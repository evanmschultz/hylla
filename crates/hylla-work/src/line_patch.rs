//! The lean board's change record codec: a backward line patch that turns a
//! card's new text into its old one, so a record stores only what changed.
//!
//! [diff] finds the lines both texts share (their common first and last lines,
//! then Myers' O(ND) diff on the rest) and writes OLD as copies of NEW's lines
//! plus OLD's lines that NEW lacks. Every line keeps its own terminator (`\n`,
//! `\r\n`, or none at the end), so [apply] rebuilds OLD byte for byte.
//!
//! The byte form ([Patch::to_bytes]) is, in order: the format version (one
//! byte, 1); the first 8 bytes of OLD's SHA-256; OLD's length in bytes; the
//! number of operations; then each operation: tag 0 with the first NEW line
//! and the line count of a copy, or tag 1 with the byte length and the UTF-8
//! bytes of inserted text. Every number is an unsigned LEB128 varint.

use sha2::{Digest, Sha256};
use thiserror::Error;

/// Edit distance, in lines added plus lines removed, past which [diff] stops
/// searching and stores the changed middle whole: a pathological pair of texts
/// then costs bounded time and memory on a board write.
pub const MAX_EDIT_LINES: usize = 512;

const FORMAT_VERSION: u8 = 1;
const OP_COPY: u8 = 0;
const OP_INSERT: u8 = 1;
const HASH_LEN: usize = 8;
/// The longest LEB128 form of a `u64`.
const VARINT_MAX_BYTES: usize = 10;

/// One step of rebuilding OLD from NEW.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Op {
    /// NEW's lines `start_line..start_line + lines` (0-based), as they are.
    Copy {
        /// The first NEW line copied.
        start_line: usize,
        /// How many lines are copied; never 0.
        lines: usize,
    },
    /// OLD's text that NEW lacks: whole lines with their terminators; never
    /// empty.
    Insert(String),
}

/// A backward patch: applied to NEW by [apply], it gives OLD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Patch {
    old_hash: [u8; HASH_LEN],
    old_len: usize,
    ops: Vec<Op>,
}

/// Why patch bytes or a patch were refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PatchError {
    /// The bytes end before the patch does.
    #[error("the patch bytes end early")]
    Truncated,
    /// The first byte names a format this build does not read.
    #[error("patch format version {0} is unknown")]
    UnknownVersion(u8),
    /// An operation's tag is neither copy nor insert.
    #[error("patch operation tag {0} is unknown")]
    UnknownOp(u8),
    /// A number does not fit a `u64` or this machine's `usize`.
    #[error("a number in the patch bytes is too large")]
    NumberTooLarge,
    /// A copy of no lines or an insert of no text, which [diff] never writes.
    #[error("the patch holds an empty operation")]
    EmptyOp,
    /// Inserted text is not UTF-8.
    #[error("inserted text in the patch is not UTF-8")]
    NotUtf8,
    /// Bytes follow the last operation.
    #[error("{0} bytes follow the patch's last operation")]
    TrailingBytes(usize),
    /// A copy names lines the new text does not have.
    #[error(
        "the patch copies {lines} lines from line {start_line} of a text with {new_lines} lines"
    )]
    CopyOutOfRange {
        /// The first line the copy names.
        start_line: usize,
        /// How many lines it names.
        lines: usize,
        /// How many lines the new text has.
        new_lines: usize,
    },
    /// The rebuilt text is not as long as the old text was.
    #[error("the rebuilt text is not {expected} bytes long")]
    WrongLength {
        /// The old text's length the patch records.
        expected: usize,
    },
    /// The rebuilt text is not the text the patch was made from.
    #[error("the rebuilt text does not match the old text's hash")]
    HashMismatch,
}

impl Patch {
    /// The first 8 bytes of the SHA-256 of OLD.
    #[must_use]
    pub fn old_hash(&self) -> [u8; HASH_LEN] {
        self.old_hash
    }

    /// OLD's length in bytes.
    #[must_use]
    pub fn old_len(&self) -> usize {
        self.old_len
    }

    /// The steps that rebuild OLD from NEW, in order.
    #[must_use]
    pub fn ops(&self) -> &[Op] {
        &self.ops
    }

    /// The length of [Self::to_bytes], computed without encoding.
    #[must_use]
    pub fn encoded_len(&self) -> usize {
        let ops: usize = self
            .ops
            .iter()
            .map(|op| match op {
                Op::Copy { start_line, lines } => 1 + varint_len(*start_line) + varint_len(*lines),
                Op::Insert(text) => 1 + varint_len(text.len()) + text.len(),
            })
            .sum();
        1 + HASH_LEN + varint_len(self.old_len) + varint_len(self.ops.len()) + ops
    }

    /// Whether the encoded patch is longer than OLD itself, so the caller
    /// stores the whole old text instead.
    #[must_use]
    pub fn is_larger_than_whole(&self) -> bool {
        self.encoded_len() > self.old_len
    }

    /// The compact byte form, for a BLOB column.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.encoded_len());
        out.push(FORMAT_VERSION);
        out.extend_from_slice(&self.old_hash);
        put_varint(&mut out, self.old_len);
        put_varint(&mut out, self.ops.len());
        for op in &self.ops {
            match op {
                Op::Copy { start_line, lines } => {
                    out.push(OP_COPY);
                    put_varint(&mut out, *start_line);
                    put_varint(&mut out, *lines);
                }
                Op::Insert(text) => {
                    out.push(OP_INSERT);
                    put_varint(&mut out, text.len());
                    out.extend_from_slice(text.as_bytes());
                }
            }
        }
        out
    }

    /// Reads [Self::to_bytes]'s form. The bytes may come from anywhere: every
    /// count is checked against the bytes left before anything is allocated.
    ///
    /// # Errors
    /// A [PatchError] naming the first fault; never a panic.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, PatchError> {
        let mut r = Reader { bytes };
        let version = r.byte()?;
        if version != FORMAT_VERSION {
            return Err(PatchError::UnknownVersion(version));
        }
        let mut old_hash = [0; HASH_LEN];
        old_hash.copy_from_slice(r.take(HASH_LEN)?);
        let old_len = r.varint()?;
        let count = r.varint()?;
        // Each operation takes at least 2 bytes, so the bytes left bound how
        // many can follow, whatever the count claims.
        let mut ops = Vec::with_capacity(count.min(r.bytes.len() / 2));
        for _ in 0..count {
            let op = match r.byte()? {
                OP_COPY => {
                    let start_line = r.varint()?;
                    let lines = r.varint()?;
                    if lines == 0 {
                        return Err(PatchError::EmptyOp);
                    }
                    Op::Copy { start_line, lines }
                }
                OP_INSERT => {
                    let len = r.varint()?;
                    if len == 0 {
                        return Err(PatchError::EmptyOp);
                    }
                    let text =
                        std::str::from_utf8(r.take(len)?).map_err(|_| PatchError::NotUtf8)?;
                    Op::Insert(text.to_owned())
                }
                tag => return Err(PatchError::UnknownOp(tag)),
            };
            ops.push(op);
        }
        if !r.bytes.is_empty() {
            return Err(PatchError::TrailingBytes(r.bytes.len()));
        }
        Ok(Self {
            old_hash,
            old_len,
            ops,
        })
    }
}

/// The backward patch that turns `new` into `old`.
#[must_use]
pub fn diff(old: &str, new: &str) -> Patch {
    diff_capped(old, new, MAX_EDIT_LINES)
}

/// Rebuilds the old text from `new` and checks it against the patch's hash.
///
/// # Errors
/// [PatchError::CopyOutOfRange] when a copy names lines `new` lacks,
/// [PatchError::WrongLength] or [PatchError::HashMismatch] when `new` is not
/// the text the patch was made against.
pub fn apply(patch: &Patch, new: &str) -> Result<String, PatchError> {
    let starts = line_starts(new);
    let new_lines = starts.len() - 1;
    let inserted: usize = patch
        .ops
        .iter()
        .map(|op| match op {
            Op::Insert(text) => text.len(),
            Op::Copy { .. } => 0,
        })
        .sum();
    // The recorded length is untrusted: cap the first allocation by what the
    // patch and `new` can actually supply.
    let mut out = String::with_capacity(patch.old_len.min(new.len().saturating_add(inserted)));
    for op in &patch.ops {
        let piece = match op {
            Op::Copy { start_line, lines } => {
                let end = start_line
                    .checked_add(*lines)
                    .filter(|end| *end <= new_lines)
                    .ok_or(PatchError::CopyOutOfRange {
                        start_line: *start_line,
                        lines: *lines,
                        new_lines,
                    })?;
                &new[starts[*start_line]..starts[end]]
            }
            Op::Insert(text) => text.as_str(),
        };
        if out.len() + piece.len() > patch.old_len {
            return Err(PatchError::WrongLength {
                expected: patch.old_len,
            });
        }
        out.push_str(piece);
    }
    if out.len() != patch.old_len {
        return Err(PatchError::WrongLength {
            expected: patch.old_len,
        });
    }
    if hash8(&out) != patch.old_hash {
        return Err(PatchError::HashMismatch);
    }
    Ok(out)
}

fn diff_capped(old: &str, new: &str, cap: usize) -> Patch {
    let a = split_lines(old);
    let b = split_lines(new);
    let prefix = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - prefix;
    let suffix = a
        .iter()
        .rev()
        .zip(b.iter().rev())
        .take(room)
        .take_while(|(x, y)| x == y)
        .count();
    let a_mid = &a[prefix..a.len() - suffix];
    let b_mid = &b[prefix..b.len() - suffix];
    // Past the cap no line of the middle is matched: OLD's middle is inserted
    // whole.
    let matches = myers(a_mid, b_mid, cap).unwrap_or_default();

    let mut ops = OpsBuilder::default();
    ops.copy(0, prefix);
    let mut next_old = 0;
    for (x, y) in matches {
        ops.insert(&a_mid[next_old..x]);
        ops.copy(prefix + y, 1);
        next_old = x + 1;
    }
    ops.insert(&a_mid[next_old..]);
    ops.copy(b.len() - suffix, suffix);
    Patch {
        old_hash: hash8(old),
        old_len: old.len(),
        ops: ops.0,
    }
}

/// Collects operations, joining a copy that continues the one before it and
/// text inserted right after other inserted text.
#[derive(Default)]
struct OpsBuilder(Vec<Op>);

impl OpsBuilder {
    fn copy(&mut self, start: usize, count: usize) {
        if count == 0 {
            return;
        }
        if let Some(Op::Copy { start_line, lines }) = self.0.last_mut()
            && *start_line + *lines == start
        {
            *lines += count;
            return;
        }
        self.0.push(Op::Copy {
            start_line: start,
            lines: count,
        });
    }

    fn insert(&mut self, lines: &[&str]) {
        if lines.is_empty() {
            return;
        }
        if let Some(Op::Insert(text)) = self.0.last_mut() {
            text.extend(lines.iter().copied());
            return;
        }
        self.0.push(Op::Insert(lines.concat()));
    }
}

/// The matched line pairs `(old index, new index)` of a shortest edit script,
/// in order; `None` when the edit distance passes `cap`.
fn myers(a: &[&str], b: &[&str], cap: usize) -> Option<Vec<(usize, usize)>> {
    let (n, m) = (a.len(), b.len());
    if n == 0 || m == 0 {
        return Some(Vec::new());
    }
    let (ni, mi) = (to_isize(n), to_isize(m));
    let max = to_isize((n + m).min(cap));
    let off = max + 1;
    // v[k + off]: the furthest x reached on diagonal k = x - y.
    let mut v = vec![0_isize; to_usize(2 * max + 3)];
    // trace[d]: diagonals -(d - 1)..=(d - 1) of v before round d, all that the
    // walk back reads.
    let mut trace: Vec<Vec<isize>> = Vec::new();
    for d in 0..=max {
        trace.push(if d == 0 {
            Vec::new()
        } else {
            v[to_usize(off - d + 1)..=to_usize(off + d - 1)].to_vec()
        });
        let mut k = -d;
        while k <= d {
            let i = to_usize(k + off);
            let mut x = if k == -d || (k != d && v[i - 1] < v[i + 1]) {
                v[i + 1]
            } else {
                v[i - 1] + 1
            };
            let mut y = x - k;
            while x < ni && y < mi && a[to_usize(x)] == b[to_usize(y)] {
                x += 1;
                y += 1;
            }
            v[i] = x;
            if x >= ni && y >= mi {
                return Some(walk_back(&trace, ni, mi));
            }
            k += 2;
        }
    }
    None
}

/// Follows the rounds of [myers] back from `(n, m)` and collects the diagonal
/// steps, which are the matched lines.
fn walk_back(trace: &[Vec<isize>], n: isize, m: isize) -> Vec<(usize, usize)> {
    let (mut x, mut y) = (n, m);
    let mut pairs = Vec::new();
    for (d, saved) in trace.iter().enumerate().skip(1).rev() {
        let d = to_isize(d);
        let at = |k: isize| saved[to_usize(k + d - 1)];
        let k = x - y;
        let prev_k = if k == -d || (k != d && at(k - 1) < at(k + 1)) {
            k + 1
        } else {
            k - 1
        };
        let prev_x = at(prev_k);
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            pairs.push((to_usize(x), to_usize(y)));
        }
        x = prev_x;
        y = prev_y;
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        pairs.push((to_usize(x), to_usize(y)));
    }
    pairs.reverse();
    pairs
}

/// Line counts fit `isize`: a `str` is at most `isize::MAX` bytes.
fn to_isize(n: usize) -> isize {
    isize::try_from(n).unwrap_or(isize::MAX)
}

/// Every index [myers] makes is a reached grid point or a diagonal slot, never
/// negative.
fn to_usize(n: isize) -> usize {
    usize::try_from(n).unwrap_or(0)
}

/// `text`'s lines, each with its own terminator.
fn split_lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// The byte offset of each line's start in `text`, then `text.len()`.
fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        text.bytes()
            .enumerate()
            .filter(|(_, b)| *b == b'\n')
            .map(|(i, _)| i + 1)
            .filter(|end| *end < text.len()),
    );
    if !text.is_empty() {
        starts.push(text.len());
    }
    starts
}

fn hash8(text: &str) -> [u8; HASH_LEN] {
    let digest = Sha256::digest(text.as_bytes());
    let mut out = [0; HASH_LEN];
    out.copy_from_slice(&digest[..HASH_LEN]);
    out
}

fn varint_len(n: usize) -> usize {
    let mut n = n as u64;
    let mut len = 1;
    while n >= 0x80 {
        n >>= 7;
        len += 1;
    }
    len
}

fn put_varint(out: &mut Vec<u8>, n: usize) {
    let mut n = n as u64;
    while n >= 0x80 {
        out.push((n as u8 & 0x7f) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

/// A cursor over untrusted patch bytes.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Result<u8, PatchError> {
        let (&b, rest) = self.bytes.split_first().ok_or(PatchError::Truncated)?;
        self.bytes = rest;
        Ok(b)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], PatchError> {
        if len > self.bytes.len() {
            return Err(PatchError::Truncated);
        }
        let (head, rest) = self.bytes.split_at(len);
        self.bytes = rest;
        Ok(head)
    }

    fn varint(&mut self) -> Result<usize, PatchError> {
        let mut value: u64 = 0;
        for i in 0..VARINT_MAX_BYTES {
            let b = self.byte()?;
            // The tenth byte holds bit 63 only.
            if i == VARINT_MAX_BYTES - 1 && b > 1 {
                return Err(PatchError::NumberTooLarge);
            }
            value |= u64::from(b & 0x7f) << (7 * i);
            if b & 0x80 == 0 {
                return usize::try_from(value).map_err(|_| PatchError::NumberTooLarge);
            }
        }
        Err(PatchError::NumberTooLarge)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fixed-seed xorshift64: the same cases on every run, no dependency.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: usize) -> usize {
            usize::try_from(self.next() % n as u64).expect("fits")
        }
    }

    const WORDS: [&str; 8] = ["a", "b", "c", "é", "日本", "e\u{301}", "", "line"];
    const ENDINGS: [&str; 2] = ["\n", "\r\n"];

    fn random_line(rng: &mut Rng) -> String {
        format!(
            "{}{}",
            WORDS[rng.below(WORDS.len())],
            ENDINGS[rng.below(ENDINGS.len())]
        )
    }

    fn random_text(rng: &mut Rng) -> String {
        let mut text: String = (0..rng.below(30)).map(|_| random_line(rng)).collect();
        if rng.below(3) == 0 {
            text.push_str(WORDS[rng.below(WORDS.len())]);
        }
        text
    }

    /// Either a fresh text or `base` with a few lines removed, added or
    /// changed.
    fn edited(rng: &mut Rng, base: &str) -> String {
        if rng.below(5) == 0 {
            return random_text(rng);
        }
        let mut lines: Vec<String> = split_lines(base).into_iter().map(str::to_owned).collect();
        for _ in 0..rng.below(6) {
            let at = rng.below(lines.len() + 1);
            match rng.below(3) {
                0 if at < lines.len() => {
                    lines.remove(at);
                }
                1 if at < lines.len() => lines[at] = random_line(rng),
                _ => lines.insert(at, random_line(rng)),
            }
        }
        lines.concat()
    }

    fn inserted(patch: &Patch) -> String {
        patch
            .ops()
            .iter()
            .filter_map(|op| match op {
                Op::Insert(text) => Some(text.as_str()),
                Op::Copy { .. } => None,
            })
            .collect()
    }

    fn long_text(edits: &[usize]) -> String {
        (0..80)
            .map(|i| {
                if edits.contains(&i) {
                    format!("line {i:03} was edited here\n")
                } else {
                    format!("line {i:03} of the card's text\n")
                }
            })
            .collect()
    }

    /// Each case: its name, OLD, NEW, and OLD's text the patch must carry
    /// because NEW lacks it.
    #[test]
    fn line_patch_rebuilds_old_from_new_for_each_case() {
        let long_old = long_text(&[]);
        let long_new = long_text(&[3, 41, 79]);
        let long_lost = [3, 41, 79]
            .iter()
            .map(|i| format!("line {i:03} of the card's text\n"))
            .collect::<String>();
        let cases: Vec<(&str, &str, &str, &str)> = vec![
            ("empty to text", "", "a\nb\n", ""),
            ("text to empty", "a\nb\n", "", "a\nb\n"),
            ("both empty", "", "", ""),
            ("equal texts", "a\nb\nc\n", "a\nb\nc\n", ""),
            ("one line changed", "a\nb\nc\n", "a\nB\nc\n", "b\n"),
            ("line inserted at start", "a\nb\n", "x\na\nb\n", ""),
            ("line inserted in middle", "a\nb\n", "a\nx\nb\n", ""),
            ("line inserted at end", "a\nb\n", "a\nb\nx\n", ""),
            ("line removed", "a\nb\nc\n", "a\nc\n", "b\n"),
            ("crlf", "a\r\nb\r\nc\r\n", "a\r\nB\r\nc\r\n", "b\r\n"),
            ("mixed endings", "a\nb\r\nc", "a\r\nb\r\nc\n", "a\nc"),
            ("no trailing newline on either", "a\nb", "a\nc", "b"),
            ("trailing newline only on new", "a\nb", "a\nb\n", "b"),
            ("trailing newline only on old", "a\nb\n", "a\nb", "b\n"),
            (
                "unicode multi-byte and combining",
                "héllo\n日本語\ne\u{301}\n",
                "héllo\n日本\ne\u{301}\n",
                "日本語\n",
            ),
            (
                "2 KB with scattered edits",
                &long_old,
                &long_new,
                &long_lost,
            ),
            ("all lines changed", "a\nb\nc\n", "x\ny\nz\n", "a\nb\nc\n"),
        ];
        assert!(long_old.len() > 2000, "the long case is over 2 KB");
        for (name, old, new, lost) in cases {
            let patch = diff(old, new);
            assert_eq!(apply(&patch, new).as_deref(), Ok(old), "{name}");
            assert_eq!(inserted(&patch), lost, "{name}: inserted text");
            assert_eq!(
                Patch::from_bytes(&patch.to_bytes()).as_ref(),
                Ok(&patch),
                "{name}: bytes"
            );
            assert_eq!(patch.to_bytes().len(), patch.encoded_len(), "{name}");
        }
    }

    #[test]
    fn line_patch_round_trips_generated_pairs() {
        let mut rng = Rng(0x5eed_1a7c_4b0a_2d01);
        for case in 0..600 {
            let old = random_text(&mut rng);
            let new = edited(&mut rng, &old);
            for cap in [MAX_EDIT_LINES, 2, 0] {
                let patch = diff_capped(&old, &new, cap);
                let bytes = patch.to_bytes();
                assert_eq!(
                    apply(&patch, &new).as_deref(),
                    Ok(old.as_str()),
                    "case {case} cap {cap}: {old:?} from {new:?}"
                );
                assert_eq!(bytes.len(), patch.encoded_len(), "case {case}");
                assert_eq!(
                    Patch::from_bytes(&bytes).as_ref(),
                    Ok(&patch),
                    "case {case}"
                );

                let mut flipped = patch.clone();
                flipped.old_hash[case % HASH_LEN] ^= 0x01;
                assert_eq!(
                    apply(&flipped, &new),
                    Err(PatchError::HashMismatch),
                    "case {case}: a flipped hash byte"
                );

                for end in 0..bytes.len() {
                    assert!(
                        Patch::from_bytes(&bytes[..end]).is_err(),
                        "case {case}: {end} of {} bytes",
                        bytes.len()
                    );
                }
            }
            // Stored whole, the middle costs its own bytes and a few more.
            let fallback = diff_capped(&old, &new, 0);
            assert!(
                fallback.encoded_len() <= old.len() + 32,
                "case {case}: {} for {} bytes",
                fallback.encoded_len(),
                old.len()
            );
        }
    }

    #[test]
    fn line_patch_past_the_cap_inserts_the_middle_whole() {
        let middle = |tag: &str| (0..600).map(|i| format!("{tag} {i}\n")).collect::<String>();
        let old = format!("head\n{}tail\n", middle("old"));
        let new = format!("head\n{}tail\n", middle("new"));
        let patch = diff(&old, &new);
        assert_eq!(
            patch.ops(),
            &[
                Op::Copy {
                    start_line: 0,
                    lines: 1
                },
                Op::Insert(middle("old")),
                Op::Copy {
                    start_line: 601,
                    lines: 1
                },
            ]
        );
        assert_eq!(apply(&patch, &new).as_deref(), Ok(old.as_str()));
        assert!(patch.encoded_len() <= old.len() + 32);
        assert!(
            patch.is_larger_than_whole(),
            "the caller stores the whole old text instead"
        );
        let one_line = diff(
            &old,
            &old.replacen(
                "old 5
", "OLD 5
", 1,
            ),
        );
        assert!(!one_line.is_larger_than_whole());
    }

    #[test]
    fn line_patch_refuses_bad_bytes_and_bad_ops() {
        let good = diff("a\nb\nc\n", "a\nc\n");
        let bytes = good.to_bytes();
        let header = |rest: &[u8]| {
            let mut out = vec![FORMAT_VERSION];
            out.extend_from_slice(&good.old_hash());
            out.extend_from_slice(rest);
            out
        };
        let huge = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
        let cases: Vec<(&str, Vec<u8>, PatchError)> = vec![
            ("no bytes", Vec::new(), PatchError::Truncated),
            ("unknown version", vec![9], PatchError::UnknownVersion(9)),
            (
                "short hash",
                vec![FORMAT_VERSION, 1, 2],
                PatchError::Truncated,
            ),
            (
                "a count of u64::MAX with nothing after",
                header(&[&[6][..], &huge[..]].concat()),
                PatchError::Truncated,
            ),
            (
                "an insert longer than the bytes",
                header(&[&[6, 1, OP_INSERT][..], &huge[..]].concat()),
                PatchError::Truncated,
            ),
            (
                "an eleven-byte varint",
                header(&[0x80; 11]),
                PatchError::NumberTooLarge,
            ),
            (
                "a tenth varint byte over bit 63",
                header(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02]),
                PatchError::NumberTooLarge,
            ),
            ("unknown op", header(&[6, 1, 7]), PatchError::UnknownOp(7)),
            (
                "empty copy",
                header(&[6, 1, OP_COPY, 0, 0]),
                PatchError::EmptyOp,
            ),
            (
                "empty insert",
                header(&[6, 1, OP_INSERT, 0]),
                PatchError::EmptyOp,
            ),
            (
                "insert not utf-8",
                header(&[6, 1, OP_INSERT, 1, 0xff]),
                PatchError::NotUtf8,
            ),
            (
                "trailing bytes",
                [&bytes[..], &[0, 0][..]].concat(),
                PatchError::TrailingBytes(2),
            ),
        ];
        for (name, input, want) in cases {
            assert_eq!(Patch::from_bytes(&input), Err(want), "{name}");
        }

        let out_of_range = Patch {
            ops: vec![Op::Copy {
                start_line: usize::MAX,
                lines: 2,
            }],
            ..good.clone()
        };
        assert_eq!(
            apply(&out_of_range, "a\nc\n"),
            Err(PatchError::CopyOutOfRange {
                start_line: usize::MAX,
                lines: 2,
                new_lines: 2
            })
        );
        assert_eq!(
            apply(&good, "a\nx\n"),
            Err(PatchError::HashMismatch),
            "a different new text"
        );
        assert!(matches!(
            apply(&good, "a\n"),
            Err(PatchError::CopyOutOfRange { .. } | PatchError::WrongLength { .. })
        ));
        let too_long = Patch {
            ops: vec![Op::Insert("much more than six bytes".to_owned())],
            ..good
        };
        assert_eq!(
            apply(&too_long, ""),
            Err(PatchError::WrongLength { expected: 6 })
        );
    }

    #[test]
    fn line_patch_reads_garbage_bytes_without_panicking() {
        let mut rng = Rng(0x0dd_ba11_cafe_f00d);
        for _ in 0..5000 {
            let len = rng.below(48);
            let mut bytes: Vec<u8> = (0..len).map(|_| rng.next().to_le_bytes()[0]).collect();
            if let Some(first) = bytes.first_mut()
                && rng.below(2) == 0
            {
                *first = FORMAT_VERSION;
            }
            if let Ok(patch) = Patch::from_bytes(&bytes) {
                let _ = apply(&patch, "a\nb\r\nc");
            }
        }
    }
}
