//! Operator jobs through the service, each a real `sh` or `env` child whose every wait is
//! bounded: a permitted requester starts a job once and hears its exit code and its wake; the job
//! starts while the gate's marker and the slots hold; a second job while one runs, or while its
//! marker already stands, is refused and nothing is queued; the same key is one run with one start;
//! a holder's run waits with the fixed hold while the job runs and starts after it; a job that did
//! not start lifts the hold; a marker left past the program, or output a process of the job holds
//! open, keeps that hold until it goes, and past its bound leaves the attested clear open; a
//! restart keeps it while the job's group lives or its marker stands, even once its operator left
//! the config; every refused requester hears one text; and the job's environment is its
//! config's alone. At the console: `stop-job`, typed twice, sends a running job one SIGTERM and the
//! job ends failed whatever its code; a job past its `max_secs` gets the same, and never a
//! SIGKILL; an operator's `stop-job` act sends a job that ignores its SIGTERM one SIGKILL after
//! the grace, audited once with the operator's name and reason, and a job that obeys it none; a
//! recovered job gets no stop from either, and `reconcile` refuses its run in either form;
//! `clear-job` refuses a live job, a standing marker and an unconfirmed retype, and lifts a hold
//! no evidence can lift only in its attested form; and a start recorded during a stop still
//! records the job's group. A job waits to start, holding new admission at once, while an ordinary
//! run is live or an ended one keeps its slot claim, or while its floor does not hold; it shows
//! queued with its fixed text in list and wait, refuses a second request, and is cancelled
//! by `clear-job`, by the scheduler's stop and by a restart; nothing starts once a stop has begun.
//! A strict job behind a live run drains: it is never cancelled at its `max_wait_secs`, every
//! session's hold shows the drain with a count only and the console names the run; the job starts
//! once the run ends, or at its `max_drain_secs` it is cancelled with a count only, its hold lifts
//! and new ordinary runs start beside the live one. That limit counts only the time a live run
//! drains: a wait on a run not yet recorded running counts none of it.
//! A beside job behind its floor is cancelled once its `max_wait_secs` pass; its requester cannot
//! cancel it. A strict job behind a run a restart found alive starts once the
//! console frees that run, or once the scheduler's tick frees it when its child is gone, with no
//! console act; while the child lives the tick cannot free it, and the job gives up at its
//! `max_wait_secs` and ordinary admission reopens. A hold a restart keeps is written on its run's
//! record, so no sweep removes it; once its operator and its job have left the config it stays
//! strict and its record is freed only on the operator's word, whatever its group shows.
//! A kept hold lifts its hold on ordinary admission at its `held_limit_secs`, never a second
//! before, with one audit line, whether it waits on its output, its marker or an attested clear
//! for a job that left the config; its record stays held, the next request is still refused, and
//! a restart keeps its clock. A strict job still live past its `max_secs` lifts it at
//! `max_secs` plus `held_limit_secs` from its start, with nothing signalled, and a job that ended
//! past its `max_secs` keeps its hold only until then, not `held_limit_secs` from its end.
//! A beside job starts while an ordinary run is live and lets ordinary runs go on beside it; only
//! its standing marker holds them, while it runs, after its end and after a restart, and a hold it
//! keeps for another reason still refuses its next request. When its marker is the gate's, sessions
//! see its own text. No request can make a job beside, and a job started strict holds strictly
//! after a restart whose config made it beside. A run on a Tauri crate waits, held and never
//! denied, while the gate's beside job waits or runs with no marker, and starts once it ends; a
//! plain run beside it is admitted, and a job not named as the gate holds no Tauri run.
//! A strict job behind a run whose record does not parse and that no slot names waits on it only
//! within the waiting limit from its first sighting, and starts from the limit on. A strict job
//! behind a live run whose record does not parse waits on it as on any live run that drains and
//! names it, past the waiting limit, until its `max_drain_secs`; once that run ends cleanly its
//! slot is freed, so the job waits on it only within the waiting limit.
//! A strict job behind a slot lock that names a run with no record names it and waits a second
//! short of its `max_wait_secs`, and gives up at it with the lock left as it was. A lock that
//! names a run number this store never gave out is another holder's, and a strict job does not
//! wait on it.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::admission_tests::{GATE_FLOOR, Harness, bo_on_gate, head_look, hold_volume, queue_of};
use super::operator_act_tests::set_aside_run;
use super::reconcile_tests::{OTHER as OTHER_CLAIM, console};
use super::*;
use crate::heavy_queue::config::{Assignment, RunEnv};
use crate::heavy_queue::identity::{GrantRef, Refused};
use crate::heavy_queue::operator_job::{
    DEFAULT_HELD_LIMIT_SECS, DEFAULT_MAX_DRAIN_SECS, DEFAULT_MAX_WAIT_SECS,
    ENDED_BY_EXIT_AND_MARKER, Form, Held, JOB_BUSY, JOB_CLEARED, JOB_DRAINED_TOO_LONG,
    JOB_MARKER_ENV, JOB_MARKER_HOLDS, JOB_NOT_STARTED, JOB_RUNS, JOB_WAITED_TOO_LONG, JOB_WAITS,
    JOB_WAITS_BESIDE, KILLED_BY_OPERATOR, MARKER_STANDS, NO_SUCH_JOB, OUTPUT_OPEN, OperatorJob,
    Phase, STOPPED_AT_CONSOLE, STOPPED_AT_MAX_SECS, STOPPED_BY_OPERATOR, Spawned,
    TAURI_WAITS_FOR_GATE, TEST_KILL_GRACE_MS, drain_hold,
};
use crate::heavy_queue::protocol::{CAPACITY_HELD, OperatorAction};
use crate::heavy_queue::request::{BASE_ENV, OPERATOR_ENV};
use crate::heavy_queue::store::{FailWrite, WriteStep};

/// The job's one requester.
pub(super) const ORCH: &str = "orch";
/// An operator the job does not list.
pub(super) const OTHER: &str = "ops";
pub(super) const JOB: &str = "gate";
const FIXED_KEY: &str = "HQ_JOB_FIXED";
const FIXED_VALUE: &str = "fixed-value";
/// The longest any test waits for a state to come.
const PATIENCE: Duration = Duration::from_secs(10);
/// A submit-job request up to its closing brace.
const SUBMIT_JOB: &str =
    r#"{"op":"submit-job","credential":"x","holder":"orch","job":"gate","key":"k""#;

pub(super) fn sh(script: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script.into()]
}

/// A job that notes its start in `starts`, then exits 3.
pub(super) fn exits_3(root: &Path) -> Vec<String> {
    let starts = root.join("starts");
    sh(&format!("echo start >> '{}'; exit 3", starts.display()))
}

/// A job that notes its start in `starts`, waits for `go` for at most ten seconds, then exits 3.
pub(super) fn gated(root: &Path) -> Vec<String> {
    sh(&format!(
        "echo start >> '{}'; i=0; while [ ! -e '{}' ] && [ $i -lt 200 ]; do sleep 0.05; \
         i=$((i+1)); done; exit 3",
        root.join("starts").display(),
        root.join("go").display()
    ))
}

/// A job that notes its start in `starts`, waits for `go` for at most a minute, far past
/// [`PATIENCE`], then exits 3.
fn gated_a_minute(root: &Path) -> Vec<String> {
    sh(&format!(
        "echo start >> '{}'; i=0; while [ ! -e '{}' ] && [ $i -lt 1200 ]; do sleep 0.05; \
         i=$((i+1)); done; exit 3",
        root.join("starts").display(),
        root.join("go").display()
    ))
}

/// A job that notes its start, leaves a process that holds its output open until `go` comes, for
/// at most ten seconds, and exits 0.
pub(super) fn leaves_its_output_open(root: &Path) -> Vec<String> {
    sh(&format!(
        "echo start >> '{}'; (i=0; while [ ! -e '{}' ] && [ $i -lt 200 ]; do sleep 0.05; \
         i=$((i+1)); done) & exit 0",
        root.join("starts").display(),
        root.join("go").display()
    ))
}

/// A job whose program does not exist, so it never starts.
fn no_program(root: &Path) -> Vec<String> {
    vec![root.join("no-such-program").display().to_string()]
}

/// A job that makes its marker and exits 0, leaving the marker behind.
pub(super) fn leaves_its_marker(root: &Path) -> Vec<String> {
    sh(&format!(
        "touch '{}'; exit 0",
        root.join("job-marker").display()
    ))
}

/// A service whose one operator job runs `argv`, with a marker when `marker` says so, and with
/// credentials for the job's requester and for an operator the job does not list.
pub(super) fn harness(argv: impl FnOnce(&Path) -> Vec<String>, marker: bool) -> Harness {
    harness_with(argv, marker, HARNESS_MAX_SECS)
}

/// The harness job's `max_secs`, which every job needs: long past any test's wait.
const HARNESS_MAX_SECS: u64 = 600;

/// As [`harness`], with the job's `max_secs`.
fn harness_with(argv: impl FnOnce(&Path) -> Vec<String>, marker: bool, max_secs: u64) -> Harness {
    harness_job(argv, marker, |_, job| job.max_secs = Some(max_secs))
}

/// As [`harness`], with the job as `edit` changes it, given the harness's own folder.
pub(super) fn harness_job(
    argv: impl FnOnce(&Path) -> Vec<String>,
    marker: bool,
    edit: impl FnOnce(&Path, &mut OperatorJob),
) -> Harness {
    harness_granted(argv, marker, edit, None, |_, _| {})
}

/// As [`harness_job`], with `check` as the service's grant check when one is given.
fn harness_granted(
    argv: impl FnOnce(&Path) -> Vec<String>,
    marker: bool,
    edit: impl FnOnce(&Path, &mut OperatorJob),
    check: Option<Arc<dyn GrantCheck>>,
    edit_config: impl FnOnce(&Path, &mut Config),
) -> Harness {
    let configure = |root: &Path, config: &mut Config| {
        edit_config(root, config);
        config.run_env = RunEnv::Operator;
        for name in [ORCH, OTHER] {
            let assignment = Assignment {
                session: format!("{name}-session"),
                card: format!("card-{name}"),
            };
            config.operators.insert(name.into(), assignment);
        }
        let mut job = OperatorJob {
            cwd: root.join("main"),
            argv: argv(root),
            env: BTreeMap::from([(FIXED_KEY.to_string(), FIXED_VALUE.to_string())]),
            marker: marker.then(|| root.join("job-marker")),
            marker_wait_secs: 1,
            max_secs: Some(HARNESS_MAX_SECS),
            max_wait_secs: DEFAULT_MAX_WAIT_SECS,
            max_drain_secs: DEFAULT_MAX_DRAIN_SECS,
            held_limit_secs: DEFAULT_HELD_LIMIT_SECS,
            floor_volume: None,
            floor_gib: None,
            requesters: vec![ORCH.into()],
            beside: false,
        };
        edit(root, &mut job);
        config.operator_jobs.insert(JOB.into(), job);
    };
    // Two holders, since one holder has one run at a time.
    let mut h = match check {
        Some(check) => Harness::start_edited_with_grants(&["ada", "bo"], check, configure),
        None => Harness::start_edited(&["ada", "bo"], configure),
    };
    for name in [ORCH, OTHER] {
        let credential = h.issue(&format!("{name}-session"), name);
        h.creds
            .insert(name.into(), Requester::Credential(credential));
    }
    h
}

/// The harness's own folder.
pub(super) fn root(h: &Harness) -> PathBuf {
    h.config.state_dir.parent().unwrap().to_path_buf()
}

/// Asks for `job` with `who`'s credential, naming `holder` as the requester.
fn ask(h: &Harness, who: &str, holder: &str, job: &str, key: &str) -> Reply {
    let op = Op::SubmitJob {
        credential: h.credential(who),
        holder: holder.into(),
        job: job.into(),
        key: key.into(),
    };
    h.client().call(&op).unwrap()
}

/// The run the job's requester gets for `key`, and whether it was a dedup hit.
pub(super) fn start(h: &Harness, key: &str) -> (RunId, bool) {
    match ask(h, ORCH, ORCH, JOB, key) {
        Reply::Submitted { id, dedup, .. } => (id, dedup),
        other => panic!("not submitted: {other:?}"),
    }
}

fn denial(reply: Reply) -> String {
    match reply {
        Reply::Denied { reason } => reason,
        other => panic!("not denied: {other:?}"),
    }
}

/// How many starts the job noted.
pub(super) fn starts(root: &Path) -> usize {
    fs::read_to_string(root.join("starts")).map_or(0, |text| text.lines().count())
}

/// Waits until `done` holds, within [`PATIENCE`].
pub(super) fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "{what} never came");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Every audit line named `event`.
pub(super) fn audit_lines(h: &Harness, event: &str) -> Vec<Value> {
    let text = fs::read_to_string(h.config.state_dir.join(AUDIT_FILE)).unwrap_or_default();
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|line| line["event"] == event)
        .collect()
}

/// Run `id`'s record as the store holds it now.
pub(super) fn meta(h: &Harness, id: RunId) -> Meta {
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.meta(id).unwrap().unwrap()
}

/// Whether every session's admission is held by a strict job: it runs, keeps its hold, or waits,
/// and then perhaps drains live runs.
fn held_by_the_job(h: &Harness) -> bool {
    h.list_as("ada")
        .hold
        .is_some_and(|hold| hold.starts_with(JOB_RUNS))
}

/// Holds every grant.
struct HoldsAll;

impl GrantCheck for HoldsAll {
    fn holds(&self, _session_id: &str, _grant: &GrantRef) -> std::result::Result<(), Refused> {
        Ok(())
    }
}

/// The operator's wait on job run `id`, on a thread of its own, once the service counts it.
fn waiting(h: &Harness, id: RunId) -> thread::JoinHandle<Reply> {
    let from = h.creds[ORCH].clone();
    let mut client = h.client();
    let waiter = thread::spawn(move || {
        client
            .wait(&from, id, Some(PATIENCE.as_secs()), |_| {})
            .unwrap()
    });
    until("the operator's wait", || h.list().waiters == 1);
    waiter
}

