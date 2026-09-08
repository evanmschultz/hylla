//! The PRODUCTION assembly entry point, driven end to end from persisted declarations.
//!
//! THE ORACLE IS THE DURABLE EVENT LOG, read back out of a REOPENED `settings.db`. A returned
//! report is the entry point's own claim about itself; the rows are written only by the emitter a
//! real engine step drives, so an entry point that assembles and reports success without running
//! anything leaves the log empty and cannot pass here.
//!
//! Every path is explicit and tempdir-rooted: nothing on this test's route may reach the operator's
//! real settings, audit or run state.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::json;
use time::OffsetDateTime;

use hylla_audit::AuditDb;
use hylla_harness::{RunDir, SpawnCredentials, ToolDef};
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::routes::SpawnInputs;
use hylla_runtime::run::{RunComposition, admit_run, run_admitted};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, SettingsDb,
};
use hylla_workflow::{
    CancelToken, DEFINITION_SCHEMA_VERSION, Graph, Inputs, Node, RetryPolicy, RunStatus,
    WorkflowDefinition,
};

/// The declared agent kind: the route key AND the definition's node kind.
const AGENT_TYPE: &str = "enrichment";
/// The persisted harness profile key.
const PROFILE: &str = "production-compose";
/// The workflow definition id — also the capability's granted ancestry element.
const WORKFLOW_ID: &str = "wf-production-compose";
/// The admitted run id, and therefore the event log's scope key.
const RUN_ID: &str = "production-compose-run";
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
                id: "solo".to_string(),
                agent_type: AGENT_TYPE.to_string(),
                inputs: Inputs::new(),
            }],
            edges: Vec::new(),
        },
    }
}

fn composition(
    settings: SettingsDb,
    audit: AuditDb,
    base: &str,
    inputs: HashMap<String, SpawnInputs>,
) -> RunComposition {
    RunComposition {
        settings,
        audit,
        policy_root: policy_root(),
        run_root: format!("{base}/runs"),
        step_cache_root: PathBuf::from(format!("{base}/cache")),
        spawn_inputs: inputs,
        step_concurrency: 1,
        spawn_concurrency: 1,
        event_capacity: 64,
        hook_seed: 0,
        retry: RetryPolicy::none(),
    }
}

/// Wire names of the three terminal dispositions. A run that reached ANY of them ran; a run that
/// was never driven reached none.
const TERMINAL: [&str; 3] = ["workflow_completed", "run_failed", "run_cancelled"];

/// Every event NAME the reopened log holds for `run_id`, in id order.
///
/// Reopened rather than read through the emitter the run used: the property is that the rows are
/// DURABLE, and a handle that did the writing cannot distinguish a persisted row from a cached one.
async fn durable_names(path: &str, run_id: &str) -> Vec<String> {
    let db = SettingsDb::open(path).await.expect("reopen settings.db");
    db.events_after(None, Some(run_id), None)
        .await
        .expect("replay the durable event log")
        .items
        .into_iter()
        .map(|row| row.name)
        .collect()
}

/// THE ORACLE. The production entry point drives a real engine run, evidenced by a run-started row
/// and a terminal row that only the emitter inside a real engine step writes.
#[tokio::test]
async fn the_production_entry_point_leaves_a_started_and_a_terminal_row_in_the_durable_log() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8 tempdir").to_string();
    let settings_path = format!("{base}/settings.db");

    let settings = SettingsDb::open(settings_path.as_str())
        .await
        .expect("open settings.db");
    settings
        .harness_upsert(&declared_profile(&base))
        .await
        .expect("persist the declared harness row");
    settings
        .routes_set(&declared_route())
        .await
        .expect("persist the declared route row");
    let audit = AuditDb::open(format!("{base}/audit.db").as_str())
        .await
        .expect("open audit.db");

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

    let report = run_admitted(
        &admitted,
        composition(settings.clone(), audit, &base, inputs),
        CancelToken::new(),
    )
    .await
    .expect("assembly must not fail on infra");

    drop(settings);
    let names = durable_names(&settings_path, RUN_ID).await;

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

    // The run genuinely executed its declared agent rather than terminating some other way — a
    // sharper reading of the same durable rows, so the oracle stays the log.
    assert!(
        names.contains(&"workflow_completed".to_string()),
        "the run did not complete: {names:?} (report status {:?}, error {:?})",
        report.status,
        report.error
    );
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

    eprintln!("PRODUCTION COMPOSE durable log for {RUN_ID}: {names:?}");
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
