//! The queue's tools as a serve runs them: what each reads on a large board, what it
//! may be stopped by, and the close of a row its writer may not see.

use super::big_board;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use big_board::{CARDS, COMMENTS, SettledBoard, settled_board};
use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{BoardAliases, BoardNames, QueueStateMeans, SettingsDb, shipped_board_queue};
use hylla_work::{DeclaredColumns, NewCard, QueueRules, ReceiptStage, WorkLimits};
use serde_json::json;

use super::*;
use crate::ScopeBinding;

const SET: &str = "hylla_assignment_set";
/// Every column these tests put a card in.
const COLUMNS: [&str; 4] = ["backlog", "ready", "done", "vault"];

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

fn limits() -> WorkLimits {
    WorkLimits::resolve(&cascade()).expect("limits")
}

fn no_aliases() -> BoardNames {
    BoardNames::new(
        BoardAliases {
            aliases: BTreeMap::new(),
        },
        Vec::new(),
    )
}

/// A write as it arrives on the wire, so what a call may leave out is what it says.
fn set_params(args: serde_json::Value) -> AssignmentSetParams {
    serde_json::from_value(args).expect("assignment_set arguments")
}

fn code(refused: CardToolError) -> serde_json::Value {
    let refused = rmcp::ErrorData::from(refused);
    refused.data.expect("a typed refusal")["hylla_error"].clone()
}

async fn serve_over(work: WorkGraph, settings: SettingsDb) -> HyllaServer {
    serve_limited(work, settings, limits()).await
}

async fn serve_limited(work: WorkGraph, settings: SettingsDb, limits: WorkLimits) -> HyllaServer {
    let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_settings(settings)
        .with_work_limits(limits)
        .with_work(work)
}

/// A row on `card` for `who`, written as if no column were private, so a test can
/// leave what it names hidden afterwards.
async fn assign_on(
    work: &WorkGraph,
    card: &WorkNode,
    duty: Option<&str>,
    who: &str,
    blocked_by: Vec<NodeId>,
    base: Option<uuid::Uuid>,
) -> hylla_work::Assignment {
    let mut queue = shipped_board_queue().expect("the seed");
    queue.triggers.clear();
    let sight = Sight::new(Reader::Agent, BTreeSet::new());
    let names = no_aliases();
    work.assignment_set(
        hylla_work::AssignmentSet {
            card: card.id.clone(),
            duty: duty.map(str::to_owned),
            owner: Some("orch".to_owned()),
            assignee: Some(who.to_owned()),
            rank: Some(1),
            state: queue.states[0].name.clone(),
            blocked_by,
            scope: "SECRET-scope".to_owned(),
            author: Author::new("orch").expect("author"),
        },
        base,
        QueueRules {
            queue: &queue,
            sight: &sight,
            names: &names,
        },
        &[who.to_owned()],
        &limits(),
    )
    .await
    .expect("the row")
}

/// A serve on an in-memory transport, past its handshake, so a tool is called by its
/// wire name through the same dispatch a client reaches.
struct Wire {
    writes: tokio::io::DuplexStream,
    reads: tokio::io::BufReader<tokio::io::DuplexStream>,
    next_id: u64,
    _running: rmcp::service::RunningService<rmcp::RoleServer, HyllaServer>,
}

async fn wire_send(writes: &mut tokio::io::DuplexStream, message: &serde_json::Value) {
    use tokio::io::AsyncWriteExt as _;
    writes
        .write_all(format!("{message}\n").as_bytes())
        .await
        .expect("send");
    writes.flush().await.expect("flush");
}

/// The answer to request `id`. Anything the serve volunteers meanwhile is passed over.
async fn wire_answer(
    reads: &mut tokio::io::BufReader<tokio::io::DuplexStream>,
    id: u64,
) -> serde_json::Value {
    use tokio::io::AsyncBufReadExt as _;
    loop {
        let mut line = String::new();
        let read = reads.read_line(&mut line).await.expect("read");
        assert!(read > 0, "the serve closed before answering {id}");
        let message: serde_json::Value = serde_json::from_str(&line).expect("a JSON-RPC line");
        if message["id"] == json!(id) {
            return message;
        }
    }
}

impl Wire {
    async fn open(server: HyllaServer) -> Self {
        use rmcp::ServiceExt as _;
        let (mut writes, server_reads) = tokio::io::duplex(1024 * 1024);
        let (server_writes, client_reads) = tokio::io::duplex(1024 * 1024);
        let mut reads = tokio::io::BufReader::new(client_reads);
        let (running, ()) = tokio::join!(server.serve((server_reads, server_writes)), async {
            wire_send(
                &mut writes,
                &json!({
                    "jsonrpc": "2.0", "id": 1, "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {},
                        "clientInfo": {"name": "card-assignments-test", "version": "0.1.0"},
                    },
                }),
            )
            .await;
            let init = wire_answer(&mut reads, 1).await;
            assert!(init.get("error").is_none(), "{init}");
            wire_send(
                &mut writes,
                &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            )
            .await;
        });
        Self {
            writes,
            reads,
            next_id: 2,
            _running: running.expect("handshake"),
        }
    }

    async fn call(&mut self, tool: &str, arguments: serde_json::Value) -> serde_json::Value {
        let id = self.next_id;
        self.next_id += 1;
        wire_send(
            &mut self.writes,
            &json!({
                "jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": tool, "arguments": arguments},
            }),
        )
        .await;
        wire_answer(&mut self.reads, id).await
    }

    /// The structured reply of a call that must land.
    async fn ok(&mut self, tool: &str, arguments: serde_json::Value) -> serde_json::Value {
        let response = self.call(tool, arguments).await;
        assert!(response.get("error").is_none(), "{tool}: {response}");
        assert_ne!(response["result"]["isError"], true, "{tool}: {response}");
        response["result"]["structuredContent"].clone()
    }
}

/// A board on real files, the shipped queue declared and `vault` the person's alone.
struct Board {
    dir: tempfile::TempDir,
    path: Utf8PathBuf,
}

impl Board {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let board = Self { dir, path };
        let settings = board.settings().await;
        hylla_work::board_columns(&settings).await.expect("columns");
        settings
            .board_column_add("vault", Some("Vault"))
            .await
            .expect("column");
        settings
            .board_column_set_private("vault", true)
            .await
            .expect("private");
        settings
            .seed_default_board_queue()
            .await
            .expect("the queue");
        settings
            .seed_default_board_delivery()
            .await
            .expect("the delivery row");
        board
    }

    async fn settings(&self) -> SettingsDb {
        SettingsDb::open(self.path.with_file_name("settings.db"))
            .await
            .expect("settings.db")
    }

    async fn work(&self) -> WorkGraph {
        WorkGraph::open_at(&self.path, &cascade())
            .await
            .expect("work.db")
    }

    async fn serve(&self) -> HyllaServer {
        serve_over(self.work().await, self.settings().await).await
    }

    /// A serve speaking as `name`, holding the live lock on `lock` when one is named.
    async fn serve_as(&self, name: &str, lock: Option<&str>) -> HyllaServer {
        let channel = crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new(name).expect("author"),
            None,
        );
        self.serve().await.with_board_channel(match lock {
            Some(lock) => channel.holding(
                hylla_settings::claim_board_name(self.dir.path(), lock).expect("the lock"),
            ),
            None => channel,
        })
    }

    async fn card(&self, key: &str, column: &str) -> WorkNode {
        self.work()
            .await
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: Author::new("b-maker").expect("author"),
                    title: key.to_owned(),
                    column: column.to_owned(),
                    body: "body".to_owned(),
                    to: Vec::new(),
                },
                &DeclaredColumns::new(COLUMNS).expect("columns"),
            )
            .await
            .expect("card")
    }

    /// A row written as if `vault` were public, so a test can leave it hidden later.
    async fn assign(
        &self,
        card: &WorkNode,
        duty: Option<&str>,
        who: &str,
        blocked_by: Vec<NodeId>,
        base: Option<uuid::Uuid>,
    ) -> hylla_work::Assignment {
        assign_on(&self.work().await, card, duty, who, blocked_by, base).await
    }

    /// A new version of the row `id`, whose content no decode can read.
    async fn corrupt(&self, id: &NodeId) {
        let work = self.work().await;
        let scope = hylla_model::Scope::Artifact(
            hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
        );
        let mut row = work.storage().get_node(&scope, id).await.expect("row");
        row.core.content = Some("{".into());
        row.version = hylla_model::SnapshotWindow::open(next_write(&work).await);
        work.storage()
            .apply(hylla_model::ChangeSet {
                scope,
                nodes: vec![row],
                edges: vec![],
                evict_file_paths: vec![],
            })
            .await
            .expect("corrupt legacy row");
    }
}

