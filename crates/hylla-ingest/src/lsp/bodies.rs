//! `references` edges from a body-less container declaration to the body the
//! language server says it declares.
//!
//! A container a language declares by name alone — Rust's `mod report;` — holds
//! none of its own members: its body is another file. Its bytes carry nothing a
//! summary can be grounded in, so without an edge to that body it would be
//! offered for a summary of nothing, and every container above it would wait on
//! that empty summary. The server's go-to-definition at the declaration's own
//! name names the body; that answer is the edge, and it is a DEPENDENCY edge, so
//! the declaration is offered only once its body carries a summary, and that
//! summary is the declaration's grounding.
//!
//! Which nodes are asked is read from the declared rules, never a kind list here:
//! a node the language classes a `container` that holds no containment child.
//! A container with a body of its own holds its members and is never asked.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use bage::lsp::{Client, LspError, SymbolLocation};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, Scope, Snapshot, SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::EmbeddingUnits;
use crate::lsp::calls::ServerNotReady;
use crate::lsp::documents::Documents;
use crate::lsp::ready::{PassFailure, ReadyGates};
use crate::lsp::session::{LspSessions, SessionOutput, SessionScope};
use crate::lsp::symbols::{self, Ask, ByLanguage, ContainmentDepth, OnRefusal, Plan, SymbolError};
use crate::report::{DeclaredBodyGap, DeclaredBodyGapReason};

/// Provenance of every edge this pass builds: the server's go-to-definition.
pub const LSP_DECLARED_BODY_PROVENANCE: &str = "lsp.definition@0.1.0";

/// The verb of every edge this pass builds: a dependency verb, so the frontier
/// waits on the body and the context hands its summary over.
pub const DECLARED_BODY_VERB: &str = "references";

