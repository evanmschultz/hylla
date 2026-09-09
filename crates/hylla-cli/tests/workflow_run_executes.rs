//! Integration test: drives the REAL `hylla` binary through `workflow run` and
//! JOINS what the command REPORTS to what the durable log CARRIES.
//!
//! THE JOIN IS THE OBSERVABLE. Neither half discriminates alone — a fabricated
//! report leaves the settings event log empty, and rows filed under an id the
//! operator is never told is unusable — so the property is that the run id the
//! command's own JSON names has a start row and a terminal row in `settings.db`,
//! and that the reported disposition is the one that terminal row records.
//!
//! Driving the shipped binary is the narrowest instrument that can see this: the
//! claim is about what the COMMAND does, and the log is read after the process
//! exits, so nothing here can be satisfied by a handler's return value. It runs in
//! the normal cargo suite — no browser, no port, no devserver (the executed
//! precedent is `serve_audit_wired.rs`).
//!
//! HERMETIC BY PIN. Every run gets a `--config` file pinning `data_dir` and the
//! lagom policy root into a tempdir, and `HYLLA_DATA_DIR` is asserted UNSET rather
//! than forced: a spawned `hylla` without that pin opens the developer's REAL
//! settings db, which has already migrated real state once in this repo.

use std::process::{Command, Output};

use hylla_audit::AuditDb;
use hylla_runtime::admission::{MintedCapability, mint_and_record_root};
use hylla_settings::{AgentRouteRow, EventRow, SettingsDb};
use hylla_workflow::{DEFINITION_SCHEMA_VERSION, Graph, Inputs, Node, WorkflowDefinition};

/// The declared workflow, and — because `capability mint` keys a root admission
/// by the workflow id — the run id every event row must carry. Deliberately
/// implausible as a compiled default, so a report naming it could not have
/// invented it.
const WF_ID: &str = "wf-run-executes-6b21";
const ARTIFACT: &str = "github.com/hylla/never-a-default-artifact";
const BRANCH: &str = "operator/typed-this-branch-3b90";
const SNAPSHOT: i64 = 271_828_182;
/// Passed as `--hook-seed`. No default exists, so this value is the operator's.
const HOOK_SEED: &str = "8675309";

/// The agent kind the declared definition names. Nothing routes it in the oracle
/// arm, which is why that run's terminal disposition is a failure — an honest one:
/// with no route declared there is nothing to spawn, and refusing to invent one is
/// the rule this whole leg exists to keep.
const AGENT_TYPE: &str = "run-executes-agent";

/// The `agent_routes` key the guard arm persists and supplies NO spawn inputs for.
const UNSUPPLIED_ROUTE: &str = "declared-but-unsupplied-6b21";

/// A sandbox plus the `--config` file that pins every path into it.
struct Sandbox {
    dir: tempfile::TempDir,
    config: String,
}

impl Sandbox {
    /// Asserts hermeticity, then writes the pinned config and creates the data
    /// root the two dbs live under.
    fn new() -> Self {
        assert!(
            std::env::var_os("HYLLA_DATA_DIR").is_none(),
            "HYLLA_DATA_DIR must be unset for this test to be hermetic"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        let state = dir.path().join("state");
        std::fs::create_dir_all(&state).expect("create the data root");
        let config = dir.path().join("hylla.toml");
        std::fs::write(
            &config,
            format!(
                "data_dir = {:?}\n[lagom]\npolicy_root = {:?}\n",
                state.to_str().expect("utf8 tempdir"),
                dir.path().join("policies").to_str().expect("utf8 tempdir"),
            ),
        )
        .expect("write the pinned config");
        Self {
            config: config.to_str().expect("utf8 tempdir").to_owned(),
            dir,
        }
    }

    fn state(&self) -> std::path::PathBuf {
        self.dir.path().join("state")
    }

    fn settings_path(&self) -> String {
        self.state()
            .join("settings.db")
            .to_str()
            .expect("utf8 tempdir")
            .to_owned()
    }

    async fn settings(&self) -> SettingsDb {
        SettingsDb::open(self.settings_path().as_str())
            .await
            .expect("open the real settings.db")
    }

    async fn audit(&self) -> AuditDb {
        AuditDb::open(
            self.state()
                .join("audit.db")
                .to_str()
                .expect("utf8 tempdir"),
        )
        .await
        .expect("open the real audit.db")
    }

    /// Runs the SHIPPED binary with the pinned config and `--json`.
    fn run_workflow(&self, capability: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_hylla"))
            .args([
                "--config",
                &self.config,
                "--json",
                "workflow",
                "run",
                WF_ID,
                "--artifact-id",
                ARTIFACT,
                "--branch",
                BRANCH,
                "--snapshot",
                &SNAPSHOT.to_string(),
                "--capability",
                capability,
                "--hook-seed",
                HOOK_SEED,
            ])
            .output()
            .expect("spawn the hylla binary")
    }
}

/// A declaration that passes every write gate, so a later outcome is attributable
/// to the run leg and not to a fixture that never validated.
fn declared() -> WorkflowDefinition {
    WorkflowDefinition {
        id: WF_ID.to_owned(),
        name: "Run Executes".to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        graph: Graph {
            nodes: vec![Node::Agent {
                id: "only".into(),
                agent_type: AGENT_TYPE.into(),
                inputs: Inputs::new(),
            }],
            edges: vec![],
        },
    }
}

/// Mints the ONE root capability every arm presents, keyed to [`WF_ID`] exactly as
/// `hylla capability mint` keys it — so the run id is known before the command
/// runs and the report cannot be graded against an id it chose itself.
async fn mint(sandbox: &Sandbox) -> MintedCapability {
    let audit = sandbox.audit().await;
    let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
        .await
        .expect("mint and record the grant the run is admitted under");
    assert_eq!(minted.record.workflow_run_id, WF_ID);
    minted
}

/// Every workflow event the log holds for `run_id`, cursor-drained (no limit, so
/// nothing is silently capped away).
async fn events_for(sandbox: &Sandbox, run_id: &str) -> Vec<EventRow> {
    if !sandbox.state().join("settings.db").is_file() {
        return Vec::new();
    }
    let listing = sandbox
        .settings()
        .await
        .events_after(None, Some(run_id), None)
        .await
        .expect("read the workflow event log");
    assert!(!listing.truncated, "a limit-less read is never truncated");
    listing.items
}

/// The ONE terminal event name a disposition may be recorded as. Exhaustive and
/// wildcard-free: a disposition added upstream must fail to compile here rather
/// than silently matching whichever arm a catch-all picked.
fn terminal_event_for(status: &str) -> &'static str {
    match status {
        "completed" => "workflow_completed",
        "failed" => "run_failed",
        "cancelled" => "run_cancelled",
        other => panic!("the report named a disposition outside the terminal set: {other:?}"),
    }
}

