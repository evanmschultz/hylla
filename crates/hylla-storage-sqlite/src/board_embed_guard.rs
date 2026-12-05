//! The file's own refusal of a board vector the embedding worker did not
//! write.
//!
//! In a scope the worker has claimed, which is a scope with a
//! `board_embed_state` row, two triggers on `node_embeddings` refuse an open
//! content vector of a board text node when it is new, rewritten, or a
//! closed one made open again, unless the scope has a row in
//! `board_embed_pass`. Only the worker's publish writes that row, and it
//! deletes it in the same transaction, so no other connection ever sees one.
//! A program built before the worker stores vectors from inside a search,
//! with no fence: such a vector could be of another model after a change of
//! model, or of a piece the worker holds back. The file refuses it.
//!
//! In a claimed scope this refuses every writer of a board content vector
//! but the publish: `apply_embedding_outcomes` and
//! `apply_embedding_outcomes_before`, the work embedding job's publish, the
//! ingest checkpoint and its undo, the test writers `upsert_node_embedding`
//! and `upsert_node_embedding_facet`, and raw SQL. Not guarded: a scope with
//! no state row, a vector of any other kind of node, the summary facet, a
//! delete, and the close of a window.
//!
//! `RAISE(ABORT)` undoes only the statement that fired it. The rest of a
//! refused program's write is undone because that program then drops its
//! transaction on the error, not because of the trigger.
//!
//! The pass test comes first, so the publish pays one primary-key seek of
//! `board_embed_pass` per vector it writes. A plain write of a vector in an
//! unclaimed scope pays two seeks, and in a claimed scope three.

use rusqlite::{Connection, TransactionBehavior};

use crate::SqliteError;
use crate::board_embed_state::ScopeKey;
use crate::window::{Layout, in_layout};

/// What a refused program shows its user.
const REFUSAL: &str =
    "board vectors are written only by the embedding worker; restart this program";

const PASS_TABLE: &str = "board_embed_pass";

const PASS_TABLE_SQL: &str = concat!(
    "CREATE TABLE IF NOT EXISTS board_embed_pass (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    uuid TEXT NOT NULL ",
    hylla_sqlite::uuid_v4_default!(),
    ",
    PRIMARY KEY (scope_kind, artifact_id, branch)
) WITHOUT ROWID"
);

/// The columns that make an open vector row a different vector when one of
/// them changes; `uuid` is the only one left out.
const VECTOR_COLUMNS: [&str; 8] = [
    "scope_kind",
    "artifact_id",
    "branch",
    "node_id",
    "facet",
    "embedding",
    "snapshot_start",
    "snapshot_end",
];

/// The new row is an open content vector. Tested before any lookup, so a
/// close or a summary vector costs no seek.
pub(crate) fn open_content(layout: Layout) -> String {
    format!(
        concat!("NEW.facet = '{}' AND ", "{open_new}"),
        hylla_storage::EmbeddingFacet::Content.as_str(),
        open_new = in_layout!(layout, |w| w::open!("NEW."))
    )
}

/// The scope holds no pass, the worker has claimed it, and the node is board
/// text. The pass is tested first, so the publish stops after one seek.
fn unfenced() -> String {
    let scope = |t: &str| {
        format!(
            "{t}.scope_kind = NEW.scope_kind AND {t}.artifact_id = NEW.artifact_id AND {t}.branch = NEW.branch"
        )
    };
    format!(
        "NOT EXISTS (SELECT 1 FROM board_embed_pass p WHERE {p})
    AND EXISTS (SELECT 1 FROM board_embed_state s WHERE {s})
    AND EXISTS (SELECT 1 FROM nodes n WHERE {n} AND n.node_id = NEW.node_id AND n.kind IN ({kinds}))",
        p = scope("p"),
        s = scope("s"),
        n = scope("n"),
        kinds = crate::board_embed_generation::kinds(),
    )
}

