//! The scheduler's own free of a leftover claim, over the admission tests' harness with its
//! stand-in process table and the tick turned on: a run a restart found live whose child is gone is
//! freed on the next tick with no console act, and the next run takes its slot; a child that still
//! lives, or a group that still lists a member, keeps the slot tick after tick with no audit line,
//! and a group that cannot be read is audited once; a run that ended with its slot kept as
//! group-live, cancelled, or cancelled while its group still had members, under a live service, is
//! freed once its group empties, as is a run stopped at its `max_run_secs`, which ends cancelled
//! with its fixed reason; a run held as no-eof, alone or after a cancel, whose output a process
//! outside its group holds is kept, audited once, until that process ends, and then the tick frees
//! it, and one whose output was replaced is never freed by the tick or the plain reconcile, only by
//! the attested one; a run held as no-eof whose held pipe a process outside its group keeps, with
//! its stdout and stderr closed so the output's probe reads free, is kept, audited once, until that
//! process ends, and then the tick frees it on the pipe's end of file; one whose held pipe this
//! service keeps no read end of and that has no hold file is never freed by the tick or the plain
//! reconcile, which names the attested one, and the attested one frees it; with a hold file, after
//! a restart too, the hold file stands in for the pipe: a process that keeps it locked keeps the
//! run, audited once, until that process ends, and the tick and the plain reconcile then free it as
//! `held-file-free`; a hold probe that fails is read again at each tick; a hold file not shown to
//! be the child's (replaced, or with an identity file that is missing or does not parse) is never
//! freed by the tick, audited once, and once more when it follows an audited wait, and only the
//! attested reconcile frees it, as it frees a held one on the operator's word; a run kept for its
//! group whose output a process holds is kept though its hold file reads free; a run a restart left
//! whose output file a process outside its group still holds is not freed until that process ends,
//! and one whose output file was replaced is never freed by the tick, only by the attested
//! reconcile; and a replacement lock on the slot is never removed. A run no owner reads whose
//! output passes the bound is audited once, named at the start and in `held`, and refuses its
//! holder's runs, at submit and at the queue's head, until its claim is freed by the tick or a
//! reconcile, across a restart too; one under the bound changes nothing. A run held as no-eof names
//! in its `ended` line and in `held` who the runner's reading found holding its output, or why that
//! reading failed. A stop the runner could not enforce is audited once, with its run, which stop,
//! and its count of tries, and named in `held` and on the run's `list` row while the run lives,
//! until a later try of that stop sends its SIGTERM.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use super::admission_tests::{Harness, HoldProbe, OutputProbe, closed_pipe, kept_pipes};
use super::console::{HOLD_HELD, OUTPUT_HELD, PIPE_GONE, PIPE_HELD};
use super::reconcile_tests::{OTHER, console, events, meta, outcomes, reconcile, take_line};
use super::*;
use crate::heavy_queue::command_runner::tests::output_free_once_copies_close;
use crate::heavy_queue::command_runner::{
    HOLD_ID_ABSENT, HOLD_REPLACED, KeptPipe, OUTPUT_ID_MISSING, OUTPUT_ID_UNPARSED,
    OUTPUT_REPLACED, Unenforced,
};
use crate::heavy_queue::fixture_runner::{self as fixture, HeldReason};

/// The child the runner records for ada's run, in its own process group.
pub(super) const PID: i32 = 4242;
pub(super) const PGID: i32 = 4242;
pub(super) const START: u64 = 1_800_000_000_000_000;
/// The held reason the runner records for a cancelled run whose group still had members.
const CANCELLED_GROUP_LIVE: &str = "cancelled; group-live";
/// The held reason the runner records for a cancelled run whose output stayed open.
const CANCELLED_NO_EOF: &str = "cancelled; no-eof";
/// The longest any test waits for the scheduler.
const PATIENCE: Duration = Duration::from_secs(10);

/// The harness with the scheduler's own free turned on.
fn ticking() -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo"]);
    h.leftover_tick = true;
    h.serve();
    h
}

/// The stand-in process table shows ada's child alive, in a group that lists it.
pub(super) fn child_lives(h: &Harness) {
    let mut procs = h.processes.state.lock().unwrap();
    procs.groups.insert(PGID, vec![PID]);
    procs.starts.insert(PID, START);
}

/// Ada's run started in slot 0 with its child recorded, slot 1 carries another claim, `before`
/// changes what it likes, and then the whole service crashed and started again. Returns the run
/// and its lock line.
pub(super) fn lost_run(h: &mut Harness, before: impl FnOnce(&Harness)) -> (RunId, String) {
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = take_line(h, 0);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    before(h);
    h.restart_after_crash();
    assert_eq!(meta(h, a).state, State::Lost);
    (a, line)
}

/// One tick's free of the leftovers, under the service's lock, as the scheduler makes it.
pub(super) fn tick(h: &Harness) {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.free_leftovers(&mut inner);
}

/// Waits until `done` holds, within [`PATIENCE`].
fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "{what} never came");
        thread::sleep(Duration::from_millis(20));
    }
}

fn releases(h: &Harness) -> Vec<String> {
    h.slots.state.lock().unwrap().releases.clone()
}

/// The tick freed nothing and wrote nothing about run `id`.
fn still_held_and_silent(h: &Harness, id: RunId) {
    assert!(meta(h, id).lock_released_at.is_none());
    assert!(releases(h).is_empty());
    assert!(events(h, "leftover-freed").is_empty());
    assert!(events(h, "leftover-check-failed").is_empty());
}

#[test]
fn a_restart_left_run_whose_child_is_gone_is_freed_on_the_next_tick_and_its_slot_admits() {
    let mut h = ticking();
    child_lives(&h);
    let (a, a_line) = lost_run(&mut h, |_| {});
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(
        started[0].contains("the scheduler also frees it on its own on that proof"),
        "{started:?}"
    );
    let b = h.submit("bo", "k1");
    tick(&h);
    still_held_and_silent(&h, a);
    assert_eq!(h.runner.starts(), vec![a]);

    // The child and its group end; its pid now names another process. Nobody acts.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
    }
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "a tick frees the slot and admits the next run"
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
    let freed = events(&h, "leftover-freed");
    assert_eq!(freed.len(), 1, "{freed:?}");
    assert_eq!(freed[0]["id"], a.to_string());
    assert_eq!(freed[0]["kind"], "restart-group-ended");
    assert_eq!(freed[0]["slot"], "/fake-slot-0");
    assert_eq!(freed[0]["freed_now"], true);
    assert_eq!(freed[0]["evidence"]["pid_start_now"], START + 1);
    assert!(outcomes(&h, a).is_empty(), "no console act");
    h.runner.finish(b);
}

/// A process outside a run's group that keeps the run's output file as its stdout, under the
/// shared lock a service takes before a spawn, as a process that left the run's group would keep
/// it: `/bin/sleep` in a session of its own. It is killed and reaped when dropped, whatever the
/// test does, and nothing else is ever signalled.
pub(super) struct OutputHolder(std::process::Child);

impl OutputHolder {
    /// Makes the output file at `output` with its identity file beside it, as a run's start makes
    /// them, takes the shared lock on its open and starts the holder with that open as its stdout;
    /// the test keeps no descriptor of it.
    pub(super) fn start(output: &Path) -> Self {
        let file = crate::heavy_queue::command_runner::open_output(output).unwrap();
        // SAFETY: `flock` reads only the descriptor it is given, which `file` keeps open for the
        // call.
        assert_eq!(
            unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_SH | libc::LOCK_NB) },
            0
        );
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("30")
            .stdin(Stdio::null())
            .stdout(file)
            .stderr(Stdio::null());
        crate::heavy_queue::command_runner::own_session(&mut cmd);
        let child = cmd.spawn().unwrap();
        drop(cmd);
        Self(child)
    }
}

impl Drop for OutputHolder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_restart_left_run_whose_output_a_process_outside_its_group_holds_is_not_freed_by_the_tick() {
    let mut h = ticking();
    child_lives(&h);
    let (a, a_line) = lost_run(&mut h, |_| {});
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
    let b = h.submit("bo", "k1");

