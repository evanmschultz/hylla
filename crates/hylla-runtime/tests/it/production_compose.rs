//! The PRODUCTION assembly entry point, driven end to end from persisted declarations.
//!
//! THE ORACLE RESTS ON THE PROMOTED `audit.db` RUN, not on the event log alone. The emitter is
//! handed to assembly, so every lifecycle row is within assembly's own reach and an oracle reading
//! those rows would be trusting evidence the code under test produces. The promoted run is written
//! inside the SPAWNER, and the drive leg is handed no audit handle to write one with:
//! `RunComposition` carries no audit field, `run_admitted` takes no `AuditDb`, and the spawner
//! keeps its own handle private. The residual is that this crate still depends on `hylla-audit`
//! for admission, so code inside it can open a database of its own.
//!
//! The event log stays part of the evidence, layered: a started row, a terminal row, and a
//! STEP-LEVEL row naming the DECLARED agent at the definition's own node — because a run over an
//! empty graph mints a started and a terminal row having executed nothing.
//!
//! Every path is explicit and tempdir-rooted: nothing on this test's route may reach the operator's
//! real settings, audit or run state.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use serde_json::json;
use time::OffsetDateTime;

use hylla_audit::{AuditDb, RunMeta};
use hylla_harness::{RunDir, ToolDef};
use hylla_runtime::RuntimeError;
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::routes::RouteInputs;
use hylla_runtime::run::{
    AdmittedRun, RunComposition, SpawnerComposition, admit_run, resolve_spawner, run_admitted,
};
use hylla_runtime::step::render_step_prompts;
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, EventRow, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, ProfileName, SettingsDb,
};
use hylla_workflow::{
    CancelToken, DEFINITION_SCHEMA_VERSION, EventEmitter, Graph, Inputs, Node, PromptKey,
    RetryPolicy, RunStatus, WorkflowDefinition,
};

/// The declared agent kind: the route key AND the definition's node kind.
const AGENT_TYPE: &str = "enrichment";
/// A kind NO persisted route declares, so a definition naming it never reaches the spawner.
const UNROUTABLE_AGENT_TYPE: &str = "not-a-declared-agent-kind";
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
/// The prompt group the definition's step declares its key under.
const PROMPT_GROUP: &str = "production-compose-prompts";
/// The step's declared task body.
const PROMPT_BODY: &str = "production compose";
/// The route's declared model, stamped onto the promoted audit run.
const MODEL: &str = "compose-model";
/// The route's declared harness, lowered to this audit label by the spawner.
const HARNESS: &str = "claude";

/// The one `audit.db` under a test's tempdir. Named once so the run and the fresh reader cannot
/// drift onto different files and read each other's silence as evidence.
fn audit_path(base: &str) -> String {
    format!("{base}/audit.db")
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
    }
}

/// The deny set vouching the stub program above.
const STUB_FLOOR: &str = "claude-stub-floor";

/// Declares [`STUB_FLOOR`] in `settings.db`.
///
/// The SHIPPED floor vouches `claude` and nothing else, which is the vouch gate working: a probe
/// substituting its own binary declares its own floor rather than widening the shipped one.
async fn declare_stub_floor(settings: &SettingsDb) {
    settings
        .deny_set_set(
            STUB_FLOOR,
            r#"{"deny":["Bash"],"argv_allow":["/bin/echo","--model"]}"#,
        )
        .await
        .expect("declare the stub floor");
}

/// The persisted route declaration the entry point resolves — nothing about it is hand-passed to
/// assembly, which is what makes this a production route resolution rather than a fixture.
fn declared_route() -> AgentRouteRow {
    AgentRouteRow {
        agent_type: AGENT_TYPE.to_string(),
        kind: HARNESS.to_string(),
        profile_name: Some(PROFILE.to_string()),
        model: MODEL.to_string(),
        base_policy_ref: "enrichment".to_string(),
        upstream_command: "hylla".to_string(),
        upstream_args: vec!["serve".to_string()],
        upstream_env_names: Vec::new(),
        updated_at: OffsetDateTime::UNIX_EPOCH,
        deny_set_ref: Some(STUB_FLOOR.to_string()),
        effort: None,
        max_turns: None,
    }
}

