//! The queue of board text that waits for a vector, at the adapter: triggers
//! on `nodes` keep it true in the same write as each row, in both board file
//! formats. Real files on a temp folder, rows written and read raw.

use std::path::{Path, PathBuf};

use hylla_model::{ArtifactRef, Scope, Snapshot};
use hylla_storage::Storage;
use hylla_storage_sqlite::{BoardEmbedCounts, SqliteStorage, StoreRole};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_test_support::fixtures::make_node;
use rusqlite::Connection;

fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

fn scope() -> Scope {
    Scope::Artifact(artifact())
}

/// The stored id of the node named `key`.
fn id(key: &str) -> String {
    make_node(&artifact(), key, 0).core.id.to_string()
}

async fn open(path: &Path) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path, StoreRole::Work)
        .await
        .expect("open store");
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    store
}

async fn board(dir: &tempfile::TempDir, format: BoardFormat) -> (SqliteStorage, PathBuf) {
    let path = dir.path().join("work.db");
    prepare_board_file(&path, format).expect("board file");
    let store = open(&path).await;
    assert_eq!(store.board_format(), Some(format), "control: the format");
    (store, path)
}

fn raw(path: &Path) -> Connection {
    Connection::open(path).expect("raw")
}

/// Writes the row of `key` open at committed write `write`.
fn insert(conn: &Connection, key: &str, kind: &str, write: i64, content: &str) {
    conn.execute(
        "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, content)
         VALUES ('artifact', 'hylla.work', 'main', ?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![id(key), kind, key, Snapshot::SCALE * write, content],
    )
    .expect("insert");
}

const CARD: &str = r#"{"title":"a heading","body":"some text","column":"todo"}"#;
const TEXT: &str = r#"{"body":"some text"}"#;

/// Every queued row as `(name, write, state, tries)`, by name then write.
fn queued(conn: &Connection) -> Vec<(String, i64, String, i64)> {
    let mut stmt = conn
        .prepare(
            "SELECT n.name, q.version_start / ?1, q.state, q.tries FROM board_embed_queue q
             JOIN nodes n USING (scope_kind, artifact_id, branch, node_id, version_start)
             ORDER BY n.name, q.version_start",
        )
        .expect("prepare");
    stmt.query_map([Snapshot::SCALE], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

fn queue_rows(conn: &Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM board_embed_queue", [], |row| {
        row.get(0)
    })
    .expect("count")
}

fn waiting(name: &str, write: i64) -> (String, i64, String, i64) {
    (name.to_owned(), write, "waiting".to_owned(), 0)
}

#[tokio::test]
async fn each_kind_of_text_queues_one_row_and_nothing_else_queues() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (_store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "card", "work.card", 1, CARD);
        insert(&conn, "comment", "work.comment", 2, TEXT);
        insert(&conn, "question", "work.question", 3, TEXT);
        insert(&conn, "answer", "work.answer", 4, TEXT);
        insert(&conn, "outcome", "work.outcome", 5, TEXT);
        insert(
            &conn,
            "file",
            "work.attachment",
            6,
            r#"{"body":"notes.txt"}"#,
        );
        insert(
            &conn,
            "line",
            "work.comment",
            7,
            r#"{"body":"moved","change":{"action":"moved"}}"#,
        );
        insert(
            &conn,
            "step",
            "work.card",
            8,
            r#"{"title":"a step","body":"running"}"#,
        );
        insert(&conn, "broken", "work.comment", 9, "not json {");
        insert(&conn, "receipt", "work.receipt", 10, TEXT);
        conn.execute(
            "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end, content)
             VALUES ('artifact', 'hylla.work', 'main', ?1, 'work.card', 'closed', ?2, ?3, ?4)",
            rusqlite::params![id("closed"), Snapshot::SCALE * 11, Snapshot::SCALE * 12, CARD],
        )
        .expect("a closed row");
        assert_eq!(
            queued(&conn),
            [
                waiting("answer", 4),
                waiting("card", 1),
                waiting("comment", 2),
                waiting("outcome", 5),
                waiting("question", 3),
            ],
            "{format:?}"
        );
    }
}

