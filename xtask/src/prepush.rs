//! `cargo xtask ci-job pre-push`: the pre-push hook's body.
//!
//! The selected jobs run on a CLEAN checkout of exactly the commit being pushed — a temporary
//! detached git worktree — never on the working tree. An untracked file, an ignored build output
//! or an uncommitted edit would otherwise make the local run test a tree nobody pushes, and a
//! pass there says nothing about what CI will see. The checkout's own `xtask` runs the jobs, so a
//! push that changes the job definitions is judged by the definitions it pushes.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

/// Hook-inherited git variables that would point a child git at the PUSHING worktree's gitdir
/// or index instead of the clean checkout's.
const GIT_ENV: [&str; 5] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_PREFIX",
    "GIT_COMMON_DIR",
];

fn git_cmd(cwd: &Path) -> Command {
    let mut c = Command::new("git");
    c.current_dir(cwd);
    for v in GIT_ENV {
        c.env_remove(v);
    }
    c
}

/// Every spawn in this file names its cwd, because a spawn failure cannot say which half is
/// missing: a program that is not on PATH and a `current_dir` that does not exist both surface as
/// a bare `os error 2`.
fn git_out(cwd: &Path, args: &[&str]) -> Result<Option<String>> {
    let out = git_cmd(cwd).args(args).output().with_context(|| {
        format!(
            "failed to spawn `git {}` in {}",
            args.join(" "),
            cwd.display()
        )
    })?;
    Ok(out
        .status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned()))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Pushed {
    pub local_sha: String,
    pub remote_sha: String,
}

fn is_zero(sha: &str) -> bool {
    !sha.is_empty() && sha.bytes().all(|b| b == b'0')
}

/// git's pre-push stdin: `<local ref> <local sha> <remote ref> <remote sha>` per line. Deletions
/// (all-zero local sha) push nothing to test; a commit pushed to several refs is checked once.
pub fn parse_refs(input: &str) -> Result<Vec<Pushed>> {
    let mut out: Vec<Pushed> = Vec::new();
    for (i, line) in input.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let f: Vec<&str> = line.split_whitespace().collect();
        let [_, local, _, remote] = f[..] else {
            bail!(
                "pre-push input line {}: expected 4 fields, got {line:?}",
                i + 1
            );
        };
        if is_zero(local) || out.iter().any(|p| p.local_sha == local) {
            continue;
        }
        out.push(Pushed {
            local_sha: local.to_owned(),
            remote_sha: remote.to_owned(),
        });
    }
    Ok(out)
}

/// The change-set base for one pushed commit: its merge-base with what the remote holds, else
/// with `origin/main`. `None` when neither exists; the checkout then runs every job.
pub fn base_for(repo: &Path, p: &Pushed) -> Result<Option<String>> {
    if !is_zero(&p.remote_sha)
        && git_out(
            repo,
            &["cat-file", "-e", &format!("{}^{{commit}}", p.remote_sha)],
        )?
        .is_some()
        && let Some(b) = git_out(repo, &["merge-base", &p.remote_sha, &p.local_sha])?
    {
        return Ok(Some(b));
    }
    if git_out(repo, &["rev-parse", "--verify", "--quiet", "origin/main"])?.is_some() {
        return git_out(repo, &["merge-base", "origin/main", &p.local_sha]);
    }
    Ok(None)
}

/// The declared scratch root as `reap.py root` resolves it, or `None` when it refuses. `reap.py`
/// is the one reader of the declaration and its marker, so nothing here re-derives the path.
pub fn declared_scratch_root(root: &Path) -> Option<PathBuf> {
    let script = root.join(".claude/tools/reap.py");
    if script.is_file()
        && let Ok(out) = Command::new("python3")
            .arg("-B")
            .arg(&script)
            .arg("root")
            .current_dir(root)
            .output()
        && out.status.success()
    {
        let dir = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        if dir.is_absolute() && dir.is_dir() {
            return Some(dir);
        }
    }
    None
}

/// The declared scratch root when `reap.py` resolves one, else the system temp dir.
pub fn scratch_parent(root: &Path) -> PathBuf {
    declared_scratch_root(root).unwrap_or_else(std::env::temp_dir)
}

/// A detached worktree of one commit, removed on drop — on success, on error and on panic.
pub struct CleanCheckout {
    repo: PathBuf,
    path: PathBuf,
}

