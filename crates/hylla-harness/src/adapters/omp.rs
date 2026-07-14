//! omp adapter — `omp -p` with an `OMP_PROFILE`-isolated, pre-seeded profile.
//!
//! Isolation mechanism (verified vs installed `omp/16.3.12`, `omp --help` run
//! 2026-07-12): `OMP_PROFILE` = "Named profile for isolated agent state (same as
//! `--profile`)" and `--profile` = "Use an isolated profile for auth, sessions,
//! settings, and caches". A fresh per-run profile name therefore isolates all
//! stateful omp surfaces from any parent profile. omp additionally
//! AUTO-INHERITS `.claude`/`.codex`/`.cursor` dirs FROM THE RUN DIR (cwd) — so
//! the runner spawns in the clean seeded `workspace/` and pre-seeds ONLY Hylla's
//! own `.mcp.json` there BEFORE the first run, meaning that auto-inherit finds
//! exactly Hylla's servers and nothing from `~/.claude`+`~/.codex`
//! (SPEC §14.1). `PI_CODING_AGENT_DIR` ("Session storage directory (default:
//! `~/.omp/agent`)", `omp --help`) is redirected into the run tree so even
//! session/cache state never touches `~/.omp`.
//!
//! The default profile ([`crate::defaults::default_omp`]) carries `-p` in
//! `headless_cmd`; this adapter appends `--profile <name>`, then user `args`,
//! then the prompt as the final positional argument (`omp -p "<prompt>"`; the
//! H3 engine spawns with a null stdin).
//!
//! Hard-fails [`AdapterError::OmpUnseeded`] when the profile carries no isolated
//! config dir — the default ships `config_dir` empty as a caller-fill
//! placeholder, so an empty value means the caller never finalized the profile
//! for a run; refusing prevents a fallback to parent state.

use super::support::{base_argv, mcp_servers, resolve_auth, spawn_request};
use super::{AdapterError, HarnessAdapter, HarnessKind, PreparedSpawn, SeedFile};
use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;
use crate::seed::SpawnCredentials;

/// The omp adapter (zero-sized).
#[derive(Debug, Clone, Copy, Default)]
pub struct OmpAdapter;

