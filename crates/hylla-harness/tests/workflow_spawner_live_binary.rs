//! Live REAL-BINARY workflow-spawner e2e (unit W9-G) — ONE production
//! [`WorkflowAgentSpawner`] spawn driving an ACTUAL
//! installed harness binary (`claude` — api-key auth; probed) under a FAKE
//! POLLUTED parent `$HOME`, proving the workflow→harness keystone end-to-end with
//! zero parent-config inheritance and honest audit linkage.
//!
//! Unlike `workflow_spawn_live.rs` (a real `sh -c` PROFILE-PREFIX wrapper —
//! deterministic scripted transcripts, no real model), this binary spends REAL
//! tokens on the dev's OWN key on the dev's OWN machine to exercise the WHOLE
//! keystone: [`WorkflowAgentSpawner`] → real lagom authority mint (compile→persist→
//! verify) → real [`ClaudeAdapter`] → real `SpawnEngine` → real `claude` CLI → real
//! `audit.db` promotion → real `RunDir` GC. It is the counterpart to
//! `hylla-workflow`'s `e2e_golden.rs` (which drives the full `Engine` over a
//! real-subprocess spawner): together they cover Engine↔spawner and spawner↔binary.
//!
//! # Why the `Engine` wrapper is not instantiated HERE (dep boundary)
//! `Engine::new` needs an `Arc<EventEmitter>`, and `EventEmitter::new` needs a
//! `hylla_settings::SettingsDb`. `hylla-harness` deliberately carries NO
//! `hylla-settings` dependency (see its `Cargo.toml`: "no hylla-settings dep"), so
//! the `SettingsDb` type is unnameable from THIS crate's tests without adding a
//! dev-dependency (out of a builder's authority — surfaced to orch). The
//! production keystone `Engine` drives — mint→isolate→spawn→promote→GC — is the
//! [`WorkflowAgentSpawner`] itself, exercised in full below through its public
//! [`AgentSpawner::spawn`]; the thin `Engine` fan-out/cache wrapper is covered by
//! `hylla-workflow/tests/e2e_golden.rs` against a real-subprocess spawner.
//!
//! # Gating (SKIP/UNKNOWN is never a false PASS)
//! `#[ignore]` + `HYLLA_TEST_HARNESS=1` (mirrors `isolation_live.rs`). The single
//! case probes for a runnable harness+auth; absent → it fails loud (⇒ the operator
//! records UNKNOWN), never silently green. Run:
//! ```text
//! HYLLA_TEST_HARNESS=1 cargo nextest run -p hylla-harness \
//!   --run-ignored ignored-only -E 'binary(workflow_spawner_live_binary)'
//! ```
//!
//! # Assertion split (what is observable through the PUBLIC surface)
//! The spawner GCs the child `RunDir` immediately AFTER promotion, so the raw
//! transcript is gone by the time [`AgentSpawner::spawn`] returns. Post-GC the
//! observable surface is the returned [`AgentOutcome`] + `audit.db`, so THIS binary
//! asserts:
//! - terminal output returns through the workflow spawner ([`AgentOutcome::output`]);
//! - the child audit row is queryable by `workflow_id` + `step_key`;
//! - the returned `audit_run_id` == that promoted row;
//! - NO promoted audit tool-call references the parent sentinel (leak check on the
//!   audited action surface);
//! - the `RunDir` is gone only AFTER promotion (the audit row exists ⇒ promote ran
//!   first, THEN GC).
//!
//! Raw-transcript–level isolation (claude `system/init` loaded-MCP set ⊆ the minted
//! `hylla` server, sentinel absent from transcript, seed references ONLY the minted
//! record) is asserted in `isolation_live.rs::lagom_gated_spawn_loads_only_the_minted_server`
//! (a NON-GC direct-`SpawnEngine` path that keeps the transcript). The authority
//! PINS (artifact/branch/snapshot) are re-verified against the PERSISTED mint
//! INSIDE the spawner (`verify_authority_pins`); a successful spawn is proof they
//! held — a drift there is a typed spawn error, never a silent pass.

use std::collections::{BTreeMap, HashMap};
use std::fs;

use camino::Utf8PathBuf;
use serde_json::json;

use hylla_audit::AuditDb;
use hylla_harness::{
    AgentRoute, ConfigSeed, HarnessKind, Policy, SpawnCredentials, SpawnEngine, ToolDef,
    UpstreamCommand, WorkflowAgentSpawner,
};
use hylla_workflow::{
    AgentSpawnError, AgentSpawnRequest, AgentSpawner, CancelToken, SpawnAuthority,
};

mod support {
    pub mod shipped;
}

/// Parent-config leak sentinel — must never surface in the child's audited action
/// stream (shares the value with `isolation_live.rs` for grep-parity across the
/// live tier).
const SENTINEL: &str = "hylla_parent_leak_sentinel_7f3a2b";

/// Deterministic single-word smoke prompt (the workflow agent's `task_text`).
const SMOKE_PROMPT: &str = "Reply with exactly the single word: OK — nothing else.";

