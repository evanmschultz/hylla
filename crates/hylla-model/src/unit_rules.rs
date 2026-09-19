//! Per-language declaration of which parser node kinds are embedded, summarized,
//! or graph-only.
//!
//! The declaration is DATA a user edits (seeded defaults live in settings.db);
//! this module holds only the vocabulary and the lookup, so ingest, enrichment
//! and search share one reading of it without depending on the settings store.
//! A kind the declaration does not name is an error, never a default class: a
//! guessed class would silently embed or summarize the wrong nodes.

use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use thiserror::Error;

/// How a node of a declared kind participates in embedding and summarization.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum UnitClass {
    /// Function-level unit: its own content AND its summary are embedded.
    Unit,
    /// Holds units: only its summary is embedded, never its raw content.
    Container,
    /// Structure only: never summarized, never embedded.
    GraphOnly,
}

impl UnitClass {
    /// Every class, in declaration order.
    pub const ALL: [UnitClass; 3] = [UnitClass::Unit, UnitClass::Container, UnitClass::GraphOnly];

    /// The stored spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            UnitClass::Unit => "unit",
            UnitClass::Container => "container",
            UnitClass::GraphOnly => "graph_only",
        }
    }

    /// Whether the node's raw content is embedded.
    pub fn embeds_content(self) -> bool {
        self == UnitClass::Unit
    }

    /// Whether the node is summarized (and so has its summary embedded).
    pub fn is_summarized(self) -> bool {
        matches!(self, UnitClass::Unit | UnitClass::Container)
    }
}

impl fmt::Display for UnitClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for UnitClass {
    type Err = UnitRuleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        UnitClass::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .ok_or_else(|| UnitRuleError::UnknownClass {
                value: s.to_string(),
            })
    }
}

/// Failures reading or applying a unit-kind declaration.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum UnitRuleError {
    /// The declaration for `language` names no class for `kind`.
    #[error(
        "undeclared node kind `{kind}` for language `{language}`: declare it as unit, container or graph_only"
    )]
    UndeclaredKind { language: String, kind: String },
    /// `kind` was declared twice for one language; one kind has exactly one class.
    #[error(
        "node kind `{kind}` for language `{language}` is declared twice ({first} and {second})"
    )]
    DuplicateKind {
        language: String,
        kind: String,
        first: UnitClass,
        second: UnitClass,
    },
    /// A stored class spelling is none of `unit`, `container`, `graph_only`.
    #[error("unknown unit class `{value}` (expected unit, container or graph_only)")]
    UnknownClass { value: String },
}

/// The spelling a declaration uses for a stored parser kind (the part after
/// `code.`). Ingest stores analysis sites as PascalCase families while the
/// declaration uses the parser's snake_case family name; grammar kinds are
/// already snake_case and pass through. One shared reading, so embedding,
/// enrichment and the pairing checks cannot classify the same node two ways.
pub fn declared_spelling(stored: &str) -> String {
    if !stored.starts_with(|c: char| c.is_ascii_uppercase()) {
        return stored.to_string();
    }
    let mut out = String::with_capacity(stored.len() + 4);
    for (i, c) in stored.chars().enumerate() {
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

/// One language's declared kind → class map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitRules {
    language: String,
    classes: BTreeMap<String, UnitClass>,
}

impl UnitRules {
    /// Builds the map, refusing a kind declared more than once.
    ///
    /// # Errors
    /// [`UnitRuleError::DuplicateKind`] when `rules` repeats a kind.
    pub fn new(
        language: impl Into<String>,
        rules: impl IntoIterator<Item = (String, UnitClass)>,
    ) -> Result<Self, UnitRuleError> {
        let language = language.into();
        let mut classes = BTreeMap::new();
        for (kind, class) in rules {
            if let Some(first) = classes.get(&kind) {
                return Err(UnitRuleError::DuplicateKind {
                    language,
                    kind,
                    first: *first,
                    second: class,
                });
            }
            classes.insert(kind, class);
        }
        Ok(Self { language, classes })
    }

    /// The language this declaration covers.
    pub fn language(&self) -> &str {
        &self.language
    }

    /// The declared class of `kind`.
    ///
    /// # Errors
    /// [`UnitRuleError::UndeclaredKind`] naming the language and kind.
    pub fn classify(&self, kind: &str) -> Result<UnitClass, UnitRuleError> {
        self.classes
            .get(kind)
            .copied()
            .ok_or_else(|| UnitRuleError::UndeclaredKind {
                language: self.language.clone(),
                kind: kind.to_string(),
            })
    }

    /// Every declared `(kind, class)`, ordered by kind.
    pub fn iter(&self) -> impl Iterator<Item = (&str, UnitClass)> {
        self.classes.iter().map(|(k, c)| (k.as_str(), *c))
    }

    /// Number of declared kinds.
    pub fn len(&self) -> usize {
        self.classes.len()
    }

    /// Whether nothing is declared.
    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> UnitRules {
        UnitRules::new(
            "rust",
            [
                ("function_item".to_string(), UnitClass::Unit),
                ("impl_item".to_string(), UnitClass::Container),
                ("let_declaration".to_string(), UnitClass::GraphOnly),
            ],
        )
        .expect("distinct kinds")
    }

    #[test]
    fn declared_kind_classifies() {
        let r = rules();
        assert_eq!(r.classify("function_item"), Ok(UnitClass::Unit));
        assert_eq!(r.classify("impl_item"), Ok(UnitClass::Container));
        assert_eq!(r.classify("let_declaration"), Ok(UnitClass::GraphOnly));
    }

    #[test]
    fn undeclared_kind_names_language_and_kind() {
        let err = rules()
            .classify("macro_invocation")
            .expect_err("undeclared");
        assert_eq!(
            err,
            UnitRuleError::UndeclaredKind {
                language: "rust".into(),
                kind: "macro_invocation".into(),
            }
        );
        let msg = err.to_string();
        assert!(
            msg.contains("`rust`") && msg.contains("`macro_invocation`"),
            "{msg}"
        );
    }

    #[test]
    fn duplicate_kind_is_refused() {
        let err = UnitRules::new(
            "go",
            [
                ("function_declaration".to_string(), UnitClass::Unit),
                ("function_declaration".to_string(), UnitClass::GraphOnly),
            ],
        )
        .expect_err("duplicate");
        assert_eq!(
            err,
            UnitRuleError::DuplicateKind {
                language: "go".into(),
                kind: "function_declaration".into(),
                first: UnitClass::Unit,
                second: UnitClass::GraphOnly,
            }
        );
    }

    #[test]
    fn class_spelling_round_trips_and_unknown_is_refused() {
        for c in UnitClass::ALL {
            assert_eq!(c.as_str().parse::<UnitClass>(), Ok(c));
        }
        assert_eq!(
            "leaf".parse::<UnitClass>(),
            Err(UnitRuleError::UnknownClass {
                value: "leaf".into()
            })
        );
    }

    #[test]
    fn analysis_site_kind_reads_the_declared_snake_case_spelling() {
        assert_eq!(
            declared_spelling("ResourceAcquisition"),
            "resource_acquisition"
        );
        assert_eq!(declared_spelling("function_item"), "function_item");
        assert_eq!(declared_spelling("line"), "line");
    }

    #[test]
    fn class_semantics_match_the_ruling() {
        assert!(UnitClass::Unit.embeds_content() && UnitClass::Unit.is_summarized());
        assert!(!UnitClass::Container.embeds_content() && UnitClass::Container.is_summarized());
        assert!(!UnitClass::GraphOnly.embeds_content() && !UnitClass::GraphOnly.is_summarized());
    }
}
