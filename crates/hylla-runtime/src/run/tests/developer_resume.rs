//! A suspended run is resumed by the developer by RUN ID ALONE — no capability held — from a
//! process that shares nothing with the one that suspended it, and every way that resume can be
//! wrong is refused by name before anything is minted.
//!
//! "Process" here is a set of FRESH HANDLES on the same files: a new `settings.db`, `audit.db` and
//! host per phase, so nothing the suspending phase held in memory can carry the resume.

use std::path::{Path, PathBuf};

use crate::RuntimeError;
use crate::admission::{AdmissionError, mint_and_record_root};
use crate::run::{
    DeclaredRunError, DeclaredRunHost, admit_resume, resume_as_developer, resume_declared,
    run_declared,
};
use hylla_audit::{AdmissionRecord, AuditDb};
use hylla_config::{
    Cascade, DataDirs, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORKFLOW_RUN_DEFAULTS_TOML,
    resolve_data_dirs,
};
use hylla_settings::{AgentRouteRow, ApiAuthMode, GateOpen, OutputMode, ProfileName, SettingsDb};
use hylla_test_support::warm_up::write_admitted_script;
use hylla_workflow::engine::RunAdmission;
use hylla_workflow::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, Arm, CancelToken,
    DEFINITION_SCHEMA_VERSION, Edge, Engine, EngineError, EventEmitter, EventName, Gate,
    GateExpiry, Graph, Inputs, Node, PromptKey, RetryPolicy, RunSpec, RunStatus, Selector,
    StepCache, WorkflowDefinition,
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

/// Writes `body` as an `sh` script at `path`, already started once, so a spawn's own limit does
/// not pay the OS's check of a new file. That first start ends before `body` runs.
fn write_script(path: &Path, body: &str) {
    write_admitted_script(path, &format!("#!/bin/sh\n{body}"));
}

/// Where [`stub_upstream`] appends the working dir of every start.
fn upstream_starts(dir: &Path) -> PathBuf {
    dir.join("upstream-cwds.txt")
}

