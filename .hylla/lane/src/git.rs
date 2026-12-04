//! Git, run as `git -C <absolute path> <fixed argv>`, never through a shell.

use std::io::Write as _;
use std::process::{Command, Output, Stdio};
use std::time::Duration;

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

/// Tries of a fetch that lost a ref lock to another fetch of the same repository, and the pause
/// before each new try: two lane commands, or another session's git, fetch `origin` at once.
pub const FETCH_TRIES: u32 = 4;
pub const FETCH_PAUSE: Duration = Duration::from_secs(2);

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
    /// names a file, not a pattern. Git speaks English under the C locale, since the tool reads
    /// some of git's words (a held index lock, a merge not concluded) on any machine.
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(GIT);
        drop_redirects(&mut cmd);
        cmd.env_remove("LANGUAGE")
            .env("LC_ALL", "C")
            .env("GIT_LITERAL_PATHSPECS", "1")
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

    /// Runs `args` with `env` set too; a non-zero exit is an error. Returns stdout.
    pub fn run_env(&self, args: &[&str], env: &[(&str, &str)]) -> Result<String> {
        let out = self
            .command(args)
            .envs(env.iter().copied())
            .output()
            .map_err(|source| Error::Spawn {
                program: GIT.into(),
                source,
            })?;
        if !out.status.success() {
            return Err(failure(GIT, &self.dir, args, &out));
        }
        String::from_utf8(out.stdout).map_err(|_| Error::Parse {
            what: format!("git {}", args.join(" ")),
            detail: "output is not UTF-8".into(),
        })
    }

    /// Runs `args` with `input` on stdin; a non-zero exit is an error. Returns stdout.
    pub fn run_input(&self, args: &[&str], input: &str) -> Result<String> {
        let spawn = |source| Error::Spawn {
            program: GIT.into(),
            source,
        };
        let mut child = self
            .command(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(spawn)?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(input.as_bytes()).map_err(spawn)?;
        }
        let out = child.wait_with_output().map_err(spawn)?;
        if !out.status.success() {
            return Err(failure(GIT, &self.dir, args, &out));
        }
        String::from_utf8(out.stdout).map_err(|_| Error::Parse {
            what: format!("git {}", args.join(" ")),
            detail: "output is not UTF-8".into(),
        })
    }

    /// Fetches `remote` quietly. A fetch that another fetch of the same repository beat to a ref
    /// lock is run again, as [`retry_fetch`] says, with a pause of [`FETCH_PAUSE`] on the real
    /// clock, or of the step [`crate::machine::TEST_POLL_VAR`] names.
    pub fn fetch(&self, remote: &str) -> Result<()> {
        let pause = crate::machine::test_step().unwrap_or(FETCH_PAUSE);
        retry_fetch(
            || self.run(&["fetch", "--quiet", remote]).map(drop),
            || std::thread::sleep(pause),
            |line| println!("{line}"),
        )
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

/// Runs `once`, a fetch, again while git says another fetch held a ref lock, at most
/// [`FETCH_TRIES`] times, with a `pause` before each new try and one line through `say` for
/// each. The fetch is always run again, never judged done by the ref it wanted: the next fetch is
/// the cheap and honest check. Any other failure stands at once. After the last try the failure
/// keeps git's words and adds `after <FETCH_TRIES> tries`.
pub fn retry_fetch(
    mut once: impl FnMut() -> Result<()>,
    mut pause: impl FnMut(),
    mut say: impl FnMut(&str),
) -> Result<()> {
    let mut tried = 1;
    loop {
        let e = match once() {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        let Error::Command {
            program,
            args,
            code,
            detail,
        } = e
        else {
            return Err(e);
        };
        if !lost_ref_lock(&detail) {
            return Err(Error::Command {
                program,
                args,
                code,
                detail,
            });
        }
        if tried == FETCH_TRIES {
            return Err(Error::Command {
                program,
                args,
                code,
                detail: format!("{detail}; after {FETCH_TRIES} tries"),
            });
        }
        say(&format!(
            "{program} {args}: another fetch held a ref lock (try {tried} of {FETCH_TRIES}: {detail}); fetching again in {} s",
            FETCH_PAUSE.as_secs()
        ));
        tried += 1;
        pause();
    }
}

/// True when git's words say a fetch lost a lock to another git process: `cannot lock ref
/// '<ref>': is at <a> but expected <b>`, or `Unable to create '<path>.lock': File exists.`.
/// Git's `unable to update local ref` counts only beside one of these, since alone it also
/// names a full disk or a broken ref.
fn lost_ref_lock(detail: &str) -> bool {
    detail.contains("cannot lock ref")
        || (detail.contains("Unable to create")
            && detail.contains(".lock")
            && detail.contains("File exists"))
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

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;

    const LOST: &str =
        "error: cannot lock ref 'refs/remotes/origin/main': is at 2966302 but expected 91f972e";

    fn failed(detail: &str) -> Error {
        Error::Command {
            program: "git".into(),
            args: "-C /m fetch --quiet origin".into(),
            code: "1".into(),
            detail: detail.into(),
        }
    }

    #[test]
    fn a_fetch_that_lost_a_ref_lock_is_run_again_and_any_other_failure_stands() {
        let net = "fatal: unable to access 'https://github.com/o/r.git/': Could not resolve host: github.com";
        let held = "error: Unable to create '/r/refs/remotes/origin/main.lock': File exists.";
        let update = "error: unable to update local ref 'refs/remotes/origin/main'";
        // (case, each try's failure until one passes, the end of the error or None when it passes,
        // tries, pauses)
        let cases = [
            ("passes at once", vec![], None, 1, 0),
            ("one lost ref lock", vec![LOST], None, 2, 1),
            ("a lock file that exists", vec![held], None, 2, 1),
            (
                "three lost, the fourth passes",
                vec![LOST, LOST, held],
                None,
                4,
                3,
            ),
            (
                "lost on every try",
                vec![LOST, LOST, LOST, LOST],
                Some("is at 2966302 but expected 91f972e; after 4 tries"),
                4,
                3,
            ),
            (
                "a network error",
                vec![net],
                Some("Could not resolve host: github.com"),
                1,
                0,
            ),
            (
                "a ref not updated, with no lock named",
                vec![update],
                Some("unable to update local ref 'refs/remotes/origin/main'"),
                1,
                0,
            ),
        ];
        for (case, failures, want, tries, pauses) in cases {
            let tried = Cell::new(0);
            let paused = Cell::new(0);
            let said = RefCell::new(Vec::new());
            let got = retry_fetch(
                || {
                    let k = tried.get();
                    tried.set(k + 1);
                    match failures.get(k as usize) {
                        Some(detail) => Err(failed(detail)),
                        None => Ok(()),
                    }
                },
                || paused.set(paused.get() + 1),
                |line| said.borrow_mut().push(line.to_owned()),
            );
            match (got, want) {
                (Ok(()), None) => {}
                (Err(e), Some(end)) => {
                    let text = e.to_string();
                    assert!(
                        text.starts_with("git -C /m fetch --quiet origin failed (exit 1): "),
                        "{case}: {text}"
                    );
                    assert!(text.ends_with(end), "{case}: {text}");
                }
                (got, want) => panic!("{case}: got {got:?}, want {want:?}"),
            }
            assert_eq!(tried.get(), tries, "{case}");
            assert_eq!(paused.get(), pauses, "{case}");
            let said = said.into_inner();
            assert_eq!(said.len() as u32, pauses, "{case}: {said:?}");
            if let Some(first) = said.first() {
                assert!(
                    first.starts_with("git -C /m fetch --quiet origin: another fetch held a ref lock (try 1 of 4: error: ")
                        && first.ends_with("; fetching again in 2 s"),
                    "{case}: {first}"
                );
            }
        }
    }

    #[test]
    fn every_git_call_runs_in_the_c_locale_with_literal_pathspecs() {
        let cmd = Git::at(Utf8Path::new("/l")).command(&["status"]);
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        // (variable, the value the command gives it; None when it is removed)
        let cases = [
            ("LC_ALL", Some("C")),
            ("LANGUAGE", None),
            ("GIT_LITERAL_PATHSPECS", Some("1")),
            ("GIT_TERMINAL_PROMPT", Some("0")),
        ];
        for (var, want) in cases {
            let got = envs.iter().find(|(k, _)| k == var);
            assert_eq!(
                got.map(|(_, v)| v.as_deref()),
                Some(want),
                "{var}: {envs:?}"
            );
        }
    }

    #[test]
    fn a_failure_that_is_no_git_exit_is_not_run_again() {
        let tried = Cell::new(0);
        let got = retry_fetch(
            || {
                tried.set(tried.get() + 1);
                Err(Error::Failed(LOST.into()))
            },
            || panic!("no pause"),
            |_| panic!("no line"),
        );
        assert!(matches!(got, Err(Error::Failed(_))));
        assert_eq!(tried.get(), 1);
    }
}