#[tokio::test]
async fn a_close_or_a_delete_removes_the_row_and_a_new_version_queues_again() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (_store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        insert(&conn, "b", "work.comment", 2, TEXT);
        conn.execute(
            "UPDATE nodes SET version_end = ?1 WHERE name = 'a'",
            [Snapshot::SCALE * 3],
        )
        .expect("close");
        insert(&conn, "a", "work.card", 3, CARD);
        assert_eq!(
            queued(&conn),
            [waiting("a", 3), waiting("b", 2)],
            "{format:?}"
        );
        conn.execute("DELETE FROM nodes WHERE name = 'b'", [])
            .expect("delete");
        assert_eq!(queued(&conn), [waiting("a", 3)], "{format:?}");
        // A row that becomes a board-change line leaves the queue.
        insert(&conn, "c", "work.comment", 4, TEXT);
        conn.execute(
            "UPDATE nodes SET content = json_set(content, '$.change', json('{}')) WHERE name = 'c'",
            [],
        )
        .expect("a change line");
        assert_eq!(queued(&conn), [waiting("a", 3)], "{format:?}");
        // A row that comes to qualify joins it.
        conn.execute(
            "UPDATE nodes SET content = json_remove(content, '$.change') WHERE name = 'c'",
            [],
        )
        .expect("text again");
        assert_eq!(
            queued(&conn),
            [waiting("a", 3), waiting("c", 4)],
            "{format:?}"
        );
    }
}

/// A row whose version changes in place moves its queue row to the new key:
/// the old key is gone and the new one waits.
#[tokio::test]
async fn a_version_changed_in_place_moves_the_row_to_the_new_key() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (_store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        conn.execute(
            "UPDATE nodes SET version_start = ?1 WHERE name = 'a'",
            [Snapshot::SCALE * 2],
        )
        .expect("a new version start");
        assert_eq!(queued(&conn), [waiting("a", 2)], "{format:?}");
        assert_eq!(queue_rows(&conn), 1, "{format:?}: the old key is gone");
    }
}

#[tokio::test]
async fn new_text_at_the_same_key_starts_again_and_other_updates_keep_the_row() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (_store, path) = board(&dir, format).await;
        let conn = raw(&path);
        insert(&conn, "a", "work.card", 1, CARD);
        let tried = |conn: &Connection| {
            conn.execute(
                "UPDATE board_embed_queue SET state = 'failed', tries = 3, last_error = 'down', next_try_ms = 99",
                [],
            )
            .expect("tried");
        };
        tried(&conn);
        let failed = || [("a".to_owned(), 1, "failed".to_owned(), 3)];
        conn.execute(
            "UPDATE nodes SET review_due = 1, veracity = 0.5 WHERE name = 'a'",
            [],
        )
        .expect("another column");
        assert_eq!(queued(&conn), failed(), "{format:?}: untouched");
        conn.execute("UPDATE nodes SET content = content WHERE name = 'a'", [])
            .expect("the same text");
        assert_eq!(queued(&conn), failed(), "{format:?}: same text kept");
        conn.execute(
            "UPDATE nodes SET content = json_set(content, '$.body', 'new text') WHERE name = 'a'",
            [],
        )
        .expect("new text");
        assert_eq!(queued(&conn), [waiting("a", 1)], "{format:?}: reset");
        let (error, next): (Option<String>, Option<i64>) = conn
            .query_row(
                "SELECT last_error, next_try_ms FROM board_embed_queue",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("row");
        assert_eq!((error, next), (None, None), "{format:?}");
        tried(&conn);
        conn.execute("UPDATE nodes SET name = 'a2' WHERE name = 'a'", [])
            .expect("a new name");
        assert_eq!(queued(&conn), [waiting("a2", 1)], "{format:?}: renamed");
        // An insert at a key the queue already holds starts it again too.
        conn.execute("DELETE FROM nodes WHERE name = 'a2'", [])
            .expect("delete");
        assert_eq!(queue_rows(&conn), 0, "{format:?}: deleted");
        conn.execute(
            "INSERT INTO board_embed_queue (scope_kind, artifact_id, branch, node_id, version_start, state, tries)
             VALUES ('artifact', 'hylla.work', 'main', ?1, ?2, 'too_long', 4)",
            rusqlite::params![id("a"), Snapshot::SCALE],
        )
        .expect("a stale row");
        insert(&conn, "a", "work.card", 1, CARD);
        assert_eq!(queued(&conn), [waiting("a", 1)], "{format:?}: re-inserted");
    }
}

