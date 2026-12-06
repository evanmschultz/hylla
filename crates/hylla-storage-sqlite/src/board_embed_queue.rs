//! The queue of board text that waits for a vector: `board_embed_queue`, one
//! row per open version of a card, comment, question, answer or outcome.
//!
//! Triggers on `nodes` keep it in the same write as the text, so no write can
//! leave a piece of text out and no closed version stays queued. A row is
//! keyed on the node's scope, id and `snapshot_start`, never on `rowid`, so a
//! full `VACUUM` leaves every key true. A file whose rows predate the queue
//! is not filled here: the queue holds only what was written since.

use hylla_model::{NodeId, Scope, Snapshot};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::window::Layout;
use crate::{SqliteError, SqliteStorage, scope_columns};

/// `next_try_ms` has two meanings. On a waiting row it is when the row is
/// due again. On a failed row it is when the row was marked failed, on the
/// worker's clock: the failed list's order and the daily retry read it. A
/// row marked failed before that time was kept holds the failure time plus
/// its last short wait instead.
const TABLE_SQL: &str = concat!(
    "CREATE TABLE IF NOT EXISTS board_embed_queue (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    snapshot_start INTEGER NOT NULL,
    state TEXT NOT NULL DEFAULT 'waiting' CHECK (state IN ('waiting','failed','too_long')),
    tries INTEGER NOT NULL DEFAULT 0 CHECK (tries >= 0),
    last_error TEXT,
    next_try_ms INTEGER,
    uuid TEXT NOT NULL ",
    hylla_sqlite::uuid_v4_default!(),
    ",
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
) WITHOUT ROWID"
);

const DUE_INDEX: &str = "idx_board_embed_queue_due";

/// Whether row `r` waits for a vector: a row the keyword index holds, less a
/// file and a run's step, which carry no text of their own to embed. Bad JSON
/// is guarded first, as the keyword index guards it.
pub(crate) fn qualifies(layout: Layout, r: &str) -> String {
    format!(
        "({} AND {r}.kind <> 'work.attachment' AND CASE WHEN json_valid({r}.content) THEN {r}.kind <> 'work.card' OR json_extract({r}.content, '$.column') IS NOT NULL ELSE 0 END)",
        crate::board_text::qualifies(layout, r)
    )
}

const KEY_COLUMNS: &str = "scope_kind, artifact_id, branch, node_id, snapshot_start";

/// `r`'s key, as the values of [`KEY_COLUMNS`].
fn key_values(r: &str) -> String {
    format!("{r}.scope_kind, {r}.artifact_id, {r}.branch, {r}.node_id, {r}.snapshot_start")
}

/// The queue row whose key is `r`'s.
fn at_key(r: &str) -> String {
    format!(
        "scope_kind = {r}.scope_kind AND artifact_id = {r}.artifact_id AND branch = {r}.branch AND node_id = {r}.node_id AND snapshot_start = {r}.snapshot_start"
    )
}

/// A key queued again starts over: waiting, no tries, no error, no wait.
const AFRESH: &str = "ON CONFLICT (scope_kind, artifact_id, branch, node_id, snapshot_start) DO UPDATE SET state = 'waiting', tries = 0, last_error = NULL, next_try_ms = NULL";

/// The three triggers as `(name, definition)`, each definition the exact text
/// `sqlite_master` stores, so an up-to-date file compares equal and the open
/// writes nothing. An update that leaves a queued row's name and content as
/// they were keeps its tries and state.
fn triggers(layout: Layout) -> [(&'static str, String); 3] {
    let (new, old) = (qualifies(layout, "NEW"), qualifies(layout, "OLD"));
    let moved = "(OLD.scope_kind IS NOT NEW.scope_kind OR OLD.artifact_id IS NOT NEW.artifact_id OR OLD.branch IS NOT NEW.branch OR OLD.node_id IS NOT NEW.node_id OR OLD.snapshot_start IS NOT NEW.snapshot_start)";
    [
        (
            "board_embed_queue_ai",
            format!(
                "CREATE TRIGGER board_embed_queue_ai AFTER INSERT ON nodes WHEN {new} BEGIN
    INSERT INTO board_embed_queue({KEY_COLUMNS}) VALUES ({}) {AFRESH};
END",
                key_values("NEW")
            ),
        ),
        (
            "board_embed_queue_ad",
            format!(
                "CREATE TRIGGER board_embed_queue_ad AFTER DELETE ON nodes BEGIN
    DELETE FROM board_embed_queue WHERE {};
END",
                at_key("OLD")
            ),
        ),
        (
            "board_embed_queue_au",
            format!(
                "CREATE TRIGGER board_embed_queue_au AFTER UPDATE OF kind, name, content, snapshot_start, snapshot_end ON nodes WHEN ({old}) OR ({new}) BEGIN
    DELETE FROM board_embed_queue WHERE {} AND ({moved} OR NOT {new});
    INSERT INTO board_embed_queue({KEY_COLUMNS}) SELECT {} WHERE {new} AND (NOT {old} OR {moved} OR NEW.name IS NOT OLD.name OR NEW.content IS NOT OLD.content) {AFRESH};
END",
                at_key("OLD"),
                key_values("NEW")
            ),
        ),
    ]
}

fn objects_present(conn: &Connection) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT count(*) = 1 FROM sqlite_master WHERE type = 'table' AND name = 'board_embed_queue'",
        [],
        |row| row.get(0),
    )?)
}

