//! The console's reconcile of a run a restart found live, over the admission tests' harness and
//! its stand-in process table: the run keeps its slot while its child lives or its group lists a
//! member; once the group lists empty and no process has the child's pid with its start time, a
//! reconcile typed twice frees the lock and the next run takes that slot, and a wrong second
//! typing changes nothing; a run whose spawn was never recorded is freed only by the attested
//! form; the attested form refuses while the child lives, while the group lists members whose
//! leader is not a new process, and while the group cannot be read whole, and frees once the
//! group's number went to a new process; a replacement lock on the slot is never removed; a
//! run found admitting started nothing and is freed by the plain form, its lock found by a search
//! when its record names none, or recorded free when no lock carries its line; a recorded lock
//! line not in the run's holder form is refused; and while a process outside the run's group
//! holds its output file, while that file was replaced at its path, or while its output has no
//! identity file beside it, the plain form refuses and the attested form frees.

use super::admission_tests::{Harness, OutputProbe};
use super::console::OUTPUT_HELD;
use super::leftover_tick_tests::{OutputHolder, replace_output};
use super::reconcile_tests::{OTHER, console, events, meta, outcomes, reconcile, take_line};
use super::*;
use crate::heavy_queue::command_runner::{OUTPUT_ID_MISSING, OUTPUT_REPLACED};
use crate::heavy_queue::store::{FailWrite, WriteStep};

/// The child the runner records for a run, in its own process group.
const PID: i32 = 4242;
const PGID: i32 = 4242;
const START: u64 = 1_800_000_000_000_000;

/// Ada's run started in slot 0 with `spawn` as its recorded child, if any, and slot 1 carries
/// another claim; then the whole service crashed and started again. Returns the run and its lock
/// line.
fn lost_run(h: &mut Harness, spawn: Option<(i32, i32, u64)>) -> (RunId, String) {
    *h.runner.spawn.lock().unwrap() = spawn;
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = take_line(h, 0);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    h.restart_after_crash();
    let recorded = meta(h, a);
    assert_eq!(recorded.state, State::Lost);
    assert!(recorded.interrupted.is_some(), "{recorded:?}");
    assert!(
        recorded.lock_released_at.is_none(),
        "the restart keeps its claim"
    );
    assert_eq!(
        h.slots.state.lock().unwrap().held[0].as_deref(),
        Some(line.as_str())
    );
    (a, line)
}

/// The last audit line named `event` for run `id`.
fn last(h: &Harness, event: &str, id: RunId) -> Value {
    events(h, event)
        .into_iter()
        .rev()
        .find(|line| line["id"] == id.to_string())
        .unwrap_or_else(|| panic!("no {event} line for {id}"))
}

fn releases(h: &Harness) -> Vec<String> {
    h.slots.state.lock().unwrap().releases.clone()
}

