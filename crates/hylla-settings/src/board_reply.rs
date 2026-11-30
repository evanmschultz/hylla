//! The optional byte budget of one framed board read reply ([`BOARD_REPLY_KEY`]).

use std::num::NonZeroUsize;

use crate::{SettingsDb, SettingsError};

/// The row that declares the budget; with no row, board reads are not bounded.
pub const BOARD_REPLY_KEY: &str = "board.reply";

/// Declared budget for one framed board read reply.
#[derive(Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardReply {
    /// Includes the JSON-RPC envelope and line terminator.
    pub max_wire_bytes: NonZeroUsize,
}

impl SettingsDb {
    /// An installation without a declaration keeps its existing reads.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] naming the key when the row is zero, misses its
    /// field or carries an unknown one; a read failure of settings.db.
    pub async fn board_reply(&self) -> Result<Option<BoardReply>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_REPLY_KEY).await? else {
            return Ok(None);
        };
        serde_json::from_value(entry.value)
            .map(Some)
            .map_err(|e| SettingsError::CorruptRow(format!("settings `{BOARD_REPLY_KEY}`: {e}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_absent_row_is_unbounded_and_a_declared_one_reads_back() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_reply().await.expect("read"), None);
        db.setting_set(
            BOARD_REPLY_KEY,
            &serde_json::json!({"max_wire_bytes": 4096}),
        )
        .await
        .expect("write");
        let declared = db.board_reply().await.expect("read").expect("present");
        assert_eq!(declared.max_wire_bytes.get(), 4096);
    }

    /// A zero, a missing field or an unknown one is a corrupt row that names the key,
    /// never a silent default.
    #[tokio::test]
    async fn a_zero_missing_or_unknown_field_reads_as_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for bad in [
            serde_json::json!({"max_wire_bytes": 0}),
            serde_json::json!({"max_wire_byte": 4096}),
            serde_json::json!({"max_wire_bytes": 4096, "x": 1}),
        ] {
            db.setting_set(BOARD_REPLY_KEY, &bad)
                .await
                .expect("raw write");
            match db.board_reply().await {
                Err(SettingsError::CorruptRow(message)) => {
                    assert!(message.contains(BOARD_REPLY_KEY), "{bad}: {message}");
                }
                other => panic!("{bad}: {other:?}"),
            }
        }
    }
}
