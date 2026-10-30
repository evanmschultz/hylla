//! `cargo xtask ci-job pre-push`: the pre-push hook's body.
//!
//! The selected jobs run on a CLEAN checkout of exactly the commit being pushed — a detached git
//! worktree — never on the working tree. An untracked file, an ignored build output or an
//! uncommitted edit would otherwise make the local run test a tree nobody pushes, and a pass
//! there says nothing about what CI will see. The checkout's own `xtask` runs the jobs, so a push
//! that changes the job definitions is judged by the definitions it pushes.
//!
//! The checkout is ONE reused directory ([`REUSED_DIR`]), moved to each pushed commit, so only the
//! crates a push changed rebuild; a push that finds it in use takes a temporary one instead.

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

/// Report-only callers may omit scratch measurements when the declaration refuses.
pub fn declared_scratch_root(root: &Path) -> Option<PathBuf> {
    scratch_parent(root).ok()
}

/// A push must not create checkout or build state outside declared scratch.
pub fn scratch_parent(root: &Path) -> Result<PathBuf> {
    let script = root.join(crate::act::REAP_TOOL);
    if !script.is_file() {
        bail!("scratch resolver is missing: {}", script.display());
    }
    crate::act::target_lock_dir(Path::new("python3"), root)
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

/// The pre-push hook's reused checkout, under the scratch parent: `checkout/` is a detached
/// worktree moved to each pushed commit, and `target` — plus the `-tauri`/`-mobile` siblings the
/// Tauri suites derive from it — its own cargo build dirs.
///
/// WHY one reused checkout: cargo judges our crates fresh by file mtimes, and a new checkout gives
/// every file a new one, so every push rebuilt the whole workspace, on the host and in act.
/// `git checkout` rewrites only the files that differ, so an unchanged crate keeps its build.
///
/// WHY its own target dirs: that mtime comparison is sound only between builds of ONE checkout.
/// In the pusher's target dir, this checkout's unchanged files are older than the pusher's own
/// builds, so an uncommitted edit built there would pass here.
///
/// WHY a `hylla-` name: `reap.py sweep` reclaims an idle `hylla-*` dir under the scratch root and
/// keeps one whose [`LEASE_FILE`] names a live pid, so the push leases it for its duration and the
/// sweep reclaims it once pushes stop. Cargo has no target GC, so without that it only grows.
pub const REUSED_DIR: &str = "hylla-prepush";
/// Held while a push uses [`REUSED_DIR`]. A push that finds it held takes a temporary checkout
/// rather than wait: that is correct, only colder. A file beside the dir, never inside it: the
/// sweep removes only directories, and a lock deleted while held lets a second push lock a new
/// file beside the holder.
pub const REUSED_LOCK: &str = "hylla-prepush.lock";
/// The worktree inside [`REUSED_DIR`].
const CHECKOUT: &str = "checkout";
/// `reap.py`'s lease: a dir holding one that names a live pid is kept by every deleting path.
pub const LEASE_FILE: &str = ".hylla-lease";

pub struct ReusedCheckout {
    _lock: std::fs::File,
    dir: PathBuf,
}

impl ReusedCheckout {
    /// `None` when another push holds it.
    pub fn take(parent: &Path) -> Result<Option<Self>> {
        let dir = parent.join(REUSED_DIR);
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let p = parent.join(REUSED_LOCK);
        let f = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&p)
            .with_context(|| format!("opening {}", p.display()))?;
        match f.try_lock() {
            Ok(()) => {
                let lease = dir.join(LEASE_FILE);
                std::fs::write(&lease, format!("lease pid={}\n", std::process::id()))
                    .with_context(|| format!("writing {}", lease.display()))?;
                Ok(Some(ReusedCheckout { _lock: f, dir }))
            }
            Err(std::fs::TryLockError::WouldBlock) => Ok(None),
            Err(std::fs::TryLockError::Error(e)) => {
                Err(e).with_context(|| format!("locking {}", p.display()))
            }
        }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(CHECKOUT)
    }

    pub fn target(&self) -> PathBuf {
        self.dir.join("target")
    }

    /// Moves the checkout to exactly `sha`, with nothing untracked or ignored left in it, and
    /// proves it: HEAD is `sha` and `git status` lists nothing, ignored files included.
    ///
    /// A directory that is not a worktree (a crash mid-create, a hand edit), or one git cannot
    /// move (a stale `index.lock` from a killed push), is replaced: one cold build, never a push
    /// that falls back forever. One that is a worktree of ANOTHER repository is refused, never
    /// removed: that clone's pushes use it.
    pub fn update(&self, repo: &Path, sha: &str) -> Result<()> {
        let co = self.path();
        let co_s = co.to_string_lossy().into_owned();
        if co.join(".git").is_file() {
            let common = |dir: &Path| -> Result<Option<PathBuf>> {
                Ok(git_out(
                    dir,
                    &["rev-parse", "--path-format=absolute", "--git-common-dir"],
                )?
                .and_then(|p| Path::new(&p).canonicalize().ok()))
            };
            let ours = common(repo)?
                .with_context(|| format!("{} is not a git repository", repo.display()))?;
            match common(&co)? {
                Some(theirs) if theirs != ours => {
                    bail!("{co_s} is a checkout of another repository")
                }
                Some(_) => {
                    let moved = git_ok(&co, &["checkout", "--force", "--detach", "--quiet", sha])
                        .and_then(|()| git_ok(&co, &["clean", "-ffdxq"]))
                        .and_then(|()| self.verify(sha));
                    match moved {
                        Ok(()) => return Ok(()),
                        Err(e) => eprintln!(
                            "\x1b[33mpre-push: {e:#}; replacing {co_s}, so this push builds \
                             every crate of ours\x1b[0m"
                        ),
                    }
                }
                None => {}
            }
        }
        if co.exists() {
            let removed = git_cmd(repo)
                .args(["worktree", "remove", "--force", "--force", &co_s])
                .status()
                .is_ok_and(|s| s.success());
            if !removed {
                std::fs::remove_dir_all(&co).with_context(|| format!("removing {co_s}"))?;
            }
        }
        git_ok(repo, &["worktree", "prune"])?;
        git_ok(
            repo,
            &["worktree", "add", "--detach", "--quiet", &co_s, sha],
        )?;
        self.verify(sha)
    }

    fn verify(&self, sha: &str) -> Result<()> {
        let co = self.path();
        let head = git_out(&co, &["rev-parse", "HEAD"])?;
        if head.as_deref() != Some(sha) {
            bail!("{} is at {head:?}, not {sha}", co.display());
        }
        let left = git_out(
            &co,
            &[
                "status",
                "--porcelain",
                "--ignored",
                "--untracked-files=all",
            ],
        )?
        .with_context(|| format!("`git status` failed in {}", co.display()))?;
        if !left.is_empty() {
            bail!("{} still holds files not in {sha}:\n{left}", co.display());
        }
        Ok(())
    }
}

