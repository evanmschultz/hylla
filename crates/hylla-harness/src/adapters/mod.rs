//! Per-harness isolation adapters (unit H4) — the `claude` / `codex` / `omp`
//! implementations of the [`HarnessAdapter`] seam (three impls ⇒ a real port,
//! not ceremony; workspace trait-as-port rule).
//!
//! ## What an adapter does
//!
//! [`HarnessAdapter::prepare`] turns a [`HarnessProfile`] (INV-204's declared
//! tuple) plus a [`SeededRunDir`] (proof the per-run isolated tree exists)
//! plus the prompt into a [`PreparedSpawn`]: the exact
//! [`SpawnRequest`] the H3 spawn engine executes, PLUS the credential-free
//! generated config files ([`SeedFile`]) the caller must write into the seeded
//! run dir BEFORE spawning. `prepare` is synchronous (the trait stays
//! `dyn`-compatible so the runner can hold a `Box<dyn HarnessAdapter>`) and
//! emits config *contents* rather than writing them, so argv/env/config are
//! unit-testable and snapshot-able without a live process. The engine owns the
//! actual write (real files, no mocks). It WRITES nothing and READS one path:
//! the claude adapter stats the seeded agent protocol, because a spawn that
//! would carry none must be refused rather than reported `Ok`.
//!
//! The shipped profiles (hylla-settings `seed/harness_profiles.json`) carry the
//! harness-fixed flags (`-p --output-format=stream-json --verbose` for claude,
//! `exec --json --skip-git-repo-check` for codex, `-p` for omp). The adapter appends ONLY the flags it
//! must generate at spawn time — the ones that need a per-run [`SeededRunDir`]
//! path or an isolation env var the default cannot know.
//!
//! ## Isolation contract (INV-200)
//!
//! Each harness runs HEADLESS in the seeded per-run dir. ZERO parent-config
//! inheritance is the TARGET; how far each adapter gets is stated per harness.
//! The adapter owns the harness-specific isolation primitive:
//! - **claude** the adapter appends the route's DECLARED floor (launch flags and
//!   `--allowed-tools`, from the asset `deny_set_ref` names), then `--settings
//!   <gen> --mcp-config <gen> --strict-mcp-config` (`adapters/claude.rs`). The
//!   shipped floor switches off user/project settings, hooks, skills, CLAUDE.md,
//!   auto memory and every builtin tool, and refuses any tool it does not allow;
//!   a route declaring a thinner floor gets exactly that. `--bare` stays out: it
//!   forces API-key auth. Auth: Subscription = claude's own OAuth session;
//!   ApiKey = the `ANTHROPIC_API_KEY` value the caller resolved into
//!   `profile.env`.
//! - **codex** `CODEX_HOME=<rundir>/codex-home` + a generated `config.toml`
//!   (`codex exec`); MCP servers land as `[mcp_servers.*]` TOML.
//! - **omp** `OMP_PROFILE`=fresh isolated-profile name + `PI_CODING_AGENT_DIR`
//!   redirected into the rundir, seeded BEFORE first run so omp's `~/.claude`
//!   +`~/.codex` dir auto-inherit finds only Hylla's clean seed.
//!
//! ## Credential hygiene
//!
//! No [`SeedFile`] embeds an AUTH credential — generated configs reference the
//! provider via the harness's own env auth (`ANTHROPIC_API_KEY`, `CODEX_HOME`
//! auth, omp profile), whose value rides in [`SpawnRequest::env`] (from the
//! caller-resolved `profile.env`), never in a written file. Snapshot tests
//! assert no key value appears in any `seed_files` content.
//!
//! SCOPE, because the wider claim would be false: the caller's `mcp_seed` IS
//! rendered into a `SeedFile`, env tables included — codex maps them to
//! `[mcp_servers.*.env]`, claude and omp serialize the seed object verbatim. So
//! a VALUE declared in a seed env table reaches disk, and no adapter can detect
//! it: `prepare` is pure and cannot tell a variable name from a pasted secret.
//! The refusal belongs to the persistence boundary that owns the declaration —
//! `hylla-settings`' `reject_env_values`, which ranges over every env-bearing
//! persisted field — so no STORED profile can reach an adapter carrying one.
//!
//! A subscription auth token (codex `auth.json`) rides a DISTINCT channel —
//! [`PreparedSpawn::sensitive_copies`], a [`SensitiveCopy`] the caller
//! materializes with an owner-only (0600) filesystem copy — so it never transits
//! an inline `SeedFile` `String`. The [`SpawnCredentials`] input to
//! [`HarnessAdapter::prepare_with_credentials`] is NON-serialized and its
//! auth-source path is redacted in Debug (unit W9-B; see [`crate::seed`]).

pub mod claude;
pub mod codex;
pub mod omp;

use camino::Utf8PathBuf;
use thiserror::Error;

use crate::deny::BuiltinDenySet;
use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;
use crate::seed::{SensitiveCopy, SpawnCredentials};
use crate::spawn::SpawnRequest;

