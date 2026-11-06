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
//! summary is the declaration's grounding (DL-348 items 2, 3).
//!
//! Which nodes are asked is read from the declared rules, never a kind list here:
//! a node the language classes a `container` that holds no containment child.
//! A container with a body of its own holds its members and is never asked.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use bage::lsp::{Client, SymbolLocation};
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
use crate::lsp::symbols::{self, ByLanguage, ContainmentDepth, Plan, SymbolError};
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

/// One definition the server named for a queried declaration.
struct Answer {
    of: NodeId,
    of_path: Utf8PathBuf,
    at: SymbolLocation,
}

/// Asks each session where every body-less container declaration of its
/// language is defined, and links each to the file or declaration named.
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
    units: &EmbeddingUnits,
    documents: &Documents,
    ready: &Arc<ReadyGates>,
    names: &HashMap<NodeId, u64>,
    artifact: &ArtifactRef,
    version: Snapshot,
    axes: hylla_model::AxisWindows,
    nodes: &[Node],
    edges: &[Edge],
    depth: &ContainmentDepth,
) -> Result<DeclaredBodyEdges, DeclaredBodyError> {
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
    ask_only_the_bodyless(&mut by_language, edges);
    let (queries, unnamed) = symbols::plan(&mut by_language);

    let by_language = Arc::new(by_language);
    let queries = Arc::new(queries);
    let absolute = root.to_owned();
    let answers = {
        let queries = Arc::clone(&queries);
        let ready = Arc::clone(ready);
        sessions
            .run_each(parallelism, move |scope, client| {
                let Some(plan) = queries.get(scope.language()) else {
                    return Ok(Vec::new());
                };
                definitions(client, &absolute, scope, &plan.within(scope), &ready)
            })
            .await
    };

    let files: HashSet<&str> = nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == hylla_model::node::SOURCE_FILE_KIND)
        .map(|n| n.core.name.as_str())
        .collect();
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
            .map(|(from, to)| declared_body_edge(from, to, &scope, version, axes))
            .collect(),
        unresolved: asked
            .into_iter()
            .filter(|id| !resolved.contains(id))
            .collect(),
        unnamed,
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

/// Runs on the blocking pool: gate, then one definition query per declaration.
fn definitions(
    client: &mut Client,
    root: &Utf8Path,
    scope: &SessionScope,
    plan: &Plan,
    ready: &ReadyGates,
) -> Result<Vec<Answer>, PassFailure> {
    let Some(first) = plan.queries.first() else {
        return Ok(Vec::new());
    };
    ready.wait(scope, client, root, Some(&first.probe()))?;
    let mut found = Vec::new();
    let mut progress =
        symbols::QueryProgress::new("declared bodies", scope.label(), plan.queries.len());
    for query in &plan.queries {
        progress.tick();
        // The position is a body-less declaration's own name in the project,
        // which a loaded server always resolves to itself at least; a refusal
        // there is a wrong position or a broken server, so it fails the pass.
        for at in client
            .definition(
                root.join(&query.path).as_str(),
                query.document.text(),
                query.line,
                query.character,
            )
            .map_err(PassFailure::asked_at(
                "declared bodies",
                &query.path,
                query.line,
                query.character,
            ))?
        {
            found.push(Answer {
                of: query.node.clone(),
                of_path: query.path.clone(),
                at,
            });
        }
    }
    Ok(found)
}

/// Whether a definition range spans the whole file: the server naming a FILE
/// as the thing defined, rather than a declaration inside it. Trailing
/// whitespace is not part of any declaration, so a range may stop before it.
fn names_the_whole_file(text: &str, start: u64, end: u64) -> bool {
    start == 0 && end >= text.trim_end().len() as u64
}

fn declared_body_edge(
    from: NodeId,
    to: NodeId,
    scope: &Scope,
    version: Snapshot,
    axes: hylla_model::AxisWindows,
) -> Edge {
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
        axes,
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
            hylla_test_support::fixtures::fixture_axes(),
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
            hylla_test_support::fixtures::fixture_axes(),
        );
        assert!(edge.is_dependency_ordering(), "{edge:?}");
    }
}
