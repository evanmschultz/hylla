//! A lane's look at, and stop of, its own run, the operator's attested stop of one process the
//! token alone found, and the warnings of a run that runs long or keeps its slot after its main
//! program ended, over the admission tests' harness: a lane's `list` row and `wait` line name
//! what still keeps its own run's slot and another lane counts it only; a lane stops its own running
//! run once, and not another lane's or a queued one; the console's `stop-pid` asks the runner only
//! for a process the view shows as found by the token alone, with the start it was shown with, once;
//! a run past `run_warn_secs` or `leftover_warn_secs` is warned once each, in the audit, the
//! notices and the lane's warnings, and another lane hears none; and `leftover_stop_secs` stops a
//! run whose tracked processes outlive it once, and never one only the token holds. A run whose
//! slot is held with no process found is warned too. An operator job is warned only at its own
//! `operator_warn_secs`, once, and never stopped.

use super::admission_tests::Harness;
use super::reconcile_tests::console;
use super::*;
use crate::heavy_queue::command_runner::{Settling, Straggler, StragglerKind};

/// A view of run processes as the runner reports it, `ended` seconds after its main program
/// ended at unix second `now`: a tracked node, a node the token alone found and a shared daemon.
fn view(now: u64, ended: u64) -> Settling {
    let started = |ago: u64| (now - ago) * 1_000_000;
    Settling {
        reaped_at: now - ended,
        stragglers: vec![
            Straggler {
                pid: 4123,
                program: Some("node".into()),
                start_us: started(720),
                kind: StragglerKind::Tracked,
            },
            Straggler {
                pid: 4130,
                program: Some("node".into()),
                start_us: started(660),
                kind: StragglerKind::TokenOnly,
            },
            Straggler {
                pid: 4200,
                program: Some("sccache".into()),
                start_us: started(180),
                kind: StragglerKind::Shared,
            },
        ],
        group_empty: Some(true),
        output_open: false,
        unread: None,
    }
}

/// A view with the one process the token alone found.
fn token_only(now: u64) -> Settling {
    let mut view = view(now, 0);
    view.stragglers
        .retain(|s| s.kind == StragglerKind::TokenOnly);
    view
}

/// Ada's run, started and live.
fn ada_runs(h: &Harness) -> RunId {
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    a
}

fn stop(h: &Harness, holder: &str, id: RunId) -> Reply {
    let op = Op::Stop {
        from: h.creds[holder].clone(),
        id,
    };
    h.client().call(&op).unwrap()
}

fn warnings(h: &Harness, holder: &str) -> Vec<String> {
    let op = Op::Warnings {
        from: h.creds[holder].clone(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Warnings { lines } => lines,
        other => panic!("{holder}: warnings gave {other:?}"),
    }
}

/// One look of the scheduler's warnings at unix second `now`; the runs it stops then.
fn warn_at(h: &Harness, now: u64) -> Vec<RunId> {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.warn_overdue_at(&mut inner, now)
}

fn audit_lines(h: &Harness, event: &str, id: RunId) -> Vec<Value> {
    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["event"] == event && line["id"] == id.to_string())
        .collect()
}

