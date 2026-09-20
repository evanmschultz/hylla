//! The declared unit a site belongs to: its nearest containment ancestor whose
//! kind the per-language unit rules class `unit`.
//!
//! "Enclosing function" is not a kind list this crate may know — languages name
//! it differently and users re-declare it — so the pairing checks read it from
//! the same declaration ingest and enrichment use. A kind the declaration does
//! not name is refused: a guessed class would silently widen or split a
//! pairing scope.

use std::collections::BTreeMap;

use hylla_model::{Node, NodeCore, NodeId, UnitClass, UnitRuleError, UnitRules, declared_spelling};
use thiserror::Error;

/// The parser language a node's source file routes to; `None` when nothing
/// routes it.
pub type LanguageOf = fn(&NodeCore) -> Option<&'static str>;

/// Stored kinds of parser nodes are `code.<parser kind>`.
const PARSER_KIND_PREFIX: &str = "code.";

/// The builder-minted per-file holder. Reaching it means no declared unit
/// encloses the site: a file-scope acquisition is process-lifetime, so it has
/// no pairing scope rather than an error.
const FILE_KIND: &str = hylla_model::node::SOURCE_FILE_KIND;

/// Failures deciding a site's declared unit.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum UnitScopeError {
    /// Two declarations name one language.
    #[error("unit rules are declared twice for language `{language}`")]
    DuplicateLanguage { language: String },
    /// No language routes this enclosing node, so no declaration can class it.
    #[error("enclosing node `{node}` of kind `{kind}` routes to no declared language")]
    Unroutable { node: NodeId, kind: String },
    /// The routed language's declaration does not name this enclosing kind.
    #[error("enclosing node `{node}` of kind `{kind}` has no declared unit class")]
    Undeclared {
        node: NodeId,
        kind: String,
        #[source]
        source: UnitRuleError,
    },
    /// An enclosing kind is not a parser kind, so no language declares it.
    #[error("enclosing node `{node}` has non-parser kind `{kind}`; no declaration classes it")]
    NotParserKind { node: NodeId, kind: String },
    /// A node has two distinct containment parents, so its unit is ambiguous.
    #[error("node `{node}` is contained by both `{first}` and `{second}`")]
    AmbiguousParent {
        node: NodeId,
        first: NodeId,
        second: NodeId,
    },
    /// Walking up from `node` revisits a node: containment is not a tree.
    #[error("containment above `{node}` is cyclic")]
    ContainmentCycle { node: NodeId },
}

/// The per-language unit rules, as the pairing checks read them.
#[derive(Debug, Clone)]
pub struct DeclaredUnits {
    rules: BTreeMap<String, UnitRules>,
    language_of: LanguageOf,
}

impl DeclaredUnits {
    /// Holds one declaration per language; `language_of` routes a node to the
    /// declaration that classes it.
    ///
    /// # Errors
    /// [`UnitScopeError::DuplicateLanguage`] when two declarations name one
    /// language.
    pub fn new(
        declarations: impl IntoIterator<Item = UnitRules>,
        language_of: LanguageOf,
    ) -> Result<Self, UnitScopeError> {
        let mut rules = BTreeMap::new();
        for declared in declarations {
            let language = declared.language().to_string();
            if rules.insert(language.clone(), declared).is_some() {
                return Err(UnitScopeError::DuplicateLanguage { language });
            }
        }
        Ok(Self { rules, language_of })
    }

    fn class_of(&self, node: &NodeCore) -> Result<UnitClass, UnitScopeError> {
        let kind = node.kind.as_str();
        let Some(parser_kind) = kind.strip_prefix(PARSER_KIND_PREFIX) else {
            return Err(UnitScopeError::NotParserKind {
                node: node.id.clone(),
                kind: kind.to_string(),
            });
        };
        let language = (self.language_of)(node).ok_or_else(|| UnitScopeError::Unroutable {
            node: node.id.clone(),
            kind: kind.to_string(),
        })?;
        let spelling = declared_spelling(parser_kind);
        let found = match self.rules.get(language) {
            Some(rules) => rules.classify(&spelling),
            None => Err(UnitRuleError::UndeclaredKind {
                language: language.to_string(),
                kind: spelling,
            }),
        };
        found.map_err(|source| UnitScopeError::Undeclared {
            node: node.id.clone(),
            kind: kind.to_string(),
            source,
        })
    }

    /// The nearest ancestor of `site` classed `unit`, or `None` when the walk
    /// reaches the file node, a root, or a parent absent from `nodes`.
    ///
    /// # Errors
    /// Any [`UnitScopeError`] met on an ancestor below that unit.
    pub(crate) fn enclosing_unit<'a>(
        &self,
        site: &NodeId,
        nodes: &'a BTreeMap<NodeId, Node>,
        parents: &BTreeMap<NodeId, NodeId>,
    ) -> Result<Option<&'a Node>, UnitScopeError> {
        let mut current = site;
        for _ in 0..=nodes.len() {
            let Some(parent_id) = parents.get(current) else {
                return Ok(None);
            };
            let Some(parent) = nodes.get(parent_id) else {
                return Ok(None);
            };
            if parent.core.kind.as_str() == FILE_KIND {
                return Ok(None);
            }
            if self.class_of(&parent.core)? == UnitClass::Unit {
                return Ok(Some(parent));
            }
            current = parent_id;
        }
        Err(UnitScopeError::ContainmentCycle { node: site.clone() })
    }
}
