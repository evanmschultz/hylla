//! Settings changes an agent asks for, held until the person says yes.
//!
//! An agent never writes `settings.db` itself (DL-483 item 3, DL-631 item 2).
//! Its write runs, with every check that write makes, against a private copy
//! of the file ([`SettingsDb::scratch_copy`]); what the write did to the copy
//! is read back row by row ([`ScratchCopy::changes`]) as a
//! [`SettingsChangeSet`]. That set is what the person is shown and what an
//! approval applies, so what they read is exactly what lands.
//!
//! An approval applies every row in ONE transaction together with the row
//! recording the decision ([`SettingsDb::settings_request_decide`]). Each row
//! a change replaces or removes must still read as it did when the request was
//! made; one that does not refuses the whole request, so a yes is never
//! applied to something the person did not see.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::board_channel_shape::{TIMED_ASK_ENDED, asks_an_ended_time};
use crate::db::{Connection, Query, TransactionBehavior, Value};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::{SealDriverError, SettingsDb, SettingsError, util};

/// One stored value, as `settings.db` holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum SqlValue {
    /// SQL `NULL`.
    Null,
    /// A 64-bit integer.
    Integer(i64),
    /// A floating-point number.
    Real(f64),
    /// Text.
    Text(String),
    /// Bytes.
    Blob(Vec<u8>),
}

impl SqlValue {
    fn from_sql(value: Value) -> Self {
        match value {
            Value::Null => Self::Null,
            Value::Integer(i) => Self::Integer(i),
            Value::Real(r) => Self::Real(r),
            Value::Text(t) => Self::Text(t),
            Value::Blob(b) => Self::Blob(b),
        }
    }

    fn to_sql(&self) -> Value {
        match self {
            Self::Null => Value::Null,
            Self::Integer(i) => Value::Integer(*i),
            Self::Real(r) => Value::Real(*r),
            Self::Text(t) => Value::Text(t.clone()),
            Self::Blob(b) => Value::Blob(b.clone()),
        }
    }

    /// The value as a person reads it.
    fn shown(&self) -> String {
        match self {
            Self::Null => "(none)".to_owned(),
            Self::Integer(i) => i.to_string(),
            Self::Real(r) => r.to_string(),
            Self::Text(t) => t.clone(),
            Self::Blob(b) => format!("{} bytes", b.len()),
        }
    }
}

/// One row, column name to value.
pub type SqlRow = BTreeMap<String, SqlValue>;

/// One row a request adds, replaces or removes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RowChange {
    /// The table.
    pub table: String,
    /// The row's primary key, column to value; empty for a table that
    /// declares none, whose rows are told apart by their whole content.
    pub key: SqlRow,
    /// The row as it was when the request was made; `None` for a new row.
    pub before: Option<SqlRow>,
    /// The row the request writes; `None` for a removed row.
    pub after: Option<SqlRow>,
}

/// One line a person reads: one setting, one part of it, from and to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShownChange {
    /// Which setting, e.g. `settings · phone_link` or `agent routes · summarize`.
    pub setting: String,
    /// Which part of it, e.g. `enabled` or `argv`.
    pub field: String,
    /// What it is now; `None` where the setting does not exist yet.
    pub from: Option<String>,
    /// What it becomes; `None` where the setting is removed.
    pub to: Option<String>,
}

/// Every row one request changes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettingsChangeSet {
    /// The rows, in table then key order.
    pub rows: Vec<RowChange>,
}

/// Columns that record when or which row, never what the setting is. They are
/// applied with the row and left out of what a person reads.
const BOOKKEEPING: [&str; 5] = [
    "uuid",
    "updated_at",
    "created_at",
    "seeded_at",
    "decided_at",
];

impl SettingsChangeSet {
    /// Whether the request changes nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Every change as a person reads it: one line per setting part that
    /// differs, JSON values split to the field that changed.
    #[must_use]
    pub fn shown(&self) -> Vec<ShownChange> {
        let mut lines = Vec::new();
        for row in &self.rows {
            let setting = setting_name(row);
            let before = lines.len();
            let columns: BTreeSet<&String> = row
                .before
                .iter()
                .chain(row.after.iter())
                .flat_map(BTreeMap::keys)
                .collect();
            for column in columns {
                if BOOKKEEPING.contains(&column.as_str()) {
                    continue;
                }
                // The key already names the setting; a line for it would say
                // nothing the setting's name does not.
                if row.key.contains_key(column) {
                    continue;
                }
                let from = row.before.as_ref().and_then(|r| r.get(column));
                let to = row.after.as_ref().and_then(|r| r.get(column));
                if from == to {
                    continue;
                }
                shown_values(&mut lines, &setting, column, from, to);
            }
            // A row that is all key, such as a set's membership, is added or
            // removed whole: it is still a change the person must see.
            let whole = row.before.is_none() != row.after.is_none();
            if whole && lines.len() == before {
                lines.push(ShownChange {
                    setting: setting.clone(),
                    field: "entry".to_owned(),
                    from: row.before.as_ref().map(|_| "present".to_owned()),
                    to: row.after.as_ref().map(|_| "present".to_owned()),
                });
            }
        }
        lines
    }
}

/// The setting a row is, in words: its table, then its key.
fn setting_name(row: &RowChange) -> String {
    let table = row.table.replace('_', " ");
    if row.key.is_empty() {
        return table;
    }
    let key = row
        .key
        .values()
        .map(SqlValue::shown)
        .collect::<Vec<_>>()
        .join(" · ");
    format!("{table} · {key}")
}

/// Lines for one column: a JSON object or array is split to each field that
/// differs, so a one-field change in a large declaration reads as one line.
fn shown_values(
    lines: &mut Vec<ShownChange>,
    setting: &str,
    column: &str,
    from: Option<&SqlValue>,
    to: Option<&SqlValue>,
) {
    let json = |v: Option<&SqlValue>| match v {
        Some(SqlValue::Text(t)) => serde_json::from_str::<serde_json::Value>(t)
            .ok()
            .filter(|j| j.is_object() || j.is_array()),
        _ => None,
    };
    match (json(from), json(to)) {
        (Some(a), Some(b)) => json_leaves(lines, setting, column, Some(&a), Some(&b)),
        (Some(a), None) if to.is_none() => json_leaves(lines, setting, column, Some(&a), None),
        (None, Some(b)) if from.is_none() => json_leaves(lines, setting, column, None, Some(&b)),
        _ => lines.push(ShownChange {
            setting: setting.to_owned(),
            field: column.to_owned(),
            from: from.map(SqlValue::shown),
            to: to.map(SqlValue::shown),
        }),
    }
}

/// One line per JSON leaf that differs between `from` and `to`. An array is a
/// leaf of its own: its order is part of the setting.
fn json_leaves(
    lines: &mut Vec<ShownChange>,
    setting: &str,
    path: &str,
    from: Option<&serde_json::Value>,
    to: Option<&serde_json::Value>,
) {
    if from == to {
        return;
    }
    if let (Some(serde_json::Value::Object(a)), Some(serde_json::Value::Object(b))) = (from, to) {
        let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
        for key in keys {
            json_leaves(
                lines,
                setting,
                &format!("{path}.{key}"),
                a.get(key),
                b.get(key),
            );
        }
        return;
    }
    fn object(
        v: Option<&serde_json::Value>,
    ) -> Option<&serde_json::Map<String, serde_json::Value>> {
        v.and_then(serde_json::Value::as_object)
    }
    if let Some(a) = object(from).filter(|_| to.is_none()) {
        for (key, value) in a {
            json_leaves(lines, setting, &format!("{path}.{key}"), Some(value), None);
        }
        return;
    }
    if let Some(b) = object(to).filter(|_| from.is_none()) {
        for (key, value) in b {
            json_leaves(lines, setting, &format!("{path}.{key}"), None, Some(value));
        }
        return;
    }
    let text = |v: &serde_json::Value| match v {
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    lines.push(ShownChange {
        setting: setting.to_owned(),
        field: path.to_owned(),
        from: from.map(text),
        to: to.map(text),
    });
}

/// The person's decision on one settings request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsDecision {
    /// Yes: every change applies.
    Approve,
    /// No, with what the person said, if anything.
    Deny {
        /// Why, in their words; goes back to the agent that asked.
        comment: Option<String>,
    },
}