/// Queue DTOs expose assignment text, not thread text. A hidden duty must leave
/// all four replies, while visible work must still reach each real handler.
#[tokio::test]
async fn queue_tools_hide_private_assignments_beside_visible_controls() {
    let board = Board::new().await;
    let visible = board.card("visible-duty-card", "ready").await;
    let hidden = board.card("PRIVATE-card", "vault").await;
    board.card("visible-unassigned-card", "ready").await;
    let visible_row = board
        .assign(&visible, Some("visible-duty"), "b-x", Vec::new(), None)
        .await;
    let hidden_row = board
        .assign(&hidden, Some("PRIVATE-duty"), "b-x", Vec::new(), None)
        .await;
    let work = board.work().await;
    let mut declaration = shipped_board_queue().expect("the seed");
    declaration.triggers.clear();
    let sight = Sight::new(Reader::Agent, BTreeSet::new());
    let names = no_aliases();
    // Missing ownership is a finding even outside the queue's eligible columns.
    for row in [&visible_row, &hidden_row] {
        work.assignment_set(
            hylla_work::AssignmentSet {
                card: row.record.card.clone(),
                duty: row.record.duty.clone(),
                owner: None,
                assignee: row.record.assignee.clone(),
                rank: row.record.rank,
                state: row.record.state.clone(),
                blocked_by: row.record.blocked_by.clone(),
                scope: row.scope.clone(),
                author: Author::new("orch").expect("author"),
            },
            Some(row.version),
            QueueRules {
                queue: &declaration,
                sight: &sight,
                names: &names,
            },
            &["b-x".to_owned()],
            &limits(),
        )
        .await
        .expect("an accepted unowned assignment");
    }
    let stored = work
        .assignment(&hidden.id, Some("PRIVATE-duty"))
        .await
        .expect("stored private assignment")
        .expect("the negative assertion has a real hidden row");
    assert_eq!(stored.id, hidden_row.id);
    assert_eq!(stored.record.duty.as_deref(), Some("PRIVATE-duty"));
    assert_eq!(stored.record.owner, None, "the hidden row is unowned");
    assert!(!stored.scope.is_empty(), "the hidden row holds real text");

    let serve = board.serve_as("b-x", None).await;
    let next = serve.run_board_next().await.expect("next");
    let available = serve.run_board_available().await.expect("available");
    for (route, answer) in [
        ("hylla_board_next", next),
        ("hylla_board_available", available),
    ] {
        let assignment = answer.assignment.as_ref().expect("visible work is offered");
        assert_eq!(
            assignment.assignment_id.as_deref(),
            Some(visible_row.id.as_str())
        );
        assert_eq!(
            assignment.scope.as_deref(),
            Some(visible_row.scope.as_str())
        );
        let text = serde_json::to_string(&answer).expect("json");
        assert!(!text.contains("PRIVATE-"), "{route}: {text}");
    }

    let queue = serve
        .run_board_queue(BoardQueueParams::default())
        .await
        .expect("queue");
    assert_eq!(queue.rows.len(), 1, "{queue:?}");
    assert_eq!(queue.rows[0].assignment_id, visible_row.id.to_string());
    assert_eq!(queue.rows[0].duty.as_deref(), Some("visible-duty"));
    assert!(!queue.truncated, "the private row is not a remaining page");
    let text = serde_json::to_string(&queue).expect("json");
    assert!(!text.contains("PRIVATE-"), "hylla_board_queue: {text}");

    let holes = serve.run_board_holes().await.expect("holes");
    let unowned: Vec<_> = holes
        .rows
        .iter()
        .filter(|row| row.state == "unowned")
        .collect();
    assert_eq!(
        unowned.len(),
        1,
        "only the visible defect is returned: {holes:?}"
    );
    assert_eq!(unowned[0].card_id, "visible-duty-card");
    assert_eq!(
        unowned[0].assignment_id.as_deref(),
        Some(visible_row.id.as_str())
    );
    assert_eq!(unowned[0].duty.as_deref(), Some("visible-duty"));
    assert_eq!(unowned[0].owner, None);
    assert!(
        holes
            .rows
            .iter()
            .any(|row| { row.card_id == "visible-unassigned-card" && row.state == "unassigned" }),
        "the visible unassigned control must be found: {holes:?}"
    );
    assert!(
        holes.hidden_rows.is_empty(),
        "a live private card has no close handle"
    );
    let text = serde_json::to_string(&holes).expect("json");
    assert!(!text.contains("PRIVATE-"), "hylla_board_holes: {text}");
}

async fn next_write(work: &WorkGraph) -> Snapshot {
    Snapshot::committed(work.high_water().await.expect("mark").value() / Snapshot::SCALE + 1)
        .expect("next")
}

/// One corrupt receipt on a card says nothing of who wrote on it, so it fails neither a
/// comment naming a writer nor a row given to one. A whole thread read does fail on it,
/// the control that this fixture bites.
#[tokio::test]
async fn a_corrupt_receipt_fails_no_write_naming_a_writer_on_its_card() {
    let board = Board::new().await;
    let card = board.card("bad-receipt", "backlog").await;
    let work = board.work().await;
    let comment = work
        .create(
            hylla_work::NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "said".to_owned(),
                author: Author::new("b-writer").expect("author"),
                body: "said".to_owned(),
                to: Vec::new(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
    let receipt = work
        .record_receipt(
            &comment.id,
            &Author::new("b-writer").expect("author"),
            ReceiptStage::Received,
        )
        .await
        .expect("receipt");
    board.corrupt(&receipt.node.id).await;
    let at = work.high_water().await.expect("mark");
    assert!(
        work.card_thread_head_at(&card.id, at).await.is_err(),
        "control: the whole thread read fails on this row"
    );

    let serve = board.serve().await;
    serve
        .run_card_comment(CardCommentParams {
            card_key: Some("bad-receipt".to_owned()),
            author: Some("b-author".to_owned()),
            body: "for you".to_owned(),
            to: vec!["b-writer".to_owned()],
            ..CardCommentParams::default()
        })
        .await
        .expect("a comment naming a writer");
    let written = serve
        .run_assignment_set(set_params(json!({
            "card_key": "bad-receipt",
            "author": "b-author",
            "assignee": "b-writer",
            "rank": 1,
            "state": "queued",
            "scope": "the scope",
        })))
        .await
        .expect("a row given to a writer");
    assert_eq!(written.assignee.as_deref(), Some("b-writer"));
}

/// A card with no row has no one left. Any other node a thread names and does not have
/// is damage, and fails loud.
#[tokio::test]
async fn a_node_missing_from_a_thread_fails_loud_and_a_card_gone_has_no_writers() {
    let board = Board::new().await;
    let serve = board.serve().await;
    let work = board.work().await;
    let gone = work
        .id_for(WorkNodeKind::Card, "never-written")
        .expect("id");
    let known = serve
        .known_besides_sessions(SET, Some(&gone))
        .await
        .expect("a card gone is no failure");
    assert!(!known.iter().any(|name| name == "b-maker"), "{known:?}");

    let card = board.card("damaged", "backlog").await;
    let known = serve
        .known_besides_sessions(SET, Some(&card.id))
        .await
        .expect("the control");
    assert!(known.iter().any(|name| name == "b-maker"), "{known:?}");

    let scope = hylla_model::Scope::Artifact(
        hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope"),
    );
    let at = next_write(&work).await;
    work.storage()
        .apply(hylla_model::ChangeSet {
            scope: scope.clone(),
            nodes: vec![],
            edges: vec![hylla_model::Edge {
                from: work.id_for(WorkNodeKind::Comment, "ghost").expect("id"),
                to: card.id.clone(),
                edge_family: hylla_model::EdgeFamily::DependsOn,
                relation_kind: Some("on".into()),
                scope,
                algo_provenance: "fixture".into(),
                confidence: 1.0,
                confidence_tier: hylla_model::ConfidenceTier::Extracted,
                veracity: None,
                version: hylla_model::SnapshotWindow::open(at),
                span: None,
            }],
            evict_file_paths: vec![],
        })
        .await
        .expect("an edge from no node");
    let failed = serve
        .known_besides_sessions(SET, Some(&card.id))
        .await
        .expect_err("a missing entry fails loud");
    assert!(
        matches!(failed, CardToolError::ReadCannotComplete { .. }),
        "{failed}"
    );
}

/// What each queue tool reads on a board of real size. The count is the file reader's
/// own: each row it returned with its content, nodes alone. It leaves out edges, each
/// write's reads through the writer connection, and `settings.db`, so it says what a
/// tool pays for the board's rows and no more than that.
///
/// A tool reads a view for its answer and its work call reads its own, so the limit is
/// twice what `queue_move_cost` in `hylla-work` allows a work call. A whole head is the
/// control: it must cost more than any limit here.
#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn the_queue_tools_read_what_they_name_on_a_big_board() {
    let SettledBoard {
        path,
        work: board_work,
        dir: _dir,
        ..
    } = settled_board().await;
    let settings = SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings.db");
    let columns = hylla_work::board_columns(&settings).await.expect("columns");
    settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    let declared = columns.declared().expect("declared");
    let shipped = shipped_board_queue().expect("the seed");
    let started = shipped
        .states
        .iter()
        .find(|state| state.means == QueueStateMeans::Active)
        .expect("declared")
        .name
        .clone();
    let card_in = |key: &str, column: &str| NewCard {
        key: key.to_owned(),
        author: Author::new("b-one").expect("author"),
        title: key.to_owned(),
        column: column.to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    };
    board_work
        .create_card(card_in("gate", "backlog"), &declared)
        .await
        .expect("card");
    let thin = board_work
        .create_card(card_in("thin", "ready"), &declared)
        .await
        .expect("card");
    board_work
        .create_card(card_in("waits", "ready"), &declared)
        .await
        .expect("card");
    let serve = serve_over(board_work, settings).await.with_board_channel(
        crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            Author::new("b-one").expect("author"),
            None,
        ),
    );
    let work = serve.work_for("test").expect("work");
    let rows = || work.reader_payload_row_count().expect("the file's counter");
    // Two rows on the board by the last call, and a few each write of them reads.
    let limit = 2 * (2 * 3 + 32);
    let whole_board = (CARDS + COMMENTS) as u64;
    assert!(
        limit < whole_board,
        "a limit a head would pass says nothing"
    );

    let before = rows();
    work.head().await.expect("the control");
    let whole = rows() - before;
    assert!(whole >= whole_board, "the counter sees a head: {whole}");

    let before = rows();
    serve
        .run_assignment_set(set_params(json!({
            "card_key": "waits",
            "author": "b-one",
            "assignee": "b-one",
            "rank": 2,
            "state": "queued",
            "blocked_by": ["gate"],
            "scope": "the scope",
        })))
        .await
        .expect("set with a blocker");
    let cost = rows() - before;
    eprintln!("hylla_assignment_set with a blocker payload_rows={cost}");
    assert!(cost <= limit, "hylla_assignment_set read {cost} rows");

    let before = rows();
    serve
        .run_assignment_set(set_params(json!({
            "card_key": "thin",
            "author": "b-one",
            "assignee": "b-one",
            "rank": 1,
            "state": "queued",
            "scope": "the scope",
        })))
        .await
        .expect("set, handing over");
    let cost = rows() - before;
    eprintln!("hylla_assignment_set handing over payload_rows={cost}");
    assert!(cost <= limit, "hylla_assignment_set read {cost} rows");

    let before = rows();
    let next = serve.run_board_next().await.expect("next");
    let cost = rows() - before;
    eprintln!("hylla_board_next payload_rows={cost}");
    assert!(cost <= limit, "hylla_board_next read {cost} rows");
    assert_eq!(next.status, "next", "{next:?}");
    let on = next.assignment.expect("the row on thin");

    let before = rows();
    let free = serve.run_board_available().await.expect("available");
    let cost = rows() - before;
    eprintln!("hylla_board_available payload_rows={cost}");
    assert!(cost <= limit, "hylla_board_available read {cost} rows");
    assert_eq!(free.status, "next", "{free:?}");

    let before = rows();
    serve
        .run_assignment_report(AssignmentReportParams {
            assignment_id: on.assignment_id.expect("its id"),
            version: on.version,
            state: started,
            note: None,
        })
        .await
        .expect("reported");
    let cost = rows() - before;
    eprintln!("hylla_assignment_report payload_rows={cost}");
    assert!(cost <= limit, "hylla_assignment_report read {cost} rows");

    let before = rows();
    let known = serve
        .known_besides_sessions(SET, Some(&thin.id))
        .await
        .expect("known");
    let cost = rows() - before;
    eprintln!("known_besides_sessions payload_rows={cost}");
    assert!(known.iter().any(|name| name == "b-one"), "{known:?}");
    // The card, the queue's line on it, and nothing else this test wrote there.
    assert!(cost <= 4, "known_besides_sessions read {cost} rows");
}

