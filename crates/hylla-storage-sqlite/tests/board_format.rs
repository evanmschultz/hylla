//! The board-file format marker at the adapter: which stamps each role
//! accepts, what a Compact file gets at open, and that a Legacy file opens
//! exactly as before. Real files, raw reads of what SQLite stored.

use std::path::Path;

use hylla_model::{ArtifactRef, NodeIdBuilder, Scope, SearchQuery, Snapshot};
use hylla_storage::{BoardFormat, Storage, StorageError, WORK_FORMAT_COMPACT};
use hylla_storage_sqlite::schema::CORPUS_SCHEMA_VERSION;
use hylla_storage_sqlite::{SqliteError, SqliteStorage, StoreRole, WorkNoticeRow, WriteContention};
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
/// and a second open changes nothing; no Legacy file, at any stamp in either
/// role, is ever given it.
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

    for found in 0..=CORPUS_SCHEMA_VERSION {
        for role in [StoreRole::Corpus, StoreRole::Work] {
            let dir = tempfile::tempdir().expect("dir");
            let path = dir.path().join("legacy.db");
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
            drop(store);
            assert_eq!(notice_objects(&path), Vec::new(), "{role:?} at {found}");
        }
    }
}

fn holds_change_lines_index(path: &Path) -> bool {
    master(path)
        .iter()
        .any(|(kind, name, _)| kind == "index" && name == "idx_work_change_lines")
}

/// The index of board-change lines is a Compact file's alone. A Legacy work
/// file, after its full schema step and after a second open, holds none, and
/// its search by meaning reads the comments' rows instead.
#[tokio::test]
async fn only_a_compact_board_file_holds_the_change_lines_index() {
    let dir = tempfile::tempdir().expect("dir");
    let compact = dir.path().join("compact.db");
    drop(compact_store(&compact).await);
    assert!(
        holds_change_lines_index(&compact),
        "a Compact file holds it"
    );

    let legacy = dir.path().join("legacy.db");
    for open_number in ["first", "second"] {
        let store = open(&legacy, StoreRole::Work).await;
        Storage::ensure_schema(&store).await.expect("schema");
        Storage::ensure_work_receipt_schema(&store)
            .await
            .expect("work schema");
        assert_eq!(store.board_format(), Some(BoardFormat::Legacy));
        drop(store);
        assert!(
            !holds_change_lines_index(&legacy),
            "a Legacy file after its {open_number} open"
        );
    }
}

/// A Compact file made before the index of board-change lines existed gains it at its
/// next open, built from the rows it already holds, and the read then names the lines.
#[tokio::test]
async fn a_compact_file_made_before_the_change_lines_index_gains_it_at_its_next_open() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("work.db");
    drop(compact_store(&path).await);
    let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
    let id = |name: &str| {
        NodeIdBuilder::new(&artifact)
            .segment("comment")
            .segment(name)
            .build()
    };
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch(&format!(
            "DROP INDEX idx_work_change_lines;
             INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,content) VALUES
             ('artifact','hylla.work','main','{}','work.comment','n',1000000,'{{\"change\":{{\"action\":\"pinned\"}}}}'),
             ('artifact','hylla.work','main','{}','work.comment','n',1000000,'{{\"body\":\"words\"}}');",
            id("line"),
            id("said")
        ))
        .expect("a file from before the index");
    assert!(!holds_change_lines_index(&path), "the older file");

    let store = open(&path, StoreRole::Work).await;
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    assert!(holds_change_lines_index(&path), "gained at the open");
    let at = Snapshot::committed(1).expect("pin");
    let lines = store
        .work_change_lines_among_at(&scope(), &[id("said"), id("line")], at)
        .await
        .expect("the lines");
    assert_eq!(lines, Some(vec![id("line")]));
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
