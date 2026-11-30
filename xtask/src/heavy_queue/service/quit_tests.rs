//! Quit with drain and force quit, driven through the console's input seam over the admission
//! tests' harness. A drain denies every new submit and operator job with one fixed text, ends each
//! queued run with that text and its ended notice, lets each started run and job go on to its own
//! recorded end, and only then lets the service stop. The end of the console's input, an input or
//! an output that fails, and a signal's flag all drain. A force quit asks the runner's cancel for
//! each started run, and the job's own stop with its SIGKILL armed, once each, a run still
//! starting as soon as its runner holds it; it records why, and gives up, naming what is left,
//! once its wait passes. That wait is longer while the operator job has not recorded its end. A stop
//! the runner refuses is asked again a few times and never names the force as the run's end, nor
//! does a stop an operator asked first. `quit force` drains before its prompt, so a submit sent
//! while it waits is denied, and a force not confirmed drains as a plain quit. A second stop signal
//! during a drain ends the wait and stops no run. An end line still being sent holds the stop until
//! it is out.

use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicI32};

use super::admission_tests::{Harness, KeepRunner};
use super::console::Actor;
use super::operator_act::Acted;
use super::operator_job_tests::{self as jobs, JOB, ORCH};
use super::quit::Quit;
use super::reconcile_tests::{console, events};
use super::*;

const PATIENCE: Duration = Duration::from_secs(10);
/// Long enough for a stop that does not wait to have returned.
const SETTLE: Duration = Duration::from_millis(300);
const DRAINING: &str = "draining for a restart";
const FORCED: &str = "stopped by the operator's force quit of the run service";

/// One run of ada's, started and running.
fn one_running() -> (Harness, RunId) {
    let h = Harness::start(&["ada", "bo"]);
    let a = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![a]);
    jobs::until("the run's start record", || {
        jobs::meta(&h, a).state == State::Running
    });
    (h, a)
}

fn denial(reply: Reply) -> String {
    match reply {
        Reply::Denied { reason } => reason,
        other => panic!("not denied: {other:?}"),
    }
}

fn submit_reply(h: &Harness, holder: &str, key: &str) -> Reply {
    h.client().call(&h.submit_op(holder, key)).unwrap()
}

/// Runs `stop`, a wait for the service's stop, on a thread of its own, and `meanwhile` once that
/// wait has had [`SETTLE`] to return. Gives whether it had returned by then, and what it returned.
fn meanwhile<T: Send>(stop: impl FnOnce() -> T + Send, meanwhile: impl FnOnce()) -> (bool, T) {
    thread::scope(|scope| {
        let waits = scope.spawn(stop);
        thread::sleep(SETTLE);
        let early = waits.is_finished();
        meanwhile();
        (early, waits.join().unwrap())
    })
}

/// [`meanwhile`] for the service's wait for its stop on `lines` at a terminal, with what it wrote.
fn stopped_after(h: &Harness, lines: &str, then: impl FnOnce()) -> (bool, io::Result<()>, String) {
    let service = h.service.as_ref().unwrap();
    let mut out = Vec::new();
    let input = Cursor::new(lines.as_bytes().to_vec());
    let (early, ended) = meanwhile(|| service.until_stopped(input, &mut out, true), then);
    (early, ended, String::from_utf8(out).unwrap())
}

/// An input whose every read fails, and an output whose every write fails, as a terminal that
/// went away gives.
struct Gone;

impl Read for Gone {
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("the terminal went away"))
    }
}

