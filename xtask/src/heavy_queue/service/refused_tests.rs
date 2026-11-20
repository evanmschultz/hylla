//! A start whose spawn the runner did not attempt, or could not vouch for. A start the runner
//! affirms attempted no spawn (its dispatch check failed) ends the run failed, records that
//! outcome as proof against the run's exact lock line, distinct from a runner never invoked,
//! releases that slot once and admits the next job into it. An uncertain start keeps today's end:
//! failed, its slot held, no proof, so no reconcile frees it. When its release fails, the claim
//! stays with its proof, across a restart, until a console reconcile frees it, and so does a
//! restart between the proof's record and the release. A release whose record is cut off leaves
//! the claim open; a replacement run may then take the freed slot, and a later restart or
//! reconcile of the first run records it free without touching the replacement's lock. A
//! spawn-not-attempted error after a spawn, recorded or not, or from a start that kept its
//! completion, is treated as uncertain. One whose end cannot be recorded keeps the claim for the
//! next start's recovery. Any end the store cannot record tells its requester, in the wait's end,
//! the list row and the result, that capacity is held, and the next job cannot take that slot,
//! nor a reconcile free it. A reconcile refuses proof that contradicts the run's record: a never
//! invoked runner on a failed run, or spawn not attempted on a run that is not failed, has a
//! start, a child or an exit code, or names another lock line.

use std::io::Cursor;

use super::admission_tests::{Harness, audit_lines, heard_of, held_ids, result_of};
use super::reconcile_tests::console;
use super::*;
use crate::heavy_queue::protocol::CAPACITY_HELD;
use crate::heavy_queue::request::CUT_MARK;
use crate::heavy_queue::store::{FailWrite, WriteStep};

/// A claim of another run in the second slot, so the next job can only take the first one.
const OTHER: &str = "other run=r99 pid=1";
const WHY: &str = "dispatch check cargo-config: a planted config";

fn not_attempted_reason() -> String {
    SPAWN_NOT_ATTEMPTED.to_string()
}

/// The runner's reason reached the run's `start-spawn-not-attempted` audit line, and only it.
fn assert_reason_audited(h: &Harness, id: RunId) {
    let lines = audit_lines(h, "start-spawn-not-attempted");
    assert!(
        lines
            .iter()
            .any(|line| line["id"] == id.to_string() && line["reason"] == WHY),
        "{lines:?}"
    );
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

fn meta(h: &Harness, id: RunId) -> Meta {
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.meta(id).unwrap().unwrap()
}

fn take_line(h: &Harness, n: usize) -> String {
    h.slots.state.lock().unwrap().takes[n].1.clone()
}

fn releases_of(h: &Harness, line: &str) -> usize {
    let slots = h.slots.state.lock().unwrap();
    slots.releases.iter().filter(|r| r.as_str() == line).count()
}

/// The proof recorded for a start whose spawn was not attempted, against `line`, with the
/// runner's own cause for the operator.
fn assert_spawn_not_attempted(meta: &Meta, line: &str) {
    match &meta.evidence {
        Some(SlotEvidence::SpawnNotAttempted { lock_line, why, .. }) => {
            assert_eq!(lock_line, line, "{meta:?}");
            assert_eq!(why, WHY, "{meta:?}");
        }
        other => panic!("no proof that spawn was not attempted: {other:?}"),
    }
}

/// A short wait on a run that should still be queued.
fn assert_still_queued(h: &Harness, holder: &str, id: RunId) {
    match h
        .client()
        .wait(&h.creds[holder], id, Some(1), |_| {})
        .unwrap()
    {
        Reply::Timeout {
            state: State::Queued,
            ..
        } => {}
        other => panic!("{id} did not stay queued behind the held slot: {other:?}"),
    }
}

/// An uncertain end of `a` after a spawn-not-attempted error: failed with `doubt` in its
/// reason, its slot held with no proof, a reconcile refused, and the next job queued behind it.
fn assert_not_attempted_held_uncertain(h: &Harness, a: RunId, doubt: &str) {
    let reason = match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Failed,
            code: None,
            reason: Some(reason),
            held: Some(held),
        } if id == a && held == CAPACITY_HELD => reason,
        other => panic!("the run did not end failed: {other:?}"),
    };
    assert!(reason.starts_with(&format!("{START_FAILED}; ")), "{reason}");
    assert!(reason.contains(doubt), "{reason}");
    let a_line = take_line(h, 0);
    let a_meta = meta(h, a);
    assert_eq!(a_meta.held.as_deref(), Some(reason.as_str()));
    assert!(a_meta.evidence.is_none(), "{a_meta:?}");
    assert!(a_meta.lock_released_at.is_none(), "{a_meta:?}");
    assert_eq!(h.audit_events("start-spawn-not-attempted", a), 1);
    assert_eq!(held_ids(&h.list()), vec![a]);

    let out = reconcile(h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    let b = h.submit("bo", "k1");
    assert_still_queued(h, "bo", b);
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
}

