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

/// Whether the lock of the claim on `id` in `dir` is free: taken at once
/// and let go. Probed by a lock of its own, never [`background::claim`],
/// which would wait for the lock.
fn free(dir: &Path, id: &str) -> bool {
    let path = background::claim_path(dir, id);
    let file = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&path)
    {
        Ok(file) => file,
        // No lock file: no claim was ever taken here.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return true,
        Err(e) => panic!("open {}: {e}", path.display()),
    };
    match file.try_lock() {
        Ok(()) => true,
        Err(std::fs::TryLockError::WouldBlock) => false,
        Err(std::fs::TryLockError::Error(e)) => panic!("lock {}: {e}", path.display()),
    }
}

/// A removal cut short: `<id>.app.removing` with the app's files and no
/// `Info.plist`.
fn cut_short(dir: &Path, id: &str) -> PathBuf {
    let leftover = background::removal_path(dir, id);
    std::fs::create_dir_all(leftover.join("Contents/MacOS")).expect("the leftover's folders");
    std::fs::write(leftover.join("Contents/MacOS/hylla-app"), b"the app").expect("its executable");
    leftover
}

/// A binary to wrap and the daemon program beside it, in `dir`.
fn fake_bin(dir: &Path) -> PathBuf {
    let bin = dir.join("hylla-app");
    std::fs::write(&bin, b"the app").expect("a fake app");
    std::fs::write(dir.join(background::DAEMON_PROGRAM), b"the daemon").expect("a fake daemon");
    bin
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

/// A claim's drop removes its copy only when the process table shows nothing
/// runs from it; a process that runs from it, or a table that cannot be read,
/// keeps the copy. The table is a hand-written fake, never the machine's.
#[test]
fn a_claims_drop_removes_its_copy_only_when_nothing_runs_from_it() {
    enum Table {
        Empty,
        AppInCopy,
        Elsewhere,
        Fails,
    }
    // (case, the table the drop reads, its copy still there after)
    let cases = [
        ("nothing runs from the copy: removed", Table::Empty, false),
        ("its app runs from it: kept", Table::AppInCopy, true),
        ("a process runs elsewhere: removed", Table::Elsewhere, false),
        ("ps fails: kept", Table::Fails, true),
    ];
    for (n, (case, table, kept)) in cases.into_iter().enumerate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(dir.path()).expect("resolve the tempdir");
        let id = format!("app.hylla.test.bg-drop-decides-{n}");
        let wrapper = own_copy(&root, &id);
        let app = wrapper
            .join("Contents/MacOS/hylla-app")
            .display()
            .to_string();
        let mut reads = 0;
        let got = background::remove_unused_copy(&wrapper, &id, &mut || {
            reads += 1;
            match table {
                Table::Empty => Ok(Vec::new()),
                Table::AppInCopy => Ok(vec![(4242, app.clone())]),
                Table::Elsewhere => Ok(vec![(4242, "/usr/bin/true".to_owned())]),
                Table::Fails => Err("ps ended 1".to_owned()),
            }
        });
        assert_eq!(reads, 1, "{case}: the table was read {reads} times");
        let expected_kind = match table {
            Table::Empty | Table::Elsewhere => matches!(got, Swept::Removed),
            Table::AppInCopy => matches!(got, Swept::InUse),
            Table::Fails => matches!(got, Swept::Failed(_)),
        };
        assert!(expected_kind, "{case}: got {got:?}");
        assert_eq!(
            wrapper.symlink_metadata().is_ok(),
            kept,
            "{case}: the copy is wrongly {}",
            if kept { "gone" } else { "still there" }
        );
    }
}