pub use claude::{
    CROSS_SESSION_INBOUND, CROSS_SESSION_INBOUND_REFUSE, ClaudeAdapter, PEER_MESSAGING_TOOLS,
};
pub use codex::CodexAdapter;
pub use omp::OmpAdapter;

/// Which concrete harness an adapter drives. Selected by the caller (H8/runner),
/// NOT inferred from [`crate::profile::OutputMode`] — output format and harness
/// identity are orthogonal (omp emits plaintext today yet is its own harness).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarnessKind {
    /// Claude Code (`claude -p`).
    Claude,
    /// OpenAI Codex CLI (`codex exec`).
    Codex,
    /// omp / oh-my-pi (`omp -p --profile`).
    Omp,
}

/// A generated config file the caller must write into the seeded run dir BEFORE
/// launching the harness. Contents are always credential-free (secrets ride the
/// env, never a file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedFile {
    /// Absolute target path inside the seeded run tree.
    pub path: Utf8PathBuf,
    /// UTF-8 file contents (JSON / TOML), credential-free.
    pub contents: String,
}

/// The output of [`HarnessAdapter::prepare`]: the H3-engine [`SpawnRequest`]
/// (full argv incl. positional prompt + isolation env + cwd + deadline +
/// transcript sink) plus the [`SeedFile`]s to materialize first.
///
/// Two-step by construction: the caller writes every `seed_files` entry, THEN
/// hands `request` to [`crate::spawn::SpawnEngine::run`]. The write is deferred
/// to the caller (not done in `prepare`) so `prepare` stays pure and the config
/// contents are snapshot-testable without touching disk.
///
/// Buildable only from a [`SeededRunDir`] (via `prepare`), so the seed-before-
/// spawn type-state guarantee carries through: the transcript path and every
/// per-run config path originate from the seeded run's own accessors.
#[derive(Debug, Clone)]
pub struct PreparedSpawn {
    /// The spawn-engine request (argv includes the positional prompt; the engine
    /// spawns with a null stdin, so the prompt is passed on argv, never piped).
    pub request: SpawnRequest,
    /// Credential-free config files to write before spawn.
    pub seed_files: Vec<SeedFile>,
    /// Credential-BEARING copies to materialize before spawn — a DISTINCT channel
    /// from [`Self::seed_files`] so a subscription token never rides an inline
    /// `String` (unit W9-B). Empty for api-key / no-auth spawns; carries the
    /// isolated `CODEX_HOME/auth.json` copy for codex subscription mode. The
    /// caller runs [`SensitiveCopy::materialize`] (0600 FS→FS copy) for each entry
    /// BEFORE handing `request` to the spawn engine.
    pub sensitive_copies: Vec<SensitiveCopy>,
}

