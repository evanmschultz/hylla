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
//! HERMETIC BY PIN. Every run is handed `HYLLA_DATA_DIR` naming a tempdir, and the
//! test's own `HYLLA_DATA_DIR` is asserted UNSET rather than forced: a spawned
//! `hylla` without that pin opens the developer's REAL settings db, which has
//! already migrated real state once in this repo.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use hylla_audit::AuditDb;
use hylla_runtime::admission::{MintedCapability, mint_and_record_root};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, EventRow, OutputMode as DeclaredOutputMode, ProfileName, SettingsDb,
};
use hylla_test_support::warm_up::write_admitted_script;
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Graph, Inputs, Node, PromptKey, WorkflowDefinition,
};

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

/// An agent kind no route declares. A step naming it has nothing to spawn through,
/// and refusing to invent a route is the rule this whole leg exists to keep.
const AGENT_TYPE: &str = "run-executes-agent";

/// The prompt group every declared step's key names. A user name, not a reserved one.
const PROMPT_GROUP: &str = "run-executes-group-6b21";
/// The prompt action half both steps share; the node-type half is what separates them.
const PROMPT_ACTION: &str = "generate";

/// The routed agent kind the executing arm declares a route for.
const ROUTED_AGENT: &str = "run-executes-routed-6b21";
/// Two independent steps, each carrying its OWN declared key, so a spawner that
/// handed one step's text to both is visible.
const STEP_ONE: &str = "first";
const STEP_TWO: &str = "second";
const NODE_TYPE_ONE: &str = "run-executes.first";
const NODE_TYPE_TWO: &str = "run-executes.second";
/// The two persisted bodies. Distinct, multi-line, and shaped so neither is a
/// substring of the other.
const BODY_ONE: &str = "List the declared inputs of this step.\nNothing else.\n";
const BODY_TWO: &str = "Name every unknown this step cannot resolve.\nStop there.\n";

/// A sandbox whose data root every path is pinned into.
struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    /// Asserts hermeticity, then creates the data root the two dbs live under.
    fn new() -> Self {
        assert!(
            std::env::var_os("HYLLA_DATA_DIR").is_none(),
            "HYLLA_DATA_DIR must be unset for this test to be hermetic"
        );
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("state")).expect("create the data root");
        Self { dir }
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
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open the real audit.db")
    }

    /// Runs the SHIPPED binary on the pinned data root with `--json`.
    fn run_workflow(&self, capability: &str) -> Output {
        self.run_workflow_with(
            capability,
            crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla")),
        )
    }

    /// As [`Self::run_workflow`], over a caller-prepared command (an environment
    /// the caller has already narrowed).
    fn run_workflow_with(&self, capability: &str, command: Command) -> Output {
        self.workflow_command(capability, command)
            .output()
            .expect("spawn the hylla binary")
    }

    /// `command` with the `workflow run` argv appended, not yet started.
    fn workflow_command(&self, capability: &str, mut command: Command) -> Command {
        command.env("HYLLA_DATA_DIR", self.state()).args([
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
        ]);
        command
    }
}

/// The declared prompt coordinate for one node type.
fn prompt(node_type: &str) -> PromptKey {
    PromptKey {
        group: PROMPT_GROUP.to_owned(),
        node_type: node_type.to_owned(),
        action: PROMPT_ACTION.to_owned(),
    }
}

/// One agent step of `agent_type` whose task text renders from `node_type`'s body.
fn step(id: &str, agent_type: &str, node_type: &str) -> Node {
    Node::Agent {
        id: id.into(),
        agent_type: agent_type.into(),
        prompt: prompt(node_type),
        inputs: Inputs::new(),
        gate: None,
        for_each: None,
    }
}

/// A definition over `nodes` that passes every write gate, so a later outcome is
/// attributable to the run leg and not to a fixture that never validated.
fn definition_of(nodes: Vec<Node>) -> WorkflowDefinition {
    WorkflowDefinition {
        id: WF_ID.to_owned(),
        name: "Run Executes".to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
        graph: Graph {
            nodes,
            edges: vec![],
        },
    }
}

/// The single-step declaration over the routed kind; pair it with
/// [`declare_stub_route`].
fn declared() -> WorkflowDefinition {
    definition_of(vec![step("only", ROUTED_AGENT, NODE_TYPE_ONE)])
}

/// Declares the routed kind over a recording stub harness and the real `hylla serve`,
/// yielding the directory the harness records its prompts into.
async fn declare_stub_route(sandbox: &Sandbox, settings: &SettingsDb) -> PathBuf {
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);
    declare_route(settings, &harness, &real_upstream()).await;
    record_dir
}

/// Registers the prompt group and both bodies through the real write doors.
async fn declare_prompts(settings: &SettingsDb) {
    let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group name");
    settings
        .group_create(&group)
        .await
        .expect("register the prompt group");
    for (node_type, body) in [(NODE_TYPE_ONE, BODY_ONE), (NODE_TYPE_TWO, BODY_TWO)] {
        settings
            .prompt_upsert(&[], &group, node_type, PROMPT_ACTION, body)
            .await
            .expect("persist a step body");
    }
}

/// Writes an executable `/bin/sh` script. Absolute interpreter: the harness spawns
/// with an EMPTY environment, so nothing may depend on `PATH`. The file is started once
/// here, so the run's own waits never time the OS's check of a new program file.
fn write_script(path: &Path, body: &str) {
    write_admitted_script(path, &format!("#!/bin/sh\n{body}"));
}

/// A stub harness: records its FINAL argv element — where the adapter places the
/// prompt — into a per-process file under `record_dir`, then exits 0. Builtins only.
fn stub_harness(dir: &Path, record_dir: &Path) -> PathBuf {
    let path = dir.join("stub-harness.sh");
    write_script(
        &path,
        &format!(
            "for arg in \"$@\"; do last=\"$arg\"; done\n\
             printf '%s' \"$last\" > \"{}/prompt-$$.txt\"\n\
             printf 'stub harness done\\n'\n",
            record_dir.display()
        ),
    );
    path
}

/// A stub harness recording ONLY whether `var` is set in its environment —
/// `present` or `absent`, never the value — into a per-process file under
/// `record_dir`. The harness spawns with an emptied environment, so `present`
/// can only mean the spawn handed the variable over.
fn credential_harness(dir: &Path, record_dir: &Path, var: &str) -> PathBuf {
    let path = dir.join("credential-harness.sh");
    write_script(
        &path,
        &format!(
            "if [ -n \"${{{var}}}\" ]; then seen=present; else seen=absent; fi\n\
             printf '%s' \"$seen\" > \"{}/key-$$.txt\"\n\
             printf 'stub harness done\\n'\n",
            record_dir.display()
        ),
    );
    path
}

/// The real `hylla serve`: the binary under test, as a route's upstream program.
fn real_upstream() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hylla"))
}

