//! End-to-end checks of claim, check-free and release with real git and real worktrunk (`wt`) in
//! temp folders; `tests/common` builds each test's own repository, home folder, scratch root and
//! sccache settings file.

use crate::common;

use std::fs;
use std::process::Command;

use camino::{Utf8Path, Utf8PathBuf};
use common::{BIN, Fixture, isolate, run_ok, sccache_config, size_of, stderr, stdout};
use hylla_build_clean::{
    Error, OWNER_MARKER, OpenFiles, ROOT_MARKER, ScratchRoot, adopt, claim, release,
};

fn no_open_files(_: &Utf8Path) -> OpenFiles {
    OpenFiles::Clear
}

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
    let again = release(&fx.scratch(), &gone, &fx.repo, &no_open_files).expect("release again");
    assert_eq!(again.len(), 1, "{again:?}");
    assert_eq!(again[0].folder, tauri);

    // A sibling that carries a marker is some other worktree's claimed folder.
    fs::create_dir_all(&tauri).expect("tauri marked");
    fx.mark(&tauri, &fx.base.join("someone-else"));
    let none = release(&fx.scratch(), &gone, &fx.repo, &no_open_files).expect("release marked");
    assert!(none.is_empty(), "{none:?}");
    assert!(tauri.is_dir(), "a marked sibling was deleted");
}

/// A removed worktree's marked build folder and its unmarked `-tauri` sibling, one file in each.
fn released_pair(fx: &Fixture, branch: &str) -> (Utf8PathBuf, Utf8PathBuf, Utf8PathBuf) {
    let worktree = fx.wt_create(branch);
    let folder = fx.folder(&worktree);
    let tauri = fx
        .root
        .join(format!("{}-tauri", folder.file_name().expect("name")));
    fs::write(folder.join("artifact.bin"), vec![6u8; 16]).expect("artifact");
    fs::create_dir_all(tauri.join("debug")).expect("tauri");
    fs::write(tauri.join("debug/app"), vec![8u8; 24]).expect("tauri artifact");
    fx.wt_remove(branch);
    (worktree, folder, tauri)
}

fn assert_pair_untouched(folder: &Utf8Path, tauri: &Utf8Path) {
    assert!(folder.join(OWNER_MARKER).is_file(), "the marker is gone");
    assert!(
        folder.join("artifact.bin").is_file(),
        "the folder lost a file"
    );
    assert!(tauri.join("debug/app").is_file(), "the sibling lost a file");
}

#[test]
fn release_deletes_nothing_when_the_folder_or_a_sibling_is_in_use() {
    let fx = Fixture::new();
    let (worktree, folder, tauri) = released_pair(&fx, "busy");
    for busy in [&folder, &tauri] {
        let open = |f: &Utf8Path| {
            if f == busy {
                OpenFiles::Some("pids 1".to_owned())
            } else {
                OpenFiles::Clear
            }
        };
        assert!(
            matches!(
                release(&fx.scratch(), &worktree, &fx.repo, &open),
                Err(Error::InUse(f, who)) if f == *busy && who == "pids 1"
            ),
            "{busy}"
        );
        assert_pair_untouched(&folder, &tauri);
    }
}

#[test]
fn release_deletes_nothing_when_the_folder_or_a_sibling_cannot_be_checked_for_open_files() {
    let fx = Fixture::new();
    let (worktree, folder, tauri) = released_pair(&fx, "unsure");
    for unsure in [&folder, &tauri] {
        let unknown = |f: &Utf8Path| {
            if f == unsure {
                OpenFiles::Unknown("lsof missing".to_owned())
            } else {
                OpenFiles::Clear
            }
        };
        assert!(
            matches!(
                release(&fx.scratch(), &worktree, &fx.repo, &unknown),
                Err(Error::OpenCheckFailed(f, why)) if f == *unsure && why == "lsof missing"
            ),
            "{unsure}"
        );
        assert_pair_untouched(&folder, &tauri);
    }
}

