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
use hylla_runtime::RuntimeError;
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::routes::RouteInputs;
use hylla_runtime::run::{
    AdmittedRun, RunComposition, SpawnerComposition, admit_run, drive_projected, resolve_spawner,
    run_admitted_projected,
};
use hylla_runtime::step::render_step_prompts;
use hylla_runtime::work_projection::{
    ColumnWindow, ProjectionError, WorkProjection, card_key, column_history,
};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, ProfileName, SettingsDb,
};
use hylla_work::{Author, WorkEdgeKind, WorkGraph, WorkNodeKind};
use hylla_workflow::{
    CancelToken, DEFINITION_SCHEMA_VERSION, Edge, EngineError, EventEmitter, EventName, EventScope,
    Graph, Inputs, Node, PromptKey, RetryPolicy, RunStart, RunStatus, ValidationCode,
    WorkflowDefinition,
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
            profile_name: Some(PROFILE.to_string()),
            model: "projection-model".to_string(),
            base_policy_ref: "enrichment".to_string(),
            upstream_command: "hylla".to_string(),
            upstream_args: vec!["serve".to_string()],
            upstream_env_names: Vec::new(),
            updated_at: OffsetDateTime::UNIX_EPOCH,
            deny_set_ref: Some(stub_floor(&settings).await),
            effort: None,
            max_turns: None,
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
    );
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
    );
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    done_tx.send(true).expect("signal done");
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
    );
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    done_tx.send(true).expect("signal done");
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

/// One drive of the two-step run: its admission under `token` and its composition over the
/// stub route, keyed by `hook_seed`.
async fn two_step_drive(
    base: &str,
    settings: &SettingsDb,
    audit: &AuditDb,
    token: &str,
    emitter: &Arc<EventEmitter>,
    hook_seed: u64,
) -> (AdmittedRun, RunComposition) {
    let admitted = admit_run(
        audit,
        token,
        two_step_definition(),
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
    )
    .await
    .expect("admit");
    let prompts = render_step_prompts(settings, admitted.definition())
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
    let gate = hylla_runtime::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute");
    let spawner = resolve_spawner(
        &admitted,
        SpawnerComposition {
            settings: settings.clone(),
            prompts,
            audit: audit.clone(),
            run_root: format!("{base}/runs"),
            route_inputs,
            spawn_concurrency: 1,
            serve: hylla_runtime::serve_binding::RunServe::new(
                format!("{base}/data"),
                None,
                gate.clone(),
            ),
            gate,
        },
    )
    .await
    .expect("routes resolve");
    let composition = RunComposition {
        spawner,
        step_cache_root: PathBuf::from(format!("{base}/cache")),
        step_concurrency: 1,
        emitter: emitter.clone(),
        hook_seed,
        retry: RetryPolicy::none(),
    };
    (admitted, composition)
}

/// A projection of [`RUN_ID`] into the work graph under `root`, fresh as every drive gets one.
async fn fresh_projection(root: &str, settings: &SettingsDb) -> WorkProjection {
    WorkProjection::new(
        open_work(root).await,
        settings.clone(),
        Author::new("hylla-runtime").expect("author"),
        RUN_ID,
    )
}

/// Every run node and card the work graph under `root` holds, each with its whole history.
async fn board_rows(root: &str) -> Vec<(NodeId, Vec<ColumnWindow>)> {
    let work = open_work(root).await;
    let mut rows = Vec::new();
    for kind in [WorkNodeKind::Run, WorkNodeKind::Card] {
        for id in head_ids(&work, kind).await {
            let history = column_history(&work, &id).await.expect("history");
            rows.push((id, history));
        }
    }
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    rows
}

/// The stores one test drives the two-step run over, all under its own tempdir.
struct Drives {
    _tmp: tempfile::TempDir,
    base: String,
    settings: SettingsDb,
    audit: AuditDb,
    emitter: Arc<EventEmitter>,
    token: String,
}

