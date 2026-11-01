//! How a board view keeps up with the desktop's board, as one declared
//! `settings` row ([`BOARD_SYNC_KEY`]).
//!
//! Shipped as seeded, editable data (`seed/board_sync.json`), never a compiled
//! number: how often a view asks whether the board moved, and how much of the
//! Archived lane one read carries, are the user's to tune.

use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`BoardSync`].
pub const BOARD_SYNC_KEY: &str = "board.sync";

const SEED_BOARD_SYNC: &str = include_str!("../seed/board_sync.json");

/// How a board view keeps up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSync {
    /// How often an open board view asks whether anything on the board moved,
    /// in milliseconds. The ask is two small reads; the changes are read only
    /// when it moved.
    pub mark_poll_ms: NonZeroU64,
    /// How many bytes of cards one page of the Archived lane carries at most.
    /// A page always holds at least one card, so no card is too large to read.
    pub archived_page_bytes: NonZeroU64,
    /// How long a comment caller waits for confirmation, in milliseconds.
    pub comment_timeout_ms: NonZeroU64,
}

/// The shipped declaration, parsed; a malformed seed is a build defect
/// surfaced as a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_board_sync() -> Result<BoardSync, SettingsError> {
    Ok(serde_json::from_str(SEED_BOARD_SYNC)?)
}

impl SettingsDb {
    /// Writes the shipped declaration unless it was seeded before, so a
    /// user's edit or removal survives every later open. Returns the count
    /// inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_sync(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_sync()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_SYNC_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_SYNC_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declaration; `None` when the row is absent, which a reader that
    /// needs it refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not parse; driver
    /// failures otherwise.
    pub async fn board_sync(&self) -> Result<Option<BoardSync>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_SYNC_KEY).await? else {
            return Ok(None);
        };
        serde_json::from_value(entry.value)
            .map(Some)
            .map_err(|e| SettingsError::CorruptRow(format!("settings `{BOARD_SYNC_KEY}`: {e}")))
    }

    /// Declares how a board view keeps up, replacing any earlier declaration.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn board_sync_set(&self, declared: &BoardSync) -> Result<(), SettingsError> {
        self.setting_set(BOARD_SYNC_KEY, &serde_json::to_value(declared)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn comment_timeout_is_required_positive_and_editable() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_sync().await.expect("seed");
        let seed = db
            .setting_get(BOARD_SYNC_KEY)
            .await
            .expect("read")
            .expect("row");
        assert_eq!(seed.value["comment_timeout_ms"], 60_000);
        for timeout in [1, 73_000] {
            let declared = serde_json::json!({
                "mark_poll_ms": 1234,
                "archived_page_bytes": 5678,
                "comment_timeout_ms": timeout,
            });
            db.setting_set(BOARD_SYNC_KEY, &declared)
                .await
                .expect("write");
            let read = db
                .board_sync()
                .await
                .expect("valid declaration")
                .expect("present");
            assert_eq!(serde_json::to_value(read).expect("serialize"), declared);
        }
        for timeout in [
            serde_json::Value::Null,
            serde_json::json!(0),
            serde_json::json!(-1),
        ] {
            let mut declared = serde_json::json!({
                "mark_poll_ms": 1234,
                "archived_page_bytes": 5678,
            });
            if !timeout.is_null() {
                declared["comment_timeout_ms"] = timeout;
            }
            db.setting_set(BOARD_SYNC_KEY, &declared)
                .await
                .expect("raw write");
            assert!(matches!(
                db.board_sync().await,
                Err(SettingsError::CorruptRow(_))
            ));
        }
    }

    #[tokio::test]
    async fn fresh_seed_declares_the_shipped_row_and_reseed_keeps_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_sync().await.expect("read"), None);
        assert_eq!(db.seed_default_board_sync().await.expect("seed"), 1);
        let shipped = shipped_board_sync().expect("seed parses");
        assert_eq!(db.board_sync().await.expect("read"), Some(shipped));
        let edited = BoardSync {
            mark_poll_ms: NonZeroU64::new(2500).expect("nonzero"),
            archived_page_bytes: NonZeroU64::new(4096).expect("nonzero"),
            comment_timeout_ms: NonZeroU64::new(73_000).expect("nonzero"),
        };
        db.board_sync_set(&edited).await.expect("edit");
        assert_eq!(db.seed_default_board_sync().await.expect("reseed"), 0);
        assert_eq!(db.board_sync().await.expect("read"), Some(edited));
    }

    /// A zero, a missing field or an unknown one is a corrupt row, never a
    /// silent default.
    #[tokio::test]
    async fn a_zero_missing_or_unknown_field_reads_as_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for bad in [
            serde_json::json!({"mark_poll_ms": 0, "archived_page_bytes": 1}),
            serde_json::json!({"mark_poll_ms": 1}),
            serde_json::json!({"mark_poll_ms": 1, "archived_page_bytes": 1, "x": 1}),
        ] {
            db.setting_set(BOARD_SYNC_KEY, &bad)
                .await
                .expect("raw write");
            assert!(
                matches!(db.board_sync().await, Err(SettingsError::CorruptRow(_))),
                "{bad}"
            );
        }
    }
}
