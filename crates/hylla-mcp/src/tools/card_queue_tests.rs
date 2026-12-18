//! The queue's tools as a serve runs them: what each reads on a large board, what it
//! may be stopped by, and the close of a row its writer may not see.

use super::big_board;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, LazyLock};

use big_board::{CARDS, COMMENTS, SettledBoard, settled_board};
use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_settings::{
    BoardAliases, BoardNames, BoardSettled, QueueStateMeans, SettingsDb, shipped_board_queue,
    shipped_board_settled,
};
use hylla_work::{BoardColumns, DeclaredColumns, NewCard, QueueRules, ReceiptStage, WorkLimits};
use serde_json::json;

use super::*;
use crate::ScopeBinding;

const SET: &str = "hylla_assignment_set";
/// Every column these tests put a card in.
const COLUMNS: [&str; 4] = ["backlog", "ready", "done", "vault"];

/// The columns every queue call goes by, with the one a freed card moves into.
static QUEUE_COLUMNS: LazyLock<BoardColumns> = LazyLock::new(queue_columns);

/// The shipped settled columns.
static QUEUE_SETTLED: LazyLock<BoardSettled> = LazyLock::new(queue_settled);

fn queue_columns() -> BoardColumns {
    BoardColumns::new(
        ["backlog", "ready", "running", "done", "vault"],
        &BTreeSet::new(),
    )
}

fn queue_settled() -> BoardSettled {
    shipped_board_settled().expect("the seed")
}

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
    let corpus = hylla_storage_sqlite::SqliteStorage::open_in_memory()
        .await
        .expect("corpus");
    HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(corpus))
        .with_notify(hylla_config::NotifyConfig::Disabled)
        .with_settings(settings)
        .with_work_limits(limits())
        .with_work(work)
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
        let mut queue = shipped_board_queue().expect("the seed");
        queue.triggers.clear();
        let sight = Sight::new(Reader::Agent, BTreeSet::new());
        let names = no_aliases();
        self.work()
            .await
            .assignment_set(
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
                    columns: &QUEUE_COLUMNS,
                    settled: &QUEUE_SETTLED,
                },
                &[who.to_owned()],
                &limits(),
            )
            .await
            .expect("the row")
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

