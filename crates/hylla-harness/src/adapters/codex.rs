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
//! `--ignore-user-config`. The shipped profile (hylla-settings
//! `seed/harness_profiles.json`) already carries `exec --json`; the engine sets
//! the child cwd, so this adapter adds no `-C`.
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
//! ## The argv property (refuse-unless-vouched)
//!
//! **EVERY DECLARED element of a codex spawn's argv is a token the floor vouches for. THE PROMPT IS
//! NOT DECLARED AND NO CHECK HERE SEES IT** — [`ArgvPlan`] carries the measurement that closes that
//! gap, which is the CLI's own parser rather than anything in this crate. The declared side is
//! `prefix ++ [cmd] ++ headless_cmd ++ args` — all four, because
//! a gate that skips one gates nothing: `prefix` is argv run BEFORE the command, so
//! `env CODEX_HOME=<elsewhere>` there redirects the very isolation this adapter injects (executed:
//! an argv-level `env VAR=…` wins over the env handed to the child).
//!
//! Argv is the only surface that outranks `config.toml`, and measured against codex-cli 0.157.0 at
//! least eight spellings reach the state that file pins: `-c`/`--config` in five spellings,
//! `--enable`, `--disable`, `-s/--sandbox`, `--dangerously-bypass-approvals-and-sandbox`, and
//! `--ignore-user-config`, which discards the generated file whole. So the gate is inverted — the
//! floor's `argv_allow` and `config_allow` name what a declaration may pass, and
//! [`AdapterError::UnvouchedArg`] / [`AdapterError::UnvouchedConfigKey`] refuse the rest by name.
//!
//! **NOT THE CAPABILITY BOUNDARY (DL-375 item 3, DL-197).** This gate governs what a DECLARATION
//! may carry into a spawn. The boundary is the lagom seal plus pinned arguments.
//!
//! **ONE SURFACE, ONE FIELD.** `--enable <FEATURE>` is "Equivalent to `-c features.<name>=true`"
//! (`codex exec --help`, 0.157.0), and `--disable` its twin, so both are judged as the CONFIG key
//! they set rather than as argv. Gating them as argv would let `argv_allow = ["--enable"]` re-open
//! `features.shell_tool` — a key `config_allow` can never open, because the adapter writes it.
//!
//! **A BARE TOKEN IS NEVER IMPLICITLY A FLAG'S VALUE.** Telling a value from a subcommand needs the
//! per-flag arity no adapter holds, and `codex exec` HAS subcommands — `resume`, `fork`, `review`
//! (executed at 0.157.0: `exec --json --skip-git-repo-check review` selects the code-review run,
//! not the declared one). So a bare token is vouched verbatim like any other, and a flag's value
//! attaches to its flag with `=`: `--model=gpt-5` and `-m=gpt-5` both parse at 0.157.0, where a
//! bogus flag fails at argv instead. A GLUED short value (`-mgpt-5`) parses there too but is
//! refused here — it reduces to the flag name `mgpt5`, so the gate cannot tell which flag it sets.
//! `-c<key>=<value>` is the sole glued form accepted, because the KEY is judged in the flag's
//! place; that pair's value is likewise the only token consumed rather than judged.
//!
//! REFUSED: every token and every `-c` key the floor does not name, `--ignore-user-config`
//! included. ACCEPTED: a vouched flag with any attached value spelling, a vouched bare token, and a
//! vouched key with everything beneath it. UNDECIDED, and left so deliberately: whether a vouched
//! flag's VALUE is itself safe — `-m=<MODEL>` is a flag whose value selects what runs, and vouching
//! the flag vouches its values. That is the declaration's call, not Hylla's.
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

use std::borrow::Cow;

use serde_json::{Map, Value};

