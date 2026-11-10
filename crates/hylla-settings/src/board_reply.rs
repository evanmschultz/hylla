//! The declared wire budget for board MCP replies.

use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use crate::{SettingsDb, SettingsError};

pub const BOARD_REPLY_KEY: &str = "board.reply";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardReplySettings {
    /// Maximum serialized JSON-RPC response bytes, including both tool-result representations.
    pub max_wire_bytes: NonZeroU64,
}

impl SettingsDb {
    /// Missing declarations refuse rather than selecting a compiled policy.
    pub async fn require_board_reply(&self) -> Result<BoardReplySettings, SettingsError> {
        let entry = self.setting_get(BOARD_REPLY_KEY).await?.ok_or_else(|| {
            SettingsError::CorruptRow(format!("settings `{BOARD_REPLY_KEY}` is not declared"))
        })?;
        serde_json::from_value(entry.value).map_err(|error| {
            SettingsError::CorruptRow(format!("settings `{BOARD_REPLY_KEY}`: {error}"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reply_budget_is_required_positive_and_editable() {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        assert!(db.require_board_reply().await.is_err());
        for bytes in [4096_u64, 8192] {
            db.setting_set(
                BOARD_REPLY_KEY,
                &serde_json::json!({"max_wire_bytes": bytes}),
            )
            .await
            .expect("declare");
            assert_eq!(
                db.require_board_reply()
                    .await
                    .expect("read")
                    .max_wire_bytes
                    .get(),
                bytes
            );
        }
        for bad in [
            serde_json::json!({"max_wire_bytes": 0}),
            serde_json::json!({}),
            serde_json::json!({"max_wire_bytes": 4096, "unknown": true}),
        ] {
            db.setting_set(BOARD_REPLY_KEY, &bad)
                .await
                .expect("raw fixture row");
            assert!(db.require_board_reply().await.is_err(), "{bad}");
        }
    }
}