    // The child and its group end; a process that left the group still holds the output file.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
    }
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(releases(&h).is_empty());
    assert!(events(&h, "leftover-freed").is_empty());
    assert_eq!(h.runner.starts(), vec![a]);
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(
        failed.len(),
        1,
        "audited once, however many ticks: {failed:?}"
    );
    assert_eq!(failed[0]["id"], a.to_string());
    assert_eq!(failed[0]["step"], "refused");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains(OUTPUT_HELD), "{error}");
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("  output: a process holds the file now"),
        "{shown}"
    );
    assert!(
        shown.contains(&format!(
            "frees it: reconcile {a} attest, on your word, only after you checked that no \
             process holds the run's output file (lsof on its output.log)"
        )),
        "{shown}"
    );

    // The holder ends: the next tick frees the slot and the next run takes it.
    drop(holder);
    assert_eq!(h.wait_starts(2), vec![a, b], "a tick frees the slot");
    assert_eq!(releases(&h), vec![a_line]);
    assert!(meta(&h, a).lock_released_at.is_some());
    let freed = events(&h, "leftover-freed");
    assert_eq!(freed.len(), 1, "{freed:?}");
    assert_eq!(freed[0]["kind"], "restart-group-ended");
    assert_eq!(freed[0]["evidence"]["output_free"], true);
    assert!(outcomes(&h, a).is_empty(), "no console act");
    h.runner.finish(b);
}

/// Puts a new file at `output`, as a removal and a new make would, while what holds the old one
/// keeps it.
pub(super) fn replace_output(output: &Path) {
    fs::remove_file(output).unwrap();
    fs::write(output, "").unwrap();
}

#[test]
fn a_restart_left_run_whose_output_was_replaced_is_never_freed_by_the_tick() {
    let mut h = ticking();
    child_lives(&h);
    let (a, a_line) = lost_run(&mut h, |_| {});
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    let output = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .output_path(a);
    // A process that left the group holds the child's file; the path then names a new one.
    let holder = OutputHolder::start(&output);
    replace_output(&output);
    let b = h.submit("bo", "k1");
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
    }
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(releases(&h).is_empty());
    assert!(events(&h, "leftover-freed").is_empty());
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(failed.len(), 1, "audited once: {failed:?}");
    assert_eq!(failed[0]["step"], "refused");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains(OUTPUT_REPLACED), "{error}");

    // The holder ends, but the new file says nothing of the old one, so the tick still waits.
    drop(holder);
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(events(&h, "leftover-freed").is_empty());
    assert_eq!(h.runner.starts(), vec![a]);

    let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert_eq!(h.wait_starts(2), vec![a, b], "the attested free admits");
    assert_eq!(releases(&h), vec![a_line]);
    h.runner.finish(b);
}

#[test]
fn a_child_that_lives_keeps_the_slot_tick_after_tick_with_no_audit_line_per_tick() {
    let mut h = ticking();
    child_lives(&h);
    let (a, _) = lost_run(&mut h, |_| {});
    for _ in 0..5 {
        tick(&h);
    }
    still_held_and_silent(&h, a);

    // The child is gone, but its group still lists a member.
    h.processes.state.lock().unwrap().starts.clear();
    for _ in 0..5 {
        tick(&h);
    }
    still_held_and_silent(&h, a);

    // The group cannot be read whole: one audit line, however many ticks.
    h.processes.state.lock().unwrap().unreadable.push(PGID);
    for _ in 0..5 {
        tick(&h);
    }
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(failed.len(), 1, "{failed:?}");
    assert_eq!(failed[0]["id"], a.to_string());
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains("cannot be read whole"), "{error}");
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(releases(&h).is_empty());
    assert!(events(&h, "leftover-freed").is_empty());
}

/// Ada's run, its child recorded, ends under a live service with its slot kept for `held`, by
/// `end`, while slot 1 carries another claim. Returns the run and its lock line.
fn ended_held(h: &Harness, end: impl FnOnce(&Harness, RunId), held: &str) -> (RunId, String) {
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = take_line(h, 0);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    end(h, a);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let recorded = meta(h, a);
    assert_eq!(recorded.held.as_deref(), Some(held), "{recorded:?}");
    assert!(recorded.interrupted.is_none(), "{recorded:?}");
    (a, line)
}