/// `holder`'s notices of `kind`, as its session looks at them.
fn notices_of(h: &Harness, holder: &str, kind: EventKind) -> Vec<Record> {
    let op = Op::Notices {
        from: h.creds[holder].clone(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Notices { records } => records
            .into_iter()
            .filter(|r| r.event.kind == kind)
            .collect(),
        other => panic!("{holder}: notices gave {other:?}"),
    }
}

#[test]
fn a_lanes_own_list_and_wait_name_what_keeps_its_slot_and_another_lane_counts_it_only() {
    let h = Harness::start_edited(&["ada", "bo"], |_, _| {});
    let a = ada_runs(&h);
    let own = h.list_as("ada");
    assert_eq!(own.running.len(), 1);
    assert_eq!(own.running[0].reason, None, "the main program still runs");
    let now = unix_now();
    h.runner.settling(a, view(now, 240));
    let own = h.list_as("ada");
    let reason = own.running[0].reason.clone().unwrap();
    assert!(
        reason.starts_with("main program ended 4m ago; 2 processes of the run still live: "),
        "{reason}"
    );
    for each in [
        "4123 node 12m (tracked)",
        "4130 node 11m (token only)",
        "4200 sccache 3m (shared, left alone)",
    ] {
        assert!(reason.contains(each), "{each}: {reason}");
    }
    let other = h.list_as("bo");
    assert!(other.running.is_empty());
    assert_eq!(other.others.running, 1);
    let shown = serde_json::to_string(&other).unwrap();
    assert!(
        !shown.contains("4123"),
        "another lane sees counts only: {shown}"
    );

    let mut heard = Vec::new();
    let reply = h
        .client()
        .wait(&h.creds["ada"], a, Some(1), |line| heard.push(line.clone()))
        .unwrap();
    assert!(matches!(reply, Reply::Timeout { .. }), "{reply:?}");
    let hold = heard.iter().find_map(|line| match line {
        Reply::Waiting { hold, .. } => hold.clone(),
        _ => None,
    });
    let hold = hold.expect("a waiting line with the view");
    assert!(hold.contains("4130 node 11m (token only)"), "{hold}");

    let held = console(&h, "held\n");
    assert!(
        held.contains(&format!("{a} running: main program ended")),
        "{held}"
    );
    h.runner.finish(a);
    assert!(h.list_as("ada").running.is_empty());
}

#[test]
fn a_lane_stops_its_own_running_run_once_and_not_another_lanes_or_a_queued_one() {
    let h = Harness::start(&["ada", "bo"]);
    *h.runner.cancellable.lock().unwrap() = true;
    // Both slots busy, so the run stays queued.
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    match stop(&h, "ada", a) {
        Reply::Denied { reason } => {
            assert!(
                reason.contains("is queued") && reason.contains("heavy cancel"),
                "{reason}"
            );
        }
        other => panic!("a queued run's stop: {other:?}"),
    }
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.wait_starts(1), vec![a]);
    match stop(&h, "bo", a) {
        Reply::Denied { reason } => assert_eq!(reason, NO_SUCH_RUN),
        other => panic!("another lane's stop: {other:?}"),
    }
    assert!(h.runner.cancels.lock().unwrap().is_empty());
    match stop(&h, "ada", a) {
        Reply::Acted { text, .. } => assert!(text.contains("asked its runner to end it"), "{text}"),
        other => panic!("the lane's stop: {other:?}"),
    }
    assert_eq!(*h.runner.cancels.lock().unwrap(), vec![a]);
    match stop(&h, "ada", a) {
        Reply::Acted { text, .. } => assert!(text.contains("already asked"), "{text}"),
        other => panic!("the stop again: {other:?}"),
    }
    assert_eq!(*h.runner.cancels.lock().unwrap(), vec![a], "asked once");
    let intent = audit_lines(&h, "run-stop-intent", a);
    assert_eq!(intent[0]["by"], "lane:ada", "{intent:?}");
    h.runner.finish_cancelled(a, Some(0));
}

#[test]
fn a_queued_runs_wait_and_list_row_name_its_place_and_why_the_first_waits() {
    let h = Harness::start_edited(&["ada", "bo"], |_, _| {});
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let a = h.submit("ada", "k1");
    let b = h.submit("bo", "k1");
    let busy = "all 2 slots busy";
    let behind = format!("queued behind 1 run; the first waits: {busy}");
    for (who, id, want) in [("ada", a, busy), ("bo", b, behind.as_str())] {
        let mut holds = Vec::new();
        let reply = h
            .client()
            .wait(&h.creds[who], id, Some(1), |line| {
                if let Reply::Waiting {
                    hold: Some(hold), ..
                } = line
                {
                    holds.push(hold.clone());
                }
            })
            .unwrap();
        assert!(matches!(reply, Reply::Timeout { .. }), "{reply:?}");
        assert!(!holds.is_empty(), "{id}: no reason heard");
        assert!(holds.iter().all(|hold| hold == want), "{id}: {holds:?}");
        let rows = h.list_as(who).queued;
        assert_eq!(rows.len(), 1, "{who}: {rows:?}");
        assert_eq!(rows[0].id, id);
        assert_eq!(rows[0].reason.as_deref(), Some(want), "{who}");
    }
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.runner.finish(a);
    h.runner.finish(b);
}

#[test]
fn stop_pid_asks_the_runner_only_for_a_process_the_token_alone_found_as_shown_and_once() {
    let h = Harness::start(&["ada"]);
    let a = ada_runs(&h);
    let shown = view(unix_now(), 30);
    h.runner.settling(a, shown.clone());
    let cases = [(4123, "is a tracked process"), (4200, "is a shared daemon")];
    for (pid, why) in cases {
        let out = console(&h, &format!("stop-pid {a} {pid} attest\n{pid}\n"));
        assert!(out.contains(why), "{pid}: {out}");
    }
    let out = console(&h, &format!("stop-pid {a} 9999 attest\n"));
    assert!(
        out.contains("is no process the run's view shows now"),
        "{out}"
    );
    let out = console(&h, &format!("stop-pid {a} 4130 attest\n4131\n"));
    assert!(out.contains("not confirmed"), "{out}");
    assert!(h.runner.pid_stops.lock().unwrap().is_empty());

    let out = console(&h, &format!("stop-pid {a} 4130 attest\n4130\n"));
    assert!(
        out.contains("asked its runner to send pid 4130 one SIGTERM"),
        "{out}"
    );
    let start = shown.stragglers[1].start_us;
    assert_eq!(*h.runner.pid_stops.lock().unwrap(), vec![(a, 4130, start)]);
    let out = console(&h, &format!("stop-pid {a} 4130 attest\n4130\n"));
    assert!(out.contains("already asked"), "{out}");
    assert_eq!(h.runner.pid_stops.lock().unwrap().len(), 1, "asked once");
    // A start other than the one shown names another process.
    let refused = h.service.as_ref().unwrap().shared.stop_pid_attest(
        a,
        crate::heavy_queue::protocol::PidStart {
            pid: 4130,
            start_us: start + 1,
        },
        super::console::Actor::Console,
    );
    assert!(
        refused.1.contains("so it is another process"),
        "{}",
        refused.1
    );
    assert_eq!(audit_lines(&h, "pid-stop-intent", a).len(), 5);
    h.runner.finish(a);
}

