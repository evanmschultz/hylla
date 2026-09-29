//! A suspended run is resumed by the developer by RUN ID ALONE — no capability held — from a
//! process that shares nothing with the one that suspended it, and every way that resume can be
//! wrong is refused by name before anything is minted.
//!
//! "Process" here is a set of FRESH HANDLES on the same files: a new `settings.db`, `audit.db` and
//! host per phase, so nothing the suspending phase held in memory can carry the resume.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hylla_audit::{AdmissionRecord, AuditDb};
use hylla_config::{
    Cascade, DataDirs, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORKFLOW_RUN_DEFAULTS_TOML,
    resolve_data_dirs,
};
use hylla_runtime::RuntimeError;
use hylla_runtime::admission::{AdmissionError, mint_and_record_root};
use hylla_runtime::run::{
    DeclaredRunError, DeclaredRunHost, admit_resume, resume_as_developer, resume_declared,
    run_declared,
};
use hylla_settings::{AgentRouteRow, ApiAuthMode, GateOpen, OutputMode, ProfileName, SettingsDb};
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Edge, EngineError, EventEmitter, Gate, GateExpiry, Graph, Inputs,
    Node, PromptKey, RunStatus, Selector, WorkflowDefinition,
};
use serde_json::{Value, json};
use tempfile::TempDir;

const WF_ID: &str = "wf-dev-resume-5c1e";
const WF_OTHER: &str = "wf-dev-resume-other-5c1e";
const RUN_ID: &str = "run-dev-resume-5c1e";
const ARTIFACT: &str = "github.com/hylla/dev-resume-artifact";
const BRANCH: &str = "operator/dev-resume-branch";
const SNAPSHOT: i64 = 604_811;
const HOOK_SEED: u64 = 0xD0_5EED;
const AGENT: &str = "dev-resume-agent";
const PROMPT_GROUP: &str = "dev-resume-group";
const NODE_TYPE: &str = "dev-resume.step";
const ACTION: &str = "generate";
const GATED: &str = "draft";
const AFTER: &str = "publish";
const ANSWER: &str = "approved by the developer";
const HOUR_MS: u64 = 3_600_000;

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}")).expect("write stub");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod stub");
}

/// Where [`stub_upstream`] appends the working dir of every start.
fn upstream_starts(dir: &Path) -> PathBuf {
    dir.join("upstream-cwds.txt")
}

/// Answers `initialize` and `tools/list` with the sealed enrichment ceiling's tools, after
/// appending its own working dir to [`upstream_starts`].
fn stub_upstream(dir: &Path) -> PathBuf {
    let tools: Vec<Value> = [
        "hylla_enrichment_context",
        "hylla_submit_summary",
        "hylla_enrichment_ready",
        "hylla_search",
        "hylla_node_full",
    ]
    .into_iter()
    .map(|name| {
        json!({
            "name": name,
            "inputSchema": {
                "type": "object",
                "properties": {
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "version_pin": {"type": "string"}
                },
                "required": ["artifact_id", "branch", "version_pin"]
            }
        })
    })
    .collect();
    let initialize = json!({"jsonrpc": "2.0", "id": 1, "result": {
        "protocolVersion": "2025-11-25", "capabilities": {},
        "serverInfo": {"name": "stub", "version": "0.0.0"}}});
    let listing = json!({"jsonrpc": "2.0", "id": 2, "result": {"tools": tools}});
    let path = dir.join("upstream.sh");
    write_script(
        &path,
        &format!(
            "pwd -P >> '{starts}'\n\
             while IFS= read -r line; do\n\
             case \"$line\" in\n\
             *'\"method\":\"initialize\"'*) printf '%s\\n' '{initialize}' ;;\n\
             *'\"method\":\"tools/list\"'*) printf '%s\\n' '{listing}' ;;\n\
             esac\n\
             done\n",
            starts = upstream_starts(dir).display()
        ),
    );
    path
}

