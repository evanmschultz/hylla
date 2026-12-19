//! File-backed acceptance for an explicitly supplied data-root authority.

use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{Cascade, Layer, resolve_storage_write_contention};
use hylla_settings::{OpenLockBudget, SCHEMA_VERSION, SettingsDb, SettingsError};
use hylla_sqlite::admission::{AdmissionError, RootAdmission};
use rusqlite::{Connection, OpenFlags};
use serde_json::json;

const WAIT: Duration = Duration::ZERO;
const RETRY: Duration = Duration::from_millis(1);
const PATIENCE: Duration = Duration::from_secs(10);

fn path(root: &tempfile::TempDir, name: &str) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(root.path().join(name)).unwrap()
}

fn budget() -> OpenLockBudget {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(
        "[storage.write]\nbusy_timeout_ms = 0\nmax_attempts = 3\nbase_backoff_ms = 1\nmax_backoff_ms = 1\n",
    ).unwrap());
    OpenLockBudget::from_declared(&resolve_storage_write_contention(&cascade).unwrap()).unwrap()
}

fn version(path: &Utf8Path) -> i64 {
    let db =
        Connection::open_with_flags(path.as_std_path(), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    db.pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap()
}

fn assert_busy(result: Result<SettingsDb, SettingsError>) {
    assert!(matches!(
        result,
        Err(SettingsError::Admission(AdmissionError::Busy))
    ));
}

mod real_wait {
    use super::*;

    #[tokio::test]
    async fn exclusive_root_a_refuses_off_root_creation_but_not_root_b_and_release_accepts_a() {
        let root_a = tempfile::tempdir().unwrap();
        let root_b = tempfile::tempdir().unwrap();
        let files = tempfile::tempdir().unwrap();
        let a = RootAdmission::open(root_a.path()).unwrap();
        let b = RootAdmission::open(root_b.path()).unwrap();
        let target_a = path(&files, "a.db");
        let target_b = path(&files, "b.db");
        let copy = a.exclusive_copy(WAIT, RETRY).await.unwrap();

        assert_busy(
            SettingsDb::open_admitted(&target_a, budget(), a.clone(), WAIT, RETRY, None).await,
        );
        assert!(!target_a.exists(), "admission must precede file creation");
        assert!(!target_a.with_extension("db-wal").exists());
        assert!(!target_a.with_extension("db-shm").exists());

        let control = SettingsDb::open_admitted(&target_b, budget(), b, WAIT, RETRY, None)
            .await
            .unwrap();
        control
            .setting_set("admission-control", &json!("root-b"))
            .await
            .unwrap();
        assert_eq!(
            control
                .setting_get("admission-control")
                .await
                .unwrap()
                .unwrap()
                .value,
            json!("root-b")
        );
        drop(copy);

        let accepted = SettingsDb::open_admitted(&target_a, budget(), a, WAIT, RETRY, None)
            .await
            .unwrap();
        accepted
            .setting_set("admission-control", &json!("released-a"))
            .await
            .unwrap();
        assert_eq!(version(&target_a), SCHEMA_VERSION);
        assert_eq!(
            accepted
                .setting_get("admission-control")
                .await
                .unwrap()
                .unwrap()
                .value,
            json!("released-a")
        );
    }

    #[tokio::test]
    async fn exclusive_root_refuses_before_migration_and_release_migrates_the_same_file() {
        let root = tempfile::tempdir().unwrap();
        let target = path(&root, "settings.db");
        {
            let db = Connection::open(target.as_std_path()).unwrap();
            db.execute_batch("CREATE TABLE admission_canary (value TEXT); INSERT INTO admission_canary VALUES ('unchanged')").unwrap();
        }
        assert_eq!(version(&target), 0);
        let before = std::fs::read(&target).unwrap();
        let admission = RootAdmission::open(root.path()).unwrap();
        let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
        assert_busy(
            SettingsDb::open_admitted(&target, budget(), admission.clone(), WAIT, RETRY, None)
                .await,
        );
        assert_eq!(
            std::fs::read(&target).unwrap(),
            before,
            "a refused open cannot migrate"
        );
        assert_eq!(version(&target), 0);
        drop(copy);

        let db = SettingsDb::open_admitted(&target, budget(), admission, WAIT, RETRY, None)
            .await
            .unwrap();
        assert_eq!(version(&target), SCHEMA_VERSION);
        assert!(db.setting_get("absent-control").await.unwrap().is_none());
        let inspect =
            Connection::open_with_flags(target.as_std_path(), OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let canary: String = inspect
            .query_row("SELECT value FROM admission_canary", [], |row| row.get(0))
            .unwrap();
        assert_eq!(canary, "unchanged");
    }

    #[tokio::test]
    async fn accepted_open_finishes_timeout_setup_and_migrations_behind_a_closed_turnstile() {
        let root = tempfile::tempdir().unwrap();
        let admission = RootAdmission::open(root.path()).unwrap();
        let accepted = admission.operation(WAIT, RETRY).await.unwrap();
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

        let target = path(&root, "settings.db");
        let opened = tokio::time::timeout(
            PATIENCE,
            SettingsDb::open_admitted(
                &target,
                budget(),
                admission.clone(),
                WAIT,
                RETRY,
                Some(&accepted),
            ),
        )
        .await
        .expect("accepted work must not reacquire the turnstile")
        .unwrap();
        assert_eq!(version(&target), SCHEMA_VERSION);
        drop(turn);
        assert!(matches!(
            admission.exclusive_copy(WAIT, RETRY).await,
            Err(AdmissionError::Busy)
        ));
        drop(accepted);

        // An idle handle cannot keep the copy out; a new turn cannot enter the copy.
        let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
        let refused = opened.setting_set("forbidden", &json!(true)).await;
        assert!(
            matches!(refused, Err(SettingsError::Admission(AdmissionError::Busy))),
            "expected typed admission Busy for a new turn during exclusive copy, got {refused:?}"
        );
        drop(copy);
        assert!(opened.setting_get("forbidden").await.unwrap().is_none());
        opened.setting_set("accepted", &json!(true)).await.unwrap();
    }

    #[tokio::test]
    async fn accepted_outer_bootstrap_permit_covers_settings_layer_read_not_only_open() {
        let root = tempfile::tempdir().unwrap();
        let target = path(&root, "settings.db");
        let seed = SettingsDb::open(&target).await.unwrap();
        seed.setting_set(
            "storage.write",
            &json!({
                "busy_timeout_ms": 0, "max_attempts": 3,
                "base_backoff_ms": 1, "max_backoff_ms": 2,
            }),
        )
        .await
        .unwrap();
        drop(seed);
        let admission = RootAdmission::open(root.path()).unwrap();
        let outer = admission.operation(WAIT, RETRY).await.unwrap();
        let db = SettingsDb::open_admitted(
            &target,
            budget(),
            admission.clone(),
            WAIT,
            RETRY,
            Some(&outer),
        )
        .await
        .unwrap();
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

        let result = tokio::time::timeout(PATIENCE, db.declared_layer_admitted(&outer)).await;
        drop(turn);
        drop(db);
        assert!(matches!(
            admission.exclusive_copy(WAIT, RETRY).await,
            Err(AdmissionError::Busy)
        ));
        drop(outer);
        let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
        drop(copy);

        let layer = result
            .expect("the accepted outer operation must not wait on the turnstile")
            .expect("settings layer reads belong to the accepted bootstrap operation");
        let mut cascade = Cascade::new();
        cascade.push(layer);
        assert_eq!(
            cascade
                .resolve::<u32>("storage.write.max_attempts")
                .unwrap()
                .value,
            3
        );
    }

    #[tokio::test]
    async fn scoped_layer_reads_reject_foreign_tokens_and_leave_the_idle_handle_unpinned() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let admission = RootAdmission::open(root.path()).unwrap();
        let target = path(&root, "settings.db");
        let db = SettingsDb::open_admitted(&target, budget(), admission.clone(), WAIT, RETRY, None)
            .await
            .unwrap();
        let declared = json!({
            "busy_timeout_ms": 0, "max_attempts": 3,
            "base_backoff_ms": 1, "max_backoff_ms": 2,
        });
        db.setting_set("storage.write", &declared).await.unwrap();
        let foreign = RootAdmission::open(other.path())
            .unwrap()
            .operation(WAIT, RETRY)
            .await
            .unwrap();
        assert!(matches!(
            db.declared_layer_admitted(&foreign).await,
            Err(SettingsError::Admission(AdmissionError::WrongRoot))
        ));
        assert!(matches!(
            db.declared_layer_leaving_out_unreadable_admitted(&foreign)
                .await,
            Err(SettingsError::Admission(AdmissionError::WrongRoot))
        ));

        let accepted = admission.operation(WAIT, RETRY).await.unwrap();
        let turn = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.path().join(".hylla-admission-turn.lock"))
            .unwrap();
        turn.try_lock().unwrap();
        assert!(matches!(
            db.declared_layer().await,
            Err(SettingsError::Admission(AdmissionError::Busy))
        ));
        let (layer, unreadable) = tokio::time::timeout(
            PATIENCE,
            db.declared_layer_leaving_out_unreadable_admitted(&accepted),
        )
        .await
        .expect("the tolerant read must reuse accepted admission")
        .unwrap();
        assert!(unreadable.is_empty());
        let mut cascade = Cascade::new();
        cascade.push(layer);
        assert_eq!(
            cascade
                .resolve::<u32>("storage.write.max_attempts")
                .unwrap()
                .value,
            3
        );
        drop(turn);
        drop(accepted);
        let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
        assert!(matches!(
            db.declared_layer_leaving_out_unreadable().await,
            Err(SettingsError::Admission(AdmissionError::Busy))
        ));
        drop(copy);
        assert_eq!(
            db.setting_get("storage.write")
                .await
                .unwrap()
                .unwrap()
                .value,
            declared
        );
    }

    #[tokio::test]
    async fn cancelling_an_open_waiting_for_admission_never_creates_the_database() {
        let root = tempfile::tempdir().unwrap();
        let admission = RootAdmission::open(root.path()).unwrap();
        let target = path(&root, "cancelled.db");
        let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
        let mut opening = Box::pin(SettingsDb::open_admitted(
            &target,
            budget(),
            admission.clone(),
            PATIENCE,
            RETRY,
            None,
        ));
        assert!(
            std::future::poll_fn(|cx| {
                std::task::Poll::Ready(std::future::Future::poll(opening.as_mut(), cx).is_pending())
            })
            .await
        );
        drop(opening);
        assert!(!target.exists());
        drop(copy);
        let opened = SettingsDb::open_admitted(&target, budget(), admission, WAIT, RETRY, None)
            .await
            .unwrap();
        opened.setting_set("control", &json!(true)).await.unwrap();
    }

    #[tokio::test]
    async fn sql_open_exhaustion_keeps_its_typed_budget_and_releases_root_admission() {
        let root = tempfile::tempdir().unwrap();
        let target = path(&root, "settings.db");
        drop(SettingsDb::open(&target).await.unwrap());
        let holder = Connection::open(target.as_std_path()).unwrap();
        // Every open leaves settings.db in WAL, where an EXCLUSIVE writer refuses
        // no reader, so the open would not meet the lock this test spends its
        // budget on. The rollback journal brings that refusal back.
        let mode: String = holder
            .query_row("PRAGMA journal_mode=DELETE", (), |row| row.get(0))
            .unwrap();
        assert_eq!(mode, "delete");
        holder.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let admission = RootAdmission::open(root.path()).unwrap();
        let refused = tokio::time::timeout(
            PATIENCE,
            SettingsDb::open_admitted(&target, budget(), admission.clone(), WAIT, RETRY, None),
        )
        .await
        .expect("SQL contention must spend its declared budget, not hang");
        assert!(matches!(
            refused,
            Err(SettingsError::OpenLockContended { attempts: 3, .. })
        ));
        let copy = admission.exclusive_copy(WAIT, RETRY).await.unwrap();
        drop(copy);
        holder.execute_batch("ROLLBACK").unwrap();
        let accepted = SettingsDb::open_admitted(&target, budget(), admission, WAIT, RETRY, None)
            .await
            .unwrap();
        accepted
            .setting_set("after-contention", &json!(true))
            .await
            .unwrap();
    }
}

