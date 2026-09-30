//! Proves a data directory survived a change to the engine under it: every
//! table and every row of the four databases, compared old against new, and
//! every other file the directory holds.
//!
//! Built for a check that has to be run on the developer's own data, on a COPY
//! of his data directory, before the copy is trusted. So it names every
//! difference — database, table, row key, column — and never lets a count
//! stand in for them, and it opens both sides READ-ONLY so the check cannot
//! become a write to the data it is checking.
//!
//! - Every non-virtual table is compared; one on a single side is a
//!   difference, as is a table, index, trigger or view whose `CREATE` text
//!   changed. A table on a single side still has its rows counted on that
//!   side, so the totals are every row each side holds.
//! - Text is read as its stored bytes and compared on every one of them. Text
//!   that is not UTF-8 is named per row and column: SQLite and
//!   `integrity_check` accept it, but Hylla cannot read it.
//! - A table the engine cannot read is named, and the rest is still
//!   compared. [`Comparison::unreadable`] lists both kinds.
//! - Rows are matched on the primary key when every key column is on both
//!   sides, and as whole rows otherwise, so a table without a key still
//!   compares as a multiset.
//! - Columns are compared by NAME, so a rebuilt table whose column order moved
//!   still matches. A column one side lacks, or whose declared type changed,
//!   is one difference for the table, never one per row.
//! - A rowid table's rowids are compared as values, under [`ROWID_COLUMN`].
//! - A vector column (declared `F32_BLOB` on either side) is compared by its
//!   decoded floats, bit for bit: a re-encoding that keeps every value is not
//!   a difference, and one that loses a value is.
//! - An FTS5 table is compared by what it answers: every token either side's
//!   indexed text holds is queried on both, and the ranked rowids and bm25
//!   scores must agree bit for bit. Any other virtual table is a difference,
//!   because nothing here can read what it answers.
//! - `PRAGMA integrity_check` must answer `ok` on both sides, and every
//!   pragma in [`COMPARED_PRAGMAS`] must agree.
//! - Every other file and directory under the data directory is listed, and
//!   one that is missing from a side or whose bytes changed is a difference.
//!
//! **The engine is one seam.** `Handle` is the only code that touches the
//! SQL driver; everything else works on [`Cell`]. Run on real data, the
//! binary is built from the last commit BEFORE the engine swap: that build
//! reads the old files (its own format) and the new ones (plain SQLite, which
//! it also reads), so the instrument checking the swap is not itself part of
//! the swap. `tests/data_compare.rs` holds it to reading a post-swap file.
//!
//! Lives in test support rather than xtask because the migration's own tests
//! call it as a library on fixtures, and the `compare_data_dirs` binary beside
//! it runs the same code on a real copy; xtask builds neither the storage
//! driver nor the fixtures.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The databases a Hylla data directory holds, by file name.
pub const DATABASE_FILES: [&str; 4] = ["hylla.db", "settings.db", "audit.db", "work.db"];

/// The pragmas compared on every database, each because it states something
/// the data depends on:
///
/// - `user_version`: the settings and audit stores record their schema
///   version here; a migration that moves it moves which migrations run next.
/// - `application_id`: names the file's owner to any tool that opens it.
/// - `encoding`: how every text value is stored.
/// - `auto_vacuum`: a file-level mode only a `VACUUM` can change.
/// - `page_size`: also fixed until a `VACUUM`; a different value means the
///   file was rebuilt, which a migration must declare rather than do quietly.
/// - `journal_mode`: WAL is recorded in the file itself, and it decides how
///   readers and writers meet.
///
/// Not compared, because they move with ANY write and so say nothing about
/// whether data survived: `schema_version` (the schema diff states what it
/// counts), `page_count`, `freelist_count` and `data_version`.
pub const COMPARED_PRAGMAS: [&str; 6] = [
    "user_version",
    "application_id",
    "encoding",
    "auto_vacuum",
    "page_size",
    "journal_mode",
];

/// Which directory a fact was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The directory before the change.
    Old,
    /// The directory after it.
    New,
}

impl fmt::Display for Side {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Old => "old",
            Self::New => "new",
        })
    }
}

/// A failure to READ either side; a difference between them is never an error.
#[derive(Debug, thiserror::Error)]
pub enum CompareError {
    /// The engine refused an open or a read.
    #[error("{side} {path}: {during}: {detail}")]
    Engine {
        /// Which side the refusal came from.
        side: Side,
        /// The database file.
        path: PathBuf,
        /// What was being done.
        during: String,
        /// The engine's own message.
        detail: String,
    },
    /// The file system refused a read of the data directory.
    #[error("{side} {path}: {source}")]
    Io {
        /// Which side the refusal came from.
        side: Side,
        /// The path being read.
        path: PathBuf,
        /// The file system's own error.
        #[source]
        source: std::io::Error,
    },
}

/// One FTS5 match: the row and its bm25 score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FtsHit {
    /// The matched rowid.
    pub rowid: i64,
    /// `bm25()` for the match.
    pub bm25: f64,
}

/// What one path under a data directory is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileFacts {
    /// A regular file.
    File {
        /// Its length.
        bytes: u64,
        /// The sha256 of its bytes, hex.
        sha256: String,
    },
    /// A directory; its entries are listed on their own.
    Dir,
    /// A symbolic link, never followed.
    Symlink {
        /// Where it points.
        target: PathBuf,
    },
    /// Anything else (a socket, a device).
    Other,
}

/// One path under the data directory that is not one of [`DATABASE_FILES`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherFile {
    /// Relative to the data directory, `/`-separated.
    pub path: String,
    /// What the old side holds there.
    pub old: Option<FileFacts>,
    /// What the new side holds there.
    pub new: Option<FileFacts>,
    /// A journal, WAL or shared-memory file beside one of the databases. Its
    /// content is read THROUGH that database, so it is listed and never
    /// compared on its own.
    pub companion: bool,
}

