//! Public embedding identity uses the same resolver as the request route.

use crate::{Cascade, ConfigError, resolve_max_batch_tokens, resolve_provider_model};
use std::collections::BTreeMap;

pub fn resolve_board_embedding_identity(
    cascade: &Cascade,
    algo: &str,
) -> Result<hylla_model::BoardEmbeddingIdentity, ConfigError> {
    let resolved = resolve_provider_model(cascade, algo)?;
    let model = &resolved.model;
    let provider = &resolved.provider;
    let mut fields = BTreeMap::new();
    fields.insert("domain".into(), "hylla.board.embedding.v1".into());
    fields.insert("algo".into(), algo.into());
    fields.insert("model".into(), model.model.value.clone());
    fields.insert("provider".into(), resolved.route.provider.as_str().into());
    fields.insert(
        "wire_model".into(),
        resolved.route.wire_model.as_str().into(),
    );
    fields.insert("base_url".into(), provider.base_url.value.as_str().into());
    fields.insert(
        "auth_mode".into(),
        match provider.auth_mode.value {
            crate::ProviderAuthMode::None => "none",
            crate::ProviderAuthMode::ApiKey => "api_key",
        }
        .into(),
    );
    fields.insert("timeout_ms".into(), provider.timeout_ms.value.to_string());
    fields.insert(
        "connect_timeout_ms".into(),
        provider.connect_timeout_ms.value.to_string(),
    );
    fields.insert(
        "embedding_dim".into(),
        model.require_embedding_dim(algo)?.value.to_string(),
    );
    fields.insert(
        "max_input_tokens".into(),
        model.require_max_input_tokens(algo)?.value.to_string(),
    );
    fields.insert(
        "max_batch_tokens".into(),
        resolve_max_batch_tokens(cascade, model)?.value.to_string(),
    );
    macro_rules! optional {
        ($name:ident, $value:expr) => {
            if let Some(value) = &$value {
                fields.insert(stringify!($name).into(), value.value.to_string());
            }
        };
    }
    optional!(max_batch_items, model.max_batch_items);
    optional!(max_batch_bytes, model.max_batch_bytes);
    optional!(request_dimensions, model.request_dimensions);
    optional!(tokenizer, model.tokenizer);
    optional!(margin, model.margin);
    optional!(response_format, provider.response_format);
    optional!(request_extra, provider.request_extra);
    if let Some(value) = &provider.key_env_var {
        fields.insert("key_env_var".into(), value.value.as_str().into());
    }
    if let Some(value) = &model.fallback_policy {
        fields.insert("fallback_policy".into(), value.value.as_str().into());
    }
    if let Some(value) = &model.reasoning_effort {
        fields.insert("reasoning_effort".into(), value.value.as_str().into());
    }
    Ok(hylla_model::BoardEmbeddingIdentity::from_public_fields(
        fields,
    ))
}
