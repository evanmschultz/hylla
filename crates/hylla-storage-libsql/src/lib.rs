//! Embedded (libsql) storage adapter for Hylla — the primary, no-Docker
//! backend.
//!
//! This crate builds [`LibsqlStorage`] up incrementally across Wave 1 units:
//! the prior unit (schema + apply + artifact bookkeeping) landed the write
//! side — `ensure_schema`, the sole atomic `apply(ChangeSet)` primitive with
//! REAL window-closing, and artifact CRUD. This unit (`reads`) lands the
//! read side: `get_node`, cursor-drained `nodes`/`edges` streams, and
//! explicit-`limit` `nodes_page`/`edges_page`. Later units (`search`,
//! `vector`) round out the remaining capability surface; only once every
//! method the [`hylla_storage::Storage`] trait requires exists does a single
//! `impl Storage for LibsqlStorage` block get written (deliberately deferred
//! rather than half-implementing an object-safe trait here).
//!
//! In the meantime `LibsqlStorage` exposes its behavior as inherent `async
//! fn`s (plus two non-async `nodes`/`edges` stream methods) whose names and
//! signatures already match the trait methods they will eventually satisfy,
//! so wiring the trait later is a mechanical delegation rather than a
//! rewrite.
//!
//! This unit (`search`/`vector`) lands the last two capability methods
//! (`search`, `vector`) plus `dep_drift`, so every method
//! [`hylla_storage::Storage`] requires now exists — the `impl Storage for
//! LibsqlStorage` block below is exactly that promised "mechanical
//! delegation", written once here rather than duplicated per module.

pub mod activation;
pub mod advance;
pub mod apply;
pub mod artifact;
pub mod artifact_mutation;
pub mod contention;
pub mod cursor;
pub mod external_facts;
pub mod ingest_checkpoint;
pub mod mapping;
pub mod page;
pub mod promote;
pub mod reads;
pub mod reconcile;
pub mod schema;
pub mod search;
mod text;
pub mod vector;

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, ChangeSetError, Cursor, DriftFinding, Edge, EdgeFamily,
    EdgeQuery, ModelError, Node, NodeId, NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_storage::error::WorkingEdgeConflict;
use hylla_storage::{
    AbandonReport, Activation, ArtifactMeta, CasExpectation, ConceptRefineWrite, DoiBinding,
    ExternalFact, GraphHead, IngestCandidateApply, IngestCandidateOutcome, IngestCheckpoint,
    IngestCheckpointState, IngestDigest, IngestFinalize, IngestFinalizeOutcome, PromoteReport,
    PromoteWorking, ReconcileReport, SnapshotVersion, Storage, StorageError, VectorIndex,
    WorkingAdvance, WorkingAdvanceConflict, WorkingAdvanceReport, WorkingBandState, WorkingSetOp,
};
use libsql::{Builder, Connection};
use thiserror::Error;
use tokio::sync::{Mutex, MutexGuard};

pub use contention::WriteContention;

/// Which vector index the operator declared for this corpus.
///
/// The ANN index costs tens of times the stored vectors and libsql maintains
/// it on every embedding write, so it exists only where declared. A handle
/// that never latches one leaves whatever index the corpus already has, since
/// it has no declaration to enforce.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VectorIndexDeclaration {
    /// No ANN index: the next schema pass drops one that exists.
    Exact,
    /// An ANN index built with exactly these parameters: an index built with
    /// any others is rebuilt at the next schema pass, never served.
    Approximate(hylla_model::AnnIndexParams),
}

/// The libsql driver's own failure, sealed.
///
/// Naming the driver's error type in a public variant puts it in the contract
/// of every crate matching on [`LibsqlError`], so the engine could not be
/// swapped without rewriting them. The cause stays reachable through
/// [`std::error::Error::source`], so diagnosis loses nothing.
///
/// Callers get the sealed type and nothing more:
///
/// ```
/// use hylla_storage_libsql::{BackendError, LibsqlError};
///
/// fn backend(err: LibsqlError) -> Option<BackendError> {
///     match err {
///         LibsqlError::Backend(e) => Some(e),
///         LibsqlError::WriteContention { source, .. } => Some(source),
///         _ => None,
///     }
/// }
/// // The driver type itself is nameable here, so the refusals below are
/// // about the variant payload, never an unresolvable path.
/// let _: Option<libsql::Error> = None;
/// ```
///
/// A variant never hands out the driver's type:
///
/// ```compile_fail,E0308
/// use hylla_storage_libsql::LibsqlError;
///
/// fn leak(err: LibsqlError) -> Option<libsql::Error> {
///     match err {
///         LibsqlError::Backend(e) => Some(e),
///         _ => None,
///     }
/// }
/// ```
///
/// ```compile_fail,E0308
/// use hylla_storage_libsql::LibsqlError;
///
/// fn leak(err: LibsqlError) -> Option<libsql::Error> {
///     match err {
///         LibsqlError::WriteContention { source, .. }
///         | LibsqlError::WriteContentionUndeclared { source } => Some(source),
///         _ => None,
///     }
/// }
/// ```
#[derive(Debug)]
pub struct BackendError(libsql::Error);

impl BackendError {
    pub(crate) fn new(source: libsql::Error) -> Self {
        Self(source)
    }

    /// SQLite's own result code, when the driver reported one — what the
    /// in-crate lock and constraint classifiers branch on.
    pub(crate) fn code(&self) -> Option<SqliteCode> {
        SqliteCode::of(&self.0)
    }
}

/// SQLite's result code for a failed call: the extended code and the primary
/// family it belongs to.
///
/// Every classifier in this crate branches on this pair, never on the driver's
/// error type, so [`SqliteCode::of`] is the only line that changes when the
/// driver does. Both halves are kept because the lock classifier reads the
/// family (`SQLITE_BUSY_SNAPSHOT` is still busy) while the identity-collision
/// check needs the exact constraint kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SqliteCode {
    /// The low byte of the extended code: `SQLITE_BUSY`, `SQLITE_CONSTRAINT`, …
    pub(crate) primary: i32,
    /// The full code as SQLite reported it, e.g. `SQLITE_CONSTRAINT_UNIQUE`.
    pub(crate) extended: i32,
}

impl SqliteCode {
    /// Splits an extended code. A negative value is a driver-internal marker,
    /// not an SQLite result, so it has no code.
    pub(crate) fn from_extended(extended: i32) -> Option<Self> {
        (extended >= 0).then_some(Self {
            primary: extended & 0xff,
            extended,
        })
    }

    /// The code the driver attached to `error`, if any.
    pub(crate) fn of(error: &libsql::Error) -> Option<Self> {
        match error {
            libsql::Error::SqliteFailure(code, _) => Self::from_extended(*code),
            _ => None,
        }
    }
}

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.0, f)
    }
}

impl std::error::Error for BackendError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// Every `?` on a driver result converts through this impl, schema passes
/// included; sealing each site explicitly instead is what would retire it.
impl From<libsql::Error> for LibsqlError {
    fn from(source: libsql::Error) -> Self {
        Self::Backend(BackendError::new(source))
    }
}

/// Errors this crate's write-side operations can fail with.
///
/// Mirrors [`hylla_storage::StorageError`]'s variant shapes (never
/// string-matched by callers) so that the eventual `impl Storage for
/// LibsqlStorage` can convert via [`From`] rather than re-deriving error
/// semantics — see the [`From<LibsqlError> for hylla_storage::StorageError`]
/// impl below.
#[derive(Debug, Error)]
pub enum LibsqlError {
    /// `get_artifact` was asked for a key with no row — never a
    /// silently-returned zero-value `ArtifactMeta` (SPEC identity-triple
    /// round-trip contract).
    #[error("artifact not found: {0}")]
    ArtifactNotFound(ArtifactRef),