#[test]
fn an_operator_wait_whose_credential_is_revoked_meanwhile_gets_a_denial_not_the_end() {
    let h = harness(gated, false);
    let (id, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    let waiter = waiting(&h, id);
    h.revoke(&h.credential(ORCH));
    fs::write(root(&h).join("go"), "").unwrap();
    assert_eq!(
        waiter.join().unwrap(),
        Reply::Denied {
            reason: CREDENTIAL_REFUSED.into(),
        }
    );
    let refused = audit_lines(&h, "identity-refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0]["detail"]
            .as_str()
            .is_some_and(|d| d.contains("revoked")),
        "{refused:?}"
    );
    assert_eq!(starts(&root(&h)), 1);
}

#[test]
fn an_operator_credential_revoked_while_the_wait_sends_status_lines_is_denied_before_the_end() {
    let h = harness(gated, false);
    let (id, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    let (lines, heard) = mpsc::channel();
    let waiter = {
        let from = h.creds[ORCH].clone();
        let mut client = h.client();
        // No timeout of its own: only a status line's check can end this wait early.
        thread::spawn(move || {
            client
                .wait(&from, id, None, |line| {
                    let _ = lines.send(line.clone());
                })
                .unwrap()
        })
    };
    let first = heard.recv_timeout(PATIENCE).expect("a status line");
    assert!(
        matches!(first, Reply::Waiting { id: seen, state: State::Running, .. } if seen == id),
        "{first:?}"
    );
    h.revoke(&h.credential(ORCH));
    assert_eq!(
        waiter.join().unwrap(),
        Reply::Denied {
            reason: CREDENTIAL_REFUSED.into(),
        }
    );
    // The job has not ended: the denial came from a status line's own check.
    assert!(audit_lines(&h, "operator-job-ended").is_empty());
    assert_eq!(h.list().waiters, 0);
    assert_eq!(audit_lines(&h, "identity-refused").len(), 1);
    fs::write(root(&h).join("go"), "").unwrap();
    let again = Requester::Credential(h.issue(&format!("{ORCH}-session"), ORCH));
    let end = h
        .client()
        .wait(&again, id, Some(PATIENCE.as_secs()), |_| {})
        .unwrap();
    assert!(matches!(end, Reply::End { code: Some(3), .. }), "{end:?}");
    assert_eq!(starts(&root(&h)), 1);
}

#[test]
fn an_operator_wait_whose_credential_comes_to_name_another_grant_is_denied_and_the_job_runs_on() {
    let grant = |generation| GrantRef {
        assignment_id: format!("a-{ORCH}"),
        assignee: format!("{ORCH}-session"),
        generation,
        job: JOB.into(),
        card: format!("card-{ORCH}-grant"),
    };
    let check = Arc::new(HoldsAll) as Arc<dyn GrantCheck>;
    let mut h = harness_granted(gated, false, |_, _| {}, Some(check), |_, _| {});
    let credential = h.issue_granted(&format!("{ORCH}-session"), ORCH, grant(1));
    h.creds
        .insert(ORCH.into(), Requester::Credential(credential.clone()));
    let (id, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    let waiter = waiting(&h, id);
    // The issuer now binds the waiting credential to the assignment's next generation.
    h.rebind(&credential, grant(2));
    fs::write(root(&h).join("go"), "").unwrap();
    let reason = "the credential now names another grant";
    assert_eq!(
        waiter.join().unwrap(),
        Reply::Denied {
            reason: reason.into(),
        }
    );
    let refused = audit_lines(&h, "identity-refused");
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0]["reason"], reason);
    // The job runs on to its own end, started once.
    until("the job's end", || {
        !audit_lines(&h, "operator-job-ended").is_empty()
    });
    assert_eq!(audit_lines(&h, "operator-job-ended")[0]["code"], 3);
    assert_eq!(starts(&root(&h)), 1);
}

#[test]
fn a_permitted_requester_starts_the_job_once_and_hears_its_code_and_its_wake() {
    let h = harness(exits_3, false);
    let (id, dedup) = start(&h, "k1");
    assert!(!dedup);
    match h.wait(ORCH, id) {
        Reply::End {
            state: State::Failed,
            code: Some(3),
            reason: Some(reason),
            held: None,
            ..
        } => assert_eq!(reason, ENDED_BY_EXIT_AND_MARKER),
        other => panic!("the job's end: {other:?}"),
    }
    assert_eq!(starts(&root(&h)), 1);
    assert_eq!(h.ended_notices(ORCH, id), 1);
    let op = Op::Notices {
        from: h.creds[ORCH].clone(),
    };
    let Reply::Notices { records } = h.client().call(&op).unwrap() else {
        panic!("the requester's notices did not come");
    };
    let wake: Vec<(&str, &str)> = records
        .iter()
        .filter(|r| r.event.run == id && r.event.kind == EventKind::Ended)
        .map(|r| (r.event.session.as_str(), r.event.card.as_str()))
        .collect();
    assert_eq!(wake, [("orch-session", "card-orch")]);
    let ended = audit_lines(&h, "operator-job-ended");
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["proof"], ENDED_BY_EXIT_AND_MARKER);
    assert_eq!(ended[0]["code"], 3);
    let record = meta(&h, id);
    assert_eq!(record.reason.as_deref(), Some(ENDED_BY_EXIT_AND_MARKER));
    assert_eq!((record.slot, record.lock_line), (None, None));
}

#[test]
fn the_job_starts_while_the_gate_marker_and_the_slots_hold() {
    let h = harness(exits_3, false);
    h.slots.state.lock().unwrap().hold = Some("all 2 slots busy".into());
    fs::write(root(&h).join("gate-e2e-running"), "").unwrap();
    let (id, _) = start(&h, "k1");
    assert!(matches!(h.wait(ORCH, id), Reply::End { code: Some(3), .. }));
    assert_eq!(starts(&root(&h)), 1);
    assert!(h.slots.state.lock().unwrap().takes.is_empty());
}

#[test]
fn a_marker_that_already_stands_refuses_the_job_and_starts_nothing() {
    let h = harness(exits_3, true);
    fs::write(root(&h).join("job-marker"), "").unwrap();
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k1")), JOB_BUSY);
    assert_eq!(starts(&root(&h)), 0);
    assert!(h.list_as(ORCH).finished.is_empty());
    assert!(audit_lines(&h, "operator-job-starting").is_empty());
}

#[test]
fn a_second_request_while_the_job_runs_is_refused_and_nothing_is_queued() {
    let h = harness(gated, false);
    let (id, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    let view = h.list_as(ORCH);
    assert!(view.queued.is_empty(), "{view:?}");
    assert_eq!(view.others.queued, 0, "{view:?}");
    let running: Vec<RunId> = view.running.iter().map(|row| row.id).collect();
    assert_eq!(running, [id]);
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(h.wait(ORCH, id), Reply::End { code: Some(3), .. }));
    assert_eq!(starts(&root(&h)), 1);
    assert_eq!(audit_lines(&h, "operator-job-starting").len(), 1);
}

#[test]
fn the_same_key_is_a_dedup_hit_with_one_start() {
    let h = harness(gated, false);
    let (id, dedup) = start(&h, "k1");
    assert!(!dedup);
    assert_eq!(start(&h, "k1"), (id, true));
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(h.wait(ORCH, id), Reply::End { code: Some(3), .. }));
    assert_eq!(start(&h, "k1"), (id, true));
    assert_eq!(starts(&root(&h)), 1);
    assert_eq!(audit_lines(&h, "operator-job-starting").len(), 1);
}

#[test]
fn a_holders_run_waits_with_the_fixed_hold_while_the_job_runs_and_starts_after() {
    let h = harness(gated, false);
    let (job, _) = start(&h, "k1");
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    // A scheduler tick more: the held head is checked again, and audited no more.
    thread::sleep(Duration::from_millis(1200));
    assert!(h.runner.starts().is_empty());
    let held: Vec<Value> = audit_lines(&h, "held")
        .into_iter()
        .filter(|line| line["reason"] == JOB_RUNS)
        .collect();
    assert_eq!(held.len(), 1, "{held:?}");
    let detail = held[0]["detail"].as_str().unwrap();
    assert!(detail.contains("operator job gate"), "{detail}");
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(h.wait_starts(1), vec![run]);
    h.runner.finish(run);
    assert!(matches!(
        h.wait("ada", run),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn a_job_that_does_not_start_lifts_the_hold() {
    let h = harness(no_program, false);
    let (job, _) = start(&h, "k1");
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Failed,
            code: None,
            reason: Some(reason),
            held: None,
            ..
        } => assert_eq!(reason, JOB_NOT_STARTED),
        other => panic!("the job's end: {other:?}"),
    }
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    h.runner.finish(run);
}

#[test]
fn output_a_process_of_the_job_holds_open_keeps_the_hold_until_it_closes() {
    // A bound past the moment `go` comes, so the output closes within it.
    let h = harness_job(leaves_its_output_open, false, |_, job| {
        job.marker_wait_secs = 10
    });
    let (job, _) = start(&h, "k1");
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Ok,
            code: Some(0),
            reason: Some(reason),
            held,
            ..
        } => {
            assert_eq!(reason, OUTPUT_OPEN);
            assert_eq!(held.as_deref(), Some(CAPACITY_HELD));
        }
        other => panic!("the job's end: {other:?}"),
    }
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    assert!(h.runner.starts().is_empty());
    fs::write(root(&h).join("go"), "").unwrap();
    assert_eq!(h.wait_starts(1), vec![run]);
    let closed = audit_lines(&h, "operator-output-closed");
    assert_eq!(closed.len(), 1, "{closed:?}");
    assert_eq!(closed[0]["eof"], true);
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

#[test]
fn output_held_open_past_its_bound_leaves_the_attested_clear_open() {
    let h = harness(leaves_its_output_open, false);
    let (job, _) = start(&h, "k1");
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(0), .. }
    ));
    until("the output's bound", || {
        audit_lines(&h, "operator-output-overdue").len() == 1
    });
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(out.contains("holds the job's output open"), "{out}");
    assert!(job_holds(&h));
    let out = console(&h, &format!("clear-job {job} attest\n{job}\n"));
    assert!(out.contains("member pid"), "{out}");
    assert!(out.contains("cleared on your word"), "{out}");
    assert!(!job_holds(&h));
    assert_eq!(
        outcomes(&h, "job-clear", job),
        ["refused", "cleared-attested"]
    );
    fs::write(root(&h).join("go"), "").unwrap();
    let pgid = meta(&h, job).pgid.unwrap();
    until("the job's group's end", || {
        crate::heavy_queue::command_runner::group_is_empty(pgid) == Some(true)
    });
}

#[test]
fn a_marker_left_after_the_program_ends_keeps_the_hold_until_it_goes() {
    let h = harness(leaves_its_marker, true);
    let (job, _) = start(&h, "k1");
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Ok,
            code: Some(0),
            reason: Some(reason),
            held,
            ..
        } => {
            assert_eq!(reason, MARKER_STANDS);
            assert_eq!(held.as_deref(), Some(CAPACITY_HELD));
        }
        other => panic!("the job's end: {other:?}"),
    }
    let record = meta(&h, job);
    let why = record.held.as_deref().unwrap_or_default();
    assert!(why.contains("remove the marker"), "{record:?}");
    assert_eq!(record.lock_released_at, None);
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    assert!(h.runner.starts().is_empty());
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(meta(&h, job).lock_released_at.is_some());
    assert_eq!(audit_lines(&h, "operator-hold-lifted").len(), 1);
    h.runner.finish(run);
}

#[test]
fn a_restart_keeps_the_hold_while_the_marker_stands() {
    let mut h = harness(leaves_its_marker, true);
    let (job, _) = start(&h, "k1");
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(0), .. }
    ));
    h.restart();
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert_eq!(started.len(), 1, "{started:?}");
    let way = format!(
        "remove its marker {} by hand",
        root(&h).join("job-marker").display()
    );
    assert!(
        started[0].contains(&way) && !started[0].contains("attest"),
        "every clear is refused while the marker stands: {started:?}"
    );
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    assert_eq!(leftover[0]["held"], true);
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

#[test]
fn a_restart_keeps_the_hold_of_a_live_job_until_its_group_is_empty() {
    let mut h = harness(gated, false);
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    until("the job's start record", || meta(&h, job).pgid.is_some());
    assert!(meta(&h, job).job, "the service marks its job's run a job's");
    h.restart();
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    assert_eq!(leftover[0]["held"], true);
    assert_eq!(leftover[0]["freed"], false);
    assert!(h.runner.starts().is_empty());
    fs::write(root(&h).join("go"), "").unwrap();
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(meta(&h, job).lock_released_at.is_some());
    assert_eq!(audit_lines(&h, "operator-hold-lifted").len(), 1);
    h.runner.finish(run);
    h.restart();
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert_eq!(
        leftover.len(),
        1,
        "a freed run is never listed again: {leftover:?}"
    );
}

#[test]
fn a_restart_keeps_the_hold_of_a_live_job_whose_operator_left_the_config() {
    let mut h = harness(gated, false);
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    until("the job's start record", || meta(&h, job).pgid.is_some());
    h.config.operators.clear();
    h.config.operator_jobs.clear();
    h.restart();
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    assert_eq!(leftover[0]["held"], true);
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    assert!(h.runner.starts().is_empty());
    fs::write(root(&h).join("go"), "").unwrap();
    attested_once_its_group_is_empty(&h, job);
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

/// Waits for job `job`'s recorded group to read empty, then shows that the hold of a job whose
/// marker is not known still refuses a clear on its evidence and holds every run, and lifts it on
/// the operator's word.
fn attested_once_its_group_is_empty(h: &Harness, job: RunId) {
    let pgid = meta(h, job).pgid.unwrap();
    until("the job's group's end", || {
        crate::heavy_queue::command_runner::group_is_empty(pgid) == Some(true)
    });
    let out = console(h, &format!("clear-job {job}\n{job}\n"));
    assert!(out.contains("its marker is not known"), "{out}");
    assert!(job_holds(h) && h.runner.starts().is_empty());
    let out = console(h, &format!("clear-job {job} attest\n{job}\n"));
    assert!(out.contains("cleared on your word"), "{out}");
}

/// A strict job's run that a stopped service left admitting, whose operator then left the config.
/// Its record marks it a job's and it started nothing, so the restart frees it, and the next
/// strict job starts at once instead of waiting on it.
#[test]
fn a_strict_job_never_waits_on_a_job_run_left_admitting_whose_operator_left_the_config() {
    let mut h = harness(exits_3, false);
    let left = job_run_marked_in(&h, OTHER, &[State::Admitting], false);
    assert!(meta(&h, left).job);
    h.config.operators.remove(OTHER);
    h.restart();
    let recorded = meta(&h, left);
    assert_eq!(recorded.interrupted, Some(State::Admitting), "{recorded:?}");
    assert!(recorded.lock_released_at.is_some(), "{recorded:?}");
    assert!(!recorded.lock_open(), "{recorded:?}");
    {
        let shared = &h.service.as_ref().unwrap().shared;
        let inner = shared.lock();
        assert!(
            shared.operator_run(&inner, &recorded),
            "its job mark alone makes it a job's run once its operator left the config"
        );
    }
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert!(
        leftover.iter().any(|line| line["id"] == left.to_string()
            && line["freed"] == true
            && line["held"] == false
            && line["operator_listed"] == false),
        "{leftover:?}"
    );
    assert!(!job_holds(&h));
    let (job, _) = start(&h, "k2");
    assert!(
        matches!(h.wait(ORCH, job), Reply::End { code: Some(3), .. }),
        "the job ran to its own exit"
    );
    assert_eq!(starts(&root(&h)), 1);
}

#[test]
fn a_kept_hold_of_a_job_that_left_the_config_never_frees_its_record_on_its_group_alone() {
    let mut h = harness(leaves_its_marker, true);
    let (job, _) = start(&h, "k1");
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(0), .. }
    ));
    thread_ended(&h);
    h.config.operators.clear();
    h.config.operator_jobs.clear();
    h.restart();
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    assert_eq!(leftover[0]["held"], true);
    assert_eq!(leftover[0]["freed"], false);
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(
        started[0].contains(&format!("clear-job {job} attest")),
        "{started:?}"
    );
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    // The job's program was reaped before the restart, so its group reads empty; with the job
    // gone nothing names the marker it left, so neither is evidence now.
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    attested_once_its_group_is_empty(&h, job);
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

#[test]
fn every_refused_requester_hears_the_one_text_an_unknown_job_does() {
    let h = harness(gated, false);
    let refused = [
        ask(&h, OTHER, OTHER, JOB, "k1"),
        ask(&h, ORCH, ORCH, "no-such-job", "k1"),
        ask(&h, ORCH, OTHER, JOB, "k1"),
        ask(&h, "ada", "ada", JOB, "k1"),
    ];
    for reply in refused {
        assert_eq!(denial(reply), NO_SUCH_JOB);
    }
    assert_eq!(starts(&root(&h)), 0);
    assert!(h.list_as(ORCH).finished.is_empty());
    assert!(audit_lines(&h, "operator-job-starting").is_empty());
}

