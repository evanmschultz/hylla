//! A real admitted run projects into `work.db`: one run node, one card per step linked
//! `step_of`, and every column move a closed window followed by an open one.
//!
//! Every path is tempdir-rooted: nothing here may reach the operator's real state.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use futures::TryStreamExt;
use serde_json::json;
use time::OffsetDateTime;

use hylla_audit::{AuditDb, AuditError};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, resolve_data_dirs};
use hylla_harness::{RunDir, ToolDef};
use hylla_model::{NodeId, NodeQuery};
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::routes::RouteInputs;
use hylla_runtime::run::{
    RunComposition, SpawnerComposition, admit_run, resolve_spawner, run_admitted_projected,
};
use hylla_runtime::step::render_step_prompts;
use hylla_runtime::work_projection::{ProjectionError, WorkProjection, card_key, column_history};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, ProfileName, SettingsDb,
};
use hylla_work::{Author, WorkEdgeKind, WorkGraph, WorkNodeKind};
use hylla_workflow::{
    CancelToken, DEFINITION_SCHEMA_VERSION, Edge, EventEmitter, EventScope, Graph, Inputs, Node,
    PromptKey, RetryPolicy, RunStatus, ValidationCode, WorkflowDefinition,
};

const AGENT_TYPE: &str = "enrichment";
const PROFILE: &str = "work-projection";
const WORKFLOW_ID: &str = "wf-work-projection";
const RUN_ID: &str = "work-projection-run";
const STEPS: [&str; 2] = ["first", "second"];
const ARTIFACT: &str = "github.com/hylla/work-projection";
const BRANCH: &str = "main";
const SNAPSHOT: i64 = 7;
const PROMPT_GROUP: &str = "work-projection-prompts";

fn cascade(root: &str) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        root.to_owned(),
    ))));
    cascade
}

async fn open_work(root: &str) -> WorkGraph {
    let cascade = cascade(root);
    let dirs = resolve_data_dirs(&cascade, None).expect("data dirs resolve");
    WorkGraph::open(&dirs, &cascade)
        .await
        .expect("open work graph")
}

fn pin_tools() -> Vec<ToolDef> {
    [
        "hylla_enrichment_context",
        "hylla_submit_summary",
        "hylla_enrichment_ready",
        "hylla_search",
        "hylla_node_full",
    ]
    .into_iter()
    .map(|name| {
        ToolDef::new(
            name,
            Some("work projection surface".into()),
            json!({
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "version_pin": {"type": "string"}
                },
                "required": ["artifact_id", "branch", "version_pin"]
            }),
        )
    })
    .collect()
}

/// Declares a floor vouching the stub program below and returns its name. The SHIPPED floor
/// vouches `claude` and nothing else, so a probe running its own binary declares its own floor.
async fn stub_floor(settings: &SettingsDb) -> String {
    settings
        .deny_set_set(
            "claude-stub-floor",
            r#"{"deny":["Bash"],"argv_allow":["/bin/echo","--model"]}"#,
        )
        .await
        .expect("declare the stub floor");
    "claude-stub-floor".to_string()
}

/// The stub route: `/bin/echo` stands in for a harness, so each step completes without a model.
async fn declared_settings(base: &str) -> SettingsDb {
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    let group = ProfileName::parse(PROMPT_GROUP).expect("group");
    settings.group_create(&group).await.expect("prompt group");
    settings
        .prompt_upsert(&[], &group, AGENT_TYPE, "summarize", "work projection")
        .await
        .expect("prompt body");
    settings
        .harness_upsert(&DeclaredProfile {
            name: PROFILE.to_string(),
            argv: vec![
                "/bin/echo".to_string(),
                format!("--model={}", hylla_settings::MODEL_PLACEHOLDER),
            ],
            env: BTreeMap::new(),
            env_names: Vec::new(),
            cwd: None,
            config_dir: RunDir::new(base, "cfg").workspace(),
            mcp_seed: Some(json!({ "mcpServers": {} })),
            output_mode: DeclaredOutputMode::Text,
            timeout_ms: 30_000,
            api_auth_mode: ApiAuthMode::Subscription,
            api_key_env_var: None,
            api_base_url: None,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        })
        .await
        .expect("harness row");
    settings
        .routes_set(&AgentRouteRow {
            agent_type: AGENT_TYPE.to_string(),
            kind: "claude".to_string(),
            profile_name: PROFILE.to_string(),
            model: "projection-model".to_string(),
            base_policy_ref: "enrichment".to_string(),
            upstream_command: "hylla".to_string(),
            upstream_args: vec!["serve".to_string()],
            upstream_env_names: Vec::new(),
            updated_at: OffsetDateTime::UNIX_EPOCH,
            deny_set_ref: Some(stub_floor(&settings).await),
            effort: None,
        })
        .await
        .expect("route row");
    settings
}

