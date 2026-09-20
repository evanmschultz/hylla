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

use bage::facts::Resolution;
use bage::lsp::{Client, LspError, byte_offset, position_at};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, ExternalCall, Node, NodeId, Scope, Snapshot,
    SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::{EmbeddingPlanError, EmbeddingUnits};
use crate::lsp::session::LspSessions;
use crate::parser::FileFacts;
use crate::source::SourceTree;

/// Provenance of every edge this pass builds.
pub const LSP_CALLS_PROVENANCE: &str = "lsp.call_hierarchy@0.1.0";

/// The call pass could not build its edges.
#[derive(Debug, Error)]
pub enum CallEdgeError {
    /// A node of a served language could not be classified, so whether it is
    /// a unit to query is unknown.
    #[error("classify units for the call hierarchy: {0}")]
    Units(#[source] Box<EmbeddingPlanError>),
    /// A file holding units could not be read as UTF-8 text for its server.
    #[error("read {path} for its language server: {cause}")]
    Read {
        /// Root-relative path.
        path: Utf8PathBuf,
        /// The cause, verbatim.
        cause: String,
    },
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

#[derive(Debug, Clone)]
struct Unit {
    id: NodeId,
    name: String,
    start: u64,
    end: u64,
}

#[derive(Debug, Clone)]
struct Query {
    unit: NodeId,
    path: Utf8PathBuf,
    line: u32,
    character: u32,
}

#[derive(Debug, Clone)]
struct Position {
    path: Utf8PathBuf,
    line: u32,
    character: u32,
}

/// One language's work: where readiness is probed, then every unit query.
#[derive(Debug, Default)]
struct Plan {
    /// A use of an imported name: it resolves only once the server has loaded
    /// the project, which a server answering file by file cannot fake. `None`
    /// when no unit file uses an import; the first unit's own name probes then,
    /// which no cross-file answer depends on.
    probe: Option<Position>,
    queries: Vec<Query>,
}

/// The first use of an imported name in each file, from the parser's scope
/// facts: the readiness probe [`build`] prefers.
pub fn first_import_uses<'a>(
    facts: impl IntoIterator<Item = &'a FileFacts>,
) -> BTreeMap<Utf8PathBuf, usize> {
    facts
        .into_iter()
        .filter_map(|file| {
            let byte = file
                .scopes
                .as_ref()?
                .occurrences
                .iter()
                .find(|o| o.resolution == Resolution::ImportedName)?
                .start_byte;
            Some((file.linkage.file_path.clone(), byte))
        })
        .collect()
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

/// Units of one language, grouped by root-relative file, each file's text.
#[derive(Default)]
struct LanguageUnits {
    files: BTreeMap<Utf8PathBuf, (String, Vec<Unit>)>,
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
    let mut by_language: BTreeMap<String, LanguageUnits> = BTreeMap::new();
    for node in nodes {
        let Some(language) = crate::router::node_language(&node.core) else {
            continue;
        };
        if !served.contains(language) {
            continue;
        }
        let Some(locator) = &node.core.locator else {
            continue;
        };
        if !units
            .is_unit(&node.core)
            .map_err(|e| CallEdgeError::Units(Box::new(e)))?
        {
            continue;
        }
        let files = &mut by_language.entry(language.to_owned()).or_default().files;
        let file = match files.get_mut(&locator.file_path) {
            Some(file) => file,
            None => {
                let text = read_text(source, &locator.file_path)?;
                files
                    .entry(locator.file_path.clone())
                    .or_insert((text, Vec::new()))
            }
        };
        file.1.push(Unit {
            id: node.core.id.clone(),
            name: node.core.name.to_string(),
            start: locator.start_byte,
            end: locator.end_byte,
        });
    }

    let mut unnamed_units = Vec::new();
    let mut queries: BTreeMap<String, Plan> = BTreeMap::new();
    for (language, units) in &mut by_language {
        let plan = queries.entry(language.clone()).or_default();
        plan.probe = units.files.iter().find_map(|(path, (text, _))| {
            let byte = *import_uses.get(path)?;
            let (line, character) = position_at(text.as_bytes(), byte).ok()?;
            Some(Position {
                path: path.clone(),
                line,
                character,
            })
        });
        let list = &mut plan.queries;
        for (path, (text, file_units)) in &mut units.files {
            file_units.sort_by_key(|u| (u.start, std::cmp::Reverse(u.end)));
            for unit in file_units.iter() {
                match name_offset(text, unit) {
                    Some(byte) => {
                        let (line, character) = position_at(text.as_bytes(), byte)
                            .expect("a name found in the text has a position in it");
                        list.push(Query {
                            unit: unit.id.clone(),
                            path: path.clone(),
                            line,
                            character,
                        });
                    }
                    None => unnamed_units.push(unit.id.clone()),
                }
            }
        }
    }

    let texts: Arc<BTreeMap<(String, Utf8PathBuf), String>> = Arc::new(
        by_language
            .iter()
            .flat_map(|(language, units)| {
                units
                    .files
                    .iter()
                    .map(move |(path, (text, _))| ((language.clone(), path.clone()), text.clone()))
            })
            .collect(),
    );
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
            let Some(target) = innermost(file_units, byte) else {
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
    let Some(first) = plan.queries.first() else {
        return Ok(Vec::new());
    };
    let probe = plan.probe.clone().unwrap_or_else(|| Position {
        path: first.path.clone(),
        line: first.line,
        character: first.character,
    });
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
                    from: query.unit.clone(),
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

fn read_text(source: &SourceTree, path: &Utf8Path) -> Result<String, CallEdgeError> {
    let bytes = source.read(path).map_err(|e| CallEdgeError::Read {
        path: path.to_owned(),
        cause: e.to_string(),
    })?;
    String::from_utf8(bytes).map_err(|e| CallEdgeError::Read {
        path: path.to_owned(),
        cause: e.to_string(),
    })
}

/// First whole-identifier occurrence of the unit's name inside its span: the
/// declaration's own name, which is what a call hierarchy is prepared at.
/// Declaration syntax puts the name before any body, so the first occurrence
/// is the name rather than a use of it.
fn name_offset(text: &str, unit: &Unit) -> Option<usize> {
    let name = unit.name.as_str();
    if name.is_empty() {
        return None;
    }
    let start = usize::try_from(unit.start).ok()?;
    let end = usize::try_from(unit.end).ok()?.min(text.len());
    let span = text.get(start..end)?;
    let ident = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    span.match_indices(name).find_map(|(at, _)| {
        let before = span[..at].chars().next_back();
        let after = span[at + name.len()..].chars().next();
        (!before.is_some_and(ident) && !after.is_some_and(ident)).then_some(start + at)
    })
}

/// The narrowest unit whose span holds `byte`.
fn innermost(units: &[Unit], byte: u64) -> Option<&Unit> {
    units
        .iter()
        .filter(|u| u.start <= byte && byte < u.end)
        .min_by_key(|u| u.end - u.start)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(name: &str, start: u64, end: u64) -> Unit {
        let artifact = ArtifactRef::new("example/calls", "main").expect("artifact");
        Unit {
            id: hylla_model::NodeIdBuilder::new(&artifact)
                .segment(format!("{name}-{start}"))
                .build(),
            name: name.to_owned(),
            start,
            end,
        }
    }

    #[test]
    fn name_offset_skips_longer_identifiers_holding_the_name() {
        let text = "pub fn area_sum() {}\npub fn area() {}\n";
        assert_eq!(name_offset(text, &unit("area", 21, 37)), Some(28));
        assert_eq!(name_offset(text, &unit("area", 0, 20)), None);
        assert_eq!(name_offset(text, &unit("area_sum", 0, 20)), Some(7));
    }

    #[test]
    fn innermost_prefers_the_narrowest_holding_span() {
        let units = [unit("a", 0, 100), unit("b", 10, 40), unit("c", 50, 60)];
        assert_eq!(innermost(&units, 20).map(|u| u.start), Some(10));
        assert_eq!(innermost(&units, 45).map(|u| u.start), Some(0));
        assert_eq!(innermost(&units, 100).map(|u| u.start), None);
    }
}
