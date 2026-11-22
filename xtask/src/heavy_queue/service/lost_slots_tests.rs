//! Every slot lost, over the admission tests' harness with its two slots counted and the tick
//! off, so no claim frees by itself: two lost claims refuse a third holder's submit with the fixed
//! text, and the list and `held` say so; a run queued before the second claim was lost ends with
//! the same text and starts nothing; an episode is audited once, however often it is read, and
//! ends when a reconcile frees one claim, after which the next submit is admitted and a later
//! episode is audited again; claims a restart left that hold every slot refuse too, told at the
//! scheduler's start; an admission whose failed end goes unrecorded can be the claim that ends
//! the queue's wait; and one lost claim of two, one lost claim beside a live run, or a record
//! whose lock the slots read as free, refuses nothing.
//!
//! With the tick on: runs a restart left building in every slot are waiting, not lost, so a
//! submit queues, the hold names the wait, and the queued run starts once the tick frees them; a
//! waiting run beside a lost one queues too, and the hold names both; a waiting run whose group
//! number went to a new process counts lost at the next read, so the queued run ends with the
//! fixed text; restart-left runs whose children and groups are gone while a process outside each
//! group holds its output count lost and deny; and restart-left runs with no spawn recorded in
//! every slot still deny.

use super::admission_tests::Harness;
use super::admission_tests::OutputProbe;
use super::leftover_tick_tests::{OutputHolder, PGID, PID, START, child_lives};
use super::lost_slots::SLOTS_COME_BACK;
use super::operator_job_tests::until;
use super::reconcile_tests::{events, meta, reconcile};
use super::*;
use crate::heavy_queue::fixture_runner::NO_EOF;
use crate::heavy_queue::store::{FailWrite, WriteStep};

/// The harness with its two slots counted.
fn counted() -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo", "cy"]);
    h.slots.state.lock().unwrap().counted = true;
    h.serve();
    h
}

/// Ada's and bo's runs, each started in one of the two slots.
fn two_running(h: &Harness) -> (RunId, RunId) {
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    (a, b)
}

pub(super) fn denied(h: &Harness, holder: &str, key: &str) -> String {
    match h.client().call(&h.submit_op(holder, key)).unwrap() {
        Reply::Denied { reason } => reason,
        other => panic!("{holder} {key}: not denied: {other:?}"),
    }
}

fn episodes(h: &Harness) -> Vec<Value> {
    events(h, "all-slots-lost")
}

fn ids(runs: &[RunId]) -> Value {
    json!(runs.iter().map(RunId::to_string).collect::<Vec<_>>())
}

#[test]
fn two_lost_claims_of_two_slots_deny_a_third_holders_submit_with_the_fixed_text() {
    let h = counted();
    let (a, b) = two_running(&h);
    h.runner.finish_held(a, NO_EOF);
    h.runner.finish_held(b, NO_EOF);

    assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
    assert_eq!(h.list_as("cy").hold.as_deref(), Some(ALL_SLOTS_LOST));
    let held = h.service.as_ref().unwrap().shared.held_lines();
    let named = held.iter().any(|line| {
        line.contains("all 2 slots are lost")
            && line.contains(&a.to_string())
            && line.contains(&b.to_string())
    });
    assert!(named, "{held:?}");
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["ids"], ids(&[a, b]));
    assert_eq!(lost[0]["slots"], 2);
    assert_eq!(h.runner.starts(), vec![a, b], "nothing else started");
}

#[test]
fn a_run_queued_before_the_second_slot_was_lost_ends_with_the_fixed_reason() {
    let h = counted();
    let (a, b) = two_running(&h);
    let c = h.submit("cy", "k1");
    h.runner.finish_held(a, NO_EOF);
    assert_eq!(
        meta(&h, c).state,
        State::Queued,
        "a live run still holds a slot"
    );

    h.runner.finish_held(b, NO_EOF);
    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(ALL_SLOTS_LOST));
        }
        other => panic!("not an end: {other:?}"),
    }
    let refused: Vec<Value> = events(&h, "dispatch-refused")
        .into_iter()
        .filter(|line| line["id"] == c.to_string())
        .collect();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["reason"], ALL_SLOTS_LOST);
    assert_eq!(
        h.runner.starts(),
        vec![a, b],
        "the queued run started nothing"
    );
}

#[test]
fn an_episode_is_audited_once_and_a_reconcile_ends_it_so_a_later_one_is_audited_again() {
    let h = counted();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    // Ada's run ends with its work affirmed gone but its release failed, so a reconcile frees it.
    h.slots.state.lock().unwrap().fail_release_once = true;
    h.runner.finish(a);
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.runner.finish_held(b, NO_EOF);

    for key in ["k1", "k2", "k3"] {
        assert_eq!(denied(&h, "cy", key), ALL_SLOTS_LOST);
    }
    assert_eq!(h.list().hold.as_deref(), Some(ALL_SLOTS_LOST));
    assert_eq!(episodes(&h).len(), 1, "one line per episode, not per read");

    reconcile(&h, a);
    assert!(
        meta(&h, a).lock_released_at.is_some(),
        "the reconcile freed ada's claim"
    );
    let ended = events(&h, "all-slots-lost-ended");
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["lost_now"], ids(&[b]));
    assert_ne!(h.list().hold.as_deref(), Some(ALL_SLOTS_LOST));
    let c = h.submit("cy", "k4");
    assert_eq!(
        h.wait_starts(3),
        vec![a, b, c],
        "the freed slot admits the next run"
    );

    h.runner.finish_held(c, NO_EOF);
    assert_eq!(denied(&h, "ada", "k2"), ALL_SLOTS_LOST);
    let lost = episodes(&h);
    assert_eq!(lost.len(), 2, "a second episode, a second line: {lost:?}");
    assert_eq!(lost[1]["ids"], ids(&[b, c]));
}

