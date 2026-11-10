//! `hylla workflow run` against the REAL `hylla serve` as every route's upstream.
//!
//! Two drives. The declared-workflow arms call [`run`] in this process, so a refusal is read as
//! the typed error it surfaces; their upstream is the `hylla` binary named explicitly, since the
//! `{hylla}` placeholder resolves to the running executable and this one is a test. The shipped
//! `enrich` arms drive the binary itself, whose `{hylla}` is real: their feed is the real ready
//! feed over a real ingest, so the drive spawns one agent per node and an agent must really
//! submit for its node to be accepted.
//!
//! The agent is the only stand-in: a `/bin/sh` harness for the declared arms, and
//! `scripted_node_agent` behind a recording wrapper for the `enrich` arms, launched exactly as
//! `claude` would be.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use camino::Utf8PathBuf;
use hylla_audit::AuditDb;
use hylla_cli::cmd::common::HostEnv;
use hylla_cli::cmd::workflow::{WorkflowArgs, run};
use hylla_runtime::admission::{AdmissionError, mint_and_record_root};
use hylla_settings::{ProfileName, SettingsDb};
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Graph, Inputs, Node, PromptKey, RunStatus, WorkflowDefinition,
    WorkflowPersistError,
};
use serde_json::{Value, json};

/// The prompt group the fixture step declares its key under.
const PROMPT_GROUP: &str = "wf-admit-prompts";

/// The scope the mint grants and the run requests. Deliberately implausible
/// as a compiled default — no `main`, no `1` — so an admission that passed
/// on an invented tuple could not masquerade as one that compared the
/// stored grant.
const WF_ID: &str = "wf-admit-c41d";
const ARTIFACT: &str = "github.com/hylla/never-a-default-artifact";
const BRANCH: &str = "operator/typed-this-branch-3b90";
const SNAPSHOT: i64 = 271_828_182;

/// The shipped enrichment workflow, run by name.
const ENRICH_ID: &str = "enrich";
/// The first ingest of a fresh corpus commits ingest-count snapshot 1, stored scaled by the GDD
/// band factor.
const INGESTED_SNAPSHOT: i64 = 1_000_000;

fn hylla_bin() -> &'static str {
    env!("CARGO_BIN_EXE_hylla")
}

/// Writes an executable `/bin/sh` script under `dir` and returns its path.
fn script(dir: &Path, name: &str, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write the script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
        .expect("make the script executable");
    path.to_str().expect("utf8 tempdir").to_owned()
}

/// The sandbox data root, so no db lands in the platform app_data_dir.
fn pinned_root(dir: &Path) -> Utf8PathBuf {
    assert!(
        std::env::var_os("HYLLA_DATA_DIR").is_none(),
        "HYLLA_DATA_DIR must be unset for this test to be hermetic"
    );
    let state = Utf8PathBuf::from_path_buf(dir.join("state")).expect("utf8 tempdir");
    std::fs::create_dir_all(&state).expect("create the data root");
    state
}

/// The environment an in-process run reads: the sandbox data root and nothing else.
fn pinned_config(dir: &Path) -> HostEnv {
    HostEnv::with_data_dir(&pinned_root(dir))
}

async fn settings_in(dir: &Path) -> SettingsDb {
    let path = Utf8PathBuf::from_path_buf(dir.join("state").join("settings.db")).expect("utf8");
    SettingsDb::open(&path)
        .await
        .expect("open the real settings.db")
}

