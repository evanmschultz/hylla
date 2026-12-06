//! `hylla lsp {list,add,remove}`: the operator door onto the BYO language-server
//! registry ([`SettingsDb::lsp_declare`]/`lsp_declarations`/`lsp_remove`).
//!
//! Without this surface the registry has no writer, so the MCP `lsp-unavailable`
//! gate that reads it refuses every CONTENT-LANDING code-language leg —
//! `edit_region` and the `create_file`/`move_file` DESTINATION. Removal legs
//! (`delete_file`, a `move_file` SOURCE) vacate a path instead of landing bytes,
//! make no structural claim, and are NOT gated.
//!
//! HARDCODES NOTHING: `--command`, `--arg` and `--root-marker` are all REQUIRED
//! flags. `--arg`/`--root-marker` accept a bare occurrence for an explicit empty
//! declaration, so "no args" / "no markers" is something the user SAYS, never
//! something Hylla assumes. Markers are therefore always stored as `Some`, never
//! the NULL that would hand the gate its own anchor fallback.

use anyhow::Context;
use hylla_settings::{
    LspCandidate, LspDeclaration, LspDeclareOutcome, LspMissingExecutablePattern, LspQueryBounds,
    LspReadyFailure, LspReadySignal, LspWorkspace, SettingsDb,
};
use serde::Serialize;

use crate::cmd::common;

/// The `lsp` subcommand tree.
#[derive(Debug, clap::Args)]
pub struct LspArgs {
    /// Which registry action to run.
    #[command(subcommand)]
    pub action: LspAction,
}

