//! Live isolation acceptance (unit H9, SPEC §14.1 + §1.1.28-29) — env-gated REAL
//! external-harness spawns proving zero parent-config inheritance.
//!
//! These tests spawn the ACTUAL installed `claude` / `codex` / `omp` / `lagom`
//! binaries against per-run isolated dirs, deliberately POLLUTING a controlled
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
    ClaudeAdapter, CodexAdapter, HarnessAdapter, OmpAdapter, OutcomeStatus, OutputMode, Policy,
    PreparedSpawn, SpawnEngine, UpstreamCommand, mint_and_seed, parser_for_mode,
};
use tokio_util::sync::CancellationToken;

/// A distinctive token that appears in a parent config ONLY — if it ever surfaces
/// in a spawned harness's loaded-server set or transcript, isolation leaked.
const SENTINEL: &str = "hylla_parent_leak_sentinel_7f3a2b";

/// Flags the live harness CLIs require at spawn but the H7 defaults / H4 adapters
/// do NOT yet emit (verified live 2026-07-12, out of H9 scope to fix — surfaced to
/// orch): claude `--output-format stream-json` under `-p` errors without
/// `--verbose`; codex `exec` refuses a non-git cwd without `--skip-git-repo-check`
/// (the isolated per-run `workspace/` is never a repo). Injected here via
/// `profile.args` so the live isolation run can actually reach a stream.
const CLAUDE_STREAM_FLAG: &str = "--verbose";
const CODEX_NONGIT_FLAG: &str = "--skip-git-repo-check";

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
         (spawns the real claude/codex/omp/lagom binaries)"
    );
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

/// Materialize every credential-free [`hylla_harness::SeedFile`] a
/// [`PreparedSpawn`] carries into the seeded run tree BEFORE spawning (the caller
/// half of the adapter's two-step contract).
fn write_seed_files(prep: &PreparedSpawn) {
    for f in &prep.seed_files {
        if let Some(parent) = f.path.parent() {
            fs::create_dir_all(parent.as_std_path()).unwrap();
        }
        fs::write(f.path.as_std_path(), &f.contents).unwrap();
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

/// Read a completed run's `transcript.ndjson` verbatim (bytes → lossy UTF-8).
fn read_transcript(run: &SeededRunDir) -> String {
    let bytes = fs::read(run.transcript().as_std_path()).expect("read transcript");
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Offline replay of a claude `--output-format stream-json` transcript to recover
/// the `system/init` loaded-MCP-server set — the SPEC §14.1 isolation-verification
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
    let mut env = base_env(&home);
    env.insert("ANTHROPIC_API_KEY".to_string(), key);
    let mut args = hylla_harness::default_claude().args;
    args.insert(0, CLAUDE_STREAM_FLAG.to_string());
    let profile = HarnessProfile {
        env,
        args,
        config_seed: hylla_harness::profile::ConfigSeed {
            config_dir: run.claude(),
            mcp_seed: serde_json::json!({ "mcpServers": {} }),
        },
        ..hylla_harness::default_claude()
    };
    profile.validate().expect("profile validates");

    let prep = ClaudeAdapter
        .prepare(&profile, &run, SMOKE_PROMPT)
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

#[tokio::test]
#[ignore = "spawns real `codex`; set HYLLA_TEST_HARNESS=1 to run"]
async fn codex_isolated_home_sees_only_generated_config_and_smoke_runs() {
    require_harness_opt_in();

    let (_home_tmp, home) = fake_polluted_home();
    let (_tmp, run) = seeded_run("h9-codex").await;

    // Codex SUBSCRIPTION auth lives in the parent `~/.codex/auth.json`, which the
    // isolated CODEX_HOME deliberately does NOT carry. `OPENAI_API_KEY` (if set) is
    // injected but is NOT accepted by codex's ChatGPT-subscription websocket
    // endpoint (verified live 2026-07-12: 401 on wss://api.openai.com/v1/responses)
    // — so an end-to-end codex answer is UNKNOWN headless. The DETERMINISTIC
    // isolation invariants below stand regardless of auth.
    let mut env = base_env(&home);
    if let Ok(k) = std::env::var("OPENAI_API_KEY") {
        env.insert("OPENAI_API_KEY".to_string(), k);
    }
    let mut args = hylla_harness::default_codex().args;
    args.push(CODEX_NONGIT_FLAG.to_string());
    let profile = HarnessProfile {
        env,
        args,
        config_seed: hylla_harness::profile::ConfigSeed {
            config_dir: run.codex_home(),
            mcp_seed: serde_json::json!({ "mcpServers": {} }),
        },
        ..hylla_harness::default_codex()
    };
    profile.validate().expect("profile validates");

    let prep = CodexAdapter
        .prepare(&profile, &run, SMOKE_PROMPT)
        .expect("prepare codex");
    write_seed_files(&prep);

    // Structural (c): the ONLY config the isolated CODEX_HOME carries is our
    // generated config.toml — the sentinel-polluted parent ~/.codex is unreachable.
    let generated = fs::read_to_string(run.codex_home().join("config.toml").as_std_path())
        .expect("generated codex config.toml present");
    assert!(
        !generated.contains(SENTINEL),
        "generated codex config.toml carried the parent sentinel"
    );
    assert!(
        !run.codex_home().join("auth.json").as_std_path().exists(),
        "isolated CODEX_HOME must not carry a parent auth.json"
    );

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
    // The parser folded the real (possibly 401-degraded) stream into a RunOutcome.
    assert!(
        !outcome.events.is_empty(),
        "codex stream parsed to zero events"
    );

    // (d) smoke: end-to-end model answer is UNKNOWN headless — subscription auth is
    // in the parent ~/.codex (unavailable in isolation) and OPENAI_API_KEY 401s on
    // the ChatGPT endpoint. Reported honestly, never asserted as Success.
    eprintln!(
        "H9 codex smoke: UNKNOWN (status={:?}) — subscription auth unavailable in isolated \
         CODEX_HOME; isolation invariants (thread.started + no sentinel) PASS",
        outcome.status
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
        ..hylla_harness::default_omp()
    };
    profile.validate().expect("profile validates");

    let prep = OmpAdapter
        .prepare(&profile, &run, "List the names of every MCP server available to you, one per line. If none, reply NONE.")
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
#[ignore = "spawns real `claude`+`lagom`; set HYLLA_TEST_HARNESS=1 (+ ANTHROPIC_API_KEY) to run"]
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

    let gate = mint_and_seed(&run, "h9-lagom", &base, Some(&overlay), upstream, "hylla")
        .await
        .expect("mint + seed gate");

    // The seed references ONLY the per-run minted record (never a shared base).
    let seed_str = serde_json::to_string(&gate.mcp_seed).unwrap();
    assert!(
        seed_str.contains("mint.json"),
        "seed must reference the minted record"
    );
    assert!(
        !seed_str.contains("packaging/lagom"),
        "seed must not reference a shared packaging base"
    );

    let mut env = base_env(&home);
    env.insert("ANTHROPIC_API_KEY".to_string(), key);
    let mut args = hylla_harness::default_claude().args;
    args.insert(0, CLAUDE_STREAM_FLAG.to_string());
    let profile = HarnessProfile {
        env,
        args,
        config_seed: hylla_harness::profile::ConfigSeed {
            config_dir: run.claude(),
            mcp_seed: gate.mcp_seed.clone(),
        },
        ..hylla_harness::default_claude()
    };
    profile.validate().expect("profile validates");

    let prep = ClaudeAdapter
        .prepare(&profile, &run, SMOKE_PROMPT)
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