impl Write for Gone {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::other("the terminal went away"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A connection's writer that takes [`SETTLE`] over each write, then keeps it.
struct SlowWriter(Arc<Mutex<Vec<u8>>>);

impl Write for SlowWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        thread::sleep(SETTLE);
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A runner whose start waits for the test, then hands the run to the harness's runner, so a
/// run stays in its start for as long as the test holds it.
struct SlowStart {
    go: Mutex<mpsc::Receiver<()>>,
    then: Arc<KeepRunner>,
}

impl Runner for SlowStart {
    fn start(&self, run: StartRun, done: Completion) -> std::result::Result<(), StartError> {
        // A dropped sender lets the start go on too, so a failing test never hangs the service.
        let _ = self.go.lock().unwrap().recv();
        self.then.start(run, done)
    }

    fn cancel(&self, id: RunId) -> std::result::Result<(), String> {
        self.then.cancel(id)
    }
}

/// The operator job of [`jobs::harness`], started, with its start recorded.
fn job_running(h: &Harness) -> RunId {
    let (job, _) = jobs::start(h, "k1");
    jobs::until("the job's start", || jobs::starts(&jobs::root(h)) == 1);
    jobs::until("the job's start record", || {
        jobs::meta(h, job).pgid.is_some()
    });
    job
}

#[test]
fn a_drain_denies_a_new_submit_with_the_draining_text() {
    let (h, a) = one_running();
    console(&h, "quit\n");
    let why = denial(submit_reply(&h, "bo", "k2"));
    assert!(why.contains(DRAINING), "{why}");
    assert!(why.contains("under a new key"), "{why}");
    // A reconnecting client still gets its own run back.
    match submit_reply(&h, "ada", "k1") {
        Reply::Submitted { id, dedup, .. } => assert_eq!((id, dedup), (a, true)),
        other => panic!("ada's own run: {other:?}"),
    }
    assert_eq!(events(&h, "quit-drain").len(), 1);
}

#[test]
fn a_drain_denies_a_new_operator_job_with_the_draining_text() {
    let h = jobs::harness(jobs::gated, false);
    // `exit` is `quit`.
    console(&h, "exit\n");
    let op = Op::SubmitJob {
        credential: h.creds[ORCH].clone(),
        holder: ORCH.into(),
        job: JOB.into(),
        key: "k1".into(),
    };
    let why = denial(h.client().call(&op).unwrap());
    assert!(why.contains(DRAINING), "{why}");
    assert_eq!(jobs::starts(&jobs::root(&h)), 0);
}

#[test]
fn a_drain_lets_a_started_run_finish_and_records_it_before_the_service_stops() {
    let (h, a) = one_running();
    let (early, ended, out) = stopped_after(&h, "quit\n", || h.runner.finish(a));
    assert!(!early, "the stop did not wait for {a}: {out}");
    ended.unwrap();
    assert!(
        out.contains(&format!("draining: waits for {a} (ada, running)")),
        "{out}"
    );
    assert_eq!(jobs::meta(&h, a).state, State::Ok);
    match h.wait("ada", a) {
        Reply::End { state, code, .. } => assert_eq!((state, code), (State::Ok, Some(0))),
        other => panic!("ada's run: {other:?}"),
    }
}

#[test]
fn a_drain_ends_each_queued_run_with_the_draining_text_and_its_notice() {
    let h = Harness::start(&["ada", "bo", "cy"]);
    let (a, b) = (h.submit("ada", "k1"), h.submit("bo", "k2"));
    h.wait_starts(2);
    let c = h.submit("cy", "k3");
    assert_eq!(jobs::meta(&h, c).state, State::Queued);
    console(&h, "quit\n");
    let record = jobs::meta(&h, c);
    assert_eq!(
        record.state,
        State::Cancelled,
        "the queued run was not ended"
    );
    match h.wait("cy", c) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            let reason = reason.expect("the end names the drain");
            assert!(reason.contains(DRAINING), "{reason}");
            assert!(reason.contains("under a new key"), "{reason}");
        }
        other => panic!("cy's run: {other:?}"),
    }
    assert_eq!(h.ended_notices("cy", c), 1);
    assert_eq!(
        h.runner.starts(),
        vec![a, b],
        "the queued run never started"
    );
    let drained = events(&h, "quit-drain");
    assert_eq!(
        drained[0]["cancelled"],
        json!([c.to_string()]),
        "{drained:?}"
    );
}

#[test]
fn a_force_quit_asks_the_runner_to_end_each_started_run_and_records_why() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    let out = console(&h, "quit force\nforce\n");
    assert!(out.contains("asked its runner to end it"), "{out}");
    assert_eq!(*h.runner.cancels.lock().unwrap(), vec![a]);
    let intents = events(&h, "run-stop-intent");
    assert_eq!(intents.len(), 1, "{intents:?}");
    assert_eq!(intents[0]["by"], "console", "{intents:?}");
    assert_eq!(events(&h, "quit-force").len(), 1);
    h.runner.finish_cancelled_held(a, "its group may still run");
    let record = jobs::meta(&h, a);
    assert_eq!(record.state, State::Cancelled);
    assert_eq!(record.reason.as_deref(), Some(FORCED));
    match h.wait("ada", a) {
        Reply::End { state, reason, .. } => {
            assert_eq!(state, State::Cancelled);
            assert_eq!(reason.as_deref(), Some(FORCED));
        }
        other => panic!("ada's run: {other:?}"),
    }
    let why = denial(submit_reply(&h, "bo", "k2"));
    assert!(why.contains(DRAINING), "{why}");
}

