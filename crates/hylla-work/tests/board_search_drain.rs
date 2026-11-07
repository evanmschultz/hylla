//! What one keyword board search reads from the index, and when it stops, on a
//! board the size of the live one: the whole match in one statement, card text
//! only, never a page asked twice, and never long past its declared budget.
//!
//! Each case states why it fails without the behaviour, so a green run here is
//! never the absence of a check.

#[path = "support/big_board.rs"]
mod big_board;

use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use camino::Utf8PathBuf;
use futures::stream::BoxStream;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, Node, NodeId,
    NodeQuery, Page, Scope, SearchHit, SearchQuery, Snapshot,
};
use hylla_settings::SettingsDb;
use hylla_storage::{
    ArtifactMeta, CasExpectation, GraphHead, SnapshotVersion, Storage, StorageError, VectorIndex,
    WorkAddressedRoute, WorkCardFacts, WorkCardSelection, WorkReceiptProjectionState,
    WorkReceiptRoute,
};
use hylla_work::{
    Author, BoardQuery, BoardSearch, BoardSearchRefusal, BoardSearchRequest, DeclaredColumns,
    NewCard, SearchMode, WorkError, WorkGraph, WorkNodeKind, search_board_as_declared,
};

/// Keyword index pages a search may ask for before the stalling store gives
/// up on it: far past one, so a drain that asks again is caught, and finite,
/// so the failing run ends instead of hanging.
const STALL_ASKS: usize = 100;

/// Every storage call passed through to `inner`, with the keyword index reads
/// counted; when `stall`, every index read answers an empty page that says
/// more rows follow.
struct Counted {
    inner: Arc<dyn Storage>,
    searches: AtomicUsize,
    stall: bool,
}

impl Counted {
    fn searches(&self) -> usize {
        self.searches.load(Ordering::SeqCst)
    }
}

/// A second handle on the file at `path`, through [`Counted`].
async fn counted(path: &Utf8PathBuf, stall: bool) -> (Arc<Counted>, WorkGraph) {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    let sqlite = hylla_work::open_sqlite_at(path, &cascade)
        .await
        .expect("open work storage");
    let counted = Arc::new(Counted {
        inner: Arc::new(sqlite),
        searches: AtomicUsize::new(0),
        stall,
    });
    let work = WorkGraph::from_storage(Arc::clone(&counted) as Arc<dyn Storage>)
        .await
        .expect("work graph over the counting store");
    (counted, work)
}

fn keyword(text: &str) -> BoardSearch {
    BoardSearch {
        query: Some(BoardQuery::Keyword(text.to_owned())),
        ..BoardSearch::default()
    }
}

/// Rows at the board's latest write whose kind holds card text.
async fn card_text_rows(work: &WorkGraph) -> usize {
    let head = work.head().await.expect("head");
    [
        WorkNodeKind::Card,
        WorkNodeKind::Comment,
        WorkNodeKind::Question,
        WorkNodeKind::Answer,
        WorkNodeKind::Outcome,
        WorkNodeKind::Attachment,
    ]
    .into_iter()
    .map(|kind| head.ids_of(kind).len())
    .sum()
}

/// "ordinary" is in every comment, question and answer: about 27,000 hits.
/// Red while the drain pages 4,096 rows at a time: it asks the index about
/// seven times, each re-running the whole match.
#[tokio::test]
async fn a_common_word_drains_its_whole_match_in_one_index_read() {
    let board = big_board::settled_board().await;
    let (store, work) = counted(&board.path, false).await;

    let page = work
        .search_board(&keyword("ordinary"), None)
        .await
        .expect("keyword search");

    assert!(
        page.report.keyword_hits_read > 4_096,
        "the match must be wider than one old page to tell one read from many: {} hits",
        page.report.keyword_hits_read
    );
    assert!(page.matched > 0, "the word is on cards");
    assert_eq!(
        store.searches(),
        1,
        "the whole match must come from one index read"
    );
}

/// An index page with a cursor and no rows promises more and gives nothing.
/// Red while the drain follows that cursor: it asks again until the store
/// refuses, `STALL_ASKS` times.
#[tokio::test]
async fn an_index_page_with_a_cursor_and_no_rows_ends_the_search_loudly() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    let writer = WorkGraph::open_at(&path, &cascade).await.expect("open");
    writer
        .create_card(
            NewCard {
                key: "stalled".to_owned(),
                author: Author::new("person").expect("author"),
                title: "plover".to_owned(),
                column: "backlog".to_owned(),
                body: "a card the index is asked about".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(["backlog"]).expect("columns"),
        )
        .await
        .expect("card");
    let (store, work) = counted(&path, true).await;

    let error = work
        .search_board(&keyword("plover"), None)
        .await
        .expect_err("an empty page that says more follow must fail the search");

    assert_eq!(
        store.searches(),
        1,
        "the drain must not ask again from a cursor that gave nothing"
    );
    assert!(
        matches!(error, WorkError::KeywordPageStalled { ref query, .. } if query.contains("plover")),
        "the stalled page is typed and names the query: {error:?}"
    );
}

