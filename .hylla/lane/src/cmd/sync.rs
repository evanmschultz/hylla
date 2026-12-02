//! `lane sync`: one fetch, then `origin/main` merged into each lane asked for. A lane is
//! skipped and named when it is busy, detached, the gate's checkout during a round, or when its
//! uncommitted, untracked or ignored files sit at a path main brings. A conflict is aborted, so the
//! lane is as it was, unless the caller asked to keep it for one lane. A lane with uncommitted
//! changes to tracked files is test-merged first and merged only when the test is clean, so no
//! abort ever runs over its changes. A lane whose index lock another git process holds is tried
//! again a few times, and named as skipped when the lock stays held.

use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};

use crate::cmd::commit::unmerged;
use crate::cmd::few;
use crate::git::Git;
use crate::lanes::{GateHold, Here, Lane, Repo, hold_gate};
use crate::name::SessionName;
use crate::rules::{Cmd, decide};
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
}

/// Tries of one lane whose index lock another git process holds, and the pause before each new
/// try: two runs of `lane land` sync the same lanes at the same time.
const LOCK_TRIES: u32 = 5;
const LOCK_PAUSE: Duration = Duration::from_secs(2);

/// Merges `origin/main` into the target lanes. With `keep_conflict`, a conflict is left in
/// progress for an orch to resolve; the caller passes it only with one named lane.
pub fn run(cwd: &Utf8Path, name: &str, target: &Target<'_>, keep_conflict: bool) -> Result<Done> {
    let name = SessionName::parse(name)?;
    decide(&name, Cmd::Sync, None)?;
    let here = Here::find(cwd)?;
    let repo = Repo::load(&here)?;
    let lanes: Vec<&Lane> = match target {
        Target::Here => vec![repo.lane(&here.top)?],
        Target::Lane(p) => vec![repo.lane(p)?],
        Target::All => repo.lanes.iter().collect(),
    };
    let outcomes = sync_lanes(&repo, &lanes, keep_conflict)?;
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
    repo.main_git().run(&["fetch", "--quiet", REMOTE])?;
    let base = format!("{REMOTE}/{DEFAULT_BRANCH}");
    let pause = crate::machine::test_step().unwrap_or(LOCK_PAUSE);
    let mut outcomes = Vec::new();
    for lane in lanes {
        let git = lane.git();
        let outcome = retry_while_locked(
            || sync_one(lane, &base, &hold_gate, keep_conflict),
            || git.is_ancestor(&base, "HEAD"),
            || std::thread::sleep(pause),
        );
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
            "skipped: another git process holds its lock; run lane sync --as orch --lane {lane} again"
        ),
    }
}

/// `hold_gate` is asked only when the lane is the gate's checkout, at the moment it is reached;
/// its hold lives until this returns, so it spans the merge.
fn sync_one(
    lane: &Lane,
    base: &str,
    hold_gate: &dyn Fn() -> Option<GateHold>,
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
            Outcome::Merged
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
        return Ok(Outcome::Merged);
    }
    let why = first_line(&out);
    // Git refused before the merge began, so there is nothing to abort; a merge in progress seen
    // now is the lock holder's own.
    if held_lock(&why) {
        return Ok(Outcome::Locked);
    }
    if keep_conflict && git.operation()? == Some("merge") {
        return Ok(Outcome::Kept(unmerged(&git)?));
    }
    if git.operation()?.is_some() {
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
        LOCK_TRIES, Lane, Outcome, describe, held_lock, overlapping, retry_while_locked, sync_one,
    };
    use crate::lanes::hold_gate_at;
    use camino::Utf8PathBuf;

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
            sync_one(&lane, "batch", &busy, false).expect("busy"),
            Outcome::Skipped("the gate's round runs".into())
        );
        assert_eq!(asked.get(), 1, "asked when the gate's checkout is reached");
        let lock = tmp.path().join("checkout.lock");
        std::fs::write(&lock, "").expect("lock");
        let free = || hold_gate_at(&tmp.path().join("no-marker"), &lock);
        assert_eq!(
            sync_one(&lane, "batch", &free, false).expect("free"),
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
            "skipped: another git process holds its lock; run lane sync --as orch --lane /lanes/wt-a again"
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
