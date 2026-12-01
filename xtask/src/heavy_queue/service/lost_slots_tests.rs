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
//! With the tick on: runs a restart left building in every slot are waiting, not lost, so a submit
//! queues, the hold names the wait, and the queued run starts once the tick frees them; a waiting
//! run beside a lost one queues too, and the hold names both; a waiting run whose group number went
//! to a new process counts lost at the next read, so the queued run ends with the fixed text;
//! restart-left runs whose children and groups are gone while a process outside each group holds
//! its output are waiting, as are runs kept for no-eof in the same state, so a submit queues and
//! the queued run starts once those processes end and the tick frees them; runs kept for no-eof
//! whose held pipe this service keeps no read end of and that have no hold file are lost outright
//! and deny until the attested reconcile frees one; runs whose hold file a process keeps locked
//! wait within the limit and are lost past it, and the free lifts the refusal; runs whose hold
//! probe fails count lost until a tick reads it and frees them; and restart-left runs with no spawn
//! recorded in every slot still deny.
//!
//! The waiting limit, with time passed as unix seconds to the `_at` reads and as ends planted in
//! the records: restart-left runs waiting in every slot are waiting a second before the limit, so a
//! submit queues, and at the limit the queued run ends with the fixed text, the next submit is
//! denied and one episode line names each run as past the limit; once the tick frees a slot the
//! next submit is admitted. Runs that ended with their slots kept for their groups, or kept for
//! no-eof while a process is left in their groups, wait within the limit and are lost past it. A
//! minute short of the limit on the service's own clock, the queued head stays queued and a submit
//! queues. A run past the limit beside one within it queues a submit, and the hold names it as
//! counted lost until the scheduler frees it, apart from the runs only an operator's act frees. A
//! second restart keeps the end the first one wrote, so the limit's clock does not move. An end
//! planted in the future is lost one limit after the service first counted it, even after a read
//! that found its lock free, and a restart counts that limit again from its own first look.
//!
//! A run whose record does not parse, set aside at a restart: the start names it in one line and
//! audits it once, it counts as a lost claim, so a free slot still admits another holder's run and
//! a second lost claim denies with the fixed text, a resubmit of its key is denied with a plain
//! text, its holder's next key is refused one at a time, and the counter numbers past it. Set-aside
//! runs in every slot that no slot's holder line names deny within the waiting limit from their
//! first sighting and not from the limit on, after which a free slot admits a run; ones that holder
//! lines name deny past the limit, until a line goes; a line of another run or not in the
//! service's whole form names none; and while the slot locks cannot be read whole a set-aside run
//! counts with no limit, so set-aside runs in every slot still deny far past the limit, and from
//! the first search that reads every lock they count by the limit again.
//!
//! A live run whose record stops parsing and that then ends: a clean end frees its slot by its
//! exact line on the runner's word, one audit line says so, another holder's run takes the slot,
//! and the set-aside record, which no lock names, counts only within the waiting limit; a kept end
//! keeps the slot, its audit line says why, and the record counts past the limit while its line
//! stands. With the tick on and the child recorded, a kept end for its group whose record does not
//! parse is kept while its group lives, and the tick frees its slot by its exact line once the
//! group empties, audited as the scheduler's free of a record that does not parse, and another
//! holder's run takes the slot; a kept end only an attest frees is never freed by the tick, the
//! plain reconcile refuses and names the attested one, which refuses while the child lives and
//! then frees it with its intent, evidence and outcome lines. After a restart, with nothing in
//! memory, the attested reconcile refuses while the slot locks cannot be searched, frees the slot
//! a lock names for the set-aside run, and then refuses, since no lock names it.
//! A record that stops parsing while the service runs gets one `record-unreadable` line
//! from the sweep each end makes, however often it sweeps, beside the one the start wrote for a
//! record already set aside.
//!
//! After a restart, the attested reconcile of a set-aside run, or of one with no record, reads the
//! child and group its `spawned` audit line under its lock's holder names: it refuses while the
//! child runs and while the group lists members, and frees the slot once they are gone, its
//! evidence naming the spawn line; with no spawn line read it says so before it asks for the id
//! again, frees on the word alone, answers that no record was written and that none of its
//! processes can be checked, and audits the reason `no-spawn-line`. A spawn line of another
//! holder's run of the same number is never read, nor one of another epoch; one that names no
//! holder is read when its holder has none, refuses while its child runs, and its free audits the
//! reason `unmatched-spawn-line`, and the console says, before it asks for the id again and in its
//! answer, that the checks ran on a line that cannot be tied to the run. It refuses while a line
//! that may be the run's spawn line cannot be read, and frees on the word alone once the person
//! moves the audit file aside; it refuses a lock whose run's spawn line is followed by that run's
//! end with its slot released. It refuses a lock that names the set-aside run under another holder
//! than its owner, and two locks that name it; with its owner unknown it frees the one lock that
//! names it and its evidence says so. A restart that lost the counter and a run's folder starts at
//! the epoch file's mark and raises the counter past no lock, since a line names no service: a lock
//! above every mark is another holder's, and the run's own lock, at a number the mark covers, is
//! this store's claim with no record. With the counter and the two newest runs' folders lost while
//! their locks stand, the counter starts past both, the start names each with the attest advice,
//! both count as lost claims, and once a person removes one lock a new run gets a number past both.
//! Lines that name run numbers this store never gave out, at or above its counter, are another
//! holder's: they keep their slots busy, so a submit queues behind them, they start no episode,
//! `held` names none as this store's claim, and the attested reconcile refuses them and names the
//! lock folder a person removes by hand if that holder is a run service that no longer runs.
//! `held` names each lock another holder took, with an id or above the counter, by its folder,
//! its run and holder, its id when it has one, and the same way out; a lock of this store's own
//! live run gets none of those words. With every slot busy and one of them another holder's, the
//! queued run's hold names the count and points to `held`; with none, it is the slots' own words.
//! Lines that carry
//! another service's id are another holder's the same way, even when their numbers are below this
//! store's counter and have no record, and the start line names none; the attested reconcile says
//! they carry another service's id, at or above the counter too, and names the same way out. The
//! same number with no id reads as this store's claim with no record, and a name with `r01` names
//! no run 1. In memory, the attested reconcile refuses a claim kept for its group while the group
//! lists members. A kept end whose record was removed is not recorded, so a record put back by hand
//! is not trusted and the claim keeps its way out. A start that cannot read every slot lock sweeps
//! no run's folders, and says so once in the audit.
//!
//! One start with a lock of this service's id [`PASS_MAX`] above the counter and one a number
//! further moves the counter past the first, names the second on its start line, and a later take
//! passes over the second's number. A lock of this service's id written after the start never
//! gives its number to a new run, and stays a claim with no record. While the slot locks cannot be
//! searched, the attested reconcile of a run with no recorded line names `free-lock` of the folder
//! the search error names, not the folder its record names, and with no folder named it says that
//! `held` lists them.
//!
//! Claims that cannot be read, through a runs folder made unlistable while outside holders keep
//! both slots busy: within the waiting limit the queued run stays queued, its hold says since when,
//! `held` gives one line with since when and the limit, and the stretch is audited once with its
//! error. At the limit, with no run this service started live and no run it waits for within that
//! limit, the queued run ends with the fixed text and a submit is denied with it; the first good
//! read lifts the denial and the next submit is admitted. While a run this service started is live,
//! a stretch past the limit refuses nothing. Runs that ended with their slots kept for their groups
//! after the stretch began keep it from refusing until their own waiting limit, as the readable
//! claims would count them, and no longer; such a run whose end lies in the future keeps it off one
//! limit from its first sighting. A run leaves the live runs at its end, and a stop-run's intent
//! goes once the sweep removes its run's record.
//!
//! Other holders' locks, with the slots listing their folders and time passed to the `_at` reads
//! and planted as holder files' modified times: such locks in every slot keep the head queued at
//! two head looks a second before the limit, and at the limit the first look starts the episode
//! and the next ends the head with the fixed text, audited once, its locks untouched; the same
//! while a run of this service is live. Another service's line, a line with no id this store never
//! gave out, a folder with no holder file and one whose holder file cannot be read each count lost
//! at the limit, the last two from their first sighting, and `held` names each one's clock. A
//! lost claim and one lock past the limit refuse together, a lock below it refuses nothing, and a
//! free slot refuses nothing and lifts the episode. An own claim whose recorded line carries
//! another id is counted once. A new line starts a new clock, a touched holder file does not move
//! one, and a read that fails keeps it; a time in the future or one that cannot be read counts from
//! the first sighting. A lock heavy-run's rule reads live or ended is never counted, and an
//! unproven one makes the refusal name `held` alone. Both fixed texts deny a submit and end a
//! queued head, shown as stored. On the production slots, another service's dead locks in
//! heavy-run's own folders deny with the text that names `held` alone, `held` names their clocks
//! and the episode, and every byte and time of those folders stays as it was.
//!
//! The console's `free-lock`, on the production slots under an owned lock root: it frees another
//! service's dead lock by its folder, its preview naming the folder, its bytes, its clock, every
//! check's reading and the one host they cover, while a reconcile keyed by the colliding run
//! number reaches only this store's released record, which stays as it was; the three audit lines
//! name the folder, its bytes and every reading. It refuses an unknown name, a folder gone, a live
//! run's folder, a kept claim's folder with its reconcile, a heavy-run lock its rule reads live,
//! and a line whose pid started no later than its file's time or cannot be read, and frees once
//! that pid started later. It frees exactly the three half-made shapes and refuses any other
//! content with a list of it. A folder made again in its place, one whose bytes changed and one
//! gone since the preview are refused, and the free itself, carrying the looked-at folder id,
//! removes nothing from a folder made again. An unconfirmed name changes nothing. Raced against
//! heavy-run's own free of the same folder, exactly one of the two removes it.

use super::admission_tests::{DISK_FLOOR, Harness, HoldProbe, OutputProbe, closed_pipe, slot_path};
use super::console::{FreeLocked, IN_FLIGHT, MAYBE_OWN};
use super::leftover_tick_tests::{OutputHolder, PGID, PID, START, child_lives, tick};
use super::lock_slots_tests::{refuse_remove_dir, start_with, write_half_then_fail};
use super::lost_slots::{
    AllLost, CLAIMS_UNREAD, Found, OTHERS_PAST_LIMIT, OTHERS_PAST_LIMIT_HELD, SLOTS_COME_BACK,
    SetAsideEvidence, SlotsWait, line_run, names_run, run_of_line, set_aside_counts,
};
use super::operator_job_tests::{
    ORCH, accepted, active, exits_3, harness as job_harness, job_waits, until,
};
use super::reconcile_tests::{self, OTHER, console, events, meta, outcomes, reconcile};
use super::restart_reconcile_tests::{AT_LOCK_LINE, cut_off_admitting};
use super::*;
use crate::heavy_queue::command_runner::HOLD_ID_ABSENT;
use crate::heavy_queue::fixture_runner::{GROUP_LIVE, NO_EOF, WATCH_UNCERTAIN};
use crate::heavy_queue::lock_slots::{GateClock, all_busy};
use crate::heavy_queue::store::{FailWrite, Mine, PASS_MAX, ServiceId, WriteStep};
use crate::heavy_run::{HOLDER_FILE, HOLDER_TEMP, LOCK_DIRS, LockOps};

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
    h.slots.state.lock().unwrap().hold = Some(all_busy(2).reason);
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
            "waiting for 2 restart-left or kept runs to end",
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
            "waiting for 1 restart-left or kept run to end",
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
    hold_naming(&h, "cy", &["waiting for 1 restart-left or kept run to end"]);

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
fn restart_left_runs_whose_output_an_outside_process_holds_in_every_slot_queue_until_it_ends() {
    let mut h = counted_ticking();
    child_lives(&h);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(&h);
    h.restart_after_crash();
    hold_naming(
        &h,
        "cy",
        &["waiting for 2 restart-left or kept runs to end"],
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
    let holders = [
        OutputHolder::start(&output(a)),
        OutputHolder::start(&output(b)),
    ];
    children_gone(&h);

    // A live holder keeps each claim waiting, so a submit queues behind them.
    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued, "queued, not denied");
    hold_naming(
        &h,
        "cy",
        &["waiting for 2 restart-left or kept runs to end"],
    );
    assert!(episodes(&h).is_empty(), "none is lost");
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(meta(&h, b).lock_released_at.is_none());
    assert_eq!(h.runner.starts(), vec![a, b], "nothing else started");

    // The holders end: the tick frees both slots, and the queued run starts.
    drop(holders);
    assert_eq!(h.wait_starts(3), vec![a, b, c], "a freed slot admits it");
    assert!(meta(&h, a).lock_released_at.is_some());
    assert!(meta(&h, b).lock_released_at.is_some());
    h.runner.finish(c);
}

/// The waiting limit the tests below set.
const LIMIT: u64 = 600;

/// How far short of the limit a planted end leaves the service's own clock. The steps from the
/// plant to the reads it serves take far less than this minute.
const MARGIN: u64 = 60;

/// The slots' wait read at unix second `now`.
pub(super) fn wait_at(h: &Harness, now: u64) -> Option<SlotsWait> {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.slots_wait_at(&mut inner, now)
}

/// The episode read at unix second `now`.
pub(super) fn lost_at(h: &Harness, now: u64) -> Option<AllLost> {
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
            "waiting for 2 restart-left or kept runs to end",
            bounded.as_str(),
        ],
    );
    assert!(episodes(&h).is_empty());

    // Both ends move back to a minute short of the limit on the service's own clock, so the real
    // admission path reads the claims within the limit.
    let near = unix_now() - LIMIT + MARGIN;
    end_at(&h, a, near);
    end_at(&h, b, near);
    // The head's hold is cleared, so the hold seen below comes from a head look after the plant.
    h.service.as_ref().unwrap().shared.lock().hold = None;
    let e = h.submit("bo", "k9");
    assert_eq!(
        meta(&h, e).state,
        State::Queued,
        "a submit short of the limit queues, not denied"
    );
    head_hold_with(&h, "waiting for 2 restart-left or kept runs to end");
    assert_eq!(
        meta(&h, c).state,
        State::Queued,
        "the queued head is still queued"
    );
    assert!(events(&h, "dispatch-refused").is_empty());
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
    match h.wait("bo", e) {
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
        &["waiting for 2 restart-left or kept runs to end"],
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
fn runs_kept_for_no_eof_wait_within_the_waiting_limit_and_are_lost_past_it() {
    let h = ticking_with_limit(Some(LIMIT));
    // Each run's child is gone, and a process is left in its group, so its proof can still come in.
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(&h);
    for (holder, id) in [("ada", a), ("bo", b)] {
        // The held pipe already reads end of file, so only the group keeps the run.
        h.runner.keep_pipe(id, closed_pipe());
        h.runner.finish_held(id, NO_EOF);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
        let recorded = meta(&h, id);
        assert_eq!(recorded.held.as_deref(), Some(NO_EOF), "{recorded:?}");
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
        &["waiting for 2 restart-left or kept runs to end"],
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
    assert!(
        meta(&h, a).lock_released_at.is_none(),
        "the limit frees nothing"
    );
    assert!(
        meta(&h, b).lock_released_at.is_none(),
        "the limit frees nothing"
    );
    assert_eq!(h.runner.starts(), vec![a, b], "nothing else started");
}

#[test]
fn runs_kept_for_no_eof_whose_output_an_outside_process_holds_in_every_slot_queue_until_it_ends() {
    let h = counted_ticking();
    // A process is left in each run's group until the holders stand, so no tick frees a run first.
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(&h);
    for (holder, id) in [("ada", a), ("bo", b)] {
        // The held pipe already reads end of file, so only the output keeps the run.
        h.runner.keep_pipe(id, closed_pipe());
        h.runner.finish_held(id, NO_EOF);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
    }

    // Both groups end; a process outside each group holds its output.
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
    let holders = [
        OutputHolder::start(&output(a)),
        OutputHolder::start(&output(b)),
    ];
    children_gone(&h);

    // A live holder keeps each claim waiting, so a submit queues behind them.
    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued, "queued, not denied");
    hold_naming(
        &h,
        "cy",
        &["waiting for 2 restart-left or kept runs to end"],
    );
    assert!(episodes(&h).is_empty(), "none is lost");
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(meta(&h, b).lock_released_at.is_none());
    assert_eq!(h.runner.starts(), vec![a, b], "nothing else started");

    // The holders end: the tick frees both slots, and the queued run starts.
    drop(holders);
    assert_eq!(h.wait_starts(3), vec![a, b, c], "a freed slot admits it");
    assert!(meta(&h, a).lock_released_at.is_some());
    assert!(meta(&h, b).lock_released_at.is_some());
    h.runner.finish(c);
}

#[test]
fn runs_kept_for_no_eof_with_no_held_pipe_kept_and_no_hold_file_are_lost_outright_in_every_slot() {
    let h = counted_ticking();
    // The identity files record no hold file, as an older program wrote them.
    h.processes.state.lock().unwrap().holds = HoldProbe::Fails(HOLD_ID_ABSENT.to_string());
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(&h);
    // Each run ends with no read end of its held pipe kept, as one whose watch failed does. Its
    // child is gone, its group lists empty and its output reads free, but no reading here can
    // show the pipe's end of file and no hold file stands in, so only an operator's act frees it.
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish_held(id, NO_EOF);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
    }

    assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["ids"], ids(&[a, b]));
    assert_eq!(
        lost[0]["runs"],
        json!([
            { "id": a.to_string(), "lost": "outright" },
            { "id": b.to_string(), "lost": "outright" },
        ])
    );
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(meta(&h, b).lock_released_at.is_none());
    assert_eq!(h.runner.starts(), vec![a, b], "nothing else started");

    // The attested reconcile frees one, and the denial lifts.
    let out = reconcile_tests::console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(out.contains("recorded it free on your word"), "{out}");
    let c = h.submit("cy", "k2");
    assert_eq!(h.wait_starts(3), vec![a, b, c], "the freed slot admits it");
    h.runner.finish(c);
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
fn a_run_past_the_waiting_limit_beside_one_within_it_queues_and_the_scheduler_still_frees_it() {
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
    let hold = hold_naming(
        &h,
        "cy",
        &[
            "waiting for 1 restart-left or kept run to end",
            "1 more waited past the limit and counts as lost until the scheduler frees it",
        ],
    );
    assert!(
        !hold.contains("operator"),
        "the scheduler still frees it: {hold}"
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

#[test]
fn a_waiting_claim_whose_end_lies_in_the_future_is_lost_one_limit_after_it_was_first_seen() {
    let mut h = ticking_with_limit(Some(LIMIT));
    let (a, b) = two_left_building(&mut h);
    // The restart wrote the end, so the service first counted each claim at it or later.
    let ended = meta(&h, a).ended_at.unwrap();
    let far = unix_now() + 100 * LIMIT;
    end_at(&h, a, far);
    end_at(&h, b, far);

    // A read on the real clock, so each first sighting is at `seen` or earlier.
    let seen = unix_now();
    let wait = wait_at(&h, seen).expect("both wait");
    assert_eq!(wait.waiting, vec![a, b]);
    // One read finds both locks free, so it counts neither; the records still keep the claims,
    // so the first sightings stay.
    {
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        let held = std::mem::take(&mut h.slots.state.lock().unwrap().held);
        assert_eq!(
            shared.slots_wait_at(&mut inner, seen),
            None,
            "neither is counted"
        );
        h.slots.state.lock().unwrap().held = held;
        for id in [a, b] {
            assert!(
                inner
                    .claims_seen
                    .get(&id)
                    .is_some_and(|&first| first <= seen)
            );
        }
    }
    let wait = wait_at(&h, ended + LIMIT - 1).expect("both wait within a limit of being seen");
    assert_eq!(wait.waiting, vec![a, b]);
    assert!(wait.past_limit.is_empty(), "{wait:?}");
    let at_limit = lost_at(&h, seen + LIMIT).expect("an end in the future still reaches the limit");
    assert_eq!(at_limit.ids, vec![a, b]);
    assert_eq!(at_limit.past_limit, vec![a, b]);
    assert_eq!(
        meta(&h, a).ended_at,
        Some(far),
        "the limit changes no record"
    );

    // The sightings move back by the limit, so the claims count lost on the real clock now.
    {
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        for id in [a, b] {
            inner.claims_seen.insert(id, seen - LIMIT);
        }
    }
    assert!(
        lost_at(&h, unix_now()).is_some(),
        "lost on the moved sightings"
    );
    h.restart();
    assert_eq!(meta(&h, a).ended_at, Some(far), "a restart keeps the end");
    assert_eq!(meta(&h, b).ended_at, Some(far), "a restart keeps the end");
    let wait = wait_at(&h, unix_now()).expect("a restart counts again from its own first look");
    assert_eq!(wait.waiting, vec![a, b]);
    assert!(wait.past_limit.is_empty(), "{wait:?}");
}

/// Both slots busy for outside holders, as the old locks' own holders keep them: the slots say so
/// while no run this service started holds one.
fn outside_holders_fill_the_slots(h: &Harness) {
    h.slots.state.lock().unwrap().hold = Some(all_busy(2).reason);
}

/// The runs folder with its read bit taken away, so it cannot be listed while each record still
/// reads by its path: every read of the claims fails while it stands. Dropping it gives the bit
/// back, so the folder lists again and the test's folder can be removed.
struct Unlistable(PathBuf);

impl Drop for Unlistable {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
    }
}

fn plant_unlistable_runs(h: &Harness) -> Unlistable {
    use std::os::unix::fs::PermissionsExt;
    let shared = &h.service.as_ref().unwrap().shared;
    let runs = shared.lock().store.run_dir(RunId(1));
    let runs = runs.parent().unwrap().to_path_buf();
    std::fs::set_permissions(&runs, std::fs::Permissions::from_mode(0o300)).unwrap();
    Unlistable(runs)
}

fn unread_lines(h: &Harness) -> Vec<Value> {
    events(h, "slot-claims-unread")
}

fn waiting_limit(h: &Harness) -> u64 {
    h.service.as_ref().unwrap().shared.config.waiting_limit_secs
}

/// The unix second the stretch of unread claims began at.
fn unread_since(h: &Harness) -> u64 {
    let shared = &h.service.as_ref().unwrap().shared;
    let inner = shared.lock();
    inner
        .claims_unread
        .as_ref()
        .expect("a stretch stands")
        .since
}

/// Moves the start of the stretch of unread claims to unix second `since`.
fn move_unread_since(h: &Harness, since: u64) {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    inner
        .claims_unread
        .as_mut()
        .expect("a stretch stands")
        .since = since;
}

/// The refusal every submit and queued head reads at unix second `now`.
fn refusal_at(h: &Harness, now: u64) -> Option<&'static str> {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.slots_refusal_at(&mut inner, now)
}

