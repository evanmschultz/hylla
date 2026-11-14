//! End-to-end checks of claim and release with real git and real worktrunk (`wt`) in temp
//! folders; `tests/common` builds each test's own repository, home folder and scratch root.

mod common;

use std::fs;
use std::process::Command;

use camino::Utf8Path;
use common::{BIN, Fixture, isolate, run_ok, size_of, stderr, stdout};
use hylla_build_clean::{Error, OWNER_MARKER, ROOT_MARKER, ScratchRoot, claim, release};

#[test]
fn wt_hook_claims_and_release_deletes_only_after_git_drops_the_worktree() {
    let fx = Fixture::new();
    let feat = fx.wt_create("feat");
    let other = fx.wt_create("other");
    let feat_dir = fx.folder(&feat);
    let other_dir = fx.folder(&other);

    // The pre-start hook ran the binary and printed the build folder for the caller.
    let hook_line = fs::read_to_string(&fx.hook_out).expect("hook output");
    assert_eq!(hook_line, format!("CARGO_TARGET_DIR={other_dir}\n"));
    let owner: serde_json::Value =
        serde_json::from_slice(&fs::read(feat_dir.join(OWNER_MARKER)).expect("marker"))
            .expect("json");
    assert_eq!(owner, serde_json::json!({ "worktree": feat.as_str() }));

    // Claiming again is idempotent.
    let again = fx.bin_rooted(&["claim", feat.as_str()]);
    assert!(again.status.success(), "{}", stderr(&again));
    assert_eq!(stdout(&again), format!("CARGO_TARGET_DIR={feat_dir}\n"));

    fs::write(feat_dir.join("artifact.bin"), vec![7u8; 1234]).expect("artifact");
    fs::write(other_dir.join("artifact.bin"), vec![9u8; 99]).expect("control artifact");
    let feat_bytes = size_of(&feat_dir);

    // Still on disk and listed by git: refused, nothing deleted.
    let early = fx.bin_rooted(&["release", feat.as_str(), "--repo", fx.repo.as_str()]);
    assert!(!early.status.success());
    assert!(
        stderr(&early).contains("still exists on disk"),
        "{}",
        stderr(&early)
    );
    assert!(feat_dir.join("artifact.bin").is_file());

    fx.wt_remove("feat");
    let done = fx.bin_rooted(&["release", feat.as_str(), "--repo", fx.repo.as_str()]);
    assert!(done.status.success(), "{}", stderr(&done));
    assert_eq!(
        stdout(&done),
        format!("deleted {feat_dir} {feat_bytes} bytes\n")
    );
    assert!(
        fs::symlink_metadata(&feat_dir).is_err(),
        "feat build folder survived"
    );

    // Control: the live worktree's folder is untouched.
    assert_eq!(
        fs::read(other_dir.join("artifact.bin")).expect("control"),
        vec![9u8; 99]
    );
}