    /// `apply(ChangeSet)` was given a batch that failed its own pre-write
    /// validation — per the all-or-nothing contract, zero writes happened.
    #[error("changeset failed validation, no writes performed: {0}")]
    Validation(#[from] ChangeSetError),

    /// `get_node` was asked for an id with no open row in the given scope —
    /// never a default-constructed `Node` (identity-triple round-trip
    /// contract), mirroring [`hylla_storage::StorageError::NodeNotFound`].
    #[error("node not found in scope {scope:?}: {id}")]
    NodeNotFound {
        /// The scope the lookup was restricted to.
        scope: Scope,
        /// The id that had no matching row.
        id: NodeId,
    },

    /// A node or edge in the batch declared a `scope` different from the
    /// `ChangeSet`'s own `scope`. A `ChangeSet` is defined to never mix
    /// scopes (see `hylla_model::ChangeSet` doc comment); this is a defensive
    /// check `ChangeSet::validate` does not itself perform, catching a
    /// producer bug before it corrupts the storage keying rather than
    /// silently filing the row under the wrong scope.
    #[error("changeset item scope {actual:?} does not match changeset scope {expected:?}")]
    ScopeMismatch {
        /// The `ChangeSet`'s own declared scope.
        expected: Scope,
        /// The scope actually carried by the offending node/edge.
        actual: Scope,
    },

    /// `evict_file_paths` was non-empty but the changeset carried no nodes
    /// or edges to establish the version the eviction closes at. Rather than
    /// inventing a version number (fail-loud, never a silent guess), the
    /// caller must include the batch's real content alongside its evictions
    /// — which matches how re-ingest actually calls `apply` in practice
    /// (replace-under-path always ships new content in the same batch).
    #[error(
        "evict_file_paths is non-empty but the changeset has no nodes/edges to establish a write version"
    )]
    EvictionRequiresVersion,

    /// A [`hylla_model::ChangeSet`] — the GENERAL, non-GDD write unit — carried
    /// a node/edge whose `version_start` lands in a GDD *working band*: at or
    /// above band 1 (`>= SCALE`) AND off a committed `SCALE` boundary
    /// (`% SCALE != 0`). Rejected LOUD, zero writes. This predicate is
    /// BYTE-IDENTICAL to [`crate::reconcile`]'s destroy filter, so a
    /// `ChangeSet` write here would read as an open edit session: every later
    /// ingest refuses on it, and only an abandon, which deletes it, clears it
    /// (the F1 shadow-merge raw `v.value()+1` class). Working-band rows
    /// are legitimate ONLY through `advance_working`/`promote_working` (the GDD
    /// edit leg); RAW sub-`SCALE` band-0 snapshots (`Snapshot::new(1..)`) are
    /// committed content, are NOT working-band, and pass — matching what
    /// `reconcile` spares. Those band-0 raws were the pre-DL-18 MCP/fe-api ingest
    /// bug (now fixed: both paths mint committed bands via ingest-count, matching
    /// the CLI), so a fresh ingest no longer produces them.
    #[error(
        "apply rejected: version_start {version_start} is a GDD working band (>= SCALE, off a committed boundary); ChangeSet writes must land committed — working-band writes go through advance_working/promote_working"
    )]
    WorkingBandApply {
        /// The offending packed `version_start`.
        version_start: i64,
    },

    /// A plain [`LibsqlStorage::apply`] batch (the GENERAL write unit) carried
    /// TWO+ rows for ONE node/edge identity (DL-63 ruling 1). The ordered
    /// `ON CONFLICT (… version_start) DO UPDATE` upsert would resolve them as a
    /// silent in-place clobber whose outcome depends on batch order — a
    /// `[V@c2 open, V[c2,c3) closed]` pair lands the identity with NO open row yet
    /// slips the per-row eviction re-add filter, stranding a dangling open
    /// incident edge (runtime-proven PROBE-D). Rejected LOUD, ZERO writes, so
    /// per-identity outcome stays well-defined. Distinct from
    /// [`Self::CasDrift`] (raised for the same shape on the `apply_cas` path) so a
    /// plain-apply caller branches on a non-CAS variant; mirrors
    /// [`hylla_storage::StorageError::DuplicateBatchIdentity`].
    #[error("apply batch has a duplicate identity, no writes performed: {id} ({detail})")]
    DuplicateBatchIdentity {
        /// The first duplicated node/edge identity (edge names its `from`).
        id: NodeId,
        /// Which identity duplicated, for diagnostics only.
        detail: String,
    },

    /// A snapshot-window transition was invalid (e.g. attempting to close a
    /// window at a non-forward snapshot).
    #[error("snapshot window transition invalid: {0}")]
    Snapshot(#[from] ModelError),

    /// A row read back from storage could not be reconstructed into a valid
    /// domain value — an invariant this crate itself is responsible for
    /// upholding on write, surfaced loudly rather than silently coerced.
    #[error("stored row failed to reconstruct a valid domain value: {0}")]
    CorruptRow(String),

    /// A retained ingest checkpoint violates the port's hydration invariants.
    #[error("corrupt ingest checkpoint for {artifact}: {detail}")]
    IngestCheckpointCorrupt {
        /// Artifact+branch whose retained row is malformed.
        artifact: ArtifactRef,
        /// Exact invariant failure; callers branch on the typed variant.
        detail: String,
    },

    /// The ingest layer cannot decode the retained opaque receipt encoding.
    ///
    /// Mirrors [`hylla_storage::StorageError::IngestPayloadVersionUnsupported`]:
    /// the rendered message must reach an operator with the artifact, both
    /// versions, and a door that exists. The remedy comes from the PORT's
    /// [`hylla_storage::error::abandon_ingest_remedy`] rather than a second
    /// literal, because two hand-kept copies of one operator instruction is how
    /// an unrunnable spelling survived a fix.
    #[error(
        "unsupported ingest checkpoint payload version for {artifact} at candidate {candidate}: \
         found {found}, this build reads {expected}; remedy: {}",
        hylla_storage::error::abandon_ingest_remedy(artifact, *candidate)
    )]
    IngestPayloadVersionUnsupported {
        /// Artifact+branch whose checkpoint cannot be read.
        artifact: ArtifactRef,
        /// Packed candidate snapshot naming the retained row.
        candidate: i64,
        /// Version stored in or supplied to the checkpoint.
        found: u32,
        /// Version this build encodes and decodes.
        expected: u32,
    },

    /// Candidate application/finalization observed a different exact head.
    #[error("ingest head drift for {artifact}: expected {expected:?}, observed {actual:?}")]
    IngestHeadDrift {
        /// Artifact+branch whose head drifted.
        artifact: ArtifactRef,
        /// Exact recorded base, including absent.
        expected: Option<i64>,
        /// Exact head observed inside the transaction, including absent.
        actual: Option<i64>,
    },

    /// Candidate application observed a different durable mutation epoch.
    #[error(
        "ingest mutation-epoch drift for {artifact}: expected epoch {expected}, observed {actual}"
    )]
    IngestMutationEpochDrift {
        /// Artifact+branch whose mutation epoch drifted.
        artifact: ArtifactRef,
        /// Epoch pinned before candidate planning.
        expected: u64,
        /// Epoch observed inside the candidate transaction.
        actual: u64,
    },

    /// Backs [`hylla_storage::StorageError::MutationEpochDrift`].
    #[error("write pinned to mutation epoch {expected} of {scope:?} found epoch {actual:?}")]
    MutationEpochDrift {
        /// The batch scope.
        scope: Scope,
        /// The epoch the caller pinned.
        expected: u64,
        /// The epoch the write transaction read; `None` where the scope keeps
        /// none.
        actual: Option<u64>,
    },

    /// Candidate application found committed state newer than its published head.
    #[error(
        "ingest unpublished-state drift for {artifact}: published head {expected_head:?}, \
         observed maximum committed state {actual_max}"
    )]
    IngestUnpublishedStateDrift {
        /// Artifact+branch carrying unpublished committed state.
        artifact: ArtifactRef,
        /// Exact published head expected by the candidate.
        expected_head: Option<i64>,
        /// Maximum committed graph/vector/mapping snapshot observed.
        actual_max: i64,
    },

    /// An ordinary mutation raced an applied, unfinalized ingest candidate.
    #[error(
        "artifact mutation {operation} blocked for {artifact}: ingest candidate \
         {active_candidate} is applied but not finalized"
    )]
    ArtifactMutationBlockedByIngest {
        /// Protected artifact+branch.
        artifact: ArtifactRef,
        /// Candidate held by the applied checkpoint.
        active_candidate: i64,
        /// Stable mutation-door name.
        operation: String,
    },

    /// The durable mutation epoch cannot be incremented safely.
    #[error("artifact mutation epoch overflow for {artifact}: current epoch {current}")]
    ArtifactMutationEpochOverflow {
        /// Artifact+branch whose counter is exhausted.
        artifact: ArtifactRef,
        /// Current durable epoch.
        current: u64,
    },

    /// A different candidate owns an active applied checkpoint.
    #[error(
        "ingest already in progress for {artifact}: active candidate {active_candidate}, \
         requested candidate {requested_candidate}"
    )]
    IngestInProgress {
        /// Artifact+branch carrying the active checkpoint.
        artifact: ArtifactRef,
        /// Packed candidate retained by the active checkpoint.
        active_candidate: i64,
        /// Packed candidate requested by the losing caller.
        requested_candidate: i64,
    },

    /// The same candidate was offered with different logical bytes.
    #[error(
        "ingest digest conflict for {artifact} at candidate {candidate}: \
         checkpoint {expected_digest}, caller {actual_digest}"
    )]
    IngestDigestConflict {
        /// Artifact+branch carrying the checkpoint.
        artifact: ArtifactRef,
        /// Packed candidate snapshot.
        candidate: i64,
        /// Digest retained by the first winner.
        expected_digest: IngestDigest,
        /// Digest supplied by the caller.
        actual_digest: IngestDigest,
    },

    /// A checkpoint transition was attempted from the wrong durable state.
    #[error(
        "ingest checkpoint state conflict for {artifact} at candidate {candidate}: \
         expected {expected}, observed {actual}"
    )]
    IngestStateConflict {
        /// Artifact+branch carrying the checkpoint.
        artifact: ArtifactRef,
        /// Packed candidate snapshot.
        candidate: i64,
        /// State required by the attempted transition.
        expected: IngestCheckpointState,
        /// State observed in storage.
        actual: IngestCheckpointState,
    },

    /// The operator escape found no retained checkpoint to abandon.
    #[error(
        "nothing to abandon for {artifact}: no retained ingest checkpoint at requested \
         candidate {requested_candidate}"
    )]
    IngestNothingToAbandon {
        /// Artifact+branch the caller believed was wedged.
        artifact: ArtifactRef,
        /// Packed candidate the caller asked to destroy.
        requested_candidate: i64,
    },

    /// The artifact holds GDD working rows at candidate apply: an edit session
    /// is open, and the candidate refuses rather than write past it.
    #[error(
        "ingest working-state drift for {artifact}: {rows} working rows in band {band} at candidate apply"
    )]
    IngestWorkingStateDrift {
        /// Artifact+branch carrying unexpected working rows.
        artifact: ArtifactRef,
        /// Exact working-row count observed in the transaction.
        rows: u64,
        /// Committed band the working rows scale within.
        band: i64,
    },

    /// `record_snapshot_version` hit an existing `(artifact_id, branch,
    /// snapshot)` mapping key: the mapping is
    /// write-once, so this is a LOUD zero-overwrite reject (double-ingest /
    /// double-commit at one snapshot), mirroring
    /// [`hylla_storage::StorageError::SnapshotVersionConflict`]. Detected by an
    /// `ON CONFLICT DO NOTHING` insert affecting zero rows — never by
    /// string-matching a driver constraint error.
    #[error("snapshot-version mapping already recorded for {artifact} at snapshot {snapshot}")]
    SnapshotVersionConflict {
        /// The artifact key whose mapping already exists.
        artifact: ArtifactRef,
        /// The snapshot value (packed `i64`) that already carries a row.
        snapshot: i64,
    },

    /// A snapshot↔version mapping write or hydration observed a negative or
    /// actual GDD working-band snapshot. Mappings name committed identity;
    /// DL-71 legacy nonnegative raw band-0 values remain valid.
    #[error(
        "snapshot-version mapping for {artifact} requires a committed snapshot, got {snapshot}"
    )]
    SnapshotVersionNotCommitted {
        /// The artifact key whose mapping was rejected or could not hydrate.
        artifact: ArtifactRef,
        /// The rejected packed/raw snapshot value.
        snapshot: i64,
    },

    /// A `snapshot_versions` row read back had a NON-NULL `version` but a NULL
    /// `scheme` (DL-25 F8): a STALE pre-discriminator row whose release encoding
    /// is now unknowable. Surfaced LOUD naming re-ingest — never a silent scheme
    /// default — mirroring
    /// [`hylla_storage::StorageError::SnapshotVersionSchemeMissing`].
    #[error(
        "snapshot-version row for {artifact} at snapshot {snapshot} has a version but no scheme \
         (pre-discriminator row) — re-ingest the artifact to restamp it"
    )]
    SnapshotVersionSchemeMissing {
        /// The artifact key whose stale row was read.
        artifact: ArtifactRef,
        /// The snapshot value (packed `i64`) of the stale row.
        snapshot: i64,
    },

    /// [`crate::advance::LibsqlStorage::advance_working`]'s compare-and-set did
    /// not hold (F5 substrate, DL-5): the GDD working-band edit's target open
    /// row drifted its working snapshot / `region_hash`, or was evicted /
    /// duplicated / lost its locator. Loud, zero writes — mirrors
    /// [`hylla_storage::StorageError::WorkingAdvance`], carrying the same typed
    /// [`hylla_storage::WorkingAdvanceConflict`] discriminant callers branch on.
    #[error("working-advance conflict on node {id}: {conflict}")]
    WorkingAdvance {
        /// The node whose open row failed the compare-and-set.
        id: NodeId,
        /// Which invariant the open row violated (typed, branchable).
        conflict: WorkingAdvanceConflict,
    },

    /// [`crate::advance::LibsqlStorage::advance_working_set`]'s EDGE working-band
    /// CAS did not hold (D3s-1a): an `EdgeOpen`/`EdgeClose` leg's
    /// `(from, to, edge_family, relation_kind)` identity drifted its working
    /// snapshot / [`hylla_storage::traits::edge_content_fingerprint`], was
    /// missing/duplicated, or already had an open row. Loud, zero writes —
    /// mirrors [`hylla_storage::StorageError::WorkingEdgeAdvance`], carrying the
    /// same typed [`WorkingEdgeConflict`] discriminant callers branch on.
    #[error(
        "working-edge conflict on edge {from} -> {to} ({edge_family}{}): {conflict}",
        relation_kind.as_deref().map(|k| format!("/{k}")).unwrap_or_default()
    )]
    WorkingEdgeAdvance {
        /// Source endpoint of the edge identity that failed the CAS.
        from: NodeId,
        /// Target endpoint of the edge identity that failed the CAS.
        to: NodeId,
        /// Structural family of the edge identity.
        edge_family: EdgeFamily,
        /// Dependency verb of the edge identity (`None` off `DependsOn`).
        relation_kind: Option<String>,
        /// Which invariant the open edge row violated (typed, branchable).
        /// `Box`ed to match [`hylla_storage::StorageError::WorkingEdgeAdvance`]'s
        /// size-budget boxing (the mapping moves the `Box` straight through).
        conflict: Box<WorkingEdgeConflict>,
    },

    /// [`crate::advance::LibsqlStorage::advance_working_set`] was handed an
    /// EMPTY fold. A no-node intersection fold is a caller bug, surfaced LOUD
    /// (never a silent zero-node success) — mirrors
    /// [`hylla_storage::StorageError::WorkingAdvanceEmptySet`].
    #[error("advance_working_set was given an empty request set")]
    WorkingAdvanceEmptySet,

    /// `advance_artifact_latest_version` was handed a candidate in a GDD
    /// *working band* (`>= SCALE`, off a committed `SCALE` boundary). A head
    /// advance records committed identity only, so this is a LOUD zero-write
    /// reject — the old raw-`MAX` upsert would have ADVANCED the head to the
    /// working-band value (F-D1 M1), diverging from the band-aware double. Mirrors
    /// [`hylla_storage::StorageError::ArtifactAdvanceWorkingBand`].
    #[error(
        "advance_artifact_latest_version rejected: candidate {candidate} is a GDD working band (>= SCALE, off a committed boundary)"
    )]
    ArtifactAdvanceWorkingBand {
        /// The offending packed candidate snapshot value.
        candidate: i64,
    },

    /// `promote_working` was asked to promote a band that is not a real GDD
    /// working band (`< 1`): band 0 addresses the legacy RAW committed content
    /// (`1..SCALE`), band `< 0` is nonsense. Promoting either would re-stamp
    /// committed rows through the `(N*SCALE, (N+1)*SCALE)` interval as if they
    /// were working edits (executed band-0/band=-1 probes). LOUD zero-write
    /// reject, reusing the DL-69 single-source predicate. Mirrors
    /// [`hylla_storage::StorageError::PromoteBandInvalid`].
    #[error(
        "promote_working rejected: band {band} is not a GDD working band (working bands start at N >= 1)"
    )]
    PromoteBandInvalid {
        /// The offending band the caller asked to promote.
        band: i64,
    },

    /// `promote_working` was asked to promote a band AHEAD of the artifact's
    /// current session band `max(head_committed_band, 1)` (DL-73 ruling 2
    /// session-band authority, extended to the promote door). A promote commits
    /// EXACTLY the session band; a band above it (`promote(100)` over head `1`)
    /// re-stamps ZERO working rows yet records a phantom `committed(N+1)` mapping
    /// that BRICKS the artifact (all later `max(head,1)+1` promotes fall below
    /// the phantom head → permanent `SnapshotVersionConflict`). LOUD zero-write
    /// reject (executed sol-d3s-1 shape). The below-session case stays
    /// [`LibsqlError::SnapshotVersionConflict`] (occupied truth). Mirrors
    /// [`hylla_storage::StorageError::PromoteBandLeapfrog`].
    #[error(
        "promote_working rejected: band {band} is ahead of the current session band {session_band} \
         (a promote commits exactly the session band max(head, 1))"
    )]
    PromoteBandLeapfrog {
        /// The offending band the caller asked to promote (`> session_band`).
        band: i64,
        /// The artifact's current session band `max(head_committed_band, 1)`.
        session_band: i64,
    },

    /// A `git_hash` already recorded at a committed snapshot was re-offered for a
    /// DIFFERENT snapshot — the hash->ordinal mapping is INJECTIVE (write-once per
    /// hash, DL-82(3)). Triggered by a net-no-op GDD session whose git leg reused
    /// HEAD's already-mapped hash; recording it would map ONE commit to TWO
    /// ordinals (non-injective, masks `as_of git_hash` first-match resolution).
    /// LOUD zero-write reject before the mapping INSERT. Mirrors
    /// [`hylla_storage::StorageError::DuplicateGitHash`].
    #[error(
        "git hash {git_hash} already maps to committed snapshot {existing_snapshot} for {artifact} \
         (hash->ordinal mapping is injective / write-once)"
    )]
    DuplicateGitHash {
        /// The artifact whose mapping already carries this hash.
        artifact: ArtifactRef,
        /// The commit hash already recorded.
        git_hash: String,
        /// The committed snapshot (packed `i64`) that hash already maps to.
        existing_snapshot: i64,
    },

    /// An adapter-internal libsql failure (driver, SQL syntax, IO).
    #[error("libsql backend error: {0}")]
    Backend(BackendError),

    /// A stored JSON column (locator/enrichment) failed to (de)serialize.
    #[error("failed to (de)serialize a stored JSON column: {0}")]
    Json(#[from] serde_json::Error),

    /// A guarded or invariant-checked write was refused, zero writes: a failed
    /// `apply_cas` predicate, or a window/working-band/stored-history invariant
    /// any write path enforces. `cause` says which — mirrors
    /// [`hylla_storage::StorageError::CasDrift`].
    #[error("CAS refusal on node {id} ({cause}): {detail}")]
    CasDrift {
        /// The node (or edge `from`) the refusal names.
        id: NodeId,
        /// Why the write was refused — the field callers branch on.
        cause: hylla_storage::CasDriftCause,
        /// Human diagnostics only; never parsed.
        detail: String,
    },

    /// [`crate::vector`]'s `top_k`/`upsert_node_embedding` was given an
    /// embedding whose length does not match this adapter's CONFIGURED
    /// `F32_BLOB` vector-index dimension. Rejected loudly rather than
    /// silently padded or truncated, which would corrupt cosine-distance
    /// semantics for every other row already indexed.
    #[error("embedding has {actual} dimensions, vector index expects {expected}")]
    EmbeddingDimensionMismatch {
        /// The configured dimension this adapter's vector index was created for.
        expected: usize,
        /// The dimension of the embedding actually supplied.
        actual: usize,
    },

    /// An embedding outcome carried a non-finite IEEE-754 component. Rejected
    /// during zero-write batch prevalidation before a transaction is opened.
    #[error(
        "embedding for node {node_id} has a non-finite component at index {index} \
         (bits {bits:#010x})"
    )]
    EmbeddingNonFinite {
        /// Node whose embedding contained the invalid component.
        node_id: NodeId,
        /// Zero-based component index of the first non-finite value.
        index: usize,
        /// Exact raw IEEE-754 bits, preserving NaN payload/sign and infinity sign.
        bits: u32,
    },

    /// A vector operation (`top_k`/`upsert_node_embedding`/`ensure_vector_schema`
    /// creating the index) was reached on a store whose embedding width was
    /// never set via
    /// [`LibsqlStorage::configure_embedding_dim`](crate::LibsqlStorage::configure_embedding_dim).
    /// The dim is a required PARAMETER (dim-as-parameter ruling DL-88/89); there
    /// is no default width to silently fall back to, so an unconfigured vector
    /// write/query is a loud caller bug rather than a guessed dimension. Reads
    /// through the `Storage::vector` capability probe never hit this (the probe
    /// returns `None` when unconfigured); it guards the inherent methods.
    #[error(
        "vector index is not configured: call configure_embedding_dim(dim) before any vector \
         operation (the width is a required parameter; there is no default)"
    )]
    VectorNotConfigured,

    /// [`LibsqlStorage::configure_embedding_dim`](crate::LibsqlStorage::configure_embedding_dim)
    /// was called a second time with a DIFFERENT width. The width is fixed once
    /// set (the `F32_BLOB(n)` index is built for exactly one `n`); honoring a
    /// second width would create/query rows the existing index cannot match.
    /// Loud reject rather than a silent last-writer-wins (no mixed
    /// dimensions).
    #[error(
        "vector index already configured at width {existing}, cannot reconfigure to {requested} \
         (the F32_BLOB width is fixed once set)"
    )]
    VectorDimReconfigured {
        /// The width already latched by a prior `configure_embedding_dim`.
        existing: u32,
        /// The conflicting width the second call requested.
        requested: u32,
    },

    /// [`LibsqlStorage::configure_vector_index`] was called again with a
    /// DIFFERENT declaration; the index shape is shared by every clone.
    #[error("vector index already declared as {existing:?}, cannot redeclare as {requested:?}")]
    VectorIndexReconfigured {
        /// The declaration already latched.
        existing: VectorIndexDeclaration,
        /// The conflicting declaration requested.
        requested: VectorIndexDeclaration,
    },

    /// An approximate search reached a corpus with no ANN index: approximate
    /// search is undeclared for it, or its declaring handle has not yet run
    /// `ensure_schema`. Never answered by a silent exact scan.
    #[error(
        "approximate vector search needs the ANN index, which this corpus does not have: declare \
         search.vector.mode = \"approximate\" with its index parameters and reopen"
    )]
    VectorIndexAbsent,

    /// Lock contention outlived the declared [`WriteContention`] budget. The
    /// write's outcome relative to its rivals is UNKNOWN, which is why this is
    /// not a `CasDrift`: drift is only reported once the gate has actually read
    /// the rival's committed state.
    #[error("write lock still contended after {attempts} attempt(s): {source}")]
    WriteContention {
        /// Attempts made, equal to the declared `max_attempts`.
        attempts: u32,
        /// The last lock failure SQLite reported.
        #[source]
        source: BackendError,
    },

    /// A rival held the write lock and this store has NO declared
    /// [`WriteContention`], so it neither waited nor retried: the store has no
    /// bound of its own to choose.
    #[error(
        "write lock contended and no write contention policy is declared (configure_write_contention was never called): {source}"
    )]
    WriteContentionUndeclared {
        /// The lock failure SQLite reported.
        #[source]
        source: BackendError,
    },

    /// A [`WriteContention`] declaration that describes no coherent policy.
    #[error("invalid write contention declaration: {detail}")]
    InvalidWriteContention {
        /// Which rule the declaration broke.
        detail: String,
    },

    /// [`LibsqlStorage::configure_write_contention`] was called again with a
    /// DIFFERENT policy. The busy timeout lives on the shared connection, so a
    /// second policy would silently rewrite every clone's wait bound.
    #[error(
        "write contention already configured as {existing:?}, cannot reconfigure to {requested:?}"
    )]
    WriteContentionReconfigured {
        /// The policy already latched.
        existing: WriteContention,
        /// The conflicting policy requested.
        requested: WriteContention,
    },

    /// [`crate::vector::LibsqlStorage::ensure_vector_schema`] opened a database
    /// whose EXISTING `node_embeddings` table was built for a `F32_BLOB(n)`
    /// width that differs from the width this store is now configured for.
    /// Silently re-creating the table or writing mixed-width rows into it would
    /// corrupt the ANN index (never a silent re-create / mixed
    /// index), so this fails LOUD naming both widths; the operator must open at
    /// the matching width or migrate the corpus deliberately.
    #[error(
        "existing node_embeddings vector index has width {existing}, but this store is configured \
         for {configured} (no silent re-create; open at the matching width or migrate)"
    )]
    VectorDimMismatch {
        /// The `F32_BLOB(n)` width parsed from the on-disk table DDL.
        existing: usize,
        /// The width this store was configured for.
        configured: usize,
    },

    /// [`crate::vector::LibsqlStorage::ensure_vector_schema`] found a
    /// `node_embeddings` table that PHYSICALLY EXISTS (a `sqlite_master` row)
    /// but whose `embedding` COLUMN width could not be parsed from its on-disk
    /// DDL — no `embedding` column, or a column type this adapter does not
    /// recognize as `F32_BLOB(n)` / `FLOAT32(n)`. A present-but-unparseable
    /// table is a DRIFTED / foreign schema; treating it as "absent" would
    /// silently `CREATE TABLE IF NOT EXISTS`-reuse it and advertise the
    /// configured width over an UNKNOWN physical layout (the mixed-width / drift
    /// bypass — an auxiliary vector column ahead of `embedding`, or a mangled
    /// type). Fails LOUD, naming the DDL, so the operator migrates deliberately;
    /// NEVER a silent absence, NEVER a first-vector-type-anywhere guess.
    #[error(
        "node_embeddings table exists but its embedding column width is unparseable \
         (drifted/foreign schema); refusing to reuse it under the configured width: {ddl}"
    )]
    VectorSchemaUnparseable {
        /// The on-disk `CREATE TABLE` DDL that carried no parseable `embedding`
        /// column width, for the operator's migration decision.
        ddl: String,
    },

    /// A vector op (`top_k` / `upsert_node_embedding`) ran on a store whose
    /// width IS configured — so [`crate::LibsqlStorage::vector`] truthfully
    /// probes `Some` — yet whose `node_embeddings` DDL was NEVER rendered:
    /// [`configure_embedding_dim`](crate::LibsqlStorage::configure_embedding_dim)
    /// ran AFTER [`ensure_schema`](crate::LibsqlStorage::ensure_schema), which
    /// (vector-less at the time) created no table. Detected PROACTIVELY from
    /// `sqlite_master` (never by string-matching libsql's untyped "no such
    /// table") so the configure-after-ensure footgun fails LOUD as an
    /// actionable, downcastable variant guiding a re-`ensure_schema`, instead of
    /// surfacing an opaque `Backend`-wrapped driver error. Reads through the
    /// `Storage::vector` capability probe never provoke this on a
    /// configure-BEFORE-ensure store (the DDL ran); it guards the ordering the
    /// probe cannot express.
    #[error(
        "vector schema missing: configure_embedding_dim ran after ensure_schema (the F32_BLOB \
         index was never created) — re-run ensure_schema to render the node_embeddings DDL"
    )]
    VectorSchemaMissing,

    /// [`crate::vector::LibsqlStorage::ensure_vector_schema`] tried to migrate a
    /// PRE-WG6 `node_embeddings` table (one shaped before the version-window
    /// columns existed) to the versioned schema, but found DUPLICATE
    /// `(scope_kind, artifact_id, branch, node_id)` identities that cannot
    /// collapse onto the single committed backfill snapshot without losing an
    /// embedding — a DRIFTED / foreign table shape (a well-formed pre-WG6 table's
    /// PK forbids duplicate identities, so the injective backfill is guaranteed
    /// there). Fails LOUD naming the collision count (NO SILENT CAPS), never a
    /// silent last-writer-wins backfill that drops a vector.
    #[error(
        "cannot migrate node_embeddings to the versioned (WG6) schema: {duplicates} duplicate \
         node identities would collide on the backfill snapshot (drifted/foreign table); \
         migrate deliberately"
    )]
    VectorMigrationBackfillConflict {
        /// How many `(scope,artifact,branch,node_id)` identities carry more than
        /// one row — the impossible-backfill collisions the operator must resolve.
        duplicates: usize,
    },

    /// [`crate::vector::LibsqlStorage::ensure_vector_schema`] found a
    /// `node_embeddings` table carrying SOME but not ALL of the WG6 versioned
    /// shape (`version_start` NOT NULL IN the PK + nullable `version_end`) — a
    /// PARTIAL / drifted migration. The completeness probe checks the FULL shape,
    /// not just `version_start` presence: a table with `version_start` yet no
    /// `version_end` (or with `version_start` OUTSIDE the PK) is neither a clean
    /// pre-WG6 table to migrate nor a fully-migrated one to reuse. Accepting it
    /// (the old `version_start`-only probe) let `top_k` / the superseding upsert
    /// reference a missing `version_end` and fail at RUNTIME. Fails LOUD naming
    /// exactly what the full WG6 shape is missing (NO SILENT CAPS),
    /// so the operator migrates deliberately rather than hitting an opaque
    /// query-time error.
    #[error(
        "node_embeddings has a PARTIAL WG6 versioned shape (missing: {missing}); refusing to \
         accept-then-fail-at-runtime — migrate the table to the full versioned shape deliberately"
    )]
    VectorSchemaPartialWg6 {
        /// Which piece(s) of the full WG6 shape the on-disk table lacks
        /// (`version_end column`, `version_start in PRIMARY KEY`, …), for the
        /// operator's migration decision.
        missing: String,
    },

    /// `node_embeddings` carries a `facet` column that is not part of its
    /// primary key. Such a table cannot hold a content and a summary window
    /// for one node at one snapshot, and rebuilding it would have to guess
    /// which of its rows collide, so it is refused rather than reused.
    #[error(
        "node_embeddings has a facet column outside its PRIMARY KEY; refusing to reuse or \
         rebuild it — migrate the table to the faceted shape deliberately"
    )]
    VectorSchemaFacetOutsideKey,

    /// [`crate::vector::LibsqlStorage::upsert_node_embedding`] was asked to file
    /// an embedding under a `(scope, node_id)` identity that has NO row in the
    /// `nodes` table (any window). An embedding is a DERIVED side-index OF a
    /// graph node; filing one under an identity the graph does not contain (a
    /// caller typo swapping ids/scopes) would let a scoped `top_k` surface a
    /// PHANTOM hit that `get_node(scope, id)` can never resolve (the AF8
    /// coherence class). Verified INSIDE the upsert's write transaction so a
    /// concurrent node eviction cannot race the guard. LOUD zero-write reject,
    /// never a silently-orphaned embedding.
    #[error("cannot embed unknown node {id} in scope {scope:?}: no such node exists in the graph")]
    EmbeddingForUnknownNode {
        /// The scope the missing identity was keyed under.
        scope: Scope,
        /// The node id that has no row in `nodes`.
        id: NodeId,
    },

    /// [`crate::vector::LibsqlStorage::upsert_node_embedding`] was asked to write
    /// an embedding at a snapshot STRICTLY EARLIER than the identity's currently-
    /// open (HEAD) embedding row's `version_start` — a stale / out-of-order
    /// writer (DL-92). The open row is NEWER than the incoming snapshot, so
    /// overwriting it in place would let a late-arriving earlier-snapshot embed
    /// CLOBBER the newer HEAD vector. Forward-only: a strictly-earlier snapshot is
    /// a LOUD zero-write reject (the write txn is rolled back, never an in-place
    /// clobber); an EQUAL snapshot is a legitimate idempotent re-embed (overwrite
    /// in place, window unchanged); a strictly-LATER snapshot opens a fresh window
    /// closing the prior one. Names BOTH bands (`open` HEAD vs `attempted` stale)
    /// so the caller sees exactly why the order was rejected.
    #[error(
        "cannot embed node {id} at snapshot {attempted}: an embedding is already open at the \
         later snapshot {open} (forward-only embeddings; a strictly-earlier snapshot must not \
         clobber the newer HEAD vector, DL-92)"
    )]
    EmbeddingSnapshotNotForward {
        /// The node id whose open embedding row is newer than `attempted`.
        id: NodeId,
        /// The currently-open (HEAD) embedding row's `version_start` band.
        open: i64,
        /// The strictly-earlier snapshot band the stale writer attempted.
        attempted: i64,
    },

    /// [`crate::search::LibsqlStorage::search`] was asked to filter by
    /// [`hylla_model::SearchQuery::language`], but this adapter's `nodes`
    /// schema (`crate::schema`) carries no `language` column to filter on
    /// yet. Rather than silently ignoring the facet and returning
    /// every-language results (the exact silent-cap failure class forbidden
    /// for a filter parameter that exists specifically to
    /// narrow results), this is rejected loudly so a caller relying on the
    /// filter cannot mistake an unfiltered result set for a filtered one.
    #[error(
        "search language filter {language:?} is not yet supported by this adapter (no language column on `nodes`)"
    )]
    UnsupportedLanguageFilter {
        /// The language facet the caller requested.
        language: String,
    },
}