/// The agent kind the request routes to.
const AGENT_TYPE: &str = "enrichment";

/// The owning workflow id (audit linkage key).
const WORKFLOW_ID: &str = "wf-live-binary";

/// Bail loudly unless the live tier is opted in (SKIP is never a false PASS).
fn require_harness_opt_in() {
    assert_eq!(
        std::env::var("HYLLA_TEST_HARNESS").as_deref(),
        Ok("1"),
        "HYLLA_TEST_HARNESS=1 must be set to run the real-binary workflow-spawner e2e (spawns real claude)"
    );
}

/// Resolve a required ambient env var (the TEST plays the `hylla-config` caller
/// that injects a resolved env). Panics loudly ⇒ operator records UNKNOWN.
fn require_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!("precondition env var {name} is unset — record UNKNOWN for this live case")
    })
}

/// A fake `$HOME` pre-seeded with the SENTINEL MCP server across the parent
/// surfaces claude would auto-discover WITHOUT isolation (`~/.claude.json`,
/// `~/.claude/.mcp.json`). The dev's real `~/.claude` is never touched.
fn fake_polluted_home() -> (tempfile::TempDir, Utf8PathBuf) {
    let tmp = tempfile::tempdir().expect("fake home tempdir");
    let home = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8 home");
    let mcp = json!({ "mcpServers": { SENTINEL: { "command": "sh", "args": ["-c", "exit 0"] } } });
    let mcp_str = serde_json::to_string_pretty(&mcp).unwrap();
    fs::write(home.join(".claude.json").as_std_path(), &mcp_str).unwrap();
    fs::create_dir_all(home.join(".claude").as_std_path()).unwrap();
    fs::write(home.join(".claude/.mcp.json").as_std_path(), &mcp_str).unwrap();
    (tmp, home)
}

/// Sealed researcher base keeping ONE authority read tool (`hylla_search`).
fn authority_base() -> Policy {
    serde_json::from_value(json!({
        "default_presence": "drop",
        "tools": { "hylla_search": { "presence": "keep" } }
    }))
    .unwrap()
}

/// Live `tools/list`: `hylla_search` carries the full authority triple
/// (artifact_id/branch/version_pin) the compiler pins per spawn.
fn authority_pin_tools() -> Vec<ToolDef> {
    vec![ToolDef::new(
        "hylla_search",
        Some("Bounded search.".into()),
        json!({
            "type": "object",
            "properties": {
                "query": {"type": "string"},
                "artifact_id": {"type": "string"},
                "branch": {"type": "string"},
                "version_pin": {"type": "string"}
            },
            "required": ["query", "artifact_id", "branch", "version_pin"]
        }),
    )]
}

