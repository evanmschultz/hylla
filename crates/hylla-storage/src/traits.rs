//! The `Storage` port — the single trait the embedded backend adapter
//! (`hylla-storage-libsql`) implements. It stays a trait, not a concrete type,
//! so the SPEC-planned storage seam remains a real dependency-inversion port.
//!
//! Per `docs/RUST_REWRITE_EVALUATION.md` storage-model CHANGE item, this
//! collapses the Go MVP's five uncoordinated write methods into one atomic
//! [`Storage::apply`], and replaces its silent `first:100`-shaped reads with
//! cursor-drained streams (`nodes`/`edges`) as the default plus an explicit,
//! `NonZeroU32`-limited, `truncated`-reporting paged form
//! (`nodes_page`/`edges_page`) for callers that want bounded results (SPEC
//! §1.1.22 NO SILENT CAPS). `#[async_trait]` is required to keep this trait
//! object-safe with `async fn`s — every consumer (`GraphCheck::run(&self,
//! store: &dyn Storage, ...)`, the FE API, the MCP tool handlers) needs
//! `&dyn Storage`, not a generic parameter.

use std::num::NonZeroU32;

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, HashHex, Node,
    NodeId, NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use serde::{Deserialize, Serialize};

use crate::error::StorageError;

/// Metadata about an artifact tracked by storage, separate from the graph
/// content itself.
///
/// This lives in `hylla-storage` rather than `hylla-model` because it is a
/// storage-bookkeeping concept (what does the adapter know about this
/// artifact key), not a pure graph domain shape shared by every crate —
/// `hylla-model` stays IO/storage-concept-free per its own module doc.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactMeta {
    /// Human-readable label for the artifact (e.g. a repo's display name).
    pub display_name: String,
    /// The highest version this artifact has been ingested at.
    pub latest_version: hylla_model::Snapshot,
}

/// One persisted snapshot↔version mapping row (SPEC §3.1.2.2, F4 ruling).
///
/// Links a committed [`Snapshot`] to the release identity it corresponds to,
/// so a later time-travel deps-context query (§3.1.2 named consumer) can turn
/// a release-version or git-hash range into snapshot bounds. Written write-once
/// at ingest (V6) and `hylla_gdd_commit` (V3); read back by the MCP range
/// resolver (V4). This unit lands the surface + contract lock only.
///
/// Storage stays snapshot/int-domain (F12): `version` is the raw release
/// identity `i64` (the eventual `hylla_model::Version::value()` packing),
/// carried opaquely here rather than as a release type — the storage layer
/// never interprets it. Every release-side field is `Option`: an artifact with
/// no release notion (§3.1.2.1) records a `version: None` row, and a
/// non-git ingest records `git_hash: None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotVersion {
    /// The committed snapshot this mapping is keyed at (packed `i64`).
    pub snapshot: Snapshot,
    /// The release-identity `i64`, or `None` when the artifact has no release
    /// notion (§3.1.2.1) — stored `NULL`, never coerced to `0`.
    pub version: Option<i64>,
    /// The display/prerelease label carried alongside the packed release
    /// value (never itself packed), or `None`.
    pub label: Option<String>,
    /// The source commit hash provenance for this snapshot, or `None` for a
    /// non-git ingest.
    pub git_hash: Option<String>,
}

/// The graph-leg compare-and-set expectation for one GDD edit (SPEC
/// §6.7.6.2).
///
/// A GDD file edit lands file-first; the graph leg then re-ingests the edited
/// node in a SEPARATE short transaction ([`Storage::apply_cas`]). Between the
/// `node_id → locator` resolve and that graph write, another writer could
/// have mutated the same node. This expectation is the compare-and-set
/// predicate that closes that window: the write proceeds ONLY if the node's
/// currently-open row still matches BOTH fields — otherwise the drift is a
/// LOUD [`crate::StorageError::CasDrift`], never a silent no-op that orphans
/// the already-landed file edit from its graph projection.
///
/// - `expected_version_start` — the node's monotonic snapshot lineage
///   (§3.1.2, forward-only §3.1.13). This is what closes ABA: content
///   A→B→A returns `region_hash` to its original value, but every STRUCTURAL
///   mutation bumps `version_start`, so a stale expectation can never match a
///   round-tripped row. (Enrichment submits write in place at the SAME
///   `version_start` and are invisible to this gate — which is why
///   [`Storage::apply_cas`] grafts the open row's enrichment inside its own
///   transaction instead of trusting the batch's.)
/// - `expected_region_hash` — the content anchor: the pre-edit `region_hash`
///   the file leg was resolved against. A concurrent edit to THIS node
///   changes it (§6.7.6.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CasExpectation {
    /// Identity of the node the CAS gates.
    pub node_id: NodeId,
    /// The `version_start` the node's open row must still carry.
    pub expected_version_start: Snapshot,
    /// The `region_hash` the node's open-row locator must still carry.
    pub expected_region_hash: HashHex,
}

