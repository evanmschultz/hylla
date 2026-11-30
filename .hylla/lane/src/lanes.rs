//! The repository's worktrees ("lanes"), the main checkout, and each lane's recorded owner.
//!
//! `git worktree list --porcelain` is the authority on which worktrees exist. Worktrunk's list
//! names the main checkout and each lane's changes. The two are joined by canonical path.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use camino::{Utf8Path, Utf8PathBuf};

use crate::git::Git;
use crate::machine::{
    GATE_CHECKOUT_LOCK, GATE_FOLDER, GATE_FRESH_SECS, GATE_MARKER, GATE_RUNNING, GATE_VOLUME,
    GATE_VOLUME_VAR,
};
use crate::rules::Refusal;
use crate::wt::Wt;
use crate::{DEFAULT_BRANCH, Error, OWNER_KEY, Result};

/// The worktree a command runs in.
#[derive(Debug, Clone)]
pub struct Here {
    pub top: Utf8PathBuf,
    pub git: Git,
}

impl Here {
    /// The worktree that holds `cwd`.
    pub fn find(cwd: &Utf8Path) -> Result<Self> {
        let out = Git::at(cwd).output(&["rev-parse", "--show-toplevel"])?;
        if !out.status.success() {
            return Err(Refusal::NotInWorktree.into());
        }
        let top = canonical(Utf8Path::new(String::from_utf8_lossy(&out.stdout).trim()));
        Ok(Self {
            git: Git::at(&top),
            top,
        })
    }
}

/// One worktree.
#[derive(Debug, Clone)]
pub struct Lane {
    pub path: Utf8PathBuf,
    pub branch: Option<String>,
    pub is_main: bool,
    pub is_gate: bool,
    /// Worktrunk's view: no staged, modified, untracked, renamed, deleted or conflicted file.
    pub clean: bool,
}

impl Lane {
    pub fn git(&self) -> Git {
        Git::at(&self.path)
    }
}

/// Every lane, with the main checkout named.
#[derive(Debug)]
pub struct Repo {
    pub main: Utf8PathBuf,
    pub lanes: Vec<Lane>,
}

impl Repo {
    /// Reads git's worktree list and worktrunk's list from `here`.
    pub fn load(here: &Here) -> Result<Self> {
        let listed = here.git.run(&["worktree", "list", "--porcelain", "-z"])?;
        let wt = Wt::at(&here.top).list()?;
        let mut main = None;
        let mut clean = BTreeMap::new();
        for item in wt.items {
            let Some(info) = item.worktree else { continue };
            let path = canonical(&info.path);
            if info.main {
                main = Some(path.clone());
            }
            clean.insert(path, info.changes.is_clean());
        }
        let main = main.ok_or_else(|| Error::Failed("wt list names no main checkout".into()))?;
        let lanes: Vec<Lane> = parse_porcelain(&listed)
            .into_iter()
            .map(|(path, branch)| {
                let path = canonical(&path);
                Lane {
                    is_main: path == main,
                    is_gate: is_gate(&path),
                    clean: clean.get(&path).copied().unwrap_or(false),
                    branch,
                    path,
                }
            })
            .collect();
        if !lanes.iter().any(|l| l.is_main) {
            return Err(Error::Failed(format!(
                "wt names {main} as the main checkout, but git does not list it"
            )));
        }
        Ok(Self { main, lanes })
    }

    /// The lane at `path`, which must be absolute.
    pub fn lane(&self, path: &Utf8Path) -> Result<&Lane> {
        if !path.is_absolute() {
            return Err(Refusal::NotALane {
                path: path.to_string(),
            }
            .into());
        }
        let want = canonical(path);
        self.lanes.iter().find(|l| l.path == want).ok_or_else(|| {
            Refusal::NotALane {
                path: path.to_string(),
            }
            .into()
        })
    }

    pub fn lane_of_branch(&self, branch: &str) -> Option<&Lane> {
        self.lanes
            .iter()
            .find(|l| l.branch.as_deref() == Some(branch))
    }

    pub fn main_git(&self) -> Git {
        Git::at(&self.main)
    }
}

