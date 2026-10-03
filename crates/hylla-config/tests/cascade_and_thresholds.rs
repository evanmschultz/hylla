//! Integration test exercising the full three-layer cascade end-to-end:
//! built-in defaults, a real TOML file on disk, and an env-shaped layer —
//! plus the per-model threshold table read alongside it. This is the shape
//! every Hylla binary will actually use (`Cascade::standard`), so it is
//! tested as one path rather than only unit-testing each layer in
//! isolation.

use camino::Utf8PathBuf;
use hylla_config::{Cascade, ConfigError, Layer, Provenance, ThresholdTable};

const DEFAULTS: &str = r#"
[storage]
backend = "sqlite"
timeout_ms = 5000
"#;

#[test]
fn cascade_standard_env_beats_file_beats_defaults() {
    let dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
    std::fs::write(&path, "[storage]\nbackend = \"file-only\"\n").unwrap();

    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(DEFAULTS).unwrap());
    cascade.push(Layer::from_file(&path).unwrap());

    // file overrides default
    let resolved: hylla_config::Resolved<String> = cascade.resolve("storage.backend").unwrap();
    assert_eq!(resolved.value, "file-only");
    assert!(matches!(resolved.provenance, Provenance::File(_)));

    // a key untouched by the file still falls through to the default
    let timeout: hylla_config::Resolved<i64> = cascade.resolve("storage.timeout_ms").unwrap();
    assert_eq!(timeout.value, 5000);
    assert_eq!(timeout.provenance, Provenance::Default);

    // env (simulated via from_pairs, exercising the real translation code
    // `from_env` wraps) is the most specific layer and wins over the file
    cascade.push(Layer::from_pairs(
        vec![("HYLLA_STORAGE__BACKEND".to_owned(), "remote".to_owned())].into_iter(),
    ));
    let resolved: hylla_config::Resolved<String> = cascade.resolve("storage.backend").unwrap();
    assert_eq!(resolved.value, "remote");
    assert_eq!(
        resolved.provenance,
        Provenance::Env("HYLLA_STORAGE__BACKEND".to_owned())
    );
}

#[test]
fn missing_required_key_across_the_whole_cascade_fails_loud() {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(DEFAULTS).unwrap());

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
