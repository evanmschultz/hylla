//! The developer answers a question on a suspended run's card: the answer lands in the work graph
//! as the developer's, and the run waiting at that card's gate resumes on it.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use hylla_audit::AuditDb;
use hylla_config::{
    Cascade, DataDirs, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORKFLOW_RUN_DEFAULTS_TOML,
    resolve_data_dirs,
};
use hylla_fe_api::card_answer::{CardAnswerError, CardAnswerRunner};
use hylla_fe_api::parse_node_id;
use hylla_runtime::admission::mint_and_record_root;
use hylla_runtime::run::{DeclaredRunHost, run_declared};
use hylla_runtime::work_projection::card_key;
use hylla_settings::{AgentRouteRow, ApiAuthMode, OutputMode, ProfileName, SettingsDb};
use hylla_work::{Author, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNodeKind};
use hylla_workflow::{
    DEFINITION_SCHEMA_VERSION, Edge, EventEmitter, Gate, GateExpiry, Graph, Inputs, Node,
    PromptKey, RunStatus, Selector, WorkflowDefinition,
};
use serde_json::{Value, json};
use tempfile::TempDir;

const WF_ID: &str = "wf-card-answer-7a2d";
const RUN_ID: &str = "run-card-answer-7a2d";
const ARTIFACT: &str = "github.com/hylla/card-answer-artifact";
const BRANCH: &str = "operator/card-answer-branch";
const SNAPSHOT: i64 = 715_003;
const HOOK_SEED: u64 = 0xCA_2D;
const AGENT: &str = "card-answer-agent";
const PROMPT_GROUP: &str = "card-answer-group";
const NODE_TYPE: &str = "card-answer.step";
const ACTION: &str = "generate";
const GATED: &str = "draft";
const AFTER: &str = "publish";
const DEVELOPER: &str = "developer";
const ANSWER: &str = "ship it, the developer says";
const HOUR_MS: u64 = 3_600_000;

fn write_script(path: &Path, body: &str) {
    std::fs::write(path, format!("#!/bin/sh\n{body}")).expect("write stub");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod stub");
}

/// Answers `initialize` and `tools/list` with the sealed enrichment ceiling's tools.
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
            "while IFS= read -r line; do\n\
             case \"$line\" in\n\
             *'\"method\":\"initialize\"'*) printf '%s\\n' '{initialize}' ;;\n\
             *'\"method\":\"tools/list\"'*) printf '%s\\n' '{listing}' ;;\n\
             esac\n\
             done\n"
        ),
    );
    path
}