/// An upstream that never answers: it reads every request and replies to none, so only the
/// caller's probe ceiling ends the exchange. A real server cannot be made to hang, so this is the
/// one case a declared upstream is not `hylla serve`.
fn silent_upstream(dir: &Path) -> PathBuf {
    let path = dir.join("silent-upstream.sh");
    write_script(&path, "while IFS= read -r line; do :; done\n");
    path
}

/// The real `hylla serve` behind a wrapper that runs `prelude` once at start, so a test can
/// record that the probe started it, and under which environment and working dir. The wrapper
/// hands serve its declared arguments untouched.
fn real_upstream_with(dir: &Path, name: &str, prelude: &str) -> PathBuf {
    let path = dir.join(name);
    write_script(
        &path,
        &format!("{prelude}exec \"{}\" \"$@\"\n", env!("CARGO_BIN_EXE_hylla")),
    );
    path
}

/// The real `hylla serve`, with every line it is sent appended to `calls_log` on its way in,
/// so a test sees exactly what the gate forwarded.
fn call_recording_upstream(dir: &Path, calls_log: &Path) -> PathBuf {
    let path = dir.join("call-recording-upstream.sh");
    write_script(
        &path,
        &format!(
            "/usr/bin/tee -a \"{}\" | \"{}\" \"$@\"\n",
            calls_log.display(),
            env!("CARGO_BIN_EXE_hylla")
        ),
    );
    path
}

/// A content-embedding route for the servers a run starts, unless the test declared its own.
/// Nothing here dials it.
async fn declare_embedding_unless_declared(settings: &SettingsDb) {
    for (key, row) in hylla_test_support::embed_content_rows("http://127.0.0.1:1/v1") {
        let declared = settings
            .setting_get(key)
            .await
            .expect("read the embedding route");
        if declared.is_some() {
            continue;
        }
        let row: serde_json::Value = serde_json::from_str(&row).expect("fixture row json");
        settings
            .setting_set(key, &row)
            .await
            .expect("declare the embedding route");
    }
}

/// Declares the harness profile and route the executing arm spawns through, under the shipped
/// `enrichment` ceiling, its upstream `upstream` run as `serve`.
async fn declare_route(settings: &SettingsDb, harness: &Path, upstream: &Path) {
    declare_route_with(settings, harness, upstream, &[]).await;
}

/// As [`declare_route`], the route declaring `upstream_env_names`.
async fn declare_route_with(
    settings: &SettingsDb,
    harness: &Path,
    upstream: &Path,
    upstream_env_names: &[&str],
) {
    declare_embedding_unless_declared(settings).await;
    // The route's deny set is the SHIPPED default so this fixture cannot drift from the policy
    // the product actually stamps, with `argv_allow` pointed at the stub this probe runs instead
    // of a real `claude`.
    let shipped = settings
        .deny_set("claude-default")
        .await
        .expect("read the shipped floor")
        .expect("the claude floor ships")
        .deny_set;
    settings
        .deny_set_set(
            "claude-default-stub",
            &hylla_test_support::vouching_the_stub(
                &serde_json::to_value(&shipped).expect("floor serializes"),
                harness.to_str().expect("utf8 tempdir"),
            )
            .to_string(),
        )
        .await
        .expect("declare the stub floor");

    settings
        .seed_default_harness_profiles()
        .await
        .expect("seed the shipped profiles");
    let mut profile = settings
        .harness_get("claude")
        .await
        .expect("read a shipped profile")
        .expect("the claude default ships");
    profile.name = "run-executes-stub".to_owned();
    profile.argv = vec![
        harness.to_str().expect("utf8 tempdir").to_owned(),
        format!("--model={}", hylla_settings::MODEL_PLACEHOLDER),
    ];
    profile.output_mode = DeclaredOutputMode::Text;
    profile.mcp_seed = Some(serde_json::json!({"mcpServers": {}}));
    profile.api_auth_mode = ApiAuthMode::Subscription;
    profile.api_key_env_var = None;
    profile.api_base_url = None;
    profile.timeout_ms = 30_000;
    settings
        .harness_upsert(&profile)
        .await
        .expect("declare the stub harness profile");
    settings
        .routes_set(&AgentRouteRow {
            agent_type: ROUTED_AGENT.to_owned(),
            kind: "claude".to_owned(),
            profile_name: Some(profile.name.clone()),
            model: "declared-run-executes-model".to_owned(),
            base_policy_ref: "enrichment".to_owned(),
            upstream_command: upstream.to_str().expect("utf8 tempdir").to_owned(),
            upstream_args: vec!["serve".to_owned()],
            upstream_env_names: upstream_env_names
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            updated_at: profile.updated_at,
            deny_set_ref: Some("claude-default-stub".to_owned()),
            effort: None,
            max_turns: None,
        })
        .await
        .expect("declare the route");
}

/// Every record a stub harness wrote, one per spawned process, sorted.
fn recorded_prompts(record_dir: &Path) -> Vec<String> {
    let mut prompts: Vec<String> = std::fs::read_dir(record_dir)
        .expect("read the record dir")
        .map(|entry| {
            std::fs::read_to_string(entry.expect("dir entry").path()).expect("read a record")
        })
        .collect();
    prompts.sort();
    prompts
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
/// What is graded is that the run was DRIVEN to a terminal state and durably
/// recorded, whichever terminal state that is.
#[tokio::test]
async fn workflow_run_drives_the_admitted_run_and_the_log_carries_the_reported_id() {
    let sandbox = Sandbox::new();
    let settings = sandbox.settings().await;
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_stub_route(&sandbox, &settings).await;
    drop(settings);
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

/// THE ORACLE for execution. A declared route whose argv is a stub harness is
/// spawned ONCE PER STEP, each process receiving THAT step's rendered task text in
/// full, and `audit.db` holds one promoted run per step carrying the step key.
///
/// Two steps with two distinct bodies discriminate: a spawner that rendered one
/// key for every step, or keyed text by agent kind (both steps share one), records
/// the same text twice and fails the set equality. The audit rows are written by
/// the spawner's promote leg after the process exits, so they are evidence of a
/// spawn rather than of the run being scheduled.
#[tokio::test]
async fn a_declared_route_spawns_the_stub_harness_once_per_step_with_that_steps_text() {
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);
    let upstream = real_upstream();

    let settings = sandbox.settings().await;
    definition_of(vec![
        step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE),
        step(STEP_TWO, ROUTED_AGENT, NODE_TYPE_TWO),
    ])
    .persist(&settings)
    .await
    .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route(&settings, &harness, &upstream).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let output = sandbox.run_workflow(&minted.token);
    let json = report(&output);
    assert_eq!(
        json["status"], "completed",
        "the run did not complete: {json}"
    );

    assert_eq!(
        recorded_prompts(&record_dir),
        vec![BODY_ONE.to_owned(), BODY_TWO.to_owned()],
        "each step must be spawned exactly once with its own rendered text in full"
    );

    let runs = sandbox
        .audit()
        .await
        .runs_by_workflow(WF_ID, None)
        .await
        .expect("list the promoted runs")
        .items;
    let step_keys: BTreeSet<Option<String>> = runs.iter().map(|run| run.step_key.clone()).collect();
    assert_eq!(runs.len(), 2, "one promoted run per step: {runs:?}");
    assert_eq!(
        step_keys,
        BTreeSet::from([Some(STEP_ONE.to_owned()), Some(STEP_TWO.to_owned())]),
        "each promoted run carries its own step key"
    );
    for run in &runs {
        assert_eq!(run.run_kind, ROUTED_AGENT);
        assert_eq!(run.outcome, "ok", "{run:?}");
    }
    assert_ne!(
        runs[0].agent_id, runs[1].agent_id,
        "each step instance is its own agent identity"
    );
}