/// Removed while the lock is still held (fields drop after this), so the sweep never sees the dir
/// unleased while a push uses it. A killed push leaves the lease naming a dead pid, which the
/// sweep reads as no lease.
impl Drop for ReusedCheckout {
    fn drop(&mut self) {
        let lease = self.dir.join(LEASE_FILE);
        if let Err(e) = std::fs::remove_file(&lease)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!(
                "\x1b[31mpre-push: could not remove {}: {e}\x1b[0m",
                lease.display()
            );
        }
    }
}

/// Whether `root` is the reused checkout under `scratch` AND a push holds it now: the one checkout
/// whose files only git moves while an act job reads them, so the one whose build act may keep.
///
/// "Held" is read by trying the lock: a run that takes it is no push's, and lets it go at once.
/// Anything this cannot open or resolve is an error, which the caller treats as `false`.
pub fn reused_checkout_in_use(scratch: &Path, root: &Path) -> Result<bool> {
    let reused = scratch.join(REUSED_DIR).join(CHECKOUT);
    let Ok(reused) = reused.canonicalize() else {
        return Ok(false);
    };
    let here = root
        .canonicalize()
        .with_context(|| format!("resolving {}", root.display()))?;
    if here != reused {
        return Ok(false);
    }
    let p = scratch.join(REUSED_LOCK);
    let f = match std::fs::File::open(&p) {
        Ok(f) => f,
        // No push has ever locked it, so none holds it.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e).with_context(|| format!("opening {}", p.display())),
    };
    match f.try_lock() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(std::fs::TryLockError::Error(e)) => {
            Err(e).with_context(|| format!("locking {}", p.display()))
        }
    }
}

