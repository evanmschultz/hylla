//! `implements` edges from each language server's implementation resolution.
//!
//! Every declaration of a served language is asked what implements it. A
//! server answers with the position where the implementing thing NAMES it —
//! `Square` inside `impl Shape for Square`, the implementing method inside its
//! impl block — so a second server hop, go-to-definition at that position,
//! resolves the site to the implementor's own declaration. The innermost
//! declaration holding it is the implementor.
//!
//! Only the POSITION a query is asked at comes from us — the declaration's own
//! name, where the grammar read it inside its span. Both hops of the ANSWER
//! are the server's: no name is matched against a server's reply, and no edge
//! names a node the graph does not already hold.
//!
//! The edge runs implementor -> implemented and is a DEPENDENCY edge: a type
//! that implements a trait depends on that trait, so the trait's summary is
//! part of what the implementor's summary accumulates from (DL-348 items 2, 3).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use bage::lsp::{Client, LspError};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, Scope, Snapshot, SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::EmbeddingUnits;
use crate::lsp::calls::ServerNotReady;
use crate::lsp::documents::Documents;
use crate::lsp::ready::{PassFailure, ReadyGates};
use crate::lsp::session::{LspSessions, SessionScope};
use crate::lsp::symbols::{self, LanguageSymbols, Plan, SymbolError};
use crate::report::{ImplementsGap, ImplementsGapReason};

/// Provenance of every edge this pass builds.
pub const LSP_IMPLEMENTS_PROVENANCE: &str = "lsp.implementation@0.1.0";

