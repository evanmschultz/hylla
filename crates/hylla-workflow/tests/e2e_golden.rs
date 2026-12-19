//! Engine-level GOLDEN DAG + resume-replay determinism (UNIT W9-F).
//!
//! One stable golden covers EVERY node variant in the current typed schema
//! (`agent`/`parallel`/`pipeline`/`conditional`/`loop` — no loop-until, no
//! dynamic fan-out) plus both shipped composites, driven end-to-end through the PUBLIC
//! [`Engine`] API against REAL infrastructure: a `sh -c` scripted subprocess
//! [`AgentSpawner`], a real on-disk [`StepCache`], and a real in-memory
//! `settings.db` event log. No behavioral mocks (the quality bar): the fake harness
//! is a real-data provider (echoes scripted NDJSON from an actual child process)
//! and a spawn-count spy, never a stubbed behavior object.
//!
//! Determinism strategy: the golden DAG is fully SEQUENTIAL (every scope is a
//! chain — root edges + internally-chained container bodies), so at most one
//! leaf/predicate is ever in flight ⇒ the event emission order is deterministic
//! regardless of runtime scheduling. Genuine concurrency + a test-forced
//! completion order is proven SEPARATELY ([`real_program::concurrent_completion_order_stable`],
//! AC7) so the golden itself never depends on a race.

use std::collections::BTreeSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hylla_settings::SettingsDb;
use hylla_workflow::engine::RunAdmission;
use hylla_workflow::{
    AgentOutcome, AgentSpawnError, AgentSpawnRequest, AgentSpawner, Arm, Board, CancelToken,
    CompositeError, CompositeLibrary, DEFINITION_SCHEMA_VERSION, Edge, Engine, EventEmitter,
    EventName, Graph, Inputs, Node, PromptKey, RetryPolicy, RunSpec, RunStatus, Selector,
    StepCache, WorkflowDefinition, WorkflowPersistError, executable_node_kinds,
};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------
// Real `sh -c` subprocess spawner (sanctioned FakeHarness pattern).
// ---------------------------------------------------------------------------

/// Scripted per-request behavior. `Echo` runs a REAL `sh -c` child that
/// `printf`s one `{"output": …}` NDJSON line; `Gated` runs the same child, but
/// it first creates `<dir>/started.<step>` and then waits until the test
/// creates `<dir>/release.<step>`, so the test decides when each step ends;
/// `Park` blocks forever (the SIGKILL fixture parks mid-run so early steps stay
/// durably cached). Never a behavioral mock — a real subprocess / real park.
#[derive(Clone)]
enum Beh {
    Echo { output: Value },
    Gated { output: Value, dir: PathBuf },
    Park,
}

/// How many 10 ms polls a `Gated` child waits for its release before it exits
/// non-zero with no output: a broken run fails its step in about ten seconds
/// instead of hanging.
const GATE_POLLS: u32 = 1000;

/// Real-subprocess [`AgentSpawner`] + spawn spy: counts spawns, records received
/// step keys (order = spawn order), and returns a DETERMINISTIC per-step audit
/// run id so the golden pins the audit-linkage field.
struct ShSpawner {
    spawns: Arc<AtomicUsize>,
    received: Arc<Mutex<Vec<String>>>,
    /// The COMPLETE requests, in spawn order — the composite-lowering oracle's
    /// instrument (agent type + resolved inputs, not just the step key).
    requests: Arc<Mutex<Vec<AgentSpawnRequest>>>,
    decide: Arc<dyn Fn(&AgentSpawnRequest) -> Beh + Send + Sync>,
}

impl ShSpawner {
    fn new(decide: impl Fn(&AgentSpawnRequest) -> Beh + Send + Sync + 'static) -> Self {
        Self {
            spawns: Arc::new(AtomicUsize::new(0)),
            received: Arc::new(Mutex::new(Vec::new())),
            requests: Arc::new(Mutex::new(Vec::new())),
            decide: Arc::new(decide),
        }
    }
}

/// Run a real `sh -c` child; `args` become `$1`, `$2`, … verbatim (distinct argv
/// slots ⇒ no shell escaping). Blocking `std::process` on `spawn_blocking` so the
/// async runtime is never stalled.
async fn run_sh(script: String, args: Vec<String>) -> std::io::Result<std::process::Output> {
    tokio::task::spawn_blocking(move || {
        std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .arg("sh") // $0
            .args(&args)
            .output()
    })
    .await
    .expect("spawn_blocking join")
}

impl AgentSpawner for ShSpawner {
    fn spawn(
        &self,
        req: AgentSpawnRequest,
        _cancel: CancelToken,
    ) -> impl Future<Output = Result<AgentOutcome, AgentSpawnError>> + Send {
        let beh = (self.decide)(&req);
        let spawns = self.spawns.clone();
        let received = self.received.clone();
        let requests = self.requests.clone();
        async move {
            spawns.fetch_add(1, Ordering::SeqCst);
            received
                .lock()
                .expect("received")
                .push(req.step_key.clone());
            requests.lock().expect("requests").push(req.clone());
            let audit_run_id = Some(format!("audit-{}", req.step_key));
            match beh {
                // Parks forever; arm type unifies to the async block's Result.
                Beh::Park => std::future::pending().await,
                Beh::Echo { output } => {
                    let ndjson = json!({ "output": output }).to_string();
                    complete(
                        run_sh("printf '%s\\n' \"$1\"".into(), vec![ndjson]).await,
                        audit_run_id,
                    )
                }
                Beh::Gated { output, dir } => {
                    let ndjson = json!({ "output": output }).to_string();
                    let script = format!(
                        "touch \"$2/started.$3\" || exit 2; i=0; \
                         while [ ! -e \"$2/release.$3\" ]; do \
                         i=$((i + 1)); [ \"$i\" -gt {GATE_POLLS} ] && exit 3; sleep 0.01; \
                         done; printf '%s\\n' \"$1\""
                    );
                    let args = vec![ndjson, dir.display().to_string(), req.step_key.clone()];
                    complete(run_sh(script, args).await, audit_run_id)
                }
            }
        }
    }
}