/// The queue head's hold, once it contains `part`.
fn head_hold_with(h: &Harness, part: &str) -> String {
    let shared = &h.service.as_ref().unwrap().shared;
    let hold = || shared.lock().hold.clone().unwrap_or_default();
    until("the head's hold", || hold().contains(part));
    hold()
}

#[test]
fn claims_that_cannot_be_read_within_the_waiting_limit_queue_a_run_and_its_hold_says_since_when() {
    let h = counted();
    outside_holders_fill_the_slots(&h);
    let c = h.submit("cy", "k1");
    let unlistable = plant_unlistable_runs(&h);

    until("the first failed read", || unread_lines(&h).len() == 1);
    let since = unread_since(&h);
    let hold = head_hold_with(&h, &format!("unread since unix second {since}"));
    assert!(hold.starts_with("all 2 slots busy; "), "{hold}");
    assert!(
        hold.contains("the service cannot read its slot claims"),
        "{hold}"
    );
    let runs_path = unlistable.0.display().to_string();
    assert!(!hold.contains(&runs_path), "no path: {hold}");
    let line = &unread_lines(&h)[0];
    assert_eq!(line["since"], since);
    assert!(
        line["error"]
            .as_str()
            .is_some_and(|error| error.contains("cannot list")),
        "{line}"
    );

    let limit = waiting_limit(&h);
    assert_eq!(
        refusal_at(&h, since + limit - 1),
        None,
        "a second before the limit"
    );
    assert_eq!(
        refusal_at(&h, since + limit - 1),
        None,
        "read again, still within it"
    );
    assert_eq!(
        unread_lines(&h).len(),
        1,
        "one line per stretch, not per read"
    );
    let held = h.service.as_ref().unwrap().shared.held_lines();
    let told = held.iter().any(|line| {
        line.contains(&format!("unread since unix second {since}, "))
            && line.contains("s ago")
            && line.contains(&format!("for the {limit}s waiting limit"))
            && line.contains("every submit and every queued head is denied")
            && !line.contains("that refusal stands now")
    });
    assert!(told, "{held:?}");
    assert_eq!(
        meta(&h, c).state,
        State::Queued,
        "a doubt does not deny at once"
    );
    assert!(events(&h, "slot-claims-unread-refused").is_empty());
    assert!(events(&h, "dispatch-refused").is_empty());
    assert!(h.runner.starts().is_empty(), "nothing started");
}

#[test]
fn claims_unread_for_the_waiting_limit_with_every_slot_busy_refuse_runs_until_one_good_read() {
    let h = counted();
    outside_holders_fill_the_slots(&h);
    let c = h.submit("cy", "k1");
    let unlistable = plant_unlistable_runs(&h);
    until("the first failed read", || unread_lines(&h).len() == 1);

    // The stretch began a whole waiting limit ago, so the service's own clock is at it or past it.
    let limit = waiting_limit(&h);
    let since = unix_now() - limit;
    move_unread_since(&h, since);
    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(CLAIMS_UNREAD));
        }
        other => panic!("not an end: {other:?}"),
    }
    let refused: Vec<Value> = events(&h, "dispatch-refused")
        .into_iter()
        .filter(|line| line["id"] == c.to_string())
        .collect();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["reason"], CLAIMS_UNREAD);
    assert_eq!(denied(&h, "cy", "k2"), CLAIMS_UNREAD);
    assert_eq!(refusal_at(&h, since + limit), Some(CLAIMS_UNREAD));
    let held = h.service.as_ref().unwrap().shared.held_lines();
    let told = held.iter().any(|line| {
        line.contains(&format!("unread since unix second {since}, "))
            && line.contains("that refusal stands now")
    });
    assert!(told, "{held:?}");
    assert!(
        !CLAIMS_UNREAD.contains("lost"),
        "the service cannot tell, so it calls no slot lost"
    );
    assert_eq!(unread_lines(&h).len(), 1, "one line per stretch");
    let refusals = events(&h, "slot-claims-unread-refused");
    assert_eq!(refusals.len(), 1, "{refusals:?}");
    assert_eq!(refusals[0]["since"], since);
    assert!(episodes(&h).is_empty(), "no slot is counted lost");
    assert!(h.runner.starts().is_empty(), "nothing started");

    drop(unlistable);
    assert_eq!(
        refusal_at(&h, since + limit),
        None,
        "a good read lifts it while every slot is still busy"
    );
    h.slots.state.lock().unwrap().hold = None;
    let d = h.submit("cy", "k3");
    assert_eq!(
        h.wait_starts(1),
        vec![d],
        "the first good read lifts the denial"
    );
    let read = events(&h, "slot-claims-read");
    assert_eq!(read.len(), 1, "{read:?}");
    assert_eq!(read[0]["unread_since"], since);
    let shared = &h.service.as_ref().unwrap().shared;
    assert!(shared.lock().claims_unread.is_none());
    h.runner.finish(d);
}

#[test]
fn claims_unread_past_the_limit_refuse_runs_while_a_floor_holds_first_and_every_slot_is_busy() {
    let h = counted();
    {
        let mut slots = h.slots.state.lock().unwrap();
        // The hold on `disk` is its floor, read before the slots are counted; both slots are
        // busy beneath it.
        slots.hold = Some(DISK_FLOOR.into());
        slots.held = [Some("zed pid=7".into()), Some("zed pid=8".into())];
    }
    let c = h.submit("cy", "k1");
    let unlistable = plant_unlistable_runs(&h);
    until("the first failed read", || unread_lines(&h).len() == 1);
    move_unread_since(&h, unix_now() - waiting_limit(&h));
    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(CLAIMS_UNREAD));
        }
        other => panic!("not an end: {other:?}"),
    }
    assert_eq!(events(&h, "slot-claims-unread-refused").len(), 1);
    assert!(h.runner.starts().is_empty(), "nothing started");
    drop(unlistable);
}

/// A hold the slots read before their count that is no floor, as the gate's marker is: it says
/// nothing of the slots beneath it.
const GATE_MARKER_HOLD: &str = "the gate marker stands, so nothing is admitted";

#[test]
fn claims_unread_past_the_limit_refuse_nothing_while_a_hold_other_than_a_floor_holds_first() {
    let h = counted();
    h.slots.state.lock().unwrap().held = [Some("zed pid=7".into()), Some("zed pid=8".into())];
    let c = h.submit("cy", "k1");
    let unlistable = plant_unlistable_runs(&h);
    until("the first failed read", || unread_lines(&h).len() == 1);
    // The gate's marker comes to hold before the slots are counted, which are still all busy.
    h.slots.state.lock().unwrap().hold = Some(GATE_MARKER_HOLD.into());
    move_unread_since(&h, unix_now() - waiting_limit(&h));
    assert_eq!(refusal_at(&h, unix_now()), None);
    assert!(events(&h, "slot-claims-unread-refused").is_empty());
    assert_eq!(meta(&h, c).state, State::Queued);
    assert!(h.runner.starts().is_empty(), "nothing started");
    drop(unlistable);
}

#[test]
fn claims_unread_past_the_waiting_limit_refuse_nothing_while_a_run_of_this_service_is_live() {
    let h = counted();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    // The other slot goes to an outside holder, so the slots say every slot is busy.
    outside_holders_fill_the_slots(&h);
    let c = h.submit("cy", "k1");
    let unlistable = plant_unlistable_runs(&h);

    let limit = waiting_limit(&h);
    assert_eq!(
        refusal_at(&h, unix_now()),
        None,
        "the failed read starts the stretch"
    );
    assert_eq!(unread_lines(&h).len(), 1);
    let since = unix_now() - limit;
    move_unread_since(&h, since);
    assert_eq!(
        refusal_at(&h, since + limit),
        None,
        "the live run ends by itself and frees its slot"
    );
    // The head is looked at with the stretch past its limit, and stays queued.
    head_hold_with(&h, &format!("unread since unix second {since}"));
    assert_eq!(meta(&h, c).state, State::Queued);
    assert!(events(&h, "slot-claims-unread-refused").is_empty());
    assert!(events(&h, "dispatch-refused").is_empty());

    drop(unlistable);
    h.slots.state.lock().unwrap().hold = None;
    h.runner.finish(a);
    assert_eq!(h.wait_starts(2), vec![a, c], "the live run's end admits it");
    h.runner.finish(c);
}

#[test]
fn claims_unread_past_the_limit_refuse_nothing_while_runs_kept_for_their_groups_still_wait() {
    let h = ticking_with_limit(Some(LIMIT));
    // Each run's child is gone, and a process is left in its group, so the tick frees neither.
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
    }
    // Both ended at one known second, and the service first counted them then.
    let end = unix_now();
    end_at(&h, a, end);
    end_at(&h, b, end);
    {
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        assert!(
            inner.live.is_empty(),
            "both left the live runs at their ends"
        );
        for id in [a, b] {
            inner.claims_seen.insert(id, end);
        }
    }
    outside_holders_fill_the_slots(&h);
    let unlistable = plant_unlistable_runs(&h);
    assert_eq!(
        refusal_at(&h, end),
        None,
        "the failed read starts the stretch"
    );
    assert_eq!(unread_lines(&h).len(), 1);
    // The stretch began a whole limit before the runs ended.
    move_unread_since(&h, end - LIMIT);

    assert_eq!(
        refusal_at(&h, end + LIMIT - 1),
        None,
        "the stretch is past its limit, but both runs wait within theirs and free by themselves"
    );
    assert!(events(&h, "slot-claims-unread-refused").is_empty());
    assert_eq!(
        refusal_at(&h, end + LIMIT),
        Some(CLAIMS_UNREAD),
        "past their own limit they keep nothing off, as the readable claims count them lost"
    );
    assert_eq!(events(&h, "slot-claims-unread-refused").len(), 1);
    assert_eq!(
        meta(&h, a).ended_at,
        Some(end),
        "the bound changes no record"
    );

    drop(unlistable);
    assert_eq!(
        refusal_at(&h, end + LIMIT - 1),
        None,
        "a good read lifts it"
    );
}

#[test]
fn claims_unread_past_the_limit_count_a_future_end_from_its_first_sighting() {
    let h = ticking_with_limit(Some(LIMIT));
    // Each run's child is gone, and a process is left in its group, so the tick frees neither.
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
    }
    let t0 = unix_now();
    // Both ends lie in the future, as after a clock stepped back.
    end_at(&h, a, t0 + 10 * LIMIT);
    end_at(&h, b, t0 + 10 * LIMIT);
    outside_holders_fill_the_slots(&h);
    let unlistable = plant_unlistable_runs(&h);
    h.service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .claims_seen
        .clear();
    assert_eq!(
        refusal_at(&h, t0),
        None,
        "the failed read starts the stretch"
    );
    move_unread_since(&h, t0 - LIMIT);

    assert_eq!(
        refusal_at(&h, t0),
        None,
        "the stretch is past its limit, but both runs are first sighted now"
    );
    assert_eq!(
        refusal_at(&h, t0 + LIMIT - 1),
        None,
        "within a limit of the first sighting"
    );
    assert_eq!(
        refusal_at(&h, t0 + LIMIT),
        Some(CLAIMS_UNREAD),
        "a future end keeps nothing off past one limit from its first sighting"
    );

    drop(unlistable);
    assert_eq!(refusal_at(&h, t0 + LIMIT - 1), None, "a good read lifts it");
}

#[test]
fn a_run_leaves_the_live_runs_at_its_end_and_its_stop_intent_goes_with_its_swept_record() {
    let h = counted();
    let shared = &h.service.as_ref().unwrap().shared;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    assert!(shared.lock().live.contains(&a));
    // As an operator's stop-run leaves it.
    shared
        .lock()
        .run_stops
        .insert(a, json!({ "by": "an operator" }));
    h.runner.finish(a);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    {
        let inner = shared.lock();
        assert!(!inner.live.contains(&a), "its end takes it out");
        assert!(
            inner.run_stops.contains_key(&a),
            "kept while its record stays, so the same act again is answered"
        );
    }

    // Its record ages past the store's keep, so the next end's sweep removes it.
    let mut record = meta(&h, a);
    record.ended_at = Some(1);
    shared.lock().store.plant_meta(&record).unwrap();
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.runner.finish(b);
    assert!(matches!(h.wait("bo", b), Reply::End { .. }));
    let inner = shared.lock();
    assert!(
        inner.store.meta(a).unwrap().is_none(),
        "the sweep removed its record"
    );
    assert!(!inner.run_stops.contains_key(&a));
    assert!(inner.live.is_empty());
}

#[test]
fn a_record_that_does_not_parse_is_named_at_start_and_counts_as_a_lost_slot() {
    let mut h = counted();
    let c = h.submit("cy", "k1");
    assert_eq!(h.wait_starts(1), vec![c]);
    h.runner.finish(c);
    assert!(matches!(h.wait("cy", c), Reply::End { .. }));
    let path = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.run_dir(c).join("meta.json")
    };
    h.service.take().unwrap().stop();
    std::fs::write(&path, b"{ \"id\": cut off").unwrap();
    h.serve();

    let lines = h.service.as_ref().unwrap().leftover_lines();
    let naming: Vec<&String> = lines
        .iter()
        .filter(|line| line.contains(&format!("{c} ")) || line.contains(&format!("{c}:")))
        .collect();
    assert_eq!(naming.len(), 1, "{lines:?}");
    let line = naming[0];
    assert!(
        line.starts_with(&format!("heavy: {c} (cy): its record does not parse (")),
        "{line}"
    );
    assert!(line.contains("is not valid"), "{line}");
    assert!(
        line.contains(&format!(
            "reconcile {c} attest at the console frees the slot a lock names for it, on your word"
        )),
        "{line}"
    );
    assert!(
        line.ends_with(&format!(
            "; to clear the record, repair or remove {} by hand, with no restart; once it is \
             removed, a slot lock that still names {c} is freed only by reconcile {c} attest",
            path.display()
        )),
        "{line}"
    );
    let audited = events(&h, "record-unreadable");
    assert_eq!(audited.len(), 1, "{audited:?}");
    assert_eq!(audited[0]["id"], c.to_string());
    assert_eq!(audited[0]["holder"], "cy");
    assert_eq!(audited[0]["key"], "k1");

    // One lost claim of two slots: another holder's run is admitted, numbered past it.
    let a = h.submit("ada", "k1");
    assert!(a > c, "{a} after {c}");
    assert_eq!(h.wait_starts(2), vec![c, a]);

    // A resubmit of its key is refused with a plain text, and its holder's next key one at a time.
    let again = denied(&h, "cy", "k1");
    assert_eq!(again, format!("key \"k1\" {SET_ASIDE_KEY}"));
    let next = denied(&h, "cy", "k2");
    assert!(
        next.contains("has a run whose record does not parse"),
        "{next}"
    );
    assert!(!next.contains("meta.json"), "no path: {next}");

    // A second lost claim takes the last slot: every session's runs are denied.
    h.runner.finish_held(a, NO_EOF);
    assert_eq!(denied(&h, "bo", "k1"), ALL_SLOTS_LOST);
    let lost = episodes(&h);
    assert_eq!(lost.len(), 1, "{lost:?}");
    assert_eq!(lost[0]["ids"], ids(&[c, a]));
    assert_eq!(h.runner.starts(), vec![c, a], "nothing else started");
}

#[test]
fn a_set_aside_start_line_keeps_the_reason_when_the_path_is_long() {
    let path = PathBuf::from(format!("/{}/meta.json", "d".repeat(400)));
    let bad = Unreadable {
        id: RunId(7),
        error: format!("{} is not valid: expected value at line 1", path.display()),
        path,
        owner: None,
    };
    let line = set_aside_line(&bad);
    assert!(
        line.contains("does not parse (it is not valid: expected value at line 1);"),
        "{line}"
    );
}

/// The harness with its two slots counted, takes writing whole holder lines, the tick off and the
/// waiting limit at [`LIMIT`].
fn counted_whole() -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo", "cy"]);
    h.config.waiting_limit_secs = LIMIT;
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.counted = true;
        slots.whole_lines = true;
    }
    h.serve();
    h
}

/// Ada's and bo's runs, each ended with its slot freed; then the service started again with both
/// records cut off, so both are set aside.
fn two_set_aside(h: &mut Harness) -> (RunId, RunId) {
    let (a, b) = two_running(h);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish(id);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
    }
    let paths: Vec<PathBuf> = {
        let inner = h.service.as_ref().unwrap().shared.lock();
        [a, b]
            .iter()
            .map(|&id| inner.store.run_dir(id).join("meta.json"))
            .collect()
    };
    h.service.take().unwrap().stop();
    for path in &paths {
        std::fs::write(path, b"{ \"id\": cut off").unwrap();
    }
    h.serve();
    (a, b)
}

/// Plants unix second `at` as the first sighting of each of `ids`.
fn seen_at(h: &Harness, ids: &[RunId], at: u64) {
    let mut inner = h.service.as_ref().unwrap().shared.lock();
    for &id in ids {
        inner.claims_seen.insert(id, at);
    }
}

/// The first sighting the service keeps for run `id`.
fn sighting(h: &Harness, id: RunId) -> Option<u64> {
    let inner = h.service.as_ref().unwrap().shared.lock();
    inner.claims_seen.get(&id).copied()
}

/// The whole holder line of run `id` of `holder` with no service id, as this store wrote before
/// its lines carried one.
fn whole_line(id: RunId, holder: &str) -> String {
    format!("{} pid=1 token=0000000000000001\n", id.lock_holder(holder))
}

/// Whose a line is for a store whose id is `0a1b2c3e` and that gave out runs below 100, so
/// `foreign_line`'s `0a1b2c3d` is another service's.
const MINE: Mine = Mine {
    service: ServiceId(0x0a1b_2c3e),
    issued_below: 100,
};

/// Whose a line is for the harness's running service, read now.
fn mine_of(h: &Harness) -> Mine {
    h.service.as_ref().unwrap().shared.lock().store.mine()
}

/// The whole holder line the harness's take writes for run `id` of `holder` under the service id
/// `service`.
fn own_line(id: RunId, holder: &str, service: ServiceId) -> String {
    format!(
        "{} pid=1 token=0000000000000001\n",
        id.service_lock_holder(holder, service)
    )
}

/// The whole holder line the harness's take writes for run `id` of `holder` under the running
/// service's id, as a real take leaves it in its slot.
fn taken_line(h: &Harness, id: RunId, holder: &str) -> String {
    own_line(id, holder, mine_of(h).service)
}

#[test]
fn set_aside_runs_no_slot_names_deny_within_the_waiting_limit_and_a_run_is_admitted_after() {
    let mut h = counted_whole();
    let (a, b) = two_set_aside(&mut h);
    let t0 = unix_now();
    seen_at(&h, &[a, b], t0);

    let lost = lost_at(&h, t0 + LIMIT - 1).expect("both count lost within the limit");
    assert_eq!(lost.ids, vec![a, b]);
    assert_eq!(refusal_at(&h, t0 + LIMIT - 1), Some(ALL_SLOTS_LOST));
    assert_eq!(denied(&h, "cy", "k0"), ALL_SLOTS_LOST);

    assert_eq!(
        lost_at(&h, t0 + LIMIT),
        None,
        "no slot names them, so from the limit on they count for nothing"
    );
    assert_eq!(refusal_at(&h, t0 + LIMIT), None);
    assert_eq!(
        sighting(&h, a),
        Some(t0),
        "the sighting stays while the record does, so the limit does not start again"
    );
    assert_eq!(refusal_at(&h, t0 + LIMIT + 1), None);

    // The service's own clock past the limit: a submit reads no denial and takes a free slot.
    seen_at(&h, &[a, b], unix_now() - LIMIT);
    let c = h.submit("cy", "k1");
    assert_eq!(
        h.wait_starts(3),
        vec![a, b, c],
        "a free slot admits cy's run"
    );
}