/// A two-step definition whose FIRST step is gated and whose second consumes the answer.
fn definition(id: &str, name: &str, gate_timeout_ms: u64) -> WorkflowDefinition {
    let step = |id: &str, inputs: Inputs, gate: Option<Gate>| Node::Agent {
        id: id.to_owned(),
        agent_type: AGENT.to_owned(),
        prompt: PromptKey::new(PROMPT_GROUP, NODE_TYPE, ACTION),
        inputs,
        gate,
        for_each: None,
    };
    let mut after_inputs = Inputs::new();
    after_inputs.insert(
        "reply".to_owned(),
        Selector {
            step: GATED.to_owned(),
            field: Some("answer".to_owned()),
        },
    );
    WorkflowDefinition {
        id: id.to_owned(),
        name: name.to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        graph: Graph {
            nodes: vec![
                step(
                    GATED,
                    Inputs::new(),
                    Some(Gate {
                        recipient: Some("developer".to_owned()),
                        timeout_ms: Some(gate_timeout_ms),
                        on_expiry: Some(GateExpiry::Fail),
                    }),
                ),
                step(AFTER, after_inputs, None),
            ],
            edges: vec![Edge {
                from: GATED.to_owned(),
                to: AFTER.to_owned(),
            }],
        },
    }
}

/// Every declaration a run resolves from the cascade: data dir under `root` and run bounds.
fn cascade(root: &Path) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(Layer::defaults(WORKFLOW_RUN_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        root.join("data").to_str().expect("utf8 tempdir").to_owned(),
    ))));
    cascade
}

/// One data dir, declared once; every phase opens its own handles onto it.
struct Fixture {
    tmp: TempDir,
    dirs: DataDirs,
}

impl Fixture {
    /// Declares [`WF_ID`] with a gate timing out after `gate_timeout_ms`, its prompt and a stub
    /// route.
    async fn declare(gate_timeout_ms: u64) -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let dirs = resolve_data_dirs(&cascade(tmp.path()), None).expect("data dirs resolve");
        assert!(
            dirs.root.path.as_std_path().starts_with(tmp.path()),
            "the test resolved a data dir outside its tempdir: {}",
            dirs.root.path
        );
        std::fs::create_dir_all(dirs.root.path.as_std_path()).expect("create data root");

        let settings = SettingsDb::open(&dirs.settings_db.path)
            .await
            .expect("open settings.db");
        definition(WF_ID, "Developer Resume", gate_timeout_ms)
            .persist(&settings)
            .await
            .expect("declare the workflow");
        let group = ProfileName::parse(PROMPT_GROUP).expect("group name");
        settings.group_create(&group).await.expect("prompt group");
        settings
            .prompt_upsert(&[], &group, NODE_TYPE, ACTION, "Do the step.\n")
            .await
            .expect("prompt body");

        let harness = tmp.path().join("harness.sh");
        write_script(&harness, "printf 'stub harness done\\n'\n");

