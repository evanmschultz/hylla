//! Core domain types for the Hylla knowledge graph.
//!
//! This crate is pure data: no IO, no storage, no LLM dependencies. It exists
//! so every other Hylla crate (storage adapters, ingest, enrichment, MCP
//! surface) shares ONE definition of identity (`ArtifactRef`, `Scope`), time
//! (`Snapshot`/`SnapshotWindow`), and node addressing (slug derivation,
//! hierarchical `NodeId`) instead of each subsystem inventing its own — the
//! exact kind-prefix-string / stringly-sentinel duplication the Go MVP paid
//! for repeatedly.

pub mod artifact;
pub mod axes;
pub mod blob;
pub mod board_embedding;
pub mod changeset;
pub mod cursor;
pub use board_embedding::BoardEmbeddingIdentity;
pub mod drift;
pub mod edge;
pub mod enrichment;
pub mod ids;
pub mod locator;
pub mod never_ingested;
pub mod node;
pub mod page;
pub mod query;
pub mod release;
pub mod report;
pub mod scope;
pub mod search_types;
pub mod slug;
pub mod snapshot;
pub mod splitter;
pub mod unit_rules;
pub mod veracity;
pub mod weights;

pub use artifact::ArtifactRef;
pub use axes::{
    Axis, AxisError, AxisSelect, ExactTail, GitPair, GitPredicate, NO_GIT, NO_VERSION, OPEN,
    SnapshotPair, TailRule, VersionPair, VersionPoint, VersionPredicate,
};
pub use blob::{BlobError, BlobRef};
pub use changeset::{ChangeSet, ChangeSetError, INGEST_OWNED_OUTBOUND_KINDS};
pub use cursor::Cursor;
pub use drift::{DriftFinding, DriftKind};
pub use edge::{
    ConfidenceTier, ContainsSpan, DEPENDENCY_VERBS, Edge, EdgeError, EdgeFamily, IMPLEMENTS_VERB,
    RE_EXPORTS_VERB,
};
pub use enrichment::{Enrichment, EnrichmentStatus};
pub use ids::{
    DEP_PACKAGE_SEGMENT, NodeId, NodeIdBuilder, escape_name_segment, unescape_name_segment,
};
pub use locator::{HashHex, HashHexError, Locator, LocatorError};
pub use never_ingested::{ENV_TEMPLATE_NAME, NEVER_INGESTED_NAME, is_never_ingested};
pub use node::{
    EmbeddingEligibility, EmbeddingIneligibleReason, ExternalCall, LOCK_GRAPH_KIND_PREFIXES,
    LOCKFILE_KIND_PREFIX, Node, NodeCore, NodeError, PACKAGE_KIND_PREFIX, PLAIN_TEXT_LABEL,
    SLOT_ANCHOR_KIND, SplitLabel, Validate, content_fingerprint, is_lock_graph_kind, validate_all,
};
pub use page::Page;
pub use query::{EdgeQuery, NodeQuery, SnapshotPredicate};
pub use release::{
    ReleaseName, ReleaseNameParseError, ReleaseRank, ReleaseRankValueError, ReleaseStamp,
    SemverComponent, Version, VersionInfo, VersionScheme, VersionSchemeParseError,
};
pub use report::ApplyReport;
pub use scope::{EvictIdBounds, Scope, corpus_concept_namespace, evict_id_bounds};
pub use search_types::{
    AnnIndexParamError, AnnIndexParams, EmbeddingFacet, MatchTier, NeighborCompression, SearchHit,
    SearchQuery, VectorSearchMode,
};
pub use slug::{SlugDeduper, derive_slug};
pub use snapshot::{Snapshot, SnapshotWindow};
pub use splitter::{Splitter, TypeSplit, UnknownSplitter};
pub use unit_rules::{
    ContainerScope, LanguageContainer, ReExportRule, UnitClass, UnitRuleError, UnitRules,
    declared_spelling,
};
pub use veracity::{Veracity, VeracityOutOfRange};
pub use weights::{
    BaseScale, DepthMultiple, NonNegativeWeight, PositiveWeight, UnitWeight, WeightDomainError,
};

use thiserror::Error;