/// Adapter preparation failures — typed variants (never string-matched) per the
/// workspace error policy. Every variant is a fail-loud refusal to spawn a run
/// whose isolation or output contract cannot be guaranteed.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum AdapterError {
    /// [`crate::profile::ConfigSeed::mcp_seed`] is JSON `null` — the clean
    /// MCP-server seed is ABSENT, so zero-parent-inheritance cannot be
    /// guaranteed. A run is aborted rather than risk inheriting parent servers.
    /// An explicit empty seed (`{}` / `{"mcpServers":{}}`) is valid — that IS
    /// the isolated "no servers" case; only `null` is missing.
    #[error(
        "mcp_seed is null: refusing to spawn without a clean MCP seed (isolation not guaranteed)"
    )]
    MissingMcpSeed,
    /// omp's isolated-profile seed is absent — [`crate::profile::ConfigSeed::config_dir`]
    /// is empty, so the caller never finalized the profile for a run and omp
    /// would fall back to auto-inheriting `~/.claude`+`~/.codex`. Hard fail
    /// (INV-200).
    #[error("omp config_dir is empty: refusing to spawn without a seeded isolated profile")]
    OmpUnseeded,
    /// omp's `profile.cwd` points outside the seeded run tree. omp auto-inherits
    /// `.mcp.json`/`.claude`/`.codex` FROM its cwd, so the cwd is load-bearing for
    /// isolation: it MUST be the seeded run workspace where Hylla controls the
    /// clean seed. An external cwd would put the seed outside the run tree
    /// (clobbering the user's real `.mcp.json`) AND let omp inherit that dir's
    /// parent config — the exact escape this lane prevents. Hard fail (INV-200).
    #[error(
        "omp cwd escapes the run tree: cwd must be the seeded run workspace (isolation not guaranteed)"
    )]
    OmpCwdEscapesRunTree,
    /// `mcp_seed` is not the expected `{"mcpServers": { <name>: {…} }}` object
    /// shape, so it cannot be rendered into this harness's config format.
    #[error("mcp_seed is malformed: expected an object with an optional mcpServers map")]
    MalformedMcpSeed,
    /// codex bug #15451: `--json` + `--output-schema` produce broken output when
    /// MCP servers are active. The profile requested a structured output schema
    /// (via `--output-schema` in `args`) while `mcp_seed` carries ≥1 server —
    /// an unsatisfiable combination surfaced as a typed error instead of a
    /// silently-corrupt run. Drop the schema or the MCP servers.
    /// Ref: <https://github.com/openai/codex/issues/15451> (open vs
    /// codex-cli 0.144.1 — verify before relaxing).
    #[error("codex #15451: --output-schema is incompatible with active MCP servers; drop one")]
    CodexSchemaWithMcp,
    /// `auth_mode == ApiKey` but the resolved key VALUE is absent from
    /// `profile.env` under `api.key_env_var` — the caller never injected the
    /// spawn-time secret, so the run cannot authenticate. Carries the env-var
    /// NAME only (never the value), fail-loud rather than spawn unauthenticated
    /// (SPEC §12 credential hygiene). Unit W9-B.
    #[error("api-key auth requires the resolved value of env var {env_var} in profile.env")]
    MissingApiKeyValue {
        /// The env-var NAME whose resolved value was expected (never a value).
        env_var: String,
    },
    /// `auth_mode == Subscription` on a harness that copies an `auth.json`
    /// (codex) but no [`SpawnCredentials::Subscription`] source was supplied —
    /// there is nothing to copy into the isolated `CODEX_HOME`, so the run would
    /// fall back to ambient parent auth (the exact escape isolation forbids).
    /// Unit W9-B.
    #[error(
        "subscription auth requires an explicit auth.json source (SpawnCredentials::Subscription)"
    )]
    MissingAuthSource,
    /// The supplied [`SpawnCredentials`] variant contradicts the profile's
    /// `api.auth_mode` (e.g. api-key mode handed a subscription source, or
    /// subscription mode handed [`SpawnCredentials::ApiKey`]). Fail-loud rather
    /// than silently pick one — the two auth models never mix. Unit W9-B.
    #[error("spawn credentials do not match the profile auth_mode")]
    AuthModeMismatch,
    /// A non-empty [`BuiltinDenySet`] was declared for a harness whose config
    /// exposes no per-tool deny surface at all (codex: the shipped mitigation is
    /// an OS sandbox plus whole-feature switches, not a tool-name list).
    ///
    /// DL-197: where a declaration cannot be honoured, Hylla FAILS LOUD rather
    /// than pretend it was. Accepting the list and stamping nothing would hand
    /// back a tool policy nobody enforces.
    #[error(
        "harness {kind:?} has no per-tool deny surface; declared deny set {declared:?} cannot be honoured"
    )]
    DenySetUnsupported {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The tool names that could not be denied.
        declared: Vec<String>,
    },
    /// The declared floor sets a field beyond `deny` — an allowlist, launch flags
    /// or generated-settings keys — for a harness whose adapter has no surface to
    /// honour it. Those fields are written in one harness's vocabulary, so
    /// passing them to another would run the agent under a floor nobody applied.
    #[error("harness {kind:?} cannot honour the declared floor field `{field}`")]
    FloorFieldUnsupported {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The first unsupported field, by its asset key.
        field: &'static str,
    },
    /// The route declares a reasoning effort for a harness this adapter cannot pass one to.
    #[error(
        "harness {kind:?} has no effort surface; the route's declared effort cannot be honoured"
    )]
    EffortUnsupported {
        /// The harness the declaration targeted.
        kind: HarnessKind,
    },
    /// A declared configuration key collides with one the adapter generates — a floor's
    /// generated-settings key for claude, a `-c key=value` config override for codex. Refused
    /// rather than resolved by precedence, so neither side silently overrides the other.
    ///
    /// The key is the NARROWEST one the adapter actually writes, dotted where it
    /// sits inside an object (`permissions.deny`): reserving a whole object would
    /// put every sibling key out of a route's reach, and a capability a user
    /// cannot declare is a §1 violation even when the compiled value is right.
    #[error("declared settings key `{key}` collides with a key the {kind:?} adapter generates")]
    FloorSettingsCollision {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The colliding key.
        key: String,
    },
    /// The floor's `[settings.env]` carries a value for a name off the fixed
    /// switch list, or a switch set to anything but `"1"` (DL-387 item 4).
    #[error(transparent)]
    FloorEnv(#[from] crate::deny::FloorEnvError),
    /// A declared token is dash-prefixed but names no flag (`--`, `-`, `--=`). A bare `--` ends
    /// option parsing in every harness we spawn, so everything the adapter appends after it —
    /// the whole generated isolation tail — arrives as an OPERAND and applies nothing, while the
    /// prompt flag takes the first of those operands and the real prompt is dropped.
    ///
    /// Refused rather than reserved: one such token is already enough, so there is no second
    /// declaration for a collision to name.
    #[error("{declared_by} arg `{arg}` names no flag and would end {kind:?} option parsing")]
    ArgNamesNoFlag {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The offending token, verbatim.
        arg: String,
        /// The declaration that carried it.
        declared_by: ArgOrigin,
    },
    /// The run tree carries no agent-protocol file (DL-41) at the dest every claude route seeds.
    /// Spawning anyway would hand the agent no protocol, with no error and no log.
    #[error("no agent protocol at {path}: refusing to spawn an agent that would have none")]
    AgentProtocolMissing {
        /// Where the caller was expected to seed it.
        path: Utf8PathBuf,
    },
    /// Two of the declarations composing one argv name the same flag. argv is
    /// last-wins in every harness we spawn, so one of them would take effect and
    /// the other would vanish — the silent precedence §8 bans, in whichever
    /// direction the two happen to be ordered.
    ///
    /// Flags are matched on their letters alone, so a camelCase alias
    /// (`--allowedTools`) cannot slip past its hyphenated twin.
    ///
    /// A dash-leading VALUE reads identically to a flag here, and telling the two apart needs the
    /// CLI's per-flag arity, which no adapter holds. The message therefore states both readings
    /// and the spelling that settles it: written `--flag=value`, a value is no longer a token of
    /// its own.
    #[error(
        "{declared_by} arg `{flag}` matches a flag the {kind:?} {collides_with} args already set; \
         if it is a value, attach it to its flag as `--flag=value`"
    )]
    FloorArgCollision {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The colliding flag, as the offending side spelled it.
        flag: String,
        /// The declaration that repeated an already-reserved flag.
        declared_by: ArgOrigin,
        /// The declaration that reserved it first.
        collides_with: ArgOrigin,
    },
    /// A declared argv token the floor does not vouch for.
    ///
    /// REFUSE-UNLESS-VOUCHED on EVERY harness route (DL-375 item 1), because the other direction is
    /// an enumeration and an enumeration of known-bad spellings is not a guard. Measured against
    /// codex-cli 0.157.0, at least eight argv spellings reach the state `$CODEX_HOME/config.toml`
    /// pins, `--ignore-user-config` discarding the generated file whole. Measured against
    /// `claude 2.1.282` under the shipped floor, a declared `--plugin-dir` ran a plugin's shell
    /// hook twice — outside the tool surface `--tools ""` governs. Patching those buys the next
    /// one; refusing by default buys the ones nobody has met.
    ///
    /// NOT THE CAPABILITY BOUNDARY (DL-375 item 3, DL-197): this is what a DECLARATION may carry
    /// into a spawn. The boundary is the lagom seal plus pinned arguments.
    #[error(
        "{declared_by} token `{arg}` may reach the generated {kind:?} isolation; \
         the floor's `argv_allow` does not vouch for it"
    )]
    UnvouchedArg {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The offending token, verbatim.
        arg: String,
        /// The declaration that carried it.
        declared_by: ArgOrigin,
    },
    /// A declared config-override KEY the floor does not vouch for. Same inversion as
    /// [`Self::UnvouchedArg`], one level down: a vouched override FLAG says nothing about which
    /// key its value sets, and the key is what reaches the generated file.
    #[error(
        "{declared_by} config key `{key}` may reach the generated {kind:?} isolation; \
         the floor's `config_allow` does not vouch for it"
    )]
    UnvouchedConfigKey {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The offending dotted key.
        key: String,
        /// The declaration that carried it.
        declared_by: ArgOrigin,
    },
    /// A declaration leads with a bare value, where a flag ending the declaration before it takes
    /// every following token up to the next option and would swallow it.
    ///
    /// REFUSED RATHER THAN ORDERED AROUND. There is no placement at which a trailing variadic
    /// cannot reach the next segment, so a reordering only moves which declaration is exposed: the
    /// shipped floor ends on `--tools ""` whenever its allowlist is empty, and bare words after it
    /// read as TOOL NAMES — measured against `claude 2.1.282`, `["Bash", "Read", …]` yields a
    /// spawn reporting `init.tools = ["Read"]`.
    ///
    /// WHAT STAYS ACCEPTED, exactly: a bare value anywhere but first, so a declaration spends its
    /// own variadic on its own values (`--tools "" Bash` is one declaration allowing `Bash`). What
    /// is refused is a bare value CROSSING a declaration boundary.
    #[error(
        "{declared_by} arg `{arg}` leads with a bare value; the {kind:?} args before it would take \
         it — a declaration starts with a flag"
    )]
    ArgLeadsWithBareValue {
        /// The harness the declaration targeted.
        kind: HarnessKind,
        /// The offending token, verbatim.
        arg: String,
        /// The declaration that carried it.
        declared_by: ArgOrigin,
    },
}

