//! `lane sync`: one fetch, then origin/main merged into every lane whose local files main does
//! not reach.

use crate::common;

use camino::{Utf8Path, Utf8PathBuf};
use common::{Fixture, code, stderr, stdout};

/// What a lane holds outside its commits: the bytes of the named files, the staged and unstaged
/// diffs, and the status listing.
fn local_state(fx: &Fixture, lane: &Utf8Path, files: &[&str]) -> Vec<String> {
    let mut state: Vec<String> = files
        .iter()
        .map(|f| std::fs::read_to_string(lane.join(f)).unwrap_or_else(|_| format!("{f} missing")))
        .collect();
    state.push(fx.git_text(lane, &["diff"]));
    state.push(fx.git_text(lane, &["diff", "--cached"]));
    state.push(fx.git_text(lane, &["status", "--porcelain", "--untracked-files=all"]));
    state
}

fn no_merge_in_progress(fx: &Fixture, lane: &Utf8Path) -> bool {
    let git_dir = fx.git_text(lane, &["rev-parse", "--absolute-git-dir"]);
    !std::path::Path::new(git_dir.trim())
        .join("MERGE_HEAD")
        .exists()
}

#[test]
fn clean_and_untracked_lanes_merge_and_a_conflict_is_aborted() {
    let fx = Fixture::new();
    let clean = fx.make_lane("clean-l");
    let conflict = fx.make_lane("conflict-l");
    let untracked = fx.make_lane("untracked-l");
    fx.commit_in(&clean, "own.txt", "mine\n");
    let conflict_head = fx.commit_in(&conflict, "a.txt", "one\nTWO here\nthree\n");
    fx.write(&untracked, "scratch.txt", "kept\n");
    let tip = fx.advance_origin("a.txt", "one\nTWO there\nthree\n");

    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--all"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(text.contains(&format!("{clean} merged")), "{text}");
    assert!(text.contains(&format!("{untracked} merged")), "{text}");
    assert!(text.contains(&format!("{} merged", fx.main)), "{text}");
    assert!(
        text.contains(&format!("{conflict} aborted: conflict")),
        "{text}"
    );

    assert_eq!(
        fx.git_code(&clean, &["merge-base", "--is-ancestor", &tip, "HEAD"]),
        0
    );
    assert_eq!(fx.head(&fx.main), tip);
    assert_eq!(fx.head(&conflict), conflict_head);
    assert_eq!(fx.git_text(&conflict, &["status", "--porcelain"]), "");
    assert!(no_merge_in_progress(&fx, &conflict));
    assert!(untracked.join("scratch.txt").exists());
}

#[test]
fn a_dirty_lane_whose_files_main_does_not_bring_is_merged_with_its_bytes_kept() {
    let fx = Fixture::new();
    let dirty = fx.make_lane("dirty-l");
    fx.commit_in(&dirty, "own.txt", "mine\n");
    fx.write(&dirty, "b.txt", "local edit\n");
    fx.write(&dirty, "own.txt", "mine, edited\n");
    fx.write(&dirty, "notes/new.txt", "untracked\n");
    let files = ["b.txt", "own.txt", "notes/new.txt"];
    let before = local_state(&fx, &dirty, &files);
    let tip = fx.advance_origin("a.txt", "one\nTWO there\nthree\n");

    let out = fx.lane(
        &fx.main,
        &["sync", "--as", "orch", "--lane", dirty.as_str()],
    );
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains(&format!("{dirty} merged")),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        fx.git_code(&dirty, &["merge-base", "--is-ancestor", &tip, "HEAD"]),
        0
    );
    assert_ne!(fx.head(&dirty), tip, "a merge commit, not a fast-forward");
    assert_eq!(local_state(&fx, &dirty, &files), before);
    assert_eq!(
        std::fs::read_to_string(dirty.join("a.txt")).expect("a"),
        "one\nTWO there\nthree\n"
    );
}

#[test]
fn a_dirty_lane_behind_main_fast_forwards_with_its_bytes_kept() {
    let fx = Fixture::new();
    let dirty = fx.make_lane("ff-l");
    fx.write(&dirty, "b.txt", "local edit\n");
    fx.git(&dirty, &["add", "b.txt"]);
    fx.write(&dirty, "scratch.txt", "kept\n");
    let before = local_state(&fx, &dirty, &["b.txt", "scratch.txt"]);
    let tip = fx.advance_origin("c.txt", "c\n");
    let out = fx.lane(
        &fx.main,
        &["sync", "--as", "orch", "--lane", dirty.as_str()],
    );
    assert_eq!(code(&out), 0, "{}\n{}", stdout(&out), stderr(&out));
    assert_eq!(fx.head(&dirty), tip);
    assert_eq!(local_state(&fx, &dirty, &["b.txt", "scratch.txt"]), before);
}

