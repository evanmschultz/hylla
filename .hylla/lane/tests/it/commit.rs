//! `lane commit`: who may commit where, what gets staged, and what the commit holds.

use crate::common;

use common::{Fixture, REFUSED, code, stderr, stdout};

fn message(fx: &Fixture, dir: &camino::Utf8Path) -> String {
    let raw = fx.git_text(dir, &["cat-file", "commit", "HEAD"]);
    raw.split_once("\n\n").expect("message").1.to_owned()
}

fn files_of_head(fx: &Fixture, dir: &camino::Utf8Path) -> Vec<String> {
    fx.git_text(dir, &["show", "--name-only", "--format=", "HEAD"])
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_owner_commits_one_subject_and_nothing_else() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    let before = fx.head(&lane);
    fx.write(&lane, "a.txt", "changed\n");
    let out = fx.lane(
        &lane,
        &[
            "commit",
            "--as",
            "astra5c",
            "-m",
            "fix(lane): the subject only",
        ],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(message(&fx, &lane), "fix(lane): the subject only\n");
    let parents = fx.git_text(&lane, &["rev-list", "--parents", "-n1", "HEAD"]);
    assert_eq!(parents.split_whitespace().nth(1), Some(before.as_str()));
    assert!(
        stdout(&out).starts_with(&fx.head(&lane)),
        "{}",
        stdout(&out)
    );
}

#[test]
fn a_retry_after_a_lost_reply_finds_its_own_commit() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "a.txt", "changed\n");
    let args = ["commit", "--as", "astra5c", "-m", "fix(lane): once"];
    assert_eq!(code(&fx.lane(&lane, &args)), 0);
    let head = fx.head(&lane);
    let again = fx.lane(&lane, &args);
    assert_eq!(code(&again), 0, "{}", stderr(&again));
    assert!(
        stdout(&again).contains("already committed"),
        "{}",
        stdout(&again)
    );
    assert_eq!(fx.head(&lane), head);
    let other = fx.lane(
        &lane,
        &["commit", "--as", "astra5c", "-m", "fix(lane): other"],
    );
    assert_eq!(code(&other), REFUSED, "{}", stderr(&other));
    assert!(
        stderr(&other).contains("Nothing to commit"),
        "{}",
        stderr(&other)
    );
}

#[test]
fn someone_elses_lane_is_refused() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "orion");
    let before = fx.head(&lane);
    fx.write(&lane, "a.txt", "changed\n");
    let out = fx.lane(&lane, &["commit", "--as", "astra5c", "-m", "fix: x"]);
    assert_eq!(code(&out), REFUSED);
    assert!(
        stderr(&out).contains("belongs to orion"),
        "{}",
        stderr(&out)
    );
    assert_eq!(fx.head(&lane), before);
    assert_eq!(fx.git_text(&lane, &["diff", "--cached", "--name-only"]), "");
}

#[test]
fn a_lane_with_no_owner_refuses_a_builder() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.write(&lane, "a.txt", "changed\n");
    let out = fx.lane(&lane, &["commit", "--as", "astra5c", "-m", "fix: x"]);
    assert_eq!(code(&out), REFUSED);
    assert!(stderr(&out).contains("lane own"), "{}", stderr(&out));
}

#[test]
fn nobody_commits_in_the_main_checkout() {
    let fx = Fixture::new();
    let before = fx.head(&fx.main);
    fx.write(&fx.main, "a.txt", "changed\n");
    let out = fx.lane(&fx.main, &["commit", "--as", "orch", "-m", "fix: x"]);
    assert_eq!(code(&out), REFUSED);
    assert!(
        stderr(&out).contains("never go on main"),
        "{}",
        stderr(&out)
    );
    assert_eq!(fx.head(&fx.main), before);
}

#[test]
fn a_bad_subject_or_name_is_refused() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "a.txt", "changed\n");
    for subject in [
        "Fix: x",
        "fix: x\n\nbody",
        "fix: x\nSigned-off-by: a",
        "wip",
    ] {
        let out = fx.lane(&lane, &["commit", "--as", "astra5c", "-m", subject]);
        assert_eq!(code(&out), REFUSED, "{subject:?}");
        assert!(
            stderr(&out).contains("conventional subject"),
            "{}",
            stderr(&out)
        );
    }
    let out = fx.lane(&lane, &["commit", "--as", "Astra", "-m", "fix: x"]);
    assert_eq!(code(&out), REFUSED);
    assert!(stderr(&out).contains("--as"), "{}", stderr(&out));
}

#[test]
fn named_paths_only_are_staged() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "a.txt", "changed\n");
    fx.write(&lane, "b.txt", "changed\n");
    fx.write(&lane, "u.txt", "new\n");
    let out = fx.lane(
        &lane,
        &["commit", "--as", "astra5c", "-m", "fix: a only", "a.txt"],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(files_of_head(&fx, &lane), ["a.txt"]);
    let status = fx.git_text(&lane, &["status", "--porcelain"]);
    assert!(status.contains(" M b.txt"), "{status}");
    assert!(status.contains("?? u.txt"), "{status}");
}

#[test]
fn a_relative_path_is_read_from_where_lane_runs() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "sub/c.txt", "new\n");
    fx.write(&lane, "c.txt", "top\n");
    let out = fx.lane(
        &lane.join("sub"),
        &["commit", "--as", "astra5c", "-m", "feat: c", "c.txt"],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(files_of_head(&fx, &lane), ["sub/c.txt"]);
}

