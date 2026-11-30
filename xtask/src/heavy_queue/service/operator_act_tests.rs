//! An operator's acts over the socket, over the admission tests' harness and the operator job
//! tests' setups. Every requester that is not an operator hears one fixed text for every action and
//! changes nothing, and a bad reason is refused before any run is read. `cancel-run` ends any
//! holder's queued run and refuses a running one; `stop-run` asks the runner once and refuses a
//! queued run, and one the runner accepted whose wake of the run's owner failed is still asked
//! and keeps its intent; its SIGKILL is audited in one `run-kill` line with the operator's name
//! and reason, and a run a restart left gets nothing from it; `stop-run-attest` sends a run a
//! restart left one SIGTERM, once, only while its leader's pid has its recorded start time, and
//! frees nothing, and refuses a gone or replaced leader, a run this service runs, an ended run
//! and a record with no spawn; `reconcile` frees a run a restart left only
//! where the console would, refusing with the console's own text, and `reconcile-attest` frees
//! one whose spawn was never recorded, or one that ended kept with no recorded proof, and refuses
//! a holder that is not an operator; at the console it refuses a waiting job whose record does
//! not parse, since its clear-job owns the job's hold;
//! `clear-job` cancels a job that waits to start, and `clear-job-attest` lifts a hold no evidence
//! can lift; `stop-job` sends a running job its one SIGTERM. Each act that changed something
//! writes its intent line with the whole reason, the operator, the session and the peer, and is
//! noticed to the operator's own assignment; the same act again answers that it is already done
//! and sends nothing more. Every act on a run whose record does not parse is refused, and `held`
//! names that run. The attested SIGTERM goes through the stand-in table, which counts each send
//! and passes it on only to a group of the test's own.

use super::admission_tests::Harness;
use super::operator_act::{ACT_REASON_MAX, OPERATOR_ONLY};
use super::operator_job_tests::{
    ORCH, OTHER as OPS, accepted, audit_lines, gated, harness, job_holds, job_waits, meta, root,
    sh, spawning_with_no_group, start, starts, until,
};
use super::reconcile_tests::{OTHER, console, reconcile, take_line};
use super::*;
use crate::heavy_queue::fixture_runner as fixture;
use crate::heavy_queue::operator_job::{JOB_CLEARED_BY_OPERATOR, STOPPED_BY_OPERATOR};
use crate::heavy_queue::protocol::OperatorAction;

/// The reason every act in these tests gives.
const WHY: &str = "the gate is blocked behind it; freed for the retro";
/// The child the runner records for ada's run, in its own process group.
const PID: i32 = 4242;
const PGID: i32 = 4242;
const START: u64 = 1_800_000_000_000_000;

/// `who`'s act `action` on run `id`, naming `who` as the holder, with `reason`.
fn act_as(h: &Harness, who: &str, action: OperatorAction, id: RunId, reason: &str) -> Reply {
    let op = Op::OperatorAct {
        credential: h.credential(who),
        holder: who.into(),
        action,
        id,
        reason: reason.into(),
        // The one act that names a process names the run's recorded child.
        pid: (action == OperatorAction::StopPidAttest).then_some(
            crate::heavy_queue::protocol::PidStart {
                pid: PID,
                start_us: START,
            },
        ),
    };
    h.client().call(&op).unwrap()
}

/// The operator's act `action` on run `id`, with [`WHY`].
fn act(h: &Harness, action: OperatorAction, id: RunId) -> Reply {
    act_as(h, ORCH, action, id, WHY)
}

/// The line of an act that changed something or found it already done.
fn acted(reply: Reply) -> String {
    match reply {
        Reply::Acted { text, .. } => text,
        other => panic!("not acted: {other:?}"),
    }
}

fn refused(reply: Reply) -> String {
    match reply {
        Reply::Denied { reason } => reason,
        other => panic!("not refused: {other:?}"),
    }
}

/// Sets or clears the hold every slot check reads, so runs stay queued.
fn hold_slots(h: &Harness, hold: Option<&str>) {
    h.slots.state.lock().unwrap().hold = hold.map(str::to_string);
}