#[test]
fn the_binary_refuses_to_release_while_a_file_in_a_sibling_is_open() {
    let fx = Fixture::new();
    let (worktree, folder, tauri) = released_pair(&fx, "held");
    let args = ["release", worktree.as_str(), "--repo", fx.repo.as_str()];

    // Through the binary, which runs the real `lsof +D`: this test needs lsof on the path.
    let held = fs::File::open(tauri.join("debug/app")).expect("open");
    let out = fx.bin_rooted(&args);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert!(
        stderr(&out).contains(&format!("{tauri} has files open in it")),
        "{}",
        stderr(&out)
    );
    assert_pair_untouched(&folder, &tauri);

    // Control: with the file closed, the same call deletes both.
    drop(held);
    let out = fx.bin_rooted(&args);
    assert!(out.status.success(), "{}", stderr(&out));
    for dir in [&folder, &tauri] {
        assert!(fs::symlink_metadata(dir).is_err(), "{dir} survived");
    }
}

#[test]
fn release_refuses_a_name_on_the_keep_list_with_or_without_its_folder() {
    let fx = Fixture::new();
    for name in ["main", "wt-batch3"] {
        // A worktree of a kept name that is gone and that git never listed.
        let worktree = fx.base.join("gone").join(name);
        let folder = fx.root.join(format!("hylla-build-{name}"));
        let tauri = fx.root.join(format!("hylla-build-{name}-tauri"));
        let refused = || {
            matches!(
                release(&fx.scratch(), &worktree, &fx.repo, &no_open_files),
                Err(Error::KeepList(f)) if f == folder
            )
        };
        assert!(refused(), "{name}, no folder on disk");

        fs::create_dir_all(&folder).expect("folder");
        fx.mark(&folder, &worktree);
        fs::write(folder.join("artifact.bin"), vec![6u8; 16]).expect("artifact");
        fs::create_dir_all(tauri.join("debug")).expect("tauri");
        fs::write(tauri.join("debug/app"), vec![8u8; 24]).expect("tauri artifact");
        assert!(refused(), "{name}");
        assert_pair_untouched(&folder, &tauri);
    }
}

#[test]
fn a_sibling_that_cannot_be_deleted_leaves_the_folder_and_its_marker() {
    use std::os::unix::fs::PermissionsExt as _;

    let fx = Fixture::new();
    let (worktree, folder, tauri) = released_pair(&fx, "stuck");
    // A read-only folder refuses the removal of the file inside it.
    let locked = tauri.join("debug");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).expect("lock");

    let result = release(&fx.scratch(), &worktree, &fx.repo, &no_open_files);
    // Writable again before any assert, so the temp folder can be removed.
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("unlock");
    assert!(
        matches!(&result, Err(Error::Io { path, .. }) if *path == tauri),
        "{result:?}"
    );
    assert_pair_untouched(&folder, &tauri);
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
fn claim_without_adopt_refuses_an_unmarked_folder() {
    let fx = Fixture::new();
    let wt = fx.base.join("early");
    fs::create_dir_all(&wt).expect("wt");
    let folder = fx.folder(&wt);
    fs::create_dir_all(&folder).expect("folder");
    assert!(matches!(
        claim(&fx.scratch(), &wt),
        Err(Error::UnmarkedFolder(f)) if f == folder
    ));
    assert!(!folder.join(OWNER_MARKER).exists(), "claim marked it");
}