/// Both the nightly server and the in-memory probe advertise these tools.
fn tools() -> Vec<Value> {
    [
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
    .collect()
}

fn stub_upstream(dir: &Path) -> PathBuf {
    let tools = tools();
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
        board: None,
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
    real_programs: bool,
}

impl Fixture {
    /// Declares [`WF_ID`] with a gate timing out after `gate_timeout_ms`, its prompt and a stub
    /// route.
    async fn declare(gate_timeout_ms: u64) -> Self {
        Self::build(gate_timeout_ms, false).await
    }

    async fn build(gate_timeout_ms: u64, real_programs: bool) -> Self {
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
        if real_programs {
            write_script(&harness, "printf 'stub harness done\\n'\n");
        }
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
        let upstream = if real_programs {
            stub_upstream(tmp.path())
        } else {
            tmp.path().join("upstream.sh")
        };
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
                profile_name: Some(profile.name.clone()),
                model: "declared-dev-resume-model".to_owned(),
                base_policy_ref: "enrichment".to_owned(),
                upstream_command: upstream.to_str().expect("utf8").to_owned(),
                upstream_args: Vec::new(),
                upstream_env_names: Vec::new(),
                updated_at: profile.updated_at,
                deny_set_ref: Some("claude-default-stub".to_owned()),
                effort: None,
                max_turns: None,
            })
            .await
            .expect("declare the route");
        Self {
            tmp,
            dirs,
            real_programs,
        }
    }

    async fn settings(&self) -> SettingsDb {
        SettingsDb::open(&self.dirs.settings_db.path)
            .await
            .expect("open settings.db")
    }

    async fn audit(&self) -> AuditDb {
        AuditDb::open(
            &self.dirs.audit_db().path,
            hylla_test_support::shipped_lock_policy(),
        )
        .await
        .expect("open audit.db")
    }

    /// A fresh "process": new handles on every store, nothing carried from the last.
    async fn host(&self) -> DeclaredRunHost {
        let cascade = cascade(self.tmp.path());
        let mut host = DeclaredRunHost::new(
            self.settings().await,
            self.audit().await,
            resolve_data_dirs(&cascade, None).expect("data dirs resolve"),
            cascade,
            hylla_work::Author::new("dev-resume-test").expect("author"),
            crate::GateProgram::new("/opt/hylla/bin/hylla").expect("absolute"),
        );
        if !self.real_programs {
            host.probe =
                |_, _, _| Ok(serde_json::from_value(json!(tools())).expect("tool definitions"));
            host.child = Some(Answer(host.audit.clone()));
        }
        host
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
#[tokio::test]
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

/// A run is audited when it reaches a terminal disposition, never while it waits at a gate: the
/// suspended drive leaves no report, and the resume that completes the run records one, in
/// `audit.db`, naming every agent the run spawned across both drives with its share of what they
/// produced.
#[tokio::test]
async fn a_run_is_audited_when_it_completes_and_not_while_it_waits() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    assert_eq!(
        fixture
            .audit()
            .await
            .workflow_audit(RUN_ID)
            .await
            .expect("read"),
        None,
        "a run waiting at its gate is not audited yet"
    );

    let report = resume_as_developer(&fixture.host().await, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect("the developer resume runs");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

    let audit = fixture.audit().await;
    let row = audit
        .workflow_audit(RUN_ID)
        .await
        .expect("read")
        .expect("the completed run was audited");
    assert_eq!(row.workflow_id, WF_ID);
    let recorded: hylla_workflow::AuditReport =
        serde_json::from_str(&row.report_json).expect("the report decodes");

    // One contribution per agent the run spawned, the gated step's included, each the agent's
    // share of the bytes they returned.
    let agents = audit
        .runs_by_workflow_run(RUN_ID, None)
        .await
        .expect("the run's agents")
        .items;
    assert_eq!(agents.len(), 2, "one agent per step: {agents:?}");
    let total: i64 = agents
        .iter()
        .map(|a| a.output_bytes.expect("a promoted agent records its bytes"))
        .sum();
    assert!(total > 0, "the stub harness answered");
    let shares: Vec<(String, f64)> = recorded
        .contributions
        .iter()
        .map(|c| (c.agent_id.clone(), c.pct))
        .collect();
    let expected: Vec<(String, f64)> = agents
        .iter()
        .map(|a| {
            (
                a.agent_id.clone(),
                a.output_bytes.unwrap_or_default() as f64 / total as f64 * 100.0,
            )
        })
        .collect();
    assert_eq!(shares, expected);
    recorded
        .validate(
            &hylla_workflow::FailureTaxonomy::mast_default().expect("shipped taxonomy"),
            agents.len(),
            u64::try_from(total).expect("non-negative"),
        )
        .expect("the recorded report is a valid one");
}

/// A run that FINISHES but whose audit cannot be recorded is refused loudly, and the refusal
/// carries what the drive returned: the run id and its terminal disposition. Told only "failed",
/// a caller would re-run work that already completed. The report already stored is untouched.
#[tokio::test]
async fn a_finished_run_whose_audit_fails_still_hands_back_its_report() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    // audit.db refuses a second report for one run, so a row already there makes the completing
    // drive's audit fail after the run has finished.
    let existing = hylla_audit::WorkflowAudit {
        workflow_run_id: RUN_ID.to_owned(),
        workflow_id: WF_ID.to_owned(),
        created_ms: 1,
        report_json: r#"{"placed":"before the resume"}"#.to_owned(),
    };
    fixture
        .audit()
        .await
        .record_workflow_audit(&existing)
        .await
        .expect("place the row");

    let err = resume_as_developer(&fixture.host().await, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect_err("an unrecorded audit is not a quiet success");
    let DeclaredRunError::Unaudited { report, source } = &err else {
        panic!("expected the finished run's report back, got {err:?}");
    };
    assert_eq!(report.run_id, RUN_ID);
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    assert!(
        matches!(
            source,
            crate::run_audit::RunAuditError::Audit(
                hylla_audit::AuditError::WorkflowAuditExists { workflow_run_id }
            ) if workflow_run_id == RUN_ID
        ),
        "{source:?}"
    );
    let rendered = err.to_string();
    assert!(
        rendered.contains(RUN_ID) && rendered.contains("Completed"),
        "the message names the run and that it finished: {rendered}"
    );
    assert_eq!(
        fixture
            .audit()
            .await
            .workflow_audit(RUN_ID)
            .await
            .expect("read"),
        Some(existing)
    );
}

/// A capability nobody minted is refused by `run_declared`, the one entry the MCP
/// `hylla_workflow_run` and the fe-api start both delegate to, BEFORE the declaration is read or
/// anything is written. The refusal is the same `NotAdmitted` whether the workflow is declared or
/// not, so it tells a caller nothing about which ids exist; and no event row, no admission and no
/// `work.db` follow it. A minted grant on the same fixture is the positive control: it drives, and
/// the same three observables then show the run.
#[tokio::test]
async fn an_unminted_capability_is_refused_before_the_declaration_is_read_or_anything_written() {
    const UNDECLARED: &str = "wf-dev-never-declared-5c1e";
    const ADMITTED_RUN: &str = "run-dev-admit-order-5c1e";
    let fixture = Fixture::declare(HOUR_MS).await;
    let minted = mint_and_record_root(
        &fixture.audit().await,
        ADMITTED_RUN,
        WF_ID,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        1,
    )
    .await
    .expect("mint the control's grant");
    let never = "00000000-0000-4000-8000-000000000000";
    assert_ne!(never, minted.token);
    let work_db = fixture.dirs.work_db().path;
    assert!(
        !work_db.exists(),
        "control: work.db exists before any run, so its absence would grade nothing"
    );

    for workflow in [WF_ID, UNDECLARED] {
        let err = run_declared(
            &fixture.host().await,
            never,
            workflow,
            ARTIFACT,
            BRANCH,
            SNAPSHOT,
            HOOK_SEED,
        )
        .await
        .expect_err("a capability nobody minted must be refused");
        assert!(
            matches!(
                err,
                DeclaredRunError::Admission(AdmissionError::NotAdmitted)
            ),
            "{workflow}: the refusal is not the admission's own NotAdmitted: {err:?}"
        );
    }
    let events = fixture
        .settings()
        .await
        .events_after(None, None, None)
        .await
        .expect("read the event log");
    assert!(
        events.items.is_empty(),
        "a refused run wrote events: {:?}",
        events.items
    );
    assert!(!work_db.exists(), "a refused run opened work.db");
    fixture.assert_nothing_minted(ADMITTED_RUN).await;

    let report = run_declared(
        &fixture.host().await,
        &minted.token,
        WF_ID,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        HOOK_SEED,
    )
    .await
    .expect("CONTROL: the minted grant drives");
    assert_eq!(report.run_id, ADMITTED_RUN);
    assert!(
        !fixture
            .settings()
            .await
            .events_after(None, Some(ADMITTED_RUN), None)
            .await
            .expect("read the event log")
            .items
            .is_empty(),
        "CONTROL: the driven run left no event"
    );
    assert!(
        work_db.exists(),
        "CONTROL: the driven run never opened work.db"
    );
}

/// A run that completes on its first drive is audited by that drive, over its one agent.
#[tokio::test]
async fn a_run_that_completes_on_its_first_drive_is_audited_by_it() {
    const DIRECT_WF: &str = "wf-dev-audit-direct-5c1e";
    const DIRECT_RUN: &str = "run-dev-audit-direct-5c1e";
    let fixture = Fixture::declare(HOUR_MS).await;
    let mut direct = definition(DIRECT_WF, "Direct", HOUR_MS);
    direct.graph.nodes.truncate(1);
    direct.graph.edges.clear();
    if let Node::Agent { gate, .. } = &mut direct.graph.nodes[0] {
        *gate = None;
    }
    direct
        .persist(&fixture.settings().await)
        .await
        .expect("declare the ungated workflow");
    let minted = mint_and_record_root(
        &fixture.audit().await,
        DIRECT_RUN,
        DIRECT_WF,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        1,
    )
    .await
    .expect("mint the grant");

    let report = run_declared(
        &fixture.host().await,
        &minted.token,
        DIRECT_WF,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        HOOK_SEED,
    )
    .await
    .expect("the run is driven");
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

    let row = fixture
        .audit()
        .await
        .workflow_audit(DIRECT_RUN)
        .await
        .expect("read")
        .expect("the completed run was audited");
    assert_eq!(row.workflow_id, DIRECT_WF);
    let recorded: hylla_workflow::AuditReport =
        serde_json::from_str(&row.report_json).expect("the report decodes");
    assert_eq!(recorded.contributions.len(), 1, "{recorded:?}");
    assert_eq!(recorded.contributions[0].pct, 100.0);
}

/// Appends a conditional after `after` whose predicate throws, so the drive reaches it only once
/// `after`'s agent has run, then ends on the engine's `ConditionalHook` error.
fn throw_after(definition: &mut WorkflowDefinition, after: &str) {
    const CHECK: &str = "check";
    let mut inputs = Inputs::new();
    inputs.insert(
        "answer".to_owned(),
        Selector {
            step: after.to_owned(),
            field: None,
        },
    );
    definition.graph.nodes.push(Node::Conditional {
        id: CHECK.to_owned(),
        inputs,
        arms: vec![
            Arm {
                predicate: Some(
                    "(() => { throw new Error('not the promised shape'); })()".to_owned(),
                ),
                hook_kind: None,
                body: Graph {
                    nodes: Vec::new(),
                    edges: Vec::new(),
                },
            },
            Arm {
                predicate: None,
                hook_kind: None,
                body: Graph {
                    nodes: Vec::new(),
                    edges: Vec::new(),
                },
            },
        ],
    });
    definition.graph.edges.push(Edge {
        from: after.to_owned(),
        to: CHECK.to_owned(),
    });
}

fn is_conditional_hook(err: &DeclaredRunError) -> bool {
    matches!(
        err,
        DeclaredRunError::Runtime(inner)
            if matches!(**inner, RuntimeError::Engine(EngineError::ConditionalHook { .. }))
    )
}

/// The agent ids a recorded report credits, in its order.
fn credited(row: &hylla_audit::WorkflowAudit) -> Vec<String> {
    let report: hylla_workflow::AuditReport =
        serde_json::from_str(&row.report_json).expect("the report decodes");
    report
        .contributions
        .into_iter()
        .map(|c| c.agent_id)
        .collect()
}

/// The agent ids `audit.db` holds under `run_id`, in spawn order.
async fn spawned(audit: &AuditDb, run_id: &str) -> Vec<String> {
    audit
        .runs_by_workflow_run(run_id, None)
        .await
        .expect("the run's agents")
        .items
        .into_iter()
        .map(|a| a.agent_id)
        .collect()
}

/// A run that ends on an ENGINE error has still spent its agents, and the engine logs it failed:
/// it is audited like any other finished run, and the caller still gets the engine's error.
#[tokio::test]
async fn a_run_that_ends_on_an_engine_error_is_audited_by_its_drive() {
    const THROWN_WF: &str = "wf-dev-audit-thrown-5c1e";
    const THROWN_RUN: &str = "run-dev-audit-thrown-5c1e";
    let fixture = Fixture::declare(HOUR_MS).await;
    let mut thrown = definition(THROWN_WF, "Thrown", HOUR_MS);
    thrown.graph.nodes.truncate(1);
    thrown.graph.edges.clear();
    if let Node::Agent { gate, .. } = &mut thrown.graph.nodes[0] {
        *gate = None;
    }
    throw_after(&mut thrown, GATED);
    thrown
        .persist(&fixture.settings().await)
        .await
        .expect("declare the throwing workflow");
    let minted = mint_and_record_root(
        &fixture.audit().await,
        THROWN_RUN,
        THROWN_WF,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        1,
    )
    .await
    .expect("mint the grant");

    let err = run_declared(
        &fixture.host().await,
        &minted.token,
        THROWN_WF,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        HOOK_SEED,
    )
    .await
    .expect_err("the predicate throws");
    assert!(is_conditional_hook(&err), "{err:?}");

    let audit = fixture.audit().await;
    let row = audit
        .workflow_audit(THROWN_RUN)
        .await
        .expect("read")
        .expect("the run that ended on an engine error was audited");
    assert_eq!(row.workflow_id, THROWN_WF);
    let agents = spawned(&audit, THROWN_RUN).await;
    assert_eq!(agents.len(), 1, "the one step before the throw ran");
    assert_eq!(credited(&row), agents);
}

/// The same holds for the drive a RESUME makes: its engine error ends the run, and the report
/// covers the agents of both drives.
#[tokio::test]
async fn a_resume_that_ends_on_an_engine_error_is_audited_by_it() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let mut thrown = definition(WF_ID, "Developer Resume", HOUR_MS);
    throw_after(&mut thrown, AFTER);
    thrown
        .persist(&fixture.settings().await)
        .await
        .expect("re-declare the workflow before its first drive");
    fixture.suspend(RUN_ID).await;

    let err = resume_as_developer(&fixture.host().await, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect_err("the predicate throws after the resumed step");
    assert!(is_conditional_hook(&err), "{err:?}");

    let audit = fixture.audit().await;
    let row = audit
        .workflow_audit(RUN_ID)
        .await
        .expect("read")
        .expect("the resumed run that ended on an engine error was audited");
    let agents = spawned(&audit, RUN_ID).await;
    assert_eq!(agents.len(), 2, "both drives' agents are under the run");
    assert_eq!(credited(&row), agents);
}

/// A run that ends on an engine error AND cannot be audited says both: neither failure hides the
/// other.
#[tokio::test]
async fn an_errored_run_whose_audit_fails_names_both_failures() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let mut thrown = definition(WF_ID, "Developer Resume", HOUR_MS);
    throw_after(&mut thrown, AFTER);
    thrown
        .persist(&fixture.settings().await)
        .await
        .expect("re-declare the workflow before its first drive");
    fixture.suspend(RUN_ID).await;
    let existing = hylla_audit::WorkflowAudit {
        workflow_run_id: RUN_ID.to_owned(),
        workflow_id: WF_ID.to_owned(),
        created_ms: 1,
        report_json: r#"{"placed":"before the resume"}"#.to_owned(),
    };
    fixture
        .audit()
        .await
        .record_workflow_audit(&existing)
        .await
        .expect("place the row");

    let err = resume_as_developer(&fixture.host().await, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect_err("the predicate throws and the audit is refused");
    let DeclaredRunError::FailedUnaudited {
        run_id,
        report,
        drive,
        source,
    } = &err
    else {
        panic!("expected both failures, got {err:?}");
    };
    assert_eq!(run_id, RUN_ID);
    assert!(report.is_none(), "the drive itself ended on the error");
    assert!(
        matches!(
            **drive,
            RuntimeError::Engine(EngineError::ConditionalHook { .. })
        ),
        "{drive:?}"
    );
    assert!(
        matches!(
            source.as_ref(),
            crate::run_audit::RunAuditError::Audit(
                hylla_audit::AuditError::WorkflowAuditExists { .. }
            )
        ),
        "{source:?}"
    );
    let rendered = err.to_string();
    assert!(
        rendered.contains(RUN_ID) && rendered.contains(&drive.to_string()),
        "the message names the run and the drive's own error: {rendered}"
    );
}

/// [`definition`] with its second step gated too, so answering the first gate leaves the run
/// waiting again.
fn two_gates() -> WorkflowDefinition {
    let mut two = definition(WF_ID, "Developer Resume", HOUR_MS);
    if let Node::Agent { gate, .. } = &mut two.graph.nodes[1] {
        *gate = Some(Gate {
            recipient: Some("developer".to_owned()),
            timeout_ms: Some(HOUR_MS),
            on_expiry: Some(GateExpiry::Fail),
        });
    }
    two
}

/// The run a drive answers, admitted at the fixture's scope.
struct Answering(WorkflowDefinition);

impl RunAdmission for Answering {
    fn run_id(&self) -> &str {
        RUN_ID
    }
    fn definition(&self) -> &WorkflowDefinition {
        &self.0
    }
    fn artifact_id(&self) -> &str {
        ARTIFACT
    }
    fn branch(&self) -> &str {
        BRANCH
    }
    fn snapshot(&self) -> i64 {
        SNAPSHOT
    }
}

/// The child answers without a process. Like a harness it promotes its own
/// result, never the workflow report whose contents these tests check.
#[derive(Clone)]
pub(crate) struct Answer(AuditDb);

impl AgentSpawner for Answer {
    async fn spawn(
        &self,
        req: AgentSpawnRequest,
        _: CancelToken,
    ) -> Result<AgentOutcome, AgentSpawnError> {
        let id = uuid::Uuid::new_v4().to_string();
        let text = "stub harness done";
        let row = hylla_audit::RunMeta {
            run_id: id.clone(),
            workflow_id: Some(req.authority.workflow_id),
            agent_id: uuid::Uuid::new_v4().to_string(),
            run_kind: req.agent_type,
            step_key: Some(req.step_key),
            harness: "stub".into(),
            model: "fixture".into(),
            started_ms: 1,
            ended_ms: Some(2),
            outcome: "ok".into(),
            usage_json: "{}".into(),
            transcript_xxh64: "0000000000000000".into(),
            applied_deny_json: None,
            failure_detail: None,
            workflow_run_id: Some(req.run_id),
            output_bytes: Some(i64::try_from(text.len()).expect("fits")),
        };
        self.0
            .promote(&row, &[], &[])
            .await
            .expect("promote the child answer");
        Ok(AgentOutcome {
            output: json!(text),
            audit_run_id: Some(id),
        })
    }
}

/// A spawner for a drive that must be refused before it spawns anything.
struct NeverSpawns;

impl AgentSpawner for NeverSpawns {
    async fn spawn(
        &self,
        req: AgentSpawnRequest,
        _: CancelToken,
    ) -> Result<AgentOutcome, AgentSpawnError> {
        panic!("a refused drive spawned {}", req.step_key)
    }
}

/// A drive refused before it started must not audit the run, even when ANOTHER drive moved the
/// run on meanwhile: here drive B answers the first gate and leaves the run waiting at the second,
/// and drive A, answering the same gate after it, is refused by the engine and leaves no report
/// behind although the log now holds B's `run_started`. The run is audited once, by the drive
/// that finishes it.
#[tokio::test]
async fn a_refused_drive_does_not_audit_a_run_another_drive_left_waiting() {
    let fixture = Fixture::declare(HOUR_MS).await;
    two_gates()
        .persist(&fixture.settings().await)
        .await
        .expect("re-declare the workflow before its first drive");
    fixture.suspend(RUN_ID).await;

    let b = resume_as_developer(&fixture.host().await, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect("drive B answers the first gate");
    assert_eq!(b.status, RunStatus::Suspended, "{:?}", b.error);
    assert_eq!(
        b.suspended.as_ref().map(|g| g.step_key.as_str()),
        Some(AFTER)
    );

    let engine = Engine::new(
        NeverSpawns,
        StepCache::new(fixture.dirs.step_cache().path.into_std_path_buf()),
        std::sync::Arc::new(EventEmitter::new(fixture.settings().await, 16)),
        1,
        RetryPolicy::none(),
    );
    let a = engine
        .drive_resume(
            RunSpec::admitted(&Answering(two_gates()), HOOK_SEED),
            GATED,
            json!(ANSWER),
            CancelToken::new(),
        )
        .await;
    assert!(
        matches!(a.result, Err(EngineError::GateNotWaiting { .. })),
        "{:?}",
        a.result
    );
    let audited = crate::run_audit::audit_drive_end(
        &fixture.audit().await,
        crate::run_audit::DriveEnd::Errored {
            run_id: RUN_ID,
            start: &a.start,
        },
        WF_ID,
        1,
    )
    .await
    .expect("a refused drive's end is decidable");
    assert_eq!(audited, None, "drive A never started the run");
    assert_eq!(
        fixture
            .audit()
            .await
            .workflow_audit(RUN_ID)
            .await
            .expect("read"),
        None,
        "a run still waiting at its second gate is not audited"
    );

    let done = resume_as_developer(&fixture.host().await, RUN_ID, AFTER, json!(ANSWER))
        .await
        .expect("the drive that finishes the run audits it");
    assert_eq!(done.status, RunStatus::Completed, "{:?}", done.error);
    let audit = fixture.audit().await;
    let row = audit
        .workflow_audit(RUN_ID)
        .await
        .expect("read")
        .expect("the finished run was audited");
    assert_eq!(credited(&row), spawned(&audit, RUN_ID).await);
}

/// Whether a failing drive ended its run does not depend on how event ids sort. Here the log
/// already holds an event minted by a process whose clock ran a day ahead, so the resume's events
/// and that one do not sort by their clocks; the resume still ends the run on an engine error, and
/// is audited.
#[tokio::test]
async fn a_failing_drive_is_audited_when_the_log_holds_an_event_from_a_later_clock() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let mut thrown = definition(WF_ID, "Developer Resume", HOUR_MS);
    throw_after(&mut thrown, AFTER);
    thrown
        .persist(&fixture.settings().await)
        .await
        .expect("re-declare the workflow before its first drive");
    fixture.suspend(RUN_ID).await;

    let ahead_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis()
        + 86_400_000;
    let ahead = hylla_workflow::EventIdGen::new().next_id(u64::try_from(ahead_ms).expect("fits"));
    fixture
        .settings()
        .await
        .event_append(&hylla_settings::EventRow {
            id: ahead.as_str().to_owned(),
            ts_ms: i64::try_from(ahead_ms).expect("fits"),
            scope: "agent".to_owned(),
            run_id: Some(RUN_ID.to_owned()),
            workflow: Some(WF_ID.to_owned()),
            step_key: None,
            name: "agent_spawned".to_owned(),
            payload: json!({}),
            caused_by: None,
        })
        .await
        .expect("log the event from a clock ahead");

    let err = resume_as_developer(&fixture.host().await, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect_err("the predicate throws after the resumed step");
    assert!(is_conditional_hook(&err), "{err:?}");
    let audit = fixture.audit().await;
    let row = audit
        .workflow_audit(RUN_ID)
        .await
        .expect("read")
        .expect("the run the resume ended was audited whatever the log's order");
    assert_eq!(credited(&row), spawned(&audit, RUN_ID).await);
}

const VIEWLESS_WF: &str = "wf-dev-audit-viewless-5c1e";
const VIEWLESS_RUN: &str = "run-dev-audit-viewless-5c1e";

/// Declares a one-step run whose board projection fails once it finishes, and returns its token.
/// The projection is made to fail by declaring the run-scoped `workflow_completed` with a board
/// column, which it refuses because that event names no step to move.
async fn viewless_run(fixture: &Fixture) -> String {
    let settings = fixture.settings().await;
    let mut direct = definition(VIEWLESS_WF, "Viewless", HOUR_MS);
    direct.graph.nodes.truncate(1);
    direct.graph.edges.clear();
    if let Node::Agent { gate, .. } = &mut direct.graph.nodes[0] {
        *gate = None;
    }
    direct
        .persist(&settings)
        .await
        .expect("declare the ungated workflow");
    let column = settings
        .vocab_column_list(None)
        .await
        .expect("read the columns")
        .items
        .into_iter()
        .next()
        .expect("columns are seeded")
        .name;
    settings
        .vocab_event_declare("workflow_completed", "run", Some(&column))
        .await
        .expect("give the run-scoped event a column");
    let minted = mint_and_record_root(
        &fixture.audit().await,
        VIEWLESS_RUN,
        VIEWLESS_WF,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        1,
    )
    .await
    .expect("mint the grant");
    minted.token
}

/// A run that FINISHES is audited even when its board projection fails: the projection is a view
/// of the run, and its failure does not un-spend the agents. The caller gets the projection's
/// error and the run's report.
#[tokio::test]
async fn a_finished_run_is_audited_when_its_projection_fails() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let token = viewless_run(&fixture).await;

    let err = run_declared(
        &fixture.host().await,
        &token,
        VIEWLESS_WF,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        HOOK_SEED,
    )
    .await
    .expect_err("the projection refuses the completion event");
    let DeclaredRunError::Unprojected(unprojected) = &err else {
        panic!("a run that ended keeps its report: {err:?}");
    };
    assert_eq!(unprojected.report.run_id, VIEWLESS_RUN);
    assert!(
        matches!(
            &unprojected.error,
            RuntimeError::Projection(projection) if matches!(
                **projection,
                crate::work_projection::ProjectionError::ColumnWithoutStep { .. }
            )
        ),
        "{err:?}"
    );
    let audit = fixture.audit().await;
    let row = audit
        .workflow_audit(VIEWLESS_RUN)
        .await
        .expect("read")
        .expect("the finished run was audited although its projection failed");
    let agents = spawned(&audit, VIEWLESS_RUN).await;
    assert_eq!(agents.len(), 1, "the one step ran");
    assert_eq!(credited(&row), agents);
}

/// A run that FINISHES keeps its report when its projection and its audit both fail: the drive is
/// over, whatever else failed, and a caller told only "failed" could run finished work again.
#[tokio::test]
async fn a_finished_run_whose_projection_and_audit_both_fail_keeps_its_report() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let token = viewless_run(&fixture).await;
    fixture
        .audit()
        .await
        .record_workflow_audit(&hylla_audit::WorkflowAudit {
            workflow_run_id: VIEWLESS_RUN.to_owned(),
            workflow_id: VIEWLESS_WF.to_owned(),
            created_ms: 1,
            report_json: r#"{"placed":"before the run"}"#.to_owned(),
        })
        .await
        .expect("place the row");

    let err = run_declared(
        &fixture.host().await,
        &token,
        VIEWLESS_WF,
        ARTIFACT,
        BRANCH,
        SNAPSHOT,
        HOOK_SEED,
    )
    .await
    .expect_err("the projection refuses the completion event and the audit is refused");
    let DeclaredRunError::FailedUnaudited {
        report: Some(report),
        drive,
        ..
    } = &err
    else {
        panic!("a run that ended keeps its report when both fail: {err:?}");
    };
    assert_eq!(report.run_id, VIEWLESS_RUN);
    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    assert!(
        matches!(
            &**drive,
            RuntimeError::Projection(projection) if matches!(
                **projection,
                crate::work_projection::ProjectionError::ColumnWithoutStep { .. }
            )
        ),
        "{err:?}"
    );
}

