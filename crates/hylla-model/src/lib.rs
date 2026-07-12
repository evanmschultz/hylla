//! Core domain types for the Hylla knowledge graph.
//!
//! This crate is pure data: no IO, no storage, no LLM dependencies. It exists
//! so every other Hylla crate (storage adapters, ingest, enrichment, MCP
//! surface) shares ONE definition of identity (`ArtifactRef`, `Scope`), time
//! (`Version`/`VersionWindow`), and node addressing (slug derivation,
//! hierarchical `NodeId`) instead of each subsystem inventing its own — the
//! exact kind-prefix-string / stringly-sentinel duplication the Go MVP paid
//! for repeatedly (see `docs/RUST_REWRITE_EVALUATION.md`).

pub mod artifact;
pub mod blob;
pub mod changeset;
pub mod cursor;
pub mod drift;
pub mod edge;
pub mod enrichment;
pub mod ids;
pub mod locator;
pub mod node;
pub mod page;
pub mod query;
pub mod report;
pub mod scope;
pub mod search_types;
pub mod slug;
pub mod version;

pub use artifact::ArtifactRef;
pub use blob::{BlobError, BlobRef};
pub use changeset::{ChangeSet, ChangeSetError};
pub use cursor::Cursor;
pub use drift::{DriftFinding, DriftKind};
pub use edge::{ConfidenceTier, Edge, EdgeError, EdgeFamily};
pub use enrichment::{Enrichment, EnrichmentStatus};
pub use ids::{NodeId, NodeIdBuilder};
pub use locator::{HashHex, HashHexError, Locator, LocatorError};
pub use node::{Node, NodeCore, NodeError, Validate, validate_all};
pub use page::Page;
pub use query::{EdgeQuery, NodeQuery};
pub use report::ApplyReport;
pub use scope::Scope;
pub use search_types::{SearchHit, SearchQuery};
pub use slug::{SlugDeduper, derive_slug};
pub use version::{Version, VersionWindow};

use thiserror::Error;

/// Errors produced by pure domain-type construction/validation in `hylla-model`.
///
/// Kept as a typed enum (never string-matched) per the workspace error
/// policy: callers branch on the variant, not on `Display` text.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ModelError {
    /// `ArtifactRef` requires both fields non-empty — `branch` is part of the
    /// identity-triple foundation key, never treated as a wildcard (SPEC
    /// identity-triple round-trip contract).
    #[error("artifact_id must not be empty")]
    EmptyArtifactId,

    /// See [`ModelError::EmptyArtifactId`] — `branch` has the same requirement.
    #[error("branch must not be empty")]
    EmptyBranch,

    /// A [`version::VersionWindow`] may only close forward: `version_end` must
    /// be strictly greater than `version_start`. This is the same
    /// forward-only-ingest invariant enforced at the storage `apply()` layer,
    /// expressed here so the pure type cannot represent an invalid window.
    #[error("version window must close forward: start={start} end={end}")]
    NonForwardVersion { start: i64, end: i64 },
}
