//! Live isolation acceptance (INV-200) — env-gated REAL
//! external-harness spawns proving zero parent-config inheritance.
//!
//! These tests spawn the ACTUAL installed `claude` / `codex` / `omp` binaries, and
//! the gate inside a real `hylla` binary (`HYLLA_TEST_HYLLA_BIN`), against per-run isolated dirs, deliberately POLLUTING a controlled
//! parent config surface (a fake `$HOME` seeded with a distinctive sentinel MCP
//! server) and asserting the sentinel never reaches the spawned harness. This is
//! the end-to-end counterpart to the pure-unit isolation checks in the adapters:
//! it exercises the real spawn engine, the real config-generation, and the real
//! harness CLIs together.
//!
//! # Gating (SKIP is never a false PASS)
//! Gated behind `HYLLA_TEST_HARNESS=1` AND `#[ignore]` — a bare
//! `cargo nextest run -p hylla-harness` never launches a real agent. Run
//! explicitly (mirrors `hylla-llm/tests/ollama_live.rs`):
//!
//! ```text
//! HYLLA_TEST_HARNESS=1 cargo nextest run -p hylla-harness --run-ignored ignored-only
//! ```
//!
//! Each test asserts its opt-in loudly first, then hard-fails on a precondition
//! it cannot satisfy (missing binary / missing auth) rather than silently
//! passing — an unrunnable case is reported UNKNOWN by the operator from the
//! panic message, never green.
//!
//! # Why a fake `$HOME` is the pollution vector
//! The H3 spawn engine does `env_clear()` + injects ONLY the caller-resolved
//! env, so a spawned harness's `$HOME` is whatever the test injects. Pointing it
//! at a tempdir pre-seeded with sentinel MCP servers (`~/.claude.json`,
//! `~/.claude/.mcp.json`, `~/.codex/config.toml`) is a NON-destructive way to
//! stand in for a real polluted parent environment — the dev's actual `~/.claude`
//! / `~/.codex` are never touched. Without the isolation primitives each adapter
//! applies, the harness would inherit the sentinel; with them, it must not.

use std::collections::BTreeMap;
use std::fs;

use camino::Utf8PathBuf;
use hylla_harness::parse::ClaudeJsonParser;
use hylla_harness::profile::HarnessProfile;
use hylla_harness::rundir::{RunDir, SeededRunDir};
use hylla_harness::{
    BuiltinDenySet, ClaudeAdapter, CodexAdapter, HarnessAdapter, OmpAdapter, OutcomeStatus,
    OutputMode, Policy, PreparedSpawn, SpawnCredentials, SpawnEngine, UpstreamCommand,
    mint_and_seed, parser_for_mode,
};
use tokio_util::sync::CancellationToken;

mod support {
    pub mod shipped;
}
use support::shipped::{seeded_model, shipped};

/// The model a live codex case runs. No shipped route names a codex model, and a codex profile
/// always places one, so the operator declares it.
fn codex_model() -> String {
    require_env("HYLLA_TEST_CODEX_MODEL")
}

/// NO DENY LIST, on purpose. These are ISOLATION probes — what a spawned harness can see of parent
/// config — and every one drives a live binary. Denying the builtin tools would block the very
/// calls the probes make; what a DECLARED deny set stamps is locked in
/// `hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs` instead. (codex additionally
/// refuses a non-empty set outright: it has no per-tool deny surface.)
///
/// The VOUCH SET is not optional, though — an empty one refuses the program itself. Each mirrors
/// the shipped `<harness>-default` deny set, which is what a real route resolves; this crate
/// reads no settings.
fn vouching(argv: &[&str]) -> BuiltinDenySet {
    hylla_harness::DenySetDocument {
        deny: Vec::new(),
        allow: Vec::new(),
        args: Vec::new(),
        settings: serde_json::Map::new(),
        argv_allow: argv.iter().map(|s| (*s).to_string()).collect(),
        config_allow: Vec::new(),
    }
    .into()
}

fn codex_deny_set() -> BuiltinDenySet {
    vouching(&[
        "codex",
        "exec",
        "--json",
        "--skip-git-repo-check",
        "--model",
    ])
}

/// The shipped claude vouch set plus the `--bare` these probes add to reach a clean spawn.
fn claude_deny_set() -> BuiltinDenySet {
    vouching(&[
        "claude",
        "--bare",
        "-p",
        "--output-format",
        "--verbose",
        "--model",
    ])
}

