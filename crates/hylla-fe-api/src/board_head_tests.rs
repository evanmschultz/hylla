//! The board a graph holds and moves forward reads exactly as a board read
//! whole at the same write, after every kind of write the board shows.

use super::*;

use crate::board_sync::kanban_board_since;
use crate::dto::{KanbanBoardChanges, KanbanBoardSinceRequest};
use crate::work_board::{kanban_board, kanban_card_now};

fn ask_of(copy: &KanbanBoardChanges) -> KanbanBoardSinceRequest {
    KanbanBoardSinceRequest {
        since: copy.at,
        store_id: Some(copy.store_id.clone()),
        held: copy.held.clone(),
    }
}

fn limits() -> hylla_work::WorkLimits {
    let mut cascade = hylla_config::Cascade::new();
    cascade.push(hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).unwrap());
    hylla_work::WorkLimits::resolve(&cascade).unwrap()
}

/// Every board read the held graph answers equals the same read on a graph
/// opened fresh on the same file, which reads the board whole. `ask` is what
/// a reader last held, so the changes since it compare too.
async fn same_as_whole(
    work: &WorkGraph,
    store: &Arc<SqliteStorage>,
    settings: &SettingsDb,
    ask: &mut KanbanBoardSinceRequest,
    step: &str,
) {
    let whole = WorkGraph::from_storage(store.clone()).await.unwrap();
    let person = author("developer");
    let held_changes = kanban_board_since(work, settings, Some(&person), ask)
        .await
        .unwrap();
    let whole_changes = kanban_board_since(&whole, settings, Some(&person), ask)
        .await
        .unwrap();
    assert_eq!(
        held_changes, whole_changes,
        "{step}: changes since the last check"
    );
    let first = KanbanBoardSinceRequest::default();
    assert_eq!(
        kanban_board_since(work, settings, Some(&person), &first)
            .await
            .unwrap(),
        kanban_board_since(&whole, settings, Some(&person), &first)
            .await
            .unwrap(),
        "{step}: the whole board a new reader gets"
    );
    assert_eq!(
        kanban_board(work, settings, Some(&person)).await.unwrap(),
        kanban_board(&whole, settings, Some(&person)).await.unwrap(),
        "{step}: the board"
    );
    // Every card ever made, deleted ones too: a deleted card reads empty.
    let head = whole.head().await.unwrap();
    let mut cards = head.ids_of(WorkNodeKind::Card);
    cards.extend(
        whole
            .closed_since(
                WorkNodeKind::Card,
                Snapshot::committed(0).unwrap(),
                head.at(),
            )
            .await
            .unwrap(),
    );
    cards.sort();
    cards.dedup();
    for card in &cards {
        assert_eq!(
            kanban_card_now(work, settings, card.as_str())
                .await
                .unwrap(),
            kanban_card_now(&whole, settings, card.as_str())
                .await
                .unwrap(),
            "{step}: card {card} as opened"
        );
    }
    *ask = ask_of(&held_changes);
}

