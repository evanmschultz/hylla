//! The two stored shapes of the board file (`work.db`), and the stamp that
//! tells them apart.
//!
//! The board file and the code corpus share one schema line, stamped in
//! `PRAGMA user_version`. A board file converted to the Compact shape carries
//! [`WORK_FORMAT_COMPACT`] instead: a number above every corpus version, so a
//! build that predates Compact refuses the file at open, before it writes.
//!
//! **Where the format is decided.** The adapter reads the stamp when it opens
//! the file's schema and reports it through
//! [`Storage::board_format`](crate::Storage::board_format). Every later choice
//! between the Legacy and the Compact path consults that one answer.
//!
//! **The rule for wrappers.** A Compact-only storage method has a default that
//! refuses. A wrapper around a store must forward
//! [`Storage::board_format`](crate::Storage::board_format) and every
//! Compact-only method; a wrapper that does not reports no format, and the
//! board graph refuses to open over it. So a Compact file is never written
//! through Legacy graph writes by a wrapper that forgot a method.

/// The `user_version` a Compact board file carries. Above every corpus
/// schema version by a wide margin, so the corpus line can grow without
/// meeting it; the adapter asserts the gap at compile time.
pub const WORK_FORMAT_COMPACT: i64 = 100;

/// The stored shape of a board file, decided from its stamp at open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoardFormat {
    /// Stamped at or below the corpus schema version: the shape every
    /// released build writes. Opened and upgraded exactly as before.
    Legacy,
    /// Stamped [`WORK_FORMAT_COMPACT`]: written only by an explicit creation
    /// or conversion step, never by an ordinary open.
    Compact,
}

impl std::fmt::Display for BoardFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Legacy => "legacy",
            Self::Compact => "compact",
        })
    }
}
