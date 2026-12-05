//! `lane sync`: one fetch, then `origin/main` merged into each lane asked for. A lane is
//! skipped and named when it is busy, detached, the gate's checkout during a round, when a cargo
//! build runs in one of its build folders, or when its uncommitted, untracked or ignored files sit
//! at a path main brings. A build that reads the files while a merge moves them compiles one crate
//! from the old tree and the next from the new one, and fails with a false error. A conflict is aborted, so the
//! lane is as it was, unless the caller asked to keep it for one lane. A lane with uncommitted
//! changes to tracked files is test-merged first and merged only when the test is clean, so no
//! abort ever runs over its changes. A lane whose index lock another git process holds is tried
//! again a few times, and named as skipped when the lock stays held. Each lane's checks and merge
//! run under its lane lock ([`crate::lane_lock`]), so two syncs never merge into one lane at once,
//! and a merge in progress that this call did not start is never aborted: it is named as busy. A
//! merge that went through is checked last: every path main brought must match the new head in
//! the index and the files, or the lane is named loudly and left for an orch; so is a lane whose
//! check could not run.

use std::path::PathBuf;
use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};

use crate::cmd::commit::unmerged;
use crate::cmd::cut::{build_folder, target_dir_in};
use crate::cmd::few;
use crate::declared::HyllaProgram;
use crate::free::held_cargo_lock;
use crate::git::Git;
use crate::lane_lock::hold_lane;
use crate::lanes::{GateHold, Here, Lane, Repo, hold_gate};
use crate::machine::{BUILD_SIBLINGS, TAURI_FILE};
use crate::name::SessionName;
use crate::rules::{Cmd, authorize};
use crate::{DEFAULT_BRANCH, Done, REMOTE, Result};

/// Which lanes to merge into.
pub enum Target<'a> {
    /// The lane the command runs in.
    Here,
    Lane(&'a Utf8Path),
    All,
}

/// What happened in one lane.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Merged,
    Current,
    Skipped(String),
    Aborted(String),
    /// A conflict left in progress, with the paths git lists as unmerged.
    Kept(Vec<String>),
    /// Another git process held the lane's index lock through every try, so git refused before
    /// a merge began and the lane is as it was.
    Locked,
    /// Merged, but the index or the files at these paths main brought do not match the new head.
    Mismatch(Vec<String>),
    /// Merged, but the check of the index and the files against the new head could not run:
    /// git's error.
    Unchecked(String),
}

/// The slow edge a sync reads besides git: whether a build runs in a lane.
pub trait Builds {
    /// What shows a build live in the lane at `lane`, or `None` when none is seen.
    fn live(&self, lane: &Utf8Path) -> Option<String>;
}

/// Cargo's own locks in the lane's build folders: a cargo build holds them, through the run
/// service or not, for as long as it compiles.
pub struct CargoLocks;

impl Builds for CargoLocks {
    fn live(&self, lane: &Utf8Path) -> Option<String> {
        match build_folders(lane) {
            Ok(folders) => live_in(&folders),
            Err(e) => Some(format!("its build folders could not be read: {e}")),
        }
    }
}

/// The folders cargo builds in for `lane`: the folder its build file names, or `target` in it
/// when the file names none, each with its Tauri siblings, and the folder its Tauri file names.
/// A relative folder is read from the lane.
pub fn build_folders(lane: &Utf8Path) -> Result<Vec<PathBuf>> {
    let base = lane.join(build_folder(lane)?.unwrap_or_else(|| "target".into()));
    let mut folders = vec![base.clone()];
    folders.extend(
        BUILD_SIBLINGS
            .iter()
            .map(|s| Utf8PathBuf::from(format!("{base}{s}"))),
    );
    if let Some(tauri) = target_dir_in(&lane.join(TAURI_FILE))? {
        let tauri = lane.join(tauri);
        if !folders.contains(&tauri) {
            folders.push(tauri);
        }
    }
    Ok(folders
        .into_iter()
        .map(Utf8PathBuf::into_std_path_buf)
        .collect())
}

/// What shows a cargo build live in one of `folders`: the lock file another process holds, or a
/// lock that could not be tried, which counts as live so a doubt never merges. A missing folder
/// holds no build.
pub fn live_in(folders: &[PathBuf]) -> Option<String> {
    folders
        .iter()
        .find_map(|folder| match held_cargo_lock(folder) {
            Ok(None) => None,
            Ok(Some(lock)) => Some(format!("cargo holds {}", lock.display())),
            Err(e) => Some(format!("cargo's lock could not be tried: {e}")),
        })
}