impl CleanCheckout {
    pub fn create(repo: &Path, sha: &str, parent: &Path) -> Result<Self> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let path = parent.join(format!(
            "ci-prepush-{}-{}-{nanos}",
            &sha[..sha.len().min(12)],
            std::process::id()
        ));
        let path_s = path.to_string_lossy().into_owned();
        let status = git_cmd(repo)
            .args(["worktree", "add", "--detach", "--quiet", &path_s, sha])
            .status()
            .with_context(|| format!("failed to spawn `git worktree add` in {}", repo.display()))?;
        // Constructed before the status check so a half-created worktree is still removed.
        let checkout = CleanCheckout {
            repo: repo.to_path_buf(),
            path,
        };
        if !status.success() {
            bail!("`git worktree add --detach {path_s} {sha}` exited with {status}");
        }
        Ok(checkout)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for CleanCheckout {
    fn drop(&mut self) {
        let p = self.path.to_string_lossy().into_owned();
        let removed = git_cmd(&self.repo)
            .args(["worktree", "remove", "--force", "--force", &p])
            .status()
            .is_ok_and(|s| s.success());
        if !removed
            && self.path.exists()
            && let Err(e) = std::fs::remove_dir_all(&self.path)
        {
            eprintln!("\x1b[31mpre-push: could not remove {p}: {e}\x1b[0m");
        }
        if git_cmd(&self.repo)
            .args(["worktree", "prune"])
            .status()
            .is_ok_and(|s| s.success())
        {
            println!("pre-push: removed clean checkout {p}");
        } else {
            eprintln!("\x1b[31mpre-push: `git worktree prune` failed; run it by hand\x1b[0m");
        }
    }
}

/// Runs `f` on a clean checkout of `sha`, removing the checkout whatever `f` returns.
pub fn with_clean_checkout<T>(
    repo: &Path,
    sha: &str,
    parent: &Path,
    f: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let checkout = CleanCheckout::create(repo, sha, parent)?;
    let result = f(checkout.path());
    drop(checkout);
    result
}

/// The checkout's own `ci-job changed --with-act`: the pushed commit judges itself.
///
/// It builds into the CALLER's target dir. The checkout path carries a fresh sha, pid and nanos
/// every push, so its own workspace units are cold regardless; what the shared dir buys is the
/// registry and toolchain artifacts already sitting there, and `with_sibling_target` landing the
/// Tauri suites in the standing `-mobile`/`-tauri` gate dirs rather than in cold siblings.
fn checkout_cargo(checkout: &Path, target: &Path, base: Option<&str>) -> Command {
    let mut c = Command::new("cargo");
    c.args(["xtask", "ci-job", "changed", "--with-act"])
        .current_dir(checkout)
        .env("CARGO_TARGET_DIR", target);
    if let Some(b) = base {
        c.args(["--base", b]);
    }
    for v in GIT_ENV {
        c.env_remove(v);
    }
    c
}

/// Setup the hosted jobs do in YAML, then the checkout's own `ci-job changed --with-act`.
/// Returns the tiers that could not be provisioned, so the final verdict can name them.
fn check_checkout(repo: &Path, checkout: &Path, base: Option<&str>) -> Result<Vec<String>> {
    // Every vitest project, not only app/: `frontend-unit` runs mobile/'s suite too.
    for project in crate::ci_job::VITEST_PROJECTS {
        let dir = checkout.join(project);
        if !dir.join("package.json").is_file() {
            continue;
        }
        println!("pre-push: pnpm install --frozen-lockfile ({project}/, clean checkout)");
        let s = Command::new("pnpm")
            .args(["install", "--frozen-lockfile", "--prefer-offline"])
            .current_dir(&dir)
            .status()
            .with_context(|| {
                format!("failed to spawn pnpm (corepack enable; {project}/package.json pins it)")
            })?;
        if !s.success() {
            bail!(
                "`pnpm install --frozen-lockfile` in the clean checkout's {project}/ exited with {s}"
            );
        }
    }
    // An undeclared target dir would be a fresh one inside the checkout: a cold build per push.
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo.join("target"));
    let c = checkout_cargo(checkout, &target, base);
    let (status, scan) = crate::act::run_scanning(c)
        .with_context(|| format!("failed to spawn cargo in {}", checkout.display()))?;
    if !status.success() {
        bail!("ci-job changed on the clean checkout exited with {status}");
    }
    Ok(scan.into_not_covered())
}

