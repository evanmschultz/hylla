//! Codex CLI adapter — `codex exec` with `CODEX_HOME`-isolated config.
//!
//! Isolation mechanism (verified vs installed `codex-cli 0.144.6`; config-key
//! validity via a REAL `CODEX_HOME=<iso> codex --strict-config exec
//! --skip-git-repo-check <prompt>` — NOT `exec --help`, which skips config parse
//! and accepts garbage keys with exit=0 — run 2026-07-20; base isolation
//! unchanged since 0.144.1 2026-07-12): a fresh `CODEX_HOME=<run>/codex-home`
//! env points codex at a generated `config.toml` (codex loads
//! `$CODEX_HOME/config.toml`; auth also resolves under `CODEX_HOME`), so zero
//! parent `~/.codex` state is inherited. MCP servers land as `[mcp_servers.*]`
//! tables in that generated config. `codex exec --help` (0.144.1) confirms:
//! `--json` (JSONL events), `--output-schema <FILE>`, `-c key=value`,
//! `-C/--cd <DIR>`, `--sandbox`, `--dangerously-bypass-approvals-and-sandbox`,
//! `--ignore-user-config`. The default profile
//! ([`crate::defaults::default_codex`]) already carries `exec --json` in
//! `headless_cmd`; the engine sets the child cwd, so this adapter adds no `-C`.
//!
//! ## Known codex bugs handled
//!
//! - **#15451** — `--json` + `--output-schema` emit BROKEN output while MCP
//!   servers are active. If the profile requests a schema (`--output-schema` in
//!   `args`) AND `mcp_seed` carries ≥1 server,
//!   [`prepare`](CodexAdapter::prepare) returns
//!   [`AdapterError::CodexSchemaWithMcp`] (fail-loud, not a silently-corrupt
//!   run). Ref: <https://github.com/openai/codex/issues/15451>. GUARD KEPT: the
//!   DL-83 live repro (2026-07-20) reported schema-conforming `--output-schema`
//!   output WITH MCP active, which HINTS #15451 is fixed at 0.144.6 — but DL-83
//!   scoped only #24135, so relaxing this fail-loud is a separate ruling
//!   (flagged UNKNOWN, do not silently drop a guard). Re-verify before relaxing.
//! - **#24135** — MCP tool calls are auto-CANCELLED in `exec` because the
//!   approval prompt cannot be answered (stdin closed). FIXED-as-configurable at
//!   0.144.6 (DL-83, live-verified 2026-07-20): `approval_policy = "never"` alone
//!   is NOT enough — it still auto-cancels MCP calls ("user cancelled MCP tool
//!   call"). The working mitigation WITHOUT dropping the OS sandbox is the
//!   per-server `default_tools_approval_mode = "auto"` key ([`render_config_toml`]),
//!   which auto-permits the (lagom-gated) tools unattended while
//!   `sandbox_mode = "read-only"` + the tmp-dir + lagom containment stay in force
//!   (INV-200, INV-201). We still do NOT use
//!   `--dangerously-bypass-approvals-and-sandbox` (would forfeit the sandbox).
//!   NOTE (DL-83 gate 2): codex 0.144.6 lazy-loads MCP tools via `tool_search` —
//!   tools are NOT auto-injected; the agent must be PROMPTED to search. That
//!   prompt is a caller/skill concern (§6.14 usage skills, hylla-llm prompt
//!   registry), NOT this adapter's — the adapter only guarantees the tools are
//!   REACHABLE + auto-permitted. Ref:
//!   <https://github.com/openai/codex/issues/24135>.
//!
//! ## Default-deny profile (SPEC §1.1.29, DL-61)
//!
//! The generated `config.toml` pins `sandbox_mode = "read-only"` (OS sandbox
//! denies ALL writes + shell-write vectors structurally) plus
//! `[features] shell_tool=false, unified_exec=false` (drops the exec/shell tool
//! surfaces) so the agent reaches code ONLY via the gated GDD MCP. MCP server
//! tables are NEVER stripped. The `allowed_permission_profiles` requirements.toml
//! pin is deliberately omitted — DISPROVEN as CODEX_HOME-deliverable at
//! rust-v0.144.6; see [`render_config_toml`] for the source-verified rationale.
//!
//! Generated argv (after `prefix ++ cmd ++ headless_cmd`, e.g. `codex exec
//! --json --skip-git-repo-check`): `++ args ++ <prompt>` (prompt = final
//! positional; `codex exec` reads its prompt from argv). `CODEX_HOME` is injected
//! into the env. `--skip-git-repo-check` rides the H7 default `headless_cmd`
//! (unit W9-B) — the isolated per-run `workspace/` is never a git repo, so
//! `codex exec` would otherwise refuse to launch.
//!
//! ## Auth (unit W9-B)
//!
//! Subscription (ChatGPT) auth: the caller supplies an explicit `auth.json`
//! SOURCE via [`SpawnCredentials::Subscription`](crate::seed::SpawnCredentials);
//! [`prepare_with_credentials`](CodexAdapter::prepare_with_credentials) emits a
//! [`SensitiveCopy`](crate::seed::SensitiveCopy) into `CODEX_HOME/auth.json`
//! (0600, copy-not-link — token-refresh writes stay in the run tree, never mutate
//! the parent). NO ambient `$HOME` lookup. Api-key mode instead verifies the
//! resolved key VALUE rides `profile.env`. The AUTH credential never enters the
//! generated `config.toml`.
//!
//! That is a claim about AUTH only. [`render_config_toml`] renders the caller's
//! `mcp_seed` env tables into `[mcp_servers.*.env]` VERBATIM, so a value
//! declared THERE does reach the file. Nothing in this pure, caller-driven
//! adapter can tell a variable name from a pasted secret; the refusal lives at
//! the `hylla-settings` persistence boundary (`reject_env_values`), so a seed
//! that came from a stored profile cannot carry one. A hand-built seed handed
//! straight to the `pub` [`HarnessAdapter::prepare`] bypasses that boundary.