fn two_step_definition() -> WorkflowDefinition {
    definition_over(&STEPS)
}

fn definition_over(steps: &[&str]) -> WorkflowDefinition {
    WorkflowDefinition {
        id: WORKFLOW_ID.to_string(),
        name: "work projection".to_string(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
        graph: Graph {
            nodes: steps
                .iter()
                .map(|id| Node::Agent {
                    id: (*id).to_string(),
                    agent_type: AGENT_TYPE.to_string(),
                    prompt: PromptKey::new(PROMPT_GROUP, AGENT_TYPE, "summarize"),
                    inputs: Inputs::new(),
                    gate: None,
                    for_each: None,
                })
                .collect(),
            edges: steps
                .windows(2)
                .map(|pair| Edge {
                    from: pair[0].to_string(),
                    to: pair[1].to_string(),
                })
                .collect(),
        },
    }
}

async fn head_ids(work: &WorkGraph, kind: WorkNodeKind) -> Vec<NodeId> {
    work.storage()
        .nodes(NodeQuery {
            kinds: vec![kind.as_str().into()],
            ..NodeQuery::default()
        })
        .map_ok(|node| node.core.id)
        .try_collect()
        .await
        .expect("read HEAD nodes")
}

/// THE NAMED TEST.
#[tokio::test]
async fn two_step_run_projects_one_run_two_cards_and_versioned_column_history() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
    let settings = declared_settings(&base).await;
    let audit = AuditDb::open(
        format!("{base}/audit.db").as_str(),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");
    let emitter = Arc::new(EventEmitter::new(settings.clone(), 64));

    let minted = mint_and_record_root(&audit, RUN_ID, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint");
    let admitted = admit_run(
        &audit,
        &minted.token,
        two_step_definition(),
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
    )
    .await
    .expect("admit");

    let prompts = render_step_prompts(&settings, admitted.definition())
        .await
        .expect("prompts render");
    let mut route_inputs = HashMap::new();
    route_inputs.insert(
        AGENT_TYPE.to_string(),
        RouteInputs {
            pin_tools: pin_tools(),
            bind_gdd_identity: false,
            extra_seed_files: Vec::new(),
            driver: None,
        },
    );
    let spawner = resolve_spawner(
        &admitted,
        SpawnerComposition {
            settings: settings.clone(),
            prompts,
            audit,
            run_root: format!("{base}/runs"),
            route_inputs,
            spawn_concurrency: 1,
            serve: hylla_runtime::serve_binding::RunServe::new(
                format!("{base}/data"),
                None,
                hylla_runtime::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
            ),
            gate: hylla_runtime::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
        },
    )
    .await
    .expect("routes resolve");

    let projection = WorkProjection::new(
        open_work(&base).await,
        settings.clone(),
        Author::new("hylla-runtime").expect("author"),
        RUN_ID,
    )
    .await
    .expect("associate projection settings");
    let (report, _projection) = run_admitted_projected(
        &admitted,
        RunComposition {
            spawner,
            step_cache_root: PathBuf::from(format!("{base}/cache")),
            step_concurrency: 1,
            emitter: emitter.clone(),
            hook_seed: 0,
            retry: RetryPolicy::none(),
        },
        projection,
        CancelToken::new(),
    )
    .await
    .expect("run and projection succeed");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

    // A fresh handle: the rows must be durable, not held by the projection.
    let work = open_work(&base).await;
    let runs = head_ids(&work, WorkNodeKind::Run).await;
    assert_eq!(runs.len(), 1, "exactly one run node: {runs:?}");
    let cards = head_ids(&work, WorkNodeKind::Card).await;
    assert_eq!(cards.len(), 2, "one card per step: {cards:?}");

    for card in &cards {
        let edges = work.edges_from(card).await.expect("card edges");
        assert_eq!(
            edges
                .iter()
                .filter(|e| e.kind == WorkEdgeKind::StepOf && e.to == runs[0])
                .count(),
            1,
            "card {card} must carry one step_of edge to the run: {edges:?}"
        );

        let history = column_history(&work, card).await.expect("column history");
        let columns: Vec<&str> = history.iter().map(|w| w.column.as_str()).collect();
        assert_eq!(columns, ["ready", "running", "done"], "card {card} history");
        for pair in history.windows(2) {
            let (old, new) = (&pair[0], &pair[1]);
            assert_eq!(
                old.window.version_end,
                Some(new.window.version_start),
                "move {} -> {} on {card}: old window must close where the new opens",
                old.column,
                new.column
            );
        }
        assert!(
            history.last().expect("non-empty").window.is_open(),
            "card {card}: the current column is the open window"
        );
        let current = work.node(card).await.expect("card at HEAD");
        assert_eq!(current.body, "done", "HEAD reads the last column");
        // Written under the id the projection's writer keeps (DL-438 item 5),
        // read through a handle that looks no id up.
        let kept = settings
            .setting_get(&format!(
                "{}hylla-runtime",
                hylla_settings::BOARD_AUTHOR_KEY_PREFIX
            ))
            .await
            .expect("read")
            .expect("the projection's writer has an id")
            .value["uuid"]
            .as_str()
            .expect("an id")
            .to_owned();
        assert_eq!(
            (current.author.as_str(), current.author.id()),
            ("hylla-runtime", Some(kept.as_str()))
        );
        for version in work.history(card).await.expect("versions") {
            assert_eq!(
                version.node.author.id(),
                Some(kept.as_str()),
                "every column version on {card}"
            );
        }
    }
    let run = work.node(&runs[0]).await.expect("run");
    assert!(run.author.id().is_some(), "the run row too: {run:?}");
}

/// The card key's OTHER half. A padded run id dies where the run identity is
/// minted, naming the id as given; without that refusal the run is admitted and
/// dies mid-run on a key nobody wrote.
#[tokio::test]
async fn padded_run_id_is_refused_before_the_run_is_admitted() {
    const PADDED: &str = " work-projection-run ";
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
    let audit = AuditDb::open(
        format!("{base}/audit.db").as_str(),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");

    let Err(err) =
        mint_and_record_root(&audit, PADDED, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1).await
    else {
        panic!("a padded run id must refuse");
    };
    assert!(
        matches!(err, AuditError::PaddedRunId { ref run_id } if run_id == PADDED),
        "the refusal names the run id as given: {err:?}"
    );

    let minted = mint_and_record_root(
        &audit,
        PADDED.trim(),
        WORKFLOW_ID,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        1,
    )
    .await
    .expect("the trimmed id is admitted");
    assert_eq!(minted.record.workflow_run_id, PADDED.trim());
}

/// A padded step id dies at declaration, not mid-run: the projection composes the
/// card key from it, so without this refusal the run fails on a key the user never
/// wrote and no card names the step they did write.
#[tokio::test]
async fn padded_step_id_is_refused_before_the_run_writes_a_card() {
    const PADDED: &str = " build ";
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
    let settings = declared_settings(&base).await;
    let audit = AuditDb::open(
        format!("{base}/audit.db").as_str(),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");
    let emitter = Arc::new(EventEmitter::new(settings.clone(), 64));

    let definition = definition_over(&[PADDED]);
    let errors = hylla_workflow::validate(&definition).expect_err("a padded step id must refuse");
    let spelled = format!("{PADDED:?}");
    assert!(
        errors
            .iter()
            .any(|e| e.code == ValidationCode::InvalidId && e.message.contains(&spelled)),
        "the refusal names the step as the user spelled it: {errors:?}"
    );

    let minted = mint_and_record_root(&audit, RUN_ID, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint");
    let admitted = admit_run(
        &audit,
        &minted.token,
        definition,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
    )
    .await
    .expect("admit");
    let prompts = render_step_prompts(&settings, admitted.definition())
        .await
        .expect("prompts render");
    let mut route_inputs = HashMap::new();
    route_inputs.insert(
        AGENT_TYPE.to_string(),
        RouteInputs {
            pin_tools: pin_tools(),
            bind_gdd_identity: false,
            extra_seed_files: Vec::new(),
            driver: None,
        },
    );
    let spawner = resolve_spawner(
        &admitted,
        SpawnerComposition {
            settings: settings.clone(),
            prompts,
            audit,
            run_root: format!("{base}/runs"),
            route_inputs,
            spawn_concurrency: 1,
            serve: hylla_runtime::serve_binding::RunServe::new(
                format!("{base}/data"),
                None,
                hylla_runtime::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
            ),
            gate: hylla_runtime::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
        },
    )
    .await
    .expect("routes resolve");
    let projection = WorkProjection::new(
        open_work(&base).await,
        settings,
        Author::new("hylla-runtime").expect("author"),
        RUN_ID,
    )
    .await
    .expect("associate projection settings");
    let driven = run_admitted_projected(
        &admitted,
        RunComposition {
            spawner,
            step_cache_root: PathBuf::from(format!("{base}/cache")),
            step_concurrency: 1,
            emitter,
            hook_seed: 0,
            retry: RetryPolicy::none(),
        },
        projection,
        CancelToken::new(),
    )
    .await;
    let Err(err) = driven else {
        panic!("the run must refuse the declaration, not die on a composed key");
    };
    let text = err.to_string();
    assert!(
        !text.contains(&card_key(RUN_ID, PADDED)),
        "the run must refuse the declaration, never the key it composed: {text}"
    );
    assert!(
        text.contains(PADDED),
        "the run's refusal names the step: {text}"
    );

    let work = open_work(&base).await;
    assert!(
        head_ids(&work, WorkNodeKind::Card).await.is_empty(),
        "no card may exist for a refused declaration"
    );
}

/// A lagging subscriber recovers every event from the durable log instead of skipping it.
#[tokio::test]
async fn lagged_subscriber_recovers_from_the_durable_log() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8").to_string();
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    // Capacity 1 against six events guarantees the receiver lags.
    let emitter = EventEmitter::new(settings.clone(), 1);
    let rx = emitter.subscribe();
    let wf = Some(WORKFLOW_ID.to_string());
    emitter
        .emit_named(
            "run_started",
            Some(RUN_ID.into()),
            wf.clone(),
            None,
            json!({}),
        )
        .await
        .expect("emit");
    for step in STEPS {
        for name in ["step_scheduled", "step_started", "step_completed"] {
            emitter
                .emit_named(
                    name,
                    Some(RUN_ID.into()),
                    wf.clone(),
                    Some(step.into()),
                    json!({}),
                )
                .await
                .expect("emit");
        }
    }

    let mut projection = WorkProjection::new(
        open_work(&base).await,
        settings.clone(),
        Author::new("hylla-runtime").expect("author"),
        RUN_ID,
    )
    .await
    .expect("associate projection settings");
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    done_tx.send(()).expect("signal done");
    let lagged = projection
        .follow(&emitter, rx, done_rx)
        .await
        .expect("follow recovers");
    assert!(lagged > 0, "the receiver must actually have lagged");

    let work = open_work(&base).await;
    let cards = head_ids(&work, WorkNodeKind::Card).await;
    assert_eq!(cards.len(), 2, "no step lost to the lag: {cards:?}");
    for card in &cards {
        let history = column_history(&work, card).await.expect("history");
        let columns: Vec<&str> = history.iter().map(|w| w.column.as_str()).collect();
        assert_eq!(columns, ["ready", "running", "done"], "card {card}");
    }
}

/// A step-lifecycle event whose declaration names no column is refused by name.
#[tokio::test]
async fn step_event_without_declared_column_is_refused_by_name() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8").to_string();
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    let emitter = EventEmitter::new(settings.clone(), 16);
    emitter
        .declare_event("step_poked", EventScope::Step, None)
        .await
        .expect("declare");
    let rx = emitter.subscribe();
    emitter
        .emit_named(
            "step_poked",
            Some(RUN_ID.into()),
            None,
            Some("first".into()),
            json!({}),
        )
        .await
        .expect("emit");

    let mut projection = WorkProjection::new(
        open_work(&base).await,
        settings,
        Author::new("hylla-runtime").expect("author"),
        RUN_ID,
    )
    .await
    .expect("associate projection settings");
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    done_tx.send(()).expect("signal done");
    let err = projection
        .follow(&emitter, rx, done_rx)
        .await
        .expect_err("undeclared column must refuse");
    assert!(
        matches!(&err, ProjectionError::NoDeclaredColumn { event } if event == "step_poked"),
        "{err:?}"
    );
    assert!(err.to_string().contains("step_poked"), "{err}");
}
