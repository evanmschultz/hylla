//! `sweep` with real git and real worktrunk (`wt`) in temp folders: what it deletes, what it
//! keeps and why, and that one bad folder never stops it.

use crate::common;

use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use camino::{Utf8Path, Utf8PathBuf};
use common::{Fixture, size_of, stderr, stdout};
use hylla_build_clean::{
    Error, Gone, Kept, OpenFiles, Outcome, SweepOptions, SweepReport, claim, lsof_open_files,
    release, sweep,
};

fn outcome_of(report: &SweepReport, folder: &Utf8Path) -> Outcome {
    report
        .folders
        .iter()
        .find(|s| s.folder.as_path() == folder)
        .unwrap_or_else(|| panic!("{folder} was not judged: {report:?}"))
        .outcome
        .clone()
}

fn no_open_files(_: &Utf8Path) -> OpenFiles {
    OpenFiles::Clear
}

#[test]
fn sweep_deletes_gone_worktrees_folders_and_keeps_the_rest() {
    let fx = Fixture::new();
    let live = fx.wt_create("live");
    let gone = fx.wt_create("gone");
    let gone_dir = fx.folder(&gone);
    let gone_tauri = Utf8PathBuf::from(format!("{gone_dir}-tauri"));
    let live_dir = fx.folder(&live);
    let live_mobile = Utf8PathBuf::from(format!("{live_dir}-mobile"));
    let not_ours = fx.root.join("left-behind");
    let gate = fx.root.join("hylla-build-wt-batch3");
    let extra = fx.root.join("hylla-build-mine");
    let stable = fx.root.join("hylla-stable-dda8-cli");
    for dir in [&gone_tauri, &live_mobile, &not_ours, &gate, &extra, &stable] {
        fs::create_dir_all(dir).expect("folder");
    }
    fs::write(gone_tauri.join("app"), vec![5u8; 30]).expect("artifact");
    let outside = fx.base.join("elsewhere");
    fs::create_dir_all(&outside).expect("elsewhere");
    let link = fx.root.join("hylla-build-a-link");
    std::os::unix::fs::symlink(&outside, &link).expect("symlink");
    fx.wt_remove("gone");

    let keep = vec!["hylla-build-mine".to_owned()];
    let repos = vec![fx.repo.clone()];
    let opts = SweepOptions {
        repos: &repos,
        keep: &keep,
        dry_run: true,
    };
    let report = sweep(&fx.scratch(), &opts, &lsof_open_files).expect("dry run");
    let expected = [
        (
            &gone_dir,
            Outcome::WouldDelete(Gone::OwnerGone(gone.clone())),
        ),
        (&gone_tauri, Outcome::WouldDelete(Gone::Unmarked)),
        (&live_dir, Outcome::Kept(Kept::NameLive(live.clone()))),
        (&live_mobile, Outcome::Kept(Kept::NameLive(live.clone()))),
        (&gate, Outcome::Kept(Kept::KeepList)),
        (&extra, Outcome::Kept(Kept::KeepList)),
        (&stable, Outcome::Kept(Kept::KeepList)),
        (&link, Outcome::Kept(Kept::Symlink)),
    ];
    for (folder, want) in &expected {
        assert_eq!(&outcome_of(&report, folder), want, "{folder}");
    }
    assert_eq!(report.folders.len(), expected.len(), "{report:?}");
    // `left-behind` and the root marker are not build-folder names: never judged.
    assert_eq!(report.skipped, 2, "{report:?}");
    let sized = report.folders.iter().find(|s| s.folder == gone_tauri);
    assert_eq!(sized.and_then(|s| s.bytes), Some(size_of(&gone_tauri)));

    let dry = fx.bin_rooted(&["sweep", "--dry-run", "--repo", fx.repo.as_str()]);
    assert!(dry.status.success(), "{}", stderr(&dry));
    let text = stdout(&dry);
    assert!(
        text.contains(&format!("would delete {gone_tauri} 30 bytes: ")),
        "{text}"
    );
    // Without --keep, the extra folder is an unmarked orphan.
    assert_eq!(text.lines().count(), expected.len(), "{text}");
    for dir in [&gone_dir, &gone_tauri, &extra] {
        assert!(dir.is_dir(), "the dry run deleted {dir}");
    }

    let real = fx.bin_rooted(&[
        "sweep",
        "--repo",
        fx.repo.as_str(),
        "--keep",
        "hylla-build-mine",
    ]);
    assert!(real.status.success(), "{}", stderr(&real));
    let text = stdout(&real);
    for dir in [&gone_dir, &gone_tauri] {
        assert!(text.contains(&format!("deleted {dir}: ")), "{text}");
        assert!(fs::symlink_metadata(dir).is_err(), "{dir} survived");
    }
    for dir in [&live_dir, &live_mobile, &not_ours, &gate, &extra, &stable] {
        assert!(dir.is_dir(), "{dir} was deleted");
    }
    assert!(fs::symlink_metadata(&link).is_ok() && outside.is_dir());
}