/// The declared-body pass could not build its edges.
#[derive(Debug, Error)]
pub enum DeclaredBodyError {
    /// Missing toolchains cannot be repaired by a longer deadline.
    #[error(transparent)]
    MissingExecutable(Box<crate::lsp::session::MissingServerExecutable>),
    /// The declarations to query could not be gathered.
    #[error(transparent)]
    Symbols(#[from] SymbolError),
    /// A server refused or failed a readiness probe or definition query.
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
    /// A server named a definition position outside the bytes the tree holds.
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
pub struct DeclaredBodyEdges {
    /// One edge per (declaration, body) pair.
    pub edges: Vec<Edge>,
    /// Body-less declarations the server placed nowhere inside the ingested
    /// tree. Each is still offered for a summary with nothing below it.
    pub unresolved: Vec<NodeId>,
    /// Body-less declarations whose name does not occur in their own span.
    pub unnamed: Vec<NodeId>,
}

impl DeclaredBodyEdges {
    /// Every declaration left with no edge to its body, as the ingest report
    /// names it, sorted by node id.
    #[must_use]
    pub fn gaps(&self) -> Vec<DeclaredBodyGap> {
        let mut gaps: Vec<DeclaredBodyGap> = self
            .unresolved
            .iter()
            .map(|id| (id, DeclaredBodyGapReason::ServerPlacedNowhere))
            .chain(
                self.unnamed
                    .iter()
                    .map(|id| (id, DeclaredBodyGapReason::NameAbsentFromSpan)),
            )
            .map(|(id, reason)| DeclaredBodyGap {
                node_id: id.to_string(),
                reason,
            })
            .collect();
        gaps.sort();
        gaps
    }
}

/// The pass's name in its progress lines and failures.
const PASS: &str = "declared bodies";

/// One definition the server named for a queried declaration.
pub(crate) struct Answer {
    of: NodeId,
    of_path: Utf8PathBuf,
    at: SymbolLocation,
}

/// Asks each session where every body-less container declaration of its
/// language is defined, and links each to the file or declaration named. Up
/// to `in_flight` questions are outstanding on each server at once.
///
/// `edges` is the candidate's containment so far: a container that is the
/// source of a `contains` edge has a body of its own and is not asked.
///
/// # Errors
/// [`DeclaredBodyError`] naming the node, file or server that failed.
#[allow(clippy::too_many_arguments)]
pub async fn build(
    sessions: &mut LspSessions,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    in_flight: NonZeroUsize,
    units: &EmbeddingUnits,
    documents: &Documents,
    ready: &Arc<ReadyGates>,
    names: &HashMap<NodeId, u64>,
    artifact: &ArtifactRef,
    version: Snapshot,
    nodes: &[Node],
    edges: &[Edge],
    depth: &ContainmentDepth,
) -> Result<DeclaredBodyEdges, DeclaredBodyError> {
    let served: HashSet<String> = sessions.languages().map(str::to_owned).collect();
    let plan = Arc::new(plan(&served, units, documents, names, nodes, edges, depth)?);
    let answers = ask(sessions, &plan, root, parallelism, in_flight, ready).await;
    fold(&plan, answers, root, documents, artifact, version)
}

/// What the pass asks each served language, and what its answers resolve
/// against. Built without a server.
pub(crate) struct BodiesPlan {
    by_language: ByLanguage,
    queries: BTreeMap<String, Plan>,
    unnamed: Vec<NodeId>,
    /// Root-relative path of every file of the candidate: an answer elsewhere
    /// is no body.
    files: HashSet<String>,
}

/// Plans the pass: every body-less container of a `served` language, at its
/// own name. Only the `contains` edges of `edges` are read, and no
/// language-server pass emits one, so the edges before or after the other
/// passes plan the same.
///
/// # Errors
/// [`DeclaredBodyError::Symbols`] when the declarations cannot be gathered.
pub(crate) fn plan(
    served: &HashSet<String>,
    units: &EmbeddingUnits,
    documents: &Documents,
    names: &HashMap<NodeId, u64>,
    nodes: &[Node],
    edges: &[Edge],
    depth: &ContainmentDepth,
) -> Result<BodiesPlan, DeclaredBodyError> {
    let mut by_language = symbols::collect(
        served,
        units,
        documents,
        names,
        nodes,
        depth,
        EmbeddingUnits::is_named_declaration as symbols::Select,
        EmbeddingUnits::is_implementable as symbols::Select,
    )?;
    ask_only_the_bodyless(&mut by_language, edges);
    let (queries, unnamed) = symbols::plan(&mut by_language);
    let files = nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == hylla_model::node::SOURCE_FILE_KIND)
        .map(|n| n.core.name.to_string())
        .collect();
    Ok(BodiesPlan {
        by_language,
        queries,
        unnamed,
        files,
    })
}

impl BodiesPlan {
    /// One session's share of the pass, on the blocking pool: its gate, then
    /// every planned declaration in the files it answers for.
    pub(crate) fn ask_session(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        root: &Utf8Path,
        ready: &ReadyGates,
        in_flight: NonZeroUsize,
    ) -> Result<Vec<Answer>, PassFailure> {
        let Some(plan) = self.queries.get(scope.language()) else {
            return Ok(Vec::new());
        };
        definitions(client, root, scope, &plan.within(scope), ready, in_flight)
    }
}

/// Asks every session its share of `plan`, at most `parallelism` sessions at
/// once; one output per session, in language order.
pub(crate) async fn ask(
    sessions: &mut LspSessions,
    plan: &Arc<BodiesPlan>,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    in_flight: NonZeroUsize,
    ready: &Arc<ReadyGates>,
) -> Vec<SessionOutput<Result<Vec<Answer>, PassFailure>>> {
    let plan = Arc::clone(plan);
    let ready = Arc::clone(ready);
    let absolute = root.to_owned();
    sessions
        .run_each(parallelism, move |scope, client| {
            plan.ask_session(scope, client, &absolute, &ready, in_flight)
        })
        .await
}

/// Turns the sessions' answers into the pass's edges and gaps. Asks nothing:
/// the first failed session, in the order given, fails the pass.
///
/// # Errors
/// [`DeclaredBodyError`] naming the server that failed, or a position outside
/// its file.
pub(crate) fn fold(
    plan: &BodiesPlan,
    answers: Vec<SessionOutput<Result<Vec<Answer>, PassFailure>>>,
    root: &Utf8Path,
    documents: &Documents,
    artifact: &ArtifactRef,
    version: Snapshot,
) -> Result<DeclaredBodyEdges, DeclaredBodyError> {
    let BodiesPlan {
        by_language,
        queries,
        unnamed,
        files,
    } = plan;
    let mut pairs: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut resolved: HashSet<NodeId> = HashSet::new();
    let mut asked: BTreeSet<NodeId> = BTreeSet::new();
    for answer in answers {
        let found = answer.output.map_err(|e| {
            if let Some(missing) = e.missing_executable(
                &answer.language,
                &answer.command,
                answer.install_hint.as_deref(),
            ) {
                return DeclaredBodyError::MissingExecutable(missing);
            }
            e.not_ready(
                &answer.language,
                &answer.command,
                root,
                answer.query_bounds.is_some(),
            )
            .map_or_else(
                || DeclaredBodyError::Query {
                    language: answer.language.clone(),
                    command: answer.command.clone(),
                    cause: e.to_string(),
                },
                DeclaredBodyError::NotReady,
            )
        })?;
        if let Some(plan) = queries.get(&answer.language) {
            asked.extend(plan.queries.iter().map(|q| q.node.clone()));
        }
        for Answer { of, of_path, at } in found {
            let Some(path) = Utf8Path::new(&at.path)
                .strip_prefix(root)
                .ok()
                .filter(|rel| files.contains(rel.as_str()))
                .map(Utf8Path::to_owned)
            else {
                continue;
            };
            // Only another file is a body; an answer in the asking file is the
            // declaration naming itself.
            if path == of_path {
                continue;
            }
            let document = documents.get(&path)?;
            let position = |line: u32, character: u32| {
                document
                    .byte_offset(line, character)
                    .map_err(|e| DeclaredBodyError::Position {
                        language: answer.language.clone(),
                        path: path.clone(),
                        line,
                        character,
                        cause: e.to_string(),
                    })
            };
            let start = position(at.start_line, at.start_char)? as u64;
            let end = position(at.end_line, at.end_char)? as u64;
            let file_id = crate::builder::code::file_node_id(artifact, path.as_str());
            let to = if names_the_whole_file(document.text(), start, end) {
                file_id
            } else {
                by_language
                    .get(&answer.language)
                    .and_then(|declared| declared.files.get(&path))
                    .and_then(|(_, file_symbols)| symbols::innermost(file_symbols, start))
                    .map_or(file_id, |s| s.id.clone())
            };
            resolved.insert(of.clone());
            pairs.insert((of, to));
        }
    }

    let scope = Scope::Artifact(artifact.clone());
    Ok(DeclaredBodyEdges {
        edges: pairs
            .into_iter()
            .map(|(from, to)| declared_body_edge(from, to, &scope, version))
            .collect(),
        unresolved: asked
            .into_iter()
            .filter(|id| !resolved.contains(id))
            .collect(),
        unnamed: unnamed.clone(),
    })
}

/// Stops asking about every container that holds a member: its body is its own.
fn ask_only_the_bodyless(by_language: &mut ByLanguage, edges: &[Edge]) {
    let holders: HashSet<&NodeId> = edges
        .iter()
        .filter(|e| e.edge_family == EdgeFamily::Contains)
        .map(|e| &e.from)
        .collect();
    for symbols in by_language.values_mut() {
        for (_, file_symbols) in symbols.files.values_mut() {
            for symbol in file_symbols.iter_mut() {
                symbol.queryable &= !holders.contains(&symbol.id);
            }
        }
    }
}

/// Runs on the blocking pool: gate, then every declaration's definition, up to
/// `in_flight` at once.
fn definitions(
    client: &mut Client,
    root: &Utf8Path,
    scope: &SessionScope,
    plan: &Plan,
    ready: &ReadyGates,
    in_flight: NonZeroUsize,
) -> Result<Vec<Answer>, PassFailure> {
    let Some(first) = plan.queries.first() else {
        return Ok(Vec::new());
    };
    ready.wait(scope, client, root, Some(&first.probe()))?;
    let mut progress = symbols::QueryProgress::new(PASS, scope.label(), plan.queries.len());
    answers(&plan.queries, in_flight, &mut progress, |chunk| {
        symbols::definition_many(client, root, chunk, in_flight)
    })
}

/// Asks about every query in chunks through `send` and pairs each definition
/// named with the declaration it answers.
///
/// The position is a body-less declaration's own name in the project, which a
/// loaded server always resolves to itself at least; a refusal there is a
/// wrong position or a broken server, so it fails the pass.
fn answers(
    queries: &[symbols::Query],
    in_flight: NonZeroUsize,
    progress: &mut symbols::QueryProgress<'_>,
    send: impl FnMut(&[Ask<'_>]) -> Vec<Result<Vec<SymbolLocation>, LspError>>,
) -> Result<Vec<Answer>, PassFailure> {
    let asks: Vec<Ask<'_>> = queries.iter().map(symbols::Query::ask).collect();
    let found = symbols::ask_in_chunks(PASS, &asks, in_flight, OnRefusal::Fail, progress, send)?;
    Ok(queries
        .iter()
        .zip(found)
        .flat_map(|(query, found)| {
            found.into_iter().map(|at| Answer {
                of: query.node.clone(),
                of_path: query.path.clone(),
                at,
            })
        })
        .collect())
}

/// Whether a definition range spans the whole file: the server naming a FILE
/// as the thing defined, rather than a declaration inside it. Trailing
/// whitespace is not part of any declaration, so a range may stop before it.
fn names_the_whole_file(text: &str, start: u64, end: u64) -> bool {
    start == 0 && end >= text.trim_end().len() as u64
}

fn declared_body_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(DECLARED_BODY_VERB.into()),
        scope: scope.clone(),
        algo_provenance: LSP_DECLARED_BODY_PROVENANCE.into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(version),
        // A span places a piece inside the bytes it tiles; a declaration's body
        // elsewhere is not containment.
        span: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_range_over_the_whole_file_names_the_file() {
        let text = "//! doc\npub fn a() {}\n\n";
        let body = text.trim_end().len() as u64;
        assert!(names_the_whole_file(text, 0, body));
        assert!(names_the_whole_file(text, 0, text.len() as u64));
        assert!(
            !names_the_whole_file(text, 0, 0),
            "an empty range at the top"
        );
        assert!(!names_the_whole_file(text, 8, body), "a declaration inside");
        assert!(!names_the_whole_file(text, 0, body - 1), "stops short");
    }

    /// `mod report;` holds nothing and is asked; `mod tests { .. }` holds its
    /// members and is not, whatever its name would resolve to.
    #[test]
    fn only_a_container_holding_no_member_is_asked() {
        let artifact = ArtifactRef::new("example/bodies", "main").expect("artifact");
        let id = |s: &str| {
            hylla_model::NodeIdBuilder::new(&artifact)
                .segment(s)
                .build()
        };
        let symbol = |name: &str, start, end| symbols::Symbol {
            id: id(name),
            start,
            end,
            name_at: None,
            depth: 1,
            queryable: true,
        };
        let mut by_language = ByLanguage::new();
        by_language.entry("rust".into()).or_default().files.insert(
            "src/lib.rs".into(),
            (
                Arc::new(crate::lsp::documents::Document::new(
                    "mod report;\nmod tests { fn t() {} }\n".into(),
                )),
                vec![symbol("report", 0, 11), symbol("tests", 12, 35)],
            ),
        );
        let mut contains = declared_body_edge(
            id("tests"),
            id("t"),
            &Scope::Artifact(artifact.clone()),
            Snapshot::committed(1).expect("committed"),
        );
        contains.edge_family = EdgeFamily::Contains;
        contains.relation_kind = None;

        ask_only_the_bodyless(&mut by_language, &[contains]);
        let asked: Vec<&NodeId> = by_language["rust"].files[Utf8Path::new("src/lib.rs")]
            .1
            .iter()
            .filter(|s| s.queryable)
            .map(|s| &s.id)
            .collect();
        assert_eq!(asked, [&id("report")]);
    }

    /// Both kinds of unlinked declaration reach the report, each with its reason.
    #[test]
    fn every_unlinked_declaration_is_a_named_gap() {
        let artifact = ArtifactRef::new("example/bodies", "main").expect("artifact");
        let id = |s: &str| {
            hylla_model::NodeIdBuilder::new(&artifact)
                .segment(s)
                .build()
        };
        let pass = DeclaredBodyEdges {
            edges: Vec::new(),
            unresolved: vec![id("b")],
            unnamed: vec![id("a")],
        };
        assert_eq!(
            pass.gaps(),
            [
                DeclaredBodyGap {
                    node_id: id("a").to_string(),
                    reason: DeclaredBodyGapReason::NameAbsentFromSpan,
                },
                DeclaredBodyGap {
                    node_id: id("b").to_string(),
                    reason: DeclaredBodyGapReason::ServerPlacedNowhere,
                },
            ]
        );
        assert!(DeclaredBodyEdges::default().gaps().is_empty());
    }

    /// Every definition is paired with the declaration that asked, across
    /// chunks; a refusal at ask 5 fails the pass naming that ask, and no ask
    /// of the chunk after it is sent.
    #[test]
    fn answers_pair_by_ask_and_a_refusal_stops_before_the_next_chunk() {
        let artifact = ArtifactRef::new("example/bodies", "main").expect("artifact");
        let document = Arc::new(crate::lsp::documents::Document::new(
            (0..10).map(|n| format!("mod m{n};\n")).collect(),
        ));
        let queries: Vec<symbols::Query> = (0..10u32)
            .map(|n| symbols::Query {
                node: hylla_model::NodeIdBuilder::new(&artifact)
                    .segment(format!("m{n}"))
                    .build(),
                path: "src/lib.rs".into(),
                document: Arc::clone(&document),
                line: n,
                character: 4,
                start: u64::from(n) * 8,
                end: u64::from(n) * 8 + 7,
            })
            .collect();
        let four = NonZeroUsize::new(4).expect("nonzero");
        let body = |line: u32| SymbolLocation {
            path: format!("/root/src/m{line}.rs"),
            start_line: 0,
            start_char: 0,
            end_line: 1,
            end_char: 0,
        };

        let mut progress = symbols::QueryProgress::new(PASS, "rust", queries.len());
        let found = answers(&queries, four, &mut progress, |chunk| {
            chunk.iter().map(|ask| Ok(vec![body(ask.line)])).collect()
        })
        .expect("every ask answered");
        assert_eq!(found.len(), 10);
        for (n, answer) in found.iter().enumerate() {
            assert_eq!(answer.of, queries[n].node);
            assert_eq!(answer.at.path, format!("/root/src/m{n}.rs"));
        }

        let mut sent = Vec::new();
        let failure = answers(&queries, four, &mut progress, |chunk| {
            chunk
                .iter()
                .map(|ask| {
                    sent.push(ask.line);
                    if ask.line == 5 {
                        Err(LspError::Refused {
                            method: "textDocument/definition".to_owned(),
                            code: Some(0),
                            message: "no identifier found".to_owned(),
                        })
                    } else {
                        Ok(vec![body(ask.line)])
                    }
                })
                .collect()
        })
        .err()
        .expect("the refusal fails the pass");
        assert!(
            matches!(
                &failure,
                PassFailure::Refused {
                    pass: PASS,
                    line: 5,
                    ..
                }
            ),
            "{failure:?}"
        );
        assert_eq!(
            sent,
            (0..8).collect::<Vec<_>>(),
            "chunk three is never sent"
        );
    }

    #[test]
    fn the_edge_is_a_dependency_the_frontier_waits_on() {
        let artifact = ArtifactRef::new("example/bodies", "main").expect("artifact");
        let id = |s: &str| {
            hylla_model::NodeIdBuilder::new(&artifact)
                .segment(s)
                .build()
        };
        let edge = declared_body_edge(
            id("src/lib.rs/report"),
            id("src/report.rs"),
            &Scope::Artifact(artifact.clone()),
            Snapshot::committed(1).expect("committed"),
        );
        assert!(edge.is_dependency_ordering(), "{edge:?}");
    }
}
