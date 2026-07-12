//! Individual config layers: built-in defaults, a TOML file, and
//! `HYLLA_`-prefixed environment variables.
//!
//! `hylla-config` is the SOLE reader of `std::env` and config files in the
//! whole workspace — every other crate that wants a config value goes
//! through the [`crate::Cascade`] built from these layers, never
//! `std::env::var`/`std::fs::read` directly.

use std::collections::BTreeMap;
use std::env;

use camino::{Utf8Path, Utf8PathBuf};
use toml::Value;

use crate::ConfigError;
use crate::provenance::Provenance;

/// The environment-variable prefix Hylla recognizes. Vars without this
/// prefix are not ours to read and are silently skipped (they belong to
/// some other process/tool, not to a Hylla-required key going missing).
pub const ENV_PREFIX: &str = "HYLLA_";

/// A single flattened key -> value entry, tagged with the provenance of
/// the exact leaf that produced it (not just the layer as a whole — an
/// env layer's entries each carry the specific var name responsible).
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    pub value: Value,
    pub provenance: Provenance,
}

/// One layer of the config cascade: a flat map of dotted keys
/// (`"thresholds.model-a.embed"`) to raw TOML values.
///
/// Nested TOML tables are flattened to dotted keys at construction time so
/// [`crate::Cascade`] resolution never has to walk table structure itself.
#[derive(Debug, Clone, Default)]
pub struct Layer {
    pub(crate) entries: BTreeMap<String, Entry>,
}

impl Layer {
    /// Build the built-in default layer from an embedded TOML string.
    ///
    /// Defaults live in code (not a file) so a fresh checkout works with
    /// zero external configuration — but this is still the *lowest*
    /// priority layer: any file or env override always wins.
    pub fn defaults(toml_str: &str) -> Result<Self, ConfigError> {
        Self::from_toml_str(
            toml_str,
            Provenance::Default,
            Utf8PathBuf::from("<built-in defaults>"),
        )
    }

    /// Load a layer from a TOML file on disk.
    ///
    /// A missing/unreadable file or malformed TOML is a loud, typed error
    /// — never a silently-empty layer, because a typo'd path must not be
    /// indistinguishable from "no overrides configured".
    pub fn from_file(path: &Utf8Path) -> Result<Self, ConfigError> {
        let text = std::fs::read_to_string(path).map_err(|source| ConfigError::ReadFile {
            path: path.to_owned(),
            source,
        })?;
        Self::from_toml_str(&text, Provenance::File(path.to_owned()), path.to_owned())
    }

    fn from_toml_str(
        toml_str: &str,
        provenance: Provenance,
        path_for_errors: Utf8PathBuf,
    ) -> Result<Self, ConfigError> {
        let table: Value = toml::from_str(toml_str).map_err(|source| ConfigError::ParseToml {
            path: path_for_errors,
            source,
        })?;
        let mut entries = BTreeMap::new();
        flatten(&mut entries, "", &table, &provenance);
        Ok(Layer { entries })
    }

    /// Load a layer from the real process environment.
    ///
    /// Only `HYLLA_`-prefixed vars are considered ours. `__` is the
    /// nesting delimiter (`HYLLA_STORAGE__BACKEND` -> `storage.backend`);
    /// a single `_` is kept literal so hyphenated/underscored leaf keys
    /// (e.g. a model id) round-trip unchanged.
    pub fn from_env() -> Self {
        Self::from_pairs(env::vars())
    }

    /// Same translation as [`Layer::from_env`], but over an explicit
    /// iterator of (name, value) pairs instead of the real process
    /// environment. `from_env` is a one-line wrapper around this — kept
    /// public (and separate from `from_env`) so callers such as tests or a
    /// future CLI `--set KEY=VALUE` flag can exercise the exact same
    /// dotted-key/provenance translation deterministically, without
    /// racing on global process env state.
    pub fn from_pairs(pairs: impl Iterator<Item = (String, String)>) -> Self {
        let mut entries = BTreeMap::new();
        for (name, raw) in pairs {
            let Some(rest) = name.strip_prefix(ENV_PREFIX) else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            let dotted = rest.to_ascii_lowercase().replace("__", ".");
            entries.insert(
                dotted,
                Entry {
                    value: infer_value(&raw),
                    provenance: Provenance::Env(name),
                },
            );
        }
        Layer { entries }
    }
}

