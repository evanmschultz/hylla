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
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery,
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
    pub latest_version: hylla_model::Version,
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

    /// The SOLE write primitive: applies `cs` atomically — every node/edge
    /// upsert and every file eviction in the batch lands, or none of it
    /// does. Adapters validate the whole batch (see
    /// `ChangeSet::validate`/`StorageError::Validation`) before issuing any
    /// write.
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError>;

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
        use hylla_model::Version;
        use pretty_assertions::assert_eq;

        let m = ArtifactMeta {
            display_name: "foo".to_string(),
            latest_version: Version::new(3),
        };
        let json = serde_json::to_string(&m).unwrap();
        let back: ArtifactMeta = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);
    }
}
