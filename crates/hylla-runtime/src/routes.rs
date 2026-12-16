//! Routes: declared agent kind → the harness tuple that runs it.
//!
//! Holds the ONE translation between the two `HarnessProfile` shapes — the persisted v11 row
//! (`hylla_settings`: `name` + one declared `argv`) and the executable tuple
//! (`hylla_harness`: the `prefix`/`cmd`/`headless_cmd`/`args` split, nested `config_seed`/`api`).
//! It lives HERE because `hylla-harness` bans a `hylla-settings` dep by layering ruling (crate
//! docs); this crate is the caller sitting above both.
//!
//! TRANSLATION ONLY: every value comes from the user's declaration. No provider,
//! model, URL, timeout, or output mode is synthesized here; a shape Hylla cannot express is a
//! typed [`RuntimeError`], never a default.

use std::collections::HashMap;

use hylla_harness::{
    AgentRoute, ApiConfig, AuthMode, BuiltinDenySet, ConfigSeed, DenySetDocument, ExtraSeedFile,
    HarnessKind, HarnessProfile, OutputMode, Policy, SpawnCredentials, ToolDef, UpstreamCommand,
};
use hylla_settings::{
    AgentRouteRow, ApiAuthMode, HarnessProfile as DeclaredProfile,
    OutputMode as DeclaredOutputMode, SettingsDb,
};

use crate::RuntimeError;

/// Lowers a persisted harness declaration into the spawnable tuple.
///
/// **argv is LOSSLESS.** `cmd = argv[0]`, `args = argv[1..]`, `prefix`/`headless_cmd` EMPTY, so
/// both reassemblers — `SpawnRequest::from_profile` (`prefix ++ [cmd] ++ headless_cmd ++ args`)
/// and `adapters::base_argv` (`prefix ++ [cmd] ++ headless_cmd`, adapter appends `args`) —
/// reproduce the declared list element-for-element. Never shell-split, never joined-and-resplit:
/// an element with an embedded space stays ONE element (`profile.rs:5-9`). Empty `argv` has no
/// program to exec → [`RuntimeError::EmptyArgv`].
///
/// Field forks, each decided rather than papered over:
/// - `output_mode`: settings tokens are canonical.`Json→ClaudeJson`, `Jsonl→CodexJsonl`,
///   `Text→Text`. **RISK:** `parser_for_mode` dispatches the real stdout parser on the harness
///   variant, so a wrong arm here silently selects the wrong parser — hence the named test.
/// - `AuthMode`: harness has a third variant `None`; settings can express only two, so `None` is
///   NEVER synthesized here. An absent declaration is not representable upstream (the column is
///   parsed fail-loud), so there is nothing to coerce.
/// - `base_url`: `Option<String>` → `Option<Url>` makes a stored row fallible at READ →
///   [`RuntimeError::InvalidBaseUrl`], never a panic — and never carrying the rejected value,
///   which may embed credentials.
/// - `key_env_var`: `None` → `""` (harness convention for absent); `validate()` then rejects the
///   `api_key` + empty combination, so absence cannot masquerade as a key.
/// - `mcp_seed`: `None` → `Value::Null`, which the adapters hard-fail as
///   `AdapterError::MissingMcpSeed`. Deliberate: fabricating a seed here would be compiled-in
///   isolation policy.
///
/// `env` is copied (always empty on a read row — values are refused at persist);
/// the caller re-injects resolved values at spawn. `name` is the settings primary key and has no
/// harness counterpart — routing keeps it.
///
/// # Errors
/// [`RuntimeError::EmptyArgv`], [`RuntimeError::InvalidBaseUrl`], or
/// [`RuntimeError::Profile`] from the harness's own structural `validate()`.
pub fn to_harness_profile(declared: &DeclaredProfile) -> Result<HarnessProfile, RuntimeError> {
    let (cmd, args) = declared
        .argv
        .split_first()
        .ok_or_else(|| RuntimeError::EmptyArgv {
            name: declared.name.clone(),
        })?;
    let base_url = match declared.api_base_url.as_deref() {
        // Typed `url::ParseError` source, and the rejected value is DROPPED: a base URL may embed
        // credentials, so it must never reach an error's Display/Debug (see the variant's doc).
        Some(raw) => Some(raw.parse().map_err(|source| RuntimeError::InvalidBaseUrl {
            name: declared.name.clone(),
            source,
        })?),
        None => None,
    };
    let profile = HarnessProfile {
        prefix: Vec::new(),
        cmd: cmd.clone(),
        headless_cmd: Vec::new(),
        args: args.to_vec(),
        env: declared.env.clone(),
        cwd: declared.cwd.clone(),
        config_seed: ConfigSeed {
            config_dir: declared.config_dir.clone(),
            mcp_seed: declared.mcp_seed.clone().unwrap_or_default(),
        },
        output_mode: match declared.output_mode {
            DeclaredOutputMode::Json => OutputMode::ClaudeJson,
            DeclaredOutputMode::Jsonl => OutputMode::CodexJsonl,
            DeclaredOutputMode::Text => OutputMode::Text,
        },
        timeout_ms: declared.timeout_ms,
        api: ApiConfig {
            auth_mode: match declared.api_auth_mode {
                ApiAuthMode::Subscription => AuthMode::Subscription,
                ApiAuthMode::ApiKey => AuthMode::ApiKey,
                ApiAuthMode::None => AuthMode::None,
            },
            key_env_var: declared.api_key_env_var.clone().unwrap_or_default(),
            base_url,
        },
    };
    profile.validate()?;
    Ok(profile)
}

/// Resolves the sealed base [`Policy`] — the capability CEILING an overlay may only narrow — a
/// route names, from `settings.db`: its row, else the shipped definition.
///
/// `settings.db` holds the rule: a row is parsed by lagom's own strict document reader and must
/// be sealed, on write and again on read, so an open or half-written ceiling cannot come back
/// from here. Nothing is read from a file.
///
/// # Errors
/// [`RuntimeError::UnknownLagomPolicy`] when neither a row nor a shipped definition declares the
/// name; [`RuntimeError::Settings`] for a stored row that fails the rule.
pub async fn resolve_base_policy(
    db: &SettingsDb,
    agent_type: &str,
    name: &str,
) -> Result<Policy, RuntimeError> {
    db.lagom_policy(name)
        .await?
        .map(|entry| entry.policy)
        .ok_or_else(|| RuntimeError::UnknownLagomPolicy {
            agent_type: agent_type.to_owned(),
            name: name.to_owned(),
        })
}

/// Resolves the DECLARED builtin-tool deny set a route names, from `settings.db`: its row, else
/// the shipped definition.
///
/// NOTHING is defaulted — a name that resolves to nothing refuses rather than yielding an empty
/// set, because an empty set is a legal DECLARATION meaning "deny nothing" and
/// must never arise from a failed lookup.
///
/// The set it returns is the WEAKER of Hylla's two tool mechanisms and must not be read as the
/// stronger one. [`resolve_base_policy`] seals Hylla's OWN MCP tools, server-side, with pinned
/// arguments; this governs the harness's BUILTIN tools, which never reach Hylla, and is enforced
/// only by the harness refusing the call.
///
/// # Errors
/// [`RuntimeError::UnknownDenySet`]; [`RuntimeError::DenySetFloor`] when the harness's own env
/// rule refuses the set; [`RuntimeError::Settings`] for a stored row that fails the rule.
pub async fn resolve_deny_set(
    db: &SettingsDb,
    agent_type: &str,
    name: &str,
) -> Result<BuiltinDenySet, RuntimeError> {
    let entry = db
        .deny_set(name)
        .await?
        .ok_or_else(|| RuntimeError::UnknownDenySet {
            agent_type: agent_type.to_owned(),
            name: name.to_owned(),
        })?;
    let floor = to_builtin_deny_set(entry.deny_set);
    floor
        .check_env()
        .map_err(|source| RuntimeError::DenySetFloor {
            name: name.to_owned(),
            source,
        })?;
    Ok(floor)
}