/// A row written after the view was read names a card the view has no word of. That
/// silence does not say the card is gone, so a private one is still refused.
#[tokio::test]
async fn a_blocker_row_newer_than_the_view_goes_by_its_card() {
    let board = Board::new().await;
    let serve = board.serve().await;
    let work = serve.work_for(SET).expect("work");
    let private = board.card("private", "vault").await;
    let public = board.card("public", "backlog").await;
    let stale = work.queue_view(&[]).await.expect("view");

    let private_row = board.assign(&private, None, "b-x", Vec::new(), None).await;
    let public_row = board.assign(&public, None, "b-x", Vec::new(), None).await;
    assert!(
        !stale.ids_contains(&private.id),
        "control: the view is older"
    );

    let refused = serve
        .queue_blocker(work, SET, private_row.id.as_str(), &stale, &[])
        .await
        .expect_err("a private blocker");
    assert_eq!(code(refused), json!("assignment-invalid"));
    assert_eq!(
        serve
            .queue_blocker(work, SET, public_row.id.as_str(), &stale, &[])
            .await
            .expect("the control"),
        public_row.id
    );
}

/// A row id can be built from a guessed key, so one out of sight must answer as an id
/// naming nothing. A row on a card deleted from a column in sight stays nameable, since
/// only finishing can end it.
#[tokio::test]
async fn a_blocker_row_on_a_deleted_card_goes_by_where_the_card_stood() {
    let board = Board::new().await;
    let serve = board.serve().await;
    let work = serve.work_for(SET).expect("work");
    let private = board.card("private", "vault").await;
    let public = board.card("public", "backlog").await;
    let private_row = board.assign(&private, None, "b-x", Vec::new(), None).await;
    let public_row = board.assign(&public, None, "b-x", Vec::new(), None).await;
    work.delete_card(&private).await.expect("deleted");
    work.delete_card(&public).await.expect("deleted");
    let view = work.queue_view(&[]).await.expect("view");

    let refused = serve
        .queue_blocker(work, SET, private_row.id.as_str(), &view, &[])
        .await
        .expect_err("a row out of sight");
    assert_eq!(code(refused), json!("assignment-invalid"));
    let nothing = private_row.id.as_str().replace("private", "never-written");
    let refused = serve
        .queue_blocker(work, SET, &nothing, &view, &[])
        .await
        .expect_err("a row that does not exist");
    assert_eq!(code(refused), json!("assignment-invalid"));
    assert_eq!(
        serve
            .queue_blocker(work, SET, public_row.id.as_str(), &view, &[])
            .await
            .expect("the control"),
        public_row.id
    );
}

/// Two hidden rows are listed by handle, since row order follows the ids that hold the
/// keys and would tell how those keys sort.
#[tokio::test]
async fn hidden_rows_are_listed_by_handle() {
    let board = Board::new().await;
    for key in ["a-key", "b-key", "c-key"] {
        let card = board.card(key, "vault").await;
        board.assign(&card, None, "b-x", Vec::new(), None).await;
        board
            .work()
            .await
            .delete_card(&card)
            .await
            .expect("deleted");
    }
    let holder = board.serve_as("orch", Some("orch")).await;
    let holes = holder.run_board_holes().await.expect("holes");
    let handles: Vec<&str> = holes
        .hidden_rows
        .iter()
        .map(|row| row.close_handle.as_str())
        .collect();
    assert_eq!(handles.len(), 3, "{holes:?}");
    let mut sorted = handles.clone();
    sorted.sort_unstable();
    assert_eq!(handles, sorted, "{holes:?}");
}

/// A limit lowered after a row was written must not leave a row no write can finish,
/// and a refusal would tell the holder how long the hidden scope is.
#[tokio::test]
async fn a_lowered_limit_does_not_strand_a_hidden_row() {
    let board = Board::new().await;
    let vault = board.card("key", "vault").await;
    let row = board.assign(&vault, None, "b-x", Vec::new(), None).await;
    let work = board.work().await;
    work.delete_card(&vault).await.expect("deleted");
    assert!(row.scope.chars().count() > 1, "control: a scope to refuse");
    let serve = board.serve_as("orch", Some("orch")).await;
    let declared = serve.queue_declared(SET).await.expect("declared");
    let mut declared_limits = Cascade::new();
    declared_limits.push(
        Layer::defaults(
            "[work.limits]\ntitle_max_chars = 200\nbody_max_chars = 1\nkey_max_chars = 200\nassignment_read_max_cards = 200\n",
        )
        .expect("a tight limit"),
    );
    let tight = WorkLimits::resolve(&declared_limits).expect("limits");
    assert!(
        tight.check_body("scope", &row.scope).is_err(),
        "control: it would refuse"
    );

    let closed = work
        .close_hidden_row(
            row.version,
            "done",
            Author::new("orch").expect("author"),
            declared.rules(),
            &tight,
        )
        .await
        .expect("the close")
        .expect("the row");
    assert_eq!(closed.record.state, "done");
}

/// A rival can rewrite a row between the work call and the view its answer is built on,
/// and no row need name that blocker any more. The answer still names what it read.
#[tokio::test]
async fn an_answer_names_a_blocker_its_row_stopped_naming_since() {
    let board = Board::new().await;
    let serve = board.serve().await;
    let work = serve.work_for("hylla_board_next").expect("work");
    let gate = board.card("gate", "backlog").await;
    let on = board.card("on", "ready").await;
    let row = board
        .assign(&on, None, "b-x", vec![gate.id.clone()], None)
        .await;
    let declared = serve
        .queue_declared("hylla_board_next")
        .await
        .expect("declared");
    let next = work
        .queue_next("b-x", declared.rules())
        .await
        .expect("next");

    board
        .assign(&on, None, "b-x", Vec::new(), Some(row.version))
        .await;
    let answer = next_answer(work, &declared, "hylla_board_next", "b-x", next)
        .await
        .expect("the answer");
    let waits = &answer.waiting[0].assignment;
    assert_eq!(waits.blocked_by, vec![gate.id.to_string()], "{answer:?}");
    assert_eq!(waits.blocked_out_of_sight, None, "{answer:?}");
}

