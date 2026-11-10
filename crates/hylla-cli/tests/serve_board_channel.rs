//! The board channel through the real `hylla serve` binary: an item ANOTHER
//! process writes into `work.db` addressed to the serve's channel author —
//! a comment, a card or an answer the person sends, through the same write
//! core the desktop app and the phone use — reaches the session as one
//! `notifications/claude/channel` message, is recorded as delivered, and is
//! offered again to a later session until `hylla_card_ack` records it as
//! received. A serve that did not declare the channel neither advertises nor
//! sends it.
//!
//! "Nothing else arrived" is proven by a SENTINEL written after the item it
//! guards: a duplicate or a stray event would arrive before the sentinel.

use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_fe_api::card_answer::CardAnswerRunner;
use hylla_fe_api::card_write::{card_comment, card_create};
use hylla_fe_api::{CardCommentRequest, CardCreateRequest};
use hylla_settings::SettingsDb;
use hylla_work::{
    Author, DeclaredColumns, NewCard, NewWorkNode, ReceiptStage, WorkEdgeKind, WorkGraph, WorkNode,
    WorkNodeKind,
};
use serde_json::{Value, json};

#[path = "support/board_send_load.rs"]
mod board_send_load;
mod common;
mod settings_rows;

use common::{ServeIo, response_ceiling, send_line};

const CHANNEL_METHOD: &str = "notifications/claude/channel";
const SENT_AGAIN: &str = "(sent again: not yet acknowledged)";
const CARD: &str = "c-board";
const OTHER_CARD: &str = "c-other";
const TITLE: &str = "channel card";
/// The channel author, and the board's one default recipient.
const ASKER: &str = "orch";
/// Who the person's writes are written as.
const PERSON: &str = "developer";
const INTERVAL_MS: u64 = 50;
/// A column every `settings.db` declares from its first migration.
const COLUMN: &str = "backlog";

#[tokio::test]
async fn delivery_policy_archived_pending_restores_without_receipts() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let original = card(&work, CARD).await;
    let hidden = raw_comment(&work, CARD, "archived-unreceived", PERSON, &[ASKER]).await;
    let archived = work
        .archive_card(&original, author(PERSON))
        .await
        .expect("archive");
    card(&work, OTHER_CARD).await;
    let control = raw_comment(&work, OTHER_CARD, "visible-control", PERSON, &[ASKER]).await;

    for _ in 0..2 {
        let mut serve = Serve::spawn(&fixture.data_dir, true);
        serve.initialize();
        let (pending, events) = serve.call_with_events("hylla_board_pending", json!({}));
        assert!(
            events
                .iter()
                .all(|event| event["meta"]["item_id"] != hidden.id.to_string())
        );
        let items = pending["result"]["structuredContent"]["items"]
            .as_array()
            .unwrap_or_else(|| panic!("pending items missing: {pending}; events: {events:?}"));
        assert!(
            items
                .iter()
                .any(|item| item["item_id"] == control.id.to_string()),
            "{pending}"
        );
        assert!(
            !items
                .iter()
                .any(|item| item["item_id"] == hidden.id.to_string()),
            "archived item is not due: {pending}"
        );
        serve.finish();
    }
    let head = work.head().await.expect("head");
    assert!(head.receipts_of(&hidden.id).expect("receipts").is_empty());
    work.unarchive_card(&archived, author(PERSON))
        .await
        .expect("restore");
    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    let (pending, _restored_events) = serve.call_with_events("hylla_board_pending", json!({}));
    assert!(
        pending["result"]["structuredContent"]["items"]
            .as_array()
            .expect("restored pending")
            .iter()
            .any(|item| item["item_id"] == hidden.id.to_string()),
        "{pending}"
    );
    serve.finish();
}

#[tokio::test]
async fn delivery_policy_live_skip_and_settings_only_restore() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let original = card(&work, CARD).await;
    work.archive_card(&original, author(PERSON))
        .await
        .expect("archive");
    card(&work, OTHER_CARD).await;
    let hidden = raw_comment(&work, CARD, "live-hidden", PERSON, &[ASKER]).await;
    let control = raw_comment(&work, OTHER_CARD, "live-control", PERSON, &[ASKER]).await;
    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    assert_eq!(
        serve.next_event()["meta"]["item_id"],
        control.id.to_string()
    );
    assert!(
        work.head()
            .await
            .expect("head")
            .receipts_of(&hidden.id)
            .expect("receipts")
            .is_empty()
    );
    fixture
        .settings()
        .await
        .setting_set(
            "board.delivery",
            &json!({"skip_states":[],"skip_columns":[]}),
        )
        .await
        .expect("allow all without a work write");
    assert_eq!(serve.next_event()["meta"]["item_id"], hidden.id.to_string());
    serve.finish();
}

#[tokio::test]
async fn delivery_policy_column_excluded_prefix_keeps_pagination_and_move_restores() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let hidden_card = card(&work, CARD).await;
    card(&work, OTHER_CARD).await;
    let columns = DeclaredColumns::new([COLUMN, "done"]).expect("columns");
    work.move_card(&hidden_card, author(PERSON), "done", &columns)
        .await
        .expect("move");
    for index in 0..4 {
        raw_comment(&work, CARD, &format!("a-hidden-{index}"), PERSON, &[ASKER]).await;
    }
    let visible = raw_comment(&work, OTHER_CARD, "z-visible", PERSON, &[ASKER]).await;
    fixture
        .settings()
        .await
        .setting_set(
            "board.delivery",
            &json!({"skip_states":[],"skip_columns":["done"]}),
        )
        .await
        .expect("policy");
    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    let (pending, events) = serve.call_with_events("hylla_board_pending", json!({"limit":1}));
    assert!(
        events
            .iter()
            .all(|event| event["meta"]["item_id"] == visible.id.to_string()),
        "only the visible item is due: {events:?}"
    );
    let output = &pending["result"]["structuredContent"];
    assert_eq!(
        output["items"]
            .as_array()
            .unwrap_or_else(|| panic!("pending items missing: {pending}"))
            .len(),
        1,
        "{pending}"
    );
    assert_eq!(
        output["items"][0]["item_id"],
        visible.id.to_string(),
        "{pending}"
    );
    assert_eq!(output["truncated"], false, "{pending}");
    let hidden = raw_comment(&work, CARD, "restore-column-item", PERSON, &[ASKER]).await;
    let current = work
        .head()
        .await
        .expect("head")
        .node(&hidden_card.id)
        .expect("current card");
    work.move_card(&current, author(PERSON), COLUMN, &columns)
        .await
        .expect("restore column");
    let (pending, _restored_events) = serve.call_with_events("hylla_board_pending", json!({}));
    assert!(
        pending["result"]["structuredContent"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["item_id"] == hidden.id.to_string()),
        "{pending}"
    );
    serve.finish();
}

#[tokio::test]
async fn delivery_policy_waiting_uses_unaddressed_question_and_answer() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    card(&work, OTHER_CARD).await;
    let question = ask(&work, "unaddressed-question", PERSON).await;
    let hidden = raw_comment(&work, CARD, "waiting-comment", PERSON, &[ASKER]).await;
    let control = raw_comment(&work, OTHER_CARD, "not-waiting-control", PERSON, &[ASKER]).await;
    fixture
        .settings()
        .await
        .setting_set(
            "board.delivery",
            &json!({"skip_states":["waiting"],"skip_columns":[]}),
        )
        .await
        .expect("policy");
    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    assert_eq!(
        serve.next_event()["meta"]["item_id"],
        control.id.to_string()
    );
    let pending = serve.call("hylla_board_pending", json!({}));
    assert!(
        !pending["result"]["structuredContent"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["item_id"] == hidden.id.to_string()),
        "{pending}"
    );
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Answer,
            key: "unaddressed-answer".into(),
            author: author(PERSON),
            body: "Answered".into(),
            to: vec![],
        },
        &[(WorkEdgeKind::Answers, question.id)],
    )
    .await
    .expect("answer");
    assert_eq!(serve.next_event()["meta"]["item_id"], hidden.id.to_string());
    serve.finish();
}

#[tokio::test]
async fn live_delivery_during_delivered_only_replay() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    for index in 0..300 {
        let item = raw_comment(&work, CARD, &format!("replay-{index}"), PERSON, &[ASKER]).await;
        work.record_receipt(&item.id, &author(ASKER), ReceiptStage::Delivered)
            .await
            .expect("delivered fixture");
    }
    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    let first = serve.next_event();
    assert!(
        first["content"]
            .as_str()
            .expect("content")
            .contains(SENT_AGAIN)
    );
    let started = Instant::now();
    let live = raw_comment(&work, CARD, "live-during-replay", PERSON, &[ASKER]).await;
    let mut replay_before_live = 1;
    loop {
        let event = serve.next_event();
        if event["meta"]["item_id"] == live.id.to_string() {
            break;
        }
        replay_before_live += 1;
        assert!(
            replay_before_live < 300,
            "live delivery waited for all replay"
        );
    }
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "live delivery took {:?}",
        started.elapsed()
    );
    let remaining = 300 - replay_before_live;
    for _ in 0..remaining {
        let event = serve.next_event();
        assert!(
            event["content"]
                .as_str()
                .expect("content")
                .contains(SENT_AGAIN)
        );
    }
    serve.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn pending_inventory_and_batch_ack_work_over_stdio() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    let mut ids = Vec::new();
    for index in 0..4 {
        ids.push(
            raw_comment(
                &work,
                CARD,
                &format!("pending-wire-{index}"),
                PERSON,
                &[ASKER],
            )
            .await
            .id
            .to_string(),
        );
    }
    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    for _ in 0..4 {
        serve.next_event();
    }
    for id in &ids {
        await_receipt(&work, id, ReceiptStage::Delivered).await;
    }
    let pending = serve.call("hylla_board_pending", json!({"limit": 2}));
    let first = &pending["result"]["structuredContent"];
    assert_eq!(
        first.get("receipt_projection_warning"),
        Some(&Value::Null),
        "{pending}"
    );
    assert_eq!(first.get("total"), Some(&Value::Null), "{pending}");
    assert_eq!(first["truncated"], true, "{pending}");
    assert_eq!(first["items"].as_array().expect("items").len(), 2);
    assert!(
        first["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item["delivered"] == true)
    );
    let page = serve.call(
        "hylla_board_pending",
        json!({"cursor": first["next_cursor"], "limit": 2}),
    );
    assert_eq!(
        page["result"]["structuredContent"]["items"]
            .as_array()
            .expect("page")
            .len(),
        2
    );
    let mut listed: Vec<_> = first["items"]
        .as_array()
        .expect("first page")
        .iter()
        .chain(
            page["result"]["structuredContent"]["items"]
                .as_array()
                .expect("second page"),
        )
        .map(|item| item["item_id"].as_str().expect("item id").to_owned())
        .collect();
    listed.sort();
    let mut expected = ids.clone();
    expected.sort();
    assert_eq!(listed, expected);
    let known = serve.call("hylla_board_pending", json!({"limit": 3}));
    assert_eq!(known["result"]["structuredContent"]["total"], 4, "{known}");
    assert_eq!(
        known["result"]["structuredContent"]["truncated"], true,
        "{known}"
    );
    let acked = serve.call(
        "hylla_card_ack_batch",
        json!({"items": ids.iter().map(|id|
        json!({"card_key": CARD, "item_id": id})).collect::<Vec<_>>()}),
    );
    assert_eq!(
        acked["result"]["structuredContent"]["items"]
            .as_array()
            .expect("ack results")
            .len(),
        4
    );
    let empty = serve.call("hylla_board_pending", json!({}));
    assert_eq!(empty["result"]["structuredContent"]["total"], 0, "{empty}");
    serve.finish();
}

