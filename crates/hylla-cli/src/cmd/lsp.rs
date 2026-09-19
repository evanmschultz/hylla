//! `hylla lsp {list,add,remove}`: the operator door onto the BYO language-server
//! registry ([`SettingsDb::lsp_set`]/`lsp_list`/`lsp_remove`).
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
use camino::Utf8Path;
use hylla_settings::{LspServer, SettingsDb};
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
#[derive(Debug, clap::Subcommand)]
pub enum LspAction {
    /// Lists every registration (drained; `--limit` reports truncation).
    List {
        /// Cap the rows returned; omit to drain the table.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Registers (upsert) the launch declaration for a language.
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
    },
    /// Removes the registration for a language.
    Remove {
        /// Language key (matched case-insensitively).
        language: String,
    },
}

/// One listed registration, flattened for `--json` ([`LspServer`] carries no
/// `serde` derive).
#[derive(Debug, Serialize, PartialEq, Eq)]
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
    Registered(LspEntry),
    /// `lsp remove` — the language targeted and whether a row existed.
    Removed {
        /// Language key as given.
        language: String,
        /// True iff a registration was removed.
        removed: bool,
    },
}

/// Runs an `lsp` action against the `settings.db` resolved from `config_path`.
pub async fn run(config_path: Option<&Utf8Path>, args: LspArgs) -> anyhow::Result<LspReport> {
    let dirs = common::resolve_dirs(config_path)?;
    let settings = &dirs.settings_db;
    // First run on a fresh data root: create the parent so libsql cannot surface
    // a contextless "connect 14". The in-memory sentinel has no parent.
    if settings.provenance != hylla_config::PathProvenance::Memory
        && let Some(parent) = settings.path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create settings.db parent directory {parent}"))?;
    }
    let db = SettingsDb::open(&settings.path)
        .await
        .with_context(|| format!("open settings.db at {}", settings.path))?;
    // A listing on a fresh data dir must show what ingest will use.
    db.seed_default_ingest_declarations()
        .await
        .context("seed the shipped unit rules and language servers")?;
    dispatch(&db, args.action).await
}

/// Dispatches a parsed action against an already-open store (the testable core).
async fn dispatch(db: &SettingsDb, action: LspAction) -> anyhow::Result<LspReport> {
    match action {
        LspAction::List { limit } => {
            let listing = db.lsp_list(limit).await.context("lsp_list")?;
            Ok(LspReport::List {
                entries: listing.items.into_iter().map(to_entry).collect(),
                truncated: listing.truncated,
            })
        }
        LspAction::Add {
            language,
            command,
            args,
            root_markers,
            install_hint,
        } => {
            let server = LspServer {
                language,
                command,
                args,
                root_markers: Some(root_markers),
                install_hint,
            };
            db.lsp_set(&server)
                .await
                .with_context(|| format!("lsp_set {}", server.language))?;
            Ok(LspReport::Registered(to_entry(
                db.lsp_get(&server.language)
                    .await
                    .with_context(|| format!("lsp_get {}", server.language))?,
            )))
        }
        LspAction::Remove { language } => {
            let removed = db
                .lsp_remove(&language)
                .await
                .with_context(|| format!("lsp_remove {language}"))?;
            Ok(LspReport::Removed { language, removed })
        }
    }
}

/// Flattens a stored [`LspServer`] into the serializable [`LspEntry`].
fn to_entry(s: LspServer) -> LspEntry {
    LspEntry {
        language: s.language,
        command: s.command,
        args: s.args,
        root_markers: s.root_markers,
        install_hint: s.install_hint,
    }
}

#[cfg(test)]
mod tests {
    use hylla_settings::SettingsError;

    use super::*;
    use crate::cmd::{Cli, Commands};
    use clap::Parser;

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
            },
        )
        .await
        .expect("add");
        let got = db.lsp_get("go").await.expect("get");
        assert!(got.args.is_empty());
        assert_eq!(got.root_markers, Some(vec![]));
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
                    },
            }) => {
                assert_eq!(install_hint, None);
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