/// A hidden row is told of and closed only by a serve that holds the queue's holder's
/// name, and that serve learns nothing of the row: a close names no other argument and
/// its reply carries no key, duty or note.
#[tokio::test]
async fn a_close_by_handle_is_the_queue_holders_alone_and_names_nothing() {
    let board = Board::new().await;
    let vault = board.card("SECRET-key", "vault").await;
    let row = board
        .assign(&vault, Some("SECRET-duty"), "b-x", Vec::new(), None)
        .await;
    let work = board.work().await;
    work.delete_card(&vault).await.expect("deleted");
    let close = |handle: &str, author: &str, state: &str| {
        set_params(json!({"close_handle": handle, "author": author, "state": state}))
    };
    let handle = row.version.to_string();

    for (what, serve) in [
        ("no channel", board.serve().await),
        ("no lock", board.serve_as("orch", None).await),
        ("another's serve", board.serve_as("b-x", Some("b-x")).await),
        ("another's lock", board.serve_as("orch", Some("b-y")).await),
    ] {
        let holes = serve.run_board_holes().await.expect(what);
        assert!(holes.hidden_rows.is_empty(), "{what}: {holes:?}");
        assert!(holes.hidden_rows_withheld, "{what}: {holes:?}");
        let refused = serve
            .run_assignment_set(close(&handle, "orch", "done"))
            .await
            .expect_err(what);
        assert_eq!(code(refused), json!("holder-not-bound"), "{what}");
    }
    assert_eq!(
        work.assignment(&vault.id, Some("SECRET-duty"))
            .await
            .expect("read")
            .expect("there")
            .version,
        row.version,
        "nothing was closed"
    );

    let holder = board.serve_as("orch", Some("orch")).await;
    let holes = holder.run_board_holes().await.expect("holes");
    assert_eq!(holes.hidden_rows.len(), 1, "{holes:?}");
    assert!(!holes.hidden_rows_withheld, "{holes:?}");
    assert_eq!(holes.hidden_rows[0].kind, "card_gone_out_of_sight");
    assert_eq!(holes.hidden_rows[0].close_handle, handle);
    let shown = serde_json::to_string(&holes).expect("json");
    assert!(!shown.contains("SECRET"), "{shown}");

    let refused = holder
        .run_assignment_set(close(&handle, "b-x", "done"))
        .await
        .expect_err("another writer");
    assert_eq!(code(refused), json!("holder-not-bound"));
    let refused = holder
        .run_assignment_set(close(&handle, "orch", "queued"))
        .await
        .expect_err("a state that does not finish");
    assert_eq!(code(refused), json!("assignment-invalid"));
    for extra in [
        json!({"card_key": "SECRET-key"}),
        json!({"duty": "SECRET-duty"}),
        json!({"scope": "a new scope"}),
        json!({"version": handle}),
        json!({"owner": "orch"}),
        json!({"assignee": "b-x"}),
        json!({"rank": 1}),
        json!({"blocked_by": ["some-card"]}),
        json!({"repair_row": "some-row"}),
    ] {
        let mut args = json!({"close_handle": handle, "author": "orch", "state": "done"});
        args.as_object_mut()
            .expect("an object")
            .extend(extra.as_object().expect("an object").clone());
        let refused = holder
            .run_assignment_set(set_params(args))
            .await
            .expect_err("a handle goes alone");
        assert_eq!(code(refused), json!("assignment-invalid"), "{extra}");
    }

    let closed = holder
        .run_assignment_set(close(&handle, "orch", "done"))
        .await
        .expect("the close");
    let reply = serde_json::to_value(&closed).expect("json");
    let mut keys: Vec<&str> = reply
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["at", "author", "state", "version"], "{reply}");
    assert!(!reply.to_string().contains("SECRET"), "{reply}");
    assert_eq!(closed.state, "done");
    let holes = holder.run_board_holes().await.expect("holes");
    assert!(holes.hidden_rows.is_empty(), "{holes:?}");
}

/// The whole of what a refusal says, so two can be compared.
fn said(refused: CardToolError) -> String {
    let refused = rmcp::ErrorData::from(refused);
    format!("{} {:?}", refused.message, refused.data)
}

/// A settle spending a hidden row's offer is a write of that row, so its handle moves
/// though nothing closed it. The old handle gets the one refusal, and the new one closes.
#[tokio::test]
async fn a_handle_goes_stale_when_a_settle_rewrites_its_row() {
    let board = Board::new().await;
    let vault = board.card("SECRET-key", "vault").await;
    board.assign(&vault, None, "b-x", Vec::new(), None).await;
    let work = board.work().await;
    let mut queue = shipped_board_queue().expect("the seed");
    queue.eligible_columns.push("vault".to_owned());
    let public = Sight::new(Reader::Agent, BTreeSet::new());
    let names = no_aliases();
    work.queue_owed_check(
        "b-x",
        QueueRules {
            queue: &queue,
            sight: &public,
            names: &names,
        },
    )
    .await
    .expect("look")
    .expect("told while it read as public");
    let told = work.node(&vault.id).await.expect("the card");
    work.delete_card(&told).await.expect("deleted");

    let holder = board.serve_as("orch", Some("orch")).await;
    let holes = holder.run_board_holes().await.expect("holes");
    let stale = holes.hidden_rows[0].close_handle.clone();
    let close = |handle: &str| {
        set_params(json!({"close_handle": handle, "author": "orch", "state": "done"}))
    };
    let unknown = holder
        .run_assignment_set(close("00000000-0000-4000-8000-000000000000"))
        .await
        .expect_err("a handle naming nothing");

    let declared = holder.queue_declared(SET).await.expect("declared");
    work.queue_available("b-x", declared.rules())
        .await
        .expect("available");
    let holes = holder.run_board_holes().await.expect("holes");
    let fresh = holes.hidden_rows[0].close_handle.clone();
    assert_ne!(fresh, stale, "the settle moved it");

    let refused = holder
        .run_assignment_set(close(&stale))
        .await
        .expect_err("a handle gone stale");
    assert_eq!(said(refused), said(unknown));
    let closed = holder
        .run_assignment_set(close(&fresh))
        .await
        .expect("the close");
    assert_eq!(closed.state, "done");
}

/// A close frees the hidden row's own assignee for its next work, and that line names
/// the card it goes on and nothing of the row closed.
#[tokio::test]
async fn a_close_hands_the_hidden_rows_assignee_its_next_work() {
    let board = Board::new().await;
    let vault = board.card("SECRET-key", "vault").await;
    let hidden = board.assign(&vault, None, "b-x", Vec::new(), None).await;
    let later = board.card("later", "ready").await;
    board.assign(&later, None, "b-x", Vec::new(), None).await;
    let work = board.work().await;
    work.delete_card(&vault).await.expect("deleted");
    assert_eq!(
        work.assignment(&later.id, None)
            .await
            .expect("read")
            .expect("there")
            .record
            .offer,
        None,
        "control: no line yet"
    );

    let holder = board.serve_as("orch", Some("orch")).await;
    holder
        .run_assignment_set(set_params(json!({
            "close_handle": hidden.version.to_string(),
            "author": "orch",
            "state": "done",
        })))
        .await
        .expect("the close");

    let offer = work
        .assignment(&later.id, None)
        .await
        .expect("read")
        .expect("there")
        .record
        .offer
        .expect("told");
    let line = work.node(&offer.line).await.expect("the line");
    assert!(line.body.contains("Next work for b-x"), "{}", line.body);
    assert!(!line.body.contains("SECRET"), "{}", line.body);
}

/// A row that cannot be read is repaired only by a serve holding the queue's holder's
/// name, and that serve learns nothing of it. A repair names no other argument, its
/// reply carries no key or duty, and whatever else an id names gets one refusal.
#[tokio::test]
async fn a_repair_is_the_queue_holders_alone_and_names_nothing() {
    let board = Board::new().await;
    let card = board.card("SECRET-key", "ready").await;
    let bad = board
        .assign(&card, Some("SECRET-duty"), "b-x", Vec::new(), None)
        .await;
    let other = board.card("other", "ready").await;
    let good = board.assign(&other, None, "b-y", Vec::new(), None).await;
    board.corrupt(&bad.id).await;
    let work = board.work().await;
    assert!(
        work.assignment(&card.id, Some("SECRET-duty"))
            .await
            .is_err(),
        "control: the row cannot be read"
    );
    let repair = |id: &str, author: &str, state: &str| {
        set_params(json!({"repair_row": id, "author": author, "state": state}))
    };
    let bad_id = bad.id.as_str();

    for (what, serve) in [
        ("no channel", board.serve().await),
        ("no lock", board.serve_as("orch", None).await),
        ("another's serve", board.serve_as("b-x", Some("b-x")).await),
        ("another's lock", board.serve_as("orch", Some("b-y")).await),
    ] {
        let refused = serve
            .run_assignment_set(repair(bad_id, "orch", "done"))
            .await
            .expect_err(what);
        assert_eq!(code(refused), json!("holder-not-bound"), "{what}");
    }
    assert!(
        work.assignment(&card.id, Some("SECRET-duty"))
            .await
            .is_err(),
        "nothing was repaired"
    );

    let holder = board.serve_as("orch", Some("orch")).await;
    let refused = holder
        .run_assignment_set(repair(bad_id, "b-x", "done"))
        .await
        .expect_err("another writer");
    assert_eq!(code(refused), json!("holder-not-bound"));
    let refused = holder
        .run_assignment_set(repair(bad_id, "orch", "queued"))
        .await
        .expect_err("a state that does not finish");
    assert_eq!(code(refused), json!("assignment-invalid"));
    for extra in [
        json!({"card_key": "SECRET-key"}),
        json!({"duty": "SECRET-duty"}),
        json!({"scope": "a new scope"}),
        json!({"version": bad.version.to_string()}),
        json!({"owner": "orch"}),
        json!({"assignee": "b-x"}),
        json!({"rank": 1}),
        json!({"blocked_by": ["some-card"]}),
        json!({"close_handle": bad.version.to_string()}),
    ] {
        let mut args = json!({"repair_row": bad_id, "author": "orch", "state": "done"});
        args.as_object_mut()
            .expect("an object")
            .extend(extra.as_object().expect("an object").clone());
        let refused = holder
            .run_assignment_set(set_params(args))
            .await
            .expect_err("a repair goes alone");
        assert_eq!(code(refused), json!("assignment-invalid"), "{extra}");
    }

    let nothing = said(
        holder
            .run_assignment_set(repair(
                "hylla.work@main/assignment/no-such-row",
                "orch",
                "done",
            ))
            .await
            .expect_err("an id naming nothing"),
    );
    for wrong in [
        good.id.as_str(),
        card.id.as_str(),
        "not-an-id",
        "hylla.work@main/assignment/",
    ] {
        let refused = holder
            .run_assignment_set(repair(wrong, "orch", "done"))
            .await
            .expect_err(wrong);
        assert_eq!(said(refused), nothing, "{wrong}");
    }

    let repaired = holder
        .run_assignment_set(repair(bad_id, "orch", "done"))
        .await
        .expect("the repair");
    let reply = serde_json::to_value(&repaired).expect("json");
    let mut keys: Vec<&str> = reply
        .as_object()
        .expect("an object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["at", "author", "repair_warning", "state", "version"],
        "{reply}"
    );
    assert!(!reply.to_string().contains("SECRET"), "{reply}");
    let warned = reply["repair_warning"].as_str().expect("said");
    for word in ["newer build", "old bytes stay closed", "no tool restores"] {
        assert!(warned.contains(word), "{word}: {warned}");
    }

    let refused = holder
        .run_assignment_set(repair(bad_id, "orch", "done"))
        .await
        .expect_err("a row that reads now");
    assert_eq!(said(refused), nothing);
    let read = work
        .assignment(&card.id, Some("SECRET-duty"))
        .await
        .expect("it reads")
        .expect("there");
    assert_eq!(read.record.state, "done");
    assert_eq!(read.record.assignee, None);
    let next = board
        .serve_as("b-y", Some("b-y"))
        .await
        .run_board_next()
        .await
        .expect("the queue reads again");
    assert_eq!(next.status, "next", "{next:?}");
}