#[tokio::test]
async fn the_page_is_soonest_due_first_then_key_order_and_honours_its_limit() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        for (key, write) in [("e", 5), ("b", 2), ("d", 4), ("a", 2), ("c", 3)] {
            insert(&conn, key, "work.comment", write, TEXT);
        }
        conn.execute(
            "UPDATE board_embed_queue SET next_try_ms = 500 WHERE node_id = ?1",
            [id("c")],
        )
        .expect("c waits");
        conn.execute(
            "UPDATE board_embed_queue SET state = 'failed' WHERE node_id = ?1",
            [id("d")],
        )
        .expect("d failed");
        let page = |now_ms, limit| {
            let store = &store;
            async move {
                store
                    .board_embed_queue_page(&scope(), now_ms, limit)
                    .await
                    .expect("page")
                    .into_iter()
                    .map(|row| (row.node_id.to_string(), row.version_start.value()))
                    .collect::<Vec<_>>()
            }
        };
        let in_key_order = |rows: &[(&str, i64)]| {
            let mut rows: Vec<(String, i64)> = rows
                .iter()
                .map(|(key, write)| (id(key), Snapshot::SCALE * write))
                .collect();
            rows.sort();
            rows
        };
        assert_eq!(
            page(499, 10).await,
            in_key_order(&[("a", 2), ("b", 2), ("e", 5)]),
            "{format:?}: c not yet due, d failed"
        );
        // c's try is due later than the rows with no wait, so it comes last.
        let mut due = in_key_order(&[("a", 2), ("b", 2), ("e", 5)]);
        due.extend(in_key_order(&[("c", 3)]));
        assert_eq!(page(500, 10).await, due, "{format:?}: c due");
        assert_eq!(page(500, 2).await, due[..2], "{format:?}: limit");
        let other = Scope::Artifact(ArtifactRef::new("hylla.work", "other").expect("artifact"));
        assert!(
            store
                .board_embed_queue_page(&other, 500, 10)
                .await
                .expect("page")
                .is_empty(),
            "{format:?}: another scope"
        );
    }
}

#[tokio::test]
async fn the_counts_name_each_state_of_a_scope() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        let conn = raw(&path);
        for (key, write) in [("a", 1), ("b", 2), ("c", 3), ("d", 4), ("e", 5), ("f", 6)] {
            insert(&conn, key, "work.comment", write, TEXT);
        }
        conn.execute(
            "UPDATE board_embed_queue SET state = 'failed' WHERE node_id IN (?1, ?2)",
            [id("a"), id("b")],
        )
        .expect("failed");
        conn.execute(
            "UPDATE board_embed_queue SET state = 'too_long' WHERE node_id = ?1",
            [id("c")],
        )
        .expect("too long");
        assert_eq!(
            store
                .board_embed_queue_counts(&scope())
                .await
                .expect("counts"),
            BoardEmbedCounts {
                waiting: 3,
                failed: 2,
                too_long: 1
            },
            "{format:?}"
        );
    }
}

fn master(path: &Path) -> Vec<(String, Option<String>)> {
    let conn = raw(path);
    let mut stmt = conn
        .prepare(
            "SELECT name, sql FROM sqlite_master WHERE name LIKE '%embed_queue%' ORDER BY name",
        )
        .expect("master");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("master rows")
}

