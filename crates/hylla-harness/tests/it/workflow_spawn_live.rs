//! W9-E acceptance — the production [`WorkflowAgentSpawner`] end-to-end, NO fakes.
//!
//! Every path here uses a REAL `sh -c` PROFILE-PREFIX wrapper (so `sh` emits valid
//! claude stream-json through the REAL [`ClaudeAdapter`] + REAL [`SpawnEngine`] +
//! REAL [`ClaudeJsonParser`]), a REAL on-disk `audit.db`, a REAL lagom authority
//! mint (compile→persist→verify), a REAL transcript, and REAL `RunDir` GC. There
//! is NO fake adapter and NO behavioral mock (the quality bar).
//!
//! The wrapper trick: `prefix = ["sh","-c",<script>]` + `cmd = "claude"`, so the
//! adapter still builds the full claude argv but `sh` runs `<script>` and ignores
//! the trailing `$0 $1 …` (the injected `--settings/--mcp-config/…` flags + the
//! prompt) — the script emits a fixed, valid claude transcript to stdout.

use std::collections::{BTreeMap, HashMap};

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::json;
use std::time::{Duration, Instant};

use hylla_harness::{
    AgentRoute, ApiConfig, AuthMode, ChildFate, ConfigSeed, HarnessKind, OutputMode,
    PreparedAgentRun, SpawnCredentials, SpawnEngine, WorkflowAgentSpawner,
};
use hylla_harness::{Policy, ToolDef, UpstreamCommand};
use hylla_workflow::{
    AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken, SpawnAuthority,
};

use hylla_audit::AuditDb;

// --- fixtures --------------------------------------------------------------

/// Single-quote a string for a `sh` argument (embedded `'` → `'\''`).
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// A `sh` script that `printf`s each line verbatim to stdout (one NDJSON event
/// per line), optionally trailing a long `sleep <dur>` so the run hangs.
fn emit_script(lines: &[&str], hang_secs: Option<u32>) -> String {
    let mut parts: Vec<String> = lines
        .iter()
        .map(|l| format!("printf '%s\\n' {}", sh_quote(l)))
        .collect();
    if let Some(secs) = hang_secs {
        parts.push(format!("sleep {secs}"));
    }
    parts.join("; ")
}

/// Like [`emit_script`] but FIRST writes the full received argv (`"$*"`, which
/// includes the composed prompt positional) to `capture` so a test can assert
/// exactly what the child process received (FINDING 1 delivery proof).
fn capture_and_emit_script(capture: &Utf8Path, lines: &[&str]) -> String {
    let mut parts = vec![format!(
        "printf '%s' \"$*\" > {}",
        sh_quote(capture.as_str())
    )];
    parts.extend(
        lines
            .iter()
            .map(|l| format!("printf '%s\\n' {}", sh_quote(l))),
    );
    parts.join("; ")
}

/// Like [`emit_script`] but FIRST copies the run's GENERATED claude MCP config to
/// `capture` so a test can assert the exact
/// `lagom-gate refire --record <mint.json> --sha256 <digest> -- <upstream>` argv the
/// child was actually handed. The script's cwd is the seeded `workspace/`, so the
/// adapter's generated config is the sibling `../claude/mcp.json`
/// (`adapters/claude.rs` writes `<run>/claude/mcp.json`) — copied BEFORE the run
/// ends because the rundir is GC'd after promotion.
fn capture_mcp_config_and_emit(capture: &Utf8Path, lines: &[&str]) -> String {
    let mut parts = vec![format!(
        "cat ../claude/mcp.json > {}",
        sh_quote(capture.as_str())
    )];
    parts.extend(
        lines
            .iter()
            .map(|l| format!("printf '%s\\n' {}", sh_quote(l))),
    );
    parts.join("; ")
}

/// Emit a valid transcript, then `chmod 000` the run's transcript file (at
/// `../transcript.ndjson` relative to the seeded `workspace/` cwd). The engine's
/// already-open write fd is unaffected, but the spawner's later post-terminal read is
/// refused EACCES. This drives the retain-on-infra-error leg every time; the child exits
/// naturally so the engine returns `Ok` first.
fn emit_then_seal_transcript(lines: &[&str]) -> String {
    let mut parts: Vec<String> = lines
        .iter()
        .map(|l| format!("printf '%s\\n' {}", sh_quote(l)))
        .collect();
    parts.push("chmod 000 ../transcript.ndjson".to_string());
    parts.join("; ")
}

/// A claude `--bare -p --output-format stream-json` PROFILE whose `prefix` wraps
/// the whole invocation in `sh -c <script>` (auth `None`, no credentials needed).
fn claude_wrapper_profile(script: &str, timeout_ms: u64) -> hylla_harness::HarnessProfile {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
    hylla_harness::HarnessProfile {
        prefix: vec!["sh".to_string(), "-c".to_string(), script.to_string()],
        cmd: "claude".to_string(),
        headless_cmd: vec![
            "--bare".to_string(),
            "-p".to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--verbose".to_string(),
        ],
        args: vec![],
        env,
        cwd: None,
        config_seed: ConfigSeed {
            // Overridden at spawn (config_dir forced under the rundir; mcp_seed
            // replaced by the minted gate seed) — placeholder values here.
            config_dir: Utf8PathBuf::from("/placeholder"),
            mcp_seed: json!({ "mcpServers": {} }),
        },
        output_mode: OutputMode::ClaudeJson,
        timeout_ms,
        api: ApiConfig {
            auth_mode: AuthMode::None,
            key_env_var: String::new(),
            base_url: None,
        },
    }
}

/// Sealed researcher base keeping one authority read tool (`hylla_search`).
fn authority_base() -> Policy {
    serde_json::from_value(json!({
        "default_presence": "drop",
        "tools": { "hylla_search": { "presence": "keep" } }
    }))
    .unwrap()
}

/// Live `tools/list`: `hylla_search` (full authority triple) + a non-authority
/// `hylla_graph_stats`.
fn authority_upstream() -> Vec<ToolDef> {
    vec![
        ToolDef::new(
            "hylla_search",
            Some("Bounded search.".into()),
            json!({
                "type": "object",
                "properties": {
                    "query": {"type": "string"},
                    "artifact_id": {"type": "string"},
                    "branch": {"type": "string"},
                    "version_pin": {"type": "string"},
                    "version_range": {"type": "string"}
                },
                "required": ["query", "artifact_id", "branch", "version_pin"]
            }),
        ),
        ToolDef::new(
            "hylla_graph_stats",
            None,
            json!({ "type": "object", "properties": {} }),
        ),
    ]
}

/// Sealed gdd-editor-shaped base keeping ONE pair-shaped write tool.
fn gdd_base() -> Policy {
    serde_json::from_value(json!({
        "default_presence": "drop",
        "tools": { "hylla_graph_edit": { "presence": "keep" } }
    }))
    .unwrap()
}

/// The REAL `hylla_graph_edit` wire shape (WgS): `artifact_id`+`branch` top-level,
/// NO `version_pin`, with the `#[serde(flatten)] leg` enum as a sibling root
/// `oneOf` — captured from the rmcp-2.1 schema pipeline over the `gdd.rs`
/// declarations. SUPPORTING mirror; the live-surface proof is G12b's generated
/// profile.
fn pair_pin_tools() -> Vec<ToolDef> {
    vec![ToolDef::new(
        "hylla_graph_edit",
        Some("Region-anchored edit.".into()),
        json!({
            "type": "object",
            "properties": {
                "artifact_id": {"type": "string"},
                "branch": {"type": "string"}
            },
            "required": ["artifact_id", "branch"],
            "oneOf": [
                {
                    "type": "object",
                    "properties": {
                        "leg": {"const": "edit_region", "type": "string"},
                        "node_id": {"type": "string"},
                        "new_text": {"type": "string"}
                    },
                    "required": ["leg", "node_id", "new_text"]
                }
            ]
        }),
    )]
}

fn upstream_cmd() -> UpstreamCommand {
    UpstreamCommand {
        command: "hylla".into(),
        args: vec!["serve".into()],
        env: vec![],
    }
}

