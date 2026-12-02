//! The corpus file every CLI command opens (ingest, search, `hylla serve`)
//! leaves its opener in write-ahead-log mode, a new file and one an older build
//! left in the rollback journal alike: the app and every agent's server share
//! it read-write, and in the rollback journal one long read stalls every write.
//! Real files through the CLI's one corpus opener.

use camino::Utf8PathBuf;
use hylla_cli::cmd::common::open_corpus_storage_at_dim;
use hylla_config::{PathProvenance, ResolvedPath};
use hylla_storage_sqlite::{VectorIndexDeclaration, WriteContention};
use hylla_test_support::lock::shipped_lock_policy;

fn journal_mode(path: &Utf8PathBuf) -> String {
    rusqlite::Connection::open(path.as_std_path())
        .expect("raw")
        .query_row("PRAGMA journal_mode", (), |row| row.get(0))
        .expect("journal mode")
}

async fn open(corpus: &ResolvedPath) {
    drop(
        open_corpus_storage_at_dim(
            corpus,
            None,
            WriteContention::from(shipped_lock_policy()),
            VectorIndexDeclaration::Exact,
        )
        .await
        .expect("open the corpus"),
    );
}

#[tokio::test]
async fn the_cli_corpus_opener_leaves_the_file_in_write_ahead_log_mode() {
    let dir = tempfile::tempdir().expect("dir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("data/hylla.db")).expect("utf8");
    let corpus = ResolvedPath {
        path: path.clone(),
        provenance: PathProvenance::GivenRoot,
    };

    open(&corpus).await;
    assert_eq!(journal_mode(&path), "wal", "a new file");

    let mode: String = rusqlite::Connection::open(path.as_std_path())
        .expect("raw")
        .query_row("PRAGMA journal_mode = DELETE", (), |row| row.get(0))
        .expect("back to the rollback journal");
    assert_eq!(mode, "delete");
    open(&corpus).await;
    assert_eq!(journal_mode(&path), "wal", "a file in the rollback journal");
}
