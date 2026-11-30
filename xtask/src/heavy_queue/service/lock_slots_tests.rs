//! Runs through the service on the production [`LockSlots`] under an owned lock root. Two runs
//! take the two real lock folders, each with its own line in heavy-run's format; a third waits
//! while both are taken; each end frees its lock only by its exact line, and the freed slot admits
//! the next run. A lock whose line changed under a run is never removed: the run's claim is kept
//! until its line is back and a console reconcile frees it by that line. A lock root that cannot
//! be written is a named hold, never "no free slot"; a take that made nothing holds its run with
//! the audited reason and no claim, and ends no queued run; a take that may have left its folder
//! keeps a claim on that slot, frees nothing and leaves the folder. Once an operator job's kept
//! hold has passed its limit, its marker, when it is also the config's gate marker, still holds
//! every new run through the slots while it is younger than the slots' own limit, for a strict and
//! a beside job alike. Past the slots' limit the marker holds no more: a run starts, the marker
//! stays, the list says so, and the audit tells it once per marker file instance. A marker whose
//! age cannot be read lifts at the same limit from the service's first sighting, and its audit
//! line names that clock.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::atomic::AtomicU64;

use super::admission_tests::{Harness, audit_lines, held_ids};
use super::operator_job_tests::{JOB, ORCH, job_holds, root, sh, start as start_job, until};
use super::*;
use crate::heavy_queue::config::{Assignment, RunEnv};
use crate::heavy_queue::lock_slots::{
    GATE_ON, GATE_PAST_LIMIT, GATE_PAST_LIMIT_EVENT, GateClock, LockSlots, Probe,
};
use crate::heavy_queue::operator_job::{
    DEFAULT_MAX_DRAIN_SECS, DEFAULT_MAX_WAIT_SECS, JOB_MARKER_HOLDS, JOB_RUNS, MARKER_STANDS,
    OperatorJob,
};
use crate::heavy_run::{self, HOLDER_FILE, LOCK_DIRS, LockOps};

/// A line another process wrote over a run's lock.
const FOREIGN: &str = "someone-else pid=2 token=00000000000000aa\n";
const PATIENCE: Duration = Duration::from_secs(10);

pub(super) fn plenty(_: &Path) -> io::Result<u64> {
    Ok(u64::MAX)
}

/// The harness's volume and lock root read as one mounted device, every other folder as the boot
/// disk's.
pub(super) fn mounted(path: &Path) -> io::Result<u64> {
    Ok(if path.ends_with("disk") || path.ends_with("locks") {
        2
    } else {
        1
    })
}

/// A service on the production slots, with the lock root it made in the harness's folder.
fn start(holders: &[&str]) -> (Harness, PathBuf) {
    start_with_ops(holders, LockOps::SYSTEM)
}

/// Like [`start`], with the slots taking locks through `ops`.
fn start_with_ops(holders: &[&str], ops: LockOps) -> (Harness, PathBuf) {
    start_with(holders, ops, GateClock::SYSTEM)
}

/// Like [`start`], with the slots taking locks through `ops` and reading the gate marker's age
/// through `clock`.
pub(super) fn start_with(holders: &[&str], ops: LockOps, clock: GateClock) -> (Harness, PathBuf) {
    let mut locks = PathBuf::new();
    let h = Harness::start_with_slots(holders, |root, config| {
        locks = root.join("locks");
        fs::create_dir(&locks).unwrap();
        let slots = LockSlots::new(config, locks.clone())
            .with_probe(Probe {
                free_bytes: plenty,
                device: mounted,
            })
            .with_lock_ops(ops)
            .with_gate_clock(clock);
        Arc::new(slots) as Arc<dyn Slots>
    });
    (h, locks)
}

/// Writes half of the line, then fails, as a full disk mid-write does.
pub(super) fn write_half_then_fail(path: &Path, text: &[u8]) -> io::Result<()> {
    fs::write(path, &text[..text.len() / 2])?;
    Err(io::Error::other("made-up short write"))
}