#[test]
fn a_force_quit_not_confirmed_drains_as_a_plain_quit() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    let out = console(&h, "quit force\nno\n");
    assert!(out.contains("the drain has begun"), "{out}");
    assert!(
        out.contains("not confirmed; the drain goes on as a plain quit"),
        "{out}"
    );
    assert!(h.runner.cancels.lock().unwrap().is_empty());
    assert_eq!(jobs::meta(&h, a).state, State::Running);
    let why = denial(submit_reply(&h, "bo", "k2"));
    assert!(why.contains(DRAINING), "{why}");
    assert_eq!(events(&h, "quit-drain").len(), 1);
    assert!(events(&h, "quit-force").is_empty());
}

/// The console's input: its first read gives `quit force`; its second, the read of the
/// confirmation, runs `meanwhile` and then gives `no`; then it ends.
struct Confirm<F: FnMut()> {
    reads: u8,
    meanwhile: F,
}

impl<F: FnMut()> Read for Confirm<F> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.reads += 1;
        let line: &[u8] = match self.reads {
            1 => b"quit force\n",
            2 => {
                (self.meanwhile)();
                b"no\n"
            }
            _ => b"",
        };
        buf[..line.len()].copy_from_slice(line);
        Ok(line.len())
    }
}

#[test]
fn a_submit_sent_while_the_force_quits_confirmation_waits_is_denied() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    let mut denied = None;
    let mut out = Vec::new();
    let input = BufReader::new(Confirm {
        reads: 0,
        meanwhile: || denied = Some(denial(submit_reply(&h, "bo", "k2"))),
    });
    h.service
        .as_ref()
        .unwrap()
        .console(input, &mut out, true)
        .unwrap();
    let why = denied.expect("the confirmation was read");
    assert!(why.contains(DRAINING), "{why}");
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.contains("not confirmed; the drain goes on as a plain quit"),
        "{out}"
    );
    assert!(h.runner.cancels.lock().unwrap().is_empty());
    assert_eq!(jobs::meta(&h, a).state, State::Running);
}

#[test]
fn quit_typed_twice_still_drains_and_stops_no_run() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    let out = console(&h, "quit\nquit\n");
    assert!(
        out.contains(&format!("draining: waits for {a} (ada, running)")),
        "{out}"
    );
    assert!(out.contains("quit force"), "{out}");
    assert!(h.runner.cancels.lock().unwrap().is_empty());
    assert_eq!(jobs::meta(&h, a).state, State::Running);
    assert_eq!(events(&h, "quit-drain").len(), 1);
}

#[test]
fn quit_force_during_a_drain_stops_the_started_runs() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    console(&h, "quit\n");
    assert!(h.runner.cancels.lock().unwrap().is_empty());
    console(&h, "quit force\nforce\n");
    assert_eq!(*h.runner.cancels.lock().unwrap(), vec![a]);
    assert_eq!(events(&h, "quit-drain").len(), 1);
    assert_eq!(events(&h, "quit-force").len(), 1);
    h.runner.finish_cancelled_held(a, "its group may still run");
    assert_eq!(jobs::meta(&h, a).reason.as_deref(), Some(FORCED));
}

#[test]
fn a_force_quit_whose_confirmation_is_the_inputs_end_drains_as_a_plain_quit() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    let out = console(&h, "quit force\n");
    assert!(
        out.contains("not confirmed; the drain goes on as a plain quit"),
        "{out}"
    );
    assert!(h.runner.cancels.lock().unwrap().is_empty());
    assert_eq!(jobs::meta(&h, a).state, State::Running);
    assert_eq!(events(&h, "quit-force-unconfirmed").len(), 1);
    assert!(events(&h, "quit-force").is_empty());
    assert_eq!(events(&h, "quit-drain").len(), 1);
}

#[test]
fn a_run_its_limit_ended_after_a_force_quit_keeps_the_limits_reason() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    console(&h, "quit force\nforce\n");
    assert_eq!(*h.runner.cancels.lock().unwrap(), vec![a]);
    h.runner.finish_run_limited(a, false);
    let record = jobs::meta(&h, a);
    assert_eq!(record.state, State::Cancelled);
    assert_eq!(
        record.reason.as_deref(),
        Some(crate::heavy_queue::command_runner::RUN_LIMITED)
    );
}