impl Drives {
    /// Mints the run's grant and drives it once to completion, its board projected: one run
    /// node and two cards, each moved ready, running, done.
    async fn first_drive() -> Self {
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
        let minted =
            mint_and_record_root(&audit, RUN_ID, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
                .await
                .expect("mint");
        let drives = Self {
            _tmp: tmp,
            base,
            settings,
            audit,
            emitter,
            token: minted.token,
        };
        let drive = drives.drive(&drives.base, 0).await;
        assert!(
            matches!(drive.start, RunStart::Started(_)),
            "{:?}",
            drive.start
        );
        let report = drive.report.expect("the first drive runs");
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
        if let Err(err) = &drive.projection {
            panic!("CONTROL: the first drive's projection failed: {err:?}");
        }
        let work = open_work(&drives.base).await;
        assert_eq!(head_ids(&work, WorkNodeKind::Run).await.len(), 1);
        let cards = head_ids(&work, WorkNodeKind::Card).await;
        assert_eq!(cards.len(), 2, "CONTROL: one card per step: {cards:?}");
        for card in &cards {
            let history = column_history(&work, card).await.expect("history");
            let columns: Vec<&str> = history.iter().map(|w| w.column.as_str()).collect();
            assert_eq!(
                columns,
                ["ready", "running", "done"],
                "CONTROL: card {card}"
            );
        }
        drives
    }

    /// One more drive of the run under `hook_seed`, projected into the work graph under
    /// `board_root`.
    async fn drive(&self, board_root: &str, hook_seed: u64) -> hylla_runtime::run::ProjectedDrive {
        let (admitted, composition) = two_step_drive(
            &self.base,
            &self.settings,
            &self.audit,
            &self.token,
            &self.emitter,
            hook_seed,
        )
        .await;
        let projection = fresh_projection(board_root, &self.settings).await;
        drive_projected(&admitted, composition, projection, CancelToken::new()).await
    }
}

mod real_program {
    use super::*;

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

        let minted =
            mint_and_record_root(&audit, RUN_ID, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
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
        );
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
                    old.window.snapshot_end,
                    Some(new.window.snapshot_start),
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
            // Written under the id the projection's writer keeps,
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

    /// A drive the engine refuses because the run's agent end is unknown projects nothing: the log
    /// holds only what the first drive wrote, and that drive's projection already placed it. The
    /// board stays as the first drive left it, and the refused drive reports no projection error.
    #[tokio::test]
    async fn a_drive_refused_for_an_unknown_end_projects_nothing() {
        let drives = Drives::first_drive().await;
        let before = board_rows(&drives.base).await;
        drives
            .emitter
            .emit_caused(
                EventName::StepFailed,
                None,
                Some(RUN_ID.to_owned()),
                Some(WORKFLOW_ID.to_owned()),
                Some("elsewhere".to_owned()),
                json!({ "attempts": 1, "error": "reap ran out", "end_unknown": true }),
            )
            .await
            .expect("append the marked step_failed");

        let refused = drives.drive(&drives.base, 0).await;
        assert_eq!(refused.start, RunStart::NotStarted);
        assert!(
            matches!(
                refused.report,
                Err(RuntimeError::Engine(EngineError::EndUnknown { .. }))
            ),
            "{:?}",
            refused.report.as_ref().err()
        );
        if let Err(err) = &refused.projection {
            panic!("a refused drive replayed the first drive's moves: {err:?}");
        }
        assert_eq!(
            board_rows(&drives.base).await,
            before,
            "a refused drive changed the board"
        );
    }

