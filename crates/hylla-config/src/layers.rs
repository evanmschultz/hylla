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

/// The names of every [`ENV_PREFIX`] variable in the process environment,
/// sorted, for a caller that must refuse to run while any is set.
///
/// Values are never read: one may be a secret, and one that is not unicode
/// must not abort the refusal. A name that is not unicode is named lossily
/// rather than skipped, so it is still refused.
pub fn hylla_env_names() -> Vec<String> {
    let mut names: Vec<String> = env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .filter(|name| name.starts_with(ENV_PREFIX))
        .collect();
    names.sort();
    names
}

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

    /// [`Layer::from_file`] for a file whose ABSENCE is a legitimate state:
    /// `Ok(None)` only when nothing exists at `path`.
    ///
    /// Every other failure — unreadable, a directory, malformed TOML — stays
    /// the same loud typed error, so a broken declaration never reads as "no
    /// declaration".
    pub fn from_optional_file(path: &Utf8Path) -> Result<Option<Self>, ConfigError> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                Self::from_toml_str(&text, Provenance::File(path.to_owned()), path.to_owned())
                    .map(Some)
            }
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(source) => Err(ConfigError::ReadFile {
                path: path.to_owned(),
                source,
            }),
        }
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
        // Every env pair is an inference target — env vars are OS strings with
        // no declared type, so a numeric/bool leaf must be inferred. Delegates
        // to `from_typed_pairs` so the prefix/delimiter translation is
        // single-sourced.
        Self::from_typed_pairs(pairs.map(|(name, raw)| (name, PinnedLeaf::Inferred(raw))))
    }

    /// Like [`Layer::from_pairs`], but each leaf DECLARES whether its raw
    /// string is a verbatim string leaf or an inference target — closing the
    /// write/read type SKEW that plain `from_pairs` cannot avoid.
    ///
    /// `from_pairs` infers a scalar type from the string (`"123"` → integer,
    /// `"true"` → bool) so env overrides of numeric keys resolve. But a
    /// FREE-FORM string leaf whose value merely LOOKS scalar (a model id
    /// `"123"`, a tokenizer name `"true"`) would then be coerced to the wrong
    /// TOML type and fail `resolve::<String>` with a mis-classed
    /// [`ConfigError::Deserialize`] — a value the write-side accepted yet the
    /// read side cannot resolve. A caller that KNOWS each key's target type
    /// (e.g. [`crate::models::AlgoModelSetting::to_layer_pairs`]) tags its
    /// string leaves [`PinnedLeaf::Str`] (inference skipped, exact round-trip)
    /// and its numeric leaves [`PinnedLeaf::Inferred`] (inferred as before).
    /// Same `HYLLA_`-prefix + `__`→`.` translation and per-leaf env provenance.
    pub fn from_typed_pairs(pairs: impl Iterator<Item = (String, PinnedLeaf)>) -> Self {
        let mut entries = BTreeMap::new();
        for (name, leaf) in pairs {
            let provenance = Provenance::Env(name.clone());
            insert_typed_leaf(&mut entries, &name, leaf, provenance);
        }
        Layer { entries }
    }

    /// Every dotted key this layer declares, in order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Build a layer from `settings.db` rows, each already projected into the
    /// typed leaves of [`Layer::from_typed_pairs`] (e.g. by
    /// [`crate::models::AlgoModelSetting::to_layer_pairs`]).
    ///
    /// Same `HYLLA_`-prefix + `__`→`.` translation — single-sourced, because a
    /// second hand-rolled copy of that translation in a consumer crate is how a
    /// stored row silently lands on a keypath no resolver reads.
    ///
    /// Provenance is [`Provenance::Settings`] carrying the ROW key, not
    /// [`Provenance::Env`] carrying the projected variable name. The projection
    /// borrows the env SPELLING as a transport encoding; no such variable is
    /// set, so tagging it `Env` would answer "why is this value X" with a name
    /// the operator can neither find nor change, and provenance exists to make
    /// that question answerable. Every leaf of one row names that one row: the
    /// row is the thing an operator edits or deletes.
    pub fn from_settings_rows<Rows, Pairs>(rows: Rows) -> Self
    where
        Rows: Iterator<Item = (String, Pairs)>,
        Pairs: IntoIterator<Item = (String, PinnedLeaf)>,
    {
        let mut entries = BTreeMap::new();
        for (row_key, pairs) in rows {
            for (name, leaf) in pairs {
                insert_typed_leaf(
                    &mut entries,
                    &name,
                    leaf,
                    Provenance::Settings(row_key.clone()),
                );
            }
        }
        Layer { entries }
    }
}

/// Translate ONE `HYLLA_`-prefixed name + typed leaf into a flattened entry.
///
/// Shared by every typed-pair constructor so the prefix/delimiter/inference
/// rules cannot fork per provenance.
fn insert_typed_leaf(
    entries: &mut BTreeMap<String, Entry>,
    name: &str,
    leaf: PinnedLeaf,
    provenance: Provenance,
) {
    let Some(rest) = name.strip_prefix(ENV_PREFIX) else {
        return;
    };
    if rest.is_empty() {
        return;
    }
    let dotted = rest.to_ascii_lowercase().replace("__", ".");
    let value = match leaf {
        // Verbatim: NO inference, so a scalar-lookalike string stays a
        // string and round-trips exactly through `resolve::<String>`.
        PinnedLeaf::Str(s) => Value::String(s),
        PinnedLeaf::Inferred(s) => infer_value(&s),
    };
    entries.insert(dotted, Entry { value, provenance });
}

