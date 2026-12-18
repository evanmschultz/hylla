//! Embedded (SQLite) storage adapter for Hylla — the primary, no-Docker
//! backend.
//!
//! [`SqliteStorage`] holds each capability as an inherent method in its own
//! module — the atomic `apply(ChangeSet)` write and artifact bookkeeping, the
//! reads (`get_node`, cursor-drained `nodes`/`edges` streams, explicit-`limit`
//! pages) and `search` — and the one `impl Storage for SqliteStorage` block
//! below delegates to them, so each trait method has a single implementation.
//! Two methods are not delegations: `vector` hands out this adapter as the
//! vector index only once an embedding width is configured, and `dep_drift`
//! returns an empty list because this adapter tracks no dependency drift.

pub mod activation;
pub mod advance;
pub mod apply;
pub mod artifact;
pub mod artifact_mutation;
#[cfg(test)]
mod baseline_tests;
mod board_embed_failed;
mod board_embed_generation;
mod board_embed_guard;
mod board_embed_publish;
mod board_embed_queue;
mod board_embed_state;
mod board_embedding_settings;
mod board_text;
mod conn;
pub mod contention;
pub mod cursor;
mod distance;
mod edge_rows;
mod embedding_rows;
mod entry_search;
pub mod external_facts;
mod head_counts;
pub mod ingest_checkpoint;
mod journal_mode;
#[cfg(test)]
mod layout_statement_tests;
mod lean_write;
pub mod mapping;
mod node_rows;
#[cfg(test)]
mod open_end_tests;
pub mod page;
pub mod promote;
pub mod reads;
pub mod reconcile;
pub mod schema;
#[cfg(test)]
mod schema_probe_tests;
pub mod search;
pub mod snapshot_time;
mod text;
pub mod vector;
mod visit_graph;
mod window;
mod work_embedding_jobs;
mod writer_cache;
pub use board_embed_failed::BoardEmbedFailed;
pub use board_embed_generation::{BoardEmbedClosePage, BoardEmbedFillPage, BoardEmbedGeneration};
pub use board_embed_publish::{
    BOARD_EMBED_PARKED_MS, BoardEmbedPieceFailure, BoardEmbedPublished, BoardEmbedSetAside,
    BoardEmbedSetAsideCounts,
};
pub use board_embed_queue::{BoardEmbedCounts, BoardEmbedWaiting};
pub use board_embed_state::{
    BoardEmbedClock, BoardEmbedFence, BoardEmbedFenceLost, BoardEmbedPhase, BoardEmbedRefused,
    BoardEmbedResult, BoardEmbedState,
};
pub use board_embedding_settings::{BoardEmbeddingPublicationError, BoardEmbeddingSettings};
pub use board_text::BOARD_TEXT_KINDS;
pub use work_embedding_jobs::BoardEmbeddingPublication;
mod work_notices;
pub use lean_write::{LeanItem, LeanItemState};
pub use work_notices::WorkNoticeRow;
mod work_changes;
mod work_receipts;
#[cfg(test)]
mod write_cost_tests;

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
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
    EdgeLabelCount, ExternalFact, GraphEdgeRow, GraphHead, GraphNodeRow, IngestCandidateApply,
    IngestCandidateOutcome, IngestCheckpoint, IngestCheckpointState, IngestDigest, IngestFinalize,
    IngestFinalizeOutcome, NodeKindCount, PromoteReport, PromoteWorking, ReconcileReport,
    SnapshotVersion, Storage, StorageError, VectorIndex, WorkingAdvance, WorkingAdvanceConflict,
    WorkingAdvanceReport, WorkingBandState, WorkingSetOp,
};
use thiserror::Error;

use crate::conn::Conn;
pub use contention::WriteContention;
pub use distance::vector_score;
pub use hylla_sqlite::contention::RetrySnapshot;
pub use hylla_storage::{BoardFormat, WORK_FORMAT_COMPACT, WORK_FORMAT_LEAN};
pub use journal_mode::JournalModeKept;
pub use vector::{EmbeddingSweepWarning, RefusedEmbeddingRow};

/// What kind of fault the database file itself has, read from SQLite's
/// result code, so a person can be told in plain words what is wrong without
/// anyone reading the driver's message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreFault {
    /// The file, or its folder, cannot be written.
    ReadOnly,
    /// The disk holding it is full.
    Full,
    /// The file cannot be opened.
    CannotOpen,
    /// The file is damaged, or is not a database.
    Damaged,
    /// Reading or writing the disk failed.
    Disk,
}

impl StoreFault {
    /// The fault SQLite's primary result `code` names, if it names one.
    fn of_primary(code: i32) -> Option<Self> {
        // SQLite's primary result codes, from its C API.
        const SQLITE_PERM: i32 = 3;
        const SQLITE_READONLY: i32 = 8;
        const SQLITE_IOERR: i32 = 10;
        const SQLITE_CORRUPT: i32 = 11;
        const SQLITE_FULL: i32 = 13;
        const SQLITE_CANTOPEN: i32 = 14;
        const SQLITE_NOTADB: i32 = 26;
        match code {
            SQLITE_PERM | SQLITE_READONLY => Some(Self::ReadOnly),
            SQLITE_FULL => Some(Self::Full),
            SQLITE_CANTOPEN => Some(Self::CannotOpen),
            SQLITE_CORRUPT | SQLITE_NOTADB => Some(Self::Damaged),
            SQLITE_IOERR => Some(Self::Disk),
            _ => None,
        }
    }
}

impl SqliteError {
    /// The fault in the database file this error reports, if it is one.
    #[must_use]
    pub fn store_fault(&self) -> Option<StoreFault> {
        match self {
            Self::Backend(source) => source
                .code()
                .and_then(|code| StoreFault::of_primary(code.primary)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod store_fault_tests {
    use super::*;

    /// A write to a database SQLite opened read-only is named as such from
    /// its code, and a fault of another kind is not.
    #[test]
    fn a_write_to_a_read_only_database_is_a_read_only_fault() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("store.db");
        rusqlite::Connection::open(&path)
            .expect("create")
            .execute_batch("CREATE TABLE t (v INTEGER)")
            .expect("table");
        let read_only = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open read-only");
        let refused = SqliteError::from(
            read_only
                .execute("INSERT INTO t VALUES (1)", [])
                .expect_err("a read-only database refuses a write"),
        );
        assert_eq!(
            refused.store_fault(),
            Some(StoreFault::ReadOnly),
            "{refused}"
        );
        // The control: a statement that is wrong, on a database that can be
        // written, names no fault in the file.
        let wrong = SqliteError::from(
            rusqlite::Connection::open(&path)
                .expect("open")
                .execute("INSERT INTO missing VALUES (1)", [])
                .expect_err("no such table"),
        );
        assert_eq!(wrong.store_fault(), None, "{wrong}");
    }
}

/// Which vector search the operator declared for this corpus.
///
/// This adapter answers exact search only. The approximate declaration stays
/// expressible so a host can pass on what its operator declared and have it
/// refused by type, rather than drop it and serve exact results under a
/// declaration that asked for something else.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VectorIndexDeclaration {
    /// Every open vector in scope is scored: no index, nothing omitted.
    Exact,
    /// An approximate index with these parameters. Refused with
    /// [`SqliteError::ApproximateSearchUnavailable`].
    Approximate(hylla_model::AnnIndexParams),
}

/// The SQLite driver's own failure, sealed.
///
/// Naming the driver's error type in a public variant puts it in the contract
/// of every crate matching on [`SqliteError`], so the engine could not be
/// swapped without rewriting them. The cause stays reachable through
/// [`std::error::Error::source`], so diagnosis loses nothing.
///
/// Callers get the sealed type and nothing more:
///
/// ```
/// use hylla_storage_sqlite::{BackendError, SqliteError};
///
/// fn backend(err: SqliteError) -> Option<BackendError> {
///     match err {
///         SqliteError::Backend(e) => Some(e),
///         SqliteError::WriteContention { source, .. } => Some(source),
///         _ => None,
///     }
/// }
/// // The driver type itself is nameable here, so the refusals below are
/// // about the variant payload, never an unresolvable path.
/// let _: Option<rusqlite::Error> = None;
/// ```
///
/// A variant never hands out the driver's type:
///
/// ```compile_fail,E0308
/// use hylla_storage_sqlite::SqliteError;
///
/// fn leak(err: SqliteError) -> Option<rusqlite::Error> {
///     match err {
///         SqliteError::Backend(e) => Some(e),
///         _ => None,
///     }
/// }
/// ```
///
/// ```compile_fail,E0308
/// use hylla_storage_sqlite::SqliteError;
///
/// fn leak(err: SqliteError) -> Option<rusqlite::Error> {
///     match err {
///         SqliteError::WriteContention { source, .. }
///         | SqliteError::WriteContentionUndeclared { source, .. } => Some(source),
///         _ => None,
///     }
/// }
/// ```
#[derive(Debug)]
pub struct BackendError {
    /// Read from the driver's error where it is sealed, so nothing past that
    /// point needs the driver's type to classify the failure.
    code: Option<SqliteCode>,
    source: Box<dyn std::error::Error + Send + Sync + 'static>,
}

impl BackendError {
    /// SQLite's own result code, when the driver reported one — what the
    /// in-crate lock and constraint classifiers branch on.
    pub(crate) fn code(&self) -> Option<SqliteCode> {
        self.code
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
}

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(&self.source, f)
    }
}

impl std::error::Error for BackendError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.source.as_ref())
    }
}