async fn audit_in(dir: &Path) -> AuditDb {
    AuditDb::open(
        dir.join("state")
            .join("audit.db")
            .to_str()
            .expect("utf8 tempdir"),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open the real audit.db")
}

/// The embedding route `hylla serve` resolves at startup, in `settings.db`, which is what
/// every server a run starts reads: it is handed the data root and nothing else.
async fn declare_embedding(settings: &SettingsDb, base_url: &str) {
    for (key, row) in hylla_test_support::embed_content_rows(base_url) {
        let row: Value = serde_json::from_str(&row).expect("fixture row json");
        settings
            .setting_set(key, &row)
            .await
            .expect("declare the embedding route");
    }
}

/// Overrides the shipped claude floors with rows that also vouch `program`, run instead of a
/// real `claude` — everything else stays the policy the product stamps.
async fn vouch_in_the_shipped_floors(settings: &SettingsDb, program: &str) {
    for floor in ["claude-default", "claude-summary"] {
        let shipped = settings
            .deny_set(floor)
            .await
            .expect("read a shipped floor")
            .expect("the floor ships")
            .deny_set;
        settings
            .deny_set_set(
                floor,
                &hylla_test_support::vouching_the_stub(
                    &serde_json::to_value(&shipped).expect("floor serializes"),
                    program,
                )
                .to_string(),
            )
            .await
            .expect("declare the vouched floor");
    }
}

/// A route for `enrichment` over `harness`, under `ceiling` and `floor`, its upstream the real
/// `hylla serve` started as `upstream_command` with `upstream_args`.
async fn declare_route_over(
    settings: &SettingsDb,
    harness: &str,
    (ceiling, floor): (&str, &str),
    (upstream_command, upstream_args): (&str, Vec<String>),
) {
    vouch_in_the_shipped_floors(settings, harness).await;
    settings
        .seed_default_harness_profiles()
        .await
        .expect("seed the shipped profiles");
    let mut profile = settings
        .harness_get("claude")
        .await
        .expect("read a shipped profile")
        .expect("the claude default ships");
    profile.name = "wf-admit-stub".to_owned();
    profile.argv = vec![
        harness.to_owned(),
        format!("--model={}", hylla_settings::MODEL_PLACEHOLDER),
    ];
    profile.output_mode = hylla_settings::OutputMode::Text;
    profile.mcp_seed = Some(json!({"mcpServers": {}}));
    profile.api_auth_mode = hylla_settings::ApiAuthMode::Subscription;
    profile.api_key_env_var = None;
    profile.api_base_url = None;
    settings
        .harness_upsert(&profile)
        .await
        .expect("declare the stub profile");
    settings
        .routes_set(&hylla_settings::AgentRouteRow {
            agent_type: "enrichment".to_owned(),
            kind: "claude".to_owned(),
            profile_name: profile.name.clone(),
            model: "declared-model".to_owned(),
            base_policy_ref: ceiling.to_owned(),
            upstream_command: upstream_command.to_owned(),
            upstream_args,
            upstream_env_names: Vec::new(),
            updated_at: profile.updated_at,
            deny_set_ref: Some(floor.to_owned()),
            effort: None,
        })
        .await
        .expect("declare the route");
}

/// Declares the fixture step's prompt body, so the run leg's render passes and a
/// refusal is attributable to what the test tampers with.
async fn declare_prompt(settings: &SettingsDb) {
    let group = ProfileName::parse(PROMPT_GROUP).expect("well-formed group");
    settings.group_create(&group).await.expect("create group");
    settings
        .prompt_upsert(&[], &group, "enrichment", "summarize", "Summarize.\n")
        .await
        .expect("persist body");
}

/// A route for the declared step's kind over a `/bin/sh` harness that exits cleanly, and the
/// real `hylla serve` the probe lists, so a run that got past admission and the read gates
/// completes and a refusal is attributable to what the test tampers with. With `marker`, the
/// harness TOUCHES it when it runs: the only difference between a run that spawned an agent and
/// one that resolved a declaration and stopped short is whether the program executed.
async fn declare_route(dir: &Path, settings: &SettingsDb, marker: Option<&Path>) {
    let record = marker.map_or_else(String::new, |path| {
        format!(
            "printf 'spawned\\n' > {:?}\n",
            path.to_str().expect("utf8 marker path")
        )
    });
    let harness = script(dir, "harness.sh", &format!("{record}printf 'done\\n'\n"));
    declare_embedding(settings, "http://127.0.0.1:1/v1").await;
    declare_route_over(
        settings,
        &harness,
        ("enrichment", "claude-default"),
        (hylla_bin(), vec!["serve".to_owned()]),
    )
    .await;
}

/// Every link of the chain rendered `Display` and `Debug`, to exhaustion: a
/// read of only the top-level error is blind to a value carried in a
/// `source()`, and a wrapped store error is exactly where one would sit.
fn rendered_chain(err: &anyhow::Error) -> String {
    let mut rendered = format!("{err} {err:#} {err:?} {err:#?}");
    for link in err.chain() {
        rendered.push_str(&format!(" {link} {link:?}"));
    }
    rendered
}

/// A declaration that passes every write gate, so a later refusal is
/// attributable to the tampering alone and not to a fixture that never
/// validated.
fn declared(id: &str, name: &str) -> WorkflowDefinition {
    WorkflowDefinition {
        id: id.to_owned(),
        name: name.to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
        graph: Graph {
            nodes: vec![Node::Agent {
                id: "a".into(),
                agent_type: "enrichment".into(),
                prompt: PromptKey::new(PROMPT_GROUP, "enrichment", "summarize"),
                inputs: Inputs::new(),
                gate: None,
                for_each: None,
            }],
            edges: vec![],
        },
    }
}

fn args(capability: &str) -> WorkflowArgs {
    WorkflowArgs {
        workflow_id: WF_ID.to_owned(),
        artifact_id: ARTIFACT.to_owned(),
        branch: BRANCH.to_owned(),
        snapshot: SNAPSHOT,
        capability: capability.to_owned(),
        hook_seed: 0xd6_2c_9a_11,
    }
}

/// THE ORACLE. A capability nobody minted is REFUSED with the typed
/// [`AdmissionError`], and the token appears nowhere in the refusal it
/// provokes.
///
/// The POSITIVE CONTROL shares the sandbox, the audit db and the settings
/// row: a guard that refused every request would satisfy the refusal arm
/// and fail here, and a handler that admitted nothing at all would satisfy
/// the control and fail the refusal.
#[tokio::test]
async fn workflow_run_refuses_an_unadmitted_capability_and_admits_the_minted_one() {
    let dir = tempfile::tempdir().unwrap();
    let config = pinned_config(dir.path());

    let settings = settings_in(dir.path()).await;
    declared(WF_ID, "Declared")
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompt(&settings).await;
    declare_route(dir.path(), &settings, None).await;
    drop(settings);

    let audit = audit_in(dir.path()).await;
    let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
        .await
        .expect("mint and record the grant this run is admitted under");
    drop(audit);

    let never_minted = "00000000-0000-4000-8000-000000000000";
    assert_ne!(never_minted, minted.token);

    let err = run(&config, args(never_minted))
        .await
        .expect_err("a capability nobody minted must be refused");
    let admission = err
        .downcast_ref::<AdmissionError>()
        .expect("the typed AdmissionError survives the anyhow context");
    assert!(
        matches!(admission, AdmissionError::NotAdmitted),
        "the refusal names why: {admission:?}"
    );

    let rendered = rendered_chain(&err);
    // Non-vacuity: the chain really rendered, so the absence assertions
    // below are scanning text and not an empty string.
    assert!(rendered.contains(WF_ID), "real cause: {rendered}");
    assert!(
        !rendered.contains(never_minted),
        "the presented capability leaked: {rendered}"
    );
    assert!(
        !rendered.contains(&minted.token),
        "a minted capability leaked: {rendered}"
    );

    let report = run(&config, args(&minted.token))
        .await
        .expect("the minted capability admits and the declaration resolves");
    assert_eq!(report.workflow_id, WF_ID);
    assert_eq!(report.name, "Declared");
    // The run id is the ADMITTED lineage's, read off the grant rather than
    // minted here — a run cannot execute under an identity nobody granted.
    assert_eq!(report.run_id, minted.record.workflow_run_id);
}

/// A run whose drive ends on an ENGINE error — here a predicate that throws after
/// the agent ran — is audited over that agent, and the command still fails with
/// the engine's own error.
#[tokio::test]
async fn a_run_that_ends_on_an_engine_error_is_audited_and_still_fails() {
    let dir = tempfile::tempdir().unwrap();
    let config = pinned_config(dir.path());

    let settings = settings_in(dir.path()).await;
    let mut thrown = declared(WF_ID, "Thrown");
    let mut inputs = Inputs::new();
    inputs.insert(
        "answer".to_owned(),
        hylla_workflow::Selector {
            step: "a".to_owned(),
            field: None,
        },
    );
    let empty = || Graph {
        nodes: Vec::new(),
        edges: Vec::new(),
    };
    thrown.graph.nodes.push(Node::Conditional {
        id: "check".to_owned(),
        inputs,
        arms: vec![
            hylla_workflow::Arm {
                predicate: Some("(() => { throw new Error('bad answer'); })()".to_owned()),
                hook_kind: None,
                body: empty(),
            },
            hylla_workflow::Arm {
                predicate: None,
                hook_kind: None,
                body: empty(),
            },
        ],
    });
    thrown.graph.edges.push(hylla_workflow::Edge {
        from: "a".to_owned(),
        to: "check".to_owned(),
    });
    thrown
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompt(&settings).await;
    declare_route(dir.path(), &settings, None).await;
    drop(settings);

    let audit = audit_in(dir.path()).await;
    let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
        .await
        .expect("mint the grant");
    drop(audit);

    let err = run(&config, args(&minted.token))
        .await
        .expect_err("the predicate throws");
    assert!(
        matches!(
            err.downcast_ref::<hylla_runtime::RuntimeError>(),
            Some(hylla_runtime::RuntimeError::Engine(
                hylla_workflow::EngineError::ConditionalHook { .. }
            ))
        ),
        "the engine's own error surfaces: {}",
        rendered_chain(&err)
    );

    let audit = audit_in(dir.path()).await;
    let run_id = &minted.record.workflow_run_id;
    let spawned: Vec<String> = audit
        .runs_by_workflow_run(run_id, None)
        .await
        .expect("the run's agents")
        .items
        .into_iter()
        .map(|a| a.agent_id)
        .collect();
    assert_eq!(spawned.len(), 1, "the one agent before the throw ran");
    let row = audit
        .workflow_audit(run_id)
        .await
        .expect("read")
        .expect("the run that ended on an engine error was audited");
    let recorded: hylla_workflow::AuditReport =
        serde_json::from_str(&row.report_json).expect("the report decodes");
    let audited: Vec<String> = recorded
        .contributions
        .into_iter()
        .map(|c| c.agent_id)
        .collect();
    assert_eq!(audited, spawned);
}

/// THE ORACLE for THIS host's composite resolution source: `hylla workflow run`
/// resolves a declaration's composite reference against the ROWS in
/// `settings.db`, so a composite NOBODY COMPILED runs, and DELETING it refuses.
///
/// `triage` is not a shipped asset, so the accept arm cannot pass against the
/// shipped set; and the marker proves the composite's own step spawned rather
/// than the command resolving something and stopping short. The deletion arm
/// then rules out a host that resolves anything it is handed.
#[tokio::test]
async fn workflow_run_resolves_a_composite_from_its_settings_row() {
    const COMPOSITE: &str = "triage-never-shipped-8f30";

    let dir = tempfile::tempdir().unwrap();
    let config = pinned_config(dir.path());
    let marker = dir.path().join("composite-step-ran");

    let settings = settings_in(dir.path()).await;
    declare_prompt(&settings).await;
    declare_route(dir.path(), &settings, Some(&marker)).await;
    settings
        .composite_upsert(
            COMPOSITE,
            &json!({
                "name": COMPOSITE,
                "schema_version": DEFINITION_SCHEMA_VERSION,
                "body": {
                    "nodes": [ { "kind": "agent", "id": "score",
                                 "agent_type": "enrichment",
                                 "prompt": { "group": PROMPT_GROUP,
                                             "node_type": "enrichment",
                                             "action": "summarize" },
                                 "inputs": {} } ],
                    "edges": []
                }
            }),
        )
        .await
        .expect("store the composite nobody compiled");
    settings
        .workflow_upsert(
            WF_ID,
            "Composite Declared",
            DEFINITION_SCHEMA_VERSION,
            &json!({
                "id": WF_ID,
                "name": "Composite Declared",
                "schema_version": DEFINITION_SCHEMA_VERSION,
                "graph": {
                    "nodes": [ { "kind": "composite", "id": "review",
                                 "composite": COMPOSITE, "inputs": {} } ],
                    "edges": []
                }
            }),
        )
        .await
        .expect("store the declaration verbatim");
    drop(settings);

    let audit = audit_in(dir.path()).await;
    let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
        .await
        .expect("mint the grant this run is admitted under");
    drop(audit);

    let report = run(&config, args(&minted.token))
        .await
        .expect("a composite stored in settings.db must resolve");
    assert_eq!(
        report.status,
        RunStatus::Completed,
        "the composite run did not complete: {:?}",
        report.error
    );
    assert!(
        marker.exists(),
        "the composite's own step never spawned — resolution stopped short"
    );

    // The user DELETES the row: the command must refuse, naming the composite,
    // rather than falling back to any other vocabulary.
    let settings = settings_in(dir.path()).await;
    assert!(
        settings.composite_delete(COMPOSITE).await.expect("delete"),
        "the row must have existed to be deleted"
    );
    drop(settings);

    let err = run(&config, args(&minted.token))
        .await
        .expect_err("a deleted composite must refuse the run");
    let persist = err
        .downcast_ref::<WorkflowPersistError>()
        .expect("the typed WorkflowPersistError survives the anyhow context");
    assert!(
        matches!(
            persist,
            WorkflowPersistError::Composite(
                hylla_workflow::CompositeError::UnknownComposite { composite, .. }
            ) if composite == COMPOSITE
        ),
        "the refusal must name the composite: {persist:?}"
    );
}

/// THE ORACLE. A `workflow_defs` row whose stored body's `schema_version`
/// disagrees with its indexed envelope column is REFUSED, and the typed
/// [`WorkflowPersistError`] survives the `anyhow` context that carries it.
///
/// The POSITIVE CONTROL runs FIRST, on the SAME db and the SAME capability:
/// the untampered declaration resolves and reports its id. A resolution that
/// refused every row would satisfy the refusal arm and fail the control, so
/// only a gate that actually reads the envelope passes both.
///
/// Only the ENVELOPE column is rewritten — the body is byte-identical to the
/// one the control resolved — so the sole difference between the two arms is
/// the disagreement itself.
#[tokio::test]
async fn workflow_run_refuses_a_row_whose_envelope_disagrees_with_its_body() {
    let dir = tempfile::tempdir().unwrap();
    let config = pinned_config(dir.path());

    let settings = settings_in(dir.path()).await;
    declared(WF_ID, "Declared")
        .persist(&settings)
        .await
        .expect("declare the workflow through the write gates");
    declare_prompt(&settings).await;
    declare_route(dir.path(), &settings, None).await;
    drop(settings);

    let audit = audit_in(dir.path()).await;
    let minted = mint_and_record_root(&audit, WF_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
        .await
        .expect("mint and record the grant both arms are admitted under");
    drop(audit);

    let report = run(&config, args(&minted.token))
        .await
        .expect("CONTROL: the well-formed declaration resolves");
    assert_eq!(report.workflow_id, WF_ID);

    // Implausible as a real version, so an envelope read that happened to
    // agree could not be a coincidence.
    const TAMPERED_ENVELOPE_VERSION: i64 = 9_001;
    assert_ne!(TAMPERED_ENVELOPE_VERSION, DEFINITION_SCHEMA_VERSION);
    let body = serde_json::to_value(declared(WF_ID, "Declared")).expect("serialize the body");
    let settings = settings_in(dir.path()).await;
    settings
        .workflow_upsert(WF_ID, "Declared", TAMPERED_ENVELOPE_VERSION, &body)
        .await
        .expect("write the row whose envelope disagrees with its body");
    drop(settings);

    let err = run(&config, args(&minted.token))
        .await
        .expect_err("a row whose envelope disagrees with its body must be refused");
    let cause = err
        .downcast_ref::<WorkflowPersistError>()
        .expect("the typed WorkflowPersistError survives the anyhow context");
    assert!(
        matches!(
            cause,
            WorkflowPersistError::EnvelopeMismatch {
                field: "schema_version",
                ..
            }
        ),
        "the refusal names why: {cause:?}"
    );
}

/// THE ORACLE FOR THE ANNOUNCED RUN ID: `hylla workflow run` writes the admitted run id to
/// stderr BEFORE the run executes, so a caller can poll the run while it is still going.
///
/// The agent is the discriminator: it waits for the announcement in the command's own stderr
/// and exits non-zero when the announcement never comes. A command that printed the id only at
/// its end, or not at all, therefore fails the run itself. Stdout stays the one JSON report.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_run_id_reaches_stderr_before_the_run_executes() {
    const RUN_ID: &str = "wf-announce-run-6d2e";
    let dir = tempfile::tempdir().unwrap();
    let state = pinned_root(dir.path());
    let stderr_path = dir.path().join("stderr.log");
    let announced = format!("hylla workflow run: started run {RUN_ID}");
    // Builtins and absolute paths only: the harness runs with an emptied environment.
    let harness = script(
        dir.path(),
        "waiting-harness.sh",
        &format!(
            "i=0\nwhile [ \"$i\" -lt 300 ]; do\n\
             if /usr/bin/grep -qF {announced:?} {:?}; then printf 'done\\n'; exit 0; fi\n\
             /bin/sleep 0.1\ni=$((i+1))\ndone\nexit 1\n",
            stderr_path.to_str().expect("utf8 stderr path")
        ),
    );

    let settings = settings_in(dir.path()).await;
    declared(WF_ID, "Announced")
        .persist(&settings)
        .await
        .expect("declare the workflow");
    declare_prompt(&settings).await;
    declare_embedding(&settings, "http://127.0.0.1:1/v1").await;
    declare_route_over(
        &settings,
        &harness,
        ("enrichment", "claude-default"),
        (hylla_bin(), vec!["serve".to_owned()]),
    )
    .await;
    drop(settings);

    let audit = audit_in(dir.path()).await;
    let minted = mint_and_record_root(&audit, RUN_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 7)
        .await
        .expect("mint the grant this run is admitted under");
    drop(audit);

    let stderr = std::fs::File::create(&stderr_path).expect("create the stderr file");
    let out = binary()
        .env("HYLLA_DATA_DIR", &state)
        .args(["--json", "workflow", "run", WF_ID])
        .args(["--artifact-id", ARTIFACT, "--branch", BRANCH])
        .args(["--snapshot", &SNAPSHOT.to_string()])
        .args(["--capability", &minted.token, "--hook-seed", "7"])
        .stderr(stderr)
        .output()
        .expect("run hylla workflow run");
    let written = std::fs::read_to_string(&stderr_path).expect("read the stderr file");
    let report: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not the one JSON report ({e}): status={} stdout={} stderr={written}",
            out.status,
            String::from_utf8_lossy(&out.stdout)
        )
    });
    assert_eq!(
        report["status"],
        json!("completed"),
        "the agent never saw the announcement: {report} stderr={written}"
    );
    assert!(out.status.success(), "{report} stderr={written}");
    assert_eq!(report["run_id"], RUN_ID);
    assert!(
        written.lines().any(|line| line == announced),
        "the announcement is its own stderr line: {written}"
    );
    assert!(
        report["output"].is_object(),
        "a completed run reports its output: {report}"
    );
}

