//! The corpus file, `hylla.db`, is shared read-write by the desktop app, every
//! agent's `hylla serve` and `hylla ingest`. Its opener puts it in
//! write-ahead-log mode, so a long read by one of them never stalls another's
//! write. A rival that holds the file at that moment never fails or stalls the
//! open: the file stays in its old mode until a later open. Real files, a rival
//! on its own connection as another process.

use std::path::Path;
use std::time::{Duration, Instant};

use hylla_model::{ArtifactRef, Snapshot};
use hylla_storage::{ArtifactMeta, Storage};
use hylla_storage_sqlite::{JournalModeKept, SqliteError, SqliteStorage, WriteContention};
use hylla_test_support::lock::{HeldRead, HeldWriteLock, shipped_lock_policy};

/// Well under one statement's wait of the shipped lock policy, so an open or a
/// write that queued behind a rival is caught.
const AT_ONCE: Duration = Duration::from_secs(2);

fn policy() -> WriteContention {
    WriteContention::from(shipped_lock_policy())
}

fn journal_mode(path: &Path) -> String {
    rusqlite::Connection::open(path)
        .expect("raw")
        .query_row("PRAGMA journal_mode", (), |row| row.get(0))
        .expect("journal mode")
}

/// The names in `dir`, sorted.
fn listing(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .expect("read dir")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
}

/// A corpus file with its schema, closed and put back in the rollback journal;
/// restamped `version` when set.
async fn rollback_corpus_file(path: &Path, version: Option<i64>) {
    let store = SqliteStorage::open_local(path).await.expect("open");
    store
        .configure_write_contention(policy())
        .await
        .expect("policy");
    Storage::ensure_schema(&store).await.expect("schema");
    drop(store);
    let conn = rusqlite::Connection::open(path).expect("raw");
    let mode: String = conn
        .query_row("PRAGMA journal_mode = DELETE", (), |row| row.get(0))
        .expect("rollback journal");
    assert_eq!(mode, "delete");
    if let Some(version) = version {
        conn.execute_batch(&format!("PRAGMA user_version = {version}"))
            .expect("stamp");
    }
}

async fn write_one(store: &SqliteStorage, name: &str) {
    let artifact = ArtifactRef::new(format!("github.com/hylla-io/{name}"), "main").expect("ref");
    store
        .upsert_artifact(
            &artifact,
            &ArtifactMeta {
                display_name: name.to_owned(),
                latest_version: Snapshot::new(1),
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("write");
}

#[tokio::test]
async fn a_new_corpus_file_opens_in_write_ahead_log_mode() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hylla.db");
    let (store, kept) = SqliteStorage::open_corpus_file(&path, policy())
        .await
        .expect("open");
    assert!(kept.is_none(), "{kept:?}");
    Storage::ensure_schema(&store).await.expect("schema");
    assert_eq!(journal_mode(&path), "wal");
}

/// The mode lives in the file header, so one open switches a file an older
/// build left in the rollback journal, for every later opener.
#[tokio::test]
async fn a_corpus_file_in_the_rollback_journal_is_switched_at_its_next_open() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hylla.db");
    rollback_corpus_file(&path, None).await;
    assert_eq!(journal_mode(&path), "delete");

    let (store, kept) = SqliteStorage::open_corpus_file(&path, policy())
        .await
        .expect("open");
    assert!(kept.is_none(), "{kept:?}");
    Storage::ensure_schema(&store).await.expect("schema");
    assert_eq!(journal_mode(&path), "wal");
}