    /// A drive refused for presenting another seed than the run is bound to projects nothing
    /// either: the board that holds the first drive's cards is unchanged and reports no error, and
    /// a board that never held them is still empty.
    #[tokio::test]
    async fn a_drive_refused_for_another_seed_projects_nothing() {
        let drives = Drives::first_drive().await;
        let before = board_rows(&drives.base).await;

        let refused = drives.drive(&drives.base, 1).await;
        assert_eq!(refused.start, RunStart::NotStarted);
        assert!(
            matches!(refused.report, Err(RuntimeError::SeedMismatch { .. })),
            "{:?}",
            refused.report.as_ref().err()
        );
        if let Err(err) = &refused.projection {
            panic!("a refused drive replayed the first drive's moves: {err:?}");
        }
        assert_eq!(
            board_rows(&drives.base).await,
            before,
            "a refused drive changed the board"
        );

        let elsewhere = tempfile::tempdir().expect("tempdir");
        let other = elsewhere.path().to_str().expect("utf8 tempdir").to_string();
        let refused = drives.drive(&other, 1).await;
        assert!(
            matches!(refused.report, Err(RuntimeError::SeedMismatch { .. })),
            "{:?}",
            refused.report.as_ref().err()
        );
        if let Err(err) = &refused.projection {
            panic!("a refused drive projected onto an empty board: {err:?}");
        }
        assert_eq!(
            board_rows(&other).await,
            Vec::new(),
            "a refused drive wrote the first drive's moves onto a board that never held them"
        );
    }
}

/// A drive that did not start its run drains nothing from the log; one that may have started it
/// drains everything the channel did not carry. Both read the same logged run.
#[tokio::test]
async fn only_a_drive_that_may_have_started_its_run_drains_the_log() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8").to_string();
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    let emitter = EventEmitter::new(settings.clone(), 16);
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

    for (started, cards) in [(false, 0), (true, 2)] {
        let mut projection = fresh_projection(&base, &settings).await;
        // Subscribed after the run was logged, so only the drain can project it.
        let rx = emitter.subscribe();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        done_tx.send(started).expect("signal done");
        projection
            .follow(&emitter, rx, done_rx)
            .await
            .expect("follow");
        let work = open_work(&base).await;
        assert_eq!(
            head_ids(&work, WorkNodeKind::Card).await.len(),
            cards,
            "started: {started}"
        );
    }
}

/// Logs one event `name` of [`RUN_ID`], of `step` when one is named.
async fn log_event(emitter: &EventEmitter, name: &str, step: Option<&str>) {
    emitter
        .emit_named(
            name,
            Some(RUN_ID.into()),
            Some(WORKFLOW_ID.to_string()),
            step.map(str::to_owned),
            json!({}),
        )
        .await
        .expect("emit");
}

/// A continuing projection drains on a drive that did not start its run: it reads only what
/// came after the log it continued from, as a refused resume's own gate answer is.
#[tokio::test]
async fn a_continuing_projection_drains_a_drive_that_did_not_start() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8").to_string();
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    let emitter = EventEmitter::new(settings.clone(), 16);
    log_event(&emitter, "run_started", None).await;
    for name in ["step_scheduled", "step_started", "step_completed"] {
        log_event(&emitter, name, Some(STEPS[0])).await;
    }
    let mut first = fresh_projection(&base, &settings).await;
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    done_tx.send(true).expect("signal done");
    first
        .follow(&emitter, emitter.subscribe(), done_rx)
        .await
        .expect("CONTROL: the first drive projects");
    let work = open_work(&base).await;
    assert_eq!(
        head_ids(&work, WorkNodeKind::Card).await.len(),
        1,
        "CONTROL"
    );

    let mut resumed = fresh_projection(&base, &settings).await;
    resumed.continue_logged(&emitter).await.expect("continue");
    for name in ["step_scheduled", "step_started", "step_completed"] {
        log_event(&emitter, name, Some(STEPS[1])).await;
    }
    // Subscribed after the events were logged, so only the drain can project them.
    let rx = emitter.subscribe();
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    done_tx.send(false).expect("signal done");
    resumed
        .follow(&emitter, rx, done_rx)
        .await
        .expect("a continuing drain revises the earlier drive's run in place");
    let work = open_work(&base).await;
    assert_eq!(
        head_ids(&work, WorkNodeKind::Card).await.len(),
        2,
        "a continuing projection dropped events its drive logged"
    );
}

/// Another run's id: traffic on the one broadcaster the host shares across runs.
const OTHER_RUN: &str = "another-run";

/// Sends `count` events of [`OTHER_RUN`], enough to overrun a small channel by themselves.
async fn overrun_with_other_runs(emitter: &EventEmitter, count: usize) {
    for _ in 0..count {
        emitter
            .emit_named(
                "step_scheduled",
                Some(OTHER_RUN.into()),
                Some(WORKFLOW_ID.to_string()),
                Some("elsewhere".into()),
                json!({}),
            )
            .await
            .expect("emit");
    }
}

