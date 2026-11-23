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
//!
//! The waiting limit, with time passed as unix seconds to the `_at` reads and as ends planted in
//! the records: restart-left runs waiting in every slot are waiting a second before the limit,
//! so a submit queues, and at the limit the queued run ends with the fixed text, the next submit
//! is denied and one episode line names each run as past the limit; once the tick frees a slot
//! the next submit is admitted. Runs that ended with their slots kept for their groups wait
//! within the limit and are lost past it. A run past the limit beside one within it queues a
//! submit, and the hold counts it among the runs only an operator's act frees. A second restart
//! keeps the end the first one wrote, so the limit's clock does not move.

use super::admission_tests::Harness;
use super::admission_tests::OutputProbe;
use super::leftover_tick_tests::{OutputHolder, PGID, PID, START, child_lives};
use super::lost_slots::{AllLost, SLOTS_COME_BACK, SlotsWait};
use super::operator_job_tests::until;
use super::reconcile_tests::{events, meta, reconcile};
use super::*;
use crate::heavy_queue::fixture_runner::{GROUP_LIVE, NO_EOF};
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
    ticking_with_limit(None)
}

/// [`counted_ticking`] with `waiting_limit_secs` set to `limit`, or left at its default.
fn ticking_with_limit(limit: Option<u64>) -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo", "cy"]);
    if let Some(limit) = limit {
        h.config.waiting_limit_secs = limit;
    }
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

/// The waiting limit the tests below set.
const LIMIT: u64 = 600;

/// The slots' wait read at unix second `now`.
fn wait_at(h: &Harness, now: u64) -> Option<SlotsWait> {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.slots_wait_at(&mut inner, now)
}

/// The episode read at unix second `now`.
fn lost_at(h: &Harness, now: u64) -> Option<AllLost> {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.all_slots_lost_at(&mut inner, now)
}

/// Plants run `id`'s record with the end it names moved to unix second `at`.
fn end_at(h: &Harness, id: RunId, at: u64) {
    let mut record = meta(h, id);
    record.ended_at = Some(at);
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.plant_meta(&record).unwrap();
}

/// Runs `a` and `b`, each recorded as past the waiting limit, as the episode line names them.
fn past_limit(a: RunId, b: RunId) -> Value {
    json!([
        { "id": a.to_string(), "lost": "past-waiting-limit" },
        { "id": b.to_string(), "lost": "past-waiting-limit" },
    ])
}

/// Ada's and bo's runs, each with its child recorded and alive, started in the two slots; then
/// the whole service crashed and started again.
fn two_left_building(h: &mut Harness) -> (RunId, RunId) {
    child_lives(h);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(h);
    h.restart_after_crash();
    assert_eq!(meta(h, a).state, State::Lost);
    assert_eq!(meta(h, b).state, State::Lost);
    (a, b)
}

#[test]
fn waiting_claims_in_every_slot_count_lost_at_the_waiting_limit_until_the_tick_frees_one() {
    let mut h = ticking_with_limit(Some(LIMIT));
    let (a, b) = two_left_building(&mut h);
    let ended = meta(&h, a).ended_at.unwrap();
    assert_eq!(
        meta(&h, b).ended_at,
        Some(ended),
        "one restart writes one end"
    );

    let wait = wait_at(&h, ended + LIMIT - 1).expect("every slot waits a second before the limit");
    assert_eq!(wait.waiting, vec![a, b]);
    assert!(
        wait.lost.is_empty() && wait.past_limit.is_empty(),
        "{wait:?}"
    );
    assert_eq!(lost_at(&h, ended + LIMIT - 1), None);
    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued, "queued, not denied");
    let bounded = format!("past {LIMIT}s a waiting run counts as lost");
    hold_naming(
        &h,
        "cy",
        &[
            "waiting for 2 restart-left or group-kept runs to end",
            bounded.as_str(),
        ],
    );
    assert!(episodes(&h).is_empty());

    // Both ends move back by the limit, so the service's own clock is at it or past it.
    let since = unix_now() - LIMIT;
    end_at(&h, a, since);
    end_at(&h, b, since);
    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(ALL_SLOTS_LOST));
        }
        other => panic!("not an end: {other:?}"),
    }
    assert_eq!(denied(&h, "cy", "k2"), ALL_SLOTS_LOST);
    let at_limit = lost_at(&h, since + LIMIT).expect("every slot is lost at the limit");
    assert_eq!(at_limit.past_limit, vec![a, b]);
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["ids"], ids(&[a, b]));
    assert_eq!(lost[0]["runs"], past_limit(a, b));
    assert_eq!(lost[0]["waiting_limit_secs"], LIMIT);
    let held = h.service.as_ref().unwrap().shared.held_lines();
    let named = held.iter().any(|line| {
        line.contains("all 2 slots are lost")
            && line.contains(&format!(
                "runs {a}, {b} waited past the {LIMIT}s waiting limit"
            ))
    });
    assert!(named, "{held:?}");
    assert!(
        meta(&h, a).lock_released_at.is_none(),
        "the limit frees nothing"
    );
    assert!(
        meta(&h, b).lock_released_at.is_none(),
        "the limit frees nothing"
    );
    assert_eq!(h.runner.starts(), vec![a, b], "nothing else started");

    children_gone(&h);
    until("the tick frees the slots", || {
        meta(&h, a).lock_released_at.is_some() && meta(&h, b).lock_released_at.is_some()
    });
    let d = h.submit("cy", "k3");
    assert_eq!(
        h.wait_starts(3),
        vec![a, b, d],
        "the denial lifts by itself once the tick frees a slot"
    );
    assert_eq!(events(&h, "all-slots-lost-ended").len(), 1);
    h.runner.finish(d);
}