#[tokio::test]
async fn stdio_eof_joins_held_board_batch_and_releases_durable_ownership() {
    use hylla_test_support::fixture_server::{
        EmbedHold, spawn_bag_of_words_embeddings_server_holding,
    };
    let fixture = Fixture::new();
    let hold = EmbedHold::on("shutdown batch");
    let provider =
        spawn_bag_of_words_embeddings_server_holding(16, "provider-refuses", hold.clone());
    let settings = fixture.settings().await;
    settings
        .setting_set(
            "models.shutdown",
            &json!({
                "model": "fx/bag-of-words", "embedding_dim": 16,
                "max_input_tokens": 8192, "tokenizer": "cl100k_base", "max_batch_tokens": 100000
            }),
        )
        .await
        .expect("fixture model");
    settings
        .setting_set(
            "providers.fx",
            &json!({
                "base_url": format!("{}/v1", provider.base_url), "auth_mode": "none",
                "timeout_ms": 5000, "connect_timeout_ms": 5000
            }),
        )
        .await
        .expect("fixture provider");
    settings
        .board_search_set(&hylla_settings::BoardSearchSettings {
            embeddings: true,
            embedding_model: Some("shutdown".into()),
            similarity_threshold: Some(-1.0),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            search_deadline_ms: Some(5000),
        })
        .await
        .expect("fixture search");
    let mut serve = Serve::spawn(&fixture.data_dir, false);
    serve.initialize();
    let created = serve.call(
        "hylla_card_create",
        json!({
            "card_id": "shutdown-batch", "author": ASKER,
            "title": "shutdown batch", "column": COLUMN,
            "body": "accepted before EOF", "to": []
        }),
    );
    assert!(created.get("error").is_none(), "{created}");
    assert_ne!(created["result"]["isError"], true, "{created}");
    assert!(
        tokio::task::spawn_blocking({
            let hold = hold.clone();
            move || hold.wait_held(Duration::from_secs(5))
        })
        .await
        .expect("provider observation"),
        "production consumer submitted a batch"
    );
    drop(serve.stdin.take());
    // A live held request is the control: EOF must not abandon its accepted result.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let premature = serve.child.try_wait().expect("inspect owned serve");
    hold.release();
    assert!(
        premature.is_none(),
        "host exited before its provider batch completed: {premature:?}"
    );
    tokio::time::timeout(response_ceiling(), async {
        loop {
            if let Some(status) = serve.child.try_wait().expect("owned serve status") {
                assert!(status.success(), "serve shutdown failed: {status:?}");
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("bounded EOF shutdown");
    serve.io.remaining_after_exit();
    serve.io.join();
    let declared = fixture.cascade();
    let work = fixture.work().await;
    let node = work
        .node(
            &work
                .id_for(WorkNodeKind::Card, "shutdown-batch")
                .expect("id"),
        )
        .await
        .expect("saved card");
    let indexed = work
        .with_vectors(&declared, std::num::NonZeroU32::new(16).unwrap())
        .await
        .expect("index");
    let vectors = indexed
        .storage()
        .vector()
        .expect("vectors")
        .top_k(&[1.0; 16], std::num::NonZeroU32::new(10).unwrap(), None)
        .await
        .expect("read published vectors");
    assert!(
        vectors.iter().any(|hit| hit.id == node.id),
        "EOF waited for durable publication"
    );
    let identity = settings.board_embedding_identity().await.expect("identity");
    let declaration =
        hylla_storage::WorkEmbeddingDeclarationId::parse(identity.declaration_digest())
            .expect("digest");
    let scope = hylla_model::ArtifactRef::new("hylla.work", "main").expect("scope");
    let job = indexed
        .storage()
        .admit_work_embedding_job(&scope, &declaration)
        .await
        .expect("job");
    let control = hylla_work::open_sqlite_at(&fixture.work_db, &declared)
        .await
        .expect("control");
    control
        .ensure_work_receipt_schema()
        .await
        .expect("work schema");
    let now = i64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis(),
    )
    .expect("timestamp");
    let fence = control
        .claim_work_embedding_job(
            &job.uuid,
            "11111111-1111-4111-8111-111111111111",
            hylla_storage::WorkEmbeddingJobLease {
                now_ms: now,
                lease_until_ms: now + 5000,
            },
        )
        .await
        .expect("EOF released ownership without waiting for lease expiry");
    control
        .release_work_embedding_job(&fence, now)
        .await
        .expect("release control");
    assert_eq!(
        provider.calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "publication did not resubmit accepted content"
    );
}

struct Fixture {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
    work_db: Utf8PathBuf,
}

impl Fixture {
    /// A data root holding the embedding route, the channel's cadence row and
    /// the channel author as the board's default recipient.
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let data_dir = dir.path().join("state");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        settings_rows::settings_set(
            &data_dir,
            "board.channel",
            &format!("{{\"poll_interval_ms\":{INTERVAL_MS}}}"),
        );
        settings_rows::settings_set(
            &data_dir,
            "board.recipients",
            &format!("{{\"default\":[\"{ASKER}\"]}}"),
        );
        let work_db = Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8 work db");
        Self {
            _dir: dir,
            data_dir,
            work_db,
        }
    }

    fn cascade(&self) -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        cascade.push(
            Layer::defaults(hylla_config::shipped::BOARD_WRITE_EMBEDDINGS_DEFAULTS_TOML)
                .expect("board write bounds"),
        );
        cascade.push(Layer::from_pairs(std::iter::once((
            "HYLLA_DATA_DIR".to_owned(),
            self.data_dir.to_str().expect("utf8").to_owned(),
        ))));
        cascade
    }

    /// A SEPARATE handle on `work.db`, as the desktop app holds one: what it
    /// writes stores each writer's id.
    async fn work(&self) -> WorkGraph {
        WorkGraph::open_at(&self.work_db, &self.cascade())
            .await
            .expect("open work graph")
            .with_author_ids(self.settings().await)
            .await
            .expect("associate author settings")
    }

    /// A handle on `settings.db` opened as every Hylla host opens it, under
    /// the declared lock budget: the serves under test write the same file,
    /// so meeting one mid-write is contention to wait out, not a failure.
    async fn settings(&self) -> SettingsDb {
        let declared = hylla_config::resolve_storage_write_contention(&self.cascade())
            .expect("the storage.write declaration");
        SettingsDb::open_with_lock_budget(
            Utf8PathBuf::from_path_buf(self.data_dir.join("settings.db")).expect("utf8"),
            hylla_settings::OpenLockBudget::from_declared(&declared).expect("budget"),
        )
        .await
        .expect("open settings.db")
    }

    /// The person's comment on `card`, through the write core every host
    /// uses; answers the comment's id.
    async fn comment(&self, card: &str, key: &str, text: &str, to: &[&str]) -> String {
        let work = self.work().await;
        let card_id = work
            .id_for(WorkNodeKind::Card, card)
            .expect("card id")
            .to_string();
        card_comment(
            &work,
            &self.settings().await,
            &author(PERSON),
            CardCommentRequest {
                card_id,
                key: key.to_owned(),
                text: text.to_owned(),
                to: Some(names(to)),
                attachments: Vec::new(),
                markups: Vec::new(),
                label: None,
                links: Vec::new(),
            },
        )
        .await
        .expect("the person's comment")
        .node_id
    }

    /// The person's answers, as the desktop app makes them.
    async fn runner(&self) -> CardAnswerRunner {
        let cascade = self.cascade();
        CardAnswerRunner::open(
            self.settings().await,
            hylla_audit::AuditDb::open(
                Utf8PathBuf::from_path_buf(self.data_dir.join("audit.db")).expect("utf8"),
                hylla_test_support::shipped_lock_policy(),
            )
            .await
            .expect("open audit.db"),
            hylla_config::resolve_data_dirs(&cascade, None).expect("data dirs"),
            cascade,
            author(PERSON),
            hylla_fe_api::GateProgram::new(env!("CARGO_BIN_EXE_hylla")).expect("absolute"),
        )
        .await
        .expect("the answer runner opens")
    }
}

fn author(name: &str) -> Author {
    Author::new(name).expect("author")
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

/// A card the channel author made for itself, addressed to no one.
async fn card(work: &WorkGraph, key: &str) -> WorkNode {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: author(ASKER),
            title: TITLE.to_owned(),
            column: COLUMN.to_owned(),
            body: String::new(),
            to: Vec::new(),
        },
        &DeclaredColumns::new([COLUMN]).expect("columns"),
    )
    .await
    .expect("card")
}

/// A comment written straight into `work.db`, by anyone, to anyone.
async fn raw_comment(work: &WorkGraph, card: &str, key: &str, by: &str, to: &[&str]) -> WorkNode {
    let card = work.id_for(WorkNodeKind::Card, card).expect("card id");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Comment,
            key: key.to_owned(),
            author: author(by),
            body: format!("{key} says"),
            to: names(to),
        },
        &[(WorkEdgeKind::On, card)],
    )
    .await
    .expect("comment")
}

async fn ask(work: &WorkGraph, key: &str, by: &str) -> WorkNode {
    let card = work.id_for(WorkNodeKind::Card, CARD).expect("card id");
    work.create(
        NewWorkNode {
            kind: WorkNodeKind::Question,
            key: key.to_owned(),
            author: author(by),
            body: format!("{key}?"),
            to: Vec::new(),
        },
        &[(WorkEdgeKind::On, card)],
    )
    .await
    .expect("question")
}

/// Every `(recipient, stage)` recorded on `item`, in the order written.
async fn receipts(work: &WorkGraph, item: &str) -> Vec<(String, ReceiptStage)> {
    let id = hylla_fe_api::parse_node_id(item).expect("item id");
    work.receipts_of(std::slice::from_ref(&id))
        .await
        .expect("receipts")
        .remove(&id)
        .unwrap_or_default()
        .into_iter()
        .map(|r| (r.to, r.stage))
        .collect()
}

/// Waits until `item` carries a `stage` receipt from the channel author. The
/// serve writes `delivered` just after the send, so the event can reach the
/// test before the row does; the wait ends on the row, bounded by the same
/// backstop every serve response is.
async fn await_receipt(work: &WorkGraph, item: &str, stage: ReceiptStage) {
    await_receipt_by(work, item, ASKER, stage).await;
}

/// As [`await_receipt`], for `who`'s receipt. A serve records delivery only
/// after the client has the event, so a serve ended at once may not have
/// recorded it yet.
async fn await_receipt_by(work: &WorkGraph, item: &str, who: &str, stage: ReceiptStage) {
    let started = Instant::now();
    let want = (who.to_owned(), stage);
    loop {
        if receipts(work, item).await.contains(&want) {
            return;
        }
        assert!(
            started.elapsed() < response_ceiling(),
            "no {stage:?} receipt on {item} within {:?}",
            response_ceiling()
        );
        tokio::time::sleep(Duration::from_millis(INTERVAL_MS)).await;
    }
}

struct Serve {
    child: Child,
    stdin: Option<ChildStdin>,
    io: ServeIo,
    next_id: u64,
}

impl Serve {
    /// `hylla serve`, watching for `ASKER` when `channel` is set.
    fn spawn(data_dir: &Path, channel: bool) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.arg("serve");
        if channel {
            command.args(["--board-channel", ASKER]);
        }
        Self::spawn_command(command)
    }

    /// `hylla serve`, watching for `session`.
    fn spawn_as(data_dir: &Path, session: &str) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.args(["serve", "--board-channel", session]);
        Self::spawn_command(command)
    }

    /// `hylla serve` pinned to `card` as `agent`, watching for `agent`.
    fn spawn_pinned(data_dir: &Path, card: &str, agent: &str) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.args([
            "serve",
            "--card-id",
            card,
            "--agent-id",
            agent,
            "--board-channel",
            agent,
        ]);
        Self::spawn_command(command)
    }

    /// `hylla serve` behind the gate built into `hylla`, the way a minted `.mcp.json` entry
    /// launches it: `record` is a persisted mint record naming that serve as its upstream. The
    /// gate runs with an EMPTY `PATH`, so no separate `lagom` can stand in for it.
    fn spawn_behind_gate(record: &Path, data_dir: &Path, no_path: &Path) -> Self {
        let mut command = settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
        command.env("HYLLA_DATA_DIR", data_dir).env("PATH", no_path);
        command.args([
            hylla_harness::GATE_SUBCOMMAND,
            hylla_harness::GATE_ACTION,
            "--record",
            record.to_str().expect("utf8"),
        ]);
        Self::spawn_command(command)
    }

    fn spawn_command(mut command: Command) -> Self {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let stdin = child.stdin.take();
        let io = ServeIo::attach(&mut child);
        Self {
            child,
            stdin,
            io,
            next_id: 2,
        }
    }

    fn send(&mut self, msg: &Value) {
        send_line(self.stdin.as_mut().expect("stdin open"), msg);
    }

    fn recv(&mut self) -> Value {
        self.io.recv_response(&mut self.child, response_ceiling())
    }

    /// Initializes and returns the `initialize` result.
    fn initialize(&mut self) -> Value {
        self.send(&json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "board-channel-test", "version": "0.1.0"},
            },
        }));
        let init = self.recv();
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        init["result"].clone()
    }

    /// The next channel event; any other line in between is a failure, since
    /// nothing else is asked of the serve while waiting.
    fn next_event(&mut self) -> Value {
        let msg = self.recv();
        assert_eq!(msg["method"], json!(CHANNEL_METHOD), "{msg}");
        msg["params"].clone()
    }

    /// Calls `tool` and returns its response. A channel event in between is a
    /// failure: each test calls only once nothing is due.
    fn call(&mut self, tool: &str, arguments: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments},
        }));
        let msg = self.recv();
        assert_eq!(msg["id"], json!(id), "{msg}");
        msg
    }

    /// A pending read may race the live events whose eligibility it inspects.
    fn call_with_events(&mut self, tool: &str, arguments: Value) -> (Value, Vec<Value>) {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": tool, "arguments": arguments},
        }));
        let mut events = Vec::new();
        loop {
            let msg = self.recv();
            if msg["id"] == json!(id) {
                return (msg, events);
            }
            assert_eq!(msg["method"], json!(CHANNEL_METHOD), "{msg}");
            events.push(msg["params"].clone());
        }
    }

    /// `hylla_card_ack` for `item` on `card`.
    fn ack(&mut self, card: &str, item: &str) -> Value {
        self.call("hylla_card_ack", json!({"card_key": card, "item_id": item}))
    }

    /// Closes stdin, requires a clean exit, and returns what stdout still held.
    fn finish(mut self) -> Vec<Value> {
        drop(self.stdin.take());
        let status = self.child.wait().expect("wait for hylla serve");
        assert!(status.success(), "hylla serve exited {status:?}");
        let rest = self.io.remaining_after_exit();
        self.io.join();
        rest
    }
}

fn channel_events(lines: &[Value]) -> Vec<&Value> {
    lines
        .iter()
        .filter(|m| m["method"] == json!(CHANNEL_METHOD))
        .collect()
}

fn refusal(response: &Value) -> &str {
    response["error"]["data"]["hylla_error"]
        .as_str()
        .unwrap_or_else(|| panic!("not a typed refusal: {response}"))
}

fn assert_comment_event(event: &Value, item: &str, text: &str) {
    assert_eq!(event["meta"]["kind"], json!("comment"), "{event}");
    assert_eq!(event["meta"]["card_id"], json!(CARD), "{event}");
    assert_eq!(event["meta"]["item_id"], json!(item), "{event}");
    assert_eq!(event["meta"]["to"], json!(ASKER), "{event}");
    assert_eq!(
        event["content"],
        json!(format!("{PERSON} commented on {CARD} \"{TITLE}\":\n{text}")),
        "{event}"
    );
}

/// THE NAMED TEST (DL-554 item 1). A comment the person sends through the
/// shared write core reaches the session once, is recorded as delivered, and
/// the session's ack records it as received; a second ack writes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn a_comment_the_person_sends_reaches_the_session_once_and_its_ack_is_recorded() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;

    let mut serve = Serve::spawn(&fixture.data_dir, true);
    let init = serve.initialize();
    assert_eq!(
        init["capabilities"]["experimental"]["claude/channel"],
        json!({}),
        "{init}"
    );
    let instructions = init["instructions"].as_str().expect("instructions");
    for word in ["card", "comment", "answer", "follow_up", "hylla_card_ack"] {
        assert!(instructions.contains(word), "{word}: {instructions}");
    }

    let said = fixture
        .comment(CARD, "c-said", "Look at the login page.", &[ASKER])
        .await;
    let event = serve.next_event();
    assert_comment_event(&event, &said, "Look at the login page.");
    await_receipt(&work, &said, ReceiptStage::Delivered).await;

    let acked = serve.ack(CARD, &said);
    let first = &acked["result"]["structuredContent"];
    assert_eq!(first["written"], json!(true), "{acked}");
    assert_eq!(first["recipient"], json!(ASKER), "{acked}");
    assert_eq!(
        receipts(&work, &said).await,
        vec![
            (ASKER.to_owned(), ReceiptStage::Delivered),
            (ASKER.to_owned(), ReceiptStage::Received),
        ]
    );
    let again = serve.ack(CARD, &said);
    let second = &again["result"]["structuredContent"];
    assert_eq!(second["written"], json!(false), "{again}");
    assert_eq!(second["receipt_id"], first["receipt_id"], "{again}");
    assert_eq!(second["at"], first["at"], "{again}");
    assert_eq!(receipts(&work, &said).await.len(), 2, "a second ack wrote");

    let sentinel = fixture.comment(CARD, "z-sentinel", "done", &[ASKER]).await;
    assert_comment_event(&serve.next_event(), &sentinel, "done");
    let rest = serve.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");
}