#[test]
fn a_run_held_group_live_or_cancelled_under_a_live_service_is_freed_once_its_group_empties() {
    assert_eq!(
        fixture::cancelled_reason(Some(fixture::GROUP_LIVE)),
        CANCELLED_GROUP_LIVE
    );
    /// A held reason, and the fake runner's end that records it.
    type Ending = (&'static str, fn(&Harness, RunId));
    let ends: [Ending; 3] = [
        (fixture::GROUP_LIVE, |h, id| {
            h.runner.finish_held(id, fixture::GROUP_LIVE)
        }),
        (fixture::CANCELLED, |h, id| {
            h.runner.finish_cancelled(id, Some(0))
        }),
        // A stop-run's SIGTERM reaped the leader while its group still had members.
        (CANCELLED_GROUP_LIVE, |h, id| {
            h.runner.finish_cancelled_held(id, CANCELLED_GROUP_LIVE);
        }),
    ];
    for (held, end) in ends {
        let h = ticking();
        // A process is left in the run's group; the child itself is gone.
        h.processes
            .state
            .lock()
            .unwrap()
            .groups
            .insert(PGID, vec![PID + 1]);
        let (a, a_line) = ended_held(&h, end, held);
        for _ in 0..3 {
            tick(&h);
        }
        still_held_and_silent(&h, a);
        let shown = console(&h, "held\n");
        assert!(
            shown.contains("tick: the scheduler frees it on its own once that proof holds"),
            "{held}: {shown}"
        );
        assert!(
            shown.contains(&format!("process group {PGID} still lists members")),
            "{held}: {shown}"
        );

        h.processes.state.lock().unwrap().groups.clear();
        let b = h.submit("bo", "k1");
        assert_eq!(h.wait_starts(2), vec![a, b], "{held}");
        {
            let slots = h.slots.state.lock().unwrap();
            assert_eq!(slots.releases, vec![a_line], "{held}");
            assert_eq!(slots.takes.last().map(|(i, _)| *i), Some(0), "{held}");
        }
        let freed = events(&h, "leftover-freed");
        assert_eq!(freed.len(), 1, "{held}: {freed:?}");
        assert_eq!(freed[0]["kind"], "held-group-ended", "{held}");
        assert_eq!(freed[0]["evidence"]["held"], held);
        assert!(outcomes(&h, a).is_empty(), "{held}: no console act");
        h.runner.finish(b);
    }
}

/// Rewrites run `id`'s record to name a playwright run, whose processes can leave its group:
/// whole, by a rename, so the scheduler's own tick never reads half a record.
fn as_playwright(h: &Harness, id: RunId) {
    let path = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .run_dir(id)
        .join("meta.json");
    let mut record: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    record["argv"] = json!(["playwright", "test"]);
    let staged = path.with_extension("json.new");
    fs::write(&staged, serde_json::to_string(&record).unwrap()).unwrap();
    fs::rename(&staged, &path).unwrap();
    assert_eq!(meta(h, id).argv, ["playwright", "test"]);
}

#[test]
fn a_playwright_run_that_ended_cancelled_alone_is_freed_by_the_tick_and_one_held_for_more_is_not() {
    // Its runner ends such a run cancelled alone only once its whole run read empty and its
    // output closed; any other held reason keeps it for the attested reconcile.
    type Ending = (&'static str, bool, fn(&Harness, RunId));
    let ends: [Ending; 2] = [
        (fixture::CANCELLED, true, |h, id| {
            h.runner.finish_cancelled(id, Some(0))
        }),
        (CANCELLED_GROUP_LIVE, false, |h, id| {
            h.runner.finish_cancelled_held(id, CANCELLED_GROUP_LIVE);
        }),
    ];
    for (held, frees, end) in ends {
        let h = ticking();
        // A member keeps the group listed, so no tick frees it while its record is rewritten.
        h.processes
            .state
            .lock()
            .unwrap()
            .groups
            .insert(PGID, vec![PID + 1]);
        let (a, a_line) = ended_held(&h, end, held);
        as_playwright(&h, a);
        h.processes.state.lock().unwrap().groups.clear();
        for _ in 0..3 {
            tick(&h);
        }
        if frees {
            assert_eq!(releases(&h), vec![a_line], "{held}");
            let freed = events(&h, "leftover-freed");
            assert_eq!(freed.len(), 1, "{held}: {freed:?}");
        } else {
            still_held_and_silent(&h, a);
            let refused = reconcile(&h, a);
            assert!(
                refused.contains("it is a playwright, knip or vitest run"),
                "{held}: {refused}"
            );
        }
    }
}

#[test]
fn a_playwright_run_kept_for_its_group_is_never_freed_by_the_tick_or_the_plain_reconcile() {
    let h = ticking();
    // The attested form frees only a lock line in the run's holder form, as a take writes it.
    h.slots.state.lock().unwrap().whole_lines = true;
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    let (a, a_line) = ended_held(
        &h,
        |h, id| h.runner.finish_held(id, fixture::GROUP_LIVE),
        fixture::GROUP_LIVE,
    );
    // Its record names a playwright run, whose processes can leave its group.
    let path = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .run_dir(a)
        .join("meta.json");
    let mut record: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    record["argv"] = json!(["playwright", "test"]);
    // Whole, by a rename, so the scheduler's own tick never reads half a record.
    let staged = path.with_extension("json.new");
    fs::write(&staged, serde_json::to_string(&record).unwrap()).unwrap();
    fs::rename(&staged, &path).unwrap();
    assert_eq!(meta(&h, a).argv, ["playwright", "test"]);
    // Its group empties and its child is gone: a cargo run's whole proof.
    h.processes.state.lock().unwrap().groups.clear();
    for _ in 0..3 {
        tick(&h);
    }
    still_held_and_silent(&h, a);
    let shown = console(&h, "held\n");
    assert!(
        shown.contains(&format!("frees it: reconcile {a} attest")),
        "{shown}"
    );
    let refused = reconcile(&h, a);
    assert!(
        refused.contains("it is a playwright, knip or vitest run"),
        "{refused}"
    );
    assert!(releases(&h).is_empty());
    let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert_eq!(releases(&h), vec![a_line]);
}

#[test]
fn a_run_stopped_at_its_run_limit_ends_cancelled_with_the_fixed_reason_and_its_slot_is_freed_once_its_group_empties()
 {
    use crate::heavy_queue::command_runner::{RUN_LIMIT_KILLED, RUN_LIMITED};
    for (killed, reason) in [(false, RUN_LIMITED), (true, RUN_LIMIT_KILLED)] {
        let h = ticking();
        // A process is left in the run's group; the child itself is gone.
        h.processes
            .state
            .lock()
            .unwrap()
            .groups
            .insert(PGID, vec![PID + 1]);
        *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
        let a = h.submit("ada", "k1");
        assert_eq!(h.wait_starts(1), vec![a]);
        let a_line = take_line(&h, 0);
        h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
        h.runner.finish_run_limited(a, killed);
        match h.wait("ada", a) {
            Reply::End {
                state: State::Cancelled,
                reason: shown,
                held,
                ..
            } => {
                assert_eq!(
                    shown.as_deref(),
                    Some(reason),
                    "the requester reads the fixed text"
                );
                assert_eq!(held.as_deref(), Some(protocol::CAPACITY_HELD));
            }
            other => panic!("ada's run: {other:?}"),
        }
        let recorded = meta(&h, a);
        assert_eq!(recorded.reason.as_deref(), Some(reason), "{recorded:?}");
        assert_eq!(
            recorded.held.as_deref(),
            Some(fixture::CANCELLED),
            "{recorded:?}"
        );
        for _ in 0..3 {
            tick(&h);
        }
        still_held_and_silent(&h, a);

        h.processes.state.lock().unwrap().groups.clear();
        let b = h.submit("bo", "k1");
        assert_eq!(h.wait_starts(2), vec![a, b], "{reason}");
        assert_eq!(h.slots.state.lock().unwrap().releases, vec![a_line]);
        let freed = events(&h, "leftover-freed");
        assert_eq!(freed.len(), 1, "{reason}: {freed:?}");
        assert_eq!(freed[0]["kind"], "held-group-ended", "{reason}");
        assert!(outcomes(&h, a).is_empty(), "{reason}: no console act");
        h.runner.finish(b);
    }
}

/// Run `id`'s output file.
pub(super) fn output_of(h: &Harness, id: RunId) -> PathBuf {
    h.service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .output_path(id)
}

#[test]
fn a_run_held_as_no_eof_is_freed_by_the_tick_once_no_process_outside_its_group_holds_its_output() {
    /// A held reason, and the fake runner's end that records it.
    type Ending = (&'static str, fn(&Harness, RunId));
    let ends: [Ending; 2] = [
        (fixture::NO_EOF, |h, id| {
            h.runner.finish_held(id, fixture::NO_EOF)
        }),
        (CANCELLED_NO_EOF, |h, id| {
            h.runner.finish_cancelled_held(id, CANCELLED_NO_EOF);
        }),
    ];
    for (held, end) in ends {
        let h = ticking();
        h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
        // A process that left the run's group holds its output before the run ends, so no tick
        // reads the output before it stands. The child is gone and its group lists empty.
        let mut holder = None;
        let (a, a_line) = ended_held(
            &h,
            |h, id| {
                holder = Some(OutputHolder::start(&output_of(h, id)));
                // The held pipe already reads end of file, so only the output keeps the run.
                h.runner.keep_pipe(id, closed_pipe());
                end(h, id);
            },
            held,
        );
        let b = h.submit("bo", "k1");
        for _ in 0..5 {
            tick(&h);
        }
        assert!(meta(&h, a).lock_released_at.is_none(), "{held}");
        assert!(releases(&h).is_empty(), "{held}");
        assert!(events(&h, "leftover-freed").is_empty(), "{held}");
        assert_eq!(h.runner.starts(), vec![a], "{held}");
        let failed = events(&h, "leftover-check-failed");
        assert_eq!(failed.len(), 1, "{held}: audited once: {failed:?}");
        assert_eq!(failed[0]["id"], a.to_string());
        assert_eq!(failed[0]["step"], "refused");
        let error = failed[0]["error"].as_str().unwrap_or_default();
        assert!(error.contains(OUTPUT_HELD), "{held}: {error}");
        let shown = console(&h, "held\n");
        assert!(
            shown.contains("tick: the scheduler frees it on its own once that proof holds"),
            "{held}: {shown}"
        );
        assert!(
            shown.contains("  output: a process holds the file now"),
            "{held}: {shown}"
        );
        assert!(
            shown.contains("  pipe: the run's held pipe reads end of file now"),
            "{held}: {shown}"
        );

        // The holder ends: the next tick frees the slot and the next run takes it.
        drop(holder);
        assert_eq!(
            h.wait_starts(2),
            vec![a, b],
            "{held}: a tick frees the slot"
        );
        assert_eq!(releases(&h), vec![a_line], "{held}");
        assert!(meta(&h, a).lock_released_at.is_some(), "{held}");
        let freed = events(&h, "leftover-freed");
        assert_eq!(freed.len(), 1, "{held}: {freed:?}");
        assert_eq!(freed[0]["by"], "scheduler");
        assert_eq!(freed[0]["kind"], "held-output-free", "{held}");
        assert_eq!(freed[0]["evidence"]["held"], held);
        assert!(freed[0]["evidence"]["pid_start_now"].is_null(), "{freed:?}");
        assert_eq!(freed[0]["evidence"]["group_empty"], true, "{freed:?}");
        assert_eq!(freed[0]["evidence"]["output_free"], true, "{freed:?}");
        assert_eq!(freed[0]["evidence"]["pipe_eof"], true, "{freed:?}");
        assert!(
            kept_pipes(&h).is_empty(),
            "{held}: the free drops the kept pipe"
        );
        assert!(outcomes(&h, a).is_empty(), "{held}: no console act");
        h.runner.finish(b);
    }
}

/// A process outside every run's group that keeps a pipe's write end, as its stdin, with its
/// stdout and stderr on /dev/null, as a helper that left a run's group and closed its stdio but
/// kept the held pipe would: `/bin/sleep` in a session of its own. It is killed and reaped when
/// dropped, whatever the test does.
struct PipeHolder(std::process::Child);

impl PipeHolder {
    /// Makes a pipe, starts the holder with its write end, and returns the holder and the pipe's
    /// read end, kept as the command runner hands it over; the test keeps no write end. The pipe
    /// and the spawn happen under the runner's spawn lock, so no run's child inherits the pipe.
    fn start() -> (Self, KeptPipe) {
        let spawning = crate::heavy_queue::command_runner::SPAWNING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (read, write) = std::io::pipe().unwrap();
        let mut cmd = Command::new("/bin/sleep");
        cmd.arg("30")
            .stdin(write)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::heavy_queue::command_runner::own_session(&mut cmd);
        let child = cmd.spawn().unwrap();
        drop(cmd);
        drop(spawning);
        let pipe = KeptPipe::new(std::os::fd::OwnedFd::from(read)).unwrap();
        (Self(child), pipe)
    }
}

impl Drop for PipeHolder {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_run_held_as_no_eof_whose_held_pipe_a_process_outside_its_group_keeps_is_freed_only_once_it_ends()
 {
    let h = ticking();
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    // The output file stands with its identity file and nothing holds it; a process that left
    // the run's group keeps only its held pipe. The child is gone and its group lists empty.
    let mut holder = None;
    let (a, a_line) = ended_held(
        &h,
        |h, id| {
            drop(crate::heavy_queue::command_runner::open_output(&output_of(h, id)).unwrap());
            let (keeps, pipe) = PipeHolder::start();
            holder = Some(keeps);
            h.runner.keep_pipe(id, pipe);
            h.runner.finish_held(id, fixture::NO_EOF);
        },
        fixture::NO_EOF,
    );
    assert_eq!(
        output_free_once_copies_close(&output_of(&h, a)),
        Ok(true),
        "the output's probe alone reads free"
    );
    assert_eq!(kept_pipes(&h), vec![a]);
    let b = h.submit("bo", "k1");
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(releases(&h).is_empty());
    assert!(events(&h, "leftover-freed").is_empty());
    assert_eq!(h.runner.starts(), vec![a]);
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(failed.len(), 1, "audited once: {failed:?}");
    assert_eq!(failed[0]["id"], a.to_string());
    assert_eq!(failed[0]["step"], "refused");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains(PIPE_HELD), "{error}");
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("  output: no process holds the file now"),
        "{shown}"
    );
    assert!(
        shown.contains("  pipe: a process keeps the run's held pipe open now"),
        "{shown}"
    );
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed") && out.contains(PIPE_HELD),
        "{out}"
    );

    // The holder ends: the pipe reads end of file, so the next tick frees the slot.
    drop(holder);
    assert_eq!(h.wait_starts(2), vec![a, b], "a tick frees the slot");
    assert_eq!(releases(&h), vec![a_line]);
    let freed = events(&h, "leftover-freed");
    assert_eq!(freed.len(), 1, "{freed:?}");
    assert_eq!(freed[0]["by"], "scheduler");
    assert_eq!(freed[0]["kind"], "held-output-free");
    assert_eq!(freed[0]["evidence"]["output_free"], true, "{freed:?}");
    assert_eq!(freed[0]["evidence"]["pipe_eof"], true, "{freed:?}");
    assert!(kept_pipes(&h).is_empty(), "the free drops the kept pipe");
    h.runner.finish(b);
}

#[test]
fn a_run_held_as_no_eof_names_who_held_its_output_in_its_ended_line_and_in_held() {
    use crate::heavy_queue::command_runner::{Holder, Holders, HoldersRead};
    let named = vec![Holder {
        pid: 4343,
        program: "sleep".to_string(),
    }];
    let readings: [(HoldersRead, Value, &str); 2] = [
        (
            Ok(Holders { named, more: 1 }),
            json!([{ "pid": 4343, "program": "sleep" }]),
            "  output at its end: holders of the output file: pid 4343 (sleep) and 1 more; holders \
             of the held pipe are not read",
        ),
        (
            Err("/usr/sbin/lsof took longer than 2s".to_string()),
            json!("not read (/usr/sbin/lsof took longer than 2s)"),
            "  output at its end: holders: not read (/usr/sbin/lsof took longer than 2s)",
        ),
    ];
    for (reading, audited, shown_line) in readings {
        let h = ticking();
        // A process is left in the run's group, so the claim stands while `held` is read.
        h.processes
            .state
            .lock()
            .unwrap()
            .groups
            .insert(PGID, vec![PID + 1]);
        // The runner's reading reaches the service before the end, as its owner hands it over.
        let (a, _) = ended_held(
            &h,
            |h, id| {
                let shared = &h.service.as_ref().unwrap().shared;
                shared.lock().end_holders.insert(id, reading);
                h.runner.finish_held(id, fixture::NO_EOF);
            },
            fixture::NO_EOF,
        );
        let ended: Vec<Value> = events(&h, "ended")
            .into_iter()
            .filter(|line| line["id"] == a.to_string())
            .collect();
        assert_eq!(ended.len(), 1, "{ended:?}");
        assert_eq!(ended[0]["holders"], audited, "{ended:?}");
        let (more, scope) = if audited.is_array() {
            (json!(1), json!("output file"))
        } else {
            (Value::Null, Value::Null)
        };
        assert_eq!(ended[0]["holders_more"], more, "{ended:?}");
        assert_eq!(ended[0]["holders_scope"], scope, "{ended:?}");
        let shown = console(&h, "held\n");
        assert!(shown.contains(shown_line), "{shown}");
        assert_eq!(
            shown.matches("  output at its end: ").count(),
            1,
            "only the run that was read: {shown}"
        );
    }
}

#[test]
fn a_run_held_as_no_eof_with_no_held_pipe_kept_and_no_hold_file_is_freed_only_by_the_attested_reconcile()
 {
    let h = ticking();
    // The attested form frees only a lock line in the run's holder form, as a take writes it.
    h.slots.state.lock().unwrap().whole_lines = true;
    // The identity file records no hold file, as an older program wrote it.
    h.processes.state.lock().unwrap().holds = HoldProbe::Fails(HOLD_ID_ABSENT.to_string());
    // The child is gone, its group lists empty and its output reads free, but the run ended with
    // no read end of its held pipe kept, as one whose watch failed does, and no hold file stands
    // in for it.
    let (a, a_line) = ended_held(
        &h,
        |h, id| h.runner.finish_held(id, fixture::NO_EOF),
        fixture::NO_EOF,
    );
    assert!(kept_pipes(&h).is_empty());
    let b = h.submit("bo", "k1");
    for _ in 0..5 {
        tick(&h);
    }
    still_held_and_silent(&h, a);
    assert_eq!(h.runner.starts(), vec![a]);
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("  tick: never; no plain reconcile frees it now"),
        "{shown}"
    );
    assert!(shown.contains(PIPE_GONE), "{shown}");
    assert!(
        shown.contains(&format!("  frees it: reconcile {a} attest, on your word")),
        "{shown}"
    );
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(PIPE_GONE)
            && out.contains(&format!(
                "type reconcile {a} attest to free it on your word"
            )),
        "{out}"
    );
    assert!(meta(&h, a).lock_released_at.is_none());

    let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert_eq!(h.wait_starts(2), vec![a, b], "the attested free admits");
    assert_eq!(releases(&h), vec![a_line]);
    h.runner.finish(b);
}

