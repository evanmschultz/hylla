//! One builder for the rows a test writes straight into `nodes`, `edges` and
//! `node_embeddings`.
//!
//! A test that needs a plain row no production route would write (a window in
//! the past, a row with no parent) writes it here, not with its own `INSERT`.
//! The names of the window's columns are written in this module once, and
//! [`open_sql`] and [`closed_sql`] give a test's own statement its open and
//! closed tests. [`end_from_stored`] reads an end column a test selects. A window bound is always an integer and the start is always
//! written: a test that needs a bound of another type, or none, writes its own
//! statement.
//!
//! Each builder runs exactly one plain `INSERT` with bound parameters on the
//! connection it is given. It opens no transaction and replaces no row, so a
//! key conflict or a refused CHECK comes back as the error SQLite gave. The
//! table's own triggers fire as they do for any insert.
//!
//! A column the caller did not set is absent from the statement, so the
//! table's own default applies. The end of an open window is absent too: the
//! table's default is the open end, whichever way the file stores it.

use rusqlite::types::Value;
use rusqlite::{Connection, params_from_iter};

/// The validity window of a row as stored: its start, and its end, which is
/// `None` while the window is open. What a reader makes of the two is the
/// storage crate's rule, not this type's.
///
/// The bounds are raw integers on purpose: a test must be able to write an
/// integer no snapshot type would accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// The snapshot the row became current at.
    pub start: i64,
    /// The snapshot the row stopped being current at; `None` while it is open.
    pub end: Option<i64>,
}

impl Window {
    /// A window that starts at `start` and has no end.
    #[must_use]
    pub const fn open(start: i64) -> Self {
        Self { start, end: None }
    }

    /// A window that starts at `start` and ends at `end`. The two are stored
    /// as given, in any order.
    #[must_use]
    pub const fn closed(start: i64, end: i64) -> Self {
        Self {
            start,
            end: Some(end),
        }
    }

    /// The window's columns and the value each takes, in the order every
    /// statement of this module lists them. An open window has no end column:
    /// the table's default gives the open end.
    fn columns(self) -> Vec<(&'static str, Value)> {
        let mut columns = vec![(START_COLUMN, Value::Integer(self.start))];
        if let Some(end) = self.end {
            columns.push((END_COLUMN, Value::Integer(end)));
        }
        columns
    }
}

/// The column a window starts at.
const START_COLUMN: &str = "snapshot_start";

/// The column a window ends at.
const END_COLUMN: &str = "snapshot_end";

/// "This row is open", as SQL text for a test's own statement. `qualifier`
/// is `""` or a table alias and a dot.
///
/// True at both stamps: an end of NULL and an end of
/// `hylla_model::axes::OPEN`. The text is parenthesised, so it may sit
/// inside a larger predicate. The storage adapter reads open rows the same
/// way; a test there holds the two to the same meaning.
#[must_use]
pub fn open_sql(qualifier: &str) -> String {
    let open = hylla_model::axes::OPEN;
    format!("({qualifier}{END_COLUMN} IS NULL OR {qualifier}{END_COLUMN} = {open})")
}

/// "This row is closed", as SQL text for a test's own statement. Takes a
/// qualifier as [`open_sql`] does.
///
/// A closed row has an end below `hylla_model::axes::OPEN`. A NULL end is
/// not "less than" a number in SQL, so a NULL row is not closed.
#[must_use]
pub fn closed_sql(qualifier: &str) -> String {
    let open = hylla_model::axes::OPEN;
    format!("{qualifier}{END_COLUMN} < {open}")
}

/// A stored window end as the end of its window: NULL and the open end
/// (`hylla_model::axes::OPEN`, the largest number) both mean the window is
/// open, so both read as `None`.
///
/// For a test that reads the end column itself. The storage adapter decodes
/// the same way in its window module; a test there holds the two equal.
#[must_use]
pub fn end_from_stored(end: Option<i64>) -> Option<i64> {
    end.filter(|&value| value != hylla_model::axes::OPEN)
}

/// The window's columns as the text of a column list: the start, then the end.
///
/// For a seed that writes many rows in one statement of its own. It puts this
/// text in its column list and gives each row a start and an end in that
/// order, so it never names the window's columns itself. The seed still gives
/// one value per column: a change in how many columns the window has changes
/// each such seed.
#[must_use]
pub fn window_column_list() -> String {
    format!("{START_COLUMN}, {END_COLUMN}")
}

