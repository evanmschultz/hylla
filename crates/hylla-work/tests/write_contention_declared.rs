//! Opening the work graph resolves the storage write-contention policy through
//! hylla-config: undeclared refuses naming the key before any file exists, and
//! a declaration reaches the store verbatim.

use camino::Utf8PathBuf;
use hylla_config::storage_write::BUSY_TIMEOUT_MS_KEY;
use hylla_config::{Cascade, ConfigError, Layer, STORAGE_WRITE_DEFAULTS_TOML};
use hylla_storage_sqlite::WriteContention;
use hylla_work::{WorkError, WorkGraph, open_sqlite_at};

fn db_path(tmp: &tempfile::TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(tmp.path().join("work.db")).expect("utf8 path")
}

#[tokio::test]
async fn an_undeclared_contention_policy_refuses_naming_the_key() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = db_path(&tmp);

    let err = match WorkGraph::open_at(&path, &Cascade::new()).await {
        Ok(_) => panic!("an undeclared contention policy must refuse the open"),
        Err(err) => err,
    };
    assert!(
        matches!(&err, WorkError::Config(ConfigError::MissingKey(key)) if key == BUSY_TIMEOUT_MS_KEY),
        "expected MissingKey({BUSY_TIMEOUT_MS_KEY}), got {err:?}"
    );
    assert!(
        err.to_string().contains(BUSY_TIMEOUT_MS_KEY),
        "the refusal must name the key: {err}"
    );
    assert!(!path.exists(), "a refused open must not create work.db");
}

#[tokio::test]
async fn a_declared_contention_policy_reaches_the_store() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    cascade.push(
        Layer::defaults(
            &STORAGE_WRITE_DEFAULTS_TOML.replace("max_attempts = 8", "max_attempts = 3"),
        )
        .expect("definition"),
    );

    // `open_at` opens its adapter through `open_sqlite_at` and then erases it
    // behind the port, so the policy is observable only at that constructor.
    let storage = open_sqlite_at(&db_path(&tmp), &cascade)
        .await
        .expect("open work storage");
    assert_eq!(
        storage.write_contention(),
        Some(WriteContention::from_millis(5000, 3, 10, 500).expect("valid policy"))
    );
    WorkGraph::open_at(&db_path(&tmp), &cascade)
        .await
        .expect("open work graph");
}
