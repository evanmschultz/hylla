//! Integration test exercising the full cascade end-to-end: shipped
//! definitions, `settings.db` rows, and an env-shaped layer — plus the
//! per-model threshold table read alongside it. This is the stack every Hylla
//! host resolves through, so it is tested as one path rather than only
//! unit-testing each layer in isolation.

use hylla_config::{Cascade, ConfigError, Layer, Provenance, ThresholdTable};
use serde_json::json;

#[test]
fn env_beats_rows_beats_shipped() {
    let mut cascade = Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).unwrap();
    cascade.push(
        hylla_config::settings_row_layer([(
            "storage.write".to_owned(),
            json!({"max_attempts": 3}),
        )])
        .unwrap(),
    );

    let resolved: hylla_config::Resolved<i64> =
        cascade.resolve("storage.write.max_attempts").unwrap();
    assert_eq!(resolved.value, 3);
    assert_eq!(
        resolved.provenance,
        Provenance::Settings("storage.write".into())
    );

    // a field the row leaves unset still falls through to what ships
    let busy: hylla_config::Resolved<i64> =
        cascade.resolve("storage.write.busy_timeout_ms").unwrap();
    assert_eq!(busy.provenance, Provenance::Default);

    // env (simulated via from_pairs, exercising the real translation code
    // `from_env` wraps) is the most specific layer and wins over the row
    cascade.push(Layer::from_pairs(
        vec![(
            "HYLLA_STORAGE__WRITE__MAX_ATTEMPTS".to_owned(),
            "5".to_owned(),
        )]
        .into_iter(),
    ));
    let resolved: hylla_config::Resolved<i64> =
        cascade.resolve("storage.write.max_attempts").unwrap();
    assert_eq!(resolved.value, 5);
    assert_eq!(
        resolved.provenance,
        Provenance::Env("HYLLA_STORAGE__WRITE__MAX_ATTEMPTS".to_owned())
    );
}

#[test]
fn missing_required_key_across_the_whole_cascade_fails_loud() {
    let mut cascade = Cascade::new();
    hylla_config::push_shipped_defaults(&mut cascade).unwrap();

    let err = cascade.resolve_raw("llm.base_url").unwrap_err();
    assert!(matches!(err, ConfigError::MissingKey(key) if key == "llm.base_url"));
}

#[test]
fn thresholds_are_looked_up_per_model_never_a_shared_constant() {
    let table = ThresholdTable::from_toml(
        r#"
        ["qwen3-embedding:8b"]
        embed = 0.82
        judge = 0.90

        ["z-ai/glm-5.3-flash"]
        embed = 0.75
        judge = 0.88
        "#,
    )
    .unwrap();

    let qwen = table.get("qwen3-embedding:8b").unwrap();
    let glm = table.get("z-ai/glm-5.3-flash").unwrap();
    assert_ne!(
        qwen.embed, glm.embed,
        "different models must not share one threshold"
    );

    let err = table.get("unconfigured-model").unwrap_err();
    assert!(matches!(err, ConfigError::MissingModelThresholds(id) if id == "unconfigured-model"));
}
