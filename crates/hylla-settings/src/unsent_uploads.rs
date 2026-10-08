//! Files saved for a send that has not landed yet, by the send's key, and how
//! long one may wait to be linked ([`UNSENT_UPLOAD_KEEP_KEY`]).
//!
//! A marked copy is saved on this computer before the comment that links it
//! is written. A send dropped between the two leaves a file nothing points at.
//! Recording each such file under its send's key lets the send, tried again,
//! reuse the file it already saved, and lets whatever settles the send (it
//! landed, it was discarded, or it waited past the declared keep) remove each
//! file the send did not link. Nothing else is ever removed: only a file this
//! record names was saved for a send.

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`UnsentUploadKeep`].
pub const UNSENT_UPLOAD_KEEP_KEY: &str = "board.unsent_upload_keep";

/// Every send's record is a `settings` row under this prefix and its key.
const RECORD_PREFIX: &str = "board.unsent_upload.";

const SEED_UNSENT_UPLOAD_KEEP: &str = include_str!("../seed/unsent_upload_keep.json");

/// How long a file saved for a send may wait for the send to link it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnsentUploadKeep {
    /// Hours since the send last saved a file. Zero is corrupt: it would
    /// remove a file while its send is still on its way.
    pub hours: NonZeroU32,
}

/// The shipped keep, parsed; a malformed seed is a build defect surfaced as a
/// typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_unsent_upload_keep() -> Result<UnsentUploadKeep, SettingsError> {
    Ok(serde_json::from_str(SEED_UNSENT_UPLOAD_KEEP)?)
}

/// One send's files, saved and not yet settled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsentUpload {
    /// The send's key: the key its comment is written under.
    pub key: String,
    /// Absolute paths of the files saved for it, in the order saved.
    pub paths: Vec<String>,
    /// When the last of them was saved.
    pub saved_at: OffsetDateTime,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    paths: Vec<String>,
}

/// A send key as a record names it: 1 to 64 letters, digits or dashes, the
/// shape of every key a client mints, so no key reaches another row.
#[must_use]
pub fn is_send_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 64
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn check_key(key: &str) -> Result<(), SettingsError> {
    if is_send_key(key) {
        Ok(())
    } else {
        Err(SettingsError::CorruptRow(format!(
            "{key:?} is not a send key: 1 to 64 letters, digits or dashes"
        )))
    }
}

fn record_key(key: &str) -> Result<String, SettingsError> {
    check_key(key)?;
    Ok(format!("{RECORD_PREFIX}{key}"))
}

fn parse_record(row_key: &str, value: serde_json::Value) -> Result<Record, SettingsError> {
    serde_json::from_value(value)
        .map_err(|e| SettingsError::CorruptRow(format!("settings `{row_key}`: {e}")))
}