#[test]
fn a_run_held_as_no_eof_whose_output_was_replaced_is_never_freed_by_the_tick() {
    let h = ticking();
    // The attested form frees only a lock line in the run's holder form, as a take writes it.
    h.slots.state.lock().unwrap().whole_lines = true;
    h.processes.state.lock().unwrap().outputs = OutputProbe::Real;
    // A process that left the group holds the child's file; the path then names a new one.
    let mut holder = None;
    let (a, a_line) = ended_held(
        &h,
        |h, id| {
            let output = output_of(h, id);
            holder = Some(OutputHolder::start(&output));
            replace_output(&output);
            h.runner.keep_pipe(id, closed_pipe());
            h.runner.finish_held(id, fixture::NO_EOF);
        },
        fixture::NO_EOF,
    );
    let b = h.submit("bo", "k1");
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(releases(&h).is_empty());
    assert!(events(&h, "leftover-freed").is_empty());
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(failed.len(), 1, "audited once: {failed:?}");
    assert_eq!(failed[0]["step"], "refused");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains(OUTPUT_REPLACED), "{error}");

    // The holder ends, but the new file says nothing of the old one, so the tick still waits and
    // the plain reconcile still refuses.
    drop(holder);
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(events(&h, "leftover-freed").is_empty());
    assert_eq!(h.runner.starts(), vec![a]);
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed") && out.contains(OUTPUT_REPLACED),
        "{out}"
    );

    let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert_eq!(h.wait_starts(2), vec![a, b], "the attested free admits");
    assert_eq!(releases(&h), vec![a_line]);
    h.runner.finish(b);
}

