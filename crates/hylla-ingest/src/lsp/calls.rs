//! `calls` edges from each language server's call hierarchy.
//!
//! Every declared unit of a served language is asked for its outgoing calls;
//! each callee the server names is attached to the innermost declared unit
//! whose span holds the callee's name. A callee outside every unit of the
//! graph — the standard library, an uningested dependency — gets no node and
//! no edge: it is not in the graph, so nothing is fabricated to stand in for it.
//! It is recorded on the calling unit instead, so the edge can be made once
//! the callee is ingested.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use bage::lsp::{Client, LspError, byte_offset};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, ExternalCall, Node, NodeId, Scope, Snapshot,
    SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::EmbeddingUnits;
use crate::lsp::session::LspSessions;
use crate::lsp::symbols::{self, Plan, SymbolError};
use crate::source::SourceTree;

pub use crate::lsp::symbols::first_import_uses;

/// Provenance of every edge this pass builds.
pub const LSP_CALLS_PROVENANCE: &str = "lsp.call_hierarchy@0.1.0";

/// The call pass could not build its edges.
#[derive(Debug, Error)]
pub enum CallEdgeError {
    /// The units to query could not be gathered.
    #[error(transparent)]
    Symbols(#[from] SymbolError),
    /// A server refused or failed a readiness probe or call-hierarchy query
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
    /// A server named a callee position that does not exist in the bytes it
    /// was given.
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
pub struct CallEdges {
    /// One `calls` edge per distinct (caller unit, callee unit) pair.
    pub edges: Vec<Edge>,
    /// Per calling unit, the distinct callees that lie outside every unit of
    /// the graph, sorted.
    pub external: BTreeMap<NodeId, Vec<ExternalCall>>,
    /// Units whose name does not occur in their own span, so no position
    /// names them to a server.
    pub unnamed_units: Vec<NodeId>,
}

/// One outgoing call as the server reported it: the caller unit queried and
/// the callee's name, description and name position.
struct Callee {
    from: NodeId,
    name: String,
    detail: String,
    path: String,
    line: u32,
    character: u32,
}

impl Callee {
    /// The callee as data on its caller; `path` root-relative when the server
    /// placed it inside `root`.
    fn external(&self, root: &Utf8Path) -> ExternalCall {
        ExternalCall {
            name: self.name.clone(),
            detail: self.detail.clone(),
            path: Utf8Path::new(&self.path)
                .strip_prefix(root)
                .map_or_else(|_| self.path.clone(), |rel| rel.to_string()),
            line: self.line,
            character: self.character,
        }
    }
}

/// Asks every session for the outgoing calls of its language's declared units
/// and joins the answers onto `nodes`.
///
/// `root` is the absolute directory the servers were opened at, holding the
/// same bytes `source` reads. Each server is first gated by
/// [`Client::await_ready`] at a use of an imported name (`import_uses`, from
/// [`first_import_uses`]): an empty call list from a server that has not loaded
/// the project would otherwise read as "calls nothing".
///
/// # Errors
/// [`CallEdgeError`] naming the node, file, or server that failed.
#[allow(clippy::too_many_arguments)]
pub async fn build(
    sessions: &mut LspSessions,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    units: &EmbeddingUnits,
    source: &SourceTree,
    import_uses: &BTreeMap<Utf8PathBuf, usize>,
    artifact: &ArtifactRef,
    version: Snapshot,
    nodes: &[Node],
) -> Result<CallEdges, CallEdgeError> {
    let served: HashSet<String> = sessions.languages().map(str::to_owned).collect();
    let mut by_language = symbols::collect(
        &served,
        units,
        source,
        nodes,
        EmbeddingUnits::is_unit as symbols::Select,
        EmbeddingUnits::is_unit as symbols::Select,
    )?;
    let (queries, unnamed_units) = symbols::plan(&mut by_language, import_uses);

    let texts = Arc::new(symbols::texts(&by_language));
    let queries = Arc::new(queries);
    let absolute = root.to_owned();
    let answers = {
        let texts = Arc::clone(&texts);
        let queries = Arc::clone(&queries);
        sessions
            .run_each(parallelism, move |language, client| {
                let Some(plan) = queries.get(language) else {
                    return Ok(Vec::new());
                };
                outgoing(client, &absolute, language, plan, &texts)
            })
            .await
    };

    let mut pairs: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut external: BTreeMap<NodeId, BTreeSet<ExternalCall>> = BTreeMap::new();
    let mut record_external = |callee: &Callee| {
        external
            .entry(callee.from.clone())
            .or_default()
            .insert(callee.external(root));
    };
    for answer in answers {
        let callees = answer.output.map_err(|e| CallEdgeError::Query {
            language: answer.language.clone(),
            command: answer.command.clone(),
            cause: e.to_string(),
        })?;
        let Some(units) = by_language.get(&answer.language) else {
            callees.iter().for_each(&mut record_external);
            continue;
        };
        for callee in callees {
            let Some((path, (text, file_units))) = Utf8Path::new(&callee.path)
                .strip_prefix(root)
                .ok()
                .and_then(|rel| units.files.get_key_value(rel))
            else {
                record_external(&callee);
                continue;
            };
            let byte = byte_offset(text.as_bytes(), callee.line, callee.character).map_err(|e| {
                CallEdgeError::Position {
                    language: answer.language.clone(),
                    path: path.clone(),
                    line: callee.line,
                    character: callee.character,
                    cause: e.to_string(),
                }
            })? as u64;
            let Some(target) = symbols::innermost(file_units, byte) else {
                record_external(&callee);
                continue;
            };
            // A recursive call carries no dependency on anything else.
            if target.id != callee.from {
                pairs.insert((callee.from, target.id.clone()));
            }
        }
    }

    let scope = Scope::Artifact(artifact.clone());
    Ok(CallEdges {
        edges: pairs
            .into_iter()
            .map(|(from, to)| calls_edge(from, to, &scope, version))
            .collect(),
        external: external
            .into_iter()
            .map(|(from, calls)| (from, calls.into_iter().collect()))
            .collect(),
        unnamed_units,
    })
}

/// Runs on the blocking pool: gate, then every query of one language.
fn outgoing(
    client: &mut Client,
    root: &Utf8Path,
    language: &str,
    plan: &Plan,
    texts: &BTreeMap<(String, Utf8PathBuf), String>,
) -> Result<Vec<Callee>, LspError> {
    let text = |path: &Utf8Path| {
        texts
            .get(&(language.to_owned(), path.to_owned()))
            .map(String::as_str)
            .expect("every query's file text is held")
    };
    let Some(probe) = symbols::readiness_probe(plan) else {
        return Ok(Vec::new());
    };
    client.await_ready(
        root.join(&probe.path).as_str(),
        text(&probe.path),
        probe.line,
        probe.character,
    )?;
    let mut callees = Vec::new();
    for query in &plan.queries {
        let targets = client.prepare_call_hierarchy(
            root.join(&query.path).as_str(),
            text(&query.path),
            query.line,
            query.character,
        )?;
        for target in targets {
            for call in client.outgoing_calls(&target)? {
                let at = call.to.location;
                callees.push(Callee {
                    from: query.node.clone(),
                    name: call.to.name,
                    detail: call.to.detail,
                    path: at.path,
                    line: at.start_line,
                    character: at.start_char,
                });
            }
        }
    }
    Ok(callees)
}

fn calls_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("calls".into()),
        scope: scope.clone(),
        algo_provenance: LSP_CALLS_PROVENANCE.into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(version),
        // A span places a piece inside the bytes it tiles; a call is not containment.
        span: None,
    }
}