impl SettingsDb {
    /// Writes the shipped keep unless it was seeded before, so a user's edit
    /// or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_unsent_upload_keep(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_unsent_upload_keep()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: UNSENT_UPLOAD_KEEP_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(UNSENT_UPLOAD_KEEP_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared keep; `None` when the row is absent, which a caller that
    /// must settle a send refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a complete
    /// [`UnsentUploadKeep`] (a zero included); driver failures otherwise.
    pub async fn unsent_upload_keep(&self) -> Result<Option<UnsentUploadKeep>, SettingsError> {
        self.setting_get(UNSENT_UPLOAD_KEEP_KEY)
            .await?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|e| {
                    SettingsError::CorruptRow(format!("settings `{UNSENT_UPLOAD_KEEP_KEY}`: {e}"))
                })
            })
            .transpose()
    }

    /// Declares the keep, replacing any earlier declaration.
    ///
    /// # Errors
    /// Serialization, timestamp, or driver failures.
    pub async fn unsent_upload_keep_set(
        &self,
        keep: &UnsentUploadKeep,
    ) -> Result<(), SettingsError> {
        self.setting_set(UNSENT_UPLOAD_KEEP_KEY, &serde_json::to_value(keep)?)
            .await
    }

    /// Records `path` as saved for the send `key`, before its bytes are
    /// written, so no byte the person sent is on disk without a record that
    /// can remove it.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a malformed key or record; driver
    /// failures.
    pub async fn unsent_upload_record(&self, key: &str, path: &str) -> Result<(), SettingsError> {
        let row_key = record_key(key)?;
        let mut record = match self.setting_get(&row_key).await? {
            Some(entry) => parse_record(&row_key, entry.value)?,
            None => Record::default(),
        };
        if !record.paths.iter().any(|p| p == path) {
            record.paths.push(path.to_owned());
        }
        self.setting_set(&row_key, &serde_json::to_value(&record)?)
            .await
    }

    /// The files saved for the send `key`, or `None` when none are, a key no
    /// record can be under included.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a malformed record; driver failures.
    pub async fn unsent_upload(&self, key: &str) -> Result<Option<UnsentUpload>, SettingsError> {
        let Ok(row_key) = record_key(key) else {
            return Ok(None);
        };
        self.setting_get(&row_key)
            .await?
            .map(|entry| {
                Ok(UnsentUpload {
                    key: key.to_owned(),
                    paths: parse_record(&row_key, entry.value)?.paths,
                    saved_at: entry.updated_at,
                })
            })
            .transpose()
    }

    /// Every send with files saved and not settled, oldest first.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a malformed record; driver failures.
    pub async fn unsent_uploads(&self) -> Result<Vec<UnsentUpload>, SettingsError> {
        let mut out = Vec::new();
        for entry in self.setting_list_prefix(RECORD_PREFIX).await?.items {
            let Some(key) = entry.key.strip_prefix(RECORD_PREFIX) else {
                continue;
            };
            out.push(UnsentUpload {
                key: key.to_owned(),
                paths: parse_record(&entry.key, entry.value)?.paths,
                saved_at: entry.updated_at,
            });
        }
        out.sort_by(|a, b| a.saved_at.cmp(&b.saved_at).then_with(|| a.key.cmp(&b.key)));
        Ok(out)
    }

    /// Every send that, as of `now`, last saved a file at least the declared
    /// keep ago, oldest first; `None` when no keep is declared, which a caller
    /// refuses rather than defaults.
    ///
    /// # Errors
    /// As [`Self::unsent_upload_keep`] and [`Self::unsent_uploads`].
    pub async fn unsent_uploads_past_keep(
        &self,
        now: std::time::SystemTime,
    ) -> Result<Option<Vec<UnsentUpload>>, SettingsError> {
        let Some(keep) = self.unsent_upload_keep().await? else {
            return Ok(None);
        };
        let now = OffsetDateTime::from(now);
        let keep = time::Duration::hours(i64::from(keep.hours.get()));
        Ok(Some(
            self.unsent_uploads()
                .await?
                .into_iter()
                .filter(|unsent| now - unsent.saved_at >= keep)
                .collect(),
        ))
    }

    /// Forgets the send `key`'s record once each file it names is linked or
    /// removed. Returns whether there was one.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a malformed key; driver failures.
    pub async fn unsent_upload_forget(&self, key: &str) -> Result<bool, SettingsError> {
        self.setting_delete(&record_key(key)?).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fresh_seed_declares_the_shipped_keep_and_reseed_keeps_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.unsent_upload_keep().await.expect("read"), None);
        assert_eq!(db.seed_default_unsent_upload_keep().await.expect("seed"), 1);
        assert_eq!(
            db.unsent_upload_keep().await.expect("read"),
            Some(shipped_unsent_upload_keep().expect("seed parses"))
        );
        let edited = UnsentUploadKeep {
            hours: NonZeroU32::new(2).expect("non-zero"),
        };
        db.unsent_upload_keep_set(&edited).await.expect("edit");
        db.seed_default_unsent_upload_keep().await.expect("reseed");
        assert_eq!(db.unsent_upload_keep().await.expect("read"), Some(edited));
    }

    #[tokio::test]
    async fn a_zero_keep_is_corrupt_never_defaulted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(UNSENT_UPLOAD_KEEP_KEY, &serde_json::json!({"hours": 0}))
            .await
            .expect("write");
        let err = db.unsent_upload_keep().await.expect_err("zero keep");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "{err:?}");
    }

    /// Each send's files are kept apart, once each, in the order saved, and a
    /// forgotten send is gone from the list.
    #[tokio::test]
    async fn a_send_s_files_are_recorded_listed_and_forgotten() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let a = "0f1e2d3c-4b5a-4968-8776-655443322110";
        let b = "11111111-2222-4333-8444-555555555555";
        db.unsent_upload_record(a, "/p/shot-markup.png")
            .await
            .expect("a1");
        db.unsent_upload_record(a, "/p/page-markup.pdf")
            .await
            .expect("a2");
        db.unsent_upload_record(a, "/p/shot-markup.png")
            .await
            .expect("again");
        db.unsent_upload_record(b, "/p/other-markup.png")
            .await
            .expect("b");
        assert_eq!(
            db.unsent_upload(a).await.expect("read").expect("a").paths,
            ["/p/shot-markup.png", "/p/page-markup.pdf"]
        );
        let all = db.unsent_uploads().await.expect("list");
        let mut keys: Vec<&str> = all.iter().map(|u| u.key.as_str()).collect();
        keys.sort_unstable();
        assert_eq!(keys, [a, b]);
        assert!(db.unsent_upload_forget(a).await.expect("forget"));
        assert!(!db.unsent_upload_forget(a).await.expect("twice"));
        assert_eq!(db.unsent_upload(a).await.expect("read"), None);
        assert_eq!(db.unsent_uploads().await.expect("list").len(), 1);
    }

    /// A send is past the keep only once the declared hours have gone by
    /// since it last saved a file, and nothing is judged without a keep.
    #[tokio::test]
    async fn only_a_send_waiting_the_whole_keep_is_past_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let key = "0f1e2d3c-4b5a-4968-8776-655443322110";
        db.unsent_upload_record(key, "/p/x").await.expect("record");
        let now = std::time::SystemTime::now();
        assert_eq!(db.unsent_uploads_past_keep(now).await.expect("read"), None);
        db.seed_default_unsent_upload_keep().await.expect("seed");
        let hours = |h: u64| std::time::Duration::from_secs(h * 3600);
        assert!(
            db.unsent_uploads_past_keep(now + hours(23))
                .await
                .expect("read")
                .expect("declared")
                .is_empty()
        );
        let past = db
            .unsent_uploads_past_keep(now + hours(25))
            .await
            .expect("read")
            .expect("declared");
        assert_eq!(
            past.iter().map(|u| u.key.as_str()).collect::<Vec<_>>(),
            [key]
        );
    }

    /// A key that could name another row is refused, never written.
    #[tokio::test]
    async fn a_key_that_is_not_a_send_key_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for key in ["", "a.b", "../x", "x y", &"a".repeat(65)] {
            assert!(
                matches!(
                    db.unsent_upload_record(key, "/p/x").await,
                    Err(SettingsError::CorruptRow(_))
                ),
                "{key:?}"
            );
        }
        assert!(db.unsent_uploads().await.expect("list").is_empty());
        assert_eq!(db.unsent_upload("a.b").await.expect("read"), None);
    }
}