fn git_ok(cwd: &Path, args: &[&str]) -> Result<()> {
    let s = git_cmd(cwd).args(args).status().with_context(|| {
        format!(
            "failed to spawn `git {}` in {}",
            args.join(" "),
            cwd.display()
        )
    })?;
    if !s.success() {
        bail!(
            "`git {}` in {} exited with {s}",
            args.join(" "),
            cwd.display()
        );
    }
    Ok(())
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

/// The checkout's own `ci-job changed --with-act`: the pushed commit judges itself, building into
/// `target` (and, through `with_sibling_target`, its `-tauri`/`-mobile` siblings).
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
fn check_checkout(checkout: &Path, target: &Path, base: Option<&str>) -> Result<Vec<String>> {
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
    let c = checkout_cargo(checkout, target, base);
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
    run_input(root, &input)
}

fn run_input(root: &Path, input: &str) -> Result<()> {
    let pushes = parse_refs(input)?;
    if pushes.is_empty() {
        println!("pre-push: only deletions; nothing to check");
        return Ok(());
    }
    let parent = scratch_parent(root)?;
    let reused = match ReusedCheckout::take(&parent) {
        Ok(Some(r)) => Some(r),
        Ok(None) => {
            println!(
                "pre-push: another push is using {}; this one takes a temporary checkout, which \
                 rebuilds every crate of ours",
                parent.join(REUSED_DIR).display()
            );
            None
        }
        Err(e) => {
            eprintln!("\x1b[31mpre-push: {e:#}; taking a temporary checkout\x1b[0m");
            None
        }
    };
    // A temporary checkout's files are all newer than any build, so the pusher's target dir
    // rebuilds every crate of ours and cannot hand it a stale one. Undeclared, it would be a
    // fresh dir inside the checkout: a cold build of everything per push.
    let caller_target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("target"));
    let (failed, mut not_covered) = check_pushes(
        root,
        &parent,
        &pushes,
        reused.as_ref(),
        &caller_target,
        check_checkout,
    )?;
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

/// Checks each pushed commit with `check(checkout, target, base)`: on `reused` when there is one
/// and it moves, in ITS OWN target dir; otherwise on a temporary checkout, in `caller_target`.
/// Returns the commits that failed and the tiers nobody judged.
fn check_pushes(
    root: &Path,
    parent: &Path,
    pushes: &[Pushed],
    reused: Option<&ReusedCheckout>,
    caller_target: &Path,
    mut check: impl FnMut(&Path, &Path, Option<&str>) -> Result<Vec<String>>,
) -> Result<(Vec<String>, Vec<String>)> {
    let mut failed = Vec::new();
    let mut not_covered: Vec<String> = Vec::new();
    for p in pushes {
        let base = base_for(root, p)?;
        let base_s = base.as_deref().unwrap_or("none: every job");
        let on_reused = reused.and_then(|c| match c.update(root, &p.local_sha) {
            Ok(()) => {
                println!(
                    "\npre-push: checking {} on the reused checkout {} (base {base_s})",
                    p.local_sha,
                    c.path().display(),
                );
                Some(check(&c.path(), &c.target(), base.as_deref()))
            }
            Err(e) => {
                eprintln!(
                    "\x1b[31mpre-push: could not move {} to {}: {e:#}\x1b[0m",
                    c.path().display(),
                    p.local_sha
                );
                None
            }
        });
        let r = match on_reused {
            Some(r) => r,
            None => {
                println!(
                    "\npre-push: checking {} on a temporary checkout under {} (base {base_s})",
                    p.local_sha,
                    parent.display(),
                );
                with_clean_checkout(root, &p.local_sha, parent, |dir| {
                    check(dir, caller_target, base.as_deref())
                })
            }
        };
        match r {
            Ok(skipped) => not_covered.extend(skipped),
            Err(e) => {
                eprintln!("\x1b[31mpre-push: {}: {e:#}\x1b[0m", p.local_sha);
                failed.push(p.local_sha.clone());
            }
        }
    }
    Ok((failed, not_covered))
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

    /// The checkout's cargo builds exactly where it is told to, in the checkout.
    #[test]
    fn the_checkout_builds_into_the_target_dir_it_is_handed() {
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

    fn mtime(p: &Path) -> std::time::SystemTime {
        std::fs::metadata(p).unwrap().modified().unwrap()
    }

    /// The whole point of reusing the checkout: moving it to the next commit rewrites only the
    /// files that differ, so an unchanged file keeps its mtime and cargo keeps its build — while
    /// the checkout still holds exactly the commit, with every local file gone.
    #[test]
    fn the_reused_checkout_moves_to_each_commit_keeping_unchanged_files_untouched() {
        let (d, first) = repo();
        let r = d.path();
        std::fs::write(r.join("b.txt"), "one").unwrap();
        g(r, &["add", "b.txt"]);
        g(r, &["commit", "-q", "-m", "b one"]);
        let second = g(r, &["rev-parse", "HEAD"]);
        std::fs::write(r.join("b.txt"), "two").unwrap();
        g(r, &["commit", "-q", "-am", "b two"]);
        let third = g(r, &["rev-parse", "HEAD"]);

        let parent = tempfile::tempdir().unwrap();
        let c = ReusedCheckout::take(parent.path()).unwrap().unwrap();
        c.update(r, &second).unwrap();
        let co = c.path();
        assert!(co.starts_with(parent.path().join(REUSED_DIR)));
        assert_eq!(std::fs::read_to_string(co.join("b.txt")).unwrap(), "one");
        // Recorded, never set: git rewrites a file whose stat no longer matches its index entry,
        // so an mtime moved by hand would be undone and prove nothing.
        let (a0, b0) = (mtime(&co.join("a.txt")), mtime(&co.join("b.txt")));
        std::fs::write(co.join("untracked.txt"), "x").unwrap();
        std::fs::create_dir(co.join("ign")).unwrap();
        std::fs::write(co.join("ign/out"), "x").unwrap();

        c.update(r, &third).unwrap();
        assert_eq!(c.path(), co, "the checkout must be the same directory");
        assert_eq!(
            mtime(&co.join("a.txt")),
            a0,
            "an unchanged file was rewritten"
        );
        assert!(
            mtime(&co.join("b.txt")) > b0,
            "a changed file kept its old mtime"
        );
        assert_eq!(std::fs::read_to_string(co.join("b.txt")).unwrap(), "two");
        assert!(!co.join("untracked.txt").exists());
        assert!(!co.join("ign").exists());
        assert_eq!(g(&co, &["rev-parse", "HEAD"]), third);

        // Back to an older commit: the file that differs is rewritten, never left as it was.
        c.update(r, &first).unwrap();
        assert!(!co.join("b.txt").exists());
        assert_eq!(
            worktree_count(r),
            2,
            "one reused checkout, never one per push"
        );
    }

    const HOLDER_ENV: &str = "XTASK_TEST_REUSED_HOLDER_DIR";
    const HOLDER_TOOK: &str = "HOLDER took the reused checkout";

    /// The first push of [`a_reused_checkout_in_use_is_not_handed_to_a_second_push`]: takes the
    /// checkout, says so, and holds it until it is killed.
    #[test]
    #[ignore = "run only by a_reused_checkout_in_use_is_not_handed_to_a_second_push"]
    fn reused_checkout_holder() {
        let Ok(dir) = std::env::var(HOLDER_ENV) else {
            return;
        };
        let held = ReusedCheckout::take(Path::new(&dir)).unwrap();
        assert!(
            held.is_some(),
            "the holder found the checkout already taken"
        );
        println!("{HOLDER_TOOK}");
        std::io::Write::flush(&mut std::io::stdout()).unwrap();
        loop {
            std::thread::park();
        }
    }

    /// Kills and reaps the holder however the test ends, so a failed assertion leaks no process.
    struct Holder(std::process::Child);

    impl Drop for Holder {
        fn drop(&mut self) {
            // Already reaped when the test ended it; a second kill then has nothing to find.
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A second push while one holds the checkout does not share it; once that push is over, the
    /// next one takes it.
    ///
    /// WHY the first push is its own process, ended by a kill: a lock dropped HERE can read as
    /// held for a moment afterwards. A sibling test's spawn copies every descriptor of this
    /// process, close-on-exec ones included, and the lock stays until that child execs. Measured:
    /// 1933 of 20000 locks read held right after their drop while 4 threads spawned, 0 of 20000
    /// with none. A process that has been reaped holds nothing. A kill, not a closed stdin: on
    /// macOS a pipe gets close-on-exec only after it is made, so a sibling's child can keep its
    /// write end open, and the holder would wait on an EOF that child withholds.
    #[test]
    fn a_reused_checkout_in_use_is_not_handed_to_a_second_push() {
        use std::io::BufRead;
        let parent = tempfile::tempdir().unwrap();
        let mut first = Holder(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "prepush::tests::reused_checkout_holder",
                    "--exact",
                    "--ignored",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env(HOLDER_ENV, parent.path())
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
        let mut out = std::io::BufReader::new(first.0.stdout.take().unwrap());
        let mut took = false;
        let mut line = String::new();
        while out.read_line(&mut line).unwrap() > 0 {
            // libtest prints `test <name> ... ` before a single-threaded test runs, on the line
            // the test's own output then ends.
            if line.trim_end().ends_with(HOLDER_TOOK) {
                took = true;
                break;
            }
            line.clear();
        }
        assert!(took, "the first push never took the checkout");

        let second = ReusedCheckout::take(parent.path()).unwrap();
        first.0.kill().unwrap();
        first.0.wait().unwrap();
        assert!(
            second.is_none(),
            "a checkout in use was handed to a second push"
        );
        assert!(
            ReusedCheckout::take(parent.path()).unwrap().is_some(),
            "the checkout was not handed on after the first push ended"
        );
    }

    /// A directory left behind that is not a worktree is replaced, not trusted.
    #[test]
    fn a_broken_reused_checkout_is_replaced() {
        let (d, sha) = repo();
        let parent = tempfile::tempdir().unwrap();
        let c = ReusedCheckout::take(parent.path()).unwrap().unwrap();
        std::fs::create_dir_all(c.path()).unwrap();
        std::fs::write(c.path().join("a.txt"), "stale").unwrap();
        std::fs::write(c.path().join("junk"), "x").unwrap();
        c.update(d.path(), &sha).unwrap();
        assert_eq!(
            std::fs::read_to_string(c.path().join("a.txt")).unwrap(),
            "committed"
        );
        assert!(!c.path().join("junk").exists());
    }

    /// A killed push can leave git's `index.lock` behind, and then no checkout moves. That must
    /// cost one rebuild, not every later push its reuse.
    #[test]
    fn a_reused_checkout_git_cannot_move_is_replaced() {
        let (d, first) = repo();
        let r = d.path();
        std::fs::write(r.join("a.txt"), "second").unwrap();
        g(r, &["commit", "-q", "-am", "two"]);
        let second = g(r, &["rev-parse", "HEAD"]);
        let parent = tempfile::tempdir().unwrap();
        let c = ReusedCheckout::take(parent.path()).unwrap().unwrap();
        c.update(r, &first).unwrap();
        let gitdir = PathBuf::from(g(
            &c.path(),
            &["rev-parse", "--path-format=absolute", "--git-dir"],
        ));
        std::fs::write(gitdir.join("index.lock"), "").unwrap();
        c.update(r, &second).unwrap();
        assert_eq!(
            std::fs::read_to_string(c.path().join("a.txt")).unwrap(),
            "second"
        );
        assert_eq!(worktree_count(r), 2);
    }

    /// Another clone's checkout is refused, never removed, so the push falls back to a
    /// temporary one.
    #[test]
    fn another_repositorys_reused_checkout_is_refused() {
        let (mine, sha) = repo();
        let (theirs, their_sha) = repo();
        let parent = tempfile::tempdir().unwrap();
        let c = ReusedCheckout::take(parent.path()).unwrap().unwrap();
        c.update(theirs.path(), &their_sha).unwrap();
        let e = format!("{:#}", c.update(mine.path(), &sha).unwrap_err());
        assert!(e.contains("another repository"), "{e}");
        assert!(
            c.path().join(".git").is_file(),
            "their checkout must survive"
        );
    }

    /// Its build dirs are its own, inside its directory, siblings included: builds of another
    /// checkout would be judged fresh by mtime against this one's older files.
    #[test]
    fn the_reused_checkout_builds_into_its_own_target_dirs() {
        let parent = tempfile::tempdir().unwrap();
        let c = ReusedCheckout::take(parent.path()).unwrap().unwrap();
        let mut sibling = c.target().into_os_string();
        sibling.push("-tauri");
        for t in [c.target(), PathBuf::from(sibling)] {
            assert!(
                t.starts_with(parent.path().join(REUSED_DIR)),
                "{}",
                t.display()
            );
            assert!(!t.starts_with(c.path()), "{}", t.display());
        }
    }

    /// The call site: a push checks the reused checkout in ITS OWN target dir, never the
    /// caller's, where this checkout's older files would be judged against the caller's newer
    /// builds; a temporary checkout, whose files are all new, is checked in the caller's.
    #[test]
    fn a_push_checks_the_reused_checkout_in_its_own_target_and_a_temporary_one_in_the_callers() {
        let (d, sha) = repo();
        let pushes = [Pushed {
            local_sha: sha,
            remote_sha: Z.to_owned(),
        }];
        let parent = tempfile::tempdir().unwrap();
        let caller = parent.path().join("caller-target");
        let seen = std::cell::RefCell::new(Vec::new());
        let check = |co: &Path, target: &Path, _: Option<&str>| -> Result<Vec<String>> {
            seen.borrow_mut().push((
                co.to_path_buf(),
                target.to_path_buf(),
                std::fs::read_to_string(co.join("a.txt"))?,
            ));
            Ok(Vec::new())
        };
        let c = ReusedCheckout::take(parent.path()).unwrap().unwrap();
        let reused = check_pushes(d.path(), parent.path(), &pushes, Some(&c), &caller, check);
        let temporary = check_pushes(d.path(), parent.path(), &pushes, None, &caller, check);
        assert_eq!(reused.unwrap(), (Vec::new(), Vec::new()));
        assert_eq!(temporary.unwrap(), (Vec::new(), Vec::new()));
        let seen = seen.into_inner();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert_eq!(
            seen[0],
            (c.path(), c.target(), "committed".to_owned()),
            "the reused checkout must build into its own target dir"
        );
        let (co, target, content) = &seen[1];
        assert!(
            co != &c.path() && co.starts_with(parent.path()),
            "{}",
            co.display()
        );
        assert_eq!(target, &caller);
        assert_eq!(content, "committed");
    }

    /// Only the reused checkout, and only while a push holds it, may keep act's build of our
    /// crates: any other path, and the same path with no push holding it, may not.
    #[test]
    fn only_the_reused_checkout_held_by_a_push_counts_as_in_use() {
        let s = tempfile::tempdir().unwrap();
        let s = s.path();
        let elsewhere = tempfile::tempdir().unwrap();
        assert!(!reused_checkout_in_use(s, elsewhere.path()).unwrap());
        let push = ReusedCheckout::take(s).unwrap().unwrap();
        let co = push.path();
        std::fs::create_dir_all(&co).unwrap();
        assert!(reused_checkout_in_use(s, &co).unwrap());
        assert!(
            reused_checkout_in_use(s, &co.join("..").join(CHECKOUT)).unwrap(),
            "another spelling of the same directory"
        );
        assert!(!reused_checkout_in_use(s, elsewhere.path()).unwrap());
        assert!(!reused_checkout_in_use(s, &s.join(REUSED_DIR)).unwrap());
        assert!(!reused_checkout_in_use(s, &co.join("sub")).is_ok_and(|r| r));

        // A scratch root whose checkout no push holds. Never locked by this test before the
        // check, so no lock of ours can linger in it.
        let idle = tempfile::tempdir().unwrap();
        let idle_co = idle.path().join(REUSED_DIR).join(CHECKOUT);
        std::fs::create_dir_all(&idle_co).unwrap();
        std::fs::write(idle.path().join(REUSED_LOCK), "").unwrap();
        assert!(!reused_checkout_in_use(idle.path(), &idle_co).unwrap());
        drop(push);
    }

    /// The reused checkout and its build dirs are reclaimable scratch: the real `reap.py sweep`,
    /// with no idle window, keeps them while a push leases them and deletes them once it ends.
    #[cfg(unix)]
    #[test]
    fn the_sweep_keeps_the_reused_checkout_during_a_push_and_reclaims_it_after() {
        let d = tempfile::tempdir().unwrap();
        let bounds = d.path().canonicalize().unwrap();
        let root = bounds.join("scratch");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join(".hylla-scratch-root"), root.display().to_string()).unwrap();
        let tools = Path::new(crate::test_package_dir())
            .parent()
            .unwrap()
            .join(".claude/tools");
        let script = "import json, sys\n\
             sys.path.insert(0, sys.argv[1])\n\
             import reap\n\
             root = sys.argv[2]\n\
             r = reap.sweep(root=root, repo=root, lsof=lambda: 'p1\\n', \
             registry=root + '/no-registry.json', hold_worktrees_lock=False)\n\
             print(json.dumps({'deleted': [p for p, _, _ in r['deleted']], \
             'kept': [p + ': ' + w for p, w in r['kept']], 'failed': r['failed']}))\n";
        let sweep = || -> serde_json::Value {
            let out = Command::new("python3")
                .args(["-B", "-c", script])
                .arg(&tools)
                .arg(&root)
                .env("CASCADE_SCRATCH_ROOT", &root)
                .env("CASCADE_REAP_CONFINE_ROOT", &bounds)
                .env("CASCADE_REAP_IDLE_HOURS", "0")
                .env_remove("CASCADE_SESSION_SCRATCH_ROOT")
                .env_remove("CASCADE_SCRATCH_REQUIRE_MOUNT")
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            serde_json::from_slice(&out.stdout).unwrap()
        };
        let dir = root.join(REUSED_DIR);
        let dir_s = dir.display().to_string();

        let push = ReusedCheckout::take(&root).unwrap().unwrap();
        std::fs::create_dir_all(push.target().join("debug")).unwrap();
        std::fs::create_dir_all(push.path()).unwrap();
        let during = sweep();
        assert!(
            dir.is_dir(),
            "the sweep deleted a checkout a push holds: {during}"
        );
        assert!(
            during["kept"].as_array().unwrap().iter().any(|k| k
                .as_str()
                .is_some_and(|k| k.starts_with(&format!("{dir_s}: leased")))),
            "{during}"
        );

        drop(push);
        let after = sweep();
        assert_eq!(after["deleted"], serde_json::json!([dir_s]), "{after}");
        assert!(!dir.exists());
        assert!(
            root.join(REUSED_LOCK).is_file(),
            "the lock file must survive every sweep"
        );
    }

    #[test]
    fn scratch_parent_rejects_a_missing_resolver() {
        let d = tempfile::tempdir().unwrap();
        let input = format!("refs/heads/x {} refs/heads/x {Z}\n", "a".repeat(40));
        let error =
            run_input(d.path(), &input).expect_err("undeclared scratch must not use temp storage");
        assert_eq!(
            error.to_string(),
            format!(
                "scratch resolver is missing: {}",
                d.path().join(crate::act::REAP_TOOL).display()
            )
        );
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 0);
    }

    fn resolver_fixture(root: &Path, body: &str) {
        let tools = root.join(".claude/tools");
        std::fs::create_dir_all(&tools).unwrap();
        std::fs::write(tools.join("reap.py"), body).unwrap();
    }

    #[test]
    fn scratch_rejection_preserves_the_resolver_error_before_checkout_creation() {
        let d = tempfile::tempdir().unwrap();
        resolver_fixture(
            d.path(),
            "import sys\nsys.stderr.write('CASCADE_SCRATCH_ROOT: marker mismatch; refusing')\nsys.exit(7)\n",
        );
        let input = format!("refs/heads/x {} refs/heads/x {Z}\n", "b".repeat(40));
        let error = run_input(d.path(), &input).unwrap_err();
        assert!(
            format!("{error:#}").contains("CASCADE_SCRATCH_ROOT: marker mismatch; refusing"),
            "{error:#}"
        );
        assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
        assert!(!d.path().join(REUSED_DIR).exists());
        assert!(!d.path().join(REUSED_LOCK).exists());
    }

    #[test]
    fn scratch_resolver_rejects_invalid_success_output() {
        for output in ["", "relative", "/nonexistent-hylla-scratch-root", "\\xff"] {
            let d = tempfile::tempdir().unwrap();
            resolver_fixture(
                d.path(),
                &format!("import sys\nsys.stdout.buffer.write(b'{output}')\n"),
            );
            let input = format!("refs/heads/x {} refs/heads/x {Z}\n", "c".repeat(40));
            let error = run_input(d.path(), &input).expect_err("invalid root must reject the push");
            let expected = if output == "\\xff" {
                "non-UTF-8"
            } else {
                "not an existing absolute directory"
            };
            assert!(
                format!("{error:#}").contains(expected),
                "{output:?}: {error:#}"
            );
            assert_eq!(std::fs::read_dir(d.path()).unwrap().count(), 1);
            assert!(!d.path().join(REUSED_LOCK).exists());
        }
    }

    #[test]
    fn scratch_resolver_uses_the_real_marker_validation() {
        let fixture = tempfile::tempdir().unwrap();
        let scratch_guard = tempfile::tempdir().unwrap();
        let scratch = scratch_guard.path().canonicalize().unwrap();
        let real = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join(".claude/tools/reap.py");
        let body = format!(
            "import os, runpy\nos.environ['CASCADE_SCRATCH_ROOT'] = {}\nos.environ['CASCADE_SCRATCH_REQUIRE_MOUNT'] = '0'\nrunpy.run_path({}, run_name='__main__')\n",
            serde_json::to_string(scratch.to_str().unwrap()).unwrap(),
            serde_json::to_string(real.to_str().unwrap()).unwrap()
        );
        resolver_fixture(fixture.path(), &body);
        let error = scratch_parent(fixture.path()).unwrap_err();
        assert!(
            format!("{error:#}").contains(".hylla-scratch-root"),
            "{error:#}"
        );
        std::fs::write(
            scratch.join(".hylla-scratch-root"),
            scratch.to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(scratch_parent(fixture.path()).unwrap(), scratch);
    }
}