/// Tries of one lane whose index lock another git process holds, and the pause before each new
/// try: two runs of `lane land` sync the same lanes at the same time.
const LOCK_TRIES: u32 = 5;
const LOCK_PAUSE: Duration = Duration::from_secs(2);

/// Merges `origin/main` into the target lanes. With `keep_conflict`, a conflict is left in
/// progress for an orch to resolve; the caller passes it only with one named lane.
pub fn run(cwd: &Utf8Path, name: &str, target: &Target<'_>, keep_conflict: bool) -> Result<Done> {
    let name = SessionName::parse(name)?;
    authorize(&name, Cmd::Sync, None, &HyllaProgram)?;
    let here = Here::find(cwd)?;
    let repo = Repo::load(&here)?;
    let lanes: Vec<&Lane> = match target {
        Target::Here => vec![repo.lane(&here.top)?],
        Target::Lane(p) => vec![repo.lane(p)?],
        Target::All => repo.lanes.iter().collect(),
    };
    let outcomes = sync_lanes(&repo, &lanes, keep_conflict)?;
    let lanes_where = |want: fn(&Outcome) -> bool| -> Vec<String> {
        outcomes
            .iter()
            .filter(|(_, o)| want(o))
            .map(|(p, _)| p.to_string())
            .collect()
    };
    let wrong = lanes_where(|o| matches!(o, Outcome::Mismatch(_)));
    let unchecked = lanes_where(|o| matches!(o, Outcome::Unchecked(_)));
    let mut failures = Vec::new();
    if !wrong.is_empty() {
        failures.push(format!(
            "the index or files of {} do not match the new head after the merge",
            wrong.join(", ")
        ));
    }
    if !unchecked.is_empty() {
        failures.push(format!(
            "the index and files of {} could not be checked against the new head after the merge",
            unchecked.join(", ")
        ));
    }
    if !failures.is_empty() {
        return Err(crate::Error::Failed(format!(
            "{}; an orch must look before any commit there",
            failures.join("; ")
        )));
    }
    Ok(done_of(&outcomes))
}

/// `Partial` when any lane was not merged or found current.
pub fn done_of(outcomes: &[(Utf8PathBuf, Outcome)]) -> Done {
    let partial = outcomes
        .iter()
        .any(|(_, o)| !matches!(o, Outcome::Merged | Outcome::Current));
    if partial { Done::Partial } else { Done::All }
}

/// Fetches once, merges `origin/main` into each of `lanes`, prints one line per lane and hands
/// back each outcome. `lane land` runs this for every lane after its merge.
pub fn sync_lanes(
    repo: &Repo,
    lanes: &[&Lane],
    keep_conflict: bool,
) -> Result<Vec<(Utf8PathBuf, Outcome)>> {
    repo.main_git().fetch(REMOTE)?;
    let base = format!("{REMOTE}/{DEFAULT_BRANCH}");
    let pause = crate::machine::test_step().unwrap_or(LOCK_PAUSE);
    let mut outcomes = Vec::new();
    for lane in lanes {
        let git = lane.git();
        let outcome = match hold_lane(&git, &lane.path, "sync") {
            Ok(Ok(hold)) => {
                let outcome = retry_while_locked(
                    || sync_one(lane, &base, &hold_gate, &CargoLocks, keep_conflict),
                    || git.is_ancestor(&base, "HEAD"),
                    || std::thread::sleep(pause),
                );
                drop(hold);
                outcome
            }
            Ok(Err(held)) => Outcome::Skipped(held.to_string()),
            Err(e) => Outcome::Aborted(format!("error: {e}")),
        };
        println!("{} {}", lane.path, describe(&lane.path, &outcome));
        outcomes.push((lane.path.clone(), outcome));
    }
    Ok(outcomes)
}

/// Runs `once` again while another git process holds the lane's index lock, at most
/// [`LOCK_TRIES`] times, with a `pause` before each new try. A lane that `current` finds holding
/// main after a pause is current: the process that held the lock merged it. One lane's error is
/// named as an abort, so the rest still run.
fn retry_while_locked(
    mut once: impl FnMut() -> Result<Outcome>,
    mut current: impl FnMut() -> Result<bool>,
    mut pause: impl FnMut(),
) -> Outcome {
    let mut tried = 1;
    loop {
        match once() {
            Ok(Outcome::Locked) => {}
            Err(e) if held_lock(&e.to_string()) => {}
            Ok(outcome) => return outcome,
            Err(e) => return Outcome::Aborted(format!("error: {e}")),
        }
        if tried == LOCK_TRIES {
            return Outcome::Locked;
        }
        tried += 1;
        pause();
        // An error here is left to the next try, which names it.
        if current().unwrap_or(false) {
            return Outcome::Current;
        }
    }
}

