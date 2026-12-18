//! The `hylla` command tree: `serve`, `ingest`, `skill`, `config show`.
//!
//! [`run`] is the single dispatch point `main.rs` calls into — it returns
//! `Result<Option<Report>, anyhow::Error>` rather than always producing a
//! `Report` because `serve` (see [`serve`]'s module doc) must NEVER touch
//! stdout via `Report::print`: returning `None` for that arm is what makes
//! stdout protocol purity a property of the dispatch code itself, not
//! something every future subcommand has to remember to preserve.
//!
//! Every subcommand returns `anyhow::Result` rather than a per-command
//! `thiserror` enum — `hylla-cli` is the workspace's bin edge (nothing
//! outside this crate consumes its error types), which is exactly the case
//! the project's error-handling rule carves out for `anyhow`; the typed
//! errors from every library crate this CLI calls into (`hylla-config`,
//! `hylla-model`, `hylla-storage-sqlite`, `hylla-skill`, `hylla-ingest`,
//! `hylla-mcp`) stay fully reachable via `anyhow::Error::downcast_ref` (see
//! `cmd::ingest`'s and `cmd::skill`'s own tests) — `anyhow` layers
//! human-readable context without erasing them.

pub mod board;
pub mod capability;
pub mod common;
pub mod config;
pub mod ingest;
pub mod launch;
#[cfg(unix)]
pub mod launch_screen;
pub mod lsp;
pub mod policy;
pub mod retraction;
pub mod routes;
pub mod search;
pub mod serve;
pub mod settings;
pub mod skill;
pub mod terminal;
pub mod trust;
pub mod workflow;

use clap::{Parser, Subcommand};

use crate::report::Report;

/// The `hylla` binary's top-level CLI surface.
#[derive(Debug, Parser)]
#[command(
    name = "hylla",
    version,
    about = "Hylla: a deterministic graph-context provider"
)]
pub struct Cli {
    /// Prints JSON on stdout instead of a short summary. Not for hylla serve.
    // The doc line is the help every command prints, so it stays plain and
    // short; `serve` speaks MCP on stdout and has no summary to replace.
    #[arg(long, global = true)]
    pub json: bool,
    /// Kept only so a script still passing a settings file is refused by name
    /// rather than by a bare unknown-argument error: settings are
    /// `settings.db` rows, and no command reads a file.
    #[arg(long, global = true, hide = true, value_name = "FILE")]
    pub config: Option<std::ffi::OsString>,
    /// The subcommand to run.
    #[command(subcommand)]
    pub command: Commands,
}

/// The `hylla` subcommand tree.
#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Serves the Hylla MCP surface over stdio.
    Serve(serve::ServeArgs),
    /// Ingests a repo/artifact into the graph, or reconciles retraction
    /// sources into paper veracity (`repo`/`retractions` subcommands).
    Ingest {
        /// Which ingest action to run.
        #[command(subcommand)]
        action: ingest::IngestAction,
    },
    /// Skill surface: run a skill def against the graph, or install Hylla's usage skill.
    Skill(skill::SkillCommand),
    /// Configuration inspection.
    Config {
        /// Which configuration action to run.
        #[command(subcommand)]
        action: config::ConfigAction,
    },
    /// Trust-store inspection + editing (the GDD/edit consent gate — WAVE2 T3).
    Trust(trust::TrustArgs),
    /// BYO language-server registry the code-language GDD write gate reads.
    Lsp(lsp::LspArgs),
    /// Agent-route declarations `workflow run` resolves a spawn through.
    Routes(routes::RoutesArgs),
    /// Settings rows: notify, board.channel, board.attachment_limits, models, providers.
    Settings(settings::SettingsArgs),
    /// Keyword search over the corpus; omit a pin for open windows only.
    Search(search::SearchArgs),
    /// The board: columns, card kinds, labels, colours, card moves, pins,
    /// archive, restore, edits and looks, its names, and who runs now.
    Board(board::BoardArgs),
    /// The desktop's terminals: list them, or close one by its number.
    Terminal(terminal::TerminalArgs),
    /// Starts one agent's program in this terminal, under one record that holds its name and
    /// short id, and waits for its end.
    Launch(launch::LaunchArgs),
    /// Workflow surface: run a DECLARED workflow definition by id.
    Workflow {
        /// Which workflow action to run.
        #[command(subcommand)]
        action: WorkflowAction,
    },
    /// Capability surface: mint the token `workflow run --capability` demands.
    Capability {
        /// Which capability action to run.
        #[command(subcommand)]
        action: CapabilityAction,
    },
    /// Lagom policy surface: pin a projection for a session you launch yourself.
    Policy {
        /// Which policy action to run.
        #[command(subcommand)]
        action: PolicyAction,
    },
}