/// The implementation pass could not build its edges.
#[derive(Debug, Error)]
pub enum ImplementsEdgeError {
    /// Missing toolchains cannot be repaired by a longer deadline.
    #[error(transparent)]
    MissingExecutable(Box<crate::lsp::session::MissingServerExecutable>),
    /// The declarations to query could not be gathered.
    #[error(transparent)]
    Symbols(#[from] SymbolError),
    /// A server refused or failed a readiness probe or implementation query
    /// within its declared bounds.
    #[error("`{language}` server `{command}`: {cause}")]
    Query {
        /// Parser language name.
        language: String,
        /// Executable as declared.
        command: String,
        /// bage's refusal, verbatim.
        cause: String,
    },
    /// A server stopped saying it was ready and did not say so again, with an
    /// answer, within the declared query bound; see [`ServerNotReady`].
    #[error(transparent)]
    NotReady(Box<ServerNotReady>),
    /// A server named an implementor position that does not exist in the bytes
    /// it was given.
    #[error("`{language}` server named {path}:{line}:{character}, outside the file: {cause}")]
    Position {
        /// Parser language name.
        language: String,
        /// Root-relative path.
        path: Utf8PathBuf,
        /// Zero-based line.
        line: u32,
        /// Zero-based UTF-16 character.
        character: u32,
        /// bage's refusal, verbatim.
        cause: String,
    },
}

/// The pass's result.
#[derive(Debug, Default)]
pub struct ImplementsEdges {
    /// One `implements` edge per distinct (implementor, implemented) pair.
    pub edges: Vec<Edge>,
    /// Declarations whose name does not occur in their own span, so no
    /// position names them to a server.
    pub unnamed_declarations: Vec<NodeId>,
    /// Languages whose server does not advertise `implementationProvider`, so
    /// it was never asked: named, because no edge from it is an absence of
    /// evidence rather than evidence of absence.
    pub unsupported_languages: Vec<String>,
    /// Served languages with no query and no proof that the parsed artifact
    /// has no applicable declaration. An unnamed applicable declaration or
    /// absent parsed evidence must not authorize an empty result.
    pub unqueried_languages: Vec<String>,
}

impl ImplementsEdges {
    /// Every served language this pass asked nothing, with why, sorted by
    /// language: what the ingest report owes a reader of an empty edge set.
    pub fn gaps(&self) -> Vec<ImplementsGap> {
        let mut gaps: Vec<ImplementsGap> = self
            .unsupported_languages
            .iter()
            .map(|language| ImplementsGap {
                language: language.clone(),
                reason: ImplementsGapReason::ServerCannotAnswer,
            })
            .chain(
                self.unqueried_languages
                    .iter()
                    .map(|language| ImplementsGap {
                        language: language.clone(),
                        reason: ImplementsGapReason::NothingDeclaredImplementable,
                    }),
            )
            .collect();
        gaps.sort();
        gaps
    }
}

/// One implementor, already resolved by the server to its own declaration.
struct Implementor {
    /// The declaration that was queried: what is implemented.
    of: NodeId,
    /// Absolute path the server named.
    path: String,
    line: u32,
    character: u32,
}

/// One language's answers, and whether its server can answer at all.
#[derive(Default)]
struct Answered {
    found: Vec<Implementor>,
    unsupported: bool,
}

/// Asks every session what implements each of its language's declarations.
///
/// `root` is the absolute directory the servers were opened at, holding the
/// same bytes `documents` reads. Readiness is gated exactly as the call pass
/// gates it: an empty implementation list from a server that has not loaded
/// the project would otherwise read as "nothing implements this".
///
/// # Errors
/// [`ImplementsEdgeError`] naming the node, file, or server that failed.
#[allow(clippy::too_many_arguments)]
pub async fn build(
    sessions: &mut LspSessions,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    units: &EmbeddingUnits,
    documents: &Documents,
    ready: &Arc<ReadyGates>,
    names: &HashMap<NodeId, u64>,
    artifact: &ArtifactRef,
    version: Snapshot,
    nodes: &[Node],
    depth: &symbols::ContainmentDepth,
) -> Result<ImplementsEdges, ImplementsEdgeError> {
    let served: HashSet<String> = sessions.languages().map(str::to_owned).collect();
    let mut by_language = symbols::collect(
        &served,
        units,
        documents,
        names,
        nodes,
        depth,
        EmbeddingUnits::is_named_declaration as symbols::Select,
        EmbeddingUnits::is_implementable as symbols::Select,
    )?;
    let (queries, unnamed_declarations) = symbols::plan(&mut by_language);
    let unqueried_languages = unqueried(&served, &queries, units, nodes)?;

    let by_language = Arc::new(by_language);
    let queries = Arc::new(queries);
    let absolute = root.to_owned();
    let answers = {
        let declared = Arc::clone(&by_language);
        let queries = Arc::clone(&queries);
        let ready = Arc::clone(ready);
        sessions
            .run_each(parallelism, move |scope, client| {
                let language = scope.language();
                let (Some(plan), Some(declared)) = (queries.get(language), declared.get(language))
                else {
                    return Ok(Answered::default());
                };
                implementors(
                    client,
                    &absolute,
                    scope,
                    &plan.within(scope),
                    declared,
                    &ready,
                )
            })
            .await
    };

    let mut pairs: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut unsupported_languages = Vec::new();
    for answer in answers {
        let answered = answer.output.map_err(|e| {
            if let Some(missing) = e.missing_executable(
                &answer.language,
                &answer.command,
                answer.install_hint.as_deref(),
            ) {
                return ImplementsEdgeError::MissingExecutable(missing);
            }
            e.not_ready(
                &answer.language,
                &answer.command,
                root,
                answer.query_bounds.is_some(),
            )
            .map_or_else(
                || ImplementsEdgeError::Query {
                    language: answer.language.clone(),
                    command: answer.command.clone(),
                    cause: e.to_string(),
                },
                ImplementsEdgeError::NotReady,
            )
        })?;
        // One language may answer through several project sessions.
        if answered.unsupported && !unsupported_languages.contains(&answer.language) {
            unsupported_languages.push(answer.language.clone());
        }
        let Some(declared) = by_language.get(&answer.language) else {
            continue;
        };
        for implementor in answered.found {
            let Some((path, (document, file_symbols))) = Utf8Path::new(&implementor.path)
                .strip_prefix(root)
                .ok()
                .and_then(|rel| declared.files.get_key_value(rel))
            else {
                continue;
            };
            let byte = document
                .byte_offset(implementor.line, implementor.character)
                .map_err(|e| ImplementsEdgeError::Position {
                    language: answer.language.clone(),
                    path: path.clone(),
                    line: implementor.line,
                    character: implementor.character,
                    cause: e.to_string(),
                })? as u64;
            let Some(from) = symbols::innermost(file_symbols, byte) else {
                continue;
            };
            // A type is among its own implementations wherever the server
            // reads the impl header as naming it; that is not a dependency.
            if from.id != implementor.of {
                pairs.insert((from.id.clone(), implementor.of));
            }
        }
    }

    let scope = Scope::Artifact(artifact.clone());
    Ok(ImplementsEdges {
        edges: pairs
            .into_iter()
            .map(|(from, to)| implements_edge(from, to, &scope, version))
            .collect(),
        unnamed_declarations,
        unsupported_languages,
        unqueried_languages,
    })
}

/// An empty plan is authoritative only when declared applicability was checked
/// against parsed nodes. A declaration with no implementable kind cannot prove
/// absence, nor can an applicable declaration whose name could not be queried.
fn unqueried(
    served: &HashSet<String>,
    queries: &BTreeMap<String, Plan>,
    units: &EmbeddingUnits,
    nodes: &[Node],
) -> Result<Vec<String>, SymbolError> {
    let mut unqueried = Vec::new();
    for language in served {
        let declares_applicability = units.language(language).is_some_and(|rules| {
            rules.iter().any(|(kind, class)| {
                kind != hylla_model::node::SOURCE_FILE_KIND
                    && class == hylla_model::UnitClass::Container
            })
        });
        let mut witnessed = false;
        let mut applicable = false;
        for node in nodes {
            if crate::router::node_language(&node.core) != Some(language.as_str()) {
                continue;
            }
            // Classify even unselected kinds: a missing row is not evidence
            // that the parser produced no implementable declarations.
            units
                .is_unit(&node.core)
                .map_err(|e| SymbolError::Units(Box::new(e)))?;
            applicable |= units
                .is_implementable(&node.core)
                .map_err(|e| SymbolError::Units(Box::new(e)))?;
            witnessed = true;
        }
        let asked = queries
            .get(language)
            .is_some_and(|plan| !plan.queries.is_empty());
        if !asked && (!declares_applicability || !witnessed || applicable) {
            unqueried.push(language.clone());
        }
    }
    unqueried.sort();
    Ok(unqueried)
}

/// Runs on the blocking pool: gate, then every query of one language, each
/// answer resolved back to a declaration by the same server.
fn implementors(
    client: &mut Client,
    root: &Utf8Path,
    scope: &SessionScope,
    plan: &Plan,
    declared: &LanguageSymbols,
    ready: &ReadyGates,
) -> Result<Answered, PassFailure> {
    let Some(first) = plan.queries.first() else {
        return Ok(Answered::default());
    };
    ready.wait(scope, client, root, Some(&first.probe()))?;
    let mut found = Vec::new();
    let mut progress = symbols::QueryProgress::new("implements", scope.label(), plan.queries.len());
    for query in &plan.queries {
        progress.tick();
        let sites = match client.implementation(
            root.join(&query.path).as_str(),
            query.document.text(),
            query.line,
            query.character,
        ) {
            Ok(sites) => sites,
            Err(LspError::Unsupported { .. }) => {
                return Ok(Answered {
                    found,
                    unsupported: true,
                });
            }
            // Asked at a declaration's own name in the project: a ready
            // server's refusal there is a wrong position or a broken server,
            // never "implemented by nothing", so it fails the pass, named.
            Err(e) => {
                return Err(PassFailure::asked_at(
                    "implements",
                    &query.path,
                    query.line,
                    query.character,
                )(e));
            }
        };
        for site in sites {
            // The site is where the implementor NAMES what it implements, not
            // the implementor's own declaration; only the server can carry
            // that last step without guessing.
            let Some(rel) = Utf8Path::new(&site.path)
                .strip_prefix(root)
                .ok()
                .map(Utf8Path::to_owned)
            else {
                continue;
            };
            let Some((site_document, site_symbols)) = declared.files.get(&rel) else {
                continue;
            };
            let at = site_document.byte_offset(site.start_line, site.start_char)? as u64;
            if names_its_own_obligation(site_symbols, at, &query.node) {
                continue;
            }
            // The site is a position the same server just named in the
            // project, so its refusal to follow it is not a gap either.
            for declaration in client
                .definition(
                    &site.path,
                    site_document.text(),
                    site.start_line,
                    site.start_char,
                )
                .map_err(PassFailure::asked_at(
                    "implements",
                    &rel,
                    site.start_line,
                    site.start_char,
                ))?
            {
                found.push(Implementor {
                    of: query.node.clone(),
                    path: declaration.path,
                    line: declaration.start_line,
                    character: declaration.start_char,
                });
            }
        }
    }
    Ok(Answered {
        found,
        unsupported: false,
    })
}

/// Whether the site at `at` is the queried declaration NAMING what it
/// implements, rather than something implementing it.
///
/// An impl block names its trait inside its own span, so asking a server about
/// that block answers with a position no declaration narrower than the block
/// holds. A NESTED declaration at the site — `class B(A)` written inside
/// `class A` — is a real implementor, which a plain "inside the query's span"
/// test would have dropped silently.
fn names_its_own_obligation(site_symbols: &[symbols::Symbol], at: u64, query: &NodeId) -> bool {
    symbols::innermost(site_symbols, at).is_some_and(|s| &s.id == query)
}

fn implements_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("implements".into()),
        scope: scope.clone(),
        algo_provenance: LSP_IMPLEMENTS_PROVENANCE.into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(version),
        // A span places a piece inside the bytes it tiles; implementing is not
        // containment.
        span: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lsp::symbols::{Query, Symbol};