#[test]
fn a_set_aside_run_a_slots_holder_line_names_keeps_counting_past_the_waiting_limit() {
    let mut h = counted_whole();
    let (a, b) = two_set_aside(&mut h);
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(whole_line(a, "ada"));
        slots.held[1] = Some(whole_line(b, "bo"));
    }
    let t0 = unix_now();
    seen_at(&h, &[a, b], t0);
    let far = t0 + 10 * LIMIT;

    let lost = lost_at(&h, far).expect("a slot names each");
    assert_eq!(lost.ids, vec![a, b]);
    assert!(lost.past_limit.is_empty(), "{lost:?}");
    assert_eq!(refusal_at(&h, far), Some(ALL_SLOTS_LOST));

    // Bo's lock goes: only ada's line is left, and bo counts for nothing past the limit.
    h.slots.state.lock().unwrap().held[1] = None;
    assert_eq!(lost_at(&h, far), None);
    assert_eq!(refusal_at(&h, far), None);
    assert_eq!(
        lost_at(&h, t0 + LIMIT - 1).map(|lost| lost.ids),
        Some(vec![a, b]),
        "within the limit bo still counts"
    );
}

#[test]
fn set_aside_runs_stay_lost_past_the_waiting_limit_while_the_slot_locks_cannot_be_read() {
    let mut h = counted_whole();
    let (a, b) = two_set_aside(&mut h);
    let t0 = unix_now();
    seen_at(&h, &[a, b], t0);
    h.slots.state.lock().unwrap().find_fails = true;
    let far = t0 + 10 * LIMIT;

    let lost = lost_at(&h, far).expect("a lock that cannot be read may be theirs");
    assert_eq!(lost.ids, vec![a, b]);
    assert!(lost.past_limit.is_empty(), "{lost:?}");
    assert_eq!(refusal_at(&h, far), Some(ALL_SLOTS_LOST));

    // Every lock reads again and none names them: at the limit they count for nothing.
    h.slots.state.lock().unwrap().find_fails = false;
    assert_eq!(lost_at(&h, t0 + LIMIT), None);
    assert_eq!(refusal_at(&h, t0 + LIMIT), None);
}

#[test]
fn a_holder_line_names_a_set_aside_run_only_whole_and_only_for_its_own_id() {
    let id = RunId(2);
    assert!(names_run(&whole_line(id, "ada"), id, MINE));
    assert!(
        names_run(&whole_line(id, "bo"), id, MINE),
        "whatever its holder"
    );
    assert!(
        !names_run(&whole_line(RunId(21), "ada"), id, MINE),
        "another run"
    );
    assert!(
        !names_run(&whole_line(RunId(12), "ada"), id, MINE),
        "another run"
    );
    assert!(
        !names_run(&whole_line(id, "ada"), RunId(1), MINE),
        "another run"
    );
    assert!(!names_run("ada run=r2 pid=1", id, MINE), "not whole");
    assert!(
        !names_run("ada pid=1 token=0000000000000001\n", id, MINE),
        "the old locks' form"
    );
    assert!(
        !names_run("ada run=r1 run=r2 pid=1 token=0000000000000001\n", id, MINE),
        "not a holder's name"
    );
}

#[test]
fn a_whole_holder_line_gives_its_run_and_holder_and_no_other_line_gives_one() {
    assert_eq!(
        run_of_line(&whole_line(RunId(2), "ada"), MINE),
        Some((RunId(2), "ada"))
    );
    assert_eq!(
        run_of_line(&whole_line(RunId(21), "bo"), MINE),
        Some((RunId(21), "bo"))
    );
    for line in [
        "ada run=r2 pid=1",
        "ada pid=1 token=0000000000000001\n",
        "ada run=r02 pid=1 token=0000000000000001\n",
        "ada run=2 pid=1 token=0000000000000001\n",
        "ada run=r1 run=r2 pid=1 token=0000000000000001\n",
        OTHER,
    ] {
        assert_eq!(run_of_line(line, MINE), None, "{line:?}");
    }
}

#[test]
fn a_set_aside_run_counts_with_no_limit_while_the_slot_locks_cannot_be_read_whole() {
    let unread: std::thread::Result<Found> = Ok(Err("cannot read a lock".to_string()));
    let panicked: std::thread::Result<Found> =
        Err(Box::new("made-up search panic") as Box<dyn std::any::Any + Send>);
    let none: std::thread::Result<Found> = Ok(Ok(None));
    let named: std::thread::Result<Found> = Ok(Ok(Some((
        PathBuf::from("/fake-slot-0"),
        whole_line(RunId(1), "ada"),
    ))));
    assert_eq!(SetAsideEvidence::of(&unread), SetAsideEvidence::Unknown);
    assert_eq!(SetAsideEvidence::of(&panicked), SetAsideEvidence::Unknown);
    assert_eq!(SetAsideEvidence::of(&none), SetAsideEvidence::NoneNamed);
    assert_eq!(SetAsideEvidence::of(&named), SetAsideEvidence::Named);

    let far = 10 * LIMIT;
    for evidence in [SetAsideEvidence::Unknown, SetAsideEvidence::Named] {
        assert!(
            set_aside_counts(evidence, Some(0), far, LIMIT),
            "{evidence:?}"
        );
        assert!(set_aside_counts(evidence, None, far, LIMIT), "{evidence:?}");
    }
    let none_named = |seen, now| set_aside_counts(SetAsideEvidence::NoneNamed, seen, now, LIMIT);
    assert!(none_named(Some(0), LIMIT - 1), "within the limit");
    assert!(!none_named(Some(0), LIMIT), "at the limit");
    assert!(none_named(None, far), "a first sighting counts from now");
    assert!(
        none_named(Some(far + 5), far),
        "a sighting later than now counts as now"
    );
}

/// The path of run `id`'s record.
pub(super) fn record_path(h: &Harness, id: RunId) -> PathBuf {
    let shared = &h.service.as_ref().unwrap().shared;
    shared.lock().store.run_dir(id).join("meta.json")
}

/// Cuts run `id`'s record off in place, as damage from outside the service leaves it.
pub(super) fn spoil_record(h: &Harness, id: RunId) {
    std::fs::write(record_path(h, id), b"{ \"id\": cut off").unwrap();
}

/// The `end-unreadable-slot` lines of run `id`.
pub(super) fn unreadable_end_lines(h: &Harness, id: RunId) -> Vec<Value> {
    events(h, "end-unreadable-slot")
        .into_iter()
        .filter(|line| line["id"] == id.to_string())
        .collect()
}

/// The set-aside runs of `ids` that may hold a slot at unix second `now`.
fn may_hold_at(h: &Harness, ids: &[RunId], now: u64) -> Vec<RunId> {
    let shared = &h.service.as_ref().unwrap().shared;
    let inner = shared.lock();
    shared.set_aside_may_hold(&inner, ids, now)
}

#[test]
fn a_live_run_whose_record_stops_parsing_frees_its_slot_at_a_clean_end_and_another_is_admitted() {
    let h = counted_whole();
    let (a, b) = two_running(&h);
    let line = taken_line(&h, a, "ada");
    assert_eq!(
        h.slots.state.lock().unwrap().held[0].as_deref(),
        Some(line.as_str())
    );
    spoil_record(&h, a);
    h.runner.finish(a);

    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.held[0], None, "the runner's clean end frees the slot");
        assert_eq!(
            slots.releases,
            vec![line.clone()],
            "by its exact line, once"
        );
    }
    let told = unreadable_end_lines(&h, a);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["slot"], "released");
    assert_eq!(told[0]["path"], "/fake-slot-0");
    assert_eq!(told[0]["lock_line"], line);
    let why = told[0]["why"].as_str().unwrap();
    assert!(
        why.contains("could not be updated") && why.contains("released on the runner's end"),
        "{why}"
    );
    let unrecorded = events(&h, "end-unrecorded");
    assert_eq!(unrecorded.len(), 1, "{unrecorded:?}");
    assert_eq!(unrecorded[0]["id"], a.to_string());

    // The freed slot admits another holder's run.
    let c = h.submit("cy", "k1");
    assert_eq!(h.wait_starts(3), vec![a, b, c], "cy's run takes ada's slot");

    // The record stays set aside and no lock names it, so it counts only within the limit.
    let t0 = unix_now();
    seen_at(&h, &[a], t0);
    assert_eq!(may_hold_at(&h, &[a], t0 + LIMIT - 1), vec![a]);
    assert_eq!(may_hold_at(&h, &[a], t0 + LIMIT), Vec::<RunId>::new());
    assert!(
        std::fs::read(record_path(&h, a))
            .unwrap()
            .starts_with(b"{ \"id\": cut off"),
        "the record is left as it was found"
    );
    let home = RunHome::of(&h.config.state_dir, "ada", "k1");
    assert!(!home.root.exists(), "{}", home.root.display());
    h.runner.finish(b);
    h.runner.finish(c);
}

#[test]
fn a_live_run_whose_record_is_removed_frees_its_slot_at_a_clean_end() {
    let h = counted_whole();
    let (a, b) = two_running(&h);
    let line = taken_line(&h, a, "ada");
    std::fs::remove_file(record_path(&h, a)).unwrap();
    h.runner.finish(a);

    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.held[0], None, "the runner's clean end frees the slot");
        assert_eq!(
            slots.releases,
            vec![line.clone()],
            "by its exact line, once"
        );
    }
    let told = unreadable_end_lines(&h, a);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["slot"], "released");
    assert_eq!(told[0]["lock_line"], line);
    let c = h.submit("cy", "k1");
    assert_eq!(h.wait_starts(3), vec![a, b, c], "cy's run takes ada's slot");
    h.runner.finish(b);
    h.runner.finish(c);
}

#[test]
fn a_live_run_whose_record_stops_parsing_keeps_its_slot_when_the_release_fails() {
    let h = counted_whole();
    let (a, b) = two_running(&h);
    let line = taken_line(&h, a, "ada");
    spoil_record(&h, a);
    h.slots.state.lock().unwrap().fail_release_once = true;
    h.runner.finish(a);

    assert_eq!(
        h.slots.state.lock().unwrap().held[0].as_deref(),
        Some(line.as_str()),
        "the slot stays"
    );
    let failed: Vec<Value> = events(&h, "release-failed")
        .into_iter()
        .filter(|l| l["id"] == a.to_string())
        .collect();
    assert_eq!(failed.len(), 1, "{failed:?}");
    let told = unreadable_end_lines(&h, a);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["slot"], "kept");
    assert_eq!(told[0]["lock_line"], line);
    let why = told[0]["why"].as_str().unwrap();
    assert!(why.contains("release-failed"), "{why}");
    let home = RunHome::of(&h.config.state_dir, "ada", "k1");
    assert!(home.root.exists(), "the folders stay with the kept slot");
    h.runner.finish(b);
}

#[test]
fn a_live_run_whose_record_stops_parsing_keeps_its_slot_at_a_kept_end() {
    let h = counted_whole();
    let (a, b) = two_running(&h);
    let line = taken_line(&h, a, "ada");
    spoil_record(&h, a);
    h.runner.finish_held(a, GROUP_LIVE);

    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(
            slots.held[0].as_deref(),
            Some(line.as_str()),
            "the slot stays"
        );
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    }
    let told = unreadable_end_lines(&h, a);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["slot"], "kept");
    assert_eq!(told[0]["lock_line"], line);
    let why = told[0]["why"].as_str().unwrap();
    assert!(
        why.contains(GROUP_LIVE)
            && why.contains(&format!("reconcile {a} attest at the console frees it")),
        "{why}"
    );

    // Cy's run waits for a slot: it takes bo's once bo's run ends, never ada's.
    let c = h.submit("cy", "k1");
    h.runner.finish(b);
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    assert_eq!(
        h.slots.state.lock().unwrap().held[0].as_deref(),
        Some(line.as_str()),
        "ada's slot is still held"
    );

    // A slot's holder line names the set-aside run, so it counts past the waiting limit.
    let t0 = unix_now();
    seen_at(&h, &[a], t0);
    assert_eq!(may_hold_at(&h, &[a], t0 + 10 * LIMIT), vec![a]);
    h.runner.finish(c);
}

/// The harness with the scheduler's own free on, takes writing whole holder lines, and each start
/// recording ada's child ([`PID`], [`PGID`], [`START`]).
fn ticking_with_child() -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo", "cy"]);
    h.leftover_tick = true;
    h.slots.state.lock().unwrap().whole_lines = true;
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    h.serve();
    h
}

/// Ada's run in slot 0 with its child alive and slot 1 held by another claim; its record is cut
/// off, and then it ends with its slot kept for `held`. Returns the run and its lock line.
fn kept_unparsed(h: &Harness, held: &str) -> (RunId, String) {
    child_lives(h);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = taken_line(h, a, "ada");
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    spoil_record(h, a);
    h.runner.finish_held(a, held);
    let told = unreadable_end_lines(h, a);
    assert!(told.len() == 1 && told[0]["slot"] == "kept", "{told:?}");
    (a, line)
}

/// The console's attested reconcile of `id`, confirmed by typing the id again.
fn reconcile_attest(h: &Harness, id: RunId) -> String {
    console(h, &format!("reconcile {id} attest\n{id}\n"))
}

/// The last `event` line of run `id`.
fn last_of(h: &Harness, event: &str, id: RunId) -> Value {
    events(h, event)
        .into_iter()
        .rfind(|line| line["id"] == id.to_string())
        .unwrap_or_else(|| panic!("no {event} line of {id}"))
}

#[test]
fn a_kept_end_whose_record_does_not_parse_is_freed_by_the_tick_once_its_group_empties() {
    let h = ticking_with_child();
    let (a, line) = kept_unparsed(&h, GROUP_LIVE);
    let why = unreadable_end_lines(&h, a)[0]["why"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        why.contains(GROUP_LIVE) && why.contains("the scheduler's tick frees it"),
        "{why}"
    );
    let b = h.submit("bo", "k1");
    tick(&h);
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(
            slots.held[0].as_deref(),
            Some(line.as_str()),
            "the group lives, so the slot stays"
        );
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    }
    assert_eq!(h.runner.starts(), vec![a], "bo's run waits for a slot");
    let shown = console(&h, "held\n");
    assert!(
        shown.contains(&format!("{a} set aside"))
            && shown.contains("the scheduler frees it on its own"),
        "{shown}"
    );

    // The child and its group end; its pid now names another process. Nobody acts.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
    }
    tick(&h);
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "the freed slot admits bo's run"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(
            slots.releases,
            vec![line.clone()],
            "by its exact line, once"
        );
        assert_eq!(
            slots.held[1].as_deref(),
            Some(OTHER),
            "another claim is untouched"
        );
    }
    let freed: Vec<Value> = events(&h, "leftover-freed")
        .into_iter()
        .filter(|freed| freed["id"] == a.to_string())
        .collect();
    assert_eq!(freed.len(), 1, "{freed:?}");
    assert_eq!(freed[0]["by"], "scheduler");
    assert_eq!(freed[0]["record"], "does not parse");
    assert_eq!(freed[0]["kind"], "held-group-ended");
    assert_eq!(freed[0]["slot"], "/fake-slot-0");
    assert_eq!(freed[0]["lock_line"], line);
    assert_eq!(freed[0]["freed_now"], true);
    assert_eq!(freed[0]["evidence"]["pid_start_now"], START + 1);
    assert!(outcomes(&h, a).is_empty(), "no console act");
    let shared = &h.service.as_ref().unwrap().shared;
    assert!(!shared.lock().unparsed_kept.contains_key(&a));
    let home = RunHome::of(&h.config.state_dir, "ada", "k1");
    assert!(!home.root.exists(), "{}", home.root.display());
    h.runner.finish(b);
}

#[test]
fn an_attest_only_kept_end_is_never_freed_by_the_tick_and_the_attested_reconcile_frees_it() {
    let h = ticking_with_child();
    let (a, line) = kept_unparsed(&h, WATCH_UNCERTAIN);
    let why = unreadable_end_lines(&h, a)[0]["why"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        why.contains(&format!("reconcile {a} attest at the console frees it")),
        "{why}"
    );
    assert!(!why.contains("the scheduler's tick frees it"), "{why}");

    // Its child and group are gone, yet no tick frees a claim only an attest frees.
    children_gone(&h);
    for _ in 0..3 {
        tick(&h);
    }
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
    let freed = events(&h, "leftover-freed");
    assert!(
        freed.iter().all(|line| line["id"] != a.to_string()),
        "{freed:?}"
    );

    // The plain form refuses and names the attested one.
    let plain = reconcile(&h, a);
    assert!(
        plain.contains(&format!("{a}: refused, nothing changed"))
            && plain.contains(&format!("reconcile {a} attest")),
        "{plain}"
    );
    // While the child lives, the attested form refuses too.
    child_lives(&h);
    let early = reconcile_attest(&h, a);
    assert!(early.contains("still runs"), "{early}");
    assert!(h.slots.state.lock().unwrap().releases.is_empty());

    children_gone(&h);
    let b = h.submit("bo", "k1");
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock on your word; {NOT_WRITTEN}\n"
        )),
        "{out}"
    );
    assert!(
        !out.contains(NO_SPAWN_READ),
        "its claim gave the readings: {out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![line.clone()]);
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "the freed slot admits bo's run"
    );
    assert_eq!(outcomes(&h, a), ["refused", "refused", "released"]);
    let intent = last_of(&h, "reconcile-intent", a);
    assert_eq!(intent["attest"], true);
    assert_eq!(intent["by"], "console");
    let evidence = last_of(&h, "reconcile-evidence", a);
    assert_eq!(evidence["record"], "does not parse");
    assert_eq!(evidence["in_memory"], true);
    assert_eq!(evidence["slot"], "/fake-slot-0");
    assert_eq!(evidence["lock_line"], line);
    assert_eq!(evidence["held"], WATCH_UNCERTAIN);
    assert_eq!(evidence["evidence"]["kind"], "attested");
    assert_eq!(evidence["evidence"]["overrode"], WATCH_UNCERTAIN);
    let outcome = last_of(&h, "reconcile-outcome", a);
    assert_eq!(outcome["attested"], true);
    assert_eq!(outcome["freed_now"], true);
    assert_eq!(outcome["record_written"], false);
    assert_eq!(outcome["reason"], Value::Null);
    let shared = &h.service.as_ref().unwrap().shared;
    assert!(!shared.lock().unparsed_kept.contains_key(&a));
    h.runner.finish(b);
}

#[test]
fn kept_ends_whose_records_are_gone_and_only_an_attest_frees_refuse_a_full_set_at_once() {
    let mut h = Harness::unstarted(&["ada", "bo", "cy"]);
    h.leftover_tick = true;
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.counted = true;
        slots.whole_lines = true;
    }
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    h.serve();
    child_lives(&h);
    let (a, b) = two_running(&h);
    for id in [a, b] {
        std::fs::remove_file(record_path(&h, id)).unwrap();
        h.runner.finish_held(id, WATCH_UNCERTAIN);
        let told = unreadable_end_lines(&h, id);
        assert!(told.len() == 1 && told[0]["slot"] == "kept", "{told:?}");
    }

    // Held in memory only, each is lost: no tick frees it, so a full set is refused at once.
    assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
    let lost = episodes(&h);
    assert!(
        lost.iter().any(|episode| episode["ids"] == ids(&[a, b])),
        "{lost:?}"
    );

    // The attested reconcile frees one, and a run is admitted.
    children_gone(&h);
    let out = reconcile_attest(&h, a);
    assert!(out.contains(&format!("{a}: released its lock")), "{out}");
    let c = h.submit("cy", "k2");
    assert_eq!(
        h.wait_starts(3),
        vec![a, b, c],
        "the freed slot admits cy's run"
    );
    h.runner.finish(c);
}

#[test]
fn a_kept_unparsed_claim_whose_record_is_repaired_by_hand_keeps_its_way_out() {
    let h = ticking_with_child();
    child_lives(&h);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = taken_line(&h, a, "ada");
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    let good = std::fs::read(record_path(&h, a)).unwrap();
    spoil_record(&h, a);
    h.runner.finish_held(a, GROUP_LIVE);
    assert_eq!(unreadable_end_lines(&h, a)[0]["slot"], "kept");

    // The record parses again, but it holds no end the service recorded.
    std::fs::write(record_path(&h, a), good).unwrap();
    tick(&h);
    let shared = &h.service.as_ref().unwrap().shared;
    assert!(
        shared.lock().unparsed_kept.contains_key(&a),
        "the claim keeps its way out"
    );
    assert!(
        h.slots.state.lock().unwrap().releases.is_empty(),
        "the group lives"
    );
    let plain = reconcile(&h, a);
    assert!(
        plain.contains(&format!("{a}: refused, nothing changed"))
            && !plain.contains("could not record this run's end"),
        "{plain}"
    );

    // The group ends and its pid names another process: the tick frees the slot.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
    }
    let b = h.submit("bo", "k1");
    tick(&h);
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "the freed slot admits bo's run"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![line.clone()]);
    let freed = last_of(&h, "leftover-freed", a);
    assert_eq!(freed["by"], "scheduler");
    assert_eq!(
        freed["record"],
        "parses but holds no end the service recorded"
    );
    assert_eq!(freed["lock_line"], line);
    assert!(!shared.lock().unparsed_kept.contains_key(&a));
    h.runner.finish(b);
}

