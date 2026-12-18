//! A counting [`Storage`] for the analytics tests: it forwards every read to
//! SQLite and counts the rows it streams, so a test can prove a read stayed small.

use std::future::Future;
use std::num::NonZeroU32;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};

use futures::StreamExt;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, SnapshotPredicate,
};
use hylla_storage::{
    ArtifactMeta, CasExpectation, EdgeLabelCount, GraphHead, NodeLabelRow, SnapshotVersion,
    Storage, StorageError, VectorIndex,
};
use hylla_storage_sqlite::SqliteStorage;

/// A [`Storage`] that forwards every read to SQLite and counts the node
/// rows and the edge rows it streams, so a test can tell a read of a few named
/// nodes from a drain of the whole scope, and a capped edge read from a drained
/// one. `node_ids` keeps its trait default, which maps [`Storage::nodes`], so an
/// id-only drain is counted too.
///
/// The async methods are written in the form `#[async_trait]` expands to,
/// because this crate does not depend on that macro.
pub(crate) struct CountingNodeRows {
    inner: SqliteStorage,
    /// Node rows streamed, by a node read or a label read.
    pub(crate) node_rows: AtomicUsize,
    /// Edge rows streamed or returned on a page.
    pub(crate) edge_rows: AtomicUsize,
    /// One-node reads by id ([`Storage::get_node`]).
    pub(crate) point_reads: AtomicUsize,
    /// Label reads by id ([`Storage::node_labels_by_ids`]), counted per call.
    pub(crate) label_reads: AtomicUsize,
}

type Fut<'f, T> = Pin<Box<dyn Future<Output = Result<T, StorageError>> + Send + 'f>>;

impl CountingNodeRows {
    pub(crate) fn new(inner: SqliteStorage) -> Self {
        Self {
            inner,
            node_rows: AtomicUsize::new(0),
            edge_rows: AtomicUsize::new(0),
            point_reads: AtomicUsize::new(0),
            label_reads: AtomicUsize::new(0),
        }
    }

    fn count<'s, T: 's>(
        counter: &'s AtomicUsize,
        rows: BoxStream<'s, Result<T, StorageError>>,
    ) -> BoxStream<'s, Result<T, StorageError>> {
        Box::pin(rows.inspect(|_| {
            counter.fetch_add(1, Ordering::SeqCst);
        }))
    }
}