/// The operator's notices of its acts, in order.
fn act_notices(h: &Harness) -> Vec<Record> {
    let op = Op::Notices {
        from: h.creds[ORCH].clone(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Notices { records } => records
            .into_iter()
            .filter(|r| r.event.kind == EventKind::OperatorAct)
            .collect(),
        other => panic!("notices gave {other:?}"),
    }
}

/// The outcome of each attempt `what` (`reconcile`, `job-clear`, `job-stop`, `run-cancel` or
/// `run-stop`) on `id`, in order.
fn outcomes_of(h: &Harness, what: &str, id: RunId) -> Vec<String> {
    audit_lines(h, &format!("{what}-outcome"))
        .into_iter()
        .filter(|line| line["id"] == id.to_string())
        .map(|line| line["outcome"].as_str().unwrap().to_string())
        .collect()
}

/// Checks that every intent line of attempt `what` on `id` names the operator, the whole
/// reason, its session and its peer, and that there are `n`.
fn operator_intents(h: &Harness, what: &str, id: RunId, n: usize) {
    let lines: Vec<Value> = audit_lines(h, &format!("{what}-intent"))
        .into_iter()
        .filter(|line| line["id"] == id.to_string())
        .collect();
    assert_eq!(lines.len(), n, "{lines:?}");
    for line in lines {
        assert_eq!(line["by"], format!("operator:{ORCH}"), "{line}");
        assert_eq!(line["reason"], WHY, "{line}");
        assert_eq!(line["session"], format!("{ORCH}-session"), "{line}");
        assert_eq!(line["peer_uid"], effective_uid(), "{line}");
        assert!(line.get("peer_pid").is_some(), "{line}");
    }
}

/// Checks that the operator holds exactly one notice per act in `acts` (an action and a run, in
/// order), each on its own assignment and naming the action, the run and the reason.
fn noticed(h: &Harness, acts: &[(OperatorAction, RunId)]) {
    let notices = act_notices(h);
    assert_eq!(notices.len(), acts.len(), "{notices:?}");
    for (record, (action, id)) in notices.iter().zip(acts) {
        let event = &record.event;
        assert_eq!(event.run, *id);
        assert_eq!(
            (event.session.as_str(), event.card.as_str()),
            ("orch-session", "card-orch")
        );
        let head = format!("operator {ORCH} {} {id}: ", action.word());
        assert!(event.body.starts_with(&head), "{}", event.body);
        assert!(
            event.body.ends_with(&format!("; reason: {WHY}")),
            "{}",
            event.body
        );
    }
}

/// Ada's run started in slot 0 with `spawn` as its recorded child, slot 1 carries another claim,
/// and then the whole service crashed and started again. Returns the run and its lock line.
fn lost_run(h: &mut Harness, spawn: Option<(i32, i32, u64)>) -> (RunId, String) {
    *h.runner.spawn.lock().unwrap() = spawn;
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let line = take_line(h, 0);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    h.restart_after_crash();
    assert_eq!(meta(h, a).state, State::Lost);
    (a, line)
}

fn releases(h: &Harness) -> Vec<String> {
    h.slots.state.lock().unwrap().releases.clone()
}

#[test]
fn a_holder_is_refused_with_one_text_for_every_action_and_nothing_changes() {
    let h = harness(gated, false);
    hold_slots(&h, Some("all 2 slots busy"));
    let a = h.submit("ada", "k1");
    for action in OperatorAction::ALL {
        for id in [a, RunId(999)] {
            assert_eq!(refused(act_as(&h, "ada", action, id, WHY)), OPERATOR_ONLY);
        }
        // A holder that names an operator with its own credential hears the same.
        let op = Op::OperatorAct {
            credential: h.credential("ada"),
            holder: ORCH.into(),
            action,
            id: a,
            reason: WHY.into(),
            pid: None,
        };
        assert_eq!(refused(h.client().call(&op).unwrap()), OPERATOR_ONLY);
    }
    assert_eq!(meta(&h, a).state, State::Queued);
    for what in [
        "reconcile",
        "job-clear",
        "job-stop",
        "run-cancel",
        "run-stop",
        "run-stop-attest",
        "job-stop-attest",
    ] {
        assert!(
            audit_lines(&h, &format!("{what}-intent")).is_empty(),
            "{what}"
        );
    }
    assert!(act_notices(&h).is_empty());
    hold_slots(&h, None);
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
}

#[test]
fn a_bad_reason_is_refused_before_any_run_is_read() {
    let h = harness(gated, false);
    hold_slots(&h, Some("all 2 slots busy"));
    let a = h.submit("ada", "k1");
    let long = "x".repeat(ACT_REASON_MAX + 1);
    for reason in ["", "   ", long.as_str(), "two\nlines", "a\ttab"] {
        let why = refused(act_as(&h, ORCH, OperatorAction::CancelRun, a, reason));
        assert!(why.contains("reason"), "{reason:?}: {why}");
    }
    assert_eq!(meta(&h, a).state, State::Queued);
    assert!(audit_lines(&h, "run-cancel-intent").is_empty());
    let longest = "x".repeat(ACT_REASON_MAX);
    let text = acted(act_as(&h, ORCH, OperatorAction::CancelRun, a, &longest));
    assert!(text.contains("cancelled while queued"), "{text}");
    let intents = audit_lines(&h, "run-cancel-intent");
    assert_eq!(
        intents[0]["reason"], longest,
        "the intent line keeps the whole reason"
    );
}

#[test]
fn cancel_run_ends_any_holders_queued_run_and_the_same_act_again_is_already_done() {
    let h = harness(gated, false);
    hold_slots(&h, Some("all 2 slots busy"));
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    let text = acted(act(&h, OperatorAction::CancelRun, a));
    assert_eq!(
        text,
        format!("{a}: cancelled while queued; it never started")
    );
    match h.wait("ada", a) {
        Reply::End {
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } => assert_eq!(reason, CANCELLED_BY_OPERATOR),
        other => panic!("ada's run: {other:?}"),
    }
    assert_eq!(h.ended_notices("ada", a), 1);
    let again = acted(act(&h, OperatorAction::CancelRun, a));
    assert!(again.contains("already cancelled"), "{again}");
    assert_eq!(
        outcomes_of(&h, "run-cancel", a),
        ["cancelled", "already-cancelled"]
    );
    operator_intents(&h, "run-cancel", a, 2);
    noticed(&h, &[(OperatorAction::CancelRun, a)]);
    // Any operator may act, a job's requester or not.
    let text = acted(act_as(&h, OPS, OperatorAction::CancelRun, b, WHY));
    assert!(text.contains("cancelled while queued"), "{text}");
    hold_slots(&h, None);
    let c = h.submit("ada", "k2");
    assert_eq!(h.wait_starts(1), vec![c], "the cancelled runs never start");
    h.runner.finish(c);
}

#[test]
fn cancel_run_refuses_a_running_run_stop_run_a_queued_one_and_both_an_unknown_one() {
    let h = harness(gated, false);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    hold_slots(&h, Some("all 2 slots busy"));
    let b = h.submit("bo", "k1");
    let why = refused(act(&h, OperatorAction::CancelRun, a));
    assert!(why.contains("not queued"), "{why}");
    assert!(why.contains(&format!("stop-run {a}")), "{why}");
    let why = refused(act(&h, OperatorAction::StopRun, b));
    assert!(why.contains("queued, so it has no process"), "{why}");
    for action in [OperatorAction::CancelRun, OperatorAction::StopRun] {
        let why = refused(act(&h, action, RunId(999)));
        assert!(why.contains("there is no run r999"), "{why}");
    }
    assert!(h.runner.is_live(a), "the run goes on");
    assert!(h.runner.cancels.lock().unwrap().is_empty());
    assert_eq!(meta(&h, b).state, State::Queued);
    assert!(act_notices(&h).is_empty(), "a refusal is noticed to no one");
    h.runner.finish(a);
    hold_slots(&h, None);
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.runner.finish(b);
}

#[test]
fn stop_run_asks_the_runner_once_and_the_run_ends_as_the_runner_decides() {
    let h = harness(gated, false);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    until("the run's start record", || {
        meta(&h, a).state == State::Running
    });
    // A runner that refuses the cancel changes nothing, and the act may be asked again.
    let why = refused(act(&h, OperatorAction::StopRun, a));
    assert!(
        why.contains("refused, nothing sent: this runner cannot cancel"),
        "{why}"
    );
    *h.runner.cancellable.lock().unwrap() = true;
    let text = acted(act(&h, OperatorAction::StopRun, a));
    assert!(text.contains("asked its runner to end it"), "{text}");
    let again = acted(act(&h, OperatorAction::StopRun, a));
    assert!(again.contains("already asked"), "{again}");
    assert_eq!(*h.runner.cancels.lock().unwrap(), vec![a], "asked once");
    h.runner.finish_cancelled(a, Some(128 + libc::SIGTERM));
    match h.wait("ada", a) {
        Reply::End {
            state: State::Cancelled,
            held,
            ..
        } => assert_eq!(held.as_deref(), Some(protocol::CAPACITY_HELD)),
        other => panic!("ada's run: {other:?}"),
    }
    let ended = acted(act(&h, OperatorAction::StopRun, a));
    assert!(ended.contains("ended cancelled"), "{ended}");
    assert_eq!(*h.runner.cancels.lock().unwrap(), vec![a]);
    assert_eq!(
        outcomes_of(&h, "run-stop", a),
        ["refused", "cancel-asked", "already-asked", "already-asked"]
    );
    operator_intents(&h, "run-stop", a, 4);
    noticed(&h, &[(OperatorAction::StopRun, a)]);
}

#[test]
fn stop_run_of_a_run_that_ignores_sigterm_is_killed_and_audited_as_the_operators() {
    use crate::heavy_queue::command_runner::{KillCause, KillProof};
    let h = harness(gated, false);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    until("the run's start record", || {
        meta(&h, a).state == State::Running
    });
    *h.runner.cancellable.lock().unwrap() = true;
    let text = acted(act(&h, OperatorAction::StopRun, a));
    assert!(text.contains("one SIGKILL"), "{text}");
    // The runner's owner found the run still its unreaped child at the grace's end.
    let proof = KillProof {
        pid: PID,
        pgid: PGID,
        recorded_start: START,
        start_now: START,
        ppid: 1234,
    };
    h.runner.killed(a, KillCause::StopRun, &Ok(proof));
    h.runner.finish_cancelled(a, Some(128 + libc::SIGKILL));
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Cancelled,
            ..
        }
    ));
    let kills = audit_lines(&h, "run-kill");
    assert_eq!(kills.len(), 1, "{kills:?}");
    let line = &kills[0];
    assert_eq!(line["id"], a.to_string(), "{line}");
    assert_eq!(line["cause"], "stop-run", "{line}");
    assert_eq!(line["signal"], "SIGKILL", "{line}");
    assert_eq!(line["sent"], true, "{line}");
    assert_eq!(line["reaped"], false, "{line}");
    assert_eq!(
        (&line["pid"], &line["pgid"], &line["ppid"]),
        (&json!(PID), &json!(PGID), &json!(1234)),
        "{line}"
    );
    assert_eq!(line["recorded_start"], START, "{line}");
    assert_eq!(line["start_now"], START, "{line}");
    assert_eq!(line["by"], format!("operator:{ORCH}"), "{line}");
    assert_eq!(line["reason"], WHY, "{line}");
    assert_eq!(line["session"], format!("{ORCH}-session"), "{line}");
}