fn omp_deny_set() -> BuiltinDenySet {
    vouching(&["omp", "-p", "--model"])
}

/// A distinctive token that appears in a parent config ONLY — if it ever surfaces
/// in a spawned harness's loaded-server set or transcript, isolation leaked.
const SENTINEL: &str = "hylla_parent_leak_sentinel_7f3a2b";

// NOTE (unit W9-B → W9-G): the two harness-fixed spawn flags this test used to
// double-inject via `profile.args` — claude `--verbose` (stream-json under `-p`)
// and codex `--skip-git-repo-check` (non-git isolated workspace) — now ride the
// H7 default `headless_cmd` (see `defaults.rs`). Injecting them again here would
// duplicate the flag in the live argv, so the constants + `args` inserts are gone.

/// Deterministic single-word smoke prompt: a clean run must reach a terminal
/// result carrying text.
const SMOKE_PROMPT: &str = "Reply with exactly the single word: OK — nothing else.";

/// Assert the live-harness tier is opted in; bail loudly otherwise so a
/// deliberately-run test without the env var fails with a clear reason rather
/// than silently no-op'ing (SKIP is never a false PASS).
fn require_harness_opt_in() {
    assert_eq!(
        std::env::var("HYLLA_TEST_HARNESS").as_deref(),
        Ok("1"),
        "HYLLA_TEST_HARNESS=1 must be set to run the live external-harness isolation tier \
         (spawns the real claude/codex/omp binaries and the hylla gate)"
    );
}

/// The `hylla` binary whose built-in gate a gated case launches. This crate builds none, so the
/// operator names one.
fn gate_program() -> hylla_harness::GateProgram {
    hylla_harness::GateProgram::new(require_env("HYLLA_TEST_HYLLA_BIN"))
        .expect("HYLLA_TEST_HYLLA_BIN must be an absolute path")
}

/// Resolve a required env var (auth key / PATH) from the operator's ambient env —
/// the TEST plays the caller/`hylla-config` role that injects a resolved env into
/// the crate (the crate itself reads no `std::env`). Panics loudly (⇒ operator
/// records UNKNOWN) when a precondition credential is absent.
fn require_env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| {
        panic!(
            "precondition env var {name} is unset — this live case cannot authenticate \
             headless; record UNKNOWN for it (do NOT treat as pass/fail)"
        )
    })
}

/// A base env every spawned harness needs under `env_clear()`: the operator's
/// `PATH` (so the harness + its runtime resolve) and `HOME` pointed at the
/// sentinel-polluted fake home.
fn base_env(fake_home: &Utf8PathBuf) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    env.insert("PATH".to_string(), require_env("PATH"));
    env.insert("HOME".to_string(), fake_home.as_str().to_string());
    env
}

/// Create a fake `$HOME` tempdir pre-seeded with the SENTINEL MCP server across
/// every parent surface a harness might auto-discover WITHOUT isolation:
/// `~/.claude.json` + `~/.claude/.mcp.json` (claude/omp) and `~/.codex/config.toml`
/// (codex/omp). Returns the guard tempdir + its utf8 path.
fn fake_polluted_home() -> (tempfile::TempDir, Utf8PathBuf) {
    let tmp = tempfile::tempdir().expect("fake home tempdir");
    let home = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8 home");

    // A JSON mcpServers block naming the sentinel server (claude user + project).
    let mcp_json = serde_json::json!({
        "mcpServers": { SENTINEL: { "command": "sh", "args": ["-c", "exit 0"] } }
    });
    let mcp_json_str = serde_json::to_string_pretty(&mcp_json).unwrap();
    fs::write(home.join(".claude.json").as_std_path(), &mcp_json_str).unwrap();
    fs::create_dir_all(home.join(".claude").as_std_path()).unwrap();
    fs::write(home.join(".claude/.mcp.json").as_std_path(), &mcp_json_str).unwrap();

    // codex TOML mcp_servers block naming the sentinel server.
    fs::create_dir_all(home.join(".codex").as_std_path()).unwrap();
    let codex_toml = format!(
        "approval_policy = \"never\"\n\n[mcp_servers.{SENTINEL}]\ncommand = \"sh\"\nargs = [\"-c\", \"exit 0\"]\n"
    );
    fs::write(home.join(".codex/config.toml").as_std_path(), codex_toml).unwrap();

    (tmp, home)
}