#[test]
fn the_jobs_environment_holds_its_fixed_values_and_no_key_a_request_could_add() {
    let h = harness(|_| vec!["/usr/bin/env".to_string()], false);
    let (id, _) = start(&h, "k1");
    assert!(matches!(
        h.wait(ORCH, id),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
    let output = output_of(&h, id);
    let env: BTreeMap<&str, &str> = output
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    assert_eq!(env.get(FIXED_KEY), Some(&FIXED_VALUE), "{output}");
    assert_eq!(env.get("PATH"), Some(&h.config.path.as_str()), "{output}");
    for key in env.keys() {
        let allowed = BASE_ENV.contains(key)
            || OPERATOR_ENV.contains(key)
            || ["PATH", FIXED_KEY].contains(key);
        assert!(allowed, "{key} reached the job: {output}");
    }
    // A request carries no environment, folder or argv: the protocol refuses each.
    for extra in [
        r#""env":{"RUST_LOG":"debug"}"#,
        r#""checkout":"/tmp""#,
        r#""argv":["sh"]"#,
    ] {
        let line = format!("{SUBMIT_JOB},{extra}}}");
        assert!(protocol::parse::<Op>(&line).is_err(), "{line}");
    }
    assert!(protocol::parse::<Op>(&format!("{SUBMIT_JOB}}}")).is_ok());
}

/// A job that prints the marker path its environment names, or `unset`.
fn prints_its_marker(_: &Path) -> Vec<String> {
    sh(&format!(
        "printf 'marker=%s\\n' \"${{{JOB_MARKER_ENV}-unset}}\""
    ))
}

/// The output of finished job run `id`.
fn output_of(h: &Harness, id: RunId) -> String {
    let service = h.service.as_ref().unwrap();
    let path = service.shared.lock().store.output_path(id);
    fs::read_to_string(path).unwrap()
}

/// A job that declares a marker gets its path in [`JOB_MARKER_ENV`]; a job with none gets no such
/// key.
#[test]
fn the_jobs_program_hears_its_declared_marker_and_only_then() {
    for declared in [true, false] {
        let h = harness(prints_its_marker, declared);
        let (id, _) = start(&h, "k1");
        assert!(
            matches!(
                h.wait(ORCH, id),
                Reply::End {
                    state: State::Ok,
                    ..
                }
            ),
            "declared {declared}"
        );
        let want = if declared {
            root(&h).join("job-marker").display().to_string()
        } else {
            "unset".to_string()
        };
        assert_eq!(
            output_of(&h, id),
            format!("marker={want}\n"),
            "declared {declared}"
        );
    }
}

/// A job that notes its start, then exits 0 at a SIGTERM, or 3 once `go` comes, waiting at most
/// ten seconds.
fn exits_0_at_a_stop(root: &Path) -> Vec<String> {
    sh(&format!(
        "trap 'exit 0' TERM; echo start >> '{}'; i=0; while [ ! -e '{}' ] && [ $i -lt 200 ]; do \
         sleep 0.05; i=$((i+1)); done; exit 3",
        root.join("starts").display(),
        root.join("go").display()
    ))
}

/// Whether the service keeps an operator job now: one that waits, runs or keeps its hold. For a
/// beside job this is not whether ordinary admission is held.
pub(super) fn job_holds(h: &Harness) -> bool {
    h.service.as_ref().unwrap().shared.lock().operator.is_some()
}

/// Waits until this service's thread for the job has ended.
pub(super) fn thread_ended(h: &Harness) {
    let shared = &h.service.as_ref().unwrap().shared;
    until("the thread's end", || shared.lock().job_thread.is_none());
}

/// The outcome of each console attempt `what` (`job-stop` or `job-clear`) on `id`, in order.
pub(super) fn outcomes(h: &Harness, what: &str, id: RunId) -> Vec<String> {
    audit_lines(h, &format!("{what}-outcome"))
        .into_iter()
        .filter(|line| line["id"] == id.to_string())
        .map(|line| line["outcome"].as_str().unwrap().to_string())
        .collect()
}

/// A run of the job recorded spawning with no child, as a service leaves one that stopped
/// before it recorded the start.
pub(super) fn spawning_with_no_group(h: &Harness) -> RunId {
    job_run_left_in(h, &[State::Admitting, State::Spawning], false)
}

/// A run of the job recorded through `states` in order, as a service leaves one that stopped in
/// the last of them, on a record written without the job mark. Its spawning write marks it
/// started beside when `beside`, as the service's does.
pub(super) fn job_run_left_in(h: &Harness, states: &[State], beside: bool) -> RunId {
    job_run_written(h, ORCH, states, beside, false)
}

/// As [`job_run_left_in`], for `holder`'s run, with the job mark the service's admitting write
/// records.
pub(super) fn job_run_marked_in(
    h: &Harness,
    holder: &str,
    states: &[State],
    beside: bool,
) -> RunId {
    job_run_written(h, holder, states, beside, true)
}

/// The run [`job_run_left_in`] and [`job_run_marked_in`] record, for `holder`, its admitting
/// write marking it a job's when `job`.
fn job_run_written(h: &Harness, holder: &str, states: &[State], beside: bool, job: bool) -> RunId {
    let declared = &h.config.operator_jobs[JOB];
    let spec = RunSpec {
        holder: holder.into(),
        key: "k1".into(),
        session: format!("{holder}-session"),
        grant: None,
        request_hash: crate::heavy_queue::operator_job::request_hash(JOB, holder, "k1"),
        checkout: declared.cwd.clone(),
        argv: declared.argv.clone(),
        env_keys: Vec::new(),
    };
    let mut inner = h.service.as_ref().unwrap().shared.lock();
    let now = unix_now();
    let Ok(Submitted::New(id)) = inner.store.submit(&spec, now) else {
        panic!("the run was not submitted");
    };
    for &state in states {
        let change = Change {
            beside: beside && state == State::Spawning,
            job: job && state == State::Admitting,
            ..Change::default()
        };
        inner.store.set_state(id, state, change, now).unwrap();
    }
    id
}

/// Starts the gated job, then restarts the service while its program runs.
pub(super) fn restarted_while_it_runs(h: &mut Harness) -> RunId {
    let (job, _) = start(h, "k1");
    until("the job's start", || starts(&root(h)) == 1);
    until("the job's start record", || meta(h, job).pgid.is_some());
    h.restart();
    until("the job's hold", || job_holds(h));
    job
}

#[test]
fn a_job_spawned_during_a_stop_records_its_group() {
    let h = harness(exits_3, false);
    let id = spawning_with_no_group(&h);
    let shared = &h.service.as_ref().unwrap().shared;
    shared.stopping.store(true, Ordering::SeqCst);
    let spawned = Spawned {
        pid: 4242,
        start: Some(7),
        control: None,
    };
    shared.job_spawned(id, &spawned);
    let record = meta(&h, id);
    assert_eq!(record.state, State::Running);
    assert_eq!(record.pgid, Some(4242));
    assert_eq!(record.child_start_time, Some(7));
}

#[test]
fn stop_job_needs_the_id_typed_again_then_sends_one_sigterm() {
    let h = harness(gated, false);
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    until("the job's start record", || meta(&h, job).pgid.is_some());
    let out = console(&h, &format!("stop-job {job}\nr999\n"));
    assert!(out.contains("not confirmed"), "{out}");
    thread::sleep(Duration::from_millis(200));
    assert_eq!(meta(&h, job).state, State::Running, "nothing was sent");
    let out = console(&h, &format!("held\nstop-job {job}\n{job}\n"));
    assert!(out.contains("operator job gate run"), "{out}");
    assert!(out.contains("stop-job: may send group"), "{out}");
    assert!(out.contains("sent its group one SIGTERM"), "{out}");
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Failed,
            code: Some(code),
            reason: Some(reason),
            ..
        } => {
            assert_eq!(code, 128 + libc::SIGTERM);
            assert_eq!(reason, STOPPED_AT_CONSOLE);
        }
        other => panic!("the job's end: {other:?}"),
    }
    let out = console(&h, &format!("stop-job {job}\n{job}\n"));
    assert!(out.contains("refused, nothing sent"), "{out}");
    assert_eq!(
        outcomes(&h, "job-stop", job),
        ["not-confirmed", "sigterm-sent", "refused"]
    );
    assert_eq!(starts(&root(&h)), 1);
}

#[test]
fn a_stopped_job_that_exits_0_ends_failed() {
    let h = harness(exits_0_at_a_stop, false);
    let (job, _) = start(&h, "k1");
    // The script notes its start after its trap, so the trap is set before the stop.
    until("the job's start", || starts(&root(&h)) == 1);
    until("the job's start record", || meta(&h, job).pgid.is_some());
    let out = console(&h, &format!("stop-job {job}\n{job}\n"));
    assert!(out.contains("sent its group one SIGTERM"), "{out}");
    match h.wait(ORCH, job) {
        Reply::End {
            state,
            code,
            reason,
            ..
        } => {
            assert_eq!((state, code), (State::Failed, Some(0)));
            assert_eq!(reason.as_deref(), Some(STOPPED_AT_CONSOLE));
        }
        other => panic!("the job's end: {other:?}"),
    }
}

#[test]
fn max_secs_stops_a_hung_job_and_audits_it() {
    let h = harness_with(|_| sh("sleep 30"), false, 1);
    let (job, _) = start(&h, "k1");
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Failed,
            code: Some(code),
            reason: Some(reason),
            ..
        } => {
            assert_eq!(code, 128 + libc::SIGTERM);
            assert_eq!(reason, STOPPED_AT_MAX_SECS);
        }
        other => panic!("the job's end: {other:?}"),
    }
    let intent = audit_lines(&h, "job-stop-intent");
    assert_eq!(intent.len(), 1, "{intent:?}");
    assert_eq!(intent[0]["by"], "max-secs");
    assert_eq!(outcomes(&h, "job-stop", job), ["sigterm-sent"]);
}

#[test]
fn stop_job_refuses_a_job_a_restart_found() {
    let mut h = harness(gated, false);
    let job = restarted_while_it_runs(&mut h);
    let pgid = meta(&h, job).pgid.unwrap();
    let out = console(&h, &format!("stop-job {job}\n{job}\n"));
    assert!(
        out.contains(&format!("group {pgid} is not proven")),
        "{out}"
    );
    assert!(
        out.contains(&format!("clear-job {job} attest lists")),
        "{out}"
    );
    assert!(
        out.contains(&format!("stop-job {job} attest sends")),
        "{out}"
    );
    assert!(!out.contains("kill -TERM"), "{out}");
    assert_eq!(outcomes(&h, "job-stop", job), ["refused"]);
    assert!(starts(&root(&h)) == 1 && job_holds(&h));
    fs::write(root(&h).join("go"), "").unwrap();
    until("the hold's lift", || !job_holds(&h));
}

/// What the operator's `stop-job` acts in these tests give as their reason.
const KILL_WHY: &str = "the gate hangs past its SIGTERM";

/// A job that ignores SIGTERM, notes its start once its trap is set, and exits 3 once `go` comes,
/// waiting at most ten seconds.
fn ignores_sigterm(root: &Path) -> Vec<String> {
    sh(&format!(
        "trap '' TERM; echo start >> '{}'; i=0; while [ ! -e '{}' ] && [ $i -lt 200 ]; do \
         sleep 0.05; i=$((i+1)); done; exit 3",
        root.join("starts").display(),
        root.join("go").display()
    ))
}

/// Sets the grace before an operator's SIGKILL of `job` to `ms` milliseconds.
fn kill_grace_ms(job: &mut OperatorJob, ms: u64) {
    job.env.insert(TEST_KILL_GRACE_MS.into(), ms.to_string());
}

/// The operator's `stop-job` act on run `id`, with [`KILL_WHY`].
fn operator_stops(h: &Harness, id: RunId) -> Reply {
    operator_act(h, OperatorAction::StopJob, id)
}

/// The job's run `id` started, its trap set and its start recorded.
fn started(h: &Harness) -> RunId {
    let (job, _) = start(h, "k1");
    until("the job's start", || starts(&root(h)) == 1);
    until("the job's start record", || meta(h, job).pgid.is_some());
    job
}

/// The control of the job this service runs now.
fn job_control(h: &Harness) -> Arc<JobControl> {
    let shared = &h.service.as_ref().unwrap().shared;
    let control = shared.lock().job_control.clone();
    control.expect("the job's identity is proven").1
}

#[test]
fn an_operators_stop_job_kills_a_job_that_ignores_sigterm_once_after_the_grace() {
    let h = harness_job(ignores_sigterm, false, |_, job| kill_grace_ms(job, 200));
    let job = started(&h);
    let asked = Instant::now();
    match operator_stops(&h, job) {
        Reply::Acted { text, .. } => assert_eq!(text, format!("{job}: sent its group one SIGTERM")),
        other => panic!("not acted: {other:?}"),
    }
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Failed,
            code: Some(code),
            reason: Some(reason),
            ..
        } => {
            assert_eq!(code, 128 + libc::SIGKILL);
            assert_eq!(reason, KILLED_BY_OPERATOR);
        }
        other => panic!("the job's end: {other:?}"),
    }
    assert!(
        asked.elapsed() >= Duration::from_millis(200),
        "the SIGKILL came before its grace"
    );
    let record = meta(&h, job);
    let (pgid, start) = (record.pgid.unwrap(), record.child_start_time.unwrap());
    let kills = audit_lines(&h, "job-kill");
    assert_eq!(kills.len(), 1, "{kills:?}");
    let kill = &kills[0];
    assert_eq!(kill["id"], job.to_string());
    assert_eq!(kill["outcome"], "sigkill-sent");
    assert_eq!(
        (kill["pid"].clone(), kill["pgid"].clone()),
        (pgid.into(), pgid.into())
    );
    assert_eq!(kill["recorded_start"], start);
    assert_eq!(kill["start_now"], start);
    assert_eq!(kill["ppid"], std::process::id());
    assert_eq!(kill["reaped"], false);
    assert_eq!(kill["by"], format!("operator:{ORCH}"));
    assert_eq!(kill["reason"], KILL_WHY);
    assert_eq!(outcomes(&h, "job-stop", job), ["sigterm-sent"]);
    let evidence = audit_lines(&h, "job-stop-evidence");
    assert_eq!(evidence[0]["sigkill_armed"], true, "{evidence:?}");
    assert_eq!(evidence[0]["sigkill_grace_ms"], 200);
    // The service's own record of the kill, so a program that merely exits 137 cannot pass.
    let ended = audit_lines(&h, "operator-job-ended");
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["stopped_by"], "operator", "{ended:?}");
    assert_eq!(ended[0]["sigkill_sent"], true);
    assert_eq!(ended[0]["proof"], KILLED_BY_OPERATOR);
}

#[test]
fn an_operators_stop_job_of_a_job_that_obeys_sigterm_sends_no_sigkill() {
    // Long past the SIGTERM's effect, so the reap comes first.
    let h = harness_job(gated, false, |_, job| kill_grace_ms(job, 10_000));
    let job = started(&h);
    assert!(matches!(operator_stops(&h, job), Reply::Acted { .. }));
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Failed,
            code: Some(code),
            reason: Some(reason),
            ..
        } => {
            assert_eq!(code, 128 + libc::SIGTERM);
            assert_eq!(reason, STOPPED_BY_OPERATOR);
        }
        other => panic!("the job's end: {other:?}"),
    }
    // The job's thread tries the SIGKILL only before the reap, and the reap is done.
    assert!(audit_lines(&h, "job-kill").is_empty());
    assert_eq!(outcomes(&h, "job-stop", job), ["sigterm-sent"]);
}

#[test]
fn the_max_secs_stop_of_a_job_that_ignores_sigterm_never_sends_a_sigkill() {
    let h = harness_job(ignores_sigterm, false, |_, job| {
        job.max_secs = Some(1);
        kill_grace_ms(job, 200);
    });
    let job = started(&h);
    until("the max_secs stop", || {
        outcomes(&h, "job-stop", job) == ["sigterm-sent"]
    });
    let intent = audit_lines(&h, "job-stop-intent");
    assert_eq!(intent[0]["by"], "max-secs", "{intent:?}");
    // Only an operator's stop arms the SIGKILL, so none can come.
    let control = job_control(&h);
    assert!(!control.kill_armed());
    assert!(!control.reaped(), "the job outlived its SIGTERM");
    fs::write(root(&h).join("go"), "").unwrap();
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Failed,
            code: Some(code),
            reason: Some(reason),
            ..
        } => {
            assert_eq!(code, 3, "it ended by itself");
            assert_eq!(reason, STOPPED_AT_MAX_SECS);
        }
        other => panic!("the job's end: {other:?}"),
    }
    assert!(audit_lines(&h, "job-kill").is_empty());
}