/// A sandbox holding one ingested Rust function for the shipped `enrich` drive to summarise:
/// the corpus, an embeddings server the ingest and every server the run starts reach, and the
/// directory the agent records into.
struct Ingested {
    dir: tempfile::TempDir,
    config: Utf8PathBuf,
    records: PathBuf,
    agent: PathBuf,
}

impl Ingested {
    async fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let embed = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
        );
        let embed = format!("{embed}/v1");
        let config = pinned_root(dir.path());
        let records = dir.path().join("records");
        std::fs::create_dir_all(&records).expect("create the record dir");
        let agent = hylla_test_support::build_scripted_node_agent(Path::new(hylla_bin()));

        let settings = settings_in(dir.path()).await;
        declare_embedding(&settings, &embed).await;
        drop(settings);

        let repo = dir.path().join("repo");
        std::fs::create_dir_all(&repo).expect("create the repo");
        hylla_test_support::fixtures::write_rust_crate(
            &repo,
            "pub fn workflowruncommandtarget() -> u32 {\n    7\n}\n",
        );
        let out = Command::new(hylla_bin())
            .env("HYLLA_DATA_DIR", &config)
            .args(["ingest", "repo", repo.to_str().expect("utf8")])
            .args(["--mode", "embeddings", "--artifact-id", ARTIFACT])
            .args(["--branch", BRANCH, "--type", "code"])
            .args(["--prompt-profile", "default"])
            .output()
            .expect("run hylla ingest");
        assert!(out.status.success(), "ingest failed: {}", rendered(&out));
        Self {
            dir,
            config,
            records,
            agent,
        }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    /// A harness that runs `prelude`, then hands the agent its own argv with this sandbox's
    /// `record_dir:` line in front of the prompt, which is the argv's last element. Builtins and
    /// absolute paths only: the harness runs with an emptied environment.
    fn harness(&self, name: &str, prelude: &str) -> String {
        script(
            self.path(),
            name,
            &format!(
                "{prelude}n=$#\ni=0\nfor a in \"$@\"; do\n\
                 i=$((i+1))\n\
                 if [ \"$i\" -eq \"$n\" ]; then prompt=$a; else set -- \"$@\" \"$a\"; fi\n\
                 done\nshift \"$n\"\n\
                 exec \"{}\" \"$@\" \"record_dir: {}\n$prompt\"\n",
                self.agent.display(),
                self.records.display()
            ),
        )
    }

    async fn mint(&self, run_id: &str, workflow_id: &str) -> String {
        let audit = audit_in(self.path()).await;
        mint_and_record_root(
            &audit,
            run_id,
            workflow_id,
            ARTIFACT,
            BRANCH,
            INGESTED_SNAPSHOT,
            7,
        )
        .await
        .expect("mint the grant this run is admitted under")
        .token
    }

    /// `hylla workflow run` on the binary, over `command`'s environment.
    fn run(&self, mut command: Command, workflow_id: &str, capability: &str) -> Output {
        command
            .env("HYLLA_DATA_DIR", &self.config)
            .args(["--json", "workflow", "run"])
            .arg(workflow_id)
            .args(["--artifact-id", ARTIFACT, "--branch", BRANCH])
            .args(["--snapshot", &INGESTED_SNAPSHOT.to_string()])
            .args(["--capability", capability, "--hook-seed", "7"])
            .output()
            .expect("run hylla workflow run")
    }

    /// The run's report, which it prints whatever its disposition.
    fn report(&self, out: &Output) -> Value {
        serde_json::from_slice(&out.stdout)
            .unwrap_or_else(|e| panic!("no JSON report ({e}): {}", rendered(out)))
    }

    /// Every agent's account of itself, so a failed drive says what the agents met.
    fn records(&self) -> Vec<Value> {
        std::fs::read_dir(&self.records)
            .expect("read the records")
            .map(|entry| entry.expect("entry").path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .map(|path| {
                serde_json::from_str(&std::fs::read_to_string(path).expect("read a record"))
                    .expect("a record is JSON")
            })
            .collect()
    }
}

