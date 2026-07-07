//! The layered cascade: merges default / file / env layers with
//! most-specific-wins precedence and fail-loud missing-key resolution.

use camino::Utf8Path;
use toml::Value;

use crate::ConfigError;
use crate::layers::Layer;
use crate::provenance::Resolved;

/// An ordered stack of config layers, least specific first.
///
/// Resolution walks from the LAST layer pushed (most specific) back to the
/// first (least specific) and returns the first hit — "most-specific-wins"
/// per the load-bearing cascade rule. A key present in none of the layers
/// is a typed [`ConfigError::MissingKey`], never a silent default.
#[derive(Debug, Default)]
pub struct Cascade {
    layers: Vec<Layer>,
}

impl Cascade {
    /// Start an empty cascade. Push layers least-specific-first via
    /// [`Cascade::push`].
    pub fn new() -> Self {
        Self { layers: Vec::new() }
    }

    /// Convenience constructor for the standard three-layer stack:
    /// built-in defaults < an optional TOML file < the process
    /// environment. This is the shape every Hylla binary should use —
    /// hand-assemble a `Cascade` only for tests or unusual embeddings.
    pub fn standard(default_toml: &str, file_path: Option<&Utf8Path>) -> Result<Self, ConfigError> {
        let mut cascade = Self::new();
        cascade.push(Layer::defaults(default_toml)?);
        if let Some(path) = file_path {
            cascade.push(Layer::from_file(path)?);
        }
        cascade.push(Layer::from_env());
        Ok(cascade)
    }

    /// Append a layer as MORE specific than everything already pushed.
    pub fn push(&mut self, layer: Layer) -> &mut Self {
        self.layers.push(layer);
        self
    }

    /// Resolve a dotted key (e.g. `"thresholds.model-a.embed"`) to its raw
    /// TOML value plus the layer that supplied it.
    ///
    /// This is the ONLY way a required key can come back missing — there
    /// is no silent fallback to `None`/`0`/`""` anywhere in this crate.
    pub fn resolve_raw(&self, key: &str) -> Result<Resolved<Value>, ConfigError> {
        for layer in self.layers.iter().rev() {
            if let Some(entry) = layer.entries.get(key) {
                return Ok(Resolved {
                    value: entry.value.clone(),
                    provenance: entry.provenance.clone(),
                });
            }
        }
        Err(ConfigError::MissingKey(key.to_owned()))
    }

    /// Resolve + deserialize a dotted key into `T`, keeping provenance.
    pub fn resolve<T>(&self, key: &str) -> Result<Resolved<T>, ConfigError>
    where
        T: serde::de::DeserializeOwned,
    {
        let raw = self.resolve_raw(key)?;
        let value: T = raw
            .value
            .try_into()
            .map_err(|source| ConfigError::Deserialize {
                key: key.to_owned(),
                source,
            })?;
        Ok(Resolved {
            value,
            provenance: raw.provenance,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn default_layer() -> Layer {
        Layer::defaults("[storage]\nbackend = \"libsql\"\ntimeout_ms = 1000\n").unwrap()
    }

    #[test]
    fn resolves_from_the_only_layer_present() {
        let mut cascade = Cascade::new();
        cascade.push(default_layer());

        let resolved: Resolved<String> = cascade.resolve("storage.backend").unwrap();
        assert_eq!(resolved.value, "libsql");
        assert_eq!(resolved.provenance, Provenance::Default);
    }

    #[test]
    fn most_specific_layer_wins() {
        let mut cascade = Cascade::new();
        cascade.push(default_layer());
        cascade.push(Layer::from_pairs(
            vec![("HYLLA_STORAGE__BACKEND".to_owned(), "dgraph".to_owned())].into_iter(),
        ));

        let resolved: Resolved<String> = cascade.resolve("storage.backend").unwrap();
        assert_eq!(resolved.value, "dgraph");
        assert_eq!(
            resolved.provenance,
            Provenance::Env("HYLLA_STORAGE__BACKEND".to_owned())
        );
    }

    #[test]
    fn file_layer_overrides_default_but_loses_to_env() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[storage]\nbackend = \"file-backend\"\n").unwrap();

        let mut cascade = Cascade::new();
        cascade.push(default_layer());
        cascade.push(Layer::from_file(&path).unwrap());

        let resolved: Resolved<String> = cascade.resolve("storage.backend").unwrap();
        assert_eq!(resolved.value, "file-backend");
        assert!(matches!(resolved.provenance, Provenance::File(_)));

        cascade.push(Layer::from_pairs(
            vec![(
                "HYLLA_STORAGE__BACKEND".to_owned(),
                "env-backend".to_owned(),
            )]
            .into_iter(),
        ));
        let resolved: Resolved<String> = cascade.resolve("storage.backend").unwrap();
        assert_eq!(resolved.value, "env-backend");
    }

    #[test]
    fn missing_required_key_is_a_loud_typed_error_never_a_default() {
        let mut cascade = Cascade::new();
        cascade.push(default_layer());

        let err = cascade.resolve_raw("storage.does_not_exist").unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(key) if key == "storage.does_not_exist"));
    }

    #[test]
    fn resolve_deserializes_non_string_scalar_types() {
        let mut cascade = Cascade::new();
        cascade.push(default_layer());

        let resolved: Resolved<i64> = cascade.resolve("storage.timeout_ms").unwrap();
        assert_eq!(resolved.value, 1000);
    }

    /// Regression test for a QA-found defect: an env override of a
    /// non-string-typed key (an `i64` here) used to fail with
    /// `ConfigError::Deserialize` because `Layer::from_pairs` always
    /// stored the raw env string as `Value::String`, so the cascade's
    /// "most-specific-wins" contract silently only worked for
    /// string-typed keys. This must now apply cleanly.
    #[test]
    fn env_override_of_non_string_typed_key_applies_most_specific_wins() {
        let mut cascade = Cascade::new();
        cascade.push(default_layer());
        cascade.push(Layer::from_pairs(
            vec![("HYLLA_STORAGE__TIMEOUT_MS".to_owned(), "2000".to_owned())].into_iter(),
        ));

        let resolved: Resolved<i64> = cascade.resolve("storage.timeout_ms").unwrap();
        assert_eq!(resolved.value, 2000);
        assert_eq!(
            resolved.provenance,
            Provenance::Env("HYLLA_STORAGE__TIMEOUT_MS".to_owned())
        );
    }
}
