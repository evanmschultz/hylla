//! `lane sync`: one fetch, then origin/main merged into clean lanes only.

mod common;

use common::{Fixture, code, stderr, stdout};

#[test]
fn clean_lanes_merge_dirty_ones_are_skipped_and_a_conflict_is_aborted() {
    let fx = Fixture::new();
    let clean = fx.make_lane("clean-l");
    let dirty = fx.make_lane("dirty-l");
    let conflict = fx.make_lane("conflict-l");
    let untracked = fx.make_lane("untracked-l");
    fx.commit_in(&clean, "own.txt", "mine\n");
    fx.write(&dirty, "b.txt", "local edit\n");
    let conflict_head = fx.commit_in(&conflict, "a.txt", "one\nTWO here\nthree\n");
    fx.write(&untracked, "scratch.txt", "kept\n");
    let dirty_head = fx.head(&dirty);
    let tip = fx.advance_origin("a.txt", "one\nTWO there\nthree\n");

    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--all"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(text.contains(&format!("{clean} merged")), "{text}");
    assert!(text.contains(&format!("{untracked} merged")), "{text}");
    assert!(text.contains(&format!("{} merged", fx.main)), "{text}");
    assert!(
        text.contains(&format!("{dirty} skipped: uncommitted changes")),
        "{text}"
    );
    assert!(
        text.contains(&format!("{conflict} aborted: conflict")),
        "{text}"
    );

    assert_eq!(
        fx.git_code(&clean, &["merge-base", "--is-ancestor", &tip, "HEAD"]),
        0
    );
    assert_eq!(fx.head(&fx.main), tip);
    assert_eq!(fx.head(&dirty), dirty_head);
    assert_eq!(
        std::fs::read_to_string(dirty.join("b.txt")).expect("b"),
        "local edit\n"
    );
    assert_eq!(fx.head(&conflict), conflict_head);
    assert_eq!(fx.git_text(&conflict, &["status", "--porcelain"]), "");
    let git_dir = fx.git_text(&conflict, &["rev-parse", "--absolute-git-dir"]);
    assert!(
        !std::path::Path::new(git_dir.trim())
            .join("MERGE_HEAD")
            .exists()
    );
    assert!(untracked.join("scratch.txt").exists());
}

#[test]
fn one_lane_merges_and_a_second_run_finds_it_current() {
    let fx = Fixture::new();
    let lane = fx.make_lane("one-l");
    let other = fx.make_lane("other-l");
    let tip = fx.advance_origin("c.txt", "c\n");
    let args = ["sync", "--as", "orch", "--lane", lane.as_str()];
    let out = fx.lane(&fx.main, &args);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(fx.head(&lane), tip);
    assert_ne!(fx.head(&other), tip);
    let again = fx.lane(&fx.main, &args);
    assert_eq!(code(&again), 0, "{}", stderr(&again));
    assert!(
        stdout(&again).contains("already current"),
        "{}",
        stdout(&again)
    );
    let here = fx.lane(&other, &["sync", "--as", "orch"]);
    assert_eq!(code(&here), 0, "{}", stderr(&here));
    assert_eq!(fx.head(&other), tip);
}

#[test]
fn a_detached_lane_is_skipped() {
    let fx = Fixture::new();
    let lane = fx.make_lane("det-l");
    fx.git(&lane, &["switch", "-q", "--detach"]);
    fx.advance_origin("c.txt", "c\n");
    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--lane", lane.as_str()]);
    assert_eq!(code(&out), 3, "{}", stderr(&out));
    assert!(
        stdout(&out).contains("skipped: no branch"),
        "{}",
        stdout(&out)
    );
}
