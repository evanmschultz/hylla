//! A board read or move that names one card takes no read of the whole graph and
//! fails only on the rows it read.
//!
//! The store is real; [`Faulty`] only counts, and lands a second writer's call at a
//! chosen moment. Its `bulk_reads` counts `Storage::nodes` over every kind or over
//! cards, and `Storage::edges` with neither end named, and nothing else: it says
//! nothing of a facts read, of an id read, or of bytes written, which
//! `selection_writes` in `hylla-work` measures. Each answer is also compared with what
//! the whole-board read says, so a narrow read cannot pass by saying less.

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_work::WorkGraph;

use super::*;
use crate::ScopeBinding;
use crate::testing::Faulty;

const ORCH: &str = "orch";

struct Rig {
    _dir: tempfile::TempDir,
    faulty: Arc<Faulty>,
    server: HyllaServer,
    comment: String,
    settings_path: Utf8PathBuf,
    work_path: Utf8PathBuf,
}

fn create(key: &str, column: &str, parent: Option<&str>) -> CardCreateParams {
    CardCreateParams {
        card_id: Some(key.into()),
        author: ORCH.into(),
        column: column.into(),
        title: format!("Title of {key}"),
        body: "body".into(),
        refs: Vec::new(),
        work_refs: Vec::new(),
        parent_card_id: parent.map(str::to_owned),
        attachments: Vec::new(),
        to: Vec::new(),
        links: Vec::new(),
    }
}

impl Rig {
    /// A parent with one child, a comment on the parent, and an unrelated card.
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("fixture");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let real = hylla_work::open_sqlite_at(&path, &cascade)
            .await
            .expect("the real work store");
        let faulty = Arc::new(Faulty::over(Arc::new(real)));
        let work = WorkGraph::from_storage(Arc::clone(&faulty) as Arc<dyn hylla_storage::Storage>)
            .await
            .expect("graph");
        let settings_path =
            Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let settings = hylla_settings::SettingsDb::open(&settings_path)
            .await
            .expect("settings");
        settings
            .seed_default_board_delivery()
            .await
            .expect("delivery policy");
        hylla_work::board_columns(&settings).await.expect("columns");
        let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("corpus");
        let mut limits = Cascade::new();
        limits.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_settings(settings)
            .with_work_limits(hylla_work::WorkLimits::resolve(&limits).expect("limits"))
            .with_work(work);
        for (key, parent) in [("parent", None), ("child", Some("parent")), ("other", None)] {
            server
                .run_card_create(create(key, "backlog", parent))
                .await
                .expect("card");
        }
        let comment = server
            .run_card_comment(CardCommentParams {
                card_id: None,
                agent_id: None,
                card_key: Some("parent".into()),
                author: Some(ORCH.into()),
                body: "a note".into(),
                escalate: false,
                label: None,
                notify: Some(false),
                to: Vec::new(),
                links: Vec::new(),
            })
            .await
            .expect("comment")
            .node_id;
        Self {
            _dir: dir,
            faulty,
            server,
            comment,
            settings_path,
            work_path: path,
        }
    }

    /// Bulk reads made while `read` runs.
    async fn counting<T>(&self, read: impl std::future::Future<Output = T>) -> (T, usize) {
        self.faulty.bulk_reads.store(0, SeqCst);
        let answer = read.await;
        (answer, self.faulty.bulk_reads.load(SeqCst))
    }

    async fn whole_board(&self) -> serde_json::Value {
        let read = self
            .server
            .run_board_get(BoardGetParams {
                limit: None,
                include_archived: true,
                columns: None,
                card_ids: None,
                changed_since: None,
                include_threads: None,
            })
            .await
            .expect("board");
        serde_json::to_value(read).expect("board json")
    }
}

fn card_in<'a>(board: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    board["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .find(|card| card["card_id"] == key)
        .unwrap_or_else(|| panic!("{key} on the board: {board}"))
}

/// Control: the instrument sees a whole-graph read, so a zero below means something.
#[tokio::test]
async fn the_unfiltered_board_read_counts_as_bulk() {
    let rig = Rig::new().await;
    let (_, bulk) = rig.counting(rig.whole_board()).await;
    assert!(
        bulk >= 3,
        "the counter must see every node, every edge and every card's first version: {bulk}"
    );
}

impl Rig {
    /// Rewrites a stored row so it cannot decode: the state a caller refused by
    /// the access check must never learn about.
    async fn corrupt(&self, id: &str) {
        self.rewrite(id, "{").await;
    }

    /// Writes a new version of a stored row holding `content`.
    async fn rewrite(&self, id: &str, content: &str) {
        use hylla_model::{ArtifactRef, ChangeSet, Scope, SnapshotWindow};
        let storage = Arc::clone(&self.faulty.inner);
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
        let id = super::super::search::parse_node_id(id.to_owned());
        let mut row = storage.get_node(&scope, &id).await.expect("row");
        row.core.content = Some(content.into());
        let mark = storage.high_water(&scope).await.expect("mark");
        row.version = SnapshotWindow::open(
            Snapshot::committed(mark.value() / Snapshot::SCALE + 1).expect("next"),
        );
        storage
            .apply(ChangeSet {
                scope,
                nodes: vec![row],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("corrupt row");
    }

    /// A serve pinned to one card, over the same store.
    async fn pinned_to(&self, card: &str) -> HyllaServer {
        let work =
            WorkGraph::from_storage(Arc::clone(&self.faulty) as Arc<dyn hylla_storage::Storage>)
                .await
                .expect("graph");
        let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .expect("corpus");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
            .with_notify(hylla_config::NotifyConfig::Disabled)
            .with_work(work)
            .with_card_pin(
                CardPin::from_optional_parts(Some(card.into()), Some("agent-a".into()))
                    .expect("pin")
                    .expect("bound"),
            )
    }

    async fn second_comment(&self) -> String {
        self.server
            .run_card_comment(CardCommentParams {
                card_id: None,
                agent_id: None,
                card_key: Some("parent".into()),
                author: Some(ORCH.into()),
                body: "another note".into(),
                escalate: false,
                label: None,
                notify: Some(false),
                to: Vec::new(),
                links: Vec::new(),
            })
            .await
            .expect("comment")
            .node_id
    }
}

/// A row that cannot decode fails the read, so an agent refused the card must
/// be refused before any row of its thread is read.
#[tokio::test]
async fn an_agent_outside_the_card_never_learns_of_a_bad_row_in_its_thread() {
    let rig = Rig::new().await;
    let bad = rig.second_comment().await;
    rig.corrupt(&bad).await;
    let other = rig.pinned_to("other").await;
    let read = other
        .run_board_entry_get(BoardEntryGetParams {
            entry_id: rig.comment.clone(),
        })
        .await;
    match read {
        Err(CardToolError::EntryNotFound { .. }) => {}
        other => panic!("must read as nothing there, not name the bad row: {other:?}"),
    }
}

#[tokio::test]
async fn a_private_card_never_shows_a_bad_row_of_its_thread_to_an_agent() {
    let rig = Rig::new().await;
    let bad = rig.second_comment().await;
    rig.corrupt(&bad).await;
    rig.server
        .settings_db()
        .expect("settings")
        .board_column_set_private("backlog", true)
        .await
        .expect("private");
    let read = rig
        .server
        .run_board_entry_get(BoardEntryGetParams {
            entry_id: rig.comment.clone(),
        })
        .await;
    match read {
        Err(CardToolError::EntryNotFound { .. }) => {}
        other => panic!("must read as nothing there, not name the bad row: {other:?}"),
    }
}

/// The ruling on loudness: a read fails loud on the rows it read.
#[tokio::test]
async fn a_readable_entry_fails_loud_on_a_bad_row_of_its_own_thread() {
    let rig = Rig::new().await;
    let bad = rig.second_comment().await;
    rig.corrupt(&bad).await;
    let read = rig
        .server
        .run_board_entry_get(BoardEntryGetParams {
            entry_id: rig.comment.clone(),
        })
        .await;
    assert!(
        matches!(read, Err(CardToolError::ReadCannotComplete { .. })),
        "a bad row it read must not pass quietly: {read:?}"
    );
}

/// The other half: a bad card elsewhere stops nothing that does not read it.
#[tokio::test]
async fn a_bad_card_elsewhere_stops_no_read_of_another_card() {
    let rig = Rig::new().await;
    let board = rig.whole_board().await;
    let other = card_in(&board, "other")["node_id"]
        .as_str()
        .expect("id")
        .to_owned();
    rig.corrupt(&other).await;
    for card_key in ["parent", "par"] {
        let children = rig
            .server
            .run_card_children(CardChildrenParams {
                card_key: card_key.into(),
                limit: None,
                cursor: None,
            })
            .await
            .unwrap_or_else(|e| panic!("children by {card_key} read another card: {e:?}"));
        assert_eq!(children.total, 1);
    }
}

/// A second placement must anchor on the order row the first one wrote.
#[tokio::test]
async fn a_second_placed_move_anchors_on_the_order_the_first_wrote() {
    let rig = Rig::new().await;
    for key in ["first", "second"] {
        rig.server
            .run_card_create(create(key, "ready", None))
            .await
            .expect("card");
    }
    for (key, position) in [("parent", 0), ("other", 1)] {
        rig.server
            .run_card_move(CardMoveParams {
                card_key: key.into(),
                author: ORCH.into(),
                column: "ready".into(),
                position: Some(position),
            })
            .await
            .unwrap_or_else(|e| panic!("placing {key}: {e:?}"));
    }
    let board = rig.whole_board().await;
    assert_eq!(card_in(&board, "parent")["position"], 0, "{board}");
    assert_eq!(card_in(&board, "other")["position"], 1, "{board}");
}

#[tokio::test]
async fn children_of_one_card_take_no_bulk_read_and_say_the_same() {
    let rig = Rig::new().await;
    let (children, bulk) = rig
        .counting(rig.server.run_card_children(CardChildrenParams {
            card_key: "parent".into(),
            limit: None,
            cursor: None,
        }))
        .await;
    let children = children.expect("children");
    assert_eq!(bulk, 0, "a card's children read the whole board");
    assert_eq!(children.total, 1);
    assert_eq!(children.children[0].card_id, "child");
    let board = rig.whole_board().await;
    let child = card_in(&board, "child");
    assert_eq!(children.children[0].node_id, child["node_id"]);
    assert_eq!(
        children.children[0].title.as_deref(),
        child["title"].as_str()
    );
    assert_eq!(
        children.children[0].column.as_deref(),
        child["column"].as_str()
    );
}

#[tokio::test]
async fn children_by_a_key_prefix_take_no_bulk_read() {
    let rig = Rig::new().await;
    let (children, bulk) = rig
        .counting(rig.server.run_card_children(CardChildrenParams {
            card_key: "par".into(),
            limit: None,
            cursor: None,
        }))
        .await;
    assert_eq!(children.expect("children").total, 1);
    assert_eq!(bulk, 0, "resolving a prefix read every card's body");
}

#[tokio::test]
async fn one_entry_takes_no_bulk_read_and_says_the_same() {
    let rig = Rig::new().await;
    let (entry, bulk) = rig
        .counting(rig.server.run_board_entry_get(BoardEntryGetParams {
            entry_id: rig.comment.clone(),
        }))
        .await;
    let entry = entry.expect("entry");
    assert_eq!(bulk, 0, "one entry read the whole board");
    assert_eq!(entry.card_id, "parent");
    let board = rig.whole_board().await;
    let thread = card_in(&board, "parent")["comments"]
        .as_array()
        .expect("thread");
    let shown = thread
        .iter()
        .find(|item| item["node_id"] == rig.comment.as_str())
        .expect("the comment in the board's thread");
    assert_eq!(
        entry.entry.entry.body,
        shown["body"].as_str().expect("body")
    );
}

#[tokio::test]
async fn an_unknown_entry_stays_not_found_with_no_bulk_read() {
    let rig = Rig::new().await;
    let missing = rig.comment.rsplit_once('/').expect("an id with a path").0;
    let (entry, bulk) = rig
        .counting(rig.server.run_board_entry_get(BoardEntryGetParams {
            entry_id: format!("{missing}/00000000-0000-7000-8000-000000000000"),
        }))
        .await;
    assert!(
        matches!(entry, Err(CardToolError::EntryNotFound { .. })),
        "{entry:?}"
    );
    assert_eq!(bulk, 0, "an unknown entry read the whole board");
}

#[tokio::test]
async fn named_cards_take_no_bulk_read_and_read_as_the_whole_board_does() {
    let rig = Rig::new().await;
    let board = rig.whole_board().await;
    let (named, bulk) = rig
        .counting(rig.server.run_board_get(BoardGetParams {
            limit: None,
            include_archived: true,
            columns: None,
            card_ids: Some(vec!["parent".into()]),
            changed_since: None,
            include_threads: None,
        }))
        .await;
    let named = serde_json::to_value(named.expect("named")).expect("json");
    assert_eq!(bulk, 0, "naming one card read the whole board");
    assert_eq!(
        named["cards"].as_array().expect("cards").len(),
        1,
        "{named}"
    );
    assert_eq!(&named["cards"][0], card_in(&board, "parent"));
    // It read no other card, so the wire holds no count of the board.
    assert_no_board_counts(&named);
}

/// Absent, never a number that means something else: a count of one read is not the
/// board's.
fn assert_no_board_counts(read: &serde_json::Value) {
    for absent in ["on_board", "archived", "not_named"] {
        assert!(read["filtered"].get(absent).is_none(), "{absent}: {read}");
    }
}

#[tokio::test]
async fn a_move_takes_no_bulk_read_and_lands_where_the_whole_board_says() {
    let rig = Rig::new().await;
    let (moved, bulk) = rig
        .counting(rig.server.run_card_move(CardMoveParams {
            card_key: "other".into(),
            author: ORCH.into(),
            column: "ready".into(),
            position: None,
        }))
        .await;
    assert!(moved.expect("move").changed);
    assert_eq!(bulk, 0, "moving one card read the whole board");
    let board = rig.whole_board().await;
    assert_eq!(card_in(&board, "other")["column"], "ready");
}

#[tokio::test]
async fn a_placed_move_keeps_the_order_the_whole_board_reads() {
    let rig = Rig::new().await;
    for key in ["first", "second"] {
        rig.server
            .run_card_create(create(key, "ready", None))
            .await
            .expect("card");
    }
    let (moved, bulk) = rig
        .counting(rig.server.run_card_move(CardMoveParams {
            card_key: "other".into(),
            author: ORCH.into(),
            column: "ready".into(),
            position: Some(1),
        }))
        .await;
    moved.expect("move");
    assert_eq!(bulk, 0, "placing one card read the whole board");
    let board = rig.whole_board().await;
    assert_eq!(card_in(&board, "other")["position"], 1, "{board}");
    assert_eq!(card_in(&board, "second")["position"], 0, "{board}");
    assert_eq!(card_in(&board, "first")["position"], 2, "{board}");
}

fn read_entry(entry_id: &str) -> BoardEntryGetParams {
    BoardEntryGetParams {
        entry_id: entry_id.to_owned(),
    }
}

fn children_of(card_key: &str) -> CardChildrenParams {
    CardChildrenParams {
        card_key: card_key.into(),
        limit: None,
        cursor: None,
    }
}

fn named(keys: &[&str]) -> BoardGetParams {
    BoardGetParams {
        include_archived: true,
        card_ids: Some(keys.iter().map(|key| (*key).to_owned()).collect()),
        ..BoardGetParams::default()
    }
}

fn answer_to(question: &str) -> QuestionAnswerParams {
    QuestionAnswerParams {
        question_id: question.to_owned(),
        author: ORCH.into(),
        body: "b".into(),
        follow_up: None,
        links: Vec::new(),
    }
}

fn move_to(key: &str, column: &str, position: Option<u32>) -> CardMoveParams {
    CardMoveParams {
        card_key: key.into(),
        author: ORCH.into(),
        column: column.into(),
        position,
    }
}

fn note_params(key: &str, body: &str, links: Vec<LinkWire>) -> CardCommentParams {
    CardCommentParams {
        card_id: None,
        agent_id: None,
        card_key: Some(key.into()),
        author: Some(ORCH.into()),
        body: body.into(),
        escalate: false,
        label: None,
        notify: Some(false),
        to: Vec::new(),
        links,
    }
}

fn arm(
    slot: &crate::testing::OneShot,
    call: impl std::future::Future<Output = ()> + Send + 'static,
) {
    *slot.lock().expect("hook") = Some(Box::pin(call));
}

/// The reply as the caller receives it: the row's id and text in neither its
/// message nor its data, the code a caller reads as a server-side failure, and
/// words true of every failure sealed, not only of a row that cannot be read.
fn assert_sealed(err: CardToolError, secrets: &[&str]) {
    let wire = serde_json::to_value(rmcp::ErrorData::from(err)).expect("wire json");
    assert_eq!(wire["code"], -32603, "{wire}");
    assert_eq!(
        wire["data"]["hylla_error"], "read-cannot-complete",
        "{wire}"
    );
    assert_says_board_data_failed(&wire);
    assert_no_row_text(&wire, secrets);
}

/// Written out, not taken from the constant, so a change of these words fails here.
fn assert_says_board_data_failed(wire: &serde_json::Value) {
    let message = wire["message"].as_str().expect("message");
    assert!(
        message.contains("board data failed a check; the server log has the detail"),
        "{wire}"
    );
    assert!(!message.contains("cannot be read"), "{wire}");
}

/// What `read` answered, and every line logged while it ran.
async fn logged_while<T>(read: impl std::future::Future<Output = T>) -> (T, Vec<String>) {
    let logged = Logged::default();
    let answer = {
        let _in_this_read = tracing::subscriber::set_default(logged.clone());
        read.await
    };
    let lines = logged.0.lock().expect("log").clone();
    (answer, lines)
}

/// At error level: the log alone keeps this id, and a filter can drop a lower line.
pub(super) fn assert_logged(lines: &[String], id: &str) {
    assert!(
        lines
            .iter()
            .any(|line| line.starts_with("level=ERROR ") && line.contains(id)),
        "the log must name {id} at error level: {lines:?}"
    );
}

/// Sealed for the caller, and still findable: `id` is out of the reply and in the log.
fn assert_sealed_and_logged(err: CardToolError, lines: &[String], id: &str) {
    assert_sealed(err, &[id]);
    assert_logged(lines, id);
}

/// As [`assert_sealed_and_logged`] for a row that is there and cannot decode: the
/// person fixes that row, so the log must say it is bad and never that it is gone.
/// `secrets` must stay out of the reply too.
fn assert_sealed_and_logged_as_bad(
    err: CardToolError,
    lines: &[String],
    id: &str,
    secrets: &[&str],
) {
    let mut sealed = vec![id];
    sealed.extend_from_slice(secrets);
    assert_sealed(err, &sealed);
    assert!(
        lines.iter().any(|line| line.starts_with("level=ERROR ")
            && line.contains(id)
            && (line.contains("not a well-formed work row") || line.contains("corrupt content"))),
        "the log must call {id} a bad row: {lines:?}"
    );
    for gone in ["no row holds it", "has no card row", "node not found"] {
        assert!(
            !lines.iter().any(|line| line.contains(gone)),
            "a decode failure logged as a row that is gone: {lines:?}"
        );
    }
}

fn assert_no_row_text(wire: &serde_json::Value, secrets: &[&str]) {
    let text = wire.to_string();
    for secret in secrets
        .iter()
        .chain(&["well-formed", "valid JSON", "payload", "missing thread"])
    {
        assert!(!text.contains(secret), "{secret} in {wire}");
    }
}

impl Rig {
    fn work(&self) -> &WorkGraph {
        self.server.work_graph().expect("work graph")
    }

    fn settings(&self) -> &hylla_settings::SettingsDb {
        self.server.settings_db().expect("settings")
    }

    fn id_of(&self, key: &str) -> String {
        self.work()
            .id_for(WorkNodeKind::Card, key)
            .expect("id")
            .to_string()
    }

    async fn card(&self, key: &str, column: &str, parent: Option<&str>) {
        self.server
            .run_card_create(create(key, column, parent))
            .await
            .expect("card");
    }

    async fn note_on(&self, key: &str, body: &str, links: Vec<LinkWire>) -> String {
        self.server
            .run_card_comment(note_params(key, body, links))
            .await
            .expect("comment")
            .node_id
    }

    async fn set_private(&self, column: &str, private: bool) {
        self.settings()
            .board_column_set_private(column, private)
            .await
            .expect("private");
    }

    /// Closes a stored row alone and leaves its edges open: a state no Hylla
    /// write produces, and one no read may take for a delete.
    async fn close_row(&self, id: &str) {
        self.close_row_and_edge(id, None).await;
    }

    /// As [`Self::close_row`], closing the row's one `edge` with it, so the edges
    /// left open are the only way any read can come to the row.
    async fn close_row_and_edge(&self, id: &str, edge: Option<WorkEdgeKind>) {
        use hylla_model::{ArtifactRef, ChangeSet, EdgeQuery, Scope};
        let storage = Arc::clone(&self.faulty.inner);
        let scope = Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"));
        let id = super::super::search::parse_node_id(id.to_owned());
        let row = storage.get_node(&scope, &id).await.expect("row");
        let mark = storage.high_water(&scope).await.expect("mark");
        let at = Snapshot::committed(mark.value() / Snapshot::SCALE + 1).expect("next");
        let mut edges: Vec<hylla_model::Edge> = Vec::new();
        if let Some(kind) = edge {
            edges = storage
                .edges(EdgeQuery {
                    scope: Some(scope.clone()),
                    from: Some(id.clone()),
                    kinds: vec![kind.as_str().into()],
                    ..EdgeQuery::default()
                })
                .try_collect()
                .await
                .expect("the row's edge");
            assert_eq!(edges.len(), 1, "the row has one such edge: {edges:?}");
            edges[0].version = edges[0].version.close(at).expect("close");
        }
        storage
            .apply(ChangeSet {
                scope,
                nodes: vec![hylla_model::Node {
                    version: row.version.close(at).expect("close"),
                    ..row
                }],
                edges,
                evict_file_paths: vec![],
            })
            .await
            .expect("close row");
    }

    /// Runs one statement on `work.db` from a connection of its own, as damage no
    /// write of the store's own makes.
    fn damage(&self, statement: &str) {
        assert!(
            hylla_test_support::sqlite_fault::damage_with(self.work_path.as_std_path(), statement)
                > 0,
            "no row to damage: {statement}"
        );
    }

    /// The id of a new question on `key`.
    async fn question_on(&self, key: &str) -> String {
        self.server
            .run_question_ask(QuestionAskParams {
                card_id: key.into(),
                author: ORCH.into(),
                title: "t".into(),
                body: "b".into(),
                ..QuestionAskParams::default()
            })
            .await
            .expect("ask")
            .node_id
    }

    /// `key` back out of the column that asks the person, its open question from
    /// going in now unreadable. That column's name, then the question's id.
    async fn open_question_gone_bad(&self, key: &str) -> (String, String) {
        let columns = hylla_work::board_columns(self.settings())
            .await
            .expect("columns");
        let waiting = columns
            .list()
            .iter()
            .find(|column| column.needs_human)
            .expect("a column asks the person")
            .name
            .clone();
        let raised = self
            .server
            .run_card_move(move_to(key, &waiting, None))
            .await
            .expect("the first move asks");
        let question = raised
            .state
            .needs_you
            .expect("the question it raised")
            .question_id;
        self.server
            .run_card_move(move_to(key, "backlog", None))
            .await
            .expect("back out");
        self.corrupt(&question).await;
        (waiting, question)
    }

    /// A question on `key`, and the id of the follow-up asked in reply to it.
    async fn question_with_follow_up(&self, key: &str) -> (String, String) {
        let question = self.question_on(key).await;
        let follow_up = self
            .server
            .run_question_answer(QuestionAnswerParams {
                question_id: question.clone(),
                author: ORCH.into(),
                body: "b".into(),
                follow_up: Some(FollowUpParams {
                    title: "f".into(),
                    refs: Vec::new(),
                    work_refs: Vec::new(),
                }),
                links: Vec::new(),
            })
            .await
            .expect("follow-up")
            .node_id;
        (question, follow_up)
    }

    /// A comment on `key` carrying a file and a marked copy of it. The id of the
    /// original.
    async fn marked_copy_on(&self, key: &str) -> String {
        let policy =
            hylla_work::AttachPolicy::new(std::num::NonZeroU64::new(1024).expect("non-zero"));
        let probe = |name: &str| {
            let path = self._dir.path().join(name);
            std::fs::write(&path, b"\x89PNG\r\n\x1a\nx").expect("write");
            hylla_work::AttachmentFile::probe(&path, None, &policy).expect("probe")
        };
        let work = self.work();
        let card = work.id_for(WorkNodeKind::Card, key).expect("id");
        let (_, files) = work
            .comment_with_files(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: format!("marked-{key}"),
                    author: Author::new(ORCH).expect("author"),
                    body: "see the copy".into(),
                    to: Vec::new(),
                },
                &card,
                vec![
                    hylla_work::NewAttachment {
                        file: probe("original.png"),
                        copy_of: None,
                    },
                    hylla_work::NewAttachment {
                        file: probe("copy.png"),
                        copy_of: Some(hylla_work::CopyOf::Earlier(0)),
                    },
                ],
            )
            .await
            .expect("comment with files");
        files
            .iter()
            .find(|file| {
                file.attachment
                    .as_ref()
                    .is_some_and(|held| held.file_name() == "original.png")
            })
            .expect("the original")
            .id
            .to_string()
    }

    /// A run's step card, which has no column of its own: its body holds one.
    async fn run_step(&self, key: &str, column: &str, parent: Option<&str>) {
        let work = self.work();
        let author = Author::new(ORCH).expect("author");
        let run = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Run,
                    key: format!("run-{key}"),
                    author: author.clone(),
                    body: "wf".into(),
                    to: Vec::new(),
                },
                &[],
            )
            .await
            .expect("run");
        let mut edges = vec![(WorkEdgeKind::StepOf, run.id)];
        if let Some(parent) = parent {
            edges.push((
                WorkEdgeKind::ChildOf,
                work.id_for(WorkNodeKind::Card, parent).expect("id"),
            ));
        }
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: key.into(),
                author,
                body: column.into(),
                to: Vec::new(),
            },
            &edges,
        )
        .await
        .expect("step card");
    }

    /// A settings request on `key` that `settings.db` decided and the board has
    /// not answered yet. The id its answer will have.
    async fn decided_ahead(&self, key: &str) -> String {
        self.decided_question(key).await.1
    }

    /// As [`Self::decided_ahead`]: the request's question id, then that answer id.
    async fn decided_question(&self, key: &str) -> (String, String) {
        let (question, changes) = self.asked_settings(key).await;
        self.settings()
            .settings_request_decide(
                question.id.as_str(),
                hylla_settings::SettingsDecision::Approve,
                &changes,
            )
            .await
            .expect("record only");
        let answer = self
            .work()
            .answer_id_of(&question.id)
            .await
            .expect("answer id")
            .to_string();
        (question.id.to_string(), answer)
    }

    /// A settings request on `key`, not decided yet, and the changes it asks.
    async fn asked_settings(&self, key: &str) -> (WorkNode, hylla_settings::SettingsChangeSet) {
        let settings = self.settings();
        let copy = settings.scratch_copy().await.expect("copy");
        copy.db()
            .setting_set("probe.on", &serde_json::json!(true))
            .await
            .expect("write the copy");
        let changes = copy.changes().await.expect("compare");
        let mut limits = Cascade::new();
        limits.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("definition"));
        let limits = WorkLimits::resolve(&limits).expect("limits");
        let work = self.work();
        let card = work.id_for(WorkNodeKind::Card, key).expect("id");
        let question = work
            .ask_settings(
                &card,
                NewQuestion {
                    key: format!("ask-{key}"),
                    author: Author::new(ORCH).expect("author"),
                    title: "Approve a settings change?".into(),
                    body: "One setting.".into(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                hylla_work::AskedChange {
                    reason: None,
                    calls: Vec::new(),
                    changes: changes.clone(),
                },
                &limits,
            )
            .await
            .expect("ask");
        (question, changes)
    }

    /// A serve pinned to one card that also holds the board's `settings.db`, so
    /// the decisions ahead are read before reach and sight.
    async fn pinned_with_settings(&self, card: &str) -> HyllaServer {
        self.pinned_to(card)
            .await
            .with_settings(self.settings().clone())
    }

    async fn board_json(&self, params: BoardGetParams) -> serde_json::Value {
        let read = self.server.run_board_get(params).await.expect("board");
        serde_json::to_value(read).expect("board json")
    }
}

