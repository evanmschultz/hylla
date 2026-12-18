//! The board-file format marker at the adapter: which stamps each role
//! accepts, what a Compact file gets at open, and that a Legacy file opens
//! exactly as before. Real files, raw reads of what SQLite stored.

use std::path::Path;

use hylla_model::{ArtifactRef, Scope, SearchQuery, Snapshot};
use hylla_storage::{BoardFormat, Storage, StorageError, WORK_FORMAT_COMPACT, WORK_FORMAT_LEAN};
use hylla_storage_sqlite::schema::CORPUS_SCHEMA_VERSION;
use hylla_storage_sqlite::{SqliteError, SqliteStorage, StoreRole, WorkNoticeRow, WriteContention};
use hylla_test_support::board_format::{
    BoardFileError, create_compact_at, create_lean_at, prepare_board_file,
};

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

type Maker = fn(&Path) -> Result<(), BoardFileError>;

/// A Compact and a Lean file are each refused by the corpus role at every
/// door that reads the stamp, before any DDL.
#[tokio::test]
async fn a_corpus_open_of_a_compact_or_lean_file_is_refused_before_any_ddl() {
    let cases: [(&str, Maker, i64); 2] = [
        ("compact", create_compact_at, WORK_FORMAT_COMPACT),
        ("lean", create_lean_at, WORK_FORMAT_LEAN),
    ];
    for (name, make, made) in cases {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("hylla.db");
        make(&path).expect("board file");
        let bytes = std::fs::read(&path).expect("bytes");

        let store = SqliteStorage::open_local(&path).await.expect("open");
        assert_eq!(store.role(), StoreRole::Corpus);
        let refused = Storage::ensure_schema(&store).await;
        assert!(
            matches!(
                refused,
                Err(StorageError::SchemaTooNew { found, supported })
                    if found == made && supported == CORPUS_SCHEMA_VERSION
            ),
            "{name}: {refused:?}"
        );
        assert!(
            matches!(
                store.schema_version().await,
                Err(SqliteError::SchemaTooNew { .. })
            ),
            "{name}"
        );
        assert!(
            matches!(
                store.ensure_search_schema().await,
                Err(SqliteError::SchemaTooNew { .. })
            ),
            "{name}"
        );
        assert!(
            matches!(
                store.load_board_format().await,
                Err(SqliteError::SchemaTooNew { .. })
            ),
            "{name}"
        );
        assert_eq!(store.board_format(), None, "{name}");
        drop(store);
        assert_eq!(
            std::fs::read(&path).expect("bytes"),
            bytes,
            "{name}: file unchanged"
        );
    }
}