/// Errors this crate's write-side operations can fail with.
///
/// Mirrors [`hylla_storage::StorageError`]'s variant shapes (never
/// string-matched by callers) so that the eventual `impl Storage for
/// SqliteStorage` can convert via [`From`] rather than re-deriving error
/// semantics — see the [`From<SqliteError> for hylla_storage::StorageError`]
/// impl below.
#[derive(Debug, Error)]
pub enum SqliteError {
    /// Durable Work job ownership was refused.
    #[error(transparent)]
    WorkEmbeddingJob(#[from] hylla_storage::WorkEmbeddingJobError),

    /// Job admission is restricted to an explicitly initialized Work store.
    #[error("work embedding job admission requires Work schema initialization")]
    WorkEmbeddingJobSchemaRequired,

    /// `get_artifact` was asked for a key with no row — never a
    /// silently-returned zero-value `ArtifactMeta` (the identity triple must
    /// round-trip).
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
    /// a node/edge whose `snapshot_start` lands in a GDD *working band*: at or
    /// above band 1 (`>= SCALE`) AND off a committed `SCALE` boundary
    /// (`% SCALE != 0`). Rejected LOUD, zero writes. This predicate is
    /// BYTE-IDENTICAL to [`crate::reconcile`]'s destroy filter, so a
    /// `ChangeSet` write here would read as an open edit session: every later
    /// ingest refuses on it, and only an abandon, which deletes it, clears it
    /// (the F1 shadow-merge raw `v.value()+1` class). Working-band rows
    /// are legitimate ONLY through `advance_working`/`promote_working` (the GDD
    /// edit leg); RAW sub-`SCALE` band-0 snapshots (`Snapshot::new(1..)`) are
    /// committed content, are NOT working-band, and pass — matching what
    /// `reconcile` spares. The MCP and fe-api ingests mint committed bands by
    /// ingest count, as the CLI does, so a fresh ingest never produces them.
    #[error(
        "apply rejected: version_start {snapshot_start} is a GDD working band (>= SCALE, off a committed boundary); ChangeSet writes must land committed — working-band writes go through advance_working/promote_working"
    )]
    WorkingBandApply {
        /// The offending packed `snapshot_start`.
        snapshot_start: i64,
    },

    /// A plain [`SqliteStorage::apply`] batch (the GENERAL write unit) carried
    /// TWO+ rows for ONE node/edge identity. The ordered
    /// `ON CONFLICT (… snapshot_start) DO UPDATE` upsert would resolve them as a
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

    /// A read-only open cannot install the derived Corpus HEAD projection.
    #[error(
        "This file is from an older Hylla. Any Hylla command that opens it for writing upgrades it, for example `hylla search <word> --limit 1`."
    )]
    HeadCountsMissing,

    /// Compact Work facts cannot decode this node's content.
    #[error("work node {id} has corrupt content: {reason}")]
    WorkNodeCorrupt {
        /// The stored node identity.
        id: NodeId,
        /// The failed content invariant.
        reason: String,
    },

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
        /// How many of those working rows are links.
        edge_rows: u64,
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
    /// legacy nonnegative raw band-0 values remain valid.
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
    /// `scheme`: a STALE pre-discriminator row whose release encoding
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

    /// The file's schema version is one this build does not know: a newer
    /// build wrote it, and reading it through older column assumptions could
    /// misread or damage it. Nothing was read or written. Mirrors
    /// [`hylla_storage::StorageError::SchemaTooNew`].
    #[error(
        "the graph database is at schema version {found}, which this build does not read (the \
         newest it reads is {supported}); nothing was read or written — open it with a newer Hylla"
    )]
    SchemaTooNew {
        /// The version stamped on the file.
        found: i64,
        /// The newest version this build reads in the store's role.
        supported: i64,
    },

    /// The file's schema version is older than this build reads, or the file
    /// holds tables and no version: an older build wrote it, and this build
    /// keeps no step that brings it up. Nothing was read or written. Mirrors
    /// [`hylla_storage::StorageError::SchemaTooOld`].
    #[error(
        "the {kind} database is at schema version {found}, older than this build reads (the \
         oldest it reads is {supported}), and this build keeps no step that brings it up; \
         nothing was read or written"
    )]
    SchemaTooOld {
        /// The file's role: board or corpus.
        kind: &'static str,
        /// The version stamped on the file; 0 for a file that holds tables
        /// and no version.
        found: i64,
        /// The oldest version this build reads.
        supported: i64,
    },

    /// `feature` has no Compact-format storage yet and this board file is
    /// Compact. Nothing was read or written. Mirrors
    /// [`hylla_storage::StorageError::NotBuiltForCompact`].
    #[error("{feature} is not built for a Compact board file yet; nothing was read or written")]
    NotBuiltForCompact {
        /// What the caller asked for.
        feature: &'static str,
    },

    /// `feature` has no Lean-format path yet and this board file is Lean.
    /// Nothing was read or written. Mirrors
    /// [`hylla_storage::StorageError::NotBuiltForLean`].
    #[error("{feature} is not built for a Lean board file yet; nothing was read or written")]
    NotBuiltForLean {
        /// What the caller asked for.
        feature: &'static str,
    },

    /// A Compact board file keeps none of the Legacy receipt and addressed
    /// projections. Maps to
    /// [`hylla_storage::StorageError::WorkReceiptProjectionUnsupported`], the
    /// answer of a store without them, so the board graph takes its
    /// projection-free path. Nothing was read or written.
    #[error("a Compact board file keeps no Legacy work projection")]
    NoWorkProjectionOnCompact,

    /// A keyword read pinned at write `pin` of a Compact board file found a
    /// row of card text closed since the pin. The index holds open rows only,
    /// so it can no longer answer at that pin; read again from a newer one.
    /// Nothing was returned. Mirrors
    /// [`hylla_storage::StorageError::KeywordPinOutrun`].
    #[error(
        "the board changed after keyword search pinned write {pin}; nothing was returned, search again"
    )]
    KeywordPinOutrun {
        /// The pin the read was asked at.
        pin: i64,
    },

    /// A keyword read over history, or at a point in no one scope, on a
    /// Compact board file, whose index keeps open rows only. Nothing was
    /// read. Mirrors [`hylla_storage::StorageError::KeywordHistoryUnsupported`].
    #[error(
        "a Compact board file's keyword index answers at the latest write or one pin in one scope, not over history"
    )]
    KeywordHistoryUnsupported,

    /// `feature` exists only on a Compact board file, and this file is Legacy
    /// or a corpus. Nothing was read or written. Mirrors
    /// [`hylla_storage::StorageError::CompactOnly`].
    #[error("{feature} exists only on a Compact board file; nothing was read or written")]
    CompactOnly {
        /// What the caller asked for.
        feature: &'static str,
    },

    /// A choice between the board formats was asked of a store whose schema
    /// open has not read the stamp. Nothing was read or written. Maps to
    /// [`hylla_storage::StorageError::BoardFormatUnreported`].
    #[error("the board format is not read yet; open the schema first")]
    BoardFormatUnread,

    /// A board receipt was asked for in the corpus scope. Mirrors
    /// [`hylla_storage::StorageError::WorkReceiptsNeedArtifactScope`].
    #[error("board receipts live in the board's artifact scope, never the corpus scope")]
    WorkReceiptsNeedArtifactScope,

    /// The stamp at `index` has an empty `field`. Nothing was written.
    /// Mirrors [`hylla_storage::StorageError::WorkReceiptStampInvalid`].
    #[error("receipt stamp {index} has an empty {field}; nothing was written")]
    WorkReceiptStampInvalid {
        /// Position of the stamp in the caller's batch.
        index: usize,
        /// `"recipient"` or `"at"`.
        field: &'static str,
    },

    /// `feature` exists only on a Lean board file, and this file is Legacy,
    /// Compact or a corpus. Nothing was read or written. Mirrors
    /// [`hylla_storage::StorageError::LeanOnly`].
    #[error("{feature} exists only on a Lean board file; nothing was read or written")]
    LeanOnly {
        /// What the caller asked for.
        feature: &'static str,
    },

    /// A Lean board write found `item` other than the writer read it.
    /// Nothing was written. Mirrors
    /// [`hylla_storage::StorageError::LeanWriteDrift`].
    #[error(
        "board item {item} changed since it was read (expected {expected:?}, found {found:?}); nothing was written, read it again"
    )]
    LeanWriteDrift {
        /// The item.
        item: String,
        /// The `changed_seq` the writer gave; `None`: the item must not exist.
        expected: Option<i64>,
        /// The stored one; `None`: no such row.
        found: Option<i64>,
    },

    /// A Lean board write found a link other than the writer read it.
    /// Nothing was written. Mirrors
    /// [`hylla_storage::StorageError::LeanLinkDrift`].
    #[error(
        "board link {link} changed since it was read (expected it to open at {expected:?}, found {found:?}); nothing was written, read it again"
    )]
    LeanLinkDrift {
        /// The link: its source, target, family and relation.
        link: String,
        /// The opening write number the writer gave; `None`: the link must
        /// not exist.
        expected: Option<i64>,
        /// The stored one; `None`: no such link.
        found: Option<i64>,
    },

    /// A Lean board write that breaks a rule of the write itself. Nothing was
    /// written. Mirrors [`hylla_storage::StorageError::LeanWriteInvalid`].
    #[error("a Lean board write was refused: {reason}; nothing was written")]
    LeanWriteInvalid {
        /// The rule the write broke.
        reason: String,
    },

    /// A time that has no stored form, or stored text that is not that form.
    #[error(transparent)]
    Time(#[from] hylla_sqlite::utc::TimeError),

    /// [`crate::SqliteStorage::advance_working`]'s compare-and-set did
    /// not hold (F5 substrate): the GDD working-band edit's target open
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

    /// [`crate::SqliteStorage::advance_working_set`]'s EDGE working-band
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

    /// [`crate::SqliteStorage::advance_working_set`] was handed an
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
    /// reject, reusing the single-source working-band predicate. Mirrors
    /// [`hylla_storage::StorageError::PromoteBandInvalid`].
    #[error(
        "promote_working rejected: band {band} is not a GDD working band (working bands start at N >= 1)"
    )]
    PromoteBandInvalid {
        /// The offending band the caller asked to promote.
        band: i64,
    },

    /// `promote_working` was asked to promote a band AHEAD of the artifact's
    /// current session band `max(head_committed_band, 1)` (the session band is
    /// the authority, at the promote door too). A promote commits
    /// EXACTLY the session band; a band above it (`promote(100)` over head `1`)
    /// re-stamps ZERO working rows yet records a phantom `committed(N+1)` mapping
    /// that BRICKS the artifact (all later `max(head,1)+1` promotes fall below
    /// the phantom head → permanent `SnapshotVersionConflict`). LOUD zero-write
    /// reject (executed sol-d3s-1 shape). The below-session case stays
    /// [`SqliteError::SnapshotVersionConflict`] (occupied truth). Mirrors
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
    /// hash). Triggered by a net-no-op GDD session whose git leg reused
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

    /// An adapter-internal SQLite failure (driver, SQL syntax, IO).
    #[error("sqlite backend error: {0}")]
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
    /// vector width. Rejected loudly rather than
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
    /// [`SqliteStorage::configure_embedding_dim`](crate::SqliteStorage::configure_embedding_dim).
    /// The dim is a required PARAMETER; there
    /// is no default width to silently fall back to, so an unconfigured vector
    /// write/query is a loud caller bug rather than a guessed dimension. Reads
    /// through the `Storage::vector` capability probe never hit this (the probe
    /// returns `None` when unconfigured); it guards the inherent methods.
    #[error(
        "vector index is not configured: call configure_embedding_dim(dim) before any vector \
         operation (the width is a required parameter; there is no default)"
    )]
    VectorNotConfigured,

    /// [`SqliteStorage::configure_embedding_dim`](crate::SqliteStorage::configure_embedding_dim)
    /// was called a second time with a DIFFERENT width. The width is fixed once
    /// set (the `embedding` column accepts exactly one width); honoring a
    /// second width would write and query rows the stored ones cannot be
    /// compared with. Loud reject rather than a silent last-writer-wins (no
    /// mixed dimensions).
    #[error(
        "vector index already configured at width {existing}, cannot reconfigure to {requested} \
         (the embedding width is fixed once set)"
    )]
    VectorDimReconfigured {
        /// The width already latched by a prior `configure_embedding_dim`.
        existing: u32,
        /// The conflicting width the second call requested.
        requested: u32,
    },

    /// Approximate vector search was asked for, as the corpus's declared index
    /// or as one query's mode. This adapter has no approximate index, so the
    /// request is refused before anything is read or written: an exact scan
    /// in its place would cost what the caller declared it did not want to
    /// pay, and report hits under a mode that did not produce them.
    #[error(
        "approximate vector search is not available: this store answers exact search only, so \
         declare search.vector.mode = \"exact\""
    )]
    ApproximateSearchUnavailable,

    /// Lock contention outlived the declared [`WriteContention`] budget. The
    /// write's outcome relative to its rivals is UNKNOWN, which is why this is
    /// not a `CasDrift`: drift is only reported once the gate has actually read
    /// the rival's committed state.
    #[error("{database} stayed locked by another connection after {attempts} attempt(s): {source}")]
    WriteContention {
        /// The database file the lock was on, or `:memory:`.
        database: String,
        /// Attempts made, equal to the declared `max_attempts`.
        attempts: u32,
        /// The last lock failure SQLite reported.
        #[source]
        source: BackendError,
    },

    /// A rival held the lock and this store has NO declared
    /// [`WriteContention`], so it neither waited nor retried: the store has no
    /// bound of its own to choose.
    #[error(
        "{database} is locked by another connection and no write contention policy is declared \
         (configure_write_contention was never called): {source}"
    )]
    WriteContentionUndeclared {
        /// The database file the lock was on, or `:memory:`.
        database: String,
        /// The lock failure SQLite reported.
        #[source]
        source: BackendError,
    },

    /// SQLite kept another journal mode when asked for write-ahead logging, so
    /// a long read on this file would still block every writer.
    #[error("{database} refused write-ahead-log mode and kept journal mode {kept}")]
    WriteAheadLogRefused {
        /// The database file, or `:memory:`.
        database: String,
        /// The journal mode SQLite reported instead.
        kept: String,
    },

    /// A storage operation returned success while its transaction was still
    /// open. The transaction was rolled back, so nothing it wrote is stored: a
    /// caller told "done" over an uncommitted write would lose it at the next
    /// rollback, and the next operation would have run inside it.
    #[error(
        "a storage operation returned with its transaction still open; it was rolled back and \
         nothing it wrote is stored"
    )]
    TransactionLeftOpen,

    /// A file opener was given SQLite's `:memory:` name. Each connection
    /// would get its own empty database, so reads would miss what writes
    /// stored; [`SqliteStorage::open_in_memory`] opens one shared in-memory
    /// store.
    #[error("`:memory:` names no file; open an in-memory store with open_in_memory")]
    MemoryNameIsNoFile,

    /// The runtime shut down before the operation's turn on the connection
    /// came, so none of it ran.
    #[error("the runtime shut down before the storage operation ran; nothing was read or written")]
    OperationNeverRan,

    /// A [`WriteContention`] declaration that describes no coherent policy.
    #[error("invalid write contention declaration: {detail}")]
    InvalidWriteContention {
        /// Which rule the declaration broke.
        detail: String,
    },

    /// [`SqliteStorage::configure_write_contention`] was called again with a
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

    /// [`crate::SqliteStorage::ensure_vector_schema`] opened a database
    /// whose EXISTING `node_embeddings` table was built for a width that
    /// differs from the width this store is now configured for. Re-creating
    /// the table would lose its vectors and the table's own width CHECK
    /// refuses a row of any other width, so this fails LOUD naming both
    /// widths; the operator must open at the matching width or migrate the
    /// corpus deliberately.
    #[error(
        "existing node_embeddings vector index has width {existing}, but this store is configured \
         for {configured} (no silent re-create; open at the matching width or migrate)"
    )]
    VectorDimMismatch {
        /// The width the on-disk table's CHECK enforces, read from its DDL.
        existing: usize,
        /// The width this store was configured for.
        configured: usize,
    },

    /// [`crate::SqliteStorage::ensure_vector_schema`] found a
    /// `node_embeddings` table that PHYSICALLY EXISTS (a `sqlite_master` row)
    /// but whose `embedding` COLUMN width could not be read from its on-disk
    /// DDL — no `embedding` column, or one that does not carry this adapter's
    /// `BLOB` type and width CHECK. A present-but-unparseable table is a
    /// DRIFTED / foreign schema; treating it as "absent" would silently
    /// `CREATE TABLE IF NOT EXISTS`-reuse it and advertise the configured
    /// width over a layout nothing enforces (the mixed-width / drift bypass —
    /// an auxiliary vector column ahead of `embedding`, or a column with no
    /// width CHECK). Fails LOUD, naming the DDL, so the operator migrates
    /// deliberately; NEVER a silent absence, NEVER a width read off another
    /// column.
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
    /// width IS configured — so [`crate::SqliteStorage::vector`] truthfully
    /// probes `Some` — yet whose `node_embeddings` DDL was NEVER rendered:
    /// [`configure_embedding_dim`](crate::SqliteStorage::configure_embedding_dim)
    /// ran AFTER [`ensure_schema`](crate::SqliteStorage::ensure_schema), which
    /// (vector-less at the time) created no table. Detected PROACTIVELY from
    /// `sqlite_master` (never by string-matching the engine's untyped "no such
    /// table") so the configure-after-ensure footgun fails LOUD as an
    /// actionable, downcastable variant guiding a re-`ensure_schema`, instead of
    /// surfacing an opaque `Backend`-wrapped driver error. Reads through the
    /// `Storage::vector` capability probe never provoke this on a
    /// configure-BEFORE-ensure store (the DDL ran); it guards the ordering the
    /// probe cannot express.
    #[error(
        "vector schema missing: configure_embedding_dim ran after ensure_schema (the \
         node_embeddings table was never created) — re-run ensure_schema to render its DDL"
    )]
    VectorSchemaMissing,

    /// [`crate::SqliteStorage::ensure_vector_schema`] tried to migrate a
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

    /// [`crate::SqliteStorage::ensure_vector_schema`] found a
    /// `node_embeddings` table carrying SOME but not ALL of the WG6 versioned
    /// shape (`snapshot_start` NOT NULL IN the PK + nullable `snapshot_end`) — a
    /// PARTIAL / drifted migration. The completeness probe checks the FULL shape,
    /// not just `snapshot_start` presence: a table with `snapshot_start` yet no
    /// `snapshot_end` (or with `snapshot_start` OUTSIDE the PK) is neither a clean
    /// pre-WG6 table to migrate nor a fully-migrated one to reuse. Accepting it
    /// (the old `snapshot_start`-only probe) let `top_k` / the superseding upsert
    /// reference a missing `snapshot_end` and fail at RUNTIME. Fails LOUD naming
    /// exactly what the full WG6 shape is missing (NO SILENT CAPS),
    /// so the operator migrates deliberately rather than hitting an opaque
    /// query-time error.
    #[error(
        "node_embeddings has a PARTIAL WG6 versioned shape (missing: {missing}); refusing to \
         accept-then-fail-at-runtime — migrate the table to the full versioned shape deliberately"
    )]
    VectorSchemaPartialWg6 {
        /// Which piece(s) of the full WG6 shape the on-disk table lacks
        /// (`snapshot_end column`, `snapshot_start in PRIMARY KEY`, …), for the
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

    /// `SqliteStorage::upsert_node_embedding` was asked to file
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

    /// `SqliteStorage::upsert_node_embedding` was asked to write
    /// an embedding at a snapshot STRICTLY EARLIER than the identity's currently-
    /// open (HEAD) embedding row's `snapshot_start` — a stale / out-of-order
    /// writer. The open row is NEWER than the incoming snapshot, so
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
         clobber the newer HEAD vector)"
    )]
    EmbeddingSnapshotNotForward {
        /// The node id whose open embedding row is newer than `attempted`.
        id: NodeId,
        /// The currently-open (HEAD) embedding row's `snapshot_start` band.
        open: i64,
        /// The strictly-earlier snapshot band the stale writer attempted.
        attempted: i64,
    },

    /// [`crate::SqliteStorage::search`] was asked to filter by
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

    /// A node or edge read set [`hylla_model::NodeQuery::version`] or
    /// [`hylla_model::NodeQuery::git`] (or the same field on an
    /// `EdgeQuery`), and this store does not filter by that axis yet. Nothing
    /// was read: an unfiltered answer would pass for a filtered one.
    #[error("this store does not filter by the {axis} axis yet; nothing was read")]
    AxisFilterUnsupported {
        /// The axis the query asked to filter by.
        axis: hylla_model::Axis,
    },

    /// A bell notice's key already holds a row on this Compact board file.
    /// The row there is left as it was.
    #[error("a notice with this key is already kept; nothing was written")]
    WorkNoticeExists,

    /// The bell's notice table lives only on a Compact board file, and this
    /// file is Legacy, or its format was never read. Nothing was read or
    /// written.
    #[error(
        "the bell's notice table is kept only on a Compact board file; nothing was read or written"
    )]
    WorkNoticesNeedCompact,
}