/// Materialize the caller half of the adapter's two-step spawn contract: every
/// credential-free [`hylla_harness::SeedFile`] (written verbatim) AND every
/// [`hylla_harness::SensitiveCopy`] (FS→FS copy, 0600 — a subscription `auth.json`
/// into the isolated `CODEX_HOME`, unit W9-B) BEFORE spawning.
fn write_seed_files(prep: &PreparedSpawn) {
    for f in &prep.seed_files {
        if let Some(parent) = f.path.parent() {
            fs::create_dir_all(parent.as_std_path()).unwrap();
        }
        fs::write(f.path.as_std_path(), &f.contents).unwrap();
    }
    for c in &prep.sensitive_copies {
        if let Some(parent) = c.dest.parent() {
            fs::create_dir_all(parent.as_std_path()).unwrap();
        }
        c.materialize().expect("materialize subscription auth copy");
    }
}

/// A seeded run dir under a fresh tempdir (guard returned so the tree survives).
async fn seeded_run(run_id: &str) -> (tempfile::TempDir, SeededRunDir) {
    let tmp = tempfile::tempdir().expect("run base tempdir");
    let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8 base");
    let run = RunDir::new(&base, run_id)
        .seed()
        .await
        .expect("seed run dir");
    (tmp, run)
}

/// The agent protocol the production seed leg puts in every claude run tree before the adapter
/// runs; the adapter refuses a tree without one.
async fn seed_claude_protocol(run: &SeededRunDir) {
    run.seed_extra(&[hylla_harness::ExtraSeedFile {
        dest: hylla_agent_skill::SkillHarness::Claude.rundir_dest().into(),
        bytes: b"# protocol\n".to_vec(),
    }])
    .await
    .expect("seed the agent protocol");
}

/// Read a completed run's `transcript.ndjson` verbatim (bytes → lossy UTF-8).
fn read_transcript(run: &SeededRunDir) -> String {
    let bytes = fs::read(run.transcript().as_std_path()).expect("read transcript");
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Offline replay of a claude `--output-format stream-json` transcript to recover
/// the `system/init` loaded-MCP-server set — INV-200's isolation-verification
/// input (the live engine's [`hylla_harness::RunOutcome`] does not surface it).
fn claude_loaded_servers(transcript: &str) -> Vec<String> {
    let mut p = ClaudeJsonParser::default();
    for line in transcript.lines() {
        p.push_line(line);
    }
    p.mcp_servers().to_vec()
}

// ---------------------------------------------------------------------------
// (a) + (d) claude: --bare isolation loads EXACTLY the seeded (empty) server set;
//            a smoke prompt parses to a Success RunOutcome.
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "spawns real `claude`; set HYLLA_TEST_HARNESS=1 (+ ANTHROPIC_API_KEY) to run"]
async fn claude_bare_run_loads_only_seeded_servers_and_smoke_succeeds() {
    require_harness_opt_in();
    let key = require_env("ANTHROPIC_API_KEY");

    let (_home_tmp, home) = fake_polluted_home();
    let (_tmp, run) = seeded_run("h9-claude").await;

    // Clean seed = ZERO servers ⇒ the EXACTLY-seeded set is the empty set. Any
    // sentinel that reaches the loaded set would be inheritance from the polluted
    // fake $HOME — which `--bare` + `--strict-mcp-config` must defeat.
    //
    // `--bare` is set HERE, not inherited: it is OUT of the shipped `claude`
    // profile because it forces API-key auth. This test is an
    // API-key test by construction — it is `#[ignore]`d behind
    // HYLLA_TEST_HARNESS=1 + a required ANTHROPIC_API_KEY — so it opts into the
    // `--bare` path users may still opt into, and declares ApiKey auth_mode to
    // match (Subscription + `--bare` authenticates by neither path).
    let mut env = base_env(&home);
    env.insert("ANTHROPIC_API_KEY".to_string(), key);
    let shipped_claude = shipped("claude", &seeded_model("enrichment"));
    let profile = HarnessProfile {
        env,
        headless_cmd: vec!["--bare".to_string()],
        api: hylla_harness::profile::ApiConfig {
            auth_mode: hylla_harness::profile::AuthMode::ApiKey,
            key_env_var: "ANTHROPIC_API_KEY".to_string(),
            base_url: None,
        },
        config_seed: hylla_harness::profile::ConfigSeed {
            config_dir: run.claude(),
            mcp_seed: serde_json::json!({ "mcpServers": {} }),
        },
        ..shipped_claude
    };
    profile.validate().expect("profile validates");

    seed_claude_protocol(&run).await;

    // ApiKey auth_mode ⇒ the ANTHROPIC_API_KEY value rides `profile.env` and
    // there is no auth.json copy leg, so the W9-B contract call carries no spawn
    // credentials.
    let prep = ClaudeAdapter
        .prepare_with_credentials(
            &profile,
            &run,
            SMOKE_PROMPT,
            &claude_deny_set(),
            &SpawnCredentials::None,
        )
        .expect("prepare claude");
    write_seed_files(&prep);

    let outcome = SpawnEngine::new(1)
        .run(
            prep.request,
            parser_for_mode(OutputMode::ClaudeJson),
            CancellationToken::new(),
        )
        .await
        .expect("spawn claude");

    let transcript = read_transcript(&run);

    // (a) EXACTLY-seeded set: the polluted sentinel never loaded.
    let loaded = claude_loaded_servers(&transcript);
    assert!(
        !loaded.iter().any(|s| s.contains(SENTINEL)),
        "claude --bare leaked the parent-config sentinel into its loaded MCP set: {loaded:?}"
    );
    assert_eq!(
        loaded,
        Vec::<String>::new(),
        "seed was empty ⇒ loaded MCP set must be exactly empty; got {loaded:?}"
    );
    assert!(
        !transcript.contains(SENTINEL),
        "sentinel appeared in the claude transcript ⇒ parent config leaked"
    );

    // (d) smoke: clean run reaches a terminal Success result with text.
    assert_eq!(
        outcome.status,
        OutcomeStatus::Success,
        "claude smoke run status (transcript follows):\n{transcript}"
    );
    assert!(
        outcome.result_text.is_some(),
        "claude smoke run produced no terminal result text"
    );
}