/// `hylla policy` actions. CLI-only, like [`CapabilityAction`].
#[derive(Debug, Subcommand)]
pub enum PolicyAction {
    /// Mints a pinned lagom record and prints the `mcpServers` entry that serves it.
    Mint(policy::PolicyMintArgs),
}

/// `hylla capability` actions.
///
/// CLI-ONLY BY RULING: minting stays off MCP and off workflow nodes,
/// so this tree is the whole surface.
#[derive(Debug, Subcommand)]
pub enum CapabilityAction {
    /// Mints a ROOT capability for a workflow id and prints the bare token.
    Mint(capability::MintArgs),
}

/// `hylla workflow` actions.
///
/// Shape mirrors [`ingest::IngestAction`].
#[derive(Debug, Subcommand)]
pub enum WorkflowAction {
    /// Runs the definition DECLARED under `workflow-id` in `settings.db`
    /// (HARDCODE NOTHING — an unknown id fails loud, never a built-in default).
    Run(workflow::WorkflowArgs),
}

/// A settings file passed on the command line. Refused before anything is
/// read or written: honouring it would make a file a second source of
/// settings, and ignoring it would leave the operator believing it applied.
#[derive(Debug)]
pub struct SettingsFileRefused;

impl std::fmt::Display for SettingsFileRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            "`--config` is not read: every setting is a settings.db row. \
             See them with `hylla settings list` and change one with \
             `hylla settings set <row> '<json>'`; the data folder is named by HYLLA_DATA_DIR",
        )
    }
}

impl std::error::Error for SettingsFileRefused {}

/// Dispatches `cli.command` against this process's environment.
///
/// Returns `Ok(None)` for `serve` (stdout protocol purity — see module doc)
/// and `Ok(Some(report))` for every other subcommand, which `main.rs` then
/// prints via [`Report::print`].
///
/// # Errors
/// [`SettingsFileRefused`] for a `--config`, before any command runs.
pub async fn run(cli: Cli) -> anyhow::Result<Option<Report>> {
    run_in(cli, &common::HostEnv::from_process()).await
}