/// A run whose definition was removed after it suspended has nothing to resume under.
#[tokio::test]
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
#[tokio::test]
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

/// A run with a step whose agent's end is unknown is resumed neither by the developer nor by a
/// capability: both are refused by name before anything is minted, and the waiting gate stays
/// as it was. Fails without the refusal in `resumable`: the developer resume mints a child
/// admission before the engine refuses the drive, so `assert_nothing_minted` fails.
#[tokio::test]
async fn a_resume_of_a_run_with_an_unknown_end_is_refused_before_anything_is_minted() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let token = fixture.suspend(RUN_ID).await;
    let settings = fixture.settings().await;
    let marked = EventEmitter::new(settings.clone(), 16)
        .emit_caused(
            EventName::StepFailed,
            None,
            Some(RUN_ID.to_owned()),
            Some(WF_ID.to_owned()),
            Some("elsewhere".to_owned()),
            json!({ "attempts": 1, "error": "reap ran out", "end_unknown": true }),
        )
        .await
        .expect("append the marked step_failed");
    let gate_before = settings
        .gate_get(RUN_ID, GATED)
        .await
        .expect("read the gate");
    assert_eq!(
        gate_before.as_ref().map(|g| g.status),
        Some(hylla_settings::GateStatus::Waiting)
    );

    let host = fixture.host().await;
    let developer = resume_as_developer(&host, RUN_ID, GATED, json!(ANSWER))
        .await
        .expect_err("the developer resume is refused");
    let capability = resume_declared(&host, &token, RUN_ID, GATED, json!(ANSWER), HOOK_SEED)
        .await
        .expect_err("the capability resume is refused");
    for err in [&developer, &capability] {
        assert!(
            matches!(
                engine_refusal(err),
                EngineError::EndUnknown { run_id, step_key, event }
                    if run_id == RUN_ID
                        && step_key.as_deref() == Some("elsewhere")
                        && *event == marked.id.0
            ),
            "{err:?}"
        );
    }
    fixture.assert_nothing_minted(RUN_ID).await;
    assert_eq!(
        settings
            .gate_get(RUN_ID, GATED)
            .await
            .expect("read the gate"),
        gate_before,
        "the waiting gate is untouched"
    );
}