    fn symbol(name: &str, start: u64, end: u64, depth: u32) -> Symbol {
        let artifact = ArtifactRef::new("example/implements", "main").expect("artifact");
        Symbol {
            id: hylla_model::NodeIdBuilder::new(&artifact)
                .segment(format!("{name}-{start}"))
                .build(),
            start,
            end,
            name_at: None,
            depth,
            queryable: true,
        }
    }

    #[test]
    fn a_served_language_this_pass_asks_nothing_is_named() {
        let served: HashSet<String> = ["go", "rust", "python"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let mut queries: BTreeMap<String, Plan> = BTreeMap::new();
        // Go: classed implementable by nothing, so `plan` returns no queries.
        queries.insert("go".to_owned(), Plan::default());
        queries.insert(
            "rust".to_owned(),
            Plan {
                queries: vec![Query {
                    node: symbol("Shape", 0, 10, 1).id,
                    path: "src/shapes.rs".into(),
                    document: Arc::new(crate::lsp::documents::Document::new(String::new())),
                    line: 0,
                    character: 6,
                    start: 0,
                    end: 10,
                }],
            },
        );
        // Python: not in `queries` at all — no selected node of that language.
        assert_eq!(
            unqueried(&served, &queries, &EmbeddingUnits::default(), &[]).unwrap(),
            ["go", "python"]
        );
    }

    async fn parsed_nodes(text: &str) -> (EmbeddingUnits, Vec<Node>, HashMap<NodeId, u64>) {
        let artifact = ArtifactRef::new("example/applicability", "main").unwrap();
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let base =
            crate::StorageNodeLookup::read(&storage, &Scope::Artifact(artifact.clone()), None)
                .await
                .unwrap();
        let units = crate::testing::shipped_embedding_units();
        let parsed = crate::parser::FileParser::new()
            .parse_bytes(Utf8Path::new("lib.rs"), text.as_bytes())
            .unwrap();
        let out = crate::builder::CodeBuilder::new(&base, units.language("rust").unwrap())
            .build_file(&artifact, Snapshot::committed(1).unwrap(), &parsed)
            .await
            .unwrap();
        (units, out.nodes, out.name_starts.into_iter().collect())
    }

    #[tokio::test]
    async fn parsed_function_only_artifact_has_authoritative_applicable_empty_plan() {
        let (units, nodes, _) = parsed_nodes("pub fn area() -> i32 { 1 }\n").await;
        assert!(
            nodes
                .iter()
                .any(|n| n.core.kind.as_str() == "code.function_item")
        );
        let served = HashSet::from(["rust".to_owned()]);
        assert!(
            unqueried(&served, &BTreeMap::new(), &units, &nodes)
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            unqueried(&served, &BTreeMap::new(), &units, &[]).unwrap(),
            ["rust"]
        );
        assert!(
            unqueried(
                &served,
                &BTreeMap::new(),
                &EmbeddingUnits::default(),
                &nodes
            )
            .is_err()
        );
        let incomplete = EmbeddingUnits::new([hylla_model::UnitRules::new(
            "rust",
            [("trait_item".into(), hylla_model::UnitClass::Container)],
        )
        .unwrap()])
        .unwrap();
        assert!(unqueried(&served, &BTreeMap::new(), &incomplete, &nodes).is_err());
        let no_applicability = EmbeddingUnits::new([hylla_model::UnitRules::new(
            "rust",
            units.language("rust").unwrap().iter().map(|(kind, class)| {
                (
                    kind.to_owned(),
                    if class == hylla_model::UnitClass::Container {
                        hylla_model::UnitClass::Unit
                    } else {
                        class
                    },
                )
            }),
        )
        .unwrap()])
        .unwrap();
        assert_eq!(
            unqueried(&served, &BTreeMap::new(), &no_applicability, &nodes).unwrap(),
            ["rust"]
        );
    }

    #[tokio::test]
    async fn parsed_applicable_container_requires_its_grammar_name_query() {
        let text = "pub trait Shape { fn area(&self) -> i32; }\n";
        let (units, nodes, names) = parsed_nodes(text).await;
        let dir = tempfile::TempDir::new().unwrap();
        let root = Utf8PathBuf::from_path_buf(dir.path().to_owned()).unwrap();
        std::fs::write(root.join("lib.rs"), text).unwrap();
        let documents = Documents::new(Arc::new(crate::source::SourceTree::dir(root)));
        let served = HashSet::from(["rust".to_owned()]);
        let depth = symbols::ContainmentDepth::default();
        for named in [true, false] {
            let empty = HashMap::new();
            let mut symbols = symbols::collect(
                &served,
                &units,
                &documents,
                if named { &names } else { &empty },
                &nodes,
                &depth,
                EmbeddingUnits::is_named_declaration,
                EmbeddingUnits::is_implementable,
            )
            .unwrap();
            let (queries, unnamed) = symbols::plan(&mut symbols);
            let gaps = unqueried(&served, &queries, &units, &nodes).unwrap();
            if named {
                assert!(unnamed.is_empty());
                assert!(!queries["rust"].queries.is_empty());
                assert!(gaps.is_empty());
            } else {
                assert!(!unnamed.is_empty());
                assert_eq!(gaps, ["rust"]);
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn real_server_implementation_edges_connect_distinct_parsed_declarations() {
        use futures::StreamExt;
        let source = tempfile::TempDir::new().unwrap();
        let root = Utf8PathBuf::from_path_buf(source.path().to_owned()).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"implements_identity\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[lib]\npath = \"lib.rs\"\n[workspace]\n").unwrap();
        std::fs::write(root.join("lib.rs"), "pub trait Shape { fn area(&self) -> u32; }\npub struct Square;\nimpl Shape for Square { fn area(&self) -> u32 { 1 } }\n").unwrap();
        let workspace = tempfile::TempDir::new().unwrap();
        let blobs = tempfile::TempDir::new().unwrap();
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .unwrap();
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let artifact = ArtifactRef::new("example/implements-identity", "main").unwrap();
        let servers = crate::testing::rust_analyzer()
            .in_workspace_root(Utf8PathBuf::from_path_buf(workspace.path().to_owned()).unwrap())
            .with_session_bounds(crate::SessionBounds::default())
            .with_session_pool_policy(crate::SessionPoolPolicy {
                idle_timeout: std::time::Duration::ZERO,
                max_idle: 1,
                query_parallelism: NonZeroUsize::MIN,
                query_in_flight: NonZeroUsize::MIN,
            });
        crate::IngestPipeline::<_, hylla_doc::PdfiumDocLoader, _>::new(
            storage.clone(),
            None,
            hylla_blob_fs::FsBlobStore::new(
                Utf8PathBuf::from_path_buf(blobs.path().to_owned()).unwrap(),
            ),
        )
        .with_language_servers(crate::testing::serverless_languages())
        .with_content_embedding(crate::testing::content_embedding_runtime())
        .with_embedding_units(crate::testing::shipped_embedding_units())
        .with_language_servers(servers)
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("real rust-analyzer implementation evidence");
        let scope = Scope::Artifact(artifact);
        let nodes: Vec<_> = storage
            .nodes(hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .map(Result::unwrap)
            .collect()
            .await;
        let shape = nodes
            .iter()
            .find(|n| n.core.name == "Shape" && n.core.kind.as_str() == "code.trait_item")
            .expect("parsed trait");
        let square = nodes
            .iter()
            .find(|n| n.core.name == "Square" && n.core.kind.as_str() == "code.struct_item")
            .expect("parsed struct");
        assert_ne!(shape.core.id, square.core.id);
        let edges: Vec<_> = storage
            .edges(hylla_model::EdgeQuery {
                scope: Some(scope),
                ..Default::default()
            })
            .map(Result::unwrap)
            .filter(|e| std::future::ready(e.relation_kind.as_deref() == Some("implements")))
            .collect()
            .await;
        assert!(
            edges
                .iter()
                .any(|e| e.from == square.core.id && e.to == shape.core.id),
            "Square must depend on Shape: {edges:?}"
        );
        assert!(
            edges.iter().all(|e| e.from != e.to),
            "self implementations are not dependencies"
        );
        assert!(edges.iter().all(|e| e.edge_family == EdgeFamily::DependsOn
            && e.algo_provenance == LSP_IMPLEMENTS_PROVENANCE));
    }

    #[test]
    fn every_language_asked_nothing_becomes_a_reported_gap_with_its_reason() {
        let edges = ImplementsEdges {
            unsupported_languages: vec!["zig".into()],
            unqueried_languages: vec!["python".into(), "go".into()],
            ..ImplementsEdges::default()
        };
        let gap = |language: &str, reason| ImplementsGap {
            language: language.into(),
            reason,
        };
        assert_eq!(
            edges.gaps(),
            [
                gap("go", ImplementsGapReason::NothingDeclaredImplementable),
                gap("python", ImplementsGapReason::NothingDeclaredImplementable),
                gap("zig", ImplementsGapReason::ServerCannotAnswer),
            ]
        );
    }

    #[test]
    fn a_nested_declaration_at_the_site_is_an_implementor_not_the_query_itself() {
        let outer = symbol("A", 0, 200, 1);
        let nested = symbol("B", 50, 120, 2);
        let site_symbols = [outer.clone(), nested.clone()];

        // `class B(A)` names `A` at byte 60: inside A's span, but held by B.
        assert!(
            !names_its_own_obligation(&site_symbols, 60, &outer.id),
            "a nested declaration naming the query implements it"
        );
        // The query's own header names what IT implements: no narrower
        // declaration holds byte 10.
        assert!(names_its_own_obligation(&site_symbols, 10, &outer.id));
        // A site no declaration holds is nobody's obligation.
        assert!(!names_its_own_obligation(&site_symbols, 500, &outer.id));
    }
}