#[test]
fn after_a_restart_the_attested_reconcile_frees_the_slot_a_lock_names_for_a_set_aside_run() {
    let mut h = counted_whole();
    let (a, b) = two_running(&h);
    let line = taken_line(&h, a, "ada");
    spoil_record(&h, a);
    h.runner.finish_held(a, GROUP_LIVE);
    h.runner.finish(b);
    assert!(matches!(h.wait("bo", b), Reply::End { .. }));
    h.restart();
    let shared = &h.service.as_ref().unwrap().shared;
    assert!(shared.lock().unparsed_kept.is_empty(), "nothing in memory");
    let lines = h.service.as_ref().unwrap().leftover_lines().to_vec();
    let started = lines
        .iter()
        .find(|started| {
            started.starts_with(&format!("heavy: {a} (ada): its record does not parse"))
        })
        .unwrap_or_else(|| panic!("{lines:?}"));
    assert!(
        started.contains(&format!(
            "reconcile {a} attest at the console frees the slot"
        )),
        "{started}"
    );

    // With nothing in memory the plain form refuses and names the attested one.
    let plain = reconcile(&h, a);
    assert!(
        plain.contains(&format!("no command frees it but reconcile {a} attest")),
        "{plain}"
    );
    // A search that cannot read every lock refuses.
    h.slots.state.lock().unwrap().find_fails = true;
    let unread = reconcile_attest(&h, a);
    assert!(unread.contains("cannot be searched"), "{unread}");
    h.slots.state.lock().unwrap().find_fails = false;
    assert_eq!(
        h.slots.state.lock().unwrap().held[0].as_deref(),
        Some(line.as_str())
    );

    // Before it asks for the id again, the console says no process of it can be checked.
    let out = reconcile_attest(&h, a);
    let told = format!("run {a}: {NO_SPAWN_READ}; the reconcile frees its slot on your word alone");
    let asked = format!("type {a} again to reconcile it on your word: ");
    assert!(
        out.find(&told)
            .zip(out.find(&asked))
            .is_some_and(|(told, asked)| told < asked),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "{a}: released its lock on your word; {NOT_WRITTEN}; {NO_SPAWN_READ}\n"
        )),
        "{out}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.held[0], None);
        assert_eq!(slots.releases.last(), Some(&line), "{:?}", slots.releases);
        assert_eq!(slots.releases.iter().filter(|l| **l == line).count(), 1);
    }
    let evidence = last_of(&h, "reconcile-evidence", a);
    assert_eq!(evidence["record"], "does not parse");
    assert_eq!(evidence["in_memory"], false);
    assert_eq!(evidence["lock_line"], line);
    assert_eq!(evidence["evidence"]["kind"], "attested");
    assert_eq!(evidence["evidence"]["searched"], true);
    assert_eq!(
        evidence["evidence"]["spawn_line"], "none read",
        "no spawn was recorded, so the word stands alone"
    );
    assert_eq!(evidence["evidence"]["reason"], "no-spawn-line");
    assert_eq!(evidence["evidence"]["spawn_holder"], "ada");
    let outcome = last_of(&h, "reconcile-outcome", a);
    assert_eq!(outcome["attested"], true);
    assert_eq!(outcome["record_written"], false);
    assert_eq!(outcome["reason"], "no-spawn-line");
    assert!(
        std::fs::read(record_path(&h, a))
            .unwrap()
            .starts_with(b"{ \"id\": cut off"),
        "the record is left as it was found"
    );

    // No lock names it now: the attested form refuses and frees nothing.
    let again = reconcile_attest(&h, a);
    assert!(again.contains("no slot's lock names it now"), "{again}");
    assert_eq!(
        outcomes(&h, a),
        ["refused", "refused", "released", "refused"]
    );

    // Past the waiting limit from its first sighting it counts for nothing, and a run is admitted.
    seen_at(&h, &[a], unix_now() - LIMIT);
    let c = h.submit("cy", "k1");
    assert_eq!(h.wait_starts(3), vec![a, b, c]);
    h.runner.finish(c);
}

/// What the console's answer says of a free that writes no record.
const NOT_WRITTEN: &str = "no record was written, since none can be read";
/// What the console says, before it frees and in its answer, when no spawn line of the run reads.
const NO_SPAWN_READ: &str =
    "no spawn line of it can be read, so none of its processes can be checked";

/// What the console says, before it frees and in its answer, when the run's processes were checked
/// on a spawn line that cannot be tied to it.
const UNTIED: &str = "its processes were checked on a spawn line that cannot be tied to this run \
                      by holder and epoch, so the checks may be of another run";

/// What the console shows before it asks for the id again for an attested reconcile of run `id`
/// whose only spawn line cannot be tied to it.
fn untied_preview(id: RunId) -> String {
    format!(
        "run {id}: {UNTIED}; the reconcile frees its slot on your word once those checks \
         pass\n"
    )
}

/// One sweep of the store, under the service's lock, as each recorded end makes it.
fn sweep(h: &Harness) {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.sweep(&mut inner, unix_now());
}

#[test]
fn a_record_that_stops_parsing_while_the_service_runs_is_audited_once_by_the_sweep() {
    let mut h = Harness::start(&["ada", "bo", "cy"]);
    let (a, b) = two_running(&h);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish(id);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
    }
    let first = record_path(&h, a);
    h.service.take().unwrap().stop();
    std::fs::write(&first, b"{ \"id\": cut off").unwrap();
    h.serve();
    let at_start = events(&h, "record-unreadable");
    assert_eq!(at_start.len(), 1, "{at_start:?}");
    assert_eq!(at_start[0]["id"], a.to_string());

    spoil_record(&h, b);
    sweep(&h);
    sweep(&h);

    let audited = events(&h, "record-unreadable");
    assert_eq!(audited.len(), 2, "one line per record: {audited:?}");
    assert_eq!(audited[0]["id"], a.to_string());
    assert_eq!(audited[1]["id"], b.to_string());
    assert_eq!(audited[1]["holder"], "bo");
    assert_eq!(audited[1]["key"], "k1");
}

/// The harness with takes writing whole holder lines, the tick off, and each start recording
/// ada's child ([`PID`], [`PGID`], [`START`]), which the process table shows alive.
fn spawning_whole() -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo", "cy"]);
    h.slots.state.lock().unwrap().whole_lines = true;
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    h.serve();
    child_lives(&h);
    h
}

#[test]
fn after_a_restart_the_attested_reconcile_reads_the_spawn_line_of_a_run_with_no_good_record() {
    // Set aside (its record does not parse), then with no record at all.
    for gone in [false, true] {
        let mut h = spawning_whole();
        let a = h.submit("ada", "k1");
        assert_eq!(h.wait_starts(1), vec![a]);
        let line = taken_line(&h, a, "ada");
        if gone {
            std::fs::remove_file(record_path(&h, a)).unwrap();
        } else {
            spoil_record(&h, a);
        }
        h.runner.finish_held(a, GROUP_LIVE);
        h.restart();
        let shared = &h.service.as_ref().unwrap().shared;
        assert!(shared.lock().unparsed_kept.is_empty(), "nothing in memory");
        let form = if gone { "no record" } else { "set aside" };

        // While the child runs, the attested form refuses.
        let early = reconcile_attest(&h, a);
        assert!(early.contains("still runs"), "{form}: {early}");
        // The child is gone and its pid with it, but its group still lists a member.
        {
            let mut procs = h.processes.state.lock().unwrap();
            procs.starts.remove(&PID);
            procs.groups.insert(PGID, vec![PID + 1]);
        }
        let grouped = reconcile_attest(&h, a);
        assert!(
            grouped.contains(&format!("process group {PGID} still lists members")),
            "{form}: {grouped}"
        );
        {
            let slots = h.slots.state.lock().unwrap();
            assert_eq!(slots.held[0].as_deref(), Some(line.as_str()), "{form}");
            assert!(slots.releases.is_empty(), "{form}: {:?}", slots.releases);
        }

        // Once the group is empty, the operator's word frees the slot by its exact line.
        h.processes.state.lock().unwrap().groups.clear();
        let out = reconcile_attest(&h, a);
        assert!(
            out.contains(&format!(
                "{a}: released its lock on your word; {NOT_WRITTEN}\n"
            )),
            "{form}: {out}"
        );
        assert!(!out.contains(NO_SPAWN_READ), "{form}: {out}");
        assert_eq!(h.slots.state.lock().unwrap().releases, vec![line.clone()]);
        let evidence = last_of(&h, "reconcile-evidence", a)["evidence"].clone();
        assert_eq!(evidence["spawn_line"], "read", "{form}: {evidence}");
        assert_eq!(evidence["spawn_holder"], "ada", "{form}: {evidence}");
        assert_eq!(evidence["reason"], Value::Null, "{form}: {evidence}");
        assert_eq!(evidence["child_pid"], PID, "{form}: {evidence}");
        assert_eq!(evidence["pgid"], PGID, "{form}: {evidence}");
        assert_eq!(evidence["child_start_time"], START, "{form}: {evidence}");
        assert_eq!(evidence["pid_start_now"], Value::Null, "{form}: {evidence}");
        assert_eq!(evidence["group_empty"], true, "{form}: {evidence}");
        assert_eq!(evidence["group_reused"], false, "{form}: {evidence}");
        let owner_check = if gone { "no-record" } else { "matched" };
        assert_eq!(evidence["owner_check"], owner_check, "{form}: {evidence}");
        assert_eq!(
            outcomes(&h, a),
            ["refused", "refused", "released"],
            "{form}"
        );
    }
}

#[test]
fn the_attested_reconcile_reads_no_spawn_line_of_another_holders_run_of_the_same_number() {
    let mut h = counted_whole();
    let (a, b) = two_running(&h);
    let line = taken_line(&h, a, "ada");
    spoil_record(&h, a);
    h.runner.finish_held(a, GROUP_LIVE);
    h.runner.finish(b);
    assert!(matches!(h.wait("bo", b), Reply::End { .. }));
    h.restart();

    // A line of bo's run of the same number, as another store's run would write, names a child
    // that still runs; ada's run spawned nothing.
    let foreign = json!({
        "event": "spawned",
        "id": a.to_string(),
        "holder": "bo",
        "pid": PID,
        "pgid": PGID,
        "start_time": START,
    });
    let mut audit = std::fs::OpenOptions::new()
        .append(true)
        .open(h.config.state_dir.join(AUDIT_FILE))
        .unwrap();
    std::io::Write::write_all(&mut audit, format!("{foreign}\n").as_bytes()).unwrap();
    child_lives(&h);

    let out = reconcile_attest(&h, a);
    assert!(!out.contains("still runs"), "{out}");
    assert!(
        out.contains(&format!(
            "{a}: released its lock on your word; {NOT_WRITTEN}; {NO_SPAWN_READ}\n"
        )),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases.last(), Some(&line));
    let evidence = last_of(&h, "reconcile-evidence", a)["evidence"].clone();
    assert_eq!(evidence["spawn_line"], "none read", "{evidence}");
    assert_eq!(evidence["spawn_holder"], "ada", "{evidence}");
    assert_eq!(evidence["reason"], "no-spawn-line", "{evidence}");
    assert_eq!(evidence["child_pid"], Value::Null, "{evidence}");
}

#[test]
fn the_attested_reconcile_reads_a_spawn_line_that_names_no_holder_when_its_holder_has_none() {
    let mut h = counted_whole();
    let (a, b) = two_running(&h);
    let line = taken_line(&h, a, "ada");
    spoil_record(&h, a);
    h.runner.finish_held(a, GROUP_LIVE);
    h.runner.finish(b);
    assert!(matches!(h.wait("bo", b), Reply::End { .. }));
    h.restart();

    // A line of ada's run that names no holder, the form a service without holder lines writes,
    // names a child that still runs.
    let unnamed = json!({
        "event": "spawned",
        "id": a.to_string(),
        "pid": PID,
        "pgid": PGID,
        "start_time": START,
    });
    let mut audit = std::fs::OpenOptions::new()
        .append(true)
        .open(h.config.state_dir.join(AUDIT_FILE))
        .unwrap();
    std::io::Write::write_all(&mut audit, format!("{unnamed}\n").as_bytes()).unwrap();
    child_lives(&h);

    let early = reconcile_attest(&h, a);
    assert!(early.contains("still runs"), "{early}");
    assert!(!early.contains(NO_SPAWN_READ), "{early}");
    assert!(!h.slots.state.lock().unwrap().releases.contains(&line));

    // Once the child and its group are gone, the word frees the slot on that reading.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.starts.remove(&PID);
        procs.groups.clear();
    }
    let out = reconcile_attest(&h, a);
    assert!(out.contains(&untied_preview(a)), "{out}");
    assert!(
        out.contains(&format!(
            "{a}: released its lock on your word; {NOT_WRITTEN}; {UNTIED}\n"
        )),
        "{out}"
    );
    assert!(!out.contains(NO_SPAWN_READ), "{out}");
    assert_eq!(h.slots.state.lock().unwrap().releases.last(), Some(&line));
    let evidence = last_of(&h, "reconcile-evidence", a)["evidence"].clone();
    assert_eq!(evidence["spawn_line"], "read-unnamed", "{evidence}");
    assert_eq!(evidence["reason"], "unmatched-spawn-line", "{evidence}");
    assert_eq!(evidence["child_pid"], PID, "{evidence}");
    assert_eq!(evidence["group_empty"], true, "{evidence}");
    assert_eq!(outcomes(&h, a), ["refused", "released"]);
}

/// Appends `bytes` to the service's audit file, as another writer or a torn write leaves them.
fn append_audit(h: &Harness, bytes: &[u8]) {
    let mut audit = std::fs::OpenOptions::new()
        .append(true)
        .open(h.config.state_dir.join(AUDIT_FILE))
        .unwrap();
    std::io::Write::write_all(&mut audit, bytes).unwrap();
}

/// Ada's run, set aside with its slot kept for its group, and bo's run ended; then the service
/// started again. Returns ada's run and its lock line.
fn set_aside_after_restart(h: &mut Harness) -> (RunId, String) {
    let (a, b) = two_running(h);
    let line = taken_line(h, a, "ada");
    spoil_record(h, a);
    h.runner.finish_held(a, GROUP_LIVE);
    h.runner.finish(b);
    assert!(matches!(h.wait("bo", b), Reply::End { .. }));
    h.restart();
    (a, line)
}

#[test]
fn the_attested_reconcile_refuses_while_a_line_that_may_be_the_runs_spawn_line_cannot_be_read() {
    let mut h = counted_whole();
    let (a, line) = set_aside_after_restart(&mut h);

    // A spawn line of ada's run cut by a crash, with a byte that is not UTF-8 in it.
    let mut torn =
        format!("{{\"event\":\"spawned\",\"holder\":\"ada\",\"id\":\"{a}\",\"pid\":").into_bytes();
    torn.extend_from_slice(b"\xff\n");
    append_audit(&h, &torn);
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains(&format!("{a}: refused, nothing changed"))
            && out.contains("cannot be read whole")
            && out.contains("move the audit file aside by hand"),
        "{out}"
    );
    assert!(!out.contains(NO_SPAWN_READ), "{out}");
    assert!(!h.slots.state.lock().unwrap().releases.contains(&line));

    // Its named way out: the person moves the audit file aside, and the word alone frees it.
    let audit = h.config.state_dir.join(AUDIT_FILE);
    std::fs::rename(&audit, audit.with_extension("aside")).unwrap();
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: released its lock on your word; {NOT_WRITTEN}; {NO_SPAWN_READ}\n"
        )),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases.last(), Some(&line));
    let evidence = last_of(&h, "reconcile-evidence", a)["evidence"].clone();
    assert_eq!(evidence["spawn_line"], "none read", "{evidence}");
    assert_eq!(evidence["reason"], "no-spawn-line", "{evidence}");
}

#[test]
fn the_attested_reconcile_refuses_a_lock_whose_runs_spawn_line_is_followed_by_its_released_end() {
    let mut h = counted_whole();
    let (a, line) = set_aside_after_restart(&mut h);

    // A line of the run that names no holder, the form a service without holder lines writes,
    // then the run's end with its slot released: whose lock this is cannot be told.
    let unnamed = json!({
        "event": "spawned",
        "id": a.to_string(),
        "pid": PID,
        "pgid": PGID,
        "start_time": START,
    });
    let ended = json!({ "event": "ended", "id": a.to_string(), "holder": "ada", "held": null });
    append_audit(&h, format!("{unnamed}\n{ended}\n").as_bytes());
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains(&format!("{a}: refused, nothing changed"))
            && out.contains("ended here with its slot released")
            && out.contains("cannot be told")
            && out.contains("remove the lock folder"),
        "{out}"
    );
    assert!(!out.contains("not that run's"), "{out}");
    assert!(!h.slots.state.lock().unwrap().releases.contains(&line));
    assert_eq!(outcomes(&h, a), ["refused"]);
}

#[test]
fn the_attested_reconcile_checks_an_untied_spawn_line_of_another_epochs_run_of_its_number() {
    let mut h = counted_whole();
    let (a, line) = set_aside_after_restart(&mut h);

    // A line of ada's run of the same number under another epoch, as a lost counter leaves the
    // lock's own run, names a child that still runs.
    let other_epoch = json!({
        "event": "spawned",
        "id": a.to_string(),
        "holder": "ada",
        "epoch": "another-epoch",
        "pid": PID,
        "pgid": PGID,
        "start_time": START,
    });
    append_audit(&h, format!("{other_epoch}\n").as_bytes());
    child_lives(&h);

    let early = reconcile_attest(&h, a);
    assert!(early.contains("still runs"), "{early}");
    assert!(!early.contains(NO_SPAWN_READ), "{early}");
    assert!(!h.slots.state.lock().unwrap().releases.contains(&line));

    // Once the child and its group are gone, the word frees the slot, and the evidence says the
    // line could not be tied to this run.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.starts.remove(&PID);
        procs.groups.clear();
    }
    let out = reconcile_attest(&h, a);
    assert!(out.contains(&untied_preview(a)), "{out}");
    assert!(
        out.contains(&format!(
            "{a}: released its lock on your word; {NOT_WRITTEN}; {UNTIED}\n"
        )),
        "{out}"
    );
    assert!(!out.contains(NO_SPAWN_READ), "{out}");
    assert_eq!(h.slots.state.lock().unwrap().releases.last(), Some(&line));
    let evidence = last_of(&h, "reconcile-evidence", a)["evidence"].clone();
    assert_eq!(evidence["spawn_line"], "read-unnamed", "{evidence}");
    assert_eq!(evidence["reason"], "unmatched-spawn-line", "{evidence}");
    assert_eq!(evidence["child_pid"], PID, "{evidence}");
}

#[test]
fn the_attested_reconcile_of_a_set_aside_run_needs_one_lock_naming_it_and_names_an_unknown_owner() {
    let mut h = counted_whole();
    let (a, b) = two_running(&h);
    let own = taken_line(&h, a, "ada");
    spoil_record(&h, a);
    h.runner.finish_held(a, GROUP_LIVE);
    h.runner.finish(b);
    assert!(matches!(h.wait("bo", b), Reply::End { .. }));
    // Its key record goes too, so nothing names its owner.
    let key = h
        .config
        .state_dir
        .join("state")
        .join("keys")
        .join("ada")
        .join("k1.json");
    std::fs::remove_file(key).unwrap();
    h.restart();

    // A second lock names the same number under another holder: neither is told apart.
    let other = whole_line(a, "bo");
    h.slots.state.lock().unwrap().held[1] = Some(other.clone());
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains(&format!("{a}: refused, nothing changed"))
            && out.contains("2 slot locks name it"),
        "{out}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.held[0].as_deref(), Some(own.as_str()));
        assert_eq!(slots.held[1].as_deref(), Some(other.as_str()));
        // Only bo's own run released its lock, at its end before the restart.
        assert!(
            !slots.releases.contains(&own) && !slots.releases.contains(&other),
            "{:?}",
            slots.releases
        );
    }

    // With one lock that names it, the word frees it, and the evidence says no owner was checked.
    h.slots.state.lock().unwrap().held[1] = None;
    let out = reconcile_attest(&h, a);
    assert!(out.contains(&format!("{a}: released its lock")), "{out}");
    assert_eq!(h.slots.state.lock().unwrap().releases.last(), Some(&own));
    let evidence = last_of(&h, "reconcile-evidence", a)["evidence"].clone();
    assert_eq!(evidence["owner_check"], "owner-unknown", "{evidence}");
}

/// What the start line and `held` say of run `id` of `holder`, whose lock stands with no record.
fn no_record(id: RunId, holder: &str) -> String {
    format!("naming {id} ({holder}), which has no record: reconcile {id} attest frees it")
}

/// The way out a refusal names for the lock in slot `i` when its holder is another run service
/// that no longer runs.
fn way_out(i: usize) -> String {
    let slot = super::admission_tests::slot_path(i);
    format!(
        "if that holder is another run service that no longer runs, nothing ends it: once you \
         checked by hand that none of its processes remain, `free-lock fake-slot-{i} attest` at \
         this service's console frees it on your word after the checks it can make; at a shell \
         with no console, remove the lock folder {} by hand",
        slot.display()
    )
}

#[test]
fn a_renewed_start_leaves_a_lock_at_or_above_its_counter_another_holders() {
    let mut h = counted_whole();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish_held(a, GROUP_LIVE);
    let (run_dir, before) = {
        let shared = &h.service.as_ref().unwrap().shared;
        let shared = shared.lock();
        (shared.store.run_dir(a), shared.store.issued_below())
    };
    h.service.take().unwrap().stop();
    // The counter and the run's folder are lost while its lock stands, and another lock names a
    // number past every one given out.
    std::fs::remove_file(h.config.state_dir.join("state").join("next_id")).unwrap();
    std::fs::remove_dir_all(&run_dir).unwrap();
    let x = RunId(before + 100);
    let foreign = whole_line(x, "ada");
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(whole_line(a, "ada"));
        slots.held[1] = Some(foreign.clone());
    }
    h.serve();

    let issued_below = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    assert_eq!(
        issued_below, before,
        "the epoch file's mark keeps every number given out, and no lock raises it"
    );
    // The lock above every mark is another holder's.
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert!(
        !started.iter().any(|l| l.contains(&format!("{x} attest"))),
        "{started:?}"
    );
    let shown = console(&h, "held\n");
    assert!(!shown.contains(&format!("naming {x}")), "{shown}");
    let out = reconcile_attest(&h, x);
    assert!(
        out.contains(&format!("{x}: refused, nothing changed"))
            && out.contains("never gave out")
            && out.contains(&way_out(1)),
        "{out}"
    );
    assert!(!out.contains("frees when that holder ends;"), "{out}");
    assert!(!h.slots.state.lock().unwrap().releases.contains(&foreign));
    // The lock at a number the marks cover is this store's claim with no record.
    assert!(
        started.iter().any(|l| l.contains(&no_record(a, "ada"))),
        "{started:?}"
    );
    assert!(shown.contains(&no_record(a, "ada")), "{shown}");
}