#[test]
fn runs_kept_for_their_groups_wait_within_the_waiting_limit_and_are_lost_past_it() {
    let h = ticking_with_limit(Some(LIMIT));
    // Each run's child is gone, and a process is left in its group.
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(&h);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish_held(id, GROUP_LIVE);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
        let recorded = meta(&h, id);
        assert_eq!(recorded.held.as_deref(), Some(GROUP_LIVE), "{recorded:?}");
        assert!(
            recorded.interrupted.is_none(),
            "not restart-left: {recorded:?}"
        );
    }
    let first = meta(&h, a)
        .ended_at
        .unwrap()
        .min(meta(&h, b).ended_at.unwrap());

    let wait = wait_at(&h, first + LIMIT - 1).expect("both wait within the limit");
    assert_eq!(wait.waiting, vec![a, b]);
    assert!(wait.lost.is_empty(), "{wait:?}");
    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued, "queued, not denied");
    hold_naming(
        &h,
        "cy",
        &["waiting for 2 restart-left or group-kept runs to end"],
    );
    assert!(episodes(&h).is_empty());

    let since = unix_now() - LIMIT;
    end_at(&h, a, since);
    end_at(&h, b, since);
    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(ALL_SLOTS_LOST));
        }
        other => panic!("not an end: {other:?}"),
    }
    assert_eq!(denied(&h, "cy", "k2"), ALL_SLOTS_LOST);
    let at_limit = lost_at(&h, since + LIMIT).expect("both are lost at the limit");
    assert_eq!(at_limit.past_limit, vec![a, b]);
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["runs"], past_limit(a, b));
    assert_eq!(h.runner.starts(), vec![a, b], "nothing else started");
}

#[test]
fn a_second_restart_keeps_the_end_the_waiting_limit_counts_from() {
    let mut h = ticking_with_limit(Some(LIMIT));
    let (a, b) = two_left_building(&mut h);
    // The ends move back, so a restart that wrote its own clock would not match them.
    let since = meta(&h, a).ended_at.unwrap() - 30;
    end_at(&h, a, since);
    end_at(&h, b, since);

    h.restart();
    assert_eq!(
        meta(&h, a).ended_at,
        Some(since),
        "a second restart does not move it"
    );
    assert_eq!(
        meta(&h, b).ended_at,
        Some(since),
        "a second restart does not move it"
    );
    let wait = wait_at(&h, since + LIMIT - 1).expect("both still wait within the limit");
    assert_eq!(wait.waiting, vec![a, b]);
    assert!(wait.lost.is_empty(), "{wait:?}");
    assert_eq!(lost_at(&h, since + LIMIT - 1), None);
    let at_limit = lost_at(&h, since + LIMIT).expect("both are lost at the limit");
    assert_eq!(at_limit.ids, vec![a, b]);
    assert_eq!(at_limit.past_limit, vec![a, b]);
    assert!(
        meta(&h, a).lock_released_at.is_none(),
        "the limit frees nothing"
    );
}

#[test]
fn a_run_past_the_waiting_limit_beside_one_within_it_queues_and_counts_among_the_operators() {
    let mut h = ticking_with_limit(Some(LIMIT));
    let (a, b) = two_left_building(&mut h);
    let ended_b = meta(&h, b).ended_at.unwrap();
    end_at(&h, a, unix_now() - LIMIT);

    let wait = wait_at(&h, ended_b + LIMIT - 1).expect("bo's run still waits within the limit");
    assert_eq!(wait.waiting, vec![b]);
    assert_eq!(wait.lost, vec![a]);
    assert_eq!(wait.past_limit, vec![a]);
    assert_eq!(lost_at(&h, ended_b + LIMIT - 1), None);
    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued, "queued, not denied");
    hold_naming(
        &h,
        "cy",
        &[
            "waiting for 1 restart-left or group-kept run to end",
            "1 more is held by a run only an operator's act frees",
        ],
    );
    let held = h.service.as_ref().unwrap().shared.held_lines();
    let overdue = format!(
        "runs {a} waited past the {LIMIT}s waiting limit and count as lost until the scheduler \
         frees them"
    );
    let named = held.iter().any(|line| {
        line.contains(&overdue) && !line.contains(&format!("runs {a} only an operator's act frees"))
    });
    assert!(named, "{held:?}");
    assert!(
        episodes(&h).is_empty(),
        "one slot still waits within the limit"
    );
    assert_eq!(h.runner.starts(), vec![a, b], "nothing else started");
}
