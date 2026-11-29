//! `lane`: the one route for git writes in this repository's worktrees.

use std::process::ExitCode;
use std::time::{Instant, SystemTime};

use camino::{Utf8Path, Utf8PathBuf};
use clap::{Parser, Subcommand};
use hylla_lane::cmd::{commit, cut, own, release, status, sync};
use hylla_lane::{Done, EXIT_PARTIAL, Error, TOOL, log};

const ABOUT: &str = "The one route for git writes in this repository's worktrees.

--as is the caller's claim: your board session name. It keeps honest agents in order; it is not \
a security boundary. The tool cannot see whether a helper (subagent) calls it, and a helper never \
runs lane commit.

Any orch (orch, or orch followed by digits) may run every command on any worktree. A builder may \
only commit, and only in the lane recorded as its own. Everyone else only reads.

Every call that parses appends one JSON line to the main checkout's \
.hylla/logs/lane/<UTC date>.jsonl. A line that cannot be written is one warning on stderr and \
never changes the result.

Exit codes: 0 done; 1 failure; 2 usage; 3 sync skipped or aborted a lane; 77 refused by a rule.";

#[derive(Parser)]
#[command(name = TOOL, version = version(), about = ABOUT)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show each worktree: its path, branch, owner, and whether it is clean. Reads git only.
    Status,
    /// Commit in your own lane: one lowercase conventional subject, no body, no trailer.
    ///
    /// With paths, stages only those paths. With none, stages changes to tracked files and
    /// refuses when untracked files exist. Never on main or in the main checkout.
    Commit {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The subject, like "fix(board): the move keeps its rank".
        #[arg(short = 'm', long = "message", value_name = "SUBJECT")]
        subject: String,
        /// Paths to stage, relative to where you run lane or absolute inside the lane.
        #[arg(value_name = "PATH")]
        paths: Vec<String>,
    },
    /// Orch only: start a new branch from origin/main for a builder and record the owner.
    ///
    /// With --slot, the branch starts in that standing worktree, which must be clean. Without
    /// it, worktrunk makes a new lane and copies the main checkout's ignored files into it.
    /// A second run finishes a cut that stopped part-way.
    Cut {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The builder's board session name, recorded as the lane's owner.
        #[arg(long = "for", value_name = "BUILDER")]
        builder: String,
        /// The new branch's name.
        branch: String,
        /// The absolute path of a standing worktree to reuse.
        #[arg(long)]
        slot: Option<Utf8PathBuf>,
    },
    /// Orch only: record who owns an existing lane.
    Own {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The owner's board session name.
        #[arg(long = "for", value_name = "BUILDER")]
        builder: String,
        /// The lane's absolute path.
        path: Utf8PathBuf,
    },
    /// Orch only: fetch origin once, then merge origin/main into lanes.
    ///
    /// A dirty, busy or detached lane is skipped and named, and so is the gate's checkout while
    /// its round runs. A conflict is aborted and named. The main checkout only fast-forwards.
    Sync {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The absolute path of one lane; the default is the lane you run lane in.
        #[arg(long, conflicts_with = "all")]
        lane: Option<Utf8PathBuf>,
        /// Every lane.
        #[arg(long)]
        all: bool,
    },
    /// Orch only: remove a clean lane through worktrunk. Never the main or the gate checkout.
    Release {
        /// Your board session name (a claim, not a proof).
        #[arg(long = "as", value_name = "NAME")]
        name: String,
        /// The lane's absolute path.
        path: Utf8PathBuf,
    },
}

/// The package version, and the commit the binary was built from when the build named one.
fn version() -> &'static str {
    match option_env!("LANE_BUILD_COMMIT") {
        Some(commit) => {
            let text = format!("{} (commit {commit})", env!("CARGO_PKG_VERSION"));
            Box::leak(text.into_boxed_str())
        }
        None => concat!(env!("CARGO_PKG_VERSION"), " (commit unknown)"),
    }
}

impl Command {
    /// What the call is and what it acts on, for the log.
    fn call(&self) -> log::Call {
        let (name, command, target) = match self {
            Self::Status => (None, "status", None),
            Self::Commit { name, .. } => (Some(name), "commit", None),
            Self::Cut {
                name,
                builder,
                branch,
                slot,
            } => {
                let mut target = format!("{branch} for {builder}");
                if let Some(slot) = slot {
                    target.push_str(&format!(" in {slot}"));
                }
                (Some(name), "cut", Some(target))
            }
            Self::Own {
                name,
                builder,
                path,
            } => (Some(name), "own", Some(format!("{path} for {builder}"))),
            Self::Sync { name, lane, all } => {
                let target = match (lane, all) {
                    (Some(p), _) => Some(p.to_string()),
                    (None, true) => Some("all".to_owned()),
                    (None, false) => None,
                };
                (Some(name), "sync", target)
            }
            Self::Release { name, path } => (Some(name), "release", Some(path.to_string())),
        };
        log::Call {
            name: name.cloned(),
            command,
            target,
        }
    }
}

fn current_dir() -> Result<Utf8PathBuf, Error> {
    let cwd = std::env::current_dir().map_err(|source| Error::Io {
        what: "read the current folder".into(),
        source,
    })?;
    Utf8PathBuf::from_path_buf(cwd)
        .map_err(|p| Error::Failed(format!("the current folder {} is not UTF-8", p.display())))
}

/// Runs `command` in `cwd`; the second value is the commit `commit` made or found.
fn run(command: Command, cwd: &Utf8Path) -> (Result<Done, Error>, Option<String>) {
    let done = match command {
        Command::Status => status::run(cwd),
        Command::Commit {
            name,
            subject,
            paths,
        } => {
            let made = commit::run(
                cwd,
                &commit::Args {
                    name: &name,
                    subject: &subject,
                    paths: &paths,
                },
            );
            return match made {
                Ok((done, id)) => (Ok(done), Some(id)),
                Err(e) => (Err(e), None),
            };
        }
        Command::Cut {
            name,
            builder,
            branch,
            slot,
        } => cut::run(
            cwd,
            &cut::Args {
                name: &name,
                builder: &builder,
                branch: &branch,
                slot: slot.as_deref(),
            },
        ),
        Command::Own {
            name,
            builder,
            path,
        } => own::run(cwd, &name, &builder, &path),
        Command::Sync { name, lane, all } => {
            let target = match (&lane, all) {
                (Some(p), _) => sync::Target::Lane(p),
                (None, true) => sync::Target::All,
                (None, false) => sync::Target::Here,
            };
            sync::run(cwd, &name, &target)
        }
        Command::Release { name, path } => release::run(cwd, &name, &path),
    };
    (done, None)
}

fn main() -> ExitCode {
    // A usage error exits inside parse, so it writes no log line.
    let cli = Cli::parse();
    let at = SystemTime::now();
    let started = Instant::now();
    let call = cli.command.call();
    let (result, commit, cwd) = match current_dir() {
        Ok(cwd) => {
            let (result, commit) = run(cli.command, &cwd);
            (result, commit, Some(cwd))
        }
        Err(e) => (Err(e), None, None),
    };
    let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let entry = log::Entry::new(call, at, cwd.as_deref(), &result, commit, ms);
    log::record(cwd.as_deref(), &entry);
    match result {
        Ok(Done::All) => ExitCode::SUCCESS,
        Ok(Done::Partial) => ExitCode::from(EXIT_PARTIAL),
        Err(e) => {
            eprintln!("{TOOL}: {e}");
            ExitCode::from(e.exit_code())
        }
    }
}
