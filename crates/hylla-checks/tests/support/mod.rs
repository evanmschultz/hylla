//! Test-only real-backend [`Storage`] adapter for hylla-checks' fast
//! integration tier.
//!
//! `hylla-storage-sqlite::SqliteStorage` does not implement
//! `hylla_storage::Storage` yet — that wiring is Wave 1's search/vector unit
//! (`U1.9`), landed only once `search`/`vector` exist too. This crate's own
//! blocked-by list only requires the read/apply surface (`U1.8`), which
//! already exists as real `async fn`s hitting a real in-process SQLite
//! database (see `hylla_storage_sqlite`'s own module doc: "these stay
//! inherent methods until every trait method exists... names and signatures
//! already match the trait methods they will eventually satisfy").
//!
//! This wrapper is NOT a behavioral mock of `Storage`: every method
//! `hylla_checks` actually calls (`ensure_schema`, `apply`, `get_node`,
//! `nodes`, `nodes_page`, `edges`, `edges_page`, artifact bookkeeping)
//! forwards straight to `SqliteStorage`'s real implementation against a real
//! embedded database — the orphan rule just requires the delegation to live
//! in a locally-defined type (`Storage` and `SqliteStorage` are both foreign
//! to this crate). The two `Storage` methods no adapter has built yet
//! (`search`, `dep_drift`) and the `vector()` capability probe are never
//! called by anything under test here, so they fail loudly / report
//! "unsupported" rather than fabricate a result.

use std::num::NonZeroU32;

use async_trait::async_trait;
use futures::stream::{BoxStream, StreamExt};
use hylla_model::{
    ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId, NodeQuery, Page,
    Scope, SearchHit, SearchQuery,
};
use hylla_storage::{ArtifactMeta, Storage, StorageError, VectorIndex};
use hylla_storage_sqlite::SqliteStorage;
use thiserror::Error;

/// The error a stubbed capability this test wrapper does not back returns —
/// a fail-loud "not built yet" signal, never fabricated data.
#[derive(Debug, Error)]
#[error("{0} is not implemented by the fast-tier SQLite adapter yet (Wave 1 U1.9)")]
pub struct NotYetImplemented(pub &'static str);

/// Wraps a real, in-process [`SqliteStorage`] behind the `hylla_storage::Storage`
/// trait object hylla-checks' production code depends on.
pub struct TestStore(SqliteStorage);

impl TestStore {
    /// Opens a fresh in-memory SQLite database with schema applied — ready
    /// to use immediately, nothing shared across calls.
    pub async fn open() -> Self {
        let storage = SqliteStorage::open_in_memory()
            .await
            .expect("open in-memory SQLite database");
        storage
            .ensure_schema()
            .await
            .expect("ensure_schema against a fresh database");
        Self(storage)
    }
}

#[async_trait]
impl Storage for TestStore {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.0.ensure_schema().await.map_err(Into::into)
    }

    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        self.0.upsert_artifact(r, m).await.map_err(Into::into)
    }

    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.0.get_artifact(r).await.map_err(Into::into)
    }

    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        self.0.delete_artifact(r).await.map_err(Into::into)
    }

    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.0.list_artifacts().await.map_err(Into::into)
    }

    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &hylla_storage::SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.0
            .record_snapshot_version(r, mapping)
            .await
            .map_err(Into::into)
    }

    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SnapshotVersion>, StorageError> {
        self.0.snapshot_versions(r).await.map_err(Into::into)
    }

    async fn persisted_node_rows(
        &self,
        scope: &hylla_model::Scope,
        id: &hylla_model::NodeId,
        at: Option<hylla_model::SnapshotPredicate>,
    ) -> Result<Vec<hylla_storage::PersistedNode>, StorageError> {
        self.0
            .persisted_node_rows(scope, id, at)
            .await
            .map_err(Into::into)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<hylla_model::ApplyReport, StorageError> {
        self.0.apply(cs).await.map_err(Into::into)
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: hylla_storage::CasExpectation,
    ) -> Result<hylla_model::ApplyReport, StorageError> {
        self.0.apply_cas(cs, expect).await.map_err(Into::into)
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.0.get_node(scope, id).await.map_err(Into::into)
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.0.nodes(q).map(|r| r.map_err(Into::into)).boxed()
    }

    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.0.nodes_page(q, limit, after).await.map_err(Into::into)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.0.edges(q).map(|r| r.map_err(Into::into)).boxed()
    }

    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.0.edges_page(q, limit, after).await.map_err(Into::into)
    }

    async fn dep_drift(&self, _r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        Err(StorageError::Backend(Box::new(NotYetImplemented(
            "dep_drift",
        ))))
    }

    async fn search(&self, _q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        Err(StorageError::Backend(Box::new(NotYetImplemented("search"))))
    }

    async fn graph_head(
        &self,
        scope: Option<Scope>,
    ) -> Result<hylla_storage::GraphHead, StorageError> {
        // Real delegation to the in-process SQLite adapter's O(1) aggregate,
        // never a fabricated marker — this crate exercises the live-head seam.
        self.0.graph_head(scope).await.map_err(Into::into)
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        None
    }
}
