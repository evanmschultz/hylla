//! Per-language declaration of which parser node kinds are embedded, summarized,
//! or graph-only.
//!
//! The declaration is DATA a user edits (seeded defaults live in settings.db);
//! this module holds only the vocabulary and the lookup, so ingest, enrichment
//! and search share one reading of it without depending on the settings store.
//! A kind the declaration does not name is an error, never a default class: a
//! guessed class would silently embed or summarize the wrong nodes.

use std::collections::{BTreeMap, BTreeSet};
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
    /// A stored container-scope spelling names no grouping Hylla can form.
    #[error("unknown container scope `{value}` (expected directory)")]
    UnknownScope { value: String },
    /// A container declaration named no kind, so its nodes would carry none.
    #[error("container declaration names no kind")]
    EmptyContainerKind,
    /// A call-hierarchy kind the declaration does not class a `unit`.
    #[error(
        "call-hierarchy kind `{kind}` for language `{language}` is not declared a unit, so it is never asked about"
    )]
    CallHierarchyKindNotUnit { language: String, kind: String },
    /// A re-export declaration naming no statement kind or no name kind would
    /// ask the server about nothing while reading as declared.
    #[error(
        "re-export declaration for language `{language}` names no {missing} kind, so no re-export would ever be asked about"
    )]
    EmptyReExportRule {
        language: String,
        missing: &'static str,
    },
}

/// Where a language re-exports a name, as syntax: the statements that do it
/// and the names inside them a language server is asked to place.
///
/// Every field but `files` is a grammar kind of the language's parser, node or
/// token, never a keyword or a text pattern, so the rule reads the same tree the
/// graph is built from.
///
/// Only EXPOSED names are placed. A module a path passes through is where a
/// name comes from, not something exposed: placing it would make a module
/// depend on its own parent. A QUALIFIER is a named node directly followed by
/// a `separators` token or directly preceded by a `sources` token; its names
/// are placed only when nothing beside it places one — a glob exposes the
/// module its qualifier names.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReExportRule {
    /// Statement kinds that can re-export: Rust `use_declaration`, TypeScript
    /// `export_statement`.
    pub statements: BTreeSet<String>,
    /// A node or token kind the statement must hold as a direct child to
    /// re-export, when the statement kind alone also covers what does not:
    /// Rust's `visibility_modifier`, TypeScript's `from`. `None` when every
    /// such statement re-exports.
    #[serde(default)]
    pub requires_child: Option<String>,
    /// Kinds whose position is put to the server.
    pub names: BTreeSet<String>,
    /// Tokens joining a path: what precedes one is a qualifier, so a path
    /// places its last segment (Rust `::`, Python `.`).
    #[serde(default)]
    pub separators: BTreeSet<String>,
    /// Tokens introducing the module names come from: what follows one is a
    /// qualifier (Python and TypeScript `from`).
    #[serde(default)]
    pub sources: BTreeSet<String>,
    /// Kinds never read, for statements or names: a statement in a function
    /// body binds a local, and a visibility path exposes nothing.
    #[serde(default)]
    pub skip: BTreeSet<String>,
    /// File names whose statements re-export; empty for every file.
    #[serde(default)]
    pub files: BTreeSet<String>,
}

impl ReExportRule {
    /// The first empty half of the rule, named for `language`.
    ///
    /// # Errors
    /// [`UnitRuleError::EmptyReExportRule`] naming what is missing.
    pub fn check(&self, language: &str) -> Result<(), UnitRuleError> {
        let missing = if self.statements.is_empty() {
            "statement"
        } else if self.names.is_empty() {
            "name"
        } else {
            return Ok(());
        };
        Err(UnitRuleError::EmptyReExportRule {
            language: language.to_string(),
            missing,
        })
    }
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

/// How a language groups files into the container ABOVE them.
///
/// The grouping a language defines, never a path convention: Go's spec makes a
/// package the files of one directory, so `Directory` is what a Go declaration
/// names. A language whose container Hylla cannot yet form declares none, and
/// its files sit directly under the artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ContainerScope {
    /// One container per directory holding files of this language.
    Directory,
}