#[test]
fn a_lost_counter_and_the_newest_run_folders_leave_their_locks_this_stores_lost_claims() {
    let mut h = counted_whole();
    let (a, b) = two_running(&h);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish(id);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
    }
    let dirs = {
        let shared = &h.service.as_ref().unwrap().shared;
        let inner = shared.lock();
        [inner.store.run_dir(a), inner.store.run_dir(b)]
    };
    h.service.take().unwrap().stop();
    // The counter and the two newest runs' folders are lost while their locks stand whole.
    std::fs::remove_file(h.config.state_dir.join("state").join("next_id")).unwrap();
    for dir in &dirs {
        std::fs::remove_dir_all(dir).unwrap();
    }
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(whole_line(a, "ada"));
        slots.held[1] = Some(whole_line(b, "bo"));
    }
    h.serve();

    let issued_below = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    assert!(a.0 < issued_below && b.0 < issued_below, "{issued_below}");
    // The start names each with the attest advice, and both count as lost claims.
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    for (id, holder) in [(a, "ada"), (b, "bo")] {
        assert!(
            started.iter().any(|l| l.contains(&no_record(id, holder))),
            "{id}: {started:?}"
        );
    }
    let lost = lost_at(&h, unix_now()).expect("both locks count as lost claims");
    assert!(
        lost.ids.contains(&a) && lost.ids.contains(&b),
        "{:?}",
        lost.ids
    );
    assert_eq!(refusal_at(&h, unix_now()), Some(ALL_SLOTS_LOST));
    assert_eq!(denied(&h, "cy", "k0"), ALL_SLOTS_LOST);

    // A person removes one lock by hand: the next run gets a number past both.
    h.slots.state.lock().unwrap().held[0] = None;
    let c = h.submit("cy", "k1");
    assert!(c.0 > b.0 && c.0 >= issued_below, "{c} is not past {b}");
    until("the new run's start", || h.runner.starts().contains(&c));
    h.runner.finish(c);
}

#[test]
fn a_restart_with_its_counter_kept_leaves_a_lock_above_it_another_holders() {
    let mut h = counted_whole();
    let issued_below = |h: &Harness| {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    let before = issued_below(&h);
    let x = RunId(before + 100);
    let foreign = whole_line(x, "ada");
    h.slots.state.lock().unwrap().held[0] = Some(foreign.clone());
    h.restart();

    assert_eq!(
        issued_below(&h),
        before,
        "a kept counter is not raised past a lock"
    );
    let shown = console(&h, "held\n");
    assert!(!shown.contains("which has no record"), "{shown}");
    let out = reconcile_attest(&h, x);
    assert!(
        out.contains(&format!("{x}: refused, nothing changed"))
            && out.contains("never gave out")
            && out.contains(&way_out(0)),
        "{out}"
    );
    assert!(!out.contains("frees when that holder ends;"), "{out}");
    assert!(!h.slots.state.lock().unwrap().releases.contains(&foreign));
}

#[test]
fn the_attested_reconcile_refuses_a_lock_that_names_a_set_aside_run_under_another_holder() {
    let mut h = counted_whole();
    let (a, b) = two_running(&h);
    let own = whole_line(a, "ada");
    spoil_record(&h, a);
    h.runner.finish_held(a, GROUP_LIVE);
    h.runner.finish(b);
    assert!(matches!(h.wait("bo", b), Reply::End { .. }));
    h.restart();

    // The same number under another holder, as a second service's own run of that number writes.
    let other = whole_line(a, "bo");
    h.slots.state.lock().unwrap().held[0] = Some(other.clone());
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains(&format!("{a}: refused, nothing changed")) && out.contains("not this run's"),
        "{out}"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.held[0].as_deref(), Some(other.as_str()));
        assert!(!slots.releases.contains(&other), "{:?}", slots.releases);
    }

    // A line under its owner, ada, is its own and is freed.
    h.slots.state.lock().unwrap().held[0] = Some(own.clone());
    let out = reconcile_attest(&h, a);
    assert!(out.contains(&format!("{a}: released its lock")), "{out}");
    assert_eq!(h.slots.state.lock().unwrap().releases.last(), Some(&own));
}

#[test]
fn lines_that_name_run_numbers_this_store_never_gave_out_are_another_holders() {
    let h = counted_whole();
    let issued_below = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    let (x, y) = (RunId(issued_below + 100), RunId(issued_below + 101));
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(whole_line(x, "ada"));
        slots.held[1] = Some(whole_line(y, "bo"));
    }

    // They hold busy slots, as the old locks' own holders do: nothing is lost and nothing refuses.
    assert!(lost_at(&h, unix_now()).is_none());
    assert_eq!(refusal_at(&h, unix_now()), None);
    let c = h.submit("cy", "k1");
    head_hold_with(&h, "all 2 slots busy");
    assert!(
        h.runner.starts().is_empty(),
        "the run queues behind the busy slots"
    );
    let refused = events(&h, "dispatch-refused");
    assert!(
        refused.iter().all(|row| row["id"] != c.to_string()),
        "{refused:?}"
    );
    assert!(episodes(&h).is_empty(), "{:?}", episodes(&h));
    let shown = console(&h, "held\n");
    assert!(!shown.contains("which has no record"), "{shown}");

    // The attested reconcile refuses each, names the way out by hand, and frees nothing.
    for (slot, id) in [(0, x), (1, y)] {
        let out = reconcile_attest(&h, id);
        assert!(
            out.contains(&format!("{id}: refused, nothing changed"))
                && out.contains("never gave out")
                && out.contains(&way_out(slot)),
            "{out}"
        );
        assert!(!out.contains("frees when that holder ends;"), "{out}");
    }
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
}

#[test]
fn held_names_each_lock_another_holder_took_with_its_folder_and_the_way_out() {
    let h = counted_whole();
    let issued_below = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    // The line with no id names the counter's own number: the lowest this store never gave out.
    let (x, y) = (RunId(issued_below + 100), RunId(issued_below));
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(foreign_line(x, "ada"));
        slots.held[1] = Some(whole_line(y, "bo"));
    }

    let shown = console(&h, "held\n");
    let slot = |i: usize| super::admission_tests::slot_path(i).display().to_string();
    assert!(
        shown.contains(&format!(
            "{} is another holder's lock: its line names {x} (ada), with another run service's \
             id (svc=0a1b2c3d); it counts as a busy slot only",
            slot(0)
        )),
        "{shown}"
    );
    assert!(
        shown.contains(&format!(
            "{} is another holder's lock: its line names {y} (bo), a run number this store never \
             gave out; it counts as a busy slot only",
            slot(1)
        )),
        "{shown}"
    );
    assert!(
        shown.contains(&way_out(0)) && shown.contains(&way_out(1)),
        "{shown}"
    );
    assert!(!shown.contains("which has no record"), "{shown}");
    assert!(!shown.contains("no held runs"), "{shown}");
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
}

#[test]
fn held_gives_a_lock_of_this_stores_own_live_run_no_way_out_words() {
    let h = counted_whole();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);

    let shown = console(&h, "held\n");
    assert!(!shown.contains("another holder's lock"), "{shown}");
    assert!(
        !shown.contains(&way_out(0)) && !shown.contains(&way_out(1)),
        "{shown}"
    );
    h.runner.finish(a);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
}

#[test]
fn every_slot_busy_with_one_another_holders_lock_names_the_count_and_points_to_held() {
    let h = counted_whole();
    let issued_below = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(whole_line(RunId(issued_below + 100), "ada"));
        slots.held[1] = Some(OTHER.into());
    }

    let c = h.submit("cy", "k1");
    let shown = "all 2 slots busy; 1 of them is another holder's lock, which counts as busy only; \
                 `held` at the console names its folder and its way out";
    assert_eq!(head_hold_with(&h, "another holder's lock"), shown);
    assert_eq!(h.list_as("cy").hold.as_deref(), Some(shown));
    assert_eq!(meta(&h, c).state, State::Queued);
    assert!(
        !h.runner.starts().contains(&c),
        "the run queues behind the busy slots"
    );
}

#[test]
fn every_slot_busy_with_two_other_holders_locks_counts_both_forms() {
    let h = counted_whole();
    let issued_below = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(foreign_line(RunId(issued_below), "ada"));
        slots.held[1] = Some(whole_line(RunId(issued_below + 100), "bo"));
    }

    let c = h.submit("cy", "k1");
    let shown = "all 2 slots busy; 2 of them are other holders' locks, which count as busy \
                 only; `held` at the console names their folders and their way out";
    assert_eq!(head_hold_with(&h, "other holders' locks"), shown);
    assert_eq!(meta(&h, c).state, State::Queued);
}

#[test]
fn every_slot_busy_with_no_other_holders_lock_keeps_the_slots_own_words() {
    let h = counted_whole();
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held = [Some(OTHER.into()), Some(OTHER.into())];
    }

    let c = h.submit("cy", "k1");
    let shared = &h.service.as_ref().unwrap().shared;
    until("the head's hold", || shared.lock().hold.is_some());
    assert_eq!(shared.lock().hold.as_deref(), Some("all 2 slots busy"));
    assert_eq!(h.list_as("cy").hold.as_deref(), Some("all 2 slots busy"));
    assert_eq!(meta(&h, c).state, State::Queued);
}

#[test]
fn a_line_with_a_service_id_at_or_above_the_counter_is_named_as_another_services() {
    let h = counted_whole();
    let issued_below = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    for (slot, id) in [(0, RunId(issued_below)), (1, RunId(issued_below + 100))] {
        h.slots.state.lock().unwrap().held[slot] = Some(foreign_line(id, "ada"));
        let out = reconcile_attest(&h, id);
        assert!(
            out.contains(&format!("{id}: refused, nothing changed"))
                && out.contains("carries another run service's id (svc=0a1b2c3d)")
                && out.contains(&way_out(slot)),
            "{out}"
        );
        assert!(!out.contains("frees when that holder ends;"), "{out}");
        assert!(!out.contains("never gave out"), "{out}");
    }
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
}

/// Run `id`'s holder line of `holder` as another run service writes it, with its id.
fn foreign_line(id: RunId, holder: &str) -> String {
    format!(
        "{} svc=0a1b2c3d pid=1 token=0000000000000001\n",
        id.lock_holder(holder)
    )
}

#[test]
fn a_line_with_another_services_id_names_no_run_of_this_service_and_r01_names_no_run_1() {
    let line = |name: &str| format!("{name} pid=1 token=0000000000000001\n");
    for id in [RunId(1), RunId(2)] {
        let foreign = foreign_line(id, "ada");
        assert!(!names_run(&foreign, id, MINE), "{foreign:?}");
        assert_eq!(run_of_line(&foreign, MINE), None, "{foreign:?}");
    }
    for padded in [
        line("ada run=r01"),
        line("ada run=r01 svc=0a1b2c3d"),
        line("ada run=r01 svc=0a1b2c3e"),
    ] {
        assert!(!names_run(&padded, RunId(1), MINE), "{padded:?}");
        assert_eq!(run_of_line(&padded, MINE), None, "{padded:?}");
    }
    assert_eq!(
        run_of_line(&line("ada run=r1"), MINE),
        Some((RunId(1), "ada")),
        "a line with no id is read as before"
    );
    assert!(names_run(&line("ada run=r1"), RunId(1), MINE));
}

#[test]
fn a_line_with_this_services_id_is_its_own_whatever_its_number_and_round_trips() {
    for id in [
        RunId(1),
        RunId(MINE.issued_below),
        RunId(MINE.issued_below + 100),
    ] {
        let own = own_line(id, "ada", MINE.service);
        assert_eq!(
            own,
            format!("ada run={id} svc=0a1b2c3e pid=1 token=0000000000000001\n")
        );
        assert_eq!(line_run(&own), Some((id, "ada", Some(0x0a1b_2c3e))));
        assert_eq!(run_of_line(&own, MINE), Some((id, "ada")), "{own:?}");
        assert!(names_run(&own, id, MINE), "{own:?}");
    }
    // With no id, the counter still decides.
    let above = whole_line(RunId(MINE.issued_below), "ada");
    assert_eq!(run_of_line(&above, MINE), None, "{above:?}");
}

#[test]
fn lines_with_another_services_id_are_another_holders_even_below_this_stores_counter() {
    let mut h = counted_whole();
    let (a, b) = two_running(&h);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish(id);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
    }
    let dirs = {
        let shared = &h.service.as_ref().unwrap().shared;
        let inner = shared.lock();
        [inner.store.run_dir(a), inner.store.run_dir(b)]
    };
    h.service.take().unwrap().stop();
    // Their records are gone and another service's lines name their numbers.
    for dir in &dirs {
        std::fs::remove_dir_all(dir).unwrap();
    }
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(foreign_line(a, "ada"));
        slots.held[1] = Some(foreign_line(b, "bo"));
    }
    h.serve();
    let issued_below = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    assert!(a.0 < issued_below && b.0 < issued_below, "{issued_below}");

    // The start line names neither, nothing is lost and nothing refuses: the slots are busy.
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert!(
        started
            .iter()
            .all(|line| !line.contains("which has no record")),
        "{started:?}"
    );
    assert!(lost_at(&h, unix_now()).is_none());
    assert_eq!(refusal_at(&h, unix_now()), None);
    let c = h.submit("cy", "k1");
    head_hold_with(&h, "all 2 slots busy");
    assert!(
        !h.runner.starts().contains(&c),
        "the run queues behind the busy slots"
    );
    assert!(episodes(&h).is_empty(), "{:?}", episodes(&h));
    let shown = console(&h, "held\n");
    assert!(!shown.contains("which has no record"), "{shown}");

    // The attested reconcile refuses each, says why, names only the way out by hand, and frees
    // nothing.
    for (slot, id) in [(0, a), (1, b)] {
        let out = reconcile_attest(&h, id);
        assert!(
            out.contains(&format!("{id}: refused, nothing changed"))
                && out.contains("carries another run service's id (svc=0a1b2c3d)")
                && out.contains(&way_out(slot)),
            "{out}"
        );
        assert!(!out.contains("frees when that holder ends;"), "{out}");
        assert!(!out.contains(NO_SPAWN_READ), "{out}");
        assert!(!out.contains(UNTIED), "{out}");
    }
    {
        let slots = h.slots.state.lock().unwrap();
        assert!(
            slots
                .releases
                .iter()
                .all(|line| !line.contains("svc=0a1b2c3d")),
            "{:?}",
            slots.releases
        );
        assert_eq!(
            slots.held[0].as_deref(),
            Some(foreign_line(a, "ada").as_str())
        );
        assert_eq!(
            slots.held[1].as_deref(),
            Some(foreign_line(b, "bo").as_str())
        );
    }

    // The same number with no id reads as this store's claim with no record, as before.
    h.slots.state.lock().unwrap().held[0] = Some(whole_line(a, "ada"));
    let shown = console(&h, "held\n");
    assert!(shown.contains("which has no record"), "{shown}");
}

#[test]
fn the_in_memory_attested_reconcile_refuses_a_claim_kept_for_its_group_while_the_group_lives() {
    let h = ticking_with_child();
    let (a, line) = kept_unparsed(&h, GROUP_LIVE);
    // The child is gone and its pid with it, but its group still lists a member.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.starts.remove(&PID);
        procs.groups.insert(PGID, vec![PID + 1]);
    }
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains(&format!("{a}: refused, nothing changed"))
            && out.contains(&format!("process group {PGID} still lists members")),
        "{out}"
    );
    assert_eq!(
        h.slots.state.lock().unwrap().held[0].as_deref(),
        Some(line.as_str())
    );
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
    let shared = &h.service.as_ref().unwrap().shared;
    assert!(shared.lock().unparsed_kept.contains_key(&a));

    // The group empties: the tick frees the slot on its proof.
    h.processes.state.lock().unwrap().groups.clear();
    tick(&h);
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![line]);
}

#[test]
fn a_kept_claim_whose_record_was_removed_and_put_back_by_hand_keeps_its_way_out() {
    let h = ticking_with_child();
    child_lives(&h);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = taken_line(&h, a, "ada");
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    let good = std::fs::read(record_path(&h, a)).unwrap();
    std::fs::remove_file(record_path(&h, a)).unwrap();
    h.runner.finish_held(a, GROUP_LIVE);
    // The run has no record, so no wait can be asked for it: its end shows in the audit.
    until("the kept end's audit line", || {
        !unreadable_end_lines(&h, a).is_empty()
    });
    assert_eq!(unreadable_end_lines(&h, a)[0]["slot"], "kept");
    until("the end is recorded as unrecorded", || {
        events(&h, "end-unrecorded")
            .iter()
            .any(|row| row["id"] == a.to_string())
    });
    let unrecorded: Vec<Value> = events(&h, "end-unrecorded")
        .into_iter()
        .filter(|row| row["id"] == a.to_string())
        .collect();
    assert_eq!(unrecorded.len(), 1, "{unrecorded:?}");

    // The record is put back, but it holds no end the service recorded.
    std::fs::write(record_path(&h, a), good).unwrap();
    tick(&h);
    let shared = &h.service.as_ref().unwrap().shared;
    assert!(
        shared.lock().unparsed_kept.contains_key(&a),
        "the claim keeps its way out"
    );
    assert!(
        h.slots.state.lock().unwrap().releases.is_empty(),
        "the group lives"
    );
    let plain = reconcile(&h, a);
    assert!(
        plain.contains(&format!("{a}: refused, nothing changed"))
            && !plain.contains("could not record this run's end"),
        "{plain}"
    );

    // The group ends and its pid names another process: the tick frees the slot.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
    }
    let b = h.submit("bo", "k1");
    tick(&h);
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "the freed slot admits bo's run"
    );
    assert_eq!(h.slots.state.lock().unwrap().releases, vec![line.clone()]);
    let freed = last_of(&h, "leftover-freed", a);
    assert_eq!(
        freed["record"],
        "parses but holds no end the service recorded"
    );
    assert!(!shared.lock().unparsed_kept.contains_key(&a));
    h.runner.finish(b);
}

#[test]
fn a_start_that_cannot_read_every_slot_lock_sweeps_no_run_home() {
    let mut h = counted_whole();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    std::fs::remove_file(record_path(&h, a)).unwrap();
    h.runner.finish_held(a, GROUP_LIVE);
    let home = RunHome::of(&h.config.state_dir, "ada", "k1");
    assert!(home.root.exists(), "the folders stay with the kept slot");

    // No lock can be read at the start, so the lock that names the run cannot be seen.
    h.slots.state.lock().unwrap().find_fails = true;
    h.restart();
    assert!(home.root.exists(), "{}", home.root.display());
    let skipped = events(&h, "home-sweep-skipped");
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    let error = skipped[0]["error"].as_str().unwrap();
    assert!(error.contains("made-up read error"), "{error}");

    // Every lock reads again: the lock that names the run keeps its folders.
    h.slots.state.lock().unwrap().find_fails = false;
    h.restart();
    assert!(home.root.exists(), "{}", home.root.display());
    assert_eq!(events(&h, "home-sweep-skipped").len(), 1);
}

#[test]
fn the_line_a_take_writes_carries_this_services_id_and_the_record_keeps_its_exact_bytes() {
    let h = counted_whole();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let mine = mine_of(&h);
    let line = h.slots.state.lock().unwrap().held[0].clone().unwrap();
    assert_eq!(line, own_line(a, "ada", mine.service));
    assert_eq!(line_run(&line), Some((a, "ada", Some(mine.service.0))));
    assert_eq!(run_of_line(&line, mine), Some((a, "ada")));
    assert_eq!(
        meta(&h, a).lock_line.as_deref(),
        Some(line.as_str()),
        "the record keeps the bytes the take wrote"
    );
    h.runner.finish(a);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    assert!(
        h.slots.state.lock().unwrap().releases.contains(&line),
        "the release names those bytes"
    );
}

#[test]
fn a_lock_with_no_id_this_store_wrote_before_still_reads_as_its_own_and_its_claim_frees() {
    let mut h = counted_whole();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let mine = mine_of(&h);
    h.runner.finish_held(a, WATCH_UNCERTAIN);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let path = record_path(&h, a);
    h.service.take().unwrap().stop();
    // The record and the lock as a service that wrote no id left them.
    let old = whole_line(a, "ada");
    let text = std::fs::read_to_string(&path).unwrap();
    let id = format!(" svc={}", mine.service);
    assert!(text.contains(&id), "{text}");
    std::fs::write(&path, text.replace(&id, "")).unwrap();
    h.slots.state.lock().unwrap().held[0] = Some(old.clone());
    h.serve();
    assert!(a.0 < mine_of(&h).issued_below);
    assert_eq!(meta(&h, a).lock_line.as_deref(), Some(old.as_str()));

    let shown = console(&h, "held\n");
    assert!(!shown.contains("another holder's lock"), "{shown}");
    assert!(!shown.contains("which has no record"), "{shown}");
    let out = reconcile_attest(&h, a);
    assert!(out.contains(&format!("{a}: released its lock")), "{out}");
    assert_eq!(h.slots.state.lock().unwrap().held[0], None);
    assert!(h.slots.state.lock().unwrap().releases.contains(&old));
    assert!(meta(&h, a).lock_released_at.is_some());
}