#[expect(
    clippy::too_many_lines,
    reason = "one board, every kind of write, a check after each"
)]
#[tokio::test(flavor = "multi_thread")]
async fn a_held_board_reads_as_a_whole_read_after_every_kind_of_write() {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SqliteStorage::open_local(dir.path().join("work.db"))
            .await
            .expect("work.db"),
    );
    let work = WorkGraph::from_storage(store.clone())
        .await
        .expect("schema");
    let settings = seeded_settings().await;
    seed_board(&work, 30, dir.path()).await;
    let cols = hylla_work::DeclaredColumns::new(["todo", "doing", "done"]).unwrap();
    let limits = limits();
    let board = hylla_work::Board::new(&work, &settings);
    let card_id = |n: usize| {
        work.id_for(WorkNodeKind::Card, &format!("card-{n}"))
            .unwrap()
    };
    let card = async |n: usize| work.node(&card_id(n)).await.unwrap();
    let mut ask = KanbanBoardSinceRequest::default();
    same_as_whole(&work, &store, &settings, &mut ask, "seeded").await;

    let comment = work
        .create(
            node(WorkNodeKind::Comment, "eq-comment", "A new comment."),
            &[(WorkEdgeKind::On, card_id(6))],
        )
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "comment").await;

    work.move_card(&card(3).await, author("developer"), "done", &cols)
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "move").await;

    let edited = card(4).await;
    board
        .edit(
            &edited,
            &work.maker(&edited.id).await.unwrap(),
            Some("A new title".into()),
            Some("New words.".into()),
            &limits,
        )
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "edit").await;

    work.archive_card(&card(5).await, author("developer"))
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "archive").await;

    work.unarchive_card(&card(5).await, author("developer"))
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "unarchive").await;

    work.delete_card(&card(7).await).await.unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "delete").await;

    let question = work
        .node(&work.id_for(WorkNodeKind::Question, "q-2").unwrap())
        .await
        .unwrap();
    let answer = work
        .answer(&question, author("developer"), "That way.")
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "answer").await;

    let policy = hylla_work::AttachPolicy::new(
        hylla_settings::shipped_attachment_limits()
            .unwrap()
            .max_bytes,
    );
    let shot = dir.path().join("eq-shot.png");
    std::fs::write(&shot, b"\x89PNG\r\n\x1a\nequal").unwrap();
    work.attach(
        &card_id(1),
        author("developer"),
        hylla_work::AttachmentFile::probe(&shot, None, &policy).unwrap(),
    )
    .await
    .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "attach").await;

    work.record_receipt(
        &comment.id,
        &author("orchestrator"),
        hylla_work::ReceiptStage::Delivered,
    )
    .await
    .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "receipt").await;

    work.reparent_card(
        &card(9).await,
        Some(&card_id(10)),
        hylla_work::ChangeLine {
            author: author("developer"),
            body: "Put under another card.".into(),
            change: hylla_work::BoardChange::Pinned,
            to: Vec::new(),
        },
    )
    .await
    .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "reparent").await;

    // A nest or unnest closes an edge and opens none at the same endpoints,
    // so the closed edge is all that tells the held board it went.
    let line = || hylla_work::ChangeLine {
        author: author("developer"),
        body: "Nest.".into(),
        change: hylla_work::BoardChange::Pinned,
        to: Vec::new(),
    };
    work.reparent_card(&card(20).await, Some(&card_id(21)), line())
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "nest").await;
    work.reparent_card(&card(21).await, Some(&card_id(22)), line())
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "nest a chain").await;
    work.reparent_card(&card(20).await, None, line())
        .await
        .unwrap();
    work.reparent_card(&card(22).await, Some(&card_id(20)), line())
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "unnest and nest again").await;

    let run = work.id_for(WorkNodeKind::Run, "run%2F0").unwrap();
    let step = work
        .create(
            node(WorkNodeKind::Card, "run%2F0:step%3A9", "doing"),
            &[(WorkEdgeKind::StepOf, run)],
        )
        .await
        .unwrap();
    work.create(
        node(WorkNodeKind::Question, "eq-rq", "Carry on?"),
        &[(WorkEdgeKind::On, step.id.clone())],
    )
    .await
    .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "run step").await;

    board
        .place(&card(12).await, &author("developer"), "todo", Some(0))
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "place").await;

    board
        .pin(&card(13).await, &author("developer"), true)
        .await
        .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "pin").await;

    // Made, changed and moved between two checks: its first version is
    // already closed when the held board next moves.
    let made = work
        .create_card(
            hylla_work::NewCard {
                key: "eq-made".into(),
                author: author("orchestrator"),
                title: "Made between checks".into(),
                column: "todo".into(),
                body: "First words.".into(),
                to: Vec::new(),
            },
            &cols,
        )
        .await
        .unwrap();
    let made = board
        .edit(
            &made,
            &author("orchestrator"),
            None,
            Some("Second words.".into()),
            &limits,
        )
        .await
        .unwrap();
    work.move_card(&made, author("orchestrator"), "doing", &cols)
        .await
        .unwrap();
    // Several kinds in one stretch.
    work.create(
        node(WorkNodeKind::Comment, "eq-comment-2", "Another."),
        &[(WorkEdgeKind::On, card_id(14))],
    )
    .await
    .unwrap();
    work.archive_card(&card(15).await, author("developer"))
        .await
        .unwrap();
    work.delete_card(&card(19).await).await.unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "many in one stretch").await;

    // What hangs on a thread entry rather than on the card.
    work.attach(
        &comment.id,
        author("developer"),
        hylla_work::AttachmentFile::probe(&shot, None, &policy).unwrap(),
    )
    .await
    .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "file on a comment").await;
    work.record_receipt(
        &answer.id,
        &author("orchestrator"),
        hylla_work::ReceiptStage::Received,
    )
    .await
    .unwrap();
    same_as_whole(&work, &store, &settings, &mut ask, "receipt on an answer").await;
}