#[test]
fn an_operators_stop_job_after_the_max_secs_sigterm_kills_a_job_that_ignores_it() {
    let h = harness_job(ignores_sigterm, false, |_, job| {
        job.max_secs = Some(1);
        kill_grace_ms(job, 200);
    });
    let job = started(&h);
    until("the max_secs stop", || {
        outcomes(&h, "job-stop", job) == ["sigterm-sent"]
    });
    let asked = Instant::now();
    match operator_stops(&h, job) {
        Reply::Acted { text, .. } => {
            assert!(text.contains("already sent, by the max-secs"), "{text}");
            // The SIGKILL may have fired before the reply was read, so only the clause both
            // forms share is pinned here; the unit table pins each whole sentence.
            assert!(text.contains("this act armed one SIGKILL"), "{text}");
            assert!(text.contains("the grace of 200 ms"), "{text}");
        }
        other => panic!("not acted: {other:?}"),
    }
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Failed,
            code: Some(code),
            reason: Some(reason),
            ..
        } => {
            assert_eq!(code, 128 + libc::SIGKILL);
            assert_eq!(reason, KILLED_BY_OPERATOR);
        }
        other => panic!("the job's end: {other:?}"),
    }
    assert!(
        asked.elapsed() >= Duration::from_millis(200),
        "the SIGKILL came before its grace"
    );
    let kills = audit_lines(&h, "job-kill");
    assert_eq!(kills.len(), 1, "{kills:?}");
    assert_eq!(kills[0]["outcome"], "sigkill-sent");
    assert_eq!(kills[0]["by"], format!("operator:{ORCH}"));
    assert_eq!(kills[0]["reason"], KILL_WHY);
    // The end's audit keeps who sent the SIGTERM the SIGKILL followed, and the service's own
    // record of the kill, so a program that merely exits 137 cannot pass.
    let ended = audit_lines(&h, "operator-job-ended");
    assert_eq!(ended.len(), 1, "{ended:?}");
    assert_eq!(ended[0]["stopped_by"], "max-secs");
    assert_eq!(ended[0]["sigkill_sent"], true);
    assert_eq!(ended[0]["proof"], KILLED_BY_OPERATOR);
}

#[test]
fn an_operators_stop_job_of_a_job_a_restart_left_sends_nothing() {
    let mut h = harness_job(ignores_sigterm, false, |_, job| kill_grace_ms(job, 200));
    let job = restarted_while_it_runs(&mut h);
    let pgid = meta(&h, job).pgid.unwrap();
    let why = denial(operator_stops(&h, job));
    assert!(
        why.contains(&format!("group {pgid} is not proven")),
        "{why}"
    );
    assert_eq!(outcomes(&h, "job-stop", job), ["refused"]);
    assert!(audit_lines(&h, "job-kill").is_empty());
    assert!(starts(&root(&h)) == 1 && job_holds(&h));
    fs::write(root(&h).join("go"), "").unwrap();
    until("the hold's lift", || !job_holds(&h));
    assert!(audit_lines(&h, "job-kill").is_empty());
}

/// The operator's act `action` on run `id`, with [`KILL_WHY`].
fn operator_act(h: &Harness, action: OperatorAction, id: RunId) -> Reply {
    let op = Op::OperatorAct {
        credential: h.credential(ORCH),
        holder: ORCH.into(),
        action,
        id,
        reason: KILL_WHY.into(),
        pid: None,
    };
    h.client().call(&op).unwrap()
}

#[test]
fn stop_job_attest_sends_a_restart_left_job_one_sigterm_once_and_its_hold_lifts() {
    let mut h = harness(gated_a_minute, false);
    let job = restarted_while_it_runs(&mut h);
    let recorded = meta(&h, job);
    let (pid, start) = (recorded.pgid.unwrap(), recorded.child_start_time.unwrap());
    assert_eq!(recorded.child_pid, Some(pid));
    // The stand-in table shows the job's real leader with its recorded start time, and lets a
    // SIGTERM reach that group only, since it is this test's own job.
    {
        let mut state = h.processes.state.lock().unwrap();
        state.starts.insert(pid, start);
        state.own.push(pid);
    }
    let out = console(&h, &format!("stop-job {job} attest\n{job}\n"));
    assert!(
        out.contains("LIMIT: this service is not the parent"),
        "{out}"
    );
    assert!(
        out.contains(&format!("{job}: sent group {pid} one SIGTERM on your word")),
        "{out}"
    );
    assert!(out.contains("no SIGKILL follows"), "{out}");
    // The job's own loop runs a minute, so a lift within PATIENCE comes only from its SIGTERM.
    until("the hold's lift", || !job_holds(&h));
    assert!(!root(&h).join("go").exists());
    let again = console(&h, &format!("stop-job {job} attest\n{job}\n"));
    assert!(again.contains("already sent"), "{again}");
    assert_eq!(
        h.processes.state.lock().unwrap().terms,
        [pid],
        "one SIGTERM"
    );
    assert_eq!(
        outcomes(&h, "job-stop-attest", job),
        ["sigterm-sent", "already-sent"]
    );
    let sent = &audit_lines(&h, "job-stop-attest-outcome")[0];
    assert_eq!(sent["sent"], true, "{sent}");
    assert_eq!(
        (&sent["pid"], &sent["pgid"]),
        (&json!(pid), &json!(pid)),
        "{sent}"
    );
    assert_eq!(sent["recorded_start"], start, "{sent}");
    assert_eq!(sent["start_now"], start, "{sent}");
    let intents = audit_lines(&h, "job-stop-attest-intent");
    assert_eq!(intents.len(), 2, "{intents:?}");
    assert!(
        intents.iter().all(|line| line["by"] == "console"),
        "{intents:?}"
    );
    assert!(audit_lines(&h, "job-kill").is_empty(), "no SIGKILL");
}

#[test]
fn stop_job_attest_refuses_a_job_this_service_runs_and_names_stop_job() {
    let h = harness(gated, false);
    let job = started(&h);
    let why = denial(operator_act(&h, OperatorAction::StopJobAttest, job));
    assert!(why.contains(&format!("stop-job {job} stops it")), "{why}");
    assert!(why.contains("refused, nothing sent"), "{why}");
    let why = denial(operator_act(&h, OperatorAction::StopRunAttest, job));
    assert!(why.contains(&format!("stop-job {job} attest")), "{why}");
    assert_eq!(outcomes(&h, "job-stop-attest", job), ["refused"]);
    assert_eq!(outcomes(&h, "run-stop-attest", job), ["refused"]);
    assert!(job_holds(&h), "the job runs on");
    fs::write(root(&h).join("go"), "").unwrap();
    until("the hold's lift", || !job_holds(&h));
}

#[test]
fn reconcile_refuses_a_job_a_restart_found_in_either_form() {
    let mut h = harness(gated, false);
    let job = restarted_while_it_runs(&mut h);
    assert!(meta(&h, job).interrupted.is_some());
    for form in ["", " attest"] {
        let out = console(&h, &format!("reconcile {job}{form}\n{job}\n"));
        assert!(out.contains("refused, nothing changed"), "{out}");
        assert!(
            out.contains(&format!("clear-job {job} owns its hold")),
            "{out}"
        );
    }
    let service = h.service.as_ref().unwrap();
    let started = service.leftover_lines();
    assert_eq!(
        started.len(),
        1,
        "a job keeps no slot, only its hold: {started:?}"
    );
    assert!(
        started[0].contains("a restart kept an operator job's hold: operator job gate")
            && started[0].contains(&format!("clear-job {job} attest"))
            && !started[0].contains("slot"),
        "{started:?}"
    );
    assert!(meta(&h, job).lock_released_at.is_none());
    assert!(h.slots.state.lock().unwrap().releases.is_empty());
    assert!(job_holds(&h));
    fs::write(root(&h).join("go"), "").unwrap();
    until("the hold's lift", || !job_holds(&h));
}

#[test]
fn clear_job_refuses_a_live_job() {
    let h = harness(gated, false);
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    for form in ["", " attest"] {
        let out = console(&h, &format!("clear-job {job}{form}\n{job}\n"));
        assert!(out.contains("use stop-job"), "{out}");
    }
    assert_eq!(outcomes(&h, "job-clear", job), ["refused", "refused"]);
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
}

#[test]
fn clear_job_refuses_while_the_marker_stands_and_never_removes_it() {
    let h = harness(leaves_its_marker, true);
    let (job, _) = start(&h, "k1");
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(0), .. }
    ));
    thread_ended(&h);
    for form in ["", " attest"] {
        let out = console(&h, &format!("clear-job {job}{form}\n{job}\n"));
        assert!(out.contains("remove the marker by hand"), "{out}");
    }
    assert!(root(&h).join("job-marker").exists());
    assert!(job_holds(&h));
    assert_eq!(outcomes(&h, "job-clear", job), ["refused", "refused"]);
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    until("the hold's lift", || !job_holds(&h));
}

#[test]
fn clear_job_unconfirmed_or_unparsable_changes_nothing() {
    let h = harness(leaves_its_marker, true);
    let (job, _) = start(&h, "k1");
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(0), .. }
    ));
    let out = console(&h, &format!("clear-job {job} attest\nr999\nclear-job rx\n"));
    assert!(out.contains("not confirmed; nothing changed"), "{out}");
    assert!(out.contains("\"rx\" is not a run id"), "{out}");
    assert_eq!(outcomes(&h, "job-clear", job), ["not-confirmed"]);
    let unparsable: Vec<Value> = audit_lines(&h, "job-clear-outcome")
        .into_iter()
        .filter(|line| line["outcome"] == "not-a-run-id")
        .collect();
    assert_eq!(unparsable.len(), 1, "{unparsable:?}");
    assert!(job_holds(&h));
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    until("the hold's lift", || !job_holds(&h));
}

#[test]
fn a_group_with_members_is_cleared_only_on_the_operator_s_word() {
    let mut h = harness(gated, false);
    let job = restarted_while_it_runs(&mut h);
    // The job's group still has members, as a group whose number the kernel gave to new
    // processes would.
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(out.contains("still has members"), "{out}");
    assert!(job_holds(&h));
    let out = console(&h, &format!("clear-job {job} attest\n{job}\n"));
    assert!(out.contains("member pid"), "{out}");
    assert!(out.contains("cleared on your word"), "{out}");
    assert!(!job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    assert_eq!(
        outcomes(&h, "job-clear", job),
        ["refused", "cleared-attested"]
    );
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    h.runner.finish(run);
    fs::write(root(&h).join("go"), "").unwrap();
    let pgid = meta(&h, job).pgid.unwrap();
    until("the job's group's end", || {
        crate::heavy_queue::command_runner::group_is_empty(pgid) == Some(true)
    });
}

#[test]
fn a_recovered_job_with_no_group_is_cleared_only_on_the_operator_s_word() {
    let mut h = harness(exits_3, false);
    let job = spawning_with_no_group(&h);
    h.restart();
    until("the job's hold", || job_holds(&h));
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(out.contains("no process group was recorded"), "{out}");
    assert!(job_holds(&h));
    let out = console(&h, &format!("clear-job {job} attest\n{job}\n"));
    assert!(out.contains("Find its processes by hand"), "{out}");
    assert!(out.contains("cleared on your word"), "{out}");
    assert!(!job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    assert_eq!(
        outcomes(&h, "job-clear", job),
        ["refused", "cleared-attested"]
    );
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    h.runner.finish(run);
}

/// The operator job that holds admission now, as the service keeps it.
pub(super) fn active(h: &Harness) -> Option<Active> {
    h.service.as_ref().unwrap().shared.lock().operator.clone()
}

/// Whether the operator job holds admission and waits to start.
pub(super) fn job_waits(h: &Harness) -> bool {
    matches!(
        active(h),
        Some(Active {
            phase: Phase::Pending { .. },
            ..
        })
    )
}

/// Asks for the job under `key` and checks that it was accepted queued, as a new run.
pub(super) fn accepted(h: &Harness, key: &str) -> RunId {
    match ask(h, ORCH, ORCH, JOB, key) {
        Reply::Submitted {
            id,
            state: State::Queued,
            dedup: false,
        } => id,
        other => panic!("not accepted queued: {other:?}"),
    }
}

/// The holds the progress lines of one wait on run `id` by `who` showed, within one second.
fn wait_holds(h: &Harness, who: &str, id: RunId) -> Vec<Option<String>> {
    let mut holds = Vec::new();
    let reply = h
        .client()
        .wait(&h.creds[who], id, Some(1), |progress| {
            if let Reply::Waiting { hold, .. } = progress {
                holds.push(hold.clone());
            }
        })
        .unwrap();
    assert!(matches!(reply, Reply::Timeout { .. }), "{reply:?}");
    holds
}

#[test]
fn a_job_waits_for_a_live_run_and_new_admission_stops_at_once() {
    let h = harness(exits_3, false);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    let job = accepted(&h, "k1");
    let second = h.submit("bo", "k1");
    until("the job's hold", || held_by_the_job(&h));
    // A scheduler tick more: the job still waits, and nothing else started.
    thread::sleep(Duration::from_millis(1200));
    assert!(job_waits(&h));
    assert_eq!(starts(&root(&h)), 0);
    assert_eq!(h.runner.starts(), vec![run]);
    assert_eq!(meta(&h, job).state, State::Queued);
    assert!(audit_lines(&h, "operator-job-starting").is_empty());
    let lines = audit_lines(&h, "operator-job-accepted");
    assert_eq!(lines.len(), 1, "{lines:?}");
    let waits = lines[0]["waits"].as_str().unwrap_or_default();
    assert!(waits.contains(&run.to_string()), "{waits}");
    let detail = active(&h).unwrap().detail();
    assert!(detail.contains("waits to start"), "{detail}");

    let view = h.list_as(ORCH);
    let rows: Vec<(RunId, Option<&str>)> = view
        .queued
        .iter()
        .map(|row| (row.id, row.reason.as_deref()))
        .collect();
    assert_eq!(rows, [(job, Some(JOB_WAITS))], "{view:?}");
    let view = h.list_as("bo");
    let queued: Vec<RunId> = view.queued.iter().map(|row| row.id).collect();
    assert_eq!(queued, [second], "{view:?}");
    assert_eq!(view.others.queued, 1, "{view:?}");
    let holds = wait_holds(&h, ORCH, job);
    assert!(!holds.is_empty(), "no progress line came");
    assert!(
        holds.iter().all(|hold| hold.as_deref() == Some(JOB_WAITS)),
        "{holds:?}"
    );

    h.runner.finish(run);
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(starts(&root(&h)), 1);
    let starting = audit_lines(&h, "operator-job-starting");
    assert_eq!(starting.len(), 1, "{starting:?}");
    assert!(starting[0]["waited_s"].is_u64(), "{starting:?}");
    assert_eq!(h.wait_starts(2), vec![run, second]);
    h.runner.finish(second);
}

#[test]
fn an_ended_run_that_keeps_its_slot_claim_keeps_the_job_waiting() {
    let h = harness(exits_3, false);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    h.runner.finish_held(run, "its group was not proven empty");
    assert!(matches!(h.wait("ada", run), Reply::End { .. }));
    let job = accepted(&h, "k1");
    thread::sleep(Duration::from_millis(1200));
    assert!(job_waits(&h));
    assert_eq!(starts(&root(&h)), 0);
    let detail = active(&h).unwrap().detail();
    assert!(detail.contains(&run.to_string()), "{detail}");
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(out.contains("cancelled, and the hold lifted"), "{out}");
    assert!(!job_holds(&h));
}

#[test]
fn a_job_waits_while_its_floor_does_not_hold_and_clear_job_cancels_it() {
    let h = harness_job(exits_3, false, |root, job| {
        job.floor_volume = Some(root.to_path_buf());
        job.floor_gib = Some(u64::MAX);
    });
    let job = accepted(&h, "k1");
    thread::sleep(Duration::from_millis(1200));
    assert!(job_waits(&h));
    assert_eq!(starts(&root(&h)), 0);
    let detail = active(&h).unwrap().detail();
    assert!(detail.contains("below the job's floor"), "{detail}");
    let out = console(&h, &format!("held\nclear-job {job}\nr999\n"));
    assert!(out.contains("clear-job: may cancel it"), "{out}");
    assert!(
        out.contains("stop-job: refused: it has not started"),
        "{out}"
    );
    assert!(out.contains("not confirmed; nothing changed"), "{out}");
    assert!(job_waits(&h));
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(out.contains("cancelled, and the hold lifted"), "{out}");
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            ..
        } => assert_eq!(reason, JOB_CLEARED),
        other => panic!("the job's end: {other:?}"),
    }
    assert!(!job_holds(&h));
    assert_eq!(
        outcomes(&h, "job-clear", job),
        ["not-confirmed", "cancelled-pending"]
    );
    let cancelled = audit_lines(&h, "operator-job-cancelled");
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    assert_eq!(cancelled[0]["by"], "console");
    assert_eq!(h.ended_notices(ORCH, job), 1);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    h.runner.finish(run);
    assert_eq!(starts(&root(&h)), 0);
}

