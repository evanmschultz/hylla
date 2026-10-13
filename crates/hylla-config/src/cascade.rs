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
///
/// `Clone` so a host composing two runners hands each the SAME resolved stack, rather than
/// re-deriving one that could differ from it.
#[derive(Debug, Default, Clone)]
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

    /// Every key any layer declares under `prefix`, sorted and deduplicated.
    pub fn keys_with_prefix(&self, prefix: &str) -> std::collections::BTreeSet<String> {
        self.layers
            .iter()
            .flat_map(|layer| layer.keys())
            .filter(|key| key.starts_with(prefix))
            .map(str::to_owned)
            .collect()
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
                provenance: raw.provenance.clone(),
                source: Box::new(source),
            })?;
        Ok(Resolved {
            value,
            provenance: raw.provenance,
        })
    }

    /// Resolve + deserialize an OPTIONAL dotted key: `Ok(None)` when `key`
    /// is absent from every layer, `Ok(Some(_))` when present.
    ///
    /// For keys like `doc.pdfium_lib_path` that a caller genuinely may not
    /// configure (rather than every key needing a built-in default the way
    /// `storage.db_path` has one), collapsing [`ConfigError::MissingKey`]
    /// into `None` here is the ONLY place that happens — any OTHER failure
    /// (e.g. a value present but the wrong shape, [`ConfigError::Deserialize`])
    /// still propagates loudly, because that means the key WAS set, just
    /// malformed, which is never the same as "not configured".
    pub fn resolve_optional<T>(&self, key: &str) -> Result<Option<Resolved<T>>, ConfigError>
    where
        T: serde::de::DeserializeOwned,
    {
        match self.resolve(key) {
            Ok(resolved) => Ok(Some(resolved)),
            Err(ConfigError::MissingKey(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn default_layer() -> Layer {
        Layer::defaults("[storage]\nbackend = \"sqlite\"\ntimeout_ms = 1000\n").unwrap()
    }

    #[test]
    fn resolves_from_the_only_layer_present() {
        let mut cascade = Cascade::new();
        cascade.push(default_layer());

        let resolved: Resolved<String> = cascade.resolve("storage.backend").unwrap();
        assert_eq!(resolved.value, "sqlite");
        assert_eq!(resolved.provenance, Provenance::Default);
    }

    #[test]
    fn most_specific_layer_wins() {
        let mut cascade = Cascade::new();
        cascade.push(default_layer());
        cascade.push(Layer::from_pairs(
            vec![("HYLLA_STORAGE__BACKEND".to_owned(), "remote".to_owned())].into_iter(),
        ));

        let resolved: Resolved<String> = cascade.resolve("storage.backend").unwrap();
        assert_eq!(resolved.value, "remote");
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

    #[test]
    fn standard_builds_the_real_default_file_env_three_layer_stack() {
        let _guard = crate::lock_env();
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, "[storage]\nbackend = \"file-backend\"\n").unwrap();

        let key = "HYLLA_STORAGE__BACKEND";
        let _restore = crate::RestoreVar::set(key, "env-backend");
        let cascade = Cascade::standard(
            "[storage]\nbackend = \"default-backend\"\n",
            Some(path.as_path()),
        )
        .expect("real defaults + real file + real env all parse");

        // env is most specific and wins over both the file and the defaults.
        let resolved: Resolved<String> = cascade.resolve("storage.backend").unwrap();
        assert_eq!(resolved.value, "env-backend");
        assert_eq!(resolved.provenance, Provenance::Env(key.to_owned()));
    }

    #[test]
    fn standard_without_a_file_falls_through_defaults_to_env() {
        let _guard = crate::lock_env();
        let key = "HYLLA_STANDARD_NO_FILE__ONLY_IN_DEFAULTS";
        let cascade = Cascade::standard("[only_in_defaults]\nvalue = \"kept\"\n", None)
            .expect("real defaults + real env, no file, still parses");

        let resolved: Resolved<String> = cascade.resolve("only_in_defaults.value").unwrap();
        assert_eq!(resolved.value, "kept");
        assert_eq!(resolved.provenance, Provenance::Default);
        // sanity: the key we didn't set is genuinely absent, proving this
        // ran against the real process env rather than a stub.
        assert!(std::env::var(key).is_err());
    }

    /// The key opt-in surface `doc.pdfium_lib_path` needs: absent from
    /// every layer resolves to `Ok(None)`, never a `MissingKey` error a
    /// caller would have to special-case.
    #[test]
    fn resolve_optional_returns_none_for_a_key_absent_from_every_layer() {
        let mut cascade = Cascade::new();
        cascade.push(default_layer());

        let resolved: Option<Resolved<String>> =
            cascade.resolve_optional("doc.pdfium_lib_path").unwrap();
        assert_eq!(resolved, None);
    }

    /// When the optional key IS set (in any layer), `resolve_optional`
    /// behaves exactly like `resolve`, keeping provenance.
    #[test]
    fn resolve_optional_returns_some_when_a_layer_sets_the_key() {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults("[doc]\npdfium_lib_path = \"/opt/pdfium\"\n").unwrap());

        let resolved = cascade
            .resolve_optional::<String>("doc.pdfium_lib_path")
            .unwrap()
            .expect("key is set in the default layer");
        assert_eq!(resolved.value, "/opt/pdfium");
        assert_eq!(resolved.provenance, Provenance::Default);
    }

    /// A key that IS set but to the wrong shape must still surface loudly
    /// as `ConfigError::Deserialize` — `resolve_optional` only collapses
    /// genuine absence into `None`, never a malformed present value.
    #[test]
    fn resolve_optional_still_propagates_a_deserialize_error_for_a_present_but_malformed_value() {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults("[doc]\npdfium_lib_path = 42\n").unwrap());

        let err = cascade
            .resolve_optional::<String>("doc.pdfium_lib_path")
            .unwrap_err();
        assert!(matches!(err, ConfigError::Deserialize { .. }));
    }

    /// A malformed value names the layer that supplied it, so an operator is
    /// sent to the variable, file or row to fix rather than only told the key.
    #[test]
    fn a_malformed_value_names_the_layer_it_came_from() {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            vec![(
                "HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM".to_owned(),
                "wide".to_owned(),
            )]
            .into_iter(),
        ));
        let err = cascade
            .resolve::<i64>("models.embed_content.embedding_dim")
            .unwrap_err();
        assert!(
            matches!(
                &err,
                ConfigError::Deserialize { key, provenance, .. }
                    if key == "models.embed_content.embedding_dim"
                    && *provenance
                        == Provenance::Env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM".to_owned())
            ),
            "{err:?}"
        );
        assert!(
            err.to_string()
                .contains("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM"),
            "{err}"
        );
    }

    /// The real `HYLLA_DOC__PDFIUM_LIB_PATH` env-var convention this key
    /// uses: double-underscore nesting translates to `doc.pdfium_lib_path`
    /// exactly the way `HYLLA_STORAGE__DB_PATH` translates to
    /// `storage.db_path` (see `layers::tests` for the general translation
    /// proof) — this test pins the SPECIFIC key this build unit adds.
    #[test]
    fn doc_pdfium_lib_path_env_var_resolves_via_the_standard_nesting_convention() {
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_pairs(
            vec![(
                "HYLLA_DOC__PDFIUM_LIB_PATH".to_owned(),
                "/vendor/pdfium/lib".to_owned(),
            )]
            .into_iter(),
        ));

        let resolved: Resolved<String> = cascade.resolve("doc.pdfium_lib_path").unwrap();
        assert_eq!(resolved.value, "/vendor/pdfium/lib");
        assert_eq!(
            resolved.provenance,
            Provenance::Env("HYLLA_DOC__PDFIUM_LIB_PATH".to_owned())
        );
    }

    #[test]
    fn standard_propagates_a_missing_config_file_as_a_loud_typed_error() {
        let _guard = crate::lock_env();
        let missing = Utf8Path::new("/nonexistent/hylla-config-cascade-test/no-such-file.toml");
        let err = Cascade::standard("[storage]\nbackend = \"default-backend\"\n", Some(missing))
            .unwrap_err();
        assert!(matches!(err, ConfigError::ReadFile { .. }));
    }
}