/// GUARD. A route whose profile declares api-key auth under a variable NAME that
/// the environment does not hold fails loud NAMING the variable, and spawns
/// nothing. The name is the declaration; the value lives only in the environment,
/// so an absent one has nothing to fall back to.
#[tokio::test]
async fn a_declared_credential_variable_that_is_unset_refuses_naming_it() {
    const KEY_VAR: &str = "RUN_EXECUTES_UNSET_KEY_6B21";
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);
    let upstream = real_upstream();

    let settings = sandbox.settings().await;
    definition_of(vec![step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE)])
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route(&settings, &harness, &upstream).await;
    let mut profile = settings
        .harness_get("run-executes-stub")
        .await
        .expect("read the stub profile")
        .expect("the stub profile persists");
    profile.api_auth_mode = ApiAuthMode::ApiKey;
    profile.api_key_env_var = Some(KEY_VAR.to_owned());
    settings
        .harness_upsert(&profile)
        .await
        .expect("declare api-key auth by variable name");
    drop(settings);
    let minted = mint(&sandbox).await;

    let mut command = crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    command.env_remove(KEY_VAR);
    let output = sandbox.run_workflow_with(&minted.token, command);

    let stderr = String::from_utf8(output.stderr).expect("stderr is utf8");
    assert!(
        !output.status.success(),
        "an unset declared credential must fail loud: {stderr:?}"
    );
    assert!(
        stderr.contains(KEY_VAR),
        "the refusal does not name the variable: {stderr:?}"
    );
    assert!(
        recorded_prompts(&record_dir).is_empty(),
        "an agent was spawned without its declared credential"
    );
    assert!(
        events_for(&sandbox, WF_ID).await.is_empty(),
        "a run was driven despite the refusal"
    );
}

/// GUARD. A step whose declared prompt key names no body in the registry fails
/// loud NAMING the step and every half of the key, and drives nothing.
///
/// A borrowed or empty body would run the wrong prompt under the right name, so
/// the only alternative to rendering the declared body is refusing.
///
/// The step's kind IS routed, over an upstream that marks a file the moment it is
/// started: the refusal must come before any upstream process is spawned, since
/// the key check is a registry read and the probe is a process per route.
#[tokio::test]
async fn a_step_whose_prompt_key_is_undeclared_refuses_naming_step_and_key() {
    const UNDECLARED_NODE_TYPE: &str = "run-executes.never-declared";
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);
    let marker = sandbox.dir.path().join("upstream-started");
    let upstream = real_upstream_with(
        sandbox.dir.path(),
        "marking-upstream.sh",
        &format!(": > \"{}\"\n", marker.display()),
    );
    let settings = sandbox.settings().await;
    definition_of(vec![step(
        "orphan-step",
        ROUTED_AGENT,
        UNDECLARED_NODE_TYPE,
    )])
    .persist(&settings)
    .await
    .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route(&settings, &harness, &upstream).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let output = sandbox.run_workflow(&minted.token);

    let stderr = String::from_utf8(output.stderr).expect("stderr is utf8");
    assert!(
        !marker.exists(),
        "an upstream was spawned before the prompt keys were checked: {stderr:?}"
    );
    assert!(
        !output.status.success(),
        "an undeclared prompt key must fail loud: {stderr:?}"
    );
    for named in [
        "orphan-step",
        PROMPT_GROUP,
        UNDECLARED_NODE_TYPE,
        PROMPT_ACTION,
    ] {
        assert!(
            stderr.contains(named),
            "the refusal does not name {named:?}: {stderr:?}"
        );
    }
    assert!(
        events_for(&sandbox, WF_ID).await.is_empty(),
        "a run was driven despite the refusal"
    );
    assert!(
        !stderr.contains(&minted.token),
        "the presented capability leaked: {stderr:?}"
    );

    // CONTROL: once the key is declared the same route is probed and run, so the
    // absent marker above is the ordering, not an upstream that never marks.
    let settings = sandbox.settings().await;
    let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group name");
    settings
        .prompt_upsert(&[], &group, UNDECLARED_NODE_TYPE, PROMPT_ACTION, BODY_ONE)
        .await
        .expect("declare the missing body");
    drop(settings);
    let json = report(&sandbox.run_workflow(&minted.token));
    assert_eq!(json["status"], "completed", "control run: {json}");
    assert!(marker.exists(), "the control run never probed the upstream");
}

/// GUARD. A run needs no `lagom` installed. With an EMPTY `PATH`, the agent launches the MCP
/// entry its run dir was seeded with, exactly as `claude` would, and talks through it: the
/// listing it sees and the calls the upstream receives carry the gate's pins, which only a gate
/// adds. With no `lagom` reachable, that gate can only be the `hylla` binary the entry names.
#[tokio::test]
async fn a_run_completes_with_no_lagom_anywhere_on_path() {
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let agent =
        hylla_test_support::build_scripted_node_agent(Path::new(env!("CARGO_BIN_EXE_hylla")));
    let calls_log = sandbox.dir.path().join("upstream-calls.log");
    let upstream = call_recording_upstream(sandbox.dir.path(), &calls_log);
    let settings = sandbox.settings().await;
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    // The agent's instructions: probe the entry, record into `record_dir`, write no node.
    let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group name");
    settings
        .group_create(&group)
        .await
        .expect("register the prompt group");
    settings
        .prompt_upsert(
            &[],
            &group,
            NODE_TYPE_ONE,
            PROMPT_ACTION,
            &format!("role: gate-probe\nrecord_dir: {}\n", record_dir.display()),
        )
        .await
        .expect("declare the probe's instructions");
    declare_route(&settings, &agent, &upstream).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let empty = sandbox.dir.path().join("empty-path");
    std::fs::create_dir_all(&empty).expect("create the empty PATH dir");
    let mut command = crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    command.env("PATH", &empty);
    let json = report(&sandbox.run_workflow_with(&minted.token, command));
    assert_eq!(json["status"], "completed", "{json}");

    let records: Vec<serde_json::Value> = std::fs::read_dir(&record_dir)
        .expect("read the record dir")
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| {
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read a record"))
                .expect("a record is JSON")
        })
        .collect();
    assert_eq!(records.len(), 1, "one agent, one record: {records:?}");
    let record = &records[0];
    assert_eq!(record["role"], "gate-probe", "{record}");

    let tools = record["tools"].as_array().expect("the agent listed tools");
    assert!(!tools.is_empty(), "the gate offered no tools: {record}");
    for tool in tools {
        let properties = &tool["inputSchema"]["properties"];
        for pinned in ["artifact_id", "branch", "version_pin"] {
            assert!(
                properties.get(pinned).is_none(),
                "the listing still offers pinned `{pinned}`, so no gate projected it: {tool}"
            );
        }
    }

    let received = std::fs::read_to_string(&calls_log).expect("the upstream received calls");
    // Every line the server was sent, the run's own probe included; the agent's tool calls are
    // the ones the gate pins.
    let calls: Vec<&str> = received
        .lines()
        .filter(|line| line.contains("\"method\":\"tools/call\""))
        .collect();
    assert!(
        !calls.is_empty(),
        "no call reached the upstream: {received}"
    );
    for call in &calls {
        assert!(
            call.contains(&format!("\"artifact_id\":\"{ARTIFACT}\""))
                && call.contains(&format!("\"branch\":\"{BRANCH}\"")),
            "a call reached the upstream without the gate's pins: {call}"
        );
    }
}