/// The stored deny set as the harness's floor. Both sides are spelled out field by field with no
/// rest pattern, so a field added to either fails to compile here rather than being dropped.
#[must_use]
pub fn to_builtin_deny_set(stored: hylla_settings::DenySetDocument) -> BuiltinDenySet {
    let hylla_settings::DenySetDocument {
        deny,
        allow,
        args,
        settings,
        argv_allow,
        config_allow,
    } = stored;
    BuiltinDenySet::from(DenySetDocument {
        deny,
        allow,
        args,
        settings,
        argv_allow,
        config_allow,
    })
}

/// The spawn-scoped half of an [`AgentRoute`] — everything the `agent_routes` row deliberately
/// does not hold (`migrate.rs` `DDL_V12` docs): identity and content that varies per SPAWN, not
/// per route, so a column for it would be a second source of truth or compiled-in policy.
///
/// Taken as ONE argument rather than six so the lowering's row-derived half stays legible at the
/// call site: the caller supplies this whole struct, and everything else comes off the row.
#[derive(Debug, Clone)]
pub struct SpawnInputs {
    /// TRUSTED prompt text. Rendered by the caller from the prompt registry (per node-type ×
    /// action × profile); never synthesized here, where a fallback would be compiled-in policy.
    pub task_text: String,
    /// Isolated agent identity recorded on the audit run — minted per spawn.
    pub agent_id: String,
    /// Live `tools/list` schemas the authority compiler reads. Probed from the upstream at spawn,
    /// so it can only ever be caller-supplied.
    pub pin_tools: Vec<ToolDef>,
    /// Bind a fixed GDD write identity on the upstream.
    pub bind_gdd_identity: bool,
    /// Spawn-time auth. NEVER persisted: a credential has a home in the environment and none on
    /// disk.
    pub credentials: SpawnCredentials,
    /// Extra opaque files seeded into the run tree before spawn (rendered usage skills).
    pub extra_seed_files: Vec<ExtraSeedFile>,
}

/// Lowers a persisted `agent_routes` row into the spawnable [`AgentRoute`].
///
/// The table stores the DECLARATION; this resolves it. Six route
/// fields come off the row (`kind`, the `profile_name` referent, `model`, the `base_policy_ref`
/// ceiling, the `deny_set_ref` floor, and the `upstream_command`/`upstream_args` pair); the other
/// six are per-SPAWN and arrive in [`SpawnInputs`].
///
/// The two named documents are different mechanisms and are resolved separately on purpose:
/// `base_policy_ref` seals Hylla's own MCP tools server-side with pinned arguments, while
/// `deny_set_ref` names the harness's BUILTIN deny list, which Hylla never enforces and the
/// harness refuses on its own. Neither substitutes for the other. Both resolve from
/// `settings.db`; no file is read.
///
/// **`upstream_env_names` IS NOT LOWERED, AND THAT IS THE POINT.** `UpstreamCommand::env` carries
/// name→VALUE pairs and the whole command is serialized into the persisted `MintRecord`, where
/// `persist_mint`'s `reject_persisted_env` refuses ANY env entry before a byte is written. So a
/// value resolved here would either land on disk or hard-fail the mint; the declared NAMES stay on
/// the row the caller already holds. The live `tools/list` probe resolves them onto its own
/// spawn-scoped command ([`crate::step::probe_route_inputs`]); the gated upstream this route
/// spawns carries none of them.
///
/// Nothing is defaulted: an unresolvable referent is a typed refusal, never a partially-populated
/// route, because a route that silently substituted a profile or an open ceiling would spawn an
/// agent under authority its declaration never granted.
///
/// **A `{hylla}` UPSTREAM STAYS UNRESOLVED HERE.** Only a run knows its host's binary, so the
/// command is filled in by that run's [`crate::serve_binding::RunServe`] at probe and at spawn; a
/// caller spawning this route directly must do the same, or the spawn fails naming `{hylla}`.
///
/// # Errors
/// [`RuntimeError::UnknownHarnessKind`], [`RuntimeError::UnknownProfile`],
/// [`RuntimeError::Settings`] from the profile read, whatever [`to_harness_profile`] refuses for
/// the referenced profile, and whatever [`resolve_base_policy`] and [`resolve_deny_set`] refuse.
pub async fn to_agent_route(
    db: &SettingsDb,
    row: &AgentRouteRow,
    spawn: SpawnInputs,
) -> Result<AgentRoute, RuntimeError> {
    Ok(lower_route(db, row).await?.with_spawn(spawn))
}

/// The ROW-DERIVED half of an [`AgentRoute`]: everything one `agent_routes` row and its referents
/// decide, and nothing that varies per spawn. Resolved once per run so every step instance of a
/// route spawns under the same declaration even if the row is edited mid-run.
#[derive(Debug, Clone)]
pub struct DeclaredRoute {
    kind: HarnessKind,
    profile: HarnessProfile,
    model: String,
    base_policy: Policy,
    deny_tools: BuiltinDenySet,
    upstream: UpstreamCommand,
    passed_env: Vec<String>,
    effort: Option<String>,
}

impl DeclaredRoute {
    /// The lowered harness tuple — the spawn-time credential resolution reads its declared
    /// auth mode and key variable NAME.
    pub fn profile(&self) -> &HarnessProfile {
        &self.profile
    }

    /// The variable NAMES the profile passes from the spawning environment. The harness tuple
    /// carries only spawn-time values, so the names ride here until the spawn reads them.
    pub fn passed_env(&self) -> &[String] {
        &self.passed_env
    }

    /// The sealed ceiling this route's agents run under.
    pub fn base_policy(&self) -> &Policy {
        &self.base_policy
    }

    /// The adapter this route's declared `kind` resolved to — read by the spawner to pick the
    /// RunDir destination that harness reaches the seeded agent protocol through.
    pub fn kind(&self) -> HarnessKind {
        self.kind
    }

    /// Joins the row-derived half with one spawn's caller half.
    pub fn with_spawn(self, spawn: SpawnInputs) -> AgentRoute {
        AgentRoute {
            kind: self.kind,
            profile: self.profile,
            task_text: spawn.task_text,
            model: self.model,
            agent_id: spawn.agent_id,
            base_policy: self.base_policy,
            deny_tools: self.deny_tools,
            pin_tools: spawn.pin_tools,
            upstream: self.upstream,
            bind_gdd_identity: spawn.bind_gdd_identity,
            // A card belongs to a workflow step, which only the step spawner knows.
            card_id: None,
            // A node belongs to a one-node dispatch, which only the step spawner drives.
            node: None,
            effort: self.effort,
            credentials: spawn.credentials,
            extra_seed_files: spawn.extra_seed_files,
        }
    }
}

