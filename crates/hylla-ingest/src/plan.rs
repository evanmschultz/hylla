//! The kinds one ingest will mint and summarize, known from its walk before
//! anything is written (DL-378 items 4 and 7).
//!
//! Each walked file is parsed by the same parse its builder runs — tree-sitter
//! over the file's bytes, which writes nothing — and the plan holds the kinds
//! those parses yield, spelled as the builders store them. So a profile owes a
//! body for exactly the kinds this ingest produces: a crate of functions owes
//! no trait or macro body.
//!
//! BOUNDS, stated: a paged document plans its whole page spine, because which
//! pages exist is known only once the loader reads it and that read stores
//! blobs ([`crate::builder::docload`]). Surface walkers (CI workflows,
//! Dockerfiles, lockfiles) mint nodes the enrichment policy does not class
//! summarizable, so they are not planned.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use camino::Utf8Path;
use hylla_storage::StorageError;

use crate::Route;
use crate::builder::{ARTIFACT_KIND, CONTAINER_KIND_PREFIX, LanguageContainers};
use crate::embedding::EmbeddingUnits;
use crate::parser::FileParser;
use crate::runner::{self, BageBuildError};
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

/// The kinds one file's builder stores, split by who decides their class.
#[derive(Debug, Default)]
pub(crate) struct MintedKinds {
    /// Builder kinds, summarized whatever a declaration says.
    pub(crate) fixed: BTreeSet<&'static str>,
    /// Parser kinds (`code.*`), classed by the file language's unit rules.
    pub(crate) declared: BTreeSet<String>,
}

/// Parser kinds are stored under this prefix; the rest is the declaration's
/// key after [`hylla_model::declared_spelling`].
const PARSER_KIND_PREFIX: &str = "code.";

/// The kinds the builders will mint and summarize for `walked`.
///
/// `walked` is the files that will be BUILT. `read` returns a file's bytes from
/// the tree the build reads.
///
/// A parser kind is planned only when its language's rules class it
/// summarized. One no rule names is left out: the embedding plan and the
/// enrichment policy each refuse it by name, and no body could serve it
/// before the declaration says what it is.
///
/// # Errors
/// The read or parse failure the build would raise for the same file.
pub fn plan_kinds(
    parser: &FileParser,
    walked: &[WalkedFile],
    read: &dyn Fn(&Utf8Path) -> std::io::Result<Vec<u8>>,
    units: &EmbeddingUnits,
    containers: &LanguageContainers,
) -> Result<IngestPlan, BageBuildError<StorageError>> {
    plan_of(
        walked
            .iter()
            .map(|file| runner::minted_kinds(parser, read, file).map(|kinds| (file, kinds))),
        units,
        containers,
    )
}