#[test]
fn adopt_marks_an_unmarked_folder_for_its_worktree_once() {
    let fx = Fixture::new();
    let wt = fx.wt_create("early");
    let folder = fx.folder(&wt);
    // A folder made before its worktree was claimed: the hook's marker taken away.
    fs::remove_file(folder.join(OWNER_MARKER)).expect("drop marker");
    fs::write(folder.join("artifact.bin"), vec![4u8; 64]).expect("artifact");

    // Through the binary, which runs the real `lsof +D`: this test needs lsof on the path.
    let out = fx.bin_rooted(&["claim", "--adopt", wt.as_str(), "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), format!("CARGO_TARGET_DIR={folder}\n"));
    let marker = folder.join(OWNER_MARKER);
    let bytes = fs::read(&marker).expect("marker");
    let owner: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
    assert_eq!(owner, serde_json::json!({ "worktree": wt.as_str() }));
    let modified = fs::metadata(&marker)
        .expect("meta")
        .modified()
        .expect("mtime");

    let again = adopt(&fx.scratch(), &wt, &fx.repo, &no_open_files).expect("adopt again");
    assert!(!again.created, "{again:?}");
    assert_eq!(again.folder, folder);
    assert_eq!(fs::read(&marker).expect("marker"), bytes);
    assert_eq!(
        fs::metadata(&marker)
            .expect("meta")
            .modified()
            .expect("mtime"),
        modified
    );
    assert_eq!(
        fs::read(folder.join("artifact.bin")).expect("artifact"),
        vec![4u8; 64]
    );
    // Once adopted, a plain claim confirms it.
    assert!(!claim(&fx.scratch(), &wt).expect("claim").created);
}

#[test]
fn adopt_refuses_a_worktree_git_does_not_list_so_release_cannot_delete_its_folder() {
    let fx = Fixture::new();
    let live = fx.wt_create("lane");
    let folder = fx.folder(&live);
    // A live worktree's folder that was never marked, as a folder made before its claim is.
    fs::remove_file(folder.join(OWNER_MARKER)).expect("drop marker");
    fs::write(folder.join("artifact.bin"), vec![5u8; 32]).expect("artifact");
    // A plain directory whose last path part gives the same folder name.
    let impostor = fx.base.join("stray").join(live.file_name().expect("name"));
    fs::create_dir_all(&impostor).expect("impostor");
    let root = fx.scratch();

    match adopt(&root, &impostor, &fx.repo, &no_open_files) {
        Err(Error::NotListed { worktree, repo }) => {
            assert_eq!(worktree, impostor);
            assert_eq!(repo, fx.repo);
        }
        other => panic!("expected NotListed, got {other:?}"),
    }
    let out = fx.bin_rooted(&[
        "claim",
        "--adopt",
        impostor.as_str(),
        "--repo",
        fx.repo.as_str(),
    ]);
    assert!(!out.status.success(), "the binary adopted a stray path");
    let out = fx.bin_rooted(&["claim", "--adopt", impostor.as_str()]);
    assert!(!out.status.success(), "--adopt ran without --repo");
    assert!(
        !folder.join(OWNER_MARKER).exists(),
        "a refused adopt marked it"
    );

    fs::remove_dir(&impostor).expect("rmdir impostor");
    assert!(matches!(
        release(&root, &impostor, &fx.repo, &no_open_files),
        Err(Error::UnmarkedFolder(f)) if f == folder
    ));
    assert_eq!(
        fs::read(folder.join("artifact.bin")).expect("artifact"),
        vec![5u8; 32]
    );
}

#[test]
fn adopt_refuses_a_folder_owned_by_another_worktree() {
    let fx = Fixture::new();
    let wt = fx.wt_create("same");
    let folder = fx.folder(&wt);
    let other = fx.base.join("elsewhere/same");
    fx.mark(&folder, &other);
    let marker = folder.join(OWNER_MARKER);
    let before = fs::read(&marker).expect("marker");
    match adopt(&fx.scratch(), &wt, &fx.repo, &no_open_files) {
        Err(Error::OwnedByOther { owner, .. }) => assert_eq!(owner, other),
        other => panic!("expected OwnedByOther, got {other:?}"),
    }
    assert_eq!(fs::read(&marker).expect("marker"), before);
}

#[test]
fn adopt_refuses_a_folder_in_use_or_one_it_cannot_check() {
    let fx = Fixture::new();
    let wt = fx.wt_create("busy");
    let folder = fx.folder(&wt);
    fs::remove_file(folder.join(OWNER_MARKER)).expect("drop marker");
    let root = fx.scratch();

    let in_use = |_: &Utf8Path| OpenFiles::Some("pids 1".to_owned());
    assert!(matches!(
        adopt(&root, &wt, &fx.repo, &in_use),
        Err(Error::InUse(f, who)) if f == folder && who == "pids 1"
    ));
    let unknown = |_: &Utf8Path| OpenFiles::Unknown("lsof missing".to_owned());
    assert!(matches!(
        adopt(&root, &wt, &fx.repo, &unknown),
        Err(Error::OpenCheckFailed(f, why)) if f == folder && why == "lsof missing"
    ));
    assert!(
        !folder.join(OWNER_MARKER).exists(),
        "a refused adopt marked it"
    );
}

#[test]
fn adopt_leaves_the_siblings_unmarked_so_release_still_deletes_them() {
    let fx = Fixture::new();
    let wt = fx.wt_create("early");
    let folder = fx.folder(&wt);
    // A folder made before its worktree was claimed: the hook's marker taken away.
    fs::remove_file(folder.join(OWNER_MARKER)).expect("drop marker");
    let tauri = fx
        .root
        .join(format!("{}-tauri", folder.file_name().expect("name")));
    fs::create_dir_all(tauri.join("debug")).expect("tauri");
    fs::write(tauri.join("debug/app"), vec![2u8; 20]).expect("tauri artifact");

    let made = adopt(&fx.scratch(), &wt, &fx.repo, &no_open_files).expect("adopt");
    assert!(made.created, "{made:?}");
    assert!(folder.join(OWNER_MARKER).is_file());
    assert!(
        !tauri.join(OWNER_MARKER).exists(),
        "adopt marked the sibling"
    );

    fx.wt_remove("early");
    let gone = release(&fx.scratch(), &wt, &fx.repo, &no_open_files).expect("release");
    let deleted: Vec<_> = gone.iter().map(|d| d.folder.clone()).collect();
    assert_eq!(deleted, vec![folder.clone(), tauri.clone()]);
    for dir in [&folder, &tauri] {
        assert!(fs::symlink_metadata(dir).is_err(), "{dir} survived");
    }
}

#[test]
fn adopt_refuses_a_symlinked_folder() {
    let fx = Fixture::new();
    let wt = fx.wt_create("linked");
    let outside = fx.base.join("outside");
    fs::create_dir_all(&outside).expect("outside");
    let folder = fx.folder(&wt);
    fs::remove_dir_all(&folder).expect("drop folder");
    std::os::unix::fs::symlink(&outside, &folder).expect("symlink");

    assert!(matches!(
        adopt(&fx.scratch(), &wt, &fx.repo, &no_open_files),
        Err(Error::Symlink(f)) if f == folder
    ));
    assert!(
        !outside.join(OWNER_MARKER).exists(),
        "adopt wrote through a link"
    );
}

#[test]
fn adopt_never_creates_a_missing_folder() {
    let fx = Fixture::new();
    let wt = fx.wt_create("missing");
    let folder = fx.folder(&wt);
    fs::remove_dir_all(&folder).expect("drop folder");

    match adopt(&fx.scratch(), &wt, &fx.repo, &no_open_files) {
        Err(Error::Io { path, source }) => {
            assert_eq!(path, folder);
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
        }
        other => panic!("expected a not-found Io error, got {other:?}"),
    }
    assert!(
        fs::symlink_metadata(&folder).is_err(),
        "adopt made the folder"
    );
}

#[test]
fn adopt_refuses_a_worktree_that_is_not_a_directory() {
    let fx = Fixture::new();
    let not_dir = fx.base.join("plain-file");
    fs::write(&not_dir, b"x").expect("file");
    assert!(matches!(
        adopt(&fx.scratch(), &not_dir, &fx.repo, &no_open_files),
        Err(Error::WorktreeNotDirectory(p)) if p == not_dir
    ));
}

#[test]
fn adopt_refuses_a_bad_or_symlinked_marker() {
    let fx = Fixture::new();
    let wt = fx.wt_create("bad");
    let folder = fx.folder(&wt);
    let marker = folder.join(OWNER_MARKER);
    let root = fx.scratch();

    fs::write(&marker, b"not json").expect("bad marker");
    assert!(matches!(
        adopt(&root, &wt, &fx.repo, &no_open_files),
        Err(Error::BadMarker { path, .. }) if path == marker
    ));
    assert_eq!(fs::read(&marker).expect("marker"), b"not json");

    fs::remove_file(&marker).expect("drop marker");
    let target = fx.base.join("marker-target");
    fs::write(&target, b"{}").expect("target");
    std::os::unix::fs::symlink(&target, &marker).expect("symlink marker");
    assert!(matches!(
        adopt(&root, &wt, &fx.repo, &no_open_files),
        Err(Error::Symlink(p)) if p == marker
    ));
    assert_eq!(fs::read(&target).expect("target"), b"{}");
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
        release(&fx.scratch(), &stale, &fx.repo, &no_open_files),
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
        release(&root, &wt, &not_a_repo, &no_open_files),
        Err(Error::Git { .. })
    ));
    assert!(claimed.folder.is_dir());
}

