//! The declared analogy policy: per-model thresholds and the prefilter budget.
//! It is one `settings.db` row the host reads; this crate only parses it.
//! Nothing here supplies a value the row leaves out.

use std::num::NonZeroU32;

use hylla_config::ThresholdTable;
use serde::Deserialize;

/// The `settings` key holding [`ConceptAnalogyPolicy`].
pub const CONCEPT_ANALOGY_POLICY_KEY: &str = "concepts.analogy_policy";

/// How submitted concepts are prefiltered and how a verdict is thresholded.
#[derive(Debug, Clone, PartialEq, Deserialize)]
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
    /// Parses the stored row.
    ///
    /// # Errors
    /// A row missing a field, carrying an unknown one, or with a zero budget.
    pub fn from_json(value: serde_json::Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(value)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_complete_row_parses_and_answers_per_model() {
        let policy = ConceptAnalogyPolicy::from_json(serde_json::json!({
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
    }

    #[test]
    fn a_row_missing_a_field_or_with_a_zero_budget_is_refused() {
        for row in [
            serde_json::json!({"thresholds": {}}),
            serde_json::json!({"thresholds": {}, "budget": 0}),
            serde_json::json!({"thresholds": {}, "budget": 5, "judge_agent_type": "j"}),
        ] {
            assert!(
                ConceptAnalogyPolicy::from_json(row.clone()).is_err(),
                "{row}"
            );
        }
    }
}