#[test]
fn a_force_quit_asks_a_refused_stop_again_and_never_names_itself_as_that_runs_end() {
    // The harness's runner refuses every cancel.
    let (h, a) = one_running();
    console(&h, "quit force\nforce\n");
    let service = h.service.as_ref().unwrap();
    let mut out = Vec::new();
    let left = service.until_quit_within(&mut out, &AtomicI32::new(0), SETTLE);
    assert_eq!(left, vec![a]);
    let intents = events(&h, "run-stop-intent");
    assert_eq!(
        intents.len(),
        3,
        "asked three times, then no more: {intents:?}"
    );
    assert!(h.runner.cancels.lock().unwrap().is_empty());
    // An end that comes later is not the force quit's.
    h.runner.finish_cancelled(a, Some(0));
    let record = jobs::meta(&h, a);
    assert_eq!(record.state, State::Cancelled);
    assert_ne!(record.reason.as_deref(), Some(FORCED));
}

#[test]
fn a_run_an_operators_stop_asked_first_keeps_that_stops_end_under_a_force_quit() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    let shared = &h.service.as_ref().unwrap().shared;
    shared.begin_drain("the test's drain");
    shared.lock().quit = Quit::Forcing {
        asked: BTreeSet::new(),
        asked_at: Instant::now(),
        refused: BTreeMap::new(),
    };
    // The operator's stop comes between the pass's look and the pass's own stop.
    let lines = shared.force_pass_with(|id| {
        let (first, line) = shared.stop_run(id, Actor::Console);
        assert_eq!(first, Acted::Changed, "{line}");
        shared.stop_run(id, Actor::Console)
    });
    assert!(lines[0].contains("already asked"), "{lines:?}");
    assert!(!shared.lock().quit.forced(a));
    assert_eq!(*h.runner.cancels.lock().unwrap(), vec![a], "asked once");
    h.runner.finish_cancelled_held(a, "its group may still run");
    let record = jobs::meta(&h, a);
    assert_eq!(record.state, State::Cancelled);
    assert_eq!(record.reason.as_deref(), Some(CANCELLED));
}

/// A job that makes its marker, notes its start, and waits for at most ten seconds; a SIGTERM
/// ends it with its marker left behind.
fn keeps_its_marker(root: &Path) -> Vec<String> {
    jobs::sh(&format!(
        "touch '{}'; echo start >> '{}'; i=0; while [ $i -lt 200 ]; do sleep 0.05; \
         i=$((i+1)); done; exit 3",
        root.join("job-marker").display(),
        root.join("starts").display()
    ))
}

#[test]
fn a_force_quit_waits_for_a_stopped_job_whose_marker_stays_to_record_its_end() {
    // The job's thread waits one second for the marker before it records the end, longer than
    // the wait this test gives the force.
    let h = jobs::harness(keeps_its_marker, true);
    let job = job_running(&h);
    let marker = jobs::root(&h).join("job-marker");
    assert!(marker.exists());
    console(&h, "quit force\nforce\n");
    let service = h.service.as_ref().unwrap();
    let mut out = Vec::new();
    let left = service.until_quit_within(&mut out, &AtomicI32::new(0), SETTLE);
    let out = String::from_utf8(out).unwrap();
    assert!(left.is_empty(), "the job's end was not waited for: {out}");
    assert!(
        out.contains(&format!(
            "forcing: waits for {job} (operator job {JOB}), at most 3s"
        )),
        "{out}"
    );
    let record = jobs::meta(&h, job);
    assert_eq!(record.state, State::Failed);
    assert_eq!(
        record.reason.as_deref(),
        Some(crate::heavy_queue::operator_job::STOPPED_BY_OPERATOR)
    );
    assert!(marker.exists(), "no file is removed");
    fs::remove_file(&marker).unwrap();
}