/// Two bad rows: the repair of one stands, and its reply names the other, since the
/// release it runs goes on past that one and says so.
#[tokio::test]
async fn a_repair_says_so_when_another_row_is_still_bad() {
    let board = Board::new().await;
    let first_on = board.card("first", "ready").await;
    let first = board.assign(&first_on, None, "b-x", Vec::new(), None).await;
    let second_on = board.card("second", "ready").await;
    let second = board
        .assign(&second_on, None, "b-y", Vec::new(), None)
        .await;
    let waits_on = board.card("waits", "ready").await;
    board
        .assign(&waits_on, None, "b-z", vec![first.id.clone()], None)
        .await;
    board.corrupt(&first.id).await;
    board.corrupt(&second.id).await;

    let holder = board.serve_as("orch", Some("orch")).await;
    let repaired = holder
        .run_assignment_set(set_params(json!({
            "repair_row": first.id.as_str(),
            "author": "orch",
            "state": "done",
        })))
        .await
        .expect("the repair stands");
    let said = repaired.queue_push_failed.expect("it says so");
    assert!(said.contains(second.id.as_str()), "{said}");
    let work = board.work().await;
    assert_eq!(
        work.assignment(&first_on.id, None)
            .await
            .expect("it reads")
            .expect("there")
            .record
            .state,
        "done"
    );
}

const ASSIGNMENTS: &str = "hylla_card_assignments";
/// Where the most cards one read may name is declared: the `work.limits` row.
const MAX_CARDS_KEY: &str = "work.limits.assignment_read_max_cards";
/// Every field one duty carries, the optional ones as `{"value": …}`.
const DUTY_FIELDS: [&str; 13] = [
    "assignee",
    "assignment_id",
    "blocked_by",
    "blocked_out_of_sight",
    "duty",
    "handover_generation",
    "held_by",
    "note",
    "owner",
    "rank",
    "started_by",
    "state",
    "version",
];
/// The fields that may be stored as none, so a reply says `{"value": null}` for them.
const OPTIONAL_FIELDS: [&str; 8] = [
    "assignee",
    "duty",
    "handover_generation",
    "held_by",
    "note",
    "owner",
    "rank",
    "started_by",
];

/// The entry a reply holds for `key`.
fn card_entry<'a>(reply: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    reply["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .find(|card| card["card_id"] == json!(key))
        .unwrap_or_else(|| panic!("no entry for {key}: {reply}"))
}

fn sorted_keys(value: &serde_json::Value) -> Vec<String> {
    let mut keys: Vec<String> = value
        .as_object()
        .unwrap_or_else(|| panic!("an object: {value}"))
        .keys()
        .cloned()
        .collect();
    keys.sort_unstable();
    keys
}

/// The read names cards by key and answers each with its duties, every stored none
/// said as a value of null. A blocker on a private card is counted and never named.
/// What it reads grows with the cards named, never with the board: a whole head is
/// the control, and costs more than the limit here.
#[allow(clippy::too_many_lines)]
#[tokio::test(flavor = "multi_thread")]
async fn card_assignments_answers_each_named_card_on_a_big_board() {
    let SettledBoard {
        path,
        work: board_work,
        dir: _dir,
        ..
    } = settled_board().await;
    let settings = SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings.db");
    hylla_work::board_columns(&settings).await.expect("columns");
    settings
        .board_column_add("vault", Some("Vault"))
        .await
        .expect("column");
    settings
        .board_column_set_private("vault", true)
        .await
        .expect("private");
    settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    let declared = hylla_work::board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let card_in = |key: &str, column: &str| NewCard {
        key: key.to_owned(),
        author: Author::new("b-one").expect("author"),
        title: key.to_owned(),
        column: column.to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    };
    let mut made = BTreeMap::new();
    for (key, column) in [
        ("owned", "ready"),
        ("unowned", "ready"),
        ("blocked", "ready"),
        ("gate", "backlog"),
        ("PRIVATE-gate", "vault"),
    ] {
        let card = board_work
            .create_card(card_in(key, column), &declared)
            .await
            .expect("card");
        made.insert(key, card);
    }
    let owned_row = assign_on(&board_work, &made["owned"], None, "b-x", Vec::new(), None).await;
    let blocked_row = assign_on(
        &board_work,
        &made["blocked"],
        Some("review"),
        "b-y",
        vec![made["gate"].id.clone(), made["PRIVATE-gate"].id.clone()],
        None,
    )
    .await;
    assert!(
        owned_row.record.offer.is_none(),
        "control: nothing handed it over"
    );

    let serve = serve_over(board_work, settings).await;
    let counter = serve.clone();
    let work = counter.work_for("test").expect("work");
    let rows = || work.reader_payload_row_count().expect("the file's counter");
    let named: u64 = 3;
    // Per named card: the card, its rows and their blockers' cards; then the queue's
    // declaration. A tool reads a view for its answer and its work call reads its own.
    let limit = 2 * (4 * named + 32);
    let whole_board = (CARDS + COMMENTS) as u64;
    assert!(
        limit < whole_board,
        "a limit a head would pass says nothing"
    );
    let before = rows();
    work.head().await.expect("the control");
    let whole = rows() - before;
    assert!(whole >= whole_board, "the counter sees a head: {whole}");

    let mut wire = Wire::open(serve).await;
    let before = rows();
    let reply = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": ["owned", "unowned", "blocked"]}),
        )
        .await;
    let cost = rows() - before;
    eprintln!("{ASSIGNMENTS} payload_rows={cost}");
    assert!(cost <= limit, "{ASSIGNMENTS} read {cost} rows");

    assert_eq!(reply["coverage"], "bounded_by_sight", "{reply}");
    assert_eq!(reply["truncated"], false, "{reply}");
    assert!(reply.get("next_cursor").is_none(), "{reply}");
    assert!(reply["snapshot"].is_i64(), "{reply}");
    assert_eq!(
        reply["cards"].as_array().expect("cards").len(),
        3,
        "{reply}"
    );

    let owned = card_entry(&reply, "owned");
    assert_eq!(owned["status"], "assigned", "{owned}");
    let duties = owned["duties"].as_array().expect("duties");
    assert_eq!(duties.len(), 1, "{owned}");
    let duty = &duties[0];
    assert_eq!(sorted_keys(duty), DUTY_FIELDS, "{duty}");
    assert_eq!(duty["assignment_id"], json!(owned_row.id.to_string()));
    assert_eq!(duty["version"], json!(owned_row.version.to_string()));
    assert_eq!(duty["state"], json!(owned_row.record.state));
    assert_eq!(duty["owner"], json!({"value": "orch"}));
    assert_eq!(duty["assignee"], json!({"value": "b-x"}));
    assert_eq!(duty["rank"], json!({"value": 1}));
    for field in [
        "duty",
        "handover_generation",
        "held_by",
        "note",
        "started_by",
    ] {
        assert_eq!(duty[field], json!({"value": null}), "{field}: {duty}");
    }
    assert_eq!(duty["blocked_by"], json!([]), "{duty}");
    assert_eq!(duty["blocked_out_of_sight"], 0, "{duty}");

    let unowned = card_entry(&reply, "unowned");
    assert_eq!(unowned["status"], "no_assignment", "{unowned}");
    assert_eq!(unowned["duties"], json!([]), "{unowned}");

    let blocked = card_entry(&reply, "blocked");
    assert_eq!(blocked["status"], "assigned", "{blocked}");
    let duty = &blocked["duties"][0];
    assert_eq!(sorted_keys(duty), DUTY_FIELDS, "{duty}");
    assert_eq!(duty["assignment_id"], json!(blocked_row.id.to_string()));
    assert_eq!(duty["duty"], json!({"value": "review"}));
    assert_eq!(duty["assignee"], json!({"value": "b-y"}));
    assert_eq!(
        duty["blocked_by"],
        json!([made["gate"].id.to_string()]),
        "{duty}"
    );
    assert_eq!(duty["blocked_out_of_sight"], 1, "{duty}");
    let text = reply.to_string();
    assert!(!text.contains("PRIVATE-"), "{text}");
    assert!(
        !text.contains("SECRET-"),
        "a duty's scope is not read: {text}"
    );
}

/// A card in a private column answers word for word as a key naming nothing, and
/// nothing in the reply counts it.
#[tokio::test(flavor = "multi_thread")]
async fn a_private_card_reads_as_a_card_that_never_was() {
    let board = Board::new().await;
    let hidden = board.card("PRIVATE-card", "vault").await;
    board
        .assign(&hidden, Some("PRIVATE-duty"), "b-x", Vec::new(), None)
        .await;
    let seen = board.card("seen", "ready").await;
    board.assign(&seen, None, "b-x", Vec::new(), None).await;

    let mut wire = Wire::open(board.serve().await).await;
    let reply = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": ["seen", "PRIVATE-card", "never-written"]}),
        )
        .await;
    assert_eq!(
        sorted_keys(&reply),
        ["cards", "coverage", "snapshot", "truncated"],
        "{reply}"
    );
    assert_eq!(card_entry(&reply, "seen")["status"], "assigned", "{reply}");
    let private = card_entry(&reply, "PRIVATE-card");
    let missing = card_entry(&reply, "never-written");
    assert_eq!(private["status"], "not_found", "{reply}");
    assert_eq!(
        private.to_string().replace("PRIVATE-card", "<key>"),
        missing.to_string().replace("never-written", "<key>"),
    );
    let text = reply.to_string();
    for word in ["PRIVATE-duty", "SECRET-", "vault"] {
        assert!(!text.contains(word), "{word}: {text}");
    }
}