/// The main checkout of the repository `git` runs in: the folder that holds git's common `.git`
/// folder, so a lane that holds `main` never takes its place. Only when the common folder is not
/// a `.git` folder (a bare repository) is it the worktree on `main`. It reads git alone, so a
/// broken worktrunk still finds it. xtask's `gate_stamp::main_checkout` holds the same rule; a
/// change updates both.
pub fn main_checkout(git: &Git) -> Result<Utf8PathBuf> {
    let common = git.run(&["rev-parse", "--path-format=absolute", "--git-common-dir"])?;
    let common = Utf8PathBuf::from(common.trim());
    if let Some(parent) = common.parent()
        && common.file_name() == Some(".git")
    {
        return Ok(canonical(parent));
    }
    let listed = git.run(&["worktree", "list", "--porcelain", "-z"])?;
    parse_porcelain(&listed)
        .into_iter()
        .find(|(_, branch)| branch.as_deref() == Some(DEFAULT_BRANCH))
        .map(|(path, _)| canonical(&path))
        .ok_or_else(|| {
            Error::Failed(format!(
                "{common} is not a .git folder and no worktree is on {DEFAULT_BRANCH}"
            ))
        })
}

/// Worktrees of `git worktree list --porcelain -z`, each with its branch; the bare entry and
/// prunable records with no folder are left out.
pub fn parse_porcelain(text: &str) -> Vec<(Utf8PathBuf, Option<String>)> {
    let mut out = Vec::new();
    let mut path: Option<Utf8PathBuf> = None;
    let mut branch = None;
    let mut bare = false;
    let mut flush =
        |path: &mut Option<Utf8PathBuf>, branch: &mut Option<String>, bare: &mut bool| {
            if let Some(p) = path.take()
                && !*bare
                && p.exists()
            {
                out.push((p, branch.take()));
            }
            *branch = None;
            *bare = false;
        };
    for field in text.split('\0') {
        if field.is_empty() {
            flush(&mut path, &mut branch, &mut bare);
        } else if let Some(p) = field.strip_prefix("worktree ") {
            flush(&mut path, &mut branch, &mut bare);
            path = Some(Utf8PathBuf::from(p));
        } else if let Some(b) = field.strip_prefix("branch ") {
            branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_owned());
        } else if field == "bare" {
            bare = true;
        }
    }
    flush(&mut path, &mut branch, &mut bare);
    out
}

/// The real path when it exists, so `/tmp` and `/private/tmp` compare equal.
pub fn canonical(path: &Utf8Path) -> Utf8PathBuf {
    std::fs::canonicalize(path)
        .ok()
        .and_then(|p| Utf8PathBuf::from_path_buf(p).ok())
        .unwrap_or_else(|| path.to_owned())
}

/// The gate's checkout: its fixed folder name, or its marker file.
pub fn is_gate(path: &Utf8Path) -> bool {
    path.file_name() == Some(GATE_FOLDER) || path.join(GATE_MARKER).exists()
}

/// True while the gate's round runs: its end-to-end marker is younger than its limit, or a run
/// holds the gate checkout's lock. The marker spans the end-to-end job only; the lock spans the
/// whole round.
pub fn gate_round_runs() -> bool {
    let Some(volume) = gate_volume() else {
        return true;
    };
    e2e_marker_fresh(&volume.join(GATE_RUNNING))
        || checkout_lock_held(&volume.join(GATE_CHECKOUT_LOCK))
}

/// The folder the gate's marker and lock are read from: the gate's volume, or the folder
/// `GATE_VOLUME_VAR` names. `None` when that names no absolute, existing folder, which the
/// callers treat as a round that runs.
fn gate_volume() -> Option<std::path::PathBuf> {
    gate_volume_from(std::env::var_os(GATE_VOLUME_VAR))
}

fn gate_volume_from(var: Option<std::ffi::OsString>) -> Option<std::path::PathBuf> {
    let Some(value) = var else {
        return Some(std::path::PathBuf::from(GATE_VOLUME));
    };
    let path = std::path::PathBuf::from(value);
    (path.is_absolute() && path.is_dir()).then_some(path)
}

/// The gate's checkout, held for one merge into it: a shared lock on the checkout's lock file,
/// released when this drops. A round that starts meanwhile waits on xtask's own retry instead of
/// testing a tree that moves. With no lock file there is nothing to hold, and none is made.
#[derive(Debug)]
pub struct GateHold {
    _lock: Option<std::fs::File>,
}

/// A hold on the gate's checkout, or `None` while its round runs.
pub fn hold_gate() -> Option<GateHold> {
    let volume = gate_volume()?;
    hold_gate_at(&volume.join(GATE_RUNNING), &volume.join(GATE_CHECKOUT_LOCK))
}