/// Parses the command's own `--json` report off stdout, failing with both streams
/// so a refusal is diagnosable rather than an opaque parse error.
fn report(output: &Output) -> serde_json::Value {
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout is utf8");
    let stderr = String::from_utf8(output.stderr.clone()).expect("stderr is utf8");
    assert!(
        output.status.success(),
        "the command failed: stdout={stdout:?} stderr={stderr:?}"
    );
    serde_json::from_str(&stdout)
        .unwrap_or_else(|err| panic!("stdout is not the JSON report ({err}): {stdout:?}"))
}

/// THE ORACLE. The run id the shipped command's own JSON report names carries a
/// START row and exactly ONE TERMINAL row in `settings.db`, and the disposition
/// the report names is the one that terminal row records.
///
/// Neither half alone discriminates, which is why both are asserted against ONE
/// id read out of the report: a handler that resolved the declaration and returned
/// it — the state before this droplet — reports an identity with an EMPTY log, and
/// rows under an id the operator never sees cannot be joined to anything.
///
/// The disposition here is a failure, and that is the honest outcome: no route is
/// declared, so the single agent step has nothing to spawn. What is being graded
/// is that the run was DRIVEN to a terminal state and durably recorded, not which
/// terminal state a route-less corpus reaches.
#[tokio::test]
async fn workflow_run_drives_the_admitted_run_and_the_log_carries_the_reported_id() {
    let sandbox = Sandbox::new();
    declared()
        .persist(&sandbox.settings().await)
        .await
        .expect("declare the workflow");
    let minted = mint(&sandbox).await;

    let output = sandbox.run_workflow(&minted.token);
    let json = report(&output);

    assert_eq!(json["kind"], "Workflow");
    assert_eq!(json["workflow_id"], WF_ID);
    let run_id = json["run_id"]
        .as_str()
        .unwrap_or_else(|| panic!("the report names no run id: {json}"));
    assert_eq!(
        run_id, minted.record.workflow_run_id,
        "the reported id is the ADMITTED run id, not one the command chose"
    );
    let status = json["status"]
        .as_str()
        .unwrap_or_else(|| panic!("the report names no disposition: {json}"));
    let expected_terminal = terminal_event_for(status);

    // THE JOIN: the log is read AFTER the process exited, keyed by the id the
    // report handed back.
    let events = events_for(&sandbox, run_id).await;
    let names: Vec<&str> = events.iter().map(|row| row.name.as_str()).collect();
    assert!(
        names.contains(&"run_started"),
        "no start row for the reported run: {names:?}"
    );
    let terminals: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| matches!(*name, "workflow_completed" | "run_failed" | "run_cancelled"))
        .collect();
    assert_eq!(
        terminals,
        vec![expected_terminal],
        "exactly one terminal row, and it must record the reported disposition {status:?}: \
         {names:?}"
    );
    for row in &events {
        assert_eq!(row.run_id.as_deref(), Some(run_id));
    }

    // SECRET-CLASS: the presented capability reaches no operator-facing stream.
    let streams = format!(
        "{} {}",
        String::from_utf8(output.stdout).expect("stdout is utf8"),
        String::from_utf8(output.stderr).expect("stderr is utf8"),
    );
    assert!(streams.contains(WF_ID), "vacuous streams: {streams:?}");
    assert!(
        !streams.contains(&minted.token),
        "the presented capability leaked: {streams:?}"
    );
}