impl Storage for CountingNodeRows {
    fn ensure_schema<'s, 'f>(&'s self) -> Fut<'f, ()>
    where
        's: 'f,
        Self: 'f,
    {
        Storage::ensure_schema(&self.inner)
    }

    fn upsert_artifact<'s, 'r, 'm, 'f>(
        &'s self,
        r: &'r ArtifactRef,
        m: &'m ArtifactMeta,
    ) -> Fut<'f, ()>
    where
        's: 'f,
        'r: 'f,
        'm: 'f,
        Self: 'f,
    {
        Storage::upsert_artifact(&self.inner, r, m)
    }

    fn get_artifact<'s, 'r, 'f>(&'s self, r: &'r ArtifactRef) -> Fut<'f, ArtifactMeta>
    where
        's: 'f,
        'r: 'f,
        Self: 'f,
    {
        Storage::get_artifact(&self.inner, r)
    }

    fn delete_artifact<'s, 'r, 'f>(&'s self, r: &'r ArtifactRef) -> Fut<'f, ()>
    where
        's: 'f,
        'r: 'f,
        Self: 'f,
    {
        Storage::delete_artifact(&self.inner, r)
    }

    fn list_artifacts<'s, 'f>(&'s self) -> Fut<'f, Vec<(ArtifactRef, ArtifactMeta)>>
    where
        's: 'f,
        Self: 'f,
    {
        Storage::list_artifacts(&self.inner)
    }

    fn record_snapshot_version<'s, 'r, 'm, 'f>(
        &'s self,
        r: &'r ArtifactRef,
        mapping: &'m SnapshotVersion,
    ) -> Fut<'f, ()>
    where
        's: 'f,
        'r: 'f,
        'm: 'f,
        Self: 'f,
    {
        Storage::record_snapshot_version(&self.inner, r, mapping)
    }

    fn snapshot_versions<'s, 'r, 'f>(&'s self, r: &'r ArtifactRef) -> Fut<'f, Vec<SnapshotVersion>>
    where
        's: 'f,
        'r: 'f,
        Self: 'f,
    {
        Storage::snapshot_versions(&self.inner, r)
    }

    fn apply<'s, 'f>(&'s self, cs: ChangeSet) -> Fut<'f, ApplyReport>
    where
        's: 'f,
        Self: 'f,
    {
        Storage::apply(&self.inner, cs)
    }

    fn apply_cas<'s, 'f>(&'s self, cs: ChangeSet, expect: CasExpectation) -> Fut<'f, ApplyReport>
    where
        's: 'f,
        Self: 'f,
    {
        Storage::apply_cas(&self.inner, cs, expect)
    }

    fn get_node<'s, 'c, 'i, 'f>(&'s self, scope: &'c Scope, id: &'i NodeId) -> Fut<'f, Node>
    where
        's: 'f,
        'c: 'f,
        'i: 'f,
        Self: 'f,
    {
        self.point_reads.fetch_add(1, Ordering::SeqCst);
        Storage::get_node(&self.inner, scope, id)
    }

    fn get_node_at<'s, 'c, 'i, 'f>(
        &'s self,
        scope: &'c Scope,
        id: &'i NodeId,
        at: hylla_model::Snapshot,
    ) -> Fut<'f, Node>
    where
        's: 'f,
        'c: 'f,
        'i: 'f,
        Self: 'f,
    {
        Storage::get_node_at(&self.inner, scope, id, at)
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        Self::count(&self.node_rows, Storage::nodes(&self.inner, q))
    }

    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: hylla_model::Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        Self::count(
            &self.node_rows,
            Storage::nodes_by_ids_at(&self.inner, scope, ids, at),
        )
    }

    fn nodes_page<'s, 'f>(
        &'s self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Fut<'f, Page<Node>>
    where
        's: 'f,
        Self: 'f,
    {
        Storage::nodes_page(&self.inner, q, limit, after)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        Self::count(&self.edge_rows, Storage::edges(&self.inner, q))
    }

    fn edges_without_calls(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        Self::count(
            &self.edge_rows,
            Storage::edges_without_calls(&self.inner, q),
        )
    }

    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: hylla_model::Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        Self::count(
            &self.edge_rows,
            Storage::edges_by_ids_at(&self.inner, scope, ids, incoming, kinds, at),
        )
    }

    fn edges_page<'s, 'f>(
        &'s self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Fut<'f, Page<Edge>>
    where
        's: 'f,
        Self: 'f,
    {
        Box::pin(async move {
            let page = Storage::edges_page(&self.inner, q, limit, after).await?;
            self.edge_rows.fetch_add(page.items.len(), Ordering::SeqCst);
            Ok(page)
        })
    }

    /// Forwards to SQLite's grouped count, which returns counts, not rows.
    fn edge_counts<'s, 'f>(&'s self, q: EdgeQuery) -> Fut<'f, Vec<EdgeLabelCount>>
    where
        's: 'f,
        Self: 'f,
    {
        Storage::edge_counts(&self.inner, q)
    }

    fn dep_drift<'s, 'r, 'f>(&'s self, r: &'r ArtifactRef) -> Fut<'f, Vec<DriftFinding>>
    where
        's: 'f,
        'r: 'f,
        Self: 'f,
    {
        Storage::dep_drift(&self.inner, r)
    }

    fn graph_head<'s, 'f>(&'s self, scope: Option<Scope>) -> Fut<'f, GraphHead>
    where
        's: 'f,
        Self: 'f,
    {
        Storage::graph_head(&self.inner, scope)
    }

    fn search<'s, 'f>(&'s self, q: SearchQuery) -> Fut<'f, Page<SearchHit>>
    where
        's: 'f,
        Self: 'f,
    {
        Storage::search(&self.inner, q)
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        Storage::vector(&self.inner)
    }

    fn node_labels_by_ids(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        snapshot: Option<SnapshotPredicate>,
    ) -> BoxStream<'_, Result<NodeLabelRow, StorageError>> {
        self.label_reads.fetch_add(1, Ordering::SeqCst);
        Self::count(
            &self.node_rows,
            Storage::node_labels_by_ids(&self.inner, scope, ids, snapshot),
        )
    }
}
