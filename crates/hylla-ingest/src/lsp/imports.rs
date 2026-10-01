//! `imports` edges from each language server's go-to-definition.
//!
//! Every use of an imported name the parser resolved definitely is put to the
//! server, and the definition it names decides the target. A definition outside
//! the ingested tree — the standard library, an uningested dependency — gets no
//! node and no edge: it is not in the graph, so nothing is fabricated to stand
//! in for it.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use bage::facts::Resolution;
use bage::lsp::{Client, LspError, byte_offset, position_at};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, Scope, Snapshot, SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::{EmbeddingPlanError, EmbeddingUnits};
use crate::lsp::session::LspSessions;
use crate::lsp::symbols::ContainmentDepth;
use crate::parser::FileFacts;
use crate::source::SourceTree;

/// Provenance of every edge this pass builds.
pub const LSP_IMPORTS_PROVENANCE: &str = "lsp.definition@0.1.0";

/// The import pass could not build its edges.
#[derive(Debug, Error)]
pub enum ImportEdgeError {
    /// A node of a served language could not be classified, so whether it is a
    /// unit is unknown.
    #[error("classify units for go-to-definition: {0}")]
    Units(#[source] Box<EmbeddingPlanError>),
    /// A file holding imported-name uses could not be read as UTF-8 text.
    #[error("read {path} for its language server: {cause}")]
    Read {
        /// Root-relative path.
        path: Utf8PathBuf,
        /// The cause, verbatim.
        cause: String,
    },
    /// A server never loaded the project: it reported a failed load, or never
    /// became ready.
    #[error(transparent)]
    NotLoaded(Box<crate::lsp::ready::ServerNotLoaded>),
    /// A loaded server refused or failed a definition query within its
    /// declared bounds.
    #[error("`{language}` server `{command}`: {cause}")]
    Query {
        /// Parser language name.
        language: String,
        /// Executable as declared.
        command: String,
        /// bage's refusal, verbatim.
        cause: String,
    },
    /// A server named a definition position that does not exist in the bytes
    /// the tree holds for that file.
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
pub struct ImportEdges {
    /// One `imports` edge per distinct (from, to) pair.
    pub edges: Vec<Edge>,
    /// Root-relative paths of definitions the server placed outside the
    /// ingested tree, with how many uses reached each: an uningested
    /// dependency the graph deliberately holds no node for.
    pub external: BTreeMap<String, usize>,
}

#[derive(Debug, Clone)]
struct Unit {
    id: NodeId,
    start: u64,
    end: u64,
    /// Containers above it: what [`innermost`] resolves by.
    depth: u32,
}

/// One file of the ingested tree: its bytes, its own node, and the declared
/// units tiling it.
#[derive(Debug, Clone)]
struct FileIndex {
    text: String,
    file_id: NodeId,
    units: Vec<Unit>,
}

/// One position to put to a server, and the node the use sits in.
#[derive(Debug, Clone)]
struct Query {
    from: NodeId,
    from_file: NodeId,
    path: Utf8PathBuf,
    line: u32,
    character: u32,
}

/// One language's work: where readiness is probed, then every query.
#[derive(Debug, Default)]
struct Plan {
    probe: Option<(Utf8PathBuf, u32, u32)>,
    queries: Vec<Query>,
}

/// One definition as the server reported it, against the query that asked.
struct Definition {
    from: NodeId,
    from_file: NodeId,
    path: String,
    line: u32,
    character: u32,
}

/// Asks every session where each definite use of an imported name is defined,
/// and turns the answers into `imports` edges.
///
/// `root` is the absolute directory the servers were opened at, holding the
/// same bytes `source` reads. Each server is gated by [`Client::await_ready`]
/// at the first position it will be asked about: an empty answer from a server
/// that has not loaded the project would otherwise read as "defined nowhere".
///
/// # Errors
/// [`ImportEdgeError`] naming the file or server that failed.
#[allow(clippy::too_many_arguments)]
pub async fn build(
    sessions: &mut LspSessions,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    units: &EmbeddingUnits,
    source: &SourceTree,
    facts: &[FileFacts],
    artifact: &ArtifactRef,
    version: Snapshot,
    nodes: &[Node],
    depth: &ContainmentDepth,
) -> Result<ImportEdges, ImportEdgeError> {
    let served: HashSet<String> = sessions.languages().map(str::to_owned).collect();

    // Which files each served language owns, and the unit tiling of every one.
    let mut language_files: BTreeMap<String, BTreeSet<Utf8PathBuf>> = BTreeMap::new();
    let mut index: BTreeMap<Utf8PathBuf, FileIndex> = BTreeMap::new();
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
        let path = &locator.file_path;
        if !index.contains_key(path) {
            let text = read_text(source, path)?;
            index.insert(
                path.clone(),
                FileIndex {
                    text,
                    file_id: crate::builder::code::file_node_id(artifact, path.as_str()),
                    units: Vec::new(),
                },
            );
        }
        language_files
            .entry(language.to_owned())
            .or_default()
            .insert(path.clone());
        if units
            .is_unit(&node.core)
            .map_err(|e| ImportEdgeError::Units(Box::new(e)))?
        {
            index
                .get_mut(path)
                .expect("the file was just indexed")
                .units
                .push(Unit {
                    id: node.core.id.clone(),
                    start: locator.start_byte,
                    end: locator.end_byte,
                    depth: depth.of_node(&node.core.id),
                });
        }
    }
    for file in index.values_mut() {
        file.units
            .sort_by_key(|u| (u.start, std::cmp::Reverse(u.end)));
    }

    // Every definite use of an imported name, attributed to the innermost unit
    // holding it: the position whose definition the server decides.
    let owner: BTreeMap<&Utf8Path, &str> = language_files
        .iter()
        .flat_map(|(language, files)| {
            files
                .iter()
                .map(move |path| (path.as_path(), language.as_str()))
        })
        .collect();
    let mut plans: BTreeMap<String, Plan> = BTreeMap::new();
    for file in facts {
        let path = &file.linkage.file_path;
        let (Some(language), Some(entry), Some(scopes)) = (
            owner.get(path.as_path()).copied(),
            index.get(path),
            file.scopes.as_ref(),
        ) else {
            continue;
        };
        let plan = plans.entry(language.to_owned()).or_default();
        for occurrence in &scopes.occurrences {
            if occurrence.resolution != Resolution::ImportedName {
                continue;
            }
            let Ok(byte) = u64::try_from(occurrence.start_byte) else {
                continue;
            };
            let Ok((line, character)) = position_at(entry.text.as_bytes(), occurrence.start_byte)
            else {
                continue;
            };
            plan.queries.push(Query {
                from: innermost(&entry.units, byte)
                    .map_or_else(|| entry.file_id.clone(), |u| u.id.clone()),
                from_file: entry.file_id.clone(),
                path: path.clone(),
                line,
                character,
            });
        }
    }
    for plan in plans.values_mut() {
        plan.probe = plan
            .queries
            .first()
            .map(|q| (q.path.clone(), q.line, q.character));
    }

    let texts: Arc<BTreeMap<Utf8PathBuf, String>> = Arc::new(
        index
            .iter()
            .map(|(path, file)| (path.clone(), file.text.clone()))
            .collect(),
    );
    let plans = Arc::new(plans);
    let absolute = root.to_owned();
    let answers = {
        let texts = Arc::clone(&texts);
        let plans = Arc::clone(&plans);
        sessions
            .run_each(parallelism, move |language, client| {
                let Some(plan) = plans.get(language) else {
                    return Ok(Vec::new());
                };
                definitions(client, &absolute, language, plan, &texts)
            })
            .await
    };

    let mut pairs: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut external: BTreeMap<String, usize> = BTreeMap::new();
    for answer in answers {
        if let Err(failed) = &answer.output
            && let Some(not_loaded) =
                crate::lsp::ready::not_loaded(artifact, root, &answer.asked(), failed)
        {
            return Err(ImportEdgeError::NotLoaded(not_loaded));
        }
        let found = answer.output.map_err(|e| ImportEdgeError::Query {
            language: answer.language.clone(),
            command: answer.command.clone(),
            cause: e.to_string(),
        })?;
        for definition in found {
            let Some((path, target)) = Utf8Path::new(&definition.path)
                .strip_prefix(root)
                .ok()
                .and_then(|rel| index.get_key_value(rel))
            else {
                *external.entry(definition.path.clone()).or_default() += 1;
                continue;
            };
            // A definition in the file that asked is not a cross-file edge.
            if target.file_id == definition.from_file {
                continue;
            }
            let byte = byte_offset(
                target.text.as_bytes(),
                definition.line,
                definition.character,
            )
            .map_err(|e| ImportEdgeError::Position {
                language: answer.language.clone(),
                path: path.clone(),
                line: definition.line,
                character: definition.character,
                cause: e.to_string(),
            })? as u64;
            let to = innermost(&target.units, byte)
                .map_or_else(|| target.file_id.clone(), |u| u.id.clone());
            pairs.insert((definition.from_file.clone(), target.file_id.clone()));
            if to != target.file_id || definition.from != definition.from_file {
                pairs.insert((definition.from, to));
            }
        }
    }

    let scope = Scope::Artifact(artifact.clone());
    Ok(ImportEdges {
        edges: pairs
            .into_iter()
            .map(|(from, to)| imports_edge(from, to, &scope, version))
            .collect(),
        external,
    })
}

/// Runs on the blocking pool: gate, then every definition query of one language.
fn definitions(
    client: &mut Client,
    root: &Utf8Path,
    language: &str,
    plan: &Plan,
    texts: &BTreeMap<Utf8PathBuf, String>,
) -> Result<Vec<Definition>, LspError> {
    let text = |path: &Utf8Path| {
        texts
            .get(path)
            .map(String::as_str)
            .expect("every query's file text is held")
    };
    let Some((probe_path, probe_line, probe_char)) = plan.probe.clone() else {
        return Ok(Vec::new());
    };
    client.await_ready(
        root.join(&probe_path).as_str(),
        text(&probe_path),
        probe_line,
        probe_char,
    )?;
    let mut found = Vec::new();
    let mut progress =
        crate::lsp::symbols::QueryProgress::new("imports", language, plan.queries.len());
    for query in &plan.queries {
        progress.tick();
        let absolute = root.join(&query.path);
        let here = text(&query.path);
        for at in client.definition(absolute.as_str(), here, query.line, query.character)? {
            // An answer inside the asking file says nothing about another file:
            // a package qualifier resolves to its own import declaration (gopls
            // does exactly this). Ask the server again where IT pointed — one
            // bounded hop, so the target is still the server's answer and never
            // an inference of ours.
            let answers = if at.path == absolute.as_str() {
                client.definition(absolute.as_str(), here, at.start_line, at.start_char)?
            } else {
                vec![at]
            };
            for at in answers {
                found.push(Definition {
                    from: query.from.clone(),
                    from_file: query.from_file.clone(),
                    path: at.path,
                    line: at.start_line,
                    character: at.start_char,
                });
            }
        }
    }
    Ok(found)
}

fn read_text(source: &SourceTree, path: &Utf8Path) -> Result<String, ImportEdgeError> {
    let bytes = source.read(path).map_err(|e| ImportEdgeError::Read {
        path: path.to_owned(),
        cause: e.to_string(),
    })?;
    String::from_utf8(bytes).map_err(|e| ImportEdgeError::Read {
        path: path.to_owned(),
        cause: e.to_string(),
    })
}

/// The DEEPEST unit whose span holds `byte`, by containment.
///
/// Width is only the tie-break containment cannot make: a split cuts a unit and
/// the unit nested inside it independently, so a parent piece can be narrower
/// than the child it holds and width alone would read the parent as innermost.
fn innermost(units: &[Unit], byte: u64) -> Option<&Unit> {
    units
        .iter()
        .filter(|u| u.start <= byte && byte < u.end)
        .min_by_key(|u| (std::cmp::Reverse(u.depth), u.end - u.start))
}

fn imports_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: LSP_IMPORTS_PROVENANCE.into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(version),
        // A span places a piece inside the bytes it tiles; an import is not containment.
        span: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(segment: &str, start: u64, end: u64, depth: u32) -> Unit {
        let artifact = ArtifactRef::new("example/imports", "main").expect("artifact");
        Unit {
            id: hylla_model::NodeIdBuilder::new(&artifact)
                .segment(segment)
                .build(),
            start,
            end,
            depth,
        }
    }

    #[test]
    fn innermost_prefers_the_deeper_holding_span() {
        let units = [
            unit("a", 0, 100, 0),
            unit("b", 10, 40, 1),
            unit("c", 50, 60, 1),
        ];
        assert_eq!(innermost(&units, 20).map(|u| u.start), Some(10));
        assert_eq!(innermost(&units, 45).map(|u| u.start), Some(0));
        assert_eq!(innermost(&units, 100).map(|u| u.start), None);
    }

    /// The split leaves a parent piece able to be narrower than a child it
    /// holds, so width would read the parent as innermost and put the child's
    /// imports on it.
    #[test]
    fn a_parent_piece_narrower_than_the_child_it_holds_is_not_the_innermost() {
        let units = [unit("outer_1", 100, 150, 1), unit("inner", 120, 400, 2)];
        assert_eq!(innermost(&units, 130).map(|u| u.start), Some(120));
    }
}
