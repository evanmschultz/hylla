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

/// The separate preference preserves existing notice delivery declarations.
pub const NOTICE_READ_SYNC_KEY: &str = "notices.read_sync";

/// Whether opening an item clears its unread state on the user's other devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoticeReadSync {
    pub sync: bool,
}

/// The editable shipped preference, never a missing-row fallback.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped declaration is malformed.
pub fn shipped_notice_read_sync() -> Result<NoticeReadSync, SettingsError> {
    Ok(serde_json::from_str(include_str!(
        "../seed/notice_read_sync.json"
    ))?)
}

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

/// The shipped choices as a `settings` row stores them: the one body both the
/// fresh-install seed and the upgrade step write.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub(crate) fn shipped_notices_text() -> Result<String, SettingsError> {
    Ok(serde_json::to_string(&shipped_notices()?)?)
}

impl SettingsDb {
    /// Writes the shipped choices unless they were seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_notices(&self) -> Result<usize, SettingsError> {
        let value = shipped_notices_text()?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![
                SeedRow {
                    key: NOTICES_KEY.to_owned(),
                    params: vec![
                        crate::db::Value::Text(NOTICES_KEY.to_owned()),
                        crate::db::Value::Text(value),
                        crate::db::Value::Text(now.clone()),
                    ],
                },
                SeedRow {
                    key: NOTICE_READ_SYNC_KEY.to_owned(),
                    params: vec![
                        crate::db::Value::Text(NOTICE_READ_SYNC_KEY.to_owned()),
                        crate::db::Value::Text(
                            serde_json::to_string(&shipped_notice_read_sync()?)?,
                        ),
                        crate::db::Value::Text(now.clone()),
                    ],
                },
            ],
            &now,
        )
        .await
    }

    /// The read preference; absence stays explicit for the caller to report.
    ///
    /// # Errors
    /// A malformed declaration or database failure.
    pub async fn notice_read_sync(&self) -> Result<Option<NoticeReadSync>, SettingsError> {
        self.setting_get(NOTICE_READ_SYNC_KEY)
            .await?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|error| {
                    SettingsError::CorruptRow(format!("settings `{NOTICE_READ_SYNC_KEY}`: {error}"))
                })
            })
            .transpose()
    }

    /// Stores a complete read preference.
    ///
    /// # Errors
    /// Serialization or database failure.
    pub async fn notice_read_sync_set(
        &self,
        declared: &NoticeReadSync,
    ) -> Result<(), SettingsError> {
        self.setting_set(NOTICE_READ_SYNC_KEY, &serde_json::to_value(declared)?)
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
        assert_eq!(db.seed_default_notices().await.expect("seed"), 2);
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

    /// A real `settings.db` file stamped just before the notices step, as an
    /// older build left it: `seeded` records a notices seed, `row` is what the
    /// `settings` table then holds under the key.
    async fn file_before_the_notices_step(
        seeded: bool,
        row: Option<&Notices>,
    ) -> (tempfile::TempDir, camino::Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf-8 path");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        if seeded {
            db.seed_default_notices().await.expect("seed");
        }
        match row {
            Some(row) => db.notices_set(row).await.expect("the old row"),
            None => {
                db.setting_delete(NOTICES_KEY).await.expect("no row");
            }
        }
        db.conn()
            .execute_batch(&format!(
                "PRAGMA user_version = {}",
                crate::migrate::NOTICES_STEP - 1
            ))
            .await
            .expect("the file predates the step");
        (dir, path)
    }

    /// The notices row's stored text and stamp, exactly as on disk.
    async fn stored_row(conn: &crate::db::Connection) -> Option<(String, String)> {
        let mut rows = conn
            .query(
                "SELECT value, updated_at FROM settings WHERE key = ?1",
                [NOTICES_KEY],
            )
            .await
            .expect("query");
        rows.next().map(|r| {
            (
                r.get::<String>(0).expect("text"),
                r.get::<String>(1).expect("stamp"),
            )
        })
    }

    /// The notices row's stored text, exactly as on disk.
    async fn stored_text(db: &SettingsDb) -> Option<String> {
        stored_row(db.conn()).await.map(|(text, _)| text)
    }

    /// An install from before the step holding no notices row, with or without
    /// a seed record, opens holding the shipped choices, so a question push
    /// from it is sent rather than refused. A removal after the step stays.
    #[tokio::test]
    async fn an_older_file_without_a_notices_row_opens_holding_the_shipped_choices() {
        let shipped = shipped_notices().expect("seed parses");
        for seeded in [false, true] {
            let (_dir, path) = file_before_the_notices_step(seeded, None).await;

            let db = SettingsDb::open(&path).await.expect("reopen migrates");
            assert_eq!(
                db.notices().await.expect("read"),
                Some(shipped),
                "seeded before: {seeded}"
            );
            assert!(shipped.phone.question, "phone questions are on");

            assert!(db.setting_delete(NOTICES_KEY).await.expect("remove"));
            drop(db);
            let db = SettingsDb::open(&path).await.expect("reopen");
            db.seed_default_notices().await.expect("host seed");
            assert_eq!(
                db.notices().await.expect("read"),
                if seeded { None } else { Some(shipped) },
                "the step runs once; only the seed record decides after it (seeded before: {seeded})"
            );
        }
    }

    /// A row the user changed before the step is kept byte for byte, stamp
    /// included.
    #[tokio::test]
    async fn an_older_file_keeps_the_users_notices_row() {
        let shipped = shipped_notices().expect("seed parses");
        let edited = Notices {
            phone: DeviceNotices {
                question: false,
                ..shipped.phone
            },
            ..shipped
        };
        let (_dir, path) = file_before_the_notices_step(true, Some(&edited)).await;
        let before = {
            let raw = crate::db::Connection::open(path.as_std_path())
                .await
                .expect("open");
            stored_row(&raw).await.expect("the user's row")
        };

        let db = SettingsDb::open(&path).await.expect("reopen migrates");

        assert_eq!(db.notices().await.expect("read"), Some(edited));
        assert_eq!(
            stored_row(db.conn()).await,
            Some(before),
            "the step never rewrites a row that is there"
        );
    }

    /// A fresh install and an upgraded one hold the same body: the one shipped
    /// seed, written by the host seed on the first and the step on the second.
    #[tokio::test]
    async fn a_fresh_file_and_an_upgraded_one_hold_the_same_shipped_choices() {
        let (_dir, path) = file_before_the_notices_step(false, None).await;
        let upgraded = SettingsDb::open(&path).await.expect("reopen migrates");

        let fresh_dir = tempfile::tempdir().expect("tempdir");
        let fresh_path = camino::Utf8PathBuf::from_path_buf(fresh_dir.path().join("settings.db"))
            .expect("utf-8 path");
        let fresh = SettingsDb::open(&fresh_path).await.expect("open fresh");
        assert_eq!(
            fresh.notices().await.expect("read"),
            None,
            "a fresh file waits for the host seed"
        );
        assert_eq!(fresh.seed_default_notices().await.expect("host seed"), 2);

        let fresh_text = stored_text(&fresh).await.expect("fresh row");
        assert_eq!(stored_text(&upgraded).await, Some(fresh_text.clone()));
        assert_eq!(
            fresh_text,
            shipped_notices_text().expect("seed parses"),
            "both are the shipped seed"
        );
        assert_eq!(
            upgraded.seed_default_notices().await.expect("host seed"),
            1,
            "the host seed keeps the delivery row and adds the separate read preference"
        );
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
