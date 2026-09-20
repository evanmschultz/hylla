//! `cargo xtask install-hooks [--uninstall]`: a pre-push shim in the clone's EFFECTIVE hooks dir.
//!
//! `core.hooksPath` is never written. Pointing it at `.githooks/` would silently disable every
//! hook already in the clone's hooks dir — a tool's post-commit, a contributor's own pre-push —
//! because git reads exactly one hooks dir. The shim instead lives beside them and runs the
//! tracked `.githooks/pre-push`, so the check still changes with the commit being pushed.
//! A foreign pre-push is kept as `pre-push.local` and run first; both must pass.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

/// Identifies the shim; a pre-push without it is someone else's and is never overwritten.
pub const MARKER: &str = "# hylla-xtask-pre-push-shim";
pub const HOOK: &str = "pre-push";
pub const PRESERVED: &str = "pre-push.local";
pub const TRACKED: &str = ".githooks/pre-push";

/// Byte-stable so a re-install over itself is a no-op rather than a rewrite.
pub const SHIM: &str = r#"#!/bin/sh
# hylla-xtask-pre-push-shim
# Installed by `cargo xtask install-hooks`; `cargo xtask install-hooks --uninstall` removes it and
# restores any pre-push it displaced. Runs that preserved hook (pre-push.local) first, then the
# repository's tracked .githooks/pre-push. Both read the same ref list on stdin; both must pass.
refs=$(mktemp "${TMPDIR:-/tmp}/hylla-pre-push.XXXXXX") || exit 1
trap 'rm -f "$refs"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
cat >"$refs" || exit 1
preserved="$(dirname "$0")/pre-push.local"
if [ -x "$preserved" ]; then
	"$preserved" "$@" <"$refs"
	rc=$?
	if [ "$rc" -ne 0 ]; then
		echo "pre-push: $preserved exited $rc" >&2
		exit "$rc"
	fi
fi
top=$(git rev-parse --show-toplevel) || exit 1
tracked="$top/.githooks/pre-push"
if [ ! -x "$tracked" ]; then
	echo "pre-push: $tracked is missing or not executable; run: cargo xtask install-hooks --uninstall" >&2
	exit 1
fi
"$tracked" "$@" <"$refs"
exit $?
"#;

/// A git invocation context. `env` lets tests isolate git from the host's global config.
pub struct Repo {
    pub root: PathBuf,
    pub env: Vec<(OsString, OsString)>,
}

impl Repo {
    pub fn new(root: &Path) -> Self {
        Repo {
            root: root.to_path_buf(),
            env: Vec::new(),
        }
    }

    fn git(&self, args: &[&str]) -> Result<Option<String>> {
        let mut c = Command::new("git");
        c.args(args).current_dir(&self.root);
        // A hook-inherited GIT_DIR would aim these reads at another worktree's gitdir.
        for v in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_COMMON_DIR",
            "GIT_INDEX_FILE",
        ] {
            c.env_remove(v);
        }
        c.envs(self.env.iter().map(|(k, v)| (k, v)));
        let out = c
            .output()
            .with_context(|| format!("failed to spawn `git {}`", args.join(" ")))?;
        Ok(out
            .status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()))
    }

    fn absolute(&self, p: &str) -> PathBuf {
        let p = PathBuf::from(p);
        if p.is_absolute() {
            p
        } else {
            self.root.join(p)
        }
    }
}

/// Where git reads hooks, and whether that came from a user's `core.hooksPath`.
#[derive(Debug, PartialEq, Eq)]
pub struct HooksDir {
    pub dir: PathBuf,
    pub from_hooks_path: Option<String>,
}

