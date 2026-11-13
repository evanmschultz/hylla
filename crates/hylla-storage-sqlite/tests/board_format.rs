//! The board-file format marker at the adapter: which stamps each role
//! accepts, what a Compact file gets at open, and that a Legacy file opens
//! exactly as before. Real files, raw reads of what SQLite stored.

use std::path::Path;

use hylla_model::{ArtifactRef, Scope, SearchQuery, Snapshot};
use hylla_storage::{BoardFormat, Storage, StorageError, WORK_FORMAT_COMPACT};
use hylla_storage_sqlite::schema::CORPUS_SCHEMA_VERSION;
use hylla_storage_sqlite::{SqliteError, SqliteStorage, StoreRole, WriteContention};
use hylla_test_support::board_format::create_compact_at;

async fn open(path: &Path, role: StoreRole) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path, role)
        .await
        .expect("open store");
    store
        .configure_write_contention(WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"))
        .await
        .expect("declare contention");
    store
}

/// Every schema object as SQLite stored it, in one stable order.
fn master(path: &Path) -> Vec<(String, String, Option<String>)> {
    let conn = rusqlite::Connection::open(path).expect("raw");
    let mut stmt = conn
        .prepare("SELECT type, name, sql FROM sqlite_master ORDER BY type, name")
        .expect("prepare");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn stamp(path: &Path) -> i64 {
    rusqlite::Connection::open(path)
        .expect("raw")
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("user_version")
}

fn set_stamp(path: &Path, version: i64) {
    rusqlite::Connection::open(path)
        .expect("raw")
        .execute_batch(&format!("PRAGMA user_version = {version}"))
        .expect("stamp");
}

/// The Legacy objects a Compact file must never be given: the keyword index
/// and its triggers, and the receipt and addressed projections.
fn legacy_objects(path: &Path) -> Vec<String> {
    master(path)
        .into_iter()
        .map(|(_, name, _)| name)
        .filter(|name| {
            name.starts_with("nodes_fts")
                || name.starts_with("work_receipt_")
                || name.starts_with("work_addressed_")
                || name == "idx_work_receipt_recipient"
                || name == "idx_work_addressed_recipient"
        })
        .collect()
}

fn scope() -> Scope {
    Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("scope"))
}

#[tokio::test]
async fn a_compact_board_file_opens_compact_keeps_its_stamp_and_gets_no_legacy_objects() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    create_compact_at(&path).expect("compact file");

    let store = open(&path, StoreRole::Work).await;
    assert_eq!(store.board_format(), None, "unread before the schema open");
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    store.ensure_search_schema().await.expect("search door");
    assert_eq!(store.board_format(), Some(BoardFormat::Compact));
    assert_eq!(
        Storage::board_format(&store),
        Some(BoardFormat::Compact),
        "the port reports what the adapter found"
    );
    assert_eq!(stamp(&path), WORK_FORMAT_COMPACT);
    assert_eq!(legacy_objects(&path), Vec::<String>::new());
    assert!(
        master(&path).iter().any(|(_, name, _)| name == "nodes"),
        "the graph tables are made"
    );

    // Each Legacy projection door answers as a store without one.
    assert!(matches!(
        Storage::work_receipt_projection_state(&store, &scope()).await,
        Err(StorageError::WorkReceiptProjectionUnsupported)
    ));
    assert!(matches!(
        Storage::work_addressed_projection_state(&store, &scope()).await,
        Err(StorageError::WorkReceiptProjectionUnsupported)
    ));
    // Keyword search answers from the Compact file's own index.
    assert!(
        master(&path)
            .iter()
            .any(|(_, name, _)| name == "board_text"),
        "the Compact keyword index is made"
    );
    let empty = store
        .search(SearchQuery {
            query: "anything".into(),
            ..SearchQuery::default()
        })
        .await
        .expect("keyword search on Compact");
    assert!(empty.items.is_empty());
    assert_eq!(
        store
            .keyword_prefix_ids(&scope(), "any", Snapshot::new(0))
            .await
            .expect("prefix search on Compact"),
        Vec::new()
    );
    drop(store);

    // A second open changes nothing.
    let before = master(&path);
    let again = open(&path, StoreRole::Work).await;
    Storage::ensure_schema(&again).await.expect("reopen");
    Storage::ensure_work_receipt_schema(&again)
        .await
        .expect("work schema");
    assert_eq!(master(&path), before);
    assert_eq!(stamp(&path), WORK_FORMAT_COMPACT);

    // A raw second handle learns the format from the stamp without writing.
    let raw = open(&path, StoreRole::Work).await;
    assert_eq!(
        raw.load_board_format().await.expect("load"),
        BoardFormat::Compact
    );
    assert_eq!(raw.board_format(), Some(BoardFormat::Compact));
}

