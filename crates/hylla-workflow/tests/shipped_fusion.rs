//! Both fusion paths ship as editable composite DEFINITIONS, never as compiled
//! Rust: the naive `fusion` composite and the bage unit-level `bage-fusion`
//! composite resolve from the shipped library, lower to the executable node kinds,
//! name prompts the seeded registry holds, and run end to end through the
//! public [`Engine`] against a real step cache and a real `settings.db` event
//! log.
//!
//! The spawner below returns scripted agent answers. It is the harness seam,
//! not a model: what is under test is the DEFINITION's shape — which stages
//! spawn, in what order, fed by which upstream outputs, and which stage a
//! declared predicate skips.

use std::collections::BTreeSet;
use std::future::Future;
use std::sync::{Arc, Mutex};

use hylla_settings::{ProfileName, SettingsDb};
use hylla_workflow::engine::RunAdmission;
use hylla_workflow::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken, CompositeLibrary,
    DEFINITION_SCHEMA_VERSION, Engine, EventEmitter, Graph, Node, PromptKey, RetryPolicy, RunSpec,
    RunStatus, StepCache, WorkflowDefinition, executable_node_kinds, seed_shipped_defaults,
};
use serde_json::{Value, json};

/// The bage composite's name, as a declaration references it.
const BAGE: &str = "bage-fusion";

/// Scripted harness seam: answers each spawn from `decide(step_key)` and
/// records every request in spawn order.
struct Scripted {
    requests: Arc<Mutex<Vec<AgentSpawnRequest>>>,
    decide: Arc<dyn Fn(&str) -> Value + Send + Sync>,
}

impl AgentSpawner for Scripted {
    fn spawn(
        &self,
        req: AgentSpawnRequest,
        _cancel: CancelToken,
    ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send {
        let output = (self.decide)(&req.step_key);
        self.requests.lock().expect("requests").push(req);
        async move {
            Ok(AgentOutcome {
                output,
                audit_run_id: None,
            })
        }
    }
}

/// The admission proof a `RunSpec` is minted from; `hylla-runtime`'s real one
/// is out of reach from this crate's tests.
struct Admission {
    definition: WorkflowDefinition,
}

impl RunAdmission for Admission {
    fn run_id(&self) -> &str {
        "run-fusion"
    }
    fn definition(&self) -> &WorkflowDefinition {
        &self.definition
    }
    fn artifact_id(&self) -> &str {
        "github.com/acme/fused"
    }
    fn branch(&self) -> &str {
        "main"
    }
    fn snapshot(&self) -> i64 {
        7
    }
}

/// A declaration that asks a panel, then fuses its answers through `composite`,
/// binding the composite's `param` to the panel step.
fn declaration(composite: &str, param: &str) -> Value {
    json!({
        "id": "wf-fusion",
        "name": "panel then fuse",
        "schema_version": DEFINITION_SCHEMA_VERSION,
        "graph": {
            "nodes": [
                {
                    "kind": "agent",
                    "id": "panel",
                    "agent_type": "panelist",
                    "prompt": { "group": "workflow", "node_type": "panel", "action": "answer" },
                    "inputs": {}
                },
                {
                    "kind": "composite",
                    "id": "fuse",
                    "composite": composite,
                    "inputs": { param: { "step": "panel", "field": null } }
                }
            ],
            "edges": [ { "from": "panel", "to": "fuse" } ]
        }
    })
}

fn agent_keys(graph: &Graph, out: &mut BTreeSet<PromptKey>) {
    for node in &graph.nodes {
        match node {
            Node::Agent { prompt: key, .. } | Node::AgentOfType { task: key, .. } => {
                out.insert(key.clone());
            }
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
                agent_keys(body, out)
            }
            Node::Conditional { arms, .. } => {
                for arm in arms {
                    agent_keys(&arm.body, out);
                }
            }
        }
    }
}

fn node_kinds(graph: &Graph, out: &mut BTreeSet<String>) {
    for node in &graph.nodes {
        let kind = serde_json::to_value(node).expect("node json")["kind"]
            .as_str()
            .expect("kind")
            .to_string();
        out.insert(kind);
        match node {
            Node::Agent { .. } | Node::AgentOfType { .. } => {}
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
                node_kinds(body, out)
            }
            Node::Conditional { arms, .. } => {
                for arm in arms {
                    node_kinds(&arm.body, out);
                }
            }
        }
    }
}

/// Drives `definition` once with `decide` answering every spawn; returns the
/// report and every request in spawn order.
async fn drive(
    definition: WorkflowDefinition,
    decide: impl Fn(&str) -> Value + Send + Sync + 'static,
) -> (hylla_workflow::RunReport, Vec<AgentSpawnRequest>) {
    let (report, seen) = try_drive(definition, decide).await;
    (report.expect("run"), seen)
}