pub fn hooks_dir(repo: &Repo) -> Result<HooksDir> {
    // `--path` expands `~` the way git does when it runs hooks; relative values resolve against
    // the worktree top, where git runs them.
    if let Some(v) = repo.git(&["config", "--path", "--get", "core.hooksPath"])?
        && !v.is_empty()
    {
        return Ok(HooksDir {
            dir: repo.absolute(&v),
            from_hooks_path: Some(v),
        });
    }
    let Some(p) = repo.git(&["rev-parse", "--git-path", "hooks"])? else {
        bail!(
            "`git rev-parse --git-path hooks` failed in {}; is it a git checkout?",
            repo.root.display()
        );
    };
    Ok(HooksDir {
        dir: repo.absolute(&p),
        from_hooks_path: None,
    })
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn is_ours(hook: &Path) -> bool {
    std::fs::read_to_string(hook).is_ok_and(|s| s.lines().any(|l| l.trim() == MARKER))
}

#[cfg(unix)]
fn make_executable(p: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755))
        .with_context(|| format!("chmod 755 {}", p.display()))
}

#[cfg(not(unix))]
fn make_executable(_: &Path) -> Result<()> {
    Ok(())
}

/// Write-then-rename so an interrupted install never leaves a half-written hook git would run.
fn write_shim(hook: &Path) -> Result<()> {
    let tmp = hook.with_file_name(".pre-push.xtask-tmp");
    std::fs::write(&tmp, SHIM).with_context(|| format!("writing {}", tmp.display()))?;
    make_executable(&tmp)?;
    std::fs::rename(&tmp, hook)
        .with_context(|| format!("renaming {} to {}", tmp.display(), hook.display()))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Installed {
    Fresh,
    AlreadyCurrent,
    Refreshed,
    /// A foreign pre-push was moved to `pre-push.local` and is now run first.
    Chained,
}

pub fn install(repo: &Repo) -> Result<(HooksDir, Installed)> {
    let tracked = repo.root.join(TRACKED);
    if !tracked.is_file() {
        bail!("{} is missing", tracked.display());
    }
    // Git skips a non-executable hook with only a hint, which would silently disable the check.
    if !crate::ci_job::is_executable(&tracked) {
        bail!(
            "{} is not executable; git would skip it. Run: chmod +x {TRACKED}",
            tracked.display()
        );
    }
    let hd = hooks_dir(repo)?;
    if same_dir(&hd.dir, &repo.root.join(".githooks")) {
        bail!(
            "core.hooksPath points at the tracked .githooks/ (an older install-hooks set it), \
             which hides every hook in the clone's own hooks dir. Remove it, then re-run: \
             git config --local --unset core.hooksPath && cargo xtask install-hooks"
        );
    }
    std::fs::create_dir_all(&hd.dir).with_context(|| format!("creating {}", hd.dir.display()))?;
    let hook = hd.dir.join(HOOK);
    let preserved = hd.dir.join(PRESERVED);
    // symlink_metadata: a dangling symlink is still someone's hook and must be preserved.
    let exists = hook.symlink_metadata().is_ok();
    let outcome = if !exists {
        write_shim(&hook)?;
        Installed::Fresh
    } else if is_ours(&hook) {
        if std::fs::read_to_string(&hook).is_ok_and(|s| s == SHIM)
            && crate::ci_job::is_executable(&hook)
        {
            Installed::AlreadyCurrent
        } else {
            write_shim(&hook)?;
            Installed::Refreshed
        }
    } else {
        if preserved.symlink_metadata().is_ok() {
            bail!(
                "{} is not ours and {} already exists; moving one over the other would lose a \
                 hook. Merge them by hand, then re-run.",
                hook.display(),
                preserved.display()
            );
        }
        std::fs::rename(&hook, &preserved)
            .with_context(|| format!("renaming {} to {}", hook.display(), preserved.display()))?;
        if let Err(e) = write_shim(&hook) {
            // Put the user's hook back rather than leave the clone with no pre-push at all.
            if let Err(back) = std::fs::rename(&preserved, &hook) {
                bail!(
                    "{e:#}; and restoring {} failed: {back}",
                    preserved.display()
                );
            }
            return Err(e);
        }
        Installed::Chained
    };
    Ok((hd, outcome))
}

#[derive(Debug, PartialEq, Eq)]
pub enum Uninstalled {
    NotInstalled,
    /// A pre-push exists but is not ours; it is left alone.
    Foreign,
    Removed,
    Restored,
}

pub fn uninstall(repo: &Repo) -> Result<(HooksDir, Uninstalled)> {
    let hd = hooks_dir(repo)?;
    let hook = hd.dir.join(HOOK);
    let preserved = hd.dir.join(PRESERVED);
    if hook.symlink_metadata().is_err() {
        return Ok((hd, Uninstalled::NotInstalled));
    }
    if !is_ours(&hook) {
        return Ok((hd, Uninstalled::Foreign));
    }
    std::fs::remove_file(&hook).with_context(|| format!("removing {}", hook.display()))?;
    if preserved.symlink_metadata().is_ok() {
        std::fs::rename(&preserved, &hook)
            .with_context(|| format!("restoring {} to {}", preserved.display(), hook.display()))?;
        return Ok((hd, Uninstalled::Restored));
    }
    Ok((hd, Uninstalled::Removed))
}

/// Whether the shim git will actually run is ours and current. `Err` names what is wrong.
pub fn status(repo: &Repo) -> Result<PathBuf, String> {
    let hd = hooks_dir(repo).map_err(|e| format!("{e:#}"))?;
    let hook = hd.dir.join(HOOK);
    if !hook.exists() {
        return Err(format!("no pre-push hook in {}", hd.dir.display()));
    }
    if !is_ours(&hook) {
        return Err(format!("{} is not the xtask shim", hook.display()));
    }
    if !crate::ci_job::is_executable(&hook) {
        return Err(format!("{} is not executable", hook.display()));
    }
    if !std::fs::read_to_string(&hook).is_ok_and(|s| s == SHIM) {
        return Err(format!("{} is an older shim", hook.display()));
    }
    Ok(hook)
}

pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let repo = Repo::new(root);
    match args.first().map(String::as_str) {
        None => {
            let (hd, outcome) = install(&repo)?;
            report_dir(&hd);
            let hook = hd.dir.join(HOOK);
            match outcome {
                Installed::Fresh => println!("installed {}", hook.display()),
                Installed::AlreadyCurrent => {
                    println!("{} is already installed; nothing changed", hook.display())
                }
                Installed::Refreshed => println!("updated the shim at {}", hook.display()),
                Installed::Chained => println!(
                    "installed {}; your existing pre-push is now {} and runs first — both must \
                     pass",
                    hook.display(),
                    hd.dir.join(PRESERVED).display()
                ),
            }
            println!(
                "`git push` now runs {TRACKED} (`cargo xtask ci-job pre-push`): the selected CI \
                 jobs on a clean checkout of the pushed commit. `git push --no-verify` bypasses \
                 it; hosted CI does not. core.hooksPath was not changed."
            );
            Ok(())
        }
        Some("--uninstall") => {
            let (hd, outcome) = uninstall(&repo)?;
            report_dir(&hd);
            let hook = hd.dir.join(HOOK);
            match outcome {
                Uninstalled::NotInstalled => println!("no pre-push hook in {}", hd.dir.display()),
                Uninstalled::Foreign => {
                    println!("{} is not the xtask shim; left untouched", hook.display())
                }
                Uninstalled::Removed => println!("removed {}", hook.display()),
                Uninstalled::Restored => println!(
                    "removed the shim and restored your original {}",
                    hook.display()
                ),
            }
            Ok(())
        }
        Some(other) => bail!("install-hooks: unknown argument {other:?}; usage: [--uninstall]"),
    }
}