#[test]
fn a_replacement_lock_on_a_leftovers_slot_is_never_removed_by_the_tick() {
    /// Another run's claim, placed on the slot while the service was down.
    const REPLACEMENT: &str = "bo run=r98 pid=2";
    let mut h = ticking();
    let (a, _) = lost_run(&mut h, |h| {
        h.slots.state.lock().unwrap().held[0] = Some(REPLACEMENT.into());
    });
    until("the tick's free", || meta(&h, a).lock_released_at.is_some());
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(slots.held[0].as_deref(), Some(REPLACEMENT));
        assert_eq!(slots.held[1].as_deref(), Some(OTHER));
        assert!(slots.releases.is_empty(), "{:?}", slots.releases);
    }
    let freed = events(&h, "leftover-freed");
    assert_eq!(freed.len(), 1, "{freed:?}");
    assert_eq!(freed[0]["freed_now"], false);
}

#[test]
fn only_a_cancel_kept_for_group_live_joins_the_freeable_held_reasons() {
    use super::console::group_kept;
    for held in [
        fixture::GROUP_LIVE,
        fixture::CANCELLED,
        CANCELLED_GROUP_LIVE,
    ] {
        assert!(group_kept(Some(held)), "{held}");
    }
    // Every other held reason the runners write, alone and after `cancelled; `, keeps its claim
    // past an empty group.
    let kept_for = |reason: &str| fixture::cancelled_reason(Some(reason));
    let mut never: Vec<String> = HeldReason::ALL
        .into_iter()
        .filter(|reason| !matches!(reason, HeldReason::GroupLive | HeldReason::Cancelled))
        .flat_map(|reason| [reason.text().to_string(), kept_for(reason.text())])
        .collect();
    never.extend([
        format!("{CANCELLED_GROUP_LIVE}; more"),
        format!("{}; {}", fixture::GROUP_LIVE, fixture::CANCELLED),
    ]);
    for held in &never {
        assert!(!group_kept(Some(held.as_str())), "{held}");
    }
    assert!(!group_kept(None));
}

#[test]
fn only_no_eof_alone_or_after_a_cancel_is_kept_for_its_output() {
    use super::console::output_kept;
    assert_eq!(
        fixture::cancelled_reason(Some(fixture::NO_EOF)),
        CANCELLED_NO_EOF
    );
    for held in [fixture::NO_EOF, CANCELLED_NO_EOF] {
        assert!(output_kept(Some(held)), "{held}");
    }
    // Every other held reason the runners write, alone and after `cancelled; `, has no output
    // proof.
    let kept_for = |reason: &str| fixture::cancelled_reason(Some(reason));
    let mut never: Vec<String> = HeldReason::ALL
        .into_iter()
        .filter(|reason| *reason != HeldReason::NoEof)
        .flat_map(|reason| [reason.text().to_string(), kept_for(reason.text())])
        .collect();
    never.extend([
        format!("{CANCELLED_NO_EOF}; more"),
        format!("{}; {}", fixture::NO_EOF, fixture::CANCELLED),
    ]);
    for held in &never {
        assert!(!output_kept(Some(held.as_str())), "{held}");
    }
    assert!(!output_kept(None));
}

/// The bound of an output no owner reads in the tests below.
const BOUND: u64 = 1024;

/// The harness with the bound at [`BOUND`] and the scheduler's own free on when `frees`.
fn bounded(frees: bool) -> Harness {
    let mut h = Harness::unstarted(&["ada", "bo"]);
    h.leftover_tick = frees;
    h.output_max = BOUND;
    h.serve();
    h
}

/// Appends `bytes` bytes to run `id`'s output file, made if it is not there, and returns its path.
pub(super) fn grow_output(h: &Harness, id: RunId, bytes: usize) -> PathBuf {
    let path = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .output_path(id);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&path)
        .unwrap();
    file.write_all(&vec![b'x'; bytes]).unwrap();
    path
}

/// One tick's read of the unowned outputs, under the service's lock, as the scheduler makes it.
fn bound_tick(h: &Harness) {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.bound_unowned_outputs(&mut inner);
}

/// The reason `holder`'s submit of `key` is denied with; panics when it is not denied.
fn denied(h: &Harness, holder: &str, key: &str) -> String {
    match h.client().call(&h.submit_op(holder, key)).unwrap() {
        Reply::Denied { reason } => reason,
        other => panic!("{holder} {key}: not denied: {other:?}"),
    }
}

/// The `output-bound-unowned` audit lines.
fn past_bound(h: &Harness) -> Vec<Value> {
    events(h, "output-bound-unowned")
}

#[test]
fn a_restart_left_run_past_the_output_bound_is_audited_once_shown_and_its_holder_refused() {
    let mut h = bounded(true);
    child_lives(&h);
    let (a, _) = lost_run(&mut h, |_| {});
    let path = grow_output(&h, a, 2 * BOUND as usize);
    for _ in 0..5 {
        bound_tick(&h);
    }
    let past = past_bound(&h);
    assert_eq!(past.len(), 1, "audited once, however many ticks: {past:?}");
    assert_eq!(past[0]["id"], a.to_string());
    assert_eq!(past[0]["holder"], "ada");
    assert_eq!(past[0]["size"], 2 * BOUND);
    assert_eq!(past[0]["bound"], BOUND);
    assert_eq!(past[0]["signalled"], false);
    let shown = console(&h, "held\n");
    assert!(
        shown.contains(&format!(
            "  output size: {} bytes, past the bound {BOUND}; nothing stops it and it can still \
             grow; holder ada's runs are refused until it is freed",
            2 * BOUND
        )),
        "{shown}"
    );
    assert_eq!(denied(&h, "ada", "k2"), OVER_BOUND);
    h.submit("bo", "k1");
    assert_eq!(
        fs::metadata(&path).unwrap().len(),
        2 * BOUND,
        "the file is untouched"
    );
    still_held_and_silent(&h, a);
    assert_eq!(h.runner.starts(), vec![a]);
}

#[test]
fn a_queued_run_of_a_holder_whose_earlier_output_passes_the_bound_ends_at_the_head() {
    let mut h = bounded(true);
    child_lives(&h);
    let (a, _) = lost_run(&mut h, |_| {});
    // Both slots are held, so ada's next run waits in the queue.
    let queued = h.submit("ada", "k2");
    grow_output(&h, a, 2 * BOUND as usize);
    match h.wait("ada", queued) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(OVER_BOUND));
        }
        other => panic!("no end: {other:?}"),
    }
    assert_eq!(h.runner.starts(), vec![a], "it never started");
    assert_eq!(past_bound(&h).len(), 1);
    let refused = events(&h, "dispatch-refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["id"], queued.to_string());
}