/// True when git's words say it could not take the index lock because the lock file exists:
/// `Unable to create '<path>/index.lock': File exists.`
fn held_lock(text: &str) -> bool {
    text.contains("index.lock") && text.contains("File exists")
}

fn describe(lane: &Utf8Path, outcome: &Outcome) -> String {
    match outcome {
        Outcome::Merged => "merged".to_owned(),
        Outcome::Current => "already current".to_owned(),
        Outcome::Skipped(why) => format!("skipped: {why}"),
        Outcome::Aborted(why) => format!("aborted: {why}"),
        Outcome::Kept(paths) => format!(
            "conflict kept, merge in progress in: {}; resolve and stage each, then run lane commit --conclude-merge in the lane",
            paths.join(", ")
        ),
        Outcome::Locked => format!(
            "skipped: another git process holds its lock; run lane sync --as <your name> --lane {lane} again"
        ),
        Outcome::Mismatch(paths) => format!(
            "merged, but its index or files do not match its new head at {}; an orch must look before any commit there; nothing was repaired",
            up_to_twenty(paths)
        ),
        Outcome::Unchecked(e) => format!(
            "merged, but the check that its index and files match its new head could not run ({e}); an orch must look before any commit there"
        ),
    }
}

/// Up to 20 paths, then how many in all.
fn up_to_twenty(paths: &[String]) -> String {
    let shown: Vec<&str> = paths.iter().take(20).map(String::as_str).collect();
    let mut text = shown.join(", ");
    if paths.len() > 20 {
        text.push_str(&format!(" and {} more", paths.len() - 20));
    }
    format!(
        "{} path{} ({text})",
        paths.len(),
        if paths.len() == 1 { "" } else { "s" }
    )
}

/// True when git refused a merge because a merge was already in progress.
fn not_concluded(text: &str) -> bool {
    text.contains("You have not concluded your merge") || text.contains("MERGE_HEAD exists")
}

/// The paths main brought (`incoming`) whose staged or working copy differs from HEAD after a
/// merge. Only those paths are read: a lane's own uncommitted changes elsewhere stay through a
/// merge, while no local change sat at an incoming path, since the sync skips such a lane.
fn unmatched(git: &Git, incoming: &[String]) -> Result<Vec<String>> {
    let mut found = std::collections::BTreeSet::new();
    for chunk in incoming.chunks(500) {
        for head in [
            &[
                "diff",
                "--cached",
                "--name-only",
                "-z",
                "--no-renames",
                "--no-ext-diff",
                "HEAD",
                "--",
            ][..],
            &[
                "diff",
                "--name-only",
                "-z",
                "--no-renames",
                "--no-ext-diff",
                "--",
            ][..],
        ] {
            let mut args = head.to_vec();
            args.extend(chunk.iter().map(String::as_str));
            found.extend(git.run_z(&args)?);
        }
    }
    Ok(found.into_iter().collect())
}

/// `Merged`, `Mismatch` naming each incoming path that does not match the new head, or
/// `Unchecked` when the check itself failed. HEAD already holds the merge, so a failed check is
/// an outcome of its own, never an error a retry would run the sync again for: that sync would
/// find the lane current and never check it.
fn checked(git: &Git, incoming: &[String]) -> Outcome {
    match unmatched(git, incoming) {
        Ok(wrong) if wrong.is_empty() => Outcome::Merged,
        Ok(wrong) => Outcome::Mismatch(wrong),
        Err(e) => Outcome::Unchecked(e.to_string()),
    }
}