/// A second open of an up-to-date file changes nothing of the queue; a file
/// whose trigger text was altered gets it made again, its rows kept.
#[tokio::test]
async fn an_open_keeps_a_current_queue_and_remakes_an_altered_trigger() {
    for format in BOARD_FORMATS {
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        insert(&raw(&path), "a", "work.card", 1, CARD);
        drop(store);
        let made = master(&path);
        assert_eq!(
            made.len(),
            6,
            "{format:?}: table, three triggers, the due index and the failed index: {made:?}"
        );
        let rows = |path: &Path| -> Vec<(String, String, i64)> {
            let conn = raw(path);
            let mut stmt = conn
                .prepare("SELECT node_id, uuid, tries FROM board_embed_queue ORDER BY node_id")
                .expect("prepare");
            stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                .expect("query")
                .collect::<Result<_, _>>()
                .expect("rows")
        };
        let before = rows(&path);
        drop(open(&path).await);
        assert_eq!(master(&path), made, "{format:?}: a second open");
        assert_eq!(rows(&path), before, "{format:?}: rows kept");

        raw(&path)
            .execute_batch(
                "DROP TRIGGER board_embed_queue_au;
                 CREATE TRIGGER board_embed_queue_au AFTER UPDATE ON nodes BEGIN SELECT 1; END;",
            )
            .expect("alter");
        assert_ne!(master(&path), made, "control: the text differs");
        drop(open(&path).await);
        assert_eq!(master(&path), made, "{format:?}: remade");
        assert_eq!(rows(&path), before, "{format:?}: rows kept");
    }
}

/// The queue's table, triggers and indexes as `(type, name, sql)`, by name.
fn queue_objects(path: &Path) -> Vec<(String, String, Option<String>)> {
    let conn = raw(path);
    let mut stmt = conn
        .prepare(
            "SELECT type, name, sql FROM sqlite_master WHERE name LIKE '%board_embed_queue%' ORDER BY name",
        )
        .expect("objects");
    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("object rows")
}

/// The queue's objects of a freshly made file of `format`.
async fn fresh_queue_objects(format: BoardFormat) -> Vec<(String, String, Option<String>)> {
    let dir = tempfile::tempdir().expect("dir");
    let (store, path) = board(&dir, format).await;
    drop(store);
    let objects = queue_objects(&path);
    let kinds: Vec<(&str, &str)> = objects
        .iter()
        .map(|(kind, name, _)| (kind.as_str(), name.as_str()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("table", "board_embed_queue"),
            ("trigger", "board_embed_queue_ad"),
            ("trigger", "board_embed_queue_ai"),
            ("trigger", "board_embed_queue_au"),
            ("index", "idx_board_embed_queue_due"),
            ("index", "idx_board_embed_queue_failed"),
        ],
        "control: {format:?}: a fresh file has one table, three triggers and two indexes"
    );
    objects
}

/// How many tables named `board_embed_state` the file has, and its rows.
fn state_table(path: &Path) -> (i64, i64) {
    let conn = raw(path);
    let tables: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'board_embed_state'",
            [],
            |row| row.get(0),
        )
        .expect("tables");
    let rows = if tables == 0 {
        0
    } else {
        conn.query_row("SELECT count(*) FROM board_embed_state", [], |row| {
            row.get(0)
        })
        .expect("rows")
    };
    (tables, rows)
}

/// Makes the file look as one made before the queue and the worker's state
/// existed.
fn drop_the_queue(path: &Path) {
    raw(path)
        .execute_batch(
            "DROP TRIGGER board_embed_queue_ai;
             DROP TRIGGER board_embed_queue_ad;
             DROP TRIGGER board_embed_queue_au;
             DROP TABLE board_embed_queue;
             DROP TABLE board_embed_state;",
        )
        .expect("drop the queue");
    assert!(queue_objects(path).is_empty(), "control: no queue");
    assert_eq!(state_table(path), (0, 0), "control: no state table");
}

