//! Per-model embed/judge similarity thresholds.
//!
//! §1.1.25 PER-MODEL THRESHOLDS: a universal constant threshold is
//! explicitly disallowed — different embedding/judge models have
//! different score distributions, so the analogy pipeline must look up a
//! threshold keyed by the exact model id it ran, never a shared constant.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use serde::Deserialize;

use crate::ConfigError;

/// The embed-prefilter and judge-verdict thresholds for one model.
///
/// `deny_unknown_fields` so a typo'd key in the TOML (e.g. `embed_score`
/// instead of `embed`) is a loud parse error, never a silently-ignored
/// stray field.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelThresholds {
    /// Minimum cosine similarity for the embeddings prefilter to keep a
    /// candidate pair before it reaches the LLM pairwise judge.
    pub embed: f64,
    /// Minimum judge-reported confidence for a pairwise analogy verdict to
    /// be accepted as a concept-linking edge.
    pub judge: f64,
}

/// A `model_id -> thresholds` table.
///
/// There is deliberately no `Default` impl and no "nearest neighbor"
/// lookup: an unconfigured model is a [`ConfigError::MissingModelThresholds`],
/// not a guessed constant, because thresholds tuned for one model's score
/// distribution are not valid for another's.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(transparent)]
pub struct ThresholdTable(BTreeMap<String, ModelThresholds>);

impl ThresholdTable {
    /// Parse a threshold table from a TOML fragment shaped
    /// `["model-id"]` / `embed = 0.8` / `judge = 0.9` per model section.
    pub fn from_toml(toml_str: &str) -> Result<Self, ConfigError> {
        toml::from_str(toml_str).map_err(|source| ConfigError::ParseToml {
            path: Utf8PathBuf::from("<thresholds>"),
            source,
        })
    }

    /// Look up the thresholds for an exact model id.
    ///
    /// Fails loud rather than falling back to any other model's numbers
    /// or a hardcoded constant — the whole point of this table is that
    /// thresholds are never universal.
    pub fn get(&self, model_id: &str) -> Result<&ModelThresholds, ConfigError> {
        self.0
            .get(model_id)
            .ok_or_else(|| ConfigError::MissingModelThresholds(model_id.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_looks_up_a_configured_model() {
        let table = ThresholdTable::from_toml(
            r#"
            ["qwen3-embedding:8b"]
            embed = 0.82
            judge = 0.9
            "#,
        )
        .unwrap();

        let thresholds = table.get("qwen3-embedding:8b").unwrap();
        assert_eq!(
            *thresholds,
            ModelThresholds {
                embed: 0.82,
                judge: 0.9
            }
        );
    }

    #[test]
    fn unconfigured_model_is_a_loud_error_never_a_universal_fallback() {
        let table = ThresholdTable::from_toml(
            r#"
            ["model-a"]
            embed = 0.8
            judge = 0.9
            "#,
        )
        .unwrap();

        let err = table.get("model-b").unwrap_err();
        assert!(matches!(err, ConfigError::MissingModelThresholds(id) if id == "model-b"));
    }

    #[test]
    fn deny_unknown_fields_rejects_a_typo_d_key() {
        let err = ThresholdTable::from_toml(
            r#"
            ["model-a"]
            embed = 0.8
            judgement = 0.9
            "#,
        )
        .unwrap_err();
        assert!(matches!(err, ConfigError::ParseToml { .. }));
    }
}
