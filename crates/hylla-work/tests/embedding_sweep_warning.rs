//! RULING 1, at the board's own open: a `work.db` holding an embedding row
//! with corrupt history still opens, and the graph carries one typed warning
//! naming that row for the serve to show. A board write that closes that
//! row's node still refuses loud.

use std::num::NonZeroU32;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::Snapshot;
use hylla_storage_sqlite::SqliteStorage;
use hylla_work::{Author, DeclaredColumns, NewCard, WorkGraph};

const ARTIFACT: &str = "github.com/hylla-io/corrupt-vector";
const NODE: &str = "github.com/hylla-io/corrupt-vector@main/broken";

fn cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
    cascade
}

/// A file with a vector table, made the way a host makes one.
async fn seed_vector_table(path: &Utf8Path) {
    let seed = SqliteStorage::open_local(path.as_std_path())
        .await
        .expect("open the seed store");
    seed.configure_embedding_dim(NonZeroU32::new(8).expect("non-zero"))
        .expect("configure the width");
    seed.ensure_schema().await.expect("schema");
    drop(seed);
}

#[tokio::test]
async fn work_db_opens_with_a_corrupt_embedding_row_and_carries_the_warning() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    seed_vector_table(&path).await;

    // A node window closed at a NEGATIVE snapshot, which no write path mints,
    // and its vector still open inside it. Plain SQL, because that is the
    // point: only a damaged file holds this.
    let start = Snapshot::committed(1).expect("c1").value();
    {
        let conn = rusqlite::Connection::open(path.as_std_path()).expect("plain connection");
        conn.execute(
            "INSERT INTO nodes
                (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end)
             VALUES ('artifact', ?1, 'main', ?2, 'fn', 'broken', ?3, NULL)",
            rusqlite::params![ARTIFACT, NODE, start],
        )
        .expect("the node");
        conn.execute(
            "UPDATE nodes SET version_end = -1
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = 'main'
               AND node_id = ?2",
            rusqlite::params![ARTIFACT, NODE],
        )
        .expect("the corrupt close");
        conn.execute(
            "INSERT INTO node_embeddings
                (scope_kind, artifact_id, branch, node_id, facet, embedding,
                 version_start, version_end)
             VALUES ('artifact', ?1, 'main', ?2, 'content', zeroblob(32), ?3, NULL)",
            rusqlite::params![ARTIFACT, NODE, start],
        )
        .expect("its open vector");
    }

    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("a corrupt embedding row does not stop work.db opening");
    let warning = work
        .embedding_sweep_warning()
        .expect("the graph carries the open's typed warning");
    assert_eq!(warning.refused.len(), 1, "one refused row: {warning:?}");
    let row = &warning.refused[0];
    assert_eq!(
        (
            row.artifact_id.as_str(),
            row.node_id.as_str(),
            row.version_start
        ),
        (ARTIFACT, NODE, start)
    );
    assert!(row.reason.contains("corrupt close -1"), "{row:?}");

    let conn = rusqlite::Connection::open(path.as_std_path()).expect("plain connection");
    let end: Option<i64> = conn
        .query_row(
            "SELECT version_end FROM node_embeddings WHERE node_id = ?1",
            [NODE],
            |row| row.get(0),
        )
        .expect("the vector row");
    assert_eq!(end, None, "the refused row is left as it was");
}