#[tokio::test]
async fn takeover_without_scope_keeps_the_existing_text() {
    let board = Board::new().await;
    board.card("takeover", "ready").await;
    let serve = board.serve().await;
    let mut args = json!({
        "card_key": "takeover", "author": "b-maker", "owner": "b-maker", "assignee": "b-maker",
        "state": "queued"
    });
    let refused = serve
        .run_assignment_set(set_params(args.clone()))
        .await
        .expect_err("creating without scope must fail");
    assert_eq!(code(refused), "assignment-invalid");
    let blocker = board.card("visible-prerequisite", "ready").await;
    args["blocked_by"] = json!(["visible-prerequisite"]);
    args["scope"] = json!("Keep both lines.\n  Keep the spaces.");
    let first = serve
        .run_assignment_set(set_params(args.clone()))
        .await
        .expect("create");
    let first = serde_json::to_value(first).unwrap();
    assert_eq!(first["blocked_by"], json!([blocker.id.as_str()]));
    args.as_object_mut().unwrap().remove("blocked_by");
    args.as_object_mut().unwrap().remove("scope");
    args["owner"] = json!("b-next");
    args["version"] = first["version"].clone();
    let mut missing = args.clone();
    missing["duty"] = json!("never-created");
    let refused = serve
        .run_assignment_set(set_params(missing))
        .await
        .expect_err("a versioned update cannot create a missing duty");
    assert_eq!(code(refused), "drift");
    let changed = serve
        .run_assignment_set(set_params(args.clone()))
        .await
        .expect("take over without rewriting scope");
    let row = serde_json::to_value(changed).unwrap();
    assert_eq!(row["owner"], "b-next");
    assert!(
        row.get("blocked_by").is_none(),
        "no visible blocker remains"
    );
    assert_eq!(row["scope"], "Keep both lines.\n  Keep the spaces.");
    board
        .settings()
        .await
        .board_identity_bind("b-other", "u-b-other")
        .await
        .expect("bound assignee");
    let mut reassign = args.clone();
    reassign["version"] = row["version"].clone();
    reassign["assignee"] = json!("b-other");
    let reassigned = serve
        .run_assignment_set(set_params(reassign))
        .await
        .expect("reassign without scope");
    let reassigned = serde_json::to_value(reassigned).unwrap();
    assert_eq!(reassigned["assignee"], "b-other");
    assert_eq!(reassigned["scope"], "Keep both lines.\n  Keep the spaces.");
    for omit_version in [false, true] {
        let mut stale = args.clone();
        if omit_version {
            stale.as_object_mut().unwrap().remove("version");
        }
        let refused = serve
            .run_assignment_set(set_params(stale))
            .await
            .expect_err("an update needs the current version");
        assert_eq!(code(refused), "drift");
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
                scope: if row.id == hidden_row.id {
                    "PRIVATE-scope".to_owned()
                } else {
                    row.scope.clone()
                },
                author: Author::new("orch").expect("author"),
            },
            Some(row.version),
            QueueRules {
                queue: &declaration,
                sight: &sight,
                names: &names,
                columns: &QUEUE_COLUMNS,
                settled: &QUEUE_SETTLED,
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

    for (args, scope) in [
        (json!({}), None),
        (json!({"include_scope": false}), None),
        (json!({"include_scope": true}), Some(json!("SECRET-scope"))),
    ] {
        let queue = serve
            .run_board_queue(serde_json::from_value(args).expect("queue arguments"))
            .await
            .expect("queue");
        assert_eq!(queue.rows.len(), 1, "{queue:?}");
        assert_eq!(queue.rows[0].assignment_id, visible_row.id.to_string());
        assert_eq!(queue.rows[0].duty.as_deref(), Some("visible-duty"));
        assert!(!queue.truncated, "the private row is not a remaining page");
        let reply = serde_json::to_value(&queue).expect("json");
        assert!(
            !reply.to_string().contains("PRIVATE-"),
            "hylla_board_queue: {reply}"
        );
        assert_eq!(reply["rows"][0].get("scope"), scope.as_ref());
    }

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

/// A column turned private after a queue tool read its sight, and before it read
/// the rows, hands that column's row to no one: no key, title, duty, scope or row
/// id leaves the reply. The same call with no change returns the row, or for
/// `hylla_board_holes` the card beside it that no one was given.
#[tokio::test]
async fn a_column_made_private_during_a_queue_read_hides_its_row() {
    // Every route is tried before the test fails, so a failure names each one that leaked.
    let mut leaks = Vec::new();
    for route in [
        "hylla_board_next",
        "hylla_board_available",
        "hylla_board_queue",
        "hylla_board_queue_with_scope",
        "hylla_board_holes",
    ] {
        for hide in [false, true] {
            let board = Board::new().await;
            let on = board.card("HUSH-card", "ready").await;
            let row = board
                .assign(&on, Some("HUSH-duty"), "b-x", Vec::new(), None)
                .await;
            // A card no one was given is a hole whatever its row says.
            let control = if route == "hylla_board_holes" {
                board.card("HUSH-bare", "ready").await;
                "HUSH-bare"
            } else {
                row.id.as_str()
            };
            let serve = board.serve_as("b-x", None).await;
            let settings = board.settings().await;
            let ran = std::cell::Cell::new(false);
            let between = || async {
                ran.set(true);
                if hide {
                    settings
                        .board_column_set_private("ready", true)
                        .await
                        .expect("private");
                }
            };
            let text = match route {
                "hylla_board_next" => serde_json::to_string(
                    &serve.board_next_after_sight(between).await.expect("next"),
                ),
                "hylla_board_available" => serde_json::to_string(
                    &serve
                        .board_available_after_sight(between)
                        .await
                        .expect("available"),
                ),
                "hylla_board_holes" => serde_json::to_string(
                    &serve.board_holes_after_sight(between).await.expect("holes"),
                ),
                _ => serde_json::to_string(
                    &serve
                        .board_queue_after_sight(
                            BoardQueueParams {
                                include_scope: route == "hylla_board_queue_with_scope",
                                ..Default::default()
                            },
                            between,
                        )
                        .await
                        .expect("queue"),
                ),
            }
            .expect("json");
            assert!(ran.get(), "{route}: the read reached its rows");
            if hide {
                for word in ["HUSH-", "SECRET-scope", row.id.as_str()] {
                    if text.contains(word) {
                        leaks.push(format!("{route} gave {word}: {text}"));
                    }
                }
            } else {
                assert!(text.contains(control), "{route}, the control: {text}");
                if matches!(
                    route,
                    "hylla_board_next" | "hylla_board_available" | "hylla_board_queue_with_scope"
                ) {
                    assert!(
                        text.contains("SECRET-scope"),
                        "{route}, the control: {text}"
                    );
                }
            }
        }
    }
    assert!(leaks.is_empty(), "{leaks:#?}");
}

/// A column turned private after `hylla_board_agents` read its sight, and before it
/// read the rows, names no card of that column: the agent on it is listed, and nothing
/// of its card leaves the reply. The same call with no change names the card.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_column_made_private_during_an_agents_read_hides_its_card() {
    for hide in [false, true] {
        let board = Board::new().await;
        let on = board.card("HUSH-card", "ready").await;
        let row = board
            .assign(&on, Some("HUSH-duty"), "b-x", Vec::new(), None)
            .await;
        // The list names only the row an agent is on now: one it started.
        let queue = shipped_board_queue().expect("the seed");
        let sight = Sight::new(Reader::Agent, BTreeSet::new());
        let names = no_aliases();
        let started = queue
            .states
            .iter()
            .find(|state| state.means == QueueStateMeans::Active)
            .expect("declared")
            .name
            .clone();
        let rules = QueueRules {
            queue: &queue,
            sight: &sight,
            names: &names,
            columns: &QUEUE_COLUMNS,
            settled: &QUEUE_SETTLED,
        };
        board
            .work()
            .await
            .assignment_report(
                "b-x",
                &row.id,
                row.version,
                &started,
                None,
                rules,
                &limits(),
            )
            .await
            .expect("started");
        let settings = board.settings().await;
        settings
            .board_identity_bind("b-x", "u-b-x")
            .await
            .expect("bound");
        let serve = board
            .serve_as("b-x", Some("b-x"))
            .await
            .with_board_sessions_dir(board.dir.path().to_owned());
        let ran = std::cell::Cell::new(false);
        let listed = serve
            .board_agents_after_sight(|| async {
                ran.set(true);
                if hide {
                    settings
                        .board_column_set_private("ready", true)
                        .await
                        .expect("private");
                }
            })
            .await
            .expect("listed");
        assert!(ran.get(), "hide {hide}: the read reached its rows");
        let text = serde_json::to_string(&listed).expect("json");
        let names: Vec<&str> = listed.running.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["b-x"], "hide {hide}, the control: {text}");
        if hide {
            assert!(!text.contains("HUSH-"), "a private card was named: {text}");
        } else {
            assert!(text.contains("HUSH-card"), "the control: {text}");
        }
    }
}