/// Which declaration put a flag on a spawn's argv. Carried by
/// [`AdapterError::FloorArgCollision`] so a refusal names the side to edit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgOrigin {
    /// The profile's `prefix` + `cmd` — argv that runs BEFORE the harness, and the program itself.
    Command,
    /// The profile's `headless_cmd`.
    HeadlessCmd,
    /// The route's declared floor (`deny_set_ref`'s asset `args`).
    Floor,
    /// The adapter's own per-run flags.
    Generated,
    /// The profile's `args`.
    ProfileArgs,
}

impl ArgOrigin {
    /// Claim order, adapter-first, so a refusal names a DECLARATION as the offender rather than
    /// Hylla. Independent of argv order, which [`ArgvPlan`] keeps separately.
    fn claim_rank(self) -> u8 {
        match self {
            Self::Generated => 0,
            Self::Command => 1,
            Self::HeadlessCmd => 2,
            Self::Floor => 3,
            Self::ProfileArgs => 4,
        }
    }
}

impl std::fmt::Display for ArgOrigin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Command => "prefix/cmd",
            Self::HeadlessCmd => "headless_cmd",
            Self::Floor => "floor",
            Self::Generated => "adapter-generated",
            Self::ProfileArgs => "profile",
        })
    }
}

/// Flags already claimed on one spawn's argv, by the declaration that claimed them.
///
/// Reservation order is fixed by who may not be edited: the adapter's own flags go in first, so
/// every refusal names a DECLARATION as the offender rather than Hylla. A repeat WITHIN one
/// declaration is that declaration's own business and passes.
#[derive(Debug, Default)]
pub(crate) struct ReservedFlags(std::collections::BTreeMap<String, ArgOrigin>);