/// The storage port: schema lifecycle, artifact bookkeeping, the sole atomic
/// write primitive, cursor-drained + paged reads, dependency drift, and the
/// search/vector capability surface.
///
/// `Send + Sync` because adapters are shared across the async runtime's
/// worker threads (held behind an `Arc<dyn Storage>` by every consumer).
#[async_trait]
pub trait Storage: Send + Sync {
    /// Idempotently creates/migrates whatever schema this adapter needs
    /// (tables, FTS5 virtual tables, vector indexes). Safe to call on an
    /// already-initialized store.
    async fn ensure_schema(&self) -> Result<(), StorageError>;

    /// Inserts or updates the [`ArtifactMeta`] row for `r`.
    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError>;

    /// Reads the [`ArtifactMeta`] for `r`.
    ///
    /// # Errors
    /// Returns [`StorageError::ArtifactNotFound`] if no row exists — never a
    /// zero-value `ArtifactMeta`, matching the identity-triple round-trip
    /// contract this rebuild locks in.
    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError>;

    /// Deletes the artifact's bookkeeping row (not its graph content — that
    /// is evicted via `ChangeSet::evict_file_paths` through `apply`).
    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError>;

    /// Lists every tracked artifact with its metadata in one call, so a
    /// caller (e.g. the FE artifact picker) never needs a
    /// list-then-N-lookups round trip.
    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError>;

    /// Records the write-once snapshot↔version mapping row for `r` (SPEC
    /// §3.1.2.2, F4 ruling). Written at ingest (V6) and `hylla_gdd_commit`
    /// (V3).
    ///
    /// The mapping is WRITE-ONCE per `(artifact_id, branch, snapshot)`:
    /// re-recording the same key is a caller bug (double-ingest / double-commit
    /// at one snapshot) and fails LOUD with
    /// [`StorageError::SnapshotVersionConflict`], zero writes — never a silent
    /// overwrite, since a wrong version/hash silently replacing the durable
    /// mapping would poison the time-travel deps-context query §3.1.2 names as
    /// its consumer.
    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError>;

    /// Reads every [`SnapshotVersion`] mapping row for `r`, ascending by
    /// snapshot (the natural time order the V4 range resolver walks). Empty
    /// `Vec` when the artifact has no mapping rows (e.g. only non-git ingests
    /// under the F11 no-record posture) — never an error.
    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError>;

    /// The SOLE write primitive: applies `cs` atomically — every node/edge
    /// upsert and every file eviction in the batch lands, or none of it
    /// does. Adapters validate the whole batch (see
    /// `ChangeSet::validate`/`StorageError::Validation`) before issuing any
    /// write.
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError>;

    /// The GDD graph-leg compare-and-set variant of [`Storage::apply`] (SPEC
    /// §6.7.6.2): applies `cs` atomically ONLY if the node named by `expect`
    /// still matches its [`CasExpectation`] — same `version_start` AND same
    /// `region_hash` on its currently-open row.
    ///
    /// The gate and the batch write run in ONE `BEGIN IMMEDIATE` transaction
    /// so no concurrent commit can slip between the check and the write
    /// (single-writer TOCTOU closure, §6.7.6.2). A drifted node fails LOUD
    /// with [`StorageError::CasDrift`] and writes nothing — never a silent
    /// no-op that would orphan the already-landed file edit. Adapters retry a
    /// bounded number of times on transient lock contention, each on a fresh
    /// transaction.
    ///
    /// `cs` must contain the node identified by `expect.node_id` (this is the
    /// structural re-ingest of a GDD edit).
    ///
    /// Enrichment channel: `hylla_submit_summary` writes enrichment IN PLACE
    /// at an unchanged `version_start`, invisible to the version/region gate.
    /// Adapters therefore re-read each batch node's currently-open enrichment
    /// inside the SAME transaction and carry it into the write ("structural
    /// re-ingest never touches enrichment" enforced at commit time), so a
    /// concurrent summary submit is never silently reverted by a batch built
    /// from a stale read.
    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError>;