/// Every page of one drain reads the board as the first page did: a write between
/// pages shows on a new read, never on a later page of the old one.
#[tokio::test(flavor = "multi_thread")]
async fn pages_of_named_cards_read_at_one_snapshot() {
    let board = Board::new().await;
    let a = board.card("a", "ready").await;
    let b = board.card("b", "ready").await;
    let c = board.card("c", "ready").await;
    board.assign(&a, None, "b-x", Vec::new(), None).await;
    board.assign(&b, None, "b-x", Vec::new(), None).await;
    let keys = json!(["a", "b", "c"]);

    let mut wire = Wire::open(board.serve().await).await;
    let first = wire
        .ok(ASSIGNMENTS, json!({"card_keys": keys, "limit": 1}))
        .await;
    assert_eq!(first["truncated"], true, "{first}");
    assert_eq!(first["cards"].as_array().expect("cards").len(), 1);
    let snapshot = first["snapshot"].clone();
    let mut read: Vec<serde_json::Value> = first["cards"].as_array().expect("cards").clone();
    let mut cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();

    board.assign(&c, None, "b-x", Vec::new(), None).await;

    loop {
        let page = wire
            .ok(
                ASSIGNMENTS,
                json!({"card_keys": keys, "limit": 1, "cursor": cursor}),
            )
            .await;
        assert_eq!(page["snapshot"], snapshot, "one pin for the drain: {page}");
        read.extend(page["cards"].as_array().expect("cards").iter().cloned());
        if page["truncated"] == json!(false) {
            assert!(page.get("next_cursor").is_none(), "{page}");
            break;
        }
        cursor = page["next_cursor"].as_str().expect("a cursor").to_owned();
    }
    let order: Vec<&str> = read
        .iter()
        .map(|card| card["card_id"].as_str().expect("key"))
        .collect();
    // The reply keeps the order the cards were named (coordinator ruling), so a caller
    // pairs each answer with its own question without a lookup.
    assert_eq!(order, ["a", "b", "c"], "in the order named, each once");
    assert_eq!(
        read[2]["status"], "no_assignment",
        "the write since: {read:?}"
    );

    let fresh = wire.ok(ASSIGNMENTS, json!({"card_keys": keys})).await;
    assert_eq!(
        card_entry(&fresh, "c")["status"],
        "assigned",
        "control: a new read sees it"
    );
    assert_ne!(fresh["snapshot"], snapshot, "{fresh}");
}

/// A cursor no page gave is refused, never read as the start.
#[tokio::test(flavor = "multi_thread")]
async fn a_cursor_no_page_gave_is_refused() {
    let board = Board::new().await;
    for key in ["a", "b", "c", "d"] {
        board.card(key, "ready").await;
    }
    let mut wire = Wire::open(board.serve().await).await;
    let first = wire
        .ok(ASSIGNMENTS, json!({"card_keys": ["a", "b"], "limit": 1}))
        .await;
    let given = first["next_cursor"].as_str().expect("a cursor");
    for bad in [
        "not-a-cursor".to_owned(),
        format!("{given}x"),
        String::new(),
    ] {
        let refused = wire
            .call(
                ASSIGNMENTS,
                json!({"card_keys": ["a", "b"], "limit": 1, "cursor": bad}),
            )
            .await;
        assert_eq!(
            refused["error"]["data"]["hylla_error"], "cursor-invalid",
            "{bad:?}: {refused}"
        );
    }

    // A real cursor belongs to the list it paged. Read with another list it would
    // resume at a place that list never had, and skip or repeat a card silently.
    let other = wire
        .ok(ASSIGNMENTS, json!({"card_keys": ["c", "d"], "limit": 1}))
        .await;
    let foreign = other["next_cursor"].as_str().expect("a cursor");
    let refused = wire
        .call(
            ASSIGNMENTS,
            json!({"card_keys": ["a", "b"], "limit": 1, "cursor": foreign}),
        )
        .await;
    assert_eq!(
        refused["error"]["data"]["hylla_error"], "cursor-invalid",
        "a cursor from another list: {refused}"
    );
}

/// How many cards one read may name is declared, and a read naming more is refused
/// saying both the limit and how many it named. An empty list names nothing to read.
#[tokio::test(flavor = "multi_thread")]
async fn naming_more_cards_than_declared_is_refused_naming_both() {
    let board = Board::new().await;
    let a = board.card("a", "ready").await;
    for key in ["b", "c"] {
        board.card(key, "ready").await;
    }
    // The limit counts cards named, never duties (coordinator ruling): `a` carries two
    // duties, so the control below names 2 cards holding 3 duties and must still read.
    board.assign(&a, None, "b-x", Vec::new(), None).await;
    board
        .assign(&a, Some("review"), "b-y", Vec::new(), None)
        .await;
    let mut declared = cascade();
    declared.push(
        Layer::defaults("[work.limits]\nassignment_read_max_cards = 2\n").expect("a tight limit"),
    );
    let tight = WorkLimits::resolve(&declared).expect("limits");
    let serve = serve_limited(board.work().await, board.settings().await, tight).await;
    let mut wire = Wire::open(serve).await;

    let refused = wire
        .call(ASSIGNMENTS, json!({"card_keys": ["a", "b", "c"]}))
        .await;
    assert_eq!(
        refused["error"]["data"]["hylla_error"], "card-keys-too-many",
        "{refused}"
    );
    // The message alone: the whole error object also holds the JSON-RPC code, whose
    // digits would match "2" or "3" whatever the message said.
    let said = refused["error"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("a message: {refused}"));
    assert!(said.contains(MAX_CARDS_KEY), "{said}");
    let numbers = whole_numbers(said);
    for number in ["2", "3"] {
        assert!(numbers.contains(&number), "{number} as a number: {said}");
    }
    let empty = wire.call(ASSIGNMENTS, json!({"card_keys": []})).await;
    assert_eq!(
        empty["error"]["data"]["hylla_error"], "card-keys-empty",
        "{empty}"
    );

    let read = wire.ok(ASSIGNMENTS, json!({"card_keys": ["a", "b"]})).await;
    assert_eq!(read["cards"].as_array().expect("cards").len(), 2, "control");
    assert_eq!(
        card_entry(&read, "a")["duties"]
            .as_array()
            .expect("duties")
            .len(),
        2,
        "two duties on one card cost one of the limit: {read}"
    );
}

/// The runs of digits in `text`, each whole, so "2" is found in "limit 2" but never
/// inside "12" or "-32602".
fn whole_numbers(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_ascii_digit())
        .filter(|run| !run.is_empty())
        .collect()
}

/// A row no decode can read costs its own card's answer, which names it, and every
/// field it would hold says unknown. The other card named beside it still reads.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_row_is_named_and_the_rest_still_reads() {
    let board = Board::new().await;
    let bad = board.card("bad", "ready").await;
    let bad_row = board
        .assign(&bad, Some("SECRET-duty"), "b-x", Vec::new(), None)
        .await;
    let good = board.card("good", "ready").await;
    board.assign(&good, None, "b-y", Vec::new(), None).await;
    board.corrupt(&bad_row.id).await;
    assert!(
        board
            .work()
            .await
            .assignment(&bad.id, Some("SECRET-duty"))
            .await
            .is_err(),
        "control: the row cannot be read"
    );

    let mut wire = Wire::open(board.serve().await).await;
    let reply = wire
        .ok(ASSIGNMENTS, json!({"card_keys": ["bad", "good"]}))
        .await;
    let unreadable = card_entry(&reply, "bad");
    assert_eq!(unreadable["status"], "unreadable", "{reply}");
    let duty = &unreadable["duties"][0];
    assert_eq!(
        duty["assignment_id"],
        json!(bad_row.id.to_string()),
        "the reply names the row: {reply}"
    );
    for field in OPTIONAL_FIELDS {
        assert_eq!(duty[field], "unknown", "{field}: {duty}");
    }
    // These three are never stored as none, so they are not in OPTIONAL_FIELDS; an
    // unreadable row still cannot say them, and a guessed value would read as true.
    for field in ["state", "blocked_by", "blocked_out_of_sight"] {
        assert_eq!(duty[field], "unknown", "{field}: {duty}");
    }
    assert_eq!(card_entry(&reply, "good")["status"], "assigned", "{reply}");
}

/// A duty blocked by a duty on a public card the caller did not name still names
/// that blocker: what the caller may see depends on the blocker's card, never on
/// whether the call happened to name it.
#[tokio::test(flavor = "multi_thread")]
async fn a_blocker_duty_on_an_unnamed_public_card_is_named() {
    let board = Board::new().await;
    let gate = board.card("gate", "ready").await;
    let gate_duty = board
        .assign(&gate, Some("build"), "b-g", Vec::new(), None)
        .await;
    let blocked = board.card("blocked", "ready").await;
    board
        .assign(&blocked, None, "b-x", vec![gate_duty.id.clone()], None)
        .await;

    let mut wire = Wire::open(board.serve().await).await;
    let reply = wire
        .ok(ASSIGNMENTS, json!({"card_keys": ["blocked"]}))
        .await;
    let duty = &card_entry(&reply, "blocked")["duties"][0];
    assert_eq!(
        duty["blocked_by"],
        json!([gate_duty.id.to_string()]),
        "a public blocker the call did not name: {duty}"
    );
    assert_eq!(duty["blocked_out_of_sight"], 0, "{duty}");

    let named = wire
        .ok(ASSIGNMENTS, json!({"card_keys": ["blocked", "gate"]}))
        .await;
    assert_eq!(
        card_entry(&named, "blocked")["duties"][0]["blocked_by"],
        json!([gate_duty.id.to_string()]),
        "control: naming the blocker's card answers the same: {named}"
    );
}

