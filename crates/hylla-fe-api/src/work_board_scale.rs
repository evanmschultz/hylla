//! The board read at the size a real board reaches: how many storage calls one
//! read makes, and that the batched read returns exactly what the per-card read
//! returned.

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_settings::SettingsDb;
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, PromoteReport, PromoteWorking, ReconcileReport,
    RowWindowTimes, SnapshotTime, SnapshotVersion, Storage, StorageError, VectorIndex,
    WorkCardFacts, WorkingAdvance, WorkingAdvanceReport, WorkingSetOp,
};
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNode, WorkNodeKind};

use crate::dto::KanbanBoard;

#[tokio::test]
async fn question_history_preparation_batches_deduplicates_and_reuses_pairs() {
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    let settings = seeded_settings().await;
    let columns = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let card = work
        .create_card(
            hylla_work::NewCard {
                key: "prepared-pair".into(),
                author: author("orchestrator"),
                title: "Before".into(),
                column: "todo".into(),
                body: "Before body".into(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .unwrap();
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
    let limits = hylla_work::WorkLimits::resolve(&cascade).unwrap();
    let question = work
        .ask_about_card(&card, author("orchestrator"), &limits, None)
        .await
        .unwrap();
    work.answer(&question, author("developer"), "yes")
        .await
        .unwrap();
    hylla_work::Board::new(&work, &settings)
        .edit(
            &card,
            &author("orchestrator"),
            None,
            Some("After body".into()),
            &limits,
        )
        .await
        .unwrap();
    let mut head = work.head().await.unwrap();
    let pair = (question.id.clone(), card.id.clone());
    spy.take();
    spy.history_pairs.store(0, Ordering::SeqCst);
    head.prepare_question_words(&hylla_work::Sight::person(), &[pair.clone(), pair.clone()])
        .await
        .unwrap();
    assert_eq!(spy.take(), (1, 0), "one batch, no point reads");
    assert_eq!(
        spy.history_pairs.load(Ordering::SeqCst),
        1,
        "duplicate pair read once"
    );
    assert_eq!(
        head.card_question_words(&hylla_work::Sight::person(), &question, &card.id)
            .await
            .unwrap()
            .1,
        "Before body"
    );
    assert_eq!(spy.take(), (0, 0), "projection uses prepared history");
    head.prepare_question_words(&hylla_work::Sight::person(), &[pair])
        .await
        .unwrap();
    assert_eq!(spy.take(), (0, 0), "same pin needs no second preparation");
    assert_eq!(spy.history_pairs.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_fresh_counted_work_opener_initializes_current_metadata_for_another_handle() {
    let dir = tempfile::tempdir().unwrap();
    let (work, _) = counted_work(dir.path()).await;
    assert!(work.head().await.unwrap().current_metadata_available());
    let other = WorkGraph::from_storage(Arc::new(
        SqliteStorage::open_local(dir.path().join("work.db"))
            .await
            .unwrap(),
    ))
    .await
    .unwrap();
    let first = work
        .storage()
        .work_current_metadata(&Scope::Artifact(
            ArtifactRef::new("hylla.work", "main").unwrap(),
        ))
        .await
        .unwrap();
    assert_eq!(first.revision, 0);
    assert!(first.receipts.is_empty());
    assert!(other.head().await.unwrap().current_metadata_available());
    assert_eq!(
        work.high_water().await.unwrap(),
        other.high_water().await.unwrap()
    );
}

#[path = "question_words_measure.rs"]
mod question_words_measure;

/// Counts instrumented Storage dispatches over the real adapter, not SQL
/// statements, SQLite VM work, returned rows, or settings.db calls.
pub(crate) struct CallCount {
    inner: Arc<dyn Storage>,
    pub(crate) calls: AtomicUsize,
    pub(crate) streams: AtomicUsize,
    history_pairs: AtomicUsize,
    /// Runs once, before the next edge read starts: a write landing between
    /// two reads of one board read.
    before_edges: std::sync::Mutex<Option<futures::future::BoxFuture<'static, ()>>>,
    after_high_water: std::sync::Mutex<
        Option<(
            futures::future::BoxFuture<'static, ()>,
            tokio::sync::oneshot::Sender<Snapshot>,
        )>,
    >,
}

impl CallCount {
    pub(crate) fn new(inner: Arc<dyn Storage>) -> Self {
        Self {
            inner,
            calls: AtomicUsize::new(0),
            streams: AtomicUsize::new(0),
            history_pairs: AtomicUsize::new(0),
            before_edges: std::sync::Mutex::new(None),
            after_high_water: std::sync::Mutex::new(None),
        }
    }

    /// Lands `write` before the next edge read begins.
    pub(crate) fn before_next_edges(&self, write: futures::future::BoxFuture<'static, ()>) {
        *self.before_edges.lock().expect("hook") = Some(write);
    }

    /// The receipt identifies the captured pin, independent of the writer's result.
    pub(crate) fn after_next_high_water(
        &self,
        write: futures::future::BoxFuture<'static, ()>,
    ) -> tokio::sync::oneshot::Receiver<Snapshot> {
        let (reached, receipt) = tokio::sync::oneshot::channel();
        *self.after_high_water.lock().expect("hook") = Some((write, reached));
        receipt
    }

    fn call(&self) {
        self.calls.fetch_add(1, Ordering::SeqCst);
    }

    /// `(every call, of which node or edge drains)` since the last reset.
    pub(crate) fn take(&self) -> (usize, usize) {
        (
            self.calls.swap(0, Ordering::SeqCst),
            self.streams.swap(0, Ordering::SeqCst),
        )
    }
}

#[async_trait]
impl Storage for CallCount {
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
    async fn snapshot_time(
        &self,
        scope: &Scope,
        snapshot: Snapshot,
    ) -> Result<Option<SnapshotTime>, StorageError> {
        self.inner.snapshot_time(scope, snapshot).await
    }
    async fn row_window_times(&self, uuid: &str) -> Result<Option<RowWindowTimes>, StorageError> {
        self.inner.row_window_times(uuid).await
    }
    async fn node_windows(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Vec<RowWindowTimes>, StorageError> {
        self.inner.node_windows(scope, id).await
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
    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas_forward(cs, expect).await
    }
    async fn advance_working(
        &self,
        req: WorkingAdvance,
    ) -> Result<WorkingAdvanceReport, StorageError> {
        self.inner.advance_working(req).await
    }
    async fn advance_working_set(
        &self,
        ops: Vec<WorkingSetOp>,
    ) -> Result<Vec<WorkingAdvanceReport>, StorageError> {
        self.inner.advance_working_set(ops).await
    }
    async fn max_working_seq_in_band(
        &self,
        scope: &Scope,
        id: &NodeId,
        band: i64,
    ) -> Result<Option<i64>, StorageError> {
        self.inner.max_working_seq_in_band(scope, id, band).await
    }
    async fn promote_working(&self, req: PromoteWorking) -> Result<PromoteReport, StorageError> {
        self.inner.promote_working(req).await
    }
    async fn reconcile_working_band(
        &self,
        r: &ArtifactRef,
        head_band: i64,
    ) -> Result<ReconcileReport, StorageError> {
        self.inner.reconcile_working_band(r, head_band).await
    }
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.call();
        self.inner.get_node(scope, id).await
    }
    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        self.call();
        self.inner.get_node_at(scope, id, at).await
    }
    async fn first_opened_node_at(
        &self,
        scope: &Scope,
        kind: &str,
        at: Snapshot,
    ) -> Result<Option<Node>, StorageError> {
        self.call();
        self.inner.first_opened_node_at(scope, kind, at).await
    }
    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        self.call();
        self.history_pairs.fetch_add(pairs.len(), Ordering::SeqCst);
        self.inner.get_node_pairs(scope, pairs).await
    }
    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_work_receipt_schema().await
    }
    async fn work_receipts_metadata_at_current_pin(
        &self,
        scope: &Scope,
        at: Option<Snapshot>,
        items: Option<&[NodeId]>,
        recipients: &[String],
    ) -> Result<(Snapshot, Option<hylla_storage::WorkCurrentMetadata>), StorageError> {
        self.call();
        self.inner
            .work_receipts_metadata_at_current_pin(scope, at, items, recipients)
            .await
    }
    async fn work_receipts_metadata(
        &self,
        scope: &Scope,
        items: &[NodeId],
        recipients: &[String],
    ) -> Result<Vec<hylla_storage::WorkReceiptMetadata>, StorageError> {
        self.call();
        self.inner
            .work_receipts_metadata(scope, items, recipients)
            .await
    }
    async fn work_board_receipt_members_at(
        &self,
        scope: &Scope,
        cards: &[NodeId],
        held: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<(NodeId, NodeId)>, StorageError> {
        self.call();
        self.inner
            .work_board_receipt_members_at(scope, cards, held, at)
            .await
    }
    async fn work_current_metadata(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkCurrentMetadata, StorageError> {
        self.call();
        self.inner.work_current_metadata(scope).await
    }
    async fn work_metadata_revision(&self, scope: &Scope) -> Result<i64, StorageError> {
        self.call();
        self.inner.work_metadata_revision(scope).await
    }
    async fn work_recipient_removals(
        &self,
        scope: &Scope,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<Vec<String>>, StorageError> {
        self.call();
        self.inner.work_recipient_removals(scope, card, at).await
    }
    async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<WorkCardFacts>, StorageError> {
        self.call();
        self.inner.work_card_facts_of(scope, cards, at).await
    }
    async fn work_card_places_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, StorageError> {
        self.call();
        self.inner.work_card_places_of(scope, cards, at).await
    }
    async fn work_cards_files_latest(
        &self,
        scope: &Scope,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<(NodeId, Option<Snapshot>)>, StorageError> {
        self.call();
        self.inner.work_cards_files_latest(scope, cards, at).await
    }
    fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.call();
        self.inner.work_pending_request_ids(scope, at)
    }
    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.call();
        self.streams.fetch_add(1, Ordering::SeqCst);
        self.inner.nodes_by_ids_at(scope, ids, at)
    }
    fn node_versions_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.call();
        self.streams.fetch_add(1, Ordering::SeqCst);
        self.inner.node_versions_by_ids_at(scope, ids, at)
    }
    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        use futures::StreamExt;
        self.call();
        self.streams.fetch_add(1, Ordering::SeqCst);
        let scope = scope.clone();
        let ids = ids.to_vec();
        let kinds = kinds.to_vec();
        match self.before_edges.lock().expect("hook").take() {
            Some(write) => futures::stream::once(write)
                .flat_map(move |()| {
                    self.inner
                        .edges_by_ids_at(&scope, &ids, incoming, &kinds, at)
                })
                .boxed(),
            None => self
                .inner
                .edges_by_ids_at(&scope, &ids, incoming, &kinds, at),
        }
    }
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.call();
        self.streams.fetch_add(1, Ordering::SeqCst);
        self.inner.nodes(q)
    }
    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.call();
        self.inner.nodes_page(q, limit, after).await
    }
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        use futures::StreamExt;
        self.call();
        self.streams.fetch_add(1, Ordering::SeqCst);
        match self.before_edges.lock().expect("hook").take() {
            Some(write) => futures::stream::once(write)
                .flat_map(move |()| self.inner.edges(q.clone()))
                .boxed(),
            None => self.inner.edges(q),
        }
    }
    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.call();
        self.inner.edges_page(q, limit, after).await
    }
    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        self.inner.dep_drift(r).await
    }
    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.call();
        self.inner.graph_head(scope).await
    }
    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        self.call();
        let at = self.inner.high_water(scope).await?;
        let hook = self.after_high_water.lock().expect("hook").take();
        if let Some((write, reached)) = hook {
            assert!(reached.send(at).is_ok(), "the request pin receipt is held");
            write.await;
        }
        Ok(at)
    }
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.inner.search(q).await
    }
    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}

