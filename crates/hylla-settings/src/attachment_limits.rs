//! How big a file a board card may point at, as one declared `settings` row
//! ([`ATTACHMENT_LIMITS_KEY`]).
//!
//! Every attach and every read checks a file's size against it before reading
//! a byte, so a huge file, or one swapped in after attaching, is refused
//! rather than loaded. Shipped as seeded, editable data
//! (`seed/attachment_limits.json`): only the user knows how large the files
//! they share are.

use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`AttachmentLimits`].
pub const ATTACHMENT_LIMITS_KEY: &str = "board.attachment_limits";

const SEED_ATTACHMENT_LIMITS: &str = include_str!("../seed/attachment_limits.json");

/// The limits a board attachment observes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttachmentLimits {
    /// The largest file, in bytes, that may be attached or read back. Zero
    /// is corrupt: it would refuse every file.
    pub max_bytes: NonZeroU64,
}

/// The shipped limits, parsed; a malformed seed is a build defect surfaced as
/// a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_attachment_limits() -> Result<AttachmentLimits, SettingsError> {
    Ok(serde_json::from_str(SEED_ATTACHMENT_LIMITS)?)
}

impl SettingsDb {
    /// Writes the shipped limits unless they were seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_attachment_limits(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_attachment_limits()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: ATTACHMENT_LIMITS_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(ATTACHMENT_LIMITS_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared limits; `None` when the row is absent, which a caller that
    /// must check a size refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a complete
    /// [`AttachmentLimits`] (including a zero `max_bytes`); driver failures
    /// otherwise.
    pub async fn attachment_limits(&self) -> Result<Option<AttachmentLimits>, SettingsError> {
        self.setting_get(ATTACHMENT_LIMITS_KEY)
            .await?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|e| {
                    SettingsError::CorruptRow(format!("settings `{ATTACHMENT_LIMITS_KEY}`: {e}"))
                })
            })
            .transpose()
    }

    /// Declares the limits, replacing any earlier declaration.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn attachment_limits_set(
        &self,
        limits: &AttachmentLimits,
    ) -> Result<(), SettingsError> {
        self.setting_set(ATTACHMENT_LIMITS_KEY, &serde_json::to_value(limits)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fresh_seed_declares_the_shipped_limits_and_reseed_keeps_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.attachment_limits().await.expect("read"), None);
        assert_eq!(db.seed_default_attachment_limits().await.expect("seed"), 1);
        assert_eq!(
            db.attachment_limits().await.expect("read"),
            Some(shipped_attachment_limits().expect("seed parses"))
        );
        let edited = AttachmentLimits {
            max_bytes: NonZeroU64::new(1024).expect("non-zero"),
        };
        db.attachment_limits_set(&edited).await.expect("edit");
        db.seed_default_attachment_limits().await.expect("reseed");
        assert_eq!(db.attachment_limits().await.expect("read"), Some(edited));
    }

    /// A limit the user declared before the first seed ever ran is theirs:
    /// the seed has no record of the key, so only the insert itself can keep
    /// from overwriting it.
    #[tokio::test]
    async fn a_limit_declared_before_the_first_seed_is_kept() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let declared = AttachmentLimits {
            max_bytes: NonZeroU64::new(2048).expect("non-zero"),
        };
        db.attachment_limits_set(&declared).await.expect("declare");
        assert_eq!(db.seed_default_attachment_limits().await.expect("seed"), 0);
        assert_eq!(db.attachment_limits().await.expect("read"), Some(declared));
    }

    #[tokio::test]
    async fn a_zero_limit_is_corrupt_never_defaulted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(ATTACHMENT_LIMITS_KEY, &serde_json::json!({"max_bytes": 0}))
            .await
            .expect("write");
        let err = db.attachment_limits().await.expect_err("zero limit");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "{err:?}");
    }
}
