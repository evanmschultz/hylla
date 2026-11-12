//! The worktrees worktrunk (`wt`) knows for a repo. An agent starts only in one of them, so a
//! start can never name a folder nobody made as a worktree.

use std::path::Path;

use camino::Utf8PathBuf;
use serde::Deserialize;

use crate::error::LaunchError;

/// The program run when none is declared.
pub const DEFAULT_WT: &str = "wt";

/// One worktree worktrunk lists: its folder, resolved, and its branch when it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: Utf8PathBuf,
    pub branch: Option<String>,
}

#[derive(Deserialize)]
struct Listing {
    items: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    branch: Option<String>,
    worktree: Option<Folder>,
}

#[derive(Deserialize)]
struct Folder {
    path: String,
}

/// Runs `<program> list --format=json` in `repo` and returns every listed worktree, each folder
/// resolved. A failed run or output that does not parse refuses, naming the program.
pub fn list(program: &str, repo: &Path) -> Result<Vec<Worktree>, LaunchError> {
    let out = std::process::Command::new(program)
        .args(["list", "--format=json"])
        .current_dir(repo)
        .output()
        .map_err(|source| LaunchError::WorktrunkSpawn {
            program: program.to_owned(),
            source,
        })?;
    if !out.status.success() {
        return Err(LaunchError::WorktrunkFailed {
            program: program.to_owned(),
            code: out.status.code(),
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        });
    }
    parse(&out.stdout).map_err(|why| LaunchError::WorktrunkOutput {
        program: program.to_owned(),
        why,
    })
}

/// The worktrees in one `wt list --format=json` output. An entry with no folder is a branch
/// without a worktree, and is left out.
pub fn parse(stdout: &[u8]) -> Result<Vec<Worktree>, String> {
    let listing: Listing = serde_json::from_slice(stdout).map_err(|e| e.to_string())?;
    let mut found = Vec::new();
    for item in listing.items {
        let Some(folder) = item.worktree else {
            continue;
        };
        let path = match std::fs::canonicalize(&folder.path) {
            Ok(p) => Utf8PathBuf::from_path_buf(p)
                .map_err(|p| format!("{} is not UTF-8", p.display()))?,
            // A listed worktree whose folder is gone cannot be started in, so it is left out.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}", folder.path)),
        };
        found.push(Worktree {
            path,
            branch: item.branch,
        });
    }
    Ok(found)
}