/// Two sessions, each one name (DL-438 item 5, DL-619). Bound serves are
/// known the moment they start, so the person can send a new card to one
/// that has never written; and an older name of a session reaches it under
/// its current name: an item stored before the rename, and a reply the
/// person addresses to that older name now. Each serve gets only its own.
#[tokio::test(flavor = "multi_thread")]
async fn two_sessions_each_get_what_names_them_and_an_old_name_reaches_its_session() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    let old = raw_comment(&work, CARD, "c-old", PERSON, &["hylla-main"]).await;

    let mut orch = Serve::spawn_as(&fixture.data_dir, ASKER);
    orch.initialize();
    let mut planner = Serve::spawn_as(&fixture.data_dir, "planner");
    planner.initialize();

    let event = orch.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(old.id.to_string()),
        "{event}"
    );
    let acked = orch.ack(CARD, old.id.as_str());
    assert_eq!(
        acked["result"]["structuredContent"]["written"],
        json!(true),
        "an item addressed to an older name is the session's own to acknowledge: {acked}"
    );
    assert_eq!(
        receipts(&work, old.id.as_str()).await.last(),
        Some(&(ASKER.to_owned(), ReceiptStage::Received))
    );

    let reply = fixture
        .comment(CARD, "c-reply", "Over to you.", &["orchestrator"])
        .await;
    let event = orch.next_event();
    assert_eq!(event["meta"]["item_id"], json!(reply), "{event}");
    assert_eq!(
        event["meta"]["to"],
        json!(ASKER),
        "stored as the current name: {event}"
    );

    let made = card_create(
        &work,
        &fixture.settings().await,
        &author(PERSON),
        CardCreateRequest {
            key: "c-for-planner".to_owned(),
            title: "For the planner".to_owned(),
            body: "Plan this.".to_owned(),
            column: COLUMN.to_owned(),
            to: Some(names(&["planner"])),
            attachments: Vec::new(),
            links: Vec::new(),
        },
    )
    .await
    .expect("a new card to a session that has never written");
    let event = planner.next_event();
    assert_eq!(event["meta"]["kind"], json!("card"), "{event}");
    assert_eq!(event["meta"]["item_id"], json!(made.card_id), "{event}");
    assert_eq!(event["meta"]["to"], json!("planner"), "{event}");

    let orch_sentinel = fixture.comment(CARD, "z-orch", "done", &[ASKER]).await;
    let event = orch.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(orch_sentinel),
        "orch got something else first: {event}"
    );
    let planner_sentinel = fixture
        .comment("c-for-planner", "z-planner", "done", &["planner"])
        .await;
    let event = planner.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(planner_sentinel),
        "planner got something else first: {event}"
    );
    assert!(channel_events(&orch.finish()).is_empty());
    assert!(channel_events(&planner.finish()).is_empty());
}

/// A card the person makes arrives as `card`, and an answer they send through
/// the desktop's answer path arrives as `answer`, addressed to the asker.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_and_an_answer_the_person_sends_arrive_as_their_own_kinds() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let on = card(&work, CARD).await;
    let question = ask(&work, "q-which", ASKER).await;

    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();

    let made = card_create(
        &work,
        &fixture.settings().await,
        &author(PERSON),
        CardCreateRequest {
            key: "k-new".to_owned(),
            title: "Fix the login".to_owned(),
            body: "It loops.".to_owned(),
            column: COLUMN.to_owned(),
            to: Some(names(&[ASKER])),
            attachments: Vec::new(),
            links: Vec::new(),
        },
    )
    .await
    .expect("the person's card");
    let event = serve.next_event();
    assert_eq!(event["meta"]["kind"], json!("card"), "{event}");
    assert_eq!(event["meta"]["card_id"], json!("k-new"), "{event}");
    assert_eq!(event["meta"]["item_id"], json!(made.card_id), "{event}");
    assert_eq!(
        event["content"],
        json!(format!(
            "{PERSON} made card k-new: Fix the login\nIt loops."
        )),
        "{event}"
    );

    let answered = fixture
        .runner()
        .await
        .answer_with_files(
            on.id.as_str(),
            question.id.as_str(),
            "The second one.",
            Vec::new(),
            Some(names(&[ASKER])),
        )
        .await
        .expect("the person's answer");
    let event = serve.next_event();
    assert_eq!(event["meta"]["kind"], json!("answer"), "{event}");
    assert_eq!(event["meta"]["card_id"], json!(CARD), "{event}");
    assert_eq!(
        event["meta"]["item_id"],
        json!(answered.answer_id),
        "{event}"
    );
    assert_eq!(
        event["meta"]["question_id"],
        json!(question.id.to_string()),
        "{event}"
    );
    assert!(
        event["meta"]["to"]
            .as_str()
            .is_some_and(|to| to.split(',').any(|name| name == ASKER)),
        "the asker is a recipient: {event}"
    );
    assert_eq!(
        event["content"],
        json!(format!("{PERSON} answered: q-which?\nThe second one.")),
        "{event}"
    );
    let rest = serve.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");
}

/// What is addressed to someone else, to no one, or written by the channel
/// author itself never goes out: the first event is the sentinel written
/// after all of them.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_not_addressed_to_the_author_or_is_its_own_never_goes_out() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    raw_comment(&work, CARD, "a-builder", PERSON, &["builder"]).await;
    raw_comment(&work, CARD, "b-no-one", PERSON, &[]).await;
    raw_comment(&work, CARD, "c-own", ASKER, &[ASKER]).await;

    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    raw_comment(&work, CARD, "d-builder-later", PERSON, &["builder"]).await;
    let sentinel = fixture.comment(CARD, "z-sentinel", "done", &[ASKER]).await;
    assert_comment_event(&serve.next_event(), &sentinel, "done");
    let rest = serve.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");
}

/// Items written while no session ran go out on the first poll, oldest
/// first. One the session never acknowledged is offered to the next session,
/// marked as sent again; one it acknowledged never is.
#[tokio::test(flavor = "multi_thread")]
async fn waiting_items_arrive_on_the_first_poll_and_only_unacknowledged_ones_come_again() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    let read = fixture.comment(CARD, "a-read", "first", &[ASKER]).await;
    let unread = fixture.comment(CARD, "b-unread", "second", &[ASKER]).await;

    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    assert_comment_event(&serve.next_event(), &read, "first");
    assert_comment_event(&serve.next_event(), &unread, "second");
    await_receipt(&work, &unread, ReceiptStage::Delivered).await;
    let acked = serve.ack(CARD, &read);
    assert_eq!(
        acked["result"]["structuredContent"]["written"],
        json!(true),
        "{acked}"
    );
    let rest = serve.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");

    let mut restarted = Serve::spawn(&fixture.data_dir, true);
    restarted.initialize();
    let again = restarted.next_event();
    assert_eq!(again["meta"]["item_id"], json!(unread), "{again}");
    assert_eq!(
        again["content"],
        json!(format!(
            "{PERSON} commented on {CARD} \"{TITLE}\": {SENT_AGAIN}\nsecond"
        )),
        "{again}"
    );
    let sentinel = fixture.comment(CARD, "z-sentinel", "done", &[ASKER]).await;
    assert_comment_event(&restarted.next_event(), &sentinel, "done");
    let rest = restarted.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");
    assert_eq!(
        receipts(&work, &read).await,
        vec![
            (ASKER.to_owned(), ReceiptStage::Delivered),
            (ASKER.to_owned(), ReceiptStage::Received),
        ],
        "an acknowledged item was handed over again"
    );
}

/// The ack refuses, each by its own code and writing nothing: a serve with no
/// channel, an item that is not on the card named, an item not addressed to
/// the channel author, and, on a pinned serve, another card.
#[tokio::test(flavor = "multi_thread")]
async fn the_ack_refuses_what_it_cannot_acknowledge() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    card(&work, OTHER_CARD).await;
    let elsewhere = raw_comment(&work, OTHER_CARD, "a-elsewhere", PERSON, &["builder"]).await;
    let for_builder = raw_comment(&work, CARD, "b-for-builder", PERSON, &["builder"]).await;
    let mine = raw_comment(&work, CARD, "c-mine", PERSON, &[ASKER]).await;

    let mut off = Serve::spawn(&fixture.data_dir, false);
    off.initialize();
    let refused = off.ack(CARD, mine.id.as_str());
    assert_eq!(refusal(&refused), "board-channel-off", "{refused}");
    off.finish();

    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    let event = serve.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(mine.id.to_string()),
        "{event}"
    );
    let refused = serve.ack(CARD, elsewhere.id.as_str());
    assert_eq!(refusal(&refused), "item-not-on-card", "{refused}");
    let refused = serve.ack(CARD, for_builder.id.as_str());
    assert_eq!(refusal(&refused), "not-addressed", "{refused}");
    await_receipt(&work, mine.id.as_str(), ReceiptStage::Delivered).await;
    serve.finish();

    let mut pinned = Serve::spawn_pinned(&fixture.data_dir, CARD, "builder");
    pinned.initialize();
    let event = pinned.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(for_builder.id.to_string()),
        "{event}"
    );
    let refused = pinned.ack(OTHER_CARD, elsewhere.id.as_str());
    assert_eq!(refusal(&refused), "card-outside-pin", "{refused}");
    await_receipt_by(
        &work,
        for_builder.id.as_str(),
        "builder",
        ReceiptStage::Delivered,
    )
    .await;
    pinned.finish();

    for (item, want) in [
        (&elsewhere, vec![]),
        (
            &for_builder,
            vec![("builder".to_owned(), ReceiptStage::Delivered)],
        ),
        (&mine, vec![(ASKER.to_owned(), ReceiptStage::Delivered)]),
    ] {
        assert_eq!(
            receipts(&work, item.id.as_str()).await,
            want,
            "a refused ack wrote on {}",
            item.id
        );
    }
}

/// A serve pinned to one card receives only that card's items, even ones
/// addressed to its agent on another card.
#[tokio::test(flavor = "multi_thread")]
async fn a_pinned_serve_receives_only_its_own_cards_items() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    card(&work, OTHER_CARD).await;
    raw_comment(&work, OTHER_CARD, "a-other", PERSON, &["builder"]).await;
    let own = raw_comment(&work, CARD, "b-own", PERSON, &["builder"]).await;

    let mut serve = Serve::spawn_pinned(&fixture.data_dir, CARD, "builder");
    serve.initialize();
    let event = serve.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(own.id.to_string()),
        "{event}"
    );
    raw_comment(&work, OTHER_CARD, "c-other-later", PERSON, &["builder"]).await;
    let sentinel = raw_comment(&work, CARD, "z-sentinel", PERSON, &["builder"]).await;
    let event = serve.next_event();
    assert_eq!(
        event["meta"]["item_id"],
        json!(sentinel.id.to_string()),
        "{event}"
    );
    let rest = serve.finish();
    assert!(channel_events(&rest).is_empty(), "stray events: {rest:?}");
}

/// A minted `.mcp.json` entry routes hylla through the gate built into
/// `hylla`, whose own probe initialises the serve before the session does.
/// With items already waiting and a 50 ms poll, the serve may notify while
/// that probe waits for its replies: twenty times over, the capability, every
/// waiting event and every ack still cross the gate.
#[tokio::test(flavor = "multi_thread")]
async fn through_the_gate_waiting_items_arrive_and_are_acknowledged_every_time() {
    const RUNS: usize = 20;
    const BACKLOG: usize = 3;
    let fixture = Fixture::new();
    let keep: hylla_harness::Policy =
        serde_json::from_value(json!({"default_presence": "keep"})).expect("policy");
    let record = hylla_harness::mint_gate(
        "board-channel",
        &keep,
        None,
        hylla_harness::UpstreamCommand {
            command: env!("CARGO_BIN_EXE_hylla").to_owned(),
            args: vec![
                "serve".to_owned(),
                "--board-channel".to_owned(),
                ASKER.to_owned(),
            ],
            env: Vec::new(),
        },
    )
    .expect("mint");
    let record_path = fixture.data_dir.with_file_name("mint.json");
    std::fs::write(
        &record_path,
        serde_json::to_vec(&record).expect("record serializes"),
    )
    .expect("write the mint record");
    let no_path = fixture.data_dir.with_file_name("empty-path");
    std::fs::create_dir_all(&no_path).expect("create the empty PATH dir");
    let work = fixture.work().await;
    card(&work, CARD).await;

    for run in 0..RUNS {
        let mut waiting = Vec::new();
        for n in 0..BACKLOG {
            let text = format!("run {run:02} item {n}");
            let key = format!("r{run:02}-{n}");
            waiting.push((fixture.comment(CARD, &key, &text, &[ASKER]).await, text));
        }
        let mut serve = Serve::spawn_behind_gate(&record_path, &fixture.data_dir, &no_path);
        let init = serve.initialize();
        assert_eq!(
            init["capabilities"]["experimental"]["claude/channel"],
            json!({}),
            "run {run}: {init}"
        );
        for (item, text) in &waiting {
            assert_comment_event(&serve.next_event(), item, text);
        }
        for (item, _) in &waiting {
            await_receipt(&work, item, ReceiptStage::Delivered).await;
            let acked = serve.ack(CARD, item);
            assert_eq!(
                acked["result"]["structuredContent"]["written"],
                json!(true),
                "run {run}: {acked}"
            );
            assert_eq!(
                receipts(&work, item).await.last(),
                Some(&(ASKER.to_owned(), ReceiptStage::Received)),
                "run {run}"
            );
        }
        let rest = serve.finish();
        assert!(
            channel_events(&rest).is_empty(),
            "run {run}: stray events: {rest:?}"
        );
    }
}