#[test]
fn a_run_a_restart_found_live_is_freed_once_its_child_and_group_are_gone() {
    let mut h = Harness::start(&["ada", "bo"]);
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.insert(PGID, vec![PID, PID + 1]);
        procs.starts.insert(PID, START);
    }
    let (a, a_line) = lost_run(&mut h, Some((PID, PGID, START)));
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(started[0].contains(&format!("{a} (ada)")), "{started:?}");
    assert!(
        started[0].contains("keeps slot /fake-slot-0"),
        "{started:?}"
    );
    assert!(
        started[0].contains(&format!(
            "reconcile {a} at the console frees it once its group has ended"
        )),
        "{started:?}"
    );
    let b = h.submit("bo", "k1");

    let held = console(&h, "held\n");
    assert!(
        held.contains(&format!(
            "recorded pid {PID}, group {PGID}; the group lists members now"
        )),
        "{held}"
    );
    assert!(held.contains("frees it: no command now"), "{held}");

    // The child itself still lives.
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(out.contains("still lives"), "{out}");

    // The child is gone, but its group still lists a member.
    h.processes.state.lock().unwrap().starts.clear();
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!(
            "process group {PGID} still lists members; wait for them to end"
        )),
        "{out}"
    );
    // The members may be the run's work, so the attested form refuses too.
    let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(
        out.contains(&format!(
            "{a}: refused, nothing changed: process group {PGID} still lists members"
        )) && out.contains("a kill by hand comes first"),
        "{out}"
    );
    let held = console(&h, "held\n");
    assert!(held.contains("frees it: no command now"), "{held}");
    assert!(releases(&h).is_empty());

    // The group ends, and the pid now names another process: a reused pid is not the child.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
    }
    let held = console(&h, "held\n");
    assert!(held.contains("the group lists empty now"), "{held}");
    assert!(
        held.contains(&format!("frees it: reconcile {a}\n")),
        "{held}"
    );

    // A wrong second typing changes nothing.
    let unconfirmed = console(&h, &format!("reconcile {a}\nr999\n"));
    assert!(
        unconfirmed.contains("not confirmed; nothing changed"),
        "{unconfirmed}"
    );
    assert!(releases(&h).is_empty());
    assert!(meta(&h, a).lock_released_at.is_none());
    assert_eq!(h.runner.starts(), vec![a]);

    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert!(!out.contains("on your word"), "{out}");
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "the freed slot admits the next run"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.releases, vec![a_line]);
        assert_eq!(
            slots.held[1].as_deref(),
            Some(OTHER),
            "another claim is untouched"
        );
        assert_eq!(
            slots.takes.last().map(|(i, _)| *i),
            Some(0),
            "into the freed slot"
        );
    }
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(
        outcomes(&h, a),
        vec!["refused", "refused", "refused", "not-confirmed", "released"]
    );
    let evidence = last(&h, "reconcile-evidence", a);
    assert_eq!(
        evidence["evidence"]["kind"], "restart-group-ended",
        "{evidence}"
    );
    assert_eq!(
        evidence["evidence"]["pid_start_now"],
        START + 1,
        "{evidence}"
    );
    assert_eq!(last(&h, "reconcile-outcome", a)["attested"], false);
    h.runner.finish(b);
}

#[test]
fn a_run_whose_spawn_was_never_recorded_is_freed_only_on_the_operators_word() {
    let mut h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = lost_run(&mut h, None);
    assert!(meta(&h, a).child_pid.is_none());
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(
        started[0].contains(&format!(
            "no spawn was recorded, so only reconcile {a} attest at the console frees it"
        )),
        "{started:?}"
    );

    let held = console(&h, "held\n");
    assert!(held.contains("no spawn was recorded"), "{held}");
    assert!(
        held.contains(&format!("frees it: reconcile {a} attest, on your word")),
        "{held}"
    );
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(out.contains("no spawn of it was recorded"), "{out}");
    assert!(out.contains(&format!("reconcile {a} attest")), "{out}");
    assert!(releases(&h).is_empty());

    let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(
        out.contains(&format!("type {a} again to reconcile it on your word")),
        "{out}"
    );
    assert!(
        out.contains(&format!(
            "{a}: released its lock and recorded it free on your word"
        )),
        "{out}"
    );
    assert_eq!(releases(&h), vec![a_line]);
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(outcomes(&h, a), vec!["refused", "released"]);
    assert_eq!(last(&h, "reconcile-intent", a)["attest"], true);
    assert_eq!(last(&h, "reconcile-outcome", a)["attested"], true);
    let evidence = last(&h, "reconcile-evidence", a);
    assert_eq!(evidence["evidence"]["kind"], "attested", "{evidence}");
    assert!(
        evidence["evidence"]["attested"]
            .as_str()
            .is_some_and(|text| text.contains("this is not evidence")),
        "{evidence}"
    );
}