#[test]
fn a_dirty_lane_with_files_main_brings_is_untouched_and_named() {
    let fx = Fixture::new();
    let edited = fx.make_lane("edited-l");
    let untracked = fx.make_lane("untracked-l");
    fx.commit_in(&edited, "own.txt", "mine\n");
    fx.commit_in(&untracked, "own.txt", "mine\n");
    fx.write(&edited, "a.txt", "my edit\n");
    fx.write(&edited, "b.txt", "other edit\n");
    fx.write(&untracked, "new.md", "mine\n");
    let edited_head = fx.head(&edited);
    let untracked_head = fx.head(&untracked);
    let edited_before = local_state(&fx, &edited, &["a.txt", "b.txt"]);
    let untracked_before = local_state(&fx, &untracked, &["new.md"]);
    fx.advance_origin("a.txt", "one\nTWO there\nthree\n");
    fx.advance_origin("new.md", "theirs\n");

    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--all"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!(
            "{edited} skipped: uncommitted or untracked files at paths main brings: a.txt\n"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "{untracked} skipped: uncommitted or untracked files at paths main brings: new.md\n"
        )),
        "{text}"
    );
    assert_eq!(fx.head(&edited), edited_head);
    assert_eq!(fx.head(&untracked), untracked_head);
    assert_eq!(
        local_state(&fx, &edited, &["a.txt", "b.txt"]),
        edited_before
    );
    assert_eq!(local_state(&fx, &untracked, &["new.md"]), untracked_before);
}

#[test]
fn an_ignored_file_at_a_path_main_brings_or_a_folder_above_one_is_untouched_and_named() {
    let fx = Fixture::new();
    let same = fx.make_lane("ignored-same-l");
    let above = fx.make_lane("ignored-above-l");
    for lane in [&same, &above] {
        fx.commit_in(lane, ".gitignore", "node\nbuild.out\n");
    }
    fx.write(&same, "build.out", "PRECIOUS\n");
    fx.write(&above, "node", "PRECIOUS\n");
    let same_head = fx.head(&same);
    let above_head = fx.head(&above);
    fx.advance_origin("build.out", "theirs\n");
    fx.advance_origin("node/a.js", "theirs\n");

    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--all"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    assert!(
        text.contains(&format!(
            "{same} skipped: ignored files at paths main brings: build.out\n"
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "{above} skipped: ignored files at paths main brings: node\n"
        )),
        "{text}"
    );
    assert_eq!(fx.head(&same), same_head);
    assert_eq!(fx.head(&above), above_head);
    for lane in [&same, &above] {
        let name = if *lane == same { "build.out" } else { "node" };
        assert_eq!(
            std::fs::read_to_string(lane.join(name)).expect("ignored file"),
            "PRECIOUS\n"
        );
    }
}

#[test]
fn a_dirty_lane_whose_merge_would_conflict_is_untouched_and_named() {
    let fx = Fixture::new();
    let lane = fx.make_lane("dirty-conflict-l");
    fx.commit_in(&lane, "a.txt", "one\nTWO here\nthree\n");
    fx.write(&lane, "b.txt", "local edit\n");
    fx.write(&lane, "scratch.txt", "kept\n");
    let head = fx.head(&lane);
    let before = local_state(&fx, &lane, &["a.txt", "b.txt", "scratch.txt"]);
    fx.advance_origin("a.txt", "one\nTWO there\nthree\n");

    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--lane", lane.as_str()]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains(&format!(
            "{lane} aborted: conflict in a.txt; the lane has uncommitted changes, so no merge was tried and it is untouched"
        )),
        "{}",
        stdout(&out)
    );
    assert_eq!(fx.head(&lane), head);
    assert!(no_merge_in_progress(&fx, &lane));
    assert_eq!(
        local_state(&fx, &lane, &["a.txt", "b.txt", "scratch.txt"]),
        before
    );
}

