//! Declared raw-to-semantic node-type taxonomy for the prompt path.
//!
//! Prompt coverage is measured over USER-DECLARED semantic kinds, so the map
//! from a raw ingest kind onto a semantic kind is a DECLARATION an operator
//! edits, never a compiled fold. A raw kind no layer declares, and whose
//! namespace declares no fallback, FAILS LOUD naming that kind: passing it
//! through would serve some other type's prompt while reading as success.
//!
//! Key resolution only. WHERE a template BODY comes from is a separate axis;
//! nothing here resolves a body.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8Path;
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
/// A `required` entry is a body the ingest gate demands only of an ingest whose
/// walk plans that kind, so an entry declared ahead of its emitter costs no
/// profile anything.
///
/// The required entries carry the EXPECTED registry key rather than leaving a
/// consumer to derive one. A gate that authors its own pair-to-key table can
/// only prove a pair resolves to SOME registered key, never to the RIGHT one.
///
/// One entry per namespace may spell its raw kind `<namespace>.*`, declaring a
/// FALLBACK the reader consults only after the exact lookup misses. It exists
/// for the kinds the per-language unit declaration classes GRAPH-ONLY — an
/// interstitial run, a `let`, a struct field — which are never summarized and so
/// owe no template. That is why it requires none, and why requiring one of it
/// would demand a prompt for a node no agent is ever offered. A namespace
/// declaring NO fallback keeps the loud refusal: `doc.*` is minted by our own
/// builders and is a closed set, so an unexpected kind there is a defect to
/// surface rather than a kind to absorb.
///
/// A SUMMARIZED kind therefore needs its own exact entry, and the spelling that
/// counts is the one the code builder mints — `code.<grammar node kind>`, which
/// is the GRAMMAR's name (`function_item`, `method_elem`, `rule_set`), never a
/// semantic one. The per-language entries below are the units and containers the
/// shipped unit declaration names, kind for kind. The per-file holder
/// (`file.Source`) sits outside that namespace: a file is not a language unit,
/// so no grammar spelling reaches it. Above the file the builder mints
/// `container.artifact` and `container.<declared label>`; the label is the
/// user's word for the grouping, so it takes a namespace fallback rather than an
/// exact entry no declaration can be enumerated ahead of.
///
/// Several grammars spell one job differently and several spell different jobs
/// alike, so the mapping is MANY-TO-ONE onto a language-neutral semantic set: a
/// Rust `function_item`, a Go `function_declaration` and a JS `arrow_function`
/// are one job. A UNIT and a CONTAINER are NOT: a unit embeds its own content and
/// its summary describes that content, while a container embeds only a summary
/// that synthesizes its members, so they take separate semantic kinds and
/// separate bodies rather than one body reused.
///
/// `doc.File`/`doc.Section` are the markdown spine — the runner builds them for
/// `Lang::Markdown` alone — so they take markdown's own kinds. The paged spine
/// (`doc.Doc`/`doc.Page`/`doc.Chunk`) is what a paper ingests as.
///
/// The text routes a declared file rule picks (DL-386) — the opt-in
/// plain-text split, `.jsonl` and an env template — each take a file kind
/// and a piece kind of their own, since a size-cut chunk, a JSON record and a
/// documented variable ask different things of a summary.
pub const PROMPT_TAXONOMY_DEFAULTS_TOML: &str = r#"
[prompts]
node_types = [
  { raw = "file.Source", semantic = "file", required = [{ action = "summarize", key = "code.file" }] },
  { raw = "code.Package", semantic = "package", required = [{ action = "summarize", key = "code.package" }] },
  { raw = "code.Project", semantic = "project", required = [{ action = "summarize", key = "code.project" }] },

  { raw = "code.const_item", semantic = "const_or_static", required = [{ action = "summarize", key = "code.const_or_static" }] },
  { raw = "code.static_item", semantic = "const_or_static", required = [{ action = "summarize", key = "code.const_or_static" }] },
  { raw = "code.enum_item", semantic = "enumeration", required = [{ action = "summarize", key = "code.enumeration" }] },
  { raw = "code.function_item", semantic = "function", required = [{ action = "summarize", key = "code.function" }] },
  { raw = "code.function_signature_item", semantic = "signature", required = [{ action = "summarize", key = "code.signature" }] },
  { raw = "code.macro_definition", semantic = "macro", required = [{ action = "summarize", key = "code.macro" }] },
  { raw = "code.struct_item", semantic = "struct_or_class", required = [{ action = "summarize", key = "code.struct_or_class" }] },
  { raw = "code.union_item", semantic = "struct_or_class", required = [{ action = "summarize", key = "code.struct_or_class" }] },
  { raw = "code.type_item", semantic = "type_alias", required = [{ action = "summarize", key = "code.type_alias" }] },
  { raw = "code.foreign_mod_item", semantic = "foreign_block", required = [{ action = "summarize", key = "code.foreign_block" }] },
  { raw = "code.impl_item", semantic = "impl_block", required = [{ action = "summarize", key = "code.impl_block" }] },
  { raw = "code.mod_item", semantic = "module", required = [{ action = "summarize", key = "code.module" }] },
  { raw = "code.trait_item", semantic = "trait_or_interface", required = [{ action = "summarize", key = "code.trait_or_interface" }] },

  { raw = "code.function_declaration", semantic = "function", required = [{ action = "summarize", key = "code.function" }] },
  { raw = "code.method_declaration", semantic = "method", required = [{ action = "summarize", key = "code.method" }] },
  { raw = "code.method_elem", semantic = "signature", required = [{ action = "summarize", key = "code.signature" }] },
  { raw = "code.type_declaration", semantic = "type_declaration", required = [{ action = "summarize", key = "code.type_declaration" }] },

  { raw = "code.arrow_function", semantic = "function", required = [{ action = "summarize", key = "code.function" }] },
  { raw = "code.function_expression", semantic = "function", required = [{ action = "summarize", key = "code.function" }] },
  { raw = "code.generator_function", semantic = "generator", required = [{ action = "summarize", key = "code.generator" }] },
  { raw = "code.generator_function_declaration", semantic = "generator", required = [{ action = "summarize", key = "code.generator" }] },
  { raw = "code.method_definition", semantic = "method", required = [{ action = "summarize", key = "code.method" }] },
  { raw = "code.class_static_block", semantic = "static_init", required = [{ action = "summarize", key = "code.static_init" }] },
  { raw = "code.abstract_method_signature", semantic = "signature", required = [{ action = "summarize", key = "code.signature" }] },
  { raw = "code.construct_signature", semantic = "signature", required = [{ action = "summarize", key = "code.signature" }] },
  { raw = "code.function_signature", semantic = "signature", required = [{ action = "summarize", key = "code.signature" }] },
  { raw = "code.method_signature", semantic = "signature", required = [{ action = "summarize", key = "code.signature" }] },
  { raw = "code.enum_declaration", semantic = "enumeration", required = [{ action = "summarize", key = "code.enumeration" }] },
  { raw = "code.type_alias_declaration", semantic = "type_alias", required = [{ action = "summarize", key = "code.type_alias" }] },
  { raw = "code.class", semantic = "class", required = [{ action = "summarize", key = "code.class" }] },
  { raw = "code.class_declaration", semantic = "class", required = [{ action = "summarize", key = "code.class" }] },
  { raw = "code.abstract_class_declaration", semantic = "class", required = [{ action = "summarize", key = "code.class" }] },
  { raw = "code.interface_declaration", semantic = "trait_or_interface", required = [{ action = "summarize", key = "code.trait_or_interface" }] },
  { raw = "code.internal_module", semantic = "module", required = [{ action = "summarize", key = "code.module" }] },
  { raw = "code.module", semantic = "module", required = [{ action = "summarize", key = "code.module" }] },

  { raw = "code.function_definition", semantic = "function", required = [{ action = "summarize", key = "code.function" }] },
  { raw = "code.class_definition", semantic = "class", required = [{ action = "summarize", key = "code.class" }] },

  { raw = "code.enum_specifier", semantic = "enumeration", required = [{ action = "summarize", key = "code.enumeration" }] },
  { raw = "code.struct_specifier", semantic = "struct_or_class", required = [{ action = "summarize", key = "code.struct_or_class" }] },
  { raw = "code.class_specifier", semantic = "class", required = [{ action = "summarize", key = "code.class" }] },
  { raw = "code.type_definition", semantic = "type_alias", required = [{ action = "summarize", key = "code.type_alias" }] },
  { raw = "code.alias_declaration", semantic = "type_alias", required = [{ action = "summarize", key = "code.type_alias" }] },
  { raw = "code.preproc_function_def", semantic = "macro", required = [{ action = "summarize", key = "code.macro" }] },
  { raw = "code.concept_definition", semantic = "type_declaration", required = [{ action = "summarize", key = "code.type_declaration" }] },
  { raw = "code.namespace_definition", semantic = "module", required = [{ action = "summarize", key = "code.module" }] },
  { raw = "code.namespace_declaration", semantic = "module", required = [{ action = "summarize", key = "code.module" }] },

  { raw = "code.constructor_declaration", semantic = "method", required = [{ action = "summarize", key = "code.method" }] },
  { raw = "code.property_declaration", semantic = "method", required = [{ action = "summarize", key = "code.method" }] },
  { raw = "code.delegate_declaration", semantic = "signature", required = [{ action = "summarize", key = "code.signature" }] },
  { raw = "code.record_declaration", semantic = "struct_or_class", required = [{ action = "summarize", key = "code.struct_or_class" }] },
  { raw = "code.struct_declaration", semantic = "struct_or_class", required = [{ action = "summarize", key = "code.struct_or_class" }] },

  { raw = "code.method", semantic = "method", required = [{ action = "summarize", key = "code.method" }] },
  { raw = "code.singleton_method", semantic = "method", required = [{ action = "summarize", key = "code.method" }] },
  { raw = "code.singleton_class", semantic = "class", required = [{ action = "summarize", key = "code.class" }] },

  { raw = "code.rule_set", semantic = "style_rule", required = [{ action = "summarize", key = "code.style_rule" }] },
  { raw = "code.table", semantic = "config_block", required = [{ action = "summarize", key = "code.config_block" }] },

  { raw = "code.*", semantic = "code_block", required = [] },

  { raw = "container.artifact", semantic = "project", required = [{ action = "summarize", key = "code.project" }] },
  { raw = "container.*", semantic = "package", required = [{ action = "summarize", key = "code.package" }] },

  { raw = "doc.File", semantic = "markdown_document", required = [{ action = "summarize", key = "markdown.document" }] },
  { raw = "doc.Section", semantic = "markdown_section", required = [{ action = "summarize", key = "markdown.section" }] },
  { raw = "doc.Chunk", semantic = "paper_chunk", required = [{ action = "summarize", key = "paper.chunk" }] },
  { raw = "doc.Page", semantic = "paper_page", required = [{ action = "summarize", key = "paper.page" }] },
  { raw = "doc.Doc", semantic = "paper", required = [{ action = "summarize", key = "paper.paper" }] },

  { raw = "plain-text.File", semantic = "plain_text_file", required = [{ action = "summarize", key = "plain-text.file" }] },
  { raw = "plain-text.Chunk", semantic = "plain_text_chunk", required = [{ action = "summarize", key = "plain-text.chunk" }] },
  { raw = "jsonl.File", semantic = "jsonl_file", required = [{ action = "summarize", key = "jsonl.file" }] },
  { raw = "jsonl.Record", semantic = "jsonl_record", required = [{ action = "summarize", key = "jsonl.record" }] },
  { raw = "dotenv.File", semantic = "env_template", required = [{ action = "summarize", key = "dotenv.file" }] },
  { raw = "dotenv.Variable", semantic = "env_variable", required = [{ action = "summarize", key = "dotenv.variable" }] },
]
"#;