/// Another process that has the file open but holds no lock does not stop the
/// switch, and its own next read and write follow the file into the new mode.
#[tokio::test]
async fn an_idle_rival_does_not_stop_the_switch_and_keeps_working() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hylla.db");
    rollback_corpus_file(&path, None).await;
    let rival = rusqlite::Connection::open(&path).expect("rival");
    let _: i64 = rival
        .query_row("SELECT count(*) FROM sqlite_master", (), |row| row.get(0))
        .expect("rival reads");

    let (store, kept) = SqliteStorage::open_corpus_file(&path, policy())
        .await
        .expect("open");
    assert!(kept.is_none(), "{kept:?}");
    assert_eq!(journal_mode(&path), "wal");

    rival
        .execute_batch("CREATE TABLE rival_probe (x INTEGER); INSERT INTO rival_probe VALUES (1)")
        .expect("the rival writes after the switch");
    write_one(&store, "after-switch").await;
    let check: String = rival
        .query_row("PRAGMA integrity_check", (), |row| row.get(0))
        .expect("integrity");
    assert_eq!(check, "ok");
}

/// A rival in the middle of a read or a write holds a lock the switch must
/// wait for. The open neither waits for it nor fails: it goes on in the
/// rollback journal, says why, and the next open switches.
#[tokio::test]
async fn a_rival_holding_a_lock_leaves_the_old_mode_and_the_next_open_switches() {
    type Rival = fn(&Path) -> Box<dyn std::any::Any>;
    let rivals: [(&str, Rival); 2] = [
        ("a held read", |path| Box::new(HeldRead::take(path))),
        ("a held write lock", |path| {
            Box::new(HeldWriteLock::take(path))
        }),
    ];
    for (case, take) in rivals {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("hylla.db");
        rollback_corpus_file(&path, None).await;

        let rival = take(&path);
        let asked = Instant::now();
        let (store, kept) = SqliteStorage::open_corpus_file(&path, policy())
            .await
            .unwrap_or_else(|error| panic!("{case}: the open failed: {error:?}"));
        let took = asked.elapsed();
        assert!(took < AT_ONCE, "{case}: the open waited {took:?}");
        assert!(
            matches!(&kept, Some(JournalModeKept::Locked { mode, .. }) if mode == "delete"),
            "{case}: {kept:?}"
        );
        assert_eq!(journal_mode(&path), "delete", "{case}");
        drop(rival);

        Storage::ensure_schema(&store)
            .await
            .unwrap_or_else(|error| panic!("{case}: the store works on: {error:?}"));
        write_one(&store, "old-mode").await;
        drop(store);

        let (_again, kept) = SqliteStorage::open_corpus_file(&path, policy())
            .await
            .expect("open again");
        assert!(kept.is_none(), "{case}: {kept:?}");
        assert_eq!(journal_mode(&path), "wal", "{case}");
    }
}

/// The switch writes the file, so a file this build cannot read is refused
/// before it, with its bytes, its mode and its folder unchanged: one a newer
/// build stamped, one an older build stamped, and one an older build wrote
/// before stamps (stamp 0, tables). An older file's refusal does not tell the
/// user to ingest it again: a board file cannot be.
#[tokio::test]
async fn a_corpus_file_this_build_cannot_read_is_refused_with_its_bytes_and_folder_unchanged() {
    let current = hylla_storage_sqlite::schema::CORPUS_SCHEMA_VERSION;
    let cases: [(&str, i64); 3] = [
        ("a newer stamp", current + 1),
        ("stamp 0 with tables", 0),
        ("an older stamp", 1),
    ];
    for (case, stamp) in cases {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("hylla.db");
        rollback_corpus_file(&path, Some(stamp)).await;
        let bytes = std::fs::read(&path).expect("bytes before");
        let names = listing(dir.path());
        assert_eq!(
            names,
            vec!["hylla.db".to_owned()],
            "{case}: no side file before"
        );

        let refused = SqliteStorage::open_corpus_file(&path, policy()).await;

        match refused {
            Err(SqliteError::SchemaTooNew { found, .. }) if stamp > current => {
                assert_eq!(found, stamp, "{case}");
            }
            Err(
                ref error @ SqliteError::SchemaTooOld {
                    found,
                    supported,
                    kind: "corpus",
                },
            ) if stamp < current => {
                assert_eq!((found, supported), (stamp, current), "{case}");
                let text = error.to_string();
                assert!(!text.contains("ingest"), "{case}: {text}");
            }
            other => panic!("{case}: {:?}", other.err()),
        }
        assert!(
            std::fs::read(&path).expect("bytes after") == bytes,
            "{case}: the refused file's bytes changed"
        );
        assert_eq!(journal_mode(&path), "delete", "{case}");
        assert_eq!(
            listing(dir.path()),
            names,
            "{case}: no -wal, -shm or -journal file"
        );
    }
}

