//! Embedded (libsql) storage adapter for Hylla — the primary, no-Docker
//! backend (SPEC "embedded backend = libsql 0.9.30 now" ruling,
//! `docs/MVP_BUILD_PLAN.md` preamble).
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
pub mod cursor;
pub mod external_facts;
pub mod mapping;
pub mod page;
pub mod promote;
pub mod reads;
pub mod reconcile;
pub mod schema;
pub mod search;
pub mod vector;

use std::collections::HashMap;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, ChangeSetError, Cursor, DriftFinding, Edge, EdgeFamily,
    EdgeQuery, ModelError, Node, NodeId, NodeQuery, Page, Scope, SearchHit, SearchQuery,
};
use hylla_storage::error::WorkingEdgeConflict;
use hylla_storage::{
    AbandonReport, Activation, ArtifactMeta, CasExpectation, DoiBinding, ExternalFact, GraphHead,
    PromoteReport, PromoteWorking, ReconcileReport, SnapshotVersion, Storage, StorageError,
    VectorIndex, WorkingAdvance, WorkingAdvanceConflict, WorkingAdvanceReport, WorkingBandState,
    WorkingSetOp,
};
use libsql::{Builder, Connection};
use thiserror::Error;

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
    /// `ChangeSet` write here is exactly the residue the NEXT ingest's
    /// `reconcile_working_band` would silently sweep — data loss waiting to
    /// happen (the F1 shadow-merge raw `v.value()+1` class). Working-band rows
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

    /// `record_snapshot_version` hit an existing `(artifact_id, branch,
    /// snapshot)` mapping key (SPEC §3.1.2.2, F4 ruling): the mapping is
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
    Backend(#[from] libsql::Error),

    /// A stored JSON column (locator/enrichment) failed to (de)serialize.
    #[error("failed to (de)serialize a stored JSON column: {0}")]
    Json(#[from] serde_json::Error),

    /// `apply_cas`'s compare-and-set predicate did not hold (SPEC §6.7.6.2):
    /// the target node's open row drifted (concurrent mutation, eviction, or
    /// ABA caught by `version_start`) between the GDD file-edit resolve and
    /// the graph write. Loud, zero writes — mirrors
    /// [`hylla_storage::StorageError::CasDrift`].
    #[error("CAS drift on node {id}: {detail}")]
    CasDrift {
        /// The node whose open row failed the compare-and-set.
        id: NodeId,
        /// Which field drifted, for diagnostics (callers branch on variant).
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
    /// Loud reject rather than a silent last-writer-wins (§6.3.2.5 no mixed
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

    /// [`crate::vector::LibsqlStorage::ensure_vector_schema`] opened a database
    /// whose EXISTING `node_embeddings` table was built for a `F32_BLOB(n)`
    /// width that differs from the width this store is now configured for.
    /// Silently re-creating the table or writing mixed-width rows into it would
    /// corrupt the ANN index (SPEC §6.3.2.5 — never a silent re-create / mixed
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
    /// there). Fails LOUD naming the collision count (SPEC §1.1.22 NO SILENT
    /// CAPS), never a silent last-writer-wins backfill that drops a vector.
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
    /// exactly what the full WG6 shape is missing (SPEC §1.1.22 NO SILENT CAPS),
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
    /// every-language results (the exact silent-cap failure class SPEC
    /// §1.1.22 forbids for a filter parameter that exists specifically to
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
    /// (`ArtifactNotFound`, `Validation`) and wrapping everything else
    /// opaquely in `Backend` — the same "callers branch on variant, adapters
    /// don't invent their own error type the port has to know about"
    /// contract `hylla_storage::StorageError`'s own doc comment describes.
    fn from(err: LibsqlError) -> Self {
        match err {
            LibsqlError::ArtifactNotFound(r) => hylla_storage::StorageError::ArtifactNotFound(r),
            LibsqlError::Validation(e) => hylla_storage::StorageError::Validation(e),
            LibsqlError::NodeNotFound { scope, id } => {
                hylla_storage::StorageError::NodeNotFound { scope, id }
            }
            LibsqlError::CasDrift { id, detail } => {
                hylla_storage::StorageError::CasDrift { id, detail }
            }
            LibsqlError::DuplicateBatchIdentity { id, detail } => {
                hylla_storage::StorageError::DuplicateBatchIdentity { id, detail }
            }
            LibsqlError::SnapshotVersionConflict { artifact, snapshot } => {
                hylla_storage::StorageError::SnapshotVersionConflict { artifact, snapshot }
            }
            LibsqlError::SnapshotVersionSchemeMissing { artifact, snapshot } => {
                hylla_storage::StorageError::SnapshotVersionSchemeMissing { artifact, snapshot }
            }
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
/// `Arc` (see libsql's own `Connection` doc). Concurrency contract (AF17,
/// DEFERRED.md): every clone shares that ONE connection, so a `BEGIN
/// IMMEDIATE` write txn ([`apply`](Self::apply)/[`apply_cas`](Self::apply_cas)/
/// [`advance_working_set`](Self::advance_working_set)) excludes only OTHER
/// connections — it does NOT serialize concurrent writers driving *clones* of
/// this handle, which would interleave inside one open fold txn (partial-state
/// reads, observed-then-rolled-back writes). SAFE as wired today: a single
/// writer per artifact/branch (ingest single-writer apply; GDD CAS one leg at
/// a time). NOT safe for concurrent multi-writer sharing — a per-op connection
/// pool or a write-serializing mutex is the ratified-deferred fix (AF17;
/// blocked on retaining the `db` [`libsql::Database`] handle the `open_*`
/// constructors currently drop, plus a shared `:memory:` substrate). Cloning
/// itself is always memory-safe; only concurrent multi-writer is the gap.
#[derive(Clone)]
pub struct LibsqlStorage {
    pub(crate) conn: Connection,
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
            embedding_dim: Arc::new(OnceLock::new()),
        })
    }

    /// Opens (creating if absent) a local on-disk database file.
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] if libsql fails to open the database
    /// file or establish a connection.
    pub async fn open_local(path: impl AsRef<Path>) -> Result<Self, LibsqlError> {
        let db = Builder::new_local(path).build().await?;
        let conn = db.connect()?;
        Ok(Self {
            conn,
            embedding_dim: Arc::new(OnceLock::new()),
        })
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
    /// cannot match — the exact mixed-dimension corruption §6.3.2.5 forbids).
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
/// bookkeeping — SPEC §6.12's cross-surface JOIN is `hylla-deps`'s job, fed
/// by a future storage extension), so it honestly reports "nothing tracked
/// yet" via an empty `Vec` rather than a fabricated finding.
#[async_trait]
impl Storage for LibsqlStorage {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        LibsqlStorage::ensure_schema(self)
            .await
            .map_err(StorageError::from)?;
        self.ensure_search_schema()
            .await
            .map_err(StorageError::from)?;
        self.ensure_vector_schema()
            .await
            .map_err(StorageError::from)?;
        Ok(())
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
    use pretty_assertions::assert_eq;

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

    #[test]
    fn scope_columns_artifact_scope() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let scope = Scope::Artifact(artifact);
        let (kind, id, branch) = scope_columns(&scope);
        assert_eq!(kind, "artifact");
        assert_eq!(id, "github.com/me/foo");
        assert_eq!(branch, "main");
    }

    #[test]
    fn scope_columns_corpus_scope_is_empty_strings() {
        let (kind, id, branch) = scope_columns(&Scope::Corpus);
        assert_eq!(kind, "corpus");
        assert_eq!(id, "");
        assert_eq!(branch, "");
    }
}