#[test]
fn a_lane_with_staged_changes_that_needs_a_merge_commit_is_untouched() {
    let fx = Fixture::new();
    let lane = fx.make_lane("staged-l");
    fx.commit_in(&lane, "own.txt", "mine\n");
    fx.write(&lane, "b.txt", "staged edit\n");
    fx.git(&lane, &["add", "b.txt"]);
    let head = fx.head(&lane);
    let before = local_state(&fx, &lane, &["b.txt"]);
    fx.advance_origin("c.txt", "c\n");
    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--lane", lane.as_str()]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    assert!(
        stdout(&out).contains(&format!("{lane} skipped: staged changes")),
        "{}",
        stdout(&out)
    );
    assert_eq!(fx.head(&lane), head);
    assert_eq!(local_state(&fx, &lane, &["b.txt"]), before);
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
fn a_lane_whose_index_lock_another_git_holds_is_skipped_untouched_with_its_lock_kept() {
    let fx = Fixture::new();
    let ff = fx.make_lane("lock-ff-l");
    let merge = fx.make_lane("lock-merge-l");
    fx.commit_in(&merge, "own.txt", "mine\n");
    let tip = fx.advance_origin("c.txt", "c\n");
    let held: Vec<_> = [&ff, &merge]
        .into_iter()
        .map(|lane| {
            let git_dir = fx.git_text(lane, &["rev-parse", "--absolute-git-dir"]);
            let lock = std::path::Path::new(git_dir.trim()).join("index.lock");
            std::fs::write(&lock, "").expect("lock");
            (lane, fx.head(lane), lock)
        })
        .collect();

    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--all"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    for (lane, head, lock) in &held {
        assert!(
            text.contains(&format!(
                "{lane} skipped: another git process holds its lock; run lane sync --as <your name> --lane {lane} again\n"
            )),
            "{text}"
        );
        assert_eq!(&fx.head(lane), head, "{lane}");
        assert!(no_merge_in_progress(&fx, lane), "{lane}");
        assert!(lock.exists(), "{lane}: a lock is never removed");
    }

    for (_, _, lock) in &held {
        std::fs::remove_file(lock).expect("free");
    }
    let again = fx.lane(&fx.main, &["sync", "--as", "orch", "--all"]);
    assert_eq!(code(&again), 0, "{}\n{}", stdout(&again), stderr(&again));
    for (lane, _, _) in &held {
        assert_eq!(
            fx.git_code(lane, &["merge-base", "--is-ancestor", &tip, "HEAD"]),
            0,
            "{lane}"
        );
    }
}

/// Makes the build folder `folder` as cargo leaves one: a profile folder with cargo's lock file.
/// Hands back the lock file's path.
fn cargo_folder(folder: &Utf8Path) -> Utf8PathBuf {
    std::fs::create_dir_all(folder.join("debug/deps")).expect("deps");
    let lock = folder.join("debug/.cargo-lock");
    std::fs::write(&lock, "").expect("lock");
    lock
}

/// Holds the lock file at `lock` as a running cargo does, until the file drops.
fn hold(lock: &Utf8Path) -> std::fs::File {
    let file = std::fs::File::open(lock).expect("open lock");
    file.try_lock().expect("the test holds the lock");
    file
}