impl ContainerScope {
    /// Every scope, in declaration order.
    pub const ALL: [ContainerScope; 1] = [ContainerScope::Directory];

    /// The stored spelling.
    pub fn as_str(self) -> &'static str {
        match self {
            ContainerScope::Directory => "directory",
        }
    }
}

impl fmt::Display for ContainerScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ContainerScope {
    type Err = UnitRuleError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ContainerScope::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .ok_or_else(|| UnitRuleError::UnknownScope {
                value: s.to_string(),
            })
    }
}

/// One language's declared container above the file: what the language calls
/// it (`package`, `crate`, …) and how its members are grouped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageContainer {
    /// The language's own word for the container, stored as the node's kind
    /// suffix so the graph reads in the language's vocabulary.
    pub kind: String,
    /// How files are grouped into one container.
    pub scope: ContainerScope,
}

impl LanguageContainer {
    /// Builds a declaration, refusing an empty kind: a node kind of `code.`
    /// alone names nothing.
    ///
    /// # Errors
    /// [`UnitRuleError::EmptyContainerKind`] when `kind` is blank.
    pub fn new(kind: impl Into<String>, scope: ContainerScope) -> Result<Self, UnitRuleError> {
        let kind = kind.into();
        if kind.trim().is_empty() {
            return Err(UnitRuleError::EmptyContainerKind);
        }
        Ok(Self { kind, scope })
    }
}