#[test]
fn a_stop_run_whose_wake_of_the_owner_failed_is_accepted_and_its_sigkill_names_the_operator() {
    use super::console::{Actor, Asker};
    use super::operator_act::Acted;
    use crate::heavy_queue::command_runner::{
        CANCEL_UNWOKEN, KillCause, KillProof, unwoken_cancel,
    };
    let h = harness(gated, false);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    until("the run's start record", || {
        meta(&h, a).state == State::Running
    });
    let session = format!("{ORCH}-session");
    let asker = Asker {
        holder: ORCH,
        session: &session,
        reason: WHY,
        peer_uid: effective_uid(),
        peer_pid: None,
    };
    let shared = &h.service.as_ref().unwrap().shared;
    // The runner accepted the cancel, and its post to the run's owner failed.
    let failed = std::io::Error::from_raw_os_error(libc::EBADF);
    let (acted, text) = shared.stop_run_with(a, Actor::Operator(&asker), |id| {
        Err(unwoken_cancel(id, &failed))
    });
    assert_eq!(acted, Acted::Changed, "{text}");
    assert!(text.contains("asked its runner to end it"), "{text}");
    assert!(
        text.contains("its wake of the run's owner failed, so the owner takes it at its next look"),
        "{text}"
    );
    assert!(
        shared.lock().run_stops.contains_key(&a),
        "the operator's intent stays with the run"
    );
    let outcomes = audit_lines(&h, "run-stop-outcome");
    let last = outcomes.last().expect("an outcome line");
    assert_eq!(last["outcome"], "cancel-asked", "{last}");
    let reason = last["reason"].as_str().unwrap_or_default();
    assert!(reason.starts_with(CANCEL_UNWOKEN), "{last}");
    // The owner found the run still its unreaped child at the grace's end.
    let proof = KillProof {
        pid: PID,
        pgid: PGID,
        recorded_start: START,
        start_now: START,
        ppid: 1234,
    };
    h.runner.killed(a, KillCause::StopRun, &Ok(proof));
    h.runner.finish_cancelled(a, Some(128 + libc::SIGKILL));
    assert!(matches!(
        h.wait("ada", a),
        Reply::End {
            state: State::Cancelled,
            ..
        }
    ));
    let kills = audit_lines(&h, "run-kill");
    assert_eq!(kills.len(), 1, "{kills:?}");
    assert_eq!(kills[0]["by"], format!("operator:{ORCH}"), "{kills:?}");
    assert_eq!(kills[0]["reason"], WHY, "{kills:?}");
}

