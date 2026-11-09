//! `hylla-agent`: makes, starts and restarts contributor agents, each in its own home outside
//! every repo. The environment is read here, once, and handed to the library as values.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use hylla_agent_launch::{
    DEFAULT_BOARD_SERVER, DEFAULT_BOARD_TIMEOUT_SECS, DEFAULT_BUILD_CLAIM,
    DEFAULT_COMPACTION_ALARM, DEFAULT_COMPACTION_WARN, DEFAULT_PROGRAM, Environment, Level, Mode,
    NewAgent, Place, TARGET_DIR_VAR, claim_build_dir, compacted, new_agent, prepare, show,
    worktree_add, worktree_drop,
};

#[derive(Parser)]
#[command(
    name = "hylla-agent",
    about = "Run each contributor agent in its own home"
)]
struct Cli {
    /// Where agent homes live; must be outside every repo. Default: ~/.hylla/agents.
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    /// The project the agents belong to.
    #[arg(long, global = true, default_value = "hylla")]
    project: String,
    #[command(subcommand)]
    command: Command,
}

// Parsed once per run, so the size of its largest variant costs nothing worth boxing for.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum Command {
    /// Make a new agent home.
    New {
        name: String,
        #[arg(long)]
        role: String,
        /// The checkout holding constitutions/hylla.json.
        #[arg(long)]
        source: PathBuf,
        /// Copied once to the agent's records as declared-settings.json, which you edit from
        /// then on; must turn the sandbox on. Every start merges it with the launcher's hook.
        #[arg(long)]
        settings: PathBuf,
        /// Claude Code's permission mode for the agent. Default: auto.
        #[arg(long)]
        permission_mode: Option<String>,
        /// Declares the board server alone; its env may name HYLLA_DATA_DIR. The agent's mcp.json
        /// is minted from it through the lagom gate on every start.
        #[arg(long)]
        mcp_config: PathBuf,
        /// The hylla binary that mints and serves the gated board. Default: the stable CLI,
        /// ~/.cargo/bin/hylla.
        #[arg(long)]
        hylla: Option<PathBuf>,
        #[arg(long = "skill")]
        skills: Vec<String>,
        /// A folder holding a SKILL.md, copied whole into the home; repeat for more.
        #[arg(long = "skill-dir")]
        skill_dirs: Vec<PathBuf>,
        #[arg(long)]
        model: Option<String>,
        /// An extra claude argument, passed as written; repeat for more.
        #[arg(long = "arg", allow_hyphen_values = true)]
        args: Vec<String>,
        /// The compaction count that says to plan a drain.
        #[arg(long, default_value_t = DEFAULT_COMPACTION_WARN)]
        compaction_warn: u32,
        /// The compaction count that says to drain now; above the warn count.
        #[arg(long, default_value_t = DEFAULT_COMPACTION_ALARM)]
        compaction_alarm: u32,
        #[arg(long)]
        restart_prompt: Option<String>,
        /// The server in the agent's mcp.json that the compaction hook posts to the board through.
        #[arg(long, default_value = DEFAULT_BOARD_SERVER)]
        board_server: String,
        /// How long one board post may take in all, in seconds.
        #[arg(long, default_value_t = DEFAULT_BOARD_TIMEOUT_SECS)]
        board_timeout_secs: u64,
    },
    /// Start the agent: a fresh session, or its last one with --resume.
    Start {
        name: String,
        /// A worktree to add to the record before starting; repeat for more.
        #[arg(long = "worktree")]
        worktrees: Vec<PathBuf>,
        #[arg(long)]
        resume: bool,
        #[arg(long, default_value = DEFAULT_PROGRAM)]
        claude: String,
        #[command(flatten)]
        build: BuildDir,
    },
    /// Start a fresh session with the restart prompt, and reset the compaction count.
    Restart {
        name: String,
        #[arg(long, default_value = DEFAULT_PROGRAM)]
        claude: String,
        #[command(flatten)]
        build: BuildDir,
    },
    /// Add or drop a recorded worktree.
    Worktree {
        #[command(subcommand)]
        action: WorktreeAction,
    },
    /// The PostCompact hook: count one compaction.
    Compacted { name: String },
    /// Print the record and the argv start would run, without running it.
    Show {
        name: String,
        #[arg(long, conflicts_with = "restart")]
        resume: bool,
        #[arg(long)]
        restart: bool,
        #[arg(long, default_value = DEFAULT_PROGRAM)]
        claude: String,
    },
}

/// The first worktree's own scratch build folder, from `hylla-build claim`.
#[derive(clap::Args)]
struct BuildDir {
    /// The program that claims the build folder.
    #[arg(long, default_value = DEFAULT_BUILD_CLAIM)]
    build_claim: String,
    /// Start with no build folder of its own (cargo then uses whatever the environment says).
    #[arg(long)]
    no_build_dir: bool,
}

