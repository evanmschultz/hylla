//! Shared helpers for the board embedding worker's tests: real board files
//! of each format on a temp folder, with vectors three wide.

#![allow(dead_code)]

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use hylla_model::{ArtifactRef, NodeId, Scope, Snapshot};
use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, Storage};
use hylla_storage_sqlite::{
    BoardEmbedClock, BoardEmbedFence, BoardEmbedPhase, BoardEmbedPieceFailure, BoardEmbedPublished,
    BoardEmbedRefused, BoardEmbedResult, SqliteStorage, StoreRole, WriteContention,
};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat, prepare_board_file};
use hylla_test_support::fixtures::make_node;
use hylla_test_support::rows::{NodeRow, ScopeKey, Window, open_sql};
use rusqlite::Connection;

pub const DIM: usize = 3;
pub const NOW: i64 = 1_000;
pub const LEASE: i64 = 100;
pub const MODEL: &str = "model-one";
pub const CARD: &str = r#"{"title":"a heading","body":"some text","column":"todo"}"#;
pub const TEXT: &str = r#"{"body":"some text"}"#;

/// A clock that always reads `ms`.
pub fn fixed(ms: i64) -> BoardEmbedClock {
    Arc::new(move || ms)
}

/// A clock the test moves: it reads whatever the returned cell holds.
pub fn moving(ms: i64) -> (Arc<AtomicI64>, BoardEmbedClock) {
    let cell = Arc::new(AtomicI64::new(ms));
    let read = Arc::clone(&cell);
    (cell, Arc::new(move || read.load(Ordering::SeqCst)))
}

/// The lock wait a board program declares; this test's own numbers, well
/// above any wait a test holds the lock for.
pub fn contention() -> WriteContention {
    WriteContention::from_millis(5_000, 8, 5, 200).expect("contention")
}

pub fn artifact() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("artifact")
}

pub fn scope() -> Scope {
    Scope::Artifact(artifact())
}

/// The id of the node named `key`.
pub fn node_id(key: &str) -> NodeId {
    make_node(&artifact(), key, 0).core.id
}

pub fn id(key: &str) -> String {
    node_id(key).to_string()
}

pub fn at(write: i64) -> Snapshot {
    Snapshot::new(Snapshot::SCALE * write)
}

pub async fn open(path: &Path) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path, StoreRole::Work)
        .await
        .expect("open store");
    store
        .configure_embedding_dim(NonZeroU32::new(DIM as u32).expect("dim"))
        .expect("width");
    Storage::ensure_schema(&store).await.expect("schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("work schema");
    store
}

pub async fn board(dir: &tempfile::TempDir, format: BoardFormat) -> (SqliteStorage, PathBuf) {
    let path = dir.path().join("work.db");
    prepare_board_file(&path, format).expect("board file");
    let store = open(&path).await;
    assert_eq!(store.board_format(), Some(format), "control: the format");
    (store, path)
}

pub fn raw(path: &Path) -> Connection {
    Connection::open(path).expect("raw")
}

/// Writes the row of `key` open at committed write `write`.
pub fn insert(conn: &Connection, key: &str, kind: &str, write: i64, content: &str) {
    let scope = ScopeKey::artifact("hylla.work", "main");
    NodeRow::new(scope, &id(key), Window::open(at(write).value()))
        .kind(kind)
        .name(key)
        .content(content)
        .insert(conn)
        .expect("insert");
}

/// Closes the open row of `key` at `write` and opens a new one with `content`.
pub fn new_version(conn: &Connection, key: &str, kind: &str, write: i64, content: &str) {
    conn.execute(
        &format!(
            "UPDATE nodes SET snapshot_end = ?1 WHERE node_id = ?2 AND {open}",
            open = open_sql("")
        ),
        rusqlite::params![at(write).value(), id(key)],
    )
    .expect("close");
    insert(conn, key, kind, write, content);
}