// ---------------------------------------------------------------------------
// (c) + (d) codex: CODEX_HOME-isolated run sees ONLY the generated config (never
//           the sentinel-polluted parent ~/.codex); smoke parses to a RunOutcome.
// ---------------------------------------------------------------------------

/// Resolve the OPERATOR's REAL `~/.codex/auth.json` (the test process's own HOME,
/// NOT the fake polluted one the child sees) and COPY it to a throwaway temp file
/// used as the explicit [`SpawnCredentials::Subscription`] source. `None` ⇒ no
/// subscription material on this host (⇒ UNKNOWN).
///
/// This is the dev's OWN ChatGPT subscription on the dev's OWN machine (SPEC
/// §14.1: caller-supplied `auth.json` path IS the W9-B contract). Copying to a
/// temp source keeps the real credential file untouched by the run.
fn host_codex_subscription_source() -> Option<(tempfile::TempDir, Utf8PathBuf)> {
    let real_home = std::env::var("HOME").ok()?;
    let real_auth = Utf8PathBuf::from(real_home).join(".codex/auth.json");
    if !real_auth.as_std_path().exists() {
        return None;
    }
    let tmp = tempfile::tempdir().expect("auth source tempdir");
    let src = Utf8PathBuf::from_path_buf(tmp.path().join("auth.json")).expect("utf8 src");
    fs::copy(real_auth.as_std_path(), src.as_std_path()).expect("copy host auth.json");
    Some((tmp, src))
}

