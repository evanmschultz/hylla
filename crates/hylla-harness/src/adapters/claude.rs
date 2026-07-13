//! Claude Code adapter — `claude --bare -p` fully-isolated tier.
//!
//! Isolation mechanism (verified vs installed `claude 2.1.207`, `claude --help`
//! run 2026-07-12): `--bare` = "Minimal mode: skip hooks, LSP, plugin …
//! CLAUDE.md dirs" and auto-discovery (`~/.claude`, keychain/OAuth), while STILL
//! composing with `--settings`, `--mcp-config`, and `--strict-mcp-config` (all
//! three present in `claude --help` for 2.1.207; changelog v2.1.178 confirms
//! `--mcp-config`/`--strict-mcp-config` are respected under `--bare`). Auth
//! therefore comes from the `ANTHROPIC_API_KEY` value the caller resolved into
//! `profile.env` (bare skips OAuth) — never from a generated file. Ref: tillsyn
//! HANDOFF decision 7; code.claude.com/docs cli-reference + headless.
//!
//! The default profile ([`crate::defaults::default_claude`]) already carries
//! `--bare -p --output-format stream-json` in `headless_cmd`. This adapter
//! appends ONLY the path-bearing isolation flags it must generate per run:
//! `--settings <run>/claude/settings.json --mcp-config <run>/claude/mcp.json
//! --strict-mcp-config`, then user `args`, then the prompt as the final
//! positional argument (the H3 engine spawns with a null stdin, so the prompt
//! rides argv — `claude -p "<prompt>"`).

use super::support::{base_argv, mcp_servers, resolve_cwd, spawn_request};
use super::{AdapterError, HarnessAdapter, HarnessKind, PreparedSpawn, SeedFile};
use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;

/// The claude adapter (zero-sized — no per-run state; all inputs flow through
/// [`HarnessAdapter::prepare`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct ClaudeAdapter;