#[test]
fn wt_pre_remove_hook_stops_wt_remove_while_a_file_is_open() {
    let fx = Fixture::new();
    let root = &fx.root;
    let hooks = format!(
        "[pre-start]\nhylla-build = \"'{BIN}' --root '{root}' claim {{{{ worktree_path }}}}\"\n\
         [pre-remove]\nhylla-build = \"'{BIN}' --root '{root}' check-free {{{{ worktree_path }}}} --repo {{{{ repo_path }}}}\"\n"
    );
    fs::write(fx.repo.join(".config/wt.toml"), hooks).expect("wt.toml");
    fx.git(&["add", "."]);
    fx.git(&["commit", "-q", "-m", "hooks"]);

    let feat = fx.wt_create("feat");
    let folder = fx.folder(&feat);
    fs::write(folder.join("artifact.bin"), vec![5u8; 32]).expect("artifact");
    let listed = || {
        stdout(&fx.git(&["worktree", "list", "--porcelain"]))
            .lines()
            .any(|l| l == format!("worktree {feat}"))
    };

    // The real lsof runs in the hook: this test needs it on the path.
    let held = fs::File::open(folder.join("artifact.bin")).expect("open");
    let out = fx.wt_output(&["remove", "feat", "--foreground", "--yes"]);
    let said = format!("{}{}", stdout(&out), stderr(&out));
    assert!(!out.status.success(), "{said}");
    assert!(
        said.contains("wt remove stopped before removing anything"),
        "{said}"
    );
    assert!(feat.is_dir(), "the worktree was removed");
    assert!(listed(), "git no longer lists the worktree");
    assert_eq!(
        fs::read(folder.join("artifact.bin")).expect("artifact kept"),
        vec![5u8; 32]
    );

    // Control: with the file closed, the same remove goes through.
    drop(held);
    fx.wt(&["remove", "feat", "--foreground", "--yes"]);
    assert!(!feat.exists(), "the worktree survived");
    assert!(!listed(), "git still lists the worktree");
}