/// One way the new side differs from the old.
#[derive(Debug, Clone, PartialEq)]
pub enum Difference {
    /// A database file is absent from one or both directories.
    DatabaseMissing {
        /// The file name.
        file: String,
        /// The sides it is missing from.
        missing_from: Vec<Side>,
    },
    /// `PRAGMA integrity_check` answered something other than `ok`.
    IntegrityCheck {
        /// The file name.
        file: String,
        /// The side that failed.
        side: Side,
        /// Every line the check reported.
        report: Vec<String>,
    },
    /// A pragma in [`COMPARED_PRAGMAS`] answers differently.
    PragmaChanged {
        /// The file name.
        file: String,
        /// The pragma.
        pragma: String,
        /// The old answer.
        old: String,
        /// The new answer.
        new: String,
    },
    /// A table, index, trigger or view exists on one side only.
    SchemaObjectOnlyIn {
        /// The file name.
        file: String,
        /// `table`, `index`, `trigger` or `view`.
        kind: String,
        /// The object's name.
        name: String,
        /// The side holding it.
        side: Side,
    },
    /// An object exists on both sides with different definitions.
    SchemaObjectChanged {
        /// The file name.
        file: String,
        /// `table`, `index`, `trigger` or `view`.
        kind: String,
        /// The object's name.
        name: String,
        /// The old `CREATE` text; `None` for an automatic index.
        old_sql: Option<String>,
        /// The new `CREATE` text.
        new_sql: Option<String>,
    },
    /// A virtual table that is not FTS5 on both sides: what it answers cannot
    /// be read here, so it cannot be shown to have survived.
    VirtualTableNotCompared {
        /// The file name.
        file: String,
        /// The table.
        table: String,
    },
    /// A table could not be read on one side, so its rows were not compared.
    TableUnreadable {
        /// The file name.
        file: String,
        /// The table.
        table: String,
        /// The engine's refusal.
        error: String,
    },
    /// A column exists on one side only.
    ColumnOnlyIn {
        /// The file name.
        file: String,
        /// The table.
        table: String,
        /// The column.
        column: String,
        /// The side holding it.
        side: Side,
    },
    /// A column's declared type differs.
    ColumnTypeChanged {
        /// The file name.
        file: String,
        /// The table.
        table: String,
        /// The column.
        column: String,
        /// The old declared type.
        old_type: String,
        /// The new declared type.
        new_type: String,
    },
    /// The row counts differ.
    RowCount {
        /// The file name.
        file: String,
        /// The table.
        table: String,
        /// Rows on the old side.
        old: u64,
        /// Rows on the new side.
        new: u64,
    },
    /// A row exists on one side only.
    RowOnlyIn {
        /// The file name.
        file: String,
        /// The table.
        table: String,
        /// The side holding it.
        side: Side,
        /// The row's key, rendered.
        key: String,
    },
    /// A row exists on both sides with different values.
    RowChanged {
        /// The file name.
        file: String,
        /// The table.
        table: String,
        /// The row's key, rendered.
        key: String,
        /// Every column whose value differs.
        columns: Vec<String>,
    },
    /// A vector column holds a blob that does not decode as `f32`s.
    VectorUndecodable {
        /// The file name.
        file: String,
        /// The table.
        table: String,
        /// The column.
        column: String,
        /// The side holding it.
        side: Side,
        /// The row's key, rendered.
        key: String,
        /// The blob's length.
        bytes: usize,
    },
    /// A text value whose stored bytes are not UTF-8: SQLite keeps them and
    /// `integrity_check` passes them, but Hylla cannot read them as text.
    TextNotUtf8 {
        /// The file name.
        file: String,
        /// The table.
        table: String,
        /// The column.
        column: String,
        /// The side holding it.
        side: Side,
        /// The row's key, rendered.
        key: String,
        /// The value's length in bytes.
        bytes: usize,
    },
    /// An FTS5 query answers differently.
    FtsAnswerChanged {
        /// The file name.
        file: String,
        /// The FTS5 table.
        table: String,
        /// The MATCH expression.
        query: String,
        /// The old answer, ranked.
        old: Vec<FtsHit>,
        /// The new answer, ranked.
        new: Vec<FtsHit>,
    },
    /// A path other than the databases exists on one side only.
    FileOnlyIn {
        /// Relative to the data directory.
        path: String,
        /// The side holding it.
        side: Side,
    },
    /// A path other than the databases holds something different.
    FileChanged {
        /// Relative to the data directory.
        path: String,
        /// The old side's.
        old: FileFacts,
        /// The new side's.
        new: FileFacts,
    },
}

impl fmt::Display for Difference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DatabaseMissing { file, missing_from } => {
                let sides: Vec<String> = missing_from.iter().map(Side::to_string).collect();
                write!(f, "{file}: missing from {}", sides.join(" and "))
            }
            Self::IntegrityCheck { file, side, report } => write!(
                f,
                "{file}: integrity_check on {side} answered: {}",
                report.join(" | ")
            ),
            Self::PragmaChanged {
                file,
                pragma,
                old,
                new,
            } => write!(f, "{file}: PRAGMA {pragma} was {old:?}, is {new:?}"),
            Self::SchemaObjectOnlyIn {
                file,
                kind,
                name,
                side,
            } => write!(f, "{file}: {kind} {name} only in {side}"),
            Self::SchemaObjectChanged {
                file,
                kind,
                name,
                old_sql,
                new_sql,
            } => write!(
                f,
                "{file}: {kind} {name} changed: old {old_sql:?} new {new_sql:?}"
            ),
            Self::VirtualTableNotCompared { file, table } => write!(
                f,
                "{file}: virtual table {table} is not FTS5 on both sides and was not compared"
            ),
            Self::TableUnreadable { file, table, error } => {
                write!(f, "{file}: {table} could not be read: {error}")
            }
            Self::ColumnOnlyIn {
                file,
                table,
                column,
                side,
            } => write!(f, "{file}: {table}.{column} only in {side}"),
            Self::ColumnTypeChanged {
                file,
                table,
                column,
                old_type,
                new_type,
            } => write!(
                f,
                "{file}: {table}.{column} type {old_type:?} became {new_type:?}"
            ),
            Self::RowCount {
                file,
                table,
                old,
                new,
            } => write!(f, "{file}: {table} has {old} rows old, {new} rows new"),
            Self::RowOnlyIn {
                file,
                table,
                side,
                key,
            } => write!(f, "{file}: {table} row [{key}] only in {side}"),
            Self::RowChanged {
                file,
                table,
                key,
                columns,
            } => write!(
                f,
                "{file}: {table} row [{key}] changed in {}",
                columns.join(", ")
            ),
            Self::VectorUndecodable {
                file,
                table,
                column,
                side,
                key,
                bytes,
            } => write!(
                f,
                "{file}: {table}.{column} row [{key}] on {side} holds {bytes} bytes that are not f32s"
            ),
            Self::TextNotUtf8 {
                file,
                table,
                column,
                side,
                key,
                bytes,
            } => write!(
                f,
                "{file}: {table}.{column} row [{key}] on {side} holds {bytes} bytes of text that are not UTF-8, so Hylla cannot read it"
            ),
            Self::FtsAnswerChanged {
                file,
                table,
                query,
                old,
                new,
            } => write!(
                f,
                "{file}: {table} MATCH {query} answered {old:?} old, {new:?} new"
            ),
            Self::FileOnlyIn { path, side } => write!(f, "{path}: only in {side}"),
            Self::FileChanged { path, old, new } => {
                write!(f, "{path}: was {old:?}, is {new:?}")
            }
        }
    }
}

