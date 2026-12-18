//! The schema open reads before it writes: a file already in this build's
//! shape is opened by reads alone, and only a file the probe finds due goes
//! through the upgrade door.

use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hylla_sqlite::upgrade::{Probe, UpgradeLeave};
use hylla_storage::BoardFormat;

use crate::schema::{AskLeave, UpgradeGuard};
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

/// A board file both doors made, closed again.
async fn make_current_board(path: &Path, shape: &Shape) {
    make_current(path, shape).await;
    let store = open(path, shape).await;
    // The door picks its steps by the format the handle has read.
    store.load_board_format().await.expect("stamp");
    store
        .ensure_work_receipt_schema()
        .await
        .expect("first receipt open");
}

/// The board shapes of [`CURRENT_SHAPES`].
fn board_shapes() -> impl Iterator<Item = &'static Shape> {
    CURRENT_SHAPES
        .iter()
        .filter(|shape| shape.role == StoreRole::Work)
}

/// The second door a board open goes through takes no write lock on a
/// current file either: the rival's lock refuses any write at once.
#[tokio::test]
async fn a_current_board_file_passes_the_receipt_door_while_a_rival_holds_the_write_lock() {
    for shape in board_shapes() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_current_board(&path, shape).await;
        let rival = rival_holding_the_write_lock(&path);
        let store = open(&path, shape).await;
        store
            .ensure_schema()
            .await
            .unwrap_or_else(|error| panic!("{}: {error}", shape.name));
        let opened = store.ensure_work_receipt_schema().await;
        assert!(opened.is_ok(), "{}: {opened:?}", shape.name);
        drop(rival);
    }
}

/// The control for the test above: a board file that still owes a read
/// index needs the write lock at the receipt door, and the rival's lock
/// refuses it.
#[tokio::test]
async fn a_board_file_owing_a_receipt_step_needs_the_write_lock_the_rival_holds() {
    for shape in board_shapes() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_current_board(&path, shape).await;
        rusqlite::Connection::open(&path)
            .expect("raw")
            .execute_batch("DROP INDEX idx_work_card_open_place")
            .expect("an older shape");
        let store = open(&path, shape).await;
        store.ensure_schema().await.expect("the first door");
        let rival = rival_holding_the_write_lock(&path);
        let refused = store.ensure_work_receipt_schema().await;
        assert!(
            matches!(refused, Err(SqliteError::WriteContentionUndeclared { .. })),
            "{}: {refused:?}",
            shape.name
        );
        drop(rival);
    }
}

/// The board format a board shape is.
fn format_of(shape: &Shape) -> BoardFormat {
    if shape.compact {
        BoardFormat::Compact
    } else {
        BoardFormat::Legacy
    }
}

/// What the receipt door's probe says of the file `store` holds.
async fn receipt_probe(store: &SqliteStorage, format: BoardFormat) -> Probe<&'static str> {
    store
        .conn
        .with_conn(move |conn| crate::schema::receipt_probe(conn, format))
        .await
        .expect("receipt probe")
}

fn object_present(path: &Path, name: &str) -> bool {
    rusqlite::Connection::open(path)
        .expect("raw")
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = ?1)",
            [name],
            |row| row.get(0),
        )
        .expect("sqlite_master")
}

const LEGACY_BOARD: &Shape = &CURRENT_SHAPES[4];

/// An older board shape at the receipt door: the shape it starts from, what
/// makes it older, the step the probe must name, and an object the door must
/// make again (`""` when the step only replaces or drops).
struct OlderBoard {
    from: &'static Shape,
    sql: &'static str,
    due: &'static str,
    made: &'static str,
}

