//! Eligibility policy — which nodes are summary targets.
//!
//! A parser kind is classified by the user's per-language unit rules: units
//! and containers are summarized, graph-only kinds never are, and a kind the
//! declaration does not name is a typed error — never a guessed class, because a guess silently summarizes (or silently skips) real nodes.
//! This crate reads no settings or environment: the caller loads the
//! declaration and hands it in with the routing rule ingest used.

use std::collections::BTreeMap;
use std::fmt;

use hylla_model::is_lock_graph_kind;
use hylla_model::node::{NodeCore, SLOT_ANCHOR_KIND};
use hylla_model::{NodeId, UnitClass, UnitRuleError, UnitRules, declared_spelling};
use smol_str::SmolStr;
use thiserror::Error;

/// The result of classifying a node for enrichment eligibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eligibility {
    /// A valid enrichment target: the agent-driven pipeline may summarize
    /// this node once its dependencies are satisfied.
    Summarizable,
    /// Not a valid target — see [`IneligibleReason`] for why.
    Ineligible(IneligibleReason),
}

impl Eligibility {
    /// Whether this classification satisfies a dependant the same way an
    /// actual summary would. Ineligible counts as satisfied: a graph-only child
    /// that could never be summarized would otherwise deadlock its parent.
    pub fn satisfies_containment(&self) -> bool {
        matches!(self, Eligibility::Summarizable | Eligibility::Ineligible(_))
    }
}

/// Why a node was classified [`Eligibility::Ineligible`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IneligibleReason {
    /// The declaration classes the node's kind `graph_only`, or a kind rule
    /// declares it not summarized: structure the graph keeps (statements,
    /// analysis sites, lockfile packages) that is never summarized.
    GraphOnly,
    /// A reference to code outside this artifact that Hylla did not ingest the
    /// body of: nothing to ground a summary in.
    ExternalStub,
    /// The node has no content to ground a summary in.
    NoContent,
    /// A slug-slot shadow row carrying identity only. Matched on the
    /// FULL kind, so a real `registry.*` content node is never swept in.
    Bookkeeping,
    /// A declared structural-only ingest wrote the node: that
    /// mode promises no summaries and no vectors, so a summary here would
    /// contradict the node's own label and its artifact's.
    StructuralOnly,
}

impl IneligibleReason {
    /// This reason's STABLE snake-case tag — the spelling every caller-facing
    /// surface reuses so a reason is machine-branchable without parsing prose.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            IneligibleReason::GraphOnly => "graph_only",
            IneligibleReason::ExternalStub => "external_stub",
            IneligibleReason::NoContent => "no_content",
            IneligibleReason::Bookkeeping => "bookkeeping",
            IneligibleReason::StructuralOnly => "structural_only",
        }
    }
}

impl fmt::Display for IneligibleReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.tag())
    }
}

/// A node the policy cannot classify, or a declaration it cannot hold.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum EligibilityError {
    /// The node's language declares no class for its kind.
    #[error("node `{node}` (kind `{kind}`): {source}")]
    Undeclared {
        /// The unclassifiable node.
        node: NodeId,
        /// Its stored kind.
        kind: SmolStr,
        /// The declaration miss, naming language and kind as declared.
        #[source]
        source: UnitRuleError,
    },
    /// A parser kind whose node carries no source file to route a language
    /// from, so no language's declaration can speak for it.
    #[error("node `{node}` (kind `{kind}`) has no source file to route a language from")]
    Unroutable {
        /// The unclassifiable node.
        node: NodeId,
        /// Its stored kind.
        kind: SmolStr,
    },
    /// Neither a parser kind, one Hylla's own builders mint, nor a declared
    /// kind rule.
    #[error(
        "node `{node}` has kind `{kind}`, which is neither a declared parser kind, a builder kind, \
         nor named by the enrichment kind rules (the settings row `enrichment.kind_rules`); run \
         `hylla settings review` and add the kind to that row (a reset would discard its edits)"
    )]
    UnknownKind {
        /// The unclassifiable node.
        node: NodeId,
        /// Its stored kind.
        kind: SmolStr,
    },
    /// Two declarations were handed in for one language; which one governs
    /// would be an accident of order.
    #[error("unit rules for language `{language}` were supplied twice")]
    DuplicateLanguage {
        /// The repeated language.
        language: String,
    },
    /// A kind rule naming a parser or builder kind: those classes come from
    /// elsewhere, so the rule could never take effect.
    #[error(
        "enrichment kind rule `{kind}` names a parser or builder kind, which the rule cannot govern"
    )]
    ShadowedKindRule {
        /// The kind the rule names.
        kind: String,
    },
}