/// Parse a child's first NDJSON line into the step's outcome.
fn complete(
    out: std::io::Result<std::process::Output>,
    audit_run_id: Option<String>,
) -> Result<AgentOutcome, AgentSpawnError> {
    let out = out.map_err(|e| AgentSpawnError::Spawn(e.to_string()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let parsed: Value = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .and_then(|l| serde_json::from_str(l).ok())
        .ok_or_else(|| AgentSpawnError::Spawn("no NDJSON line".into()))?;
    Ok(AgentOutcome {
        output: parsed.get("output").cloned().unwrap_or(Value::Null),
        audit_run_id,
    })
}

// ---------------------------------------------------------------------------
// Test helpers (std-only tempdir, def builders, event normalizer, cache walk).
// ---------------------------------------------------------------------------

/// std-only tempdir (no `tempfile` dep); removed on drop.
struct TmpDir(PathBuf);

impl TmpDir {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let p = std::env::temp_dir().join(format!(
            "hylla-wf-e2e-{}-{}-{}",
            std::process::id(),
            nanos,
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&p).expect("create tempdir");
        TmpDir(p)
    }
}

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0); // best-effort
    }
}

fn sel(step: &str) -> Selector {
    Selector {
        step: step.into(),
        field: None,
    }
}

fn agent(id: &str, ty: &str, inputs: Inputs) -> Node {
    Node::Agent {
        id: id.into(),
        agent_type: ty.into(),
        prompt: PromptKey::new("golden", ty, "run"),
        inputs,
        gate: None,
        for_each: None,
    }
}

/// Two agents chained `<a> -> <b>` — the deterministic body for the `pipeline`
/// and `parallel` container variants (kept sequential so the golden never races).
fn chained_pair(a: &str, b: &str) -> Graph {
    Graph {
        nodes: vec![
            agent(a, "enrichment", Inputs::new()),
            agent(b, "enrichment", Inputs::new()),
        ],
        edges: vec![Edge {
            from: a.into(),
            to: b.into(),
        }],
    }
}

/// The GOLDEN definition: a fully-sequential root chain exercising all five
/// primitives PLUS both shipped composites.
/// `prep -> pipe -> par -> cond -> loop -> judge -> fuse`; the conditional reads
/// `prep` (predicate steers on its `step` field), the loop runs twice, the
/// `judge` COMPOSITE reads the conditional and the `fusion` COMPOSITE reads
/// judge. The judge/fusion stages are declaration assets resolved through
/// [`CompositeLibrary`], so their dependency edges and
/// observable outputs stay golden while the compiled variants are gone.
fn golden_def() -> WorkflowDefinition {
    let declaration = golden_declaration();
    CompositeLibrary::shipped()
        .expect("shipped composites parse")
        .resolve(&declaration)
        .expect("golden declaration resolves")
}

/// The golden as a RAW DECLARATION: the five-primitive prefix serialized from the
/// typed builder, plus the two composite reference nodes an editor would write.
fn golden_declaration() -> Value {
    let mut declaration = serde_json::to_value(golden_prefix()).expect("prefix→value");
    let nodes = declaration["graph"]["nodes"]
        .as_array_mut()
        .expect("nodes array");
    nodes.push(json!({
        "kind": "composite", "id": "judge", "composite": "judge",
        "inputs": { "candidates": { "step": "cond", "field": null } }
    }));
    nodes.push(json!({
        "kind": "composite", "id": "fuse", "composite": "fusion",
        "inputs": { "verdicts": { "step": "judge", "field": null } }
    }));
    declaration
}

/// The golden's five-primitive prefix + the FULL root chain edges (including the
/// two edges into the composite references appended by [`golden_declaration`]).
fn golden_prefix() -> WorkflowDefinition {
    let cond = Node::Conditional {
        id: "cond".into(),
        inputs: Inputs::from([("p".to_string(), sel("prep"))]),
        arms: vec![
            Arm {
                predicate: Some("hylla.input.p.step === \"prep\"".into()),
                hook_kind: None,
                body: Graph {
                    nodes: vec![agent("hit", "enrichment", Inputs::new())],
                    edges: vec![],
                },
            },
            Arm {
                predicate: None,
                hook_kind: None,
                body: Graph {
                    nodes: vec![agent("miss", "enrichment", Inputs::new())],
                    edges: vec![],
                },
            },
        ],
    };
    let nodes = vec![
        agent("prep", "enrichment", Inputs::new()),
        Node::Pipeline {
            id: "pipe".into(),
            body: chained_pair("p0", "p1"),
        },
        Node::Parallel {
            id: "par".into(),
            body: chained_pair("q0", "q1"),
        },
        cond,
        Node::Loop {
            id: "loop".into(),
            body: Graph {
                nodes: vec![agent("w", "enrichment", Inputs::new())],
                edges: vec![],
            },
            max_iterations: Some(2),
        },
    ];
    let chain = ["prep", "pipe", "par", "cond", "loop", "judge", "fuse"];
    let edges = chain
        .windows(2)
        .map(|w| Edge {
            from: w[0].into(),
            to: w[1].into(),
        })
        .collect();
    WorkflowDefinition {
        id: "wf-golden".into(),
        name: "golden".into(),
        schema_version: DEFINITION_SCHEMA_VERSION,
        subscriptions: Vec::new(),
        hook_kinds: Vec::new(),
        board: None,
        graph: Graph { nodes, edges },
    }
}