// ---------------------------------------------------------------- one rule

/// Every read route answers a malformed row the same way, and logs it as bad.
#[tokio::test]
async fn a_bad_card_row_fails_an_entry_read_with_no_trace_for_any_caller() {
    let rig = Rig::new().await;
    let bad = rig.id_of("parent");
    rig.corrupt(&bad).await;
    let outside = rig.pinned_to("other").await;
    let own = rig.pinned_to("parent").await;
    for server in [&rig.server, &outside, &own] {
        let (read, lines) =
            logged_while(server.run_board_entry_get(read_entry(&rig.comment))).await;
        assert_sealed_and_logged_as_bad(
            read.expect_err("a bad card row must fail the read"),
            &lines,
            &bad,
            &["parent"],
        );
    }
}

#[tokio::test]
async fn a_bad_child_row_fails_a_children_read_with_no_trace_for_any_caller() {
    let rig = Rig::new().await;
    rig.card("sealed", "backlog", Some("parent")).await;
    let bad = rig.id_of("sealed");
    rig.corrupt(&bad).await;
    let own = rig.pinned_to("parent").await;
    for server in [&rig.server, &own] {
        let (read, lines) = logged_while(server.run_card_children(children_of("parent"))).await;
        assert_sealed_and_logged_as_bad(
            read.expect_err("a bad child row must fail the read"),
            &lines,
            &bad,
            &["sealed"],
        );
    }
}

/// A child in the person's own column still fails the read when its row is bad:
/// the column cannot be known from a row that cannot be read.
#[tokio::test]
async fn a_bad_private_child_row_fails_the_read_with_no_trace() {
    let rig = Rig::new().await;
    rig.card("sealed", "ready", Some("parent")).await;
    rig.set_private("ready", true).await;
    let bad = rig.id_of("sealed");
    rig.corrupt(&bad).await;
    let (read, lines) = logged_while(rig.server.run_card_children(children_of("parent"))).await;
    assert_sealed_and_logged_as_bad(
        read.expect_err("a bad child row must fail the read"),
        &lines,
        &bad,
        &["sealed"],
    );
}

/// A read costs what it names and fails on what it read, so a bad card in another
/// column stops neither a read of this card nor a move that takes no place. Every
/// read that does read the row fails, seals it and logs it, and the unnamed read,
/// which reads every row, always does.
#[tokio::test]
async fn a_bad_card_in_another_column_stops_only_the_reads_that_read_it() {
    let rig = Rig::new().await;
    rig.card("elsewhere", "ready", None).await;
    let bad = rig.id_of("elsewhere");
    rig.rewrite(&bad, r#"{"column":"ready","pinned":1}"#).await;
    let shown = rig.board_json(named(&["other"])).await;
    assert_eq!(shown["cards"][0]["card_id"], "other", "{shown}");

    rig.server
        .run_card_move(move_to("other", "ready", None))
        .await
        .expect("a move that takes no place reads no column");
    let work = rig.work();
    let other = work.id_for(WorkNodeKind::Card, "other").expect("id");
    assert_eq!(
        work.node(&other).await.expect("row").column.as_deref(),
        Some("ready")
    );

    let (named_it, lines) = logged_while(rig.server.run_board_get(named(&["elsewhere"]))).await;
    assert_sealed_and_logged_as_bad(
        named_it.expect_err("a read naming the bad row"),
        &lines,
        &bad,
        &["elsewhere"],
    );
    let (beside, lines) = logged_while(rig.server.run_board_get(named(&["other"]))).await;
    assert_sealed_and_logged_as_bad(
        beside.expect_err("a read of a card in its column"),
        &lines,
        &bad,
        &["elsewhere"],
    );
    let (moved, lines) = logged_while(rig.server.run_card_move(move_to(
        "parent",
        "ready",
        Some(0),
    )))
    .await;
    assert_sealed_and_logged_as_bad(
        moved.expect_err("a place in its column"),
        &lines,
        &bad,
        &["elsewhere"],
    );
    let parent = work.id_for(WorkNodeKind::Card, "parent").expect("id");
    assert_eq!(
        work.node(&parent).await.expect("row").column.as_deref(),
        Some("backlog"),
        "a move that could not read must not land"
    );
    let (whole, lines) = logged_while(rig.server.run_board_get(BoardGetParams::default())).await;
    assert_sealed_and_logged_as_bad(
        whole.expect_err("the whole board"),
        &lines,
        &bad,
        &["elsewhere"],
    );
}

/// A row of bad JSON holds no column, so a read of the card beside it does not find
/// it. A read naming it does, and the unnamed read does.
#[tokio::test]
async fn a_row_of_bad_json_is_found_by_naming_it_and_by_the_whole_read() {
    let rig = Rig::new().await;
    let bad = rig.id_of("child");
    rig.corrupt(&bad).await;
    let shown = rig.board_json(named(&["other"])).await;
    assert_eq!(shown["cards"][0]["card_id"], "other", "{shown}");
    let (named_it, lines) = logged_while(rig.server.run_board_get(named(&["child"]))).await;
    assert_sealed_and_logged_as_bad(
        named_it.expect_err("a read naming the bad row"),
        &lines,
        &bad,
        &["child"],
    );
    let (whole, lines) = logged_while(rig.server.run_board_get(BoardGetParams::default())).await;
    assert_sealed_and_logged_as_bad(
        whole.expect_err("the whole board"),
        &lines,
        &bad,
        &["child"],
    );
}

/// An agent reading its own comment reaches the rows that comment hangs off,
/// and those may be on cards it has no access to.
#[tokio::test]
async fn an_agent_reading_its_own_comment_learns_nothing_of_a_bad_parent() {
    let rig = Rig::new().await;
    let own = rig.note_on("child", "my note", Vec::new()).await;
    let bad = rig.id_of("parent");
    rig.corrupt(&bad).await;
    let agent = rig.pinned_to("child").await;
    let (read, lines) = logged_while(agent.run_board_entry_get(read_entry(&own))).await;
    assert_sealed_and_logged_as_bad(
        read.expect_err("the thread read decodes the parent"),
        &lines,
        &bad,
        &["parent"],
    );
}

#[tokio::test]
async fn an_agent_reading_its_own_comment_learns_nothing_of_a_bad_linked_private_card() {
    let rig = Rig::new().await;
    rig.card("sealed", "ready", None).await;
    let own = rig
        .note_on(
            "child",
            "[there](./ref/s)",
            vec![LinkWire {
                key: "s".into(),
                target: LinkTargetWire::Card {
                    card_id: "sealed".into(),
                },
            }],
        )
        .await;
    rig.set_private("ready", true).await;
    let bad = rig.id_of("sealed");
    rig.corrupt(&bad).await;
    let agent = rig
        .pinned_to("child")
        .await
        .with_settings(rig.settings().clone());
    let (read, lines) = logged_while(agent.run_board_entry_get(read_entry(&own))).await;
    assert_sealed_and_logged_as_bad(
        read.expect_err("the thread read decodes the link target"),
        &lines,
        &bad,
        &["sealed"],
    );
}

/// Batch failures become text before they leave the tool, so the rule must hold
/// where they are made, at both stages of a batch.
#[tokio::test]
async fn a_batch_item_fails_on_a_bad_row_with_no_trace_when_applied_and_when_planned() {
    let rig = Rig::new().await;
    rig.card("sealed", "ready", None).await;
    let beside = rig.id_of("sealed");
    rig.rewrite(&beside, r#"{"column":"ready","pinned":1}"#)
        .await;
    let bad = rig.id_of("child");
    rig.corrupt(&bad).await;
    let batch = |card_key: &str, position| BoardBatchParams {
        author: ORCH.into(),
        items: vec![BoardBatchItem::Move {
            card_key: card_key.into(),
            column: "ready".into(),
            position,
        }],
    };
    let applied = rig
        .server
        .run_board_batch(batch("other", Some(0)))
        .await
        .expect_err("the apply stage reads the column it places the card in");
    let wire = serde_json::to_value(rmcp::ErrorData::from(applied)).expect("wire json");
    assert_eq!(wire["code"], -32603, "{wire}");
    assert_eq!(wire["data"]["hylla_error"], "batch-incomplete", "{wire}");
    assert_eq!(
        wire["data"]["items"][0]["error"]["hylla_error"], "read-cannot-complete",
        "{wire}"
    );
    assert_no_row_text(&wire, &[&beside]);

    let planned = rig
        .server
        .run_board_batch(batch("child", None))
        .await
        .expect_err("the plan stage reads the card");
    let wire = serde_json::to_value(rmcp::ErrorData::from(planned)).expect("wire json");
    assert_eq!(wire["code"], -32603, "{wire}");
    assert_eq!(
        wire["data"]["hylla_error"], "read-cannot-complete",
        "{wire}"
    );
    assert_eq!(wire["data"]["batch_index"], 0, "{wire}");
    assert_no_row_text(&wire, &[&bad]);
}

/// The card has already moved, so the reply still says which card and column,
/// and that the question is owed.
#[tokio::test]
async fn a_move_whose_question_hits_a_bad_row_keeps_the_card_and_drops_the_row() {
    let rig = Rig::new().await;
    let (waiting, question) = rig.open_question_gone_bad("other").await;
    let (moved, lines) =
        logged_while(rig.server.run_card_move(move_to("other", &waiting, None))).await;
    let err = moved.expect_err("the question could not be read");
    assert!(
        matches!(err, CardToolError::NeedsYouRowUnreadable { .. }),
        "{err:?}"
    );
    assert_logged(&lines, &question);
    let wire = serde_json::to_value(rmcp::ErrorData::from(err)).expect("wire json");
    assert_eq!(wire["code"], -32603, "{wire}");
    assert_eq!(
        wire["data"]["hylla_error"], "needs-you-not-raised",
        "{wire}"
    );
    assert_eq!(wire["data"]["card_id"], "other", "{wire}");
    assert_says_board_data_failed(&wire);
    assert_no_row_text(&wire, &[&question]);
    let work = rig.work();
    let other = work.id_for(WorkNodeKind::Card, "other").expect("id");
    assert_eq!(
        work.node(&other).await.expect("row").column.as_deref(),
        Some(waiting.as_str()),
        "the card landed before its question failed"
    );
}

/// A batch's item text is made from the same refusal, so the card's landing and
/// the question's failure must both reach it, and the row's id must not.
#[tokio::test]
async fn a_batch_move_whose_question_hits_a_bad_row_is_partial_and_drops_the_row() {
    let rig = Rig::new().await;
    let (waiting, question) = rig.open_question_gone_bad("other").await;
    let (batch, lines) = logged_while(rig.server.run_board_batch(BoardBatchParams {
        author: ORCH.into(),
        items: vec![BoardBatchItem::Move {
            card_key: "other".into(),
            column: waiting.clone(),
            position: None,
        }],
    }))
    .await;
    let err = batch.expect_err("the question could not be read");
    assert_logged(&lines, &question);
    let wire = serde_json::to_value(rmcp::ErrorData::from(err)).expect("wire json");
    assert_eq!(wire["data"]["items"][0]["status"], "partial", "{wire}");
    assert_eq!(
        wire["data"]["items"][0]["error"]["hylla_error"], "needs-you-not-raised",
        "{wire}"
    );
    let text = wire["data"]["items"][0]["error"]["message"]
        .as_str()
        .expect("the item's text");
    assert!(
        text.contains("`other`") && text.contains(&format!("`{waiting}`")),
        "the item's text must name the card and the column: {wire}"
    );
    assert_no_row_text(&wire, &[&question, &rig.id_of("other")]);
    let work = rig.work();
    let other = work.id_for(WorkNodeKind::Card, "other").expect("id");
    assert_eq!(
        work.node(&other).await.expect("row").column.as_deref(),
        Some(waiting.as_str()),
        "the card landed before its question failed"
    );
}

/// Only a row failure loses its detail: anything else keeps today's answer.
#[test]
fn only_a_row_failure_loses_its_detail() {
    use hylla_storage::StorageError;
    use hylla_storage_sqlite::SqliteError;
    const TOOL: &str = "hylla_board_get";
    let id = || super::super::search::parse_node_id("hylla.work@main/comment/row-id".to_owned());
    let corrupt = || WorkError::Corrupt {
        id: id(),
        reason: "row text".to_owned(),
    };
    let scope = hylla_model::Scope::Artifact(
        hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
    );
    let missing = || {
        WorkError::Storage(StorageError::NodeNotFound {
            scope: scope.clone(),
            id: id(),
        })
    };
    let wrong_shape =
        serde_json::from_str::<Vec<String>>("[1]").expect_err("a number is no string");
    for failed in [
        corrupt(),
        missing(),
        WorkError::Storage(StorageError::WorkNodeCorrupt {
            id: id(),
            reason: "row text".to_owned(),
        }),
        WorkError::Storage(StorageError::Backend(Box::new(SqliteError::CorruptRow(
            "row text".to_owned(),
        )))),
        WorkError::Storage(StorageError::Backend(Box::new(SqliteError::Json(
            wrong_shape,
        )))),
        WorkError::SettingsDecision(Box::new(hylla_settings::SettingsError::CorruptRow(
            "row text".to_owned(),
        ))),
        WorkError::AuthorId {
            name: "row-id".to_owned(),
            source: Box::new(hylla_settings::SettingsError::CorruptRow(
                "row text".to_owned(),
            )),
        },
        WorkError::DecidedBoardBehind {
            question: id(),
            approved: true,
            yours: true,
            source: Box::new(corrupt()),
        },
        WorkError::DecidedBoardBehind {
            question: id(),
            approved: true,
            yours: true,
            source: Box::new(missing()),
        },
    ] {
        let err = CardToolError::work(TOOL, failed);
        assert!(
            matches!(err, CardToolError::ReadCannotComplete { .. }),
            "{err:?}"
        );
        assert_sealed(err, &["row-id", "row text", "invalid type"]);
    }
    let read_only = || {
        WorkError::Storage(StorageError::ReadOnlyView {
            method: "the-method",
        })
    };
    // Each of these reaches a caller as a store's real error type, so a check
    // widened to every `SqliteError`, or to every settings failure, seals it.
    let busy = SqliteError::from(hylla_test_support::sqlite_fault::busy_driver_error());
    let busy_text = busy.to_string();
    for (failure, kept) in [
        (read_only(), "the-method"),
        (
            WorkError::Storage(StorageError::Backend(Box::new(busy))),
            busy_text.as_str(),
        ),
        (
            WorkError::Storage(StorageError::Backend(Box::new(SqliteError::Snapshot(
                hylla_model::ModelError::NonForwardVersion { start: 5, end: 3 },
            )))),
            "must close forward",
        ),
        (
            WorkError::SettingsDecision(Box::new(hylla_settings::SettingsError::ChangeSetRefused(
                "the refusal".to_owned(),
            ))),
            "the refusal",
        ),
        (
            WorkError::AuthorId {
                name: "a-writer".to_owned(),
                source: Box::new(hylla_settings::SettingsError::ChangeSetRefused(
                    "the author refusal".to_owned(),
                )),
            },
            "the author refusal",
        ),
        (
            WorkError::Storage(StorageError::Backend(Box::new(std::io::Error::other(
                "database is locked",
            )))),
            "database is locked",
        ),
        (
            WorkError::DecidedBoardBehind {
                question: id(),
                approved: true,
                yours: true,
                source: Box::new(read_only()),
            },
            "the-method",
        ),
    ] {
        let err = CardToolError::work(TOOL, failure);
        assert!(matches!(err, CardToolError::Work { .. }), "{err:?}");
        assert_eq!(err.code(), "work-graph-failed");
        assert!(err.to_string().contains(kept), "{err}");
    }
    let refused = CardToolError::refused_or_work(TOOL, WorkError::UnknownRef { id: id() });
    assert_eq!(refused.code(), "ref-not-found");
    assert!(refused.to_string().contains("row-id"), "{refused}");
}

/// What a `tracing` event carries, by field, in one line each.
#[derive(Clone, Default)]
pub(super) struct Logged(pub(super) Arc<std::sync::Mutex<Vec<String>>>);

struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!("{}={value:?} ", field.name()));
    }
}

