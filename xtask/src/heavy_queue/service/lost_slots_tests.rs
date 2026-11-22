//! Every slot lost, over the admission tests' harness with its two slots counted and the tick
//! off, so no claim frees by itself: two lost claims refuse a third holder's submit with the fixed
//! text, and the list and `held` say so; a run queued before the second claim was lost ends with
//! the same text and starts nothing; an episode is audited once, however often it is read, and
//! ends when a reconcile frees one claim, after which the next submit is admitted and a later
//! episode is audited again; claims a restart left that hold every slot refuse too, told at the
//! scheduler's start; an admission whose failed end goes unrecorded can be the claim that ends
//! the queue's wait; and one lost claim of two, one lost claim beside a live run, or a record
//! whose lock the slots read as free, refuses nothing.

use super::admission_tests::Harness;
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
