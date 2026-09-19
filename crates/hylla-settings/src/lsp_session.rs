//! The time bounds every language-server session observes, as one declared
//! `settings` row ([`LSP_SESSION_BOUNDS_KEY`]).
//!
//! Shipped as seeded, editable data (`seed/lsp_session_bounds.json`), never a
//! compiled table: a cold server on a large repo needs bounds a small one does
//! not, and only the user knows which they run. Every field is required, so a
//! row missing one is corrupt rather than silently completed from a default.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`LspSessionBounds`].
pub const LSP_SESSION_BOUNDS_KEY: &str = "lsp.session_bounds";

const SEED_LSP_SESSION_BOUNDS: &str = include_str!("../seed/lsp_session_bounds.json");

/// Every bound a language-server session observes, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspSessionBounds {
    /// The `initialize` handshake; a server silent past it is not ready.
    pub initialize_timeout_ms: u64,
    /// Every later request's wait for its response.
    pub call_timeout_ms: u64,
    /// Retries of a rename against a still-indexing server.
    pub rename_deadline_ms: u64,
    /// Pause between rename attempts.
    pub rename_retry_ms: u64,
    /// Retries of a navigation query a still-indexing server refuses.
    pub query_deadline_ms: u64,
    /// Pause between query attempts.
    pub query_retry_ms: u64,
    /// Readiness probing before a server's empty answers may be believed.
    pub ready_deadline_ms: u64,
    /// Pause between readiness probes.
    pub ready_retry_ms: u64,
    /// The `shutdown` request when a session closes.
    pub shutdown_timeout_ms: u64,
    /// Wait for the server to exit after `exit` before it is killed.
    pub exit_deadline_ms: u64,
    /// Pause between exit checks within `exit_deadline_ms`.
    pub exit_poll_ms: u64,
}

/// The shipped seed, parsed; a malformed seed is a build defect surfaced as a
/// typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_lsp_session_bounds() -> Result<LspSessionBounds, SettingsError> {
    Ok(serde_json::from_str(SEED_LSP_SESSION_BOUNDS)?)
}

impl SettingsDb {
    /// Writes the shipped bounds unless they were seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_lsp_session_bounds(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_lsp_session_bounds()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: LSP_SESSION_BOUNDS_KEY.to_owned(),
                params: vec![
                    libsql::Value::Text(LSP_SESSION_BOUNDS_KEY.to_owned()),
                    libsql::Value::Text(value),
                    libsql::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared session bounds; `None` when the row is absent, which a
    /// caller that must open a session refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a complete
    /// [`LspSessionBounds`]; driver failures otherwise.
    pub async fn lsp_session_bounds(&self) -> Result<Option<LspSessionBounds>, SettingsError> {
        self.setting_get(LSP_SESSION_BOUNDS_KEY)
            .await?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|e| {
                    SettingsError::CorruptRow(format!("settings `{LSP_SESSION_BOUNDS_KEY}`: {e}"))
                })
            })
            .transpose()
    }

    /// Declares the session bounds, replacing any earlier declaration.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn lsp_session_bounds_set(
        &self,
        bounds: &LspSessionBounds,
    ) -> Result<(), SettingsError> {
        self.setting_set(LSP_SESSION_BOUNDS_KEY, &serde_json::to_value(bounds)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fresh_seed_declares_the_shipped_bounds() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.lsp_session_bounds().await.expect("read"), None);
        assert_eq!(db.seed_default_lsp_session_bounds().await.expect("seed"), 1);
        assert_eq!(
            db.lsp_session_bounds().await.expect("read"),
            Some(shipped_lsp_session_bounds().expect("seed parses"))
        );
    }

    #[tokio::test]
    async fn reseed_keeps_an_edit_and_a_removal() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_session_bounds().await.expect("seed");
        let edited = LspSessionBounds {
            initialize_timeout_ms: 7,
            ..shipped_lsp_session_bounds().expect("seed parses")
        };
        db.lsp_session_bounds_set(&edited).await.expect("edit");
        assert_eq!(
            db.seed_default_lsp_session_bounds().await.expect("reseed"),
            0
        );
        assert_eq!(db.lsp_session_bounds().await.expect("read"), Some(edited));

        assert!(
            db.setting_delete(LSP_SESSION_BOUNDS_KEY)
                .await
                .expect("remove")
        );
        db.seed_default_lsp_session_bounds().await.expect("reseed");
        assert_eq!(db.lsp_session_bounds().await.expect("read"), None);
    }

    #[tokio::test]
    async fn a_row_missing_a_bound_is_corrupt_never_completed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            LSP_SESSION_BOUNDS_KEY,
            &serde_json::json!({"initialize_timeout_ms": 5}),
        )
        .await
        .expect("write partial row");
        let err = db
            .lsp_session_bounds()
            .await
            .expect_err("partial row refuses");
        assert!(
            matches!(&err, SettingsError::CorruptRow(m) if m.contains("call_timeout_ms")),
            "{err:?}"
        );
    }
}
