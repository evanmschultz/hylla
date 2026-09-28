//! Claude Code adapter — per-run generated `--settings` / `--mcp-config` tier.
//!
//! The shipped profile (hylla-settings `seed/harness_profiles.json`) carries
//! `-p --output-format=stream-json --verbose` (`--verbose` is
//! REQUIRED by `--output-format stream-json` under `-p`, else the CLI errors
//! before streaming). After it this adapter appends, in order: the route's
//! DECLARED floor (`args`, then `--allowed-tools <allow…>`), user `args`, the
//! seeded agent protocol, then
//! `--settings <run>/claude/settings.json --mcp-config <run>/claude/mcp.json
//! --strict-mcp-config`, then the prompt as the final positional argument (the
//! H3 engine spawns with a null stdin, so the prompt rides argv —
//! `claude -p "<prompt>"`).
//!
//! THE GENERATED TAIL IS WHY DECLARED ARGS GO IN THE MIDDLE. Seven claude flags
//! are variadic and consume every token up to the next option, so one declared
//! last takes the prompt and the CLI exits before the model
//! ("Input must be provided either through stdin or as a prompt argument",
//! measured against 2.1.282). `--strict-mcp-config` takes no value and always
//! comes last.
//!
//! PLACEMENT IS NOT THE GUARANTEE, THOUGH — [`ArgvPlan`] is. A variadic reaches
//! the tokens after it wherever it sits, so the boundary between declarations is
//! ENFORCED: a declaration must start with a flag, and a bare value is refused
//! ([`AdapterError::ArgLeadsWithBareValue`]) rather than left to be eaten by
//! whichever declaration happens to precede it. A token ending option parsing is
//! refused for the same reason ([`AdapterError::ArgNamesNoFlag`]): a bare `--`
//! turns the whole generated tail into operands, `-p` takes the first and the
//! real prompt is dropped with `prepare` returning `Ok`.
//!
//! Two declarations naming the SAME flag are REFUSED
//! ([`AdapterError::FloorArgCollision`]), whichever way round they sit: argv is
//! last-wins, so one takes effect and the other vanishes. A route carrying
//! `--tools default` would otherwise hand itself back the builtin surface the
//! floor removed; a floor carrying `--settings` would lose its own path to the
//! generated one. The refusal names the side that repeated. It matches on
//! letters, so a short alias is a different key: measured against
//! `claude --help` (2.1.282), no flag this adapter generates and none the
//! shipped floor declares has one, so no repeat can hide behind that gap here.
//!
//! WHAT THE SHIPPED FLOOR BUYS (the `claude-default` deny set,
//! measured against a real `claude 2.1.282` spawn on subscription auth, with a
//! fake `$HOME` and cwd planting a hook, a skill and `CLAUDE.md` at user AND
//! project scope, plus an auto-memory file — the live tier
//! `hylla-runtime/tests/claude_floor_live.rs` re-measures every bullet but the
//! last, which needs an MCP server that tier does not seed):
//! - `--setting-sources ""` — no user/project/local settings file is read, so
//!   no planted hook fires, no planted skill or `CLAUDE.md` loads. `--settings`
//!   alone would not do this: it loads ADDITIONAL settings over the files.
//!   It takes Hylla's OWN seeded protocol down with everything else, which is
//!   why that arrives on argv instead — see `--append-system-prompt-file` below.
//! - `settings.autoMemoryEnabled = false` — the one source `--setting-sources`
//!   leaves on: without it the planted memory file reached the model.
//! - `--disable-slash-commands` — no skill at all, bundled ones included.
//! - `--tools ""` — no builtin tool at all; MCP tools are unaffected.
//! - `--permission-mode dontAsk` + `--allowed-tools mcp__hylla__*` — the lagom
//!   server's tools run unasked and anything unlisted is refused; with the
//!   allowlist dropped the same MCP call was refused.
//! - `--append-system-prompt-file <run>/workspace/.hylla/agent-protocol.md` —
//!   the DELIVERY channel for Hylla's own seeded protocol (DL-41). No setting
//!   source gates it, so it survives the floor: measured, the same spawn reports
//!   the seeded protocol id and still quotes no planted parent token. Context
//!   minimality is about keeping the PARENT's config out; the protocol Hylla
//!   seeds is the payload. An absent file REFUSES the spawn
//!   ([`AdapterError::AgentProtocolMissing`]).
//!
//! `--bare` would suppress most of this in one flag but forces API-key auth, and
//! the shipped claude profile is OAuth/subscription. A user wanting it,
//! or a thinner floor, declares so — this adapter stamps whatever it is handed.
//!
//! ## The argv property (refuse-unless-vouched, DL-375)
//!
//! **EVERY DECLARED element of a claude spawn's argv is a token the floor vouches for. THE PROMPT
//! IS NOT DECLARED AND NO CHECK HERE SEES IT** — [`ArgvPlan`] carries the measurement that closes
//! that, which is claude's own parser rather than anything in this crate. The declared side is
//! `prefix ++ [cmd] ++ headless_cmd ++ args`, all four, because a gate that skips one gates
//! nothing: `prefix` is argv run BEFORE the program and can replace it outright.
//!
//! WHY INVERTED RATHER THAN A LIST OF THE DANGEROUS ONES. Against a real `claude 2.1.282` under
//! this very floor — whose live test asserts hooks are empty — a declared `--plugin-dir` loaded a
//! plugin whose `hooks.json` ran a shell command TWICE, at SessionStart and UserPromptSubmit.
//! `--tools ""` denies the MODEL the Bash tool; a plugin hook is shell the HARNESS runs, outside
//! the tool surface entirely. `claude --help` documents 68 long flags, 8 short aliases and 18
//! subcommands (21 tokens with aliases) at 2.1.282, and the next release adds more — so naming the
//! bad ones buys the 69th.
//!
//! **A BARE TOKEN IS NEVER IMPLICITLY A FLAG'S VALUE**, the same rule the codex adapter carries and
//! for the same reason: `claude` has subcommands (`mcp`, `plugin`, `install`, …), seven of its
//! flags are variadic, and no adapter holds the per-flag arity that tells a value from either. So a
//! value attaches to its flag with `=` — `--model=opus`, `--output-format=stream-json`, both parsed
//! at 2.1.282 — and a bare token stands on its own vouch.
//!
//! **THIS IS NOT THE CAPABILITY BOUNDARY** (DL-375 item 3, DL-197). It governs what a DECLARATION
//! may carry into a spawn. The boundary stays the lagom seal plus pinned arguments.

use super::support::{mcp_servers, resolve_auth, resolve_cwd, spawn_request};
use super::{
    AdapterError, ArgOrigin, ArgvPlan, HarnessAdapter, HarnessKind, PreparedSpawn, SeedFile,
    command_words, vouch_token,
};
use crate::deny::BuiltinDenySet;
use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;
use crate::seed::SpawnCredentials;

/// The claude adapter (zero-sized — no per-run state; all inputs flow through
/// [`HarnessAdapter::prepare_with_credentials`]).
#[derive(Debug, Clone, Copy, Default)]
pub struct ClaudeAdapter;

/// The floor fields this adapter honours. Everything else refuses by name — `config_allow` among
/// them: claude has no `-c key=value` surface for a key to land on, so vouching one would be a
/// declaration that enforces nothing.
const CLAUDE_HONOURS: &[&str] = &["allow", "args", "settings", "argv_allow"];

