//! The schema open reads before it writes: a file already in this build's
//! shape is opened by reads alone, and only a file the probe finds due goes
//! through the upgrade door.

use std::num::NonZeroU32;
use std::path::Path;

use hylla_sqlite::upgrade::Probe;
use hylla_storage::BoardFormat;

use crate::{SqliteError, SqliteStorage, StoreRole};

/// One file shape the open must take without a write lock.
struct Shape {
    name: &'static str,
    role: StoreRole,
    compact: bool,
    dim: Option<u32>,
    write_ahead: bool,
}

const CURRENT_SHAPES: [Shape; 6] = [
    Shape {
        name: "corpus",
        role: StoreRole::Corpus,
        compact: false,
        dim: None,
        write_ahead: false,
    },
    Shape {
        name: "corpus with vectors",
        role: StoreRole::Corpus,
        compact: false,
        dim: Some(4),
        write_ahead: false,
    },
    Shape {
        name: "corpus, write-ahead",
        role: StoreRole::Corpus,
        compact: false,
        dim: Some(4),
        write_ahead: true,
    },
    Shape {
        name: "legacy board",
        role: StoreRole::Work,
        compact: false,
        dim: None,
        write_ahead: false,
    },
    Shape {
        name: "legacy board with vectors",
        role: StoreRole::Work,
        compact: false,
        dim: Some(4),
        write_ahead: false,
    },
    Shape {
        name: "compact board with vectors",
        role: StoreRole::Work,
        compact: true,
        dim: Some(4),
        write_ahead: false,
    },
];

async fn open(path: &Path, shape: &Shape) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path, shape.role)
        .await
        .expect("open");
    if let Some(dim) = shape.dim {
        store
            .configure_embedding_dim(NonZeroU32::new(dim).expect("width"))
            .expect("width");
    }
    store
}

/// A file this build's open made, closed again.
async fn make_current(path: &Path, shape: &Shape) {
    if shape.compact {
        hylla_test_support::board_format::create_compact_at(path).expect("compact file");
    }
    open(path, shape)
        .await
        .ensure_schema()
        .await
        .expect("first open");
    if shape.write_ahead {
        let mode: String = rusqlite::Connection::open(path)
            .expect("raw")
            .query_row("PRAGMA journal_mode = WAL", (), |row| row.get(0))
            .expect("write-ahead");
        assert_eq!(mode, "wal");
    }
}

/// A second connection that holds the write lock until it is dropped.
fn rival_holding_the_write_lock(path: &Path) -> rusqlite::Connection {
    let rival = rusqlite::Connection::open(path).expect("rival");
    rival.execute_batch("BEGIN IMMEDIATE").expect("write lock");
    rival
}

/// The open declares no lock wait, so any write it tried would be refused at
/// once by the rival's lock.
#[tokio::test]
async fn a_current_file_opens_while_a_rival_holds_the_write_lock() {
    for shape in &CURRENT_SHAPES {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_current(&path, shape).await;
        let rival = rival_holding_the_write_lock(&path);
        let store = open(&path, shape).await;
        let opened = store.ensure_schema().await;
        assert!(opened.is_ok(), "{}: {opened:?}", shape.name);
        let format = if shape.compact {
            BoardFormat::Compact
        } else {
            BoardFormat::Legacy
        };
        assert_eq!(store.board_format(), Some(format), "{}", shape.name);
        drop(rival);
    }
}

/// The control for the test above: a file that still owes a column needs the
/// write lock, and the rival's lock refuses it.
#[tokio::test]
async fn a_due_file_needs_the_write_lock_the_rival_holds() {
    let shape = &CURRENT_SHAPES[0];
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("store.db");
    make_current(&path, shape).await;
    rusqlite::Connection::open(&path)
        .expect("raw")
        .execute_batch("ALTER TABLE nodes DROP COLUMN external_calls_json")
        .expect("an older shape");
    let rival = rival_holding_the_write_lock(&path);
    let refused = open(&path, shape).await.ensure_schema().await;
    assert!(
        matches!(refused, Err(SqliteError::WriteContentionUndeclared { .. })),
        "{refused:?}"
    );
    drop(rival);
}

/// What the open's probe says of the file `store` holds.
async fn probe(store: &SqliteStorage) -> Probe<&'static str> {
    let probing = store.clone();
    store
        .conn
        .with_conn(move |conn| probing.schema_probe(conn))
        .await
        .expect("probe")
}

/// An older shape: the shape it starts from, what makes it older, and the
/// first step the probe must name.
struct Older {
    from: &'static Shape,
    sql: &'static str,
    due: &'static str,
}

const CORPUS: &Shape = &CURRENT_SHAPES[1];
const COMPACT: &Shape = &CURRENT_SHAPES[5];