/// Dotted cascade key for the taxonomy declaration.
const NODE_TYPES_KEY: &str = "prompts.node_types";

/// Raw-kind suffix reserving an entry as its namespace's fallback. No grammar
/// spells a node kind this way, so the reservation cannot collide with a real
/// kind an operator might want to declare exactly.
const NAMESPACE_FALLBACK_SUFFIX: &str = "*";

/// The fallback key for `raw`, or `None` when `raw` carries no namespace at all
/// — a bare kind belongs to no declared namespace and so reaches no fallback.
fn namespace_fallback_key(raw: &str) -> Option<String> {
    let (namespace, _) = raw.split_once('.')?;
    Some(format!("{namespace}.{NAMESPACE_FALLBACK_SUFFIX}"))
}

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
///
/// Memoized because the input is a compiled constant: a second parse can only
/// produce the same table, and this is read once per KIND by a resolver the
/// enrichment path runs once per node. A parse failure caches nothing, so the
/// error still surfaces on every call.
fn builtin_node_types() -> Result<&'static BTreeMap<String, NodeType>, ConfigError> {
    static BUILTIN: std::sync::OnceLock<BTreeMap<String, NodeType>> = std::sync::OnceLock::new();
    if let Some(built) = BUILTIN.get() {
        return Ok(built);
    }
    let built = resolve_declared_node_types(&defaults_only_cascade()?)?.value;
    Ok(BUILTIN.get_or_init(|| built))
}

