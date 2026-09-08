//! Declared raw-to-semantic node-type taxonomy for the prompt path.
//!
//! Prompt coverage is measured over USER-DECLARED semantic kinds, so the map
//! from a raw ingest kind onto a semantic kind is a DECLARATION an operator
//! edits, never a compiled fold. A raw kind no layer declares FAILS LOUD naming
//! that kind: passing it through would serve some other type's prompt while
//! reading as success.
//!
//! Key resolution only. WHERE a template BODY comes from is a separate axis;
//! nothing here resolves a body.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::ConfigError;
use crate::cascade::Cascade;
use crate::layered::resolve_layered;
use crate::layers::Layer;
use crate::provenance::Resolved;

/// Built-in default layer declaring the raw-to-semantic taxonomy and, per
/// semantic kind, the actions a registered template is REQUIRED for.
///
/// Ships as an editable declaration an operator picks up and tweaks: a corpus
/// whose parser mints other raw kinds redeclares `prompts.node_types` in TOML
/// and wins over this layer, kind by kind.
///
/// The map is MANY-TO-ONE by design: a walked document root is the same
/// semantic thing whether it arrived as a Markdown file (`doc.File`) or as a
/// paged document (`doc.Doc`), so both declare the same semantic kind.
///
/// A book form takes its OWN `book.*` raw namespace rather than reusing a
/// `doc.*` kind: one raw kind admits exactly one entry, so sharing a raw
/// spelling would force books onto the paper semantic kind. The raw kinds are
/// declared ahead of any emitter — an undeclared kind is a hard failure at
/// enrichment, and a declared kind nothing mints costs nothing.
///
/// The required entries carry the EXPECTED registry key rather than leaving a
/// consumer to derive one. A gate that authors its own pair-to-key table can
/// only prove a pair resolves to SOME registered key, never to the RIGHT one.
pub const PROMPT_TAXONOMY_DEFAULTS_TOML: &str = r#"
[prompts]
node_types = [
  { raw = "code.Function", semantic = "function", required = [{ action = "summarize", key = "code.function" }] },
  { raw = "code.Method", semantic = "method", required = [{ action = "summarize", key = "code.method" }] },
  { raw = "code.Struct", semantic = "struct_or_class", required = [{ action = "summarize", key = "code.struct_or_class" }] },
  { raw = "code.Trait", semantic = "trait_or_interface", required = [{ action = "summarize", key = "code.trait_or_interface" }] },
  { raw = "code.Module", semantic = "module", required = [{ action = "summarize", key = "code.module" }] },
  { raw = "code.File", semantic = "file", required = [{ action = "summarize", key = "code.file" }] },
  { raw = "code.Const", semantic = "const_or_static", required = [{ action = "summarize", key = "code.const_or_static" }] },
  { raw = "code.Macro", semantic = "macro", required = [{ action = "summarize", key = "code.macro" }] },
  { raw = "code.Test", semantic = "test", required = [{ action = "summarize", key = "code.test" }] },
  { raw = "code.ConfigBlock", semantic = "config_block", required = [{ action = "summarize", key = "code.config_block" }] },
  { raw = "code.Package", semantic = "package", required = [{ action = "summarize", key = "code.package" }] },
  { raw = "code.Project", semantic = "project", required = [{ action = "summarize", key = "code.project" }] },
  { raw = "doc.File", semantic = "paper", required = [{ action = "summarize", key = "paper.paper" }] },
  { raw = "doc.Chunk", semantic = "paper_chunk", required = [{ action = "summarize", key = "paper.chunk" }] },
  { raw = "doc.Section", semantic = "paper_section", required = [{ action = "summarize", key = "paper.section" }] },
  { raw = "doc.Page", semantic = "paper_page", required = [{ action = "summarize", key = "paper.page" }] },
  { raw = "doc.Doc", semantic = "paper", required = [{ action = "summarize", key = "paper.paper" }] },
  { raw = "book.Doc", semantic = "book", required = [{ action = "summarize", key = "book.book" }] },
  { raw = "book.Chapter", semantic = "book_chapter", required = [{ action = "summarize", key = "book.chapter" }] },
  { raw = "book.Section", semantic = "book_section", required = [{ action = "summarize", key = "book.section" }] },
  { raw = "book.Chunk", semantic = "book_chunk", required = [{ action = "summarize", key = "book.chunk" }] },
  { raw = "book.Page", semantic = "book_page", required = [{ action = "summarize", key = "book.page" }] },
]
"#;

/// Dotted cascade key for the taxonomy declaration.
const NODE_TYPES_KEY: &str = "prompts.node_types";