impl From<SqliteError> for hylla_storage::StorageError {
    /// Converts this adapter's typed errors into the storage-port's typed
    /// errors, preserving the variants callers can meaningfully branch on
    /// (including `ArtifactNotFound`, `Validation`, and
    /// `EmbeddingNonFinite`) and wrapping everything else opaquely in
    /// `Backend` — the same "callers branch on variant, adapters don't invent
    /// their own error type the port has to know about"
    /// contract `hylla_storage::StorageError`'s own doc comment describes.
    fn from(err: SqliteError) -> Self {
        match err {
            SqliteError::WorkEmbeddingJob(error) => {
                hylla_storage::StorageError::WorkEmbeddingJob(error)
            }
            SqliteError::WorkEmbeddingJobSchemaRequired => {
                hylla_storage::StorageError::WorkEmbeddingJobSchemaRequired
            }
            SqliteError::WorkNodeCorrupt { id, reason } => {
                hylla_storage::StorageError::WorkNodeCorrupt { id, reason }
            }
            SqliteError::ArtifactNotFound(r) => hylla_storage::StorageError::ArtifactNotFound(r),
            SqliteError::Validation(e) => hylla_storage::StorageError::Validation(e),
            SqliteError::NodeNotFound { scope, id } => {
                hylla_storage::StorageError::NodeNotFound { scope, id }
            }
            SqliteError::CasDrift { id, cause, detail } => {
                hylla_storage::StorageError::CasDrift { id, cause, detail }
            }
            SqliteError::EmbeddingNonFinite {
                node_id,
                index,
                bits,
            } => hylla_storage::StorageError::EmbeddingNonFinite {
                node_id,
                index,
                bits,
            },
            SqliteError::DuplicateBatchIdentity { id, detail } => {
                hylla_storage::StorageError::DuplicateBatchIdentity { id, detail }
            }
            SqliteError::SnapshotVersionConflict { artifact, snapshot } => {
                hylla_storage::StorageError::SnapshotVersionConflict { artifact, snapshot }
            }
            SqliteError::SnapshotVersionNotCommitted { artifact, snapshot } => {
                hylla_storage::StorageError::SnapshotVersionNotCommitted { artifact, snapshot }
            }
            SqliteError::SnapshotVersionSchemeMissing { artifact, snapshot } => {
                hylla_storage::StorageError::SnapshotVersionSchemeMissing { artifact, snapshot }
            }
            SqliteError::SchemaTooNew { found, supported } => {
                hylla_storage::StorageError::SchemaTooNew { found, supported }
            }
            SqliteError::SchemaTooOld {
                kind,
                found,
                supported,
            } => hylla_storage::StorageError::SchemaTooOld {
                kind,
                found,
                supported,
            },
            SqliteError::NotBuiltForCompact { feature } => {
                hylla_storage::StorageError::NotBuiltForCompact { feature }
            }
            SqliteError::NotBuiltForLean { feature } => {
                hylla_storage::StorageError::NotBuiltForLean { feature }
            }
            SqliteError::NoWorkProjectionOnCompact => {
                hylla_storage::StorageError::WorkReceiptProjectionUnsupported
            }
            SqliteError::KeywordPinOutrun { pin } => {
                hylla_storage::StorageError::KeywordPinOutrun { pin }
            }
            SqliteError::KeywordHistoryUnsupported => {
                hylla_storage::StorageError::KeywordHistoryUnsupported
            }
            SqliteError::CompactOnly { feature } => {
                hylla_storage::StorageError::CompactOnly { feature }
            }
            SqliteError::BoardFormatUnread => hylla_storage::StorageError::BoardFormatUnreported,
            SqliteError::WorkReceiptsNeedArtifactScope => {
                hylla_storage::StorageError::WorkReceiptsNeedArtifactScope
            }
            SqliteError::WorkReceiptStampInvalid { index, field } => {
                hylla_storage::StorageError::WorkReceiptStampInvalid { index, field }
            }
            SqliteError::LeanOnly { feature } => hylla_storage::StorageError::LeanOnly { feature },
            SqliteError::LeanWriteDrift {
                item,
                expected,
                found,
            } => hylla_storage::StorageError::LeanWriteDrift {
                item,
                expected,
                found,
            },
            SqliteError::LeanLinkDrift {
                link,
                expected,
                found,
            } => hylla_storage::StorageError::LeanLinkDrift {
                link,
                expected,
                found,
            },
            SqliteError::LeanWriteInvalid { reason } => {
                hylla_storage::StorageError::LeanWriteInvalid { reason }
            }
            SqliteError::IngestCheckpointCorrupt { artifact, detail } => {
                hylla_storage::StorageError::IngestCheckpointCorrupt { artifact, detail }
            }
            SqliteError::IngestPayloadVersionUnsupported {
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
            SqliteError::IngestHeadDrift {
                artifact,
                expected,
                actual,
            } => hylla_storage::StorageError::IngestHeadDrift {
                artifact,
                expected,
                actual,
            },
            SqliteError::IngestMutationEpochDrift {
                artifact,
                expected,
                actual,
            } => hylla_storage::StorageError::IngestMutationEpochDrift {
                artifact,
                expected,
                actual,
            },
            SqliteError::IngestUnpublishedStateDrift {
                artifact,
                expected_head,
                actual_max,
            } => hylla_storage::StorageError::IngestUnpublishedStateDrift {
                artifact,
                expected_head,
                actual_max,
            },
            SqliteError::ArtifactMutationBlockedByIngest {
                artifact,
                active_candidate,
                operation,
            } => hylla_storage::StorageError::ArtifactMutationBlockedByIngest {
                artifact,
                active_candidate,
                operation,
            },
            SqliteError::ArtifactMutationEpochOverflow { artifact, current } => {
                hylla_storage::StorageError::ArtifactMutationEpochOverflow { artifact, current }
            }
            SqliteError::IngestInProgress {
                artifact,
                active_candidate,
                requested_candidate,
            } => hylla_storage::StorageError::IngestInProgress {
                artifact,
                active_candidate,
                requested_candidate,
            },
            SqliteError::IngestDigestConflict {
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
            SqliteError::IngestStateConflict {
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
            SqliteError::IngestWorkingStateDrift {
                artifact,
                rows,
                edge_rows,
                band,
            } => hylla_storage::StorageError::IngestWorkingStateDrift {
                artifact,
                rows,
                edge_rows,
                band,
            },
            SqliteError::IngestNothingToAbandon {
                artifact,
                requested_candidate,
            } => hylla_storage::StorageError::IngestNothingToAbandon {
                artifact,
                requested_candidate,
            },
            SqliteError::WorkingAdvance { id, conflict } => {
                hylla_storage::StorageError::WorkingAdvance { id, conflict }
            }
            SqliteError::WorkingEdgeAdvance {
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
            SqliteError::WorkingAdvanceEmptySet => {
                hylla_storage::StorageError::WorkingAdvanceEmptySet
            }
            SqliteError::WorkingBandApply { snapshot_start } => {
                hylla_storage::StorageError::WorkingBandApply { snapshot_start }
            }
            SqliteError::ArtifactAdvanceWorkingBand { candidate } => {
                hylla_storage::StorageError::ArtifactAdvanceWorkingBand { candidate }
            }
            SqliteError::PromoteBandInvalid { band } => {
                hylla_storage::StorageError::PromoteBandInvalid { band }
            }
            SqliteError::PromoteBandLeapfrog { band, session_band } => {
                hylla_storage::StorageError::PromoteBandLeapfrog { band, session_band }
            }
            SqliteError::DuplicateGitHash {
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

/// The embedded SQLite-backed storage adapter.
///
/// Every clone shares ONE write connection and its turn order, so a write's
/// full transaction runs alone on it and nothing runs inside another task's
/// open transaction. A file store that declared its write contention reads on
/// a second, query-only connection, so no read queues behind a write waiting
/// out another process's lock. Independently opened stores take independent
/// turns; SQLite's file lock is the concurrency authority between distinct
/// connections, these two included.
#[derive(Clone)]
pub struct SqliteStorage {
    pub(crate) conn: Conn,
    /// Reader high-water aggregates only, not all SQL or write-side checks.
    reader_high_water_queries: Arc<AtomicU64>,
    reader_payload_rows: Arc<AtomicU64>,
    cas_commits: Arc<AtomicU64>,
    work_projection_schema: Arc<AtomicBool>,
    /// Whether the board read indexes exist, so a board read may name them.
    /// Both formats hold them once the work schema step has run.
    work_board_read_indexes: Arc<AtomicBool>,
    /// Which file the opener says this is. It decides which stamps the schema
    /// open accepts; only the board file may be Compact.
    role: StoreRole,
    /// The board format the last schema open found, shared by every clone;
    /// see [`SqliteStorage::board_format`].
    board_format: Arc<std::sync::atomic::AtomicU8>,
    /// The CONFIGURED vector width (components per embedding), or
    /// unset. Dim is a PARAMETER supplied via
    /// [`configure_embedding_dim`](Self::configure_embedding_dim) BEFORE
    /// schema creation — never a hardcoded constant. Unset =
    /// honestly vector-LESS: [`ensure_vector_schema`](Self::ensure_vector_schema)
    /// creates no `node_embeddings` table and [`Storage::vector`] probes `None`
    /// (Nebula seam — a caller tolerating vector-less adapters gets the truthful
    /// answer, not a silent default width). `Arc<OnceLock>` so the width is
    /// shared across the cheap `Clone`s that alias the one `Connection` (a
    /// `configure` on any handle is seen by every clone) and set exactly once
    /// (a re-configure to a DIFFERENT width fails loud — see the setter).
    pub(crate) embedding_dim: Arc<OnceLock<NonZeroU32>>,
    /// What the last open-time embedding sweep on this file could not repair,
    /// or why it failed, shared by every clone. `None` when it repaired
    /// everything.
    embedding_sweep_warning: Arc<std::sync::Mutex<Option<EmbeddingSweepWarning>>>,
}

impl SqliteStorage {
    /// The rows the last schema open left open because their history is
    /// corrupt, or the error that stopped its sweep; `None` when neither. The
    /// store opened anyway; a host shows this at start, and a write that
    /// closes such a row's node refuses.
    #[must_use]
    pub fn embedding_sweep_warning(&self) -> Option<EmbeddingSweepWarning> {
        self.embedding_sweep_warning
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Holds the latest open-time sweep's warning, replacing an earlier one.
    pub(crate) fn record_embedding_sweep_warning(&self, warning: Option<EmbeddingSweepWarning>) {
        *self
            .embedding_sweep_warning
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = warning;
    }
}

/// Which database file an opener holds. The two share one schema and one
/// stamp line; only the board file may carry the Compact stamp
/// ([`hylla_storage::WORK_FORMAT_COMPACT`]) or the Lean stamp
/// ([`hylla_storage::WORK_FORMAT_LEAN`]), so a corpus open refuses both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreRole {
    /// The code corpus, `hylla.db`, and any store not named the board file.
    Corpus,
    /// The board file, `work.db`. Production code opens in this role only
    /// through `hylla-work`'s openers; the lint in
    /// `xtask/src/board_open_sites.rs` holds that. Tests may open in it directly.
    Work,
}

impl SqliteStorage {
    fn over(conn: Conn, role: StoreRole) -> Self {
        Self {
            conn,
            embedding_dim: Arc::new(OnceLock::new()),
            reader_high_water_queries: Arc::new(AtomicU64::new(0)),
            reader_payload_rows: Arc::new(AtomicU64::new(0)),
            cas_commits: Arc::new(AtomicU64::new(0)),
            work_projection_schema: Arc::new(AtomicBool::new(false)),
            work_board_read_indexes: Arc::new(AtomicBool::new(false)),
            role,
            board_format: Arc::new(std::sync::atomic::AtomicU8::new(schema::FORMAT_UNREAD)),
            embedding_sweep_warning: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    /// Opens a purely in-memory database — the fast test tier's substrate
    /// (embedded SQLite is testable in-process, without Docker).
    /// Nothing survives past the returned value being dropped.
    ///
    /// The vector-index width is UNSET until
    /// [`configure_embedding_dim`](Self::configure_embedding_dim); an
    /// unconfigured store is vector-less by construction.
    ///
    /// # Errors
    /// Returns [`SqliteError::Backend`] if SQLite fails to open the
    /// in-memory database.
    pub async fn open_in_memory() -> Result<Self, SqliteError> {
        Self::open_in_memory_as(StoreRole::Corpus).await
    }

    /// [`open_in_memory`](Self::open_in_memory) in the given `role`, so a
    /// test that uses its store as a board opens it as the board.
    ///
    /// # Errors
    /// As [`open_in_memory`](Self::open_in_memory).
    pub async fn open_in_memory_as(role: StoreRole) -> Result<Self, SqliteError> {
        Ok(Self::over(Conn::open_in_memory().await?, role))
    }

    /// Opens (creating if absent) a local on-disk database file in the
    /// [`StoreRole::Corpus`] role.
    ///
    /// Another process may hold the same file, so a deployment declares its
    /// lock-wait and retry policy through
    /// [`configure_write_contention`](Self::configure_write_contention) before
    /// writing; until then a rival's lock is refused at once as
    /// [`SqliteError::WriteContentionUndeclared`].
    ///
    /// # Errors
    /// Returns [`SqliteError::MemoryNameIsNoFile`] for `:memory:`: use
    /// [`open_in_memory`](Self::open_in_memory). Returns
    /// [`SqliteError::Backend`] if SQLite fails to open the database file.
    pub async fn open_local(path: impl AsRef<Path>) -> Result<Self, SqliteError> {
        Self::open_local_as(path, StoreRole::Corpus).await
    }

    /// [`open_local`](Self::open_local) in the given `role`.
    ///
    /// # Errors
    /// As [`open_local`](Self::open_local).
    pub async fn open_local_as(
        path: impl AsRef<Path>,
        role: StoreRole,
    ) -> Result<Self, SqliteError> {
        Ok(Self::over(Conn::open_local(path).await?, role))
    }

    /// Opens the corpus file at `path` (creating it if absent) for a program
    /// that writes it: the [`StoreRole::Corpus`] role, write-ahead-log mode,
    /// and `policy` as its declared write contention. The caller's schema
    /// work comes after.
    ///
    /// The desktop app, every agent's server and an ingest hold this file
    /// read-write at once, and under the rollback journal one long read stalls
    /// every write. The switch needs the file to itself for a moment, so it is
    /// tried before `policy` is declared: a rival holding a lock refuses the
    /// switch at once instead of stalling it for the whole declared wait. The
    /// steps after it run under `policy`: the read-back of the mode and, on a
    /// switched file, the page read settings, so a lock there waits
    /// as the schema step does. A rival that only has the file open does not
    /// stop the switch: its next transaction follows the file into the new
    /// mode.
    ///
    /// The switch never fails an open that works without it. A rival's lock,
    /// a file or folder this process may not write, or SQLite keeping another
    /// mode leaves the file in its old mode, which is safe; the second value
    /// says why, and the next open tries again. It is read from the mode the
    /// file is in after the attempt, so a file in write-ahead-log mode is
    /// never reported kept.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooNew`] for a file a newer build wrote, and
    /// [`SqliteError::SchemaTooOld`] for one an older build wrote, each before
    /// anything writes it; as [`open_local`](Self::open_local) and
    /// [`configure_write_contention`](Self::configure_write_contention);
    /// contention errors under `policy` while the mode is read back or the
    /// page read settings are applied.
    pub async fn open_corpus_file(
        path: impl AsRef<Path>,
        policy: WriteContention,
    ) -> Result<(Self, Option<JournalModeKept>), SqliteError> {
        let storage = Self::open_local_as(path, StoreRole::Corpus).await?;
        let missed = journal_mode::sort_switch(storage.switch_to_write_ahead_log().await)?;
        storage.configure_write_contention(policy).await?;
        let mode = storage.conn.journal_mode().await?;
        let kept = journal_mode::kept(missed, storage.conn.database(), mode);
        if kept.is_none() {
            storage.conn.configure_page_reads().await?;
        }
        Ok((storage, kept))
    }

    /// Opens an existing database without write or create authority.
    /// Schema validation and migration remain the owning writer's responsibility.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] if the existing database cannot be opened read-only.
    pub async fn open_read_only(path: impl AsRef<Path>) -> Result<Self, SqliteError> {
        Ok(Self::over(
            Conn::open_read_only(path).await?,
            StoreRole::Corpus,
        ))
    }

    /// A graph reader cannot initialize an unstamped file or migrate a corpus.
    ///
    /// # Errors
    /// Returns the typed schema refusal for an unsupported stamp, or the
    /// underlying read error. Does not prepare tables or change the file.
    pub async fn check_graph_reader_schema(&self) -> Result<(), SqliteError> {
        if self.schema_version().await? == 0 {
            return Err(SqliteError::SchemaTooOld {
                kind: "corpus",
                found: 0,
                supported: schema::CORPUS_SCHEMA_VERSION,
            });
        }
        let layout = self.layout();
        self.conn
            .with_read(move |conn| {
                if !head_counts::current(conn, layout)? {
                    return Err(SqliteError::HeadCountsMissing);
                }
                Ok(())
            })
            .await
    }

    /// The role this store was opened in.
    #[must_use]
    pub fn role(&self) -> StoreRole {
        self.role
    }

    /// Checks the DECLARED vector index against what this store can serve.
    ///
    /// The store has one search behaviour, so an exact declaration has nothing
    /// to set. An approximate one is refused here, before the connection is
    /// touched, so the refusal changes nothing.
    ///
    /// # Errors
    /// [`SqliteError::ApproximateSearchUnavailable`] for an approximate
    /// declaration.
    pub fn configure_vector_index(
        &self,
        declared: VectorIndexDeclaration,
    ) -> Result<(), SqliteError> {
        match declared {
            VectorIndexDeclaration::Exact => Ok(()),
            VectorIndexDeclaration::Approximate(_) => {
                Err(SqliteError::ApproximateSearchUnavailable)
            }
        }
    }

    /// Latches the DECLARED contention policy and sets the connection's busy
    /// timeout from it. Same policy again is idempotent. Every operation on
    /// this store and its clones spends it: SQLite's wait inside a statement,
    /// then fresh attempts, then [`SqliteError::WriteContention`] naming the
    /// file. Unset, a rival's lock is refused at once as
    /// [`SqliteError::WriteContentionUndeclared`].
    ///
    /// # Errors
    /// [`SqliteError::WriteContentionReconfigured`] for a different policy;
    /// [`SqliteError::Backend`] if SQLite refuses the busy timeout.
    pub async fn configure_write_contention(
        &self,
        policy: WriteContention,
    ) -> Result<(), SqliteError> {
        self.conn.declare_contention(policy).await
    }

    /// Puts the file in write-ahead-log mode, so a long read by one process
    /// never stalls another's write. The mode lives in the file: every later
    /// opener, of any build, shares it.
    ///
    /// Because the switch writes the file, it first reads the stamp and
    /// refuses one this build cannot read in this store's role, as the schema
    /// open does, leaving the file untouched.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooNew`] for a file a newer build wrote, or a
    /// Compact or Lean file outside the board role;
    /// [`SqliteError::SchemaTooOld`] for a file an older build wrote, stamped
    /// below the corpus version or stamped 0 with tables;
    /// [`SqliteError::WriteAheadLogRefused`] when SQLite keeps another mode;
    /// contention errors under the declared policy.
    pub async fn use_write_ahead_log(&self) -> Result<(), SqliteError> {
        self.switch_to_write_ahead_log().await?;
        self.conn.configure_page_reads().await
    }

    /// The stamp check and the switch of
    /// [`use_write_ahead_log`](Self::use_write_ahead_log), without configuring page reads.
    async fn switch_to_write_ahead_log(&self) -> Result<(), SqliteError> {
        let role = self.role;
        // On the writer, the connection the switch then runs on. The stamp
        // read loads no schema; only a file stamped 0 has its table list read.
        self.conn
            .with_conn(move |conn| crate::schema::read_open_format(conn, role).map(|_format| ()))
            .await?;
        self.conn.switch_to_write_ahead_log().await
    }

    /// Cumulative whole-operation retry observations for reads and writes.
    ///
    /// Clones share counts; independently opened stores do not. SQLite's internal
    /// busy waits are excluded. Concurrent snapshots are not one atomic sample.
    #[must_use]
    pub fn lock_retry_snapshot(&self) -> RetrySnapshot {
        self.conn.lock_retry_snapshot()
    }

    /// Full node payload rows mapped by identity, stream and page reads.
    /// Includes buffered and page-lookahead rows; excludes id-only projections.
    /// Clones share a saturating count; independent opens do not.
    #[must_use]
    pub fn reader_payload_row_count(&self) -> u64 {
        self.reader_payload_rows.load(Ordering::Relaxed)
    }

    /// SQLite VM steps run by the instrumented reads, including graph head
    /// aggregates. The count includes the edges, index entries and matches a
    /// read walked, not only the rows it returned. Clones share a saturating
    /// count; independent opens do not.
    #[must_use]
    pub fn reader_vm_step_count(&self) -> u64 {
        self.conn.read_steps().count()
    }

    /// Successful CAS transactions on this handle and its clones.
    #[must_use]
    pub fn cas_commit_count(&self) -> u64 {
        self.cas_commits.load(Ordering::Relaxed)
    }

    /// Starts reader interval capture, or drains and disables it.
    pub fn observe_reads(&self, enabled: bool) -> Vec<(std::time::Instant, std::time::Instant)> {
        self.conn.observe_reads(enabled)
    }

    /// Cumulative reader gate, blocking-pool queue and operation elapsed time.
    #[must_use]
    pub fn read_timing(&self) -> hylla_sqlite::OperationTimingSnapshot {
        self.conn.read_timing()
    }

    /// Cumulative writer gate, blocking-pool queue and operation elapsed time.
    /// A rising queue time shows a write's closure began on the blocking pool;
    /// a rising operation time shows it ended, whoever still waits for it.
    #[must_use]
    pub fn write_timing(&self) -> hylla_sqlite::OperationTimingSnapshot {
        self.conn.write_timing()
    }

    /// Cumulative reader high-water aggregate statement dispatches, including
    /// nested head reads and retries. Excludes write-side checks and token probes.
    /// Clones share counts; independent opens do not. Saturates at `u64::MAX`.
    #[must_use]
    pub fn reader_high_water_query_count(&self) -> u64 {
        self.reader_high_water_queries.load(Ordering::Relaxed)
    }

    /// The declared contention policy, or `None` when undeclared — so a host
    /// can prove it wired its declaration rather than assume it.
    #[must_use]
    pub fn write_contention(&self) -> Option<WriteContention> {
        self.conn.contention()
    }

    /// Activates this adapter's vector capability at a CONFIGURED width `dim`,
    /// BEFORE [`ensure_vector_schema`](Self::ensure_vector_schema) /
    /// [`ensure_schema`](Self::ensure_schema) renders the width into the DDL.
    /// The caller resolves `dim` from config
    /// (`ModelEntry::require_embedding_dim`) — storage NEVER depends on
    /// `hylla-config`; the width crosses the seam as a plain parameter.
    ///
    /// Once set, the width is FIXED for the store's lifetime. Re-configuring
    /// the SAME width is idempotent `Ok`; re-configuring a DIFFERENT width is a
    /// LOUD [`SqliteError::VectorDimReconfigured`] (a silently-honored second
    /// width would create/query rows at a dimension the already-built index
    /// cannot match — the exact mixed-dimension corruption).
    ///
    /// # Errors
    /// [`SqliteError::VectorDimReconfigured`] if already configured at a
    /// different width.
    pub fn configure_embedding_dim(&self, dim: NonZeroU32) -> Result<(), SqliteError> {
        match self.embedding_dim.get() {
            Some(existing) if *existing == dim => Ok(()),
            Some(existing) => Err(SqliteError::VectorDimReconfigured {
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
                            Err(SqliteError::VectorDimReconfigured {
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

/// Delegates each trait method to the inherent method of the same name, except
/// `vector` and `dep_drift`, below. `ensure_schema` also runs the FTS5 and
/// vector DDL, since a caller going through the `Storage` port only ever calls
/// this one `ensure_schema`, never the module-internal
/// `ensure_search_schema`/`ensure_vector_schema`. `dep_drift` returns an empty
/// `Vec`: this adapter keeps no dependency-drift bookkeeping (the cross-surface
/// JOIN is `hylla-deps`'s job), and an empty answer is "nothing tracked", never
/// a fabricated finding.
#[async_trait]
impl Storage for SqliteStorage {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        SqliteStorage::ensure_schema(self)
            .await
            .map_err(StorageError::from)
    }

    fn board_format(&self) -> Option<hylla_storage::BoardFormat> {
        SqliteStorage::board_format(self)
    }

    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        SqliteStorage::upsert_artifact(self, r, m)
            .await
            .map_err(StorageError::from)
    }

    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        SqliteStorage::get_artifact(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        SqliteStorage::delete_artifact(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        SqliteStorage::list_artifacts(self)
            .await
            .map_err(StorageError::from)
    }

    async fn ingest_checkpoint(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<IngestCheckpoint>, StorageError> {
        SqliteStorage::ingest_checkpoint(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn ingest_is_applied(&self, r: &ArtifactRef) -> Result<bool, StorageError> {
        let artifact = r.clone();
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare_cached(
                    "SELECT candidate_snapshot, payload_version FROM ingest_checkpoints
                     WHERE artifact_id = ?1 AND branch = ?2 AND state = 'applied'",
                )?;
                let mut rows =
                    statement.query((artifact.artifact_id.as_str(), artifact.branch.as_str()))?;
                let Some(row) = rows.next()? else {
                    return Ok(false);
                };
                ingest_checkpoint::require_readable_payload_version(
                    &artifact,
                    row.get(0)?,
                    row.get(1)?,
                )?;
                Ok(true)
            })
            .await
            .map_err(StorageError::from)
    }

    async fn artifact_mutation_epoch(&self, r: &ArtifactRef) -> Result<u64, StorageError> {
        SqliteStorage::artifact_mutation_epoch(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_ingest_candidate(
        &self,
        request: IngestCandidateApply,
    ) -> Result<IngestCandidateOutcome, StorageError> {
        SqliteStorage::apply_ingest_candidate(self, request)
            .await
            .map_err(StorageError::from)
    }

    async fn finalize_ingest_candidate(
        &self,
        request: IngestFinalize,
    ) -> Result<IngestFinalizeOutcome, StorageError> {
        SqliteStorage::finalize_ingest_candidate(self, request)
            .await
            .map_err(StorageError::from)
    }

    async fn abandon_ingest_candidate(
        &self,
        r: &ArtifactRef,
        candidate: hylla_model::Snapshot,
    ) -> Result<IngestCheckpoint, StorageError> {
        SqliteStorage::abandon_ingest_candidate(self, r, candidate)
            .await
            .map_err(StorageError::from)
    }

    async fn advance_artifact_latest_version(
        &self,
        r: &ArtifactRef,
        candidate: hylla_model::Snapshot,
    ) -> Result<ArtifactMeta, StorageError> {
        SqliteStorage::advance_artifact_latest_version(self, r, candidate)
            .await
            .map_err(StorageError::from)
    }

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        SqliteStorage::record_snapshot_version(self, r, mapping)
            .await
            .map_err(StorageError::from)
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError> {
        SqliteStorage::snapshot_versions(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn snapshot_time(
        &self,
        scope: &Scope,
        snapshot: Snapshot,
    ) -> Result<Option<hylla_storage::SnapshotTime>, StorageError> {
        SqliteStorage::snapshot_time(self, scope, snapshot)
            .await
            .map_err(StorageError::from)
    }

    async fn row_window_times(
        &self,
        uuid: &str,
    ) -> Result<Option<hylla_storage::RowWindowTimes>, StorageError> {
        SqliteStorage::row_window_times(self, uuid)
            .await
            .map_err(StorageError::from)
    }

    async fn node_windows(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Vec<hylla_storage::RowWindowTimes>, StorageError> {
        SqliteStorage::node_windows(self, scope, id)
            .await
            .map_err(StorageError::from)
    }

    async fn record_external_facts(&self, facts: &[ExternalFact]) -> Result<(), StorageError> {
        SqliteStorage::record_external_facts(self, facts)
            .await
            .map_err(StorageError::from)
    }

    async fn list_external_facts(&self, doi: &str) -> Result<Vec<ExternalFact>, StorageError> {
        SqliteStorage::list_external_facts(self, doi)
            .await
            .map_err(StorageError::from)
    }

    async fn record_doi_binding(
        &self,
        doi: &str,
        scope: &Scope,
        node_id: &NodeId,
    ) -> Result<(), StorageError> {
        SqliteStorage::record_doi_binding(self, doi, scope, node_id)
            .await
            .map_err(StorageError::from)
    }

    async fn doi_bindings(&self, doi: &str) -> Result<Vec<DoiBinding>, StorageError> {
        SqliteStorage::doi_bindings(self, doi)
            .await
            .map_err(StorageError::from)
    }

    async fn record_activation(
        &self,
        ids: &[NodeId],
        snapshot: hylla_model::Snapshot,
    ) -> Result<(), StorageError> {
        SqliteStorage::record_activation(self, ids, snapshot)
            .await
            .map_err(StorageError::from)
    }

    async fn activations(
        &self,
        ids: &[NodeId],
    ) -> Result<HashMap<NodeId, Activation>, StorageError> {
        SqliteStorage::activations(self, ids)
            .await
            .map_err(StorageError::from)
    }

    async fn total_retrievals(&self) -> Result<u64, StorageError> {
        SqliteStorage::total_retrievals(self)
            .await
            .map_err(StorageError::from)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        SqliteStorage::apply(self, cs)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        SqliteStorage::apply_cas(self, cs, expect)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        SqliteStorage::apply_cas_forward(self, cs, expect)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_forward(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        SqliteStorage::apply_forward(self, cs)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_enrichment_submit(
        &self,
        changes: ChangeSet,
        expect: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, StorageError> {
        SqliteStorage::apply_enrichment_submit(self, changes, expect, summary_embedding)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_concept_refine(
        &self,
        write: ConceptRefineWrite,
    ) -> Result<ApplyReport, StorageError> {
        SqliteStorage::apply_concept_refine(self, write)
            .await
            .map_err(StorageError::from)
    }

    async fn advance_working(
        &self,
        req: WorkingAdvance,
    ) -> Result<WorkingAdvanceReport, StorageError> {
        SqliteStorage::advance_working(self, req)
            .await
            .map_err(StorageError::from)
    }

    async fn advance_working_set(
        &self,
        ops: Vec<WorkingSetOp>,
    ) -> Result<Vec<WorkingAdvanceReport>, StorageError> {
        SqliteStorage::advance_working_set(self, ops)
            .await
            .map_err(StorageError::from)
    }

    async fn max_working_seq_in_band(
        &self,
        scope: &Scope,
        id: &NodeId,
        band: i64,
    ) -> Result<Option<i64>, StorageError> {
        SqliteStorage::max_working_seq_in_band(self, scope, id, band)
            .await
            .map_err(StorageError::from)
    }

    async fn promote_working(&self, req: PromoteWorking) -> Result<PromoteReport, StorageError> {
        SqliteStorage::promote_working(self, req)
            .await
            .map_err(StorageError::from)
    }

    async fn reconcile_working_band(
        &self,
        r: &ArtifactRef,
        head_band: i64,
    ) -> Result<ReconcileReport, StorageError> {
        SqliteStorage::reconcile_working_band(self, r, head_band)
            .await
            .map_err(StorageError::from)
    }

    async fn abandon_working_band(&self, r: &ArtifactRef) -> Result<AbandonReport, StorageError> {
        SqliteStorage::abandon_working_band(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn has_open_working_edge(
        &self,
        scope: &Scope,
        band: i64,
        baseline: Option<Snapshot>,
    ) -> Result<bool, StorageError> {
        SqliteStorage::has_open_working_edge(self, scope, band, baseline)
            .await
            .map_err(StorageError::from)
    }

    async fn working_band_state(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<WorkingBandState>, StorageError> {
        SqliteStorage::working_band_state(self, r)
            .await
            .map_err(StorageError::from)
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        SqliteStorage::get_node(self, scope, id)
            .await
            .map_err(StorageError::from)
    }

    fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::work_pending_request_ids(self, scope, at),
            |row| row.map_err(StorageError::from),
        ))
    }

    fn work_addressed_ids(
        &self,
        scope: Scope,
        at: Snapshot,
        recipients: Vec<String>,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::work_addressed_ids(self, scope, at, recipients),
            |row| row.map_err(StorageError::from),
        ))
    }

    async fn work_recipient_removals(
        &self,
        scope: &Scope,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<Vec<String>>, StorageError> {
        SqliteStorage::work_recipient_removals(self, scope, card, at)
            .await
            .map_err(StorageError::from)
    }

    async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, StorageError> {
        SqliteStorage::work_card_facts_of(self, scope, cards, at)
            .await
            .map_err(StorageError::from)
    }

    async fn work_card_orders_in(
        &self,
        scope: &Scope,
        columns: &[String],
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardOrder>, StorageError> {
        SqliteStorage::work_card_orders_in(self, scope, columns, at)
            .await
            .map_err(StorageError::from)
    }

    async fn work_card_places(
        &self,
        scope: &Scope,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, StorageError> {
        SqliteStorage::work_card_places(self, scope, at)
            .await
            .map_err(StorageError::from)
    }

    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        SqliteStorage::get_node_at(self, scope, id, at)
            .await
            .map_err(StorageError::from)
    }

    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        SqliteStorage::get_node_pairs(self, scope, pairs)
            .await
            .map(|rows| {
                rows.into_iter()
                    .map(|row| row.map_err(StorageError::from))
                    .collect()
            })
            .map_err(StorageError::from)
    }

    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::nodes_by_ids_at(self, scope, ids, at),
            |row| row.map_err(StorageError::from),
        ))
    }

    fn node_versions_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::node_versions_by_ids_at(self, scope, ids, at),
            |row| row.map_err(StorageError::from),
        ))
    }

    fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::work_validation_nodes_at(self, scope, ids, at),
            |row| row.map_err(StorageError::from),
        ))
    }

    fn node_labels_by_ids(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        snapshot: Option<hylla_model::SnapshotPredicate>,
    ) -> BoxStream<'_, Result<hylla_storage::NodeLabelRow, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::node_labels_by_ids(self, scope, ids, snapshot),
            |row| row.map_err(StorageError::from),
        ))
    }

    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::edges_by_ids_at(self, scope, ids, incoming, kinds, at),
            |row| row.map_err(StorageError::from),
        ))
    }

    async fn admit_work_embedding_job(
        &self,
        scope: &ArtifactRef,
        declaration: &hylla_storage::WorkEmbeddingDeclarationId,
    ) -> Result<hylla_storage::WorkEmbeddingJob, StorageError> {
        SqliteStorage::admit_work_embedding_job(self, scope, declaration)
            .await
            .map_err(StorageError::from)
    }

    async fn claim_work_embedding_job(
        &self,
        job_uuid: &str,
        owner_uuid: &str,
        lease: hylla_storage::WorkEmbeddingJobLease,
    ) -> Result<hylla_storage::WorkEmbeddingJobFence, StorageError> {
        SqliteStorage::claim_work_embedding_job(self, job_uuid, owner_uuid, lease)
            .await
            .map_err(StorageError::from)
    }

    async fn renew_work_embedding_job(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        lease: hylla_storage::WorkEmbeddingJobLease,
    ) -> Result<hylla_storage::WorkEmbeddingJobFence, StorageError> {
        SqliteStorage::renew_work_embedding_job(self, fence, lease)
            .await
            .map_err(StorageError::from)
    }

    async fn validate_work_embedding_job_fence(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        SqliteStorage::validate_work_embedding_job_fence(self, fence, now_ms)
            .await
            .map_err(StorageError::from)
    }

    async fn checkpoint_work_embedding_result(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        batch: hylla_storage::WorkEmbeddingAcceptedBatch,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, StorageError> {
        SqliteStorage::checkpoint_work_embedding_result(self, fence, batch, now_ms)
            .await
            .map_err(StorageError::from)
    }

    async fn publish_work_embedding_accepted_attempt(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        attempt_uuid: &str,
        scope: &ArtifactRef,
        declaration: &hylla_storage::WorkEmbeddingDeclarationId,
        now_ms: i64,
    ) -> Result<hylla_storage::WorkEmbeddingJobResult, StorageError> {
        SqliteStorage::publish_work_embedding_accepted_attempt(
            self,
            fence,
            attempt_uuid,
            scope,
            declaration,
            now_ms,
        )
        .await
        .map_err(StorageError::from)
    }

    async fn work_embedding_result(
        &self,
        fence: &hylla_storage::WorkEmbeddingJobFence,
        attempt_uuid: &str,
        now_ms: i64,
    ) -> Result<Option<hylla_storage::WorkEmbeddingJobResult>, StorageError> {
        SqliteStorage::work_embedding_result(self, fence, attempt_uuid, now_ms)
            .await
            .map_err(StorageError::from)
    }

    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        SqliteStorage::ensure_work_receipt_schema(self)
            .await
            .map_err(StorageError::from)
    }

    async fn work_receipt_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkReceiptProjectionState, StorageError> {
        SqliteStorage::work_receipt_projection_state(self, scope)
            .await
            .map_err(StorageError::from)
    }

    async fn publish_work_receipt_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkReceiptRoute],
    ) -> Result<bool, StorageError> {
        SqliteStorage::publish_work_receipt_routes(self, scope, generation, routes)
            .await
            .map_err(StorageError::from)
    }

    async fn work_addressed_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkReceiptProjectionState, StorageError> {
        SqliteStorage::work_addressed_projection_state(self, scope)
            .await
            .map_err(StorageError::from)
    }

    async fn publish_work_addressed_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<bool, StorageError> {
        SqliteStorage::publish_work_addressed_routes(self, scope, generation, routes)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_work_addressed_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<ApplyReport, StorageError> {
        SqliteStorage::apply_work_addressed_forward(self, cs, expect, routes)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_work_receipts_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        routes: &[hylla_storage::WorkReceiptRoute],
    ) -> Result<ApplyReport, StorageError> {
        SqliteStorage::apply_work_receipts_forward(self, cs, expect, routes)
            .await
            .map_err(StorageError::from)
    }

    fn work_receipt_edges_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::work_receipt_edges_at(self, scope, ids, recipients, at),
            |row| row.map_err(StorageError::from),
        ))
    }

    async fn stamp_work_receipts(
        &self,
        scope: &Scope,
        stamps: &[hylla_storage::WorkReceiptStamp],
    ) -> Result<hylla_storage::WorkReceiptStamped, StorageError> {
        SqliteStorage::stamp_work_receipts(self, scope, stamps)
            .await
            .map_err(StorageError::from)
    }

    fn work_receipts_of_items(
        &self,
        scope: &Scope,
        items: &[NodeId],
    ) -> BoxStream<'_, Result<hylla_storage::WorkReceiptRow, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::work_receipts_of_items(self, scope, items),
            |row| row.map_err(StorageError::from),
        ))
    }

    fn work_receipts_of_recipients(
        &self,
        scope: &Scope,
        recipients: &[String],
    ) -> BoxStream<'_, Result<hylla_storage::WorkReceiptRow, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::work_receipts_of_recipients(self, scope, recipients),
            |row| row.map_err(StorageError::from),
        ))
    }