/// GUARD. The shipped `{hylla}` upstream is the `hylla` binary running the command, found by
/// no lookup: with an EMPTY `PATH`, the agent's tools come from a real `hylla serve` that this
/// binary started, and that server records its session in the run's own `audit.db`.
///
/// The control is the same run over a bare `hylla`: with nothing on `PATH` it refuses, naming the
/// placeholder as the fix, so the pass cannot have come from a stray install.
#[tokio::test]
async fn the_host_placeholder_serves_through_the_running_binary_with_nothing_on_path() {
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let agent =
        hylla_test_support::build_scripted_node_agent(Path::new(env!("CARGO_BIN_EXE_hylla")));
    let settings = sandbox.settings().await;
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group name");
    settings
        .group_create(&group)
        .await
        .expect("register the prompt group");
    settings
        .prompt_upsert(
            &[],
            &group,
            NODE_TYPE_ONE,
            PROMPT_ACTION,
            &format!("role: host-probe\nrecord_dir: {}\n", record_dir.display()),
        )
        .await
        .expect("declare the probe's instructions");
    // A declared embedding route for the run's servers; never dialled here.
    for (key, row) in hylla_test_support::embed_content_rows("http://127.0.0.1:1/v1") {
        let row: serde_json::Value = serde_json::from_str(&row).expect("fixture row json");
        settings
            .setting_set(key, &row)
            .await
            .expect("declare the embedding route");
    }
    // Any program: the upstream is repointed per arm below.
    declare_route(&settings, &agent, &agent).await;
    drop(settings);

    let empty = sandbox.dir.path().join("empty-path");
    std::fs::create_dir_all(&empty).expect("create the empty PATH dir");
    let run_over = |command: &'static str, run_id: &'static str| {
        let sandbox = &sandbox;
        let empty = &empty;
        async move {
            let settings = sandbox.settings().await;
            let mut row = settings
                .routes_get(ROUTED_AGENT)
                .await
                .expect("read the route")
                .expect("declared above");
            row.upstream_command = command.to_owned();
            row.upstream_args = vec!["serve".to_owned()];
            settings
                .routes_set(&row)
                .await
                .expect("repoint the upstream");
            drop(settings);
            let audit = sandbox.audit().await;
            let token = mint_and_record_root(&audit, run_id, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
                .await
                .expect("mint the grant the run is admitted under")
                .token;
            drop(audit);
            let mut scrubbed = crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
            scrubbed.env("PATH", empty);
            sandbox.run_workflow_with(&token, scrubbed)
        }
    };

    // CONTROL: a bare `hylla` finds nothing on the empty PATH.
    let refused = run_over("hylla", "bare-hylla-run").await;
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(!refused.status.success(), "the control ran: {stderr}");
    assert!(
        stderr.contains(hylla_settings::HYLLA_PLACEHOLDER),
        "the refusal must name the fix: {stderr}"
    );
    assert_eq!(
        std::fs::read_dir(&record_dir).expect("records").count(),
        0,
        "an agent ran under the control"
    );

    let json = report(&run_over(hylla_settings::HYLLA_PLACEHOLDER, "host-run").await);
    assert_eq!(json["status"], "completed", "{json}");

    let records: Vec<serde_json::Value> = std::fs::read_dir(&record_dir)
        .expect("read the record dir")
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| {
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read a record"))
                .expect("a record is JSON")
        })
        .collect();
    assert_eq!(records.len(), 1, "one agent, one record: {records:?}");
    let names: Vec<&str> = records[0]["tools"]
        .as_array()
        .expect("the agent listed tools")
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    assert!(
        names.contains(&"hylla_enrichment_context"),
        "the real server's tools never reached the agent: {names:?}"
    );

    // Only a real `hylla serve` writes its own session row; a stub or a failed start writes none.
    let audit = sandbox.audit().await;
    let mut served = 0;
    for run in audit
        .runs_by_workflow(WF_ID, None)
        .await
        .expect("workflow runs")
        .items
    {
        served += audit
            .runs_by_agent(&run.agent_id, None)
            .await
            .expect("agent runs")
            .items
            .iter()
            .filter(|row| row.run_kind == "mcp-serve")
            .count();
    }
    assert!(
        served > 0,
        "no server session was recorded in the run's audit.db"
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
    let settings = sandbox.settings().await;
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_stub_route(&sandbox, &settings).await;
    drop(settings);
    let json = report(&sandbox.run_workflow(&minted.token));
    assert_eq!(json["run_id"], WF_ID);
    assert!(
        !events_for(&sandbox, WF_ID).await.is_empty(),
        "the control run left no durable trace"
    );
}

/// Every regular file under `root`, recursively.
fn files_under(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(&dir).expect("read a sandbox dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                out.push(path);
            }
        }
    }
    out
}

fn contains(haystack: &[u8], needle: &str) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle.as_bytes())
}