#[tokio::test]
async fn a_work_open_refuses_every_other_stamp_above_the_corpus_version() {
    for found in [
        CORPUS_SCHEMA_VERSION + 1,
        WORK_FORMAT_COMPACT - 1,
        WORK_FORMAT_LEAN + 1,
        i64::from(i32::MAX),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        set_stamp(&path, found);
        let bytes = std::fs::read(&path).expect("bytes");
        let store = open(&path, StoreRole::Work).await;
        let refused = Storage::ensure_schema(&store).await;
        assert!(
            matches!(refused, Err(StorageError::SchemaTooNew { found: f, supported })
                if f == found && supported == WORK_FORMAT_LEAN),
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

/// First open and reopen keep the current stamp. Only the corpus has endpoint
/// columns, their indexes and the incident-edge deletion trigger.
#[tokio::test]
async fn a_legacy_board_file_opens_exactly_as_the_corpus_path_opens_it() {
    let dir = tempfile::tempdir().expect("dir");
    for role in [StoreRole::Corpus, StoreRole::Work] {
        let path = dir.path().join(format!("{role:?}.db"));
        let first = open(&path, role).await;
        Storage::ensure_schema(&first).await.expect("first open");
        Storage::ensure_work_receipt_schema(&first)
            .await
            .expect("work schema");
        drop(first);
        let store = open(&path, role).await;
        Storage::ensure_schema(&store).await.expect("reopen");
        Storage::ensure_work_receipt_schema(&store)
            .await
            .expect("work schema");
        assert_eq!(store.board_format(), Some(BoardFormat::Legacy));
        assert_eq!(stamp(&path), CORPUS_SCHEMA_VERSION, "{role:?}");
        assert!(
            !legacy_objects(&path).is_empty(),
            "a Legacy file keeps its index and projections"
        );
    }
    // Plain DDL also fails if the board already has one of the corpus-only objects.
    let board_path = dir.path().join(format!("{:?}.db", StoreRole::Work));
    // Before endpoint rows, stamp-4 corpus and Legacy board files shared this schema.
    let previous = dir.path().join("previous-corpus.db");
    rusqlite::Connection::open(&board_path)
        .expect("legacy fixture")
        .execute("VACUUM INTO ?1", [previous.to_str().unwrap()])
        .expect("copy the complete pre-endpoint schema");
    assert_eq!(stamp(&previous), 4);
    assert_eq!(master(&previous), master(&board_path));
    let reopened = open(&previous, StoreRole::Corpus).await;
    Storage::ensure_schema(&reopened)
        .await
        .expect("open stamp-4 corpus");
    drop(reopened);
    rusqlite::Connection::open(&board_path)
        .expect("fixture")
        .execute_batch(
            "ALTER TABLE edges ADD COLUMN from_row TEXT;
             ALTER TABLE edges ADD COLUMN to_row TEXT;
             CREATE INDEX idx_edges_to_row ON edges(to_row);
             CREATE INDEX idx_edges_from_row ON edges(from_row);
             CREATE TRIGGER nodes_delete_incident_edges AFTER DELETE ON nodes BEGIN
    DELETE FROM edges WHERE from_row = OLD.uuid OR to_row = OLD.uuid;
END;",
        )
        .expect("the legacy board must lack all corpus-only endpoint objects");
    let corpus_path = dir.path().join(format!("{:?}.db", StoreRole::Corpus));
    // Fresh and upgraded corpora have identical DDL. Only the corpus gets
    // the guard indexes and HEAD projection in addition to the endpoints.
    let mut corpus = master(&corpus_path);
    assert_eq!(master(&previous), corpus);
    let board = master(&board_path);
    for name in [
        "idx_edges_guard_members",
        "idx_edges_guard_aliases",
        "idx_edges_guard_children",
        "idx_nodes_head_scope",
        "idx_nodes_head_global",
        "idx_edges_head_scope",
        "idx_edges_head_global",
        "idx_edges_head_from",
        "idx_edges_head_to",
        "corpus_head_counts",
        "sqlite_autoindex_corpus_head_counts_1",
        "head_total_INSERT",
        "head_total_UPDATE",
        "head_nodes_INSERT",
        "head_nodes_DELETE",
        "head_nodes_update_OLD",
        "head_nodes_update_NEW",
        "head_edges_INSERT",
        "head_edges_DELETE",
        "head_edges_update_OLD",
        "head_edges_update_NEW",
    ] {
        let at = corpus
            .iter()
            .position(|(_, n, _)| n == name)
            .unwrap_or_else(|| panic!("missing {name}"));
        corpus.remove(at);
    }
    assert_eq!(corpus, board);
    assert_eq!(stamp(&previous), 4);
}

/// The bell's table exactly as SQLite keeps its definition: the `IF NOT
/// EXISTS` the DDL carries is not part of the stored text.
fn work_notices_sql() -> String {
    concat!(
        "CREATE TABLE work_notices (
            key         BLOB    NOT NULL PRIMARY KEY CHECK (length(key) = 16),
            uuid        TEXT    NOT NULL ",
        hylla_sqlite::uuid_v4_default!(),
        ",
            at          TEXT    NOT NULL,
            source      INTEGER NOT NULL CHECK (source IN (0, 1)),
            kind        INTEGER NOT NULL CHECK (kind BETWEEN 0 AND 5),
            agent       TEXT    NOT NULL,
            tab_id      INTEGER NOT NULL,
            leaf_id     INTEGER NOT NULL,
            session     INTEGER,
            shell_pid   INTEGER,
            title       TEXT,
            question_id TEXT,
            origin      TEXT,
            read        INTEGER NOT NULL CHECK (read IN (0, 1))
        ) WITHOUT ROWID"
    )
    .to_owned()
}

/// Every schema object that is the notices table or hangs off it.
fn notice_objects(path: &Path) -> Vec<(String, String, Option<String>)> {
    let conn = rusqlite::Connection::open(path).expect("raw");
    let mut stmt = conn
        .prepare(
            "SELECT type, name, sql FROM sqlite_master
             WHERE name LIKE 'work\\_notices%' ESCAPE '\\' OR tbl_name = 'work_notices'
             ORDER BY type, name",
        )
        .expect("prepare");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

async fn compact_store(path: &Path) -> SqliteStorage {
    create_compact_at(path).expect("compact file");
    let store = open(path, StoreRole::Work).await;
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    store
}

/// A Compact file is given the bell's table, with its key as its only index,
/// and a second open changes nothing; no Legacy file, in either role, is ever
/// given it.
#[tokio::test]
async fn a_compact_board_file_holds_work_notices_and_a_legacy_one_never_does() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    drop(compact_store(&path).await);
    assert_eq!(
        notice_objects(&path),
        vec![(
            "table".to_owned(),
            "work_notices".to_owned(),
            Some(work_notices_sql())
        )]
    );
    let before = master(&path);
    let again = open(&path, StoreRole::Work).await;
    Storage::ensure_schema(&again).await.expect("reopen");
    Storage::ensure_work_receipt_schema(&again)
        .await
        .expect("work schema");
    drop(again);
    assert_eq!(master(&path), before, "a second open changes nothing");

    for role in [StoreRole::Corpus, StoreRole::Work] {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("legacy.db");
        let first = open(&path, role).await;
        Storage::ensure_schema(&first).await.expect("first open");
        Storage::ensure_work_receipt_schema(&first)
            .await
            .expect("work schema");
        drop(first);
        let store = open(&path, role).await;
        Storage::ensure_schema(&store).await.expect("reopen");
        Storage::ensure_work_receipt_schema(&store)
            .await
            .expect("work schema");
        assert_eq!(store.board_format(), Some(BoardFormat::Legacy));
        drop(store);
        assert_eq!(notice_objects(&path), Vec::new(), "{role:?}");
    }
}

fn row(key: u8) -> WorkNoticeRow {
    WorkNoticeRow {
        key: [key; 16],
        uuid: format!("00000000-0000-4000-8000-0000000000{key:02x}"),
        at: "2026-11-12T10:00:00Z".to_owned(),
        source: 0,
        kind: 4,
        agent: "orchestrator".to_owned(),
        tab_id: 3,
        leaf_id: 7,
        session: Some(41),
        shell_pid: None,
        title: Some("Which lane?".to_owned()),
        question_id: Some("hylla.work@main/question/q1".to_owned()),
        origin: Some("page-a".to_owned()),
        read: false,
    }
}

/// The file's bytes once its write-ahead log is folded in, so a write still
/// in the log shows as a change.
fn settled_bytes(path: &Path) -> Vec<u8> {
    rusqlite::Connection::open(path)
        .expect("raw")
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
        .expect("checkpoint");
    std::fs::read(path).expect("bytes")
}

/// Each notice method refuses on a Legacy file, and on a store whose format
/// was never read, and leaves the file as it was.
#[tokio::test]
async fn the_notice_methods_refuse_on_a_legacy_file_and_write_nothing() {
    for role in [StoreRole::Corpus, StoreRole::Work] {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("legacy.db");
        let first = open(&path, role).await;
        Storage::ensure_schema(&first).await.expect("schema");
        Storage::ensure_work_receipt_schema(&first)
            .await
            .expect("work schema");
        drop(first);
        let bytes = settled_bytes(&path);

        let unread = open(&path, role).await;
        let legacy = open(&path, role).await;
        assert_eq!(
            legacy.load_board_format().await.expect("load"),
            BoardFormat::Legacy
        );
        for store in [&unread, &legacy] {
            let refused = [
                store.work_notice_insert(&row(1)).await.err(),
                store.work_notices_all().await.err(),
                store
                    .work_notices_mark_read(&[([1; 16], row(2).uuid)])
                    .await
                    .err(),
                store.work_notices_delete(&[[1; 16]]).await.err(),
            ];
            for (index, refused) in refused.into_iter().enumerate() {
                assert!(
                    matches!(refused, Some(SqliteError::WorkNoticesNeedCompact)),
                    "{role:?} method {index}: {refused:?}"
                );
            }
        }
        drop((unread, legacy));
        assert_eq!(settled_bytes(&path), bytes, "{role:?}: file unchanged");
    }
}

/// On a Compact file a key holds one row: a second insert of it is refused
/// and changes nothing; a read mark and a delete each say how many rows they
/// changed, and a key gone or already read counts none.
#[tokio::test]
async fn the_notice_methods_keep_one_row_a_key_on_a_compact_file() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    let store = compact_store(&path).await;
    store.work_notice_insert(&row(1)).await.expect("insert");
    let second = WorkNoticeRow {
        shell_pid: Some(9001),
        title: None,
        read: true,
        ..row(2)
    };
    store.work_notice_insert(&second).await.expect("insert");
    let clash = WorkNoticeRow {
        agent: "someone else".to_owned(),
        ..row(1)
    };
    assert!(matches!(
        store.work_notice_insert(&clash).await,
        Err(SqliteError::WorkNoticeExists)
    ));
    let mut all = store.work_notices_all().await.expect("all");
    all.sort_by_key(|row| row.key);
    assert_eq!(
        all,
        vec![row(1), second.clone()],
        "the first insert is kept"
    );

    let renewed = "00000000-0000-4000-8000-0000000000ff".to_owned();
    let marked = store
        .work_notices_mark_read(&[
            ([1; 16], renewed.clone()),
            ([2; 16], renewed.clone()),
            ([9; 16], renewed.clone()),
        ])
        .await
        .expect("mark");
    assert_eq!(marked, 1, "only the unread row is marked");
    let all = store.work_notices_all().await.expect("all");
    let one = all.iter().find(|row| row.key == [1; 16]).expect("kept");
    assert_eq!((one.read, one.uuid.as_str()), (true, renewed.as_str()));
    let two = all.iter().find(|row| row.key == [2; 16]).expect("kept");
    assert_eq!(two, &second, "a row already read keeps its version");

    assert_eq!(store.work_notices_mark_read(&[]).await.expect("none"), 0);
    assert_eq!(
        store
            .work_notices_delete(&[[1; 16], [9; 16]])
            .await
            .expect("delete"),
        1
    );
    assert_eq!(
        store.work_notices_delete(&[[1; 16]]).await.expect("again"),
        0
    );
    assert_eq!(store.work_notices_delete(&[]).await.expect("none"), 0);
    assert_eq!(store.work_notices_all().await.expect("all"), vec![second]);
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

/// Every table a Lean file holds after its open, less the stored parts of
/// the keyword index, which SQLite names after it.
const LEAN_TABLES: [&str; 12] = [
    "board_change",
    "board_clock",
    "board_embed_queue",
    "board_embed_state",
    "board_place",
    "board_text",
    "edges",
    "gone",
    "nodes",
    "work_change_floor",
    "work_notices",
    "work_receipts",
];

/// Every trigger a Lean file holds after its open: the keyword index's and
/// the embedding queue's on `nodes`, the receipt and floor guards, and the
/// write clock's guards. No Legacy snapshot or projection trigger.
const LEAN_TRIGGERS: [&str; 12] = [
    "board_clock_kept",
    "board_clock_never_falls",
    "board_clock_one_row",
    "board_embed_queue_ad",
    "board_embed_queue_ai",
    "board_embed_queue_au",
    "board_text_ad",
    "board_text_ai",
    "board_text_au",
    "work_change_floor_never_falls",
    "work_receipts_first_wins",
    "work_receipts_removed_raise_floor",
];

/// The tables only a Lean file has.
const LEAN_ONLY: [&str; 4] = ["board_change", "board_clock", "board_place", "gone"];

fn names_of(path: &Path, kind: &str) -> Vec<String> {
    master(path)
        .into_iter()
        .filter(|(t, name, _)| t == kind && !(t == "table" && name.starts_with("board_text_")))
        .map(|(_, name, _)| name)
        .collect()
}

fn columns(path: &Path, table: &str) -> Vec<String> {
    let conn = rusqlite::Connection::open(path).expect("raw");
    let mut stmt = conn
        .prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))
        .expect("prepare");
    stmt.query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn auto_vacuum(path: &Path) -> i64 {
    rusqlite::Connection::open(path)
        .expect("raw")
        .query_row("PRAGMA auto_vacuum", [], |row| row.get(0))
        .expect("auto_vacuum")
}

/// A Lean file opens as Lean in the work role: its stamp stays 101, it gets
/// exactly the Lean tables and triggers and no Legacy object, and a second
/// open changes nothing.
#[tokio::test]
async fn a_lean_board_file_opens_lean_keeps_its_stamp_and_gets_only_the_lean_tables() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    create_lean_at(&path).expect("lean file");

    let store = open(&path, StoreRole::Work).await;
    assert_eq!(store.board_format(), None, "unread before the schema open");
    Storage::ensure_schema(&store).await.expect("schema");
    assert_eq!(store.board_format(), Some(BoardFormat::Lean));
    assert_eq!(Storage::board_format(&store), Some(BoardFormat::Lean));
    assert_eq!(
        store.schema_version().await.expect("version"),
        WORK_FORMAT_LEAN
    );
    drop(store);
    assert_eq!(stamp(&path), WORK_FORMAT_LEAN);
    assert_eq!(auto_vacuum(&path), 2, "incremental, as made");
    assert_eq!(names_of(&path, "table"), LEAN_TABLES);
    assert_eq!(names_of(&path, "trigger"), LEAN_TRIGGERS);
    assert_eq!(legacy_objects(&path), Vec::<String>::new());
    let node_columns = columns(&path, "nodes");
    for column in ["row", "changed_seq", "maker", "snapshot_start", "content"] {
        assert!(
            node_columns.iter().any(|c| c == column),
            "nodes has {column}: {node_columns:?}"
        );
    }

    let before = master(&path);
    let again = open(&path, StoreRole::Work).await;
    Storage::ensure_schema(&again).await.expect("reopen");
    drop(again);
    assert_eq!(master(&path), before, "a second open changes nothing");
    assert_eq!(stamp(&path), WORK_FORMAT_LEAN);

    let raw = open(&path, StoreRole::Work).await;
    assert_eq!(
        raw.load_board_format().await.expect("load"),
        BoardFormat::Lean
    );
    assert_eq!(raw.board_format(), Some(BoardFormat::Lean));
}

