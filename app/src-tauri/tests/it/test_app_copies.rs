//! Each test app's copy goes when its run ends: removed while its claim still
//! holds, or by the next run's sweep of the shared folder when no run holds it.
//! Every case runs in a temp folder of its own, never the real shared folder.

use crate::background::{self, Swept};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A copy as [`background::wrap_in`] lays one out, at `<dir>/<id>.app`, with
/// `plist` as its `Info.plist`.
fn copy_with(dir: &Path, id: &str, plist: &str) -> PathBuf {
    let wrapper = dir.join(format!("{id}.app"));
    let macos = wrapper.join("Contents/MacOS");
    std::fs::create_dir_all(&macos).expect("the copy's folders");
    std::fs::write(wrapper.join("Contents/Info.plist"), plist).expect("its Info.plist");
    std::fs::write(macos.join("hylla-app"), b"the app").expect("its executable");
    wrapper
}

/// A copy of `id` this suite would have made.
fn own_copy(dir: &Path, id: &str) -> PathBuf {
    copy_with(dir, id, &background::info_plist(id))
}

/// Whether the claim on `id` in `dir` is free: taken at once and let go.
fn free(dir: &Path, id: &str) -> bool {
    background::claim(dir, id, Duration::ZERO).is_ok()
}

/// A claim told to remove its copy removes it as it drops and keeps its lock
/// file; a claim passed on to a relaunch (`Reaped::hand_over`) is never told
/// to, and its copy stays. Neither removes what this suite did not make.
#[test]
fn a_claim_removes_its_copy_only_when_told_and_only_its_own() {
    enum Layout {
        Own,
        OtherPlist,
        #[cfg(unix)]
        Link,
    }
    let cases: Vec<(&str, Layout, bool, bool)> = vec![
        // (case, what is at the path, told to remove, copy still there after)
        ("its run ended: removed", Layout::Own, true, false),
        ("handed to a relaunch: kept", Layout::Own, false, true),
        ("another plist: kept", Layout::OtherPlist, true, true),
        #[cfg(unix)]
        ("a link: kept", Layout::Link, true, true),
    ];
    for (n, (case, layout, told, kept)) in cases.into_iter().enumerate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let id = format!("app.hylla.test.bg-claim-copy-{n}");
        let mut claim = background::claim(dir.path(), &id, Duration::ZERO)
            .unwrap_or_else(|e| panic!("{case}: {e}"));
        let wrapper = dir.path().join(format!("{id}.app"));
        let elsewhere = tempfile::tempdir().expect("tempdir");
        let target = match layout {
            Layout::Own => {
                own_copy(dir.path(), &id);
                None
            }
            Layout::OtherPlist => {
                copy_with(dir.path(), &id, "someone else's plist");
                None
            }
            #[cfg(unix)]
            Layout::Link => {
                let target = own_copy(elsewhere.path(), &id);
                std::os::unix::fs::symlink(&target, &wrapper).expect("a link");
                Some(target)
            }
        };
        if told {
            claim.remove_copy_on_drop();
        }
        assert!(!free(dir.path(), &id), "{case}: the claim did not hold");
        drop(claim);
        assert_eq!(
            wrapper.symlink_metadata().is_ok(),
            kept,
            "{case}: the copy at {} is wrongly {}",
            wrapper.display(),
            if kept { "gone" } else { "still there" }
        );
        assert!(
            background::claim_path(dir.path(), &id).is_file(),
            "{case}: the lock file was removed"
        );
        assert!(free(dir.path(), &id), "{case}: the claim was not let go");
        if let Some(target) = target {
            assert!(
                target.join("Contents/Info.plist").is_file(),
                "{case}: a link's target was touched"
            );
        }
    }
}

/// The sweep removes each copy no run holds and nothing runs from, keeping its
/// lock file, and leaves a held copy, one in use, one with no lock file, and
/// anything this suite did not make.
#[test]
fn the_sweep_removes_only_copies_no_run_holds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let elsewhere = tempfile::tempdir().expect("tempdir");
    let id = |name: &str| format!("app.hylla.test.bg-sweep-{name}");
    let lock = |name: &str| {
        std::fs::write(background::claim_path(dir.path(), &id(name)), "").expect("a lock file");
    };
    // (name, what the sweep must do, its copy still there after)
    let mut expected: Vec<(String, Swept, bool)> = Vec::new();

    own_copy(dir.path(), &id("unheld"));
    lock("unheld");
    expected.push((id("unheld"), Swept::Removed, false));

    own_copy(dir.path(), &id("held"));
    let held = background::claim(dir.path(), &id("held"), Duration::ZERO).expect("hold it");
    expected.push((id("held"), Swept::Held, true));

    own_copy(dir.path(), &id("running"));
    lock("running");
    expected.push((id("running"), Swept::InUse, true));

    own_copy(dir.path(), &id("no-lock"));
    expected.push((id("no-lock"), Swept::NoLock, true));

    copy_with(dir.path(), &id("other-plist"), "someone else's plist");
    lock("other-plist");
    expected.push((id("other-plist"), Swept::NotOurs, true));

    #[cfg(unix)]
    {
        let target = own_copy(elsewhere.path(), &id("link"));
        std::os::unix::fs::symlink(&target, dir.path().join(format!("{}.app", id("link"))))
            .expect("a link");
        lock("link");
        expected.push((id("link"), Swept::NotOurs, true));
    }

    let foreign = "com.example.someone.app";
    std::fs::create_dir_all(dir.path().join(foreign)).expect("a foreign app");
    expected.push((
        foreign.trim_end_matches(".app").to_owned(),
        Swept::NotOurs,
        true,
    ));

    let running = dir.path().join(format!("{}.app", id("running")));
    let swept = background::sweep_copies(dir.path(), &mut |wrapper| wrapper == running);

    for (stem, what, kept) in &expected {
        let name = format!("{stem}.app");
        let got = swept.iter().find(|(n, _)| *n == name).map(|(_, s)| s);
        assert_eq!(got, Some(what), "{name}: swept {swept:?}");
        assert_eq!(
            dir.path().join(&name).symlink_metadata().is_ok(),
            *kept,
            "{name}: after {what:?} its copy is wrongly {}",
            if *kept { "gone" } else { "still there" }
        );
    }
    assert_eq!(swept.len(), expected.len(), "swept {swept:?}");
    for name in ["unheld", "held", "running", "other-plist"] {
        assert!(
            background::claim_path(dir.path(), &id(name)).is_file(),
            "{name}: its lock file was removed"
        );
    }
    assert!(free(dir.path(), &id("unheld")), "the sweep kept a lock");
    assert!(
        !free(dir.path(), &id("held")),
        "the held copy's claim was let go"
    );
    assert!(
        !background::claim_path(dir.path(), &id("no-lock")).exists(),
        "the sweep made a lock file"
    );
    assert!(
        elsewhere
            .path()
            .join(format!("{}.app/Contents/Info.plist", id("link")))
            .is_file()
            || cfg!(not(unix)),
        "a link's target was touched"
    );
    drop(held);
}
