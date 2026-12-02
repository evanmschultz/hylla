//! The Compact board file's keyword index at the adapter: the bundled SQLite
//! runs it, a search answers from it at HEAD and at a pin no close has passed,
//! refuses what it cannot answer, and a Legacy or corpus file never holds it.
//! Real files, raw reads of what SQLite stored.

use std::path::Path;

use hylla_model::{ArtifactRef, Node, Scope, SearchQuery, Snapshot, SnapshotPredicate};
use hylla_storage::Storage;
use hylla_storage_sqlite::{SqliteError, SqliteStorage, StoreRole};
use hylla_test_support::board_format::create_compact_at;
use hylla_test_support::fixtures::{make_changeset, make_node};

fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

fn scope() -> Scope {
    Scope::Artifact(artifact())
}

async fn open(path: &Path, role: StoreRole) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path, role)
        .await
        .expect("open store");
    Storage::ensure_schema(&store).await.expect("schema");
    store
}

async fn compact(dir: &tempfile::TempDir) -> (SqliteStorage, std::path::PathBuf) {
    let path = dir.path().join("work.db");
    create_compact_at(&path).expect("compact file");
    (open(&path, StoreRole::Work).await, path)
}

/// A card row as the board writes one, open at committed write `write`.
fn card(key: &str, write: i64, body: &str) -> Node {
    let mut node = make_node(&artifact(), key, Snapshot::SCALE * write);
    node.core.kind = "work.card".into();
    node.core.content = Some(
        serde_json::json!({
            "uuid": "00000000-0000-4000-8000-000000000000",
            "author": "writer",
            "title": "a heading",
            "body": body,
            "column": "todo",
        })
        .to_string(),
    );
    node
}