/// GUARD. A route DECLARED in `settings.db` for which no spawn-scoped half is
/// supplied is a fail-loud refusal NAMING the key, and NO run is driven.
///
/// Synthesizing that half — prompt text, agent identity, live tool schemas,
/// credentials — would spawn an agent under a declaration nobody wrote, which is
/// the compiled-in policy HYLLA §1 forbids. Refusing is the only alternative, so
/// the guard can only ever say NO.
///
/// The oracle arm above is the discriminator: it has no persisted route and is
/// unaffected, so a spawn table pre-populated with synthesized entries would drive
/// a run HERE while leaving that arm green.
#[tokio::test]
async fn a_declared_route_with_no_spawn_inputs_refuses_by_name_and_drives_nothing() {
    let sandbox = Sandbox::new();
    let settings = sandbox.settings().await;
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    settings
        .seed_default_harness_profiles()
        .await
        .expect("seed the referent profiles");
    let referent = settings
        .harness_get("omp")
        .await
        .expect("read the referent row")
        .expect("the omp default ships");
    settings
        .routes_set(&AgentRouteRow {
            agent_type: UNSUPPLIED_ROUTE.to_owned(),
            kind: "omp".to_owned(),
            profile_name: referent.name.clone(),
            model: "declared-run-executes-model".to_owned(),
            base_policy_ref: "packaging/lagom/enrichment.toml".to_owned(),
            upstream_command: "declared-upstream".to_owned(),
            upstream_args: vec!["serve".to_owned()],
            upstream_env_names: Vec::new(),
            // The repo re-stamps this on write; borrowed off a real row so the
            // fixture needs no clock of its own.
            updated_at: referent.updated_at,
            deny_set_ref: None,
        })
        .await
        .expect("declare the route");
    drop(settings);
    let minted = mint(&sandbox).await;

    let output = sandbox.run_workflow(&minted.token);

    let stderr = String::from_utf8(output.stderr).expect("stderr is utf8");
    assert!(
        !output.status.success(),
        "an unsupplied route must fail loud: {stderr:?}"
    );
    assert!(
        stderr.contains(UNSUPPLIED_ROUTE),
        "the refusal does not name the agent type it could not supply: {stderr:?}"
    );
    assert!(
        stderr.contains("spawn inputs"),
        "the refusal does not say what was missing: {stderr:?}"
    );
    assert!(
        events_for(&sandbox, WF_ID).await.is_empty(),
        "a run was driven despite the refusal"
    );
    assert!(
        !stderr.contains(&minted.token),
        "the presented capability leaked: {stderr:?}"
    );
}

/// GUARD. A capability nobody minted is refused, and refused BEFORE anything is
/// composed, spawned, or written outside `audit.db`.
///
/// The ORDERING observable is the settings db FILE. `open_settings_db` creates it
/// (parent directory included) on a fresh install, so an admission moved after
/// that open leaves the file behind — and the refusal arm runs before this test
/// creates one, so its absence is exactly the ordering claim. The empty event log
/// is the second half: nothing was driven.
///
/// The POSITIVE CONTROL runs afterwards on the SAME sandbox and the SAME audit
/// row: a guard that refused everything would satisfy the refusal and fail here.
#[tokio::test]
async fn an_unadmitted_capability_refuses_before_settings_is_opened_or_anything_is_driven() {
    let sandbox = Sandbox::new();
    // Minted FIRST, so audit.db holds a real grant and the refusal cannot be an
    // artefact of an empty store. The workflow is deliberately NOT declared yet.
    let minted = mint(&sandbox).await;
    let never_minted = "00000000-0000-4000-8000-000000000000";
    assert_ne!(never_minted, minted.token);
    assert!(
        !sandbox.state().join("settings.db").exists(),
        "the fixture must start with no settings.db, or the ordering claim is vacuous"
    );

    let output = sandbox.run_workflow(never_minted);

    let stderr = String::from_utf8(output.stderr).expect("stderr is utf8");
    assert!(
        !output.status.success(),
        "a capability nobody minted must be refused: {stderr:?}"
    );
    assert!(
        stderr.contains("no admission"),
        "the refusal does not name why: {stderr:?}"
    );
    assert!(
        !sandbox.state().join("settings.db").exists(),
        "settings.db was opened before authority was checked: {stderr:?}"
    );
    assert!(
        events_for(&sandbox, WF_ID).await.is_empty(),
        "a run was driven under a refused capability"
    );
    assert!(
        !stderr.contains(never_minted) && !stderr.contains(&minted.token),
        "a capability leaked into the refusal: {stderr:?}"
    );

    // CONTROL: the same sandbox, the same grant, a real declaration — and the run
    // is driven and durably recorded.
    declared()
        .persist(&sandbox.settings().await)
        .await
        .expect("declare the workflow");
    let json = report(&sandbox.run_workflow(&minted.token));
    assert_eq!(json["run_id"], WF_ID);
    assert!(
        !events_for(&sandbox, WF_ID).await.is_empty(),
        "the control run left no durable trace"
    );
}