/// A floor vouching exactly what `profile` declares.
///
/// This probe substitutes `sh -c <script>` for a real `claude`, so the script text IS argv and the
/// gate must be told about it — which is the `prefix` surface the gate exists to cover. Deriving
/// the set keeps this file about the SPAWN path; the gate's own cases live in the adapter.
fn vouching_all_of(profile: &hylla_harness::HarnessProfile) -> hylla_harness::BuiltinDenySet {
    let mut argv_allow = profile.prefix.clone();
    argv_allow.push(profile.cmd.clone());
    argv_allow.extend(profile.headless_cmd.iter().cloned());
    argv_allow.extend(profile.args.iter().cloned());
    hylla_harness::DenySetDocument {
        deny: Vec::new(),
        allow: Vec::new(),
        args: Vec::new(),
        settings: serde_json::Map::new(),
        argv_allow,
        config_allow: Vec::new(),
    }
    .into()
}

fn route(profile: hylla_harness::HarnessProfile, base_policy: Policy) -> AgentRoute {
    let deny_tools = vouching_all_of(&profile);
    AgentRoute {
        kind: HarnessKind::Claude,
        profile,
        task_text: "do the task".into(),
        model: "opus".into(),
        agent_id: "agent-a".into(),
        base_policy,
        // NO DENY LIST: this probe drives a live binary and asserts the SPAWN path, not the deny
        // set. What a declared set stamps is locked in
        // `hylla-runtime/tests/it/declared_deny_set_reaches_the_spawn.rs`.
        //
        // The vouch set is NOT optional, though: an empty one refuses the program itself.
        deny_tools,
        pin_tools: authority_upstream(),
        upstream: upstream_cmd(),
        // Read-only researcher route: no GDD write identity is bound.
        bind_gdd_identity: false,
        card_id: None,
        node: None,
        effort: None,
        credentials: SpawnCredentials::None,
        // The agent protocol every production claude route seeds; the adapter refuses a run tree
        // without one.
        extra_seed_files: vec![hylla_harness::ExtraSeedFile {
            dest: hylla_agent_skill::SkillHarness::Claude.rundir_dest().into(),
            bytes: b"# protocol\n".to_vec(),
        }],
    }
}

fn req(agent_type: &str, step_key: &str) -> AgentSpawnRequest {
    AgentSpawnRequest {
        run_id: "wf-run-1".into(),
        step_key: step_key.into(),
        agent_type: agent_type.into(),
        name: None,
        target: None,
        branch: "main".into(),
        snapshot: 5,
        authority: SpawnAuthority {
            workflow_id: "wf-live".into(),
            artifact_id: "github.com/me/foo".into(),
        },
        prompt: None,
        inputs: json!({}),
        for_each: None,
    }
}

/// A `base`d spawner over a REAL on-disk `audit.db`; returns the tempdir guard,
/// the base path, the audit handle (for queries), and the spawner.
async fn harness(
    routes: HashMap<String, AgentRoute>,
    max_concurrency: usize,
) -> (
    tempfile::TempDir,
    Utf8PathBuf,
    AuditDb,
    WorkflowAgentSpawner,
) {
    harness_with_engine(routes, SpawnEngine::new(max_concurrency)).await
}

async fn harness_with_engine(
    routes: HashMap<String, AgentRoute>,
    engine: SpawnEngine,
) -> (
    tempfile::TempDir,
    Utf8PathBuf,
    AuditDb,
    WorkflowAgentSpawner,
) {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
    let audit = AuditDb::open(
        base.join("audit.db"),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");
    let spawner = WorkflowAgentSpawner::new(
        routes,
        engine,
        audit.clone(),
        base.clone(),
        BTreeMap::new(),
        hylla_harness::GateProgram::new(GATE_PROGRAM).expect("absolute"),
    );
    (tmp, base, audit, spawner)
}

/// The gate program every seeded entry names. The scripted child only reads its config, so no
/// binary need exist here.
const GATE_PROGRAM: &str = "/opt/hylla/bin/hylla";

const RENDEZVOUS_DEADLINE: Duration = Duration::from_secs(60);

async fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(
            start.elapsed() < RENDEZVOUS_DEADLINE,
            "rendezvous never reached: {what}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn pid_alive(pid: i32) -> bool {
    assert!(pid > 0, "pid must be positive");
    // SAFETY: signal zero probes existence without delivering a signal.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return true;
    }
    let err = std::io::Error::last_os_error();
    match err.raw_os_error() {
        Some(libc::ESRCH) => false,
        Some(libc::EPERM) => true,
        _ => panic!("kill({pid}, 0): {err}"),
    }
}

// A private FIFO releases only this fixture. Cleanup never signals a possibly reused PID.
struct OwnedChild {
    dir: tempfile::TempDir,
    release: std::fs::File,
    cancel: CancelToken,
}

impl OwnedChild {
    fn new() -> Self {
        use std::os::unix::fs::OpenOptionsExt;

        let dir = tempfile::tempdir().expect("child rendezvous directory");
        let fifo = dir.path().join("release");
        let path = std::ffi::CString::new(fifo.to_str().expect("utf8")).unwrap();
        // SAFETY: path is a valid NUL-terminated string; the directory is fixture-owned.
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        let release = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo)
            .expect("open release FIFO");
        Self {
            dir,
            release,
            cancel: CancelToken::new(),
        }
    }

    fn script(&self, lines: &[&str]) -> String {
        let path = |name| sh_quote(self.dir.path().join(name).to_str().expect("utf8"));
        // The descendant publishes from inside its final exec'd shell, after opening its FIFO.
        let child = format!(
            "exec 3<> {} && exec 4< {} && exec 3>&- && printf '%s' $$ > {} && mv {} {} && read -r stop <&4",
            path("release"),
            path("release"),
            path("child.tmp"),
            path("child.tmp"),
            path("child")
        );
        format!(
            "{}; sh -c {} & printf '%s' $$ > {} && mv {} {}; wait",
            emit_script(lines, None),
            sh_quote(&child),
            path("leader.tmp"),
            path("leader.tmp"),
            path("leader")
        )
    }

    fn started(&self) -> bool {
        self.dir.path().join("leader").exists() || self.dir.path().join("child").exists()
    }

    async fn ready(&self) -> [i32; 2] {
        let mut pids = [0; 2];
        for (pid, name) in pids.iter_mut().zip(["leader", "child"]) {
            let file = self.dir.path().join(name);
            wait_until("fixture PID published", || file.exists()).await;
            *pid = std::fs::read_to_string(file)
                .expect("pid file")
                .parse()
                .expect("pid");
            assert!(
                pid_alive(*pid),
                "fixture {name} must be alive before cancellation"
            );
        }
        assert!(
            pids.into_iter().all(pid_alive),
            "both fixture processes are ready"
        );
        pids
    }

    async fn gone(&self, pids: [i32; 2]) {
        for pid in pids {
            wait_until(&format!("fixture pid {pid} gone"), || !pid_alive(pid)).await;
        }
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        use std::io::Write;

        self.cancel.cancel();
        // One small nonblocking write also releases descendants when tree-kill is broken.
        if let Err(err) = self.release.write_all(b"stop\n") {
            eprintln!("fixture release failed: {err}");
        }
    }
}

const INIT_LINE: &str =
    r#"{"type":"system","subtype":"init","session_id":"s","model":"opus","mcp_servers":[]}"#;
const TOOL_T1: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"hylla_search","input":{"query":"x"}}]}}"#;
const RES_T1: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":false}]}}"#;
const TOOL_T2: &str = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t2","name":"hylla_graph_stats","input":{}}]}}"#;
const RES_T2: &str = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t2","content":"done","is_error":false}]}}"#;
// terminal success; `result` is an ESCAPED JSON object string → parse_output ⇒ JSON.
const RESULT_OK: &str =
    r#"{"type":"result","subtype":"success","is_error":false,"result":"{\"summary\":\"ok\"}"}"#;
// terminal SUCCESS carrying NO `result` text ⇒ status Success + result_text None (DF-5).
const RESULT_OK_NO_TEXT: &str = r#"{"type":"result","subtype":"success","is_error":false}"#;

// --- acceptance ------------------------------------------------------------