use serde_json::{Map, Value};

use super::support::{base_argv, mcp_servers, resolve_auth, resolve_cwd, spawn_request};
use super::{AdapterError, HarnessAdapter, HarnessKind, PreparedSpawn, SeedFile};
use crate::deny::BuiltinDenySet;
use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;
use crate::seed::SpawnCredentials;

/// MCP-server cold-start budget (seconds) seeded per `[mcp_servers.*]` table
/// (DL-83 gate 3). Overrides codex's 10s default with generous headroom so a slow
/// handshake never trips the init window; a constant (no pre-warm machinery) since
/// Hylla's native lagom binary is low-risk.
const MCP_STARTUP_TIMEOUT_SEC: u32 = 30;

/// The codex adapter (zero-sized).
#[derive(Debug, Clone, Copy, Default)]
pub struct CodexAdapter;

impl HarnessAdapter for CodexAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Codex
    }

    fn prepare_with_credentials(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
        deny: &BuiltinDenySet,
        credentials: &SpawnCredentials,
    ) -> Result<PreparedSpawn, AdapterError> {
        // codex exposes NO per-tool deny surface: the shipped containment is an
        // OS sandbox plus whole-FEATURE switches (`shell_tool`, `unified_exec`),
        // and there is no `tools.<name> = deny` key to stamp a declared list
        // into. Accepting the declaration and rendering nothing would report a
        // tool policy nobody enforces, so a non-empty set is refused by name
        // (DL-197). An EMPTY declaration is honoured exactly — it asks for no
        // per-tool denial, which is what this adapter applies.
        if !deny.is_empty() {
            return Err(AdapterError::DenySetUnsupported {
                kind: HarnessKind::Codex,
                declared: deny.as_slice().to_vec(),
            });
        }
        if let Some(field) = deny.first_non_deny_field() {
            return Err(AdapterError::FloorFieldUnsupported {
                kind: HarnessKind::Codex,
                field,
            });
        }
        let servers = mcp_servers(&profile.config_seed.mcp_seed)?;

        // codex #15451: --output-schema is broken with active MCP servers.
        let requests_schema = profile.args.iter().any(|a| a == "--output-schema");
        if requests_schema && !servers.is_empty() {
            return Err(AdapterError::CodexSchemaWithMcp);
        }

        let codex_home = run.codex_home();
        let config_path = codex_home.join("config.toml");

        // Auth (unit W9-B): subscription ⇒ copy the caller-supplied auth.json into
        // the isolated CODEX_HOME/auth.json (0600, copy-not-link); api-key ⇒ verify
        // the resolved value rides profile.env. Fail-loud on any mismatch. The copy
        // is a SENSITIVE_COPY, NEVER a SeedFile — codex still writes ONLY its
        // credential-free config.toml as a seed file.
        let sensitive_copies =
            resolve_auth(profile, credentials, Some(codex_home.join("auth.json")))?;

        let cwd = resolve_cwd(profile, run);

        let mut argv = base_argv(profile);
        argv.extend(profile.args.iter().cloned());
        // Prompt = final positional argument (codex exec reads it from argv).
        argv.push(prompt.to_string());

        // Inject CODEX_HOME on top of the caller-resolved env (which may carry
        // the CODEX_API_KEY value — that stays in env, never in the config file).
        let mut env = profile.env.clone();
        env.insert("CODEX_HOME".to_string(), codex_home.as_str().to_string());

        let request = spawn_request(argv, env, cwd, profile, run);

        Ok(PreparedSpawn {
            request,
            seed_files: vec![SeedFile {
                path: config_path,
                contents: render_config_toml(&servers),
            }],
            sensitive_copies,
        })
    }
}