/// [`run`] against `env` instead of this process's environment, so an in-process caller names
/// its data root without mutating process-global state.
///
/// # Errors
/// [`SettingsFileRefused`] for a `--config`, before any command runs.
pub async fn run_in(cli: Cli, env: &common::HostEnv) -> anyhow::Result<Option<Report>> {
    if cli.config.is_some() {
        return Err(SettingsFileRefused.into());
    }
    let json = cli.json;
    match cli.command {
        Commands::Serve(args) => {
            serve::run(env, &args).await?;
            Ok(None)
        }
        Commands::Ingest { action } => match action {
            ingest::IngestAction::Repo(args) => Ok(Some(Report::Ingest(Box::new(
                ingest::run(env, args).await?,
            )))),
            ingest::IngestAction::Retractions(args) => {
                Ok(Some(Report::Retraction(retraction::run(env, args).await?)))
            }
            // Prints its own typed line (like `skill install`) — see
            // [`ingest::abandon`].
            ingest::IngestAction::Abandon(args) => {
                ingest::abandon(env, args, json).await?;
                Ok(None)
            }
        },
        Commands::Skill(cmd) => match cmd.action {
            skill::SkillAction::Run(args) => Ok(Some(Report::Skill(skill::run(env, args).await?))),
            // `install` prints its own typed report (like `serve` returns None) — the shared
            // `Report` seam's enum is out of this unit's file scope; see `SkillInstallReport`.
            skill::SkillAction::Install(args) => {
                skill::install(env, args, json).await?;
                Ok(None)
            }
        },
        Commands::Config { action } => Ok(Some(Report::Config(config::run(env, action).await?))),
        Commands::Trust(args) => Ok(Some(Report::Trust(trust::run(env, args).await?))),
        Commands::Lsp(args) => Ok(Some(Report::Lsp(lsp::run(env, args).await?))),
        Commands::Routes(args) => Ok(Some(Report::Routes(routes::run(env, args).await?))),
        Commands::Search(args) => Ok(Some(Report::Search(search::run(env, args).await?))),
        Commands::Board(args) => Ok(Some(Report::Board(board::run(env, args).await?))),
        Commands::Terminal(args) => Ok(Some(Report::Terminal(terminal::run(env, args).await?))),
        Commands::Launch(args) => Ok(Some(Report::Launch(launch::run(env, args).await?))),
        Commands::Settings(args) => Ok(Some(Report::Settings(settings::run(env, args).await?))),
        Commands::Workflow { action } => match action {
            // The handler drives the run and returns what it did; the report
            // carries the resolved identity plus the run id and disposition, and
            // never the `definition` body or the secret-class `--capability`.
            WorkflowAction::Run(args) => {
                Ok(Some(Report::Workflow(workflow::run(env, args).await?)))
            }
        },
        Commands::Capability { action } => match action {
            // The token is DROPPED here: `capability::run` already printed it,
            // and a `Report` is JSON-serialized, which is the leak.
            CapabilityAction::Mint(args) => {
                capability::run(env, args).await?;
                Ok(None)
            }
        },
        // Prints its own entry: stdout must hold that JSON alone to be redirectable.
        Commands::Policy { action } => match action {
            PolicyAction::Mint(args) => {
                policy::run(env, args).await?;
                Ok(None)
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    /// Compile-time-adjacent proof the clap derive tree is well-formed
    /// (every subcommand's `#[derive(Args)]`/`#[derive(Subcommand)]` shape
    /// is internally consistent) — `clap::Command::debug_assert` panics on
    /// a malformed tree (duplicate arg ids, conflicting names, etc).
    #[test]
    fn cli_command_tree_is_well_formed() {
        Cli::command().debug_assert();
    }

    /// The branch is the checkout's: `ingest repo` has no flag that names one,
    /// and its help says so.
    #[test]
    fn ingest_repo_takes_no_branch_flag_and_its_help_says_why() {
        let error = Cli::try_parse_from([
            "hylla",
            "ingest",
            "repo",
            "/tmp/repo",
            "--type",
            "code",
            "--prompt-profile",
            "default",
            "--branch",
            "dev",
        ])
        .expect_err("--branch is no flag of ingest repo");
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::UnknownArgument,
            "{error}"
        );
        let mut command = Cli::command();
        let help = command
            .find_subcommand_mut("ingest")
            .and_then(|ingest| ingest.find_subcommand_mut("repo"))
            .expect("ingest repo")
            .render_long_help()
            .to_string();
        assert!(
            help.contains("The branch is always the one the checkout has checked out"),
            "{help}"
        );
    }

    /// Ingest refuses every dirty tree, so no flag lets one through.
    #[test]
    fn ingest_repo_refuses_allow_dirty() {
        let error = Cli::try_parse_from([
            "hylla",
            "ingest",
            "repo",
            "/tmp/repo",
            "--type",
            "code",
            "--prompt-profile",
            "default",
            "--allow-dirty",
        ])
        .expect_err("--allow-dirty is no flag of ingest repo");
        assert_eq!(
            error.kind(),
            clap::error::ErrorKind::UnknownArgument,
            "{error}"
        );
    }

    #[test]
    fn parses_ingest_repo_with_all_flags() {
        let cli = Cli::parse_from([
            "hylla",
            "--json",
            "ingest",
            "repo",
            "/tmp/repo",
            "--artifact-id",
            "github.com/me/foo",
            "--release-version",
            "1.2.3",
            "--release-label",
            "rc.1",
            "--doi",
            "10.1/x",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ]);
        assert!(cli.json);
        match cli.command {
            Commands::Ingest {
                action: ingest::IngestAction::Repo(args),
            } => {
                assert_eq!(args.repo, "/tmp/repo");
                assert_eq!(args.artifact_id.as_deref(), Some("github.com/me/foo"));
                assert_eq!(args.release_version.as_deref(), Some("1.2.3"));
                assert_eq!(args.release_label.as_deref(), Some("rc.1"));
                assert_eq!(args.doi.as_deref(), Some("10.1/x"));
            }
            other => panic!("expected Ingest/Repo, got {other:?}"),
        }
    }

    #[test]
    fn parses_ingest_retractions_subcommand() {
        let cli = Cli::parse_from([
            "hylla",
            "ingest",
            "retractions",
            "--artifact-id",
            "github.com/me/foo",
            "--rw-csv",
            "/dumps/rw.csv",
        ]);
        match cli.command {
            Commands::Ingest {
                action: ingest::IngestAction::Retractions(args),
            } => {
                assert_eq!(args.artifact_id, "github.com/me/foo");
                assert_eq!(
                    args.rw_csv.as_deref().map(camino::Utf8Path::as_str),
                    Some("/dumps/rw.csv")
                );
                assert!(!args.live);
            }
            other => panic!("expected Ingest/Retractions, got {other:?}"),
        }
    }

    #[test]
    fn parses_serve_with_the_authority_tuple() {
        let cli = Cli::parse_from([
            "hylla",
            "serve",
            "--artifact-id",
            "github.com/me/foo",
            "--branch",
            "main",
            "--version-pin",
            "@LATEST",
        ]);
        match cli.command {
            Commands::Serve(args) => {
                assert_eq!(args.artifact_id.as_deref(), Some("github.com/me/foo"));
                assert_eq!(args.branch.as_deref(), Some("main"));
                assert_eq!(args.version_pin, Some(hylla_mcp::VersionPin::Latest));
            }
            other => panic!("expected Serve, got {other:?}"),
        }
    }

    #[test]
    fn parses_bare_serve_as_unbound() {
        let cli = Cli::parse_from(["hylla", "serve"]);
        match cli.command {
            Commands::Serve(args) => {
                assert!(args.artifact_id.is_none());
                assert!(args.version_pin.is_none());
            }
            other => panic!("expected Serve, got {other:?}"),
        }
    }

    /// Through the REAL command tree, not the `Args`-flatten harness
    /// `cmd::workflow`'s own tests use: reachability of the subcommand is what
    /// this route adds, the typed [`workflow::WorkflowArgs`] contract being
    /// locked there.
    #[test]
    fn parses_workflow_run_authority_tuple() {
        let cli = Cli::parse_from([
            "hylla",
            "workflow",
            "run",
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "main",
            "--snapshot",
            "1",
            "--capability",
            "cap-token",
            "--hook-seed",
            "42",
        ]);
        match cli.command {
            Commands::Workflow {
                action: WorkflowAction::Run(args),
            } => {
                assert_eq!(args.workflow_id, "wf1");
                assert_eq!(args.artifact_id, "a");
                assert_eq!(args.branch, "main");
                assert_eq!(args.snapshot, 1);
                assert_eq!(args.capability, "cap-token");
                assert_eq!(args.hook_seed, 42);
            }
            other => panic!("expected Workflow/Run, got {other:?}"),
        }
    }

    /// Through the REAL command tree: an empty `--branch` is a typed clap
    /// rejection, never a silent default (mandatory non-empty `ArtifactRef`).
    #[test]
    fn workflow_run_rejects_empty_branch_through_the_command_tree() {
        let err = Cli::try_parse_from([
            "hylla",
            "workflow",
            "run",
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "",
            "--snapshot",
            "1",
            "--capability",
            "cap-token",
            "--hook-seed",
            "0",
        ])
        .expect_err("empty --branch must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
    }

    /// T1-strict admission through the REAL command tree: no `--capability`
    /// means no authority to run under, so clap refuses.
    #[test]
    fn workflow_run_requires_a_capability_through_the_command_tree() {
        let err = Cli::try_parse_from([
            "hylla",
            "workflow",
            "run",
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "main",
            "--snapshot",
            "1",
            "--hook-seed",
            "0",
        ])
        .expect_err("absent --capability must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    /// Through the REAL command tree: the replay seed reaches the wired surface
    /// as a required arg, so no operator can start a run under a seed Hylla
    /// picked.
    #[test]
    fn workflow_run_requires_a_hook_seed_through_the_command_tree() {
        let err = Cli::try_parse_from([
            "hylla",
            "workflow",
            "run",
            "wf1",
            "--artifact-id",
            "a",
            "--branch",
            "main",
            "--snapshot",
            "1",
            "--capability",
            "cap-token",
        ])
        .expect_err("absent --hook-seed must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
    }

    /// The refusal's remedy must be a RUNNABLE door, not a string that merely
    /// mentions one: the rendered text is split and fed to the REAL command
    /// tree. A Rust trait-method spelling cannot parse, so a regression to one
    /// fails here rather than at an operator's terminal.
    #[test]
    fn remedy_referent_parses_as_a_real_subcommand() {
        let artifact =
            hylla_model::ArtifactRef::new("github.com/me/foo", "dev").expect("valid artifact");
        let rendered = hylla_storage::StorageError::IngestPayloadVersionUnsupported {
            artifact,
            candidate: 3_000_000,
            found: 9,
            expected: 1,
        }
        .to_string();
        let (_, remedy) = rendered
            .rsplit_once("remedy: ")
            .expect("refusal renders a remedy");
        assert_eq!(
            remedy,
            "hylla ingest abandon --artifact-id github.com/me/foo --branch dev --candidate 3000000"
        );
        match Cli::parse_from(remedy.split_whitespace()).command {
            Commands::Ingest {
                action: ingest::IngestAction::Abandon(args),
            } => {
                assert_eq!(args.artifact_id, "github.com/me/foo");
                assert_eq!(args.branch, "dev");
                assert_eq!(args.candidate, 3_000_000);
            }
            other => panic!("remedy must parse as ingest abandon, got {other:?}"),
        }
    }

    /// The CLI is the referent the remedy names, so the door's spelling is
    /// asserted HERE as well as at the port. Oracle is the SHELL's own
    /// tokenization, never the rendered bytes: each hostile value must arrive
    /// as ONE argv element carrying its original bytes, and clap must bind that
    /// element unchanged. A quoting STRATEGY is not the contract, so an upstream
    /// change of quote style must not read as a break.
    #[test]
    fn remedy_referent_quotes_a_hostile_key() {
        let artifact = hylla_model::ArtifactRef {
            artifact_id: "github.com/me/foo bar;touch pwned".into(),
            branch: "de'v\"$(id)`id`".into(),
        };
        let remedy = hylla_storage::error::abandon_ingest_remedy(&artifact, 3_000_000);
        let tokens = shlex::split(&remedy).expect("remedy is shell-parseable");
        // An empty split would satisfy every token assertion below vacuously.
        assert!(!tokens.is_empty(), "remedy split to nothing: {remedy:?}");
        assert_eq!(
            tokens,
            vec![
                "hylla".to_owned(),
                "ingest".to_owned(),
                "abandon".to_owned(),
                "--artifact-id".to_owned(),
                artifact.artifact_id.to_string(),
                "--branch".to_owned(),
                artifact.branch.to_string(),
                "--candidate".to_owned(),
                "3000000".to_owned(),
            ]
        );
        match Cli::parse_from(&tokens).command {
            Commands::Ingest {
                action: ingest::IngestAction::Abandon(args),
            } => {
                assert_eq!(args.artifact_id, artifact.artifact_id);
                assert_eq!(args.branch, artifact.branch);
                assert_eq!(args.candidate, 3_000_000);
            }
            other => panic!("remedy must parse as ingest abandon, got {other:?}"),
        }
    }

    /// A shell execs the first word of any line it can lex, whatever that word
    /// spells — so every nonempty token counts. Deliberately liberal: this
    /// predicate gates a REFUTATION, and a narrow reading of "executable" would
    /// let a pasteable command through as harmless prose.
    fn names_an_executable(token: &str) -> bool {
        !token.is_empty()
    }

    /// A control byte cannot be quoted, so the operator gets no command to
    /// paste — never one whose bytes the pty acts on. The property is
    /// UNRUNNABLE, not unbranded: a fallback that names no binary of ours is
    /// still whatever the operator's shell runs if it lexes as a command line.
    /// Oracle is therefore the lexer — a line that does not lex leaves a shell
    /// waiting for the close with nothing to execute, and a line that lexes to
    /// no words is no command at all.
    #[test]
    fn remedy_referent_renders_no_command_for_a_control_byte_key() {
        for branch in ["ma\nin", "ma\u{0}in", "ma\u{7f}in"] {
            let artifact = hylla_model::ArtifactRef {
                artifact_id: "github.com/me/foo".into(),
                branch: branch.into(),
            };
            let remedy = hylla_storage::error::abandon_ingest_remedy(&artifact, 3_000_000);
            let runnable = match shlex::split(&remedy) {
                None => false,
                Some(tokens) => tokens
                    .first()
                    .is_some_and(|first| names_an_executable(first)),
            };
            assert!(
                !runnable,
                "fallback lexes as a runnable command line: {remedy:?}"
            );
            assert!(
                !remedy.bytes().any(|b| b < 0x20 || b == 0x7f),
                "control byte reached the rendered string: {remedy:?}"
            );
            assert!(Cli::try_parse_from(remedy.split_whitespace()).is_err());
        }
    }

    /// Through the REAL command tree, not the `Args`-flatten harness
    /// `cmd::capability`'s own tests must use: a handler nothing dispatches is
    /// not a surface. `debug_assert` runs HERE so the filter that selects this
    /// test also grades tree well-formedness.
    #[test]
    fn capability_subcommand_parses_through_the_real_tree() {
        Cli::command().debug_assert();
        match Cli::parse_from([
            "hylla",
            "capability",
            "mint",
            "wf1",
            "--artifact-id",
            "github.com/me/foo",
            "--branch",
            "release",
            "--snapshot",
            "7",
        ])
        .command
        {
            Commands::Capability {
                action: CapabilityAction::Mint(args),
            } => {
                assert_eq!(args.workflow_id, "wf1");
                // The scope reaches the handler UNALTERED: a branch that shifted in
                // transit would grant authority over one the operator never typed.
                assert_eq!(args.artifact_id, "github.com/me/foo");
                assert_eq!(args.branch, "release");
                assert_eq!(args.snapshot, 7);
            }
            other => panic!("expected Capability/Mint, got {other:?}"),
        }
    }

    /// The non-empty parser survives the wiring: an empty id is a typed clap
    /// rejection, never a credential nothing can be attributed to.
    #[test]
    fn capability_subcommand_rejects_an_empty_workflow_id() {
        let err = Cli::try_parse_from([
            "hylla",
            "capability",
            "mint",
            "",
            "--artifact-id",
            "art",
            "--branch",
            "main",
            "--snapshot",
            "1",
        ])
        .expect_err("an empty workflow id must be rejected");
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidValue);
    }

    #[test]
    fn parses_terminal_list_and_a_confirmed_close() {
        assert!(matches!(
            Cli::parse_from(["hylla", "terminal", "list"]).command,
            Commands::Terminal(terminal::TerminalArgs {
                action: terminal::TerminalAction::List
            })
        ));
        assert!(matches!(
            Cli::parse_from(["hylla", "terminal", "close", "7", "--yes"]).command,
            Commands::Terminal(terminal::TerminalArgs {
                action: terminal::TerminalAction::Close { id: 7, yes: true }
            })
        ));
        assert!(Cli::try_parse_from(["hylla", "terminal", "close", "seven"]).is_err());
    }

    /// It fails when `board name remove` does not parse its name and `--yes`, or takes no name.
    #[test]
    fn parses_board_name_remove() {
        assert!(matches!(
            Cli::parse_from(["hylla", "board", "name", "remove", "test1", "--yes"]).command,
            Commands::Board(board::BoardArgs {
                action: board::BoardAction::Name {
                    action: board::NameAction::Remove { ref name, yes: true }
                }
            }) if name == "test1"
        ));
        assert!(Cli::try_parse_from(["hylla", "board", "name", "remove"]).is_err());
    }

    /// It fails when `board agents` does not parse, or takes an argument.
    #[test]
    fn parses_board_agents() {
        assert!(matches!(
            Cli::parse_from(["hylla", "board", "agents"]).command,
            Commands::Board(board::BoardArgs {
                action: board::BoardAction::Agents
            })
        ));
        assert!(Cli::try_parse_from(["hylla", "board", "agents", "b-x"]).is_err());
    }

    /// `launch` takes a type with an optional `--name`, or `--saved` alone, and one of the two
    /// prompt flags. A name and a prompt file that start with a hyphen are read as values in the
    /// `=` form, and the words after `--` are the extra words. With none of a type, `--name`
    /// and `--saved`, it opens the launch screen, which takes `--plain` and none of the flags
    /// that give a value of the launch.
    ///
    /// Red: on `saved` in `LaunchArgs` in `crates/hylla-cli/src/cmd/launch.rs`, change
    /// `#[arg(long, value_name = "NAME", conflicts_with_all = ["agent_type", "name"])]` to
    /// `#[arg(long, value_name = "NAME")]`, so `--saved` goes with a type. Also red: on `name`
    /// there, change `#[arg(long, value_name = "NAME")]` to
    /// `#[arg(long, value_name = "NAME", overrides_with = "name")]`, so a second `--name` wins.
    #[test]
    fn parses_launch_and_refuses_both_ways_in() {
        match Cli::try_parse_from(["hylla", "launch", "builder", "--name=-x"])
            .expect("parses")
            .command
        {
            Commands::Launch(args) => {
                assert_eq!(args.agent_type.as_deref(), Some("builder"));
                assert_eq!(args.name.as_deref(), Some("-x"));
                assert_eq!(args.saved, None);
            }
            other => panic!("expected Launch, got {other:?}"),
        }
        match Cli::try_parse_from([
            "hylla",
            "launch",
            "--saved=-x",
            "--prompt-file=-p",
            "--",
            "--extra",
            "two",
        ])
        .expect("parses")
        .command
        {
            Commands::Launch(args) => {
                assert_eq!(args.agent_type, None);
                assert_eq!(args.name, None);
                assert_eq!(args.saved.as_deref(), Some("-x"));
                assert_eq!(
                    args.prompt_file.as_deref(),
                    Some(std::path::Path::new("-p"))
                );
                assert_eq!(args.extra, ["--extra", "two"]);
                assert!(!args.preview);
            }
            other => panic!("expected Launch, got {other:?}"),
        }
        for (argv, plain) in [
            (&["hylla", "launch"][..], false),
            (&["hylla", "launch", "--plain"], true),
        ] {
            match Cli::try_parse_from(argv)
                .expect("the screen parses")
                .command
            {
                Commands::Launch(args) => {
                    assert_eq!(
                        (args.agent_type, args.name, args.saved),
                        (None, None, None),
                        "{argv:?}"
                    );
                    assert_eq!(args.plain, plain, "{argv:?}");
                }
                other => panic!("expected Launch, got {other:?}"),
            }
        }
        for argv in [
            &["hylla", "launch", "builder", "--saved", "builder1"][..],
            &["hylla", "launch", "--saved=a", "--name=b"],
            &["hylla", "launch", "builder", "--name=a", "--name=b"],
            &["hylla", "launch", "--saved=a", "--saved=b"],
            &["hylla", "launch", "--saved=a", "--plain"],
            &["hylla", "launch", "--name=a", "--plain"],
            &[
                "hylla",
                "launch",
                "builder",
                "--prompt",
                "a",
                "--prompt-file",
                "/p",
            ],
            &["hylla", "launch", "builder", "--plain"],
            &["hylla", "launch", "--prompt", "a"],
            &["hylla", "launch", "--prompt-file", "/p"],
            &["hylla", "launch", "--preview"],
            &["hylla", "launch", "--", "extra"],
        ] {
            assert!(Cli::try_parse_from(argv).is_err(), "{argv:?}");
        }
    }

    /// A settings file is refused by a typed error naming where settings live,
    /// before any command runs — wherever the flag sits on the line.
    #[tokio::test]
    async fn a_config_file_is_refused_naming_settings_db() {
        let dir = tempfile::tempdir().expect("data root");
        let env = super::common::HostEnv::from_pairs([(
            "HYLLA_DATA_DIR",
            dir.path().to_str().expect("path"),
        )]);
        let file = dir.path().join("old-board.toml");
        std::fs::write(
            &file,
            "[board.channel]\npoll_interval_ms = 2000\nenabled = true\n",
        )
        .expect("retired config");
        for argv in [
            &["hylla", "--config", "/c.toml", "config", "show"][..],
            &["hylla", "config", "show", "--config=/c.toml"][..],
            &["hylla", "serve", "--config", file.to_str().expect("path")][..],
        ] {
            let cli =
                Cli::try_parse_from(argv).expect("the flag still parses, so it can be refused");
            let err = super::run_in(cli, &env)
                .await
                .expect_err("a settings file is refused");
            assert!(
                !format!("{err:#}").contains("--board-channel <author>"),
                "{err:#}"
            );
            let refused = err
                .downcast_ref::<SettingsFileRefused>()
                .unwrap_or_else(|| panic!("{argv:?}: not the typed refusal: {err:#}"));
            assert!(refused.to_string().contains("settings.db"), "{refused}");
            assert!(refused.to_string().contains("HYLLA_DATA_DIR"), "{refused}");
        }
    }

    /// The flag is not advertised: no help text invites a settings file.
    #[test]
    fn the_config_flag_is_not_advertised() {
        let help = Cli::command().render_long_help().to_string();
        assert!(!help.contains("--config"), "{help}");
    }

    #[test]
    fn parses_config_show() {
        let cli = Cli::parse_from(["hylla", "config", "show"]);
        assert!(matches!(
            cli.command,
            Commands::Config {
                action: config::ConfigAction::Show
            }
        ));
    }
}