fn rendered(out: &Output) -> String {
    format!(
        "status={} stdout={} stderr={}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// The run completed, or a failure naming what the agents met.
fn assert_completed(ingested: &Ingested, out: &Output) -> Value {
    let report = ingested.report(out);
    assert_eq!(
        report["status"],
        json!("completed"),
        "{}\nrecords: {:#?}",
        rendered(out),
        ingested
            .records()
            .iter()
            .map(|r| (&r["node_id"], &r["failure"], &r["own_write"]))
            .collect::<Vec<_>>()
    );
    assert!(out.status.success(), "{}", rendered(out));
    report
}

/// A `PATH` holding no `lagom`: every agent is gated by this `hylla` binary or not at all.
fn path_without_lagom() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let kept: Vec<PathBuf> = std::env::split_paths(&path)
        .filter(|dir| !dir.join("lagom").exists())
        .collect();
    std::env::join_paths(kept).expect("PATH entries rejoin")
}

fn binary() -> Command {
    let mut command = Command::new(hylla_bin());
    command.env("PATH", path_without_lagom());
    command
}

/// THE ORACLE FOR THE ENRICHMENT ENTRY POINT: on a fresh install, with no
/// definition anyone authored, `hylla workflow run enrich` resolves the
/// SHIPPED definition, renders its shipped prompt, compiles the enrichment
/// authority overlay at the admitted scope, and SPAWNS the declared agent.
///
/// Nothing here persists a definition or a prompt — that is the whole
/// property. The only declaration is a user ROUTE over a recording harness,
/// which the shipped route must never overwrite.
///
/// THE MARKER IS THE DISCRIMINATOR. A report naming a status is satisfied by
/// a run that resolved a declaration and spawned nothing; the marker exists
/// only if the declared program actually executed. And reaching the spawn at
/// all means `compile_authority_overlay` and `verify_authority_pins` both
/// accepted the pins minted from the ADMITTED scope, so a run whose agent
/// was pinned to some other artifact or branch could not have got here.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_install_runs_the_shipped_enrichment_definition_by_name() {
    let ingested = Ingested::new().await;
    let marker = ingested.path().join("agent-ran");
    let harness = ingested.harness(
        "marking-harness.sh",
        &format!(
            "printf 'spawned\\n' > {:?}\n",
            marker.to_str().expect("utf8")
        ),
    );

    let settings = settings_in(ingested.path()).await;
    assert!(
        settings
            .workflow_get(ENRICH_ID)
            .await
            .expect("read")
            .is_none(),
        "nothing may declare the enrichment workflow before the run seeds it"
    );
    declare_route_over(
        &settings,
        &harness,
        ("summary", "claude-summary"),
        (hylla_settings::HYLLA_PLACEHOLDER, vec!["serve".to_owned()]),
    )
    .await;
    drop(settings);

    let capability = ingested.mint(ENRICH_ID, ENRICH_ID).await;
    let out = ingested.run(binary(), ENRICH_ID, &capability);
    let report = assert_completed(&ingested, &out);

    assert_eq!(report["workflow_id"], ENRICH_ID);
    assert_eq!(report["run_id"], ENRICH_ID);
    assert!(
        marker.exists(),
        "no agent was spawned — the entry point resolved a declaration and stopped short"
    );

    // The finished run is audited over the agents its fan-out spawned inside one step —
    // agents the run's event log never names one by one.
    let audit = audit_in(ingested.path()).await;
    let agents = audit
        .runs_by_workflow_run(ENRICH_ID, None)
        .await
        .expect("the run's agents")
        .items;
    assert!(!agents.is_empty(), "the fan-out's agents name their run");
    let row = audit
        .workflow_audit(ENRICH_ID)
        .await
        .expect("read")
        .expect("the finished run was audited");
    assert_eq!(row.workflow_id, ENRICH_ID);
    let recorded: hylla_workflow::AuditReport =
        serde_json::from_str(&row.report_json).expect("the report decodes");
    let mut audited: Vec<&str> = recorded
        .contributions
        .iter()
        .map(|c| c.agent_id.as_str())
        .collect();
    let mut spawned: Vec<&str> = agents.iter().map(|a| a.agent_id.as_str()).collect();
    audited.sort_unstable();
    spawned.sort_unstable();
    spawned.dedup();
    assert_eq!(
        audited, spawned,
        "one contribution per agent the fan-out spawned, however many times"
    );
    let produced: i64 = agents
        .iter()
        .map(|a| a.output_bytes.expect("a promoted agent records its bytes"))
        .sum();
    recorded
        .validate_partition(
            spawned.len(),
            u64::try_from(produced).expect("non-negative"),
        )
        .expect("the recorded report is a partition over the run's agents");
}