/// Every row of `nodes` in full, by key, as SQLite stores each value.
fn nodes_rows(conn: &Connection) -> Vec<Vec<rusqlite::types::Value>> {
    let mut stmt = conn
        .prepare(
            "SELECT * FROM nodes
             ORDER BY scope_kind, artifact_id, branch, node_id, version_start",
        )
        .expect("prepare");
    let columns = stmt.column_count();
    stmt.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

fn user_version(conn: &Connection) -> i64 {
    conn.query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("user version")
}

/// A file made before the queue existed gains the queue at its next open.
/// Its own rows stay byte for byte, the open queues none of them, and a
/// later write queues as on a fresh file.
#[tokio::test]
async fn a_file_made_before_the_queue_gains_it_at_the_next_open_with_its_rows_untouched() {
    for format in BOARD_FORMATS {
        let fresh = fresh_queue_objects(format).await;
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        {
            let conn = raw(&path);
            insert(&conn, "card", "work.card", 1, CARD);
            insert(&conn, "comment", "work.comment", 2, TEXT);
            insert(&conn, "question", "work.question", 3, TEXT);
            insert(
                &conn,
                "line",
                "work.comment",
                4,
                r#"{"body":"moved","change":{"action":"moved"}}"#,
            );
            conn.execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end, content)
                 VALUES ('artifact', 'hylla.work', 'main', ?1, 'work.card', 'closed', ?2, ?3, ?4)",
                rusqlite::params![id("closed"), Snapshot::SCALE * 5, Snapshot::SCALE * 6, CARD],
            )
            .expect("a closed row");
        }
        drop(store);
        drop_the_queue(&path);
        let (rows, version) = {
            let conn = raw(&path);
            (nodes_rows(&conn), user_version(&conn))
        };
        assert_eq!(rows.len(), 5, "control: {format:?}: five rows");

        drop(open(&path).await);

        assert_eq!(queue_objects(&path), fresh, "{format:?}: the queue made");
        assert_eq!(
            state_table(&path),
            (1, 0),
            "{format:?}: one state table, no row"
        );
        let conn = raw(&path);
        assert_eq!(nodes_rows(&conn), rows, "{format:?}: rows untouched");
        assert_eq!(user_version(&conn), version, "{format:?}: user version");
        assert_eq!(queue_rows(&conn), 0, "{format:?}: old rows not queued");
        insert(&conn, "later", "work.comment", 10, TEXT);
        assert_eq!(queue_rows(&conn), 1, "{format:?}: one queue row");
        assert_eq!(queued(&conn), [waiting("later", 10)], "{format:?}");
    }
}

/// Every queue row in full, by key, as SQLite stores each value.
fn queue_table_rows(conn: &Connection) -> Vec<Vec<rusqlite::types::Value>> {
    let mut stmt = conn
        .prepare(
            "SELECT * FROM board_embed_queue
             ORDER BY scope_kind, artifact_id, branch, node_id, version_start",
        )
        .expect("prepare");
    let columns = stmt.column_count();
    stmt.query_map([], |row| (0..columns).map(|i| row.get(i)).collect())
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows")
}

/// A file an earlier build wrote has the queue's table and triggers but no
/// state table and no due index. Its next open adds both and leaves every
/// queue row, every node row and the user version as they were.
#[tokio::test]
async fn a_file_with_the_queue_but_no_state_table_gains_it_with_its_rows_untouched() {
    for format in BOARD_FORMATS {
        let fresh = fresh_queue_objects(format).await;
        let dir = tempfile::tempdir().expect("dir");
        let (store, path) = board(&dir, format).await;
        {
            let conn = raw(&path);
            insert(&conn, "card", "work.card", 1, CARD);
            insert(&conn, "comment", "work.comment", 2, TEXT);
            conn.execute(
                "UPDATE board_embed_queue SET state = 'failed', tries = 2, last_error = 'down', next_try_ms = 7
                 WHERE node_id = ?1",
                [id("comment")],
            )
            .expect("a tried row");
        }
        drop(store);
        raw(&path)
            .execute_batch(
                "DROP INDEX idx_board_embed_queue_due;
                 DROP TABLE board_embed_state;",
            )
            .expect("as an earlier build wrote it");
        assert_eq!(state_table(&path), (0, 0), "control: no state table");
        let (queue, rows, version) = {
            let conn = raw(&path);
            (
                queue_table_rows(&conn),
                nodes_rows(&conn),
                user_version(&conn),
            )
        };
        assert_eq!(queue.len(), 2, "control: {format:?}: two queue rows");

        drop(open(&path).await);

        assert_eq!(queue_objects(&path), fresh, "{format:?}: the index made");
        assert_eq!(
            state_table(&path),
            (1, 0),
            "{format:?}: one state table, no row"
        );
        let conn = raw(&path);
        assert_eq!(
            queue_table_rows(&conn),
            queue,
            "{format:?}: queue untouched"
        );
        assert_eq!(nodes_rows(&conn), rows, "{format:?}: nodes untouched");
        assert_eq!(user_version(&conn), version, "{format:?}: user version");
    }
}

