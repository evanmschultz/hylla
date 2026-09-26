//! The kinds one ingest will mint and summarize, known from its walk before
//! anything is written (DL-378 items 4 and 7).
//!
//! Every file is routed during the walk, and the route decides which builder
//! runs: markdown goes to the section builder, a paged document to the page
//! builder, every other language to the code builder under its declared unit
//! rules. So the kinds are knowable per language and per format ahead of the
//! first write. EXACT kinds are not — whether one file holds a heading, a
//! trait or a page of text is known only once it is built — so the plan is the
//! per-language upper bound, which is the right bound for a pre-write check:
//! it can only ask for a body the corpus might need, never miss one it will.
//!
//! BOUND, stated: surface walkers (CI workflows, Dockerfiles, lockfiles) mint
//! nodes the enrichment policy does not class summarizable, so they are not
//! planned here.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use bage::parser::Lang;

use crate::Route;
use crate::builder::{
    ARTIFACT_KIND, CONTAINER_KIND_PREFIX, LanguageContainers, MARKDOWN_FILE_KIND,
    MARKDOWN_SECTION_KIND, PAGE_CHUNK_KIND, PAGED_DOC_KIND, PAGED_PAGE_KIND,
};
use crate::embedding::EmbeddingUnits;
use crate::walker::WalkedFile;

/// What brought a planned kind into this ingest — the half of a refusal that
/// tells the user which files to look at.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KindSource {
    /// A parser language the walk routed files to (`rust`, `markdown`).
    Language(String),
    /// A document format the page builder reads (`pdf`, `epub`).
    Format(String),
    /// The artifact node every ingest mints above everything else.
    Artifact,
}

impl fmt::Display for KindSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Language(name) => write!(f, "{name} files"),
            Self::Format(name) => write!(f, "{name} files"),
            Self::Artifact => f.write_str("the artifact node every ingest makes"),
        }
    }
}

/// Every kind this ingest will mint and summarize, each with what brought it
/// in.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IngestPlan {
    kinds: BTreeMap<String, BTreeSet<KindSource>>,
}

impl IngestPlan {
    /// Every planned kind and its sources, in kind order.
    pub fn kinds(&self) -> impl Iterator<Item = (&str, &BTreeSet<KindSource>)> {
        self.kinds.iter().map(|(k, s)| (k.as_str(), s))
    }

    /// What brought `kind` in, if it is planned.
    #[must_use]
    pub fn sources(&self, kind: &str) -> Option<&BTreeSet<KindSource>> {
        self.kinds.get(kind)
    }

    fn add(&mut self, kind: impl Into<String>, source: &KindSource) {
        self.kinds
            .entry(kind.into())
            .or_default()
            .insert(source.clone());
    }
}

/// The kinds the builders will mint and summarize for `walked`.
///
/// `walked` is the files that will be BUILT: a paged document with no loader
/// configured is skipped and reported, so the caller leaves it out.
///
/// Markdown takes its kinds from its ROUTE, never its unit rule: the section
/// builder mints `doc.File`/`doc.Section` and never the code builder's file
/// holder, and containers group only file holders, so a markdown directory
/// forms none. Every other parser language mints the file holder — a builder
/// kind, summarized whatever the rules say — plus each kind its declared rules
/// class as summarized, plus its declared container. Plain text is a parser
/// language like any other here, so it plans `file.Source`.
#[must_use]
pub fn plan_kinds(
    walked: &[WalkedFile],
    units: &EmbeddingUnits,
    containers: &LanguageContainers,
) -> IngestPlan {
    let mut plan = IngestPlan::default();
    plan.add(ARTIFACT_KIND, &KindSource::Artifact);

    let mut languages: BTreeSet<&'static str> = BTreeSet::new();
    let mut formats: BTreeSet<String> = BTreeSet::new();
    for file in walked {
        match file.route {
            Route::Bage(lang) => {
                languages.insert(lang.name());
            }
            Route::Doc => {
                formats.insert(
                    file.path
                        .extension()
                        .map_or_else(|| "document".to_owned(), str::to_ascii_lowercase),
                );
            }
        }
    }

    for language in languages {
        let source = KindSource::Language(language.to_owned());
        if language == Lang::Markdown.name() {
            plan.add(MARKDOWN_FILE_KIND, &source);
            plan.add(MARKDOWN_SECTION_KIND, &source);
            continue;
        }
        plan.add(hylla_model::node::SOURCE_FILE_KIND, &source);
        if let Some(rules) = units.language(language) {
            for (kind, class) in rules.iter() {
                if class == hylla_model::UnitClass::GraphOnly {
                    continue;
                }
                if kind == hylla_model::node::SOURCE_FILE_KIND {
                    plan.add(kind, &source);
                } else {
                    plan.add(format!("code.{kind}"), &source);
                }
            }
        }
        if let Some(container) = containers.get(language) {
            plan.add(
                format!("{CONTAINER_KIND_PREFIX}{}", container.kind),
                &source,
            );
        }
    }

    for format in formats {
        let source = KindSource::Format(format);
        for kind in [PAGED_DOC_KIND, PAGED_PAGE_KIND, PAGE_CHUNK_KIND] {
            plan.add(kind, &source);
        }
    }
    plan
}

