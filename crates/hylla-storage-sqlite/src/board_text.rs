//! The keyword index of a Compact board file: `board_text`, the plain text of
//! each open row of card text and nothing else.
//!
//! It holds a card's key, title and body, a run step's key, and the text of
//! each comment, question, answer and outcome, and the name of each file. It
//! holds no author, recipient, id, JSON key, board-change line or file path,
//! so a word found only there is never a hit, and a person's private names
//! and columns never reach it. Text is read out of the stored JSON, so a word
//! at the start of a line is a word of its own.
//!
//! Triggers on `nodes` keep it in the same write as the row, and drop a row
//! when its version closes, so it holds open rows only. A read pinned at an
//! earlier write is exact while nothing it could have seen has closed since;
//! [`PinCheck`] proves that inside the read's own transaction, and refuses the
//! read when it cannot.
//!
//! The index is keyed on `nodes.rowid`. A full `VACUUM` may renumber rowids,
//! so a full `VACUUM` of a Compact file must drop and refill `board_text` in
//! the same transaction. The open only creates and fills the index when it is
//! missing; when it exists the open re-asserts the trigger texts alone, so a
//! change to which rows qualify needs the table dropped, recreated and
//! refilled in one transaction as well.

use hylla_model::{Scope, SnapshotPredicate};
use rusqlite::{Connection, TransactionBehavior};

use crate::conn::ReadSteps;
use crate::window::{Layout, PerLayout, per_layout};
use crate::{SqliteError, scope_columns};

/// The index's name. It does not begin `nodes_fts`, the Legacy index's
/// prefix, so nothing that finds the Legacy objects by name finds it.
pub(crate) const TABLE: &str = "board_text";

/// The node kinds whose open rows are card text: a card, a comment, a
/// question, an answer, an outcome and a file.
pub const BOARD_TEXT_KINDS: [&str; 6] = [
    "work.card",
    "work.comment",
    "work.question",
    "work.answer",
    "work.outcome",
    "work.attachment",
];

/// Two indexed columns, as the Legacy index has (`name`, `content`), so bm25
/// weighs a hit the same way. Contentless: the text lives in `nodes.content`
/// and nothing reads it back from here. Full detail, as a query sends a
/// whole-phrase operand. The tokenizer is the one the Legacy index gets by
/// default, written out.
const TABLE_SQL: &str = "CREATE VIRTUAL TABLE IF NOT EXISTS board_text USING fts5(
    key, text, content='', contentless_delete=1,
    tokenize='unicode61 remove_diacritics 1')";

/// The list of every word the index holds, with the row, column and place of
/// each: a view of the index that stores nothing of its own, so a keyword
/// read learns which words a typed beginning stands for, and where each word
/// is, without reading a row. It names `board_text` by name, so it still
/// reads the index once that is dropped and remade. A query-only connection
/// cannot make it, even in its own `temp` schema, so it lives in the file.
pub(crate) const VOCAB: &str = "board_text_vocab";

const VOCAB_SQL: &str =
    "CREATE VIRTUAL TABLE IF NOT EXISTS board_text_vocab USING fts5vocab(board_text, instance)";

/// Whether `conn`'s file has [`VOCAB`]: a file made before it and opened
/// where no open could add it has none, and its keyword reads read the rows.
pub(crate) fn vocab_present(conn: &Connection) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
        [VOCAB],
        |row| row.get(0),
    )?)
}

/// `kind IN (...)` over [`BOARD_TEXT_KINDS`].
fn kind_list() -> String {
    BOARD_TEXT_KINDS
        .iter()
        .map(|kind| format!("'{kind}'"))
        .collect::<Vec<_>>()
        .join(",")
}

/// Whether row `r` belongs in the index: open, of a card-text kind, valid
/// JSON, and no board-change line. Bad JSON is guarded first, so a row of it
/// stays writable and is left out.
pub(crate) fn qualifies(layout: Layout, r: &str) -> String {
    format!(
        "{open} AND {r}.kind IN ({}) AND CASE WHEN json_valid({r}.content) THEN json_type({r}.content, '$.change') IS NULL ELSE 0 END",
        kind_list(),
        open = crate::window::open(layout, &format!("{r}."))
    )
}

/// The `key` column of row `r`: a card's key, so a board card's key and a run
/// step's key are found. No other row's key is card text.
fn key_of(r: &str) -> String {
    format!("CASE WHEN {r}.kind = 'work.card' THEN {r}.name ELSE '' END")
}

/// The `text` column of row `r`, as the board search reads it: a run step's
/// body is its column, which is no text of its; a file's is its name; every
/// other row's is its title, a blank line, and its body.
fn text_of(r: &str) -> String {
    format!(
        "CASE WHEN {r}.kind = 'work.card' AND json_extract({r}.content, '$.column') IS NULL THEN '' \
         WHEN {r}.kind = 'work.attachment' THEN COALESCE(json_extract({r}.content, '$.body'), '') \
         ELSE COALESCE(json_extract({r}.content, '$.title') || char(10) || char(10), '') || COALESCE(json_extract({r}.content, '$.body'), '') END"
    )
}

