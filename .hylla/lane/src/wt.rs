//! Worktrunk (`wt`), run as `wt -C <main checkout> <fixed argv>`, and the parts of its JSON
//! this tool reads. Each struct names only the fields read, so a new field in wt's output changes
//! nothing; a missing one fails loudly.

use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::git::{drop_redirects, failure};
use crate::machine::{BUILD_HOOK, WT};
use crate::{Error, Result};

/// Worktrunk, run from one worktree of the repository.
#[derive(Debug, Clone)]
pub struct Wt {
    dir: Utf8PathBuf,
}

impl Wt {
    pub fn at(dir: &Utf8Path) -> Self {
        Self {
            dir: dir.to_owned(),
        }
    }

    /// Runs `args` and parses stdout as JSON; a non-zero exit is an error.
    fn json<T: DeserializeOwned>(&self, args: &[&str]) -> Result<T> {
        let mut cmd = Command::new(WT);
        drop_redirects(&mut cmd);
        let out = cmd
            .arg("-C")
            .arg(self.dir.as_str())
            .args(args)
            .output()
            .map_err(|source| Error::Spawn {
                program: WT.into(),
                source,
            })?;
        if !out.status.success() {
            return Err(failure(WT, &self.dir, args, &out));
        }
        serde_json::from_slice(&out.stdout).map_err(|e| Error::Parse {
            what: format!("wt {}", args.join(" ")),
            detail: e.to_string(),
        })
    }

    pub fn list(&self) -> Result<List> {
        self.json(&["list", "--format", "json"])
    }

    pub fn approvals(&self) -> Result<Approvals> {
        self.json(&["config", "approvals", "list", "--format=json"])
    }

    /// Makes a new branch from `base` in a new worktree at worktrunk's path template.
    pub fn switch_create(&self, branch: &str, base: &str) -> Result<Switched> {
        self.json(&[
            "switch", "--create", branch, "--base", base, "--no-cd", "--yes", "--format", "json",
        ])
    }

    /// Copies the ignored files of `from`'s worktree into `to`'s; files already there are kept.
    /// `--require-include` makes a missing `.worktreeinclude` copy nothing, never every ignored file.
    pub fn copy_ignored(&self, from: &str, to: &str) -> Result<serde_json::Value> {
        self.json(&[
            "step",
            "copy-ignored",
            "--from",
            from,
            "--to",
            to,
            "--require-include",
            "--format",
            "json",
        ])
    }

    /// Runs the project's build-folder pre-start hook for the worktree this runs in, as `wt switch
    /// --create` runs it for a new lane. `--yes` because the caller checked the approvals first.
    pub fn build_hook(&self) -> Result<()> {
        let mut cmd = Command::new(WT);
        drop_redirects(&mut cmd);
        let args = ["hook", BUILD_HOOK[0], BUILD_HOOK[1], "--yes"];
        let out = cmd
            .arg("-C")
            .arg(self.dir.as_str())
            .args(args)
            .output()
            .map_err(|source| Error::Spawn {
                program: WT.into(),
                source,
            })?;
        if !out.status.success() {
            return Err(failure(WT, &self.dir, &args, &out));
        }
        Ok(())
    }

    /// Removes the worktree at `path` and waits for it. Never forces: worktrunk keeps a dirty
    /// worktree and an unmerged branch.
    pub fn remove(&self, path: &Utf8Path) -> Result<Vec<Removed>> {
        self.json(&[
            "remove",
            path.as_str(),
            "--foreground",
            "--yes",
            "--format",
            "json",
        ])
    }
}

/// `wt list --format json`.
#[derive(Debug, Deserialize)]
pub struct List {
    pub items: Vec<Item>,
}

#[derive(Debug, Deserialize)]
pub struct Item {
    pub branch: Option<String>,
    pub worktree: Option<WorktreeInfo>,
}

#[derive(Debug, Deserialize)]
pub struct WorktreeInfo {
    pub path: Utf8PathBuf,
    pub main: bool,
    pub detached: bool,
    pub changes: Changes,
}

#[derive(Debug, Deserialize)]
pub struct Changes {
    pub staged: bool,
    pub modified: bool,
    pub untracked: bool,
    pub renamed: bool,
    pub deleted: bool,
    pub conflicted: bool,
}

impl Changes {
    pub fn is_clean(&self) -> bool {
        !(self.staged
            || self.modified
            || self.untracked
            || self.renamed
            || self.deleted
            || self.conflicted)
    }
}

/// `wt config approvals list --format=json`.
#[derive(Debug, Deserialize)]
pub struct Approvals {
    pub state: String,
}

impl Approvals {
    /// Worktrunk runs the project's hooks unasked: they are approved, or there are none.
    pub fn hooks_may_run(&self) -> bool {
        self.state == "approved" || self.state == "no_commands"
    }

    pub fn has_hooks(&self) -> bool {
        self.state != "no_commands"
    }
}

/// `wt switch --create ... --format json`.
#[derive(Debug, Deserialize)]
pub struct Switched {
    pub path: Utf8PathBuf,
}

/// One entry of `wt remove ... --format json`.
#[derive(Debug, Deserialize)]
pub struct Removed {
    pub branch: Option<String>,
    pub path: Option<Utf8PathBuf>,
    pub branch_outcome: String,
}
