#![cfg(feature = "work-board")]

use std::num::NonZeroU32;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use futures::FutureExt;
use hylla_config::Cascade;
use hylla_fe_api::board_sync::kanban_board_since;
use hylla_fe_api::dto::KanbanBoardSinceRequest;
use hylla_fe_api::work_board::{kanban_board_mark, kanban_card_now};
use hylla_settings::{BoardSearchSettings, SettingsDb};
use hylla_work::{
    Author, BoardWriteEmbedFailure, BoardWriteEmbedding, DeclaredColumns, NewCard, NewQuestion,
    NewWorkNode, WorkEdgeKind, WorkError, WorkGraph, WorkLimits, WorkNode, WorkNodeKind,
};
use serde_json::{Value, json};

struct World {
    _dir: tempfile::TempDir,
    work: WorkGraph,
    settings: SettingsDb,
    cascade: Cascade,
}

impl World {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("owned measurement directory");
        let settings_path =
            Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("settings path");
        let work_path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("work path");
        let settings = SettingsDb::open(&settings_path)
            .await
            .expect("file settings");
        settings
            .vocab_column_declare("running", 1000)
            .await
            .expect("column");
        let mut cascade = Cascade::new();
        hylla_config::push_shipped_defaults(&mut cascade).expect("shipped definitions");
        let work = WorkGraph::open_at(&work_path, &cascade)
            .await
            .expect("file work graph");
        Self {
            _dir: dir,
            work,
            settings,
            cascade,
        }
    }

    async fn attach_stopped(&mut self) {
        self.work = self
            .work
            .clone()
            .with_board_write_embeddings(self.settings.clone(), self.cascade.clone())
            .expect("write embedding runtime");
        // Keep provider work out of a sequential status-read measurement.
        self.work
            .stop_board_write_embeddings()
            .await
            .expect("stop owned worker");
    }

    async fn declaration(&self, enabled: bool, valid: bool) {
        self.settings
            .board_search_set(&BoardSearchSettings {
                embeddings: enabled,
                embedding_model: Some("embed_measurement".to_owned()),
                similarity_threshold: Some(0.3),
                keyword_weight: 1.0,
                vector_weight: 1.0,
                search_deadline_ms: Some(5000),
            })
            .await
            .expect("persist board declaration");
        if valid {
            self.settings
                .setting_set(
                    "models.embed_measurement",
                    &json!({
                        "model": "measurement/fixture", "embedding_dim": 16,
                        "max_input_tokens": 8192, "tokenizer": "cl100k_base",
                        "max_batch_tokens": 100000
                    }),
                )
                .await
                .expect("persist model declaration");
            // The worker is stopped; this route is declaration data, not a provider probe.
            self.settings
                .setting_set(
                    "providers.measurement",
                    &json!({
                        "base_url": "http://127.0.0.1:9/v1", "auth_mode": "none",
                        "timeout_ms": 100, "connect_timeout_ms": 100
                    }),
                )
                .await
                .expect("persist provider declaration");
            let current = self
                .settings
                .current_cascade(&self.cascade)
                .await
                .expect("stored cascade");
            hylla_config::resolve_board_embedding_identity(&current, "embed_measurement")
                .expect("accepted stored declaration control");
        } else {
            self.settings
                .setting_delete("models.embed_measurement")
                .await
                .expect("remove model");
        }
    }

    async fn card(&self, key: &str) -> WorkNode {
        self.work
            .create_card(
                NewCard {
                    key: key.to_owned(),
                    author: author(),
                    title: "Measurement card".to_owned(),
                    column: "running".to_owned(),
                    body: "A real persisted card.".to_owned(),
                    to: vec![],
                },
                &DeclaredColumns::new(["running"]).expect("columns"),
            )
            .await
            .expect("committed card")
    }
}

fn author() -> Author {
    Author::new("measurement").expect("author")
}

fn outcome_key(node: &WorkNode) -> String {
    format!("board.write_embedding.{}", node.uuid)
}

async fn value(settings: &SettingsDb, key: &str) -> Value {
    settings
        .setting_get(key)
        .await
        .expect("stored setting")
        .map_or(Value::Null, |row| row.value)
}

async fn state(w: &World, nodes: &[&WorkNode]) -> Value {
    let mut outcomes = serde_json::Map::new();
    for node in nodes {
        outcomes.insert(
            node.uuid.to_string(),
            value(&w.settings, &outcome_key(node)).await,
        );
    }
    json!({
        "revision": value(&w.settings, "board.write_embedding_revision").await,
        "outcomes": outcomes,
        "work_high_water": w.work.high_water().await.expect("work high water").value(),
    })
}