    fn work_receipts_changed_since(
        &self,
        scope: &Scope,
        since: Snapshot,
    ) -> BoxStream<'_, Result<hylla_storage::WorkReceiptRow, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::work_receipts_changed_since(self, scope, since),
            |row| row.map_err(StorageError::from),
        ))
    }

    async fn work_changes_since(
        &self,
        scope: &Scope,
        recipients: &[String],
        since: Snapshot,
        limit: NonZeroU32,
    ) -> Result<hylla_storage::WorkChanges, StorageError> {
        SqliteStorage::work_changes_since(self, scope, recipients, since, limit)
            .await
            .map_err(StorageError::from)
    }

    async fn lean_board_write(
        &self,
        scope: &Scope,
        write: &hylla_storage::LeanBoardWrite,
    ) -> Result<hylla_storage::LeanBoardWritten, StorageError> {
        SqliteStorage::lean_board_write(self, scope, write)
            .await
            .map_err(StorageError::from)
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::nodes(self, q),
            |r| r.map_err(StorageError::from),
        ))
    }

    // Overrides the trait's `nodes`-projecting default: this adapter can select
    // the id column itself, so a membership drain never hydrates the payload.
    fn node_ids(&self, q: NodeQuery) -> BoxStream<'_, Result<NodeId, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::node_ids(self, q),
            |r| r.map_err(StorageError::from),
        ))
    }

    // Overrides the trait's `nodes`-projecting default: this adapter selects
    // the four columns a drawing keeps, so a whole-scope drawing reads no body.
    fn graph_nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<GraphNodeRow, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::graph_nodes(self, q),
            |r| r.map_err(StorageError::from),
        ))
    }

    // Overrides the trait's `edges`-projecting default: the ends, family and
    // verb only, with no provenance column read.
    fn graph_edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<GraphEdgeRow, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::graph_edges(self, q),
            |r| r.map_err(StorageError::from),
        ))
    }

    // Overrides the trait's whole-scope default: the primary key leads with the
    // id inside a scope, so this seeks the range and never touches another row.
    fn open_nodes_with_id_prefix(
        &self,
        scope: &Scope,
        prefix: &str,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::open_nodes_with_id_prefix(self, scope, prefix),
            |r| r.map_err(StorageError::from),
        ))
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        SqliteStorage::nodes_page(self, q, limit, after)
            .await
            .map_err(StorageError::from)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        Box::pin(futures::StreamExt::map(
            SqliteStorage::edges(self, q),
            |r| r.map_err(StorageError::from),
        ))
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        SqliteStorage::edges_page(self, q, limit, after)
            .await
            .map_err(StorageError::from)
    }

    async fn dep_drift(&self, _r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        Ok(Vec::new())
    }

    async fn latest_open_snapshot(&self, scope: &Scope) -> Result<i64, StorageError> {
        SqliteStorage::latest_open_snapshot(self, scope)
            .await
            .map_err(StorageError::from)
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        SqliteStorage::graph_head(self, scope)
            .await
            .map_err(StorageError::from)
    }

    // Overrides the trait's draining default: one aggregate, no row body read.
    async fn node_counts(&self, q: NodeQuery) -> Result<Vec<NodeKindCount>, StorageError> {
        SqliteStorage::node_counts(self, q)
            .await
            .map_err(StorageError::from)
    }

    // Overrides the trait's draining default: one aggregate, no row read whole.
    async fn edge_counts(&self, q: EdgeQuery) -> Result<Vec<EdgeLabelCount>, StorageError> {
        SqliteStorage::edge_counts(self, q)
            .await
            .map_err(StorageError::from)
    }

    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        SqliteStorage::high_water(self, scope)
            .await
            .map_err(StorageError::from)
    }

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        SqliteStorage::search(self, q)
            .await
            .map_err(StorageError::from)
    }

    async fn keyword_prefix_ids(
        &self,
        scope: &Scope,
        prefix: &str,
        at: Snapshot,
    ) -> Result<Vec<NodeId>, StorageError> {
        SqliteStorage::keyword_prefix_ids(self, scope, prefix, at)
            .await
            .map_err(StorageError::from)
    }

    async fn keyword_terms_at(
        &self,
        scope: &Scope,
        words: &[String],
        prefix: Option<&str>,
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        SqliteStorage::keyword_terms_at(self, scope, words, prefix, at)
            .await
            .map_err(StorageError::from)
    }

    async fn keyword_hits_of(
        &self,
        q: SearchQuery,
        rows: &[NodeId],
    ) -> Result<Vec<SearchHit>, StorageError> {
        SqliteStorage::keyword_hits_of(self, q, rows)
            .await
            .map_err(StorageError::from)
    }

    async fn keyword_terms_of(
        &self,
        scope: &Scope,
        words: &[String],
        rows: &[NodeId],
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        SqliteStorage::keyword_terms_of(self, scope, words, rows, at)
            .await
            .map_err(StorageError::from)
    }

    async fn work_entry_hits(
        &self,
        scope: &Scope,
        whole: &[String],
        prefix: Option<&str>,
        at: Snapshot,
        offered: std::sync::Arc<std::collections::HashSet<NodeId>>,
        want: u32,
        skip: u64,
    ) -> Result<hylla_storage::WorkEntryWalk, StorageError> {
        SqliteStorage::work_entry_hits(self, scope, whole, prefix, at, offered, want, skip)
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

    async fn visit_graph(
        &self,
        artifact: &ArtifactRef,
        at: Snapshot,
        visitor: Arc<dyn hylla_storage::GraphVisitor>,
    ) -> Result<(), StorageError> {
        SqliteStorage::visit_graph(self, artifact, at, visitor)
            .await
            .map_err(StorageError::from)
    }
}