impl HarnessAdapter for ClaudeAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Claude
    }

    fn prepare(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
    ) -> Result<PreparedSpawn, AdapterError> {
        // Isolation gate: refuse to spawn without a clean MCP seed (null ⇒ hard
        // fail; empty map = valid zero-servers isolation).
        let servers = mcp_servers(&profile.config_seed.mcp_seed)?;

        let claude_dir = run.claude();
        let settings_path = claude_dir.join("settings.json");
        let mcp_path = claude_dir.join("mcp.json");

        // Generated settings: credential-free. `enableAllProjectMcpServers=false`
        // + `--strict-mcp-config` doubly pins the server set to `--mcp-config`
        // only. No apiKeyHelper / key value — auth is the ANTHROPIC_API_KEY env.
        let settings = serde_json::json!({
            "enableAllProjectMcpServers": false,
            "includeCoAuthoredBy": false,
        });
        // Generated MCP config: the seed's servers, normalized under mcpServers.
        let mcp = serde_json::json!({ "mcpServers": servers });

        let mut argv = base_argv(profile);
        argv.extend(
            [
                "--settings",
                settings_path.as_str(),
                "--mcp-config",
                mcp_path.as_str(),
                "--strict-mcp-config",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
        argv.extend(profile.args.iter().cloned());
        // Prompt = final positional argument.
        argv.push(prompt.to_string());

        let cwd = resolve_cwd(profile, run);
        let request = spawn_request(argv, profile.env.clone(), cwd, profile, run);

        Ok(PreparedSpawn {
            request,
            seed_files: vec![
                SeedFile {
                    path: settings_path,
                    contents: serde_json::to_string_pretty(&settings)
                        .expect("static json serializes"),
                },
                SeedFile {
                    path: mcp_path,
                    contents: serde_json::to_string_pretty(&mcp).expect("seed json serializes"),
                },
            ],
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

    const SECRET: &str = "sk-ant-super-secret-value";

    fn seeded() -> (tempfile::TempDir, SeededRunDir) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
        let seeded = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(RunDir::new(&base, "run-claude").seed())
            .expect("seed");
        (tmp, seeded)
    }

    fn profile() -> HarnessProfile {
        let mut env = BTreeMap::new();
        // The API-key VALUE lives in env (caller-resolved), NOT in any seed file.
        env.insert("ANTHROPIC_API_KEY".to_string(), SECRET.to_string());
        HarnessProfile {
            prefix: vec![],
            cmd: "claude".to_string(),
            headless_cmd: vec![
                "--bare".to_string(),
                "-p".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
            ],
            args: vec!["--model".to_string(), "claude-sonnet-5".to_string()],
            env,
            cwd: None,
            config_seed: ConfigSeed {
                config_dir: Utf8PathBuf::from("/unused/claude"),
                mcp_seed: json!({ "mcpServers": { "hylla": { "command": "lagom", "args": ["serve"] } } }),
            },
            output_mode: OutputMode::ClaudeJson,
            timeout_ms: 120_000,
            api: ApiConfig {
                auth_mode: AuthMode::ApiKey,
                key_env_var: "ANTHROPIC_API_KEY".to_string(),
                base_url: None,
            },
        }
    }

    #[test]
    fn argv_appends_only_path_bearing_flags_then_args_then_prompt() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "the-prompt")
            .unwrap();
        let cdir = run.claude();
        assert_eq!(
            prep.request.argv,
            vec![
                "claude",
                "--bare",
                "-p",
                "--output-format",
                "stream-json",
                "--settings",
                cdir.join("settings.json").as_str(),
                "--mcp-config",
                cdir.join("mcp.json").as_str(),
                "--strict-mcp-config",
                "--model",
                "claude-sonnet-5",
                "the-prompt",
            ]
        );
    }

    #[test]
    fn transcript_and_timeout_come_from_run_and_profile() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter.prepare(&profile(), &run, "hi").unwrap();
        assert_eq!(prep.request.transcript, run.transcript());
        assert_eq!(prep.request.timeout_ms, 120_000);
    }

    #[test]
    fn cwd_defaults_to_seeded_workspace() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter.prepare(&profile(), &run, "hi").unwrap();
        assert_eq!(prep.request.cwd, run.workspace());
    }

    #[test]
    fn explicit_cwd_overrides_workspace() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.cwd = Some(Utf8PathBuf::from("/somewhere/else"));
        let prep = ClaudeAdapter.prepare(&p, &run, "hi").unwrap();
        assert_eq!(prep.request.cwd, Utf8PathBuf::from("/somewhere/else"));
    }

    #[test]
    fn seed_files_are_credential_free_and_key_rides_the_env() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter.prepare(&profile(), &run, "hi").unwrap();
        assert_eq!(prep.seed_files.len(), 2);
        for f in &prep.seed_files {
            assert!(
                !f.contents.contains(SECRET),
                "seed file {} leaked a secret value",
                f.path
            );
        }
        assert_eq!(
            prep.request
                .env
                .get("ANTHROPIC_API_KEY")
                .map(String::as_str),
            Some(SECRET)
        );
    }

    #[test]
    fn mcp_seed_servers_render_into_generated_mcp_config() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter.prepare(&profile(), &run, "hi").unwrap();
        let mcp = prep
            .seed_files
            .iter()
            .find(|f| f.path.file_name() == Some("mcp.json"))
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&mcp.contents).unwrap();
        assert_eq!(v["mcpServers"]["hylla"]["command"], json!("lagom"));
    }

    #[test]
    fn null_mcp_seed_hard_fails() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.mcp_seed = serde_json::Value::Null;
        assert_eq!(
            ClaudeAdapter.prepare(&p, &run, "hi").unwrap_err(),
            AdapterError::MissingMcpSeed
        );
    }

    #[test]
    fn empty_mcp_seed_is_valid_zero_servers_isolation() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.mcp_seed = json!({ "mcpServers": {} });
        let prep = ClaudeAdapter.prepare(&p, &run, "hi").unwrap();
        let mcp = prep
            .seed_files
            .iter()
            .find(|f| f.path.file_name() == Some("mcp.json"))
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&mcp.contents).unwrap();
        assert_eq!(v["mcpServers"], json!({}));
    }

    #[test]
    fn generated_settings_snapshot_is_credential_free() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter.prepare(&profile(), &run, "hi").unwrap();
        let settings = prep
            .seed_files
            .iter()
            .find(|f| f.path.file_name() == Some("settings.json"))
            .unwrap();
        insta::assert_snapshot!("claude_settings", settings.contents);
    }
}