/// The three triggers as `(name, definition)`, each definition the exact text
/// `sqlite_master` stores, so an up-to-date file compares equal and the open
/// writes nothing. The update trigger fires only on the columns it reads; a
/// close, a reopen and an in-place rewrite all pass through it.
fn triggers(layout: Layout) -> [(&'static str, String); 3] {
    let (new, old) = (qualifies(layout, "NEW"), qualifies(layout, "OLD"));
    [
        (
            "board_text_ai",
            format!(
                "CREATE TRIGGER board_text_ai AFTER INSERT ON nodes WHEN {new} BEGIN
    INSERT INTO board_text(rowid, key, text) VALUES (NEW.rowid, {}, {});
END",
                key_of("NEW"),
                text_of("NEW")
            ),
        ),
        (
            "board_text_ad",
            format!(
                "CREATE TRIGGER board_text_ad AFTER DELETE ON nodes WHEN {old} BEGIN
    DELETE FROM board_text WHERE rowid = OLD.rowid;
END"
            ),
        ),
        (
            "board_text_au",
            format!(
                "CREATE TRIGGER board_text_au AFTER UPDATE OF kind, name, content, snapshot_end ON nodes WHEN ({old}) OR ({new}) BEGIN
    DELETE FROM board_text WHERE rowid = OLD.rowid AND ({old});
    INSERT INTO board_text(rowid, key, text) SELECT NEW.rowid, {}, {} WHERE {new};
END",
                key_of("NEW"),
                text_of("NEW")
            ),
        ),
    ]
}

/// Indexes every row of `nodes` that qualifies, for a file that has rows
/// before the index exists.
fn fill_sql(layout: Layout) -> String {
    format!(
        "INSERT INTO board_text(rowid, key, text) SELECT rowid, {}, {} FROM nodes WHERE {}",
        key_of("nodes"),
        text_of("nodes"),
        qualifies(layout, "nodes")
    )
}

fn table_present(conn: &Connection) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'board_text')",
        [],
        |row| row.get(0),
    )?)
}

