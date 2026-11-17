//! Provider endpoint rows: one `providers.<provider_id>` settings row per
//! endpoint, holding a [`ProviderSetting`].
//!
//! Every surface that lists, writes or deletes a provider endpoint calls these,
//! so a row has one set of rules whichever client wrote it.
//!
//! SECRETS: `key_env_var` is a variable NAME. [`ProviderSetting::validate`]
//! screens it before any write, so a pasted key VALUE is refused with nothing
//! stored, and the refusal names the provider and the rule, never the text.

use hylla_config::{ConfigError, ProviderSetting};
use time::OffsetDateTime;

use crate::{SettingsDb, SettingsError, provider_setting_key, strip_provider_setting_prefix};

/// One stored provider endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderEntry {
    /// The `providers.<provider_id>` keypath segment.
    pub provider_id: String,
    /// The stored endpoint.
    pub setting: ProviderSetting,
    /// Last-write time (UTC).
    pub updated_at: OffsetDateTime,
}

/// Why a provider endpoint could not be read or written. Each variant keeps
/// its parts apart so a client can word its own status and message.
#[derive(Debug, thiserror::Error)]
pub enum ProviderSettingError {
    /// The setting failed [`ProviderSetting::validate`]; nothing was written.
    #[error(transparent)]
    Invalid(ConfigError),
    /// The validated setting did not serialize; nothing was written.
    #[error("serialize provider setting: {0}")]
    Serialize(#[source] serde_json::Error),
    /// A create-only write found a row already under this id.
    #[error("provider setting for provider_id {provider_id:?} already exists")]
    AlreadyExists {
        /// The id the caller asked to create.
        provider_id: String,
    },
    /// A stored row does not read as a [`ProviderSetting`]. Loud, never skipped.
    #[error("provider setting {key:?}: {source}")]
    CorruptRow {
        /// The full settings key of the row.
        key: String,
        /// Why the row did not deserialize.
        source: serde_json::Error,
    },
    /// The settings store failed.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

impl SettingsDb {
    /// Every stored provider endpoint, fully drained, in key order.
    ///
    /// # Errors
    /// [`ProviderSettingError::CorruptRow`] on the first row that does not
    /// deserialize; [`ProviderSettingError::Settings`] when the read fails.
    pub async fn provider_list(&self) -> Result<Vec<ProviderEntry>, ProviderSettingError> {
        let listing = self.setting_list(None).await?;
        let mut out = Vec::new();
        for entry in listing.items {
            let Some(provider_id) = strip_provider_setting_prefix(&entry.key) else {
                continue;
            };
            let setting = decode(&entry.key, entry.value)?;
            out.push(ProviderEntry {
                provider_id: provider_id.to_owned(),
                setting,
                updated_at: entry.updated_at,
            });
        }
        Ok(out)
    }

    /// Stores `setting` under `provider_id`. It is validated before any write.
    /// With `create_only` the insert is atomic and an existing row is kept;
    /// otherwise the row is replaced.
    ///
    /// # Errors
    /// [`ProviderSettingError::Invalid`] or [`ProviderSettingError::Serialize`]
    /// with nothing written; [`ProviderSettingError::AlreadyExists`] when
    /// `create_only` meets an existing row; [`ProviderSettingError::Settings`]
    /// when the write fails.
    pub async fn provider_set(
        &self,
        provider_id: &str,
        setting: &ProviderSetting,
        create_only: bool,
    ) -> Result<(), ProviderSettingError> {
        setting
            .validate(provider_id)
            .map_err(ProviderSettingError::Invalid)?;
        let value = serde_json::to_value(setting).map_err(ProviderSettingError::Serialize)?;
        let key = provider_setting_key(provider_id);
        if create_only {
            if !self.setting_create(&key, &value).await? {
                return Err(ProviderSettingError::AlreadyExists {
                    provider_id: provider_id.to_owned(),
                });
            }
        } else {
            self.setting_set(&key, &value).await?;
        }
        Ok(())
    }

    /// Deletes the endpoint for `provider_id`; `true` when a row was removed.
    ///
    /// # Errors
    /// [`SettingsError`] when the delete fails.
    pub async fn provider_delete(&self, provider_id: &str) -> Result<bool, SettingsError> {
        self.setting_delete(&provider_setting_key(provider_id))
            .await
    }
}

fn decode(key: &str, value: serde_json::Value) -> Result<ProviderSetting, ProviderSettingError> {
    serde_json::from_value(value).map_err(|source| ProviderSettingError::CorruptRow {
        key: key.to_owned(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn openrouter() -> ProviderSetting {
        ProviderSetting {
            base_url: "https://openrouter.ai/api/v1".into(),
            auth_mode: "api_key".into(),
            key_env_var: Some("OPENROUTER_API_KEY".into()),
            timeout_ms: 30_000,
            connect_timeout_ms: 5_000,
            response_format: None,
            request_extra: None,
        }
    }

    /// The stored setting for `provider_id`, read back through the list.
    async fn stored(db: &SettingsDb, provider_id: &str) -> Option<ProviderSetting> {
        let listed = db.provider_list().await.expect("list");
        listed
            .into_iter()
            .find(|entry| entry.provider_id == provider_id)
            .map(|entry| entry.setting)
    }

    #[tokio::test]
    async fn set_then_list_reads_the_row_back() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.provider_set("openrouter", &openrouter(), false)
            .await
            .expect("set");

        let listed = db.provider_list().await.expect("list");
        assert_eq!(listed.len(), 1, "got {listed:?}");
        assert_eq!(listed[0].provider_id, "openrouter");
        assert_eq!(listed[0].setting, openrouter());
        assert_eq!(stored(&db, "absent").await, None);
    }

    #[tokio::test]
    async fn create_only_keeps_an_existing_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.provider_set("openrouter", &openrouter(), true)
            .await
            .expect("first create");

        let mut other = openrouter();
        other.timeout_ms = 1_000;
        let err = db
            .provider_set("openrouter", &other, true)
            .await
            .expect_err("a second create must fail");
        assert!(
            matches!(
                &err,
                ProviderSettingError::AlreadyExists { provider_id }
                    if provider_id == "openrouter"
            ),
            "got {err:?}"
        );
        assert_eq!(
            stored(&db, "openrouter").await,
            Some(openrouter()),
            "the first row is kept"
        );

        db.provider_set("openrouter", &other, false)
            .await
            .expect("an upsert replaces");
        assert_eq!(stored(&db, "openrouter").await, Some(other));
    }

    #[tokio::test]
    async fn delete_says_whether_a_row_was_removed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let removed = db.provider_delete("openrouter").await;
        assert!(!removed.expect("delete absent"));

        db.provider_set("openrouter", &openrouter(), false)
            .await
            .expect("set");
        assert!(db.provider_delete("openrouter").await.expect("delete"));
        assert_eq!(stored(&db, "openrouter").await, None);
    }

    #[tokio::test]
    async fn a_corrupt_row_fails_loud_naming_its_key() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.provider_set("good", &openrouter(), false)
            .await
            .expect("set");
        db.setting_set(
            &provider_setting_key("broken"),
            &serde_json::json!({"base_url": 3}),
        )
        .await
        .expect("plant a corrupt row");

        let err = db.provider_list().await.expect_err("list must fail loud");
        assert!(
            matches!(
                &err,
                ProviderSettingError::CorruptRow { key, .. } if key == "providers.broken"
            ),
            "got {err:?}"
        );
    }

    #[tokio::test]
    async fn a_pasted_key_value_is_refused_without_echoing_it() {
        const PASTE: &str = "sk-or-v1-9f3c2b7a41de8c05b6a29d7e4f10c83b";
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.provider_set("openrouter", &openrouter(), false)
            .await
            .expect("positive control: a NAME is stored");

        let mut pasted = openrouter();
        pasted.key_env_var = Some(PASTE.into());
        let err = db
            .provider_set("openrouter", &pasted, false)
            .await
            .expect_err("a pasted VALUE must be refused");
        assert!(
            matches!(err, ProviderSettingError::Invalid(_)),
            "got {err:?}"
        );
        let message = err.to_string();
        assert!(
            !message.contains(PASTE) && !message.contains("9f3c2b7a"),
            "the refusal rendered the paste: {message}"
        );

        let kept = stored(&db, "openrouter").await.expect("row");
        assert_eq!(
            kept.key_env_var.as_deref(),
            Some("OPENROUTER_API_KEY"),
            "a refused write leaves the stored NAME"
        );
    }
}
