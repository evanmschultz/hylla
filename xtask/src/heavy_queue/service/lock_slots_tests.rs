//! Runs through the service on the production [`LockSlots`] under an owned lock root. Two runs
//! take the two real lock folders, each with its own line in heavy-run's format; a third waits
//! while both are taken; each end frees its lock only by its exact line, and the freed slot admits
//! the next run. A lock whose line changed under a run is never removed: the run's claim is kept
//! until its line is back and a console reconcile frees it by that line.

use std::io::Cursor;

use super::admission_tests::{Harness, held_ids};
use super::*;
use crate::heavy_queue::lock_slots::{LockSlots, Probe};
use crate::heavy_run::{self, HOLDER_FILE, LOCK_DIRS};

/// A line another process wrote over a run's lock.
const FOREIGN: &str = "someone-else pid=2 token=00000000000000aa\n";
const PATIENCE: Duration = Duration::from_secs(10);

fn plenty(_: &Path) -> io::Result<u64> {
    Ok(u64::MAX)
}

/// The harness's volume and lock root read as one mounted device, every other folder as the boot
/// disk's.
fn mounted(path: &Path) -> io::Result<u64> {
    Ok(if path.ends_with("disk") || path.ends_with("locks") {
        2
    } else {
        1
    })
}

/// A service on the production slots, with the lock root it made in the harness's folder.
fn start(holders: &[&str]) -> (Harness, PathBuf) {
    let mut locks = PathBuf::new();
    let h = Harness::start_with_slots(holders, |root, config| {
        locks = root.join("locks");
        fs::create_dir(&locks).unwrap();
        let slots = LockSlots::new(config, locks.clone()).with_probe(Probe {
            free_bytes: plenty,
            device: mounted,
        });
        Arc::new(slots) as Arc<dyn Slots>
    });
    (h, locks)
}

fn meta(h: &Harness, id: RunId) -> Meta {
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.meta(id).unwrap().unwrap()
}

/// The slot and the exact lock line the run's record names.
fn taken(h: &Harness, id: RunId) -> (PathBuf, String) {
    let meta = meta(h, id);
    (meta.slot.unwrap(), meta.lock_line.unwrap())
}

fn holder_of(slot: &Path) -> String {
    fs::read_to_string(slot.join(HOLDER_FILE)).unwrap()
}

fn assert_ok(h: &Harness, holder: &str, id: RunId) {
    match h.wait(holder, id) {
        Reply::End {
            state: State::Ok, ..
        } => {}
        other => panic!("{id} did not end ok: {other:?}"),
    }
}

fn wait_for_hold(h: &Harness, reason: &str) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let view = h.list();
        if view.hold.as_deref() == Some(reason) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the hold never read {reason:?}: {view:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

/// A reconcile of `id`, confirmed by typing the id again, as a terminal would drive the console.
fn reconcile(h: &Harness, id: RunId) -> String {
    let lines = format!("reconcile {id}\n{id}\n");
    let mut out = Vec::new();
    h.service
        .as_ref()
        .unwrap()
        .console(Cursor::new(lines.into_bytes()), &mut out, true)
        .unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn two_runs_take_real_locks_and_each_exact_release_admits_the_next() {
    let (h, locks) = start(&["ada", "bo", "cy"]);
    let dirs: Vec<PathBuf> = LOCK_DIRS.iter().map(|name| locks.join(name)).collect();
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    let (a_slot, a_line) = taken(&h, a);
    let (b_slot, b_line) = taken(&h, b);
    assert_eq!((&a_slot, &b_slot), (&dirs[0], &dirs[1]));
    let pid = std::process::id();
    assert!(
        a_line.starts_with(&format!("ada run={a} pid={pid} token=")),
        "{a_line:?}"
    );
    assert!(
        b_line.starts_with(&format!("bo run={b} pid=")),
        "{b_line:?}"
    );
    assert_eq!(holder_of(&a_slot), a_line);
    assert_eq!(holder_of(&b_slot), b_line);
    let status = heavy_run::statuses(&dirs);
    assert!(status.contains(a_line.trim_end()), "{status}");
    assert!(status.contains(b_line.trim_end()), "{status}");

    let c = h.submit("cy", "k1");
    wait_for_hold(&h, "all 2 slots busy");
    assert_eq!(h.runner.starts(), vec![a, b], "{c} waits for a slot");

    h.runner.finish(a);
    assert_ok(&h, "ada", a);
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    assert!(meta(&h, a).lock_released_at.is_some());
    let (c_slot, c_line) = taken(&h, c);
    assert_eq!(c_slot, dirs[0], "{c} takes the slot {a} freed");
    assert_ne!(c_line, a_line);
    assert!(c_line.starts_with(&format!("cy run={c} ")), "{c_line:?}");
    assert_eq!(holder_of(&c_slot), c_line);
    assert_eq!(holder_of(&b_slot), b_line, "{b}'s lock is untouched");

    h.runner.finish(b);
    assert_ok(&h, "bo", b);
    h.runner.finish(c);
    assert_ok(&h, "cy", c);
    for id in [a, b, c] {
        assert!(meta(&h, id).lock_released_at.is_some(), "{id}");
    }
    assert!(!dirs[0].exists() && !dirs[1].exists());
    assert_eq!(fs::read_dir(&locks).unwrap().count(), 0, "no lock is left");
}

#[test]
fn a_lock_whose_line_changed_is_kept_until_a_reconcile_frees_it_by_its_line() {
    let (h, locks) = start(&["ada", "bo", "cy"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let (slot, line) = taken(&h, a);
    fs::write(slot.join(HOLDER_FILE), FOREIGN).unwrap();
    h.runner.finish(a);
    assert_ok(&h, "ada", a);
    let a_meta = meta(&h, a);
    assert_eq!(a_meta.lock_released_at, None, "{a_meta:?}");
    assert!(
        a_meta
            .held
            .as_deref()
            .is_some_and(|why| why.contains("not the run's line")),
        "{a_meta:?}"
    );
    assert_eq!(holder_of(&slot), FOREIGN, "the changed lock stays");
    assert_eq!(held_ids(&h.list()), vec![a]);

    // The other slot still admits.
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    let (b_slot, b_line) = taken(&h, b);
    assert_eq!(b_slot, locks.join(LOCK_DIRS[1]));

    fs::write(slot.join(HOLDER_FILE), &line).unwrap();
    let out = reconcile(&h, a);
    assert!(
        out.contains("released its lock and recorded it free"),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some(), "{out}");
    assert!(!slot.exists(), "{out}");
    assert_eq!(holder_of(&b_slot), b_line, "{b}'s lock is untouched");

    let c = h.submit("cy", "k1");
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    let (c_slot, c_line) = taken(&h, c);
    assert_eq!(c_slot, slot, "{c} takes the slot the reconcile freed");
    assert_ne!(c_line, line);
    h.runner.finish(b);
    assert_ok(&h, "bo", b);
    h.runner.finish(c);
    assert_ok(&h, "cy", c);
    assert_eq!(fs::read_dir(&locks).unwrap().count(), 0, "no lock is left");
}