/// A decision as `settings.db` recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecidedRequest {
    /// The request: the id of the question that asks it.
    pub request: String,
    /// `true` for approved, `false` for denied.
    pub approved: bool,
    /// What the person said.
    pub comment: Option<String>,
    /// How many rows the approval wrote; 0 for a denial.
    pub changed: usize,
    /// When, RFC 3339 in UTC.
    pub decided_at: String,
    /// Whom the answer goes to, as the decision named them; `None` when it
    /// named no one, and the answer goes to the declared recipients.
    pub recipients: Option<Vec<String>>,
}

/// One table as read for a copy or a comparison.
#[derive(Clone)]
struct TableRead {
    sql: String,
    columns: Vec<String>,
    key: Vec<String>,
    rows: Vec<Vec<Value>>,
}

/// The whole file: its tables, then the indexes and triggers made after the
/// rows, then its schema version.
#[derive(Clone)]
struct FileRead {
    tables: BTreeMap<String, TableRead>,
    /// Table names in the order the file created them, so a table another
    /// references is made first.
    order: Vec<String>,
    after_rows: Vec<String>,
    user_version: i64,
}

/// `name` as an SQL identifier.
fn ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Reads every user table, its rows and its declared key, in one read
/// transaction, so the copy is one moment of the file.
fn read_file(conn: &rusqlite::Connection) -> Result<FileRead, SettingsError> {
    let tx = begin_with_lock_retry(conn, TransactionBehavior::Deferred, |_| ())?;
    let mut tables = BTreeMap::new();
    let mut order = Vec::new();
    let mut after_rows = Vec::new();
    let schema = tx
        .query(
            "SELECT type, name, sql FROM sqlite_master \
             WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' ORDER BY rowid",
            (),
        )
        .seal()?;
    for row in schema {
        let kind: String = row.get(0).seal()?;
        let name: String = row.get(1).seal()?;
        let sql: String = row.get(2).seal()?;
        if kind != "table" {
            after_rows.push(sql);
            continue;
        }
        let mut columns = Vec::new();
        let mut keyed = Vec::new();
        for info in tx
            .query(&format!("PRAGMA table_info({})", ident(&name)), ())
            .seal()?
        {
            let column: String = info.get(1).seal()?;
            let pk: i64 = info.get(5).seal()?;
            if pk > 0 {
                keyed.push((pk, column.clone()));
            }
            columns.push(column);
        }
        keyed.sort();
        let select = format!(
            "SELECT {} FROM {}",
            columns
                .iter()
                .map(|c| ident(c))
                .collect::<Vec<_>>()
                .join(", "),
            ident(&name)
        );
        let mut rows = Vec::new();
        for row in tx.query(&select, ()).seal()? {
            rows.push(
                (0..columns.len())
                    .map(|i| row.get::<Value>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .seal()?,
            );
        }
        order.push(name.clone());
        tables.insert(
            name,
            TableRead {
                sql,
                columns,
                key: keyed.into_iter().map(|(_, c)| c).collect(),
                rows,
            },
        );
    }
    let user_version: i64 = tx
        .query("PRAGMA user_version", ())
        .seal()?
        .next()
        .ok_or_else(|| SettingsError::CorruptRow("PRAGMA user_version returned no row".into()))?
        .get(0)
        .seal()?;
    commit_with_lock_retry(tx)?;
    Ok(FileRead {
        tables,
        order,
        after_rows,
        user_version,
    })
}

/// Writes `read` into the empty database `conn`: tables, rows, then indexes
/// and triggers, so no trigger fires on a copied row.
fn write_file(conn: &rusqlite::Connection, read: FileRead) -> Result<(), SettingsError> {
    // Off while copying: a table may name one the file created after it, and
    // the rows are the file's own, already consistent.
    conn.execute_batch("PRAGMA foreign_keys = OFF").seal()?;
    let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
    for name in &read.order {
        let table = &read.tables[name];
        tx.execute_batch(&table.sql).seal()?;
        if table.rows.is_empty() {
            continue;
        }
        let insert = format!(
            "INSERT INTO {} ({}) VALUES ({})",
            ident(name),
            table
                .columns
                .iter()
                .map(|c| ident(c))
                .collect::<Vec<_>>()
                .join(", "),
            (1..=table.columns.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        for row in &table.rows {
            tx.run(&insert, row.clone()).seal()?;
        }
    }
    for sql in &read.after_rows {
        tx.execute_batch(sql).seal()?;
    }
    tx.execute_batch(&format!("PRAGMA user_version = {}", read.user_version))
        .seal()?;
    commit_with_lock_retry(tx)?;
    conn.execute_batch("PRAGMA foreign_keys = ON").seal()?;
    Ok(())
}

/// `row` of `table` as column name to value.
fn as_row(table: &TableRead, row: &[Value]) -> SqlRow {
    table
        .columns
        .iter()
        .zip(row)
        .map(|(c, v)| (c.clone(), SqlValue::from_sql(v.clone())))
        .collect()
}

/// The row `change` is about as `file` holds it now: the row with its key,
/// or for a table with no declared key, a row that is what the request
/// replaces or holds what it would set.
fn row_now(file: &FileRead, change: &RowChange) -> Option<SqlRow> {
    let table = file.tables.get(&change.table)?;
    let rows = table.rows.iter().map(|r| as_row(table, r));
    if !change.key.is_empty() {
        return rows
            .into_iter()
            .find(|row| change.key.iter().all(|(c, v)| row.get(c) == Some(v)));
    }
    let mut rows: Vec<SqlRow> = rows.collect();
    if let Some(before) = &change.before
        && let Some(i) = rows.iter().position(|row| row == before)
    {
        return Some(rows.swap_remove(i));
    }
    let set = what_is_set(change.after.as_ref()?);
    rows.into_iter().find(|row| what_is_set(row) == set)
}

/// The key of `row` under `table`'s declared primary key.
fn key_of(table: &TableRead, row: &SqlRow) -> SqlRow {
    table
        .key
        .iter()
        .filter_map(|c| row.get(c).map(|v| (c.clone(), v.clone())))
        .collect()
}

/// Every row that differs between `base` and `changed`, table by table.
fn compare(base: &FileRead, changed: &FileRead) -> Result<SettingsChangeSet, SettingsError> {
    let names: BTreeSet<&String> = base.tables.keys().chain(changed.tables.keys()).collect();
    let mut rows = Vec::new();
    for name in names {
        let (Some(was), Some(now)) = (base.tables.get(name), changed.tables.get(name)) else {
            return Err(SettingsError::ChangeSetRefused(format!(
                "the write added or removed the table {name}; a setting change never does"
            )));
        };
        if was.columns != now.columns || was.key != now.key {
            return Err(SettingsError::ChangeSetRefused(format!(
                "the write changed the shape of the table {name}; a setting change never does"
            )));
        }
        let was_rows: Vec<SqlRow> = was.rows.iter().map(|r| as_row(was, r)).collect();
        let now_rows: Vec<SqlRow> = now.rows.iter().map(|r| as_row(now, r)).collect();
        if was.key.is_empty() {
            // No declared key: a row is its whole content.
            for row in was_rows.iter().filter(|r| !now_rows.contains(r)) {
                rows.push(RowChange {
                    table: name.clone(),
                    key: SqlRow::new(),
                    before: Some(row.clone()),
                    after: None,
                });
            }
            for row in now_rows.iter().filter(|r| !was_rows.contains(r)) {
                rows.push(RowChange {
                    table: name.clone(),
                    key: SqlRow::new(),
                    before: None,
                    after: Some(row.clone()),
                });
            }
            continue;
        }
        let keyed = |rows: Vec<SqlRow>, table: &TableRead| -> Vec<(Vec<String>, SqlRow)> {
            rows.into_iter()
                .map(|r| {
                    let k = key_of(table, &r)
                        .values()
                        .map(|v| serde_json::to_string(v).unwrap_or_default())
                        .collect();
                    (k, r)
                })
                .collect()
        };
        let was_by: BTreeMap<Vec<String>, SqlRow> = keyed(was_rows, was).into_iter().collect();
        let now_by: BTreeMap<Vec<String>, SqlRow> = keyed(now_rows, now).into_iter().collect();
        let keys: BTreeSet<&Vec<String>> = was_by.keys().chain(now_by.keys()).collect();
        for k in keys {
            let before = was_by.get(k);
            let after = now_by.get(k);
            if before == after {
                continue;
            }
            let any = before.or(after).map(|r| key_of(was, r)).unwrap_or_default();
            rows.push(RowChange {
                table: name.clone(),
                key: any,
                before: before.cloned(),
                after: after.cloned(),
            });
        }
    }
    Ok(SettingsChangeSet { rows })
}

/// `WHERE` matching every column of `row` exactly, `NULL` included, with its
/// values from `?{first}` on.
fn whole_row_match(row: &SqlRow, first: usize) -> (String, Vec<Value>) {
    let clause = row
        .keys()
        .enumerate()
        .map(|(i, c)| format!("{} IS ?{}", ident(c), first + i))
        .collect::<Vec<_>>()
        .join(" AND ");
    (clause, row.values().map(SqlValue::to_sql).collect())
}

/// The columns of `row` a person set, leaving out the [`BOOKKEEPING`] ones a
/// second copy of the same setting would differ in; the whole row when it is
/// nothing else.
fn what_is_set(row: &SqlRow) -> SqlRow {
    let set: SqlRow = row
        .iter()
        .filter(|(c, _)| !BOOKKEEPING.contains(&c.as_str()))
        .map(|(c, v)| (c.clone(), v.clone()))
        .collect();
    if set.is_empty() { row.clone() } else { set }
}

/// Refuses a change naming a table or column the file lacks, or a row that
/// does not name every column of its table.
fn check_shape(
    tx: &rusqlite::Connection,
    change: &RowChange,
) -> Result<Vec<String>, SettingsError> {
    let mut columns = Vec::new();
    for info in tx
        .query(&format!("PRAGMA table_info({})", ident(&change.table)), ())
        .seal()?
    {
        let column: String = info.get(1).seal()?;
        columns.push(column);
    }
    if columns.is_empty() || change.table.starts_with("sqlite_") {
        return Err(SettingsError::ChangeSetRefused(format!(
            "settings.db has no table {}",
            change.table
        )));
    }
    if change.table == "settings_decisions" {
        return Err(SettingsError::ChangeSetRefused(
            "a request cannot record a decision".to_owned(),
        ));
    }
    let want: BTreeSet<&String> = columns.iter().collect();
    for row in change.before.iter().chain(change.after.iter()) {
        let has: BTreeSet<&String> = row.keys().collect();
        if has != want {
            return Err(SettingsError::ChangeSetRefused(format!(
                "a row of {} does not name exactly its columns",
                change.table
            )));
        }
    }
    if change.before.is_none() && change.after.is_none() {
        return Err(SettingsError::ChangeSetRefused(format!(
            "a change to {} neither replaces nor adds a row",
            change.table
        )));
    }
    Ok(columns)
}

/// SQLite's primary result code for a constraint the row broke.
const SQLITE_CONSTRAINT: i32 = 19;

/// What an addition the file refused means. A constraint refusing it is a
/// row someone else added since the request was made, so the person's yes was
/// to something else; any other failure (busy, I/O, a schema the statement
/// cannot run against) keeps its own error.
fn insert_refused(error: SettingsError, setting: impl FnOnce() -> String) -> SettingsError {
    match &error {
        SettingsError::Backend(backend)
            if backend.code().map(|code| code.primary) == Some(SQLITE_CONSTRAINT) =>
        {
            SettingsError::ChangeStale { setting: setting() }
        }
        _ => error,
    }
}

/// Applies `changes` inside `tx`: every row a change replaces or removes is
/// checked first, then updates, additions and removals run in that order.
/// Returns how many rows were written.
fn apply_rows(
    tx: &rusqlite::Connection,
    changes: &SettingsChangeSet,
) -> Result<usize, SettingsError> {
    let shown = |change: &RowChange| crate::labels::setting_words(&setting_name(change)).0;
    for change in &changes.rows {
        check_shape(tx, change)?;
        match (&change.before, &change.after) {
            (Some(before), _) => {
                let (clause, values) = whole_row_match(before, 1);
                let found: i64 = tx
                    .query(
                        &format!(
                            "SELECT count(*) FROM {} WHERE {clause}",
                            ident(&change.table)
                        ),
                        values,
                    )
                    .seal()?
                    .next()
                    .ok_or_else(|| SettingsError::CorruptRow("count(*) returned no row".into()))?
                    .get(0)
                    .seal()?;
                if found != 1 {
                    return Err(SettingsError::ChangeStale {
                        setting: shown(change),
                    });
                }
            }
            (None, Some(_)) if !change.key.is_empty() => {
                let (clause, values) = whole_row_match(&change.key, 1);
                let found: i64 = tx
                    .query(
                        &format!(
                            "SELECT count(*) FROM {} WHERE {clause}",
                            ident(&change.table)
                        ),
                        values,
                    )
                    .seal()?
                    .next()
                    .ok_or_else(|| SettingsError::CorruptRow("count(*) returned no row".into()))?
                    .get(0)
                    .seal()?;
                if found != 0 {
                    return Err(SettingsError::ChangeStale {
                        setting: shown(change),
                    });
                }
            }
            // A row with no declared key is its content. One equal to it in
            // everything a person set, added since the request was asked,
            // would make the yes write a second copy of a setting they never
            // saw added.
            (None, Some(after)) => {
                let (clause, values) = whole_row_match(&what_is_set(after), 1);
                let found: i64 = tx
                    .query(
                        &format!(
                            "SELECT count(*) FROM {} WHERE {clause}",
                            ident(&change.table)
                        ),
                        values,
                    )
                    .seal()?
                    .next()
                    .ok_or_else(|| SettingsError::CorruptRow("count(*) returned no row".into()))?
                    .get(0)
                    .seal()?;
                if found != 0 {
                    return Err(SettingsError::ChangeStale {
                        setting: shown(change),
                    });
                }
            }
            (None, None) => {}
        }
    }
    let mut written = 0;
    for change in &changes.rows {
        if let (Some(before), Some(after)) = (&change.before, &change.after) {
            let set = after
                .keys()
                .enumerate()
                .map(|(i, c)| format!("{} = ?{}", ident(c), i + 1))
                .collect::<Vec<_>>()
                .join(", ");
            let (clause, mut values) = whole_row_match(before, after.len() + 1);
            let mut params: Vec<Value> = after.values().map(SqlValue::to_sql).collect();
            params.append(&mut values);
            let updated = tx
                .run(
                    &format!("UPDATE {} SET {set} WHERE {clause}", ident(&change.table)),
                    params,
                )
                .seal()?;
            if updated != 1 {
                return Err(SettingsError::ChangeStale {
                    setting: shown(change),
                });
            }
            written += 1;
        }
    }
    for change in &changes.rows {
        if let (None, Some(after)) = (&change.before, &change.after) {
            let columns = after
                .keys()
                .map(|c| ident(c))
                .collect::<Vec<_>>()
                .join(", ");
            let slots = (1..=after.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(", ");
            tx.run(
                &format!(
                    "INSERT INTO {} ({columns}) VALUES ({slots})",
                    ident(&change.table)
                ),
                after.values().map(SqlValue::to_sql).collect::<Vec<_>>(),
            )
            .seal()
            .map_err(|e| insert_refused(e, || shown(change)))?;
            written += 1;
        }
    }
    for change in &changes.rows {
        if let (Some(before), None) = (&change.before, &change.after) {
            let (clause, values) = whole_row_match(before, 1);
            // Every removed row was checked present above, so one gone now
            // was taken by a removal earlier in this same request.
            tx.run(
                &format!("DELETE FROM {} WHERE {clause}", ident(&change.table)),
                values,
            )
            .seal()?;
            written += 1;
        }
    }
    Ok(written)
}

/// A private copy of `settings.db` at one moment, and that moment's rows.
///
/// What a write did to the copy is compared with the moment it was taken,
/// never with the real file later: anything else writing the real file
/// meanwhile is no part of the request.
pub struct ScratchCopy {
    db: SettingsDb,
    base: FileRead,
}

impl ScratchCopy {
    /// The copy, to run writes against.
    #[must_use]
    pub fn db(&self) -> &SettingsDb {
        &self.db
    }

    /// Every row the writes run against the copy changed.
    ///
    /// # Errors
    /// [`SettingsError::ChangeSetRefused`] when a table was added, removed or
    /// reshaped, which no setting change does; driver failures.
    pub async fn changes(&self) -> Result<SettingsChangeSet, SettingsError> {
        let now = self.db.conn().with_conn(read_file).await?;
        compare(&self.base, &now)
    }
}

impl SettingsDb {
    /// A private in-memory copy of this file at one moment: every table, row,
    /// index and trigger, at the same schema version. A write run against the
    /// copy makes every check it makes against the real file, and touches
    /// nothing a person relies on.
    ///
    /// # Errors
    /// Driver failures reading this file or building the copy.
    pub async fn scratch_copy(&self) -> Result<ScratchCopy, SettingsError> {
        let base = self.conn().with_conn(read_file).await?;
        let copied = base.clone();
        let conn = Connection::open_in_memory().await.seal()?;
        conn.with_conn(move |c| write_file(c, copied)).await?;
        Ok(ScratchCopy {
            db: Self::over(conn),
            base,
        })
    }

    /// Records the person's `decision` on `request` and, for a yes, applies
    /// every row of `changes`, all in ONE transaction: the request is decided
    /// once, and an approval lands whole or not at all.
    ///
    /// # Errors
    /// [`SettingsError::RequestDecided`] when the request already has a
    /// decision; [`SettingsError::ChangeStale`] naming a setting that changed
    /// since the request was made; [`SettingsError::ChangeSetRefused`] for a
    /// change naming what the file lacks; driver failures. On any error
    /// nothing is written, except [`SettingsError::TimedAskEnded`]: a yes after
    /// the end of a timed shape it asks for changes no setting, and its refusal is
    /// recorded as the decision, so the session that asked is told.
    pub async fn settings_request_decide(
        &self,
        request: &str,
        decision: SettingsDecision,
        changes: &SettingsChangeSet,
    ) -> Result<DecidedRequest, SettingsError> {
        self.settings_request_decide_to(request, decision, changes, None)
            .await
    }

    /// [`settings_request_decide`](Self::settings_request_decide), recording
    /// `recipients`, whom the answer goes to, in the same transaction, so
    /// whichever process writes the answer reaches them. `None` records no
    /// one, and the answer goes to the declared recipients.
    ///
    /// # Errors
    /// As [`settings_request_decide`](Self::settings_request_decide), plus
    /// serialization of `recipients`.
    pub async fn settings_request_decide_to(
        &self,
        request: &str,
        decision: SettingsDecision,
        changes: &SettingsChangeSet,
        recipients: Option<Vec<String>>,
    ) -> Result<DecidedRequest, SettingsError> {
        let request = request.to_owned();
        let changes = changes.clone();
        let now = util::now_rfc3339()?;
        let moment = time::OffsetDateTime::now_utc();
        let recipients_json = recipients.as_ref().map(serde_json::to_string).transpose()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if let Some(earlier) = decided_on(&tx, &request)? {
                    return Err(SettingsError::RequestDecided {
                        request,
                        decision: if earlier.approved {
                            "approved".to_owned()
                        } else {
                            "denied".to_owned()
                        },
                    });
                }
                let (approved, comment) = match decision {
                    SettingsDecision::Approve => (true, None),
                    SettingsDecision::Deny { comment } => (false, comment),
                };
                let ended = approved && asks_an_ended_time(&changes, moment)?;
                let (approved, comment) = if ended {
                    (false, Some(TIMED_ASK_ENDED.to_owned()))
                } else {
                    (approved, comment)
                };
                let changed = if approved {
                    apply_rows(&tx, &changes)?
                } else {
                    0
                };
                tx.run(
                    "INSERT INTO settings_decisions \
                     (request, decision, comment, changed, decided_at, recipients) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    vec![
                        Value::Text(request.clone()),
                        Value::Text(if approved { "approved" } else { "denied" }.to_owned()),
                        comment.clone().map_or(Value::Null, Value::Text),
                        Value::Integer(i64::try_from(changed).unwrap_or(i64::MAX)),
                        Value::Text(now.clone()),
                        recipients_json.map_or(Value::Null, Value::Text),
                    ],
                )
                .seal()?;
                commit_with_lock_retry(tx)?;
                if ended {
                    return Err(SettingsError::TimedAskEnded);
                }
                Ok(DecidedRequest {
                    request,
                    approved,
                    comment,
                    changed,
                    decided_at: now,
                    recipients,
                })
            })
            .await
    }

    /// Every line `changes` shows, each `from` read from the file NOW: what
    /// the setting holds at this moment. Where someone changed it after the
    /// request was made, that differs from what the request was made against.
    ///
    /// # Errors
    /// Driver failures reading the file.
    pub async fn shown_now(
        &self,
        changes: &SettingsChangeSet,
    ) -> Result<Vec<ShownChange>, SettingsError> {
        let file = self.conn().with_conn(read_file).await?;
        let now = SettingsChangeSet {
            rows: changes
                .rows
                .iter()
                .map(|change| RowChange {
                    table: change.table.clone(),
                    key: change.key.clone(),
                    before: row_now(&file, change),
                    after: change.after.clone(),
                })
                .collect(),
        }
        .shown();
        Ok(changes
            .shown()
            .into_iter()
            .map(|line| {
                // No line now means the setting already reads what the
                // request would make it.
                let from = now
                    .iter()
                    .find(|n| n.setting == line.setting && n.field == line.field)
                    .map_or_else(|| line.to.clone(), |n| n.from.clone());
                ShownChange { from, ..line }
            })
            .collect())
    }

    /// A mark that moves whenever a decision is recorded: how many there are
    /// and the newest one's row. A board reader polls it beside `work.db`'s
    /// own mark, because a decision changes what the board shows before
    /// `work.db` holds its answer.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn settings_decisions_mark(&self) -> Result<(i64, i64), SettingsError> {
        self.conn()
            .with_conn(|conn| {
                let row = conn
                    .query(
                        "SELECT count(request), coalesce(max(rowid), 0) FROM settings_decisions",
                        (),
                    )
                    .seal()?
                    .next()
                    .ok_or_else(|| {
                        SettingsError::CorruptRow("settings_decisions counted no row".to_owned())
                    })?;
                Ok((row.get(0).seal()?, row.get(1).seal()?))
            })
            .await
    }

    /// The decision recorded on `request`, if any.
    ///
    /// # Errors
    /// A malformed row; driver failures.
    pub async fn settings_request_decision(
        &self,
        request: &str,
    ) -> Result<Option<DecidedRequest>, SettingsError> {
        let request = request.to_owned();
        self.conn()
            .with_conn(move |conn| decided_on(conn, &request))
            .await
    }
}

