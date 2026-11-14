//! Connections migrating one file at once run each step once and never stamp the file lower.
//!
//! The interleavings are made with a rival holding the write lock, not with sleeps: a contender
//! reads the version without the lock, then meets the held lock at its first step and says so
//! from its busy handler. What the rival does before it lets go is what the contender's read
//! did not see.

use std::path::Path;
use std::sync::{Mutex, mpsc};
use std::time::Duration;

use camino::Utf8PathBuf;
use rusqlite::Connection;

use super::{
    SCHEMA_VERSION, apply_step, begin_migration_tx, commit_migration_tx, migrate_on, stamp_sql,
};
use crate::{OpenLockBudget, SettingsDb};

/// How long a test waits for a contender to reach the held lock: a bound on a hung test only.
const WAIT: Duration = Duration::from_secs(30);

/// Busy-handler calls before a contender gives up on the lock: a bound on a hung test only.
const BUSY_CALLS: i32 = 30_000;

/// A connection on `path` that sends on `blocked` each time a rival's lock first refuses it,
/// then waits on that lock, trying again once a millisecond.
fn contender(path: &Path, blocked: mpsc::Sender<()>) -> Connection {
    let mut conn = Connection::open(path).expect("open contender");
    conn.busy_handler(Some(move |calls: i32| {
        if calls == 0 {
            let _ = blocked.send(());
        }
        std::thread::sleep(Duration::from_millis(1));
        calls < BUSY_CALLS
    }))
    .expect("busy handler");
    conn
}

/// Runs the one step that leaves `from`, stamped `from + 1`, as one open would.
fn step(conn: &Connection, from: i64) {
    let tx = begin_migration_tx(conn).expect("begin");
    apply_step(&tx, from).expect("step");
    tx.execute_batch(&stamp_sql(from + 1)).expect("stamp");
    commit_migration_tx(tx).expect("commit");
}

fn version(conn: &Connection) -> i64 {
    conn.pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("user_version")
}

fn schema(conn: &Connection) -> Vec<(String, String, String, Option<String>)> {
    let mut rows = conn
        .prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name")
        .expect("prepare");
    rows.query_map([], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })
    .expect("schema")
    .collect::<Result<_, _>>()
    .expect("schema rows")
}

/// Two migrations that both read a fresh file at version 0 before either takes the lock: each
/// step runs once, both succeed, and the file is what one migration alone makes.
#[test]
fn two_migrations_that_both_read_a_fresh_file_run_each_step_once() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("settings.db");
    let holder = Connection::open(&path).expect("open holder");
    let held = begin_migration_tx(&holder).expect("hold the write lock");
    let results = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..2)
            .map(|_| {
                let (blocked, waiting) = mpsc::channel();
                let path = path.as_path();
                let run = scope.spawn(move || migrate_on(&contender(path, blocked), stamp_sql));
                (run, waiting)
            })
            .collect();
        for (_, waiting) in &runs {
            waiting
                .recv_timeout(WAIT)
                .expect("a migration read version 0 and reached the held lock");
        }
        drop(held);
        runs.into_iter()
            .map(|(run, _)| run.join().expect("no panic"))
            .collect::<Vec<_>>()
    });
    for (n, result) in results.iter().enumerate() {
        assert!(result.is_ok(), "migration {n}: {result:?}");
    }
    assert_eq!(version(&holder), SCHEMA_VERSION);

    let alone_dir = tempfile::tempdir().expect("tempdir");
    let alone = Connection::open(alone_dir.path().join("settings.db")).expect("open alone");
    migrate_on(&alone, stamp_sql).expect("one migration alone");
    assert_eq!(schema(&holder), schema(&alone));
}

/// The version a stale contender reads. These steps and the rival's are frozen and
/// self-idempotent, so a contender that ran them again would still succeed: only its stamps
/// tell.
const STALE: i64 = 13;

/// The version the rival takes the file to while the contender waits.
const AHEAD: i64 = 16;

/// Every version [`recorded_stamp`] has stamped, in order. Only the stale-read test stamps here.
static STAMPED: Mutex<Vec<i64>> = Mutex::new(Vec::new());

fn recorded_stamp(version: i64) -> String {
    STAMPED.lock().expect("stamp record").push(version);
    stamp_sql(version)
}

/// A contender whose read says [`STALE`] while the file is already at [`AHEAD`] runs no step
/// below [`AHEAD`], so it never stamps the file lower, and leaves it current.
#[test]
fn a_contender_with_a_stale_read_runs_no_step_below_the_file() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("settings.db");
    let holder = Connection::open(&path).expect("open holder");
    for from in 0..STALE {
        step(&holder, from);
    }
    let held = begin_migration_tx(&holder).expect("hold the write lock");
    let (blocked, waiting) = mpsc::channel();
    let result = std::thread::scope(|scope| {
        let path = path.as_path();
        let run = scope.spawn(move || migrate_on(&contender(path, blocked), recorded_stamp));
        waiting
            .recv_timeout(WAIT)
            .expect("the contender read the stale version and reached the held lock");
        for from in STALE..AHEAD {
            apply_step(&held, from).expect("rival step");
        }
        held.execute_batch(&stamp_sql(AHEAD)).expect("rival stamp");
        commit_migration_tx(held).expect("rival commit");
        run.join().expect("no panic")
    });
    result.expect("the contender migrates");
    assert_eq!(
        *STAMPED.lock().expect("stamp record"),
        (AHEAD + 1..=SCHEMA_VERSION).collect::<Vec<_>>(),
        "the contender stamped a version the file had already passed"
    );
    assert_eq!(version(&holder), SCHEMA_VERSION);
}

/// The open budget the shipped `storage.write` declaration names, as production resolves it.
fn declared_budget() -> OpenLockBudget {
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};

    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    let declared = hylla_config::resolve_storage_write_contention(&cascade).expect("contention");
    OpenLockBudget::from_declared(&declared).expect("budget")
}

/// Two production opens started together on one fresh file both succeed and leave it current,
/// round after round, under the shipped budget.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_opens_at_once_on_a_fresh_file_both_succeed() {
    let budget = declared_budget();
    for round in 0..8 {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let (first, second) = tokio::join!(
            SettingsDb::open_with_lock_budget(&path, budget),
            SettingsDb::open_with_lock_budget(&path, budget),
        );
        if let Err(error) = &first {
            panic!("round {round}, first open: {error}");
        }
        if let Err(error) = &second {
            panic!("round {round}, second open: {error}");
        }
        let check = Connection::open(path.as_std_path()).expect("open check");
        assert_eq!(version(&check), SCHEMA_VERSION, "round {round}");
    }
}
