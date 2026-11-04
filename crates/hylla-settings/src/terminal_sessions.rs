//! The time bounds the desktop's terminal sessions observe, as one declared
//! `settings` row ([`TERMINAL_SESSIONS_KEY`]).
//!
//! Shipped as seeded, editable data (`seed/terminal_sessions.json`), never a
//! compiled table. Every field is required and above zero, so a row missing
//! one or holding a zero is corrupt rather than silently completed or turned
//! into a timeout that fires at once.

use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`TerminalSessionBounds`].
pub const TERMINAL_SESSIONS_KEY: &str = "terminal.sessions";

const SEED_TERMINAL_SESSIONS: &str = include_str!("../seed/terminal_sessions.json");

/// Every bound on the session daemon and the app's connections to it: times in
/// milliseconds, a name's length in characters. The daemon's own three times
/// are read when the app starts one; a daemon already running keeps the
/// times it was started with. The name limit and the close grace travel with
/// each rename and close, so they hold from the next launch of the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalSessionBounds {
    /// Each read and write of the app's handshake, listing and input, so a
    /// daemon that accepts and then says nothing is an error, never a hang.
    pub connect_timeout_ms: NonZeroU64,
    /// How long a daemon the app just started may take to answer.
    pub start_timeout_ms: NonZeroU64,
    /// The daemon drops a client that stops reading for this long.
    pub client_write_timeout_ms: NonZeroU64,
    /// The daemon drops a connection that has not sent its first frame
    /// within this long.
    pub open_timeout_ms: NonZeroU64,
    /// A shell that takes none of its pending input for this long ends the
    /// writing connection; the session keeps running.
    pub input_timeout_ms: NonZeroU64,
    /// How long moving every terminal to the daemon of a newer Hylla may
    /// take; past it the older daemon keeps them and goes on serving.
    pub handover_timeout_ms: NonZeroU64,
    /// The longest name a person may give a terminal, in characters. A longer
    /// one is refused, naming this limit, on every surface that renames.
    pub name_max_chars: NonZeroU64,
    /// How long a closed terminal's processes have to end after its hang-up
    /// before whatever is left in its session is killed: a job started with
    /// `nohup` ignores the hang-up, and closing a terminal ends everything in
    /// it.
    pub close_grace_ms: NonZeroU64,
    /// How long an attached terminal may hear nothing before the app asks the
    /// daemon, on a new connection, whether it still answers; no answer
    /// within `connect_timeout_ms` says the terminal is lost, never dark.
    pub liveness_check_ms: NonZeroU64,
}

/// The shipped seed, parsed.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_terminal_sessions() -> Result<TerminalSessionBounds, SettingsError> {
    Ok(serde_json::from_str(SEED_TERMINAL_SESSIONS)?)
}

