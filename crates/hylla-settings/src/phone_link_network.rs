//! How often the desktop looks whether its networks changed, as one `settings`
//! row ([`PHONE_LINK_NETWORK_CHECK_KEY`]). Shipped as seeded, editable data
//! (`seed/phone_link_network_check.json`). The phone's twin is
//! `link.path_check_ms`: a network gained or lost is acted on within one look
//! at each end.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding the network check.
pub const PHONE_LINK_NETWORK_CHECK_KEY: &str = "phone_link_network_check";

const SEED_NETWORK_CHECK: &str = include_str!("../seed/phone_link_network_check.json");

/// The whole row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkCheck {
    /// Milliseconds between looks at this computer's networks. Never 0: a
    /// check that never runs would leave a dropped network served until the
    /// next expiry recheck.
    pub every_ms: std::num::NonZeroU64,
}

impl NetworkCheck {
    #[must_use]
    pub fn every(self) -> std::time::Duration {
        std::time::Duration::from_millis(self.every_ms.get())
    }
}

fn parse(raw: serde_json::Value) -> Result<NetworkCheck, SettingsError> {
    serde_json::from_value(raw).map_err(|e| {
        SettingsError::CorruptRow(format!("settings `{PHONE_LINK_NETWORK_CHECK_KEY}`: {e}"))
    })
}

/// The shipped row, parsed.
///
/// # Errors
/// [`SettingsError::CorruptRow`] when the shipped seed does not parse.
pub fn shipped_network_check() -> Result<NetworkCheck, SettingsError> {
    parse(serde_json::from_str(SEED_NETWORK_CHECK)?)
}

impl SettingsDb {
    /// Writes the shipped row unless it was seeded before, so an edit survives
    /// every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_network_check(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_network_check()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: PHONE_LINK_NETWORK_CHECK_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(PHONE_LINK_NETWORK_CHECK_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The row; `None` when it is absent.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not parse, 0
    /// included; driver failures otherwise.
    pub async fn network_check(&self) -> Result<Option<NetworkCheck>, SettingsError> {
        self.setting_get(PHONE_LINK_NETWORK_CHECK_KEY)
            .await?
            .map(|entry| parse(entry.value))
            .transpose()
    }

    /// Replaces the row. The type holds no 0, so every value it carries is one
    /// [`Self::network_check`] reads back.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn network_check_set(&self, check: NetworkCheck) -> Result<(), SettingsError> {
        self.setting_set(PHONE_LINK_NETWORK_CHECK_KEY, &serde_json::to_value(check)?)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_seed_lands_once_reads_one_second_and_an_edit_survives_a_reseed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let absent = db.network_check().await.expect("read");
        let seeded = db.seed_default_network_check().await.expect("seed");
        let shipped = db
            .network_check()
            .await
            .expect("read")
            .map(NetworkCheck::every);
        db.network_check_set(NetworkCheck {
            every_ms: std::num::NonZeroU64::new(250).expect("not 0"),
        })
        .await
        .expect("edit");
        let reseeded = db.seed_default_network_check().await.expect("reseed");
        assert_eq!(
            (
                absent,
                seeded,
                shipped,
                reseeded,
                db.network_check()
                    .await
                    .expect("read")
                    .map(NetworkCheck::every),
            ),
            (
                None,
                1,
                Some(std::time::Duration::from_secs(1)),
                0,
                Some(std::time::Duration::from_millis(250)),
            )
        );
    }

    #[tokio::test]
    async fn zero_a_missing_field_or_an_extra_one_is_a_corrupt_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut refused = Vec::new();
        for row in [
            serde_json::json!({"every_ms": 0}),
            serde_json::json!({}),
            serde_json::json!({"every_ms": 1000, "extra": 1}),
            serde_json::json!({"every_ms": "1000"}),
        ] {
            db.setting_set(PHONE_LINK_NETWORK_CHECK_KEY, &row)
                .await
                .expect("write");
            refused.push(matches!(
                db.network_check().await,
                Err(SettingsError::CorruptRow(m)) if m.contains(PHONE_LINK_NETWORK_CHECK_KEY)
            ));
        }
        assert_eq!(refused, vec![true; 4]);
    }
}
