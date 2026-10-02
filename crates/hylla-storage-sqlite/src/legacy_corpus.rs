//! Carries a corpus written by the engine this adapter replaced into the shape
//! stock SQLite serves.
//!
//! TEMPORARY. It comes out in one commit: this file, its `mod` line, the
//! [`LegacyGate`] a connection carries and passes in `crate::conn`, the
//! [`SqliteError::LegacyCorpus`] variant, and the crate visibility of
//! `vector::faceted_columns_sql`. Outside this crate, the same commit takes
//! the `legacy_corpus_migration` test of `hylla-test-support` and its manifest
//! entry. `crate::baseline_tests` reads the legacy corpora through this
//! migration, so it needs them in this adapter's shape from then on.
//!
//! 1. **It runs before a store's first operation.** The replaced engine's
//!    vector index is an expression index over a function stock SQLite does
//!    not have. Stock SQLite still opens the file, and answers a read the
//!    index covers FROM the index: a row count of zero over a table that
//!    holds rows, with no error. So every operation of a file store passes
//!    [`LegacyGate`] first, and on a corpus that cannot be carried across no
//!    operation ever runs.
//! 2. **One transaction.** The index, its shadow tables and the engine's index
//!    registry are dropped, and `node_embeddings` is rebuilt with this
//!    adapter's column, all inside one immediate transaction. A failure or a
//!    killed process leaves the file as it was.
//! 3. **Every stored row is kept as it is.** The rebuilt table takes each
//!    row's rowid and every value unchanged, and the old table is dropped only
//!    once SQLite itself has compared the two row for row.
//! 4. **The original is copied first.** Before the first statement that
//!    writes, the file is copied beside itself as `<name>.pre-sqlite`. Nothing
//!    here ever removes or replaces that copy.
//!
//! Only the shape the replaced engine's last build wrote is carried across.
//! Anything else is refused by type and left as found.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use rusqlite::{Connection, TransactionBehavior};
use thiserror::Error;

use crate::SqliteError;
use crate::vector::faceted_columns_sql;

/// What is appended to the corpus file's name to name its untouched copy.
const BACKUP_SUFFIX: &str = ".pre-sqlite";

/// The copy while it is still being written. Only a finished copy is ever
/// given the backup's name, so a file under that name is always whole.
const PARTIAL_SUFFIX: &str = ".pre-sqlite.partial";

const VECTOR_TABLE: &str = "node_embeddings";

/// Scratch name of the rebuilt vector table until it takes the real name.
const REBUILT_TABLE: &str = "node_embeddings_rebuilt";

/// The table in which the replaced engine registered its vector indexes.
const INDEX_REGISTRY_TABLE: &str = "libsql_vector_meta_shadow";

/// The replaced engine's vector column type, as it reads in a declared type.
const LEGACY_VECTOR_TYPE: &str = "F32_BLOB";

/// Every schema object that marks a file as written by the replaced engine:
/// one that names the engine, a column of its vector type, or the shadow
/// table of one of its vector indexes.
///
/// The same statement decides whether a file needs migrating and whether a
/// migration finished, so the two cannot disagree about what "legacy" means.
/// It reads the schema table only, which no index covers.
const LEGACY_OBJECTS_SQL: &str = r"
SELECT type || ' ' || name FROM sqlite_master
 WHERE name LIKE '%libsql%'
    OR sql LIKE '%libsql%'
    OR sql LIKE '%F32\_BLOB%' ESCAPE '\'
    OR name LIKE '%\_vec\_idx\_shadow%' ESCAPE '\'
 ORDER BY 1";

/// The replaced engine's vector indexes: the ones stock SQLite misreads.
const VECTOR_INDEXES_SQL: &str = r"
SELECT name FROM sqlite_master
 WHERE type = 'index' AND sql LIKE '%libsql\_vector\_idx%' ESCAPE '\'";

/// Shadow tables left behind when an index was dropped by a tool that did not
/// know to drop them with it.
const ORPHAN_SHADOW_TABLES_SQL: &str = r"
SELECT name FROM sqlite_master
 WHERE type = 'table' AND name LIKE '%\_vec\_idx\_shadow' ESCAPE '\'";

/// Held for the whole of one file's check and migration, so no two run at once
/// in this process.
///
/// The migration closes a descriptor of the corpus file when it finishes, and
/// that close drops every lock the process holds on the file. Another open of
/// the same file running beside it would lose its lock mid-read; taking turns
/// means no other connection of this process is inside the file at that
/// moment. It guards no data, so a poisoned lock is still a usable one.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Why a legacy corpus was not carried across. In every case the corpus file
/// holds exactly what it held before the attempt.
#[derive(Debug, Error)]
pub enum LegacyCorpusError {
    /// The file is in write-ahead-log mode, where part of the database lives
    /// in a second file, so a copy of the file alone would not be a copy of
    /// the corpus. The replaced engine never wrote in that mode.
    #[error(
        "{} is in write-ahead-log mode, so a copy of the file would not hold all of it; \
         the corpus was left as it was",
        path.display()
    )]
    WriteAheadLog {
        /// The corpus file.
        path: PathBuf,
    },

    /// Something already sits under the backup's name and is not a copy of
    /// the corpus as it stands. It is never replaced: it may be the only copy
    /// of an earlier state.
    #[error(
        "{} already exists and is not a copy of {}; both were left as they were. \
         Move the first aside to migrate",
        backup.display(),
        path.display()
    )]
    BackupDiffers {
        /// The corpus file.
        path: PathBuf,
        /// What already holds the backup's name.
        backup: PathBuf,
    },

    /// The untouched copy could not be written, so nothing was migrated.
    #[error(
        "could not copy {} to {} before migrating; the corpus was left as it was: {source}",
        path.display(),
        backup.display()
    )]
    Backup {
        /// The corpus file.
        path: PathBuf,
        /// Where its copy was to go.
        backup: PathBuf,
        /// The file system's refusal.
        #[source]
        source: io::Error,
    },

    /// The vector column carries the replaced engine's type but no readable
    /// width, so there is no width to rebuild it at.
    #[error(
        "node_embeddings.embedding is declared {declared:?}, which names no vector width; \
         the corpus was left as it was"
    )]
    VectorColumnType {
        /// The column's declared type.
        declared: String,
    },

    /// The vector table is not the shape the replaced engine's last build
    /// wrote. Rebuilding it would mean guessing what its rows mean.
    #[error(
        "node_embeddings is not in the shape this migration carries across; \
         the corpus was left as it was: {ddl}"
    )]
    VectorTableShape {
        /// The table's `CREATE` text.
        ddl: String,
    },

    /// The rebuilt table does not hold every stored row unchanged.
    #[error(
        "the rebuilt node_embeddings does not hold the stored rows unchanged \
         ({legacy} stored, {rebuilt} rebuilt, {equal} equal); the corpus was left as it was"
    )]
    RowsNotCarried {
        /// Rows in the stored table.
        legacy: i64,
        /// Rows in the rebuilt table.
        rebuilt: i64,
        /// Rows equal in both, value for value.
        equal: i64,
    },

    /// Objects stock SQLite cannot serve would remain after every step ran.
    #[error(
        "the corpus would still hold objects stock SQLite cannot serve ({}); \
         it was left as it was",
        objects.join(", ")
    )]
    Leftover {
        /// `type name` of each remaining object.
        objects: Vec<String>,
    },
}

