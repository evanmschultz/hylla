//! The bell's notices on a Compact board file: one plain row each in
//! `work_notices`, deleted when the person clears it. The table takes no part
//! in the graph's change number: no snapshot row, no high-water move. Other
//! connections still see each write through `data_version`.
//!
//! Every method refuses on any file not known to be Compact, so a Legacy file,
//! which keeps its notices as graph nodes, is never given a row.

use rusqlite::Connection;

use crate::{SqliteError, SqliteStorage};

/// One stored notice. The codes and counts are SQLite's integers; the board
/// graph maps them to its own types and refuses one it has no meaning for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkNoticeRow {
    /// The notice's own id, as its 16 uuid bytes.
    pub key: [u8; 16],
    /// This version of the row, a v4 uuid in its hyphenated form; a read mark
    /// writes a new one.
    pub uuid: String,
    /// When it was written, as the text the writer gave.
    pub at: String,
    /// Where it came from, by code.
    pub source: i64,
    /// What happened, by code.
    pub kind: i64,
    pub agent: String,
    pub tab_id: i64,
    pub leaf_id: i64,
    pub session: Option<i64>,
    pub shell_pid: Option<i64>,
    pub title: Option<String>,
    pub question_id: Option<String>,
    pub origin: Option<String>,
    /// The person has seen it.
    pub read: bool,
}

/// The table, created on a Compact file only. The key is its one index: a
/// read mark and a clear find a row by key, and the list reads every row.
/// `uuid` is the row's own uuid and its version.
pub(crate) fn ensure_schema(conn: &Connection) -> Result<(), SqliteError> {
    conn.execute_batch(TABLE_SQL)?;
    Ok(())
}

/// The notices table of [`ensure_schema`], `IF NOT EXISTS` so a second
/// open changes nothing.
pub(crate) const TABLE_SQL: &str = concat!(
    "CREATE TABLE IF NOT EXISTS work_notices (
            key         BLOB    NOT NULL PRIMARY KEY CHECK (length(key) = 16),
            uuid        TEXT    NOT NULL ",
    hylla_sqlite::uuid_v4_default!(),
    ",
            at          TEXT    NOT NULL,
            source      INTEGER NOT NULL CHECK (source IN (0, 1)),
            kind        INTEGER NOT NULL CHECK (kind BETWEEN 0 AND 5),
            agent       TEXT    NOT NULL,
            tab_id      INTEGER NOT NULL,
            leaf_id     INTEGER NOT NULL,
            session     INTEGER,
            shell_pid   INTEGER,
            title       TEXT,
            question_id TEXT,
            origin      TEXT,
            read        INTEGER NOT NULL CHECK (read IN (0, 1))
        ) WITHOUT ROWID;"
);

const COLUMNS: &str = "key, uuid, at, source, kind, agent, tab_id, leaf_id, session, \
                       shell_pid, title, question_id, origin, read";

fn row_of(row: &rusqlite::Row<'_>) -> Result<WorkNoticeRow, SqliteError> {
    Ok(WorkNoticeRow {
        key: row.get(0)?,
        uuid: row.get(1)?,
        at: row.get(2)?,
        source: row.get(3)?,
        kind: row.get(4)?,
        agent: row.get(5)?,
        tab_id: row.get(6)?,
        leaf_id: row.get(7)?,
        session: row.get(8)?,
        shell_pid: row.get(9)?,
        title: row.get(10)?,
        question_id: row.get(11)?,
        origin: row.get(12)?,
        read: row.get(13)?,
    })
}

impl SqliteStorage {
    fn refuse_notices_unless_compact(&self) -> Result<(), SqliteError> {
        self.refuse_on_lean("the board notices")?;
        if self.is_compact() {
            Ok(())
        } else {
            Err(SqliteError::WorkNoticesNeedCompact)
        }
    }

    /// Keeps `row`, in one write.
    ///
    /// # Errors
    /// [`SqliteError::WorkNoticeExists`] for a key a row already holds, which
    /// is left as it was; [`SqliteError::WorkNoticesNeedCompact`] on a Legacy
    /// file or one whose format was never read; [`SqliteError::NotBuiltForLean`]
    /// on a Lean file; storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn work_notice_insert(&self, row: &WorkNoticeRow) -> Result<(), SqliteError> {
        self.refuse_notices_unless_compact()?;
        let row = row.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                let kept = tx.execute(
                    &format!(
                        "INSERT INTO work_notices ({COLUMNS})
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                         ON CONFLICT (key) DO NOTHING"
                    ),
                    rusqlite::params![
                        row.key,
                        row.uuid,
                        row.at,
                        row.source,
                        row.kind,
                        row.agent,
                        row.tab_id,
                        row.leaf_id,
                        row.session,
                        row.shell_pid,
                        row.title,
                        row.question_id,
                        row.origin,
                        row.read,
                    ],
                )?;
                if kept == 0 {
                    return Err(SqliteError::WorkNoticeExists);
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Every kept notice, in no set order.
    ///
    /// # Errors
    /// [`SqliteError::WorkNoticesNeedCompact`] on a Legacy file or one whose
    /// format was never read; [`SqliteError::NotBuiltForLean`] on a Lean file; a row of the wrong type; storage failure.
    pub async fn work_notices_all(&self) -> Result<Vec<WorkNoticeRow>, SqliteError> {
        self.refuse_notices_unless_compact()?;
        let steps = self.conn.read_steps();
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(&format!("SELECT {COLUMNS} FROM work_notices"))?;
                let mut rows = statement.query([])?;
                let mut all = Vec::new();
                while let Some(row) = rows.next()? {
                    all.push(row_of(row)?);
                }
                drop(rows);
                steps.add(&statement);
                Ok(all)
            })
            .await
    }

    /// Marks each key's row seen and gives it the version paired with it, in
    /// one write. A row already seen, or gone, is passed over. Returns how
    /// many rows it marked.
    ///
    /// # Errors
    /// [`SqliteError::WorkNoticesNeedCompact`] on a Legacy file or one whose
    /// format was never read; [`SqliteError::NotBuiltForLean`] on a Lean file; storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn work_notices_mark_read(
        &self,
        marks: &[([u8; 16], String)],
    ) -> Result<usize, SqliteError> {
        self.refuse_notices_unless_compact()?;
        if marks.is_empty() {
            return Ok(0);
        }
        let marks = marks.to_vec();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                let mut marked = 0;
                {
                    let mut mark = tx.prepare(
                        "UPDATE work_notices SET read = 1, uuid = ?2 WHERE key = ?1 AND read = 0",
                    )?;
                    for (key, uuid) in &marks {
                        marked += mark.execute(rusqlite::params![key, uuid])?;
                    }
                }
                tx.commit()?;
                Ok(marked)
            })
            .await
    }

    /// Deletes each key's row, in one write. A key with no row is passed
    /// over. Returns how many rows it deleted.
    ///
    /// # Errors
    /// [`SqliteError::WorkNoticesNeedCompact`] on a Legacy file or one whose
    /// format was never read; [`SqliteError::NotBuiltForLean`] on a Lean file; storage failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn work_notices_delete(&self, keys: &[[u8; 16]]) -> Result<usize, SqliteError> {
        self.refuse_notices_unless_compact()?;
        if keys.is_empty() {
            return Ok(0);
        }
        let keys = keys.to_vec();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                let mut deleted = 0;
                {
                    let mut delete = tx.prepare("DELETE FROM work_notices WHERE key = ?1")?;
                    for key in &keys {
                        deleted += delete.execute([key])?;
                    }
                }
                tx.commit()?;
                Ok(deleted)
            })
            .await
    }
}
