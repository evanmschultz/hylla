//! Racing links of ONE card version to DIFFERENT branches: exactly one lands,
//! and the losers leave no row behind. Counted by reading branch NODES back out
//! of the database — an orphan mint has no edge, so counting the winner's edges
//! would report a clean board over a leaking one.
//!
//! Also every guarded work write built from a stale head: it lands above what
//! the head has recorded since, never in a past a read may have pinned.

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::TryStreamExt;
use futures::stream::BoxStream;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, SnapshotVersion, Storage, StorageError, VectorIndex,
};
use hylla_work::{
    Author, DeclaredColumns, DraftTarget, DraftText, NewCard, WorkEdge, WorkEdgeKind, WorkError,
    WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};
use tokio::sync::Barrier;

/// Fresh card per round: a linked card refuses a second branch, so the race can
/// only be re-run on a card that is not yet on one.
const ROUNDS: usize = 8;

/// Linkers per round, alternating between the two handles; more than two so
/// several pre-write reads land before any write.
const LINKERS: usize = 8;

async fn open(path: &Utf8PathBuf) -> Arc<WorkGraph> {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    Arc::new(
        WorkGraph::open_at(path, &cascade)
            .await
            .expect("open work graph"),
    )
}

fn orch() -> Author {
    Author::new("orchestrator").expect("author")
}

/// `LINKERS` links of `card` at once, linker `i` through `handles[i % 2]` to a
/// branch only it asks for.
async fn race(
    handles: &[Arc<WorkGraph>; 2],
    card: &WorkNode,
    round: usize,
) -> Vec<(String, Result<WorkNode, WorkError>)> {
    let barrier = Arc::new(Barrier::new(LINKERS));
    let mut tasks = Vec::new();
    for i in 0..LINKERS {
        let work = Arc::clone(&handles[i % handles.len()]);
        let barrier = Arc::clone(&barrier);
        let card = card.clone();
        tasks.push(tokio::spawn(async move {
            let branch = format!("work/round-{round}-linker-{i}");
            barrier.wait().await;
            let linked = work.link_branch(&card, orch(), branch.clone()).await;
            (branch, linked)
        }));
    }
    let mut out = Vec::new();
    for task in tasks {
        out.push(task.await.expect("linker task"));
    }
    out
}

/// The other direction: many cards, one branch none of them has minted yet.
/// Every link must land, and they must share ONE branch node rather than each
/// carrying its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cards_racing_onto_one_new_branch_all_land_on_one_node() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let handles = [open(&path).await, open(&path).await];
    let columns = DeclaredColumns::new(["todo"]).expect("declared columns");

    let mut cards = Vec::new();
    for i in 0..LINKERS {
        cards.push(
            handles[0]
                .create_card(
                    NewCard {
                        key: format!("shared-{i}"),
                        author: orch(),
                        title: "shared branch".to_owned(),
                        column: "todo".to_owned(),
                        body: "many cards, one branch".to_owned(),
                        to: Vec::new(),
                    },
                    &columns,
                )
                .await
                .expect("create card"),
        );
    }

    let barrier = Arc::new(Barrier::new(LINKERS));
    let mut tasks = Vec::new();
    for (i, card) in cards.iter().enumerate() {
        let work = Arc::clone(&handles[i % handles.len()]);
        let barrier = Arc::clone(&barrier);
        let card = card.clone();
        tasks.push(tokio::spawn(async move {
            barrier.wait().await;
            work.link_branch(&card, orch(), "work/shared").await
        }));
    }
    for task in tasks {
        task.await.expect("linker task").expect("every link lands");
    }

    let branch_id = handles[1]
        .id_for(WorkNodeKind::Branch, "work%2Fshared")
        .expect("branch id");
    let branches = handles[1]
        .nodes_of(WorkNodeKind::Branch)
        .await
        .expect("branch nodes");
    assert_eq!(branches.len(), 1, "one branch node, not one per card");
    assert_eq!(branches[0].id, branch_id);
    assert_eq!(branches[0].body, "work/shared");
    for card in &cards {
        assert_eq!(
            handles[0].edges_from(&card.id).await.expect("edges"),
            vec![WorkEdge {
                from: card.id.clone(),
                kind: WorkEdgeKind::OnBranch,
                to: branch_id.clone(),
            }]
        );
    }
    let history = handles[0]
        .history(&branch_id)
        .await
        .expect("branch history");
    // A mint landing above a rival's already-committed branch row closes and
    // reopens it, so the node may carry residual versions — at most one per
    // racer. The LAST re-mint holds the open window; every earlier one is
    // closed where the next opens. A version that diverged in id, kind or
    // branch, or a gap between two windows, would be a real loss.
    assert_eq!(
        history.iter().filter(|v| v.window.is_open()).count(),
        1,
        "one open window"
    );
    assert!(
        history.last().expect("a minted branch").window.is_open(),
        "the last re-mint holds the open window, not the first"
    );
    assert!(
        history.len() <= LINKERS,
        "at most one residual version per racer, got {}",
        history.len()
    );
    for pair in history.windows(2) {
        assert_eq!(
            pair[0].window.version_end,
            Some(pair[1].window.version_start),
            "a reopened branch row must close where the next opens"
        );
        assert_ne!(
            pair[0].node.uuid, pair[1].node.uuid,
            "each version owes its own uuid"
        );
    }
    for version in &history {
        assert_eq!(version.node.id, branch_id);
        assert_eq!(version.node.kind, WorkNodeKind::Branch);
        assert_eq!(
            version.node.body, "work/shared",
            "a re-mint carries the same branch, never a rival's"
        );
    }
}