/// The lock wait a program declares before its schema, as a board open does;
/// this test's own numbers, well above two opens' wait.
fn contention() -> hylla_storage_sqlite::WriteContention {
    hylla_storage_sqlite::WriteContention::new(
        std::time::Duration::from_millis(5_000),
        std::num::NonZeroU32::new(8).expect("attempts"),
        std::time::Duration::from_millis(5),
        std::time::Duration::from_millis(200),
    )
    .expect("contention")
}

/// Two opens of a file with no queue, each as a board program opens it,
/// released together by a barrier, both succeed and leave one queue. The
/// barrier only starts both opens at once:
/// each open's check for the queue runs inside the store, so the test cannot
/// force both checks before either write. The case runs many times on fresh
/// files to make the overlap likely.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_opens_started_together_on_a_file_without_the_queue_make_it_once() {
    const REPEATS: usize = 20;
    for format in BOARD_FORMATS {
        let fresh = fresh_queue_objects(format).await;
        for round in 0..REPEATS {
            let dir = tempfile::tempdir().expect("dir");
            let (store, path) = board(&dir, format).await;
            drop(store);
            drop_the_queue(&path);

            let barrier = std::sync::Arc::new(tokio::sync::Barrier::new(2));
            let opens: Vec<_> = (0..2)
                .map(|_| {
                    let (barrier, path) = (std::sync::Arc::clone(&barrier), path.clone());
                    tokio::spawn(async move {
                        barrier.wait().await;
                        let store = SqliteStorage::open_local_as(&path, StoreRole::Work)
                            .await
                            .map_err(|error| format!("open: {error:?}"))?;
                        store
                            .configure_write_contention(contention())
                            .await
                            .map_err(|error| format!("contention: {error:?}"))?;
                        store
                            .use_write_ahead_log()
                            .await
                            .map_err(|error| format!("wal: {error:?}"))?;
                        Storage::ensure_schema(&store)
                            .await
                            .map_err(|error| format!("schema: {error:?}"))?;
                        Storage::ensure_work_receipt_schema(&store)
                            .await
                            .map_err(|error| format!("work schema: {error:?}"))?;
                        Ok::<_, String>(store)
                    })
                })
                .collect();
            let mut stores = Vec::new();
            for open in opens {
                let opened = open.await.expect("open task");
                stores.push(opened.unwrap_or_else(|error| {
                    panic!("{format:?} round {round}: an open failed: {error}")
                }));
            }

            assert_eq!(
                queue_objects(&path),
                fresh,
                "{format:?} round {round}: one queue"
            );
            assert_eq!(
                state_table(&path),
                (1, 0),
                "{format:?} round {round}: one state table"
            );
            let conn = raw(&path);
            assert_eq!(queue_rows(&conn), 0, "{format:?} round {round}: empty");
            insert(&conn, "later", "work.comment", 1, TEXT);
            assert_eq!(
                queued(&conn),
                [waiting("later", 1)],
                "{format:?} round {round}: queued once"
            );
            drop(conn);
            drop(stores);
        }
    }
}