#[tokio::test]
async fn a_corpus_open_of_a_compact_file_is_refused_before_any_ddl() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hylla.db");
    create_compact_at(&path).expect("compact file");
    let bytes = std::fs::read(&path).expect("bytes");

    let store = SqliteStorage::open_local(&path).await.expect("open");
    assert_eq!(store.role(), StoreRole::Corpus);
    let refused = Storage::ensure_schema(&store).await;
    assert!(
        matches!(
            refused,
            Err(StorageError::SchemaTooNew { found, supported })
                if found == WORK_FORMAT_COMPACT && supported == CORPUS_SCHEMA_VERSION
        ),
        "{refused:?}"
    );
    assert!(matches!(
        store.schema_version().await,
        Err(SqliteError::SchemaTooNew { .. })
    ));
    assert!(matches!(
        store.ensure_search_schema().await,
        Err(SqliteError::SchemaTooNew { .. })
    ));
    assert_eq!(store.board_format(), None);
    drop(store);
    assert_eq!(
        std::fs::read(&path).expect("bytes"),
        bytes,
        "file unchanged"
    );
}

#[tokio::test]
async fn a_work_open_refuses_every_other_stamp_above_the_corpus_version() {
    for found in [
        CORPUS_SCHEMA_VERSION + 1,
        WORK_FORMAT_COMPACT - 1,
        WORK_FORMAT_COMPACT + 1,
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        set_stamp(&path, found);
        let bytes = std::fs::read(&path).expect("bytes");
        let store = open(&path, StoreRole::Work).await;
        let refused = Storage::ensure_schema(&store).await;
        assert!(
            matches!(refused, Err(StorageError::SchemaTooNew { found: f, .. }) if f == found),
            "{found}: {refused:?}"
        );
        drop(store);
        assert_eq!(master(&path), Vec::new(), "{found}: no DDL");
        assert_eq!(
            std::fs::read(&path).expect("bytes"),
            bytes,
            "{found}: file unchanged"
        );
    }
}

/// A board file at each Legacy stamp opens Legacy in the work role, ends at
/// the corpus version, and holds exactly the schema the role-free path gives.
#[tokio::test]
async fn a_legacy_board_file_opens_exactly_as_the_corpus_path_opens_it() {
    for found in 0..=CORPUS_SCHEMA_VERSION {
        let dir = tempfile::tempdir().expect("dir");
        let mut shapes = Vec::new();
        for role in [StoreRole::Corpus, StoreRole::Work] {
            let path = dir.path().join(format!("{role:?}.db"));
            let first = open(&path, role).await;
            Storage::ensure_schema(&first).await.expect("first open");
            Storage::ensure_work_receipt_schema(&first)
                .await
                .expect("work schema");
            drop(first);
            set_stamp(&path, found);
            let store = open(&path, role).await;
            Storage::ensure_schema(&store).await.expect("reopen");
            Storage::ensure_work_receipt_schema(&store)
                .await
                .expect("work schema");
            assert_eq!(store.board_format(), Some(BoardFormat::Legacy));
            assert_eq!(stamp(&path), CORPUS_SCHEMA_VERSION, "{role:?} at {found}");
            assert!(
                !legacy_objects(&path).is_empty(),
                "a Legacy file keeps its index and projections"
            );
            shapes.push(master(&path));
        }
        assert_eq!(shapes[0], shapes[1], "stamp {found}");
    }
}

#[tokio::test]
async fn a_corpus_file_reports_legacy_and_stays_at_the_corpus_version() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("hylla.db");
    let store = SqliteStorage::open_local(&path).await.expect("open");
    Storage::ensure_schema(&store).await.expect("schema");
    assert_eq!(store.board_format(), Some(BoardFormat::Legacy));
    assert_eq!(
        store.schema_version().await.expect("version"),
        CORPUS_SCHEMA_VERSION
    );
    assert_eq!(stamp(&path), CORPUS_SCHEMA_VERSION);
}
