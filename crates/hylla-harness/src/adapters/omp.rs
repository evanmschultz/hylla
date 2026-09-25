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
//! (INV-200). `PI_CODING_AGENT_DIR` ("Session storage directory (default:
//! `~/.omp/agent`)", `omp --help`) is redirected into the run tree so even
//! session/cache state never touches `~/.omp`.
//!
//! The default profile ([`crate::defaults::default_omp`]) carries `-p` in
//! `headless_cmd`; this adapter appends `--profile <name> --config <deny.yml>`,
//! then user `args`, then the prompt as the final positional argument
//! (`omp -p "<prompt>"`; the H3 engine spawns with a null stdin).
//!
//! ## Default-deny profile (SPEC §1.1.29, DL-61)
//!
//! A run-tree-rooted `config.yml` (loaded via the documented `--config` overlay
//! flag) carries a `tools.approval` deny record built from the ROUTE'S DECLARED
//! deny set ([`render_deny_config_yml`], DL-304 item 1). omp has NO structural
//! tool-removal surface, so approval-deny IS the mechanism — a denied tool stays
//! advertised and only its CALL fails closed, overriding the default `yolo`
//! `tools.approvalMode`. A tool the declaration omits stays reachable: `mcp__*`
//! and the read tier (`read`/`grep`/`glob`/`lsp`) are untouched by the shipped
//! default, so the gated GDD MCP is the only WRITE surface and is NOT the only
//! surface that reads code. INHERITANCE CAVEAT: this
//! overlay does NOT strip inherited MCP; parent `~/.claude`/`~/.codex` servers
//! are already excluded by the clean-workspace `.mcp.json` seed above (omp's
//! cwd dir auto-inherit sees ONLY Hylla's seeded servers) — no new stripping
//! mechanism is invented here.
//!
//! Hard-fails [`AdapterError::OmpUnseeded`] when the profile carries no isolated
//! config dir — the default ships `config_dir` empty as a caller-fill
//! placeholder, so an empty value means the caller never finalized the profile
//! for a run; refusing prevents a fallback to parent state.

use super::support::{base_argv, mcp_servers, resolve_auth, spawn_request};
use super::{AdapterError, HarnessAdapter, HarnessKind, PreparedSpawn, SeedFile};
use crate::deny::BuiltinDenySet;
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
        deny: &BuiltinDenySet,
        credentials: &SpawnCredentials,
    ) -> Result<PreparedSpawn, AdapterError> {
        // omp unseeded ⇒ hard fail: an empty config_dir means the caller never
        // finalized the profile for a run; omp would auto-inherit parent state.
        if profile.config_seed.config_dir.as_str().is_empty() {
            return Err(AdapterError::OmpUnseeded);
        }
        // omp honours the deny list through its approval overlay and nothing else.
        if let Some(field) = deny.first_non_deny_field() {
            return Err(AdapterError::FloorFieldUnsupported {
                kind: HarnessKind::Omp,
                field,
            });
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

        // Default-deny config overlay (SPEC §1.1.29, DL-61): a run-tree-rooted
        // `config.yml` carrying the `tools.approval` deny record, loaded via the
        // documented `--config <file>` overlay flag (verified `omp --help`,
        // omp/16.3.12: "Load an extra config.yml-style overlay for this run").
        // Explicit `--config` is used instead of auto-discovery so the deny set
        // is applied deterministically regardless of omp's config-search order.
        let deny_config_path = run.omp_profile().join("config.yml");

        let mut argv = base_argv(profile);
        argv.push("--profile".to_string());
        argv.push(profile_name.clone());
        argv.push("--config".to_string());
        argv.push(deny_config_path.as_str().to_string());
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
            seed_files: vec![
                SeedFile {
                    path: seed_path,
                    contents: serde_json::to_string_pretty(&mcp).expect("seed json serializes"),
                },
                SeedFile {
                    path: deny_config_path,
                    contents: render_deny_config_yml(deny),
                },
            ],
            sensitive_copies,
        })
    }
}