#[tokio::test]
async fn pinned_file_reads_refuse_lean_without_preparing_legacy_indexes() {
    use futures::StreamExt;
    use hylla_model::{NodeQuery, SnapshotPredicate};

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    create_lean_at(&path).unwrap();
    let store = open(&path, StoreRole::Work).await;
    store.ensure_schema().await.unwrap();
    let query = NodeQuery {
        scope: Some(scope()),
        file_path: Some("lib.rs".into()),
        snapshot: Some(SnapshotPredicate::At(Snapshot::committed(1).unwrap())),
        ..Default::default()
    };
    for (name, outcome) in [
        (
            "nodes",
            door_outcome(store.nodes(query.clone()).next().await.unwrap()),
        ),
        (
            "ids",
            door_outcome(store.node_ids(query.clone()).next().await.unwrap()),
        ),
        (
            "graph",
            door_outcome(store.graph_nodes(query.clone()).next().await.unwrap()),
        ),
        (
            "page",
            door_outcome(
                store
                    .nodes_page(query, std::num::NonZeroU32::MIN, None)
                    .await,
            ),
        ),
    ] {
        assert_eq!(outcome, "not built for lean", "{name}");
    }
}

/// What one door of a Lean file came back with.
fn door_outcome<T>(result: Result<T, SqliteError>) -> String {
    match result {
        Ok(_) => "ok".to_owned(),
        Err(SqliteError::NotBuiltForLean { .. }) => "not built for lean".to_owned(),
        Err(error) => format!("{error:?}"),
    }
}

