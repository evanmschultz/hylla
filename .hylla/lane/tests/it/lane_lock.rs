//! The lane lock: two lane commands never change one lane at once, a merge another process
//! started is never aborted, and a merge whose index or files do not match its new head is named
//! loudly.

use std::io::{BufRead as _, BufReader, Read as _};
use std::process::Stdio;

use crate::common;

use camino::Utf8Path;
use common::{BIN, Fixture, code, stderr, stdout};

const HOLDER: &str = "sync pid 4242 since 2026-12-02T07:00:00Z\n";
const NAMED: &str = "lane sync, pid 4242, since 2026-12-02T07:00:00Z";

fn waiting(lane: &Utf8Path) -> String {
    format!("{lane}: another lane command holds this lane ({NAMED}); waiting\n")
}

/// The wait step of a tool that a test lets go of while it waits: 31 tries of 1 s give a loaded
/// machine about 30 s between the waiting line and the next try, and the tool takes the lane
/// within 1 s of its release.
const WAIT_STEP_MS: &str = "1000";

/// Runs the tool with `args` in `cwd` with a wait step of [`WAIT_STEP_MS`], and runs `on_wait`
/// once the tool prints its waiting line. `on_wait` only lets go of the lane, so the tool's wait
/// never runs out on a slow machine. Hands back the exit code, stdout and stderr.
fn run_until_waiting(
    fx: &Fixture,
    cwd: &Utf8Path,
    args: &[&str],
    on_wait: impl FnOnce(),
) -> (i32, String, String) {
    let mut child = fx
        .cmd(BIN, cwd)
        .args(args)
        .env("LANE_TEST_POLL_MS", WAIT_STEP_MS)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn lane");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
    let mut seen = String::new();
    let mut on_wait = Some(on_wait);
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).expect("read") == 0 {
            break;
        }
        seen.push_str(&line);
        if line.ends_with("; waiting\n")
            && let Some(f) = on_wait.take()
        {
            f();
            break;
        }
    }
    reader.read_to_string(&mut seen).expect("rest");
    let out = child.wait_with_output().expect("wait");
    (code(&out), seen, stderr(&out))
}

fn parents(fx: &Fixture, lane: &Utf8Path) -> usize {
    fx.git_text(lane, &["rev-list", "--parents", "-n1", "HEAD"])
        .split_whitespace()
        .count()
        - 1
}

fn clean(fx: &Fixture, lane: &Utf8Path) -> bool {
    fx.git_text(lane, &["status", "--porcelain", "--untracked-files=all"])
        .is_empty()
        && fx.git_code(lane, &["diff", "--cached", "--quiet"]) == 0
}

#[test]
fn a_second_sync_of_one_lane_waits_for_the_first_then_merges_or_finds_it_current() {
    // (case, whether the holder merges main itself before it lets go, the line after the wait)
    let cases = [
        ("the holder lets go", false, "merged"),
        ("the holder merged main first", true, "already current"),
    ];
    for (case, holder_merges, line) in cases {
        let fx = Fixture::new();
        let lane = fx.make_lane("turns-l");
        fx.commit_in(&lane, "own.txt", "mine\n");
        let tip = fx.advance_origin("c.txt", "c\n");
        let lock = fx.hold_lane_lock(&lane, HOLDER);
        // The holder's merge is done under its hold before the second sync starts, so the
        // second sync's wait covers only the release.
        if holder_merges {
            fx.git(&lane, &["fetch", "-q", "origin"]);
            fx.git(&lane, &["merge", "-q", "--no-edit", "origin/main"]);
        }
        let (exit, out, err) = run_until_waiting(
            &fx,
            &fx.main,
            &["sync", "--as", "orch", "--lane", lane.as_str()],
            || drop(lock),
        );
        assert_eq!(exit, 0, "{case}: {out}\n{err}");
        assert!(out.contains(&waiting(&lane)), "{case}: {out}");
        assert!(out.contains(&format!("{lane} {line}\n")), "{case}: {out}");
        assert_eq!(
            fx.git_code(&lane, &["merge-base", "--is-ancestor", &tip, "HEAD"]),
            0,
            "{case}"
        );
        assert_eq!(parents(&fx, &lane), 2, "{case}: HEAD is the merge");
        assert!(clean(&fx, &lane), "{case}: index and files match HEAD");
    }
}

#[test]
fn a_sync_whose_wait_runs_out_skips_the_lane_untouched_and_names_the_holder() {
    let fx = Fixture::new();
    let lane = fx.make_lane("held-l");
    fx.commit_in(&lane, "own.txt", "mine\n");
    let head = fx.head(&lane);
    fx.advance_origin("c.txt", "c\n");
    let lock = fx.hold_lane_lock(&lane, HOLDER);
    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--lane", lane.as_str()]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(text.contains(&waiting(&lane)), "{text}");
    assert!(
        text.contains(&format!(
            "{lane} skipped: another lane command holds this lane ({NAMED}); still held after 60 s\n"
        )),
        "{text}"
    );
    assert_eq!(fx.head(&lane), head);
    assert!(clean(&fx, &lane));
    drop(lock);
}

