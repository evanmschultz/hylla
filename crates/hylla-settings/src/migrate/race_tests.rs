//! Connections migrating one file at once run each step once and never stamp the file lower.
//!
//! The interleavings are made with a rival holding the write lock, not with sleeps: a contender
//! reads the version without the lock, then meets the held lock at its first step and says so
//! from its busy handler. What the rival does before it lets go is what the contender's read
//! did not see.

use std::cell::RefCell;
use std::path::Path;
use std::sync::mpsc;
use std::time::Duration;

use camino::Utf8PathBuf;
use rusqlite::{Connection, Transaction};

use super::{
    SCHEMA_VERSION, apply_step, begin_migration_tx, commit_migration_tx, migrate_on, stamp_sql,
};
use crate::{OpenLockBudget, SettingsDb, SettingsError};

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

thread_local! {
    /// Every version [`recorded_stamp`] has stamped on this thread, in order. Per thread, so each
    /// contender's record is its own, whatever runs beside it.
    static STAMPED: RefCell<Vec<i64>> = const { RefCell::new(Vec::new()) };
}

fn recorded_stamp(version: i64) -> String {
    STAMPED.with_borrow_mut(|stamped| stamped.push(version));
    stamp_sql(version)
}

/// Migrates `conn` and returns the result with every version this migration stamped.
fn migrate_recorded(conn: &Connection) -> (Result<(), SettingsError>, Vec<i64>) {
    STAMPED.with_borrow_mut(Vec::clear);
    let result = migrate_on(conn, recorded_stamp);
    (result, STAMPED.with_borrow_mut(std::mem::take))
}

/// Runs a recorded migration on `path` that meets `held` at its first step, then lets `rival`
/// finish the held transaction and commits it. Returns the migration's result and stamps.
fn contend(
    path: &Path,
    held: Transaction<'_>,
    rival: impl FnOnce(&Transaction<'_>),
) -> (Result<(), SettingsError>, Vec<i64>) {
    let (blocked, waiting) = mpsc::channel();
    std::thread::scope(|scope| {
        let run = scope.spawn(move || migrate_recorded(&contender(path, blocked)));
        waiting
            .recv_timeout(WAIT)
            .expect("the contender read the version and reached the held lock");
        rival(&held);
        commit_migration_tx(held).expect("rival commit");
        run.join().expect("no panic")
    })
}

/// Runs, inside `tx`, every step from `from` to `to`, then stamps `to`.
fn steps(tx: &Transaction<'_>, from: i64, to: i64) {
    for step in from..to {
        apply_step(tx, step).expect("rival step");
    }
    tx.execute_batch(&stamp_sql(to)).expect("rival stamp");
}

/// Runs the one step that leaves `from`, stamped `from + 1`, as one open would.
fn step(conn: &Connection, from: i64) {
    let tx = begin_migration_tx(conn).expect("begin");
    steps(&tx, from, from + 1);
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

/// The schema one migration alone makes of a fresh file.
fn schema_alone() -> Vec<(String, String, String, Option<String>)> {
    let dir = tempfile::tempdir().expect("tempdir");
    let alone = Connection::open(dir.path().join("settings.db")).expect("open alone");
    migrate_on(&alone, stamp_sql).expect("one migration alone");
    schema(&alone)
}

/// The version a stale contender reads. These steps and the rival's are frozen and
/// self-idempotent, so a contender that ran them again would still succeed: only its stamps
/// tell.
const STALE: i64 = 13;

/// The version the rival takes the file to while the contender waits.
const AHEAD: i64 = 16;

mod real_wait {
    use super::*;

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
                    let run = scope.spawn(move || migrate_recorded(&contender(path, blocked)));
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
        let mut stamped = Vec::new();
        for (n, (result, stamps)) in results.into_iter().enumerate() {
            assert!(result.is_ok(), "migration {n}: {result:?}");
            stamped.extend(stamps);
        }
        stamped.sort_unstable();
        assert_eq!(
            stamped,
            (1..=SCHEMA_VERSION).collect::<Vec<_>>(),
            "each step stamps once"
        );
        assert_eq!(version(&holder), SCHEMA_VERSION);
        assert_eq!(schema(&holder), schema_alone());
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
        let (result, stamped) = contend(&path, held, |rival| steps(rival, STALE, AHEAD));
        result.expect("the contender migrates");
        assert_eq!(
            stamped,
            (AHEAD + 1..=SCHEMA_VERSION).collect::<Vec<_>>(),
            "the contender stamped a version the file had already passed"
        );
        assert_eq!(version(&holder), SCHEMA_VERSION);
    }

    /// A contender that read a fresh file while a rival takes it to current runs nothing and stamps
    /// nothing. Catches a loop that runs or stamps a step on a file a rival already finished.
    #[test]
    fn a_contender_runs_nothing_once_a_rival_makes_the_file_current() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.db");
        let holder = Connection::open(&path).expect("open holder");
        let held = begin_migration_tx(&holder).expect("hold the write lock");
        let (result, stamped) = contend(&path, held, |rival| steps(rival, 0, SCHEMA_VERSION));
        result.expect("the contender finds the file current");
        assert_eq!(
            stamped,
            Vec::<i64>::new(),
            "the contender stamped a current file"
        );
        assert_eq!(version(&holder), SCHEMA_VERSION);
        assert_eq!(schema(&holder), schema_alone());
    }

    /// A contender whose rival leaves the file at a version this build does not know refuses it and
    /// writes nothing. Catches a loop that does not check the version it reads under the lock.
    #[test]
    fn a_contender_refuses_a_version_a_rival_left_above_this_build() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.db");
        let holder = Connection::open(&path).expect("open holder");
        let held = begin_migration_tx(&holder).expect("hold the write lock");
        let (result, stamped) = contend(&path, held, |rival| {
            steps(rival, 0, SCHEMA_VERSION);
            rival
                .execute_batch(&stamp_sql(SCHEMA_VERSION + 1))
                .expect("rival stamps a newer version");
        });
        assert!(
            matches!(
                result,
                Err(SettingsError::UnsupportedSchemaVersion { found, supported })
                    if found == SCHEMA_VERSION + 1 && supported == SCHEMA_VERSION
            ),
            "{result:?}"
        );
        assert_eq!(
            stamped,
            Vec::<i64>::new(),
            "the contender stamped a newer file"
        );
        assert_eq!(version(&holder), SCHEMA_VERSION + 1);
    }

    /// A file is visible to the host before its creator finishes migration. Keep
    /// the first step's write lock until the plain open spends its statement retries.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_first_open_waits_for_a_rival_migration_on_a_new_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let holder = Connection::open(path.as_std_path()).expect("create file");
        holder
            .execute_batch("BEGIN IMMEDIATE")
            .expect("reserve writer");
        let budget = declared_budget();
        let (created, existing, plain) = tokio::join!(
            SettingsDb::open_with_lock_budget(&path, budget),
            SettingsDb::open_existing_with_lock_budget(&path, budget),
            async {
                let result = SettingsDb::open(&path).await;
                drop(holder);
                result
            },
        );
        assert!(matches!(
            plain,
            Err(SettingsError::LockRetryExhausted {
                attempts: 8,
                primary_code: 5
            })
        ));
        let db = created.expect("open after release");
        let other = existing.expect("open existing after release");
        db.seed_default_terminal_sessions().await.expect("seed");
        assert!(other.terminal_sessions().await.expect("read").is_some());
    }
}

