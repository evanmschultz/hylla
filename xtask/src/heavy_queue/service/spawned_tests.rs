//! A runner's spawn record and a cancelled end, through the admission tests' harness: the child
//! is recorded while the run is spawning, a record after the start is refused, a restart turns a
//! run with a recorded child into lost and frees nothing, and an accepted cancel ends cancelled
//! even on exit 0, with the exit code kept apart and the slot held.

use super::admission_tests::{Harness, audit_lines, held_ids, slot_path};
use super::*;

fn meta(h: &Harness, id: RunId) -> Meta {
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.meta(id).unwrap().unwrap()
}

#[test]
fn the_child_is_recorded_while_the_run_is_spawning() {
    let h = Harness::start(&["ada"]);
    *h.runner.spawn.lock().unwrap() = Some((4321, 4321, 1_800_000_123));
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    assert_eq!(*h.runner.spawn_results.lock().unwrap(), vec![Ok(())]);
    let m = meta(&h, a);
    assert_eq!((m.child_pid, m.pgid), (Some(4321), Some(4321)));
    assert_eq!(m.child_start_time, Some(1_800_000_123));
    assert_eq!(h.audit_events("spawned", a), 1);
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn a_spawn_record_after_the_start_is_refused_and_changes_nothing() {
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    // The start has returned, so the run is running, not spawning.
    let deadline = Instant::now() + Duration::from_secs(10);
    while meta(&h, a).state != State::Running {
        assert!(Instant::now() < deadline, "the run never became running");
        thread::sleep(Duration::from_millis(10));
    }
    let refused = h.runner.spawned_late(a);
    assert!(
        refused.as_ref().is_err_and(|e| e.contains("not spawning")),
        "{refused:?}"
    );
    assert_eq!(meta(&h, a).child_pid, None);
    h.runner.finish(a);
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn a_restart_turns_a_run_with_a_recorded_child_into_lost_and_frees_nothing() {
    let mut h = Harness::start(&["ada"]);
    *h.runner.spawn.lock().unwrap() = Some((4321, 4321, 1_800_000_123));
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = h.slots.state.lock().unwrap().takes[0].1.clone();
    h.restart_after_crash();
    let m = meta(&h, a);
    assert_eq!(m.state, State::Lost);
    assert_eq!(m.child_pid, Some(4321));
    assert_eq!(m.lock_released_at, None, "a lost run frees nothing");
    assert_eq!(h.audit_events("leftover", a), 1);
    // A lost run is listed as lost, with its claim kept, not as held.
    let view = h.list();
    assert_eq!(view.lost.iter().map(|r| r.id).collect::<Vec<_>>(), vec![a]);
    assert!(held_ids(&view).is_empty());
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert_eq!(slots.held[0].as_deref(), Some(line.as_str()));
}

#[test]
fn an_accepted_cancel_ends_cancelled_even_on_exit_0_and_keeps_the_slot() {
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish_cancelled(a, Some(0));
    match h.wait("ada", a) {
        Reply::End {
            state: State::Cancelled,
            code: Some(0),
            ..
        } => {}
        other => panic!("not a cancelled end with its code: {other:?}"),
    }
    let m = meta(&h, a);
    assert_eq!(m.held.as_deref(), Some("cancelled"));
    assert_eq!(m.lock_released_at, None);
    assert!(m.evidence.is_none(), "a cancel affirms nothing");
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert!(slots.held[0].is_some());
    assert_eq!(slots.takes[0].0, 0);
    drop(slots);
    assert_eq!(m.slot, Some(slot_path(0)));
    assert_eq!(
        h.list().held[0].held.as_deref(),
        Some(protocol::CAPACITY_HELD)
    );
}

#[test]
fn a_run_the_output_bound_stopped_ends_cancelled_with_its_reason_and_keeps_the_slot() {
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish_output_stopped(a);
    let stopped = crate::heavy_queue::command_runner::OUTPUT_STOPPED;
    match h.wait("ada", a) {
        Reply::End {
            state: State::Cancelled,
            code: Some(code),
            reason: Some(reason),
            ..
        } => {
            assert_eq!(code, 128 + libc::SIGTERM);
            assert_eq!(reason, stopped);
        }
        other => panic!("not the bound's cancelled end: {other:?}"),
    }
    let m = meta(&h, a);
    assert_eq!(m.state, State::Cancelled);
    assert_eq!(m.reason.as_deref(), Some(stopped));
    assert_eq!(m.held.as_deref(), Some("cancelled"));
    assert_eq!(m.lock_released_at, None);
    assert_eq!(
        super::requester_text::told(State::Cancelled, stopped),
        stopped
    );
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert!(slots.held[0].is_some());
}

#[test]
fn an_output_bound_pass_writes_one_audit_line() {
    let h = Harness::start(&["ada"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.output_passed(a, 5000, 4096, true);
    let lines = audit_lines(&h, "output-bound");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["id"], a.to_string());
    assert_eq!(lines[0]["size"], 5000);
    assert_eq!(lines[0]["bound"], 4096);
    assert_eq!(lines[0]["signalled"], true);
    h.runner.finish(a);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
}

#[test]
fn the_default_runner_refuses_a_cancel() {
    let h = Harness::start(&["ada"]);
    let refused = h.runner.cancel(RunId(1));
    assert!(refused.is_err(), "{refused:?}");
}