async fn measure_status(
    w: &World,
    node: &WorkNode,
    case: &str,
) -> (Result<Option<BoardWriteEmbedding>, WorkError>, Value, Value) {
    let before = state(w, &[node]).await;
    let started = Instant::now();
    let result = w.work.board_write_embedding(node).await;
    let elapsed = started.elapsed().as_nanos();
    let after = state(w, &[node]).await;
    println!(
        "{}",
        json!({
            "measurement": "board_write_embedding", "case": case,
            "elapsed_ns": elapsed.to_string(), "result": format!("{result:?}"),
            "before": before, "after": after,
            "actual_transaction_counts": null,
            "count_omission": "No all-write transaction counter was established; snapshots are not transaction counts."
        })
    );
    (result, before, after)
}

#[tokio::test]
async fn measurement_step1_sequential_embedding_status() {
    let mut w = World::new().await;
    let card = w.card("status").await;
    let (result, before, after) = measure_status(&w, &card, "no_runtime").await;
    assert!(result.expect("no runtime").is_none());
    assert_eq!(before, after);

    w.attach_stopped().await;
    w.declaration(true, true).await;
    let ineligible = w
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Branch,
                key: "measurement-branch".to_owned(),
                author: author(),
                body: "work/measurement".to_owned(),
                to: vec![],
            },
            &[],
        )
        .await
        .expect("ineligible real node");
    let (result, before, after) = measure_status(&w, &ineligible, "ineligible").await;
    assert!(result.expect("ineligible status").is_none());
    assert_eq!(before, after);

    let (result, before, after) = measure_status(&w, &card, "valid_pending").await;
    let pending = result.expect("pending status").expect("pending report");
    assert_eq!(pending.node_id, card.id);
    assert_eq!(pending.version, None);
    assert_eq!(pending.failure, Some(BoardWriteEmbedFailure::Pending));
    assert_eq!(before, after);

    let version = w
        .work
        .node_version(&card.id)
        .await
        .expect("committed version")
        .window
        .version_start
        .value();
    let success = BoardWriteEmbedding {
        node_id: card.id.clone(),
        version: Some(version),
        failure: None,
    };
    w.settings
        .setting_set(
            &outcome_key(&card),
            &serde_json::to_value(&success).expect("success JSON"),
        )
        .await
        .expect("saved success fixture");
    let (result, before, after) = measure_status(&w, &card, "saved_success").await;
    assert_eq!(result.expect("saved status"), Some(success));
    assert_eq!(before, after);

    w.settings
        .setting_set(
            &outcome_key(&card),
            &json!({"failure": {"kind": "not_a_kind"}}),
        )
        .await
        .expect("malformed saved outcome fixture");
    let (result, before, after) = measure_status(&w, &card, "malformed_saved_outcome").await;
    assert!(matches!(result, Err(WorkError::Corrupt { id, .. }) if id == card.id));
    assert_eq!(before, after);

    w.settings
        .setting_delete(&outcome_key(&card))
        .await
        .expect("missing outcome fixture");
    w.declaration(true, false).await;
    let (result, before, first) =
        measure_status(&w, &card, "missing_outcome_bad_declaration").await;
    let failure = result
        .expect("declaration report")
        .expect("persisted report");
    assert_eq!(failure.node_id, card.id);
    assert_eq!(failure.version, Some(version));
    assert!(
        matches!(&failure.failure, Some(BoardWriteEmbedFailure::Declaration { reason }) if !reason.is_empty())
    );
    assert!(before["outcomes"][card.uuid.to_string()].is_null());
    assert_ne!(before["revision"], first["revision"]);
    assert!(first["revision"].is_string());
    assert_eq!(
        first["outcomes"][card.uuid.to_string()],
        serde_json::to_value(&failure).expect("failure JSON")
    );
    assert_eq!(before["work_high_water"], first["work_high_water"]);

    let (result, before, after) = measure_status(&w, &card, "persisted_failure_unchanged").await;
    assert_eq!(result.expect("cached failure"), Some(failure));
    assert_eq!(before, first);
    assert_eq!(before, after);

    w.declaration(true, true).await;
    let (result, _, repaired) = measure_status(&w, &card, "persisted_failure_repaired").await;
    let pending = result
        .expect("repaired status")
        .expect("uncovered pending report");
    assert_eq!(pending.node_id, card.id);
    assert_eq!(pending.failure, Some(BoardWriteEmbedFailure::Pending));
    let saved = &repaired["outcomes"][card.uuid.to_string()];
    assert!(
        saved.is_null() || saved == &serde_json::to_value(&pending).expect("pending JSON"),
        "repair must not retain the saved declaration failure"
    );
    let (repeat, before, after) = measure_status(&w, &card, "repaired_repeat").await;
    assert_eq!(repeat.expect("repeat repaired status"), Some(pending));
    assert_eq!(before, repaired);
    assert_eq!(after, repaired);
}

#[tokio::test]
async fn acceptance_step1_saved_declaration_failure_disabled() {
    let mut w = World::new().await;
    let card = w.card("disabled-status").await;
    w.attach_stopped().await;
    w.declaration(true, false).await;
    let failure = w
        .work
        .board_write_embedding(&card)
        .await
        .expect("declaration status")
        .expect("declaration failure");
    assert!(matches!(
        failure.failure,
        Some(BoardWriteEmbedFailure::Declaration { .. })
    ));
    w.declaration(false, true).await;
    let (result, _, disabled) = measure_status(&w, &card, "persisted_failure_disabled").await;
    assert!(result.expect("disabled status").is_none());
    let (repeat, before, after) = measure_status(&w, &card, "disabled_repeat").await;
    assert!(repeat.expect("repeat disabled status").is_none());
    assert_eq!(before, disabled);
    assert_eq!(after, disabled);
}

