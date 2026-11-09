use std::future::Future;
use std::sync::{Arc, mpsc};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use rusqlite::Connection;
use tempfile::TempDir;

use super::{Conn, Fault, PairError};

const PATIENCE: Duration = Duration::from_secs(10);

async fn memory() -> Conn {
    Conn::open(Connection::open_in_memory).await.unwrap()
}

fn poll_pending<F: Future>(future: std::pin::Pin<&mut F>) {
    assert!(matches!(
        future.poll(&mut Context::from_waker(Waker::noop())),
        Poll::Pending
    ));
}

#[tokio::test]
async fn same_gate_is_rejected_before_waiting() {
    let conn = memory().await;
    let clone = conn.clone();
    let _held = conn.gate.lock().await;
    let err = conn
        .with_pair(&clone, |_, _| Ok::<_, Fault>(()))
        .await
        .unwrap_err();
    assert!(matches!(err, PairError::SameConnection));
}

#[tokio::test]
async fn gates_follow_caller_order_and_cancellation_releases_either_wait() {
    let first = memory().await;
    let second = memory().await;
    let ran = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let held_first = first.gate.lock().await;
    {
        let flag = Arc::clone(&ran);
        let mut waiting = Box::pin(first.with_pair(&second, move |_, _| {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok::<_, Fault>(())
        }));
        poll_pending(waiting.as_mut());
        assert!(
            second.gate.try_lock().is_ok(),
            "second acquired before first"
        );
    }
    drop(held_first);
    assert!(first.gate.try_lock().is_ok());

    let held_second = second.gate.lock().await;
    {
        let flag = Arc::clone(&ran);
        let mut waiting = Box::pin(first.with_pair(&second, move |_, _| {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok::<_, Fault>(())
        }));
        poll_pending(waiting.as_mut());
        assert!(
            first.gate.try_lock().is_err(),
            "first not acquired before second wait"
        );
    }
    assert!(
        first.gate.try_lock().is_ok(),
        "cancelled second wait retained first"
    );
    drop(held_second);
    assert!(!ran.load(std::sync::atomic::Ordering::SeqCst));
    first
        .with_pair(&second, |_, _| Ok::<_, Fault>(()))
        .await
        .unwrap();
}