#[test]
fn claims_a_restart_left_in_every_slot_deny_and_are_audited_once() {
    let mut h = counted();
    let (a, b) = two_running(&h);
    h.restart_after_crash();
    assert_eq!(meta(&h, a).state, State::Lost);
    assert_eq!(meta(&h, b).state, State::Lost);
    // The scheduler's start tells the episode before any submit reads it.
    until("the start's episode line", || episodes(&h).len() == 1);

    assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
    assert_eq!(denied(&h, "cy", "k2"), ALL_SLOTS_LOST);
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["ids"], ids(&[a, b]));
}

#[test]
fn an_unrecorded_failed_admission_that_loses_the_last_slot_ends_the_queued_run() {
    let h = counted();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish_held(a, NO_EOF);
    // Bo's and cy's runs queue together, so cy's submit reads no episode.
    h.slots.state.lock().unwrap().hold = Some("all 2 slots busy".into());
    // Bo's admission fails after its slot was taken, and its end cannot be recorded.
    h.fail_next_write(FailWrite {
        into: State::Spawning,
        lock_line: false,
        step: WriteStep::Meta,
    });
    h.fail_next_write(FailWrite {
        into: State::Cancelled,
        lock_line: true,
        step: WriteStep::Meta,
    });
    let b = h.submit("bo", "k1");
    let c = h.submit("cy", "k1");
    h.slots.state.lock().unwrap().hold = None;

    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(ALL_SLOTS_LOST));
        }
        other => panic!("not an end: {other:?}"),
    }
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["ids"], ids(&[a, b]));
    assert_eq!(h.runner.starts(), vec![a], "neither queued run started");
}

#[test]
fn a_record_whose_lock_is_free_is_not_counted_lost() {
    let h = counted();
    let (a, b) = two_running(&h);
    h.runner.finish_held(a, NO_EOF);
    // Bo's lock is released, but its record still says open.
    h.fail_next_mark_released();
    h.runner.finish(b);
    assert!(matches!(h.wait("bo", b), Reply::End { .. }));
    assert!(meta(&h, b).lock_open(), "the record keeps the claim");

    let c = h.submit("cy", "k1");
    assert_eq!(
        h.wait_starts(3),
        vec![a, b, c],
        "the free slot admits the next run"
    );
    assert!(episodes(&h).is_empty());
}

#[test]
fn one_lost_claim_of_two_slots_denies_nothing() {
    let h = counted();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish_held(a, NO_EOF);

    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    assert!(episodes(&h).is_empty());
}

#[test]
fn a_live_run_beside_one_lost_claim_denies_nothing() {
    let h = counted();
    let (a, b) = two_running(&h);
    h.runner.finish_held(b, NO_EOF);

    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued);
    assert_ne!(h.list().hold.as_deref(), Some(ALL_SLOTS_LOST));
    h.runner.finish(a);
    assert_eq!(
        h.wait_starts(3),
        vec![a, b, c],
        "the live run's end admits it"
    );
    assert!(episodes(&h).is_empty());
}

/// The harness with its two slots counted, lock lines in the holder form a take writes, and the
/// scheduler's own free on.
fn counted_ticking() -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo", "cy"]);
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.counted = true;
        slots.whole_lines = true;
    }
    h.leftover_tick = true;
    h.serve();
    h
}

/// The process table shows every recorded child and its group gone.
fn children_gone(h: &Harness) {
    let mut procs = h.processes.state.lock().unwrap();
    procs.groups.clear();
    procs.starts.clear();
}

/// The hold `holder`'s list shows, once it contains every one of `parts`.
fn hold_naming(h: &Harness, holder: &str, parts: &[&str]) -> String {
    let named = |hold: &str| parts.iter().all(|part| hold.contains(part));
    until("the hold names the wait", || {
        h.list_as(holder).hold.as_deref().is_some_and(named)
    });
    h.list_as(holder).hold.unwrap_or_default()
}

/// Ada's run with its child recorded and alive, and bo's with no spawn recorded, each started in
/// one of the two slots; then the whole service crashed and started again.
fn one_waiting_one_lost(h: &mut Harness) -> (RunId, RunId) {
    child_lives(h);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    *h.runner.spawn.lock().unwrap() = None;
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.restart_after_crash();
    assert!(meta(h, a).child_pid.is_some());
    assert!(meta(h, b).child_pid.is_none());
    (a, b)
}