/// A keyword search request for `text`, as the finder sends it.
fn keyword_request(text: &str) -> BoardSearchRequest {
    BoardSearchRequest {
        query: Some(text.to_owned()),
        mode: Some(SearchMode::Keyword),
        ..BoardSearchRequest::default()
    }
}

/// The default board search setting with `budget_ms` as its deadline.
async fn budget_settings(budget_ms: u64) -> SettingsDb {
    let db = SettingsDb::open_in_memory().await.expect("settings");
    db.seed_default_board_search().await.expect("seed");
    let mut declared = db
        .board_search()
        .await
        .expect("read setting")
        .expect("seeded setting");
    declared.search_deadline_ms = Some(budget_ms);
    db.board_search_set(&declared)
        .await
        .expect("declare budget");
    db
}

/// How long a keyword search for `text` takes with a budget it never meets.
/// The first run warms the file's pages, as a person's second search is.
async fn uncut_search(work: &WorkGraph, text: &str) -> Duration {
    let roomy = budget_settings(600_000).await;
    search_board_as_declared(work, Some(&roomy), None, keyword_request(text))
        .await
        .expect("warm search");
    let started = Instant::now();
    search_board_as_declared(work, Some(&roomy), None, keyword_request(text))
        .await
        .expect("search within a roomy budget");
    started.elapsed()
}

/// A keyword search for `text` under `budget`: it must be refused for its
/// deadline, and stop within `slack` of the budget.
async fn assert_cut_near_budget(work: &WorkGraph, text: &str, budget: Duration, slack: Duration) {
    let budget_ms = u64::try_from(budget.as_millis()).expect("budget in range");
    let tight = budget_settings(budget_ms).await;

    let started = Instant::now();
    let refused = search_board_as_declared(work, Some(&tight), None, keyword_request(text)).await;
    let elapsed = started.elapsed();
    eprintln!("{text:?} budget {budget_ms}ms: cut search {elapsed:?}, slack {slack:?}");

    let error = refused.expect_err("a budget inside the search must refuse it");
    assert!(
        matches!(
            &error,
            BoardSearchRefusal::Work(e) if matches!(**e, WorkError::SearchDeadlineExceeded { .. })
        ),
        "{error:?}"
    );
    assert!(
        elapsed < budget * 2,
        "the search must stop within twice its budget: budget {budget:?}, elapsed {elapsed:?}"
    );
    assert!(
        elapsed.saturating_sub(budget) < slack,
        "the search must stop near its budget, not after its passes: budget {budget:?}, elapsed {elapsed:?}, slack {slack:?}"
    );
}

/// The declared budget cuts a search that reads the whole board head near its
/// end, not after the board-wide passes finish. "ordinary" ends in a letter,
/// so it is a word still being typed: it stands for every board word it
/// begins, and the search reads the whole head first (`compact_query`), which
/// `work.head()` times alone. The budget is set past that read, inside the
/// passes over the head that follow it, because only there does the timer
/// around the search have no await to cut. Red while those passes never look
/// at the clock: the search runs them to the end, overrunning by most of their
/// length.
#[tokio::test]
async fn a_declared_budget_stops_a_keyword_search_near_its_end() {
    let board = big_board::settled_board().await;
    let work = &board.work;
    let text = "ordinary";

    let whole = uncut_search(work, text).await;
    let started = Instant::now();
    // The head stays alive past the timing: freeing it is not search work, and
    // the cut search pays that free after its deadline, outside the budget. The
    // user still pays it (card flake-search-budget-test-under-load-2026-11-06);
    // W1b removes the whole-head read from typed searches.
    let head = work.head().await.expect("board read");
    let read = started.elapsed();
    drop(head);

    let passes = whole.saturating_sub(read);
    eprintln!("whole-head search: whole {whole:?}, board read {read:?}, passes {passes:?}");
    assert!(
        passes >= Duration::from_millis(80),
        "this board must hold board-wide passes long enough to cut: whole {whole:?}, board read {read:?}"
    );
    assert_cut_near_budget(work, text, read + passes / 8, passes / 4).await;
}

/// Past this many keyword hits a whole-word search is handed to the whole
/// board read (the search's own bound, private to it).
const WHOLE_READ_FROM_HITS: usize = 1_024;

/// The declared budget cuts a search that never reads the whole head near its
/// end too. "question " is a whole word with no filter on Waiting, on every
/// question: few enough hits that the search stays compact, on about 200
/// cards with the busiest card among them. So it reads every card's compact
/// facts, the keyword hits, the edges from each hit to its card, and the hit
/// cards' threads, then ranks them (`compact_query`, `stage_compact`). No
/// single read stands before its passes, so the budget is set halfway through
/// the whole search: an uncut search would run half its length past it, and
/// stopping within a quarter proves it was cut. Red while the stage holding
/// that halfway point runs to its end without looking at the clock, when that
/// stage is longer than a quarter of the search.
#[tokio::test]
async fn a_declared_budget_stops_a_whole_word_keyword_search_near_its_end() {
    let board = big_board::settled_board().await;
    let work = &board.work;
    let text = "question ";

    // Control: the search stays compact, or this case is the whole-head one above.
    let page = work
        .search_board(&keyword(text), None)
        .await
        .expect("keyword search");
    let head_rows = work.head().await.expect("board read").rows_read();
    assert!(
        page.report.keyword_hits_read <= WHOLE_READ_FROM_HITS,
        "the hits must stay under the hand-over bound: {:?}",
        page.report
    );
    assert!(
        page.matched > 1 && page.report.board_rows_read < head_rows,
        "the search must take the compact read: {:?}, the head reads {head_rows}",
        page.report
    );

    let whole = uncut_search(work, text).await;
    eprintln!("compact search: whole {whole:?}");
    assert!(
        whole >= Duration::from_millis(80),
        "this board must hold a whole-word search long enough to cut: whole {whole:?}"
    );
    assert_cut_near_budget(work, text, whole / 2, whole / 4).await;
}

