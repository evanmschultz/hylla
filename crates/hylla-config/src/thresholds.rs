//! Per-model embed/judge similarity thresholds, and the one `settings.db` row
//! that declares them ([`CONCEPT_ANALOGY_POLICY_KEY`]).
//!
//! §1.1.25 PER-MODEL THRESHOLDS: a universal constant threshold is
//! explicitly disallowed — different embedding/judge models have
//! different score distributions, so the analogy pipeline must look up a
//! threshold keyed by the exact model id it ran, never a shared constant.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::ConfigError;

/// The `settings` key holding [`ConceptAnalogyPolicy`].
pub const CONCEPT_ANALOGY_POLICY_KEY: &str = "concepts.analogy_policy";

/// The embed-prefilter and judge-verdict thresholds for one model.
///
/// Each is a score from 0 to 1. A value outside that range, or one that is not
/// a number, is refused when the row is read or written: no score can reach
/// it, so it would silently turn the gate fully open or fully shut.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawThresholds")]
pub struct ModelThresholds {
    /// Minimum cosine similarity for the embeddings prefilter to keep a
    /// candidate pair before it reaches the LLM pairwise judge.
    pub embed: f64,
    /// Minimum judge-reported confidence for a pairwise analogy verdict to
    /// be accepted as a concept-linking edge.
    pub judge: f64,
}

/// The stored shape, before the range check.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawThresholds {
    embed: f64,
    judge: f64,
}

impl TryFrom<RawThresholds> for ModelThresholds {
    type Error = String;

    fn try_from(raw: RawThresholds) -> Result<Self, Self::Error> {
        for (name, value) in [("embed", raw.embed), ("judge", raw.judge)] {
            if !(0.0..=1.0).contains(&value) {
                return Err(format!("`{name}` is {value}; it must be from 0 to 1"));
            }
        }
        Ok(Self {
            embed: raw.embed,
            judge: raw.judge,
        })
    }
}

/// A `model_id -> thresholds` table.
///
/// There is deliberately no "nearest neighbor" lookup: an unconfigured model
/// is a [`ConfigError::MissingModelThresholds`], not a guessed constant,
/// because thresholds tuned for one model's score distribution are not valid
/// for another's. A blank model id names no model, so it is refused; so is one
/// holding a control character (a tab, a NUL, any C0 or C1 control), which no
/// model is called by and which a screen would show as nothing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "BTreeMap<String, ModelThresholds>")]
pub struct ThresholdTable(BTreeMap<String, ModelThresholds>);

impl TryFrom<BTreeMap<String, ModelThresholds>> for ThresholdTable {
    type Error = String;

    fn try_from(table: BTreeMap<String, ModelThresholds>) -> Result<Self, Self::Error> {
        if let Some(model) = table.keys().find(|m| m.trim().is_empty() || m.trim() != *m) {
            return Err(format!(
                "model id {model:?} is blank or has spaces around it; name the exact model"
            ));
        }
        if let Some(model) = table.keys().find(|m| m.chars().any(char::is_control)) {
            return Err(format!(
                "model id {model:?} holds a control character, such as a tab; name the exact \
                 model"
            ));
        }
        Ok(Self(table))
    }
}

impl ThresholdTable {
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

    /// Every declared model and its thresholds, by model id.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &ModelThresholds)> {
        self.0.iter().map(|(model, t)| (model.as_str(), t))
    }
}

/// How submitted concepts are prefiltered and how a verdict is thresholded:
/// the whole [`CONCEPT_ANALOGY_POLICY_KEY`] row. Nothing here supplies a value
/// the row leaves out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConceptAnalogyPolicy {
    /// Per-model thresholds, keyed by the exact model id: the embedder's
    /// `embed` value gates the prefilter, and the `judge` value of the model a
    /// judge ran gates its verdict. A model with no entry is refused, never
    /// defaulted.
    pub thresholds: ThresholdTable,
    /// Most candidate pairs one submission may queue. A cut is reported.
    pub budget: NonZeroU32,
}