#[test]
fn a_second_request_while_a_job_waits_is_refused_and_the_same_key_is_the_same_run() {
    let h = harness(exits_3, false);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    let job = accepted(&h, "k1");
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    match ask(&h, ORCH, ORCH, JOB, "k1") {
        Reply::Submitted {
            id,
            state: State::Queued,
            dedup: true,
        } => assert_eq!(id, job),
        other => panic!("not the same run: {other:?}"),
    }
    h.runner.finish(run);
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(starts(&root(&h)), 1);
}

#[test]
fn a_restart_cancels_a_job_that_had_not_started_and_lifts_its_hold() {
    let mut h = harness(exits_3, false);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    let job = accepted(&h, "k1");
    assert!(job_waits(&h));
    // The runner's live run holds the old service's store, so it goes with that service.
    h.restart_after_crash();
    assert!(!job_holds(&h));
    let record = meta(&h, job);
    assert_eq!(record.state, State::Cancelled);
    assert_eq!(
        record.reason.as_deref(),
        Some(crate::heavy_queue::store::RESTARTED)
    );
    assert!(audit_lines(&h, "operator-job-leftover").is_empty());
    assert_eq!(starts(&root(&h)), 0);
}

#[test]
fn a_scheduler_stop_cancels_a_job_that_waits_and_lifts_its_hold() {
    let h = harness(exits_3, false);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    let job = accepted(&h, "k1");
    {
        let shared = &h.service.as_ref().unwrap().shared;
        let mut inner = shared.lock();
        shared.scheduler_stopped(&mut inner, "a test stopped it".into());
    }
    match h.wait(ORCH, job) {
        Reply::End {
            state: State::Cancelled,
            reason: Some(reason),
            ..
        } => assert!(reason.starts_with(SCHEDULER_DOWN), "{reason}"),
        other => panic!("the job's end: {other:?}"),
    }
    assert!(!job_holds(&h));
    let cancelled = audit_lines(&h, "operator-job-cancelled");
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    assert_eq!(cancelled[0]["by"], "scheduler-stopped");
    h.runner.finish(run);
    thread::sleep(Duration::from_millis(1200));
    assert_eq!(starts(&root(&h)), 0);
}

#[test]
fn nothing_starts_once_a_stop_has_begun() {
    let h = harness(exits_3, false);
    // A live run the test ends by hand, under the service's lock, once the stop has begun.
    let planted = spawning_with_no_group(&h);
    let job = accepted(&h, "k2");
    assert!(job_waits(&h));
    let shared = &h.service.as_ref().unwrap().shared;
    shared.stopping.store(true, Ordering::SeqCst);
    {
        let mut inner = shared.lock();
        let now = unix_now();
        let ended = Change {
            code: Some(1),
            reason: Some("ended by the test".into()),
            ..Change::default()
        };
        inner
            .store
            .set_state(planted, State::Running, Change::default(), now)
            .unwrap();
        inner
            .store
            .set_state(planted, State::Failed, ended, now)
            .unwrap();
        inner.store.mark_released(planted, now).unwrap();
        shared.start_pending_job(&mut inner);
        assert!(inner.job_thread.is_none());
    }
    thread::sleep(Duration::from_millis(300));
    assert!(job_waits(&h));
    assert_eq!(meta(&h, job).state, State::Queued);
    assert_eq!(starts(&root(&h)), 0);
    assert!(audit_lines(&h, "operator-job-starting").is_empty());
}

/// The moment on the monotonic clock the operator job that waits to start was accepted at.
fn pending_accepted(h: &Harness) -> Instant {
    match active(h) {
        Some(Active {
            phase: Phase::Pending { accepted, .. },
            ..
        }) => accepted,
        other => panic!("no job waits to start: {other:?}"),
    }
}

/// One look of the scheduler at the job that waits to start, as if `secs` had passed on the
/// monotonic clock since it was accepted.
fn look_after(h: &Harness, secs: u64) {
    let at = pending_accepted(h) + Duration::from_secs(secs);
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.start_pending_job_at(&mut inner, unix_now(), at);
}

/// One look of the scheduler at the job that waits to start at unix second `now` on the records'
/// clock, one second after it was accepted on the monotonic clock, far within its limits.
fn look_at(h: &Harness, now: u64) {
    let at = pending_accepted(h) + Duration::from_secs(1);
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared.start_pending_job_at(&mut inner, now, at);
}

/// The reason of run `id`'s end, which must be a cancel with no code.
fn cancelled_with(h: &Harness, id: RunId) -> String {
    match h.wait(ORCH, id) {
        Reply::End {
            state: State::Cancelled,
            code: None,
            reason: Some(reason),
            ..
        } => reason,
        other => panic!("not a cancelled end: {other:?}"),
    }
}

#[test]
fn a_strict_job_behind_a_live_run_drains_until_its_max_drain_secs() {
    const LIMIT: u64 = 900;
    let h = harness_job(exits_3, false, |_, job| job.max_drain_secs = LIMIT);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    let job = accepted(&h, "k1");
    let second = h.submit("bo", "k1");
    until("the drain hold", || {
        h.list_as("bo").hold == Some(drain_hold(1))
    });
    look_after(&h, LIMIT - 1);
    assert!(
        job_waits(&h),
        "short of its max_drain_secs, the job still waits"
    );
    assert!(audit_lines(&h, "operator-job-drain-expired").is_empty());
    assert_eq!(h.runner.starts(), vec![run], "nothing new is admitted");

    // Every session sees the drain and how many runs are left, never which.
    for who in ["ada", "bo", ORCH] {
        let hold = h.list_as(who).hold.unwrap_or_default();
        assert_eq!(hold, drain_hold(1), "{who}");
        assert!(!hold.contains(&run.to_string()), "{who}: {hold}");
    }
    // The operator's console names the run it drains.
    let held = console(&h, "held\n");
    assert!(
        held.contains(&format!("drains: 1 live runs: {run};")),
        "{held}"
    );
    let detail = active(&h).unwrap().detail();
    assert!(detail.contains("are live and drain"), "{detail}");

    // At its max_drain_secs the job is cancelled with a count only and its hold lifts.
    look_after(&h, LIMIT);
    assert!(!job_holds(&h));
    let reason = cancelled_with(&h, job);
    assert!(
        reason.starts_with(JOB_DRAINED_TOO_LONG) && reason.ends_with('1'),
        "{reason}"
    );
    assert!(!reason.contains(&run.to_string()), "{reason}");
    let expired = audit_lines(&h, "operator-job-drain-expired");
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(expired[0]["id"], job.to_string());
    assert_eq!(expired[0]["runs"], serde_json::json!([run.to_string()]));
    assert_eq!(expired[0]["max_drain_secs"], LIMIT);
    assert_eq!(expired[0]["drained_s"], LIMIT);
    let cancelled: Vec<Value> = audit_lines(&h, "operator-job-cancelled")
        .into_iter()
        .filter(|line| line["id"] == job.to_string())
        .collect();
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    assert_eq!(cancelled[0]["by"], "max-drain");
    assert!(audit_lines(&h, "operator-job-wait-expired").is_empty());

    // Ordinary admission reopens while the live run still runs, and nothing of the job started.
    assert_eq!(h.wait_starts(2), vec![run, second]);
    assert_eq!(starts(&root(&h)), 0);
    h.runner.finish(run);
    h.runner.finish(second);
}

#[test]
fn the_drain_limit_counts_only_the_time_a_live_run_drains() {
    const LIMIT: u64 = 900;
    let h = harness_job(exits_3, false, |_, job| {
        job.max_drain_secs = LIMIT;
        // Far past every look below, so the wait limit cancels nothing.
        job.max_wait_secs = 10 * LIMIT;
    });
    // The start's running write fails, so the record stays spawning: the job waits on the run,
    // which drains nothing.
    h.fail_next_write(FailWrite {
        into: State::Running,
        lock_line: false,
        step: WriteStep::Meta,
    });
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    until("the failed running write", || {
        audit_lines(&h, "error")
            .iter()
            .any(|line| line["what"] == "recording a start")
    });
    assert_eq!(meta(&h, run).state, State::Spawning);
    let job = accepted(&h, "k1");
    // Well past its max_drain_secs since the job was accepted, with nothing drained.
    let waited = LIMIT + 100;
    look_after(&h, waited);
    assert!(job_waits(&h), "a run not recorded running drains nothing");
    assert_ne!(
        h.list_as("bo").hold,
        Some(drain_hold(1)),
        "a wait on a run not recorded running is no drain"
    );
    assert!(audit_lines(&h, "operator-job-drain-expired").is_empty());

    // The run is recorded running now, so it drains from this look on. Every look below is at
    // or after this one, so no scheduler tick between them adds time.
    let mut record = meta(&h, run);
    record.state = State::Running;
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.plant_meta(&record).unwrap();
    look_after(&h, waited);
    assert!(
        job_waits(&h),
        "all the time since its accept passed its max_drain_secs, none of it drained"
    );
    assert_eq!(h.list_as("bo").hold, Some(drain_hold(1)));
    look_after(&h, waited + LIMIT - 1);
    assert!(
        job_waits(&h),
        "one second short of its max_drain_secs drained"
    );
    assert!(audit_lines(&h, "operator-job-drain-expired").is_empty());

    look_after(&h, waited + LIMIT);
    assert!(!job_holds(&h));
    let reason = cancelled_with(&h, job);
    assert!(reason.starts_with(JOB_DRAINED_TOO_LONG), "{reason}");
    let expired = audit_lines(&h, "operator-job-drain-expired");
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(expired[0]["drained_s"], LIMIT);
    assert_eq!(starts(&root(&h)), 0);
    h.runner.finish(run);
}

#[test]
fn a_strict_job_that_drains_still_never_gives_up_at_its_max_wait() {
    let h = harness_job(exits_3, false, |_, job| {
        job.max_wait_secs = 60;
        job.max_drain_secs = 1800;
    });
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    let job = accepted(&h, "k1");
    until("the drain hold", || {
        h.list_as("ada").hold == Some(drain_hold(1))
    });
    look_after(&h, 600);
    assert!(
        job_waits(&h),
        "ten times its max_wait_secs on, the job still waits behind the live run"
    );
    assert!(audit_lines(&h, "operator-job-wait-expired").is_empty());
    assert!(audit_lines(&h, "operator-job-drain-expired").is_empty());

    // The live run ends: the job starts and ends.
    h.runner.finish(run);
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(starts(&root(&h)), 1);
}

#[test]
fn a_beside_job_that_waits_on_its_floor_is_cancelled_at_its_own_max_wait() {
    let h = harness_job(exits_3, true, |root, job| {
        job.beside = true;
        job.floor_volume = Some(root.to_path_buf());
        job.floor_gib = Some(u64::MAX);
        job.max_wait_secs = 3600;
    });
    let job = accepted(&h, "k1");
    look_after(&h, 3599);
    assert!(job_waits(&h));
    look_after(&h, 3600);
    assert!(!job_holds(&h));
    let reason = cancelled_with(&h, job);
    assert!(
        reason.starts_with(JOB_WAITED_TOO_LONG) && reason.contains("below the job's floor"),
        "{reason}"
    );
    assert_eq!(starts(&root(&h)), 0);
}

#[test]
fn the_requester_cannot_cancel_its_operator_job_that_waits() {
    let h = harness(exits_3, false);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    let job = accepted(&h, "k1");
    let op = Op::Cancel {
        from: h.creds[ORCH].clone(),
        id: job,
    };
    let refused = denial(h.client().call(&op).unwrap());
    assert_eq!(
        refused,
        format!(
            "run {job} is an operator job; only the service's console or an operator's clear-job \
             act can cancel it"
        )
    );
    assert!(job_waits(&h));
    assert_eq!(meta(&h, job).state, State::Queued);
    h.runner.finish(run);
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
}

/// A service whose one operator job is a beside job that runs `argv`, with its marker, as `edit`
/// changes it further.
fn beside(argv: impl FnOnce(&Path) -> Vec<String>, edit: impl FnOnce(&mut OperatorJob)) -> Harness {
    harness_job(argv, true, |_, job| {
        job.beside = true;
        edit(job);
    })
}

/// The job's marker, which the beside tests make and remove by hand.
fn marker(h: &Harness) -> PathBuf {
    root(h).join("job-marker")
}

/// Whether `who`'s list shows the beside job's marker hold.
fn held_by_the_marker(h: &Harness, who: &str) -> bool {
    h.list_as(who).hold.as_deref() == Some(JOB_MARKER_HOLDS)
}

#[test]
fn no_request_can_make_a_job_beside() {
    let line = format!("{SUBMIT_JOB},\"beside\":true}}");
    assert!(protocol::parse::<Op>(&line).is_err(), "{line}");
}

#[test]
fn a_beside_job_starts_while_an_ordinary_run_is_live() {
    let h = beside(exits_3, |_| {});
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    let job = accepted(&h, "k1");
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(starts(&root(&h)), 1);
    assert!(!meta(&h, run).state.is_finished(), "the run still runs");
    let lines = audit_lines(&h, "operator-job-accepted");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["form"], "beside");
    assert!(lines[0]["waits"].is_null(), "{lines:?}");
    let starting = audit_lines(&h, "operator-job-starting");
    assert_eq!(starting.len(), 1, "{starting:?}");
    assert_eq!(starting[0]["form"], "beside");
    h.runner.finish(run);
    assert!(matches!(
        h.wait("ada", run),
        Reply::End {
            state: State::Ok,
            ..
        }
    ));
}

#[test]
fn a_beside_job_that_waits_shows_its_own_text_and_holds_no_ordinary_run() {
    let h = harness_job(exits_3, true, |root, job| {
        job.beside = true;
        job.floor_volume = Some(root.to_path_buf());
        job.floor_gib = Some(u64::MAX);
    });
    let job = accepted(&h, "k1");
    assert!(job_waits(&h));
    let view = h.list_as(ORCH);
    let rows: Vec<(RunId, Option<&str>)> = view
        .queued
        .iter()
        .map(|row| (row.id, row.reason.as_deref()))
        .collect();
    assert_eq!(rows, [(job, Some(JOB_WAITS_BESIDE))], "{view:?}");
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(job_waits(&h));
    h.runner.finish(run);
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(out.contains("cancelled, and the hold lifted"), "{out}");
    assert_eq!(starts(&root(&h)), 0);
}

#[test]
fn while_a_beside_job_runs_with_no_marker_an_ordinary_run_is_admitted() {
    let h = beside(gated, |_| {});
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    until("the job's start record", || meta(&h, job).pgid.is_some());
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    assert_eq!(meta(&h, job).state, State::Running);
    assert!(job_holds(&h));
    let out = console(&h, "held\n");
    assert!(out.contains("operator job gate run"), "{out}");
    assert!(out.contains("form: beside"), "{out}");
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    h.runner.finish(run);
}