/// The shipped declaration PARSED, memoized on the same grounds as
/// [`builtin_node_types`]: the input is a `&'static str` compiled into the
/// binary, so no edit can reach it and a second parse can only agree with the
/// first.
fn defaults_layer() -> Result<&'static Layer, ConfigError> {
    static PARSED: std::sync::OnceLock<Layer> = std::sync::OnceLock::new();
    if let Some(layer) = PARSED.get() {
        return Ok(layer);
    }
    let layer = Layer::defaults(PROMPT_TAXONOMY_DEFAULTS_TOML)?;
    Ok(PARSED.get_or_init(|| layer))
}

/// A cascade carrying the shipped taxonomy declaration alone.
fn defaults_only_cascade() -> Result<Cascade, ConfigError> {
    let mut cascade = Cascade::new();
    cascade.push(defaults_layer()?.clone());
    Ok(cascade)
}

/// The taxonomy's RESTART-SCOPED layers, read once: the shipped declaration,
/// `file_path` and the process environment.
///
/// Split from the stored layer because the two have different LIFETIMES. A
/// config file and the process environment are fixed for the life of a process
/// — reaching either needs a restart — while a stored row is honoured on the
/// next resolution. Re-reading the file per resolution put a blocking
/// `read_to_string` and a TOML parse on a path that runs once per NODE and could
/// not observe an edit anyway.
#[derive(Debug, Clone)]
pub struct DeclaredTaxonomy {
    declared: Resolved<BTreeMap<String, NodeType>>,
    /// Whether no layer above the compiled defaults supplied the key, which is
    /// what makes a stored-row-free union answerable from the memo.
    shipped_only: bool,
}