#[tokio::test]
async fn acceptance_step1_malformed_saved_outcome_disabled_is_typed_error() {
    let mut w = World::new().await;
    let card = w.card("disabled-malformed").await;
    w.attach_stopped().await;
    w.declaration(false, true).await;
    w.settings
        .setting_set(
            &outcome_key(&card),
            &json!({"failure": {"kind": "not_a_kind"}}),
        )
        .await
        .expect("malformed saved outcome fixture");
    let (result, before, after) =
        measure_status(&w, &card, "malformed_saved_outcome_disabled").await;
    assert!(matches!(result, Err(WorkError::Corrupt { id, .. }) if id == card.id));
    assert_eq!(before, after);
}

struct WireProvider {
    base_url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    stop: tokio::sync::oneshot::Sender<()>,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl WireProvider {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("owned wire port");
        let base_url = format!("http://{}/v1", listener.local_addr().expect("wire address"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let app = axum::Router::new().route("/v1/embeddings", axum::routing::post(
            move |axum::Json(request): axum::Json<Value>| {
                let recorded = recorded.clone();
                async move {
                    recorded.lock().expect("wire requests").push(request.clone());
                    let texts: Vec<&str> = match &request["input"] {
                        Value::String(text) => vec![text.as_str()],
                        Value::Array(texts) => texts.iter().map(|text| text.as_str().expect("input text")).collect(),
                        other => panic!("unexpected embedding input: {other}"),
                    };
                    let data: Vec<_> = texts.iter().enumerate().map(|(index, text)| json!({
                        "object": "embedding", "index": index,
                        "embedding": hylla_test_support::fixture_server::bag_of_words_vector(text, 16),
                    })).collect();
                    axum::Json(json!({"object": "list", "data": data}))
                }
            },
        ));
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(async {
                    // A dropped owner also closes its listener.
                    let _closed = stopped.await;
                })
                .await
        });
        Self {
            base_url,
            requests,
            stop,
            task,
        }
    }

    fn calls(&self) -> usize {
        self.requests.lock().expect("wire requests").len()
    }

    async fn stop(self) {
        self.stop.send(()).expect("wire shutdown receiver");
        tokio::time::timeout(Duration::from_secs(5), self.task)
            .await
            .expect("bounded wire shutdown")
            .expect("wire join")
            .expect("wire server");
    }
}

async fn durable_hits(w: &World) -> Vec<hylla_model::NodeId> {
    let cascade = w
        .settings
        .current_cascade(&w.cascade)
        .await
        .expect("current route");
    let indexed = w
        .work
        .with_vectors(&cascade, NonZeroU32::new(16).expect("dimension"))
        .await
        .expect("real vector index");
    indexed
        .storage()
        .vector()
        .expect("real vectors")
        .top_k(&[1.0; 16], NonZeroU32::new(10).expect("k"), None)
        .await
        .expect("read durable vector rows")
        .into_iter()
        .map(|hit| hit.id)
        .collect()
}

