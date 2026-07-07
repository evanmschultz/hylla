//! GDD dual-write coordinator for Hylla.
//!
//! Wraps `bage::session::Session`'s two-phase, region-anchored, WAL-backed
//! edit protocol (prepare → commit/rollback) behind a `NodeId`-addressed API
//! (SPEC §8, `HYLLA_NODE_CONTRACT.md`). Three seams:
//!
//! - [`resolve`] — `NodeId` → the bage `Region`/`FileAnchor` shapes
//!   `Session` consumes, via the [`resolve::NodeLocatorResolver`] port.
//! - [`drift`] — typed wrappers over bage's two drift judgments
//!   (`region::resolve`'s per-region OCC status, `edit::check_drift`'s
//!   whole-file classification) so callers branch on Hylla enums instead of
//!   bage's string `reason` field.
//! - [`coordinator`] — the [`coordinator::Coordinator`] itself: resolves a
//!   `NodeId`, drives `prepare`/`commit`, and rolls back on a rejected
//!   commit so a failed edit never leaves a dangling WAL intent.
//! - [`reingest`] — folds a bage `EditResult` back into a graph [`Node`]'s
//!   locator, structural-only (SPEC §6.7.6.4): CST/byte-range/hashes
//!   update, `enrichment` never does.
//! - [`rename`] — the versioned bulk identity transition (SPEC §6.7.7):
//!   closes the old node identity, opens the new one, and migrates every
//!   touching edge in the same atomic `ChangeSet` so none is left orphaned.

pub mod coordinator;
pub mod drift;
pub mod reingest;
pub mod rename;
pub mod resolve;

pub use coordinator::{Coordinator, CoordinatorError};
pub use reingest::{ReingestError, reingest_changeset, reingest_node};
pub use rename::{RenameError, RenamePlan, rename_changeset};
