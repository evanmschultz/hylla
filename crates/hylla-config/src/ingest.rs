//! Ingest inventory declarations, resolved through the ONE config cascade
//! (defaults < TOML < env), each value carrying [`crate::provenance::Provenance`].

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::provenance::Resolved;

/// Built-in default layer declaring which node kinds ROOT a walked file.
///
/// A file-root kind is one whose `NodeCore.name` IS the walked relative path
/// verbatim, so an inventory keyed on walked paths can match it back to the
/// file it came from. Kinds naming anything else — a page index, a chunk
/// ordinal, a stable slug — would never match and must stay out.
///
/// Ships as a declaration, not compiled behaviour: an operator whose corpus
/// mints other path-named kinds overrides `ingest.file_root_kinds` in TOML and
/// wins over this layer.
pub const INGEST_DEFAULTS_TOML: &str = "\
[ingest]
file_root_kinds = [\"file.Source\", \"doc.File\", \"doc.Doc\", \"plain-text.File\", \"jsonl.File\", \"dotenv.File\"]
";

/// Dotted cascade key for the file-root inventory.
const FILE_ROOT_KINDS_KEY: &str = "ingest.file_root_kinds";

/// Resolve the file-root kind inventory, fail-loud + provenance-tracked.
///
/// Absence is [`ConfigError::MissingKey`] and an explicitly empty array is
/// [`ConfigError::EmptyInventory`]: an empty inventory silently matches
/// nothing, which reads as "no limit" at every consumer rather than as the
/// misconfiguration it is. A non-array (an env var can only carry a scalar) or
/// a non-string element surfaces as the typed [`ConfigError::Deserialize`] the
/// cascade already produces — every failure mode typed, none coerced.
pub fn resolve_file_root_kinds(cascade: &Cascade) -> Result<Resolved<Vec<String>>, ConfigError> {
    let resolved: Resolved<Vec<String>> = cascade.resolve(FILE_ROOT_KINDS_KEY)?;
    if resolved.value.is_empty() {
        return Err(ConfigError::EmptyInventory {
            key: FILE_ROOT_KINDS_KEY.to_owned(),
        });
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::Layer;
    use crate::provenance::Provenance;

    fn defaults_cascade() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(INGEST_DEFAULTS_TOML).expect("valid defaults toml"));
        c
    }

    #[test]
    fn defaults_declare_the_path_named_kinds_with_default_provenance() {
        let kinds = resolve_file_root_kinds(&defaults_cascade()).expect("defaults resolve");

        assert_eq!(
            kinds.value,
            vec![
                "file.Source",
                "doc.File",
                "doc.Doc",
                "plain-text.File",
                "jsonl.File",
                "dotenv.File"
            ]
        );
        assert_eq!(kinds.provenance, Provenance::Default);
    }

    /// Lockstep guard against the mint sites: `file.Source`
    /// (`hylla-ingest/src/builder/code.rs` `file_node`), `doc.File`
    /// (`builder/doc.rs` `file_node`), `doc.Doc` (`builder/docload.rs`
    /// `doc_node`) and the three text-route file kinds (`builder/plain.rs`
    /// `build_pieces`) all set `name: file_segment`. The excluded kinds do
    /// not — `doc.Page` is `page-{index}`, `doc.Chunk` and `plain-text.Chunk` a
    /// chunk ordinal, `jsonl.Record` a line, `dotenv.Variable` a variable name,
    /// `registry.SlotAnchor` a stable slug — so admitting one would key the
    /// inventory on a name no walked path can equal.
    #[test]
    fn defaults_exclude_kinds_whose_name_is_not_the_walked_path() {
        let kinds = resolve_file_root_kinds(&defaults_cascade()).unwrap().value;

        for excluded in [
            "doc.Page",
            "doc.Chunk",
            "plain-text.Chunk",
            "jsonl.Record",
            "dotenv.Variable",
            "registry.SlotAnchor",
        ] {
            assert!(
                !kinds.contains(&excluded.to_owned()),
                "{excluded} does not name its walked path"
            );
        }
    }

    #[test]
    fn a_more_specific_layer_overrides_the_inventory_and_reports_its_provenance() {
        let mut c = defaults_cascade();
        c.push(Layer::from_row_values([(
            "ingest".to_owned(),
            [(
                "ingest.file_root_kinds".to_owned(),
                toml::Value::Array(vec![toml::Value::String("file.Source".into())]),
            )],
        )]));
        let kinds = resolve_file_root_kinds(&c).unwrap();

        assert_eq!(kinds.value, vec!["file.Source"]);
        assert_eq!(kinds.provenance, Provenance::Settings("ingest".into()));
    }

    #[test]
    fn absent_key_is_a_loud_missing_key_never_an_empty_inventory() {
        let mut c = Cascade::new();
        c.push(Layer::defaults("[ingest]\nunrelated = 1\n").unwrap());

        let err = resolve_file_root_kinds(&c).unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(key) if key == "ingest.file_root_kinds"));
    }

    #[test]
    fn explicitly_empty_declaration_is_a_loud_error() {
        let mut c = defaults_cascade();
        c.push(Layer::defaults("[ingest]\nfile_root_kinds = []\n").unwrap());

        let err = resolve_file_root_kinds(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::EmptyInventory { key } if key == "ingest.file_root_kinds")
        );
    }

    /// `layers::infer_value` can only produce a bool/integer/float/string
    /// scalar, so the env layer structurally cannot carry an array. It must
    /// fail loud rather than resolve to a one-element or empty list.
    #[test]
    fn env_form_cannot_declare_an_array_and_fails_loud() {
        let mut c = defaults_cascade();
        c.push(Layer::from_pairs(
            vec![(
                "HYLLA_INGEST__FILE_ROOT_KINDS".to_owned(),
                "file.Source".to_owned(),
            )]
            .into_iter(),
        ));

        let err = resolve_file_root_kinds(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::Deserialize { key, .. } if key == "ingest.file_root_kinds")
        );
    }

    #[test]
    fn non_string_element_is_a_loud_deserialize_error() {
        let mut c = Cascade::new();
        c.push(Layer::defaults("[ingest]\nfile_root_kinds = [\"file.Source\", 42]\n").unwrap());

        let err = resolve_file_root_kinds(&c).unwrap_err();
        assert!(
            matches!(err, ConfigError::Deserialize { key, .. } if key == "ingest.file_root_kinds")
        );
    }
}