#[test]
fn a_drain_ends_a_job_that_waits_to_start_with_the_draining_text_and_never_starts_it() {
    let h = jobs::harness(jobs::exits_3, false);
    let run = h.submit("ada", "k1");
    assert_eq!(h.wait_starts(1), vec![run]);
    let job = jobs::accepted(&h, "k1");
    jobs::until("the job's wait to start", || jobs::job_waits(&h));
    let (early, ended, out) = stopped_after(&h, "quit\n", || {
        let record = jobs::meta(&h, job);
        assert_eq!(record.state, State::Cancelled, "the job was not ended");
        let reason = record.reason.expect("the end names the drain");
        assert!(reason.contains(DRAINING), "{reason}");
        match h.wait(ORCH, job) {
            Reply::End { state, reason, .. } => {
                assert_eq!(state, State::Cancelled);
                assert!(reason.is_some_and(|reason| reason.contains(DRAINING)));
            }
            other => panic!("the job's run: {other:?}"),
        }
        let drained = events(&h, "quit-drain");
        assert_eq!(
            drained[0]["cancelled"],
            json!([job.to_string()]),
            "{drained:?}"
        );
        assert_eq!(drained[0]["waits"], json!([run.to_string()]), "{drained:?}");
        h.runner.finish(run);
    });
    assert!(!early, "the stop did not wait for {run}: {out}");
    ended.unwrap();
    // A scheduler tick more: the job did not start once the run it waited for ended.
    thread::sleep(Duration::from_millis(1200));
    assert_eq!(jobs::starts(&jobs::root(&h)), 0);
    assert_eq!(jobs::meta(&h, job).state, State::Cancelled);
}

#[test]
fn the_help_text_names_quit_with_drain_and_quit_force() {
    let h = Harness::start(&["ada"]);
    let out = console(&h, "help\n");
    assert!(out.contains("quit (drain:"), "{out}");
    assert!(
        out.contains("quit force (stop every started run now"),
        "{out}"
    );
}

#[test]
fn the_end_of_the_consoles_input_drains_and_never_stops_a_started_run() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    let (early, ended, out) = stopped_after(&h, "", || {
        assert!(h.runner.cancels.lock().unwrap().is_empty());
        let why = denial(submit_reply(&h, "bo", "k2"));
        assert!(why.contains(DRAINING), "{why}");
        h.runner.finish(a);
    });
    assert!(!early, "the stop did not wait for {a}: {out}");
    ended.unwrap();
    assert_eq!(jobs::meta(&h, a).state, State::Ok);
}

#[test]
fn quit_force_with_nothing_started_drains_and_asks_nothing() {
    let h = Harness::start(&["ada"]);
    let out = console(&h, "quit force\n");
    assert!(!out.contains("type force again"), "{out}");
    assert!(
        out.contains("nothing this service started still runs"),
        "{out}"
    );
    let why = denial(submit_reply(&h, "ada", "k1"));
    assert!(why.contains(DRAINING), "{why}");
    assert!(events(&h, "quit-force").is_empty());
}

#[test]
fn an_input_that_fails_drains_and_is_the_error_once_the_started_run_ended() {
    let (h, a) = one_running();
    let service = h.service.as_ref().unwrap();
    let mut out = Vec::new();
    let (early, ended) = meanwhile(
        || service.until_stopped(BufReader::new(Gone), &mut out, true),
        || h.runner.finish(a),
    );
    assert!(!early, "the stop did not wait for {a}");
    let e = ended.expect_err("a read error is an error");
    assert!(e.to_string().contains("the terminal went away"), "{e}");
    assert_eq!(jobs::meta(&h, a).state, State::Ok);
}

#[test]
fn an_output_that_fails_drains_and_still_waits_for_the_started_run() {
    let (h, a) = one_running();
    let service = h.service.as_ref().unwrap();
    let input = Cursor::new(b"held\n".to_vec());
    let (early, ended) = meanwhile(
        || service.until_stopped(input, &mut Gone, true),
        || h.runner.finish(a),
    );
    assert!(!early, "the stop did not wait for {a}");
    ended.expect_err("a write error is an error");
    assert_eq!(jobs::meta(&h, a).state, State::Ok);
    assert_eq!(events(&h, "quit-drain").len(), 1);
}

#[test]
fn a_stop_signals_flag_drains_and_never_stops_a_started_run() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    let service = h.service.as_ref().unwrap();
    let signal = AtomicI32::new(libc::SIGHUP);
    let mut out = Vec::new();
    let (early, left) = meanwhile(
        || service.until_quit(&mut out, &signal),
        || {
            let why = denial(submit_reply(&h, "bo", "k2"));
            assert!(why.contains(DRAINING), "{why}");
            assert!(h.runner.cancels.lock().unwrap().is_empty());
            h.runner.finish(a);
        },
    );
    assert!(!early, "the stop did not wait for {a}");
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(jobs::meta(&h, a).state, State::Ok);
    let drained = events(&h, "quit-drain");
    assert_eq!(drained.len(), 1, "{drained:?}");
    assert_eq!(drained[0]["reason"], format!("signal {}", libc::SIGHUP));
    assert_eq!(drained[0]["waits"], json!([a.to_string()]), "{drained:?}");
}

