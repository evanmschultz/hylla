//! The PRODUCTION assembly entry point, driven end to end from persisted declarations.
//!
//! THE ORACLE IS THE DURABLE EVENT LOG, read back out of a REOPENED `settings.db`. A returned
//! report is the entry point's own claim about itself; the rows are written only by the emitter a
//! real engine step drives, so an entry point that assembles and reports success without running
//! anything leaves the log empty and cannot pass here.
//!
//! A started row and a terminal row are NOT sufficient: a run over an empty graph mints both
//! having executed nothing, which is the inert-wiring shape. So the oracle demands a STEP-LEVEL
//! row naming the DECLARED agent at the definition's own node.
//!
//! Every path is explicit and tempdir-rooted: nothing on this test's route may reach the operator's
//! real settings, audit or run state.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;
use time::OffsetDateTime;

use hylla_audit::AuditDb;
use hylla_harness::{RunDir, SpawnCredentials, ToolDef};
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::routes::SpawnInputs;
use hylla_runtime::run::{RunComposition, admit_run, run_admitted};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, EventRow, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, SettingsDb,
};
use hylla_workflow::{
    CancelToken, DEFINITION_SCHEMA_VERSION, EventEmitter, Graph, Inputs, Node, RetryPolicy,
    RunStatus, WorkflowDefinition,
};

/// The declared agent kind: the route key AND the definition's node kind.
const AGENT_TYPE: &str = "enrichment";
/// The persisted harness profile key.
const PROFILE: &str = "production-compose";
/// The workflow definition id — also the capability's granted ancestry element.
const WORKFLOW_ID: &str = "wf-production-compose";
/// The admitted run id, and therefore the event log's scope key.
const RUN_ID: &str = "production-compose-run";
/// The definition's only node id — and therefore the `step_key` its step-level rows carry.
const NODE_ID: &str = "solo";
/// The admitted corpus scope. A capability is pinned to all three.
const ARTIFACT: &str = "github.com/hylla/production-compose";
const BRANCH: &str = "main";
const SNAPSHOT: i64 = 11;

/// Repo root: the directory the persisted `base_policy_ref` is relative to. Resolved from the
/// manifest because nextest gives a test no meaningful cwd.
fn policy_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A live `tools/list` covering the sealed ceiling, each entry carrying the full authority triple
/// so the overlay compiler can pin every argument.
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
            Some("production compose surface".into()),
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