/// The open budget the shipped `storage.write` declaration names, as production resolves it.
fn declared_budget() -> OpenLockBudget {
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};

    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
    let declared = hylla_config::resolve_storage_write_contention(&cascade).expect("contention");
    OpenLockBudget::from_declared(&declared).expect("budget")
}

#[tokio::test]
async fn a_first_open_distinguishes_rival_progress_from_a_stalled_writer() {
    struct Rival {
        conn: std::sync::Mutex<Connection>,
        release_at: Option<i64>,
    }
    impl crate::retry::OpenClock for Rival {
        fn now(&self) -> Duration {
            Duration::ZERO
        }
        async fn sleep(&self, _: Duration) {
            if let Some(last) = self.release_at {
                let conn = self.conn.lock().unwrap();
                conn.execute_batch("ROLLBACK").unwrap();
                let from = version(&conn);
                step(&conn, from);
                if from + 1 < last {
                    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
                }
            }
        }
    }
    let budget = declared_budget();
    let cap = budget.max_attempts().get();
    for progressing in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(tmp.path().join("settings.db")).unwrap();
        let conn = Connection::open(path.as_std_path()).unwrap();
        conn.execute_batch("PRAGMA journal_mode=WAL; BEGIN IMMEDIATE")
            .unwrap();
        let rival = Rival {
            conn: std::sync::Mutex::new(conn),
            release_at: progressing.then_some(i64::from(cap)),
        };
        let opened = SettingsDb::open_with_lock_budget_on(&path, budget, &rival).await;
        if progressing {
            opened.expect("a rival that commits a step between attempts must not exhaust the open");
            assert_eq!(version(&rival.conn.lock().unwrap()), SCHEMA_VERSION);
        } else {
            assert!(
                matches!(opened, Err(SettingsError::OpenLockContended { attempts, primary_code: 5, .. }) if attempts == cap)
            );
        }
    }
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