/// Errors produced by pure domain-type construction/validation in `hylla-model`.
///
/// Kept as a typed enum (never string-matched) per the workspace error
/// policy: callers branch on the variant, not on `Display` text.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ModelError {
    /// `ArtifactRef` requires both fields non-empty — `branch` is part of the
    /// identity-triple foundation key, never treated as a wildcard
    /// (identity-triple round-trip contract).
    #[error("artifact_id must not be empty")]
    EmptyArtifactId,

    /// See [`ModelError::EmptyArtifactId`] — `branch` has the same requirement.
    #[error("branch must not be empty")]
    EmptyBranch,

    /// An [`artifact::ArtifactRef`] field carried a C0 (`0x00`-`0x1f`) or DEL
    /// (`0x7f`) byte. Artifact ids and branches come from ingest input, which
    /// is UNTRUSTED, and they are interpolated into pasteable shell commands;
    /// `shlex` cannot escape those bytes, so a pty destination executes them.
    /// Rejected at the parse boundary rather than at a renderer: a `Display`
    /// impl cannot fail, so a rejection there could only be a silent
    /// substitution. `field` names the offending field — NEVER the rejected
    /// value, which may itself be a secret or hostile payload.
    #[error("{field} must not contain control characters (0x00-0x1f or 0x7f)")]
    ControlCharacter { field: &'static str },

    /// A [`snapshot::SnapshotWindow`] may only close forward: `snapshot_end`
    /// must be strictly greater than `snapshot_start`. This is the same
    /// forward-only-ingest invariant enforced at the storage `apply()` layer,
    /// expressed here so the pure type cannot represent an invalid window.
    #[error("snapshot window must close forward: start={start} end={end}")]
    NonForwardVersion { start: i64, end: i64 },

    /// A [`snapshot::SnapshotWindow`]'s `snapshot_start` was NEGATIVE — caught by
    /// [`snapshot::SnapshotWindow::validate`], the WRITE-path gate that rides
    /// [`ChangeSet::validate`] → the storage `apply`/`apply_cas` `validate_batch`
    /// so a serde-deserialized or struct-literal window can never land a
    /// below-zero start (`i64::MIN` included — the `end > start >= 0` closure
    /// transitively bans negative ends too). A snapshot = ingest/edit count,
    /// monotone from `0`; a negative start cannot be a real point on the lineage
    /// spine. Single-sources the below-zero-start reject the ingest
    /// (`hylla-ingest` `pipeline.rs` `NotForward` negative arm) and FE
    /// (`hylla-fe-api` `api.rs`) paths assert downstream. Distinct from
    /// [`ModelError::SnapshotBandNegative`] (a `committed`/`working` CONSTRUCTOR
    /// band argument) — this is a raw WINDOW field caught at the write boundary.
    #[error("snapshot window version_start {value} must not be negative")]
    NegativeSnapshot { value: i64 },

    /// [`snapshot::Snapshot::working`] was given a working sub-sequence
    /// outside `1..SCALE` — `seq < 1` (incl. NEGATIVE) aliases/underflows the
    /// committed band (`working(3,-1)` would encode `2_999_999`, colliding with
    /// `working(2,999_999)`), `>= SCALE` leaks into the next band. Rejected
    /// loudly, never clamped (three-tier temporal encoding).
    #[error("working snapshot seq {seq} out of range 1..SCALE")]
    WorkingSeqOutOfRange { seq: i64 },

    /// A [`snapshot::Snapshot`] band multiply/add would overflow `i64`
    /// (`checked_mul`/`checked_add` returned `None`). Surfaced rather than
    /// silently wrapping (release) or panicking (debug), which would collapse
    /// distant committed bands onto each other.
    #[error("snapshot band {band} overflows i64 at SCALE")]
    SnapshotBandOverflow { band: i64 },

    /// A [`snapshot::Snapshot`] band was NEGATIVE. A snapshot = ingest/edit
    /// count, monotone from `0`; a negative band cannot be a real version and
    /// `n * SCALE` for `n < 0` would sort before band `0`. Distinct from
    /// [`ModelError::SnapshotBandOverflow`] because negatives don't overflow —
    /// they must be rejected by an explicit sign guard.
    #[error("snapshot band {band} must not be negative")]
    SnapshotBandNegative { band: i64 },

    /// A snapshot equal to [`axes::OPEN`], the value that marks a window's
    /// open end. No real snapshot takes it, so a stored end can always tell
    /// "open" from "closed at a snapshot". Refused by
    /// [`snapshot::Snapshot::working`] and by
    /// [`snapshot::SnapshotWindow::validate`], the write-path gate.
    #[error("snapshot {value} is reserved for the open end of a window")]
    SnapshotReservedForOpen { value: i64 },

    /// [`snapshot::Snapshot::promote`] was called on an already-committed
    /// snapshot (nothing to collapse). A double-commit is a caller bug, not a
    /// silent no-op.
    #[error("cannot promote already-committed snapshot (value={value})")]
    PromoteNotWorking { value: i64 },

    /// [`release::Version::from_semver`] was given a semver component over
    /// its limit ([`release::Version::MAX_MAJOR`],
    /// [`release::Version::MAX_MINOR`], [`release::Version::MAX_PATCH`]).
    /// Rejected loudly rather than carried into the next part, which would
    /// alias distinct releases onto one number (fail-loud). `component` names
    /// which part overflowed so callers branch typed, never on `Display` text.
    #[error("semver {component:?} component {value} exceeds its max {max}")]
    SemverOverflow {
        /// Which of major/minor/patch overflowed.
        component: release::SemverComponent,
        /// The offending component value.
        value: u32,
        /// The largest value that part may hold.
        max: u32,
    },
}
// Trial B: change the shared model without changing behavior.