#[test]
fn a_run_past_its_warning_times_is_warned_once_each_to_its_own_lane_and_never_to_another() {
    let h = Harness::start_edited(&["ada", "bo"], |_, config| {
        config.run_warn_secs = 60;
        config.leftover_warn_secs = 30;
    });
    let a = ada_runs(&h);
    let now = unix_now();
    assert!(warn_at(&h, now).is_empty());
    assert!(warnings(&h, "ada").is_empty());
    assert!(audit_lines(&h, "run-overdue", a).is_empty());

    assert!(warn_at(&h, now + 61).is_empty(), "a warning stops nothing");
    let lines = warnings(&h, "ada");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].contains("(run_warn_secs 60)"), "{lines:?}");
    assert!(
        lines[0].contains("its main program still runs"),
        "{lines:?}"
    );
    assert!(
        lines[0].contains(&format!(
            "heavy stop {a} --checkout {}",
            h.lanes["ada"].display()
        )),
        "{lines:?}"
    );
    assert!(warnings(&h, "bo").is_empty());
    assert_eq!(audit_lines(&h, "run-overdue", a).len(), 1);
    let overdue = notices_of(&h, "ada", EventKind::Overdue);
    assert_eq!(overdue.len(), 1, "{overdue:?}");
    assert!(
        overdue[0].event.body.contains("(run_warn_secs 60)"),
        "{overdue:?}"
    );

    // Its main program ends while a process the token alone found lives on.
    h.runner.settling(a, token_only(now + 61));
    for later in [62, 120] {
        assert!(warn_at(&h, now + later).is_empty());
    }
    assert_eq!(audit_lines(&h, "run-overdue", a).len(), 1, "once");
    assert_eq!(notices_of(&h, "ada", EventKind::Overdue).len(), 1, "once");
    let leftover = audit_lines(&h, "run-leftover", a);
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    let lines = warnings(&h, "ada");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines[1].contains("(leftover_warn_secs 30)"), "{lines:?}");
    assert!(lines[1].contains("stop-pid-attest"), "{lines:?}");
    assert!(lines[1].contains("--pid 4130 --start"), "{lines:?}");
    assert_eq!(notices_of(&h, "ada", EventKind::Leftover).len(), 1);
    assert!(notices_of(&h, "bo", EventKind::Leftover).is_empty());

    h.runner.finish(a);
    assert!(
        warnings(&h, "ada").is_empty(),
        "an ended run has no open warning"
    );
}

#[test]
fn leftover_stop_secs_stops_a_run_whose_tracked_processes_outlive_it_once_and_never_one_the_token_alone_holds()
 {
    let h = Harness::start_edited(&["ada", "bo"], |_, config| {
        config.leftover_stop_secs = Some(10);
    });
    *h.runner.cancellable.lock().unwrap() = true;
    let a = ada_runs(&h);
    let now = unix_now();
    h.runner.settling(a, token_only(now));
    assert!(warn_at(&h, now + 11).is_empty(), "no stop reaches it");
    h.runner.settling(a, view(now, 0));
    assert!(warn_at(&h, now + 9).is_empty(), "not yet");
    let stops = warn_at(&h, now + 11);
    assert_eq!(stops, vec![a]);
    assert!(warn_at(&h, now + 30).is_empty(), "once");
    let shared = &h.service.as_ref().unwrap().shared;
    shared.leftover_stop(a);
    assert_eq!(*h.runner.leftover_stops.lock().unwrap(), vec![a]);
    assert!(
        h.runner.cancels.lock().unwrap().is_empty(),
        "no cancel, so the program's own exit stands"
    );
    let intent = audit_lines(&h, "leftover-stop-intent", a);
    assert_eq!(intent[0]["by"], "service:leftover_stop_secs", "{intent:?}");
    let outcome = audit_lines(&h, "leftover-stop-outcome", a);
    assert_eq!(outcome[0]["outcome"], "asked", "{outcome:?}");
    // The runner ends the run with its program's exit 0 and the stop's reason.
    h.runner.finish_leftovers_stopped(a, &[4123]);
    let meta = shared.lock().store.meta(a).unwrap().unwrap();
    assert_eq!(
        (meta.state, meta.code),
        (State::Ok, Some(0)),
        "a passed run reads ok"
    );
    let reason = meta.reason.unwrap_or_default();
    assert!(
        reason.contains("leftover_stop_secs") && reason.contains("pids 4123"),
        "{reason}"
    );
}

