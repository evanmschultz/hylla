//! The core's start and tick registry, driven through the test host.
//!
//! Every time is a fixed value the test builds. Nothing here reads a clock, sleeps or starts a
//! process, so nothing runs between two calls and each test leaves nothing behind.

use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hylla_runtime::core_host::{CoreRegistry, HostCall, TestHost};

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

#[derive(Debug, thiserror::Error)]
#[error("the store is closed")]
struct StoreClosed;

type Seen = Arc<Mutex<Vec<SystemTime>>>;

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

fn read(seen: &Seen) -> Vec<SystemTime> {
    seen.lock().expect("no test thread panicked").clone()
}

/// Registers a start function under `piece` that records each time it is given and wants no wake.
fn record_start(registry: &mut CoreRegistry, piece: &'static str, seen: &Seen) {
    let seen = Arc::clone(seen);
    registry.on_start(piece, move |now| {
        let seen = Arc::clone(&seen);
        async move {
            seen.lock().expect("no test thread panicked").push(now);
            Ok::<_, StoreClosed>(None)
        }
    });
}

/// Registers a tick function under `piece` that records each time and wants `wake`.
fn record_tick(
    registry: &mut CoreRegistry,
    piece: &'static str,
    seen: &Seen,
    wake: Option<SystemTime>,
) {
    let seen = Arc::clone(seen);
    registry.on_tick(piece, move |now| {
        let seen = Arc::clone(&seen);
        async move {
            seen.lock().expect("no test thread panicked").push(now);
            Ok::<_, StoreClosed>(wake)
        }
    });
}

fn pieces_called(call: &HostCall) -> Vec<&'static str> {
    call.results
        .iter()
        .map(|result| match result {
            Ok(ran) => ran.piece,
            Err(failed) => failed.piece,
        })
        .collect()
}

#[tokio::test]
async fn a_registered_start_function_runs_once() {
    let starts = seen();
    let mut registry = CoreRegistry::new();
    record_start(&mut registry, "reminders", &starts);
    let mut host = TestHost::new(registry);

    let call = host.start(at(1_000)).await;
    host.tick(at(2_000)).await;
    host.tick(at(3_000)).await;

    assert_eq!(pieces_called(&call), vec!["reminders"]);
    assert_eq!(read(&starts), vec![at(1_000)]);
}

#[tokio::test]
async fn a_second_start_runs_nothing() {
    let starts = seen();
    let mut registry = CoreRegistry::new();
    record_start(&mut registry, "reminders", &starts);
    let mut host = TestHost::new(registry);

    host.start(at(1_000)).await;
    let second = host.start(at(2_000)).await;

    assert!(second.results.is_empty());
    assert_eq!(second.earliest_wake(), None);
    assert_eq!(read(&starts), vec![at(1_000)]);
}

#[tokio::test]
async fn a_tick_function_runs_at_each_tick_with_the_time_passed_in() {
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    record_tick(&mut registry, "reminders", &ticks, None);
    let mut host = TestHost::new(registry);

    let start = host.start(at(1_000)).await;
    host.tick(at(2_000)).await;
    host.tick(at(3_000)).await;
    host.tick(at(4_000)).await;

    assert!(start.results.is_empty());
    assert_eq!(read(&ticks), vec![at(2_000), at(3_000), at(4_000)]);
}

#[tokio::test]
async fn with_nothing_registered_nothing_runs() {
    let mut host = TestHost::new(CoreRegistry::new());

    let start = host.start(at(1_000)).await;
    let tick = host.tick(at(2_000)).await;

    assert!(start.results.is_empty());
    assert!(tick.results.is_empty());
    assert_eq!(start.earliest_wake(), None);
    assert_eq!(tick.earliest_wake(), None);
}

#[tokio::test]
async fn each_piece_is_called_with_the_same_time_in_registration_order() {
    let first = seen();
    let second = seen();
    let mut registry = CoreRegistry::new();
    // Registered against name order, so a registry that sorts by name fails here.
    record_tick(&mut registry, "runs", &first, None);
    record_tick(&mut registry, "reminders", &second, None);
    let mut host = TestHost::new(registry);

    let tick = host.tick(at(2_000)).await;

    assert_eq!(pieces_called(&tick), vec!["runs", "reminders"]);
    assert_eq!(read(&first), vec![at(2_000)]);
    assert_eq!(read(&second), vec![at(2_000)]);
}

#[tokio::test]
async fn a_tick_reports_the_earliest_wanted_time() {
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    // The earliest time is neither first nor last, so taking either end fails here.
    record_tick(&mut registry, "late", &ticks, Some(at(9_000)));
    record_tick(&mut registry, "early", &ticks, Some(at(5_000)));
    record_tick(&mut registry, "none", &ticks, None);
    let mut host = TestHost::new(registry);

    let tick = host.tick(at(2_000)).await;

    assert_eq!(pieces_called(&tick), vec!["late", "early", "none"]);
    assert_eq!(tick.earliest_wake(), Some(at(5_000)));
}

#[tokio::test]
async fn a_start_reports_the_earliest_wanted_time() {
    let mut registry = CoreRegistry::new();
    registry.on_start("reminders", |now| async move {
        Ok::<_, StoreClosed>(Some(now + Duration::from_secs(60)))
    });
    registry.on_start("runs", |_| async { Ok::<_, StoreClosed>(None) });
    let mut host = TestHost::new(registry);

    let start = host.start(at(1_000)).await;

    assert_eq!(pieces_called(&start), vec!["reminders", "runs"]);
    assert_eq!(start.earliest_wake(), Some(at(1_060)));
}

#[tokio::test]
async fn a_failing_piece_is_named_and_the_others_still_run() {
    let ticks = seen();
    let mut registry = CoreRegistry::new();
    // Registered against name order, so a registry that sorts by name fails here.
    registry.on_tick("write", |_| async { Err(StoreClosed) });
    record_tick(&mut registry, "runs", &ticks, Some(at(7_000)));
    let mut host = TestHost::new(registry);

    let tick = host.tick(at(2_000)).await;

    assert_eq!(pieces_called(&tick), vec!["write", "runs"]);
    let failed = tick.results[0].as_ref().expect_err("the write piece fails");
    assert_eq!(failed.piece, "write");
    assert_eq!(failed.to_string(), "write: the store is closed");
    assert_eq!(read(&ticks), vec![at(2_000)]);
    assert_eq!(tick.earliest_wake(), Some(at(7_000)));
}