#[tokio::test]
async fn measurement_step2_real_consumer_declaration_repair() {
    let provider = WireProvider::start().await;
    let mut w = World::new().await;
    // Explicit drains exercise the real consumer without racing its periodic scheduler.
    w.cascade.push(
        hylla_config::Layer::defaults("[board.write_embeddings]\nretry_interval_ms = 3600000\n")
            .expect("explicit drain schedule"),
    );
    let card = w.card("recovery").await;
    w.declaration(true, false).await;
    w.work = w
        .work
        .clone()
        .with_board_write_embeddings(w.settings.clone(), w.cascade.clone())
        .expect("live consumer");
    let checked = std::panic::AssertUnwindSafe(async {
        let (bad, _, failed) = measure_status(&w, &card, "uncovered_invalid_declaration").await;
        assert!(matches!(bad.expect("report").expect("failure").failure,
            Some(BoardWriteEmbedFailure::Declaration { .. })));
        assert!(w.work.prepare_board_embeddings().await.is_err());
        assert_eq!(provider.calls(), 0, "invalid declaration must not reach HTTP");

        w.declaration(true, true).await;
        w.settings.setting_set("providers.measurement", &json!({
            "base_url": provider.base_url, "auth_mode": "none",
            "timeout_ms": 5000, "connect_timeout_ms": 1000
        })).await.expect("local-only provider repair");
        assert!(!durable_hits(&w).await.contains(&card.id), "uncovered accepted control");
        let started = Instant::now();
        w.work.prepare_board_embeddings().await.expect("real repaired consumer turn");
        let elapsed = started.elapsed().as_nanos();
        let calls = provider.calls();
        assert_eq!(calls, 1, "one real local HTTP submission");
        assert!(durable_hits(&w).await.contains(&card.id), "consumer must publish a real vector");
        let (recovered, _, recovered_state) = measure_status(&w, &card, "uncovered_repaired_after_real_drain").await;
        let recovered = recovered.expect("recovered status").expect("saved success");
        assert_eq!(recovered.failure, None);
        assert_eq!(recovered.version, Some(w.work.node_version(&card.id).await.expect("version").window.version_start.value()));
        assert_ne!(failed["revision"], recovered_state["revision"]);

        // Keep genuine durable coverage, but make the public read record a declaration failure.
        w.settings.setting_delete(&outcome_key(&card)).await.expect("remove status only");
        w.declaration(true, false).await;
        let (covered_failure, _, _) = measure_status(&w, &card, "covered_invalid_declaration").await;
        let covered_failure = covered_failure.expect("covered report").expect("failure");
        assert!(matches!(covered_failure.failure, Some(BoardWriteEmbedFailure::Declaration { .. })));
        w.declaration(true, true).await;
        w.settings.setting_set("providers.measurement", &json!({
            "base_url": provider.base_url, "auth_mode": "none",
            "timeout_ms": 5000, "connect_timeout_ms": 1000
        })).await.expect("restore exact local route");
        assert!(durable_hits(&w).await.contains(&card.id), "coverage survived declaration repair");
        let before = state(&w, &[&card]).await;
        w.work.prepare_board_embeddings().await.expect("already-covered consumer turn");
        let after = state(&w, &[&card]).await;
        assert_eq!(provider.calls(), calls, "covered content is not submitted again");
        assert!(durable_hits(&w).await.contains(&card.id));
        let covered = w.work.board_write_embedding(&card).await.expect("covered status")
            .expect("covered success report");
        assert_eq!(covered, recovered, "durable coverage repairs the declaration failure");
        assert_ne!(before["revision"], after["revision"]);
        assert_eq!(after["outcomes"][card.uuid.to_string()], serde_json::to_value(&covered).expect("covered JSON"));
        assert_eq!(before["work_high_water"], after["work_high_water"]);
        w.work.prepare_board_embeddings().await.expect("repeat covered consumer turn");
        assert_eq!(provider.calls(), calls, "repeat coverage must not reach HTTP");
        assert_eq!(w.work.board_write_embedding(&card).await.expect("repeat covered status"), Some(covered.clone()));
        assert_eq!(state(&w, &[&card]).await, after, "repair must settle after one transition");
        println!("{}", json!({
            "measurement": "declaration_repair_real_consumer", "case": "uncovered_vs_covered",
            "uncovered_outcome": recovered, "covered_outcome": covered,
            "uncovered_drain_elapsed_ns": elapsed.to_string(), "provider_calls": provider.calls(),
            "wire_requests": provider.requests.lock().expect("requests").clone(),
            "covered_before": before, "covered_after": after, "actual_transaction_counts": null,
            "scope": "one sample; explicit real consumer drain, not periodic-worker liveness or model quality"
        }));
    }).catch_unwind().await;
    let stopped = w.work.stop_board_write_embeddings().await;
    provider.stop().await;
    stopped.expect("join owned real consumer");
    if let Err(panic) = checked {
        std::panic::resume_unwind(panic);
    }
}

#[tokio::test]
async fn measurement_step4_captured_node_and_current_head_attribution() {
    measure_version_attribution(true).await;
}

#[tokio::test]
async fn acceptance_step4_current_uuid_reports_current_version() {
    measure_version_attribution(false).await;
}

async fn measure_version_attribution(read_captured: bool) {
    let mut w = World::new().await;
    let captured = w.card("attribution").await;
    let captured_version = w
        .work
        .node_version(&captured.id)
        .await
        .expect("captured version")
        .window
        .version_start
        .value();
    w.attach_stopped().await;
    w.declaration(true, false).await;
    let current = hylla_work::Board::new(&w.work, &w.settings)
        .edit(
            &captured,
            &author(),
            None,
            Some("Changed through the normal board edit.".to_owned()),
            &WorkLimits::resolve(&w.cascade).expect("limits"),
        )
        .await
        .expect("normal board edit");
    let head_version = w
        .work
        .node_version(&current.id)
        .await
        .expect("HEAD version")
        .window
        .version_start
        .value();
    assert_eq!(captured.id, current.id);
    assert_ne!(captured.uuid, current.uuid);
    assert!(head_version > captured_version);
    assert!(value(&w.settings, &outcome_key(&captured)).await.is_null());
    assert!(value(&w.settings, &outcome_key(&current)).await.is_null());
    if read_captured {
        let (old_report, _, _) =
            measure_status(&w, &captured, "captured_node_after_normal_edit").await;
        let old_report = old_report
            .expect("captured report")
            .expect("declaration failure");
        assert_eq!(old_report.version, Some(captured_version));
        assert_ne!(old_report.version, Some(head_version));
        assert!(matches!(
            old_report.failure,
            Some(BoardWriteEmbedFailure::Declaration { .. })
        ));
        assert_eq!(
            value(&w.settings, &outcome_key(&captured)).await,
            serde_json::to_value(&old_report).expect("report JSON")
        );
        assert!(
            value(&w.settings, &outcome_key(&current)).await.is_null(),
            "captured UUID is the saved status key"
        );
    }
    let (head_report, _, _) = measure_status(&w, &current, "current_node_after_normal_edit").await;
    let head_report = head_report
        .expect("HEAD report")
        .expect("current declaration failure");
    assert_eq!(head_report.node_id, current.id);
    assert_eq!(head_report.version, Some(head_version));
    assert!(matches!(
        head_report.failure,
        Some(BoardWriteEmbedFailure::Declaration { .. })
    ));
    assert_eq!(
        value(&w.settings, &outcome_key(&current)).await,
        serde_json::to_value(&head_report).expect("current report JSON")
    );
    println!(
        "{}",
        json!({
            "measurement": "captured_node_version_attribution", "captured_uuid": captured.uuid,
            "head_uuid": current.uuid, "captured_version": captured_version, "head_version": head_version,
            "head_report": head_report,
            "outcome": "each UUID reports its own committed version",
            "state": state(&w, &[&captured, &current]).await, "actual_transaction_counts": null
        })
    );
}

