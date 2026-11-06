//! Best-effort acquisition history, never evidence of the current SQLite owner.
//!
//! SQLite locks remain authoritative. A crash, an uninstrumented writer, or the
//! gap between commit and cleanup can leave history that no longer describes a lock.

use std::cell::RefCell;
use std::io::Write;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

fn sidecar(database: &Path) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push(".lockdiag.db");
    PathBuf::from(name)
}

fn refused() -> rusqlite::Error {
    rusqlite::Error::InvalidQuery
}

#[cfg(unix)]
fn private_metadata(path: &Path, owner: u32) -> rusqlite::Result<std::fs::Metadata> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::symlink_metadata(path).map_err(|_| refused())?;
    if !metadata.file_type().is_file()
        || metadata.nlink() != 1
        || metadata.uid() != owner
        || metadata.mode() & 0o7777 != 0o600
    {
        return Err(refused());
    }
    Ok(metadata)
}

#[cfg(unix)]
fn checked_open(database: &Path, create: bool) -> rusqlite::Result<Connection> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    // Only this process's user may own either file. A searchable parent is allowed.
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: geteuid has no arguments or memory preconditions.
    let owner = unsafe { geteuid() };
    let main = std::fs::symlink_metadata(database).map_err(|_| refused())?;
    if !main.file_type().is_file() || main.nlink() != 1 || main.uid() != owner {
        return Err(refused());
    }
    let path = sidecar(database);
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    // SQLite's NOFOLLOW rejects aliases in any path component, including macOS's
    // temporary-directory prefix. Resolve only the parent, never the sidecar target.
    let parent = std::fs::canonicalize(parent).map_err(|_| refused())?;
    let path = parent.join(path.file_name().ok_or_else(refused)?);
    let directory = std::fs::symlink_metadata(&parent).map_err(|_| refused())?;
    if !directory.file_type().is_dir() || directory.uid() != owner || directory.mode() & 0o022 != 0
    {
        return Err(refused());
    }
    if create {
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => drop(file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(refused()),
        }
    }
    let before = private_metadata(&path, owner)?;
    for suffix in ["-journal", "-wal", "-shm"] {
        let mut companion = path.as_os_str().to_owned();
        companion.push(suffix);
        let companion = PathBuf::from(companion);
        match std::fs::symlink_metadata(&companion) {
            Ok(_) => {
                private_metadata(&companion, owner)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(refused()),
        }
    }
    // SQLite still opens by pathname. NOFOLLOW rejects symlinks; identity checks
    // detect replacement but do not confine parent-directory renames or hardlink races.
    let flags = if create {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
    } else {
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
    };
    let conn =
        Connection::open_with_flags(&path, flags | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
    let after = private_metadata(&path, owner)?;
    if before.dev() != after.dev() || before.ino() != after.ino() {
        return Err(refused());
    }
    // Diagnostics must never spend the application's write-contention budget.
    conn.busy_timeout(std::time::Duration::ZERO)?;
    Ok(conn)
}

#[cfg(not(unix))]
fn checked_open(_database: &Path, _create: bool) -> rusqlite::Result<Connection> {
    // No private-creation/ownership proof is implemented on this platform.
    Err(refused())
}

fn open(database: &Path) -> rusqlite::Result<Connection> {
    checked_open(database, true)
}

fn safe_operation(operation: &str) -> bool {
    matches!(
        operation,
        "storage.apply" | "storage.apply_cas" | "storage.apply_concept_refine"
    ) || cfg!(test)
        && matches!(
            operation,
            "diagnostic-control"
                | "accepted-holder"
                | "initialize"
                | "failed-stderr"
                | "private-sidecar-control"
                | "unsafe-target-control"
                | "blocking-initialize"
                | "blocking-publication"
                | "cost-observation"
                | "initialize-history"
                | "sidecar-locked"
                | "cleanup-locked"
        )
}

fn database_identity(database: &Path) -> rusqlite::Result<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::symlink_metadata(database).map_err(|_| refused())?;
        Ok(format!("{}:{}", metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = database;
        Err(refused())
    }
}

static UNDELIVERED: AtomicU64 = AtomicU64::new(0);

/// Delivery loss, not a count of failed database writes.
pub fn undelivered_count() -> u64 {
    UNDELIVERED.load(Ordering::Relaxed)
}

/// Fixed labels prevent SQL, paths and driver messages from entering delivery state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Publication,
    TokenCleanup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Failure {
    pub stage: Stage,
    pub code: Option<rusqlite::ErrorCode>,
}

/// The bound limits diagnostic memory, not database work. Overflow is reported separately.
pub const PENDING_CAPACITY: usize = 32;

#[derive(Debug)]
pub struct Pending {
    pub failures: [Option<Failure>; PENDING_CAPACITY],
    pub overflow: u64,
}

impl Pending {
    const fn empty() -> Self {
        Self {
            failures: [None; PENDING_CAPACITY],
            overflow: 0,
        }
    }

    fn submit(&mut self, failure: Failure) {
        if let Some(slot) = self.failures.iter_mut().find(|slot| slot.is_none()) {
            *slot = Some(failure);
        } else {
            self.overflow = self.overflow.saturating_add(1);
        }
    }

    /// The host calls this only after releasing all database transactions and gates.
    /// A failed sink never changes the database result; loss remains queryable.
    pub fn write_to(&self, sink: &mut impl Write) {
        for failure in self.failures.iter().flatten() {
            let stage = match failure.stage {
                Stage::Publication => "publication",
                Stage::TokenCleanup => "token cleanup",
            };
            if writeln!(sink, "SQLite acquisition diagnostics failed at {stage}; code={:?}; database outcome unchanged", failure.code).is_err() {
                UNDELIVERED.fetch_add(1, Ordering::Relaxed);
            }
        }
        if self.overflow != 0
            && writeln!(
                sink,
                "SQLite acquisition diagnostics overflow={}; database outcome unchanged",
                self.overflow
            )
            .is_err()
        {
            UNDELIVERED.fetch_add(1, Ordering::Relaxed);
        }
    }
}

thread_local! {
    // Submission does no allocation, locking, I/O or callback into a host.
    static PENDING: RefCell<Pending> = const { RefCell::new(Pending::empty()) };
}

/// Takes this worker's state. Direct synchronous users must drain after their
/// database operation ends; Conn hosts do so after releasing their connection gates.
/// Conn discards and counts events whose source transaction could not end, so a
/// later operation cannot make those events eligible for delivery.
#[must_use]
pub fn drain() -> Pending {
    PENDING.with(|pending| pending.replace(Pending::empty()))
}

fn submit(stage: Stage, error: &rusqlite::Error) {
    PENDING.with(|pending| {
        pending.borrow_mut().submit(Failure {
            stage,
            code: error.sqlite_error_code(),
        })
    });
}

fn drain_after_operation(transactions_ended: bool) -> Pending {
    let pending = drain();
    if transactions_ended {
        pending
    } else {
        // Another operation cannot authorize delivery while this source remains open.
        let lost = pending.failures.iter().flatten().count() as u64;
        UNDELIVERED.fetch_add(lost.saturating_add(pending.overflow), Ordering::Relaxed);
        Pending::empty()
    }
}

pub(crate) fn deliver_after_operation(transactions_ended: bool) {
    let pending = drain_after_operation(transactions_ended);
    if pending.overflow != 0 || pending.failures[0].is_some() {
        pending.write_to(&mut std::io::stderr().lock());
    }
}

struct Publication {
    conn: Connection,
    token: String,
}

impl Publication {
    fn acquire(database: &Path, operation: &'static str) -> rusqlite::Result<Self> {
        if !safe_operation(operation) {
            return Err(refused());
        }
        let identity = database_identity(database)?;
        let conn = open(database)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS acquisition (
                id INTEGER PRIMARY KEY CHECK(id = 1), uuid TEXT NOT NULL,
                pid INTEGER NOT NULL, database_identity TEXT NOT NULL,
                operation TEXT NOT NULL, acquired_ms TEXT NOT NULL, cleared INTEGER NOT NULL
            )",
        )?;
        let token: String =
            conn.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let acquired = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .to_string();
        conn.execute(
            "INSERT INTO acquisition VALUES (1, ?1, ?2, ?3, ?4, ?5, 0)
             ON CONFLICT(id) DO UPDATE SET uuid=excluded.uuid, pid=excluded.pid,
             database_identity=excluded.database_identity, operation=excluded.operation,
             acquired_ms=excluded.acquired_ms, cleared=0",
            rusqlite::params![token, std::process::id(), identity, operation, acquired],
        )?;
        Ok(Self { conn, token })
    }
}