/// How far a migration has got. A test stops a migration at each of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// The untouched copy is on disk; nothing has been written to the corpus.
    BackedUp,
    /// The vector indexes are dropped.
    IndexesDropped,
    /// The shadow tables and the index registry are dropped.
    ShadowTablesDropped,
    /// The rebuilt vector table holds every stored row.
    RowsCopied,
    /// The rebuilt table has taken the stored table's place.
    TableSwapped,
    /// The transaction is committed.
    Committed,
}

/// What a file connection's first operation must get through: the check that
/// the file is not a legacy corpus, and its migration when it is.
///
/// The gate stands before the first operation rather than inside the open
/// because an open must not read the file. A host declares how long its store
/// may wait on a rival's lock only after opening it, and a read made before
/// that declaration would fail the moment two processes start together.
///
/// Clones share one gate, so it is passed once per opened file.
#[derive(Clone)]
pub(crate) struct LegacyGate(Option<Arc<Unchecked>>);

struct Unchecked {
    path: PathBuf,
    passed: AtomicBool,
}

impl LegacyGate {
    /// A gate with nothing behind it: an in-memory database was never written
    /// by another engine.
    pub(crate) fn open() -> Self {
        Self(None)
    }

    /// The gate for the database file at `path`.
    pub(crate) fn before_first_operation(path: &Path) -> Self {
        Self(Some(Arc::new(Unchecked {
            path: path.to_path_buf(),
            passed: AtomicBool::new(false),
        })))
    }

    /// Lets the caller's operation through once the file is known to be one
    /// stock SQLite serves, migrating it first when the replaced engine wrote
    /// it. A gate that refused stays shut, so the next operation tries again
    /// and none ever runs on an unmigrated corpus.
    ///
    /// The caller holds the connection's turn, so no two passes overlap on
    /// one connection.
    ///
    /// # Errors
    /// [`SqliteError::LegacyCorpus`] when the corpus cannot be carried across;
    /// [`SqliteError::Backend`] when SQLite refuses a statement, including a
    /// rival holding a lock past the declared wait. Either way the corpus is
    /// as it was.
    pub(crate) fn pass(&self, conn: &mut Connection) -> Result<(), SqliteError> {
        let Some(unchecked) = &self.0 else {
            return Ok(());
        };
        if unchecked.passed.load(Ordering::Acquire) {
            return Ok(());
        }
        migrate(conn, &unchecked.path, &mut |_| {})?;
        unchecked.passed.store(true, Ordering::Release);
        Ok(())
    }
}

/// The whole migration on one connection. `reached` is told each step as it
/// completes.
fn migrate(
    conn: &mut Connection,
    path: &Path,
    reached: &mut dyn FnMut(Step),
) -> Result<(), SqliteError> {
    // Declared first, so released last: after the transaction has ended and
    // the copy's descriptor is closed.
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);

    if legacy_objects(conn)?.is_empty() {
        return Ok(());
    }
    refuse_write_ahead_log(conn, path)?;

    // The corpus is copied through a descriptor of its own, and closing ANY
    // descriptor of a file drops every lock the process holds on that file.
    // So the descriptor is declared before the transaction, which closes it
    // only after the transaction has ended: closed inside it, it would hand
    // the write lock to a rival mid-migration. And it is opened only once the
    // write lock is won, so an attempt that loses the lock closes nothing.
    let mut descriptor = None;

    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    // Another handle may have migrated the file between the look and the lock.
    if legacy_objects(&tx)?.is_empty() {
        tx.rollback()?;
        return Ok(());
    }

    // The write lock is held and nothing has been written, so the file is the
    // corpus exactly as the replaced engine left it and cannot move under the
    // copy.
    let original =
        descriptor.insert(File::open(path).map_err(|source| backup_failure(path, source))?);
    back_up(path, original)?;
    reached(Step::BackedUp);

    let indexes = names(&tx, VECTOR_INDEXES_SQL)?;
    for index in &indexes {
        tx.execute_batch(&format!("DROP INDEX {}", quoted(index)))?;
    }
    reached(Step::IndexesDropped);

    let mut shadows: Vec<String> = indexes
        .iter()
        .map(|index| format!("{index}_shadow"))
        .collect();
    shadows.extend(names(&tx, ORPHAN_SHADOW_TABLES_SQL)?);
    shadows.push(INDEX_REGISTRY_TABLE.to_owned());
    for table in &shadows {
        tx.execute_batch(&format!("DROP TABLE IF EXISTS {}", quoted(table)))?;
    }
    reached(Step::ShadowTablesDropped);

    rebuild_vector_table(&tx, reached)?;

    let leftover = legacy_objects(&tx)?;
    if !leftover.is_empty() {
        return Err(LegacyCorpusError::Leftover { objects: leftover }.into());
    }
    tx.commit()?;
    reached(Step::Committed);
    Ok(())
}

/// `type name` of every legacy object in the schema.
fn legacy_objects(conn: &Connection) -> Result<Vec<String>, SqliteError> {
    names(conn, LEGACY_OBJECTS_SQL)
}

