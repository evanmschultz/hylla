//! `hylla-build`: worktrunk hook commands for per-worktree scratch build folders.

use anyhow::{Context as _, bail};
use camino::Utf8PathBuf;
use clap::{Parser, Subcommand};
use hylla_build_clean::{
    FOLDER_PREFIX, Kept, Outcome, ScratchRoot, SweepOptions, adopt, claim, lsof_open_files,
    release, sweep,
};

/// Environment variable the machine uses to declare its scratch root.
const ROOT_ENV: &str = "CASCADE_SCRATCH_ROOT";

#[derive(Parser)]
#[command(
    name = "hylla-build",
    about = "Per-worktree scratch build folders for worktrunk hooks"
)]
struct Cli {
    /// Scratch root holding the build folders; defaults to $CASCADE_SCRATCH_ROOT. An empty
    /// path, `/` and the home folder are refused.
    #[arg(long, global = true)]
    root: Option<Utf8PathBuf>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create or confirm the worktree's build folder and print `CARGO_TARGET_DIR=<folder>`.
    Claim {
        worktree: Utf8PathBuf,
        /// Mark the worktree's existing, unmarked build folder as its own instead of creating
        /// one, or confirm it is already this worktree's. Needs `--repo`, and refused unless git
        /// lists the worktree there, when another worktree owns the folder, or when `lsof +D`
        /// shows a file open in it. Its `-tauri` and `-mobile` siblings stay unmarked.
        #[arg(long, requires = "repo")]
        adopt: bool,
        /// The repository whose `git worktree list` must name the worktree (with `--adopt`).
        #[arg(long, requires = "adopt")]
        repo: Option<Utf8PathBuf>,
    },
    /// Delete the build folder of a worktree that is gone and that git no longer lists, with
    /// its `-tauri` and `-mobile` siblings. Refused whole, before any delete, when one is on the
    /// keep list, or when `lsof +D` shows a file open in one or cannot be run. A sibling whose
    /// delete fails leaves the build folder and its marker.
    Release {
        /// The worktree's full path as it was; a bare name is read from the current folder.
        worktree: Utf8PathBuf,
        /// Repository git is asked about (worktrunk's `{{ repo_path }}`).
        #[arg(long)]
        repo: Utf8PathBuf,
    },
    /// Delete every build folder at the root whose worktree is gone, and print one line per
    /// folder judged: deleted or kept, and why.
    ///
    /// Only direct children named `hylla-build-<worktree>` (or its `-tauri`/`-mobile` sibling)
    /// are judged. One is deleted only when no --repo lists a worktree of that name; its owner
    /// marker names no listed worktree and no worktree still on disk (or it has no marker); it is
    /// not on the keep list; and `lsof +D` shows no file open in it. If a check cannot be made,
    /// the folder is kept. An unreadable root entry is skipped with a note.
    Sweep {
        /// Only list what would be deleted, with sizes; delete nothing.
        #[arg(long)]
        dry_run: bool,
        /// Repository to ask git about; repeat for each repository that owns folders here.
        #[arg(long = "repo", required = true)]
        repos: Vec<Utf8PathBuf>,
        /// A folder name at the root never to delete, on top of the built-in keep list; repeat.
        #[arg(long = "keep")]
        keep: Vec<String>,
    },
}

fn declared_root(flag: Option<Utf8PathBuf>) -> anyhow::Result<Option<Utf8PathBuf>> {
    if flag.is_some() {
        return Ok(flag);
    }
    match std::env::var_os(ROOT_ENV) {
        None => Ok(None),
        Some(v) if v.is_empty() => Ok(None),
        Some(v) => Utf8PathBuf::from_path_buf(v.into())
            .map(Some)
            .map_err(|p| anyhow::anyhow!("{ROOT_ENV} is not valid UTF-8: {}", p.display())),
    }
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let root = ScratchRoot::open(declared_root(cli.root)?.as_deref())?;
    match cli.command {
        Cmd::Claim {
            worktree,
            adopt: false,
            ..
        } => {
            let made = claim(&root, &worktree)?;
            println!("CARGO_TARGET_DIR={}", made.folder);
        }
        Cmd::Claim {
            worktree,
            adopt: true,
            repo,
        } => {
            let repo = repo.context("--adopt needs --repo")?;
            let made = adopt(&root, &worktree, &repo, &lsof_open_files)?;
            println!("CARGO_TARGET_DIR={}", made.folder);
        }
        Cmd::Release { worktree, repo } => {
            let gone = release(&root, &worktree, &repo, &lsof_open_files)?;
            if gone.is_empty() {
                eprintln!("no build folder for {worktree}");
            }
            for folder in gone {
                println!("deleted {} {} bytes", folder.folder, folder.bytes);
            }
        }
        Cmd::Sweep {
            dry_run,
            repos,
            keep,
        } => {
            let opts = SweepOptions {
                repos: &repos,
                keep: &keep,
                dry_run,
            };
            let report = sweep(&root, &opts, &lsof_open_files).context("sweep")?;
            for note in &report.notes {
                eprintln!("note: {note}");
            }
            for folder in &report.folders {
                println!("{folder}");
            }
            if report.skipped > 0 {
                eprintln!(
                    "skipped {} root entries not named {FOLDER_PREFIX}<worktree>",
                    report.skipped
                );
            }
            let failed = report
                .folders
                .iter()
                .filter(|f| matches!(f.outcome, Outcome::Kept(Kept::DeleteFailed(_))))
                .count();
            if failed > 0 {
                bail!("{failed} build folders could not be deleted");
            }
        }
    }
    Ok(())
}