/// What one table's comparison read, so a clean report still says how much it
/// looked at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableTally {
    /// The table.
    pub table: String,
    /// Every column whose values were compared, by name, with
    /// [`ROWID_COLUMN`] last for a rowid table.
    pub columns: Vec<String>,
    /// Rows read on the old side.
    pub old_rows: u64,
    /// Rows read on the new side.
    pub new_rows: u64,
    /// Vectors decoded on the old side.
    pub old_vectors: u64,
    /// Vectors decoded on the new side.
    pub new_vectors: u64,
}

/// What one FTS5 table's comparison asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FtsTally {
    /// The FTS5 table.
    pub table: String,
    /// Distinct token queries run on each side.
    pub queries: u64,
}

/// One database's comparison.
#[derive(Debug, Clone, PartialEq)]
pub struct DatabaseReport {
    /// The file name.
    pub file: String,
    /// Every table whose rows were compared.
    pub tables: Vec<TableTally>,
    /// Every FTS5 table whose answers were compared.
    pub fts: Vec<FtsTally>,
    /// Every pragma in [`COMPARED_PRAGMAS`] with the old side's answer.
    pub pragmas: Vec<(String, String)>,
    /// Every difference, in a stable order.
    pub differences: Vec<Difference>,
}

/// A whole data directory's comparison.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    /// One report per database file, in [`DATABASE_FILES`] order.
    pub databases: Vec<DatabaseReport>,
    /// Every other path under either directory, sorted.
    pub other_files: Vec<OtherFile>,
    /// Differences among [`Self::other_files`].
    pub file_differences: Vec<Difference>,
}

impl Comparison {
    /// Every difference across every database and every other file.
    pub fn differences(&self) -> impl Iterator<Item = &Difference> {
        self.databases
            .iter()
            .flat_map(|db| db.differences.iter())
            .chain(self.file_differences.iter())
    }

    /// True when nothing differs.
    #[must_use]
    pub fn is_identical(&self) -> bool {
        self.differences().next().is_none()
    }

    /// Every difference that is data this comparison, or Hylla, could not
    /// read: a table the engine refused, or text that is not UTF-8. Whatever
    /// else was read is still reported beside them.
    pub fn unreadable(&self) -> impl Iterator<Item = &Difference> {
        self.differences().filter(|difference| {
            matches!(
                difference,
                Difference::TableUnreadable { .. } | Difference::TextNotUtf8 { .. }
            )
        })
    }
}

impl fmt::Display for Comparison {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for db in &self.databases {
            let rows = |pick: fn(&TableTally) -> u64| db.tables.iter().map(pick).sum::<u64>();
            writeln!(
                f,
                "{}: {} tables, {} rows old, {} rows new, {} vectors old, {} vectors new, {} FTS queries",
                db.file,
                db.tables.len(),
                rows(|t| t.old_rows),
                rows(|t| t.new_rows),
                rows(|t| t.old_vectors),
                rows(|t| t.new_vectors),
                db.fts.iter().map(|t| t.queries).sum::<u64>(),
            )?;
            for difference in &db.differences {
                writeln!(f, "  DIFFERENT {difference}")?;
            }
        }
        writeln!(f, "other files: {}", self.other_files.len())?;
        for other in &self.other_files {
            let note = if other.companion {
                " (read through its database)"
            } else {
                ""
            };
            writeln!(
                f,
                "  {}: old {:?}, new {:?}{note}",
                other.path, other.old, other.new
            )?;
        }
        for difference in &self.file_differences {
            writeln!(f, "  DIFFERENT {difference}")?;
        }
        let count = self.differences().count();
        let unreadable = self.unreadable().count();
        if count == 0 {
            write!(f, "IDENTICAL")
        } else if unreadable == 0 {
            write!(f, "DIFFERENT: {count} differences")
        } else {
            write!(
                f,
                "DIFFERENT: {count} differences, {unreadable} of them unreadable"
            )
        }
    }
}

/// Compares the four databases of two data directories, and lists and
/// compares everything else under them.
///
/// # Errors
/// [`CompareError`] when either side cannot be opened or read.
pub async fn compare_data_dirs(old: &Path, new: &Path) -> Result<Comparison, CompareError> {
    let mut databases = Vec::new();
    for file in DATABASE_FILES {
        let (old_path, new_path) = (old.join(file), new.join(file));
        let missing_from: Vec<Side> = [(Side::Old, &old_path), (Side::New, &new_path)]
            .into_iter()
            .filter(|(_, path)| !path.is_file())
            .map(|(side, _)| side)
            .collect();
        if missing_from.is_empty() {
            databases.push(compare_databases(file, &old_path, &new_path).await?);
        } else {
            databases.push(DatabaseReport {
                file: file.to_owned(),
                tables: Vec::new(),
                fts: Vec::new(),
                pragmas: Vec::new(),
                differences: vec![Difference::DatabaseMissing {
                    file: file.to_owned(),
                    missing_from,
                }],
            });
        }
    }
    let (other_files, file_differences) = compare_other_files(old, new)?;
    Ok(Comparison {
        databases,
        other_files,
        file_differences,
    })
}