#[test]
fn the_attested_form_refuses_while_the_runs_child_lives() {
    let mut h = Harness::start(&["ada", "bo"]);
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.insert(PGID, vec![PID]);
        procs.starts.insert(PID, START);
    }
    let (a, a_line) = lost_run(&mut h, Some((PID, PGID, START)));
    let attest = format!("reconcile {a} attest\n{a}\n");
    let out = console(&h, &attest);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(
        out.contains(&format!("pid {PID} with its recorded start time")),
        "{out}"
    );
    assert!(releases(&h).is_empty());

    // The pid and the group number now name other processes: only the operator's word frees it.
    let mut procs = h.processes.state.lock().unwrap();
    procs.starts.insert(PID, START + 1);
    drop(procs);
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("process group {PGID} still lists members")),
        "{out}"
    );
    let out = console(&h, &attest);
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert_eq!(releases(&h), vec![a_line]);
    assert_eq!(outcomes(&h, a), vec!["refused", "refused", "released"]);
    let evidence = last(&h, "reconcile-evidence", a);
    assert_eq!(evidence["evidence"]["group_reused"], true, "{evidence}");
}

#[test]
fn the_attested_form_refuses_while_the_group_lists_the_runs_members_or_cannot_be_read() {
    let mut h = Harness::start(&["ada", "bo"]);
    // The child is gone; a member of its group lives on.
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    let (a, a_line) = lost_run(&mut h, Some((PID, PGID, START)));
    let attest = format!("reconcile {a} attest\n{a}\n");
    let out = console(&h, &attest);
    assert!(
        out.contains(&format!(
            "{a}: refused, nothing changed: process group {PGID} still lists members"
        )) && out.contains("a kill by hand comes first"),
        "{out}"
    );
    h.processes.state.lock().unwrap().unreadable.push(PGID);
    let out = console(&h, &attest);
    assert!(
        out.contains(&format!(
            "{a}: refused, nothing changed: process group {PGID} cannot be read whole"
        )),
        "{out}"
    );
    assert!(releases(&h).is_empty());
    assert!(meta(&h, a).lock_released_at.is_none());

    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.unreadable.clear();
        procs.groups.clear();
    }
    let out = console(&h, &attest);
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert_eq!(releases(&h), vec![a_line]);
    assert_eq!(outcomes(&h, a), vec!["refused", "refused", "released"]);
    let evidence = last(&h, "reconcile-evidence", a);
    assert_eq!(evidence["evidence"]["group_empty"], true, "{evidence}");
    assert_eq!(evidence["evidence"]["group_reused"], false, "{evidence}");
}

#[test]
fn a_replacement_lock_on_the_slot_of_a_run_a_restart_found_live_is_never_removed() {
    /// Another run's claim, placed on the slot after the restart.
    const REPLACEMENT: &str = "bo run=r98 pid=2";
    let mut h = Harness::start(&["ada", "bo"]);
    let (a, _) = lost_run(&mut h, Some((PID, PGID, START)));
    h.slots.state.lock().unwrap().held[0] = Some(REPLACEMENT.into());

    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free"
        )),
        "{out}"
    );
    let slots = h.slots.state.lock().unwrap();
    assert_eq!(slots.held[0].as_deref(), Some(REPLACEMENT));
    assert_eq!(slots.held[1].as_deref(), Some(OTHER));
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    drop(slots);
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(outcomes(&h, a), vec!["released"]);
}

/// Ada's run is cut off admitting in slot 0, with slot 1 claimed by another run: `panic_at` is
/// the write that panics on the scheduler thread, and the cancelled end that follows fails to
/// record, so the run stays admitting; then the whole service crashes and starts again. Returns
/// the run and its lock line.
pub(super) fn cut_off_admitting(h: &mut Harness, panic_at: FailWrite) -> (RunId, String) {
    {
        let mut slots = h.slots.state.lock().unwrap();
        slots.whole_lines = true;
        slots.held = [Some(OTHER.into()), Some(OTHER.into())];
    }
    let a = h.submit("ada", "k1");
    h.panic_next_write(panic_at);
    h.fail_next_write(FailWrite {
        into: State::Cancelled,
        lock_line: false,
        step: WriteStep::Meta,
    });
    h.slots.state.lock().unwrap().held[0] = None;
    let end = h.wait("ada", a);
    assert!(matches!(end, protocol::Reply::End { .. }), "{end:?}");
    assert_eq!(meta(h, a).state, State::Admitting);
    let line = take_line(h, 0);
    h.restart_after_crash();
    let recorded = meta(h, a);
    assert_eq!(recorded.interrupted, Some(State::Admitting), "{recorded:?}");
    assert!(recorded.lock_released_at.is_none(), "{recorded:?}");
    assert!(h.runner.starts().is_empty(), "it never started");
    (a, line)
}