/// `hylla lsp` actions — thin projections of the L1 registry API.
// One is parsed per process and moved once, so the size of `Add` costs
// nothing a box would save.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, clap::Subcommand)]
pub enum LspAction {
    /// Lists every registration (drained; `--limit` reports truncation).
    List {
        /// Cap the rows returned; omit to drain the table.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Registers (upsert) the launch declaration for a language. Refused, with
    /// nothing written, over a language that has fallback servers.
    Add {
        /// Language key, canonicalized to lowercase by the registry.
        language: String,
        /// Server executable, verbatim (resolved on `PATH` at launch).
        #[arg(long)]
        command: String,
        /// One launch argument; repeat for more. Bare `--arg` declares none.
        /// A hyphen-leading argument attaches its value (`--arg=--stdio`), so a
        /// bare occurrence can never silently swallow the next flag.
        #[arg(long = "arg", required = true, num_args = 0..=1)]
        args: Vec<String>,
        /// One workspace-root sentinel filename; repeat for more. Bare
        /// `--root-marker` declares none.
        #[arg(long = "root-marker", required = true, num_args = 0..=1)]
        root_markers: Vec<String>,
        /// The command that installs this server, shown when it is missing.
        /// Omit to declare none.
        #[arg(long = "install-hint")]
        install_hint: Option<String>,
        /// The server's `initializationOptions`, as one JSON value handed over
        /// VERBATIM. Invalid JSON is refused; omitting the flag omits the
        /// member. A TypeScript server's type acquisition — which runs a
        /// package manager and reaches the network — is switched off here.
        #[arg(long = "initialization-options")]
        initialization_options: Option<String>,
        /// Whether `initialize` carries this process's id. Omit to send it, as
        /// every release so far has; a server in another pid namespace needs
        /// `--send-process-id false` or it exits at once.
        #[arg(long = "send-process-id")]
        send_process_id: Option<bool>,
        /// The server's `capabilities.experimental`, as one JSON value handed
        /// over VERBATIM. A server sends status notifications only when asked
        /// here. Omit to send none.
        #[arg(long = "experimental-capabilities")]
        experimental_capabilities: Option<String>,
        /// One status notification that means "done loading", as JSON
        /// `{"method": …, "when": …, "mode"?: "latest" | "once"}`; repeat for
        /// more. Readiness is not probed, and no answer is taken, while one
        /// does not hold. `latest` (the default) holds while the latest
        /// notification of the method matches `when`, for a server re-sending
        /// its state; `once` holds from the first match on, for a server that
        /// says it once and then sends other messages on the same method.
        #[arg(long = "ready-signal")]
        ready_signals: Vec<String>,
        /// One status notification that means "failed", as JSON
        /// `{"method": …, "when": …, "message_pointer": "/…"}`; repeat for
        /// more. Readiness fails at once while the latest one matches.
        #[arg(long = "ready-failure")]
        ready_failures: Vec<String>,
        /// Run the server with a home directory of its own, created empty for
        /// each session and removed with it, so a per-user cache on this
        /// machine cannot change what it answers. Omit to inherit Hylla's.
        #[arg(long = "private-home")]
        private_home: bool,
        /// What the server's workspace copy needs and how it is told its
        /// projects, as JSON `{"linked_dirs": ["node_modules"], "projects":
        /// {"locate": [<argv>], "option": "/<pointer>"}, "build_dir":
        /// "/<pointer>", "restart_on": ["Cargo.toml"]}`; every member
        /// optional. `build_dir` is where a build kept between ingests is
        /// written into the options; `restart_on` names the files whose change
        /// restarts a server kept warm. Omit to declare none.
        #[arg(long = "workspace")]
        workspace: Option<String>,
        /// This server's own limits on a code-navigation query and on loading
        /// its project, as JSON `{"call_timeout_ms": <ms>, "query_deadline_ms":
        /// <ms>, "ready_deadline_ms"?: <ms>, "why"?: "…"}`, in place of the
        /// session-wide `lsp.session_bounds` ones. Omit to keep those.
        #[arg(long = "query-bounds")]
        query_bounds: Option<String>,
        /// Missing-tool delimiters as JSON {"prefix": "…", "suffix": "…"}.
        /// Repeat for more; omit to disable this classification.
        #[arg(long = "missing-executable-pattern")]
        missing_executable_patterns: Vec<String>,
    },
    /// Removes the registration for a language.
    Remove {
        /// Language key (matched case-insensitively).
        language: String,
    },
    /// Replaces a language's registration with the one Hylla ships, bringing
    /// it back if it was removed.
    Reset {
        /// Language key (matched case-insensitively).
        language: String,
    },
}

/// One listed registration, flattened for `--json` ([`LspDeclaration`] carries
/// no `serde` derive).
#[derive(Debug, Serialize, PartialEq)]
pub struct LspEntry {
    /// Canonical lowercase language key.
    pub language: String,
    /// Declared executable.
    pub command: String,
    /// Declared launch arguments, in order.
    pub args: Vec<String>,
    /// Declared root markers; `null` only for a row this CLI did not write.
    pub root_markers: Option<Vec<String>>,
    /// Declared install command; `null` when none was declared.
    pub install_hint: Option<String>,
    /// Declared `initializationOptions`; `null` when the member is omitted.
    pub initialization_options: Option<serde_json::Value>,
    /// Whether `initialize` carries this process's id.
    pub send_process_id: bool,
    /// Declared `capabilities.experimental`; `null` when omitted.
    pub experimental_capabilities: Option<serde_json::Value>,
    /// Declared "done loading" status notifications.
    pub ready_signals: Vec<LspReadySignal>,
    /// Declared "failed" status notifications.
    pub ready_failures: Vec<LspReadyFailure>,
    /// Whether the server runs with a home directory of its own.
    pub private_home: bool,
    /// What the server's workspace copy needs and how it is told its
    /// projects; `null` when neither is declared.
    pub workspace: Option<LspWorkspace>,
    /// The server's own query limits; `null` when it keeps the session-wide
    /// ones.
    pub query_bounds: Option<LspQueryBounds>,
    /// Declared missing-tool delimiters; empty disables classification.
    pub missing_executable_patterns: Vec<LspMissingExecutablePattern>,
    /// The servers tried in order when the primary does not start, each with
    /// its own members; empty when none is declared.
    pub fallbacks: Vec<LspCandidate>,
}

/// `hylla lsp`'s typed result, tagged by `action` so `--json` self-describes.
#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum LspReport {
    /// `lsp list` — the registrations plus whether `--limit` cut the drain.
    List {
        /// Listed rows, language-ordered.
        entries: Vec<LspEntry>,
        /// True iff an explicit `--limit` truncated.
        truncated: bool,
    },
    /// `lsp add` — the registration actually persisted.
    Registered(Box<LspEntry>),
    /// `lsp remove` — the language targeted and whether a row existed.
    Removed {
        /// Language key as given.
        language: String,
        /// True iff a registration was removed.
        removed: bool,
    },
    /// `lsp reset` — the shipped registration now stored.
    Reset(Box<LspEntry>),
}

/// Runs an `lsp` action against the `settings.db` under `env`'s data root.
pub async fn run(env: &common::HostEnv, args: LspArgs) -> anyhow::Result<LspReport> {
    let dirs = common::root_dirs(env)?;
    let settings = &dirs.settings_db;
    // First run on a fresh data root: create the parent so SQLite cannot surface
    // a contextless "connect 14". The in-memory sentinel has no parent.
    if settings.provenance != hylla_config::PathProvenance::Memory
        && let Some(parent) = settings.path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create settings.db parent directory {parent}"))?;
    }
    let db = common::open_settings_at(&common::build_cascade(env)?, &settings.path).await?;
    // A listing on a fresh data dir must show what ingest will use.
    let seeded = db
        .seed_default_ingest_declarations()
        .await
        .context("seed the shipped unit rules and language servers")?;
    for id in &seeded.edited_kept {
        tracing::warn!("{}", hylla_settings::kept_edit_warning(id));
    }
    dispatch(&db, args.action).await
}

