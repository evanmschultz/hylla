//! The `settings` key/value repo: arbitrary JSON values keyed by string.
//!
//! Unlike prompts (fail-loud on miss), a settings lookup miss is a legitimate
//! `Ok(None)` — a key not yet set has no wrong-default hazard; callers layer
//! their own defaults via `hylla-config`'s cascade, not a fabricated row here.

use libsql::{Row, Value};
use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::util::{self, Listing};
use crate::{SettingsDb, SettingsError};

/// One row of the `settings` table.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingEntry {
    /// Primary key.
    pub key: String,
    /// Arbitrary JSON value (DB-gated `CHECK(json_valid)`).
    pub value: Json,
    /// Last-write time (UTC), set by the repo on every `set`.
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Creates `key = value` only when the key is absent.
    ///
    /// The insert and collision decision are one atomic SQL statement, so
    /// concurrent creators cannot overwrite each other. Returns `true` for
    /// the creator that inserted the row and `false` for an existing key.
    ///
    /// # Errors
    /// JSON serialization, timestamp formatting, or driver failures.
    pub async fn setting_create(&self, key: &str, value: &Json) -> Result<bool, SettingsError> {
        let value_text = serde_json::to_string(value)?;
        let now = util::now_rfc3339()?;
        let affected = self
            .conn()
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO NOTHING",
                [
                    Value::Text(key.to_string()),
                    Value::Text(value_text),
                    Value::Text(now),
                ],
            )
            .await?;
        Ok(affected > 0)
    }

    /// Upserts `key = value`, stamping `updated_at = now()`.
    ///
    /// # Errors
    /// JSON serialization, timestamp formatting, or driver failures.
    pub async fn setting_set(&self, key: &str, value: &Json) -> Result<(), SettingsError> {
        let value_text = serde_json::to_string(value)?;
        let now = util::now_rfc3339()?;
        self.conn()
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                [
                    Value::Text(key.to_string()),
                    Value::Text(value_text),
                    Value::Text(now),
                ],
            )
            .await?;
        Ok(())
    }

    /// Fetches one setting; a miss is `Ok(None)` (not an error — settings are
    /// optional, callers layer defaults elsewhere).
    ///
    /// # Errors
    /// JSON/timestamp reconstruction or driver failures.
    pub async fn setting_get(&self, key: &str) -> Result<Option<SettingEntry>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT key, value, updated_at FROM settings WHERE key = ?1",
                [Value::Text(key.to_string())],
            )
            .await?;
        match rows.next().await? {
            Some(row) => Ok(Some(row_to_setting(&row)?)),
            None => Ok(None),
        }
    }

    /// Deletes a setting; returns `true` if a row was removed.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn setting_delete(&self, key: &str) -> Result<bool, SettingsError> {
        let affected = self
            .conn()
            .execute(
                "DELETE FROM settings WHERE key = ?1",
                [Value::Text(key.to_string())],
            )
            .await?;
        Ok(affected > 0)
    }

    /// Lists all settings ordered by key.
    ///
    /// `limit = None` drains every row (`truncated = false`); an explicit
    /// `limit` truncates and reports it (SPEC §1.1.22).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn setting_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<SettingEntry>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT key, value, updated_at FROM settings ORDER BY key",
            limit,
            row_to_setting,
        )
        .await
    }
}