const RECEIPT_OLDER_SHAPES: [OlderBoard; 11] = [
    OlderBoard {
        from: LEGACY_BOARD,
        sql: "DROP INDEX idx_work_card_open_place",
        due: "board read indexes",
        made: "idx_work_card_open_place",
    },
    OlderBoard {
        from: LEGACY_BOARD,
        sql: "CREATE INDEX idx_work_card_place ON nodes (node_id)",
        due: "board read indexes",
        made: "",
    },
    OlderBoard {
        from: LEGACY_BOARD,
        sql: "DROP INDEX idx_work_receipt_recipient",
        due: "receipt projections",
        made: "idx_work_receipt_recipient",
    },
    OlderBoard {
        from: LEGACY_BOARD,
        sql: "DROP TRIGGER work_addressed_nodes_UPDATE; \
              CREATE TRIGGER work_addressed_nodes_UPDATE AFTER UPDATE ON nodes BEGIN SELECT 1; END",
        due: "receipt projections",
        made: "work_addressed_nodes_UPDATE",
    },
    OlderBoard {
        from: LEGACY_BOARD,
        sql: "DROP TABLE work_embedding_coverage",
        due: "embedding jobs",
        made: "work_embedding_coverage",
    },
    OlderBoard {
        from: LEGACY_BOARD,
        sql: "DROP TABLE board_embed_queue",
        due: "embedding queue",
        made: "board_embed_queue",
    },
    OlderBoard {
        from: COMPACT,
        sql: "DROP INDEX idx_work_requests",
        due: "board read indexes",
        made: "idx_work_requests",
    },
    OlderBoard {
        from: COMPACT,
        sql: "CREATE INDEX idx_work_card_place ON nodes (node_id)",
        due: "board read indexes",
        made: "",
    },
    OlderBoard {
        from: COMPACT,
        sql: "DROP TRIGGER work_receipts_first_wins",
        due: "compact receipt tables",
        made: "work_receipts_first_wins",
    },
    OlderBoard {
        from: COMPACT,
        sql: "DROP TABLE work_change_floor",
        due: "compact receipt tables",
        made: "work_change_floor",
    },
    OlderBoard {
        from: COMPACT,
        sql: "DROP TABLE work_notices",
        due: "notices table",
        made: "work_notices",
    },
];

/// Each older board shape is found due at the receipt step that owes it, gets
/// it from the receipt door alone, and is current after. The door's own
/// check holds the probe to what the steps did at every open here, so a step
/// the file does not lack writes nothing.
#[tokio::test]
async fn an_older_board_shape_is_due_at_its_receipt_step_and_current_after_the_door() {
    for older in &RECEIPT_OLDER_SHAPES {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_current_board(&path, older.from).await;
        rusqlite::Connection::open(&path)
            .expect("raw")
            .execute_batch(older.sql)
            .unwrap_or_else(|error| panic!("{}: {error}", older.sql));
        let format = format_of(older.from);
        let store = open(&path, older.from).await;
        assert_eq!(
            receipt_probe(&store, format).await,
            Probe::Due(older.due),
            "{}",
            older.sql
        );
        // The stamp alone, so only the receipt door can make the file current.
        store.load_board_format().await.expect("stamp");
        store
            .ensure_work_receipt_schema()
            .await
            .unwrap_or_else(|error| panic!("{}: {error}", older.sql));
        assert_eq!(
            receipt_probe(&store, format).await,
            Probe::Current,
            "{}",
            older.sql
        );
        if !older.made.is_empty() {
            assert!(object_present(&path, older.made), "{}", older.sql);
        }
        assert!(
            !object_present(&path, "idx_work_card_place"),
            "{}",
            older.sql
        );
    }
}

/// On a file the receipt probe calls current, the receipt steps run with
/// every write refused and finish: the look and the steps agree.
#[tokio::test]
async fn the_receipt_steps_write_nothing_on_a_file_the_probe_calls_current() {
    let layout = crate::window::Layout::NullOpen;
    for shape in board_shapes() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_current_board(&path, shape).await;
        let format = format_of(shape);
        let store = open(&path, shape).await;
        assert_eq!(
            receipt_probe(&store, format).await,
            Probe::Current,
            "{}",
            shape.name
        );
        let ran = store
            .conn
            .with_conn(move |conn| {
                conn.pragma_update(None, "query_only", true)?;
                let ran = hylla_sqlite::upgrade::guarded(
                    &mut *conn,
                    |_| Ok(Probe::Due(())),
                    |conn, (), leave| crate::schema::receipt_steps(conn, layout, format, leave),
                );
                conn.pragma_update(None, "query_only", false)?;
                ran
            })
            .await;
        assert!(ran.is_ok(), "{}: {ran:?}", shape.name);
    }
}

/// What the open's probe says of the file `store` holds.
async fn probe(store: &SqliteStorage) -> Probe<&'static str> {
    let probing = store.clone();
    store
        .conn
        .with_conn(move |conn| probing.schema_probe(conn))
        .await
        .expect("probe")
        .0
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

const OLDER_SHAPES: [Older; 19] = [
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
        sql: "ALTER TABLE snapshot_versions DROP COLUMN scheme",
        due: "snapshot_versions scheme column",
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
        due_then_current_after_the_open(&path, older.from, older.due, older.sql).await;
    }
}