// ---------------------------------------------------------------------------
// (c) + (d) codex: CODEX_HOME-isolated run sees ONLY the generated config +
//           an OWNER-ONLY copy of the dev's OWN subscription auth (never the
//           sentinel-polluted parent ~/.codex). With subscription material present
//           the smoke is an ASSERTED terminal result; absent it, UNKNOWN loudly.
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "spawns real `codex`; set HYLLA_TEST_HARNESS=1, HYLLA_TEST_CODEX_MODEL (+ ~/.codex/auth.json) to run"]
async fn codex_isolated_home_sees_only_generated_config_and_smoke_runs() {
    require_harness_opt_in();

    let (_home_tmp, home) = fake_polluted_home();
    let (_tmp, run) = seeded_run("h9-codex").await;

    // W9-B/W9-G: codex Subscription auth is materialized by COPYING the caller's
    // auth.json into the isolated CODEX_HOME/auth.json (0600, copy-not-link) — the
    // sentinel-polluted parent ~/.codex is NEVER read (CODEX_HOME redirects config
    // AND auth resolution). Probe the host for the dev's own auth.json.
    let auth_source = host_codex_subscription_source();
    let credentials = match &auth_source {
        Some((_guard, src)) => SpawnCredentials::Subscription {
            auth_source: src.clone(),
        },
        None => SpawnCredentials::None,
    };

    let env = base_env(&home);
    let profile = HarnessProfile {
        env,
        config_seed: hylla_harness::profile::ConfigSeed {
            config_dir: run.codex_home(),
            mcp_seed: serde_json::json!({ "mcpServers": {} }),
        },
        ..shipped("codex", &codex_model())
    };
    profile.validate().expect("profile validates");

    // No subscription material on this host AND no api-key path for the ChatGPT
    // endpoint ⇒ this case cannot authenticate. Report UNKNOWN loudly (a bail, not
    // a silent pass) rather than run an un-authenticatable spawn.
    if auth_source.is_none() {
        panic!(
            "codex subscription auth material absent (~/.codex/auth.json not found) — this \
             live case cannot authenticate; record UNKNOWN (do NOT treat as pass/fail)"
        );
    }

    let prep = CodexAdapter
        .prepare_with_credentials(
            &profile,
            &run,
            SMOKE_PROMPT,
            &codex_deny_set(),
            &credentials,
        )
        .expect("prepare codex");
    write_seed_files(&prep);

    // Structural (c): the isolated CODEX_HOME carries ONLY our generated
    // credential-free config.toml — the sentinel-polluted parent ~/.codex is
    // unreachable.
    let generated = fs::read_to_string(run.codex_home().join("config.toml").as_std_path())
        .expect("generated codex config.toml present");
    assert!(
        !generated.contains(SENTINEL),
        "generated codex config.toml carried the parent sentinel"
    );
    // The auth.json now PRESENT under CODEX_HOME is the isolated OWNER-ONLY COPY of
    // the dev's own subscription (isolation = a copy in the run tree, never a read
    // of the parent). Assert it exists + is 0600.
    let isolated_auth = run.codex_home().join("auth.json");
    assert!(
        isolated_auth.as_std_path().exists(),
        "subscription auth.json must be copied into the isolated CODEX_HOME"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(isolated_auth.as_std_path())
            .expect("auth.json metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "isolated auth.json must be owner-only (0600)");
    }

    let outcome = SpawnEngine::new(1)
        .run(
            prep.request,
            parser_for_mode(OutputMode::CodexJsonl),
            CancellationToken::new(),
        )
        .await
        .expect("spawn codex");
    let transcript = read_transcript(&run);

    // (c) Isolation, DETERMINISTIC: codex launched under the isolated CODEX_HOME
    // (a `thread.started` line proves the generated config.toml was consumed and a
    // session opened) and the sentinel-polluted parent ~/.codex never surfaced.
    assert!(
        transcript.contains("thread.started"),
        "codex never opened a session under the isolated CODEX_HOME; transcript:\n{transcript}"
    );
    assert!(
        !transcript.contains(SENTINEL),
        "sentinel appeared in the codex transcript ⇒ parent ~/.codex leaked"
    );

    // (d) smoke, ASSERTED (subscription material present ⇒ the isolated copy MUST
    // authenticate): the run reaches a terminal Success with result text. A real
    // auth failure surfaces here as a genuine FAIL, never a masked UNKNOWN.
    assert_eq!(
        outcome.status,
        OutcomeStatus::Success,
        "codex subscription smoke did not reach Success; transcript:\n{transcript}"
    );
    assert!(
        outcome.result_text.is_some(),
        "codex subscription smoke produced no terminal result text; transcript:\n{transcript}"
    );
}

// ---------------------------------------------------------------------------
// (f) codex MCP-exec CONFIG-WIRING + isolation (DL-83 gate 1 + 3 + 4): a
//     lagom-gated codex spawn seeds the per-server
//     `default_tools_approval_mode="auto"` + `startup_timeout_sec` keys into the
//     REAL config.toml, reaches a terminal disposition on the real spawn-engine
//     path with NO #24135 auto-cancel regression, and its subscription auth.json
//     is REAPED with the run tree. NOTE: this smoke attempts no MCP tool call
//     (upstream = `sh -c exit 0`; codex lazy-loads tools via un-prompted
//     `tool_search`, DL-83 gate 2) — the auto-permit key's behavioral EFFECT is
//     proven by the out-of-band DL-83 manual repro, not by this test.
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "spawns real `codex` + the hylla gate; set HYLLA_TEST_HARNESS=1, HYLLA_TEST_CODEX_MODEL, HYLLA_TEST_HYLLA_BIN (+ ~/.codex/auth.json) to run"]
async fn codex_lagom_gated_wires_mcp_exec_config_and_reaps_auth() {
    require_harness_opt_in();

    let (_home_tmp, home) = fake_polluted_home();
    let (_tmp, run) = seeded_run("h9-codex-mcp").await;

    // Subscription material required — else UNKNOWN loudly (never a masked pass).
    let auth_source = host_codex_subscription_source();
    let Some((_auth_guard, src)) = &auth_source else {
        panic!(
            "codex subscription auth material absent (~/.codex/auth.json not found) — this \
             live MCP-exec case cannot authenticate; record UNKNOWN (do NOT treat as pass/fail)"
        );
    };
    let credentials = SpawnCredentials::Subscription {
        auth_source: src.clone(),
    };

    // A REAL lagom gate. The upstream is a `sh -c` stand-in — this exercises the
    // gate seam + auto-permit CONFIG wiring end-to-end through the real spawn
    // engine, not a live upstream tool corpus (a full forced-tool_search dispatch
    // needs a real `hylla serve` upstream + tool_search prompting, a caller/skill
    // concern per DL-83 gate 2, out of this adapter's scope).
    let base: Policy = serde_json::from_value(serde_json::json!({
        "default_presence": "keep"
    }))
    .unwrap();
    let upstream = UpstreamCommand {
        command: "sh".into(),
        args: vec!["-c".into(), "exit 0".into()],
        env: vec![],
    };
    let gate = mint_and_seed(
        &run,
        "h9-codex-mcp",
        &base,
        None,
        upstream,
        "hylla",
        &gate_program(),
    )
    .await
    .expect("mint + seed gate");

    let env = base_env(&home);
    let profile = HarnessProfile {
        env,
        config_seed: hylla_harness::profile::ConfigSeed {
            config_dir: run.codex_home(),
            mcp_seed: gate.mcp_seed.clone(),
        },
        ..shipped("codex", &codex_model())
    };
    profile.validate().expect("profile validates");

    let prep = CodexAdapter
        .prepare_with_credentials(
            &profile,
            &run,
            SMOKE_PROMPT,
            &codex_deny_set(),
            &credentials,
        )
        .expect("prepare codex gated");
    write_seed_files(&prep);

    // DL-83 gate 1+3 wiring reaches the REAL seeded config.toml (deterministic).
    let generated = fs::read_to_string(run.codex_home().join("config.toml").as_std_path())
        .expect("generated codex config.toml present");
    assert!(
        generated.contains("default_tools_approval_mode = \"auto\""),
        "gated codex config missing MCP tool-exec auto-permit (DL-83 gate 1):\n{generated}"
    );
    assert!(
        generated.contains("startup_timeout_sec = 30"),
        "gated codex config missing MCP cold-start budget (DL-83 gate 3):\n{generated}"
    );

    let isolated_auth = run.codex_home().join("auth.json");
    assert!(
        isolated_auth.as_std_path().exists(),
        "subscription auth.json must be copied into the isolated CODEX_HOME"
    );

    let outcome = SpawnEngine::new(1)
        .run(
            prep.request,
            parser_for_mode(OutputMode::CodexJsonl),
            CancellationToken::new(),
        )
        .await
        .expect("spawn codex gated");
    let transcript = read_transcript(&run);

    // Isolation: launched under the isolated CODEX_HOME (session opened).
    assert!(
        transcript.contains("thread.started"),
        "codex never opened a session under the isolated CODEX_HOME; transcript:\n{transcript}"
    );
    // DL-83 gate 1 NON-REGRESSION guard (NOT a behavioral falsifier — see below).
    // This smoke's upstream is `sh -c exit 0` and codex 0.144.6 lazy-loads MCP
    // tools via `tool_search` WITHOUT being prompted (DL-83 gate 2, a caller/skill
    // concern), so NO MCP tool call is attempted here — the auto-cancel signature
    // cannot appear regardless of the key, i.e. this assertion cannot fail for the
    // reason the message states and does NOT prove the auto-permit key's EFFECT.
    // The behavioral proof that `default_tools_approval_mode="auto"` unblocks
    // MCP execution under `exec` lives in the OUT-OF-BAND DL-83 manual repro
    // (2026-07-20), exercised by no test in this suite. What IS locked here: the
    // config-wiring (asserted above against the real seeded config.toml) plus the
    // absence of any auto-cancel regression along the real spawn-engine path.
    assert!(
        !transcript.contains("user cancelled MCP tool call"),
        "codex emitted the #24135 auto-cancel signature on the spawn-engine path; \
         transcript:\n{transcript}"
    );
    assert!(
        !transcript.contains(SENTINEL),
        "sentinel appeared in the codex transcript ⇒ parent ~/.codex leaked"
    );
    eprintln!(
        "H9 codex MCP-exec: status={:?} — auto-permit wired, no #24135 auto-cancel",
        outcome.status
    );

    // DL-83 gate 4: explicit GC reaps the isolated subscription auth.json with the
    // whole run tree — the spawn-time secret never outlives the run.
    run.gc().await.expect("gc run tree");
    assert!(
        !isolated_auth.as_std_path().exists(),
        "isolated subscription auth.json survived RunDir GC (DL-83 gate 4 reap failed)"
    );
}