fn report_dir(hd: &HooksDir) {
    match &hd.from_hooks_path {
        Some(v) => println!(
            "core.hooksPath is set ({v}), so git reads hooks from {}; using that dir",
            hd.dir.display()
        ),
        None => println!("hooks dir: {}", hd.dir.display()),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::process::Stdio;

    use super::*;

    /// Git isolated from the host: a developer's global core.hooksPath or signing config would
    /// otherwise decide what these tests observe.
    fn isolated(root: &Path) -> Repo {
        Repo {
            root: root.to_path_buf(),
            env: vec![
                ("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()),
                ("GIT_CONFIG_NOSYSTEM".into(), "1".into()),
            ],
        }
    }

    fn g(repo: &Repo, args: &[&str]) -> String {
        let mut c = Command::new("git");
        c.args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&repo.root)
            .envs(repo.env.iter().map(|(k, v)| (k, v)));
        for v in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_COMMON_DIR",
            "GIT_INDEX_FILE",
        ] {
            c.env_remove(v);
        }
        let out = c.output().unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    fn script(path: &Path, body: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        make_executable(path).unwrap();
    }

    /// A repo whose tracked hook logs its stdin and args to `<log dir>/tracked` and exits with
    /// the code in `<log dir>/tracked.rc` (default 0).
    struct Fixture {
        _d: tempfile::TempDir,
        logs: tempfile::TempDir,
        repo: Repo,
    }

    fn fixture() -> Fixture {
        let d = tempfile::tempdir().unwrap();
        let logs = tempfile::tempdir().unwrap();
        let repo = isolated(d.path());
        g(&repo, &["init", "-q", "-b", "main"]);
        script(
            &d.path().join(TRACKED),
            &recorder(&logs.path().join("tracked")),
        );
        std::fs::write(d.path().join("a.txt"), "a").unwrap();
        g(&repo, &["add", "."]);
        g(&repo, &["commit", "-q", "-m", "one"]);
        Fixture { _d: d, logs, repo }
    }

    fn recorder(log: &Path) -> String {
        let l = log.display();
        format!(
            "echo \"args:$*\" > '{l}'\ncat >> '{l}'\nrc=0\n[ -f '{l}.rc' ] && rc=$(cat '{l}.rc')\nexit $rc"
        )
    }

    fn default_hooks(f: &Fixture) -> PathBuf {
        f.repo.root.join(".git/hooks")
    }

    /// Runs the installed hook the way git does: cwd at the worktree top, ref list on stdin.
    fn fire(f: &Fixture, dir: &Path, stdin: &str) -> i32 {
        let mut c = Command::new(dir.join(HOOK));
        c.args(["origin", "file:///remote"])
            .current_dir(&f.repo.root)
            .envs(f.repo.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped());
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(stdin.as_bytes())
            .unwrap();
        child.wait().unwrap().code().unwrap()
    }

    fn log(f: &Fixture, name: &str) -> Option<String> {
        std::fs::read_to_string(f.logs.path().join(name)).ok()
    }

    const REFS: &str = "refs/heads/main aaa refs/heads/main bbb\n";

    #[test]
    fn fresh_repo_gets_the_shim_and_git_push_runs_the_tracked_hook() {
        let f = fixture();
        let (hd, outcome) = install(&f.repo).unwrap();
        assert_eq!(outcome, Installed::Fresh);
        assert_eq!(hd.from_hooks_path, None);
        assert!(same_dir(&hd.dir, &default_hooks(&f)));
        assert_eq!(status(&f.repo).unwrap(), hd.dir.join(HOOK));
        assert_eq!(
            f.repo
                .git(&["config", "--get-all", "core.hooksPath"])
                .unwrap(),
            None,
            "install set core.hooksPath"
        );
        // A real push, so the shim is proven under git's own hook invocation.
        let remote = tempfile::tempdir().unwrap();
        let rrepo = isolated(remote.path());
        g(&rrepo, &["init", "-q", "--bare"]);
        let url = remote.path().to_string_lossy().into_owned();
        g(&f.repo, &["push", "-q", &url, "main"]);
        let seen = log(&f, "tracked").expect("tracked hook did not run on git push");
        let head = g(&f.repo, &["rev-parse", "HEAD"]);
        assert!(seen.contains(&head), "{seen}");
        assert!(seen.starts_with(&format!("args:{url} {url}")), "{seen}");
    }

    #[test]
    fn a_failing_tracked_hook_blocks_git_push() {
        let f = fixture();
        install(&f.repo).unwrap();
        std::fs::write(f.logs.path().join("tracked.rc"), "5").unwrap();
        assert_eq!(fire(&f, &default_hooks(&f), REFS), 5);
        let remote = tempfile::tempdir().unwrap();
        g(&isolated(remote.path()), &["init", "-q", "--bare"]);
        let out = Command::new("git")
            .args(["push", "-q", &remote.path().to_string_lossy(), "main"])
            .current_dir(&f.repo.root)
            .envs(f.repo.env.iter().map(|(k, v)| (k, v)))
            .output()
            .unwrap();
        assert!(!out.status.success(), "push succeeded past a failing hook");
    }

    #[test]
    fn a_foreign_pre_push_is_preserved_chained_first_and_exit_codes_propagate() {
        let f = fixture();
        let hooks = default_hooks(&f);
        script(&hooks.join(HOOK), &recorder(&f.logs.path().join("foreign")));
        let original = std::fs::read_to_string(hooks.join(HOOK)).unwrap();
        let (_, outcome) = install(&f.repo).unwrap();
        assert_eq!(outcome, Installed::Chained);
        assert_eq!(
            std::fs::read_to_string(hooks.join(PRESERVED)).unwrap(),
            original
        );
        assert!(crate::ci_job::is_executable(&hooks.join(PRESERVED)));

        // Both pass: both run and see the identical ref list and arguments.
        assert_eq!(fire(&f, &hooks, REFS), 0);
        let (a, b) = (log(&f, "foreign").unwrap(), log(&f, "tracked").unwrap());
        assert_eq!(a, b);
        assert_eq!(a, format!("args:origin file:///remote\n{REFS}"));

        // The foreign hook fails: its code is the push's, and the tracked hook never runs.
        std::fs::remove_file(f.logs.path().join("tracked")).unwrap();
        std::fs::write(f.logs.path().join("foreign.rc"), "7").unwrap();
        assert_eq!(fire(&f, &hooks, REFS), 7);
        assert!(log(&f, "tracked").is_none());

        // The foreign hook passes and the tracked one fails: the tracked code propagates.
        std::fs::write(f.logs.path().join("foreign.rc"), "0").unwrap();
        std::fs::write(f.logs.path().join("tracked.rc"), "3").unwrap();
        assert_eq!(fire(&f, &hooks, REFS), 3);
    }

    #[test]
    fn re_running_changes_nothing() {
        let f = fixture();
        let hooks = default_hooks(&f);
        script(&hooks.join(HOOK), "exit 0");
        install(&f.repo).unwrap();
        let snapshot = |p: &Path| {
            let mut v: Vec<(String, Vec<u8>)> = std::fs::read_dir(p)
                .unwrap()
                .map(|e| {
                    let e = e.unwrap();
                    (
                        e.file_name().to_string_lossy().into_owned(),
                        std::fs::read(e.path()).unwrap(),
                    )
                })
                .collect();
            v.sort();
            v
        };
        let before = snapshot(&hooks);
        let mtime = std::fs::metadata(hooks.join(HOOK))
            .unwrap()
            .modified()
            .unwrap();
        let (_, outcome) = install(&f.repo).unwrap();
        assert_eq!(outcome, Installed::AlreadyCurrent);
        assert_eq!(snapshot(&hooks), before);
        assert_eq!(
            std::fs::metadata(hooks.join(HOOK))
                .unwrap()
                .modified()
                .unwrap(),
            mtime
        );
    }

    #[test]
    fn an_older_shim_is_refreshed_without_touching_the_preserved_hook() {
        let f = fixture();
        let hooks = default_hooks(&f);
        script(&hooks.join(HOOK), "exit 0");
        install(&f.repo).unwrap();
        let preserved = std::fs::read(hooks.join(PRESERVED)).unwrap();
        std::fs::write(hooks.join(HOOK), format!("#!/bin/sh\n{MARKER}\nexit 0\n")).unwrap();
        assert!(status(&f.repo).unwrap_err().contains("older shim"));
        assert_eq!(install(&f.repo).unwrap().1, Installed::Refreshed);
        assert_eq!(std::fs::read_to_string(hooks.join(HOOK)).unwrap(), SHIM);
        assert_eq!(std::fs::read(hooks.join(PRESERVED)).unwrap(), preserved);
    }

    #[test]
    fn uninstall_restores_the_original_and_removes_a_lone_shim() {
        let f = fixture();
        let hooks = default_hooks(&f);
        script(&hooks.join(HOOK), "exit 9");
        let original = std::fs::read(hooks.join(HOOK)).unwrap();
        install(&f.repo).unwrap();
        assert_eq!(uninstall(&f.repo).unwrap().1, Uninstalled::Restored);
        assert_eq!(std::fs::read(hooks.join(HOOK)).unwrap(), original);
        assert!(crate::ci_job::is_executable(&hooks.join(HOOK)));
        assert!(!hooks.join(PRESERVED).exists());
        // The restored hook is foreign again: uninstall leaves it alone.
        assert_eq!(uninstall(&f.repo).unwrap().1, Uninstalled::Foreign);
        assert_eq!(std::fs::read(hooks.join(HOOK)).unwrap(), original);

        let f = fixture();
        install(&f.repo).unwrap();
        assert_eq!(uninstall(&f.repo).unwrap().1, Uninstalled::Removed);
        assert!(!default_hooks(&f).join(HOOK).exists());
        assert_eq!(uninstall(&f.repo).unwrap().1, Uninstalled::NotInstalled);
        assert!(status(&f.repo).is_err());
    }

    #[test]
    fn a_set_core_hooks_path_is_used_and_left_unchanged() {
        let f = fixture();
        g(&f.repo, &["config", "core.hooksPath", "myhooks"]);
        let (hd, outcome) = install(&f.repo).unwrap();
        assert_eq!(outcome, Installed::Fresh);
        assert_eq!(hd.from_hooks_path.as_deref(), Some("myhooks"));
        assert!(same_dir(&hd.dir, &f.repo.root.join("myhooks")));
        assert!(!default_hooks(&f).join(HOOK).exists());
        assert_eq!(
            g(&f.repo, &["config", "--get", "core.hooksPath"]),
            "myhooks"
        );
        // git itself runs the shim from that dir.
        let remote = tempfile::tempdir().unwrap();
        g(&isolated(remote.path()), &["init", "-q", "--bare"]);
        g(
            &f.repo,
            &["push", "-q", &remote.path().to_string_lossy(), "main"],
        );
        assert!(log(&f, "tracked").is_some());
    }

    #[test]
    fn a_hooks_path_at_the_tracked_dir_is_refused() {
        let f = fixture();
        g(&f.repo, &["config", "core.hooksPath", ".githooks"]);
        let tracked = std::fs::read(f.repo.root.join(TRACKED)).unwrap();
        let e = format!("{:#}", install(&f.repo).unwrap_err());
        assert!(
            e.contains("git config --local --unset core.hooksPath"),
            "{e}"
        );
        assert_eq!(std::fs::read(f.repo.root.join(TRACKED)).unwrap(), tracked);
    }

    #[test]
    fn a_taken_preserve_slot_is_refused_without_moving_anything() {
        let f = fixture();
        let hooks = default_hooks(&f);
        script(&hooks.join(HOOK), "exit 1");
        script(&hooks.join(PRESERVED), "exit 2");
        assert!(install(&f.repo).is_err());
        assert_eq!(
            std::fs::read_to_string(hooks.join(HOOK)).unwrap(),
            "#!/bin/sh\nexit 1\n"
        );
        assert_eq!(
            std::fs::read_to_string(hooks.join(PRESERVED)).unwrap(),
            "#!/bin/sh\nexit 2\n"
        );
    }

    #[test]
    fn a_missing_tracked_hook_is_refused() {
        let f = fixture();
        std::fs::remove_file(f.repo.root.join(TRACKED)).unwrap();
        assert!(install(&f.repo).is_err());
        assert!(!default_hooks(&f).join(HOOK).exists());
    }
}