/// `hold_gate` is asked only when the lane is the gate's checkout, at the moment it is reached;
/// its hold lives until this returns, so it spans the merge. `builds` is asked only when the
/// lane needs main.
fn sync_one(
    lane: &Lane,
    base: &str,
    hold_gate: &dyn Fn() -> Option<GateHold>,
    builds: &dyn Builds,
    keep_conflict: bool,
) -> Result<Outcome> {
    let git = lane.git();
    let Some(branch) = lane.branch.as_deref() else {
        return Ok(Outcome::Skipped("no branch".into()));
    };
    let _gate_hold = if lane.is_gate {
        let Some(hold) = hold_gate() else {
            return Ok(Outcome::Skipped("the gate's round runs".into()));
        };
        Some(hold)
    } else {
        None
    };
    if let Some(op) = git.operation()? {
        return Ok(Outcome::Skipped(format!("a {op} is in progress")));
    }
    if git.is_ancestor(base, "HEAD")? {
        return Ok(Outcome::Current);
    }
    if let Some(seen) = builds.live(&lane.path) {
        return Ok(Outcome::Skipped(format!(
            "a build is running in it ({seen}); sync it again when the run ends"
        )));
    }
    if lane.is_main && branch != DEFAULT_BRANCH {
        return Ok(Outcome::Skipped(format!(
            "the main checkout is on {branch}"
        )));
    }
    let incoming = incoming_paths(&git, base)?;
    let overlap = overlapping(&local_paths(&git)?, &incoming);
    if !overlap.is_empty() {
        return Ok(Outcome::Skipped(format!(
            "uncommitted or untracked files at paths main brings: {}",
            few(&overlap)
        )));
    }
    let ignored = ignored_at(&git, &lane.path, &incoming)?;
    if !ignored.is_empty() {
        return Ok(Outcome::Skipped(format!(
            "ignored files at paths main brings: {}",
            few(&ignored)
        )));
    }
    let fast_forward = git.is_ancestor("HEAD", base)?;
    // Main only ever fast-forwards, in whichever checkout holds it.
    if branch == DEFAULT_BRANCH {
        if !fast_forward {
            return Ok(Outcome::Aborted(format!(
                "{DEFAULT_BRANCH} holds commits {base} does not, so it cannot fast-forward"
            )));
        }
        let out = git.output(&["merge", "--quiet", "--ff-only", "--no-autostash", base])?;
        let why = first_line(&out);
        return Ok(if out.status.success() {
            checked(&git, &incoming)
        } else if held_lock(&why) {
            Outcome::Locked
        } else {
            Outcome::Aborted(why)
        });
    }
    // Untracked files alone do not need this: git refuses to overwrite one, and an abort keeps
    // them. Changes to tracked files might not survive an abort, so that lane never gets one.
    let tracked_dirty = !git.is_clean(false)?;
    if tracked_dirty && !fast_forward {
        if !git.test(&["diff", "--cached", "--quiet", "--ignore-submodules=none"])? {
            return Ok(Outcome::Skipped(
                "staged changes; a merge commit needs the index to match HEAD".into(),
            ));
        }
        let conflicts = test_merge(&git, base)?;
        if !conflicts.is_empty() {
            return Ok(Outcome::Aborted(format!(
                "conflict in {}; the lane has uncommitted changes, so no merge was tried and it is untouched",
                few(&conflicts)
            )));
        }
    }
    // Seen again just before the merge: only a merge state that appears after this one is ours.
    if let Some(op) = git.operation()? {
        return Ok(Outcome::Skipped(format!(
            "busy: a {op} another process started is in progress; it was left as it is"
        )));
    }
    let out = git.output(&[
        "-c",
        "commit.gpgsign=false",
        "merge",
        "--quiet",
        "--no-edit",
        "--no-autostash",
        base,
    ])?;
    if out.status.success() {
        return Ok(checked(&git, &incoming));
    }
    let why = first_line(&out);
    // Git refused before the merge began, so there is nothing to abort; a merge in progress seen
    // now is the lock holder's own.
    if held_lock(&why) {
        return Ok(Outcome::Locked);
    }
    // Git refused because a merge was already in progress: that merge is another process's, so it
    // is never aborted or kept, even when it is gone by now.
    if not_concluded(&why) {
        return Ok(Outcome::Skipped(format!(
            "busy: a merge another process started was in progress; it was left as it is ({why})"
        )));
    }
    let after = git.operation()?;
    if let Some(op) = after
        && op != "merge"
    {
        return Ok(Outcome::Skipped(format!(
            "busy: a {op} another process started is in progress; it was left as it is ({why})"
        )));
    }
    if keep_conflict && after == Some("merge") {
        return Ok(Outcome::Kept(unmerged(&git)?));
    }
    if after.is_some() {
        let abort = git.output(&["merge", "--abort"])?;
        if !abort.status.success() {
            return Ok(Outcome::Aborted(format!(
                "conflict, and merge --abort failed, so the lane is left mid-merge; fix it by hand ({why}; {})",
                first_line(&abort)
            )));
        }
        return Ok(Outcome::Aborted(format!("conflict, merge aborted ({why})")));
    }
    Ok(Outcome::Aborted(why))
}

