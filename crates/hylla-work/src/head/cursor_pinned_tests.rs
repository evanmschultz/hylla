//! Receipts recorded after a read's pin, through a second connection to the
//! same board file, while the cursor's read is held between choosing its
//! candidates and reading their receipts.
//!
//! A Legacy file reads receipts at the pin, so such a receipt changes nothing
//! that read returns. A Compact file reads its receipt table whole, so a
//! Received stage by one of the reader's names, recorded after the pin, takes
//! that item out of the read. These tests hold the weaker promise: the only
//! item that can leave is one the reader itself received; a Delivered stage,
//! or another reader's Received, removes nothing; and the next advance owes
//! what a fresh full read owes, each item once.

use std::collections::BTreeSet;
use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, SnapshotVersion, Storage, StorageError, VectorIndex,
    WorkChanges, WorkReceiptRow, WorkReceiptStamp, WorkReceiptStamped,
};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};
use tokio::sync::oneshot;

use super::{
    CursorAdvance, FullReadReason, OTHER, READER, ROOMY, Reader, Stores, applied, cascade, stores,
};
use crate::{ReceiptStage, WorkGraph};

/// A card to the reader and four comments on it, each to the reader; `z` is
/// to another reader too.
struct Items {
    card: NodeId,
    /// The reader's own Received lands on it after the pin.
    x: NodeId,
    /// The reader's own Delivered, and nothing else, lands on it.
    y: NodeId,
    /// Another reader's Received lands on it.
    z: NodeId,
    /// Nothing lands on it.
    w: NodeId,
}

impl Items {
    async fn new(s: &Stores) -> Self {
        let card = s.card("c", &[READER]).await.id;
        let x = s.comment(&card, "x", OTHER, &[READER]).await.id;
        let y = s.comment(&card, "y", OTHER, &[READER]).await.id;
        let z = s.comment(&card, "z", OTHER, &[READER, OTHER]).await.id;
        let w = s.comment(&card, "w", OTHER, &[READER]).await.id;
        Self { card, x, y, z, w }
    }

    fn all(&self) -> BTreeSet<NodeId> {
        [&self.card, &self.x, &self.y, &self.z, &self.w]
            .into_iter()
            .cloned()
            .collect()
    }

    fn all_but_x(&self) -> BTreeSet<NodeId> {
        let mut owed = self.all();
        owed.remove(&self.x);
        owed
    }
}

/// The three stamps, written through `s.work`, a connection the reader does
/// not read through.
async fn stamp(s: &Stores, items: &Items) {
    s.receipt(&items.x, READER, ReceiptStage::Received).await;
    s.receipt(&items.y, READER, ReceiptStage::Delivered).await;
    s.receipt(&items.z, OTHER, ReceiptStage::Received).await;
}

fn owed(r: &Reader) -> BTreeSet<NodeId> {
    r.cursor
        .held
        .as_ref()
        .expect("a held cursor")
        .owed
        .iter()
        .cloned()
        .collect()
}