/// A comment on a card the held board already has, landing while the board
/// moves forward, opens a node and an edge past the move's pin. The move
/// takes neither; the next read takes both.
#[tokio::test(flavor = "multi_thread")]
async fn a_comment_landing_during_a_move_arrives_whole_on_the_next_read() {
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    seed_board(&work, 6, dir.path()).await;
    let settings = seeded_settings().await;
    let target = work.id_for(WorkNodeKind::Card, "card-1").unwrap();
    let comments = |board: &crate::dto::KanbanBoard| {
        board
            .free_cards
            .iter()
            .find(|c| c.id == target.as_str())
            .map(|c| c.comments.len())
            .expect("the card is on the board")
    };
    let first = comments(&kanban_board(&work, &settings, None).await.unwrap());

    // A write before the read, so the read moves the held board forward and
    // the comment lands between that move's node and edge reads.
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
    let on = target.clone();
    spy.before_next_edges(Box::pin(async move {
        let other = WorkGraph::from_storage(Arc::new(
            SqliteStorage::open_local(path)
                .await
                .expect("second handle"),
        ))
        .await
        .expect("schema");
        other
            .create(
                node(WorkNodeKind::Comment, "c-racing", "Racing."),
                &[(WorkEdgeKind::On, on)],
            )
            .await
            .expect("racing comment");
    }));
    let during = kanban_board(&work, &settings, None).await.unwrap();
    assert_eq!(
        comments(&during),
        first,
        "the read pinned before the comment leaves it out"
    );
    let after = kanban_board(&work, &settings, None).await.unwrap();
    assert_eq!(comments(&after), first + 1, "the next read has it");
    let whole = WorkGraph::from_storage(Arc::new(
        SqliteStorage::open_local(dir.path().join("work.db"))
            .await
            .unwrap(),
    ))
    .await
    .unwrap();
    assert_eq!(
        after,
        kanban_board(&whole, &settings, None).await.unwrap(),
        "the next read is the board read whole"
    );
}

