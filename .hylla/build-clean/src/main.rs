//! `hylla-build`: worktrunk hook commands for per-worktree scratch build folders.

use anyhow::{Context as _, bail};
use camino::Utf8PathBuf;
use clap::{Parser, Subcommand};
use hylla_build_clean::{ScratchRoot, SweepEntry, claim, release, sweep_dry_run};

/// Environment variable the machine uses to declare its scratch root.
const ROOT_ENV: &str = "CASCADE_SCRATCH_ROOT";

#[derive(Parser)]
#[command(
    name = "hylla-build",
    about = "Per-worktree scratch build folders for worktrunk hooks"
)]
struct Cli {
    /// Scratch root holding the build folders; defaults to $CASCADE_SCRATCH_ROOT.
    #[arg(long, global = true)]
    root: Option<Utf8PathBuf>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Create or confirm the worktree's build folder and print `CARGO_TARGET_DIR=<folder>`.
    Claim { worktree: Utf8PathBuf },
    /// Delete the build folder of a worktree that is gone and that git no longer lists.
    Release {
        worktree: Utf8PathBuf,
        /// Repository git is asked about (worktrunk's `{{ repo_path }}`).
        #[arg(long)]
        repo: Utf8PathBuf,
    },
    /// List folders whose worktree is gone or that have no owner marker.
    Sweep {
        /// Only list. A deleting sweep is not built: it needs the developer's yes.
        #[arg(long)]
        dry_run: bool,
        /// Repository to ask git about; repeat for each repository that owns folders here.
        #[arg(long = "repo", required = true)]
        repos: Vec<Utf8PathBuf>,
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
    if let Cmd::Sweep { dry_run: false, .. } = cli.command {
        bail!(
            "a deleting sweep is not built: deleting these folders needs the developer's yes; run with --dry-run"
        );
    }
    let root = ScratchRoot::open(declared_root(cli.root)?.as_deref())?;
    match cli.command {
        Cmd::Claim { worktree } => {
            let made = claim(&root, &worktree)?;
            println!("CARGO_TARGET_DIR={}", made.folder);
        }
        Cmd::Release { worktree, repo } => match release(&root, &worktree, &repo)? {
            Some(gone) => println!("deleted {} {} bytes", gone.folder, gone.bytes),
            None => eprintln!("no build folder for {worktree}"),
        },
        Cmd::Sweep { repos, .. } => {
            for entry in sweep_dry_run(&root, &repos).context("sweep --dry-run")? {
                match entry {
                    SweepEntry::Orphan {
                        folder,
                        worktree,
                        bytes,
                    } => println!("orphan {folder} {bytes} bytes (worktree {worktree} is gone)"),
                    SweepEntry::Unmarked { folder, bytes } => {
                        println!("unmarked {folder} {bytes} bytes")
                    }
                }
            }
        }
    }
    Ok(())
}