impl tracing::Subscriber for Logged {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields(format!("level={} ", event.metadata().level()));
        event.record(&mut fields);
        self.0.lock().expect("log").push(fields.0);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

/// The id leaves the reply and not the server: the log has it, and a caller of
/// the work graph directly still gets it in the error.
#[tokio::test]
async fn the_id_a_reply_leaves_out_stays_in_the_log_and_in_the_work_error() {
    let rig = Rig::new().await;
    let bad = rig.id_of("parent");
    rig.corrupt(&bad).await;
    let logged = Logged::default();
    let _in_this_test = tracing::subscriber::set_default(logged.clone());
    let err = rig
        .server
        .run_board_entry_get(read_entry(&rig.comment))
        .await
        .expect_err("a bad card row");
    assert_sealed(err, &[&bad]);
    let lines = logged.0.lock().expect("log").clone();
    assert_logged(&lines, &bad);

    let work = rig.work();
    let at = work.high_water().await.expect("pin");
    let id = work.id_for(WorkNodeKind::Card, "parent").expect("id");
    let held = work.card_at(&id, at).await.expect_err("the same row");
    assert!(held.to_string().contains(&bad), "{held}");
}

/// The person finds the row from the log alone, whichever field of it is wrong. A
/// wrong flag leaves the card in its column, so a read of a card beside it reads the
/// row. A column that is not text is no column, so only a read naming the card does.
#[tokio::test]
async fn a_card_field_of_the_wrong_type_is_named_in_the_log_and_the_error_and_not_the_reply() {
    let rig = Rig::new().await;
    let bad = rig.id_of("other");
    let work = rig.work();
    for (content, reading) in [
        (r#"{"column":"backlog","archived":"x"}"#, "parent"),
        (r#"{"column":"backlog","pinned":1}"#, "parent"),
        (r#"{"column":3}"#, "other"),
    ] {
        rig.rewrite(&bad, content).await;
        let at = work.high_water().await.expect("pin");
        let facts = work
            .card_facts_starting_at("", at)
            .await
            .expect_err(content);
        assert!(
            matches!(&facts, WorkError::Corrupt { id, .. } if id.as_str() == bad),
            "{content}: {facts:?}"
        );
        let (read, lines) = logged_while(rig.server.run_board_get(named(&[reading]))).await;
        assert_sealed(
            read.expect_err(content),
            &[&bad, "board flag", "board column"],
        );
        assert_logged(&lines, &bad);
    }
}

// ------------------------------------------- a storage refusal no layer named

/// A lost race reads as the one fixed sentence, and every other cause, a new one too,
/// as a fault that holds no id or row text. Each reply is compared whole, and either
/// cause's real error stays in the log at error level.
#[test]
fn a_raw_cas_refusal_reads_as_the_fixed_sentence_and_stays_in_the_log() {
    use hylla_storage::CasDriftCause;
    const TOOL: &str = "hylla_card_move";
    for cause in CasDriftCause::ALL {
        let race = matches!(
            cause,
            CasDriftCause::AnchorDrift | CasDriftCause::TargetAbsent | CasDriftCause::StaleSnapshot
        );
        let raw = || {
            WorkError::Storage(hylla_storage::StorageError::CasDrift {
                id: super::super::search::parse_node_id(
                    "hylla.work@main/comment/row-id".to_owned(),
                ),
                cause,
                detail: "the-detail".to_owned(),
            })
        };
        let tool_logged = Logged::default();
        let tool_err = {
            let _in_this_call = tracing::subscriber::set_default(tool_logged.clone());
            CardToolError::refused_or_work(TOOL, raw())
        };
        let tool_wire = serde_json::to_value(rmcp::ErrorData::from(tool_err)).expect("wire json");

        let request_logged = Logged::default();
        let request_err = {
            let _in_this_call = tracing::subscriber::set_default(request_logged.clone());
            super::super::settings_request::board_failed("could not ask", &raw())
        };
        let request_wire = serde_json::to_value(request_err).expect("wire json");

        let (tool_reply, tool_code, request_reply, request_code) = if race {
            (
                "`hylla_card_move` failed: another writer changed it first",
                "work-graph-failed",
                "could not ask: another writer changed it first; nothing was changed",
                "settings-request-failed",
            )
        } else {
            (
                "`hylla_card_move` cannot complete: board data failed a check; the server log \
                 has the detail",
                "read-cannot-complete",
                "could not ask: board data failed a check; the server log has the detail; nothing \
                 was changed",
                "read-cannot-complete",
            )
        };
        for (wire, logged, reply, code) in [
            (&tool_wire, &tool_logged, tool_reply, tool_code),
            (&request_wire, &request_logged, request_reply, request_code),
        ] {
            assert_eq!(wire["message"], reply, "{cause}: {wire}");
            assert_eq!(
                wire["data"],
                serde_json::json!({ "hylla_error": code }),
                "{cause}: {wire}"
            );
            assert_no_row_text(wire, &["row-id", "the-detail", "CAS refusal"]);
            let lines = logged.0.lock().expect("log").clone();
            assert_logged(&lines, "row-id");
            assert_logged(&lines, "the-detail");
        }
    }
}

/// Board search has its own error type, and says the same for a raw refusal.
#[test]
fn board_search_reads_a_raw_cas_refusal_in_the_same_fixed_words() {
    use crate::tools::board_search::sealing_raw_refusal;
    use hylla_storage::CasDriftCause;
    for (cause, reply, code) in [
        (
            CasDriftCause::StaleSnapshot,
            "`hylla_board_search` failed: another writer changed it first",
            "work-graph-failed",
        ),
        (
            CasDriftCause::CorruptHistory,
            "`hylla_board_search` cannot complete: board data failed a check; the server log has \
             the detail",
            "read-cannot-complete",
        ),
    ] {
        let logged = Logged::default();
        let sealed = {
            let _in_this_call = tracing::subscriber::set_default(logged.clone());
            sealing_raw_refusal(
                hylla_work::BoardSearchRefusal::Work(Box::new(WorkError::Storage(
                    hylla_storage::StorageError::CasDrift {
                        id: super::super::search::parse_node_id(
                            "hylla.work@main/comment/row-id".to_owned(),
                        ),
                        cause,
                        detail: "the-detail".to_owned(),
                    },
                )))
                .into(),
            )
        };
        let wire = serde_json::to_value(rmcp::ErrorData::from(sealed)).expect("wire json");
        assert_eq!(wire["message"], reply, "{cause}: {wire}");
        assert_eq!(
            wire["data"],
            serde_json::json!({ "hylla_error": code }),
            "{cause}"
        );
        assert_no_row_text(&wire, &["row-id", "the-detail", "CAS refusal"]);
        let lines = logged.0.lock().expect("log").clone();
        assert_logged(&lines, "row-id");
        assert_logged(&lines, "the-detail");
    }
}

/// A typed drift is healthy, so it is no line in the log. Neither is a refusal
/// that keeps its own words.
#[test]
fn only_a_raw_cas_refusal_is_logged_as_one() {
    const TOOL: &str = "hylla_card_move";
    let id = || super::super::search::parse_node_id("hylla.work@main/comment/row-id".to_owned());
    let logged = Logged::default();
    {
        let _in_this_call = tracing::subscriber::set_default(logged.clone());
        CardToolError::refused_or_work(
            TOOL,
            WorkError::Drift {
                id: id(),
                expected: uuid::Uuid::nil(),
                what: "another writer moved it to done first".to_owned(),
            },
        );
        CardToolError::work(TOOL, WorkError::EmptyTitle);
    }
    assert_eq!(*logged.0.lock().expect("log"), Vec::<String>::new());
}

/// A rival's comment lands after every pin a call takes from now on, so the call's
/// own write always loses its snapshot. This rig's graph declares no lock policy, so
/// it does not rebuild, and the refusal comes back raw.
fn rival_after_every_pin(faulty: Arc<Faulty>, rival: HyllaServer) {
    let again = Arc::clone(&faulty);
    arm(&faulty.after_high_water, async move {
        rival
            .run_card_comment(note_params("parent", "a rival's note", Vec::new()))
            .await
            .expect("the rival lands");
        rival_after_every_pin(again, rival);
    });
}

/// A write out of retries, on the real route with a real storage refusal: the agent
/// reads the fixed sentence, whole, and the person finds the real error in the log.
#[tokio::test]
async fn a_move_that_loses_its_snapshot_says_the_fixed_sentence_and_logs_the_real_error() {
    let rig = Rig::new().await;
    rival_after_every_pin(Arc::clone(&rig.faulty), rig.server.clone());
    let (moved, lines) =
        logged_while(rig.server.run_card_move(move_to("other", "ready", None))).await;
    rig.faulty.after_high_water.lock().expect("hook").take();
    let err = moved.expect_err("the rival landed above every pin");
    assert_eq!(
        err.to_string(),
        "`hylla_card_move` failed: another writer changed it first"
    );
    assert_eq!(err.code(), "work-graph-failed");
    assert_logged(&lines, "stale-snapshot");
    let wire = serde_json::to_value(rmcp::ErrorData::from(err)).expect("wire json");
    assert_no_row_text(&wire, &["stale-snapshot", "CAS refusal", "hylla.work@main"]);
}

/// As [`rival_after_every_pin`], once `card` has reached `column`.
fn rival_once_moved(faulty: Arc<Faulty>, rival: HyllaServer, card: NodeId, column: String) {
    let again = Arc::clone(&faulty);
    arm(&faulty.after_high_water, async move {
        let now = rival
            .work_graph()
            .expect("work graph")
            .node(&card)
            .await
            .expect("the card's row");
        if now.column.as_deref() == Some(column.as_str()) {
            rival
                .run_card_comment(note_params("parent", "a rival's note", Vec::new()))
                .await
                .expect("the rival lands");
        }
        rival_once_moved(again, rival, card, column);
    });
}

/// The card has already moved, so the reply still says which card and column, says the
/// fixed sentence of the question, and the real error is in the log.
#[tokio::test]
async fn a_question_that_loses_its_snapshot_says_the_fixed_sentence_and_logs_the_real_error() {
    let rig = Rig::new().await;
    let columns = hylla_work::board_columns(rig.settings())
        .await
        .expect("columns");
    let waiting = columns
        .list()
        .iter()
        .find(|column| column.needs_human)
        .expect("a column asks the person")
        .name
        .clone();
    let other = rig.work().id_for(WorkNodeKind::Card, "other").expect("id");
    rival_once_moved(
        Arc::clone(&rig.faulty),
        rig.server.clone(),
        other.clone(),
        waiting.clone(),
    );
    let (moved, lines) =
        logged_while(rig.server.run_card_move(move_to("other", &waiting, None))).await;
    rig.faulty.after_high_water.lock().expect("hook").take();
    let err = moved.expect_err("the question lost its snapshot");
    assert_eq!(
        err.to_string(),
        format!(
            "`hylla_card_move`: card `other` is now in `{waiting}`, but the question asking the \
             developer about it was not written: another writer changed it first; ask it with \
             hylla_question_ask"
        )
    );
    assert_logged(&lines, "stale-snapshot");
    assert_eq!(
        rig.work()
            .node(&other)
            .await
            .expect("row")
            .column
            .as_deref(),
        Some(waiting.as_str()),
        "the card landed before its question failed"
    );
}

/// Reading again cannot help a version the card never had, so the reply says what is
/// wrong with what was sent, tells nothing of what anyone did, and is a caller's
/// refusal. A doubled thread entry, the other such refusal, is held in `card.rs`.
#[tokio::test]
async fn a_version_no_card_ever_had_is_refused_by_name_on_an_edit_and_a_reparent() {
    let rig = Rig::new().await;
    let edit = rig
        .server
        .run_card_edit(CardEditParams {
            card_key: "other".into(),
            author: ORCH.into(),
            version: Some("not-a-version".into()),
            title: Some("Renamed".into()),
            body: None,
            links: None,
            to: None,
            editors: None,
        })
        .await
        .expect_err("never a version of this card");
    let reparent = rig
        .server
        .run_card_reparent(CardReparentParams {
            card_key: "other".into(),
            author: ORCH.into(),
            parent_card_key: "parent".into(),
            version: Some("not-a-version".into()),
        })
        .await
        .expect_err("never a version of this card");
    for (err, tool) in [(edit, "hylla_card_edit"), (reparent, "hylla_card_reparent")] {
        let wire = serde_json::to_value(rmcp::ErrorData::from(err)).expect("wire json");
        assert_eq!(wire["code"], -32602, "{wire}");
        assert_eq!(wire["data"]["hylla_error"], "version-unknown", "{wire}");
        assert_eq!(
            wire["message"],
            format!("`{tool}` refused: \"not-a-version\" is no version this node ever had"),
            "{wire}"
        );
    }
}

// ------------------------------------------- a row an open edge names, at one pin

/// The decisions are read before reach and sight, so damage on any card with a
/// decision ahead reaches an agent pinned to another: it must learn nothing of it.
#[tokio::test]
async fn a_card_gone_under_a_decisions_edge_tells_an_agent_elsewhere_nothing() {
    let rig = Rig::new().await;
    let elsewhere = rig.note_on("other", "my note", Vec::new()).await;
    rig.decided_ahead("parent").await;
    let bad = rig.id_of("parent");
    rig.close_row(&bad).await;
    let agent = rig.pinned_with_settings("other").await;

    let logged = Logged::default();
    let _in_this_test = tracing::subscriber::set_default(logged.clone());
    let entry = agent
        .run_board_entry_get(read_entry(&elsewhere))
        .await
        .expect_err("the decisions read names a row that is gone");
    assert_sealed(entry, &[&bad, "parent"]);
    let children = agent
        .run_card_children(children_of("other"))
        .await
        .expect_err("the decisions read names a row that is gone");
    assert_sealed(children, &[&bad, "parent"]);
    let lines = logged.0.lock().expect("log").clone();
    assert_logged(&lines, &bad);
}

/// A thread row gone under an open edge is sealed at the tool, for an agent and
/// for the orchestrator. The work graph itself still says which row is missing.
#[tokio::test]
async fn a_thread_row_gone_under_an_open_edge_seals_the_entry_read_and_a_named_id_stays_missing() {
    let rig = Rig::new().await;
    let second = rig.second_comment().await;
    rig.close_row(&rig.comment).await;
    let own = rig.pinned_to("parent").await;
    for server in [&rig.server, &own] {
        let (read, lines) = logged_while(server.run_board_entry_get(read_entry(&second))).await;
        assert_sealed_and_logged(
            read.expect_err("the thread read names a row that is gone"),
            &lines,
            &rig.comment,
        );
    }

    let work = rig.work();
    let at = work.high_water().await.expect("pin");
    let gone = super::super::search::parse_node_id(rig.comment.clone());
    let brought = work.recipient_items_head_at(vec![gone], at).await.err();
    assert!(
        matches!(
            brought,
            Some(WorkError::Storage(
                hylla_storage::StorageError::NodeNotFound { .. }
            ))
        ),
        "{brought:?}"
    );
}

// ----------------------------------------- a row missing under each edge a read follows

/// A real delete closes these edges with the row, so an edge left open over no
/// row is damage, whether the read came by an `on` edge or by an answer's
/// `answers` edge, and it says nothing to any caller.
#[tokio::test]
async fn an_entry_on_a_card_with_no_row_under_its_open_edge_seals_for_every_caller() {
    let rig = Rig::new().await;
    let question = rig.question_on("parent").await;
    let answer = rig
        .server
        .run_question_answer(answer_to(&question))
        .await
        .expect("answer")
        .node_id;
    let bad = rig.id_of("parent");
    rig.close_row(&bad).await;
    let outside = rig.pinned_to("other").await;
    let own = rig.pinned_to("parent").await;
    for entry in [&rig.comment, &answer] {
        for server in [&rig.server, &outside, &own] {
            let (read, lines) = logged_while(server.run_board_entry_get(read_entry(entry))).await;
            assert_sealed_and_logged(read.expect_err("no row under the open edge"), &lines, &bad);
        }
    }
}

/// An id of another kind cannot be a card that lost its row, so it stays absent.
#[tokio::test]
async fn an_entry_whose_on_edge_names_no_card_stays_not_found() {
    let rig = Rig::new().await;
    let second = rig.second_comment().await;
    rig.damage(&format!(
        "UPDATE edges SET to_id = '{second}' WHERE from_id = '{}'",
        rig.comment
    ));
    let read = rig
        .server
        .run_board_entry_get(read_entry(&rig.comment))
        .await;
    assert_eq!(code_of(read), "entry-not-found");
}

fn get_card(key: &str) -> CardGetParams {
    CardGetParams {
        card_id: key.into(),
        include_threads: None,
    }
}

/// A card under a parent whose row is closed. The parent's column is unknown
/// once its row is gone, so a parent in the person's own column reads no
/// differently: the read cannot tell, and must not show the card as under none.
async fn card_under_closed_parent(private: bool) -> (Rig, String) {
    let rig = Rig::new().await;
    rig.card("solo", "ready", None).await;
    rig.card("kid", "backlog", Some("solo")).await;
    if private {
        rig.set_private("ready", true).await;
    }
    let parent = rig.id_of("solo");
    rig.close_row(&parent).await;
    (rig, parent)
}

#[tokio::test]
async fn a_parent_closed_under_child_of_seals_its_childs_card_read_for_the_childs_agent() {
    for private in [false, true] {
        let (rig, parent) = card_under_closed_parent(private).await;
        let agent = rig.pinned_with_settings("kid").await;
        let (read, lines) = logged_while(agent.run_card_get(get_card("kid"))).await;
        assert_sealed_and_logged(read.expect_err("the parent's key"), &lines, &parent);
    }
}

/// `hylla_board_get` refuses a pinned serve, so only an unpinned caller gets here.
#[tokio::test]
async fn a_parent_closed_under_child_of_seals_a_named_board_read() {
    for private in [false, true] {
        let (rig, parent) = card_under_closed_parent(private).await;
        let (read, lines) = logged_while(rig.server.run_board_get(named(&["kid"]))).await;
        assert_sealed_and_logged(read.expect_err("the parent's key"), &lines, &parent);
    }
}

/// Its `on` edge goes with it, so `caused_by` alone leads a read to the row.
#[tokio::test]
async fn a_follow_up_closed_under_caused_by_seals_the_entry_and_card_reads() {
    let rig = Rig::new().await;
    let (question, follow_up) = rig.question_with_follow_up("parent").await;
    rig.close_row_and_edge(&follow_up, Some(WorkEdgeKind::On))
        .await;
    let agent = rig.pinned_to("parent").await;
    let (entry, lines) = logged_while(agent.run_board_entry_get(read_entry(&question))).await;
    assert_sealed_and_logged(entry.expect_err("the follow-up's row"), &lines, &follow_up);
    let (card, lines) = logged_while(agent.run_card_get(get_card("parent"))).await;
    assert_sealed_and_logged(card.expect_err("the follow-up's row"), &lines, &follow_up);
}

/// Its `attached_to` edge goes with it, so `copy_of` alone leads a read to the row.
#[tokio::test]
async fn an_original_closed_under_copy_of_seals_the_card_read() {
    let rig = Rig::new().await;
    let original = rig.marked_copy_on("parent").await;
    rig.close_row_and_edge(&original, Some(WorkEdgeKind::AttachedTo))
        .await;
    let agent = rig.pinned_to("parent").await;
    let (card, lines) = logged_while(agent.run_card_get(get_card("parent"))).await;
    assert_sealed_and_logged(card.expect_err("the original's row"), &lines, &original);
}

/// A damaged current receipt must seal pending even when its stage leaves the item due.
#[tokio::test]
async fn a_receipt_closed_under_receipt_of_seals_pending() {
    const AGENT: &str = "agent-a";
    let rig = Rig::new().await;
    let work = rig.work();
    let item = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "for-the-agent".into(),
                author: Author::new(ORCH).expect("author"),
                body: "read this".into(),
                to: vec![AGENT.into()],
            },
            &[(
                WorkEdgeKind::On,
                work.id_for(WorkNodeKind::Card, "parent").expect("id"),
            )],
        )
        .await
        .expect("item");
    let receipt = work
        .record_receipt(
            &item.id,
            &Author::new(AGENT).expect("author"),
            hylla_work::ReceiptStage::Delivered,
        )
        .await
        .expect("receipt")
        .node
        .id
        .to_string();
    rig.damage(&format!(
        "UPDATE work_current_receipts SET at = 'not-a-time' WHERE id = '{receipt}'"
    ));
    let agent =
        rig.pinned_to("parent")
            .await
            .with_board_channel(crate::board_channel::BoardChannel::new(
                std::time::Duration::from_millis(1),
                Author::new(AGENT).expect("author"),
                Some("parent".to_owned()),
            ));
    let (read, lines) = logged_while(agent.run_board_pending(BoardPendingParams::default())).await;
    assert_sealed_and_logged(read.expect_err("the receipt's row"), &lines, &receipt);
}

#[tokio::test]
async fn a_thread_row_closed_under_on_seals_the_whole_board_read() {
    let rig = Rig::new().await;
    rig.close_row(&rig.comment).await;
    let (read, lines) = logged_while(rig.server.run_board_get(BoardGetParams::default())).await;
    assert_sealed_and_logged(read.expect_err("the comment's row"), &lines, &rig.comment);
}

/// An archived card takes no place in its column, so a read or a placed move beside
/// it does not read its thread and damage there stops neither. A read naming it reads
/// that thread, and so does a facts read of it.
#[tokio::test]
async fn an_archived_card_with_a_thread_row_closed_stops_only_the_reads_of_it() {
    let rig = Rig::new().await;
    rig.server
        .run_card_archive(
            "hylla_card_archive",
            true,
            CardArchiveParams {
                card_key: "parent".into(),
                author: ORCH.into(),
                archive_reach: None,
            },
        )
        .await
        .expect("archive");
    rig.close_row(&rig.comment).await;
    let parent = rig.id_of("parent");
    let shown = rig.board_json(named(&["other"])).await;
    assert_eq!(shown["cards"][0]["card_id"], "other", "{shown}");
    rig.server
        .run_card_move(move_to("other", "backlog", Some(0)))
        .await
        .expect("a place in the column it sits in");
    let (read, lines) = logged_while(rig.server.run_board_get(BoardGetParams {
        include_archived: true,
        ..named(&["parent"])
    }))
    .await;
    assert_sealed_and_logged(read.expect_err("its own thread"), &lines, &parent);
    let work = rig.work();
    let at = work.high_water().await.expect("pin");
    let facts = work
        .card_facts_starting_at("", at)
        .await
        .expect_err("a facts read of it");
    assert!(
        matches!(&facts, WorkError::Corrupt { id, .. } if id.as_str() == parent),
        "{facts:?}"
    );
}

// ------------------------------------------------------------- a name the store holds

/// A key no caller chose: the refusal that teaches a caller to name a key would
/// quote the row, so the read seals it as the damage it is.
#[tokio::test]
async fn a_stored_card_key_shaped_like_an_id_seals_an_entry_read() {
    let rig = Rig::new().await;
    let bad = rig.id_of("parent");
    let shaped = rig.id_of("elsewhere");
    rig.damage(&format!(
        "UPDATE nodes SET name = '{shaped}' WHERE node_id = '{bad}'"
    ));
    let own = rig.pinned_to("parent").await;
    for server in [&rig.server, &own] {
        let (read, lines) =
            logged_while(server.run_board_entry_get(read_entry(&rig.comment))).await;
        assert_sealed(read.expect_err("the stored key"), &[&bad, &shaped]);
        assert_logged(&lines, &bad);
    }
}

#[tokio::test]
async fn a_stored_card_key_shaped_like_an_id_seals_a_children_read() {
    let rig = Rig::new().await;
    let bad = rig.id_of("child");
    let shaped = rig.id_of("elsewhere");
    rig.damage(&format!(
        "UPDATE nodes SET name = '{shaped}' WHERE node_id = '{bad}'"
    ));
    let own = rig.pinned_to("parent").await;
    for server in [&rig.server, &own] {
        let (read, lines) = logged_while(server.run_card_children(children_of("parent"))).await;
        assert_sealed(read.expect_err("the stored key"), &[&bad, &shaped]);
        assert_logged(&lines, &bad);
    }
}

#[tokio::test]
async fn a_stored_card_key_shaped_like_an_id_seals_a_link_to_a_comment_on_it() {
    let rig = Rig::new().await;
    let bad = rig.id_of("parent");
    let shaped = rig.id_of("elsewhere");
    rig.damage(&format!(
        "UPDATE nodes SET name = '{shaped}' WHERE node_id = '{bad}'"
    ));
    let (linked, lines) = logged_while(rig.server.run_card_comment(note_params(
        "other",
        "[x](./ref/s)",
        vec![LinkWire {
            key: "s".into(),
            target: LinkTargetWire::Comment {
                node_id: rig.comment.clone(),
            },
        }],
    )))
    .await;
    assert_sealed(linked.expect_err("the stored key"), &[&bad, &shaped]);
    assert_logged(&lines, &bad);
}

#[tokio::test]
async fn a_stored_card_key_shaped_like_an_id_seals_an_answer_to_a_question_on_it() {
    let rig = Rig::new().await;
    let question = rig.question_on("parent").await;
    let bad = rig.id_of("parent");
    let shaped = rig.id_of("elsewhere");
    rig.damage(&format!(
        "UPDATE nodes SET name = '{shaped}' WHERE node_id = '{bad}'"
    ));
    let (answered, lines) =
        logged_while(rig.server.run_question_answer(answer_to(&question))).await;
    assert_sealed(answered.expect_err("the stored key"), &[&bad, &shaped]);
    assert_logged(&lines, &bad);
}

/// A name a caller gives keeps its refusal; the same name read from a row is damage.
#[tokio::test]
async fn a_question_name_that_makes_no_answer_id_is_damage_and_not_a_callers_mistake() {
    const NAME: &str = "bad/name";
    let rig = Rig::new().await;
    let elsewhere = rig.note_on("other", "my note", Vec::new()).await;
    // A settings request refuses a written answer before its name is read, so the
    // answer route takes a plain question.
    let plain = rig.question_on("other").await;
    rig.damage(&format!(
        "UPDATE nodes SET name = '{NAME}' WHERE node_id = '{plain}'"
    ));
    let (answered, lines) = logged_while(rig.server.run_question_answer(answer_to(&plain))).await;
    assert_sealed(answered.expect_err("the stored name"), &[&plain, NAME]);
    assert_logged(&lines, &plain);
    let (question, _) = rig.decided_question("parent").await;
    rig.damage(&format!(
        "UPDATE nodes SET name = '{NAME}' WHERE node_id = '{question}'"
    ));
    let agent = rig.pinned_with_settings("other").await;
    let (read, lines) = logged_while(agent.run_board_entry_get(read_entry(&elsewhere))).await;
    assert_sealed(read.expect_err("the stored name"), &[&question, NAME]);
    assert_logged(&lines, &question);
    let given = rig.work().id_for(WorkNodeKind::Answer, NAME);
    assert!(
        matches!(given, Err(WorkError::InvalidKey { .. })),
        "{given:?}"
    );
}

// ----------------------------------------------------- a missing key, named by a caller

fn code_of<T>(answer: Result<T, CardToolError>) -> &'static str {
    match answer {
        Ok(_) => "no refusal",
        Err(err) => err.code(),
    }
}

/// A caller who names what is not there can act on being told so, and the id is
/// its own, so each route answers in its own typed words. Sealing a missing row
/// at [`CardToolError::work`] must reach none of them: the sealed code differs
/// from every code here, and a sealed reply logs a line none of these may log.
#[tokio::test]
async fn a_missing_key_or_id_gets_its_typed_answer_on_every_route() {
    const MISSING: &str = "no-such-card";
    const NOT_FOUND: &str = "card-not-found";
    let rig = Rig::new().await;
    let orch = &rig.server;
    let work = rig.work();
    let missing = |kind| work.id_for(kind, "no-such-row").expect("id").to_string();
    let channel = |author: &str, card: Option<&str>| {
        crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(author).expect("author"),
            card.map(str::to_owned),
        )
    };
    let listening = orch.clone().with_board_channel(channel(ORCH, None));
    let agent = rig
        .pinned_with_settings(MISSING)
        .await
        .with_board_channel(channel("agent-a", Some(MISSING)));
    // On a card that is there, so the call gets as far as what else it names.
    let own = rig.pinned_with_settings("parent").await;
    let question = rig.question_on("parent").await;
    let ack = |card: &str, item: String| CardAckParams {
        card_key: card.into(),
        item_id: item,
    };
    let (seen, lines) = logged_while(async {
        let mut seen: Vec<(String, &'static str, &'static str)> = Vec::new();
        let mut saw = |route: &str, expected: &'static str, actual: &'static str| {
            seen.push((route.to_owned(), expected, actual));
        };

        // Reads, as the orchestrator and as the agent pinned to the key.
        saw(
            "card_get",
            NOT_FOUND,
            code_of(orch.run_card_get(get_card(MISSING)).await),
        );
        saw(
            "card_get agent",
            NOT_FOUND,
            code_of(agent.run_card_get(get_card(MISSING)).await),
        );
        saw(
            "card_children",
            NOT_FOUND,
            code_of(orch.run_card_children(children_of(MISSING)).await),
        );
        saw(
            "card_children agent",
            NOT_FOUND,
            code_of(agent.run_card_children(children_of(MISSING)).await),
        );
        saw(
            "board_get named",
            NOT_FOUND,
            code_of(orch.run_board_get(named(&[MISSING])).await),
        );
        saw(
            "card_history",
            NOT_FOUND,
            code_of(
                orch.run_card_history(CardHistoryParams {
                    card_key: MISSING.into(),
                })
                .await,
            ),
        );
        for kind in [
            WorkNodeKind::Comment,
            WorkNodeKind::Question,
            WorkNodeKind::Answer,
            WorkNodeKind::Outcome,
        ] {
            let id = missing(kind);
            saw(
                "board_entry_get",
                "entry-not-found",
                code_of(orch.run_board_entry_get(read_entry(&id)).await),
            );
            saw(
                "board_entry_get agent",
                "entry-not-found",
                code_of(agent.run_board_entry_get(read_entry(&id)).await),
            );
        }

        // Notes, as the orchestrator and as the agent pinned to the key.
        saw(
            "card_comment",
            NOT_FOUND,
            code_of(
                orch.run_card_comment(note_params(MISSING, "b", Vec::new()))
                    .await,
            ),
        );
        saw(
            "card_comment agent",
            NOT_FOUND,
            code_of(
                agent
                    .run_card_comment(CardCommentParams {
                        body: "b".into(),
                        ..CardCommentParams::default()
                    })
                    .await,
            ),
        );
        saw(
            "card_outcome",
            NOT_FOUND,
            code_of(
                orch.run_card_note(
                    "hylla_card_outcome",
                    WorkNodeKind::Outcome,
                    CardNoteParams {
                        card_key: Some(MISSING.into()),
                        author: Some(ORCH.into()),
                        body: "b".into(),
                        ..CardNoteParams::default()
                    },
                )
                .await,
            ),
        );
        saw(
            "card_outcome agent",
            NOT_FOUND,
            code_of(
                agent
                    .run_card_note(
                        "hylla_card_outcome",
                        WorkNodeKind::Outcome,
                        CardNoteParams {
                            body: "b".into(),
                            ..CardNoteParams::default()
                        },
                    )
                    .await,
            ),
        );
        saw(
            "card_ask agent",
            NOT_FOUND,
            code_of(
                agent
                    .run_card_ask(CardWriteParams {
                        card_id: MISSING.into(),
                        agent_id: "agent-a".into(),
                        body: "b".into(),
                        links: Vec::new(),
                    })
                    .await,
            ),
        );
        saw(
            "card_batch agent",
            NOT_FOUND,
            code_of(
                agent
                    .run_card_batch(CardBatchParams {
                        card_id: MISSING.into(),
                        agent_id: "agent-a".into(),
                        items: vec![CardBatchItem::Comment {
                            body: "b".into(),
                            links: Vec::new(),
                        }],
                    })
                    .await,
            ),
        );

        // Board writes.
        saw(
            "card_move",
            NOT_FOUND,
            code_of(orch.run_card_move(move_to(MISSING, "ready", None)).await),
        );
        for (tool, archived) in [
            ("hylla_card_archive", true),
            ("hylla_card_unarchive", false),
        ] {
            saw(
                tool,
                NOT_FOUND,
                code_of(
                    orch.run_card_archive(
                        tool,
                        archived,
                        CardArchiveParams {
                            card_key: MISSING.into(),
                            author: ORCH.into(),
                            archive_reach: None,
                        },
                    )
                    .await,
                ),
            );
        }
        saw(
            "card_pin",
            NOT_FOUND,
            code_of(
                orch.run_card_pin(CardPinParams {
                    card_key: MISSING.into(),
                    author: ORCH.into(),
                    pinned: true,
                })
                .await,
            ),
        );
        saw(
            "card_edit",
            NOT_FOUND,
            code_of(
                orch.run_card_edit(CardEditParams {
                    card_key: MISSING.into(),
                    author: ORCH.into(),
                    version: None,
                    title: Some("t".into()),
                    body: None,
                    links: None,
                    to: None,
                    editors: None,
                })
                .await,
            ),
        );
        saw(
            "card_style",
            NOT_FOUND,
            code_of(
                orch.run_card_style(CardStyleParams {
                    card_key: MISSING.into(),
                    author: ORCH.into(),
                    kind: None,
                    colour: None,
                })
                .await,
            ),
        );
        let reparent = |card: &str, parent: &str| CardReparentParams {
            card_key: card.into(),
            author: ORCH.into(),
            parent_card_key: parent.into(),
            version: None,
        };
        saw(
            "card_reparent card",
            NOT_FOUND,
            code_of(orch.run_card_reparent(reparent(MISSING, "")).await),
        );
        saw(
            "card_reparent parent",
            NOT_FOUND,
            code_of(orch.run_card_reparent(reparent("other", MISSING)).await),
        );
        saw(
            "card_delete",
            NOT_FOUND,
            code_of(
                orch.run_card_delete(CardDeleteParams {
                    card_key: MISSING.into(),
                    version: "any".into(),
                    thread: Vec::new(),
                })
                .await,
            ),
        );
        saw(
            "board_column_change",
            "not-approved",
            code_of(
                orch.run_board_column_change(BoardColumnChangeParams {
                    change: ColumnChangeWire::Hide {
                        name: "ready".into(),
                    },
                    approved_by: missing(WorkNodeKind::Answer),
                    author: ORCH.into(),
                })
                .await,
            ),
        );

        // Writes naming something besides the card.
        saw(
            "question_ask",
            NOT_FOUND,
            code_of(
                orch.run_question_ask(QuestionAskParams {
                    card_id: MISSING.into(),
                    author: ORCH.into(),
                    title: "t".into(),
                    body: "b".into(),
                    ..QuestionAskParams::default()
                })
                .await,
            ),
        );
        saw(
            "question_answer",
            "question-not-found",
            code_of(
                orch.run_question_answer(QuestionAnswerParams {
                    question_id: missing(WorkNodeKind::Question),
                    author: ORCH.into(),
                    body: "b".into(),
                    follow_up: None,
                    links: Vec::new(),
                })
                .await,
            ),
        );
        let attach = |card: &str, target: Option<String>| CardAttachParams {
            card_key: card.into(),
            target_id: target,
            author: ORCH.into(),
            paths: vec!["/no/such/file".into()],
        };
        saw(
            "card_attach card",
            NOT_FOUND,
            code_of(orch.run_card_attach(attach(MISSING, None)).await),
        );
        saw(
            "card_attach target",
            "attachment-target-invalid",
            code_of(
                orch.run_card_attach(attach("parent", Some(missing(WorkNodeKind::Comment))))
                    .await,
            ),
        );
        saw(
            "card_create parent",
            "parent-not-found",
            code_of(
                orch.run_card_create(create("fresh", "backlog", Some(MISSING)))
                    .await,
            ),
        );
        saw(
            "card_create work_refs",
            "ref-not-found",
            code_of(
                orch.run_card_create(CardCreateParams {
                    work_refs: vec![missing(WorkNodeKind::Card)],
                    ..create("fresh", "backlog", None)
                })
                .await,
            ),
        );
        let link = |target| LinkWire {
            key: "s".into(),
            target,
        };
        saw(
            "link to a card",
            NOT_FOUND,
            code_of(
                orch.run_card_comment(note_params(
                    "parent",
                    "[x](./ref/s)",
                    vec![link(LinkTargetWire::Card {
                        card_id: MISSING.into(),
                    })],
                ))
                .await,
            ),
        );
        saw(
            "link to a comment",
            "link-invalid",
            code_of(
                orch.run_card_comment(note_params(
                    "parent",
                    "[x](./ref/s)",
                    vec![link(LinkTargetWire::Comment {
                        node_id: missing(WorkNodeKind::Comment),
                    })],
                ))
                .await,
            ),
        );
        let to_card = || {
            vec![link(LinkTargetWire::Card {
                card_id: MISSING.into(),
            })]
        };
        let to_comment = || {
            vec![link(LinkTargetWire::Comment {
                node_id: missing(WorkNodeKind::Comment),
            })]
        };
        let work_ref = || vec![missing(WorkNodeKind::Card)];
        saw(
            "question_ask work_refs",
            "ref-not-found",
            code_of(
                orch.run_question_ask(QuestionAskParams {
                    card_id: "parent".into(),
                    author: ORCH.into(),
                    title: "t".into(),
                    body: "b".into(),
                    work_refs: work_ref(),
                    ..QuestionAskParams::default()
                })
                .await,
            ),
        );
        saw(
            "question_answer follow_up work_refs",
            "ref-not-found",
            code_of(
                orch.run_question_answer(QuestionAnswerParams {
                    follow_up: Some(FollowUpParams {
                        title: "f".into(),
                        refs: Vec::new(),
                        work_refs: work_ref(),
                    }),
                    ..answer_to(&question)
                })
                .await,
            ),
        );
        for (route, expected, links) in [
            ("question_answer link to a card", NOT_FOUND, to_card()),
            (
                "question_answer link to a comment",
                "link-invalid",
                to_comment(),
            ),
        ] {
            let answer = orch
                .run_question_answer(QuestionAnswerParams {
                    links,
                    ..answer_to(&question)
                })
                .await;
            saw(route, expected, code_of(answer));
        }
        for (route, expected, links) in [
            ("card_edit link to a card", NOT_FOUND, to_card()),
            ("card_edit link to a comment", "link-invalid", to_comment()),
        ] {
            let answer = orch
                .run_card_edit(CardEditParams {
                    card_key: "parent".into(),
                    author: ORCH.into(),
                    version: None,
                    title: None,
                    body: None,
                    links: Some(links),
                    to: None,
                    editors: None,
                })
                .await;
            saw(route, expected, code_of(answer));
        }
        // An agent's link to a card it is not pinned to is a pin refusal whether or
        // not the card is there, so only its link to a comment can be missing.
        saw(
            "card_ask link to a comment",
            "link-invalid",
            code_of(
                own.run_card_ask(CardWriteParams {
                    card_id: "parent".into(),
                    agent_id: "agent-a".into(),
                    body: "b".into(),
                    links: to_comment(),
                })
                .await,
            ),
        );
        saw(
            "card_batch link to a comment",
            "link-invalid",
            code_of(
                own.run_card_batch(CardBatchParams {
                    card_id: "parent".into(),
                    agent_id: "agent-a".into(),
                    items: vec![CardBatchItem::Comment {
                        body: "b".into(),
                        links: to_comment(),
                    }],
                })
                .await,
            ),
        );

        // Acknowledgements take a channel.
        let item = missing(WorkNodeKind::Comment);
        saw(
            "card_ack card",
            NOT_FOUND,
            code_of(listening.run_card_ack(ack(MISSING, item.clone())).await),
        );
        saw(
            "card_ack agent",
            NOT_FOUND,
            code_of(agent.run_card_ack(ack(MISSING, item.clone())).await),
        );
        saw(
            "card_ack item",
            "item-not-on-card",
            code_of(listening.run_card_ack(ack("parent", item.clone())).await),
        );
        saw(
            "card_ack_batch card",
            NOT_FOUND,
            code_of(
                listening
                    .run_card_ack_batch(CardAckBatchParams {
                        items: vec![ack(MISSING, item.clone())],
                    })
                    .await,
            ),
        );
        saw(
            "card_ack_batch item",
            "item-not-on-card",
            code_of(
                listening
                    .run_card_ack_batch(CardAckBatchParams {
                        items: vec![ack("parent", item.clone())],
                    })
                    .await,
            ),
        );

        // Every kind of batch item, stopped when it is planned.
        let batch_create = |work_refs: Vec<String>, links: Vec<LinkWire>| BoardBatchItem::Create {
            card_key: Some("fresh".into()),
            column: "backlog".into(),
            title: "t".into(),
            body: "b".into(),
            refs: Vec::new(),
            work_refs,
            parent_card_key: None,
            to: Vec::new(),
            links,
        };
        let batch_ask = |work_refs: Vec<String>, links: Vec<LinkWire>| BoardBatchItem::Ask {
            card_key: "parent".into(),
            title: "t".into(),
            body: "b".into(),
            refs: Vec::new(),
            work_refs,
            to: Vec::new(),
            links,
        };
        for (route, expected, item) in [
            (
                "board_batch create",
                "parent-not-found",
                BoardBatchItem::Create {
                    card_key: Some("fresh".into()),
                    column: "backlog".into(),
                    title: "t".into(),
                    body: "b".into(),
                    refs: Vec::new(),
                    work_refs: Vec::new(),
                    parent_card_key: Some(MISSING.into()),
                    to: Vec::new(),
                    links: Vec::new(),
                },
            ),
            (
                "board_batch move",
                NOT_FOUND,
                BoardBatchItem::Move {
                    card_key: MISSING.into(),
                    column: "ready".into(),
                    position: None,
                },
            ),
            (
                "board_batch archive",
                NOT_FOUND,
                BoardBatchItem::Archive {
                    card_key: MISSING.into(),
                },
            ),
            (
                "board_batch unarchive",
                NOT_FOUND,
                BoardBatchItem::Unarchive {
                    card_key: MISSING.into(),
                },
            ),
            (
                "board_batch ask",
                NOT_FOUND,
                BoardBatchItem::Ask {
                    card_key: MISSING.into(),
                    title: "t".into(),
                    body: "b".into(),
                    refs: Vec::new(),
                    work_refs: Vec::new(),
                    to: Vec::new(),
                    links: Vec::new(),
                },
            ),
            (
                "board_batch comment",
                NOT_FOUND,
                BoardBatchItem::Comment {
                    card_key: MISSING.into(),
                    body: "b".into(),
                    escalate: false,
                    label: None,
                    notify: Some(false),
                    to: Vec::new(),
                    links: Vec::new(),
                },
            ),
            (
                "board_batch outcome",
                NOT_FOUND,
                BoardBatchItem::Outcome {
                    card_key: MISSING.into(),
                    body: "b".into(),
                    label: None,
                    links: Vec::new(),
                },
            ),
            (
                "board_batch attach",
                NOT_FOUND,
                BoardBatchItem::Attach {
                    card_key: MISSING.into(),
                    target_id: None,
                    paths: vec!["/no/such/file".into()],
                },
            ),
            (
                "board_batch attach target",
                "attachment-target-invalid",
                BoardBatchItem::Attach {
                    card_key: "parent".into(),
                    target_id: Some(missing(WorkNodeKind::Comment)),
                    paths: vec!["/no/such/file".into()],
                },
            ),
            (
                "board_batch create work_refs",
                "ref-not-found",
                batch_create(work_ref(), Vec::new()),
            ),
            (
                "board_batch create link to a card",
                NOT_FOUND,
                batch_create(Vec::new(), to_card()),
            ),
            (
                "board_batch create link to a comment",
                "link-invalid",
                batch_create(Vec::new(), to_comment()),
            ),
            (
                "board_batch ask work_refs",
                "ref-not-found",
                batch_ask(work_ref(), Vec::new()),
            ),
            (
                "board_batch ask link to a card",
                NOT_FOUND,
                batch_ask(Vec::new(), to_card()),
            ),
            (
                "board_batch ask link to a comment",
                "link-invalid",
                batch_ask(Vec::new(), to_comment()),
            ),
        ] {
            let answer = orch
                .run_board_batch(BoardBatchParams {
                    author: ORCH.into(),
                    items: vec![item],
                })
                .await;
            saw(route, expected, code_of(answer));
        }
        seen
    })
    .await;
    for (route, expected, actual) in &seen {
        assert_eq!(actual, expected, "{route}");
    }
    assert!(
        !lines.iter().any(|line| line.contains(BOARD_DATA_FAILED)),
        "a missing key was sealed: {lines:?}"
    );
}