/// A move that fails after the view has moved leaves the held board half
/// moved: its view at the new write, its order still the old one. The held
/// board is dropped, so the next read is the board read whole, never that
/// half-moved board served as current.
#[tokio::test(flavor = "multi_thread")]
async fn a_move_that_fails_part_way_is_never_served_on_the_next_read() {
    let dir = tempfile::tempdir().unwrap();
    let work = work_on_file(dir.path()).await;
    seed_board(&work, 4, dir.path()).await;
    work.board_head().await.expect("the board reads");
    let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let template = work
        .create_card(
            hylla_work::NewCard {
                key: "bad-template".into(),
                author: author("orchestrator"),
                title: "Template".into(),
                column: "todo".into(),
                body: "Its row is copied.".into(),
                to: Vec::new(),
            },
            &cols,
        )
        .await
        .unwrap();

    // A card the held board has never seen, whose first row is malformed:
    // the move reads it past the view's old pin and fails decoding it.
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let mut row = work.storage().get_node(&scope, &template.id).await.unwrap();
    row.core.id = work.id_for(WorkNodeKind::Card, "bad-first").unwrap();
    row.core.content = Some("not valid work payload".into());
    row.version = hylla_model::SnapshotWindow::open(Snapshot::new(
        work.high_water().await.unwrap().value() + Snapshot::SCALE,
    ));
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();
    let bad = |read: Result<hylla_work::BoardHead, hylla_work::WorkError>, what: &str| {
        let named = match &read {
            Err(hylla_work::WorkError::Corrupt { id, .. }) => id.as_str().ends_with("/bad-first"),
            _ => false,
        };
        assert!(
            named,
            "{what}: {:?}",
            read.as_ref().map(|board| board.head.at())
        );
    };
    bad(work.board_head().await, "the move meets the malformed row");
    // A board read whole meets the same row, so the next read fails as one.
    bad(
        work_on_file(dir.path()).await.board_head().await,
        "the board read whole",
    );
    bad(
        work.board_head().await,
        "the next read at the same write is refused as the whole read is",
    );
}