#[test]
fn stop_run_of_a_run_a_restart_left_sends_nothing_and_says_why() {
    let mut h = harness(gated, false);
    let (a, _) = lost_run(&mut h, Some((PID, PGID, START)));
    *h.runner.cancellable.lock().unwrap() = true;
    let why = refused(act(&h, OperatorAction::StopRun, a));
    assert!(why.contains("refused, nothing sent"), "{why}");
    assert!(why.contains("has ended lost"), "{why}");
    assert!(
        h.runner.cancels.lock().unwrap().is_empty(),
        "the runner was not asked"
    );
    assert!(audit_lines(&h, "run-kill").is_empty());
    assert_eq!(outcomes_of(&h, "run-stop", a), ["refused"]);
}

/// A child of this test, `sleep` in a process group of its own, standing in for a run's leader.
/// Dropped while it still runs, it is killed and reaped.
struct OwnChild(std::process::Child);

impl OwnChild {
    fn spawn() -> Self {
        use std::os::unix::process::CommandExt;
        let child = std::process::Command::new("/bin/sleep")
            .arg("600")
            .process_group(0)
            .spawn()
            .unwrap();
        Self(child)
    }

    fn pid(&self) -> i32 {
        i32::try_from(self.0.id()).unwrap()
    }

    /// The signal that ended it, once it ended.
    fn ended_by(&mut self) -> Option<i32> {
        use std::os::unix::process::ExitStatusExt;
        let mut status = None;
        until("the child's end", || {
            status = self.0.try_wait().unwrap();
            status.is_some()
        });
        status.unwrap().signal()
    }
}