/// One argv token, by what it does to option parsing.
pub(crate) enum ArgToken {
    /// Not dash-prefixed: a flag's value or a positional. Claims nothing, and in the LEADING
    /// position of a declaration is refused — see [`ArgvPlan`].
    Operand,
    /// A flag, reduced to the letters and digits it names.
    Flag(String),
    /// Dash-prefixed and naming nothing: `--`, `-`, `--=`.
    Unnamed,
}

/// Reduce a token to the flag it names.
///
/// Letters and digits only, lowercased, so `--allowedTools`, `--allowed-tools` and
/// `--allowed-tools=Bash` all reduce to one key — the CLI's own aliases are spelling variants,
/// and matching the literal string would close one and leave its twin open. A one-letter SHORT
/// alias reduces to a different key than its long form, so the two are NOT matched as one
/// spelling and a declaration repeating a flag by its short alias is not caught here.
///
/// A dash-prefixed token with no letters or digits is [`ArgToken::Unnamed`] rather than an
/// operand, because the two need OPPOSITE handling: an operand must be skipped, and a `--` must
/// be refused.
///
/// CASE FOLDING BELONGS HERE AND NOWHERE ELSE — see [`vouch_key`].
pub(crate) fn classify(arg: &str) -> ArgToken {
    let Some(name) = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-')) else {
        return ArgToken::Operand;
    };
    let key: String = name
        .split('=')
        .next()
        .unwrap_or(name)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_lowercase)
        .collect();
    if key.is_empty() {
        ArgToken::Unnamed
    } else {
        ArgToken::Flag(key)
    }
}

/// The flag a token names, CASE PRESERVED — the vouch gate's notion of "the same flag".
///
/// [`classify`] folds case so a CLI's alias spellings reduce to one key, which is right where
/// over-refusing costs a declaration nothing. It is WRONG here, because folding merges SHORT flags
/// that are different flags: at codex-cli 0.157.0 `-c` is `--config` and `-C` is `--cd <DIR>`, so
/// a folded vouch for one admits the other. Over-refusing a spelling is the safe direction.
pub(crate) fn vouch_key(arg: &str) -> Option<String> {
    let name = arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'))?;
    let key: String = name
        .split('=')
        .next()
        .unwrap_or(name)
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect();
    (!key.is_empty()).then_some(key)
}

/// Refuse one declared token the floor does not vouch for (DL-375 item 1).
///
/// A dash-led vouch entry covers the flag it names under [`vouch_key`], whatever value spelling is
/// attached to it; a bare entry covers that token verbatim, which is what a program name, a
/// subcommand and a `prefix` word are. An EMPTY vouch set refuses everything, so an asset that
/// never reached the field fails loud rather than running ungated (DL-375 item 4).
pub(crate) fn vouch_token(
    token: &str,
    deny: &BuiltinDenySet,
    kind: HarnessKind,
    origin: ArgOrigin,
) -> Result<(), AdapterError> {
    let key = vouch_key(token);
    let covered = deny
        .argv_allow()
        .iter()
        .any(|v| match (vouch_key(v), key.as_deref()) {
            (Some(a), Some(b)) => a == b,
            _ => v == token,
        });
    if covered {
        return Ok(());
    }
    Err(AdapterError::UnvouchedArg {
        kind,
        arg: token.to_string(),
        declared_by: origin,
    })
}

impl ReservedFlags {
    /// Claims every flag in `args` for `origin`, or refuses the first one another origin holds.
    ///
    /// A token naming no flag is refused outright: a single `--` ends option parsing, so there is
    /// no second declaration for a collision to name and nothing later on argv survives.
    pub(crate) fn claim(
        &mut self,
        args: &[String],
        origin: ArgOrigin,
        kind: HarnessKind,
    ) -> Result<(), AdapterError> {
        for arg in args {
            let key = match classify(arg) {
                ArgToken::Operand => continue,
                ArgToken::Unnamed => {
                    return Err(AdapterError::ArgNamesNoFlag {
                        kind,
                        arg: arg.clone(),
                        declared_by: origin,
                    });
                }
                ArgToken::Flag(key) => key,
            };
            if let Some(&prior) = self.0.get(&key)
                && prior != origin
            {
                return Err(AdapterError::FloorArgCollision {
                    kind,
                    flag: arg.clone(),
                    declared_by: origin,
                    collides_with: prior,
                });
            }
            self.0.insert(key, origin);
        }
        Ok(())
    }
}