#[test]
fn with_no_quit_and_no_signal_the_service_goes_on_serving() {
    let h = Harness::start(&["ada"]);
    let service = h.service.as_ref().unwrap();
    let signal = AtomicI32::new(0);
    let returned = AtomicBool::new(false);
    let mut out = Vec::new();
    let (early, left) = meanwhile(
        || {
            let left = service.until_quit(&mut out, &signal);
            returned.store(true, Ordering::SeqCst);
            left
        },
        || {
            assert!(matches!(
                submit_reply(&h, "ada", "k1"),
                Reply::Submitted { .. }
            ));
            // Started first, so the drain the signal begins finds it running, not queued.
            let a = h.wait_starts(1)[0];
            thread::sleep(SETTLE);
            assert!(
                !returned.load(Ordering::SeqCst),
                "the wait returned with a run live and no stop asked"
            );
            signal.store(libc::SIGTERM, Ordering::SeqCst);
            h.runner.finish(a);
        },
    );
    assert!(!early, "nothing asked for a stop");
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_second_stop_signal_during_a_drain_ends_the_wait_and_stops_no_run() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    let service = h.service.as_ref().unwrap();
    let signal = AtomicI32::new(libc::SIGHUP);
    let mut out = Vec::new();
    let (early, left) = meanwhile(
        || service.until_quit(&mut out, &signal),
        || {
            assert_eq!(events(&h, "quit-drain").len(), 1);
            signal.store(libc::SIGTERM, Ordering::SeqCst);
        },
    );
    assert!(!early, "the first signal ended the wait");
    assert_eq!(left, vec![a]);
    assert!(h.runner.cancels.lock().unwrap().is_empty());
    assert!(events(&h, "run-stop-intent").is_empty());
    assert!(events(&h, "quit-force").is_empty());
    assert_eq!(jobs::meta(&h, a).state, State::Running);
    let again = events(&h, "quit-signal-again");
    assert_eq!(again.len(), 1, "{again:?}");
    assert_eq!(again[0]["signal"], libc::SIGTERM, "{again:?}");
    assert_eq!(again[0]["left"], json!([a.to_string()]), "{again:?}");
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.contains(&format!(
            "signal {} again: stops now and forces nothing; {a} (ada, running) left running",
            libc::SIGTERM
        )),
        "{out}"
    );
    h.runner.finish(a);
}

#[test]
fn a_force_quit_gives_up_once_its_wait_passes_and_names_what_it_left() {
    let (h, a) = one_running();
    *h.runner.cancellable.lock().unwrap() = true;
    console(&h, "quit force\nforce\n");
    let service = h.service.as_ref().unwrap();
    let mut out = Vec::new();
    let left = service.until_quit_within(&mut out, &AtomicI32::new(0), SETTLE);
    assert_eq!(left, vec![a]);
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.contains(&format!("forcing: waits for {a} (ada, running)")),
        "{out}"
    );
    assert!(out.contains("did not end within"), "{out}");
    assert!(out.contains("left running"), "{out}");
    assert_eq!(*h.runner.cancels.lock().unwrap(), vec![a], "asked once");
    assert_eq!(events(&h, "run-stop-intent").len(), 1);
}