/// AC7/AC9/AC10: a successful run promotes BEFORE returning; audit rows are
/// queryable by workflow_id+step, the tool-call count equals the transcript's, the
/// terminal JSON text is parsed, and the rundir is GC'd only AFTER promotion.
#[tokio::test]
async fn success_promotes_then_returns_parsed_output_and_gcs_rundir() {
    let script = emit_script(
        &[INIT_LINE, TOOL_T1, RES_T1, TOOL_T2, RES_T2, RESULT_OK],
        None,
    );
    let mut routes = HashMap::new();
    routes.insert(
        "enrichment".to_string(),
        route(claude_wrapper_profile(&script, 30_000), authority_base()),
    );
    let (_tmp, base, audit, spawner) = harness(routes, 4).await;

    let out = spawner
        .spawn(req("enrichment", "root/step-a"), CancelToken::new())
        .await
        .expect("spawn ok");

    // Terminal JSON parsed (else the DF-5 string fallback).
    assert_eq!(out.output, json!({ "summary": "ok" }));
    let audit_id = out.audit_run_id.expect("promoted child audit id");

    // Audit rows queryable by workflow_id + step; run id == returned audit id.
    let runs = audit.runs_by_workflow("wf-live", None).await.unwrap();
    assert_eq!(runs.items.len(), 1, "exactly one promoted run");
    let run = &runs.items[0];
    assert_eq!(run.run_id, audit_id);
    assert_eq!(run.step_key.as_deref(), Some("root/step-a"));
    assert_eq!(run.outcome, "ok");
    assert_eq!(run.harness, "claude");
    assert_eq!(run.model, "opus");
    // Real transcript hash was recorded (non-empty, not the "0" placeholder).
    assert_ne!(run.transcript_xxh64, "0");
    // The row names the WORKFLOW run that spawned it, and the size of the
    // terminal answer the agent returned: what an end-of-run audit reads.
    assert_eq!(run.workflow_run_id.as_deref(), Some("wf-run-1"));
    assert_eq!(run.output_bytes, Some(r#"{"summary":"ok"}"#.len() as i64));
    assert_eq!(
        audit
            .runs_by_workflow_run("wf-run-1", None)
            .await
            .unwrap()
            .items,
        runs.items
    );

    // Tool-call count == the transcript's two tool_use events.
    let calls = audit.tool_calls(&audit_id, None).await.unwrap();
    assert_eq!(calls.items.len(), 2, "tool-call count matches transcript");
    assert_eq!(calls.items[0].tool_name, "hylla_search");
    assert_eq!(calls.items[1].tool_name, "hylla_graph_stats");

    // Rundir GC'd (promotion happened first → the audit row above proves ordering).
    let rundir = base.join("runs").join(&audit_id);
    assert!(!rundir.exists(), "rundir GC'd only after promotion");
}

/// What one floor spawn left behind: the child's generated claude settings, the
/// argv it received, the vouch list the floor carried, and the audit row's value.
struct FloorSpawn {
    settings: serde_json::Value,
    argv: Vec<String>,
    argv_allow: Vec<String>,
    recorded: Option<String>,
}

/// Spawns the probe route with a floor declaring `deny`, `allow` and `settings`
/// on top of the route's own vouch set, which the probe's `sh -c` argv needs.
async fn spawn_with_floor(
    deny: Vec<String>,
    allow: Vec<String>,
    settings: serde_json::Map<String, serde_json::Value>,
) -> FloorSpawn {
    let capture_dir = tempfile::tempdir().expect("capture tempdir");
    let settings_cap = capture_dir.path().join("settings.json");
    let argv_cap = capture_dir.path().join("argv");
    let script = format!(
        "cat ../claude/settings.json > {}; printf '%s\\n' \"$@\" > {}; {}",
        sh_quote(settings_cap.to_str().unwrap()),
        sh_quote(argv_cap.to_str().unwrap()),
        emit_script(&[INIT_LINE, RESULT_OK], None)
    );
    let mut r = route(claude_wrapper_profile(&script, 30_000), authority_base());
    let argv_allow = r.deny_tools.argv_allow().to_vec();
    r.deny_tools = hylla_harness::DenySetDocument {
        deny,
        allow,
        args: Vec::new(),
        settings,
        argv_allow: argv_allow.clone(),
        config_allow: Vec::new(),
    }
    .into();
    let mut routes = HashMap::new();
    routes.insert("enrichment".to_string(), r);
    let (_tmp, _base, audit, spawner) = harness(routes, 1).await;

    let out = spawner
        .spawn(req("enrichment", "root/deny"), CancelToken::new())
        .await
        .expect("spawn ok");
    let audit_id = out.audit_run_id.expect("promoted child audit id");
    let row = audit.run(&audit_id).await.unwrap().expect("promoted");

    FloorSpawn {
        settings: serde_json::from_str(
            &std::fs::read_to_string(&settings_cap).expect("captured settings"),
        )
        .expect("settings json"),
        argv: std::fs::read_to_string(&argv_cap)
            .expect("captured argv")
            .lines()
            .map(str::to_owned)
            .collect(),
        argv_allow,
        recorded: row.applied_deny_json,
    }
}

fn recorded_floor(spawn: &FloorSpawn) -> serde_json::Value {
    let recorded = spawn
        .recorded
        .as_deref()
        .expect("a spawn that applied a floor records it");
    serde_json::from_str(recorded).expect("recorded json")
}

/// The audit row records the WHOLE floor the harness was handed, and its deny
/// list equals the one read back from the child's own generated settings.
#[tokio::test]
async fn audit_row_records_the_floor_the_harness_applied() {
    let declared = vec!["Bash".to_string(), "Edit".to_string()];
    let spawn = spawn_with_floor(declared.clone(), Vec::new(), serde_json::Map::new()).await;

    assert_eq!(
        spawn.settings["permissions"]["deny"],
        json!(declared),
        "precondition: the harness got the set"
    );
    assert_eq!(
        recorded_floor(&spawn),
        json!({
            "deny": declared,
            "allow": [],
            "args": [],
            "settings": {},
            "argv_allow": spawn.argv_allow,
            "config_allow": [],
        }),
        "audit row must be the whole floor the harness applied"
    );
}

/// An allowlist-mode floor records its allow list and its settings: under a
/// refuse-unless-allowed mode that list IS the floor, and a deny-only record
/// would call the spawn a full-shell one.
#[tokio::test]
async fn audit_row_records_an_allowlist_floor_with_its_allow_list() {
    let allow = vec!["mcp__hylla__*".to_string()];
    let mut settings = serde_json::Map::new();
    settings.insert(
        "permissions".to_string(),
        json!({ "defaultMode": "dontAsk" }),
    );
    let spawn = spawn_with_floor(Vec::new(), allow.clone(), settings).await;

    let at = spawn
        .argv
        .iter()
        .position(|a| a == "--allowed-tools")
        .expect("precondition: the harness got the allow list on argv");
    assert_eq!(spawn.argv[at + 1], allow[0]);
    assert_eq!(
        spawn.settings["permissions"]["defaultMode"],
        json!("dontAsk"),
        "precondition: the harness got the declared settings"
    );

    let recorded = recorded_floor(&spawn);
    assert_eq!(recorded["allow"], json!(allow));
    assert_eq!(
        recorded["settings"],
        json!({ "permissions": { "defaultMode": "dontAsk" } })
    );
    assert_eq!(recorded["deny"], json!([]));
}

/// An EMPTY deny list is recorded as an empty list inside the floor, never as
/// `None` — the audit model keeps those two facts distinct.
#[tokio::test]
async fn audit_row_records_an_empty_deny_set_as_empty_not_absent() {
    let spawn = spawn_with_floor(Vec::new(), Vec::new(), serde_json::Map::new()).await;

    assert_eq!(
        spawn.settings["permissions"]["deny"],
        json!([]),
        "precondition: the harness got an empty set"
    );
    assert_eq!(recorded_floor(&spawn)["deny"], json!([]));
}

/// AC6/AC7/AC9/AC10: an IN-FLIGHT cancel tree-kills the running process, still
/// promotes the (cancelled) terminal outcome, returns `FailedAudited`, GCs the
/// rundir, and leaves ZERO surviving process tree.
#[tokio::test]
async fn inflight_cancel_treekills_promotes_and_returns_failed_audited() {
    let child = OwnedChild::new();
    let script = child.script(&[INIT_LINE, TOOL_T1]);
    let mut routes = HashMap::new();
    routes.insert(
        "hang".to_string(),
        route(claude_wrapper_profile(&script, 60_000), authority_base()),
    );
    let (_tmp, base, audit, spawner) = harness(routes, 4).await;

    assert!(!child.started());
    let cancel = child.cancel.clone();
    let sp = spawner.clone();
    let c = cancel.clone();
    let handle = tokio::spawn(async move { sp.spawn(req("hang", "root/hang"), c).await });
    let pids = child.ready().await;
    cancel.cancel();

    let res = tokio::time::timeout(RENDEZVOUS_DEADLINE, handle)
        .await
        .expect("cancelled run returns")
        .expect("join");
    let audit_id = match res {
        Err(AgentSpawnError::FailedAudited { audit_run_id, .. }) => audit_run_id,
        other => panic!("expected FailedAudited, got {other:?}"),
    };

    let run = audit.run(&audit_id).await.unwrap().expect("promoted");
    assert_eq!(run.outcome, "cancelled");
    assert!(
        !base.join("runs").join(&audit_id).exists(),
        "cancelled run's rundir GC'd after promotion"
    );
    child.gone(pids).await;
}

/// A card-pinned agent's server keys its audit run to the agent. The tree-kill takes that server
/// down before it can close the run, so the spawner closes it as killed, its unanswered call
/// ending as an orphan. Another agent's open run is left alone.
#[tokio::test]
async fn a_tree_killed_agents_server_run_is_closed_as_killed() {
    let child = OwnedChild::new();
    let script = child.script(&[INIT_LINE, TOOL_T1]);
    let mut pinned = route(claude_wrapper_profile(&script, 60_000), authority_base());
    pinned.card_id = Some("card-k".to_owned());
    let mut routes = HashMap::new();
    routes.insert("hang".to_string(), pinned);
    let (_tmp, _base, audit, spawner) = harness(routes, 4).await;

    // What the agent's server wrote before the kill: its open run and a call it never answered.
    for (run_id, agent_id) in [("agent-serve", "agent-a"), ("other-serve", "agent-b")] {
        open_serve_run(&audit, run_id, agent_id).await;
    }
    audit
        .start_live_tool_call(
            "agent-serve",
            &hylla_audit::LiveToolCallStart {
                ts_ms: 2,
                tool_name: "hylla_search".to_owned(),
                args_json: "{}".to_owned(),
            },
        )
        .await
        .expect("an unanswered call");

    let cancel = child.cancel.clone();
    let sp = spawner.clone();
    let c = cancel.clone();
    let handle = tokio::spawn(async move { sp.spawn(req("hang", "root/hang"), c).await });
    let pids = child.ready().await;
    cancel.cancel();
    let audit_id = match tokio::time::timeout(RENDEZVOUS_DEADLINE, handle)
        .await
        .expect("cancelled run returns")
        .expect("join")
    {
        Err(AgentSpawnError::FailedAudited { audit_run_id, .. }) => audit_run_id,
        other => panic!("expected FailedAudited, got {other:?}"),
    };
    let run = audit.run(&audit_id).await.unwrap().expect("promoted");
    assert_eq!(run.outcome, "cancelled");

    let closed = audit.run("agent-serve").await.unwrap().expect("row");
    assert_eq!(closed.outcome, "killed", "{closed:?}");
    assert!(closed.ended_ms.is_some());
    let calls = audit
        .tool_call_lifecycles("agent-serve", None)
        .await
        .unwrap();
    assert_eq!(
        calls.items[0].lifecycle,
        hylla_audit::ToolCallLifecycle::Finished
    );
    let other = audit.run("other-serve").await.unwrap().expect("row");
    assert_eq!(other.outcome, "running", "{other:?}");
    child.gone(pids).await;
}

/// AC6/AC7: a run cancelled WHILE QUEUED on the concurrency permit never starts a
/// process, yet its (empty) terminal cancelled outcome is still promoted (zero
/// tool calls) and returned as `FailedAudited`.
#[tokio::test]
async fn queued_cancel_never_starts_process_but_still_promotes() {
    let blocker_child = OwnedChild::new();
    let queued_child = OwnedChild::new();
    let blocker_script = blocker_child.script(&[INIT_LINE]);
    let queued_script = queued_child.script(&[INIT_LINE]);
    let mut routes = HashMap::new();
    routes.insert(
        "blocker".to_string(),
        route(
            claude_wrapper_profile(&blocker_script, 60_000),
            authority_base(),
        ),
    );
    routes.insert(
        "queued".to_string(),
        route(
            claude_wrapper_profile(&queued_script, 60_000),
            authority_base(),
        ),
    );
    // ONE permit ⇒ the blocker holds it while the queued run waits.
    let engine = SpawnEngine::new(1);
    let (_tmp, _base, audit, spawner) = harness_with_engine(routes, engine.clone()).await;

    let blocker_cancel = blocker_child.cancel.clone();
    let (sp0, c0) = (spawner.clone(), blocker_cancel.clone());
    let blocker = tokio::spawn(async move { sp0.spawn(req("blocker", "root/b"), c0).await });
    let blocker_pids = blocker_child.ready().await;

    let queued_cancel = queued_child.cancel.clone();
    let (sp1, c1) = (spawner.clone(), queued_cancel.clone());
    let queued = tokio::spawn(async move { sp1.spawn(req("queued", "root/q"), c1).await });
    wait_until("second run queued", || engine.queued() == 1).await;
    assert!(
        blocker_pids.into_iter().all(pid_alive),
        "blocker holds permit"
    );
    assert!(!queued_child.started(), "queued run must not start");
    queued_cancel.cancel();

    let res = tokio::time::timeout(RENDEZVOUS_DEADLINE, queued)
        .await
        .expect("queued cancellation returns while blocker holds permit")
        .expect("join queued");
    assert!(
        blocker_pids.into_iter().all(pid_alive),
        "blocker still holds permit"
    );
    let audit_id = match res {
        Err(AgentSpawnError::FailedAudited { audit_run_id, .. }) => audit_run_id,
        other => panic!("expected FailedAudited for queued cancel, got {other:?}"),
    };
    let run = audit.run(&audit_id).await.unwrap().expect("promoted");
    assert_eq!(run.outcome, "cancelled");
    // Cancelled-while-queued ⇒ empty transcript ⇒ zero tool calls promoted.
    let calls = audit.tool_calls(&audit_id, None).await.unwrap();
    assert_eq!(
        calls.items.len(),
        0,
        "queued cancel promotes zero tool calls"
    );
    assert!(
        !queued_child.started(),
        "queued cancelled run never started"
    );
    assert_eq!(engine.queued(), 0);

    blocker_cancel.cancel();
    let blocker_audit_id = match tokio::time::timeout(RENDEZVOUS_DEADLINE, blocker)
        .await
        .expect("blocker cancellation returns")
        .expect("join blocker")
    {
        Err(AgentSpawnError::FailedAudited { audit_run_id, .. }) => audit_run_id,
        other => panic!("expected FailedAudited for blocker cancel, got {other:?}"),
    };
    let run = audit
        .run(&blocker_audit_id)
        .await
        .unwrap()
        .expect("promoted");
    assert_eq!(run.outcome, "cancelled");
    blocker_child.gone(blocker_pids).await;
    assert!(
        !queued_child.started(),
        "releasing the permit must not start cancelled work"
    );
}

/// AC3: a WIDENING authority mint is refused fail-loud BEFORE any process — the
/// base pins `version_pin` to a DIFFERENT snapshot than the scope, so the
/// compiler's re-pin is a typed widening; nothing is promoted.
#[tokio::test]
async fn widening_authority_mint_is_refused_before_process() {
    // Base already pins version_pin=snapshot:1; the scope snapshot is 5, so the
    // compiled overlay's re-pin widens → GateError::Widen.
    let base_pinned: Policy = serde_json::from_value(json!({
        "default_presence": "drop",
        "tools": {
            "hylla_search": {
                "presence": "keep",
                "args": { "version_pin": { "pin": "snapshot:1" } }
            }
        }
    }))
    .unwrap();
    let script = emit_script(&[INIT_LINE, RESULT_OK], None);
    let mut routes = HashMap::new();
    routes.insert(
        "widen".to_string(),
        route(claude_wrapper_profile(&script, 30_000), base_pinned),
    );
    let (_tmp, _base, audit, spawner) = harness(routes, 4).await;

    let res = spawner
        .spawn(req("widen", "root/w"), CancelToken::new())
        .await;
    match res {
        Err(AgentSpawnError::Spawn(msg)) => {
            assert!(
                msg.contains("widen"),
                "expected a widening refusal, got: {msg}"
            );
        }
        other => panic!("expected a pre-process Spawn refusal, got {other:?}"),
    }
    // Nothing promoted — the refusal is pre-process.
    assert!(
        audit
            .runs_by_workflow("wf-live", None)
            .await
            .unwrap()
            .items
            .is_empty(),
        "a refused mint promotes nothing"
    );
}

/// AC2: an unknown `agent_type` is a typed refusal BEFORE any dir/process —
/// nothing promoted. A missing authority has no test because it has no
/// representation: `AgentSpawnRequest.authority` is non-optional.
#[tokio::test]
async fn unknown_route_refuses_pre_process() {
    let script = emit_script(&[INIT_LINE, RESULT_OK], None);
    let mut routes = HashMap::new();
    routes.insert(
        "known".to_string(),
        route(claude_wrapper_profile(&script, 30_000), authority_base()),
    );
    let (_tmp, _base, audit, spawner) = harness(routes, 4).await;

    // Unknown agent_type.
    let res = spawner
        .spawn(req("nope", "root/x"), CancelToken::new())
        .await;
    assert!(
        matches!(res, Err(AgentSpawnError::Spawn(ref m)) if m.contains("no route")),
        "unknown route must be a typed pre-process refusal, got {res:?}"
    );

    // The refusal promoted nothing.
    assert!(
        audit
            .runs_by_workflow("wf-live", None)
            .await
            .unwrap()
            .items
            .is_empty()
    );
}

/// AC8: startup recovery re-drives owed promotions and surfaces every error (here:
/// a clean base with nothing owed ⇒ an empty, error-free report).
#[tokio::test]
async fn recover_on_clean_base_is_empty_and_error_free() {
    let (_tmp, _base, _audit, spawner) = harness(HashMap::new(), 4).await;
    let report = spawner.recover().await.expect("recover sweep");
    assert!(report.recovered.is_empty(), "nothing owed on a clean base");
    assert!(report.errors.is_empty(), "no per-run recovery errors");
}

/// FINDING 1 (a)+(b): a spawn with non-empty `inputs` DELIVERS the untrusted upstream
/// candidates to the child process, once, wrapped in the ⟪HYLLA_DATA⟫ fence with the
/// trusted task_text OUTSIDE (before) it — proven by capturing the child's argv.
#[tokio::test]
async fn inputs_are_delivered_to_child_fenced_task_text_outside() {
    let cap_tmp = tempfile::tempdir().expect("cap tempdir");
    let capture = Utf8PathBuf::from_path_buf(cap_tmp.path().join("prompt.txt")).expect("utf8");
    let script = capture_and_emit_script(&capture, &[INIT_LINE, RESULT_OK]);
    let mut routes = HashMap::new();
    routes.insert(
        "enrichment".to_string(),
        route(claude_wrapper_profile(&script, 30_000), authority_base()),
    );
    let (_tmp, _base, _audit, spawner) = harness(routes, 4).await;

    let mut r = req("enrichment", "root/inputs");
    r.inputs = json!({ "candidate_a": "alpha", "candidate_b": "beta" });
    spawner
        .spawn(r, CancelToken::new())
        .await
        .expect("spawn ok");

    let got = tokio::fs::read_to_string(capture.as_std_path())
        .await
        .expect("child argv capture");
    // Untrusted candidates delivered (inside the fenced data block), exactly once.
    assert_eq!(
        got.matches("alpha").count(),
        1,
        "candidate delivered once: {got}"
    );
    assert!(got.contains("beta"), "second candidate delivered: {got}");
    // Trusted task_text present and precedes the injection fence (outside it).
    let task_pos = got.find("do the task").expect("task_text delivered");
    let fence_pos = got.find("⟪HYLLA_DATA⟫").expect("fence delimiter delivered");
    assert!(
        task_pos < fence_pos,
        "task_text outside/before the fence: {got}"
    );
}

/// FINDING 1 (c): a spawn with EMPTY inputs (`req()` default `{}`) delivers the
/// task_text ALONE — no fence block appears in the child's prompt.
#[tokio::test]
async fn empty_inputs_deliver_task_text_with_no_fence() {
    let cap_tmp = tempfile::tempdir().expect("cap tempdir");
    let capture = Utf8PathBuf::from_path_buf(cap_tmp.path().join("prompt.txt")).expect("utf8");
    let script = capture_and_emit_script(&capture, &[INIT_LINE, RESULT_OK]);
    let mut routes = HashMap::new();
    routes.insert(
        "enrichment".to_string(),
        route(claude_wrapper_profile(&script, 30_000), authority_base()),
    );
    let (_tmp, _base, _audit, spawner) = harness(routes, 4).await;

    spawner
        .spawn(req("enrichment", "root/empty"), CancelToken::new())
        .await
        .expect("spawn ok");

    let got = tokio::fs::read_to_string(capture.as_std_path())
        .await
        .expect("child argv capture");
    assert!(got.contains("do the task"), "task_text delivered: {got}");
    assert!(
        !got.contains("⟪HYLLA_DATA⟫"),
        "empty inputs ⇒ no fence: {got}"
    );
}

/// WFAUTH-2 ACCEPTANCE: the REQUEST's authority reaches the upstream's own argv.
/// The seeded `.mcp.json` the child is handed launches
/// `<hylla> lagom-gate refire --record <mint.json> --sha256 <digest> -- hylla serve --artifact-id
/// <req> --branch <req> --version-pin snapshot:<req>`, so the wrapped `hylla serve` binds its own
/// server-side [`AuthorityBinding`] instead of serving the UNRESTRICTED surface
/// (`hylla-cli/src/cmd/serve.rs` binds unrestricted with no tuple). Proven from the
/// bytes the CHILD read, not from the in-memory seed.
#[tokio::test]
async fn seeded_mcp_config_carries_the_request_authority_argv() {
    let cap_tmp = tempfile::tempdir().expect("cap tempdir");
    let capture = Utf8PathBuf::from_path_buf(cap_tmp.path().join("mcp.json")).expect("utf8");
    let script = capture_mcp_config_and_emit(&capture, &[INIT_LINE, RESULT_OK]);
    let mut routes = HashMap::new();
    routes.insert(
        "enrichment".to_string(),
        route(claude_wrapper_profile(&script, 30_000), authority_base()),
    );
    let (_tmp, _base, _audit, spawner) = harness(routes, 4).await;

    spawner
        .spawn(req("enrichment", "root/argv"), CancelToken::new())
        .await
        .expect("spawn ok");

    let got = tokio::fs::read_to_string(capture.as_std_path())
        .await
        .expect("child-visible mcp.json capture");
    let cfg: serde_json::Value = serde_json::from_str(&got).expect("generated mcp config is json");
    let args: Vec<String> = cfg["mcpServers"]["hylla"]["args"]
        .as_array()
        .expect("lagom argv array")
        .iter()
        .map(|v| v.as_str().expect("argv string").to_string())
        .collect();

    // The record path is run-scoped; everything else is exact.
    assert_eq!(cfg["mcpServers"]["hylla"]["command"], GATE_PROGRAM, "{cfg}");
    assert_eq!(args[..3], ["lagom-gate", "refire", "--record"], "{args:?}");
    assert!(args[3].ends_with("/lagom/mint.json"), "{args:?}");
    assert_eq!(args[4], "--sha256", "{args:?}");
    assert_eq!(args[5].len(), 64, "{args:?}");
    assert_eq!(
        &args[6..],
        [
            "--",
            "hylla",
            "serve",
            "--artifact-id",
            "github.com/me/foo",
            "--branch",
            "main",
            "--version-pin",
            "snapshot:5",
        ],
        "the upstream argv must carry THIS request's authority tuple"
    );
}

/// WFAUTH-3 ACCEPTANCE: a GDD route (`bind_gdd_identity: true`) over a PAIR-shaped
/// write tool mints — before WFAUTH-3 the pair was `PartialAuthorityTool` and the
/// route was fail-closed — and the seeded config carries the FIXED per-spawn write
/// identity as a serve flag. The identity IS this run's audit id, so the pinned
/// band is traceable to one audited run, and no wire arg can vary it.
#[tokio::test]
async fn gdd_route_binds_pair_pins_and_a_fixed_session_identity() {
    let cap_tmp = tempfile::tempdir().expect("cap tempdir");
    let capture = Utf8PathBuf::from_path_buf(cap_tmp.path().join("mcp.json")).expect("utf8");
    let script = capture_mcp_config_and_emit(&capture, &[INIT_LINE, RESULT_OK]);
    let mut r = route(claude_wrapper_profile(&script, 30_000), gdd_base());
    r.pin_tools = pair_pin_tools();
    r.bind_gdd_identity = true;
    let mut routes = HashMap::new();
    routes.insert("gdd".to_string(), r);
    let (_tmp, _base, _audit, spawner) = harness(routes, 4).await;

    let out = spawner
        .spawn(req("gdd", "root/gdd"), CancelToken::new())
        .await
        .expect("a pair-shaped GDD route mints");
    let audit_id = out.audit_run_id.expect("promoted child audit id");

    let got = tokio::fs::read_to_string(capture.as_std_path())
        .await
        .expect("child-visible mcp.json capture");
    let cfg: serde_json::Value = serde_json::from_str(&got).expect("generated mcp config is json");
    let args: Vec<String> = cfg["mcpServers"]["hylla"]["args"]
        .as_array()
        .expect("lagom argv array")
        .iter()
        .map(|v| v.as_str().expect("argv string").to_string())
        .collect();
    assert_eq!(args[4], "--sha256", "{args:?}");
    assert_eq!(
        &args[6..],
        [
            "--",
            "hylla",
            "serve",
            "--artifact-id",
            "github.com/me/foo",
            "--branch",
            "main",
            "--version-pin",
            "snapshot:5",
            "--session-id",
            audit_id.as_str(),
        ],
        "the GDD upstream must bind the tuple PLUS this run's fixed write identity"
    );
}

/// FINDING 2: a post-terminal transcript READ failure RETAINS the rundir tree
/// (Drop-GC disarmed) instead of losing the audit trail, and the returned error
/// NAMES the retained path — NO DATA LOSS. Nothing is promoted (the failure precedes
/// promotion).
#[tokio::test]
async fn transcript_read_failure_retains_tree_and_names_path() {
    let script = emit_then_seal_transcript(&[INIT_LINE, RESULT_OK]);
    let mut routes = HashMap::new();
    routes.insert(
        "enrichment".to_string(),
        route(claude_wrapper_profile(&script, 30_000), authority_base()),
    );
    let (_tmp, base, audit, spawner) = harness(routes, 4).await;

    let res = spawner
        .spawn(req("enrichment", "root/seal"), CancelToken::new())
        .await;
    let msg = match res {
        Err(AgentSpawnError::Spawn(m)) => m,
        other => panic!("expected a retained-infra Spawn error, got {other:?}"),
    };
    assert!(
        msg.contains("rundir retained at"),
        "error names retention: {msg}"
    );
    let runs = base.join("runs");
    assert!(
        msg.contains(runs.as_str()),
        "error names the retained path under runs/: {msg}"
    );
    // Tree RETAINED (not Drop-GC'd): the rundir survives for recovery/inspection.
    let mut entries = tokio::fs::read_dir(runs.as_std_path())
        .await
        .expect("runs dir");
    let mut n = 0usize;
    while let Some(e) = entries.next_entry().await.expect("entry") {
        let _ = e;
        n += 1;
    }
    assert_eq!(n, 1, "the retained tree survives Drop-GC");
    // Read failed BEFORE promotion ⇒ nothing promoted.
    assert!(
        audit
            .runs_by_workflow("wf-live", None)
            .await
            .unwrap()
            .items
            .is_empty(),
        "no promotion on the retained-infra-error leg"
    );
}

/// The terminal line Claude Code prints when it cannot find its login.
const RESULT_NOT_LOGGED_IN: &str = r#"{"type":"result","subtype":"success","is_error":true,"result":"Not logged in · Please run /login"}"#;

/// A failed agent's own reason — its terminal result and its stderr — reaches audit.db AND the
/// surfaced error, although the run dir holding them is deleted after promotion.
#[tokio::test]
async fn a_failed_agent_keeps_its_own_reason_in_audit_and_the_error() {
    let script = format!(
        "{}; printf '%s\\n' hylla_stderr_reason_marker >&2; exit 1",
        emit_script(&[INIT_LINE, RESULT_NOT_LOGGED_IN], None)
    );
    let mut routes = HashMap::new();
    routes.insert(
        "enrichment".to_string(),
        route(claude_wrapper_profile(&script, 30_000), authority_base()),
    );
    let (_tmp, base, audit, spawner) = harness(routes, 4).await;

    let res = spawner
        .spawn(req("enrichment", "root/login"), CancelToken::new())
        .await;
    let (detail, audit_id) = match res {
        Err(AgentSpawnError::FailedAudited {
            detail,
            audit_run_id,
        }) => (detail, audit_run_id),
        other => panic!("expected FailedAudited, got {other:?}"),
    };
    for needle in [
        "Not logged in",
        "hylla_stderr_reason_marker",
        "exit code: 1",
    ] {
        assert!(
            detail.contains(needle),
            "surfaced error lacks {needle}: {detail}"
        );
    }
    let run = audit.run(&audit_id).await.unwrap().expect("promoted");
    let stored = run.failure_detail.expect("a failed run records its reason");
    for needle in ["Not logged in", "hylla_stderr_reason_marker"] {
        assert!(stored.contains(needle), "audit lacks {needle}: {stored}");
    }
    let mut entries = tokio::fs::read_dir(base.join("runs").as_std_path())
        .await
        .expect("runs dir");
    assert!(
        entries.next_entry().await.expect("entry").is_none(),
        "the run dir is gone, so audit.db is the only copy"
    );
}

/// A reason longer than the bound keeps its END and states how much was cut — never a silent cap.
#[tokio::test]
async fn a_long_failure_reason_keeps_its_end_and_names_the_cut() {
    let script = format!(
        "{}; head -c 10000 /dev/zero | tr '\\000' a >&2; printf '%s\\n' hylla_tail_marker >&2; exit 3",
        emit_script(&[INIT_LINE], None)
    );
    let mut routes = HashMap::new();
    routes.insert(
        "enrichment".to_string(),
        route(claude_wrapper_profile(&script, 30_000), authority_base()),
    );
    let (_tmp, _base, audit, spawner) = harness(routes, 4).await;

    let audit_id = match spawner
        .spawn(req("enrichment", "root/long"), CancelToken::new())
        .await
    {
        Err(AgentSpawnError::FailedAudited { audit_run_id, .. }) => audit_run_id,
        other => panic!("expected FailedAudited, got {other:?}"),
    };
    let stored = audit
        .run(&audit_id)
        .await
        .unwrap()
        .expect("promoted")
        .failure_detail
        .expect("reason recorded");
    assert!(stored.ends_with("hylla_tail_marker"), "{stored}");
    assert!(stored.contains("earlier bytes cut"), "{stored}");
    assert!(stored.len() < 5 * 1024, "bounded: {} bytes", stored.len());
}

/// FINDING 3: a SUCCESS disposition with MISSING terminal text is returned as a
/// failure (DF-5), and the PROMOTED audit outcome reads "missing_result" — audit
/// truth matches the returned failure, never a dishonest "ok".
#[tokio::test]
async fn success_missing_terminal_text_promotes_missing_result_not_ok() {
    let script = emit_script(&[INIT_LINE, TOOL_T1, RES_T1, RESULT_OK_NO_TEXT], None);
    let mut routes = HashMap::new();
    routes.insert(
        "enrichment".to_string(),
        route(claude_wrapper_profile(&script, 30_000), authority_base()),
    );
    let (_tmp, _base, audit, spawner) = harness(routes, 4).await;

    let res = spawner
        .spawn(req("enrichment", "root/missing"), CancelToken::new())
        .await;
    let audit_id = match res {
        Err(AgentSpawnError::FailedAudited { audit_run_id, .. }) => audit_run_id,
        other => panic!("expected FailedAudited (DF-5 missing text), got {other:?}"),
    };
    let run = audit.run(&audit_id).await.unwrap().expect("promoted");
    assert_eq!(
        run.outcome, "missing_result",
        "dishonest ok replaced by missing_result"
    );
    assert_eq!(
        run.output_bytes,
        Some(0),
        "no answer is zero bytes, recorded"
    );
    assert_eq!(run.workflow_run_id.as_deref(), Some("wf-run-1"));
}

// --- prepare, then run -----------------------------------------------------

/// A `sh` line that leaves `marker` behind, so a test can tell whether the child ever ran.
fn touch_marker(marker: &Utf8Path) -> String {
    format!(": > {}", sh_quote(marker.as_str()))
}

/// A prepared run hands back its own workspace: it exists, lies below the spawner's base, and is
/// not the base. Fails if prepare names the base, or a folder it never seeded.
#[tokio::test]
async fn prepare_hands_back_an_existing_workspace_below_the_base() {
    let script = emit_script(&[INIT_LINE, RESULT_OK], None);
    let (_tmp, base, _audit, spawner) = harness(HashMap::new(), 1).await;

    let prepared = spawner
        .prepare_route(
            route(claude_wrapper_profile(&script, 30_000), authority_base()),
            req("enrichment", "root/prep"),
        )
        .await
        .expect("prepared");

    let workspace = prepared.workspace();
    assert!(workspace.is_dir(), "workspace exists: {workspace}");
    assert!(workspace.starts_with(&base), "below the base: {workspace}");
    assert_ne!(
        workspace,
        base.as_path(),
        "the run's own folder, not the base"
    );
    assert!(
        workspace.starts_with(base.join("runs").join(prepared.run_id())),
        "inside the run's own tree: {workspace}"
    );
}

/// Two prepares on one base give two runs. Fails if prepare reuses a run id or a workspace.
#[tokio::test]
async fn two_prepares_on_one_base_give_two_workspaces_and_run_ids() {
    let script = emit_script(&[INIT_LINE, RESULT_OK], None);
    let (_tmp, _base, _audit, spawner) = harness(HashMap::new(), 1).await;
    let profile = claude_wrapper_profile(&script, 30_000);

    let first = spawner
        .prepare_route(
            route(profile.clone(), authority_base()),
            req("enrichment", "root/a"),
        )
        .await
        .expect("first prepared");
    let second = spawner
        .prepare_route(
            route(profile, authority_base()),
            req("enrichment", "root/b"),
        )
        .await
        .expect("second prepared");

    assert_ne!(first.run_id(), second.run_id());
    assert_ne!(first.workspace(), second.workspace());
}

/// Dropping a prepared run without running it removes its tree and starts no process. A control
/// run of the same kind of script proves the marker works, and gives a started child time to
/// write. Fails if the tree outlives the drop, the dropped run's marker appears, or the control's
/// marker never does.
#[tokio::test]
async fn dropping_a_prepared_run_removes_its_tree_and_starts_nothing() {
    let marker_dir = tempfile::tempdir().expect("marker tempdir");
    let marker = Utf8PathBuf::from_path_buf(marker_dir.path().join("ran")).expect("utf8");
    let control_marker =
        Utf8PathBuf::from_path_buf(marker_dir.path().join("control")).expect("utf8");
    let marked = |m: &Utf8Path| {
        format!(
            "{}; {}",
            touch_marker(m),
            emit_script(&[INIT_LINE, RESULT_OK], None)
        )
    };
    let script = marked(marker.as_path());
    let (_tmp, base, _audit, spawner) = harness(HashMap::new(), 1).await;

    let prepared = spawner
        .prepare_route(
            route(claude_wrapper_profile(&script, 30_000), authority_base()),
            req("enrichment", "root/drop"),
        )
        .await
        .expect("prepared");
    let tree = base.join("runs").join(prepared.run_id());
    assert!(tree.is_dir(), "precondition: the tree was seeded");

    drop(prepared);

    assert!(!tree.exists(), "the dropped run's tree is removed");
    assert!(!marker.exists(), "no process ever started");

    let control = spawner
        .prepare_route(
            route(
                claude_wrapper_profile(&marked(control_marker.as_path()), 30_000),
                authority_base(),
            ),
            req("enrichment", "root/control"),
        )
        .await
        .expect("control prepared");
    let end = control.run(CancelToken::new(), None).await;
    end.result.expect("control run ok");
    assert!(
        control_marker.exists(),
        "control: a run that starts writes its marker"
    );
    assert!(
        !marker.exists(),
        "the dropped run never started, even later"
    );
}

/// A prepared run with a succeeding child reaps its leader, gives the output spawn_route gives,
/// and sends the spawned notice. Fails if run drifts from spawn_route, loses the fate, or never
/// fires the notice.
#[tokio::test]
async fn running_a_prepared_run_reaps_the_leader_and_matches_spawn_route() {
    let script = emit_script(&[INIT_LINE, TOOL_T1, RES_T1, RESULT_OK], None);
    let (_tmp, base, _audit, spawner) = harness(HashMap::new(), 1).await;
    let profile = claude_wrapper_profile(&script, 30_000);

    let via_route = spawner
        .spawn_route(
            route(profile.clone(), authority_base()),
            req("enrichment", "root/route"),
            CancelToken::new(),
        )
        .await
        .expect("spawn_route ok");

    let prepared = spawner
        .prepare_route(
            route(profile, authority_base()),
            req("enrichment", "root/prepared"),
        )
        .await
        .expect("prepared");
    let run_id = prepared.run_id().to_owned();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let end = prepared.run(CancelToken::new(), Some(tx)).await;

    assert_eq!(end.fate, ChildFate::LeaderReaped);
    let out = end.result.expect("run ok");
    assert_eq!(out.output, via_route.output);
    assert_eq!(out.audit_run_id.as_deref(), Some(run_id.as_str()));
    assert!(rx.await.is_ok(), "the spawned notice was sent");
    assert!(
        !base.join("runs").join(&run_id).exists(),
        "the promoted run's tree is GC'd"
    );
}

/// A prepared run whose program cannot start never spawns, sends no notice, and fails as
/// spawn_route fails. Fails if the fate claims a child, the notice fires, or the error kind
/// differs from spawn_route's.
#[tokio::test]
async fn a_program_that_cannot_start_never_spawns_and_sends_no_notice() {
    let missing_dir = tempfile::tempdir().expect("missing tempdir");
    let missing = missing_dir.path().join("no-such-program");
    let mut profile = claude_wrapper_profile("unused", 30_000);
    profile.prefix = vec![missing.to_str().expect("utf8").to_owned()];
    let (_tmp, base, _audit, spawner) = harness(HashMap::new(), 1).await;

    let via_route = spawner
        .spawn_route(
            route(profile.clone(), authority_base()),
            req("enrichment", "root/route"),
            CancelToken::new(),
        )
        .await;
    assert!(
        matches!(via_route, Err(AgentSpawnError::Spawn(_))),
        "precondition: spawn_route fails before a process, got {via_route:?}"
    );

    let prepared = spawner
        .prepare_route(
            route(profile, authority_base()),
            req("enrichment", "root/prepared"),
        )
        .await
        .expect("prepared");
    let run_id = prepared.run_id().to_owned();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let end = prepared.run(CancelToken::new(), Some(tx)).await;

    assert_eq!(end.fate, ChildFate::NeverSpawned);
    assert!(
        matches!(end.result, Err(AgentSpawnError::Spawn(_))),
        "the same error kind as spawn_route, got {:?}",
        end.result
    );
    assert!(rx.await.is_err(), "a closed channel, never a notice");
    for result in [&via_route.map(|_| ()), &end.result.map(|_| ())] {
        assert!(
            matches!(result, Err(AgentSpawnError::Spawn(m)) if m.contains("no-such-program")),
            "both fail to start the missing program, got {result:?}"
        );
    }
    assert!(
        !base.join("runs").join(&run_id).exists(),
        "the unspawned run's tree is removed"
    );
}

/// A success with no terminal text fails after the leader was reaped, and the fate still says
/// so. Fails if the later disposition error rewrites the engine's fate.
#[tokio::test]
async fn a_missing_terminal_text_after_a_reaped_leader_keeps_the_fate() {
    let script = emit_script(&[INIT_LINE, RESULT_OK_NO_TEXT], None);
    let (_tmp, _base, _audit, spawner) = harness(HashMap::new(), 1).await;

    let prepared = spawner
        .prepare_route(
            route(claude_wrapper_profile(&script, 30_000), authority_base()),
            req("enrichment", "root/missing"),
        )
        .await
        .expect("prepared");
    let end = prepared.run(CancelToken::new(), None).await;

    assert!(
        matches!(end.result, Err(AgentSpawnError::FailedAudited { .. })),
        "precondition: a missing text fails, got {:?}",
        end.result
    );
    assert_eq!(end.fate, ChildFate::LeaderReaped);
}

/// A transcript that cannot be read after the leader was reaped fails with the tree retained,
/// and the fate still says the leader was reaped. Fails if the read error rewrites the fate.
#[tokio::test]
async fn a_transcript_read_failure_after_a_reaped_leader_keeps_the_fate() {
    let script = emit_then_seal_transcript(&[INIT_LINE, RESULT_OK]);
    let (_tmp, _base, _audit, spawner) = harness(HashMap::new(), 1).await;

    let prepared = spawner
        .prepare_route(
            route(claude_wrapper_profile(&script, 30_000), authority_base()),
            req("enrichment", "root/seal"),
        )
        .await
        .expect("prepared");
    let end = prepared.run(CancelToken::new(), None).await;

    assert!(
        matches!(&end.result, Err(AgentSpawnError::Spawn(m)) if m.contains("rundir retained at")),
        "precondition: the read fails with the tree retained, got {:?}",
        end.result
    );
    assert_eq!(end.fate, ChildFate::LeaderReaped);
}

/// A prepared run, and the futures that make and drive it, can move between threads. Fails to
/// compile if any of them stops being `Send`.
#[test]
fn a_prepared_run_and_its_futures_are_send() {
    fn is_send<T: Send>() {}
    fn prepare_is_send(spawner: &WorkflowAgentSpawner, r: AgentRoute) -> impl Send + 'static {
        spawner.prepare_route(r, req("enrichment", "root/send"))
    }
    fn run_is_send(prepared: PreparedAgentRun) -> impl Send + 'static {
        prepared.run(CancelToken::new(), None)
    }
    is_send::<PreparedAgentRun>();
    let _ = (prepare_is_send, run_is_send);
}