/// THE ORACLE for spawn-time credentials. A route whose profile declares api-key
/// auth under a variable NAME spawns its agent with that variable SET — read from
/// the environment the command runs in, at spawn — and the value reaches no
/// stream the operator sees and no byte the run leaves on disk.
///
/// The harness spawns with an emptied environment, so the stub seeing the
/// variable is proof the spawn handed it over; the pre-run check alone reads it
/// and drops it, which is why a spawn that skipped resolution fails here.
#[tokio::test]
async fn a_declared_api_key_is_read_at_spawn_and_reaches_the_agent_but_nothing_it_writes() {
    const KEY_VAR: &str = "RUN_EXECUTES_SET_KEY_6B21";
    const KEY_VALUE: &str = "synthetic-value-6b21-never-a-real-credential";
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = credential_harness(sandbox.dir.path(), &record_dir, KEY_VAR);
    let upstream = real_upstream();

    let settings = sandbox.settings().await;
    definition_of(vec![step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE)])
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route(&settings, &harness, &upstream).await;
    let mut profile = settings
        .harness_get("run-executes-stub")
        .await
        .expect("read the stub profile")
        .expect("the stub profile persists");
    profile.api_auth_mode = ApiAuthMode::ApiKey;
    profile.api_key_env_var = Some(KEY_VAR.to_owned());
    settings
        .harness_upsert(&profile)
        .await
        .expect("declare api-key auth by variable name");
    drop(settings);
    let minted = mint(&sandbox).await;

    let mut command = crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    command.env(KEY_VAR, KEY_VALUE);
    let output = sandbox.run_workflow_with(&minted.token, command);
    let json = report(&output);

    assert_eq!(
        json["status"], "completed",
        "the run did not complete: {json}"
    );
    assert_eq!(
        recorded_prompts(&record_dir),
        vec!["present".to_owned()],
        "the agent must be spawned once, holding its declared credential variable"
    );

    let streams = [output.stdout.as_slice(), output.stderr.as_slice()].concat();
    assert!(
        contains(&streams, WF_ID),
        "vacuous streams: {}",
        String::from_utf8_lossy(&streams)
    );
    assert!(
        !contains(&streams, KEY_VALUE),
        "the credential value reached an operator stream"
    );
    let written = files_under(&sandbox.state());
    assert!(
        written.iter().any(|path| path.ends_with("audit.db")),
        "vacuous scan, no audit.db: {written:?}"
    );
    let mut declared_name_seen = false;
    for path in &written {
        let bytes = std::fs::read(path).expect("read a written file");
        assert!(
            !contains(&bytes, KEY_VALUE),
            "the credential value was written to {}",
            path.display()
        );
        declared_name_seen |= contains(&bytes, KEY_VAR);
    }
    assert!(
        declared_name_seen,
        "positive control: the declared NAME must be on disk where the value is not"
    );
}

/// THE ORACLE for the probe bound. An upstream that reads every request and
/// answers none is abandoned at the DECLARED `workflow.run.upstream_probe_ms`,
/// and the run is refused naming the program, with nothing spawned or driven.
///
/// The declared bound is far below the shipped definition's, and the command
/// must exit inside a deadline shorter than the shipped one — so a probe that
/// ignored the declaration and waited the shipped or any longer bound fails
/// here rather than passing slowly.
#[tokio::test]
async fn the_declared_upstream_probe_bound_fires_on_an_upstream_that_never_answers() {
    const DECLARED_PROBE_MS: &str = "250";
    const DEADLINE: std::time::Duration = std::time::Duration::from_secs(8);
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);
    let upstream = silent_upstream(sandbox.dir.path());

    let settings = sandbox.settings().await;
    definition_of(vec![step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE)])
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route(&settings, &harness, &upstream).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let mut command = sandbox.workflow_command(
        &minted.token,
        crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla")),
    );
    command
        .env("HYLLA_WORKFLOW__RUN__UPSTREAM_PROBE_MS", DECLARED_PROBE_MS)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let started = std::time::Instant::now();
    let mut child = command.spawn().expect("spawn the hylla binary");
    while child.try_wait().expect("poll the hylla binary").is_none() {
        if started.elapsed() > DEADLINE {
            let _ = child.kill();
            let _ = child.wait();
            panic!(
                "the run was still probing after {DEADLINE:?}: the declared {DECLARED_PROBE_MS} ms \
                 bound did not fire"
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    let output = child.wait_with_output().expect("collect the hylla binary");

    let stderr = String::from_utf8(output.stderr).expect("stderr is utf8");
    assert!(
        !output.status.success(),
        "a silent upstream must fail loud: {stderr:?}"
    );
    assert!(
        stderr.contains(upstream.to_str().expect("utf8 tempdir")),
        "the refusal does not name the upstream program: {stderr:?}"
    );
    assert!(
        stderr.contains("no response"),
        "the refusal does not name the silence: {stderr:?}"
    );
    assert!(
        recorded_prompts(&record_dir).is_empty(),
        "an agent was spawned over an unprobed route"
    );
    assert!(
        events_for(&sandbox, WF_ID).await.is_empty(),
        "a run was driven despite the refusal"
    );
}

/// GUARD. A step whose kind no route declares is refused BEFORE the run starts,
/// naming the step and the kind — never discovered when the run reaches it, after
/// an earlier routed step has already spent its tokens.
///
/// The routed step is declared FIRST and is independent, so a run that started
/// would spawn it; its recorded prompt is what exposes a late refusal.
#[tokio::test]
async fn a_step_whose_kind_has_no_route_is_refused_before_the_run_starts() {
    const UNROUTED_STEP: &str = "unrouted-step";
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);
    let marker = sandbox.dir.path().join("upstream-started");
    let upstream = real_upstream_with(
        sandbox.dir.path(),
        "marking-upstream.sh",
        &format!(": > \"{}\"\n", marker.display()),
    );

    let settings = sandbox.settings().await;
    definition_of(vec![
        step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE),
        step(UNROUTED_STEP, AGENT_TYPE, NODE_TYPE_TWO),
    ])
    .persist(&settings)
    .await
    .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route(&settings, &harness, &upstream).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let output = sandbox.run_workflow(&minted.token);

    let stderr = String::from_utf8(output.stderr).expect("stderr is utf8");
    assert!(
        !output.status.success(),
        "an unrouted step must be refused before the run: stdout={:?} stderr={stderr:?}",
        String::from_utf8_lossy(&output.stdout)
    );
    for named in [UNROUTED_STEP, AGENT_TYPE] {
        assert!(
            stderr.contains(named),
            "the refusal does not name {named:?}: {stderr:?}"
        );
    }
    assert!(
        recorded_prompts(&record_dir).is_empty(),
        "the routed step was spawned before the unrouted one was refused"
    );
    assert!(
        !marker.exists(),
        "an upstream was probed for a run that could never be complete"
    );
    assert!(
        events_for(&sandbox, WF_ID).await.is_empty(),
        "a run was driven despite the refusal"
    );
}

/// A run that was driven and FAILED exits non-zero, and the report it still prints carries the
/// disposition and the reason: a script reading only the exit status must not take it for a
/// success.
#[tokio::test]
async fn a_failed_run_exits_non_zero_and_reports_why() {
    let sandbox = Sandbox::new();
    let failing = sandbox.dir.path().join("failing-harness.sh");
    write_script(&failing, "printf 'agent gave up\\n' >&2\nexit 7\n");
    let upstream = real_upstream();
    let settings = sandbox.settings().await;
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route(&settings, &failing, &upstream).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let output = sandbox.run_workflow(&minted.token);
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout is utf8");
    assert!(
        !output.status.success(),
        "a failed run exited zero: {stdout}"
    );
    let json: serde_json::Value = serde_json::from_str(&stdout)
        .unwrap_or_else(|err| panic!("the report still prints ({err}): {stdout:?}"));
    assert_eq!(json["status"], "failed", "{json}");
    assert!(
        json["error"].as_str().is_some_and(|why| !why.is_empty()),
        "the failure reason is reported: {json}"
    );
}