#[tokio::test]
async fn wrong_root_token_is_a_typed_domain_error_before_creation_not_sql_contention() {
    let root = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let admission = RootAdmission::open(root.path()).unwrap();
    let wrong = RootAdmission::open(other.path())
        .unwrap()
        .operation(WAIT, RETRY)
        .await
        .unwrap();
    let target = path(&root, "settings.db");
    let refused = SettingsDb::open_admitted(
        &target,
        budget(),
        admission.clone(),
        WAIT,
        RETRY,
        Some(&wrong),
    )
    .await;
    match refused {
        Err(error @ SettingsError::Admission(_)) => {
            let source = std::error::Error::source(&error).expect("preserve admission source");
            assert!(matches!(
                source.downcast_ref::<AdmissionError>(),
                Some(AdmissionError::WrongRoot)
            ));
        }
        Err(other) => panic!("expected typed wrong-root, got {other:?}"),
        Ok(_) => panic!("wrong-root token was accepted"),
    }
    assert!(!target.exists());
    drop(wrong);
    let accepted = admission.operation(WAIT, RETRY).await.unwrap();
    SettingsDb::open_admitted(&target, budget(), admission, WAIT, RETRY, Some(&accepted))
        .await
        .unwrap();
    assert_eq!(version(&target), SCHEMA_VERSION);
}
