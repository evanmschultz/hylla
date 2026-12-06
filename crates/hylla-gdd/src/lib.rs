//! GDD dual-write coordinator for Hylla.
//!
//! Wraps `bage::session::Session`'s two-phase, region-anchored, WAL-backed
//! edit protocol (prepare → commit/rollback) behind a `NodeId`-addressed API
//! (`HYLLA_NODE_CONTRACT.md`). Three seams:
//!
//! - [`resolve`] — `NodeId` → the bage `Region`/`FileAnchor` shapes
//!   `Session` consumes, via the [`resolve::NodeLocatorResolver`] port.
//! - [`coordinator`] — the [`coordinator::Coordinator`] itself: resolves a
//!   `NodeId`, drives `prepare`/`commit`, and rolls back on a rejected
//!   commit so a failed edit never leaves a dangling WAL intent.
//! - [`reingest`] — folds a bage `EditResult` back into a graph [`hylla_model::Node`]'s
//!   locator, structural-only: CST/byte-range/hashes
//!   update, `enrichment` never does.
//! - [`rename`] — the versioned bulk identity transition:
//!   closes the old node identity, opens the new one, and migrates every
//!   touching edge in the same atomic `ChangeSet` so none is left orphaned.
//! - [`wal_home`] — one process's own locked write-ahead-log directory under
//!   a root many processes share, so recovery replays only dead writers' logs.
//! - [`edit_path`] — where an edit's file really is on disk, every link
//!   followed, refused when it leaves the artifact's checkout.
//! - [`text_units`] — the edit blocks of Markdown text held in memory, with the
//!   same kinds, spans and region hashes a Markdown file's edits anchor by.

pub mod coordinator;
pub mod edit_path;
pub mod reingest;
pub mod rename;
pub mod resolve;
pub mod text_units;
pub mod wal_home;

pub use coordinator::{AppliedEdit, Coordinator, CoordinatorError, Recovery};
pub use edit_path::{EditPathError, resolve_edit_path};
pub use reingest::{
    ReingestError, cas_expectation, reingest_changeset, reingest_intersection_changeset,
    reingest_node,
};
pub use rename::{RenameError, RenamePlan, rename_changeset};
pub use wal_home::{KeptLog, WalHome, WalHomeError};

// Re-export the bage whole-file result shapes the [`Coordinator`] whole-file
// legs return, so downstream crates (e.g. `hylla-mcp`) can name them without
// taking a direct `bage` dependency — the Coordinator is their only door into
// bage's session protocol.
pub use bage::region::EditResult;
pub use bage::session::{DeleteResult, MoveResult};

// `CoordinatorError` carries bage's session error in public variants; a
// downstream crate must be able to name it to build or branch on them.
pub use bage::session::{LeftPath, Residue, SessionError};
pub use bage::wal::WalError;

// The whole-file legs mint a graph file node whose `kind` is classified from
// the path via bage's own total `Lang::for_path`; re-exported so the minting
// site (`hylla-mcp`) uses the SAME language mapping bage's parse floor will,
// with no direct `bage` dependency.
pub use bage::parser::Lang;