/// Compares one database file against another; `file` names it in the report.
///
/// # Errors
/// [`CompareError`] when either side cannot be opened, or its schema read.
/// A table that cannot be read is a [`Difference::TableUnreadable`], so one
/// damaged table never hides the rest of the report.
pub async fn compare_databases(
    file: &str,
    old: &Path,
    new: &Path,
) -> Result<DatabaseReport, CompareError> {
    let old = Handle::open(Side::Old, old).await?;
    let new = Handle::open(Side::New, new).await?;
    let mut report = DatabaseReport {
        file: file.to_owned(),
        tables: Vec::new(),
        fts: Vec::new(),
        pragmas: Vec::new(),
        differences: Vec::new(),
    };

    for handle in [&old, &new] {
        // A check the engine cannot even run is a failed check, not a failed
        // comparison: stock SQLite refuses to integrity-check a corpus still
        // carrying the libsql vector index, and every other difference still
        // has to be reported.
        let answer = match handle
            .strings("PRAGMA integrity_check", "integrity_check")
            .await
        {
            Ok(answer) => answer,
            Err(refused) => vec![format!("the check could not run: {refused}")],
        };
        if answer != ["ok"] {
            report.differences.push(Difference::IntegrityCheck {
                file: file.to_owned(),
                side: handle.side,
                report: answer,
            });
        }
    }

    for pragma in COMPARED_PRAGMAS {
        let sql = format!("PRAGMA {pragma}");
        let old_answer = old.strings(&sql, &sql).await?.join(",");
        let new_answer = new.strings(&sql, &sql).await?.join(",");
        if old_answer != new_answer {
            report.differences.push(Difference::PragmaChanged {
                file: file.to_owned(),
                pragma: pragma.to_owned(),
                old: old_answer.clone(),
                new: new_answer,
            });
        }
        report.pragmas.push((pragma.to_owned(), old_answer));
    }

    let old_schema = old.schema().await?;
    let new_schema = new.schema().await?;
    for (key, old_object) in &old_schema {
        match new_schema.get(key) {
            None => report.differences.push(Difference::SchemaObjectOnlyIn {
                file: file.to_owned(),
                kind: key.0.clone(),
                name: key.1.clone(),
                side: Side::Old,
            }),
            Some(new_object) if new_object.sql != old_object.sql => {
                report.differences.push(Difference::SchemaObjectChanged {
                    file: file.to_owned(),
                    kind: key.0.clone(),
                    name: key.1.clone(),
                    old_sql: old_object.sql.clone(),
                    new_sql: new_object.sql.clone(),
                });
            }
            Some(_) => {}
        }
    }
    for key in new_schema
        .keys()
        .filter(|key| !old_schema.contains_key(*key))
    {
        report.differences.push(Difference::SchemaObjectOnlyIn {
            file: file.to_owned(),
            kind: key.0.clone(),
            name: key.1.clone(),
            side: Side::New,
        });
    }

    let shared = old_schema
        .iter()
        .filter(|(key, _)| key.0 == "table")
        .filter_map(|(key, old_object)| {
            new_schema
                .get(key)
                .map(|new_object| (key.1.as_str(), old_object, new_object))
        });
    for (table, old_object, new_object) in shared {
        let read = if old_object.is_virtual() || new_object.is_virtual() {
            if !(old_object.is_fts5() && new_object.is_fts5()) {
                report
                    .differences
                    .push(Difference::VirtualTableNotCompared {
                        file: file.to_owned(),
                        table: table.to_owned(),
                    });
                continue;
            }
            compare_fts(file, table, &old, &new, &mut report).await
        } else {
            let rowid = old_object.has_rowid() && new_object.has_rowid();
            compare_table(file, table, rowid, &old, &new, &mut report).await
        };
        name_if_unreadable(&mut report, table, read);
    }

    // A table on one side only is already a difference above, and its rows
    // have nothing to be matched against — but they are still rows that side
    // holds, and a total that leaves them out hides what went with the table.
    // A virtual table's rows live in its shadow tables, counted on their own.
    let one_sided = [
        (&old, &old_schema, &new_schema),
        (&new, &new_schema, &old_schema),
    ]
    .into_iter()
    .flat_map(|(handle, ours, theirs)| {
        ours.iter()
            .filter(|(key, object)| {
                key.0 == "table" && !object.is_virtual() && !theirs.contains_key(*key)
            })
            .map(move |(key, object)| (handle, key.1.as_str(), object.has_rowid()))
    });
    for (handle, table, rowid) in one_sided {
        let read = count_one_side(table, rowid, handle, &mut report).await;
        name_if_unreadable(&mut report, table, read);
    }
    Ok(report)
}

/// The one place a table's read failure becomes a reported difference, so
/// one damaged table never hides the rest of the report.
fn name_if_unreadable(report: &mut DatabaseReport, table: &str, read: Result<(), CompareError>) {
    if let Err(refused) = read {
        report.differences.push(Difference::TableUnreadable {
            file: report.file.clone(),
            table: table.to_owned(),
            error: refused.to_string(),
        });
    }
}

/// The label a row's rowid is compared under: not a declared column, and not
/// a name a declared column can shadow.
pub const ROWID_COLUMN: &str = "(rowid)";

/// One value read from a database, independent of the engine that read it.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    /// SQL NULL.
    Null,
    /// A 64-bit integer.
    Integer(i64),
    /// A 64-bit float.
    Real(f64),
    /// UTF-8 text.
    Text(String),
    /// Text whose stored bytes are not UTF-8, as stored.
    NotUtf8Text(Vec<u8>),
    /// Bytes.
    Blob(Vec<u8>),
}

/// One side's open, read-only database: the ONLY code that touches the SQL
/// engine, so moving to another engine is this block and nothing else.
struct Handle {
    side: Side,
    path: PathBuf,
    /// Whether text is stored as UTF-8, so its stored bytes ARE the text. In
    /// a UTF-16 file they are not, and the engine's own conversion is used.
    utf8: bool,
    conn: libsql::Connection,
    _db: libsql::Database,
}