#[test]
fn a_lane_whose_build_folder_cargo_holds_is_skipped_untouched_and_named() {
    let fx = Fixture::new();
    // (case, the lane's branch, build folders made, the one whose lock is held)
    let cases: [(&str, &str, &[&str], Option<&str>); 4] = [
        ("held lock", "held-l", &[""], Some("")),
        ("lock present, not held", "free-l", &[""], None),
        ("no build folder", "none-l", &[], None),
        (
            "the -tauri sibling held",
            "tauri-l",
            &["", "-tauri"],
            Some("-tauri"),
        ),
    ];
    let mut lanes = Vec::new();
    let mut holding = Vec::new();
    for (case, branch, made, held) in cases {
        let lane = fx.make_lane(branch);
        fx.commit_in(&lane, "own.txt", "mine\n");
        let folder = fx.builds.join(format!("hylla-build-wt-{branch}"));
        fx.write(
            &lane,
            ".hylla/cargo-build.toml",
            &format!("[build]\ntarget-dir = \"{folder}\"\njobs = 6\n"),
        );
        let mut seen = None;
        for suffix in made {
            let lock = cargo_folder(Utf8Path::new(&format!("{folder}{suffix}")));
            if held == Some(*suffix) {
                holding.push(hold(&lock));
                seen = Some(lock);
            }
        }
        lanes.push((case, fx.head(&lane), lane, seen));
    }
    let tip = fx.advance_origin("c.txt", "c\n");

    let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--all"]);
    assert_eq!(code(&out), 3, "{}\n{}", stdout(&out), stderr(&out));
    let text = stdout(&out);
    for (case, head, lane, seen) in &lanes {
        let merged = fx.git_code(lane, &["merge-base", "--is-ancestor", &tip, "HEAD"]) == 0;
        match seen {
            Some(lock) => {
                assert!(
                    text.contains(&format!(
                        "{lane} skipped: a build is running in it (cargo holds {lock}); sync it again when the run ends\n"
                    )),
                    "{case}: {text}"
                );
                assert!(!merged, "{case}");
                assert_eq!(&fx.head(lane), head, "{case}");
            }
            None => {
                assert!(text.contains(&format!("{lane} merged\n")), "{case}: {text}");
                assert!(merged, "{case}");
            }
        }
    }

    let (_, head, held_lane, _) = &lanes[0];
    let keep = fx.lane(
        &fx.main,
        &[
            "sync",
            "--as",
            "orch",
            "--keep-conflict",
            held_lane.as_str(),
        ],
    );
    assert_eq!(code(&keep), 3, "{}\n{}", stdout(&keep), stderr(&keep));
    assert!(
        stdout(&keep).contains(&format!("{held_lane} skipped: a build is running in it")),
        "--keep-conflict skips it the same way: {}",
        stdout(&keep)
    );
    assert_eq!(&fx.head(held_lane), head);

    drop(holding);
    let again = fx.lane(&fx.main, &["sync", "--as", "orch", "--all"]);
    assert_eq!(code(&again), 0, "{}\n{}", stdout(&again), stderr(&again));
    for (case, _, lane, _) in &lanes {
        assert_eq!(
            fx.git_code(lane, &["merge-base", "--is-ancestor", &tip, "HEAD"]),
            0,
            "{case}: merged once the build ended"
        );
    }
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

#[test]
fn a_fetch_that_lost_a_ref_lock_is_run_again_and_any_other_failure_stands_at_once() {
    let lost = common::LOST_REF_LOCK;
    let net = "fatal: unable to access 'https://github.invalid/o/r.git/': Could not resolve host: github.invalid";
    let retried = "fetch --quiet origin: another fetch held a ref lock (try";
    // (case, the failing fetches' words, exit, fetches, retry lines, the end of stderr)
    let cases = [
        (
            "one lost ref lock, then a fetch that passes",
            vec![lost],
            0,
            2,
            1,
            "",
        ),
        (
            "lost on every try",
            vec![lost, lost, lost, lost],
            1,
            4,
            3,
            "but expected 91f972ea57f0; after 4 tries\n",
        ),
        (
            "a network error",
            vec![net],
            1,
            1,
            0,
            "Could not resolve host: github.invalid\n",
        ),
    ];
    for (case, failures, exit, fetches, lines, end) in cases {
        let fx = Fixture::new();
        let lane = fx.make_lane("fetch-l");
        let tip = fx.advance_origin("a.txt", "one\nTWO there\nthree\n");
        fx.stub_git();
        for (k, text) in failures.iter().enumerate() {
            fx.fetch_fails(k as u32 + 1, text);
        }
        let out = fx.lane(&fx.main, &["sync", "--as", "orch", "--lane", lane.as_str()]);
        assert_eq!(
            code(&out),
            exit,
            "{case}: {}\n{}",
            stdout(&out),
            stderr(&out)
        );
        assert_eq!(fx.fetch_calls(), fetches, "{case}");
        let said = stdout(&out).lines().filter(|l| l.contains(retried)).count();
        assert_eq!(said, lines, "{case}: {}", stdout(&out));
        let merged = fx.git_code(&lane, &["merge-base", "--is-ancestor", &tip, "HEAD"]) == 0;
        assert_eq!(merged, exit == 0, "{case}");
        if exit == 0 {
            assert!(
                stdout(&out).contains(&format!("{lane} merged")),
                "{case}: {}",
                stdout(&out)
            );
        } else {
            let err = stderr(&out);
            assert!(err.starts_with("lane: git -C "), "{case}: {err}");
            assert!(err.ends_with(end), "{case}: {err}");
            assert_eq!(err.contains("after 4 tries"), fetches == 4, "{case}: {err}");
        }
    }
}