/// Of the daemon pids a launch's evidence names, the ones a drop ends are those
/// still running from the launch's copy, whether or not its app still runs:
/// each once however often it is named; a pid that names no process is
/// skipped; a pid another program holds now is refused and said, never ended.
/// The process table is a hand-written fake, never the machine's.
#[test]
fn own_daemons_are_those_its_copy_runs_with_the_app_gone() {
    let copy = PathBuf::from("/shared/app.hylla.test.bg-drop-daemon-0.app");
    let daemon = copy.join("Contents/MacOS").join(background::DAEMON_PROGRAM);
    // The app, pid 10, has quit: the table no longer lists it.
    let table = [(20, daemon), (30, PathBuf::from("/bin/zsh"))];
    let mut capture = |pid: u32| match table.iter().find(|(listed, _)| *listed == pid) {
        None => Ok(None),
        Some((_, exe)) if exe.starts_with(&copy) => Ok(Some(pid)),
        Some((_, exe)) => Err(format!("pid {pid} runs {}", exe.display())),
    };
    struct Case {
        name: &'static str,
        /// The pids the launch's log, socket and hand-over name.
        evidence: Vec<u32>,
        ended: Vec<u32>,
        refused: Vec<u32>,
    }
    let cases = [
        Case {
            name: "app gone, its daemon runs from the copy: ended",
            evidence: vec![10, 20],
            ended: vec![20],
            refused: vec![],
        },
        Case {
            name: "named by its log and its socket: ended once",
            evidence: vec![20, 10, 20],
            ended: vec![20],
            refused: vec![],
        },
        Case {
            name: "a named pid another program holds now: refused",
            evidence: vec![30, 20],
            ended: vec![20],
            refused: vec![30],
        },
        Case {
            name: "every named pid gone: nothing",
            evidence: vec![10],
            ended: vec![],
            refused: vec![],
        },
    ];
    for Case {
        name: case,
        evidence,
        ended,
        refused,
    } in cases
    {
        let (ours, foreign) = background::own_daemons(evidence, &mut capture);
        assert_eq!(ours, ended, "{case}: ended");
        let foreign: Vec<u32> = foreign.iter().map(|(pid, _)| *pid).collect();
        assert_eq!(foreign, refused, "{case}: refused");
    }
}