/// One spawn's argv, assembled segment by segment in the order the tokens reach the CLI.
///
/// THE TYPE EXISTS SO THE CHECKED ORDER AND THE RUN ORDER ARE THE SAME ORDER. Checking
/// declarations in one sequence and concatenating them in another leaves a gap between what was
/// proven and what the CLI reads, and a trailing variadic reaches straight across it. Both
/// properties come off the ONE order recorded here:
///
/// - no two declarations name the same flag ([`AdapterError::FloorArgCollision`]);
/// - a bare value may be consumed only by a flag in its OWN declaration
///   ([`AdapterError::ArgLeadsWithBareValue`]).
///
/// The second is what makes the first meaningful: a declaration that cannot reach across its own
/// boundary cannot silently become another's values. It is decidable without any CLI's grammar,
/// which is the whole reason it is the property enforced — arity is what an adapter does not have.
///
/// LIMITS, stated because they are real. The FIRST segment is exempt: only the command word
/// precedes it, and a command word consumes nothing. A declaration ending on a flag that REQUIRES
/// a value may still have the next declaration's flag read as that value by a permissive parser;
/// deciding that needs the per-flag arity this type deliberately does not assume.
///
/// AND THE PROMPT IS THE ONE ARGV ELEMENT NO CHECK HERE SEES. It is a bare value by nature, so it
/// is not a segment and [`vouch_token`] never judges it — whether the last generated flag leaves
/// it alone is the adapter's own claim about its own flags.
///
/// WHAT THAT COSTS, measured at codex-cli 0.157.0 and `claude 2.1.282` rather than assumed. A
/// dash-LED sentence (`"- hello world"`) is taken as the positional, so ordinary prompts are
/// unaffected. A prompt that is EXACTLY one flag token is read as that flag: an unknown one is
/// refused at argv ("unexpected argument" / "unknown option") and a known one consumes its own
/// value ("a value is required for `--sandbox`" / "option `--permission-mode <mode>` argument
/// missing"). Either way the run dies at argv rather than delivering the prompt, so the exposure
/// is a LOUD failure and not a silent one — but it is the CLI refusing, not this type.
pub(crate) struct ArgvPlan {
    kind: HarnessKind,
    command: Vec<String>,
    segments: Vec<(ArgOrigin, Vec<String>)>,
}

/// The declared argv that precedes every segment: `prefix ++ [cmd]`.
///
/// ONE definition, because an adapter that GATES this list must gate the same list that RUNS.
/// Composing it twice would let the two drift, and a gate reading a different list than the CLI
/// gets is no gate. `prefix` is argv the harness runs BEFORE the command
/// ([`HarnessProfile::prefix`]), so it can set the environment an adapter's isolation rides on, or
/// replace the program outright.
pub(crate) fn command_words(profile: &HarnessProfile) -> Vec<String> {
    let mut words = profile.prefix.clone();
    words.push(profile.cmd.clone());
    words
}

impl ArgvPlan {
    /// [`command_words`] as the command words, with `headless_cmd` as the first argv segment.
    pub(crate) fn for_profile(kind: HarnessKind, profile: &HarnessProfile) -> Self {
        Self {
            kind,
            command: command_words(profile),
            segments: vec![(ArgOrigin::HeadlessCmd, profile.headless_cmd.clone())],
        }
    }

    /// Append one declaration's or generated group's tokens at the position they will occupy.
    pub(crate) fn push(&mut self, origin: ArgOrigin, args: Vec<String>) {
        self.segments.push((origin, args));
    }

    /// Enforce both properties, then emit `command ++ segments ++ prompt`.
    pub(crate) fn finish(self, prompt: &str) -> Result<Vec<String>, AdapterError> {
        let mut reserved = ReservedFlags::default();
        let mut by_rank: Vec<&(ArgOrigin, Vec<String>)> = self.segments.iter().collect();
        by_rank.sort_by_key(|(origin, _)| origin.claim_rank());
        for (origin, args) in by_rank {
            reserved.claim(args, *origin, self.kind)?;
        }
        for (origin, args) in self.segments.iter().filter(|(_, a)| !a.is_empty()).skip(1) {
            if matches!(classify(&args[0]), ArgToken::Operand) {
                return Err(AdapterError::ArgLeadsWithBareValue {
                    kind: self.kind,
                    arg: args[0].clone(),
                    declared_by: *origin,
                });
            }
        }
        let mut argv = self.command;
        for (_, args) in self.segments {
            argv.extend(args);
        }
        argv.push(prompt.to_string());
        Ok(argv)
    }
}

/// One external headless harness: turn a validated profile + seeded run dir +
/// prompt into a spawn plan. Object-safe (`dyn HarnessAdapter`) — three impls
/// ([`ClaudeAdapter`], [`CodexAdapter`], [`OmpAdapter`]) make this a real port.
pub trait HarnessAdapter {
    /// Which harness this adapter drives.
    fn kind(&self) -> HarnessKind;