impl Handle {
    async fn open(side: Side, path: &Path) -> Result<Self, CompareError> {
        let fail = |during: &str, error: libsql::Error| CompareError::Engine {
            side,
            path: path.to_path_buf(),
            during: during.to_owned(),
            detail: error.to_string(),
        };
        let db = libsql::Builder::new_local(path)
            .flags(libsql::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .build()
            .await
            .map_err(|e| fail("open read-only", e))?;
        let conn = db.connect().map_err(|e| fail("connect", e))?;
        let mut handle = Self {
            side,
            path: path.to_path_buf(),
            utf8: false,
            conn,
            _db: db,
        };
        handle.utf8 = handle
            .strings("PRAGMA encoding", "read the text encoding")
            .await?
            == ["UTF-8"];
        Ok(handle)
    }

    /// Runs `SELECT <expressions> <from>`, handing each row to `each` with
    /// every text value read as its stored bytes. The driver reads text
    /// through a C string, which panics on bytes that are not UTF-8 and ends
    /// at the first NUL; asking SQLite for the value as a blob hands over
    /// every byte, and its `typeof` says it was text.
    async fn each_stored_row(
        &self,
        expressions: &[String],
        from: &str,
        during: &str,
        mut each: impl FnMut(Vec<Cell>),
    ) -> Result<(), CompareError> {
        if !self.utf8 {
            return self
                .each_row(
                    &format!("SELECT {} {from}", expressions.join(", ")),
                    Vec::new(),
                    during,
                    each,
                )
                .await;
        }
        let projection = expressions
            .iter()
            .map(|e| {
                format!(
                    "typeof({e}), CASE typeof({e}) WHEN 'text' THEN CAST({e} AS BLOB) ELSE {e} END"
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.each_row(
            &format!("SELECT {projection} {from}"),
            Vec::new(),
            during,
            |cells| {
                let mut values = Vec::with_capacity(cells.len() / 2);
                let mut cells = cells.into_iter();
                while let (Some(kind), Some(value)) = (cells.next(), cells.next()) {
                    values.push(match (kind, value) {
                        (Cell::Text(kind), Cell::Blob(bytes)) if kind == "text" => {
                            match String::from_utf8(bytes) {
                                Ok(text) => Cell::Text(text),
                                Err(not_utf8) => Cell::NotUtf8Text(not_utf8.into_bytes()),
                            }
                        }
                        (_, value) => value,
                    });
                }
                each(values);
            },
        )
        .await
    }

    fn fail(&self, during: &str, error: &libsql::Error) -> CompareError {
        CompareError::Engine {
            side: self.side,
            path: self.path.clone(),
            during: during.to_owned(),
            detail: error.to_string(),
        }
    }

    /// Runs `sql` with `params`, handing each row to `each` as it is read, so
    /// a whole table is never held.
    async fn each_row(
        &self,
        sql: &str,
        params: Vec<String>,
        during: &str,
        mut each: impl FnMut(Vec<Cell>),
    ) -> Result<(), CompareError> {
        let params: Vec<libsql::Value> = params.into_iter().map(libsql::Value::Text).collect();
        let mut rows = self
            .conn
            .query(sql, params)
            .await
            .map_err(|e| self.fail(during, &e))?;
        while let Some(row) = rows.next().await.map_err(|e| self.fail(during, &e))? {
            let mut cells = Vec::new();
            for index in 0..row.column_count() {
                cells.push(
                    match row.get_value(index).map_err(|e| self.fail(during, &e))? {
                        libsql::Value::Null => Cell::Null,
                        libsql::Value::Integer(n) => Cell::Integer(n),
                        libsql::Value::Real(r) => Cell::Real(r),
                        libsql::Value::Text(t) => Cell::Text(t),
                        libsql::Value::Blob(b) => Cell::Blob(b),
                    },
                );
            }
            each(cells);
        }
        Ok(())
    }
}

impl Handle {
    async fn rows(
        &self,
        sql: &str,
        params: Vec<String>,
        during: &str,
    ) -> Result<Vec<Vec<Cell>>, CompareError> {
        let mut out = Vec::new();
        self.each_row(sql, params, during, |row| out.push(row))
            .await?;
        Ok(out)
    }

    async fn strings(&self, sql: &str, during: &str) -> Result<Vec<String>, CompareError> {
        Ok(self
            .rows(sql, Vec::new(), during)
            .await?
            .into_iter()
            .map(|row| match row.into_iter().next() {
                Some(Cell::Text(text)) => text,
                Some(Cell::Integer(n)) => n.to_string(),
                other => format!("{other:?}"),
            })
            .collect())
    }

    /// Ordered, so every report lists its differences in one stable order.
    async fn schema(&self) -> Result<BTreeMap<(String, String), SchemaObject>, CompareError> {
        let rows = self
            .rows(
                "SELECT type, name, sql FROM sqlite_master",
                Vec::new(),
                "read sqlite_master",
            )
            .await?;
        let mut schema = BTreeMap::new();
        for row in rows {
            let text = |cell: &Cell| match cell {
                Cell::Text(text) => Some(text.clone()),
                _ => None,
            };
            let (Some(kind), Some(name)) = (text(&row[0]), text(&row[1])) else {
                continue;
            };
            schema.insert((kind, name), SchemaObject { sql: text(&row[2]) });
        }
        Ok(schema)
    }

    async fn columns(&self, table: &str) -> Result<Vec<ColumnInfo>, CompareError> {
        let rows = self
            .rows(
                &format!("PRAGMA table_info({})", quote_ident(table)),
                Vec::new(),
                &format!("read the columns of {table}"),
            )
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| ColumnInfo {
                name: match &row[1] {
                    Cell::Text(text) => text.clone(),
                    other => format!("{other:?}"),
                },
                declared: match &row[2] {
                    Cell::Text(text) => text.clone(),
                    _ => String::new(),
                },
                pk: match row[5] {
                    Cell::Integer(pk) => pk,
                    _ => 0,
                },
            })
            .collect())
    }
}

/// One `sqlite_master` entry.
struct SchemaObject {
    sql: Option<String>,
}

impl SchemaObject {
    fn upper_sql(&self) -> String {
        self.sql
            .as_deref()
            .unwrap_or("")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_uppercase()
    }

    fn is_virtual(&self) -> bool {
        self.upper_sql().starts_with("CREATE VIRTUAL TABLE")
    }

    fn is_fts5(&self) -> bool {
        self.is_virtual() && self.upper_sql().contains("USING FTS5")
    }

    fn has_rowid(&self) -> bool {
        !self.upper_sql().contains("WITHOUT ROWID")
    }
}

/// One column as `PRAGMA table_info` declares it.
struct ColumnInfo {
    name: String,
    declared: String,
    pk: i64,
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// How one table's rows are read and matched on both sides.
struct TablePlan {
    /// Every column both sides hold, sorted by name.
    columns: Vec<String>,
    /// Positions in `columns` that identify a row.
    key: Vec<usize>,
    /// Positions in `columns` holding vectors.
    vectors: Vec<usize>,
}

/// One row reduced to what the comparison keeps.
struct RowDigest {
    key_bytes: Vec<u8>,
    key_display: String,
    columns: Vec<[u8; 32]>,
    vectors: u64,
    undecodable: Vec<(usize, usize)>,
    /// `(position, bytes)` of every text value that is not UTF-8.
    not_utf8: Vec<(usize, usize)>,
}

/// Counts the rows, and decodes the vectors, of a table only `handle`'s side
/// holds, into a tally whose other side is zero.
async fn count_one_side(
    table: &str,
    rowid: bool,
    handle: &Handle,
    report: &mut DatabaseReport,
) -> Result<(), CompareError> {
    let columns = handle.columns(table).await?;
    let (plan, _) = table_plan(&report.file, table, rowid, &columns, &columns);
    let (mut rows, mut vectors) = (0, 0);
    read_table(handle, table, &plan, |row| {
        rows += 1;
        vectors += row.vectors;
    })
    .await?;
    let (old_rows, new_rows, old_vectors, new_vectors) = match handle.side {
        Side::Old => (rows, 0, vectors, 0),
        Side::New => (0, rows, 0, vectors),
    };
    report.tables.push(TableTally {
        table: table.to_owned(),
        columns: plan.columns,
        old_rows,
        new_rows,
        old_vectors,
        new_vectors,
    });
    Ok(())
}

/// How `table` is read and matched, from each side's declared columns, and
/// every difference in those declarations.
fn table_plan(
    file: &str,
    table: &str,
    rowid: bool,
    old_columns: &[ColumnInfo],
    new_columns: &[ColumnInfo],
) -> (TablePlan, Vec<Difference>) {
    let mut differences = Vec::new();

    for (side, ours, theirs) in [
        (Side::Old, old_columns, new_columns),
        (Side::New, new_columns, old_columns),
    ] {
        for column in ours {
            if !theirs.iter().any(|other| other.name == column.name) {
                differences.push(Difference::ColumnOnlyIn {
                    file: file.to_owned(),
                    table: table.to_owned(),
                    column: column.name.clone(),
                    side,
                });
            }
        }
    }
    let mut columns: Vec<String> = Vec::new();
    let mut vectors = Vec::new();
    let mut shared: Vec<(&ColumnInfo, &ColumnInfo)> = old_columns
        .iter()
        .filter_map(|o| {
            new_columns
                .iter()
                .find(|n| n.name == o.name)
                .map(|n| (o, n))
        })
        .collect();
    shared.sort_by(|a, b| a.0.name.cmp(&b.0.name));
    for (position, (o, n)) in shared.iter().enumerate() {
        if o.declared != n.declared {
            differences.push(Difference::ColumnTypeChanged {
                file: file.to_owned(),
                table: table.to_owned(),
                column: o.name.clone(),
                old_type: o.declared.clone(),
                new_type: n.declared.clone(),
            });
        }
        let is_vector = |declared: &str| declared.to_ascii_uppercase().starts_with("F32_BLOB");
        if is_vector(&o.declared) || is_vector(&n.declared) {
            vectors.push(position);
        }
        columns.push(o.name.clone());
    }

    let mut pk: Vec<(i64, &str)> = old_columns
        .iter()
        .filter(|c| c.pk > 0)
        .map(|c| (c.pk, c.name.as_str()))
        .collect();
    pk.sort_unstable();
    let key: Vec<usize> = pk
        .iter()
        .map(|(_, name)| columns.iter().position(|c| c == name))
        .collect::<Option<Vec<_>>>()
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| (0..columns.len()).collect());
    // Compared as a value, never as part of the key: an external-content FTS
    // index addresses its rows by rowid, so a rebuild that renumbers them
    // breaks search while every declared column still matches.
    if rowid {
        columns.push(ROWID_COLUMN.to_owned());
    }
    let plan = TablePlan {
        columns,
        key,
        vectors,
    };
    (plan, differences)
}

async fn compare_table(
    file: &str,
    table: &str,
    rowid: bool,
    old: &Handle,
    new: &Handle,
    report: &mut DatabaseReport,
) -> Result<(), CompareError> {
    let old_columns = old.columns(table).await?;
    let new_columns = new.columns(table).await?;
    let (plan, mut differences) = table_plan(file, table, rowid, &old_columns, &new_columns);

    let mut tally = TableTally {
        table: table.to_owned(),
        columns: plan.columns.clone(),
        old_rows: 0,
        new_rows: 0,
        old_vectors: 0,
        new_vectors: 0,
    };
    let mut pending: HashMap<Vec<u8>, Vec<RowDigest>> = HashMap::new();
    let mut undecodable = Vec::new();
    let mut not_utf8 = Vec::new();
    read_table(old, table, &plan, |row| {
        tally.old_rows += 1;
        tally.old_vectors += row.vectors;
        undecodable.extend(
            row.undecodable
                .iter()
                .map(|&(column, bytes)| (Side::Old, row.key_display.clone(), column, bytes)),
        );
        not_utf8.extend(
            row.not_utf8
                .iter()
                .map(|&(column, bytes)| (Side::Old, row.key_display.clone(), column, bytes)),
        );
        pending.entry(row.key_bytes.clone()).or_default().push(row);
    })
    .await?;

    let mut only_new = Vec::new();
    let mut changed = Vec::new();
    read_table(new, table, &plan, |row| {
        tally.new_rows += 1;
        tally.new_vectors += row.vectors;
        undecodable.extend(
            row.undecodable
                .iter()
                .map(|&(column, bytes)| (Side::New, row.key_display.clone(), column, bytes)),
        );
        not_utf8.extend(
            row.not_utf8
                .iter()
                .map(|&(column, bytes)| (Side::New, row.key_display.clone(), column, bytes)),
        );
        match pending.get_mut(&row.key_bytes).and_then(Vec::pop) {
            None => only_new.push(row.key_display),
            Some(before) => {
                let differing: Vec<String> = before
                    .columns
                    .iter()
                    .zip(&row.columns)
                    .zip(&plan.columns)
                    .filter(|((a, b), _)| a != b)
                    .map(|(_, name)| name.clone())
                    .collect();
                if !differing.is_empty() {
                    changed.push((row.key_display, differing));
                }
            }
        }
    })
    .await?;

    if tally.old_rows != tally.new_rows {
        differences.push(Difference::RowCount {
            file: file.to_owned(),
            table: table.to_owned(),
            old: tally.old_rows,
            new: tally.new_rows,
        });
    }
    let mut only_old: Vec<String> = pending
        .into_values()
        .flatten()
        .map(|row| row.key_display)
        .collect();
    only_old.sort();
    only_new.sort();
    changed.sort();
    undecodable.sort_by(|a, b| (a.1.as_str(), a.2).cmp(&(b.1.as_str(), b.2)));
    for (side, key, column, bytes) in undecodable {
        differences.push(Difference::VectorUndecodable {
            file: file.to_owned(),
            table: table.to_owned(),
            column: plan.columns[column].clone(),
            side,
            key,
            bytes,
        });
    }
    not_utf8.sort_by(|a, b| (a.1.as_str(), a.2).cmp(&(b.1.as_str(), b.2)));
    for (side, key, column, bytes) in not_utf8 {
        differences.push(Difference::TextNotUtf8 {
            file: file.to_owned(),
            table: table.to_owned(),
            column: plan.columns[column].clone(),
            side,
            key,
            bytes,
        });
    }
    for (side, keys) in [(Side::Old, only_old), (Side::New, only_new)] {
        for key in keys {
            differences.push(Difference::RowOnlyIn {
                file: file.to_owned(),
                table: table.to_owned(),
                side,
                key,
            });
        }
    }
    for (key, columns) in changed {
        differences.push(Difference::RowChanged {
            file: file.to_owned(),
            table: table.to_owned(),
            key,
            columns,
        });
    }

    report.tables.push(tally);
    report.differences.extend(differences);
    Ok(())
}

/// Reads every row of `table` in `plan`'s columns, handing each to `each`
/// reduced to its digests; nothing but the digests is held.
async fn read_table(
    handle: &Handle,
    table: &str,
    plan: &TablePlan,
    mut each: impl FnMut(RowDigest),
) -> Result<(), CompareError> {
    if plan.columns.is_empty() {
        return Ok(());
    }
    let expressions: Vec<String> = plan
        .columns
        .iter()
        .map(|c| {
            if c == ROWID_COLUMN {
                "_rowid_".to_owned()
            } else {
                quote_ident(c)
            }
        })
        .collect();
    // NOT INDEXED: the libsql vector index is an expression index whose own
    // b-tree is empty, and stock SQLite reads a covered query through it and
    // answers no rows at all. Only the table itself is the truth.
    handle
        .each_stored_row(
            &expressions,
            &format!("FROM {} NOT INDEXED", quote_ident(table)),
            &format!("read the rows of {table}"),
            |values| each(digest_row(plan, &values)),
        )
        .await
}

fn digest_row(plan: &TablePlan, values: &[Cell]) -> RowDigest {
    let mut columns = Vec::with_capacity(values.len());
    let mut canonical = Vec::with_capacity(values.len());
    let mut vectors = 0;
    let mut undecodable = Vec::new();
    let mut not_utf8 = Vec::new();
    for (position, value) in values.iter().enumerate() {
        if let Cell::NotUtf8Text(bytes) = value {
            not_utf8.push((position, bytes.len()));
        }
        let bytes = if plan.vectors.contains(&position) {
            match value {
                Cell::Blob(blob) => match decode_f32_blob(blob) {
                    Some(floats) => {
                        vectors += 1;
                        canonical_vector(&floats)
                    }
                    None => {
                        undecodable.push((position, blob.len()));
                        canonical_value(value)
                    }
                },
                other => canonical_value(other),
            }
        } else {
            canonical_value(value)
        };
        columns.push(Sha256::digest(&bytes).into());
        canonical.push(bytes);
    }
    let mut key_bytes = Vec::new();
    for &position in &plan.key {
        key_bytes.extend_from_slice(&(canonical[position].len() as u64).to_le_bytes());
        key_bytes.extend_from_slice(&canonical[position]);
    }
    let key_display = plan
        .key
        .iter()
        .map(|&position| format!("{}={}", plan.columns[position], render(&values[position])))
        .collect::<Vec<_>>()
        .join(", ");
    RowDigest {
        key_bytes,
        key_display,
        columns,
        vectors,
        undecodable,
        not_utf8,
    }
}

/// The FLOAT32 vector encoding libsql stores in an `F32_BLOB` column: the
/// floats' little-endian bytes back to back, with no header and no trailer
/// (measured in `tests/legacy_fixtures.rs`). Anything else is not a vector.
#[must_use]
pub fn decode_f32_blob(blob: &[u8]) -> Option<Vec<f32>> {
    let (floats, rest) = blob.as_chunks::<4>();
    if floats.is_empty() || !rest.is_empty() {
        return None;
    }
    Some(
        floats
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes))
            .collect(),
    )
}