/// The write of the run's slot and lock line panics, so its lock stands with no line recorded.
pub(super) const AT_LOCK_LINE: FailWrite = FailWrite {
    into: State::Admitting,
    lock_line: true,
    step: WriteStep::Meta,
};

#[test]
fn a_run_found_admitting_before_its_lock_line_was_recorded_is_freed_by_a_search() {
    let mut h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = cut_off_admitting(&mut h, AT_LOCK_LINE);
    assert!(meta(&h, a).lock_line.is_none());
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(
        started[0].contains(&format!(
            "may keep a slot its record does not name; reconcile {a} at the console finds and \
             frees it"
        )),
        "{started:?}"
    );
    let held = console(&h, "held\n");
    assert!(
        held.contains("found admitting, so it started nothing"),
        "{held}"
    );
    assert!(
        held.contains(&format!("frees it: reconcile {a}\n")),
        "{held}"
    );

    let b = h.submit("bo", "k1");
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert_eq!(
        h.wait_starts(1),
        vec![b],
        "the freed slot admits the next run"
    );
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.releases, vec![a_line]);
        assert_eq!(
            slots.held[1].as_deref(),
            Some(OTHER),
            "another claim is untouched"
        );
    }
    let evidence = last(&h, "reconcile-evidence", a);
    assert_eq!(
        evidence["evidence"]["kind"], "restart-never-spawned",
        "{evidence}"
    );
    assert_eq!(evidence["evidence"]["searched"], true, "{evidence}");
    assert!(meta(&h, a).lock_released_at.is_some());
    h.runner.finish(b);
}

#[test]
fn a_run_found_admitting_whose_line_no_lock_carries_is_recorded_free() {
    let mut h = Harness::start(&["ada", "bo"]);
    let (a, _) = cut_off_admitting(&mut h, AT_LOCK_LINE);
    // Its lock went by hand; another run's claim took the slot.
    h.slots.state.lock().unwrap().held[0] = Some(OTHER.into());

    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!(
            "{a}: its lock no longer carried the run's line; recorded free"
        )),
        "{out}"
    );
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    assert_eq!(
        slots.held,
        [Some(OTHER.to_string()), Some(OTHER.to_string())]
    );
    drop(slots);
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(outcomes(&h, a), vec!["released"]);
}

#[test]
fn a_run_found_admitting_with_its_lock_line_recorded_is_freed_on_that_proof() {
    let mut h = Harness::start(&["ada", "bo"]);
    // The spawning write panics, after the slot and lock line were recorded.
    let (a, a_line) = cut_off_admitting(
        &mut h,
        FailWrite {
            into: State::Spawning,
            lock_line: false,
            step: WriteStep::Meta,
        },
    );
    assert_eq!(meta(&h, a).lock_line.as_deref(), Some(a_line.as_str()));
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(
        started[0].contains(&format!(
            "so it started nothing, and keeps slot /fake-slot-0; reconcile {a} at the console \
             frees it"
        )),
        "{started:?}"
    );

    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert!(!out.contains("on your word"), "{out}");
    assert_eq!(releases(&h), vec![a_line]);
    let evidence = last(&h, "reconcile-evidence", a);
    assert_eq!(
        evidence["evidence"]["kind"], "restart-never-spawned",
        "{evidence}"
    );
    assert_eq!(evidence["evidence"]["searched"], false, "{evidence}");
}

#[test]
fn a_recorded_lock_line_not_in_the_runs_holder_form_is_refused() {
    let mut h = Harness::start(&["ada", "bo"]);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    // A line with no token is not heavy-run's holder line.
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.restart_after_crash();
    assert!(meta(&h, a).interrupted.is_some());

    for form in ["", " attest"] {
        let out = console(&h, &format!("reconcile {a}{form}\n{a}\n"));
        assert!(out.contains("refused, nothing changed"), "{form}: {out}");
        assert!(out.contains("not this run's holder line"), "{form}: {out}");
    }
    assert!(releases(&h).is_empty());
    assert!(meta(&h, a).lock_released_at.is_none());
}