/// Dispatches a parsed action against an already-open store (the testable core).
async fn dispatch(db: &SettingsDb, action: LspAction) -> anyhow::Result<LspReport> {
    match action {
        LspAction::List { limit } => {
            let listing = db
                .lsp_declarations(limit)
                .await
                .context("lsp_declarations")?;
            Ok(LspReport::List {
                entries: listing.items.iter().map(to_entry).collect(),
                truncated: listing.truncated,
            })
        }
        LspAction::Add {
            language,
            command,
            args,
            root_markers,
            install_hint,
            initialization_options,
            send_process_id,
            experimental_capabilities,
            ready_signals,
            ready_failures,
            private_home,
            workspace,
            query_bounds,
            missing_executable_patterns,
        } => {
            let missing_executable_patterns = missing_executable_patterns
                .iter()
                .map(|raw| {
                    serde_json::from_str(raw)
                        .with_context(|| format!("--missing-executable-pattern {raw}: expected {{\"prefix\", \"suffix\"}}"))
                })
                .collect::<anyhow::Result<Vec<LspMissingExecutablePattern>>>()?;
            // Parsed before any write, so a typo in a blob refuses the whole
            // registration instead of persisting half of it.
            let query_bounds: Option<LspQueryBounds> = query_bounds
                .map(|raw| serde_json::from_str(&raw))
                .transpose()
                .context(
                    "--query-bounds: expected {\"call_timeout_ms\": <ms>, \"query_deadline_ms\": \
                     <ms>, \"ready_deadline_ms\"?: <ms>, \"why\"?: <text>}",
                )?;
            let workspace: Option<LspWorkspace> = workspace
                .map(|raw| serde_json::from_str(&raw))
                .transpose()
                .context(
                    "--workspace: expected {\"linked_dirs\"?: [<name>], \"projects\"?: \
                     {\"locate\": [<argv>], \"option\": \"/<pointer>\"}, \"build_dir\"?: \
                     \"/<pointer>\", \"restart_on\"?: [<file name>]}",
                )?;
            let initialization_options = initialization_options
                .map(|raw| serde_json::from_str(&raw))
                .transpose()
                .context("--initialization-options is not valid JSON")?;
            let experimental_capabilities = experimental_capabilities
                .map(|raw| serde_json::from_str(&raw))
                .transpose()
                .context("--experimental-capabilities is not valid JSON")?;
            let ready_signals = ready_signals
                .iter()
                .map(|raw| {
                    serde_json::from_str(raw).with_context(|| {
                        format!(
                            "--ready-signal {raw}: expected {{\"method\", \"when\", \
                             \"mode\"?: \"latest\" | \"once\"}}"
                        )
                    })
                })
                .collect::<anyhow::Result<Vec<LspReadySignal>>>()?;
            let ready_failures = ready_failures
                .iter()
                .map(|raw| {
                    serde_json::from_str(raw).with_context(|| {
                        format!(
                            "--ready-failure {raw}: expected {{\"method\", \"when\", \
                             \"message_pointer\"?}}"
                        )
                    })
                })
                .collect::<anyhow::Result<Vec<LspReadyFailure>>>()?;
            let decl = LspDeclaration::new(
                &language,
                vec![LspCandidate {
                    install_hint,
                    initialization_options,
                    send_process_id: send_process_id.unwrap_or(true),
                    experimental_capabilities,
                    ready_signals,
                    ready_failures,
                    private_home,
                    workspace,
                    query_bounds,
                    missing_executable_patterns,
                    ..LspCandidate::new(command, args)
                }],
                Some(root_markers),
            )?;
            let language = decl.language();
            if let LspDeclareOutcome::WouldDropFallbacks { fallbacks } = db
                .lsp_declare_refusing_fallback_loss(&decl)
                .await
                .with_context(|| format!("lsp_declare {language}"))?
            {
                anyhow::bail!(
                    "lsp add {language} declares one server, and {language} also has the \
                     fallback servers {}; adding would drop them, so nothing was written. To \
                     replace them all with this one server, run `hylla lsp remove {language}` \
                     first",
                    fallbacks.join(", ")
                );
            }
            Ok(LspReport::Registered(Box::new(to_entry(
                &db.lsp_declaration(decl.language())
                    .await
                    .with_context(|| format!("lsp_declaration {}", decl.language()))?,
            ))))
        }
        LspAction::Remove { language } => {
            let removed = db
                .lsp_remove(&language)
                .await
                .with_context(|| format!("lsp_remove {language}"))?;
            Ok(LspReport::Removed { language, removed })
        }
        LspAction::Reset { language } => {
            db.lsp_reset_to_shipped(&language)
                .await
                .map_err(|e| common::reset_refusal(e, &language))?;
            Ok(LspReport::Reset(Box::new(to_entry(
                &db.lsp_declaration(&language)
                    .await
                    .with_context(|| format!("lsp_declaration {language}"))?,
            ))))
        }
    }
}