impl Drop for OwnChild {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

#[test]
fn stop_run_attest_sends_a_run_a_restart_left_one_sigterm_once_and_frees_nothing() {
    let mut h = harness(gated, false);
    let mut child = OwnChild::spawn();
    let pid = child.pid();
    {
        let mut state = h.processes.state.lock().unwrap();
        state.starts.insert(pid, START);
        state.own.push(pid);
    }
    let (a, _) = lost_run(&mut h, Some((pid, pid, START)));
    // The plain stop names the attested one for a run a restart left.
    let why = refused(act(&h, OperatorAction::StopRun, a));
    assert!(why.contains(&format!("stop-run-attest {a}")), "{why}");

    let text = acted(act(&h, OperatorAction::StopRunAttest, a));
    assert!(
        text.contains(&format!("{a}: sent group {pid} one SIGTERM on your word")),
        "{text}"
    );
    assert!(text.contains("no SIGKILL follows"), "{text}");
    assert_eq!(child.ended_by(), Some(libc::SIGTERM));
    let again = acted(act(&h, OperatorAction::StopRunAttest, a));
    assert!(again.contains("already sent"), "{again}");
    assert!(again.contains("after another restart"), "{again}");
    assert_eq!(
        h.processes.state.lock().unwrap().terms,
        [pid],
        "one SIGTERM"
    );
    assert_eq!(
        outcomes_of(&h, "run-stop-attest", a),
        ["sigterm-sent", "already-sent"]
    );
    let sent = &audit_lines(&h, "run-stop-attest-outcome")[0];
    assert_eq!(sent["sent"], true, "{sent}");
    assert_eq!(
        (&sent["pid"], &sent["pgid"]),
        (&json!(pid), &json!(pid)),
        "{sent}"
    );
    assert_eq!(sent["recorded_start"], START, "{sent}");
    assert_eq!(sent["start_now"], START, "{sent}");
    let repeat = &audit_lines(&h, "run-stop-attest-outcome")[1];
    assert_eq!(repeat["sent"], false, "{repeat}");
    operator_intents(&h, "run-stop-attest", a, 2);
    noticed(&h, &[(OperatorAction::StopRunAttest, a)]);
    assert!(releases(&h).is_empty(), "the act frees nothing");
    assert!(meta(&h, a).lock_released_at.is_none());
    assert!(audit_lines(&h, "run-kill").is_empty(), "no SIGKILL");
}

#[test]
fn stop_run_attest_sends_nothing_when_the_leader_is_gone_or_has_another_start_time() {
    let mut h = harness(gated, false);
    // The recorded group is the test's own child, and the stand-in only counts a send to it.
    let mut child = OwnChild::spawn();
    let pid = child.pid();
    // Its group still lists a member, which may be a new process's once the leader is gone.
    h.processes
        .state
        .lock()
        .unwrap()
        .groups
        .insert(pid, vec![pid + 1]);
    let (a, _) = lost_run(&mut h, Some((pid, pid, START)));
    let why = refused(act(&h, OperatorAction::StopRunAttest, a));
    assert!(why.contains("refused, nothing sent"), "{why}");
    assert!(why.contains(&format!("pid {pid}, is gone")), "{why}");
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "the leader got no signal"
    );
    assert!(why.contains("only a check by hand"), "{why}");
    assert!(why.contains(&format!("reconcile {a} attest")), "{why}");
    h.processes
        .state
        .lock()
        .unwrap()
        .starts
        .insert(pid, START + 1);
    let why = refused(act(&h, OperatorAction::StopRunAttest, a));
    assert!(why.contains("so it is another process"), "{why}");
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "the leader got no signal"
    );
    assert_eq!(
        outcomes_of(&h, "run-stop-attest", a),
        ["refused", "refused"]
    );
    assert!(
        h.processes.state.lock().unwrap().terms.is_empty(),
        "nothing was sent"
    );
    let other = &audit_lines(&h, "run-stop-attest-outcome")[1];
    assert_eq!(other["sent"], false, "{other}");
    assert_eq!(other["start_now"], START + 1, "{other}");
    assert_eq!(other["recorded_start"], START, "{other}");
    operator_intents(&h, "run-stop-attest", a, 2);
    assert!(act_notices(&h).is_empty(), "a refusal is noticed to no one");
}

#[test]
fn stop_run_attest_refuses_a_run_this_service_runs_an_ended_run_and_a_holder() {
    let h = harness(gated, false);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let why = refused(act(&h, OperatorAction::StopRunAttest, a));
    assert!(why.contains(&format!("stop-run {a} stops it")), "{why}");
    let why = refused(act(&h, OperatorAction::StopJobAttest, a));
    assert!(why.contains("not an operator job's run"), "{why}");
    assert_eq!(
        refused(act_as(&h, "ada", OperatorAction::StopRunAttest, a, WHY)),
        OPERATOR_ONLY
    );
    h.runner.finish(a);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let why = refused(act(&h, OperatorAction::StopRunAttest, a));
    assert!(why.contains("no restart found it live"), "{why}");
    assert_eq!(
        outcomes_of(&h, "run-stop-attest", a),
        ["refused", "refused"]
    );
    assert_eq!(outcomes_of(&h, "job-stop-attest", a), ["refused"]);
    operator_intents(&h, "run-stop-attest", a, 2);
    assert!(act_notices(&h).is_empty());
}

#[test]
fn stop_run_attest_refuses_a_run_a_restart_left_with_no_recorded_spawn() {
    let mut h = harness(gated, false);
    let (a, _) = lost_run(&mut h, None);
    let why = refused(act(&h, OperatorAction::StopRunAttest, a));
    assert!(why.contains("no spawn of run"), "{why}");
    assert_eq!(outcomes_of(&h, "run-stop-attest", a), ["refused"]);
}