/// The two triggers as `(name, definition)`, each definition the exact text
/// `sqlite_master` stores, so an up-to-date file compares equal and writes
/// nothing. An update is guarded only when it makes the open row another
/// vector, or opens a closed one; a close or a `uuid` change passes.
pub(crate) fn triggers(layout: Layout) -> [(&'static str, String); 2] {
    let raise = format!("SELECT RAISE(ABORT, '{REFUSAL}');");
    let changed = VECTOR_COLUMNS
        .iter()
        .filter(|column| **column != crate::window::END)
        .map(|column| format!("NEW.{column} IS NOT OLD.{column}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    [
        (
            "board_embed_guard_ai",
            format!(
                "CREATE TRIGGER board_embed_guard_ai BEFORE INSERT ON node_embeddings WHEN {open}
    AND {unfenced} BEGIN
    {raise}
END",
                open = open_content(layout),
                unfenced = unfenced()
            ),
        ),
        (
            "board_embed_guard_au",
            format!(
                "CREATE TRIGGER board_embed_guard_au BEFORE UPDATE OF {columns} ON node_embeddings WHEN {open}
    AND ({reopened} OR {changed})
    AND {unfenced} BEGIN
    {raise}
END",
                columns = VECTOR_COLUMNS.join(", "),
                reopened = in_layout!(layout, |w| w::closed!("OLD.")),
                open = open_content(layout),
                unfenced = unfenced()
            ),
        ),
    ]
}

/// Whether the file holds the table the triggers guard and every table they
/// read but the pass table, which the guard makes itself.
fn applies(conn: &Connection) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT count(*) = 3 FROM sqlite_master
         WHERE type = 'table' AND name IN ('node_embeddings', 'board_embed_state', 'nodes')",
        [],
        |row| row.get(0),
    )?)
}

/// Whether the pass table and both triggers are in the file as written.
fn current(conn: &Connection, layout: Layout) -> Result<bool, SqliteError> {
    let wanted = triggers(layout);
    let mut stmt = conn.prepare(
        "SELECT type, name, sql FROM sqlite_master
         WHERE (type = 'table' AND name = ?1) OR (type = 'trigger' AND name IN (?2, ?3))",
    )?;
    let mut rows = stmt.query((PASS_TABLE, wanted[0].0, wanted[1].0))?;
    let (mut table, mut matching) = (false, 0);
    while let Some(row) = rows.next()? {
        let (kind, name, sql): (String, String, Option<String>) =
            (row.get(0)?, row.get(1)?, row.get(2)?);
        if kind == "table" {
            table = true;
        } else if wanted
            .iter()
            .any(|(want, text)| *want == name && sql.as_deref() == Some(text.as_str()))
        {
            matching += 1;
        }
    }
    Ok(table && matching == wanted.len())
}

/// Whether the guard is in place, or the file has nothing it could guard yet.
pub(crate) fn guard_in_place(conn: &Connection, layout: Layout) -> Result<bool, SqliteError> {
    Ok(!applies(conn)? || current(conn, layout)?)
}

/// Makes the pass table, and remakes a trigger whose text differs, in the
/// caller's transaction. A file with no vector table or no worker table gets
/// nothing: the triggers would read a table that is not there.
pub(crate) fn ensure_guard(conn: &Connection, layout: Layout) -> Result<(), SqliteError> {
    if guard_in_place(conn, layout)? {
        return Ok(());
    }
    conn.execute_batch(PASS_TABLE_SQL)?;
    for (name, wanted) in triggers(layout) {
        if crate::schema::trigger_sql(conn, name)?.as_deref() != Some(wanted.as_str()) {
            conn.execute_batch(&format!("DROP TRIGGER IF EXISTS {name}; {wanted};"))?;
        }
    }
    Ok(())
}

