//! Eligibility policy — which nodes are summary targets.
//!
//! A parser kind is classified by the user's per-language unit rules (DL-348
//! item 6): units and containers are summarized, graph-only kinds never are,
//! and a kind the declaration does not name is a typed error — never a guessed
//! class, because a guess silently summarizes (or silently skips) real nodes.
//! This crate reads no settings or environment: the caller loads the
//! declaration and hands it in with the routing rule ingest used.

use std::collections::BTreeMap;
use std::fmt;

use hylla_model::node::{NodeCore, SLOT_ANCHOR_KIND};
use hylla_model::{NodeId, UnitClass, UnitRuleError, UnitRules};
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
    /// The declaration classes the node's kind `graph_only`: structure the
    /// graph keeps (statements, analysis sites) that is never summarized.
    GraphOnly,
    /// A reference to code outside this artifact that Hylla did not ingest the
    /// body of: nothing to ground a summary in.
    ExternalStub,
    /// The node has no content to ground a summary in.
    NoContent,
    /// A slug-slot shadow row carrying identity only (DL-124). Matched on the
    /// FULL kind, so a real `registry.*` content node is never swept in.
    Bookkeeping,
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
    /// Neither a parser kind nor one Hylla's own builders mint.
    #[error(
        "node `{node}` has kind `{kind}`, which is neither a declared parser kind nor a builder kind"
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
            EligibilityError::DuplicateLanguage { .. } => None,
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
}

/// The parser language a node's source file routes to, by the same rule ingest
/// parsed it with; `None` when the node has no parser-routed source file.
pub type LanguageOf = fn(&NodeCore) -> Option<&'static str>;

/// Kinds parser nodes are stored under: `code.<parser kind>`.
const PARSER_KIND_PREFIX: &str = "code.";

/// Kinds Hylla's own builders mint rather than a parser. No language declares
/// these: a builder that mints a new one is a recompile, so its class is fixed
/// beside it.
fn builder_kind(kind: &str) -> Option<Eligibility> {
    match kind {
        SLOT_ANCHOR_KIND => Some(Eligibility::Ineligible(IneligibleReason::Bookkeeping)),
        "code.ImportTarget" => Some(Eligibility::Ineligible(IneligibleReason::ExternalStub)),
        "code.File" | "doc.Doc" | "doc.File" | "doc.Section" | "doc.Page" | "doc.Chunk" => {
            Some(Eligibility::Summarizable)
        }
        _ => None,
    }
}

/// The spelling the declaration uses for a stored parser kind. Ingest stores
/// analysis sites as `code.<PascalFamily>` while the declaration uses the
/// parser's snake_case family name, so a PascalCase kind is converted;
/// grammar kinds are already snake_case and pass through unchanged.
fn declared_spelling(kind: &str) -> String {
    if !kind.starts_with(|c: char| c.is_ascii_uppercase()) {
        return kind.to_string();
    }
    let mut out = String::with_capacity(kind.len() + 4);
    for (i, c) in kind.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// The eligibility policy read from the declared per-language unit rules.
#[derive(Debug, Clone)]
pub struct DeclaredEligibilityPolicy {
    rules: BTreeMap<String, UnitRules>,
    language_of: LanguageOf,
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
        Ok(Self { rules, language_of })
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
        let kind = node.kind.as_str();
        if let Some(fixed) = builder_kind(kind) {
            return Ok(fixed);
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
    fn analysis_site_kind_reads_the_declared_snake_case_spelling() {
        assert_eq!(
            declared_spelling("ResourceAcquisition"),
            "resource_acquisition"
        );
        assert_eq!(declared_spelling("function_item"), "function_item");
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
            ("code.File", Eligibility::Summarizable),
            ("doc.Doc", Eligibility::Summarizable),
            ("doc.Section", Eligibility::Summarizable),
        ];
        for (kind, expect) in cases {
            assert_eq!(policy.classify(&node_with_kind(kind)), Ok(expect), "{kind}");
        }
    }

    /// DL-124: only the EXACT anchor kind is bookkeeping; a near miss is an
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

    #[test]
    fn ineligible_reason_tags_are_stable_and_unique() {
        let tagged = [
            (IneligibleReason::GraphOnly, "graph_only"),
            (IneligibleReason::ExternalStub, "external_stub"),
            (IneligibleReason::NoContent, "no_content"),
            (IneligibleReason::Bookkeeping, "bookkeeping"),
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