/// Runs `id` of `holder`, already started, to an ok end.
fn finish_ok(h: &Harness, holder: &str, id: RunId) {
    h.runner.finish(id);
    assert!(matches!(
        h.wait(holder, id),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn a_start_whose_spawn_was_not_attempted_frees_its_exact_slot_once_and_admits_the_next_job() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted(WHY.into()));
    let a = h.submit("ada", "k1");
    assert_eq!(
        h.wait("ada", a),
        Reply::End {
            id: a,
            state: State::Failed,
            code: None,
            reason: Some(not_attempted_reason()),
            held: None,
        }
    );
    let a_line = take_line(&h, 0);
    assert!(a_line.starts_with(&format!("ada run={a} ")), "{a_line}");
    let a_meta = meta(&h, a);
    assert_spawn_not_attempted(&a_meta, &a_line);
    assert_eq!(a_meta.lock_line.as_deref(), Some(a_line.as_str()));
    assert!(a_meta.lock_released_at.is_some(), "{a_meta:?}");
    assert!(a_meta.held.is_none(), "{a_meta:?}");
    assert!(a_meta.child_pid.is_none() && a_meta.started_at.is_none());
    assert!(!a_meta.lock_open(), "{a_meta:?}");
    assert_eq!(releases_of(&h, &a_line), 1);
    assert_eq!(h.audit_events("start-spawn-not-attempted", a), 1);
    assert_reason_audited(&h, a);
    assert_eq!(h.audit_events("ended", a), 1);
    assert_eq!(h.audit_events("release-failed", a), 0);
    assert!(held_ids(&h.list()).is_empty());

    // The freed slot is the only free one, so the next job takes it and runs.
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    let b_line = {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 2, "{:?}", slots.takes);
        assert_eq!(slots.takes[1].0, 0, "{:?}", slots.takes);
        slots.takes[1].1.clone()
    };
    assert!(b_line.starts_with(&format!("bo run={b} ")), "{b_line}");
    finish_ok(&h, "bo", b);
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.releases, vec![a_line, b_line]);
    assert_eq!(slots.held[1].as_deref(), Some(OTHER));
}