/// A blocker duty whose row cannot be read counts as one the caller cannot see,
/// and costs no named card its answer: the row may sit on any card, so naming it
/// could tell the caller of a card it may not see.
#[tokio::test(flavor = "multi_thread")]
async fn an_unreadable_blocker_row_counts_out_of_sight_and_the_read_succeeds() {
    let board = Board::new().await;
    let gate = board.card("gate", "ready").await;
    let gate_duty = board
        .assign(&gate, Some("build"), "b-g", Vec::new(), None)
        .await;
    let blocked = board.card("blocked", "ready").await;
    board
        .assign(&blocked, None, "b-x", vec![gate_duty.id.clone()], None)
        .await;
    let other = board.card("other", "ready").await;
    board.assign(&other, None, "b-y", Vec::new(), None).await;
    board.corrupt(&gate_duty.id).await;
    assert!(
        board
            .work()
            .await
            .assignment(&gate.id, Some("build"))
            .await
            .is_err(),
        "control: the blocker row cannot be read"
    );

    let mut wire = Wire::open(board.serve().await).await;
    let reply = wire
        .ok(ASSIGNMENTS, json!({"card_keys": ["blocked", "other"]}))
        .await;
    let entry = card_entry(&reply, "blocked");
    assert_eq!(entry["status"], "assigned", "{reply}");
    let duty = &entry["duties"][0];
    assert_eq!(duty["blocked_by"], json!([]), "{duty}");
    assert_eq!(duty["blocked_out_of_sight"], 1, "{duty}");
    assert_eq!(card_entry(&reply, "other")["status"], "assigned", "{reply}");
}

/// A later page reads its card's duties by their id prefix, as the first page does,
/// so a write landing between pages never turns the next page into a read of every
/// duty on the board.
#[allow(clippy::too_many_lines)]
#[tokio::test(flavor = "multi_thread")]
async fn a_later_page_after_a_write_costs_what_the_first_page_did() {
    let SettledBoard {
        path,
        work: board_work,
        dir: _dir,
        ..
    } = settled_board().await;
    let settings = SettingsDb::open(path.with_file_name("settings.db"))
        .await
        .expect("settings.db");
    hylla_work::board_columns(&settings).await.expect("columns");
    settings
        .seed_default_board_queue()
        .await
        .expect("the queue");
    let declared = hylla_work::board_columns(&settings)
        .await
        .expect("columns")
        .declared()
        .expect("declared");
    let card_in = |key: &str| NewCard {
        key: key.to_owned(),
        author: Author::new("b-one").expect("author"),
        title: key.to_owned(),
        column: "ready".to_owned(),
        body: "body".to_owned(),
        to: Vec::new(),
    };
    let mut made = BTreeMap::new();
    for key in ["first", "second", "third", "elsewhere"] {
        let card = board_work
            .create_card(card_in(key), &declared)
            .await
            .expect("card");
        made.insert(key, card);
    }
    for key in ["first", "second", "third"] {
        assign_on(&board_work, &made[key], None, "b-x", Vec::new(), None).await;
    }
    // Per page: one named card. The duties elsewhere outnumber that bound, so a
    // page that reads every duty on the board cannot pass it.
    let per_page: u64 = 1;
    let limit = 2 * (4 * per_page + 32);
    let elsewhere: u64 = limit + 28;
    for n in 0..elsewhere {
        assign_on(
            &board_work,
            &made["elsewhere"],
            Some(&format!("d{n:03}")),
            "b-z",
            Vec::new(),
            None,
        )
        .await;
    }

    let serve = serve_over(board_work, settings).await;
    let counter = serve.clone();
    let work = counter.work_for("test").expect("work");
    let rows = || work.reader_payload_row_count().expect("the file's counter");
    let keys = json!(["first", "second", "third"]);
    let mut wire = Wire::open(serve).await;

    let before = rows();
    let first = wire
        .ok(ASSIGNMENTS, json!({"card_keys": keys, "limit": 1}))
        .await;
    let first_cost = rows() - before;
    eprintln!("{ASSIGNMENTS} page=1 payload_rows={first_cost}");
    assert!(
        first_cost <= limit,
        "control: page 1 read {first_cost} rows"
    );
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_owned();

    assign_on(
        work,
        &made["elsewhere"],
        Some("since"),
        "b-z",
        Vec::new(),
        None,
    )
    .await;

    let before = rows();
    let second = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": keys, "limit": 1, "cursor": cursor}),
        )
        .await;
    let second_cost = rows() - before;
    eprintln!("{ASSIGNMENTS} page=2 payload_rows={second_cost}");
    assert_eq!(second["snapshot"], first["snapshot"], "{second}");
    assert_eq!(
        card_entry(&second, "second")["status"],
        "assigned",
        "{second}"
    );
    assert!(
        second_cost <= limit,
        "page 2 read {second_cost} rows, with {elsewhere} duties elsewhere"
    );
}

/// Each page is authorized by what the caller may see now: a card moved into a
/// private column between pages reads on the next page as a card that never was,
/// and nothing of its duties shows. A card that stays public still reads.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_gone_private_between_pages_reads_as_not_found() {
    let board = Board::new().await;
    let first = board.card("first", "ready").await;
    board.assign(&first, None, "b-x", Vec::new(), None).await;
    let moving = board.card("moving", "ready").await;
    let moving_duty = board
        .assign(&moving, Some("hidden-duty"), "b-hidden", Vec::new(), None)
        .await;
    let stays = board.card("stays", "ready").await;
    board.assign(&stays, None, "b-x", Vec::new(), None).await;
    let keys = json!(["first", "moving", "stays"]);

    let mut wire = Wire::open(board.serve().await).await;
    let page_one = wire
        .ok(ASSIGNMENTS, json!({"card_keys": keys, "limit": 1}))
        .await;
    let cursor = page_one["next_cursor"]
        .as_str()
        .expect("a cursor")
        .to_owned();

    let work = board.work().await;
    let current = work.node(&moving.id).await.expect("the card");
    work.move_card(
        &current,
        Author::new("orch").expect("author"),
        "vault",
        &DeclaredColumns::new(COLUMNS).expect("columns"),
    )
    .await
    .expect("moved private");

    let page_two = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": keys, "limit": 1, "cursor": cursor}),
        )
        .await;
    let hidden = card_entry(&page_two, "moving");
    assert_eq!(hidden["status"], "not_found", "{page_two}");
    assert_eq!(hidden["duties"], json!([]), "{page_two}");
    let text = page_two.to_string();
    for word in [
        moving_duty.id.to_string(),
        moving_duty.version.to_string(),
        "hidden-duty".to_owned(),
        "b-hidden".to_owned(),
        "vault".to_owned(),
    ] {
        assert!(!text.contains(&word), "{word}: {text}");
    }

    let cursor = page_two["next_cursor"]
        .as_str()
        .expect("a cursor")
        .to_owned();
    let page_three = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": keys, "limit": 1, "cursor": cursor}),
        )
        .await;
    assert_eq!(
        card_entry(&page_three, "stays")["status"],
        "assigned",
        "control: a card that stays public still reads: {page_three}"
    );
}

/// A public card `blocked` whose one duty waits on the `build` duty of public card
/// `gate`, and a third public card `first` to fill page one. Returns the blocker
/// row and both cards.
async fn blocked_by_a_gate(board: &Board) -> (hylla_work::Assignment, WorkNode, WorkNode) {
    let first = board.card("first", "ready").await;
    board.assign(&first, None, "b-x", Vec::new(), None).await;
    let gate = board.card("gate", "ready").await;
    let gate_duty = board
        .assign(&gate, Some("build"), "b-g", Vec::new(), None)
        .await;
    let blocked = board.card("blocked", "ready").await;
    board
        .assign(&blocked, None, "b-x", vec![gate_duty.id.clone()], None)
        .await;
    (gate_duty, gate, blocked)
}

/// Page one of `["first", "blocked"]` at one card a page, after a control read that
/// shows the gate's duty named while its card is public. Returns page one's cursor.
async fn page_one_naming_the_gate(wire: &mut Wire, gate_duty: &hylla_work::Assignment) -> String {
    let control = wire
        .ok(ASSIGNMENTS, json!({"card_keys": ["blocked"]}))
        .await;
    assert_eq!(
        card_entry(&control, "blocked")["duties"][0]["blocked_by"],
        json!([gate_duty.id.to_string()]),
        "control: a public blocker is named: {control}"
    );
    let page_one = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": ["first", "blocked"], "limit": 1}),
        )
        .await;
    assert_eq!(
        card_entry(&page_one, "first")["status"],
        "assigned",
        "{page_one}"
    );
    page_one["next_cursor"]
        .as_str()
        .expect("a cursor")
        .to_owned()
}

/// Page two of `["first", "blocked"]`: the blocked duty counts the gate's duty out of
/// sight and names nothing of it.
async fn page_two_hides_the_gate(
    wire: &mut Wire,
    cursor: &str,
    gate_duty: &hylla_work::Assignment,
) {
    let page_two = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": ["first", "blocked"], "limit": 1, "cursor": cursor}),
        )
        .await;
    let entry = card_entry(&page_two, "blocked");
    assert_eq!(entry["status"], "assigned", "{page_two}");
    let duty = &entry["duties"][0];
    assert_eq!(duty["blocked_by"], json!([]), "{duty}");
    assert_eq!(duty["blocked_out_of_sight"], 1, "{duty}");
    let text = page_two.to_string();
    assert!(
        !text.contains(gate_duty.id.as_str()),
        "the blocker is named: {text}"
    );
}