/// One language's declared kind → class map, plus the kinds a language server's
/// call hierarchy is asked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitRules {
    language: String,
    classes: BTreeMap<String, UnitClass>,
    /// A separate declaration from the class: a type is a `unit` for embedding
    /// yet names no callable, and a server may refuse the question outright
    /// rather than answer it empty (gopls: "X is not a function").
    call_hierarchy: BTreeSet<String>,
    /// `None` when the language re-exports nothing a server can place, or its
    /// rule is not declared: no re-export of it is then asked about.
    re_exports: Option<ReExportRule>,
    /// The syntax kinds whose bytes belong to the item they sit on or hold (a
    /// Rust attribute, a Python decorated definition): such a block is part of
    /// its item, never a node of its own.
    attaches: BTreeSet<String>,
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
        Ok(Self {
            language,
            classes,
            call_hierarchy: BTreeSet::new(),
            re_exports: None,
            attaches: BTreeSet::new(),
        })
    }

    /// Declares the kinds whose bytes belong to their item, replacing any held.
    #[must_use]
    pub fn with_attaches(mut self, kinds: impl IntoIterator<Item = String>) -> Self {
        self.attaches = kinds.into_iter().collect();
        self
    }

    /// The kinds whose bytes belong to their item.
    pub fn attaches(&self) -> &BTreeSet<String> {
        &self.attaches
    }

    /// Declares where this language re-exports, replacing any rule held.
    ///
    /// # Errors
    /// [`UnitRuleError::EmptyReExportRule`] when either half names nothing.
    pub fn with_re_exports(mut self, rule: Option<ReExportRule>) -> Result<Self, UnitRuleError> {
        if let Some(rule) = &rule {
            rule.check(&self.language)?;
        }
        self.re_exports = rule;
        Ok(self)
    }

    /// The declared re-export rule, if any.
    pub fn re_exports(&self) -> Option<&ReExportRule> {
        self.re_exports.as_ref()
    }

    /// Declares the kinds a call hierarchy is asked about, replacing any held.
    #[must_use]
    pub fn with_call_hierarchy(mut self, kinds: impl IntoIterator<Item = String>) -> Self {
        self.call_hierarchy = kinds.into_iter().collect();
        self
    }

    /// Whether a call hierarchy is asked about `kind`.
    pub fn asks_call_hierarchy(&self, kind: &str) -> bool {
        self.call_hierarchy.contains(kind)
    }

    /// Every kind a call hierarchy is asked about, ordered.
    pub fn call_hierarchy_kinds(&self) -> impl Iterator<Item = &str> {
        self.call_hierarchy.iter().map(String::as_str)
    }

    /// The first call-hierarchy kind not declared a `unit`: the call pass asks
    /// only about units, so such a declaration could never be honoured.
    ///
    /// # Errors
    /// [`UnitRuleError::CallHierarchyKindNotUnit`] naming language and kind.
    pub fn check_call_hierarchy(&self) -> Result<(), UnitRuleError> {
        match self
            .call_hierarchy
            .iter()
            .find(|kind| self.classes.get(*kind) != Some(&UnitClass::Unit))
        {
            Some(kind) => Err(UnitRuleError::CallHierarchyKindNotUnit {
                language: self.language.clone(),
                kind: kind.clone(),
            }),
            None => Ok(()),
        }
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
    fn container_scope_spelling_round_trips_and_unknown_is_refused() {
        for s in ContainerScope::ALL {
            assert_eq!(s.as_str().parse::<ContainerScope>(), Ok(s));
        }
        assert_eq!(
            "file".parse::<ContainerScope>(),
            Err(UnitRuleError::UnknownScope {
                value: "file".into()
            })
        );
    }

    #[test]
    fn container_declaration_refuses_an_empty_kind() {
        assert_eq!(
            LanguageContainer::new("package", ContainerScope::Directory),
            Ok(LanguageContainer {
                kind: "package".into(),
                scope: ContainerScope::Directory,
            })
        );
        assert_eq!(
            LanguageContainer::new("  ", ContainerScope::Directory),
            Err(UnitRuleError::EmptyContainerKind)
        );
    }

    #[test]
    fn call_hierarchy_kinds_are_declared_apart_from_the_class() {
        let r = rules().with_call_hierarchy(["function_item".to_string()]);
        assert!(r.asks_call_hierarchy("function_item"));
        assert!(!r.asks_call_hierarchy("impl_item"));
        assert_eq!(r.check_call_hierarchy(), Ok(()));
        assert!(
            !rules().asks_call_hierarchy("function_item"),
            "none held by default"
        );
        assert_eq!(
            rules()
                .with_call_hierarchy(["impl_item".to_string()])
                .check_call_hierarchy(),
            Err(UnitRuleError::CallHierarchyKindNotUnit {
                language: "rust".into(),
                kind: "impl_item".into(),
            })
        );
    }

    #[test]
    fn attaching_kinds_are_declared_apart_from_the_class() {
        let held = rules().with_attaches(["attribute_item".to_string()]);
        assert_eq!(
            held.attaches()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
            ["attribute_item"]
        );
        assert!(rules().attaches().is_empty(), "none held by default");
    }

    #[test]
    fn a_re_export_rule_naming_nothing_is_refused() {
        let kinds = |k: &[&str]| k.iter().map(|s| (*s).to_string()).collect();
        let rule = ReExportRule {
            statements: kinds(&["use_declaration"]),
            requires_child: Some("visibility_modifier".into()),
            names: kinds(&["identifier"]),
            separators: kinds(&["::"]),
            ..ReExportRule::default()
        };
        let held = rules()
            .with_re_exports(Some(rule.clone()))
            .expect("whole rule");
        assert_eq!(held.re_exports(), Some(&rule));
        assert_eq!(rules().re_exports(), None, "none held by default");
        for (statements, names, missing) in [
            (kinds(&[]), kinds(&["identifier"]), "statement"),
            (kinds(&["use_declaration"]), kinds(&[]), "name"),
        ] {
            let err = rules()
                .with_re_exports(Some(ReExportRule {
                    statements,
                    names,
                    ..ReExportRule::default()
                }))
                .expect_err("half a rule");
            assert_eq!(
                err,
                UnitRuleError::EmptyReExportRule {
                    language: "rust".into(),
                    missing,
                }
            );
        }
    }

    #[test]
    fn class_semantics_match_the_ruling() {
        assert!(UnitClass::Unit.embeds_content() && UnitClass::Unit.is_summarized());
        assert!(!UnitClass::Container.embeds_content() && UnitClass::Container.is_summarized());
        assert!(!UnitClass::GraphOnly.embeds_content() && !UnitClass::GraphOnly.is_summarized());
    }
}