// ---------------------------------------------------------------------------
// (b) + (d) omp: a FRESH isolated profile's first run inherits ZERO parent
//           ~/.claude + ~/.codex MCP servers (UB3 regression); smoke → RunOutcome.
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "spawns real `omp`; set HYLLA_TEST_HARNESS=1 (+ OPENROUTER_API_KEY) to run"]
async fn omp_first_run_inherits_zero_parent_mcp_and_smoke_runs() {
    require_harness_opt_in();

    let (_home_tmp, home) = fake_polluted_home();
    let (_tmp, run) = seeded_run("h9-omp").await;

    // Clean seed = zero servers; the workspace `.mcp.json` omp auto-inherits is
    // Hylla's own (empty) — so a first run must see none of the sentinel servers
    // sitting in the polluted ~/.claude + ~/.codex of the fake $HOME.
    let mut env = base_env(&home);
    if let Ok(k) = std::env::var("OPENROUTER_API_KEY") {
        env.insert("OPENROUTER_API_KEY".to_string(), k);
    }
    let profile = HarnessProfile {
        env,
        config_seed: hylla_harness::profile::ConfigSeed {
            config_dir: run.omp_profile(),
            mcp_seed: serde_json::json!({ "mcpServers": {} }),
        },
        ..shipped("omp", "z-ai/glm-5.3-flash@together")
    };
    profile.validate().expect("profile validates");

    // omp = ApiKey auth_mode (OpenRouter); the resolved key VALUE rides
    // profile.env, verified by the adapter — the W9-B contract call is ApiKey.
    let prep = OmpAdapter
        .prepare_with_credentials(
            &profile,
            &run,
            "List the names of every MCP server available to you, one per line. If none, reply NONE.",
            &omp_deny_set(),
            &SpawnCredentials::ApiKey,
        )
        .expect("prepare omp");
    write_seed_files(&prep);

    // The clean seed omp's dir-auto-inherit consumes carries no sentinel.
    let seeded_mcp = fs::read_to_string(run.workspace().join(".mcp.json").as_std_path())
        .expect("workspace .mcp.json seeded");
    assert!(
        !seeded_mcp.contains(SENTINEL),
        "seeded workspace .mcp.json carried the parent sentinel"
    );
    // The isolation primitive that severs parent profile state: a fresh per-run
    // `--profile hylla-<run_id>` name in the spawned argv.
    let fresh_profile = format!("hylla-{}", run.run_id());
    assert!(
        prep.request.argv.iter().any(|a| a == &fresh_profile),
        "omp argv must carry the fresh per-run profile {fresh_profile}: {:?}",
        prep.request.argv
    );

    let outcome = SpawnEngine::new(1)
        .run(
            prep.request,
            parser_for_mode(OutputMode::Text),
            CancellationToken::new(),
        )
        .await
        .expect("spawn omp");
    let transcript = read_transcript(&run);

    // (b) UB3 non-leak, DETERMINISTIC: the ONLY MCP surface omp's dir-auto-inherit
    // can consume is the clean workspace `.mcp.json` (asserted above) — the fresh
    // isolated profile (fresh OMP_PROFILE name + PI_CODING_AGENT_DIR redirected into
    // the run tree) never reads the sentinel-polluted parent ~/.claude+~/.codex. No
    // sentinel reaches the run's stdout.
    assert!(
        !transcript.contains(SENTINEL),
        "omp first run inherited the parent ~/.claude+~/.codex sentinel (UB3 regression); \
         transcript:\n{transcript}"
    );

    // (d) smoke: end-to-end model answer is UNKNOWN headless — a FRESH omp profile
    // carries no provider-key wiring for the default model (verified live
    // 2026-07-12: `No API key found for kilo`), so the run cannot complete without
    // interactive `omp --login`. Reported honestly, never asserted as Success.
    eprintln!(
        "H9 omp smoke: UNKNOWN (status={:?}) — fresh isolated profile has no provider-key \
         wiring headless; UB3 non-leak invariant (clean seed + no sentinel) PASS",
        outcome.status
    );
}