/// Reconstructs a [`SettingEntry`] from a `(key, value, updated_at)` row.
fn row_to_setting(row: &Row) -> Result<SettingEntry, SettingsError> {
    let key: String = row.get(0)?;
    let value_text: String = row.get(1)?;
    let updated_at: String = row.get(2)?;
    Ok(SettingEntry {
        key,
        value: serde_json::from_str(&value_text)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;
    use tokio::sync::Barrier;

    fn settings_path(dir: &tempfile::TempDir) -> camino::Utf8PathBuf {
        camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path")
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn simultaneous_creates_have_one_exact_durable_winner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = settings_path(&dir);
        let first = SettingsDb::open(&path).await.expect("open first");
        let second = SettingsDb::open(&path).await.expect("open second");
        let barrier = Arc::new(Barrier::new(2));

        let first_barrier = Arc::clone(&barrier);
        let first_task = tokio::spawn(async move {
            first_barrier.wait().await;
            let value = json!({"creator": "first"});
            let inserted = first
                .setting_create("shared", &value)
                .await
                .expect("first create");
            (inserted, value)
        });
        let second_task = tokio::spawn(async move {
            barrier.wait().await;
            let value = json!({"creator": "second"});
            let inserted = second
                .setting_create("shared", &value)
                .await
                .expect("second create");
            (inserted, value)
        });

        let (first_result, second_result) =
            tokio::try_join!(first_task, second_task).expect("join creators");
        assert_ne!(
            first_result.0, second_result.0,
            "exactly one creator must insert"
        );
        let winner_value = if first_result.0 {
            first_result.1
        } else {
            second_result.1
        };

        let reopened = SettingsDb::open(&path).await.expect("reopen");
        let stored = reopened
            .setting_get("shared")
            .await
            .expect("get winner")
            .expect("winner row");
        assert_eq!(stored.value, winner_value);
        assert_eq!(
            reopened.setting_list(None).await.expect("list").items.len(),
            1
        );
    }

    #[tokio::test]
    async fn create_collision_preserves_preexisting_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = settings_path(&dir);
        let db = SettingsDb::open(&path).await.expect("open");
        assert!(
            db.setting_create("existing", &json!({"owner": "original"}))
                .await
                .expect("seed")
        );
        let before = db
            .setting_get("existing")
            .await
            .expect("get before")
            .expect("existing row");

        assert!(
            !db.setting_create("existing", &json!({"owner": "challenger"}))
                .await
                .expect("colliding create")
        );
        assert_eq!(
            db.setting_get("existing").await.expect("get after"),
            Some(before)
        );
    }

    #[tokio::test]
    async fn set_get_roundtrip_and_upsert() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = settings_path(&dir);
        let db = SettingsDb::open(&path).await.expect("open");
        let v = json!({ "theme": "dark", "n": 3 });
        db.setting_set("ui", &v).await.expect("set");
        let got = db.setting_get("ui").await.expect("get").expect("some");
        assert_eq!(got.value, v);

        // Upsert overwrites value, no dup row.
        let v2 = json!({ "theme": "light" });
        db.setting_set("ui", &v2).await.expect("re-set");
        let got2 = db.setting_get("ui").await.expect("get").expect("some");
        assert_eq!(got2.value, v2);
        assert_eq!(db.setting_list(None).await.expect("list").items.len(), 1);
    }

    #[tokio::test]
    async fn get_miss_is_none() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.setting_get("absent").await.expect("get").is_none());
    }

    #[tokio::test]
    async fn delete_reports_removal() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set("k", &json!(1)).await.expect("set");
        assert!(db.setting_delete("k").await.expect("del"));
        assert!(!db.setting_delete("k").await.expect("del2"));
    }

    /// Acceptance (g): limit-less list drains fully; explicit limit truncates
    /// and flags it.
    #[tokio::test]
    async fn list_drain_vs_limit_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for i in 0..5 {
            db.setting_set(&format!("k{i}"), &json!(i))
                .await
                .expect("set");
        }
        let all = db.setting_list(None).await.expect("list all");
        assert_eq!(all.items.len(), 5);
        assert!(!all.truncated);

        let capped = db.setting_list(Some(2)).await.expect("list capped");
        assert_eq!(capped.items.len(), 2);
        assert!(capped.truncated);

        // Limit exactly == row count: no truncation.
        let exact = db.setting_list(Some(5)).await.expect("list exact");
        assert_eq!(exact.items.len(), 5);
        assert!(!exact.truncated);
    }

    /// The DB `CHECK(json_valid(value))` rejects a raw non-JSON value.
    #[tokio::test]
    async fn invalid_json_value_rejected_by_check() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let err = db
            .conn()
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('bad', 'not json', 'now')",
                (),
            )
            .await;
        assert!(err.is_err(), "CHECK(json_valid) must reject non-JSON");
    }
}
