//! Where one card's thread read spends its time, on the board `big_board` seeds:
//! every storage call `WorkGraph::card_thread_head_at` makes, in order, with the
//! statements it issued, the rows it returned and the reader's time, beside one
//! whole head read on the same handle. It judges nothing; it says which call to fix.
//!
//! A statement is counted as one reader turn: a stream read takes one turn per chunk
//! statement, so the count is exact while nothing else reads through this handle.
//! VM steps are visible only inside the storage crate, whose
//! `thread_shaped_reads_vm_step_profile` measure gives them for the same shape.

#[path = "support/big_board.rs"]
mod big_board;

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, SnapshotVersion, Storage, StorageError, VectorIndex,
};
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::WorkGraph;

/// One storage call as the work graph made it, and what it cost.
struct Call {
    op: &'static str,
    ids: usize,
    incoming: Option<bool>,
    kinds: Vec<String>,
    rows: usize,
    statements: usize,
    reader_op: Duration,
    wall: Duration,
    payload_rows: u64,
    edge_rows: u64,
}

/// A call whose stream is not drained yet.
struct Pending {
    op: &'static str,
    ids: usize,
    incoming: Option<bool>,
    kinds: Vec<String>,
    started: Instant,
    payload_rows: u64,
    edge_rows: u64,
}

/// Every storage call passed through to `inner`; the streamed reads a head read
/// makes are recorded as [`Call`]s. `file` is a clone of the adapter behind
/// `inner`, and clones share their counters and reader turns, so it observes
/// exactly what `inner` did.
struct Profiled {
    inner: Arc<dyn Storage>,
    file: SqliteStorage,
    calls: Mutex<Vec<Call>>,
    /// Reader turns taken outside any recorded stream, such as the pin read.
    unattributed: AtomicUsize,
}

impl Profiled {
    fn pending(
        &self,
        op: &'static str,
        ids: usize,
        incoming: Option<bool>,
        kinds: &[String],
    ) -> Pending {
        // Draining here keeps an earlier unrecorded turn out of this call's count.
        let earlier = self.file.observe_reads(true).len();
        self.unattributed.fetch_add(earlier, Ordering::Relaxed);
        Pending {
            op,
            ids,
            incoming,
            kinds: kinds.to_vec(),
            started: Instant::now(),
            payload_rows: self.file.reader_payload_row_count(),
            edge_rows: self.file.reader_edge_row_count(),
        }
    }

    fn finish(&self, pending: Pending, rows: usize) {
        let turns = self.file.observe_reads(true);
        let call = Call {
            op: pending.op,
            ids: pending.ids,
            incoming: pending.incoming,
            kinds: pending.kinds,
            rows,
            statements: turns.len(),
            reader_op: turns.iter().map(|(start, end)| *end - *start).sum(),
            wall: pending.started.elapsed(),
            payload_rows: self.file.reader_payload_row_count() - pending.payload_rows,
            edge_rows: self.file.reader_edge_row_count() - pending.edge_rows,
        };
        self.calls.lock().expect("calls").push(call);
    }

    /// `stream`, recording its call once it is drained. A stream dropped early
    /// records nothing; a head read drains every one it opens.
    fn profiled<'a, T: Send + 'a>(
        &'a self,
        pending: Pending,
        stream: BoxStream<'a, Result<T, StorageError>>,
    ) -> BoxStream<'a, Result<T, StorageError>> {
        Box::pin(futures::stream::unfold(
            (stream, 0_usize, Some(pending)),
            move |(mut stream, rows, mut pending)| async move {
                match stream.next().await {
                    Some(item) => Some((item, (stream, rows + 1, pending))),
                    None => {
                        if let Some(pending) = pending.take() {
                            self.finish(pending, rows);
                        }
                        None
                    }
                }
            },
        ))
    }

    fn take_calls(&self) -> Vec<Call> {
        std::mem::take(&mut *self.calls.lock().expect("calls"))
    }
}

/// Which part of `support_head_with_receipts_at` made call `index`, read from
/// the kinds each of its reads names. A node read belongs to the loop whose
/// edge read follows it: incoming in the frontier loop, outgoing in support.
fn phase(calls: &[Call], index: usize) -> &'static str {
    let call = &calls[index];
    let names = |kind: &str| call.kinds.iter().any(|named| named == kind);
    match (call.op, call.incoming) {
        ("edges_by_ids_at", Some(false)) => "support:outgoing",
        ("edges_by_ids_at", Some(true)) if names("caused_by") => "support:follow_ups",
        ("edges_by_ids_at", Some(true)) if names("on") => {
            "frontier:in_thread(on,attached_to,receipt_of)"
        }
        ("edges_by_ids_at", Some(true)) if names("answers") => {
            "frontier:questions(answers,attached_to,receipt_of)"
        }
        ("edges_by_ids_at", Some(true)) => "frontier:others(attached_to,receipt_of)",
        ("nodes_by_ids_at", _) => match calls.get(index + 1) {
            Some(next) if next.incoming == Some(false) => "support:nodes",
            _ => "frontier:nodes",
        },
        ("nodes", _) => "head:nodes",
        ("edges", _) => "head:edges",
        _ => "other",
    }
}