    /// Reads one node by id within `scope`.
    ///
    /// # Errors
    /// Returns [`StorageError::NodeNotFound`] if no row matches — never a
    /// default-constructed node.
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError>;

    /// Streams every node matching `q`, cursor-drained by the adapter
    /// internally — this is the DEFAULT read shape (SPEC §1.1.22 NO SILENT
    /// CAPS): a caller iterating this stream to completion sees every
    /// matching row, full stop, with no implicit page-size cap.
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>>;

    /// Reads one bounded page of nodes matching `q`.
    ///
    /// `limit` is the ONLY way fewer-than-all rows are returned, and the
    /// resulting [`Page::truncated`] flag says so explicitly — there is no
    /// implicit cap this method can apply beyond what the caller asked for.
    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError>;

    /// Streams every edge matching `q` — see [`Storage::nodes`] for the
    /// cursor-drained-by-default contract this mirrors.
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>>;

    /// Reads one bounded page of edges matching `q` — see
    /// [`Storage::nodes_page`] for the explicit-limit/`truncated` contract
    /// this mirrors.
    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError>;

    /// Reports dependency drift (out-of-date/vulnerable/yanked) for `r`'s
    /// current manifest/lockfile surface (SPEC §6.12 vuln cross-surface
    /// JOIN).
    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError>;

    /// Runs `q` against the storage-backed search capability (keyword
    /// and/or vector, adapter-defined blend), returning one bounded page of
    /// hits with the same explicit-truncation contract as `nodes_page`.
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError>;

    /// Capability probe: `Some` if this adapter backs a dedicated vector
    /// index, `None` if it does not (callers must not assume every adapter
    /// supports vector search — this is how they check before relying on
    /// it, rather than getting a runtime "unsupported" error).
    fn vector(&self) -> Option<&dyn VectorIndex>;
}

/// The vector-search capability, exposed only by adapters that back one
/// (probed via [`Storage::vector`]).
///
/// Kept as its own trait rather than folded into `Storage::search` because
/// not every adapter backs a vector index (SPEC-open: "vector-index home"),
/// and a capability probe returning `Option<&dyn VectorIndex>` is how a
/// caller finds out without a runtime "unsupported" error path.
#[async_trait]
pub trait VectorIndex: Send + Sync {
    /// Returns the `k` nearest hits to `embedding`, optionally restricted to
    /// `scope`. `k` is `NonZeroU32` for the same no-silent-cap reason as
    /// every other bounded read in this crate — there is no default k.
    async fn top_k(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
    ) -> Result<Vec<SearchHit>, StorageError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trait-object-safety proof: if `Storage` were not object-safe (e.g. an
    /// async fn without `#[async_trait]`, or a method with a generic type
    /// parameter), this function signature would fail to compile.
    fn _assert_storage_is_object_safe(_storage: &dyn Storage) {}

    /// Same proof for the vector-index capability trait.
    fn _assert_vector_index_is_object_safe(_index: &dyn VectorIndex) {}

    /// `Arc<dyn Storage>` is the shape every real consumer (FE API, MCP tool
    /// handlers, `GraphCheck::run`) actually holds — proves `Send + Sync`
    /// held together with object-safety, not just object-safety alone.
    fn _assert_arc_dyn_storage_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<std::sync::Arc<dyn Storage>>();
    }

    #[test]
    fn artifact_meta_serde_round_trips() {
        use hylla_model::Snapshot;
        use pretty_assertions::assert_eq;

        let m = ArtifactMeta {
            display_name: "foo".to_string(),
            latest_version: Snapshot::new(3),
        };
        let json = serde_json::to_string(&m).unwrap();
        let back: ArtifactMeta = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn snapshot_version_serde_round_trips_incl_null_version() {
        use hylla_model::Snapshot;
        use pretty_assertions::assert_eq;

        // A version-NULL row (§3.1.2.1) must round-trip its `None`s as JSON
        // `null`, never coercing to Some(0)/"".
        let rec = SnapshotVersion {
            snapshot: Snapshot::committed(3).unwrap(),
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
        };
        let json = serde_json::to_string(&rec).unwrap();
        let back: SnapshotVersion = serde_json::from_str(&json).unwrap();
        assert_eq!(back, rec);
    }
}