/// Two steps: the first gated, the second consuming the gate's answer.
fn definition(gate_timeout_ms: u64) -> WorkflowDefinition {
    let step = |id: &str, inputs: Inputs, gate: Option<Gate>| Node::Agent {
        id: id.to_owned(),
        agent_type: AGENT.to_owned(),
        prompt: PromptKey::new(PROMPT_GROUP, NODE_TYPE, ACTION),
        inputs,
        gate,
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
        id: WF_ID.to_owned(),
        name: "Card Answer".to_owned(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        graph: Graph {
            nodes: vec![
                step(
                    GATED,
                    Inputs::new(),
                    Some(Gate {
                        recipient: Some(DEVELOPER.to_owned()),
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

/// Every declaration a run resolves, with the data dir under `root`.
fn cascade(root: &Path) -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(Layer::defaults(WORKFLOW_RUN_DEFAULTS_TOML).expect("shipped definition"));
    cascade.push(
        Layer::defaults(&format!(
            "[lagom]\npolicy_root = {:?}\n",
            root.join("policies").to_str().expect("utf8")
        ))
        .expect("policy root declaration"),
    );
    cascade.push(Layer::from_pairs(std::iter::once((
        "HYLLA_DATA_DIR".to_owned(),
        root.join("data").to_str().expect("utf8 tempdir").to_owned(),
    ))));
    cascade
}

struct Fixture {
    tmp: TempDir,
    dirs: DataDirs,
}

impl Fixture {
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
        definition(gate_timeout_ms)
            .persist(&settings)
            .await
            .expect("declare the workflow");
        let group = ProfileName::parse(PROMPT_GROUP).expect("group name");
        settings.group_create(&group).await.expect("prompt group");
        settings
            .prompt_upsert(&group, NODE_TYPE, ACTION, "Do the step.\n")
            .await
            .expect("prompt body");

        let policies = tmp.path().join("policies");
        std::fs::create_dir_all(&policies).expect("policy root");
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/lagom/enrichment.toml"),
            policies.join("enrichment.toml"),
        )
        .expect("copy the sealed ceiling");

        let harness = tmp.path().join("harness.sh");
        write_script(&harness, "printf 'stub harness done\\n'\n");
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
        profile.name = "card-answer-stub".to_owned();
        profile.argv = vec![harness.to_str().expect("utf8").to_owned()];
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
                model: "declared-card-answer-model".to_owned(),
                base_policy_ref: "enrichment.toml".to_owned(),
                upstream_command: upstream.to_str().expect("utf8").to_owned(),
                upstream_args: Vec::new(),
                upstream_env_names: Vec::new(),
                updated_at: profile.updated_at,
                deny_set_ref: None,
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

    async fn work(&self) -> WorkGraph<hylla_storage_libsql::LibsqlStorage> {
        WorkGraph::open(&self.dirs, &cascade(self.tmp.path()))
            .await
            .expect("open work.db")
    }

    /// The desktop's runner: the host's own stores, the developer as answerer.
    async fn runner(&self) -> CardAnswerRunner {
        // A fresh emitter must not mint into the millisecond the previous one last used.
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        let cascade = cascade(self.tmp.path());
        CardAnswerRunner::open(
            self.settings().await,
            self.audit().await,
            resolve_data_dirs(&cascade, None).expect("data dirs resolve"),
            cascade,
            Author::new(DEVELOPER).expect("author"),
        )
        .await
        .expect("the runner opens the host's stores")
    }
}

/// Drives the run to its gate and returns `(card id, question id)` for a question the agent
/// raised on the gated step's card.
async fn suspended_with_question(fixture: &Fixture) -> (String, String) {
    let audit = fixture.audit().await;
    let minted = mint_and_record_root(&audit, RUN_ID, WF_ID, ARTIFACT, BRANCH, SNAPSHOT, 1)
        .await
        .expect("mint the grant");
    drop(audit);
    let cascade = cascade(fixture.tmp.path());
    let host = DeclaredRunHost::new(
        fixture.settings().await,
        fixture.audit().await,
        resolve_data_dirs(&cascade, None).expect("data dirs resolve"),
        cascade,
        Author::new("card-answer-runner").expect("author"),
    );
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
    drop(host);

    let work = fixture.work().await;
    let card = work
        .id_for(WorkNodeKind::Card, &card_key(RUN_ID, GATED))
        .expect("card id");
    assert_eq!(
        work.node(&card)
            .await
            .expect("the drive projected the card")
            .kind,
        WorkNodeKind::Card
    );
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "q-card-answer".to_owned(),
                author: Author::new(AGENT).expect("author"),
                body: "may I publish?".to_owned(),
            },
            &[(WorkEdgeKind::On, card.clone())],
        )
        .await
        .expect("the agent asks on the card");
    (card.as_str().to_owned(), question.id.as_str().to_owned())
}

/// THE NAMED TEST. The developer answers the question on the suspended step's card: the answer
/// node exists as the developer's with its `answers` edge, the run completes, and the step after
/// the gate names the answer event as its cause. A second answer is refused as not waiting and
/// writes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_writes_the_developers_answer_and_resumes_the_run_it_waits_on() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let (card, question) = suspended_with_question(&fixture).await;

    let runner = fixture.runner().await;
    let outcome = runner
        .answer(&card, &question, ANSWER)
        .await
        .expect("the answer is accepted");
    assert_eq!(outcome.run_id, RUN_ID);
    assert_eq!(outcome.step_key, GATED);
    assert_eq!(outcome.run_status, "completed");

    let work = fixture.work().await;
    let answer_id = parse_node_id(&outcome.answer_id).expect("answer id");
    let answer = work.node(&answer_id).await.expect("the answer node exists");
    assert_eq!(answer.kind, WorkNodeKind::Answer);
    assert_eq!(answer.author.as_str(), DEVELOPER);
    assert_eq!(answer.body, ANSWER);
    let edges = work.edges_from(&answer_id).await.expect("answer edges");
    assert_eq!(
        edges
            .iter()
            .map(|e| (e.kind, e.to.as_str()))
            .collect::<Vec<_>>(),
        vec![(WorkEdgeKind::Answers, question.as_str())],
        "the answer reaches the card only through its question"
    );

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

    let answers_before = work
        .nodes_of(WorkNodeKind::Answer)
        .await
        .expect("answers")
        .len();
    let err = fixture
        .runner()
        .await
        .answer(&card, &question, "again")
        .await
        .expect_err("the gate was answered");
    assert!(
        matches!(
            &err,
            CardAnswerError::GateNotWaiting { run_id, step_key, state: "answered" }
                if run_id == RUN_ID && step_key == GATED
        ),
        "{err:?}"
    );
    assert_eq!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .len(),
        answers_before,
        "a refused answer wrote an answer node"
    );
}

/// Past its declared deadline the gate belongs to its expiry action; the late answer is refused
/// and nothing is written.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_refuses_an_expired_gate() {
    let fixture = Fixture::declare(300).await;
    let (card, question) = suspended_with_question(&fixture).await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;

    let err = fixture
        .runner()
        .await
        .answer(&card, &question, ANSWER)
        .await
        .expect_err("the gate expired");
    assert!(
        matches!(&err, CardAnswerError::GateExpired { run_id, step_key, .. }
            if run_id == RUN_ID && step_key == GATED),
        "{err:?}"
    );
    assert!(
        fixture
            .work()
            .await
            .nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .is_empty()
    );
}

/// A card whose step has no gate is not waiting on anyone.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_refuses_a_question_on_a_step_with_no_gate() {
    let fixture = Fixture::declare(HOUR_MS).await;
    suspended_with_question(&fixture).await;
    let work = fixture.work().await;
    let run = work.id_for(WorkNodeKind::Run, RUN_ID).expect("run id");
    let card = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Card,
                key: card_key(RUN_ID, AFTER),
                author: Author::new("card-answer-runner").expect("author"),
                body: "backlog".to_owned(),
            },
            &[(WorkEdgeKind::StepOf, run)],
        )
        .await
        .expect("the ungated step's card");
    let question = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "q-ungated".to_owned(),
                author: Author::new(AGENT).expect("author"),
                body: "anyone?".to_owned(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("a question on it");

    let err = fixture
        .runner()
        .await
        .answer(card.id.as_str(), question.id.as_str(), ANSWER)
        .await
        .expect_err("no gate waits on that step");
    assert!(
        matches!(&err, CardAnswerError::GateNotWaiting { step_key, state: "absent", .. }
            if step_key == AFTER),
        "{err:?}"
    );
}