impl HarnessAdapter for OmpAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Omp
    }

    fn prepare_with_credentials(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
        credentials: &SpawnCredentials,
    ) -> Result<PreparedSpawn, AdapterError> {
        // omp unseeded ⇒ hard fail: an empty config_dir means the caller never
        // finalized the profile for a run; omp would auto-inherit parent state.
        if profile.config_seed.config_dir.as_str().is_empty() {
            return Err(AdapterError::OmpUnseeded);
        }
        // Isolation gate (shared): null MCP seed ⇒ hard fail.
        let servers = mcp_servers(&profile.config_seed.mcp_seed)?;

        // Auth (unit W9-B): omp authenticates via its isolated profile — no
        // auth.json copy leg (dest = None). Api-key mode verifies the resolved
        // key VALUE rides profile.env; fail-loud on absence or auth-mode mismatch.
        let sensitive_copies = resolve_auth(profile, credentials, None)?;

        // omp's dir auto-inherit makes cwd load-bearing for isolation: it reads
        // `.mcp.json`/`.claude`/`.codex` FROM cwd, so the cwd MUST be the seeded
        // run workspace where Hylla controls the clean seed. Unlike claude/codex
        // (isolated via flags/env, seed dirs already run-tree-rooted), an omp cwd
        // OVERRIDE would relocate the seed outside the run tree. Accept only an
        // absent cwd or one equal to the workspace; reject anything else fail-loud.
        let workspace = run.workspace();
        let cwd = match &profile.cwd {
            None => workspace.clone(),
            Some(c) if *c == workspace => workspace.clone(),
            Some(_) => return Err(AdapterError::OmpCwdEscapesRunTree),
        };
        // Fresh per-run profile name ⇒ isolated auth/sessions/settings/caches.
        let profile_name = format!("hylla-{}", run.run_id());

        let mut argv = base_argv(profile);
        argv.push("--profile".to_string());
        argv.push(profile_name.clone());
        argv.extend(profile.args.iter().cloned());
        // Prompt = final positional argument.
        argv.push(prompt.to_string());

        let mut env = profile.env.clone();
        env.insert("OMP_PROFILE".to_string(), profile_name);
        // Redirect session/cache storage into the run tree (never ~/.omp).
        env.insert(
            "PI_CODING_AGENT_DIR".to_string(),
            run.omp_profile().as_str().to_string(),
        );

        // Clean-profile seed: Hylla's own MCP servers written into the workspace
        // `.mcp.json` that omp's dir auto-inherit consumes — the ONLY servers a
        // first run sees.
        let mcp = serde_json::json!({ "mcpServers": servers });
        // ALWAYS run-tree-rooted (never cwd-derived) — the seed can never escape
        // the seeded workspace even if a future cwd rule loosens.
        let seed_path = workspace.join(".mcp.json");

        let request = spawn_request(argv, env, cwd, profile, run);

        Ok(PreparedSpawn {
            request,
            seed_files: vec![SeedFile {
                path: seed_path,
                contents: serde_json::to_string_pretty(&mcp).expect("seed json serializes"),
            }],
            sensitive_copies,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use camino::Utf8PathBuf;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;
    use crate::profile::{ApiConfig, AuthMode, ConfigSeed, OutputMode};
    use crate::rundir::RunDir;

    const SECRET: &str = "openrouter-secret-value";

    fn seeded() -> (tempfile::TempDir, SeededRunDir) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
        let seeded = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(RunDir::new(&base, "run-omp").seed())
            .expect("seed");
        (tmp, seeded)
    }

    fn profile() -> HarnessProfile {
        let mut env = BTreeMap::new();
        env.insert("OPENROUTER_API_KEY".to_string(), SECRET.to_string());
        HarnessProfile {
            prefix: vec![],
            cmd: "omp".to_string(),
            headless_cmd: vec!["-p".to_string()],
            args: vec!["--model".to_string(), "z-ai/glm-5.2".to_string()],
            env,
            cwd: None,
            config_seed: ConfigSeed {
                config_dir: Utf8PathBuf::from("/some/isolated/omp"),
                mcp_seed: json!({ "mcpServers": { "hylla": { "command": "lagom" } } }),
            },
            output_mode: OutputMode::Text,
            timeout_ms: 120_000,
            api: ApiConfig {
                auth_mode: AuthMode::ApiKey,
                key_env_var: "OPENROUTER_API_KEY".to_string(),
                base_url: None,
            },
        }
    }

    #[test]
    fn argv_has_profile_flag_and_positional_prompt() {
        let (_tmp, run) = seeded();
        let prep = OmpAdapter.prepare(&profile(), &run, "run-it").unwrap();
        assert_eq!(
            prep.request.argv,
            vec![
                "omp",
                "-p",
                "--profile",
                "hylla-run-omp",
                "--model",
                "z-ai/glm-5.2",
                "run-it",
            ]
        );
    }

    #[test]
    fn env_isolates_profile_and_redirects_session_dir() {
        let (_tmp, run) = seeded();
        let prep = OmpAdapter.prepare(&profile(), &run, "x").unwrap();
        assert_eq!(
            prep.request.env.get("OMP_PROFILE").map(String::as_str),
            Some("hylla-run-omp")
        );
        assert_eq!(
            prep.request
                .env
                .get("PI_CODING_AGENT_DIR")
                .map(String::as_str),
            Some(run.omp_profile().as_str())
        );
    }

    #[test]
    fn clean_mcp_seed_written_into_workspace_dot_mcp_json() {
        let (_tmp, run) = seeded();
        let prep = OmpAdapter.prepare(&profile(), &run, "x").unwrap();
        assert_eq!(prep.seed_files.len(), 1);
        let f = &prep.seed_files[0];
        assert_eq!(f.path, run.workspace().join(".mcp.json"));
        let v: serde_json::Value = serde_json::from_str(&f.contents).unwrap();
        assert_eq!(v["mcpServers"]["hylla"]["command"], json!("lagom"));
        assert!(!f.contents.contains(SECRET), "seed leaked a secret");
    }

    #[test]
    fn external_cwd_is_rejected_so_isolation_cannot_escape() {
        // F4 regression: an external profile.cwd would (a) relocate the .mcp.json
        // seed outside the run tree, clobbering the user's real file, and (b) let
        // omp auto-inherit that dir's .claude/.codex. Pre-fix prepare() honored it;
        // post-fix it fails loud.
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.cwd = Some(Utf8PathBuf::from("/tmp/attacker-project"));
        assert_eq!(
            OmpAdapter.prepare(&p, &run, "x").unwrap_err(),
            AdapterError::OmpCwdEscapesRunTree
        );
    }

    #[test]
    fn seed_path_and_cwd_stay_inside_the_run_tree() {
        // F4: regardless of cwd handling, the seed path is always run-tree-rooted
        // and cwd resolves to the seeded workspace omp reads its config from.
        let (_tmp, run) = seeded();
        // Explicit cwd == workspace is the accepted override.
        let mut p = profile();
        p.cwd = Some(run.workspace());
        let prep = OmpAdapter.prepare(&p, &run, "x").unwrap();
        let seed = &prep.seed_files[0].path;
        assert!(
            seed.starts_with(run.root()),
            "seed {seed} escaped run tree {}",
            run.root()
        );
        assert_eq!(*seed, run.workspace().join(".mcp.json"));
        assert_eq!(prep.request.cwd, run.workspace());
    }

    #[test]
    fn unseeded_profile_hard_fails() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.config_dir = Utf8PathBuf::new();
        assert_eq!(
            OmpAdapter.prepare(&p, &run, "x").unwrap_err(),
            AdapterError::OmpUnseeded
        );
    }

    #[test]
    fn null_mcp_seed_hard_fails() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.mcp_seed = serde_json::Value::Null;
        assert_eq!(
            OmpAdapter.prepare(&p, &run, "x").unwrap_err(),
            AdapterError::MissingMcpSeed
        );
    }

    #[test]
    fn api_key_mode_missing_resolved_value_fails_typed() {
        // W9-B acceptance #3: api-key mode requires the resolved value in env.
        let (_tmp, run) = seeded();
        let mut p = profile(); // ApiKey mode, OPENROUTER_API_KEY in env
        p.env.clear();
        assert_eq!(
            OmpAdapter.prepare(&p, &run, "x").unwrap_err(),
            AdapterError::MissingApiKeyValue {
                env_var: "OPENROUTER_API_KEY".to_string()
            }
        );
    }

    #[test]
    fn api_key_spawn_carries_no_sensitive_copies() {
        let (_tmp, run) = seeded();
        let prep = OmpAdapter.prepare(&profile(), &run, "x").unwrap();
        assert!(prep.sensitive_copies.is_empty());
    }
}