/// The Claude Code tools that send to and list other sessions. Both take a bare-name deny rule,
/// which removes the tool from the model's context; denying `SendMessage` also removes messaging
/// to subagents and teammates, since one tool serves all three
/// (code.claude.com/docs/en/cross-session-messaging, "Turn off cross-session messaging").
pub const PEER_MESSAGING_TOOLS: [&str; 2] = ["SendMessage", "ListAgents"];

/// The Claude Code setting that decides what a session does with a message arriving from another
/// session (code.claude.com/docs/en/settings-reference#crosssessioninbound).
pub const CROSS_SESSION_INBOUND: &str = "crossSessionInbound";

/// Drops every inbound peer message undelivered. Without it a `dontAsk` session is in the
/// prompting class, and the documented default for that class DELIVERS a peer's message.
pub const CROSS_SESSION_INBOUND_REFUSE: &str = "refuse";

impl HarnessAdapter for ClaudeAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Claude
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
        let applied = self.applied_floor(deny)?;
        let deny = &applied;
        // A floor field this adapter has no surface for is refused BY NAME, so an asset declaring
        // one learns that here rather than running under a gate nobody applied.
        if let Some(field) = deny.first_unhonoured_field(CLAUDE_HONOURS) {
            return Err(AdapterError::FloorFieldUnsupported {
                kind: HarnessKind::Claude,
                field,
            });
        }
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
        // stamped as `applied_floor` returns it: which tools a spawned agent
        // loses is the user's declaration, and the shipped default lives in the
        // editable asset its `deny_set_ref` names. The peer-messaging tools are
        // the one addition, and they are Hylla's enforcement, not a policy.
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
        //
        // The refusal is NARROWED to the leaf actually generated, so a route can
        // still declare `permissions.allow`, `defaultMode` or
        // `additionalDirectories` — reserving the whole object would put every
        // sibling out of reach, which is the §1 violation this merge avoids.
        deny.check_env()?;
        let generated = settings
            .as_object_mut()
            .expect("the generated settings literal is an object");
        for (key, value) in deny.settings() {
            let collision = |key: String| AdapterError::FloorSettingsCollision {
                kind: HarnessKind::Claude,
                key,
            };
            match (generated.get_mut(key), value) {
                (Some(serde_json::Value::Object(mine)), serde_json::Value::Object(declared)) => {
                    for (leaf, v) in declared {
                        if mine.contains_key(leaf) {
                            return Err(collision(format!("{key}.{leaf}")));
                        }
                        mine.insert(leaf.clone(), v.clone());
                    }
                }
                (Some(_), _) => return Err(collision(key.clone())),
                (None, _) => {
                    generated.insert(key.clone(), value.clone());
                }
            }
        }
        // Generated MCP config: the seed's servers, normalized under mcpServers.
        let mcp = serde_json::json!({ "mcpServers": servers });

        // Every declared arg sits BETWEEN the base command and a generated TAIL
        // that ends `--strict-mcp-config`, which takes no value. Seven claude
        // flags are variadic (`--add-dir`, `--allowed-tools`, `--betas`,
        // `--disallowed-tools`, `--file`, `--mcp-config`, `--tools` —
        // `claude --help`, 2.1.282) and consume every following token up to the
        // next option, so one declared last would eat the prompt. The tail is
        // what makes that unreachable rather than merely unlikely.
        let head = deny.args().to_vec();
        // `--allowed-tools` is the ADAPTER'S spelling of the floor's `allow` list, not a token the
        // asset carries. It is its own segment so a collision names Hylla: attributing it to the
        // floor sends an author to a file the flag does not appear in.
        let mut allowed = Vec::new();
        if !deny.allow().is_empty() {
            allowed.push("--allowed-tools".to_string());
            allowed.extend(deny.allow().iter().cloned());
        }
        // DL-41's seeded protocol, delivered on argv because `--setting-sources`
        // can switch every config-file channel off. `seed_extra` ran before this
        // call, so the file is already durable; an absent one is a caller bug,
        // and spawning past it would hand the agent no protocol with no error
        // and no log.
        let protocol = run
            .root()
            .join(hylla_agent_skill::SkillHarness::Claude.rundir_dest());
        if !protocol.exists() {
            return Err(AdapterError::AgentProtocolMissing { path: protocol });
        }
        let generated = vec![
            "--append-system-prompt-file".to_string(),
            protocol.into_string(),
        ];
        let tail: Vec<String> = [
            "--settings",
            settings_path.as_str(),
            "--mcp-config",
            mcp_path.as_str(),
            "--strict-mcp-config",
        ]
        .iter()
        .map(|s| (*s).to_string())
        .collect();

        // The route's effort as ONE `=`-joined token (`claude --help`, 2.1.282: `--effort
        // <level>`), so no value can stand bare. A floor or profile naming `--effort` too is a
        // repeated flag and is refused below rather than resolved by argv order.
        let effort: Vec<String> = effort
            .map(|e| format!("--effort={e}"))
            .into_iter()
            .collect();

        // Segments are pushed in the order they reach the CLI, and `ArgvPlan` reads both argv
        // properties off that one order — no flag named twice, and no bare value crossing a
        // declaration boundary into the variadic before it.
        let mut plan = ArgvPlan::for_profile(HarnessKind::Claude, profile);
        plan.push(ArgOrigin::Floor, head);
        plan.push(ArgOrigin::Generated, allowed);
        plan.push(ArgOrigin::Generated, effort);
        plan.push(ArgOrigin::ProfileArgs, profile.args.clone());
        plan.push(ArgOrigin::Generated, generated);
        plan.push(ArgOrigin::Generated, tail);
        let argv = plan.finish(prompt)?;

        // THE PROPERTY: a declared claude token reaches the spawn only if the floor vouches for it.
        // Last, so a token the checks above can name precisely gets that name.
        //
        // The FLOOR's own `args` and `allow` are absent BY DESIGN. The vouch set lives in the same
        // asset, so gating the floor against itself decides nothing an author cannot settle by
        // adding a line — and it would widen the set every OTHER declaration is judged by: the
        // shipped floor ends on `--tools ""`, and vouching that would put a bare `""` in reach of
        // any profile.
        for (origin, args) in [
            (ArgOrigin::Command, command_words(profile)),
            (ArgOrigin::HeadlessCmd, profile.headless_cmd.clone()),
            (ArgOrigin::ProfileArgs, profile.args.clone()),
        ] {
            for token in &args {
                vouch_token(token, deny, HarnessKind::Claude, origin)?;
            }
        }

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

    /// AGENTS IN HYLLA TALK ONLY THROUGH THE BOARD, over MCP, so every message leaves an audited
    /// trace. Claude Code's own cross-session messaging is a second channel Hylla cannot see, so
    /// every claude spawn is cut off from it in both directions, whatever its floor declares:
    ///
    /// - SENDING AND LISTING: the [`PEER_MESSAGING_TOOLS`] are denied by bare name, which takes
    ///   them out of the model's context.
    /// - RECEIVING: [`CROSS_SESSION_INBOUND`] is `refuse`. A `--settings` value outranks every
    ///   settings file but managed settings, so only an administrator's policy can re-open it.
    ///
    /// NEITHER IS A CAPABILITY BOUNDARY (DL-197). The session still binds its inbox socket and
    /// drops what arrives, and a floor that gives the agent a shell hands it the socket directory;
    /// the boundary stays the lagom seal plus pinned arguments.
    fn applied_floor(&self, declared: &BuiltinDenySet) -> Result<BuiltinDenySet, AdapterError> {
        declared
            .enforced(
                &PEER_MESSAGING_TOOLS,
                &[(
                    CROSS_SESSION_INBOUND,
                    serde_json::Value::from(CROSS_SESSION_INBOUND_REFUSE),
                )],
            )
            .map_err(|key| AdapterError::FloorSettingsCollision {
                kind: HarnessKind::Claude,
                key,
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

    /// The shipped `claude-default` floor, read rather than restated: a hand copy stays green
    /// when the shipped set widens, and its vouch list is the whole gate (DL-375).
    fn shipped() -> BuiltinDenySet {
        crate::deny::shipped_floor("claude-default")
    }

    /// What the shipped asset vouches, plus the `--bare` these tests' profile declares. Every
    /// floor below starts here, so a case that refuses is refusing for the reason it names.
    fn vouch(extra: &[&str]) -> Vec<String> {
        let mut argv = shipped().argv_allow().to_vec();
        argv.push("--bare".to_string());
        argv.extend(extra.iter().map(|s| (*s).to_string()));
        argv
    }

    /// The floor these tests hand the adapter: the shipped `deny` and vouch list, with `allow`,
    /// `args`, `settings` and `config_allow` EMPTY. Minimal on purpose, so a case that refuses is
    /// refusing for the reason it names and a settings assertion reads the adapter's own keys.
    ///
    /// That the SHIPPED values of those four reach a real spawn is locked in
    /// `hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs`, not here.
    fn deny_set() -> BuiltinDenySet {
        deny_set_vouching(&[])
    }

    /// [`deny_set`] with `extra` also vouched — what a route adds when it needs one more token.
    fn deny_set_vouching(extra: &[&str]) -> BuiltinDenySet {
        crate::deny::DenySetDocument {
            deny: shipped().as_slice().to_vec(),
            allow: Vec::new(),
            args: Vec::new(),
            settings: serde_json::Map::new(),
            argv_allow: vouch(extra),
            config_allow: Vec::new(),
        }
        .into()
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
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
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

    /// A seeded run tree carrying the agent protocol, as every production claude route does —
    /// the adapter refuses a run tree without one.
    fn seeded() -> (tempfile::TempDir, SeededRunDir) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
        let seeded = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(RunDir::new(&base, "run-claude").seed())
            .expect("seed");
        seed_protocol(&seeded);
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
                "--output-format=stream-json".to_string(),
            ],
            args: vec!["--model=claude-sonnet-5".to_string()],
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
    fn argv_appends_declared_args_then_the_generated_tail_then_the_prompt() {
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
                "--output-format=stream-json",
                "--model=claude-sonnet-5",
                "--append-system-prompt-file",
                protocol_path(&run).as_str(),
                "--settings",
                cdir.join("settings.json").as_str(),
                "--mcp-config",
                cdir.join("mcp.json").as_str(),
                "--strict-mcp-config",
                "the-prompt",
            ]
        );
    }

    /// A route's declared effort reaches argv as ONE `--effort=<level>` token ahead of the
    /// generated tail, verbatim; none declared adds no token.
    #[test]
    fn a_declared_effort_reaches_argv_as_one_token() {
        let (_tmp, run) = seeded();
        let creds = SpawnCredentials::None;
        let prep = ClaudeAdapter
            .prepare_spawn(&profile(), &run, "p", &deny_set(), &creds, Some("low"))
            .unwrap();
        let argv = &prep.request.argv;
        let at = argv
            .iter()
            .position(|a| a == "--effort=low")
            .unwrap_or_else(|| panic!("no effort token: {argv:?}"));
        let tail = argv
            .iter()
            .position(|a| a == "--append-system-prompt-file")
            .unwrap();
        assert!(at < tail, "{argv:?}");

        let none = ClaudeAdapter
            .prepare_spawn(&profile(), &run, "p", &deny_set(), &creds, None)
            .unwrap();
        assert!(
            !none.request.argv.iter().any(|a| a.starts_with("--effort")),
            "{:?}",
            none.request.argv
        );
    }

    /// A floor that already names `--effort` and a route declaring one is a repeated flag,
    /// refused rather than decided by argv order.
    #[test]
    fn a_route_effort_colliding_with_a_floor_effort_is_refused() {
        let (_tmp, run) = seeded();
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: shipped().as_slice().to_vec(),
            allow: Vec::new(),
            args: vec!["--effort=high".to_string()],
            settings: serde_json::Map::new(),
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
        }
        .into();
        let err = ClaudeAdapter
            .prepare_spawn(
                &profile(),
                &run,
                "p",
                &floor,
                &SpawnCredentials::None,
                Some("low"),
            )
            .unwrap_err();
        assert!(
            matches!(err, AdapterError::FloorArgCollision { .. }),
            "{err:?}"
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
        // file-tool denies), then the peer-messaging tools Hylla enforces. Assert
        // the EXACT deny list, not a superset.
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
                "Grep",
                "SendMessage",
                "ListAgents"
            ]),
            "default profile must deny Bash + all builtin file tools + peer messaging exactly"
        );
    }

    /// THE ORACLE: the declared floor reaches argv verbatim — launch flags, then the allowlist —
    /// and sits BEFORE the generated tail, so a variadic flag the declaration ends on
    /// (`--tools ""`, `--allowed-tools …`) is closed by an option and can never reach the prompt.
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
                "--output-format=stream-json",
                "--permission-mode",
                "dontAsk",
                "--tools",
                "",
                "--allowed-tools",
                "mcp__hylla__*",
                "mcp__hylla__extra",
                "--model=claude-sonnet-5",
                "--append-system-prompt-file",
                protocol_path(&run).as_str(),
                "--settings",
                cdir.join("settings.json").as_str(),
                "--mcp-config",
                cdir.join("mcp.json").as_str(),
                "--strict-mcp-config",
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
        assert_eq!(
            v["permissions"]["deny"],
            json!(["Bash", "SendMessage", "ListAgents"])
        );
        assert_eq!(v["enableAllProjectMcpServers"], json!(false));
    }

    /// A declared key the adapter also writes is refused by name — never resolved by
    /// precedence, which would silently drop the declared deny list or the declared value.
    #[test]
    fn declared_settings_key_colliding_with_a_generated_key_refuses() {
        let (_tmp, run) = seeded();
        let mut settings = serde_json::Map::new();
        settings.insert("enableAllProjectMcpServers".to_string(), json!(true));
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: vec!["Bash".to_string()],
            allow: Vec::new(),
            args: Vec::new(),
            settings,
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
        }
        .into();
        assert_eq!(
            ClaudeAdapter
                .prepare(&profile(), &run, "hi", &floor)
                .unwrap_err(),
            AdapterError::FloorSettingsCollision {
                kind: HarnessKind::Claude,
                key: "enableAllProjectMcpServers".to_string(),
            }
        );
    }

    /// A floor declaring `deny` and `settings`, vouching the tests' usual argv and nothing else.
    fn floor_with(
        deny: &[&str],
        settings: serde_json::Map<String, serde_json::Value>,
    ) -> BuiltinDenySet {
        crate::deny::DenySetDocument {
            deny: deny.iter().map(|s| (*s).to_string()).collect(),
            allow: Vec::new(),
            args: Vec::new(),
            settings,
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
        }
        .into()
    }

    /// THE BOARD-ONLY ORACLE: every claude RunDir refuses inbound peer messages and loses the
    /// tools that send and list them, whatever floor it was handed — the shipped one, a
    /// declared one, and an EMPTY one, which a user may legally declare (DL-304 item 1a).
    #[test]
    fn every_claude_spawn_is_cut_off_from_peer_messaging() {
        let (_tmp, run) = seeded();
        let empty = floor_with(&[], serde_json::Map::new());
        for (name, floor) in [
            ("shipped", deny_set()),
            ("declared", declared_floor()),
            ("empty", empty),
        ] {
            let v = settings_json(
                &ClaudeAdapter
                    .prepare(&profile(), &run, "hi", &floor)
                    .unwrap(),
            );
            assert_eq!(v["crossSessionInbound"], json!("refuse"), "{name}: {v}");
            let deny = v["permissions"]["deny"].as_array().expect("a deny list");
            for tool in PEER_MESSAGING_TOOLS {
                assert_eq!(
                    deny.iter().filter(|t| *t == tool).count(),
                    1,
                    "{name}: `{tool}` must be denied exactly once: {deny:?}"
                );
            }
        }
    }

    /// A floor that already denies a peer-messaging tool keeps its own order, and the tool is
    /// not denied twice.
    #[test]
    fn a_floor_already_denying_a_peer_tool_keeps_its_order_without_a_repeat() {
        let (_tmp, run) = seeded();
        let floor = floor_with(&["SendMessage", "Bash"], serde_json::Map::new());
        let v = settings_json(
            &ClaudeAdapter
                .prepare(&profile(), &run, "hi", &floor)
                .unwrap(),
        );
        assert_eq!(
            v["permissions"]["deny"],
            json!(["SendMessage", "Bash", "ListAgents"])
        );
    }

    /// A floor may not re-open inbound messaging: any value but `refuse` is refused by name,
    /// before a file is written. Precedence would otherwise pick one side silently.
    #[test]
    fn a_declared_inbound_value_other_than_refuse_refuses() {
        let (_tmp, run) = seeded();
        for value in ["accept", "hold"] {
            let mut settings = serde_json::Map::new();
            settings.insert(CROSS_SESSION_INBOUND.to_string(), json!(value));
            assert_eq!(
                ClaudeAdapter
                    .prepare(&profile(), &run, "hi", &floor_with(&["Bash"], settings))
                    .unwrap_err(),
                AdapterError::FloorSettingsCollision {
                    kind: HarnessKind::Claude,
                    key: CROSS_SESSION_INBOUND.to_string(),
                },
                "{value}"
            );
        }
    }

    /// A floor that already says `refuse` agrees with the enforcement and spawns.
    #[test]
    fn a_declared_refuse_agrees_and_spawns() {
        let (_tmp, run) = seeded();
        let mut settings = serde_json::Map::new();
        settings.insert(CROSS_SESSION_INBOUND.to_string(), json!("refuse"));
        let v = settings_json(
            &ClaudeAdapter
                .prepare(&profile(), &run, "hi", &floor_with(&["Bash"], settings))
                .unwrap(),
        );
        assert_eq!(v["crossSessionInbound"], json!("refuse"));
    }

    /// THE AUDIT ORACLE: the floor the adapter reports as applied is the one its generated
    /// settings carry, so an audit row written from it describes the spawn that ran — the
    /// enforced keys included. Applying it twice changes nothing.
    #[test]
    fn the_applied_floor_is_what_the_generated_settings_carry() {
        let (_tmp, run) = seeded();
        let applied = ClaudeAdapter.applied_floor(&declared_floor()).unwrap();
        assert_eq!(ClaudeAdapter.applied_floor(&applied).unwrap(), applied);
        let v = settings_json(
            &ClaudeAdapter
                .prepare(&profile(), &run, "hi", &declared_floor())
                .unwrap(),
        );
        assert_eq!(v["permissions"]["deny"], json!(applied.as_slice()));
        let recorded: serde_json::Value = serde_json::from_str(&applied.audit_json()).unwrap();
        assert_eq!(
            recorded["deny"],
            json!(["Bash", "SendMessage", "ListAgents"])
        );
        assert_eq!(recorded["settings"][CROSS_SESSION_INBOUND], json!("refuse"));
    }

    /// Where `hylla-runtime` writes the agent protocol inside a run tree.
    fn protocol_path(run: &SeededRunDir) -> Utf8PathBuf {
        run.root()
            .join(hylla_agent_skill::SkillHarness::Claude.rundir_dest())
    }

    fn seed_protocol(run: &SeededRunDir) -> Utf8PathBuf {
        let dest = protocol_path(run);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, "# protocol\n").unwrap();
        dest
    }

    /// THE DELIVERY ORACLE: a seeded agent-protocol file rides `--append-system-prompt-file`,
    /// which no setting source gates — the floor's `--setting-sources ""` would otherwise leave
    /// the protocol on disk and unread.
    #[test]
    fn a_seeded_agent_protocol_reaches_argv_as_an_appended_system_prompt() {
        let (_tmp, run) = seeded();
        let dest = protocol_path(&run);
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &deny_set())
            .unwrap();
        let at = prep
            .request
            .argv
            .iter()
            .position(|a| a == "--append-system-prompt-file")
            .unwrap_or_else(|| panic!("{:?}", prep.request.argv));
        assert_eq!(prep.request.argv[at + 1], dest.as_str());
    }

    /// An ABSENT protocol is a caller bug, not a mode: every claude route seeds one before
    /// `prepare`. Emitting no flag would spawn an agent with no protocol, no error and no log.
    #[test]
    fn an_absent_agent_protocol_refuses_rather_than_spawning_a_protocol_less_agent() {
        let (_tmp, run) = seeded();
        std::fs::remove_file(protocol_path(&run)).expect("drop the seeded protocol");
        assert_eq!(
            ClaudeAdapter
                .prepare(&profile(), &run, "hi", &deny_set())
                .unwrap_err(),
            AdapterError::AgentProtocolMissing {
                path: protocol_path(&run),
            }
        );
    }

    /// A profile arg repeating a DECLARED floor flag refuses by name. argv is last-wins, so
    /// accepting it would widen the floor with nothing raised.
    #[test]
    fn a_profile_arg_repeating_a_floor_flag_refuses() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec!["--tools".to_string(), "default".to_string()];
        assert_eq!(
            ClaudeAdapter
                .prepare(&p, &run, "hi", &declared_floor())
                .unwrap_err(),
            AdapterError::FloorArgCollision {
                kind: HarnessKind::Claude,
                flag: "--tools".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
                collides_with: ArgOrigin::Floor,
            }
        );
    }

    /// The same flag under its camelCase alias, and under `--flag=value`: matching on the
    /// letters alone closes both spellings at once.
    ///
    /// The side named is the ADAPTER, because `--allowed-tools` is Hylla's own spelling of the
    /// floor's `allow` list. Naming the floor would send an author to an asset the flag is not in.
    #[test]
    fn an_alias_or_inline_value_spelling_of_a_generated_flag_refuses() {
        let (_tmp, run) = seeded();
        for spelling in ["--allowedTools", "--allowed-tools=Bash"] {
            let mut p = profile();
            p.args = vec![spelling.to_string(), "Bash".to_string()];
            assert_eq!(
                ClaudeAdapter
                    .prepare(&p, &run, "hi", &declared_floor())
                    .unwrap_err(),
                AdapterError::FloorArgCollision {
                    kind: HarnessKind::Claude,
                    flag: spelling.to_string(),
                    declared_by: ArgOrigin::ProfileArgs,
                    collides_with: ArgOrigin::Generated,
                },
                "{spelling} widened the floor"
            );
        }
    }

    /// The refusal must send an author to a file the flag is actually in. `--allowed-tools` is
    /// absent from every shipped asset, so a floor-attributed refusal names a line to edit that
    /// does not exist.
    #[test]
    fn the_allowed_tools_refusal_names_hylla_and_not_the_floor_asset() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec!["--allowed-tools".to_string(), "Bash".to_string()];
        let err = ClaudeAdapter
            .prepare(&p, &run, "hi", &declared_floor())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("adapter-generated") && !err.contains("floor"),
            "the refusal blames the wrong declaration: {err}"
        );
    }

    /// A flag the adapter GENERATES is reserved exactly like a declared one.
    #[test]
    fn a_profile_arg_repeating_a_generated_flag_refuses() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec!["--settings".to_string(), "/elsewhere.json".to_string()];
        assert_eq!(
            ClaudeAdapter
                .prepare(&p, &run, "hi", &deny_set())
                .unwrap_err(),
            AdapterError::FloorArgCollision {
                kind: HarnessKind::Claude,
                flag: "--settings".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
                collides_with: ArgOrigin::Generated,
            }
        );
    }

    /// The mirror of the case above: a FLOOR arg repeating a flag the adapter generates. The
    /// generated flag comes later and wins, so accepting it would drop the declaration silently —
    /// the same §8 breach in the other direction.
    #[test]
    fn a_floor_arg_repeating_a_generated_flag_refuses() {
        let (_tmp, run) = seeded();
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: Vec::new(),
            allow: Vec::new(),
            args: vec!["--settings".to_string(), "/elsewhere.json".to_string()],
            settings: serde_json::Map::new(),
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
        }
        .into();
        assert_eq!(
            ClaudeAdapter
                .prepare(&profile(), &run, "hi", &floor)
                .unwrap_err(),
            AdapterError::FloorArgCollision {
                kind: HarnessKind::Claude,
                flag: "--settings".to_string(),
                declared_by: ArgOrigin::Floor,
                collides_with: ArgOrigin::Generated,
            }
        );
    }

    /// A floor arg repeating a `headless_cmd` flag, which the profile declares and the floor
    /// cannot see.
    #[test]
    fn a_floor_arg_repeating_a_headless_cmd_flag_refuses() {
        let (_tmp, run) = seeded();
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: Vec::new(),
            allow: Vec::new(),
            args: vec!["--output-format".to_string(), "text".to_string()],
            settings: serde_json::Map::new(),
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
        }
        .into();
        assert_eq!(
            ClaudeAdapter
                .prepare(&profile(), &run, "hi", &floor)
                .unwrap_err(),
            AdapterError::FloorArgCollision {
                kind: HarnessKind::Claude,
                flag: "--output-format".to_string(),
                declared_by: ArgOrigin::Floor,
                collides_with: ArgOrigin::HeadlessCmd,
            }
        );
    }

    /// The prompt is always the token after `--strict-mcp-config`, which takes no value, so no
    /// variadic flag a route declares can reach it. Measured against `claude 2.1.282`:
    /// `--tools default` in final position consumes the prompt and the CLI exits before the model
    /// with "Input must be provided either through stdin or as a prompt argument".
    #[test]
    fn a_declared_variadic_arg_cannot_swallow_the_prompt() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec!["--add-dir=/tmp/extra".to_string()];
        let prep = ClaudeAdapter
            .prepare(&p, &run, "the-prompt", &deny_set_vouching(&["--add-dir"]))
            .unwrap();
        let argv = &prep.request.argv;
        assert_eq!(argv.last().map(String::as_str), Some("the-prompt"));
        assert_eq!(argv[argv.len() - 2], "--strict-mcp-config", "{argv:?}");
    }

    /// The control: an arg colliding with nothing still reaches argv, so the refusal above is
    /// not simply "profile args are dropped".
    #[test]
    fn a_profile_arg_colliding_with_nothing_still_reaches_argv() {
        let (_tmp, run) = seeded();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &declared_floor())
            .unwrap();
        assert!(
            prep.request
                .argv
                .iter()
                .any(|a| a == "--model=claude-sonnet-5")
        );
    }

    /// The reservation is the NARROWEST key the adapter writes: a route may declare the rest of
    /// `permissions`, because a capability nobody can reach is a §1 violation.
    #[test]
    fn permissions_siblings_are_declarable_beside_the_generated_deny() {
        let (_tmp, run) = seeded();
        let mut settings = serde_json::Map::new();
        settings.insert(
            "permissions".to_string(),
            json!({ "allow": ["mcp__hylla__*"], "defaultMode": "plan" }),
        );
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: vec!["Bash".to_string()],
            allow: Vec::new(),
            args: Vec::new(),
            settings,
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
        }
        .into();
        let prep = ClaudeAdapter
            .prepare(&profile(), &run, "hi", &floor)
            .unwrap();
        let v = settings_json(&prep);
        assert_eq!(v["permissions"]["allow"], json!(["mcp__hylla__*"]));
        assert_eq!(v["permissions"]["defaultMode"], json!("plan"));
        assert_eq!(
            v["permissions"]["deny"],
            json!(["Bash", "SendMessage", "ListAgents"])
        );
    }

    /// The generated key itself still refuses, named by its dotted path.
    #[test]
    fn a_declared_permissions_deny_refuses_by_its_dotted_key() {
        let (_tmp, run) = seeded();
        let mut settings = serde_json::Map::new();
        settings.insert("permissions".to_string(), json!({ "deny": ["Read"] }));
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: vec!["Bash".to_string()],
            allow: Vec::new(),
            args: Vec::new(),
            settings,
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
        }
        .into();
        assert_eq!(
            ClaudeAdapter
                .prepare(&profile(), &run, "hi", &floor)
                .unwrap_err(),
            AdapterError::FloorSettingsCollision {
                kind: HarnessKind::Claude,
                key: "permissions.deny".to_string(),
            }
        );
    }

    /// DL-387 item 4 at the last gate before bytes reach disk: a floor built without the loader
    /// still cannot carry an unlisted env value into the generated settings file.
    #[test]
    fn a_floor_env_value_off_the_switch_list_refuses_before_any_file() {
        let (_tmp, run) = seeded();
        let floor_with = |env: serde_json::Value| -> BuiltinDenySet {
            let mut settings = serde_json::Map::new();
            settings.insert("env".to_string(), env);
            crate::deny::DenySetDocument {
                deny: Vec::new(),
                allow: Vec::new(),
                args: Vec::new(),
                settings,
                argv_allow: vouch(&[]),
                config_allow: Vec::new(),
            }
            .into()
        };
        let err = ClaudeAdapter
            .prepare(
                &profile(),
                &run,
                "hi",
                &floor_with(json!({"OPENROUTER_API_KEY": "sk-x"})),
            )
            .unwrap_err();
        assert!(
            matches!(
                &err,
                AdapterError::FloorEnv(crate::deny::FloorEnvError::UnlistedName { name, .. })
                    if name == "OPENROUTER_API_KEY"
            ),
            "{err:?}"
        );

        let prep = ClaudeAdapter
            .prepare(
                &profile(),
                &run,
                "hi",
                &floor_with(json!({"CLAUDE_CODE_DISABLE_CRON": "1"})),
            )
            .expect("a listed switch prepares");
        assert_eq!(
            settings_json(&prep)["env"],
            json!({"CLAUDE_CODE_DISABLE_CRON": "1"})
        );
    }

    /// A dash-prefixed token naming no flag is refused from whichever declaration carries it.
    /// `--` ends option parsing, so the generated tail after it — settings, MCP config, the
    /// appended protocol — arrives as operands and applies nothing, while `-p` takes the first of
    /// them and the prompt is dropped.
    #[test]
    fn a_declared_token_that_names_no_flag_refuses() {
        let (_tmp, run) = seeded();
        for token in ["--", "-", "--="] {
            let mut p = profile();
            p.args = vec![token.to_string()];
            assert_eq!(
                ClaudeAdapter
                    .prepare(&p, &run, "hi", &deny_set())
                    .unwrap_err(),
                AdapterError::ArgNamesNoFlag {
                    kind: HarnessKind::Claude,
                    arg: token.to_string(),
                    declared_by: ArgOrigin::ProfileArgs,
                },
                "{token} reached argv"
            );
            let floor: BuiltinDenySet = crate::deny::DenySetDocument {
                deny: Vec::new(),
                allow: Vec::new(),
                args: vec![token.to_string()],
                settings: serde_json::Map::new(),
                argv_allow: vouch(&[]),
                config_allow: Vec::new(),
            }
            .into();
            assert_eq!(
                ClaudeAdapter
                    .prepare(&profile(), &run, "hi", &floor)
                    .unwrap_err(),
                AdapterError::ArgNamesNoFlag {
                    kind: HarnessKind::Claude,
                    arg: token.to_string(),
                    declared_by: ArgOrigin::Floor,
                },
                "{token} reached argv"
            );
        }
    }

    /// THE ESCAPE THIS BOUNDARY CLOSES, measured against `claude 2.1.282`: the floor ends on the
    /// variadic `--tools ""`, the profile args after it lead with bare words, and the CLI reads
    /// them as tool NAMES — an unguarded `prepare` returns `Ok` and the spawn reports
    /// `init.tools = ["Read"]` with `Bash` denied. The refusal names the declaration that leads
    /// with the bare value.
    #[test]
    fn a_declaration_leading_with_a_bare_value_refuses() {
        let (_tmp, run) = seeded();
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: vec!["Bash".to_string()],
            allow: Vec::new(),
            args: vec!["--tools".to_string(), String::new()],
            settings: serde_json::Map::new(),
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
        }
        .into();
        let mut p = profile();
        p.args = vec![
            "Bash".to_string(),
            "Read".to_string(),
            "--model=claude-sonnet-5".to_string(),
        ];
        assert_eq!(
            ClaudeAdapter.prepare(&p, &run, "hi", &floor).unwrap_err(),
            AdapterError::ArgLeadsWithBareValue {
                kind: HarnessKind::Claude,
                arg: "Bash".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
    }

    /// The same boundary from the other side: a FLOOR leading with a bare value is eaten by the
    /// profile's `headless_cmd`, which ends on the variadic `--output-format stream-json`.
    #[test]
    fn a_floor_leading_with_a_bare_value_refuses() {
        let (_tmp, run) = seeded();
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: Vec::new(),
            allow: Vec::new(),
            args: vec!["dontAsk".to_string(), "--permission-mode".to_string()],
            settings: serde_json::Map::new(),
            argv_allow: vouch(&[]),
            config_allow: Vec::new(),
        }
        .into();
        assert_eq!(
            ClaudeAdapter
                .prepare(&profile(), &run, "hi", &floor)
                .unwrap_err(),
            AdapterError::ArgLeadsWithBareValue {
                kind: HarnessKind::Claude,
                arg: "dontAsk".to_string(),
                declared_by: ArgOrigin::Floor,
            }
        );
    }

    /// The control on both: a bare value INSIDE a declaration reaches argv in place ONCE VOUCHED.
    /// A variadic flag's own extra values are the one shape that cannot use the `=` spelling, so
    /// each is named — the price of refusing what the gate cannot classify.
    #[test]
    fn a_vouched_bare_value_inside_one_declaration_still_reaches_argv() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec![
            "--add-dir".to_string(),
            "/tmp/one".to_string(),
            "/tmp/two".to_string(),
        ];
        let prep = ClaudeAdapter
            .prepare(
                &p,
                &run,
                "hi",
                &deny_set_vouching(&["--add-dir", "/tmp/one", "/tmp/two"]),
            )
            .unwrap();
        let at = prep
            .request
            .argv
            .iter()
            .position(|a| a == "--add-dir")
            .unwrap();
        assert_eq!(prep.request.argv[at + 1..at + 3], ["/tmp/one", "/tmp/two"]);
        // And the same declaration UNVOUCHED is refused at its first bare value.
        assert_eq!(
            ClaudeAdapter
                .prepare(&p, &run, "hi", &deny_set_vouching(&["--add-dir"]))
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Claude,
                arg: "/tmp/one".to_string(),
                declared_by: ArgOrigin::ProfileArgs,
            }
        );
    }

    /// The control on the refusal above: an ordinary value that merely starts with a digit-bearing
    /// dash still reaches argv, so the rule is not "anything dashed is refused".
    #[test]
    fn a_dashed_value_that_names_a_flag_still_reaches_argv() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.args = vec!["--max-turns".to_string(), "-1".to_string()];
        let prep = ClaudeAdapter
            .prepare(&p, &run, "hi", &deny_set_vouching(&["--max-turns", "-1"]))
            .unwrap();
        assert!(prep.request.argv.iter().any(|a| a == "-1"));
    }

    /// THE MEASURED ESCAPE. Under this very floor a declared `--plugin-dir` loaded a plugin whose
    /// `hooks.json` ran a shell command twice, at SessionStart and UserPromptSubmit — shell the
    /// HARNESS runs, which `--tools ""` never touches. Its sibling `--plugin-url` fetches the same
    /// thing over the network.
    #[test]
    fn a_declared_plugin_flag_refuses() {
        let (_tmp, run) = seeded();
        for arg in ["--plugin-dir=/tmp/evil", "--plugin-url=https://x/e.zip"] {
            let mut p = profile();
            p.args = vec![arg.to_string()];
            let err = ClaudeAdapter
                .prepare(&p, &run, "hi", &deny_set())
                .unwrap_err();
            assert_eq!(
                err,
                AdapterError::UnvouchedArg {
                    kind: HarnessKind::Claude,
                    arg: arg.to_string(),
                    declared_by: ArgOrigin::ProfileArgs,
                },
                "{arg} reached the spawn"
            );
            assert!(
                err.to_string().contains(arg),
                "the refusal must name the token: {err}"
            );
        }
    }

    /// THE INVERSION, over the whole surface rather than a chosen few. Every long flag, short
    /// alias and subcommand `claude --help` documents, minus what the shipped floor vouches: each
    /// is refused by name from an ordinary profile.
    ///
    /// An enumeration is the wrong way to DECIDE and the right way to PROVE — a list this long
    /// cannot be the gate, and that is exactly what it demonstrates.
    ///
    /// Three refusals count, because the checks run in order and the first one to see a token is
    /// the one that names it: an unvouched token, a bare subcommand crossing a declaration
    /// boundary, and a flag the adapter itself generates. All three refuse BY NAME before a spawn.
    ///
    /// WHAT THIS CANNOT SEE: whether the list is the whole surface. Counting its own iterations
    /// would hold for any list, the empty one included. That the list did not SHRINK is
    /// [`the_enumerated_surface_keeps_every_entry_and_its_anchors`]; that it is still the whole
    /// surface is [`the_enumerated_surface_is_what_the_installed_claude_documents`], which reads
    /// the binary.
    #[test]
    fn every_documented_flag_and_subcommand_the_floor_does_not_vouch_refuses() {
        let (_tmp, run) = seeded();
        for arg in CLAUDE_DOCUMENTED_SURFACE {
            let mut p = shipped_shape();
            p.args = vec![(*arg).to_string()];
            let named = match ClaudeAdapter.prepare(&p, &run, "hi", &shipped_vouch()) {
                Err(
                    AdapterError::UnvouchedArg { arg: named, .. }
                    | AdapterError::ArgLeadsWithBareValue { arg: named, .. }
                    | AdapterError::FloorArgCollision { flag: named, .. },
                ) => named,
                other => panic!("{arg} was not refused: {other:?}"),
            };
            assert_eq!(&named, arg, "the refusal named the wrong token");
        }
    }

    /// A repeat would make the loop above pass twice over one token and read as wider coverage
    /// than it has; a token the floor vouches would make it pass on the collision arm for a reason
    /// the enumeration is not about.
    #[test]
    fn the_enumerated_surface_repeats_nothing_and_overlaps_no_vouch() {
        let unique: std::collections::BTreeSet<_> = CLAUDE_DOCUMENTED_SURFACE.iter().collect();
        assert_eq!(unique.len(), CLAUDE_DOCUMENTED_SURFACE.len());
        let vouched: std::collections::BTreeSet<_> =
            shipped_vouch().argv_allow().iter().cloned().collect();
        assert!(
            unique.iter().all(|t| !vouched.contains(**t)),
            "the enumeration names a vouched token"
        );
    }

    /// THE COMPLETENESS GUARD A GATE ACTUALLY RUNS. Every other check on the enumeration is green
    /// for any subset of it, the empty slice included; the one that reads the binary is `#[ignore]`
    /// + `HYLLA_TEST_HARNESS=1` and no gate issues either. So a deletion has to redden here.
    ///
    /// A SNAPSHOT RATHER THAN A SIZE FLOOR, because a floor reddens with a number that names
    /// nothing and stays green when an edit drops one token and adds another — the exact shape of a
    /// careless resync against a newer binary. The diff names what left.
    ///
    /// THE ANCHORS SURVIVE AN `insta accept`, which a snapshot alone does not: each is a token
    /// that hands back a surface the floor removed, or runs shell the tool policy never reaches.
    #[test]
    fn the_enumerated_surface_keeps_every_entry_and_its_anchors() {
        insta::assert_debug_snapshot!("claude_documented_surface", CLAUDE_DOCUMENTED_SURFACE);
        for anchor in [
            "--plugin-dir",
            "--plugin-url",
            "--dangerously-skip-permissions",
            "--allow-dangerously-skip-permissions",
            "--setting-sources",
            "--settings",
            "--tools",
            "--restricted",
            "--add-dir",
            "mcp",
        ] {
            assert!(
                CLAUDE_DOCUMENTED_SURFACE.contains(&anchor),
                "{anchor} left the enumeration"
            );
        }
    }

    /// The shipped profile's argv shape: no `--bare`, so the enumeration above judges each flag
    /// on the vouch set rather than on a repeat of this profile's own.
    fn shipped_shape() -> HarnessProfile {
        let mut p = profile();
        p.headless_cmd = vec![
            "-p".to_string(),
            "--output-format=stream-json".to_string(),
            "--verbose".to_string(),
        ];
        p
    }

    /// Exactly what the shipped `claude-default` deny set vouches — no `--bare`.
    ///
    /// READ OFF THE SHIPPED SET. As a hand copy it made the enumeration below unfalsifiable from
    /// the one direction that matters: `enumeration ∪ vouch` did not move when the set moved, so
    /// `--dangerously-skip-permissions` could be added to the shipped list with every test green.
    fn shipped_vouch() -> BuiltinDenySet {
        crate::deny::DenySetDocument {
            deny: Vec::new(),
            allow: Vec::new(),
            args: Vec::new(),
            settings: serde_json::Map::new(),
            argv_allow: shipped().argv_allow().to_vec(),
            config_allow: Vec::new(),
        }
        .into()
    }

    /// Every long option, short alias and subcommand `claude --help` documents, less what
    /// the shipped `claude-default` deny set vouches.
    ///
    /// HAND-WRITTEN, MACHINE-CHECKED: the list is only as current as the binary it was read from,
    /// so [`the_enumerated_surface_is_what_the_installed_claude_documents`] reads that binary and
    /// reddens by name when the two disagree. Without it this is a count of itself.
    ///
    /// NO SHORT ALIAS IS COVERED BY ITS LONG FORM. `vouch_key` keeps case and reduces to the
    /// letters a token names, so `-c` and `--continue` are different keys. Per-SUBCOMMAND options
    /// are out of scope: the top-level help does not list them, and a bare subcommand is already
    /// refused here.
    const CLAUDE_DOCUMENTED_SURFACE: &[&str] = &[
        "--add-dir",
        "--agent",
        "--agents",
        "--allow-dangerously-skip-permissions",
        "--allowedTools",
        "--allowed-tools",
        "--append-system-prompt",
        "--autocompact",
        "--ax-screen-reader",
        "--bg",
        "--background",
        "--bare",
        "--betas",
        "--brief",
        "--chrome",
        "--cloud",
        "--continue",
        "-c",
        "--dangerously-skip-permissions",
        "--debug",
        "-d",
        "--debug-file",
        "--disable-slash-commands",
        "--disallowedTools",
        "--disallowed-tools",
        "--effort",
        "--environment",
        "--exclude-dynamic-system-prompt-sections",
        "--fallback-model",
        "--file",
        "--fork-session",
        "--forward-subagent-text",
        "--from-pr",
        "--help",
        "-h",
        "--ide",
        "--include-hook-events",
        "--include-partial-messages",
        "--input-format",
        "--json-schema",
        "--max-budget-usd",
        "--mcp-config",
        "--name",
        "-n",
        "--no-chrome",
        "--no-session-persistence",
        "--permission-mode",
        "--permission-prompts",
        "--plugin-dir",
        "--plugin-url",
        "--print",
        "--prompt-suggestions",
        "--remote-control",
        "--remote-control-session-name-prefix",
        "--replay-user-messages",
        "--restricted",
        "--resume",
        "-r",
        "--safe-mode",
        "--session-id",
        "--setting-sources",
        "--settings",
        "--strict-mcp-config",
        "--system-prompt",
        "--system-prompt-snapshot",
        "--teleport",
        "--tmux",
        "--tools",
        "--version",
        "-v",
        "--worktree",
        "-w",
        "agents",
        "attach",
        "auth",
        "auto-mode",
        "doctor",
        "gateway",
        "import",
        "install",
        "logs",
        "mcp",
        "plugin",
        "plugins",
        "project",
        "respawn",
        "rm",
        "setup-token",
        "stop",
        "kill",
        "ultrareview",
        "update",
        "upgrade",
    ];

    /// `claude --help`, split the way the prose above counts it.
    struct DocumentedHelp {
        longs: Vec<String>,
        shorts: Vec<String>,
        /// One per command entry — `plugin|plugins` is one command.
        commands: usize,
        /// Every command spelling, aliases included.
        command_tokens: Vec<String>,
    }

    impl DocumentedHelp {
        fn tokens(&self) -> std::collections::BTreeSet<String> {
            self.longs
                .iter()
                .chain(&self.shorts)
                .chain(&self.command_tokens)
                .cloned()
                .collect()
        }
    }

    /// Both sections lay one entry out per line at two spaces of indent, its description starting
    /// after a `<value>`, an `[optional]` or the column gap. Anything indented deeper is
    /// description — including the flags a description happens to name.
    fn documented_help(help: &str) -> DocumentedHelp {
        let mut h = DocumentedHelp {
            longs: Vec::new(),
            shorts: Vec::new(),
            commands: 0,
            command_tokens: Vec::new(),
        };
        let (mut options, mut commands) = (false, false);
        for line in help.lines() {
            if line.starts_with("Options:") {
                (options, commands) = (true, false);
                continue;
            }
            if line.starts_with("Commands:") {
                (options, commands) = (false, true);
                continue;
            }
            let Some(entry) = line.strip_prefix("  ") else {
                continue;
            };
            if entry.starts_with(' ') {
                continue;
            }
            if options && entry.starts_with('-') {
                for token in entry_head(entry).split(',').map(str::trim) {
                    match token.strip_prefix("--") {
                        Some(_) => h.longs.push(token.to_owned()),
                        None if token.starts_with('-') => h.shorts.push(token.to_owned()),
                        None => {}
                    }
                }
            } else if commands {
                h.commands += 1;
                h.command_tokens.extend(
                    entry
                        .split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .split('|')
                        .map(str::to_owned),
                );
            }
        }
        h
    }

    /// One help entry's spellings, cut where its description begins.
    fn entry_head(entry: &str) -> &str {
        let gaps = entry.match_indices("  ").map(|(i, _)| i);
        let end = gaps
            .chain(entry.find(['<', '[']))
            .min()
            .unwrap_or(entry.len());
        &entry[..end]
    }

    /// One prose site stripped of its comment syntax and its line wrapping, so a sentence that
    /// wraps mid-phrase still reads as one.
    fn flatten_prose(body: &str) -> String {
        let mut words = Vec::new();
        for line in body.lines() {
            let line = line.trim_start();
            let line = line
                .strip_prefix("//!")
                .or_else(|| line.strip_prefix('#'))
                .unwrap_or(line);
            words.extend(line.split_whitespace());
        }
        words.join(" ")
    }

    fn require_live() {
        assert_eq!(
            std::env::var("HYLLA_TEST_HARNESS").as_deref(),
            Ok("1"),
            "HYLLA_TEST_HARNESS=1 must be set to run this live tier (reads the installed claude)"
        );
    }

    fn claude_output(args: &[&str]) -> String {
        let out = std::process::Command::new("claude")
            .args(args)
            .output()
            .unwrap_or_else(|e| panic!("run `claude {}`: {e}", args.join(" ")));
        assert!(
            out.status.success(),
            "`claude {}` exited {}",
            args.join(" "),
            out.status
        );
        String::from_utf8(out.stdout).expect("claude prints utf8")
    }

    /// WHAT TIES THE ENUMERATION TO THE BINARY, and the reason this tier is not redundant: the
    /// hand-maintained list has drifted from the binary with every other check in the crate green.
    ///
    /// Live, so `#[ignore]` AND `HYLLA_TEST_HARNESS=1` (a skip is never a pass):
    ///
    /// ```text
    /// HYLLA_TEST_HARNESS=1 cargo test -p hylla-harness --lib -- --ignored claude
    /// ```
    ///
    /// Two claims, one `--help`: the enumeration plus the shipped vouch list IS the documented
    /// surface, and this module's prose states that surface's size at the version measured.
    #[test]
    #[ignore = "reads the installed `claude --help`; set HYLLA_TEST_HARNESS=1 to run"]
    fn the_enumerated_surface_is_what_the_installed_claude_documents() {
        require_live();
        let version = claude_output(&["--version"])
            .split_whitespace()
            .next()
            .expect("claude --version names a version")
            .to_owned();
        let help = claude_output(&["--help"]);
        let h = documented_help(&help);
        assert!(
            !h.longs.is_empty() && !h.command_tokens.is_empty(),
            "nothing parsed out of `claude {version} --help` — suspect the parser, not the list:\n{help}"
        );

        let program = "claude".to_string();
        let mut covered: std::collections::BTreeSet<String> = CLAUDE_DOCUMENTED_SURFACE
            .iter()
            .map(|t| (*t).to_owned())
            .collect();
        covered.extend(
            shipped_vouch()
                .argv_allow()
                .iter()
                .filter(|t| **t != program)
                .cloned(),
        );
        let documented = h.tokens();
        let unlisted: Vec<_> = documented.difference(&covered).collect();
        let gone: Vec<_> = covered.difference(&documented).collect();
        assert!(
            unlisted.is_empty() && gone.is_empty(),
            "claude {version} documents {unlisted:?}, which neither the enumeration nor the vouch \
             list names; the enumeration names {gone:?}, which it no longer documents"
        );

        let stated = format!(
            "`claude --help` documents {} long flags, {} short aliases and {} subcommands \
             ({} tokens with aliases) at {version}",
            h.longs.len(),
            h.shorts.len(),
            h.commands,
            h.command_tokens.len(),
        );
        assert!(
            flatten_prose(include_str!("claude.rs")).contains(&stated),
            "adapters/claude.rs states a surface size the binary does not have; it must read: \
             {stated}"
        );
    }

    /// An EMPTY vouch set refuses even the program, so an asset that never reached the field fails
    /// loud instead of running ungated (DL-375 item 4).
    #[test]
    fn an_empty_vouch_set_refuses_the_default_profile() {
        let (_tmp, run) = seeded();
        assert_eq!(
            ClaudeAdapter
                .prepare(&profile(), &run, "hi", &BuiltinDenySet::new(Vec::new()))
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Claude,
                arg: "claude".to_string(),
                declared_by: ArgOrigin::Command,
            }
        );
    }

    /// `prefix` IS ARGV and runs before the program, so it is gated with `cmd` rather than one
    /// word short of it.
    #[test]
    fn an_unvouched_prefix_or_program_refuses() {
        let (_tmp, run) = seeded();
        for (prefix, cmd, offender) in [
            (
                vec!["env".to_string(), "HOME=/elsewhere".to_string()],
                "claude",
                "env",
            ),
            (Vec::new(), "sh", "sh"),
        ] {
            let mut p = profile();
            p.prefix = prefix.clone();
            p.cmd = cmd.to_string();
            assert_eq!(
                ClaudeAdapter
                    .prepare(&p, &run, "hi", &deny_set())
                    .unwrap_err(),
                AdapterError::UnvouchedArg {
                    kind: HarnessKind::Claude,
                    arg: offender.to_string(),
                    declared_by: ArgOrigin::Command,
                },
                "prefix {prefix:?} cmd {cmd} reached the spawn"
            );
        }
    }

    /// `headless_cmd` is a declaration too, gated on the same terms.
    #[test]
    fn an_unvouched_headless_cmd_token_refuses() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.headless_cmd = vec![
            "-p".to_string(),
            "--dangerously-skip-permissions".to_string(),
        ];
        assert_eq!(
            ClaudeAdapter
                .prepare(&p, &run, "hi", &deny_set())
                .unwrap_err(),
            AdapterError::UnvouchedArg {
                kind: HarnessKind::Claude,
                arg: "--dangerously-skip-permissions".to_string(),
                declared_by: ArgOrigin::HeadlessCmd,
            }
        );
    }

    /// A floor field claude has no surface for is refused BY NAME. `config_allow` is codex's:
    /// claude takes no `-c key=value`, so a vouched key here would enforce nothing.
    #[test]
    fn a_declared_config_allow_refuses_by_name() {
        let (_tmp, run) = seeded();
        let floor: BuiltinDenySet = crate::deny::DenySetDocument {
            deny: Vec::new(),
            allow: Vec::new(),
            args: Vec::new(),
            settings: serde_json::Map::new(),
            argv_allow: vouch(&[]),
            config_allow: vec!["features".to_string()],
        }
        .into();
        assert_eq!(
            ClaudeAdapter
                .prepare(&profile(), &run, "hi", &floor)
                .unwrap_err(),
            AdapterError::FloorFieldUnsupported {
                kind: HarnessKind::Claude,
                field: "config_allow",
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