/// Every door that reads or sets up a board file's schema, on a Lean file
/// already opened: each answers as listed, none restamps the file, and none
/// adds or changes a schema object. A fresh handle runs each door, so no
/// door leans on another's format read.
#[tokio::test]
async fn no_door_restamps_a_lean_file_or_gives_it_a_legacy_object() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    create_lean_at(&path).expect("lean file");
    let first = open(&path, StoreRole::Work).await;
    Storage::ensure_schema(&first).await.expect("schema");
    drop(first);
    let opened = master(&path);

    let doors = [
        "ensure_schema",
        "ensure_work_receipt_schema",
        "ensure_search_schema",
        "ensure_vector_schema",
        "load_board_format",
        "schema_version",
    ];
    for door in doors {
        for warmed in [false, true] {
            let store = open(&path, StoreRole::Work).await;
            if warmed {
                store.load_board_format().await.expect("load");
            }
            let outcome = match door {
                "ensure_schema" => door_outcome(store.ensure_schema().await),
                "ensure_work_receipt_schema" => {
                    door_outcome(store.ensure_work_receipt_schema().await)
                }
                "ensure_search_schema" => door_outcome(store.ensure_search_schema().await),
                "ensure_vector_schema" => door_outcome(store.ensure_vector_schema().await),
                "load_board_format" => door_outcome(store.load_board_format().await),
                "schema_version" => door_outcome(store.schema_version().await),
                other => unreachable!("{other}"),
            };
            let want = match door {
                "ensure_work_receipt_schema" | "ensure_vector_schema" => "not built for lean",
                _ => "ok",
            };
            let case = format!("{door}, format read first: {warmed}");
            assert_eq!(outcome, want, "{case}");
            drop(store);
            assert_eq!(stamp(&path), WORK_FORMAT_LEAN, "{case}: the stamp is kept");
            assert_eq!(master(&path), opened, "{case}: no schema change");
        }
    }
}