/// A run spec with the given ids/seed; artifact/branch/snapshot pinned constant
/// so the run identity (and thus the golden `content_hash`) is stable.
fn spec(run_id: &str, def: WorkflowDefinition, seed: u64) -> RunSpec {
    RunSpec::admitted(
        &StubAdmission {
            run_id: run_id.into(),
            definition: def,
            artifact_id: "github.com/acme/repo".into(),
            branch: "main".into(),
            snapshot: 7,
        },
        seed,
    )
}

/// Stands in for `hylla_runtime::run::AdmittedRun`, which this crate's tests cannot
/// reach (`hylla-runtime` depends on this crate, not the reverse). Exercises the same
/// external-caller path production uses: a `RunSpec` is minted from a proof, never
/// from a definition alone.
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

/// Every leaf echoes `{"step": <step_key>}` with no delay — deterministic output
/// (steers the conditional predicate) and no scheduling race in the golden chain.
fn golden_spawner() -> ShSpawner {
    ShSpawner::new(|req| Beh::Echo {
        output: json!({ "step": req.step_key }),
    })
}

async fn emitter() -> Arc<EventEmitter> {
    let db = SettingsDb::open_in_memory().await.expect("settings db");
    Arc::new(EventEmitter::new(db, 8192))
}

/// Normalize a run's event log to a reviewable, byte-stable string. Strips
/// FOUR fields total: the two genuinely VOLATILE ones — UUIDv7 `id` and
/// wall-clock `ts_ms` — dropped unconditionally; and two fields that are
/// per-run CONSTANTS rather than golden content — `run_id` (== this run's id,
/// varies only across `spec()` calls, never within a log) and `workflow`
/// (== the definition id, fixed per golden def) — dropped only AFTER
/// asserting they equal the expected constant on EVERY event, so any drift
/// (e.g. an event misattributed to another run/workflow) fails loud here
/// rather than being silently swallowed by the strip. `scope` is likewise
/// asserted (it is `name.scope()`, a pure function of the kept `name` field
/// — see `event.rs:348`) then dropped as redundant with `name`. Keeps event
/// NAME, `step_key`, and full `payload` (content hash, arm index, agent type,
/// cached markers, audit-linkage) GOLDEN, in emission order (line index =
/// deterministic position, itself a golden ordering assertion).
fn normalize_events(run_id: &str, workflow_id: &str, events: &[hylla_workflow::Event]) -> String {
    let mut out = String::new();
    for (i, e) in events.iter().enumerate() {
        assert_eq!(e.run_id.as_deref(), Some(run_id), "event {i} run_id drift");
        assert_eq!(
            e.workflow.as_deref(),
            Some(workflow_id),
            "event {i} workflow drift"
        );
        assert_eq!(e.scope, e.name.scope(), "event {i} scope/name desync");
        let step = e.step_key.as_deref().unwrap_or("-");
        let payload = serde_json::to_string(&e.payload).expect("payload json");
        out.push_str(&format!(
            "{i:02} {} step={step} payload={payload}\n",
            e.name.wire()
        ));
    }
    out
}

/// Drain the full event log for `run_id` (cursor-drained, no limit ⇒ no silent
/// cap).
async fn drain_events(emitter: &EventEmitter, run_id: &str) -> Vec<hylla_workflow::Event> {
    let listing = emitter
        .events_after(Some("0"), Some(run_id), None)
        .await
        .expect("events");
    assert!(!listing.truncated, "unexpected truncation");
    listing.items
}

/// The set of cache-entry BASENAMES under `base` (recursive). Basename =
/// `xxh64(step_key)_input_hash.json`, so the set is a structural fingerprint of
/// which `(step_key, input_hash)` results were cached — identical inputs ⇒
/// identical basenames, a changed seed/upstream ⇒ a different basename (a miss).
fn cache_basenames(base: &Path) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    fn rec(dir: &Path, set: &mut BTreeSet<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                rec(&p, set);
            } else if p.extension().is_some_and(|x| x == "json") {
                set.insert(p.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    rec(base, &mut set);
    set
}

/// Read every completed `*.json` cache file → `basename → bytes` (skips the
/// `.json.tmp` write-ahead files, so a half-written entry is never captured).
fn cache_bytes(base: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut map = std::collections::BTreeMap::new();
    fn rec(dir: &Path, map: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                rec(&p, map);
            } else if p.extension().is_some_and(|x| x == "json") {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                map.insert(name, std::fs::read(&p).expect("read cache file"));
            }
        }
    }
    rec(base, &mut map);
    map
}

/// Compare `actual` against a checked-in plain-file golden (no `insta` dep).
/// `HYLLA_WF_BLESS=1` writes/refreshes the snapshot instead of asserting.
fn assert_golden(name: &str, actual: &str) {
    let path = Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("runtime test package"))
        .join("tests/snapshots")
        .join(name);
    if std::env::var("HYLLA_WF_BLESS").is_ok() {
        std::fs::create_dir_all(path.parent().unwrap()).expect("mkdir snapshots");
        std::fs::write(&path, actual).expect("write golden");
        return;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!("missing golden {path:?}: {e} (regenerate with HYLLA_WF_BLESS=1)")
    });
    assert_eq!(actual, &expected, "golden mismatch for {name}");
}