fn triggers_current(conn: &Connection, layout: Layout) -> Result<bool, SqliteError> {
    for (name, wanted) in triggers(layout) {
        if crate::schema::trigger_sql(conn, name)?.as_deref() != Some(wanted.as_str()) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether [`ensure_board_text`] would write nothing: the table, its word
/// list and every trigger as written are in place.
pub(crate) fn current(conn: &Connection, layout: Layout) -> Result<bool, SqliteError> {
    Ok(table_present(conn)? && vocab_present(conn)? && triggers_current(conn, layout)?)
}

/// Makes the index, and its word list ([`VOCAB`]), on a Compact file. A file
/// that has both with every trigger as written takes no lock and no write.
/// Otherwise one immediate transaction creates what is missing and fills the
/// index only when it made the table, so two handles opening one fresh file
/// fill it once.
pub(crate) fn ensure_board_text(conn: &mut Connection, layout: Layout) -> Result<(), SqliteError> {
    if current(conn, layout)? {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let created = !table_present(&tx)?;
    if created {
        tx.execute_batch(TABLE_SQL)?;
    }
    if !vocab_present(&tx)? {
        tx.execute_batch(VOCAB_SQL)?;
    }
    for (name, wanted) in triggers(layout) {
        if crate::schema::trigger_sql(&tx, name)?.as_deref() != Some(wanted.as_str()) {
            tx.execute_batch(&format!("DROP TRIGGER IF EXISTS {name}; {wanted};"))?;
        }
    }
    if created {
        tx.execute(&fill_sql(layout), [])?;
    }
    tx.commit()?;
    Ok(())
}

/// Whether a qualifying row of the scope closed after the pin: such a row was
/// open at the pin and has left the index. Seeks `idx_nodes_closed` from the
/// pin on, so it reads only what closed since.
///
/// Only a closed row can have closed after the pin, so the check names the
/// closed test itself, and leaves out a row whose end is the open end.
pub(crate) const OUTRUN_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    " AND snapshot_end > ?4 AND kind IN ('work.card','work.comment','work.question','work.answer','work.outcome','work.attachment'))"
));

/// What a pinned read of the Compact index must prove before it answers.
#[derive(Debug, Clone)]
pub(crate) struct PinCheck {
    layout: Layout,
    scope_kind: &'static str,
    artifact_id: String,
    branch: String,
    pin: i64,
}

impl PinCheck {
    /// The check a read at `snapshot` in `scope` of a file in `layout`
    /// needs: none at HEAD, which the open rows answer exactly; one for a
    /// point in one scope.
    ///
    /// # Errors
    /// [`SqliteError::KeywordHistoryUnsupported`] for a point in no scope or
    /// any range: the index keeps no closed version to answer them from.
    pub(crate) fn of(
        layout: Layout,
        scope: Option<&Scope>,
        snapshot: Option<SnapshotPredicate>,
    ) -> Result<Option<Self>, SqliteError> {
        match (snapshot, scope) {
            (None, _) => Ok(None),
            (Some(SnapshotPredicate::At(at)), Some(scope)) => {
                let (scope_kind, artifact_id, branch) = scope_columns(scope);
                Ok(Some(Self {
                    layout,
                    scope_kind,
                    artifact_id: artifact_id.to_owned(),
                    branch: branch.to_owned(),
                    pin: at.value(),
                }))
            }
            (Some(_), _) => Err(SqliteError::KeywordHistoryUnsupported),
        }
    }

    /// Runs the check on `conn`, inside the read's own transaction, so it
    /// sees the state the index read sees.
    ///
    /// Board writes stamp committed snapshots only; a working close, which a
    /// committed pin would still see, never lands on a board scope.
    ///
    /// # Errors
    /// [`SqliteError::KeywordPinOutrun`] when a row the pin saw has closed;
    /// [`SqliteError::Backend`] on a query failure.
    pub(crate) fn run(&self, conn: &Connection, steps: &ReadSteps) -> Result<(), SqliteError> {
        let mut stmt = conn.prepare(OUTRUN_SQL.get(self.layout))?;
        let outrun: bool = stmt.query_row(
            rusqlite::params![self.scope_kind, self.artifact_id, self.branch, self.pin],
            |row| row.get(0),
        )?;
        steps.add(&stmt);
        if outrun {
            return Err(SqliteError::KeywordPinOutrun { pin: self.pin });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_outrun_check_names_every_kind_the_index_holds() {
        for layout in Layout::ALL {
            let outrun = OUTRUN_SQL.get(layout);
            assert!(
                outrun.contains(&format!("kind IN ({})", kind_list())),
                "{layout:?}"
            );
        }
    }

    /// An open card never counts as closed after a pin, whatever value its
    /// open end is stored as, and the check seeks the closed rows' index.
    #[tokio::test]
    async fn an_open_board_row_is_never_outrun_and_the_check_seeks_the_closed_index() {
        use hylla_model::{ArtifactRef, Snapshot};
        use hylla_storage::Storage;
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        hylla_test_support::board_format::create_compact_at(&path).expect("compact file");
        let store = crate::SqliteStorage::open_local_as(&path, crate::StoreRole::Work)
            .await
            .expect("open store");
        Storage::ensure_schema(&store).await.expect("schema");
        let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
        let mut card = make_node(&artifact, "open-card", Snapshot::SCALE);
        card.core.kind = "work.card".into();
        card.core.content = Some(
            serde_json::json!({
                "uuid": "00000000-0000-4000-8000-000000000000",
                "author": "writer",
                "title": "a heading",
                "body": "an open card",
                "column": "todo",
            })
            .to_string(),
        );
        store
            .apply(make_changeset(Scope::Artifact(artifact), vec![card]))
            .await
            .expect("apply");

        let outrun_sql = OUTRUN_SQL.get(store.layout());
        let (outrun, plan) = store
            .conn
            .with_read(move |conn| {
                let mut outrun = Vec::new();
                for pin in [0, Snapshot::SCALE, 2 * Snapshot::SCALE] {
                    let params = rusqlite::params!["artifact", "hylla.work", "main", pin];
                    outrun.push(conn.query_row(outrun_sql, params, |row| row.get::<_, bool>(0))?);
                }
                let plan = conn
                    .prepare(&format!("EXPLAIN QUERY PLAN {outrun_sql}"))?
                    .query_map(
                        rusqlite::params!["artifact", "hylla.work", "main", 0],
                        |row| row.get::<_, String>(3),
                    )?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((outrun, plan))
            })
            .await
            .expect("read");
        assert_eq!(outrun, vec![false; 3], "an open row closed after no pin");
        assert!(
            plan.iter().any(|line| line.contains("idx_nodes_closed")),
            "{plan:?}"
        );
    }

    #[test]
    fn the_index_name_is_not_a_legacy_name() {
        assert!(!TABLE.starts_with("nodes_fts"));
        assert!(TABLE_SQL.contains(&format!("EXISTS {TABLE} USING")));
        for (name, sql) in Layout::ALL.into_iter().flat_map(triggers) {
            assert!(name.starts_with(TABLE), "{name}");
            assert!(
                sql.starts_with(&format!("CREATE TRIGGER {name} ")),
                "{name}"
            );
        }
    }
}