/// A stub harness that copies the MCP config its argv names to `copy_to`, writes its own value
/// of `var` to `env_to`, then exits 0.
fn mcp_capturing_harness(dir: &Path, copy_to: &Path, var: &str, env_to: &Path) -> PathBuf {
    let path = dir.join("mcp-capturing-harness.sh");
    write_script(
        &path,
        &format!(
            "prev=\nfor arg in \"$@\"; do\n\
             if [ \"$prev\" = --mcp-config ]; then /bin/cp \"$arg\" \"{}\"; fi\n\
             prev=\"$arg\"\ndone\n\
             printf '%s' \"${{{var}}}\" > \"{}\"\n\
             printf 'stub harness done\\n'\n",
            copy_to.display(),
            env_to.display()
        ),
    );
    path
}

/// The key variable the embedding route below names.
const RUN_EMBED_KEY: &str = "RUN_EXECUTES_EMBED_KEY_6B21";

/// What a key-recording server wrote when the variable was absent from its environment.
const KEY_ABSENT: &str = "<absent>";

/// One run whose embedding provider names [`RUN_EMBED_KEY`], driven with the variable set to
/// `value` or absent. The route's upstream is the real `hylla serve` behind a wrapper that
/// appends the variable's value as the server sees it to a log, one line per server the run
/// starts. Asserts the agent's MCP config names the variable exactly when the run held it.
/// Returns the run's report, what the harness process held, and the log's lines.
async fn run_recording_the_key(value: Option<&str>) -> (serde_json::Value, String, Vec<String>) {
    const KEY: &str = RUN_EMBED_KEY;
    let sandbox = Sandbox::new();
    let captured = sandbox.dir.path().join("agent-mcp.json");
    let harness_env = sandbox.dir.path().join("harness-key.txt");
    let harness = mcp_capturing_harness(sandbox.dir.path(), &captured, KEY, &harness_env);
    let seen = sandbox.dir.path().join("server-key.log");
    let upstream = real_upstream_with(
        sandbox.dir.path(),
        "key-recording-serve.sh",
        &format!(
            "printf '%s\\n' \"${{{KEY}:-{KEY_ABSENT}}}\" >> \"{}\"\n",
            seen.display()
        ),
    );

    let settings = sandbox.settings().await;
    for (key, row) in hylla_test_support::embed_content_rows("http://127.0.0.1:1/v1") {
        let mut row: serde_json::Value = serde_json::from_str(&row).expect("fixture row json");
        if key.starts_with("providers.") {
            row["auth_mode"] = "api_key".into();
            row["key_env_var"] = KEY.into();
        }
        settings
            .setting_set(key, &row)
            .await
            .expect("declare the embedding route");
    }
    definition_of(vec![step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE)])
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route(&settings, &harness, &upstream).await;
    let mut route = settings
        .routes_get(ROUTED_AGENT)
        .await
        .expect("read the route")
        .expect("declared");
    route.upstream_args = vec!["serve".into()];
    settings.routes_set(&route).await.expect("serve upstream");
    drop(settings);
    let minted = mint(&sandbox).await;

    let mut command = crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    command.env_remove(KEY);
    if let Some(value) = value {
        command.env(KEY, value);
    }
    let json = report(&sandbox.run_workflow_with(&minted.token, command));
    let written = std::fs::read_to_string(&captured).expect("the harness captured its MCP config");
    if let Some(value) = value {
        assert!(
            !written.contains(value),
            "the key's value was written to disk: {written}"
        );
    }
    let mcp: serde_json::Value = serde_json::from_str(&written).expect("mcp config json");
    let mut expected_env = serde_json::Map::new();
    expected_env.insert(
        "HYLLA_DATA_DIR".to_owned(),
        sandbox.state().to_str().expect("utf8").into(),
    );
    if value.is_some() {
        expected_env.insert(KEY.to_owned(), format!("${{{KEY}}}").into());
    }
    assert_eq!(
        mcp["mcpServers"]["hylla"]["env"],
        serde_json::Value::Object(expected_env),
        "the agent's server entry: {mcp}"
    );
    let harness_held =
        std::fs::read_to_string(&harness_env).expect("the harness recorded its environment");
    let servers = std::fs::read_to_string(&seen)
        .expect("the run started a server")
        .lines()
        .map(str::to_owned)
        .collect();
    (json, harness_held, servers)
}

/// A server's embedding features need its provider's key, and every server a run starts begins
/// from a cleared environment. The run passes the variable its own embedding declaration names,
/// by that name, to each one: each server the run starts records the value it was handed. The
/// agent's MCP config names the key only as `${KEY}`, which Claude Code expands from the
/// harness's own environment, and the harness process is the one place the value goes: no byte
/// of it is written into the config. The route declares no variable at all.
#[tokio::test]
async fn the_declared_embedding_key_reaches_every_server_the_run_starts() {
    const VALUE: &str = "embed-key-value-6b21";
    let (json, harness_held, servers) = run_recording_the_key(Some(VALUE)).await;
    assert_eq!(
        json["status"], "completed",
        "the run did not complete: {json}"
    );
    assert!(!servers.is_empty(), "the run started no server");
    assert!(
        servers.iter().all(|seen| seen == VALUE),
        "every server the run started holds the key: {servers:?}"
    );
    assert_eq!(
        harness_held, VALUE,
        "the reference resolves only where the harness process holds the value"
    );
}

/// The same run with the key absent from the run's own environment still completes: every
/// server it starts starts without the key, and the agent's config names no variable the run
/// could not pass. The servers say what is off and refuse each embedding feature on their own.
#[tokio::test]
async fn a_run_without_the_embedding_key_starts_its_servers_without_it() {
    let (json, harness_held, servers) = run_recording_the_key(None).await;
    assert_eq!(
        json["status"], "completed",
        "the run did not complete: {json}"
    );
    assert!(!servers.is_empty(), "the run started no server");
    assert!(
        servers.iter().all(|seen| seen == KEY_ABSENT),
        "no server was handed a key: {servers:?}"
    );
    assert_eq!(harness_held, "", "the harness held no key");
}

/// Writes `value` into settings.db under `key` as it stands, past every settings surface's
/// validation: how a row an older build wrote, or a hand edit, reaches a run.
fn put_raw_setting(sandbox: &Sandbox, key: &str, value: &str) {
    let conn = rusqlite::Connection::open(sandbox.settings_path()).expect("open settings.db");
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, '2026-10-12T00:00:00Z')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )
    .expect("put the raw row");
}