        // The route's deny set is the SHIPPED default rather than a hand-written one: the spawn
        // reads whatever the set says, so a test set that drifted from the shipped one would
        // exercise a policy nobody ships.
        //
        // ONE field changes — `argv_allow` names the stub binary this probe actually runs,
        // because the shipped list vouches `claude` and a program nothing here executes would
        // leave the run refused at its own program name.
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
                    harness.to_str().expect("utf8"),
                )
                .to_string(),
            )
            .await
            .expect("declare the stub floor");
        let upstream = stub_upstream(tmp.path());
        settings
            .seed_default_harness_profiles()
            .await
            .expect("seed shipped profiles");
        let mut profile = settings
            .harness_get("claude")
            .await
            .expect("read shipped profile")
            .expect("the claude default ships");
        profile.name = "dev-resume-stub".to_owned();
        profile.argv = vec![
            harness.to_str().expect("utf8").to_owned(),
            format!("--model={}", hylla_settings::MODEL_PLACEHOLDER),
        ];
        profile.output_mode = OutputMode::Text;
        profile.mcp_seed = Some(json!({"mcpServers": {}}));
        profile.api_auth_mode = ApiAuthMode::Subscription;
        profile.api_key_env_var = None;
        profile.api_base_url = None;
        profile.timeout_ms = 30_000;
        settings
            .harness_upsert(&profile)
            .await
            .expect("stub profile");
        settings
            .routes_set(&AgentRouteRow {
                agent_type: AGENT.to_owned(),
                kind: "claude".to_owned(),
                profile_name: profile.name.clone(),
                model: "declared-dev-resume-model".to_owned(),
                base_policy_ref: "enrichment".to_owned(),
                upstream_command: upstream.to_str().expect("utf8").to_owned(),
                upstream_args: Vec::new(),
                upstream_env_names: Vec::new(),
                updated_at: profile.updated_at,
                deny_set_ref: Some("claude-default-stub".to_owned()),
                effort: None,
            })
            .await
            .expect("declare the route");
        Self { tmp, dirs }
    }

    async fn settings(&self) -> SettingsDb {
        SettingsDb::open(&self.dirs.settings_db.path)
            .await
            .expect("open settings.db")
    }

    async fn audit(&self) -> AuditDb {
        AuditDb::open(&self.dirs.audit_db().path)
            .await
            .expect("open audit.db")
    }

    /// A fresh "process": new handles on every store, nothing carried from the last.
    async fn host(&self) -> DeclaredRunHost {
        // The event-id generator is per emitter; a fresh one must not mint into the millisecond
        // the previous phase's emitter last used.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let cascade = cascade(self.tmp.path());
        DeclaredRunHost::new(
            self.settings().await,
            self.audit().await,
            resolve_data_dirs(&cascade, None).expect("data dirs resolve"),
            cascade,
            hylla_work::Author::new("dev-resume-test").expect("author"),
            hylla_runtime::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
        )
    }

    /// PROCESS A: mint the root grant for `run_id`, drive the run to its gate, and drop every
    /// handle. Returns the grant's token.
    async fn suspend(&self, run_id: &str) -> String {
        let audit = self.audit().await;
        let minted = mint_and_record_root(&audit, run_id, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
            .await
            .expect("mint the grant");
        drop(audit);
        let host = self.host().await;
        let report = run_declared(
            &host,
            &minted.token,
            WF_ID,
            ARTIFACT,
            BRANCH,
            SNAPSHOT,
            HOOK_SEED,
        )
        .await
        .expect("the first drive runs");
        assert_eq!(report.status, RunStatus::Suspended, "{:?}", report.error);
        assert_eq!(
            report.suspended.as_ref().map(|g| g.step_key.as_str()),
            Some(GATED)
        );
        minted.token
    }

    async fn lineage(&self, root: &str) -> Vec<AdmissionRecord> {
        self.audit()
            .await
            .admissions_under_root(root)
            .await
            .expect("read the lineage")
    }

    /// The refusal-path invariant: nothing was minted, so the lineage is the root alone.
    async fn assert_nothing_minted(&self, root: &str) {
        let lineage = self.lineage(root).await;
        assert_eq!(
            lineage
                .iter()
                .map(|r| r.workflow_run_id.as_str())
                .collect::<Vec<_>>(),
            vec![root],
            "a refused resume minted an admission"
        );
    }
}

fn engine_refusal(err: &DeclaredRunError) -> &EngineError {
    match err {
        DeclaredRunError::Runtime(inner) => match inner.as_ref() {
            RuntimeError::Engine(engine) => engine,
            other => panic!("expected an engine refusal, got {other:?}"),
        },
        other => panic!("expected a runtime refusal, got {other:?}"),
    }
}

fn runtime_refusal(err: &DeclaredRunError) -> &RuntimeError {
    match err {
        DeclaredRunError::Runtime(inner) => inner.as_ref(),
        other => panic!("expected a runtime refusal, got {other:?}"),
    }
}