/// The agent's own card made after the pin is in no view of this read, though
/// the card lookup reads now and finds it, so the read says it is not there yet.
#[tokio::test]
async fn a_card_made_after_the_pin_reads_as_not_found_for_its_agent() {
    let rig = Rig::new().await;
    let agent = rig.pinned_to("late").await;
    let rival = rig.server.clone();
    arm(&rig.faulty.after_card_facts, async move {
        rival
            .run_card_create(create("late", "backlog", None))
            .await
            .expect("the rival lands");
    });
    let read = agent.run_card_get(get_card("late")).await;
    assert!(
        rig.faulty.after_card_facts.lock().expect("hook").is_none(),
        "the card was never made"
    );
    assert_eq!(code_of(read), "card-not-found");
    agent
        .run_card_get(get_card("late"))
        .await
        .expect("the next read finds it");
}

// ---------------------------------------------------- a decision before the checks

/// A question that cannot decode, read where the decisions are: before reach and
/// sight, so an agent pinned to another card reaches it.
#[tokio::test]
async fn a_bad_question_with_a_decision_ahead_tells_an_agent_elsewhere_nothing() {
    let rig = Rig::new().await;
    let elsewhere = rig.note_on("other", "my note", Vec::new()).await;
    let (question, _) = rig.decided_question("parent").await;
    rig.corrupt(&question).await;
    let agent = rig.pinned_with_settings("other").await;
    let (entry, lines) = logged_while(agent.run_board_entry_get(read_entry(&elsewhere))).await;
    assert_sealed_and_logged_as_bad(
        entry.expect_err("the decisions read decodes the question"),
        &lines,
        &question,
        &["parent"],
    );
    let (children, lines) = logged_while(agent.run_card_children(children_of("other"))).await;
    assert_sealed_and_logged_as_bad(
        children.expect_err("the decisions read decodes the question"),
        &lines,
        &question,
        &["parent"],
    );
}

