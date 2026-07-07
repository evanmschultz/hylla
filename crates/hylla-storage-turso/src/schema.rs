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

use crate::{TursoError, TursoStorage};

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
    kind TEXT NOT NULL,
    algo_provenance TEXT NOT NULL,
    confidence REAL NOT NULL,
    confidence_tier TEXT NOT NULL,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, kind, version_start)
);

CREATE INDEX IF NOT EXISTS idx_edges_identity
    ON edges (scope_kind, artifact_id, branch, from_id, to_id, kind);
"#;

impl TursoStorage {
    /// Idempotently creates every table/index this adapter's write side
    /// needs. Safe to call on an already-initialized database (every
    /// statement is `IF NOT EXISTS`), matching the
    /// [`hylla_storage::Storage::ensure_schema`] contract this inherent
    /// method will eventually satisfy.
    ///
    /// # Errors
    /// Returns [`TursoError::Backend`] if the underlying `execute_batch`
    /// call fails (malformed SQL, IO failure).
    pub async fn ensure_schema(&self) -> Result<(), TursoError> {
        self.conn.execute_batch(SCHEMA_SQL).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ensure_schema_is_idempotent() {
        let storage = TursoStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("first ensure_schema");
        // Calling it again must not error (every statement is IF NOT EXISTS).
        storage.ensure_schema().await.expect("second ensure_schema");
    }

    #[tokio::test]
    async fn schema_creates_all_three_tables() {
        let storage = TursoStorage::open_in_memory().await.expect("open");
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
}