/// Render the generated omp `config.yml`: a `tools.approval` record mapping
/// each DECLARED tool name to `deny`. Hand-rendered (no YAML dep — mirrors the
/// codex hand-rendered TOML) as a flat 2-level map, in declaration order.
///
/// HONEST LIMIT, and it is the whole reason this is an overlay rather than a
/// removal: omp has NO structural tool-removal surface (verified vs
/// `omp/16.3.12` — `--no-tools`/`--tools` gate the WHOLE built-in set, there is
/// no per-tool disable; `tools.<name>.enabled` toggles exist only for a subset).
/// So approval-deny IS the mechanism: a denied tool STAYS ADVERTISED to the
/// model, and only the CALL fails closed (`tools.approval.<tool> = deny`
/// overrides the global `tools.approvalMode`, which defaults to `yolo`). Per
/// DL-197 that buys authority-gating-by-refusal and buys NOTHING for context
/// minimality here. A tool the declaration omits — `mcp__*`, and the read tier
/// `read`/`grep`/`glob`/`lsp` — stays fully reachable.
///
/// Names are rendered as JSON strings, which are valid YAML double-quoted keys:
/// the list is user data now, and a bare key carrying `:` or `#` would silently
/// reshape the document. Matching is EXACT in omp (`Object.hasOwn`, no
/// normalization), so a name that does not match the canonical tool id
/// byte-for-byte is INERT — the `ast-edit`/`ast_edit` hole.
fn render_deny_config_yml(deny: &BuiltinDenySet) -> String {
    let mut out = String::from("tools:\n  approval:\n");
    for tool in deny.as_slice() {
        out.push_str("    ");
        out.push_str(&serde_json::to_string(tool).expect("a string serializes"));
        out.push_str(": deny\n");
    }
    out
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

    /// The set these tests hand the adapter. Mirrors `packaging/lagom/deny/omp-default.toml` so
    /// the generated `config.yml` snapshot stays the shipped shape; the adapter itself compiles no
    /// deny value, and that the ASSET is what a real route resolves is locked in
    /// `hylla-runtime/tests/declared_deny_set_reaches_the_spawn.rs`.
    fn deny_set() -> BuiltinDenySet {
        BuiltinDenySet::new(
            [
                "bash",
                "edit",
                "write",
                "ast_edit",
                "memory_edit",
                "eval",
                "browser",
                "task",
                "generate_image",
                "github",
                "debug",
                "checkpoint",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        )
    }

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

    /// A floor field omp has no surface for is refused BY NAME, never dropped — each field on
    /// its own, so one refusal cannot mask a missing check on another.
    #[test]
    fn a_floor_field_omp_cannot_honour_is_refused_by_name() {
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
                deny: vec!["bash".to_string()],
                allow,
                args,
                settings,
            }
            .into();
            assert_eq!(
                OmpAdapter
                    .prepare(&profile(), &run, "x", &floor)
                    .unwrap_err(),
                AdapterError::FloorFieldUnsupported {
                    kind: HarnessKind::Omp,
                    field,
                }
            );
        }
    }

    #[test]
    fn argv_has_profile_flag_and_positional_prompt() {
        let (_tmp, run) = seeded();
        let prep = OmpAdapter
            .prepare(&profile(), &run, "run-it", &deny_set())
            .unwrap();
        assert_eq!(
            prep.request.argv,
            vec![
                "omp",
                "-p",
                "--profile",
                "hylla-run-omp",
                "--config",
                run.omp_profile().join("config.yml").as_str(),
                "--model",
                "z-ai/glm-5.2",
                "run-it",
            ]
        );
    }

    #[test]
    fn generated_config_yml_carries_exact_tools_approval_deny_map() {
        // SPEC §1.1.29 / DL-61 default-deny: the generated config.yml must carry
        // the EXACT tools.approval deny record — pre-G12a-2 omp emitted only
        // .mcp.json (no config.yml at all), so this is the previously-FALSE
        // shape. Assert the full byte content + the --config wiring + that MCP /
        // read tier stay untouched.
        let (_tmp, run) = seeded();
        let prep = OmpAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        // The config.yml is a distinct seed file, run-tree-rooted in omp-profile.
        let cfg = prep
            .seed_files
            .iter()
            .find(|f| f.path == run.omp_profile().join("config.yml"))
            .expect("config.yml seed present");
        assert_eq!(
            cfg.contents,
            "tools:\n  approval:\n    \"bash\": deny\n    \"edit\": deny\n    \"write\": deny\n    \
             \"ast_edit\": deny\n    \"memory_edit\": deny\n    \"eval\": deny\n    \
             \"browser\": deny\n    \"task\": deny\n    \"generate_image\": deny\n    \
             \"github\": deny\n    \"debug\": deny\n    \"checkpoint\": deny\n"
        );
        // Read tier + MCP are DELIBERATELY untouched (gated MCP is the point).
        // QUOTED, matching what the renderer emits: an unquoted needle here can
        // never match, so it would pass while denying the whole read tier.
        for keep in [
            "\"read\": deny",
            "\"grep\": deny",
            "\"glob\": deny",
            "\"lsp\": deny",
            "mcp__",
        ] {
            assert!(
                !cfg.contents.contains(keep),
                "deny map must not touch the read tier / MCP: leaked {keep}"
            );
        }
        // argv wires the overlay via the documented --config flag.
        let argv = &prep.request.argv;
        let cfg_flag = argv.iter().position(|a| a == "--config").expect("--config");
        assert_eq!(
            argv[cfg_flag + 1].as_str(),
            run.omp_profile().join("config.yml").as_str()
        );
    }

    #[test]
    fn config_yml_snapshot() {
        let (_tmp, run) = seeded();
        let prep = OmpAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        let cfg = prep
            .seed_files
            .iter()
            .find(|f| f.path == run.omp_profile().join("config.yml"))
            .unwrap();
        insta::assert_snapshot!("omp_deny_config", cfg.contents);
    }

    #[test]
    fn env_isolates_profile_and_redirects_session_dir() {
        let (_tmp, run) = seeded();
        let prep = OmpAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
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
        let prep = OmpAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        // Two seed files now: the clean .mcp.json + the default-deny config.yml.
        assert_eq!(prep.seed_files.len(), 2);
        let f = prep
            .seed_files
            .iter()
            .find(|f| f.path == run.workspace().join(".mcp.json"))
            .expect(".mcp.json seed present");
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
            OmpAdapter.prepare(&p, &run, "x", &deny_set()).unwrap_err(),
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
        let prep = OmpAdapter.prepare(&p, &run, "x", &deny_set()).unwrap();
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
            OmpAdapter.prepare(&p, &run, "x", &deny_set()).unwrap_err(),
            AdapterError::OmpUnseeded
        );
    }

    #[test]
    fn null_mcp_seed_hard_fails() {
        let (_tmp, run) = seeded();
        let mut p = profile();
        p.config_seed.mcp_seed = serde_json::Value::Null;
        assert_eq!(
            OmpAdapter.prepare(&p, &run, "x", &deny_set()).unwrap_err(),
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
            OmpAdapter.prepare(&p, &run, "x", &deny_set()).unwrap_err(),
            AdapterError::MissingApiKeyValue {
                env_var: "OPENROUTER_API_KEY".to_string()
            }
        );
    }

    #[test]
    fn api_key_spawn_carries_no_sensitive_copies() {
        let (_tmp, run) = seeded();
        let prep = OmpAdapter
            .prepare(&profile(), &run, "x", &deny_set())
            .unwrap();
        assert!(prep.sensitive_copies.is_empty());
    }
}