#[test]
fn the_over_bound_refusal_lifts_when_the_leftover_is_freed() {
    let mut h = bounded(true);
    child_lives(&h);
    let (a, a_line) = lost_run(&mut h, |_| {});
    grow_output(&h, a, 2 * BOUND as usize);
    bound_tick(&h);
    assert_eq!(denied(&h, "ada", "k2"), OVER_BOUND);

    // The child and its group end: the tick frees the run, and the refusal goes with it.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
    }
    until("the tick's free", || meta(&h, a).lock_released_at.is_some());
    assert_eq!(releases(&h), vec![a_line]);
    let b = h.submit("ada", "k3");
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "ada's next run takes the freed slot"
    );
    assert_eq!(past_bound(&h).len(), 1);
    h.runner.finish(b);
}

#[test]
fn reconcile_attest_lifts_the_over_bound_refusal() {
    let mut h = bounded(false);
    child_lives(&h);
    let (a, a_line) = lost_run(&mut h, |_| {});
    // The child and its group are gone; a process that left the group holds the output file.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
        procs.outputs = OutputProbe::Real;
    }
    let output = h
        .service
        .as_ref()
        .unwrap()
        .shared
        .lock()
        .store
        .output_path(a);
    let holder = OutputHolder::start(&output);
    grow_output(&h, a, 2 * BOUND as usize);
    bound_tick(&h);
    assert_eq!(denied(&h, "ada", "k2"), OVER_BOUND);
    let out = reconcile(&h, a);
    assert!(out.contains("refused, nothing changed"), "{out}");
    assert_eq!(denied(&h, "ada", "k2"), OVER_BOUND);

    // The attested free, under one hold of the service's lock, so no tick runs between the free
    // and the check: the free itself lifts the refusal.
    {
        let recorded = meta(&h, a);
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        let plan = super::console::assess(shared, &inner, &recorded, true).unwrap();
        assert!(plan.attested);
        shared.free_planned(&mut inner, &recorded, &plan).unwrap();
        assert!(!inner.over_bound_holds("ada"), "the free lifts the refusal");
    }
    assert_eq!(releases(&h), vec![a_line]);
    let b = h.submit("ada", "k3");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.runner.finish(b);
    drop(holder);
}

#[test]
fn a_run_kept_with_its_slot_under_a_live_service_past_the_bound_stays_refused_after_a_restart() {
    let mut h = bounded(true);
    // A process is left in the run's group, so the tick does not free it.
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    let (a, _) = ended_held(
        &h,
        |h, id| h.runner.finish_held(id, fixture::GROUP_LIVE),
        fixture::GROUP_LIVE,
    );
    grow_output(&h, a, 2 * BOUND as usize);
    bound_tick(&h);
    assert_eq!(past_bound(&h).len(), 1);
    assert_eq!(denied(&h, "ada", "k2"), OVER_BOUND);

    h.restart();
    assert!(meta(&h, a).lock_released_at.is_none());
    assert_eq!(denied(&h, "ada", "k3"), OVER_BOUND);
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert!(
        started
            .iter()
            .any(|line| line.contains("its output is past the bound")),
        "{started:?}"
    );
    assert_eq!(past_bound(&h).len(), 2, "each start audits what it finds");
}

#[test]
fn a_run_its_owner_stopped_at_the_bound_and_kept_is_audited_as_signalled() {
    let mut h = bounded(true);
    // A process is left in the run's group, so the tick does not free it.
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(PGID, vec![PID + 1]);
    let (a, _) = ended_held(
        &h,
        |h, id| h.runner.finish_output_stopped(id),
        fixture::CANCELLED,
    );
    grow_output(&h, a, 2 * BOUND as usize);
    bound_tick(&h);
    let past = past_bound(&h);
    assert_eq!(past.len(), 1, "{past:?}");
    assert_eq!(past[0]["id"], a.to_string());
    assert_eq!(past[0]["signalled"], true, "{past:?}");
    assert_eq!(denied(&h, "ada", "k2"), OVER_BOUND);

    h.restart();
    let past = past_bound(&h);
    assert_eq!(past.len(), 2, "{past:?}");
    assert_eq!(past[1]["signalled"], true, "{past:?}");
}

#[test]
fn a_restart_start_line_names_a_leftover_output_past_the_bound() {
    let mut h = bounded(true);
    child_lives(&h);
    let (a, _) = lost_run(&mut h, |h| {
        grow_output(h, h.runner.starts()[0], 2 * BOUND as usize);
    });
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(
        started[0].starts_with(&format!("heavy: {a} (ada) ")),
        "{started:?}"
    );
    assert!(
        started[0].contains(&format!(
            "; its output is past the bound ({} bytes, bound {BOUND}); nothing stops it and it \
             can still grow; holder ada's runs are refused until it is freed",
            2 * BOUND
        )),
        "{started:?}"
    );
    for _ in 0..3 {
        bound_tick(&h);
    }
    assert_eq!(past_bound(&h).len(), 1, "the start's line, never a tick's");
    assert_eq!(denied(&h, "ada", "k2"), OVER_BOUND);
}

#[test]
fn a_restart_left_run_under_the_bound_is_never_audited_and_its_holder_admits() {
    let mut h = bounded(true);
    child_lives(&h);
    let (a, _) = lost_run(&mut h, |_| {});
    grow_output(&h, a, BOUND as usize);
    for _ in 0..5 {
        bound_tick(&h);
    }
    assert!(past_bound(&h).is_empty());
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert!(
        started.iter().all(|line| !line.contains("past the bound")),
        "{started:?}"
    );
    let shown = console(&h, "held\n");
    assert!(!shown.contains("past the bound"), "{shown}");
    h.submit("ada", "k2");
    still_held_and_silent(&h, a);
}

#[test]
fn a_stop_the_runner_could_not_enforce_is_audited_once_with_its_run_its_stop_and_its_tries() {
    let h = bounded(false);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    // The run's own completion hears it through the report trait, as the runner calls it.
    h.runner.unenforced(a, Unenforced::OutputBound, 6);
    h.runner.unenforced(a, Unenforced::RunLimit, 7);
    let lines = events(&h, "stop-unenforced");
    assert_eq!(lines.len(), 2, "one line per stop: {lines:?}");
    for (line, (stop, tries)) in lines.iter().zip([("output-bound", 6), ("max_run_secs", 7)]) {
        assert_eq!(line["id"], a.to_string(), "{line}");
        assert_eq!(line["stop"], stop, "{line}");
        assert_eq!(line["unread_tries"], tries, "{line}");
    }
    assert_eq!(h.audit_events("stop-unenforced", a), 2);
    assert!(h.runner.is_live(a), "the run goes on");
    // The console and the requester's list name both stops while the run lives.
    let bound = "output-bound not enforced after 6 unread tries; still tried every 60s";
    let limit = "max_run_secs not enforced after 7 unread tries; still tried every 60s";
    let shown = console(&h, "held\n");
    assert!(
        shown.contains(&format!("{a} running: {bound}; {limit}")),
        "{shown}"
    );
    let view = h.list_as("ada");
    let row = view
        .running
        .iter()
        .find(|row| row.id == a)
        .expect("ada's run is running");
    let reason = row.reason.as_deref().unwrap_or_default();
    assert!(reason.contains(&format!("{bound}; {limit}")), "{row:?}");
    // A later try that ends the bound with no send clears that stop's note, and only that one.
    h.runner.output_passed(a, 100, 10, false);
    let shown = console(&h, "held\n");
    assert!(shown.contains(&format!("{a} running: {limit}")), "{shown}");
    assert!(!shown.contains(bound), "{shown}");
    let view = h.list_as("ada");
    let row = view
        .running
        .iter()
        .find(|row| row.id == a)
        .expect("ada's run is running");
    let reason = row.reason.as_deref().unwrap_or_default();
    assert!(reason.contains(limit) && !reason.contains(bound), "{row:?}");
    // A try that sends the run's SIGTERM clears every note: neither stop is tried after it.
    h.runner.unenforced(a, Unenforced::OutputBound, 6);
    h.runner.output_passed(a, 100, 10, true);
    let shown = console(&h, "held\n");
    assert!(!shown.contains("not enforced"), "{shown}");
    // Once the run ends, neither names it.
    h.runner.finish(a);
    h.wait("ada", a);
    let shown = console(&h, "held\n");
    assert!(!shown.contains("not enforced"), "{shown}");
}

