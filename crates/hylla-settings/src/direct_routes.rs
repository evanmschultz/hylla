//! Direct OpenAI-compatible route bindings, separate from harness routes.
//!
//! A binding selects a `models.<algo_id>` declaration. Its provider declaration
//! supplies the endpoint, key NAME and both timeouts; no CLI fields belong here.

use serde::{Deserialize, Serialize};

use crate::{SettingsDb, SettingsError};

/// Global direct-route declaration key prefix.
pub const DIRECT_ROUTE_GLOBAL_PREFIX: &str = "routes.direct.global.";
/// Project-scoped direct-route declaration key prefix.
pub const DIRECT_ROUTE_PROJECT_PREFIX: &str = "routes.direct.project.";

/// One task's selected model tier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectRouteBinding {
    /// Canonical `models.<algo_id>` suffix. No model is chosen by Hylla.
    pub model_algo_id: String,
}

/// Where a direct route is declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectRouteScope<'a> {
    /// Applies when no more specific declaration exists.
    Global,
    /// Applies to one absolute, normalized project root.
    Project(&'a str),
}

impl DirectRouteBinding {
    fn validate(&self) -> Result<(), SettingsError> {
        hylla_config::AlgoModelSetting {
            model: "validation/wire".to_owned(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        }
        .validate(&self.model_algo_id)
        .map(|_| ())
        .map_err(|source| SettingsError::InvalidDirectRoute {
            reason: source.to_string(),
        })
    }
}

fn project_key(project: &str) -> Result<String, SettingsError> {
    let path = camino::Utf8Path::new(project);
    if !path.is_absolute() || project.contains('\\') {
        return Err(SettingsError::InvalidDirectRouteScope {
            reason: "project must be an absolute UTF-8 path without backslashes".to_owned(),
        });
    }
    // Path components normalize internal dots, so check the declared spelling first.
    if project.split('/').any(|part| part == "." || part == "..") {
        return Err(SettingsError::InvalidDirectRouteScope {
            reason: "project must not contain `.` or `..` components".to_owned(),
        });
    }
    let mut normalized = camino::Utf8PathBuf::new();
    for part in path.components() {
        match part {
            camino::Utf8Component::RootDir | camino::Utf8Component::Normal(_) => {
                normalized.push(part.as_str());
            }
            _ => {
                return Err(SettingsError::InvalidDirectRouteScope {
                    reason: "project must not contain `.` or `..` components".to_owned(),
                });
            }
        }
    }
    let normalized = normalized.as_str().trim_end_matches('/');
    if normalized.is_empty() {
        return Err(SettingsError::InvalidDirectRouteScope {
            reason: "project must name a directory below the filesystem root".to_owned(),
        });
    }
    Ok(normalized.to_owned())
}

fn key(scope: &DirectRouteScope<'_>, task: &str) -> Result<String, SettingsError> {
    hylla_config::AlgoModelSetting {
        model: "validation/wire".to_owned(),
        reasoning_effort: None,
        max_input_tokens: None,
        max_batch_tokens: None,
        max_batch_items: None,
        max_batch_bytes: None,
        embedding_dim: None,
        request_dimensions: None,
        tokenizer: None,
        fallback_policy: None,
        margin: None,
    }
    .validate(task)
    .map_err(|source| SettingsError::InvalidDirectRoute {
        reason: source.to_string(),
    })?;
    match scope {
        DirectRouteScope::Global => Ok(format!("{DIRECT_ROUTE_GLOBAL_PREFIX}{task}")),
        DirectRouteScope::Project(project) => Ok(format!(
            "{DIRECT_ROUTE_PROJECT_PREFIX}{}.{task}",
            project_key(project)?
        )),
    }
}

impl SettingsDb {
    /// Persists one complete provider declaration after validating every field.
    pub async fn provider_set(
        &self,
        provider_id: &str,
        provider: &hylla_config::ProviderSetting,
    ) -> Result<(), SettingsError> {
        provider.validate(provider_id).map_err(|source| {
            SettingsError::InvalidProviderDeclaration {
                provider_id: provider_id.to_owned(),
                source: Box::new(source),
            }
        })?;
        self.setting_set(
            &crate::provider_setting_key(provider_id),
            &serde_json::to_value(provider)?,
        )
        .await
    }

