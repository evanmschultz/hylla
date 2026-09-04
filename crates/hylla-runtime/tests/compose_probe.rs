//! D25-P1B probe: compose a REAL `hylla_workflow::Engine` over a REAL
//! `hylla_harness::WorkflowAgentSpawner` from the one crate that can name every
//! type, drive `Engine::run` on a one-agent definition whose argv is DECLARED in
//! `settings.db`, and READ BACK the promoted child audit run id out of `audit.db`.
//!
//! The oracle is the audit ROW, not the returned report: a run that completed
//! without promoting leaves no row. The unroutable-agent case is the negative
//! control — same composition, no promotion, no row — so the positive case cannot
//! pass by the read-back being unconditional.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use serde_json::json;
use time::OffsetDateTime;

use hylla_audit::AuditDb;
use hylla_harness::{
    AgentRoute, HarnessKind, RunDir, SpawnCredentials, SpawnEngine, ToolDef, UpstreamCommand,
    WorkflowAgentSpawner,
};
use hylla_runtime::routes::{load_base_policy, to_harness_profile};
use hylla_settings::{
    ApiAuthMode, HarnessProfile as DeclaredProfile, OutputMode as DeclaredOutputMode, SettingsDb,
};
use hylla_workflow::{
    CancelToken, DEFINITION_SCHEMA_VERSION, Engine, Event, EventEmitter, EventName, Graph, Inputs,
    Node, RetryPolicy, RunReport, RunSpec, RunStatus, StepCache, WorkflowDefinition,
};

/// The declared agent kind, the route key, and the audit `run_kind`.
const AGENT_TYPE: &str = "enrichment";
/// Workflow definition id = the audit row's `workflow_id`.
const WORKFLOW_ID: &str = "wf-compose-probe";
/// The single agent node id; the engine renders it as the root-scope step key.
const NODE_ID: &str = "solo";
/// The workflow run id (event-log scope key).
const RUN_ID: &str = "compose-probe-run";

/// The shipped sealed projection, resolved from the manifest (nextest gives no cwd).
fn enrichment_toml() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/lagom/enrichment.toml")
}

/// A live `tools/list` covering every tool the sealed ceiling keeps, each carrying
/// the full authority triple so the overlay compiler pins all five.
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
            Some("probe surface".into()),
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