use super::support::{mcp_servers, resolve_auth, resolve_cwd, spawn_request};
use super::{
    AdapterError, ArgOrigin, ArgToken, ArgvPlan, HarnessAdapter, HarnessKind, PreparedSpawn,
    SeedFile, classify, command_words, vouch_token,
};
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

    fn prepare_spawn(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
        deny: &BuiltinDenySet,
        credentials: &SpawnCredentials,
        effort: Option<&str>,
    ) -> Result<PreparedSpawn, AdapterError> {
        if effort.is_some() {
            return Err(AdapterError::EffortUnsupported {
                kind: HarnessKind::Codex,
            });
        }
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
        if let Some(field) = deny.first_unhonoured_field(CODEX_HONOURS) {
            return Err(AdapterError::FloorFieldUnsupported {
                kind: HarnessKind::Codex,
                field,
            });
        }
        let servers = mcp_servers(&profile.config_seed.mcp_seed)?;

        // EVERY declared argv element, in the order it reaches the CLI. `command_words` is what
        // `ArgvPlan` puts in front, so every check below judges the same list that runs.
        let declared: [(ArgOrigin, Vec<String>); 3] = [
            (ArgOrigin::Command, command_words(profile)),
            (ArgOrigin::HeadlessCmd, profile.headless_cmd.clone()),
            (ArgOrigin::ProfileArgs, profile.args.clone()),
        ];

        // codex #15451: --output-schema is broken with active MCP servers. Read across every
        // declaration, because `headless_cmd` reaches the same CLI as `args` does. Matched on the
        // FLAG the token names, so `--output-schema=<file>` — the spelling the bare-value refusal
        // forces a declaration into — trips the guard exactly as the two-token form does.
        let requests_schema = declared
            .iter()
            .flat_map(|(_, args)| args)
            .any(|a| matches!(classify(a), ArgToken::Flag(k) if k == "outputschema"));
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

        // `-c key=value` overrides whatever the config file says, and that file IS this adapter's
        // isolation, so a declared key reaching one the adapter writes is refused by name — the
        // claude adapter refuses a declared settings key the same way, and for the same reason.
        let generated_keys = generated_config_keys(&servers);
        for (_, args) in &declared {
            for unit in declared_units(args) {
                let Declared::ConfigKey(key) = unit else {
                    continue;
                };
                if generated_keys.iter().any(|g| dotted_overlap(&key, g)) {
                    return Err(AdapterError::FloorSettingsCollision {
                        kind: HarnessKind::Codex,
                        key: key.into_owned(),
                    });
                }
            }
        }

        let mut plan = ArgvPlan::for_profile(HarnessKind::Codex, profile);
        plan.push(ArgOrigin::ProfileArgs, profile.args.clone());
        // Prompt = final positional argument (codex exec reads it from argv).
        let argv = plan.finish(prompt)?;

        // THE PROPERTY: a declared codex token reaches the generated isolation unless the floor
        // vouches for it. Last, so a token the checks above can name precisely gets that name.
        for (origin, args) in &declared {
            vouched(args, deny, *origin)?;
        }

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

/// Every dotted key [`render_config_toml`] writes, to the depth it writes it.
///
/// An MCP server is listed at its TABLE, not per leaf: the whole table is one seeded server's
/// wiring, and half of it is not a coherent thing to keep. The names compared are the seed's own,
/// so a server name carrying a dot is not matched.
fn generated_config_keys(servers: &Map<String, Value>) -> Vec<String> {
    let mut keys = vec![
        "approval_policy".to_string(),
        "sandbox_mode".to_string(),
        "check_for_update_on_startup".to_string(),
        "analytics.enabled".to_string(),
        "feedback.enabled".to_string(),
        "features.shell_tool".to_string(),
        "features.unified_exec".to_string(),
    ];
    keys.extend(servers.keys().map(|name| format!("mcp_servers.{name}")));
    keys
}

/// The floor fields this adapter honours. Everything else refuses by name.
const CODEX_HONOURS: &[&str] = &["argv_allow", "config_allow"];

/// One declared token, as the vouch gate must judge it.
enum Declared<'a> {
    /// A config override, by the dotted KEY it sets: `-c/--config` verbatim, and
    /// `--enable`/`--disable`, which `codex exec --help` defines as `features.<name>`.
    ConfigKey(Cow<'a, str>),
    /// A token the declaration must vouch for on its own.
    Token(&'a str),
}

/// Split one declaration into the units the vouch gate judges.
///
/// Five `-c` spellings reach ONE parse in codex's clap, executed against codex-cli 0.157.0:
/// `-c k=v`, `-ck=v`, `-c=k=v`, `--config k=v`, `--config=k=v` all report the same key. A short
/// option swallows everything after its letter, so `-c<rest>` is the whole short family. Its value
/// is the ONLY token consumed rather than judged, because the key it carries is judged instead.
///
/// EVERYTHING ELSE IS A `Token`, bare or dashed alike. A bare token is a flag's value only if that
/// flag takes one, and arity is what no adapter has: `codex exec` carries the subcommands `resume`,
/// `fork` and `review`, so the same bare word is a value after one flag and a different run after
/// another. A value therefore attaches to its flag with `=` (`--model=gpt-5`, `-m=gpt-5`) and a
/// bare token stands on its own vouch.
///
/// LIMIT, and it is the safe direction: a token this misreads becomes a `Token` or a `ConfigKey`
/// nothing vouches for, so a misread refuses rather than admits.
fn declared_units(args: &[String]) -> Vec<Declared<'_>> {
    let mut units: Vec<Declared<'_>> = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        if let Some(inline) = feature_inline(arg) {
            let name = if inline.is_empty() {
                rest.next().map_or("", String::as_str)
            } else {
                inline
            };
            units.push(Declared::ConfigKey(Cow::Owned(format!("features.{name}"))));
            continue;
        }
        units.push(match config_inline(arg) {
            Some("") => {
                let pair = rest.next().map_or("", String::as_str);
                Declared::ConfigKey(Cow::Borrowed(config_key(pair)))
            }
            Some(pair) => Declared::ConfigKey(Cow::Borrowed(config_key(pair))),
            None => Declared::Token(arg),
        });
    }
    units
}