async fn measure_projection(
    w: &World,
    nodes: &[&WorkNode],
    case: &str,
    expected_failure: &str,
) -> (Value, Value, Value) {
    let before = state(w, nodes).await;
    let started = Instant::now();
    let read = kanban_card_now(&w.work, &w.settings, nodes[0].id.as_str())
        .await
        .expect("real card projection");
    let elapsed = started.elapsed().as_nanos();
    let after = state(w, nodes).await;
    let warnings = serde_json::to_value(&read.embedding_warnings).expect("warnings JSON");
    let shown = read.free_card.expect("real free card visible");
    assert_eq!(shown.id, nodes[0].id.as_str());
    assert_eq!(shown.comments.len(), 1);
    assert_eq!(shown.questions.len(), 1);
    assert_eq!(shown.questions[0].answers.len(), 1);
    let expected: std::collections::BTreeSet<_> = nodes
        .iter()
        .filter(|_| expected_failure != "disabled")
        .map(|node| node.id.as_str())
        .collect();
    let actual: std::collections::BTreeSet<_> = read
        .embedding_warnings
        .iter()
        .map(|report| report.node_id.as_str())
        .collect();
    assert_eq!(actual, expected);
    assert_eq!(read.embedding_warnings.len(), expected.len());
    for report in &read.embedding_warnings {
        let node = nodes
            .iter()
            .find(|node| node.id.as_str() == report.node_id.as_str())
            .expect("known warning");
        if expected_failure == "declaration" {
            assert_eq!(
                report.version,
                Some(
                    w.work
                        .node_version(&node.id)
                        .await
                        .expect("version")
                        .window
                        .version_start
                        .value()
                )
            );
            assert!(
                matches!(&report.failure, Some(hylla_fe_api::dto::BoardWriteEmbedFailure::Declaration { reason }) if !reason.is_empty())
            );
            assert_eq!(
                after["outcomes"][node.uuid.to_string()],
                serde_json::to_value(report).expect("outcome JSON")
            );
        } else {
            assert!(matches!(
                &report.failure,
                Some(hylla_fe_api::dto::BoardWriteEmbedFailure::Pending)
            ));
            let saved = &after["outcomes"][node.uuid.to_string()];
            assert!(
                saved.is_null() || saved == &serde_json::to_value(report).expect("pending JSON"),
                "uncovered repair must not keep a saved declaration failure"
            );
        }
    }
    println!(
        "{}",
        json!({
            "measurement": "kanban_card_now", "case": case, "thread_items": nodes.len(),
            "elapsed_ns": elapsed.to_string(), "warnings": warnings,
            "before": before, "after": after, "actual_transaction_counts": null,
            "count_omission": "No all-write transaction counter was established; snapshots are not transaction counts."
        })
    );
    (warnings, before, after)
}

#[tokio::test]
async fn measurement_step5_real_thread_first_and_repeated_projection() {
    measure_thread_transition(true).await;
}

#[tokio::test]
async fn acceptance_step5_disabled_thread_has_no_embedding_warnings() {
    measure_thread_transition(false).await;
}