/// Infer a typed TOML scalar from a raw environment-variable string.
///
/// Env vars are always strings at the OS level, but a default/file layer
/// for the same key may be typed (`i64`, `f64`, `bool`) — e.g. a
/// per-model threshold (`f64`) or a `timeout_ms` (`i64`). Without
/// inference, [`crate::Cascade::resolve`] would try to deserialize a raw
/// `Value::String` into a non-string `T` and fail with a confusing
/// `ConfigError::Deserialize`, silently breaking env overrides for every
/// non-string-typed key — the opposite of "most-specific-wins". Try the
/// narrowest unambiguous types first (bool, then integer, then float) and
/// fall back to the literal string so existing string-typed overrides
/// (e.g. `storage.backend`) are unaffected.
fn infer_value(raw: &str) -> Value {
    if let Ok(b) = raw.parse::<bool>() {
        return Value::Boolean(b);
    }
    if let Ok(i) = raw.parse::<i64>() {
        return Value::Integer(i);
    }
    if let Ok(f) = raw.parse::<f64>() {
        return Value::Float(f);
    }
    Value::String(raw.to_owned())
}

/// Recursively flatten a parsed TOML table into dotted-key leaf entries.
///
/// Arrays and scalars are treated as atomic leaves (not flattened further)
/// — only tables introduce a new key segment.
fn flatten(
    out: &mut BTreeMap<String, Entry>,
    prefix: &str,
    value: &Value,
    provenance: &Provenance,
) {
    match value {
        Value::Table(table) => {
            for (key, val) in table.iter() {
                let dotted = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(out, &dotted, val, provenance);
            }
        }
        leaf => {
            out.insert(
                prefix.to_owned(),
                Entry {
                    value: leaf.clone(),
                    provenance: provenance.clone(),
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// `Layer::from_env` reads the REAL process environment
    /// (`std::env::vars()`), which is global mutable state shared by every
    /// test in this binary. `cargo nextest` runs each test in its own
    /// process by default, so cross-test races are not expected in
    /// practice — but serializing on this mutex makes that isolation an
    /// explicit guarantee rather than an accident of the test runner, so
    /// these tests stay correct even under a runner (e.g. plain
    /// `cargo test`) that shares a process across tests.
    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    #[test]
    fn defaults_flattens_nested_tables_to_dotted_keys() {
        let layer = Layer::defaults(
            r#"
            [storage]
            backend = "libsql"

            [thresholds.model-a]
            embed = 0.8
            "#,
        )
        .expect("valid defaults toml");

        assert_eq!(
            layer.entries["storage.backend"].value,
            Value::String("libsql".into())
        );
        assert_eq!(
            layer.entries["thresholds.model-a.embed"].value,
            Value::Float(0.8)
        );
        assert_eq!(
            layer.entries["storage.backend"].provenance,
            Provenance::Default
        );
    }

    #[test]
    fn defaults_rejects_malformed_toml_loudly() {
        let err = Layer::defaults("not = [valid").unwrap_err();
        assert!(matches!(err, ConfigError::ParseToml { .. }));
    }

    #[test]
    fn from_file_reads_real_tempfile() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[storage]\nbackend = \"file-layer\"\n").unwrap();

        let layer = Layer::from_file(&path).expect("real file parses");
        assert_eq!(
            layer.entries["storage.backend"].value,
            Value::String("file-layer".into())
        );
        assert_eq!(
            layer.entries["storage.backend"].provenance,
            Provenance::File(path)
        );
    }

    #[test]
    fn from_file_missing_path_is_a_loud_typed_error() {
        let path = Utf8PathBuf::from("/nonexistent/hylla-config-test/does-not-exist.toml");
        let err = Layer::from_file(&path).unwrap_err();
        assert!(matches!(err, ConfigError::ReadFile { .. }));
    }

    #[test]
    fn from_pairs_translates_double_underscore_to_dots_and_lowercases() {
        let pairs = vec![
            ("HYLLA_STORAGE__BACKEND".to_owned(), "libsql".to_owned()),
            (
                "HYLLA_THRESHOLDS__MODEL_A__EMBED".to_owned(),
                "0.9".to_owned(),
            ),
            ("UNRELATED_VAR".to_owned(), "ignored".to_owned()),
        ];
        let layer = Layer::from_pairs(pairs.into_iter());

        assert_eq!(
            layer.entries["storage.backend"].value,
            Value::String("libsql".into())
        );
        assert_eq!(
            layer.entries["storage.backend"].provenance,
            Provenance::Env("HYLLA_STORAGE__BACKEND".to_owned())
        );
        // single underscores inside a segment are preserved literally
        assert!(layer.entries.contains_key("thresholds.model_a.embed"));
        assert!(!layer.entries.contains_key("unrelated_var"));
    }

    #[test]
    fn from_pairs_infers_non_string_scalar_types_from_env_strings() {
        let pairs = vec![
            ("HYLLA_STORAGE__TIMEOUT_MS".to_owned(), "2000".to_owned()),
            (
                "HYLLA_THRESHOLDS__MODEL_A__EMBED".to_owned(),
                "0.9".to_owned(),
            ),
            ("HYLLA_STORAGE__READ_ONLY".to_owned(), "true".to_owned()),
            ("HYLLA_STORAGE__BACKEND".to_owned(), "libsql".to_owned()),
        ];
        let layer = Layer::from_pairs(pairs.into_iter());

        assert_eq!(
            layer.entries["storage.timeout_ms"].value,
            Value::Integer(2000)
        );
        assert_eq!(
            layer.entries["thresholds.model_a.embed"].value,
            Value::Float(0.9)
        );
        assert_eq!(
            layer.entries["storage.read_only"].value,
            Value::Boolean(true)
        );
        // a value that isn't a valid bool/int/float still round-trips as a string
        assert_eq!(
            layer.entries["storage.backend"].value,
            Value::String("libsql".into())
        );
    }

    #[test]
    fn from_env_reads_real_hylla_prefixed_process_env_vars() {
        // Regression coverage: `Layer::from_env` was previously only
        // exercised indirectly through `from_pairs` (its own unit tests)
        // and `Cascade::standard` (untested) — this proves the real
        // `std::env::vars()` wiring, not just the pure translation logic.
        let _guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        let key = "HYLLA_TEST_FROM_ENV__BACKEND";
        // SAFETY: serialized on `ENV_MUTEX` so no other test in this
        // process observes a torn read of the process environment while
        // this one is set; edition 2024 requires `set_var`/`remove_var`
        // calls to be wrapped `unsafe` because they are not thread-safe
        // with respect to concurrent reads from other threads in general —
        // the mutex is exactly the caller-provided synchronization that
        // makes this call sound here.
        unsafe {
            env::set_var(key, "from-real-env");
        }
        let layer = Layer::from_env();
        // SAFETY: same justification as the `set_var` call above.
        unsafe {
            env::remove_var(key);
        }

        assert_eq!(
            layer.entries["test_from_env.backend"].value,
            Value::String("from-real-env".into())
        );
        assert_eq!(
            layer.entries["test_from_env.backend"].provenance,
            Provenance::Env(key.to_owned())
        );
    }

    #[test]
    fn from_env_ignores_unrelated_real_process_env_vars() {
        let _guard = ENV_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
        // Deliberately NOT `HYLLA_`-prefixed: this must be skipped, not
        // turned into a stray "test_from_env_unrelated..." entry.
        let key = "HYLLA_TEST_FROM_ENV_UNRELATED_NOT_OURS";
        let unprefixed_key = "TEST_FROM_ENV_UNRELATED_NOT_HYLLA";
        // SAFETY: see `from_env_reads_real_hylla_prefixed_process_env_vars`.
        unsafe {
            env::remove_var(key);
            env::set_var(unprefixed_key, "ignored");
        }
        let layer = Layer::from_env();
        // SAFETY: see above.
        unsafe {
            env::remove_var(unprefixed_key);
        }

        assert!(
            !layer
                .entries
                .contains_key("test_from_env_unrelated_not_hylla")
        );
    }
}
