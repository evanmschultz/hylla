//! `hylla-build`: worktrunk hook commands for per-worktree scratch build folders.

use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail};
use camino::{Utf8Path, Utf8PathBuf};
use clap::{Parser, Subcommand};
use hylla_build_clean::basedirs::{self, BASEDIRS_ENV, CONFIG_ENV};
use hylla_build_clean::{
    Error, FOLDER_PREFIX, Kept, Outcome, ScratchRoot, SweepOptions, adopt, check_free, claim,
    lane_paths, lsof_open_files, release, released_lane_paths, resolve, sweep,
};

/// Environment variable the machine uses to declare its scratch root.
const ROOT_ENV: &str = "CASCADE_SCRATCH_ROOT";
/// How every pre-remove refusal starts, so the person sees the worktree is still there.
const STOPPED: &str = "wt remove stopped before removing anything";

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
    /// sccache's settings file, whose basedirs list claim and release keep; defaults to
    /// $SCCACHE_CONF, then to sccache's macOS default under the home folder.
    #[arg(long, global = true)]
    sccache_config: Option<PathBuf>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Read the owner of one direct child of the marked volume. Never change it.
    InspectOwner { folder: Utf8PathBuf },
    /// Create or confirm the worktree's build folder and print `CARGO_TARGET_DIR=<folder>`.
    /// Then add the worktree, the folder and its `-tauri` and `-mobile` siblings to sccache's
    /// basedirs list, and say what happened in one line on stderr; that step never fails the claim.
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
    /// delete fails leaves the build folder and its marker. After a release, the lane's paths
    /// leave sccache's basedirs list, except a sibling name that is a listed worktree's own
    /// folder; one line on stderr says what happened, and that step never fails the release.
    Release {
        /// The worktree's full path as it was; a bare name is read from the current folder.
        worktree: Utf8PathBuf,
        /// Repository git is asked about (worktrunk's `{{ repo_path }}`).
        #[arg(long)]
        repo: Utf8PathBuf,
    },
    /// Refuse, before worktrunk removes anything, while `lsof +D` shows a file open in the
    /// worktree's build folder or in a `-tauri` or `-mobile` sibling release would delete, or
    /// cannot be run. For worktrunk's pre-remove hook.
    CheckFree {
        /// The worktree's full path (worktrunk's `{{ worktree_path }}`).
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

/// The sccache settings file: the flag, then a non-empty $SCCACHE_CONF, then sccache's default.
fn sccache_config(flag: Option<PathBuf>) -> Option<PathBuf> {
    flag.or_else(|| {
        std::env::var_os(CONFIG_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    })
    .or_else(basedirs::default_path)
}

/// Adds or removes a lane's paths in sccache's basedirs list and says so in one stderr line.
/// stdout stays as the hook reads it, and no outcome here changes the exit code.
fn keep_basedirs(config: Option<&Path>, paths: &[Utf8PathBuf], adding: bool) {
    let Some(config) = config else {
        eprintln!("sccache: no settings file named and HOME is not set; basedirs not changed");
        return;
    };
    if std::env::var_os(BASEDIRS_ENV).is_some_and(|v| !v.is_empty()) {
        eprintln!(
            "sccache: {BASEDIRS_ENV} is set, so the server may not use the list in {}",
            config.display()
        );
    }
    let note = if adding {
        basedirs::add(config, paths)
    } else {
        basedirs::remove(config, paths)
    };
    eprintln!("{}", note.line(config));
}

/// The claimed lane's paths for sccache, or a stderr line when they cannot be named.
fn claimed_paths(worktree: &Utf8Path, folder: &Utf8Path) -> Option<Vec<Utf8PathBuf>> {
    match resolve(worktree) {
        Ok(worktree) => Some(lane_paths(&worktree, folder)),
        Err(e) => {
            eprintln!("sccache: {e}; basedirs not changed");
            None
        }
    }
}

/// The pre-remove check. Every refusal is one sentence that says the removal stopped first.
fn check_free_cmd(root: &ScratchRoot, worktree: &Utf8Path, repo: &Utf8Path) -> anyhow::Result<()> {
    match check_free(root, worktree, repo, &lsof_open_files) {
        Ok(notes) => {
            for note in notes {
                eprintln!("note: {note}");
            }
            Ok(())
        }
        Err(Error::InUse(folder, who)) => bail!(
            "{STOPPED}: {folder} has files open in it ({who}; `ps -p` with those pids names them); end that work and run wt remove again"
        ),
        Err(Error::OpenCheckFailed(folder, why)) => bail!(
            "{STOPPED}: {folder} could not be checked for open files ({why}); fix that and run wt remove again"
        ),
        Err(e) => bail!("{STOPPED}: {e}"),
    }
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let root =
        declared_root(cli.root).and_then(|declared| Ok(ScratchRoot::open(declared.as_deref())?));
    let root = match (root, &cli.command) {
        (Err(e), Cmd::CheckFree { .. }) => bail!("{STOPPED}: {e:#}"),
        (root, _) => root?,
    };
    let sccache = sccache_config(cli.sccache_config);
    match cli.command {
        Cmd::InspectOwner { folder } => {
            anyhow::ensure!(
                folder.parent() == Some(root.path()) && folder.canonicalize_utf8()? == folder,
                "not a canonical child of the marked volume"
            );
            println!(
                "{}",
                serde_json::to_string(&hylla_build_clean::read_owner(&folder)?)?
            );
        }
        Cmd::Claim {
            worktree,
            adopt: false,
            ..
        } => {
            let made = claim(&root, &worktree)?;
            println!("CARGO_TARGET_DIR={}", made.folder);
            if let Some(paths) = claimed_paths(&worktree, &made.folder) {
                keep_basedirs(sccache.as_deref(), &paths, true);
            }
        }
        Cmd::Claim {
            worktree,
            adopt: true,
            repo,
        } => {
            let repo = repo.context("--adopt needs --repo")?;
            let made = adopt(&root, &worktree, &repo, &lsof_open_files)?;
            println!("CARGO_TARGET_DIR={}", made.folder);
            if let Some(paths) = claimed_paths(&worktree, &made.folder) {
                keep_basedirs(sccache.as_deref(), &paths, true);
            }
        }
        Cmd::Release { worktree, repo } => {
            let gone = release(&root, &worktree, &repo, &lsof_open_files)?;
            if gone.is_empty() {
                eprintln!("no build folder for {worktree}");
            }
            for folder in gone {
                println!("deleted {} {} bytes", folder.folder, folder.bytes);
            }
            match released_lane_paths(&root, &worktree, &repo) {
                Ok(paths) => keep_basedirs(sccache.as_deref(), &paths, false),
                Err(e) => eprintln!("sccache: {e}; basedirs not changed"),
            }
        }
        Cmd::CheckFree { worktree, repo } => check_free_cmd(&root, &worktree, &repo)?,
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