/// The other half, on the board's own node: a card whose first window was
/// closed at a NEGATIVE snapshot, with its vector open inside that window.
/// work.db opens with the warning naming the card; then a board write that
/// closes the card's live window refuses loud, naming the corrupt close, and
/// the card stays where it was.
#[tokio::test]
async fn a_board_write_closing_a_card_with_a_corrupt_vector_refuses_loud() {
    let dir = tempfile::tempdir().expect("scratch dir");
    let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
    seed_vector_table(&path).await;
    let columns = DeclaredColumns::new(["todo", "doing", "done"]).expect("declared columns");
    let who = || Author::new("mover").expect("author");

    // Two real generations of one card: [first, second) and [second, HEAD).
    let moved = {
        let work = WorkGraph::open_at(&path, &cascade())
            .await
            .expect("open work.db");
        let card = work
            .create_card(
                NewCard {
                    key: "corrupt-vector".to_owned(),
                    author: who(),
                    title: "card with a corrupt vector".to_owned(),
                    column: "todo".to_owned(),
                    body: "body".to_owned(),
                    to: Vec::new(),
                },
                &columns,
            )
            .await
            .expect("card");
        work.move_card(&card, who(), "doing", &columns)
            .await
            .expect("move")
    };
    let id = moved.id.as_str().to_owned();

    // Plain SQL, because only a damaged file holds this: the first window's
    // close becomes -1, and a vector opens at that window's start.
    let live_start: i64 = {
        let conn = rusqlite::Connection::open(path.as_std_path()).expect("plain connection");
        let (locator_uuid, locator_end): (String, i64) = conn.query_row(
            "SELECT l.uuid, l.version_end FROM node_locators l JOIN nodes n
               ON l.generation_uuid=n.uuid
             WHERE n.node_id=?1 AND n.version_start=(SELECT MIN(version_start) FROM nodes WHERE node_id=?1)",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        ).expect("save the historical locator's intact close");
        let changed = conn
            .execute(
                "UPDATE nodes SET version_end = -1
                 WHERE node_id = ?1
                   AND version_start = (SELECT MIN(version_start) FROM nodes WHERE node_id = ?1)",
                [&id],
            )
            .expect("the corrupt close");
        assert_eq!(changed, 1, "one first window");
        let placement: (i64, i64) = conn
            .query_row(
                "SELECT
                 (SELECT count(l.uuid) FROM node_locators l WHERE l.generation_uuid=n.uuid),
                 (SELECT count(l.uuid) FROM node_locators l WHERE l.generation_uuid=n.uuid
                    AND l.version_start<=n.version_start
                    AND (l.version_end IS NULL OR l.version_end>n.version_start))
             FROM nodes n WHERE n.node_id=?1 AND n.version_end=-1",
                [&id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("inspect the corrupted fixture's placement");
        assert_eq!(
            placement,
            (1, 0),
            "the close trigger leaves an owner but no visible locator"
        );
        // This fixture damages vector retirement, not independent locator history.
        let restored = conn
            .execute(
                "UPDATE node_locators SET version_end=?1 WHERE uuid=?2 AND version_end=-1",
                rusqlite::params![locator_end, locator_uuid],
            )
            .expect("preserve the original locator window");
        assert_eq!(restored, 1, "restore only the historical locator");
        let visible: i64 = conn
            .query_row(
                "SELECT count(l.uuid) FROM node_locators l JOIN nodes n ON l.generation_uuid=n.uuid
             WHERE n.node_id=?1 AND n.version_end=-1 AND l.uuid=?2
               AND l.version_start<=n.version_start AND l.version_end>n.version_start",
                rusqlite::params![id, locator_uuid],
                |row| row.get(0),
            )
            .expect("the corrupt node retains its original visible locator");
        assert_eq!(visible, 1);
        conn.execute(
            "INSERT INTO node_embeddings
                (scope_kind, artifact_id, branch, node_id, facet, embedding,
                 version_start, version_end)
             SELECT scope_kind, artifact_id, branch, node_id, 'content', zeroblob(32),
                    version_start, NULL
             FROM nodes WHERE node_id = ?1 AND version_end = -1",
            [&id],
        )
        .expect("its open vector");
        conn.query_row(
            "SELECT version_start FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
            [&id],
            |row| row.get(0),
        )
        .expect("one live window")
    };

    let work = WorkGraph::open_at(&path, &cascade())
        .await
        .expect("a corrupt card vector does not stop work.db opening");
    let warning = work
        .embedding_sweep_warning()
        .expect("the graph carries the open's typed warning");
    assert_eq!(warning.refused.len(), 1, "{warning:?}");
    assert_eq!(warning.refused[0].node_id, id, "{warning:?}");

    let error = work
        .move_card(&moved, who(), "done", &columns)
        .await
        .expect_err("a write closing the card refuses the corrupt vector");
    assert!(
        format!("{error:?}").contains("corrupt close -1"),
        "the sweep's own refusal, not another: {error:?}"
    );
    drop(work);

    let conn = rusqlite::Connection::open(path.as_std_path()).expect("plain connection");
    let open: Vec<i64> = conn
        .prepare("SELECT version_start FROM nodes WHERE node_id = ?1 AND version_end IS NULL")
        .expect("prepare")
        .query_map([&id], |row| row.get(0))
        .expect("query")
        .collect::<Result<_, _>>()
        .expect("rows");
    assert_eq!(open, vec![live_start], "the refused write rolled back");
}
