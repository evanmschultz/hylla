//! `settings.db` — Hylla's second database (distinct from the corpus
//! `hylla.db`): user settings, harness profiles, per node-TYPE × ACTION prompt
//! templates, and workflow-definition envelopes (SPEC §14.1 / §14.3).
//!
//! Deliberately a *direct* [`libsql`] client, NOT the corpus `Storage` trait:
//! settings.db is single-implementation, has no versioned-graph / time-travel
//! semantics, and shares none of the ChangeSet write model — reusing the port
//! would be ceremony YAGNI forbids (HYLLA.md §3). The path is resolved by
//! `hylla-config` (sole path authority); this crate is handed a concrete file
//! path and owns only schema + typed CRUD over it.
//!
//! Layout:
//! - [`SettingsDb::open`] opens/creates the file and migrates to
//!   [`SCHEMA_VERSION`].
//! - [`Listing`] + cursor-drained list reads honor SPEC §1.1.22 (no silent
//!   caps): default reads drain fully, an explicit `limit` reports truncation.
//! - Repos are inherent `impl SettingsDb` blocks per table (`settings`,
//!   `harness`, `prompt`, `workflow` modules).
//! - Secrets never land here: harness profiles carry an env-var *NAME*
//!   ([`HarnessProfile::api_key_env_var`]), never a secret value (HYLLA.md §12).

mod error;
mod harness;
mod migrate;
mod prompt;
mod settings;
mod util;
mod workflow;

pub use error::SettingsError;
pub use harness::{ApiAuthMode, HarnessProfile, OutputMode};
pub use migrate::SCHEMA_VERSION;
pub use prompt::PromptTemplate;
pub use settings::SettingEntry;
pub use util::Listing;
pub use workflow::WorkflowDef;

use camino::Utf8Path;
use libsql::{Builder, Connection};

/// Handle to an open `settings.db`. Wraps one [`libsql::Connection`] (a cheap
/// `Arc`-backed `Clone`), so the value is freely shareable.
#[derive(Clone)]
pub struct SettingsDb {
    conn: Connection,
}

impl SettingsDb {
    /// Opens (creating if absent) the `settings.db` at `path` and migrates it
    /// up to [`SCHEMA_VERSION`]. Idempotent across re-opens: an already-current
    /// file is left untouched; a file newer than this build fails loudly
    /// ([`SettingsError::UnsupportedSchemaVersion`]).
    ///
    /// # Errors
    /// Driver failures opening the file, or any migration failure (including
    /// an unsupported on-disk schema version).
    pub async fn open(path: impl AsRef<Utf8Path>) -> Result<Self, SettingsError> {
        let db = Builder::new_local(path.as_ref().as_std_path())
            .build()
            .await?;
        let conn = db.connect()?;
        migrate::migrate(&conn).await?;
        Ok(Self { conn })
    }

    /// Opens a purely in-memory `settings.db` (test substrate; nothing survives
    /// drop). Runs the same migrations as [`SettingsDb::open`].
    ///
    /// # Errors
    /// Driver or migration failures.
    pub async fn open_in_memory() -> Result<Self, SettingsError> {
        let db = Builder::new_local(":memory:").build().await?;
        let conn = db.connect()?;
        migrate::migrate(&conn).await?;
        Ok(Self { conn })
    }

    /// Borrows the underlying connection (crate-internal repo modules only).
    pub(crate) fn conn(&self) -> &Connection {
        &self.conn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Acceptance (a): a fresh open migrates to exactly the four v1 tables at
    /// `user_version = 1`, and re-opening the same file is idempotent.
    #[tokio::test]
    async fn fresh_open_creates_four_tables_at_version_one() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

        let db = SettingsDb::open(&path).await.expect("first open");

        let v = pragma_user_version(&db).await;
        assert_eq!(v, SCHEMA_VERSION);
        assert_eq!(v, 1);

        for table in [
            "settings",
            "harness_profiles",
            "prompt_templates",
            "workflow_defs",
        ] {
            let mut rows = db
                .conn()
                .query(
                    "SELECT name FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                )
                .await
                .expect("query sqlite_master");
            let row = rows
                .next()
                .await
                .expect("fetch")
                .unwrap_or_else(|| panic!("table {table} not created"));
            let name: String = row.get(0).expect("name");
            assert_eq!(name, table);
        }

        // Re-open the same file: migration is a no-op, still at v1.
        let db2 = SettingsDb::open(&path).await.expect("reopen");
        assert_eq!(pragma_user_version(&db2).await, 1);
    }

    /// A file stamped with a future `user_version` is refused, not read through
    /// stale column assumptions.
    #[tokio::test]
    async fn future_schema_version_is_rejected() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .execute_batch("PRAGMA user_version = 999")
            .await
            .expect("bump version");
        let err = crate::migrate::migrate(db.conn())
            .await
            .expect_err("must reject future version");
        assert!(matches!(
            err,
            SettingsError::UnsupportedSchemaVersion {
                found: 999,
                supported: 1
            }
        ));
    }

    /// Reads `PRAGMA user_version` as an `i64` (test helper).
    async fn pragma_user_version(db: &SettingsDb) -> i64 {
        let mut rows = db
            .conn()
            .query("PRAGMA user_version", ())
            .await
            .expect("pragma");
        rows.next()
            .await
            .expect("row")
            .expect("some")
            .get(0)
            .expect("i64")
    }
}