/// A Legacy or Compact file's open makes no Lean table and keeps its stamp.
#[tokio::test]
async fn a_legacy_or_compact_open_makes_no_lean_table() {
    for (format, want) in [
        (BoardFormat::Legacy, CORPUS_SCHEMA_VERSION),
        (BoardFormat::Compact, WORK_FORMAT_COMPACT),
    ] {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        prepare_board_file(&path, format).expect("board file");
        let store = open(&path, StoreRole::Work).await;
        Storage::ensure_schema(&store).await.expect("schema");
        Storage::ensure_work_receipt_schema(&store)
            .await
            .expect("work schema");
        assert_eq!(store.board_format(), Some(format));
        drop(store);
        assert_eq!(stamp(&path), want, "{format}");
        let lean: Vec<String> = names_of(&path, "table")
            .into_iter()
            .filter(|name| LEAN_ONLY.contains(&name.as_str()))
            .collect();
        assert_eq!(lean, Vec::<String>::new(), "{format}");
        assert!(
            !columns(&path, "nodes").iter().any(|c| c == "changed_seq"),
            "{format}: no Lean column on nodes"
        );
    }
}

/// Every read that picks its path by the board format, on a Lean file opened
/// through the adapter: each is refused as not built for Lean, so a Lean file
/// is never read as a Legacy or Compact one.
#[tokio::test]
async fn every_read_that_picks_its_path_by_format_refuses_a_lean_file() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    create_lean_at(&path).expect("lean file");
    let store = open(&path, StoreRole::Work).await;
    Storage::ensure_schema(&store).await.expect("schema");
    assert_eq!(store.board_format(), Some(BoardFormat::Lean));

    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let ids = [hylla_model::NodeIdBuilder::new(&artifact)
        .segment("a")
        .build()];
    let readers = ["reader".to_owned()];
    let words = ["plan".to_owned()];
    let at = Snapshot::new(0);
    let reads = [
        "search",
        "keyword_prefix_ids",
        "keyword_terms_at",
        "keyword_hits_of",
        "keyword_terms_of",
        "work_entry_hits",
        "high_water",
        "latest_open_snapshot",
        "work_changes_since",
        "work_receipt_edges_at",
        "work_receipt_projection_state",
        "work_addressed_projection_state",
        "work_notices_all",
        "admit_work_embedding_job",
    ];
    let mut found = Vec::new();
    for read in reads {
        let outcome = match read {
            "search" => door_outcome(
                store
                    .search(SearchQuery {
                        query: "anything".into(),
                        ..SearchQuery::default()
                    })
                    .await,
            ),
            "keyword_prefix_ids" => {
                door_outcome(store.keyword_prefix_ids(&scope(), "any", at).await)
            }
            "keyword_terms_at" => door_outcome(
                store
                    .keyword_terms_at(&scope(), &words, Some("re"), at)
                    .await,
            ),
            "keyword_hits_of" => door_outcome(
                store
                    .keyword_hits_of(
                        SearchQuery {
                            query: "anything".into(),
                            ..SearchQuery::default()
                        },
                        &ids,
                    )
                    .await,
            ),
            "keyword_terms_of" => {
                door_outcome(store.keyword_terms_of(&scope(), &words, &ids, at).await)
            }
            "work_entry_hits" => door_outcome(
                store
                    .work_entry_hits(&scope(), &words, None, at, std::sync::Arc::default(), 10, 0)
                    .await,
            ),
            "high_water" => door_outcome(store.high_water(&scope()).await),
            "latest_open_snapshot" => match Storage::latest_open_snapshot(&store, &scope()).await {
                Err(hylla_storage::StorageError::NotBuiltForLean { .. }) => {
                    "not built for lean".into()
                }
                other => format!("{other:?}"),
            },
            "work_changes_since" => door_outcome(
                store
                    .work_changes_since(&scope(), &readers, at, std::num::NonZeroU32::MIN)
                    .await,
            ),
            "work_receipt_edges_at" => door_outcome(
                futures::TryStreamExt::try_collect::<Vec<_>>(store.work_receipt_edges_at(
                    &scope(),
                    &ids,
                    &readers,
                    at,
                ))
                .await,
            ),
            "work_receipt_projection_state" => {
                door_outcome(store.work_receipt_projection_state(&scope()).await)
            }
            "work_addressed_projection_state" => {
                door_outcome(store.work_addressed_projection_state(&scope()).await)
            }
            "work_notices_all" => door_outcome(store.work_notices_all().await),
            "admit_work_embedding_job" => door_outcome(
                store
                    .admit_work_embedding_job(
                        &artifact,
                        &hylla_storage::WorkEmbeddingDeclarationId::parse("a".repeat(64))
                            .expect("declaration"),
                    )
                    .await,
            ),
            other => unreachable!("{other}"),
        };
        found.push((read, outcome));
    }
    let want: Vec<(&str, String)> = reads
        .iter()
        .map(|read| (*read, "not built for lean".to_owned()))
        .collect();
    assert_eq!(found, want);
    drop(store);
    assert_eq!(stamp(&path), WORK_FORMAT_LEAN, "the stamp is kept");
}
