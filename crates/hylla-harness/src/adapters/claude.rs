//! Claude Code adapter — per-run generated `--settings` / `--mcp-config` tier.
//!
//! The default profile ([`crate::defaults::default_claude`]) carries
//! `-p --output-format stream-json --verbose` in `headless_cmd` (`--verbose` is
//! REQUIRED by `--output-format stream-json` under `-p`, else the CLI errors
//! before streaming). After it this adapter appends, in order: the route's
//! DECLARED floor (`args`, then `--allowed-tools <allow…>`), the path-bearing
//! isolation flags it generates per run — `--settings <run>/claude/settings.json
//! --mcp-config <run>/claude/mcp.json --strict-mcp-config` — then user `args`,
//! then the prompt as the final positional argument (the H3 engine spawns with a
//! null stdin, so the prompt rides argv — `claude -p "<prompt>"`).
//!
//! WHAT THE SHIPPED FLOOR BUYS (`packaging/lagom/deny/claude-default.toml`,
//! measured against a real `claude 2.1.278` spawn on subscription auth, with a
//! fake `$HOME` and cwd planting a hook, a skill and `CLAUDE.md` at user AND
//! project scope, plus an auto-memory file):
//! - `--setting-sources ""` — no user/project/local settings file is read, so
//!   no planted hook fires, no planted skill or `CLAUDE.md` loads. `--settings`
//!   alone would not do this: it loads ADDITIONAL settings over the files.
//! - `settings.autoMemoryEnabled = false` — the one source `--setting-sources`
//!   leaves on: without it the planted memory file reached the model.
//! - `--disable-slash-commands` — no skill at all, bundled ones included.
//! - `--tools ""` — no builtin tool at all; MCP tools are unaffected.
//! - `--permission-mode dontAsk` + `--allowed-tools mcp__hylla__*` — the lagom
//!   server's tools run unasked and anything unlisted is refused; with the
//!   allowlist dropped the same MCP call was refused.
//!
//! `--bare` would suppress most of this in one flag but forces API-key auth, and
//! the claude default is OAuth/subscription (`defaults.rs`). A user wanting it,
//! or a thinner floor, declares so — this adapter stamps whatever it is handed.

use super::support::{base_argv, mcp_servers, resolve_auth, resolve_cwd, spawn_request};
use super::{AdapterError, HarnessAdapter, HarnessKind, PreparedSpawn, SeedFile};
use crate::deny::BuiltinDenySet;
use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;
use crate::seed::SpawnCredentials;

/// The claude adapter (zero-sized — no per-run state; all inputs flow through
/// [`HarnessAdapter::prepare_with_credentials`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct ClaudeAdapter;