/// Renders a [`Scope`] as its storage columns: `(scope_kind, artifact_id,
/// branch)`.
///
/// Corpus scope has no artifact identity, so its `artifact_id`/`branch`
/// columns are the empty string rather than `NULL` — this keeps the
/// composite `PRIMARY KEY`/index columns non-nullable, which SQLite
/// needs for `PRIMARY KEY` uniqueness to behave as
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
impl SqliteStorage {
    /// Opens a handle that waits out a rival handle's write lock.
    ///
    /// Two stores on one file contend through SQLite's file lock, and a store
    /// with no declared policy refuses a held lock at once. A test racing two
    /// handles over one ROW declares a wait, or it races over the lock
    /// instead and never reaches the row.
    pub(crate) async fn open_local_waiting(path: impl AsRef<Path>) -> Self {
        let storage = Self::open_local(path).await.expect("open handle");
        storage
            .configure_write_contention(
                WriteContention::from_millis(5_000, 8, 5, 200).expect("valid policy"),
            )
            .await
            .expect("declare write contention");
        storage
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use hylla_model::Snapshot;
    use pretty_assertions::assert_eq;
    use rusqlite::TransactionBehavior;
    use tokio::sync::oneshot;
    use tokio::time::timeout;

    use super::*;

    #[tokio::test]
    async fn read_only_open_never_creates_and_refuses_writes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("corpus.db");
        assert!(SqliteStorage::open_read_only(&path).await.is_err());
        assert!(!path.exists(), "read-only open created a database");
        let writer = SqliteStorage::open_local(&path).await.unwrap();
        writer
            .conn
            .execute("CREATE TABLE probe (x INTEGER)", ())
            .await
            .unwrap();
        writer
            .conn
            .execute("INSERT INTO probe VALUES (7)", ())
            .await
            .unwrap();
        drop(writer);
        let reader = SqliteStorage::open_read_only(&path).await.unwrap();
        let mut rows = reader.conn.query("SELECT x FROM probe", ()).await.unwrap();
        assert!(rows.next().await.unwrap().is_some());
        assert!(rows.next().await.unwrap().is_none());
        assert!(
            reader
                .conn
                .execute("INSERT INTO probe VALUES (8)", ())
                .await
                .is_err()
        );
    }