async fn measure_thread_transition(repair: bool) {
    let mut w = World::new().await;
    let card = w.card("projection").await;
    let comment = w
        .work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Comment,
                key: "projection-comment".to_owned(),
                author: author(),
                body: "A real comment.".to_owned(),
                to: vec![],
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("comment");
    let question = w
        .work
        .ask(
            &card.id,
            NewQuestion {
                key: "projection-question".to_owned(),
                author: author(),
                title: "Proceed?".to_owned(),
                body: "A real question.".to_owned(),
                refs: vec![],
                to: vec![],
                terminal: None,
            },
            &WorkLimits::resolve(&w.cascade).expect("limits"),
            &[],
        )
        .await
        .expect("question");
    let answer = w
        .work
        .answer(&question, author(), "yes")
        .await
        .expect("answer");
    w.attach_stopped().await;
    w.declaration(true, false).await;
    let nodes = [&card, &comment, &question, &answer];
    let (warnings, before, first) =
        measure_projection(&w, &nodes, "first_bad_declaration", "declaration").await;
    for node in nodes {
        assert!(before["outcomes"][node.uuid.to_string()].is_null());
        assert!(first["outcomes"][node.uuid.to_string()].is_object());
    }
    assert_ne!(before["revision"], first["revision"]);
    assert!(first["revision"].is_string());
    assert_eq!(before["work_high_water"], first["work_high_water"]);
    let (repeated, before, after) =
        measure_projection(&w, &nodes, "repeated_unchanged", "declaration").await;
    assert_eq!(repeated, warnings);
    assert_eq!(before, first);
    assert_eq!(after, first);

    w.declaration(repair, true).await;
    let expected_failure = if repair { "pending" } else { "disabled" };
    let (transitioned, _, settled) =
        measure_projection(&w, &nodes, "declaration_transition", expected_failure).await;
    assert_eq!(settled["work_high_water"], first["work_high_water"]);
    let (repeated, before, after) =
        measure_projection(&w, &nodes, "transition_repeat", expected_failure).await;
    assert_eq!(repeated, transitioned);
    assert_eq!(before, settled);
    assert_eq!(after, settled);
}