impl Drop for Publication {
    fn drop(&mut self) {
        if let Err(error) = self.conn.execute(
            "UPDATE acquisition SET cleared=1 WHERE id=1 AND uuid=?1",
            [&self.token],
        ) {
            submit(Stage::TokenCleanup, &error);
        }
    }
}

/// An immediate transaction whose diagnostic lifetime follows its real lock.
/// Initialization and non-instrumented transactions have no acquisition history.
/// Neither diagnostic publication nor cleanup can turn a committed write into an error.
pub struct Immediate<'a> {
    transaction: Option<Transaction<'a>>,
    publication: Option<Publication>,
}

impl<'a> Immediate<'a> {
    /// Publishes only after SQLite successfully grants BEGIN IMMEDIATE.
    /// The label must be a fixed operation name, never SQL or user content.
    pub fn begin(conn: &'a mut Connection, operation: &'static str) -> rusqlite::Result<Self> {
        let database = conn.path().filter(|p| !p.is_empty()).map(PathBuf::from);
        let transaction = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let publication =
            database.and_then(
                |database| match Publication::acquire(&database, operation) {
                    Ok(publication) => Some(publication),
                    Err(error) => {
                        submit(Stage::Publication, &error);
                        None
                    }
                },
            );
        Ok(Self {
            transaction: Some(transaction),
            publication,
        })
    }

    pub fn commit(mut self) -> rusqlite::Result<()> {
        let result = self.transaction.take().expect("live transaction").commit();
        drop(self.publication.take());
        result
    }

    pub fn rollback(mut self) -> rusqlite::Result<()> {
        let result = self
            .transaction
            .take()
            .expect("live transaction")
            .rollback();
        drop(self.publication.take());
        result
    }
}

impl Deref for Immediate<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        self.transaction.as_ref().expect("live transaction")
    }
}

impl Drop for Immediate<'_> {
    fn drop(&mut self) {
        // Rollback must precede clearing the acquisition token.
        drop(self.transaction.take());
        drop(self.publication.take());
    }
}