    /// Credential-free convenience: prepare with no spawn credentials
    /// ([`SpawnCredentials::None`]). Back-compat entry for api-key-in-`env`
    /// spawns that need no `auth.json` copy; delegates to
    /// [`prepare_with_credentials`](Self::prepare_with_credentials). A
    /// subscription-mode profile that requires an `auth.json` source fails loud
    /// here ([`AdapterError::MissingAuthSource`]).
    fn prepare(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
        deny: &BuiltinDenySet,
    ) -> Result<PreparedSpawn, AdapterError> {
        self.prepare_with_credentials(profile, run, prompt, deny, &SpawnCredentials::None)
    }

    /// Build the [`PreparedSpawn`]. Synchronous, and writes nothing: generated
    /// configs are returned as [`SeedFile`]s and credential copies as
    /// [`SensitiveCopy`]s for the caller to materialize. Hard-fails
    /// ([`AdapterError`]) rather than emit a run whose isolation/output/auth
    /// contract is unmet (missing seed, codex schema⊕MCP conflict, omp unseeded,
    /// absent api-key value, missing subscription source, auth-mode mismatch,
    /// a declared flag colliding with another declaration's, a token that ends
    /// option parsing, an absent agent protocol).
    ///
    /// `credentials` is a NON-serialized spawn-time input (unit W9-B): a
    /// subscription source is turned into a [`SensitiveCopy`]; an api-key spawn is
    /// verified to carry its resolved value in `profile.env`. `run` is a
    /// [`SeededRunDir`] by type-state (unit H2). `profile` is assumed already
    /// [`HarnessProfile::validate`]d by the caller.
    ///
    /// `deny` is the route's DECLARED builtin-tool deny set (DL-304 item 1),
    /// stamped into the generated config as [`applied_floor`](Self::applied_floor)
    /// returns it. No adapter may substitute or widen it: a compiled deny value a
    /// user cannot override is the HYLLA.md §1 violation this argument exists to
    /// remove. The one narrowing is Hylla's own enforcement, never a user policy
    /// — see [`applied_floor`](Self::applied_floor). An adapter with no
    /// per-tool deny surface refuses a non-empty set
    /// ([`AdapterError::DenySetUnsupported`]) rather than drop it silently, and
    /// one that cannot honour the floor's other fields refuses them
    /// ([`AdapterError::FloorFieldUnsupported`]).
    fn prepare_with_credentials(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
        deny: &BuiltinDenySet,
        credentials: &SpawnCredentials,
    ) -> Result<PreparedSpawn, AdapterError> {
        self.prepare_spawn(profile, run, prompt, deny, credentials, None)
    }

    /// [`prepare_with_credentials`](Self::prepare_with_credentials) plus the route's DECLARED
    /// reasoning `effort`, passed to the harness verbatim in its own vocabulary. An adapter
    /// with no effort surface refuses a declared one ([`AdapterError::EffortUnsupported`])
    /// rather than spawn at a level nobody declared.
    fn prepare_spawn(
        &self,
        profile: &HarnessProfile,
        run: &SeededRunDir,
        prompt: &str,
        deny: &BuiltinDenySet,
        credentials: &SpawnCredentials,
        effort: Option<&str>,
    ) -> Result<PreparedSpawn, AdapterError>;

    /// The floor this adapter actually applies for a declared one: the declaration plus what
    /// Hylla enforces on every spawn of this harness. The audit row records THIS, so it
    /// describes the spawn that ran rather than the declaration alone.
    ///
    /// It may only refuse MORE than the declaration, and a declared value contradicting an
    /// enforced one is refused by name rather than overridden. Idempotent, so a floor that
    /// already carries the enforcement passes through unchanged.
    ///
    /// # Errors
    /// [`AdapterError::FloorSettingsCollision`] when the declaration contradicts an enforced key.
    fn applied_floor(&self, declared: &BuiltinDenySet) -> Result<BuiltinDenySet, AdapterError> {
        Ok(declared.clone())
    }
}

/// Construct the adapter for `kind` as a boxed trait object (the runner holds
/// `Box<dyn HarnessAdapter>` selected per profile).
pub fn adapter_for(kind: HarnessKind) -> Box<dyn HarnessAdapter> {
    match kind {
        HarnessKind::Claude => Box::new(ClaudeAdapter),
        HarnessKind::Codex => Box::new(CodexAdapter),
        HarnessKind::Omp => Box::new(OmpAdapter),
    }
}

/// Shared helpers for the three adapters (crate-internal).
pub(crate) mod support {
    use camino::Utf8PathBuf;
    use serde_json::{Map, Value};

    use super::AdapterError;
    use crate::profile::{AuthMode, HarnessProfile};
    use crate::rundir::SeededRunDir;
    use crate::seed::{SensitiveCopy, SpawnCredentials};
    use crate::spawn::SpawnRequest;