#[test]
fn a_merge_another_process_started_is_never_aborted_and_the_lane_is_named_busy() {
    // Found before the sync's own merge: the sync's first look sees it.
    let fx = Fixture::new();
    let lane = fx.make_lane("foreign-before-l");
    fx.commit_in(&lane, "own.txt", "mine\n");
    let head = fx.head(&lane);
    let tip = fx.advance_origin("c.txt", "c\n");
    let merge_head = fx.git_dir(&lane).join("MERGE_HEAD");
    std::fs::write(&merge_head, format!("{tip}\n")).expect("merge head");
    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--lane", lane.as_str()]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains(&format!("{lane} skipped: a merge is in progress\n")),
        "{}",
        stdout(&out)
    );
    assert!(merge_head.exists(), "the other merge is kept");
    assert_eq!(fx.head(&lane), head);

    // Written after the sync's checks, just before its own merge, as another merge in flight
    // does: git refuses the sync's merge, and the sync leaves the other merge as it is.
    let fx = Fixture::new();
    let lane = fx.make_lane("foreign-during-l");
    fx.commit_in(&lane, "own.txt", "mine\n");
    let head = fx.head(&lane);
    let tip = fx.advance_origin("c.txt", "c\n");
    fx.stub_git();
    fx.merge_head_appears(&tip);
    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--lane", lane.as_str()]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!(
            "{lane} skipped: busy: a merge another process started was in progress; it was left as it is (fatal: You have not concluded your merge (MERGE_HEAD exists).)\n"
        )),
        "{text}"
    );
    let merge_head = fx.git_dir(&lane).join("MERGE_HEAD");
    assert_eq!(
        std::fs::read_to_string(&merge_head).expect("MERGE_HEAD is still there"),
        format!("{tip}\n")
    );
    assert_eq!(fx.head(&lane), head);
}

#[test]
fn a_merge_whose_files_do_not_match_the_new_head_fails_loudly_and_is_not_repaired() {
    let fx = Fixture::new();
    let lane = fx.make_lane("mismatch-l");
    fx.commit_in(&lane, "own.txt", "mine\n");
    let tip = fx.advance_origin("c.txt", "c\n");
    // The hook rewrites a file main brought once the merge commit is made, as an abort of the
    // merge's files under it would leave them.
    let hooks = fx.root.join("hooks");
    std::fs::create_dir_all(&hooks).expect("hooks");
    let hook = hooks.join("post-merge");
    std::fs::write(&hook, "#!/bin/sh\nprintf 'rewritten\\n' > c.txt\n").expect("hook");
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).expect("chmod");

    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--lane", lane.as_str()]);
    assert_eq!(code(&out), 1, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains(&format!(
            "{lane} merged, but its index or files do not match its new head at 1 path (c.txt); an orch must look before any commit there; nothing was repaired\n"
        )),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        stderr(&out),
        format!(
            "lane: the index or files of {lane} do not match the new head after the merge; an orch must look before any commit there\n"
        )
    );
    assert_eq!(
        fx.git_code(&lane, &["merge-base", "--is-ancestor", &tip, "HEAD"]),
        0,
        "the merge stays"
    );
    assert_eq!(
        std::fs::read_to_string(lane.join("c.txt")).expect("c"),
        "rewritten\n",
        "nothing was repaired"
    );
}

#[test]
fn a_merge_whose_check_cannot_run_is_named_loudly_and_never_tried_again() {
    let fx = Fixture::new();
    let lane = fx.make_lane("unchecked-l");
    fx.commit_in(&lane, "own.txt", "mine\n");
    let tip = fx.advance_origin("c.txt", "c\n");
    fx.stub_git();
    // Git's words for a held index lock, which a sync's error path would otherwise try again.
    fx.diff_cached_fails("fatal: Unable to create '/x/index.lock': File exists.");
    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--lane", lane.as_str()]);
    assert_eq!(code(&out), 1, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    let named: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with(&format!("{lane} ")))
        .collect();
    assert_eq!(named.len(), 1, "one line, no second try: {text}");
    let line = named[0];
    assert!(
        line.starts_with(&format!(
            "{lane} merged, but the check that its index and files match its new head could not run (git -C {lane} diff --cached --name-only"
        )) && line.ends_with(
            "fatal: Unable to create '/x/index.lock': File exists.); an orch must look before any commit there"
        ),
        "{line}"
    );
    assert_eq!(
        stderr(&out),
        format!(
            "lane: the index and files of {lane} could not be checked against the new head after the merge; an orch must look before any commit there\n"
        )
    );
    assert_eq!(
        fx.git_code(&lane, &["merge-base", "--is-ancestor", &tip, "HEAD"]),
        0,
        "the merge stays"
    );
    assert_eq!(parents(&fx, &lane), 2, "HEAD is the merge");
}

#[test]
fn a_commit_while_another_holds_the_lane_waits_then_fails_with_the_holder_named() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    let head = fx.head(&lane);
    fx.write(&lane, "a.txt", "changed\n");
    let lock = fx.hold_lane_lock(&lane, HOLDER);
    let args = ["commit", "--as", "astra5c", "-m", "fix(lane): wait"];
    let out = fx.lane(&lane, &args);
    assert_eq!(code(&out), 1, "{}\n{}", stdout(&out), stderr(&out));
    assert_eq!(stdout(&out), waiting(&lane));
    assert_eq!(
        stderr(&out),
        format!(
            "lane: {lane}: another lane command holds this lane ({NAMED}); still held after 60 s\n"
        )
    );
    assert_eq!(fx.head(&lane), head);
    assert_eq!(fx.git_text(&lane, &["diff", "--cached", "--name-only"]), "");

    let (exit, out, err) = run_until_waiting(&fx, &lane, &args, || drop(lock));
    assert_eq!(exit, 0, "{out}\n{err}");
    assert!(out.starts_with(&waiting(&lane)), "{out}");
    assert_eq!(parents(&fx, &lane), 1);
    assert_ne!(
        fx.head(&lane),
        head,
        "the commit was made once the lane was free"
    );
}