/// The persisted harness declaration. `argv[0]` is an always-present absolute binary, so the spawn
/// needs no `PATH` and the persisted `env` stays empty.
fn declared_profile(base: &str) -> DeclaredProfile {
    DeclaredProfile {
        name: PROFILE.to_string(),
        argv: vec!["/bin/echo".to_string()],
        env: BTreeMap::new(),
        cwd: None,
        config_dir: RunDir::new(base, "cfg").workspace(),
        mcp_seed: Some(json!({ "mcpServers": {} })),
        output_mode: DeclaredOutputMode::Text,
        timeout_ms: 30_000,
        api_auth_mode: ApiAuthMode::Subscription,
        api_key_env_var: None,
        api_base_url: None,
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

/// The persisted route declaration the entry point resolves — nothing about it is hand-passed to
/// assembly, which is what makes this a production route resolution rather than a fixture.
fn declared_route() -> AgentRouteRow {
    AgentRouteRow {
        agent_type: AGENT_TYPE.to_string(),
        kind: "claude".to_string(),
        profile_name: PROFILE.to_string(),
        model: "compose-model".to_string(),
        base_policy_ref: "packaging/lagom/enrichment.toml".to_string(),
        upstream_command: "hylla".to_string(),
        upstream_args: vec!["serve".to_string()],
        upstream_env_names: Vec::new(),
        updated_at: OffsetDateTime::UNIX_EPOCH,
    }
}

/// One agent node whose kind is the declared route key.
fn definition() -> WorkflowDefinition {
    WorkflowDefinition {
        id: WORKFLOW_ID.to_string(),
        name: "production compose".to_string(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        graph: Graph {
            nodes: vec![Node::Agent {
                id: NODE_ID.to_string(),
                agent_type: AGENT_TYPE.to_string(),
                inputs: Inputs::new(),
            }],
            edges: Vec::new(),
        },
    }
}

/// `slot` scopes the run-tree and the step cache so two concurrent compositions over ONE database
/// share exactly the thing under test — the emitter — and nothing else.
fn composition(
    settings: SettingsDb,
    audit: AuditDb,
    emitter: Arc<EventEmitter>,
    base: &str,
    slot: &str,
    inputs: HashMap<String, SpawnInputs>,
) -> RunComposition {
    RunComposition {
        settings,
        audit,
        policy_root: policy_root(),
        run_root: format!("{base}/runs-{slot}"),
        step_cache_root: PathBuf::from(format!("{base}/cache-{slot}")),
        spawn_inputs: inputs,
        step_concurrency: 1,
        spawn_concurrency: 1,
        emitter,
        hook_seed: 0,
        retry: RetryPolicy::none(),
    }
}

/// The caller-owned spawn-scoped half of the declared route.
fn spawn_inputs() -> HashMap<String, SpawnInputs> {
    let mut inputs = HashMap::new();
    inputs.insert(
        AGENT_TYPE.to_string(),
        SpawnInputs {
            task_text: "production compose".to_string(),
            agent_id: "agent-production-compose".to_string(),
            pin_tools: pin_tools(),
            bind_gdd_identity: false,
            credentials: SpawnCredentials::None,
            extra_seed_files: Vec::new(),
        },
    );
    inputs
}

/// One open `settings.db` carrying both declarations, plus a matching `audit.db`.
async fn declared_databases(base: &str, settings_path: &str) -> (SettingsDb, AuditDb) {
    let settings = SettingsDb::open(settings_path)
        .await
        .expect("open settings.db");
    settings
        .harness_upsert(&declared_profile(base))
        .await
        .expect("persist the declared harness row");
    settings
        .routes_set(&declared_route())
        .await
        .expect("persist the declared route row");
    let audit = AuditDb::open(format!("{base}/audit.db").as_str())
        .await
        .expect("open audit.db");
    (settings, audit)
}

/// Wire names of the three terminal dispositions. A run that reached ANY of them ran; a run that
/// was never driven reached none.
const TERMINAL: [&str; 3] = ["workflow_completed", "run_failed", "run_cancelled"];

/// Every event ROW the reopened log holds for `run_id`, in id order.
///
/// Reopened rather than read through the emitter the run used: the property is that the rows are
/// DURABLE, and a handle that did the writing cannot distinguish a persisted row from a cached one.
/// Whole rows rather than names, because the step-level evidence lives in `step_key` and `payload`.
async fn durable_rows(path: &str, run_id: &str) -> Vec<EventRow> {
    let db = SettingsDb::open(path).await.expect("reopen settings.db");
    db.events_after(None, Some(run_id), None)
        .await
        .expect("replay the durable event log")
        .items
}

fn names(rows: &[EventRow]) -> Vec<String> {
    rows.iter().map(|row| row.name.clone()).collect()
}

/// Every event NAME the reopened log holds for `run_id`, in id order.
async fn durable_names(path: &str, run_id: &str) -> Vec<String> {
    names(&durable_rows(path, run_id).await)
}

/// EVIDENCE A STEP EXECUTED, not merely that a run began and ended.
///
/// Asserts a step-level row that names the DECLARED agent at the definition's own node, and the
/// completion of that same step. An empty graph mints a started row and a terminal row and neither
/// of these, which is exactly the inert shape this guards against.
fn assert_the_declared_agent_ran(rows: &[EventRow], run_id: &str) {
    let names = names(rows);
    let spawned: Vec<&EventRow> = rows
        .iter()
        .filter(|row| {
            row.name == "agent_spawned"
                && row.payload.get("agent_type").and_then(|v| v.as_str()) == Some(AGENT_TYPE)
        })
        .collect();
    assert_eq!(
        spawned.len(),
        1,
        "expected exactly one agent_spawned row naming {AGENT_TYPE} for {run_id}; log held {names:?}"
    );
    assert_eq!(
        spawned[0].step_key.as_deref(),
        Some(NODE_ID),
        "the step-level row is not the definition's own node for {run_id}"
    );
    assert!(
        rows.iter()
            .any(|row| row.name == "step_completed" && row.step_key.as_deref() == Some(NODE_ID)),
        "the declared agent's step never completed for {run_id}; log held {names:?}"
    );
}

/// THE ORACLE. The production entry point drives a real engine run, evidenced by a run-started row,
/// a terminal row, AND a step-level row naming the declared agent — rows only the emitter inside a
/// real engine step writes.
#[tokio::test]
async fn the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
    let settings_path = format!("{base}/settings.db");

    let (settings, audit) = declared_databases(&base, &settings_path).await;
    let emitter = Arc::new(EventEmitter::new(settings.clone(), 64));

    let minted = mint_and_record_root(&audit, RUN_ID, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the root capability");
    let admitted = admit_run(
        &audit,
        &minted.token,
        definition(),
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
    )
    .await
    .expect("the minted capability admits its own definition and scope");

    let report = run_admitted(
        &admitted,
        composition(
            settings.clone(),
            audit,
            emitter.clone(),
            &base,
            "solo",
            spawn_inputs(),
        ),
        CancelToken::new(),
    )
    .await
    .expect("assembly must not fail on infra");

    drop(emitter);
    drop(settings);
    let rows = durable_rows(&settings_path, RUN_ID).await;
    let names = names(&rows);

    assert_eq!(
        names.iter().filter(|name| *name == "run_started").count(),
        1,
        "expected exactly one run_started row; log held {names:?} (report status {:?}, error {:?})",
        report.status,
        report.error
    );
    assert_eq!(
        names
            .iter()
            .filter(|name| TERMINAL.contains(&name.as_str()))
            .count(),
        1,
        "expected exactly one terminal row; log held {names:?} (report status {:?}, error {:?})",
        report.status,
        report.error
    );

    // NON-VACUITY on the read path: an id nothing was admitted for must come back empty, so the
    // counts above cannot be satisfied by a reader that ignores its scope argument.
    assert!(
        durable_names(&settings_path, "no-such-run-id")
            .await
            .is_empty(),
        "the scoped read returned rows for a run id that never existed"
    );

    // WORK HAPPENED. The two counts above are satisfied by a run over an EMPTY graph, so they
    // cannot distinguish an executed workflow from an inert one; this can.
    assert_the_declared_agent_ran(&rows, RUN_ID);

    assert!(
        names.contains(&"workflow_completed".to_string()),
        "the run did not complete: {names:?} (report status {:?}, error {:?})",
        report.status,
        report.error
    );
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

    eprintln!("PRODUCTION COMPOSE durable log for {RUN_ID}: {names:?}");
}

/// CONCURRENT RUNS OVER ONE DATABASE BOTH COMPLETE, and each leaves its own rows.
///
/// The observable is EXECUTION, not shape: asserting that assembly accepts an emitter argument
/// would pass over an assembly that then ignored it. Event ids namespace on the generator alone, so
/// a second emitter over this database restarts the counter and the two runs collide on the log's
/// primary key — one run survives, the other dies on the constraint. Two runs against one database
/// is the normal working state, which is why this is the clause's own test rather than a variation
/// of the single-run one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_runs_over_one_database_complete_concurrently_and_each_leaves_its_own_rows() {
    const RUN_A: &str = "production-compose-run-a";
    const RUN_B: &str = "production-compose-run-b";

    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
    let settings_path = format!("{base}/settings.db");

    let (settings, audit) = declared_databases(&base, &settings_path).await;
    // THE shared emitter — the one thing the two runs hold in common besides the database.
    let emitter = Arc::new(EventEmitter::new(settings.clone(), 64));

    let mut admitted = Vec::new();
    for run_id in [RUN_A, RUN_B] {
        let minted =
            mint_and_record_root(&audit, run_id, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
                .await
                .expect("mint the root capability");
        admitted.push(
            admit_run(
                &audit,
                &minted.token,
                definition(),
                ARTIFACT,
                BRANCH,
                SNAPSHOT,
            )
            .await
            .expect("the minted capability admits its own definition and scope"),
        );
    }

    let (report_a, report_b) = tokio::join!(
        run_admitted(
            &admitted[0],
            composition(
                settings.clone(),
                audit.clone(),
                emitter.clone(),
                &base,
                "a",
                spawn_inputs(),
            ),
            CancelToken::new(),
        ),
        run_admitted(
            &admitted[1],
            composition(
                settings.clone(),
                audit.clone(),
                emitter.clone(),
                &base,
                "b",
                spawn_inputs(),
            ),
            CancelToken::new(),
        ),
    );

    let report_a = report_a.expect("run A must not fail on infra");
    let report_b = report_b.expect("run B must not fail on infra");
    assert_eq!(
        report_a.status,
        RunStatus::Completed,
        "{:?}",
        report_a.error
    );
    assert_eq!(
        report_b.status,
        RunStatus::Completed,
        "{:?}",
        report_b.error
    );

    drop(emitter);
    drop(settings);
    for run_id in [RUN_A, RUN_B] {
        let rows = durable_rows(&settings_path, run_id).await;
        let names = names(&rows);
        assert_eq!(
            names.iter().filter(|name| *name == "run_started").count(),
            1,
            "expected exactly one run_started row for {run_id}; log held {names:?}"
        );
        assert_eq!(
            names
                .iter()
                .filter(|name| TERMINAL.contains(&name.as_str()))
                .count(),
            1,
            "expected exactly one terminal row for {run_id}; log held {names:?}"
        );
        assert_the_declared_agent_ran(&rows, run_id);
        eprintln!("CONCURRENT COMPOSE durable log for {run_id}: {names:?}");
    }
}

/// A capability minted for one scope cannot be spent on another, so no proof exists to hand
/// assembly — the refusal happens BEFORE anything is composed, and the log stays empty.
#[tokio::test]
async fn a_foreign_scope_yields_no_proof_and_therefore_no_run() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
    let settings_path = format!("{base}/settings.db");
    let settings = SettingsDb::open(settings_path.as_str())
        .await
        .expect("open settings.db");
    drop(settings);
    let audit = AuditDb::open(format!("{base}/audit.db").as_str())
        .await
        .expect("open audit.db");

    let minted = mint_and_record_root(&audit, RUN_ID, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the root capability");

    let refused = admit_run(
        &audit,
        &minted.token,
        definition(),
        ARTIFACT,
        "some-other-branch",
        SNAPSHOT,
    )
    .await;
    assert!(
        refused.is_err(),
        "a capability spent outside its branch must not yield an assembly proof"
    );
    assert!(
        durable_names(&settings_path, RUN_ID).await.is_empty(),
        "a refused admission wrote run events"
    );
}
