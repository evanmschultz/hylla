//! Many processes share one `work.db`: the desktop app, the phone's server and
//! every agent's board server. A long read by one of them must never stop
//! another from writing, or one slow board walk jams the board for everyone.
//! Real SQLite, the shipped lock policy, a rival connection as another process.

use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_test_support::lock::HeldRead;
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph};

/// Well under one statement's wait of the shipped lock policy, so a write
/// that queued behind the rival's read is caught.
const AT_ONCE: Duration = Duration::from_secs(2);

/// Past this the write is waiting out the read, whatever it says after.
const GIVE_UP: Duration = Duration::from_secs(15);

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade
}

async fn card(work: &WorkGraph, key: &str) {
    work.create_card(
        NewCard {
            key: key.to_owned(),
            author: Author::new("person").expect("author"),
            title: "bird".to_owned(),
            column: "backlog".to_owned(),
            body: "plover".to_owned(),
            to: Vec::new(),
        },
        &DeclaredColumns::new(["backlog"]).expect("columns"),
    )
    .await
    .expect("card");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_lands_at_once_while_another_process_holds_a_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
    card(&work, "before").await;

    let read = HeldRead::take(path.as_std_path());
    let asked = Instant::now();
    tokio::time::timeout(GIVE_UP, card(&work, "during"))
        .await
        .unwrap_or_else(|_| panic!("a card write waited past {GIVE_UP:?} behind a read"));
    let took = asked.elapsed();
    eprintln!("card write under a held read: {took:?}");
    assert!(took < AT_ONCE, "a card write took {took:?} behind a read");
    read.release();
}

/// The mode lives in the file, so every process that opens it later, an
/// older build included, reads and writes it the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn opening_work_db_leaves_it_in_write_ahead_log_mode() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    let work = WorkGraph::open_at(&path, &cascade()).await.expect("open");
    card(&work, "c").await;
    // A second handle, as the app, the phone server and each agent server open
    // their own, keeps the mode and writes through it.
    let other = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("second open");
    card(&other, "d").await;
    let plain = rusqlite::Connection::open(path.as_std_path()).expect("plain open");
    let mode: String = plain
        .query_row("PRAGMA journal_mode", (), |row| row.get(0))
        .expect("journal mode");
    assert_eq!(mode, "wal");
}
