//! Explicit root binding must cover the open and every later connection turn.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use hylla_sqlite::admission::{AdmissionError, RootAdmission};
use hylla_sqlite::{Conn, Fault};
use rusqlite::Connection;

const WAIT: Duration = Duration::ZERO;
const RETRY: Duration = Duration::from_millis(1);
const PATIENCE: Duration = Duration::from_secs(10);

#[tokio::test]
async fn explicit_root_blocks_an_off_root_database_open_before_sqlite_runs() {
    let root = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
    let path = elsewhere.path().join("corpus.db");
    let target = path.clone();
    let entered = Arc::new(AtomicBool::new(false));
    let observed = Arc::clone(&entered);
    let result = Conn::open_admitted(admission.clone(), WAIT, RETRY, None, move || {
        observed.store(true, Ordering::SeqCst);
        Connection::open(target)
    })
    .await;
    assert!(matches!(
        result,
        Err(Fault::Admission(AdmissionError::Busy))
    ));
    assert!(!entered.load(Ordering::SeqCst));
    assert!(
        !path.exists(),
        "a refused open must not create the corpus file"
    );
    drop(copy);
    let store = Conn::open_admitted(admission, WAIT, RETRY, None, move || Connection::open(path))
        .await
        .unwrap();
    store
        .with_conn(|db| {
            db.execute_batch("CREATE TABLE control (id TEXT)")
                .map_err(Fault::from)
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn idle_handles_do_not_pin_admission_but_new_turns_report_typed_busy() {
    let root = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let path = root.path().join("settings.db");
    let store = Conn::open_admitted(admission.clone(), WAIT, RETRY, None, move || {
        Connection::open(path)
    })
    .await
    .unwrap();
    let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
    let result = store
        .with_conn(|db| {
            db.execute_batch("CREATE TABLE forbidden (id TEXT)")
                .map_err(Fault::from)
        })
        .await;
    assert!(matches!(
        result,
        Err(Fault::Admission(AdmissionError::Busy))
    ));
    drop(copy);
    let count = store
        .with_conn(|db| {
            db.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name = 'forbidden'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(Fault::from)
        })
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn accepted_logical_operation_reuses_its_token_after_admission_closes() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let accepted = admission.operation(WAIT, RETRY).await.unwrap();
    let path = root.path().join("work.db");
    let store = Conn::open_admitted(admission.clone(), WAIT, RETRY, Some(&accepted), move || {
        Connection::open(path)
    })
    .await
    .unwrap();
    // A copier closes this turnstile before it waits for accepted work to drain.
    let turn = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(root.path().join(".hylla-admission-turn.lock"))
        .unwrap();
    turn.try_lock().unwrap();
    assert!(matches!(
        admission.operation(WAIT, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    store
        .with_conn_admitted(&accepted, |db| {
            db.execute_batch("CREATE TABLE nested (id TEXT)")
                .map_err(Fault::from)
        })
        .await
        .unwrap();
    let wrong = RootAdmission::open(other.path())
        .unwrap()
        .operation(WAIT, RETRY)
        .await
        .unwrap();
    let result = store
        .with_conn_admitted(&wrong, |db| {
            db.execute_batch("DROP TABLE nested").map_err(Fault::from)
        })
        .await;
    assert!(matches!(
        result,
        Err(Fault::Admission(AdmissionError::WrongRoot))
    ));
    drop(turn);
    assert!(matches!(
        admission.exclusive_copy(WAIT, RETRY).await,
        Err(AdmissionError::Busy)
    ));
    drop(accepted);
    let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
    drop(copy);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_connection_waiter_keeps_admission_until_real_sqlite_work_finishes() {
    let root = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let path = root.path().join("audit.db");
    let store = Conn::open_admitted(admission.clone(), WAIT, RETRY, None, move || {
        Connection::open(path)
    })
    .await
    .unwrap();
    let (inside_tx, inside_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let writer = store.clone();
    let waiter = tokio::spawn(async move {
        writer
            .with_conn(move |db| {
                db.execute_batch("CREATE TABLE completed (id TEXT)")?;
                inside_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                db.execute_batch("INSERT INTO completed VALUES ('kept')")?;
                Ok::<_, Fault>(())
            })
            .await
    });
    inside_rx.await.unwrap();
    waiter.abort();
    assert!(waiter.await.unwrap_err().is_cancelled());
    let blocked = admission.exclusive_copy(WAIT, RETRY).await;
    release_tx.send(()).unwrap();
    let count = store
        .with_conn(|db| {
            db.query_row(
                "SELECT count(*) FROM completed WHERE id = 'kept'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(Fault::from)
        })
        .await
        .unwrap();
    assert!(matches!(blocked, Err(AdmissionError::Busy)));
    assert_eq!(count, 1);
    let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
    drop(copy);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_opener_keeps_admission_until_the_opener_finishes() {
    let root = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let path = root.path().join("opening.db");
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (completed_tx, completed_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let opening_root = admission.clone();
    let opening = tokio::spawn(async move {
        Conn::open_admitted(opening_root, WAIT, RETRY, None, move || {
            let db = Connection::open(path)?;
            let _sent = entered_tx.send(());
            release_rx.recv_timeout(PATIENCE).expect("release opener");
            db.execute_batch("CREATE TABLE completed (id TEXT)")?;
            let _sent = completed_tx.send(());
            Ok(db)
        })
        .await
    });
    let entered = tokio::time::timeout(PATIENCE, entered_rx).await;
    opening.abort();
    let cancelled = tokio::time::timeout(PATIENCE, opening).await;
    let blocked = admission.exclusive_copy(WAIT, RETRY).await;
    let released = release_tx.send(());
    let completed = tokio::time::timeout(PATIENCE, completed_rx).await;
    // A successful drain joins the detached blocking owner's admission lifetime.
    let drained = admission.exclusive_copy(PATIENCE, RETRY).await;
    assert!(matches!(entered, Ok(Ok(()))));
    assert!(matches!(cancelled, Ok(Err(error)) if error.is_cancelled()));
    assert!(matches!(completed, Ok(Ok(()))));
    assert!(released.is_ok());
    assert!(matches!(blocked, Err(AdmissionError::Busy)));
    let copy = drained.unwrap();
    let db = Connection::open(root.path().join("opening.db")).unwrap();
    let count: i64 = db
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name = 'completed'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 1);
    drop(copy);
}

#[tokio::test]
async fn wrong_root_opener_token_refuses_before_the_opener_runs() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let wrong = RootAdmission::open(other.path())
        .unwrap()
        .operation(WAIT, RETRY)
        .await
        .unwrap();
    let entered = Arc::new(AtomicBool::new(false));
    let observed = Arc::clone(&entered);
    let path = root.path().join("wrong.db");
    let target = path.clone();
    let refused = Conn::open_admitted(admission.clone(), WAIT, RETRY, Some(&wrong), move || {
        observed.store(true, Ordering::SeqCst);
        Connection::open(target)
    })
    .await;
    assert!(matches!(
        refused,
        Err(Fault::Admission(AdmissionError::WrongRoot))
    ));
    assert!(!entered.load(Ordering::SeqCst));
    assert!(!path.exists());
    let accepted = admission.operation(WAIT, RETRY).await.unwrap();
    let store = Conn::open_admitted(admission.clone(), WAIT, RETRY, Some(&accepted), move || {
        Connection::open(path)
    })
    .await
    .unwrap();
    store
        .with_conn_admitted(&accepted, |db| {
            db.execute_batch("CREATE TABLE accepted (id TEXT)")
                .map_err(Fault::from)
        })
        .await
        .unwrap();
    drop(accepted);
    drop(admission.exclusive_copy(WAIT, RETRY).await.unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelling_a_queued_turn_drops_its_permit_without_running_it() {
    use std::future::Future;
    use std::task::Poll;

    let root = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let path = root.path().join("queued.db");
    let store = Conn::open_admitted(admission.clone(), WAIT, RETRY, None, move || {
        Connection::open(path)
    })
    .await
    .unwrap();
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let first_store = store.clone();
    let first = tokio::spawn(async move {
        first_store
            .with_conn(move |db| {
                db.execute_batch("CREATE TABLE prior (id TEXT)")?;
                let _sent = entered_tx.send(());
                release_rx
                    .recv_timeout(PATIENCE)
                    .expect("release prior turn");
                db.execute_batch("INSERT INTO prior VALUES ('finished')")?;
                Ok::<_, Fault>(())
            })
            .await
    });
    let entered = tokio::time::timeout(PATIENCE, entered_rx).await;
    let ran = Arc::new(AtomicBool::new(false));
    let observed = Arc::clone(&ran);
    let mut queued = Box::pin(store.with_conn(move |db| {
        observed.store(true, Ordering::SeqCst);
        db.execute_batch("CREATE TABLE forbidden (id TEXT)")
            .map_err(Fault::from)
    }));
    // With zero-wait admission, the first Pending is the occupied connection gate.
    let pending =
        std::future::poll_fn(|cx| Poll::Ready(queued.as_mut().poll(cx).is_pending())).await;
    drop(queued);
    let blocked = admission.exclusive_copy(WAIT, RETRY).await;
    let released = release_tx.send(());
    let finished = tokio::time::timeout(PATIENCE, first).await;
    let drained = admission.exclusive_copy(PATIENCE, RETRY).await;
    assert!(matches!(entered, Ok(Ok(()))));
    assert!(pending);
    assert!(released.is_ok());
    assert!(matches!(finished, Ok(Ok(Ok(())))));
    assert!(matches!(blocked, Err(AdmissionError::Busy)));
    assert!(!ran.load(Ordering::SeqCst));
    drop(drained.unwrap());
    let state = store
        .with_conn(|db| {
            let completed: i64 =
                db.query_row("SELECT count(*) FROM prior", [], |row| row.get(0))?;
            let forbidden: i64 = db.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name = 'forbidden'",
                [],
                |row| row.get(0),
            )?;
            Ok::<_, Fault>((completed, forbidden))
        })
        .await
        .unwrap();
    assert_eq!(state, (1, 0));
}

struct RollbackBarrier {
    entered: std::sync::mpsc::Sender<()>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    completed: AtomicBool,
}

unsafe extern "C" fn pause_rollback(context: *mut std::ffi::c_void) {
    // The test owns this stable allocation until the hook is removed and the turn joined.
    let barrier = unsafe { &*context.cast::<RollbackBarrier>() };
    let _sent = barrier.entered.send(());
    if let Ok(release) = barrier.release.lock() {
        let _released = release.recv_timeout(PATIENCE);
    }
    barrier.completed.store(true, Ordering::SeqCst);
}

async fn admission_covers_rollback(panics: bool) {
    let root = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    // Keep the callback valid even if a failed bounded join leaves its owner running.
    let barrier = Box::leak(Box::new(RollbackBarrier {
        entered: entered_tx,
        release: std::sync::Mutex::new(release_rx),
        completed: AtomicBool::new(false),
    }));
    let path = root.path().join("rollback.db");
    let store = Conn::open_admitted(admission.clone(), WAIT, RETRY, None, move || {
        Connection::open(path)
    })
    .await
    .unwrap();
    // Keep the callback context alive across the seam's own post-operation rollback.
    let context = (&*barrier as *const RollbackBarrier) as usize;
    store
        .with_conn(move |db| {
            db.execute_batch("CREATE TABLE records (id TEXT)")?;
            // The connection is exclusively held; the callback cannot outlive its allocation.
            unsafe {
                rusqlite::ffi::sqlite3_rollback_hook(
                    db.handle(),
                    Some(pause_rollback),
                    context as *mut std::ffi::c_void,
                );
            }
            Ok::<_, Fault>(())
        })
        .await
        .unwrap();
    let writer = store.clone();
    let operation = tokio::spawn(async move {
        writer
            .with_conn(move |db| {
                db.execute_batch("BEGIN; INSERT INTO records VALUES ('uncommitted')")?;
                assert!(!panics, "intentional operation panic");
                Ok::<_, Fault>(())
            })
            .await
    });
    let entered = tokio::task::spawn_blocking(move || entered_rx.recv_timeout(PATIENCE)).await;
    let blocked = admission.exclusive_copy(WAIT, RETRY).await;
    let released = release_tx.send(());
    let finished = tokio::time::timeout(PATIENCE, operation).await;
    let drained = admission.exclusive_copy(PATIENCE, RETRY).await;
    // Release the copy guard before the control operation enters admission.
    let drain_ok = drained.is_ok();
    drop(drained);
    let state = store
        .with_conn(|db| {
            // The hook context must be removed before its allocation is freed.
            unsafe {
                rusqlite::ffi::sqlite3_rollback_hook(db.handle(), None, std::ptr::null_mut());
            }
            let count: i64 = db.query_row("SELECT count(*) FROM records", [], |row| row.get(0))?;
            Ok::<_, Fault>((db.is_autocommit(), count))
        })
        .await;
    assert!(matches!(entered, Ok(Ok(()))));
    assert!(released.is_ok());
    assert!(matches!(blocked, Err(AdmissionError::Busy)));
    assert!(drain_ok);
    assert!(barrier.completed.load(Ordering::SeqCst));
    if panics {
        assert!(matches!(finished, Ok(Err(error)) if error.is_panic()));
    } else {
        assert!(matches!(finished, Ok(Ok(Err(Fault::TransactionLeftOpen)))));
    }
    assert_eq!(state.unwrap(), (true, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn panic_keeps_admission_until_rollback_finishes() {
    admission_covers_rollback(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stray_transaction_keeps_admission_until_rollback_finishes() {
    admission_covers_rollback(false).await;
}

#[tokio::test]
async fn admitted_call_on_an_unbound_handle_reports_wrong_root() {
    let root = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let accepted = admission.operation(WAIT, RETRY).await.unwrap();
    let store = Conn::open(Connection::open_in_memory).await.unwrap();
    let entered = Arc::new(AtomicBool::new(false));
    let observed = Arc::clone(&entered);
    let refused = store
        .with_conn_admitted(&accepted, move |db| {
            observed.store(true, Ordering::SeqCst);
            db.execute_batch("CREATE TABLE forbidden (id TEXT)")
                .map_err(Fault::from)
        })
        .await;
    assert!(matches!(
        refused,
        Err(Fault::Admission(AdmissionError::WrongRoot))
    ));
    assert!(!entered.load(Ordering::SeqCst));
    let count = store
        .with_conn(|db| {
            db.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name = 'forbidden'",
                [],
                |row| row.get::<_, i64>(0),
            )
            .map_err(Fault::from)
        })
        .await
        .unwrap();
    assert_eq!(count, 0);
}
