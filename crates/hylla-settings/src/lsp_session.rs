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

/// Why the row under `key` cannot be read, and the commands that fix it.
fn unreadable(key: &str, cause: &serde_json::Error) -> String {
    format!(
        "settings `{key}`: {cause}; declare the field with `hylla settings set {key} \
         '{{\"<field>\": <value>}}'`, or return the row to what Hylla ships with \
         `hylla settings reset {key}`"
    )
}

/// The `settings` key holding [`LspSessionBounds`].
pub const LSP_SESSION_BOUNDS_KEY: &str = "lsp.session_bounds";

const SEED_LSP_SESSION_BOUNDS: &str = include_str!("../seed/lsp_session_bounds.json");

/// Every bound a language-server session observes, in milliseconds.
///
/// Every wait and deadline is above zero: a zero one makes the wait it bounds
/// meaningless, timing out every request or believing a server asked once,
/// so the reader refuses it by name. A pause between attempts may be zero,
/// which retries at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "DeclaredBounds")]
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

/// [`LspSessionBounds`] as written, before its zero waits are refused.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredBounds {
    initialize_timeout_ms: u64,
    call_timeout_ms: u64,
    rename_deadline_ms: u64,
    rename_retry_ms: u64,
    query_deadline_ms: u64,
    query_retry_ms: u64,
    ready_deadline_ms: u64,
    ready_retry_ms: u64,
    shutdown_timeout_ms: u64,
    exit_deadline_ms: u64,
    exit_poll_ms: u64,
}

impl TryFrom<DeclaredBounds> for LspSessionBounds {
    type Error = String;

    fn try_from(declared: DeclaredBounds) -> Result<Self, String> {
        let DeclaredBounds {
            initialize_timeout_ms,
            call_timeout_ms,
            rename_deadline_ms,
            rename_retry_ms,
            query_deadline_ms,
            query_retry_ms,
            ready_deadline_ms,
            ready_retry_ms,
            shutdown_timeout_ms,
            exit_deadline_ms,
            exit_poll_ms,
        } = declared;
        for (field, value) in [
            ("initialize_timeout_ms", initialize_timeout_ms),
            ("call_timeout_ms", call_timeout_ms),
            ("rename_deadline_ms", rename_deadline_ms),
            ("query_deadline_ms", query_deadline_ms),
            ("ready_deadline_ms", ready_deadline_ms),
            ("shutdown_timeout_ms", shutdown_timeout_ms),
            ("exit_deadline_ms", exit_deadline_ms),
        ] {
            if value == 0 {
                return Err(format!(
                    "`{field}` is 0, which makes the wait it bounds meaningless; \
                     declare a number of milliseconds above 0"
                ));
            }
        }
        Ok(Self {
            initialize_timeout_ms,
            call_timeout_ms,
            rename_deadline_ms,
            rename_retry_ms,
            query_deadline_ms,
            query_retry_ms,
            ready_deadline_ms,
            ready_retry_ms,
            shutdown_timeout_ms,
            exit_deadline_ms,
            exit_poll_ms,
        })
    }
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
                serde_json::from_value(entry.value)
                    .map_err(|e| SettingsError::CorruptRow(unreadable(LSP_SESSION_BOUNDS_KEY, &e)))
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
    /// Most requests one server holds unanswered at once. Required like every
    /// other field: a row written before it existed declares no window, and
    /// reading that as one at a time would choose the speed for the user.
    /// Zero is corrupt, since it would send none.
    pub query_in_flight: std::num::NonZeroUsize,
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
                serde_json::from_value(entry.value)
                    .map_err(|e| SettingsError::CorruptRow(unreadable(LSP_SESSION_POOL_KEY, &e)))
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

