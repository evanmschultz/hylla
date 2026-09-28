//! W9-E acceptance — the production [`WorkflowAgentSpawner`] end-to-end, NO fakes.
//!
//! Every path here uses a REAL `sh -c` PROFILE-PREFIX wrapper (so `sh` emits valid
//! claude stream-json through the REAL [`ClaudeAdapter`] + REAL [`SpawnEngine`] +
//! REAL [`ClaudeJsonParser`]), a REAL on-disk `audit.db`, a REAL lagom authority
//! mint (compile→persist→verify), a REAL transcript, and REAL `RunDir` GC. There
//! is NO fake adapter and NO behavioral mock (HYLLA.md §3).
//!
//! The wrapper trick: `prefix = ["sh","-c",<script>]` + `cmd = "claude"`, so the
//! adapter still builds the full claude argv but `sh` runs `<script>` and ignores
//! the trailing `$0 $1 …` (the injected `--settings/--mcp-config/…` flags + the
//! prompt) — the script emits a fixed, valid claude transcript to stdout.

use std::collections::{BTreeMap, HashMap};

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::json;
use tokio::process::Command;

use hylla_harness::{
    AgentRoute, ApiConfig, AuthMode, ConfigSeed, HarnessKind, OutputMode, SpawnCredentials,
    SpawnEngine, WorkflowAgentSpawner,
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
/// `capture` so a test can assert the exact `lagom-gate refire -- <upstream>` argv the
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
/// already-open write fd is unaffected, but spawn_one's later post-terminal READ is
/// refused EACCES — deterministically exercising the retain-on-infra-error leg
/// (FINDING 2); the child exits naturally so the engine returns `Ok` first.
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
        // `hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs`.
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
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
    let audit = AuditDb::open(base.join("audit.db"))
        .await
        .expect("open audit.db");
    let engine = SpawnEngine::new(max_concurrency);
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

/// Live count of processes whose full command line matches `marker` (exact-pid
/// discipline: never `pkill -f`).
async fn pgrep_count(marker: &str) -> usize {
    let out = Command::new("pgrep")
        .arg("-f")
        .arg(marker)
        .output()
        .await
        .expect("pgrep");
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count()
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

/// The declared deny list followed by the peer-messaging tools every claude
/// spawn loses — what the child's own settings must carry.
fn applied_deny(declared: &[&str]) -> Vec<String> {
    declared
        .iter()
        .chain(hylla_harness::PEER_MESSAGING_TOOLS.iter())
        .map(|s| (*s).to_string())
        .collect()
}

/// The audit row records the WHOLE floor the harness applied — Hylla's
/// board-only enforcement included — and its deny list and settings equal the
/// ones read back from the child's own generated settings.
#[tokio::test]
async fn audit_row_records_the_floor_the_harness_applied() {
    let declared = vec!["Bash".to_string(), "Edit".to_string()];
    let spawn = spawn_with_floor(declared.clone(), Vec::new(), serde_json::Map::new()).await;

    assert_eq!(
        spawn.settings["permissions"]["deny"],
        json!(applied_deny(&["Bash", "Edit"])),
        "precondition: the harness got the set plus the peer-messaging tools"
    );
    assert_eq!(
        spawn.settings[hylla_harness::CROSS_SESSION_INBOUND],
        json!("refuse"),
        "precondition: the child refuses inbound peer messages"
    );
    assert_eq!(
        recorded_floor(&spawn),
        json!({
            "deny": spawn.settings["permissions"]["deny"],
            "allow": [],
            "args": [],
            "settings": { hylla_harness::CROSS_SESSION_INBOUND: "refuse" },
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
        json!({
            "permissions": { "defaultMode": "dontAsk" },
            hylla_harness::CROSS_SESSION_INBOUND: "refuse",
        })
    );
    assert_eq!(recorded["deny"], json!(applied_deny(&[])));
}

/// A floor declaring NO deny list is recorded as the deny list that actually
/// ran, never as `None` — the audit model keeps a declared floor and an
/// unrecorded one distinct. For claude that list is the peer-messaging tools
/// alone: an empty declaration cannot re-open messaging outside the board.
#[tokio::test]
async fn audit_row_records_an_empty_deny_set_as_empty_not_absent() {
    let spawn = spawn_with_floor(Vec::new(), Vec::new(), serde_json::Map::new()).await;

    assert_eq!(
        spawn.settings["permissions"]["deny"],
        json!(applied_deny(&[])),
        "precondition: the harness got only the peer-messaging tools"
    );
    assert_eq!(recorded_floor(&spawn)["deny"], json!(applied_deny(&[])));
}

/// AC6/AC7/AC9/AC10: an IN-FLIGHT cancel tree-kills the running process, still
/// promotes the (cancelled) terminal outcome, returns `FailedAudited`, GCs the
/// rundir, and leaves ZERO surviving process tree.
#[tokio::test]
async fn inflight_cancel_treekills_promotes_and_returns_failed_audited() {
    let dur = 97131u32;
    let script = emit_script(&[INIT_LINE, TOOL_T1], Some(dur));
    let mut routes = HashMap::new();
    routes.insert(
        "hang".to_string(),
        route(claude_wrapper_profile(&script, 60_000), authority_base()),
    );
    let (_tmp, base, audit, spawner) = harness(routes, 4).await;

    assert_eq!(
        pgrep_count(&format!("sleep {dur}")).await,
        0,
        "no straggler pre-run"
    );

    let cancel = CancelToken::new();
    let sp = spawner.clone();
    let c = cancel.clone();
    let handle = tokio::spawn(async move { sp.spawn(req("hang", "root/hang"), c).await });
    // Let the process actually start (emit its lines + enter sleep), then cancel.
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    cancel.cancel();

    let res = handle.await.expect("join");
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
    // Zero surviving process tree (the descendant sleep was tree-killed).
    assert_eq!(
        pgrep_count(&format!("sleep {dur}")).await,
        0,
        "no surviving process after tree-kill"
    );
}

/// A card-pinned agent's server keys its audit run to the agent. The tree-kill takes that server
/// down before it can close the run, so the spawner closes it as killed, its unanswered call
/// ending as an orphan. Another agent's open run is left alone.
#[tokio::test]
async fn a_tree_killed_agents_server_run_is_closed_as_killed() {
    let dur = 97171u32;
    let script = emit_script(&[INIT_LINE, TOOL_T1], Some(dur));
    let mut pinned = route(claude_wrapper_profile(&script, 60_000), authority_base());
    pinned.card_id = Some("card-k".to_owned());
    let mut routes = HashMap::new();
    routes.insert("hang".to_string(), pinned);
    let (_tmp, _base, audit, spawner) = harness(routes, 4).await;

    // What the agent's server wrote before the kill: its open run and a call it never answered.
    for (run_id, agent_id) in [("agent-serve", "agent-a"), ("other-serve", "agent-b")] {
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

    let cancel = CancelToken::new();
    let sp = spawner.clone();
    let c = cancel.clone();
    let handle = tokio::spawn(async move { sp.spawn(req("hang", "root/hang"), c).await });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    cancel.cancel();
    match handle.await.expect("join") {
        Err(AgentSpawnError::FailedAudited { .. }) => {}
        other => panic!("expected FailedAudited, got {other:?}"),
    }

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
    assert_eq!(pgrep_count(&format!("sleep {dur}")).await, 0);
}

/// AC6/AC7: a run cancelled WHILE QUEUED on the concurrency permit never starts a
/// process, yet its (empty) terminal cancelled outcome is still promoted (zero
/// tool calls) and returned as `FailedAudited`.
#[tokio::test]
async fn queued_cancel_never_starts_process_but_still_promotes() {
    let blocker_dur = 97231u32;
    let queued_dur = 97331u32;
    let blocker_script = emit_script(&[INIT_LINE], Some(blocker_dur));
    let queued_script = emit_script(&[INIT_LINE], Some(queued_dur));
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
    let (_tmp, _base, audit, spawner) = harness(routes, 1).await;

    let blocker_cancel = CancelToken::new();
    let (sp0, c0) = (spawner.clone(), blocker_cancel.clone());
    let blocker = tokio::spawn(async move { sp0.spawn(req("blocker", "root/b"), c0).await });
    tokio::time::sleep(std::time::Duration::from_millis(500)).await; // take the permit

    let queued_cancel = CancelToken::new();
    let (sp1, c1) = (spawner.clone(), queued_cancel.clone());
    let queued = tokio::spawn(async move { sp1.spawn(req("queued", "root/q"), c1).await });
    tokio::time::sleep(std::time::Duration::from_millis(400)).await; // ensure queued

    // The queued run must not have spawned a process while blocked.
    assert_eq!(
        pgrep_count(&format!("sleep {queued_dur}")).await,
        0,
        "queued run must not spawn while blocked on the permit"
    );
    queued_cancel.cancel();

    let res = queued.await.expect("join queued");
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
    assert_eq!(
        pgrep_count(&format!("sleep {queued_dur}")).await,
        0,
        "queued cancelled run never started a process"
    );

    // Release the blocker.
    blocker_cancel.cancel();
    let _ = blocker.await.expect("join blocker");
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
/// `<hylla> lagom-gate refire --record <mint.json> -- hylla serve --artifact-id <req> --branch
/// <req> --version-pin snapshot:<req>`, so the wrapped `hylla serve` binds its own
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
    assert_eq!(
        &args[4..],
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
    assert_eq!(
        &args[4..],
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
}