/// The probe of the file at `path` names `due`, the open upgrades it, and
/// the probe then calls it current. `case` names the case in a failure.
async fn due_then_current_after_the_open(path: &Path, from: &Shape, due: &str, case: &str) {
    let store = open(path, from).await;
    assert_eq!(probe(&store).await, Probe::Due(due), "{case}");
    store
        .ensure_schema()
        .await
        .unwrap_or_else(|error| panic!("{case}: {error}"));
    assert_eq!(probe(&store).await, Probe::Current, "{case}");
}

/// An older shape only a table rebuild makes, as SQLite cannot drop a
/// column a CHECK or a UNIQUE names: the table, each piece of its current
/// definition left out, and the first step the probe must name.
struct OlderTable {
    table: &'static str,
    /// Each piece runs from its first text up to, not including, its second.
    cuts: &'static [(&'static str, &'static str)],
    due: &'static str,
}

const OLDER_TABLES: [OlderTable; 5] = [
    OlderTable {
        table: "ingest_checkpoints",
        cuts: &[
            (
                "    publication_mapping_present INTEGER",
                "    request_digest TEXT",
            ),
            (
                "    -- NULL-SAFE BY CONSTRUCTION",
                "    CHECK (\n        (state",
            ),
        ],
        due: "checkpoint publication columns",
    },
    OlderTable {
        table: "edges",
        cuts: &[
            ("    span_ordinal INTEGER,\n", "    uuid TEXT"),
            (",\n    CHECK (", ",\n    PRIMARY KEY"),
        ],
        due: "edge span columns",
    },
    OlderTable {
        table: "nodes",
        cuts: &[(",\n    uuid TEXT", ",\n    PRIMARY KEY")],
        due: "nodes uuid",
    },
    OlderTable {
        table: "edges",
        cuts: &[(",\n    CHECK (", ",\n    PRIMARY KEY")],
        due: "edges span check",
    },
    OlderTable {
        table: "external_facts",
        cuts: &[(",\n    uuid TEXT", "\n)")],
        due: "external_facts time",
    },
];

/// Rebuilds the empty `table` of the file at `path` as its current
/// definition with each of `cuts` left out, keeping its indexes and
/// triggers, as an older build left it.
fn rebuild_with_cuts(path: &Path, table: &str, cuts: &[(&str, &str)]) {
    let conn = rusqlite::Connection::open(path).expect("raw");
    let rows: i64 = conn
        .query_row(&format!("SELECT count(*) FROM {table}"), (), |row| {
            row.get(0)
        })
        .expect("rows");
    assert_eq!(rows, 0, "{table}: the rebuild copies no rows");
    let mut sql: String = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [table],
            |row| row.get(0),
        )
        .expect("the table's definition");
    for (from, to) in cuts {
        let start = sql
            .find(from)
            .unwrap_or_else(|| panic!("{table}: no {from:?} in {sql}"));
        let length = sql[start..]
            .find(to)
            .unwrap_or_else(|| panic!("{table}: no {to:?} after {from:?} in {sql}"));
        sql.replace_range(start..start + length, "");
    }
    let named = format!("CREATE TABLE {table} ");
    let older = sql
        .strip_prefix(&named)
        .unwrap_or_else(|| panic!("{table}: the definition starts {named:?}: {sql}"));
    // A trigger on another table may reference this table in its body.
    // Suspend all fixture triggers rather than trying to parse those bodies.
    let dependents: Vec<(Option<String>, String)> = conn
        .prepare(
            "SELECT CASE WHEN type = 'trigger' THEN name END, sql FROM sqlite_master
             WHERE (type = 'trigger' OR (type = 'index' AND tbl_name = ?1))
               AND sql IS NOT NULL ORDER BY rowid",
        )
        .expect("prepare")
        .query_map([table], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("dependents")
        .collect::<Result<_, _>>()
        .expect("dependent");
    for (name, _) in &dependents {
        if let Some(name) = name {
            let quoted = name.replace('"', "\"\"");
            conn.execute_batch(&format!("DROP TRIGGER \"{quoted}\""))
                .expect("suspend fixture trigger");
        }
    }
    conn.execute_batch(&format!(
        "CREATE TABLE older_{table} {older};
         DROP TABLE {table};
         ALTER TABLE older_{table} RENAME TO {table};"
    ))
    .unwrap_or_else(|error| panic!("{table}: {error}"));
    for (_, dependent) in dependents {
        conn.execute_batch(&dependent)
            .unwrap_or_else(|error| panic!("{table}: {dependent}: {error}"));
    }
}