/// Past its declared deadline the gate belongs to its expiry action, not to a late answer.
#[tokio::test]
async fn developer_resume_refuses_an_expired_gate() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    let mut host = fixture.host().await;
    let deadline = host
        .settings
        .gate_get(RUN_ID, GATED)
        .await
        .expect("read")
        .expect("waiting gate")
        .open
        .deadline_ms;
    host.gate_time = std::sync::Arc::new(move || deadline);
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
#[tokio::test]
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

/// The ancestry refusal comes before the unknown-end read: a grant outside the gate
/// definition's ancestry reads the same refusal on a marked run as on an unmarked one, and
/// nothing of the marked step or its event.
#[tokio::test]
async fn a_grant_outside_the_gates_ancestry_learns_nothing_of_an_unknown_end() {
    let fixture = Fixture::declare(HOUR_MS).await;
    fixture.suspend(RUN_ID).await;
    let settings = fixture.settings().await;
    EventEmitter::new(settings.clone(), 16)
        .emit_caused(
            EventName::StepFailed,
            None,
            Some(RUN_ID.to_owned()),
            Some(WF_ID.to_owned()),
            Some("elsewhere".to_owned()),
            json!({ "attempts": 1, "error": "reap ran out", "end_unknown": true }),
        )
        .await
        .expect("append the marked step_failed");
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
#[tokio::test]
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
#[tokio::test]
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
#[tokio::test]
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
    // A drive refused before it started the run did not end it: the run still waits at its
    // gate, so it is not audited.
    assert_eq!(
        fixture
            .audit()
            .await
            .workflow_audit(RUN_ID)
            .await
            .expect("read"),
        None,
        "a refused re-drive audited a run that is still waiting"
    );
}