fn author(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn node(kind: WorkNodeKind, key: &str, body: &str) -> NewWorkNode {
    NewWorkNode {
        kind,
        key: key.to_owned(),
        author: author("seed-agent"),
        body: body.to_owned(),
        to: Vec::new(),
    }
}

/// What a seeded board holds, so a test can name its size.
#[derive(Debug, Default)]
pub(crate) struct Seeded {
    pub(crate) free_cards: usize,
    pub(crate) run_cards: usize,
    pub(crate) thread_nodes: usize,
}

/// Seeds a board shaped like a working one through the same writes the app
/// and the agents make: free cards across three columns, some moved, archived,
/// on a branch; comments, questions (answered or open, some following up
/// another), outcomes, files on cards and comments; and workflow runs with
/// their step cards. `free` free cards; a run of five steps per fifty.
pub(crate) async fn seed_board(work: &WorkGraph, free: usize, files: &std::path::Path) -> Seeded {
    let cols = hylla_work::DeclaredColumns::new(["todo", "doing", "done"]).unwrap();
    let policy = hylla_work::AttachPolicy::new(
        hylla_settings::shipped_attachment_limits()
            .unwrap()
            .max_bytes,
    );
    let shot = files.join("shot.png");
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\nseed").unwrap();
    let file = || hylla_work::AttachmentFile::probe(&shot, None, &policy).unwrap();
    let mut seeded = Seeded::default();
    for i in 0..free {
        let column = ["todo", "doing", "done"][i % 3];
        let mut card: WorkNode = work
            .create_card(
                hylla_work::NewCard {
                    key: format!("card-{i}"),
                    author: author(if i % 2 == 0 {
                        "orchestrator"
                    } else {
                        "developer"
                    }),
                    title: format!("Card {i}: a short title a person reads"),
                    column: "todo".into(),
                    body: format!("What card {i} is about, in a sentence or two.\nSecond line."),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
        if column != "todo" {
            card = work
                .move_card(&card, author("orchestrator"), column, &cols)
                .await
                .unwrap();
        }
        if i % 7 == 0 {
            card = work
                .link_branch(&card, author("orchestrator"), format!("work/card-{i}"))
                .await
                .unwrap();
        }
        seeded.free_cards += 1;
        let on = || vec![(WorkEdgeKind::On, card.id.clone())];
        let mut last_comment = None;
        for c in 0..(i % 4) {
            last_comment = Some(
                work.create(
                    node(
                        WorkNodeKind::Comment,
                        &format!("c-{i}-{c}"),
                        "A comment with a few words in it.",
                    ),
                    &on(),
                )
                .await
                .unwrap(),
            );
            seeded.thread_nodes += 1;
        }
        if i % 2 == 0 {
            let q = work
                .create(
                    node(WorkNodeKind::Question, &format!("q-{i}"), "Which way?"),
                    &on(),
                )
                .await
                .unwrap();
            seeded.thread_nodes += 1;
            if i % 4 == 0 {
                work.answer(&q, author("developer"), "This way.")
                    .await
                    .unwrap();
                seeded.thread_nodes += 1;
            }
            if i % 10 == 0 {
                let mut links = on();
                links.push((WorkEdgeKind::CausedBy, q.id.clone()));
                work.create(
                    node(WorkNodeKind::Question, &format!("q-{i}-f"), "And then?"),
                    &links,
                )
                .await
                .unwrap();
                seeded.thread_nodes += 1;
            }
        }
        if i % 5 == 0 {
            work.create(
                node(
                    WorkNodeKind::Outcome,
                    &format!("o-{i}"),
                    "Done: the result.",
                ),
                &on(),
            )
            .await
            .unwrap();
            seeded.thread_nodes += 1;
        }
        if i % 25 == 0 {
            work.attach(&card.id, author("developer"), file())
                .await
                .unwrap();
            seeded.thread_nodes += 1;
            if let Some(comment) = &last_comment {
                work.attach(&comment.id, author("developer"), file())
                    .await
                    .unwrap();
                seeded.thread_nodes += 1;
            }
        }
        if i % 50 == 49 {
            work.archive_card(&card, author("developer")).await.unwrap();
        }
    }
    // Some cards are put under the card three before them after both exist,
    // the way a person or an agent nests cards later. Each holds no comment:
    // the per-card read lists a thread by id, not in the order it was
    // written, so a keyed comment beside the line would sort apart.
    for i in (8..free).step_by(12) {
        let id = |n: usize| {
            work.id_for(WorkNodeKind::Card, &format!("card-{n}"))
                .unwrap()
        };
        let child = work.node(&id(i)).await.unwrap();
        work.reparent_card(
            &child,
            Some(&id(i - 3)),
            hylla_work::ChangeLine {
                author: author("developer"),
                body: "Put under another card.".into(),
                change: hylla_work::BoardChange::Pinned,
                to: Vec::new(),
            },
        )
        .await
        .unwrap();
        seeded.thread_nodes += 1;
    }
    for r in 0..free.div_ceil(50) {
        let run = work
            .create(
                node(WorkNodeKind::Run, &format!("run%2F{r}"), "wf-seed"),
                &[],
            )
            .await
            .unwrap();
        for s in 0..5 {
            let card = work
                .create(
                    node(
                        WorkNodeKind::Card,
                        &format!("run%2F{r}:step%3A{s}"),
                        ["todo", "doing", "waiting_on_human"][s % 3],
                    ),
                    &[(WorkEdgeKind::StepOf, run.id.clone())],
                )
                .await
                .unwrap();
            seeded.run_cards += 1;
            if s % 2 == 0 {
                work.create(
                    node(WorkNodeKind::Question, &format!("rq-{r}-{s}"), "Go on?"),
                    &[(WorkEdgeKind::On, card.id.clone())],
                )
                .await
                .unwrap();
                seeded.thread_nodes += 1;
            }
        }
    }
    seeded
}

/// A file-backed work graph behind the counting spy, the way the app opens it.
pub(crate) async fn counted_work(dir: &std::path::Path) -> (WorkGraph, Arc<CallCount>) {
    let storage = SqliteStorage::open_local(dir.join("work.db"))
        .await
        .expect("work.db");
    let spy = Arc::new(CallCount::new(Arc::new(storage)));
    let work = WorkGraph::from_storage(spy.clone()).await.expect("schema");
    (work, spy)
}

/// Reads the board `n` times, returning the last board, the storage calls of
/// one read, and the mean time per read.
pub(crate) async fn measure<F, Fut>(
    spy: &CallCount,
    n: u32,
    read: F,
) -> (KanbanBoard, (usize, usize), std::time::Duration)
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = KanbanBoard>,
{
    spy.take();
    let board = read().await;
    let calls = spy.take();
    let start = Instant::now();
    for _ in 0..n {
        read().await;
    }
    (board, calls, start.elapsed() / n)
}

/// Settings with the three seeded columns declared.
pub(crate) async fn seeded_settings() -> SettingsDb {
    let settings = SettingsDb::open_in_memory().await.expect("settings");
    for (name, at) in [("todo", 1000), ("doing", 1010), ("done", 1020)] {
        settings.vocab_column_declare(name, at).await.unwrap();
    }
    settings
}

#[tokio::test(flavor = "multi_thread")]
async fn answered_automatic_preparation_cost_is_measured_interleaved() {
    let mut fixtures = Vec::new();
    let limits = hylla_work::WorkLimits::resolve(&{
        let mut c = hylla_config::Cascade::new();
        c.push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        c
    })
    .unwrap();
    for changed in [0, 10, 100] {
        let dir = tempfile::tempdir().unwrap();
        let (work, spy) = counted_work(dir.path()).await;
        seed_board(&work, 500, dir.path()).await;
        let settings = seeded_settings().await;
        let head = work.head().await.unwrap();
        for (i, id) in head
            .ids_of(WorkNodeKind::Card)
            .into_iter()
            .filter(|id| head.node(id).unwrap().title.is_some())
            .take(200)
            .enumerate()
        {
            let card = head.node(&id).unwrap();
            let question = work
                .ask_about_card(&card, author("orchestrator"), &limits, None)
                .await
                .unwrap();
            if i >= changed {
                hylla_work::Board::new(&work, &settings)
                    .edit(
                        &card,
                        &work.maker(&card.id).await.unwrap(),
                        None,
                        Some("Edited card words".into()),
                        &limits,
                    )
                    .await
                    .unwrap();
            }
            work.answer(&question, author("developer"), "yes")
                .await
                .unwrap();
            if i < changed {
                hylla_work::Board::new(&work, &settings)
                    .edit(
                        &card,
                        &work.maker(&card.id).await.unwrap(),
                        None,
                        Some("Edited card words".into()),
                        &limits,
                    )
                    .await
                    .unwrap();
            }
        }
        crate::work_board::kanban_board(&work, &settings, None)
            .await
            .unwrap();
        fixtures.push((dir, work, spy, settings, changed, Vec::new()));
    }
    for round in 0..9 {
        for offset in 0..3 {
            let index = (round + offset) % 3;
            let (_, work, spy, settings, changed, samples) = &mut fixtures[index];
            spy.take();
            let start = Instant::now();
            let board = crate::work_board::kanban_board(work, settings, None)
                .await
                .unwrap();
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            let (calls, drains) = spy.take();
            assert_eq!(board.free_cards.len(), 490);
            assert_eq!((calls, drains), (5 + usize::from(*changed > 0), 3));
            samples.push(elapsed);
        }
    }
    for (_, _, _, _, changed, samples) in &mut fixtures {
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "ANSWER_MATCHED answered=200 changed={changed} samples={} mean_ms={:.3} median_ms={:.3} min_ms={:.3} max_ms={:.3}",
            samples.len(),
            samples.iter().sum::<f64>() / samples.len() as f64,
            samples[samples.len() / 2],
            samples[0],
            samples[samples.len() - 1]
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn answered_automatic_history_read_alternatives() {
    measure_answered_history(20).await;
    measure_answered_history(200).await;
}

async fn measure_answered_history(total: usize) {
    use futures::TryStreamExt;
    use hylla_model::SnapshotPredicate;
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    seed_board(&work, 500, dir.path()).await;
    let settings = seeded_settings().await;
    let limits = hylla_work::WorkLimits::resolve(&{
        let mut c = hylla_config::Cascade::new();
        c.push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        c
    })
    .unwrap();
    let scope =
        Scope::Artifact(ArtifactRef::new(super::WORK_ARTIFACT_ID, super::WORK_BRANCH).unwrap());
    let original = work.head().await.unwrap();
    let mut wanted = Vec::new();
    let mut answered_count = 0;
    for (i, id) in original
        .ids_of(WorkNodeKind::Card)
        .into_iter()
        .filter(|id| original.node(id).unwrap().title.is_some())
        .take(total)
        .enumerate()
    {
        let card = original.node(&id).unwrap();
        let q = work
            .ask_about_card(&card, author("orchestrator"), &limits, None)
            .await
            .unwrap();
        let answer = work.answer(&q, author("developer"), "yes").await.unwrap();
        answered_count += 1;
        let at = work
            .node_version(&answer.id)
            .await
            .unwrap()
            .window
            .version_start;
        if i % 2 == 0 {
            hylla_work::Board::new(&work, &settings)
                .edit(
                    &card,
                    &work.maker(&card.id).await.unwrap(),
                    None,
                    Some("Changed after the answer".into()),
                    &limits,
                )
                .await
                .unwrap();
            wanted.push((id, at));
        }
    }
    let (_, (calls, drains), elapsed) = measure(&spy, 5, || async {
        crate::work_board::kanban_board(&work, &settings, None)
            .await
            .unwrap()
    })
    .await;
    eprintln!(
        "ANSWER_BOARD answered={answered_count} changed={} mean_ms={:.3} calls={calls} drains={drains}",
        wanted.len(),
        elapsed.as_secs_f64() * 1000.0
    );
    let head = work.head().await.unwrap();
    spy.take();
    let start = Instant::now();
    let mut stream_rows = 0;
    for _ in 0..5 {
        let rows: Vec<Node> = work
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                kinds: vec![WorkNodeKind::Card.as_str().into()],
                snapshot: Some(SnapshotPredicate::AtOrBefore(head.at())),
                ..NodeQuery::default()
            })
            .try_collect()
            .await
            .unwrap();
        stream_rows = rows.len();
        for (id, at) in &wanted {
            assert_eq!(
                rows.iter()
                    .filter(|row| row.core.id == *id
                        && row.version.version_start <= *at
                        && row.version.version_end.is_none_or(|end| end > *at))
                    .count(),
                1
            );
        }
    }
    let stream_ms = start.elapsed().as_secs_f64() * 1000.0 / 5.0;
    let stream_calls = spy.take();
    let start = Instant::now();
    for _ in 0..5 {
        for (id, at) in &wanted {
            work.storage().get_node_at(&scope, id, *at).await.unwrap();
        }
    }
    let point_ms = start.elapsed().as_secs_f64() * 1000.0 / 5.0;
    let point_calls = spy.take();
    eprintln!(
        "ANSWER_HISTORY answered_automatic={answered_count} changed_answered_automatic={} stream_rows={stream_rows} stream_mean_ms={stream_ms:.3} point_mean_ms={point_ms:.3} stream_calls={stream_calls:?} point_calls={point_calls:?}",
        wanted.len()
    );
}

/// THE NUMBERS: one board read over 500 free cards with threads and fifty
/// run cards, file-backed, beside the node-by-node read and the
/// mark a reader polls instead. The batched read returns exactly what the
/// per-card read returned, in a handful of storage calls however many cards
/// there are.
#[tokio::test(flavor = "multi_thread")]
async fn one_board_read_at_five_hundred_cards() {
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    let seeded = seed_board(&work, 500, dir.path()).await;
    let settings = seeded_settings().await;
    let (per_card, (old_calls, old_streams), old_mean) = measure(&spy, 3, || async {
        super::legacy::kanban_board(&work, &settings, None)
            .await
            .expect("per-card board")
    })
    .await;
    let (board, (calls, streams), mean) = measure(&spy, 5, || async {
        crate::work_board::kanban_board(&work, &settings, None)
            .await
            .expect("board")
    })
    .await;
    let (_, (mark_calls, mark_streams), mark_mean) = measure(&spy, 20, || async {
        crate::work_board::kanban_board_mark(&work, &settings)
            .await
            .expect("mark");
        KanbanBoard::default()
    })
    .await;
    let wire = serde_json::to_vec(&board).unwrap().len();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    eprintln!(
        "BOARD_READ cards={} run_cards={} thread_nodes={} wire_bytes={wire}\n  \
         per_card: storage_calls={old_calls} drains={old_streams} mean_ms={:.1}\n  \
         batched:  storage_calls={calls} drains={streams} mean_ms={:.1}\n  \
         mark:     storage_calls={mark_calls} drains={mark_streams} mean_ms={:.2}",
        board.free_cards.len(),
        board.cards.len(),
        seeded.thread_nodes,
        ms(old_mean),
        ms(mean),
        ms(mark_mean),
    );
    assert_eq!(
        board.free_cards.len(),
        seeded.free_cards - 10,
        "ten archived"
    );
    assert_eq!(board.cards.len(), seeded.run_cards);
    assert!(
        board == per_card,
        "the batched read differs from the per-card read"
    );
    // The mark of the latest write, one view of nodes, one of edges, the
    // first versions of the cards, and the ids of pending settings requests:
    // five calls, whatever the board holds.
    assert_eq!((calls, streams), (5, 3), "batched board read");
    assert_eq!((mark_calls, mark_streams), (1, 0), "mark read");
}

/// The counting spy answers snapshot times from the real store it wraps,
/// never with the trait's refusal.
#[tokio::test]
async fn the_call_counter_forwards_snapshot_times() {
    use hylla_test_support::fixtures::{make_changeset, make_node, test_artifact};

    let dir = tempfile::tempdir().unwrap();
    let storage = SqliteStorage::open_local(dir.path().join("hylla.db"))
        .await
        .expect("store");
    let spy = CallCount::new(Arc::new(storage));
    spy.ensure_schema().await.expect("schema");
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let c1 = Snapshot::committed(1).expect("c1");
    let node = make_node(&artifact, "dated", c1.value());
    spy.apply(make_changeset(scope.clone(), vec![node.clone()]))
        .await
        .expect("apply");

    let made = spy
        .snapshot_time(&scope, c1)
        .await
        .expect("forwarded")
        .expect("the written snapshot is dated");
    let windows = spy
        .node_windows(&scope, &node.core.id)
        .await
        .expect("forwarded");
    assert_eq!(windows.len(), 1);
    let found = spy
        .row_window_times(&windows[0].uuid)
        .await
        .expect("forwarded")
        .expect("the row's uuid is found");
    assert_eq!(found.start, made);
}

/// The batched read and the per-card read agree on the small shapes the board
/// tests seed one by one, so a rewrite that only holds at scale cannot pass.
#[tokio::test]
async fn the_batched_read_equals_the_per_card_read_on_a_small_board() {
    let dir = tempfile::tempdir().unwrap();
    let (work, _spy) = counted_work(dir.path()).await;
    seed_board(&work, 60, dir.path()).await;
    let settings = seeded_settings().await;
    let old = super::legacy::kanban_board(&work, &settings, None)
        .await
        .unwrap();
    let new = crate::work_board::kanban_board(&work, &settings, None)
        .await
        .unwrap();
    pretty_assertions::assert_eq!(new, old);
    assert!(new.free_cards.iter().any(|c| !c.attachments.is_empty()));
    assert!(
        new.free_cards.iter().any(|c| c.parent.is_some()),
        "the parity covers cards under another"
    );
    assert!(
        new.free_cards
            .iter()
            .flat_map(|c| &c.questions)
            .any(|q| q.caused_by.is_some())
    );
}

/// A delete landing from another process between the read of the nodes and
/// the read of the edges is not half seen: that read shows the card with its
/// whole thread, and the next shows it gone. Read at HEAD instead of at the
/// pinned write, the card would show with its thread missing.
#[tokio::test]
async fn a_delete_between_the_node_and_edge_reads_is_not_half_seen() {
    use crate::work_board::kanban_board;
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    seed_board(&work, 12, dir.path()).await;
    let settings = seeded_settings().await;
    let target = work.id_for(WorkNodeKind::Card, "card-2").unwrap();
    let thread = |board: &KanbanBoard| {
        board
            .free_cards
            .iter()
            .find(|c| c.id == target.as_str())
            .map(|c| (c.comments.len(), c.questions.len()))
    };
    let before = kanban_board(&work, &settings, None).await.unwrap();
    assert_eq!(
        thread(&before),
        Some((2, 1)),
        "seeded with two comments and a question"
    );

    let old_pin = work.high_water().await.unwrap();
    let path = dir.path().join("work.db");
    let gone = target.clone();
    spy.before_next_edges(Box::pin(async move {
        let other = WorkGraph::from_storage(Arc::new(
            SqliteStorage::open_local(path)
                .await
                .expect("second handle"),
        ))
        .await
        .expect("schema");
        let card = other.node(&gone).await.expect("card");
        other.delete_card(&card).await.expect("delete");
    }));
    let during = kanban_board(&work, &settings, None).await.unwrap();
    assert_eq!(
        thread(&during),
        Some((2, 1)),
        "the read pinned before the delete shows the card whole"
    );
    let historical = during
        .free_cards
        .iter()
        .find(|card| card.id == target.as_str())
        .unwrap();
    assert!(!historical.receipts_unavailable);
    let original = before
        .free_cards
        .iter()
        .find(|card| card.id == target.as_str())
        .unwrap();
    assert_eq!(historical.receipts, original.receipts);
    assert_eq!(historical.comments, original.comments);
    assert_eq!(historical.questions, original.questions);
    // The graph pin and delivery state were captured together before the delete.
    // An explicit later read of that old pin must not attach today's receipts.
    let current_pin = work.high_water().await.unwrap();
    assert!(current_pin > old_pin);
    let old = work.head_at(old_pin).await.unwrap();
    assert!(!old.current_metadata_available());
    let after = kanban_board(&work, &settings, None).await.unwrap();
    assert_eq!(thread(&after), None, "the next read shows it gone");
}

#[tokio::test]
async fn a_receipt_landing_between_graph_reads_is_not_attached_to_the_captured_view() {
    use crate::work_board::{CardViewedRequest, kanban_board, kanban_card_viewed};
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    let settings = seeded_settings().await;
    let card = work
        .create_card(
            hylla_work::NewCard {
                key: "receipt-race".into(),
                author: author("orchestrator"),
                title: "Receipt race".into(),
                column: "todo".into(),
                body: "Body".into(),
                to: vec!["developer".into()],
            },
            &hylla_work::DeclaredColumns::new(["todo"]).unwrap(),
        )
        .await
        .unwrap();
    let pin = work.high_water().await.unwrap();
    let path = dir.path().join("work.db");
    let id = card.id.to_string();
    spy.before_next_edges(Box::pin(async move {
        let other =
            WorkGraph::from_storage(Arc::new(SqliteStorage::open_local(path).await.unwrap()))
                .await
                .unwrap();
        kanban_card_viewed(
            &other,
            &CardViewedRequest {
                card_id: id.clone(),
                item_ids: vec![id],
            },
            &author("developer"),
        )
        .await
        .unwrap();
    }));
    let during = kanban_board(&work, &settings, None).await.unwrap();
    let held = during
        .free_cards
        .iter()
        .find(|row| row.id == card.id.as_str())
        .unwrap();
    assert!(!held.receipts_unavailable);
    assert!(
        held.receipts.is_empty(),
        "metadata was captured before the concurrent acknowledgement"
    );
    let after = kanban_board(&work, &settings, None).await.unwrap();
    let fresh = after
        .free_cards
        .iter()
        .find(|row| row.id == card.id.as_str())
        .unwrap();
    assert!(
        fresh
            .receipts
            .iter()
            .any(|receipt| receipt.to == "developer" && receipt.stage == "received")
    );
    assert_eq!(
        work.high_water().await.unwrap(),
        pin,
        "receipts never advance the graph clock"
    );
}

/// Every kind of write moves the mark, a write through another handle on the
/// same file moves it, a change to the declared columns moves it, and nothing
/// else does.
#[tokio::test]
async fn the_mark_moves_on_every_change_and_only_then() {
    use crate::work_board::kanban_board_mark;
    let dir = tempfile::tempdir().unwrap();
    let (work, _spy) = counted_work(dir.path()).await;
    let settings = seeded_settings().await;
    let mark = || async { kanban_board_mark(&work, &settings).await.unwrap().mark };
    let cols = hylla_work::DeclaredColumns::new(["todo", "doing"]).unwrap();
    let mut seen = vec![mark().await];
    assert_eq!(mark().await, seen[0], "no write, no move");
    let mut moved = |label: &str, now: String| {
        assert!(
            !seen.contains(&now),
            "{label} did not move the mark: {now} in {seen:?}"
        );
        seen.push(now);
    };

    let card = work
        .create_card(
            hylla_work::NewCard {
                key: "k".into(),
                author: author("orchestrator"),
                title: "K".into(),
                column: "todo".into(),
                body: String::new(),
                to: Vec::new(),
            },
            &cols,
        )
        .await
        .unwrap();
    moved("a new card", mark().await);
    let card = work
        .move_card(&card, author("developer"), "doing", &cols)
        .await
        .unwrap();
    moved("a move", mark().await);
    let q = work
        .create(
            node(WorkNodeKind::Question, "q", "ok?"),
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .unwrap();
    moved("a question", mark().await);
    work.answer(&q, author("developer"), "yes").await.unwrap();
    moved("an answer", mark().await);
    let card = work.archive_card(&card, author("developer")).await.unwrap();
    moved("an archive", mark().await);

    // Another handle on the same file: another process writing.
    let other = WorkGraph::from_storage(Arc::new(
        SqliteStorage::open_local(dir.path().join("work.db"))
            .await
            .unwrap(),
    ))
    .await
    .unwrap();
    let card = other.unarchive_card(&card, author("agent")).await.unwrap();
    moved("a write through another handle", mark().await);
    work.delete_card(&card).await.unwrap();
    moved("a delete", mark().await);

    settings.vocab_column_declare("review", 1015).await.unwrap();
    moved("a new column", mark().await);
    settings
        .vocab_column_set_label("review", Some("Check this"))
        .await
        .unwrap();
    moved("a relabelled column", mark().await);
    let last = seen.last().cloned().unwrap();
    assert_eq!(mark().await, last, "reading moves nothing");
}

#[tokio::test]
async fn selected_card_dispatches_do_not_grow_with_unrelated_ordinary_threads() {
    use crate::work_board::{kanban_card, kanban_card_now};

    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    let settings = seeded_settings().await;
    let columns = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let selected = work
        .create_card(
            hylla_work::NewCard {
                key: "selected-scaling".into(),
                author: author("orchestrator"),
                title: "Selected card".into(),
                column: "todo".into(),
                body: "Selected body".into(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .unwrap();
    work.create(
        node(WorkNodeKind::Comment, "selected-comment", "Selected thread"),
        &[(WorkEdgeKind::On, selected.id.clone())],
    )
    .await
    .unwrap();
    let mut baseline = None;
    let mut seeded = 0;
    for unrelated in [0, 8, 64] {
        for index in seeded..unrelated {
            let card = work
                .create_card(
                    hylla_work::NewCard {
                        key: format!("unrelated-scaling-{index}"),
                        author: author("orchestrator"),
                        title: format!("Unrelated {index}"),
                        column: "todo".into(),
                        body: "Unrelated body".into(),
                        to: Vec::new(),
                    },
                    &columns,
                )
                .await
                .unwrap();
            for comment in 0..3 {
                work.create(
                    node(
                        WorkNodeKind::Comment,
                        &format!("unrelated-scaling-{index}-{comment}"),
                        "Unrelated thread",
                    ),
                    &[(WorkEdgeKind::On, card.id.clone())],
                )
                .await
                .unwrap();
            }
        }
        seeded = unrelated;
        spy.take();
        let stored = kanban_card(&work, selected.id.as_str()).await.unwrap();
        let stored_cost = spy.take();
        let current = kanban_card_now(&work, &settings, selected.id.as_str())
            .await
            .unwrap();
        let current_cost = spy.take();
        assert_eq!(stored.free_card, current.free_card);
        let mut card = stored.free_card.unwrap();
        assert_eq!(card.position, Some(unrelated));
        // New cards precede this card; compare its unchanged content separately.
        card.position = None;
        assert_eq!(card.id, selected.id.as_str());
        assert_eq!(card.body, "Selected body");
        assert_eq!(card.comments.len(), 1);
        assert!(stored_cost.0 > 0 && stored_cost.1 > 0);
        assert!(current_cost.0 > 0 && current_cost.1 > 0);
        eprintln!(
            "CARD_DISPATCH unrelated_cards={unrelated} unrelated_comments={} stored={stored_cost:?} current={current_cost:?}; instrumented Storage calls/streams, not SQL/VM or settings calls",
            unrelated * 3
        );
        if let Some((expected_card, expected_stored, expected_current)) = &baseline {
            assert_eq!(
                &card, expected_card,
                "unrelated threads do not change the card"
            );
            assert_eq!(
                &stored_cost, expected_stored,
                "stored read dispatch amplification"
            );
            assert_eq!(
                &current_cost, expected_current,
                "current read dispatch amplification"
            );
        } else {
            baseline = Some((card, stored_cost, current_cost));
        }
    }
}

/// One card reads as the board shows it, for a free card and a run's card;
/// an archived card reads flagged `archived`; a deleted or never-made card
/// reads as not on the board; the id of another kind of node is refused by
/// name.
#[tokio::test]
async fn one_card_reads_as_the_board_shows_it() {
    use crate::work_board::{KanbanBoardError, kanban_board, kanban_card};
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    seed_board(&work, 60, dir.path()).await;
    let settings = seeded_settings().await;
    let revised_id = work.id_for(WorkNodeKind::Card, "card-0").unwrap();
    let original = work.node(&revised_id).await.unwrap();
    work.revise(&original, author("different-editor"), "Revised body")
        .await
        .unwrap();
    let board = kanban_board(&work, &settings, None).await.unwrap();
    let revised = board
        .free_cards
        .iter()
        .find(|card| card.id == revised_id.as_str())
        .unwrap();
    assert_eq!(revised.author, original.author.as_str());
    assert_eq!(revised.sent_at, original.sent_at);
    assert_eq!(revised.body, "Revised body");
    let opened = crate::work_board::kanban_card_now(&work, &settings, revised_id.as_str())
        .await
        .unwrap();
    assert_eq!(opened.free_card.as_ref(), Some(revised));

    for free in board.free_cards.iter().step_by(7) {
        spy.take();
        let read = kanban_card(&work, &free.id).await.unwrap();
        assert_eq!(read.free_card.as_ref(), Some(free));
        assert_eq!(read.card, None);
        // Targeted reads trade broad streams for thread-local queries. The real
        // big-board payload budget lives in tests/board_read_cost.rs.
        eprintln!(
            "selected card {} storage calls/drains: {:?}",
            free.id,
            spy.take()
        );
    }
    let step = &board.cards[0];
    let read = kanban_card(&work, &step.id).await.unwrap();
    assert_eq!((read.card.as_ref(), read.free_card), (Some(step), None));

    let archived = work
        .id_for(WorkNodeKind::Card, "card-49")
        .expect("seeded archived card");
    let read = kanban_card(&work, archived.as_str()).await.unwrap();
    assert_eq!(
        (
            read.card,
            read.free_card.map(|c| (c.archived, c.thread_held))
        ),
        (None, Some((true, true))),
        "an archived card reads whole, flagged, for the Archived lane to open"
    );
    // Seeded with a comment and no file, so nothing outside it holds it.
    let gone = work.id_for(WorkNodeKind::Card, "card-1").unwrap();
    assert!(
        kanban_card(&work, gone.as_str())
            .await
            .unwrap()
            .free_card
            .is_some()
    );
    work.delete_card(&work.node(&gone).await.unwrap())
        .await
        .unwrap();
    let read = kanban_card(&work, gone.as_str()).await.unwrap();
    assert_eq!((read.card, read.free_card), (None, None), "deleted");
    let never = work.id_for(WorkNodeKind::Card, "never-made").unwrap();
    let read = kanban_card(&work, never.as_str()).await.unwrap();
    assert_eq!((read.card, read.free_card), (None, None), "never made");

    let comment = work.id_for(WorkNodeKind::Comment, "c-2-0").unwrap();
    let id = comment.as_str();
    let err = kanban_card(&work, id).await.expect_err("not a card");
    assert!(
        matches!(&err, KanbanBoardError::NotACard { id: named } if named == id),
        "{id}: {err:?}"
    );
}
