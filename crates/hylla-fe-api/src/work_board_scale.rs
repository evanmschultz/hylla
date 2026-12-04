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

/// How an answered question's words are prepared, for each shape of answer:
/// one an older build wrote, which kept no words, needs the card's history,
/// read in one batch that de-duplicates its pairs and is reused; one that kept
/// its words needs no read at all.
#[tokio::test]
async fn question_history_preparation_batches_deduplicates_and_reuses_pairs() {
    for (case, keeps_words, batch, pairs) in [
        ("an older build's answer", false, (1, 0), 1),
        ("an answer that kept its words", true, (0, 0), 0),
    ] {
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
        cascade
            .push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
        let limits = hylla_work::WorkLimits::resolve(&cascade).unwrap();
        let question = work
            .ask_about_card(&card, author("orchestrator"), &limits, None)
            .await
            .unwrap();
        if keeps_words {
            work.answer(&question, author("developer"), "yes")
                .await
                .unwrap();
        } else {
            // The row an older build wrote: an answer with no words kept.
            work.create(
                NewWorkNode {
                    kind: WorkNodeKind::Answer,
                    key: "older-answer".into(),
                    author: author("developer"),
                    body: "yes".into(),
                    to: Vec::new(),
                },
                &[(WorkEdgeKind::Answers, question.id.clone())],
            )
            .await
            .unwrap();
        }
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
        assert_eq!(spy.take(), batch, "{case}: batches, no point reads");
        assert_eq!(
            spy.history_pairs.load(Ordering::SeqCst),
            pairs,
            "{case}: a duplicate pair is read at most once"
        );
        assert_eq!(
            head.card_question_words(&hylla_work::Sight::person(), &question, &card.id)
                .await
                .unwrap()
                .1,
            "Before body",
            "{case}"
        );
        assert_eq!(spy.take(), (0, 0), "{case}: the words come prepared");
        head.prepare_question_words(&hylla_work::Sight::person(), &[pair])
            .await
            .unwrap();
        assert_eq!(
            spy.take(),
            (0, 0),
            "{case}: same pin needs no second preparation"
        );
        assert_eq!(spy.history_pairs.load(Ordering::SeqCst), pairs, "{case}");
    }
}

#[path = "phone_check_measure.rs"]
mod phone_check_measure;

#[path = "board_head_tests.rs"]
mod board_head_tests;

#[path = "one_card_read_tests.rs"]
mod one_card_read_tests;

/// Counts every storage call a read makes, over the real adapter, changing
/// nothing it forwards.
pub(crate) struct CallCount {
    inner: Arc<dyn Storage>,
    pub(crate) calls: AtomicUsize,
    pub(crate) streams: AtomicUsize,
    /// Reads whose size grows with the whole graph or every card's history
    /// rather than with what changed: what a check must never repeat.
    pub(crate) scans: AtomicUsize,
    history_pairs: AtomicUsize,
    /// Cards the column order reads returned: one small row per card of each
    /// column read, which no payload count sees.
    pub(crate) order_rows: AtomicUsize,
    /// Runs once, before the next edge read starts: a write landing between
    /// two reads of one board read.
    before_edges: std::sync::Mutex<Option<futures::future::BoxFuture<'static, ()>>>,
}

impl CallCount {
    pub(crate) fn new(inner: Arc<dyn Storage>) -> Self {
        Self {
            inner,
            calls: AtomicUsize::new(0),
            streams: AtomicUsize::new(0),
            scans: AtomicUsize::new(0),
            history_pairs: AtomicUsize::new(0),
            order_rows: AtomicUsize::new(0),
            before_edges: std::sync::Mutex::new(None),
        }
    }