/// The page read's index: a scope's waiting rows, soonest due first, so a
/// page never reads a row that is not due. The text is what `sqlite_master`
/// stores, so a current file compares equal.
const DUE_INDEX_SQL: &str = "CREATE INDEX idx_board_embed_queue_due ON board_embed_queue (scope_kind, artifact_id, branch, coalesce(next_try_ms, 0), node_id, snapshot_start) WHERE state = 'waiting'";

pub(crate) const FAILED_INDEX: &str = "idx_board_embed_queue_failed";

/// The failed list's and the daily retry's index: a scope's failed rows,
/// oldest failure first.
const FAILED_INDEX_SQL: &str = "CREATE INDEX idx_board_embed_queue_failed ON board_embed_queue (scope_kind, artifact_id, branch, coalesce(next_try_ms, 0), node_id, snapshot_start) WHERE state = 'failed'";

/// The queue's indexes as `(name, definition)`.
const INDEXES: [(&str, &str); 2] = [(DUE_INDEX, DUE_INDEX_SQL), (FAILED_INDEX, FAILED_INDEX_SQL)];

fn index_current(conn: &Connection, name: &str, wanted: &str) -> Result<bool, SqliteError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .optional()?;
    Ok(stored.as_deref() == Some(wanted))
}

fn indexes_current(conn: &Connection) -> Result<bool, SqliteError> {
    for (name, wanted) in INDEXES {
        if !index_current(conn, name, wanted)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn triggers_current(conn: &Connection, layout: Layout) -> Result<bool, SqliteError> {
    for (name, wanted) in triggers(layout) {
        if crate::schema::trigger_sql(conn, name)?.as_deref() != Some(wanted.as_str()) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether [`ensure_board_embed_queue`] would write nothing: both tables,
/// both indexes and every trigger as written, and the guard in place.
pub(crate) fn current(conn: &Connection, layout: Layout) -> Result<bool, SqliteError> {
    Ok(objects_present(conn)?
        && crate::board_embed_state::table_present(conn)?
        && indexes_current(conn)?
        && triggers_current(conn, layout)?
        && crate::board_embed_guard::guard_in_place(conn, layout)?)
}

/// Makes the queue, the worker's state table and, on a file with vectors,
/// the worker's guard on a board file. A file that has both tables, both
/// indexes, every trigger as written and the guard in place takes no lock
/// and no write. Otherwise one immediate transaction creates what is missing
/// and remakes an index or a trigger whose text differs.
pub(crate) fn ensure_board_embed_queue(
    conn: &mut Connection,
    layout: Layout,
) -> Result<(), SqliteError> {
    if current(conn, layout)? {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(TABLE_SQL)?;
    tx.execute_batch(crate::board_embed_state::TABLE_SQL)?;
    for (name, wanted) in INDEXES {
        if !index_current(&tx, name, wanted)? {
            tx.execute_batch(&format!("DROP INDEX IF EXISTS {name}; {wanted};"))?;
        }
    }
    for (name, wanted) in triggers(layout) {
        if crate::schema::trigger_sql(&tx, name)?.as_deref() != Some(wanted.as_str()) {
            tx.execute_batch(&format!("DROP TRIGGER IF EXISTS {name}; {wanted};"))?;
        }
    }
    crate::board_embed_guard::ensure_guard(&tx, layout)?;
    tx.commit()?;
    Ok(())
}

/// One queued piece of board text: the node and the version that waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardEmbedWaiting {
    pub node_id: NodeId,
    pub snapshot_start: Snapshot,
    /// Failed tries so far, from which the worker sets its next wait.
    pub tries: u32,
}

/// How many queued rows of a scope are in each state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BoardEmbedCounts {
    pub waiting: u64,
    pub failed: u64,
    pub too_long: u64,
}

/// Written in the due index's own terms, so SQLite walks that index in its
/// order and stops at the first row not due. A row with no wait counts as
/// due at 0.
const PAGE_SQL: &str = "SELECT node_id, snapshot_start, tries FROM board_embed_queue
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND state = 'waiting'
      AND coalesce(next_try_ms, 0) <= ?4
    ORDER BY coalesce(next_try_ms, 0), node_id, snapshot_start
    LIMIT ?5";

const COUNTS_SQL: &str = "SELECT
        count(*) FILTER (WHERE state = 'waiting'),
        count(*) FILTER (WHERE state = 'failed'),
        count(*) FILTER (WHERE state = 'too_long')
    FROM board_embed_queue
    WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3";

impl SqliteStorage {
    /// Up to `limit` waiting rows of `scope` whose next try is due at
    /// `now_ms`, soonest due first (a row with no wait first of all), then
    /// by node id and version.
    ///
    /// # Errors
    /// A file with no queue; a stored id that is not a node id; a try count
    /// past `u32`; storage failure.
    pub async fn board_embed_queue_page(
        &self,
        scope: &Scope,
        now_ms: i64,
        limit: u32,
    ) -> Result<Vec<BoardEmbedWaiting>, SqliteError> {
        let (kind, artifact, branch) = scope_columns(scope);
        let (artifact, branch) = (artifact.to_owned(), branch.to_owned());
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(PAGE_SQL)?;
                let mut rows = statement.query(rusqlite::params![
                    kind,
                    artifact,
                    branch,
                    now_ms,
                    i64::from(limit)
                ])?;
                let mut page = Vec::new();
                while let Some(row) = rows.next()? {
                    let tries: i64 = row.get(2)?;
                    page.push(BoardEmbedWaiting {
                        node_id: crate::reads::parse_node_id(&row.get::<_, String>(0)?)?,
                        snapshot_start: Snapshot::new(row.get(1)?),
                        tries: u32::try_from(tries).map_err(|_| {
                            SqliteError::CorruptRow(format!("board_embed_queue tries {tries}"))
                        })?,
                    });
                }
                drop(rows);
                steps.add(&statement);
                Ok(page)
            })
            .await
    }

    /// How many rows of `scope` wait, failed, or are too long to embed.
    ///
    /// # Errors
    /// A file with no queue; storage failure.
    pub async fn board_embed_queue_counts(
        &self,
        scope: &Scope,
    ) -> Result<BoardEmbedCounts, SqliteError> {
        let (kind, artifact, branch) = scope_columns(scope);
        let (artifact, branch) = (artifact.to_owned(), branch.to_owned());
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(COUNTS_SQL)?;
                let counts =
                    statement.query_row(rusqlite::params![kind, artifact, branch], |row| {
                        let count = |i: usize| row.get::<_, i64>(i).map(|n| n.unsigned_abs());
                        Ok(BoardEmbedCounts {
                            waiting: count(0)?,
                            failed: count(1)?,
                            too_long: count(2)?,
                        })
                    })?;
                steps.add(&statement);
                Ok(counts)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_trigger_is_named_for_the_queue() {
        for (name, sql) in Layout::ALL.into_iter().flat_map(triggers) {
            assert!(name.starts_with("board_embed_queue_"), "{name}");
            assert!(
                sql.starts_with(&format!("CREATE TRIGGER {name} ")),
                "{name}"
            );
        }
    }

    /// The page read walks the due index, already in its order, so rows that
    /// are not due are never read.
    #[test]
    fn the_page_read_uses_the_due_index_and_no_sort() {
        let layout = crate::window::Layout::NullOpen;
        let mut conn = Connection::open_in_memory().expect("open");
        conn.execute_batch(
            "CREATE TABLE nodes (scope_kind TEXT, artifact_id TEXT, branch TEXT, node_id TEXT,
                 kind TEXT, name TEXT, snapshot_start INTEGER, snapshot_end INTEGER, content TEXT);",
        )
        .expect("nodes");
        ensure_board_embed_queue(&mut conn, layout).expect("queue");
        let mut stmt = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {PAGE_SQL}"))
            .expect("plan");
        let plan: Vec<String> = stmt
            .query_map(
                rusqlite::params!["artifact", "hylla.work", "main", 0, 10],
                |row| row.get(3),
            )
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("plan rows");
        println!("QUEUE-PAGE-PLAN {plan:?}");
        assert!(plan.iter().any(|line| line.contains(DUE_INDEX)), "{plan:?}");
        assert!(
            !plan.iter().any(|line| line.contains("TEMP B-TREE")),
            "{plan:?}"
        );
    }

    /// A current file takes no lock: the second ensure runs while another
    /// connection holds the write lock, and changes nothing.
    #[test]
    fn a_current_queue_takes_no_lock_and_writes_nothing() {
        let layout = crate::window::Layout::NullOpen;
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("board.db");
        let mut conn = Connection::open(&path).expect("open");
        conn.execute_batch(
            "CREATE TABLE nodes (scope_kind TEXT, artifact_id TEXT, branch TEXT, node_id TEXT,
                 kind TEXT, name TEXT, snapshot_start INTEGER, snapshot_end INTEGER, content TEXT);",
        )
        .expect("nodes");
        ensure_board_embed_queue(&mut conn, layout).expect("first");
        let changes = conn.total_changes();
        let holder = Connection::open(&path).expect("holder");
        holder
            .execute_batch("BEGIN IMMEDIATE")
            .expect("hold the lock");
        ensure_board_embed_queue(&mut conn, layout).expect("a current file needs no lock");
        assert_eq!(conn.total_changes(), changes);
        holder.execute_batch("ROLLBACK").expect("release");
    }
}
