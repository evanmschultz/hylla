//! A conflicted merge of main, kept by `lane sync --keep-conflict` and finished by
//! `lane commit --conclude-merge`.

use crate::common;

use camino::{Utf8Path, Utf8PathBuf};
use common::{Fixture, REFUSED, code, stderr, stdout};

fn merge_head_exists(fx: &Fixture, dir: &Utf8Path) -> bool {
    let git_dir = fx.git_text(dir, &["rev-parse", "--absolute-git-dir"]);
    std::path::Path::new(git_dir.trim())
        .join("MERGE_HEAD")
        .exists()
}

/// A lane whose change to a.txt conflicts with origin's; returns the lane, its head and origin's
/// tip.
fn conflicted(fx: &Fixture, branch: &str) -> (Utf8PathBuf, String, String) {
    let lane = fx.make_lane(branch);
    let head = fx.commit_in(&lane, "a.txt", "one\nTWO here\nthree\n");
    let tip = fx.advance_origin("a.txt", "one\nTWO there\nthree\n");
    (lane, head, tip)
}

#[test]
fn a_kept_conflict_is_left_in_progress_and_concluded_with_gits_message() {
    let fx = Fixture::new();
    let (lane, head, tip) = conflicted(&fx, "feat-m");
    fx.set_owner("feat-m", "astra5c");

    let out = fx.lane(
        &fx.main,
        &["sync", "--as", "orch", "--keep-conflict", lane.as_str()],
    );
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!(
            "{lane} conflict kept, merge in progress in: a.txt;"
        )),
        "{text}"
    );
    assert!(text.contains("--conclude-merge"), "{text}");
    assert!(merge_head_exists(&fx, &lane));
    assert_eq!(fx.head(&lane), head);

    let unresolved = fx.lane(&lane, &["commit", "--as", "orch", "--conclude-merge"]);
    assert_eq!(code(&unresolved), REFUSED, "{}", stderr(&unresolved));
    assert!(
        stderr(&unresolved).contains("Conflicts are still unresolved in a.txt;"),
        "{}",
        stderr(&unresolved)
    );
    assert_eq!(fx.head(&lane), head);

    fx.write(&lane, "a.txt", "one\nTWO both\nthree\n");
    fx.git(&lane, &["add", "a.txt"]);

    let builder = fx.lane(&lane, &["commit", "--as", "astra5c", "--conclude-merge"]);
    assert_eq!(code(&builder), REFUSED, "{}", stderr(&builder));
    assert!(
        stderr(&builder)
            .contains("Only a session whose declared agent type is orch may run lane commit --conclude-merge; ask your orch"),
        "{}",
        stderr(&builder)
    );
    assert!(merge_head_exists(&fx, &lane));

    let done = fx.lane(&lane, &["commit", "--as", "orch", "--conclude-merge"]);
    assert_eq!(code(&done), 0, "{}", stderr(&done));
    let merge = fx.head(&lane);
    assert!(stdout(&done).starts_with(&merge), "{}", stdout(&done));
    let parents = fx.git_text(&lane, &["rev-list", "--parents", "-n1", "HEAD"]);
    let parents: Vec<&str> = parents.split_whitespace().skip(1).collect();
    assert_eq!(parents, [head.as_str(), tip.as_str()]);
    let raw = fx.git_text(&lane, &["cat-file", "commit", "HEAD"]);
    let message = raw.split_once("\n\n").expect("message").1;
    assert!(message.starts_with("Merge "), "{message}");
    assert!(message.contains("origin/main"), "{message}");
    assert!(!message.lines().any(|l| l.starts_with('#')), "{message}");
    assert!(!merge_head_exists(&fx, &lane));
    assert_eq!(fx.git_text(&lane, &["status", "--porcelain"]), "");

    let again = fx.lane(&lane, &["commit", "--as", "orch", "--conclude-merge"]);
    assert_eq!(code(&again), REFUSED, "{}", stderr(&again));
    assert!(
        stderr(&again).contains("No merge is in progress in"),
        "{}",
        stderr(&again)
    );
    assert_eq!(fx.head(&lane), merge);
}

#[test]
fn a_plain_commit_during_a_merge_names_conclude_merge() {
    let fx = Fixture::new();
    let (lane, head, _) = conflicted(&fx, "feat-m");
    fx.set_owner("feat-m", "astra5c");
    let out = fx.lane(
        &fx.main,
        &["sync", "--as", "orch", "--keep-conflict", lane.as_str()],
    );
    assert_eq!(code(&out), 3, "{}", stderr(&out));
    fx.write(&lane, "a.txt", "one\nTWO both\nthree\n");
    fx.git(&lane, &["add", "a.txt"]);
    for who in ["orch", "astra5c"] {
        let out = fx.lane(&lane, &["commit", "--as", who, "-m", "fix: x"]);
        assert_eq!(code(&out), REFUSED, "{who} {}", stderr(&out));
        assert!(
            stderr(&out).contains(
                "is in the middle of a merge; a session whose declared agent type is orch finishes it with lane commit --conclude-merge"
            ),
            "{who} {}",
            stderr(&out)
        );
    }
    assert_eq!(fx.head(&lane), head);
    assert!(merge_head_exists(&fx, &lane));
}

#[test]
fn conclude_merge_with_no_merge_is_refused() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-n");
    let before = fx.head(&lane);
    fx.write(&lane, "a.txt", "changed\n");
    fx.git(&lane, &["add", "a.txt"]);
    let out = fx.lane(&lane, &["commit", "--as", "orch", "--conclude-merge"]);
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(
        stderr(&out).contains(&format!("No merge is in progress in {lane};")),
        "{}",
        stderr(&out)
    );
    assert_eq!(fx.head(&lane), before);
}

#[test]
fn keep_conflict_merges_a_clean_lane_as_usual() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-c");
    let tip = fx.advance_origin("c.txt", "c\n");
    let out = fx.lane(
        &fx.main,
        &["sync", "--as", "orch", "--keep-conflict", lane.as_str()],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(
        stdout(&out).contains(&format!("{lane} merged")),
        "{}",
        stdout(&out)
    );
    assert_eq!(fx.head(&lane), tip);
}

#[test]
fn the_flags_refuse_every_other_shape_as_a_usage_error() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-u");
    for args in [
        vec![
            "sync",
            "--as",
            "orch",
            "--all",
            "--keep-conflict",
            lane.as_str(),
        ],
        vec![
            "sync",
            "--as",
            "orch",
            "--lane",
            lane.as_str(),
            "--keep-conflict",
            lane.as_str(),
        ],
        vec!["commit", "--as", "orch", "--conclude-merge", "-m", "fix: x"],
        vec!["commit", "--as", "orch", "--conclude-merge", "a.txt"],
        vec!["commit", "--as", "orch"],
    ] {
        let out = fx.lane(&lane, &args);
        assert_eq!(code(&out), 2, "{args:?} {}", stderr(&out));
    }
}

#[test]
fn a_builder_may_not_keep_a_conflict() {
    let fx = Fixture::new();
    let (lane, head, _) = conflicted(&fx, "feat-b");
    fx.set_owner("feat-b", "astra5c");
    let out = fx.lane(
        &lane,
        &["sync", "--as", "astra5c", "--keep-conflict", lane.as_str()],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(stderr(&out).contains("ask your orch"), "{}", stderr(&out));
    assert_eq!(fx.head(&lane), head);
    assert!(!merge_head_exists(&fx, &lane));
}