/// A session that ends on an error exits non-zero on its own, its client still holding stdin, and
/// closes its audit run as `failed`. The watcher is broken after a tool call opened the run: a
/// question row it can no longer decode, then a write that moves the head so the next poll reads
/// it.
#[tokio::test(flavor = "multi_thread")]
async fn a_session_that_fails_closes_its_audit_run_as_failed() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    ask(&work, "a-mine", ASKER).await;

    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));

    // Counted from the rows the statement itself returned.
    let corrupted: Vec<String> = rusqlite::Connection::open(fixture.work_db.as_std_path())
        .expect("open work.db")
        .prepare("UPDATE nodes SET content = 'not a payload' WHERE kind = ?1 RETURNING kind")
        .expect("prepare the corruption")
        .query_map([WorkNodeKind::Question.as_str()], |row| row.get(0))
        .expect("corrupt the question")
        .collect::<Result<_, _>>()
        .expect("corrupted rows");
    assert_eq!(
        corrupted,
        [WorkNodeKind::Question.as_str()],
        "exactly the one question row"
    );
    ask(&work, "b-moves-the-head", "someone-else").await;

    serve
        .io
        .wait_for_stderr(&mut serve.child, "board channel could not use work.db");
    // A failed serve exits on its own, its client still holding stdin open.
    let deadline = Instant::now() + response_ceiling();
    let status = loop {
        if let Some(status) = serve.child.try_wait().expect("poll hylla serve") {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = serve.child.kill();
            let _ = serve.child.wait();
            panic!("the serve outlived a broken watcher");
        }
        std::thread::sleep(Duration::from_millis(INTERVAL_MS));
    };
    assert!(!status.success(), "a broken watcher must end the serve");
    drop(serve.stdin.take());
    serve.io.join();

    let audit = hylla_audit::AuditDb::open(
        Utf8PathBuf::from_path_buf(fixture.data_dir.join("audit.db")).expect("utf8"),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");
    let runs = audit
        .runs_by_agent("board-channel-test", None)
        .await
        .expect("runs");
    assert_eq!(runs.items.len(), 1, "{:?}", runs.items);
    assert_eq!(runs.items[0].outcome, "failed", "{:?}", runs.items[0]);
    assert!(runs.items[0].ended_ms.is_some(), "{:?}", runs.items[0]);
}

/// A client that keeps the serve's stdin open but no longer reads its stdout: what the serve
/// writes next fails, while what it is sent still arrives.
struct Unread {
    child: Child,
    stdin: ChildStdin,
    stderr: std::sync::Arc<std::sync::Mutex<String>>,
}

impl Unread {
    /// A `--board-channel` serve past its handshake, whose stdout the client has closed.
    fn spawn(data_dir: &Path) -> Self {
        use std::io::{BufRead as _, BufReader, Read as _};
        let mut child = settings_rows::hylla(data_dir)
            .args(["serve", "--board-channel", ASKER])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hylla serve");
        let mut stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let mut stderr_pipe = child.stderr.take().expect("stderr");
        let stderr = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let sink = std::sync::Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut chunk = [0_u8; 4096];
            while let Ok(read) = stderr_pipe.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                sink.lock()
                    .expect("stderr sink")
                    .push_str(&String::from_utf8_lossy(&chunk[..read]));
            }
        });
        send_line(
            &mut stdin,
            &json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "board-channel-test", "version": "0.1.0"},
                },
            }),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            let read = reader.read_line(&mut line);
            // The reader goes back with the line: dropping it is the client stopping reading.
            let _sent_back = tx.send((read.map(|_| line), reader));
        });
        let (line, reader) = rx
            .recv_timeout(response_ceiling())
            .expect("the serve answers initialize");
        let init: Value = serde_json::from_str(&line.expect("read stdout")).expect("JSON");
        assert_eq!(init["id"], json!(1), "{init}");
        send_line(
            &mut stdin,
            &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        );
        drop(reader);
        Self {
            child,
            stdin,
            stderr,
        }
    }

    /// Writes `msg` if the serve still reads; a serve that has already exited cannot.
    fn try_send(&mut self, msg: &Value) {
        use std::io::Write as _;
        let _ended_first = writeln!(self.stdin, "{msg}").and_then(|()| self.stdin.flush());
    }

    fn stderr(&self) -> String {
        self.stderr.lock().expect("stderr sink").clone()
    }

    /// The exit the serve reaches on its own, the client still holding stdin open.
    fn exit(&mut self) -> std::process::ExitStatus {
        let deadline = Instant::now() + response_ceiling();
        loop {
            if let Some(status) = self.child.try_wait().expect("poll hylla serve") {
                // The drain may still hold the last bytes the serve wrote.
                std::thread::sleep(Duration::from_millis(INTERVAL_MS));
                return status;
            }
            if Instant::now() >= deadline {
                // Best effort before the verdict: a child that just exited rejects the kill.
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!(
                    "the serve kept running with stdin open\n--- stderr ---\n{}",
                    self.stderr()
                );
            }
            std::thread::sleep(Duration::from_millis(INTERVAL_MS));
        }
    }
}

/// A client that stops reading the serve's stdout but keeps stdin open: the next board item
/// cannot be written, so the serve ends on its own, says why in one line, and frees its name.
/// The session then starts again under that name, and the item it lost arrives.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_that_cannot_write_its_channel_ends_loudly_and_frees_its_name() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;

    let mut unread = Unread::spawn(&fixture.data_dir);
    let held = refused_serve(&fixture.data_dir, &["--board-channel", ASKER]);
    assert!(
        held.contains(&format!("--board-channel {ASKER} is already connected")),
        "{held}"
    );

    let lost = fixture
        .comment(CARD, "c-lost", "Are you there?", &[ASKER])
        .await;
    let deadline = Instant::now() + response_ceiling();
    while !unread
        .stderr()
        .contains("board channel could not send an event")
    {
        if unread.child.try_wait().expect("poll").is_some() || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(INTERVAL_MS));
    }
    unread.try_send(&json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "hylla_board_get", "arguments": {}},
    }));
    let status = unread.exit();
    let stderr = unread.stderr();
    assert!(
        !status.success(),
        "a serve that lost its channel exited clean\n{stderr}"
    );
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("error: "))
        .collect();
    assert_eq!(errors.len(), 1, "one line says why\n{stderr}");
    assert!(
        errors[0].contains("board channel could not send an event"),
        "{stderr}"
    );
    assert!(
        !receipts(&work, &lost)
            .await
            .contains(&(ASKER.to_owned(), ReceiptStage::Delivered)),
        "an item never written is not delivered"
    );

    let mut again = Serve::spawn(&fixture.data_dir, true);
    again.initialize();
    assert_comment_event(&again.next_event(), &lost, "Are you there?");
    drop(unread);
    again.finish();
}

/// A line the serve must answer, written while it cannot write, ends its service loop with the
/// client still holding stdin: the serve exits rather than keep its tools on a dead transport,
/// and frees its name.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_whose_transport_dies_with_stdin_open_exits_and_frees_its_name() {
    let fixture = Fixture::new();
    let mut unread = Unread::spawn(&fixture.data_dir);
    refused_serve(&fixture.data_dir, &["--board-channel", ASKER]);

    unread.try_send(&json!({"jsonrpc": "2.0"}));
    let status = unread.exit();
    // rmcp 3.9 ends this loop as `Closed`, the reason stdin EOF gives too, so the serve
    // cannot tell it from the client leaving.
    assert!(status.success(), "{status:?}\n{}", unread.stderr());

    let mut again = Serve::spawn(&fixture.data_dir, true);
    again.initialize();
    drop(unread);
    again.finish();
}

/// A client that holds stdin open and sends nothing more, as an idle harness does: the serve that
/// cannot write its channel must still exit, say why in one line, and free its name.
#[tokio::test(flavor = "multi_thread")]
async fn an_idle_client_still_sees_the_serve_end_and_its_name_freed() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    let mut unread = Unread::spawn(&fixture.data_dir);
    let lost = fixture.comment(CARD, "c-idle", "Idle?", &[ASKER]).await;
    let status = unread.exit();
    let stderr = unread.stderr();
    assert!(!status.success(), "{stderr}");
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("error: "))
        .collect();
    assert_eq!(errors.len(), 1, "one line says why\n{stderr}");
    let mut again = Serve::spawn(&fixture.data_dir, true);
    again.initialize();
    assert_comment_event(&again.next_event(), &lost, "Idle?");
    drop(unread);
    again.finish();
}

/// The one line a serve that cannot write its channel leaves is for a person: plain words, the
/// cause once, and the way back, never Rust type paths.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_that_cannot_write_its_channel_says_why_in_one_plain_line() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    let mut unread = Unread::spawn(&fixture.data_dir);
    fixture.comment(CARD, "c-plain", "Plain?", &[ASKER]).await;
    let status = unread.exit();
    let stderr = unread.stderr();
    assert!(!status.success(), "{stderr}");
    let errors: Vec<&str> = stderr
        .lines()
        .filter(|line| line.starts_with("error: "))
        .collect();
    assert_eq!(errors.len(), 1, "one line says why\n{stderr}");
    let line = errors[0];
    assert!(
        line.contains("board channel could not send an event"),
        "{line}"
    );
    assert!(!line.contains("::"), "no Rust paths: {line}");
    assert!(!line.contains('<'), "no Rust types: {line}");
    assert_eq!(
        line.to_lowercase().matches("broken pipe").count(),
        1,
        "the cause once: {line}"
    );
    assert!(line.ends_with("reconnect (/mcp)"), "the way back: {line}");
    drop(unread);
}

impl Serve {
    /// `hylla serve` with its INFO tracing on, so a test sees every line a person could read.
    fn spawn_logged(data_dir: &Path, channel: bool) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.env("RUST_LOG", "info").arg("serve");
        if channel {
            command.args(["--board-channel", ASKER]);
        }
        Self::spawn_command(command)
    }

    /// `hylla serve` with `RUST_LOG` unset, whatever this test's own environment holds, so a test
    /// sees what the compiled default logs.
    fn spawn_with_default_log(data_dir: &Path) -> Self {
        let mut command = settings_rows::hylla(data_dir);
        command.env_remove("RUST_LOG").arg("serve");
        Self::spawn_command(command)
    }

    /// The serve's whole stderr once it has ended on its own, which must be a failure: the
    /// client still holds stdin open, as a session does.
    fn failed_stderr(mut self) -> String {
        let deadline = Instant::now() + response_ceiling();
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("poll hylla serve") {
                break status;
            }
            if Instant::now() >= deadline {
                // Best effort before the verdict: a child that just exited rejects the kill.
                let _ = self.child.kill();
                let _ = self.child.wait();
                panic!(
                    "the serve kept running\n--- stderr ---\n{}",
                    self.io.stderr_so_far()
                );
            }
            std::thread::sleep(Duration::from_millis(INTERVAL_MS));
        };
        drop(self.stdin.take());
        let stderr = self.io.join_with_stderr();
        assert!(!status.success(), "a failed serve exited clean\n{stderr}");
        stderr
    }
}

/// The one line a failed serve leaves for a person, checked as a person reads it: exactly one
/// error line, no Rust type paths, `cause` once in the whole of stderr (so no INFO line repeats
/// it either), and the way back at its end.
fn the_one_error_line(stderr: &str, says: &str, cause: &str) -> String {
    let errors = error_lines(stderr);
    assert_eq!(errors.len(), 1, "one line says why\n{stderr}");
    let line = &errors[0];
    assert!(line.contains(says), "{line}");
    assert!(!line.contains("::"), "no Rust paths: {line}");
    assert!(!line.contains('<'), "no Rust types: {line}");
    assert_eq!(line.matches(cause).count(), 1, "the cause once: {line}");
    assert_eq!(
        stderr.matches(cause).count(),
        1,
        "no other stderr line repeats the cause\n{stderr}"
    );
    assert!(line.ends_with("(/mcp)"), "the way back: {line}");
    // Kept in the test's output, so a run shows the line a person reads.
    eprintln!("the serve's line: {line}");
    line.to_owned()
}

/// A `work.db` that fails while the session runs ends the serve with one plain line.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_whose_work_db_fails_says_why_in_one_plain_line() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    ask(&work, "a-mine", ASKER).await;
    let mut serve = Serve::spawn_logged(&fixture.data_dir, true);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));

    let corrupted: Vec<String> = rusqlite::Connection::open(fixture.work_db.as_std_path())
        .expect("open work.db")
        .prepare("UPDATE nodes SET content = 'not a payload' WHERE kind = ?1 RETURNING kind")
        .expect("prepare the corruption")
        .query_map([WorkNodeKind::Question.as_str()], |row| row.get(0))
        .expect("corrupt the question")
        .collect::<Result<_, _>>()
        .expect("corrupted rows");
    assert_eq!(corrupted, [WorkNodeKind::Question.as_str()]);
    ask(&work, "b-moves-the-head", "someone-else").await;

    let stderr = serve.failed_stderr();
    assert_eq!(
        error_lines(&stderr).len(),
        1,
        "single-error control\n{stderr}"
    );
    let line = the_one_error_line(
        &stderr,
        "board channel could not use work.db",
        "is not a well-formed work row",
    );
    assert!(line.ends_with("reconnect (/mcp)"), "{line}");
}

/// A row that cannot be read reaches the real serve's stderr by id, at the level a serve
/// logs by default, and the reply over stdio holds no id.
#[tokio::test(flavor = "multi_thread")]
async fn a_malformed_row_is_named_in_the_serve_log_and_not_in_the_reply() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    let bad = card(&work, CARD).await;
    let mut serve = Serve::spawn_with_default_log(&fixture.data_dir);
    serve.initialize();

    let corrupted: Vec<String> = rusqlite::Connection::open(fixture.work_db.as_std_path())
        .expect("open work.db")
        .prepare("UPDATE nodes SET content = 'not a payload' WHERE kind = ?1 RETURNING kind")
        .expect("prepare the corruption")
        .query_map([WorkNodeKind::Card.as_str()], |row| row.get(0))
        .expect("corrupt the card")
        .collect::<Result<_, _>>()
        .expect("corrupted rows");
    assert_eq!(corrupted, [WorkNodeKind::Card.as_str()]);

    let reply = serve.call("hylla_board_get", json!({}));
    assert_eq!(reply["error"]["code"], json!(-32603), "{reply}");
    assert_eq!(
        reply["error"]["data"]["hylla_error"],
        json!("read-cannot-complete"),
        "{reply}"
    );
    assert!(!reply.to_string().contains(bad.id.as_str()), "{reply}");

    let deadline = Instant::now() + response_ceiling();
    while !serve.io.stderr_so_far().contains(bad.id.as_str()) {
        assert!(
            Instant::now() < deadline,
            "the log must name the row\n--- stderr ---\n{}",
            serve.io.stderr_so_far()
        );
        std::thread::sleep(Duration::from_millis(INTERVAL_MS));
    }
    serve.finish();
}