impl SettingsDb {
    /// Writes the shipped bounds unless they were seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_terminal_sessions(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_terminal_sessions()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: TERMINAL_SESSIONS_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(TERMINAL_SESSIONS_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared bounds; `None` when the row is absent, which a caller that
    /// must open a terminal refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a complete
    /// [`TerminalSessionBounds`]; driver failures otherwise.
    pub async fn terminal_sessions(&self) -> Result<Option<TerminalSessionBounds>, SettingsError> {
        self.setting_get(TERMINAL_SESSIONS_KEY)
            .await?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|e| {
                    SettingsError::CorruptRow(format!("settings `{TERMINAL_SESSIONS_KEY}`: {e}"))
                })
            })
            .transpose()
    }

    /// Declares the bounds, replacing any earlier declaration.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn terminal_sessions_set(
        &self,
        bounds: &TerminalSessionBounds,
    ) -> Result<(), SettingsError> {
        self.setting_set(TERMINAL_SESSIONS_KEY, &serde_json::to_value(bounds)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fresh_seed_declares_the_shipped_bounds_and_keeps_an_edit_and_a_removal() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.terminal_sessions().await.expect("read"), None);
        assert_eq!(db.seed_default_terminal_sessions().await.expect("seed"), 1);
        let shipped = shipped_terminal_sessions().expect("seed parses");
        assert_eq!(db.terminal_sessions().await.expect("read"), Some(shipped));

        let edited = TerminalSessionBounds {
            input_timeout_ms: NonZeroU64::new(7).expect("nonzero"),
            ..shipped
        };
        db.terminal_sessions_set(&edited).await.expect("edit");
        assert_eq!(
            db.seed_default_terminal_sessions().await.expect("reseed"),
            0
        );
        assert_eq!(db.terminal_sessions().await.expect("read"), Some(edited));

        assert!(
            db.setting_delete(TERMINAL_SESSIONS_KEY)
                .await
                .expect("remove")
        );
        db.seed_default_terminal_sessions().await.expect("reseed");
        assert_eq!(db.terminal_sessions().await.expect("read"), None);
    }

    /// An install whose row predates the name limit and the close grace keeps
    /// reading cleanly after the upgrade, with the shipped values written into
    /// its row where the user can see and edit them; every bound it held is
    /// kept, and a row that already has them keeps its own.
    #[tokio::test]
    async fn a_row_from_before_the_name_limit_and_close_grace_gains_the_shipped_ones() {
        let shipped = shipped_terminal_sessions().expect("seed parses");
        let mut older = serde_json::to_value(TerminalSessionBounds {
            input_timeout_ms: NonZeroU64::new(7).expect("nonzero"),
            ..shipped
        })
        .expect("json");
        let fields = older.as_object_mut().expect("an object");
        fields.remove("name_max_chars");
        fields.remove("close_grace_ms");
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf-8 path");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.setting_set(TERMINAL_SESSIONS_KEY, &older)
            .await
            .expect("the old row is written");
        db.conn()
            .execute_batch(&format!(
                "PRAGMA user_version = {}",
                crate::migrate::TERMINAL_SESSIONS_STEP - 1
            ))
            .await
            .expect("the file predates the step");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        assert_eq!(
            db.terminal_sessions().await.expect("reads cleanly"),
            Some(TerminalSessionBounds {
                input_timeout_ms: NonZeroU64::new(7).expect("nonzero"),
                ..shipped
            })
        );

        let chosen = TerminalSessionBounds {
            name_max_chars: NonZeroU64::new(40).expect("nonzero"),
            close_grace_ms: NonZeroU64::new(9).expect("nonzero"),
            ..shipped
        };
        db.terminal_sessions_set(&chosen).await.expect("edit");
        crate::migrate::before_command_step(db.conn())
            .await
            .expect("legacy schema");
        db.conn()
            .execute_batch(&format!(
                "PRAGMA user_version = {}",
                crate::migrate::TERMINAL_SESSIONS_STEP - 1
            ))
            .await
            .expect("rewind");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        assert_eq!(db.terminal_sessions().await.expect("read"), Some(chosen));
    }

    /// An install whose row predates the liveness check reads cleanly after
    /// the upgrade, with the shipped check written into its row where the user
    /// can see and edit it; a row that holds its own keeps it.
    #[tokio::test]
    async fn a_row_from_before_the_liveness_check_gains_the_shipped_one() {
        let shipped = shipped_terminal_sessions().expect("seed parses");
        let mine = TerminalSessionBounds {
            input_timeout_ms: NonZeroU64::new(7).expect("nonzero"),
            ..shipped
        };
        let mut older = serde_json::to_value(mine).expect("json");
        older
            .as_object_mut()
            .expect("an object")
            .remove("liveness_check_ms");
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf-8 path");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.setting_set(TERMINAL_SESSIONS_KEY, &older)
            .await
            .expect("the old row is written");
        let rewind = format!(
            "PRAGMA user_version = {}",
            crate::migrate::TERMINAL_LIVENESS_STEP - 1
        );
        db.conn()
            .execute_batch(&rewind)
            .await
            .expect("the file predates the step");
        assert!(
            db.terminal_sessions().await.is_err(),
            "the row without the field must read as corrupt, or this test proves nothing"
        );
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        assert_eq!(
            db.terminal_sessions().await.expect("reads cleanly"),
            Some(mine)
        );

        let chosen = TerminalSessionBounds {
            liveness_check_ms: NonZeroU64::new(900).expect("nonzero"),
            ..shipped
        };
        db.terminal_sessions_set(&chosen).await.expect("edit");
        crate::migrate::before_command_step(db.conn())
            .await
            .expect("legacy schema");
        db.conn().execute_batch(&rewind).await.expect("rewind");
        drop(db);
        let db = SettingsDb::open(&path).await.expect("reopen migrates");
        assert_eq!(db.terminal_sessions().await.expect("read"), Some(chosen));
    }

    #[tokio::test]
    async fn a_row_missing_a_bound_or_holding_a_zero_is_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut row =
            serde_json::to_value(shipped_terminal_sessions().expect("seed")).expect("json");
        row.as_object_mut()
            .expect("an object")
            .remove("open_timeout_ms");
        db.setting_set(TERMINAL_SESSIONS_KEY, &row)
            .await
            .expect("write");
        let err = db
            .terminal_sessions()
            .await
            .expect_err("partial row refuses");
        assert!(
            matches!(&err, SettingsError::CorruptRow(m) if m.contains("open_timeout_ms")),
            "{err:?}"
        );

        let mut row =
            serde_json::to_value(shipped_terminal_sessions().expect("seed")).expect("json");
        row["input_timeout_ms"] = serde_json::json!(0);
        db.setting_set(TERMINAL_SESSIONS_KEY, &row)
            .await
            .expect("write");
        let err = db.terminal_sessions().await.expect_err("zero refuses");
        assert!(
            matches!(&err, SettingsError::CorruptRow(m) if m.contains(TERMINAL_SESSIONS_KEY)),
            "{err:?}"
        );
    }
}