/// Lowers the row-derived half of a persisted route. See [`to_agent_route`] for why
/// `upstream_env_names` is not lowered and why nothing is defaulted.
///
/// The route's model is written into the profile's argv at its [`MODEL_PLACEHOLDER`], so the model
/// the audit records is the model the harness is told to run.
///
/// # Errors
/// As [`to_agent_route`], plus [`RuntimeError::BlankModel`],
/// [`RuntimeError::ModelHasNoPlace`], [`RuntimeError::MalformedEffort`],
/// [`RuntimeError::UpstreamRunBinding`] and [`RuntimeError::HostUpstreamNotServe`].
pub async fn lower_route(
    db: &SettingsDb,
    row: &AgentRouteRow,
) -> Result<DeclaredRoute, RuntimeError> {
    let kind = harness_kind(row)?;
    // A route with no profile names nothing to resolve; it gets its own refusal.
    let profile_name = row.profile()?;
    let declared =
        db.harness_get(profile_name)
            .await?
            .ok_or_else(|| RuntimeError::UnknownProfile {
                agent_type: row.agent_type.clone(),
                profile_name: profile_name.to_owned(),
            })?;
    let mut profile = to_harness_profile(&declared)?;
    output_mode_agrees(kind, &declared, row, profile_name)?;
    place_model(&mut profile, row, profile_name)?;
    let base_policy = resolve_base_policy(db, &row.agent_type, &row.base_policy_ref).await?;
    // ABSENCE is refused, never filled in: a compiled fallback breaks the hardcode-nothing
    // rule, and an empty fallback is a full shell.
    let deny_ref = row
        .deny_set_ref
        .as_ref()
        .ok_or_else(|| RuntimeError::MissingDenySetRef {
            agent_type: row.agent_type.clone(),
        })?;
    let deny_tools = resolve_deny_set(db, &row.agent_type, deny_ref).await?;
    crate::serve_binding::refuse_run_bindings(&row.agent_type, &row.upstream_args)?;
    crate::serve_binding::refuse_host_upstream_not_serving(
        &row.agent_type,
        &row.upstream_command,
        &row.upstream_args,
    )?;
    if let Some(effort) = &row.effort
        && (effort.is_empty() || effort.chars().any(char::is_whitespace))
    {
        return Err(RuntimeError::MalformedEffort {
            agent_type: row.agent_type.clone(),
        });
    }

    Ok(DeclaredRoute {
        kind,
        profile,
        model: row.model.clone(),
        base_policy,
        deny_tools,
        upstream: UpstreamCommand {
            command: row.upstream_command.clone(),
            args: row.upstream_args.clone(),
            env: Vec::new(),
        },
        passed_env: declared.env_names,
        effort: row.effort.clone(),
    })
}

/// Refuses a claude profile whose declared `output_mode` and argv disagree.
///
/// `json` selects the stream-json parser, and claude writes that stream only when asked for
/// `stream-json` output, which under `-p` it refuses without `--verbose`; a `text` profile asking
/// for `stream-json` would hand the text parser a JSON stream as the result. Checked at lowering,
/// before any spawn, so the refusal costs no tokens. The flag spellings are claude's own CLI, the
/// same surface the parser is written against; other kinds declare their own framing.
///
/// # Errors
/// [`RuntimeError::OutputModeDisagreesWithArgv`] naming what the argv lacks or carries.
fn output_mode_agrees(
    kind: HarnessKind,
    declared: &DeclaredProfile,
    row: &AgentRouteRow,
    profile_name: &str,
) -> Result<(), RuntimeError> {
    if kind != HarnessKind::Claude {
        return Ok(());
    }
    let argv = &declared.argv;
    let asks_stream_json = argv.iter().any(|a| a == "--output-format=stream-json")
        || argv
            .windows(2)
            .any(|w| w[0] == "--output-format" && w[1] == "stream-json");
    let problem = match declared.output_mode {
        DeclaredOutputMode::Json if !asks_stream_json => {
            Some("does not ask for --output-format=stream-json")
        }
        DeclaredOutputMode::Json if !argv.iter().any(|a| a == "--verbose") => {
            Some("lacks --verbose, without which claude -p refuses stream-json")
        }
        DeclaredOutputMode::Text if asks_stream_json => {
            Some("asks for --output-format=stream-json, which the text parser would misread")
        }
        _ => None,
    };
    match problem {
        None => Ok(()),
        Some(problem) => Err(RuntimeError::OutputModeDisagreesWithArgv {
            agent_type: row.agent_type.clone(),
            profile_name: profile_name.to_owned(),
            output_mode: declared.output_mode.as_str(),
            kind: row.kind.clone(),
            problem,
        }),
    }
}

pub use hylla_settings::MODEL_PLACEHOLDER;

/// Substitutes the route's declared model for every [`MODEL_PLACEHOLDER`] in the lowered argv.
///
/// The audit row records `row.model`; filling the argv from the SAME value is what makes the
/// audited model and the running model one fact. A profile with no placeholder is refused rather
/// than spawned, because the harness would then run its own default under an audit naming another.
///
/// # Errors
/// [`RuntimeError::BlankModel`] for a blank model; [`RuntimeError::ModelHasNoPlace`] when no argv
/// element carries the placeholder.
fn place_model(
    profile: &mut HarnessProfile,
    row: &AgentRouteRow,
    profile_name: &str,
) -> Result<(), RuntimeError> {
    if row.model.trim().is_empty() {
        return Err(RuntimeError::BlankModel {
            agent_type: row.agent_type.clone(),
        });
    }
    let mut placed = false;
    let elements = profile
        .prefix
        .iter_mut()
        .chain(std::iter::once(&mut profile.cmd))
        .chain(profile.headless_cmd.iter_mut())
        .chain(profile.args.iter_mut());
    for element in elements {
        if element.contains(MODEL_PLACEHOLDER) {
            *element = element.replace(MODEL_PLACEHOLDER, &row.model);
            placed = true;
        }
    }
    if placed {
        Ok(())
    } else {
        Err(RuntimeError::ModelHasNoPlace {
            agent_type: row.agent_type.clone(),
            profile_name: profile_name.to_owned(),
            placeholder: MODEL_PLACEHOLDER,
        })
    }
}

/// The half of a route's spawn inputs that is the SAME for every step instance of that route:
/// the live tool schemas its upstream advertises, whether a fixed GDD write identity binds, and
/// the extra files seeded into each run tree. Task text, identity and credentials are per step
/// instance and are built at spawn, never here.
#[derive(Debug, Clone)]
pub struct RouteInputs {
    /// Live `tools/list` schemas the authority compiler pins against.
    pub pin_tools: Vec<ToolDef>,
    /// Bind a fixed GDD write identity on the upstream.
    pub bind_gdd_identity: bool,
    /// Extra opaque files seeded into every run tree of this route.
    pub extra_seed_files: Vec<ExtraSeedFile>,
    /// The route's declared upstream as HYLLA opens it for itself, to drive a one-node dispatch.
    /// `None` refuses such a step rather than letting an agent read the feed in Hylla's place.
    pub driver: Option<RouteDriver>,
}

/// A route's declared upstream, env values resolved for this run, plus the bound on every call
/// Hylla makes to it. Spawn-scoped: never persisted.
#[derive(Clone)]
pub struct RouteDriver {
    /// The declared upstream, carrying the values of exactly its declared variable names.
    pub upstream: hylla_harness::UpstreamCommand,
    /// The ceiling on each call.
    pub ceiling: std::time::Duration,
    /// Run-tree base the driven server's own RunDir is minted under; its workspace is the
    /// server's working dir, as an agent's is.
    pub run_root: String,
}

impl std::fmt::Debug for RouteDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RouteDriver")
            .field("command", &self.upstream.command)
            .field("ceiling", &self.ceiling)
            .field("run_root", &self.run_root)
            .finish_non_exhaustive()
    }
}

/// Resolves EVERY persisted `agent_routes` row into the spawn table a workflow run keys by
/// `agent_type` — the whole-table half of [`to_agent_route`], and the last structural step before a
/// run is composed from real persisted declarations rather than hand-built values.
///
/// The read is LIMIT-LESS: `routes_list(None)` cursor-drains and its `Listing::truncated` is
/// documented `false` for a fully drained read, so the table is the complete declaration and there
/// is no cap to report.
///
/// `inputs` supplies the per-SPAWN half for each key. It is caller-owned rather than sourced here
/// for the reason `agent_routes` omits those six columns: `task_text`, identity, live tool schemas
/// and credentials are not per-route state, and a value invented here would be exactly the
/// compiled-in policy the hardcode-nothing rule forbids. Extra keys in `inputs` naming no persisted route are
/// IGNORED — the declaration on disk is what decides which routes exist.
///
/// **EVERY row is checked for its caller half BEFORE any route is lowered**, so a missing entry
/// cannot yield a table holding some routes and a half-populated one for the rest. Refusal is the
/// only alternative to synthesizing the absent half.
///
/// # Errors
/// [`RuntimeError::MissingSpawnInputs`] naming the unsupplied key, [`RuntimeError::Settings`] from
/// the table read, and whatever [`to_agent_route`] refuses for any single row.
pub async fn resolve_route_table(
    db: &SettingsDb,
    inputs: &HashMap<String, SpawnInputs>,
) -> Result<HashMap<String, AgentRoute>, RuntimeError> {
    let rows = db.routes_list(None).await?.items;

    let mut pending = Vec::with_capacity(rows.len());
    for row in &rows {
        let spawn =
            inputs
                .get(&row.agent_type)
                .ok_or_else(|| RuntimeError::MissingSpawnInputs {
                    agent_type: row.agent_type.clone(),
                })?;
        pending.push((row, spawn.clone()));
    }

    let mut table = HashMap::with_capacity(pending.len());
    for (row, spawn) in pending {
        let route = to_agent_route(db, row, spawn).await?;
        table.insert(row.agent_type.clone(), route);
    }
    Ok(table)
}