fn decided_on(
    conn: &rusqlite::Connection,
    request: &str,
) -> Result<Option<DecidedRequest>, SettingsError> {
    let Some(row) = conn
        .query(
            "SELECT decision, comment, changed, decided_at, recipients \
             FROM settings_decisions WHERE request = ?1",
            [request],
        )
        .seal()?
        .next()
    else {
        return Ok(None);
    };
    let decision: String = row.get(0).seal()?;
    let changed: i64 = row.get(2).seal()?;
    let recipients: Option<String> = row.get(4).seal()?;
    let recipients = recipients
        .map(|text| {
            serde_json::from_str::<Vec<String>>(&text).map_err(|e| {
                SettingsError::CorruptRow(format!("settings_decisions.recipients: {e}"))
            })
        })
        .transpose()?;
    Ok(Some(DecidedRequest {
        request: request.to_owned(),
        approved: match decision.as_str() {
            "approved" => true,
            "denied" => false,
            other => {
                return Err(SettingsError::CorruptRow(format!(
                    "settings_decisions.decision has unknown value {other:?}"
                )));
            }
        },
        comment: row.get(1).seal()?,
        changed: usize::try_from(changed)
            .map_err(|e| SettingsError::CorruptRow(format!("settings_decisions.changed: {e}")))?,
        decided_at: row.get(3).seal()?,
        recipients,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory().await.expect("open settings")
    }

    async fn change(base: &SettingsDb, key: &str, value: serde_json::Value) -> SettingsChangeSet {
        let copy = base.scratch_copy().await.expect("copy");
        copy.db()
            .setting_set(key, &value)
            .await
            .expect("write the copy");
        copy.changes().await.expect("compare")
    }

    const SHAPE_ROW: &str = "board.channel_shape.orch";
    /// A timed shape row whose end is long past, and one whose end is far off.
    fn timed_until(until: &str) -> serde_json::Value {
        serde_json::json!({"timed": {"mode": "preview", "preview_chars": 200, "until": until}})
    }
    const PAST: &str = "2000-01-01T00:00:00Z";
    const FAR: &str = "9000-01-01T00:00:00Z";

    /// A yes after the end of the time asked for writes no setting and records
    /// the refusal, so the session that asked hears it.
    #[tokio::test]
    async fn a_yes_after_the_end_changes_nothing_and_records_the_refusal() {
        let base = db().await;
        let set = change(&base, SHAPE_ROW, timed_until(PAST)).await;
        let refused = base
            .settings_request_decide("late", SettingsDecision::Approve, &set)
            .await
            .expect_err("a late yes");
        assert!(matches!(refused, SettingsError::TimedAskEnded), "{refused}");
        assert_eq!(
            refused.to_string(),
            "This asked for a time that has ended, so nothing changed. The asker can ask again."
        );
        assert!(base.setting_get(SHAPE_ROW).await.unwrap().is_none());
        let held = base
            .settings_request_decision("late")
            .await
            .unwrap()
            .expect("the refusal is recorded");
        assert!(!held.approved);
        assert_eq!(held.changed, 0);
        assert_eq!(
            held.comment.as_deref().expect("the refusal's words"),
            "This asked for a time that has ended, so nothing changed. The asker can ask again."
        );
    }

    /// The whole request is refused: another setting asked beside the ended
    /// shape does not land alone.
    #[tokio::test]
    async fn a_yes_after_the_end_applies_nothing_else_in_the_request() {
        let base = db().await;
        let copy = base.scratch_copy().await.unwrap();
        copy.db()
            .setting_set(SHAPE_ROW, &timed_until(PAST))
            .await
            .unwrap();
        copy.db()
            .setting_set("probe.beside", &serde_json::json!(1))
            .await
            .unwrap();
        let set = copy.changes().await.unwrap();
        assert!(matches!(
            base.settings_request_decide("late", SettingsDecision::Approve, &set)
                .await,
            Err(SettingsError::TimedAskEnded)
        ));
        assert!(base.setting_get("probe.beside").await.unwrap().is_none());
    }

    /// The control: inside the period the yes lands.
    #[tokio::test]
    async fn a_yes_inside_the_period_applies() {
        let base = db().await;
        let set = change(&base, SHAPE_ROW, timed_until(FAR)).await;
        let decided = base
            .settings_request_decide("q", SettingsDecision::Approve, &set)
            .await
            .expect("inside the period");
        assert!(decided.approved);
        assert_eq!(decided.comment, None);
        assert_eq!(
            base.setting_get(SHAPE_ROW).await.unwrap().unwrap().value,
            timed_until(FAR)
        );
    }

    /// The same value on any other key is no shape: the check does not reach it.
    #[tokio::test]
    async fn a_yes_on_another_setting_holding_a_past_time_applies() {
        let base = db().await;
        let set = change(&base, "probe.timed", timed_until(PAST)).await;
        let decided = base
            .settings_request_decide("q", SettingsDecision::Approve, &set)
            .await
            .expect("not a shape row");
        assert!(decided.approved);
        assert_eq!(
            base.setting_get("probe.timed")
                .await
                .unwrap()
                .unwrap()
                .value,
            timed_until(PAST)
        );
    }

    /// A no stays the person's own no, in their words, after the end too.
    #[tokio::test]
    async fn a_no_after_the_end_keeps_the_persons_words() {
        let base = db().await;
        let set = change(&base, SHAPE_ROW, timed_until(PAST)).await;
        let decided = base
            .settings_request_decide(
                "q",
                SettingsDecision::Deny {
                    comment: Some("Too short.".to_owned()),
                },
                &set,
            )
            .await
            .expect("a no is a decision");
        assert_eq!(decided.comment.as_deref(), Some("Too short."));
    }

    /// The real file moving while a request is tried is no part of the
    /// request: only what the write did to the copy is asked.
    #[tokio::test]
    async fn a_write_to_the_real_file_meanwhile_is_no_part_of_the_request() {
        let base = db().await;
        base.setting_set("probe.heartbeat", &serde_json::json!(1))
            .await
            .unwrap();
        let copy = base.scratch_copy().await.unwrap();
        base.setting_set("probe.heartbeat", &serde_json::json!(2))
            .await
            .unwrap();
        base.setting_set("probe.other", &serde_json::json!(true))
            .await
            .unwrap();
        copy.db()
            .setting_set("probe.asked", &serde_json::json!("yes"))
            .await
            .unwrap();
        let set = copy.changes().await.unwrap();
        assert_eq!(set.rows.len(), 1, "{set:?}");
        assert_eq!(set.shown()[0].setting, "settings · probe.asked");
        base.settings_request_decide("q", SettingsDecision::Approve, &set)
            .await
            .unwrap();
        assert_eq!(
            base.setting_get("probe.heartbeat")
                .await
                .unwrap()
                .unwrap()
                .value,
            2
        );
        assert_eq!(
            base.setting_get("probe.asked")
                .await
                .unwrap()
                .unwrap()
                .value,
            "yes"
        );
    }

    #[tokio::test]
    async fn a_write_to_the_copy_leaves_the_file_untouched_and_reads_back_as_rows() {
        let base = db().await;
        base.setting_set("probe.a", &serde_json::json!({"on": false, "n": 1}))
            .await
            .unwrap();
        let set = change(&base, "probe.a", serde_json::json!({"on": true, "n": 1})).await;
        assert_eq!(
            base.setting_get("probe.a").await.unwrap().unwrap().value,
            serde_json::json!({"on": false, "n": 1}),
            "the real file is untouched"
        );
        assert_eq!(set.rows.len(), 1, "{set:?}");
        assert_eq!(set.rows[0].table, "settings");
        assert_eq!(
            set.shown(),
            vec![ShownChange {
                setting: "settings · probe.a".to_owned(),
                field: "value.on".to_owned(),
                from: Some("false".to_owned()),
                to: Some("true".to_owned()),
            }],
            "one line, the one field that changed, bookkeeping left out"
        );
    }

    #[tokio::test]
    async fn approval_applies_every_row_once_and_records_the_decision() {
        let base = db().await;
        let copy = base.scratch_copy().await.unwrap();
        copy.db()
            .setting_set("probe.a", &serde_json::json!(1))
            .await
            .unwrap();
        copy.db()
            .setting_set("probe.b", &serde_json::json!(2))
            .await
            .unwrap();
        let set = copy.changes().await.unwrap();
        assert_eq!(set.rows.len(), 2);
        let decided = base
            .settings_request_decide("q1", SettingsDecision::Approve, &set)
            .await
            .unwrap();
        assert!(decided.approved);
        assert_eq!(decided.changed, 2);
        assert_eq!(base.setting_get("probe.a").await.unwrap().unwrap().value, 1);
        assert_eq!(base.setting_get("probe.b").await.unwrap().unwrap().value, 2);
        let again = base
            .settings_request_decide("q1", SettingsDecision::Approve, &set)
            .await;
        assert!(
            matches!(again, Err(SettingsError::RequestDecided { ref decision, .. }) if decision == "approved"),
            "{again:?}"
        );
        assert_eq!(
            base.settings_request_decision("q1")
                .await
                .unwrap()
                .unwrap()
                .changed,
            2
        );
    }

    #[tokio::test]
    async fn a_setting_changed_since_the_request_refuses_the_whole_request() {
        let base = db().await;
        base.setting_set("probe.a", &serde_json::json!("old"))
            .await
            .unwrap();
        let copy = base.scratch_copy().await.unwrap();
        copy.db()
            .setting_set("probe.a", &serde_json::json!("asked"))
            .await
            .unwrap();
        copy.db()
            .setting_set("probe.b", &serde_json::json!("new"))
            .await
            .unwrap();
        let set = copy.changes().await.unwrap();
        // The person changes it in the app before answering.
        base.setting_set("probe.a", &serde_json::json!("theirs"))
            .await
            .unwrap();
        let refused = base
            .settings_request_decide("q1", SettingsDecision::Approve, &set)
            .await;
        assert!(
            matches!(refused, Err(SettingsError::ChangeStale { ref setting }) if setting == "Probe a"),
            "{refused:?}"
        );
        assert_eq!(
            base.setting_get("probe.a").await.unwrap().unwrap().value,
            "theirs"
        );
        assert!(
            base.setting_get("probe.b").await.unwrap().is_none(),
            "all or nothing"
        );
        assert!(
            base.settings_request_decision("q1")
                .await
                .unwrap()
                .is_none()
        );
    }

    /// A request read later says what each setting holds now: what it was
    /// asked against while untouched, someone's later value once changed, the
    /// asked-for value once it already holds it, and nothing once removed.
    #[tokio::test]
    async fn a_request_read_later_shows_what_each_setting_holds_now() {
        let base = db().await;
        base.setting_set("probe.a", &serde_json::json!({"n": 1, "on": false}))
            .await
            .unwrap();
        base.setting_set("probe.b", &serde_json::json!("old"))
            .await
            .unwrap();
        let copy = base.scratch_copy().await.unwrap();
        for (key, value) in [
            ("probe.a", serde_json::json!({"n": 2, "on": false})),
            ("probe.b", serde_json::json!("asked")),
            ("probe.c", serde_json::json!(7)),
        ] {
            copy.db().setting_set(key, &value).await.unwrap();
        }
        let set = copy.changes().await.unwrap();
        let from = |lines: &[ShownChange], setting: &str| {
            lines
                .iter()
                .find(|l| l.setting == setting)
                .unwrap_or_else(|| panic!("{setting} in {lines:?}"))
                .from
                .clone()
        };
        let untouched = base.shown_now(&set).await.unwrap();
        assert_eq!(untouched, set.shown(), "nothing changed since");

        base.setting_set("probe.a", &serde_json::json!({"n": 30, "on": false}))
            .await
            .unwrap();
        base.setting_set("probe.b", &serde_json::json!("asked"))
            .await
            .unwrap();
        base.setting_set("probe.c", &serde_json::json!(9))
            .await
            .unwrap();
        let now = base.shown_now(&set).await.unwrap();
        assert_eq!(now.len(), set.shown().len());
        assert_eq!(from(&now, "settings · probe.a").as_deref(), Some("30"));
        let asked_b = set
            .shown()
            .into_iter()
            .find(|l| l.setting == "settings · probe.b")
            .and_then(|l| l.to);
        assert_eq!(from(&now, "settings · probe.b"), asked_b);
        assert_eq!(from(&now, "settings · probe.c").as_deref(), Some("9"));
        assert_eq!(from(&set.shown(), "settings · probe.c"), None);
    }

    #[tokio::test]
    async fn a_new_setting_added_meanwhile_is_stale_and_a_removal_applies() {
        let base = db().await;
        base.setting_set("probe.gone", &serde_json::json!(1))
            .await
            .unwrap();
        let copy = base.scratch_copy().await.unwrap();
        copy.db()
            .setting_set("probe.new", &serde_json::json!("asked"))
            .await
            .unwrap();
        let set = copy.changes().await.unwrap();
        base.setting_set("probe.new", &serde_json::json!("theirs"))
            .await
            .unwrap();
        assert!(matches!(
            base.settings_request_decide("q1", SettingsDecision::Approve, &set)
                .await,
            Err(SettingsError::ChangeStale { .. })
        ));
        let copy = base.scratch_copy().await.unwrap();
        assert!(copy.db().setting_delete("probe.gone").await.unwrap());
        let set = copy.changes().await.unwrap();
        assert_eq!(
            set.shown()
                .first()
                .map(|l| (l.from.is_some(), l.to.is_none())),
            Some((true, true))
        );
        base.settings_request_decide("q2", SettingsDecision::Approve, &set)
            .await
            .unwrap();
        assert!(base.setting_get("probe.gone").await.unwrap().is_none());
    }

    /// A row with no declared key: an equal setting added since the request
    /// (differing only in when or which row it is), or one a unique column
    /// refuses beside it, refuses the whole yes; with neither, it applies.
    #[tokio::test]
    async fn a_keyless_row_added_meanwhile_refuses_an_equal_or_conflicting_addition() {
        let base = db().await;
        base.conn()
            .execute_batch(
                "CREATE TABLE probe_keyless (name TEXT NOT NULL, value TEXT, uuid TEXT); \
                 CREATE TABLE probe_unique (name TEXT NOT NULL UNIQUE, value TEXT, uuid TEXT);",
            )
            .await
            .unwrap();
        let asked = |table: &'static str, name: &'static str, value: &'static str| {
            let base = base.clone();
            async move {
                let copy = base.scratch_copy().await.unwrap();
                copy.db()
                    .conn()
                    .execute(
                        &format!(
                            "INSERT INTO {table} (name, value, uuid) VALUES (?1, ?2, 'asked')"
                        ),
                        (name, value),
                    )
                    .await
                    .unwrap();
                let set = copy.changes().await.unwrap();
                assert_eq!(set.rows.len(), 1, "{set:?}");
                assert!(set.rows[0].key.is_empty() && set.rows[0].before.is_none());
                set
            }
        };
        let rows = |table: &'static str| {
            let base = base.clone();
            async move {
                base.conn()
                    .query(&format!("SELECT count(*) FROM {table}"), ())
                    .await
                    .unwrap()
                    .next()
                    .unwrap()
                    .get::<i64>(0)
                    .unwrap()
            }
        };

        // Equal in what is set, only its uuid differs: a second copy refused.
        let equal = asked("probe_keyless", "a", "1").await;
        base.conn()
            .execute(
                "INSERT INTO probe_keyless (name, value, uuid) VALUES ('a', '1', 'theirs')",
                (),
            )
            .await
            .unwrap();
        let refused = base
            .settings_request_decide("q-equal", SettingsDecision::Approve, &equal)
            .await;
        assert!(
            matches!(refused, Err(SettingsError::ChangeStale { ref setting }) if setting == "Probe keyless"),
            "{refused:?}"
        );
        assert_eq!(rows("probe_keyless").await, 1, "nothing applied");
        assert!(
            base.settings_request_decision("q-equal")
                .await
                .unwrap()
                .is_none()
        );

        // Conflicting: another row took the unique name meanwhile.
        let conflict = asked("probe_unique", "b", "asked").await;
        base.conn()
            .execute(
                "INSERT INTO probe_unique (name, value, uuid) VALUES ('b', 'theirs', 'u')",
                (),
            )
            .await
            .unwrap();
        let refused = base
            .settings_request_decide("q-conflict", SettingsDecision::Approve, &conflict)
            .await;
        assert!(
            matches!(refused, Err(SettingsError::ChangeStale { .. })),
            "{refused:?}"
        );
        assert_eq!(rows("probe_unique").await, 1, "nothing applied");

        // Neither: the addition applies.
        let fresh = asked("probe_keyless", "c", "3").await;
        let decided = base
            .settings_request_decide("q-fresh", SettingsDecision::Approve, &fresh)
            .await
            .unwrap();
        assert_eq!(decided.changed, 1);
        assert_eq!(rows("probe_keyless").await, 2);
    }

    /// Only a broken constraint means someone added a row meanwhile; busy,
    /// I/O, schema and every other failure keeps its own code.
    #[test]
    fn only_a_constraint_refusing_an_addition_reads_as_stale() {
        let failed = |extended: i32| {
            SettingsError::Backend(crate::BackendError::new(crate::db::Error::Driver(
                rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(extended), None),
            )))
        };
        // UNIQUE, PRIMARY KEY, FOREIGN KEY, NOT NULL: each a row in the way.
        for extended in [2067, 1555, 787, 1299, 19] {
            let read = insert_refused(failed(extended), || "Probe a".to_owned());
            assert!(
                matches!(read, SettingsError::ChangeStale { ref setting } if setting == "Probe a"),
                "{extended}: {read:?}"
            );
        }
        // BUSY, BUSY_RECOVERY, LOCKED, IOERR, IOERR_READ, SCHEMA, ERROR, FULL.
        for extended in [5, 261, 6, 10, 266, 17, 1, 13] {
            let read = insert_refused(failed(extended), || unreachable!("not stale"));
            assert!(
                matches!(
                    read,
                    SettingsError::Backend(ref backend)
                        if backend.code().map(|c| c.extended) == Some(extended)
                ),
                "{extended}: {read:?}"
            );
        }
    }

    /// A real failure that is no constraint, met by the approval's own
    /// addition: its error comes back as it is, not as stale, and nothing of
    /// the request is applied or recorded.
    #[tokio::test]
    async fn an_addition_failing_for_another_reason_keeps_its_own_error() {
        let base = db().await;
        base.conn()
            .execute_batch("CREATE TABLE probe_failing (name TEXT PRIMARY KEY, value TEXT);")
            .await
            .unwrap();
        let copy = base.scratch_copy().await.unwrap();
        copy.db()
            .conn()
            .execute(
                "INSERT INTO probe_failing (name, value) VALUES ('a', '1')",
                (),
            )
            .await
            .unwrap();
        let set = copy.changes().await.unwrap();
        // The real file now runs a statement no schema can satisfy on every
        // addition.
        base.conn()
            .execute_batch(
                "CREATE TRIGGER probe_failing_add BEFORE INSERT ON probe_failing \
                 BEGIN SELECT * FROM probe_no_such_table; END;",
            )
            .await
            .unwrap();
        let refused = base
            .settings_request_decide("q-failing", SettingsDecision::Approve, &set)
            .await;
        assert!(
            matches!(
                refused,
                Err(SettingsError::Backend(ref backend))
                    if backend.code().map(|c| c.primary) == Some(1)
            ),
            "{refused:?}"
        );
        assert!(
            base.settings_request_decision("q-failing")
                .await
                .unwrap()
                .is_none(),
            "no decision recorded"
        );
        let rows: i64 = base
            .conn()
            .query("SELECT count(*) FROM probe_failing", ())
            .await
            .unwrap()
            .next()
            .unwrap()
            .get(0)
            .unwrap();
        assert_eq!(rows, 0, "nothing applied");
    }

    #[tokio::test]
    async fn a_denial_applies_nothing_and_keeps_the_comment() {
        let base = db().await;
        let set = change(&base, "probe.a", serde_json::json!(1)).await;
        let decided = base
            .settings_request_decide(
                "q1",
                SettingsDecision::Deny {
                    comment: Some("keep it off".to_owned()),
                },
                &set,
            )
            .await
            .unwrap();
        assert!(!decided.approved);
        assert_eq!(decided.changed, 0);
        assert!(base.setting_get("probe.a").await.unwrap().is_none());
        assert_eq!(
            base.settings_request_decision("q1")
                .await
                .unwrap()
                .unwrap()
                .comment
                .as_deref(),
            Some("keep it off")
        );
        assert!(matches!(
            base.settings_request_decide("q1", SettingsDecision::Approve, &set)
                .await,
            Err(SettingsError::RequestDecided { .. })
        ));
    }

    /// Whom the answer goes to is recorded with the decision, in its one
    /// write, and read back by every later reader; a decision that named no
    /// one reads back as none, and a refused decision records no one.
    #[tokio::test]
    async fn the_recipients_are_recorded_with_the_decision_and_read_back() {
        let base = db().await;
        let set = change(&base, "probe.r", serde_json::json!(1)).await;
        let picked = vec!["planner".to_owned(), "orchestrator".to_owned()];
        let decided = base
            .settings_request_decide_to(
                "q-picked",
                SettingsDecision::Approve,
                &set,
                Some(picked.clone()),
            )
            .await
            .unwrap();
        assert_eq!(decided.recipients.as_ref(), Some(&picked));
        assert_eq!(
            base.settings_request_decision("q-picked")
                .await
                .unwrap()
                .unwrap()
                .recipients,
            Some(picked.clone()),
            "read back in the order picked"
        );
        base.settings_request_decide(
            "q-none",
            SettingsDecision::Deny { comment: None },
            &SettingsChangeSet::default(),
        )
        .await
        .unwrap();
        assert_eq!(
            base.settings_request_decision("q-none")
                .await
                .unwrap()
                .unwrap()
                .recipients,
            None
        );
        let lost = base
            .settings_request_decide_to(
                "q-picked",
                SettingsDecision::Deny { comment: None },
                &set,
                Some(vec!["someone-else".to_owned()]),
            )
            .await;
        assert!(matches!(lost, Err(SettingsError::RequestDecided { .. })));
        assert_eq!(
            base.settings_request_decision("q-picked")
                .await
                .unwrap()
                .unwrap()
                .recipients,
            Some(picked),
            "the losing call's pick is not kept"
        );
        // Anything but a JSON array is refused by the table itself.
        assert!(
            base.conn()
                .execute(
                    "UPDATE settings_decisions SET recipients = '\"planner\"' WHERE request = 'q-none'",
                    (),
                )
                .await
                .is_err()
        );
    }

    /// A board reader polls this mark: it moves with each decision recorded,
    /// and not with a refused one or any other write.
    #[tokio::test]
    async fn the_decisions_mark_moves_with_each_decision_and_only_then() {
        let base = db().await;
        let empty = base.settings_decisions_mark().await.unwrap();
        assert_eq!(empty, (0, 0));
        let set = change(&base, "probe.m", serde_json::json!(1)).await;
        base.settings_request_decide("q1", SettingsDecision::Approve, &set)
            .await
            .unwrap();
        let one = base.settings_decisions_mark().await.unwrap();
        assert_eq!(one.0, 1);
        assert_ne!(one, empty);
        base.setting_set("probe.other", &serde_json::json!(2))
            .await
            .unwrap();
        assert!(
            base.settings_request_decide("q1", SettingsDecision::Approve, &set)
                .await
                .is_err()
        );
        assert_eq!(base.settings_decisions_mark().await.unwrap(), one);
        base.settings_request_decide(
            "q2",
            SettingsDecision::Deny { comment: None },
            &SettingsChangeSet::default(),
        )
        .await
        .unwrap();
        let two = base.settings_decisions_mark().await.unwrap();
        assert_eq!(two.0, 2);
        assert!(two.1 > one.1);
    }

    #[tokio::test]
    async fn a_change_naming_what_the_file_lacks_is_refused() {
        let base = db().await;
        let mut set = change(&base, "probe.a", serde_json::json!(1)).await;
        set.rows[0].table = "no_such_table".to_owned();
        assert!(matches!(
            base.settings_request_decide("q1", SettingsDecision::Approve, &set)
                .await,
            Err(SettingsError::ChangeSetRefused(_))
        ));
        let mut set = change(&base, "probe.a", serde_json::json!(1)).await;
        set.rows[0].table = "settings_decisions".to_owned();
        assert!(matches!(
            base.settings_request_decide("q1", SettingsDecision::Approve, &set)
                .await,
            Err(SettingsError::ChangeSetRefused(_))
        ));
        let mut set = change(&base, "probe.a", serde_json::json!(1)).await;
        if let Some(after) = set.rows[0].after.as_mut() {
            after.insert("extra".to_owned(), SqlValue::Integer(1));
        }
        assert!(matches!(
            base.settings_request_decide("q1", SettingsDecision::Approve, &set)
                .await,
            Err(SettingsError::ChangeSetRefused(_))
        ));
        assert!(base.setting_get("probe.a").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_copy_keeps_the_schema_version_and_every_row() {
        let base = db().await;
        base.setting_set("probe.a", &serde_json::json!(1))
            .await
            .unwrap();
        let copy = base.scratch_copy().await.unwrap();
        assert!(copy.changes().await.unwrap().is_empty());
        let copy = copy.db();
        let version = |db: &SettingsDb| {
            let conn = db.conn().clone();
            async move {
                conn.query("PRAGMA user_version", ())
                    .await
                    .unwrap()
                    .next()
                    .unwrap()
                    .get::<i64>(0)
                    .unwrap()
            }
        };
        assert_eq!(version(copy).await, crate::SCHEMA_VERSION);
        assert_eq!(version(&base).await, version(copy).await);
    }

    /// A row that is only its key, such as which types a prompt set serves,
    /// added or removed, is shown: otherwise a request would read as no change
    /// and never be asked.
    #[test]
    fn a_row_that_is_all_key_shows_as_added_or_removed() {
        let key = SqlRow::from([
            (
                "prompt_group".to_owned(),
                SqlValue::Text("math-books".to_owned()),
            ),
            (
                "artifact_type".to_owned(),
                SqlValue::Text("code".to_owned()),
            ),
        ]);
        let mut row = key.clone();
        row.insert("uuid".to_owned(), SqlValue::Text("u".to_owned()));
        let added = SettingsChangeSet {
            rows: vec![RowChange {
                table: "prompt_group_types".to_owned(),
                key: key.clone(),
                before: None,
                after: Some(row.clone()),
            }],
        };
        assert_eq!(
            added.shown(),
            vec![ShownChange {
                setting: "prompt group types · code · math-books".to_owned(),
                field: "entry".to_owned(),
                from: None,
                to: Some("present".to_owned()),
            }]
        );
        let removed = SettingsChangeSet {
            rows: vec![RowChange {
                table: "prompt_group_types".to_owned(),
                key,
                before: Some(row),
                after: None,
            }],
        };
        assert_eq!(removed.shown()[0].from.as_deref(), Some("present"));
        assert_eq!(removed.shown()[0].to, None);
    }

    #[test]
    fn a_change_set_round_trips_through_json() {
        let set = SettingsChangeSet {
            rows: vec![RowChange {
                table: "t".to_owned(),
                key: SqlRow::from([("k".to_owned(), SqlValue::Text("a".to_owned()))]),
                before: None,
                after: Some(SqlRow::from([
                    ("k".to_owned(), SqlValue::Text("a".to_owned())),
                    ("b".to_owned(), SqlValue::Blob(vec![1, 2])),
                    ("r".to_owned(), SqlValue::Real(0.5)),
                    ("n".to_owned(), SqlValue::Null),
                ])),
            }],
        };
        let json = serde_json::to_string(&set).unwrap();
        assert_eq!(
            serde_json::from_str::<SettingsChangeSet>(&json).unwrap(),
            set
        );
    }
}