/// The `leftover-freed` line's evidence of run `id`, the only free the audit holds.
fn only_free(h: &Harness, id: RunId) -> Value {
    let freed = events(h, "leftover-freed");
    assert_eq!(freed.len(), 1, "{freed:?}");
    assert_eq!(freed[0]["id"], id.to_string(), "{freed:?}");
    assert_eq!(freed[0]["by"], "scheduler", "{freed:?}");
    freed[0].clone()
}

#[test]
fn a_run_held_as_no_eof_is_freed_by_the_tick_after_a_restart_once_its_hold_file_reads_free() {
    let mut h = ticking();
    // A process outside the run's group keeps its hold file locked; a member of its group stays
    // until the restart, so the service that ran it frees nothing first.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.holds = HoldProbe::Held;
        procs.groups.insert(PGID, vec![PID + 1]);
    }
    let (a, a_line) = ended_held(
        &h,
        |h, id| h.runner.finish_held(id, fixture::NO_EOF),
        fixture::NO_EOF,
    );
    h.restart();
    assert!(kept_pipes(&h).is_empty(), "a restart keeps no read end");
    h.processes.state.lock().unwrap().groups.clear();
    let b = h.submit("bo", "k1");
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(events(&h, "leftover-freed").is_empty());
    assert_eq!(h.runner.starts(), vec![a]);
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(failed.len(), 1, "audited once: {failed:?}");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains(HOLD_HELD), "{error}");
    let hold = crate::heavy_queue::store::hold_path(&output_of(&h, a));
    assert!(error.contains(&hold.display().to_string()), "{error}");
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("tick: the scheduler frees it on its own once that proof holds")
            && shown.contains("  hold: a process keeps the run's hold file locked now")
            && shown.contains("  waits: a process keeps the run's hold file or output locked"),
        "{shown}"
    );

    // The holder ends: the hold file stands in for the held pipe, and the next tick frees the slot.
    h.processes.state.lock().unwrap().holds = HoldProbe::Free;
    assert_eq!(h.wait_starts(2), vec![a, b], "a tick frees the slot");
    assert_eq!(releases(&h), vec![a_line]);
    let freed = only_free(&h, a);
    assert_eq!(freed["kind"], "held-file-free", "{freed}");
    let evidence = &freed["evidence"];
    assert_eq!(evidence["held"], fixture::NO_EOF, "{evidence}");
    assert_eq!(evidence["group_empty"], true, "{evidence}");
    assert_eq!(evidence["output_free"], true, "{evidence}");
    assert_eq!(evidence["hold_free"], true, "{evidence}");
    assert!(evidence["pipe_eof"].is_null(), "{evidence}");
    h.runner.finish(b);
}

#[test]
fn a_hold_probe_that_fails_is_read_again_at_each_tick_and_the_run_is_freed_once_it_passes() {
    let h = ticking();
    let why = "cannot open the run's hold file: Too many open files (os error 24)";
    h.processes.state.lock().unwrap().holds = HoldProbe::Fails(why.to_string());
    let (a, a_line) = ended_held(
        &h,
        |h, id| h.runner.finish_held(id, fixture::NO_EOF),
        fixture::NO_EOF,
    );
    let b = h.submit("bo", "k1");
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(events(&h, "leftover-freed").is_empty());
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(failed.len(), 1, "audited once: {failed:?}");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains(why), "{error}");
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("tick: the scheduler frees it on its own once that proof holds"),
        "{shown}"
    );

    // The cause passes: the next tick reads the hold file again and frees the slot.
    h.processes.state.lock().unwrap().holds = HoldProbe::Free;
    assert_eq!(h.wait_starts(2), vec![a, b], "a tick frees the slot");
    assert_eq!(releases(&h), vec![a_line]);
    assert_eq!(only_free(&h, a)["kind"], "held-file-free");
    h.runner.finish(b);
}

#[test]
fn a_run_whose_hold_file_is_not_shown_the_childs_is_never_freed_by_the_tick_and_is_audited_once() {
    // A replaced hold file, and an identity file that is missing or does not parse.
    for why in [HOLD_REPLACED, OUTPUT_ID_MISSING, OUTPUT_ID_UNPARSED] {
        not_shown_the_childs_is_attest_only(why);
    }
}

/// A run held as no-eof whose hold probe refuses with `why`, one that no later reading lifts.
fn not_shown_the_childs_is_attest_only(why: &str) {
    let h = ticking();
    // The attested form frees only a lock line in the run's holder form, as a take writes it.
    h.slots.state.lock().unwrap().whole_lines = true;
    h.processes.state.lock().unwrap().holds = HoldProbe::Fails(why.to_string());
    let (a, a_line) = ended_held(
        &h,
        |h, id| h.runner.finish_held(id, fixture::NO_EOF),
        fixture::NO_EOF,
    );
    let b = h.submit("bo", "k1");
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(events(&h, "leftover-freed").is_empty());
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(
        failed.len(),
        1,
        "audited once, however many ticks: {failed:?}"
    );
    assert_eq!(failed[0]["step"], "refused");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains(why), "{why}: {error}");
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("  tick: never; no plain reconcile frees it now")
            && shown.contains(&format!("  hold: {why}")),
        "{why}: {shown}"
    );
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(why)
            && out.contains(&format!("then type reconcile {a} attest")),
        "{out}"
    );

    let out = console(&h, &format!("reconcile {a} attest\n{a}\n"));
    assert!(out.contains("recorded it free on your word"), "{out}");
    assert_eq!(h.wait_starts(2), vec![a, b], "the attested free admits");
    assert_eq!(releases(&h), vec![a_line]);
    let evidence = &last_evidence(&h, a)["evidence"];
    assert_eq!(evidence["kind"], "attested", "{evidence}");
    assert!(evidence["hold_free"].is_null(), "{evidence}");
    h.runner.finish(b);
}

#[test]
fn a_hold_file_replaced_after_a_wait_was_audited_gets_its_own_audit_line_once() {
    let h = ticking();
    h.slots.state.lock().unwrap().whole_lines = true;
    h.processes.state.lock().unwrap().holds = HoldProbe::Held;
    let (a, _) = ended_held(
        &h,
        |h, id| h.runner.finish_held(id, fixture::NO_EOF),
        fixture::NO_EOF,
    );
    for _ in 0..3 {
        tick(&h);
    }
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(failed.len(), 1, "the wait is audited once: {failed:?}");
    assert!(
        failed[0]["error"]
            .as_str()
            .unwrap_or_default()
            .contains(HOLD_HELD)
    );

    // A cause only the attested reconcile lifts is never hidden behind the wait's line.
    h.processes.state.lock().unwrap().holds = HoldProbe::Fails(HOLD_REPLACED.to_string());
    for _ in 0..3 {
        tick(&h);
    }
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(
        failed.len(),
        2,
        "the replaced file is audited once: {failed:?}"
    );
    let error = failed[1]["error"].as_str().unwrap_or_default();
    assert!(error.contains(HOLD_REPLACED), "{error}");
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(events(&h, "leftover-freed").is_empty());
}

/// One tick under the service's lock, with the hold probe set as `holds` in the same hold of
/// it, so the scheduler's own tick reads none of it. Returns the tick's count of hold reads.
fn tick_reading(h: &Harness, holds: HoldProbe) -> usize {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    let before = {
        let mut procs = h.processes.state.lock().unwrap();
        procs.holds = holds;
        procs.hold_reads
    };
    shared.free_leftovers(&mut inner);
    h.processes.state.lock().unwrap().hold_reads - before
}