/// Every row stores its JSON, so a payload key such as "uuid" is a word of
/// every row, and every receipt's name holds "received". Red while the drain
/// reads every kind: about 70,000 hits for "uuid" and over 31,000 for
/// "received", both more than the board's 28,500 rows of card text.
#[tokio::test]
async fn words_only_other_rows_hold_never_drain_or_count() {
    let board = big_board::settled_board().await;
    let text_rows = card_text_rows(&board.work).await;
    assert!(
        big_board::RECEIPTS > text_rows,
        "receipts must outnumber card text, or reading them would hide under the bound"
    );

    for word in ["uuid", "received"] {
        let page = board
            .work
            .search_board(&keyword(word), None)
            .await
            .expect("keyword search");
        assert!(
            page.report.keyword_hits_read <= text_rows,
            "{word:?}: {} hits read, but only {text_rows} rows hold card text",
            page.report.keyword_hits_read
        );
        assert_eq!(
            page.matched, 0,
            "{word:?} is in no card's text, so no card matches"
        );
    }
}

#[async_trait]
impl Storage for Counted {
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

    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        self.inner.apply_cas_forward(cs, expect).await
    }

    async fn apply_forward(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.inner.apply_forward(cs).await
    }

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.inner.get_node(scope, id).await
    }

    fn work_pending_request_ids(
        &self,
        scope: Scope,
        at: Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_pending_request_ids(scope, at)
    }

    fn work_addressed_ids(
        &self,
        scope: Scope,
        at: Snapshot,
        recipients: Vec<String>,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.work_addressed_ids(scope, at, recipients)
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
        cards: &WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<WorkCardFacts>, StorageError> {
        self.inner.work_card_facts_of(scope, cards, at).await
    }

    async fn work_cards_files_latest(
        &self,
        scope: &Scope,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<(NodeId, Option<Snapshot>)>, StorageError> {
        self.inner.work_cards_files_latest(scope, cards, at).await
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

    async fn first_opened_node_at(
        &self,
        scope: &Scope,
        kind: &str,
        at: Snapshot,
    ) -> Result<Option<Node>, StorageError> {
        self.inner.first_opened_node_at(scope, kind, at).await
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

    fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.work_validation_nodes_at(scope, ids, at)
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

    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        self.inner.ensure_work_receipt_schema().await
    }

    async fn work_receipt_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<WorkReceiptProjectionState, StorageError> {
        self.inner.work_receipt_projection_state(scope).await
    }

    async fn publish_work_receipt_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[WorkReceiptRoute],
    ) -> Result<bool, StorageError> {
        self.inner
            .publish_work_receipt_routes(scope, generation, routes)
            .await
    }

    async fn publish_work_addressed_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[WorkAddressedRoute],
    ) -> Result<bool, StorageError> {
        self.inner
            .publish_work_addressed_routes(scope, generation, routes)
            .await
    }

    async fn apply_work_addressed_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        routes: &[WorkAddressedRoute],
    ) -> Result<ApplyReport, StorageError> {
        self.inner
            .apply_work_addressed_forward(cs, expect, routes)
            .await
    }

    async fn work_addressed_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<WorkReceiptProjectionState, StorageError> {
        self.inner.work_addressed_projection_state(scope).await
    }

    async fn apply_work_receipts_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
        routes: &[WorkReceiptRoute],
    ) -> Result<ApplyReport, StorageError> {
        self.inner
            .apply_work_receipts_forward(cs, expect, routes)
            .await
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

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.nodes(q)
    }

    fn node_ids(&self, q: NodeQuery) -> BoxStream<'_, Result<NodeId, StorageError>> {
        self.inner.node_ids(q)
    }

    fn open_nodes_with_id_prefix(
        &self,
        scope: &Scope,
        prefix: &str,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.inner.open_nodes_with_id_prefix(scope, prefix)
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
        let asked = self.searches.fetch_add(1, Ordering::SeqCst) + 1;
        if !self.stall {
            return self.inner.search(q).await;
        }
        if asked > STALL_ASKS {
            return Err(StorageError::Backend(
                format!("the drain asked {asked} times from a cursor that gave nothing").into(),
            ));
        }
        Ok(Page::truncated(Vec::new(), Cursor::new("search-offset:0")))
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