/// Run the golden def once against fresh infra; return
/// `(normalized_log, step_keys, cache_basenames, output_json, board_json)`.
async fn run_golden_once(run_id: &str) -> (String, Vec<String>, BTreeSet<String>, String, String) {
    let tmp = TmpDir::new();
    let cache = StepCache::new(tmp.0.clone());
    let spawner = golden_spawner();
    let received = spawner.received.clone();
    let emitter = emitter().await;
    let engine = Engine::new(spawner, cache, emitter.clone(), 4, RetryPolicy::none());
    let report = engine
        .run(spec(run_id, golden_def(), 0xC0FFEE), CancelToken::new())
        .await
        .expect("run");
    assert_eq!(report.status, RunStatus::Completed);
    let events = drain_events(&emitter, run_id).await;
    let board = Board::fold(&events);
    let log = normalize_events(run_id, "wf-golden", &events);
    let keys = received.lock().unwrap().clone();
    let bases = cache_basenames(&tmp.0);
    let output = serde_json::to_string(&report.output).expect("output json");
    let board_json = serde_json::to_string(&board).expect("board json");
    (log, keys, bases, output, board_json)
}

/// The SHIPPED composites resolve through the same mechanism a user's asset
/// does — they are data, not a compiled special case.
#[tokio::test]
async fn shipped_composites_resolve_like_any_other() {
    let lib = CompositeLibrary::shipped().expect("shipped composites parse");
    assert_eq!(lib.declared(), vec!["bage-fusion", "fusion", "judge"]);
    // The golden declaration references judge and fusion and lowers to a valid
    // definition; `bage-fusion` is driven in `shipped_fusion.rs`.
    let def = golden_def();
    hylla_workflow::validate(&def).expect("lowered golden validates");
}

mod real_program {
    use super::*;

    // ---------------------------------------------------------------------------
    // AC1–AC3: one stable golden over every node variant.
    // ---------------------------------------------------------------------------

    #[tokio::test]
    async fn golden_dag_event_log() {
        let (log, keys, bases, output, _board) = run_golden_once("run-golden").await;

        // AC1: every variant's leaves executed (agent/pipeline/parallel/conditional
        // arm/loop×2) plus both COMPOSITE scopes' leaves, in the deterministic
        // sequential order. `judge`/`fuse` are now composite scopes, so their leaves
        // key one level deeper — the stages, edges and outputs survive, the compiled
        // variants do not.
        assert_eq!(
            keys,
            vec![
                "prep",
                "pipe/p0",
                "pipe/p1",
                "par/q0",
                "par/q1",
                "cond/hit",
                "loop#0/w",
                "loop#1/w",
                "judge/score",
                "fuse/compose",
            ],
        );
        // AC3: the COMPLETE normalized event log is golden.
        assert_golden("golden_dag_events.txt", &log);
        // The cache-basename fingerprint is golden too (locks step-key/input-hash set).
        let bases_str = bases.iter().cloned().collect::<Vec<_>>().join("\n") + "\n";
        assert_golden("golden_dag_cache_basenames.txt", &bases_str);
        // Output shape is golden (fusion leaf = an ordinary agent spawn, W9-F note).
        assert_golden("golden_dag_output.json", &(output + "\n"));
    }

    // ---------------------------------------------------------------------------
    // HC-1: composites are DECLARATION assets, not compiled `Node` variants.
    // ---------------------------------------------------------------------------

    /// One critic composite asset, written to `dir` as the file a user would edit.
    /// `body` is spliced verbatim so the two variants differ ONLY in that JSON.
    fn write_critic(dir: &Path, body: Value) -> PathBuf {
        let path = dir.join("critic.json");
        let asset =
            json!({ "name": "critic", "schema_version": DEFINITION_SCHEMA_VERSION, "body": body });
        std::fs::write(
            &path,
            serde_json::to_vec_pretty(&asset).expect("asset json"),
        )
        .expect("write composite asset");
        path
    }

    /// The ONE declaration both critic variants run under: `prep -> critic`, with the
    /// composite's `draft` parameter bound to `prep`'s output at the reference site.
    fn critic_declaration(id: &str, composite: &str) -> Value {
        json!({
            "id": id,
            "name": "critic",
            "schema_version": DEFINITION_SCHEMA_VERSION,
            "graph": {
                "nodes": [
                    { "kind": "agent", "id": "prep", "agent_type": "enrichment",
                      "prompt": { "group": "golden", "node_type": "enrichment", "action": "run" },
                      "inputs": {} },
                    { "kind": "composite", "id": "critic", "composite": composite,
                      "inputs": { "draft": { "step": "prep", "field": null } } }
                ],
                "edges": [ { "from": "prep", "to": "critic" } ]
            }
        })
    }

    /// Store `declaration` VERBATIM in a real `settings.db`, read it back through the
    /// production [`WorkflowDefinition::load_declared`] path under `lib`, run it, and
    /// return the complete spawn trace `(step_key, agent_type, resolved_inputs)`.
    async fn declared_spawn_trace(
        run_id: &str,
        declaration: &Value,
        lib: &CompositeLibrary,
    ) -> Result<Vec<(String, String, Value)>, WorkflowPersistError> {
        let id = declaration["id"]
            .as_str()
            .expect("declaration id")
            .to_string();
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        db.workflow_upsert(&id, "critic", DEFINITION_SCHEMA_VERSION, declaration)
            .await
            .expect("store the declaration verbatim");
        let def = WorkflowDefinition::load_declared(&db, &id, lib)
            .await?
            .expect("declaration present");

        let tmp = TmpDir::new();
        let spawner = golden_spawner();
        let requests = spawner.requests.clone();
        let engine = Engine::new(
            spawner,
            StepCache::new(tmp.0.clone()),
            emitter().await,
            4,
            RetryPolicy::none(),
        );
        let report = engine
            .run(spec(run_id, def, 0xC0FFEE), CancelToken::new())
            .await
            .expect("run");
        assert_eq!(report.status, RunStatus::Completed);
        let trace = requests
            .lock()
            .expect("requests")
            .iter()
            .map(|r| (r.step_key.clone(), r.agent_type.clone(), r.inputs.clone()))
            .collect();
        Ok(trace)
    }

