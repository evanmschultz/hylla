//! The devices this desktop unpaired, as one `settings` row
//! ([`PHONE_LINK_REMOVED_KEY`]), so a device that was offline when it was
//! unpaired is still told so after the desktop relaunches.
//!
//! State the desktop keeps, not a choice the user makes: nothing seeds it, and
//! an absent row means no device has been unpaired. Each key is a device's
//! public key, 64 lowercase hex, and each value when it was unpaired, in unix
//! seconds. A device paired again leaves the row.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{SettingsDb, SettingsError};

/// The `settings` key holding the unpaired devices.
pub const PHONE_LINK_REMOVED_KEY: &str = "phone_link_removed";

/// The whole row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemovedDevices {
    /// Public key, as 64 lowercase hex, to when it was unpaired.
    pub removed: BTreeMap<String, u64>,
}

fn is_key(hex: &str) -> bool {
    hex.len() == 64
        && hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl RemovedDevices {
    /// Every key that is not 64 lowercase hex.
    #[must_use]
    pub fn malformed(&self) -> Vec<&str> {
        self.removed
            .keys()
            .map(String::as_str)
            .filter(|k| !is_key(k))
            .collect()
    }
}

fn refuse(bad: &[&str]) -> SettingsError {
    SettingsError::CorruptRow(format!(
        "settings `{PHONE_LINK_REMOVED_KEY}`: not a 64-hex device key: {}",
        bad.join(", ")
    ))
}

impl SettingsDb {
    /// The row; `None` when no device has been unpaired.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not parse or names a
    /// key that is not 64 lowercase hex; driver failures otherwise.
    pub async fn removed_devices(&self) -> Result<Option<RemovedDevices>, SettingsError> {
        let Some(entry) = self.setting_get(PHONE_LINK_REMOVED_KEY).await? else {
            return Ok(None);
        };
        let row: RemovedDevices = serde_json::from_value(entry.value).map_err(|e| {
            SettingsError::CorruptRow(format!("settings `{PHONE_LINK_REMOVED_KEY}`: {e}"))
        })?;
        let bad = row.malformed();
        if !bad.is_empty() {
            return Err(refuse(&bad));
        }
        Ok(Some(row))
    }

    /// Replaces the row; a row naming a malformed key writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] naming each malformed key; driver failures
    /// otherwise.
    pub async fn removed_devices_set(&self, row: &RemovedDevices) -> Result<(), SettingsError> {
        let bad = row.malformed();
        if !bad.is_empty() {
            return Err(refuse(&bad));
        }
        self.setting_set(PHONE_LINK_REMOVED_KEY, &serde_json::to_value(row)?)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_row_is_absent_until_written_round_trips_and_refuses_a_bad_key() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let absent = db.removed_devices().await.expect("read");
        let row = RemovedDevices {
            removed: BTreeMap::from([("ab".repeat(32), 1_700_000_000)]),
        };
        db.removed_devices_set(&row).await.expect("write");
        let read = db.removed_devices().await.expect("read");
        let bad = RemovedDevices {
            removed: BTreeMap::from([("AB".repeat(32), 1)]),
        };
        let refused = db.removed_devices_set(&bad).await;
        db.setting_set(
            PHONE_LINK_REMOVED_KEY,
            &serde_json::json!({"removed": {"xyz": 1}}),
        )
        .await
        .expect("raw write");
        let corrupt = db.removed_devices().await;
        assert_eq!(
            (
                absent,
                read,
                matches!(refused, Err(SettingsError::CorruptRow(_))),
                matches!(corrupt, Err(SettingsError::CorruptRow(m)) if m.contains("xyz")),
            ),
            (None, Some(row), true, true)
        );
    }
}