/// One agent node of `agent_type`. Parametrised because the routable and unroutable cases must
/// differ in the node kind ALONE — every other declaration stays byte-identical, so a difference in
/// outcome is attributable to routability and to nothing else.
fn definition_for(agent_type: &str) -> WorkflowDefinition {
    WorkflowDefinition {
        id: WORKFLOW_ID.to_string(),
        name: "production compose".to_string(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
        graph: Graph {
            nodes: vec![Node::Agent {
                id: NODE_ID.to_string(),
                agent_type: agent_type.to_string(),
                prompt: PromptKey::new(PROMPT_GROUP, AGENT_TYPE, "summarize"),
                inputs: Inputs::new(),
                gate: None,
                for_each: None,
            }],
            edges: Vec::new(),
        },
    }
}

/// One agent node whose kind is the declared route key.
fn definition() -> WorkflowDefinition {
    definition_for(AGENT_TYPE)
}

/// WHAT TWO CONCURRENT COMPOSITIONS SHARE, stated exactly so a failure there is attributed to the
/// right thing: the `settings` handle, the MUTATING `audit` handle, and the `emitter`. `slot` is
/// what separates them — the run tree and the step cache, and nothing else. The emitter is the
/// subject of the concurrency clause, but it is NOT the only shared mutable state, so a collision
/// on the audit or settings side is a distinct fault rather than evidence about emitter ownership.
///
/// The audit handle reaches the spawner and stops there: the value handed to `run_admitted` has no
/// route back to it.
async fn composition(
    admitted: &AdmittedRun,
    settings: SettingsDb,
    audit: AuditDb,
    emitter: Arc<EventEmitter>,
    base: &str,
    slot: &str,
    inputs: HashMap<String, RouteInputs>,
) -> RunComposition {
    let prompts = render_step_prompts(&settings, admitted.definition())
        .await
        .expect("the declared prompt renders");
    let spawner = resolve_spawner(
        admitted,
        SpawnerComposition {
            settings,
            prompts,
            audit,
            run_root: format!("{base}/runs-{slot}"),
            route_inputs: inputs,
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
    .expect("the persisted routes resolve");
    RunComposition {
        spawner,
        step_cache_root: PathBuf::from(format!("{base}/cache-{slot}")),
        step_concurrency: 1,
        emitter,
        hook_seed: 0,
        retry: RetryPolicy::none(),
    }
}

/// The caller-owned per-route half of the declared route.
fn spawn_inputs() -> HashMap<String, RouteInputs> {
    let mut inputs = HashMap::new();
    inputs.insert(
        AGENT_TYPE.to_string(),
        RouteInputs {
            pin_tools: pin_tools(),
            bind_gdd_identity: false,
            extra_seed_files: Vec::new(),
            driver: None,
        },
    );
    inputs
}

/// One open `settings.db` carrying the declarations and the step's prompt, plus a matching
/// `audit.db`.
async fn declared_databases(base: &str, settings_path: &str) -> (SettingsDb, AuditDb) {
    let settings = SettingsDb::open(settings_path)
        .await
        .expect("open settings.db");
    let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group");
    settings
        .group_create(&group)
        .await
        .expect("register the prompt group");
    settings
        .prompt_upsert(&[], &group, AGENT_TYPE, "summarize", PROMPT_BODY)
        .await
        .expect("persist the step's prompt body");
    settings
        .harness_upsert(&declared_profile(base))
        .await
        .expect("persist the declared harness row");
    declare_stub_floor(&settings).await;
    settings
        .routes_set(&declared_route())
        .await
        .expect("persist the declared route row");
    let audit = AuditDb::open(
        audit_path(base).as_str(),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");
    (settings, audit)
}

/// Every promoted `audit.db` run the workflow OWNS, by name, through a FRESH handle.
///
/// The one read both the positive case and the unroutable negative control go through. A
/// fabricated-id miss shows only that the READER honours its argument; asking the workflow what it
/// owns is what can show the WRITER never ran.
async fn promoted_runs_for_workflow(base: &str, workflow_id: &str) -> Vec<RunMeta> {
    AuditDb::open(
        audit_path(base).as_str(),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("reopen audit.db")
    .runs_by_workflow(workflow_id, None)
    .await
    .expect("list the workflow's promoted runs")
    .items
}

/// Run ids only — assertion context, never the subject.
fn run_ids(runs: &[RunMeta]) -> Vec<String> {
    runs.iter().map(|run| run.run_id.clone()).collect()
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

/// The child audit id THIS run's step promoted, read off the run-scoped log.
///
/// The promoted `audit.db` row carries the DEFINITION id and the step key but NO workflow-run
/// column, so a definition driven twice against one database yields two indistinguishable rows.
/// This event is the only per-run pointer to the child, which is what makes a per-run assertion
/// expressible at all.
fn promoted_audit_run_id(rows: &[EventRow]) -> String {
    let promoted: Vec<&EventRow> = rows
        .iter()
        .filter(|row| {
            row.name == "agent_promoted_to_audit" && row.step_key.as_deref() == Some(NODE_ID)
        })
        .collect();
    assert_eq!(
        promoted.len(),
        1,
        "expected exactly one agent_promoted_to_audit row at {NODE_ID}; log held {:?}",
        names(rows)
    );
    let audit_run_id = promoted[0]
        .payload
        .get("audit_run_id")
        .and_then(|value| value.as_str())
        .expect("the promotion row carries no audit_run_id")
        .to_string();
    assert!(
        !audit_run_id.is_empty(),
        "the promotion row carries an empty audit_run_id"
    );
    audit_run_id
}

/// THE PROMOTED AUDIT RUN FOR THE DECLARED AGENT — evidence the drive leg holds no capability to
/// write.
///
/// Every row `assert_the_declared_agent_ran` reads comes out of the emitter the CALLER hands
/// assembly, so assembly can mint all of them without delegating anything; they establish shape,
/// never delegation. This record is written in the spawner's promote leg, and `run_admitted`
/// receives no `AuditDb` and no field bearing one — the write is a compile error there rather than
/// an unasserted possibility. Residual: `hylla-runtime` keeps its `hylla-audit` edge for admission,
/// so `AuditDb::open` stays callable from inside the crate.
///
/// The pointer hop through the event log is emitter-written and forgeable in isolation; it buys a
/// forger nothing, because the id it names still has to resolve to a real promoted run whose own
/// step, agent kind, owning definition, identity, harness and model match the declaration.
///
/// Read through a FRESH handle: the handle assembly ran on cannot distinguish a durable row from a
/// cached one.
async fn assert_the_declared_agent_was_promoted(rows: &[EventRow], run_id: &str, base: &str) {
    let audit_run_id = promoted_audit_run_id(rows);

    let db = AuditDb::open(
        audit_path(base).as_str(),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("reopen audit.db");
    let meta = db
        .run(&audit_run_id)
        .await
        .expect("read the promoted run")
        .unwrap_or_else(|| {
            panic!(
                "no promoted audit run {audit_run_id} for {run_id}: the spawner was never reached"
            )
        });

    assert_eq!(
        meta.step_key.as_deref(),
        Some(NODE_ID),
        "the promoted run is not the definition's own node for {run_id}"
    );
    assert_eq!(
        meta.run_kind, AGENT_TYPE,
        "the promoted run is not the declared agent kind for {run_id}"
    );
    assert_eq!(
        meta.workflow_id.as_deref(),
        Some(WORKFLOW_ID),
        "the promoted run is not owned by the admitted definition for {run_id}"
    );
    assert!(
        !meta.agent_id.is_empty(),
        "the promoted run carries no agent identity for {run_id}"
    );
    assert_eq!(
        meta.harness, HARNESS,
        "the promoted run names a harness the route never declared for {run_id}"
    );
    assert_eq!(
        meta.model, MODEL,
        "the promoted run names a model the route never declared for {run_id}"
    );
    assert_eq!(
        meta.outcome, "ok",
        "the declared agent did not reach a successful terminal disposition for {run_id}"
    );
    // Provenance of the promoted stream: a fixed-width xxHash64 the promote leg computes over the
    // real transcript bytes.
    assert_eq!(
        meta.transcript_xxh64.len(),
        16,
        "the promoted run carries no transcript digest for {run_id}: {:?}",
        meta.transcript_xxh64
    );
    assert!(
        matches!(meta.ended_ms, Some(ended) if ended >= meta.started_ms),
        "the promoted run never recorded a coherent end for {run_id}: {:?}..{:?}",
        meta.started_ms,
        meta.ended_ms
    );

    // NON-VACUITY on the audit read: an id nothing promoted must come back absent, so the lookup
    // above cannot be satisfied by a reader that ignores its argument.
    assert!(
        db.run(&format!("{audit_run_id}-never-promoted"))
            .await
            .expect("read a run id that was never promoted")
            .is_none(),
        "the audit read returned a run for an id that never existed"
    );

    eprintln!("PROMOTED AUDIT RUN for {run_id} at {NODE_ID}: {audit_run_id}");
}

mod real_program {
    use super::*;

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

        let minted =
            mint_and_record_root(&audit, RUN_ID, WORKFLOW_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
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
                &admitted,
                settings.clone(),
                audit,
                emitter.clone(),
                &base,
                "solo",
                spawn_inputs(),
            )
            .await,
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

        // WORK WAS DELEGATED. Every row asserted so far is emitter-written and therefore within
        // assembly's own reach; the promoted audit run is not.
        assert_the_declared_agent_was_promoted(&rows, RUN_ID, &base).await;

        // THE PAIRED POSITIVE for `an_unroutable_agent_promotes_nothing_and_leaves_no_audit_run`. Same
        // read, same workflow id, opposite expectation: without this, an empty result there is equally
        // explained by a query that can never return anything.
        let promoted = promoted_runs_for_workflow(&base, WORKFLOW_ID).await;
        assert_eq!(
            promoted.len(),
            1,
            "expected exactly one promoted audit run owned by {WORKFLOW_ID}; saw {:?}",
            run_ids(&promoted)
        );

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
        // The emitter under test. Shared alongside the settings and audit handles — see `composition`
        // for the full shared set and what `slot` actually separates.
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

        // Resolved before the join so the two runs overlap on the DRIVE leg, which is the subject,
        // rather than on route resolution.
        let composition_a = composition(
            &admitted[0],
            settings.clone(),
            audit.clone(),
            emitter.clone(),
            &base,
            "a",
            spawn_inputs(),
        )
        .await;
        let composition_b = composition(
            &admitted[1],
            settings.clone(),
            audit.clone(),
            emitter.clone(),
            &base,
            "b",
            spawn_inputs(),
        )
        .await;

        let (report_a, report_b) = tokio::join!(
            run_admitted(&admitted[0], composition_a, CancelToken::new()),
            run_admitted(&admitted[1], composition_b, CancelToken::new()),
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
        drop(audit);
        let mut promoted_ids: Vec<String> = Vec::new();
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
            assert_the_declared_agent_was_promoted(&rows, run_id, &base).await;
            promoted_ids.push(promoted_audit_run_id(&rows));
            eprintln!("CONCURRENT COMPOSE durable log for {run_id}: {names:?}");
        }
        // Each run promoted its OWN child: one shared audit database must not let two runs' evidence
        // collapse onto a single record.
        assert_ne!(
            promoted_ids[0], promoted_ids[1],
            "the two runs promoted the same audit run: {promoted_ids:?}"
        );
    }
}

/// AN UNROUTABLE AGENT PROMOTES NOTHING — the discriminating negative control for the whole
/// promoted-row oracle family.
///
/// Same entry point, same persisted declarations, one difference: the definition's only node names
/// a kind no route declares, so no spawner is built — the refusal names the step and the kind —
/// and no run is driven. The audit read is asserted FIRST because it is the strongest: a routable
/// kind here leaves a real row and that assertion is what disagrees.
#[tokio::test]
async fn an_unroutable_agent_promotes_nothing_and_leaves_no_audit_run() {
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
        definition_for(UNROUTABLE_AGENT_TYPE),
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
    )
    .await
    .expect("admission binds a SCOPE and never inspects node kinds");

    let prompts = render_step_prompts(&settings, admitted.definition())
        .await
        .expect("the declared prompt renders");
    let refused = resolve_spawner(
        &admitted,
        SpawnerComposition {
            settings: settings.clone(),
            prompts,
            audit,
            run_root: format!("{base}/runs-unroutable"),
            route_inputs: spawn_inputs(),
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
    .err()
    .expect("a step no route declares must be refused before a spawner exists");

    drop(emitter);
    drop(settings);

    let promoted = promoted_runs_for_workflow(&base, WORKFLOW_ID).await;
    assert!(
        promoted.is_empty(),
        "audit.db owns a run for a workflow whose only agent was never routed: {:?}",
        run_ids(&promoted)
    );

    let rows = durable_rows(&settings_path, RUN_ID).await;
    assert!(
        rows.is_empty(),
        "a run was driven for a step with nothing to spawn through: {:?}",
        names(&rows)
    );
    assert!(
        matches!(
            &refused,
            RuntimeError::UnroutedStep { step, agent_type }
                if step == NODE_ID && agent_type == UNROUTABLE_AGENT_TYPE
        ),
        "the refusal must name the step and its kind: {refused:?}"
    );

    eprintln!("UNROUTABLE COMPOSE for {RUN_ID}: refused={refused} promoted_runs=0 log=[]");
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
    let audit = AuditDb::open(
        format!("{base}/audit.db").as_str(),
        hylla_test_support::shipped_lock_policy(),
    )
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