#[derive(Default)]
struct Totals {
    calls: usize,
    rows: usize,
    statements: usize,
    reader_op: Duration,
    wall: Duration,
    payload_rows: u64,
    edge_rows: u64,
}

impl Totals {
    fn add(&mut self, call: &Call) {
        self.calls += 1;
        self.rows += call.rows;
        self.statements += call.statements;
        self.reader_op += call.reader_op;
        self.wall += call.wall;
        self.payload_rows += call.payload_rows;
        self.edge_rows += call.edge_rows;
    }

    fn line(&self) -> String {
        format!(
            "calls={} rows={} statements={} reader_op_ms={} wall_ms={} payload_rows={} edge_rows={}",
            self.calls,
            self.rows,
            self.statements,
            self.reader_op.as_millis(),
            self.wall.as_millis(),
            self.payload_rows,
            self.edge_rows,
        )
    }
}

/// One line per call, one per phase, and the whole read: its time outside the
/// recorded calls is decoding, maps and sorting in the work crate.
fn report(read: &str, run: usize, whole: Duration, calls: &[Call], unattributed: usize) {
    let mut round = 0;
    let mut phases: BTreeMap<&str, Totals> = BTreeMap::new();
    let mut all = Totals::default();
    for (index, call) in calls.iter().enumerate() {
        if call.op == "nodes_by_ids_at" {
            round += 1;
        }
        let phase = phase(calls, index);
        eprintln!(
            "thread_read_profile read={read} run={run} call={index} round={round} phase={phase} \
             op={} ids={} kinds={:?} rows={} statements={} reader_op_ms={} wall_ms={} \
             payload_rows={} edge_rows={}",
            call.op,
            call.ids,
            call.kinds,
            call.rows,
            call.statements,
            call.reader_op.as_millis(),
            call.wall.as_millis(),
            call.payload_rows,
            call.edge_rows,
        );
        phases.entry(phase).or_default().add(call);
        all.add(call);
    }
    for (phase, totals) in &phases {
        eprintln!(
            "thread_read_profile read={read} run={run} phase_total={phase} {}",
            totals.line()
        );
    }
    eprintln!(
        "thread_read_profile read={read} run={run} total ms={} outside_storage_ms={} \
         unattributed_statements={unattributed} {}",
        whole.as_millis(),
        whole.saturating_sub(all.wall).as_millis(),
        all.line(),
    );
}

#[tokio::test]
#[ignore = "MEASURE: one card's thread read, call by call"]
async fn thread_read_profile() {
    let started = Instant::now();
    let board = big_board::settled_board().await;
    eprintln!(
        "thread_read_profile fixture_ms={}",
        started.elapsed().as_millis()
    );
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    let file = hylla_work::open_sqlite_at(&board.path, &cascade)
        .await
        .expect("open work storage");
    let probe = Arc::new(Profiled {
        inner: Arc::new(file.clone()),
        file,
        calls: Mutex::new(Vec::new()),
        unattributed: AtomicUsize::new(0),
    });
    let work = WorkGraph::from_storage(Arc::clone(&probe) as Arc<dyn Storage>)
        .await
        .expect("work graph over the profiling store");
    let pin = work.high_water().await.expect("pin");
    probe.take_calls();

    // Each read twice: the second runs on warm pages, as a person's next search does.
    for run in 1..=2 {
        probe.unattributed.store(0, Ordering::Relaxed);
        let started = Instant::now();
        work.head_at(pin).await.expect("head");
        let whole = started.elapsed();
        let unattributed = probe.unattributed.load(Ordering::Relaxed);
        report("head", run, whole, &probe.take_calls(), unattributed);
    }
    for run in 1..=2 {
        probe.unattributed.store(0, Ordering::Relaxed);
        let started = Instant::now();
        work.card_thread_head_at(&board.seeded.card, pin)
            .await
            .expect("the busiest card's thread");
        let whole = started.elapsed();
        let unattributed = probe.unattributed.load(Ordering::Relaxed);
        report(
            "busiest_thread",
            run,
            whole,
            &probe.take_calls(),
            unattributed,
        );
    }
}

#[async_trait]
impl Storage for Profiled {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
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

    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        let pending = self.pending("nodes_by_ids_at", ids.len(), None, &[]);
        self.profiled(pending, self.inner.nodes_by_ids_at(scope, ids, at))
    }

    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        let pending = self.pending("edges_by_ids_at", ids.len(), Some(incoming), kinds);
        self.profiled(
            pending,
            self.inner.edges_by_ids_at(scope, ids, incoming, kinds, at),
        )
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        let pending = self.pending("nodes", 0, None, &[]);
        self.profiled(pending, self.inner.nodes(q))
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
        let pending = self.pending("edges", 0, None, &[]);
        self.profiled(pending, self.inner.edges(q))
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

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.inner.search(q).await
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.inner.graph_head(scope).await
    }

    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        self.inner.high_water(scope).await
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}