/// One declared semantic node type plus the templates it requires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeType {
    /// The semantic kind coverage is measured over.
    pub semantic: String,
    /// Actions this semantic kind must have a registered template for.
    pub required: Vec<RequiredPrompt>,
}

/// A required (semantic kind, action) pair and the registry key it must reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequiredPrompt {
    /// The declared action term — the same vocabulary a consumer resolves on.
    pub action: String,
    /// The registry key this pair MUST resolve to, so a consumer grades mapping
    /// IDENTITY instead of authoring a rival table.
    pub key: String,
}

/// Declaration form: `key` is optional on the wire ONLY so an entry that omits
/// it can be refused by name rather than deserialized into silence.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredRequired {
    action: String,
    key: Option<String>,
}

/// Declaration form of one taxonomy entry, keyed by the RAW ingest kind.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredNodeType {
    raw: String,
    semantic: String,
    #[serde(default)]
    required: Vec<DeclaredRequired>,
}

/// Read the whole declared taxonomy off a cascade, fail-loud + provenance-tracked.
///
/// Absence is [`ConfigError::MissingKey`] and an explicitly empty array is
/// [`ConfigError::EmptyInventory`]: an empty taxonomy covers no kind at all, so
/// every consumer reads it as "nothing applies" rather than as the
/// misconfiguration it is.
///
/// # Errors
///
/// Also [`ConfigError::MissingExpectedPromptKey`] for a required entry naming no
/// expected key, and [`ConfigError::DuplicateNodeType`] when one raw kind is
/// declared twice — the second declaration would otherwise silently win.
pub fn resolve_declared_node_types(
    cascade: &Cascade,
) -> Result<Resolved<BTreeMap<String, NodeType>>, ConfigError> {
    let declared: Resolved<Vec<DeclaredNodeType>> = cascade.resolve(NODE_TYPES_KEY)?;
    if declared.value.is_empty() {
        return Err(ConfigError::EmptyInventory {
            key: NODE_TYPES_KEY.to_owned(),
        });
    }

    let mut map: BTreeMap<String, NodeType> = BTreeMap::new();
    for entry in declared.value {
        let mut required = Vec::with_capacity(entry.required.len());
        for item in entry.required {
            let key = item
                .key
                .ok_or_else(|| ConfigError::MissingExpectedPromptKey {
                    kind: entry.semantic.clone(),
                    action: item.action.clone(),
                })?;
            required.push(RequiredPrompt {
                action: item.action,
                key,
            });
        }
        let raw = entry.raw;
        if map
            .insert(
                raw.clone(),
                NodeType {
                    semantic: entry.semantic,
                    required,
                },
            )
            .is_some()
        {
            return Err(ConfigError::DuplicateNodeType {
                key: NODE_TYPES_KEY.to_owned(),
                raw,
            });
        }
    }
    Ok(Resolved {
        value: map,
        provenance: declared.provenance,
    })
}

/// The shipped defaults read through the SAME reader, so a malformed default
/// declaration fails exactly where an operator's would.
fn builtin_node_types() -> Result<BTreeMap<String, NodeType>, ConfigError> {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(PROMPT_TAXONOMY_DEFAULTS_TOML)?);
    Ok(resolve_declared_node_types(&cascade)?.value)
}