#[test]
fn an_uncertain_start_ends_failed_and_keeps_its_slot_held_with_no_proof() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    h.runner
        .fail_next_start(StartError::Uncertain("the spawn may have run".into()));
    let a = h.submit("ada", "k1");
    let failed = START_FAILED;
    assert_eq!(
        h.wait("ada", a),
        Reply::End {
            id: a,
            state: State::Failed,
            code: None,
            reason: Some(failed.into()),
            held: Some(CAPACITY_HELD.into()),
        }
    );
    let a_line = take_line(&h, 0);
    let a_meta = meta(&h, a);
    assert_eq!(a_meta.held.as_deref(), Some(failed), "{a_meta:?}");
    assert!(a_meta.evidence.is_none(), "{a_meta:?}");
    assert!(a_meta.lock_released_at.is_none(), "{a_meta:?}");
    assert_eq!(h.audit_events("start-spawn-not-attempted", a), 0);
    let started = audit_lines(&h, "start-failed");
    assert!(
        started.iter().any(|line| {
            line["id"] == a.to_string() && line["reason"] == "the spawn may have run"
        }),
        "{started:?}"
    );
    assert_eq!(held_ids(&h.list()), vec![a]);

    let b = h.submit("bo", "k1");
    assert_still_queued(&h, "bo", b);
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert_still_queued(&h, "bo", b);
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
}

#[test]
fn a_spawn_not_attempted_whose_release_fails_keeps_its_claim_with_proof_until_a_reconcile() {
    let mut h = Harness::start(&["ada", "bo"]);
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[1] = Some(OTHER.into());
        slots.fail_release_once = true;
    }
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted(WHY.into()));
    let a = h.submit("ada", "k1");
    assert_eq!(
        h.wait("ada", a),
        Reply::End {
            id: a,
            state: State::Failed,
            code: None,
            reason: Some(not_attempted_reason()),
            held: Some(CAPACITY_HELD.into()),
        }
    );
    let a_line = take_line(&h, 0);
    let a_meta = meta(&h, a);
    assert_spawn_not_attempted(&a_meta, &a_line);
    assert!(a_meta.lock_released_at.is_none(), "{a_meta:?}");
    assert!(
        a_meta
            .held
            .as_deref()
            .is_some_and(|held| held == RELEASE_FAILED),
        "{a_meta:?}"
    );
    assert_eq!(h.audit_events("release-failed", a), 1);
    assert_eq!(held_ids(&h.list()), vec![a]);
    let b = h.submit("bo", "k1");
    assert_still_queued(&h, "bo", b);

    // A restart keeps the claim and its proof; the queued job goes with the old service.
    h.restart();
    assert_eq!(h.audit_events("leftover", a), 1);
    assert_eq!(held_ids(&h.list()), vec![a]);
    assert_spawn_not_attempted(&meta(&h, a), &a_line);
    assert_eq!(releases_of(&h, &a_line), 0);

    let out = reconcile(&h, a);
    assert!(
        out.contains("released its lock and recorded it free"),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    assert!(held_ids(&h.list()).is_empty());

    let b2 = h.submit("bo", "k2");
    assert_eq!(h.wait_starts(2), vec![a, b2]);
    assert_eq!(h.slots.state.lock().unwrap().takes[1].0, 0);
    finish_ok(&h, "bo", b2);
    assert_eq!(releases_of(&h, &a_line), 1, "released once");
}

#[test]
fn spawn_not_attempted_after_a_recorded_spawn_is_an_uncertain_start() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    *h.runner.spawn.lock().unwrap() = Some((7, 7, 1));
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted(WHY.into()));
    let a = h.submit("ada", "k1");
    let reason = match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Failed,
            code: None,
            reason: Some(reason),
            held: Some(held),
        } if id == a && held == CAPACITY_HELD => reason,
        other => panic!("the run did not end failed: {other:?}"),
    };
    assert!(reason.starts_with(&format!("{START_FAILED}; ")), "{reason}");
    assert!(reason.contains("after a child was recorded"), "{reason}");
    assert_eq!(*h.runner.spawn_results.lock().unwrap(), vec![Ok(())]);
    let a_line = take_line(&h, 0);
    let a_meta = meta(&h, a);
    assert_eq!(a_meta.child_pid, Some(7));
    assert_eq!(a_meta.held.as_deref(), Some(reason.as_str()));
    assert!(a_meta.evidence.is_none(), "{a_meta:?}");
    assert!(a_meta.lock_released_at.is_none(), "{a_meta:?}");
    assert_eq!(h.audit_events("start-spawn-not-attempted", a), 1);
    assert_eq!(held_ids(&h.list()), vec![a]);

    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    let b = h.submit("bo", "k1");
    assert_still_queued(&h, "bo", b);
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
}