#[test]
fn a_hold_file_replaced_between_two_reads_of_one_tick_is_audited_in_its_own_words() {
    // How many times one tick reads the hold file of a run held as no-eof.
    let reads = {
        let h = ticking();
        h.processes.state.lock().unwrap().holds = HoldProbe::Held;
        ended_held(
            &h,
            |h, id| h.runner.finish_held(id, fixture::NO_EOF),
            fixture::NO_EOF,
        );
        tick_reading(&h, HoldProbe::Held)
    };
    assert!(reads > 1, "one tick reads the hold file {reads} times");
    // The file is replaced after each of those reads in turn.
    for held in 0..reads {
        let h = ticking();
        h.processes.state.lock().unwrap().holds = HoldProbe::Held;
        let (a, _) = ended_held(
            &h,
            |h, id| h.runner.finish_held(id, fixture::NO_EOF),
            fixture::NO_EOF,
        );
        tick_reading(&h, HoldProbe::Held);
        let then = HOLD_REPLACED.to_string();
        tick_reading(&h, HoldProbe::HeldThenFails { held, then });
        let failed = events(&h, "leftover-check-failed");
        let newest = failed.last().map(|line| line["error"].to_string());
        assert!(
            newest
                .as_deref()
                .unwrap_or_default()
                .contains(HOLD_REPLACED),
            "replaced after {held} of {reads} reads: {failed:?}"
        );
        assert!(meta(&h, a).lock_released_at.is_none());
    }
}

#[test]
fn a_lock_line_not_the_holder_line_is_audited_unmarked_past_a_replaced_hold_file() {
    let mut h = ticking();
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    // A line with no token is not heavy-run's holder line.
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(PID, START + 1);
        procs.holds = HoldProbe::Fails(HOLD_REPLACED.to_string());
    }
    h.restart_after_crash();
    assert!(meta(&h, a).interrupted.is_some());
    for _ in 0..3 {
        tick(&h);
    }
    let failed = events(&h, "leftover-check-failed");
    assert!(!failed.is_empty(), "{failed:?}");
    for line in &failed {
        let error = line["error"].as_str().unwrap_or_default();
        assert!(error.contains("not this run's holder line"), "{failed:?}");
        assert!(!error.contains(HOLD_REPLACED), "{failed:?}");
    }
    let shared = &h.service.as_ref().unwrap().shared;
    assert_eq!(shared.lock().leftover_erred.get(&a), Some(&false));
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(releases(&h).is_empty());
    assert!(events(&h, "leftover-freed").is_empty());
}

#[test]
fn a_run_kept_for_its_group_whose_output_a_process_holds_is_not_freed_though_its_hold_reads_free() {
    let h = ticking();
    // The hold file reads free; a process outside the run's group holds its output.
    h.processes.state.lock().unwrap().outputs = OutputProbe::Held;
    let (a, a_line) = ended_held(
        &h,
        |h, id| h.runner.finish_held(id, fixture::GROUP_LIVE),
        fixture::GROUP_LIVE,
    );
    let b = h.submit("bo", "k1");
    for _ in 0..5 {
        tick(&h);
    }
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(events(&h, "leftover-freed").is_empty());
    let failed = events(&h, "leftover-check-failed");
    assert_eq!(failed.len(), 1, "audited once: {failed:?}");
    let error = failed[0]["error"].as_str().unwrap_or_default();
    assert!(error.contains(OUTPUT_HELD), "{error}");
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed") && out.contains(OUTPUT_HELD),
        "{out}"
    );
    let shown = console(&h, "held\n");
    assert!(
        shown.contains("  output: a process holds the file now")
            && shown.contains("  hold: no process keeps the run's hold file locked now"),
        "{shown}"
    );

    // The holder ends: the next tick frees the slot on the group's proof and both probes.
    h.processes.state.lock().unwrap().outputs = OutputProbe::Free;
    assert_eq!(h.wait_starts(2), vec![a, b], "a tick frees the slot");
    assert_eq!(releases(&h), vec![a_line]);
    let freed = only_free(&h, a);
    assert_eq!(freed["kind"], "held-group-ended", "{freed}");
    assert_eq!(freed["evidence"]["output_free"], true, "{freed}");
    assert_eq!(freed["evidence"]["hold_free"], true, "{freed}");
    h.runner.finish(b);
}

/// The newest `reconcile-evidence` line of run `id`.
fn last_evidence(h: &Harness, id: RunId) -> Value {
    events(h, "reconcile-evidence")
        .into_iter()
        .rfind(|line| line["id"] == id.to_string())
        .unwrap_or_else(|| panic!("no reconcile-evidence line of {id}"))
}

#[test]
fn a_plain_reconcile_after_a_restart_frees_a_no_eof_run_on_its_hold_file_and_names_it_while_held() {
    let mut h = Harness::start(&["ada", "bo"]);
    h.processes.state.lock().unwrap().holds = HoldProbe::Held;
    child_lives(&h);
    let (a, a_line) = ended_held(
        &h,
        |h, id| h.runner.finish_held(id, fixture::NO_EOF),
        fixture::NO_EOF,
    );
    h.restart();
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed") && out.contains("still lives"),
        "{out}"
    );
    // The child is gone, but its group still lists a member.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.starts.clear();
        procs.groups.insert(PGID, vec![PID + 1]);
    }
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("process group {PGID} still lists members")),
        "{out}"
    );
    // The child and its group are gone; a process keeps the run's hold file locked.
    h.processes.state.lock().unwrap().groups.clear();
    let hold = crate::heavy_queue::store::hold_path(&output_of(&h, a));
    let out = reconcile(&h, a);
    assert!(
        out.contains("refused, nothing changed")
            && out.contains(HOLD_HELD)
            && out.contains(&hold.display().to_string())
            && out.contains(&format!("then type reconcile {a} attest")),
        "{out}"
    );
    assert!(releases(&h).is_empty());

    h.processes.state.lock().unwrap().holds = HoldProbe::Free;
    let out = reconcile(&h, a);
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert_eq!(releases(&h), vec![a_line]);
    assert_eq!(
        outcomes(&h, a),
        vec!["refused", "refused", "refused", "released"]
    );
    let evidence = &last_evidence(&h, a)["evidence"];
    assert_eq!(evidence["kind"], "held-file-free", "{evidence}");
    assert_eq!(evidence["group_empty"], true, "{evidence}");
    assert!(evidence["pid_start_now"].is_null(), "{evidence}");
    assert_eq!(evidence["output_free"], true, "{evidence}");
    assert_eq!(evidence["hold_free"], true, "{evidence}");
    assert!(evidence["pipe_eof"].is_null(), "{evidence}");
}

#[test]
fn the_attested_reconcile_frees_a_held_or_unproven_hold_file_once_the_child_and_group_are_gone() {
    let probes: [(HoldProbe, Value); 2] = [
        (HoldProbe::Held, json!(false)),
        (HoldProbe::Fails(HOLD_REPLACED.to_string()), Value::Null),
    ];
    for (probe, read) in probes {
        for held in [fixture::NO_EOF, fixture::GROUP_LIVE] {
            let h = Harness::start(&["ada", "bo"]);
            // The attested form frees only a lock line in the run's holder form.
            h.slots.state.lock().unwrap().whole_lines = true;
            h.processes.state.lock().unwrap().holds = probe.clone();
            child_lives(&h);
            let (a, a_line) = ended_held(&h, |h, id| h.runner.finish_held(id, held), held);
            let attest = || console(&h, &format!("reconcile {a} attest\n{a}\n"));
            let out = attest();
            assert!(
                out.contains("refused, nothing changed")
                    && out.contains(&format!(
                        "pid {PID} with its recorded start time, still runs"
                    )),
                "{held}: {out}"
            );
            {
                let mut procs = h.processes.state.lock().unwrap();
                procs.starts.clear();
                procs.groups.insert(PGID, vec![PID + 1]);
            }
            let out = attest();
            assert!(
                out.contains(&format!("process group {PGID} still lists members")),
                "{held}: {out}"
            );
            h.processes.state.lock().unwrap().groups.clear();
            let out = attest();
            assert!(
                out.contains("recorded it free on your word"),
                "{held}: {out}"
            );
            assert_eq!(releases(&h), vec![a_line], "{held}");
            let evidence = &last_evidence(&h, a)["evidence"];
            assert_eq!(evidence["kind"], "attested", "{held}: {evidence}");
            assert_eq!(evidence["overrode"], held, "{held}: {evidence}");
            assert_eq!(evidence["hold_free"], read, "{held}: {evidence}");
        }
    }
}
