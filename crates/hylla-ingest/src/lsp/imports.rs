//! `imports` edges from each language server's go-to-definition.
//!
//! Every use of an imported name the parser resolved definitely is put to the
//! server, and the definition it names decides the target. A definition outside
//! the ingested tree — the standard library, an uningested dependency — gets no
//! node and no edge: it is not in the graph, so nothing is fabricated to stand
//! in for it.
//!
//! A use the server cannot follow out of its own file at all — a package that
//! is not installed, a server without that resolution — is never a refusal
//! (DL-567): it is reported per file as an [`UnresolvedImport`].

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use bage::facts::Resolution;
use bage::lsp::Client;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, Scope, Snapshot, SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::{EmbeddingPlanError, EmbeddingUnits};
use crate::lsp::calls::ServerNotReady;
use crate::lsp::documents::{Document, Documents};
use crate::lsp::ready::{PassFailure, ReadyGates};
use crate::lsp::session::{LspSessions, SessionScope};
use crate::lsp::symbols::{ContainmentDepth, SymbolError};
use crate::parser::FileFacts;

/// Provenance of every edge this pass builds.
pub const LSP_IMPORTS_PROVENANCE: &str = "lsp.definition@0.1.0";

/// The import pass could not build its edges.
#[derive(Debug, Error)]
pub enum ImportEdgeError {
    /// Missing toolchains cannot be repaired by a longer deadline.
    #[error(transparent)]
    MissingExecutable(Box<crate::lsp::session::MissingServerExecutable>),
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
    /// A server refused or failed a readiness probe or definition query within
    /// its declared bounds.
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
    /// Every use the server placed nowhere outside its own file, in path and
    /// line order.
    pub unresolved: Vec<UnresolvedImport>,
}

/// One use of an imported name its server could not follow out of the file
/// using it: no answer, or every answer back inside that file. The usual cause
/// is a package the server cannot find; the import carries no edge and its
/// target is unknown, so it is named rather than read as importing nothing.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct UnresolvedImport {
    /// Root-relative file holding the use.
    pub path: Utf8PathBuf,
    /// One-based line of the use.
    pub line: u32,
    /// The imported name used there.
    pub name: String,
    /// Parser language name.
    pub language: String,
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
    document: Arc<Document>,
    file_id: NodeId,
    units: Vec<Unit>,
}

/// One position to put to a server, and the node the use sits in.
#[derive(Debug, Clone)]
struct Query {
    from: NodeId,
    from_file: NodeId,
    path: Utf8PathBuf,
    document: Arc<Document>,
    line: u32,
    character: u32,
    /// The imported name used there.
    name: String,
}

/// One language's work: every query, in file order, and where each of its
/// files declares a name.
#[derive(Debug, Default)]
struct Plan {
    queries: Vec<Query>,
    /// Per root-relative file, the byte offset of every declaration's name. An
    /// answer landing on one inside the asking file is that file's own
    /// declaration, which an import of a sibling module legitimately reaches;
    /// any other answer inside it is the import statement itself.
    declared: HashMap<Utf8PathBuf, HashSet<u64>>,
}