#[tokio::test]
async fn acceptance_card_thread_coverage_payload_cost_does_not_scale_with_board() {
    async fn sample(unrelated_cards: usize) -> u64 {
        let provider = WireProvider::start().await;
        let mut w = World::new().await;
        w.cascade.push(
            hylla_config::Layer::defaults(
                "[board.write_embeddings]\nretry_interval_ms = 3600000\n",
            )
            .expect("explicit drain schedule"),
        );
        let card = w.card("cost-thread").await;
        let mut covered = vec![card.clone()];
        for index in 0..3 {
            covered.push(
                w.work
                    .create(
                        NewWorkNode {
                            kind: WorkNodeKind::Comment,
                            key: format!("covered-{index}"),
                            author: author(),
                            body: format!("Published thread comment {index}."),
                            to: vec![],
                        },
                        &[(WorkEdgeKind::On, card.id.clone())],
                    )
                    .await
                    .expect("covered comment"),
            );
        }
        for index in 0..unrelated_cards {
            w.card(&format!("unrelated-{index}")).await;
        }
        w.declaration(true, true).await;
        w.settings
            .setting_set(
                "providers.measurement",
                &json!({
                    "base_url": provider.base_url, "auth_mode": "none",
                    "timeout_ms": 5000, "connect_timeout_ms": 1000
                }),
            )
            .await
            .expect("local provider");
        w.work = w
            .work
            .clone()
            .with_board_write_embeddings(w.settings.clone(), w.cascade.clone())
            .expect("real consumer");
        let checked = std::panic::AssertUnwindSafe(async {
            w.work
                .prepare_board_embeddings()
                .await
                .expect("publish all covered board nodes");
            w.work
                .stop_board_write_embeddings()
                .await
                .expect("quiesce publisher");
            assert!(
                provider.calls() > 0,
                "publication uses the real consumer and adapter"
            );
            for node in &covered {
                assert_eq!(
                    w.work
                        .board_write_embedding(node)
                        .await
                        .expect("covered status")
                        .expect("published outcome")
                        .failure,
                    None
                );
            }
            // A failed saved outcome reaches the receipt lookup; an unchanged success does not.
            let pending_outcome = |node: &WorkNode| {
                serde_json::to_value(BoardWriteEmbedding {
                    node_id: node.id.clone(),
                    version: None,
                    failure: Some(BoardWriteEmbedFailure::Pending),
                })
                .expect("pending outcome JSON")
            };
            w.settings
                .setting_set(&outcome_key(&card), &pending_outcome(&card))
                .await
                .expect("seed repairable card status");
            // This control makes a missing coverage-row observation fail, rather than report zero cost.
            let before = w.work.reader_payload_row_count().expect("SQLite observer");
            let coverage_before = w
                .work
                .reader_coverage_payload_row_count()
                .expect("SQLite coverage observer");
            w.work
                .node_version(&card.id)
                .await
                .expect("identity read control");
            let identity_rows = w.work.reader_payload_row_count().unwrap() - before;
            assert!(identity_rows > 0, "identity control hydrates a payload");
            assert_eq!(
                w.work.reader_coverage_payload_row_count().unwrap(),
                coverage_before,
                "ordinary identity hydration is not coverage work"
            );
            let before = w.work.reader_payload_row_count().unwrap();
            assert!(
                w.work
                    .board_write_embedding(&card)
                    .await
                    .expect("covered card")
                    .expect("published card")
                    .failure
                    .is_none()
            );
            assert_eq!(
                w.work.reader_payload_row_count().unwrap() - before,
                identity_rows + 1,
                "coverage must count its fingerprinted payload in addition to the identity read"
            );
            assert_eq!(
                w.work.reader_coverage_payload_row_count().unwrap() - coverage_before,
                1,
                "exact coverage counts the real fingerprint row, not the identity read"
            );
            let mut pending = Vec::new();
            for index in 0..4 {
                pending.push(
                    w.work
                        .create(
                            NewWorkNode {
                                kind: WorkNodeKind::Comment,
                                key: format!("pending-{index}"),
                                author: author(),
                                body: format!("Unpublished thread comment {index}."),
                                to: vec![],
                            },
                            &[(WorkEdgeKind::On, card.id.clone())],
                        )
                        .await
                        .expect("pending comment"),
                );
            }
            let mut costs = Vec::new();
            for _ in 0..2 {
                for node in covered.iter().chain(pending.iter()) {
                    w.settings
                        .setting_set(&outcome_key(node), &pending_outcome(node))
                        .await
                        .expect("force each thread item through the real coverage lookup");
                }
                // BoardView hydrates the board independently of per-item coverage checks.
                let before = w.work.reader_payload_row_count().unwrap();
                let coverage_before = w.work.reader_coverage_payload_row_count().unwrap();
                let read = kanban_card_now(&w.work, &w.settings, card.id.as_str())
                    .await
                    .expect("real card thread projection");
                let payload_rows = w.work.reader_payload_row_count().unwrap() - before;
                let coverage_rows =
                    w.work.reader_coverage_payload_row_count().unwrap() - coverage_before;
                println!(
                    "{}",
                    json!({
                        "measurement": "card_thread_coverage_payload_cost",
                        "unrelated_cards": unrelated_cards,
                        "projection_payload_rows": payload_rows,
                        "coverage_payload_rows": coverage_rows,
                    })
                );
                costs.push(coverage_rows);
                assert_eq!(read.free_card.expect("visible card").comments.len(), 7);
                let expected: std::collections::BTreeSet<_> =
                    pending.iter().map(|node| node.id.as_str()).collect();
                let actual: std::collections::BTreeSet<_> = read
                    .embedding_warnings
                    .iter()
                    .map(|warning| warning.node_id.as_str())
                    .collect();
                assert_eq!(actual, expected);
                assert_eq!(read.embedding_warnings.len(), pending.len());
                assert!(read.embedding_warnings.iter().all(|warning| matches!(
                    warning.failure,
                    Some(hylla_fe_api::dto::BoardWriteEmbedFailure::Pending)
                )));
            }
            assert_eq!(
                costs[0], costs[1],
                "repeated projection has the same coverage row cost"
            );
            let thread_items = covered.len() + pending.len();
            assert_eq!(
                costs[0],
                covered.len() as u64,
                "only the four published thread items have fingerprint payload rows"
            );
            assert!(
                costs[0] <= (8 * thread_items) as u64,
                "coverage payload work must stay bounded by this thread: {costs:?}"
            );
            costs[0]
        })
        .catch_unwind()
        .await;
        let stopped = w.work.stop_board_write_embeddings().await;
        provider.stop().await;
        stopped.expect("join owned consumer");
        match checked {
            Ok(cost) => cost,
            Err(panic) => std::panic::resume_unwind(panic),
        }
    }
    let small = sample(0).await;
    let large = sample(256).await;
    assert_eq!(
        large, small,
        "the same eight-item thread must not hydrate 256 unrelated published nodes per warning"
    );
}