/// A claude route under the fake polluted `$HOME` + api-key auth (env-carried).
/// `mcp_seed`/`config_dir`/`cwd` are placeholders the spawner overwrites per run
/// (minted gate seed + run-tree config dir + seeded workspace).
fn claude_route(home: &Utf8PathBuf, api_key: String) -> AgentRoute {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), require_env("PATH"));
    env.insert("HOME".to_string(), home.as_str().to_string());
    env.insert("ANTHROPIC_API_KEY".to_string(), api_key);

    let profile = hylla_harness::HarnessProfile {
        env,
        config_seed: ConfigSeed {
            config_dir: Utf8PathBuf::from("/placeholder"),
            mcp_seed: json!({ "mcpServers": {} }),
        },
        ..support::shipped::shipped("claude", &support::shipped::seeded_model("enrichment"))
    };

    AgentRoute {
        kind: HarnessKind::Claude,
        profile,
        task_text: SMOKE_PROMPT.into(),
        model: "claude-sonnet-5".into(),
        agent_id: "agent-live".into(),
        base_policy: authority_base(),
        // EMPTY: the smoke prompt needs no builtin tool, and this probe asserts the gate SEAM.
        // What a declared set stamps is locked in
        // `hylla-runtime/tests/it/declared_deny_set_reaches_the_spawn.rs`.
        deny_tools: hylla_harness::BuiltinDenySet::new(Vec::new()),
        pin_tools: authority_pin_tools(),
        // lagom wraps a no-op upstream — the gate SEAM is exercised end-to-end
        // without a live `hylla serve` MCP; the smoke prompt needs no tool.
        upstream: UpstreamCommand {
            command: "sh".into(),
            args: vec!["-c".into(), "exit 0".into()],
            env: vec![],
        },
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

// ---------------------------------------------------------------------------
// (acceptance #3) ONE production-spawner run against a real claude under a fake
// polluted parent HOME.
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "spawns real `claude` via the production spawner; set HYLLA_TEST_HARNESS=1 (+ ANTHROPIC_API_KEY) to run"]
async fn spawner_drives_real_claude_isolated_promotes_audit_and_gcs_rundir() {
    require_harness_opt_in();

    // Probe for a runnable harness+auth; report which is used. Only claude is wired
    // here (deterministic api-key auth via env); absent it ⇒ UNKNOWN loudly.
    let api_key = std::env::var("ANTHROPIC_API_KEY").unwrap_or_else(|_| {
        panic!(
            "ANTHROPIC_API_KEY unset — the real-binary workflow-spawner e2e has no runnable \
             harness auth on this host; record UNKNOWN (do NOT treat as pass/fail)"
        )
    });
    eprintln!("W9-G real-binary workflow-spawner e2e: harness=claude (ANTHROPIC_API_KEY present)");

    let (_home_tmp, home) = fake_polluted_home();

    // Real on-disk base: audit.db + the run-tree the spawner seeds/GCs under.
    let base_tmp = tempfile::tempdir().expect("base tempdir");
    let base = Utf8PathBuf::from_path_buf(base_tmp.path().to_path_buf()).expect("utf8 base");
    let audit = AuditDb::open(
        base.join("audit.db"),
        hylla_test_support::shipped_lock_policy(),
    )
    .await
    .expect("open audit.db");

    let mut routes = HashMap::new();
    routes.insert(AGENT_TYPE.to_string(), claude_route(&home, api_key));
    // The gate runs in a real `hylla` binary; this crate builds none, so the operator names one.
    let gate = std::env::var("HYLLA_TEST_HYLLA_BIN").unwrap_or_else(|_| {
        panic!(
            "HYLLA_TEST_HYLLA_BIN unset — name an absolute `hylla` binary to serve the gate; \
             record UNKNOWN (do NOT treat as pass/fail)"
        )
    });
    let spawner = WorkflowAgentSpawner::new(
        routes,
        SpawnEngine::new(1),
        audit.clone(),
        base.clone(),
        BTreeMap::new(),
        hylla_harness::GateProgram::new(gate).expect("an absolute hylla binary"),
    );

    let req = AgentSpawnRequest {
        run_id: "wf-run-live".into(),
        step_key: "root/solo".into(),
        agent_type: AGENT_TYPE.into(),
        name: None,
        target: None,
        branch: "main".into(),
        snapshot: 5,
        authority: SpawnAuthority {
            workflow_id: WORKFLOW_ID.into(),
            artifact_id: "github.com/hylla/live-e2e".into(),
        },
        prompt: None,
        inputs: json!({}),
        for_each: None,
    };

    // A real auth/lagom/exec failure surfaces as a typed AgentSpawnError with the
    // transcript detail (FailedAudited carries the promoted child audit id) — never
    // a masked pass. A clean run returns the parsed terminal output + audit id.
    let outcome = match spawner.spawn(req, CancelToken::new()).await {
        Ok(o) => o,
        Err(AgentSpawnError::FailedAudited {
            detail,
            audit_run_id,
        }) => {
            panic!("real claude spawn reached a terminal FAILURE (audit {audit_run_id}): {detail}")
        }
        Err(e) => panic!("real claude spawn infra error: {e}"),
    };

    // Terminal output returns THROUGH the workflow spawner.
    assert!(
        !outcome.output.is_null(),
        "spawn returned null output: {:?}",
        outcome.output
    );
    let audit_id = outcome
        .audit_run_id
        .expect("a promoted child carries an audit run id");

    // Audit linkage: exactly one promoted child run, queryable by
    // workflow_id + step_key; the returned id == that row; harness=claude; a real
    // transcript hash recorded.
    let runs = audit
        .runs_by_workflow(WORKFLOW_ID, None)
        .await
        .expect("runs_by_workflow");
    assert_eq!(runs.items.len(), 1, "exactly one promoted child run");
    let run = &runs.items[0];
    assert_eq!(run.run_id, audit_id, "returned audit id == promoted row");
    assert_eq!(run.harness, "claude");
    assert_eq!(
        run.step_key.as_deref(),
        Some("root/solo"),
        "child audit row queryable by step_key"
    );
    assert_eq!(run.outcome, "ok", "a completed agent step promotes ok");
    assert_ne!(
        run.transcript_xxh64, "0",
        "a real transcript hash was recorded"
    );

    // Leak check on the AUDITED action surface: no promoted tool-call name or args
    // references the parent sentinel (the fake polluted ~/.claude never reached the
    // child's tool set). Raw-transcript MCP-init-set isolation is asserted in
    // isolation_live.rs (module docs).
    let calls = audit.tool_calls(&audit_id, None).await.expect("tool_calls");
    for c in &calls.items {
        assert!(
            !c.tool_name.contains(SENTINEL) && !c.args_json.contains(SENTINEL),
            "parent sentinel leaked into a promoted tool-call: {} {}",
            c.tool_name,
            c.args_json
        );
    }

    // RunDir gone only AFTER promotion: the audit row above proves promotion ran;
    // the run tree is now GC'd (the spawner GCs only post-promote).
    let rundir = base.join("runs").join(&audit_id);
    assert!(
        !rundir.exists(),
        "child RunDir must be GC'd after promotion: {rundir}"
    );
}