#[test]
fn a_plain_reconcile_refuses_while_a_process_holds_the_output_and_the_attested_form_frees() {
    let mut h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = lost_run(&mut h, Some((PID, PGID, START)));
    // The child and its group are gone; a process that left the group holds the output file.
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    let holder = OutputHolder::start(
        &h.service
            .as_ref()
            .unwrap()
            .shared
            .lock()
            .store
            .output_path(a),
    );

    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(out.contains(OUTPUT_HELD), "{out}");
    assert!(out.contains(&format!("reconcile {a} attest")), "{out}");
    assert!(releases(&h).is_empty());
    assert!(meta(&h, a).lock_released_at.is_none());
    let held = console(&h, "held\n");
    assert!(
        held.contains("  output: a process holds the file now"),
        "{held}"
    );
    assert!(
        held.contains(&format!(
            "frees it: reconcile {a} attest, on your word, only after you checked that no \
             process holds the run's output file (lsof on its output.log)"
        )),
        "{held}"
    );

    let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert_eq!(releases(&h), vec![a_line]);
    assert!(meta(&h, a).lock_released_at.is_some());
    assert_eq!(outcomes(&h, a), vec!["refused", "released"]);
    assert_eq!(last(&h, "reconcile-outcome", a)["attested"], true);
    let evidence = last(&h, "reconcile-evidence", a);
    assert_eq!(evidence["evidence"]["kind"], "attested", "{evidence}");
    assert_eq!(evidence["evidence"]["output_free"], false, "{evidence}");
    drop(holder);
}

/// Types the plain reconcile of run `id`, whose output probe fails with `why`, and checks it
/// refuses with that text and names the attested form, which then frees `line`.
fn refused_on_the_probe_then_attested(h: &Harness, id: RunId, line: &str, why: &str) {
    let out = reconcile(h, id);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert!(out.contains(why), "{out}");
    assert!(out.contains(&format!("reconcile {id} attest")), "{out}");
    assert!(releases(h).is_empty());
    assert!(meta(h, id).lock_released_at.is_none());
    let held = console(h, "held\n");
    assert!(held.contains(&format!("  output: {why}")), "{held}");

    let out = console(h, &format!("reconcile {id} attest\n{id}\n"));
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert_eq!(releases(h), vec![line.to_string()]);
    assert!(meta(h, id).lock_released_at.is_some());
    assert_eq!(outcomes(h, id), vec!["refused", "released"]);
    let evidence = last(h, "reconcile-evidence", id);
    assert_eq!(evidence["evidence"]["kind"], "attested", "{evidence}");
    assert!(evidence["evidence"]["output_free"].is_null(), "{evidence}");
}

#[test]
fn a_plain_reconcile_refuses_a_replaced_output_file_and_the_attested_form_frees() {
    let mut h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = lost_run(&mut h, Some((PID, PGID, START)));
    // The child and its group are gone; a process that left the group holds the child's file,
    // and the path then names a new one.
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    let output = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .output_path(a);
    let holder = OutputHolder::start(&output);
    replace_output(&output);
    refused_on_the_probe_then_attested(&h, a, &a_line, OUTPUT_REPLACED);
    drop(holder);
}

#[test]
fn a_plain_reconcile_refuses_an_output_with_no_identity_file_and_the_attested_form_frees() {
    let mut h = Harness::start(&["ada", "bo"]);
    let (a, a_line) = lost_run(&mut h, Some((PID, PGID, START)));
    // The spawn is recorded, but no identity file stands beside the output; no process holds it.
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    let output = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .output_path(a);
    fs::write(&output, "").unwrap();
    assert!(!crate::heavy_queue::store::output_id_path(&output).exists());
    refused_on_the_probe_then_attested(&h, a, &a_line, OUTPUT_ID_MISSING);
}