/// Render the generated `$CODEX_HOME/config.toml` = the codex default-deny
/// profile (SPEC §1.1.29, DL-61). Emits, in TOML key-order (scalars → tables):
///
/// - `approval_policy = "never"` — #24135 mitigation (unattended MCP; stdin is
///   closed in `exec`).
/// - `sandbox_mode = "read-only"` — THE enforcement leg: the OS sandbox denies
///   ALL writes + shell-write vectors structurally, so no pattern allowlist is
///   needed (mirrors the claude Bash-whole deny rationale, DL-60 fork 6).
///   Verified `SandboxMode::ReadOnly` ⇒ `"read-only"` at codex rust-v0.144.6
///   (protocol/src/config_types.rs:87 `#[serde(rename="read-only")]`).
/// - `[features] shell_tool=false, unified_exec=false` — belt-and-suspenders:
///   drops the exec/shell tool surfaces so the agent reaches code ONLY via the
///   gated GDD MCP. Verified canonical feature toggle keys at rust-v0.144.6
///   (features/src/lib.rs:807/819; `FeaturesToml` flattens `BTreeMap<String,bool>`).
/// - one `[mcp_servers."<name>"]` table per seeded server — deny NEVER strips
///   MCP (the gated GDD MCP must stay usable, §14.1). Each table also carries:
///   - `default_tools_approval_mode = "auto"` — DL-83 gate 1: the ACTUAL leg that
///     lets MCP tools EXECUTE unattended under `exec`. `approval_policy="never"`
///     alone auto-CANCELS an MCP tool call (#24135); this per-server `"auto"`
///     auto-permits the (lagom-gated) tools WITHOUT forfeiting the OS sandbox.
///   - `startup_timeout_sec = 30` ([`MCP_STARTUP_TIMEOUT_SEC`]) — DL-83 gate 3:
///     cold-start headroom over codex's 10s default. Both keys verified accepted
///     by a REAL strict-config parse (`CODEX_HOME=<iso> codex --strict-config
///     exec --skip-git-repo-check <prompt>`) at codex 0.144.6, 2026-07-20 — an
///     unknown field there fails-loud (`unknown configuration field
///     mcp_servers.<name>.<key>`); `exec --help` does NOT parse config, so it
///     could never have caught a hallucinated key.
///
/// Credential-free — the seed carries only Hylla-generated, secret-free specs.
/// String values are TOML basic strings via JSON escaping (valid for MCP
/// command/arg/env content).
///
/// TODO(G12a-2 / requirements-pin, DL-61): the `allowed_permission_profiles`
/// pin from the R11 spec is NOT wired — DISPROVEN as CODEX_HOME-deliverable at
/// codex rust-v0.144.6. `allowed_permission_profiles` is a
/// `BTreeMap<String,bool>` (config_requirements.rs:859, keyed `":read-only"`),
/// loaded ONLY from the SYSTEM path `/etc/codex/requirements.toml` or a
/// test-only `LoaderOverrides.system_requirements_path`
/// (config/src/loader/mod.rs:171,615,624) — NO `$CODEX_HOME/requirements.toml`
/// leg, no env override (`CODEX_SYSTEM_REQUIREMENTS` does not exist). Writing it
/// into CODEX_HOME would be an inert silent no-op (fail-quiet — forbidden), so
/// it is omitted; `sandbox_mode="read-only"` already delivers real read-only
/// enforcement. Re-verify vs future codex before adding a system-managed pin.
fn render_config_toml(servers: &Map<String, Value>) -> String {
    let mut out = String::from(
        "approval_policy = \"never\"\nsandbox_mode = \"read-only\"\n\n\
         [features]\nshell_tool = false\nunified_exec = false\n",
    );
    for (name, spec) in servers {
        out.push_str(&format!("\n[mcp_servers.{}]\n", toml_key(name)));
        if let Some(Value::String(cmd)) = spec.get("command") {
            out.push_str(&format!("command = {}\n", toml_str(cmd)));
        }
        if let Some(Value::Array(args)) = spec.get("args") {
            let rendered: Vec<String> = args
                .iter()
                .filter_map(Value::as_str)
                .map(toml_str)
                .collect();
            out.push_str(&format!("args = [{}]\n", rendered.join(", ")));
        }
        // #24135 (DL-83 gate 1): the REAL auto-permit leg. Under `exec` with a
        // closed stdin, `approval_policy="never"` still AUTO-CANCELS an MCP tool
        // call ("user cancelled MCP tool call") — the scalar approval knob does
        // NOT unblock MCP execution. This per-server key does: `"auto"` permits
        // every tool from the (lagom-gated) server unattended, WITHOUT dropping
        // the OS sandbox (`sandbox_mode="read-only"` stays). Verified accepted by
        // a REAL strict-config parse (`CODEX_HOME=<iso> codex --strict-config exec
        // --skip-git-repo-check <prompt>`, isolated CODEX_HOME, 2026-07-20) — an
        // invalid variant fails-loud there (`unknown variant`); `exec --help`
        // never parses config. Possible values `auto|prompt|writes|approve`.
        out.push_str("default_tools_approval_mode = \"auto\"\n");
        // DL-83 gate 3: cold-start budget. codex's default MCP-handshake window is
        // 10s; a slow server (uv-launched python) can exceed it and get reaped
        // mid-init. Hylla's native lagom binary is low-risk, but the headroom is
        // free insurance — a constant (no pre-warm machinery, YAGNI). Verified key
        // by a REAL strict-config parse (`codex --strict-config exec ...`, not
        // `exec --help`) at codex 0.144.6, 2026-07-20.
        out.push_str(&format!(
            "startup_timeout_sec = {MCP_STARTUP_TIMEOUT_SEC}\n"
        ));
        if let Some(Value::Object(env)) = spec.get("env")
            && !env.is_empty()
        {
            out.push_str(&format!("\n[mcp_servers.{}.env]\n", toml_key(name)));
            for (k, v) in env {
                if let Some(s) = v.as_str() {
                    out.push_str(&format!("{} = {}\n", toml_key(k), toml_str(s)));
                }
            }
        }
    }
    out
}