/// The residual above is confined to the race. A link that can SEE the branch
/// row carries no mint, so it adds no version — without that the reopen would be
/// every link's cost rather than a racer's.
#[tokio::test]
async fn linking_a_branch_that_already_exists_adds_no_version() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let work = open(&path).await;
    let columns = DeclaredColumns::new(["todo"]).expect("declared columns");

    for i in 0..LINKERS {
        let card = work
            .create_card(
                NewCard {
                    key: format!("settled-{i}"),
                    author: orch(),
                    title: "settled branch".to_owned(),
                    column: "todo".to_owned(),
                    body: "one at a time".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("create card");
        work.link_branch(&card, orch(), "work/settled")
            .await
            .expect("link lands");
    }

    let branch_id = work
        .id_for(WorkNodeKind::Branch, "work%2Fsettled")
        .expect("branch id");
    let history = work.history(&branch_id).await.expect("branch history");
    assert_eq!(
        history.len(),
        1,
        "only the first link may mint; later ones add no version"
    );
}

/// Answers ONE branch probe absent, and optionally ONE head read from an older
/// snapshot, so a mint is built against a world the write then meets changed.
/// Those are the states `link_branch`'s graft and its retry can be reached from,
/// and the race reaches them by chance.
struct StaleOnce {
    inner: Arc<dyn Storage>,
    /// The id whose next HEAD read answers absent.
    hidden: Mutex<Option<NodeId>>,
    /// The high-water mark the next read replays instead of the real one.
    head: Mutex<Option<Snapshot>>,
    /// Guarded writes attempted and refused since arming — the retry's witness.
    writes: Mutex<(usize, usize)>,
}

impl StaleOnce {
    fn new(inner: Arc<dyn Storage>) -> Self {
        Self {
            inner,
            hidden: Mutex::new(None),
            head: Mutex::new(None),
            writes: Mutex::new((0, 0)),
        }
    }

    /// Hide `branch` from the next probe; with `head`, answer the next head read
    /// from it too.
    fn arm(&self, branch: NodeId, head: Option<Snapshot>) {
        *self.hidden.lock().expect("hidden") = Some(branch);
        *self.head.lock().expect("head") = head;
        *self.writes.lock().expect("writes") = (0, 0);
    }

    /// `(attempted, refused)` guarded writes since arming.
    fn writes(&self) -> (usize, usize) {
        *self.writes.lock().expect("writes")
    }
}

#[async_trait]
impl Storage for StaleOnce {
    fn graph_role(&self) -> hylla_model::GraphRole {
        self.inner.graph_role()
    }

    async fn ensure_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_schema().await
    }

    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_work_receipt_schema().await
    }

    async fn work_receipt_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkReceiptProjectionState, StorageError> {
        self.inner.work_receipt_projection_state(scope).await
    }

    async fn work_addressed_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<hylla_storage::WorkReceiptProjectionState, StorageError> {
        self.inner.work_addressed_projection_state(scope).await
    }

    async fn publish_work_receipt_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkReceiptRoute],
    ) -> Result<bool, StorageError> {
        self.inner
            .publish_work_receipt_routes(scope, generation, routes)
            .await
    }

    async fn publish_work_addressed_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<bool, StorageError> {
        self.inner
            .publish_work_addressed_routes(scope, generation, routes)
            .await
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

    async fn apply_work_edit(
        &self,
        cs: ChangeSet<hylla_model::WorkEditPosition>,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_work_edit(cs).await
    }

    async fn apply_work_edit_forward(
        &self,
        cs: ChangeSet<hylla_model::WorkEditPosition>,
        expect: CasExpectation,
        receipts: Option<&[hylla_storage::WorkReceiptRoute]>,
        addressed: Option<&[hylla_storage::WorkAddressedRoute]>,
    ) -> Result<ApplyReport, StorageError> {
        let landed = self
            .inner
            .apply_work_edit_forward(cs, expect, receipts, addressed)
            .await;
        let mut writes = self.writes.lock().expect("writes");
        writes.0 += 1;
        if landed.is_err() {
            writes.1 += 1;
        }
        landed
    }

    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        let landed = self.inner.apply_cas(cs, expect).await;
        let mut writes = self.writes.lock().expect("writes");
        writes.0 += 1;
        if landed.is_err() {
            writes.1 += 1;
        }
        landed
    }

    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        let landed = self.inner.apply_cas_forward(cs, expect).await;
        let mut writes = self.writes.lock().expect("writes");
        writes.0 += 1;
        if landed.is_err() {
            writes.1 += 1;
        }
        landed
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        let hide = {
            let mut hidden = self.hidden.lock().expect("hidden");
            hidden.as_ref() == Some(id) && hidden.take().is_some()
        };
        if hide {
            return Err(StorageError::NodeNotFound {
                scope: scope.clone(),
                id: id.clone(),
            });
        }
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

    async fn work_recipient_removals(
        &self,
        scope: &Scope,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<Vec<String>>, StorageError> {
        self.inner.work_recipient_removals(scope, card, at).await
    }

    async fn work_card_facts_of(
        &self,
        scope: &Scope,
        cards: &hylla_storage::WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, StorageError> {
        self.inner.work_card_facts_of(scope, cards, at).await
    }

    fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_pending_request_ids(scope, at)
    }

    fn nodes_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes_by_ids_at(scope, ids, at)
    }

    fn node_versions_by_ids_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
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
        self.inner.edges_by_ids_at(scope, ids, incoming, kinds, at)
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

    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
        self.inner.search(q).await
    }

    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError> {
        self.inner.graph_head(scope).await
    }

    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        let stale = self.head.lock().expect("head").take();
        match stale {
            Some(head) => Ok(head),
            None => self.inner.high_water(scope).await,
        }
    }

    fn vector(&self) -> Option<&dyn VectorIndex> {
        self.inner.vector()
    }
}