/// As [`drive`], handing back the engine's own refusal instead of panicking on it.
async fn try_drive(
    definition: WorkflowDefinition,
    decide: impl Fn(&str) -> Value + Send + Sync + 'static,
) -> (
    Result<hylla_workflow::RunReport, hylla_workflow::EngineError>,
    Vec<AgentSpawnRequest>,
) {
    let cache = tempfile::tempdir().expect("cache dir");
    let requests = Arc::new(Mutex::new(Vec::new()));
    let spawner = Scripted {
        requests: requests.clone(),
        decide: Arc::new(decide),
    };
    let db = SettingsDb::open_in_memory().await.expect("settings db");
    let emitter = Arc::new(EventEmitter::new(db, 4096));
    let engine = Engine::new(
        spawner,
        StepCache::new(cache.path()),
        emitter,
        1,
        RetryPolicy::none(),
    );
    let report = engine
        .run(
            RunSpec::admitted(&Admission { definition }, 0x5eed),
            CancelToken::new(),
        )
        .await;
    let seen = requests.lock().expect("requests").clone();
    (report, seen)
}

/// The panel's two answers, fed to the composite.
fn panel_answers() -> Value {
    json!({ "answers": [
        { "agent_id": "a0", "text": "Rust is memory safe. It has no GC." },
        { "agent_id": "a1", "text": "Rust is memory safe. It compiles to native code." }
    ]})
}

/// An `align` answer naming `gaps` uncovered triples.
fn aligned(gaps: Value) -> Value {
    json!({
        "winners": [
            { "triple": ["rust", "is", "memory safe"], "agent_id": "a0", "text": "Rust is memory safe." }
        ],
        "gaps": gaps
    })
}

fn step_keys(requests: &[AgentSpawnRequest]) -> Vec<&str> {
    requests.iter().map(|r| r.step_key.as_str()).collect()
}

#[test]
fn both_fusion_paths_ship_and_lower_to_the_five_primitives() {
    let lib = CompositeLibrary::shipped().expect("shipped composites");
    assert!(lib.get("fusion").is_some(), "the naive path ships");
    let bage = lib.get(BAGE).expect("the bage path ships as a definition");

    // Its stages, in declared order: decompose → align → gap re-query → recompose.
    let ids: Vec<&str> = bage.body.nodes.iter().map(Node::id).collect();
    assert_eq!(ids, vec!["decompose", "align", "gap", "recompose"]);
    let Some(Node::Conditional { arms, .. }) = bage.body.nodes.iter().find(|n| n.id() == "gap")
    else {
        panic!("the gap re-query is a conditional");
    };
    assert!(
        arms[0].predicate.is_some(),
        "the re-query arm is guarded by a declared predicate"
    );
    assert!(
        arms.last().expect("arms").predicate.is_none(),
        "a default arm skips the re-query"
    );

    // Lowered inside a declaration, it is the executable kinds and nothing else.
    for (composite, param) in [("fusion", "verdicts"), (BAGE, "panel")] {
        let def = lib
            .resolve(&declaration(composite, param))
            .unwrap_or_else(|e| panic!("{composite} resolves: {e}"));
        hylla_workflow::validate(&def).unwrap_or_else(|e| panic!("{composite}: {e:?}"));
        let mut kinds = BTreeSet::new();
        node_kinds(&def.graph, &mut kinds);
        let primitives = executable_node_kinds().expect("schema kinds");
        assert!(
            kinds.is_subset(&primitives),
            "{composite} lowered to {kinds:?}"
        );
    }
}

#[tokio::test]
async fn every_fusion_prompt_resolves_from_the_seeded_registry() {
    let db = SettingsDb::open_in_memory().await.expect("settings db");
    seed_shipped_defaults(&db).await.expect("seed");
    let lib = CompositeLibrary::shipped().expect("shipped composites");

    let mut keys = BTreeSet::new();
    for name in ["fusion", BAGE] {
        agent_keys(&lib.get(name).expect("shipped").body, &mut keys);
    }
    for action in ["decompose", "align", "gap", "recompose"] {
        assert!(
            keys.contains(&PromptKey::new("workflow", "fusion", action)),
            "{action} is a declared stage: {keys:?}"
        );
    }
    for key in &keys {
        let group = ProfileName::parse(&key.group).expect("group name");
        let body = db
            .prompt_get(&group, &key.node_type, &key.action)
            .await
            .unwrap_or_else(|e| panic!("{key:?} does not resolve: {e}"))
            .template;
        assert!(
            body.contains("HYLLA_DATA"),
            "{key:?} must name the fenced untrusted block: {body}"
        );
    }

    // The naive path's judge states the five-field verdict BEFORE composing.
    let compose = db
        .prompt_get(
            &ProfileName::parse("workflow").expect("group"),
            "fusion",
            "compose",
        )
        .await
        .expect("compose body")
        .template;
    for field in [
        "consensus",
        "contradictions",
        "partial_coverage",
        "unique_insights",
        "blind_spots",
    ] {
        assert!(compose.contains(field), "{field} missing: {compose}");
    }
}