#[test]
fn stop_run_attest_at_the_console_asks_for_the_id_again_and_shows_its_limit() {
    let mut h = harness(gated, false);
    // The recorded group is the test's own child, and the stand-in only counts a send to it.
    let mut child = OwnChild::spawn();
    let pid = child.pid();
    let (a, _) = lost_run(&mut h, Some((pid, pid, START)));
    let out = console(&h, &format!("stop-run {a} attest\nr999\n"));
    assert!(
        out.contains("LIMIT: this service is not the parent"),
        "{out}"
    );
    assert!(
        out.contains(&format!("{a}: not confirmed; nothing changed")),
        "{out}"
    );
    assert_eq!(outcomes_of(&h, "run-stop-attest", a), ["not-confirmed"]);
    let out = console(&h, &format!("stop-run {a} attest\n{a}\n"));
    assert!(out.contains(&format!("pid {pid}, is gone")), "{out}");
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "the leader got no signal"
    );
    assert!(
        h.processes.state.lock().unwrap().terms.is_empty(),
        "nothing was sent"
    );
    let intents = audit_lines(&h, "run-stop-attest-intent");
    assert_eq!(intents.last().unwrap()["by"], "console", "{intents:?}");
}

#[test]
fn stop_run_attest_sends_nothing_while_the_leader_cannot_be_read_and_sends_once_it_can() {
    let mut h = harness(gated, false);
    let mut child = OwnChild::spawn();
    let pid = child.pid();
    {
        let mut state = h.processes.state.lock().unwrap();
        state.starts.insert(pid, START);
        state.own.push(pid);
    }
    let (a, _) = lost_run(&mut h, Some((pid, pid, START)));
    h.processes
        .state
        .lock()
        .unwrap()
        .start_errnos
        .insert(pid, libc::EPERM);
    let why = refused(act(&h, OperatorAction::StopRunAttest, a));
    let unread = format!("pid {pid} cannot be read (errno {})", libc::EPERM);
    assert!(why.contains(&unread), "{why}");
    assert!(
        h.processes.state.lock().unwrap().terms.is_empty(),
        "nothing was sent"
    );
    assert!(
        child.0.try_wait().unwrap().is_none(),
        "the leader got no signal"
    );
    let first = &audit_lines(&h, "run-stop-attest-outcome")[0];
    assert_eq!(first["sent"], false, "{first}");
    assert_eq!(first["read_errno"], libc::EPERM, "{first}");
    assert_eq!(first["start_now"], Value::Null, "{first}");

    // A reading that failed is not the one SIGTERM, so a later reading still sends it.
    h.processes.state.lock().unwrap().start_errnos.clear();
    let text = acted(act(&h, OperatorAction::StopRunAttest, a));
    assert!(
        text.contains(&format!("{a}: sent group {pid} one SIGTERM on your word")),
        "{text}"
    );
    assert_eq!(child.ended_by(), Some(libc::SIGTERM));
    assert_eq!(
        h.processes.state.lock().unwrap().terms,
        [pid],
        "one SIGTERM"
    );
    assert_eq!(
        outcomes_of(&h, "run-stop-attest", a),
        ["refused", "sigterm-sent"]
    );
}

/// Ada's run, ended, whose record a crash left cut off before the service started again, so the
/// new service sets it aside.
pub(super) fn set_aside_run(h: &mut Harness) -> RunId {
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let path = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.run_dir(a).join("meta.json")
    };
    h.service.take().unwrap().stop();
    std::fs::write(&path, b"{ \"id\": cut off").unwrap();
    h.serve();
    a
}

#[test]
fn every_act_on_a_run_whose_record_does_not_parse_is_refused_and_held_names_it() {
    let mut h = harness(gated, false);
    let a = set_aside_run(&mut h);
    // Bo's run, whose claim a crash leaves, is a readable held run beside it.
    h.slots.state.lock().unwrap().whole_lines = true;
    let b = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.restart_after_crash();
    let before = releases(&h);
    let plain = format!("run {a}'s record does not parse or cannot be read (");
    for action in OperatorAction::ALL {
        let why = refused(act(&h, action, a));
        assert!(why.contains(&plain), "{action:?}: {why}");
        assert!(why.contains("no command frees it"), "{action:?}: {why}");
    }
    assert!(h.processes.state.lock().unwrap().terms.is_empty());
    assert_eq!(releases(&h), before, "nothing was freed");
    assert!(act_notices(&h).is_empty(), "a refusal is noticed to no one");

    // The console's attested stop says so before it asks for the id again.
    let out = console(&h, &format!("stop-run {a} attest\n{a}\n"));
    assert!(out.contains(&plain), "{out}");

    // `held` names it and still shows the rest.
    let out = console(&h, "held\n");
    assert!(
        out.contains(&format!(
            "{a} set aside: its record does not parse (it is not valid"
        )),
        "{out}"
    );
    assert!(out.contains(&format!("{b} bo lost slot")), "{out}");
    assert!(!out.contains("cannot list the runs"), "{out}");
    assert!(!out.contains("no held runs"), "{out}");
}

