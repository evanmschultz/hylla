//! Embedding per-request batch bounds: a shipped, operator-editable definition
//! plus the fail-loud resolver that turns an ABSENT per-model declaration into a
//! concrete value.
//!
//! Hylla compiles NO batch number. The default lives in
//! [`EMBED_BATCH_DEFAULTS_TOML`], a definition a user may edit or replace; the
//! resolver only reads the cascade. A compiled fallback would be unoverridable
//! by declaration and is therefore forbidden even at the value we would pick.
//!
//! The definition keypath is ALGO-INDEPENDENT on purpose. `models::algo_probe_keys`
//! decides whether an algorithm is configured AT ALL by probing for the EXISTENCE
//! of any `models.<algo>.*` key, so a defaults layer seeding anything under
//! `models.*` would make every install look configured and turn an honest
//! vector-less `None` into a hard failure. `models.<algo>.max_batch_tokens`
//! remains a real per-model OVERRIDE at normal cascade precedence — a user who
//! writes it IS declaring that model.

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::models::ModelEntry;
use crate::provenance::Resolved;

/// Shipped definition carrying the ONLY batch numbers in the crate.
///
/// The three bounds are independent: the token budget binds on large items, the
/// item count on small ones, and the byte total on text whose true token count
/// sits below the provider's own figure. Token and item values are the OpenAI
/// embeddings per-request limits measured accept-vs-control, relayed unchanged by
/// OpenRouter, which documents neither. The byte value is four times the token
/// value: OpenAI enforces its token cap as `sum(utf8_bytes) / 4`, reproduced exactly from a
/// refused request in `docs/evidence/benchmarks/fd-b3-b4/README.md` at commit 54510fe6e
/// (finding 4:
/// 1,406,064 bytes reported as 351,516 tokens against a true cl100k 299,830).
/// Operators on other routes are expected to edit them.
pub const EMBED_BATCH_DEFAULTS_TOML: &str = "\
[embeddings.batch]
max_batch_tokens = 300000
max_batch_items = 2048
max_batch_bytes = 1200000
";

/// Cascade key for the algo-independent token-budget definition.
const TOKENS_KEY: &str = "embeddings.batch.max_batch_tokens";

/// Every algo-independent batch bound, each required and positive.
const DEFINITION_KEYS: [&str; 3] = [
    TOKENS_KEY,
    "embeddings.batch.max_batch_items",
    "embeddings.batch.max_batch_bytes",
];

/// Checks the algo-independent definition as its readers will: every bound
/// present and above zero.
///
/// # Errors
/// [`ConfigError::MissingKey`] or [`ConfigError::InvalidCap`] naming the bound.
pub fn validate_batch_definition(cascade: &Cascade) -> Result<(), ConfigError> {
    for key in DEFINITION_KEYS {
        let raw: Resolved<i64> = cascade.resolve(key)?;
        if raw.value <= 0 {
            return Err(ConfigError::InvalidCap {
                key: key.to_owned(),
                value: raw.value,
            });
        }
    }
    Ok(())
}

