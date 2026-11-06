use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::Connection;

use super::{Conn, Fault};

async fn memory() -> Conn {
    Conn::open(Connection::open_in_memory).await.unwrap()
}

fn interrupt_rollback(conn: &Connection) -> Result<(), Fault> {
    conn.execute_batch("BEGIN IMMEDIATE")?;
    let mut statement = conn.prepare("SELECT v FROM t")?;
    let mut rows = statement.query([])?;
    rows.next()?.expect("the committed row exists");
    // An unfinished interrupted statement makes SQLite refuse ROLLBACK.
    std::mem::forget(rows);
    std::mem::forget(statement);
    conn.get_interrupt_handle().interrupt();
    Ok(())
}

fn is_interrupted(fault: &Fault) -> bool {
    matches!(
        fault,
        Fault::Driver(rusqlite::Error::SqliteFailure(code, _))
            if code.code == rusqlite::ErrorCode::OperationInterrupted
    )
}

#[tokio::test]
async fn committed_success_keeps_value_and_clean_connection() {
    let store = memory().await;
    store.observe_operations(true);
    let outcome = store
        .with_conn_outcome(|conn| {
            conn.execute_batch(
                "CREATE TABLE t (v); BEGIN IMMEDIATE; INSERT INTO t VALUES (7); COMMIT",
            )?;
            Ok::<_, Fault>("committed")
        })
        .await
        .unwrap();
    assert_eq!(outcome.value, "committed");
    outcome.cleanup.unwrap();
    assert_eq!(store.observe_operations(false).len(), 1);
    let value = store
        .with_conn(|conn| {
            assert!(conn.is_autocommit());
            Ok::<i64, Fault>(conn.query_row("SELECT v FROM t", [], |row| row.get(0))?)
        })
        .await
        .unwrap();
    assert_eq!(value, 7);
}

#[tokio::test]
async fn operation_failure_takes_precedence_and_rolls_back() {
    let store = memory().await;
    let failure = store
        .with_conn_outcome(|conn| {
            conn.execute_batch("BEGIN IMMEDIATE; CREATE TABLE doomed (v)")?;
            Err::<(), _>(Fault::Driver(rusqlite::Error::InvalidQuery))
        })
        .await
        .unwrap_err();
    assert!(matches!(
        failure,
        Fault::Driver(rusqlite::Error::InvalidQuery)
    ));
    let tables = store
        .with_conn(|conn| {
            assert!(conn.is_autocommit());
            Ok::<i64, Fault>(conn.query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name = 'doomed'",
                [],
                |row| row.get(0),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(tables, 0);
}

#[tokio::test]
async fn open_transaction_keeps_value_and_reports_rollback() {
    let store = memory().await;
    let outcome = store
        .with_conn_outcome(|conn| {
            conn.execute_batch(
                "CREATE TABLE t (v); INSERT INTO t VALUES (7);
                 BEGIN IMMEDIATE; INSERT INTO t VALUES (9)",
            )?;
            Ok::<_, Fault>("first write committed")
        })
        .await
        .unwrap();
    assert_eq!(outcome.value, "first write committed");
    assert!(matches!(outcome.cleanup, Err(Fault::TransactionLeftOpen)));
    let sum = store
        .with_conn(|conn| {
            assert!(conn.is_autocommit());
            Ok::<i64, Fault>(conn.query_row("SELECT sum(v) FROM t", [], |row| row.get(0))?)
        })
        .await
        .unwrap();
    assert_eq!(sum, 7);
}

#[tokio::test]
async fn committed_value_survives_cleanup_driver_failure_and_next_operation_is_refused() {
    let store = memory().await;
    let outcome = store
        .with_conn_outcome(|conn| {
            conn.execute_batch(
                "CREATE TABLE t (v); BEGIN IMMEDIATE; INSERT INTO t VALUES (7); COMMIT",
            )?;
            interrupt_rollback(conn)?;
            Ok::<_, Fault>("committed")
        })
        .await
        .unwrap();
    assert_eq!(outcome.value, "committed");
    assert!(is_interrupted(&outcome.cleanup.unwrap_err()));

    let ran = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&ran);
    let refused = store
        .with_conn_outcome(move |_| {
            flag.store(true, Ordering::SeqCst);
            Ok::<_, Fault>(())
        })
        .await
        .unwrap_err();
    assert!(is_interrupted(&refused));
    assert!(!ran.load(Ordering::SeqCst));
}

#[tokio::test]
async fn operation_error_takes_precedence_over_cleanup_driver_failure() {
    let store = memory().await;
    let failure = store
        .with_conn_outcome(|conn| {
            conn.execute_batch("CREATE TABLE t (v); INSERT INTO t VALUES (7)")?;
            interrupt_rollback(conn)?;
            Err::<(), _>(Fault::Driver(rusqlite::Error::InvalidQuery))
        })
        .await
        .unwrap_err();
    assert!(matches!(
        failure,
        Fault::Driver(rusqlite::Error::InvalidQuery)
    ));
    let refused = store
        .with_conn_outcome(|_| -> Result<(), Fault> {
            panic!("entry cleanup must prevent execution")
        })
        .await
        .unwrap_err();
    assert!(is_interrupted(&refused));
}