/// A pre-typed leaf for [`Layer::from_typed_pairs`]: does this raw string get
/// pinned as a string or type-inferred?
///
/// Exists to let a caller that KNOWS a key's target type suppress the
/// scalar inference [`Layer::from_pairs`] applies, which would otherwise
/// silently coerce a free-form string leaf (`model = "123"`) to the wrong
/// TOML type and break the write→read round-trip (see `from_typed_pairs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinnedLeaf {
    /// Verbatim string leaf — inference SKIPPED (free-form ids/names such as a
    /// model id or tokenizer name, which may look scalar yet ARE strings).
    Str(String),
    /// Env-string to be type-inferred exactly as [`Layer::from_pairs`] does
    /// (numeric/bool leaves: caps, margins).
    Inferred(String),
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
    use super::*;

    #[test]
    fn defaults_flattens_nested_tables_to_dotted_keys() {
        let layer = Layer::defaults(
            r#"
            [storage]
            backend = "sqlite"

            [thresholds.model-a]
            embed = 0.8
            "#,
        )
        .expect("valid defaults toml");

        assert_eq!(
            layer.entries["storage.backend"].value,
            Value::String("sqlite".into())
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
    fn from_optional_file_is_none_only_when_nothing_exists_at_the_path() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = camino::Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
        let absent = root.join("absent.toml");
        let present = root.join("present.toml");
        let malformed = root.join("malformed.toml");
        std::fs::write(&present, "[storage]\nbackend = \"optional\"\n").unwrap();
        std::fs::write(&malformed, "not = [valid").unwrap();

        let read = Layer::from_optional_file(&present)
            .expect("a real file parses")
            .expect("a real file is a layer");
        assert_eq!(
            (
                Layer::from_optional_file(&absent).map(|l| l.is_none()).ok(),
                read.entries["storage.backend"].provenance.clone(),
                matches!(
                    Layer::from_optional_file(&malformed),
                    Err(ConfigError::ParseToml { .. })
                ),
                matches!(
                    Layer::from_optional_file(&root),
                    Err(ConfigError::ReadFile { .. })
                ),
            ),
            (Some(true), Provenance::File(present), true, true),
        );
    }

    #[test]
    fn from_pairs_translates_double_underscore_to_dots_and_lowercases() {
        let pairs = vec![
            ("HYLLA_STORAGE__BACKEND".to_owned(), "sqlite".to_owned()),
            (
                "HYLLA_THRESHOLDS__MODEL_A__EMBED".to_owned(),
                "0.9".to_owned(),
            ),
            ("UNRELATED_VAR".to_owned(), "ignored".to_owned()),
        ];
        let layer = Layer::from_pairs(pairs.into_iter());

        assert_eq!(
            layer.entries["storage.backend"].value,
            Value::String("sqlite".into())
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
            ("HYLLA_STORAGE__BACKEND".to_owned(), "sqlite".to_owned()),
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
            Value::String("sqlite".into())
        );
    }

    /// Proves the real `std::env::vars()` wiring rather than the pure
    /// translation `from_pairs` already covers.
    #[test]
    fn from_env_reads_real_hylla_prefixed_process_env_vars() {
        let _guard = crate::lock_env();
        let key = "HYLLA_TEST_FROM_ENV__BACKEND";
        let _restore = crate::RestoreVar::set(key, "from-real-env");
        let layer = Layer::from_env();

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
        let _guard = crate::lock_env();
        // Deliberately NOT `HYLLA_`-prefixed: this must be skipped, not
        // turned into a stray "test_from_env_unrelated..." entry.
        let key = "HYLLA_TEST_FROM_ENV_UNRELATED_NOT_OURS";
        let unprefixed_key = "TEST_FROM_ENV_UNRELATED_NOT_HYLLA";
        let _absent = crate::RestoreVar::unset(key);
        let _present = crate::RestoreVar::set(unprefixed_key, "ignored");
        let layer = Layer::from_env();

        assert!(
            !layer
                .entries
                .contains_key("test_from_env_unrelated_not_hylla")
        );
    }

    /// Reads the real process environment: a prefixed name appears exactly
    /// while it is set, an unprefixed one never does, and the result is sorted
    /// so a refusal names variables in a stable order.
    #[test]
    fn hylla_env_names_lists_only_set_prefixed_names_sorted() {
        let _guard = crate::lock_env();
        let first = "HYLLA_TEST_ENV_NAMES__A";
        let second = "HYLLA_TEST_ENV_NAMES__B";
        let unprefixed = "TEST_ENV_NAMES_NOT_HYLLA";
        let _second = crate::RestoreVar::set(second, "value-never-read");
        let first_var = crate::RestoreVar::unset(first);
        let _other = crate::RestoreVar::set(unprefixed, "ignored");

        let names = hylla_env_names();
        assert!(names.iter().any(|n| n == second), "{names:?}");
        assert!(!names.iter().any(|n| n == first), "{names:?}");
        assert!(!names.iter().any(|n| n == unprefixed), "{names:?}");
        assert!(names.iter().all(|n| n.starts_with(ENV_PREFIX)), "{names:?}");

        first_var.overwrite("");
        let names = hylla_env_names();
        let a = names
            .iter()
            .position(|n| n == first)
            .expect("set, even empty");
        let b = names.iter().position(|n| n == second).expect("still set");
        assert!(a < b, "{names:?}");
        assert!(names.is_sorted(), "{names:?}");
    }
}