/// Type-tagged so an integer and the text spelling it never collide. Text is
/// its stored bytes whether or not they are UTF-8, so the same bytes on both
/// sides match and any changed byte does not.
fn canonical_value(value: &Cell) -> Vec<u8> {
    let mut out = Vec::new();
    match value {
        Cell::Null => out.push(0),
        Cell::Integer(n) => {
            out.push(1);
            out.extend_from_slice(&n.to_le_bytes());
        }
        Cell::Real(r) => {
            out.push(2);
            out.extend_from_slice(&r.to_bits().to_le_bytes());
        }
        Cell::Text(text) => {
            out.push(3);
            out.extend_from_slice(text.as_bytes());
        }
        Cell::NotUtf8Text(bytes) => {
            out.push(3);
            out.extend_from_slice(bytes);
        }
        Cell::Blob(blob) => {
            out.push(4);
            out.extend_from_slice(blob);
        }
    }
    out
}

fn canonical_vector(floats: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(1 + floats.len() * 4);
    out.push(5);
    for float in floats {
        out.extend_from_slice(&float.to_bits().to_le_bytes());
    }
    out
}

/// A key value as a reader can find it again; long text and every blob are
/// named by length and digest, which identifies them exactly.
fn render(value: &Cell) -> String {
    const LONG: usize = 120;
    match value {
        Cell::Null => "NULL".to_owned(),
        Cell::Integer(n) => n.to_string(),
        Cell::Real(r) => format!("{r:?}"),
        Cell::Text(text) if text.len() <= LONG => format!("{text:?}"),
        Cell::Text(text) => format!(
            "text({} bytes, sha256 {})",
            text.len(),
            hex(&Sha256::digest(text.as_bytes()))
        ),
        Cell::NotUtf8Text(bytes) => format!(
            "text({} bytes, not UTF-8, sha256 {})",
            bytes.len(),
            hex(&Sha256::digest(bytes))
        ),
        Cell::Blob(blob) => format!(
            "blob({} bytes, sha256 {})",
            blob.len(),
            hex(&Sha256::digest(blob))
        ),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

async fn compare_fts(
    file: &str,
    table: &str,
    old: &Handle,
    new: &Handle,
    report: &mut DatabaseReport,
) -> Result<(), CompareError> {
    let mut tokens = BTreeSet::new();
    for handle in [old, new] {
        let columns: Vec<String> = handle
            .columns(table)
            .await?
            .iter()
            .map(|column| quote_ident(&column.name))
            .collect();
        if columns.is_empty() {
            continue;
        }
        // Text that is not UTF-8 is named where its row is compared; here it
        // only has to yield the tokens it holds.
        handle
            .each_stored_row(
                &columns,
                &format!("FROM {}", quote_ident(table)),
                &format!("read the indexed text of {table}"),
                |row| {
                    for cell in row {
                        match cell {
                            Cell::Text(text) => tokens.extend(tokenize(&text)),
                            Cell::NotUtf8Text(bytes) => {
                                tokens.extend(tokenize(&String::from_utf8_lossy(&bytes)));
                            }
                            _ => {}
                        }
                    }
                },
            )
            .await?;
    }
    let sql = format!(
        "SELECT rowid, bm25({t}) FROM {t} WHERE {t} MATCH ?1 ORDER BY rank, rowid",
        t = quote_ident(table)
    );
    for token in &tokens {
        let query = format!("\"{}\"", token.replace('"', "\"\""));
        let old_hits = fts_hits(old, &sql, &query).await?;
        let new_hits = fts_hits(new, &sql, &query).await?;
        let same = old_hits.len() == new_hits.len()
            && old_hits
                .iter()
                .zip(&new_hits)
                .all(|(a, b)| a.rowid == b.rowid && a.bm25.to_bits() == b.bm25.to_bits());
        if !same {
            report.differences.push(Difference::FtsAnswerChanged {
                file: file.to_owned(),
                table: table.to_owned(),
                query,
                old: old_hits,
                new: new_hits,
            });
        }
    }
    report.fts.push(FtsTally {
        table: table.to_owned(),
        queries: tokens.len() as u64,
    });
    Ok(())
}

async fn fts_hits(handle: &Handle, sql: &str, query: &str) -> Result<Vec<FtsHit>, CompareError> {
    let rows = handle
        .rows(
            sql,
            vec![query.to_owned()],
            &format!("query FTS for {query}"),
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| FtsHit {
            rowid: match row[0] {
                Cell::Integer(rowid) => rowid,
                _ => i64::MIN,
            },
            bm25: match row[1] {
                Cell::Real(score) => score,
                _ => f64::NAN,
            },
        })
        .collect())
}

/// Runs of letters and digits, lowercased: the terms a unicode61 index holds
/// for ordinary text, each one a query both sides must answer alike.
fn tokenize(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|token| !token.is_empty())
        .map(str::to_lowercase)
}