/// Opens a server run for `agent_id`, as the agent's MCP server does when it starts.
async fn open_serve_run(audit: &AuditDb, run_id: &str, agent_id: &str) {
    audit
        .start_live_run(&hylla_audit::LiveRunStart {
            run_id: run_id.to_owned(),
            workflow_id: None,
            agent_id: agent_id.to_owned(),
            run_kind: "mcp-serve".to_owned(),
            step_key: None,
            harness: "claude-code/0".to_owned(),
            model: String::new(),
            started_ms: 1,
        })
        .await
        .expect("an open server run");
}

/// A clean exit that leaves a helper in the agent's process group. The engine signals nothing
/// and does not see the group empty, so the fate is unconfirmed. The caller still keeps the
/// run's output and its audit row says the run completed ("ok"), yet the port answer is
/// `EndUnknown`, and the agent's open server run stays open: its server may still live. "The
/// audit says completed" and "the group was seen empty" are two facts here, and only the first
/// holds. That the engine does not retry an unknown end is held by
/// `an_unknown_end_is_never_retried` in `hylla-workflow`; that the agent's name stays held at an
/// unconfirmed fate, by `record_only_leaves_an_unconfirmed_end_as_today` in `hylla-runtime`.
/// Fails if the engine signals the helper (it then never marks `bye`), calls the group empty,
/// drops the output, the port answer passes the outcome through, or the server run is closed
/// as killed.
#[tokio::test]
async fn a_helper_left_at_a_clean_exit_keeps_the_output_and_reads_as_an_unknown_end() {
    let marks = tempfile::tempdir().expect("marks tempdir");
    let up = marks.path().join("up");
    let bye = marks.path().join("bye");
    let (up_q, bye_q) = (
        sh_quote(up.to_str().expect("utf8")),
        sh_quote(bye.to_str().expect("utf8")),
    );
    // The helper points its output away from the run's pipes, lives 5 s by itself, then
    // marks `bye` and ends: nothing ever needs to signal it.
    let script = format!(
        "{emit}; ( exec >/dev/null 2>&1; : > {up_q}; sleep 5; : > {bye_q} ) & \
         while test ! -e {up_q}; do sleep 0.01; done",
        emit = emit_script(&[INIT_LINE, RESULT_OK], None),
    );
    let engine = SpawnEngine::new(1).with_exit_settle(Duration::from_millis(200));
    let (_tmp, _base, audit, spawner) = harness_with_engine(HashMap::new(), engine).await;
    // `route` names its agent `agent-a`: this is the run its server would have opened.
    open_serve_run(&audit, "agent-serve", "agent-a").await;

    let prepared = spawner
        .prepare_route(
            route(claude_wrapper_profile(&script, 30_000), authority_base()),
            req("enrichment", "root/helper"),
        )
        .await
        .expect("prepared");
    let run_id = prepared.run_id().to_owned();
    let end = prepared.run(CancelToken::new(), None).await;

    // The group was not seen empty.
    assert_eq!(end.fate, ChildFate::Unconfirmed);
    // The run completed for the audit, and its output is kept.
    let out = end.result.as_ref().expect("the leader's run completed");
    assert_eq!(out.output, json!({ "summary": "ok" }));
    assert_eq!(out.audit_run_id.as_deref(), Some(run_id.as_str()));
    let runs = audit.runs_by_workflow("wf-live", None).await.unwrap();
    assert_eq!(runs.items.len(), 1, "one promoted run");
    assert_eq!(runs.items[0].run_id, run_id);
    assert_eq!(
        runs.items[0].outcome, "ok",
        "the audit says the run completed"
    );
    // The port answer reads the fate, not the audit.
    match end.into_port_result() {
        Err(AgentSpawnError::EndUnknown(detail)) => {
            assert!(detail.contains(&run_id), "names the audit run: {detail}");
        }
        other => panic!("expected EndUnknown, got {other:?}"),
    }
    // The server may still live, so its run is not written as killed.
    let serve = audit.run("agent-serve").await.unwrap().expect("row");
    assert_eq!(serve.outcome, "running", "{serve:?}");
    assert!(serve.ended_ms.is_none(), "{serve:?}");
    assert!(up.exists(), "the helper was up before the leader exited");
    // Nothing signalled the helper: it reaches its own end, which is also the cleanup.
    wait_until("the helper marks bye by itself", || bye.exists()).await;
}

