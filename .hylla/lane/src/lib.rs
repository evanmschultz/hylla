//! `lane`: the one route for git writes in this repository's worktrees.
//!
//! Each command takes the caller's board session name with `--as` and checks it against one rule
//! table before it writes. The name is the caller's claim and only the key of a read: the rule
//! table judges the agent type the board declares for that name, read through the hylla program,
//! and refuses when that type cannot be known for certain. This keeps honest agents in order and
//! is not a security boundary. The tool cannot see whether a helper (subagent) calls it.
//!
//! Every git and wt call is built here as a fixed argument vector and never goes through a shell.
//! A caller's string reaches git only as a validated name, a commit message after `--message=`, or
//! a path after `--` with literal pathspecs.

pub mod cmd;
pub mod declared;
pub mod free;
pub mod git;
pub mod lane_lock;
pub mod lanes;
pub mod log;
pub mod machine;
pub mod name;
pub mod rules;
pub mod subject;
pub mod wt;

pub use rules::Refusal;

/// The tool's name. A rename changes this, the package name and the bin name.
pub const TOOL: &str = "lane";

/// Git config variable, under `branch.<branch>.`, that records a lane's owner.
pub const OWNER_KEY: &str = "hyllaowner";

/// The repository's default branch, which no commit goes on.
pub const DEFAULT_BRANCH: &str = "main";

/// The remote every lane starts from and merges from.
pub const REMOTE: &str = "origin";

/// Exit code for a refusal by a rule; the run service uses the same code for a denial.
pub const EXIT_REFUSED: u8 = 77;
/// Exit code for a real failure.
pub const EXIT_FAILED: u8 = 1;
/// Exit code when `sync` skipped or aborted at least one lane.
pub const EXIT_PARTIAL: u8 = 3;
/// Exit code when `land --hosted` found no hosted verdict yet and merged nothing; sysexits'
/// "temporary failure, try again".
pub const EXIT_PENDING: u8 = 75;

/// Every way a command refuses or fails.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Refused(#[from] Refusal),
    #[error("{program} {args} failed (exit {code}): {detail}")]
    Command {
        program: String,
        args: String,
        code: String,
        detail: String,
    },
    #[error("could not start {program}: {source}")]
    Spawn {
        program: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{what}: {source}")]
    Io {
        what: String,
        #[source]
        source: std::io::Error,
    },
    #[error("could not read {what}: {detail}")]
    Parse { what: String, detail: String },
    #[error("{0}")]
    Failed(String),
    /// A proof that ended with no verdict at all: killed by a signal, no line printed, or a
    /// GitHub server or network error. It
    /// fails as `Failed` does; only a hosted wait looks again after one.
    #[error("{0}")]
    NoVerdict(String),
    #[error(
        "{head} has no hosted gate verdict yet ({state}); nothing was merged; run lane land --hosted again later, or with --wait."
    )]
    Pending { head: String, state: String },
    /// A `--wait` whose budget ran out while the hosted gate's run had no verdict yet: GitHub
    /// still queues or runs its jobs, so nothing failed.
    #[error(
        "{head} has no hosted gate verdict yet: {state}; nothing failed and nothing was merged, and the pull request stays open; run lane land --hosted --wait again, or add --wait-minutes <n> to wait longer."
    )]
    WaitedOut { head: String, state: String },
}

impl Error {
    /// The process exit code for this error.
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Refused(_) => EXIT_REFUSED,
            Self::Pending { .. } | Self::WaitedOut { .. } => EXIT_PENDING,
            _ => EXIT_FAILED,
        }
    }
}

/// How a command that ran to its end went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Done {
    /// Everything asked for is done.
    All,
    /// Some lanes were skipped or aborted; each was named.
    Partial,
}

pub type Result<T> = std::result::Result<T, Error>;