pub fn vector(seed: usize) -> Vec<f32> {
    let mut v = vec![0.1_f32; DIM];
    v[seed % DIM] = 1.0;
    v
}

/// A content write for the row of `key` as it was written.
pub fn write_for(
    key: &str,
    kind: &str,
    write: i64,
    content: &str,
    outcome: EmbeddingOutcome,
) -> EmbeddingWrite {
    EmbeddingWrite {
        node_id: node_id(key),
        facet: EmbeddingFacet::Content,
        expected_snapshot_start: at(write),
        expected_content_fingerprint: hylla_model::content_fingerprint(
            kind,
            key,
            Some(content),
            None,
        ),
        outcome,
    }
}

pub fn embedded(key: &str, kind: &str, write: i64, content: &str, seed: usize) -> EmbeddingWrite {
    write_for(
        key,
        kind,
        write,
        content,
        EmbeddingOutcome::Embedded(vector(seed)),
    )
}

/// Every queued row as `(name, write, state, tries)`, by name then write.
pub fn queued(conn: &Connection) -> Vec<(String, i64, String, i64)> {
    let mut stmt = conn
        .prepare(
            "SELECT n.name, q.snapshot_start / ?1, q.state, q.tries FROM board_embed_queue q
             JOIN nodes n USING (scope_kind, artifact_id, branch, node_id, snapshot_start)
             ORDER BY n.name, q.snapshot_start",
        )
        .expect("prepare");
    stmt.query_map([Snapshot::SCALE], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

pub fn waiting(name: &str, write: i64) -> (String, i64, String, i64) {
    (name.to_owned(), write, "waiting".to_owned(), 0)
}

pub fn queue_rows(conn: &Connection) -> i64 {
    conn.query_row("SELECT count(*) FROM board_embed_queue", [], |row| {
        row.get(0)
    })
    .expect("count")
}

/// Every vector row as `(name, write start, write end or -1)`, by name then
/// start; a vector whose node row is gone shows its node id.
pub fn vectors(conn: &Connection) -> Vec<(String, i64, i64)> {
    let mut stmt = conn
        .prepare(
            "SELECT COALESCE((SELECT n.name FROM nodes n WHERE n.node_id = e.node_id LIMIT 1), e.node_id),
                    e.snapshot_start / ?1, COALESCE(e.snapshot_end / ?1, -1)
             FROM node_embeddings e ORDER BY 1, 2",
        )
        .expect("prepare");
    stmt.query_map([Snapshot::SCALE], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

/// Open vector rows by name.
pub fn open_vectors(conn: &Connection) -> Vec<(String, i64)> {
    vectors(conn)
        .into_iter()
        .filter(|(_, _, end)| *end == -1)
        .map(|(name, start, _)| (name, start))
        .collect()
}

fn table_rows(conn: &Connection, sql: &str) -> Vec<String> {
    let mut stmt = conn.prepare(sql).expect("prepare");
    let columns = stmt.column_count();
    stmt.query_map([], |row| {
        let values: Vec<rusqlite::types::Value> =
            (0..columns).map(|i| row.get(i)).collect::<Result<_, _>>()?;
        Ok(format!("{values:?}"))
    })
    .expect("query")
    .collect::<Result<_, _>>()
    .expect("rows")
}

/// Everything a worker write could change, so a refusal can be shown to
/// have written nothing.
pub fn dump(conn: &Connection) -> Vec<String> {
    let mut all = table_rows(conn, "SELECT * FROM board_embed_state ORDER BY 1, 2, 3");
    all.extend(table_rows(
        conn,
        "SELECT * FROM board_embed_queue ORDER BY 1, 2, 3, 4, 5",
    ));
    all.extend(table_rows(
        conn,
        "SELECT node_id, snapshot_start, snapshot_end, embedding_rejected FROM nodes ORDER BY 1, 2",
    ));
    all.extend(table_rows(
        conn,
        "SELECT node_id, facet, snapshot_start, snapshot_end, hex(embedding) FROM node_embeddings ORDER BY 1, 2, 3",
    ));
    all
}

pub fn phase_and_cursor(conn: &Connection) -> (String, Option<String>, Option<i64>, i64) {
    conn.query_row(
        "SELECT phase, fill_node_id, fill_version_start, vectors_valid FROM board_embed_state",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )
    .expect("state row")
}

pub fn done<T: std::fmt::Debug>(result: BoardEmbedResult<T>) -> T {
    result.expect("not refused")
}

pub async fn claim(store: &SqliteStorage, owner: &str, now_ms: i64) -> BoardEmbedFence {
    store
        .board_embed_claim(&scope(), owner, &fixed(now_ms), LEASE)
        .await
        .expect("claim")
        .expect("claimed")
}

/// A failed try of the row of `key` as it was written.
pub fn failure(
    key: &str,
    kind: &str,
    write: i64,
    content: &str,
    error: &str,
    max_tries: u32,
) -> BoardEmbedPieceFailure {
    BoardEmbedPieceFailure {
        node_id: node_id(key),
        snapshot_start: at(write),
        content_fingerprint: hylla_model::content_fingerprint(kind, key, Some(content), None),
        error: error.to_owned(),
        retry_in_ms: 10,
        max_tries,
    }
}

/// Calls every fenced write but renew with `fence` at `now_ms`, each under
/// `MODEL` but begin, and returns what each refusal was, in a fixed order.
pub async fn every_write(
    store: &SqliteStorage,
    fence: &BoardEmbedFence,
    now_ms: i64,
) -> Vec<(&'static str, Option<BoardEmbedRefused>)> {
    let (s, clock) = (scope(), fixed(now_ms));
    let refused = |r: Result<(), BoardEmbedRefused>| r.err();
    vec![
        (
            "begin",
            refused(
                store
                    .board_embed_begin_generation(&s, fence, &clock, "model-two")
                    .await
                    .expect("begin")
                    .map(drop),
            ),
        ),
        (
            "close",
            refused(
                store
                    .board_embed_close_page(&s, fence, &clock, MODEL, 10)
                    .await
                    .expect("close")
                    .map(drop),
            ),
        ),
        (
            "fill",
            refused(
                store
                    .board_embed_fill_page(&s, fence, &clock, MODEL, 10)
                    .await
                    .expect("fill")
                    .map(drop),
            ),
        ),
        (
            "publish",
            refused(
                store
                    .board_embed_publish(
                        &s,
                        fence,
                        &clock,
                        MODEL,
                        vec![embedded("a", "work.card", 1, CARD, 0)],
                    )
                    .await
                    .expect("publish")
                    .map(drop),
            ),
        ),
        (
            "piece",
            refused(
                store
                    .board_embed_piece_failed(
                        &s,
                        fence,
                        &clock,
                        MODEL,
                        &failure("b", "work.comment", 2, TEXT, "bad", 1),
                    )
                    .await
                    .expect("piece")
                    .map(drop),
            ),
        ),
        (
            "defer",
            refused(
                store
                    .board_embed_defer(&s, fence, &clock, MODEL, &node_id("a"), at(1), 10)
                    .await
                    .expect("defer")
                    .map(drop),
            ),
        ),
        (
            "provider",
            refused(
                store
                    .board_embed_provider_failed(&s, fence, &clock, MODEL, "down", 10)
                    .await
                    .expect("provider"),
            ),
        ),
        (
            "recovered",
            refused(
                store
                    .board_embed_provider_recovered(&s, fence, &clock, MODEL)
                    .await
                    .expect("recovered"),
            ),
        ),
    ]
}

/// Claims the scope and takes it through the close and the fill of `MODEL`,
/// so it may publish.
pub async fn ready(store: &SqliteStorage, owner: &str) -> BoardEmbedFence {
    let fence = claim(store, owner, NOW).await;
    let clock = fixed(NOW);
    done(
        store
            .board_embed_begin_generation(&scope(), &fence, &clock, MODEL)
            .await
            .expect("begin"),
    );
    loop {
        let page = done(
            store
                .board_embed_close_page(&scope(), &fence, &clock, MODEL, 1_000)
                .await
                .expect("close"),
        );
        if !page.more {
            break;
        }
    }
    loop {
        let page = done(
            store
                .board_embed_fill_page(&scope(), &fence, &clock, MODEL, 1_000)
                .await
                .expect("fill"),
        );
        if !page.more {
            break;
        }
    }
    let state = store.board_embed_state(&scope(), NOW).await.expect("state");
    assert_eq!(
        (state.phase, state.vectors_valid),
        (BoardEmbedPhase::Idle, true),
        "control: ready"
    );
    fence
}

/// A publish on a ready board, with what the file held just before it.
pub struct Published {
    pub report: BoardEmbedPublished,
    pub before: Vec<String>,
    pub conn: Connection,
    _dir: tempfile::TempDir,
}

/// Writes `rows` as `(name, kind, write, content)` to a board of `format`,
/// makes it ready, runs `edit` on the file, then publishes `writes`.
pub async fn published(
    format: BoardFormat,
    rows: &[(&str, &str, i64, &str)],
    edit: impl FnOnce(&Connection),
    writes: Vec<EmbeddingWrite>,
) -> Published {
    let dir = tempfile::tempdir().expect("dir");
    let (store, path) = board(&dir, format).await;
    let conn = raw(&path);
    for (key, kind, write, content) in rows {
        insert(&conn, key, kind, *write, content);
    }
    let fence = ready(&store, "w").await;
    edit(&conn);
    let before = dump(&conn);
    let report = done(
        store
            .board_embed_publish(&scope(), &fence, &fixed(NOW), MODEL, writes)
            .await
            .expect("publish"),
    );
    Published {
        report,
        before,
        conn,
        _dir: dir,
    }
}

/// A file's row, and a run step's: a card with no column.
pub const FILE: &str = r#"{"body":"notes.txt"}"#;
pub const STEP: &str = r#"{"title":"a step","body":"some text"}"#;

/// A publish report with no changed piece.
pub fn counts(embedded: u64, too_long: u64, not_queued: u64) -> BoardEmbedPublished {
    BoardEmbedPublished {
        embedded,
        too_long,
        changed: 0,
        not_queued,
    }
}

/// A piece of `kind` the queue never holds, sent with its own version and
/// fingerprint, writes nothing.
pub async fn a_piece_the_queue_never_holds_writes_nothing(kind: &str, content: &str) {
    for format in BOARD_FORMATS {
        let rows = [("x", kind, 1, content)];
        let writes = vec![embedded("x", kind, 1, content, 0)];
        let never = |conn: &Connection| assert_eq!(queue_rows(conn), 0, "control: not queued");
        let run = published(format, &rows, never, writes).await;
        assert_eq!(run.report, counts(0, 0, 1), "{format:?}");
        assert_eq!(dump(&run.conn), run.before, "{format:?}: nothing written");
    }
}

/// Gives the open row of `key` an accepted summary.
pub fn summarize(conn: &Connection, key: &str) {
    conn.execute(
        "UPDATE nodes SET enrichment_status = 'enriched',
             enrichment_json = '{\"summary\":\"a summary\"}' WHERE name = ?1",
        [key],
    )
    .expect("a summary");
}

/// Empties the queue.
pub fn unqueue(conn: &Connection) {
    conn.execute("DELETE FROM board_embed_queue", [])
        .expect("unqueue");
}

/// Sets the state of `key`'s queue rows; returns how many there were.
pub fn set_queue_state(conn: &Connection, state: &str, key: &str) -> usize {
    conn.execute(
        "UPDATE board_embed_queue SET state = ?1 WHERE node_id = ?2",
        [state, &id(key)],
    )
    .expect("queue state")
}