#[test]
fn runs_a_restart_left_building_in_every_slot_queue_a_submit_until_the_tick_frees_them() {
    let mut h = counted_ticking();
    child_lives(&h);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(&h);
    h.restart_after_crash();
    assert_eq!(meta(&h, a).state, State::Lost);
    assert_eq!(meta(&h, b).state, State::Lost);

    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued, "queued, not denied");
    let hold = hold_naming(
        &h,
        "cy",
        &[
            "waiting for 2 restart-left or group-kept runs to end",
            SLOTS_COME_BACK,
        ],
    );
    assert!(!hold.contains("operator"), "none is lost: {hold}");
    let held = h.service.as_ref().unwrap().shared.held_lines();
    let named = held.iter().any(|line| {
        line.contains("every slot is claimed by an ended run")
            && line.contains(&a.to_string())
            && line.contains(&b.to_string())
    });
    assert!(named, "{held:?}");
    assert!(
        held.iter().all(|line| !line.contains("slots are lost")),
        "{held:?}"
    );
    assert!(episodes(&h).is_empty(), "no slot is lost");

    children_gone(&h);
    assert_eq!(
        h.wait_starts(3),
        vec![a, b, c],
        "the tick frees the slots and the queued run starts"
    );
    assert!(meta(&h, a).lock_released_at.is_some());
    assert!(meta(&h, b).lock_released_at.is_some());
    assert!(episodes(&h).is_empty());
    h.runner.finish(c);
}

#[test]
fn a_restart_left_run_still_building_beside_a_lost_one_queues_and_the_hold_names_both() {
    let mut h = counted_ticking();
    let (a, b) = one_waiting_one_lost(&mut h);

    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued, "queued, not denied");
    hold_naming(
        &h,
        "cy",
        &[
            "waiting for 1 restart-left or group-kept run to end",
            SLOTS_COME_BACK,
            "1 more is held by a run only an operator's act frees",
        ],
    );
    let held = h.service.as_ref().unwrap().shared.held_lines();
    let named = held.iter().any(|line| {
        line.contains(&format!("runs {a} wait for their processes to end"))
            && line.contains(&format!("runs {b} only an operator's act frees"))
    });
    assert!(named, "{held:?}");
    assert!(episodes(&h).is_empty());

    children_gone(&h);
    assert_eq!(h.wait_starts(3), vec![a, b, c], "ada's slot admits it");
    assert!(meta(&h, a).lock_released_at.is_some());
    assert!(
        meta(&h, b).lock_released_at.is_none(),
        "only an operator's act frees bo's claim"
    );
    assert!(episodes(&h).is_empty());
    h.runner.finish(c);
}

#[test]
fn a_waiting_run_whose_group_number_went_to_a_new_process_counts_lost_and_ends_the_queue() {
    let mut h = counted_ticking();
    let (a, b) = one_waiting_one_lost(&mut h);
    let c = h.submit("cy", "k1");
    hold_naming(
        &h,
        "cy",
        &["waiting for 1 restart-left or group-kept run to end"],
    );

    // Ada's child is gone and its pid now leads a new process's group, which lists members.
    h.processes
        .state
        .lock()
        .unwrap()
        .starts
        .insert(PID, START + 1);
    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(ALL_SLOTS_LOST));
        }
        other => panic!("not an end: {other:?}"),
    }
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["ids"], ids(&[a, b]));
    assert_eq!(denied(&h, "cy", "k2"), ALL_SLOTS_LOST);
    assert_eq!(
        h.runner.starts(),
        vec![a, b],
        "the queued run started nothing"
    );
}

#[test]
fn with_the_tick_on_restart_left_runs_with_no_spawn_recorded_in_every_slot_still_deny() {
    let mut h = counted_ticking();
    let (a, b) = two_running(&h);
    h.restart_after_crash();
    until("the start's episode line", || episodes(&h).len() == 1);

    assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
    assert_eq!(h.list_as("cy").hold.as_deref(), Some(ALL_SLOTS_LOST));
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["ids"], ids(&[a, b]));
}

#[test]
fn restart_left_runs_whose_output_an_outside_process_holds_in_every_slot_deny() {
    let mut h = counted_ticking();
    child_lives(&h);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(&h);
    h.restart_after_crash();
    hold_naming(
        &h,
        "cy",
        &["waiting for 2 restart-left or group-kept runs to end"],
    );
    assert!(episodes(&h).is_empty(), "both still build");

    // Both children and their groups end; a process outside each group holds its output.
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    let output = |id| {
        h.service
            .as_ref()
            .unwrap()
            .shared
            .lock()
            .store
            .output_path(id)
    };
    let _holders = [
        OutputHolder::start(&output(a)),
        OutputHolder::start(&output(b)),
    ];
    children_gone(&h);

    assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
    assert_eq!(h.list_as("cy").hold.as_deref(), Some(ALL_SLOTS_LOST));
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["ids"], ids(&[a, b]));
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(meta(&h, b).lock_released_at.is_none());
    assert_eq!(h.runner.starts(), vec![a, b], "nothing else started");
}