impl From<LibsqlError> for hylla_storage::StorageError {
    /// Converts this adapter's typed errors into the storage-port's typed
    /// errors, preserving the variants callers can meaningfully branch on
    /// (including `ArtifactNotFound`, `Validation`, and
    /// `EmbeddingNonFinite`) and wrapping everything else opaquely in
    /// `Backend` — the same "callers branch on variant, adapters don't invent
    /// their own error type the port has to know about"
    /// contract `hylla_storage::StorageError`'s own doc comment describes.
    fn from(err: LibsqlError) -> Self {
        match err {
            LibsqlError::ArtifactNotFound(r) => hylla_storage::StorageError::ArtifactNotFound(r),
            LibsqlError::Validation(e) => hylla_storage::StorageError::Validation(e),
            LibsqlError::NodeNotFound { scope, id } => {
                hylla_storage::StorageError::NodeNotFound { scope, id }
            }
            LibsqlError::CasDrift { id, cause, detail } => {
                hylla_storage::StorageError::CasDrift { id, cause, detail }
            }
            LibsqlError::EmbeddingNonFinite {
                node_id,
                index,
                bits,
            } => hylla_storage::StorageError::EmbeddingNonFinite {
                node_id,
                index,
                bits,
            },
            LibsqlError::DuplicateBatchIdentity { id, detail } => {
                hylla_storage::StorageError::DuplicateBatchIdentity { id, detail }
            }
            LibsqlError::SnapshotVersionConflict { artifact, snapshot } => {
                hylla_storage::StorageError::SnapshotVersionConflict { artifact, snapshot }
            }
            LibsqlError::SnapshotVersionNotCommitted { artifact, snapshot } => {
                hylla_storage::StorageError::SnapshotVersionNotCommitted { artifact, snapshot }
            }
            LibsqlError::SnapshotVersionSchemeMissing { artifact, snapshot } => {
                hylla_storage::StorageError::SnapshotVersionSchemeMissing { artifact, snapshot }
            }
            LibsqlError::IngestCheckpointCorrupt { artifact, detail } => {
                hylla_storage::StorageError::IngestCheckpointCorrupt { artifact, detail }
            }
            LibsqlError::IngestPayloadVersionUnsupported {
                artifact,
                candidate,
                found,
                expected,
            } => hylla_storage::StorageError::IngestPayloadVersionUnsupported {
                artifact,
                candidate,
                found,
                expected,
            },
            LibsqlError::IngestHeadDrift {
                artifact,
                expected,
                actual,
            } => hylla_storage::StorageError::IngestHeadDrift {
                artifact,
                expected,
                actual,
            },
            LibsqlError::IngestMutationEpochDrift {
                artifact,
                expected,
                actual,
            } => hylla_storage::StorageError::IngestMutationEpochDrift {
                artifact,
                expected,
                actual,
            },
            LibsqlError::MutationEpochDrift {
                scope,
                expected,
                actual,
            } => hylla_storage::StorageError::MutationEpochDrift {
                scope,
                expected,
                actual,
            },
            LibsqlError::IngestUnpublishedStateDrift {
                artifact,
                expected_head,
                actual_max,
            } => hylla_storage::StorageError::IngestUnpublishedStateDrift {
                artifact,
                expected_head,
                actual_max,
            },
            LibsqlError::ArtifactMutationBlockedByIngest {
                artifact,
                active_candidate,
                operation,
            } => hylla_storage::StorageError::ArtifactMutationBlockedByIngest {
                artifact,
                active_candidate,
                operation,
            },
            LibsqlError::ArtifactMutationEpochOverflow { artifact, current } => {
                hylla_storage::StorageError::ArtifactMutationEpochOverflow { artifact, current }
            }
            LibsqlError::IngestInProgress {
                artifact,
                active_candidate,
                requested_candidate,
            } => hylla_storage::StorageError::IngestInProgress {
                artifact,
                active_candidate,
                requested_candidate,
            },
            LibsqlError::IngestDigestConflict {
                artifact,
                candidate,
                expected_digest,
                actual_digest,
            } => hylla_storage::StorageError::IngestDigestConflict {
                artifact,
                candidate,
                expected_digest,
                actual_digest,
            },
            LibsqlError::IngestStateConflict {
                artifact,
                candidate,
                expected,
                actual,
            } => hylla_storage::StorageError::IngestStateConflict {
                artifact,
                candidate,
                expected,
                actual,
            },
            LibsqlError::IngestWorkingStateDrift {
                artifact,
                rows,
                band,
            } => hylla_storage::StorageError::IngestWorkingStateDrift {
                artifact,
                rows,
                band,
            },
            LibsqlError::IngestNothingToAbandon {
                artifact,
                requested_candidate,
            } => hylla_storage::StorageError::IngestNothingToAbandon {
                artifact,
                requested_candidate,
            },
            LibsqlError::WorkingAdvance { id, conflict } => {
                hylla_storage::StorageError::WorkingAdvance { id, conflict }
            }
            LibsqlError::WorkingEdgeAdvance {
                from,
                to,
                edge_family,
                relation_kind,
                conflict,
            } => hylla_storage::StorageError::WorkingEdgeAdvance {
                from,
                to,
                edge_family,
                relation_kind,
                conflict,
            },
            LibsqlError::WorkingAdvanceEmptySet => {
                hylla_storage::StorageError::WorkingAdvanceEmptySet
            }
            LibsqlError::WorkingBandApply { version_start } => {
                hylla_storage::StorageError::WorkingBandApply { version_start }
            }
            LibsqlError::ArtifactAdvanceWorkingBand { candidate } => {
                hylla_storage::StorageError::ArtifactAdvanceWorkingBand { candidate }
            }
            LibsqlError::PromoteBandInvalid { band } => {
                hylla_storage::StorageError::PromoteBandInvalid { band }
            }
            LibsqlError::PromoteBandLeapfrog { band, session_band } => {
                hylla_storage::StorageError::PromoteBandLeapfrog { band, session_band }
            }
            LibsqlError::DuplicateGitHash {
                artifact,
                git_hash,
                existing_snapshot,
            } => hylla_storage::StorageError::DuplicateGitHash {
                artifact,
                git_hash,
                existing_snapshot,
            },
            other => hylla_storage::StorageError::Backend(Box::new(other)),
        }
    }
}