/// Resolve one RAW ingest kind to its declared semantic type, badged with the
/// layer that supplied it.
///
/// Layered per RAW KIND, not per table: a stored row shadows the declaration and
/// the declaration shadows the shipped defaults, but a kind an operator's
/// declaration does not mention still reaches the builtin. Whole-table
/// precedence would make redeclaring one kind silently delete every other.
///
/// `settings` is the settings-layer map passed as a VALUE — this crate reads
/// env and config files, never settings.db.
///
/// # Errors
///
/// [`ConfigError::MissingKey`] naming the raw kind when NO layer declares it.
/// Passing an undeclared kind through would serve another type's template while
/// reading as success, which is exactly the fold this declaration supersedes.
/// Declaration-level failures propagate from [`resolve_declared_node_types`].
pub fn resolve_node_type(
    raw: &str,
    cascade: &Cascade,
    settings: &BTreeMap<String, NodeType>,
) -> Result<Resolved<NodeType>, ConfigError> {
    let declared = resolve_declared_node_types(cascade)?;
    let declaration = declared.value.get(raw).map(|node_type| Resolved {
        value: node_type.clone(),
        provenance: declared.provenance.clone(),
    });
    resolve_layered(
        &format!("{NODE_TYPES_KEY}.{raw}"),
        builtin_node_types()?.remove(raw),
        declaration,
        settings.get(raw).cloned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provenance::Provenance;

    use camino::Utf8PathBuf;

    const RAW: &str = "code.Function";

    fn node_type(semantic: &str, action: &str, key: &str) -> NodeType {
        NodeType {
            semantic: semantic.to_owned(),
            required: vec![RequiredPrompt {
                action: action.to_owned(),
                key: key.to_owned(),
            }],
        }
    }

    /// A file layer declaring OTHER kinds, so the builtin arm is the only thing
    /// that can answer for `RAW`.
    fn file_cascade(toml: &str) -> (tempfile::TempDir, Utf8PathBuf, Cascade) {
        let dir = tempfile::tempdir().unwrap();
        let path = Utf8PathBuf::from_path_buf(dir.path().join("hylla.toml")).unwrap();
        std::fs::write(&path, toml).unwrap();
        let mut cascade = Cascade::new();
        cascade.push(Layer::from_file(&path).unwrap());
        (dir, path, cascade)
    }

    const OTHER_KIND_ONLY: &str = "[prompts]\nnode_types = [{ raw = \"code.Method\", \
         semantic = \"method\", required = [{ action = \"summarize\", key = \"code.method\" }] }]\n";

    /// A cascade carrying ONLY the shipped defaults, so what resolves is what
    /// ships rather than whatever an operator file happens to add.
    fn defaults_cascade() -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(PROMPT_TAXONOMY_DEFAULTS_TOML).expect("valid defaults toml"));
        cascade
    }

    /// ENUMERATES, and says so. The universal counterpart — that the declared
    /// key set equals the prompt registry's key set — cannot be written in this
    /// crate at all: it has zero `hylla-*` dependencies and therefore cannot
    /// name `PromptKind`. A presence check over the container and book kinds is
    /// what is honestly available here; the ranging property lives one crate up.
    #[test]
    fn prompts_taxonomy_declares_the_code_container_and_book_raw_kinds() {
        let cascade = defaults_cascade();

        for raw in [
            "code.Package",
            "code.Project",
            "book.Doc",
            "book.Chapter",
            "book.Section",
            "book.Chunk",
            "book.Page",
        ] {
            let got = resolve_node_type(raw, &cascade, &BTreeMap::new())
                .unwrap_or_else(|err| panic!("{raw} has no declaration route: {err:?}"));

            assert!(
                !got.value.semantic.is_empty(),
                "{raw} resolved to an empty semantic kind"
            );
            let key =
                got.value.required.first().unwrap_or_else(|| {
                    panic!("{raw} requires no template, so nothing selects a body")
                });
            assert!(!key.key.is_empty(), "{raw} names an empty registry key");
        }
    }

    /// RANGES over the shipped declaration: the population is derived at run
    /// time, never listed, so an entry added later is covered without editing
    /// this test.
    ///
    /// STATED LIMIT: this sees the DECLARATION only. It cannot tell whether a
    /// declared key names a body anything registers — that comparison needs a
    /// crate able to see both sides.
    #[test]
    fn prompts_taxonomy_every_shipped_entry_resolves_and_names_a_required_key() {
        let cascade = defaults_cascade();
        let declared = resolve_declared_node_types(&cascade)
            .expect("the shipped declaration parses")
            .value;

        for raw in declared.keys() {
            let got = resolve_node_type(raw, &cascade, &BTreeMap::new())
                .unwrap_or_else(|err| panic!("declared {raw} does not resolve: {err:?}"));

            assert!(
                !got.value.semantic.is_empty(),
                "{raw} declares an empty semantic kind"
            );
            assert!(
                got.value
                    .required
                    .iter()
                    .any(|required| !required.key.is_empty()),
                "{raw} carries no required entry with a non-empty key"
            );
        }
    }

    #[test]
    fn prompts_taxonomy_kind_declared_only_in_the_shipped_defaults_is_badged_default() {
        let (_dir, _path, cascade) = file_cascade(OTHER_KIND_ONLY);

        let got = resolve_node_type(RAW, &cascade, &BTreeMap::new())
            .expect("the builtin is a layer every declaration can fall through to");

        assert_eq!(got.value.semantic, "function");
        assert_eq!(got.provenance, Provenance::Default);
    }

    #[test]
    fn prompts_taxonomy_declaration_layer_shadows_the_builtin_and_reports_the_file() {
        let (_dir, path, cascade) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.Function\", semantic = \"file-fn\", \
             required = [{ action = \"summarize\", key = \"code.function\" }] }]\n",
        );

        let got = resolve_node_type(RAW, &cascade, &BTreeMap::new()).expect("declaration resolves");

        assert_eq!(got.value.semantic, "file-fn");
        assert_eq!(got.provenance, Provenance::File(path));
    }

    #[test]
    fn prompts_taxonomy_settings_map_shadows_every_lower_layer() {
        let (_dir, _path, cascade) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.Function\", semantic = \"file-fn\", \
             required = [{ action = \"summarize\", key = \"code.function\" }] }]\n",
        );
        let settings = BTreeMap::from([(
            RAW.to_owned(),
            node_type("stored-fn", "summarize", "code.function"),
        )]);

        let got = resolve_node_type(RAW, &cascade, &settings).expect("a stored row resolves");

        assert_eq!(got.value.semantic, "stored-fn");
        assert_eq!(
            got.provenance,
            Provenance::Settings("prompts.node_types.code.Function".to_owned())
        );
    }

    /// Ranges over EVERY shipped kind, not a sample: one settings override must
    /// leave each other kind resolving from its own layer, value AND
    /// provenance. Whole-table precedence would let a user who redeclares one
    /// kind silently delete all the rest while the call still reads as success.
    ///
    /// Provenance is asserted per kind alongside the value because this crate's
    /// contract IS provenance — right bytes badged to the wrong layer is the
    /// same defect as wrong bytes.
    fn assert_override_of_one_kind_isolates_every_other(overridden: &str) {
        let builtin = builtin_node_types().expect("the shipped declaration parses");
        let redeclared = "code.Method";
        assert_ne!(
            overridden, redeclared,
            "the two override subjects must be distinct kinds"
        );
        assert!(
            builtin.contains_key(overridden),
            "{overridden} is not a shipped kind, so overriding it proves nothing"
        );
        let (_dir, path, cascade) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.Method\", semantic = \"file-method\", \
             required = [{ action = \"summarize\", key = \"code.method\" }] }]\n",
        );
        let stored = node_type("stored-kind", "summarize", "code.function");
        let settings = BTreeMap::from([(overridden.to_owned(), stored.clone())]);

        for (raw, builtin_value) in &builtin {
            let got = resolve_node_type(raw, &cascade, &settings)
                .unwrap_or_else(|err| panic!("overriding {overridden} deleted {raw}: {err:?}"));

            let (want_value, want_provenance) = if raw == overridden {
                (
                    stored.clone(),
                    Provenance::Settings(format!("{NODE_TYPES_KEY}.{raw}")),
                )
            } else if raw == redeclared {
                (
                    node_type("file-method", "summarize", "code.method"),
                    Provenance::File(path.clone()),
                )
            } else {
                (builtin_value.clone(), Provenance::Default)
            };

            assert_eq!(got.value, want_value, "{raw} resolved from the wrong layer");
            assert_eq!(
                got.provenance, want_provenance,
                "{raw} badged the wrong layer"
            );
        }
    }

    #[test]
    fn prompts_taxonomy_settings_override_of_one_kind_leaves_every_other_kind_on_its_own_layer() {
        assert_override_of_one_kind_isolates_every_other(RAW);
    }

    /// Same property over a kind this droplet ADDED, so the layering is
    /// exercised on the widened population rather than only the old one.
    #[test]
    fn prompts_taxonomy_settings_override_of_a_newly_declared_kind_isolates_every_other_kind() {
        assert_override_of_one_kind_isolates_every_other("book.Chapter");
    }

    /// Cross-declaration guard: a raw kind THIS CRATE's ingest declaration names
    /// as a file root must resolve on the prompt path, or two shipped
    /// declarations disagree and a corpus rooted on a kind we ourselves declare
    /// dies at enrichment on a map we ourselves shipped.
    ///
    /// GAP, stated because a guard that hides its bound is worse than none: this
    /// ranges over the file-root inventory ONLY. The minted universe is larger
    /// and mostly unreachable from here — `code.ImportTarget`, the nine tier-2
    /// `code.<Family>` kinds, `doc.Page`/`doc.Chunk`/`doc.Section`,
    /// `registry.SlotAnchor`, `ci.Workflow`, `build.*` and
    /// `external.RetractionNotice` are minted in `hylla-ingest` with no
    /// declaration this crate can read, and `code.<ParsedBlock.kind>` is
    /// grammar-derived and OPEN, so no closed range over it exists at all.
    /// An omission outside the file-root set is INVISIBLE to this assertion.
    #[test]
    fn prompts_taxonomy_resolves_every_kind_the_ingest_declaration_calls_a_file_root() {
        let mut ingest = Cascade::new();
        ingest.push(Layer::defaults(crate::INGEST_DEFAULTS_TOML).expect("valid defaults toml"));
        let roots = crate::resolve_file_root_kinds(&ingest)
            .expect("the file-root inventory resolves")
            .value;
        let mut taxonomy = Cascade::new();
        taxonomy.push(Layer::defaults(PROMPT_TAXONOMY_DEFAULTS_TOML).expect("valid defaults toml"));

        let unmapped: Vec<&String> = roots
            .iter()
            .filter(|raw| resolve_node_type(raw, &taxonomy, &BTreeMap::new()).is_err())
            .collect();

        assert!(
            unmapped.is_empty(),
            "declared file roots with no declared semantic kind: {unmapped:?}"
        );
    }

    #[test]
    fn prompts_taxonomy_kind_in_no_layer_fails_loud_naming_that_raw_kind() {
        let (_dir, _path, cascade) = file_cascade(OTHER_KIND_ONLY);

        let err = resolve_node_type("code.Widget", &cascade, &BTreeMap::new())
            .expect_err("an undeclared raw kind is never passed through");

        match &err {
            ConfigError::MissingKey(key) => {
                assert_eq!(key, "prompts.node_types.code.Widget");
            }
            other => panic!("expected MissingKey, got {other:?}"),
        }
        assert!(
            err.to_string().contains("code.Widget"),
            "the rendered error must name the raw kind: {err}"
        );
    }

    #[test]
    fn prompts_taxonomy_explicitly_empty_declaration_is_an_empty_inventory() {
        let (_dir, _path, cascade) = file_cascade("[prompts]\nnode_types = []\n");

        let err = resolve_node_type(RAW, &cascade, &BTreeMap::new())
            .expect_err("an empty taxonomy covers nothing");

        assert!(
            matches!(&err, ConfigError::EmptyInventory { key } if key == NODE_TYPES_KEY),
            "got {err:?}"
        );
    }

    #[test]
    fn prompts_taxonomy_absent_key_is_a_missing_key_naming_the_dotted_key() {
        let (_dir, _path, cascade) = file_cascade("[prompts]\nunrelated = 1\n");

        let err = resolve_node_type(RAW, &cascade, &BTreeMap::new())
            .expect_err("no declaration at all is loud");

        assert!(
            matches!(&err, ConfigError::MissingKey(key) if key == NODE_TYPES_KEY),
            "got {err:?}"
        );
    }

    /// Accept-versus-control on the EXPECTED KEY: both declarations resolve and
    /// both name a plausible registry key, so only reading the key off the
    /// resolved value distinguishes them. A consumer deriving its own key would
    /// grade both identically.
    #[test]
    fn prompts_taxonomy_required_entry_carries_the_expected_key_off_the_resolved_value() {
        let (_dir, _path, accept) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.Function\", semantic = \"function\", \
             required = [{ action = \"summarize\", key = \"code.function\" }] }]\n",
        );
        let (_dir2, _path2, control) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.Function\", semantic = \"function\", \
             required = [{ action = \"summarize\", key = \"code.module\" }] }]\n",
        );

        let accepted = resolve_node_type(RAW, &accept, &BTreeMap::new()).unwrap();
        let controlled = resolve_node_type(RAW, &control, &BTreeMap::new()).unwrap();

        assert_eq!(
            accepted.value.required,
            vec![RequiredPrompt {
                action: "summarize".to_owned(),
                key: "code.function".to_owned(),
            }]
        );
        assert_eq!(controlled.value.required[0].key, "code.module");
        assert_eq!(accepted.value.semantic, controlled.value.semantic);
    }

    #[test]
    fn prompts_taxonomy_required_entry_without_an_expected_key_fails_loud_naming_the_pair() {
        let (_dir, _path, cascade) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.Function\", semantic = \"function\", \
             required = [{ action = \"summarize\" }] }]\n",
        );

        let err = resolve_node_type(RAW, &cascade, &BTreeMap::new())
            .expect_err("an entry resolving to something unstated is ungradable");

        assert!(
            matches!(
                &err,
                ConfigError::MissingExpectedPromptKey { kind, action }
                    if kind == "function" && action == "summarize"
            ),
            "got {err:?}"
        );
    }

    #[test]
    fn prompts_taxonomy_duplicate_raw_kind_is_refused_rather_than_silently_shadowed() {
        let (_dir, _path, cascade) = file_cascade(
            "[prompts]\nnode_types = [\
             { raw = \"code.Function\", semantic = \"one\" }, \
             { raw = \"code.Function\", semantic = \"two\" }]\n",
        );

        let err = resolve_node_type(RAW, &cascade, &BTreeMap::new())
            .expect_err("a second declaration of one kind would silently win");

        assert!(
            matches!(&err, ConfigError::DuplicateNodeType { raw, .. } if raw == RAW),
            "got {err:?}"
        );
    }
}