#[test]
fn a_lock_with_this_services_id_and_no_record_is_its_own_lost_claim_whatever_its_number() {
    let mut h = counted_whole();
    let mine = mine_of(&h);
    let x = RunId(mine.issued_below + 100);
    let line = own_line(x, "ada", mine.service);
    h.service.take().unwrap().stop();
    h.slots.state.lock().unwrap().held[0] = Some(line.clone());
    h.serve();
    assert_eq!(mine_of(&h).service, mine.service, "the id is read back");

    let named = format!(
        "{} is held by a line naming {x} (ada), which has no record: reconcile {x} attest frees it",
        super::admission_tests::slot_path(0).display()
    );
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert!(
        started.iter().any(|line| line.contains(&named)),
        "{started:?}"
    );
    let shown = console(&h, "held\n");
    assert!(shown.contains(&named), "{shown}");
    assert!(!shown.contains("another holder's lock"), "{shown}");
    // It is lost, not busy: with the other slot lost too, every submit is refused.
    h.slots.state.lock().unwrap().held[1] = Some(own_line(RunId(x.0 + 1), "bo", mine.service));
    assert_eq!(refusal_at(&h, unix_now()), Some(ALL_SLOTS_LOST));
    h.slots.state.lock().unwrap().held[1] = None;

    let out = reconcile_attest(&h, x);
    assert!(
        out.contains(&format!("{x}: released its lock on your word")),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().held[0], None);
    assert!(h.slots.state.lock().unwrap().releases.contains(&line));
}

#[test]
fn a_start_moves_the_counter_past_a_lock_carrying_this_services_id() {
    let mut h = counted_whole();
    let mine = mine_of(&h);
    let x = RunId(mine.issued_below + 100);
    h.service.take().unwrap().stop();
    h.slots.state.lock().unwrap().held[0] = Some(own_line(x, "ada", mine.service));
    h.serve();
    assert_eq!(
        mine_of(&h).issued_below,
        x.0 + 1,
        "the counter goes past the lock's number"
    );
    let b = h.submit("bo", "k1");
    assert!(b.0 > x.0, "{b} is not past {x}");
    assert_eq!(h.wait_starts(1), vec![b], "bo's run takes the other slot");
    h.runner.finish(b);
}

#[test]
fn a_start_keeps_its_counter_below_a_lock_of_this_services_id_far_above_it() {
    let mut h = counted_whole();
    let service = mine_of(&h).service;
    let mut last = None;
    for (round, far) in [Some(u64::MAX), Some(u64::MAX - 1), None]
        .into_iter()
        .enumerate()
    {
        let before = mine_of(&h).issued_below;
        let x = RunId(far.unwrap_or(before + PASS_MAX + 1));
        h.service.take().unwrap().stop();
        h.slots.state.lock().unwrap().held[0] = Some(own_line(x, "ada", service));
        h.serve();
        assert_eq!(mine_of(&h).issued_below, before, "{x}: the counter stays");
        let slot = super::admission_tests::slot_path(0);
        let named = format!(
            "heavy: the lock {} carries this service's id and names run {x}, more than {PASS_MAX} \
             above the counter {before}",
            slot.display()
        );
        let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
        assert!(
            started.iter().any(|line| line.starts_with(&named)),
            "{started:?}"
        );
        let no_record = format!("which has no record: reconcile {x} attest frees it");
        assert!(
            started.iter().any(|line| line.contains(&no_record)),
            "{started:?}"
        );
        let audited = events(&h, "own-lock-far-above");
        assert!(
            audited.iter().any(|row| row["id"] == x.to_string()
                && row["issued_below"] == before
                && row["path"] == slot.display().to_string()),
            "{audited:?}"
        );
        // A submit still gets a number and runs in the other slot. The store's own test proves
        // the take passes over the lock's number.
        let b = h.submit("bo", &format!("k{round}"));
        assert!(b.0 >= before, "{b}");
        until("bo's start", || h.runner.starts().contains(&b));
        h.runner.finish(b);
        assert!(matches!(h.wait("bo", b), Reply::End { .. }));
        last = Some((x, own_line(x, "ada", service)));
    }
    // The lock stays this service's claim with no record, which the attested reconcile frees.
    let (x, line) = last.unwrap();
    let out = reconcile_attest(&h, x);
    assert!(
        out.contains(&format!("{x}: released its lock on your word")),
        "{out}"
    );
    assert_eq!(h.slots.state.lock().unwrap().held[0], None);
    assert!(h.slots.state.lock().unwrap().releases.contains(&line));
}

#[test]
fn one_start_moves_the_counter_past_a_near_lock_of_its_id_and_not_to_a_far_one() {
    let mut h = counted_whole();
    let mine = mine_of(&h);
    let base = mine.issued_below;
    let near = RunId(base + PASS_MAX);
    let far = RunId(base + PASS_MAX + 1);
    h.service.take().unwrap().stop();
    h.slots.state.lock().unwrap().held = [
        Some(own_line(near, "ada", mine.service)),
        Some(own_line(far, "bo", mine.service)),
    ];
    h.serve();
    assert_eq!(
        mine_of(&h).issued_below,
        near.0 + 1,
        "the near lock moves the counter past it, and the far one moves it no further"
    );
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    let far_named = format!(
        "heavy: the lock {} carries this service's id and names run {far}, more than {PASS_MAX} \
         above the counter {base}, more than this store can have given out: the counter does not \
         move to it and no new run is given that number",
        slot_path(1).display()
    );
    assert!(
        started.iter().any(|line| line.starts_with(&far_named)),
        "{started:?}"
    );
    let near_far = format!("names run {near}, more than {PASS_MAX} above");
    assert!(
        !started.iter().any(|line| line.contains(&near_far)),
        "{started:?}"
    );

    // With the near lock freed, a new run takes its slot and passes over the far lock's number,
    // which is the counter's now.
    let out = reconcile_attest(&h, near);
    assert!(
        out.contains(&format!("{near}: released its lock on your word")),
        "{out}"
    );
    let c = h.submit("cy", "k1");
    assert_eq!(c, RunId(far.0 + 1));
    assert_eq!(h.wait_starts(1), vec![c]);
    h.runner.finish(c);
    assert!(matches!(h.wait("cy", c), Reply::End { .. }));
    assert_eq!(mine_of(&h).issued_below, far.0 + 2);
}

#[test]
fn a_lock_of_this_services_id_written_after_the_start_never_shares_its_number_with_a_new_run() {
    let h = counted_whole();
    let mine = mine_of(&h);
    // The number the next take would give, named by a line no take of this service wrote.
    let x = RunId(mine.issued_below);
    let line = own_line(x, "ada", mine.service);
    h.slots.state.lock().unwrap().held[0] = Some(line.clone());
    let b = h.submit("bo", "k1");
    assert_eq!(b, RunId(x.0 + 1), "the take passes over the lock's number");
    assert_eq!(h.wait_starts(1), vec![b], "bo's run takes the other slot");
    h.runner.finish(b);
    assert!(matches!(h.wait("bo", b), Reply::End { .. }));

    // The lock stays this service's claim with no record, and only it names its run.
    let held = console(&h, "held\n");
    let no_record = format!("which has no record: reconcile {x} attest frees it");
    assert!(held.contains(&no_record), "{held}");
    let out = reconcile_attest(&h, x);
    assert!(
        out.contains(&format!("{x}: released its lock on your word")),
        "{out}"
    );
    assert!(!out.contains("slot locks name it"), "{out}");
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.held, [None, None]);
    assert!(slots.releases.contains(&line), "{:?}", slots.releases);
}

#[test]
fn the_attested_reconciles_refusal_names_the_folder_that_stopped_the_search() {
    // Every take fails part way and its cleanup cannot remove the folder it made.
    let ops = LockOps {
        write: write_half_then_fail,
        remove_dir: refuse_remove_dir,
        ..LockOps::SYSTEM
    };
    let (h, locks) = start_with(&["ada", "bo"], ops, GateClock::SYSTEM);
    let recorded_dir = locks.join(LOCK_DIRS[0]);
    let other = locks.join(LOCK_DIRS[1]);
    let a = h.submit("ada", "k1");
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Cancelled,
            ..
        }
    ));
    let recorded = meta(&h, a);
    assert_eq!(recorded.slot.as_ref(), Some(&recorded_dir), "{recorded:?}");
    assert!(recorded.lock_line.is_none(), "{recorded:?}");
    // The recorded folder goes by hand, and another folder stands with no holder file.
    std::fs::remove_dir(&recorded_dir).unwrap();
    std::fs::create_dir(&other).unwrap();

    let out = reconcile_attest(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(
        out.contains(&format!(
            "the lock folder {} stands with no holder file",
            other.display()
        )),
        "{out}"
    );
    let other_name = folder_name(&other);
    assert!(
        out.contains(&format!(
            "`free-lock {other_name} attest` at this service's console frees it on your word"
        )),
        "{out}"
    );
    let recorded_name = folder_name(&recorded_dir);
    assert!(
        !out.contains(&format!("free-lock {recorded_name} ")),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_none());

    std::fs::remove_dir(&other).unwrap();
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free on your word"
        )),
        "{out}"
    );
}

#[test]
fn the_attested_reconciles_refusal_points_to_held_when_the_search_names_no_folder() {
    let mut h = Harness::start(&["ada", "bo"]);
    h.slots.state.lock().unwrap().panic_take_once = true;
    let a = h.submit("ada", "k1");
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let recorded = meta(&h, a);
    assert!(
        recorded.slot.is_none() && recorded.lock_line.is_none() && recorded.lock_open(),
        "{recorded:?}"
    );
    h.restart();

    h.slots.state.lock().unwrap().find_fails = true;
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains("cannot read /fake-slot-0: made-up read error")
            && out.contains(
                "that error names no lock folder, so read `held` at this service's console, \
                 which lists every lock folder that stands and its way out"
            )
            && !out.contains("<that folder's name>"),
        "{out}"
    );
    // With no folder named, `held` is the only way out the refusal names. The console's banner
    // lists its commands, so only the refusal's own words are read.
    let refusal = out.split("refused, nothing changed").nth(1).unwrap();
    assert!(
        !refusal.contains("free-lock") && !refusal.contains("by hand"),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_none());

    h.slots.state.lock().unwrap().find_fails = false;
    let out = reconcile_attest(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free on your word"
        )),
        "{out}"
    );
}

#[test]
fn a_strict_job_waits_on_a_lock_with_this_services_id_and_no_record_until_it_is_freed() {
    let h = job_harness(exits_3, false);
    let mine = mine_of(&h);
    let x = RunId(mine.issued_below + 100);
    let line = own_line(x, "ada", mine.service);
    h.slots.state.lock().unwrap().held[0] = Some(line.clone());
    let job = accepted(&h, "k1");
    let waits_on = format!("slot locks name runs {x} that have no record");
    until("the job's wait on the lock", || {
        job_waits(&h) && active(&h).is_some_and(|held| held.detail().contains(&waits_on))
    });

    // The way out: the attested reconcile frees the lock, and the job starts at the next look.
    let out = reconcile_attest(&h, x);
    assert!(
        out.contains(&format!("{x}: released its lock on your word")),
        "{out}"
    );
    {
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        shared.start_pending_job(&mut inner);
    }
    assert!(
        matches!(h.wait(ORCH, job), Reply::End { code: Some(3), .. }),
        "the job starts and runs to its own exit"
    );
    assert!(h.slots.state.lock().unwrap().releases.contains(&line));
}

#[test]
fn a_reconcile_of_a_run_with_a_record_never_frees_another_services_lock_of_its_number() {
    let h = counted_whole();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = h.slots.state.lock().unwrap().held[0].clone().unwrap();
    let foreign = foreign_line(a, "ada");
    h.slots.state.lock().unwrap().held[1] = Some(foreign.clone());
    h.runner.finish_held(a, WATCH_UNCERTAIN);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));

    // Its record names its slot and its exact line: only those are released.
    let out = reconcile_attest(&h, a);
    assert!(out.contains(&format!("{a}: released its lock")), "{out}");
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.held[0], None);
    assert_eq!(slots.held[1].as_deref(), Some(foreign.as_str()));
    assert!(slots.releases.contains(&line), "{:?}", slots.releases);
    assert!(!slots.releases.contains(&foreign), "{:?}", slots.releases);
}

#[test]
fn a_run_found_admitting_with_no_line_recorded_never_takes_another_services_line_as_its_own() {
    let mut h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = cut_off_admitting(&mut h, AT_LOCK_LINE);
    assert!(meta(&h, a).lock_line.is_none());
    let mine = mine_of(&h);
    assert_eq!(a_line, own_line(a, "ada", mine.service));
    // Its own lock went, and another service's line names its number in that slot.
    let foreign = foreign_line(a, "ada");
    h.slots.state.lock().unwrap().held[0] = Some(foreign.clone());

    // The search skips the other service's line, so the run holds no lock: only its record is
    // freed, and the other service's lock stays.
    let out = reconcile(&h, a);
    assert!(!out.contains("refused, nothing changed"), "{out}");
    assert!(meta(&h, a).lock_released_at.is_some());
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.held[0].as_deref(), Some(foreign.as_str()));
    assert!(!slots.releases.contains(&foreign), "{:?}", slots.releases);
}

/// The harness with its two slots counted and listed, the waiting limit at [`LIMIT`] and the tick
/// off.
fn listed() -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo", "cy"]);
    h.config.waiting_limit_secs = LIMIT;
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.counted = true;
        slots.listed = true;
    }
    h.serve();
    h
}

/// Both slots held by another run service's locks, their holder files modified at `modified`.
fn others_fill_the_slots(h: &Harness, modified: Option<u64>) {
    let mut slots = h.slots.state.lock().unwrap();
    slots.held = [
        Some(foreign_line(RunId(900), "cy")),
        Some(foreign_line(RunId(901), "cy")),
    ];
    slots.modified = [modified; 2];
}

/// A folder a listing finds standing at `slot`, beside the held slots.
fn standing_at(slot: PathBuf, holder: HolderRead, modified: Option<u64>) -> Standing {
    Standing {
        slot,
        holder,
        modified,
        old_route: None,
    }
}

/// Two looks at the queue's head at unix second `now`, under one hold of the service's lock, as
/// the scheduler makes them, and what each came to.
fn head_looks_at(h: &Harness, now: u64) -> [&'static str; 2] {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    let mut look = || match shared.head_to_read_at(&mut inner, now) {
        Head::Read(_) => "read",
        Head::Idle => "idle",
        Head::Next => "next",
    };
    [look(), look()]
}

fn other_episodes(h: &Harness) -> Vec<Value> {
    events(h, "other-locks-past-limit")
}

/// The first sighting the service keeps of the folder of slot `i` with `line`.
fn other_sighting(h: &Harness, i: usize, line: &str) -> Option<u64> {
    let inner = h.service.as_ref().unwrap().shared.lock();
    inner
        .others_seen
        .get(&(slot_path(i), Some(line.to_string())))
        .copied()
}

/// The `held` line of the folder of slot `i`, if one names its clock.
fn clock_line(h: &Harness, i: usize) -> Option<String> {
    let named = format!("{} stands ", slot_path(i).display());
    let held = h.service.as_ref().unwrap().shared.held_lines();
    held.into_iter().find(|line| line.starts_with(&named))
}

/// Ada's run, ended with its slot kept for `no-eof` while the tick is off, so its claim is lost.
fn one_lost_claim(h: &Harness) -> RunId {
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish_held(a, NO_EOF);
    until("the kept end", || meta(h, a).state.is_finished());
    a
}

#[test]
fn other_locks_in_every_slot_keep_the_head_queued_to_a_second_before_the_limit_then_end_it() {
    let h = listed();
    // On the service's own clock the locks are a minute short of the limit, so its own head
    // looks keep the run queued.
    let t0 = unix_now() - LIMIT + MARGIN;
    others_fill_the_slots(&h, Some(t0));
    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued);

    assert_eq!(head_looks_at(&h, t0 + LIMIT - 1), ["idle", "idle"]);
    assert_eq!(
        meta(&h, c).state,
        State::Queued,
        "a second before the limit"
    );
    assert!(other_episodes(&h).is_empty());
    assert_eq!(
        head_looks_at(&h, t0 + LIMIT),
        ["idle", "next"],
        "the first look at the limit starts the episode and the next ends the head"
    );
    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(OTHERS_PAST_LIMIT));
        }
        other => panic!("not an end: {other:?}"),
    }
    let refused: Vec<Value> = events(&h, "dispatch-refused")
        .into_iter()
        .filter(|line| line["id"] == c.to_string())
        .collect();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["reason"], OTHERS_PAST_LIMIT);
    let told = other_episodes(&h);
    assert_eq!(told.len(), 1, "{told:?}");
    let folders = json!([
        slot_path(0).display().to_string(),
        slot_path(1).display().to_string()
    ]);
    assert_eq!(told[0]["folders"], folders);
    assert_eq!(told[0]["slots"], 2);
    assert_eq!(told[0]["lost"], json!([]));
    assert_eq!(told[0]["old_route"], false);
    assert!(h.runner.starts().is_empty(), "nothing started");
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.held[0], Some(foreign_line(RunId(900), "cy")));
    assert_eq!(slots.held[1], Some(foreign_line(RunId(901), "cy")));
    assert!(slots.releases.is_empty(), "the limit frees nothing");
}

#[test]
fn other_locks_past_the_limit_end_the_head_while_a_floor_holds_first() {
    let h = listed();
    let t0 = unix_now() - LIMIT + MARGIN;
    others_fill_the_slots(&h, Some(t0));
    // The hold on `disk` is its floor, read before the slots are counted.
    h.slots.state.lock().unwrap().hold = Some(DISK_FLOOR.into());
    let c = h.submit("cy", "k1");
    assert_eq!(head_looks_at(&h, t0 + LIMIT - 1), ["idle", "idle"]);
    assert_eq!(head_looks_at(&h, t0 + LIMIT), ["idle", "next"]);
    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(OTHERS_PAST_LIMIT));
        }
        other => panic!("not an end: {other:?}"),
    }
    assert_eq!(other_episodes(&h).len(), 1);
    assert!(h.runner.starts().is_empty(), "nothing started");
}

#[test]
fn other_locks_past_the_limit_keep_the_head_queued_while_a_hold_other_than_a_floor_holds_first() {
    let h = listed();
    let t0 = unix_now() - LIMIT + MARGIN;
    others_fill_the_slots(&h, Some(t0));
    h.slots.state.lock().unwrap().hold = Some(GATE_MARKER_HOLD.into());
    let c = h.submit("cy", "k1");
    assert_eq!(head_looks_at(&h, t0 + LIMIT), ["idle", "idle"]);
    assert_eq!(meta(&h, c).state, State::Queued);
    assert!(other_episodes(&h).is_empty());
    assert!(h.runner.starts().is_empty(), "nothing started");
}

#[test]
fn other_holders_locks_end_the_head_at_the_limit_while_a_run_of_this_service_is_live() {
    let h = listed();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let t0 = unix_now() - LIMIT + MARGIN;
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[1] = Some(foreign_line(RunId(901), "cy"));
        slots.modified[1] = Some(t0);
        // A lock of another service in a slot name above this service's count.
        slots.extra = vec![standing_at(
            slot_path(2),
            HolderRead::Line(foreign_line(RunId(902), "cy")),
            Some(t0),
        )];
    }
    let c = h.submit("cy", "k1");
    assert_eq!(meta(&h, c).state, State::Queued);
    assert_eq!(head_looks_at(&h, t0 + LIMIT - 1), ["idle", "idle"]);
    assert_eq!(head_looks_at(&h, t0 + LIMIT), ["idle", "next"]);
    match h.wait("cy", c) {
        Reply::End { reason, .. } => assert_eq!(reason.as_deref(), Some(OTHERS_PAST_LIMIT)),
        other => panic!("not an end: {other:?}"),
    }
    assert!(
        h.service.as_ref().unwrap().shared.lock().live.contains(&a),
        "ada's run is still live"
    );
    assert_eq!(h.runner.starts(), vec![a]);
    h.runner.finish(a);
}

#[test]
fn a_lock_with_another_services_id_counts_lost_at_the_limit() {
    let h = listed();
    let t0 = unix_now();
    others_fill_the_slots(&h, Some(t0));
    assert_eq!(refusal_at(&h, t0 + LIMIT - 1), None);
    assert_eq!(refusal_at(&h, t0 + LIMIT), Some(OTHERS_PAST_LIMIT));
    let shown = clock_line(&h, 0).expect("held names its clock");
    assert!(
        shown.contains("stands with a line that names r900 (cy)")
            && shown.contains("with the run service id svc=0a1b2c3d")
            && shown.contains(&format!(
                "its clock started at unix second {t0}, from its holder file's modified time"
            ))
            && shown.contains(&format!("s of the {LIMIT}s waiting limit"))
            && shown.contains("within the limit, so it counts as a busy slot only")
            && shown.contains(&format!(
                "remove the lock folder {} by hand",
                slot_path(0).display()
            )),
        "{shown}"
    );
}