#[test]
fn spawn_not_attempted_whose_proof_cannot_be_recorded_keeps_the_claim_across_a_restart() {
    let mut h = Harness::start(&["ada"]);
    h.fail_next_write(FailWrite {
        into: State::Failed,
        lock_line: false,
        step: WriteStep::Meta,
    });
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted(WHY.into()));
    let a = h.submit("ada", "k1");
    match h.wait("ada", a) {
        Reply::End {
            id,
            state: State::Failed,
            code: None,
            reason: Some(reason),
            held: Some(held),
        } if id == a && held == CAPACITY_HELD => {
            assert_eq!(reason, format!("{SPAWN_NOT_ATTEMPTED}; {END_UNRECORDED}"));
            assert!(!reason.contains("test write failure"), "{reason}");
        }
        other => panic!("the unrecorded end did not end the wait: {other:?}"),
    }
    let a_line = take_line(&h, 0);
    let a_meta = meta(&h, a);
    assert_eq!(a_meta.state, State::Spawning, "{a_meta:?}");
    assert!(a_meta.evidence.is_none(), "{a_meta:?}");
    assert_eq!(a_meta.lock_line.as_deref(), Some(a_line.as_str()));
    assert!(a_meta.lock_open(), "{a_meta:?}");
    assert_eq!(h.audit_events("end-unrecorded", a), 1);
    let unrecorded = audit_lines(&h, "end-unrecorded");
    assert!(
        unrecorded.iter().any(|line| line["error"]
            .as_str()
            .is_some_and(|e| e.contains("test write failure"))),
        "{unrecorded:?}"
    );
    assert_eq!(held_ids(&h.list()), vec![a]);

    // Recovery finds the run still spawning and ends it lost, its claim kept.
    h.restart();
    assert_eq!(h.audit_events("leftover", a), 1, "one claim accounted for");
    let view = h.list();
    let lost: Vec<RunId> = view.lost.iter().map(|r| r.id).collect();
    assert_eq!(lost, vec![a], "{view:?}");
    let a_meta = meta(&h, a);
    assert_eq!(a_meta.state, State::Lost, "{a_meta:?}");
    assert!(a_meta.lock_open(), "{a_meta:?}");
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
}