impl BuildDir {
    fn apply(&self, launch: &mut hylla_agent_launch::Launch) -> Result<()> {
        if self.no_build_dir {
            return Ok(());
        }
        let rest = claim_build_dir(launch, &self.build_claim)?;
        for wt in rest {
            eprintln!(
                "hylla-agent: {wt} has no build folder of its own; {TARGET_DIR_VAR} names the \
                 first worktree's"
            );
        }
        Ok(())
    }
}

#[derive(Subcommand)]
enum WorktreeAction {
    Add { name: String, path: PathBuf },
    Drop { name: String, path: PathBuf },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let root = match cli.root {
        Some(root) => root,
        None => dirs::home_dir()
            .context("no home folder is known; pass --root")?
            .join(".hylla")
            .join("agents"),
    };
    let place = Place {
        root,
        project: cli.project,
    };
    // Any value counts as set, empty included: which values Claude Code reads as "on" is its own
    // rule, and a refusal must not guess it. This is a project tool, not Hylla, so it reads its
    // environment here rather than through hylla-config.
    let env = || Environment {
        user_home: dirs::home_dir(),
        added_dir_instructions: std::env::var_os(
            hylla_agent_launch::isolation::ADDED_DIR_INSTRUCTIONS_VAR,
        )
        .is_some(),
        claude_tmp_root: std::env::var_os("CLAUDE_CODE_TMPDIR").map(PathBuf::from),
        claude_config_dir: std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
    };
    let exe = || std::env::current_exe().context("finding this binary for the compaction hook");
    match cli.command {
        Command::New {
            name,
            role,
            source,
            settings,
            permission_mode,
            mcp_config,
            hylla,
            skills,
            skill_dirs,
            model,
            args,
            compaction_warn,
            compaction_alarm,
            restart_prompt,
            board_server,
            board_timeout_secs,
        } => {
            let hylla_program = match hylla {
                Some(path) => path,
                None => dirs::home_dir()
                    .context("no home folder is known; pass --hylla")?
                    .join(".cargo")
                    .join("bin")
                    .join("hylla"),
            };
            let spec = NewAgent {
                hylla_program,
                board_server,
                board_timeout_secs,
                name,
                role,
                source,
                settings,
                permission_mode,
                mcp_config,
                skills,
                skill_dirs,
                model,
                args,
                compaction_warn,
                compaction_alarm,
                restart_prompt,
            };
            let home = new_agent(&place, &env(), spec, &exe()?)?;
            println!("hylla-agent: made {home}");
        }
        Command::Start {
            name,
            worktrees,
            resume,
            claude,
            build,
        } => {
            let mode = if resume { Mode::Resume } else { Mode::Start };
            let mut launch = prepare(&place, &env(), &name, mode, &worktrees, &claude, &exe()?)?;
            build.apply(&mut launch)?;
            return Err(hylla_agent_launch::launch::exec(&launch).into());
        }
        Command::Restart {
            name,
            claude,
            build,
        } => {
            let mut launch = prepare(&place, &env(), &name, Mode::Restart, &[], &claude, &exe()?)?;
            build.apply(&mut launch)?;
            return Err(hylla_agent_launch::launch::exec(&launch).into());
        }
        Command::Worktree { action } => match action {
            WorktreeAction::Add { name, path } => worktree_add(&place, &name, &path)?,
            WorktreeAction::Drop { name, path } => worktree_drop(&place, &name, &path)?,
        },
        Command::Compacted { name } => {
            let done = compacted(&place, &name, std::io::stdin().lock())?;
            match done.level {
                Level::None => {}
                Level::Warn => eprintln!(
                    "hylla-agent: {name} has compacted {} times (warn at {}); plan a drain",
                    done.compactions, done.warn
                ),
                Level::Alarm => eprintln!(
                    "hylla-agent: {name} has compacted {} times (alarm at {}); drain it now, \
                     then hylla-agent restart {name}",
                    done.compactions, done.alarm
                ),
            }
            // A failed post never fails the hook: the agent must not stop over the board.
            match &done.post {
                None => {}
                Some(post) if post.posted => eprintln!(
                    "hylla-agent: {name}: posted to the board ({}) for the developer",
                    post.tool
                ),
                Some(post) => eprintln!(
                    "hylla-agent: {name}: board post failed ({}): {}; the developer was NOT \
                     told, the notice is only in its records' notice.json",
                    post.tool,
                    post.error.as_deref().unwrap_or("no reason given")
                ),
            }
            if let Some(why) = done.post.as_ref().and_then(|p| p.cleanup_error.as_deref()) {
                eprintln!("hylla-agent: {name}: the post's run dir was not removed: {why}");
            }
        }
        Command::Show {
            name,
            resume,
            restart,
            claude,
        } => {
            let mode = match (resume, restart) {
                (true, _) => Mode::Resume,
                (_, true) => Mode::Restart,
                _ => Mode::Start,
            };
            let (record, argv) = show(&place, &name, mode, &claude)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({"record": record, "argv": argv}))?
            );
        }
    }
    Ok(())
}