#[test]
fn with_no_paths_tracked_changes_are_staged_and_untracked_files_refuse() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "a.txt", "changed\n");
    fx.write(&lane, "scratch.txt", "junk\n");
    let before = fx.head(&lane);
    let out = fx.lane(&lane, &["commit", "--as", "astra5c", "-m", "fix: x"]);
    assert_eq!(code(&out), REFUSED);
    assert!(stderr(&out).contains("scratch.txt"), "{}", stderr(&out));
    assert_eq!(fx.head(&lane), before);
    std::fs::remove_file(lane.join("scratch.txt")).expect("rm scratch");
    std::fs::remove_file(lane.join("b.txt")).expect("rm b");
    let out = fx.lane(&lane, &["commit", "--as", "astra5c", "-m", "fix: x"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let mut files = files_of_head(&fx, &lane);
    files.sort();
    assert_eq!(files, ["a.txt", "b.txt"]);
}

#[test]
fn a_staged_file_that_was_not_named_is_refused() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "a.txt", "changed\n");
    fx.write(&lane, "b.txt", "changed\n");
    fx.git(&lane, &["add", "b.txt"]);
    let before = fx.head(&lane);
    let out = fx.lane(
        &lane,
        &["commit", "--as", "astra5c", "-m", "fix: a", "a.txt"],
    );
    assert_eq!(code(&out), REFUSED);
    assert!(stderr(&out).contains("b.txt"), "{}", stderr(&out));
    assert_eq!(fx.head(&lane), before);
}

#[test]
fn a_staged_rename_does_not_hide_its_deletion() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.git(&lane, &["mv", "a.txt", "y.txt"]);
    let before = fx.head(&lane);
    let out = fx.lane(
        &lane,
        &["commit", "--as", "astra5c", "-m", "fix: y only", "y.txt"],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(stderr(&out).contains("a.txt"), "{}", stderr(&out));
    assert_eq!(fx.head(&lane), before);
}

#[test]
fn a_subject_that_came_in_from_main_is_not_a_retry() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.advance_origin("c.txt", "c\n");
    fx.git(&fx.main, &["fetch", "-q", "origin"]);
    fx.git(&lane, &["merge", "-q", "--ff-only", "origin/main"]);
    let out = fx.lane(
        &lane,
        &["commit", "--as", "astra5c", "-m", "chore: move origin"],
    );
    assert_eq!(code(&out), REFUSED, "{}", stdout(&out));
    assert!(
        stderr(&out).contains("Nothing to commit"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn an_orch_commits_in_any_lane() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "a.txt", "changed\n");
    let out = fx.lane(&lane, &["commit", "--as", "orch2", "-m", "fix: by orch"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let other = fx.make_lane("feat-b");
    fx.write(&other, "a.txt", "changed\n");
    let out = fx.lane(&other, &["commit", "--as", "orch", "-m", "fix: no owner"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
}

#[test]
fn paths_are_literal_never_flags_or_patterns() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "a.txt", "changed\n");
    for name in ["-x", "*", ":(exclude)x"] {
        fx.write(&lane, name, "literal\n");
        let out = fx.lane(
            &lane,
            &[
                "commit",
                "--as",
                "astra5c",
                "-m",
                "fix: one file",
                "--",
                name,
            ],
        );
        assert_eq!(code(&out), 0, "{name}: {}", stderr(&out));
        assert_eq!(files_of_head(&fx, &lane), [name], "{name}");
    }
    let before = fx.head(&lane);
    let out = fx.lane(
        &lane,
        &["commit", "--as", "astra5c", "-m", "fix: all", "--", ":/"],
    );
    assert_ne!(code(&out), 0, "{}", stdout(&out));
    assert_eq!(fx.head(&lane), before);
    assert_eq!(fx.git_text(&lane, &["diff", "--cached", "--name-only"]), "");
    assert!(
        fx.git_text(&lane, &["status", "--porcelain"])
            .contains(" M a.txt")
    );
}

#[test]
fn a_path_outside_the_lane_is_refused() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "a.txt", "changed\n");
    let outside = fx.main.join("a.txt");
    for path in ["../wt-x/a.txt", outside.as_str(), ".git/config"] {
        let out = fx.lane(&lane, &["commit", "--as", "astra5c", "-m", "fix: x", path]);
        assert_eq!(code(&out), REFUSED, "{path}: {}", stderr(&out));
    }
}

#[test]
fn a_lane_in_the_middle_of_a_merge_is_refused() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.set_owner("feat-a", "astra5c");
    fx.write(&lane, "a.txt", "changed\n");
    let git_dir = fx.git_text(&lane, &["rev-parse", "--absolute-git-dir"]);
    let head = fx.head(&lane);
    std::fs::write(
        format!("{}/MERGE_HEAD", git_dir.trim()),
        format!("{head}\n"),
    )
    .expect("mark");
    let out = fx.lane(&lane, &["commit", "--as", "astra5c", "-m", "fix: x"]);
    assert_eq!(code(&out), REFUSED);
    assert!(
        stderr(&out).contains("middle of a merge"),
        "{}",
        stderr(&out)
    );
    assert_eq!(fx.head(&lane), head);
}

#[test]
fn a_detached_lane_is_refused() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    fx.git(&lane, &["switch", "-q", "--detach"]);
    fx.write(&lane, "a.txt", "changed\n");
    let out = fx.lane(&lane, &["commit", "--as", "orch", "-m", "fix: x"]);
    assert_eq!(code(&out), REFUSED);
    assert!(stderr(&out).contains("no branch"), "{}", stderr(&out));
}