/// Resolve the aggregate per-request token budget for an algorithm.
///
/// A per-model `models.<algo>.max_batch_tokens` declaration WINS (it is already
/// positive-validated by `resolve_algo_model`, and it carries the layer that
/// declared it, so precedence is reported honestly). Otherwise the shipped
/// definition answers. Absent from both is a loud [`ConfigError::MissingKey`] —
/// never an unlimited batch.
///
/// Resolved as `i64` so a zero/negative definition value is a keyed
/// [`ConfigError::InvalidCap`] naming which rule broke, rather than a generic
/// deserialize failure.
pub fn resolve_max_batch_tokens(
    cascade: &Cascade,
    entry: &ModelEntry,
) -> Result<Resolved<u64>, ConfigError> {
    if let Some(declared) = entry.max_batch_tokens.as_ref() {
        return Ok(declared.clone());
    }
    let raw: Resolved<i64> = cascade.resolve(TOKENS_KEY)?;
    if raw.value <= 0 {
        return Err(ConfigError::InvalidCap {
            key: TOKENS_KEY.to_owned(),
            value: raw.value,
        });
    }
    Ok(Resolved {
        // Positive i64 -> u64 is total and lossless.
        value: raw.value as u64,
        provenance: raw.provenance,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::models::resolve_algo_model;
    use crate::provenance::Provenance;

    const UNDECLARED_ALGO: &str =
        "[models.embed_content]\nmodel = \"openai/text-embedding-3-small\"\n";

    fn definition_cascade() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(EMBED_BATCH_DEFAULTS_TOML).expect("valid definition toml"));
        c
    }

    fn entry_from(cascade: &Cascade) -> ModelEntry {
        resolve_algo_model(cascade, "embed_content").expect("model entry resolves")
    }

    fn cascade_with(defs: &str, declaration: &str) -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(defs).expect("valid definition toml"));
        c.push(Layer::defaults(declaration).expect("valid declaration toml"));
        c
    }

    #[test]
    fn definition_only_cascade_resolves_a_concrete_positive_budget_with_default_provenance() {
        let mut c = definition_cascade();
        c.push(Layer::defaults(UNDECLARED_ALGO).unwrap());
        let entry = entry_from(&c);
        assert!(entry.max_batch_tokens.is_none(), "algo declares no budget");

        let budget = resolve_max_batch_tokens(&c, &entry).expect("definition answers");
        assert_eq!(budget.value, 300_000);
        assert!(budget.value > 0);
        assert_eq!(budget.provenance, Provenance::Default);
    }

    #[test]
    fn definition_carries_a_concrete_item_bound_alongside_the_token_bound() {
        let items: Resolved<i64> = definition_cascade()
            .resolve("embeddings.batch.max_batch_items")
            .expect("item bound is part of the definition");
        assert_eq!(items.value, 2048);
        assert_eq!(items.provenance, Provenance::Default);
    }

    #[test]
    fn definition_carries_a_byte_bound_matching_the_providers_byte_estimate() {
        // 300,000 × 4: the provider refuses when summed UTF-8 bytes / 4 exceeds
        // its 300,000 cap, so this is the largest byte total it accepts.
        let bytes: Resolved<i64> = definition_cascade()
            .resolve("embeddings.batch.max_batch_bytes")
            .expect("byte bound is part of the definition");
        assert_eq!(bytes.value, 1_200_000);
        assert_eq!(bytes.provenance, Provenance::Default);
    }

    #[test]
    fn a_model_row_leaf_overrides_the_definition_and_reports_its_row() {
        let mut c = definition_cascade();
        c.push(
            crate::settings_row_layer([(
                "models.embed_content".to_owned(),
                serde_json::json!({"model": "openai/text-embedding-3-small", "max_batch_tokens": 4096}),
            )])
            .unwrap(),
        );
        let entry = entry_from(&c);

        let budget = resolve_max_batch_tokens(&c, &entry).expect("declaration answers");
        assert_eq!(budget.value, 4096);
        assert_eq!(
            budget.provenance,
            Provenance::Settings("models.embed_content".into())
        );
    }

    /// A row lowering the shared definition reaches every model without its own.
    #[test]
    fn a_batch_row_overrides_the_definition_for_an_undeclared_model() {
        let mut c = definition_cascade();
        c.push(Layer::defaults(UNDECLARED_ALGO).unwrap());
        c.push(
            crate::component_layer([(
                crate::EMBED_BATCH_ROW.to_owned(),
                serde_json::json!({"max_batch_tokens": 1000}),
            )])
            .unwrap(),
        );
        let entry = entry_from(&c);
        let budget = resolve_max_batch_tokens(&c, &entry).expect("definition answers");
        assert_eq!(budget.value, 1000);
        assert_eq!(
            budget.provenance,
            Provenance::Settings(crate::EMBED_BATCH_ROW.into())
        );
    }

    #[test]
    fn env_declared_leaf_overrides_the_definition_and_reports_env_provenance() {
        let mut c = definition_cascade();
        c.push(Layer::defaults(UNDECLARED_ALGO).unwrap());
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_TOKENS".to_owned(),
                "8192".to_owned(),
            )]
            .into_iter(),
        ));
        let entry = entry_from(&c);

        let budget = resolve_max_batch_tokens(&c, &entry).expect("declaration answers");
        assert_eq!(budget.value, 8192);
        assert_eq!(
            budget.provenance,
            Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__MAX_BATCH_TOKENS".to_owned())
        );
    }

    #[test]
    fn zero_in_the_definition_is_a_loud_invalid_cap_never_unlimited() {
        let c = cascade_with(
            &EMBED_BATCH_DEFAULTS_TOML.replace("max_batch_tokens = 300000", "max_batch_tokens = 0"),
            UNDECLARED_ALGO,
        );
        let entry = entry_from(&c);

        let err = resolve_max_batch_tokens(&c, &entry).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == TOKENS_KEY && value == 0)
        );
    }

    #[test]
    fn negative_in_the_definition_is_a_loud_invalid_cap() {
        let c = cascade_with(
            &EMBED_BATCH_DEFAULTS_TOML
                .replace("max_batch_tokens = 300000", "max_batch_tokens = -7"),
            UNDECLARED_ALGO,
        );
        let entry = entry_from(&c);

        let err = resolve_max_batch_tokens(&c, &entry).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == TOKENS_KEY && value == -7)
        );
    }

    #[test]
    fn zero_in_the_declaration_is_a_loud_invalid_cap_at_the_model_leaf() {
        let c = cascade_with(
            EMBED_BATCH_DEFAULTS_TOML,
            "[models.embed_content]\nmodel = \"a/b\"\nmax_batch_tokens = 0\n",
        );
        let err = resolve_algo_model(&c, "embed_content").unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { key, value } if key == "models.embed_content.max_batch_tokens" && value == 0)
        );
    }

    #[test]
    fn neither_definition_nor_declaration_is_a_loud_missing_key() {
        let mut c = Cascade::new();
        c.push(Layer::defaults(UNDECLARED_ALGO).unwrap());
        let entry = entry_from(&c);

        let err = resolve_max_batch_tokens(&c, &entry).unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(key) if key == TOKENS_KEY));
    }

    #[test]
    fn the_definition_asset_holds_the_only_numbers() {
        // Guards the HARDCODES-NOTHING rule mechanically: the module's Rust must
        // stay free of a batch magic number an operator cannot override.
        let src = include_str!("batch_budget.rs");
        let prod = src.split("#[cfg(test)]").next().unwrap();
        let rust_only = prod.replace(EMBED_BATCH_DEFAULTS_TOML, "");
        assert!(!rust_only.contains("300000"));
        assert!(!rust_only.contains("2048"));
        assert!(!rust_only.contains("1200000"));
    }
}