#[test]
fn release_also_deletes_the_tauri_and_mobile_siblings_and_no_other_worktrees_folder() {
    let fx = Fixture::new();
    let gone = fx.wt_create("gone");
    // A live worktree whose own build folder has the name of the gone one's `-mobile` sibling.
    let lookalike = fx.wt_create("gone-mobile");
    let folder = fx.folder(&gone);
    let name = folder.file_name().expect("name");
    let tauri = fx.root.join(format!("{name}-tauri"));
    let mobile = fx.root.join(format!("{name}-mobile"));
    assert_eq!(fx.folder(&lookalike), mobile);
    // xtask's cargo makes a sibling on first build, with no marker.
    fs::create_dir_all(tauri.join("debug")).expect("tauri");
    fs::write(tauri.join("debug/app"), vec![1u8; 40]).expect("tauri artifact");

    // Not `wt_remove`: its check that git lists no `.gone` would match `.gone-mobile`.
    fx.wt(&["remove", "gone", "--foreground", "--yes", "--no-hooks"]);
    let out = fx.bin_rooted(&["release", gone.as_str(), "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 2, "{text}");
    for dir in [&folder, &tauri] {
        assert!(text.contains(&format!("deleted {dir} ")), "{text}");
        assert!(fs::symlink_metadata(dir).is_err(), "{dir} survived");
    }
    assert!(mobile.is_dir(), "a live worktree's own folder was deleted");

    // With the folder already gone, a sibling left behind still goes.
    fs::create_dir_all(&tauri).expect("tauri again");
    let again = release(&fx.scratch(), &gone, &fx.repo).expect("release again");
    assert_eq!(again.len(), 1, "{again:?}");
    assert_eq!(again[0].folder, tauri);

    // A sibling that carries a marker is some other worktree's claimed folder.
    fs::create_dir_all(&tauri).expect("tauri marked");
    fx.mark(&tauri, &fx.base.join("someone-else"));
    let none = release(&fx.scratch(), &gone, &fx.repo).expect("release marked");
    assert!(none.is_empty(), "{none:?}");
    assert!(tauri.is_dir(), "a marked sibling was deleted");
}

#[test]
fn a_root_that_is_empty_the_file_system_root_or_home_is_refused() {
    let fx = Fixture::new();
    fs::write(fx.home.join(ROOT_MARKER), b"").expect("marker in home");
    assert!(matches!(
        ScratchRoot::open(Some(Utf8Path::new(""))),
        Err(Error::RootRefused(..))
    ));
    for root in ["/", fx.home.as_str()] {
        let repo = fx.repo.as_str();
        let out = fx
            .bin()
            .args(["--root", root, "sweep", "--dry-run", "--repo", repo])
            .output()
            .expect("spawn");
        assert!(!out.status.success(), "{root:?} accepted: {}", stdout(&out));
        assert!(
            stderr(&out).contains("refusing scratch root"),
            "{root:?}: {}",
            stderr(&out)
        );
    }
    assert!(fx.home.join(".config").is_dir(), "home was touched");
}

#[test]
fn claim_refuses_a_folder_owned_by_another_worktree() {
    let fx = Fixture::new();
    let a = fx.base.join("a/same");
    let b = fx.base.join("b/same");
    fs::create_dir_all(&a).expect("a");
    fs::create_dir_all(&b).expect("b");
    let root = fx.scratch();
    let first = claim(&root, &a).expect("claim a");
    assert!(first.created);
    assert!(!claim(&root, &a).expect("claim a again").created);
    match claim(&root, &b) {
        Err(Error::OwnedByOther { owner, .. }) => assert_eq!(owner, a),
        other => panic!("expected OwnedByOther, got {other:?}"),
    }
}

#[test]
fn claim_refuses_a_name_that_does_not_slug() {
    let fx = Fixture::new();
    let odd = fx.base.join("has space");
    fs::create_dir_all(&odd).expect("dir");
    assert!(matches!(
        claim(&fx.scratch(), &odd),
        Err(Error::BadSlug { .. })
    ));
    let out = fx.bin_rooted(&["claim", odd.as_str()]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("does not slug cleanly"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn release_refuses_a_symlinked_build_folder() {
    let fx = Fixture::new();
    let gone = fx.wt_create("gone");
    let folder = fx.folder(&gone);
    fs::remove_dir_all(&folder).expect("drop real folder");
    fx.wt_remove("gone");

    // A folder outside the root, marked as the removed worktree's, linked in under its name.
    let outside = fx.base.join("outside");
    fs::create_dir_all(&outside).expect("outside");
    fs::write(
        outside.join(OWNER_MARKER),
        serde_json::to_vec(&serde_json::json!({ "worktree": gone.as_str() })).expect("json"),
    )
    .expect("marker");
    fs::write(outside.join("precious"), b"keep").expect("precious");
    std::os::unix::fs::symlink(&outside, &folder).expect("symlink");

    let out = fx.bin_rooted(&["release", gone.as_str(), "--repo", fx.repo.as_str()]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("is a symlink"), "{}", stderr(&out));
    assert!(
        fs::symlink_metadata(&folder)
            .expect("link")
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read(outside.join("precious")).expect("precious"),
        b"keep"
    );
}

#[test]
fn a_root_without_its_marker_is_refused() {
    let fx = Fixture::new();
    fs::remove_file(fx.root.join(ROOT_MARKER)).expect("drop marker");
    let wt = fx.base.join("wt");
    fs::create_dir_all(&wt).expect("wt");
    let out = fx.bin_rooted(&["claim", wt.as_str()]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains(ROOT_MARKER), "{}", stderr(&out));
    assert_eq!(
        fs::read_dir(&fx.root).expect("root").count(),
        0,
        "claim wrote into root"
    );
}

#[test]
fn no_declared_root_is_refused_and_the_env_root_is_honoured() {
    let fx = Fixture::new();
    let wt = fx.base.join("wt");
    fs::create_dir_all(&wt).expect("wt");
    let out = fx
        .bin()
        .args(["claim", wt.as_str()])
        .output()
        .expect("spawn");
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("no scratch root declared"),
        "{}",
        stderr(&out)
    );

    let out = fx
        .bin()
        .env("CASCADE_SCRATCH_ROOT", &fx.root)
        .args(["claim", wt.as_str()])
        .output()
        .expect("spawn");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(
        stdout(&out),
        format!("CARGO_TARGET_DIR={}\n", fx.folder(&wt))
    );
}

#[test]
fn release_refuses_a_worktree_git_still_lists_after_its_folder_is_gone() {
    let fx = Fixture::new();
    let stale = fx.wt_create("stale");
    let folder = fx.folder(&stale);
    // Removed from disk behind git's back: git still lists it until a prune.
    fs::remove_dir_all(&stale).expect("drop worktree dir");
    let out = fx.bin_rooted(&["release", stale.as_str(), "--repo", fx.repo.as_str()]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(
        stderr(&out).contains("still listed by git"),
        "{}",
        stderr(&out)
    );
    assert!(matches!(
        release(&fx.scratch(), &stale, &fx.repo),
        Err(Error::StillListed { .. })
    ));
    assert!(folder.is_dir(), "deleted while git still lists it");
}

#[test]
fn release_with_another_repo_never_deletes_a_live_worktrees_folder() {
    let fx = Fixture::new();
    let live = fx.wt_create("live");
    let folder = fx.folder(&live);
    fs::write(folder.join("artifact.bin"), vec![1u8; 50]).expect("artifact");

    let other_repo = fx.base.join("other-repo");
    fs::create_dir_all(&other_repo).expect("other repo");
    run_ok(isolate(
        Command::new("git")
            .arg("-C")
            .arg(&other_repo)
            .args(["init", "-q", "-b", "main"]),
        &fx.home,
    ));

    let out = fx.bin_rooted(&["release", live.as_str(), "--repo", other_repo.as_str()]);
    assert!(
        !out.status.success(),
        "released a live worktree: {}",
        stdout(&out)
    );
    assert!(stderr(&out).contains("still exists"), "{}", stderr(&out));
    assert!(folder.join("artifact.bin").is_file(), "live folder deleted");
}

#[test]
fn release_with_a_plain_folder_inside_a_repo_is_a_git_error() {
    let fx = Fixture::new();
    let gone = fx.wt_create("gone");
    let folder = fx.folder(&gone);
    fx.wt_remove("gone");

    // A folder inside the main repository: git must not search upward and list that repository.
    let inner = fx.repo.join("notarepo");
    fs::create_dir_all(&inner).expect("inner");
    let out = fx.bin_rooted(&["release", gone.as_str(), "--repo", inner.as_str()]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(
        stderr(&out).contains("`git worktree list` failed"),
        "{}",
        stderr(&out)
    );
    assert!(folder.is_dir(), "deleted on a git failure");
}

#[test]
fn release_deletes_only_the_folder_claim_made_never_a_copied_marker() {
    let fx = Fixture::new();
    let gone = fx.wt_create("gone");
    let folder = fx.folder(&gone);

    // A gate folder seeded by copying a build folder carries the same marker.
    let gate = fx.root.join("hylla-gate-main");
    fs::create_dir_all(&gate).expect("gate");
    fs::copy(folder.join(OWNER_MARKER), gate.join(OWNER_MARKER)).expect("copy marker");
    fs::write(gate.join("keep.bin"), vec![3u8; 77]).expect("gate artifact");

    fx.wt_remove("gone");
    let out = fx.bin_rooted(&["release", gone.as_str(), "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert_eq!(text.lines().count(), 1, "{text}");
    assert!(text.starts_with(&format!("deleted {folder} ")), "{text}");
    assert!(
        fs::symlink_metadata(&folder).is_err(),
        "real folder survived"
    );
    assert_eq!(
        fs::read(gate.join("keep.bin")).expect("gate kept"),
        vec![3u8; 77]
    );
}

#[test]
fn a_symlinked_root_is_refused_with_or_without_a_trailing_slash() {
    let fx = Fixture::new();
    let link = fx.base.join("rootlink");
    std::os::unix::fs::symlink(&fx.root, &link).expect("symlink");
    let wt = fx.base.join("wt");
    fs::create_dir_all(&wt).expect("wt");
    for spelling in [link.to_string(), format!("{link}/"), format!("{link}/.")] {
        let out = fx
            .bin()
            .args(["--root", spelling.as_str(), "claim", wt.as_str()])
            .output()
            .expect("spawn");
        assert!(
            !out.status.success(),
            "{spelling} accepted: {}",
            stdout(&out)
        );
        assert!(stderr(&out).contains("is a symlink"), "{}", stderr(&out));
    }
    assert!(
        !fx.folder(&wt).exists(),
        "claim wrote through a symlinked root"
    );
}

/// The background hook's report once it ends with a newline: the hook writes it in one line, so a
/// partial read is never taken for the answer. The bound only ends a hook that never runs.
fn wait_for_report(path: &Utf8Path) -> String {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        if let Ok(text) = fs::read_to_string(path)
            && text.ends_with('\n')
        {
            return text;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the post-remove hook wrote no report to {path} within 60 s"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn wt_post_remove_hook_releases_the_build_folder() {
    let fx = Fixture::new();
    let release_out = fx.base.join("release-out.txt");
    let root = &fx.root;
    let hooks = format!(
        "[pre-start]\nhylla-build = \"'{BIN}' --root '{root}' claim {{{{ worktree_path }}}}\"\n\
         [post-remove]\nhylla-build = \"'{BIN}' --root '{root}' release {{{{ worktree_path }}}} --repo {{{{ repo_path }}}} > '{release_out}' 2>&1\"\n"
    );
    fs::write(fx.repo.join(".config/wt.toml"), hooks).expect("wt.toml");
    fx.git(&["add", "."]);
    fx.git(&["commit", "-q", "-m", "hooks"]);

    let feat = fx.wt_create("feat");
    let folder = fx.folder(&feat);
    assert!(folder.is_dir(), "pre-start hook did not claim");
    fx.wt(&["remove", "feat", "--foreground", "--yes"]);
    // worktrunk runs post-* hooks in the background even with --foreground (that flag governs the
    // removal), so the hook's own report is awaited rather than assumed done when wt returns.
    let said = wait_for_report(&release_out);
    assert!(said.starts_with(&format!("deleted {folder} ")), "{said}");
    assert!(fs::symlink_metadata(&folder).is_err(), "folder survived");
}

#[test]
fn a_git_failure_is_an_error_not_an_empty_list() {
    let fx = Fixture::new();
    let wt = fx.base.join("wt");
    fs::create_dir_all(&wt).expect("wt");
    let root = fx.scratch();
    let claimed = claim(&root, &wt).expect("claim");
    fs::remove_dir_all(&wt).expect("drop worktree dir");

    let not_a_repo = fx.base.join("plain");
    fs::create_dir_all(&not_a_repo).expect("plain");
    let mut cmd = fx.bin();
    cmd.env("GIT_CEILING_DIRECTORIES", &fx.base)
        .arg("--root")
        .arg(&fx.root)
        .args(["release", wt.as_str(), "--repo", not_a_repo.as_str()]);
    let out = cmd.output().expect("spawn");
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("`git worktree list` failed"),
        "{}",
        stderr(&out)
    );
    assert!(claimed.folder.is_dir(), "deleted on a git failure");

    // The library refuses the same way; the temp folder sits inside no repository.
    assert!(matches!(
        release(&root, &wt, &not_a_repo),
        Err(Error::Git { .. })
    ));
    assert!(claimed.folder.is_dir());
}