#[test]
fn a_line_with_no_id_this_store_never_gave_out_counts_lost_at_the_limit() {
    let h = listed();
    let t0 = unix_now();
    others_fill_the_slots(&h, Some(t0));
    let line = whole_line(RunId(500), "cy");
    assert!(
        !mine_of(&h).owns(RunId(500), None),
        "a number never given out"
    );
    h.slots.state.lock().unwrap().held[1] = Some(line);
    assert_eq!(refusal_at(&h, t0 + LIMIT - 1), None);
    assert_eq!(refusal_at(&h, t0 + LIMIT), Some(OTHERS_PAST_LIMIT));
    let shown = clock_line(&h, 1).expect("held names its clock");
    assert!(
        shown.contains("names r500 (cy) with no service id"),
        "{shown}"
    );
}

/// Slot 0 held by another service's lock modified at `t0`, and slot 1 a folder with no line
/// that `holder` says, with no readable time, while the slots say both are busy.
fn no_line_beside_another(holder: HolderRead) -> (Harness, u64) {
    let h = listed();
    let t0 = unix_now();
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(foreign_line(RunId(900), "cy"));
        slots.modified[0] = Some(t0);
        slots.extra = vec![standing_at(slot_path(1), holder, None)];
        slots.hold = Some(all_busy(2).reason);
    }
    (h, t0)
}

#[test]
fn a_folder_with_no_holder_file_counts_lost_one_limit_after_its_first_sighting() {
    let (h, t0) = no_line_beside_another(HolderRead::NoHolder);
    assert_eq!(refusal_at(&h, t0), None, "the first sighting");
    assert_eq!(refusal_at(&h, t0 + LIMIT - 1), None);
    assert_eq!(refusal_at(&h, t0 + LIMIT), Some(OTHERS_PAST_LIMIT));
    let shown = clock_line(&h, 1).expect("held names its clock");
    assert!(
        shown.contains("stands with no holder file")
            && shown.contains(&format!(
                "its clock started at unix second {t0}, from this service's first sighting of it"
            )),
        "{shown}"
    );
}

#[test]
fn a_folder_whose_holder_file_cannot_be_read_counts_lost_one_limit_after_its_first_sighting() {
    let why = "cannot read /fake-slot-1/holder: made-up read error";
    let (h, t0) = no_line_beside_another(HolderRead::Unreadable(why.to_string()));
    assert_eq!(refusal_at(&h, t0), None, "the first sighting");
    assert_eq!(refusal_at(&h, t0 + LIMIT - 1), None);
    assert_eq!(refusal_at(&h, t0 + LIMIT), Some(OTHERS_PAST_LIMIT));
    let shown = clock_line(&h, 1).expect("held names its clock");
    assert!(
        shown.contains(&format!("with a holder file that cannot be read ({why})")),
        "{shown}"
    );
}

#[test]
fn lost_claims_and_other_locks_past_the_limit_refuse_together_and_a_free_slot_refuses_nothing() {
    let h = listed();
    let a = one_lost_claim(&h);
    let t0 = unix_now();
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[1] = Some(foreign_line(RunId(901), "cy"));
        slots.modified[1] = Some(t0);
    }
    assert_eq!(
        refusal_at(&h, t0 + LIMIT - 1),
        None,
        "one lost claim and one lock below the limit"
    );
    assert_eq!(refusal_at(&h, t0 + LIMIT), Some(OTHERS_PAST_LIMIT));
    let told = other_episodes(&h);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["lost"], ids(&[a]));
    assert_eq!(
        told[0]["folders"],
        json!([slot_path(1).display().to_string()])
    );
    assert!(episodes(&h).is_empty(), "not every slot is a lost claim");
    // The other lock moves to a slot name above the count, so one slot is free.
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[1] = None;
        slots.extra = vec![standing_at(
            slot_path(2),
            HolderRead::Line(foreign_line(RunId(901), "cy")),
            Some(t0),
        )];
    }
    assert_eq!(
        refusal_at(&h, t0 + LIMIT),
        None,
        "a free slot refuses nothing"
    );
    let shared = &h.service.as_ref().unwrap().shared;
    assert!(shared.lock().others_lost.is_none(), "the episode lifted");
    assert_eq!(other_episodes(&h).len(), 1, "one audit line per episode");
}

#[test]
fn an_own_claim_whose_recorded_line_carries_another_id_is_counted_once() {
    let h = listed();
    let a = one_lost_claim(&h);
    // Its record keeps its own take's bytes, here with another id, as after a lost id file.
    let line = foreign_line(a, "ada");
    let mut record = meta(&h, a);
    record.lock_line = Some(line.clone());
    {
        let service = h.service.as_ref().unwrap();
        service.shared.lock().store.plant_meta(&record).unwrap();
    }
    let now = unix_now();
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(line);
        slots.modified[0] = Some(0);
        slots.held[1] = Some(foreign_line(RunId(901), "cy"));
        slots.modified[1] = Some(now);
    }
    assert_eq!(
        refusal_at(&h, now),
        None,
        "the lost claim and one lock within the limit fall short of two"
    );
    assert_eq!(
        clock_line(&h, 0),
        None,
        "its folder is its claim's, never also another's"
    );
    assert!(clock_line(&h, 1).is_some());
}

#[test]
fn an_own_claims_folder_left_with_no_holder_file_is_counted_once() {
    let h = listed();
    let a = one_lost_claim(&h);
    let t0 = unix_now();
    {
        let mut slots = h.slots.state.lock().unwrap();
        // A release cut off half way: its holder file went, and its folder stands.
        slots.held[0] = None;
        slots.extra = vec![standing_at(slot_path(0), HolderRead::NoHolder, None)];
        slots.holds_fails = true;
        slots.hold = Some(all_busy(2).reason);
    }
    assert_eq!(refusal_at(&h, t0), None, "the first read");
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[1] = Some(foreign_line(RunId(901), "cy"));
        slots.modified[1] = Some(t0 + LIMIT);
    }
    assert_eq!(
        refusal_at(&h, t0 + LIMIT),
        None,
        "the lost claim and one lock within the limit fall short of two"
    );
    assert_eq!(
        clock_line(&h, 0),
        None,
        "its folder is its claim's, never also another's"
    );
    assert!(clock_line(&h, 1).is_some());
    assert_eq!(refusal_at(&h, t0 + 2 * LIMIT), Some(OTHERS_PAST_LIMIT));
    let told = other_episodes(&h);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["lost"], ids(&[a]));
    assert_eq!(
        told[0]["folders"],
        json!([slot_path(1).display().to_string()])
    );
}

#[test]
fn a_claim_that_names_only_its_slot_never_hides_another_holders_lock_there() {
    let h = listed();
    let a = one_lost_claim(&h);
    let mut record = meta(&h, a);
    assert_eq!(record.slot, Some(slot_path(0)));
    record.lock_line = None;
    {
        let service = h.service.as_ref().unwrap();
        service.shared.lock().store.plant_meta(&record).unwrap();
    }
    let t0 = unix_now();
    others_fill_the_slots(&h, Some(t0));
    assert_eq!(refusal_at(&h, t0 + LIMIT - 1), None);
    assert_eq!(refusal_at(&h, t0 + LIMIT), Some(OTHERS_PAST_LIMIT));
    assert!(
        clock_line(&h, 0).is_some(),
        "another holder's lock in the claim's slot"
    );
}

#[test]
fn a_read_that_misses_a_lock_keeps_the_episode_and_tells_it_once() {
    let h = listed();
    let t0 = unix_now();
    others_fill_the_slots(&h, Some(t0));
    assert_eq!(refusal_at(&h, t0 + LIMIT), Some(OTHERS_PAST_LIMIT));
    h.slots.state.lock().unwrap().list_fails = true;
    assert_eq!(
        refusal_at(&h, t0 + LIMIT + 1),
        Some(OTHERS_PAST_LIMIT),
        "a failed read keeps the episode"
    );
    h.slots.state.lock().unwrap().list_fails = false;
    assert_eq!(refusal_at(&h, t0 + LIMIT + 2), Some(OTHERS_PAST_LIMIT));
    assert_eq!(other_episodes(&h).len(), 1, "one audit line per episode");
    h.slots.state.lock().unwrap().held[1] = None;
    assert_eq!(
        refusal_at(&h, t0 + LIMIT + 3),
        None,
        "a whole read with a folder gone lifts it"
    );
    let shared = &h.service.as_ref().unwrap().shared;
    assert!(shared.lock().others_lost.is_none(), "the episode lifted");
}

#[test]
fn a_new_line_restarts_a_locks_clock_a_touched_file_does_not_and_a_failed_read_keeps_it() {
    let h = listed();
    let t0 = unix_now();
    let first = foreign_line(RunId(900), "cy");
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held = [Some(first.clone()), Some(foreign_line(RunId(901), "cy"))];
        slots.modified = [None, Some(0)];
    }
    assert_eq!(refusal_at(&h, t0), None, "the first sighting");
    assert_eq!(other_sighting(&h, 0, &first), Some(t0));
    // A read that cannot read every name keeps the sighting.
    h.slots.state.lock().unwrap().list_fails = true;
    assert_eq!(refusal_at(&h, t0 + 5), None);
    assert_eq!(other_sighting(&h, 0, &first), Some(t0));
    h.slots.state.lock().unwrap().list_fails = false;
    // A holder file touched since does not move the clock.
    h.slots.state.lock().unwrap().modified[0] = Some(t0 + LIMIT - 1);
    assert_eq!(refusal_at(&h, t0 + LIMIT - 1), None);
    assert_eq!(refusal_at(&h, t0 + LIMIT), Some(OTHERS_PAST_LIMIT));
    // A new take writes a new token: a new line, with its own clock.
    let second = "cy run=r900 svc=0a1b2c3d pid=1 token=0000000000000002\n".to_string();
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.held[0] = Some(second.clone());
        slots.modified[0] = None;
    }
    assert_eq!(
        refusal_at(&h, t0 + LIMIT),
        None,
        "the new line starts its own clock"
    );
    assert_eq!(
        other_sighting(&h, 0, &first),
        None,
        "the old line's sighting goes"
    );
    assert_eq!(other_sighting(&h, 0, &second), Some(t0 + LIMIT));
    assert_eq!(refusal_at(&h, t0 + 2 * LIMIT - 1), None);
    assert_eq!(refusal_at(&h, t0 + 2 * LIMIT), Some(OTHERS_PAST_LIMIT));
}

#[test]
fn a_lock_whose_time_is_in_the_future_or_unreadable_counts_from_its_first_sighting() {
    let h = listed();
    let t0 = unix_now();
    others_fill_the_slots(&h, None);
    h.slots.state.lock().unwrap().modified[0] = Some(t0 + 100 * LIMIT);
    assert_eq!(refusal_at(&h, t0), None, "the first sighting");
    assert_eq!(refusal_at(&h, t0 + LIMIT - 1), None);
    assert_eq!(refusal_at(&h, t0 + LIMIT), Some(OTHERS_PAST_LIMIT));
    for i in [0, 1] {
        let shown = clock_line(&h, i).expect("held names its clock");
        assert!(
            shown.contains(&format!(
                "its clock started at unix second {t0}, from this service's first sighting of it"
            )),
            "{shown}"
        );
    }
}

#[test]
fn a_lock_heavy_run_reads_live_is_not_counted_and_an_ended_one_names_the_old_route() {
    let h = listed();
    others_fill_the_slots(&h, Some(0));
    h.slots.state.lock().unwrap().old_route[1] = Some(OldRouteVerdict::Live);
    assert_eq!(refusal_at(&h, unix_now()), None, "live far past the limit");
    assert_eq!(clock_line(&h, 1), None);
    // Ended: nothing in the service frees it, so it takes the clock; a waiting heavy-run frees
    // it, so the refusal still names the old route.
    h.slots.state.lock().unwrap().old_route[1] = Some(OldRouteVerdict::Ended);
    assert_eq!(refusal_at(&h, unix_now()), Some(OTHERS_PAST_LIMIT));
    let shown = clock_line(&h, 1).expect("held names its clock");
    assert!(
        shown.contains("heavy-run's rule reads its work ended"),
        "{shown}"
    );
    let told = other_episodes(&h);
    assert_eq!(told.len(), 1, "{told:?}");
    assert_eq!(told[0]["old_route"], false);
    // The episode ends when the lock reads live, so the next one is told again.
    h.slots.state.lock().unwrap().old_route[1] = Some(OldRouteVerdict::Live);
    assert_eq!(refusal_at(&h, unix_now()), None);
    let unsure = "its holder line names no process";
    h.slots.state.lock().unwrap().old_route[1] = Some(OldRouteVerdict::Unproven(unsure.into()));
    assert_eq!(refusal_at(&h, unix_now()), Some(OTHERS_PAST_LIMIT_HELD));
    let shown = clock_line(&h, 1).expect("held names its clock");
    assert!(
        shown.contains(&format!(
            "it is one of heavy-run's own lock folders, and heavy-run's rule reads it so: {unsure}"
        )),
        "{shown}"
    );
    let told = other_episodes(&h);
    assert_eq!(told.len(), 2, "{told:?}");
    assert_eq!(told[1]["old_route"], true);
}

#[test]
fn other_locks_past_the_limit_deny_a_submit_and_end_a_queued_head_with_either_fixed_text() {
    let unproven = Some(OldRouteVerdict::Unproven("idle".into()));
    for (old_route, text) in [
        (None, OTHERS_PAST_LIMIT),
        (unproven, OTHERS_PAST_LIMIT_HELD),
    ] {
        let h = counted();
        others_fill_the_slots(&h, Some(0));
        h.slots.state.lock().unwrap().old_route[0] = old_route;
        // Unlisted, the slots count no other holder's lock, so the run queues behind them.
        let c = h.submit("cy", "k1");
        assert_eq!(meta(&h, c).state, State::Queued);
        h.slots.state.lock().unwrap().listed = true;
        match h.wait("cy", c) {
            Reply::End { state, reason, .. } => {
                assert_eq!(state, State::Cancelled);
                assert_eq!(reason.as_deref(), Some(text));
            }
            other => panic!("not an end: {other:?}"),
        }
        assert_eq!(meta(&h, c).reason.as_deref(), Some(text));
        assert_eq!(
            super::requester_text::reason(&meta(&h, c)).as_deref(),
            Some(text),
            "a fixed text shows as stored"
        );
        assert_eq!(denied(&h, "bo", "k1"), text);
        assert_eq!(other_episodes(&h).len(), 1, "one audit line per episode");
        let names_old = text.contains("cargo xtask heavy-run");
        assert_eq!(names_old, text == OTHERS_PAST_LIMIT, "{text}");
        assert!(h.runner.starts().is_empty());
    }
}

/// A file time far in the past, for every holder file the production slots read.
fn ancient(_: &Path) -> std::io::Result<SystemTime> {
    Ok(UNIX_EPOCH + Duration::from_secs(1_000))
}

/// Each file in heavy-run's own lock folders under `locks`, with its bytes and modified time.
fn lock_bytes(locks: &Path) -> Vec<(PathBuf, Vec<u8>, SystemTime)> {
    let mut found = Vec::new();
    for name in LOCK_DIRS {
        for file in std::fs::read_dir(locks.join(name)).unwrap() {
            let file = file.unwrap().path();
            let modified = std::fs::symlink_metadata(&file)
                .unwrap()
                .modified()
                .unwrap();
            found.push((file.clone(), std::fs::read(&file).unwrap(), modified));
        }
    }
    found.sort();
    found
}

#[test]
fn heavy_runs_own_folders_past_the_limit_deny_with_held_alone_and_keep_their_bytes() {
    let clock = GateClock {
        now: SystemTime::now,
        modified: ancient,
    };
    let (h, locks) = start_with(&["ada", "bo", "cy"], LockOps::SYSTEM, clock);
    // Another service's lines whose process is gone, in heavy-run's own lock folders.
    for (n, name) in LOCK_DIRS.iter().enumerate() {
        let dir = locks.join(name);
        std::fs::create_dir(&dir).unwrap();
        let line = format!(
            "{} svc=0a1b2c3d pid=99999999 token=000000000000000{n}\n",
            RunId(900 + n as u64).lock_holder("cy")
        );
        std::fs::write(dir.join(HOLDER_FILE), line).unwrap();
    }
    let before = lock_bytes(&locks);
    assert_eq!(denied(&h, "cy", "k1"), OTHERS_PAST_LIMIT_HELD);
    let held = h.service.as_ref().unwrap().shared.held_lines();
    let first = locks.join(LOCK_DIRS[0]).display().to_string();
    assert!(
        held.iter().any(
            |line| line.starts_with(&format!("{first} stands with a line"))
                && line.contains("past the limit, so it counts as lost for admission")
                && line.contains("it is one of heavy-run's own lock folders")
        ),
        "{held:?}"
    );
    assert!(
        held.iter().any(|line| line.contains("other holders' locks")
            && line.contains("every session's runs are denied until one goes")),
        "{held:?}"
    );
    assert_eq!(
        lock_bytes(&locks),
        before,
        "the limit removes, rewrites and signals nothing"
    );
}

/// A service on the production slots, whose holder files all read as modified at unix second
/// 1,000, with heavy-run's own lock folders, its slots, in take order.
fn free_lock_slots() -> (Harness, Vec<PathBuf>) {
    let clock = GateClock {
        now: SystemTime::now,
        modified: ancient,
    };
    let (h, locks) = start_with(&["ada", "bo", "cy"], LockOps::SYSTEM, clock);
    let dirs = LOCK_DIRS.iter().map(|name| locks.join(name)).collect();
    (h, dirs)
}

/// The pid another run service's lines name in these tests: no process on this host has it, so
/// heavy-run's rule never reads it live, and the stand-in process table gives it only the start
/// time a test plants.
const OTHER_PID: i32 = 99_999_999;

/// Another run service's line naming run `id` of cy, with [`OTHER_PID`].
fn other_service_lock(id: RunId) -> String {
    format!(
        "{} svc=0a1b2c3d pid={OTHER_PID} token=00000000000000ab\n",
        id.lock_holder("cy")
    )
}

/// Makes the lock folder `dir` holding `file` with `text`, or nothing when `file` is `None`.
fn plant_lock(dir: &Path, file: Option<&str>, text: &str) {
    std::fs::create_dir(dir).unwrap();
    if let Some(file) = file {
        std::fs::write(dir.join(file), text).unwrap();
    }
}

/// The last part of the lock folder `dir`, the name `free-lock` takes.
fn folder_name(dir: &Path) -> String {
    dir.file_name().unwrap().to_string_lossy().into_owned()
}

/// What the console wrote for `free-lock <name> attest`, confirmed by typing the name again.
fn free_lock(h: &Harness, dir: &Path) -> String {
    let name = folder_name(dir);
    console(h, &format!("free-lock {name} attest\n{name}\n"))
}

/// The `free-lock` audit lines of one kind (`intent`, `evidence` or `outcome`).
fn free_lock_lines(h: &Harness, kind: &str) -> Vec<Value> {
    events(h, &format!("free-lock-{kind}"))
}

#[test]
fn free_lock_frees_another_services_lock_by_its_folder_and_leaves_a_colliding_record_alone() {
    let (h, dirs) = free_lock_slots();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
    until("the run's release", || {
        meta(&h, a).lock_released_at.is_some()
    });
    let before = meta(&h, a);
    // Another service's dead lock names the same run number this store gave out and released.
    let line = other_service_lock(a);
    plant_lock(&dirs[0], Some(HOLDER_FILE), &line);
    let out = reconcile_attest(&h, a);
    assert!(out.contains("already recorded free"), "{out}");
    assert!(
        dirs[0].is_dir(),
        "a reconcile keyed by the run id cannot reach it"
    );

    let out = free_lock(&h, &dirs[0]);
    let name = folder_name(&dirs[0]);
    assert!(
        out.contains(&format!(
            "{} holds its holder file alone, whose bytes are {line:?}, modified at unix second \
             1000",
            dirs[0].display()
        )) && out.contains("held says: ")
            && out.contains("past the limit, so it counts as lost for admission")
            && out.contains("checks: no live run or claim of this service holds it")
            && out.contains("no process has the pid its line names")
            && out.contains("every pid and time here is read on this host only")
            && out.contains(&format!("type {name} again to free it on your word"))
            && out.contains(&format!(
                "free-lock {name}: freed {} on your word",
                dirs[0].display()
            )),
        "{out}"
    );
    assert!(!dirs[0].exists(), "the folder is gone");
    assert_eq!(meta(&h, a), before, "the colliding record is left alone");

    let intent = free_lock_lines(&h, "intent");
    let evidence = free_lock_lines(&h, "evidence");
    let outcome = free_lock_lines(&h, "outcome");
    assert_eq!((intent.len(), evidence.len(), outcome.len()), (1, 1, 1));
    assert_eq!(intent[0]["folder"], name.as_str());
    assert_eq!(intent[0]["confirmed"], true);
    assert_eq!(intent[0]["by"], "console");
    assert_eq!(evidence[0]["shape"], "holder");
    assert_eq!(evidence[0]["file"], HOLDER_FILE);
    assert_eq!(evidence[0]["bytes"], line.as_str());
    assert_eq!(evidence[0]["modified"], 1000);
    assert!(evidence[0]["folder_id"].is_array(), "{evidence:?}");
    assert_eq!(evidence[0]["unchanged_since_preview"], true);
    assert_eq!(evidence[0]["readings"]["class"], "other");
    assert_eq!(evidence[0]["readings"]["writer"]["pid"], OTHER_PID);
    assert!(
        evidence[0]["readings"]["old_route"]
            .as_str()
            .is_some_and(|read| read.starts_with("unproven: ")),
        "{evidence:?}"
    );
    assert_eq!(outcome[0]["outcome"], "freed");
}