/// A decision's row in `settings.db` quotes what it holds when it cannot be read,
/// and it is read before reach and sight too.
#[tokio::test]
async fn a_bad_decision_row_tells_an_agent_elsewhere_nothing() {
    let rig = Rig::new().await;
    let elsewhere = rig.note_on("other", "my note", Vec::new()).await;
    rig.decided_ahead("parent").await;
    assert_eq!(
        hylla_test_support::sqlite_fault::damage_with(
            rig.settings_path.as_std_path(),
            "UPDATE settings_decisions SET recipients = '[1]'",
        ),
        1,
        "one decision to damage"
    );
    let agent = rig.pinned_with_settings("other").await;
    let (entry, lines) = logged_while(agent.run_board_entry_get(read_entry(&elsewhere))).await;
    assert_sealed(
        entry.expect_err("the decisions read reads the decision"),
        &["settings_decisions", "invalid type"],
    );
    assert_logged(&lines, "invalid type");
}

/// A work id says its kind, so a card's id is refused before anything is read: the same
/// damage that stops the read of a real entry cannot change this answer.
#[tokio::test]
async fn an_id_of_no_entry_kind_is_refused_before_a_bad_decision_row_is_read() {
    let rig = Rig::new().await;
    rig.decided_ahead("parent").await;
    assert_eq!(
        hylla_test_support::sqlite_fault::damage_with(
            rig.settings_path.as_std_path(),
            "UPDATE settings_decisions SET recipients = '[1]'",
        ),
        1,
        "one decision to damage"
    );
    let agent = rig.pinned_with_settings("other").await;
    let card = rig.id_of("other");
    let refused = agent.run_board_entry_get(read_entry(&card)).await;
    assert_eq!(
        code_of(refused),
        "entry-not-found",
        "a card's id names no entry"
    );
}

// ------------------------------------------------------- children, row states

/// Closing a child's row alone leaves an edge that says it is still there, so
/// the read must not answer as if the card simply had fewer children.
#[tokio::test]
async fn a_child_row_closed_under_an_open_edge_fails_the_read_for_a_caller_allowed_the_card() {
    let rig = Rig::new().await;
    let child = rig.id_of("child");
    rig.close_row(&child).await;
    let own = rig.pinned_to("parent").await;
    for server in [&rig.server, &own] {
        let (read, lines) = logged_while(server.run_card_children(children_of("parent"))).await;
        assert_sealed_and_logged(
            read.expect_err("a dangling child must fail the read"),
            &lines,
            &child,
        );
    }
}

/// A real delete closes the edge too, so it is no failure.
#[tokio::test]
async fn a_deleted_child_leaves_the_list_with_no_failure() {
    let rig = Rig::new().await;
    let board = rig.whole_board().await;
    let version = card_in(&board, "child")["version"]
        .as_str()
        .expect("version")
        .to_owned();
    rig.server
        .run_card_delete(CardDeleteParams {
            card_key: "child".into(),
            version,
            thread: Vec::new(),
        })
        .await
        .expect("delete");
    let children = rig
        .server
        .run_card_children(children_of("parent"))
        .await
        .expect("children");
    assert_eq!(children.total, 0);
}

/// One pin means the delete is either all there or not there. This delete lands before
/// the pin; [`a_children_read_holds_one_pin_against_a_write_landing_during_it`] is the
/// write above it.
#[tokio::test]
async fn a_parent_deleted_during_the_children_call_reads_as_not_found() {
    let rig = Rig::new().await;
    rig.card("solo", "backlog", None).await;
    let board = rig.whole_board().await;
    let version = card_in(&board, "solo")["version"]
        .as_str()
        .expect("version")
        .to_owned();
    let rival = rig.server.clone();
    arm(&rig.faulty.at_high_water, async move {
        rival
            .run_card_delete(CardDeleteParams {
                card_key: "solo".into(),
                version,
                thread: Vec::new(),
            })
            .await
            .expect("the delete lands");
    });
    let read = rig.server.run_card_children(children_of("solo")).await;
    assert!(
        rig.faulty.at_high_water.lock().expect("hook").is_none(),
        "the delete never ran"
    );
    match read {
        Err(err) => assert_eq!(err.code(), "card-not-found", "{err:?}"),
        Ok(children) => panic!("a deleted card has no empty list: {children:?}"),
    }
}

/// An agent's name reaches no read before the card's own row does, so a parent with no
/// row at the pin is no card, never a card with no children.
#[tokio::test]
async fn an_agent_naming_a_card_with_no_row_at_the_pin_reads_as_not_found() {
    let rig = Rig::new().await;
    let agent = rig.pinned_to("not-made-yet").await;
    match agent.run_card_children(children_of("not-made-yet")).await {
        Err(err) => assert_eq!(err.code(), "card-not-found", "{err:?}"),
        Ok(children) => panic!("a card with no row has no empty list: {children:?}"),
    }
}

/// A child added above the pin is not in this read, and is in the next.
#[tokio::test]
async fn a_children_read_holds_one_pin_against_a_write_landing_during_it() {
    let rig = Rig::new().await;
    let rival = rig.server.clone();
    arm(&rig.faulty.after_high_water, async move {
        rival
            .run_card_create(create("late-child", "backlog", Some("parent")))
            .await
            .expect("the rival lands");
    });
    let first = rig
        .server
        .run_card_children(children_of("parent"))
        .await
        .expect("children");
    assert!(
        rig.faulty.after_high_water.lock().expect("hook").is_none(),
        "the rival never ran"
    );
    assert_eq!(first.total, 1, "{first:?}");
    let later = rig
        .server
        .run_card_children(children_of("parent"))
        .await
        .expect("children");
    assert_eq!(later.total, 2, "{later:?}");
}

/// An answer landing above the pin is not in this read of its question, which still
/// reads open, and is in the next.
#[tokio::test]
async fn an_entry_read_holds_one_pin_against_a_write_landing_during_it() {
    let rig = Rig::new().await;
    let question = rig.question_on("parent").await;
    let rival = rig.server.clone();
    let asked = question.clone();
    arm(&rig.faulty.after_high_water, async move {
        rival
            .run_question_answer(answer_to(&asked))
            .await
            .expect("the rival lands");
    });
    let first = rig
        .server
        .run_board_entry_get(read_entry(&question))
        .await
        .expect("the question");
    assert!(
        rig.faulty.after_high_water.lock().expect("hook").is_none(),
        "the rival never ran"
    );
    assert_eq!(first.entry.open, Some(true), "{first:?}");
    assert!(first.entry.answer_ids.is_empty(), "{first:?}");
    let later = rig
        .server
        .run_board_entry_get(read_entry(&question))
        .await
        .expect("the question");
    assert_eq!(later.entry.open, Some(false), "{later:?}");
    assert_eq!(later.entry.answer_ids.len(), 1, "{later:?}");
}

#[tokio::test]
async fn children_come_in_the_order_they_came_under_the_card_not_id_order() {
    let rig = Rig::new().await;
    rig.card("solo", "backlog", None).await;
    let came = ["zz-first", "mm-second", "aa-third"];
    for key in came {
        rig.card(key, "backlog", Some("solo")).await;
    }
    let all = rig
        .server
        .run_card_children(children_of("solo"))
        .await
        .expect("children");
    let keys: Vec<&str> = all.children.iter().map(|c| c.card_id.as_str()).collect();
    assert_eq!(keys, came);
    let mut cursor = None;
    for key in came {
        let page = rig
            .server
            .run_card_children(CardChildrenParams {
                card_key: "solo".into(),
                limit: Some(1),
                cursor,
            })
            .await
            .expect("page");
        assert_eq!(page.children[0].card_id, key);
        cursor = page.next_cursor;
    }
    assert_eq!(cursor, None, "the last page says it is the last");
}

// ------------------------------------------------- a bare key several entries hold

impl Rig {
    async fn comment_keyed(&self, key: &str, card: &str) -> String {
        let work = self.work();
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: key.into(),
                author: Author::new(ORCH).expect("author"),
                body: format!("comment {key}"),
                to: Vec::new(),
            },
            &[(
                WorkEdgeKind::On,
                work.id_for(WorkNodeKind::Card, card).expect("id"),
            )],
        )
        .await
        .expect("comment")
        .id
        .to_string()
    }

    async fn question_keyed(&self, key: &str, card: &str) -> WorkNode {
        let work = self.work();
        work.ask(
            &work.id_for(WorkNodeKind::Card, card).expect("id"),
            hylla_work::NewQuestion {
                key: key.into(),
                author: Author::new(ORCH).expect("author"),
                title: "Which?".into(),
                body: format!("question {key}"),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            self.server
                .limits_for("hylla_question_ask")
                .expect("limits"),
            &[],
        )
        .await
        .expect("question")
    }
}

/// Node ids hold a kind, so a comment and a question may share a key. MCP writes mint
/// their keys, so only another writer of the store can make such a pair, and a read
/// by that key must not pick one of them by the order kinds are tried in.
#[tokio::test]
async fn a_bare_key_two_kinds_share_is_refused_naming_them() {
    let rig = Rig::new().await;
    let comment = rig.comment_keyed("shared", "parent").await;
    let question = rig.question_keyed("shared", "other").await;

    let refused = rig.server.run_board_entry_get(read_entry("shared")).await;
    let Err(err) = refused else {
        panic!("a shared key must refuse: {refused:?}");
    };
    assert_eq!(err.code(), "entry-key-ambiguous", "{err:?}");
    let said = err.to_string();
    assert!(
        said.contains("comment") && said.contains("question"),
        "{said}"
    );
    assert!(
        said.contains(&comment) && said.contains(question.id.as_str()),
        "{said}"
    );

    let by_id = rig
        .server
        .run_board_entry_get(read_entry(&comment))
        .await
        .expect("the node id says which");
    assert_eq!(by_id.entry.entry.body, "comment shared");
}

/// Only what this caller may read counts, in both orders the kinds are tried. A
/// refusal saying a second kind holds the key would tell of a card out of sight.
#[tokio::test]
async fn a_key_shared_with_an_entry_out_of_sight_reads_the_one_in_sight() {
    let rig = Rig::new().await;
    rig.server
        .run_card_create(create("hidden", "ready", None))
        .await
        .expect("card");
    rig.question_keyed("flip", "parent").await;
    rig.comment_keyed("flip", "hidden").await;
    rig.comment_keyed("flop", "parent").await;
    rig.question_keyed("flop", "hidden").await;
    rig.question_keyed("gone", "hidden").await;
    rig.set_private("ready", true).await;

    let flip = rig
        .server
        .run_board_entry_get(read_entry("flip"))
        .await
        .expect("the question in sight");
    assert_eq!(flip.entry.entry.kind, "question");
    let flop = rig
        .server
        .run_board_entry_get(read_entry("flop"))
        .await
        .expect("the comment in sight");
    assert_eq!(flop.entry.entry.kind, "comment");
    let gone = rig.server.run_board_entry_get(read_entry("gone")).await;
    assert!(
        matches!(gone, Err(CardToolError::EntryNotFound { .. })),
        "{gone:?}"
    );
}

/// An answer always shares its question's key, so that pair is no guess: the key
/// reads the question, which names the answer. A third kind under the key refuses.
#[tokio::test]
async fn a_question_and_its_answer_read_as_the_question() {
    let rig = Rig::new().await;
    let question = rig.question_keyed("asked", "parent").await;
    let answer = rig
        .work()
        .answer(&question, Author::new(ORCH).expect("author"), "this one")
        .await
        .expect("answer");

    let read = rig
        .server
        .run_board_entry_get(read_entry("asked"))
        .await
        .expect("the question");
    assert_eq!(read.entry.entry.kind, "question");
    assert_eq!(read.entry.answer_ids, [answer.id.to_string()]);

    rig.comment_keyed("asked", "other").await;
    let Err(err) = rig.server.run_board_entry_get(read_entry("asked")).await else {
        panic!("a comment under the key too must refuse");
    };
    assert_eq!(err.code(), "entry-key-ambiguous", "{err:?}");
}

/// A run's card takes its column from its body on a paged listing too, and a column
/// turning private refuses the listing and leaves its cards out of the next.
#[tokio::test]
async fn a_run_card_in_a_private_column_is_out_of_a_listing() {
    let rig = Rig::new().await;
    rig.run_step("stepcard", "ready", None).await;
    let search = |listing: Option<String>| {
        rig.server
            .run_board_search(super::super::board_search::BoardSearchParams {
                listing,
                limit: Some(50),
                fields: Some(vec!["card_id".into(), "kind".into(), "column".into()]),
                ..Default::default()
            })
    };
    // No bulk read: the whole-board read makes one, and passes all of this too.
    let (first, bulk) = rig.counting(search(None)).await;
    let first = first.expect("a listing");
    assert_eq!(bulk, 0, "a page read the whole board");
    let row = first
        .cards
        .iter()
        .find(|row| row.card_id.as_deref() == Some("stepcard"))
        .expect("the run's card, while it is public");
    assert_eq!(row.kind.as_deref(), Some("run_step"));
    assert_eq!(row.column, Some(Some("ready".to_owned())));
    let token = first.listing.as_ref().expect("a listing").token.clone();

    rig.set_private("ready", true).await;
    assert!(search(Some(token)).await.is_err(), "the listing refuses");
    let after = search(None).await.expect("a new listing");
    assert!(
        after
            .cards
            .iter()
            .all(|row| row.card_id.as_deref() != Some("stepcard")),
        "out of the new listing"
    );
}

fn listing_params(asked: serde_json::Value) -> super::super::board_search::BoardSearchParams {
    serde_json::from_value(asked).expect("a well-shaped request")
}

/// A pinned agent's bare key reads only what its own card holds. The other card's
/// question under the key must not turn this read into a refusal that names it, and
/// that question's key alone reads as nothing there.
#[tokio::test]
async fn a_key_held_on_another_card_tells_a_pinned_agent_nothing() {
    let rig = Rig::new().await;
    let comment = rig.comment_keyed("shared-key", "parent").await;
    let question = rig.question_keyed("shared-key", "other").await;
    let lone = rig.question_keyed("lone-key", "other").await;
    let pinned = rig.pinned_to("parent").await;

    let read = pinned
        .run_board_entry_get(read_entry("shared-key"))
        .await
        .unwrap_or_else(|refused| {
            assert!(
                !refused.to_string().contains(question.id.as_str()),
                "the refusal named the other card's question: {refused}"
            );
            panic!("the comment on its own card must read: {refused}")
        });
    assert_eq!(read.entry.entry.node_id, comment);
    assert_eq!(read.entry.entry.kind, "comment");

    let refused = pinned.run_board_entry_get(read_entry("lone-key")).await;
    let Err(err) = refused else {
        panic!("a key held only on another card reads as nothing there");
    };
    assert!(
        matches!(err, CardToolError::EntryNotFound { .. }),
        "{err:?}"
    );
    assert!(!err.to_string().contains(lone.id.as_str()), "{err}");
}

/// A bare key is placed where a decision ahead leaves its card, as a read by id is. Each
/// way round, a holder counted by the column its row still says would change the answer:
/// a refusal naming the one going private, or nothing found for the one coming out.
#[tokio::test]
async fn a_key_held_on_a_card_a_decision_moves_is_placed_where_the_decision_leaves_it() {
    let rig = Rig::new().await;
    rig.question_keyed("moving-key", "parent").await;
    let elsewhere = rig.comment_keyed("moving-key", "other").await;
    rig.decided_ahead("parent").await;

    // The decision takes `parent` into a private column, out of the public one it sits in.
    rig.set_private("done", true).await;
    let read = rig
        .server
        .run_board_entry_get(read_entry("moving-key"))
        .await
        .expect("the comment in sight, and the card going private counts for nothing");
    assert_eq!(read.entry.entry.node_id, elsewhere);

    // The decision takes `parent` out of a private column; `other` stays in it.
    rig.set_private("done", false).await;
    rig.set_private("backlog", true).await;
    let read = rig
        .server
        .run_board_entry_get(read_entry("moving-key"))
        .await
        .expect("the question on the card the decision makes public");
    assert_eq!(read.entry.entry.kind, "question");
}

/// A listing fails on a bad row of any card, a private one's too, because each page
/// places every card. The reply must not name that card; the log must, for the person.
#[tokio::test]
async fn a_bad_private_card_row_is_named_only_in_the_log_on_a_listing() {
    let rig = Rig::new().await;
    rig.card("secret-row", "ready", None).await;
    rig.set_private("ready", true).await;
    let bad = rig.id_of("secret-row");
    rig.corrupt(&bad).await;

    let (read, lines) = logged_while(rig.server.run_board_search(listing_params(
        serde_json::json!({
            "limit": 50
        }),
    )))
    .await;
    let Err(err) = read else {
        panic!("a bad row must fail the listing");
    };
    let wire = serde_json::to_value(rmcp::ErrorData::from(err)).expect("wire json");
    assert_eq!(wire["code"], -32603, "{wire}");
    assert_eq!(
        wire["data"]["hylla_error"], "read-cannot-complete",
        "{wire}"
    );
    assert_says_board_data_failed(&wire);
    assert_no_row_text(&wire, &["secret-row"]);
    assert_logged(&lines, &bad);
}

/// A page's places read no thread, so damage in a thread fails only a page holding that
/// card. The page holding it still fails loud, and the facts read would fail them all.
#[tokio::test]
async fn a_page_reads_past_a_bad_thread_on_a_card_it_does_not_hold() {
    let rig = Rig::new().await;
    rig.close_row(&rig.comment).await;
    let first = rig
        .server
        .run_board_search(listing_params(serde_json::json!({"limit": 1})))
        .await
        .expect("the page holds `child`, and `parent`'s thread is not its to read");
    assert_eq!(first.cards[0].card_id.as_deref(), Some("child"));
    let token = first.listing.as_ref().expect("a listing").token.clone();
    let holding = rig
        .server
        .run_board_search(listing_params(serde_json::json!({
            "listing": token, "offset": 2, "limit": 1
        })))
        .await;
    let Err(err) = holding else {
        panic!("the page holding `parent` must fail loud");
    };
    let wire = serde_json::to_value(rmcp::ErrorData::from(err)).expect("wire json");
    assert_eq!(
        wire["data"]["hylla_error"], "read-cannot-complete",
        "{wire}"
    );
}

/// A filter on `waiting` asks it of the cards its columns keep, and of no other. Damage
/// on a thread outside them shows it: a read of every card's thread would fail on it.
#[tokio::test]
async fn a_waiting_filter_asks_only_the_cards_its_columns_keep() {
    let rig = Rig::new().await;
    rig.card("kept", "ready", None).await;
    rig.damage(&format!(
        "UPDATE edges SET from_id = 'hylla.work@main/nosuchkind/x' \
         WHERE relation_kind = 'on' AND from_id = '{}'",
        rig.comment
    ));
    let kept = rig
        .server
        .run_board_search(listing_params(serde_json::json!({
            "columns": ["ready"], "states": ["waiting"], "limit": 5
        })))
        .await
        .expect("`parent` is out of these columns, so its thread is not asked");
    assert!(kept.cards.is_empty());
    let holding = rig
        .server
        .run_board_search(listing_params(serde_json::json!({
            "columns": ["backlog"], "states": ["waiting"], "limit": 5
        })))
        .await;
    assert!(holding.is_err(), "control: the damage fails its own column");
}

// ---------------------------------------------- run cards hold their own column

#[tokio::test]
async fn a_run_card_in_a_private_column_is_no_child_and_its_entries_are_not_there() {
    let rig = Rig::new().await;
    rig.run_step("stepcard", "ready", Some("parent")).await;
    let work = rig.work();
    let step = work.id_for(WorkNodeKind::Card, "stepcard").expect("id");
    let note = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "step-note".into(),
                author: Author::new(ORCH).expect("author"),
                body: "on the step".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, step)],
        )
        .await
        .expect("comment")
        .id
        .to_string();
    let children = rig
        .server
        .run_card_children(children_of("parent"))
        .await
        .expect("children");
    assert_eq!(children.total, 2, "the step is a child while it is public");
    rig.server
        .run_board_entry_get(read_entry(&note))
        .await
        .expect("its entry reads while it is public");

    rig.set_private("ready", true).await;
    let children = rig
        .server
        .run_card_children(children_of("parent"))
        .await
        .expect("children");
    let keys: Vec<&str> = children
        .children
        .iter()
        .map(|c| c.card_id.as_str())
        .collect();
    assert_eq!(keys, ["child"]);
    assert_eq!(children.total, 1);
    let hidden = rig.server.run_board_entry_get(read_entry(&note)).await;
    assert!(
        matches!(hidden, Err(CardToolError::EntryNotFound { .. })),
        "{hidden:?}"
    );
}

#[tokio::test]
async fn a_named_read_places_a_run_card_in_the_column_its_body_holds() {
    let rig = Rig::new().await;
    rig.run_step("stepcard", "ready", None).await;
    let in_columns = |column: &str| BoardGetParams {
        columns: Some(vec![column.to_owned()]),
        ..named(&["stepcard"])
    };
    let shown = rig.board_json(in_columns("ready")).await;
    assert_eq!(shown["cards"][0]["card_id"], "stepcard", "{shown}");
    assert_eq!(shown["filtered"]["not_in_columns"], 0, "{shown}");
    let left = rig.board_json(in_columns("backlog")).await;
    assert_eq!(left["cards"].as_array().expect("cards").len(), 0, "{left}");
    assert_eq!(left["filtered"]["not_in_columns"], 1, "{left}");

    rig.set_private("ready", true).await;
    let hidden = rig
        .server
        .run_board_get(named(&["stepcard"]))
        .await
        .expect_err("a run card in a private column cannot be named");
    assert_eq!(hidden.code(), "card-not-found", "{hidden:?}");
}

// ----------------------------------------------------------- the named board read

/// Sight runs before naming: a private card cannot be named. Only the unnamed read
/// counts the board, and it counts no private card: the rig holds three in `backlog`.
#[tokio::test]
async fn a_named_read_neither_finds_nor_counts_a_card_in_a_private_column() {
    let rig = Rig::new().await;
    rig.card("public", "ready", None).await;
    rig.set_private("backlog", true).await;
    let hidden = rig
        .server
        .run_board_get(named(&["parent"]))
        .await
        .expect_err("a private card cannot be named");
    assert_eq!(hidden.code(), "card-not-found", "{hidden:?}");
    let shown = rig.board_json(named(&["public"])).await;
    assert_eq!(shown["cards"][0]["card_id"], "public", "{shown}");
    assert_no_board_counts(&shown);
    let whole = rig.whole_board().await;
    assert_eq!(whole["filtered"]["on_board"], 1, "{whole}");
    assert_eq!(whole["filtered"]["archived"], 0, "{whole}");
}