/// Whether `path` is a journal, WAL or shared-memory file of one of
/// [`DATABASE_FILES`], sitting beside it.
fn is_companion(path: &str) -> bool {
    DATABASE_FILES.iter().any(|db| {
        ["-wal", "-shm", "-journal"]
            .iter()
            .any(|suffix| path == format!("{db}{suffix}"))
    })
}

/// Every path under `root` except the databases themselves, relative and
/// `/`-separated, with what it is. Symlinks are recorded, never followed.
fn list_tree(side: Side, root: &Path) -> Result<BTreeMap<String, FileFacts>, CompareError> {
    let io = |path: &Path| {
        let path = path.to_path_buf();
        move |source| CompareError::Io { side, path, source }
    };
    let mut out = BTreeMap::new();
    if !root.is_dir() {
        return Ok(out);
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).map_err(io(&dir))? {
            let entry = entry.map_err(io(&dir))?;
            let path = entry.path();
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if DATABASE_FILES.contains(&relative.as_str()) {
                continue;
            }
            let meta = std::fs::symlink_metadata(&path).map_err(io(&path))?;
            let facts = if meta.file_type().is_symlink() {
                FileFacts::Symlink {
                    target: std::fs::read_link(&path).map_err(io(&path))?,
                }
            } else if meta.is_dir() {
                stack.push(path.clone());
                FileFacts::Dir
            } else if meta.is_file() {
                let mut hasher = Sha256::new();
                let mut reader = std::fs::File::open(&path).map_err(io(&path))?;
                let mut buffer = vec![0_u8; 64 * 1024];
                let mut bytes: u64 = 0;
                loop {
                    let read = std::io::Read::read(&mut reader, &mut buffer).map_err(io(&path))?;
                    if read == 0 {
                        break;
                    }
                    hasher.update(&buffer[..read]);
                    bytes += read as u64;
                }
                FileFacts::File {
                    bytes,
                    sha256: hex(&hasher.finalize()),
                }
            } else {
                FileFacts::Other
            };
            out.insert(relative, facts);
        }
    }
    Ok(out)
}