/// THE ORACLE FOR THE SHIPPED ROUTE: on a fresh install nobody declares a
/// route, and `hylla workflow run enrich` still spawns — through the SEEDED
/// `enrichment` route and the SEEDED `claude` profile — with the route's
/// declared model in the harness argv, and every audit row names that same
/// model.
///
/// Only the profile's PROGRAM PATH is edited, as a user pointing the default at
/// their own binary would: its `argv[0]` becomes a recorder that writes every
/// argument it receives. The route — its model, policy refs and `{hylla}`
/// upstream — and the profile's placed `--model={model}` stay exactly as shipped;
/// the shipped deny floor only gains a vouch for the recorder's path.
///
/// Red without the change: no seeded route means `UnroutedStep`; a profile
/// argv the model never reaches means the recorded argv lacks it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_install_runs_enrich_through_the_seeded_route_with_its_model_in_argv() {
    let ingested = Ingested::new().await;
    let argv_log = ingested.path().join("argv.log");
    let recorder = ingested.harness(
        "claude-recorder.sh",
        &format!(
            "for a in \"$@\"; do printf '%s\\n' \"$a\"; done > {:?}\n",
            argv_log.to_str().expect("utf8 log path")
        ),
    );

    let settings = settings_in(ingested.path()).await;
    vouch_in_the_shipped_floors(&settings, &recorder).await;
    assert!(
        settings
            .routes_get("enrichment")
            .await
            .expect("read")
            .is_none(),
        "a fresh install declares no route before the defaults are seeded"
    );
    settings
        .seed_default_agent_routes()
        .await
        .expect("seed the shipped routes");
    let shipped = settings
        .routes_get("enrichment")
        .await
        .expect("read")
        .expect("the enrichment route ships");
    let mut profile = settings
        .harness_get(&shipped.profile_name)
        .await
        .expect("read")
        .expect("the route's profile ships");
    assert!(
        profile
            .argv
            .iter()
            .any(|a| a.contains(hylla_settings::MODEL_PLACEHOLDER)),
        "the shipped profile must place the model: {:?}",
        profile.argv
    );
    profile.argv[0] = recorder;
    settings
        .harness_upsert(&profile)
        .await
        .expect("repoint argv[0]");
    drop(settings);

    let capability = ingested.mint(ENRICH_ID, ENRICH_ID).await;
    let out = ingested.run(binary(), ENRICH_ID, &capability);
    assert_completed(&ingested, &out);

    let recorded = std::fs::read_to_string(&argv_log).expect("the harness recorded its argv");
    let recorded: Vec<&str> = recorded.lines().collect();
    let placed = format!("--model={}", shipped.model);
    assert!(
        recorded.contains(&placed.as_str()),
        "the route's model must reach argv as {placed}: {recorded:?}"
    );
    assert!(
        !recorded
            .iter()
            .any(|a| a.contains(hylla_settings::MODEL_PLACEHOLDER)),
        "an unsubstituted placeholder reached the harness: {recorded:?}"
    );

    // Audit rows key on the workflow DEFINITION id: one per agent, one agent per node.
    let runs = audit_in(ingested.path())
        .await
        .runs_by_workflow(ENRICH_ID, None)
        .await
        .expect("read audit runs")
        .items;
    assert!(!runs.is_empty(), "no agent run was audited");
    for run in &runs {
        assert_eq!(
            run.model, shipped.model,
            "the audit row must name the model the harness ran: {run:?}"
        );
    }
}