/// A `models.embed_content` row no settings surface would write does not stop a run: the run
/// binds what its servers need from the declarations it can read, every server it starts names
/// the row at its own start, and the step runs.
#[tokio::test]
async fn a_run_completes_when_an_embedding_row_cannot_be_read() {
    let sandbox = Sandbox::new();
    let settings = sandbox.settings().await;
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    let record_dir = declare_stub_route(&sandbox, &settings).await;
    drop(settings);
    put_raw_setting(&sandbox, "models.embed_content", r#"{"model": 7}"#);
    let minted = mint(&sandbox).await;

    let json = report(&sandbox.run_workflow(&minted.token));
    assert_eq!(json["status"], "completed", "{json}");
    assert_eq!(
        recorded_prompts(&record_dir),
        vec![BODY_ONE.to_owned()],
        "the step's agent ran"
    );
}

/// An embedding route naming a provider nothing declares does not stop a run: no key is bound,
/// every server the run starts starts, and the step runs.
#[tokio::test]
async fn a_run_completes_when_the_embedding_route_does_not_resolve() {
    let sandbox = Sandbox::new();
    let settings = sandbox.settings().await;
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    let record_dir = declare_stub_route(&sandbox, &settings).await;
    let mut row = settings
        .setting_get("models.embed_content")
        .await
        .expect("read the content row")
        .expect("declared with the route")
        .value;
    row["model"] = "unrouted/text-embedding-fixture".into();
    settings
        .setting_set("models.embed_content", &row)
        .await
        .expect("point the route at an undeclared provider");
    drop(settings);
    let minted = mint(&sandbox).await;

    let json = report(&sandbox.run_workflow(&minted.token));
    assert_eq!(json["status"], "completed", "{json}");
    assert_eq!(
        recorded_prompts(&record_dir),
        vec![BODY_ONE.to_owned()],
        "the step's agent ran"
    );
}

/// A workflow step's agent, in a run whose embedding key the run itself does not hold, uses the
/// board through the server it was handed: it reads its own card, comments on it, and reads the
/// comment back. The agent is launched exactly as `claude` would be, under the shipped
/// `workflow-step` ceiling, so every call goes through the real gate to a real `hylla serve`.
#[tokio::test]
async fn a_step_agent_without_the_embedding_key_uses_its_card_through_its_server() {
    const KEY: &str = "RUN_EXECUTES_CARD_STEP_KEY_6B21";
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let agent =
        hylla_test_support::build_scripted_node_agent(Path::new(env!("CARGO_BIN_EXE_hylla")));
    let settings = sandbox.settings().await;
    for (key, row) in hylla_test_support::embed_content_rows("http://127.0.0.1:1/v1") {
        let mut row: serde_json::Value = serde_json::from_str(&row).expect("fixture row json");
        if key.starts_with("providers.") {
            row["auth_mode"] = "api_key".into();
            row["key_env_var"] = KEY.into();
        }
        settings
            .setting_set(key, &row)
            .await
            .expect("declare the embedding route");
    }
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group name");
    settings
        .group_create(&group)
        .await
        .expect("register the prompt group");
    settings
        .prompt_upsert(
            &[],
            &group,
            NODE_TYPE_ONE,
            PROMPT_ACTION,
            &format!("role: card-step\nrecord_dir: {}\n", record_dir.display()),
        )
        .await
        .expect("declare the agent's instructions");
    declare_route(&settings, &agent, &real_upstream()).await;
    let mut route = settings
        .routes_get(ROUTED_AGENT)
        .await
        .expect("read the route")
        .expect("declared above");
    route.base_policy_ref = "workflow-step".to_owned();
    settings
        .routes_set(&route)
        .await
        .expect("run the step under the shipped step ceiling");
    drop(settings);
    let minted = mint(&sandbox).await;

    let mut command = crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    command.env_remove(KEY);
    let json = report(&sandbox.run_workflow_with(&minted.token, command));
    assert_eq!(json["status"], "completed", "{json}");

    let records: Vec<serde_json::Value> = std::fs::read_dir(&record_dir)
        .expect("read the record dir")
        .map(|entry| entry.expect("dir entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .map(|path| {
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read a record"))
                .expect("a record is JSON")
        })
        .collect();
    assert_eq!(records.len(), 1, "one agent, one record: {records:?}");
    let record = &records[0];
    assert_eq!(record["role"], "card-step", "{record}");
    let calls = record["card_step"].as_array().expect("the card calls");
    assert_eq!(calls.len(), 3, "{record}");
    for call in calls {
        assert!(
            call.get("error").is_none() && call["result"]["isError"] != serde_json::json!(true),
            "a card call was refused: {call}"
        );
    }
    assert!(
        calls[2]["result"]["structuredContent"]
            .to_string()
            .contains("card-step agent was here"),
        "the comment is on the card: {}",
        calls[2]
    );
    assert!(
        !calls[0]["result"]["structuredContent"]
            .to_string()
            .contains("card-step agent was here"),
        "the comment was not there before it was written: {}",
        calls[0]
    );
}

/// A server that exits before answering the probe is reported with its OWN reason, not as a
/// silence the ceiling ended: the probe starts the real `hylla serve` naming a board channel
/// no cadence row declares, which serve refuses at startup, and the refusal carries what serve
/// printed. A missing embedding key no longer stops serve, so it cannot be the cause here.
#[tokio::test]
async fn an_upstream_that_exits_early_is_reported_with_its_own_stderr() {
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);

    let settings = sandbox.settings().await;
    definition_of(vec![step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE)])
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    // A wrapper that starts serve with a flag it refuses, as a route declared wrong would.
    let upstream = sandbox.dir.path().join("refused-serve.sh");
    write_script(
        &upstream,
        &format!(
            "exec \"{}\" serve --board-channel builder\n",
            env!("CARGO_BIN_EXE_hylla")
        ),
    );
    declare_route(&settings, &harness, &upstream).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let command = crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    let output = sandbox.run_workflow_with(&minted.token, command);
    let stderr = String::from_utf8(output.stderr).expect("stderr is utf8");
    assert!(!output.status.success(), "the probe must fail: {stderr}");
    assert!(
        stderr.contains("exited before answering") && stderr.contains("board.channel"),
        "the refusal must carry serve's own reason, naming the missing row: {stderr}"
    );
    assert!(
        !stderr.contains("no response before the caller's ceiling"),
        "an exit was reported as silence: {stderr}"
    );
}