#[tokio::test]
async fn a_named_read_applies_each_filter_after_naming() {
    let rig = Rig::new().await;
    rig.card("doing", "ready", None).await;
    let columns = rig
        .board_json(BoardGetParams {
            columns: Some(vec!["ready".to_owned()]),
            ..named(&["parent", "doing"])
        })
        .await;
    assert_eq!(
        columns["cards"].as_array().expect("cards").len(),
        1,
        "{columns}"
    );
    assert_eq!(columns["cards"][0]["card_id"], "doing", "{columns}");
    assert_eq!(columns["filtered"]["not_in_columns"], 1, "{columns}");

    let three = ["parent", "child", "other"];
    let limited = rig
        .board_json(BoardGetParams {
            limit: Some(1),
            ..named(&three)
        })
        .await;
    assert_eq!(
        limited["cards"].as_array().expect("cards").len(),
        1,
        "{limited}"
    );
    assert_eq!(limited["filtered"]["cut_by_limit"], 2, "{limited}");
    assert_eq!(limited["truncated"], true, "{limited}");

    let latest = rig.board_json(named(&three)).await["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .map(|card| card["updated_seq"].as_i64().expect("seq"))
        .max()
        .expect("a card");
    let unchanged = rig
        .board_json(BoardGetParams {
            changed_since: Some(latest),
            ..named(&three)
        })
        .await;
    assert_eq!(
        unchanged["cards"].as_array().expect("cards").len(),
        0,
        "{unchanged}"
    );
    assert_eq!(unchanged["filtered"]["unchanged"], 3, "{unchanged}");

    let changed_and_limited = rig
        .board_json(BoardGetParams {
            changed_since: Some(0),
            limit: Some(1),
            ..named(&three)
        })
        .await;
    assert_eq!(
        changed_and_limited["cards"]
            .as_array()
            .expect("cards")
            .len(),
        1,
        "{changed_and_limited}"
    );
    assert_eq!(
        changed_and_limited["filtered"]["cut_by_limit"], 2,
        "{changed_and_limited}"
    );
}

/// Only the named cards' threads are read, so a bad row on another card's
/// thread neither costs the read nor fails it.
#[tokio::test]
async fn a_bad_row_in_an_unnamed_cards_thread_stops_no_named_read() {
    let rig = Rig::new().await;
    let bad = rig.second_comment().await;
    rig.corrupt(&bad).await;
    let shown = rig.board_json(named(&["other"])).await;
    assert_eq!(shown["cards"][0]["card_id"], "other", "{shown}");
}

/// One pin across the read: a write landing meanwhile is all there or not there.
#[tokio::test]
async fn a_named_read_holds_one_pin_against_a_write_landing_during_it() {
    let rig = Rig::new().await;
    let rival = rig.server.clone();
    arm(&rig.faulty.after_card_facts, async move {
        rival
            .run_card_comment(note_params("parent", "a late note", Vec::new()))
            .await
            .expect("the rival lands");
    });
    let shown = rig.board_json(named(&["parent"])).await;
    assert!(
        rig.faulty.after_card_facts.lock().expect("hook").is_none(),
        "the rival never ran"
    );
    assert!(!shown.to_string().contains("a late note"), "{shown}");
    let later = rig.board_json(named(&["parent"])).await;
    assert!(later.to_string().contains("a late note"), "{later}");
}

/// The named path has its own code for this, so the promise of one answer needs
/// the cases a fresh card does not have: a re-versioned card and an archived one.
#[tokio::test]
async fn a_named_read_reads_a_changed_card_and_an_archived_card_as_the_whole_board_does() {
    let rig = Rig::new().await;
    rig.server
        .run_card_move(move_to("parent", "ready", Some(0)))
        .await
        .expect("move");
    rig.server
        .run_card_archive(
            "hylla_card_archive",
            true,
            CardArchiveParams {
                card_key: "other".into(),
                author: ORCH.into(),
                archive_reach: None,
            },
        )
        .await
        .expect("archive");
    let board = rig.whole_board().await;
    for key in ["parent", "other"] {
        let shown = rig
            .board_json(BoardGetParams {
                include_archived: true,
                ..named(&[key])
            })
            .await;
        assert_eq!(&shown["cards"][0], card_in(&board, key), "{key}");
    }
}

/// A card the caller named is never left out with no word: this read holds no count of
/// the archived to say so, and an empty reply reads as a success. A read not naming it
/// is untouched, and neither is a read asking for archived cards.
#[tokio::test]
async fn naming_an_archived_card_without_asking_for_archived_cards_is_refused() {
    let rig = Rig::new().await;
    rig.server
        .run_card_archive(
            "hylla_card_archive",
            true,
            CardArchiveParams {
                card_key: "other".into(),
                author: ORCH.into(),
                archive_reach: None,
            },
        )
        .await
        .expect("archive");
    for names in [&["other"][..], &["parent", "other"][..], &["oth"][..]] {
        let refused = rig
            .server
            .run_board_get(BoardGetParams {
                include_archived: false,
                ..named(names)
            })
            .await
            .expect_err("a named archived card");
        assert_eq!(refused.code(), "card-archived", "{names:?}: {refused:?}");
        assert_eq!(refused.data()["card_id"], "other", "{names:?}: {refused:?}");
    }
    let shown = rig
        .board_json(BoardGetParams {
            include_archived: true,
            ..named(&["other"])
        })
        .await;
    assert_eq!(shown["cards"][0]["card_id"], "other", "{shown}");
    assert_eq!(shown["cards"][0]["archived"], true, "{shown}");
    let beside = rig
        .board_json(BoardGetParams {
            include_archived: false,
            ..named(&["parent"])
        })
        .await;
    assert_eq!(beside["cards"][0]["card_id"], "parent", "{beside}");
}

/// An archived card holds no place, so a bad row in the column its own row still names
/// is no reason to fail a read of it. The live card shows that row does fail a read of
/// that column.
#[tokio::test]
async fn naming_an_archived_card_reads_nothing_of_the_column_its_row_names() {
    let rig = Rig::new().await;
    rig.server
        .run_card_archive(
            "hylla_card_archive",
            true,
            CardArchiveParams {
                card_key: "other".into(),
                author: ORCH.into(),
                archive_reach: None,
            },
        )
        .await
        .expect("archive");
    let bad = rig.id_of("child");
    rig.rewrite(&bad, r#"{"column":"backlog","pinned":1}"#)
        .await;
    let shown = rig.board_json(named(&["other"])).await;
    assert_eq!(shown["cards"][0]["card_id"], "other", "{shown}");
    assert_eq!(shown["cards"][0]["archived"], true, "{shown}");
    let live = rig
        .server
        .run_board_get(named(&["parent"]))
        .await
        .expect_err("the live card's read holds the bad row's column");
    assert_eq!(live.code(), "read-cannot-complete", "{live:?}");
}

/// A row whose name makes another card's id names no card. Reading on by that name
/// would answer with the other card's children.
#[tokio::test]
async fn a_children_read_refuses_a_row_named_for_another_card() {
    let rig = Rig::new().await;
    let other = rig.id_of("other");
    rig.damage(&format!(
        "UPDATE nodes SET name = 'parent' WHERE node_id = '{other}'"
    ));
    let (read, lines) = logged_while(rig.server.run_card_children(children_of("other"))).await;
    match read {
        Err(err) => assert_eq!(err.code(), "card-not-found", "{err:?}"),
        Ok(children) => panic!("the read answered with another card: {children:?}"),
    }
    assert_logged(&lines, &other);
    let (write, lines) = logged_while(rig.server.run_card_comment(note_params(
        "other",
        "lands nowhere",
        Vec::new(),
    )))
    .await;
    assert_eq!(code_of(write), "card-not-found");
    assert_logged(&lines, &other);
}

#[tokio::test]
async fn a_named_read_shows_a_decision_ahead_of_the_board_as_the_whole_board_does() {
    let rig = Rig::new().await;
    let answer = rig.decided_ahead("parent").await;
    let board = rig.whole_board().await;
    let whole = card_in(&board, "parent");
    assert_eq!(
        whole["questions"][0]["answers"][0]["node_id"],
        answer.as_str()
    );
    assert_eq!(whole["column"], "done", "{whole}");
    let shown = rig.board_json(named(&["parent"])).await;
    assert_eq!(&shown["cards"][0], whole);
    // A decision ahead changed what the card reads though its seq has not moved.
    let since = whole["updated_seq"].as_i64().expect("seq") + 1000;
    let after = rig
        .board_json(BoardGetParams {
            changed_since: Some(since),
            ..named(&["parent"])
        })
        .await;
    assert_eq!(&after["cards"][0], whole);
    assert_eq!(after["filtered"]["unchanged"], 0, "{after}");
}

async fn card_read(rig: &Rig, key: &str) -> serde_json::Value {
    let card = rig
        .server
        .run_card_get(CardGetParams {
            card_id: key.to_owned(),
            include_threads: None,
        })
        .await
        .expect("the card read");
    serde_json::to_value(card).expect("card json")
}

/// Both narrow routes and the whole board must give `key` this one place, because a
/// reader who compares them has no other way to tell which is right.
async fn assert_placed(rig: &Rig, key: &str, column: &str, position: i32) {
    let shown = rig.board_json(named(&[key])).await;
    let card = card_read(rig, key).await;
    let board = rig.whole_board().await;
    for (route, read) in [
        ("hylla_board_get by name", &shown["cards"][0]),
        ("hylla_card_get", &card),
        ("the whole board", card_in(&board, key)),
    ] {
        assert_eq!(read["column"], column, "{key} on {route}: {read}");
        assert_eq!(read["position"], position, "{key} on {route}: {read}");
    }
}

/// Only a pinned card separates reading the destination from not reading it: with
/// none there, a card the decision sends is on top either way.
#[tokio::test]
async fn a_decided_card_is_placed_among_the_cards_of_the_column_it_goes_to() {
    let rig = Rig::new().await;
    rig.card("kept", "done", None).await;
    rig.card("on-top", "done", None).await;
    rig.server
        .run_card_pin(CardPinParams {
            card_key: "on-top".into(),
            author: ORCH.into(),
            pinned: true,
        })
        .await
        .expect("pin");
    rig.decided_ahead("other").await;
    assert_placed(&rig, "other", "done", 1).await;
    assert_placed(&rig, "on-top", "done", 0).await;
    assert_placed(&rig, "kept", "done", 2).await;
}

/// A settings request waiting on another card is the normal case, so it must not
/// cost a read that has no other reason to hold that card.
#[tokio::test]
async fn a_decision_ahead_on_a_card_in_no_column_read_fails_no_named_read() {
    let rig = Rig::new().await;
    rig.card("first", "ready", None).await;
    rig.card("second", "ready", None).await;
    rig.decided_ahead("parent").await;
    assert_placed(&rig, "second", "ready", 0).await;
    assert_placed(&rig, "first", "ready", 1).await;
    let board = rig.whole_board().await;
    assert_eq!(card_in(&board, "parent")["column"], "done", "{board}");
    assert_eq!(card_in(&board, "parent")["position"], 0, "{board}");
}

/// A card already where its decision leaves it does not move, so it keeps whatever
/// the read holds of it, and a second copy would push every card under it down.
#[tokio::test]
async fn a_decided_card_already_in_the_column_it_goes_to_takes_one_place() {
    let rig = Rig::new().await;
    rig.card("beneath", "done", None).await;
    rig.card("settled", "done", None).await;
    rig.decided_ahead("settled").await;
    assert_placed(&rig, "beneath", "done", 1).await;
    assert_placed(&rig, "settled", "done", 0).await;
}

/// The column the decided card leaves is read for the card named there, so the
/// place it leaves must close up.
#[tokio::test]
async fn a_decided_card_leaves_no_gap_in_the_named_cards_column() {
    let rig = Rig::new().await;
    rig.card("first", "ready", None).await;
    rig.card("mover", "ready", None).await;
    rig.card("last", "ready", None).await;
    rig.decided_ahead("mover").await;
    assert_placed(&rig, "last", "ready", 0).await;
    assert_placed(&rig, "first", "ready", 1).await;
    assert_placed(&rig, "mover", "done", 0).await;
}

/// A run's card is told no place, though it takes one: the plain card beside it counts
/// it, which also shows each read holds an order that could have named it.
#[tokio::test]
async fn a_run_card_has_no_position_on_any_read_and_the_card_beside_it_does() {
    let rig = Rig::new().await;
    rig.card("plain", "ready", None).await;
    rig.run_step("stepcard", "ready", None).await;
    let shown = rig.board_json(named(&["stepcard", "plain"])).await;
    let (step_read, plain_read) = (
        card_read(&rig, "stepcard").await,
        card_read(&rig, "plain").await,
    );
    let board = rig.whole_board().await;
    for (route, step, plain) in [
        (
            "hylla_board_get by name",
            card_in(&shown, "stepcard"),
            card_in(&shown, "plain"),
        ),
        ("hylla_card_get", &step_read, &plain_read),
        (
            "the whole board",
            card_in(&board, "stepcard"),
            card_in(&board, "plain"),
        ),
    ] {
        assert_eq!(step.get("position"), None, "{route}: {step}");
        assert_eq!(plain["position"], 1, "{route}: {plain}");
    }
}

// --------------------------------------------------------------- one entry

#[tokio::test]
async fn one_entry_is_placed_where_a_decision_ahead_of_the_board_leaves_its_card() {
    let rig = Rig::new().await;
    rig.decided_ahead("parent").await;
    // Private where it sits, public where the decision leaves it.
    rig.set_private("backlog", true).await;
    rig.server
        .run_board_entry_get(read_entry(&rig.comment))
        .await
        .expect("the decision leaves the card in a public column");
    // Public where it sits, private where the decision leaves it.
    rig.set_private("backlog", false).await;
    rig.set_private("done", true).await;
    let hidden = rig
        .server
        .run_board_entry_get(read_entry(&rig.comment))
        .await;
    assert!(
        matches!(hidden, Err(CardToolError::EntryNotFound { .. })),
        "{hidden:?}"
    );
}

#[tokio::test]
async fn a_decided_answer_the_board_lacks_reads_as_the_whole_board_shows_it() {
    let rig = Rig::new().await;
    let answer = rig.decided_ahead("parent").await;
    let board = rig.whole_board().await;
    let question = &card_in(&board, "parent")["questions"][0];
    let shown = &question["answers"][0];
    assert_eq!(shown["node_id"], answer.as_str());
    let (read, bulk) = rig
        .counting(rig.server.run_board_entry_get(read_entry(&answer)))
        .await;
    let read = read.expect("the decided answer");
    assert_eq!(bulk, 0, "one answer read the whole board");
    assert_eq!(read.card_id, "parent");
    assert_eq!(read.entry.entry.node_id, answer);
    assert_eq!(read.entry.entry.body, shown["body"].as_str().expect("body"));
    assert_eq!(
        read.entry.question_id.as_deref(),
        question["node_id"].as_str()
    );
    let outside = rig
        .pinned_to("other")
        .await
        .with_settings(rig.settings().clone());
    let refused = outside.run_board_entry_get(read_entry(&answer)).await;
    assert!(
        matches!(refused, Err(CardToolError::EntryNotFound { .. })),
        "{refused:?}"
    );
    rig.set_private("done", true).await;
    let hidden = rig.server.run_board_entry_get(read_entry(&answer)).await;
    assert!(
        matches!(hidden, Err(CardToolError::EntryNotFound { .. })),
        "{hidden:?}"
    );
}

// ----------------------------------------------------------------- moves

/// The list a move writes must come from the row it anchors on, so a rival's
/// place is never dropped by a write that passes its own check.
#[tokio::test]
async fn a_placed_move_refuses_an_order_another_write_changed_after_its_pin() {
    let rig = Rig::new().await;
    for key in ["first", "second"] {
        rig.card(key, "ready", None).await;
    }
    // The older card, put on top, so the place differs and an order row is written.
    rig.server
        .run_card_move(move_to("first", "ready", Some(0)))
        .await
        .expect("the column gets an order row");
    let rival = rig.server.clone();
    arm(&rig.faulty.after_card_facts, async move {
        rival
            .run_card_move(move_to("parent", "ready", Some(1)))
            .await
            .expect("the rival lands");
    });
    let moved = rig
        .server
        .run_card_move(move_to("other", "ready", Some(0)))
        .await;
    assert!(
        rig.faulty.after_card_facts.lock().expect("hook").is_none(),
        "the rival never ran"
    );
    match moved {
        Err(err) => assert_eq!(err.code(), "drift", "{err:?}"),
        Ok(_) => panic!("the write passed on an order it did not read"),
    }
    let board = rig.whole_board().await;
    assert_eq!(card_in(&board, "parent")["position"], 1, "{board}");
    assert_eq!(card_in(&board, "other")["column"], "backlog", "{board}");
}

#[tokio::test]
async fn an_archived_card_moved_at_a_position_takes_no_place_in_the_column() {
    let rig = Rig::new().await;
    rig.server
        .run_card_archive(
            "hylla_card_archive",
            true,
            CardArchiveParams {
                card_key: "other".into(),
                author: ORCH.into(),
                archive_reach: None,
            },
        )
        .await
        .expect("archive");
    rig.server
        .run_card_move(move_to("other", "ready", Some(0)))
        .await
        .expect("move");
    let work = rig.work();
    let other = work.id_for(WorkNodeKind::Card, "other").expect("id");
    let at = work.high_water().await.expect("pin");
    let order = work
        .board_orders_head_at(at)
        .await
        .expect("orders")
        .order_node("ready")
        .expect("order");
    assert!(
        order.is_none_or(|row| !row.order.unwrap_or_default().contains(&other)),
        "an archived card took a place"
    );
    // The control: the same move of an open card says its place.
    rig.server
        .run_card_move(move_to("parent", "ready", Some(0)))
        .await
        .expect("move");
    let board = rig.whole_board().await;
    assert!(
        card_in(&board, "parent")
            .to_string()
            .contains("Put at place"),
        "{board}"
    );
    assert!(
        !card_in(&board, "other")
            .to_string()
            .contains("Put at place"),
        "{board}"
    );
}

/// One comment on `key` for `to`, and a serve going by `to` that lists what is pending.
async fn pending_cards(rig: &Rig, keys: &[&str], to: &str) -> serde_json::Value {
    let work = rig.work();
    for key in keys {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("for-{key}"),
                author: Author::new(ORCH).expect("author"),
                body: format!("words on {key}"),
                to: vec![to.into()],
            },
            &[(
                WorkEdgeKind::On,
                work.id_for(WorkNodeKind::Card, key).expect("id"),
            )],
        )
        .await
        .expect("item");
    }
    let read = rig
        .server
        .clone()
        .with_board_channel(crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(to).expect("author"),
            None,
        ))
        .run_board_pending(BoardPendingParams::default())
        .await
        .expect("pending");
    serde_json::to_value(read).expect("pending json")
}

/// The keys `pending` names.
fn pending_keys(pending: &serde_json::Value) -> Vec<&str> {
    pending["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["card_id"].as_str().expect("key"))
        .collect()
}

#[tokio::test]
async fn pending_waiting_prefix_hydrates_its_thread_once_across_batches() {
    const AGENT: &str = "agent-a";
    const PREFIX: usize = 12;
    let rig = Rig::new().await;
    rig.settings()
        .board_delivery_set(&hylla_settings::BoardDeliverySettings {
            skip_states: vec![hylla_settings::BoardDeliveryState::Waiting],
            skip_columns: Vec::new(),
        })
        .await
        .expect("skip unanswered cards");
    rig.question_on("parent").await;
    let work = rig.work();
    let waiting = work.id_for(WorkNodeKind::Card, "parent").expect("card");
    let visible = work.id_for(WorkNodeKind::Card, "other").expect("card");
    // An unaddressed comment is payload only a whole-thread read needs.
    let probe = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "unaddressed-hydration-probe".into(),
                author: Author::new(ORCH).expect("author"),
                body: "not addressed to the pending reader".into(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, waiting.clone())],
        )
        .await
        .expect("probe");
    let mut prefix_ids = Vec::new();
    for index in 0..PREFIX {
        let item = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: format!("a-waiting-{index:02}"),
                    author: Author::new(ORCH).expect("author"),
                    body: "addressed but waiting".into(),
                    to: vec![AGENT.into()],
                },
                &[(WorkEdgeKind::On, waiting.clone())],
            )
            .await
            .expect("waiting item");
        prefix_ids.push(item.id);
    }
    let last = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "z-visible".into(),
                author: Author::new(ORCH).expect("author"),
                body: "visible after the waiting prefix".into(),
                to: vec![AGENT.into()],
            },
            &[(WorkEdgeKind::On, visible)],
        )
        .await
        .expect("visible item");
    assert!(prefix_ids.iter().all(|id| id < &last.id));
    let reads = || {
        rig.faulty
            .tracked_node_reads
            .lock()
            .expect("counter")
            .as_ref()
            .expect("armed counter")
            .1
    };
    *rig.faulty.tracked_node_reads.lock().expect("counter") = Some((probe.id.clone(), 0));
    work.card_thread_head_at(&waiting, work.high_water().await.expect("pin"))
        .await
        .expect("whole-thread positive control");
    assert_eq!(reads(), 1, "the counter sees one real thread hydration");
    *rig.faulty.tracked_node_reads.lock().expect("counter") = Some((probe.id, 0));
    let reader = rig
        .server
        .clone()
        .with_board_channel(crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(AGENT).expect("author"),
            None,
        ));
    let page = reader
        .run_board_pending(BoardPendingParams {
            limit: Some(1),
            cursor: None,
        })
        .await
        .expect("pending reads through the waiting prefix");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].card_id, "other");
    assert_eq!(page.items[0].item_id, last.id.to_string());
    assert!(
        !page.truncated,
        "no eligible item remains after the visible card"
    );
    assert_eq!(
        reads(),
        1,
        "one pinned pending request must hydrate the waiting thread once, not once per two-item batch"
    );
}

