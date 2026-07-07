//! Per-model threshold lookup for the analogy pipeline.
//!
//! §1.1.25 PER-MODEL THRESHOLDS is a hard product invariant: a universal
//! threshold constant is explicitly disallowed, because different
//! embedding/judge models have different score distributions. This module
//! is the ONE seam the prefilter and verdict stages go through to obtain a
//! threshold — it contains no threshold value itself, only the lookup, so
//! grepping this file is sufficient to audit "is a threshold ever
//! hardcoded here" (it never is; every number comes from the caller's
//! `hylla_config::ThresholdTable`).

use hylla_config::{ModelThresholds, ThresholdTable};

use super::AnalogyError;

/// Looks up the [`ModelThresholds`] for `model_id` in `table`.
///
/// Exists as a named function (rather than callers inlining
/// `table.get(...)`) purely so every threshold read in the analogy pipeline
/// is easy to find and audit in one place; it performs no computation of
/// its own beyond the lookup and the error conversion.
///
/// # Errors
/// [`AnalogyError::Config`] (wrapping
/// [`hylla_config::ConfigError::MissingModelThresholds`]) if `model_id` has
/// no configured entry — there is no universal fallback to fall back to.
pub fn thresholds_for<'a>(
    table: &'a ThresholdTable,
    model_id: &str,
) -> Result<&'a ModelThresholds, AnalogyError> {
    table.get(model_id).map_err(AnalogyError::from)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn threshold_is_read_from_the_config_table_not_a_local_constant() {
        // The exact values here (0.77 / 0.88) appear nowhere else in this
        // module or the analogy pipeline's source — if `thresholds_for`
        // ever hardcoded a threshold instead of reading the table, this
        // assertion would fail the moment the fixture used a different
        // number.
        let table = ThresholdTable::from_toml(
            r#"
            ["qwen3-embedding:8b"]
            embed = 0.77
            judge = 0.88
            "#,
        )
        .unwrap();

        let thresholds = thresholds_for(&table, "qwen3-embedding:8b").unwrap();
        assert_eq!(thresholds.embed, 0.77);
        assert_eq!(thresholds.judge, 0.88);
    }

    #[test]
    fn unconfigured_model_is_a_loud_error_not_a_fallback() {
        let table = ThresholdTable::from_toml(
            r#"
            ["model-a"]
            embed = 0.5
            judge = 0.5
            "#,
        )
        .unwrap();

        assert!(matches!(
            thresholds_for(&table, "model-b"),
            Err(AnalogyError::Config(_))
        ));
    }
}