/// Historical data is deliberately separate from the always-unknown current owner.
/// Reading never creates a sidecar and never waits for another diagnostic writer.
pub fn last_observed(database: &str) -> String {
    let result = (|| -> rusqlite::Result<Option<String>> {
        let database = Path::new(database);
        let identity = database_identity(database)?;
        let conn = checked_open(database, false)?;
        // Project bounded values before decoding; stored text is not trusted output.
        conn.query_row(
            "SELECT pid,
                    CASE WHEN typeof(uuid)='text' AND length(CAST(uuid AS BLOB))=32 THEN uuid END,
                    CASE WHEN typeof(database_identity)='text' AND length(CAST(database_identity AS BLOB))<=63 THEN database_identity END,
                    CASE WHEN typeof(operation)='text' AND length(CAST(operation AS BLOB))<=64 THEN operation END,
                    CASE WHEN typeof(acquired_ms)='text' AND length(CAST(acquired_ms AS BLOB))<=20 THEN acquired_ms END,
                    cleared
             FROM acquisition WHERE id=1",
            [], |r| {
                let pid: u32 = r.get(0)?;
                let token: String = r.get(1)?;
                let stored_identity: String = r.get(2)?;
                let operation: String = r.get(3)?;
                let acquired: String = r.get(4)?;
                let cleared: i64 = r.get(5)?;
                let timestamp = acquired.parse::<u64>().map_err(|_| refused())?;
                let now = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|_| refused())?.as_millis();
                if pid == 0 || token.len() != 32
                    || !token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    || stored_identity != identity || !safe_operation(&operation)
                    || acquired.len() > 20 || acquired != timestamp.to_string()
                    || u128::from(timestamp) > now || !matches!(cleared, 0 | 1)
                { return Err(refused()); }
                Ok(format!("pid={pid} token={token} database={stored_identity} operation={operation:?} acquired_ms={acquired} cleared={} (history only; may be stale)", cleared == 1))
            },
        ).optional()
    })();
    match result {
        Ok(Some(history)) => history,
        Ok(None) => "none".into(),
        Err(error) => format!("unavailable (code={:?})", error.sqlite_error_code()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_state_reports_overflow_and_drains_without_secret_text() {
        drop(drain());
        let error = rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
            Some("secret SQL /private/path\n\u{1b}[31m".into()),
        );
        for _ in 0..PENDING_CAPACITY + 7 {
            submit(Stage::Publication, &error);
        }
        let pending = drain();
        assert_eq!(pending.failures.iter().flatten().count(), PENDING_CAPACITY);
        assert!(pending.failures.iter().flatten().all(|failure| *failure
            == Failure {
                stage: Stage::Publication,
                code: Some(rusqlite::ErrorCode::DatabaseBusy)
            }));
        assert_eq!(pending.overflow, 7);
        let empty = drain();
        assert!(empty.failures.iter().all(Option::is_none));
        assert_eq!(empty.overflow, 0);
        let mut bytes = Vec::new();
        pending.write_to(&mut bytes);
        let text = String::from_utf8(bytes).unwrap();
        assert_eq!(text.lines().count(), PENDING_CAPACITY + 1);
        assert!(text.contains("overflow=7"));
        assert!(!text.contains("secret"));
        assert!(!text.contains("SQL /private/path"));
        assert!(!text.contains('\u{1b}'));
        bytes = Vec::new();
        empty.write_to(&mut bytes);
        assert!(bytes.is_empty());
    }

    #[test]
    fn another_operation_cannot_deliver_failures_from_an_open_source() {
        std::thread::spawn(|| {
            drop(drain());
            let dir = tempfile::tempdir().unwrap();
            let mut a = Connection::open(dir.path().join("a.db")).unwrap();
            let mut b = Connection::open(dir.path().join("b.db")).unwrap();
            a.execute_batch("CREATE TABLE t(v); INSERT INTO t VALUES (1)")
                .unwrap();
            let tx = Immediate::begin(&mut a, "refused-source-a").unwrap();
            // Keep the source transaction open without a transaction guard ending it.
            std::mem::forget(tx);
            let mut statement = a.prepare("SELECT v FROM t").unwrap();
            let mut rows = statement.query([]).unwrap();
            assert!(rows.next().unwrap().is_some());
            a.get_interrupt_handle().interrupt();
            assert_eq!(
                a.execute_batch("ROLLBACK").unwrap_err().sqlite_error_code(),
                Some(rusqlite::ErrorCode::OperationInterrupted)
            );
            assert!(!a.is_autocommit());
            for _ in 1..PENDING_CAPACITY + 7 {
                submit(Stage::TokenCleanup, &rusqlite::Error::InvalidQuery);
            }
            let before = undelivered_count();
            let mut emitted = Vec::new();
            drain_after_operation(a.is_autocommit()).write_to(&mut emitted);
            assert!(emitted.is_empty());
            assert!(
                undelivered_count() >= before + (PENDING_CAPACITY + 7) as u64,
                "source A loss includes all 32 retained events and overflow"
            );

            Immediate::begin(&mut b, "refused-source-b")
                .unwrap()
                .commit()
                .unwrap();
            assert!(b.is_autocommit());
            let eligible = drain_after_operation(b.is_autocommit());
            assert_eq!(
                eligible.failures.iter().flatten().count(),
                1,
                "B must not authorize A's deferred failure"
            );
            assert!(!a.is_autocommit());
            eligible.write_to(&mut emitted);
            assert_eq!(String::from_utf8(emitted).unwrap().lines().count(), 1);

            drop(rows);
            drop(statement);
            a.execute_batch("ROLLBACK").unwrap();
            assert!(a.is_autocommit());
            let mut after_rollback = Vec::new();
            drain_after_operation(a.is_autocommit()).write_to(&mut after_rollback);
            assert!(
                after_rollback.is_empty(),
                "discarded A events cannot be replayed"
            );
        })
        .join()
        .unwrap();
    }

    #[test]
    fn commit_rollback_and_drop_clear_only_the_matching_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owned.db");
        let mut conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE t(v INTEGER)").unwrap();
        for end in ["commit", "rollback", "drop", "stale"] {
            let tx = Immediate::begin(&mut conn, "diagnostic-control").unwrap();
            tx.execute("INSERT INTO t VALUES (1)", []).unwrap();
            let database = path.to_str().unwrap();
            assert!(last_observed(database).contains("cleared=false"));
            if end == "stale" {
                open(&path)
                    .unwrap()
                    .execute(
                        "UPDATE acquisition SET uuid='0123456789abcdef0123456789abcdef'",
                        [],
                    )
                    .unwrap();
            }
            match end {
                "commit" => tx.commit().unwrap(),
                "rollback" => tx.rollback().unwrap(),
                _ => drop(tx),
            }
            assert!(last_observed(database).contains(if end == "stale" {
                "cleared=false"
            } else {
                "cleared=true"
            }));
        }
        assert_eq!(
            conn.query_row("SELECT count(*) FROM t", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn failed_begin_does_not_publish_an_acquisition() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owned.db");
        let mut first = Connection::open(&path).unwrap();
        let mut second = Connection::open(&path).unwrap();
        second.busy_timeout(std::time::Duration::ZERO).unwrap();
        let holder = Immediate::begin(&mut first, "accepted-holder").unwrap();
        let before = last_observed(path.to_str().unwrap());
        assert!(Immediate::begin(&mut second, "refused-not-a-holder").is_err());
        assert_eq!(last_observed(path.to_str().unwrap()), before);
        holder.rollback().unwrap();
    }

    const REPORT_LIMIT: u64 = 4096;

    fn report_line(report: &mut std::fs::File, id: &'static str) {
        // Only fixed fixture identifiers may cross the result channel.
        assert!(report.metadata().unwrap().len() + id.len() as u64 + 1 <= REPORT_LIMIT);
        writeln!(report, "{id}").unwrap();
        report.flush().unwrap();
    }

    fn read_report(path: &Path) -> String {
        use std::io::Read;
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .unwrap()
            .take(REPORT_LIMIT + 1)
            .read_to_end(&mut bytes)
            .unwrap();
        assert!(
            bytes.len() as u64 <= REPORT_LIMIT,
            "fixture report exceeds byte bound"
        );
        String::from_utf8(bytes).expect("fixture report is UTF-8")
    }

    #[cfg(unix)]
    fn full_stderr_socket() -> (std::process::Stdio, std::os::unix::net::UnixStream) {
        use std::io::ErrorKind;
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;

        let (mut writer, peer) = UnixStream::pair().unwrap();
        writer.set_nonblocking(true).unwrap();
        // A valid full socket exposes WouldBlock instead of stderr's EBADF suppression.
        let block = [0_u8; 8192];
        let mut full = false;
        for _ in 0..8192 {
            match writer.write(&block) {
                Ok(0) => panic!("fixture socket made no progress"),
                Ok(_) => {}
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    full = true;
                    break;
                }
                Err(_) => panic!("fixture socket fill failed"),
            }
        }
        assert!(full, "fixture socket did not fill within setup bound");
        // A rejected large write need not rule out space for a smaller diagnostic.
        let mut byte_full = false;
        for _ in 0..65536 {
            match writer.write(&[0]) {
                Ok(1) => {}
                Ok(_) => panic!("fixture single-byte write made no progress"),
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    byte_full = true;
                    break;
                }
                Err(_) => panic!("fixture single-byte fill failed"),
            }
        }
        assert!(byte_full, "fixture single-byte fill exceeded setup bound");
        assert_eq!(
            writer.write(&[0]).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        (std::process::Stdio::from(OwnedFd::from(writer)), peer)
    }

    #[cfg(unix)]
    #[test]
    fn failed_stderr_child() {
        let Ok(path) = std::env::var("HYLLA_DIAGNOSTIC_FAILED_STDERR_DB") else {
            return;
        };
        let mode = std::env::var("HYLLA_DIAGNOSTIC_FAILED_STDERR_MODE").unwrap();
        let path = PathBuf::from(path);
        // A separate fixture-owned channel survives deliberately broken stderr.
        let mut report = std::fs::OpenOptions::new()
            .append(true)
            .open(std::env::var_os("HYLLA_DIAGNOSTIC_RESULT").expect("fixture result path"))
            .unwrap();
        let failure_id = std::cell::Cell::new("fixture-entry");
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut stage = |name: &'static str| {
                failure_id.set(name);
                report_line(&mut report, name);
            };
            stage("stderr delivery control");
            if mode == "delivered-canary" {
                std::io::stderr().write_all(b"delivery control\n").unwrap();
                stage("delivered diagnostic secret canary");
                submit(Stage::Publication, &rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                Some("fixture-secret-canary INSERT INTO private_payload VALUES ('fixture-secret-canary')".into()),
            ));
                let pending = drain();
                assert_eq!(pending.failures.iter().flatten().count(), 1);
                pending.write_to(&mut std::io::stderr().lock());
                assert!(drain().failures.iter().all(Option::is_none));
                assert_eq!(
                    undelivered_count(),
                    0,
                    "delivered stderr is not delivery loss"
                );
                return;
            }
            // The unread peer keeps descriptor 2 valid and full for every diagnostic.
            assert_eq!(
                std::io::stderr()
                    .write_all(b"delivery control\n")
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::WouldBlock
            );
            stage("database and history initialization");
            let mut conn = Connection::open(&path).unwrap();
            conn.execute_batch("PRAGMA foreign_keys=ON; CREATE TABLE parent(id INTEGER PRIMARY KEY); CREATE TABLE t(v INTEGER REFERENCES parent(id) DEFERRABLE INITIALLY DEFERRED); INSERT INTO parent VALUES (1)").unwrap();
            Immediate::begin(&mut conn, "initialize")
                .unwrap()
                .commit()
                .unwrap();
            let rival = open(&path).unwrap();
            if mode == "publication" {
                stage("lock diagnostic publication");
                rival.execute_batch("BEGIN IMMEDIATE").unwrap();
            }
            stage("begin application transaction");
            let tx = Immediate::begin(&mut conn, "failed-stderr").unwrap();
            tx.execute(
                "INSERT INTO t VALUES (?1)",
                [if mode == "commit-error" { 2 } else { 1 }],
            )
            .unwrap();
            if mode != "publication" {
                stage("lock diagnostic cleanup");
                rival.execute_batch("BEGIN IMMEDIATE").unwrap();
            }
            let before = undelivered_count();
            stage("finish application transaction");
            let result = if mode == "unwind" {
                let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let _transaction = tx;
                    std::panic::resume_unwind(Box::new("controlled unwind"));
                }));
                assert!(panic.is_err(), "cleanup preserves the original unwind");
                Ok(())
            } else if mode == "rollback" {
                tx.rollback()
            } else {
                tx.commit()
            };
            stage("assert transaction result");
            if mode == "commit-error" {
                assert_eq!(
                    result.unwrap_err().sqlite_error_code(),
                    Some(rusqlite::ErrorCode::ConstraintViolation)
                );
            } else {
                result.unwrap();
            }
            stage("assert bounded diagnostic publication");
            assert_eq!(
                undelivered_count(),
                before,
                "submission never touches stderr"
            );
            let pending = drain();
            assert_eq!(pending.failures.iter().flatten().count(), 1);
            assert_eq!(
                pending.failures[0].unwrap().stage,
                if mode == "publication" {
                    Stage::Publication
                } else {
                    Stage::TokenCleanup
                }
            );
            assert_eq!(pending.overflow, 0);
            assert!(drain().failures.iter().all(Option::is_none));
            stage("release diagnostic lock");
            rival.execute_batch("ROLLBACK").unwrap();
            drop(rival);
            drop(conn);
            pending.write_to(&mut std::io::stderr().lock());
            assert_eq!(undelivered_count(), 1, "host delivery loss is recorded");
        }));
        match outcome {
            Ok(()) => report_line(&mut report, "result=ok"),
            Err(payload) => {
                report_line(&mut report, "result=panic");
                report_line(&mut report, failure_id.get());
                std::panic::resume_unwind(payload);
            }
        }
        report.flush().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn failed_stderr_preserves_publication_cleanup_and_commit_outcomes() {
        for mode in [
            "publication",
            "cleanup",
            "commit-error",
            "unwind",
            "rollback",
            "delivered-canary",
        ] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("owned.db");
            let stderr_path = dir.path().join("delivered-stderr");
            let report_path = dir.path().join("child-result");
            std::fs::File::create(&report_path).unwrap();
            let (stderr, unread_peer) = if mode == "delivered-canary" {
                (
                    std::process::Stdio::from(std::fs::File::create(&stderr_path).unwrap()),
                    None,
                )
            } else {
                let (stderr, peer) = full_stderr_socket();
                (stderr, Some(peer))
            };
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "diagnostics::tests::failed_stderr_child",
                    "--nocapture",
                ])
                .env("HYLLA_DIAGNOSTIC_FAILED_STDERR_DB", &path)
                .env("HYLLA_DIAGNOSTIC_FAILED_STDERR_MODE", mode)
                .env("HYLLA_DIAGNOSTIC_RESULT", &report_path)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(stderr)
                .spawn()
                .unwrap();
            let started = std::time::Instant::now();
            let status = loop {
                if let Some(status) = child.try_wait().unwrap() {
                    break status;
                }
                assert!(
                    started.elapsed() < std::time::Duration::from_secs(5),
                    "child observation bound exceeded for {mode}; report={}; no signal or universal execution deadline is claimed",
                    read_report(&report_path)
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            // Dropping the unread peer before exit would change WouldBlock to BrokenPipe.
            drop(unread_peer);
            let report = read_report(&report_path);
            assert!(
                status.success(),
                "diagnostic {mode} child: {status}; {report}"
            );
            assert!(
                report.lines().any(|line| line == "result=ok"),
                "missing child success for {mode}: {report}"
            );
            if mode == "delivered-canary" {
                let delivered = std::fs::read_to_string(&stderr_path).unwrap();
                assert!(delivered.contains("delivery control\n"));
                assert!(delivered.contains("SQLite acquisition diagnostics failed at publication; code=Some(DatabaseBusy); database outcome unchanged"), "diagnostic must actually be delivered: {delivered}");
                assert!(!delivered.contains("fixture-secret-canary"));
                assert!(!delivered.contains("private_payload"));
                continue;
            }
            let reopened = Connection::open(&path).unwrap();
            assert_eq!(
                reopened
                    .query_row("SELECT count(*) FROM t", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                if matches!(mode, "commit-error" | "unwind" | "rollback") {
                    0
                } else {
                    1
                },
                "durable outcome for {mode}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn sidecar_creation_is_private_in_a_searchable_directory() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = dir.path().join("owned.db");
        let mut conn = Connection::open(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        conn.execute_batch("CREATE TABLE t(v INTEGER)").unwrap();
        let tx = Immediate::begin(&mut conn, "storage.apply").unwrap();
        tx.execute("INSERT INTO t VALUES (1)", []).unwrap();
        tx.commit().unwrap();
        let metadata = std::fs::symlink_metadata(sidecar(&path)).unwrap();
        assert!(metadata.file_type().is_file());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        let stored: (u32, String, String, i64) = checked_open(&path, false)
            .unwrap()
            .query_row(
                "SELECT pid, database_identity, operation, cleared FROM acquisition WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        use std::os::unix::fs::MetadataExt;
        let database_metadata = std::fs::symlink_metadata(&path).unwrap();
        assert_eq!(
            stored,
            (
                std::process::id(),
                format!("{}:{}", database_metadata.dev(), database_metadata.ino()),
                "storage.apply".to_owned(),
                1,
            )
        );
        let history = last_observed(path.to_str().unwrap());
        assert!(
            history.contains("operation=\"storage.apply\""),
            "accepted history missing: {history}"
        );
        assert!(
            history.contains("cleared=true"),
            "committed history not cleared: {history}"
        );
        assert_eq!(
            conn.query_row("SELECT v FROM t", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[cfg(unix)]
    #[test]
    fn owned_parent_alias_opens_without_weakening_sqlite_nofollow() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let parent = root.join("owned-parent");
        std::fs::create_dir(&parent).unwrap();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
        let alias = root.join("parent-alias");
        symlink(&parent, &alias).unwrap();
        let path = parent.join("owned.db");
        let aliased = alias.join("owned.db");
        let _main = Connection::open(&path).unwrap();
        let publication = Publication::acquire(&aliased, "storage.apply").unwrap();
        assert!(last_observed(aliased.to_str().unwrap()).contains("cleared=false"));
        drop(publication);
        assert!(last_observed(aliased.to_str().unwrap()).contains("cleared=true"));
        assert_eq!(
            std::fs::symlink_metadata(sidecar(&path))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777,
            0o600
        );

        // The control distinguishes SQLite's whole-path guard from a final-file check.
        let error = Connection::open_with_flags(
            sidecar(&aliased),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )
        .unwrap_err();
        match error {
            rusqlite::Error::SqliteFailure(error, _) => {
                assert_eq!(error.extended_code, rusqlite::ffi::SQLITE_CANTOPEN_SYMLINK);
            }
            other => panic!("expected SQLite's symlink refusal, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn owned_parent_alias_still_refuses_final_sidecar_symlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let parent = root.join("owned-parent");
        std::fs::create_dir(&parent).unwrap();
        std::fs::set_permissions(&parent, std::fs::Permissions::from_mode(0o700)).unwrap();
        let alias = root.join("parent-alias");
        symlink(&parent, &alias).unwrap();
        let path = parent.join("owned.db");
        let aliased = alias.join("owned.db");
        let _main = Connection::open(&path).unwrap();
        let target = root.join("owned-target.db");
        let target_conn = Connection::open(&target).unwrap();
        target_conn
            .execute_batch("CREATE TABLE canary(v); INSERT INTO canary VALUES (42)")
            .unwrap();
        drop(target_conn);
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        let before = std::fs::read(&target).unwrap();
        symlink(&target, sidecar(&path)).unwrap();

        for create in [false, true] {
            assert!(matches!(
                checked_open(&aliased, create),
                Err(rusqlite::Error::InvalidQuery)
            ));
        }
        assert!(
            std::fs::symlink_metadata(sidecar(&path))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read_link(sidecar(&path)).unwrap(), target);
        assert_eq!(std::fs::read(&target).unwrap(), before);
    }

    #[cfg(unix)]
    #[test]
    fn unsafe_symlink_sidecar_is_refused() {
        unsafe_existing_sidecar("symlink");
    }

    #[cfg(unix)]
    #[test]
    fn unsafe_hardlink_sidecar_is_refused() {
        unsafe_existing_sidecar("hardlink");
    }

    #[cfg(unix)]
    #[test]
    fn unsafe_permissive_sidecar_is_refused() {
        unsafe_existing_sidecar("public-file");
    }

    #[cfg(unix)]
    fn unsafe_existing_sidecar(mode: &str) {
        use std::os::unix::fs::{PermissionsExt, symlink};

        {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("owned.db");
            let mut conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE t(v INTEGER)").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            let target = dir.path().join("owned-target.db");
            let target_conn = Connection::open(&target).unwrap();
            target_conn
                .execute_batch(
                    "CREATE TABLE canary(v TEXT); INSERT INTO canary VALUES ('owned-canary')",
                )
                .unwrap();
            drop(target_conn);
            std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
            let before = std::fs::read(&target).unwrap();
            match mode {
                "symlink" => symlink(&target, sidecar(&path)).unwrap(),
                "hardlink" => std::fs::hard_link(&target, sidecar(&path)).unwrap(),
                _ => {
                    std::fs::copy(&target, sidecar(&path)).unwrap();
                    std::fs::set_permissions(
                        sidecar(&path),
                        std::fs::Permissions::from_mode(0o644),
                    )
                    .unwrap();
                }
            }
            let sidecar_before = std::fs::read(sidecar(&path)).unwrap();
            assert!(
                last_observed(path.to_str().unwrap()).starts_with("unavailable"),
                "unsafe history read accepted: {mode}"
            );
            let tx = Immediate::begin(&mut conn, "unsafe-target-control").unwrap();
            tx.execute("INSERT INTO t VALUES (1)", []).unwrap();
            tx.commit().unwrap();
            assert_eq!(
                std::fs::read(&target).unwrap(),
                before,
                "target changed: {mode}"
            );
            assert_eq!(
                std::fs::read(sidecar(&path)).unwrap(),
                sidecar_before,
                "unsafe sidecar changed: {mode}"
            );
            assert_eq!(
                conn.query_row("SELECT v FROM t", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                1
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn blocking_stderr_child() {
        let Ok(path) = std::env::var("HYLLA_DIAGNOSTIC_BLOCKING_STDERR_DB") else {
            return;
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let store = crate::Conn::open(move || Connection::open(path))
                .await
                .unwrap();
            let (finished, received) = tokio::sync::oneshot::channel();
            let first = store.clone();
            let operation = tokio::spawn(async move {
                first
                    .with_conn(move |conn| -> Result<(), crate::Fault> {
                        conn.execute_batch("CREATE TABLE t(v INTEGER)")?;
                        Immediate::begin(conn, "blocking-initialize")?.commit()?;
                        let rival = open(Path::new(conn.path().unwrap()))?;
                        rival.execute_batch("BEGIN IMMEDIATE")?;
                        std::io::stdout().write_all(b"R").unwrap();
                        std::io::stdout().flush().unwrap();
                        let tx = Immediate::begin(conn, "blocking-publication")?;
                        tx.execute("INSERT INTO t VALUES (1)", [])?;
                        tx.commit()?;
                        assert!(conn.is_autocommit());
                        rival.execute_batch("ROLLBACK")?;
                        drop(rival);
                        assert_eq!(
                            PENDING.with(|pending| pending
                                .borrow()
                                .failures
                                .iter()
                                .flatten()
                                .count()),
                            1
                        );
                        std::io::stdout().write_all(b"D").unwrap();
                        std::io::stdout().flush().unwrap();
                        finished.send(()).unwrap();
                        Ok(())
                    })
                    .await
            });
            received.await.unwrap();
            store
                .with_conn(|conn| -> Result<(), crate::Fault> {
                    conn.execute("INSERT INTO t VALUES (2)", [])?;
                    std::io::stdout().write_all(b"P").unwrap();
                    std::io::stdout().flush().unwrap();
                    Ok(())
                })
                .await
                .unwrap();
            operation.await.unwrap().unwrap();
        });
    }

    #[cfg(unix)]
    #[test]
    fn blocking_stderr_must_not_hold_the_application_transaction() {
        use std::io::Read;
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;
        use std::time::{Duration, Instant};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owned.db");
        let (mut writer, mut peer) = UnixStream::pair().unwrap();
        writer.set_nonblocking(true).unwrap();
        let mut filled = 0;
        // Count the exact fixture backlog so release needs no polling or signal.
        for _ in 0..(1024 * 1024) {
            match writer.write(&[0]) {
                Ok(1) => filled += 1,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                other => panic!("fixture fill failed: {other:?}"),
            }
        }
        assert!(filled > 0 && filled < 1024 * 1024);
        writer.set_nonblocking(false).unwrap();
        let (output, mut stdout) = UnixStream::pair().unwrap();
        stdout
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "diagnostics::tests::blocking_stderr_child",
                "--nocapture",
                "--quiet",
            ])
            .env("HYLLA_DIAGNOSTIC_BLOCKING_STDERR_DB", &path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::from(OwnedFd::from(output)))
            .stderr(std::process::Stdio::from(OwnedFd::from(writer)))
            .spawn()
            .unwrap();
        // The harness prefix is bounded; socket timeouts avoid an unjoinable reader.
        let mut marker = |expected: u8, budget: Duration| {
            let started = Instant::now();
            let mut byte = [0];
            for _ in 0..4096 {
                let Some(remaining) = budget.checked_sub(started.elapsed()) else {
                    return false;
                };
                if stdout.set_read_timeout(Some(remaining)).is_err()
                    || stdout.read_exact(&mut byte).is_err()
                {
                    return false;
                }
                if byte[0] == expected {
                    return true;
                }
            }
            false
        };
        let ready = marker(b'R', Duration::from_secs(5));
        let returned_before_drain = ready && marker(b'D', Duration::from_millis(250));
        let same_connection_progress =
            returned_before_drain && marker(b'P', Duration::from_secs(5));
        let lock_control = if same_connection_progress {
            Connection::open(&path).and_then(|conn| {
                conn.busy_timeout(Duration::ZERO)?;
                conn.execute_batch("BEGIN IMMEDIATE; ROLLBACK")
            })
        } else {
            Err(rusqlite::Error::InvalidQuery)
        };
        // Release every fixture byte before asserting, including on the expected red.
        peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut backlog = vec![0; filled];
        let drained = peer.read_exact(&mut backlog);
        let mut delivered = Vec::new();
        let delivery = if drained.is_ok() {
            let mut byte = [0];
            let started = Instant::now();
            let mut result = Ok(());
            for _ in 0..512 {
                let Some(remaining) = Duration::from_secs(5).checked_sub(started.elapsed()) else {
                    result = Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "diagnostic delivery",
                    ));
                    break;
                };
                result = peer
                    .set_read_timeout(Some(remaining))
                    .and_then(|()| peer.read_exact(&mut byte));
                if result.is_err() {
                    break;
                }
                delivered.push(byte[0]);
                if byte[0] == b'\n' {
                    break;
                }
            }
            result
        } else {
            Err(std::io::Error::other("fixture backlog did not drain"))
        };
        // Release even a failed oracle before observing the owned child's exit.
        drop(peer);
        let reap_started = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            assert!(
                reap_started.elapsed() < Duration::from_secs(5),
                "child did not exit after fixture sink release; no kill fallback"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(ready, "child did not reach diagnostic call");
        drained.unwrap();
        delivery.expect("diagnostic must arrive after sink release");
        assert_eq!(
            String::from_utf8(delivered).unwrap(),
            "SQLite acquisition diagnostics failed at publication; code=Some(DatabaseBusy); database outcome unchanged\n"
        );
        assert!(
            same_connection_progress,
            "the same Conn must progress while host delivery is blocked"
        );
        lock_control.expect("blocking host delivery must not retain the database write lock");
        assert!(status.success());
        let reopened = Connection::open(&path).unwrap();
        assert_eq!(
            reopened
                .query_row("SELECT sum(v) FROM t", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            3
        );
        assert!(
            returned_before_drain,
            "application return required draining a blocking stderr sink; fixture released child without a kill"
        );
    }

    #[test]
    fn untrusted_history_fields_do_not_escape_into_contention_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owned.db");
        let mut conn = Connection::open(&path).unwrap();
        for field in [
            "uuid",
            "database_identity",
            "operation",
            "acquired_ms",
            "pid",
            "cleared",
        ] {
            Immediate::begin(&mut conn, "diagnostic-control")
                .unwrap()
                .commit()
                .unwrap();
            let rival = open(&path).unwrap();
            let canary = "synthetic-secret-canary\n\u{1b}[31m".repeat(1024);
            let sql = format!("UPDATE acquisition SET {field}=?1 WHERE id=1");
            rival.execute(&sql, [&canary]).unwrap();
            let history = last_observed(path.to_str().unwrap());
            assert!(
                history.starts_with("unavailable"),
                "unsafe field accepted: {field}"
            );
            assert!(!history.contains("synthetic-secret-canary"));
            assert!(history.len() < 128);
        }
        Immediate::begin(&mut conn, "diagnostic-control")
            .unwrap()
            .commit()
            .unwrap();
        assert!(last_observed(path.to_str().unwrap()).contains("diagnostic-control"));
        assert!(Publication::acquire(&path, "synthetic-secret-canary").is_err());
        assert!(!last_observed(path.to_str().unwrap()).contains("synthetic-secret-canary"));
    }

    #[test]
    fn history_from_a_different_database_identity_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.db");
        let second = dir.path().join("second.db");
        let mut conn = Connection::open(&first).unwrap();
        Immediate::begin(&mut conn, "diagnostic-control")
            .unwrap()
            .commit()
            .unwrap();
        let _other = Connection::open(&second).unwrap();
        std::fs::copy(sidecar(&first), sidecar(&second)).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(sidecar(&second), std::fs::Permissions::from_mode(0o600))
                .unwrap();
        }
        assert!(last_observed(second.to_str().unwrap()).starts_with("unavailable"));
    }

    #[test]
    fn successful_diagnostic_io_cost_observation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owned.db");
        let mut conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE t(v INTEGER)").unwrap();
        let started = std::time::Instant::now();
        for _ in 0..16 {
            Immediate::begin(&mut conn, "cost-observation")
                .unwrap()
                .commit()
                .unwrap();
        }
        let elapsed = started.elapsed();
        assert!(last_observed(path.to_str().unwrap()).contains("cleared=true"));
        println!(
            "owned-fixture diagnostic begin+commit: iterations=16 elapsed={elapsed:?}; observation only, no filesystem deadline"
        );
    }

    #[test]
    fn diagnostic_lock_failure_is_bounded_and_cannot_undo_commit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("owned.db");
        let mut conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE t(v INTEGER)").unwrap();
        Immediate::begin(&mut conn, "initialize-history")
            .unwrap()
            .commit()
            .unwrap();
        let rival = open(&path).unwrap();
        rival.execute_batch("BEGIN IMMEDIATE").unwrap();
        let started = std::time::Instant::now();
        let tx = Immediate::begin(&mut conn, "sidecar-locked").unwrap();
        tx.execute("INSERT INTO t VALUES (1)", []).unwrap();
        tx.commit().unwrap();
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        rival.execute_batch("ROLLBACK").unwrap();
        let tx = Immediate::begin(&mut conn, "cleanup-locked").unwrap();
        tx.execute("INSERT INTO t VALUES (2)", []).unwrap();
        rival.execute_batch("BEGIN IMMEDIATE").unwrap();
        tx.commit().unwrap();
        rival.execute_batch("ROLLBACK").unwrap();
        assert!(last_observed(path.to_str().unwrap()).contains("cleared=false"));
        drop(conn);
        let reopened = Connection::open(&path).unwrap();
        assert_eq!(
            reopened
                .query_row("SELECT count(*) FROM t", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            2
        );
    }
}
