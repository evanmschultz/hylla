//! A private service's stop and the scheduler's start decision, taken under one lock, over the
//! admission tests' harness: once a stop has begun no new start begins, a stop waits for a start
//! decision under way and names the start it decided, and a start in flight when the stop's bound
//! runs out leaves the stop unresolved, naming that run, every later stop too, as does a stop that
//! cannot take the lock within its bound while a take holds it, naming the run whose take it is;
//! dropping a service whose stop is unconfirmed does not wait on that lock either, and the demo's
//! stop-then-read gives an unconfirmed stop back without reading the store while that take holds.
//! Each has its control: the same setup with no stop starts the run, a stop with nothing in flight
//! ends clean, a stop whose lock frees within its bound ends clean, and the demo's confirmed stop
//! reads the ended run's record.

use std::sync::mpsc;

use super::admission_tests::Harness;
use super::*;
use crate::heavy_queue::demo::stop_then_read;
use crate::heavy_queue::protocol::Client;

const PATIENCE: Duration = Duration::from_secs(10);

/// One submit over a fresh private connection; the connection is closed and its thread joined.
fn submit(service: &PrivateService, h: &Harness, holder: &str, key: &str) -> RunId {
    let (served, ours) = UnixStream::pair().unwrap();
    let conn = service.serve_stream(served).unwrap();
    let mut client = Client::over(ours).unwrap();
    client.set_read_timeout(Some(PATIENCE)).unwrap();
    let reply = client.call(&h.submit_op(holder, key)).unwrap();
    drop(client);
    conn.join().unwrap();
    match reply {
        Reply::Submitted { id, .. } => id,
        other => panic!("not submitted: {other:?}"),
    }
}

/// A runner whose start tells the test it began, then waits until the test lets it go, and then
/// hands the start to `then` when one is given. Only an explicit release goes on: a dropped sender
/// ends the wait without the start, so a failing test unwinds and no start goes on by a timeout.
struct HeldStart {
    began: Mutex<mpsc::Sender<RunId>>,
    go: Mutex<mpsc::Receiver<()>>,
    then: Option<Arc<dyn Runner>>,
}

impl Runner for HeldStart {
    fn start(&self, run: StartRun, done: Completion) -> std::result::Result<(), StartError> {
        let _ = self.began.lock().unwrap().send(run.id);
        if self.go.lock().unwrap().recv().is_err() {
            // Let go by the test's cleanup, not released: the start never goes on.
            drop(done);
            return Err(StartError::SpawnNotAttempted(
                "the test let the start go without releasing it".into(),
            ));
        }
        match &self.then {
            Some(then) => then.start(run, done),
            None => {
                // Stopping, so the run is left to the next start's recovery.
                drop(done);
                Ok(())
            }
        }
    }
}

/// The gates a test holds its fakes on, and the stopper it spawned. Dropped, it lets every gate
/// go and joins the stopper, so a failing assert ends the test instead of hanging the service's
/// stop behind a fake still held.
struct LetGo {
    take: Option<mpsc::Sender<()>>,
    start: Option<mpsc::Sender<()>>,
    stopper: Option<JoinHandle<()>>,
}

impl Drop for LetGo {
    fn drop(&mut self) {
        // A dropped sender ends the fake's wait at once.
        drop(self.take.take());
        drop(self.start.take());
        if let Some(stopper) = self.stopper.take() {
            let _ = stopper.join();
        }
    }
}

/// Slots that hold every head while `busy`, then take a slot only once the test lets the take go:
/// the take runs under the service's lock, so the test can hold the start decision there. Only an
/// explicit release takes the slot: a dropped sender ends the wait with no slot taken.
struct HeldTake {
    busy: AtomicBool,
    began: Mutex<mpsc::Sender<()>>,
    go: Mutex<mpsc::Receiver<()>>,
}

impl Slots for HeldTake {
    fn hold(&self) -> Option<Hold> {
        self.busy
            .load(Ordering::SeqCst)
            .then(|| Hold::new("all 2 slots busy"))
    }

    fn take(&self, holder: &str) -> std::result::Result<Option<(PathBuf, String)>, TakeError> {
        let _ = self.began.lock().unwrap().send(());
        if self.go.lock().unwrap().recv().is_err() {
            // Let go by the test's cleanup, not released: no slot is taken.
            return Ok(None);
        }
        Ok(Some((
            PathBuf::from("/fake-slot-0"),
            format!("{holder} pid=1"),
        )))
    }

    fn release(&self, _slot: &Path, _line: &str) -> std::result::Result<(), String> {
        Ok(())
    }