#[test]
fn reconcile_frees_a_run_a_restart_left_only_where_the_console_would_with_its_text() {
    let mut h = harness(gated, false);
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.insert(PGID, vec![PID, PID + 1]);
        procs.starts.insert(PID, START);
    }
    let (a, a_line) = lost_run(&mut h, Some((PID, PGID, START)));
    let b = h.submit("bo", "k1");

    // The child itself still lives.
    let why = refused(act(&h, OperatorAction::Reconcile, a));
    assert!(why.contains("still lives"), "{why}");
    assert!(
        reconcile(&h, a).contains(&why),
        "the console refuses with the same text"
    );

    // The child is gone, but its group still lists a member.
    h.processes.state.lock().unwrap().starts.clear();
    let why = refused(act(&h, OperatorAction::Reconcile, a));
    assert!(
        why.contains(&format!("process group {PGID} still lists members")),
        "{why}"
    );
    assert!(
        reconcile(&h, a).contains(&why),
        "the console refuses with the same text"
    );
    assert!(releases(&h).is_empty());
    assert_eq!(h.runner.starts(), vec![a]);

    h.processes.state.lock().unwrap().groups.clear();
    let text = acted(act(&h, OperatorAction::Reconcile, a));
    assert_eq!(text, format!("{a}: released its lock and recorded it free"));
    assert_eq!(releases(&h), vec![a_line]);
    assert_eq!(
        h.wait_starts(2),
        vec![a, b],
        "the next run takes the freed slot"
    );
    let again = acted(act(&h, OperatorAction::Reconcile, a));
    assert!(again.contains("already recorded free"), "{again}");
    assert_eq!(releases(&h).len(), 1);
    // Two console reconciles, then the operator's four acts.
    let by_operator: Vec<Value> = audit_lines(&h, "reconcile-intent")
        .into_iter()
        .filter(|line| line["by"] != "console")
        .collect();
    assert_eq!(by_operator.len(), 4, "{by_operator:?}");
    operator_intents_where(&by_operator);
    noticed(&h, &[(OperatorAction::Reconcile, a)]);
    h.runner.finish(b);
}

/// Checks that each of `lines` names the operator, the whole reason, its session and its peer.
fn operator_intents_where(lines: &[Value]) {
    for line in lines {
        assert_eq!(line["by"], format!("operator:{ORCH}"), "{line}");
        assert_eq!(line["reason"], WHY, "{line}");
        assert_eq!(line["session"], format!("{ORCH}-session"), "{line}");
    }
}

#[test]
fn reconcile_attest_frees_a_run_whose_spawn_was_never_recorded_only_in_its_own_form() {
    let mut h = harness(gated, false);
    let (a, a_line) = lost_run(&mut h, None);
    let why = refused(act(&h, OperatorAction::Reconcile, a));
    assert!(why.contains(&format!("reconcile {a} attest")), "{why}");
    assert!(releases(&h).is_empty());
    let text = acted(act(&h, OperatorAction::ReconcileAttest, a));
    assert!(text.contains("recorded it free on your word"), "{text}");
    assert_eq!(releases(&h), vec![a_line]);
    let attested = audit_lines(&h, "reconcile-intent");
    assert_eq!(attested.last().unwrap()["attest"], true);
    operator_intents(&h, "reconcile", a, 2);
    noticed(&h, &[(OperatorAction::ReconcileAttest, a)]);
}

#[test]
fn reconcile_attest_frees_an_ended_run_kept_with_no_proof_and_refuses_a_holder() {
    let h = harness(gated, false);
    *h.runner.spawn.lock().unwrap() = Some((PID, PGID, START));
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let a_line = take_line(&h, 0);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER.into());
    h.runner.finish_held(a, fixture::WATCH_UNCERTAIN);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));

    // A holder that is not an operator hears the one fixed text, and nothing is read.
    assert_eq!(
        refused(act_as(&h, "ada", OperatorAction::ReconcileAttest, a, WHY)),
        OPERATOR_ONLY
    );
    assert!(audit_lines(&h, "reconcile-intent").is_empty());
    let why = refused(act(&h, OperatorAction::Reconcile, a));
    assert!(why.contains("no proof is recorded"), "{why}");
    assert!(why.contains(&format!("reconcile {a} attest")), "{why}");
    assert!(releases(&h).is_empty());

    let text = acted(act(&h, OperatorAction::ReconcileAttest, a));
    assert_eq!(
        text,
        format!("{a}: released its lock and recorded it free on your word")
    );
    assert_eq!(releases(&h), vec![a_line]);
    assert!(meta(&h, a).lock_released_at.is_some());
    let outcome = audit_lines(&h, "reconcile-outcome").pop().unwrap();
    assert_eq!(outcome["attested"], true, "{outcome}");
    let evidence = audit_lines(&h, "reconcile-evidence").pop().unwrap();
    assert_eq!(evidence["evidence"]["kind"], "attested", "{evidence}");
    assert_eq!(
        evidence["evidence"]["overrode"],
        fixture::WATCH_UNCERTAIN,
        "{evidence}"
    );
    operator_intents(&h, "reconcile", a, 2);
    noticed(&h, &[(OperatorAction::ReconcileAttest, a)]);
}