/// The first column of every row `sql` returns, read to the end so the
/// statement is released before the caller changes the schema.
fn names(conn: &Connection, sql: &str) -> Result<Vec<String>, SqliteError> {
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map((), |row| row.get::<_, String>(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn quoted(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

fn refuse_write_ahead_log(conn: &Connection, path: &Path) -> Result<(), SqliteError> {
    let mode: String = conn.query_row("PRAGMA journal_mode", (), |row| row.get(0))?;
    if mode.eq_ignore_ascii_case("wal") {
        return Err(LegacyCorpusError::WriteAheadLog {
            path: path.to_path_buf(),
        }
        .into());
    }
    Ok(())
}

/// `path` with `suffix` appended to its file name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

fn backup_failure(path: &Path, source: io::Error) -> LegacyCorpusError {
    LegacyCorpusError::Backup {
        path: path.to_path_buf(),
        backup: beside(path, BACKUP_SUFFIX),
        source,
    }
}

/// Makes sure `<path>.pre-sqlite` holds the corpus as it stands, reading the
/// corpus through `original`.
///
/// A copy from an earlier attempt is kept and reused when it still equals the
/// corpus. One that differs is refused, never replaced.
fn back_up(path: &Path, original: &mut File) -> Result<(), LegacyCorpusError> {
    let backup = beside(path, BACKUP_SUFFIX);
    let fail = |source| backup_failure(path, source);

    match std::fs::symlink_metadata(&backup) {
        Ok(_) => {
            let mut kept = File::open(&backup).map_err(fail)?;
            return if same_bytes(original, &mut kept).map_err(fail)? {
                Ok(())
            } else {
                Err(LegacyCorpusError::BackupDiffers {
                    path: path.to_path_buf(),
                    backup,
                })
            };
        }
        Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
        Err(source) => return Err(fail(source)),
    }

    let partial = beside(path, PARTIAL_SUFFIX);
    let mut copy = File::create(&partial).map_err(fail)?;
    // The copy holds the whole corpus, so it is closed to everyone the corpus
    // is closed to, from before its first byte is written.
    let permissions = original.metadata().map_err(fail)?.permissions();
    copy.set_permissions(permissions).map_err(fail)?;
    original.seek(SeekFrom::Start(0)).map_err(fail)?;
    io::copy(original, &mut copy).map_err(fail)?;
    // The copy must survive a power cut that the migration's own commit
    // survives, so it reaches the disk before the first statement that writes.
    copy.sync_all().map_err(fail)?;
    drop(copy);
    std::fs::rename(&partial, &backup).map_err(fail)?;
    sync_parent_dir(&backup).map_err(fail)
}

/// Makes the backup's directory entry durable, where the platform can.
#[cfg(unix)]
fn sync_parent_dir(file: &Path) -> io::Result<()> {
    let dir = match file.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    File::open(dir)?.sync_all()
}

/// A directory cannot be opened for syncing here, and the rename is already
/// atomic.
#[cfg(not(unix))]
fn sync_parent_dir(_file: &Path) -> io::Result<()> {
    Ok(())
}

/// Whether two files hold the same bytes, each read from its start.
fn same_bytes(a: &mut File, b: &mut File) -> io::Result<bool> {
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    a.seek(SeekFrom::Start(0))?;
    b.seek(SeekFrom::Start(0))?;
    let (mut a_chunk, mut b_chunk) = (vec![0_u8; 64 * 1024], vec![0_u8; 64 * 1024]);
    loop {
        let read = a.read(&mut a_chunk)?;
        if read == 0 {
            // Equal lengths and every byte of `a` matched; `b` must end here.
            return Ok(b.read(&mut b_chunk)? == 0);
        }
        b.read_exact(&mut b_chunk[..read])?;
        if a_chunk[..read] != b_chunk[..read] {
            return Ok(false);
        }
    }
}

/// One column as `pragma_table_info` reports it.
#[derive(Debug, PartialEq, Eq)]
struct Column {
    name: String,
    declared: String,
    not_null: bool,
    key_position: i64,
}

/// The columns of `table` in declaration order; empty when it does not exist.
fn table_columns(conn: &Connection, table: &str) -> Result<Vec<Column>, SqliteError> {
    let mut stmt = conn.prepare("SELECT name, type, \"notnull\", pk FROM pragma_table_info(?1)")?;
    let rows = stmt.query_map([table], |row| {
        Ok(Column {
            name: row.get(0)?,
            declared: row.get(1)?,
            not_null: row.get(2)?,
            key_position: row.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The width a declared type of the replaced engine's vector column names.
/// `None` for any other type: that column is not this migration's to rebuild.
fn legacy_vector_width(declared: &str) -> Result<Option<NonZeroU32>, LegacyCorpusError> {
    let squeezed: String = declared
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let Some(rest) = squeezed.strip_prefix(LEGACY_VECTOR_TYPE) else {
        return Ok(None);
    };
    rest.strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .and_then(|digits| digits.parse::<NonZeroU32>().ok())
        .map(Some)
        .ok_or_else(|| LegacyCorpusError::VectorColumnType {
            declared: declared.to_owned(),
        })
}

/// Rebuilds `node_embeddings` with this adapter's vector column in place of
/// the replaced engine's, keeping every row's rowid and every value.
///
/// A rebuild because SQLite cannot change a column's declared type or add the
/// width CHECK in place.
fn rebuild_vector_table(tx: &Connection, reached: &mut dyn FnMut(Step)) -> Result<(), SqliteError> {
    let legacy = table_columns(tx, VECTOR_TABLE)?;
    let width = match legacy.iter().find(|column| column.name == "embedding") {
        Some(embedding) => legacy_vector_width(&embedding.declared)?,
        None => None,
    };
    let Some(dim) = width else {
        // No vector table, or one whose column is not the replaced engine's.
        // The leftover check decides whether that is a finished migration.
        reached(Step::RowsCopied);
        reached(Step::TableSwapped);
        return Ok(());
    };

    tx.execute_batch(&format!(
        "CREATE TABLE {REBUILT_TABLE} (\n{}\n)",
        faceted_columns_sql(dim)
    ))?;
    // Only a table that differs from the rebuilt one in the vector column's
    // type alone is known to mean the same thing row for row.
    let rebuilt = table_columns(tx, REBUILT_TABLE)?;
    let same_shape = legacy.len() == rebuilt.len()
        && legacy.iter().zip(&rebuilt).all(|(old, new)| {
            old.name == new.name
                && old.not_null == new.not_null
                && old.key_position == new.key_position
                && (old.name == "embedding" || old.declared.eq_ignore_ascii_case(&new.declared))
        });
    if !same_shape {
        let ddl: String = tx.query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [VECTOR_TABLE],
            |row| row.get(0),
        )?;
        return Err(LegacyCorpusError::VectorTableShape { ddl }.into());
    }

    let columns: Vec<String> = legacy.iter().map(|column| quoted(&column.name)).collect();
    let listed = columns.join(", ");
    // The rebuilt table's own CHECKs judge every stored row on the way in.
    tx.execute_batch(&format!(
        "INSERT INTO {REBUILT_TABLE} (rowid, {listed}) SELECT rowid, {listed} FROM {VECTOR_TABLE}"
    ))?;

    // `IS` compares a NULL as equal to a NULL and a blob byte for byte, and
    // never treats text and a blob of the same bytes as equal.
    let unchanged = columns
        .iter()
        .map(|column| format!("stored.{column} IS rebuilt.{column}"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let (legacy_rows, rebuilt_rows, equal): (i64, i64, i64) = tx.query_row(
        &format!(
            "SELECT (SELECT count(rowid) FROM {VECTOR_TABLE}),
                    (SELECT count(rowid) FROM {REBUILT_TABLE}),
                    (SELECT count(stored.rowid)
                       FROM {VECTOR_TABLE} AS stored
                       JOIN {REBUILT_TABLE} AS rebuilt ON rebuilt.rowid = stored.rowid
                      WHERE {unchanged})"
        ),
        (),
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    if legacy_rows != rebuilt_rows || legacy_rows != equal {
        return Err(LegacyCorpusError::RowsNotCarried {
            legacy: legacy_rows,
            rebuilt: rebuilt_rows,
            equal,
        }
        .into());
    }
    reached(Step::RowsCopied);

    tx.execute_batch(&format!(
        "DROP TABLE {VECTOR_TABLE}; ALTER TABLE {REBUILT_TABLE} RENAME TO {VECTOR_TABLE}"
    ))?;
    reached(Step::TableSwapped);
    Ok(())
}

/// Every test works on scratch copies and never opens a committed file. The
/// seam test in [`crate::conn`] holds this binary to stock SQLite alone, which
/// is what makes a migration here a migration by stock SQLite.
#[cfg(test)]
mod tests {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use pretty_assertions::assert_eq;
    use rusqlite::types::Value;
    use tempfile::TempDir;

    use super::*;
    use crate::{SqliteCode, SqliteStorage, WriteContention};

    /// The committed legacy corpora, and whether each carries a vector index.
    const CORPORA: [(&str, bool); 2] = [("data", true), ("corpus-exact", false)];
    /// The recorded embedding model's width.
    const DIM: u32 = 1536;
    /// Vectors each committed corpus holds.
    const STORED_VECTORS: usize = 17;

    /// What the replaced engine left beside its vector index, as `(type, name)`.
    const INDEX_OBJECTS: [(&str, &str); 4] = [
        ("index", "node_embeddings_vec_idx"),
        ("index", "node_embeddings_vec_idx_shadow_idx"),
        ("table", "libsql_vector_meta_shadow"),
        ("table", "node_embeddings_vec_idx_shadow"),
    ];

    const SCHEMA_SQL: &str =
        "SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name";

    /// Every stored vector row with its rowid. `NOT INDEXED` so the rows come
    /// from the table itself on a corpus that still carries the vector index.
    const STORED_ROWS_SQL: &str = "SELECT rowid, scope_kind, artifact_id, branch, node_id, facet, \
         embedding, version_start, version_end FROM node_embeddings NOT INDEXED ORDER BY rowid";

    /// The replaced engine's last vector table, at width 2.
    const SMALL_LEGACY_TABLE: &str = "CREATE TABLE node_embeddings (
        scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
        node_id TEXT NOT NULL, facet TEXT NOT NULL CHECK (facet IN ('content', 'summary')),
        embedding F32_BLOB(2) NOT NULL, version_start INTEGER NOT NULL, version_end INTEGER,
        PRIMARY KEY (scope_kind, artifact_id, branch, node_id, facet, version_start))";

    type Rows = Vec<Vec<Value>>;

    fn fixture(corpus: &str, file: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../hylla-test-support/fixtures/legacy")
            .join(corpus)
            .join(file)
    }

    /// A scratch copy of one committed database, as `hylla.db` in its own dir.
    fn scratch_copy(corpus: &str, file: &str) -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("hylla.db");
        std::fs::copy(fixture(corpus, file), &db).expect("copy the committed database");
        (dir, db)
    }

    fn bytes(path: &Path) -> Vec<u8> {
        std::fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    fn raw(path: &Path) -> Connection {
        let conn = Connection::open(path).expect("raw stock connection");
        conn.busy_timeout(Duration::ZERO).expect("no lock wait");
        conn
    }

    fn rows_on(conn: &Connection, sql: &str) -> Rows {
        let mut stmt = conn
            .prepare(sql)
            .unwrap_or_else(|error| panic!("{sql}: {error}"));
        let columns = stmt.column_count();
        let mut rows = stmt
            .query(())
            .unwrap_or_else(|error| panic!("{sql}: {error}"));
        let mut out = Vec::new();
        while let Some(row) = rows.next().unwrap_or_else(|error| panic!("{sql}: {error}")) {
            out.push(
                (0..columns)
                    .map(|index| row.get::<_, Value>(index).expect("value"))
                    .collect(),
            );
        }
        out
    }

    /// Every row `sql` returns from the database at `path`, on a raw stock
    /// connection that is closed again before this returns.
    fn rows(path: &Path, sql: &str) -> Rows {
        rows_on(&raw(path), sql)
    }

    fn text(value: &Value) -> &str {
        match value {
            Value::Text(text) => text,
            other => panic!("not text: {other:?}"),
        }
    }

    /// `(type, name)` of every schema object.
    fn object_names(path: &Path) -> Vec<(String, String)> {
        rows(path, SCHEMA_SQL)
            .iter()
            .map(|row| (text(&row[0]).to_owned(), text(&row[1]).to_owned()))
            .collect()
    }

    fn is_index_object(kind: &str, name: &str) -> bool {
        INDEX_OBJECTS.contains(&(kind, name))
    }

    /// Every row of every ordinary table, keyed by table, each table's rows in
    /// a stable order. Tables the migration drops or rebuilds are left out;
    /// the vector table is compared on its own.
    fn kept_tables(path: &Path) -> Vec<(String, Rows)> {
        let conn = raw(path);
        rows_on(&conn, SCHEMA_SQL)
            .iter()
            .filter(|row| text(&row[0]) == "table")
            .filter(|row| !is_index_object("table", text(&row[1])))
            .filter(|row| text(&row[1]) != VECTOR_TABLE)
            .filter(|row| !text(&row[3]).starts_with("CREATE VIRTUAL TABLE"))
            .map(|row| {
                let table = text(&row[1]).to_owned();
                let sql = if text(&row[3]).contains("WITHOUT ROWID") {
                    format!("SELECT * FROM {} NOT INDEXED ORDER BY 1, 2", quoted(&table))
                } else {
                    format!(
                        "SELECT rowid, * FROM {} NOT INDEXED ORDER BY rowid",
                        quoted(&table)
                    )
                };
                let rows = rows_on(&conn, &sql);
                (table, rows)
            })
            .collect()
    }

    fn integrity(path: &Path) -> Rows {
        rows(path, "PRAGMA integrity_check")
    }

    fn ok() -> Rows {
        vec![vec![Value::Text("ok".to_owned())]]
    }

    fn rebuilt_ddl(dim: u32) -> String {
        format!(
            "CREATE TABLE \"node_embeddings\" (\n{}\n)",
            faceted_columns_sql(NonZeroU32::new(dim).expect("dim"))
        )
    }

    /// Opens the database and runs its first operation: one that does nothing
    /// of its own, so whatever happened to the file is the gate's doing.
    async fn operate(db: &Path) -> Result<SqliteStorage, SqliteError> {
        let storage = SqliteStorage::open_local(db).await?;
        storage.conn.with_conn(|_| Ok(())).await?;
        Ok(storage)
    }

    /// The refusal a corpus is turned away with, once for each of two
    /// operations: neither may run, and the second is refused like the first.
    async fn refusal(db: &Path) -> LegacyCorpusError {
        let storage = SqliteStorage::open_local(db)
            .await
            .expect("an open reads nothing");
        let ran = Arc::new(AtomicBool::new(false));
        let mut refusals = Vec::new();
        for _ in 0..2 {
            let flag = Arc::clone(&ran);
            let outcome = storage
                .conn
                .with_conn(move |_| {
                    flag.store(true, Ordering::SeqCst);
                    Ok(())
                })
                .await;
            match outcome {
                Err(SqliteError::LegacyCorpus(refusal)) => refusals.push(refusal),
                Err(other) => panic!("refused, but not as a legacy corpus: {other:?}"),
                Ok(()) => panic!("an operation was let through to a corpus that must be refused"),
            }
        }
        assert!(
            !ran.load(Ordering::SeqCst),
            "an operation ran on a corpus that was refused"
        );
        assert_eq!(refusals[0].to_string(), refusals[1].to_string());
        refusals.remove(0)
    }

    /// A small corpus in the replaced engine's shape, written by stock SQLite.
    /// Its rowids are out of key order and not contiguous, so a rebuild that
    /// renumbers rows is seen.
    fn small_legacy_corpus(table: &str) -> (TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = dir.path().join("hylla.db");
        let conn = raw(&db);
        conn.execute_batch(table).expect("legacy vector table");
        (dir, db)
    }

    fn insert_small_rows(db: &Path) {
        raw(db)
            .execute_batch(
                "INSERT INTO node_embeddings
                    (rowid, scope_kind, artifact_id, branch, node_id, facet, embedding,
                     version_start, version_end)
                 VALUES (7, 'artifact', 'a', 'main', 'a@main/x', 'content',
                         x'0000803f00000040', 1000000, 2000000),
                        (3, 'artifact', 'a', 'main', 'a@main/y', 'summary',
                         x'000000000000803f', 2000000, NULL)",
            )
            .expect("legacy rows");
    }

    #[tokio::test]
    async fn each_legacy_corpus_opens_migrated_with_every_row_as_it_was() {
        for (corpus, indexed) in CORPORA {
            let (_untouched_dir, untouched) = scratch_copy(corpus, "hylla.db");
            let (_dir, db) = scratch_copy(corpus, "hylla.db");
            let original = bytes(&db);
            let stored = rows(&untouched, STORED_ROWS_SQL);
            assert_eq!(stored.len(), STORED_VECTORS, "{corpus}");
            let schema_before = rows(&untouched, SCHEMA_SQL);
            let kept_before = kept_tables(&untouched);
            // The committed corpus is the shape this test was written for.
            let carried: Vec<bool> = INDEX_OBJECTS
                .iter()
                .map(|(kind, name)| {
                    schema_before
                        .iter()
                        .any(|row| text(&row[0]) == *kind && text(&row[1]) == *name)
                })
                .collect();
            assert_eq!(carried, vec![indexed; INDEX_OBJECTS.len()], "{corpus}");

            let storage = operate(&db).await.expect("opens");

            // Every object is as it was, the index objects are gone, and the
            // vector table is the one this adapter creates.
            let expected_schema: Rows = schema_before
                .iter()
                .filter(|row| !is_index_object(text(&row[0]), text(&row[1])))
                .map(|row| {
                    let mut row = row.clone();
                    if text(&row[0]) == "table" && text(&row[1]) == VECTOR_TABLE {
                        row[3] = Value::Text(rebuilt_ddl(DIM));
                    }
                    row
                })
                .collect();
            assert_eq!(rows(&db, SCHEMA_SQL), expected_schema, "{corpus}");
            assert_eq!(
                legacy_objects(&raw(&db)).expect("schema"),
                Vec::<String>::new()
            );
            assert_eq!(integrity(&db), ok(), "{corpus}");

            assert_eq!(rows(&db, STORED_ROWS_SQL), stored, "{corpus}");
            assert_eq!(kept_tables(&db), kept_before, "{corpus}");

            let backup = beside(&db, BACKUP_SUFFIX);
            assert!(
                bytes(&backup) == original,
                "{corpus}: the copy is not the original"
            );
            assert!(!beside(&db, PARTIAL_SUFFIX).exists(), "{corpus}");

            // The adapter takes the migrated table as its own at the stored
            // width, and refuses it at any other.
            storage
                .configure_embedding_dim(NonZeroU32::new(DIM).expect("dim"))
                .expect("configure dim");
            storage.ensure_schema().await.expect("ensure_schema");
            assert_eq!(rows(&db, STORED_ROWS_SQL), stored, "{corpus}");
            drop(storage);

            // A second open finds nothing to do and writes nothing.
            let migrated = bytes(&db);
            drop(operate(&db).await.expect("reopens"));
            assert!(bytes(&db) == migrated, "{corpus}: a second open wrote");
            assert!(
                bytes(&backup) == original,
                "{corpus}: a second open touched the copy"
            );
        }
    }

    /// An open reads nothing, and neither does declaring the lock wait: the
    /// file is first touched by the first operation, which then finds the
    /// corpus already migrated.
    #[tokio::test]
    async fn the_first_operation_and_nothing_before_it_migrates_the_corpus() {
        let (_dir, db) = scratch_copy("data", "hylla.db");
        let original = bytes(&db);
        let backup = beside(&db, BACKUP_SUFFIX);

        let storage = SqliteStorage::open_local(&db).await.expect("opens");
        storage
            .configure_write_contention(WriteContention::from_millis(50, 2, 0, 0).expect("policy"))
            .await
            .expect("declare the lock wait");
        assert!(
            bytes(&db) == original,
            "something before the first operation wrote"
        );
        assert!(
            !backup.exists(),
            "something before the first operation migrated"
        );

        let seen = storage
            .conn
            .with_conn(|conn| legacy_objects(conn))
            .await
            .expect("the first operation");
        assert_eq!(
            seen,
            Vec::<String>::new(),
            "the operation ran on an unmigrated corpus"
        );
        assert!(bytes(&backup) == original);
    }

    /// A rival holding the write lock stops the migration, not the open. The
    /// operation that met it does not run, and the next one, once the rival
    /// has let go, migrates.
    #[tokio::test]
    async fn a_rival_holding_the_write_lock_keeps_the_gate_shut_until_it_lets_go() {
        let (_dir, db) = scratch_copy("data", "hylla.db");
        let original = bytes(&db);
        let rival = raw(&db);
        rival
            .execute_batch("BEGIN IMMEDIATE")
            .expect("the rival takes the write lock");

        let storage = SqliteStorage::open_local(&db)
            .await
            .expect("an open needs no lock");
        let ran = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ran);
        let error = storage
            .conn
            .with_conn(move |_| {
                flag.store(true, Ordering::SeqCst);
                Ok(())
            })
            .await
            .expect_err("the migration cannot take the write lock");
        assert!(
            matches!(&error, SqliteError::Backend(busy) if busy.code()
                == Some(SqliteCode { primary: 5, extended: 5 })),
            "{error:?}"
        );
        assert!(!ran.load(Ordering::SeqCst), "the operation ran unmigrated");
        assert!(bytes(&db) == original, "the stopped migration wrote");
        assert!(!beside(&db, BACKUP_SUFFIX).exists());

        rival.execute_batch("ROLLBACK").expect("the rival lets go");
        let seen = storage
            .conn
            .with_conn(|conn| legacy_objects(conn))
            .await
            .expect("the next operation");
        assert_eq!(seen, Vec::<String>::new());
    }

    #[tokio::test]
    async fn a_database_the_replaced_engine_left_no_mark_on_is_opened_untouched() {
        let (_dir, db) = scratch_copy("data", "work.db");
        let original = bytes(&db);
        drop(operate(&db).await.expect("opens"));
        assert!(bytes(&db) == original, "the open wrote");
        assert!(!beside(&db, BACKUP_SUFFIX).exists());

        let dir = tempfile::tempdir().expect("tempdir");
        let fresh = dir.path().join("fresh.db");
        let storage = SqliteStorage::open_local(&fresh).await.expect("opens");
        storage.ensure_schema().await.expect("ensure_schema");
        assert!(!beside(&fresh, BACKUP_SUFFIX).exists());
    }

    /// Rowids that are neither contiguous nor in key order come through
    /// unchanged, and a closed window stays closed.
    #[tokio::test]
    async fn a_rebuild_keeps_each_rows_rowid_and_every_value() {
        let (_dir, db) = small_legacy_corpus(SMALL_LEGACY_TABLE);
        insert_small_rows(&db);
        let stored = rows(&db, STORED_ROWS_SQL);
        assert_eq!(
            stored.iter().map(|row| row[0].clone()).collect::<Vec<_>>(),
            vec![Value::Integer(3), Value::Integer(7)]
        );

        drop(operate(&db).await.expect("opens"));

        assert_eq!(rows(&db, STORED_ROWS_SQL), stored);
        assert_eq!(
            rows(
                &db,
                "SELECT sql FROM sqlite_master WHERE name = 'node_embeddings'"
            ),
            vec![vec![Value::Text(rebuilt_ddl(2))]]
        );
        assert_eq!(integrity(&db), ok());
    }

    /// An index dropped by a tool that knew nothing of its shadow tables
    /// leaves them behind; they go with the registry all the same.
    #[tokio::test]
    async fn shadow_tables_orphaned_by_an_earlier_index_drop_are_removed() {
        let (_dir, db) = scratch_copy("data", "hylla.db");
        let stored = rows(&db, STORED_ROWS_SQL);
        raw(&db)
            .execute_batch("DROP INDEX node_embeddings_vec_idx")
            .expect("stock SQLite drops the index");
        let orphaned = object_names(&db);
        assert!(orphaned.contains(&("table".into(), "node_embeddings_vec_idx_shadow".into())));

        drop(operate(&db).await.expect("opens"));

        let after = object_names(&db);
        for (kind, name) in INDEX_OBJECTS {
            assert!(
                !after.contains(&(kind.to_owned(), name.to_owned())),
                "{kind} {name} survived"
            );
        }
        assert_eq!(rows(&db, STORED_ROWS_SQL), stored);
        assert_eq!(integrity(&db), ok());
    }

    #[tokio::test]
    async fn a_copy_left_by_an_earlier_attempt_is_reused_and_a_half_written_one_is_replaced() {
        let (_dir, db) = scratch_copy("corpus-exact", "hylla.db");
        let original = bytes(&db);
        let backup = beside(&db, BACKUP_SUFFIX);
        std::fs::write(&backup, &original).expect("an earlier attempt's copy");
        drop(operate(&db).await.expect("opens"));
        assert!(bytes(&backup) == original);
        assert_eq!(
            legacy_objects(&raw(&db)).expect("schema"),
            Vec::<String>::new()
        );

        let (_dir, db) = scratch_copy("corpus-exact", "hylla.db");
        let partial = beside(&db, PARTIAL_SUFFIX);
        std::fs::write(&partial, b"cut off").expect("a copy cut off midway");
        drop(operate(&db).await.expect("opens"));
        assert!(bytes(&beside(&db, BACKUP_SUFFIX)) == original);
        assert!(!partial.exists());
    }

    /// The copy holds the whole corpus, so nobody the corpus is closed to may
    /// read it.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_copy_is_no_more_readable_than_the_corpus() {
        use std::os::unix::fs::PermissionsExt;

        let mode = |path: &Path| {
            let permissions = std::fs::metadata(path).expect("metadata").permissions();
            permissions.mode() & 0o777
        };
        let (_dir, db) = scratch_copy("corpus-exact", "hylla.db");
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o600)).expect("owner only");

        drop(operate(&db).await.expect("opens"));

        assert_eq!(mode(&beside(&db, BACKUP_SUFFIX)), 0o600);
        assert_eq!(mode(&db), 0o600);
    }

    #[tokio::test]
    async fn a_backup_name_already_holding_something_else_refuses_the_migration() {
        let (_dir, db) = scratch_copy("corpus-exact", "hylla.db");
        let original = bytes(&db);
        let backup = beside(&db, BACKUP_SUFFIX);
        std::fs::write(&backup, b"an earlier state").expect("something else");

        let refused = refusal(&db).await;
        assert!(
            matches!(&refused, LegacyCorpusError::BackupDiffers { path, backup: named }
                if *path == db && *named == backup),
            "{refused:?}"
        );
        assert!(bytes(&db) == original, "the refused corpus changed");
        assert_eq!(bytes(&backup), b"an earlier state".to_vec());
    }

    #[tokio::test]
    async fn a_corpus_in_write_ahead_log_mode_is_refused_and_the_same_corpus_out_of_it_migrates() {
        let (_dir, db) = small_legacy_corpus(SMALL_LEGACY_TABLE);
        insert_small_rows(&db);
        let stored = rows(&db, STORED_ROWS_SQL);
        raw(&db)
            .execute_batch("PRAGMA journal_mode = WAL")
            .expect("write-ahead log");

        let refused = refusal(&db).await;
        assert!(
            matches!(&refused, LegacyCorpusError::WriteAheadLog { path } if *path == db),
            "{refused:?}"
        );
        assert!(!beside(&db, BACKUP_SUFFIX).exists());
        assert_eq!(rows(&db, STORED_ROWS_SQL), stored);
        assert_eq!(
            legacy_objects(&raw(&db)).expect("schema"),
            vec!["table node_embeddings".to_owned()]
        );

        raw(&db)
            .execute_batch("PRAGMA journal_mode = DELETE")
            .expect("rollback journal");
        drop(operate(&db).await.expect("opens"));
        assert_eq!(rows(&db, STORED_ROWS_SQL), stored);
    }

    #[tokio::test]
    async fn a_vector_table_of_another_shape_is_refused_and_left_as_found() {
        // The shape before one node could hold two vectors: no `facet`.
        let unfaceted = "CREATE TABLE node_embeddings (
            scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
            node_id TEXT NOT NULL, embedding F32_BLOB(2) NOT NULL,
            version_start INTEGER NOT NULL, version_end INTEGER,
            PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start))";
        let (_dir, db) = small_legacy_corpus(unfaceted);
        raw(&db)
            .execute_batch(
                "INSERT INTO node_embeddings VALUES
                    ('artifact', 'a', 'main', 'a@main/x', x'0000803f00000040', 1000000, NULL)",
            )
            .expect("legacy row");
        let original = bytes(&db);

        let refused = refusal(&db).await;
        assert!(
            matches!(&refused, LegacyCorpusError::VectorTableShape { ddl } if ddl == unfaceted),
            "{refused:?}"
        );
        assert!(bytes(&db) == original, "the refused corpus changed");

        let (_dir, db) =
            small_legacy_corpus(&SMALL_LEGACY_TABLE.replace("F32_BLOB(2)", "F32_BLOB"));
        let original = bytes(&db);
        let refused = refusal(&db).await;
        assert!(
            matches!(&refused, LegacyCorpusError::VectorColumnType { declared }
                if declared == "F32_BLOB"),
            "{refused:?}"
        );
        assert!(bytes(&db) == original, "the refused corpus changed");
    }

    /// The rebuilt table's width CHECK judges every stored vector on the way
    /// in, so one of another width stops the migration rather than being
    /// filed where no search could compare it.
    #[tokio::test]
    async fn a_stored_vector_of_the_wrong_width_stops_the_migration_and_nothing_changes() {
        let (_dir, db) = small_legacy_corpus(SMALL_LEGACY_TABLE);
        insert_small_rows(&db);
        raw(&db)
            .execute_batch(
                "INSERT INTO node_embeddings VALUES
                    ('artifact', 'a', 'main', 'a@main/z', 'content', x'0000803f', 1000000, NULL)",
            )
            .expect("a one-float vector in a two-float table");
        let original = bytes(&db);

        let error = match operate(&db).await {
            Err(SqliteError::Backend(error)) => error,
            Err(other) => panic!("{other:?}"),
            Ok(_) => panic!("a store was opened over a vector no search can compare"),
        };
        // SQLITE_CONSTRAINT_CHECK = SQLITE_CONSTRAINT (19) | (1 << 8).
        assert_eq!(
            error.code(),
            Some(SqliteCode {
                primary: 19,
                extended: 275
            }),
            "{error}"
        );
        assert!(
            bytes(&db) == original,
            "the stopped migration changed the corpus"
        );
    }

    #[tokio::test]
    async fn an_object_the_migration_cannot_remove_refuses_it_and_nothing_changes() {
        let (_dir, db) = scratch_copy("corpus-exact", "hylla.db");
        raw(&db)
            .execute_batch("CREATE TABLE libsql_notes (note TEXT)")
            .expect("an object naming the replaced engine");
        let original = bytes(&db);

        let refused = refusal(&db).await;
        assert!(
            matches!(&refused, LegacyCorpusError::Leftover { objects }
                if *objects == ["table libsql_notes"]),
            "{refused:?}"
        );
        assert!(bytes(&db) == original, "the refused corpus changed");
    }

    #[test]
    fn only_the_replaced_engines_vector_type_names_a_width() {
        let width = |n| Some(NonZeroU32::new(n).expect("width"));
        assert_eq!(
            legacy_vector_width("F32_BLOB(1536)").expect("width"),
            width(1536)
        );
        assert_eq!(
            legacy_vector_width("f32_blob( 8 )").expect("width"),
            width(8)
        );
        assert_eq!(legacy_vector_width("BLOB").expect("another type"), None);
        assert_eq!(legacy_vector_width("").expect("no type"), None);
        for declared in [
            "F32_BLOB",
            "F32_BLOB()",
            "F32_BLOB(0)",
            "F32_BLOB(x)",
            "F32_BLOB(8",
        ] {
            assert!(
                matches!(
                    legacy_vector_width(declared),
                    Err(LegacyCorpusError::VectorColumnType { declared: named }) if named == declared
                ),
                "{declared}"
            );
        }
    }

    const STEPS: [Step; 6] = [
        Step::BackedUp,
        Step::IndexesDropped,
        Step::ShadowTablesDropped,
        Step::RowsCopied,
        Step::TableSwapped,
        Step::Committed,
    ];

    /// Names the step the child half of the kill test stops at.
    const CHILD_STEP: &str = "HYLLA_LEGACY_CORPUS_TEST_STOP_AT";
    /// The corpus the child migrates.
    const CHILD_DB: &str = "HYLLA_LEGACY_CORPUS_TEST_DB";
    /// The file the child writes once it has stopped.
    const CHILD_READY: &str = "HYLLA_LEGACY_CORPUS_TEST_READY";
    const REACHED: &str = "reached";
    /// Long enough that only a broken test reaches it.
    const CHILD_PATIENCE: Duration = Duration::from_secs(180);

    /// The stopped child. Dropping it kills the process, so an assertion that
    /// fails while the child is stopped leaves no process behind.
    struct Stopped(std::process::Child);

    impl Drop for Stopped {
        fn drop(&mut self) {
            // A child that is already dead is the outcome wanted, so neither
            // refusal means anything here.
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// The child half: migrates the named corpus and stops, lock held, at the
    /// named step, until the parent kills it.
    fn stop_at(step: &str) -> ! {
        let db = PathBuf::from(std::env::var_os(CHILD_DB).expect("the corpus to migrate"));
        let ready = PathBuf::from(std::env::var_os(CHILD_READY).expect("the ready file"));
        let tell = |said: &str| {
            let draft = beside(&ready, ".draft");
            std::fs::write(&draft, said).expect("write the ready file");
            std::fs::rename(&draft, &ready).expect("publish the ready file");
        };
        let mut conn = Connection::open(&db).expect("open the corpus");
        // A cache too small to hold the migration makes SQLite write changed
        // pages into the corpus file before the commit: the state a kill has
        // to be survived from.
        conn.execute_batch("PRAGMA cache_size = 1")
            .expect("a one-page cache");
        let outcome = migrate(&mut conn, &db, &mut |reached| {
            if format!("{reached:?}") == step {
                tell(REACHED);
                // Bounded, so a parent that dies before the kill does not
                // leave this process behind for good.
                std::thread::sleep(CHILD_PATIENCE);
                std::process::exit(2);
            }
        });
        tell(&format!(
            "the migration ended without stopping: {outcome:?}"
        ));
        std::process::exit(1)
    }

    /// A process killed at each step of the migration leaves a corpus that is
    /// the original byte for byte, or the finished migration, and never
    /// anything between. The next open then finishes the work.
    ///
    /// The kill is a real one: this test runs itself again as a child that
    /// stops inside the migration, and kills that process.
    #[test]
    fn a_migration_killed_at_any_step_leaves_the_corpus_fully_old_or_fully_new() {
        const NAME: &str = "legacy_corpus::tests::\
             a_migration_killed_at_any_step_leaves_the_corpus_fully_old_or_fully_new";
        if let Ok(step) = std::env::var(CHILD_STEP) {
            stop_at(&step);
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");

        for (corpus, _) in CORPORA {
            let (_untouched_dir, untouched) = scratch_copy(corpus, "hylla.db");
            let stored = rows(&untouched, STORED_ROWS_SQL);
            let kept = kept_tables(&untouched);
            let mut torn_at = Vec::new();

            for step in STEPS {
                let (dir, db) = scratch_copy(corpus, "hylla.db");
                let original = bytes(&db);
                let ready = dir.path().join("ready");
                let mut child = Stopped(
                    Command::new(std::env::current_exe().expect("test binary"))
                        .args(["--exact", NAME, "--nocapture", "--test-threads=1"])
                        .env(CHILD_STEP, format!("{step:?}"))
                        .env(CHILD_DB, &db)
                        .env(CHILD_READY, &ready)
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .expect("the child starts"),
                );
                let started = Instant::now();
                while !ready.exists() {
                    if let Some(status) = child.0.try_wait().expect("child status") {
                        panic!("{corpus} {step:?}: the child ended before stopping: {status}");
                    }
                    assert!(
                        started.elapsed() <= CHILD_PATIENCE,
                        "{corpus} {step:?}: the child never reached the step"
                    );
                    std::thread::sleep(Duration::from_millis(20));
                }
                let said = std::fs::read_to_string(&ready).expect("ready file");
                assert_eq!(said, REACHED, "{corpus} {step:?}");

                // The untouched copy is on disk by the first step, before any
                // statement has written, and is the original at every later one.
                assert!(
                    bytes(&beside(&db, BACKUP_SUFFIX)) == original,
                    "{corpus} {step:?}: the copy is not the original"
                );

                // While the migration is inside its transaction no other
                // process can take the write lock — the copy did not let it go.
                let rival = raw(&db);
                let begun = rival.execute_batch("BEGIN IMMEDIATE");
                if step == Step::Committed {
                    begun.expect("a finished migration holds no lock");
                    rival.execute_batch("ROLLBACK").expect("rollback");
                } else {
                    let refused = begun.expect_err("the migrating process holds the write lock");
                    assert_eq!(
                        refused.sqlite_error_code(),
                        Some(rusqlite::ErrorCode::DatabaseBusy),
                        "{corpus} {step:?}: {refused}"
                    );
                }
                drop(rival);

                if bytes(&db) != original && step != Step::Committed {
                    assert!(
                        beside(&db, "-journal").exists(),
                        "{corpus} {step:?}: a half-written corpus with no journal to undo it"
                    );
                    torn_at.push(step);
                }

                child.0.kill().expect("kill the migrating process");
                child.0.wait().expect("the killed child is reaped");

                // The first read after the kill is what undoes a half-written
                // file, from the journal the dead process left.
                assert_eq!(
                    rows(&db, "SELECT count(name) > 0 FROM sqlite_master"),
                    vec![vec![Value::Integer(1)]]
                );
                if step == Step::Committed {
                    assert_eq!(
                        legacy_objects(&raw(&db)).expect("schema"),
                        Vec::<String>::new(),
                        "{corpus}: killed after the commit, yet not fully new"
                    );
                } else {
                    assert!(
                        bytes(&db) == original,
                        "{corpus} {step:?}: killed before the commit, yet not the original"
                    );
                    assert!(!beside(&db, "-journal").exists(), "{corpus} {step:?}");
                }

                // The next open finishes the migration, from either state.
                runtime.block_on(async {
                    drop(operate(&db).await.expect("opens after a kill"));
                });
                assert_eq!(
                    legacy_objects(&raw(&db)).expect("schema"),
                    Vec::<String>::new()
                );
                assert_eq!(rows(&db, STORED_ROWS_SQL), stored, "{corpus} {step:?}");
                assert_eq!(kept_tables(&db), kept, "{corpus} {step:?}");
                assert_eq!(integrity(&db), ok(), "{corpus} {step:?}");
                assert!(
                    bytes(&beside(&db, BACKUP_SUFFIX)) == original,
                    "{corpus} {step:?}: the copy is not the original"
                );
            }

            // The kills above were not all of an untouched file: by the time
            // the rows were copied the corpus file itself was half-written.
            assert!(
                torn_at.contains(&Step::RowsCopied) && torn_at.contains(&Step::TableSwapped),
                "{corpus}: no kill caught the corpus half-written: {torn_at:?}"
            );
        }
    }
}