#[test]
fn an_end_that_cannot_be_recorded_tells_its_requester_capacity_is_held_and_keeps_the_slot() {
    let h = Harness::start(&["ada", "bo"]);
    // One free slot only, so a kept claim leaves the next job none.
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let a_line = take_line(&h, 0);
    h.fail_next_write(FailWrite {
        into: State::Ok,
        lock_line: false,
        step: WriteStep::Meta,
    });
    h.runner.finish(a);
    assert_eq!(
        h.wait("ada", a),
        Reply::End {
            id: a,
            state: State::Ok,
            code: Some(0),
            reason: Some(END_UNRECORDED.into()),
            held: Some(CAPACITY_HELD.into()),
        }
    );
    assert!(!END_UNRECORDED.contains('/'), "{END_UNRECORDED}");
    assert!(
        END_UNRECORDED.contains("held until an operator check"),
        "{END_UNRECORDED}"
    );
    let a_meta = meta(&h, a);
    assert!(!a_meta.state.is_finished(), "{a_meta:?}");
    assert!(a_meta.lock_open(), "{a_meta:?}");
    assert_eq!(h.audit_events("end-unrecorded", a), 1);

    // The list row and the result carry the same end and the held text, and no lock line.
    let view = h.list_as("ada");
    assert_eq!(held_ids(&view), vec![a], "{view:?}");
    assert!(view.running.is_empty(), "{view:?}");
    let row = &view.held[0];
    assert_eq!(row.state, State::Ok, "{view:?}");
    assert_eq!(row.code, Some(0), "{view:?}");
    assert_eq!(row.reason.as_deref(), Some(END_UNRECORDED), "{view:?}");
    assert_eq!(row.held.as_deref(), Some(CAPACITY_HELD), "{view:?}");
    let result = result_of(&h, "ada", a);
    match &result {
        // The two reads may fall in different seconds, so the age is left out.
        Reply::RunResult { run } => assert_eq!(
            RunRow {
                age_secs: row.age_secs,
                ..(**run).clone()
            },
            *row,
            "{result:?}"
        ),
        other => panic!("no result for the unrecorded end: {other:?}"),
    }
    for heard in [
        serde_json::to_string(&view).unwrap(),
        serde_json::to_string(&result).unwrap(),
    ] {
        assert!(!heard.contains(&a_line), "{heard}");
    }

    // The kept claim holds the only free slot: the next job stays queued with a hold, and a
    // reconcile refuses an end that was never recorded.
    let b = h.submit("bo", "k1");
    assert_still_queued(&h, "bo", b);
    let view = h.list_as("bo");
    let queued: Vec<RunId> = view.queued.iter().map(|r| r.id).collect();
    assert_eq!(queued, vec![b], "{view:?}");
    assert!(view.hold.is_some(), "{view:?}");
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert_still_queued(&h, "bo", b);
    assert_eq!(h.runner.starts(), vec![a]);
    assert!(meta(&h, a).lock_open());
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
}

#[test]
fn spawn_not_attempted_after_a_spawn_whose_record_failed_is_an_uncertain_start() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    *h.runner.spawn.lock().unwrap() = Some((7, 7, 1));
    *h.runner.fail_spawn_write.lock().unwrap() = true;
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted(WHY.into()));
    let a = h.submit("ada", "k1");
    assert_not_attempted_held_uncertain(&h, a, "after it reported a spawn");
    let results = h.runner.spawn_results.lock().unwrap().clone();
    assert!(
        matches!(results.as_slice(), [Err(e)] if e.contains("test write failure")),
        "{results:?}"
    );
    assert!(meta(&h, a).child_pid.is_none(), "no child was recorded");
}

#[test]
fn spawn_not_attempted_keeping_its_completion_is_uncertain_and_a_late_end_frees_nothing() {
    let h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    h.runner
        .fail_next_start_keeping(StartError::SpawnNotAttempted(WHY.into()));
    let a = h.submit("ada", "k1");
    assert_not_attempted_held_uncertain(&h, a, "kept its completion");

    // The kept completion's later report finds the run ended and changes nothing.
    assert!(h.runner.is_live(a));
    h.runner.finish(a);
    let a_meta = meta(&h, a);
    assert_eq!(a_meta.state, State::Failed, "{a_meta:?}");
    assert!(a_meta.evidence.is_none(), "{a_meta:?}");
    assert!(a_meta.lock_open(), "{a_meta:?}");
    assert_eq!(h.audit_events("ended", a), 1);
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
}