/// Each older shape a rebuild makes is found due at the step that owes it,
/// upgrades as before, and is current after.
#[tokio::test]
async fn an_older_rebuilt_table_is_due_at_its_step_and_current_after_the_open() {
    for older in &OLDER_TABLES {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_current(&path, CORPUS).await;
        // These repairs all precede the corpus endpoint step on a real open.
        rusqlite::Connection::open(&path)
            .expect("open corpus fixture")
            .execute_batch(
                "DROP TRIGGER head_nodes_INSERT;
                 DROP TRIGGER head_nodes_DELETE;
                 DROP TRIGGER head_nodes_update_OLD;
                 DROP TRIGGER head_nodes_update_NEW;
                 DROP TRIGGER head_edges_INSERT;
                 DROP TRIGGER head_edges_DELETE;
                 DROP TRIGGER head_edges_update_OLD;
                 DROP TRIGGER head_edges_update_NEW;
                 DROP TABLE corpus_head_counts;
                 DROP INDEX idx_edges_head_from;
                 DROP INDEX idx_edges_head_to;
                 DROP TRIGGER nodes_delete_incident_edges;
                 DROP INDEX idx_edges_from_row;
                 DROP INDEX idx_edges_to_row;
                 ALTER TABLE edges DROP COLUMN from_row;
                 ALTER TABLE edges DROP COLUMN to_row;",
            )
            .expect("restore the pre-endpoint shape");
        rebuild_with_cuts(&path, older.table, older.cuts);
        due_then_current_after_the_open(&path, CORPUS, older.due, older.due).await;
    }
}