/// A definition re-declared between suspend and resume is not the one the run executed.
#[tokio::test]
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
#[tokio::test]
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
#[tokio::test]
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

/// How many times a route's upstream server was started under the fixture.
fn upstream_start_count(fixture: &Fixture) -> usize {
    match std::fs::read_to_string(upstream_starts(fixture.tmp.path())) {
        Ok(starts) => starts.lines().count(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => 0,
        Err(err) => panic!("read the upstream start log: {err}"),
    }
}

mod real_program {
    use super::*;

    /// Every upstream a declared run starts for itself, on the first drive and on the resume, runs
    /// in a RunDir under the host's `agent-runs`, never under this process's working dir: that dir is
    /// whatever checkout the host was launched from.
    #[tokio::test]
    async fn every_upstream_a_declared_run_starts_runs_under_the_hosts_run_root() {
        let fixture = Fixture::build(HOUR_MS, true).await;
        fixture.suspend(RUN_ID).await;
        let report = resume_as_developer(&fixture.host().await, RUN_ID, GATED, json!(ANSWER))
            .await
            .expect("the developer resume runs");
        assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);

        // Unlike the in-memory child, the real harness must promote both answers itself.
        let agents = fixture
            .audit()
            .await
            .runs_by_workflow_run(RUN_ID, None)
            .await
            .expect("read promoted agents")
            .items;
        assert_eq!(agents.len(), 2, "one agent per step: {agents:?}");
        for agent in agents {
            assert!(
                agent
                    .output_bytes
                    .expect("a promoted agent records its bytes")
                    > 0,
                "the stub harness answered: {agent:?}"
            );
        }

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

    /// A run whose agent's end is unknown is refused by `run_declared` with the typed refusal, and
    /// before anything is composed: no route probe starts an upstream server for it.
    #[tokio::test]
    async fn a_redrive_of_a_run_with_an_unknown_end_starts_no_route_probe() {
        let fixture = Fixture::build(HOUR_MS, true).await;
        let token = fixture.suspend(RUN_ID).await;
        let probed = upstream_start_count(&fixture);
        assert!(probed > 0, "CONTROL: the first drive probed its route");
        EventEmitter::new(fixture.settings().await, 16)
            .emit_caused(
                EventName::StepFailed,
                None,
                Some(RUN_ID.to_owned()),
                Some(WF_ID.to_owned()),
                Some("elsewhere".to_owned()),
                json!({ "attempts": 1, "error": "reap ran out", "end_unknown": true }),
            )
            .await
            .expect("append the marked step_failed");

        let host = fixture.host().await;
        let err = run_declared(&host, &token, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, HOOK_SEED)
            .await
            .expect_err("a run whose agent's end is unknown is never driven again");
        match engine_refusal(&err) {
            EngineError::EndUnknown {
                run_id, step_key, ..
            } => {
                assert_eq!(run_id, RUN_ID);
                assert_eq!(step_key.as_deref(), Some("elsewhere"));
            }
            other => panic!("got {other:?}"),
        }
        assert_eq!(
            upstream_start_count(&fixture),
            probed,
            "a refused drive started an upstream server for its route"
        );
    }
}