/// Why a [`PlanGate`] refused. Boxed because the gate belongs to the host:
/// the ingest crate carries the refusal to it without knowing its type.
pub type PlanRefusal = Box<dyn std::error::Error + Send + Sync + 'static>;

/// A check an ingest must pass after its walk and before its first write.
///
/// Synchronous on purpose: everything it needs is read by the host before the
/// ingest starts, so the check cannot fault on a store mid-ingest and every
/// refusal it raises is about the declaration.
pub trait PlanGate: Send + Sync {
    /// Refuses unless this ingest may proceed with `plan`.
    ///
    /// # Errors
    /// The host's own refusal, carried back through
    /// [`crate::IngestError::PlanRefused`].
    fn check(&self, plan: &IngestPlan) -> Result<(), PlanRefusal>;
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_model::{ContainerScope, LanguageContainer, UnitClass, UnitRules};

    use super::*;

    fn walked(paths: &[&str]) -> Vec<WalkedFile> {
        paths
            .iter()
            .map(|p| {
                let path = Utf8PathBuf::from(*p);
                WalkedFile {
                    route: crate::router::route(&path),
                    path,
                }
            })
            .collect()
    }

    fn units() -> EmbeddingUnits {
        EmbeddingUnits::new([
            UnitRules::new(
                "rust",
                [
                    ("function_item".to_owned(), UnitClass::Unit),
                    ("let_declaration".to_owned(), UnitClass::GraphOnly),
                ],
            )
            .expect("rules"),
            UnitRules::new(
                "markdown",
                [(
                    hylla_model::node::SOURCE_FILE_KIND.to_owned(),
                    UnitClass::Unit,
                )],
            )
            .expect("rules"),
        ])
        .expect("units")
    }

    fn containers() -> LanguageContainers {
        [
            (
                "rust".to_owned(),
                LanguageContainer::new("crate", ContainerScope::Directory).expect("container"),
            ),
            (
                "markdown".to_owned(),
                LanguageContainer::new("folder", ContainerScope::Directory).expect("container"),
            ),
        ]
        .into_iter()
        .collect()
    }

    fn kinds(plan: &IngestPlan) -> Vec<&str> {
        plan.kinds().map(|(k, _)| k).collect()
    }

    /// Markdown plans the section builder's kinds even where its unit rule
    /// and a declared container say otherwise, because neither runs for it.
    #[test]
    fn markdown_plans_its_routes_kinds_not_its_unit_rule() {
        let plan = plan_kinds(&walked(&["README.md"]), &units(), &containers());
        assert_eq!(
            kinds(&plan),
            vec![ARTIFACT_KIND, MARKDOWN_FILE_KIND, MARKDOWN_SECTION_KIND]
        );
    }

    #[test]
    fn a_code_language_plans_its_file_holder_summarized_units_and_container() {
        let plan = plan_kinds(&walked(&["src/lib.rs"]), &units(), &containers());
        assert_eq!(
            kinds(&plan),
            vec![
                "code.function_item",
                "container.artifact",
                "container.crate",
                "file.Source"
            ]
        );
        assert_eq!(
            plan.sources("code.function_item"),
            Some(&BTreeSet::from([KindSource::Language("rust".to_owned())]))
        );
    }

    #[test]
    fn a_paged_document_plans_the_page_spine_under_its_format() {
        let plan = plan_kinds(&walked(&["paper.PDF"]), &units(), &containers());
        assert_eq!(
            kinds(&plan),
            vec![
                ARTIFACT_KIND,
                PAGE_CHUNK_KIND,
                PAGED_DOC_KIND,
                PAGED_PAGE_KIND
            ]
        );
        assert_eq!(
            plan.sources(PAGED_DOC_KIND),
            Some(&BTreeSet::from([KindSource::Format("pdf".to_owned())]))
        );
    }

    /// An empty walk still mints the artifact node and nothing else.
    #[test]
    fn an_empty_walk_plans_the_artifact_node_alone() {
        let plan = plan_kinds(&[], &units(), &containers());
        assert_eq!(kinds(&plan), vec![ARTIFACT_KIND]);
    }
}