/// A queue read whose every try has the person's columns change under it stops
/// after its declared number of tries and refuses, so the caller asks again; it
/// never answers with rows judged by a sight older than they are.
#[tokio::test]
async fn a_queue_read_whose_columns_keep_changing_refuses_after_its_tries() {
    // Every route is tried before the test fails, so a failure names each one that answered.
    let mut answered = Vec::new();
    for route in [
        "hylla_board_next",
        "hylla_board_available",
        "hylla_board_queue",
        "hylla_board_holes",
    ] {
        let board = Board::new().await;
        let serve = board.serve_as("b-x", None).await;
        let settings = board.settings().await;
        let tries = std::cell::Cell::new(0_usize);
        // `vault` starts as the person's alone, so each try finds it changed.
        let private = std::cell::Cell::new(true);
        let between = || async {
            tries.set(tries.get() + 1);
            private.set(!private.get());
            settings
                .board_column_set_private("vault", private.get())
                .await
                .expect("flip");
        };
        let refused = match route {
            "hylla_board_next" => serve.board_next_after_sight(between).await.map(|_| ()),
            "hylla_board_available" => serve.board_available_after_sight(between).await.map(|_| ()),
            "hylla_board_holes" => serve.board_holes_after_sight(between).await.map(|_| ()),
            _ => serve
                .board_queue_after_sight(BoardQueueParams::default(), between)
                .await
                .map(|_| ()),
        };
        if !matches!(refused, Err(CardToolError::DeliverySettingsChanged)) {
            answered.push(format!("{route}: {refused:?}"));
        }
        if tries.get() != SIGHT_TRIES {
            answered.push(format!("{route}: {} tries, not {SIGHT_TRIES}", tries.get()));
        }
    }
    assert!(answered.is_empty(), "{answered:#?}");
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
    board.corrupt(&receipt.id).await;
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

/// A queue row may name an agent that is not running now: the message rule is for new
/// messages only. A comment to the same name, with the same lock read (its lock file there
/// and free: it ran and runs no more), is refused, the control that this serve reads the
/// locks. The lock read answers only on macOS.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn a_row_may_name_an_agent_not_running_and_a_comment_may_not() {
    let board = Board::new().await;
    let card = board.card("not-running", "backlog").await;
    let work = board.work().await;
    work.create(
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
    let sessions = tempfile::tempdir().expect("a lock folder");
    drop(hylla_settings::claim_board_name(sessions.path(), "b-writer").expect("b-writer ran"));
    let serve = board
        .serve()
        .await
        .with_board_sessions_dir(sessions.path().to_owned());
    let refused = serve
        .run_card_comment(CardCommentParams {
            card_key: Some("not-running".to_owned()),
            author: Some("b-author".to_owned()),
            body: "for you".to_owned(),
            to: vec!["b-writer".to_owned()],
            ..CardCommentParams::default()
        })
        .await
        .expect_err("b-writer is not running");
    assert_eq!(refused.code(), "recipient-not-alive", "{refused}");
    let written = serve
        .run_assignment_set(set_params(json!({
            "card_key": "not-running",
            "author": "b-author",
            "assignee": "b-writer",
            "rank": 1,
            "state": "queued",
            "scope": "the scope",
        })))
        .await
        .expect("a row given to an agent not running");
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
            "[work.limits]\ntitle_max_chars = 200\nbody_max_chars = 1\nkey_max_chars = 200\n",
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

/// Under the shipped `holds_by`, a serve bound as `orch2` and holding its lock is a holder:
/// it is told of a hidden row and closes it. Without the lock it is told the pattern words.
/// Red: in `BoardChannel::serve_is_holder`, change `queue.holds(names, me)` to
/// `queue.holds_by.texts().contains(&me)`.
#[tokio::test]
async fn a_serve_bound_as_orch2_holds_the_queue_under_the_shipped_holds_by() {
    let board = Board::new().await;
    let vault = board.card("SECRET-key", "vault").await;
    let row = board
        .assign(&vault, Some("SECRET-duty"), "b-x", Vec::new(), None)
        .await;
    board
        .work()
        .await
        .delete_card(&vault)
        .await
        .expect("deleted");
    let handle = row.version.to_string();
    let close = || set_params(json!({"close_handle": handle, "author": "orch2", "state": "done"}));

    let refused = board
        .serve_as("orch2", None)
        .await
        .run_assignment_set(close())
        .await
        .expect_err("no lock");
    let words = said(refused);
    assert!(
        words.contains(
            "only a serve started with --board-channel under a name holds_by matches (`orch`, \
             `orch{n}` (orch, orch1, orch2, …)), holding that name's lock, may do this"
        ),
        "{words}"
    );

    let holder = board.serve_as("orch2", Some("orch2")).await;
    let holes = holder.run_board_holes().await.expect("holes");
    assert_eq!(holes.hidden_rows.len(), 1, "{holes:?}");
    assert!(!holes.hidden_rows_withheld, "{holes:?}");
    let closed = holder.run_assignment_set(close()).await.expect("the close");
    assert_eq!(closed.state, "done");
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
            columns: &QUEUE_COLUMNS,
            settled: &QUEUE_SETTLED,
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

/// `hylla_card_get` returns the card's duties: set a duty, read the card, see the duty. A
/// blocker on a card the reader may not see is counted and never named; a card the reader
/// may not see is refused as before, so none of its duties is returned. That refusal comes
/// before the duty read, so it does not prove the duty read's own sight check: the core's
/// `card_duties` tests do. A board read reads no duties, so its cards carry no `duties` key.
#[tokio::test]
async fn card_duties_a_card_read_returns_them_and_a_hidden_card_returns_none() {
    let board = Board::new().await;
    let on = board.card("visible-duty-card", "ready").await;
    board.card("visible-bare-card", "ready").await;
    let hidden = board.card("PRIVATE-card", "vault").await;
    board
        .assign(&hidden, Some("PRIVATE-duty"), "b-hidden", Vec::new(), None)
        .await;
    board
        .assign(&on, None, "b-x", vec![hidden.id.clone()], None)
        .await;
    let serve = board.serve().await;
    let read = |card: &str| CardGetParams {
        card_id: card.to_owned(),
        include_threads: Some(false),
        include_position: None,
    };

    let card = serve
        .run_card_get(read("visible-duty-card"))
        .await
        .expect("card");
    let duties = card.duties.as_ref().expect("a card read reads its duties");
    assert_eq!(duties.len(), 1, "{duties:?}");
    assert_eq!(duties[0].duty, None);
    assert_eq!(duties[0].owner.as_deref(), Some("orch"));
    assert_eq!(duties[0].assignee.as_deref(), Some("b-x"));
    assert_eq!(
        duties[0].state,
        shipped_board_queue().expect("seed").states[0].name
    );
    assert!(
        duties[0].blocked_by.is_empty(),
        "the private blocker is not named"
    );
    assert_eq!(duties[0].blocked_out_of_sight, 1, "it is counted");
    let text = serde_json::to_string(&card).expect("json");
    assert!(text.contains("\"duties\""), "control: {text}");
    assert!(!text.contains("PRIVATE-"), "{text}");

    let bare = serve
        .run_card_get(read("visible-bare-card"))
        .await
        .expect("card");
    assert_eq!(
        bare.duties.as_ref().map(Vec::len),
        Some(0),
        "no duty, an empty list"
    );
    let text = serde_json::to_string(&bare).expect("json");
    assert!(text.contains("\"duties\":[]"), "{text}");

    let refused = serve
        .run_card_get(read("PRIVATE-card"))
        .await
        .expect_err("a card the reader may not see");
    let text = format!("{refused:?}");
    let text = format!("{text} {:?}", rmcp::ErrorData::from(refused));
    for secret in ["PRIVATE-duty", "b-hidden", "SECRET-scope"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }

    let whole = serve
        .run_board_get(BoardGetParams::default())
        .await
        .expect("board");
    let whole = serde_json::to_value(whole).expect("board json");
    let cards = whole["cards"].as_array().expect("cards");
    assert!(
        cards.iter().any(|c| c["card_id"] == "visible-duty-card"),
        "control: the card with a duty is on the board read: {whole}"
    );
    for card in cards {
        assert!(
            card.get("duties").is_none(),
            "a board read reads no duties: {card}"
        );
    }
}

/// `hylla_card_get` on a card the reader sees, one of whose duty rows no build can
/// read: the read stands, that duty is left out, and `duties_unreadable` counts it.
#[tokio::test]
async fn card_duties_a_duty_row_that_cannot_be_read_is_counted() {
    let board = Board::new().await;
    let on = board.card("visible-duty-card", "ready").await;
    board
        .assign(&on, Some("ship"), "b-x", Vec::new(), None)
        .await;
    let broken = board
        .assign(&on, Some("check"), "b-y", Vec::new(), None)
        .await;
    let serve = board.serve().await;
    let read = || CardGetParams {
        card_id: "visible-duty-card".to_owned(),
        include_threads: Some(false),
        include_position: None,
    };
    let card = serve.run_card_get(read()).await.expect("card");
    assert_eq!(card.duties_unreadable, None, "control: every row reads");

    board.corrupt(&broken.id).await;
    let card = serve
        .run_card_get(read())
        .await
        .expect("a duty row that cannot be read does not fail the read");
    assert_eq!(card.duties_unreadable, Some(1), "counted");
    let duties = card.duties.as_ref().expect("a card read reads its duties");
    assert_eq!(duties.len(), 1, "{duties:?}");
    assert_eq!(duties[0].duty.as_deref(), Some("ship"));
    let text = serde_json::to_string(&card).expect("json");
    assert!(text.contains("\"duties_unreadable\":1"), "{text}");
}

/// A serve's move of its own card to Done finishes its started duty there, by the move
/// tool and by a batch's move, and says so. A serve whose name the queue holds, with no
/// lock on it, speaks for no one, so its move finishes nothing.
/// Red: in `apply_move`, pass no `speaks_for`; or in `move_speaks_for`, drop the
/// holder check.
#[tokio::test]
async fn a_serves_move_to_done_finishes_its_own_started_duty() {
    let board = Board::new().await;
    let queue = shipped_board_queue().expect("the seed");
    let sight = Sight::new(Reader::Agent, BTreeSet::new());
    let names = no_aliases();
    let rules = QueueRules {
        queue: &queue,
        sight: &sight,
        names: &names,
        columns: &QUEUE_COLUMNS,
        settled: &QUEUE_SETTLED,
    };
    let started = queue
        .states
        .iter()
        .find(|state| state.means == QueueStateMeans::Active)
        .expect("declared")
        .name
        .clone();
    let work = board.work().await;
    let start = async |row: hylla_work::Assignment, who: &str| {
        work.assignment_report(who, &row.id, row.version, &started, None, rules, &limits())
            .await
            .expect("started")
    };
    let finished_now = async |id: &NodeId| {
        let state = work
            .node(id)
            .await
            .expect("row")
            .assignment
            .expect("a row")
            .state;
        queue.state(&state).expect("declared").means == QueueStateMeans::Finished
    };
    let moved = |key: &str, author: &str| CardMoveParams {
        card_key: key.to_owned(),
        author: author.to_owned(),
        column: "done".to_owned(),
        position: None,
        ask: None,
    };

    // Poll each phase separately: at opt-level 0 the inline awaits otherwise
    // reserve their temporary stack space for the entire test.
    let single_move = async || {
        let alone = board.card("alone", "ready").await;
        let row = board.assign(&alone, None, "b-an1", Vec::new(), None).await;
        let row = start(row, "b-an1").await;
        let serve = board.serve_as("b-an1", None).await;
        let out = serve
            .run_card_move(moved("alone", "b-an1"))
            .await
            .expect("moved");
        assert_eq!(out.finished, Some(vec![row.id.to_string()]));
        assert!(finished_now(&row.id).await, "the duty finished");
        serve
    };
    let serve = single_move().await;

    let batch_move = async || {
        let batched = board.card("batched", "ready").await;
        let row = board
            .assign(&batched, None, "b-an1", Vec::new(), None)
            .await;
        let row = start(row, "b-an1").await;
        let out = serve
            .run_board_batch(BoardBatchParams {
                author: "b-an1".to_owned(),
                items: vec![BoardBatchItem::Move {
                    card_key: "batched".to_owned(),
                    column: "done".to_owned(),
                    position: None,
                    ask: None,
                }],
            })
            .await
            .expect("the batch lands");
        let item = out.items.into_iter().next().expect("the item");
        assert_eq!(item.status, BatchItemStatus::Landed, "{item:?}");
        match item.result {
            Some(BatchItemResult::Moved(moved)) => {
                assert_eq!(moved.finished, Some(vec![row.id.to_string()]));
            }
            other => panic!("not a move: {other:?}"),
        }
        assert!(finished_now(&row.id).await, "the batched duty finished");
    };
    batch_move().await;

    let unheld_name = async || {
        let held = board.card("held-name", "ready").await;
        let row = board.assign(&held, None, "orch", Vec::new(), None).await;
        let row = start(row, "orch").await;
        let out = board
            .serve_as("orch", None)
            .await
            .run_card_move(moved("held-name", "orch"))
            .await
            .expect("moved");
        assert_eq!(
            out.finished, None,
            "a serve not holding its name speaks for no one"
        );
        assert!(!finished_now(&row.id).await, "the duty stopped, unfinished");
    };
    unheld_name().await;
}

/// The move tool lists by id the cards under a card that its move into Running moved
/// there, and a move that moves none says nothing of them.
/// Red: in `apply_move`, set `entered: None`.
#[tokio::test]
async fn a_move_into_running_lists_the_cards_it_moved_under_it() {
    let board = Board::new().await;
    let work = board.work().await;
    let ticket = board.card("ticket", "backlog").await;
    let under = work
        .create_card_referencing(
            NewCard {
                key: "under".to_owned(),
                author: Author::new("b-maker").expect("author"),
                title: "under".to_owned(),
                column: "backlog".to_owned(),
                body: "body".to_owned(),
                to: Vec::new(),
            },
            &DeclaredColumns::new(COLUMNS).expect("columns"),
            &limits(),
            Vec::new(),
            &[],
            Some(&ticket.id),
        )
        .await
        .expect("card");
    board.assign(&under, None, "b-an1", Vec::new(), None).await;
    board.card("alone", "backlog").await;
    let moved = |key: &str| CardMoveParams {
        card_key: key.to_owned(),
        author: "orch".to_owned(),
        column: "running".to_owned(),
        position: None,
        ask: None,
    };
    let serve = board.serve().await;

    let out = serve.run_card_move(moved("ticket")).await.expect("moved");
    assert_eq!(out.entered, Some(vec![under.id.to_string()]));
    let text = serde_json::to_string(&out).expect("json");
    assert!(text.contains("\"entered\""), "{text}");
    let out = serve.run_card_move(moved("alone")).await.expect("moved");
    assert_eq!(out.entered, None, "control: nothing under it");
    let text = serde_json::to_string(&out).expect("json");
    assert!(!text.contains("\"entered\""), "{text}");
}

/// A write that finishes a row under a queue whose declared column takes no card warns only
/// when a row waits on the one it finished: a finish nothing waits on, and an edit of a row
/// already finished, warn of nothing.
/// Red: in `QueueRules::finish_fault`, delete `!was_finished && `.
#[tokio::test]
async fn an_assignment_set_warns_only_when_its_finish_frees_a_row() {
    let board = Board::new().await;
    let mut queue = shipped_board_queue().expect("the seed");
    queue.eligible_columns.push("nowhere".to_owned());
    queue.moves_into = Some("nowhere".to_owned());
    board
        .settings()
        .await
        .setting_set(
            hylla_settings::BOARD_QUEUE_KEY,
            &serde_json::to_value(&queue).expect("json"),
        )
        .await
        .expect("declared");
    let finished = queue
        .states
        .iter()
        .find(|state| state.means == QueueStateMeans::Finished)
        .expect("declared")
        .name
        .clone();
    let a = board.card("a", "ready").await;
    let row = board.assign(&a, None, "b-an1", Vec::new(), None).await;
    let b = board.card("b", "backlog").await;
    board
        .assign(&b, None, "b-an2", vec![row.id.clone()], None)
        .await;
    let lone = board.card("lone", "ready").await;
    let lone_row = board.assign(&lone, None, "b-an3", Vec::new(), None).await;
    let serve = board.serve().await;
    let finish = |key: &str, who: &str, version: String, scope: &str| {
        set_params(json!({
            "card_key": key,
            "author": "planner",
            "assignee": who,
            "rank": 1,
            "state": finished,
            "scope": scope,
            "version": version,
        }))
    };

    let quiet = serve
        .run_assignment_set(finish(
            "lone",
            "b-an3",
            lone_row.version.to_string(),
            "the scope",
        ))
        .await
        .expect("the finish lands");
    assert_eq!(quiet.queue_warning, None, "nothing waits on it");
    let out = serve
        .run_assignment_set(finish("a", "b-an1", row.version.to_string(), "the scope"))
        .await
        .expect("the finish lands");
    let warned = out.queue_warning.expect("b waits on it");
    for named in ["moves_into", "nowhere"] {
        assert!(warned.contains(named), "{named}: {warned}");
    }
    let edited = serve
        .run_assignment_set(finish("a", "b-an1", out.version.clone(), "a new scope"))
        .await
        .expect("the edit lands");
    assert_eq!(edited.queue_warning, None, "it was finished already");
}

/// A finish reported under a queue whose declared column takes no card lands, moves no
/// card, and its reply warns, naming the setting and the column. A start warns of nothing.
/// Red: in `run_assignment_report`, delete the line that sets `queue_warning`.
#[tokio::test]
async fn a_finish_under_a_column_no_card_may_enter_lands_and_warns() {
    let board = Board::new().await;
    let mut queue = shipped_board_queue().expect("the seed");
    queue.eligible_columns.push("nowhere".to_owned());
    queue.moves_into = Some("nowhere".to_owned());
    board
        .settings()
        .await
        .setting_set(
            hylla_settings::BOARD_QUEUE_KEY,
            &serde_json::to_value(&queue).expect("json"),
        )
        .await
        .expect("declared");
    let state = |means| {
        queue
            .states
            .iter()
            .find(|state| state.means == means)
            .expect("declared")
            .name
            .clone()
    };
    let a = board.card("a", "ready").await;
    let row = board.assign(&a, None, "b-an1", Vec::new(), None).await;
    let b = board.card("b", "backlog").await;
    board
        .assign(&b, None, "b-an2", vec![row.id.clone()], None)
        .await;
    let serve = board.serve_as("b-an1", None).await;
    let report = |version: String, means| AssignmentReportParams {
        assignment_id: row.id.to_string(),
        version,
        state: state(means),
        note: None,
    };

    let started = serve
        .run_assignment_report(report(row.version.to_string(), QueueStateMeans::Active))
        .await
        .expect("started");
    assert_eq!(
        started.queue_warning, None,
        "control: a start warns of nothing"
    );
    let out = serve
        .run_assignment_report(report(started.version.clone(), QueueStateMeans::Finished))
        .await
        .expect("the finish lands");
    let warned = out.queue_warning.expect("a warning");
    for named in ["moves_into", "nowhere"] {
        assert!(warned.contains(named), "{named}: {warned}");
    }
    let now = board.work().await.node(&b.id).await.expect("b");
    assert_eq!(now.column.as_deref(), Some("backlog"), "no card moved");
}