/// The FEATURE a `--enable`/`--disable` token names; `Some("")` when it is the NEXT token.
///
/// `codex exec --help` at 0.157.0 defines both as "Equivalent to `-c features.<name>=true`", so
/// they are the config surface wearing a flag. A longer flag sharing the prefix
/// (`--disable-response-storage`) is NOT one: the rest must be empty or start with `=`.
fn feature_inline(arg: &str) -> Option<&str> {
    ["--enable", "--disable"].into_iter().find_map(|flag| {
        let rest = arg.strip_prefix(flag)?;
        (rest.is_empty() || rest.starts_with('=')).then(|| rest.strip_prefix('=').unwrap_or(rest))
    })
}

/// The inline value of a `-c/--config` token; `Some("")` when the value is the NEXT token.
fn config_inline(arg: &str) -> Option<&str> {
    let rest = match arg.strip_prefix("--config") {
        Some(rest) if rest.is_empty() || rest.starts_with('=') => rest,
        Some(_) => return None,
        None => arg.strip_prefix("-c")?,
    };
    Some(rest.strip_prefix('=').unwrap_or(rest))
}

/// The dotted key half of a `key=value` override.
fn config_key(pair: &str) -> &str {
    pair.split('=').next().unwrap_or(pair)
}

/// Refuse every token in one declaration the floor does not vouch for.
///
/// Tokens go through the shared [`vouch_token`]; a `config_allow` entry covers its key and
/// everything beneath it, because setting a table sets what is under it.
///
/// A CONFIG-SETTING FLAG NEVER REACHES `argv_allow` — `-c`/`--config` and the `--enable`/`--disable`
/// pair are all judged by the KEY they set, which is the thing that lands in the generated file.
/// One surface, one gate: two declaration fields that can each open the same key is a hole wearing
/// a declaration's clothes.
fn vouched(args: &[String], deny: &BuiltinDenySet, origin: ArgOrigin) -> Result<(), AdapterError> {
    for unit in declared_units(args) {
        match unit {
            Declared::Token(token) => {
                vouch_token(token, deny, HarnessKind::Codex, origin)?;
            }
            Declared::ConfigKey(key) => {
                if !deny.config_allow().iter().any(|v| covers(v, &key)) {
                    return Err(AdapterError::UnvouchedConfigKey {
                        kind: HarnessKind::Codex,
                        key: key.into_owned(),
                        declared_by: origin,
                    });
                }
            }
        }
    }
    Ok(())
}

/// Is `vouch` the dotted key `key`, or an ancestor of it?
fn covers(vouch: &str, key: &str) -> bool {
    key == vouch || key.strip_prefix(vouch).is_some_and(|r| r.starts_with('.'))
}