/// THE ORACLE FOR THE ENTRY POINT'S OWN SEED: on a settings.db nothing has
/// written to, `workflow run` seeds the shipped route ITSELF, its upstream the
/// `{hylla}` placeholder the running binary fills in, and that seeded route runs
/// unedited.
///
/// The bare `claude` harness is found through the `PATH` the shipped profile
/// passes. It records its environment, so the pass-through is proved at the child:
/// `PATH` and `HOME` arrive with the spawning process's values, and
/// `ANTHROPIC_API_KEY`, set here and declared nowhere, does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_fresh_db_run_seeds_its_own_route_and_spawns_through_the_passed_path() {
    let ingested = Ingested::new().await;
    let bin = ingested.path().join("bin");
    std::fs::create_dir_all(&bin).expect("create bin");
    let home = ingested.path().join("home");
    std::fs::create_dir_all(&home).expect("create home");
    let env_log = ingested.path().join("env.log");
    let claude = ingested.harness(
        "claude",
        &format!(
            "/usr/bin/env > {:?}\n",
            env_log.to_str().expect("utf8 log path")
        ),
    );
    std::fs::rename(&claude, bin.join("claude")).expect("put the harness on PATH");

    let path = format!(
        "{}:{}",
        bin.to_str().expect("utf8 bin"),
        path_without_lagom().to_str().expect("utf8 PATH")
    );
    let scrubbed = || {
        let mut command = Command::new(hylla_bin());
        command
            .env("PATH", &path)
            .env("HOME", &home)
            .env("ANTHROPIC_API_KEY", "undeclared-must-not-pass");
        command
    };

    // Admitted, seeded, then refused before any probe: nothing is spawned.
    const UNDECLARED: &str = "no-such-workflow";
    let capability = ingested.mint("seed-only", UNDECLARED).await;
    let refused = ingested.run(scrubbed(), UNDECLARED, &capability);
    assert!(!refused.status.success(), "{}", rendered(&refused));
    assert!(
        String::from_utf8_lossy(&refused.stderr).contains(UNDECLARED),
        "{}",
        rendered(&refused)
    );

    let settings = settings_in(ingested.path()).await;
    let route = settings
        .routes_get("enrichment")
        .await
        .expect("read")
        .expect("the run seeded the shipped route");
    assert_eq!(route.upstream_command, hylla_settings::HYLLA_PLACEHOLDER);
    drop(settings);

    let capability = ingested.mint(ENRICH_ID, ENRICH_ID).await;
    let out = ingested.run(scrubbed(), ENRICH_ID, &capability);
    assert_completed(&ingested, &out);

    let recorded = std::fs::read_to_string(&env_log).expect("the harness ran and recorded");
    let vars: Vec<&str> = recorded.lines().collect();
    assert!(
        vars.contains(&format!("PATH={path}").as_str()),
        "PATH must pass: {vars:?}"
    );
    assert!(
        vars.contains(&format!("HOME={}", home.display()).as_str()),
        "HOME must pass: {vars:?}"
    );
    assert!(
        !vars.iter().any(|v| v.starts_with("ANTHROPIC_API_KEY=")),
        "an undeclared variable reached the harness: {vars:?}"
    );
}