    /// Lands `write` before the next edge read begins.
    pub(crate) fn before_next_edges(&self, write: futures::future::BoxFuture<'static, ()>) {
        *self.before_edges.lock().expect("hook") = Some(write);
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

    /// Whole-graph or whole-history reads since the last call.
    pub(crate) fn take_scans(&self) -> usize {
        self.scans.swap(0, Ordering::SeqCst)
    }
}

/// Whether a read's size follows the whole graph rather than one change: no
/// endpoint or file to narrow it, and a pin or history predicate rather than
/// "opened or closed since". A kind filter narrows it only to the column
/// order rows, one per column; every other kind grows with the board.
fn scans_whole<K: AsRef<str>>(
    snapshot: Option<&hylla_model::SnapshotPredicate>,
    kinds: &[K],
) -> bool {
    use hylla_model::SnapshotPredicate as P;
    let delta = matches!(snapshot, Some(P::After(_) | P::ClosedAfter(_)));
    let few = !kinds.is_empty()
        && kinds
            .iter()
            .all(|kind| kind.as_ref() == WorkNodeKind::Order.as_str());
    !delta && !few
}

#[async_trait]
impl Storage for CallCount {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
    }
    fn board_format(&self) -> Option<hylla_storage::BoardFormat> {
        self.inner.board_format()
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
    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        self.call();
        self.history_pairs.fetch_add(pairs.len(), Ordering::SeqCst);
        self.inner.get_node_pairs(scope, pairs).await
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
    async fn work_card_orders_in(
        &self,
        scope: &Scope,
        columns: &[String],
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardOrder>, StorageError> {
        self.call();
        let orders = self.inner.work_card_orders_in(scope, columns, at).await?;
        self.order_rows.fetch_add(orders.len(), Ordering::SeqCst);
        Ok(orders)
    }
    async fn work_card_places(
        &self,
        scope: &Scope,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, StorageError> {
        self.call();
        self.inner.work_card_places(scope, at).await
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
        if q.file_path.is_none() && scans_whole(q.snapshot.as_ref(), &q.kinds) {
            self.scans.fetch_add(1, Ordering::SeqCst);
        }
        self.inner.nodes(q)
    }
    /// One id range, never a scan: passed on so the adapter's own range read
    /// runs, not the trait's whole-scope filter.
    fn open_nodes_with_id_prefix(
        &self,
        scope: &Scope,
        prefix: &str,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.call();
        self.streams.fetch_add(1, Ordering::SeqCst);
        self.inner.open_nodes_with_id_prefix(scope, prefix)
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
        if q.from.is_none() && q.to.is_none() && scans_whole(q.snapshot.as_ref(), &q.kinds) {
            self.scans.fetch_add(1, Ordering::SeqCst);
        }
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
        self.inner.high_water(scope).await
    }
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.inner.search(q).await
    }
    async fn keyword_prefix_ids(
        &self,
        scope: &Scope,
        prefix: &str,
        at: Snapshot,
    ) -> Result<Vec<NodeId>, StorageError> {
        self.inner.keyword_prefix_ids(scope, prefix, at).await
    }
    async fn keyword_terms_at(
        &self,
        scope: &Scope,
        words: &[String],
        prefix: Option<&str>,
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        self.inner.keyword_terms_at(scope, words, prefix, at).await
    }
    async fn keyword_hits_of(
        &self,
        q: SearchQuery,
        rows: &[NodeId],
    ) -> Result<Vec<SearchHit>, StorageError> {
        self.inner.keyword_hits_of(q, rows).await
    }
    async fn keyword_terms_of(
        &self,
        scope: &Scope,
        words: &[String],
        rows: &[NodeId],
        at: Snapshot,
    ) -> Result<Option<Vec<hylla_storage::KeywordTerm>>, StorageError> {
        self.inner.keyword_terms_of(scope, words, rows, at).await
    }
    async fn work_entry_hits(
        &self,
        scope: &Scope,
        whole: &[String],
        prefix: Option<&str>,
        at: Snapshot,
        offered: std::sync::Arc<std::collections::HashSet<hylla_model::NodeId>>,
        want: u32,
        skip: u64,
    ) -> Result<hylla_storage::WorkEntryWalk, StorageError> {
        self.call();
        self.inner
            .work_entry_hits(scope, whole, prefix, at, offered, want, skip)
            .await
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
    let seeding = Instant::now();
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
    // the way a person or an agent nests cards later.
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
    eprintln!(
        "SEED_BOARD free={free} ms={:.0}",
        seeding.elapsed().as_secs_f64() * 1000.0
    );
    seeded
}

/// A file-backed work graph behind the counting spy, opened by the app's own
/// open of the board file: the work role, the shipped lock policy and the
/// write-ahead log.
pub(crate) async fn counted_work(dir: &std::path::Path) -> (WorkGraph, Arc<CallCount>) {
    let path = camino::Utf8PathBuf::from_path_buf(dir.join("work.db")).expect("a UTF-8 path");
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(
        hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
            .expect("the shipped lock policy"),
    );
    let storage = hylla_work::open_sqlite_at(&path, &cascade)
        .await
        .expect("work.db");
    let spy = Arc::new(CallCount::new(Arc::new(storage)));
    let work = WorkGraph::from_storage(spy.clone()).await.expect("schema");
    (work, spy)
}

/// One open, seeded board: its folder, its work graph and the counting spy.
pub(crate) type SeededBoard = (tempfile::TempDir, WorkGraph, Arc<CallCount>);

/// `count` boards of `free` free cards, each in its own folder. One is seeded
/// through the app's writes; the others are copies of its files, taken after
/// it is closed, so every board holds the same ids and the same writes.
/// Seeding is thousands of commits that each wait on the disk, and a copy is
/// a few file writes.
pub(crate) async fn seeded_boards(free: usize, count: usize) -> Vec<SeededBoard> {
    let seeded = tempfile::tempdir().unwrap();
    {
        let (work, _spy) = counted_work(seeded.path()).await;
        seed_board(&work, free, seeded.path()).await;
    }
    // No journal and no write-ahead file beside the database: no write is in
    // flight and none waits outside the file when the folder is copied.
    for beside in ["work.db-journal", "work.db-wal", "work.db-shm"] {
        assert!(
            !seeded.path().join(beside).exists(),
            "{beside} is beside the seeded database, so a copy could miss a write"
        );
    }
    let mut dirs = vec![seeded];
    for _ in 1..count {
        let dir = tempfile::tempdir().unwrap();
        copy_folder(dirs[0].path(), dir.path());
        dirs.push(dir);
    }
    let mut boards = Vec::with_capacity(count);
    for dir in dirs {
        let (work, spy) = counted_work(dir.path()).await;
        boards.push((dir, work, spy));
    }
    boards
}

/// Copies every file under `from` into `to`, keeping the folders.
fn copy_folder(from: &std::path::Path, to: &std::path::Path) {
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            std::fs::create_dir(&target).unwrap();
            copy_folder(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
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
    // The last fixture answers its edited cards the way an older build did.
    let shapes = [(0, false), (10, false), (100, false), (10, true)];
    for ((changed, older), (dir, work, spy)) in shapes
        .into_iter()
        .zip(seeded_boards(500, shapes.len()).await)
    {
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
            if older && i < changed {
                // The row an older build wrote: an answer with no words kept.
                work.create(
                    NewWorkNode {
                        kind: WorkNodeKind::Answer,
                        key: format!("older-answer-{i}"),
                        author: author("developer"),
                        body: "yes".into(),
                        to: Vec::new(),
                    },
                    &[(WorkEdgeKind::Answers, question.id.clone())],
                )
                .await
                .unwrap();
            } else {
                work.answer(&question, author("developer"), "yes")
                    .await
                    .unwrap();
            }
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
        crate::work_board::kanban_board(&work, &settings, None, None)
            .await
            .unwrap();
        fixtures.push((dir, work, spy, settings, changed, older, Vec::new()));
    }
    let count = fixtures.len();
    for round in 0..9 {
        for offset in 0..count {
            let index = (round + offset) % count;
            let (_, work, spy, settings, _, older, samples) = &mut fixtures[index];
            spy.take();
            let start = Instant::now();
            let board = crate::work_board::kanban_board(work, settings, None, None)
                .await
                .unwrap();
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            let (calls, drains) = spy.take();
            assert_eq!(board.free_cards.len(), 490);
            // The mark and the open settings requests. An answer keeps its
            // question's words, so the read makes no history read; only an
            // answer an older build wrote, with no words kept, makes the one
            // batch read of history.
            assert_eq!((calls, drains), (2 + usize::from(*older), 0));
            samples.push(elapsed);
        }
    }
    for (_, _, _, _, changed, older, samples) in &mut fixtures {
        samples.sort_by(f64::total_cmp);
        eprintln!(
            "ANSWER_MATCHED answered=200 changed={changed} older={older} samples={} mean_ms={:.3} median_ms={:.3} min_ms={:.3} max_ms={:.3}",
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
            .snapshot_start;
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
        crate::work_board::kanban_board(&work, &settings, None, None)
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
                        && row.version.snapshot_start <= *at
                        && row.version.snapshot_end.is_none_or(|end| end > *at))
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
    // Read once: the comparison below needs the board and its call count, and
    // each further read of it costs more than the rest of this test.
    spy.take();
    let old_start = Instant::now();
    let per_card = super::legacy::kanban_board(&work, &settings, None, None)
        .await
        .expect("per-card board");
    let old_once = old_start.elapsed();
    let (old_calls, old_streams) = spy.take();
    let (board, (calls, streams), mean) = measure(&spy, 5, || async {
        crate::work_board::kanban_board(&work, &settings, None, None)
            .await
            .expect("board")
    })
    .await;
    let (_, (mark_calls, mark_streams), mark_mean) = measure(&spy, 20, || async {
        crate::work_board::kanban_board_mark(&work, &settings, None)
            .await
            .expect("mark");
        KanbanBoard::default()
    })
    .await;
    let wire = serde_json::to_vec(&board).unwrap().len();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
    eprintln!(
        "BOARD_READ cards={} run_cards={} thread_nodes={} wire_bytes={wire}\n  \
         per_card: storage_calls={old_calls} drains={old_streams} first_read_ms={:.1}\n  \
         batched:  storage_calls={calls} drains={streams} mean_ms={:.1}\n  \
         mark:     storage_calls={mark_calls} drains={mark_streams} mean_ms={:.2}",
        board.free_cards.len(),
        board.cards.len(),
        seeded.thread_nodes,
        ms(old_once),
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
    let old = super::legacy::kanban_board(&work, &settings, None, None)
        .await
        .unwrap();
    let new = crate::work_board::kanban_board(&work, &settings, None, None)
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
    let before = kanban_board(&work, &settings, None, None).await.unwrap();
    assert_eq!(
        thread(&before),
        Some((2, 1)),
        "seeded with two comments and a question"
    );

    // A write before the read, so the read moves the held board forward and
    // the delete lands between that move's node and edge reads.
    work.create(
        node(WorkNodeKind::Comment, "c-before-race", "Before the race."),
        &[(
            WorkEdgeKind::On,
            work.id_for(WorkNodeKind::Card, "card-3").unwrap(),
        )],
    )
    .await
    .unwrap();
    let path = dir.path().join("work.db");
    let gone = target.clone();
    spy.before_next_edges(Box::pin(async move {
        let other = WorkGraph::from_storage(Arc::new(
            SqliteStorage::open_local_as(path, hylla_storage_sqlite::StoreRole::Work)
                .await
                .expect("second handle"),
        ))
        .await
        .expect("schema");
        let card = other.node(&gone).await.expect("card");
        other.delete_card(&card).await.expect("delete");
    }));
    let during = kanban_board(&work, &settings, None, None).await.unwrap();
    assert_eq!(
        thread(&during),
        Some((2, 1)),
        "the read pinned before the delete shows the card whole"
    );
    let after = kanban_board(&work, &settings, None, None).await.unwrap();
    assert_eq!(thread(&after), None, "the next read shows it gone");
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
    let mark = || async {
        kanban_board_mark(&work, &settings, None)
            .await
            .unwrap()
            .mark
    };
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
        SqliteStorage::open_local_as(
            dir.path().join("work.db"),
            hylla_storage_sqlite::StoreRole::Work,
        )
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

/// Sessions bound within the window in the poll measure below; every other
/// one holds its lock.
const RECENT_SESSIONS: usize = 20;

/// Sessions bound outside the window in the poll measure below. Each is two
/// settings writes in memory; lower it if seeding them is slow.
const OLD_SESSIONS: usize = 2_000;

/// Polls of the mark before timing, so first-use costs are not measured.
const MARK_WARM_UP: usize = 3;

/// Timed polls of the mark; the median is printed.
const MARK_SAMPLES: usize = 21;

/// Polls the mark `MARK_WARM_UP` times, then times `MARK_SAMPLES` polls, and
/// returns the last mark with the sorted times in milliseconds.
async fn timed_marks(
    work: &WorkGraph,
    settings: &SettingsDb,
    sessions: Option<&std::path::Path>,
) -> (String, Vec<f64>) {
    let poll = || async {
        crate::work_board::kanban_board_mark(work, settings, sessions)
            .await
            .expect("mark")
            .mark
    };
    for _ in 0..MARK_WARM_UP {
        poll().await;
    }
    let mut mark = String::new();
    let mut samples = Vec::with_capacity(MARK_SAMPLES);
    for _ in 0..MARK_SAMPLES {
        let start = Instant::now();
        mark = poll().await;
        samples.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    samples.sort_by(f64::total_cmp);
    (mark, samples)
}

/// Prints one line of the poll measure: how many sessions are bound, whether
/// a lock folder was given, and the times of the polls.
fn print_marks(old: usize, folder: bool, samples: &[f64]) {
    eprintln!(
        "MARK_POLL recent={RECENT_SESSIONS} old={old} folder={folder} samples={} median_ms={:.3} min_ms={:.3} max_ms={:.3}",
        samples.len(),
        samples[samples.len() / 2],
        samples[0],
        samples[samples.len() - 1]
    );
}

/// The mark a reader polls looks at a lock only for a session within the
/// window or one a record holds, and for each default, so sessions bound long
/// ago with no record add no lock look.
/// This prints the poll's median time with and without a lock folder, before
/// and after many old sessions are bound; it judges no time. What holds by
/// design is checked: old sessions change neither the mark nor whom the
/// pickers offer, and the mark costs one storage call. The lock read answers
/// only on macOS, so the check of whom a folder offers runs only there.
#[tokio::test(flavor = "multi_thread")]
async fn the_mark_poll_does_not_grow_with_sessions_bound_long_ago() {
    use crate::work_board::board_people;
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    let settings = seeded_settings().await;
    settings
        .seed_default_board_sessions()
        .await
        .expect("window");
    settings
        .board_recipients_set(&hylla_settings::BoardRecipients {
            default: vec!["reviewer".to_owned()],
        })
        .await
        .expect("defaults");
    let sessions = tempfile::tempdir().expect("lock folder");
    let folder = Some(sessions.path());

    let mut claims = Vec::new();
    let mut held = Vec::new();
    let mut recent = Vec::new();
    for i in 0..RECENT_SESSIONS {
        let name = format!("recent-{i:02}");
        settings
            .board_identity_bind(&name, &format!("u-{name}"))
            .await
            .expect("bind");
        if i % 2 == 0 {
            claims.push(hylla_settings::claim_board_name(sessions.path(), &name).expect("held"));
            held.push(name.clone());
        }
        recent.push(name);
    }
    let tail = [hylla_work::DEVELOPER.to_owned(), "reviewer".to_owned()];
    let with_folder: Vec<String> = held.iter().cloned().chain(tail.clone()).collect();
    let without_folder: Vec<String> = recent.iter().cloned().chain(tail).collect();
    let check_offered = || async {
        if cfg!(target_os = "macos") {
            assert_eq!(
                board_people(&settings, folder)
                    .await
                    .expect("people")
                    .participants,
                with_folder,
                "a folder offers the held sessions, the person and the default"
            );
        }
        assert_eq!(
            board_people(&settings, None)
                .await
                .expect("people")
                .participants,
            without_folder,
            "no folder offers every session in the window, the person and the default"
        );
    };
    check_offered().await;
    spy.take();
    crate::work_board::kanban_board_mark(&work, &settings, folder)
        .await
        .expect("mark");
    assert_eq!(spy.take(), (1, 0), "the mark reads the store once");

    let (folder_mark, folder_times) = timed_marks(&work, &settings, folder).await;
    let (bare_mark, bare_times) = timed_marks(&work, &settings, None).await;
    print_marks(0, true, &folder_times);
    print_marks(0, false, &bare_times);

    // Bound, then dated long before any window, as an old session's row
    // reads.
    let seeding = Instant::now();
    let long_ago = "2026-01-01T00:00:00Z";
    for i in 0..OLD_SESSIONS {
        let name = format!("old-{i:04}");
        settings
            .board_identity_bind(&name, &format!("u-{name}"))
            .await
            .expect("bind");
        settings
            .setting_set(
                &format!("{}{name}", hylla_settings::BOARD_IDENTITY_KEY_PREFIX),
                &serde_json::json!({"uuid": format!("u-{name}"), "bound_at": long_ago,
                                    "last_seen": long_ago}),
            )
            .await
            .expect("an old session");
    }
    eprintln!(
        "MARK_POLL_SEED old={OLD_SESSIONS} ms={:.0}",
        seeding.elapsed().as_secs_f64() * 1000.0
    );

    check_offered().await;
    spy.take();
    crate::work_board::kanban_board_mark(&work, &settings, folder)
        .await
        .expect("mark");
    assert_eq!(spy.take(), (1, 0), "old sessions add no store read");

    let (folder_mark_old, folder_times_old) = timed_marks(&work, &settings, folder).await;
    let (bare_mark_old, bare_times_old) = timed_marks(&work, &settings, None).await;
    print_marks(OLD_SESSIONS, true, &folder_times_old);
    print_marks(OLD_SESSIONS, false, &bare_times_old);
    assert_eq!(
        folder_mark, folder_mark_old,
        "old sessions do not move the mark"
    );
    assert_eq!(
        bare_mark, bare_mark_old,
        "old sessions do not move the mark with no folder"
    );
    drop(claims);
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
    let board = kanban_board(&work, &settings, None, None).await.unwrap();

    for free in board.free_cards.iter().step_by(7) {
        spy.take();
        let read = kanban_card(&work, &free.id).await.unwrap();
        assert_eq!(read.free_card.as_ref(), Some(free));
        assert_eq!(read.card, None);
        // The board read above left the graph holding the board, and nothing
        // was written since: the open only checks the mark.
        assert_eq!(
            spy.take(),
            (1, 0),
            "one card costs one view, not one per row"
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