#[tokio::test]
async fn pending_refuses_typed_when_external_policy_changes_during_thread_read() {
    const AGENT: &str = "agent-a";
    let rig = Rig::new().await;
    rig.question_on("parent").await;
    rig.settings()
        .board_delivery_set(&hylla_settings::BoardDeliverySettings {
            skip_states: vec![hylla_settings::BoardDeliveryState::Waiting],
            skip_columns: vec![],
        })
        .await
        .expect("policy");
    let work = rig.work();
    let parent = work.id_for(WorkNodeKind::Card, "parent").expect("parent");
    let probe = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "mid-read-unaddressed-probe".into(),
                author: Author::new(ORCH).expect("author"),
                body: "probe".into(),
                to: vec![],
            },
            &[(WorkEdgeKind::On, parent.clone())],
        )
        .await
        .expect("probe");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: "mid-read-addressed".into(),
            author: Author::new(ORCH).expect("author"),
            body: "due".into(),
            to: vec![AGENT.into()],
        },
        &[(WorkEdgeKind::On, parent)],
    )
    .await
    .expect("due");
    let external = hylla_settings::SettingsDb::open(&rig.settings_path)
        .await
        .expect("external handle");
    *rig.faulty.before_selected_node.lock().expect("hook") = Some((
        probe.id,
        Box::pin(async move {
            external
                .board_delivery_set(&hylla_settings::BoardDeliverySettings {
                    skip_states: vec![],
                    skip_columns: vec![],
                })
                .await
                .expect("external change");
        }),
    ));
    let reader = rig
        .server
        .clone()
        .with_board_channel(crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(AGENT).expect("author"),
            None,
        ));
    let error = reader
        .run_board_pending(BoardPendingParams {
            limit: Some(1),
            cursor: None,
        })
        .await
        .expect_err("mixed settings must refuse the whole response");
    assert!(matches!(error, CardToolError::DeliverySettingsChanged));
    let wire: rmcp::ErrorData = error.into();
    let data = wire.data.expect("typed data");
    assert_eq!(data["hylla_error"], "delivery-settings-changed");
    assert_eq!(data["retryable"], true);
    assert!(wire.message.contains("ask again"));
    assert!(
        rig.faulty
            .before_selected_node
            .lock()
            .expect("hook")
            .is_none()
    );
}

/// What another session writes to `settings.db` while a pending read is in flight.
#[derive(Debug, Clone, Copy)]
enum MidReadWrite {
    /// A running session marks it is still there, as its board channel does.
    Heartbeat,
    /// Another serve binds its own name at start-up.
    NewSession,
    /// An alias now leads an older name to the reader, so whom it reads for moved.
    AliasToReader,
    /// The same alias, landing after the read took its names and before its
    /// first token: the token cannot see it, so only the names re-check can.
    AliasBeforeFirstToken,
}

/// Normal use: an agent's first pending read lands while its own serve, or another,
/// writes its identity row. Only a write to a row the read uses may refuse it.
#[tokio::test]
async fn pending_survives_identity_writes_mid_read_and_refuses_a_name_change() {
    const AGENT: &str = "agent-a";
    for write in [
        MidReadWrite::Heartbeat,
        MidReadWrite::NewSession,
        MidReadWrite::AliasToReader,
        MidReadWrite::AliasBeforeFirstToken,
    ] {
        let rig = Rig::new().await;
        rig.question_on("parent").await;
        rig.settings()
            .board_delivery_set(&hylla_settings::BoardDeliverySettings {
                skip_states: vec![hylla_settings::BoardDeliveryState::Waiting],
                skip_columns: vec![],
            })
            .await
            .expect("policy");
        rig.settings()
            .board_identity_bind(AGENT, "u-agent")
            .await
            .expect("the reader's session is bound");
        let work = rig.work();
        let parent = work.id_for(WorkNodeKind::Card, "parent").expect("parent");
        let other = work.id_for(WorkNodeKind::Card, "other").expect("other");
        let probe = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "mid-read-unaddressed-probe".into(),
                    author: Author::new(ORCH).expect("author"),
                    body: "probe".into(),
                    to: vec![],
                },
                &[(WorkEdgeKind::On, parent.clone())],
            )
            .await
            .expect("probe");
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "mid-read-waiting".into(),
                author: Author::new(ORCH).expect("author"),
                body: "held while the parent waits".into(),
                to: vec![AGENT.into()],
            },
            &[(WorkEdgeKind::On, parent)],
        )
        .await
        .expect("held");
        let due = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Comment,
                    key: "mid-read-due".into(),
                    author: Author::new(ORCH).expect("author"),
                    body: "due".into(),
                    to: vec![AGENT.into()],
                },
                &[(WorkEdgeKind::On, other)],
            )
            .await
            .expect("due");
        let external = hylla_settings::SettingsDb::open(&rig.settings_path)
            .await
            .expect("external handle");
        let mid_read: futures::future::BoxFuture<'static, ()> = Box::pin(async move {
            let written = match write {
                MidReadWrite::Heartbeat => external
                    .board_identity_bind(AGENT, "u-ignored")
                    .await
                    .map(drop),
                MidReadWrite::NewSession => external
                    .board_identity_bind("agent-b", "u-b")
                    .await
                    .map(drop),
                MidReadWrite::AliasToReader | MidReadWrite::AliasBeforeFirstToken => {
                    external
                        .board_aliases_set(&hylla_settings::BoardAliases {
                            aliases: [("agent-old".to_owned(), AGENT.to_owned())].into(),
                        })
                        .await
                }
            };
            written.expect("the mid-read write");
        });
        match write {
            // The pin is taken after the names and before the first batch.
            MidReadWrite::AliasBeforeFirstToken => arm(&rig.faulty.after_high_water, mid_read),
            _ => {
                *rig.faulty.before_selected_node.lock().expect("hook") = Some((probe.id, mid_read));
            }
        }
        let reader =
            rig.server
                .clone()
                .with_board_channel(crate::board_channel::BoardChannel::new(
                    std::time::Duration::from_millis(1),
                    Author::new(AGENT).expect("author"),
                    None,
                ));
        let answer = reader
            .run_board_pending(BoardPendingParams {
                limit: None,
                cursor: None,
            })
            .await;
        assert!(
            rig.faulty
                .before_selected_node
                .lock()
                .expect("hook")
                .is_none()
                && rig.faulty.after_high_water.lock().expect("hook").is_none(),
            "{write:?}: the write must land inside the read"
        );
        match write {
            MidReadWrite::Heartbeat | MidReadWrite::NewSession => {
                let page = answer.unwrap_or_else(|error| {
                    panic!("{write:?} touches no row the read uses, yet refused: {error:?}")
                });
                let items: Vec<_> = page
                    .items
                    .iter()
                    .map(|item| (item.card_id.as_str(), item.item_id.as_str()))
                    .collect();
                assert_eq!(items, vec![("other", due.id.as_str())], "{write:?}");
            }
            MidReadWrite::AliasToReader | MidReadWrite::AliasBeforeFirstToken => {
                let error = answer.expect_err("a name the read uses changed");
                assert!(
                    matches!(error, CardToolError::DeliverySettingsChanged),
                    "{error:?}"
                );
            }
        }
    }
}

#[tokio::test]
async fn pending_rechecks_cached_waiting_eligibility_when_policy_changes_between_batches() {
    const AGENT: &str = "agent-a";
    for initially_waiting in [false, true] {
        let rig = Rig::new().await;
        rig.card("blocked", "ready", None).await;
        rig.card("switch", "ready", None).await;
        rig.question_on("parent").await;
        let policy = |waiting| hylla_settings::BoardDeliverySettings {
            skip_states: if waiting {
                vec![hylla_settings::BoardDeliveryState::Waiting]
            } else {
                Vec::new()
            },
            skip_columns: vec!["ready".into()],
        };
        rig.settings()
            .board_delivery_set(&policy(initially_waiting))
            .await
            .expect("initial policy");
        let work = rig.work();
        let mut ids = Vec::new();
        for (key, card) in [
            ("a-parent-first", "parent"),
            ("b-blocked", "blocked"),
            ("c-blocked", "blocked"),
            ("d-switch", "switch"),
            ("e-parent-next", "parent"),
            ("f-visible", "other"),
        ] {
            let item = work
                .create(
                    NewWorkNode {
                        kind: WorkNodeKind::Comment,
                        key: key.into(),
                        author: Author::new(ORCH).expect("author"),
                        body: key.into(),
                        to: vec![AGENT.into()],
                    },
                    &[(
                        WorkEdgeKind::On,
                        work.id_for(WorkNodeKind::Card, card).expect("card"),
                    )],
                )
                .await
                .expect("addressed item");
            ids.push(item.id);
        }
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
        let settings = rig.settings().clone();
        let changed_policy = policy(!initially_waiting);
        // The switch is on another card, so waiting-thread hydration cannot fire it early.
        *rig.faulty.before_selected_node.lock().expect("hook") = Some((
            ids[3].clone(),
            Box::pin(async move {
                settings
                    .board_delivery_set(&changed_policy)
                    .await
                    .expect("changed policy");
            }),
        ));
        let reader =
            rig.server
                .clone()
                .with_board_channel(crate::board_channel::BoardChannel::new(
                    std::time::Duration::from_millis(1),
                    Author::new(AGENT).expect("author"),
                    None,
                ));
        // The first three candidates cache the parent's answer but cannot fill this page.
        let page = reader
            .run_board_pending(BoardPendingParams {
                limit: Some(2),
                cursor: None,
            })
            .await
            .expect("pending across a policy change");
        assert!(
            rig.faulty
                .before_selected_node
                .lock()
                .expect("hook")
                .is_none(),
            "the next batch must commit the policy change"
        );
        let actual: Vec<_> = page
            .items
            .iter()
            .map(|item| (item.card_id.as_str(), item.item_id.as_str()))
            .collect();
        let parent_item = ids[if initially_waiting { 4 } else { 0 }].to_string();
        let visible_item = ids[5].to_string();
        assert_eq!(
            actual,
            vec![
                ("parent", parent_item.as_str()),
                ("other", visible_item.as_str())
            ],
            "initial waiting exclusion: {initially_waiting}"
        );
        assert!(
            !page.truncated,
            "only these two item identities are eligible"
        );
    }
}

/// A recorded move into a private column takes an item off `pending`, though the card's
/// row still says the open column: its key and its item's id tell a reader it is there.
#[tokio::test]
async fn pending_names_no_card_a_decision_takes_private() {
    let rig = Rig::new().await;
    rig.card("hush", "backlog", None).await;
    rig.card("seen", "backlog", None).await;
    rig.decided_ahead("hush").await;
    rig.set_private("done", true).await;

    let pending = pending_cards(&rig, &["hush", "seen"], "agent-a").await;
    assert_eq!(pending_keys(&pending), vec!["seen"], "{pending}");
    assert!(!pending.to_string().contains("hush"), "{pending}");
}

/// The reverse: an item on a card a recorded move takes out of a private column is
/// pending, though the row still says the private column. Only that card comes back.
#[tokio::test]
async fn pending_names_a_card_a_decision_brings_out() {
    let rig = Rig::new().await;
    rig.card("moved", "ready", None).await;
    rig.card("kept", "ready", None).await;
    rig.decided_ahead("moved").await;
    rig.set_private("ready", true).await;

    let pending = pending_cards(&rig, &["moved", "kept"], "agent-a").await;
    assert_eq!(pending_keys(&pending), vec!["moved"], "{pending}");
}

/// A serve pinned to one card lists nothing from another, so a damaged decision there
/// stops nothing, though its item is in the batch `pending` reads.
#[tokio::test]
async fn pending_on_a_pin_reads_past_a_damaged_decision_outside_it() {
    const AGENT: &str = "agent-a";
    let rig = Rig::new().await;
    let work = rig.work();
    for key in ["parent", "other"] {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("for-{key}"),
                author: Author::new(ORCH).expect("author"),
                body: format!("words on {key}"),
                to: vec![AGENT.into()],
            },
            &[(
                WorkEdgeKind::On,
                work.id_for(WorkNodeKind::Card, key).expect("id"),
            )],
        )
        .await
        .expect("item");
    }
    rig.decided_ahead("other").await;
    assert_eq!(
        hylla_test_support::sqlite_fault::damage_with(
            rig.settings_path.as_std_path(),
            "UPDATE settings_decisions SET recipients = '[1]'",
        ),
        1,
        "one decision to damage"
    );
    let read = rig
        .pinned_with_settings("parent")
        .await
        .with_board_channel(crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(AGENT).expect("author"),
            Some("parent".to_owned()),
        ))
        .run_board_pending(BoardPendingParams::default())
        .await
        .expect("the damage is outside the pin");
    let pending = serde_json::to_value(read).expect("pending json");
    assert_eq!(pending_keys(&pending), vec!["parent"], "{pending}");
}

/// A thread row gone under an open edge is damage on its card, whichever edge points
/// at it, so a read of that card or a place in its column refuses and writes nothing.
/// A read of another column reads none of it and stops at nothing.
#[tokio::test]
async fn a_thread_row_gone_under_an_open_edge_stops_every_read_of_its_card_and_column() {
    for answers in [false, true] {
        let rig = Rig::new().await;
        rig.card("far", "ready", None).await;
        let gone = if answers {
            let question = rig
                .server
                .run_question_ask(QuestionAskParams {
                    card_id: "parent".into(),
                    author: ORCH.into(),
                    title: "t".into(),
                    body: "b".into(),
                    refs: Vec::new(),
                    work_refs: Vec::new(),
                    attachments: Vec::new(),
                    to: Vec::new(),
                    links: Vec::new(),
                })
                .await
                .expect("ask")
                .node_id;
            rig.server
                .run_question_answer(QuestionAnswerParams {
                    question_id: question,
                    author: ORCH.into(),
                    body: "b".into(),
                    follow_up: None,
                    links: Vec::new(),
                })
                .await
                .expect("answer")
                .node_id
        } else {
            rig.comment.clone()
        };
        rig.close_row(&gone).await;
        let parent = rig.id_of("parent");
        let work = rig.work();
        let before = work.high_water().await.expect("pin");
        let facts = work
            .card_facts_starting_at("", before)
            .await
            .expect_err("the facts read must refuse");
        assert!(facts.is_row_failure(), "{facts:?}");
        assert!(
            matches!(&facts, WorkError::Corrupt { id, .. } if id.as_str() == parent),
            "the failure must name the card: {facts:?}"
        );
        let (moved, lines) = logged_while(rig.server.run_card_move(move_to(
            "other",
            "backlog",
            Some(0),
        )))
        .await;
        assert_sealed(
            moved.expect_err("a place in the card's column reads it"),
            &[&gone, &parent],
        );
        assert_logged(&lines, &parent);
        for key in ["parent", "other"] {
            let (read, lines) = logged_while(rig.server.run_board_get(named(&[key]))).await;
            assert_sealed(
                read.expect_err("a read of the card or its column"),
                &[&gone, &parent],
            );
            assert_logged(&lines, &parent);
        }
        assert_eq!(
            work.high_water().await.expect("pin"),
            before,
            "a move that could not read wrote"
        );
        let far = rig.board_json(named(&["far"])).await;
        assert_eq!(far["cards"][0]["card_id"], "far", "{far}");
        rig.server
            .run_card_move(move_to("other", "ready", None))
            .await
            .expect("a move that takes no place reads no column");
    }
}

// ------------------------------------------------- names, as a decision ahead places them

/// The whole refusal as the caller receives it.
fn wire_of<T>(answer: Result<T, CardToolError>) -> serde_json::Value {
    match answer {
        Ok(_) => panic!("no refusal"),
        Err(err) => serde_json::to_value(rmcp::ErrorData::from(err)).expect("wire json"),
    }
}

fn history_of(key: &str) -> CardHistoryParams {
    CardHistoryParams {
        card_key: key.into(),
    }
}

fn link_to_card(key: &str) -> Vec<LinkWire> {
    vec![LinkWire {
        key: "s".into(),
        target: LinkTargetWire::Card {
            card_id: key.into(),
        },
    }]
}

/// A recorded move into a private column takes the card from an agent at once, on
/// every route that names one, though its row still says the open column: no read
/// shows it, no write lands on it, and no refusal counts or names it.
#[tokio::test]
async fn a_decision_into_a_private_column_takes_the_card_from_every_route() {
    const SECRET: &str = "shared-secret";
    let rig = Rig::new().await;
    rig.card("shared-public", "backlog", None).await;
    rig.card(SECRET, "backlog", None).await;
    rig.decided_ahead(SECRET).await;
    rig.set_private("done", true).await;

    assert_eq!(
        code_of(rig.server.run_card_get(get_card(SECRET)).await),
        "card-not-found"
    );
    assert_eq!(
        code_of(rig.server.run_board_get(named(&[SECRET])).await),
        "card-not-found"
    );
    assert_eq!(
        code_of(rig.server.run_card_children(children_of(SECRET)).await),
        "card-not-found"
    );
    assert_eq!(
        code_of(rig.server.run_card_history(history_of(SECRET)).await),
        "card-not-found"
    );

    let own = rig.pinned_with_settings(SECRET).await;
    assert_eq!(
        code_of(own.run_card_get(get_card(SECRET)).await),
        "card-not-found",
        "an agent pinned to it reads as any other does"
    );
    assert_eq!(
        code_of(own.run_card_children(children_of(SECRET)).await),
        "card-not-found",
        "an agent pinned to it reads as any other does"
    );

    // A start resolves over the visible card alone, on each read's own route.
    let read = rig
        .server
        .run_card_get(get_card("shared-"))
        .await
        .expect("the one card in sight");
    assert_eq!(read.card_id, "shared-public");
    assert_eq!(
        read.column.as_deref(),
        Some("backlog"),
        "a visible card shows"
    );
    let children = rig
        .server
        .run_card_children(children_of("shared-"))
        .await
        .expect("the one card in sight");
    assert_eq!(children.card_id, "shared-public");
    let shown = rig.board_json(named(&["shared-"])).await;
    assert_eq!(shown["cards"][0]["card_id"], "shared-public", "{shown}");

    // Two in sight: the refusal names them and no third.
    rig.card("shared-third", "backlog", None).await;
    let ambiguous = wire_of(rig.server.run_card_get(get_card("shared-")).await);
    assert_eq!(
        ambiguous["data"]["hylla_error"], "card-key-ambiguous",
        "{ambiguous}"
    );
    assert_eq!(
        ambiguous["data"]["matches"],
        serde_json::json!(["shared-public", "shared-third"]),
        "{ambiguous}"
    );
    assert!(!ambiguous.to_string().contains(SECRET), "{ambiguous}");

    // A write finds it nowhere, and a refusal writes nothing.
    let before = rig.work().high_water().await.expect("pin");
    assert_eq!(
        code_of(
            rig.server
                .run_card_comment(note_params(SECRET, "lands nowhere", Vec::new()))
                .await
        ),
        "card-not-found"
    );
    let start = wire_of(
        rig.server
            .run_card_comment(note_params("shared-", "lands nowhere", Vec::new()))
            .await,
    );
    assert_eq!(
        start["data"]["hylla_error"], "card-key-not-whole",
        "{start}"
    );
    assert_eq!(
        start["data"]["matches"],
        serde_json::json!(["shared-public", "shared-third"]),
        "{start}"
    );
    assert!(!start.to_string().contains(SECRET), "{start}");
    assert_eq!(
        code_of(
            rig.server
                .run_card_comment(note_params(
                    "shared-public",
                    "[x](./ref/s)",
                    link_to_card(SECRET),
                ))
                .await
        ),
        "card-not-found",
        "no link reaches it either"
    );
    assert_eq!(
        rig.work().high_water().await.expect("pin"),
        before,
        "a refusal wrote"
    );
}

/// The reverse: a recorded move out of a private column gives the card back at once,
/// though its row still says the private column, and only that card comes back.
#[tokio::test]
async fn a_decision_out_of_a_private_column_gives_the_card_back_on_every_route() {
    let rig = Rig::new().await;
    rig.card("vault-kept", "ready", None).await;
    rig.card("vault-moved", "ready", None).await;
    rig.decided_ahead("vault-moved").await;
    rig.set_private("ready", true).await;

    let read = rig
        .server
        .run_card_get(get_card("vault-moved"))
        .await
        .expect("the decision leaves it in an open column");
    assert_eq!(read.column.as_deref(), Some("done"));
    assert_eq!(
        code_of(rig.server.run_card_get(get_card("vault-kept")).await),
        "card-not-found",
        "the control: its neighbour stays private"
    );
    let start = rig
        .server
        .run_card_get(get_card("vault-"))
        .await
        .expect("the one card in sight");
    assert_eq!(start.card_id, "vault-moved");
    rig.server
        .run_card_children(children_of("vault-moved"))
        .await
        .expect("children");
    rig.server
        .run_card_history(history_of("vault-moved"))
        .await
        .expect("history");
    let shown = rig.board_json(named(&["vault-moved"])).await;
    assert_eq!(shown["cards"][0]["column"], "done", "{shown}");

    let written = rig
        .server
        .run_card_comment(note_params("vault-moved", "lands", Vec::new()))
        .await
        .expect("a whole key of a card in sight");
    assert_eq!(written.card_id, "vault-moved");
    let refused = wire_of(
        rig.server
            .run_card_comment(note_params("vault-", "lands nowhere", Vec::new()))
            .await,
    );
    assert_eq!(
        refused["data"]["matches"],
        serde_json::json!(["vault-moved"]),
        "{refused}"
    );
    rig.server
        .run_card_comment(note_params(
            "other",
            "[x](./ref/s)",
            link_to_card("vault-moved"),
        ))
        .await
        .expect("a link reaches it");
}

/// One comment on `key` for `to`, and a serve going by `to` that lists what is pending.
async fn pending_cards(rig: &Rig, keys: &[&str], to: &str) -> serde_json::Value {
    let work = rig.work();
    for key in keys {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("for-{key}"),
                author: Author::new(ORCH).expect("author"),
                body: format!("words on {key}"),
                to: vec![to.into()],
            },
            &[(
                WorkEdgeKind::On,
                work.id_for(WorkNodeKind::Card, key).expect("id"),
            )],
        )
        .await
        .expect("item");
    }
    let read = rig
        .server
        .clone()
        .with_board_channel(crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(to).expect("author"),
            None,
        ))
        .run_board_pending(BoardPendingParams::default())
        .await
        .expect("pending");
    serde_json::to_value(read).expect("pending json")
}

