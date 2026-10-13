//! Every `settings.db` row a cascade reads, projected in one place so the
//! command line, the desktop app, the MCP server and the devserver stack the
//! same declarations over the shipped definitions.

use serde_json::Value as Json;

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::components::component_layer;
use crate::layers::Layer;
use crate::models::AlgoModelSetting;
use crate::providers::ProviderSetting;

/// Key prefix of a `models.<algo_id>` row.
pub const MODEL_ROW_PREFIX: &str = "models.";

/// Key prefix of a `providers.<provider_id>` row.
pub const PROVIDER_ROW_PREFIX: &str = "providers.";

/// The layer every declaring row projects into: `models.<algo>`,
/// `providers.<id>` and each registered component, each leaf naming its row.
/// A row under any other key declares no cascade value and is skipped.
///
/// Fails LOUD naming the row: a stored declaration that cannot be read back is
/// a broken declaration, and skipping it would silently restore the shipped
/// behaviour the row exists to replace.
///
/// # Errors
/// [`ConfigError::InvalidSettingsRow`] for a row that is not its declaration's
/// shape, or the declaration's own refusal.
pub fn settings_row_layer<I>(rows: I) -> Result<Layer, ConfigError>
where
    I: IntoIterator<Item = (String, Json)>,
{
    project(rows, Unreadable::Refuse).map(|(layer, _)| layer)
}

/// A `models.*` or `providers.*` row [`settings_row_layer_leaving_out_unreadable`]
/// left out, with the declaration's own refusal.
#[derive(Debug)]
pub struct UnreadableDeclaration {
    /// The row key, e.g. `models.embed_content`.
    pub key: String,
    /// Why it does not read as its declaration.
    pub error: ConfigError,
}

/// [`settings_row_layer`] with every `models.*` and `providers.*` row that
/// does not read left out of the layer and handed back by name, for a host
/// that starts whatever the embedding declarations' state and names each row
/// it left out. A component row that does not read still refuses: no host
/// runs on a broken component declaration.
///
/// # Errors
/// As [`settings_row_layer`], less an unreadable model or provider row.
pub fn settings_row_layer_leaving_out_unreadable<I>(
    rows: I,
) -> Result<(Layer, Vec<UnreadableDeclaration>), ConfigError>
where
    I: IntoIterator<Item = (String, Json)>,
{
    project(rows, Unreadable::LeaveOut)
}

/// What [`project`] does with a model or provider row that does not read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unreadable {
    Refuse,
    LeaveOut,
}

fn project<I>(
    rows: I,
    unreadable: Unreadable,
) -> Result<(Layer, Vec<UnreadableDeclaration>), ConfigError>
where
    I: IntoIterator<Item = (String, Json)>,
{
    let mut declared = Vec::new();
    let mut components = Vec::new();
    let mut left_out = Vec::new();
    for (key, value) in rows {
        let read = if let Some(algo_id) = key.strip_prefix(MODEL_ROW_PREFIX) {
            parse::<AlgoModelSetting>(&key, value).and_then(|s| s.to_layer_pairs(algo_id))
        } else if let Some(provider_id) = key.strip_prefix(PROVIDER_ROW_PREFIX) {
            parse::<ProviderSetting>(&key, value).and_then(|s| s.to_layer_pairs(provider_id))
        } else {
            components.push((key, value));
            continue;
        };
        match (read, unreadable) {
            (Ok(pairs), _) => declared.push((key, pairs)),
            (Err(error), Unreadable::Refuse) => return Err(error),
            (Err(error), Unreadable::LeaveOut) => {
                left_out.push(UnreadableDeclaration { key, error });
            }
        }
    }
    let mut layer = Layer::from_settings_rows(declared.into_iter());
    layer.extend(component_layer(components)?);
    Ok((layer, left_out))
}