#[test]
fn a_beside_jobs_marker_holds_ordinary_runs_only_while_it_stands() {
    let h = beside(gated, |_| {});
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    fs::write(marker(&h), "").unwrap();
    let run = h.submit("ada", "k1");
    until("the marker's hold", || held_by_the_marker(&h, "ada"));
    assert!(h.runner.starts().is_empty());
    let held: Vec<Value> = audit_lines(&h, "held")
        .into_iter()
        .filter(|line| line["reason"] == JOB_MARKER_HOLDS)
        .collect();
    assert!(!held.is_empty(), "no held line");
    let detail = held[0]["detail"].as_str().unwrap();
    assert!(
        detail.contains("operator job gate") && detail.contains("beside"),
        "{detail}"
    );
    fs::remove_file(marker(&h)).unwrap();
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(!meta(&h, job).state.is_finished(), "the job still runs");
    assert_eq!(starts(&root(&h)), 1);
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    h.runner.finish(run);
}

#[test]
fn after_a_beside_job_ends_its_standing_marker_holds_ordinary_runs() {
    let h = beside(leaves_its_marker, |_| {});
    let (job, _) = start(&h, "k1");
    match h.wait(ORCH, job) {
        Reply::End {
            reason: Some(reason),
            ..
        } => assert_eq!(reason, MARKER_STANDS),
        other => panic!("the job's end: {other:?}"),
    }
    let run = h.submit("ada", "k1");
    until("the marker's hold", || held_by_the_marker(&h, "ada"));
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    assert!(h.runner.starts().is_empty());
    fs::remove_file(marker(&h)).unwrap();
    assert_eq!(h.wait_starts(1), vec![run]);
    until("the hold's lift", || !job_holds(&h));
    h.runner.finish(run);
}

/// `holder`'s run of `cargo nextest run` on the app's Tauri manifest under `key`.
fn submit_tauri(h: &Harness, holder: &str, key: &str) -> RunId {
    let op = Op::Submit {
        key: key.into(),
        checkout: h.lanes[holder].clone(),
        argv: [
            "cargo",
            "nextest",
            "run",
            "--locked",
            "--lib",
            "--manifest-path",
            "app/src-tauri/Cargo.toml",
        ]
        .map(String::from)
        .to_vec(),
        env: BTreeMap::new(),
    };
    match h.client().call(&op).unwrap() {
        Reply::Submitted { id, .. } => id,
        other => panic!("not submitted: {other:?}"),
    }
}

/// Whether `who`'s list shows the hold of a Tauri run behind the gate's job.
fn held_for_the_gate(h: &Harness, who: &str) -> bool {
    h.list_as(who).hold.as_deref() == Some(TAURI_WAITS_FOR_GATE)
}

#[test]
fn a_tauri_run_waits_while_the_gate_job_runs_beside_and_starts_once_it_ends() {
    let h = beside(gated, |_| {});
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    assert!(!marker(&h).exists(), "no marker holds ordinary runs");
    let run = submit_tauri(&h, "ada", "k1");
    until("the gate's hold", || held_for_the_gate(&h, "ada"));
    assert!(h.runner.starts().is_empty());
    let held: Vec<Value> = audit_lines(&h, "held")
        .into_iter()
        .filter(|line| line["reason"] == TAURI_WAITS_FOR_GATE)
        .collect();
    assert!(!held.is_empty(), "no held line");
    assert_eq!(held[0]["id"], run.to_string());
    let detail = held[0]["detail"].as_str().unwrap();
    assert!(detail.contains("operator job gate"), "{detail}");
    // Held, never denied: the run stays queued and its holder hears no end.
    assert!(!meta(&h, run).state.is_finished());
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(h.wait_starts(1), vec![run]);
    let admitted = h.runner.runs.lock().unwrap()[0].admitted.clone();
    assert!(admitted.tauri);
    h.runner.finish(run);
}

#[test]
fn a_tauri_run_waits_while_the_gate_job_waits_to_start() {
    let h = harness_job(exits_3, true, |root, job| {
        job.beside = true;
        job.floor_volume = Some(root.to_path_buf());
        job.floor_gib = Some(u64::MAX);
    });
    let job = accepted(&h, "k1");
    assert!(job_waits(&h));
    let run = submit_tauri(&h, "ada", "k1");
    until("the gate's hold", || held_for_the_gate(&h, "ada"));
    assert!(h.runner.starts().is_empty());
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(out.contains("cancelled, and the hold lifted"), "{out}");
    assert_eq!(h.wait_starts(1), vec![run]);
    h.runner.finish(run);
}

#[test]
fn a_plain_run_beside_the_gate_job_is_admitted_where_a_tauri_run_waits() {
    let h = beside(gated, |_| {});
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    let plain = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(1), vec![plain]);
    assert!(!h.runner.runs.lock().unwrap()[0].admitted.tauri);
    let tauri = submit_tauri(&h, "ada", "k1");
    until("the gate's hold", || held_for_the_gate(&h, "ada"));
    assert_eq!(h.runner.starts(), vec![plain]);
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(h.wait_starts(2), vec![plain, tauri]);
    h.runner.finish(plain);
    h.runner.finish(tauri);
}

#[test]
fn a_waiting_tauri_run_and_its_list_row_name_the_gates_hold_at_the_head_and_behind_it() {
    let h = beside(gated, |_| {});
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    let first = submit_tauri(&h, "ada", "k1");
    let second = submit_tauri(&h, "bo", "k1");
    until("the gate's hold", || held_for_the_gate(&h, "ada"));
    let behind = format!("{TAURI_WAITS_FOR_GATE}; queued behind 1 run");
    for (who, id, want) in [
        ("ada", first, TAURI_WAITS_FOR_GATE),
        ("bo", second, behind.as_str()),
    ] {
        let holds: Vec<String> = wait_holds(&h, who, id).into_iter().flatten().collect();
        assert!(!holds.is_empty(), "{id}: no reason heard");
        assert!(holds.iter().all(|hold| hold == want), "{id}: {holds:?}");
        let rows = h.list_as(who).queued;
        assert_eq!(rows.len(), 1, "{who}: {rows:?}");
        assert_eq!(rows[0].id, id);
        assert_eq!(rows[0].reason.as_deref(), Some(want), "{who}");
    }
    assert!(h.runner.starts().is_empty());
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(h.wait_starts(2), vec![first, second]);
    h.runner.finish(first);
    h.runner.finish(second);
}

#[test]
fn a_plain_run_queued_behind_a_held_tauri_run_is_admitted_beside_the_gate_job() {
    let h = beside(gated, |_| {});
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    let tauri = submit_tauri(&h, "ada", "k1");
    until("the gate's hold", || held_for_the_gate(&h, "ada"));
    // Queued after the held Tauri run, it still starts while the gate's job runs.
    let plain = h.submit("bo", "k1");
    assert_eq!(h.wait_starts(1), vec![plain]);
    assert!(!h.runner.runs.lock().unwrap()[0].admitted.tauri);
    until("the gate's hold again", || held_for_the_gate(&h, "ada"));
    assert_eq!(h.runner.starts(), vec![plain]);
    // A run that passed it on no other build volume leaves its hold again with its own line.
    let held = audit_lines(&h, "held")
        .into_iter()
        .filter(|line| line["id"] == tauri.to_string() && line["reason"] == TAURI_WAITS_FOR_GATE)
        .count();
    assert_eq!(held, 2);
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(h.wait_starts(2), vec![plain, tauri]);
    h.runner.finish(plain);
    h.runner.finish(tauri);
}

#[test]
fn a_run_on_another_volume_stays_put_while_an_operator_job_holds_every_run() {
    let h = harness_granted(gated, false, |_, _| {}, None, bo_on_gate);
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    hold_volume(&h, &h.config.disk.with_file_name("gate"), GATE_FLOOR);
    let b = h.submit("bo", "k1");
    let a = h.submit("ada", "k1");
    assert_eq!(head_look(&h), ("idle", vec![b, a]));
    assert!(h.runner.starts().is_empty());
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    // With the job ended, ada's run moves ahead of bo's, which its volume still holds.
    assert_eq!(h.wait_starts(1), vec![a]);
    assert_eq!(queue_of(&h), vec![b]);
    h.slots.state.lock().unwrap().volume_holds.clear();
    assert_eq!(h.wait_starts(2), vec![a, b]);
    h.runner.finish(a);
    h.runner.finish(b);
}

#[test]
fn a_tauri_run_on_another_volume_never_moves_ahead_during_the_gate_job() {
    let h = harness_granted(gated, true, |_, job| job.beside = true, None, bo_on_gate);
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    hold_volume(&h, &h.config.disk.with_file_name("gate"), GATE_FLOOR);
    let b = h.submit("bo", "k1");
    until("bo's volume hold", || {
        h.list_as("bo").hold.as_deref() == Some(GATE_FLOOR)
    });
    let a = submit_tauri(&h, "ada", "k1");
    assert_eq!(head_look(&h), ("idle", vec![b, a]));
    assert!(h.runner.starts().is_empty());
    // Bo's volume has room again: bo's run starts, and ada's Tauri run waits for the gate's job.
    h.slots.state.lock().unwrap().volume_holds.clear();
    assert_eq!(h.wait_starts(1), vec![b]);
    until("the gate's hold", || held_for_the_gate(&h, "ada"));
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(h.wait_starts(2), vec![b, a]);
    h.runner.finish(a);
    h.runner.finish(b);
}

#[test]
fn only_a_job_named_as_the_gate_holds_a_tauri_run() {
    for (name, holds) in [("gate-e2e", true), ("nightly", false)] {
        let mut h = beside(gated, |_| {});
        let job = h.config.operator_jobs.remove(JOB).unwrap();
        h.config.operator_jobs.insert(name.into(), job);
        h.restart();
        let job = match ask(&h, ORCH, ORCH, name, "k1") {
            Reply::Submitted { id, .. } => id,
            other => panic!("{name}: not submitted: {other:?}"),
        };
        until("the job's start", || starts(&root(&h)) == 1);
        let run = submit_tauri(&h, "ada", "k1");
        if holds {
            until("the gate's hold", || held_for_the_gate(&h, "ada"));
            assert!(h.runner.starts().is_empty(), "{name}");
        } else {
            assert_eq!(h.wait_starts(1), vec![run], "{name}");
            assert!(!held_for_the_gate(&h, "ada"), "{name}");
        }
        fs::write(root(&h).join("go"), "").unwrap();
        assert!(matches!(
            h.wait(ORCH, job),
            Reply::End { code: Some(3), .. }
        ));
        assert_eq!(h.wait_starts(1), vec![run], "{name}");
        h.runner.finish(run);
    }
}

#[test]
fn output_held_open_after_a_beside_job_ends_refuses_its_next_request_and_holds_no_run() {
    // A bound past the moment `go` comes, so the output closes within it.
    let h = beside(leaves_its_output_open, |job| job.marker_wait_secs = 10);
    let (job, _) = start(&h, "k1");
    match h.wait(ORCH, job) {
        Reply::End {
            reason: Some(reason),
            ..
        } => assert_eq!(reason, OUTPUT_OPEN),
        other => panic!("the job's end: {other:?}"),
    }
    assert!(job_holds(&h));
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    let out = console(&h, "held\n");
    assert!(out.contains("its output closes"), "{out}");
    assert!(out.contains("form: beside"), "{out}");
    fs::write(root(&h).join("go"), "").unwrap();
    until("the hold's lift", || !job_holds(&h));
    h.runner.finish(run);
}