    /// HC-1 oracle. A composite is a word of the DECLARATION layer: an uncompiled
    /// `critic` asset drives exactly the agent types, dependency order and resolved
    /// inputs it declares; EDITING that asset changes the trace with no Rust change;
    /// an unresolvable reference refuses by type and reaches no engine at all.
    ///
    /// GUARD (may only say NO): the executable vocabulary is READ from the generated
    /// schema, so `judge`/`fusion` — or any future compiled composite — cannot
    /// survive as `Node` variants.
    #[tokio::test]
    async fn hc1_declared_composite_spawn_trace() {
        // GUARD. `executable_node_kinds` projects the `kind` const off every arm of
        // the derived `Node` oneOf, so a variant added tomorrow joins this set by
        // construction — never a hand-listed vocabulary, never a source-text scan a
        // rename or a macro would evade.
        let kinds = executable_node_kinds().expect("generated schema shape");
        let six: BTreeSet<String> = [
            "agent",
            "agent_of_type",
            "parallel",
            "pipeline",
            "conditional",
            "loop",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
        assert_eq!(
            kinds, six,
            "the executable Node vocabulary must be exactly the six kinds"
        );

        let dir = TmpDir::new();

        // Declaration v1: the composite is ONE reviewer reading the bound parameter.
        write_critic(
            &dir.0,
            json!({
                "nodes": [ { "kind": "agent", "id": "review", "agent_type": "critic",
                             "prompt": { "group": "golden", "node_type": "critic", "action": "run" },
                             "inputs": { "draft": { "step": "draft", "field": null } } } ],
                "edges": []
            }),
        );
        let mut lib = CompositeLibrary::new();
        lib.insert_json(&std::fs::read_to_string(dir.0.join("critic.json")).expect("read v1"))
            .expect("admit critic v1");
        let trace_v1 = declared_spawn_trace(
            "run-hc1-a",
            &critic_declaration("wf-critic-a", "critic"),
            &lib,
        )
        .await
        .expect("v1 resolves and runs");

        // Independently written expectation — the DECLARED types, order and inputs.
        assert_eq!(
            trace_v1,
            vec![
                ("prep".to_string(), "enrichment".to_string(), json!({})),
                (
                    "critic/review".to_string(),
                    "critic".to_string(),
                    json!({ "draft": { "step": "prep" } })
                ),
            ]
        );

        // Declaration v2: the SAME reference site, the composite ASSET edited to add a
        // second stage. No Rust below this line differs from the v1 path.
        write_critic(
            &dir.0,
            json!({
                "nodes": [
                    { "kind": "agent", "id": "review", "agent_type": "critic",
                      "prompt": { "group": "golden", "node_type": "critic", "action": "run" },
                      "inputs": { "draft": { "step": "draft", "field": null } } },
                    { "kind": "agent", "id": "revise", "agent_type": "editor",
                      "prompt": { "group": "golden", "node_type": "editor", "action": "run" },
                      "inputs": { "src": { "step": "review", "field": null } } }
                ],
                "edges": [ { "from": "review", "to": "revise" } ]
            }),
        );
        let mut lib_v2 = CompositeLibrary::new();
        lib_v2
            .insert_json(&std::fs::read_to_string(dir.0.join("critic.json")).expect("read v2"))
            .expect("admit critic v2");
        let trace_v2 = declared_spawn_trace(
            "run-hc1-b",
            &critic_declaration("wf-critic-b", "critic"),
            &lib_v2,
        )
        .await
        .expect("v2 resolves and runs");

        assert_eq!(
            trace_v2,
            vec![
                ("prep".to_string(), "enrichment".to_string(), json!({})),
                (
                    "critic/review".to_string(),
                    "critic".to_string(),
                    json!({ "draft": { "step": "prep" } })
                ),
                (
                    "critic/revise".to_string(),
                    "editor".to_string(),
                    json!({ "src": { "step": "critic/review" } })
                ),
            ]
        );
        assert_ne!(trace_v1, trace_v2, "editing the asset must move the trace");

        // An ABSENT composite refuses by type. The v1 run above is the accept control
        // for the same declaration shape, so the zero-spawn claim is a contrast, not a
        // vacuous one: `load_declared` is the ONLY route from a stored declaration to
        // a `RunSpec`, and it returns no definition here, so no engine is constructed.
        let err = declared_spawn_trace(
            "run-hc1-missing",
            &critic_declaration("wf-critic-missing", "nope"),
            &lib,
        )
        .await
        .expect_err("an undeclared composite must refuse");
        let WorkflowPersistError::Composite(CompositeError::UnknownComposite {
            reference,
            composite,
            declared,
        }) = err
        else {
            panic!("expected Composite(UnknownComposite), got {err:?}");
        };
        assert_eq!(reference, "critic");
        assert_eq!(composite, "nope");
        assert_eq!(
            declared,
            vec!["critic".to_string()],
            "refusal names what WAS declared"
        );
    }

    // ---------------------------------------------------------------------------
    // AC4: two fresh runs are byte-identical across every observable surface.
    // ---------------------------------------------------------------------------

    #[tokio::test]
    async fn two_runs_identical() {
        let (log_a, keys_a, bases_a, out_a, board_a) = run_golden_once("run-det").await;
        let (log_b, keys_b, bases_b, out_b, board_b) = run_golden_once("run-det").await;
        assert_eq!(log_a, log_b, "normalized event logs diverge");
        assert_eq!(keys_a, keys_b, "spawn step-key sequences diverge");
        assert_eq!(bases_a, bases_b, "cache-entry basenames diverge");
        assert_eq!(out_a, out_b, "root outputs diverge");
        assert_eq!(board_a, board_b, "Board folds diverge");
    }

    // ---------------------------------------------------------------------------
    // AC6: a changed hook seed OR changed upstream output = a STRUCTURAL cache miss
    // (no stale branch/leaf result reused).
    // ---------------------------------------------------------------------------

    /// A minimal conditional-only def whose predicate is seed-driven, so the folded
    /// `hook_seed` gates the conditional-completion cache.
    fn seeded_cond_def() -> WorkflowDefinition {
        WorkflowDefinition {
            id: "wf-seed".into(),
            name: "seed".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
            graph: Graph {
                nodes: vec![Node::Conditional {
                    id: "c".into(),
                    inputs: Inputs::new(),
                    arms: vec![
                        Arm {
                            predicate: Some("Math.random() < 2".into()), // seeded rng, always true
                            hook_kind: None,
                            body: Graph {
                                nodes: vec![agent("t", "enrichment", Inputs::new())],
                                edges: vec![],
                            },
                        },
                        Arm {
                            predicate: None,
                            hook_kind: None,
                            body: Graph {
                                nodes: vec![agent("d", "enrichment", Inputs::new())],
                                edges: vec![],
                            },
                        },
                    ],
                }],
                edges: vec![],
            },
        }
    }

    /// Count `gate_passed` events for a run — one is emitted ONLY when the
    /// conditional MISSED its completion cache and re-evaluated the predicate. A
    /// cache HIT emits `step_scheduled` + `step_completed` with NO `gate_passed`.
    async fn gate_count(emitter: &EventEmitter, run_id: &str) -> usize {
        drain_events(emitter, run_id)
            .await
            .iter()
            .filter(|e| e.name == EventName::GatePassed)
            .count()
    }

    #[tokio::test]
    async fn different_seed_misses_conditional_cache() {
        let tmp = TmpDir::new();
        let cache = StepCache::new(tmp.0.clone());
        let emitter = emitter().await;

        let run = |seed: u64| {
            let cache = cache.clone();
            let emitter = emitter.clone();
            async move {
                let spawner = ShSpawner::new(|req| Beh::Echo {
                    output: json!({ "step": req.step_key }),
                });
                let engine = Engine::new(spawner, cache, emitter, 4, RetryPolicy::none());
                engine
                    .run(
                        spec("run-seed", seeded_cond_def(), seed),
                        CancelToken::new(),
                    )
                    .await
                    .expect("run");
            }
        };

        // Same run_id + cache dir throughout, so the conditional-completion cache is
        // shared: only the folded seed changes its input-hash (basename).
        run(0xAAAA).await; // seed A, first time  → MISS  → 1 gate_passed
        run(0xAAAA).await; // seed A, again       → HIT   → 0 gate_passed
        run(0xBBBB).await; // seed B (different)  → MISS  → 1 gate_passed

        // The durable log aggregates all three runs (shared run_id). Re-evaluations
        // = the number of MISSES: run1 (new seed) + run3 (new seed) = 2; run2 reused
        // seed A's cached completion and emitted no gate.
        assert_eq!(
            gate_count(&emitter, "run-seed").await,
            2,
            "same seed must HIT (no gate); a different seed must MISS (a fresh gate)"
        );
    }

    /// The `xxh64(step_key)` hex prefix a [`StepCache`] basename starts with
    /// (`entry_path` format: `{xxh64(step_key):016x}_{input_hash:016x}.json`,
    /// engine.rs:206-212) — lets the test pick out ONE step's cache entry from
    /// the flat basename set without guessing.
    fn step_prefix(step_key: &str) -> String {
        format!(
            "{:016x}_",
            xxhash_rust::xxh64::xxh64(step_key.as_bytes(), 0)
        )
    }

    /// The single basename in `set` whose filename starts with `step`'s prefix.
    fn basename_for(set: &BTreeSet<String>, step: &str) -> String {
        let prefix = step_prefix(step);
        let mut hits = set.iter().filter(|b| b.starts_with(&prefix));
        let found = hits
            .next()
            .unwrap_or_else(|| panic!("no cache entry for {step}"));
        assert!(hits.next().is_none(), "multiple cache entries for {step}");
        found.clone()
    }

    #[tokio::test]
    async fn different_upstream_output_misses_leaf_cache() {
        // up -> down; `down` reads `up`. Two SEPARATE runs (fresh caches) with the
        // SAME def (`up`'s `agent_type` held CONSTANT — confounding it with the
        // varied marker would fold the marker into `up`'s OWN `step_def_hash`,
        // making `up`'s basename change too and masking whether `down` actually
        // resolved its upstream input). ONLY the runtime output `up` emits varies.
        // `up`'s input-free basename must therefore stay IDENTICAL across runs
        // (proves the def, not the marker, drives it); `down`'s basename must
        // DIFFER (its resolved upstream input changed) — the precise unconfounded
        // claim: if the engine ever failed to fold resolved upstream input into
        // `down`'s `input_hash` (i.e. `down` ignored its upstream), `down`'s
        // basename would stay constant too and this assertion would catch it.
        let def = || WorkflowDefinition {
            id: "wf-up".into(),
            name: "up".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
            graph: Graph {
                nodes: vec![
                    agent("up", "enrichment", Inputs::new()),
                    agent(
                        "down",
                        "enrichment",
                        Inputs::from([("u".to_string(), sel("up"))]),
                    ),
                ],
                edges: vec![Edge {
                    from: "up".into(),
                    to: "down".into(),
                }],
            },
        };
        let run_once = |marker: Value| async move {
            let tmp = TmpDir::new();
            let cache = StepCache::new(tmp.0.clone());
            let spawner = ShSpawner::new(move |req| {
                if req.step_key == "up" {
                    Beh::Echo {
                        output: marker.clone(),
                    }
                } else {
                    Beh::Echo {
                        output: json!({ "step": req.step_key }),
                    }
                }
            });
            let engine = Engine::new(spawner, cache, emitter().await, 4, RetryPolicy::none());
            engine
                .run(spec("run-up", def(), 1), CancelToken::new())
                .await
                .expect("run");
            cache_basenames(&tmp.0)
        };
        let a = run_once(json!({ "n": 1 })).await;
        let b = run_once(json!({ "n": 2 })).await;
        assert_eq!(
            basename_for(&a, "up"),
            basename_for(&b, "up"),
            "up's own (input-free) cache basename must be identical across runs"
        );
        assert_ne!(
            basename_for(&a, "down"),
            basename_for(&b, "down"),
            "changed upstream output must yield a different down-step cache basename"
        );
    }

    // ---------------------------------------------------------------------------
    // AC7: three steps in flight at once complete in the order the test releases
    // them (proves the golden's determinism does not merely mask a race).
    // ---------------------------------------------------------------------------

    /// Bound on every wait of the AC7 driver, so a broken run fails instead of
    /// hanging.
    const AC7_WAIT: Duration = Duration::from_secs(20);

    /// Wait until every `started.<step>` marker exists in `dir`.
    async fn await_started(dir: &Path, steps: &[&str]) {
        let deadline = std::time::Instant::now() + AC7_WAIT;
        while !steps
            .iter()
            .all(|s| dir.join(format!("started.{s}")).exists())
        {
            assert!(
                std::time::Instant::now() < deadline,
                "not every child of {steps:?} started within {AC7_WAIT:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The step key of the next live `step_completed`; a `step_failed` panics.
    async fn next_completed(
        live: &mut tokio::sync::broadcast::Receiver<hylla_workflow::Event>,
    ) -> String {
        loop {
            let event = tokio::time::timeout(AC7_WAIT, live.recv())
                .await
                .expect("a step completes within the bound")
                .expect("live event stream");
            assert_ne!(
                event.name,
                EventName::StepFailed,
                "step failed: {:?} {}",
                event.step_key,
                event.payload
            );
            if event.name == EventName::StepCompleted {
                return event.step_key.expect("step_completed names its step");
            }
        }
    }

    #[tokio::test]
    async fn concurrent_completion_order_stable() {
        // Three INDEPENDENT agents, all ready at once, concurrency 3. Each child
        // blocks until the test releases it, so the test, never the clock, decides
        // which step ends first. Each round releases in a different order.
        let def = WorkflowDefinition {
            id: "wf-conc".into(),
            name: "conc".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
            graph: Graph {
                nodes: vec![
                    agent("a0", "enrichment", Inputs::new()),
                    agent("a1", "enrichment", Inputs::new()),
                    agent("a2", "enrichment", Inputs::new()),
                ],
                edges: vec![],
            },
        };
        let rounds: [[&str; 3]; 3] = [["a0", "a1", "a2"], ["a2", "a1", "a0"], ["a1", "a2", "a0"]];
        for release_order in rounds {
            let tmp = TmpDir::new();
            let gate = tmp.0.join("gate");
            std::fs::create_dir_all(&gate).expect("gate dir");
            let cache = StepCache::new(tmp.0.join("cache"));
            let gate_dir = gate.clone();
            let spawner = ShSpawner::new(move |req| Beh::Gated {
                output: json!({ "step": req.step_key }),
                dir: gate_dir.clone(),
            });
            let emitter = emitter().await;
            let mut live = emitter.subscribe();
            let engine = Engine::new(spawner, cache, emitter.clone(), 3, RetryPolicy::none());
            let run = engine.run(spec("run-conc", def.clone(), 1), CancelToken::new());
            let drive = async {
                // All three children run and none is released yet: three steps are
                // in flight at the same time.
                await_started(&gate, &["a0", "a1", "a2"]).await;
                for step in release_order {
                    std::fs::write(gate.join(format!("release.{step}")), b"").expect("release");
                    // The next step is released only after this one's completion
                    // is emitted, so the completion order is the release order.
                    assert_eq!(
                        next_completed(&mut live).await,
                        step,
                        "live completion order"
                    );
                }
            };
            let (report, ()) = tokio::join!(run, drive);
            assert_eq!(report.expect("run").status, RunStatus::Completed);
            let order: Vec<String> = drain_events(&emitter, "run-conc")
                .await
                .into_iter()
                .filter(|e| e.name == EventName::StepCompleted)
                .filter_map(|e| e.step_key)
                .collect();
            assert_eq!(order, release_order, "logged completion order");
        }
    }

    // ---------------------------------------------------------------------------
    // AC5: resume after a REAL SIGKILL preserves completed cache-file BYTES and
    // respawns ZERO already-durable steps (extends the engine's SIGKILL fixture with
    // a byte-level equality proof over the public API).
    // ---------------------------------------------------------------------------

    /// A 4-chain `s0 -> s1 -> s2 -> s3`, each reading its predecessor.
    fn crash_chain() -> WorkflowDefinition {
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        for i in 0..4 {
            let inputs = if i == 0 {
                Inputs::new()
            } else {
                Inputs::from([("prev".to_string(), sel(&format!("s{}", i - 1)))])
            };
            nodes.push(agent(&format!("s{i}"), "enrichment", inputs));
            if i > 0 {
                edges.push(Edge {
                    from: format!("s{}", i - 1),
                    to: format!("s{i}"),
                });
            }
        }
        WorkflowDefinition {
            id: "wf-crash".into(),
            name: "crash".into(),
            schema_version: DEFINITION_SCHEMA_VERSION,
            subscriptions: Vec::new(),
            hook_kinds: Vec::new(),
            board: None,
            graph: Graph { nodes, edges },
        }
    }

    fn count_json(base: &Path) -> usize {
        cache_basenames(base).len()
    }

    #[tokio::test]
    async fn sigkill_resume_preserves_cache_bytes() {
        // CHILD role (re-exec'd with the marker env): run the crash chain over the
        // SHARED cache; s0,s1 fsync then s2 PARKS → the parent SIGKILLs us.
        if std::env::var("HYLLA_WF_E2E_CRASH_CHILD").is_ok() {
            // Orphan self-reap: if the parent never kills us, hard-exit so no detached
            // process holds an inherited pipe (the nextest-can't-reap hang mode).
            std::thread::spawn(|| {
                std::thread::sleep(Duration::from_secs(60));
                std::process::exit(70);
            });
            let base = PathBuf::from(std::env::var("HYLLA_WF_E2E_CRASH_CACHE").expect("cache env"));
            let run_id = std::env::var("HYLLA_WF_E2E_CRASH_RUNID").expect("runid env");
            let cache = StepCache::new(base);
            // Per-INVOCATION nonce = this OS process's pid: makes the s0/s1 output
            // bytes non-deterministic ACROSS a respawn (a respawn of s0/s1 can only
            // happen in the PARENT'S post-resume process, a different pid), so the
            // byte-compare below is independently load-bearing rather than
            // tautological over deterministic output (scoped to this test's own
            // DAG only — the shared `golden_spawner` stays nonce-free).
            let pid = std::process::id();
            let spawner = ShSpawner::new(move |req| {
                if req.step_key == "s2" {
                    Beh::Park
                } else {
                    Beh::Echo {
                        output: json!({ "step": req.step_key, "nonce": pid }),
                    }
                }
            });
            let engine = Engine::new(spawner, cache, emitter().await, 4, RetryPolicy::none());
            let _ = engine
                .run(spec(&run_id, crash_chain(), 1), CancelToken::new())
                .await;
            return;
        }

        // PARENT role.
        let tmp = TmpDir::new();
        let base = tmp.0.clone();
        let run_id = "run-e2e-crash";
        let exe = std::env::current_exe().expect("current_exe");
        let mut child = std::process::Command::new(exe)
            .env("HYLLA_WF_E2E_CRASH_CHILD", "1")
            .env("HYLLA_WF_E2E_CRASH_CACHE", &base)
            .env("HYLLA_WF_E2E_CRASH_RUNID", run_id)
            .args([
                "--exact",
                "real_program::sigkill_resume_preserves_cache_bytes",
                "--nocapture",
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn child test process");

        // Wait until s0 AND s1 are durably fsync'd (2 cache files), then SIGKILL the
        // child (parked in s2). Bounded poll — never hangs CI.
        let start = std::time::Instant::now();
        loop {
            if count_json(&base) >= 2 {
                break;
            }
            if start.elapsed() > Duration::from_secs(30) {
                let _ = child.kill();
                panic!("child never durably cached s0,s1 within 30s");
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        // Snapshot the pre-kill completed cache-file BYTES (s0,s1).
        let pre_kill = cache_bytes(&base);
        assert_eq!(pre_kill.len(), 2, "exactly s0,s1 durably cached pre-kill");
        child.kill().expect("SIGKILL child");
        let status = child.wait().expect("reap child");
        assert!(!status.success(), "child was killed, not a clean exit");

        // FRESH engine, SAME cache dir (= a new process post-crash). Resume must HIT
        // s0,s1 (zero respawn) and run EXACTLY s2,s3.
        let cache = StepCache::new(base.clone());
        let spawner = ShSpawner::new(|req| Beh::Echo {
            output: json!({ "step": req.step_key }),
        });
        let spawns = spawner.spawns.clone();
        let received = spawner.received.clone();
        let engine = Engine::new(spawner, cache, emitter().await, 4, RetryPolicy::none());
        let r = engine
            .run(spec(run_id, crash_chain(), 1), CancelToken::new())
            .await
            .expect("resume");
        assert_eq!(r.status, RunStatus::Completed);

        // Zero respawns of the durable steps: exactly s2,s3 spawned on resume.
        assert_eq!(
            spawns.load(Ordering::SeqCst),
            2,
            "only s2,s3 re-run after the SIGKILL"
        );
        assert_eq!(
            *received.lock().unwrap(),
            vec!["s2".to_string(), "s3".to_string()]
        );

        // BYTE-LEVEL zero-respawn proof: every pre-kill cache file is byte-identical
        // after resume — the durable results were REUSED, never rewritten. This is
        // independently load-bearing (not tautological over deterministic output):
        // the cached bytes carry the CHILD process's pid nonce, so had s0/s1 been
        // respawned here (a different, PARENT, process) the bytes would differ.
        let post = cache_bytes(&base);
        for (name, bytes) in &pre_kill {
            assert_eq!(
                post.get(name),
                Some(bytes),
                "pre-kill cache file {name} was rewritten on resume (respawn)"
            );
        }
        assert_eq!(post.len(), 4, "resume completed the full chain (s0..s3)");
    }
}
