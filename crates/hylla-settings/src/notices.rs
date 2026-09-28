//! Which notices each device gets, as one declared `settings` row
//! ([`NOTICES_KEY`]).
//!
//! Shipped as seeded, editable data (`seed/notices.json`), never a compiled
//! table. The desktop sends every notice, so it holds the phone's choices too.
//! Every field is required and every time is above zero: a row missing one is
//! corrupt, never silently completed.

use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`Notices`].
pub const NOTICES_KEY: &str = "notices";

const SEED_NOTICES: &str = include_str!("../seed/notices.json");

/// What one kind of event is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeKind {
    /// A terminal waits for the person: an agent asks for input or approval.
    Attention,
    /// A command ran at least the device's declared time and ended.
    LongCommand,
    /// A board question waits for the developer.
    Question,
}

/// One device's choices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceNotices {
    pub attention: bool,
    pub long_command: bool,
    pub question: bool,
    /// A command that ran at least this long is "long" on this device.
    pub long_command_ms: NonZeroU64,
}

impl DeviceNotices {
    /// Whether this device wants `kind` at all.
    #[must_use]
    pub fn wants(&self, kind: NoticeKind) -> bool {
        match kind {
            NoticeKind::Attention => self.attention,
            NoticeKind::LongCommand => self.long_command,
            NoticeKind::Question => self.question,
        }
    }
}

/// Every device's choices, and when the desktop counts as not in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notices {
    pub desktop: DeviceNotices,
    pub phone: DeviceNotices,
    /// No keyboard or mouse input for this long means the desktop is not in
    /// use, so the phone gets notices. A locked screen counts at once.
    pub away_after_ms: NonZeroU64,
    /// How often the desktop looks for new board questions.
    pub question_poll_ms: NonZeroU64,
}

/// The shipped seed, parsed.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_notices() -> Result<Notices, SettingsError> {
    Ok(serde_json::from_str(SEED_NOTICES)?)
}

impl SettingsDb {
    /// Writes the shipped choices unless they were seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_notices(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_notices()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: NOTICES_KEY.to_owned(),
                params: vec![
                    libsql::Value::Text(NOTICES_KEY.to_owned()),
                    libsql::Value::Text(value),
                    libsql::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared choices; `None` when the row is absent, which a sender
    /// refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a complete
    /// [`Notices`]; driver failures otherwise.
    pub async fn notices(&self) -> Result<Option<Notices>, SettingsError> {
        self.setting_get(NOTICES_KEY)
            .await?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|e| {
                    SettingsError::CorruptRow(format!("settings `{NOTICES_KEY}`: {e}"))
                })
            })
            .transpose()
    }

    /// Declares the choices, replacing any earlier declaration.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn notices_set(&self, notices: &Notices) -> Result<(), SettingsError> {
        self.setting_set(NOTICES_KEY, &serde_json::to_value(notices)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_choices_turn_every_kind_on_for_both_devices() {
        let shipped = shipped_notices().expect("seed parses");
        for kind in [
            NoticeKind::Attention,
            NoticeKind::LongCommand,
            NoticeKind::Question,
        ] {
            assert!(shipped.desktop.wants(kind), "desktop {kind:?}");
            assert!(shipped.phone.wants(kind), "phone {kind:?}");
        }
    }

    #[tokio::test]
    async fn fresh_seed_declares_the_shipped_choices_and_keeps_an_edit_and_a_removal() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.notices().await.expect("read"), None);
        assert_eq!(db.seed_default_notices().await.expect("seed"), 1);
        let shipped = shipped_notices().expect("seed parses");
        assert_eq!(db.notices().await.expect("read"), Some(shipped));

        let edited = Notices {
            phone: DeviceNotices {
                long_command: false,
                ..shipped.phone
            },
            ..shipped
        };
        db.notices_set(&edited).await.expect("edit");
        assert_eq!(db.seed_default_notices().await.expect("reseed"), 0);
        assert_eq!(db.notices().await.expect("read"), Some(edited));

        assert!(db.setting_delete(NOTICES_KEY).await.expect("remove"));
        db.seed_default_notices().await.expect("reseed");
        assert_eq!(db.notices().await.expect("read"), None);
    }

    #[tokio::test]
    async fn a_row_missing_a_field_or_holding_a_zero_time_is_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let shipped = serde_json::to_value(shipped_notices().expect("seed")).expect("json");

        let mut missing = shipped.clone();
        missing["phone"]
            .as_object_mut()
            .expect("an object")
            .remove("question");
        let mut zero = shipped.clone();
        zero["desktop"]["long_command_ms"] = serde_json::json!(0);
        let mut unknown = shipped;
        unknown["sound"] = serde_json::json!(true);

        for (label, row) in [("missing", missing), ("zero", zero), ("unknown", unknown)] {
            db.setting_set(NOTICES_KEY, &row).await.expect("write");
            let err = db.notices().await.expect_err(label);
            assert!(
                matches!(&err, SettingsError::CorruptRow(m) if m.contains(NOTICES_KEY)),
                "{label}: {err:?}"
            );
        }
    }
}
