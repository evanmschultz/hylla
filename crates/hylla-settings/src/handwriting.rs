//! The editable start state for the ink pad's per-use keep switch.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::{SettingsDb, SettingsError, util};

pub const HANDWRITING_KEY: &str = "input.handwriting";
const SEED_HANDWRITING: &str = include_str!("../seed/handwriting.json");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Handwriting {
    pub keep_ink: bool,
}

/// The shipped declaration remains editable data, not a missing-row fallback.
///
/// # Errors
/// Returns a JSON error if the shipped declaration is malformed.
pub fn shipped_handwriting() -> Result<Handwriting, SettingsError> {
    Ok(serde_json::from_str(SEED_HANDWRITING)?)
}

impl SettingsDb {
    /// Seeds once so an edit or removal survives later opens.
    ///
    /// # Errors
    /// Returns serialization, timestamp or storage errors.
    pub async fn seed_default_handwriting(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_handwriting()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: HANDWRITING_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(HANDWRITING_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// Absence is explicit so consumers cannot replace a removed declaration.
    ///
    /// # Errors
    /// Returns a corrupt-row error for malformed data, or a storage error.
    pub async fn handwriting(&self) -> Result<Option<Handwriting>, SettingsError> {
        let Some(entry) = self.setting_get(HANDWRITING_KEY).await? else {
            return Ok(None);
        };
        serde_json::from_value(entry.value)
            .map(Some)
            .map_err(|error| {
                SettingsError::CorruptRow(format!("settings `{HANDWRITING_KEY}`: {error}"))
            })
    }

    /// Declares where the pad's per-use keep switch starts.
    ///
    /// # Errors
    /// Returns serialization, timestamp or storage errors.
    pub async fn handwriting_set(&self, declared: &Handwriting) -> Result<(), SettingsError> {
        self.setting_set(HANDWRITING_KEY, &serde_json::to_value(declared)?)
            .await
    }
}