impl EligibilityError {
    /// The stored kind of the node this error is about, if it is about one —
    /// what a scope-gated caller checks before disclosing the error.
    #[must_use]
    pub fn node_kind(&self) -> Option<&str> {
        match self {
            EligibilityError::Undeclared { kind, .. }
            | EligibilityError::Unroutable { kind, .. }
            | EligibilityError::UnknownKind { kind, .. } => Some(kind.as_str()),
            EligibilityError::DuplicateLanguage { .. }
            | EligibilityError::ShadowedKindRule { .. } => None,
        }
    }
}

/// Classifies [`NodeCore`]s for enrichment eligibility.
pub trait EligibilityPolicy: Send + Sync {
    /// Classifies a single node.
    ///
    /// # Errors
    /// An [`EligibilityError`] when nothing declares the node's kind.
    fn classify(&self, node: &NodeCore) -> Result<Eligibility, EligibilityError>;

    /// Whether a summarized node is a CONTAINER — a file, or something the
    /// declaration classes `container`, or a grouping above files — rather than
    /// a unit or a piece of one. Concept extraction runs on these alone.
    ///
    /// # Errors
    /// An [`EligibilityError`] when nothing declares the node's kind.
    fn is_container(&self, node: &NodeCore) -> Result<bool, EligibilityError>;
}

/// The parser language a node's source file routes to, by the same rule ingest
/// parsed it with; `None` when the node has no parser-routed source file.
pub type LanguageOf = fn(&NodeCore) -> Option<&'static str>;

/// Kinds parser nodes are stored under: `code.<parser kind>`.
const PARSER_KIND_PREFIX: &str = "code.";

/// Kinds the container builder mints above the file: `container.<language's own
/// word>` plus `container.artifact`. The LABEL comes from the declaration, so
/// the set is open and matched by prefix; the CLASS is fixed here because a
/// parser declaration cannot speak for a node no parser produced.
const CONTAINER_KIND_PREFIX: &str = "container.";

/// Kinds Hylla's own builders mint rather than a parser. No language declares
/// these: a builder that mints a new one is a recompile, so its class is fixed
/// beside it.
fn builder_kind(kind: &str) -> Option<Eligibility> {
    if kind.starts_with(CONTAINER_KIND_PREFIX) {
        // A container carries no content of its own; its summary accumulates
        // from what it contains.
        return Some(Eligibility::Summarizable);
    }
    match kind {
        SLOT_ANCHOR_KIND => Some(Eligibility::Ineligible(IneligibleReason::Bookkeeping)),
        // No builder mints this any more, and a corpus that holds one cannot
        // evict it: the eviction predicate keys on `file_path` and the stub has
        // none. So the row outlives its producer and the class must too, or a
        // contentless stub becomes summarizable.
        "code.ImportTarget" => Some(Eligibility::Ineligible(IneligibleReason::ExternalStub)),
        hylla_model::node::SOURCE_FILE_KIND
        | "doc.Doc"
        | "doc.File"
        | "doc.Section"
        | "doc.Page"
        | "doc.Chunk"
        | "plain-text.File"
        | "plain-text.Chunk"
        | "jsonl.File"
        | "jsonl.Record"
        | "dotenv.File"
        | "dotenv.Variable" => Some(Eligibility::Summarizable),
        _ => None,
    }
}

/// Builder kinds that are a whole FILE. A file is a container for concept
/// extraction whatever its language declares it for embedding (files and up), and no declaration speaks for a kind a builder mints.
const FILE_KINDS: [&str; 6] = [
    hylla_model::node::SOURCE_FILE_KIND,
    "doc.File",
    "doc.Doc",
    "plain-text.File",
    "jsonl.File",
    "dotenv.File",
];

/// The eligibility policy read from the declared per-language unit rules.
#[derive(Debug, Clone)]
pub struct DeclaredEligibilityPolicy {
    rules: BTreeMap<String, UnitRules>,
    language_of: LanguageOf,
    kind_rules: BTreeMap<String, bool>,
}