/// The embedded libsql-backed storage adapter.
///
/// Wraps a single [`libsql::Connection`], a cheap `Clone` over an internal
/// `Arc` (see libsql's own `Connection` doc). Every clone shares that ONE
/// connection and one write gate, so mutating operations serialize for their
/// full outer transaction/statement sequence and cannot interleave through
/// aliases of this handle, and reads take the same gate so none runs inside
/// another task's open transaction. Independently opened stores retain independent
/// gates; SQLite/libsql remains the concurrency authority between those
/// distinct connections.
#[derive(Clone)]
pub struct LibsqlStorage {
    pub(crate) conn: Connection,
    /// Serializes complete write operations, and every read statement, across
    /// clones that alias `conn`. This is deliberately per constructed store,
    /// not process-global.
    pub(crate) write_gate: Arc<Mutex<()>>,
    /// The CONFIGURED vector-index dimensionality (`F32_BLOB(n)` width), or
    /// unset. Dim is a PARAMETER supplied via
    /// [`configure_embedding_dim`](Self::configure_embedding_dim) BEFORE
    /// schema creation — never a hardcoded constant (dim-as-parameter ruling
    /// DL-88/89; the old hardcoded `vector`-module width constant of 8 is
    /// gone). Unset =
    /// honestly vector-LESS: [`ensure_vector_schema`](Self::ensure_vector_schema)
    /// creates no `node_embeddings` table and [`Storage::vector`] probes `None`
    /// (Nebula seam — a caller tolerating vector-less adapters gets the truthful
    /// answer, not a silent default width). `Arc<OnceLock>` so the width is
    /// shared across the cheap `Clone`s that alias the one `Connection` (a
    /// `configure` on any handle is seen by every clone) and set exactly once
    /// (a re-configure to a DIFFERENT width fails loud — see the setter).
    pub(crate) embedding_dim: Arc<OnceLock<NonZeroU32>>,
    /// The DECLARED lock-contention policy, shared by every clone because the
    /// busy timeout it sets lives on the one shared `Connection`. Unset = no
    /// wait and no retry, and contention is reported as
    /// [`LibsqlError::WriteContentionUndeclared`].
    pub(crate) write_contention: Arc<OnceLock<WriteContention>>,
    /// The DECLARED vector index, shared by every clone. Unset = no index is
    /// created and an existing one is left as found.
    pub(crate) vector_index: Arc<OnceLock<VectorIndexDeclaration>>,
}