/// THE ORACLE for the probe's environment. The upstream is probed under the
/// variables its route DECLARES and nothing else: a declared name reaches it with
/// its value set, and a variable merely present in the command's environment does
/// not — the probe must see what the declaration grants, not what it inherits.
#[tokio::test]
async fn the_probe_hands_the_upstream_its_declared_variables_and_only_those() {
    const DECLARED: &str = "RUN_EXECUTES_UPSTREAM_DECLARED_6B21";
    const UNDECLARED: &str = "RUN_EXECUTES_UPSTREAM_UNDECLARED_6B21";
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);
    let seen = sandbox.dir.path().join("upstream-env.txt");
    let upstream = real_upstream_with(
        sandbox.dir.path(),
        "env-recording-upstream.sh",
        &format!(
            "printf '%s|%s' \"${{{DECLARED}:+declared}}\" \"${{{UNDECLARED}:+undeclared}}\" \
             > \"{}\"\n",
            seen.display()
        ),
    );

    let settings = sandbox.settings().await;
    definition_of(vec![step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE)])
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route_with(&settings, &harness, &upstream, &[DECLARED]).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let mut command = crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    command
        .env(DECLARED, "declared-value-6b21")
        .env(UNDECLARED, "undeclared-value-6b21");
    let json = report(&sandbox.run_workflow_with(&minted.token, command));

    assert_eq!(
        json["status"], "completed",
        "the run did not complete: {json}"
    );
    assert_eq!(
        std::fs::read_to_string(&seen).expect("the probe spawned the upstream"),
        "declared|",
        "the probed upstream must hold exactly its declared variables"
    );
}

/// GUARD. A route declaring an upstream variable NAME the environment does not
/// hold is refused naming it, before anything is probed or driven — never probed
/// without it, which would hand the pins a server running under a declaration
/// nobody made.
#[tokio::test]
async fn an_unset_declared_upstream_variable_refuses_naming_it() {
    const DECLARED: &str = "RUN_EXECUTES_UPSTREAM_UNSET_6B21";
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);
    let marker = sandbox.dir.path().join("upstream-started");
    let upstream = real_upstream_with(
        sandbox.dir.path(),
        "marking-upstream.sh",
        &format!(": > \"{}\"\n", marker.display()),
    );

    let settings = sandbox.settings().await;
    definition_of(vec![step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE)])
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route_with(&settings, &harness, &upstream, &[DECLARED]).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let mut command = crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla"));
    command.env_remove(DECLARED);
    let output = sandbox.run_workflow_with(&minted.token, command);

    let stderr = String::from_utf8(output.stderr).expect("stderr is utf8");
    assert!(
        !output.status.success(),
        "an unset declared upstream variable must fail loud: {stderr:?}"
    );
    assert!(
        stderr.contains(DECLARED),
        "the refusal does not name the variable: {stderr:?}"
    );
    assert!(
        !marker.exists(),
        "the upstream was probed without its variable"
    );
    assert!(
        events_for(&sandbox, WF_ID).await.is_empty(),
        "a run was driven despite the refusal"
    );
}

/// GUARD. Every upstream the run starts for itself runs in a RunDir under the data dir's
/// `agent-runs`, never under the dir the command was typed in: that dir is whatever checkout the
/// operator stood in, and a server started there writes into it. The upstream appends its own
/// working dir on every start, so the probe and any drive are both graded.
#[tokio::test]
async fn every_upstream_the_run_starts_runs_under_the_data_dir_not_the_cwd() {
    let sandbox = Sandbox::new();
    let record_dir = sandbox.dir.path().join("records");
    std::fs::create_dir_all(&record_dir).expect("create the record dir");
    let harness = stub_harness(sandbox.dir.path(), &record_dir);
    let seen = sandbox.dir.path().join("upstream-cwds.txt");
    let upstream = real_upstream_with(
        sandbox.dir.path(),
        "cwd-recording-upstream.sh",
        &format!("pwd -P >> \"{}\"\n", seen.display()),
    );

    let settings = sandbox.settings().await;
    definition_of(vec![step(STEP_ONE, ROUTED_AGENT, NODE_TYPE_ONE)])
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_route(&settings, &harness, &upstream).await;
    drop(settings);
    let minted = mint(&sandbox).await;

    let cwd = tempfile::tempdir().expect("cwd tempdir");
    let mut command = sandbox.workflow_command(
        &minted.token,
        crate::settings_rows::fixture_command(env!("CARGO_BIN_EXE_hylla")),
    );
    command.current_dir(cwd.path());
    let json = report(&command.output().expect("spawn the hylla binary"));
    assert_eq!(
        json["status"], "completed",
        "the run did not complete: {json}"
    );

    let runs = sandbox
        .state()
        .join("agent-runs/runs")
        .canonicalize()
        .expect("the run made its RunDir tree");
    let starts = std::fs::read_to_string(&seen).expect("the probe spawned the upstream");
    assert!(!starts.is_empty(), "no upstream start was recorded");
    for start in starts.lines() {
        assert!(
            Path::new(start).starts_with(&runs),
            "an upstream ran in {start}, not a RunDir under {}",
            runs.display()
        );
    }
    let left: Vec<_> = std::fs::read_dir(cwd.path())
        .expect("read cwd")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert!(
        left.is_empty(),
        "the run wrote into its start dir: {left:?}"
    );
}

/// GUARD. A run that is DRIVEN to its end but whose audit report cannot be recorded is refused,
/// and the refusal names the run and the disposition it reached: told only "failed", an operator
/// would run finished work again. audit.db refuses a second report for one run, so a row placed
/// before the command makes the finished drive's audit fail. The report already there is left
/// as it was.
///
/// The event log is the half that says the run was driven, so the refusal is graded on a run
/// that really happened, not on one refused before it started.
#[tokio::test]
async fn a_driven_run_whose_audit_fails_is_refused_naming_the_run_and_its_disposition() {
    let sandbox = Sandbox::new();
    let settings = sandbox.settings().await;
    declared()
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompts(&settings).await;
    declare_stub_route(&sandbox, &settings).await;
    drop(settings);
    let minted = mint(&sandbox).await;
    let placed = hylla_audit::WorkflowAudit {
        workflow_run_id: WF_ID.to_owned(),
        workflow_id: WF_ID.to_owned(),
        created_ms: 1,
        report_json: r#"{"placed":"before the run"}"#.to_owned(),
    };
    sandbox
        .audit()
        .await
        .record_workflow_audit(&placed)
        .await
        .expect("place the row");

    let output = sandbox.run_workflow(&minted.token);

    let stdout = String::from_utf8(output.stdout).expect("stdout is utf8");
    let stderr = String::from_utf8(output.stderr).expect("stderr is utf8");
    assert!(
        !output.status.success(),
        "a run whose audit was not recorded must not succeed: stdout={stdout:?}"
    );
    assert!(
        !events_for(&sandbox, WF_ID).await.is_empty(),
        "the run was refused before it was driven, so this grades nothing: {stderr:?}"
    );
    for needle in [WF_ID, "Completed", "audit report was not"] {
        assert!(
            stderr.contains(needle),
            "the refusal does not name {needle:?}: {stderr:?}"
        );
    }
    let kept = sandbox
        .audit()
        .await
        .workflow_audit(WF_ID)
        .await
        .expect("read the run's report")
        .expect("the placed report is still there");
    assert_eq!(
        kept.report_json, placed.report_json,
        "the placed report was overwritten"
    );
}