#[test]
fn a_force_quit_stops_a_run_still_starting_as_soon_as_its_runner_holds_it() {
    let mut h = Harness::unstarted(&["ada"]);
    let (go, wait) = mpsc::channel();
    let mut parts = h.parts();
    parts.runner = Arc::new(SlowStart {
        go: Mutex::new(wait),
        then: Arc::clone(&h.runner),
    });
    h.service = Some(
        start_reading(
            parts,
            Arc::clone(&h.processes) as Arc<dyn Processes>,
            Tick {
                frees_leftovers: false,
                output_max: h.output_max,
            },
        )
        .unwrap(),
    );
    *h.runner.cancellable.lock().unwrap() = true;
    let a = h.submit("ada", "k1");
    jobs::until("the run's start under way", || {
        jobs::meta(&h, a).state == State::Spawning
    });
    let out = console(&h, "quit force\nforce\n");
    assert!(
        out.contains(&format!("quit force stops {a} (ada, spawning) now")),
        "{out}"
    );
    assert!(h.runner.cancels.lock().unwrap().is_empty(), "no stop yet");
    assert!(
        events(&h, "run-stop-intent").is_empty(),
        "nothing asked yet"
    );
    let service = h.service.as_ref().unwrap();
    let mut out = Vec::new();
    let (early, left) = meanwhile(
        || service.until_quit_within(&mut out, &AtomicI32::new(0), PATIENCE),
        || {
            go.send(()).unwrap();
            jobs::until("the stop of the run once it runs", || {
                *h.runner.cancels.lock().unwrap() == vec![a]
            });
            h.runner.finish_cancelled_held(a, "its group may still run");
        },
    );
    assert!(!early, "the stop did not wait for {a}");
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(events(&h, "run-stop-intent").len(), 1, "asked once");
    assert_eq!(jobs::meta(&h, a).reason.as_deref(), Some(FORCED));
}

#[test]
fn a_force_quit_stops_the_operator_job_with_its_one_sigkill_armed() {
    let h = jobs::harness(jobs::gated, false);
    let job = job_running(&h);
    let out = console(&h, "quit force\nforce\n");
    assert!(
        out.contains(&format!("quit force stops {job} (operator job {JOB}) now")),
        "{out}"
    );
    assert!(
        out.contains(&format!("{job}: sent its group one SIGTERM")),
        "{out}"
    );
    let intents = events(&h, "job-stop-intent");
    assert_eq!(intents.len(), 1, "{intents:?}");
    assert_eq!(intents[0]["by"], "console", "{intents:?}");
    let evidence = events(&h, "job-stop-evidence");
    assert_eq!(evidence[0]["sigkill_armed"], true, "{evidence:?}");
    assert_eq!(evidence[0]["sigkill_armed_now"], true, "{evidence:?}");
    let service = h.service.as_ref().unwrap();
    let left = service.until_quit(&mut Vec::new(), &AtomicI32::new(0));
    assert!(left.is_empty(), "{left:?}");
    let record = jobs::meta(&h, job);
    assert_eq!(record.state, State::Failed);
    assert_eq!(
        record.reason.as_deref(),
        Some(crate::heavy_queue::operator_job::STOPPED_BY_OPERATOR)
    );
    assert_eq!(events(&h, "job-stop-intent").len(), 1, "asked once");
}

#[test]
fn a_job_that_ends_during_a_drain_is_recorded_with_its_own_end_before_the_service_stops() {
    let h = jobs::harness(jobs::gated, false);
    let job = job_running(&h);
    let go = jobs::root(&h).join("go");
    let (early, ended, out) = stopped_after(&h, "quit\n", || fs::write(&go, "").unwrap());
    assert!(!early, "the stop did not wait for {job}: {out}");
    ended.unwrap();
    assert!(
        out.contains(&format!("draining: waits for {job} (operator job {JOB})")),
        "{out}"
    );
    let record = jobs::meta(&h, job);
    assert_eq!((record.state, record.code), (State::Failed, Some(3)));
    assert_eq!(events(&h, "operator-job-ended").len(), 1);
}

#[test]
fn the_stop_waits_for_an_end_line_still_being_sent() {
    let (h, a) = one_running();
    let written = Arc::new(Mutex::new(Vec::new()));
    let shared = Arc::clone(&h.service.as_ref().unwrap().shared);
    let op = Op::Wait {
        credential: h.creds["ada"].clone(),
        id: a,
        timeout_secs: None,
    };
    let writer = SlowWriter(Arc::clone(&written));
    let waiter = thread::spawn(move || {
        let mut conn = Conn {
            out: Box::new(writer),
            peer_uid: effective_uid(),
            peer_pid: None,
        };
        handle(&shared, &mut conn, op)
    });
    jobs::until("the waiter", || h.list().waiters == 1);
    let (_, ended, _) = stopped_after(&h, "quit\n", || h.runner.finish(a));
    ended.unwrap();
    let sent = String::from_utf8(written.lock().unwrap().clone()).unwrap();
    assert!(
        sent.contains(r#""reply":"end""#),
        "the end line was not out: {sent:?}"
    );
    waiter.join().unwrap().unwrap();
}