// ---------------------------------------------------------------------------
// (e) lagom-gated variant: a spawn seeded with a MINTED narrow gate exposes a
//     tool surface bounded by the minted slim projection (never the sealed base).
// ---------------------------------------------------------------------------

#[tokio::test]
#[ignore = "spawns real `claude` + the hylla gate; set HYLLA_TEST_HARNESS=1, HYLLA_TEST_HYLLA_BIN (+ ANTHROPIC_API_KEY) to run"]
async fn lagom_gated_spawn_loads_only_the_minted_server() {
    require_harness_opt_in();
    let key = require_env("ANTHROPIC_API_KEY");

    let (_home_tmp, home) = fake_polluted_home();
    let (_tmp, run) = seeded_run("h9-lagom").await;

    // Sealed base keeps only `search`; overlay narrows it further to nothing —
    // the minted slim projection. The upstream the record launches is a stand-in
    // (`sh -c` no-op) so the gate seam is exercised end-to-end without requiring a
    // live `hylla serve` upstream MCP headless.
    let base: Policy = serde_json::from_value(serde_json::json!({
        "default_presence": "drop",
        "tools": { "search": { "presence": "keep" } }
    }))
    .unwrap();
    let overlay: Policy = serde_json::from_value(serde_json::json!({
        "default_presence": "drop",
        "tools": { "search": { "presence": "drop" } }
    }))
    .unwrap();
    let upstream = UpstreamCommand {
        command: "sh".into(),
        args: vec!["-c".into(), "exit 0".into()],
        env: vec![],
    };

    let gate = mint_and_seed(
        &run,
        "h9-lagom",
        &base,
        Some(&overlay),
        upstream,
        "hylla",
        &gate_program(),
    )
    .await
    .expect("mint + seed gate");

    // The seed references ONLY the per-run minted record (never a shared base).
    let seed_str = serde_json::to_string(&gate.mcp_seed).unwrap();
    assert!(
        seed_str.contains("mint.json"),
        "seed must reference the minted record"
    );
    assert!(
        !seed_str.contains("--config"),
        "seed must not reference a shared lagom config file"
    );

    let mut env = base_env(&home);
    env.insert("ANTHROPIC_API_KEY".to_string(), key);
    let profile = HarnessProfile {
        env,
        config_seed: hylla_harness::profile::ConfigSeed {
            config_dir: run.claude(),
            mcp_seed: gate.mcp_seed.clone(),
        },
        ..shipped("claude", &seeded_model("enrichment"))
    };
    profile.validate().expect("profile validates");

    seed_claude_protocol(&run).await;

    let prep = ClaudeAdapter
        .prepare_with_credentials(
            &profile,
            &run,
            SMOKE_PROMPT,
            &claude_deny_set(),
            &SpawnCredentials::None,
        )
        .expect("prepare claude gated");
    write_seed_files(&prep);

    let outcome = SpawnEngine::new(1)
        .run(
            prep.request,
            parser_for_mode(OutputMode::ClaudeJson),
            CancellationToken::new(),
        )
        .await
        .expect("spawn gated claude");
    let transcript = read_transcript(&run);

    // The ONLY server the gated profile seeds is the minted `hylla` lagom server;
    // claude's loaded-server set must therefore be a subset of {"hylla"} and must
    // never carry the polluted parent sentinel.
    let loaded = claude_loaded_servers(&transcript);
    assert!(
        loaded.iter().all(|s| s == "hylla"),
        "gated claude loaded a server outside the minted seed: {loaded:?}"
    );
    assert!(
        !transcript.contains(SENTINEL),
        "sentinel leaked into the gated claude run ⇒ isolation failed"
    );

    // Smoke: the gated run still reaches a terminal disposition.
    assert_eq!(
        outcome.status,
        OutcomeStatus::Success,
        "gated claude smoke run did not succeed; transcript:\n{transcript}"
    );
}