impl ConceptAnalogyPolicy {
    /// Parses a stored or submitted row.
    ///
    /// # Errors
    /// A row missing a field, carrying an unknown one, with a zero budget, a
    /// blank model id, or a threshold outside 0 to 1.
    pub fn from_json(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn table(value: serde_json::Value) -> Result<ThresholdTable, serde_json::Error> {
        serde_json::from_value(value)
    }

    #[test]
    fn parses_and_looks_up_a_configured_model() {
        let table = table(json!({"qwen3-embedding:8b": {"embed": 0.82, "judge": 0.9}})).unwrap();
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
        let table = table(json!({"model-a": {"embed": 0.8, "judge": 0.9}})).unwrap();
        let err = table.get("model-b").unwrap_err();
        assert!(matches!(&err, ConfigError::MissingModelThresholds(id) if id == "model-b"));
        // The command it names is one that runs: a write names the row it
        // read, and `get` prints that row.
        let text = err.to_string();
        for part in [
            "hylla settings set concepts.analogy_policy '<row>' --expected '<row as read>'",
            "hylla settings get concepts.analogy_policy",
        ] {
            assert!(
                text.contains(part),
                "the refusal says how to declare one: {err}"
            );
        }
    }

    #[test]
    fn deny_unknown_fields_rejects_a_typo_d_key() {
        let err = table(json!({"model-a": {"embed": 0.8, "judgement": 0.9}})).unwrap_err();
        assert!(err.to_string().contains("judgement"), "{err}");
    }

    /// Both edges are inside the range and the first value past either edge is
    /// refused, for both fields, so the check is the range and not a sample.
    #[test]
    fn a_threshold_is_held_to_zero_through_one_inclusive() {
        for field in ["embed", "judge"] {
            for (value, ok) in [
                (0.0, true),
                (1.0, true),
                (-f64::EPSILON, false),
                (1.0 + f64::EPSILON, false),
            ] {
                let mut entry = json!({"embed": 0.5, "judge": 0.5});
                entry[field] = json!(value);
                let got = table(json!({ "m": entry }));
                assert_eq!(got.is_ok(), ok, "{field} = {value}: {got:?}");
                if let Err(err) = got {
                    assert!(err.to_string().contains(field), "{err}");
                }
            }
        }
    }

    #[test]
    fn a_blank_or_padded_model_id_is_refused() {
        for model in ["", "  ", " m", "m "] {
            let got = table(json!({ model: {"embed": 0.5, "judge": 0.5} }));
            assert!(got.is_err(), "{model:?} was accepted");
        }
    }

    /// Every C0 and C1 control and DEL, inside the id where trimming cannot
    /// reach it, is refused in plain words; the printable neighbours of each
    /// band are kept, so the check is the range and not a sample.
    #[test]
    fn a_model_id_holding_a_control_character_is_refused() {
        let controls = (0u32..=0x1f).chain(0x7f..=0x9f).filter_map(char::from_u32);
        for c in controls {
            let model = format!("m{c}x");
            let err = table(json!({ model.clone(): {"embed": 0.5, "judge": 0.5} }))
                .expect_err(&format!("{model:?} was accepted"));
            assert!(
                err.to_string().contains("control character"),
                "{model:?}: {err}"
            );
        }
        for c in [' ', '~', '\u{a0}', '\u{a1}', 'é'] {
            let model = format!("m{c}x");
            assert!(
                table(json!({ model.clone(): {"embed": 0.5, "judge": 0.5} })).is_ok(),
                "{model:?} was refused"
            );
        }
    }

    #[test]
    fn a_complete_policy_parses_and_answers_per_model() {
        let policy = ConceptAnalogyPolicy::from_json(json!({
            "thresholds": {
                "openai/text-embedding-3-small": {"embed": 0.4, "judge": 0.0},
                "sonnet": {"embed": 0.0, "judge": 0.7},
            },
            "budget": 25,
        }))
        .expect("parses");
        assert_eq!(policy.budget.get(), 25);
        assert_eq!(policy.thresholds.get("sonnet").expect("judge").judge, 0.7);
        assert!(policy.thresholds.get("another-model").is_err());
        let back = serde_json::to_value(&policy).expect("serializes");
        assert_eq!(
            ConceptAnalogyPolicy::from_json(back).expect("round trip"),
            policy
        );
    }

    #[test]
    fn a_policy_missing_a_field_or_with_a_zero_budget_is_refused() {
        for row in [
            json!({"thresholds": {}}),
            json!({"thresholds": {}, "budget": 0}),
            json!({"thresholds": {}, "budget": 5, "judge_agent_type": "j"}),
            json!({"thresholds": {"m": {"embed": 2.0, "judge": 0.5}}, "budget": 5}),
        ] {
            assert!(
                ConceptAnalogyPolicy::from_json(row.clone()).is_err(),
                "{row}"
            );
        }
    }
}