impl LibsqlStorage {
    /// Opens a purely in-memory database — the fast test tier's substrate
    /// (SPEC "embedded libsql should be in-process-testable without Docker").
    /// Nothing survives past the returned value being dropped.
    ///
    /// The vector-index width is UNSET until
    /// [`configure_embedding_dim`](Self::configure_embedding_dim); an
    /// unconfigured store is vector-less by construction.
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] if libsql fails to open the
    /// in-memory database or establish a connection.
    pub async fn open_in_memory() -> Result<Self, LibsqlError> {
        let db = Builder::new_local(":memory:").build().await?;
        let conn = db.connect()?;
        Ok(Self {
            conn,
            write_gate: Arc::new(Mutex::new(())),
            embedding_dim: Arc::new(OnceLock::new()),
            write_contention: Arc::new(OnceLock::new()),
            vector_index: Arc::new(OnceLock::new()),
        })
    }

    /// Opens (creating if absent) a local on-disk database file.
    ///
    /// Another process may hold the same file, so a deployment declares its
    /// lock-wait and retry policy through
    /// [`configure_write_contention`](Self::configure_write_contention) before
    /// writing; until then a rival's lock is refused at once as
    /// [`LibsqlError::WriteContentionUndeclared`].
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] if libsql fails to open the database
    /// file or establish a connection.
    pub async fn open_local(path: impl AsRef<Path>) -> Result<Self, LibsqlError> {
        let db = Builder::new_local(path).build().await?;
        let conn = db.connect()?;
        Ok(Self {
            conn,
            write_gate: Arc::new(Mutex::new(())),
            embedding_dim: Arc::new(OnceLock::new()),
            write_contention: Arc::new(OnceLock::new()),
            vector_index: Arc::new(OnceLock::new()),
        })
    }

    /// Latches the DECLARED vector index, BEFORE
    /// [`ensure_schema`](Self::ensure_schema) converges the corpus to it. Same
    /// declaration again is idempotent.
    ///
    /// # Errors
    /// [`LibsqlError::VectorIndexReconfigured`] for a different declaration.
    pub fn configure_vector_index(
        &self,
        declared: VectorIndexDeclaration,
    ) -> Result<(), LibsqlError> {
        let latched = *self.vector_index.get_or_init(|| declared);
        if latched != declared {
            return Err(LibsqlError::VectorIndexReconfigured {
                existing: latched,
                requested: declared,
            });
        }
        Ok(())
    }

    /// The declared vector index, or `None` when this handle declared none.
    #[must_use]
    pub fn vector_index(&self) -> Option<VectorIndexDeclaration> {
        self.vector_index.get().copied()
    }

    /// Latches the DECLARED contention policy and sets the connection's busy
    /// timeout from it. Same policy again is idempotent.
    ///
    /// # Errors
    /// [`LibsqlError::WriteContentionReconfigured`] for a different policy;
    /// [`LibsqlError::Backend`] if libsql refuses the busy timeout.
    pub fn configure_write_contention(&self, policy: WriteContention) -> Result<(), LibsqlError> {
        let latched = *self.write_contention.get_or_init(|| policy);
        if latched != policy {
            return Err(LibsqlError::WriteContentionReconfigured {
                existing: latched,
                requested: policy,
            });
        }
        self.conn.busy_timeout(policy.busy_timeout())?;
        Ok(())
    }

    /// The declared contention policy, or `None` when undeclared — so a host
    /// can prove it wired its declaration rather than assume it.
    #[must_use]
    pub fn write_contention(&self) -> Option<WriteContention> {
        self.write_contention.get().copied()
    }

    /// Acquires this connection's clone-shared write gate.
    ///
    /// Outer mutating entry points acquire exactly once and keep the guard
    /// across their entire statement sequence or transaction. Helpers that
    /// run inside a caller-owned transaction must never acquire it again.
    pub(crate) async fn lock_write(&self) -> MutexGuard<'_, ()> {
        self.write_gate.lock().await
    }

    /// Acquires the SAME gate for a read.
    ///
    /// Transaction state belongs to the one raw connection every clone shares,
    /// so an ungated statement runs INSIDE another task's open transaction and
    /// sees its half-written rows. A second connection would isolate reads but
    /// cannot share a `:memory:` database, and under the rollback journal its
    /// shared lock would turn in-process reads into lock contention for writers.
    /// Readers wait out an open write instead; SQLite serializes statements on
    /// one connection regardless, so the gate costs no read parallelism.
    ///
    /// Held for the whole of a bounded read. Never acquire it inside a region
    /// already holding it: the gate is not reentrant.
    pub(crate) async fn lock_read(&self) -> MutexGuard<'_, ()> {
        self.write_gate.lock().await
    }

    /// Activates this adapter's vector capability at a CONFIGURED width `dim`,
    /// BEFORE [`ensure_vector_schema`](Self::ensure_vector_schema) /
    /// [`ensure_schema`](Self::ensure_schema) renders the `F32_BLOB(dim)` DDL.
    /// The caller resolves `dim` from config
    /// (`ModelEntry::require_embedding_dim`) — storage NEVER depends on
    /// `hylla-config`; the width crosses the seam as a plain parameter.
    ///
    /// Once set, the width is FIXED for the store's lifetime. Re-configuring
    /// the SAME width is idempotent `Ok`; re-configuring a DIFFERENT width is a
    /// LOUD [`LibsqlError::VectorDimReconfigured`] (a silently-honored second
    /// width would create/query rows at a dimension the already-built index
    /// cannot match — the exact mixed-dimension corruption).
    ///
    /// # Errors
    /// [`LibsqlError::VectorDimReconfigured`] if already configured at a
    /// different width.
    pub fn configure_embedding_dim(&self, dim: NonZeroU32) -> Result<(), LibsqlError> {
        match self.embedding_dim.get() {
            Some(existing) if *existing == dim => Ok(()),
            Some(existing) => Err(LibsqlError::VectorDimReconfigured {
                existing: existing.get(),
                requested: dim.get(),
            }),
            None => {
                // Race: another clone set it between the `get` and here. Treat a
                // concurrent SAME-width set as success, a DIFFERENT one as loud.
                match self.embedding_dim.set(dim) {
                    Ok(()) => Ok(()),
                    Err(_) => {
                        let existing = self
                            .embedding_dim
                            .get()
                            .expect("OnceLock is set after a losing set race");
                        if *existing == dim {
                            Ok(())
                        } else {
                            Err(LibsqlError::VectorDimReconfigured {
                                existing: existing.get(),
                                requested: dim.get(),
                            })
                        }
                    }
                }
            }
        }
    }

    /// The CONFIGURED vector width, or `None` when unset (vector-less).
    /// Internal read helper for the `crate::vector` DDL/guard paths.
    pub(crate) fn embedding_dim(&self) -> Option<NonZeroU32> {
        self.embedding_dim.get().copied()
    }
}