    /// A row written before `query_in_flight` existed declares no window, so
    /// it is refused by name rather than read as one request at a time; a
    /// declared zero is corrupt like a zero parallelism.
    #[tokio::test]
    async fn query_in_flight_absent_or_zero_is_corrupt_never_defaulted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let older = serde_json::json!({
            "idle_timeout_ms": 5,
            "max_idle_sessions": 1,
            "query_parallelism": 2,
        });
        db.setting_set(LSP_SESSION_POOL_KEY, &older)
            .await
            .expect("write older row");
        let err = db
            .lsp_session_pool()
            .await
            .expect_err("a row without query_in_flight refuses");
        assert!(
            matches!(
                &err,
                SettingsError::CorruptRow(m)
                    if m.contains(LSP_SESSION_POOL_KEY) && m.contains("query_in_flight")
            ),
            "{err:?}"
        );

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

    /// A file stamped just before `step`, holding `row` under `key` as an
    /// earlier build saved it.
    async fn before_step(
        key: &str,
        row: &serde_json::Value,
        step: i64,
    ) -> (tempfile::TempDir, camino::Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf-8 path");
        let conn = crate::db::Connection::open(path.as_std_path())
            .await
            .expect("open");
        crate::migrate::migrate_to(&conn, step - 1)
            .await
            .expect("the file predates the step");
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, json(?2), ?3)",
            [key, row.to_string().as_str(), "2026-10-06T00:00:00Z"],
        )
        .await
        .expect("the old row is written");
        (dir, path)
    }

    /// The helper's file is what a release left one step before: stamped
    /// there, with every table and column the earlier steps made.
    #[tokio::test]
    async fn before_step_leaves_a_file_a_release_left_one_step_earlier() {
        let step = crate::migrate::LSP_POOL_IDLE_STEP;
        let (_dir, path) = before_step(
            LSP_SESSION_POOL_KEY,
            &serde_json::json!({"idle_timeout_ms": OLD_SHIPPED_IDLE_MS}),
            step,
        )
        .await;
        let conn = crate::db::Connection::open(path.as_std_path())
            .await
            .expect("raw open");
        // (what is read, its query, what a release left there)
        for (probe, sql, want) in [
            ("the version stamp", "PRAGMA user_version", step - 1),
            (
                "a table of the command step",
                "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'command_outbox'",
                1,
            ),
            (
                "agent_records.host_boot, of the step before",
                "SELECT count(*) FROM pragma_table_info('agent_records') WHERE name = 'host_boot'",
                1,
            ),
        ] {
            let mut rows = conn.query(sql, ()).await.expect("query");
            let got = rows.next().expect("a row").get::<i64>(0).expect("integer");
            assert_eq!(got, want, "{probe}");
        }
    }

    /// An install whose pool row predates `query_in_flight` keeps reading
    /// cleanly after the upgrade, with the shipped window written into its
    /// row; every field it held is kept.
    #[tokio::test]
    async fn a_pool_row_from_before_query_in_flight_gains_the_shipped_window() {
        let older = serde_json::json!({
            "idle_timeout_ms": 5,
            "max_idle_sessions": 1,
            "query_parallelism": 2,
        });
        let (_dir, path) = before_step(
            LSP_SESSION_POOL_KEY,
            &older,
            crate::migrate::LSP_IN_FLIGHT_STEP,
        )
        .await;
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        assert_eq!(
            db.lsp_session_pool().await.expect("reads cleanly"),
            Some(LspSessionPoolPolicy {
                idle_timeout_ms: 5,
                max_idle_sessions: 1,
                query_parallelism: std::num::NonZeroUsize::new(2).expect("nonzero"),
                query_in_flight: shipped_lsp_session_pool()
                    .expect("seed parses")
                    .query_in_flight,
            })
        );
    }

    /// The idle time every release before the two-hour default shipped.
    const OLD_SHIPPED_IDLE_MS: u64 = 600_000;
    const TWO_HOURS_MS: u64 = 2 * 60 * 60 * 1000;

    #[test]
    fn the_shipped_idle_time_is_two_hours() {
        assert_eq!(
            shipped_lsp_session_pool()
                .expect("seed parses")
                .idle_timeout_ms,
            7_200_000
        );
    }

    /// A fresh install is seeded with two hours and the idle-time step finds
    /// nothing to do.
    #[tokio::test]
    async fn a_new_install_keeps_an_unused_server_two_hours() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_lsp_session_pool().await.expect("seed");
        assert_eq!(
            db.lsp_session_pool()
                .await
                .expect("read")
                .map(|p| p.idle_timeout_ms),
            Some(TWO_HOURS_MS)
        );
    }

    /// A shipped idle-time change reaches an existing install: each pool body
    /// an earlier release shipped, still unedited, takes two hours, and every
    /// other field it holds is kept.
    #[tokio::test]
    async fn an_unedited_old_shipped_pool_row_moves_to_two_hours() {
        // (which seed shipped it, its body, the step the file predates)
        for (seed, body, step) in [
            (
                "the first pool seed, before query_in_flight",
                serde_json::json!({
                    "idle_timeout_ms": OLD_SHIPPED_IDLE_MS,
                    "max_idle_sessions": 4,
                    "query_parallelism": 4,
                }),
                crate::migrate::LSP_IN_FLIGHT_STEP,
            ),
            (
                "the pool seed with query_in_flight",
                serde_json::json!({
                    "idle_timeout_ms": OLD_SHIPPED_IDLE_MS,
                    "max_idle_sessions": 4,
                    "query_parallelism": 4,
                    "query_in_flight": 8,
                }),
                crate::migrate::LSP_POOL_IDLE_STEP,
            ),
        ] {
            let (_dir, path) = before_step(LSP_SESSION_POOL_KEY, &body, step).await;
            let db = SettingsDb::open(&path).await.expect("reopen migrates");
            assert_eq!(
                db.lsp_session_pool().await.expect("reads cleanly"),
                Some(LspSessionPoolPolicy {
                    idle_timeout_ms: TWO_HOURS_MS,
                    max_idle_sessions: 4,
                    query_parallelism: std::num::NonZeroUsize::new(4).expect("nonzero"),
                    query_in_flight: std::num::NonZeroUsize::new(8).expect("nonzero"),
                }),
                "{seed}"
            );
        }
    }

    /// A pool row the user changed is theirs: another idle time, or the old
    /// idle time beside any other field the user changed, is left exactly as
    /// it was, its text and its stamp.
    #[tokio::test]
    async fn a_pool_row_the_user_changed_is_left_exactly_as_it_was() {
        let row = |idle: u64, warm: u32, parallel: u32, in_flight: u32| {
            serde_json::json!({
                "idle_timeout_ms": idle,
                "max_idle_sessions": warm,
                "query_parallelism": parallel,
                "query_in_flight": in_flight,
            })
        };
        for (edit, body) in [
            ("a shorter idle time", row(300_000, 4, 4, 8)),
            (
                "one off the old idle time",
                row(OLD_SHIPPED_IDLE_MS + 1, 4, 4, 8),
            ),
            ("zero, closing at once", row(0, 4, 4, 8)),
            ("already two hours", row(TWO_HOURS_MS, 4, 4, 8)),
            ("fewer warm branches", row(OLD_SHIPPED_IDLE_MS, 2, 4, 8)),
            ("more servers queried", row(OLD_SHIPPED_IDLE_MS, 4, 8, 8)),
            ("a wider window", row(OLD_SHIPPED_IDLE_MS, 4, 4, 16)),
            ("a key of its own", {
                let mut extra = row(OLD_SHIPPED_IDLE_MS, 4, 4, 8);
                extra["note"] = serde_json::json!("mine");
                extra
            }),
        ] {
            let (_dir, path) = before_step(
                LSP_SESSION_POOL_KEY,
                &body,
                crate::migrate::LSP_POOL_IDLE_STEP,
            )
            .await;
            let unmigrated = crate::db::Connection::open(path.as_std_path())
                .await
                .expect("raw open");
            let stamped = raw_pool_row(&unmigrated).await;
            drop(unmigrated);

            let db = SettingsDb::open(&path).await.expect("reopen migrates");
            assert_eq!(raw_pool_row(db.conn()).await, stamped, "{edit}");
        }
    }

    /// The stored pool text and its stamp, exactly as on disk.
    async fn raw_pool_row(conn: &crate::db::Connection) -> (String, String) {
        let mut rows = conn
            .query(
                "SELECT value, updated_at FROM settings WHERE key = ?1",
                [LSP_SESSION_POOL_KEY],
            )
            .await
            .expect("query");
        let row = rows.next().expect("a row");
        (
            row.get::<String>(0).expect("value"),
            row.get::<String>(1).expect("updated_at"),
        )
    }

    /// A shipped wait change reaches an existing install: a bound still at
    /// the 30 s every earlier release shipped is raised, and one the user
    /// chose is theirs.
    #[tokio::test]
    async fn request_waits_still_at_the_old_shipped_value_are_raised_and_chosen_ones_kept() {
        let shipped = shipped_lsp_session_bounds().expect("seed parses");
        assert_eq!(
            (shipped.call_timeout_ms, shipped.query_deadline_ms),
            (120_000, 120_000)
        );
        let older = LspSessionBounds {
            call_timeout_ms: 30_000,
            query_deadline_ms: 45_000,
            ..shipped
        };
        let (_dir, path) = before_step(
            LSP_SESSION_BOUNDS_KEY,
            &serde_json::to_value(older).expect("json"),
            crate::migrate::LSP_QUERY_WAIT_STEP,
        )
        .await;
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        assert_eq!(
            db.lsp_session_bounds().await.expect("reads cleanly"),
            Some(LspSessionBounds {
                call_timeout_ms: 120_000,
                ..older
            })
        );
    }

    /// A zero wait or deadline makes its wait meaningless: a zero call bound
    /// times out every request and is then blamed on the readiness deadline,
    /// and a zero readiness deadline believes a server that was never asked
    /// twice. Each is refused by the reader every ingest uses, naming the
    /// field; a zero pause between attempts only retries at once and is kept.
    #[tokio::test]
    async fn a_zero_wait_bound_is_corrupt_and_named_and_a_zero_pause_is_kept() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let shipped =
            serde_json::to_value(shipped_lsp_session_bounds().expect("seed parses")).expect("json");
        for field in [
            "initialize_timeout_ms",
            "call_timeout_ms",
            "rename_deadline_ms",
            "query_deadline_ms",
            "ready_deadline_ms",
            "shutdown_timeout_ms",
            "exit_deadline_ms",
        ] {
            let mut row = shipped.clone();
            row[field] = serde_json::json!(0);
            db.setting_set(LSP_SESSION_BOUNDS_KEY, &row)
                .await
                .expect("write zero row");
            let err = db
                .lsp_session_bounds()
                .await
                .expect_err("a zero wait refuses");
            assert!(
                matches!(
                    &err,
                    SettingsError::CorruptRow(m)
                        if m.contains(LSP_SESSION_BOUNDS_KEY) && m.contains(field)
                ),
                "{field}: {err:?}"
            );
        }
        for field in [
            "rename_retry_ms",
            "query_retry_ms",
            "ready_retry_ms",
            "exit_poll_ms",
        ] {
            let mut row = shipped.clone();
            row[field] = serde_json::json!(0);
            db.setting_set(LSP_SESSION_BOUNDS_KEY, &row)
                .await
                .expect("write zero pause");
            let read = db
                .lsp_session_bounds()
                .await
                .unwrap_or_else(|e| panic!("{field}: a zero pause is a choice: {e}"))
                .expect("declared");
            assert_eq!(serde_json::to_value(read).expect("json"), row, "{field}");
        }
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