/// The probe hands back the board format it read inside its own read, the
/// one the open records when no step runs.
#[tokio::test]
async fn the_probe_hands_back_the_format_it_read() {
    for shape in board_shapes() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_current(&path, shape).await;
        let store = open(&path, shape).await;
        let probing = store.clone();
        let read = store
            .conn
            .with_conn(move |conn| probing.schema_probe(conn))
            .await
            .expect("probe");
        assert_eq!(read, (Probe::Current, format_of(shape)), "{}", shape.name);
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
    assert_eq!(probe(&store).await, Probe::Due("schema stamp"));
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

/// Each line of `schema_steps`, and the look the probe holds for it. A step added to `schema_steps` fails this test until
/// its look is in `schema_looks` and listed here: without the look a file
/// owing only that step would be called current and never get it.
const STEP_LOOKS: [(&str, Option<&str>); 32] = [
    ("let format = read_board_format(conn, self.role)?;", None),
    ("let layout = layout_of(format);", None),
    // Refuses a Lean file and writes nothing, so it holds no look.
    ("refuse_lean(format, \"the Legacy schema steps\")?;", None),
    ("stamp_fresh_file(conn, self.role)?;", Some("schema stamp")),
    (
        "conn.execute_batch(SCHEMA_SQL.get(layout))?;",
        Some("core tables"),
    ),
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
        "conn.execute_batch(HIGH_WATER_INDEX_SQL.get(layout))?;",
        Some("high-water indexes"),
    ),
    (
        "conn.execute_batch(OPEN_NODE_INDEX_SQL.get(layout))?;",
        Some("open node index"),
    ),
    (
        "ensure_open_edge_into_index(conn, layout)?;",
        Some("open edge index"),
    ),
    (
        "conn.execute_batch(ENRICHMENT_INDEX_SQL)?;",
        Some("enrichment indexes"),
    ),
    (
        "ensure_search_schema_for(conn, layout, format)?;",
        Some("keyword index"),
    ),
    (
        "self.ensure_vector_schema_ungated(conn, layout)?;",
        Some("vector index"),
    ),
    ("for table in [\"nodes\", \"edges\"] {", None),
    (
        "conn.execute_batch(&snapshot_trigger_sql(layout, table))?;",
        Some("snapshot triggers"),
    ),
    ("}", None),
    ("if self.role == StoreRole::Corpus {", None),
    (
        "ensure_endpoint_rows(conn)?;",
        Some("corpus edge endpoints"),
    ),
    (
        "conn.execute_batch(&guard_indexes(layout))?;",
        Some("corpus guard indexes"),
    ),
    (
        "crate::head_counts::ensure(conn, layout)?;",
        Some("corpus HEAD counts"),
    ),
    ("}", None),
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
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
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

/// SQL the name reader must not be misled by: comments of either kind,
/// words inside a string, and a schema qualifier before the name.
#[test]
fn the_guarded_names_skip_comments_and_strings_and_read_past_a_qualifier() {
    let cases: [(&str, &str, &[&str], &[&str]); 6] = [
        (
            "a block comment",
            "/* CREATE TABLE IF NOT EXISTS hidden (x); */ CREATE TABLE IF NOT EXISTS a (x);",
            &["a"],
            &[],
        ),
        (
            "a block comment over lines",
            "/*\n DROP INDEX IF EXISTS hidden;\n*/\nDROP INDEX IF EXISTS b;",
            &[],
            &["b"],
        ),
        (
            "dashes inside a string",
            "CREATE TABLE IF NOT EXISTS a (x TEXT DEFAULT '--'); CREATE INDEX IF NOT EXISTS b ON a (x);",
            &["a", "b"],
            &[],
        ),
        (
            "words inside a string",
            "CREATE TABLE IF NOT EXISTS a (x TEXT DEFAULT 'IF NOT EXISTS z; DROP INDEX IF EXISTS y');",
            &["a"],
            &[],
        ),
        (
            "a schema qualifier",
            "CREATE TABLE IF NOT EXISTS main.a (x); DROP INDEX IF EXISTS main.b;",
            &["a"],
            &["b"],
        ),
        (
            "a quoted schema qualifier",
            "CREATE TABLE IF NOT EXISTS \"main\".\"a\" (x);",
            &["a"],
            &[],
        ),
    ];
    for (name, sql, made, dropped) in cases {
        let (found_made, found_dropped) = crate::schema::guarded_object_names(sql);
        assert_eq!(found_made, made, "{name}");
        assert_eq!(found_dropped, dropped, "{name}");
    }
}

/// SQLite names match whatever their case, so the look does too: an object
/// made under one case is present under another.
#[test]
fn the_object_look_matches_names_in_any_case() {
    let conn = rusqlite::Connection::open_in_memory().expect("open");
    conn.execute_batch("CREATE TABLE Mixed (x); CREATE INDEX Idx_Mixed ON Mixed (x);")
        .expect("objects");
    let cases: [(&str, &str, bool); 3] = [
        ("a table made", "CREATE TABLE IF NOT EXISTS mixed (x)", true),
        (
            "an index made",
            "CREATE INDEX IF NOT EXISTS IDX_MIXED ON mixed (x)",
            true,
        ),
        ("an index dropped", "DROP INDEX IF EXISTS idx_mixed", false),
    ];
    for (name, sql, current) in cases {
        assert_eq!(
            crate::schema::objects_current(&conn, sql).expect("look"),
            current,
            "{name}"
        );
    }
}

/// A failed look keeps its own error even when the read's rollback fails
/// too; a look that passed reports the rollback's error.
#[test]
fn a_failed_look_keeps_its_own_error_when_the_rollback_fails_too() {
    let conn = rusqlite::Connection::open_in_memory().expect("open");
    let cases: [(&str, bool, &str); 2] = [
        ("a failed look", true, "the look's own error"),
        ("a passing look", false, "no transaction is active"),
    ];
    for (name, look_fails, wanted) in cases {
        let probed = crate::schema::probe_in_one_read(&conn, |read| {
            // Ending the read here makes its rollback fail.
            read.execute_batch("COMMIT")?;
            if look_fails {
                Err(SqliteError::CorruptRow("the look's own error".into()))
            } else {
                Ok(None)
            }
        });
        let error = probed.expect_err(name).to_string();
        assert!(error.contains(wanted), "{name}: {error}");
    }
}

/// A receipt look's name, and the one format its step runs on (`None`: both).
type ReceiptLook = (&'static str, Option<BoardFormat>);

/// Each line of `receipt_steps`, and the look the receipt probe holds for
/// it with the format it runs on (`None`: both). A step added to
/// `receipt_steps` fails this test until its look is in `receipt_looks` and
/// listed here.
const RECEIPT_STEP_LOOKS: [(&str, Option<ReceiptLook>); 10] = [
    (
        "ensure_work_board_read_indexes(conn)?;",
        Some(("board read indexes", None)),
    ),
    ("if format == BoardFormat::Compact {", None),
    (
        "conn.execute_batch(&compact_receipt_schema_sql())?;",
        Some(("compact receipt tables", Some(BoardFormat::Compact))),
    ),
    (
        "crate::work_notices::ensure_schema(conn)?;",
        Some(("notices table", Some(BoardFormat::Compact))),
    ),
    ("} else {", None),
    (
        "ensure_work_receipt_projection(conn)?;",
        Some(("receipt projections", Some(BoardFormat::Legacy))),
    ),
    (
        "crate::work_embedding_jobs::ensure_schema(conn)?;",
        Some(("embedding jobs", Some(BoardFormat::Legacy))),
    ),
    (
        "crate::board_embed_queue::ensure_board_embed_queue(conn, layout)?;",
        Some(("embedding queue", Some(BoardFormat::Legacy))),
    ),
    ("}", None),
    ("Ok(())", None),
];

#[test]
fn every_receipt_step_has_a_look_in_the_receipt_probe() {
    let source = include_str!("schema.rs");
    let body = source
        .split("fn receipt_steps(")
        .nth(1)
        .and_then(|rest| rest.split_once(") -> Result<(), SqliteError> {\n"))
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map(|(body, _)| body)
        .expect("the body of receipt_steps");
    let lines: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect();
    let listed: Vec<&str> = RECEIPT_STEP_LOOKS.iter().map(|(line, _)| *line).collect();
    assert_eq!(
        lines, listed,
        "a receipt step changed; give it a probe look"
    );

    for format in [BoardFormat::Legacy, BoardFormat::Compact] {
        let looks: Vec<&str> = crate::schema::receipt_looks(format)
            .into_iter()
            .map(|(step, _)| step)
            .collect();
        let wanted: Vec<&str> = RECEIPT_STEP_LOOKS
            .iter()
            .filter_map(|(_, look)| *look)
            .filter(|(_, only)| only.is_none_or(|only| only == format))
            .map(|(look, _)| look)
            .collect();
        assert_eq!(looks, wanted, "{format:?}");
    }
}

/// The names the receipt looks read from the batches' own text, so a
/// statement added to one of them is looked for by name.
#[test]
fn the_receipt_looks_read_every_name_their_batches_make_and_drop() {
    let read_indexes = crate::schema::work_board_read_indexes_sql();
    let compact = crate::schema::compact_receipt_schema_sql();
    let cases: [(&str, &str, &[&str], &[&str]); 3] = [
        (
            "read indexes",
            &read_indexes,
            &[
                "idx_work_card_open_place",
                "idx_work_card_live",
                "idx_work_on_into",
                "idx_work_answers_into",
                "idx_work_requests",
            ],
            &["idx_work_card_place"],
        ),
        (
            "compact receipt tables",
            &compact,
            &[
                "work_receipts",
                "idx_work_receipts_recipient",
                "idx_work_receipts_seq",
                "idx_work_receipts_recipient_seq",
                "work_receipts_first_wins",
                "work_change_floor",
                "work_change_floor_never_falls",
                "work_receipts_removed_raise_floor",
            ],
            &[],
        ),
        (
            "notices table",
            crate::work_notices::TABLE_SQL,
            &["work_notices"],
            &[],
        ),
    ];
    for (name, sql, made, dropped) in cases {
        let (found_made, found_dropped) = crate::schema::guarded_object_names(sql);
        assert_eq!(found_made, made, "{name}");
        assert_eq!(found_dropped, dropped, "{name}");
    }
}

/// What the stand-in guard says when it refuses a leave.
const REFUSAL: &str = "the test guard refuses the leave";

/// A stand-in for the upgrade guard: it counts each ask for leave, then lends
/// the real guard's leave or refuses.
struct SpyGuard {
    asked: AtomicUsize,
    refuses: bool,
}

impl SpyGuard {
    fn new(refuses: bool) -> Arc<Self> {
        Arc::new(Self {
            asked: AtomicUsize::new(0),
            refuses,
        })
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }
}

impl AskLeave for SpyGuard {
    fn ask_leave(
        &self,
        conn: &mut rusqlite::Connection,
        probe: &dyn Fn(&rusqlite::Connection) -> Result<Probe<&'static str>, SqliteError>,
        steps: &mut dyn FnMut(&mut rusqlite::Connection, &UpgradeLeave) -> Result<(), SqliteError>,
    ) -> Result<(), SqliteError> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        if self.refuses {
            return Err(SqliteError::CorruptRow(REFUSAL.to_owned()));
        }
        UpgradeGuard.ask_leave(conn, probe, steps)
    }
}

/// What a door must leave as it was: every object's name and text, as a
/// second connection reads them, with that connection's count of commits.
#[derive(Debug, PartialEq, Eq)]
struct FileState {
    master: Vec<(String, Option<String>)>,
    data_version: i64,
}

fn file_state(watcher: &rusqlite::Connection) -> FileState {
    let mut stmt = watcher
        .prepare("SELECT name, sql FROM sqlite_master ORDER BY type, name")
        .expect("master");
    let master = stmt
        .query_map((), |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("master rows")
        .collect::<Result<_, _>>()
        .expect("master rows");
    let data_version = watcher
        .query_row("PRAGMA data_version", (), |row| row.get(0))
        .expect("data_version");
    FileState {
        master,
        data_version,
    }
}

/// How a door case's file starts.
enum Start {
    /// Stamped Lean and nothing else, as test support makes it.
    Stamped,
    /// Opened once by this build, then changed by the statement, if any.
    Opened(Option<&'static str>),
}

/// One Lean file shape and whether the Lean door owes it a write.
struct LeanCase {
    name: &'static str,
    start: Start,
    owes: bool,
}

const LEAN_CASES: [LeanCase; 4] = [
    LeanCase {
        name: "a current Lean file",
        start: Start::Opened(None),
        owes: false,
    },
    LeanCase {
        name: "a Lean file just stamped",
        start: Start::Stamped,
        owes: true,
    },
    LeanCase {
        name: "a Lean file missing one of its own objects",
        start: Start::Opened(Some("DROP INDEX idx_gone_seq")),
        owes: true,
    },
    LeanCase {
        name: "a Lean file missing a keyword-index trigger",
        start: Start::Opened(Some("DROP TRIGGER board_text_ai")),
        owes: true,
    },
];

async fn make_lean(path: &Path, start: &Start) {
    hylla_test_support::board_format::create_lean_at(path).expect("lean file");
    if let Start::Opened(older) = start {
        SqliteStorage::open_local_as(path, StoreRole::Work)
            .await
            .expect("open")
            .ensure_schema()
            .await
            .expect("first open");
        if let Some(sql) = older {
            rusqlite::Connection::open(path)
                .expect("raw")
                .execute_batch(sql)
                .expect("an older shape");
        }
    }
}

/// Runs the Lean door on the file at `path` behind `guard`.
async fn lean_door(path: &Path, guard: &Arc<SpyGuard>) -> Result<(), SqliteError> {
    let store = SqliteStorage::open_local_as(path, StoreRole::Work)
        .await
        .expect("open");
    let guard = Arc::clone(guard);
    store
        .conn
        .with_conn(move |conn| crate::schema::lean_door(conn, &*guard))
        .await
}

async fn lean_probe(path: &Path) -> Probe<&'static str> {
    let layout = crate::window::Layout::NullOpen;
    SqliteStorage::open_local_as(path, StoreRole::Work)
        .await
        .expect("open")
        .conn
        .with_conn(move |conn| crate::schema::lean_probe(conn, layout))
        .await
        .expect("lean probe")
}

/// The Lean door asks the guard for leave exactly when it owes the file a
/// write. A current file is read alone: no leave is asked, and the door
/// passes while a rival holds the write lock and leaves the file as it was.
#[tokio::test]
async fn the_lean_door_asks_for_leave_exactly_when_it_owes_a_write() {
    for case in &LEAN_CASES {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        make_lean(&path, &case.start).await;
        let watcher = rusqlite::Connection::open(&path).expect("watcher");
        let before = file_state(&watcher);
        let rival = (!case.owes).then(|| rival_holding_the_write_lock(&path));
        let guard = SpyGuard::new(false);
        let ran = lean_door(&path, &guard).await;
        drop(rival);
        assert!(ran.is_ok(), "{}: {ran:?}", case.name);
        assert_eq!(guard.asked(), usize::from(case.owes), "{}", case.name);
        if case.owes {
            assert_eq!(lean_probe(&path).await, Probe::Current, "{}", case.name);
        } else {
            assert_eq!(file_state(&watcher), before, "{}", case.name);
        }
    }
}

/// A guard that refuses the leave stops the Lean door: its error is the
/// refusal, and the file is left as it was.
#[tokio::test]
async fn a_refused_leave_stops_the_lean_door_and_leaves_the_file_as_it_was() {
    for case in LEAN_CASES.iter().filter(|case| case.owes) {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        make_lean(&path, &case.start).await;
        let watcher = rusqlite::Connection::open(&path).expect("watcher");
        let before = file_state(&watcher);
        let guard = SpyGuard::new(true);
        let refused = lean_door(&path, &guard).await;
        assert!(
            matches!(&refused, Err(SqliteError::CorruptRow(text)) if text == REFUSAL),
            "{}: {refused:?}",
            case.name
        );
        assert_eq!(guard.asked(), 1, "{}", case.name);
        assert_eq!(file_state(&watcher), before, "{}", case.name);
    }
}

/// One vector file shape: the shape this build made, a statement that makes
/// it older, the width the door's handle is configured at, and whether the
/// vector door owes it a write.
struct VectorCase {
    name: &'static str,
    made: &'static Shape,
    older: Option<&'static str>,
    dim: Option<u32>,
    owes: bool,
}

const VECTOR_CASES: [VectorCase; 5] = [
    VectorCase {
        name: "a current corpus file with vectors",
        made: &CURRENT_SHAPES[1],
        older: None,
        dim: Some(4),
        owes: false,
    },
    VectorCase {
        name: "a current corpus file with no vectors",
        made: &CURRENT_SHAPES[0],
        older: None,
        dim: None,
        owes: false,
    },
    VectorCase {
        name: "a current compact board file with vectors",
        made: &CURRENT_SHAPES[5],
        older: None,
        dim: Some(4),
        owes: false,
    },
    VectorCase {
        name: "a corpus file given its first width",
        made: &CURRENT_SHAPES[0],
        older: None,
        dim: Some(4),
        owes: true,
    },
    VectorCase {
        name: "a corpus file missing a vector snapshot trigger",
        made: &CURRENT_SHAPES[1],
        older: Some("DROP TRIGGER node_embeddings_snapshot_ai"),
        dim: Some(4),
        owes: true,
    },
];

async fn make_vector_file(path: &Path, case: &VectorCase) {
    make_current(path, case.made).await;
    if let Some(sql) = case.older {
        rusqlite::Connection::open(path)
            .expect("raw")
            .execute_batch(sql)
            .expect("an older shape");
    }
}

async fn vector_store(path: &Path, case: &VectorCase) -> SqliteStorage {
    let store = SqliteStorage::open_local_as(path, case.made.role)
        .await
        .expect("open");
    if let Some(dim) = case.dim {
        store
            .configure_embedding_dim(NonZeroU32::new(dim).expect("width"))
            .expect("width");
    }
    store
}

/// Runs the vector door on the file at `path` behind `guard`.
async fn vector_door(
    path: &Path,
    case: &VectorCase,
    guard: &Arc<SpyGuard>,
) -> Result<(), SqliteError> {
    let store = vector_store(path, case).await;
    let door = store.clone();
    let guard = Arc::clone(guard);
    store
        .conn
        .with_conn(move |conn| {
            door.vector_schema_door(conn, crate::window::Layout::NullOpen, &*guard)
        })
        .await
}

async fn vector_probe(path: &Path, case: &VectorCase) -> Probe<&'static str> {
    let store = vector_store(path, case).await;
    let probing = store.clone();
    store
        .conn
        .with_conn(move |conn| probing.vector_schema_probe(conn, crate::window::Layout::NullOpen))
        .await
        .expect("vector probe")
}

/// The vector door asks the guard for leave exactly when it owes the file a
/// write. A current file is read alone: no leave is asked, and the door
/// passes while a rival holds the write lock and leaves the file as it was.
#[tokio::test]
async fn the_vector_door_asks_for_leave_exactly_when_it_owes_a_write() {
    for case in &VECTOR_CASES {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_vector_file(&path, case).await;
        let watcher = rusqlite::Connection::open(&path).expect("watcher");
        let before = file_state(&watcher);
        let rival = (!case.owes).then(|| rival_holding_the_write_lock(&path));
        let guard = SpyGuard::new(false);
        let ran = vector_door(&path, case, &guard).await;
        drop(rival);
        assert!(ran.is_ok(), "{}: {ran:?}", case.name);
        assert_eq!(guard.asked(), usize::from(case.owes), "{}", case.name);
        if case.owes {
            assert_eq!(
                vector_probe(&path, case).await,
                Probe::Current,
                "{}",
                case.name
            );
        } else {
            assert_eq!(file_state(&watcher), before, "{}", case.name);
        }
    }
}

/// A guard that refuses the leave stops the vector door: its error is the
/// refusal, and the file is left as it was.
#[tokio::test]
async fn a_refused_leave_stops_the_vector_door_and_leaves_the_file_as_it_was() {
    for case in VECTOR_CASES.iter().filter(|case| case.owes) {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("store.db");
        make_vector_file(&path, case).await;
        let watcher = rusqlite::Connection::open(&path).expect("watcher");
        let before = file_state(&watcher);
        let guard = SpyGuard::new(true);
        let refused = vector_door(&path, case, &guard).await;
        assert!(
            matches!(&refused, Err(SqliteError::CorruptRow(text)) if text == REFUSAL),
            "{}: {refused:?}",
            case.name
        );
        assert_eq!(guard.asked(), 1, "{}", case.name);
        assert_eq!(file_state(&watcher), before, "{}", case.name);
    }
}
