//! The time bounds every language-server session observes, as one declared
//! `settings` row ([`LSP_SESSION_BOUNDS_KEY`]), and how long sessions stay warm
//! between ingests, as another ([`LSP_SESSION_POOL_KEY`]).
//!
//! Shipped as seeded, editable data (`seed/lsp_session_*.json`), never a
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
                    crate::db::Value::Text(LSP_SESSION_BOUNDS_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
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

/// The `settings` key holding [`LspSessionPoolPolicy`].
pub const LSP_SESSION_POOL_KEY: &str = "lsp.session_pool";

const SEED_LSP_SESSION_POOL: &str = include_str!("../seed/lsp_session_pool.json");

/// How long a branch's language servers stay warm between ingests. A warm
/// server saves a re-index on a large repo and costs memory while idle; only
/// the user knows which matters more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LspSessionPoolPolicy {
    /// An unused branch's servers close this long after its ingest ends; zero
    /// closes them when the ingest ends.
    pub idle_timeout_ms: u64,
    /// Most branches kept warm at once; past it the least recently used
    /// closes. Zero keeps none.
    pub max_idle_sessions: u32,
    /// Most of one ingest's language servers queried at once; zero is corrupt,
    /// since it would query none.
    pub query_parallelism: std::num::NonZeroUsize,
    /// Most requests one server holds unanswered at once. Absent sends one at
    /// a time, which is what a row written before this field declared; zero is
    /// corrupt, since it would send none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query_in_flight: Option<std::num::NonZeroUsize>,
}

/// The shipped pool policy seed, parsed.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_lsp_session_pool() -> Result<LspSessionPoolPolicy, SettingsError> {
    Ok(serde_json::from_str(SEED_LSP_SESSION_POOL)?)
}

impl SettingsDb {
    /// Writes the shipped pool policy unless it was seeded before, so a
    /// user's edit or removal survives every later open. Returns the count
    /// inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_lsp_session_pool(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_lsp_session_pool()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: LSP_SESSION_POOL_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(LSP_SESSION_POOL_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared pool policy; `None` when the row is absent, which a caller
    /// that must open a session refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a complete
    /// [`LspSessionPoolPolicy`]; driver failures otherwise.
    pub async fn lsp_session_pool(&self) -> Result<Option<LspSessionPoolPolicy>, SettingsError> {
        self.setting_get(LSP_SESSION_POOL_KEY)
            .await?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|e| {
                    SettingsError::CorruptRow(format!("settings `{LSP_SESSION_POOL_KEY}`: {e}"))
                })
            })
            .transpose()
    }

    /// Declares the pool policy, replacing any earlier declaration.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn lsp_session_pool_set(
        &self,
        policy: &LspSessionPoolPolicy,
    ) -> Result<(), SettingsError> {
        self.setting_set(LSP_SESSION_POOL_KEY, &serde_json::to_value(policy)?)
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
    async fn fresh_seed_declares_the_shipped_pool_policy_and_keeps_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.lsp_session_pool().await.expect("read"), None);
        assert_eq!(db.seed_default_lsp_session_pool().await.expect("seed"), 1);
        let shipped = shipped_lsp_session_pool().expect("seed parses");
        assert_eq!(db.lsp_session_pool().await.expect("read"), Some(shipped));
        let edited = LspSessionPoolPolicy {
            idle_timeout_ms: 0,
            ..shipped
        };
        db.lsp_session_pool_set(&edited).await.expect("edit");
        assert_eq!(db.seed_default_lsp_session_pool().await.expect("reseed"), 0);
        assert_eq!(db.lsp_session_pool().await.expect("read"), Some(edited));
    }

    #[tokio::test]
    async fn a_pool_row_missing_a_field_is_corrupt_never_completed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            LSP_SESSION_POOL_KEY,
            &serde_json::json!({"idle_timeout_ms": 5}),
        )
        .await
        .expect("write partial row");
        let err = db
            .lsp_session_pool()
            .await
            .expect_err("partial row refuses");
        assert!(
            matches!(&err, SettingsError::CorruptRow(m) if m.contains("max_idle_sessions")),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn a_zero_query_parallelism_is_corrupt_never_clamped() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            LSP_SESSION_POOL_KEY,
            &serde_json::json!({
                "idle_timeout_ms": 5,
                "max_idle_sessions": 1,
                "query_parallelism": 0,
            }),
        )
        .await
        .expect("write zero row");
        let err = db
            .lsp_session_pool()
            .await
            .expect_err("zero parallelism refuses");
        assert!(
            matches!(&err, SettingsError::CorruptRow(m) if m.contains(LSP_SESSION_POOL_KEY)),
            "{err:?}"
        );
    }

    /// A row written before `query_in_flight` existed still reads, as one
    /// request at a time; a declared zero is corrupt like a zero parallelism.
    #[tokio::test]
    async fn query_in_flight_absent_reads_as_undeclared_and_zero_is_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let older = serde_json::json!({
            "idle_timeout_ms": 5,
            "max_idle_sessions": 1,
            "query_parallelism": 2,
        });
        db.setting_set(LSP_SESSION_POOL_KEY, &older)
            .await
            .expect("write older row");
        let read = db.lsp_session_pool().await.expect("older row reads");
        assert_eq!(read.and_then(|p| p.query_in_flight), None);

        let mut zero = older;
        zero["query_in_flight"] = serde_json::json!(0);
        db.setting_set(LSP_SESSION_POOL_KEY, &zero)
            .await
            .expect("write zero row");
        let err = db
            .lsp_session_pool()
            .await
            .expect_err("zero in-flight refuses");
        assert!(
            matches!(&err, SettingsError::CorruptRow(m) if m.contains(LSP_SESSION_POOL_KEY)),
            "{err:?}"
        );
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