    /// Only a file has a journal to switch; an in-memory store keeps SQLite's
    /// memory journal.
    #[tokio::test]
    async fn an_in_memory_store_keeps_its_memory_journal() {
        let store = SqliteStorage::open_in_memory().await.unwrap();
        let mode: String = store
            .conn
            .with_conn(|conn| {
                Ok::<String, SqliteError>(
                    conn.query_row("PRAGMA journal_mode", (), |row| row.get(0))?,
                )
            })
            .await
            .unwrap();
        assert_eq!(mode, "memory");
    }

    /// A board test opens its in-memory store in the board role; the store
    /// stays in memory and keeps the role it was given.
    #[tokio::test]
    async fn open_in_memory_as_keeps_the_role_and_stays_in_memory() {
        for (case, role) in [("corpus", StoreRole::Corpus), ("work", StoreRole::Work)] {
            let store = SqliteStorage::open_in_memory_as(role).await.expect(case);
            assert_eq!(store.role(), role, "{case}");
            assert_eq!(store.conn.database(), ":memory:", "{case}");
        }
    }

    /// Each file opener refuses SQLite's `:memory:` name and names the
    /// in-memory opener: its two connections would each get an empty database.
    #[tokio::test]
    async fn file_openers_refuse_the_memory_name() {
        let policy = WriteContention::from_millis(5_000, 8, 5, 200).expect("policy");
        let cases: [(&str, Result<SqliteStorage, SqliteError>); 3] = [
            ("open_local", SqliteStorage::open_local(":memory:").await),
            (
                "open_local_as",
                SqliteStorage::open_local_as(":memory:", StoreRole::Work).await,
            ),
            (
                "open_corpus_file",
                SqliteStorage::open_corpus_file(":memory:", policy)
                    .await
                    .map(|(storage, _)| storage),
            ),
        ];
        for (case, opened) in cases {
            match opened {
                Err(err @ SqliteError::MemoryNameIsNoFile) => {
                    assert!(err.to_string().contains("open_in_memory"), "{case}: {err}");
                }
                Err(other) => panic!("{case}: wrong error {other}"),
                Ok(_) => panic!("{case}: opened `:memory:` as a file"),
            }
        }
    }