/// THE ORACLE. Process A suspends the run; process B, holding no capability and none of A's
/// memory, resumes it by run id and completes it. The resume is attributable: a CHILD admission
/// descends from the run's root at depth 1 over the identical scope, and the step after the gate
/// names the answer event as its cause.
#[tokio::test(flavor = "multi_thread")]
async fn developer_resumes_a_run_suspended_by_another_process_by_run_id_alone() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;

    let host = fixture.host().await;
    let report = resume_as_developer(&host, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect("the developer resume runs");
    assert_eq!(report.run_id, RUN_ID);
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    drop(host);

    let lineage = fixture.lineage(RUN_ID).await;
    assert_eq!(lineage.len(), 2, "root plus one resume child: {lineage:?}");
    let (root, child) = (&lineage[0], &lineage[1]);
    assert_eq!(root.workflow_run_id, RUN_ID);
    assert_eq!(child.root_workflow_run_id, RUN_ID);
    assert_eq!(child.parent_workflow_run_id.as_deref(), Some(RUN_ID));
    assert_eq!(child.depth, root.depth + 1);
    assert_ne!(child.workflow_run_id, RUN_ID);
    assert_ne!(child.capability_hash, root.capability_hash);
    assert_eq!(
        (&child.artifact_id, &child.branch, child.snapshot),
        (&root.artifact_id, &root.branch, root.snapshot),
        "a resume never moves the run's scope"
    );
    let ancestry: Vec<String> =
        serde_json::from_str(&child.definition_ancestry).expect("ancestry decodes");
    assert_eq!(ancestry, vec![WF_ID.to_owned(), WF_ID.to_owned()]);

    let log = EventEmitter::new(fixture.settings().await, 16)
        .events_after(None, Some(RUN_ID), None)
        .await
        .expect("read the run's event log");
    assert!(!log.truncated, "the run's log was drained");
    let answers: Vec<_> = log
        .items
        .iter()
        .filter(|e| e.name.wire() == "human_gate_resumed")
        .collect();
    assert_eq!(answers.len(), 1, "one answer event: {answers:?}");
    assert_eq!(answers[0].payload["answer"], ANSWER);
    let started: Vec<_> = log
        .items
        .iter()
        .filter(|e| e.name.wire() == "step_started" && e.step_key.as_deref() == Some(AFTER))
        .collect();
    assert_eq!(started.len(), 1, "the step after the gate ran once");
    assert_eq!(
        started[0].caused_by.as_ref(),
        Some(&answers[0].id),
        "the resumed step names the answer as its cause"
    );
    let gated_starts = log
        .items
        .iter()
        .filter(|e| e.name.wire() == "step_started" && e.step_key.as_deref() == Some(GATED))
        .count();
    assert_eq!(gated_starts, 1, "the gated step never re-ran");
}

/// Every upstream a declared run starts for itself, on the first drive and on the resume, runs
/// in a RunDir under the host's `agent-runs`, never under this process's working dir: that dir is
/// whatever checkout the host was launched from.
#[tokio::test(flavor = "multi_thread")]
async fn every_upstream_a_declared_run_starts_runs_under_the_hosts_run_root() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    let report = resume_as_developer(&fixture.host().await, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect("the developer resume runs");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

    let runs = fixture
        .dirs
        .agent_runs()
        .path
        .as_std_path()
        .join("runs")
        .canonicalize()
        .expect("the runs made their RunDir tree");
    let starts = std::fs::read_to_string(upstream_starts(fixture.tmp.path()))
        .expect("the runs started the upstream");
    assert!(
        starts.lines().count() >= 2,
        "the drive and the resume each probe the route: {starts:?}"
    );
    for start in starts.lines() {
        assert!(
            Path::new(start).starts_with(&runs),
            "an upstream ran in {start}, not a RunDir under {}",
            runs.display()
        );
    }
}

/// A run whose definition was removed after it suspended has nothing to resume under.
#[tokio::test(flavor = "multi_thread")]
async fn developer_resume_refuses_an_unknown_definition() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    assert!(
        fixture
            .settings()
            .await
            .workflow_delete(WF_ID)
            .await
            .expect("delete")
    );

    let host = fixture.host().await;
    let err = resume_as_developer(&host, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect_err("no definition is declared");
    match &err {
        DeclaredRunError::UnknownDefinition { workflow_id } => assert_eq!(workflow_id, WF_ID),
        other => panic!("got {other:?}"),
    }
    fixture.assert_nothing_minted(RUN_ID).await;
}

/// An answered gate is not waiting, and neither is a gate the run never opened.
#[tokio::test(flavor = "multi_thread")]
async fn developer_resume_refuses_a_gate_that_is_not_waiting() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;

    let host = fixture.host().await;
    let err = resume_as_developer(&host, RUN_ID, AFTER, json!(ANSWER))
        .await
        .expect_err("that step has no gate");
    assert!(
        matches!(
            engine_refusal(&err),
            EngineError::GateNotWaiting { run_id, step_key, state: "absent" }
                if run_id == RUN_ID && step_key == AFTER
        ),
        "{err:?}"
    );
    fixture.assert_nothing_minted(RUN_ID).await;

    resume_as_developer(&host, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect("the first answer resumes");
    let children = fixture.lineage(RUN_ID).await.len();

    let err = resume_as_developer(&fixture.host().await, RUN_ID, GATED, json!("again"))
        .await
        .expect_err("an answered gate is not waiting");
    assert!(
        matches!(
            engine_refusal(&err),
            EngineError::GateNotWaiting { run_id, step_key, state: "answered" }
                if run_id == RUN_ID && step_key == GATED
        ),
        "{err:?}"
    );
    assert_eq!(
        fixture.lineage(RUN_ID).await.len(),
        children,
        "the refused second answer minted an admission"
    );
}