#[tokio::test]
async fn bage_fusion_requeries_the_gaps_align_reports() {
    let def = CompositeLibrary::shipped()
        .expect("shipped")
        .resolve(&declaration(BAGE, "panel"))
        .expect("resolves");
    let fill = json!({ "units": [
        { "triple": ["rust", "compiles to", "native code"], "text": "It compiles to native code." }
    ]});
    let fill_answer = fill.clone();
    let (report, requests) = drive(def, move |key| match key {
        "panel" => panel_answers(),
        "fuse/decompose" => json!({ "units": [] }),
        "fuse/align" => aligned(json!([["rust", "compiles to", "native code"]])),
        "fuse/gap/fill" => fill_answer.clone(),
        "fuse/recompose" => json!({ "answer": "Rust is memory safe. It compiles to native code." }),
        other => panic!("unexpected spawn {other}"),
    })
    .await;

    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    assert_eq!(
        step_keys(&requests),
        vec![
            "panel",
            "fuse/decompose",
            "fuse/align",
            "fuse/gap/fill",
            "fuse/recompose"
        ]
    );
    // Each stage is fed the stage before it, never a sibling's guess.
    assert_eq!(requests[1].inputs["panel"], panel_answers());
    assert_eq!(requests[2].inputs["units"], json!({ "units": [] }));
    let recompose = &requests[4].inputs;
    assert_eq!(
        recompose["aligned"],
        aligned(json!([["rust", "compiles to", "native code"]]))
    );
    assert_eq!(recompose["gap"]["fill"], fill);
}

#[tokio::test]
async fn bage_fusion_skips_the_requery_when_align_reports_no_gap() {
    let def = CompositeLibrary::shipped()
        .expect("shipped")
        .resolve(&declaration(BAGE, "panel"))
        .expect("resolves");
    let (report, requests) = drive(def, |key| match key {
        "panel" => panel_answers(),
        "fuse/decompose" => json!({ "units": [] }),
        "fuse/align" => aligned(json!([])),
        "fuse/recompose" => json!({ "answer": "Rust is memory safe." }),
        other => panic!("unexpected spawn {other}"),
    })
    .await;

    assert_eq!(report.status, RunStatus::Completed, "{:?}", report.error);
    assert_eq!(
        step_keys(&requests),
        vec!["panel", "fuse/decompose", "fuse/align", "fuse/recompose"],
        "no gap, no re-query spawn"
    );
    assert_eq!(requests[3].inputs["aligned"], aligned(json!([])));
}

/// An `align` answer that is not the promised `{winners, gaps}` shape is a broken
/// stage, never "no gaps": reading it as one would recompose an answer with its
/// gaps silently unfilled. An agent step declares no output shape, so the
/// definition's own predicate is where the shape is enforced — the run stops
/// before recompose, loudly.
#[tokio::test]
async fn bage_fusion_refuses_an_align_answer_that_is_not_the_promised_shape() {
    let malformed = [
        json!({ "winners": [] }),
        json!({ "winners": [], "gaps": "text" }),
        json!({ "gaps": [] }),
        json!({ "winners": "text", "gaps": [] }),
        json!([]),
        json!(null),
        json!("not json at all"),
    ];
    for answer in malformed {
        let def = CompositeLibrary::shipped()
            .expect("shipped")
            .resolve(&declaration(BAGE, "panel"))
            .expect("resolves");
        let align = answer.clone();
        let (outcome, requests) = try_drive(def, move |key| match key {
            "panel" => panel_answers(),
            "fuse/decompose" => json!({ "units": [] }),
            "fuse/align" => align.clone(),
            "fuse/recompose" => json!({ "answer": "Rust is memory safe." }),
            other => panic!("unexpected spawn {other}"),
        })
        .await;
        match outcome {
            Ok(report) => assert_eq!(
                report.status,
                RunStatus::Failed,
                "align answered {answer}; the run must stop, not complete: {:?}",
                report.error
            ),
            Err(err) => assert!(
                matches!(err, hylla_workflow::EngineError::ConditionalHook { .. }),
                "align answered {answer}: {err:?}"
            ),
        }
        assert_eq!(
            step_keys(&requests),
            vec!["panel", "fuse/decompose", "fuse/align"],
            "align answered {answer}: nothing is recomposed over a broken alignment"
        );
    }
}