/// The control. The cursor's first read takes its pin, chooses its
/// candidates at that pin and reads their validation rows; it is held there,
/// the three stamps land through the other connection, and the read goes on
/// to the receipts. Legacy reads the receipts at the pin and owes all five.
/// Compact reads its table whole and owes all but `x`. Either way nothing
/// but `x` can be missing. The next advance owes all but `x` on both, equal
/// to a fresh full read. Catches a receipt read that drops an item no name of
/// the reader received, or one that keeps `x` once its Received is folded in.
#[tokio::test]
async fn a_receipt_after_the_pin_takes_out_only_what_the_reader_received() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let items = Items::new(&s).await;
        let (store, reader) = paused(&s).await;
        let at = |step: &str| format!("{format:?}: {step}");
        let pin = s.work.high_water().await.expect("mark");
        let mut r = Reader::new(&[READER], ROOMY);
        let (reached, resume) = store.arm();
        let stamps = async {
            reached.await.expect("the read reaches the gate");
            stamp(&s, &items).await;
            resume.send(()).expect("the read waits at the gate");
        };
        let (advance, ()) = tokio::join!(r.advance(&reader), stamps);
        let step = at("stamps between the candidates and their receipts");
        assert_eq!(
            advance,
            CursorAdvance::Full(FullReadReason::NoCursor),
            "{step}"
        );
        assert!(store.gate.lock().expect("gate").is_none(), "{step}: held");
        assert_eq!(
            r.cursor.upto(),
            Some(pin),
            "{step}: pinned before the stamps"
        );
        assert!(
            s.work.high_water().await.expect("mark") > pin,
            "{step}: the stamps landed after the pin"
        );
        let got = owed(&r);
        let missing: BTreeSet<NodeId> = items.all().difference(&got).cloned().collect();
        assert!(
            missing.iter().all(|id| *id == items.x),
            "{step}: only x may be missing, missing {missing:?}"
        );
        assert!(got.is_subset(&items.all()), "{step}: {got:?}");
        let expected = match format {
            BoardFormat::Legacy => items.all(),
            BoardFormat::Lean => unreachable!("no board suite runs over Lean"),
            BoardFormat::Compact => items.all_but_x(),
        };
        assert_eq!(got, expected, "{step}");
        r.matches_full_read(&reader, &step, advance).await;

        let step = at("the next advance");
        let next = r.step(&reader, &step).await;
        assert!(applied(next), "{step}: {next:?}");
        assert_eq!(owed(&r), items.all_but_x(), "{step}");
    }
}

/// The reader's session has handed over all five. Its own Delivered on `y`,
/// recorded through another connection, wakes nothing: `y` is handed over
/// already, and stays owed until received. The reader's Received on `x` and
/// another reader's on `z` then take out `x` alone. Catches a cursor that
/// reads again, or owes `y` anew, because `y`'s Delivered stage changed.
#[tokio::test]
async fn the_readers_own_delivery_from_another_connection_wakes_nothing() {
    for format in BOARD_FORMATS {
        let s = stores(format).await;
        let items = Items::new(&s).await;
        let (_store, reader) = paused(&s).await;
        let at = |step: &str| format!("{format:?}: {step}");
        let mut r = Reader::new(&[READER], ROOMY);
        r.step(&reader, &at("first")).await;
        assert_eq!(owed(&r), items.all(), "{}", at("first"));
        r.sent = items.all().into_iter().collect();

        s.receipt(&items.y, READER, ReceiptStage::Delivered).await;
        let step = at("its own delivery of y");
        assert_eq!(
            r.step(&reader, &step).await,
            CursorAdvance::Skipped,
            "{step}"
        );
        assert_eq!(owed(&r), items.all(), "{step}");

        s.receipt(&items.x, READER, ReceiptStage::Received).await;
        s.receipt(&items.z, OTHER, ReceiptStage::Received).await;
        let step = at("x received, z received by another");
        let next = r.step(&reader, &step).await;
        assert!(applied(next), "{step}: {next:?}");
        assert_eq!(owed(&r), items.all_but_x(), "{step}");
    }
}

/// What a test hands the gate: told when a read reaches it, and the call
/// that lets the read go on.
struct Gate {
    reached: oneshot::Sender<()>,
    resume: oneshot::Receiver<()>,
}

/// A second handle on the board file that forwards every read, and holds
/// the next validation row read once armed. The cursor's full read makes
/// that read after it has chosen its candidates at its pin and before it
/// reads their receipts, on both formats.
struct Paused {
    inner: Arc<dyn Storage>,
    gate: Mutex<Option<Gate>>,
}

impl Paused {
    /// Holds the next validation row read: the first half resolves when a
    /// read is held, the second lets it go on.
    fn arm(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (reached, on_reach) = oneshot::channel();
        let (on_resume, resume) = oneshot::channel();
        *self.gate.lock().expect("gate") = Some(Gate { reached, resume });
        (on_reach, on_resume)
    }
}