impl DeclaredEligibilityPolicy {
    /// Holds one declaration per language; `language_of` routes a node to the
    /// language whose declaration classifies it.
    ///
    /// # Errors
    /// [`EligibilityError::DuplicateLanguage`] when two declarations name one
    /// language.
    pub fn new(
        declarations: impl IntoIterator<Item = UnitRules>,
        language_of: LanguageOf,
    ) -> Result<Self, EligibilityError> {
        let mut rules = BTreeMap::new();
        for declared in declarations {
            let language = declared.language().to_string();
            if rules.insert(language.clone(), declared).is_some() {
                return Err(EligibilityError::DuplicateLanguage { language });
            }
        }
        Ok(Self {
            rules,
            language_of,
            kind_rules: BTreeMap::new(),
        })
    }

    /// Adds the declared class of kinds no language declares — what ingest's
    /// surface builders mint — as `(exact kind, summarized)`. A kind neither
    /// here nor classified elsewhere stays an [`EligibilityError::UnknownKind`].
    ///
    /// # Errors
    /// [`EligibilityError::ShadowedKindRule`] for a rule naming a parser or
    /// builder kind: it would be silently outranked.
    pub fn with_kind_rules(
        mut self,
        kind_rules: impl IntoIterator<Item = (String, bool)>,
    ) -> Result<Self, EligibilityError> {
        for (kind, summarized) in kind_rules {
            if kind.starts_with(PARSER_KIND_PREFIX) || builder_kind(&kind).is_some() {
                return Err(EligibilityError::ShadowedKindRule { kind });
            }
            self.kind_rules.insert(kind, summarized);
        }
        Ok(self)
    }

    fn declared_class(
        &self,
        node: &NodeCore,
        parser_kind: &str,
    ) -> Result<UnitClass, EligibilityError> {
        let language = (self.language_of)(node).ok_or_else(|| EligibilityError::Unroutable {
            node: node.id.clone(),
            kind: node.kind.clone(),
        })?;
        let spelling = declared_spelling(parser_kind);
        let found = match self.rules.get(language) {
            Some(rules) => rules.classify(&spelling),
            None => Err(UnitRuleError::UndeclaredKind {
                language: language.to_string(),
                kind: spelling,
            }),
        };
        found.map_err(|source| EligibilityError::Undeclared {
            node: node.id.clone(),
            kind: node.kind.clone(),
            source,
        })
    }
}

impl EligibilityPolicy for DeclaredEligibilityPolicy {
    fn classify(&self, node: &NodeCore) -> Result<Eligibility, EligibilityError> {
        // The kind still decides first, so an undeclared kind stays a loud error
        // and a never-summarized kind keeps its own reason; only a would-be
        // target is withheld, which keeps ready, context and submit agreeing.
        let class = self.classify_kind(node)?;
        Ok(match class {
            Eligibility::Summarizable if node.structural_only => {
                Eligibility::Ineligible(IneligibleReason::StructuralOnly)
            }
            other => other,
        })
    }

    fn is_container(&self, node: &NodeCore) -> Result<bool, EligibilityError> {
        if self.classify(node)? != Eligibility::Summarizable {
            return Ok(false);
        }
        let kind = node.kind.as_str();
        if kind.starts_with(CONTAINER_KIND_PREFIX) || FILE_KINDS.contains(&kind) {
            return Ok(true);
        }
        // Anything else a builder or a kind rule classes is a piece of a file
        // (a section, a page, a chunk, a record); only a parser kind can be
        // declared a container.
        match kind.strip_prefix(PARSER_KIND_PREFIX) {
            Some(parser_kind) => {
                Ok(self.declared_class(node, parser_kind)? == UnitClass::Container)
            }
            None => Ok(false),
        }
    }
}

impl DeclaredEligibilityPolicy {
    fn classify_kind(&self, node: &NodeCore) -> Result<Eligibility, EligibilityError> {
        let kind = node.kind.as_str();
        if let Some(fixed) = builder_kind(kind) {
            return Ok(fixed);
        }
        // The developer ruled that a lock file and the packages it pins are
        // never summarized, only walked; no kind rule decides it. A rule that
        // names one is kept, not refused: the rows are user-editable settings,
        // and refusing one here would stop the daemon from starting.
        if is_lock_graph_kind(kind) {
            return Ok(Eligibility::Ineligible(IneligibleReason::GraphOnly));
        }
        if let Some(summarized) = self.kind_rules.get(kind) {
            return Ok(if *summarized {
                Eligibility::Summarizable
            } else {
                Eligibility::Ineligible(IneligibleReason::GraphOnly)
            });
        }
        let Some(parser_kind) = kind.strip_prefix(PARSER_KIND_PREFIX) else {
            return Err(EligibilityError::UnknownKind {
                node: node.id.clone(),
                kind: node.kind.clone(),
            });
        };
        Ok(if self.declared_class(node, parser_kind)?.is_summarized() {
            Eligibility::Summarizable
        } else {
            Eligibility::Ineligible(IneligibleReason::GraphOnly)
        })
    }
}