#[test]
fn after_a_restart_a_live_beside_job_holds_ordinary_runs_only_while_its_marker_stands() {
    let mut h = beside(gated, |_| {});
    let job = restarted_while_it_runs(&mut h);
    assert!(meta(&h, job).beside, "the start records the form");
    assert_eq!(active(&h).unwrap().form, Form::Beside(marker(&h)));
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    assert_eq!(leftover[0]["form"], "beside");
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    fs::write(marker(&h), "").unwrap();
    let second = h.submit("bo", "k1");
    until("the marker's hold", || held_by_the_marker(&h, "bo"));
    assert_eq!(h.runner.starts(), vec![run]);
    fs::remove_file(marker(&h)).unwrap();
    assert_eq!(h.wait_starts(2), vec![run, second]);
    assert!(job_holds(&h), "the job's group still lives");
    fs::write(root(&h).join("go"), "").unwrap();
    until("the hold's lift", || !job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
    h.runner.finish(second);
}

#[test]
fn a_job_started_strict_holds_strictly_after_a_restart_whose_config_made_it_beside() {
    let mut h = harness(gated, true);
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    until("the job's start record", || meta(&h, job).pgid.is_some());
    assert!(!meta(&h, job).beside);
    h.config.operator_jobs.get_mut(JOB).unwrap().beside = true;
    h.restart();
    until("the job's hold", || job_holds(&h));
    assert_eq!(active(&h).unwrap().form, Form::Strict);
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    assert_eq!(leftover[0]["form"], "strict");
    let run = h.submit("ada", "k1");
    until("the strict hold", || held_by_the_job(&h));
    assert!(h.runner.starts().is_empty());
    fs::write(root(&h).join("go"), "").unwrap();
    assert_eq!(h.wait_starts(1), vec![run]);
    h.runner.finish(run);
}

#[test]
fn a_beside_job_whose_marker_is_the_gate_marker_shows_sessions_its_own_text() {
    /// What the slots hold with while the gate's marker stands.
    const GATE_HOLDS: &str = "the gate's marker stands";
    let h = harness_job(gated, true, |root, job| {
        job.beside = true;
        job.marker = Some(root.join("gate-e2e-running"));
    });
    assert_eq!(
        h.config.operator_jobs[JOB].marker.as_ref(),
        Some(&h.config.gate_marker)
    );
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    fs::write(&h.config.gate_marker, "").unwrap();
    h.slots.state.lock().unwrap().hold = Some(GATE_HOLDS.into());
    let run = h.submit("ada", "k1");
    until("the marker's hold", || held_by_the_marker(&h, "ada"));
    let reasons = || -> Vec<Value> {
        audit_lines(&h, "held")
            .into_iter()
            .map(|line| line["reason"].clone())
            .collect()
    };
    until("the held line", || {
        reasons().iter().any(|reason| *reason == JOB_MARKER_HOLDS)
    });
    assert!(h.runner.starts().is_empty());
    let seen = reasons();
    assert!(!seen.iter().any(|reason| *reason == GATE_HOLDS), "{seen:?}");
    h.slots.state.lock().unwrap().hold = None;
    fs::remove_file(&h.config.gate_marker).unwrap();
    assert_eq!(h.wait_starts(1), vec![run]);
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    h.runner.finish(run);
}

#[test]
fn a_hold_a_restart_keeps_is_written_on_its_record_so_no_sweep_removes_it() {
    let mut h = harness(gated, false);
    let job = restarted_while_it_runs(&mut h);
    let record = meta(&h, job);
    let why = record.held.as_deref().unwrap_or_default();
    assert!(
        why.contains("operator job gate") && why.contains("reads empty"),
        "{record:?}"
    );
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    assert_eq!(leftover[0]["hold_recorded"], "ok");
    {
        let mut inner = h.service.as_ref().unwrap().shared.lock();
        let a_year_on = unix_now() + 365 * 24 * 3600;
        let swept = inner.store.sweep(a_year_on, &Limits::default()).unwrap();
        assert!(!swept.runs.contains(&job), "{swept:?}");
    }
    let out = console(&h, &format!("clear-job {job} attest\n{job}\n"));
    assert!(out.contains("cleared on your word"), "{out}");
    assert!(!job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    fs::write(root(&h).join("go"), "").unwrap();
    let pgid = meta(&h, job).pgid.unwrap();
    until("the job's group's end", || {
        crate::heavy_queue::command_runner::group_is_empty(pgid) == Some(true)
    });
}

#[test]
fn a_kept_hold_whose_operator_left_the_config_stays_strict_after_a_restart() {
    let mut h = harness(leaves_its_output_open, false);
    let (job, _) = start(&h, "k1");
    match h.wait(ORCH, job) {
        Reply::End {
            reason: Some(reason),
            ..
        } => assert_eq!(reason, OUTPUT_OPEN),
        other => panic!("the job's end: {other:?}"),
    }
    assert!(meta(&h, job).held.is_some());
    h.config.operators.clear();
    h.config.operator_jobs.clear();
    h.restart();
    let leftover = audit_lines(&h, "operator-job-leftover");
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    assert_eq!(leftover[0]["held"], true);
    assert_eq!(leftover[0]["operator_listed"], false);
    assert_eq!(leftover[0]["form"], "strict");
    let started = h.service.as_ref().unwrap().leftover_lines().to_vec();
    assert_eq!(started.len(), 1, "{started:?}");
    assert!(
        started[0].contains("a restart kept an operator job's hold")
            && started[0].contains(&format!("clear-job {job} attest")),
        "{started:?}"
    );
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    assert!(h.runner.starts().is_empty());
    fs::write(root(&h).join("go"), "").unwrap();
    attested_once_its_group_is_empty(&h, job);
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

/// A waiting job that `clear-job` cancelled leaves a record that is ended and free, with no slot,
/// no lock line, no job hold text and no beside mark. Once its operator and its job left the
/// config, nothing on that record names it a job's run, yet a restarted service still says a
/// repeated clear finds it already cleared.
#[test]
fn a_freed_job_whose_operator_left_the_config_is_already_cleared_after_a_restart() {
    let mut h = harness_job(exits_3, false, |root, job| {
        job.floor_volume = Some(root.to_path_buf());
        job.floor_gib = Some(u64::MAX);
    });
    let job = accepted(&h, "k1");
    until("the job's wait", || job_waits(&h));
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(out.contains("cancelled, and the hold lifted"), "{out}");
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End {
            state: State::Cancelled,
            ..
        }
    ));
    assert!(!job_holds(&h));
    let record = meta(&h, job);
    assert!(record.state.is_finished(), "{record:?}");
    assert!(record.lock_released_at.is_some(), "{record:?}");
    assert_eq!(record.slot, None, "{record:?}");
    assert_eq!(record.lock_line, None, "{record:?}");
    assert_eq!(record.held, None, "{record:?}");
    assert!(!record.beside, "{record:?}");
    h.config.operators.clear();
    h.config.operator_jobs.clear();
    h.restart();
    assert!(!job_holds(&h));
    let out = console(&h, &format!("clear-job {job}\n{job}\n"));
    assert!(!out.contains(&format!("run {job}: refused")), "{out}");
    assert!(
        out.contains(&format!(
            "{job}: it holds nothing; its hold is already lifted and its record free; \
             nothing changed"
        )),
        "{out}"
    );
    assert_eq!(
        outcomes(&h, "job-clear", job),
        ["cancelled-pending", "already-cleared"]
    );
}

/// The kept hold of the operator job the service keeps now.
pub(super) fn kept(h: &Harness) -> Held {
    match active(h) {
        Some(Active {
            phase: Phase::Held(held),
            ..
        }) => held,
        other => panic!("no kept hold: {other:?}"),
    }
}

/// The unix second the limit of the live operator job counts from, once it is known.
fn live_since(h: &Harness) -> Option<u64> {
    match active(h) {
        Some(Active {
            phase: Phase::Live { since, .. },
            ..
        }) => since,
        _ => None,
    }
}

/// The hold the operator job puts on every session's admission at unix second `now`.
pub(super) fn hold_at(h: &Harness, now: u64) -> Option<String> {
    let shared = &h.service.as_ref().unwrap().shared;
    let mut inner = shared.lock();
    shared
        .operator_hold_at(&mut inner, now)
        .map(|hold| hold.reason)
}

/// Every `operator-hold-expired` audit line.
fn expired_lines(h: &Harness) -> Vec<Value> {
    audit_lines(h, "operator-hold-expired")
}

/// A second operator job, so a request can be made while the first one's record stays held.
const OTHER_JOB: &str = "other";

#[test]
fn a_kept_hold_whose_job_left_the_config_lifts_ordinary_admission_at_the_default_limit() {
    let mut h = harness(leaves_its_marker, true);
    let (job, _) = start(&h, "k1");
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(0), .. }
    ));
    thread_ended(&h);
    // The job leaves the config; another job with its own argv takes its place, so a request
    // can still be made.
    let mut other = h.config.operator_jobs.remove(JOB).unwrap();
    other.argv = exits_3(&root(&h));
    other.marker = None;
    h.config.operator_jobs.insert(OTHER_JOB.into(), other);
    h.restart();
    let held = kept(&h);
    assert!(held.marker_unknown, "{held:?}");
    assert_eq!(held.limit_secs, DEFAULT_HELD_LIMIT_SECS);
    let since = meta(&h, job).ended_at.unwrap();
    assert_eq!(held.since, since);
    let run = h.submit("bo", "k1");
    until("the job's hold", || held_by_the_job(&h));
    let limit = since + DEFAULT_HELD_LIMIT_SECS;
    assert_eq!(hold_at(&h, limit - 1).as_deref(), Some(JOB_RUNS));
    assert!(expired_lines(&h).is_empty());
    assert!(h.runner.starts().is_empty());
    assert_eq!(hold_at(&h, limit), None);
    let expired = expired_lines(&h);
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(expired[0]["id"], job.to_string());
    assert_eq!(expired[0]["held_limit_secs"], DEFAULT_HELD_LIMIT_SECS);
    assert_eq!(expired[0]["since"], since);
    assert_eq!(expired[0]["still_live"], false);
    let unproven = expired[0]["unproven"].as_str().unwrap();
    assert!(
        unproven.contains("the operator's attested clear"),
        "{unproven}"
    );
    assert_eq!(h.wait_starts(1), vec![run]);
    assert_eq!(denial(ask(&h, ORCH, ORCH, OTHER_JOB, "k2")), JOB_BUSY);
    assert!(job_holds(&h));
    assert_eq!(meta(&h, job).lock_released_at, None);
    assert_eq!(hold_at(&h, limit + 5), None);
    assert_eq!(expired_lines(&h).len(), 1, "one line per lift");
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    let out = console(&h, &format!("clear-job {job} attest\n{job}\n"));
    assert!(out.contains("cleared on your word"), "{out}");
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

#[test]
fn a_strict_jobs_kept_hold_with_its_output_open_lifts_at_held_limit_secs() {
    // A bound past the moment `go` comes, so the output closes within it.
    let h = harness_job(leaves_its_output_open, false, |_, job| {
        job.marker_wait_secs = 10;
        job.held_limit_secs = 60;
    });
    let (job, _) = start(&h, "k1");
    match h.wait(ORCH, job) {
        Reply::End {
            reason: Some(reason),
            ..
        } => assert_eq!(reason, OUTPUT_OPEN),
        other => panic!("the job's end: {other:?}"),
    }
    let held = kept(&h);
    assert!(held.output_open, "{held:?}");
    let since = meta(&h, job).ended_at.unwrap();
    assert_eq!((held.since, held.limit_secs), (since, 60));
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    assert_eq!(hold_at(&h, since + 59).as_deref(), Some(JOB_RUNS));
    assert!(expired_lines(&h).is_empty());
    assert_eq!(hold_at(&h, since + 60), None);
    let expired = expired_lines(&h);
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(expired[0]["readings"]["output_open"], true);
    assert_eq!(h.wait_starts(1), vec![run]);
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    assert_eq!(meta(&h, job).lock_released_at, None);
    // Its evidence still frees the record.
    fs::write(root(&h).join("go"), "").unwrap();
    until("the record's release", || !job_holds(&h));
    assert_eq!(audit_lines(&h, "operator-hold-lifted").len(), 1);
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

#[test]
fn a_kept_hold_with_its_marker_standing_lifts_at_its_limit_and_the_next_request_is_refused() {
    let h = harness_job(leaves_its_marker, true, |_, job| job.held_limit_secs = 60);
    let (job, _) = start(&h, "k1");
    match h.wait(ORCH, job) {
        Reply::End {
            reason: Some(reason),
            ..
        } => assert_eq!(reason, MARKER_STANDS),
        other => panic!("the job's end: {other:?}"),
    }
    let since = meta(&h, job).ended_at.unwrap();
    assert_eq!(kept(&h).since, since);
    let run = h.submit("ada", "k1");
    until("the job's hold", || held_by_the_job(&h));
    assert_eq!(hold_at(&h, since + 59).as_deref(), Some(JOB_RUNS));
    assert_eq!(hold_at(&h, since + 60), None);
    let expired = expired_lines(&h);
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(expired[0]["readings"]["marker_stands"], true);
    assert_eq!(expired[0]["held_admission"], true);
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(root(&h).join("job-marker").exists(), "no file is removed");
    let busy = ask(&h, ORCH, ORCH, JOB, "k2");
    assert_eq!(denial(busy), JOB_BUSY);
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    until("the record's release", || !job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

#[test]
fn a_restart_in_the_middle_of_a_kept_hold_keeps_its_clock() {
    let mut h = harness_job(leaves_its_marker, true, |_, job| job.held_limit_secs = 60);
    let (job, _) = start(&h, "k1");
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(0), .. }
    ));
    thread_ended(&h);
    let ended = meta(&h, job).ended_at.unwrap();
    assert_eq!(kept(&h).since, ended);
    // The record's end moves back, so a restart that took its own clock would not match it.
    let since = ended - 30;
    let mut record = meta(&h, job);
    record.ended_at = Some(since);
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.plant_meta(&record).unwrap();
    h.restart();
    assert_eq!(kept(&h).since, since, "the restart reads the record's end");
    assert_eq!(hold_at(&h, since + 59).as_deref(), Some(JOB_RUNS));
    h.restart();
    assert_eq!(kept(&h).since, since, "a second restart does not move it");
    assert_eq!(meta(&h, job).ended_at, Some(since));
    assert_eq!(hold_at(&h, since + 59).as_deref(), Some(JOB_RUNS));
    assert_eq!(hold_at(&h, since + 60), None);
    assert_eq!(expired_lines(&h).len(), 1);
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    until("the record's release", || !job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
}

#[test]
fn a_strict_job_live_past_its_max_secs_lifts_ordinary_admission_at_its_limit() {
    const MAX_SECS: u64 = 600;
    let h = harness_job(gated, false, |_, job| {
        job.max_secs = Some(MAX_SECS);
        job.held_limit_secs = 60;
    });
    let (job, _) = start(&h, "k1");
    until("the job's start", || starts(&root(&h)) == 1);
    until("the job's start record", || live_since(&h).is_some());
    let started = meta(&h, job).started_at.unwrap();
    let since = live_since(&h).unwrap();
    assert_eq!(since, started + MAX_SECS);
    let run = h.submit("bo", "k1");
    until("the job's hold", || held_by_the_job(&h));
    assert_eq!(hold_at(&h, since + 59).as_deref(), Some(JOB_RUNS));
    assert!(expired_lines(&h).is_empty());
    assert_eq!(hold_at(&h, since + 60), None);
    let expired = expired_lines(&h);
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(expired[0]["still_live"], true);
    assert_eq!(expired[0]["readings"]["phase"], "live");
    let unproven = expired[0]["unproven"].as_str().unwrap();
    assert!(unproven.contains("still runs"), "{unproven}");
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    assert_eq!(h.wait_starts(1), vec![run]);
    assert!(
        audit_lines(&h, "job-stop-intent").is_empty(),
        "nothing is signalled"
    );
    fs::write(root(&h).join("go"), "").unwrap();
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    until("the job's end", || !job_holds(&h));
    assert_eq!(expired_lines(&h).len(), 1);
    h.runner.finish(run);
}

#[test]
fn a_kept_hold_of_a_job_that_ended_past_its_max_secs_lifts_at_its_max_secs_plus_its_limit() {
    const MAX_SECS: u64 = 600;
    // Past the record's planted start, so the lift is still ahead when the job ends.
    const LIMIT: u64 = 3600;
    let h = harness_job(leaves_its_marker_after_go, true, |_, job| {
        job.max_secs = Some(MAX_SECS);
        job.held_limit_secs = LIMIT;
    });
    let (job, _) = start(&h, "k1");
    until("the job's start record", || {
        let recorded = meta(&h, job);
        recorded.pgid.is_some() && recorded.started_at.is_some()
    });
    // Its record says it started long enough ago that its max_secs passed before its end.
    let started = unix_now() - MAX_SECS - 100;
    let mut record = meta(&h, job);
    record.started_at = Some(started);
    let service = h.service.as_ref().unwrap();
    service.shared.lock().store.plant_meta(&record).unwrap();
    fs::write(root(&h).join("go"), "").unwrap();
    match h.wait(ORCH, job) {
        Reply::End {
            reason: Some(reason),
            ..
        } => assert_eq!(reason, MARKER_STANDS),
        other => panic!("the job's end: {other:?}"),
    }
    let ended = meta(&h, job).ended_at.unwrap();
    let since = started + MAX_SECS;
    assert!(since < ended, "{since} {ended}");
    let held = kept(&h);
    assert_eq!((held.since, held.limit_secs), (since, LIMIT), "{held:?}");
    let run = h.submit("bo", "k1");
    until("the job's hold", || held_by_the_job(&h));
    assert_eq!(hold_at(&h, since + LIMIT - 1).as_deref(), Some(JOB_RUNS));
    assert!(expired_lines(&h).is_empty());
    // Lifted at its max_secs plus its limit, long before its end plus its limit.
    assert_eq!(hold_at(&h, since + LIMIT), None);
    let expired = expired_lines(&h);
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(expired[0]["since"], since);
    assert_eq!(h.wait_starts(1), vec![run]);
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    until("the record's release", || !job_holds(&h));
    h.runner.finish(run);
}

/// A job that notes its start, makes its marker, waits for `go` for at most ten seconds, and
/// exits 0, leaving the marker behind.
fn leaves_its_marker_after_go(root: &Path) -> Vec<String> {
    sh(&format!(
        "echo start >> '{}'; touch '{}'; i=0; while [ ! -e '{}' ] && [ $i -lt 200 ]; do \
         sleep 0.05; i=$((i+1)); done; exit 0",
        root.join("starts").display(),
        root.join("job-marker").display(),
        root.join("go").display()
    ))
}

#[test]
fn a_live_hold_its_limit_lifted_stays_lifted_once_the_job_ends_with_its_marker_standing() {
    const MAX_SECS: u64 = 600;
    let h = harness_job(leaves_its_marker_after_go, true, |_, job| {
        job.max_secs = Some(MAX_SECS);
        job.held_limit_secs = 60;
    });
    let (job, _) = start(&h, "k1");
    until("the job's start record", || {
        live_since(&h).is_some() && meta(&h, job).started_at.is_some()
    });
    let since = live_since(&h).unwrap();
    let run = h.submit("bo", "k1");
    until("the job's hold", || held_by_the_job(&h));
    assert_eq!(hold_at(&h, since + 60), None);
    assert_eq!(h.wait_starts(1), vec![run]);
    fs::write(root(&h).join("go"), "").unwrap();
    match h.wait(ORCH, job) {
        Reply::End {
            reason: Some(reason),
            ..
        } => assert_eq!(reason, MARKER_STANDS),
        other => panic!("the job's end: {other:?}"),
    }
    let held = kept(&h);
    assert!(held.expired, "{held:?}");
    // The kept hold counts from the end, so its own clock would still hold a second before its
    // limit; the lift its live hold had wins.
    let ended = meta(&h, job).ended_at.unwrap();
    assert_eq!(held.since, ended, "{held:?}");
    assert_eq!(hold_at(&h, ended + 59), None);
    assert_eq!(expired_lines(&h).len(), 1, "one line per lift");
    assert_eq!(denial(ask(&h, ORCH, ORCH, JOB, "k2")), JOB_BUSY);
    fs::remove_file(root(&h).join("job-marker")).unwrap();
    until("the record's release", || !job_holds(&h));
    assert!(meta(&h, job).lock_released_at.is_some());
    h.runner.finish(run);
}

/// The child the runner records for ada's run, which the stand-in process table shows alive.
const LIVE_PID: i32 = 4242;
const LIVE_START: u64 = 1_800_000_000_000_000;

/// Ada's run started in slot 0 with a recorded child that the stand-in process table shows alive,
/// in a group that lists it; then the whole service crashed and started again, so the run is lost
/// and keeps its slot claim.
fn alive_at_a_restart(h: &mut Harness) -> RunId {
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.insert(LIVE_PID, vec![LIVE_PID]);
        procs.starts.insert(LIVE_PID, LIVE_START);
    }
    *h.runner.spawn.lock().unwrap() = Some((LIVE_PID, LIVE_PID, LIVE_START));
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.restart_after_crash();
    let recorded = meta(h, a);
    assert_eq!(recorded.state, State::Lost);
    assert!(recorded.lock_released_at.is_none(), "{recorded:?}");
    a
}