const OLDER_SHAPES: [Older; 20] = [
    Older {
        from: CORPUS,
        sql: "ALTER TABLE nodes RENAME COLUMN snapshot_end TO version_end",
        due: "snapshot column names",
    },
    Older {
        from: CORPUS,
        sql: "DROP TABLE summary_replacements_due",
        due: "core tables",
    },
    Older {
        from: CORPUS,
        sql: "CREATE INDEX idx_nodes_identity ON nodes (node_id)",
        due: "core tables",
    },
    Older {
        from: CORPUS,
        sql: "DROP INDEX idx_nodes_review_due; ALTER TABLE nodes DROP COLUMN review_due",
        due: "enrichment columns",
    },
    Older {
        from: CORPUS,
        sql: "ALTER TABLE edges DROP COLUMN veracity",
        due: "veracity columns",
    },
    Older {
        from: CORPUS,
        sql: "ALTER TABLE nodes DROP COLUMN embedding_rejected",
        due: "embedding_rejected column",
    },
    Older {
        from: CORPUS,
        sql: "ALTER TABLE nodes DROP COLUMN external_calls_json",
        due: "external_calls_json column",
    },
    Older {
        from: CORPUS,
        sql: "ALTER TABLE artifacts DROP COLUMN split_label_json",
        due: "split_label_json columns",
    },
    Older {
        from: CORPUS,
        sql: "ALTER TABLE artifacts DROP COLUMN structural_only",
        due: "structural_only columns",
    },
    Older {
        from: CORPUS,
        sql: "DROP INDEX idx_edges_into",
        due: "high-water indexes",
    },
    Older {
        from: CORPUS,
        sql: "DROP INDEX idx_nodes_open",
        due: "open node index",
    },
    Older {
        from: CORPUS,
        sql: "DROP INDEX idx_edges_open_by_to; \
              CREATE INDEX idx_edges_open_by_to ON edges (scope_kind, artifact_id, branch, to_id)",
        due: "open edge index",
    },
    Older {
        from: CORPUS,
        sql: "DROP INDEX idx_nodes_enrichment_status",
        due: "enrichment indexes",
    },
    Older {
        from: CORPUS,
        sql: "DROP TRIGGER nodes_fts_au",
        due: "keyword index",
    },
    Older {
        from: CORPUS,
        sql: "DROP TRIGGER node_embeddings_snapshot_ai",
        due: "vector index",
    },
    Older {
        from: CORPUS,
        sql: "DROP TRIGGER edges_snapshot_au",
        due: "snapshot triggers",
    },
    Older {
        from: CORPUS,
        sql: "PRAGMA user_version = 3",
        due: "schema stamp",
    },
    Older {
        from: &CURRENT_SHAPES[3],
        sql: "DROP TRIGGER nodes_snapshot_ai",
        due: "snapshot triggers",
    },
    Older {
        from: COMPACT,
        sql: "DROP TABLE board_text",
        due: "keyword index",
    },
    Older {
        from: COMPACT,
        sql: "DROP TABLE board_embed_state",
        due: "keyword index",
    },
];

/// Each older shape is found due at the step that owes it, upgrades as
/// before, and is current after. The open's own check also holds the probe
/// to what the steps did at every open here.
#[tokio::test]
async fn an_older_shape_is_due_at_its_step_and_current_after_the_open() {
    for older in &OLDER_SHAPES {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_current(&path, older.from).await;
        rusqlite::Connection::open(&path)
            .expect("raw")
            .execute_batch(older.sql)
            .unwrap_or_else(|error| panic!("{}: {error}", older.sql));
        let store = open(&path, older.from).await;
        assert_eq!(probe(&store).await, Probe::Due(older.due), "{}", older.sql);
        store
            .ensure_schema()
            .await
            .unwrap_or_else(|error| panic!("{}: {error}", older.sql));
        assert_eq!(probe(&store).await, Probe::Current, "{}", older.sql);
    }
}

/// A width configured on a file that has no vector table yet owes the
/// table.
#[tokio::test]
async fn a_first_configured_width_is_due_at_the_vector_step() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("store.db");
    make_current(&path, &CURRENT_SHAPES[0]).await;
    let store = open(&path, CORPUS).await;
    assert_eq!(probe(&store).await, Probe::Due("vector index"));
    store.ensure_schema().await.expect("open");
    assert_eq!(probe(&store).await, Probe::Current);
}

/// The probe of a file that owes a step reads only: it answers while a rival
/// holds the write lock.
#[tokio::test]
async fn the_probe_of_a_due_file_takes_no_write_lock() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("store.db");
    let store = open(&path, CORPUS).await;
    let rival = rival_holding_the_write_lock(&path);
    assert_eq!(probe(&store).await, Probe::Due("core tables"));
    drop(rival);
}

/// A width the file cannot serve fails the open as the steps would, even
/// though the probe stops the steps from running.
#[tokio::test]
async fn a_current_file_of_another_width_is_refused() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("store.db");
    make_current(&path, CORPUS).await;
    let store = SqliteStorage::open_local(&path).await.expect("open");
    store
        .configure_embedding_dim(NonZeroU32::new(8).expect("width"))
        .expect("width");
    let refused = store.ensure_schema().await;
    assert!(
        matches!(
            refused,
            Err(SqliteError::VectorDimMismatch {
                existing: 4,
                configured: 8
            })
        ),
        "{refused:?}"
    );
}