fn names(path: &Path) -> Vec<String> {
    let conn = rusqlite::Connection::open(path).expect("raw");
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_master ORDER BY name")
        .expect("prepare");
    stmt.query_map([], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn query(text: &str, snapshot: Option<SnapshotPredicate>, scoped: bool) -> SearchQuery {
    SearchQuery {
        query: text.into(),
        scope: scoped.then(scope),
        snapshot,
        ..SearchQuery::default()
    }
}

#[test]
fn fts5_contentless_delete_and_bm25_work_live() {
    let conn = rusqlite::Connection::open_in_memory().expect("memory");
    conn.execute_batch(
        "CREATE VIRTUAL TABLE probe USING fts5(key, text, content='', contentless_delete=1,
             tokenize='unicode61 remove_diacritics 1');
         INSERT INTO probe(rowid, key, text) VALUES (1, '', 'heron');
         INSERT INTO probe(rowid, key, text) VALUES (2, '', 'heron heron heron egret');
         INSERT INTO probe(rowid, key, text) VALUES (3, 'k', 'Crème heron');",
    )
    .expect("a contentless table that deletes");
    let ranked = |conn: &rusqlite::Connection, word: &str| -> Vec<i64> {
        let mut stmt = conn
            .prepare(
                "SELECT rowid FROM probe WHERE probe MATCH ?1 ORDER BY -bm25(probe) DESC, rowid",
            )
            .expect("match");
        stmt.query_map([word], |row| row.get(0))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("rowids")
    };
    assert_eq!(
        ranked(&conn, "heron"),
        vec![2, 1, 3],
        "bm25 ranks the row saying it most first"
    );
    assert_eq!(
        ranked(&conn, "creme"),
        vec![3],
        "accents fold as the Legacy index folds them"
    );
    conn.execute("DELETE FROM probe WHERE rowid = 2", [])
        .expect("a plain delete by rowid");
    assert_eq!(ranked(&conn, "heron"), vec![1, 3]);
    assert!(
        ranked(&conn, "egret").is_empty(),
        "the deleted row's words are gone"
    );
}

#[tokio::test]
async fn a_legacy_and_a_corpus_file_hold_no_board_text() {
    let dir = tempfile::tempdir().expect("dir");
    for (file, role) in [
        ("work.db", StoreRole::Work),
        ("hylla.db", StoreRole::Corpus),
    ] {
        let path = dir.path().join(file);
        let store = open(&path, role).await;
        Storage::ensure_work_receipt_schema(&store)
            .await
            .expect("work schema");
        store.ensure_search_schema().await.expect("search schema");
        drop(store);
        let names = names(&path);
        assert!(
            names.iter().any(|n| n == "nodes_fts"),
            "control: {file} has its index"
        );
        assert!(
            names.iter().all(|n| !n.starts_with("board_text")),
            "{file}: {names:?}"
        );
    }
    let compact_dir = tempfile::tempdir().expect("dir");
    let (_store, path) = compact(&compact_dir).await;
    let names = names(&path);
    for name in [
        "board_text",
        "board_text_ai",
        "board_text_ad",
        "board_text_au",
        "board_text_docsize",
    ] {
        assert!(
            names.iter().any(|n| n == name),
            "control: Compact holds {name}"
        );
    }
}

/// A file with rows before its index exists is indexed whole when the index is
/// made, once; a second open writes nothing.
#[tokio::test]
async fn the_index_is_filled_once_when_it_is_made() {
    let dir = tempfile::tempdir().expect("dir");
    let (store, path) = compact(&dir).await;
    store
        .apply(make_changeset(
            scope(),
            vec![card("early", 1, "first line\ngnu")],
        ))
        .await
        .expect("apply");
    drop(store);
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch(
            "DROP TRIGGER board_text_ai; DROP TRIGGER board_text_ad; DROP TRIGGER board_text_au;
             DROP TABLE board_text;",
        )
        .expect("drop the index");
    let store = open(&path, StoreRole::Work).await;
    let hits = store
        .search(query("gnu", None, true))
        .await
        .expect("search");
    assert_eq!(
        hits.items.len(),
        1,
        "the row written before the index is found"
    );
    drop(store);
    let indexed = |path: &Path| -> (Vec<(String, Option<String>)>, i64) {
        let conn = rusqlite::Connection::open(path).expect("raw");
        let mut stmt = conn
            .prepare("SELECT name, sql FROM sqlite_master ORDER BY name")
            .expect("master");
        let master = stmt
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("master rows");
        let rows = conn
            .query_row("SELECT count(*) FROM board_text_docsize", [], |row| {
                row.get(0)
            })
            .expect("docsize");
        (master, rows)
    };
    let before = indexed(&path);
    assert_eq!(before.1, 1, "filled once");
    let store = open(&path, StoreRole::Work).await;
    drop(store);
    assert_eq!(indexed(&path), before, "a second open changes nothing");
}

/// A Compact file made before the index listed its words gains the list at
/// its next schema open, with the index left as it was; a second open writes
/// nothing.
#[tokio::test]
async fn a_file_without_the_word_list_gains_it_at_its_next_schema_open() {
    let dir = tempfile::tempdir().expect("dir");
    let (store, path) = compact(&dir).await;
    store
        .apply(make_changeset(
            scope(),
            vec![card("early", 1, "first line\ngnu gnat")],
        ))
        .await
        .expect("apply");
    drop(store);
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch("DROP TABLE board_text_vocab;")
        .expect("drop the word list");
    let listed = |path: &Path| names(path).iter().any(|n| n == "board_text_vocab");
    let indexed_rows = |path: &Path| -> i64 {
        rusqlite::Connection::open(path)
            .expect("raw")
            .query_row("SELECT count(*) FROM board_text_docsize", [], |row| {
                row.get(0)
            })
            .expect("docsize")
    };
    assert!(!listed(&path), "control: the file has no word list");
    assert_eq!(indexed_rows(&path), 1, "control: the index holds the row");

    let store = open(&path, StoreRole::Work).await;
    let terms = store
        .keyword_terms_at(&scope(), &[], Some("gn"), Snapshot::new(Snapshot::SCALE))
        .await
        .expect("terms")
        .expect("the file lists its words again");
    let mut words: Vec<&str> = terms.iter().map(|term| term.term.as_str()).collect();
    words.sort_unstable();
    assert_eq!(
        words,
        ["gnat", "gnu"],
        "the list reads the index the file already had"
    );
    drop(store);
    assert!(listed(&path));
    assert_eq!(indexed_rows(&path), 1, "the index was not filled again");
    let master = names(&path);
    let store = open(&path, StoreRole::Work).await;
    drop(store);
    assert_eq!(names(&path), master, "a second open changes nothing");
}

#[tokio::test]
async fn compact_history_predicates_are_refused_and_head_answers() {
    let dir = tempfile::tempdir().expect("dir");
    let (store, path) = compact(&dir).await;
    store
        .apply(make_changeset(
            scope(),
            vec![card("one", 1, "first line\nzebu")],
        ))
        .await
        .expect("apply");
    store
        .apply(make_changeset(scope(), vec![card("two", 2, "zebu again")]))
        .await
        .expect("apply");
    let first = Snapshot::new(Snapshot::SCALE);
    let second = Snapshot::new(Snapshot::SCALE * 2);

    let head = store.search(query("zebu", None, true)).await.expect("HEAD");
    assert_eq!(head.items.len(), 2);
    let unscoped = store
        .search(query("zebu", None, false))
        .await
        .expect("HEAD");
    assert_eq!(unscoped.items.len(), 2);
    let pinned = store
        .search(query("zebu", Some(SnapshotPredicate::At(first)), true))
        .await
        .expect("a pin nothing closed after");
    assert_eq!(
        pinned.items.len(),
        1,
        "the row opened later is not at the pin"
    );
    assert_eq!(
        store
            .keyword_prefix_ids(&scope(), "zeb", first)
            .await
            .expect("prefix at the pin")
            .len(),
        1
    );

    for refused in [
        query("zebu", Some(SnapshotPredicate::At(second)), false),
        query("zebu", Some(SnapshotPredicate::Before(second)), true),
        query("zebu", Some(SnapshotPredicate::AtOrBefore(second)), true),
        query("zebu", Some(SnapshotPredicate::After(first)), true),
        query("zebu", Some(SnapshotPredicate::AtOrAfter(first)), true),
        query("zebu", Some(SnapshotPredicate::ClosedAfter(first)), true),
    ] {
        let what = format!("{:?} scoped {}", refused.snapshot, refused.scope.is_some());
        assert!(
            matches!(
                store.search(refused).await,
                Err(SqliteError::KeywordHistoryUnsupported)
            ),
            "{what}"
        );
    }

    // Write 3 closes the first card's row: a pin before it saw that row.
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute(
            "UPDATE nodes SET snapshot_end = ?1 WHERE name = 'one'",
            [Snapshot::SCALE * 3],
        )
        .expect("close");
    for pin in [first, second] {
        assert!(
            matches!(
                store
                    .search(query("zebu", Some(SnapshotPredicate::At(pin)), true))
                    .await,
                Err(SqliteError::KeywordPinOutrun { pin: p }) if p == pin.value()
            ),
            "{pin:?}"
        );
        assert!(matches!(
            store.keyword_prefix_ids(&scope(), "zeb", pin).await,
            Err(SqliteError::KeywordPinOutrun { .. })
        ));
    }
    let third = Snapshot::new(Snapshot::SCALE * 3);
    let after = store
        .search(query("zebu", Some(SnapshotPredicate::At(third)), true))
        .await
        .expect("a pin at the close");
    assert_eq!(after.items.len(), 1, "only the open row");
    // The typed refusal crosses the port as its own variant.
    assert!(matches!(
        Storage::search(
            &store,
            query("zebu", Some(SnapshotPredicate::At(first)), true)
        )
        .await,
        Err(hylla_storage::StorageError::KeywordPinOutrun { .. })
    ));
    assert!(matches!(
        Storage::search(
            &store,
            query("zebu", Some(SnapshotPredicate::Before(first)), true)
        )
        .await,
        Err(hylla_storage::StorageError::KeywordHistoryUnsupported)
    ));
}