/// Logs a whole two-step run of [`RUN_ID`]: its `run_started` and every step's moves.
async fn log_two_step_run(emitter: &EventEmitter) {
    log_event(emitter, "run_started", None).await;
    for step in STEPS {
        for name in ["step_scheduled", "step_started", "step_completed"] {
            log_event(emitter, name, Some(step)).await;
        }
    }
}

/// A fresh projection whose receiver lags on other runs' traffic alone, for a drive that did
/// not start its run, reads nothing of the log: an earlier drive's rows stay off the board.
#[tokio::test]
async fn a_fresh_projection_lagged_by_other_runs_replays_nothing_for_an_unstarted_drive() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8").to_string();
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    let emitter = EventEmitter::new(settings.clone(), 2);
    // An earlier drive's rows, never projected onto this board.
    log_two_step_run(&emitter).await;
    let rx = emitter.subscribe();
    overrun_with_other_runs(&emitter, 6).await;

    let mut projection = fresh_projection(&base, &settings).await;
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    done_tx.send(false).expect("signal done");
    let lagged = match projection.follow(&emitter, rx, done_rx).await {
        Ok(lagged) => lagged,
        Err(err) => panic!("a drive that did not start replayed an earlier drive: {err:?}"),
    };
    assert!(lagged > 0, "the receiver must actually have lagged");
    assert_eq!(
        board_rows(&base).await,
        Vec::new(),
        "a lag on other runs' traffic replayed an earlier drive's moves"
    );
}

/// CONTROL: the same overrun on a drive that did start its run loses nothing; the drain
/// recovers every event the channel dropped.
#[tokio::test]
async fn a_fresh_projection_lagged_by_other_runs_recovers_a_started_drive() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8").to_string();
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    let emitter = EventEmitter::new(settings.clone(), 2);
    let rx = emitter.subscribe();
    log_two_step_run(&emitter).await;
    overrun_with_other_runs(&emitter, 6).await;

    let mut projection = fresh_projection(&base, &settings).await;
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    done_tx.send(true).expect("signal done");
    let lagged = projection
        .follow(&emitter, rx, done_rx)
        .await
        .expect("follow recovers");
    assert!(lagged > 0, "the receiver must actually have lagged");

    let work = open_work(&base).await;
    assert_eq!(head_ids(&work, WorkNodeKind::Run).await.len(), 1);
    let cards = head_ids(&work, WorkNodeKind::Card).await;
    assert_eq!(cards.len(), 2, "no step lost to the lag: {cards:?}");
    for card in &cards {
        let history = column_history(&work, card).await.expect("history");
        let columns: Vec<&str> = history.iter().map(|w| w.column.as_str()).collect();
        assert_eq!(columns, ["ready", "running", "done"], "card {card}");
    }
}

/// A fresh projection applies no live event of its run before that run's `run_started`: one
/// another drive of the same run sent stays off the board when this drive did not start.
#[tokio::test]
async fn a_fresh_projection_applies_no_live_event_before_its_run_started() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8").to_string();
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    let emitter = EventEmitter::new(settings.clone(), 16);
    let rx = emitter.subscribe();
    log_event(&emitter, "step_scheduled", Some(STEPS[0])).await;

    let mut projection = fresh_projection(&base, &settings).await;
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    done_tx.send(false).expect("signal done");
    let lagged = projection
        .follow(&emitter, rx, done_rx)
        .await
        .expect("a drive that did not start projects nothing");
    assert_eq!(lagged, 0, "a channel of 16 must not lag on one event");
    assert_eq!(
        board_rows(&base).await,
        Vec::new(),
        "a live event before this run's run_started reached the board"
    );
}

mod real_wait {
    use super::*;