/// The scope columns every row carries: `scope_kind`, `artifact_id`, `branch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScopeKey<'a> {
    /// The `scope_kind` column.
    pub scope_kind: &'a str,
    /// The `artifact_id` column.
    pub artifact_id: &'a str,
    /// The `branch` column.
    pub branch: &'a str,
}

impl<'a> ScopeKey<'a> {
    /// The scope of one artifact branch, as the adapter stores it.
    #[must_use]
    pub const fn artifact(artifact_id: &'a str, branch: &'a str) -> Self {
        Self::raw("artifact", artifact_id, branch)
    }

    /// The corpus scope, as the adapter stores it: no artifact and no branch.
    #[must_use]
    pub const fn corpus() -> Self {
        Self::raw("corpus", "", "")
    }

    /// Any three values, for a row whose scope the adapter would not write.
    #[must_use]
    pub const fn raw(scope_kind: &'a str, artifact_id: &'a str, branch: &'a str) -> Self {
        Self {
            scope_kind,
            artifact_id,
            branch,
        }
    }
}

/// The stored form of an embedding: each component's little-endian `f32`
/// bytes, in order, with no header.
///
/// The same encoding as `embedding_bytes` in `hylla-storage-sqlite`'s
/// `vector.rs`, which writes every production vector and binds every query.
#[must_use]
pub fn embedding_le_bytes(vector: &[f32]) -> Vec<u8> {
    vector
        .iter()
        .flat_map(|component| component.to_le_bytes())
        .collect()
}

fn text(value: &str) -> Value {
    Value::Text(value.to_owned())
}

