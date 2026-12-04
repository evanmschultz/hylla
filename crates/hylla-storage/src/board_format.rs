//! The stored shapes of the board file (`work.db`), and the stamp that tells
//! them apart.
//!
//! The board file and the code corpus share one schema line, stamped in
//! `PRAGMA user_version`. A board file in the Compact shape carries
//! [`WORK_FORMAT_COMPACT`], and one in the Lean shape [`WORK_FORMAT_LEAN`]:
//! numbers above every corpus version, so a build that predates a shape
//! refuses its file at open, before it writes.
//!
//! **Where the format is decided.** The adapter reads the stamp when it opens
//! the file's schema and reports it through
//! [`Storage::board_format`](crate::Storage::board_format). Every later choice
//! between the shapes consults that one answer.
//!
//! **The rule for wrappers.** A Compact-only storage method has a default that
//! refuses. A wrapper around a store must forward
//! [`Storage::board_format`](crate::Storage::board_format) and every
//! Compact-only method; a wrapper that does not reports no format, and the
//! board graph refuses to open over it. So a Compact file is never written
//! through Legacy graph writes by a wrapper that forgot a method. The Lean
//! write has the same rule: its default refuses, so a wrapper that does not
//! forward it writes nothing.

/// The `user_version` a Compact board file carries. Above every corpus
/// schema version by a wide margin, so the corpus line can grow without
/// meeting it; the adapter asserts the gap at compile time.
pub const WORK_FORMAT_COMPACT: i64 = 100;

/// The `user_version` a Lean board file carries: the newest stamp the work
/// role reads. Above [`WORK_FORMAT_COMPACT`], so a build that knows only
/// Compact refuses a Lean file at open; the adapter asserts the order at
/// compile time.
pub const WORK_FORMAT_LEAN: i64 = 101;

/// The stored shape of a board file, decided from its stamp at open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoardFormat {
    /// Stamped at or below the corpus schema version: the shape every
    /// released build writes. Opened and upgraded exactly as before.
    Legacy,
    /// Stamped [`WORK_FORMAT_COMPACT`]: written only by an explicit creation
    /// or conversion step, never by an ordinary open.
    Compact,
    /// Stamped [`WORK_FORMAT_LEAN`]: one current row per item, with its
    /// history in a change table. Made only by an explicit creation step,
    /// never by an ordinary open. Its open makes the Lean tables. It is
    /// written through [`Storage::lean_board_write`](crate::Storage::lean_board_write)
    /// alone. Every other write, every read that picks its path by format,
    /// and the board graph refuse it until their own path is built.
    Lean,
}

impl std::fmt::Display for BoardFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Legacy => "legacy",
            Self::Compact => "compact",
            Self::Lean => "lean",
        })
    }
}