/// Each line of `schema_steps` that runs on the connection, and the look the
/// probe holds for it. A step added to `schema_steps` fails this test until
/// its look is in `schema_looks` and listed here: without the look a file
/// owing only that step would be called current and never get it.
const STEP_LOOKS: [(&str, Option<&str>); 24] = [
    ("let format = read_board_format(conn, self.role)?;", None),
    (
        "ensure_snapshot_column_names(conn)?;",
        Some("snapshot column names"),
    ),
    ("conn.execute_batch(SCHEMA_SQL)?;", Some("core tables")),
    (
        "ensure_enrichment_columns(conn)?;",
        Some("enrichment columns"),
    ),
    (
        "ensure_snapshot_version_scheme_column(conn)?;",
        Some("snapshot_versions scheme column"),
    ),
    (
        "ensure_ingest_checkpoint_publication_columns(conn)?;",
        Some("checkpoint publication columns"),
    ),
    ("ensure_veracity_columns(conn)?;", Some("veracity columns")),
    (
        "ensure_edge_span_columns(conn)?;",
        Some("edge span columns"),
    ),
    (
        "ensure_embedding_rejected_column(conn)?;",
        Some("embedding_rejected column"),
    ),
    (
        "ensure_external_calls_column(conn)?;",
        Some("external_calls_json column"),
    ),
    (
        "ensure_split_label_columns(conn)?;",
        Some("split_label_json columns"),
    ),
    (
        "ensure_structural_only_columns(conn)?;",
        Some("structural_only columns"),
    ),
    ("ensure_nodes_uuid(conn)?;", Some("nodes uuid")),
    ("ensure_edge_span_check(conn)?;", Some("edges span check")),
    (
        "ensure_external_facts_time(conn)?;",
        Some("external_facts time"),
    ),
    (
        "conn.execute_batch(HIGH_WATER_INDEX_SQL)?;",
        Some("high-water indexes"),
    ),
    (
        "conn.execute_batch(OPEN_NODE_INDEX_SQL)?;",
        Some("open node index"),
    ),
    (
        "ensure_open_edge_into_index(conn)?;",
        Some("open edge index"),
    ),
    (
        "conn.execute_batch(ENRICHMENT_INDEX_SQL)?;",
        Some("enrichment indexes"),
    ),
    (
        "ensure_search_schema_for(conn, format)?;",
        Some("keyword index"),
    ),
    (
        "self.ensure_vector_schema_ungated(conn)?;",
        Some("vector index"),
    ),
    (
        "conn.execute_batch(&snapshot_trigger_sql(table))?;",
        Some("snapshot triggers"),
    ),
    (
        "stamp_schema_version(conn, self.role)?;",
        Some("schema stamp"),
    ),
    ("Ok(format)", None),
];

#[tokio::test]
async fn every_schema_step_has_a_look_in_the_probe() {
    let source = include_str!("schema.rs");
    let body = source
        .split("fn schema_steps(")
        .nth(1)
        .and_then(|rest| rest.split_once(") -> Result<BoardFormat, SqliteError> {\n"))
        .and_then(|(_, rest)| rest.split_once("\n    }\n"))
        .map(|(body, _)| body)
        .expect("the body of schema_steps");
    let lines: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter(|line| line.contains("conn") || line.starts_with("Ok("))
        .collect();
    let listed: Vec<&str> = STEP_LOOKS.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, listed, "a schema step changed; give it a probe look");

    let store = SqliteStorage::open_in_memory().await.expect("open");
    for format in [BoardFormat::Legacy, BoardFormat::Compact] {
        let looks: Vec<&str> = store
            .schema_looks(format)
            .into_iter()
            .map(|(step, _)| step)
            .collect();
        let wanted: Vec<&str> = STEP_LOOKS.iter().filter_map(|(_, look)| *look).collect();
        assert_eq!(looks, wanted, "{format:?}");
    }
}

/// The names the steps' guarded statements make and drop, read from their
/// text, so a statement added to one of them is looked for by name.
#[test]
fn the_core_tables_look_reads_every_name_the_batch_makes_and_drops() {
    let (made, dropped) = crate::schema::guarded_object_names(
        "CREATE TABLE IF NOT EXISTS a (x);
         -- CREATE TABLE IF NOT EXISTS commented (x);
         DROP INDEX IF EXISTS b;
         CREATE UNIQUE INDEX IF NOT EXISTS c ON a (x) WHERE NOT EXISTS (SELECT 1);
         CREATE TRIGGER IF NOT EXISTS d AFTER INSERT ON a BEGIN SELECT 1; END;",
    );
    assert_eq!(made, ["a", "c", "d"]);
    assert_eq!(dropped, ["b"]);
}