/// A `settings.db` that fails while the session runs ends the serve with one plain line.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_whose_settings_db_fails_says_why_in_one_plain_line() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    let mut serve = Serve::spawn_logged(&fixture.data_dir, true);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));

    // A declaration no reader accepts, written as any other writer of `settings.db` could.
    fixture
        .settings()
        .await
        .setting_set(hylla_settings::BOARD_ALIASES_KEY, &json!({"aliases": 42}))
        .await
        .expect("a malformed declaration");

    let stderr = serve.failed_stderr();
    let line = the_one_error_line(
        &stderr,
        "board channel could not read settings.db",
        "settings `board.aliases`",
    );
    assert!(line.ends_with("reconnect (/mcp)"), "{line}");
}

/// A client that fails the handshake ends the serve with one plain line, for each way the
/// pinned rmcp can fail it from the client's side.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_whose_start_fails_says_why_in_one_plain_line() {
    let fixture = Fixture::new();

    // The client leaves before it asks to start.
    let mut serve = Serve::spawn_logged(&fixture.data_dir, true);
    drop(serve.stdin.take());
    let stderr = serve.failed_stderr();
    the_one_error_line(
        &stderr,
        "could not start a session",
        "the client closed the connection",
    );

    // The client's first message is not a request at all. (A first request of another kind is
    // answered with an error and the serve waits for the start.)
    let mut serve = Serve::spawn_logged(&fixture.data_dir, true);
    serve.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let stderr = serve.failed_stderr();
    the_one_error_line(
        &stderr,
        "could not start a session",
        "did not ask to start a session",
    );
}

/// What the audit close's own cause says, and the session's, in the tests that break both.
const RUN_CAUSE: &str = "is not running";
const SESSION_CAUSE: &str = "is not a well-formed work row";

/// What a run the serve could not close is left as, in the words its line uses for each.
const STILL_OPEN: &str = "it stays open in audit.db";
const CLOSED_ELSEWHERE: &str = "it was closed elsewhere in audit.db";
const MISSING: &str = "it is missing from audit.db";
/// What a line says when the close failed before it read what the run is: no claim about it.
const NOTHING_WRITTEN: &str = "nothing was written to audit.db";

/// `audit.db` as another writer of it opens it, with the serve's one live run.
async fn the_live_run(fixture: &Fixture) -> (hylla_audit::AuditDb, hylla_audit::RunMeta) {
    let audit = hylla_audit::AuditDb::open(
        Utf8PathBuf::from_path_buf(fixture.data_dir.join("audit.db")).expect("utf8"),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");
    let mut runs = audit
        .runs_by_agent("board-channel-test", None)
        .await
        .expect("runs");
    assert_eq!(runs.items.len(), 1, "{:?}", runs.items);
    let run = runs.items.remove(0);
    (audit, run)
}

/// Closes the serve's open audit run from a second connection, as any other writer of
/// `audit.db` could, so the serve's own close at the end of the session fails. Answers the
/// run's id.
async fn close_the_live_run_elsewhere(fixture: &Fixture) -> String {
    let (audit, run) = the_live_run(fixture).await;
    audit
        .finish_live_run(
            &run.run_id,
            &hylla_audit::LiveRunFinish {
                ended_ms: run.started_ms + 1,
                outcome: "exited".to_owned(),
                usage_json: "{}".to_owned(),
                transcript_xxh64: "ef46db3751d8e999".to_owned(),
            },
        )
        .await
        .expect("the run closes elsewhere");
    run.run_id
}

/// A raw connection on `audit.db`, as any other writer of the file could hold, and the serve's
/// live run's id.
async fn raw_audit(fixture: &Fixture) -> (rusqlite::Connection, String) {
    let (_, run) = the_live_run(fixture).await;
    let audit = rusqlite::Connection::open(fixture.data_dir.join("audit.db")).expect("audit.db");
    (audit, run.run_id)
}

/// The line a session that ends cleanly leaves when its run could not be closed: the close's
/// cause once, the run's id once, the true words for what the run is left as and no other, and
/// the way back.
fn the_close_line(stderr: &str, run_id: &str, cause: &str, left: &str) -> String {
    let line = the_one_error_line(stderr, "could not close audit run", cause);
    assert_eq!(line.matches(run_id).count(), 1, "the run's id once: {line}");
    for words in [STILL_OPEN, CLOSED_ELSEWHERE, MISSING, NOTHING_WRITTEN] {
        assert_eq!(
            line.matches(words).count(),
            usize::from(words == left),
            "only {left:?}, once: {line}"
        );
    }
    assert!(line.ends_with("reconnect (/mcp)"), "{line}");
    line
}

/// `line` without its terminal colour codes: the serve's log colours its level unless
/// `NO_COLOR` is set, and a person reads the words, not the codes.
fn plain(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for code in chars.by_ref() {
                if code.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Every line of `stderr` a person reads as an error: the CLI's own `error:` line, and each
/// ERROR record of the serve's log.
fn error_lines(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .map(plain)
        .filter(|line| {
            line.starts_with("error: ") || line.split_whitespace().nth(1) == Some("ERROR")
        })
        .collect()
}

/// A session that fails, and whose audit run then cannot be closed, leaves exactly two error
/// lines, one per failure: first the serve's record of the run it could not close, then the
/// CLI's line for the session. Each names its own cause once and never the other's.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_session_whose_audit_run_cannot_close_says_each_failure_once() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    ask(&work, "a-mine", ASKER).await;
    let mut serve = Serve::spawn_logged(&fixture.data_dir, true);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));
    let run_id = close_the_live_run_elsewhere(&fixture).await;

    let corrupted: Vec<String> = rusqlite::Connection::open(fixture.work_db.as_std_path())
        .expect("open work.db")
        .prepare("UPDATE nodes SET content = 'not a payload' WHERE kind = ?1 RETURNING kind")
        .expect("prepare the corruption")
        .query_map([WorkNodeKind::Question.as_str()], |row| row.get(0))
        .expect("corrupt the question")
        .collect::<Result<_, _>>()
        .expect("corrupted rows");
    assert_eq!(corrupted, [WorkNodeKind::Question.as_str()]);
    ask(&work, "b-moves-the-head", "someone-else").await;

    let stderr = serve.failed_stderr();
    let errors = error_lines(&stderr);
    // Kept in the test's output, so a run shows the lines a person reads.
    eprintln!("the serve's lines:\n{}", errors.join("\n"));
    assert_eq!(errors.len(), 2, "one line per failure\n{stderr}");
    assert!(
        errors[0].contains("could not close audit run"),
        "the run's line comes first: {}",
        errors[0]
    );
    assert_eq!(
        errors[0].matches(&run_id).count(),
        1,
        "the run's id once: {}",
        errors[0]
    );
    assert!(
        errors[0].contains(CLOSED_ELSEWHERE),
        "what the run is left as: {}",
        errors[0]
    );
    assert!(
        errors[1].starts_with("error: serve MCP over stdio: board channel could not use work.db"),
        "the session's line comes last: {}",
        errors[1]
    );
    for (line, own, other) in [
        (&errors[0], RUN_CAUSE, SESSION_CAUSE),
        (&errors[1], SESSION_CAUSE, RUN_CAUSE),
    ] {
        assert_eq!(line.matches(own).count(), 1, "its own cause once: {line}");
        assert_eq!(line.matches(other).count(), 0, "not the other's: {line}");
        assert!(!line.contains("::"), "no Rust paths: {line}");
        assert!(line.ends_with("reconnect (/mcp)"), "the way back: {line}");
    }
    for cause in [RUN_CAUSE, SESSION_CAUSE] {
        assert_eq!(
            stderr.matches(cause).count(),
            1,
            "no other line repeats {cause:?}\n{stderr}"
        );
    }
    // A distinct cause in the ERROR record must not hide a second error from the oracle.
    let single_line_verdict = std::panic::catch_unwind(|| {
        the_one_error_line(
            &stderr,
            "board channel could not use work.db",
            SESSION_CAUSE,
        )
    });
    assert!(
        single_line_verdict.is_err(),
        "the single-error oracle accepted a tracing ERROR plus a CLI error\n{stderr}"
    );
}

/// A session that ends cleanly but whose audit run another writer already closed ends the serve
/// with one plain line saying the run was closed elsewhere.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_whose_audit_run_cannot_close_says_why_in_one_plain_line() {
    let fixture = Fixture::new();
    let mut serve = Serve::spawn_logged(&fixture.data_dir, false);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));
    let run_id = close_the_live_run_elsewhere(&fixture).await;
    drop(serve.stdin.take());

    the_close_line(&serve.failed_stderr(), &run_id, RUN_CAUSE, CLOSED_ELSEWHERE);
}

/// A run another writer removed from `audit.db` is said to be missing, never to stay open.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_whose_audit_run_is_gone_says_it_is_missing() {
    let fixture = Fixture::new();
    let mut serve = Serve::spawn_logged(&fixture.data_dir, false);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));
    let (audit, run_id) = raw_audit(&fixture).await;
    for table in ["tool_calls", "runs"] {
        audit
            .execute(&format!("DELETE FROM {table} WHERE run_id = ?1"), [&run_id])
            .expect("remove the run");
    }
    drop(serve.stdin.take());

    the_close_line(&serve.failed_stderr(), &run_id, MISSING, MISSING);
}

/// A close the store's driver refuses says nothing was written, since a driver failure does not
/// say whether the run was read; the row shows the run as the serve opened it.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_whose_audit_close_is_refused_says_nothing_was_written() {
    const REFUSED: &str = "a writer of audit.db refuses every close";
    let fixture = Fixture::new();
    let mut serve = Serve::spawn_logged(&fixture.data_dir, false);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));
    let (audit, run_id) = raw_audit(&fixture).await;
    audit
        .execute_batch(&format!(
            "CREATE TRIGGER refuse_close BEFORE UPDATE OF ended_at ON runs \
             BEGIN SELECT RAISE(ABORT, '{REFUSED}'); END;"
        ))
        .expect("refuse the close");
    drop(serve.stdin.take());

    the_close_line(&serve.failed_stderr(), &run_id, REFUSED, NOTHING_WRITTEN);
    let open: Option<String> = audit
        .query_row(
            "SELECT ended_at FROM runs WHERE run_id = ?1",
            [&run_id],
            |row| row.get(0),
        )
        .expect("the run is still there");
    assert_eq!(open, None, "the run stays open");
}

/// A run that still has a call with no result was read as open and is left open, so its line
/// says so.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_whose_run_has_a_pending_call_says_it_stays_open() {
    let fixture = Fixture::new();
    let mut serve = Serve::spawn_logged(&fixture.data_dir, false);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));
    let (db, run) = the_live_run(&fixture).await;
    db.start_live_tool_call(
        &run.run_id,
        &hylla_audit::LiveToolCallStart {
            ts_ms: run.started_ms + 1,
            tool_name: "another-writer".to_owned(),
            args_json: "{}".to_owned(),
        },
    )
    .await
    .expect("a call with no result");
    drop(serve.stdin.take());

    the_close_line(
        &serve.failed_stderr(),
        &run.run_id,
        "1 pending tool call(s)",
        STILL_OPEN,
    );
    let (audit, _) = raw_audit(&fixture).await;
    let ended: Option<String> = audit
        .query_row(
            "SELECT ended_at FROM runs WHERE run_id = ?1",
            [&run.run_id],
            |row| row.get(0),
        )
        .expect("the run is still there");
    assert_eq!(ended, None, "the run stays open");
}

/// Every column of the run's row that a close writes, as stored, or `None` once it is gone.
type StoredRun = Option<(String, Option<String>, String, String, String)>;