#[test]
fn free_lock_refuses_an_unknown_name_a_gone_folder_a_live_run_a_kept_claim_and_a_live_heavy_run_lock()
 {
    let (h, dirs) = free_lock_slots();
    let refused = |out: &str, name: &str, why: &str| {
        assert!(
            out.contains(&format!("free-lock {name}: refused, nothing changed: "))
                && out.contains(why)
                && !out.contains("again to free it"),
            "{out}"
        );
    };
    let out = console(&h, "free-lock nowhere.lock attest\n");
    refused(&out, "nowhere.lock", "is not one of the lock folders");
    let name = folder_name(&dirs[0]);
    let out = free_lock(&h, &dirs[0]);
    refused(&out, &name, &format!("no lock folder {name} stands"));

    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let out = free_lock(&h, &dirs[0]);
    refused(
        &out,
        &name,
        &format!("is held by {a}, a live run of this service"),
    );
    assert!(dirs[0].join(HOLDER_FILE).is_file());
    h.runner.finish_held(a, GROUP_LIVE);
    until("the kept end", || meta(&h, a).state.is_finished());
    let out = free_lock(&h, &dirs[0]);
    refused(
        &out,
        &name,
        &format!("is held by a claim this service keeps, of run {a}; reconcile {a} frees it"),
    );
    assert!(dirs[0].join(HOLDER_FILE).is_file());

    // Heavy-run's rule reads a line naming this live process live.
    let live = format!("orch pid={}\n", std::process::id());
    plant_lock(&dirs[1], Some(HOLDER_FILE), &live);
    let other = folder_name(&dirs[1]);
    let out = free_lock(&h, &dirs[1]);
    refused(&out, &other, "heavy-run's rule reads its holder live");
    assert_eq!(
        std::fs::read_to_string(dirs[1].join(HOLDER_FILE)).unwrap(),
        live
    );

    let outcome = free_lock_lines(&h, "outcome");
    assert_eq!(outcome.len(), 5, "{outcome:?}");
    assert!(outcome.iter().all(|line| line["outcome"] == "refused"));
    let intent = free_lock_lines(&h, "intent");
    assert!(
        intent.iter().all(|line| line["confirmed"].is_null()),
        "{intent:?}"
    );
    std::fs::remove_file(dirs[1].join(HOLDER_FILE)).unwrap();
    std::fs::remove_dir(&dirs[1]).unwrap();
}

#[test]
fn free_lock_refuses_while_the_lines_writer_runs_and_frees_once_its_pid_started_later() {
    let (h, dirs) = free_lock_slots();
    let line = other_service_lock(RunId(900));
    plant_lock(&dirs[0], Some(HOLDER_FILE), &line);
    let name = folder_name(&dirs[0]);
    // The holder file reads as modified at unix second 1000; a start within that second counts.
    for start in [999_000_000, 1_000_000_000, 1_000_999_999] {
        h.processes
            .state
            .lock()
            .unwrap()
            .starts
            .insert(OTHER_PID, start);
        let out = free_lock(&h, &dirs[0]);
        assert!(
            out.contains("refused, nothing changed")
                && out.contains(&format!(
                    "process {OTHER_PID}, which the line in holder names"
                ))
                && out.contains("so it may be the line's writer and still run")
                && out.contains(&format!("type free-lock {name} attest again")),
            "{start}: {out}"
        );
        assert!(dirs[0].join(HOLDER_FILE).is_file());
    }
    {
        let mut processes = h.processes.state.lock().unwrap();
        processes.starts.remove(&OTHER_PID);
        processes.start_errnos.insert(OTHER_PID, libc::EPERM);
    }
    let out = free_lock(&h, &dirs[0]);
    assert!(
        out.contains("refused, nothing changed") && out.contains("cannot be read (errno"),
        "{out}"
    );
    {
        let mut processes = h.processes.state.lock().unwrap();
        processes.start_errnos.clear();
        processes.starts.insert(OTHER_PID, 1_001_000_000);
    }
    let out = free_lock(&h, &dirs[0]);
    assert!(
        out.contains("started after the file was written, so it is another process")
            && out.contains(&format!("free-lock {name}: freed")),
        "{out}"
    );
    assert!(!dirs[0].exists());
}

#[test]
fn free_lock_frees_the_three_half_made_shapes_and_refuses_any_other_content() {
    let (h, dirs) = free_lock_slots();
    let dir = &dirs[0];
    let name = folder_name(dir);
    let line = other_service_lock(RunId(900));
    let freeing = "holder.freeing-00000000000000ab";
    for (file, shown) in [
        (
            Some(HOLDER_TEMP),
            "holds only holder.part, as a take cut off after it opened that file",
        ),
        (
            Some(freeing),
            "holds only holder.freeing-00000000000000ab, as a free cut off midway",
        ),
        (
            None,
            "holds nothing, as a take cut off between making the folder and opening its file",
        ),
    ] {
        plant_lock(dir, file, &line);
        let out = free_lock(&h, dir);
        assert!(out.contains(shown), "{out}");
        if file.is_some() {
            assert!(out.contains(&format!("whose bytes are {line:?}")), "{out}");
        }
        assert!(out.contains(&format!("free-lock {name}: freed")), "{out}");
        assert!(!dir.exists(), "{file:?}");
    }
    let shapes: Vec<Value> = free_lock_lines(&h, "evidence")
        .iter()
        .map(|line| line["shape"].clone())
        .collect();
    assert_eq!(shapes, [json!("part"), json!("freeing"), json!("empty")]);

    // A holder file beside a temporary file is none of those shapes.
    plant_lock(dir, Some(HOLDER_FILE), &line);
    std::fs::write(dir.join(HOLDER_TEMP), &line).unwrap();
    let out = free_lock(&h, dir);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(&format!("{} holds holder, holder.part;", dir.display()))
            && out.contains("free-lock frees only a folder that holds nothing, or one file alone"),
        "{out}"
    );
    assert!(dir.join(HOLDER_FILE).is_file() && dir.join(HOLDER_TEMP).is_file());
    for file in [HOLDER_FILE, HOLDER_TEMP] {
        std::fs::remove_file(dir.join(file)).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
}

#[test]
fn free_lock_refuses_a_folder_made_again_changed_or_gone_since_its_preview() {
    let (h, dirs) = free_lock_slots();
    let shared = &h.service.as_ref().unwrap().shared;
    let dir = &dirs[0];
    let name = folder_name(dir);
    let line = other_service_lock(RunId(900));
    let aside = dir.with_file_name("set-aside-by-the-test");

    // Made again in its place, with the same bytes: the old folder is kept, so the new one has
    // another folder id.
    plant_lock(dir, Some(HOLDER_FILE), &line);
    let preview = shared.free_lock_preview(&name).expect("a preview");
    std::fs::rename(dir, &aside).unwrap();
    plant_lock(dir, Some(HOLDER_FILE), &line);
    let freed = shared.free_lock(&name, &preview);
    assert!(
        matches!(&freed, FreeLocked::Refused(why) if why.contains("changed since the preview")),
        "{freed:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(),
        line
    );
    assert_eq!(
        std::fs::read_to_string(aside.join(HOLDER_FILE)).unwrap(),
        line
    );
    // The free itself carries the looked-at folder id, so it removes nothing there either.
    let LockLookRead::Found(look) = shared.slots.look(&name) else {
        panic!("the folder stands");
    };
    std::fs::rename(dir, aside.with_file_name("set-aside-again")).unwrap();
    plant_lock(dir, Some(HOLDER_FILE), &line);
    assert_eq!(shared.slots.free_looked(&look), LockFreed::Changed);
    assert_eq!(
        std::fs::read_to_string(dir.join(HOLDER_FILE)).unwrap(),
        line
    );

    // Other bytes since the preview.
    let preview = shared.free_lock_preview(&name).expect("a preview");
    std::fs::write(dir.join(HOLDER_FILE), other_service_lock(RunId(901))).unwrap();
    let freed = shared.free_lock(&name, &preview);
    assert!(
        matches!(&freed, FreeLocked::Refused(why) if why.contains("changed since the preview")),
        "{freed:?}"
    );
    assert!(dir.join(HOLDER_FILE).is_file());

    // Gone since the preview.
    let preview = shared.free_lock_preview(&name).expect("a preview");
    std::fs::remove_file(dir.join(HOLDER_FILE)).unwrap();
    std::fs::remove_dir(dir).unwrap();
    let freed = shared.free_lock(&name, &preview);
    let gone = format!("no lock folder {name} stands");
    assert!(
        matches!(&freed, FreeLocked::Refused(why) if why.contains(&gone)),
        "{freed:?}"
    );
    let outcomes: Vec<Value> = free_lock_lines(&h, "outcome")
        .iter()
        .map(|line| line["outcome"].clone())
        .collect();
    assert_eq!(
        outcomes,
        [json!("changed"), json!("changed"), json!("refused")]
    );
    for kept in [aside.clone(), aside.with_file_name("set-aside-again")] {
        std::fs::remove_file(kept.join(HOLDER_FILE)).unwrap();
        std::fs::remove_dir(&kept).unwrap();
    }
}

#[test]
fn free_lock_not_confirmed_changes_nothing_and_audits_three_lines() {
    let (h, dirs) = free_lock_slots();
    let line = other_service_lock(RunId(900));
    plant_lock(&dirs[0], Some(HOLDER_FILE), &line);
    let name = folder_name(&dirs[0]);
    let out = console(
        &h,
        &format!("free-lock {name} attest\nfable-heavy-2.lock\n"),
    );
    assert!(
        out.contains(&format!("free-lock {name}: not confirmed; nothing changed")),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap(),
        line
    );
    assert_eq!(free_lock_lines(&h, "intent")[0]["confirmed"], false);
    assert_eq!(
        free_lock_lines(&h, "evidence")[0]["read"],
        "no: the operator did not confirm"
    );
    assert_eq!(
        free_lock_lines(&h, "outcome")[0]["outcome"],
        "not-confirmed"
    );
    let out = console(&h, &format!("free-lock {name}\n"));
    assert!(
        out.contains(&format!("type free-lock {name} attest")),
        "{out}"
    );
    std::fs::remove_file(dirs[0].join(HOLDER_FILE)).unwrap();
    std::fs::remove_dir(&dirs[0]).unwrap();
}

#[test]
fn free_lock_and_heavy_runs_own_free_of_one_folder_remove_it_exactly_once() {
    let (h, dirs) = free_lock_slots();
    let shared = &h.service.as_ref().unwrap().shared;
    let dir = &dirs[0];
    let name = folder_name(dir);
    let line = other_service_lock(RunId(900));
    for round in 0..16 {
        plant_lock(dir, Some(HOLDER_FILE), &line);
        let preview = shared.free_lock_preview(&name).expect("a preview");
        let id = crate::heavy_run::folder_id(dir).expect("a folder id");
        let start = std::sync::Barrier::new(2);
        let (by_heavy_run, by_console) = std::thread::scope(|scope| {
            let heavy_run = scope.spawn(|| {
                start.wait();
                crate::heavy_run::free(dir, &line, id)
            });
            start.wait();
            let freed = shared.free_lock(&name, &preview);
            (heavy_run.join().unwrap(), freed)
        });
        let heavy_run_removed = by_heavy_run == crate::heavy_run::Freed::Removed;
        let console_removed = matches!(by_console, FreeLocked::Freed(_));
        assert!(
            heavy_run_removed != console_removed,
            "round {round}: {by_heavy_run:?} and {by_console:?}"
        );
        if heavy_run_removed {
            assert!(
                matches!(&by_console, FreeLocked::Refused(why)
                    if why.contains("stands") || why.contains("changed")),
                "round {round}: {by_console:?}"
            );
        } else {
            assert_eq!(
                by_heavy_run,
                crate::heavy_run::Freed::Changed,
                "round {round}"
            );
        }
        assert!(!dir.exists(), "round {round}");
    }
}

/// The next write of a take on production slots whose ops write by [`write_or_panic`] panics
/// while set.
static PANIC_WRITE: AtomicBool = AtomicBool::new(false);

fn write_or_panic(path: &Path, text: &[u8]) -> std::io::Result<()> {
    if PANIC_WRITE.swap(false, Ordering::SeqCst) {
        panic!("a made-up panic in the take's write");
    }
    (LockOps::SYSTEM.write)(path, text)
}

/// The holder files of these production slots have no modified time that can be read.
fn no_time(_: &Path) -> std::io::Result<SystemTime> {
    Err(std::io::Error::other("a made-up stat error"))
}

#[test]
fn free_lock_previews_an_empty_folder_as_a_take_in_flight_that_may_be_a_claims_lock() {
    let ops = LockOps {
        write: write_or_panic,
        ..LockOps::SYSTEM
    };
    let clock = GateClock {
        now: SystemTime::now,
        modified: ancient,
    };
    let (h, locks) = start_with(&["ada", "bo", "cy"], ops, clock);
    let dirs: Vec<PathBuf> = LOCK_DIRS.iter().map(|name| locks.join(name)).collect();
    // Ada's take panics, so her claim names neither slot nor line.
    PANIC_WRITE.store(true, Ordering::SeqCst);
    let a = h.submit("ada", "k1");
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let recorded = meta(&h, a);
    assert!(
        recorded.slot.is_none() && recorded.lock_line.is_none() && recorded.lock_open(),
        "{recorded:?}"
    );
    // Whatever the take left, the folder now holds nothing, as a take cut off before its file.
    for dir in &dirs {
        if dir.is_dir() {
            for entry in std::fs::read_dir(dir).unwrap() {
                std::fs::remove_file(entry.unwrap().path()).unwrap();
            }
            std::fs::remove_dir(dir).unwrap();
        }
    }
    plant_lock(&dirs[0], None, "");
    let name = folder_name(&dirs[0]);
    let out = free_lock(&h, &dirs[0]);
    assert!(
        out.contains(IN_FLIGHT)
            && out.contains(MAYBE_OWN)
            && out.contains(&format!("free-lock {name}: freed")),
        "{out}"
    );
    let evidence = free_lock_lines(&h, "evidence");
    let readings = &evidence.last().expect("an evidence line")["readings"];
    assert_eq!(readings["class"], "other", "{readings}");
    assert_eq!(readings["maybe_own"], true, "{readings}");
    assert!(readings["writer"]["pid"].is_null(), "{readings}");

    // A line that names a pid is no take in flight, and no claim of no line is its.
    plant_lock(&dirs[0], Some(HOLDER_FILE), &other_service_lock(RunId(900)));
    let out = free_lock(&h, &dirs[0]);
    assert!(
        !out.contains(IN_FLIGHT)
            && !out.contains(MAYBE_OWN)
            && out.contains(&format!("free-lock {name}: freed")),
        "{out}"
    );
    assert!(!dirs[0].exists());
}

#[test]
fn free_lock_audits_a_claims_folder_left_with_only_its_temporary_file_as_claim_half_made() {
    let (h, dirs) = free_lock_slots();
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish_held(a, WATCH_UNCERTAIN);
    until("the kept end", || meta(&h, a).state.is_finished());
    // As a take cut off before its rename: the run's line is in the temporary file only. While
    // its writer, this process, runs, heavy-run's rule reads the line live and the command
    // refuses.
    let line = std::fs::read_to_string(dirs[0].join(HOLDER_FILE)).unwrap();
    let own = format!(" pid={} ", std::process::id());
    assert!(line.contains(&own), "{line}");
    std::fs::write(dirs[0].join(HOLDER_TEMP), &line).unwrap();
    std::fs::remove_file(dirs[0].join(HOLDER_FILE)).unwrap();
    let name = folder_name(&dirs[0]);
    let out = free_lock(&h, &dirs[0]);
    assert!(
        out.contains(&format!("free-lock {name}: refused, nothing changed: "))
            && out.contains("heavy-run's rule reads its holder live")
            && !out.contains("again to free it"),
        "{out}"
    );
    assert_eq!(
        std::fs::read_to_string(dirs[0].join(HOLDER_TEMP)).unwrap(),
        line
    );
    // Found after the service that wrote it is gone: no process has the pid it names.
    let gone = line.replace(&own, &format!(" pid={OTHER_PID} "));
    std::fs::write(dirs[0].join(HOLDER_TEMP), gone).unwrap();
    let out = free_lock(&h, &dirs[0]);
    assert!(
        out.contains(&format!("it is the lock of the claim of run {a}"))
            && !out.contains(IN_FLIGHT)
            && out.contains(&format!("free-lock {name}: freed")),
        "{out}"
    );
    let evidence = free_lock_lines(&h, "evidence");
    let readings = &evidence.last().expect("an evidence line")["readings"];
    assert_eq!(readings["class"], "claim-half-made", "{readings}");
    assert_eq!(readings["claim_run"], a.to_string(), "{readings}");
    assert_eq!(readings["maybe_own"], false, "{readings}");
    assert!(!dirs[0].exists());
}

#[test]
fn free_lock_refuses_while_the_lines_pid_runs_and_its_files_time_cannot_be_read() {
    let clock = GateClock {
        now: SystemTime::now,
        modified: no_time,
    };
    let (h, locks) = start_with(&["ada", "bo", "cy"], LockOps::SYSTEM, clock);
    let dir = locks.join(LOCK_DIRS[0]);
    let name = folder_name(&dir);
    plant_lock(&dir, Some(HOLDER_FILE), &other_service_lock(RunId(900)));
    // A process has the pid the line names; with no file time, it may be the line's writer.
    h.processes
        .state
        .lock()
        .unwrap()
        .starts
        .insert(OTHER_PID, 1_001_000_000);
    let out = free_lock(&h, &dir);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(&format!(
                "process {OTHER_PID}, which the line in holder names, runs, and that file's \
                 modified time cannot be read, so it may be the line's writer"
            ))
            && out.contains(&format!("type free-lock {name} attest again")),
        "{out}"
    );
    assert!(dir.join(HOLDER_FILE).is_file());
    h.processes.state.lock().unwrap().starts.remove(&OTHER_PID);
    let out = free_lock(&h, &dir);
    assert!(
        out.contains("no process has the pid its line names")
            && out.contains(&format!("free-lock {name}: freed")),
        "{out}"
    );
    assert!(!dir.exists());

    // A pid word past what a pid can be names no process this machine can have.
    let huge = format!(
        "{} svc=0a1b2c3d pid=3000000000 token=00000000000000ab\n",
        RunId(901).lock_holder("cy")
    );
    plant_lock(&dir, Some(HOLDER_FILE), &huge);
    let out = free_lock(&h, &dir);
    assert!(
        out.contains("its line names a pid no process on this machine can have")
            && out.contains(&format!("free-lock {name}: freed")),
        "{out}"
    );
    assert!(!dir.exists());

    // So does a pid word of digits that is no pid at all: 0, or one past the u32 range, whose
    // word the evidence keeps.
    for word in ["0", "4294967296"] {
        let text = format!(
            "{} svc=0a1b2c3d pid={word} token=00000000000000ab\n",
            RunId(902).lock_holder("cy")
        );
        plant_lock(&dir, Some(HOLDER_FILE), &text);
        let out = free_lock(&h, &dir);
        assert!(
            out.contains("its line names a pid no process on this machine can have")
                && !out.contains("its line names no process")
                && out.contains(&format!("free-lock {name}: freed")),
            "{word}: {out}"
        );
        let evidence = free_lock_lines(&h, "evidence");
        let writer = &evidence.last().expect("an evidence line")["readings"]["writer"];
        assert_eq!(writer["pid"], word, "{writer}");
        assert!(!dir.exists());
    }
}

#[test]
fn runs_whose_hold_file_a_process_keeps_locked_wait_within_the_limit_and_are_lost_past_it() {
    let h = ticking_with_limit(Some(LIMIT));
    // A process outside each run's group keeps its hold file locked.
    h.processes.state.lock().unwrap().holds = HoldProbe::Held;
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(&h);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish_held(id, NO_EOF);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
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
        &["waiting for 2 restart-left or kept runs to end"],
    );

    // Past the limit both count lost for admission: the queued run ends and submits are refused.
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
    assert!(
        meta(&h, a).lock_released_at.is_none(),
        "the limit frees nothing"
    );

    // The holder ends: the tick frees both slots, and the refusal lifts.
    h.processes.state.lock().unwrap().holds = HoldProbe::Free;
    until("the tick frees the slots", || {
        meta(&h, a).lock_released_at.is_some() && meta(&h, b).lock_released_at.is_some()
    });
    let d = h.submit("cy", "k3");
    assert_eq!(h.wait_starts(3), vec![a, b, d], "a freed slot admits it");
    h.runner.finish(d);
}

#[test]
fn runs_whose_hold_probe_fails_count_lost_until_a_tick_reads_it_and_frees_them() {
    let h = counted_ticking();
    let why = "cannot ask for the lock on the run's hold file: Too many open files (os error 24)";
    h.processes.state.lock().unwrap().holds = HoldProbe::Fails(why.to_string());
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let (a, b) = two_running(&h);
    for (holder, id) in [("ada", a), ("bo", b)] {
        h.runner.finish_held(id, NO_EOF);
        assert!(matches!(h.wait(holder, id), Reply::End { .. }));
    }
    assert_eq!(denied(&h, "cy", "k1"), ALL_SLOTS_LOST);
    assert!(meta(&h, a).lock_released_at.is_none());

    // The cause passes: a tick reads each hold file again and frees both.
    h.processes.state.lock().unwrap().holds = HoldProbe::Free;
    until("the tick frees the slots", || {
        meta(&h, a).lock_released_at.is_some() && meta(&h, b).lock_released_at.is_some()
    });
    let c = h.submit("cy", "k2");
    assert_eq!(h.wait_starts(3), vec![a, b, c], "a freed slot admits it");
    h.runner.finish(c);
}