#[test]
fn sweep_judges_a_folder_by_its_name_before_a_marker_moved_in_from_another() {
    let fx = Fixture::new();
    let api = fx.wt_create("nostatus-api");
    let folder = fx.folder(&api);
    // The marker names another worktree, gone and never listed.
    let other = fx.base.join("repo.nostatus");
    fx.mark(&folder, &other);
    let repos = vec![fx.repo.clone()];
    let opts = SweepOptions {
        repos: &repos,
        keep: &[],
        dry_run: false,
    };

    let report = sweep(&fx.scratch(), &opts, &no_open_files).expect("sweep");
    assert_eq!(
        outcome_of(&report, &folder),
        Outcome::Kept(Kept::NameLive(api.clone()))
    );
    assert!(folder.is_dir(), "a live worktree's folder was deleted");

    fx.wt_remove("nostatus-api");
    // release, which trusts the marker, refuses either name; sweep can clear it.
    assert!(matches!(
        release(&fx.scratch(), &api, &fx.repo, &no_open_files),
        Err(Error::OwnedByOther { .. })
    ));
    let report = sweep(&fx.scratch(), &opts, &no_open_files).expect("sweep");
    assert_eq!(
        outcome_of(&report, &folder),
        Outcome::Deleted(Gone::OwnerGone(other))
    );
    assert!(fs::symlink_metadata(&folder).is_err(), "folder survived");
}

#[test]
fn sweep_keeps_what_it_cannot_check_and_goes_on() {
    let fx = Fixture::new();
    // An entry the sweep may not read, like the volume's `.DocumentRevisions-V100`.
    let system = fx.root.join(".DocumentRevisions-V100");
    let locked = fx.root.join("hylla-build-locked");
    for dir in [&system, &locked] {
        fs::create_dir_all(dir).expect("dir");
        fs::set_permissions(dir, fs::Permissions::from_mode(0o000)).expect("chmod");
    }
    // A claimed worktree folder git does not list but that is still on disk: a wrong --repo.
    let unlisted = fx.base.join("unlisted");
    fs::create_dir_all(&unlisted).expect("unlisted");
    let unlisted_dir = claim(&fx.scratch(), &unlisted).expect("claim").folder;
    let busy = fx.root.join("hylla-build-busy");
    let unsure = fx.root.join("hylla-build-unsure");
    let free = fx.root.join("hylla-build-free");
    for dir in [&busy, &unsure, &free] {
        fs::create_dir_all(dir).expect("dir");
    }
    let open_files = |f: &Utf8Path| {
        if f == busy.as_path() {
            OpenFiles::Some("pids 1".to_owned())
        } else if f == unsure.as_path() {
            OpenFiles::Unknown("lsof missing".to_owned())
        } else {
            OpenFiles::Clear
        }
    };
    let repos = vec![fx.repo.clone()];
    let opts = SweepOptions {
        repos: &repos,
        keep: &[],
        dry_run: false,
    };
    let result = sweep(&fx.scratch(), &opts, &open_files);
    for dir in [&system, &locked] {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).expect("chmod back");
    }
    let report = result.expect("sweep goes on past unreadable entries");

    assert!(matches!(
        outcome_of(&report, &locked),
        Outcome::Kept(Kept::Unreadable(_))
    ));
    assert_eq!(
        outcome_of(&report, &unlisted_dir),
        Outcome::Kept(Kept::OwnerOnDisk(unlisted.clone()))
    );
    assert_eq!(
        outcome_of(&report, &busy),
        Outcome::Kept(Kept::InUse("pids 1".to_owned()))
    );
    assert!(matches!(
        outcome_of(&report, &unsure),
        Outcome::Kept(Kept::OpenCheckFailed(_))
    ));
    assert_eq!(outcome_of(&report, &free), Outcome::Deleted(Gone::Unmarked));
    assert!(report.folders.iter().all(|s| s.folder != system));
    for dir in [&system, &locked, &unlisted_dir, &busy, &unsure] {
        assert!(dir.is_dir(), "{dir} was deleted");
    }
    assert!(fs::symlink_metadata(&free).is_err(), "free folder survived");
}

#[test]
fn the_real_open_file_check_sees_an_open_file() {
    let fx = Fixture::new();
    let dir = fx.root.join("hylla-build-held");
    fs::create_dir_all(dir.join("deep")).expect("dir");
    fs::write(dir.join("deep/f"), b"x").expect("file");
    assert_eq!(lsof_open_files(&dir), OpenFiles::Clear);
    let held = fs::File::open(dir.join("deep/f")).expect("open");
    assert!(
        matches!(lsof_open_files(&dir), OpenFiles::Some(_)),
        "lsof missed a file this test holds open"
    );
    drop(held);
}