impl DeclaredTaxonomy {
    /// Reads the shipped declaration, `file_path` and the environment.
    ///
    /// # Errors
    /// [`ConfigError`] when any of those layers does not read.
    pub fn resolve(file_path: Option<&Utf8Path>) -> Result<Self, ConfigError> {
        let env = Layer::from_env();
        let shipped_only = file_path.is_none() && !env.entries.contains_key(NODE_TYPES_KEY);
        let mut cascade = defaults_only_cascade()?;
        if let Some(path) = file_path {
            cascade.push(Layer::from_file(path)?);
        }
        cascade.push(env);
        Ok(Self {
            declared: resolve_declared_node_types(&cascade)?,
            shipped_only,
        })
    }

    /// The union over these layers plus `settings`, the one layer that may have
    /// changed since [`Self::resolve`].
    ///
    /// # Errors
    /// [`ConfigError`] when a kind does not layer.
    pub fn union(
        &self,
        settings: &BTreeMap<String, NodeType>,
    ) -> Result<BTreeMap<String, Resolved<NodeType>>, ConfigError> {
        if self.shipped_only && settings.is_empty() {
            return Ok(builtin_union()?.clone());
        }
        layered_node_type_union(&self.declared, settings)
    }
}

/// The node-type union over every layer that can carry one: the shipped
/// declaration, `file_path`, the environment and the stored rows.
///
/// For a caller resolving ONCE. A caller that resolves repeatedly holds a
/// [`DeclaredTaxonomy`] instead, so the file and the environment are read once
/// and only the stored layer is re-read.
///
/// The shipped declaration is a `&'static str` compiled into the binary, so when
/// NO live layer supplies the key the answer is a constant and comes from the
/// memo; the moment one does — a file, an env entry, a stored row — the full
/// cascade runs, including its fail-loud refusal of a malformed declaration.
///
/// # Errors
/// [`ConfigError`] when the shipped declaration or any live layer does not read.
pub fn resolve_prompt_taxonomy(
    file_path: Option<&Utf8Path>,
    settings: &BTreeMap<String, NodeType>,
) -> Result<BTreeMap<String, Resolved<NodeType>>, ConfigError> {
    if file_path.is_none()
        && settings.is_empty()
        && !Layer::from_env().entries.contains_key(NODE_TYPES_KEY)
    {
        return Ok(builtin_union()?.clone());
    }
    DeclaredTaxonomy::resolve(file_path)?.union(settings)
}

/// The union over the shipped declaration alone, memoized: with no layer above
/// it and no stored row, [`resolve_all_node_types`] is a function of a compiled
/// constant and re-deriving it per node re-derives the same table.
fn builtin_union() -> Result<&'static BTreeMap<String, Resolved<NodeType>>, ConfigError> {
    static UNION: std::sync::OnceLock<BTreeMap<String, Resolved<NodeType>>> =
        std::sync::OnceLock::new();
    if let Some(built) = UNION.get() {
        return Ok(built);
    }
    let built = layered_node_type_union(
        &resolve_declared_node_types(&defaults_only_cascade()?)?,
        &BTreeMap::new(),
    )?;
    Ok(UNION.get_or_init(|| built))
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
/// EXACT before FALLBACK, across all three layers: the namespace fallback is
/// consulted only once no layer names `raw` itself. Consulting it first would
/// leave every exact entry dead while every lookup still reported success.
///
/// # Errors
///
/// [`ConfigError::MissingKey`] naming the raw kind when no layer declares it and
/// its namespace declares no fallback. Passing an undeclared kind through would
/// serve another type's template while reading as success, which is exactly the
/// fold this declaration supersedes. Declaration-level failures propagate from
/// [`resolve_declared_node_types`].
pub fn resolve_node_type(
    raw: &str,
    cascade: &Cascade,
    settings: &BTreeMap<String, NodeType>,
) -> Result<Resolved<NodeType>, ConfigError> {
    layer_one_kind(raw, &resolve_declared_node_types(cascade)?, settings)
}

/// The per-key layering of [`resolve_node_type`], over a declaration table the
/// caller already resolved.
///
/// Split out so an enumerating caller resolves the cascade ONCE rather than once
/// per kind: the declaration read is the whole cost, and there are as many kinds
/// as the taxonomy declares.
fn layer_one_kind(
    raw: &str,
    declared: &Resolved<BTreeMap<String, NodeType>>,
    settings: &BTreeMap<String, NodeType>,
) -> Result<Resolved<NodeType>, ConfigError> {
    let builtin = builtin_node_types()?;

    let mut keys = vec![raw.to_owned()];
    if let Some(fallback) = namespace_fallback_key(raw)
        && fallback != raw
    {
        keys.push(fallback);
    }

    for key in &keys {
        let declaration = declared.value.get(key).map(|node_type| Resolved {
            value: node_type.clone(),
            provenance: declared.provenance.clone(),
        });
        let builtin_value = builtin.get(key).cloned();
        let stored = settings.get(key).cloned();
        if declaration.is_none() && builtin_value.is_none() && stored.is_none() {
            continue;
        }
        return resolve_layered(
            &format!("{NODE_TYPES_KEY}.{key}"),
            builtin_value,
            declaration,
            stored,
        );
    }

    // Names the RAW kind, never the fallback key it reached for: the caller
    // holds the former and would have to guess the latter.
    Err(ConfigError::MissingKey(format!("{NODE_TYPES_KEY}.{raw}")))
}