/// LIVE TIER, opt-in: the seeded route and profile, unedited, drive a REAL
/// `claude` — found through the passed `PATH`, logged in under the passed
/// `HOME` — on its subscription login, over the real `hylla serve` and a real
/// ingest. Opt in with `HYLLA_TEST_HARNESS=1` and `ANTHROPIC_API_KEY` UNSET — a
/// set key would bill the API rather than prove the subscription default. Not
/// opted in is a named SKIP printed to stderr, never a pass.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "spawns real `claude` on subscription auth; set HYLLA_TEST_HARNESS=1, unset ANTHROPIC_API_KEY, run with --run-ignored"]
async fn live_seeded_enrichment_route_runs_real_claude_on_subscription() {
    if std::env::var("HYLLA_TEST_HARNESS").as_deref() != Ok("1") {
        eprintln!("SKIP live_seeded_enrichment_route: HYLLA_TEST_HARNESS!=1");
        return;
    }
    assert!(
        std::env::var_os("ANTHROPIC_API_KEY").is_none(),
        "unset ANTHROPIC_API_KEY: this tier proves the subscription default"
    );
    assert!(
        std::env::var_os("PATH").is_some_and(|paths| {
            std::env::split_paths(&paths).any(|p| p.join("claude").is_file())
        }),
        "HYLLA_TEST_HARNESS=1 but no `claude` on PATH"
    );

    let ingested = Ingested::new().await;
    let capability = ingested.mint(ENRICH_ID, ENRICH_ID).await;
    let out = ingested.run(binary(), ENRICH_ID, &capability);
    assert_eq!(
        ingested.report(&out)["status"],
        json!("completed"),
        "real claude run did not complete: {}",
        rendered(&out)
    );
}
