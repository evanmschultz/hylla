//! `Cursor` — the opaque continuation token for paged reads.
//!
//! A `Page<T>` (see [`crate::page`]) carries `next_cursor: Option<Cursor>`
//! instead of an offset/skip count: offsets silently re-scan or skip rows
//! when the underlying data mutates between pages, and different storage
//! adapters (libsql rowid-order vs DGraph UID-order) need different physical
//! resume positions anyway. `Cursor` is deliberately an opaque newtype over a
//! string token — this crate does not know or care what a storage adapter
//! encodes inside it (a rowid, a UID, a composite sort key); only the adapter
//! that produced a cursor may interpret it.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;

/// An opaque, adapter-defined continuation token for resuming a paged read.
///
/// Deliberately has no accessor that decodes structure out of the token —
/// only `as_str`/`Display`-style passthrough — so callers cannot accidentally
/// depend on one adapter's cursor encoding while running against another.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Cursor(SmolStr);

impl Cursor {
    /// Wraps an adapter-produced opaque token.
    pub fn new(token: impl Into<SmolStr>) -> Self {
        Self(token.into())
    }

    /// Borrows the raw token, for an adapter to re-parse on the next
    /// `*_page` call. Not for cross-adapter interpretation.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl std::fmt::Display for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn round_trips_the_token_verbatim() {
        let c = Cursor::new("rowid:42");
        assert_eq!(c.as_str(), "rowid:42");
        assert_eq!(c.to_string(), "rowid:42");
    }

    #[test]
    fn serde_round_trips() {
        let c = Cursor::new("abc123");
        let json = serde_json::to_string(&c).unwrap();
        let back: Cursor = serde_json::from_str(&json).unwrap();
        assert_eq!(c, back);
    }

    #[test]
    fn distinct_tokens_are_distinct_cursors() {
        assert_ne!(Cursor::new("a"), Cursor::new("b"));
    }
}