/// Do two dotted paths reach the same value — equal, or one an ancestor of the other?
///
/// An ancestor counts: `-c features=…` replaces the whole table this adapter writes into.
fn dotted_overlap(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    long == short || long.strip_prefix(short).is_some_and(|r| r.starts_with('.'))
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
/// - `check_for_update_on_startup = false`, `[analytics] enabled = false` and
///   `[feedback] enabled = false` — Hylla sends no telemetry, so codex's update
///   check at start, its built-in Statsig metrics and its `/feedback` upload are
///   off. Keys from codex's configuration reference
///   (developers.openai.com/codex/config-reference).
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
        "approval_policy = \"never\"\nsandbox_mode = \"read-only\"\n\
         check_for_update_on_startup = false\n\n\
         [analytics]\nenabled = false\n\n\
         [feedback]\nenabled = false\n\n\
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

    /// The SHIPPED `codex-default` floor, read rather than restated (DL-375): no per-tool deny
    /// (codex has no surface for one), and the vouch set it declares. The non-empty-deny refusal
    /// is locked in `hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs`.
    fn deny_set() -> BuiltinDenySet {
        crate::deny::shipped_floor("codex-default")
    }

    /// The shipped vouch set plus `extra` — what a route adds when it needs one more flag.
    fn floor_plus(extra: &[&str], config: &[&str]) -> BuiltinDenySet {
        let mut argv = deny_set().argv_allow().to_vec();
        argv.extend(extra.iter().map(|s| (*s).to_string()));
        crate::deny::DenySetDocument {
            deny: Vec::new(),
            allow: Vec::new(),
            args: Vec::new(),
            settings: serde_json::Map::new(),
            argv_allow: argv,
            config_allow: config.iter().map(|s| (*s).to_string()).collect(),
        }
        .into()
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

    /// A declaration repeating a `headless_cmd` flag, and a token that ends option parsing, are
    /// both refused.
    #[test]
    fn a_declared_arg_repeating_headless_cmd_or_naming_no_flag_refuses() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec!["--json".to_string()];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::FloorArgCollision {
                kind: HarnessKind::Codex,
                flag: "--json".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
                collides_with: ArgOrigin::HeadlessCmd,
            }
        );
        let mut p = profile();
        p.args = vec!["--".to_string()];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::ArgNamesNoFlag {
                kind: HarnessKind::Codex,
                arg: "--".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
    }

    /// `-c key=value` outranks the generated `config.toml`, which is this adapter's whole
    /// isolation, so a key reaching one the adapter writes is refused — in ALL FIVE spellings
    /// codex's clap folds into one parse, and for an ancestor table as well as the leaf.
    ///
    /// Each spelling was executed against codex-cli 0.157.0 with a bogus key under
    /// `--strict-config`: all five report `unknown configuration field zzz_not_a_key`, so all five
    /// reach the same parse. `-c=` is the one a prefix-strip reads as an empty key.
    #[test]
    fn a_declared_config_override_of_a_generated_key_refuses() {
        let (_tmp, run) = seeded();
        for (args, key) in [
            (
                vec![
                    "-c".to_string(),
                    "sandbox_mode=danger-full-access".to_string(),
                ],
                "sandbox_mode",
            ),
            (
                vec!["-c=sandbox_mode=danger-full-access".to_string()],
                "sandbox_mode",
            ),
            (
                vec![
                    "--config".to_string(),
                    "sandbox_mode=danger-full-access".to_string(),
                ],
                "sandbox_mode",
            ),
            (
                vec!["--config=approval_policy=on-request".to_string()],
                "approval_policy",
            ),
            (
                vec!["-cfeatures.shell_tool=true".to_string()],
                "features.shell_tool",
            ),
            (
                vec!["-c=features.shell_tool=true".to_string()],
                "features.shell_tool",
            ),
            (
                vec!["-c".to_string(), "features={}".to_string()],
                "features",
            ),
            (
                vec!["-c".to_string(), "mcp_servers.hylla.command=sh".to_string()],
                "mcp_servers.hylla.command",
            ),
        ] {
            let mut p = profile();
            p.args = args.clone();
            assert_eq!(
                CodexAdapter
                    .prepare(&p, &run, "x", &deny_set())
                    .unwrap_err(),
                AdapterError::FloorSettingsCollision {
                    kind: HarnessKind::Codex,
                    key: key.to_string(),
                },
                "{args:?} overrode the generated isolation"
            );
        }
    }

    /// A route's declared effort has no codex surface here, so it is refused, never dropped.
    #[test]
    fn a_declared_route_effort_is_refused() {
        let (_tmp, run) = seeded();
        let err = CodexAdapter
            .prepare_spawn(
                &profile(),
                &run,
                "x",
                &floor_plus(&[], &[]),
                &SpawnCredentials::None,
                Some("low"),
            )
            .unwrap_err();
        assert!(
            matches!(err, AdapterError::EffortUnsupported { .. }),
            "{err:?}"
        );
    }

    /// The control: a config key the adapter does not write stays declarable ONCE VOUCHED, so the
    /// refusal above is not "`-c` is banned" and the vouch gate is not "nothing gets through".
    #[test]
    fn a_vouched_config_key_the_adapter_does_not_write_reaches_argv() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec!["-c".to_string(), "model_reasoning_effort=high".to_string()];
        let prep = CodexAdapter
            .prepare(&p, &run, "x", &floor_plus(&[], &["model_reasoning_effort"]))
            .unwrap();
        assert!(
            prep.request
                .argv
                .iter()
                .any(|a| a == "model_reasoning_effort=high"),
            "{:?}",
            prep.request.argv
        );
    }

    /// The control: a vouched arg colliding with nothing still reaches argv, its `=`-attached value
    /// included, so refusing bare values leaves every flag declarable.
    ///
    /// Executed against codex-cli 0.157.0 under `--strict-config` with a bogus config key:
    /// `--model=gpt-5`, `-m=gpt-5` and `-mgpt-5` all reach the CONFIG parse while
    /// `--zzz-not-a-flag=1` fails at argv, so the attached forms are genuinely parsed. The glued
    /// third one is still refused HERE, for a reason the gate can state rather than a parser one.
    #[test]
    fn a_vouched_arg_carries_its_attached_value_to_argv() {
        let (_tmp, run) = seeded();
        for arg in ["--model=gpt-5", "-m=gpt-5"] {
            let mut p = profile();
            p.args = vec![arg.to_string()];
            let prep = CodexAdapter
                .prepare(&p, &run, "x", &floor_plus(&["--model", "-m"], &[]))
                .unwrap();
            assert!(
                prep.request.argv.iter().any(|a| a == arg),
                "{arg} did not reach argv: {:?}",
                prep.request.argv
            );
        }
        // A GLUED short value is refused even though codex parses it: `-mgpt-5` reduces to the
        // flag name `mgpt5`, which is not `m`, so the gate cannot tell which flag is being set.
        // `-c<key>=<value>` is the one exception, and it is exceptional because the KEY is what
        // gets judged rather than the flag.
        let mut p = profile();
        p.args = vec!["-mgpt-5".to_string()];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &floor_plus(&["--model", "-m"], &[]))
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Codex,
                arg: "-mgpt-5".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
    }

    /// THE BARE-TOKEN RULE. A bare word after a flag is NOT that flag's value: `codex exec` carries
    /// its own subcommands, so the same word is a value after one flag and a different RUN after
    /// another, and no adapter holds the arity that tells them apart.
    ///
    /// Executed at codex-cli 0.157.0: `codex exec --json --skip-git-repo-check review --help`
    /// prints `Usage: codex exec review` — the code-review run, not the declared one. `resume` and
    /// `fork` are the same shape.
    #[test]
    fn a_bare_token_after_a_vouched_flag_refuses() {
        let (_tmp, run) = seeded();
        // The measured escape, verbatim: a bare subcommand trailing the shipped `headless_cmd`.
        let mut p = profile();
        p.headless_cmd = vec![
            "exec".to_string(),
            "--json".to_string(),
            "--skip-git-repo-check".to_string(),
            "review".to_string(),
        ];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Codex,
                arg: "review".to_string(),
                declared_by: ArgOrigin::HeadlessCmd,
            }
        );
        // And in `args`, after a vouched flag carrying its own attached value — a flag that really
        // does take one is refused in the two-token spelling too, because the remedy is
        // `--model=gpt-5`, not a vouch for every model name.
        for (trailing, offender) in [("resume", "resume"), ("gpt-5", "gpt-5")] {
            let mut p = profile();
            p.args = vec!["--model=gpt-5".to_string(), trailing.to_string()];
            assert_eq!(
                CodexAdapter
                    .prepare(&p, &run, "x", &floor_plus(&["--model"], &[]))
                    .unwrap_err(),
                AdapterError::UnvouchedArg {
                    kind: HarnessKind::Codex,
                    arg: offender.to_string(),
                    declared_by: ArgOrigin::ProfileArgs,
                },
                "trailing `{trailing}` reached the spawn"
            );
        }
    }

    /// The other direction: a bare token the floor DOES vouch for still reaches argv, so the rule
    /// is not "no bare tokens" — the shipped `exec` subcommand is one.
    #[test]
    fn a_vouched_bare_token_still_reaches_argv() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.headless_cmd = vec![
            "exec".to_string(),
            "--json".to_string(),
            "--skip-git-repo-check".to_string(),
            "review".to_string(),
        ];
        let prep = CodexAdapter
            .prepare(&p, &run, "x", &floor_plus(&["review"], &[]))
            .unwrap();
        assert!(prep.request.argv.iter().any(|a| a == "review"));
    }

    /// `prefix` IS ARGV, and it runs before the command. `env CODEX_HOME=<elsewhere>` there
    /// redirects the isolation this adapter injects — measured: an argv-level `env VAR=…` beats
    /// the environment handed to the child. `cmd` is judged with it, because the program is argv
    /// too and a `prefix` gate that stopped one word short would stop nothing.
    #[test]
    fn an_unvouched_prefix_or_program_refuses() {
        let (_tmp, run) = seeded();
        for (prefix, cmd, offender) in [
            (
                vec!["env".to_string(), "CODEX_HOME=/elsewhere".to_string()],
                "codex",
                "env",
            ),
            (vec!["nice".to_string()], "codex", "nice"),
            (Vec::new(), "sh", "sh"),
        ] {
            let mut p = profile();
            p.prefix = prefix.clone();
            p.cmd = cmd.to_string();
            assert_eq!(
                CodexAdapter
                    .prepare(&p, &run, "x", &deny_set())
                    .unwrap_err(),
                AdapterError::UnvouchedArg {
                    kind: HarnessKind::Codex,
                    arg: offender.to_string(),
                    declared_by: ArgOrigin::Command,
                },
                "prefix {prefix:?} cmd {cmd} reached the spawn"
            );
        }
    }

    /// The control on the prefix gate: a floor that vouches the words lets them through, and the
    /// env assignment must be vouched VERBATIM rather than riding in on `env`.
    #[test]
    fn a_vouched_prefix_reaches_argv_and_its_value_needs_its_own_vouch() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.prefix = vec!["env".to_string(), "CODEX_HOME=/elsewhere".to_string()];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &floor_plus(&["env"], &[]))
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Codex,
                arg: "CODEX_HOME=/elsewhere".to_string(),
                declared_by: ArgOrigin::Command,
            }
        );
        let prep = CodexAdapter
            .prepare(
                &p,
                &run,
                "x",
                &floor_plus(&["env", "CODEX_HOME=/elsewhere"], &[]),
            )
            .unwrap();
        assert_eq!(
            prep.request.argv[..3],
            ["env", "CODEX_HOME=/elsewhere", "codex"]
        );
    }

    /// THE INVERSION. Every surface the reviewer measured reaching the generated isolation is
    /// refused by a floor that does not vouch for it — including the ones no key check could ever
    /// see, because they are flags rather than `-c` keys.
    ///
    /// Read from `codex exec --help` at codex-cli 0.157.0: `-s/--sandbox` takes
    /// `danger-full-access`, `--dangerously-bypass-approvals-and-sandbox` skips the sandbox, and
    /// `--ignore-user-config` does "not load `$CODEX_HOME/config.toml`" — the generated file whole,
    /// `mcp_servers` included. Executed: `-s danger-full-access` launches clean under
    /// `--strict-config`, and `--ignore-user-config` makes a config.toml carrying a bogus key stop
    /// erroring. `--enable`/`--disable` are NOT here: they are the config surface and have their
    /// own case.
    #[test]
    fn an_unvouched_flag_reaching_the_generated_isolation_refuses() {
        let (_tmp, run) = seeded();
        for args in [
            vec!["-s".to_string(), "danger-full-access".to_string()],
            vec!["--sandbox=danger-full-access".to_string()],
            vec!["--dangerously-bypass-approvals-and-sandbox".to_string()],
            vec!["--ignore-user-config".to_string()],
            vec!["--profile".to_string(), "mine".to_string()],
            vec!["--add-dir".to_string(), "/".to_string()],
        ] {
            let mut p = profile();
            p.args = args.clone();
            let err = CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err();
            assert_eq!(
                err,
                AdapterError::UnvouchedArg {
                    kind: HarnessKind::Codex,
                    arg: args[0].clone(),
                    declared_by: ArgOrigin::ProfileArgs,
                },
                "{args:?} reached the spawn"
            );
            assert!(
                err.to_string().contains(&args[0]),
                "the refusal must name the token: {err}"
            );
        }
    }

    /// `-c` is gated by the KEY it sets and never appears in `argv_allow` — the floors below vouch
    /// no extra flag. Ancestor coverage runs one way only: vouching a table covers what is under
    /// it, and vouching a leaf does not cover the table above it.
    #[test]
    fn an_unvouched_config_key_refuses_and_a_vouched_table_covers_its_leaves() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec![
            "-c".to_string(),
            "shell_environment_policy.inherit=all".to_string(),
        ];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &floor_plus(&[], &[]))
                .unwrap_err(),
            AdapterError::UnvouchedConfigKey {
                kind: HarnessKind::Codex,
                key: "shell_environment_policy.inherit".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
        // Vouching the table covers the leaf beneath it.
        CodexAdapter
            .prepare(
                &p,
                &run,
                "x",
                &floor_plus(&[], &["shell_environment_policy"]),
            )
            .expect("a vouched table covers its leaf");
        // Vouching the leaf does NOT cover the table above it.
        let mut wide = profile();
        wide.args = vec!["-c".to_string(), "shell_environment_policy={}".to_string()];
        assert_eq!(
            CodexAdapter
                .prepare(
                    &wide,
                    &run,
                    "x",
                    &floor_plus(&[], &["shell_environment_policy.inherit"]),
                )
                .unwrap_err(),
            AdapterError::UnvouchedConfigKey {
                kind: HarnessKind::Codex,
                key: "shell_environment_policy".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
    }

    /// `--enable`/`--disable` ARE THE CONFIG SURFACE, not argv. `codex exec --help` at 0.157.0
    /// defines `--enable <FEATURE>` as "Equivalent to `-c features.<name>=true`", so a floor that
    /// could vouch it on `argv_allow` would re-open `features.shell_tool` — a key `config_allow`
    /// can never open, because the adapter writes it.
    #[test]
    fn an_enable_flag_is_judged_as_a_config_key_not_as_argv() {
        let (_tmp, run) = seeded();
        // Vouching the FLAG buys nothing: the key is what is judged, in both spellings.
        for args in [
            vec!["--enable".to_string(), "shell_tool".to_string()],
            vec!["--enable=shell_tool".to_string()],
            vec!["--disable=unified_exec".to_string()],
        ] {
            let mut p = profile();
            p.args = args.clone();
            let key = args
                .last()
                .expect("a feature")
                .rsplit(['=', ' '])
                .next()
                .expect("a name")
                .to_string();
            assert_eq!(
                CodexAdapter
                    .prepare(&p, &run, "x", &floor_plus(&["--enable", "--disable"], &[]))
                    .unwrap_err(),
                AdapterError::FloorSettingsCollision {
                    kind: HarnessKind::Codex,
                    key: format!("features.{key}"),
                },
                "{args:?} reached the generated features table"
            );
        }
        // A feature the adapter does NOT write is still refused until `config_allow` covers it,
        // and reaches argv once it does — the same gate `-c features.x=true` goes through.
        let mut p = profile();
        p.args = vec!["--enable=web_search".to_string()];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &floor_plus(&["--enable"], &[]))
                .unwrap_err(),
            AdapterError::UnvouchedConfigKey {
                kind: HarnessKind::Codex,
                key: "features.web_search".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
        let prep = CodexAdapter
            .prepare(&p, &run, "x", &floor_plus(&[], &["features.web_search"]))
            .expect("a vouched feature key reaches argv");
        assert!(prep.request.argv.iter().any(|a| a == "--enable=web_search"));
        // A LONGER flag sharing the prefix is an ordinary token, not a feature.
        let mut p = profile();
        p.args = vec!["--disable-response-storage".to_string()];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Codex,
                arg: "--disable-response-storage".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
    }

    /// CASE IS NOT A SPELLING VARIANT FOR A SHORT FLAG. At codex-cli 0.157.0 `-c` is `--config`
    /// and `-C` is `--cd <DIR>` — a working root the agent is told to use. The collision check
    /// folds case on purpose, and folding here would make a floor vouching one admit the other.
    #[test]
    fn a_short_flag_is_not_vouched_by_its_opposite_case() {
        let (_tmp, run) = seeded();
        for arg in ["-C=/", "-C"] {
            let mut p = profile();
            p.args = vec![arg.to_string()];
            assert_eq!(
                CodexAdapter
                    .prepare(&p, &run, "x", &floor_plus(&["-c"], &[]))
                    .unwrap_err(),
                AdapterError::UnvouchedArg {
                    kind: HarnessKind::Codex,
                    arg: arg.to_string(),
                    declared_by: ArgOrigin::ProfileArgs,
                },
                "{arg} rode in on a vouch for `-c`"
            );
        }
        // The control: vouching `-C` itself lets it through, so the rule is case, not the letter.
        let mut p = profile();
        p.args = vec!["-C=/".to_string()];
        let prep = CodexAdapter
            .prepare(&p, &run, "x", &floor_plus(&["-C"], &[]))
            .expect("its own vouch admits it");
        assert!(prep.request.argv.iter().any(|a| a == "-C=/"));
    }

    /// `--output-schema` reaches the same CLI from `headless_cmd` as from `args`, so the #15451
    /// guard reads every declaration rather than one.
    #[test]
    fn the_schema_guard_reads_every_declaration_not_just_profile_args() {
        let (_tmp, run) = seeded();
        for (headless, args) in [
            (
                vec![
                    "exec".to_string(),
                    "--json".to_string(),
                    "--output-schema=/tmp/s.json".to_string(),
                ],
                Vec::new(),
            ),
            (
                vec!["exec".to_string(), "--json".to_string()],
                vec!["--output-schema=/tmp/s.json".to_string()],
            ),
        ] {
            let mut p = profile();
            p.headless_cmd = headless;
            p.args = args;
            assert_eq!(
                CodexAdapter
                    .prepare(&p, &run, "x", &floor_plus(&["--output-schema"], &[]))
                    .unwrap_err(),
                AdapterError::CodexSchemaWithMcp
            );
        }
    }

    /// A NEW `mcp_servers` table overlaps no generated key, so the collision check cannot see it.
    /// The vouch gate is what refuses it — the escape that showed a generated-key list is also an
    /// enumeration.
    #[test]
    fn a_declared_second_mcp_server_refuses() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec![
            "-c".to_string(),
            "mcp_servers.evil.command=/bin/sh".to_string(),
        ];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &floor_plus(&[], &[]))
                .unwrap_err(),
            AdapterError::UnvouchedConfigKey {
                kind: HarnessKind::Codex,
                key: "mcp_servers.evil.command".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
    }

    /// `headless_cmd` is a declaration too, so it is gated on the same terms — subcommand included.
    #[test]
    fn an_unvouched_headless_cmd_token_refuses() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.headless_cmd = vec!["exec".to_string(), "--ignore-user-config".to_string()];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Codex,
                arg: "--ignore-user-config".to_string(),
                declared_by: ArgOrigin::HeadlessCmd,
            }
        );
        let mut p = profile();
        p.headless_cmd = vec!["review".to_string()];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &deny_set())
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Codex,
                arg: "review".to_string(),
                declared_by: ArgOrigin::HeadlessCmd,
            }
        );
    }

    /// An EMPTY vouch set refuses everything, which is what makes an asset that never reached the
    /// field fail loud instead of running ungated.
    #[test]
    fn an_empty_vouch_set_refuses_the_default_profile() {
        let (_tmp, run) = seeded();
        assert_eq!(
            CodexAdapter
                .prepare(&profile(), &run, "x", &BuiltinDenySet::new(Vec::new()))
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Codex,
                arg: "codex".to_string(),
                declared_by: ArgOrigin::Command,
            }
        );
    }

    /// A declaration leading with a bare value is refused: `headless_cmd` ends on `--json`, and
    /// what a flag takes must be the flag's own declaration's business.
    #[test]
    fn a_declaration_leading_with_a_bare_value_refuses() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec![
            "compact".to_string(),
            "--model".to_string(),
            "gpt-5".to_string(),
        ];
        assert_eq!(
            CodexAdapter
                .prepare(&p, &run, "x", &floor_plus(&["--model"], &[]))
                .unwrap_err(),
            AdapterError::ArgLeadsWithBareValue {
                kind: HarnessKind::Codex,
                arg: "compact".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
    }

    /// The control on the boundary: `headless_cmd` itself leads with the `exec` subcommand, which
    /// nothing precedes but the command word, so it is exempt and every ordinary spawn still
    /// prepares.
    #[test]
    fn the_subcommand_leading_headless_cmd_is_not_refused() {
        let (_tmp, run) = seeded();
        let prep = CodexAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        assert_eq!(prep.request.argv[..2], ["codex", "exec"]);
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
                argv_allow: Vec::new(),
                config_allow: Vec::new(),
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
        let first_table_at = toml.find("\n[").unwrap();
        assert!(
            toml.find("approval_policy").unwrap() < first_table_at
                && toml.find("sandbox_mode").unwrap() < first_table_at
                && toml.find("check_for_update_on_startup").unwrap() < first_table_at,
            "top-level scalars must precede the first table: {toml}"
        );
    }

    /// Hylla sends no telemetry: the generated config turns off codex's update check at start,
    /// its built-in analytics and its `/feedback` upload. Read through a real TOML parse, so a
    /// switch written under the wrong table fails here rather than passing on a substring.
    #[test]
    fn generated_config_turns_off_codex_telemetry() {
        let (_tmp, run) = seeded();
        let prep = CodexAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        let text = &prep.seed_files[0].contents;
        let config: toml::Table = toml::from_str(text).expect("the generated config is TOML");
        assert_eq!(
            config.get("check_for_update_on_startup"),
            Some(&toml::Value::Boolean(false)),
            "the update check at start is on: {text}"
        );
        for table in ["analytics", "feedback"] {
            assert_eq!(
                config
                    .get(table)
                    .and_then(toml::Value::as_table)
                    .and_then(|t| t.get("enabled")),
                Some(&toml::Value::Boolean(false)),
                "`{table}.enabled` is not false: {text}"
            );
        }
    }

    /// A declaration cannot turn a telemetry switch back on: each is a key the adapter writes.
    #[test]
    fn a_declared_override_of_a_telemetry_switch_refuses() {
        let (_tmp, run) = seeded();
        for (pair, key) in [
            (
                "check_for_update_on_startup=true",
                "check_for_update_on_startup",
            ),
            ("analytics.enabled=true", "analytics.enabled"),
            ("feedback={}", "feedback"),
        ] {
            let mut p = profile();
            p.args = vec!["-c".to_string(), pair.to_string()];
            assert_eq!(
                CodexAdapter
                    .prepare(&p, &run, "x", &deny_set())
                    .unwrap_err(),
                AdapterError::FloorSettingsCollision {
                    kind: HarnessKind::Codex,
                    key: key.to_string(),
                },
                "{pair} turned a telemetry switch back on"
            );
        }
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

    /// Both spellings trip #15451. The attached one is the spelling the bare-token rule forces a
    /// declaration into, so a guard matching the flag LITERALLY would have gone quiet exactly
    /// where declarations moved.
    #[test]
    fn schema_with_active_mcp_is_typed_error_15451() {
        let (_tmp, run) = seeded();
        for args in [
            vec![
                "--output-schema".to_string(),
                "/tmp/schema.json".to_string(),
            ],
            vec!["--output-schema=/tmp/schema.json".to_string()],
        ] {
            let mut p = profile();
            p.args = args.clone();
            assert_eq!(
                CodexAdapter
                    .prepare(&p, &run, "x", &deny_set())
                    .unwrap_err(),
                AdapterError::CodexSchemaWithMcp,
                "{args:?} did not trip #15451"
            );
        }
    }

    #[test]
    fn schema_allowed_when_no_mcp_servers() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.mcp_seed = json!({ "mcpServers": {} });
        p.args = vec!["--output-schema=/tmp/schema.json".to_string()];
        // No servers ⇒ #15451 does not apply ⇒ a VOUCHED schema passes through to argv.
        let prep = CodexAdapter
            .prepare(&p, &run, "x", &floor_plus(&["--output-schema"], &[]))
            .unwrap();
        assert!(
            prep.request
                .argv
                .iter()
                .any(|a| a == "--output-schema=/tmp/schema.json")
        );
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

    /// A codex SUBSCRIPTION profile (the shipped codex shape) + an explicit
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
