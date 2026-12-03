//! `lane cut` and `lane own`: new branches from origin/main, in a slot or a new lane, with
//! the owner recorded.

use crate::common;

use common::{Fixture, REFUSED, code, stderr, stdout};

#[test]
fn a_dirty_slot_is_refused() {
    let fx = Fixture::new();
    let slot = fx.make_lane("old-a");
    fx.write(&slot, "a.txt", "changed\n");
    let out = fx.lane(
        &fx.main,
        &[
            "cut",
            "--as",
            "orch",
            "--for",
            "astra5c",
            "new-b",
            "--slot",
            slot.as_str(),
        ],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(
        stderr(&out).contains("uncommitted changes"),
        "{}",
        stderr(&out)
    );
    assert_eq!(
        fx.git_code(
            &fx.main,
            &["show-ref", "--verify", "--quiet", "refs/heads/new-b"]
        ),
        1
    );
}

#[test]
fn a_clean_slot_gets_the_branch_at_origin_main_and_its_owner() {
    let fx = Fixture::new();
    let slot = fx.make_lane("old-a");
    let tip = fx.advance_origin("c.txt", "c\n");
    let args = [
        "cut",
        "--as",
        "orch2",
        "--for",
        "astra5c",
        "new-b",
        "--slot",
        slot.as_str(),
    ];
    let out = fx.lane(&fx.main, &args);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(
        stdout(&out).contains("old branch old-a is in origin/main"),
        "{}",
        stdout(&out)
    );
    assert_eq!(
        fx.git_text(&slot, &["branch", "--show-current"]).trim(),
        "new-b"
    );
    assert_eq!(fx.head(&slot), tip);
    assert_eq!(fx.owner("new-b").as_deref(), Some("astra5c"));
    assert_eq!(
        fx.git_code(&fx.main, &["config", "--get", "branch.new-b.remote"]),
        1
    );
    let again = fx.lane(&fx.main, &args);
    assert_eq!(code(&again), 0, "{}", stderr(&again));
    assert!(stdout(&again).contains("already cut"), "{}", stdout(&again));
    let other = fx.lane(
        &fx.main,
        &[
            "cut",
            "--as",
            "orch",
            "--for",
            "orion",
            "new-b",
            "--slot",
            slot.as_str(),
        ],
    );
    assert_eq!(code(&other), REFUSED, "{}", stderr(&other));
    assert!(
        stderr(&other).contains("already cut for astra5c"),
        "{}",
        stderr(&other)
    );
}

#[test]
fn a_slot_whose_old_branch_adds_only_clean_merges_of_main_holds_nothing_unlanded() {
    // A clean merge of main; a real commit behind such a merge; a merge holding a hand-made change.
    for (case, want) in [
        ("merge", "adds only clean merges of"),
        ("commit then merge", "keeps commits not in"),
        ("changed merge", "keeps commits not in"),
    ] {
        let fx = Fixture::new();
        let slot = fx.make_lane("old-a");
        if case == "commit then merge" {
            fx.commit_in(&slot, "c.txt", "c\n");
        }
        let tip = fx.advance_origin("d.txt", "d\n");
        fx.git(&slot, &["fetch", "-q", "origin"]);
        if case == "changed merge" {
            fx.git(
                &slot,
                &["merge", "-q", "--no-ff", "--no-commit", "origin/main"],
            );
            fx.write(&slot, "e.txt", "e\n");
            fx.git(&slot, &["add", "e.txt"]);
            fx.git(&slot, &["commit", "-q", "--no-edit"]);
        } else {
            fx.git(
                &slot,
                &["merge", "-q", "--no-ff", "--no-edit", "origin/main"],
            );
        }
        let out = fx.lane(
            &fx.main,
            &[
                "cut",
                "--as",
                "orch",
                "--for",
                "astra5c",
                "new-b",
                "--slot",
                slot.as_str(),
            ],
        );
        assert_eq!(code(&out), 0, "{case}: {}", stderr(&out));
        assert!(
            stdout(&out).contains(&format!("old branch old-a {want} origin/main")),
            "{case}: {}",
            stdout(&out)
        );
        assert_eq!(fx.head(&slot), tip, "{case}");
    }
}

#[test]
fn a_detached_slot_with_commits_no_branch_reaches_is_refused() {
    let fx = Fixture::new();
    let slot = fx.make_lane("old-a");
    fx.git(&slot, &["switch", "-q", "--detach"]);
    let lost = fx.commit_in(&slot, "d.txt", "only here\n");
    let out = fx.lane(
        &fx.main,
        &[
            "cut",
            "--as",
            "orch",
            "--for",
            "astra5c",
            "new-b",
            "--slot",
            slot.as_str(),
        ],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(
        stderr(&out).contains("no branch reaches"),
        "{}",
        stderr(&out)
    );
    assert_eq!(fx.head(&slot), lost);
}

#[test]
fn the_main_checkout_is_never_a_slot() {
    let fx = Fixture::new();
    let out = fx.lane(
        &fx.main,
        &[
            "cut",
            "--as",
            "orch",
            "--for",
            "astra5c",
            "new-b",
            "--slot",
            fx.main.as_str(),
        ],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert_eq!(
        fx.git_text(&fx.main, &["branch", "--show-current"]).trim(),
        "main"
    );
}

#[test]
fn a_main_checkout_with_an_include_file_gets_no_missing_file_warning() {
    let fx = Fixture::new();
    fx.write(&fx.main, ".worktreeinclude", "node_modules/\n");
    let args = ["cut", "--as", "orch", "--for", "astra5c", "feat/new-m"];
    let out = fx.lane(&fx.main, &args);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert!(
        !stderr(&out).contains(".worktreeinclude"),
        "{}",
        stderr(&out)
    );
    assert!(
        fx.wt_calls()
            .iter()
            .any(|c| c.contains("copy-ignored") && c.contains("--require-include")),
        "{:?}",
        fx.wt_calls()
    );
}

#[test]
fn without_a_slot_worktrunk_makes_the_lane_from_origin_main() {
    let fx = Fixture::new();
    let tip = fx.advance_origin("c.txt", "c\n");
    let args = ["cut", "--as", "orch", "--for", "astra5c", "feat/new-n"];
    let out = fx.lane(&fx.main, &args);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let calls = fx.wt_calls();
    let main = fx.main.as_str();
    assert!(
        calls.contains(&format!("-C {main} config approvals list --format=json")),
        "{calls:?}"
    );
    assert!(
        calls.contains(&format!(
            "-C {main} switch --create feat/new-n --base origin/main --no-cd --yes --format json"
        )),
        "{calls:?}"
    );
    assert!(
        calls.contains(&format!(
            "-C {main} step copy-ignored --from main --to feat/new-n --require-include --format json"
        )),
        "{calls:?}"
    );
    assert!(
        stderr(&out).contains("has no .worktreeinclude"),
        "{}",
        stderr(&out)
    );
    let lane = fx.lanes_dir("wt-feat-new-n");
    assert_eq!(fx.head(&lane), tip);
    assert_eq!(
        fx.git_code(&fx.main, &["config", "--get", "branch.feat/new-n.merge"]),
        1
    );
    assert_eq!(fx.owner("feat/new-n").as_deref(), Some("astra5c"));
    assert!(
        stdout(&out).contains(&format!("cut feat/new-n at {lane} for astra5c")),
        "{}",
        stdout(&out)
    );
    assert!(!stdout(&out).contains("run service"), "{}", stdout(&out));
    let again = fx.lane(&fx.main, &args);
    assert_eq!(code(&again), 0, "{}", stderr(&again));
    assert!(stdout(&again).contains("already cut"), "{}", stdout(&again));
}

#[test]
fn unapproved_hooks_refuse_a_new_lane() {
    let fx = Fixture::new();
    fx.approvals("approval_required");
    let out = fx.lane(
        &fx.main,
        &["cut", "--as", "orch", "--for", "astra5c", "new-n"],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(stderr(&out).contains("approve"), "{}", stderr(&out));
    assert!(
        !fx.wt_calls().iter().any(|c| c.contains(" switch ")),
        "{:?}",
        fx.wt_calls()
    );
}

#[test]
fn a_cut_that_stopped_part_way_finishes_on_a_second_run() {
    let fx = Fixture::new();
    // Approved hooks mean the pre-start hook must have named the build folder; it has not here.
    fx.approvals("approved");
    let args = ["cut", "--as", "orch", "--for", "astra5c", "new-n"];
    let out = fx.lane(&fx.main, &args);
    assert_eq!(code(&out), 1, "{}", stderr(&out));
    assert!(stderr(&out).contains("did not claim"), "{}", stderr(&out));
    assert_eq!(fx.owner("new-n"), None);
    let lane = fx.lanes_dir("wt-new-n");
    fx.write(
        &lane,
        ".hylla/cargo-build.toml",
        "[build]\ntarget-dir = \"/scratch/hylla-build-wt-new-n\"\n",
    );
    let again = fx.lane(&fx.main, &args);
    assert_eq!(code(&again), 0, "{}", stderr(&again));
    assert_eq!(fx.owner("new-n").as_deref(), Some("astra5c"));
}

#[test]
fn a_bad_or_taken_branch_name_is_refused() {
    let fx = Fixture::new();
    for b in ["main", "HEAD", "Feat", "a//b", "x/", "-x"] {
        let out = fx.lane(
            &fx.main,
            &["cut", "--as", "orch", "--for", "astra5c", "--", b],
        );
        assert_eq!(code(&out), REFUSED, "{b}: {}", stderr(&out));
    }
    fx.make_lane("taken");
    fx.set_owner("taken", "orion");
    let out = fx.lane(
        &fx.main,
        &["cut", "--as", "orch", "--for", "astra5c", "taken"],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    fx.git(&fx.main, &["branch", "loose", "main"]);
    let out = fx.lane(
        &fx.main,
        &["cut", "--as", "orch", "--for", "astra5c", "loose"],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(stderr(&out).contains("has no lane"), "{}", stderr(&out));
}

#[test]
fn the_gate_checkout_is_never_cut_or_owned() {
    let fx = Fixture::new();
    let gate = fx.make_lane("batch3");
    let out = fx.lane(
        &fx.main,
        &["cut", "--as", "orch", "--for", "astra5c", "batch3"],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(stderr(&out).contains("gate checkout"), "{}", stderr(&out));
    let out = fx.lane(
        &fx.main,
        &["own", "--as", "orch", "--for", "astra5c", gate.as_str()],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert_eq!(fx.owner("batch3"), None);
    assert!(
        !fx.wt_calls().iter().any(|c| c.contains("copy-ignored")),
        "{:?}",
        fx.wt_calls()
    );
}

#[test]
fn a_bad_builder_name_names_the_for_flag() {
    let fx = Fixture::new();
    let out = fx.lane(
        &fx.main,
        &["cut", "--as", "orch", "--for", "Astra", "new-n"],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    assert!(stderr(&out).contains("--for"), "{}", stderr(&out));
}

#[test]
fn own_records_the_owner_of_an_existing_lane() {
    let fx = Fixture::new();
    let lane = fx.make_lane("feat-a");
    let out = fx.lane(
        &fx.main,
        &["own", "--as", "orch", "--for", "astra5c", lane.as_str()],
    );
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    assert_eq!(fx.owner("feat-a").as_deref(), Some("astra5c"));
    fx.write(&lane, "a.txt", "changed\n");
    let out = fx.lane(&lane, &["commit", "--as", "astra5c", "-m", "fix: now mine"]);
    assert_eq!(code(&out), 0, "{}", stderr(&out));
    let out = fx.lane(
        &fx.main,
        &["own", "--as", "orch", "--for", "astra5c", fx.main.as_str()],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
    let out = fx.lane(
        &fx.main,
        &["own", "--as", "orch", "--for", "astra5c", "lanes/wt-feat-a"],
    );
    assert_eq!(code(&out), REFUSED, "{}", stderr(&out));
}