    /// Reconcile the profile's declared `api.auth_mode` with the spawn-time
    /// [`SpawnCredentials`] and produce the credential-copy instructions
    /// (unit W9-B). Shared by all three adapters so the auth policy lives in ONE
    /// place; fail-loud typed on any mismatch — never spawn an under- or
    /// mis-authenticated run.
    ///
    /// - `auth_json_dest = Some(dest)` ⇒ this harness copies a subscription
    ///   `auth.json` into its isolated home (codex → `CODEX_HOME/auth.json`);
    ///   `None` ⇒ the harness authenticates subscription differently and needs no
    ///   copy (claude → its own OAuth session, omp isolated profile).
    /// - **ApiKey**: the resolved key VALUE must already sit in `profile.env`
    ///   under `key_env_var`; a subscription source here is a mismatch.
    /// - **Subscription**: a source yields one [`SensitiveCopy`] when the harness
    ///   copies auth (else none); absence is a hard fail for auth-copying
    ///   harnesses; an api-key credential here is a mismatch.
    /// - **None**: no credentials required; a Subscription/ApiKey credential
    ///   supplied against a `None`-auth profile is a mismatch (fail loud, never
    ///   silently discarded).
    pub(crate) fn resolve_auth(
        profile: &HarnessProfile,
        credentials: &SpawnCredentials,
        auth_json_dest: Option<Utf8PathBuf>,
    ) -> Result<Vec<SensitiveCopy>, AdapterError> {
        match (profile.api.auth_mode, credentials) {
            (AuthMode::ApiKey, SpawnCredentials::Subscription { .. }) => {
                Err(AdapterError::AuthModeMismatch)
            }
            (AuthMode::ApiKey, _) => {
                require_api_key(profile)?;
                Ok(Vec::new())
            }
            (AuthMode::Subscription, SpawnCredentials::ApiKey) => {
                Err(AdapterError::AuthModeMismatch)
            }
            (AuthMode::Subscription, SpawnCredentials::Subscription { auth_source }) => {
                Ok(match auth_json_dest {
                    Some(dest) => vec![SensitiveCopy::new(auth_source.clone(), dest)],
                    None => Vec::new(),
                })
            }
            (AuthMode::Subscription, SpawnCredentials::None) => match auth_json_dest {
                // An auth-copying harness (codex) has nothing to copy → fail loud.
                Some(_) => Err(AdapterError::MissingAuthSource),
                None => Ok(Vec::new()),
            },
            (AuthMode::None, SpawnCredentials::None) => Ok(Vec::new()),
            // A `None`-auth profile handed a Subscription/ApiKey credential is a
            // caller bug — silently discarding supplied credentials would mask
            // it. Fail loud rather than accept-and-drop.
            (AuthMode::None, SpawnCredentials::Subscription { .. } | SpawnCredentials::ApiKey) => {
                Err(AdapterError::AuthModeMismatch)
            }
        }
    }

    /// api-key presence check: the resolved key VALUE must be present + non-empty
    /// in `profile.env` under `api.key_env_var`. The error carries the NAME only.
    fn require_api_key(profile: &HarnessProfile) -> Result<(), AdapterError> {
        match profile.env.get(&profile.api.key_env_var) {
            Some(v) if !v.is_empty() => Ok(()),
            _ => Err(AdapterError::MissingApiKeyValue {
                env_var: profile.api.key_env_var.clone(),
            }),
        }
    }

    /// Resolved cwd: explicit `profile.cwd` wins, else the seeded workspace.
    pub(crate) fn resolve_cwd(profile: &HarnessProfile, run: &SeededRunDir) -> camino::Utf8PathBuf {
        profile.cwd.clone().unwrap_or_else(|| run.workspace())
    }

    /// Assemble the [`SpawnRequest`] from the adapter-built `argv` + `env` and
    /// the seeded run's transcript sink + the profile's deadline/cwd.
    pub(crate) fn spawn_request(
        argv: Vec<String>,
        env: std::collections::BTreeMap<String, String>,
        cwd: camino::Utf8PathBuf,
        profile: &HarnessProfile,
        run: &SeededRunDir,
    ) -> SpawnRequest {
        SpawnRequest {
            argv,
            env,
            cwd,
            timeout_ms: profile.timeout_ms,
            transcript: run.transcript(),
        }
    }

    /// Extract the `mcpServers` map from a `mcp_seed`, enforcing the isolation
    /// invariant: `null` ⇒ [`AdapterError::MissingMcpSeed`] (hard fail); an
    /// object with no `mcpServers` key OR an explicit empty map ⇒ `Ok(empty)`
    /// (the valid "zero parent servers" isolated case); any other shape ⇒
    /// [`AdapterError::MalformedMcpSeed`].
    pub(crate) fn mcp_servers(seed: &Value) -> Result<Map<String, Value>, AdapterError> {
        match seed {
            Value::Null => Err(AdapterError::MissingMcpSeed),
            Value::Object(obj) => match obj.get("mcpServers") {
                None => Ok(Map::new()),
                Some(Value::Object(servers)) => Ok(servers.clone()),
                Some(_) => Err(AdapterError::MalformedMcpSeed),
            },
            _ => Err(AdapterError::MalformedMcpSeed),
        }
    }
}