/// Every path that differs between HEAD's merge base with `base` and `base`: the files a merge
/// may write. Renames count as both their paths.
fn incoming_paths(git: &Git, base: &str) -> Result<Vec<String>> {
    let merge_base = git.run(&["merge-base", "HEAD", base])?;
    git.run_z(&[
        "diff",
        "--name-only",
        "-z",
        "--no-renames",
        "--no-ext-diff",
        merge_base.trim(),
        base,
    ])
}

/// Every path with a change to a tracked file, staged or not, and every untracked file; a rename
/// counts as both its paths.
fn local_paths(git: &Git) -> Result<Vec<String>> {
    let fields = git.run_z(&[
        "status",
        "--porcelain=v1",
        "-z",
        "--untracked-files=all",
        "--ignore-submodules=none",
    ])?;
    let mut paths = Vec::new();
    let mut fields = fields.into_iter();
    while let Some(entry) = fields.next() {
        let Some(path) = entry.get(3..) else { continue };
        let xy = &entry.as_bytes()[..2];
        paths.push(path.to_owned());
        if xy.iter().any(|b| matches!(b, b'R' | b'C'))
            && let Some(source) = fields.next()
        {
            paths.push(source);
        }
    }
    Ok(paths)
}

/// The incoming paths that are a local path, or a folder above or below one.
pub fn overlapping(local: &[String], incoming: &[String]) -> Vec<String> {
    let under =
        |a: &str, b: &str| a.len() > b.len() && a.starts_with(b) && a.as_bytes()[b.len()] == b'/';
    incoming
        .iter()
        .filter(|i| local.iter().any(|l| l == *i || under(l, i) || under(i, l)))
        .cloned()
        .collect()
}

/// Ignored files at the incoming paths or below them, and untracked files or symlinks at a folder
/// above one: git treats an ignored file as expendable and would overwrite it, or delete it to
/// make room for the folder. An untracked file that is not ignored is in the overlap already.
fn ignored_at(git: &Git, dir: &Utf8Path, incoming: &[String]) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for chunk in incoming.chunks(500) {
        let mut args = vec![
            "--literal-pathspecs",
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--",
        ];
        args.extend(chunk.iter().map(String::as_str));
        found.extend(git.run_z(&args)?);
    }
    let parents: std::collections::BTreeSet<&str> = incoming
        .iter()
        .flat_map(|p| p.match_indices('/').map(move |(i, _)| &p[..i]))
        .collect();
    for parent in parents {
        let on_disk = std::fs::symlink_metadata(dir.join(parent).as_std_path());
        if on_disk.is_ok_and(|m| !m.is_dir())
            && git
                .run_z(&["--literal-pathspecs", "ls-files", "-z", "--", parent])?
                .is_empty()
        {
            found.push(parent.to_owned());
        }
    }
    Ok(found)
}

/// The paths a merge of `base` into HEAD would conflict on, found without touching the lane:
/// `git merge-tree --write-tree` writes objects only.
fn test_merge(git: &Git, base: &str) -> Result<Vec<String>> {
    let args = [
        "merge-tree",
        "--write-tree",
        "--name-only",
        "--no-messages",
        "-z",
        "HEAD",
        base,
    ];
    let out = git.output(&args)?;
    match out.status.code() {
        Some(0) => Ok(Vec::new()),
        Some(1) => {
            let text = String::from_utf8_lossy(&out.stdout);
            // The tree id comes first, then each conflicted path.
            let paths: Vec<String> = text
                .split('\0')
                .skip(1)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            Ok(if paths.is_empty() {
                vec!["an unnamed path".to_owned()]
            } else {
                paths
            })
        }
        _ => Err(crate::git::failure(
            crate::machine::GIT,
            git.dir(),
            &args,
            &out,
        )),
    }
}