/// Wires every inherent method this crate's prior units (`schema`, `apply`,
/// `artifact`, `reads`) and this unit (`search`, `vector`) already built —
/// `ensure_schema` additionally runs the FTS5/vector DDL those units land,
/// since a caller going through the `Storage` port only ever calls this one
/// `ensure_schema`, never the module-internal `ensure_search_schema`/
/// `ensure_vector_schema` directly. `dep_drift` has no dedicated write path
/// in this adapter yet (no unit through this one has built dependency-drift
/// bookkeeping — the cross-surface JOIN is `hylla-deps`'s job, fed
/// by a future storage extension), so it honestly reports "nothing tracked
/// yet" via an empty `Vec` rather than a fabricated finding.
#[async_trait]
impl Storage for LibsqlStorage {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        LibsqlStorage::ensure_schema(self)
            .await
            .map_err(StorageError::from)
    }

    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        LibsqlStorage::upsert_artifact(self, r, m)
            .await
            .map_err(StorageError::from)
    }

    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        LibsqlStorage::get_artifact(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        LibsqlStorage::delete_artifact(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        LibsqlStorage::list_artifacts(self)
            .await
            .map_err(StorageError::from)
    }

    async fn ingest_checkpoint(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<IngestCheckpoint>, StorageError> {
        LibsqlStorage::ingest_checkpoint(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn artifact_mutation_epoch(&self, r: &ArtifactRef) -> Result<u64, StorageError> {
        LibsqlStorage::artifact_mutation_epoch(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_ingest_candidate(
        &self,
        request: IngestCandidateApply,
    ) -> Result<IngestCandidateOutcome, StorageError> {
        LibsqlStorage::apply_ingest_candidate(self, request)
            .await
            .map_err(StorageError::from)
    }

    async fn finalize_ingest_candidate(
        &self,
        request: IngestFinalize,
    ) -> Result<IngestFinalizeOutcome, StorageError> {
        LibsqlStorage::finalize_ingest_candidate(self, request)
            .await
            .map_err(StorageError::from)
    }

    async fn abandon_ingest_candidate(
        &self,
        r: &ArtifactRef,
        candidate: hylla_model::Snapshot,
    ) -> Result<IngestCheckpoint, StorageError> {
        LibsqlStorage::abandon_ingest_candidate(self, r, candidate)
            .await
            .map_err(StorageError::from)
    }

    async fn advance_artifact_latest_version(
        &self,
        r: &ArtifactRef,
        candidate: hylla_model::Snapshot,
    ) -> Result<ArtifactMeta, StorageError> {
        LibsqlStorage::advance_artifact_latest_version(self, r, candidate)
            .await
            .map_err(StorageError::from)
    }

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        LibsqlStorage::record_snapshot_version(self, r, mapping)
            .await
            .map_err(StorageError::from)
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError> {
        LibsqlStorage::snapshot_versions(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn record_external_facts(&self, facts: &[ExternalFact]) -> Result<(), StorageError> {
        LibsqlStorage::record_external_facts(self, facts)
            .await
            .map_err(StorageError::from)
    }

    async fn list_external_facts(&self, doi: &str) -> Result<Vec<ExternalFact>, StorageError> {
        LibsqlStorage::list_external_facts(self, doi)
            .await
            .map_err(StorageError::from)
    }

    async fn record_doi_binding(
        &self,
        doi: &str,
        scope: &Scope,
        node_id: &NodeId,
    ) -> Result<(), StorageError> {
        LibsqlStorage::record_doi_binding(self, doi, scope, node_id)
            .await
            .map_err(StorageError::from)
    }

    async fn doi_bindings(&self, doi: &str) -> Result<Vec<DoiBinding>, StorageError> {
        LibsqlStorage::doi_bindings(self, doi)
            .await
            .map_err(StorageError::from)
    }

    async fn record_activation(
        &self,
        ids: &[NodeId],
        snapshot: hylla_model::Snapshot,
    ) -> Result<(), StorageError> {
        LibsqlStorage::record_activation(self, ids, snapshot)
            .await
            .map_err(StorageError::from)
    }

    async fn activations(
        &self,
        ids: &[NodeId],
    ) -> Result<HashMap<NodeId, Activation>, StorageError> {
        LibsqlStorage::activations(self, ids)
            .await
            .map_err(StorageError::from)
    }

    async fn total_retrievals(&self) -> Result<u64, StorageError> {
        LibsqlStorage::total_retrievals(self)
            .await
            .map_err(StorageError::from)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        LibsqlStorage::apply(self, cs)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        LibsqlStorage::apply_cas(self, cs, expect)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        LibsqlStorage::apply_cas_forward(self, cs, expect)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_forward(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        LibsqlStorage::apply_forward(self, cs)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_forward_at_epoch(
        &self,
        cs: ChangeSet,
        expected_mutation_epoch: u64,
    ) -> Result<ApplyReport, StorageError> {
        LibsqlStorage::apply_forward_at_epoch(self, cs, expected_mutation_epoch)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_enrichment_submit(
        &self,
        changes: ChangeSet,
        expect: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, StorageError> {
        LibsqlStorage::apply_enrichment_submit(self, changes, expect, summary_embedding)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_concept_refine(
        &self,
        write: ConceptRefineWrite,
    ) -> Result<ApplyReport, StorageError> {
        LibsqlStorage::apply_concept_refine(self, write)
            .await
            .map_err(StorageError::from)
    }

    async fn advance_working(
        &self,
        req: WorkingAdvance,
    ) -> Result<WorkingAdvanceReport, StorageError> {
        LibsqlStorage::advance_working(self, req)
            .await
            .map_err(StorageError::from)
    }

    async fn advance_working_set(
        &self,
        ops: Vec<WorkingSetOp>,
    ) -> Result<Vec<WorkingAdvanceReport>, StorageError> {
        LibsqlStorage::advance_working_set(self, ops)
            .await
            .map_err(StorageError::from)
    }

    async fn max_working_seq_in_band(
        &self,
        scope: &Scope,
        id: &NodeId,
        band: i64,
    ) -> Result<Option<i64>, StorageError> {
        LibsqlStorage::max_working_seq_in_band(self, scope, id, band)
            .await
            .map_err(StorageError::from)
    }

    async fn promote_working(&self, req: PromoteWorking) -> Result<PromoteReport, StorageError> {
        LibsqlStorage::promote_working(self, req)
            .await
            .map_err(StorageError::from)
    }

    async fn reconcile_working_band(
        &self,
        r: &ArtifactRef,
        head_band: i64,
    ) -> Result<ReconcileReport, StorageError> {
        LibsqlStorage::reconcile_working_band(self, r, head_band)
            .await
            .map_err(StorageError::from)
    }

    async fn abandon_working_band(&self, r: &ArtifactRef) -> Result<AbandonReport, StorageError> {
        LibsqlStorage::abandon_working_band(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn working_band_state(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<WorkingBandState>, StorageError> {
        LibsqlStorage::working_band_state(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        LibsqlStorage::get_node(self, scope, id)
            .await
            .map_err(StorageError::from)
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        Box::pin(futures::StreamExt::map(
            LibsqlStorage::nodes(self, q),
            |r| r.map_err(StorageError::from),
        ))
    }

    // Overrides the trait's `nodes`-projecting default: this adapter can select
    // the id column itself, so a membership drain never hydrates the payload.
    fn node_ids(&self, q: NodeQuery) -> BoxStream<'_, Result<NodeId, StorageError>> {
        Box::pin(futures::StreamExt::map(
            LibsqlStorage::node_ids(self, q),
            |r| r.map_err(StorageError::from),
        ))
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        LibsqlStorage::nodes_page(self, q, limit, after)
            .await
            .map_err(StorageError::from)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        Box::pin(futures::StreamExt::map(
            LibsqlStorage::edges(self, q),
            |r| r.map_err(StorageError::from),
        ))
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        LibsqlStorage::edges_page(self, q, limit, after)
            .await
            .map_err(StorageError::from)
    }

    async fn dep_drift(&self, _r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        Ok(Vec::new())
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        LibsqlStorage::graph_head(self, scope)
            .await
            .map_err(StorageError::from)
    }

    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        LibsqlStorage::high_water(self, scope)
            .await
            .map_err(StorageError::from)
    }

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        LibsqlStorage::search(self, q)
            .await
            .map_err(StorageError::from)
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        // Capability-ACTIVATION: this adapter backs a vector index ONLY once a
        // width is configured (dim = parameter). Unconfigured = honestly
        // vector-less (`None`), never a silent default-width index — a caller
        // tolerating vector-less adapters (Nebula seam) gets the truthful probe.
        if self.embedding_dim().is_some() {
            Some(self)
        } else {
            None
        }
    }
}

/// Renders a [`Scope`] as its storage columns: `(scope_kind, artifact_id,
/// branch)`.
///
/// Corpus scope has no artifact identity, so its `artifact_id`/`branch`
/// columns are the empty string rather than `NULL` — this keeps the
/// composite `PRIMARY KEY`/index columns non-nullable, which SQLite (and
/// therefore libsql) needs for `PRIMARY KEY` uniqueness to behave as
/// expected (a `NULL` column never compares equal to itself under SQL
/// semantics, which would silently break identity-triple collapsing for
/// concept nodes).
pub(crate) fn scope_columns(scope: &Scope) -> (&'static str, &str, &str) {
    match scope {
        Scope::Artifact(r) => ("artifact", r.artifact_id.as_str(), r.branch.as_str()),
        Scope::Corpus => ("corpus", "", ""),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use hylla_model::Snapshot;
    use libsql::TransactionBehavior;
    use pretty_assertions::assert_eq;
    use tokio::sync::oneshot;
    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn open_in_memory_succeeds_and_is_usable() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        // A fresh in-memory connection can run an arbitrary statement —
        // proves the connection is live, not just constructed.
        storage
            .conn
            .execute("CREATE TABLE probe (x INTEGER)", ())
            .await
            .expect("probe table");
    }

    #[tokio::test]
    async fn clone_write_waits_for_another_tasks_open_transaction_then_completes() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");

        let first = storage.clone();
        let second = storage.clone();
        let (opened_tx, opened_rx) = oneshot::channel();
        let (release_tx, release_rx) = oneshot::channel();

        let first_task = tokio::spawn(async move {
            let _write_guard = first.lock_write().await;
            let tx = first
                .conn
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .await
                .expect("first transaction");
            tx.execute(
                "INSERT INTO artifacts
                    (artifact_id, branch, display_name, latest_version)
                 VALUES ('first', 'main', 'first', 1)",
                (),
            )
            .await
            .expect("first write");
            opened_tx.send(()).expect("announce open transaction");
            release_rx.await.expect("release first transaction");
            tx.commit().await.expect("commit first transaction");
        });
        timeout(Duration::from_secs(5), opened_rx)
            .await
            .expect("first transaction opens")
            .expect("first transaction announces open");

        let (attempted_tx, attempted_rx) = oneshot::channel();
        let second_task = tokio::spawn(async move {
            attempted_tx.send(()).expect("announce second attempt");
            let artifact = ArtifactRef::new("second", "main").expect("artifact");
            let meta = ArtifactMeta {
                display_name: "second".to_owned(),
                latest_version: Snapshot::new(2),
                split_label: None,
                structural_only: false,
            };
            second.upsert_artifact(&artifact, &meta).await
        });
        timeout(Duration::from_secs(5), attempted_rx)
            .await
            .expect("second task starts")
            .expect("second task announces attempt");

        let mut second_task = Box::pin(second_task);
        assert!(
            timeout(Duration::from_millis(100), second_task.as_mut())
                .await
                .is_err(),
            "a clone write must remain behind the gate while the first transaction is open"
        );

        release_tx.send(()).expect("release first writer");
        timeout(Duration::from_secs(5), first_task)
            .await
            .expect("first writer completes")
            .expect("first writer task succeeds");
        timeout(Duration::from_secs(5), second_task.as_mut())
            .await
            .expect("second writer completes after release")
            .expect("second writer task succeeds")
            .expect("second write succeeds");

        let artifacts = storage.list_artifacts().await.expect("list artifacts");
        assert_eq!(artifacts.len(), 2);
    }

    #[tokio::test]
    async fn independently_opened_stores_do_not_share_a_write_gate() {
        let first = LibsqlStorage::open_in_memory().await.expect("first");
        let second = LibsqlStorage::open_in_memory().await.expect("second");
        let _first_guard = first.lock_write().await;

        let _second_guard = timeout(Duration::from_millis(100), second.lock_write())
            .await
            .expect("independent store has an independent gate");
    }

    #[test]
    fn scope_columns_artifact_scope() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let scope = Scope::Artifact(artifact);
        let (kind, id, branch) = scope_columns(&scope);
        assert_eq!(kind, "artifact");
        assert_eq!(id, "github.com/me/foo");
        assert_eq!(branch, "main");
    }

    /// `LibsqlError`'s `Display` is the SECOND renderer of the abandon remedy,
    /// and the operator pastes what it prints. Two hand-kept copies of one
    /// operator instruction is how an unrunnable spelling once survived a fix,
    /// so the assertion is byte identity with the PORT's function: whatever the
    /// port's own hostile-key and control-byte oracles prove about that string
    /// then holds here too, and a second literal cannot appear unobserved.
    #[test]
    fn checkpoint_version_refusal_renders_the_ports_remedy_for_a_hostile_key() {
        for artifact in [
            ArtifactRef {
                artifact_id: "github.com/me/foo bar;touch pwned".into(),
                branch: "de'v\"$(id)`id`".into(),
            },
            ArtifactRef {
                artifact_id: "github.com/me/foo\u{0}bar".into(),
                branch: "main".into(),
            },
            ArtifactRef {
                artifact_id: "github.com/me/foo".into(),
                branch: "ma\nin".into(),
            },
            ArtifactRef {
                artifact_id: "github.com/me/foo".into(),
                branch: "ma\u{7f}in".into(),
            },
        ] {
            let rendered = LibsqlError::IngestPayloadVersionUnsupported {
                artifact: artifact.clone(),
                candidate: 3_000_000,
                found: 9,
                expected: 1,
            }
            .to_string();
            let (_, remedy) = rendered
                .rsplit_once("remedy: ")
                .expect("refusal renders a remedy");
            assert_eq!(
                remedy,
                hylla_storage::error::abandon_ingest_remedy(&artifact, 3_000_000),
                "adapter drifted from the port's one remedy"
            );
            assert!(
                !remedy.bytes().any(|b| b < 0x20 || b == 0x7f),
                "control byte reached the pasteable remedy: {remedy:?}"
            );
        }
    }

    #[test]
    fn scope_columns_corpus_scope_is_empty_strings() {
        let (kind, id, branch) = scope_columns(&Scope::Corpus);
        assert_eq!(kind, "corpus");
        assert_eq!(id, "");
        assert_eq!(branch, "");
    }
}