/// Every raw kind ANY layer declares, each resolved through the same per-kind
/// layering [`resolve_node_type`] applies.
///
/// The UNION, never one layer's table. `prompts.node_types` resolves whole-table
/// from the cascade, so a file declaring one kind would answer for the whole key
/// — an enumerating consumer would then see one kind while a per-kind lookup
/// still answered for every shipped one, and the two readers would disagree
/// about what the taxonomy contains.
///
/// TAKES THE CASCADE IT IS GIVEN. No memo lives here: a caller's cascade can
/// carry a DEFAULTS layer of its own, which badges `Default` exactly as the
/// shipped one does, so a provenance test cannot tell the two apart and
/// answering from the shipped memo drops the caller's declaration — while
/// [`resolve_node_type`] reads it. The memo belongs to
/// [`resolve_prompt_taxonomy`], which BUILDS its own cascade and therefore knows
/// when the answer is a function of the compiled constant alone.
///
/// # Errors
///
/// As [`resolve_declared_node_types`]; a key drawn from the union always
/// resolves, so no [`ConfigError::MissingKey`] can arise here.
pub fn resolve_all_node_types(
    cascade: &Cascade,
    settings: &BTreeMap<String, NodeType>,
) -> Result<BTreeMap<String, Resolved<NodeType>>, ConfigError> {
    layered_node_type_union(&resolve_declared_node_types(cascade)?, settings)
}

/// [`resolve_all_node_types`] over a declaration table the caller resolved.
fn layered_node_type_union(
    declared: &Resolved<BTreeMap<String, NodeType>>,
    settings: &BTreeMap<String, NodeType>,
) -> Result<BTreeMap<String, Resolved<NodeType>>, ConfigError> {
    let mut raws: BTreeSet<String> = builtin_node_types()?.keys().cloned().collect();
    raws.extend(declared.value.keys().cloned());
    raws.extend(settings.keys().cloned());

    let mut out = BTreeMap::new();
    for raw in raws {
        let resolved = layer_one_kind(&raw, declared, settings)?;
        out.insert(raw, resolved);
    }
    Ok(out)
}