#[tokio::test]
async fn admitted_pair_finishes_and_holds_both_gates_after_cancellation() {
    let first = memory().await;
    let second = memory().await;
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let mut caller = Box::pin(first.with_pair(&second, move |a, b| {
        entered_tx.send(()).unwrap();
        release_rx.recv_timeout(PATIENCE).unwrap();
        for conn in [a, b] {
            conn.execute_batch("CREATE TABLE completed (v); INSERT INTO completed VALUES (1)")?;
        }
        Ok::<_, Fault>(())
    }));
    poll_pending(caller.as_mut());
    tokio::time::timeout(PATIENCE, entered_rx)
        .await
        .unwrap()
        .unwrap();
    drop(caller);
    assert!(first.gate.try_lock().is_err());
    assert!(second.gate.try_lock().is_err());
    release_tx.send(()).unwrap();
    for conn in [&first, &second] {
        let value = tokio::time::timeout(
            PATIENCE,
            conn.with_conn(|conn| {
                Ok::<i64, Fault>(conn.query_row("SELECT v FROM completed", [], |row| row.get(0))?)
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(value, 1);
    }
}

#[tokio::test]
async fn failure_rolls_back_both_and_success_keeps_cleanup_separate() {
    let first = memory().await;
    let second = memory().await;
    for conn in [&first, &second] {
        conn.with_conn(|conn| {
            conn.execute_batch("CREATE TABLE t (v)")?;
            Ok::<_, Fault>(())
        })
        .await
        .unwrap();
    }
    let err = first
        .with_pair(&second, |a, b| {
            for conn in [a, b] {
                conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (1)")?;
            }
            Err::<(), _>(Fault::Driver(rusqlite::Error::InvalidQuery))
        })
        .await
        .unwrap_err();
    assert!(matches!(
        err,
        PairError::Operation(Fault::Driver(rusqlite::Error::InvalidQuery))
    ));
    for conn in [&first, &second] {
        let count = conn
            .with_conn(|conn| {
                assert!(conn.is_autocommit());
                Ok::<i64, Fault>(conn.query_row("SELECT count(*) FROM t", [], |row| row.get(0))?)
            })
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
    let outcome = first
        .with_pair(&second, |settings, work| {
            settings.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (2)")?;
            work.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (3); COMMIT")?;
            Ok::<_, Fault>("committed")
        })
        .await
        .unwrap();
    assert_eq!(outcome.value, "committed");
    assert!(matches!(
        outcome.cleanup[0],
        Err(Fault::TransactionLeftOpen)
    ));
    assert!(outcome.cleanup[1].is_ok());
    for (conn, expected) in [(&first, 0), (&second, 3)] {
        let sum = conn
            .with_conn(|conn| {
                Ok::<i64, Fault>(conn.query_row(
                    "SELECT coalesce(sum(v), 0) FROM t",
                    [],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        assert_eq!(sum, expected);
    }
}

#[tokio::test]
async fn committed_value_survives_a_real_cleanup_driver_failure() {
    let settings = memory().await;
    let work = memory().await;
    let outcome = settings
        .with_pair(&work, |settings, work| {
            settings
                .execute_batch("CREATE TABLE t (v); INSERT INTO t VALUES (1); BEGIN IMMEDIATE")?;
            let mut statement = settings.prepare("SELECT v FROM t")?;
            let mut rows = statement.query([])?;
            rows.next()?.unwrap();
            // An unfinished interrupted statement makes SQLite refuse ROLLBACK.
            std::mem::forget(rows);
            std::mem::forget(statement);
            settings.get_interrupt_handle().interrupt();
            work.execute_batch(
                "CREATE TABLE t (v); BEGIN IMMEDIATE; INSERT INTO t VALUES (9); COMMIT",
            )?;
            Ok::<_, Fault>("committed")
        })
        .await
        .unwrap();
    assert_eq!(outcome.value, "committed");
    assert!(
        matches!(&outcome.cleanup[0], Err(Fault::Driver(rusqlite::Error::SqliteFailure(code, _))) if code.code == rusqlite::ErrorCode::OperationInterrupted)
    );
    assert!(outcome.cleanup[1].is_ok());
    let value = work
        .with_conn(|conn| {
            Ok::<i64, Fault>(conn.query_row("SELECT v FROM t", [], |row| row.get(0))?)
        })
        .await
        .unwrap();
    assert_eq!(value, 9);
    let refused = settings
        .with_pair(&work, |_, _| -> Result<(), Fault> {
            panic!("entry cleanup must refuse this operation")
        })
        .await
        .unwrap_err();
    assert!(matches!(refused, PairError::Operation(Fault::Driver(_))));
}

// This executable is also the separate-process writer. The parent supplies
// only its throwaway fixture path; no installed CLI or external DB is used.
#[test]
fn process_writer() {
    let Some(path) = std::env::var_os("HYLLA_PAIR_TEST_DB") else {
        return;
    };
    let busy = std::env::var_os("HYLLA_PAIR_TEST_BUSY").is_some();
    let conn = Connection::open(path).unwrap();
    conn.busy_timeout(Duration::ZERO).unwrap();
    let result = conn.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (7); COMMIT");
    if busy {
        assert!(
            matches!(result, Err(rusqlite::Error::SqliteFailure(code, _)) if code.code == rusqlite::ErrorCode::DatabaseBusy)
        );
    } else {
        result.unwrap();
    }
}

fn wait_for_probe(
    child: &mut std::process::Child,
    deadline: std::time::Instant,
) -> std::io::Result<std::process::ExitStatus> {
    let failure = loop {
        match child.try_wait() {
            Ok(Some(status)) => return Ok(status),
            Ok(None) if std::time::Instant::now() >= deadline => {
                break std::io::Error::new(std::io::ErrorKind::TimedOut, "process probe timed out");
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(error) => break error,
        }
    };
    let terminated = child.kill();
    let reaped = child.wait();
    if terminated.is_err() || reaped.is_err() {
        return Err(std::io::Error::other(format!(
            "{failure}; terminate: {terminated:?}; reap: {reaped:?}"
        )));
    }
    Err(failure)
}

#[test]
fn process_watchdog_fixture() {
    if std::env::var_os("HYLLA_PAIR_TEST_WATCHDOG").is_some() {
        use std::io::Read;
        // The parent's open stdin holds this fixture without a timed sleep.
        let mut byte = [0];
        std::io::stdin().read_exact(&mut byte).unwrap();
    }
}

#[test]
fn process_watchdog_reaps_a_child_at_the_deadline() {
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "paired_tests::process_watchdog_fixture",
            "--nocapture",
        ])
        .env("HYLLA_PAIR_TEST_WATCHDOG", "1")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let failure = wait_for_probe(&mut child, std::time::Instant::now()).unwrap_err();
    assert_eq!(failure.kind(), std::io::ErrorKind::TimedOut);
    assert!(
        child.try_wait().unwrap().is_some(),
        "fixture was not reaped"
    );
    let output = child.wait_with_output().unwrap();
    assert!(
        !output.status.success(),
        "fixture completed without its input"
    );
}

fn process_probe(path: &std::path::Path, busy: bool) {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "paired_tests::process_writer", "--nocapture"])
        .env("HYLLA_PAIR_TEST_DB", path)
        .env_remove("HYLLA_PAIR_TEST_BUSY");
    if busy {
        command.env("HYLLA_PAIR_TEST_BUSY", "1");
    }
    // This single test emits only libtest's small report or one SQLite error,
    // so the pipes cannot fill while the watchdog waits for exit.
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let exited = wait_for_probe(&mut child, std::time::Instant::now() + PATIENCE);
    let output = child.wait_with_output().unwrap();
    assert!(exited.is_ok(), "{exited:?}: {output:?}");
    assert!(output.status.success(), "{output:?}");
    assert!(
        String::from_utf8(output.stdout)
            .unwrap()
            .contains("1 passed")
    );
}

#[tokio::test]
async fn settings_immediate_fences_handles_and_processes_through_work_commit() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("settings.db");
    let settings = {
        let path = path.clone();
        Conn::open(move || Connection::open(path)).await.unwrap()
    };
    settings
        .with_conn(|conn| {
            conn.execute_batch("CREATE TABLE t (v)")?;
            Ok::<_, Fault>(())
        })
        .await
        .unwrap();
    let work = memory().await;
    let probe_path = path.clone();
    let outcome = settings.with_pair(&work, move |settings, work| {
        let rival = Connection::open(&probe_path)?;
        rival.busy_timeout(Duration::ZERO)?;
        settings.execute_batch("BEGIN IMMEDIATE")?;
        work.execute_batch("CREATE TABLE t (v); BEGIN IMMEDIATE; INSERT INTO t VALUES (1)")?;
        for committed in [false, true] {
            if committed {
                work.execute_batch("COMMIT")?;
            }
            let refused = rival.execute_batch("BEGIN IMMEDIATE").unwrap_err();
            assert!(matches!(refused, rusqlite::Error::SqliteFailure(code, _) if code.code == rusqlite::ErrorCode::DatabaseBusy));
            process_probe(&probe_path, true);
        }
        settings.execute_batch("ROLLBACK")?;
        rival.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (5); COMMIT")?;
        process_probe(&probe_path, false);
        Ok::<_, Fault>(())
    }).await.unwrap();
    assert!(outcome.cleanup.iter().all(Result::is_ok));
    let sum = settings
        .with_conn(|conn| {
            Ok::<i64, Fault>(conn.query_row("SELECT sum(v) FROM t", [], |row| row.get(0))?)
        })
        .await
        .unwrap();
    assert_eq!(sum, 12);
    let committed = work
        .with_conn(|conn| {
            Ok::<i64, Fault>(conn.query_row("SELECT v FROM t", [], |row| row.get(0))?)
        })
        .await
        .unwrap();
    assert_eq!(committed, 1);
}