/// A read-only open has no leave to change the file, so it is never switched.
#[tokio::test]
async fn a_read_only_open_leaves_the_rollback_journal() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hylla.db");
    rollback_corpus_file(&path, None).await;

    let reader = SqliteStorage::open_read_only(&path).await.expect("open");
    let _ = reader.list_artifacts().await.expect("read");
    assert_eq!(journal_mode(&path), "delete");
}

/// A long read by one process never stalls a write by another.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_write_lands_at_once_while_another_process_holds_a_read() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hylla.db");
    let (store, kept) = SqliteStorage::open_corpus_file(&path, policy())
        .await
        .expect("open");
    assert!(kept.is_none(), "{kept:?}");
    Storage::ensure_schema(&store).await.expect("schema");
    write_one(&store, "before").await;

    let read = HeldRead::take(&path);
    let asked = Instant::now();
    tokio::time::timeout(AT_ONCE * 5, write_one(&store, "during"))
        .await
        .expect("a write waited behind a read");
    let took = asked.elapsed();
    assert!(took < AT_ONCE, "a write took {took:?} behind a read");
    read.release();
}

/// The switch writes the file, so a file this process may not write keeps its
/// old mode and still opens and reads, as it did before the opener switched:
/// a file whose own bits refuse a write, and one whose folder refuses the side
/// file.
// Needs a user other than root: root ignores the file and folder modes.
#[tokio::test]
async fn a_corpus_file_that_cannot_be_written_still_opens_in_its_old_mode() {
    use std::os::unix::fs::PermissionsExt;

    /// Gives `path` back its mode when the case ends, so the folder can go.
    struct Restore(std::path::PathBuf, u32);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(self.1));
        }
    }
    fn set_mode(path: &Path, mode: u32, back: u32) -> Restore {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("mode");
        Restore(path.to_path_buf(), back)
    }
    type Lock = fn(&Path, &Path) -> Restore;
    let cases: [(&str, Lock); 2] = [
        ("a read-only file", |_, file| set_mode(file, 0o444, 0o644)),
        ("a read-only folder", |dir, _| set_mode(dir, 0o555, 0o755)),
    ];
    for (case, lock) in cases {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("hylla.db");
        rollback_corpus_file(&path, None).await;
        let _restore = lock(dir.path(), &path);

        // The open before the opener switched: the file, the declared policy,
        // the schema, a read.
        let before = SqliteStorage::open_local(&path).await.expect("open");
        before
            .configure_write_contention(policy())
            .await
            .expect("policy");
        Storage::ensure_schema(&before)
            .await
            .unwrap_or_else(|error| panic!("{case}: the schema before: {error:?}"));
        let _ = before
            .list_artifacts()
            .await
            .unwrap_or_else(|error| panic!("{case}: a read before: {error:?}"));
        drop(before);

        let (store, kept) = SqliteStorage::open_corpus_file(&path, policy())
            .await
            .unwrap_or_else(|error| panic!("{case}: the open failed: {error:?}"));
        assert!(
            matches!(&kept, Some(JournalModeKept::CannotWrite { mode, .. }) if mode == "delete"),
            "{case}: {kept:?}"
        );
        Storage::ensure_schema(&store)
            .await
            .unwrap_or_else(|error| panic!("{case}: the schema: {error:?}"));
        let _ = store
            .list_artifacts()
            .await
            .unwrap_or_else(|error| panic!("{case}: a read: {error:?}"));
        drop(store);
        assert_eq!(journal_mode(&path), "delete", "{case}");
    }
}