fn compare_other_files(
    old: &Path,
    new: &Path,
) -> Result<(Vec<OtherFile>, Vec<Difference>), CompareError> {
    let mut old_tree = list_tree(Side::Old, old)?;
    let mut new_tree = list_tree(Side::New, new)?;
    let paths: BTreeSet<String> = old_tree.keys().chain(new_tree.keys()).cloned().collect();
    let mut files = Vec::new();
    let mut differences = Vec::new();
    for path in paths {
        let (old_facts, new_facts) = (old_tree.remove(&path), new_tree.remove(&path));
        let companion = is_companion(&path);
        if !companion {
            match (&old_facts, &new_facts) {
                (Some(_), None) => differences.push(Difference::FileOnlyIn {
                    path: path.clone(),
                    side: Side::Old,
                }),
                (None, Some(_)) => differences.push(Difference::FileOnlyIn {
                    path: path.clone(),
                    side: Side::New,
                }),
                (Some(a), Some(b)) if a != b => differences.push(Difference::FileChanged {
                    path: path.clone(),
                    old: a.clone(),
                    new: b.clone(),
                }),
                _ => {}
            }
        }
        files.push(OtherFile {
            path,
            old: old_facts,
            new: new_facts,
            companion,
        });
    }
    Ok((files, differences))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vector_blob_decodes_only_as_whole_little_endian_floats() {
        let floats = [1.0_f32, -2.5, 0.0, f32::MIN_POSITIVE];
        let blob: Vec<u8> = floats.iter().flat_map(|f| f.to_le_bytes()).collect();
        assert_eq!(decode_f32_blob(&blob), Some(floats.to_vec()));
        assert_eq!(decode_f32_blob(&blob[..blob.len() - 1]), None);
        assert_eq!(decode_f32_blob(&[]), None);
    }

    #[test]
    fn canonical_values_never_collide_across_types() {
        let spellings = [
            Cell::Null,
            Cell::Integer(49),
            Cell::Real(49.0),
            Cell::Text("1".into()),
            Cell::Blob(b"1".to_vec()),
        ];
        let encoded: BTreeSet<Vec<u8>> = spellings.iter().map(canonical_value).collect();
        assert_eq!(encoded.len(), spellings.len());
    }

    #[test]
    fn tokens_are_lowercased_alphanumeric_runs() {
        let tokens: Vec<String> = tokenize("fn Restock_Item(sku: &str) -> u32").collect();
        assert_eq!(tokens, ["fn", "restock", "item", "sku", "str", "u32"]);
    }

    #[test]
    fn only_a_databases_own_journal_files_are_companions() {
        for companion in ["hylla.db-wal", "settings.db-shm", "audit.db-journal"] {
            assert!(is_companion(companion), "{companion}");
        }
        for other in [
            "hylla.db.bak",
            "other.db-wal",
            "logs/hylla.db-wal",
            "work.db-",
        ] {
            assert!(!is_companion(other), "{other}");
        }
    }
}