/// [`plan_kinds`] over kinds already read, one entry per walked file: an
/// ingest plans from the parse it builds from, never from a second one.
///
/// # Errors
/// The first entry's failure.
pub(crate) fn plan_of<'w>(
    minted: impl IntoIterator<
        Item = Result<(&'w WalkedFile, MintedKinds), BageBuildError<StorageError>>,
    >,
    units: &EmbeddingUnits,
    containers: &LanguageContainers,
) -> Result<IngestPlan, BageBuildError<StorageError>> {
    let mut plan = IngestPlan::default();
    plan.add(ARTIFACT_KIND, &KindSource::Artifact);

    for entry in minted {
        let (file, kinds) = entry?;
        let (source, language) = match file.route {
            Route::Bage(lang) => (KindSource::Language(lang.name().to_owned()), Some(lang)),
            Route::Doc => (
                KindSource::Format(
                    file.path
                        .extension()
                        .map_or_else(|| "document".to_owned(), str::to_ascii_lowercase),
                ),
                None,
            ),
            Route::PlainText | Route::Jsonl | Route::EnvTemplate => {
                (KindSource::Format(file.route.kind_name(&file.path)), None)
            }
        };
        for kind in &kinds.fixed {
            plan.add(*kind, &source);
        }
        let Some(language) = language.map(|lang| lang.name()) else {
            continue;
        };
        // The container builder groups file holders and nothing else.
        if kinds.fixed.contains(hylla_model::node::SOURCE_FILE_KIND)
            && let Some(container) = containers.get(language)
        {
            plan.add(
                format!("{CONTAINER_KIND_PREFIX}{}", container.kind),
                &source,
            );
        }
        let Some(rules) = units.language(language) else {
            continue;
        };
        for kind in kinds.declared {
            let Some(parser_kind) = kind.strip_prefix(PARSER_KIND_PREFIX) else {
                continue;
            };
            let summarized = rules
                .classify(&hylla_model::declared_spelling(parser_kind))
                .is_ok_and(hylla_model::UnitClass::is_summarized);
            if summarized {
                plan.add(kind, &source);
            }
        }
    }
    Ok(plan)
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
    use std::collections::HashMap;

    use camino::Utf8PathBuf;
    use hylla_model::{
        ArtifactRef, ContainerScope, LanguageContainer, Scope, Snapshot, UnitClass, UnitRules,
    };

    use super::*;
    use crate::builder::{
        CodeBuilder, MARKDOWN_FILE_KIND, MARKDOWN_SECTION_KIND, PAGE_CHUNK_KIND, PAGED_DOC_KIND,
        PAGED_PAGE_KIND,
    };

    /// `path -> bytes`, standing in for the tree the build reads.
    struct Tree(HashMap<Utf8PathBuf, Vec<u8>>);

    impl Tree {
        fn new(files: &[(&str, &str)]) -> Self {
            Self(
                files
                    .iter()
                    .map(|(p, s)| (Utf8PathBuf::from(*p), s.as_bytes().to_vec()))
                    .collect(),
            )
        }

        fn walked(&self) -> Vec<WalkedFile> {
            let mut paths: Vec<&Utf8PathBuf> = self.0.keys().collect();
            paths.sort();
            paths
                .into_iter()
                .map(|path| WalkedFile {
                    route: crate::router::route(path).expect("a parseable fixture"),
                    path: path.clone(),
                })
                .collect()
        }

        fn read(&self, path: &Utf8Path) -> std::io::Result<Vec<u8>> {
            self.0
                .get(path)
                .cloned()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
        }

        fn plan(&self, units: &EmbeddingUnits) -> IngestPlan {
            plan_kinds(
                &FileParser::new(),
                &self.walked(),
                &|p| self.read(p),
                units,
                &containers(),
            )
            .expect("every fixture file parses")
        }
    }

    /// Declares every Rust kind a crate could hold as summarized, so a kind
    /// missing from a plan is missing because the file lacks it, never because
    /// the rules left it out.
    fn units_with(extra: &[(&str, UnitClass)]) -> EmbeddingUnits {
        let mut rust: Vec<(String, UnitClass)> = [
            ("function_item", UnitClass::Unit),
            ("trait_item", UnitClass::Unit),
            ("macro_definition", UnitClass::Unit),
            ("struct_item", UnitClass::Container),
            ("interstitial", UnitClass::GraphOnly),
            ("file.Source", UnitClass::Container),
            ("let_declaration", UnitClass::GraphOnly),
        ]
        .iter()
        .map(|(k, c)| ((*k).to_owned(), *c))
        .collect();
        rust.extend(extra.iter().map(|(k, c)| ((*k).to_owned(), *c)));
        EmbeddingUnits::new([UnitRules::new("rust", rust).expect("rules")]).expect("units")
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

    /// The finding this guards: a one-file crate used to owe bodies for every
    /// kind Rust could produce. Rules declaring trait and macro kinds
    /// summarized do not bring them in when the file holds neither.
    #[test]
    fn a_functions_only_crate_plans_only_the_kinds_it_holds() {
        let tree = Tree::new(&[("src/lib.rs", "pub fn a() {}\n\npub fn b() {}\n")]);
        assert_eq!(
            kinds(&tree.plan(&units_with(&[]))),
            vec![
                "code.function_item",
                "container.artifact",
                "container.crate",
                "file.Source"
            ]
        );
    }

    /// The accept half of the same check: a trait in the file brings its kind.
    #[test]
    fn a_kind_the_file_holds_is_planned() {
        let tree = Tree::new(&[("src/lib.rs", "pub trait T {}\n")]);
        let plan = tree.plan(&units_with(&[]));
        assert!(
            plan.sources("code.trait_item").is_some(),
            "{:?}",
            kinds(&plan)
        );
        assert!(plan.sources("code.function_item").is_none());
    }

    const ACQUIRES: &str = "pub fn open() {\n    let _f = std::fs::File::open(\"x\");\n}\n";

    /// A user-declared tier-2 kind classed as a summarized unit plans under the
    /// name the builder STORES (`code.ResourceAcquisition`), never the
    /// declaration's spelling — a gate checking the declared spelling asks for
    /// a body no node would ever look up.
    #[tokio::test]
    async fn a_declared_tier2_unit_is_planned_under_the_name_its_nodes_carry() {
        let tree = Tree::new(&[("src/lib.rs", ACQUIRES)]);
        let units = units_with(&[("resource_acquisition", UnitClass::Unit)]);
        let plan = tree.plan(&units);
        assert!(
            plan.sources("code.ResourceAcquisition").is_some(),
            "{:?}",
            kinds(&plan)
        );
        assert!(plan.sources("code.resource_acquisition").is_none());

        // The oracle is the builder itself: the plan's parser kinds are exactly
        // the stored kinds of the built nodes the rules class summarized.
        let parsed = FileParser::new()
            .parse_bytes(Utf8Path::new("src/lib.rs"), ACQUIRES.as_bytes())
            .expect("parse");
        let artifact = ArtifactRef::new("github.com/me/acquires", "main").expect("artifact");
        // A first ingest's base: a real store holding nothing.
        let store = crate::pipeline::StorageNodeLookup::holding(
            &Scope::Artifact(artifact.clone()),
            Vec::new(),
        )
        .await;
        let built = CodeBuilder::new(&store, units.language("rust").expect("fixture rules"))
            .build_file(
                &artifact,
                Snapshot::committed(1).expect("snapshot"),
                &parsed,
            )
            .await
            .expect("build");
        let rules = units.language("rust").expect("rust rules");
        let built_summarized: BTreeSet<&str> = built
            .nodes
            .iter()
            .map(|n| n.core.kind.as_str())
            .filter_map(|k| Some((k, k.strip_prefix(PARSER_KIND_PREFIX)?)))
            .filter(|(_, parser_kind)| {
                rules
                    .classify(&hylla_model::declared_spelling(parser_kind))
                    .is_ok_and(UnitClass::is_summarized)
            })
            .map(|(k, _)| k)
            .collect();
        let planned: BTreeSet<&str> = kinds(&plan)
            .into_iter()
            .filter(|k| k.starts_with(PARSER_KIND_PREFIX))
            .collect();
        assert_eq!(planned, built_summarized);
        assert!(built_summarized.contains("code.ResourceAcquisition"));
    }

    /// Markdown goes to the section builder, so its unit rule and a declared
    /// container never apply; a headless file has no section to plan.
    #[test]
    fn markdown_plans_the_sections_it_holds() {
        let headed = Tree::new(&[("README.md", "# Title\n\nbody\n")]);
        assert_eq!(
            kinds(&headed.plan(&units_with(&[]))),
            vec![ARTIFACT_KIND, MARKDOWN_FILE_KIND, MARKDOWN_SECTION_KIND]
        );
        let headless = Tree::new(&[("NOTES.md", "just prose\n")]);
        assert_eq!(
            kinds(&headless.plan(&units_with(&[]))),
            vec![ARTIFACT_KIND, MARKDOWN_FILE_KIND]
        );
    }

    #[test]
    fn a_paged_document_plans_the_page_spine_under_its_format() {
        let tree = Tree::new(&[("paper.PDF", "")]);
        let plan = tree.plan(&units_with(&[]));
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
        let plan = Tree::new(&[]).plan(&units_with(&[]));
        assert_eq!(kinds(&plan), vec![ARTIFACT_KIND]);
    }

    /// A file the build could not read fails the plan with the build's error.
    #[test]
    fn an_unreadable_file_fails_the_plan_as_the_build_would() {
        let walked = vec![WalkedFile {
            route: crate::router::route(Utf8Path::new("src/gone.rs")).expect("rust routes"),
            path: Utf8PathBuf::from("src/gone.rs"),
        }];
        let err = plan_kinds(
            &FileParser::new(),
            &walked,
            &|_| Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
            &units_with(&[]),
            &containers(),
        )
        .expect_err("no bytes, no plan");
        assert!(
            matches!(err, BageBuildError::Parse { ref path, .. } if path == "src/gone.rs"),
            "{err:?}"
        );
    }
}