/// Flattens a declaration into the serializable [`LspEntry`]: the primary
/// candidate's members at the top, each fallback whole after it.
fn to_entry(decl: &LspDeclaration) -> LspEntry {
    let [primary, fallbacks @ ..] = decl.candidates() else {
        unreachable!("LspDeclaration::new refuses an empty candidate list");
    };
    LspEntry {
        language: decl.language().to_owned(),
        command: primary.command.clone(),
        args: primary.args.clone(),
        root_markers: decl.root_markers().map(<[String]>::to_vec),
        install_hint: primary.install_hint.clone(),
        initialization_options: primary.initialization_options.clone(),
        send_process_id: primary.send_process_id,
        experimental_capabilities: primary.experimental_capabilities.clone(),
        ready_signals: primary.ready_signals.clone(),
        ready_failures: primary.ready_failures.clone(),
        private_home: primary.private_home,
        workspace: primary.workspace.clone(),
        query_bounds: primary.query_bounds.clone(),
        missing_executable_patterns: primary.missing_executable_patterns.clone(),
        fallbacks: fallbacks.to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use hylla_settings::{LspReadyMode, SettingsError};

    use super::*;
    use crate::cmd::{Cli, Commands};
    use clap::Parser;

    #[tokio::test]
    async fn missing_tool_pattern_flag_round_trips_through_registration_and_list() {
        let parsed = Cli::try_parse_from([
            "hylla",
            "lsp",
            "add",
            "custom",
            "--command",
            "custom-server",
            "--arg",
            "--root-marker",
            "--missing-executable-pattern",
            r#"{"prefix":"needed [","suffix":"] missing"}"#,
        ])
        .expect("parse");
        let Commands::Lsp(LspArgs { action }) = parsed.command else {
            panic!("expected lsp");
        };
        let db = SettingsDb::open_in_memory().await.expect("open");
        dispatch(&db, action).await.expect("register");
        let LspReport::List { entries, .. } = dispatch(&db, LspAction::List { limit: None })
            .await
            .expect("list")
        else {
            panic!("expected list");
        };
        assert_eq!(
            entries[0].missing_executable_patterns,
            [LspMissingExecutablePattern {
                prefix: "needed [".into(),
                suffix: "] missing".into(),
            }]
        );
    }

    /// Round trip through a REAL `SettingsDb`: add persists the exact
    /// declaration, list surfaces it, remove reports removal then a miss.
    #[tokio::test]
    async fn add_list_remove_round_trip() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let added = dispatch(
            &db,
            LspAction::Add {
                language: "Rust".into(),
                command: "rust-analyzer".into(),
                args: vec!["--stdio".into()],
                root_markers: vec!["Cargo.toml".into()],
                install_hint: Some("rustup component add rust-analyzer".into()),
                initialization_options: None,
                send_process_id: None,
                experimental_capabilities: None,
                ready_signals: vec![],
                ready_failures: vec![],
                private_home: false,
                workspace: None,
                query_bounds: None,
                missing_executable_patterns: Vec::new(),
            },
        )
        .await
        .expect("add");
        match added {
            LspReport::Registered(e) => {
                assert_eq!(e.language, "rust", "PK canonicalized by the registry");
                assert_eq!(e.command, "rust-analyzer");
                assert_eq!(e.args, vec!["--stdio".to_string()]);
                assert_eq!(e.root_markers, Some(vec!["Cargo.toml".to_string()]));
                assert_eq!(
                    e.install_hint.as_deref(),
                    Some("rustup component add rust-analyzer")
                );
            }
            other => panic!("expected Registered, got {other:?}"),
        }

        match dispatch(&db, LspAction::List { limit: None })
            .await
            .expect("list")
        {
            LspReport::List { entries, truncated } => {
                assert!(!truncated);
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].language, "rust");
            }
            other => panic!("expected List, got {other:?}"),
        }

        assert!(matches!(
            dispatch(
                &db,
                LspAction::Remove {
                    language: "rust".into()
                }
            )
            .await
            .expect("remove"),
            LspReport::Removed { removed: true, .. }
        ));
        assert!(matches!(
            dispatch(
                &db,
                LspAction::Remove {
                    language: "rust".into()
                }
            )
            .await
            .expect("remove2"),
            LspReport::Removed { removed: false, .. }
        ));
    }

    /// A seeded language with fallbacks lists each of them after its primary,
    /// with the members a user needs to install and judge it.
    #[tokio::test]
    async fn list_shows_each_fallback_candidate() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_ingest_declarations().await.expect("seed");
        let stored = db.lsp_declaration("python").await.expect("python");
        let [_, fallbacks @ ..] = stored.candidates() else {
            panic!("python declares no candidate");
        };
        assert!(
            !fallbacks.is_empty(),
            "python ships no fallback: {stored:?}"
        );
        let LspReport::List { entries, .. } = dispatch(&db, LspAction::List { limit: None })
            .await
            .expect("list")
        else {
            panic!("expected List");
        };
        let python = entries
            .iter()
            .find(|e| e.language == "python")
            .expect("python listed");
        let listed = serde_json::to_value(python).expect("json");
        assert_eq!(
            listed["fallbacks"],
            serde_json::to_value(fallbacks).expect("json"),
            "{listed}"
        );
        assert_eq!(listed["fallbacks"][0]["command"], "pyright-langserver");
        assert!(
            listed["fallbacks"][0]["install_hint"].is_string(),
            "{listed}"
        );
    }

    /// `lsp add` declares one server. Over a language whose stored row holds
    /// fallbacks it refuses, names them, and leaves the row as it was.
    #[tokio::test]
    async fn add_refuses_to_drop_a_languages_fallbacks() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_ingest_declarations().await.expect("seed");
        let before = db.lsp_declaration("python").await.expect("python");
        assert!(before.candidates().len() > 1, "{before:?}");
        let err = dispatch(
            &db,
            LspAction::Add {
                language: "python".into(),
                command: "x".into(),
                args: vec![],
                root_markers: vec![],
                install_hint: None,
                initialization_options: None,
                send_process_id: None,
                experimental_capabilities: None,
                ready_signals: vec![],
                ready_failures: vec![],
                private_home: false,
                workspace: None,
                query_bounds: None,
                missing_executable_patterns: Vec::new(),
            },
        )
        .await
        .expect_err("an add that drops fallbacks is refused");
        let said = format!("{err:#}");
        assert!(
            said.contains("pyright-langserver") && said.contains("hylla lsp remove python"),
            "{said}"
        );
        assert_eq!(db.lsp_declaration("python").await.expect("python"), before);
    }

    /// The developer's own state: a hand-added rust row the seed keeps as an edit. `lsp reset`
    /// is the way back to the shipped row and its ready signals, including after a removal,
    /// which on its own stays removed.
    #[tokio::test]
    async fn reset_restores_the_shipped_row_over_an_edit_and_after_a_removal() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_ingest_declarations().await.expect("seed");
        let shipped = db.lsp_declaration("rust").await.expect("shipped");
        let add = Cli::parse_from([
            "hylla",
            "lsp",
            "add",
            "rust",
            "--command",
            "rust-analyzer",
            "--arg",
            "--root-marker",
            "Cargo.toml",
            "--root-marker",
            "Cargo.lock",
        ]);
        let Commands::Lsp(LspArgs { action }) = add.command else {
            panic!("expected lsp");
        };
        dispatch(&db, action).await.expect("add");
        let kept = db
            .seed_default_ingest_declarations()
            .await
            .expect("re-seed");
        assert_eq!(kept.edited_kept, ["lsp_servers/rust"]);

        let reset = |language: &str| LspAction::Reset {
            language: language.into(),
        };
        let LspReport::Reset(entry) = dispatch(&db, reset("Rust")).await.expect("reset") else {
            panic!("expected Reset");
        };
        assert!(!entry.ready_signals.is_empty(), "{entry:?}");
        assert_eq!(db.lsp_declaration("rust").await.expect("rust"), shipped);
        let kept = db
            .seed_default_ingest_declarations()
            .await
            .expect("re-seed");
        assert!(kept.edited_kept.is_empty(), "{kept:?}");

        dispatch(
            &db,
            LspAction::Remove {
                language: "rust".into(),
            },
        )
        .await
        .expect("remove");
        db.seed_default_ingest_declarations()
            .await
            .expect("re-seed");
        assert!(
            db.lsp_get("rust").await.is_err(),
            "a removal survives a seed"
        );
        dispatch(&db, reset("rust")).await.expect("reset");
        assert_eq!(db.lsp_declaration("rust").await.expect("rust"), shipped);

        let err = dispatch(&db, reset("zig"))
            .await
            .expect_err("nothing shipped for zig");
        assert!(
            matches!(
                err.downcast_ref::<SettingsError>(),
                Some(SettingsError::NotShipped { id }) if id == "lsp_servers/zig"
            ),
            "{err:?}"
        );
    }

    /// The handshake members are declarable through the operator door and read
    /// back verbatim — the blob is the server's, so it round-trips unshaped.
    #[tokio::test]
    async fn handshake_members_round_trip_through_the_operator_door() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let declared = serde_json::json!({"disableAutomaticTypingAcquisition": true});
        let added = dispatch(
            &db,
            LspAction::Add {
                language: "typescript".into(),
                command: "typescript-language-server".into(),
                args: vec!["--stdio".into()],
                root_markers: vec![],
                install_hint: None,
                initialization_options: Some(declared.to_string()),
                send_process_id: Some(false),
                experimental_capabilities: None,
                ready_signals: vec![],
                ready_failures: vec![],
                private_home: true,
                workspace: None,
                query_bounds: None,
                missing_executable_patterns: Vec::new(),
            },
        )
        .await
        .expect("add");
        match added {
            LspReport::Registered(e) => {
                assert_eq!(e.initialization_options, Some(declared.clone()));
                assert!(!e.send_process_id);
                assert!(e.private_home);
            }
            other => panic!("expected Registered, got {other:?}"),
        }
        // The store, not just the report the write returned.
        let primary = db.lsp_declaration("typescript").await.expect("decl");
        let primary = &primary.candidates()[0];
        assert_eq!(primary.initialization_options, Some(declared));
        assert!(!primary.send_process_id);
        assert!(primary.private_home);
    }

    /// `--private-home` is the flag that declares it; omitted, the server
    /// inherits Hylla's home as every server did before it existed.
    #[test]
    fn private_home_is_declared_by_its_flag_and_absent_without_it() {
        let parse = |extra: &[&str]| {
            let mut argv = vec![
                "hylla",
                "lsp",
                "add",
                "typescript",
                "--command",
                "tsc",
                "--arg=--lsp",
                "--root-marker",
            ];
            argv.extend_from_slice(extra);
            match Cli::parse_from(argv).command {
                Commands::Lsp(LspArgs {
                    action: LspAction::Add { private_home, .. },
                }) => private_home,
                other => panic!("expected lsp add, got {other:?}"),
            }
        };
        assert!(parse(&["--private-home"]));
        assert!(!parse(&[]));
    }

    /// Status notifications are declarable for any server through the real
    /// command tree and land in the store; a malformed one refuses the whole
    /// registration before any write.
    #[tokio::test]
    async fn status_notifications_are_declared_through_the_operator_door() {
        let parse = |extra: &[&str]| {
            let mut argv = vec![
                "hylla",
                "lsp",
                "add",
                "zig",
                "--command",
                "zls",
                "--arg",
                "--root-marker",
                "--experimental-capabilities",
                r#"{"statusNotification":true}"#,
                "--ready-signal",
                r#"{"method":"zls/status","when":{"state":"idle"}}"#,
                "--ready-signal",
                r#"{"method":"window/showMessage","when":{"message":"loaded"},"mode":"once"}"#,
            ];
            argv.extend_from_slice(extra);
            match Cli::parse_from(argv).command {
                Commands::Lsp(LspArgs { action }) => action,
                other => panic!("expected Lsp, got {other:?}"),
            }
        };
        let db = SettingsDb::open_in_memory().await.expect("open");
        dispatch(
            &db,
            parse(&[
                "--ready-failure",
                r#"{"method":"zls/status","when":{"state":"dead"},"message_pointer":"/why"}"#,
            ]),
        )
        .await
        .expect("add");
        let decl = db.lsp_declaration("zig").await.expect("stored");
        let primary = &decl.candidates()[0];
        assert_eq!(
            primary.experimental_capabilities,
            Some(serde_json::json!({"statusNotification": true}))
        );
        assert_eq!(
            primary.ready_signals,
            [
                LspReadySignal {
                    method: "zls/status".into(),
                    when: serde_json::json!({"state": "idle"}),
                    mode: LspReadyMode::Latest,
                },
                LspReadySignal {
                    method: "window/showMessage".into(),
                    when: serde_json::json!({"message": "loaded"}),
                    mode: LspReadyMode::Once,
                },
            ]
        );
        let listed = serde_json::to_value(to_entry(&decl)).expect("json");
        assert_eq!(listed["ready_signals"][1]["mode"], "once");
        assert_eq!(
            primary.ready_failures,
            [LspReadyFailure {
                method: "zls/status".into(),
                when: serde_json::json!({"state": "dead"}),
                message_pointer: Some("/why".into()),
            }]
        );

        let fresh = SettingsDb::open_in_memory().await.expect("open");
        let err = dispatch(&fresh, parse(&["--ready-failure", r#"{"method":"x"}"#]))
            .await
            .expect_err("a failure rule with no `when` refuses");
        assert!(err.to_string().contains("--ready-failure"), "{err:?}");
        assert!(matches!(
            fresh.lsp_get("zig").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));

        let err = dispatch(
            &fresh,
            parse(&[
                "--ready-signal",
                r#"{"method":"x","when":{},"mode":"always"}"#,
            ]),
        )
        .await
        .expect_err("an unknown mode refuses");
        let told = format!("{err:#}");
        for needle in ["--ready-signal", "always", "latest", "once"] {
            assert!(told.contains(needle), "missing {needle:?} in {told}");
        }
        assert!(matches!(
            fresh.lsp_get("zig").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// A malformed blob is refused BEFORE the write, so the registry never
    /// holds something no server could be handed.
    #[tokio::test]
    async fn malformed_initialization_options_refuse_the_registration() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let err = dispatch(
            &db,
            LspAction::Add {
                language: "go".into(),
                command: "gopls".into(),
                args: vec![],
                root_markers: vec![],
                install_hint: None,
                initialization_options: Some("{not json".into()),
                send_process_id: None,
                experimental_capabilities: None,
                ready_signals: vec![],
                ready_failures: vec![],
                private_home: false,
                workspace: None,
                query_bounds: None,
                missing_executable_patterns: Vec::new(),
            },
        )
        .await
        .expect_err("malformed blob refuses");
        assert!(
            err.to_string().contains("--initialization-options"),
            "{err:?}"
        );
        assert!(matches!(
            db.lsp_get("go").await,
            Err(SettingsError::LspNotRegistered { .. })
        ));
    }

    /// The MCP gate's fail-closed miss is unchanged by this surface: an
    /// unregistered language is the typed `LspNotRegistered`, never a default.
    #[tokio::test]
    async fn unregistered_language_still_fails_closed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        dispatch(
            &db,
            LspAction::Add {
                language: "rust".into(),
                command: "rust-analyzer".into(),
                args: vec![],
                root_markers: vec![],
                install_hint: None,
                initialization_options: None,
                send_process_id: None,
                experimental_capabilities: None,
                ready_signals: vec![],
                ready_failures: vec![],
                private_home: false,
                workspace: None,
                query_bounds: None,
                missing_executable_patterns: Vec::new(),
            },
        )
        .await
        .expect("add");
        assert!(matches!(
            db.lsp_get("python").await,
            Err(SettingsError::LspNotRegistered { language }) if language == "python"
        ));
    }

    /// An empty `--arg`/`--root-marker` declaration is the USER's, and markers
    /// persist as `Some([])` — never the NULL that means "gate picks an anchor".
    #[tokio::test]
    async fn empty_declarations_persist_as_explicit_empty_not_null() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        dispatch(
            &db,
            LspAction::Add {
                language: "go".into(),
                command: "gopls".into(),
                args: vec![],
                root_markers: vec![],
                install_hint: None,
                initialization_options: None,
                send_process_id: None,
                experimental_capabilities: None,
                ready_signals: vec![],
                ready_failures: vec![],
                private_home: false,
                workspace: None,
                query_bounds: None,
                missing_executable_patterns: Vec::new(),
            },
        )
        .await
        .expect("add");
        let got = db.lsp_get("go").await.expect("get");
        assert!(got.args.is_empty());
        assert_eq!(got.root_markers, Some(vec![]));
    }

    /// A declared workspace persists exactly and lists back; one that is not
    /// that shape, or links a path rather than a name, refuses with nothing
    /// written.
    #[tokio::test]
    async fn a_declared_workspace_round_trips_and_a_bad_one_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let add = |workspace: &str| LspAction::Add {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            root_markers: vec!["Cargo.toml".into()],
            install_hint: None,
            initialization_options: None,
            send_process_id: None,
            experimental_capabilities: None,
            ready_signals: vec![],
            ready_failures: vec![],
            private_home: false,
            workspace: Some(workspace.to_owned()),
            query_bounds: None,
            missing_executable_patterns: Vec::new(),
        };
        let declared = r#"{"linked_dirs":["node_modules"],"projects":{"locate":["cargo","locate-project","--workspace","--message-format","plain"],"option":"/linkedProjects"}}"#;
        let LspReport::Registered(entry) = dispatch(&db, add(declared)).await.expect("add") else {
            panic!("expected Registered");
        };
        let workspace = entry.workspace.expect("listed back");
        assert_eq!(workspace.linked_dirs, ["node_modules"]);
        assert_eq!(
            workspace.projects.expect("projects").option,
            "/linkedProjects"
        );
        for bad in [
            r#"{"projects":{"locate":[],"option":"/linkedProjects"}}"#,
            r#"{"linked_dirs":["../node_modules"]}"#,
            r#"{"unknown":1}"#,
        ] {
            dispatch(&db, add(bad)).await.expect_err(bad);
        }
        let stored = db.lsp_declaration("rust").await.expect("still declared");
        assert_eq!(
            stored.candidates()[0]
                .workspace
                .as_ref()
                .map(|w| &w.linked_dirs),
            Some(&vec!["node_modules".to_owned()]),
            "a refused declaration replaced the stored one"
        );
    }

    /// Declared query limits persist exactly and list back; a blob that is
    /// not that shape, or a zero limit, refuses with nothing written, so the
    /// server keeps the limits it had.
    #[tokio::test]
    async fn declared_query_bounds_round_trip_and_a_bad_or_zero_one_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let add = |bounds: &str| LspAction::Add {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            root_markers: vec!["Cargo.toml".into()],
            install_hint: None,
            initialization_options: None,
            send_process_id: None,
            experimental_capabilities: None,
            ready_signals: vec![],
            ready_failures: vec![],
            private_home: false,
            workspace: None,
            query_bounds: Some(bounds.to_owned()),
            missing_executable_patterns: Vec::new(),
        };
        let declared =
            r#"{"call_timeout_ms":600000,"query_deadline_ms":700000,"why":"slow macro"}"#;
        let LspReport::Registered(entry) = dispatch(&db, add(declared)).await.expect("add") else {
            panic!("expected Registered");
        };
        let kept = LspQueryBounds {
            call_timeout_ms: 600_000,
            query_deadline_ms: 700_000,
            ready_deadline_ms: None,
            why: Some("slow macro".into()),
        };
        assert_eq!(entry.query_bounds, Some(kept.clone()));
        for bad in [
            r#"{"call_timeout_ms":600000}"#,
            r#"{"call_timeout_ms":"10m","query_deadline_ms":600000}"#,
            r#"{"call_timeout_ms":600000,"query_deadline_ms":600000,"unknown":1}"#,
            "not json",
        ] {
            let refused = dispatch(&db, add(bad)).await.expect_err(bad);
            assert!(
                format!("{refused:#}").contains("--query-bounds"),
                "{bad}: {refused:#}"
            );
        }
        for zero in [
            r#"{"call_timeout_ms":0,"query_deadline_ms":600000}"#,
            r#"{"call_timeout_ms":600000,"query_deadline_ms":0}"#,
        ] {
            let refused = dispatch(&db, add(zero)).await.expect_err(zero);
            assert!(
                format!("{refused:#}").contains("= 0"),
                "{zero}: {refused:#}"
            );
        }
        let stored = db.lsp_declaration("rust").await.expect("still declared");
        assert_eq!(
            stored.candidates()[0].query_bounds,
            Some(kept),
            "a refused declaration replaced the stored one"
        );
    }

    /// Through the REAL command tree: `--query-bounds` reaches the action as
    /// written, and leaving it out declares none.
    #[test]
    fn parses_add_with_and_without_query_bounds() {
        let blob = r#"{"call_timeout_ms":600000,"query_deadline_ms":600000}"#;
        let bounds_of = |extra: &[&str]| {
            let mut argv = vec![
                "hylla",
                "lsp",
                "add",
                "rust",
                "--command",
                "rust-analyzer",
                "--arg",
                "--root-marker",
                "Cargo.toml",
            ];
            argv.extend_from_slice(extra);
            match Cli::parse_from(argv).command {
                Commands::Lsp(LspArgs {
                    action: LspAction::Add { query_bounds, .. },
                }) => query_bounds,
                _ => panic!("expected lsp add"),
            }
        };
        assert_eq!(bounds_of(&["--query-bounds", blob]).as_deref(), Some(blob));
        assert_eq!(bounds_of(&[]), None);
    }

    /// Through the REAL command tree: hyphenated server args survive, and a
    /// bare `--arg`/`--root-marker` is accepted as the explicit empty form.
    #[test]
    fn parses_add_with_hyphenated_args_and_bare_empty_forms() {
        let cli = Cli::parse_from([
            "hylla",
            "lsp",
            "add",
            "rust",
            "--command",
            "rust-analyzer",
            "--arg=--stdio",
            "--root-marker",
            "Cargo.toml",
        ]);
        match cli.command {
            Commands::Lsp(LspArgs {
                action:
                    LspAction::Add {
                        language,
                        command,
                        args,
                        root_markers,
                        install_hint,
                        initialization_options,
                        send_process_id,
                        experimental_capabilities,
                        ready_signals,
                        ready_failures,
                        private_home,
                        workspace,
                        query_bounds,
                        missing_executable_patterns,
                    },
            }) => {
                assert!(!private_home);
                assert_eq!(workspace, None);
                assert_eq!(query_bounds, None);
                assert!(missing_executable_patterns.is_empty());
                assert_eq!(install_hint, None);
                assert_eq!(experimental_capabilities, None);
                assert!(ready_signals.is_empty() && ready_failures.is_empty());
                // Omitted, so the declaration says nothing and the previous
                // wire stands.
                assert_eq!(initialization_options, None);
                assert_eq!(send_process_id, None);
                assert_eq!(language, "rust");
                assert_eq!(command, "rust-analyzer");
                assert_eq!(args, vec!["--stdio".to_string()]);
                assert_eq!(root_markers, vec!["Cargo.toml".to_string()]);
            }
            other => panic!("expected Lsp/Add, got {other:?}"),
        }

        let bare = Cli::parse_from([
            "hylla",
            "lsp",
            "add",
            "go",
            "--command",
            "gopls",
            "--arg",
            "--root-marker",
        ]);
        match bare.command {
            Commands::Lsp(LspArgs {
                action:
                    LspAction::Add {
                        args, root_markers, ..
                    },
            }) => {
                assert!(args.is_empty());
                assert!(root_markers.is_empty());
            }
            other => panic!("expected Lsp/Add, got {other:?}"),
        }
    }

    /// Omitting `--arg` or `--root-marker` is a clap REFUSAL, not a silent
    /// empty default — the declaration must be stated.
    #[test]
    fn missing_arg_or_root_marker_declaration_is_rejected() {
        for argv in [
            vec![
                "hylla",
                "lsp",
                "add",
                "rust",
                "--command",
                "ra",
                "--root-marker",
            ],
            vec!["hylla", "lsp", "add", "rust", "--command", "ra", "--arg"],
        ] {
            let err = Cli::try_parse_from(argv).expect_err("must require the declaration");
            assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
        }
    }
}
