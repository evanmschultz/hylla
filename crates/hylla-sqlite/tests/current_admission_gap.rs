//! An existing connection turn must prevent a root copy until its write finishes.

use std::time::Duration;

use hylla_sqlite::admission::{AdmissionError, RootAdmission};
use hylla_sqlite::{Conn, Fault};
use rusqlite::Connection;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_connection_write_must_block_root_copy() {
    let root = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let path = root.path().join("settings.db");
    // A database's parent is not necessarily the data root it must protect.
    let store = Conn::open_admitted(
        admission.clone(),
        Duration::ZERO,
        Duration::ZERO,
        None,
        move || Connection::open(path),
    )
    .await
    .unwrap();
    let (inside_tx, inside_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let writer = store.clone();
    let write = tokio::spawn(async move {
        writer
            .with_conn(move |db| {
                db.execute_batch("CREATE TABLE evidence (id TEXT); BEGIN IMMEDIATE")?;
                inside_tx.send(()).unwrap();
                release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
                db.execute_batch("INSERT INTO evidence VALUES ('finished'); COMMIT")?;
                Ok::<_, Fault>(())
            })
            .await
    });
    inside_rx.await.unwrap();
    let copy_during_write = admission
        .exclusive_copy(Duration::ZERO, Duration::ZERO)
        .await;
    release_tx.send(()).unwrap();
    write.await.unwrap().unwrap();
    let rows = store
        .with_conn(|db| {
            let mut query = db.prepare("SELECT id FROM evidence")?;
            let rows = query.query_map([], |row| row.get::<_, String>(0))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(Fault::from)
        })
        .await
        .unwrap();
    assert_eq!(rows, vec!["finished"]);
    assert!(
        matches!(copy_during_write, Err(AdmissionError::Busy)),
        "root copy was admitted while the real connection's transaction was still running"
    );
    let idle_copy = admission
        .exclusive_copy(Duration::ZERO, Duration::ZERO)
        .await
        .unwrap();
    drop(idle_copy);
}
