//! Live-data kanban seeder (K5): drives REAL [`Engine::run`]s + a hand-emitted
//! in-flight run against a REAL on-disk `settings.db`, so the FE kanban board can
//! be rendered from actual `workflow_events` rows — never fixtures.
//!
//! Usage: `cargo run -p hylla-workflow --example kanban_demo -- <settings.db path>`
//!
//! Seeds THREE distinct runs whose pure per-run [`Board`] fold (src/board.rs)
//! covers ≥5 columns:
//! - run1 (`workflow_completed`): a 4-step chain, every step succeeds → `done`.
//! - run2 (`run_failed`): a 3-step chain whose tail agent is scripted to fail →
//!   earlier steps `done`, the tail `failed`.
//! - run3 (NO terminal): hand-emitted `run_started` + `step_started` +
//!   `human_gate_waiting` + `gate_blocked` on DISTINCT step keys → `running` +
//!   `waiting_on_human` + `blocked` — a genuinely in-flight run.
//!
//! Idempotent: every run id carries a fresh monotonic suffix, so the append-only
//! event PK never collides on rerun (a rerun just appends three more runs).
//!
//! No new deps, no manifest change: the scripted [`AgentSpawner`] is inline
//! (mirrors the `FakeHarness` pattern in `engine.rs` tests), the tmp cache is
//! `std::env::temp_dir`, and the settings db opens via the crate's own
//! `hylla-settings` dep.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;

use hylla_settings::SettingsDb;
use hylla_workflow::engine::RunAdmission;
use hylla_workflow::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, Board, CancelToken,
    DEFINITION_SCHEMA_VERSION, Edge, Engine, EventEmitter, EventName, Graph, Inputs, Node,
    PromptKey, RetryPolicy, RunSpec, RunStatus, Selector, StepCache, WorkflowDefinition,
};

/// Scripted spawner: a leaf whose `agent_type == "fail"` returns a terminal
/// [`AgentSpawnError::Failed`]; every other leaf succeeds with a small JSON
/// output. Keying the failure on `agent_type` (not `step_key`) keeps the two
/// chains independent — the same `s2` id is a success in run1 and a failure in
/// run2 without a shared-mutable decider.
struct ScriptedSpawner;