/// The columns a caller set, in the order they were first set, each with the
/// value to bind.
#[derive(Debug, Clone)]
struct Columns(Vec<(&'static str, Value)>);

impl Columns {
    /// The scope columns, which start every row.
    fn scoped(scope: ScopeKey<'_>) -> Self {
        Self(vec![
            ("scope_kind", text(scope.scope_kind)),
            ("artifact_id", text(scope.artifact_id)),
            ("branch", text(scope.branch)),
        ])
    }

    /// Sets `name` to `value`: a second call for one column replaces the
    /// first, so no column is listed twice.
    fn set(&mut self, name: &'static str, value: Value) {
        if let Some(slot) = self.0.iter_mut().find(|slot| slot.0 == name) {
            slot.1 = value;
        } else {
            self.0.push((name, value));
        }
    }

    /// Runs the one `INSERT` of these columns and the window's into `table`.
    fn insert(&self, conn: &Connection, table: &str, window: Window) -> rusqlite::Result<usize> {
        let window = window.columns();
        let own = &self.0;
        let names: Vec<&str> = own.iter().chain(&window).map(|column| column.0).collect();
        let names = names.join(", ");
        let placeholders = vec!["?"; own.len() + window.len()].join(", ");
        let sql = format!("INSERT INTO {table} ({names}) VALUES ({placeholders})");
        let values = own.iter().chain(&window).map(|column| &column.1);
        conn.execute(&sql, params_from_iter(values))
    }
}

/// One `nodes` row.
///
/// `kind` and `name` have no default in the table, so the builder gives them
/// one: `code.Function` and `n`. Every other column is written only when its
/// setter was called.
#[derive(Debug, Clone)]
pub struct NodeRow {
    columns: Columns,
    window: Window,
}

impl NodeRow {
    /// A row of `node_id` in `scope`, current over `window`.
    #[must_use]
    pub fn new(scope: ScopeKey<'_>, node_id: &str, window: Window) -> Self {
        let mut columns = Columns::scoped(scope);
        columns.set("node_id", text(node_id));
        columns.set("kind", text("code.Function"));
        columns.set("name", text("n"));
        Self { columns, window }
    }

    /// Sets `kind`.
    #[must_use]
    pub fn kind(mut self, kind: &str) -> Self {
        self.columns.set("kind", text(kind));
        self
    }

    /// Sets `name`.
    #[must_use]
    pub fn name(mut self, name: &str) -> Self {
        self.columns.set("name", text(name));
        self
    }

    /// Sets `content`.
    #[must_use]
    pub fn content(mut self, content: &str) -> Self {
        self.columns.set("content", text(content));
        self
    }

    /// Sets `embedding_rejected`, stored as 0 or 1.
    #[must_use]
    pub fn embedding_rejected(mut self, rejected: bool) -> Self {
        let stored = Value::Integer(i64::from(rejected));
        self.columns.set("embedding_rejected", stored);
        self
    }

    /// Sets `enrichment_json` to the given text, valid JSON or not.
    #[must_use]
    pub fn enrichment_json(mut self, json: &str) -> Self {
        self.columns.set("enrichment_json", text(json));
        self
    }

    /// Sets `file_path`.
    #[must_use]
    pub fn file_path(mut self, file_path: &str) -> Self {
        self.columns.set("file_path", text(file_path));
        self
    }

    /// Sets `locator_json` to the given text, valid JSON or not.
    #[must_use]
    pub fn locator_json(mut self, json: &str) -> Self {
        self.columns.set("locator_json", text(json));
        self
    }

    /// Sets `veracity`.
    #[must_use]
    pub fn veracity(mut self, veracity: f64) -> Self {
        self.columns.set("veracity", Value::Real(veracity));
        self
    }

    /// Writes the row with one plain `INSERT` and returns the rows changed.
    ///
    /// # Errors
    /// Whatever SQLite refuses: a key that exists, a failed CHECK, a missing
    /// table.
    pub fn insert(&self, conn: &Connection) -> rusqlite::Result<usize> {
        self.columns.insert(conn, "nodes", self.window)
    }
}

/// One `edges` row.
///
/// `algo_provenance`, `confidence` and `confidence_tier` have no default in
/// the table, so the builder gives them one: `fixture`, `1.0` and `EXTRACTED`.
/// Every other column is written only when its setter was called.
#[derive(Debug, Clone)]
pub struct EdgeRow {
    columns: Columns,
    window: Window,
}

impl EdgeRow {
    /// A row from `from_id` to `to_id` in `scope`, current over `window`.
    ///
    /// `relation_kind` is stored as given; the adapter stores the empty string
    /// for a family that carries no relation.
    #[must_use]
    pub fn new(
        scope: ScopeKey<'_>,
        from_id: &str,
        to_id: &str,
        edge_family: &str,
        relation_kind: &str,
        window: Window,
    ) -> Self {
        let mut columns = Columns::scoped(scope);
        columns.set("from_id", text(from_id));
        columns.set("to_id", text(to_id));
        columns.set("edge_family", text(edge_family));
        columns.set("relation_kind", text(relation_kind));
        columns.set("algo_provenance", text("fixture"));
        columns.set("confidence", Value::Real(1.0));
        columns.set("confidence_tier", text("EXTRACTED"));
        Self { columns, window }
    }

    /// Sets `algo_provenance`.
    #[must_use]
    pub fn algo_provenance(mut self, algo_provenance: &str) -> Self {
        self.columns.set("algo_provenance", text(algo_provenance));
        self
    }

    /// Sets `confidence`.
    #[must_use]
    pub fn confidence(mut self, confidence: f64) -> Self {
        self.columns.set("confidence", Value::Real(confidence));
        self
    }

    /// Sets `confidence_tier` to the given text, a known tier or not.
    #[must_use]
    pub fn confidence_tier(mut self, tier: &str) -> Self {
        self.columns.set("confidence_tier", text(tier));
        self
    }

    /// Sets `veracity`.
    #[must_use]
    pub fn veracity(mut self, veracity: f64) -> Self {
        self.columns.set("veracity", Value::Real(veracity));
        self
    }

    /// Sets the three span columns together: the table refuses a row that has
    /// some of them and not the others.
    #[must_use]
    pub fn span(mut self, ordinal: i64, start: i64, end: i64) -> Self {
        self.columns.set("span_ordinal", Value::Integer(ordinal));
        self.columns.set("span_start", Value::Integer(start));
        self.columns.set("span_end", Value::Integer(end));
        self
    }

    /// Writes the row with one plain `INSERT` and returns the rows changed.
    ///
    /// # Errors
    /// Whatever SQLite refuses: a key that exists, a failed CHECK, a missing
    /// table.
    pub fn insert(&self, conn: &Connection) -> rusqlite::Result<usize> {
        self.columns.insert(conn, "edges", self.window)
    }
}

/// One `node_embeddings` row. Every column of the table but its generated
/// `uuid` is a constructor argument, so there is nothing optional to set.
#[derive(Debug, Clone)]
pub struct EmbeddingRow {
    columns: Columns,
    window: Window,
}

impl EmbeddingRow {
    /// A vector of `node_id` under `facet` in `scope`, current over `window`.
    ///
    /// `embedding` is the stored bytes, written as given: the table refuses a
    /// width other than four bytes per configured dimension.
    /// [`embedding_le_bytes`] makes them from components.
    #[must_use]
    pub fn new(
        scope: ScopeKey<'_>,
        node_id: &str,
        facet: &str,
        embedding: impl Into<Vec<u8>>,
        window: Window,
    ) -> Self {
        let mut columns = Columns::scoped(scope);
        columns.set("node_id", text(node_id));
        columns.set("facet", text(facet));
        columns.set("embedding", Value::Blob(embedding.into()));
        Self { columns, window }
    }

    /// Writes the row with one plain `INSERT` and returns the rows changed.
    ///
    /// # Errors
    /// Whatever SQLite refuses: a key that exists, a failed CHECK, a missing
    /// table.
    pub fn insert(&self, conn: &Connection) -> rusqlite::Result<usize> {
        self.columns.insert(conn, "node_embeddings", self.window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_open_and_closed_tests_keep_their_text() {
        assert_eq!(hylla_model::axes::OPEN, 9_223_372_036_854_775_807);
        assert_eq!(
            open_sql(""),
            "(snapshot_end IS NULL OR snapshot_end = 9223372036854775807)"
        );
        assert_eq!(
            open_sql("n."),
            "(n.snapshot_end IS NULL OR n.snapshot_end = 9223372036854775807)"
        );
        assert_eq!(closed_sql(""), "snapshot_end < 9223372036854775807");
        assert_eq!(closed_sql("e."), "e.snapshot_end < 9223372036854775807");
        assert_eq!(window_column_list(), "snapshot_start, snapshot_end");
    }

    /// A `nodes` table with only the columns the builder writes by default,
    /// its end column declared as `end_column`.
    fn nodes_table(end_column: &str) -> Connection {
        let conn = Connection::open_in_memory().expect("open");
        let sql = format!(
            "CREATE TABLE nodes (scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, \
             branch TEXT NOT NULL, node_id TEXT NOT NULL, kind TEXT NOT NULL, \
             name TEXT NOT NULL, snapshot_start INTEGER NOT NULL, {end_column})"
        );
        conn.execute_batch(&sql).expect("create nodes");
        conn
    }

    #[test]
    fn an_open_window_leaves_its_end_to_the_table_default() {
        let open_end = hylla_model::axes::OPEN;
        let null_end = "snapshot_end INTEGER";
        let largest_end = "snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807";
        let cases = [
            ("open, the end may be NULL", null_end, Window::open(1), None),
            (
                "open, the end defaults to the open end",
                largest_end,
                Window::open(1),
                Some(open_end),
            ),
            (
                "closed, the end may be NULL",
                null_end,
                Window::closed(1, 5),
                Some(5),
            ),
            (
                "closed, the end defaults to the open end",
                largest_end,
                Window::closed(1, 5),
                Some(5),
            ),
        ];
        for (name, end_column, window, stored) in cases {
            let conn = nodes_table(end_column);
            NodeRow::new(ScopeKey::corpus(), "a", window)
                .insert(&conn)
                .unwrap_or_else(|err| panic!("{name}: insert: {err}"));
            let end: Option<i64> = conn
                .query_row("SELECT snapshot_end FROM nodes", [], |row| row.get(0))
                .expect("read the end");
            assert_eq!(end, stored, "{name}");
        }
    }

    #[test]
    fn a_stored_end_of_null_or_the_open_end_reads_as_open() {
        let open_end = hylla_model::axes::OPEN;
        let cases = [
            ("null", None, None),
            ("the open end", Some(open_end), None),
            (
                "one below the open end",
                Some(open_end - 1),
                Some(open_end - 1),
            ),
            ("zero", Some(0), Some(0)),
        ];
        for (name, stored, read) in cases {
            assert_eq!(end_from_stored(stored), read, "{name}");
        }
    }
}