/// A work graph over [`StaleOnce`] with one card per key.
async fn staged(path: &Utf8PathBuf, keys: &[&str]) -> (Arc<StaleOnce>, WorkGraph, Vec<WorkNode>) {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    let sqlite = hylla_work::open_sqlite_at(path, &cascade)
        .await
        .expect("open work storage");
    // The wrapped store waits on a lock as declared, so the graph over it
    // rebuilds a refused landing for the same declared wait.
    let policy = sqlite.write_contention();
    let inner: Arc<dyn Storage> = Arc::new(sqlite);
    let stale = Arc::new(StaleOnce::new(inner));
    let work = WorkGraph::from_storage(Arc::clone(&stale) as Arc<dyn Storage>)
        .await
        .expect("work graph")
        .with_lock_policy(policy);
    let columns = DeclaredColumns::new(["todo"]).expect("declared columns");
    let mut cards = Vec::new();
    for key in keys {
        cards.push(
            work.create_card(
                NewCard {
                    key: (*key).to_owned(),
                    author: orch(),
                    title: "forced collision".to_owned(),
                    column: "todo".to_owned(),
                    body: "one branch, one stale reader".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("create card"),
        );
    }
    (stale, work, cards)
}

#[tokio::test]
async fn fresh_stale_wrapper_initializes_and_preserves_work_projections() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let (stale, work, _) = staged(&path, &[]).await;
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("work scope"));

    assert!(
        stale
            .work_receipt_projection_state(&scope)
            .await
            .expect("receipt projection through wrapper")
            .ready
    );
    assert!(
        stale
            .work_addressed_projection_state(&scope)
            .await
            .expect("addressed projection through wrapper")
            .ready
    );
    assert_eq!(
        stale.writes(),
        (0, 0),
        "initialization is not a guarded write"
    );

    let columns = DeclaredColumns::new(["todo"]).expect("declared columns");
    let card = work
        .create_card(
            NewCard {
                key: "fresh-wrapper".to_owned(),
                author: orch(),
                title: "Fresh wrapper".to_owned(),
                column: "todo".to_owned(),
                body: "A real addressed card".to_owned(),
                to: vec!["builder".to_owned()],
            },
            &columns,
        )
        .await
        .expect("create card through fresh wrapper");
    assert_eq!(
        stale
            .get_node(&scope, &card.id)
            .await
            .expect("stored card")
            .core
            .id,
        card.id
    );
    assert!(
        stale
            .work_receipt_projection_state(&scope)
            .await
            .expect("receipt projection after card write")
            .ready
    );
    assert!(
        stale
            .work_addressed_projection_state(&scope)
            .await
            .expect("addressed projection after card write")
            .ready
    );
    assert_eq!(stale.writes(), (1, 0), "only the card is a guarded write");
}