impl AgentSpawner for ScriptedSpawner {
    fn spawn(
        &self,
        req: AgentSpawnRequest,
        _cancel: CancelToken,
    ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send {
        let fail = req.agent_type == "fail";
        let step = req.step_key.clone();
        async move {
            if fail {
                Err(AgentSpawnError::Failed(format!(
                    "scripted terminal failure at {step}"
                )))
            } else {
                Ok(AgentOutcome {
                    output: json!({ "v": format!("done:{step}") }),
                    audit_run_id: None,
                })
            }
        }
    }
}

/// A monotonic suffix (nanos + a process-local counter) — unique per call within
/// a single invocation, so fresh run ids never collide on the append-only PK.
fn uniq() -> u128 {
    static C: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    nanos.wrapping_add(C.fetch_add(1, Ordering::SeqCst) as u128)
}

/// A succeeding agent leaf (`agent_type = "enrichment"`).
fn agent(id: &str, inputs: Inputs) -> Node {
    agent_ty(id, "enrichment", inputs)
}

/// An agent leaf with an explicit `agent_type` (used to mark run2's failing tail).
fn agent_ty(id: &str, ty: &str, inputs: Inputs) -> Node {
    Node::Agent {
        id: id.into(),
        agent_type: ty.into(),
        prompt: PromptKey::new("kanban-demo", ty, "run"),
        inputs,
        gate: None,
        for_each: None,
    }
}

/// A selector reading upstream field `v` (the output shape both leaf kinds emit).
fn sel(step: &str) -> Selector {
    Selector {
        step: step.into(),
        field: Some("v".into()),
    }
}

/// A frozen run spec pinning a demo artifact/branch (ArtifactRef non-empty).
fn spec(run_id: String, definition: WorkflowDefinition) -> RunSpec {
    RunSpec::admitted(
        &StubAdmission {
            run_id,
            definition,
            artifact_id: "github.com/hylla/demo".into(),
            branch: "main".into(),
            snapshot: 1,
        },
        0,
    )
}

/// Stands in for `hylla_runtime::run::AdmittedRun`, unreachable from here because
/// `hylla-runtime` depends on this crate. A demo still goes through the mint: a
/// `RunSpec` is never built from a definition alone.
struct StubAdmission {
    run_id: String,
    definition: WorkflowDefinition,
    artifact_id: String,
    branch: String,
    snapshot: i64,
}

impl RunAdmission for StubAdmission {
    fn run_id(&self) -> &str {
        &self.run_id
    }
    fn definition(&self) -> &WorkflowDefinition {
        &self.definition
    }
    fn artifact_id(&self) -> &str {
        &self.artifact_id
    }
    fn branch(&self) -> &str {
        &self.branch
    }
    fn snapshot(&self) -> i64 {
        self.snapshot
    }
}

/// A linear `s0 → s1 → … → s{n-1}` chain of succeeding agents.
fn chain(id: &str, n: usize) -> WorkflowDefinition {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    for i in 0..n {
        let inputs: Inputs = if i == 0 {
            Inputs::new()
        } else {
            BTreeMap::from([("prev".to_string(), sel(&format!("s{}", i - 1)))])
        };
        nodes.push(agent(&format!("s{i}"), inputs));
        if i > 0 {
            edges.push(Edge {
                from: format!("s{}", i - 1),
                to: format!("s{i}"),
            });
        }
    }
    WorkflowDefinition {
        id: id.into(),
        name: id.into(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        graph: Graph { nodes, edges },
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
    }
}

/// A 3-step chain whose tail `s2` is scripted to fail (`agent_type = "fail"`).
fn failing_chain(id: &str) -> WorkflowDefinition {
    let graph = Graph {
        nodes: vec![
            agent("s0", Inputs::new()),
            agent("s1", BTreeMap::from([("prev".to_string(), sel("s0"))])),
            agent_ty(
                "s2",
                "fail",
                BTreeMap::from([("prev".to_string(), sel("s1"))]),
            ),
        ],
        edges: vec![
            Edge {
                from: "s0".into(),
                to: "s1".into(),
            },
            Edge {
                from: "s1".into(),
                to: "s2".into(),
            },
        ],
    };
    WorkflowDefinition {
        id: id.into(),
        name: id.into(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        graph,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
    }
}

/// Distinct populated columns for one run's event slice (wire strings).
async fn run_columns(
    emitter: &EventEmitter,
    run_id: &str,
) -> Result<BTreeSet<String>, Box<dyn std::error::Error>> {
    // Per-run scoping is mandatory: `Board::fold` collides step keys across runs.
    let listing = emitter.events_after(None, Some(run_id), None).await?;
    let board = Board::fold(&listing.items);
    let mut cols = BTreeSet::new();
    for col in board.columns().values() {
        // Column has no Hash/Ord; project to its stable snake_case wire string.
        let wire = serde_json::to_value(col)?;
        cols.insert(wire.as_str().unwrap_or_default().to_string());
    }
    Ok(cols)
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: kanban_demo <settings.db path>")?;

    // Ensure the parent dir exists (fail-loud on a bad path, never silent).
    if let Some(parent) = std::path::Path::new(&path).parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let db = SettingsDb::open(path.as_str()).await?;
    let emitter = Arc::new(EventEmitter::new(db, 8192));

    // Fresh per-invocation cache dir (run ids are already unique, so no cross-run
    // hits; a private dir keeps reruns from touching stale entries).
    let cache_dir = std::env::temp_dir().join(format!(
        "hylla-kanban-demo-{}-{}",
        std::process::id(),
        uniq()
    ));
    std::fs::create_dir_all(&cache_dir)?;
    let cache = StepCache::new(cache_dir.clone());

    let engine = Engine::new(
        ScriptedSpawner,
        cache,
        emitter.clone(),
        4,
        RetryPolicy::none(),
    );

    let run1 = format!("kanban-demo-complete-{}", uniq());
    let run2 = format!("kanban-demo-failed-{}", uniq());
    let run3 = format!("kanban-demo-inflight-{}", uniq());

    // run1 — every step completes → `workflow_completed`.
    let r1 = engine
        .run(
            spec(run1.clone(), chain("wf-complete", 4)),
            CancelToken::new(),
        )
        .await?;
    assert_eq!(r1.status, RunStatus::Completed, "run1 must complete");

    // run2 — tail fails → `run_failed` (earlier steps still cached/done).
    let r2 = engine
        .run(
            spec(run2.clone(), failing_chain("wf-failed")),
            CancelToken::new(),
        )
        .await?;
    assert_eq!(r2.status, RunStatus::Failed, "run2 must fail");

    // run3 — hand-emitted in-flight run: NO terminal event, three distinct step
    // keys spanning running / waiting_on_human / blocked.
    let wf3 = Some("wf-inflight".to_string());
    let id3 = Some(run3.clone());
    emitter
        .emit(
            EventName::RunStarted,
            id3.clone(),
            wf3.clone(),
            None,
            json!({}),
        )
        .await?;
    emitter
        .emit(
            EventName::StepStarted,
            id3.clone(),
            wf3.clone(),
            Some("running_step".into()),
            json!({ "attempt": 0 }),
        )
        .await?;
    emitter
        .emit(
            EventName::HumanGateWaiting,
            id3.clone(),
            wf3.clone(),
            Some("approval_step".into()),
            json!({ "reason": "awaiting reviewer" }),
        )
        .await?;
    emitter
        .emit(
            EventName::GateBlocked,
            id3.clone(),
            wf3.clone(),
            Some("blocked_step".into()),
            json!({ "gate": "resource_lock" }),
        )
        .await?;

    // ---- self-verify the K5 acceptance against the durable log ----
    let all = emitter.events_after(None, None, None).await?;
    let total_events = all.items.len();
    let distinct_runs: BTreeSet<_> = all.items.iter().filter_map(|e| e.run_id.clone()).collect();

    let mut columns = BTreeSet::new();
    for run in [&run1, &run2, &run3] {
        let cols = run_columns(&emitter, run).await?;
        println!("run {run}: columns {cols:?}");
        columns.extend(cols);
    }

    println!(
        "seeded {} events across {} runs; union columns {:?}",
        total_events,
        distinct_runs.len(),
        columns
    );

    assert!(
        total_events >= 30,
        "expected >=30 events, got {total_events}"
    );
    assert!(
        distinct_runs.len() >= 3,
        "expected >=3 runs, got {}",
        distinct_runs.len()
    );
    assert!(
        columns.len() >= 5,
        "expected >=5 populated columns, got {}: {columns:?}",
        columns.len()
    );

    // Best-effort cache cleanup — a leftover tmp dir is harmless, so a failure to
    // remove it must not fail the seeder (why-comment per HYLLA.md §8).
    let _ = std::fs::remove_dir_all(&cache_dir);

    Ok(())
}