pub(crate) fn hold_gate_at(marker: &std::path::Path, lock: &std::path::Path) -> Option<GateHold> {
    if e2e_marker_fresh(marker) {
        return None;
    }
    hold_checkout_lock(lock)
        .ok()
        .map(|lock| GateHold { _lock: lock })
}

/// True while the marker at `path` is younger than its limit.
fn e2e_marker_fresh(path: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return true;
    };
    is_fresh(
        modified,
        SystemTime::now(),
        Duration::from_secs(GATE_FRESH_SECS),
    )
}

/// True while another process holds the advisory lock on the file at `path`, as xtask's
/// `gate_checkout::hold_at` takes it (`File::try_lock`, an exclusive flock). The lock it gets
/// here is released at once, as xtask's `object_prune::hold_cargo_locks` tests cargo's lock.
fn checkout_lock_held(path: &std::path::Path) -> bool {
    hold_checkout_lock(path).is_err()
}

/// A shared lock on the file at `path`, taken without waiting: `Ok(Some)` holds it until the file
/// drops, `Ok(None)` means no file, and `Err` that another process holds it. The file is opened
/// read-only and never created. A file that cannot be opened or locked counts as held, so a doubt
/// never merges into the gate's checkout.
fn hold_checkout_lock(path: &std::path::Path) -> std::result::Result<Option<std::fs::File>, ()> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    match file.try_lock_shared() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock | std::fs::TryLockError::Error(_)) => Err(()),
    }
}

/// A file touched at `modified` is fresh at `now` when younger than `limit`; a time in the
/// future counts as fresh.
pub fn is_fresh(modified: SystemTime, now: SystemTime, limit: Duration) -> bool {
    now.duration_since(modified).map_or(true, |age| age < limit)
}

fn owner_var(branch: &str) -> String {
    format!("branch.{branch}.{OWNER_KEY}")
}

/// The recorded owner of `branch`. Git config is shared by every worktree of the repository.
pub fn owner_of(git: &Git, branch: &str) -> Result<Option<String>> {
    let var = owner_var(branch);
    let out = git.output(&["config", "--local", "--get", &var])?;
    match out.status.code() {
        Some(0) => Ok(Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())),
        Some(1) => Ok(None),
        _ => Err(crate::git::failure(
            "git",
            git.dir(),
            &["config", "--local", "--get", &var],
            &out,
        )),
    }
}

pub fn set_owner(git: &Git, branch: &str, owner: &str) -> Result<()> {
    git.run(&["config", "--local", &owner_var(branch), owner])?;
    Ok(())
}

/// Drops the owner record of `branch`; absent is fine.
pub fn clear_owner(git: &Git, branch: &str) -> Result<()> {
    let var = owner_var(branch);
    let out = git.output(&["config", "--local", "--unset-all", &var])?;
    match out.status.code() {
        Some(0 | 5) => Ok(()),
        _ => Err(crate::git::failure(
            "git",
            git.dir(),
            &["config", "--unset-all", &var],
            &out,
        )),
    }
}