    fn holds(&self, _slot: &Path, _line: &str) -> std::result::Result<bool, String> {
        Ok(true)
    }
}

/// Waits, within a bound, until the runner has seen exactly the starts `want`.
fn wait_for_starts(h: &Harness, want: &[RunId]) {
    let deadline = Instant::now() + PATIENCE;
    while h.runner.starts() != want {
        assert!(
            Instant::now() < deadline,
            "the starts {:?} never became {want:?}",
            h.runner.starts()
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn without_a_stop_the_same_held_read_goes_on_to_its_start() {
    let h = Harness::unstarted(&["ada"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let mut service = start_private(h.parts()).unwrap();
    let a = submit(&service, &h, "ada", "k1");
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);

    release.release();
    wait_for_starts(&h, &[a]);
    service.stop(PATIENCE).unwrap();
    assert_eq!(h.slots.state.lock().unwrap().takes.len(), 1);
    assert_eq!(h.audit_events("admitted", a), 1);
}

#[test]
fn a_stop_waits_for_a_start_decision_under_way_and_names_the_start_it_decided() {
    let h = Harness::unstarted(&["ada"]);
    let (take_began_tx, take_began) = mpsc::channel();
    let (take_go, take_go_rx) = mpsc::channel();
    let slots = Arc::new(HeldTake {
        busy: AtomicBool::new(true),
        began: Mutex::new(take_began_tx),
        go: Mutex::new(take_go_rx),
    });
    // The start holds until the stopper has reported, so the start mark is still set when the
    // stopper takes the lock; the harness runner then records the start.
    let (start_began_tx, start_began) = mpsc::channel();
    let (start_go, start_go_rx) = mpsc::channel();
    let mut parts = h.parts();
    parts.slots = Arc::clone(&slots) as Arc<dyn Slots>;
    parts.runner = Arc::new(HeldStart {
        began: Mutex::new(start_began_tx),
        go: Mutex::new(start_go_rx),
        then: Some(Arc::clone(&h.runner) as Arc<dyn Runner>),
    });
    let mut service = start_private(parts).unwrap();
    // Declared after the service, so it drops first and a failing assert still lets the
    // scheduler and the stopper finish before the service stops.
    let mut fakes = LetGo {
        take: Some(take_go),
        start: Some(start_go),
        stopper: None,
    };
    // Submitted while the head is held, so no connection waits on the lock the take keeps.
    let a = submit(&service, &h, "ada", "k1");
    slots.busy.store(false, Ordering::SeqCst);
    take_began.recv_timeout(PATIENCE).unwrap();

    let shared = Arc::clone(&service.shared);
    let (stopped_tx, stopped) = mpsc::channel();
    fakes.stopper = Some(thread::spawn(move || {
        let _ = stopped_tx.send(signal_stop(&shared));
    }));
    assert!(
        stopped.recv_timeout(Duration::from_millis(200)).is_err(),
        "the stop returned while the take held the service's lock"
    );
    fakes.take.take().unwrap().send(()).unwrap();
    assert_eq!(start_began.recv_timeout(PATIENCE).unwrap(), a);
    assert_eq!(
        stopped.recv_timeout(PATIENCE).unwrap(),
        Some(a),
        "the stop names the start decided before it"
    );
    fakes.start.take().unwrap().send(()).unwrap();
    fakes.stopper.take().unwrap().join().unwrap();
    service.stop(PATIENCE).unwrap();
    assert_eq!(
        h.runner.starts(),
        vec![a],
        "the start decided before the stop goes on"
    );
}

#[test]
fn a_stop_with_no_start_in_flight_ends_clean_and_names_no_run() {
    let h = Harness::unstarted(&["ada"]);
    let mut service = start_private(h.parts()).unwrap();
    let a = submit(&service, &h, "ada", "k1");
    wait_for_starts(&h, &[a]);
    service.stop(PATIENCE).unwrap();
    service.stop(PATIENCE).unwrap();
}

#[test]
fn once_a_stop_has_begun_no_new_start_begins() {
    let h = Harness::unstarted(&["ada"]);
    h.slots.state.lock().unwrap().held = [Some("other".into()), Some("other".into())];
    let mut service = start_private(h.parts()).unwrap();
    let a = submit(&service, &h, "ada", "k1");
    // The head's dispatch read runs with the lock let go; the slots are free by then.
    let release = h.gate.arm();
    h.slots.state.lock().unwrap().held = [None, None];
    assert_eq!(h.gate.wait_blocked(1), vec!["ada".to_string()]);

    assert_eq!(
        signal_stop(&service.shared),
        None,
        "no start was decided before the stop"
    );
    release.release();
    service.stop(PATIENCE).unwrap();

    assert!(h.runner.starts().is_empty(), "{:?}", h.runner.starts());
    let slots = h.slots.state.lock().unwrap();
    assert!(slots.takes.is_empty(), "{:?}", slots.takes);
    drop(slots);
    assert_eq!(h.audit_events("admitted", a), 0);
}

#[test]
fn a_start_in_flight_when_the_stop_times_out_leaves_the_stop_unresolved_and_names_the_run() {
    let h = Harness::unstarted(&["ada"]);
    let (began_tx, began) = mpsc::channel();
    let (go, go_rx) = mpsc::channel();
    let mut parts = h.parts();
    parts.runner = Arc::new(HeldStart {
        began: Mutex::new(began_tx),
        go: Mutex::new(go_rx),
        then: None,
    });
    let mut service = start_private(parts).unwrap();
    // Declared after the service, so a failing assert lets the held start go before the service
    // stops.
    let mut fakes = LetGo {
        take: None,
        start: Some(go),
        stopper: None,
    };
    let a = submit(&service, &h, "ada", "k1");
    assert_eq!(began.recv_timeout(PATIENCE).unwrap(), a);

    let err = service.stop(Duration::from_millis(100)).unwrap_err();
    assert!(
        err.contains(&format!("the start of {a} was in flight")) && err.contains("unresolved"),
        "{err}"
    );
    assert_eq!(
        service.stop(PATIENCE).unwrap_err(),
        err,
        "a later stop confirms nothing more"
    );

    fakes.start.take().unwrap().send(()).unwrap();
    // The scheduler, let go unjoined, ends once the start returns; then only the service holds
    // its shared state, and the folder can go.
    let deadline = Instant::now() + PATIENCE;
    while Arc::strong_count(&service.shared) > 1 {
        assert!(Instant::now() < deadline, "the scheduler never ended");
        thread::sleep(Duration::from_millis(10));
    }
}

/// A private service whose take holds under the service's lock until the test lets it go, and
/// whose start hands the test the run, then holds too; nothing keeps the run's completion. The
/// gates are the first field, so they drop first and a failing assert lets the fakes go before
/// the service stops.
struct HeldTakeAndStart {
    fakes: LetGo,
    service: PrivateService,
    take_began: mpsc::Receiver<()>,
    start_began: mpsc::Receiver<RunId>,
    slots: Arc<HeldTake>,
}

fn held_take_and_start(h: &Harness) -> HeldTakeAndStart {
    let (take_began_tx, take_began) = mpsc::channel();
    let (take_go, take_go_rx) = mpsc::channel();
    let slots = Arc::new(HeldTake {
        busy: AtomicBool::new(true),
        began: Mutex::new(take_began_tx),
        go: Mutex::new(take_go_rx),
    });
    let (start_began_tx, start_began) = mpsc::channel();
    let (start_go, start_go_rx) = mpsc::channel();
    let mut parts = h.parts();
    parts.slots = Arc::clone(&slots) as Arc<dyn Slots>;
    parts.runner = Arc::new(HeldStart {
        began: Mutex::new(start_began_tx),
        go: Mutex::new(start_go_rx),
        then: None,
    });
    let service = start_private(parts).unwrap();
    let fakes = LetGo {
        take: Some(take_go),
        start: Some(start_go),
        stopper: None,
    };
    HeldTakeAndStart {
        fakes,
        service,
        take_began,
        start_began,
        slots,
    }
}

/// Waits, within a bound, until only the service holds its shared state: the scheduler and the
/// stop's lock thread have ended.
fn wait_for_threads_to_end(service: &PrivateService) {
    let deadline = Instant::now() + PATIENCE;
    while Arc::strong_count(&service.shared) > 1 {
        assert!(Instant::now() < deadline, "a service thread never ended");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_stop_whose_lock_a_held_take_keeps_returns_within_its_limit_unresolved() {
    let h = Harness::unstarted(&["ada", "bo"]);
    let mut held = held_take_and_start(&h);
    // Submitted while the head is held, so no connection waits on the lock the take keeps; b
    // queues behind a and must never start once the stop has begun.
    let a = submit(&held.service, &h, "ada", "k1");
    let b = submit(&held.service, &h, "bo", "k1");
    held.slots.busy.store(false, Ordering::SeqCst);
    held.take_began.recv_timeout(PATIENCE).unwrap();

    // On a thread the gates' cleanup joins, so a stop that waits on the lock fails the test
    // instead of hanging it.
    let limit = Duration::from_millis(100);
    let mut service = held.service;
    let (stopped_tx, stopped) = mpsc::channel();
    held.fakes.stopper = Some(thread::spawn(move || {
        let err = service.stop(limit);
        let _ = stopped_tx.send((err, service));
    }));
    let (err, service) = stopped
        .recv_timeout(limit + PATIENCE)
        .expect("the stop did not return within its limit");
    // Back in its field, so the gates still drop before it.
    held.service = service;
    held.fakes.stopper.take().unwrap().join().unwrap();
    let err = err.unwrap_err();
    assert!(
        err.contains("did not take the service's lock")
            && err.contains(&format!("the start of {a} was in flight")),
        "{err}"
    );
    assert_eq!(
        held.service.stop(PATIENCE).unwrap_err(),
        err,
        "a later stop confirms nothing more"
    );

    // The take decided before the stop goes on to its start, as the error named.
    held.fakes.take.take().unwrap().send(()).unwrap();
    assert_eq!(held.start_began.recv_timeout(PATIENCE).unwrap(), a);
    held.fakes.start.take().unwrap().send(()).unwrap();
    wait_for_threads_to_end(&held.service);
    // The scheduler has ended, so a take or a start of b would have been seen by now.
    assert!(
        held.take_began.try_recv().is_err(),
        "{b} was taken after the stop"
    );
    assert!(
        held.start_began.try_recv().is_err(),
        "{b} started after the stop"
    );
}

#[test]
fn dropping_a_service_whose_stop_is_unconfirmed_does_not_wait_on_a_held_lock() {
    let h = Harness::unstarted(&["ada"]);
    let mut held = held_take_and_start(&h);
    let a = submit(&held.service, &h, "ada", "k1");
    held.slots.busy.store(false, Ordering::SeqCst);
    held.take_began.recv_timeout(PATIENCE).unwrap();
    held.service.stop(Duration::from_millis(100)).unwrap_err();

    // Dropped on a thread the gates' cleanup joins, while the take still holds the lock.
    let service = held.service;
    let shared = Arc::clone(&service.shared);
    let (dropped_tx, dropped) = mpsc::channel();
    held.fakes.stopper = Some(thread::spawn(move || {
        drop(service);
        let _ = dropped_tx.send(());
    }));
    dropped
        .recv_timeout(PATIENCE)
        .expect("the drop waited on the lock the take holds");
    held.fakes.stopper.take().unwrap().join().unwrap();

    held.fakes.take.take().unwrap().send(()).unwrap();
    assert_eq!(held.start_began.recv_timeout(PATIENCE).unwrap(), a);
    held.fakes.start.take().unwrap().send(()).unwrap();
    // The scheduler and the stop's lock thread end once the fakes go; then only this test holds
    // the shared state.
    let deadline = Instant::now() + PATIENCE;
    while Arc::strong_count(&shared) > 1 {
        assert!(Instant::now() < deadline, "a service thread never ended");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_stop_whose_lock_frees_within_its_limit_ends_clean() {
    let h = Harness::unstarted(&["ada"]);
    let mut held = held_take_and_start(&h);
    let a = submit(&held.service, &h, "ada", "k1");
    held.slots.busy.store(false, Ordering::SeqCst);
    held.take_began.recv_timeout(PATIENCE).unwrap();

    let HeldTakeAndStart {
        fakes,
        service,
        start_began,
        ..
    } = &mut held;
    let (stopped_tx, stopped) = mpsc::channel();
    // A failing assert ends the scope only once the stop returns, within its own limit.
    thread::scope(|scope| {
        scope.spawn(move || {
            let _ = stopped_tx.send(service.stop(PATIENCE));
        });
        assert!(
            stopped.recv_timeout(Duration::from_millis(200)).is_err(),
            "the stop returned while the take held the service's lock"
        );
        fakes.take.take().unwrap().send(()).unwrap();
        assert_eq!(start_began.recv_timeout(PATIENCE).unwrap(), a);
        fakes.start.take().unwrap().send(()).unwrap();
        assert_eq!(stopped.recv_timeout(PATIENCE).unwrap(), Ok(()));
    });
    held.service.stop(PATIENCE).unwrap();
    wait_for_threads_to_end(&held.service);
}

/// What the demo's stop-then-read gave: whether the stop was confirmed, the remains it named, and
/// what its read found, `None` when the read was never called.
type DemoStopped = (
    bool,
    Vec<String>,
    Option<std::result::Result<Option<Meta>, String>>,
);

/// Calls the demo's stop-then-read on `held`'s service, its read reading `id`'s record, on a
/// thread the gates' cleanup joins, and waits for it within `limit` and [`PATIENCE`]. A read that
/// waits on the lock a take holds fails the test here instead of hanging it, and the cleanup lets
/// the take go so that thread ends.
fn demo_stop_then_read(
    mut held: HeldTakeAndStart,
    limit: Duration,
    id: RunId,
) -> (HeldTakeAndStart, DemoStopped) {
    let mut service = held.service;
    let (stopped_tx, stopped) = mpsc::channel();
    held.fakes.stopper = Some(thread::spawn(move || {
        let mut remains = Vec::new();
        let mut found = None;
        let confirmed = stop_then_read(
            &mut service,
            limit,
            &[id],
            false,
            &mut remains,
            |_| {},
            |service, _| found = Some(service.run_meta(id).map_err(|e| format!("{e:#}"))),
        );
        let _ = stopped_tx.send(((confirmed, remains, found), service));
    }));
    let (got, service) = stopped
        .recv_timeout(limit + PATIENCE)
        .expect("the demo's stop-then-read did not return within its limit");
    // Back in its field, so the gates still drop before it.
    held.service = service;
    held.fakes.stopper.take().unwrap().join().unwrap();
    (held, got)
}

#[test]
fn the_demo_after_an_unconfirmed_stop_reads_no_store_while_the_take_is_parked() {
    let h = Harness::unstarted(&["ada"]);
    let held = held_take_and_start(&h);
    let a = submit(&held.service, &h, "ada", "k1");
    held.slots.busy.store(false, Ordering::SeqCst);
    held.take_began.recv_timeout(PATIENCE).unwrap();

    let (mut held, (confirmed, remains, read)) =
        demo_stop_then_read(held, Duration::from_millis(100), a);
    assert!(
        held.start_began.try_recv().is_err(),
        "the take was not parked when the caller returned"
    );
    assert!(!confirmed, "{remains:?}");
    // The stop's own error and the unread line, and nothing that reports a store state.
    assert_eq!(remains.len(), 2, "{remains:?}");
    assert!(
        read.is_none(),
        "the store was read after an unconfirmed stop"
    );
    let unread = remains
        .iter()
        .find(|line| line.contains("the store was not read"))
        .unwrap_or_else(|| panic!("no line says the store was not read: {remains:?}"));
    assert!(unread.contains(&a.to_string()), "{unread}");
    assert!(
        remains
            .iter()
            .all(|line| !line.contains("free") && !line.contains("ended")),
        "{remains:?}"
    );

    held.fakes.take.take().unwrap().send(()).unwrap();
    assert_eq!(held.start_began.recv_timeout(PATIENCE).unwrap(), a);
    held.fakes.start.take().unwrap().send(()).unwrap();
    wait_for_threads_to_end(&held.service);
}

#[test]
fn the_demo_after_a_confirmed_stop_reads_the_ended_run() {
    let h = Harness::unstarted(&["ada"]);
    let mut held = held_take_and_start(&h);
    let a = submit(&held.service, &h, "ada", "k1");
    held.slots.busy.store(false, Ordering::SeqCst);
    held.take_began.recv_timeout(PATIENCE).unwrap();
    held.fakes.take.take().unwrap().send(()).unwrap();
    assert_eq!(held.start_began.recv_timeout(PATIENCE).unwrap(), a);
    held.fakes.start.take().unwrap().send(()).unwrap();
    // The start let its completion go unreported, so the scheduler ends the run once it returns.
    let deadline = Instant::now() + PATIENCE;
    let ended = loop {
        match held.service.run_meta(a).unwrap() {
            Some(meta) if meta.state.is_finished() => break meta.state,
            _ => {
                assert!(Instant::now() < deadline, "the run of {a} never ended");
                thread::sleep(Duration::from_millis(10));
            }
        }
    };

    let (held, (confirmed, remains, read)) = demo_stop_then_read(held, PATIENCE, a);
    assert!(confirmed, "{remains:?}");
    assert!(remains.is_empty(), "{remains:?}");
    let meta = read
        .expect("the store was not read after a confirmed stop")
        .unwrap()
        .unwrap_or_else(|| panic!("the store has no record of {a}"));
    assert_eq!(meta.id, a);
    assert_eq!(meta.state, ended);
    wait_for_threads_to_end(&held.service);
}
