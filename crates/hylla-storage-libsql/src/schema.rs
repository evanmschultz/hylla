//! Schema DDL for the embedded libsql adapter.
//!
//! Three tables carry the write side this unit lands: `artifacts`
//! (bookkeeping, keyed by the identity-triple foundation key), `nodes`, and
//! `edges`. Both graph tables are keyed by `(scope_kind, artifact_id,
//! branch, <identity columns>, version_start)` — the composite primary key
//! that lets [`crate::apply`]'s window-closing upsert coexist with a real
//! history row: closing a window only ever touches `version_end` on the
//! prior row, it never deletes it, so a second `apply()` for the same
//! identity leaves BOTH rows physically present (SPEC "real time-travel"
//! ruling, `docs/RUST_REWRITE_LESSONS.md` §6.4).
//!
//! `file_path` is denormalized onto `nodes` (pulled out of the node's
//! optional [`hylla_model::Locator`] when present) purely so
//! `ChangeSet::evict_file_paths` can select "every currently-open node under
//! this path" without joining back through the JSON locator column.

use crate::{LibsqlError, LibsqlStorage};

/// The full schema DDL, run as one `execute_batch` call so table + index
/// creation is atomic with respect to any concurrent reader (SQLite/libsql
/// runs `execute_batch` as an implicit transaction).
const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS artifacts (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    display_name TEXT NOT NULL,
    latest_version INTEGER NOT NULL,
    PRIMARY KEY (artifact_id, branch)
);

CREATE TABLE IF NOT EXISTS nodes (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    file_path TEXT,
    locator_json TEXT,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    enrichment_json TEXT,
    content TEXT,
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
);

CREATE INDEX IF NOT EXISTS idx_nodes_identity
    ON nodes (scope_kind, artifact_id, branch, node_id);

CREATE INDEX IF NOT EXISTS idx_nodes_open_by_file
    ON nodes (scope_kind, artifact_id, branch, file_path)
    WHERE version_end IS NULL;

CREATE TABLE IF NOT EXISTS edges (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    edge_family TEXT NOT NULL,
    relation_kind TEXT NOT NULL DEFAULT '',
    algo_provenance TEXT NOT NULL,
    confidence REAL NOT NULL,
    confidence_tier TEXT NOT NULL,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, version_start)
);

CREATE INDEX IF NOT EXISTS idx_edges_identity
    ON edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind);
"#;

impl LibsqlStorage {
    /// Idempotently creates every table/index/trigger this adapter needs —
    /// core (`artifacts`/`nodes`/`edges`), FTS5 keyword search (`nodes_fts` +
    /// its sync triggers, `crate::search`), and the vector index
    /// (`crate::vector`). Safe to call on an already-initialized database
    /// (every statement across all three is `IF NOT EXISTS`), and this is
    /// the ONE method any caller of this adapter should ever call: it is
    /// what [`hylla_storage::Storage::ensure_schema`]'s trait impl delegates
    /// to.
    ///
    /// Deliberately NOT split into "core schema only" here — an earlier
    /// version of this method created only the three base tables, leaving
    /// `nodes_fts`/the vector index uncreated for any caller that reached
    /// this inherent method directly (rather than through
    /// `<LibsqlStorage as Storage>::ensure_schema`, which additionally ran
    /// [`LibsqlStorage::ensure_search_schema`]/[`LibsqlStorage::ensure_vector_schema`]).
    /// Because Rust resolves `some_libsql_storage.ensure_schema()` to this
    /// inherent method in preference to the trait method of the same name
    /// (inherent methods always win method-resolution over trait methods,
    /// regardless of which traits are in scope), every such call site
    /// silently got a database with no `nodes_fts` table — `hylla_search`
    /// then failed with `no such table: nodes_fts` the first time anything
    /// tried to search a CLI-created database. Rather than trust every
    /// present and future call site to remember "always go through the
    /// trait", this method now performs the full DDL itself, making the two
    /// entry points equivalent and the historical footgun structurally
    /// impossible.
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] if any underlying `execute_batch`
    /// call fails (malformed SQL, IO failure).
    pub async fn ensure_schema(&self) -> Result<(), LibsqlError> {
        self.conn.execute_batch(SCHEMA_SQL).await?;
        self.ensure_search_schema().await?;
        self.ensure_vector_schema().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ensure_schema_is_idempotent() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("first ensure_schema");
        // Calling it again must not error (every statement is IF NOT EXISTS).
        storage.ensure_schema().await.expect("second ensure_schema");
    }

    #[tokio::test]
    async fn schema_creates_all_three_tables() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");

        for table in ["artifacts", "nodes", "edges"] {
            let mut rows = storage
                .conn
                .query(
                    "SELECT name FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                )
                .await
                .expect("query sqlite_master");
            let row = rows
                .next()
                .await
                .expect("row fetch")
                .unwrap_or_else(|| panic!("table {table} was not created"));
            let name: String = row.get(0).expect("name column");
            assert_eq!(name, table);
        }
    }

    /// The load-bearing regression proof for the inherent-vs-trait footgun
    /// this module's doc comment describes: calling the CONCRETE
    /// [`LibsqlStorage`]'s inherent `ensure_schema` via plain dot-syntax
    /// (`storage.ensure_schema()`, exactly how a call site with only
    /// `LibsqlStorage` — not `dyn Storage`/`impl Storage` — in scope resolves
    /// the call) must ALSO create `nodes_fts`. If a future change reverted
    /// this inherent method back to core-tables-only DDL (the historical bug
    /// this whole module exists to fix), this test — unlike a test that goes
    /// through `<LibsqlStorage as Storage>::ensure_schema`'s UFCS, which
    /// redundantly reruns the search/vector DDL regardless of what the
    /// inherent method does — would fail, because it exercises exactly the
    /// dot-syntax call path the bug lived in.
    #[tokio::test]
    async fn inherent_dot_syntax_ensure_schema_also_creates_the_fts_table() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        // Deliberately dot-syntax, not `Storage::ensure_schema(&storage)` —
        // this is the call shape the historical bug hid behind.
        storage.ensure_schema().await.expect("ensure_schema");

        let mut rows = storage
            .conn
            .query(
                "SELECT name FROM sqlite_master WHERE type='table' AND name='nodes_fts'",
                (),
            )
            .await
            .expect("query sqlite_master");
        let row = rows
            .next()
            .await
            .expect("row fetch")
            .expect("nodes_fts table was not created by the inherent ensure_schema");
        let name: String = row.get(0).expect("name column");
        assert_eq!(name, "nodes_fts");
    }
}