fn the_stored_run(audit: &rusqlite::Connection, run_id: &str) -> StoredRun {
    audit
        .query_row(
            "SELECT started_at, ended_at, outcome, usage_json, transcript_xxh64 FROM runs \
             WHERE run_id = ?1",
            [run_id],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .map(Some)
        .or_else(|e| match e {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(other),
        })
        .expect("read the run")
}

/// How another writer of `audit.db` leaves the serve's run before the serve closes it.
#[derive(Clone, Copy, Debug)]
enum LeftAs {
    /// Marked ended but with no end time: neither open nor closed.
    Mixed,
    /// Closed, with a start later than the serve's clock reads, so the end the serve gives it
    /// is refused before its state is read.
    ClosedWithLaterStart,
}

/// A close that fails before it reads what the run is claims nothing about the run: its line says
/// nothing was written, names the run once and no state, and the row is as the other writer left
/// it. With a failed session too, each failure has its own line.
async fn a_close_that_read_no_state_claims_none(left: LeftAs, session_fails: bool) {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    ask(&work, "a-mine", ASKER).await;
    let mut serve = Serve::spawn_logged(&fixture.data_dir, session_fails);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));
    let (audit, run_id) = raw_audit(&fixture).await;
    let set = match left {
        LeftAs::Mixed => "outcome = 'exited'",
        LeftAs::ClosedWithLaterStart => {
            "started_at = '2200-01-01T00:00:00.000Z', ended_at = '2200-01-01T00:00:01.000Z', \
             outcome = 'exited', transcript_xxh64 = 'ef46db3751d8e999'"
        }
    };
    audit
        .execute(
            &format!("UPDATE runs SET {set} WHERE run_id = ?1"),
            [&run_id],
        )
        .expect("another writer changes the run");
    let before = the_stored_run(&audit, &run_id);
    if session_fails {
        rusqlite::Connection::open(fixture.work_db.as_std_path())
            .expect("open work.db")
            .execute(
                "UPDATE nodes SET content = 'not a payload' WHERE kind = ?1",
                [WorkNodeKind::Question.as_str()],
            )
            .expect("corrupt the question");
        ask(&work, "b-moves-the-head", "someone-else").await;
    } else {
        drop(serve.stdin.take());
    }

    let stderr = serve.failed_stderr();
    let errors = error_lines(&stderr);
    eprintln!(
        "{left:?}, session fails {session_fails}:\n{}",
        errors.join("\n")
    );
    assert_eq!(
        errors.len(),
        1 + usize::from(session_fails),
        "one line per failure\n{stderr}"
    );
    let line = errors
        .iter()
        .find(|l| l.contains("could not close audit run"))
        .unwrap_or_else(|| panic!("no close line\n{stderr}"));
    assert_eq!(
        line.matches(&run_id).count(),
        1,
        "the run's id once: {line}"
    );
    let (cause, other_cause, explanation) = match left {
        LeftAs::Mixed => (
            "has mixed running/terminal columns",
            "ended_ms precedes started_ms",
            "its row in audit.db is malformed",
        ),
        LeftAs::ClosedWithLaterStart => (
            "ended_ms precedes started_ms",
            "has mixed running/terminal columns",
            "its close was refused",
        ),
    };
    assert!(line.contains(explanation), "{left:?}: {line}");
    assert_eq!(
        line.matches(cause).count(),
        1,
        "its close cause once: {line}"
    );
    assert_eq!(
        stderr.matches(cause).count(),
        1,
        "no other stderr line repeats the close cause\n{stderr}"
    );
    assert!(
        !stderr.contains(other_cause),
        "not the other close cause\n{stderr}"
    );
    assert!(
        !line.contains(SESSION_CAUSE),
        "not the session's cause: {line}"
    );
    assert_eq!(line.matches(NOTHING_WRITTEN).count(), 1, "{line}");
    for state in [STILL_OPEN, CLOSED_ELSEWHERE, MISSING] {
        assert!(!line.contains(state), "no claim about the run: {line}");
    }
    assert!(line.ends_with("reconnect (/mcp)"), "{line}");
    assert!(!line.contains("::"), "{line}");
    assert_eq!(
        the_stored_run(&audit, &run_id),
        before,
        "nothing was written"
    );
    if session_fails {
        let session_line = &errors[1];
        assert!(
            session_line
                .starts_with("error: serve MCP over stdio: board channel could not use work.db"),
            "the session's line comes last: {session_line}"
        );
        assert_eq!(
            session_line.matches(SESSION_CAUSE).count(),
            1,
            "{session_line}"
        );
        assert!(
            !session_line.contains(cause),
            "not the close cause: {session_line}"
        );
        assert_eq!(
            stderr.matches(SESSION_CAUSE).count(),
            1,
            "the session's cause once\n{stderr}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clean_session_whose_run_row_is_mixed_claims_nothing_about_it() {
    a_close_that_read_no_state_claims_none(LeftAs::Mixed, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_session_whose_run_row_is_mixed_claims_nothing_about_it() {
    a_close_that_read_no_state_claims_none(LeftAs::Mixed, true).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clean_session_whose_run_closed_with_a_later_start_claims_nothing_about_it() {
    a_close_that_read_no_state_claims_none(LeftAs::ClosedWithLaterStart, false).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_session_whose_run_closed_with_a_later_start_claims_nothing_about_it() {
    a_close_that_read_no_state_claims_none(LeftAs::ClosedWithLaterStart, true).await;
}

/// A close that meets another writer's lock through the whole declared wait says so once, names
/// the run once, claims nothing about the run, and leaves its row as it was. The wait is declared
/// short, as any install may declare it, so the test meets the end of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_close_that_outwaits_the_declared_lock_says_nothing_was_written() {
    const LOCKED: &str = "stayed locked by another connection";
    let fixture = Fixture::new();
    settings_rows::settings_set(
        &fixture.data_dir,
        hylla_config::STORAGE_WRITE_ROW,
        r#"{"busy_timeout_ms":20,"max_attempts":2,"base_backoff_ms":5,"max_backoff_ms":5}"#,
    );
    let mut serve = Serve::spawn_logged(&fixture.data_dir, false);
    serve.initialize();
    serve.call("hylla_board_get", json!({}));
    let (audit, run_id) = raw_audit(&fixture).await;
    let before = the_stored_run(&audit, &run_id);
    audit
        .execute_batch("BEGIN IMMEDIATE")
        .expect("another writer takes the lock");
    drop(serve.stdin.take());

    let stderr = serve.failed_stderr();
    let line = the_one_error_line(&stderr, "could not close audit run", LOCKED);
    assert!(line.contains("2 attempts"), "the declared wait: {line}");
    assert_eq!(
        line.matches(&run_id).count(),
        1,
        "the run's id once: {line}"
    );
    assert_eq!(line.matches(NOTHING_WRITTEN).count(), 1, "{line}");
    for state in [STILL_OPEN, CLOSED_ELSEWHERE, MISSING] {
        assert!(!line.contains(state), "no claim about the run: {line}");
    }
    audit.execute_batch("ROLLBACK").expect("the lock ends");
    assert_eq!(
        the_stored_run(&audit, &run_id),
        before,
        "nothing was written"
    );
}

/// A comment whose label the board cannot check, because its entry-label declarations do not
/// read, names that read: the label is checked on its own path, apart from the board's other
/// declarations.
#[tokio::test(flavor = "multi_thread")]
async fn a_bad_entry_label_row_is_named_when_a_comment_is_labelled() {
    a_failed_read_is_named(
        Unreadable::Row("board_entry_labels"),
        "hylla_card_comment",
        json!({"card_key": CARD, "author": ASKER, "body": "b", "label": "finding"}),
        READING_ENTRY_LABELS,
    )
    .await;
}

/// A bad `board.aliases` row fails the board read with words that name the board's names and
/// aliases, never its columns. The tool list reads no aliases, so it still answers.
#[tokio::test(flavor = "multi_thread")]
async fn a_bad_aliases_row_is_named_as_the_read_that_failed() {
    let fixture = Fixture::new();
    let mut serve = Serve::spawn(&fixture.data_dir, false);
    serve.initialize();
    fixture
        .settings()
        .await
        .setting_set(hylla_settings::BOARD_ALIASES_KEY, &json!({"aliases": 42}))
        .await
        .expect("a malformed declaration");

    let id = serve.next_id;
    serve.next_id += 1;
    serve.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/list"}));
    let listed = serve.recv();
    assert_eq!(listed["id"], json!(id), "{listed}");
    assert!(listed["result"]["tools"].is_array(), "{listed}");

    let got = serve.call("hylla_board_get", json!({}));
    let message = the_read_named(&got, "hylla_board_get", READING_NAMES);
    assert!(!message.contains("column"), "{message}");
    assert_eq!(message.matches("board.aliases").count(), 1, "{message}");
    serve.finish();
}

/// What each `settings.db` read a board tool makes is called when it fails.
const READING_NAMES: &str = "reading the board's session names and aliases";
const READING_RECIPIENTS: &str = "reading the board's default recipients";
const READING_COLUMNS: &str = "reading the board's columns";
const READING_CARD_KINDS: &str = "reading the board's card kinds";
const READING_ENTRY_LABELS: &str = "reading the board's entry labels";
const READING_COLOURS: &str = "reading the board's colours";
const READING_ARCHIVED_LANE: &str = "reading whether the board shows its archived cards";
const READING_ATTACHMENT_LIMITS: &str = "reading the attachment size limit";
const READING_OPEN_PROJECT: &str = "reading the project the desktop has open";
const FINDING_MENTION: &str = "finding the id a mention names";
const USING_DECLARATIONS: &str = "using the board's declarations";
const READS: [&str; 11] = [
    READING_NAMES,
    READING_RECIPIENTS,
    READING_COLUMNS,
    READING_CARD_KINDS,
    READING_ENTRY_LABELS,
    READING_COLOURS,
    READING_ARCHIVED_LANE,
    READING_ATTACHMENT_LIMITS,
    READING_OPEN_PROJECT,
    FINDING_MENTION,
    USING_DECLARATIONS,
];

/// `got`'s failure message, which must name `what` as the read `tool` failed, once, and no other
/// read.
fn the_read_named<'a>(got: &'a Value, tool: &str, what: &str) -> &'a str {
    let message = got["error"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("not a failure: {got}"));
    assert!(
        message.starts_with(&format!("`{tool}` failed {what}: ")),
        "{message}"
    );
    for read in READS {
        assert_eq!(
            message.matches(read).count(),
            usize::from(read == what),
            "only {what:?}, once: {message}"
        );
    }
    message
}

/// How a test makes one `settings.db` read fail, as any other writer of the file could.
enum Unreadable {
    /// A declaration row no reader accepts.
    Setting(&'static str, Value),
    /// A row of one of the board's own tables whose position is not a number.
    Row(&'static str),
}

/// A board tool whose one `settings.db` read is made to fail names that read, once, and no other.
/// The session, its card and a small file to attach are in place first, so every earlier read
/// of the call succeeds; a `paths` argument is set to that file.
async fn a_failed_read_is_named(unreadable: Unreadable, tool: &str, arguments: Value, what: &str) {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    // Beside the data folder, never in it: Hylla attaches nothing from its own data folder.
    let file = fixture.data_dir.with_file_name("note.txt");
    std::fs::write(&file, "a note").expect("a file to attach");
    let mut arguments = arguments;
    if arguments.get("paths").is_some() {
        arguments["paths"] = json!([file.to_str().expect("utf8")]);
    }
    let mut serve = Serve::spawn(&fixture.data_dir, false);
    serve.initialize();
    match unreadable {
        Unreadable::Setting(key, value) => fixture
            .settings()
            .await
            .setting_set(key, &value)
            .await
            .expect("a malformed declaration"),
        Unreadable::Row(table) => {
            rusqlite::Connection::open(fixture.data_dir.join("settings.db"))
                .expect("settings.db")
                .execute(
                    &format!(
                        "INSERT INTO {table} (name, position) VALUES ('unreadable', 'not a number')"
                    ),
                    [],
                )
                .expect("a malformed row");
        }
    }

    let got = serve.call(tool, arguments);
    the_read_named(&got, tool, what);
    serve.finish();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_recipients_row_is_named_when_a_comment_is_addressed() {
    a_failed_read_is_named(
        Unreadable::Setting("board.recipients", json!({"default": 42})),
        "hylla_card_comment",
        json!({"card_key": CARD, "author": ASKER, "body": "b", "to": ["planner"]}),
        READING_RECIPIENTS,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_column_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Row("workflow_board_columns"),
        "hylla_board_columns",
        json!({}),
        READING_COLUMNS,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_card_kind_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Row("board_card_kinds"),
        "hylla_board_columns",
        json!({}),
        READING_CARD_KINDS,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_entry_label_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Row("board_entry_labels"),
        "hylla_board_columns",
        json!({}),
        READING_ENTRY_LABELS,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_colour_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Row("board_colours"),
        "hylla_board_columns",
        json!({}),
        READING_COLOURS,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_archived_lane_row_is_named_by_the_declarations_read() {
    a_failed_read_is_named(
        Unreadable::Setting("board.archived_lane", json!({"shown": 42})),
        "hylla_board_columns",
        json!({}),
        READING_ARCHIVED_LANE,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_attachment_limit_row_is_named_when_a_file_is_attached() {
    a_failed_read_is_named(
        Unreadable::Setting("board.attachment_limits", json!({"max_bytes": 0})),
        "hylla_card_attach",
        json!({"card_key": CARD, "author": ASKER, "paths": []}),
        READING_ATTACHMENT_LIMITS,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_open_project_row_is_named_when_a_file_is_attached() {
    a_failed_read_is_named(
        Unreadable::Setting("board.open_project", json!({"project": 42})),
        "hylla_card_attach",
        json!({"card_key": CARD, "author": ASKER, "paths": []}),
        READING_OPEN_PROJECT,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_recipients_row_is_named_when_a_mention_needs_an_id() {
    a_failed_read_is_named(
        Unreadable::Setting("board.recipients", json!({"default": 42})),
        "hylla_card_comment",
        json!({
            "card_key": CARD, "author": ASKER, "body": "see [them](./ref/p)",
            "links": [{"key": "p", "target": {"kind": "person", "name": "nobody-yet"}}],
        }),
        FINDING_MENTION,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_bad_card_kind_row_is_named_when_a_card_is_styled() {
    a_failed_read_is_named(
        Unreadable::Row("board_card_kinds"),
        "hylla_card_style",
        json!({"card_key": CARD, "author": ASKER, "kind": "bug"}),
        USING_DECLARATIONS,
    )
    .await;
}

/// No flag: the cadence row alone declares nothing and sends nothing within
/// forty intervals of a comment the on-test sees within one or two.
#[tokio::test(flavor = "multi_thread")]
async fn with_the_channel_off_nothing_is_declared_or_sent() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;

    let mut serve = Serve::spawn(&fixture.data_dir, false);
    let init = serve.initialize();
    assert!(init["capabilities"].get("experimental").is_none(), "{init}");
    assert!(init.get("instructions").is_none(), "{init}");

    fixture.comment(CARD, "c-said", "hello", &[ASKER]).await;
    tokio::time::sleep(Duration::from_millis(40 * INTERVAL_MS)).await;
    serve.send(&json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "hylla_board_get", "arguments": {}},
    }));
    let mut seen = Vec::new();
    loop {
        let msg = serve.recv();
        let done = msg["id"] == json!(2);
        seen.push(msg);
        if done {
            break;
        }
    }
    seen.extend(serve.finish());
    assert!(channel_events(&seen).is_empty(), "sent while off: {seen:?}");
}

/// Keeps diagnostic children owned through assertion failures as well as normal shutdown.
struct DiagnosticServe(Option<Serve>);

impl DiagnosticServe {
    fn command(binary: &Path, data_dir: &Path) -> Command {
        let mut command = settings_rows::fixture_command(binary);
        command.env("HYLLA_DATA_DIR", data_dir);
        command
    }

    fn spawn(binary: &Path, data_dir: &Path, session: Option<&str>) -> Self {
        let mut command = Self::command(binary, data_dir);
        command.arg("serve");
        if let Some(session) = session {
            command.args(["--board-channel", session]);
        }
        Self(Some(Serve::spawn_command(command)))
    }

    fn serve(&mut self) -> &mut Serve {
        self.0.as_mut().expect("diagnostic child owned")
    }

    fn finish(mut self) {
        let serve = self.serve();
        drop(serve.stdin.take());
        let deadline = Instant::now() + response_ceiling();
        while serve
            .child
            .try_wait()
            .expect("poll diagnostic child")
            .is_none()
        {
            assert!(Instant::now() < deadline, "diagnostic child did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
        let rest = self.0.take().expect("diagnostic child owned").finish();
        assert!(rest.is_empty(), "unexpected diagnostic output: {rest:?}");
    }
}

impl Drop for DiagnosticServe {
    fn drop(&mut self) {
        if let Some(mut serve) = self.0.take() {
            drop(serve.stdin.take());
            // Cleanup must also run while unwinding; an exited child may reject kill.
            let _ = serve.child.kill();
            let _ = serve.child.wait();
            serve.io.join();
        }
    }
}

impl Fixture {
    /// No process environment or external database supplies this synthetic template.
    async fn diagnostic_template(root: &Path, binary: &Path) -> Self {
        let mut dir = tempfile::Builder::new()
            .prefix("template-")
            .tempdir_in(root)
            .expect("diagnostic template root");
        dir.disable_cleanup(true);
        let data_dir = dir.path().join("state");
        std::fs::create_dir_all(&data_dir).expect("diagnostic template data");
        let fixture = Self {
            work_db: Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8"),
            data_dir,
            _dir: dir,
        };
        // Only the baseline executable may initialize the shared source schema.
        for (key, value) in [
            ("board.channel", json!({"poll_interval_ms": INTERVAL_MS})),
            (
                "board.recipients",
                json!({"default": [ASKER, "diagnostic-sink"]}),
            ),
        ] {
            let output = DiagnosticServe::command(binary, &fixture.data_dir)
                .args(["settings", "set", key, &value.to_string()])
                .output()
                .expect("baseline settings command");
            assert!(output.status.success(), "baseline settings: {output:?}");
        }
        let mut seed = DiagnosticServe::spawn(binary, &fixture.data_dir, None);
        seed.serve().initialize();
        for key in std::iter::once(CARD.to_owned()).chain((0..32).map(|n| format!("seed-{n:02}"))) {
            let made = seed.serve().call(
                "hylla_card_create",
                json!({
                    "card_id": key, "author": ASKER, "column": COLUMN,
                    "title": TITLE, "body": "Synthetic fixture card", "to": ["diagnostic-sink"],
                }),
            );
            assert!(made.get("error").is_none(), "{made}");
            assert!(
                made["result"]["structuredContent"]["card_id"].is_string(),
                "{made}"
            );
        }
        seed.finish();
        fixture
    }

    fn diagnostic_copy(&self, root: &Path, label: &str) -> Self {
        let mut dir = tempfile::Builder::new()
            .prefix(label)
            .tempdir_in(root)
            .expect("diagnostic copy root");
        dir.disable_cleanup(true);
        let data_dir = dir.path().join("state");
        std::fs::create_dir_all(&data_dir).expect("diagnostic copy data");
        for name in ["settings.db", "work.db", "audit.db", "hylla.db"] {
            let source = self.data_dir.join(name);
            assert!(source.is_file(), "template database missing: {source:?}");
            let conn = rusqlite::Connection::open_with_flags(
                &source,
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )
            .expect("open fixture template only");
            // VACUUM INTO includes committed WAL data without the optional backup feature.
            conn.execute(
                "VACUUM INTO ?1",
                [data_dir.join(name).to_str().expect("utf8")],
            )
            .expect("copy synthetic database through SQLite");
        }
        Self {
            work_db: Utf8PathBuf::from_path_buf(data_dir.join("work.db")).expect("utf8"),
            data_dir,
            _dir: dir,
        }
    }
}

/// A received and acknowledged sentinel proves each initialized watcher has actually polled.
async fn diagnostic_barrier(
    fixture: &Fixture,
    writer: &mut DiagnosticServe,
    serves: &mut [(String, DiagnosticServe)],
    phase: &str,
) {
    for (name, child) in serves {
        let made = writer.serve().call(
            "hylla_card_comment",
            json!({
                "card_key": CARD, "author": "diagnostic-writer",
                "body": format!("diagnostic barrier {phase}"), "to": [name.as_str()],
            }),
        );
        assert!(made.get("error").is_none(), "{made}");
        assert_ne!(made["result"]["isError"], json!(true), "{made}");
        let written = &made["result"]["structuredContent"];
        assert_eq!(written["card_id"], json!(CARD), "{made}");
        assert_eq!(written["kind"], WorkNodeKind::Comment.as_str(), "{made}");
        let item = written["node_id"]
            .as_str()
            .unwrap_or_else(|| panic!("no barrier node id: {made}"));
        let event = child.serve().next_event();
        assert_eq!(event["meta"]["card_id"], json!(CARD), "{event}");
        assert_eq!(event["meta"]["item_id"], json!(item), "{event}");
        diagnostic_receipt(fixture, item, name, ReceiptStage::Delivered).await;
        let ack = child.serve().ack(CARD, item);
        assert_eq!(
            ack["result"]["structuredContent"]["written"],
            json!(true),
            "{ack}"
        );
        diagnostic_receipt(fixture, item, name, ReceiptStage::Received).await;
    }
}

/// Read-only SQL keeps verification from installing the current adapter's schema.
async fn diagnostic_receipt(fixture: &Fixture, item: &str, who: &str, stage: ReceiptStage) {
    let conn = rusqlite::Connection::open_with_flags(
        fixture.work_db.as_std_path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .expect("read-only diagnostic receipts");
    let started = Instant::now();
    loop {
        let found: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM edges e JOIN nodes n ON n.node_id = e.from_id
             AND n.scope_kind = e.scope_kind AND n.artifact_id = e.artifact_id AND n.branch = e.branch
             WHERE e.to_id = ?1 AND e.relation_kind = 'receipt_of'
             AND e.version_end IS NULL AND n.version_end IS NULL
             AND json_extract(n.content, '$.receipt.to') = ?2
             AND json_extract(n.content, '$.receipt.stage') = ?3)",
            rusqlite::params![item, who, stage.as_str()], |row| row.get(0),
        ).expect("read receipt without schema initialization");
        if found {
            return;
        }
        assert!(
            started.elapsed() < response_ceiling(),
            "no {stage:?} receipt for {who} on {item}"
        );
        tokio::time::sleep(Duration::from_millis(INTERVAL_MS)).await;
    }
}

/// Compares every stored value, including UUIDs, without depending on physical SQLite pages.
fn diagnostic_rows(data_dir: &Path) -> Vec<(String, Vec<String>)> {
    let mut snapshot = Vec::new();
    for db in ["settings.db", "work.db", "audit.db", "hylla.db"] {
        let conn = rusqlite::Connection::open_with_flags(
            data_dir.join(db),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open synthetic database only");
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
            .expect("tables")
            .query_map([], |row| row.get(0))
            .expect("table rows")
            .collect::<Result<_, _>>()
            .expect("table names");
        for table in tables {
            let sql = format!("SELECT * FROM \"{}\"", table.replace('"', "\"\""));
            let mut statement = conn.prepare(&sql).expect("read stored table");
            let columns = statement.column_count();
            let mut rows: Vec<String> = statement
                .query_map([], |row| {
                    let values = (0..columns)
                        .map(|n| row.get_ref(n).map(|v| format!("{v:?}")))
                        .collect::<Result<Vec<_>, _>>()?;
                    Ok(format!("{values:?}"))
                })
                .expect("stored rows")
                .collect::<Result<_, _>>()
                .expect("stored values");
            rows.sort();
            snapshot.push((format!("{db}/{table}"), rows));
        }
    }
    snapshot
}

/// Explicit stress diagnostic, not a production workload or a statistical benchmark.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "explicit diagnostic: baseline/current real writers, copied synthetic DBs, 0/8 watchers"]
async fn diagnostic_card_and_claim_latency_with_zero_and_eight_idle_serves() {
    // A small fixed sample bounds the explicit probe's writes and retained evidence, not product work.
    const SAMPLES: usize = 24;
    const ARTIFACT: &str = "diagnostic/synthetic";
    let root = std::env::var_os("HYLLA_TEST_DIAGNOSTIC_DIR")
        .map(std::path::PathBuf::from)
        .expect("declare HYLLA_TEST_DIAGNOSTIC_DIR for retained diagnostic evidence");
    assert!(
        root.is_absolute(),
        "diagnostic evidence root must be absolute"
    );
    std::fs::create_dir_all(&root).expect("declared diagnostic evidence root");
    let root = root.as_path();
    let baseline = root.join("hylla-baseline-0d5fa01b3");
    let current = Path::new(env!("CARGO_BIN_EXE_hylla"));
    assert!(baseline.is_file(), "baseline binary missing: {baseline:?}");
    let template = Fixture::diagnostic_template(root, &baseline).await;
    let pristine = diagnostic_rows(&template.data_dir);
    for (table, rows) in &pristine {
        eprintln!(
            "servepoll template={} table={table} rows={}",
            template.data_dir.display(),
            rows.len()
        );
    }
    eprintln!(
        "servepoll order=baseline:0,8;current:0,8 samples={SAMPLES} cadence_ms={INTERVAL_MS}; \
        binary retries=unobserved; claim/release=current implementation; fixed order, no statistical claim"
    );
    for (label, binary) in [("baseline", baseline.as_path()), ("current", current)] {
        for idle in [0, 8] {
            let fixture = template.diagnostic_copy(root, &format!("{label}-{idle}-"));
            assert_eq!(
                diagnostic_rows(&fixture.data_dir),
                pristine,
                "pristine logical rows and IDs"
            );
            eprintln!(
                "servepoll binary={label} path={} idle={idle} data={} pristine_rows_equal=true",
                binary.display(),
                fixture.data_dir.display()
            );
            let mut writer = DiagnosticServe::spawn(binary, &fixture.data_dir, None);
            writer.serve().initialize();
            let mut serves = Vec::new();
            for n in 0..idle {
                let name = format!("diagnostic-idle-{n}");
                serves.push((
                    name.clone(),
                    DiagnosticServe::spawn(binary, &fixture.data_dir, Some(&name)),
                ));
                let init = serves.last_mut().expect("child").1.serve().initialize();
                assert_eq!(
                    init["capabilities"]["experimental"]["claude/channel"],
                    json!({})
                );
            }
            diagnostic_barrier(&fixture, &mut writer, &mut serves, "ready").await;
            let mut pace = tokio::time::interval(Duration::from_millis(INTERVAL_MS));
            pace.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            for sample in 0..SAMPLES {
                pace.tick().await;
                let key = format!("measured-{sample:02}");
                let started = Instant::now();
                let made = writer.serve().call("hylla_card_create", json!({
                    "card_id": key, "author": "diagnostic-writer", "column": COLUMN,
                    "title": "Synthetic measured card", "body": "Fixture-owned diagnostic write",
                    "to": ["diagnostic-sink"],
                }));
                let card_us = started.elapsed().as_micros();
                assert!(made.get("error").is_none(), "{made}");
                assert_ne!(made["result"]["isError"], json!(true), "{made}");
                let written = &made["result"]["structuredContent"];
                assert_eq!(written["card_id"], json!(key), "{made}");
                assert_eq!(written["key"], json!(key), "{made}");
                assert_eq!(written["kind"], WorkNodeKind::Card.as_str(), "{made}");
                // The card key names the user-facing card; SQL stores the canonical node id.
                let id = written["node_id"]
                    .as_str()
                    .unwrap_or_else(|| panic!("no card node id: {made}"));
                let conn = rusqlite::Connection::open_with_flags(
                    fixture.work_db.as_std_path(),
                    rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
                )
                .expect("read-only measured card verification");
                let (kind, content): (String, String) = conn.query_row(
                    "SELECT kind, content FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
                    [id], |row| Ok((row.get(0)?, row.get(1)?)),
                ).expect("measured card persisted");
                let row: Value = serde_json::from_str(&content).expect("stored payload");
                assert_eq!(kind, WorkNodeKind::Card.as_str());
                assert_eq!(row["body"], "Fixture-owned diagnostic write");
                assert_eq!(row["title"], "Synthetic measured card");
                assert_eq!(row["author"], "diagnostic-writer");
                assert_eq!(row["to"], json!(["diagnostic-sink"]));
                eprintln!(
                    "servepoll binary={label} idle={idle} sample={sample:02} card_key={key} node_id={id} \
                    binary_card_us={card_us} binary_retries=unobserved"
                );
            }
            diagnostic_barrier(&fixture, &mut writer, &mut serves, "finished").await;
            for (_, child) in serves {
                child.finish();
            }
            writer.finish();
            for (table, rows) in diagnostic_rows(&fixture.data_dir) {
                eprintln!(
                    "servepoll final binary={label} idle={idle} table={table} rows={}",
                    rows.len()
                );
            }
        }
    }
    // Every binary-write condition is closed before current adapters open independent copies.
    for (label, binary) in [("baseline", baseline.as_path()), ("current", current)] {
        for idle in [0, 8] {
            let fixture =
                template.diagnostic_copy(root, &format!("current-observer-{label}-{idle}-"));
            assert_eq!(
                diagnostic_rows(&fixture.data_dir),
                pristine,
                "observer source rows"
            );
            let settings = fixture.settings().await;
            let work = fixture.work().await;
            let mut writer = DiagnosticServe::spawn(binary, &fixture.data_dir, None);
            writer.serve().initialize();
            let mut serves = Vec::new();
            for n in 0..idle {
                let name = format!("diagnostic-idle-{n}");
                let mut child = DiagnosticServe::spawn(binary, &fixture.data_dir, Some(&name));
                let init = child.serve().initialize();
                assert_eq!(
                    init["capabilities"]["experimental"]["claude/channel"],
                    json!({})
                );
                serves.push((name, child));
            }
            diagnostic_barrier(&fixture, &mut writer, &mut serves, "ready").await;
            eprintln!(
                "servepoll current_observer data={} watcher_binary={label} path={} idle={idle}; \
                schema=current, not a baseline binary-write measurement",
                fixture.data_dir.display(),
                binary.display()
            );
            let caller = hylla_settings::ClaimCaller::new("diagnostic-writer").expect("caller");
            let lease = std::num::NonZeroU64::new(60_000).expect("lease");
            let mut pace = tokio::time::interval(Duration::from_millis(INTERVAL_MS));
            pace.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            for sample in 0..SAMPLES {
                pace.tick().await;
                // These counters observe only these handles, never either binary process.
                let work_before = work
                    .lock_retry_snapshot()
                    .expect("file-backed work observer");
                let settings_before = settings.lock_retry_snapshot();
                let started = Instant::now();
                let inprocess = card_create(
                    &work,
                    &settings,
                    &author("diagnostic-writer"),
                    CardCreateRequest {
                        key: format!("inprocess-{sample:02}"),
                        title: "Separate current counter sample".to_owned(),
                        body: "Not a binary write measurement".to_owned(),
                        column: COLUMN.to_owned(),
                        to: Some(names(&["diagnostic-sink"])),
                        attachments: Vec::new(),
                        links: Vec::new(),
                    },
                )
                .await;
                let inprocess_us = started.elapsed().as_micros();
                let work_after = work
                    .lock_retry_snapshot()
                    .expect("file-backed work observer");
                let settings_after = settings.lock_retry_snapshot();
                let inprocess = inprocess.expect("current in-process card sample");
                let stored = work
                    .node(&hylla_fe_api::parse_node_id(&inprocess.card_id).expect("id"))
                    .await
                    .expect("counter sample persisted");
                assert_eq!(stored.body, "Not a binary write measurement");
                eprintln!(
                    "servepoll current_inprocess idle={idle} watcher_binary={label} sample={sample:02} \
                    card_us={inprocess_us} work_before={work_before:?} work_after={work_after:?} \
                    settings_before={settings_before:?} settings_after={settings_after:?}"
                );

                let members = vec![format!("synthetic-node-{sample:02}")];
                let now = i64::try_from(sample).expect("sample time");
                let claim_counters_before = settings.lock_retry_snapshot();
                let started = Instant::now();
                let claimed = settings
                    .enrichment_claim_unit(ARTIFACT, "main", &caller, &members, now, lease)
                    .await;
                let claim_us = started.elapsed().as_micros();
                let claim_counters_after = settings.lock_retry_snapshot();
                assert_eq!(claimed.expect("claim write"), Some(now + 60_000));
                let held = settings
                    .enrichment_claim_holder(ARTIFACT, "main", &members[0], now)
                    .await
                    .expect("read claimed row")
                    .expect("claim persisted");
                assert_eq!(held.node_id, members[0]);
                assert_eq!(held.caller, caller.as_str());
                assert_eq!(held.expires_at_ms, now + 60_000);
                let release_counters_before = settings.lock_retry_snapshot();
                let started = Instant::now();
                let released = settings
                    .enrichment_claim_release(ARTIFACT, "main", &members[0], Some(&caller))
                    .await;
                let release_us = started.elapsed().as_micros();
                let release_counters_after = settings.lock_retry_snapshot();
                assert!(released.expect("release deleted a row"));
                eprintln!(
                    "servepoll current_claim watcher_binary={label} idle={idle} sample={sample:02} \
                    claim_us={claim_us} before={claim_counters_before:?} after={claim_counters_after:?}"
                );
                eprintln!(
                    "servepoll current_release watcher_binary={label} idle={idle} sample={sample:02} \
                    release_us={release_us} before={release_counters_before:?} after={release_counters_after:?}"
                );
                assert!(
                    settings
                        .enrichment_claim_holder(ARTIFACT, "main", &members[0], now)
                        .await
                        .expect("read released claim")
                        .is_none()
                );
            }
            diagnostic_barrier(&fixture, &mut writer, &mut serves, "finished").await;
            for (_, child) in serves {
                child.finish();
            }
            writer.finish();
            drop(work);
            drop(settings);
            for (table, rows) in diagnostic_rows(&fixture.data_dir) {
                eprintln!(
                    "servepoll final current_observer watcher_binary={label} idle={idle} table={table} rows={}",
                    rows.len()
                );
            }
        }
    }
}

const LIST_CHANGED: &str = "notifications/tools/list_changed";

impl Serve {
    /// The tools the serve lists now, as `(name, description)`.
    fn tools(&mut self) -> Vec<(String, String)> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/list"}));
        let msg = self.recv();
        assert_eq!(msg["id"], json!(id), "{msg}");
        msg["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("no tools: {msg}"))
            .iter()
            .map(|t| {
                (
                    t["name"].as_str().expect("name").to_owned(),
                    t["description"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect()
    }

    fn described(&mut self, tool: &str) -> String {
        self.tools()
            .into_iter()
            .find(|(name, _)| name == tool)
            .unwrap_or_else(|| panic!("{tool} is not listed"))
            .1
    }
}

/// A change the person makes to the columns is not sent as a message
/// (DL-574 item 5): the session is told its tool list changed, and the tools
/// that take a column name the columns as they are now. A sentinel comment
/// after it arrives next, so the change was said once.
#[tokio::test(flavor = "multi_thread")]
async fn a_change_the_person_makes_to_the_columns_refreshes_the_tool_list() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;

    let mut serve = Serve::spawn(&fixture.data_dir, true);
    let init = serve.initialize();
    assert_eq!(
        init["capabilities"]["tools"]["listChanged"],
        json!(true),
        "{init}"
    );
    let before = serve.described("hylla_card_move");
    assert!(before.contains(COLUMN), "{before}");
    assert!(!before.contains("(review)"), "{before}");

    let settings = fixture.settings().await;
    hylla_work::Board::new(&work, &settings)
        .change_column(
            &hylla_work::ColumnChange::Add {
                name: "review".to_owned(),
                label: Some("Ready for review".to_owned()),
            },
            &author(PERSON),
        )
        .await
        .expect("the person adds a column");
    let told = serve.recv();
    assert_eq!(told["method"], json!(LIST_CHANGED), "{told}");
    for tool in ["hylla_card_move", "hylla_card_create", "hylla_board_get"] {
        let now = serve.described(tool);
        assert!(now.contains("Ready for review (review)"), "{tool}: {now}");
    }

    let sentinel = fixture.comment(CARD, "z-sentinel", "done", &[ASKER]).await;
    assert_comment_event(&serve.next_event(), &sentinel, "done");
    let rest = serve.finish();
    assert!(
        rest.iter().all(|m| m["method"] != json!(LIST_CHANGED)),
        "the change was said more than once: {rest:?}"
    );

    let mut off = Serve::spawn(&fixture.data_dir, false);
    let init = off.initialize();
    assert!(
        init["capabilities"]["tools"].get("listChanged").is_none(),
        "a serve that watches nothing promises no change: {init}"
    );
    off.finish();
}

/// `hylla serve <args>` against `data_dir` with stdin closed: it must refuse
/// before serving a byte. Returns stderr.
fn refused_serve(data_dir: &Path, args: &[&str]) -> String {
    refused_serve_with(settings_rows::hylla(data_dir), args)
}

fn refused_serve_with(mut command: Command, args: &[&str]) -> String {
    let output = command
        .arg("serve")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run hylla serve");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(!output.status.success(), "{args:?} must refuse: {stderr}");
    assert!(output.stdout.is_empty(), "served bytes before refusing");
    stderr
}

/// A serve that never starts takes no name: one whose client is gone before
/// the handshake leaves no identity behind, so the name is never offered as
/// someone to send to. One that does start takes it.
#[tokio::test(flavor = "multi_thread")]
async fn a_serve_that_never_starts_records_no_board_name() {
    let fixture = Fixture::new();
    let stderr = refused_serve(&fixture.data_dir, &["--board-channel", "planner"]);
    assert!(stderr.contains("could not start a session"), "{stderr}");
    let bound: Vec<String> = fixture
        .settings()
        .await
        .board_identities()
        .await
        .expect("identities")
        .into_iter()
        .map(|i| i.name)
        .collect();
    assert!(
        bound.is_empty(),
        "a serve that never started took {bound:?}"
    );

    let mut serve = Serve::spawn_as(&fixture.data_dir, "planner");
    serve.initialize();
    serve.finish();
    let bound: Vec<String> = fixture
        .settings()
        .await
        .board_identities()
        .await
        .expect("identities")
        .into_iter()
        .map(|i| i.name)
        .collect();
    assert_eq!(bound, ["planner"]);
}

/// What a session writes through the real serve stores the id its name was
/// bound with, as does the receipt it records, and the person's comment
/// through the desktop's write core stores the person's own id (DL-438
/// item 5). Read straight from the rows, through a handle that looks up
/// nothing.
#[tokio::test(flavor = "multi_thread")]
async fn what_a_session_and_the_person_write_stores_each_writers_id() {
    let fixture = Fixture::new();
    let work = fixture.work().await;
    card(&work, CARD).await;
    let mut serve = Serve::spawn(&fixture.data_dir, true);
    serve.initialize();
    let orch = fixture
        .settings()
        .await
        .board_identity(ASKER)
        .await
        .expect("read")
        .expect("bound at start")
        .uuid;

    let written = serve.call(
        "hylla_card_comment",
        json!({"card_key": CARD, "author": ASKER, "body": "on it", "to": [PERSON]}),
    );
    let said = written["result"]["structuredContent"]["node_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no node id: {written}"))
        .to_owned();
    let row = work
        .node(&hylla_fe_api::parse_node_id(&said).expect("id"))
        .await
        .expect("the comment");
    assert_eq!(row.author.as_str(), ASKER);
    assert_eq!(row.author.id(), Some(orch.as_str()), "{row:?}");

    let from_person = fixture.comment(CARD, "c-person", "thanks", &[ASKER]).await;
    let mark = work
        .high_water()
        .await
        .expect("mark after the person's comment");
    serve.next_event();
    await_receipt(&work, &from_person, ReceiptStage::Delivered).await;
    let person = work
        .node(&hylla_fe_api::parse_node_id(&from_person).expect("id"))
        .await
        .expect("the person's comment")
        .author;
    let person_id = person.id().expect("the person's id");
    assert_ne!(person_id, orch);
    let receipt = &work
        .receipts_of(std::slice::from_ref(
            &hylla_fe_api::parse_node_id(&from_person).expect("id"),
        ))
        .await
        .expect("receipts")
        .into_values()
        .next()
        .expect("one item")[0];
    let scope = hylla_model::Scope::Artifact(
        hylla_model::ArtifactRef::new("hylla.work", "main").expect("work scope"),
    );
    let metadata = work
        .storage()
        .work_current_metadata(&scope)
        .await
        .expect("persisted current receipt metadata");
    let item_id = hylla_fe_api::parse_node_id(&from_person).expect("item id");
    let matching = metadata
        .receipts
        .iter()
        .filter(|row| {
            row.id == receipt.id
                && row.item == item_id
                && row.recipient == ASKER
                && row.stage == ReceiptStage::Delivered
        })
        .collect::<Vec<_>>();
    assert_eq!(matching.len(), 1, "{matching:?}");
    assert_eq!(matching[0].author_id.as_deref(), Some(orch.as_str()));
    assert!(matches!(
        work.node(&receipt.id).await,
        Err(hylla_work::WorkError::Storage(
            hylla_storage::StorageError::NodeNotFound { .. }
        ))
    ));
    assert_eq!(
        work.high_water()
            .await
            .expect("receipt leaves the graph pin unchanged"),
        mark
    );
    serve.finish();
}

/// One live session per name (DL-438 item 5): a second `hylla serve` on a
/// name that is connected is refused at start, naming the live one, whether
/// it asks by the name or by an older name of it, and serves nothing. A
/// different name still starts beside it, and the name is free again once
/// the first session ends.
#[tokio::test(flavor = "multi_thread")]
async fn a_second_serve_on_a_connected_name_is_refused_naming_the_live_one() {
    let fixture = Fixture::new();
    let mut live = Serve::spawn_as(&fixture.data_dir, ASKER);
    live.initialize();
    let pid = live.child.id().to_string();

    for asked in [ASKER, "hylla-main"] {
        let stderr = refused_serve(&fixture.data_dir, &["--board-channel", asked]);
        assert!(
            stderr.contains(&format!("--board-channel {ASKER} is already connected")),
            "{asked}: {stderr}"
        );
        assert!(stderr.contains(&format!("pid {pid}")), "{asked}: {stderr}");
        assert!(
            stderr.contains("Close that session first"),
            "{asked}: {stderr}"
        );
    }

    let mut other = Serve::spawn_as(&fixture.data_dir, "planner");
    other.initialize();
    other.finish();
    live.finish();

    let mut next = Serve::spawn_as(&fixture.data_dir, ASKER);
    next.initialize();
    next.finish();
}

#[test]
fn the_flag_without_a_cadence_row_names_the_command() {
    let dir = tempfile::tempdir().expect("tempdir");
    let stderr = refused_serve(dir.path(), &["--board-channel", ASKER]);
    assert!(
        stderr.contains("hylla settings set board.channel"),
        "{stderr}"
    );
}

#[test]
fn a_flag_contradicting_the_card_pin_refuses() {
    let fixture = Fixture::new();
    let stderr = refused_serve(
        &fixture.data_dir,
        &[
            "--board-channel",
            "builder",
            "--card-id",
            "x",
            "--agent-id",
            "other",
        ],
    );
    assert!(stderr.contains("contradicts"), "{stderr}");
}

/// An old board file is never read: serve refuses the flag itself, naming where settings live,
/// so a retired key inside it can neither take effect nor be silently dropped.
#[test]
fn a_settings_file_is_refused_unread_naming_settings_db() {
    let fixture = Fixture::new();
    let file = fixture.data_dir.join("old-board.toml");
    std::fs::write(
        &file,
        "[board.channel]\npoll_interval_ms = 2000\nenabled = true\n",
    )
    .expect("write the old file");
    let stderr = refused_serve(
        &fixture.data_dir,
        &["--config", file.to_str().expect("utf8")],
    );
    assert!(stderr.contains("settings.db"), "{stderr}");
    assert!(stderr.contains("HYLLA_DATA_DIR"), "{stderr}");
    assert!(
        !stderr.contains("--board-channel <author>"),
        "the file was read: {stderr}"
    );
}

#[test]
fn a_retired_key_in_env_refuses_naming_the_variable() {
    for (var, value) in [
        ("HYLLA_BOARD__CHANNEL__ENABLED", "true"),
        ("HYLLA_BOARD__CHANNEL__AUTHOR", "orchestrator"),
    ] {
        let fixture = Fixture::new();
        let mut command = settings_rows::hylla(&fixture.data_dir);
        command.env(var, value);
        let stderr = refused_serve_with(command, &["--board-channel", ASKER]);
        assert!(
            stderr.contains("--board-channel <author>"),
            "{var}: {stderr}"
        );
        assert!(stderr.contains(var), "{var}: {stderr}");
    }
}

#[test]
fn a_padded_author_refuses() {
    let fixture = Fixture::new();
    let stderr = refused_serve(&fixture.data_dir, &["--board-channel", "  a"]);
    assert!(stderr.contains("non-blank and unpadded"), "{stderr}");
}