/// A board the held graph cannot build, for a malformed card row, is tried
/// once per write: every read after it at the same write is refused, or read
/// plain by `head()`, without building it again.
#[tokio::test(flavor = "multi_thread")]
async fn a_board_refused_at_a_write_is_not_built_again_until_the_next() {
    let dir = tempfile::tempdir().unwrap();
    let (work, spy) = counted_work(dir.path()).await;
    seed_board(&work, 4, dir.path()).await;
    work.board_head().await.expect("the board reads");
    let cols = hylla_work::DeclaredColumns::new(["todo"]).unwrap();
    let template = work
        .create_card(
            hylla_work::NewCard {
                key: "bad-template".into(),
                author: author("orchestrator"),
                title: "Template".into(),
                column: "todo".into(),
                body: "Its row is copied.".into(),
                to: Vec::new(),
            },
            &cols,
        )
        .await
        .unwrap();
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").unwrap());
    let mut row = work.storage().get_node(&scope, &template.id).await.unwrap();
    row.core.id = work.id_for(WorkNodeKind::Card, "bad-first").unwrap();
    row.core.content = Some("not valid work payload".into());
    row.version = hylla_model::SnapshotWindow::open(Snapshot::new(
        work.high_water().await.unwrap().value() + Snapshot::SCALE,
    ));
    work.storage()
        .apply(ChangeSet {
            scope,
            nodes: vec![row],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .unwrap();
    let at = work.high_water().await.unwrap();

    // What a plain whole read at this write costs.
    spy.take();
    spy.take_scans();
    work.head_at(at).await.expect("the plain read");
    let plain = (spy.take(), spy.take_scans());

    // The first read meets the row.
    assert!(matches!(
        work.board_head().await,
        Err(hylla_work::WorkError::Corrupt { .. })
    ));
    for round in 0..3 {
        spy.take();
        spy.take_scans();
        assert!(
            matches!(
                work.board_head().await,
                Err(hylla_work::WorkError::Corrupt { ref id, .. }) if id.as_str().ends_with("/bad-first")
            ),
            "round {round}: refused again, naming the row"
        );
        let refused = (spy.take(), spy.take_scans());
        assert_eq!(
            refused.1, 0,
            "round {round}: the refusal at the same write reads no whole graph: {refused:?}"
        );
        spy.take();
        spy.take_scans();
        work.head().await.expect("head reads it plain");
        let head = (spy.take(), spy.take_scans());
        // A build drains every card's history besides the view; the plain
        // read drains the view alone. The mark reads are point reads.
        assert!(
            head.0.1 <= plain.0.1 && head.1 <= plain.1,
            "round {round}: head() at the same write costs a plain read {plain:?}, not a build: {head:?}"
        );
    }
}

async fn work_on_file(dir: &std::path::Path) -> WorkGraph {
    WorkGraph::from_storage(Arc::new(
        SqliteStorage::open_local(dir.join("work.db"))
            .await
            .expect("work.db"),
    ))
    .await
    .expect("schema")
}

#[tokio::test(flavor = "multi_thread")]
async fn a_work_db_behind_the_held_mark_is_read_whole_again() {
    // The same store as it stood at an earlier write, as a copy put back
    // from before would read: every row it holds is the held store's own,
    // and only its mark is lower.
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(
        SqliteStorage::open_local(dir.path().join("work.db"))
            .await
            .unwrap(),
    );
    let seeding = WorkGraph::from_storage(store.clone()).await.unwrap();
    seed_board(&seeding, 3, dir.path()).await;
    let earlier = seeding.high_water().await.unwrap();
    let cols = hylla_work::DeclaredColumns::new(["todo", "doing", "done"]).unwrap();
    for n in 0..4 {
        seeding
            .create_card(
                hylla_work::NewCard {
                    key: format!("later-{n}"),
                    author: author("orchestrator"),
                    title: format!("Later {n}"),
                    column: "todo".into(),
                    body: "Made after the copy.".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .unwrap();
    }

    let swap = Arc::new(Swappable::new(store.clone()));
    let work = WorkGraph::from_storage(swap.clone()).await.unwrap();
    let settings = seeded_settings().await;
    assert_eq!(
        kanban_board(&work, &settings, None)
            .await
            .unwrap()
            .free_cards
            .len(),
        7
    );

    swap.mark_at(earlier);
    let copy = Arc::new(Swappable::new(store.clone()));
    copy.mark_at(earlier);
    let whole = WorkGraph::from_storage(copy).await.unwrap();
    let swapped = kanban_board(&work, &settings, None).await.unwrap();
    assert_eq!(
        swapped,
        kanban_board(&whole, &settings, None).await.unwrap(),
        "the board read is the store now in place"
    );
    assert_eq!(swapped.free_cards.len(), 3);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_store_ahead_of_the_held_mark_is_read_whole_again() {
    let held_dir = tempfile::tempdir().unwrap();
    let held = Arc::new(
        SqliteStorage::open_local(held_dir.path().join("work.db"))
            .await
            .unwrap(),
    );
    seed_board(
        &WorkGraph::from_storage(held.clone()).await.unwrap(),
        3,
        held_dir.path(),
    )
    .await;
    let other_dir = tempfile::tempdir().unwrap();
    let other = Arc::new(
        SqliteStorage::open_local(other_dir.path().join("work.db"))
            .await
            .unwrap(),
    );
    let other_work = WorkGraph::from_storage(other.clone()).await.unwrap();
    seed_board(&other_work, 12, other_dir.path()).await;

    let swap = Arc::new(Swappable::new(held.clone()));
    let work = WorkGraph::from_storage(swap.clone()).await.unwrap();
    let settings = seeded_settings().await;
    assert_eq!(
        kanban_board(&work, &settings, None)
            .await
            .unwrap()
            .free_cards
            .len(),
        3
    );
    swap.put(other.clone());
    assert_eq!(
        kanban_board(&work, &settings, None).await.unwrap(),
        kanban_board(&other_work, &settings, None).await.unwrap(),
        "another store's board, not the held one moved forward"
    );
}

/// A store whose file can be put back under a running graph, by another
/// store or by the same one as it stood at an earlier write.
struct Swappable {
    inner: std::sync::Mutex<Arc<dyn Storage>>,
    mark: std::sync::Mutex<Option<Snapshot>>,
}

impl Swappable {
    fn new(store: Arc<SqliteStorage>) -> Self {
        Self {
            inner: std::sync::Mutex::new(store),
            mark: std::sync::Mutex::new(None),
        }
    }

    fn put(&self, store: Arc<SqliteStorage>) {
        *self.inner.lock().unwrap() = store;
    }

    /// From now on the latest write is `at`: a reader pins its reads there,
    /// and sees the store as it stood then.
    fn mark_at(&self, at: Snapshot) {
        *self.mark.lock().unwrap() = Some(at);
    }

    fn now(&self) -> Arc<dyn Storage> {
        self.inner.lock().unwrap().clone()
    }

    /// A read of whichever store is in place when it starts, drained before
    /// it is handed on, so the stream holds no borrow of a store put away.
    fn drained<T: Send + 'static>(
        &self,
        read: impl FnOnce(&dyn Storage) -> BoxStream<'_, Result<T, StorageError>> + Send + 'static,
    ) -> BoxStream<'static, Result<T, StorageError>> {
        use futures::StreamExt;
        let store = self.now();
        futures::stream::once(async move { read(store.as_ref()).collect::<Vec<_>>().await })
            .flat_map(futures::stream::iter)
            .boxed()
    }
}

#[async_trait]
impl Storage for Swappable {
    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.now().ensure_schema().await
    }
    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError> {
        self.now().upsert_artifact(r, m).await
    }
    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
        self.now().get_artifact(r).await
    }
    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
        self.now().delete_artifact(r).await
    }
    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
        self.now().list_artifacts().await
    }
    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError> {
        self.now().record_snapshot_version(r, mapping).await
    }
    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError> {
        self.now().snapshot_versions(r).await
    }
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.now().apply(cs).await
    }
    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.now().apply_cas(cs, expect).await
    }
    async fn advance_working(
        &self,
        req: WorkingAdvance,
    ) -> Result<WorkingAdvanceReport, StorageError> {
        self.now().advance_working(req).await
    }
    async fn advance_working_set(
        &self,
        ops: Vec<WorkingSetOp>,
    ) -> Result<Vec<WorkingAdvanceReport>, StorageError> {
        self.now().advance_working_set(ops).await
    }
    async fn max_working_seq_in_band(
        &self,
        scope: &Scope,
        id: &NodeId,
        band: i64,
    ) -> Result<Option<i64>, StorageError> {
        self.now().max_working_seq_in_band(scope, id, band).await
    }
    async fn promote_working(&self, req: PromoteWorking) -> Result<PromoteReport, StorageError> {
        self.now().promote_working(req).await
    }
    async fn reconcile_working_band(
        &self,
        r: &ArtifactRef,
        head_band: i64,
    ) -> Result<ReconcileReport, StorageError> {
        self.now().reconcile_working_band(r, head_band).await
    }
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.now().get_node(scope, id).await
    }
    async fn get_node_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Node, StorageError> {
        self.now().get_node_at(scope, id, at).await
    }
    async fn get_node_pairs(
        &self,
        scope: &Scope,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        self.now().get_node_pairs(scope, pairs).await
    }
    fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.drained(move |store| store.work_pending_request_ids(scope, at))
    }
    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        let (scope, ids) = (scope.clone(), ids.to_vec());
        self.drained(move |store| store.nodes_by_ids_at(&scope, &ids, at))
    }
    fn edges_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        let (scope, ids, kinds) = (scope.clone(), ids.to_vec(), kinds.to_vec());
        self.drained(move |store| store.edges_by_ids_at(&scope, &ids, incoming, &kinds, at))
    }
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.drained(move |store| store.nodes(q))
    }
    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError> {
        self.now().nodes_page(q, limit, after).await
    }
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.drained(move |store| store.edges(q))
    }
    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError> {
        self.now().edges_page(q, limit, after).await
    }
    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
        self.now().dep_drift(r).await
    }
    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.now().graph_head(scope).await
    }
    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        let mark = *self.mark.lock().unwrap();
        let stored = self.now().high_water(scope).await?;
        Ok(mark.map_or(stored, |mark| mark.min(stored)))
    }
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.now().search(q).await
    }
    fn vector(&self) -> Option<&dyn VectorIndex> {
        None
    }
}