/// One RAW kind's answer out of an already-resolved union — EXACT before the
/// namespace fallback, the same order [`resolve_node_type`] applies.
///
/// For a caller holding the union: re-resolving every layer per lookup costs a
/// full declaration read per kind, and the enrichment path does that once per
/// node. A union built by [`resolve_all_node_types`] has the per-key layering
/// already applied, so the only rule left is which key to read.
///
/// # Errors
///
/// [`ConfigError::MissingKey`] naming the RAW kind when the union carries
/// neither it nor its namespace fallback — the caller holds the former and would
/// have to guess the latter.
pub fn node_type_from_union<'a>(
    raw: &str,
    union: &'a BTreeMap<String, Resolved<NodeType>>,
) -> Result<&'a Resolved<NodeType>, ConfigError> {
    if let Some(exact) = union.get(raw) {
        return Ok(exact);
    }
    if let Some(fallback) = namespace_fallback_key(raw)
        && let Some(resolved) = union.get(&fallback)
    {
        return Ok(resolved);
    }
    Err(ConfigError::MissingKey(format!("{NODE_TYPES_KEY}.{raw}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provenance::Provenance;

    use camino::Utf8PathBuf;

    const RAW: &str = "code.function_item";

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

    const OTHER_KIND_ONLY: &str = "[prompts]\nnode_types = [{ raw = \"code.method_definition\", \
         semantic = \"method\", required = [{ action = \"summarize\", key = \"code.method\" }] }]\n";

    /// A cascade carrying ONLY the shipped defaults, so what resolves is what
    /// ships rather than whatever an operator file happens to add.
    fn defaults_cascade() -> Cascade {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(PROMPT_TAXONOMY_DEFAULTS_TOML).expect("valid defaults toml"));
        cascade
    }

    /// THE MEMO'S BOUNDARY. `resolve_prompt_taxonomy` answers from a memo only
    /// while NO live layer supplies the key; the environment is one such layer,
    /// and it is the one no other test covers.
    ///
    /// An env declaration reaches the cascade and is REFUSED there — the
    /// environment carries scalars and this key is an array of tables — so the
    /// property asserted is that it is SEEN, never that it works. The control is
    /// the identical call with the variable unset, which must resolve.
    #[test]
    fn an_env_declaration_is_seen_rather_than_answered_from_the_memo() {
        let _guard = crate::lock_env();
        let settings = BTreeMap::new();
        assert!(
            resolve_prompt_taxonomy(None, &settings).is_ok(),
            "the control must resolve, or the refusal below proves nothing"
        );

        let _restore = crate::RestoreVar::set("HYLLA_PROMPTS__NODE_TYPES", "not-an-array");
        assert!(
            resolve_prompt_taxonomy(None, &settings).is_err(),
            "an env declaration was answered from the memo instead of being read"
        );
    }

    /// A stored row is the other live layer, and it must reach the union rather
    /// than be dropped by the memo's fast path.
    #[test]
    fn a_stored_row_is_seen_rather_than_answered_from_the_memo() {
        let _guard = crate::lock_env();
        let raw = "widget.Thing";
        assert!(
            !resolve_prompt_taxonomy(None, &BTreeMap::new())
                .expect("the shipped union resolves")
                .contains_key(raw),
            "{raw} already ships, so declaring it proves nothing"
        );

        let stored = BTreeMap::from([(
            raw.to_owned(),
            NodeType {
                semantic: "widget".to_owned(),
                required: vec![RequiredPrompt {
                    action: "summarize".to_owned(),
                    key: "widget.thing".to_owned(),
                }],
            },
        )]);
        assert!(
            resolve_prompt_taxonomy(None, &stored)
                .expect("the stored layer resolves")
                .contains_key(raw),
            "a stored row was dropped by the memo's fast path"
        );
    }

    /// ENUMERATES, and says so. The universal counterpart — that every declared
    /// key reaches a seeded body — cannot be written in this crate at all: it
    /// has zero `hylla-*` dependencies and so cannot reach the declared registry
    /// those bodies live in. A presence check over the container and document
    /// kinds is what is honestly available here; the ranging property lives
    /// where the registry does, over a seeded `settings.db`.
    #[test]
    fn prompts_taxonomy_declares_the_code_container_and_document_raw_kinds() {
        let cascade = defaults_cascade();

        for raw in [
            "code.Package",
            "code.Project",
            "doc.File",
            "doc.Section",
            "doc.Doc",
            "doc.Page",
            "doc.Chunk",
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
    ///
    /// A namespace-fallback entry is EXCLUDED, not overlooked: it deliberately
    /// requires no template, so a kind reaching it has a declared semantic and
    /// no registered body. Prompt coverage for that semantic is a separate axis
    /// and is NOT claimed here.
    #[test]
    fn prompts_taxonomy_every_shipped_exact_entry_resolves_and_names_a_required_key() {
        let cascade = defaults_cascade();
        let declared = resolve_declared_node_types(&cascade)
            .expect("the shipped declaration parses")
            .value;

        for raw in declared
            .keys()
            .filter(|raw| !raw.ends_with(NAMESPACE_FALLBACK_SUFFIX))
        {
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

    /// The code namespace's fallback key, spelled from the production constant
    /// rather than re-typed, so renaming the reservation cannot leave a test
    /// asserting the old spelling.
    fn code_fallback_raw() -> String {
        format!("code.{NAMESPACE_FALLBACK_SUFFIX}")
    }

    /// RANGES STRUCTURALLY, which is the whole point: every subject is BUILT
    /// HERE and no grammar emits it, so nothing is sampled from a list that a
    /// future grammar could outgrow. Resolving a DECLARED kind would prove only
    /// that the declaration covers itself.
    #[test]
    fn prompts_taxonomy_any_constructed_code_suffix_resolves_through_the_namespace_fallback() {
        let cascade = defaults_cascade();
        let declared = resolve_declared_node_types(&cascade)
            .expect("the shipped declaration parses")
            .value;
        // Read, never asserted here: the observable is RESOLUTION SUCCEEDING for
        // a kind nothing declares, so no setup step may fail ahead of it.
        let fallback = declared.get(&code_fallback_raw()).cloned();

        // Every declared suffix run together: derived from the declaration at
        // run time, and grows with it, so it can never coincide with an entry.
        let concatenated: String = declared
            .keys()
            .filter_map(|raw| raw.split_once('.'))
            .map(|(_, suffix)| suffix)
            .collect();

        for suffix in [
            // No word a grammar builds a node-kind spelling out of, so the
            // parser's private outline predicate cannot select it.
            "zqv_wxyz".to_owned(),
            // Built by concatenation at run time rather than written whole.
            format!("{}{}", "Frobnicate", "Widget"),
            concatenated,
        ] {
            let raw = format!("code.{suffix}");
            assert!(
                !declared.contains_key(&raw),
                "{raw} is a declared entry, so it cannot exercise the fallback"
            );

            let got = resolve_node_type(&raw, &cascade, &BTreeMap::new())
                .unwrap_or_else(|err| panic!("{raw} reached no declaration route: {err:?}"));

            if let Some(fallback) = &fallback {
                assert_eq!(
                    &got.value, fallback,
                    "{raw} did not resolve through the namespace fallback"
                );
            }
        }
    }

    /// The mutation a totality check CANNOT see: a fallback consulted first
    /// leaves every exact entry dead while every lookup still succeeds. The
    /// population is read off the public reader at run time, never listed.
    #[test]
    fn prompts_taxonomy_exact_entries_still_win_over_the_namespace_fallback() {
        let cascade = defaults_cascade();
        let builtin = builtin_node_types().expect("the shipped declaration parses");
        let fallback_raw = code_fallback_raw();
        // Read, never required: the ranging assertion below is the oracle and
        // stands whether or not a fallback is declared, so deleting the fallback
        // cannot masquerade as this clause failing.
        let fallback = builtin.get(&fallback_raw).cloned();

        for (raw, want) in builtin.iter().filter(|(raw, _)| *raw != &fallback_raw) {
            // Positive control on the oracle itself: an exact entry sharing the
            // fallback's semantic could not distinguish the two arms.
            if let Some(fallback) = &fallback {
                assert_ne!(
                    want.semantic, fallback.semantic,
                    "{raw} shares the fallback's semantic, so this assertion cannot discriminate"
                );
            }

            let got = resolve_node_type(raw, &cascade, &BTreeMap::new())
                .unwrap_or_else(|err| panic!("declared {raw} does not resolve: {err:?}"));

            assert_eq!(
                &got.value, want,
                "{raw} resolved to something other than its own declared entry"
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
            "[prompts]\nnode_types = [{ raw = \"code.function_item\", semantic = \"file-fn\", \
             required = [{ action = \"summarize\", key = \"code.function\" }] }]\n",
        );

        let got = resolve_node_type(RAW, &cascade, &BTreeMap::new()).expect("declaration resolves");

        assert_eq!(got.value.semantic, "file-fn");
        assert_eq!(got.provenance, Provenance::File(path));
    }

    #[test]
    fn prompts_taxonomy_settings_map_shadows_every_lower_layer() {
        let (_dir, _path, cascade) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.function_item\", semantic = \"file-fn\", \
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
            Provenance::Settings("prompts.node_types.code.function_item".to_owned())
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
        let redeclared = "code.method_definition";
        assert_ne!(
            overridden, redeclared,
            "the two override subjects must be distinct kinds"
        );
        assert!(
            builtin.contains_key(overridden),
            "{overridden} is not a shipped kind, so overriding it proves nothing"
        );
        let (_dir, path, cascade) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.method_definition\", semantic = \"file-method\", \
             required = [{ action = \"summarize\", key = \"code.method\" }] }]\n",
        );
        let stored = node_type("stored-kind", "summarize", "code.function");
        let settings = BTreeMap::from([(overridden.to_owned(), stored.clone())]);

        for (raw, builtin_value) in builtin {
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
        assert_override_of_one_kind_isolates_every_other("container.artifact");
    }

    /// Layering exercised over the ADDED population: redeclaring the fallback
    /// leaves every exact entry on its own layer, and the stored fallback is
    /// what an undeclared kind then reaches — so the fallback is a layered key
    /// like any other rather than a special case outside the cascade.
    #[test]
    fn prompts_taxonomy_settings_override_of_the_namespace_fallback_isolates_every_other_kind() {
        let fallback_raw = code_fallback_raw();
        assert_override_of_one_kind_isolates_every_other(&fallback_raw);

        let cascade = defaults_cascade();
        let stored = node_type("stored-fallback", "summarize", "code.function");
        let settings = BTreeMap::from([(fallback_raw.clone(), stored.clone())]);

        let got = resolve_node_type("code.zqv_wxyz", &cascade, &settings)
            .expect("an undeclared kind reaches the fallback");

        assert_eq!(got.value, stored);
        assert_eq!(
            got.provenance,
            Provenance::Settings(format!("{NODE_TYPES_KEY}.{fallback_raw}"))
        );
    }

    /// Cross-declaration guard: a raw kind THIS CRATE's ingest declaration names
    /// as a file root must resolve on the prompt path, or two shipped
    /// declarations disagree and a corpus rooted on a kind we ourselves declare
    /// dies at enrichment on a map we ourselves shipped.
    ///
    /// GAP, stated because a guard that hides its bound is worse than none: this
    /// ranges over the file-root inventory ONLY. The minted universe is larger
    /// and mostly unreachable from here — the nine tier-2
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

    /// The refusal the fallback must NOT soften. Both subjects are undeclared:
    /// one sits outside every declared namespace, the other inside a namespace
    /// that declares exact entries but NO fallback. A fallback applying to any
    /// raw kind rather than only within a declared namespace would answer both.
    #[test]
    fn prompts_taxonomy_kind_with_no_declared_namespace_fallback_fails_loud_naming_it() {
        let (_dir, _path, cascade) = file_cascade(OTHER_KIND_ONLY);
        let builtin = builtin_node_types().expect("the shipped declaration parses");

        for raw in ["widget.Thing", "doc.Widget"] {
            // Namespace split done HERE rather than through the production
            // helper: a precondition that calls the code under test fires ahead
            // of the refusal assertion and reports setup instead of detection.
            let (namespace, _) = raw
                .split_once('.')
                .expect("both subjects carry a namespace");
            assert!(
                !builtin.contains_key(&format!("{namespace}.{NAMESPACE_FALLBACK_SUFFIX}"))
                    && !builtin.contains_key(raw),
                "{raw} is declared somewhere, so refusing it proves nothing"
            );

            let err = resolve_node_type(raw, &cascade, &BTreeMap::new())
                .expect_err("an undeclared raw kind is never passed through");

            match &err {
                ConfigError::MissingKey(key) => {
                    assert_eq!(key, &format!("{NODE_TYPES_KEY}.{raw}"));
                }
                other => panic!("expected MissingKey for {raw}, got {other:?}"),
            }
            assert!(
                err.to_string().contains(raw),
                "the rendered error must name the raw kind: {err}"
            );
        }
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
            "[prompts]\nnode_types = [{ raw = \"code.function_item\", semantic = \"function\", \
             required = [{ action = \"summarize\", key = \"code.function\" }] }]\n",
        );
        let (_dir2, _path2, control) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.function_item\", semantic = \"function\", \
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
            "[prompts]\nnode_types = [{ raw = \"code.function_item\", semantic = \"function\", \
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

    /// A caller's OWN defaults layer is a layer like any other. It badges
    /// `Default`, which is exactly what the shipped declaration badges, so a
    /// memo keyed on provenance answered the union from the shipped table while
    /// the per-kind resolver read the caller's — two paths disagreeing about one
    /// key. The control is the same call with the caller's layer absent, which
    /// must keep the shipped answer.
    #[test]
    fn a_caller_supplied_defaults_layer_reaches_the_union_and_the_per_kind_resolver_alike() {
        let mut cascade = Cascade::new();
        cascade.push(
            Layer::defaults(
                "[prompts]\nnode_types = [{ raw = \"code.function_item\", \
                 semantic = \"caller-fn\", required = [{ action = \"summarize\", \
                 key = \"caller.function\" }] }]\n",
            )
            .expect("valid defaults toml"),
        );
        let none = BTreeMap::new();
        assert_ne!(
            builtin_node_types().expect("the shipped declaration parses")[RAW].semantic,
            "caller-fn",
            "the caller's value must differ from the shipped one, or this proves nothing"
        );

        let direct = resolve_node_type(RAW, &cascade, &none).expect("the per-kind path resolves");
        let union = resolve_all_node_types(&cascade, &none).expect("the union resolves");
        let via_union = node_type_from_union(RAW, &union).expect("the union carries the kind");

        assert_eq!(direct.value.semantic, "caller-fn");
        assert_eq!(
            via_union.value, direct.value,
            "the union dropped the caller's defaults layer"
        );
        assert_eq!(
            node_type_from_union(
                RAW,
                &resolve_all_node_types(&defaults_cascade(), &none).expect("the union resolves")
            )
            .expect("the union carries the kind")
            .value,
            builtin_node_types().expect("the shipped declaration parses")[RAW],
            "the shipped cascade stopped answering with the shipped table"
        );
    }

    /// THE DRIFT LOCK: the union lookup answers exactly what the per-layer
    /// resolver answers, over every shipped kind, a kind reaching a namespace
    /// fallback, a declared override, a stored override and an undeclared kind.
    /// Two lookup paths that disagree would serve one body to an enumerating
    /// consumer and another to the node in hand.
    #[test]
    fn the_union_lookup_answers_exactly_what_the_per_layer_resolver_answers() {
        let (_dir, _path, cascade) = file_cascade(
            "[prompts]\nnode_types = [{ raw = \"code.mod_item\", semantic = \"file-mod\", \
             required = [{ action = \"summarize\", key = \"file.module\" }] }]\n",
        );
        let settings = BTreeMap::from([(
            RAW.to_owned(),
            NodeType {
                semantic: "stored-fn".to_owned(),
                required: vec![RequiredPrompt {
                    action: "summarize".to_owned(),
                    key: "stored.function".to_owned(),
                }],
            },
        )]);
        let union = resolve_all_node_types(&cascade, &settings).expect("union resolves");

        let mut probes: Vec<String> = builtin_node_types()
            .expect("the shipped declaration parses")
            .keys()
            .cloned()
            .collect();
        // A kind NO layer names exactly: it must reach the same namespace
        // fallback by both paths, which an exact-only union would miss.
        probes.push("code.a_kind_no_grammar_spells".to_owned());
        probes.push("widget.Thing".to_owned());
        assert!(probes.len() > 1, "the probe set collapsed");

        let mut refused = 0usize;
        for raw in &probes {
            let direct = resolve_node_type(raw, &cascade, &settings);
            let via_union = node_type_from_union(raw, &union);
            match (direct, via_union) {
                (Ok(direct), Ok(via_union)) => assert_eq!(
                    direct.value, via_union.value,
                    "{raw} resolves differently through the union"
                ),
                (Err(_), Err(_)) => refused += 1,
                (direct, via_union) => {
                    panic!("{raw}: direct={direct:?} union={via_union:?}")
                }
            }
        }
        assert!(refused > 0, "no probe exercised the refusal arm");
    }

    #[test]
    fn prompts_taxonomy_duplicate_raw_kind_is_refused_rather_than_silently_shadowed() {
        let (_dir, _path, cascade) = file_cascade(
            "[prompts]\nnode_types = [\
             { raw = \"code.function_item\", semantic = \"one\" }, \
             { raw = \"code.function_item\", semantic = \"two\" }]\n",
        );

        let err = resolve_node_type(RAW, &cascade, &BTreeMap::new())
            .expect_err("a second declaration of one kind would silently win");

        assert!(
            matches!(&err, ConfigError::DuplicateNodeType { raw, .. } if raw == RAW),
            "got {err:?}"
        );
    }
}