/// The victim built its mint against a head read before two rival writes, so it
/// aims BELOW the branch row a rival committed. The write transaction refuses
/// that landing, and the retry lands one band above everything recorded, where
/// the mint closes and reopens the rival's row intact — never in the past.
#[tokio::test]
async fn a_mint_aimed_below_a_committed_rival_is_refused_and_lands_above_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let (stale, work, cards) = staged(&path, &["rival", "victim", "spacer"]).await;

    // The victim's head, read before the two writes that carry the branch row
    // above it — the race's loser holds exactly this.
    let scope = Storage::get_node(
        &*stale,
        &Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("work scope")),
        &cards[1].id,
    )
    .await
    .expect("the victim's row")
    .core
    .scope;
    let stale_head = Storage::high_water(&*stale, &scope)
        .await
        .expect("read the head");
    work.link_branch(&cards[2], orch(), "work/spacer")
        .await
        .expect("the spacer's link lands");
    work.link_branch(&cards[0], orch(), "work/forced")
        .await
        .expect("the rival's link lands");
    let branch_id = work
        .id_for(WorkNodeKind::Branch, "work%2Fforced")
        .expect("branch id");

    let recorded = Storage::high_water(&*stale, &scope)
        .await
        .expect("read the head");
    stale.arm(branch_id.clone(), Some(stale_head));
    let linked = work
        .link_branch(&cards[1], orch(), "work/forced")
        .await
        .expect("the retry carries the link");

    assert_eq!(
        stale.writes(),
        (2, 1),
        "one guarded write refused, then the retry"
    );
    assert_eq!(linked.branch.as_deref(), Some("work/forced"));
    assert_eq!(
        work.edges_from(&cards[1].id).await.expect("edges"),
        vec![WorkEdge {
            from: cards[1].id.clone(),
            kind: WorkEdgeKind::OnBranch,
            to: branch_id.clone(),
        }]
    );
    let history = work.history(&branch_id).await.expect("branch history");
    assert_eq!(history.len(), 2, "the re-mint is a second version");
    assert_eq!(
        history[0].window.version_end,
        Some(history[1].window.version_start),
        "the two windows meet"
    );
    assert!(
        history[1].window.version_start > recorded,
        "the retry lands above everything recorded, not at the stale aim"
    );
    assert!(history[1].window.is_open());
}