#[test]
fn a_leftover_is_warned_when_no_process_of_the_run_is_found_but_its_slot_is_still_held() {
    let h = Harness::start_edited(&["ada"], |_, config| {
        config.leftover_warn_secs = 30;
    });
    let a = ada_runs(&h);
    let now = unix_now();
    // Nothing found: a process none of the readings reach holds the output, the group still
    // lists a member, and a sweep could not read.
    let mut held = view(now, 0);
    held.stragglers.clear();
    held.group_empty = Some(false);
    held.output_open = true;
    held.unread = Some("pid 77 could not be read".into());
    h.runner.settling(a, held);
    assert!(warn_at(&h, now + 29).is_empty());
    assert!(audit_lines(&h, "run-leftover", a).is_empty(), "not yet");
    assert!(warn_at(&h, now + 30).is_empty(), "a warning stops nothing");
    assert_eq!(audit_lines(&h, "run-leftover", a).len(), 1);
    let lines = warnings(&h, "ada");
    assert_eq!(lines.len(), 1, "{lines:?}");
    for said in [
        "no process of the run was found alive",
        "its process group still lists members",
        "a process still holds its output open",
        "pid 77 could not be read",
        "no stop reaches what keeps it",
    ] {
        assert!(lines[0].contains(said), "{said}: {lines:?}");
    }
    assert_eq!(notices_of(&h, "ada", EventKind::Leftover).len(), 1);
    warn_at(&h, now + 300);
    assert_eq!(audit_lines(&h, "run-leftover", a).len(), 1, "once");
    h.runner.finish(a);
}

#[test]
fn an_operator_job_is_warned_once_at_its_own_number_and_never_stopped() {
    use super::operator_job_tests::{ORCH, gated, harness, meta, root, start, until};
    let h = harness(gated, false);
    assert_eq!(
        (h.config.run_warn_secs, h.config.operator_warn_secs),
        (2_100, 4_200),
        "the defaults"
    );
    let (id, _) = start(&h, "k1");
    until("the job runs", || meta(&h, id).state == State::Running);
    let now = meta(&h, id).started_at.unwrap();
    // Past a lane's run_warn_secs, before the job's own number: nothing.
    for at in [2_200, 4_199] {
        assert!(warn_at(&h, now + at).is_empty(), "{at}: no stop");
        assert!(audit_lines(&h, "run-overdue", id).is_empty(), "{at}");
        assert!(notices_of(&h, ORCH, EventKind::Overdue).is_empty(), "{at}");
    }
    // At it: one audit line and one notice to each operator, and still no stop.
    assert!(
        warn_at(&h, now + 4_200).is_empty(),
        "a warning stops nothing"
    );
    let overdue = audit_lines(&h, "run-overdue", id);
    assert_eq!(overdue.len(), 1, "{overdue:?}");
    let text = overdue[0]["text"].as_str().unwrap();
    for said in [
        "operator job",
        "(operator_warn_secs 4200)",
        "no limit of this service stops an operator job",
        &format!("stop-job {id}"),
    ] {
        assert!(text.contains(said), "{said}: {text}");
    }
    // ORCH's own notice and the copy to the other operator.
    let notices = notices_of(&h, ORCH, EventKind::Overdue);
    assert!(!notices.is_empty(), "no notice");
    assert!(
        notices
            .iter()
            .all(|n| n.event.body.contains("(operator_warn_secs 4200)")),
        "{notices:?}"
    );
    // Once per job run, and never a leftover warning or a stop, however long it runs.
    assert!(warn_at(&h, now + 100_000).is_empty(), "no stop");
    assert_eq!(audit_lines(&h, "run-overdue", id).len(), 1, "once");
    assert!(audit_lines(&h, "run-leftover", id).is_empty());
    assert_eq!(
        notices_of(&h, ORCH, EventKind::Overdue).len(),
        notices.len(),
        "once"
    );
    assert_eq!(meta(&h, id).state, State::Running, "the job still runs");
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(h.wait(ORCH, id), Reply::End { .. }));
}