    /// Reads one provider declaration, refusing a row that is not its declared shape.
    pub async fn provider_get(
        &self,
        provider_id: &str,
    ) -> Result<Option<hylla_config::ProviderSetting>, SettingsError> {
        let key = crate::provider_setting_key(provider_id);
        self.setting_get(&key)
            .await?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|_| {
                    SettingsError::CorruptRow(format!("{key} is not a valid provider declaration"))
                })
            })
            .transpose()
    }

    /// Persists one complete direct-route binding.
    pub async fn direct_route_set(
        &self,
        scope: &DirectRouteScope<'_>,
        task: &str,
        binding: &DirectRouteBinding,
    ) -> Result<(), SettingsError> {
        binding.validate()?;
        self.setting_set(&key(scope, task)?, &serde_json::to_value(binding)?)
            .await
    }

    /// Removes a direct-route binding; `true` when one existed.
    pub async fn direct_route_delete(
        &self,
        scope: &DirectRouteScope<'_>,
        task: &str,
    ) -> Result<bool, SettingsError> {
        self.setting_delete(&key(scope, task)?).await
    }

    /// Atomically declares a provider, model and binding for one direct task.
    /// Every declaration validates before any row is written.
    pub async fn direct_route_declaration_set(
        &self,
        scope: &DirectRouteScope<'_>,
        task: &str,
        binding: &DirectRouteBinding,
        provider_id: &str,
        provider: &hylla_config::ProviderSetting,
        model: &hylla_config::AlgoModelSetting,
    ) -> Result<(), SettingsError> {
        binding.validate()?;
        provider
            .validate(provider_id)
            .map_err(|source| SettingsError::DirectRouteDeclaration {
                algo_id: binding.model_algo_id.clone(),
                source: Box::new(source),
            })?;
        model.validate(&binding.model_algo_id).map_err(|source| {
            SettingsError::DirectRouteDeclaration {
                algo_id: binding.model_algo_id.clone(),
                source: Box::new(source),
            }
        })?;
        let route = hylla_config::split_provider_model(hylla_config::Resolved {
            value: model.model.clone(),
            provenance: hylla_config::Provenance::Default,
        })
        .map_err(|source| SettingsError::DirectRouteDeclaration {
            algo_id: binding.model_algo_id.clone(),
            source: Box::new(source),
        })?;
        if route.provider.as_str() != provider_id {
            return Err(SettingsError::InvalidDirectRoute {
                reason: "the model's provider prefix must name the supplied provider".to_owned(),
            });
        }
        let rows = vec![
            (
                crate::provider_setting_key(provider_id),
                serde_json::to_value(provider)?,
            ),
            (
                crate::model_setting_key(&binding.model_algo_id),
                serde_json::to_value(model)?,
            ),
            (key(scope, task)?, serde_json::to_value(binding)?),
        ];
        self.setting_set_all(&rows).await
    }

    /// Reads one direct-route binding at one exact scope.
    pub async fn direct_route_get(
        &self,
        scope: &DirectRouteScope<'_>,
        task: &str,
    ) -> Result<Option<DirectRouteBinding>, SettingsError> {
        let key = key(scope, task)?;
        self.setting_get(&key)
            .await?
            .map(|entry| {
                serde_json::from_value(entry.value).map_err(|_| {
                    SettingsError::CorruptRow(format!("{key} is not a valid direct-route binding"))
                })
            })
            .transpose()
    }

    /// Resolves ingest > project > global and then joins model and provider
    /// declarations without constructing a client or reading a credential.
    pub async fn direct_route_resolve(
        &self,
        task: &str,
        project: Option<&str>,
        ingest: Option<&DirectRouteBinding>,
    ) -> Result<hylla_config::ResolvedProviderModel, SettingsError> {
        let binding = match ingest {
            Some(binding) => {
                binding.validate()?;
                binding.clone()
            }
            None => {
                let mut found = None;
                if let Some(project) = project {
                    found = self
                        .direct_route_get(&DirectRouteScope::Project(project), task)
                        .await?;
                }
                match found {
                    Some(binding) => binding,
                    None => self
                        .direct_route_get(&DirectRouteScope::Global, task)
                        .await?
                        .ok_else_missing(task)?,
                }
            }
        };
        let rows = self.setting_list(None).await?.items;
        let cascade =
            hylla_config::cascade_over_rows(rows.into_iter().map(|entry| (entry.key, entry.value)))
                .map_err(|source| SettingsError::UnreadableDeclaration {
                    source: Box::new(source),
                })?;
        hylla_config::resolve_provider_model(&cascade, &binding.model_algo_id).map_err(|source| {
            SettingsError::DirectRouteDeclaration {
                algo_id: binding.model_algo_id,
                source: Box::new(source),
            }
        })
    }
}