/// A quit fixture's drop ends its daemon and removes its copy as every launch's
/// does, and keeps the bundle state its test releases itself; another launch's
/// drop forgets that state too. The process table is a hand-written fake.
#[test]
fn a_quit_fixtures_drop_ends_its_daemon_and_keeps_its_bundle_state() {
    let copy = PathBuf::from("/shared/app.hylla.test.bg-quit-daemon-0.app");
    let daemon = copy.join("Contents/MacOS").join(background::DAEMON_PROGRAM);
    // The app, pid 10, has quit; its daemon, pid 20, runs from the copy.
    let table = [(20, daemon)];
    let mut capture = |pid: u32| match table.iter().find(|(listed, _)| *listed == pid) {
        None => Ok(None),
        Some((_, exe)) if exe.starts_with(&copy) => Ok(Some(pid)),
        Some((_, exe)) => Err(format!("pid {pid} runs {}", exe.display())),
    };
    // (case, quit fixture, the daemons ended, copy removed, bundle state forgotten)
    let cases: [(&str, bool, Vec<u32>, bool, bool); 2] = [
        ("a quit fixture's launch", true, vec![20], true, false),
        ("any other launch", false, vec![20], true, true),
    ];
    for (case, quit_fixture, ended, remove_copy, forget) in cases {
        let plan = background::teardown(quit_fixture);
        let ours = if plan.end_daemons {
            background::own_daemons(vec![10, 20], &mut capture).0
        } else {
            Vec::new()
        };
        assert_eq!(ours, ended, "{case}: daemons ended");
        assert_eq!(plan.remove_copy, remove_copy, "{case}: copy removed");
        assert_eq!(
            plan.forget_bundle_state, forget,
            "{case}: bundle state forgotten"
        );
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
    // (name, what the sweep must do, none when it skips the name, its copy
    // still there after)
    let mut expected: Vec<(String, Option<Swept>, bool)> = Vec::new();

    own_copy(dir.path(), &id("unheld"));
    lock("unheld");
    expected.push((id("unheld"), Some(Swept::Removed), false));

    own_copy(dir.path(), &id("held"));
    let held = background::claim(dir.path(), &id("held"), Duration::ZERO).expect("hold it");
    expected.push((id("held"), Some(Swept::Held), true));

    own_copy(dir.path(), &id("running"));
    lock("running");
    expected.push((id("running"), Some(Swept::InUse), true));

    // Listed, then removed by another run before its lock is taken: the
    // judging of `running`, which sorts before it, removes it.
    let vanished = own_copy(dir.path(), &id("vanished"));
    lock("vanished");
    expected.push((id("vanished"), None, false));

    own_copy(dir.path(), &id("no-lock"));
    expected.push((id("no-lock"), Some(Swept::NoLock), true));

    copy_with(dir.path(), &id("other-plist"), "someone else's plist");
    lock("other-plist");
    expected.push((id("other-plist"), Some(Swept::NotOurs), true));

    #[cfg(unix)]
    {
        let target = own_copy(elsewhere.path(), &id("link"));
        std::os::unix::fs::symlink(&target, dir.path().join(format!("{}.app", id("link"))))
            .expect("a link");
        lock("link");
        expected.push((id("link"), Some(Swept::NotOurs), true));
    }

    // Stripped of one `.app` only: `<id>.app` is no launch id.
    let double = format!("{}.app", id("double"));
    copy_with(dir.path(), &double, &background::info_plist(&id("double")));
    lock("double");
    expected.push((double, Some(Swept::NotOurs), true));

    let foreign = "com.example.someone.app";
    std::fs::create_dir_all(dir.path().join(foreign)).expect("a foreign app");
    expected.push((
        foreign.trim_end_matches(".app").to_owned(),
        Some(Swept::NotOurs),
        true,
    ));

    let running = dir.path().join(format!("{}.app", id("running")));
    let swept = background::sweep_copies(dir.path(), &mut |wrapper| {
        if wrapper == running {
            std::fs::remove_dir_all(&vanished).expect("remove the vanished copy");
        }
        wrapper == running
    });

    for (stem, what, kept) in &expected {
        let name = format!("{stem}.app");
        let got = swept.iter().find(|(n, _)| *n == name).map(|(_, s)| s);
        assert_eq!(got, what.as_ref(), "{name}: swept {swept:?}");
        assert_eq!(
            dir.path().join(&name).symlink_metadata().is_ok(),
            *kept,
            "{name}: after {what:?} its copy is wrongly {}",
            if *kept { "gone" } else { "still there" }
        );
    }
    assert_eq!(
        swept.len(),
        expected
            .iter()
            .filter(|(_, what, _)| what.is_some())
            .count(),
        "swept {swept:?}"
    );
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

/// A removal cut short (`<id>.app.removing`, no `Info.plist`) is finished by
/// the next holder of the id's claim, by the sweep when no run holds it, and
/// by the next wrap; a held one is left. A copy removed whole leaves neither
/// name.
#[test]
fn a_removal_cut_short_is_finished_by_the_next_holder() {
    #[derive(Clone, Copy)]
    enum By {
        NextClaim,
        SweepUnheld,
        SweepHeld,
        Wrap,
    }
    // (case, who meets the leftover, the leftover still there after)
    let cases = [
        ("the next claim holder removes it", By::NextClaim, false),
        ("the sweep removes an unheld one", By::SweepUnheld, false),
        ("the sweep leaves a held one", By::SweepHeld, true),
        ("the next wrap removes it", By::Wrap, false),
    ];
    for (n, (case, by, kept)) in cases.into_iter().enumerate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let id = format!("app.hylla.test.bg-cut-short-{n}");
        let name = format!("{id}.app.removing");
        let mut held = None;
        match by {
            By::NextClaim => {
                cut_short(dir.path(), &id);
                held = Some(background::claim(dir.path(), &id, Duration::ZERO).expect(case));
            }
            By::SweepUnheld => {
                cut_short(dir.path(), &id);
                std::fs::write(background::claim_path(dir.path(), &id), "").expect("a lock file");
                let swept = background::sweep_copies(dir.path(), &mut |_| false);
                assert_eq!(swept, vec![(name.clone(), Swept::Removed)], "{case}");
            }
            By::SweepHeld => {
                held = Some(background::claim(dir.path(), &id, Duration::ZERO).expect(case));
                cut_short(dir.path(), &id);
                let swept = background::sweep_copies(dir.path(), &mut |_| false);
                assert_eq!(swept, vec![(name.clone(), Swept::Held)], "{case}");
            }
            By::Wrap => {
                let bins = tempfile::tempdir().expect("tempdir");
                let bin = fake_bin(bins.path());
                own_copy(dir.path(), &id);
                cut_short(dir.path(), &id);
                let wrapper = background::wrap_in(&bin, dir.path(), &id);
                assert!(
                    wrapper.join("Contents/Info.plist").is_file(),
                    "{case}: no new copy"
                );
            }
        }
        assert_eq!(
            background::removal_path(dir.path(), &id).exists(),
            kept,
            "{case}: the leftover is wrongly {}",
            if kept { "gone" } else { "still there" }
        );
        drop(held);
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let id = "app.hylla.test.bg-cut-short-whole";
    let wrapper = own_copy(dir.path(), id);
    assert_eq!(background::remove_copy(&wrapper, id), Ok(true));
    assert!(!wrapper.exists(), "the copy is still there");
    assert!(
        !background::removal_path(dir.path(), id).exists(),
        "the renamed copy is still there"
    );
}

/// The sweep reads a process table for each copy no run holds, under that
/// copy's lock, never one table for the whole folder: a daemon started from a
/// copy after an earlier read keeps that copy. A table that cannot be read
/// keeps every copy.
#[test]
fn the_sweep_reads_the_table_for_each_copy_under_its_lock() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = std::fs::canonicalize(dir.path()).expect("resolve the tempdir");
    let id = |name: &str| format!("app.hylla.test.bg-per-copy-{name}");
    for name in ["a", "b", "c"] {
        own_copy(&root, &id(name));
        std::fs::write(background::claim_path(&root, &id(name)), "").expect("a lock file");
    }
    own_copy(&root, &id("held"));
    let held = background::claim(&root, &id("held"), Duration::ZERO).expect("hold it");
    own_copy(&root, &id("no-lock"));

    let daemon_in_b = root
        .join(format!("{}.app/Contents/MacOS/hylla-sessions", id("b")))
        .display()
        .to_string();
    let mut reads = 0;
    let mut unlocked = Vec::new();
    let swept = background::sweep_with(&root, &mut || {
        reads += 1;
        // The copy being judged is the one whose lock is held now.
        let judged = ["a", "b", "c"]
            .into_iter()
            .filter(|name| !free(&root, &id(name)))
            .collect::<Vec<_>>();
        if judged.len() != 1 {
            unlocked.push(judged.len());
        }
        // A daemon starts from `b` after `a` was judged.
        Ok(if reads >= 2 {
            vec![(4242, daemon_in_b.clone())]
        } else {
            Vec::new()
        })
    });
    assert_eq!(reads, 3, "one read per copy no run holds: {swept:?}");
    assert!(
        unlocked.is_empty(),
        "a table was read while not exactly one copy's lock was held: {unlocked:?}"
    );
    let got = |name: &str| {
        swept
            .iter()
            .find(|(n, _)| *n == format!("{}.app", id(name)))
            .map(|(_, s)| s.clone())
    };
    assert_eq!(got("a"), Some(Swept::Removed));
    assert_eq!(got("b"), Some(Swept::InUse), "a copy a daemon runs from");
    assert_eq!(got("c"), Some(Swept::Removed));
    assert_eq!(got("held"), Some(Swept::Held));
    assert_eq!(got("no-lock"), Some(Swept::NoLock));
    assert!(
        root.join(format!("{}.app", id("b"))).is_dir(),
        "b was removed"
    );
    drop(held);

    let dir = tempfile::tempdir().expect("tempdir");
    let wrapper = own_copy(dir.path(), &id("no-table"));
    std::fs::write(background::claim_path(dir.path(), &id("no-table")), "").expect("a lock file");
    let swept = background::sweep_with(dir.path(), &mut || Err("ps ended 1".to_owned()));
    assert_eq!(
        swept,
        vec![(format!("{}.app", id("no-table")), Swept::InUse)],
        "a copy with no table was not kept"
    );
    assert!(wrapper.is_dir(), "a copy was removed with no process table");
}

/// The claim [`background::wrap_at`] takes is held until the launch of its
/// id takes it, and let go only when that launch's claim drops. A second wrap
/// of the same id reuses it.
#[test]
fn a_wrapped_claim_is_held_until_its_launch_takes_it() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bins = tempfile::tempdir().expect("tempdir");
    let bin = fake_bin(bins.path());
    let id = "app.hylla.test.bg-wrapped-held";
    let wrapper = background::wrap_at(&bin, dir.path(), id);
    assert!(
        wrapper.join("Contents/Info.plist").is_file(),
        "no copy made"
    );
    assert!(!free(dir.path(), id), "the wrap let its claim go");
    background::wrap_at(&bin, dir.path(), id);
    let taken = background::take_wrapped(dir.path(), id).expect("the wrap's claim");
    assert!(
        background::take_wrapped(dir.path(), id).is_none(),
        "the claim was handed out twice"
    );
    assert!(
        !free(dir.path(), id),
        "the claim lapsed as the launch took it"
    );
    drop(taken);
    assert!(free(dir.path(), id), "the launch's claim was not let go");
}