#[test]
fn reconcile_attest_of_a_waiting_job_whose_record_does_not_parse_leaves_its_hold_to_clear_job() {
    let h = harness(gated, false);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let job = accepted(&h, "k1");
    until("the job's wait", || job_waits(&h));
    let path = super::lost_slots_tests::record_path(&h, job);
    let good = std::fs::read(&path).unwrap();
    super::lost_slots_tests::spoil_record(&h, job);

    // Its record does not parse and no claim of it is in memory, but the job held in memory
    // names it: its clear-job owns that hold, so the attested reconcile frees nothing.
    let out = console(&h, &format!("reconcile {job} attest\n{job}\n"));
    assert!(
        out.contains(&format!(
            "{job}: refused, nothing changed: run {job}'s record"
        )) && out.contains(&format!(
            "; it is the operator job that holds admission, so clear-job {job} owns its hold"
        )),
        "{out}"
    );
    assert!(
        !out.contains("no spawn line of it can be read"),
        "nothing frees, so nothing is told: {out}"
    );
    assert!(releases(&h).is_empty());
    assert_eq!(outcomes_of(&h, "reconcile", job), ["refused"]);
    assert!(job_waits(&h), "the job still waits to start");

    std::fs::write(&path, good).unwrap();
    let text = acted(act(&h, OperatorAction::ClearJob, job));
    assert!(text.contains("it had not started; cancelled"), "{text}");
    assert_eq!(starts(&root(&h)), 0, "the job never started");
    h.runner.finish(a);
}

#[test]
fn clear_job_cancels_a_job_that_waits_to_start_and_the_same_act_again_is_already_done() {
    let h = harness(gated, false);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    let job = accepted(&h, "k1");
    until("the job's wait", || job_waits(&h));
    let text = acted(act(&h, OperatorAction::ClearJob, job));
    assert!(text.contains("it had not started; cancelled"), "{text}");
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } => assert_eq!(reason, JOB_CLEARED_BY_OPERATOR),
        other => panic!("the job's end: {other:?}"),
    }
    assert!(!job_holds(&h));
    let again = acted(act(&h, OperatorAction::ClearJob, job));
    assert!(again.contains("holds nothing"), "{again}");
    assert_eq!(
        outcomes_of(&h, "job-clear", job),
        ["cancelled-pending", "already-cleared"]
    );
    operator_intents(&h, "job-clear", job, 2);
    let cancelled = audit_lines(&h, "operator-job-cancelled");
    assert_eq!(
        cancelled[0]["by"],
        format!("operator:{ORCH}"),
        "{cancelled:?}"
    );
    noticed(&h, &[(OperatorAction::ClearJob, job)]);
    assert_eq!(starts(&root(&h)), 0, "the job never started");
    h.runner.finish(a);
}

#[test]
fn clear_job_attest_lifts_a_hold_no_evidence_can_lift_and_the_plain_form_refuses_as_the_console() {
    let mut h = harness(gated, false);
    let job = spawning_with_no_group(&h);
    h.restart();
    until("the job's hold", || job_holds(&h));
    let why = refused(act(&h, OperatorAction::ClearJob, job));
    assert!(why.contains("no process group was recorded"), "{why}");
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(
        out.contains(&why),
        "the console refuses with the same text: {out}"
    );
    assert!(job_holds(&h));
    let text = acted(act(&h, OperatorAction::ClearJobAttest, job));
    assert!(text.contains("cleared on your word"), "{text}");
    assert!(!job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    noticed(&h, &[(OperatorAction::ClearJobAttest, job)]);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run], "admission opens");
    h.runner.finish(run);
}

/// A job that notes its start, keeps running through a SIGTERM, and exits 3 once `go` comes,
/// waiting at most ten seconds.
fn outlives_a_sigterm(root: &Path) -> Vec<String> {
    sh(&format!(
        "trap 'true' TERM; echo start >> '{}'; i=0; while [ ! -e '{}' ] && [ $i -lt 200 ]; do \
         sleep 0.05; i=$((i+1)); done; exit 3",
        root.join("starts").display(),
        root.join("go").display()
    ))
}

#[test]
fn stop_job_sends_a_running_job_its_one_sigterm_and_the_same_act_again_sends_nothing() {
    let h = harness(outlives_a_sigterm, false);
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    until("the job's start record", || meta(&h, job).pgid.is_some());
    let text = acted(act(&h, OperatorAction::StopJob, job));
    assert_eq!(text, format!("{job}: sent its group one SIGTERM"));
    let again = acted(act(&h, OperatorAction::StopJob, job));
    assert!(again.contains("already sent, by the operator"), "{again}");
    fs::write(root(&h).join("go"), "").unwrap();
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Failed,
            reason: Some(reason),
            ..
        } => assert_eq!(reason, STOPPED_BY_OPERATOR),
        other => panic!("the job's end: {other:?}"),
    }
    assert_eq!(
        outcomes_of(&h, "job-stop", job),
        ["sigterm-sent", "already-sent"]
    );
    operator_intents(&h, "job-stop", job, 2);
    noticed(&h, &[(OperatorAction::StopJob, job)]);
}