trait MissingBinding<T> {
    fn ok_else_missing(self, task: &str) -> Result<T, SettingsError>;
}

impl<T> MissingBinding<T> for Option<T> {
    fn ok_else_missing(self, task: &str) -> Result<T, SettingsError> {
        self.ok_or_else(|| SettingsError::MissingDirectRoute {
            task: task.to_owned(),
        })
    }
}

/// Read a persisted model/provider resolution without a harness or provider call.
pub async fn direct_route_model(
    db: &SettingsDb,
    task: &str,
    project: Option<&str>,
    ingest: Option<&DirectRouteBinding>,
) -> Result<hylla_config::ResolvedProviderModel, SettingsError> {
    db.direct_route_resolve(task, project, ingest).await
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::model_setting_key;

    fn binding(model: &str) -> DirectRouteBinding {
        DirectRouteBinding {
            model_algo_id: model.to_owned(),
        }
    }

    async fn model(db: &SettingsDb, algo: &str, model: &str) {
        db.setting_set(
            &model_setting_key(algo),
            &json!({"model": model, "reasoning_effort": "high"}),
        )
        .await
        .expect("model row");
        let provider = model.split('/').next().expect("prefix");
        db.provider_set(
            provider,
            &hylla_config::ProviderSetting {
                base_url: "http://127.0.0.1:1/v1".to_owned(),
                auth_mode: "none".to_owned(),
                key_env_var: None,
                timeout_ms: 30000,
                connect_timeout_ms: 5000,
                response_format: None,
                request_extra: Some(r#"{"provider":{"order":["fixture"]}}"#.to_owned()),
            },
        )
        .await
        .expect("provider row");
    }

    #[tokio::test]
    async fn binding_persists_and_resolves_ingest_then_project_then_global() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = SettingsDb::open(dir.path().join("settings.db").to_string_lossy().to_string())
            .await
            .expect("open");
        model(&db, "global_model", "global/wire-global").await;
        model(&db, "project_model", "project/wire-project").await;
        model(&db, "ingest_model", "ingest/wire-ingest").await;
        db.direct_route_set(
            &DirectRouteScope::Global,
            "summarize",
            &binding("global_model"),
        )
        .await
        .expect("global");
        db.direct_route_set(
            &DirectRouteScope::Project("/work/one"),
            "summarize",
            &binding("project_model"),
        )
        .await
        .expect("project");

        let global = db
            .direct_route_resolve("summarize", Some("/work/other"), None)
            .await
            .expect("global resolves");
        assert_eq!(global.route.wire_model.as_str(), "wire-global");
        let project = db
            .direct_route_resolve("summarize", Some("/work/one"), None)
            .await
            .expect("project resolves");
        assert_eq!(project.route.wire_model.as_str(), "wire-project");
        assert_eq!(
            project
                .model
                .reasoning_effort
                .map(|effort| effort.value.as_str()),
            Some("high")
        );
        let ingest = db
            .direct_route_resolve(
                "summarize",
                Some("/work/one"),
                Some(&binding("ingest_model")),
            )
            .await
            .expect("ingest resolves");
        assert_eq!(ingest.route.wire_model.as_str(), "wire-ingest");
        assert_eq!(
            db.direct_route_get(&DirectRouteScope::Global, "summarize")
                .await
                .expect("read"),
            Some(binding("global_model")),
            "an ingest override is not a persisted global change"
        );
        drop(db);
        let reopened =
            SettingsDb::open(dir.path().join("settings.db").to_string_lossy().to_string())
                .await
                .expect("reopen");
        assert_eq!(
            reopened
                .direct_route_get(&DirectRouteScope::Project("/work/one"), "summarize")
                .await
                .expect("project read"),
            Some(binding("project_model"))
        );
    }

    #[tokio::test]
    async fn complete_declaration_preserves_provider_and_model_without_persisting_ingest() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let provider = hylla_config::ProviderSetting {
            base_url: "http://127.0.0.1:1/v1".to_owned(),
            auth_mode: "api_key".to_owned(),
            key_env_var: Some("HYLLA_TEST_PROVIDER_KEY".to_owned()),
            timeout_ms: 30000,
            connect_timeout_ms: 5000,
            response_format: Some(r#"{"type":"json_object"}"#.to_owned()),
            request_extra: Some(r#"{"provider":{"order":["fixture"]}}"#.to_owned()),
        };
        let model = hylla_config::AlgoModelSetting {
            model: "fixture/wire".to_owned(),
            reasoning_effort: Some("high".to_owned()),
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        };
        db.direct_route_declaration_set(
            &DirectRouteScope::Project("/work/one"),
            "summarize",
            &binding("summary"),
            "fixture",
            &provider,
            &model,
        )
        .await
        .expect("declaration");
        assert_eq!(
            db.provider_get("fixture").await.expect("read"),
            Some(provider)
        );
        let resolved = db
            .direct_route_resolve("summarize", Some("/work/one"), Some(&binding("summary")))
            .await
            .expect("resolve");
        assert_eq!(resolved.route.wire_model.as_str(), "wire");
        assert_eq!(resolved.provider.timeout_ms.value.get(), 30000);
        assert_eq!(
            db.direct_route_get(&DirectRouteScope::Global, "summarize")
                .await
                .expect("global read"),
            None
        );
    }

    #[tokio::test]
    async fn complete_declaration_refuses_a_different_provider_before_any_write() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let provider = hylla_config::ProviderSetting {
            base_url: "http://127.0.0.1:1/v1".to_owned(),
            auth_mode: "none".to_owned(),
            key_env_var: None,
            timeout_ms: 30000,
            connect_timeout_ms: 5000,
            response_format: None,
            request_extra: None,
        };
        let model = hylla_config::AlgoModelSetting {
            model: "other/wire".to_owned(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        };
        assert!(matches!(
            db.direct_route_declaration_set(
                &DirectRouteScope::Global,
                "summarize",
                &binding("summary"),
                "fixture",
                &provider,
                &model,
            )
            .await,
            Err(SettingsError::InvalidDirectRoute { .. })
        ));
        assert!(db.setting_list(None).await.expect("list").items.is_empty());
    }

    #[tokio::test]
    async fn missing_and_malformed_scopes_and_declarations_fail_loud() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = SettingsDb::open(dir.path().join("settings.db").to_string_lossy().to_string())
            .await
            .expect("open");
        assert!(matches!(
            db.direct_route_resolve("summarize", None, None).await,
            Err(SettingsError::MissingDirectRoute { .. })
        ));
        for invalid in ["relative/project", "/work/../other", "/work/./one", "/"] {
            assert!(
                matches!(
                    db.direct_route_set(
                        &DirectRouteScope::Project(invalid),
                        "summarize",
                        &binding("model")
                    )
                    .await,
                    Err(SettingsError::InvalidDirectRouteScope { .. })
                ),
                "invalid project scope accepted: {invalid}"
            );
        }
        db.direct_route_set(&DirectRouteScope::Global, "summarize", &binding("absent"))
            .await
            .expect("binding");
        assert!(matches!(
            db.direct_route_resolve("summarize", None, None).await,
            Err(SettingsError::DirectRouteDeclaration { .. })
        ));
    }
}