/// Past its declared deadline the gate belongs to its expiry action, not to a late answer.
#[tokio::test(flavor = "multi_thread")]
async fn developer_resume_refuses_an_expired_gate() {
    let fixture = Fixture::declare(300).await;
    fixture.suspend(RUN_ID).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;

    let host = fixture.host().await;
    let err = resume_as_developer(&host, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect_err("the gate expired");
    assert!(
        matches!(
            engine_refusal(&err),
            EngineError::GateExpired { run_id, step_key, .. }
                if run_id == RUN_ID && step_key == GATED
        ),
        "{err:?}"
    );
    fixture.assert_nothing_minted(RUN_ID).await;
}

/// A gate naming a workflow the run was never admitted for is not this run's to resume under
/// that workflow — even though that workflow is declared.
#[tokio::test(flavor = "multi_thread")]
async fn developer_resume_refuses_a_gate_naming_a_workflow_the_run_was_never_admitted_for() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    let settings = fixture.settings().await;
    definition(WF_OTHER, "Other", HOUR_MS)
        .persist(&settings)
        .await
        .expect("declare the other workflow");
    let waiting = settings
        .gate_get(RUN_ID, GATED)
        .await
        .expect("read")
        .expect("the run's gate")
        .open
        .waiting_event;
    settings
        .gate_open(&GateOpen {
            run_id: RUN_ID.to_owned(),
            step_key: "forged".to_owned(),
            workflow_id: WF_OTHER.to_owned(),
            recipient: "developer".to_owned(),
            timeout_ms: 3_600_000,
            deadline_ms: i64::MAX,
            on_expiry: json!("fail"),
            waiting_event: waiting,
        })
        .await
        .expect("a gate row naming another workflow");
    drop(settings);

    let host = fixture.host().await;
    let err = resume_as_developer(&host, RUN_ID, "forged", json!(ANSWER))
        .await
        .expect_err("the run was never admitted for that workflow");
    match &err {
        DeclaredRunError::Admission(AdmissionError::DefinitionNotInAncestry {
            requested_definition_id,
        }) => assert_eq!(requested_definition_id, WF_OTHER),
        other => panic!("got {other:?}"),
    }
    fixture.assert_nothing_minted(RUN_ID).await;
}

/// A token minted for ANOTHER run never resumes this one, on either resume entry point.
#[tokio::test(flavor = "multi_thread")]
async fn capability_resume_refuses_a_token_minted_for_another_run() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    let audit = fixture.audit().await;
    let foreign = mint_and_record_root(
        &audit,
        "run-dev-resume-foreign",
        WF_ID,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        2,
    )
    .await
    .expect("a grant for another run");

    let err = admit_resume(
        &audit,
        &foreign.token,
        RUN_ID,
        definition(WF_ID, "Developer Resume", HOUR_MS),
    )
    .await
    .expect_err("minted for another run");
    assert!(
        matches!(
            err,
            AdmissionError::ScopeMismatch {
                column: "workflow_run_id"
            }
        ),
        "{err:?}"
    );
    drop(audit);

    let host = fixture.host().await;
    let err = resume_declared(
        &host,
        &foreign.token,
        RUN_ID,
        GATED,
        json!(ANSWER),
        HOOK_SEED,
    )
    .await
    .expect_err("minted for another run");
    assert!(
        matches!(
            err,
            DeclaredRunError::Admission(AdmissionError::ScopeMismatch {
                column: "workflow_run_id"
            })
        ),
        "{err:?}"
    );
    let gate = fixture
        .settings()
        .await
        .gate_get(RUN_ID, GATED)
        .await
        .expect("read")
        .expect("gate");
    assert_eq!(
        gate.status,
        hylla_settings::GateStatus::Waiting,
        "no answer landed"
    );
}

