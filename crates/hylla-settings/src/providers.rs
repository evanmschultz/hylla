//! Provider endpoint rows: one `providers.<provider_id>` settings row per
//! endpoint, holding a [`ProviderSetting`].
//!
//! Every surface that lists, writes or deletes a provider endpoint calls these,
//! so a row has one set of rules whichever client wrote it.
//!
//! SECRETS: `key_env_var` is a variable NAME. [`ProviderSetting::validate`]
//! screens it before any write, so a pasted key VALUE is refused with nothing
//! stored, and the refusal names the provider and the rule, never the text.
//!
//! Listing screens every stored row as a write does. Each field a screen
//! refuses is withheld, so a stored key never reaches a client.

use hylla_config::{ConfigError, EnvVarName, ProviderRef, ProviderSetting};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{SettingsDb, SettingsError, provider_setting_key, strip_provider_setting_prefix};

/// One stored provider endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderEntry {
    /// The `providers.<provider_id>` keypath segment.
    pub provider_id: String,
    /// The stored endpoint, less any field named in [`Self::fault`].
    pub setting: ProviderSetting,
    /// Last-write time (UTC).
    pub updated_at: OffsetDateTime,
    /// Set when a stored field fails the screens a write applies.
    pub fault: Option<ProviderRowFault>,
}