#[test]
fn a_restart_between_a_spawn_not_attempted_proof_and_its_release_keeps_the_claim() {
    let mut h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    // Meta holds the end and its proof; the scheduler thread then dies before any release, as a
    // crash there would leave it.
    h.panic_next_write(FailWrite {
        into: State::Failed,
        lock_line: false,
        step: WriteStep::KeyRecord,
    });
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted(WHY.into()));
    let a = h.submit("ada", "k1");
    let deadline = Instant::now() + Duration::from_secs(10);
    while h.list().scheduler.is_none() {
        assert!(Instant::now() < deadline, "the scheduler never stopped");
        thread::sleep(Duration::from_millis(10));
    }
    let a_line = take_line(&h, 0);
    assert_eq!(h.audit_events("start-spawn-not-attempted", a), 1);
    assert_eq!(h.audit_events("ended", a), 0);
    assert_eq!(releases_of(&h, &a_line), 0);

    h.restart();
    assert_eq!(h.audit_events("leftover", a), 1, "one claim accounted for");
    assert_eq!(held_ids(&h.list()), vec![a]);
    let a_meta = meta(&h, a);
    assert_eq!(a_meta.state, State::Failed, "{a_meta:?}");
    assert_eq!(
        a_meta.reason.as_deref(),
        Some(not_attempted_reason().as_str())
    );
    assert_spawn_not_attempted(&a_meta, &a_line);
    assert!(a_meta.held.is_none(), "{a_meta:?}");
    assert!(a_meta.lock_released_at.is_none(), "{a_meta:?}");
    assert!(a_meta.lock_open(), "{a_meta:?}");
    assert_eq!(releases_of(&h, &a_line), 0);
    assert_eq!(
        h.slots.state.lock().unwrap().held[0].as_deref(),
        Some(a_line.as_str())
    );
    let b = h.submit("bo", "k1");
    assert_still_queued(&h, "bo", b);

    let out = reconcile(&h, a);
    assert!(
        out.contains("released its lock and recorded it free"),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(h.wait_starts(2), vec![a, b]);
    assert_eq!(h.slots.state.lock().unwrap().takes[1].0, 0);
    finish_ok(&h, "bo", b);
    assert_eq!(releases_of(&h, &a_line), 1, "released once");
}

#[test]
fn an_interrupted_release_of_a_spawn_not_attempted_run_never_frees_the_replacement_lock() {
    let mut h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    // The lock is freed but its record fails, as a crash between the two would leave it.
    h.fail_next_mark_released();
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted(WHY.into()));
    let a = h.submit("ada", "k1");
    assert_eq!(
        h.wait("ada", a),
        Reply::End {
            id: a,
            state: State::Failed,
            code: None,
            reason: Some(not_attempted_reason()),
            held: None,
        }
    );
    let a_line = take_line(&h, 0);
    let a_meta = meta(&h, a);
    assert_spawn_not_attempted(&a_meta, &a_line);
    assert!(a_meta.lock_released_at.is_none(), "{a_meta:?}");
    assert!(a_meta.lock_open(), "{a_meta:?}");
    assert_eq!(releases_of(&h, &a_line), 1);
    assert!(h.slots.state.lock().unwrap().held[0].is_none());
    assert_eq!(
        held_ids(&h.list()),
        vec![a],
        "the claim stays until its release is recorded"
    );

    // Recovery keeps the open claim and releases nothing.
    h.restart();
    assert_eq!(h.audit_events("leftover", a), 1, "one claim accounted for");
    assert_eq!(held_ids(&h.list()), vec![a]);
    assert_spawn_not_attempted(&meta(&h, a), &a_line);
    assert_eq!(releases_of(&h, &a_line), 1);

    // The freed slot is the only free one, so the next run takes it with its own lock line.
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    let b_line = {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.takes.len(), 2, "{:?}", slots.takes);
        assert_eq!(slots.takes[1].0, 0, "{:?}", slots.takes);
        slots.takes[1].1.clone()
    };
    assert!(b_line.starts_with(&format!("bo run={b} ")), "{b_line}");
    assert_ne!(b_line, a_line);

    // The first run's reconcile finds its line gone and records it free; the replacement's lock
    // is untouched, and a second reconcile changes nothing.
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free"
        )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    let again = reconcile(&h, a);
    assert!(again.contains("already recorded free"), "{again}");
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(
            slots.held[0].as_deref(),
            Some(b_line.as_str()),
            "the replacement lock is untouched"
        );
        assert_eq!(slots.held[1].as_deref(), Some(OTHER));
        assert_eq!(slots.releases, vec![a_line.clone()], "released once");
    }
    assert!(held_ids(&h.list()).is_empty());

    finish_ok(&h, "bo", b);
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.releases, vec![a_line, b_line]);
    assert_eq!(
        h.runner.starts(),
        vec![a, b],
        "the replacement started once"
    );
}