    #[tokio::test]
    async fn open_in_memory_succeeds_and_is_usable() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // A fresh in-memory connection can run an arbitrary statement —
        // proves the connection is live, not just constructed.
        storage
            .conn
            .execute("CREATE TABLE probe (x INTEGER)", ())
            .await
            .expect("probe table");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn clone_write_waits_for_another_tasks_open_transaction_then_completes() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");

        let first = storage.clone();
        let second = storage.clone();
        let (opened_tx, opened_rx) = oneshot::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();

        let first_task = tokio::spawn(async move {
            first
                .conn
                .with_conn_once(move |conn| {
                    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                    tx.execute(
                        "INSERT INTO artifacts
                            (artifact_id, branch, display_name, latest_version)
                         VALUES ('first', 'main', 'first', 1)",
                        (),
                    )?;
                    opened_tx.send(()).expect("announce open transaction");
                    release_rx
                        .recv_timeout(Duration::from_secs(60))
                        .expect("release first transaction");
                    tx.commit()?;
                    Ok(())
                })
                .await
                .expect("first transaction");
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

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn independently_opened_stores_do_not_share_a_write_gate() {
        let first = SqliteStorage::open_in_memory().await.expect("first");
        let second = SqliteStorage::open_in_memory().await.expect("second");
        second.ensure_schema().await.expect("schema");
        let (held_tx, held_rx) = oneshot::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let holder = tokio::spawn(async move {
            first
                .conn
                .with_conn_once(move |_| {
                    held_tx.send(()).expect("announce the held connection");
                    release_rx
                        .recv_timeout(Duration::from_secs(60))
                        .expect("release the held connection");
                    Ok(())
                })
                .await
        });
        held_rx.await.expect("first store's connection is held");

        timeout(Duration::from_secs(5), second.list_artifacts())
            .await
            .expect("independent store has an independent gate")
            .expect("list artifacts");

        release_tx.send(()).expect("release first store");
        holder.await.expect("holder task").expect("held operation");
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

    /// `SqliteError`'s `Display` is the SECOND renderer of the abandon remedy,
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
            let rendered = SqliteError::IngestPayloadVersionUnsupported {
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