/// The persisted v12 declaration: ONE `argv` whose program is an always-present
/// absolute binary, so the spawn needs no `PATH` (persisted `env` must be empty).
///
/// `config_dir` is minted through `RunDir` — `camino` is not a declared dep here and
/// `RunDir::new` is pure path arithmetic, so the type is never named.
fn declared(base: &str) -> DeclaredProfile {
    DeclaredProfile {
        name: "compose-probe".to_string(),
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

/// Compose Engine + WorkflowAgentSpawner over a real settings.db / audit.db under
/// `base`, and drive ONE run whose single agent node declares `node_agent_type`.
/// The route is always keyed [`AGENT_TYPE`], so a different node kind is unroutable.
async fn compose_and_run(base: &str, node_agent_type: &str) -> (RunReport, Vec<Event>, AuditDb) {
    let settings = SettingsDb::open(format!("{base}/settings.db").as_str())
        .await
        .expect("open settings.db");
    settings
        .harness_upsert(&declared(base))
        .await
        .expect("persist the declared harness row");
    let row = settings
        .harness_get("compose-probe")
        .await
        .expect("read the declared row")
        .expect("the row exists");
    let profile = to_harness_profile(&row).expect("declared row lowers to a spawnable tuple");

    // The sealed ceiling comes from the shipped projection, not a hand-built Policy.
    let base_policy = load_base_policy(enrichment_toml()).expect("sealed projection loads");

    let audit = AuditDb::open(format!("{base}/audit.db").as_str())
        .await
        .expect("open audit.db");

    let mut routes = HashMap::new();
    routes.insert(
        AGENT_TYPE.to_string(),
        AgentRoute {
            kind: HarnessKind::Claude,
            profile,
            task_text: "compose probe".into(),
            model: "probe-model".into(),
            agent_id: "agent-compose-probe".into(),
            base_policy,
            pin_tools: pin_tools(),
            upstream: UpstreamCommand {
                command: "hylla".into(),
                args: vec!["serve".into()],
                env: vec![],
            },
            bind_gdd_identity: false,
            credentials: SpawnCredentials::None,
            extra_seed_files: Vec::new(),
        },
    );
    let spawner =
        WorkflowAgentSpawner::new(routes, SpawnEngine::new(1), audit.clone(), base.to_string());

    // The emitter is the ONLY transport of the child audit id out of a run, so it is
    // also the probe's read path.
    let emitter = std::sync::Arc::new(EventEmitter::new(settings, 64));
    let engine = Engine::new(
        spawner,
        StepCache::new(format!("{base}/cache")),
        emitter.clone(),
        1,
        RetryPolicy::none(),
    );

    let spec = RunSpec {
        run_id: RUN_ID.to_string(),
        definition: WorkflowDefinition {
            id: WORKFLOW_ID.to_string(),
            name: "compose probe".to_string(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            graph: Graph {
                nodes: vec![Node::Agent {
                    id: NODE_ID.to_string(),
                    agent_type: node_agent_type.to_string(),
                    inputs: Inputs::new(),
                }],
                edges: Vec::new(),
            },
        },
        artifact_id: "github.com/hylla/compose-probe".to_string(),
        branch: "main".to_string(),
        snapshot: 7,
        hook_seed: 0,
    };

    let report = engine
        .run(spec, CancelToken::new())
        .await
        .expect("Engine::run must not fail on infra");
    let events = emitter
        .events_after(None, Some(RUN_ID), None)
        .await
        .expect("replay the run's event log")
        .items;
    (report, events, audit)
}

/// Every promotion event the run emitted, as `(step_key, audit_run_id)`.
fn promotions(events: &[Event]) -> Vec<(Option<String>, String)> {
    events
        .iter()
        .filter(|e| e.name == EventName::AgentPromotedToAudit)
        .map(|e| {
            (
                e.step_key.clone(),
                e.payload["audit_run_id"]
                    .as_str()
                    .expect("a promotion event carries the child audit run id")
                    .to_string(),
            )
        })
        .collect()
}

/// Every event name the run emitted, in order (failure context only).
fn names(events: &[Event]) -> Vec<String> {
    events.iter().map(|e| format!("{:?}", e.name)).collect()
}

#[tokio::test]
async fn engine_over_workflow_spawner_promotes_a_readable_audit_row() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8 tempdir").to_string();

    let (report, events, audit) = compose_and_run(&base, AGENT_TYPE).await;

    assert_eq!(
        report.status,
        RunStatus::Completed,
        "run did not complete: {:?}",
        report.error
    );

    let promoted = promotions(&events);
    assert_eq!(
        promoted.len(),
        1,
        "exactly one promotion event; saw {:?}",
        names(&events)
    );
    assert_eq!(promoted[0].0.as_deref(), Some(NODE_ID));
    let audit_id = promoted[0].1.clone();

    // THE ORACLE: the row is READ BACK out of audit.db BY THAT ID.
    let run = audit
        .run(&audit_id)
        .await
        .expect("query audit.db")
        .expect("the returned audit run id must name a real promoted row");
    assert_eq!(run.run_id, audit_id);
    assert_eq!(run.workflow_id.as_deref(), Some(WORKFLOW_ID));
    assert_eq!(run.step_key.as_deref(), Some(NODE_ID));
    assert_eq!(run.run_kind, AGENT_TYPE);
    assert_eq!(run.harness, "claude");
    assert_eq!(run.model, "probe-model");
    assert_eq!(run.agent_id, "agent-compose-probe");
    assert_eq!(run.outcome, "ok");
    assert_ne!(run.transcript_xxh64, "0", "a real transcript was hashed");

    // Positive control on the read path: a fabricated id must MISS, so the hit above
    // cannot be an unconditional Some.
    assert!(
        audit
            .run("no-such-audit-run-id")
            .await
            .expect("query audit.db")
            .is_none(),
        "the read-back path must miss on an unknown id"
    );

    eprintln!(
        "COMPOSE PROBE audit row: run_id={} workflow_id={:?} step_key={:?} run_kind={} harness={} model={} agent_id={} outcome={} started_ms={} ended_ms={:?} transcript_xxh64={} usage_json={} engine_output={} events={:?}",
        run.run_id,
        run.workflow_id,
        run.step_key,
        run.run_kind,
        run.harness,
        run.model,
        run.agent_id,
        run.outcome,
        run.started_ms,
        run.ended_ms,
        run.transcript_xxh64,
        run.usage_json,
        report.output,
        names(&events)
    );
}

/// NEGATIVE CONTROL — the same composition with an UNROUTABLE agent kind promotes
/// nothing, so the run fails, no promotion event is emitted, and `audit.db` holds no
/// row for the workflow. Without this, a read-back that could never go negative would
/// be indistinguishable from the positive case above.
#[tokio::test]
async fn an_unroutable_agent_promotes_nothing_and_leaves_no_audit_row() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = tmp.path().to_str().expect("utf8 tempdir").to_string();

    let (report, events, audit) = compose_and_run(&base, "not-a-declared-agent-kind").await;

    assert_eq!(
        report.status,
        RunStatus::Failed,
        "an unroutable agent must fail the run"
    );
    assert!(
        promotions(&events).is_empty(),
        "a pre-process refusal promotes nothing"
    );
    let runs = audit
        .runs_by_workflow(WORKFLOW_ID, None)
        .await
        .expect("query audit.db");
    assert!(
        runs.items.is_empty(),
        "audit.db must hold no row for a run that never promoted: {:?}",
        runs.items
    );

    eprintln!(
        "COMPOSE PROBE negative control: status={:?} error={:?} rows={} events={:?}",
        report.status,
        report.error,
        runs.items.len(),
        names(&events)
    );
}
