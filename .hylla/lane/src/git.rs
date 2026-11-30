//! Git, run as `git -C <absolute path> <fixed argv>`, never through a shell.

use std::process::{Command, Output};

use camino::{Utf8Path, Utf8PathBuf};

use crate::machine::GIT;
use crate::{Error, Result};

/// Variables that would point git at another repository than the one named with `-C`. A git
/// hook exports some of them, so a call made from inside one would hit the wrong repository.
pub const REDIRECTS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_COMMON_DIR",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_NAMESPACE",
];

/// Git in one worktree.
#[derive(Debug, Clone)]
pub struct Git {
    dir: Utf8PathBuf,
}

impl Git {
    pub fn at(dir: &Utf8Path) -> Self {
        Self {
            dir: dir.to_owned(),
        }
    }

    pub fn dir(&self) -> &Utf8Path {
        &self.dir
    }

    /// The command for `args`. Pathspecs are literal, so a caller's `:/`, `*` or `:(exclude)`
    /// names a file, not a pattern.
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(GIT);
        drop_redirects(&mut cmd);
        cmd.env("GIT_LITERAL_PATHSPECS", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .arg("-C")
            .arg(self.dir.as_str())
            .args(args);
        cmd
    }

    /// Runs `args` and hands back the output whatever the exit code.
    pub fn output(&self, args: &[&str]) -> Result<Output> {
        self.command(args).output().map_err(|source| Error::Spawn {
            program: GIT.into(),
            source,
        })
    }

    /// Runs `args`; a non-zero exit is an error. Returns stdout.
    pub fn run(&self, args: &[&str]) -> Result<String> {
        let out = self.output(args)?;
        if !out.status.success() {
            return Err(failure(GIT, &self.dir, args, &out));
        }
        String::from_utf8(out.stdout).map_err(|_| Error::Parse {
            what: format!("git {}", args.join(" ")),
            detail: "output is not UTF-8".into(),
        })
    }

    /// Runs `args`; exit 0 is true and exit 1 is false. Any other exit is an error.
    pub fn test(&self, args: &[&str]) -> Result<bool> {
        let out = self.output(args)?;
        match out.status.code() {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(failure(GIT, &self.dir, args, &out)),
        }
    }

    /// The lines of a `-z` listing.
    pub fn run_z(&self, args: &[&str]) -> Result<Vec<String>> {
        Ok(self
            .run(args)?
            .split('\0')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect())
    }

    pub fn head(&self) -> Result<String> {
        Ok(self
            .run(&["rev-parse", "--verify", "HEAD"])?
            .trim()
            .to_owned())
    }

    /// The branch checked out here, or `None` on a detached HEAD.
    pub fn branch(&self) -> Result<Option<String>> {
        let out = self.output(&["symbolic-ref", "-q", "--short", "HEAD"])?;
        match out.status.code() {
            Some(0) => Ok(Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())),
            Some(1) => Ok(None),
            _ => Err(failure(GIT, &self.dir, &["symbolic-ref"], &out)),
        }
    }

    /// The worktree's own git folder, where an operation in progress leaves its files.
    pub fn git_dir(&self) -> Result<Utf8PathBuf> {
        Ok(Utf8PathBuf::from(
            self.run(&["rev-parse", "--absolute-git-dir"])?.trim(),
        ))
    }

    /// The operation in progress here, if any: a merge, cherry-pick, revert, rebase or bisect.
    pub fn operation(&self) -> Result<Option<&'static str>> {
        let dir = self.git_dir()?;
        let marks = [
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
            ("rebase-merge", "rebase"),
            ("rebase-apply", "rebase"),
            ("BISECT_LOG", "bisect"),
        ];
        Ok(marks
            .into_iter()
            .find(|(file, _)| dir.join(file).exists())
            .map(|(_, op)| op))
    }

    /// True when the worktree has no change. `untracked` says whether untracked files count.
    pub fn is_clean(&self, untracked: bool) -> Result<bool> {
        let mode = if untracked {
            "--untracked-files=normal"
        } else {
            "--untracked-files=no"
        };
        Ok(self
            .run(&[
                "status",
                "--porcelain=v1",
                "-z",
                "--ignore-submodules=none",
                mode,
            ])?
            .is_empty())
    }

    /// True when some local branch or remote-tracking branch reaches HEAD, so moving HEAD away
    /// loses no commit.
    pub fn head_is_reachable(&self) -> Result<bool> {
        let refs = self.run(&[
            "for-each-ref",
            "--contains",
            "HEAD",
            "--format=%(refname)",
            "refs/heads",
            "refs/remotes",
        ])?;
        Ok(!refs.trim().is_empty())
    }

    /// True when `ancestor` is reachable from `descendant`.
    pub fn is_ancestor(&self, ancestor: &str, descendant: &str) -> Result<bool> {
        self.test(&["merge-base", "--is-ancestor", ancestor, descendant])
    }

    pub fn branch_exists(&self, branch: &str) -> Result<bool> {
        let full = format!("refs/heads/{branch}");
        self.test(&["show-ref", "--verify", "--quiet", &full])
    }
}

/// Removes the variables that point git elsewhere. Worktrunk and lsof get this too: worktrunk
/// runs git itself.
pub fn drop_redirects(cmd: &mut Command) {
    for var in REDIRECTS {
        cmd.env_remove(var);
    }
}

/// A command's failure, with its last stderr lines.
pub fn failure(program: &str, dir: &Utf8Path, args: &[&str], out: &Output) -> Error {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stdout = String::from_utf8_lossy(&out.stdout);
    let text = if stderr.trim().is_empty() {
        stdout
    } else {
        stderr
    };
    let tail: Vec<&str> = text.trim().lines().rev().take(6).collect();
    Error::Command {
        program: program.into(),
        args: format!("-C {dir} {}", args.join(" ")),
        code: out
            .status
            .code()
            .map_or_else(|| "signal".into(), |c| c.to_string()),
        detail: tail.into_iter().rev().collect::<Vec<_>>().join(" | "),
    }
}