/// A wrap that waits for another run's claim blocks no other launch of this
/// process: the wrapped claims are locked only to add one.
#[test]
fn a_wrap_waiting_for_another_run_blocks_no_other_launch() {
    let dir = tempfile::tempdir().expect("tempdir");
    let bins = tempfile::tempdir().expect("tempdir");
    let bin = fake_bin(bins.path());
    let id = "app.hylla.test.bg-wrap-waits";
    // Another run's hold: a lock of its own, not a claim of this process.
    let other = std::fs::File::create(background::claim_path(dir.path(), id)).expect("a lock");
    other.lock().expect("hold it");
    let waiting = {
        let (dir, bin) = (dir.path().to_path_buf(), bin.clone());
        std::thread::spawn(move || background::wrap_at(&bin, &dir, id))
    };
    std::thread::sleep(Duration::from_millis(300));
    let (sent, got) = std::sync::mpsc::channel();
    let probe_dir = dir.path().to_path_buf();
    std::thread::spawn(move || {
        let found = background::take_wrapped(&probe_dir, "app.hylla.test.bg-another").is_some();
        let _ = sent.send(found);
    });
    let answered = got.recv_timeout(Duration::from_secs(5));
    drop(other);
    let wrapper = waiting.join().expect("the waiting wrap");
    assert_eq!(
        answered,
        Ok(false),
        "another launch was blocked behind the wait"
    );
    assert!(
        wrapper.join("Contents/Info.plist").is_file(),
        "no copy made"
    );
    drop(background::take_wrapped(dir.path(), id).expect("the wrap's claim"));
}

/// A second claim of an id this process holds waits its turn, as a second
/// lane's would: two launchers in one test process take turns on the lock.
#[test]
fn a_second_claim_in_this_process_waits_its_turn() {
    let dir = tempfile::tempdir().expect("tempdir");
    let id = "app.hylla.test.bg-self-held";
    let held = background::claim(dir.path(), id, Duration::ZERO).expect("hold it");
    let second = {
        let dir = dir.path().to_path_buf();
        std::thread::spawn(move || background::claim(&dir, id, background::CLAIM_WAIT))
    };
    std::thread::sleep(Duration::from_millis(300));
    assert!(!second.is_finished(), "the second claim did not wait");
    drop(held);
    let taken = second.join().expect("the second claim's thread");
    assert!(taken.is_ok(), "{:?}", taken.err());
    assert!(!free(dir.path(), id), "the second claim does not hold");
    drop(taken);
    assert!(free(dir.path(), id), "the second claim was not let go");
}