/// A delete aimed from a head read before two rival creates would close the
/// card BELOW them, so a read pinned at the second create would see the card
/// open, then closed. The write transaction refuses that landing and the retry
/// closes it above everything recorded.
#[tokio::test]
async fn a_delete_aimed_below_rival_writes_closes_above_them() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let (stale, work, cards) = staged(&path, &["doomed"]).await;
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("work scope"));
    let columns = DeclaredColumns::new(["todo"]).expect("declared columns");
    // A card with no draft yet gets an empty one written before the delete,
    // so the guarded write armed below would be that one, not the delete's.
    let mut limits_cascade = Cascade::new();
    limits_cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    work.draft_save(
        &DraftTarget::Comment {
            card: cards[0].id.clone(),
        },
        DraftText::default(),
        None,
        &WorkLimits::resolve(&limits_cascade).expect("limits"),
    )
    .await
    .expect("a draft on the card");

    let stale_head = Storage::high_water(&*stale, &scope)
        .await
        .expect("read the head");
    for key in ["rival-x", "rival-y"] {
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author: orch(),
                title: key.to_owned(),
                column: "todo".to_owned(),
                body: "a rival write".to_owned(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("rival create");
    }
    let recorded = Storage::high_water(&*stale, &scope)
        .await
        .expect("read the head");
    assert!(recorded > stale_head, "the rivals moved the head");

    let unknown = work
        .id_for(WorkNodeKind::Branch, "never-probed")
        .expect("id");
    stale.arm(unknown, Some(stale_head));
    let deleted = work.delete_card(&cards[0]).await.expect("delete lands");

    assert!(
        deleted.closed_at > recorded,
        "closed at {:?}, at or below the recorded {recorded:?}",
        deleted.closed_at
    );
    assert_eq!(
        stale.writes(),
        (2, 1),
        "one guarded write refused, then the retry"
    );
    // Read from the store: the work graph's own history reads HEAD first, and
    // the card is no longer there.
    let rows: Vec<Node> = Storage::nodes(
        &*stale,
        NodeQuery {
            scope: Some(scope),
            snapshot: Some(hylla_model::SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
            ..NodeQuery::default()
        },
    )
    .try_filter(|node| std::future::ready(node.core.id == cards[0].id))
    .try_collect()
    .await
    .expect("card rows");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        rows[0].version.version_end,
        Some(deleted.closed_at),
        "the report names where the card actually closed"
    );
}