impl HarnessAdapter for ClaudeAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Claude
    }

    fn prepare_with_credentials(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
        deny: &BuiltinDenySet,
        credentials: &SpawnCredentials,
    ) -> Result<PreparedSpawn, AdapterError> {
        // Isolation gate: refuse to spawn without a clean MCP seed (null ⇒ hard
        // fail; empty map = valid zero-servers isolation).
        let servers = mcp_servers(&profile.config_seed.mcp_seed)?;

        // Auth (unit W9-B): Subscription rides claude's OWN OAuth/keychain
        // session — nothing for Hylla to materialize, hence no auth.json copy leg
        // (dest = None, unlike codex). ApiKey rides the ANTHROPIC_API_KEY value in
        // profile.env (presence verified here). Fail-loud on an absent key value
        // or an auth-mode/credential mismatch.
        let sensitive_copies = resolve_auth(profile, credentials, None)?;

        let claude_dir = run.claude();
        let settings_path = claude_dir.join("settings.json");
        let mcp_path = claude_dir.join("mcp.json");

        // Generated settings: credential-free. `enableAllProjectMcpServers=false`
        // + `--strict-mcp-config` doubly pins the server set to `--mcp-config`
        // only. No apiKeyHelper / key value — auth is the ANTHROPIC_API_KEY env.
        //
        // `permissions.deny` = the ROUTE'S DECLARED deny set (DL-304 item 1),
        // stamped verbatim. Nothing is added here: which tools a spawned agent
        // loses is the user's declaration, and the shipped default lives in the
        // editable asset its `deny_set_ref` names.
        //
        // WHAT THIS BUYS, at the limit it actually holds (DL-197). Claude Code
        // REMOVES a bare-name denied tool from the model's context entirely, so
        // this route buys CONTEXT MINIMALITY and not merely refusal — unlike the
        // omp adapter's approval-gate deny (code.claude.com/docs permissions,
        // "Manage permissions"). A SCOPED rule like `Bash(rm *)` leaves the tool
        // advertised, so an entry must stay a BARE NAME to get the removal.
        //
        // It is still NOT a capability boundary — that is the lagom seal plus
        // pinned arguments. A DENYLIST cannot be complete over a builtin set that
        // changes between CLI versions, which is why the floor's other half
        // exists: the declared `args` and `allow` below.
        //
        // Denying `Bash` at all is denying it WHOLE: shell-write vectors
        // (`cat >`, `tee`, `sed -i`, `perl -pi`, `cp`) bypass file-tool denies
        // (DL-60 fork 6), so a pattern allowlist is unsound. It stays denied even
        // under `dontAsk`, which still runs read-only shell commands unasked.
        let mut settings = serde_json::json!({
            "enableAllProjectMcpServers": false,
            "includeCoAuthoredBy": false,
            "permissions": {
                "deny": deny.as_slice(),
            },
        });
        // Declared settings keys (e.g. `autoMemoryEnabled = false`, which no
        // launch flag reaches) join the generated file. A key the adapter already
        // writes is refused: precedence either way would silently drop one side.
        let generated = settings
            .as_object_mut()
            .expect("the generated settings literal is an object");
        for (key, value) in deny.settings() {
            if generated.contains_key(key) {
                return Err(AdapterError::FloorSettingsCollision {
                    kind: HarnessKind::Claude,
                    key: key.clone(),
                });
            }
            generated.insert(key.clone(), value.clone());
        }
        // Generated MCP config: the seed's servers, normalized under mcpServers.
        let mcp = serde_json::json!({ "mcpServers": servers });

        let mut argv = base_argv(profile);
        // The declared floor goes BEFORE `--settings`. Several claude flags are
        // variadic (`--tools`, `--allowed-tools`, `--mcp-config`) and swallow
        // every following non-flag argument; placed last they would eat the
        // prompt. `--settings` is single-valued and always follows, so it ends
        // whichever variadic the declaration closes on.
        argv.extend(deny.args().iter().cloned());
        if !deny.allow().is_empty() {
            argv.push("--allowed-tools".to_string());
            argv.extend(deny.allow().iter().cloned());
        }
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

    const SECRET: &str = "sk-ant-super-secret-value";

    /// The set these tests hand the adapter. Mirrors `packaging/lagom/deny/claude-default.toml`
    /// so the generated-settings snapshot stays the shipped shape; the adapter itself compiles no
    /// deny value, and that the ASSET is what a real route resolves is locked in
    /// `hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs`, not here.
    fn deny_set() -> BuiltinDenySet {
        BuiltinDenySet::new(
            [
                "Bash",
                "Read",
                "Edit",
                "Write",
                "NotebookEdit",
                "Glob",
                "Grep",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        )
    }

    /// A floor declaring every field, with values no default could produce, so an adapter
    /// that stamped a compiled floor instead of this one fails.
    fn declared_floor() -> BuiltinDenySet {
        let mut settings = serde_json::Map::new();
        settings.insert("autoMemoryEnabled".to_string(), json!(false));
        crate::deny::DenySetDocument {
            deny: vec!["Bash".to_string()],
            allow: vec!["mcp__hylla__*".to_string(), "mcp__hylla__extra".to_string()],
            args: vec![
                "--permission-mode".to_string(),
                "dontAsk".to_string(),
                "--tools".to_string(),
                String::new(),
            ],
            settings,
        }
        .into()
    }

    fn settings_json(prep: &PreparedSpawn) -> serde_json::Value {
        let f = prep
            .seed_files
            .iter()
            .find(|f| f.path.file_name() == Some("settings.json"))
            .unwrap();
        serde_json::from_str(&f.contents).unwrap()
    }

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
            .prepare(&profile(), &run, "the-prompt", &deny_set())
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
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &deny_set())
            .unwrap();
        assert_eq!(prep.request.transcript, run.transcript());
        assert_eq!(prep.request.timeout_ms, 120_000);
    }

    #[test]
    fn cwd_defaults_to_seeded_workspace() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &deny_set())
            .unwrap();
        assert_eq!(prep.request.cwd, run.workspace());
    }

    #[test]
    fn explicit_cwd_overrides_workspace() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.cwd = Some(Utf8PathBuf::from("/somewhere/else"));
        let prep = ClaudeAdapter.prepare(&p, &run, "hi", &deny_set()).unwrap();
        assert_eq!(prep.request.cwd, Utf8PathBuf::from("/somewhere/else"));
    }

    #[test]
    fn seed_files_are_credential_free_and_key_rides_the_env() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &deny_set())
            .unwrap();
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
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &deny_set())
            .unwrap();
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
            ClaudeAdapter
                .prepare(&p, &run, "hi", &deny_set())
                .unwrap_err(),
            AdapterError::MissingMcpSeed
        );
    }

    #[test]
    fn empty_mcp_seed_is_valid_zero_servers_isolation() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.mcp_seed = json!({ "mcpServers": {} });
        let prep = ClaudeAdapter.prepare(&p, &run, "hi", &deny_set()).unwrap();
        let mcp = prep
            .seed_files
            .iter()
            .find(|f| f.path.file_name() == Some("mcp.json"))
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&mcp.contents).unwrap();
        assert_eq!(v["mcpServers"], json!({}));
    }

    #[test]
    fn api_key_mode_missing_resolved_value_fails_typed() {
        // W9-B acceptance #3: api-key mode requires the resolved value in env.
        let (_tmp, run) = seeded();
        let mut p = profile(); // ApiKey mode, ANTHROPIC_API_KEY in env
        p.env.clear();
        assert_eq!(
            ClaudeAdapter
                .prepare(&p, &run, "hi", &deny_set())
                .unwrap_err(),
            AdapterError::MissingApiKeyValue {
                env_var: "ANTHROPIC_API_KEY".to_string()
            }
        );
    }

    #[test]
    fn api_key_mode_rejects_subscription_credentials() {
        let (_tmp, run) = seeded();
        let creds = crate::seed::SpawnCredentials::Subscription {
            auth_source: Utf8PathBuf::from("/x/auth.json"),
        };
        assert_eq!(
            ClaudeAdapter
                .prepare_with_credentials(&profile(), &run, "hi", &deny_set(), &creds)
                .unwrap_err(),
            AdapterError::AuthModeMismatch
        );
    }

    #[test]
    fn none_auth_mode_rejects_supplied_credentials_instead_of_discarding() {
        // A `None`-auth profile handed a credential is a caller bug — must fail
        // loud, not silently accept-and-discard the supplied credential.
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.api.auth_mode = AuthMode::None;

        let sub_creds = crate::seed::SpawnCredentials::Subscription {
            auth_source: Utf8PathBuf::from("/x/auth.json"),
        };
        assert_eq!(
            ClaudeAdapter
                .prepare_with_credentials(&p, &run, "hi", &deny_set(), &sub_creds)
                .unwrap_err(),
            AdapterError::AuthModeMismatch
        );
        assert_eq!(
            ClaudeAdapter
                .prepare_with_credentials(
                    &p,
                    &run,
                    "hi",
                    &deny_set(),
                    &crate::seed::SpawnCredentials::ApiKey
                )
                .unwrap_err(),
            AdapterError::AuthModeMismatch
        );
        // `SpawnCredentials::None` against `AuthMode::None` still succeeds.
        assert!(ClaudeAdapter.prepare(&p, &run, "hi", &deny_set()).is_ok());
    }

    #[test]
    fn generated_settings_default_denies_all_builtin_file_tools_and_bash() {
        // SPEC §1.1.29 default-deny: the generated profile must bar every builtin
        // file tool AND Bash whole (DL-60 fork 6 — shell-write vectors bypass
        // file-tool denies). Assert the EXACT deny list, not a superset.
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &deny_set())
            .unwrap();
        let settings = prep
            .seed_files
            .iter()
            .find(|f| f.path.file_name() == Some("settings.json"))
            .unwrap();
        let v: serde_json::Value = serde_json::from_str(&settings.contents).unwrap();
        assert_eq!(
            v["permissions"]["deny"],
            json!([
                "Bash",
                "Read",
                "Edit",
                "Write",
                "NotebookEdit",
                "Glob",
                "Grep"
            ]),
            "default profile must deny Bash + all builtin file tools exactly"
        );
    }

    /// THE ORACLE: the declared floor reaches argv verbatim — launch flags, then the allowlist —
    /// and sits BEFORE `--settings`, so a variadic flag the declaration ends on (`--tools ""`,
    /// `--allowed-tools …`) is closed by an option and can never swallow the prompt.
    #[test]
    fn declared_floor_reaches_argv_before_the_generated_flags() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "the-prompt", &declared_floor())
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
                "--permission-mode",
                "dontAsk",
                "--tools",
                "",
                "--allowed-tools",
                "mcp__hylla__*",
                "mcp__hylla__extra",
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

    /// An empty allowlist emits no `--allowed-tools` at all: the flag is variadic and takes at
    /// least one value, and an empty list already means "nothing runs unasked".
    #[test]
    fn empty_allowlist_emits_no_allowed_tools_flag() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &deny_set())
            .unwrap();
        assert!(
            !prep.request.argv.iter().any(|a| a == "--allowed-tools"),
            "{:?}",
            prep.request.argv
        );
    }

    /// Declared settings keys join the generated file beside the adapter's own.
    #[test]
    fn declared_settings_keys_join_the_generated_settings() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &declared_floor())
            .unwrap();
        let v = settings_json(&prep);
        assert_eq!(v["autoMemoryEnabled"], json!(false));
        assert_eq!(v["permissions"]["deny"], json!(["Bash"]));
        assert_eq!(v["enableAllProjectMcpServers"], json!(false));
    }

    /// A declared key the adapter also writes is refused by name — never resolved by
    /// precedence, which would silently drop the declared deny list or the declared value.
    #[test]
    fn declared_settings_key_colliding_with_a_generated_key_refuses() {
        let (_tmp, run) = seeded();
        let mut settings = serde_json::Map::new();
        settings.insert("permissions".to_string(), json!({ "allow": ["Bash"] }));
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: vec!["Bash".to_string()],
            allow: Vec::new(),
            args: Vec::new(),
            settings,
        }
        .into();
        assert_eq!(
            ClaudeAdapter
                .prepare(&profile(), &run, "hi", &floor)
                .unwrap_err(),
            AdapterError::FloorSettingsCollision {
                kind: HarnessKind::Claude,
                key: "permissions".to_string(),
            }
        );
    }

    #[test]
    fn generated_settings_snapshot_is_credential_free() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &deny_set())
            .unwrap();
        let settings = prep
            .seed_files
            .iter()
            .find(|f| f.path.file_name() == Some("settings.json"))
            .unwrap();
        insta::assert_snapshot!("claude_settings", settings.contents);
    }
}