    /// CONTROL: a continuing projection that lags catches up from its cursor at once, before its
    /// drive ends, and still replays nothing its earlier drive placed.
    #[tokio::test]
    async fn a_continuing_projection_catches_up_on_a_lag_before_its_drive_ends() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path().to_str().expect("utf8").to_string();
        let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
            .await
            .expect("open settings.db");
        let emitter = EventEmitter::new(settings.clone(), 2);
        log_event(&emitter, "run_started", None).await;
        for name in ["step_scheduled", "step_started", "step_completed"] {
            log_event(&emitter, name, Some(STEPS[0])).await;
        }
        let mut first = fresh_projection(&base, &settings).await;
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        done_tx.send(true).expect("signal done");
        first
            .follow(&emitter, emitter.subscribe(), done_rx)
            .await
            .expect("CONTROL: the first drive projects");
        let before = board_rows(&base).await;
        assert_eq!(
            before.len(),
            2,
            "CONTROL: one run node and one card: {before:?}"
        );

        let mut resumed = fresh_projection(&base, &settings).await;
        let rx = emitter.subscribe();
        resumed.continue_logged(&emitter).await.expect("continue");
        for name in ["step_scheduled", "step_started", "step_completed"] {
            log_event(&emitter, name, Some(STEPS[1])).await;
        }
        overrun_with_other_runs(&emitter, 6).await;

        let work = open_work(&base).await;
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        // Ends the drive only once the board holds the second card, or after a bounded wait.
        let watch = async {
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            let mut seen = false;
            while tokio::time::Instant::now() < deadline {
                if head_ids(&work, WorkNodeKind::Card).await.len() == 2 {
                    seen = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            done_tx.send(false).expect("signal done");
            seen
        };
        let (followed, seen) = tokio::join!(resumed.follow(&emitter, rx, done_rx), watch);
        let lagged = followed.expect("a continuing projection catches up");
        assert!(lagged > 0, "the receiver must actually have lagged");
        assert!(
            seen,
            "a continuing projection held its lag recovery until the drive ended"
        );

        let after = board_rows(&base).await;
        assert_eq!(after.len(), 3, "one run node and two cards: {after:?}");
        for (id, history) in &after {
            if let Some((_, earlier)) = before.iter().find(|(old, _)| old == id) {
                assert_eq!(
                    history.len(),
                    earlier.len(),
                    "the earlier drive's row {id} was replayed"
                );
            }
        }
    }

    /// CONTROL: once a fresh projection has seen its live `run_started`, a lag catches up from that
    /// cursor: every step lands once and the run node is not written twice.
    #[tokio::test]
    async fn a_fresh_projection_catches_up_from_its_run_started_on_a_lag() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = tmp.path().to_str().expect("utf8").to_string();
        let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
            .await
            .expect("open settings.db");
        let emitter = EventEmitter::new(settings.clone(), 2);
        let rx = emitter.subscribe();
        log_event(&emitter, "run_started", None).await;

        let work = open_work(&base).await;
        let mut projection = fresh_projection(&base, &settings).await;
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let follow = projection.follow(&emitter, rx, done_rx);
        tokio::pin!(follow);
        // Polls the projection only until its run node shows the live run_started was applied.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut seen = false;
        while tokio::time::Instant::now() < deadline {
            tokio::select! {
                biased;
                ended = &mut follow => panic!("follow ended before its drive did: {ended:?}"),
                () = tokio::time::sleep(std::time::Duration::from_millis(20)) => {}
            }
            if head_ids(&work, WorkNodeKind::Run).await.len() == 1 {
                seen = true;
                break;
            }
        }
        assert!(
            seen,
            "a fresh projection did not apply its own live run_started"
        );

        // Not polled now, so the receiver surely lags on what follows.
        for step in STEPS {
            for name in ["step_scheduled", "step_started", "step_completed"] {
                log_event(&emitter, name, Some(step)).await;
            }
        }
        overrun_with_other_runs(&emitter, 6).await;
        done_tx.send(true).expect("signal done");
        let lagged = follow.await.expect("follow recovers");
        assert!(lagged > 0, "the receiver must actually have lagged");

        assert_eq!(head_ids(&work, WorkNodeKind::Run).await.len(), 1);
        let cards = head_ids(&work, WorkNodeKind::Card).await;
        assert_eq!(cards.len(), 2, "no step lost to the lag: {cards:?}");
        for card in &cards {
            let history = column_history(&work, card).await.expect("history");
            let columns: Vec<&str> = history.iter().map(|w| w.column.as_str()).collect();
            assert_eq!(columns, ["ready", "running", "done"], "card {card}");
        }
    }
}