/// After a restart that found ada's run alive, the strict job is asked for and waits, and bo's
/// run is held behind it. Returns the job's run and bo's.
fn a_job_waits_behind_a_restart_left_run(h: &Harness, a: RunId) -> (RunId, RunId) {
    let job = accepted(h, "k1");
    let b = h.submit("bo", "k1");
    until("the job's hold", || {
        h.list_as("bo").hold.as_deref() == Some(JOB_RUNS)
    });
    // One look more under the service's lock: the job still waits, and nothing else started.
    look_after(h, 1);
    assert!(job_waits(h));
    assert_eq!(starts(&root(h)), 0);
    assert_eq!(h.runner.starts(), vec![a]);
    let detail = active(h).unwrap().detail();
    assert!(detail.contains(&a.to_string()), "{detail}");
    (job, b)
}

#[test]
fn a_strict_job_behind_a_run_a_restart_found_alive_starts_once_the_console_frees_that_run() {
    let mut h = harness(exits_3, false);
    let a = alive_at_a_restart(&mut h);
    let (job, b) = a_job_waits_behind_a_restart_left_run(&h, a);
    // The child and its group end; the pid now names another process.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(LIVE_PID, LIVE_START + 1);
    }
    let out = console(&h, &format!("reconcile {a}\n{a}\n"));
    assert!(
        out.contains(&format!("{a}: released its lock and recorded it free")),
        "{out}"
    );
    assert!(!out.contains("on your word"), "{out}");
    // Nothing else is done: the job starts on its own, ends, and its hold lifts.
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(starts(&root(&h)), 1);
    assert_eq!(h.wait_starts(2), vec![a, b]);
    assert!(audit_lines(&h, "operator-job-wait-expired").is_empty());
    h.runner.finish(b);
}

#[test]
fn a_strict_job_behind_a_run_a_restart_found_alive_starts_once_the_tick_frees_that_run() {
    let mut h = harness(exits_3, false);
    h.leftover_tick = true;
    let a = alive_at_a_restart(&mut h);
    h.slots.state.lock().unwrap().held[1] = Some(OTHER_CLAIM.into());
    let (job, b) = a_job_waits_behind_a_restart_left_run(&h, a);
    // The child and its group end; the pid now names another process. Nobody acts.
    {
        let mut procs = h.processes.state.lock().unwrap();
        procs.groups.clear();
        procs.starts.insert(LIVE_PID, LIVE_START + 1);
    }
    assert!(matches!(
        h.wait(ORCH, job),
        Reply::End { code: Some(3), .. }
    ));
    assert_eq!(starts(&root(&h)), 1);
    assert_eq!(h.wait_starts(2), vec![a, b]);
    {
        let slots = h.slots.state.lock().unwrap();
        assert_eq!(
            slots.takes.last().map(|(i, _)| *i),
            Some(0),
            "into the freed slot"
        );
        assert_eq!(slots.held[1].as_deref(), Some(OTHER_CLAIM));
    }
    assert!(meta(&h, a).lock_released_at.is_some());
    let freed = audit_lines(&h, "leftover-freed");
    assert_eq!(freed.len(), 1, "{freed:?}");
    assert_eq!(freed[0]["id"], a.to_string());
    assert_eq!(freed[0]["kind"], "restart-group-ended");
    assert!(
        audit_lines(&h, "reconcile-intent").is_empty(),
        "no console act"
    );
    assert!(audit_lines(&h, "operator-job-wait-expired").is_empty());
    h.runner.finish(b);
}

#[test]
fn a_strict_job_behind_a_run_a_restart_found_alive_gives_up_at_its_max_wait_with_no_console_act() {
    let mut h = harness(exits_3, false);
    // On, and it cannot free the run while its child lives.
    h.leftover_tick = true;
    let a = alive_at_a_restart(&mut h);
    let (job, b) = a_job_waits_behind_a_restart_left_run(&h, a);
    look_after(&h, DEFAULT_MAX_WAIT_SECS);
    assert!(!job_holds(&h));
    let reason = cancelled_with(&h, job);
    assert!(
        reason.starts_with(&format!("{JOB_WAITED_TOO_LONG}: ")),
        "{reason}"
    );
    assert!(reason.contains(&a.to_string()), "{reason}");
    assert_eq!(h.wait_starts(2), vec![a, b]);
    assert_eq!(starts(&root(&h)), 0);
    let left = meta(&h, a);
    assert_eq!(left.state, State::Lost);
    assert!(
        left.lock_released_at.is_none(),
        "the restart-left run keeps its claim"
    );
    h.runner.finish(b);
}

/// The set-aside run's lock was freed at its end, so no slot names it: the job waits on it only
/// within the waiting limit from its first sighting, which the job's own wait takes.
#[test]
fn a_strict_job_behind_a_set_aside_run_no_slot_names_waits_within_the_waiting_limit_only() {
    let mut h = harness(exits_3, false);
    let a = set_aside_run(&mut h);
    let job = accepted(&h, "k1");
    until("the job's wait", || job_waits(&h));
    let (seen, limit) = {
        let shared = &h.service.as_ref().unwrap().shared;
        let inner = shared.lock();
        let seen = inner.claims_seen.get(&a).copied();
        (seen, shared.config.waiting_limit_secs)
    };
    let seen = seen.expect("the job's wait took the first sighting");
    look_at(&h, seen + limit - 1);
    assert!(job_waits(&h), "within the waiting limit");
    let detail = active(&h).unwrap().detail();
    assert!(
        detail.contains(&format!("runs {a} have records that do not parse")),
        "{detail}"
    );
    look_at(&h, seen + limit);
    assert!(
        matches!(h.wait(ORCH, job), Reply::End { code: Some(3), .. }),
        "at the limit the job starts and runs to its own exit"
    );
    assert_eq!(starts(&root(&h)), 1);
    assert!(audit_lines(&h, "operator-job-wait-expired").is_empty());
}

#[test]
fn a_strict_job_behind_a_run_whose_record_does_not_parse_names_it_and_gives_up_at_its_max_wait() {
    let mut h = harness(exits_3, false);
    let a = set_aside_run(&mut h);
    let job = accepted(&h, "k1");
    until("the job's wait", || job_waits(&h));
    look_after(&h, 1);
    assert!(job_waits(&h));
    let detail = active(&h).unwrap().detail();
    assert!(
        detail.contains(&format!("runs {a} have records that do not parse")),
        "{detail}"
    );
    assert!(!detail.contains("the runs cannot be read"), "{detail}");
    look_after(&h, DEFAULT_MAX_WAIT_SECS);
    assert!(!job_holds(&h));
    let reason = cancelled_with(&h, job);
    assert!(
        reason.starts_with(&format!("{JOB_WAITED_TOO_LONG}: ")),
        "{reason}"
    );
    assert_eq!(starts(&root(&h)), 0);
}

/// Whether run `id` is a live run of the service.
fn is_live(h: &Harness, id: RunId) -> bool {
    h.service.as_ref().unwrap().shared.lock().live.contains(&id)
}

/// Run `id`'s first sighting as a set-aside run, if one is taken.
fn first_sighting(h: &Harness, id: RunId) -> Option<u64> {
    let shared = &h.service.as_ref().unwrap().shared;
    shared.lock().claims_seen.get(&id).copied()
}

/// A live run of ada's, its slot lock in heavy-run's whole form, whose record no longer parses.
fn live_set_aside_run(h: &Harness) -> RunId {
    h.slots.state.lock().unwrap().whole_lines = true;
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    until("the run recorded running", || {
        meta(h, a).state == State::Running
    });
    let inner = h.service.as_ref().unwrap().shared.lock();
    fs::write(
        inner.store.run_dir(a).join("meta.json"),
        b"{ \"id\": cut off",
    )
    .unwrap();
    a
}

/// A live run whose record does not parse is a child of this service, so a strict job waits until
/// it ends and names it, however long since its first sighting. Its clean end frees its slot
/// though its record cannot be written, so no slot names it: the job then waits on it only within
/// the waiting limit from the first sighting after that end.
#[test]
fn a_strict_job_behind_a_live_run_whose_record_does_not_parse_waits_until_it_ends() {
    let h = harness(exits_3, false);
    let a = live_set_aside_run(&h);
    let job = accepted(&h, "k1");
    until("the job's wait", || job_waits(&h));
    let limit = h.service.as_ref().unwrap().shared.config.waiting_limit_secs;
    let live = format!("runs {a} are live and their records do not parse");
    let may_hold = format!("runs {a} have records that do not parse and may hold a slot");

    look_at(&h, unix_now() + 10 * limit);
    assert!(
        job_waits(&h),
        "past the waiting limit the live run still holds the job"
    );
    let detail = active(&h).unwrap().detail();
    assert!(detail.contains(&live), "{detail}");
    assert!(!detail.contains("may hold a slot"), "{detail}");
    assert_eq!(
        first_sighting(&h, a),
        None,
        "a live run's wait has no waiting limit"
    );
    look_after(&h, DEFAULT_MAX_WAIT_SECS);
    assert!(
        job_waits(&h),
        "it drains, so the job's max_wait_secs does not count"
    );
    assert!(audit_lines(&h, "operator-job-wait-expired").is_empty());
    assert_eq!(starts(&root(&h)), 0);

    h.runner.finish(a);
    until("the run's end", || !is_live(&h, a));
    look_at(&h, unix_now());
    let seen = first_sighting(&h, a).expect("the job's wait took the first sighting");
    look_at(&h, seen + limit - 1);
    assert!(job_waits(&h), "within the waiting limit it still counts");
    let detail = active(&h).unwrap().detail();
    assert!(detail.contains(&may_hold), "{detail}");
    assert!(!detail.contains(&live), "{detail}");
    look_at(&h, seen + limit);
    assert!(
        matches!(h.wait(ORCH, job), Reply::End { code: Some(3), .. }),
        "at the limit the job starts and runs to its own exit"
    );
    assert_eq!(starts(&root(&h)), 1);
    assert!(audit_lines(&h, "operator-job-wait-expired").is_empty());
    assert!(audit_lines(&h, "operator-job-drain-expired").is_empty());
}

/// A live run whose record does not parse drains: the job waits on it only until its
/// `max_drain_secs`, and the audit names it.
#[test]
fn a_strict_job_behind_a_live_run_whose_record_does_not_parse_drains_until_its_max_drain_secs() {
    const LIMIT: u64 = 900;
    let h = harness_job(exits_3, false, |_, job| job.max_drain_secs = LIMIT);
    let a = live_set_aside_run(&h);
    let job = accepted(&h, "k1");
    until("the job's wait", || job_waits(&h));
    let second = h.submit("bo", "k1");
    until("the drain hold", || {
        h.list_as("bo").hold == Some(drain_hold(1))
    });
    look_after(&h, LIMIT - 1);
    assert!(
        job_waits(&h),
        "short of its max_drain_secs, the job still waits"
    );
    assert!(audit_lines(&h, "operator-job-drain-expired").is_empty());
    assert_eq!(
        h.runner.starts(),
        vec![a],
        "nothing new is admitted while the drain lasts"
    );
    assert_eq!(h.list_as("bo").hold, Some(drain_hold(1)));

    look_after(&h, LIMIT);
    assert!(!job_holds(&h));
    // Ordinary admission reopens while the live run still runs.
    assert_eq!(h.wait_starts(2), vec![a, second]);
    let reason = cancelled_with(&h, job);
    assert!(
        reason.starts_with(JOB_DRAINED_TOO_LONG) && reason.ends_with('1'),
        "{reason}"
    );
    let expired = audit_lines(&h, "operator-job-drain-expired");
    assert_eq!(expired.len(), 1, "{expired:?}");
    assert_eq!(expired[0]["runs"], serde_json::json!([a.to_string()]));
    assert_eq!(expired[0]["drained_s"], LIMIT);
    assert_eq!(starts(&root(&h)), 0);
    h.runner.finish(a);
    h.runner.finish(second);
}

/// The whole holder line of run `id` of `holder` with no service id, as this store wrote before
/// its lines carried one.
fn holder_line(id: RunId, holder: &str) -> String {
    format!("{} pid=1 token=0000000000000001\n", id.lock_holder(holder))
}

/// Ada's run, ended with its slot freed; then its record is removed by hand and slot 0's lock
/// names it again, so a lock names a run with no record.
fn recordless_lock(h: &Harness) -> RunId {
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    h.runner.finish(a);
    assert!(matches!(h.wait("ada", a), Reply::End { .. }));
    let path = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.run_dir(a).join("meta.json")
    };
    fs::remove_file(path).unwrap();
    h.slots.state.lock().unwrap().held[0] = Some(holder_line(a, "ada"));
    a
}

#[test]
fn a_strict_job_behind_a_lock_that_names_a_run_with_no_record_gives_up_at_its_max_wait() {
    let h = harness(exits_3, false);
    let a = recordless_lock(&h);
    let job = accepted(&h, "k1");
    until("the job's wait", || job_waits(&h));
    look_after(&h, DEFAULT_MAX_WAIT_SECS - 1);
    assert!(
        job_waits(&h),
        "a second short of its max_wait_secs, the job still waits"
    );
    let detail = active(&h).unwrap().detail();
    assert!(
        detail.contains(&format!("slot locks name runs {a} that have no record")),
        "{detail}"
    );
    assert!(audit_lines(&h, "operator-job-wait-expired").is_empty());

    look_after(&h, DEFAULT_MAX_WAIT_SECS);
    assert!(!job_holds(&h));
    let reason = cancelled_with(&h, job);
    assert!(
        reason.starts_with(&format!("{JOB_WAITED_TOO_LONG}: ")),
        "{reason}"
    );
    assert_eq!(audit_lines(&h, "operator-job-wait-expired").len(), 1);
    assert_eq!(starts(&root(&h)), 0);
    assert_eq!(
        h.slots.state.lock().unwrap().held[0],
        Some(holder_line(a, "ada")),
        "nothing frees the lock"
    );
}

#[test]
fn a_strict_job_does_not_wait_on_a_lock_that_names_a_run_number_this_store_never_gave_out() {
    let h = harness(exits_3, false);
    let issued_below = {
        let shared = &h.service.as_ref().unwrap().shared;
        shared.lock().store.issued_below()
    };
    let other = holder_line(RunId(issued_below + 100), "ada");
    h.slots.state.lock().unwrap().held[0] = Some(other.clone());
    let job = accepted(&h, "k1");
    assert!(
        matches!(h.wait(ORCH, job), Reply::End { code: Some(3), .. }),
        "the job starts and runs to its own exit"
    );
    assert_eq!(starts(&root(&h)), 1);
    assert!(audit_lines(&h, "operator-job-wait-expired").is_empty());
    assert_eq!(h.slots.state.lock().unwrap().held[0], Some(other));
}