/// An id that names no card, or a question that is not on the named card, is refused by name.
#[tokio::test(flavor = "multi_thread")]
async fn card_answer_refuses_an_unknown_card_and_a_question_on_another_card() {
    let fixture = Fixture::declare(HOUR_MS).await;
    let (card, question) = suspended_with_question(&fixture).await;
    let runner = fixture.runner().await;

    let unknown = "hylla.work@main/card/no-such-card";
    let err = runner
        .answer(unknown, &question, ANSWER)
        .await
        .expect_err("no such card");
    assert!(
        matches!(&err, CardAnswerError::UnknownCard { card_id } if card_id == unknown),
        "{err:?}"
    );

    let err = runner
        .answer(&question, &question, ANSWER)
        .await
        .expect_err("a question is not a card");
    assert!(
        matches!(&err, CardAnswerError::UnknownCard { .. }),
        "{err:?}"
    );

    let work = fixture.work().await;
    let other = work
        .create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "q-elsewhere".to_owned(),
                author: Author::new(AGENT).expect("author"),
                body: "unattached".to_owned(),
            },
            &[],
        )
        .await
        .expect("a question on no card");
    let err = runner
        .answer(&card, other.id.as_str(), ANSWER)
        .await
        .expect_err("not this card's question");
    assert!(
        matches!(&err, CardAnswerError::QuestionNotOnCard { question_id, card_id }
            if question_id == other.id.as_str() && card_id == &card),
        "{err:?}"
    );
    assert!(
        work.nodes_of(WorkNodeKind::Answer)
            .await
            .expect("answers")
            .is_empty()
    );
}