/// A declaration for hand-built fixtures: every node routes to language
/// `fixture`, whose kinds are spelled as the fixtures store them.
#[cfg(test)]
pub(crate) fn fixture_policy() -> DeclaredEligibilityPolicy {
    let declared = |kinds: &[&str], class: UnitClass| {
        kinds
            .iter()
            .map(|k| ((*k).to_string(), class))
            .collect::<Vec<_>>()
    };
    let mut pairs = declared(
        &[
            "function",
            "method",
            "struct",
            "enum",
            "slot_anchor",
            "secret_child",
        ],
        UnitClass::Unit,
    );
    pairs.extend(declared(&["package"], UnitClass::Container));
    pairs.extend(declared(
        &[
            "block",
            "anonymous_block",
            "external_stub",
            "let_declaration",
            "allocation",
            "lock_acquire",
            "lock_release",
        ],
        UnitClass::GraphOnly,
    ));
    let rules = UnitRules::new("fixture", pairs).expect("fixture kinds are distinct");
    DeclaredEligibilityPolicy::new([rules], |_| Some("fixture")).expect("one language")
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, HashHex, Locator, NodeIdBuilder, Scope};
    use pretty_assertions::assert_eq;

    use super::*;

    fn node_with_kind(kind: &str) -> NodeCore {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        NodeCore {
            id: NodeIdBuilder::new(&artifact).segment("x").build(),
            scope: Scope::Artifact(artifact),
            kind: kind.into(),
            name: "x".into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        }
    }

    fn classify(kind: &str) -> Result<Eligibility, EligibilityError> {
        fixture_policy().classify(&node_with_kind(kind))
    }

    #[test]
    fn declared_units_and_containers_are_summarizable() {
        for kind in [
            "code.function",
            "code.Method",
            "code.struct",
            "code.package",
        ] {
            assert_eq!(classify(kind), Ok(Eligibility::Summarizable), "{kind}");
        }
    }

    /// A container is what the declaration classes one, a file, or a grouping
    /// above files; a unit is never one, however much it holds.
    #[test]
    fn containers_come_from_the_declaration_and_the_file_boundary() {
        let policy = fixture_policy();
        for (kind, expect) in [
            ("code.package", true),
            ("code.function", false),
            ("code.struct", false),
            ("code.block", false),
            ("container.crate", true),
            ("file.Source", true),
            ("doc.File", true),
            ("doc.Doc", true),
            ("plain-text.File", true),
            ("doc.Section", false),
            ("doc.Page", false),
            ("jsonl.Record", false),
            (SLOT_ANCHOR_KIND, false),
        ] {
            assert_eq!(
                policy.is_container(&node_with_kind(kind)),
                Ok(expect),
                "{kind}"
            );
        }
        let mut structural = node_with_kind("code.package");
        structural.structural_only = true;
        assert_eq!(policy.is_container(&structural), Ok(false));
        assert!(matches!(
            policy.is_container(&node_with_kind("code.macro_invocation")),
            Err(EligibilityError::Undeclared { .. })
        ));
    }

    #[test]
    fn declared_graph_only_is_never_summarizable() {
        for kind in ["code.let_declaration", "code.block", "code.LockAcquire"] {
            let e = classify(kind).expect(kind);
            assert_eq!(
                e,
                Eligibility::Ineligible(IneligibleReason::GraphOnly),
                "{kind}"
            );
            assert!(
                e.satisfies_containment(),
                "{kind} must not deadlock its parent"
            );
        }
    }

    #[test]
    fn undeclared_parser_kind_is_a_typed_error_naming_language_and_kind() {
        let err = classify("code.macro_invocation").expect_err("undeclared");
        assert_eq!(
            err,
            EligibilityError::Undeclared {
                node: node_with_kind("code.macro_invocation").id,
                kind: "code.macro_invocation".into(),
                source: UnitRuleError::UndeclaredKind {
                    language: "fixture".into(),
                    kind: "macro_invocation".into(),
                },
            }
        );
        assert_eq!(err.node_kind(), Some("code.macro_invocation"));
    }

    #[test]
    fn language_with_no_declaration_is_a_typed_error() {
        let policy = DeclaredEligibilityPolicy::new([], |_| Some("cobol")).expect("empty");
        assert!(matches!(
            policy.classify(&node_with_kind("code.paragraph")),
            Err(EligibilityError::Undeclared {
                source: UnitRuleError::UndeclaredKind { ref language, ref kind },
                ..
            }) if language == "cobol" && kind == "paragraph"
        ));
    }

    #[test]
    fn unroutable_and_unknown_kinds_are_typed_errors() {
        let policy = DeclaredEligibilityPolicy::new([], |_| None).expect("empty");
        assert!(matches!(
            policy.classify(&node_with_kind("code.function_item")),
            Err(EligibilityError::Unroutable { .. })
        ));
        assert!(matches!(
            classify("widget.Gadget"),
            Err(EligibilityError::UnknownKind { .. })
        ));
    }

    /// The refusal of an undeclared kind names the row and the command that
    /// fixes it, and steers away from a reset that would discard edits.
    #[test]
    fn an_unknown_kind_names_the_settings_row_and_the_review_command() {
        let message = classify("widget.Gadget").expect_err("unknown").to_string();
        for needle in [
            "`widget.Gadget`",
            "`enrichment.kind_rules`",
            "`hylla settings review`",
            "add the kind to that row",
        ] {
            assert!(message.contains(needle), "{needle} in {message}");
        }
    }

    #[test]
    fn duplicate_language_declaration_is_refused() {
        let rules = UnitRules::new("rust", []).expect("empty");
        assert_eq!(
            DeclaredEligibilityPolicy::new([rules.clone(), rules], |_| None).map(|_| ()),
            Err(EligibilityError::DuplicateLanguage {
                language: "rust".into()
            })
        );
    }

    /// Builder kinds are fixed by the builder that mints them, whatever the
    /// declaration says.
    #[test]
    fn builder_kinds_classify_without_a_declaration() {
        let policy = DeclaredEligibilityPolicy::new([], |_| None).expect("empty");
        let cases = [
            (
                SLOT_ANCHOR_KIND,
                Eligibility::Ineligible(IneligibleReason::Bookkeeping),
            ),
            (
                "code.ImportTarget",
                Eligibility::Ineligible(IneligibleReason::ExternalStub),
            ),
            ("file.Source", Eligibility::Summarizable),
            ("doc.Doc", Eligibility::Summarizable),
            ("doc.Section", Eligibility::Summarizable),
            // The text routes: a file and each of its pieces is
            // summarised, so the file's summary is built from its pieces'.
            ("plain-text.File", Eligibility::Summarizable),
            ("plain-text.Chunk", Eligibility::Summarizable),
            ("jsonl.File", Eligibility::Summarizable),
            ("jsonl.Record", Eligibility::Summarizable),
            ("dotenv.File", Eligibility::Summarizable),
            ("dotenv.Variable", Eligibility::Summarizable),
        ];
        for (kind, expect) in cases {
            assert_eq!(policy.classify(&node_with_kind(kind)), Ok(expect), "{kind}");
        }
    }

    /// A surface kind is classed by the declared kind rules, and one they do
    /// not name still refuses.
    #[test]
    fn surface_kinds_follow_the_declared_kind_rules() {
        let policy = fixture_policy()
            .with_kind_rules([
                ("build.Lockfile.Cargo".to_string(), false),
                ("ci.Workflow".to_string(), true),
            ])
            .expect("no shadowing");
        let lockfile = policy
            .classify(&node_with_kind("build.Lockfile.Cargo"))
            .expect("declared");
        assert_eq!(
            lockfile,
            Eligibility::Ineligible(IneligibleReason::GraphOnly)
        );
        assert!(lockfile.satisfies_containment());
        assert_eq!(
            policy.classify(&node_with_kind("ci.Workflow")),
            Ok(Eligibility::Summarizable)
        );
        assert!(matches!(
            policy.classify(&node_with_kind("ci.Pipeline")),
            Err(EligibilityError::UnknownKind { .. })
        ));
    }

    /// The developer's rule: a lock file and the packages it pins are never
    /// summarized. It holds with no kind rule, with one that agrees, and with
    /// one that would summarize it: that rule is accepted and has no effect.
    #[test]
    fn lock_files_and_packages_are_never_summarized_whatever_the_kind_rules_say() {
        const GRAPH_ONLY: Eligibility = Eligibility::Ineligible(IneligibleReason::GraphOnly);
        let agreeing = fixture_policy()
            .with_kind_rules([
                ("build.Lockfile.Cargo".to_string(), false),
                ("deps.Package.cargo".to_string(), false),
            ])
            .expect("a rule that never summarizes is kept");
        for kind in [
            "build.Lockfile.Cargo",
            "build.Lockfile.Npm",
            "deps.Package.cargo",
            "deps.Package.pypi",
        ] {
            assert_eq!(classify(kind), Ok(GRAPH_ONLY), "no rule: {kind}");
            assert_eq!(
                agreeing.classify(&node_with_kind(kind)),
                Ok(GRAPH_ONLY),
                "an agreeing rule: {kind}"
            );
            let summarizing = fixture_policy()
                .with_kind_rules([(kind.to_string(), true)])
                .expect("a rule naming a lock file or package kind is accepted");
            assert_eq!(
                summarizing.classify(&node_with_kind(kind)),
                Ok(GRAPH_ONLY),
                "a rule that would summarize: {kind}"
            );
        }
    }

    #[test]
    fn a_kind_rule_naming_a_parser_or_builder_kind_is_refused() {
        for kind in ["code.function", "container.crate", "doc.Section"] {
            assert_eq!(
                fixture_policy()
                    .with_kind_rules([(kind.to_string(), false)])
                    .map(|_| ()),
                Err(EligibilityError::ShadowedKindRule { kind: kind.into() }),
                "{kind}"
            );
        }
    }

    /// Only the EXACT anchor kind is bookkeeping; a near miss is an
    /// ordinary kind the declaration decides.
    #[test]
    fn bookkeeping_is_exact_kind_only() {
        assert_eq!(classify("code.SlotAnchor"), Ok(Eligibility::Summarizable));
        assert!(matches!(
            classify("registry.SlotAnchorX"),
            Err(EligibilityError::UnknownKind { .. })
        ));
        let mut anchor = node_with_kind(SLOT_ANCHOR_KIND);
        anchor.content = Some("stray text".to_string());
        assert_eq!(
            fixture_policy().classify(&anchor),
            Ok(Eligibility::Ineligible(IneligibleReason::Bookkeeping))
        );
    }

    /// A structural-only ingest promised no summaries, so a
    /// kind that would be summarized is not a target on a labelled node, while
    /// a kind that is never summarized keeps its own reason.
    #[test]
    fn a_structural_only_node_is_never_a_summary_target() {
        for kind in [
            "code.function",
            "code.package",
            "container.crate",
            "doc.Section",
        ] {
            let mut node = node_with_kind(kind);
            node.structural_only = true;
            assert_eq!(
                fixture_policy().classify(&node),
                Ok(Eligibility::Ineligible(IneligibleReason::StructuralOnly)),
                "{kind}"
            );
        }
        let mut stmt = node_with_kind("code.let_declaration");
        stmt.structural_only = true;
        assert_eq!(
            fixture_policy().classify(&stmt),
            Ok(Eligibility::Ineligible(IneligibleReason::GraphOnly))
        );
    }

    #[test]
    fn ineligible_reason_tags_are_stable_and_unique() {
        let tagged = [
            (IneligibleReason::GraphOnly, "graph_only"),
            (IneligibleReason::ExternalStub, "external_stub"),
            (IneligibleReason::NoContent, "no_content"),
            (IneligibleReason::Bookkeeping, "bookkeeping"),
            (IneligibleReason::StructuralOnly, "structural_only"),
        ];
        for (reason, tag) in tagged {
            assert_eq!(reason.tag(), tag);
            assert_eq!(reason.to_string(), tag);
        }
        let unique: std::collections::HashSet<&str> = tagged.iter().map(|(_, tag)| *tag).collect();
        assert_eq!(unique.len(), tagged.len());
    }

    /// The route decides the language from the node, so a locator changes
    /// nothing unless the route reads it.
    #[test]
    fn language_comes_from_the_route() {
        fn by_path(node: &NodeCore) -> Option<&'static str> {
            node.locator
                .as_ref()
                .filter(|l| l.file_path.as_str().ends_with(".fx"))
                .map(|_| "fixture")
        }
        let rules = UnitRules::new("fixture", [("function".to_string(), UnitClass::Unit)])
            .expect("one kind");
        let policy = DeclaredEligibilityPolicy::new([rules], by_path).expect("one language");
        let mut n = node_with_kind("code.function");
        assert!(matches!(
            policy.classify(&n),
            Err(EligibilityError::Unroutable { .. })
        ));
        n.locator = Some(Locator {
            file_path: "src/lib.fx".into(),
            start_byte: 0,
            end_byte: 10,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 10,
            region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        });
        assert_eq!(policy.classify(&n), Ok(Eligibility::Summarizable));
    }
}