pub(super) fn refuse_remove_dir(_: &Path) -> io::Result<()> {
    Err(io::Error::other("made-up remove failure"))
}

fn denied(_: &Path) -> io::Result<()> {
    Err(io::Error::from(ErrorKind::PermissionDenied))
}

/// The run's end, which must be a cancel; its reason.
fn cancelled_reason(h: &Harness, holder: &str, id: RunId) -> String {
    match h.wait(holder, id) {
        Reply::End {
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } => reason,
        other => panic!("{id} was not cancelled: {other:?}"),
    }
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

pub(super) fn wait_for_hold(h: &Harness, reason: &str) {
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
    let service = h.service.as_ref().unwrap().shared.lock().store.service_id();
    assert!(
        a_line.starts_with(&format!("ada run={a} svc={service} pid={pid} token=")),
        "{a_line:?}"
    );
    assert!(
        b_line.starts_with(&format!("bo run={b} svc={service} pid=")),
        "{b_line:?}"
    );
    assert_eq!(holder_of(&a_slot), a_line);
    assert_eq!(holder_of(&b_slot), b_line);
    let status = heavy_run::statuses(&dirs, &heavy_run::RealProcTable);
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
            .is_some_and(|why| why == RELEASE_FAILED),
        "{a_meta:?}"
    );
    // The changed line belongs to whoever wrote it, so only the operator's audit line names it.
    assert!(
        !format!("{a_meta:?}").contains(FOREIGN.trim_end()),
        "{a_meta:?}"
    );
    let failed = audit_lines(&h, "release-failed");
    assert!(
        failed.iter().any(|line| line["error"]
            .as_str()
            .is_some_and(|e| e.contains("not the run's line"))),
        "{failed:?}"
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

// Assumes a non-root run: root passes access(2) on a 0o500 folder, so no hold would set.
#[test]
fn a_lock_root_that_cannot_be_written_holds_with_its_reason_not_no_free_slot() {
    use std::os::unix::fs::PermissionsExt;
    let (h, locks) = start(&["ada"]);
    fs::set_permissions(&locks, fs::Permissions::from_mode(0o500)).unwrap();
    let a = h.submit("ada", "k1");
    let deadline = Instant::now() + PATIENCE;
    let reason = loop {
        if let Some(reason) = h.list().hold {
            break reason;
        }
        if Instant::now() >= deadline {
            fs::set_permissions(&locks, fs::Permissions::from_mode(0o700)).unwrap();
            panic!("no hold was shown");
        }
        thread::sleep(Duration::from_millis(10));
    };
    let made = fs::read_dir(&locks).unwrap().count();
    fs::set_permissions(&locks, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(reason.contains("lock root cannot be written"), "{reason}");
    assert_ne!(reason, "no free slot");
    assert_eq!(h.audit_events("held", a), 1, "the hold is audited once");
    assert_eq!(made, 0, "nothing was made");
    assert!(h.runner.starts().is_empty());
    assert!(held_ids(&h.list()).is_empty(), "no claim is kept");
    assert_eq!(h.wait_starts(1), vec![a], "a writable root admits again");
    h.runner.finish(a);
    assert_ok(&h, "ada", a);
}

/// A lock root that the access check passes but that refuses every folder: the head waits held
/// with the audited reason, and the scheduler's later rechecks end no queued run.
#[test]
fn a_take_that_made_nothing_holds_its_run_with_the_audited_reason_and_ends_no_run() {
    let (h, locks) = start_with_ops(
        &["ada", "bo"],
        LockOps {
            create_dir: denied,
            ..LockOps::SYSTEM
        },
    );
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k2");
    let deadline = Instant::now() + PATIENCE;
    let reason = loop {
        if let Some(reason) = h.list().hold {
            break reason;
        }
        assert!(Instant::now() < deadline, "no hold was shown");
        thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(reason, TAKE_FAILED);
    let failed = audit_lines(&h, "take-failed");
    assert_eq!(failed.len(), 1, "the cause is audited once: {failed:?}");
    assert!(
        failed[0]["error"]
            .as_str()
            .is_some_and(|e| e.contains("could not be made")),
        "{failed:?}"
    );
    thread::sleep(TICK + TICK / 2);
    assert_eq!(
        h.list().hold.as_deref(),
        Some(reason.as_str()),
        "a recheck holds again"
    );
    assert_eq!(h.audit_events("held", a), 1, "one audit for one reason");
    assert_eq!(
        h.audit_events("take-failed", a),
        1,
        "a recheck audits the same hold's cause no more"
    );
    for id in [a, b] {
        assert_eq!(
            h.audit_events("admission-failed", id),
            0,
            "{id} did not end"
        );
        let m = meta(&h, id);
        assert_eq!(m.state, State::Queued, "{m:?}");
        assert_eq!((m.slot, m.lock_line, m.held), (None, None, None));
    }
    assert!(held_ids(&h.list()).is_empty(), "no claim is kept");
    assert!(h.runner.starts().is_empty());
    assert_eq!(fs::read_dir(&locks).unwrap().count(), 0, "nothing was made");
}

#[test]
fn a_take_that_may_have_left_its_folder_keeps_a_claim_on_that_slot() {
    let (h, locks) = start_with_ops(
        &["ada"],
        LockOps {
            write: write_half_then_fail,
            remove_dir: refuse_remove_dir,
            ..LockOps::SYSTEM
        },
    );
    let slot = locks.join(LOCK_DIRS[0]);
    let a = h.submit("ada", "k1");
    let reason = cancelled_reason(&h, "ada", a);
    assert_eq!(reason, ADMISSION_FAILED);
    assert_eq!(h.audit_events("admission-failed", a), 1);
    let failed = audit_lines(&h, "admission-failed");
    assert!(
        failed.iter().any(|line| line["id"] == a.to_string()
            && line["error"]
                .as_str()
                .is_some_and(|e| e.contains("made-up remove failure"))),
        "{failed:?}"
    );
    let a_meta = meta(&h, a);
    assert_eq!(
        a_meta.lock_released_at, None,
        "nothing was released: {a_meta:?}"
    );
    assert_eq!(
        a_meta.slot.as_ref(),
        Some(&slot),
        "the claim names its slot"
    );
    assert_eq!(a_meta.lock_line, None, "no line was proved in place");
    assert!(
        a_meta
            .held
            .as_deref()
            .is_some_and(|why| why.contains("may be left in place")),
        "{a_meta:?}"
    );
    assert_eq!(held_ids(&h.list()), vec![a]);
    assert!(h.runner.starts().is_empty());
    assert!(slot.is_dir(), "the folder stays");
    let out = reconcile(&h, a);
    assert!(meta(&h, a).lock_released_at.is_none(), "{out}");
    assert!(slot.is_dir(), "no reconcile frees it without proof: {out}");
}

/// A service on the production slots whose one operator job, strict or `beside`, makes the
/// config's gate marker and exits 0, leaving the marker, with a hold limit of 60 s.
fn gate_marker_job(beside: bool) -> Harness {
    let (mut h, _) = start(&["ada"]);
    let root = root(&h);
    let marker = h.config.gate_marker.clone();
    h.config.run_env = RunEnv::Operator;
    let assignment = Assignment {
        session: format!("{ORCH}-session"),
        card: format!("card-{ORCH}"),
    };
    h.config.operators.insert(ORCH.into(), assignment);
    let job = OperatorJob {
        cwd: root.join("main"),
        argv: sh(&format!("touch '{}'; exit 0", marker.display())),
        env: BTreeMap::new(),
        marker: Some(marker),
        marker_wait_secs: 1,
        max_secs: Some(600),
        max_wait_secs: DEFAULT_MAX_WAIT_SECS,
        max_drain_secs: DEFAULT_MAX_DRAIN_SECS,
        held_limit_secs: 60,
        floor_volume: None,
        floor_gib: None,
        requesters: vec![ORCH.into()],
        beside,
    };
    h.config.operator_jobs.insert(JOB.into(), job);
    h.config = h.config.clone().checked().unwrap();
    h.restart();
    let credential = h.issue(&format!("{ORCH}-session"), ORCH);
    h.creds
        .insert(ORCH.into(), Requester::Credential(credential));
    h
}

#[test]
fn a_gate_marker_still_holds_through_the_real_slots_after_the_operator_limit() {
    for beside in [false, true] {
        let h = gate_marker_job(beside);
        let marker = h.config.gate_marker.clone();
        let (job, _) = start_job(&h, "k1");
        match h.wait(ORCH, job) {
            Reply::End {
                reason: Some(reason),
                ..
            } => assert_eq!(reason, MARKER_STANDS, "beside {beside}"),
            other => panic!("the job's end: {other:?}"),
        }
        let since = meta(&h, job).ended_at.unwrap();
        {
            let shared = &h.service.as_ref().unwrap().shared;
            let mut inner = shared.lock();
            let before = shared.operator_hold_at(&mut inner, since + 59);
            let want = if beside { JOB_MARKER_HOLDS } else { JOB_RUNS };
            assert_eq!(before.map(|hold| hold.reason).as_deref(), Some(want));
            let after = shared.operator_hold_at(&mut inner, since + 60);
            assert!(after.is_none(), "beside {beside}: {after:?}");
        }
        // The slots read the real clock and the marker is seconds old, inside the slots' limit.
        let run = h.submit("ada", "k1");
        wait_for_hold(&h, GATE_ON);
        assert!(h.runner.starts().is_empty(), "beside {beside}");
        assert!(job_holds(&h));
        fs::remove_file(&marker).unwrap();
        assert_eq!(h.wait_starts(1), vec![run]);
        until("the record's release", || !job_holds(&h));
        h.runner.finish(run);
        assert_ok(&h, "ada", run);
    }
}

#[test]
fn a_gate_marker_past_the_slots_limit_lifts_its_hold_and_is_audited_once_per_marker() {
    static NOW: AtomicU64 = AtomicU64::new(0);
    static MODIFIED: AtomicU64 = AtomicU64::new(0);
    fn now() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(NOW.load(Ordering::SeqCst))
    }
    fn modified(_: &Path) -> io::Result<SystemTime> {
        Ok(UNIX_EPOCH + Duration::from_secs(MODIFIED.load(Ordering::SeqCst)))
    }
    let (h, _) = start_with(
        &["ada", "bo", "cy"],
        LockOps::SYSTEM,
        GateClock { now, modified },
    );
    let marker = h.config.gate_marker.clone();
    let limit = h.config.gate_marker_limit_secs();
    let first = 1_000_000;
    MODIFIED.store(first, Ordering::SeqCst);
    NOW.store(first + limit - 1, Ordering::SeqCst);
    fs::write(&marker, "").unwrap();
    let a = h.submit("ada", "k1");
    wait_for_hold(&h, GATE_ON);
    assert!(h.runner.starts().is_empty(), "one second before the limit");
    assert!(audit_lines(&h, GATE_PAST_LIMIT_EVENT).is_empty());

    NOW.store(first + limit, Ordering::SeqCst);
    assert_eq!(h.wait_starts(1), vec![a], "lifted at the limit");
    assert!(marker.exists(), "the marker stays");
    // The scheduler's tick writes the audit line, with no run queued and no list asked for.
    until("the audit line", || {
        audit_lines(&h, GATE_PAST_LIMIT_EVENT).len() == 1
    });
    until("the list's note", || {
        h.list().hold.as_deref() == Some(GATE_PAST_LIMIT)
    });
    let shared = &h.service.as_ref().unwrap().shared;
    let lines = shared.held_lines();
    let named = marker.display().to_string();
    assert!(
        lines
            .iter()
            .any(|line| line.contains(&named) && line.contains("no longer holds admission")),
        "{lines:?}"
    );
    let told = audit_lines(&h, GATE_PAST_LIMIT_EVENT);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["marker"], marker.display().to_string());
    assert_eq!(told[0]["modified"], first);
    assert_eq!(told[0]["age_secs"], limit);
    assert_eq!(told[0]["limit_secs"], limit);

    let fresh = first + limit + 600;
    MODIFIED.store(fresh, Ordering::SeqCst);
    NOW.store(fresh + 1, Ordering::SeqCst);
    let b = h.submit("bo", "k1");
    wait_for_hold(&h, GATE_ON);
    assert_eq!(h.runner.starts(), vec![a], "a fresh marker holds again");
    assert_eq!(
        audit_lines(&h, GATE_PAST_LIMIT_EVENT).len(),
        1,
        "once per marker"
    );
    NOW.store(fresh + limit, Ordering::SeqCst);
    assert_eq!(h.wait_starts(2), vec![a, b]);
    until("the second audit line", || {
        audit_lines(&h, GATE_PAST_LIMIT_EVENT).len() == 2
    });
    let told = audit_lines(&h, GATE_PAST_LIMIT_EVENT);
    let instances: Vec<_> = told.iter().map(|line| line["modified"].clone()).collect();
    assert_eq!(instances, [json!(first), json!(fresh)], "{told:?}");
    assert!(marker.exists(), "the marker stays");

    // Both slots are taken, so a third run waits on them, and the list adds the note.
    let c = h.submit("cy", "k1");
    wait_for_hold(&h, &format!("all 2 slots busy; {GATE_PAST_LIMIT}"));
    assert_eq!(h.runner.starts(), vec![a, b]);
    h.runner.finish(a);
    assert_ok(&h, "ada", a);
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    h.runner.finish(b);
    assert_ok(&h, "bo", b);
    h.runner.finish(c);
    assert_ok(&h, "cy", c);
}

#[test]
fn a_gate_marker_whose_age_cannot_be_read_lifts_at_the_limit_from_first_seen_and_says_so() {
    static NOW: AtomicU64 = AtomicU64::new(0);
    fn now() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(NOW.load(Ordering::SeqCst))
    }
    fn modified(_: &Path) -> io::Result<SystemTime> {
        Err(io::Error::other("made-up stat failure"))
    }
    let first = 1_000_000;
    NOW.store(first, Ordering::SeqCst);
    let (h, _) = start_with(&["ada"], LockOps::SYSTEM, GateClock { now, modified });
    let marker = h.config.gate_marker.clone();
    let limit = h.config.gate_marker_limit_secs();
    fs::write(&marker, "").unwrap();
    // With the queue empty the list reads the slots' hold itself, at the clock's value now.
    let reads_unreadable = || {
        h.list()
            .hold
            .as_deref()
            .is_some_and(|hold| hold.contains("its age cannot be read"))
    };
    until("the unreadable age's hold", reads_unreadable);
    NOW.store(first + limit - 1, Ordering::SeqCst);
    assert!(reads_unreadable(), "one second before the limit");
    assert!(audit_lines(&h, GATE_PAST_LIMIT_EVENT).is_empty());

    NOW.store(first + limit, Ordering::SeqCst);
    let a = h.submit("ada", "k1");
    assert_eq!(
        h.wait_starts(1),
        vec![a],
        "lifted at the limit from first seen"
    );
    until("the audit line", || {
        audit_lines(&h, GATE_PAST_LIMIT_EVENT).len() == 1
    });
    let told = audit_lines(&h, GATE_PAST_LIMIT_EVENT);
    assert_eq!(told[0]["clock"], "first-seen-age-unreadable");
    assert_eq!(told[0]["since"], first);
    assert_eq!(told[0]["modified"], Value::Null);
    assert_eq!(told[0]["age_secs"], limit);
    assert!(marker.exists(), "the marker stays");
    h.runner.finish(a);
    assert_ok(&h, "ada", a);
}