/// A TOML quoted key (`"name"`) — always quoted so exotic server/env names are
/// safe without a bare-key predicate.
fn toml_key(k: &str) -> String {
    toml_str(k)
}

/// A TOML basic string. JSON string encoding is a valid TOML basic-string
/// encoding for the escapes MCP command/arg/env content uses.
fn toml_str(s: &str) -> String {
    serde_json::to_string(s).expect("string serializes")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use camino::Utf8PathBuf;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    /// EMPTY, mirroring `packaging/lagom/deny/codex-default.toml`: codex has no per-tool deny
    /// surface, so the only declaration it can honour is one asking for no per-tool denial. The
    /// non-empty refusal is locked in `hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs`.
    fn deny_set() -> BuiltinDenySet {
        BuiltinDenySet::default()
    }
    use crate::profile::{ApiConfig, AuthMode, ConfigSeed, OutputMode};
    use crate::rundir::RunDir;
    use crate::seed::SpawnCredentials;

    const SECRET: &str = "codex-secret-key-value";

    fn seeded() -> (tempfile::TempDir, SeededRunDir) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
        let seeded = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(RunDir::new(&base, "run-codex").seed())
            .expect("seed");
        (tmp, seeded)
    }

    fn profile() -> HarnessProfile {
        let mut env = BTreeMap::new();
        env.insert("CODEX_API_KEY".to_string(), SECRET.to_string());
        HarnessProfile {
            prefix: vec![],
            cmd: "codex".to_string(),
            headless_cmd: vec!["exec".to_string(), "--json".to_string()],
            args: vec![],
            env,
            cwd: None,
            config_seed: ConfigSeed {
                config_dir: Utf8PathBuf::from("/unused/codex"),
                mcp_seed: json!({
                    "mcpServers": {
                        "hylla": { "command": "lagom", "args": ["serve", "--stdio"], "env": { "HYLLA_MODE": "gate" } }
                    }
                }),
            },
            output_mode: OutputMode::CodexJsonl,
            timeout_ms: 120_000,
            api: ApiConfig {
                auth_mode: AuthMode::ApiKey,
                key_env_var: "CODEX_API_KEY".to_string(),
                base_url: None,
            },
        }
    }

    /// A floor field codex has no surface for is refused BY NAME, never dropped — each field on
    /// its own, so one refusal cannot mask a missing check on another.
    #[test]
    fn a_floor_field_codex_cannot_honour_is_refused_by_name() {
        let (_tmp, run) = seeded();
        let mut settings = serde_json::Map::new();
        settings.insert("autoMemoryEnabled".to_string(), json!(false));
        let cases = [
            (
                "allow",
                vec!["x".to_string()],
                Vec::new(),
                serde_json::Map::new(),
            ),
            (
                "args",
                Vec::new(),
                vec!["--x".to_string()],
                serde_json::Map::new(),
            ),
            ("settings", Vec::new(), Vec::new(), settings),
        ];
        for (field, allow, args, settings) in cases {
            let floor: BuiltinDenySet = crate::deny::DenySetDocument {
                deny: Vec::new(),
                allow,
                args,
                settings,
            }
            .into();
            assert_eq!(
                CodexAdapter
                    .prepare(&profile(), &run, "x", &floor)
                    .unwrap_err(),
                AdapterError::FloorFieldUnsupported {
                    kind: HarnessKind::Codex,
                    field,
                }
            );
        }
    }

    #[test]
    fn argv_is_headless_cmd_plus_positional_prompt() {
        let (_tmp, run) = seeded();
        let prep = CodexAdapter
            .prepare(&profile(), &run, "do-the-thing", &deny_set())
            .unwrap();
        assert_eq!(
            prep.request.argv,
            vec!["codex", "exec", "--json", "do-the-thing"]
        );
    }

    #[test]
    fn codex_home_env_points_into_run_dir() {
        let (_tmp, run) = seeded();
        let prep = CodexAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        assert_eq!(
            prep.request.env.get("CODEX_HOME").map(String::as_str),
            Some(run.codex_home().as_str())
        );
    }

    #[test]
    fn generated_config_toml_is_credential_free_and_key_rides_env() {
        let (_tmp, run) = seeded();
        let prep = CodexAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        assert_eq!(prep.seed_files.len(), 1);
        let toml = &prep.seed_files[0];
        assert_eq!(toml.path, run.codex_home().join("config.toml"));
        assert!(
            !toml.contents.contains(SECRET),
            "config.toml leaked a secret"
        );
        assert_eq!(
            prep.request.env.get("CODEX_API_KEY").map(String::as_str),
            Some(SECRET)
        );
    }

    #[test]
    fn config_toml_renders_approval_policy_and_mcp_server() {
        let (_tmp, run) = seeded();
        let prep = CodexAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        insta::assert_snapshot!("codex_config", prep.seed_files[0].contents);
    }

    #[test]
    fn generated_config_carries_default_deny_hardening_keys() {
        // SPEC §1.1.29 / DL-61 default-deny: the generated config.toml must pin
        // read-only sandbox + drop the shell/exec tool surfaces so the agent
        // reaches code ONLY via the gated GDD MCP. Asserts the exact
        // hardening lines (pre-G12a-2 config had NONE of these — this is the
        // previously-FALSE shape) while MCP stays functional.
        let (_tmp, run) = seeded();
        let prep = CodexAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        let toml = &prep.seed_files[0].contents;
        assert!(
            toml.contains("approval_policy = \"never\""),
            "missing approval_policy: {toml}"
        );
        assert!(
            toml.contains("sandbox_mode = \"read-only\""),
            "missing read-only sandbox_mode: {toml}"
        );
        assert!(
            toml.contains("[features]"),
            "missing [features] table: {toml}"
        );
        assert!(
            toml.contains("shell_tool = false"),
            "shell_tool not disabled: {toml}"
        );
        assert!(
            toml.contains("unified_exec = false"),
            "unified_exec not disabled: {toml}"
        );
        // deny NEVER strips MCP — the gated GDD MCP must stay reachable (§14.1).
        assert!(
            toml.contains("[mcp_servers.\"hylla\"]"),
            "deny stripped the MCP server table: {toml}"
        );
        // TOML validity: scalars precede the first table.
        let features_at = toml.find("[features]").unwrap();
        assert!(
            toml.find("approval_policy").unwrap() < features_at
                && toml.find("sandbox_mode").unwrap() < features_at,
            "top-level scalars must precede the first table: {toml}"
        );
    }

    #[test]
    fn mcp_server_table_carries_auto_permit_and_startup_timeout() {
        // DL-83 gates 1+3: each seeded [mcp_servers.*] table must auto-permit
        // tool EXECUTION (approval="never" alone auto-CANCELS MCP calls, #24135)
        // and carry a cold-start budget — WITHOUT dropping read-only sandbox.
        let (_tmp, run) = seeded();
        let prep = CodexAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        let toml = &prep.seed_files[0].contents;
        assert!(
            toml.contains("default_tools_approval_mode = \"auto\""),
            "missing MCP tool-exec auto-permit (DL-83 gate 1): {toml}"
        );
        assert!(
            toml.contains("startup_timeout_sec = 30"),
            "missing MCP cold-start budget (DL-83 gate 3): {toml}"
        );
        // Both keys belong INSIDE the server table: after its header, and before
        // the env sub-table (TOML scalars precede the nested [.env] table).
        let table_at = toml.find("[mcp_servers.\"hylla\"]").unwrap();
        let approval_at = toml.find("default_tools_approval_mode").unwrap();
        let timeout_at = toml.find("startup_timeout_sec").unwrap();
        let env_table_at = toml.find("[mcp_servers.\"hylla\".env]").unwrap();
        assert!(
            table_at < approval_at && approval_at < env_table_at,
            "auto-permit key must sit in the server table before its .env sub-table: {toml}"
        );
        assert!(
            table_at < timeout_at && timeout_at < env_table_at,
            "startup_timeout must sit in the server table before its .env sub-table: {toml}"
        );
        // The auto-permit leg NEVER forfeits the OS sandbox (belt: read-only stays).
        assert!(
            toml.contains("sandbox_mode = \"read-only\""),
            "auto-permit must not drop the read-only sandbox: {toml}"
        );
    }

    #[test]
    fn empty_mcp_seed_emits_no_per_server_auto_permit() {
        // No servers ⇒ no [mcp_servers.*] tables ⇒ the auto-permit/timeout keys
        // (per-server only) must be absent — they never leak to top level.
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.mcp_seed = json!({ "mcpServers": {} });
        let prep = CodexAdapter.prepare(&p, &run, "x", &deny_set()).unwrap();
        let toml = &prep.seed_files[0].contents;
        assert!(
            !toml.contains("default_tools_approval_mode"),
            "auto-permit must be per-server only, never emitted without a server: {toml}"
        );
        assert!(
            !toml.contains("startup_timeout_sec"),
            "startup_timeout must be per-server only: {toml}"
        );
    }

    #[test]
    fn schema_with_active_mcp_is_typed_error_15451() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec![
            "--output-schema".to_string(),
            "/tmp/schema.json".to_string(),
        ];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::CodexSchemaWithMcp
        );
    }

    #[test]
    fn schema_allowed_when_no_mcp_servers() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.mcp_seed = json!({ "mcpServers": {} });
        p.args = vec![
            "--output-schema".to_string(),
            "/tmp/schema.json".to_string(),
        ];
        // No servers ⇒ #15451 does not apply ⇒ schema passes through to argv.
        let prep = CodexAdapter.prepare(&p, &run, "x", &deny_set()).unwrap();
        assert!(prep.request.argv.iter().any(|a| a == "--output-schema"));
    }

    #[test]
    fn null_mcp_seed_hard_fails() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.mcp_seed = Value::Null;
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::MissingMcpSeed
        );
    }

    // --- W9-B auth materialization ---------------------------------------

    const AUTH_TOKEN: &str = "chatgpt-subscription-secret-token-DO-NOT-LEAK";

    /// A codex SUBSCRIPTION profile (default_codex shape) + an explicit
    /// caller-supplied auth.json source.
    fn subscription_profile() -> HarnessProfile {
        HarnessProfile {
            api: ApiConfig {
                auth_mode: AuthMode::Subscription,
                key_env_var: String::new(),
                base_url: None,
            },
            env: BTreeMap::new(),
            ..profile()
        }
    }

    #[test]
    fn subscription_emits_owner_only_auth_json_copy_into_codex_home() {
        let (_tmp, run) = seeded();
        let creds = SpawnCredentials::Subscription {
            auth_source: Utf8PathBuf::from("/caller/supplied/auth.json"),
        };
        let prep = CodexAdapter
            .prepare_with_credentials(&subscription_profile(), &run, "x", &deny_set(), &creds)
            .unwrap();
        assert_eq!(prep.sensitive_copies.len(), 1);
        let copy = &prep.sensitive_copies[0];
        assert_eq!(copy.source, Utf8PathBuf::from("/caller/supplied/auth.json"));
        assert_eq!(copy.dest, run.codex_home().join("auth.json"));
        // Acceptance #4: seed files stay ONLY the credential-free config.toml —
        // auth NEVER rides a SeedFile.
        assert_eq!(prep.seed_files.len(), 1);
        assert_eq!(
            prep.seed_files[0].path,
            run.codex_home().join("config.toml")
        );
    }

    #[test]
    fn subscription_without_source_fails_typed() {
        let (_tmp, run) = seeded();
        assert_eq!(
            CodexAdapter
                .prepare_with_credentials(
                    &subscription_profile(),
                    &run,
                    "x",
                    &deny_set(),
                    &SpawnCredentials::None
                )
                .unwrap_err(),
            AdapterError::MissingAuthSource
        );
        // 3-arg convenience defaults to None ⇒ same fail-loud for subscription.
        assert_eq!(
            CodexAdapter
                .prepare(&subscription_profile(), &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::MissingAuthSource
        );
    }

    #[test]
    fn wrong_auth_mode_fails_typed_both_directions() {
        let (_tmp, run) = seeded();
        // Subscription mode handed an api-key credential.
        assert_eq!(
            CodexAdapter
                .prepare_with_credentials(
                    &subscription_profile(),
                    &run,
                    "x",
                    &deny_set(),
                    &SpawnCredentials::ApiKey
                )
                .unwrap_err(),
            AdapterError::AuthModeMismatch
        );
        // Api-key mode handed a subscription source.
        let creds = SpawnCredentials::Subscription {
            auth_source: Utf8PathBuf::from("/x/auth.json"),
        };
        assert_eq!(
            CodexAdapter
                .prepare_with_credentials(&profile(), &run, "x", &deny_set(), &creds)
                .unwrap_err(),
            AdapterError::AuthModeMismatch
        );
    }

    #[test]
    fn api_key_mode_missing_resolved_value_fails_typed() {
        let (_tmp, run) = seeded();
        let mut p = profile(); // ApiKey mode, key_env_var = CODEX_API_KEY
        p.env.clear(); // caller never injected the resolved value
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::MissingApiKeyValue {
                env_var: "CODEX_API_KEY".to_string()
            }
        );
    }

    #[test]
    fn subscription_token_never_appears_in_config_argv_error_or_debug() {
        let (_tmp, run) = seeded();
        // The adapter emits only a COPY INSTRUCTION — it never reads the token —
        // so a token in the source file can appear nowhere in prepare's output.
        let creds = SpawnCredentials::Subscription {
            auth_source: Utf8PathBuf::from(format!("/src/{AUTH_TOKEN}.json")),
        };
        let prep = CodexAdapter
            .prepare_with_credentials(&subscription_profile(), &run, "x", &deny_set(), &creds)
            .unwrap();
        for f in &prep.seed_files {
            assert!(
                !f.contents.contains(AUTH_TOKEN),
                "token leaked into a seed file"
            );
        }
        assert!(
            !prep.request.argv.iter().any(|a| a.contains(AUTH_TOKEN)),
            "token leaked into argv"
        );
        // The credential input redacts its source in Debug.
        assert!(!format!("{creds:?}").contains(AUTH_TOKEN));
        // The WHOLE PreparedSpawn's derived Debug also never leaks the auth
        // source path — SensitiveCopy::source must redact transitively.
        assert!(
            !format!("{prep:?}").contains(AUTH_TOKEN),
            "auth source path leaked through PreparedSpawn's Debug"
        );
    }

    #[test]
    fn subscription_config_toml_identical_to_api_key_config() {
        // Acceptance #4: the generated config.toml is identical whether auth is
        // api-key or subscription — auth never touches the config seed.
        let (_tmp, run_a) = seeded();
        let api_key = CodexAdapter
            .prepare(&profile(), &run_a, "x", &deny_set())
            .unwrap();

        let (_tmp2, run_b) = seeded();
        let creds = SpawnCredentials::Subscription {
            auth_source: Utf8PathBuf::from("/a/auth.json"),
        };
        let sub = CodexAdapter
            .prepare_with_credentials(&subscription_profile(), &run_b, "x", &deny_set(), &creds)
            .unwrap();

        assert_eq!(api_key.seed_files[0].contents, sub.seed_files[0].contents);
    }
}