#[tokio::test]
async fn measurement_step6_real_adapter_modelled_reader_sequence_settles() {
    let mut w = World::new().await;
    let a = w.card("cadence-a").await;
    let b = w.card("cadence-b").await;
    w.attach_stopped().await;
    w.declaration(true, false).await;
    let nodes = [&a, &b];
    let primed = w
        .work
        .board_write_embedding(&b)
        .await
        .expect("prime B via status read")
        .expect("B declaration failure");
    assert!(
        matches!(&primed.failure, Some(BoardWriteEmbedFailure::Declaration { reason }) if !reason.is_empty())
    );
    let before = state(&w, &nodes).await;
    assert!(before["revision"].is_string());
    assert!(before["outcomes"][a.uuid.to_string()].is_null());
    assert_eq!(
        before["outcomes"][b.uuid.to_string()],
        serde_json::to_value(&primed).expect("B JSON")
    );
    let versions = [
        w.work
            .node_version(&a.id)
            .await
            .expect("A version")
            .window
            .version_start
            .value(),
        w.work
            .node_version(&b.id)
            .await
            .expect("B version")
            .window
            .version_start
            .value(),
    ];
    let started = Instant::now();
    let mut calls = vec!["baseline:mark"];
    let baseline_mark = kanban_board_mark(&w.work, &w.settings)
        .await
        .expect("baseline mark");
    assert!(baseline_mark.embedding_revision.is_some());
    calls.push("baseline:catchup");
    let baseline = kanban_board_since(
        &w.work,
        &w.settings,
        None,
        &KanbanBoardSinceRequest::default(),
    )
    .await
    .expect("baseline catchup");
    assert_eq!(baseline.free_cards.len(), 2);
    assert_eq!(
        before,
        state(&w, &nodes).await,
        "light baseline leaves A absent"
    );
    let request = KanbanBoardSinceRequest {
        since: baseline.at,
        store_id: Some(baseline.store_id.clone()),
        held: baseline.held.clone(),
    };
    calls.push("hold:A:detail");
    let first_a = kanban_card_now(&w.work, &w.settings, a.id.as_str())
        .await
        .expect("hold A");
    let after_a = state(&w, &nodes).await;
    assert_ne!(before["revision"], after_a["revision"]);
    assert!(after_a["outcomes"][a.uuid.to_string()].is_object());
    assert_eq!(
        before["outcomes"][b.uuid.to_string()],
        after_a["outcomes"][b.uuid.to_string()]
    );
    calls.push("hold:B:detail");
    let first_b = kanban_card_now(&w.work, &w.settings, b.id.as_str())
        .await
        .expect("hold B");
    let settled = state(&w, &nodes).await;
    assert_eq!(settled, after_a, "B uses its cached failure");
    assert_eq!(before["work_high_water"], settled["work_high_water"]);

    calls.push("next_cadence:mark");
    let changed_mark = kanban_board_mark(&w.work, &w.settings)
        .await
        .expect("revision mark");
    assert_ne!(changed_mark.mark, baseline_mark.mark);
    assert_ne!(
        changed_mark.embedding_revision,
        baseline_mark.embedding_revision
    );
    calls.push("next_cadence:catchup");
    let delta = kanban_board_since(&w.work, &w.settings, None, &request)
        .await
        .expect("saved cursor catchup");
    assert_eq!(delta.since, baseline.at);
    assert_eq!(delta.at, baseline.at);
    assert_eq!(delta.store_id, baseline.store_id);
    assert_eq!(delta.ids_digest, baseline.ids_digest);
    assert_eq!(delta.open_count, 2);
    assert!(delta.cards.is_empty());
    assert!(delta.free_cards.is_empty());
    assert!(delta.removed.is_empty());
    assert!(delta.archived.is_empty());
    calls.push("next_cadence:A:detail");
    let next_a = kanban_card_now(&w.work, &w.settings, a.id.as_str())
        .await
        .expect("reread A");
    calls.push("next_cadence:B:detail");
    let next_b = kanban_card_now(&w.work, &w.settings, b.id.as_str())
        .await
        .expect("reread B");
    for (index, (node, first, next)) in [(&a, &first_a, &next_a), (&b, &first_b, &next_b)]
        .into_iter()
        .enumerate()
    {
        assert_eq!(first.embedding_warnings, next.embedding_warnings);
        assert_eq!(next.embedding_warnings.len(), 1);
        let warning = &next.embedding_warnings[0];
        assert_eq!(warning.node_id.as_str(), node.id.as_str());
        assert_eq!(warning.version, Some(versions[index]));
        assert!(
            matches!(&warning.failure, Some(hylla_fe_api::dto::BoardWriteEmbedFailure::Declaration { reason }) if !reason.is_empty())
        );
        assert_eq!(
            settled["outcomes"][node.uuid.to_string()],
            serde_json::to_value(warning).expect("warning JSON")
        );
        assert_eq!(
            first.free_card.as_ref().expect("first visible").version,
            next.free_card.as_ref().expect("next visible").version
        );
        assert_eq!(
            w.work
                .node_version(&node.id)
                .await
                .expect("unchanged version")
                .window
                .version_start
                .value(),
            versions[index]
        );
    }
    assert_eq!(state(&w, &nodes).await, settled);
    for _ in 0..4 {
        let mark = kanban_board_mark(&w.work, &w.settings)
            .await
            .expect("settled mark");
        assert_eq!(mark.mark, changed_mark.mark);
        assert_eq!(mark.embedding_revision, changed_mark.embedding_revision);
        assert_eq!(state(&w, &nodes).await, settled);
    }
    calls.extend(["settled_cadence:mark"; 4]);
    println!(
        "{}",
        json!({
            "measurement": "real_adapter_modelled_reader_sequence", "call_order": calls,
            "elapsed_ns": started.elapsed().as_nanos().to_string(),
            "before": before, "after_first_projection": after_a, "after": state(&w, &nodes).await,
            "baseline_mark": baseline_mark, "next_mark": changed_mark,
            "baseline": baseline, "next_catchup": delta, "content_versions": versions,
            "warnings": [next_a.embedding_warnings, next_b.embedding_warnings],
            "actual_transaction_counts": null,
            "count_omission": "No all-write transaction counter was established; snapshots are not transaction counts.",
            "scope": "Real adapter with stopped worker and modelled reader call order only; not FE scheduling, IPC, rendering, periodic-worker liveness or end-to-end proof."
        })
    );
}