impl Plan {
    /// The queries about files `scope` answers for, in the same order, with
    /// the declarations of those files.
    fn within(&self, scope: &SessionScope) -> Self {
        Self {
            queries: self
                .queries
                .iter()
                .filter(|q| scope.serves(&q.path))
                .cloned()
                .collect(),
            declared: self
                .declared
                .iter()
                .filter(|(path, _)| scope.serves(path))
                .map(|(path, names)| (path.clone(), names.clone()))
                .collect(),
        }
    }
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
/// same bytes `documents` reads. Each server first passes its readiness gate
/// (`ready`): an empty answer from a server that has not loaded the project
/// would otherwise read as "defined nowhere".
///
/// # Errors
/// [`ImportEdgeError`] naming the file or server that failed.
#[allow(clippy::too_many_arguments)]
pub async fn build(
    sessions: &mut LspSessions,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    units: &EmbeddingUnits,
    documents: &Documents,
    ready: &Arc<ReadyGates>,
    names: &HashMap<NodeId, u64>,
    facts: &[FileFacts],
    artifact: &ArtifactRef,
    version: Snapshot,
    axes: hylla_model::AxisWindows,
    nodes: &[Node],
    depth: &ContainmentDepth,
) -> Result<ImportEdges, ImportEdgeError> {
    let served: HashSet<String> = sessions.languages().map(str::to_owned).collect();
    let mut declared: HashMap<Utf8PathBuf, HashSet<u64>> = HashMap::new();
    for node in nodes {
        if let (Some(locator), Some(&at)) = (&node.core.locator, names.get(&node.core.id)) {
            declared
                .entry(locator.file_path.clone())
                .or_default()
                .insert(at);
        }
    }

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
            let document = documents.get(path).map_err(|e| match e {
                SymbolError::Read { path, cause } => ImportEdgeError::Read { path, cause },
                SymbolError::Units(e) => ImportEdgeError::Units(e),
            })?;
            index.insert(
                path.clone(),
                FileIndex {
                    document,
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
        if let Some(at) = declared.remove(path) {
            plan.declared.insert(path.clone(), at);
        }
        for occurrence in &scopes.occurrences {
            if occurrence.resolution != Resolution::ImportedName {
                continue;
            }
            let Ok(byte) = u64::try_from(occurrence.start_byte) else {
                continue;
            };
            let Ok((line, character)) = entry.document.position_at(occurrence.start_byte) else {
                continue;
            };
            plan.queries.push(Query {
                from: innermost(&entry.units, byte)
                    .map_or_else(|| entry.file_id.clone(), |u| u.id.clone()),
                from_file: entry.file_id.clone(),
                path: path.clone(),
                document: Arc::clone(&entry.document),
                line,
                character,
                name: occurrence.name.clone(),
            });
        }
    }

    let plans = Arc::new(plans);
    let absolute = root.to_owned();
    let answers = {
        let plans = Arc::clone(&plans);
        let ready = Arc::clone(ready);
        sessions
            .run_each(parallelism, move |scope, client| {
                let Some(plan) = plans.get(scope.language()) else {
                    return Ok((Vec::new(), Vec::new()));
                };
                definitions(client, &absolute, scope, &plan.within(scope), &ready)
            })
            .await
    };

    let mut pairs: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut external: BTreeMap<String, usize> = BTreeMap::new();
    let mut unresolved: Vec<UnresolvedImport> = Vec::new();
    for answer in answers {
        let (found, stayed) = answer.output.map_err(|e| {
            if let Some(missing) = e.missing_executable(
                &answer.language,
                &answer.command,
                answer.install_hint.as_deref(),
            ) {
                return ImportEdgeError::MissingExecutable(missing);
            }
            e.not_ready(
                &answer.language,
                &answer.command,
                root,
                answer.query_bounds.is_some(),
            )
            .map_or_else(
                || ImportEdgeError::Query {
                    language: answer.language.clone(),
                    command: answer.command.clone(),
                    cause: e.to_string(),
                },
                ImportEdgeError::NotReady,
            )
        })?;
        unresolved.extend(stayed);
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
            let byte = target
                .document
                .byte_offset(definition.line, definition.character)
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

    unresolved.sort();
    let scope = Scope::Artifact(artifact.clone());
    Ok(ImportEdges {
        edges: pairs
            .into_iter()
            .map(|(from, to)| imports_edge(from, to, &scope, version, axes))
            .collect(),
        external,
        unresolved,
    })
}

/// Runs on the blocking pool: gate, then every definition query of one
/// language. Returns the definitions found and the uses that found none
/// outside their own file.
fn definitions(
    client: &mut Client,
    root: &Utf8Path,
    scope: &SessionScope,
    plan: &Plan,
    ready: &ReadyGates,
) -> Result<(Vec<Definition>, Vec<UnresolvedImport>), PassFailure> {
    if plan.queries.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    // Never an import position as the fallback: a server answers nothing
    // outside the file at the use of a package it cannot find, however loaded
    // it is (DL-567). A scope declaring anything has a planned gate; one
    // declaring nothing has no declaration to judge readiness at, and each
    // use its server leaves in the file is reported unresolved below.
    ready.wait(scope, client, root, None)?;
    let mut found = Vec::new();
    let mut stayed = Vec::new();
    let mut progress =
        crate::lsp::symbols::QueryProgress::new("imports", scope.label(), plan.queries.len());
    for query in &plan.queries {
        progress.tick();
        let absolute = root.join(&query.path);
        let here = query.document.text();
        // Reached a declaration: in another file, or one of this file's own.
        let mut resolved = false;
        for at in definition_or_refusal(client, &absolute, here, query.line, query.character)? {
            // An answer inside the asking file says nothing about another file:
            // a package qualifier resolves to its own import declaration (gopls
            // does exactly this). Ask the server again where IT pointed — one
            // bounded hop, so the target is still the server's answer and never
            // an inference of ours.
            let answers = if at.path == absolute.as_str() {
                definition_or_refusal(client, &absolute, here, at.start_line, at.start_char)?
            } else {
                vec![at]
            };
            for at in answers {
                resolved = resolved
                    || !crate::lsp::ready::same_file(&at.path, &absolute)
                    || query
                        .document
                        .byte_offset(at.start_line, at.start_char)
                        .is_ok_and(|byte| {
                            plan.declared
                                .get(&query.path)
                                .is_some_and(|names| names.contains(&(byte as u64)))
                        });
                found.push(Definition {
                    from: query.from.clone(),
                    from_file: query.from_file.clone(),
                    path: at.path,
                    line: at.start_line,
                    character: at.start_char,
                });
            }
        }
        if !resolved {
            stayed.push(UnresolvedImport {
                path: query.path.clone(),
                line: query.line + 1,
                name: query.name.clone(),
                language: scope.language().to_owned(),
            });
        }
    }
    Ok((found, stayed))
}

/// The server's definitions at a position, with a ready server's refusal read
/// as none: its own word that it cannot follow the name out of the file (gopls
/// refuses a package it cannot find), so the use is reported unresolved
/// (DL-567). Silence, a closed connection and a server that never became ready
/// still fail the pass.
fn definition_or_refusal(
    client: &mut Client,
    absolute: &Utf8Path,
    text: &str,
    line: u32,
    character: u32,
) -> Result<Vec<bage::lsp::SymbolLocation>, PassFailure> {
    match client.definition(absolute.as_str(), text, line, character) {
        Ok(found) => Ok(found),
        Err(bage::lsp::LspError::Refused { message, .. }) => {
            tracing::debug!(
                path = %absolute,
                line,
                character,
                %message,
                "a ready server refused a definition query; the use is reported unresolved"
            );
            Ok(Vec::new())
        }
        Err(e) => Err(e.into()),
    }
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

fn imports_edge(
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
        relation_kind: Some("imports".into()),
        scope: scope.clone(),
        algo_provenance: LSP_IMPORTS_PROVENANCE.into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(version),
        axes,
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