/// The capability resume presents a seed; any seed but the one the run was driven with re-keys
/// every conditional's cache, so it is refused naming the run and the gate.
#[tokio::test(flavor = "multi_thread")]
async fn capability_resume_refuses_a_hook_seed_the_run_was_not_driven_with() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let token = fixture.suspend(RUN_ID).await;

    let host = fixture.host().await;
    let err = resume_declared(&host, &token, RUN_ID, GATED, json!(ANSWER), HOOK_SEED + 1)
        .await
        .expect_err("a different seed");
    match runtime_refusal(&err) {
        RuntimeError::SeedMismatch { run_id, gate } => {
            assert_eq!(run_id, RUN_ID);
            assert_eq!(gate.as_deref(), Some(GATED));
        }
        other => panic!("got {other:?}"),
    }

    // Control: the SAME call under the driven seed resumes, so the refusal above was the seed's.
    let report = resume_declared(&host, &token, RUN_ID, GATED, json!(ANSWER), HOOK_SEED)
        .await
        .expect("the driven seed resumes");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
}

/// A re-drive cannot re-key the run either: the binding is written once, before the first drive.
#[tokio::test(flavor = "multi_thread")]
async fn a_redrive_under_another_seed_is_refused_before_it_drives() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let token = fixture.suspend(RUN_ID).await;

    let host = fixture.host().await;
    let err = run_declared(
        &host,
        &token,
        WF_ID,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        HOOK_SEED + 1,
    )
    .await
    .expect_err("a different seed");
    match runtime_refusal(&err) {
        RuntimeError::SeedMismatch { run_id, gate } => {
            assert_eq!(run_id, RUN_ID);
            assert_eq!(gate, &None);
        }
        other => panic!("got {other:?}"),
    }
}

/// A definition re-declared between suspend and resume is not the one the run executed.
#[tokio::test(flavor = "multi_thread")]
async fn developer_resume_refuses_a_definition_changed_since_the_run_was_driven() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    definition(WF_ID, "Developer Resume, edited", HOUR_MS)
        .persist(&fixture.settings().await)
        .await
        .expect("re-declare the workflow");

    let host = fixture.host().await;
    let err = resume_as_developer(&host, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect_err("the definition changed");
    match runtime_refusal(&err) {
        RuntimeError::DefinitionChanged {
            run_id,
            gate,
            workflow_id,
        } => {
            assert_eq!(run_id, RUN_ID);
            assert_eq!(gate.as_deref(), Some(GATED));
            assert_eq!(workflow_id, WF_ID);
        }
        other => panic!("got {other:?}"),
    }
    fixture.assert_nothing_minted(RUN_ID).await;
}

/// A run with no recorded binding offers nothing to check a resume against, so it is refused
/// rather than trusted.
#[tokio::test(flavor = "multi_thread")]
async fn developer_resume_refuses_a_run_with_no_replay_binding() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    let unbound = "run-dev-resume-unbound";
    let audit = fixture.audit().await;
    mint_and_record_root(&audit, unbound, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 3)
        .await
        .expect("a grant for the unbound run");
    drop(audit);
    let settings = fixture.settings().await;
    let waiting = settings
        .gate_get(RUN_ID, GATED)
        .await
        .expect("read")
        .expect("the bound run's gate")
        .open
        .waiting_event;
    settings
        .gate_open(&GateOpen {
            run_id: unbound.to_owned(),
            step_key: GATED.to_owned(),
            workflow_id: WF_ID.to_owned(),
            recipient: "developer".to_owned(),
            timeout_ms: 3_600_000,
            deadline_ms: i64::MAX,
            on_expiry: json!("fail"),
            waiting_event: waiting,
        })
        .await
        .expect("a gate of a run driven with no binding");
    drop(settings);

    let host = fixture.host().await;
    let err = resume_as_developer(&host, unbound, GATED, json!(ANSWER))
        .await
        .expect_err("nothing to check against");
    match runtime_refusal(&err) {
        RuntimeError::ReplayUnbound { run_id, gate } => {
            assert_eq!(run_id, unbound);
            assert_eq!(gate, GATED);
        }
        other => panic!("got {other:?}"),
    }
    fixture.assert_nothing_minted(unbound).await;
}

/// A run nobody admitted has no lineage for a child to descend from.
#[tokio::test(flavor = "multi_thread")]
async fn developer_resume_refuses_a_run_that_was_never_admitted() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let host = fixture.host().await;
    let err = resume_as_developer(&host, "run-never-admitted", GATED, json!(ANSWER))
        .await
        .expect_err("never admitted");
    match &err {
        DeclaredRunError::RunNotAdmitted { run_id } => assert_eq!(run_id, "run-never-admitted"),
        other => panic!("got {other:?}"),
    }
    assert!(fixture.lineage("run-never-admitted").await.is_empty());
}