/// The full stack a host resolves through: shipped definitions < `rows` <
/// the process environment.
///
/// # Errors
/// A shipped definition that does not parse, or as [`settings_row_layer`].
pub fn cascade_over_rows<I>(rows: I) -> Result<Cascade, ConfigError>
where
    I: IntoIterator<Item = (String, Json)>,
{
    let mut cascade = Cascade::new();
    crate::push_shipped_defaults(&mut cascade)?;
    cascade.push(settings_row_layer(rows)?);
    cascade.push(Layer::from_env());
    Ok(cascade)
}

fn parse<T: serde::de::DeserializeOwned>(key: &str, value: Json) -> Result<T, ConfigError> {
    serde_json::from_value(value).map_err(|err| ConfigError::InvalidSettingsRow {
        key: key.to_owned(),
        detail: err.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::provenance::Provenance;

    fn rows() -> Vec<(String, Json)> {
        vec![
            (
                "models.embed_content".to_owned(),
                json!({"model": "fixture/m", "embedding_dim": 8}),
            ),
            (
                "providers.fixture".to_owned(),
                json!({"base_url": "http://127.0.0.1:1/v1", "auth_mode": "none",
                       "timeout_ms": 30000, "connect_timeout_ms": 5000}),
            ),
            ("storage".to_owned(), json!({"db_path": ":memory:"})),
            ("board.recipients".to_owned(), json!({"default": ["x"]})),
        ]
    }

    #[test]
    fn model_provider_and_component_rows_each_name_their_row() {
        let mut c = Cascade::new();
        c.push(settings_row_layer(rows()).unwrap());
        for (key, row) in [
            ("models.embed_content.embedding_dim", "models.embed_content"),
            ("providers.fixture.timeout_ms", "providers.fixture"),
            ("storage.db_path", "storage"),
        ] {
            assert_eq!(
                c.resolve_raw(key).unwrap().provenance,
                Provenance::Settings(row.into()),
                "{key}"
            );
        }
        assert!(c.keys_with_prefix("board.").is_empty());
    }

    #[test]
    fn a_malformed_row_is_refused_by_name() {
        for (key, bad) in [
            ("models.embed_content", json!({"model": 3})),
            ("providers.fixture", json!({"base_url": []})),
            ("storage", json!({"path": "/x"})),
        ] {
            let err = settings_row_layer([(key.to_owned(), bad)]).unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidSettingsRow { key: k, .. } if k == key),
                "{key}: {err:?}"
            );
        }
    }

    /// Left out, never refused: an unreadable model or provider row is named
    /// beside a layer holding every row that reads. An unreadable component
    /// row still refuses.
    #[test]
    fn leaving_out_names_each_unreadable_model_or_provider_row() {
        let mut all = rows();
        all.push(("models.summarize".to_owned(), json!({"model": 3})));
        all.push(("providers.broken".to_owned(), json!({"base_url": []})));
        let (layer, left_out) = settings_row_layer_leaving_out_unreadable(all).unwrap();
        let keys: Vec<&str> = left_out.iter().map(|row| row.key.as_str()).collect();
        assert_eq!(keys, ["models.summarize", "providers.broken"]);
        let mut c = Cascade::new();
        c.push(layer);
        assert!(c.resolve_raw("models.embed_content.embedding_dim").is_ok());
        assert!(c.keys_with_prefix("models.summarize").is_empty());

        let err = settings_row_layer_leaving_out_unreadable([(
            "storage".to_owned(),
            json!({"path": "/x"}),
        )])
        .unwrap_err();
        assert!(
            matches!(&err, ConfigError::InvalidSettingsRow { key, .. } if key == "storage"),
            "{err:?}"
        );
    }

    #[test]
    fn rows_outrank_the_shipped_definition() {
        let mut c = Cascade::new();
        crate::push_shipped_defaults(&mut c).unwrap();
        c.push(settings_row_layer([("ingest.split".to_owned(), json!({"max_chars": 7}))]).unwrap());
        let got = crate::resolve_split_max_chars(&c).unwrap();
        assert_eq!(got.value.get(), 7);
        assert_eq!(got.provenance, Provenance::Settings("ingest.split".into()));
    }
}
