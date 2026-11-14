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
async fn the_page_is_in_key_order_and_honours_its_limit_and_next_try() {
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
        let due = in_key_order(&[("a", 2), ("b", 2), ("c", 3), ("e", 5)]);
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
            4,
            "{format:?}: table and three triggers: {made:?}"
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