/// [`ensure_guard`] for a connection outside any transaction. A file whose
/// guard is in place takes no lock; otherwise one immediate transaction
/// makes it, so two handles cannot both remake a trigger.
pub(crate) fn ensure_guard_at_open(
    conn: &mut Connection,
    layout: Layout,
) -> Result<(), SqliteError> {
    if guard_in_place(conn, layout)? {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    ensure_guard(&tx, layout)?;
    Ok(tx.commit()?)
}

/// Runs `write` with the pass row of `key`'s scope present, then deletes the
/// row, in the caller's transaction, whether `write` succeeded or not. The
/// caller must have run [`ensure_guard`] in the same transaction.
pub(crate) fn with_pass<T>(
    tx: &Connection,
    key: &ScopeKey,
    write: impl FnOnce() -> Result<T, SqliteError>,
) -> Result<T, SqliteError> {
    let scope = (key.kind, &key.artifact, &key.branch);
    tx.execute(
        "INSERT INTO board_embed_pass (scope_kind, artifact_id, branch) VALUES (?1, ?2, ?3)
         ON CONFLICT DO NOTHING",
        scope,
    )?;
    let written = write();
    tx.execute(
        "DELETE FROM board_embed_pass WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
        scope,
    )?;
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guarded_file(path: &std::path::Path) -> Connection {
        let conn = Connection::open(path).expect("open");
        conn.execute_batch(&format!(
            "CREATE TABLE nodes (scope_kind TEXT, artifact_id TEXT, branch TEXT, node_id TEXT,
                 kind TEXT, snapshot_start INTEGER, snapshot_end INTEGER);
             CREATE TABLE node_embeddings (scope_kind TEXT, artifact_id TEXT, branch TEXT,
                 node_id TEXT, facet TEXT, embedding BLOB, snapshot_start INTEGER,
                 snapshot_end INTEGER, uuid TEXT);
             {};",
            crate::board_embed_state::TABLE_SQL
        ))
        .expect("tables");
        conn
    }

    /// The open and closed tests come from the window home, and each stored
    /// trigger keeps its text, so an existing file sees no changed definition.
    #[test]
    fn the_guard_triggers_keep_their_stored_text() {
        let layout = crate::window::Layout::NullOpen;
        let facet = hylla_storage::EmbeddingFacet::Content.as_str();
        let open = format!("NEW.facet = '{facet}' AND NEW.snapshot_end IS NULL");
        assert_eq!(open_content(layout), open);
        let changed = [
            "scope_kind",
            "artifact_id",
            "branch",
            "node_id",
            "facet",
            "embedding",
            "snapshot_start",
        ]
        .map(|column| format!("NEW.{column} IS NOT OLD.{column}"))
        .join(" OR ");
        let [_, (_, update)] = triggers(layout);
        assert_eq!(
            update,
            format!(
                "CREATE TRIGGER board_embed_guard_au BEFORE UPDATE OF {columns} ON node_embeddings WHEN {open}
    AND (OLD.snapshot_end IS NOT NULL OR {changed})
    AND {unfenced} BEGIN
    SELECT RAISE(ABORT, '{REFUSAL}');
END",
                columns = VECTOR_COLUMNS.join(", "),
                unfenced = unfenced()
            )
        );
    }

    #[test]
    fn every_guard_trigger_is_named_for_the_guard() {
        let layout = crate::window::Layout::NullOpen;
        for (name, sql) in triggers(layout) {
            assert!(name.starts_with("board_embed_guard_"), "{name}");
            assert!(
                sql.starts_with(&format!("CREATE TRIGGER {name} ")),
                "{name}"
            );
        }
    }

    /// A file with no worker table gets no guard, as its triggers would read
    /// a table that is not there.
    #[test]
    fn a_file_with_no_worker_table_gets_no_guard() {
        let layout = crate::window::Layout::NullOpen;
        let mut conn = Connection::open_in_memory().expect("open");
        conn.execute_batch(
            "CREATE TABLE nodes (node_id TEXT);
             CREATE TABLE node_embeddings (node_id TEXT);",
        )
        .expect("tables");
        ensure_guard_at_open(&mut conn, layout).expect("ensure");
        let objects: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE name LIKE 'board_embed_%'",
                [],
                |row| row.get(0),
            )
            .expect("count");
        assert_eq!(objects, 0);
    }

    /// Every trigger is stored as written, so a file whose guard is current
    /// takes no lock: the second ensure runs while another connection holds
    /// the write lock.
    #[test]
    fn every_guard_trigger_is_as_written() {
        let layout = crate::window::Layout::NullOpen;
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("board.db");
        let mut conn = guarded_file(&path);
        ensure_guard_at_open(&mut conn, layout).expect("first");
        assert!(
            current(&conn, layout).expect("current"),
            "stored as written"
        );
        let holder = Connection::open(&path).expect("holder");
        holder
            .execute_batch("BEGIN IMMEDIATE")
            .expect("hold the lock");
        ensure_guard_at_open(&mut conn, layout).expect("a current guard needs no lock");
        holder.execute_batch("ROLLBACK").expect("release");
    }

    /// A trigger whose text differs is remade; the other stays.
    #[test]
    fn a_trigger_of_other_text_is_remade() {
        let layout = crate::window::Layout::NullOpen;
        let dir = tempfile::tempdir().expect("dir");
        let mut conn = guarded_file(&dir.path().join("board.db"));
        ensure_guard_at_open(&mut conn, layout).expect("first");
        conn.execute_batch(
            "DROP TRIGGER board_embed_guard_au;
             CREATE TRIGGER board_embed_guard_au BEFORE UPDATE ON node_embeddings BEGIN SELECT 1; END;",
        )
        .expect("an old text");
        assert!(!current(&conn, layout).expect("current"));
        ensure_guard_at_open(&mut conn, layout).expect("again");
        assert!(current(&conn, layout).expect("current"));
    }
}
