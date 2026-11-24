use std::num::NonZeroUsize;

use crate::{SettingsDb, SettingsError};

/// Declared budget for one framed board read reply.
#[derive(Debug, serde::Deserialize)]
pub struct BoardReply {
    /// Includes the JSON-RPC envelope and line terminator.
    pub max_wire_bytes: NonZeroUsize,
}

impl SettingsDb {
    /// An installation without a declaration keeps its existing reads.
    pub async fn board_reply(&self) -> Result<Option<BoardReply>, SettingsError> {
        self.setting_get("board.reply")
            .await?
            .map(|entry| serde_json::from_value(entry.value))
            .transpose()
            .map_err(Into::into)
    }
}