pub fn run(root: &Path) -> Result<()> {
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .context("reading the pre-push ref list from stdin")?;
    let pushes = parse_refs(&input)?;
    if pushes.is_empty() {
        println!("pre-push: only deletions; nothing to check");
        return Ok(());
    }
    let parent = scratch_parent(root);
    let mut failed = Vec::new();
    let mut not_covered: Vec<String> = Vec::new();
    for p in &pushes {
        let base = base_for(root, p)?;
        println!(
            "\npre-push: checking {} on a clean checkout under {} (base {})",
            p.local_sha,
            parent.display(),
            base.as_deref().unwrap_or("none: every job")
        );
        let r = with_clean_checkout(root, &p.local_sha, &parent, |dir| {
            check_checkout(root, dir, base.as_deref())
        });
        match r {
            Ok(skipped) => not_covered.extend(skipped),
            Err(e) => {
                eprintln!("\x1b[31mpre-push: {}: {e:#}\x1b[0m", p.local_sha);
                failed.push(p.local_sha.clone());
            }
        }
    }
    if failed.is_empty() {
        not_covered.sort();
        not_covered.dedup();
        if not_covered.is_empty() {
            println!("PRE_PUSH_RESULT: PASS");
        } else {
            println!(
                "PRE_PUSH_RESULT: PASS (NOT COVERED locally, hosted CI still judges them: {})",
                not_covered.join(", ")
            );
        }
        Ok(())
    } else {
        println!("PRE_PUSH_RESULT: FAIL ({})", failed.join(", "));
        bail!("pre-push checks failed for {}", failed.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const Z: &str = "0000000000000000000000000000000000000000";

    fn g(repo: &Path, args: &[&str]) -> String {
        let out = git_cmd(repo)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// A repo with one commit tracking `a.txt` and a `.gitignore` of `ign/`.
    fn repo() -> (tempfile::TempDir, String) {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        g(r, &["init", "-q"]);
        std::fs::write(r.join("a.txt"), "committed").unwrap();
        std::fs::write(r.join(".gitignore"), "ign/\n").unwrap();
        g(r, &["add", "a.txt", ".gitignore"]);
        g(r, &["commit", "-q", "-m", "one"]);
        let sha = g(r, &["rev-parse", "HEAD"]);
        (d, sha)
    }

    fn worktree_count(repo: &Path) -> usize {
        g(repo, &["worktree", "list", "--porcelain"])
            .lines()
            .filter(|l| l.starts_with("worktree "))
            .count()
    }

    #[test]
    fn parse_skips_deletions_and_duplicate_commits() {
        let a = "a".repeat(40);
        let b = "b".repeat(40);
        let input = format!(
            "refs/heads/x {a} refs/heads/x {Z}\nrefs/heads/y {a} refs/heads/y {b}\n\
             (delete) {Z} refs/heads/old {b}\n"
        );
        assert_eq!(
            parse_refs(&input).unwrap(),
            [Pushed {
                local_sha: a,
                remote_sha: Z.to_owned()
            }]
        );
        assert!(parse_refs("").unwrap().is_empty());
        assert!(parse_refs("too few fields\n").is_err());
    }

    #[test]
    fn the_checkout_holds_exactly_the_commit_and_nothing_local() {
        let (d, sha) = repo();
        let r = d.path();
        std::fs::write(r.join("a.txt"), "uncommitted edit").unwrap();
        std::fs::write(r.join("untracked.txt"), "x").unwrap();
        std::fs::create_dir(r.join("ign")).unwrap();
        std::fs::write(r.join("ign/out"), "x").unwrap();
        let parent = tempfile::tempdir().unwrap();
        let seen = with_clean_checkout(r, &sha, parent.path(), |dir| {
            assert!(dir.starts_with(parent.path()));
            Ok((
                std::fs::read_to_string(dir.join("a.txt"))?,
                dir.join("untracked.txt").exists(),
                dir.join("ign/out").exists(),
                dir.to_path_buf(),
            ))
        })
        .unwrap();
        assert_eq!(seen.0, "committed");
        assert!(!seen.1, "untracked file leaked into the checkout");
        assert!(!seen.2, "ignored file leaked into the checkout");
        assert!(!seen.3.exists(), "checkout left behind");
        assert_eq!(worktree_count(r), 1);
    }

    #[test]
    fn the_checkout_is_removed_when_the_check_fails() {
        let (d, sha) = repo();
        let parent = tempfile::tempdir().unwrap();
        let mut path = PathBuf::new();
        let err = with_clean_checkout(d.path(), &sha, parent.path(), |dir| -> Result<()> {
            path = dir.to_path_buf();
            std::fs::write(dir.join("build-output"), "x")?;
            bail!("a job failed")
        })
        .unwrap_err();
        assert_eq!(format!("{err}"), "a job failed");
        assert!(!path.as_os_str().is_empty() && !path.exists());
        assert_eq!(worktree_count(d.path()), 1);
    }

    #[test]
    fn the_checkout_is_removed_when_the_check_panics() {
        let (d, sha) = repo();
        let parent = tempfile::tempdir().unwrap();
        let r = d.path().to_path_buf();
        let p = parent.path().to_path_buf();
        let caught = std::panic::catch_unwind(move || {
            with_clean_checkout(&r, &sha, &p, |_| -> Result<()> { panic!("boom") })
        });
        assert!(caught.is_err());
        assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 0);
        assert_eq!(worktree_count(d.path()), 1);
    }

    #[test]
    fn an_unknown_commit_fails_and_leaves_nothing() {
        let (d, _) = repo();
        let parent = tempfile::tempdir().unwrap();
        assert!(CleanCheckout::create(d.path(), &"c".repeat(40), parent.path()).is_err());
        assert_eq!(std::fs::read_dir(parent.path()).unwrap().count(), 0);
        assert_eq!(worktree_count(d.path()), 1);
    }

    #[test]
    fn base_is_the_merge_base_with_the_remote_tip_else_none() {
        let (d, first) = repo();
        let r = d.path();
        std::fs::write(r.join("b.txt"), "two").unwrap();
        g(r, &["add", "b.txt"]);
        g(r, &["commit", "-q", "-m", "two"]);
        let second = g(r, &["rev-parse", "HEAD"]);
        let update = Pushed {
            local_sha: second.clone(),
            remote_sha: first.clone(),
        };
        assert_eq!(base_for(r, &update).unwrap(), Some(first));
        let new_branch = Pushed {
            local_sha: second,
            remote_sha: Z.to_owned(),
        };
        assert_eq!(base_for(r, &new_branch).unwrap(), None);
    }

    /// `os error 2` alone cannot be acted on: it is the same message for a missing program.
    #[test]
    fn a_repo_directory_that_does_not_exist_is_named_in_the_spawn_failure() {
        let d = tempfile::tempdir().unwrap();
        let gone = d.path().join("removed-clean-checkout");
        let p = Pushed {
            local_sha: "a".repeat(40),
            remote_sha: "b".repeat(40),
        };
        let err = format!("{:#}", base_for(&gone, &p).unwrap_err());
        assert!(err.contains(&gone.display().to_string()), "{err}");

        let Err(e) = CleanCheckout::create(&gone, &"a".repeat(40), d.path()) else {
            panic!("a checkout was minted from a repo that does not exist");
        };
        let err = format!("{e:#}");
        assert!(err.contains(&gone.display().to_string()), "{err}");
    }

    /// A target dir of its own would be cold on every push, and would push the Tauri suites off
    /// the standing gate dirs onto fresh ones — measured at tens of GiB.
    #[test]
    fn the_checkout_reuses_the_callers_target_dir() {
        let outer = Path::new("/gate-target");
        let c = checkout_cargo(Path::new("/checkout"), outer, Some("abc123"));
        let (_, target) = c
            .get_envs()
            .find(|(k, _)| *k == std::ffi::OsStr::new("CARGO_TARGET_DIR"))
            .expect("the checkout declares its target dir");
        let target = Path::new(target.expect("CARGO_TARGET_DIR is set, not cleared"));
        assert_eq!(target, outer);
        assert_eq!(c.get_current_dir(), Some(Path::new("/checkout")));
        let args: Vec<_> = c.get_args().collect();
        assert!(args.ends_with(&[
            std::ffi::OsStr::new("--base"),
            std::ffi::OsStr::new("abc123")
        ]));
    }

    #[test]
    fn scratch_parent_falls_back_to_the_temp_dir() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(scratch_parent(d.path()), std::env::temp_dir());
    }
}