/// Why a stored row is listed with fields withheld.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderRowFault {
    /// Each refusal, joined by `; `. It names the provider and the rule, never
    /// a stored value.
    pub reason: String,
    /// The withheld fields: `base_url` and `auth_mode` are listed empty, the
    /// others absent.
    pub withheld: Vec<String>,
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
    /// Each row is screened as a write would screen it. A row that fails is
    /// still listed, with a [`ProviderRowFault`] and without the fields the
    /// screens refused, so one bad row never hides the others.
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
            let mut setting = decode(&entry.key, entry.value)?;
            let fault = withhold_refused_fields(provider_id, &mut setting);
            out.push(ProviderEntry {
                provider_id: provider_id.to_owned(),
                setting,
                updated_at: entry.updated_at,
                fault,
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

/// The text fields a pasted key can sit in. Each is judged alone by the rule a
/// write applies to it; the timeouts are numbers and hold no key.
const SCREENED_FIELDS: [&str; 5] = [
    "base_url",
    "auth_mode",
    "key_env_var",
    "response_format",
    "request_extra",
];

/// Applies the write screens to each text field of a stored row and withholds
/// every field they refuse. An id the screens cannot read withholds them all.
fn withhold_refused_fields(
    provider_id: &str,
    setting: &mut ProviderSetting,
) -> Option<ProviderRowFault> {
    let mut reasons = Vec::new();
    let mut withheld = Vec::new();
    match ProviderRef::parse(provider_id) {
        Err(err) => {
            reasons.push(err.to_string());
            withheld.extend(SCREENED_FIELDS.map(str::to_owned));
        }
        Ok(provider) => {
            let mut judge = |field: &str, verdict: Result<(), ConfigError>| {
                if let Err(err) = verdict {
                    reasons.push(err.to_string());
                    withheld.push(field.to_owned());
                }
            };
            let base_url = probe(|p| p.base_url.clone_from(&setting.base_url));
            judge("base_url", base_url.validate(provider_id));
            // An auth mode is judged without its key NAME, so only an unknown
            // mode is refused here.
            let auth_mode = probe(|p| p.auth_mode.clone_from(&setting.auth_mode));
            let verdict = match auth_mode.validate(provider_id) {
                Err(err @ ConfigError::UnsupportedProviderAuthMode { .. }) => Err(err),
                _ => Ok(()),
            };
            judge("auth_mode", verdict);
            if let Some(name) = &setting.key_env_var {
                let verdict = EnvVarName::parse(provider.as_str(), name.clone());
                judge("key_env_var", verdict.map(drop));
            }
            let format = probe(|p| p.response_format.clone_from(&setting.response_format));
            judge("response_format", format.validate(provider_id));
            let extra = probe(|p| p.request_extra.clone_from(&setting.request_extra));
            judge("request_extra", extra.validate(provider_id));
        }
    }
    for field in &withheld {
        match field.as_str() {
            "base_url" => setting.base_url = String::new(),
            "auth_mode" => setting.auth_mode = String::new(),
            "key_env_var" => setting.key_env_var = None,
            "response_format" => setting.response_format = None,
            _ => setting.request_extra = None,
        }
    }
    (!withheld.is_empty()).then(|| ProviderRowFault {
        reason: reasons.join("; "),
        withheld,
    })
}

/// A setting that passes [`ProviderSetting::validate`] after `copy` sets one
/// stored field into it, so the write rule judges that field alone.
fn probe(copy: impl FnOnce(&mut ProviderSetting)) -> ProviderSetting {
    let mut probe = ProviderSetting {
        base_url: "http://localhost".to_owned(),
        auth_mode: "none".to_owned(),
        key_env_var: None,
        timeout_ms: 1,
        connect_timeout_ms: 1,
        response_format: None,
        request_extra: None,
    };
    copy(&mut probe);
    probe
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

    const OLD_PASTE: &str = "sk-or-v1-4c7e1a9b02fd6e83a5c91b7d0e2f48a6";

    /// Plants a row as a store from before the screens would hold it: straight
    /// into the settings table, past [`SettingsDb::provider_set`].
    async fn plant_old_row(db: &SettingsDb, provider_id: &str, setting: &ProviderSetting) {
        db.setting_set(
            &provider_setting_key(provider_id),
            &serde_json::to_value(setting).expect("serialize"),
        )
        .await
        .expect("plant an old row");
    }

    fn with_key_in_request_extra() -> ProviderSetting {
        let mut old = openrouter();
        old.request_extra = Some(format!(
            r#"{{"provider":{{"order":["a"]}},"headers":{{"x":"{OLD_PASTE}"}}}}"#
        ));
        old
    }

    #[tokio::test]
    async fn an_old_row_with_a_key_in_request_extra_lists_with_a_fault_and_no_key() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let old = with_key_in_request_extra();
        assert!(
            old.validate("openrouter").is_err(),
            "control: a write would refuse this row"
        );
        plant_old_row(&db, "openrouter", &old).await;

        let listed = db.provider_list().await.expect("list");
        assert_eq!(listed.len(), 1, "got {listed:?}");
        let entry = &listed[0];
        assert_eq!(entry.provider_id, "openrouter");
        assert_eq!(entry.setting.request_extra, None);
        let fault = entry.fault.as_ref().expect("a fault");
        assert_eq!(fault.withheld, vec!["request_extra".to_owned()]);
        assert!(
            fault.reason.contains("openrouter") && fault.reason.contains("sk-"),
            "the fault names the provider and the rule: {}",
            fault.reason
        );
        let mut clean = old;
        clean.request_extra = None;
        assert_eq!(entry.setting, clean, "the other fields are kept");

        let debug = format!("{listed:?}");
        let setting_json = serde_json::to_string(&entry.setting).expect("serialize setting");
        let fault_json = serde_json::to_string(fault).expect("serialize fault");
        for (form, text) in [
            ("debug", &debug),
            ("setting json", &setting_json),
            ("fault json", &fault_json),
        ] {
            assert!(
                !text.contains(OLD_PASTE) && !text.contains("4c7e1a9b"),
                "the {form} form carries the key: {text}"
            );
        }
    }

    #[tokio::test]
    async fn an_old_row_with_a_key_in_response_format_lists_with_a_fault_and_no_key() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut old = openrouter();
        old.response_format = Some(format!(
            r#"{{"type":"json_object","api_key":"{OLD_PASTE}"}}"#
        ));
        assert!(
            old.validate("openrouter").is_err(),
            "control: a write would refuse this row"
        );
        plant_old_row(&db, "openrouter", &old).await;

        let listed = db.provider_list().await.expect("list");
        assert_eq!(listed.len(), 1, "got {listed:?}");
        let entry = &listed[0];
        assert_eq!(entry.setting.response_format, None);
        let fault = entry.fault.as_ref().expect("a fault");
        assert_eq!(fault.withheld, vec!["response_format".to_owned()]);
        assert!(
            fault.reason.contains("openrouter") && fault.reason.contains("response_format"),
            "the fault names the provider and the field: {}",
            fault.reason
        );
        let mut clean = old;
        clean.response_format = None;
        assert_eq!(entry.setting, clean, "the other fields are kept");
        assert_no_paste(&listed);
    }

    /// Fails when any listed form carries the planted key.
    fn assert_no_paste(listed: &[ProviderEntry]) {
        let mut forms = vec![("debug".to_owned(), format!("{listed:?}"))];
        for entry in listed {
            forms.push((
                format!("{} setting json", entry.provider_id),
                serde_json::to_string(&entry.setting).expect("serialize setting"),
            ));
            forms.push((
                format!("{} fault json", entry.provider_id),
                serde_json::to_string(&entry.fault).expect("serialize fault"),
            ));
        }
        for (form, text) in forms {
            assert!(
                !text.contains(OLD_PASTE) && !text.contains("4c7e1a9b"),
                "the {form} form carries the key: {text}"
            );
        }
    }

    #[tokio::test]
    async fn each_screened_field_holding_a_key_is_withheld_alone() {
        type Plant = fn(&mut ProviderSetting);
        let cases: [(&str, Plant); 5] = [
            ("base_url", |s| {
                s.base_url = format!("https://{OLD_PASTE}@openrouter.ai/api/v1");
            }),
            ("auth_mode", |s| s.auth_mode = OLD_PASTE.to_owned()),
            ("key_env_var", |s| {
                s.key_env_var = Some(OLD_PASTE.to_owned())
            }),
            ("response_format", |s| {
                s.response_format = Some(format!("\"{OLD_PASTE}\""));
            }),
            ("request_extra", |s| {
                s.request_extra = Some(format!("Authorization: Bearer {OLD_PASTE}"));
            }),
        ];
        for (field, plant) in cases {
            let db = SettingsDb::open_in_memory().await.expect("open");
            let mut old = openrouter();
            plant(&mut old);
            assert!(
                old.validate("openrouter").is_err(),
                "control: a write would refuse {field}"
            );
            plant_old_row(&db, "openrouter", &old).await;

            let listed = db.provider_list().await.expect("list");
            assert_eq!(listed.len(), 1, "got {listed:?}");
            let fault = listed[0].fault.as_ref().expect("a fault");
            assert_eq!(fault.withheld, vec![field.to_owned()], "{field}");
            assert!(fault.reason.contains("openrouter"), "{}", fault.reason);
            assert_no_paste(&listed);
        }
    }

    #[tokio::test]
    async fn an_unreadable_id_withholds_every_screened_field() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut old = openrouter();
        old.request_extra = Some(r#"{"max_tokens":64}"#.into());
        old.response_format = Some(r#"{"type":"json_object"}"#.into());
        plant_old_row(&db, "Bad", &old).await;

        let listed = db.provider_list().await.expect("list");
        assert_eq!(listed.len(), 1, "got {listed:?}");
        let entry = &listed[0];
        let fault = entry.fault.as_ref().expect("a fault");
        assert_eq!(fault.withheld, SCREENED_FIELDS.map(str::to_owned));
        assert!(entry.setting.base_url.is_empty(), "got {entry:?}");
        assert!(entry.setting.auth_mode.is_empty(), "got {entry:?}");
        assert_eq!(entry.setting.key_env_var, None);
        assert_eq!(entry.setting.response_format, None);
        assert_eq!(entry.setting.request_extra, None);
        assert_eq!(entry.setting.timeout_ms, old.timeout_ms);
    }

    #[tokio::test]
    async fn a_clean_row_lists_unchanged_and_without_a_fault() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut clean = openrouter();
        clean.request_extra = Some(r#"{"provider":{"order":["a"]},"max_tokens":64}"#.into());
        plant_old_row(&db, "openrouter", &clean).await;

        let listed = db.provider_list().await.expect("list");
        assert_eq!(listed.len(), 1, "got {listed:?}");
        assert_eq!(listed[0].setting, clean);
        assert_eq!(listed[0].fault, None);
    }

    #[tokio::test]
    async fn one_bad_row_does_not_hide_the_others() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.provider_set("alpha", &openrouter(), false)
            .await
            .expect("set alpha");
        plant_old_row(&db, "middle", &with_key_in_request_extra()).await;
        db.provider_set("zulu", &openrouter(), false)
            .await
            .expect("set zulu");

        let listed = db.provider_list().await.expect("list");
        let ids: Vec<&str> = listed.iter().map(|e| e.provider_id.as_str()).collect();
        assert_eq!(ids, ["alpha", "middle", "zulu"]);
        for entry in &listed {
            if entry.provider_id == "middle" {
                assert!(entry.fault.is_some(), "got {entry:?}");
                assert_eq!(entry.setting.request_extra, None);
            } else {
                assert_eq!(entry.fault, None, "got {entry:?}");
                assert_eq!(entry.setting, openrouter());
            }
        }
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