/// Resolves the row's declared `kind` label to the adapter that drives it.
///
/// The column is stored verbatim because no compiled vocabulary decides which kinds may be
/// DECLARED (`routes.rs` column docs); [`HarnessKind`] is nevertheless the set this build ships
/// adapters for, so a label outside it is a refusal rather than a substituted adapter — spawning
/// the wrong harness would run the declaration under a contract it was never written against. The
/// labels match the audit `harness` column, so a row and its audit rows read the same.
///
/// The rejected label is NAMED: it is a vocabulary token, not caller content, and a refusal that
/// hides which spelling failed cannot be acted on.
fn harness_kind(row: &AgentRouteRow) -> Result<HarnessKind, RuntimeError> {
    match row.kind.as_str() {
        "claude" => Ok(HarnessKind::Claude),
        "codex" => Ok(HarnessKind::Codex),
        "omp" => Ok(HarnessKind::Omp),
        _ => Err(RuntimeError::UnknownHarnessKind {
            agent_type: row.agent_type.clone(),
            kind: row.kind.clone(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use hylla_harness::{HarnessProfileError, RunDir, SpawnRequest};
    use pretty_assertions::assert_eq;
    use time::OffsetDateTime;

    use super::*;

    /// One declared row. `argv[2]` carries an EMBEDDED SPACE — the round-trip lock's whole point
    /// (a shell-split or join-and-resplit would return four elements, never three).
    ///
    /// `config_dir` is a `Utf8PathBuf` and `camino` is not a declared dep here; `RunDir::new` is
    /// pure path arithmetic (no I/O, `rundir.rs:72-76`) so it mints one without adding a dep.
    fn declared() -> DeclaredProfile {
        DeclaredProfile {
            name: "claude".to_string(),
            argv: vec![
                "claude".to_string(),
                "-p".to_string(),
                "two words".to_string(),
            ],
            env: BTreeMap::new(),
            env_names: Vec::new(),
            cwd: None,
            config_dir: RunDir::new("/tmp/hylla-runtime-routes", "cfg").workspace(),
            mcp_seed: None,
            output_mode: DeclaredOutputMode::Json,
            timeout_ms: 120_000,
            api_auth_mode: ApiAuthMode::Subscription,
            api_key_env_var: None,
            api_base_url: None,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    /// PART 1 oracle: a base URL may embed credentials, so no rendering of the
    /// error may echo the rejected value. Invalid port forces the parse failure. Mirrors the
    /// assertion style of `hylla-settings/src/harness.rs` `reject_env_values`.
    #[test]
    fn invalid_base_url_error_never_echoes_the_rejected_value() {
        let mut row = declared();
        row.api_base_url = Some("http://user:s3cr3t-value@host:99999/".to_string());

        let err = to_harness_profile(&row).expect_err("invalid port must be rejected");

        let rendered = format!("{err} {err:?} {err:#}");
        // Positive control: the rendering IS non-vacuous (it carries the row key), so the
        // negative below cannot pass merely because nothing was rendered.
        assert!(rendered.contains("claude"), "vacuous rendering: {rendered}");
        assert!(
            !rendered.contains("s3cr3t-value"),
            "error rendering leaked the rejected value: {rendered}"
        );
        match err {
            RuntimeError::InvalidBaseUrl { name, source } => {
                assert_eq!(name, "claude");
                assert_eq!(source, url::ParseError::InvalidPort);
            }
            other => panic!("expected InvalidBaseUrl, got {other:?}"),
        }
    }

    /// PART 2: LOSSLESS argv, proved by driving the REAL reassembler
    /// (`SpawnRequest::from_profile`) against a REAL seeded `RunDir` — re-implementing the concat
    /// here would only prove the same expression can be written twice.
    #[tokio::test]
    async fn argv_round_trips_element_for_element_through_spawn_request() {
        let base = std::env::temp_dir();
        let base = base.to_str().expect("temp dir must be utf8");
        let run_id = format!(
            "hylla-runtime-routes-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock after epoch")
                .as_nanos()
        );
        let dir = RunDir::new(base, run_id)
            .seed()
            .await
            .expect("seed run dir");

        let row = declared();
        let profile = to_harness_profile(&row).expect("declared row lowers");
        let request = SpawnRequest::from_profile(&profile, &dir);

        assert_eq!(request.argv, row.argv);
        assert_eq!(
            request.argv.len(),
            3,
            "embedded space must stay ONE element"
        );
    }

    /// PART 3.1: `output_mode` selects the real stdout parser (`parser_for_mode`), so a wrong arm
    /// silently misparses agent output. All three declared tokens asserted.
    #[test]
    fn output_mode_maps_every_declared_token() {
        for (declared_mode, expected) in [
            (DeclaredOutputMode::Json, OutputMode::ClaudeJson),
            (DeclaredOutputMode::Jsonl, OutputMode::CodexJsonl),
            (DeclaredOutputMode::Text, OutputMode::Text),
        ] {
            let mut row = declared();
            row.output_mode = declared_mode;
            let profile = to_harness_profile(&row).expect("row lowers");
            assert_eq!(profile.output_mode, expected);
        }
    }

    /// PART 3.2: every declarable auth token lowers to its own spawn-side arm, so a
    /// no-auth declaration reaches the runner as no-auth rather than as a default.
    #[test]
    fn auth_mode_maps_every_declarable_arm() {
        let mut sub = declared();
        sub.api_auth_mode = ApiAuthMode::Subscription;
        assert_eq!(
            to_harness_profile(&sub).expect("row lowers").api.auth_mode,
            AuthMode::Subscription
        );

        let mut key = declared();
        key.api_auth_mode = ApiAuthMode::ApiKey;
        key.api_key_env_var = Some("ANTHROPIC_API_KEY".to_string());
        assert_eq!(
            to_harness_profile(&key).expect("row lowers").api.auth_mode,
            AuthMode::ApiKey
        );

        let mut no_auth = declared();
        no_auth.api_auth_mode = ApiAuthMode::None;
        assert_eq!(
            to_harness_profile(&no_auth)
                .expect("row lowers")
                .api
                .auth_mode,
            AuthMode::None
        );
    }

    /// PART 3.3: absent `key_env_var` lowers to `""`, and `validate()` REJECTS that under
    /// api-key auth — absence can never masquerade as a declared key.
    #[test]
    fn absent_key_env_var_is_empty_and_rejected_under_api_key_auth() {
        let sub = declared();
        assert_eq!(
            to_harness_profile(&sub)
                .expect("row lowers")
                .api
                .key_env_var,
            ""
        );

        let mut key = declared();
        key.api_auth_mode = ApiAuthMode::ApiKey;
        key.api_key_env_var = None;
        match to_harness_profile(&key).expect_err("api_key + empty must fail") {
            RuntimeError::Profile(HarnessProfileError::MissingKeyEnvVar) => {}
            other => panic!("expected MissingKeyEnvVar, got {other:?}"),
        }
    }

    /// PART 3.4: absent `mcp_seed` lowers to JSON `Null`, which the adapters hard-fail as
    /// `AdapterError::MissingMcpSeed`. Fabricating a seed here would be compiled-in isolation
    /// policy — the null is the DECLARED absence, surfaced.
    #[test]
    fn absent_mcp_seed_lowers_to_json_null() {
        let profile = to_harness_profile(&declared()).expect("row lowers");
        assert!(profile.config_seed.mcp_seed.is_null());
    }

    /// The shipped `enrichment` ceiling, resolved the way a spawn resolves it: from a fresh
    /// `settings.db` holding no row, so the shipped definition answers.
    async fn shipped_enrichment() -> Policy {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        resolve_base_policy(&db, "test", "enrichment")
            .await
            .expect("the shipped ceiling resolves")
    }

    /// THE ORACLE: the sealed ceiling actually reaches the caller. `Drop` is neither the serde
    /// default nor `Policy::default()`/`passthrough()`, so any implementation that parses nothing,
    /// or defaults, reads `Keep` and fails here — the allowlist degrading to open is the whole
    /// hazard the resolution exists to prevent.
    ///
    /// `Presence` is not nameable in this crate (only `Policy` crosses via `hylla-harness`), so
    /// the two presences are taken from the constructors that define them.
    #[tokio::test]
    async fn sealed_base_policy_resolves_drop_and_keeps_the_three_declared_tools() {
        let drop = Policy::sealed().default_presence;
        let keep = Policy::passthrough().default_presence;
        // Positive control: the two presences are distinct, so the assertions below cannot pass
        // by the constructors collapsing onto one value.
        assert_ne!(drop, keep, "sealed and passthrough presences must differ");

        let policy = shipped_enrichment().await;

        assert_eq!(policy.default_presence, drop);
        // The ceiling SET, not a subset: a fourth keep tool added to the shipped projection is a
        // WIDENING of the shipped authority boundary, and the per-key lookups below cannot see it.
        assert_eq!(policy.tools.len(), 3, "shipped ceiling changed size");
        for tool in [
            "hylla_enrichment_context",
            "hylla_submit_summary",
            "hylla_enrichment_ready",
        ] {
            let declared_tool = policy
                .tools
                .get(tool)
                .unwrap_or_else(|| panic!("{tool} missing from the loaded ceiling"));
            assert_eq!(declared_tool.presence, Some(keep), "{tool}");
        }
    }

    /// The shipped summary ceiling serves no search and no free node read, judged by lagom's own
    /// projection over an upstream that advertises both: a ceiling keeping them widens past the
    /// shipped one and is refused naming them. Control: the shipped ceiling against itself.
    #[tokio::test]
    async fn the_summary_ceiling_serves_no_search_and_no_free_node_read() {
        let upstream: Vec<ToolDef> = [
            "hylla_enrichment_context",
            "hylla_submit_summary",
            "hylla_enrichment_ready",
            "hylla_search",
            "hylla_node_full",
        ]
        .into_iter()
        .map(|name| {
            serde_json::from_value(serde_json::json!({
                "name": name,
                "inputSchema": { "type": "object", "properties": {} }
            }))
            .expect("tool def")
        })
        .collect();
        let shipped = shipped_enrichment().await;
        hylla_harness::verify_narrows(&upstream, &shipped, &shipped).expect("control");

        let db = SettingsDb::open_in_memory().await.expect("open settings");
        let mut doc = serde_json::to_value(&shipped).expect("policy serializes");
        doc["lagom_policy"] = serde_json::json!(1);
        for tool in ["hylla_search", "hylla_node_full"] {
            doc["tools"][tool] = serde_json::json!({ "presence": "keep" });
        }
        db.lagom_policy_set("widened", &doc.to_string())
            .await
            .expect("a sealed ceiling that keeps more is still a valid declaration");
        let widened = resolve_base_policy(&db, "test", "widened")
            .await
            .expect("the stored ceiling resolves");

        match hylla_harness::verify_narrows(&upstream, &shipped, &widened) {
            Err(hylla_harness::GateError::ProjectionWidens(extra)) => {
                assert_eq!(extra, "hylla_search, hylla_node_full");
            }
            other => panic!("the shipped ceiling must exclude both: {other:?}"),
        }
    }

    /// THE ORACLE: a stored ceiling whose default presence is `keep` is an open ceiling and never
    /// comes back from resolution. The write door refuses one, so the row is written past it —
    /// the shape another build or a hand edit leaves — and the read refuses it too.
    ///
    /// Control: the shipped sealed ceiling still resolves, so a refusal that fires on everything
    /// cannot pass the negative half vacuously.
    #[tokio::test]
    async fn an_open_stored_ceiling_is_refused_never_installed_as_the_ceiling() {
        assert_eq!(
            shipped_enrichment().await.default_presence,
            Policy::sealed().default_presence
        );
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        for (name, row) in [
            (
                "open",
                serde_json::json!({"lagom_policy": 1, "default_presence": "keep", "tools": {}}),
            ),
            (
                "no-default",
                serde_json::json!({"lagom_policy": 1, "tools": {}}),
            ),
        ] {
            db.setting_set(
                &format!("{}{name}", hylla_settings::LAGOM_POLICY_PREFIX),
                &row,
            )
            .await
            .expect("raw row");
            let err = resolve_base_policy(&db, "test", name)
                .await
                .expect_err("an open or half-written ceiling must refuse");
            let rendered = format!("{err}");
            assert!(
                rendered.contains(name),
                "refusal omits the name: {rendered}"
            );
            assert!(
                matches!(
                    err,
                    RuntimeError::Settings(hylla_settings::SettingsError::CorruptRow(_))
                ),
                "{name}: {err:?}"
            );
        }
    }

    /// GUARD: a name nothing declares is a typed refusal naming it, never an empty or default
    /// `Policy` — a silently-empty ceiling under `Keep` is an OPEN sandbox.
    #[tokio::test]
    async fn an_undeclared_ceiling_is_a_typed_refusal_naming_it() {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        match resolve_base_policy(&db, "enricher", "no-such").await {
            Err(RuntimeError::UnknownLagomPolicy { agent_type, name }) => {
                assert_eq!(agent_type, "enricher");
                assert_eq!(name, "no-such");
            }
            other => panic!("expected UnknownLagomPolicy, got {other:?}"),
        }
    }

    /// A file path a pre-settings route kept — one the migration could not prove is a shipped
    /// asset — is refused naming the path, never resolved to the shipped asset of the same file
    /// name, which may not be what the file held.
    #[tokio::test]
    async fn a_kept_file_path_ref_is_refused_naming_the_path() {
        let db = SettingsDb::open_in_memory().await.expect("open settings");
        for path in ["/abs/summary.toml", "packaging/lagom/summary.toml"] {
            let err = resolve_base_policy(&db, "enricher", path)
                .await
                .expect_err("a file path is not a declared name");
            assert!(
                matches!(err, RuntimeError::UnknownLagomPolicy { ref name, .. } if name == path),
                "{err:?}"
            );
            let rendered = err.to_string();
            assert!(rendered.contains(path), "{rendered}");
            assert!(
                rendered.contains("hylla settings set lagom.policy."),
                "{rendered}"
            );
        }
        let err = resolve_deny_set(&db, "enricher", "/abs/deny/claude-summary.toml")
            .await
            .expect_err("a file path is not a declared name");
        assert!(
            err.to_string().contains("/abs/deny/claude-summary.toml"),
            "{err}"
        );
    }

    // -----------------------------------------------------------------------
    // to_agent_route — the persisted row → spawnable route lowering
    // -----------------------------------------------------------------------

    /// The `harness_profiles` referent every route below names.
    const PROFILE: &str = "lowering-profile";
    /// Synthetic env NAME the route declares, and a VALUE shaped so nothing real resembles it.
    /// The variable is SET in-process by the secrets test, so a lowering that resolved it would
    /// have something to leak — an unset variable would pass that test vacuously.
    const ENV_NAME: &str = "SYNTHETIC_LOWERING_TOKEN";
    const ENV_VALUE: &str = "synthetic-not-a-real-key-lowering";

    /// A real ON-DISK settings.db. In-memory would not prove what `routes_set` persists.
    async fn on_disk(dir: &tempfile::TempDir) -> hylla_settings::SettingsDb {
        let path = dir.path().join("settings.db");
        let path = path.to_str().expect("temp path is utf8").to_owned();
        hylla_settings::SettingsDb::open(path.as_str())
            .await
            .expect("open settings.db")
    }

    /// The declared profile a route resolves to. `argv[2]` carries an embedded space so a
    /// re-split is visible, and the program name is distinctive so a substituted default is too.
    fn profile_row(name: &str, argv: Vec<String>) -> DeclaredProfile {
        DeclaredProfile {
            name: name.to_string(),
            argv,
            ..declared()
        }
    }

    /// A one-program argv that places the route's model, as every lowerable profile must.
    fn placed_argv(program: &str) -> Vec<String> {
        vec![
            program.to_string(),
            "--model".to_string(),
            MODEL_PLACEHOLDER.to_string(),
        ]
    }

    /// The declared route. EVERY row-derived field carries a value no default could produce:
    /// `codex` is not the seeded default kind, `researcher` is not the enrichment ceiling the
    /// sibling tests resolve, and the model/upstream strings appear nowhere else in the crate.
    fn route_row(agent_type: &str) -> AgentRouteRow {
        AgentRouteRow {
            agent_type: agent_type.to_owned(),
            kind: "codex".to_owned(),
            profile_name: Some(PROFILE.to_owned()),
            model: "declared-lowering-model".to_owned(),
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "declared-upstream".to_owned(),
            upstream_args: vec!["serve".to_owned(), "two words".to_owned()],
            upstream_env_names: vec![ENV_NAME.to_owned()],
            updated_at: OffsetDateTime::UNIX_EPOCH,
            deny_set_ref: Some("codex-default".to_owned()),
            effort: None,
            max_turns: None,
        }
    }

    /// The caller half — values distinct from every row-derived one, so a lowering that crossed
    /// the two halves is visible rather than masked.
    fn spawn_inputs() -> SpawnInputs {
        SpawnInputs {
            task_text: "declared task text".to_string(),
            agent_id: "agent-lowering-oracle".to_string(),
            pin_tools: Vec::new(),
            bind_gdd_identity: false,
            credentials: SpawnCredentials::None,
            extra_seed_files: Vec::new(),
        }
    }

    /// Tool key SET of a loaded ceiling — the projection's identity, independent of ordering.
    fn tool_names(policy: &Policy) -> std::collections::BTreeSet<String> {
        policy.tools.keys().cloned().collect()
    }

    /// Persist the referent profile and the route, then read the route BACK. The lowering is
    /// always driven from the read-back row: a hand-built row would prove nothing about what
    /// `routes_set` actually stores.
    async fn seeded(
        db: &hylla_settings::SettingsDb,
        argv: Vec<String>,
        row: &AgentRouteRow,
    ) -> AgentRouteRow {
        db.harness_upsert(&profile_row(PROFILE, argv))
            .await
            .expect("persist the referent profile");
        db.routes_set(row).await.expect("persist the route");
        db.routes_get(&row.agent_type)
            .await
            .expect("read the route")
            .expect("the route exists")
    }

    /// THE ORACLE: every row-derived field of the lowered route carries the DECLARED value.
    ///
    /// Each assertion is discriminating on its own — no asserted value is a default, a literal
    /// this crate produces elsewhere, or equal to another field — so replacing any single
    /// row-derived expression with a constant fails HERE rather than downstream.
    ///
    /// The ceiling is compared as a SET against the same asset loaded directly, with the OTHER
    /// shipped projection as the discriminator: without that `assert_ne`, a hardcoded ref would
    /// pass whenever the two projections happened to agree.
    #[tokio::test]
    async fn a_persisted_route_lowers_with_every_declared_value_carried() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let declared_route = route_row("enricher");
        let read = seeded(
            &db,
            vec![
                "lowering-program".to_string(),
                "--declared".to_string(),
                "two words".to_string(),
                "--model".to_string(),
                MODEL_PLACEHOLDER.to_string(),
            ],
            &declared_route,
        )
        .await;

        let route = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect("a declared route lowers");

        assert_eq!(route.kind, HarnessKind::Codex);
        assert_eq!(route.model, declared_route.model);
        assert_eq!(route.upstream.command, declared_route.upstream_command);
        assert_eq!(route.upstream.args, declared_route.upstream_args);
        // The referent's OWN argv reached the tuple: `cmd` + `args`, embedded space intact, and
        // the route's model filled in where the profile placed it.
        assert_eq!(route.profile.cmd, "lowering-program");
        assert_eq!(
            route.profile.args,
            vec![
                "--declared",
                "two words",
                "--model",
                "declared-lowering-model"
            ]
        );

        let expected = resolve_base_policy(&db, "test", &declared_route.base_policy_ref)
            .await
            .expect("the declared ceiling resolves");
        let other = shipped_enrichment().await;
        assert_ne!(
            tool_names(&expected),
            tool_names(&other),
            "the two shipped projections must differ, or the ref is untestable"
        );
        assert_eq!(tool_names(&route.base_policy), tool_names(&expected));
        assert_eq!(
            route.base_policy.default_presence,
            Policy::sealed().default_presence
        );

        // The caller half is carried too, and is distinct from every row-derived value above.
        assert_eq!(route.task_text, "declared task text");
        assert_eq!(route.agent_id, "agent-lowering-oracle");
    }

    /// THE SECRET BOUNDARY: the row declares an env NAME, the variable IS set in this process,
    /// and no value reaches the route or the database.
    ///
    /// `upstream.env` must stay EMPTY for a second reason beyond leakage: `persist_mint` refuses
    /// a `MintRecord` carrying any env entry, so a populated leg would hard-fail every spawn.
    #[tokio::test]
    async fn a_declared_env_name_never_resolves_into_the_route_or_the_database() {
        // SAFETY: nextest runs each test in its own process, so no other test observes this.
        unsafe { std::env::set_var(ENV_NAME, ENV_VALUE) };
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let read = seeded(&db, placed_argv("lowering-program"), &route_row("enricher")).await;
        assert_eq!(
            read.upstream_env_names,
            vec![ENV_NAME.to_string()],
            "the NAME must persist, or the negative below is vacuous"
        );

        let route = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect("a declared route lowers");

        assert!(route.upstream.env.is_empty(), "{:?}", route.upstream);
        let rendered = format!("{route:?}");
        // Positive control: the rendering IS non-vacuous, so the negative cannot pass by the
        // route rendering nothing at all. Anchored on the CALLER half — anchoring on a
        // row-derived field would make this control fail as collateral whenever a mutation to
        // that field is under test, reporting "vacuous" for a rendering that is nothing of the
        // kind.
        assert!(
            rendered.contains("agent-lowering-oracle"),
            "vacuous rendering: {rendered}"
        );
        assert!(!rendered.contains(ENV_VALUE), "value leaked: {rendered}");

        drop(db);
        let bytes = std::fs::read(tmp.path().join("settings.db")).expect("read raw settings.db");
        assert!(
            !bytes
                .windows(ENV_VALUE.len())
                .any(|window| window == ENV_VALUE.as_bytes()),
            "the resolved value reached settings.db"
        );
        assert!(
            bytes
                .windows(ENV_NAME.len())
                .any(|window| window == ENV_NAME.as_bytes()),
            "positive control: the declared NAME must be on disk"
        );
    }

    /// CONTROL: a referent that cannot lower fails LOUD with the profile's own typed error, never
    /// a route holding a substituted or empty tuple. Reached through the real write door — an
    /// empty `argv` is persistable, so this is a row a user can actually create.
    #[tokio::test]
    async fn a_referent_that_cannot_lower_refuses_instead_of_yielding_a_route() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let read = seeded(&db, Vec::new(), &route_row("enricher")).await;

        let err = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect_err("an unlowerable referent must refuse");

        match err {
            RuntimeError::EmptyArgv { name } => assert_eq!(name, PROFILE),
            other => panic!("expected EmptyArgv, got {other:?}"),
        }
    }

    /// CONTROL: a `base_policy_ref` or `deny_set_ref` naming nothing refuses by name. A route
    /// that fell back to a default `Policy` would install passthrough as the ceiling an overlay
    /// may only narrow. `routes_set` refuses such a row, so it is the read-back row edited in
    /// memory — the shape of a custom document reset out from under a route.
    #[tokio::test]
    async fn a_ref_naming_nothing_refuses_instead_of_defaulting() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let read = seeded(&db, placed_argv("lowering-program"), &route_row("enricher")).await;

        let mut row = read.clone();
        row.base_policy_ref = "no-such".to_owned();
        match to_agent_route(&db, &row, spawn_inputs()).await {
            Err(RuntimeError::UnknownLagomPolicy { name, .. }) => assert_eq!(name, "no-such"),
            other => panic!("expected UnknownLagomPolicy, got {other:?}"),
        }
        let mut row = read;
        row.deny_set_ref = Some("no-such".to_owned());
        match to_agent_route(&db, &row, spawn_inputs()).await {
            Err(RuntimeError::UnknownDenySet { name, .. }) => assert_eq!(name, "no-such"),
            other => panic!("expected UnknownDenySet, got {other:?}"),
        }
    }

    /// THE ORACLE for "settings.db is the source": the route's ceiling and floor follow the rows.
    /// Overriding the shipped `researcher` ceiling and `codex-default` floor changes what the
    /// lowered route carries; resetting them brings the shipped definitions back.
    #[tokio::test]
    async fn a_changed_row_changes_the_lowered_ceiling_and_floor() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let read = seeded(&db, placed_argv("lowering-program"), &route_row("enricher")).await;
        let shipped = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect("shipped lowers");
        assert!(tool_names(&shipped.base_policy).contains("hylla_card_get"));

        db.lagom_policy_set(
            "researcher",
            r#"{"lagom_policy":1,"default_presence":"drop","tools":{"hylla_graph_stats":{"presence":"keep"}}}"#,
        )
        .await
        .expect("override the ceiling");
        db.deny_set_set(
            "codex-default",
            r#"{"deny":[],"argv_allow":["codex","exec","--model","--changed-by-row"]}"#,
        )
        .await
        .expect("override the floor");
        let changed = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect("changed lowers");
        assert_eq!(
            tool_names(&changed.base_policy),
            std::collections::BTreeSet::from(["hylla_graph_stats".to_owned()])
        );
        assert!(
            changed
                .deny_tools
                .argv_allow()
                .contains(&"--changed-by-row".to_owned())
        );

        assert!(db.lagom_policy_reset("researcher").await.expect("reset"));
        assert!(db.deny_set_reset("codex-default").await.expect("reset"));
        let back = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect("shipped again");
        assert_eq!(
            tool_names(&back.base_policy),
            tool_names(&shipped.base_policy)
        );
        assert_eq!(back.deny_tools, shipped.deny_tools);
    }

    /// CONTROL: a declared `kind` this build ships no adapter for is refused BY LABEL, never
    /// resolved to a nearest neighbour. `claude-code` is the near-miss spelling already used as a
    /// sample in `hylla-settings`, so the refusal is not merely rejecting nonsense.
    #[tokio::test]
    async fn a_kind_with_no_adapter_is_refused_by_label() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let mut declared_route = route_row("enricher");
        declared_route.kind = "claude-code".to_owned();
        let read = seeded(&db, placed_argv("lowering-program"), &declared_route).await;

        let err = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect_err("an unshipped kind must refuse");

        match err {
            RuntimeError::UnknownHarnessKind { agent_type, kind } => {
                assert_eq!(agent_type, "enricher");
                assert_eq!(kind, "claude-code");
            }
            other => panic!("expected UnknownHarnessKind, got {other:?}"),
        }
    }

    /// GUARD: a row whose referent is absent from THIS database refuses by name. The foreign key
    /// blocks such a row at `routes_set`, so it is built by hand here — the reachable shape is a
    /// row read from one database and lowered against another.
    #[tokio::test]
    async fn a_row_whose_referent_is_absent_refuses_by_name() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;

        let err = to_agent_route(&db, &route_row("enricher"), spawn_inputs())
            .await
            .expect_err("an absent referent must refuse");

        match err {
            RuntimeError::UnknownProfile {
                agent_type,
                profile_name,
            } => {
                assert_eq!(agent_type, "enricher");
                assert_eq!(profile_name, PROFILE);
            }
            other => panic!("expected UnknownProfile, got {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // resolve_route_table — the whole persisted table → keyed spawn table
    // -----------------------------------------------------------------------

    /// A SECOND referent, whose `argv[0]` differs from the first, so a table that paired a key with
    /// the wrong row's profile is visible rather than masked by both rows agreeing.
    const SECOND_PROFILE: &str = "lowering-profile-second";

    /// Persist TWO routes under DISTINCT profiles through the real write door. Mirrors [`seeded`]'s
    /// posture — the lowering is always driven from what `routes_set` actually stored.
    async fn seeded_pair(db: &hylla_settings::SettingsDb) {
        db.harness_upsert(&profile_row(
            PROFILE,
            vec![
                "first-program".to_string(),
                "two words".to_string(),
                format!("--model={MODEL_PLACEHOLDER}"),
            ],
        ))
        .await
        .expect("persist the first referent");
        db.harness_upsert(&profile_row(SECOND_PROFILE, placed_argv("second-program")))
            .await
            .expect("persist the second referent");

        db.routes_set(&route_row("enricher"))
            .await
            .expect("persist the first route");
        let mut second = route_row("mapper");
        second.profile_name = Some(SECOND_PROFILE.to_owned());
        second.model = "mapper-declared-model".to_owned();
        db.routes_set(&second)
            .await
            .expect("persist the second route");
    }

    /// The caller half for one key, with the key woven into `agent_id` so a table that crossed a
    /// row with another row's inputs fails HERE rather than at spawn.
    fn inputs_for(agent_type: &str) -> SpawnInputs {
        SpawnInputs {
            agent_id: format!("agent-for-{agent_type}"),
            ..spawn_inputs()
        }
    }

    /// POSITIVE CONTROL: the whole persisted table resolves, keyed by `agent_type`, each entry
    /// carrying the profile ITS OWN row references.
    ///
    /// Without this the refusal oracle below is satisfied by a stub returning `Err`
    /// unconditionally. The two profiles carry different programs and the two callers different
    /// ids, so a cross-paired table cannot pass.
    #[tokio::test]
    async fn resolve_route_table_returns_every_declared_route_keyed_by_agent_type() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        seeded_pair(&db).await;

        let inputs = HashMap::from([
            ("enricher".to_string(), inputs_for("enricher")),
            ("mapper".to_string(), inputs_for("mapper")),
        ]);

        let table = resolve_route_table(&db, &inputs)
            .await
            .expect("both declared routes resolve");

        assert_eq!(table.len(), 2, "every persisted row must appear");

        let enricher = table.get("enricher").expect("enricher route");
        assert_eq!(enricher.profile.cmd, "first-program");
        assert_eq!(
            enricher.profile.args,
            vec!["two words", "--model=declared-lowering-model"]
        );
        assert_eq!(enricher.agent_id, "agent-for-enricher");

        let mapper = table.get("mapper").expect("mapper route");
        assert_eq!(mapper.profile.cmd, "second-program");
        // Each row's OWN model reaches its OWN argv.
        assert_eq!(
            mapper.profile.args,
            vec!["--model", "mapper-declared-model"]
        );
        assert_eq!(mapper.agent_id, "agent-for-mapper");

        // Row-derived values reached both entries, so the table is not half-lowered.
        assert_eq!(enricher.kind, HarnessKind::Codex);
        assert_eq!(mapper.model, "mapper-declared-model");
    }

    /// THE ORACLE: a profile whose argv has no [`MODEL_PLACEHOLDER`] cannot run the route's model,
    /// so the route is refused BY NAME rather than spawned under an audit naming a model the
    /// harness was never told to run. The control arm is the same route over a placed argv.
    #[tokio::test]
    async fn a_profile_with_no_place_for_the_model_refuses_the_route() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let read = seeded(
            &db,
            vec!["lowering-program".to_string(), "--model".to_string()],
            &route_row("enricher"),
        )
        .await;

        let err = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect_err("an unplaceable model must refuse");
        let rendered = format!("{err}");
        assert!(
            rendered.contains(MODEL_PLACEHOLDER) && rendered.contains(PROFILE),
            "refusal must name the placeholder and the profile: {rendered}"
        );
        match err {
            RuntimeError::ModelHasNoPlace {
                agent_type,
                profile_name,
                placeholder,
            } => {
                assert_eq!(agent_type, "enricher");
                assert_eq!(profile_name, PROFILE);
                assert_eq!(placeholder, MODEL_PLACEHOLDER);
            }
            other => panic!("expected ModelHasNoPlace, got {other:?}"),
        }

        db.harness_upsert(&profile_row(PROFILE, placed_argv("lowering-program")))
            .await
            .expect("re-declare the profile with a place");
        let route = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect("control: a placed argv lowers");
        assert_eq!(
            route.profile.args,
            vec!["--model", "declared-lowering-model"]
        );
    }

    /// THE ORACLE: a claude profile whose `json` output mode its argv never asks for is refused at
    /// lowering, naming what is missing, before any spawn spends a token. Each arm removes ONE
    /// flag from an argv that lowers, and a `text` profile asking for stream-json is refused too.
    #[tokio::test]
    async fn a_claude_output_mode_its_argv_disagrees_with_refuses_at_lowering() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let mut claude = route_row("enricher");
        claude.kind = "claude".to_owned();
        let full = |drop: &str| -> Vec<String> {
            ["claude", "-p", "--output-format=stream-json", "--verbose"]
                .into_iter()
                .filter(|a| *a != drop)
                .map(str::to_owned)
                .chain(placed_argv("x").into_iter().skip(1))
                .collect()
        };
        let read = seeded(&db, full(""), &claude).await;
        to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect("control: json with stream-json and --verbose lowers");

        let refused = |mode: DeclaredOutputMode, argv: Vec<String>| {
            let db = &db;
            let read = &read;
            async move {
                let mut profile = profile_row(PROFILE, argv);
                profile.output_mode = mode;
                db.harness_upsert(&profile).await.expect("declare");
                match to_agent_route(db, read, spawn_inputs()).await {
                    Err(RuntimeError::OutputModeDisagreesWithArgv {
                        profile_name,
                        problem,
                        ..
                    }) => {
                        assert_eq!(profile_name, PROFILE);
                        problem
                    }
                    other => panic!("expected OutputModeDisagreesWithArgv, got {other:?}"),
                }
            }
        };
        let problem = refused(
            DeclaredOutputMode::Json,
            full("--output-format=stream-json"),
        )
        .await;
        assert!(problem.contains("stream-json"), "{problem}");
        let problem = refused(DeclaredOutputMode::Json, full("--verbose")).await;
        assert!(problem.contains("--verbose"), "{problem}");
        let problem = refused(DeclaredOutputMode::Text, full("")).await;
        assert!(problem.contains("text parser"), "{problem}");

        let mut codex = route_row("enricher");
        codex.kind = "codex".to_owned();
        db.routes_set(&codex).await.expect("re-declare as codex");
        db.harness_upsert(&profile_row(PROFILE, full("--verbose")))
            .await
            .expect("declare");
        to_agent_route(&db, &codex, spawn_inputs())
            .await
            .expect("control: the claude flag check binds claude routes only");
    }

    /// GUARD: a blank model is refused, never substituted as an empty argument the harness would
    /// read as its own default while the audit records nothing.
    #[tokio::test]
    async fn a_blank_model_refuses_the_route() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let mut declared_route = route_row("enricher");
        declared_route.model = " ".to_owned();
        let read = seeded(&db, placed_argv("lowering-program"), &declared_route).await;

        let err = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect_err("a blank model must refuse");
        match err {
            RuntimeError::BlankModel { agent_type } => assert_eq!(agent_type, "enricher"),
            other => panic!("expected BlankModel, got {other:?}"),
        }
    }

    /// A declared effort reaches the spawnable route verbatim; a blank or padded one, or an
    /// upstream naming the flag the run binds, is refused before any spawn.
    #[tokio::test]
    async fn effort_lowers_verbatim_and_malformed_declarations_refuse() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        let mut declared_route = route_row("enricher");
        declared_route.effort = Some("low".to_owned());
        let read = seeded(&db, placed_argv("lowering-program"), &declared_route).await;
        let route = to_agent_route(&db, &read, spawn_inputs())
            .await
            .expect("a declared effort lowers");
        assert_eq!(route.effort.as_deref(), Some("low"));

        for bad in ["", " ", "lo w"] {
            let mut row = read.clone();
            row.effort = Some(bad.to_owned());
            let err = to_agent_route(&db, &row, spawn_inputs())
                .await
                .expect_err("a malformed effort must refuse");
            assert!(
                matches!(err, RuntimeError::MalformedEffort { .. }),
                "{bad:?}: {err:?}"
            );
        }

        let mut bound = read.clone();
        bound.upstream_args = vec!["serve".to_owned(), "--prompt-profile=x".to_owned()];
        let err = to_agent_route(&db, &bound, spawn_inputs())
            .await
            .expect_err("a route may not bind the run's own flag");
        assert!(
            matches!(err, RuntimeError::UpstreamRunBinding { .. }),
            "{err:?}"
        );

        let mut host = read.clone();
        host.upstream_command = hylla_settings::HYLLA_PLACEHOLDER.to_owned();
        host.upstream_args = vec!["serve".to_owned()];
        to_agent_route(&db, &host, spawn_inputs())
            .await
            .expect("the host serving lowers");
        host.upstream_args = vec!["--json".to_owned(), "serve".to_owned()];
        let err = to_agent_route(&db, &host, spawn_inputs())
            .await
            .expect_err("the host not serving must refuse");
        assert!(
            matches!(err, RuntimeError::HostUpstreamNotServe { ref first, .. } if first.as_deref() == Some("--json")),
            "{err:?}"
        );
    }

    /// THE ORACLE: a persisted row the caller supplied no [`SpawnInputs`] for is a typed refusal
    /// NAMING that key, never a route completed with synthesized prompt text or identity — the
    /// six spawn-scoped fields have no per-route source, so inventing one is compiled-in policy.
    ///
    /// The refusal is total: nothing partially populated for `mapper` can be observed, because the
    /// call has no success value to hand back at all.
    #[tokio::test]
    async fn resolve_route_table_refuses_a_row_with_no_spawn_inputs_naming_the_agent_type() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = on_disk(&tmp).await;
        seeded_pair(&db).await;

        // Only ONE of the two persisted keys is supplied.
        let inputs = HashMap::from([("enricher".to_string(), inputs_for("enricher"))]);

        let err = resolve_route_table(&db, &inputs)
            .await
            .expect_err("an unsupplied row must refuse");

        let rendered = format!("{err}");
        assert!(
            rendered.contains("mapper"),
            "refusal does not name the unsupplied key: {rendered}"
        );
        match err {
            RuntimeError::MissingSpawnInputs { agent_type } => assert_eq!(agent_type, "mapper"),
            other => panic!("expected MissingSpawnInputs, got {other:?}"),
        }
    }
}