#[test]
fn a_reconcile_refuses_proof_that_contradicts_the_run_record() {
    let h = Harness::start(&["ada"]);
    h.slots.state.lock().unwrap().fail_release_once = true;
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted(WHY.into()));
    let a = h.submit("ada", "k1");
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Failed,
            ..
        }
    ));
    let a_line = take_line(&h, 0);
    let recorded = meta(&h, a);
    assert_spawn_not_attempted(&recorded, &a_line);
    assert!(recorded.lock_open(), "{recorded:?}");

    let mut cases: Vec<(&str, Meta)> = Vec::new();
    let mut m = recorded.clone();
    m.evidence = Some(SlotEvidence::RunnerNotInvoked {
        lock_line: a_line.clone(),
        at: 1,
        why: WHY.into(),
    });
    cases.push(("never invoked on a failed run", m));
    let mut m = recorded.clone();
    m.state = State::Cancelled;
    cases.push(("spawn not attempted on a cancelled run", m));
    let mut m = recorded.clone();
    m.child_pid = Some(7);
    cases.push(("spawn not attempted with a child", m));
    let mut m = recorded.clone();
    m.started_at = Some(1);
    cases.push(("spawn not attempted with a start", m));
    let mut m = recorded.clone();
    m.code = Some(1);
    cases.push(("spawn not attempted with an exit code", m));
    let mut m = recorded.clone();
    m.evidence = Some(SlotEvidence::SpawnNotAttempted {
        lock_line: OTHER.into(),
        at: 1,
        why: WHY.into(),
    });
    cases.push(("spawn not attempted against another lock line", m));

    let plant = |m: &Meta| {
        let service = h.service.as_ref().unwrap();
        service.shared.lock().store.plant_meta(m).unwrap();
    };
    for (case, planted) in &cases {
        plant(planted);
        let out = reconcile(&h, a);
        assert!(
            out.contains(&format!(
                "{a}: refused, nothing changed: contradictory evidence"
            )),
            "{case}: {out}"
        );
        assert_eq!(&meta(&h, a), planted, "{case}");
    }
    {
        let slots = h.slots.state.lock().unwrap();
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
        assert_eq!(slots.held[0].as_deref(), Some(a_line.as_str()));
    }

    // The record as the service wrote it is accepted, so each refusal above came from its change.
    plant(&recorded);
    let out = reconcile(&h, a);
    assert!(
        out.contains("released its lock and recorded it free"),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![a_line]);
}

/// What the operator's console lists as held.
#[test]
fn the_runners_cause_is_kept_cut_in_the_proof_for_the_operator_and_told_to_no_requester() {
    let h = Harness::start(&["ada", "bo"]);
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[1] = Some(OTHER.into());
        slots.fail_release_once = true;
    }
    let cause = format!("{WHY} {}", "x".repeat(AUDIT_DETAIL_MAX));
    h.runner
        .fail_next_start(StartError::SpawnNotAttempted(cause));
    let a = h.submit("ada", "k1");
    for shown in heard_of(&h, "ada", a) {
        assert!(!shown.contains(WHY), "{shown}");
    }
    let a_line = take_line(&h, 0);
    match meta(&h, a).evidence {
        Some(SlotEvidence::SpawnNotAttempted { lock_line, why, .. }) => {
            assert_eq!(lock_line, a_line);
            assert!(why.starts_with(WHY), "{why}");
            assert!(why.ends_with(CUT_MARK), "{why}");
            assert!(why.len() <= AUDIT_DETAIL_MAX, "{}", why.len());
        }
        other => panic!("no proof that spawn was not attempted: {other:?}"),
    }
    let held = console(&h, "held\n");
    assert!(
        held.contains(&format!("spawn not attempted ({WHY}")),
        "{held}"
    );
}