async fn paused(s: &Stores) -> (Arc<Paused>, WorkGraph) {
    let inner = crate::open_sqlite_at(&s.path, &cascade())
        .await
        .expect("second handle");
    let store = Arc::new(Paused {
        inner: Arc::new(inner),
        gate: Mutex::new(None),
    });
    let reader = WorkGraph::from_storage(Arc::clone(&store) as Arc<dyn Storage>)
        .await
        .expect("reader");
    (store, reader)
}

#[async_trait]
impl Storage for Paused {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
    }
    fn board_format(&self) -> Option<hylla_storage::BoardFormat> {
        self.inner.board_format()
    }
    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_work_receipt_schema().await
    }
    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        self.inner.upsert_artifact(r, m).await
    }
    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.inner.get_artifact(r).await
    }
    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        self.inner.delete_artifact(r).await
    }
    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.inner.list_artifacts().await
    }
    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.inner.record_snapshot_version(r, mapping).await
    }
    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError> {
        self.inner.snapshot_versions(r).await
    }
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.inner.apply(cs).await
    }
    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas(cs, expect).await
    }
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.inner.get_node(scope, id).await
    }
    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        self.inner.get_node_at(scope, id, at).await
    }
    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        self.inner.get_node_pairs(scope, pairs).await
    }
    fn work_addressed_ids(
        &self,
        scope: Scope,
        at: Snapshot,
        recipients: Vec<String>,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_addressed_ids(scope, at, recipients)
    }
    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes_by_ids_at(scope, ids, at)
    }
    fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        let gate = self.gate.lock().expect("gate").take();
        let rows = self.inner.work_validation_nodes_at(scope, ids, at);
        Box::pin(futures::StreamExt::flatten(futures::stream::once(
            async move {
                if let Some(gate) = gate {
                    gate.reached.send(()).expect("the test waits for the gate");
                    gate.resume.await.expect("the test lets the read go on");
                }
                rows
            },
        )))
    }
    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.edges_by_ids_at(scope, ids, incoming, kinds, at)
    }
    fn work_receipt_edges_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        recipients: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.work_receipt_edges_at(scope, ids, recipients, at)
    }
    async fn stamp_work_receipts(
        &self,
        scope: &Scope,
        stamps: &[WorkReceiptStamp],
    ) -> Result<WorkReceiptStamped, StorageError> {
        self.inner.stamp_work_receipts(scope, stamps).await
    }
    fn work_receipts_of_items(
        &self,
        scope: &Scope,
        items: &[NodeId],
    ) -> BoxStream<'_, Result<WorkReceiptRow, StorageError>> {
        self.inner.work_receipts_of_items(scope, items)
    }
    fn work_receipts_of_recipients(
        &self,
        scope: &Scope,
        recipients: &[String],
    ) -> BoxStream<'_, Result<WorkReceiptRow, StorageError>> {
        self.inner.work_receipts_of_recipients(scope, recipients)
    }
    fn work_receipts_changed_since(
        &self,
        scope: &Scope,
        since: Snapshot,
    ) -> BoxStream<'_, Result<WorkReceiptRow, StorageError>> {
        self.inner.work_receipts_changed_since(scope, since)
    }
    async fn work_changes_since(
        &self,
        scope: &Scope,
        recipients: &[String],
        since: Snapshot,
        limit: NonZeroU32,
    ) -> Result<WorkChanges, StorageError> {
        self.inner
            .work_changes_since(scope, recipients, since, limit)
            .await
    }
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes(q)
    }
    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.inner.nodes_page(q, limit, after).await
    }
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.inner.edges(q)
    }
    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.inner.edges_page(q, limit, after).await
    }
    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        self.inner.dep_drift(r).await
    }
    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.inner.graph_head(scope).await
    }
    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        self.inner.high_water(scope).await
    }
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.inner.search(q).await
    }
    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}