fn first_line(out: &std::process::Output) -> String {
    let err = String::from_utf8_lossy(&out.stderr);
    let text = if err.trim().is_empty() {
        String::from_utf8_lossy(&out.stdout)
    } else {
        err
    };
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("git merge failed")
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::{
        Builds, LOCK_TRIES, Lane, Outcome, build_folders, describe, held_lock, live_in,
        overlapping, retry_while_locked, sync_one,
    };
    use crate::lanes::hold_gate_at;
    use camino::{Utf8Path, Utf8PathBuf};
    use std::path::{Path, PathBuf};

    /// A build probe that sees what it was given, in every lane.
    struct Seen(Option<&'static str>);

    impl Builds for Seen {
        fn live(&self, _: &Utf8Path) -> Option<String> {
            self.0.map(str::to_owned)
        }
    }

    fn git(dir: &std::path::Path, args: &[&str]) {
        let out = std::process::Command::new(crate::machine::GIT)
            .current_dir(dir)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .output()
            .expect("git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn the_gate_checkout_is_skipped_only_while_its_round_runs() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path().join("wt-batch3");
        std::fs::create_dir(&dir).expect("dir");
        git(&dir, &["init", "-q", "-b", "batch"]);
        // The merge sync_one makes runs without this test's -c, so its identity is the repo's own.
        git(&dir, &["config", "user.name", "t"]);
        git(&dir, &["config", "user.email", "t@t"]);
        std::fs::write(dir.join("a.txt"), "a\n").expect("a");
        git(&dir, &["add", "a.txt"]);
        git(&dir, &["commit", "-q", "-m", "one"]);
        git(&dir, &["branch", "base"]);
        std::fs::write(dir.join("b.txt"), "b\n").expect("b");
        git(&dir, &["add", "b.txt"]);
        git(&dir, &["commit", "-q", "-m", "two"]);
        git(&dir, &["switch", "-q", "base"]);
        git(&dir, &["switch", "-q", "-c", "gate", "HEAD"]);
        std::fs::write(dir.join("c.txt"), "c\n").expect("c");
        git(&dir, &["add", "c.txt"]);
        git(&dir, &["commit", "-q", "-m", "three"]);
        let path = Utf8PathBuf::from_path_buf(dir.canonicalize().expect("canon")).expect("utf8");
        let lane = Lane {
            path,
            branch: Some("gate".into()),
            is_main: false,
            is_gate: true,
            clean: true,
        };
        let asked = std::cell::Cell::new(0);
        let busy = || {
            asked.set(asked.get() + 1);
            None
        };
        assert_eq!(
            sync_one(&lane, "batch", &busy, &Seen(None), false).expect("busy"),
            Outcome::Skipped("the gate's round runs".into())
        );
        assert_eq!(asked.get(), 1, "asked when the gate's checkout is reached");
        let lock = tmp.path().join("checkout.lock");
        std::fs::write(&lock, "").expect("lock");
        let free = || hold_gate_at(&tmp.path().join("no-marker"), &lock);
        assert_eq!(
            sync_one(&lane, "batch", &free, &Seen(None), false).expect("free"),
            Outcome::Merged
        );
        // A child another test forks shares a dropped descriptor until it starts its program.
        let after = std::fs::File::open(&lock).expect("open");
        let free = (0..100).any(|_| {
            after.try_lock().is_ok() || {
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            }
        });
        assert!(free, "the hold is released once the merge is done");
    }

    #[test]
    fn a_lane_with_a_live_build_is_skipped_untouched_and_a_current_one_is_not_asked() {
        let tmp = tempfile::tempdir().expect("tmp");
        let dir = tmp.path().join("wt-built");
        std::fs::create_dir(&dir).expect("dir");
        git(&dir, &["init", "-q", "-b", "batch"]);
        git(&dir, &["config", "user.name", "t"]);
        git(&dir, &["config", "user.email", "t@t"]);
        std::fs::write(dir.join("a.txt"), "a\n").expect("a");
        git(&dir, &["add", "a.txt"]);
        git(&dir, &["commit", "-q", "-m", "one"]);
        git(&dir, &["switch", "-q", "-c", "work"]);
        git(&dir, &["switch", "-q", "batch"]);
        std::fs::write(dir.join("b.txt"), "b\n").expect("b");
        git(&dir, &["add", "b.txt"]);
        git(&dir, &["commit", "-q", "-m", "two"]);
        git(&dir, &["switch", "-q", "work"]);
        let path = Utf8PathBuf::from_path_buf(dir.canonicalize().expect("canon")).expect("utf8");
        let head = || {
            let out = std::process::Command::new(crate::machine::GIT)
                .current_dir(&dir)
                .args(["rev-parse", "HEAD"])
                .output()
                .expect("git");
            String::from_utf8_lossy(&out.stdout).trim().to_owned()
        };
        let before = head();
        let lane = Lane {
            path,
            branch: Some("work".into()),
            is_main: false,
            is_gate: false,
            clean: true,
        };
        let never = || panic!("only the gate's checkout asks for its hold");
        let live = Seen(Some(
            "cargo holds /b/hylla-build-wt-built/debug/.cargo-lock",
        ));
        assert_eq!(
            sync_one(&lane, "batch", &never, &live, false).expect("live"),
            Outcome::Skipped(
                "a build is running in it (cargo holds /b/hylla-build-wt-built/debug/.cargo-lock); sync it again when the run ends"
                    .into()
            )
        );
        assert_eq!(
            sync_one(&lane, "batch", &never, &live, true).expect("keep conflict"),
            Outcome::Skipped(
                "a build is running in it (cargo holds /b/hylla-build-wt-built/debug/.cargo-lock); sync it again when the run ends"
                    .into()
            ),
            "--keep-conflict skips it the same way"
        );
        assert_eq!(head(), before, "a skipped lane is untouched");
        assert_eq!(
            sync_one(&lane, "batch", &never, &Seen(None), false).expect("free"),
            Outcome::Merged
        );
        assert_eq!(
            sync_one(&lane, "batch", &never, &live, false).expect("current"),
            Outcome::Current,
            "a lane that holds main needs no merge, so a build there is no reason to skip it"
        );
    }

    /// Makes the build folder `folder` as cargo leaves one: a profile folder with cargo's lock
    /// file. Hands back the lock file's path.
    fn cargo_folder(folder: &Path) -> PathBuf {
        std::fs::create_dir_all(folder.join("debug/deps")).expect("deps");
        let lock = folder.join("debug/.cargo-lock");
        std::fs::write(&lock, "").expect("lock");
        lock
    }

    /// Holds the lock file at `lock` as a running cargo does, until the file drops.
    fn hold(lock: &Path) -> std::fs::File {
        let file = std::fs::File::open(lock).expect("open lock");
        file.try_lock().expect("the test holds the lock");
        file
    }

    #[test]
    fn only_a_cargo_lock_another_holder_keeps_reads_as_a_live_build() {
        // (case, folders made, the folder whose lock is held, a build is seen)
        let cases: [(&str, &[&str], Option<&str>, bool); 5] = [
            ("held lock", &[""], Some(""), true),
            ("lock present, not held", &[""], None, false),
            ("no build folder", &[], None, false),
            (
                "the -tauri sibling held",
                &["", "-tauri"],
                Some("-tauri"),
                true,
            ),
            ("both present, none held", &["", "-tauri"], None, false),
        ];
        for (case, made, held, want) in cases {
            let tmp = tempfile::tempdir().expect("tmp");
            let base = tmp.path().join("hylla-build-wt-x");
            let folders: Vec<PathBuf> = ["", "-tauri", "-mobile"]
                .iter()
                .map(|s| PathBuf::from(format!("{}{s}", base.display())))
                .collect();
            let mut locks = Vec::new();
            for suffix in made {
                locks.push((
                    *suffix,
                    cargo_folder(&PathBuf::from(format!("{}{suffix}", base.display()))),
                ));
            }
            let holding = held.map(|h| {
                let (_, lock) = locks.iter().find(|(s, _)| *s == h).expect("made");
                (hold(lock), lock.clone())
            });
            let seen = live_in(&folders);
            assert_eq!(seen.is_some(), want, "{case}: {seen:?}");
            if let Some((_, lock)) = &holding {
                assert_eq!(
                    seen,
                    Some(format!("cargo holds {}", lock.display())),
                    "{case}"
                );
            }
            for missing in ["", "-tauri", "-mobile"]
                .into_iter()
                .filter(|s| !made.contains(s))
            {
                assert!(
                    !Path::new(&format!("{}{missing}", base.display())).exists(),
                    "{case}: a look makes no folder"
                );
            }
        }
    }

    #[test]
    fn a_lanes_build_folders_are_its_named_one_or_target_with_siblings_and_its_tauri_one() {
        let tmp = tempfile::tempdir().expect("tmp");
        let lane = Utf8PathBuf::from_path_buf(tmp.path().canonicalize().expect("canon"))
            .expect("utf8")
            .join("wt-x");
        std::fs::create_dir_all(lane.join(".hylla")).expect("hylla");
        let p = |s: &str| PathBuf::from(s);
        let t = |s: &str| PathBuf::from(format!("{lane}/{s}"));
        assert_eq!(
            build_folders(&lane).expect("no file"),
            vec![t("target"), t("target-tauri"), t("target-mobile")],
            "no build file: cargo's own target folder"
        );
        std::fs::write(
            lane.join(".hylla/cargo-build.toml"),
            "[build]\ntarget-dir = \"/b/hylla-build-wt-x\"\njobs = 6\n",
        )
        .expect("build file");
        assert_eq!(
            build_folders(&lane).expect("build file"),
            vec![
                p("/b/hylla-build-wt-x"),
                p("/b/hylla-build-wt-x-tauri"),
                p("/b/hylla-build-wt-x-mobile")
            ]
        );
        std::fs::write(
            lane.join(".hylla/cargo-tauri.toml"),
            "[build]\ntarget-dir = \"/g/hylla-build-wt-x-tauri\"\n",
        )
        .expect("tauri file");
        assert_eq!(
            build_folders(&lane).expect("tauri file").last(),
            Some(&p("/g/hylla-build-wt-x-tauri"))
        );
    }

    const GIT_LOCK_WORDS: &str =
        "fatal: Unable to create '/r/.git/worktrees/l/index.lock': File exists.";

    #[test]
    fn a_held_lock_is_tried_again_and_every_other_outcome_is_not() {
        use Outcome::{Aborted, Current, Locked, Merged};
        let conflict = "conflict, merge aborted (CONFLICT (content): Merge conflict in a.txt)";
        // Each try gives: L the lock held, E git's lock words as an error, M merged, C a real
        // conflict, X another error. Each look after a pause finds: y current, n not, ! an error.
        // (case, tries, looks, outcome, pauses)
        let cases = [
            ("free at once", "M", "", Merged, 0),
            ("held once, then free", "LM", "n", Merged, 1),
            ("held once as git's error, then free", "EM", "n", Merged, 1),
            ("held, then found current", "L", "y", Current, 1),
            ("held, a look that fails, then free", "LM", "!", Merged, 1),
            ("held to the end", "LLLLL", "nnnn", Locked, 4),
            ("held to the end as git's error", "EEEEE", "nnnn", Locked, 4),
            ("a real conflict", "C", "", Aborted(conflict.into()), 0),
            (
                "another error",
                "X",
                "",
                Aborted("error: no such lane".into()),
                0,
            ),
        ];
        for (case, tries, looks, want, pauses) in cases {
            let mut tries_left = tries.chars();
            let mut looks_left = looks.chars();
            let paused = std::cell::Cell::new(0);
            let got = retry_while_locked(
                || match tries_left.next() {
                    Some('L') => Ok(Locked),
                    Some('E') => Err(crate::Error::Failed(GIT_LOCK_WORDS.into())),
                    Some('M') => Ok(Merged),
                    Some('C') => Ok(Aborted(conflict.into())),
                    Some('X') => Err(crate::Error::Failed("no such lane".into())),
                    other => panic!("{case}: one try too many ({other:?})"),
                },
                || match looks_left.next() {
                    Some('y') => Ok(true),
                    Some('n') => Ok(false),
                    Some('!') => Err(crate::Error::Failed("git failed".into())),
                    other => panic!("{case}: one look too many ({other:?})"),
                },
                || paused.set(paused.get() + 1),
            );
            assert_eq!(got, want, "{case}");
            assert_eq!(paused.get(), pauses, "{case}");
            assert_eq!(tries_left.next(), None, "{case}: every try was made");
            assert_eq!(looks_left.next(), None, "{case}: every look was made");
        }
        assert_eq!(LOCK_TRIES, 5, "the table's ends hold five tries");
    }

    #[test]
    fn only_gits_words_for_a_held_index_lock_count_as_held() {
        let cases = [
            ("git's words", GIT_LOCK_WORDS, true),
            (
                "git's words inside a command error",
                "git -C /l merge failed (exit 128): fatal: Unable to create '/l/index.lock': File exists. | Another git process seems to be running",
                true,
            ),
            ("another file exists", "fatal: '/l/x' File exists", false),
            ("the lock file named alone", "index.lock removed", false),
            (
                "a conflict",
                "CONFLICT (content): Merge conflict in a.txt",
                false,
            ),
        ];
        for (case, text, want) in cases {
            assert_eq!(held_lock(text), want, "{case}");
        }
    }

    #[test]
    fn a_lock_held_to_the_end_names_the_lane_and_how_to_try_again() {
        let lane = camino::Utf8Path::new("/lanes/wt-a");
        assert_eq!(
            describe(lane, &Outcome::Locked),
            "skipped: another git process holds its lock; run lane sync --as <your name> --lane /lanes/wt-a again"
        );
    }

    #[test]
    fn overlap_is_the_same_path_or_a_folder_above_or_below_it() {
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>();
        let local = s(&["a.txt", "docs/x.md", "tools"]);
        let incoming = s(&["a.txt", "docs", "tools/b.rs", "a.txt2", "docsx/y", "b.txt"]);
        assert_eq!(
            overlapping(&local, &incoming),
            s(&["a.txt", "docs", "tools/b.rs"])
        );
    }
}