/// Every recorded owner, by branch.
pub fn owners(git: &Git) -> Result<BTreeMap<String, String>> {
    let pattern = format!("^branch\\..*\\.{OWNER_KEY}$");
    let out = git.output(&["config", "--local", "--null", "--get-regexp", &pattern])?;
    match out.status.code() {
        Some(0) => {}
        Some(1) => return Ok(BTreeMap::new()),
        _ => {
            return Err(crate::git::failure(
                "git",
                git.dir(),
                &["config", "--get-regexp"],
                &out,
            ));
        }
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let suffix = format!(".{OWNER_KEY}");
    Ok(text
        .split('\0')
        .filter_map(|entry| {
            let (key, value) = entry.split_once('\n')?;
            let branch = key.strip_prefix("branch.")?.strip_suffix(&suffix)?;
            Some((branch.to_owned(), value.to_owned()))
        })
        .collect())
}

/// A path the caller named, as a path relative to `top`. A relative path is read from `cwd`.
/// No `..` step is taken, and the result stays inside `top`.
pub fn lane_relative(
    top: &Utf8Path,
    cwd: &Utf8Path,
    raw: &str,
) -> std::result::Result<String, Refusal> {
    let bad = || Refusal::BadPath {
        path: raw.to_owned(),
    };
    let given = Utf8Path::new(raw);
    if raw.is_empty()
        || given
            .components()
            .any(|c| matches!(c, camino::Utf8Component::ParentDir))
    {
        return Err(bad());
    }
    let full = if given.is_absolute() {
        given.to_owned()
    } else {
        canonical(cwd).join(given)
    };
    let rel = full.strip_prefix(top).map_err(|_| bad())?;
    let parts: Vec<&str> = rel
        .components()
        .filter(|c| !matches!(c, camino::Utf8Component::CurDir))
        .map(|c| c.as_str())
        .collect();
    if parts.first() == Some(&".git") {
        return Err(bad());
    }
    Ok(if parts.is_empty() {
        ".".to_owned()
    } else {
        parts.join("/")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_skips_the_bare_root_and_reads_branches() {
        let tmp = tempfile::tempdir().expect("tmp");
        let a = Utf8PathBuf::from_path_buf(tmp.path().join("a")).expect("utf8");
        let b = Utf8PathBuf::from_path_buf(tmp.path().join("b")).expect("utf8");
        std::fs::create_dir_all(&a).expect("a");
        std::fs::create_dir_all(&b).expect("b");
        let root = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
        let text = format!(
            "worktree {root}\0bare\0\0worktree {a}\0HEAD 1\0branch refs/heads/feat/x\0\0worktree {b}\0HEAD 2\0detached\0\0worktree /no/such\0HEAD 3\0prunable gone\0\0"
        );
        let got = parse_porcelain(&text);
        assert_eq!(got, vec![(a, Some("feat/x".into())), (b, None)]);
    }

    fn git_in(dir: &std::path::Path, args: &[&str]) {
        let out = std::process::Command::new(crate::machine::GIT)
            .args(args)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "t")
            .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
            .env("GIT_COMMITTER_NAME", "t")
            .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
            .output()
            .expect("git");
        assert!(out.status.success(), "{args:?}: {out:?}");
    }

    #[test]
    fn the_main_checkout_is_the_worktree_on_main_from_any_lane() {
        let tmp = tempfile::tempdir().expect("tmp");
        let main = tmp.path().join("main");
        std::fs::create_dir_all(&main).expect("main");
        git_in(&main, &["init", "-q", "-b", "main"]);
        git_in(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git_in(&main, &["worktree", "add", "-q", "-b", "feat", "../lane"]);
        let lane = Utf8PathBuf::from_path_buf(tmp.path().join("lane")).expect("utf8");
        let want = canonical(&Utf8PathBuf::from_path_buf(main).expect("utf8"));
        assert_eq!(main_checkout(&Git::at(&lane)).expect("from the lane"), want);
        assert_eq!(main_checkout(&Git::at(&want)).expect("from main"), want);
    }

    #[test]
    fn the_main_checkout_stays_put_when_a_lane_holds_main() {
        let tmp = tempfile::tempdir().expect("tmp");
        let main = tmp.path().join("main");
        std::fs::create_dir_all(&main).expect("main");
        git_in(&main, &["init", "-q", "-b", "main"]);
        git_in(&main, &["commit", "-q", "--allow-empty", "-m", "init"]);
        git_in(&main, &["switch", "-q", "-c", "elsewhere"]);
        git_in(&main, &["worktree", "add", "-q", "../lane", "main"]);
        let lane = Utf8PathBuf::from_path_buf(tmp.path().join("lane")).expect("utf8");
        let want = canonical(&Utf8PathBuf::from_path_buf(main).expect("utf8"));
        assert_eq!(main_checkout(&Git::at(&lane)).expect("from the lane"), want);
        assert_eq!(main_checkout(&Git::at(&want)).expect("from main"), want);
    }

    #[test]
    fn a_clone_with_no_worktree_on_main_is_its_own_main_checkout() {
        let tmp = tempfile::tempdir().expect("tmp");
        git_in(tmp.path(), &["init", "-q", "-b", "other"]);
        let dir = canonical(&Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8"));
        assert_eq!(main_checkout(&Git::at(&dir)).expect("clone"), dir);
    }

    #[test]
    fn the_gate_volume_is_the_real_one_unless_a_folder_is_named_and_a_bad_name_is_none() {
        assert_eq!(
            gate_volume_from(None),
            Some(std::path::PathBuf::from(GATE_VOLUME))
        );
        let tmp = tempfile::tempdir().expect("tmp");
        assert_eq!(
            gate_volume_from(Some(tmp.path().into())),
            Some(tmp.path().to_path_buf())
        );
        let missing = tmp.path().join("missing");
        assert_eq!(gate_volume_from(Some(missing.into())), None);
        assert_eq!(gate_volume_from(Some("relative".into())), None);
        assert_eq!(gate_volume_from(Some("".into())), None);
    }

    #[test]
    fn a_gate_hold_keeps_a_round_out_until_it_drops_and_a_busy_or_fresh_gate_gives_none() {
        let tmp = tempfile::tempdir().expect("tmp");
        let lock = tmp.path().join("checkout.lock");
        let missing = tmp.path().join("missing.lock");
        let no_marker = tmp.path().join("no-marker");
        std::fs::write(&lock, "").expect("lock");
        let round = || std::fs::File::open(&lock).expect("open").try_lock();

        let hold = hold_gate_at(&no_marker, &lock).expect("free gate");
        assert!(
            matches!(round(), Err(std::fs::TryLockError::WouldBlock)),
            "a round waits while the hold lives"
        );
        drop(hold);
        let taken = std::fs::File::open(&lock).expect("open");
        // A child another test forks shares the dropped descriptor until it starts its program.
        let free = (0..100).any(|_| {
            taken.try_lock().is_ok() || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            }
        });
        assert!(free, "a round goes on once the hold drops");
        assert!(
            hold_gate_at(&no_marker, &lock).is_none(),
            "a held lock is busy"
        );
        drop(taken);

        assert!(
            hold_gate_at(&no_marker, &missing).is_some(),
            "no file holds nothing"
        );
        assert!(!missing.exists(), "the hold creates nothing");

        let marker = tmp.path().join("gate-e2e-running");
        std::fs::write(&marker, "").expect("marker");
        assert!(
            hold_gate_at(&marker, &lock).is_none(),
            "a fresh marker is busy"
        );
    }

    #[test]
    fn a_held_checkout_lock_is_busy_and_a_free_or_missing_one_is_not() {
        let tmp = tempfile::tempdir().expect("tmp");
        // Separate files: a child another test forks keeps a copy of a held descriptor until it
        // starts its program, so a lock just dropped can still read as held.
        let held = tmp.path().join("held.lock");
        let free = tmp.path().join("free.lock");
        let missing = tmp.path().join("missing.lock");
        std::fs::write(&held, "ci-job changed (process 1)").expect("held");
        std::fs::write(&free, "ci-job changed (process 1)").expect("free");
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&held)
            .expect("open");
        holder.try_lock().expect("lock");
        assert!(checkout_lock_held(&held), "held is busy");
        assert!(!checkout_lock_held(&free), "a left-over file is free");
        assert!(!checkout_lock_held(&missing), "no file is free");
        assert!(!missing.exists(), "the check creates nothing");
        assert_eq!(
            std::fs::read_to_string(&held).expect("read"),
            "ci-job changed (process 1)",
            "the check changes nothing"
        );
        assert!(
            matches!(
                std::fs::File::open(&held).expect("open").try_lock(),
                Err(std::fs::TryLockError::WouldBlock)
            ),
            "the hold is still there after the check"
        );
        drop(holder);
    }

    #[test]
    fn freshness() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(100_000);
        let limit = Duration::from_secs(GATE_FRESH_SECS);
        assert!(is_fresh(now - Duration::from_secs(10), now, limit));
        assert!(!is_fresh(
            now - Duration::from_secs(GATE_FRESH_SECS),
            now,
            limit
        ));
        assert!(is_fresh(now + Duration::from_secs(5), now, limit));
    }

    #[test]
    fn caller_paths_stay_in_the_lane() {
        let top = Utf8Path::new("/no/lane");
        let sub = Utf8Path::new("/no/lane/src");
        assert_eq!(lane_relative(top, top, "a.rs"), Ok("a.rs".into()));
        assert_eq!(lane_relative(top, sub, "a.rs"), Ok("src/a.rs".into()));
        assert_eq!(lane_relative(top, top, "./x/./y"), Ok("x/y".into()));
        assert_eq!(lane_relative(top, top, "/no/lane/b"), Ok("b".into()));
        assert_eq!(lane_relative(top, top, "-x"), Ok("-x".into()));
        assert_eq!(lane_relative(top, top, ":/"), Ok(":".into()));
        assert_eq!(lane_relative(top, top, "."), Ok(".".into()));
        for bad in [
            "",
            "../x",
            "a/../../x",
            "/elsewhere/x",
            "/no/lanex/y",
            ".git/config",
        ] {
            assert!(lane_relative(top, top, bad).is_err(), "{bad}");
        }
    }
}