/// The keys `pending` names.
fn pending_keys(pending: &serde_json::Value) -> Vec<&str> {
    pending["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["card_id"].as_str().expect("key"))
        .collect()
}

/// A recorded move into a private column takes an item off `pending`, though the card's
/// row still says the open column: its key and its item's id tell a reader it is there.
#[tokio::test]
async fn pending_names_no_card_a_decision_takes_private() {
    let rig = Rig::new().await;
    rig.card("hush", "backlog", None).await;
    rig.card("seen", "backlog", None).await;
    rig.decided_ahead("hush").await;
    rig.set_private("done", true).await;

    let pending = pending_cards(&rig, &["hush", "seen"], "agent-a").await;
    assert_eq!(pending_keys(&pending), vec!["seen"], "{pending}");
    assert!(!pending.to_string().contains("hush"), "{pending}");
}

/// The reverse: an item on a card a recorded move takes out of a private column is
/// pending, though the row still says the private column. Only that card comes back.
#[tokio::test]
async fn pending_names_a_card_a_decision_brings_out() {
    let rig = Rig::new().await;
    rig.card("moved", "ready", None).await;
    rig.card("kept", "ready", None).await;
    rig.decided_ahead("moved").await;
    rig.set_private("ready", true).await;

    let pending = pending_cards(&rig, &["moved", "kept"], "agent-a").await;
    assert_eq!(pending_keys(&pending), vec!["moved"], "{pending}");
}

/// A serve pinned to one card lists nothing from another, so a damaged decision there
/// stops nothing, though its item is in the batch `pending` reads.
#[tokio::test]
async fn pending_on_a_pin_reads_past_a_damaged_decision_outside_it() {
    const AGENT: &str = "agent-a";
    let rig = Rig::new().await;
    let work = rig.work();
    for key in ["parent", "other"] {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: format!("for-{key}"),
                author: Author::new(ORCH).expect("author"),
                body: format!("words on {key}"),
                to: vec![AGENT.into()],
            },
            &[(
                WorkEdgeKind::On,
                work.id_for(WorkNodeKind::Card, key).expect("id"),
            )],
        )
        .await
        .expect("item");
    }
    rig.decided_ahead("other").await;
    assert_eq!(
        hylla_test_support::sqlite_fault::damage_with(
            rig.settings_path.as_std_path(),
            "UPDATE settings_decisions SET recipients = '[1]'",
        ),
        1,
        "one decision to damage"
    );
    let read = rig
        .pinned_with_settings("parent")
        .await
        .with_board_channel(crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(AGENT).expect("author"),
            Some("parent".to_owned()),
        ))
        .run_board_pending(BoardPendingParams::default())
        .await
        .expect("the damage is outside the pin");
    let pending = serde_json::to_value(read).expect("pending json");
    assert_eq!(pending_keys(&pending), vec!["parent"], "{pending}");
}

/// `settings.db` holds no pin, so a decision recorded while a read runs is seen by the
/// read's later half. Its first half admitted the card, so the check has to be made again.
#[tokio::test]
async fn a_decision_recorded_during_a_card_read_hides_the_card_from_it() {
    let rig = Rig::new().await;
    rig.card("mover", "backlog", None).await;
    let (question, changes) = rig.asked_settings("mover").await;
    rig.set_private("done", true).await;
    let read = rig
        .server
        .card_get_after_view(get_card("mover"), || async {
            rig.settings()
                .settings_request_decide(
                    question.id.as_str(),
                    hylla_settings::SettingsDecision::Approve,
                    &changes,
                )
                .await
                .expect("record only");
        })
        .await;
    assert_eq!(code_of(read), "card-not-found");
}

/// A run's card lives in the column its body holds, so a private one is out of a
/// write's reach by its whole key, as it is out of a read's.
#[tokio::test]
async fn a_run_card_in_a_private_column_takes_no_write_by_its_whole_key() {
    let rig = Rig::new().await;
    rig.run_step("stepcard", "ready", None).await;
    rig.server
        .run_card_comment(note_params("stepcard", "lands", Vec::new()))
        .await
        .expect("the control: while it is public");
    rig.set_private("ready", true).await;
    let before = rig.work().high_water().await.expect("pin");
    assert_eq!(
        code_of(
            rig.server
                .run_card_comment(note_params("stepcard", "lands nowhere", Vec::new()))
                .await
        ),
        "card-not-found"
    );
    assert_eq!(rig.work().high_water().await.expect("pin"), before);
}

/// A row named for another card names no card, on a start as on a whole key: a read
/// answering by that name would show the other card, and a refusal offering it would
/// send the caller's next write there.
#[tokio::test]
async fn a_row_named_for_another_card_answers_no_name_that_reaches_it() {
    let rig = Rig::new().await;
    let other = rig.id_of("other");
    rig.damage(&format!(
        "UPDATE nodes SET name = 'parent' WHERE node_id = '{other}'"
    ));
    let before = rig.work().high_water().await.expect("pin");
    for name in ["other", "oth"] {
        assert_eq!(
            code_of(
                rig.server
                    .run_card_comment(note_params(name, "lands nowhere", Vec::new()))
                    .await
            ),
            "card-not-found",
            "the write naming {name}"
        );
        assert_eq!(
            code_of(rig.server.run_card_children(children_of(name)).await),
            "card-not-found",
            "the read naming {name}"
        );
    }
    assert_eq!(rig.work().high_water().await.expect("pin"), before);
}

/// A stored key that starts with the name, on a row whose id says another card, counts
/// for neither a read nor a write. Beside a healthy card the name means that card. Two
/// such rows are no ambiguity to report: naming their keys would offer what reaches nothing.
#[tokio::test]
async fn a_damaged_key_starting_with_the_name_counts_for_no_read_or_write() {
    let rig = Rig::new().await;
    rig.card("other-two", "backlog", None).await;
    let rename = |key: &str, name: &str| {
        rig.damage(&format!(
            "UPDATE nodes SET name = '{name}' WHERE node_id = '{}'",
            rig.id_of(key)
        ));
    };
    rename("other", "oth-x");
    let before = rig.work().high_water().await.expect("pin");

    let children = rig
        .server
        .run_card_children(children_of("oth"))
        .await
        .expect("the one healthy card");
    assert_eq!(children.card_id, "other-two");
    let read = rig
        .server
        .run_card_get(get_card("oth"))
        .await
        .expect("the one healthy card");
    assert_eq!(read.card_id, "other-two");
    let history = rig
        .server
        .run_card_history(history_of("oth"))
        .await
        .expect("the one healthy card");
    assert_eq!(history.card_id, "other-two");
    let shown = rig.board_json(named(&["oth"])).await;
    assert_eq!(shown["cards"][0]["card_id"], "other-two", "{shown}");
    let written = wire_of(
        rig.server
            .run_card_comment(note_params("oth", "lands nowhere", Vec::new()))
            .await,
    );
    assert_eq!(
        written["data"]["hylla_error"], "card-key-not-whole",
        "{written}"
    );
    assert_eq!(
        written["data"]["matches"],
        serde_json::json!(["other-two"]),
        "{written}"
    );

    rename("other-two", "oth-z");
    for wire in [
        wire_of(rig.server.run_card_children(children_of("oth")).await),
        wire_of(rig.server.run_card_get(get_card("oth")).await),
        wire_of(rig.server.run_card_history(history_of("oth")).await),
        wire_of(rig.server.run_board_get(named(&["oth"])).await),
        wire_of(
            rig.server
                .run_card_comment(note_params("oth", "lands nowhere", Vec::new()))
                .await,
        ),
    ] {
        assert_eq!(wire["data"]["hylla_error"], "card-not-found", "{wire}");
        for key in ["oth-x", "oth-z"] {
            assert!(!wire.to_string().contains(key), "{key} in {wire}");
        }
    }
    assert_eq!(rig.work().high_water().await.expect("pin"), before);
}

// ------------------------------------------------- a chosen key on a private card

/// `key` chosen for a new card, as the whole reply reads with the key taken out, so
/// replies about different holders compare whole.
async fn taken_reply(rig: &Rig, key: &str) -> String {
    wire_of(
        rig.server
            .run_card_create(create(key, "backlog", None))
            .await,
    )
    .to_string()
    .replace(key, "KEY")
}

/// A NAMED LIMIT, not a guarantee: agents choose keys, and a taken key cannot be made
/// over, so `hylla_card_create` tells whether a key is held, private holder included.
/// The caller learns no word of the card. Its author and column differ between these
/// holders, so one reply for all shows it names neither. The person's own client may choose
/// a key for a private card. Our screens send a random one.
#[tokio::test]
async fn a_chosen_key_says_only_that_it_is_held_limit() {
    let rig = Rig::new().await;
    rig.server
        .run_card_create(CardCreateParams {
            author: "holder-writer".into(),
            ..create("held-moved", "backlog", None)
        })
        .await
        .expect("an agent's card, public first");
    rig.server
        .run_card_move(move_to("held-moved", "done", None))
        .await
        .expect("moved");
    rig.card("held-public", "ready", None).await;
    rig.set_private("done", true).await;
    rig.work()
        .create_card(
            hylla_work::NewCard {
                key: "held-his".into(),
                author: Author::new(hylla_work::DEVELOPER).expect("author"),
                title: "His".into(),
                column: "done".into(),
                body: "his words".into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["done"]).expect("columns"),
        )
        .await
        .expect("a card made in a private column");
    let before = rig.work().high_water().await.expect("pin");

    let public = taken_reply(&rig, "held-public").await;
    assert!(public.contains("already-exists"), "{public}");
    assert_eq!(taken_reply(&rig, "held-moved").await, public);
    assert_eq!(taken_reply(&rig, "held-his").await, public);
    for word in ["holder-writer", hylla_work::DEVELOPER, "\"done\""] {
        assert!(!public.contains(word), "{word} in {public}");
    }
    assert_eq!(rig.work().high_water().await.expect("pin"), before);
    assert_eq!(
        code_of(rig.server.run_card_get(get_card("held-moved")).await),
        "card-not-found",
        "held, and still out of sight"
    );
    let free = rig
        .server
        .run_card_create(create("held-by-no-one", "backlog", None))
        .await
        .expect("a free key");
    assert_eq!(free.card_id, "held-by-no-one");
}

// ------------------------------------------------- an answer to a question out of sight

fn absent_question(rig: &Rig) -> String {
    rig.work()
        .id_for(WorkNodeKind::Question, "no-such-question")
        .expect("id")
        .to_string()
}

/// The whole refusal of `params`, with the id it named taken out.
async fn answer_reply(rig: &Rig, params: QuestionAnswerParams) -> String {
    let named = params.question_id.clone();
    wire_of(rig.server.run_question_answer(params).await)
        .to_string()
        .replace(&named, "QUESTION")
}

/// A question on a private card is not there: every shape of answer gets an absent
/// question's whole reply, an answered question's "already answered" and an empty
/// answer's refusal included, and nothing is written.
#[tokio::test]
async fn an_answer_to_a_question_on_a_private_card_refuses_as_an_absent_one_does() {
    let rig = Rig::new().await;
    let open = rig.question_on("other").await;
    let answered = rig.question_on("other").await;
    rig.server
        .run_question_answer(answer_to(&answered))
        .await
        .expect("the control: a public card's question takes an answer");
    rig.set_private("backlog", true).await;
    let absent = absent_question(&rig);
    let before = rig.work().high_water().await.expect("pin");
    let follow_up = |question: &str| QuestionAnswerParams {
        follow_up: Some(FollowUpParams {
            title: "f".into(),
            refs: Vec::new(),
            work_refs: Vec::new(),
        }),
        ..answer_to(question)
    };
    let empty = |question: &str| QuestionAnswerParams {
        body: " ".into(),
        ..answer_to(question)
    };
    let says_absent = answer_reply(&rig, answer_to(&absent)).await;
    assert!(says_absent.contains("question-not-found"), "{says_absent}");
    for question in [&open, &answered] {
        assert_eq!(answer_reply(&rig, answer_to(question)).await, says_absent);
        assert_eq!(answer_reply(&rig, follow_up(question)).await, says_absent);
        assert_eq!(answer_reply(&rig, empty(question)).await, says_absent);
    }
    assert_eq!(rig.work().high_water().await.expect("pin"), before);
    rig.set_private("backlog", false).await;
    let card = rig
        .server
        .run_card_get(get_card("other"))
        .await
        .expect("the card");
    let question = card
        .questions
        .iter()
        .find(|q| q.node_id == open)
        .expect("the question");
    assert!(question.answers.is_empty(), "{:?}", question.answers);
    assert!(question.follow_ups.is_empty(), "{:?}", question.follow_ups);
}

/// Sight is the column a decision leaves the card in, as every other route has it, though
/// the card's row still says an open column.
#[tokio::test]
async fn an_answer_is_refused_on_a_card_a_decision_takes_private() {
    let rig = Rig::new().await;
    rig.card("going", "backlog", None).await;
    let going = rig.question_on("going").await;
    rig.decided_ahead("going").await;
    rig.set_private("done", true).await;
    let absent = absent_question(&rig);
    let before = rig.work().high_water().await.expect("pin");
    assert_eq!(
        answer_reply(&rig, answer_to(&going)).await,
        answer_reply(&rig, answer_to(&absent)).await,
        "the decision takes the card out of sight, though its row says an open column"
    );
    assert_eq!(rig.work().high_water().await.expect("pin"), before);
}

/// The other way round: a decision brings a card out, though its row says a private column.
#[tokio::test]
async fn an_answer_lands_on_a_card_a_decision_brings_out() {
    let rig = Rig::new().await;
    rig.card("coming", "ready", None).await;
    let coming = rig.question_on("coming").await;
    rig.decided_ahead("coming").await;
    rig.set_private("ready", true).await;
    rig.server
        .run_question_answer(answer_to(&coming))
        .await
        .expect("the decision brings the card out, though its row says a private column");
}

/// A pinned agent is refused before any of this, on any card, as it always was.
#[tokio::test]
async fn a_pinned_agent_is_still_refused_an_answer_before_sight_is_asked() {
    let rig = Rig::new().await;
    let question = rig.question_on("other").await;
    rig.set_private("backlog", true).await;
    let pinned = rig.pinned_with_settings("other").await;
    let refused = pinned
        .run_question_answer(answer_to(&question))
        .await
        .expect_err("orch only");
    assert!(
        matches!(refused, CardToolError::OrchOnly { .. }),
        "{refused:?}"
    );
}

/// The control. The person settles a request through `settings_request::record`, the
/// route `CardAnswerRunner::decide` takes, and no sight of an agent's stands in it. So
/// the tool refuses the request's question on a private card, and the person's Deny lands.
#[tokio::test]
async fn the_persons_decision_on_a_private_card_does_not_go_through_this_refusal() {
    let rig = Rig::new().await;
    rig.card("asked", "ready", None).await;
    let (question, _) = rig.asked_settings("asked").await;
    rig.set_private("ready", true).await;
    assert_eq!(
        code_of(
            rig.server
                .run_question_answer(answer_to(question.id.as_str()))
                .await
        ),
        "question-not-found"
    );
    let recorded = hylla_work::settings_request::record(
        rig.work(),
        rig.settings(),
        &question.id,
        &Author::new(hylla_work::DEVELOPER).expect("author"),
        hylla_settings::SettingsDecision::Deny { comment: None },
        None,
    )
    .await
    .expect("the person's decision");
    assert!(recorded.own, "the person's decision is recorded as theirs");
}

// ------------------------------------------------- a key printed from a stored name

impl Rig {
    /// Gives card `key`'s row the name `name`, with its own id still `key`'s. The card's
    /// id, for the checks.
    fn rename_row(&self, key: &str, name: &str) -> String {
        let id = self.id_of(key);
        self.damage(&format!(
            "UPDATE nodes SET name = '{name}' WHERE node_id = '{id}'"
        ));
        id
    }
}

/// The card's description of this damage: `other`'s id and `parent`'s name. The read
/// would print `card_id: parent` over `other`'s content, and a later write by that key
/// would land on the real `parent`. The row's own id decides, so the read fails loud,
/// and the real `parent` still reads as itself.
#[tokio::test]
async fn board_get_by_card_ids_refuses_a_row_named_for_another_card() {
    let rig = Rig::new().await;
    let shown = rig.board_json(named(&["other"])).await;
    assert_eq!(
        shown["cards"][0]["card_id"], "other",
        "the control: {shown}"
    );
    let other = rig.rename_row("other", "parent");

    let (read, lines) = logged_while(rig.server.run_board_get(named(&["other"]))).await;
    assert_sealed_and_logged(read.expect_err("the row's id says other"), &lines, &other);

    let real = rig.board_json(named(&["parent"])).await;
    assert_eq!(real["cards"][0]["card_id"], "parent", "{real}");
    assert_eq!(real["cards"][0]["node_id"], rig.id_of("parent"), "{real}");
}

/// Each other read that prints a card's key: none prints it from a name its id denies.
#[tokio::test]
async fn no_read_prints_a_key_from_a_row_named_for_another_card() {
    let rig = Rig::new().await;
    let on_other = rig.note_on("other", "my note", Vec::new()).await;
    let other = rig.rename_row("other", "parent");

    let (read, lines) = logged_while(rig.server.run_card_get(get_card("other"))).await;
    assert_sealed_and_logged(read.expect_err("card_get"), &lines, &other);

    let (read, lines) = logged_while(rig.server.run_board_entry_get(read_entry(&on_other))).await;
    assert_sealed_and_logged(read.expect_err("entry_get"), &lines, &other);

    let (read, lines) = logged_while(rig.server.run_board_get(BoardGetParams::default())).await;
    assert_sealed_and_logged(read.expect_err("the whole board"), &lines, &other);

    let (read, lines) = logged_while(
        rig.server
            .run_board_search(listing_params(serde_json::json!({"limit": 50}))),
    )
    .await;
    let Err(refused) = read else {
        panic!("a listing holding the row must fail");
    };
    let wire = serde_json::to_value(rmcp::ErrorData::from(refused)).expect("wire json");
    assert_eq!(
        wire["data"]["hylla_error"], "read-cannot-complete",
        "{wire}"
    );
    assert_logged(&lines, &other);
}

/// An answer's card is the card its question hangs on, so a name saying another is damage:
/// looking the card up by that name would ask about the wrong card.
#[tokio::test]
async fn an_answer_refuses_a_row_named_for_another_card_and_writes_nothing() {
    let rig = Rig::new().await;
    let question = rig.question_on("other").await;
    let other = rig.rename_row("other", "parent");
    let before = rig.work().high_water().await.expect("pin");
    let (read, lines) = logged_while(rig.server.run_question_answer(answer_to(&question))).await;
    assert_sealed_and_logged(read.expect_err("the row's id says other"), &lines, &other);
    assert_eq!(rig.work().high_water().await.expect("pin"), before);
}

#[tokio::test]
async fn a_children_read_prints_no_key_from_a_row_named_for_another_card() {
    let rig = Rig::new().await;
    let child = rig.rename_row("child", "other");
    let (read, lines) = logged_while(rig.server.run_card_children(children_of("parent"))).await;
    assert_sealed_and_logged(read.expect_err("the child's key"), &lines, &child);
}

#[tokio::test]
async fn a_card_read_prints_no_parent_key_from_a_row_named_for_another_card() {
    let rig = Rig::new().await;
    let parent = rig.rename_row("parent", "other");
    let (read, lines) = logged_while(rig.server.run_board_get(named(&["child"]))).await;
    assert_sealed_and_logged(read.expect_err("the parent's key"), &lines, &parent);
}

#[tokio::test]
async fn a_link_prints_no_key_from_a_row_named_for_another_card() {
    let rig = Rig::new().await;
    rig.note_on("other", "[x](./ref/s)", link_to_card("child"))
        .await;
    let child = rig.rename_row("child", "parent");
    let (read, lines) = logged_while(rig.server.run_board_get(named(&["other"]))).await;
    assert_sealed_and_logged(read.expect_err("the link's key"), &lines, &child);
}

/// A link to a comment prints its card's key too, so a mismatch fails as a card link's does,
/// rather than reading as a comment on no card.
#[tokio::test]
async fn a_comment_link_prints_no_key_from_a_row_named_for_another_card() {
    let rig = Rig::new().await;
    let said = rig.note_on("child", "said", Vec::new()).await;
    rig.note_on(
        "other",
        "[x](./ref/s)",
        vec![LinkWire {
            key: "s".into(),
            target: LinkTargetWire::Comment { node_id: said },
        }],
    )
    .await;
    let child = rig.rename_row("child", "parent");
    let (read, lines) = logged_while(rig.server.run_board_get(named(&["other"]))).await;
    assert_sealed_and_logged(
        read.expect_err("the comment link's card key"),
        &lines,
        &child,
    );
}

/// A decision's row is keyed by its request, and the request names its card, so damage
/// on one stops a write on that card and on no other. A name that resolves to nothing
/// asks about no card, and a start asks only about the cards it could name.
#[tokio::test]
async fn a_bad_decision_stops_a_write_on_its_own_card_and_no_other() {
    const SECRETS: &[&str] = &["settings_decisions", "invalid type"];
    let rig = Rig::new().await;
    rig.decided_ahead("parent").await;
    assert_eq!(
        hylla_test_support::sqlite_fault::damage_with(
            rig.settings_path.as_std_path(),
            "UPDATE settings_decisions SET recipients = '[1]'",
        ),
        1,
        "one decision to damage"
    );

    let written = rig
        .server
        .run_card_comment(note_params("other", "lands", Vec::new()))
        .await
        .expect("a comment on a healthy card");
    assert_eq!(written.card_id, "other");
    rig.server
        .run_card_move(move_to("other", "ready", Some(0)))
        .await
        .expect("a move of a healthy card");
    let start = wire_of(
        rig.server
            .run_card_comment(note_params("oth", "lands nowhere", Vec::new()))
            .await,
    );
    assert_eq!(
        start["data"]["hylla_error"], "card-key-not-whole",
        "{start}"
    );
    assert_eq!(
        code_of(
            rig.server
                .run_card_comment(note_params("nothing-here", "lands nowhere", Vec::new()))
                .await
        ),
        "card-not-found"
    );

    let before = rig.work().high_water().await.expect("pin");
    for name in ["parent", "par"] {
        let (answer, lines) = logged_while(rig.server.run_card_comment(note_params(
            name,
            "lands nowhere",
            Vec::new(),
        )))
        .await;
        assert_sealed(answer.expect_err("the decision is on this card"), SECRETS);
        assert_logged(&lines, "invalid type");
    }
    let (moved, lines) =
        logged_while(rig.server.run_card_move(move_to("parent", "ready", None))).await;
    assert_sealed(moved.expect_err("the decision is on this card"), SECRETS);
    assert_logged(&lines, "invalid type");
    assert_eq!(
        rig.work().high_water().await.expect("pin"),
        before,
        "a refusal wrote"
    );
}

/// With nowhere declared for decided work, only the decided card has no column to read.
#[tokio::test]
async fn an_undeclared_decided_column_stops_a_write_only_on_the_decided_card() {
    let rig = Rig::new().await;
    rig.decided_ahead("parent").await;
    let event = rig
        .settings()
        .vocab_event_get(hylla_work::settings_request::DECIDED_EVENT)
        .await
        .expect("read")
        .expect("seeded");
    rig.settings()
        .vocab_event_declare(&event.name, &event.scope, None)
        .await
        .expect("undeclare its column");

    let written = rig
        .server
        .run_card_comment(note_params("other", "lands", Vec::new()))
        .await
        .expect("a comment on a card with no decision");
    assert_eq!(written.card_id, "other");
    assert_eq!(
        code_of(
            rig.server
                .run_card_comment(note_params("parent", "lands nowhere", Vec::new()))
                .await
        ),
        "work-graph-failed"
    );
}