/// A blocker is judged by what the caller may see now, as a named card is: a blocker
/// whose card went private between pages is counted out of sight on the next page,
/// never named from the pin, or the pin would tell the caller of a private card.
#[tokio::test(flavor = "multi_thread")]
async fn a_blocker_gone_private_between_pages_is_no_longer_named() {
    let board = Board::new().await;
    let (gate_duty, gate, _blocked) = blocked_by_a_gate(&board).await;
    let mut wire = Wire::open(board.serve().await).await;
    let cursor = page_one_naming_the_gate(&mut wire, &gate_duty).await;

    let work = board.work().await;
    let current = work.node(&gate.id).await.expect("the card");
    work.move_card(
        &current,
        Author::new("orch").expect("author"),
        "vault",
        &DeclaredColumns::new(COLUMNS).expect("columns"),
    )
    .await
    .expect("moved private");

    page_two_hides_the_gate(&mut wire, &cursor, &gate_duty).await;
}

/// Page two of `["first", "blocked"]`: the blocked duty still names the gate's duty
/// and counts nothing out of sight.
async fn page_two_still_names_the_gate(
    wire: &mut Wire,
    cursor: &str,
    gate_duty: &hylla_work::Assignment,
) {
    let page_two = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": ["first", "blocked"], "limit": 1, "cursor": cursor}),
        )
        .await;
    let entry = card_entry(&page_two, "blocked");
    assert_eq!(entry["status"], "assigned", "{page_two}");
    let duty = &entry["duties"][0];
    assert_eq!(
        duty["blocked_by"],
        json!([gate_duty.id.to_string()]),
        "{duty}"
    );
    assert_eq!(duty["blocked_out_of_sight"], 0, "{duty}");
}

/// A blocker is judged at the latest write, and a deleted one by the column its card
/// last stood in, as `hylla_board_queue` judges it: a gate deleted from a public column
/// was never private, so naming it tells the caller nothing they could not see.
#[tokio::test(flavor = "multi_thread")]
async fn a_blocker_deleted_from_a_public_column_between_pages_stays_named() {
    let board = Board::new().await;
    let (gate_duty, gate, _blocked) = blocked_by_a_gate(&board).await;
    let mut wire = Wire::open(board.serve().await).await;
    let cursor = page_one_naming_the_gate(&mut wire, &gate_duty).await;

    let work = board.work().await;
    let current = work.node(&gate.id).await.expect("the card");
    work.delete_card(&current).await.expect("deleted");

    page_two_still_names_the_gate(&mut wire, &cursor, &gate_duty).await;
}

/// A question blocker deleted with its public card between pages was never private,
/// so the next page names it as the pin did, as it names a deleted public gate's duty.
/// Hiding it would tell the caller less than the first page already told them.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "turn back on and fix once the feature is built; card card-assignments-edges-2026-11-08"]
async fn a_deleted_public_question_blocker_keeps_its_name_on_a_later_page() {
    let board = Board::new().await;
    let first = board.card("first", "ready").await;
    board.assign(&first, None, "b-x", Vec::new(), None).await;
    let asked = board.card("asked", "ready").await;
    let question = board
        .work()
        .await
        .ask(
            &asked.id,
            hylla_work::NewQuestion {
                key: "which".to_owned(),
                author: Author::new("orch").expect("author"),
                title: "Which?".to_owned(),
                body: "which?".to_owned(),
                refs: Vec::new(),
                to: Vec::new(),
                terminal: None,
            },
            &limits(),
            &[],
        )
        .await
        .expect("asked");
    let blocked = board.card("blocked", "ready").await;
    board
        .assign(&blocked, None, "b-x", vec![question.id.clone()], None)
        .await;
    let keys = json!(["first", "blocked"]);

    let mut wire = Wire::open(board.serve().await).await;
    let control = wire
        .ok(ASSIGNMENTS, json!({"card_keys": ["blocked"]}))
        .await;
    let duty = &card_entry(&control, "blocked")["duties"][0];
    assert_eq!(
        duty["blocked_by"],
        json!([question.id.to_string()]),
        "control: a question on a public card is named: {control}"
    );
    assert_eq!(duty["blocked_out_of_sight"], 0, "{duty}");
    let page_one = wire
        .ok(ASSIGNMENTS, json!({"card_keys": keys, "limit": 1}))
        .await;
    assert_eq!(
        card_entry(&page_one, "first")["status"],
        "assigned",
        "{page_one}"
    );
    let cursor = page_one["next_cursor"]
        .as_str()
        .expect("a cursor")
        .to_owned();

    let work = board.work().await;
    let current = work.node(&asked.id).await.expect("the card");
    work.delete_card(&current)
        .await
        .expect("deleted while public");

    let page_two = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": keys, "limit": 1, "cursor": cursor}),
        )
        .await;
    assert_eq!(page_two["snapshot"], page_one["snapshot"], "{page_two}");
    let entry = card_entry(&page_two, "blocked");
    assert_eq!(entry["status"], "assigned", "{page_two}");
    let duty = &entry["duties"][0];
    assert_eq!(
        duty["blocked_by"],
        json!([question.id.to_string()]),
        "a question deleted from a public card was never private: {duty}"
    );
    assert_eq!(duty["blocked_out_of_sight"], 0, "{duty}");
}

/// A gate that went private and was then deleted last stood in a private column, so
/// naming it on the next page would tell the caller of a private card.
#[tokio::test(flavor = "multi_thread")]
async fn a_blocker_moved_private_then_deleted_between_pages_is_no_longer_named() {
    let board = Board::new().await;
    let (gate_duty, gate, _blocked) = blocked_by_a_gate(&board).await;
    let mut wire = Wire::open(board.serve().await).await;
    let cursor = page_one_naming_the_gate(&mut wire, &gate_duty).await;

    let work = board.work().await;
    let current = work.node(&gate.id).await.expect("the card");
    work.move_card(
        &current,
        Author::new("orch").expect("author"),
        "vault",
        &DeclaredColumns::new(COLUMNS).expect("columns"),
    )
    .await
    .expect("moved private");
    // The delete must act on the card as it stands in the vault, not the stale node.
    let moved = work.node(&gate.id).await.expect("the moved card");
    work.delete_card(&moved).await.expect("deleted");

    page_two_hides_the_gate(&mut wire, &cursor, &gate_duty).await;
}

/// A named card deleted between pages reads on the next page as a card that never
/// was: one gone since cannot prove it did not go private first.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_deleted_between_pages_reads_as_not_found() {
    let board = Board::new().await;
    let first = board.card("first", "ready").await;
    board.assign(&first, None, "b-x", Vec::new(), None).await;
    let doomed = board.card("doomed", "ready").await;
    let doomed_duty = board
        .assign(&doomed, Some("gone-duty"), "b-gone", Vec::new(), None)
        .await;
    let keys = json!(["first", "doomed"]);

    let mut wire = Wire::open(board.serve().await).await;
    let page_one = wire
        .ok(ASSIGNMENTS, json!({"card_keys": keys, "limit": 1}))
        .await;
    let cursor = page_one["next_cursor"]
        .as_str()
        .expect("a cursor")
        .to_owned();

    let work = board.work().await;
    let current = work.node(&doomed.id).await.expect("the card");
    work.delete_card(&current).await.expect("deleted");

    let page_two = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": keys, "limit": 1, "cursor": cursor}),
        )
        .await;
    let gone = card_entry(&page_two, "doomed");
    assert_eq!(gone["status"], "not_found", "{page_two}");
    assert_eq!(gone["duties"], json!([]), "{page_two}");
    let text = page_two.to_string();
    for word in [
        doomed_duty.id.to_string(),
        "gone-duty".to_owned(),
        "b-gone".to_owned(),
    ] {
        assert!(!text.contains(&word), "{word}: {text}");
    }
}

/// Every pin a page gives is a committed write, a whole multiple of the scale. A
/// cursor carrying any other pin names a board no write left, so it is refused even
/// when its key binding is right and it lies below the latest write.
#[tokio::test(flavor = "multi_thread")]
async fn a_cursor_with_a_snapshot_off_the_committed_scale_is_refused() {
    let board = Board::new().await;
    for key in ["a", "b"] {
        let card = board.card(key, "ready").await;
        board.assign(&card, None, "b-x", Vec::new(), None).await;
    }
    let keys = json!(["a", "b"]);
    let mut wire = Wire::open(board.serve().await).await;
    let first = wire
        .ok(ASSIGNMENTS, json!({"card_keys": keys, "limit": 1}))
        .await;
    let given = first["next_cursor"].as_str().expect("a cursor").to_owned();
    let parts: Vec<&str> = given.split(':').collect();
    assert_eq!(parts.len(), 3, "pin, place, binding: {given}");
    let at: i64 = parts[0].parse().expect("a pin");
    assert_eq!(
        at % Snapshot::SCALE,
        0,
        "control: a page's pin is committed"
    );

    // A write since, so the off-scale pin lies below the latest write and only its
    // scale can refuse it.
    let since = board.card("since", "ready").await;
    board.assign(&since, None, "b-x", Vec::new(), None).await;
    let control = wire
        .ok(
            ASSIGNMENTS,
            json!({"card_keys": keys, "limit": 1, "cursor": given}),
        )
        .await;
    assert_eq!(
        card_entry(&control, "b")["status"],
        "assigned",
        "control: the cursor as given still reads after the write: {control}"
    );

    let off_scale = format!("{}:{}:{}", at + 1, parts[1], parts[2]);
    let refused = wire
        .call(
            ASSIGNMENTS,
            json!({"card_keys": keys, "limit": 1, "cursor": off_scale}),
        )
        .await;
    assert_eq!(
        refused["error"]["data"]["hylla_error"], "cursor-invalid",
        "{off_scale}: {refused}"
    );
}