/// Control: a clean exit whose group is seen empty closes the agent's open server run as killed,
/// as before, and leaves another agent's run open. Fails if the fate check also skips the close
/// when the group is known gone.
#[tokio::test]
async fn a_clean_exit_seen_empty_closes_the_agents_server_run_as_killed() {
    let script = emit_script(&[INIT_LINE, RESULT_OK], None);
    let (_tmp, _base, audit, spawner) = harness(HashMap::new(), 1).await;
    open_serve_run(&audit, "agent-serve", "agent-a").await;
    open_serve_run(&audit, "other-serve", "agent-b").await;

    let prepared = spawner
        .prepare_route(
            route(claude_wrapper_profile(&script, 30_000), authority_base()),
            req("enrichment", "root/seen-empty"),
        )
        .await
        .expect("prepared");
    let end = prepared.run(CancelToken::new(), None).await;

    assert_eq!(end.fate, ChildFate::LeaderReaped);
    let out = end.into_port_result().expect("a known end");
    assert_eq!(out.output, json!({ "summary": "ok" }));
    let closed = audit.run("agent-serve").await.unwrap().expect("row");
    assert_eq!(closed.outcome, "killed", "{closed:?}");
    assert!(closed.ended_ms.is_some(), "{closed:?}");
    let other = audit.run("other-serve").await.unwrap().expect("row");
    assert_eq!(other.outcome, "running", "{other:?}");
}