#[test]
fn check_free_passes_a_listed_worktree_whose_folder_is_gone() {
    let fx = Fixture::new();
    let gone = fx.wt_create("gone");
    fs::remove_dir_all(&gone).expect("drop worktree dir");
    let out = fx.bin_rooted(&["check-free", gone.as_str(), "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "");
}

#[test]
fn check_free_with_no_scratch_root_stops_with_one_sentence() {
    let fx = Fixture::new();
    let feat = fx.wt_create("feat");
    let out = fx
        .bin()
        .args(["check-free", feat.as_str(), "--repo", fx.repo.as_str()])
        .output()
        .expect("spawn");
    assert!(!out.status.success());
    assert!(
        stderr(&out)
            .contains("wt remove stopped before removing anything: no scratch root declared"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn check_free_only_notes_a_foreign_or_unmarked_folder_and_exits_0() {
    let fx = Fixture::new();
    let feat = fx.wt_create("feat");
    let folder = fx.folder(&feat);
    let args = ["check-free", feat.as_str(), "--repo", fx.repo.as_str()];

    fx.mark(&folder, &fx.base.join("elsewhere"));
    let out = fx.bin_rooted(&args);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("belongs to worktree"),
        "{}",
        stderr(&out)
    );

    fs::remove_file(folder.join(OWNER_MARKER)).expect("unmark");
    let out = fx.bin_rooted(&args);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("has no"), "{}", stderr(&out));
}

#[test]
fn release_takes_its_paths_out_of_basedirs_but_not_a_live_lanes_folder() {
    let fx = Fixture::new();
    let config = sccache_config(&fx.home);
    let head = "# sccache settings.\nbasedirs = [\n  \"/c/main\",\n";
    let tail = "]\n\n[cache.disk]\ndir = \"/b/sccache\"\n";
    fs::write(&config, format!("{head}{tail}")).expect("sccache config");

    // The pre-start hook claims each lane, which adds its paths.
    let x = fx.wt_create("x");
    let x_tauri = fx.wt_create("x-tauri");
    let fx_dir = fx.folder(&x);
    let ft_dir = fx.folder(&x_tauri);
    assert_eq!(ft_dir, Utf8PathBuf::from(format!("{fx_dir}-tauri")));
    let entry = |p: &dyn std::fmt::Display| format!("  \"{p}\",\n");
    let kept = [
        entry(&ft_dir),
        entry(&x_tauri),
        entry(&format!("{ft_dir}-tauri")),
        entry(&format!("{ft_dir}-mobile")),
    ]
    .concat();
    assert_eq!(
        fs::read_to_string(&config).expect("read"),
        [
            head.to_owned(),
            entry(&x),
            entry(&fx_dir),
            entry(&ft_dir),
            entry(&format!("{fx_dir}-mobile")),
            entry(&x_tauri),
            entry(&format!("{ft_dir}-tauri")),
            entry(&format!("{ft_dir}-mobile")),
            tail.to_owned(),
        ]
        .concat(),
        "claim added each lane's four paths, a shared one once"
    );

    // Not `wt_remove`: its check that git lists no `.x` would match `.x-tauri`.
    fx.wt(&["remove", "x", "--foreground", "--yes", "--no-hooks"]);
    let out = fx.bin_rooted(&["release", x.as_str(), "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("sccache: removed 3 paths from basedirs"),
        "{}",
        stderr(&out)
    );
    assert_eq!(
        fs::read_to_string(&config).expect("read"),
        format!("{head}{kept}{tail}")
    );
}

#[test]
fn check_free_passes_a_worktree_whose_name_gives_no_build_folder() {
    let fx = Fixture::new();
    let odd = fx.base.join("a+b");
    fx.git(&["worktree", "add", "-q", "-b", "odd", odd.as_str()]);
    let out = fx.bin_rooted(&["check-free", odd.as_str(), "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "");
    assert!(
        stderr(&out).contains("does not slug cleanly")
            && stderr(&out).contains("no build folder to check"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn claim_and_release_with_no_sccache_file_say_so_in_one_line_and_create_nothing() {
    let fx = Fixture::new();
    let config = sccache_config(&fx.home);
    let line = format!("sccache: {config} does not exist; basedirs not changed\n");
    let feat = fx.wt_create("feat");
    let folder = fx.folder(&feat);

    let out = fx.bin_rooted(&["claim", feat.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), format!("CARGO_TARGET_DIR={folder}\n"));
    assert_eq!(stderr(&out), line);
    assert!(
        !config.as_std_path().exists(),
        "claim made the sccache file"
    );

    fx.wt_remove("feat");
    let out = fx.bin_rooted(&["release", feat.as_str(), "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stderr(&out), line);
    assert!(
        !config.as_std_path().exists(),
        "release made the sccache file"
    );
}

#[test]
fn claiming_a_lane_again_writes_nothing() {
    let fx = Fixture::new();
    let config = sccache_config(&fx.home);
    fs::write(&config, "basedirs = [\n  \"/c/main\",\n]\n").expect("sccache config");
    let feat = fx.wt_create("feat");
    let before = fs::read(&config).expect("read");
    assert!(
        String::from_utf8_lossy(&before).contains(feat.as_str()),
        "the hook's claim added nothing"
    );
    for _ in 0..2 {
        let out = fx.bin_rooted(&["claim", feat.as_str()]);
        assert!(out.status.success(), "{}", stderr(&out));
        assert!(
            stderr(&out).contains("already right; nothing written"),
            "{}",
            stderr(&out)
        );
        assert_eq!(fs::read(&config).expect("read"), before);
    }
}

#[test]
fn releasing_lane_x_tauri_keeps_the_entry_that_is_lane_xs_sibling() {
    let fx = Fixture::new();
    let config = sccache_config(&fx.home);
    let head = "basedirs = [\n";
    let tail = "]\n";
    fs::write(&config, format!("{head}{tail}")).expect("sccache config");
    let x = fx.wt_create("x");
    let x_tauri = fx.wt_create("x-tauri");
    let fx_dir = fx.folder(&x);
    let ft_dir = fx.folder(&x_tauri);
    let entry = |p: &dyn std::fmt::Display| format!("  \"{p}\",\n");

    fx.wt(&["remove", "x-tauri", "--foreground", "--yes", "--no-hooks"]);
    let out = fx.bin_rooted(&["release", x_tauri.as_str(), "--repo", fx.repo.as_str()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("sccache: removed 3 paths from basedirs"),
        "{}",
        stderr(&out)
    );
    assert_eq!(
        fs::read_to_string(&config).expect("read"),
        [
            head.to_owned(),
            entry(&x),
            entry(&fx_dir),
            entry(&ft_dir),
            entry(&format!("{fx_dir}-mobile")),
            tail.to_owned(),
        ]
        .concat()
    );
}