/// A create aimed from a stale head lands above everything recorded too: two
/// creates at one snapshot would change what a read pinned there sees.
#[tokio::test]
async fn a_create_aimed_below_a_rival_write_lands_above_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let (stale, work, _) = staged(&path, &["rival"]).await;
    let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("work scope"));
    let columns = DeclaredColumns::new(["todo", "doing"]).expect("declared columns");

    let stale_head = Storage::high_water(&*stale, &scope)
        .await
        .expect("read the head");
    let rival = work
        .create_card(
            NewCard {
                key: "rival-late".to_owned(),
                author: orch(),
                title: "rival".to_owned(),
                column: "todo".to_owned(),
                body: "lands first".to_owned(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("rival create");
    let rival_at = work.history(&rival.id).await.expect("rival history")[0]
        .window
        .version_start;
    assert!(rival_at > stale_head, "the rival moved the head");

    let unknown = work
        .id_for(WorkNodeKind::Branch, "never-probed")
        .expect("id");
    stale.arm(unknown, Some(stale_head));
    let created = work
        .create_card(
            NewCard {
                key: "late".to_owned(),
                author: orch(),
                title: "late".to_owned(),
                // Another column than the rival's, so nothing this write
                // advances was read at the rival's snapshot.
                column: "doing".to_owned(),
                body: "aimed at the rival's snapshot".to_owned(),
                to: Vec::new(),
            },
            &columns,
        )
        .await
        .expect("create lands");

    let created_at = work.history(&created.id).await.expect("history")[0]
        .window
        .version_start;
    assert!(
        created_at > rival_at,
        "created at {created_at:?}, not above the rival's {rival_at:?}"
    );
    assert_eq!(
        stale.writes(),
        (2, 1),
        "one guarded write refused, then the retry"
    );
}

/// The residual the race leaves only sometimes, forced: a stale probe with a
/// current head mints ABOVE the rival's row, closing and reopening it. The
/// reopened version carries the same id, kind and branch and its own uuid, and
/// the two windows meet.
#[tokio::test]
async fn a_mint_landing_above_a_rivals_row_reopens_it_intact() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let (stale, work, cards) = staged(&path, &["rival", "victim"]).await;

    work.link_branch(&cards[0], orch(), "work/forced")
        .await
        .expect("the rival's link lands");
    let branch_id = work
        .id_for(WorkNodeKind::Branch, "work%2Fforced")
        .expect("branch id");

    stale.arm(branch_id.clone(), None);
    work.link_branch(&cards[1], orch(), "work/forced")
        .await
        .expect("the graft lands");

    assert_eq!(stale.writes(), (1, 0), "the graft needs no retry");
    let history = work.history(&branch_id).await.expect("branch history");
    assert_eq!(history.len(), 2, "the re-mint is a second version");
    assert!(!history[0].window.is_open());
    assert!(history[1].window.is_open());
    assert_eq!(
        history[0].window.version_end,
        Some(history[1].window.version_start)
    );
    assert_ne!(
        history[0].node.uuid, history[1].node.uuid,
        "each version owes its own uuid"
    );
    for version in &history {
        assert_eq!(version.node.id, branch_id);
        assert_eq!(version.node.kind, WorkNodeKind::Branch);
        assert_eq!(version.node.body, "work/forced");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn racing_links_leave_exactly_one_branch_node_per_card() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path");
    let handles = [open(&path).await, open(&path).await];
    let columns = DeclaredColumns::new(["todo"]).expect("declared columns");

    for round in 0..ROUNDS {
        let card = handles[0]
            .create_card(
                NewCard {
                    key: format!("race-{round}"),
                    author: orch(),
                    title: "contested".to_owned(),
                    column: "todo".to_owned(),
                    body: "one branch, many askers".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("create card");

        let mut winners = Vec::new();
        for (branch, linked) in race(&handles, &card, round).await {
            match linked {
                Ok(node) => winners.push((branch, node)),
                Err(WorkError::Drift { id, expected, .. }) => {
                    assert_eq!(id, card.id, "drift names the contested card");
                    assert_eq!(expected, card.uuid, "drift names the stale version");
                }
                Err(other) => panic!("round {round}: loser must get Drift, got {other:?}"),
            }
        }
        assert_eq!(
            winners.len(),
            1,
            "round {round}: exactly one link may land, got {winners:?}"
        );
        let (branch, winner) = winners.pop().expect("one winner");
        assert_eq!(winner.branch.as_deref(), Some(branch.as_str()));

        let branch_id = handles[1]
            .id_for(WorkNodeKind::Branch, &branch.replace('/', "%2F"))
            .expect("branch id");
        assert_eq!(
            handles[1].edges_from(&card.id).await.expect("edges"),
            vec![WorkEdge {
                from: card.id.clone(),
                kind: WorkEdgeKind::OnBranch,
                to: branch_id.clone(),
            }]
        );

        let branches = handles[1]
            .nodes_of(WorkNodeKind::Branch)
            .await
            .expect("branch nodes");
        let ids: Vec<&str> = branches.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(
            branches.len(),
            round + 1,
            "round {round}: a losing link must mint nothing; rows read back: {ids:?}"
        );
        assert!(
            branches.iter().any(|n| n.id == branch_id),
            "round {round}: the winner's branch is the one that survived"
        );
    }
}
