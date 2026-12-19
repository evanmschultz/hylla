//! `imports` edges from each language server's go-to-definition.
//!
//! The server decides the target of each imported name, module binding or
//! undecided use and Rust or TypeScript field type. Definite imports and field types need
//! a target to count as resolved.
//! A definition in the file holding the use (`use super::Foo;` in an inline
//! `mod tests`) gives a `references` edge from the using unit to the declared
//! unit or an exact TypeScript module binding without a summary, under
//! [`LSP_SAME_FILE_REFERENCES_PROVENANCE`]: the file holds both, so no
//! file-to-file edge is made. A definition outside
//! the ingested tree — the standard library, an uningested dependency — gets no
//! node and no edge: it is not in the graph, so nothing is fabricated to stand
//! in for it.
//!
//! A use the server cannot follow out of its own file at all — a package that
//! is not installed, a server without that resolution — is never a refusal:
//! it is reported per file as an [`UnresolvedImport`].
//!
//! The uses inside one macro call are one group: a server expands the call
//! before it answers any of them, so the first is asked in one chunk, beside
//! uses outside every call, and the rest of the call in a later chunk
//! (`symbols::ask_grouped`). Open all value documents before the first ask
//! (`symbols::open_first`): a document message makes rust-analyzer start a
//! call's expansion over. Only after all values finish may `definition_many`
//! open documents needed solely for field types.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use bage::facts::Resolution;
use bage::lsp::{Client, LspError, SymbolLocation};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, Scope, Snapshot, SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::{EmbeddingPlanError, EmbeddingUnits};
use crate::lsp::calls::ServerNotReady;
use crate::lsp::documents::{Document, Documents};
use crate::lsp::ready::{PassFailure, ReadyGates};
use crate::lsp::session::{SessionOutput, SessionScope};
use crate::lsp::symbols::{self, Ask, ContainmentDepth, OnRefusal, SymbolError};
use crate::parser::FileFacts;

/// Provenance of every `imports` edge this pass builds.
pub const LSP_IMPORTS_PROVENANCE: &str = "lsp.definition@0.1.0";

/// Provenance of the `references` edges this pass builds from a use to a
/// declaration of the file holding the use. Their own origin tells them from
/// the declared-bodies pass's `references` edges, which carry
/// [`LSP_IMPORTS_PROVENANCE`]'s string.
pub const LSP_SAME_FILE_REFERENCES_PROVENANCE: &str = "lsp.definition.same_file@0.1.0";

/// The verb of those edges: a dependency verb, so the using unit waits on the
/// declaration's summary.
pub const SAME_FILE_REFERENCES_VERB: &str = "references";

/// The pass's name in its progress lines and failures.
const PASS: &str = "imports";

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
    /// A server named a definition position on a line bage could not read as
    /// UTF-8 text.
    /// A position past the end of the file is no error: bage clamps it to the
    /// end.
    #[error(
        "`{language}` server named {path}:{line}:{character}, on a line that is not UTF-8 text: {cause}"
    )]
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
    /// One `imports` edge per distinct (from, to) pair across files, then one
    /// same-file `references` edge per distinct (from, to) pair of units.
    pub edges: Vec<Edge>,
    /// Root-relative paths of definitions the server placed outside the
    /// ingested tree, with how many uses reached each: an uningested
    /// dependency the graph deliberately holds no node for.
    pub external: BTreeMap<String, usize>,
    /// Unresolved uses and gaps in partial answers, in path and line order.
    pub unresolved: Vec<UnresolvedImport>,
    gap_sources: HashSet<NodeId>,
}

/// Only the enclosing scopes can change the binding of an unchanged use.
/// Piece numbers and offsets can move when an unrelated sibling grows.
pub(super) struct Enclosing<'a> {
    parents: HashMap<&'a NodeId, &'a NodeId>,
    text: HashMap<&'a NodeId, Option<String>>,
}

impl Enclosing<'_> {
    pub(super) fn agrees(&self, other: &Self, source: &NodeId) -> bool {
        let mut child = source;
        while let Some(&parent) = self.parents.get(child) {
            if other.parents.get(child) != Some(&parent)
                || !matches!(self.text.get(parent), Some(Some(_)))
                || self.text.get(parent) != other.text.get(parent)
            {
                return false;
            }
            child = parent;
        }
        child != source && !other.parents.contains_key(child)
    }
}

pub(super) fn enclosing_text<'a>(
    sources: &HashSet<NodeId>,
    edges: &'a [Edge],
    node: impl Fn(&NodeId) -> Option<&'a Node>,
) -> Enclosing<'a> {
    let parents: HashMap<_, _> = edges
        .iter()
        .filter(|e| e.edge_family == hylla_model::EdgeFamily::Contains && e.span.is_some())
        .map(|e| (&e.to, &e.from))
        .collect();
    let mut scopes: HashMap<_, Vec<_>> = HashMap::new();
    for source in sources {
        let mut child = source;
        while let Some(&parent) = parents.get(child) {
            if scopes.contains_key(parent) {
                break;
            }
            scopes.insert(parent, Vec::new());
            child = parent;
        }
    }
    for (&id, &parent) in &parents {
        let Some(pieces) = scopes.get_mut(parent) else {
            continue;
        };
        let Some(piece) = node(id) else { continue };
        if matches!(
            piece.core.kind.as_str().rsplit('.').next(),
            Some(
                "interstitial"
                    | "use_declaration"
                    | "extern_crate_declaration"
                    | "import_declaration"
                    | "namespace_import"
            )
        ) {
            pieces.push((
                piece.core.locator.as_ref().map(|l| l.start_byte),
                piece.core.content.as_deref(),
            ));
        }
    }
    let text = scopes
        .into_iter()
        .map(|(id, mut pieces)| {
            pieces.sort_unstable_by_key(|p| p.0);
            let text = pieces
                .into_iter()
                .try_fold(String::new(), |mut text, (offset, part)| {
                    offset?;
                    text.extend(part?.chars().filter(|c| !c.is_whitespace()));
                    Some(text)
                });
            (id, text)
        })
        .collect();
    Enclosing { parents, text }
}

impl ImportEdges {
    /// Keep known targets beside new answers when a lookup did not finish.
    pub(crate) fn retain_known(
        &mut self,
        prior: &HashMap<NodeId, Node>,
        prior_edges: &[Edge],
        nodes: &[Node],
        edges: &[Edge],
        version: Snapshot,
    ) {
        use crate::ask_again::{FilteredPass, prior_edges_of};

        if self.gap_sources.is_empty() || prior_edges.is_empty() {
            return;
        }
        let current: HashMap<_, _> = nodes.iter().map(|node| (&node.core.id, node)).collect();
        let base = enclosing_text(&self.gap_sources, prior_edges, |id| prior.get(id));
        let candidate = enclosing_text(&self.gap_sources, edges, |id| current.get(id).copied());
        // Both prior sets are visible at the request base. During replay the
        // candidate may already have closed those versions at its own snapshot.
        self.gap_sources.retain(|id| {
            prior
                .get(id)
                .zip(current.get(id))
                .is_some_and(|(old, now)| {
                    old.core.kind == now.core.kind
                        && old.core.content == now.core.content
                        && old
                            .core
                            .locator
                            .as_ref()
                            .zip(now.core.locator.as_ref())
                            .is_some_and(|(a, b)| {
                                a.file_path == b.file_path
                                    && a.region_hash == b.region_hash
                                    && (a.file_raw_hash == b.file_raw_hash
                                        || base.agrees(&candidate, id))
                            })
                })
        });
        if self.gap_sources.is_empty() {
            return;
        }
        // Edges name units, not uses. A sibling use can keep a stale target
        // until the next complete answer (card 6c7c5039-1167-4ec1-8a03-3dfcd9c24815).
        for pass in [FilteredPass::Imports, FilteredPass::SameFileReferences] {
            for edge in prior_edges_of(pass, prior_edges) {
                if !self.gap_sources.contains(&edge.from) {
                    continue;
                }
                let Some(target) = current.get(&edge.to) else {
                    continue;
                };
                let from = edge.from.clone();
                let to = edge.to.clone();
                let scope = &edge.scope;
                if pass == FilteredPass::SameFileReferences {
                    self.edges
                        .push(same_file_references_edge(from, to, scope, version));
                    continue;
                }
                let source = current[&from];
                self.edges.push(imports_edge(from, to, scope, version));
                if let (Scope::Artifact(artifact), Some(left), Some(right)) =
                    (scope, &source.core.locator, &target.core.locator)
                {
                    let file = |path: &Utf8Path| {
                        crate::builder::code::file_node_id(artifact, path.as_str())
                    };
                    let from = file(&left.file_path);
                    let to = file(&right.file_path);
                    if from != to && current.contains_key(&from) && current.contains_key(&to) {
                        self.edges.push(imports_edge(from, to, scope, version));
                    }
                }
            }
        }
        self.edges.sort_unstable_by(|a, b| {
            (&a.relation_kind, &a.from, &a.to).cmp(&(&b.relation_kind, &b.from, &b.to))
        });
        self.edges.dedup_by(|a, b| {
            a.relation_kind == b.relation_kind && a.from == b.from && a.to == b.to
        });
    }
}

/// A use with no known declaration, or one missing answer for a use that
/// may also have known targets. Each known target still contributes its edges.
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
    /// Why an answer is missing, distinct from a completed lookup with no target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone)]
struct Unit {
    id: NodeId,
    start: u64,
    end: u64,
    /// Where the name of its binding stands, before its own bytes
    /// (`const f = () => …`): what [`bound_or_innermost`] resolves by first.
    binding: Option<u64>,
    /// Containers above it: what [`innermost`] resolves by.
    depth: u32,
    /// Whether it carries a name: what tells a piece of a split unit from a
    /// real item spelled `x_1` ([`symbols::pieces_of`]).
    named: bool,
}

/// One file of the ingested tree: its bytes, its own node, and the declared
/// units tiling it.
#[derive(Debug, Clone)]
struct FileIndex {
    document: Arc<Document>,
    file_id: NodeId,
    units: Vec<Unit>,
    /// Only TS field lookups include class and interface containers. Empty
    /// where the ordinary unit index already covers every field owner.
    field_units: Vec<Unit>,
    /// Exact name positions only. These declarations are targets, never source units.
    module_values: HashMap<u64, (NodeId, std::ops::Range<u64>)>,
}

impl FileIndex {
    fn endpoints(&self, field: bool) -> &[Unit] {
        if field && !self.field_units.is_empty() {
            &self.field_units
        } else {
            &self.units
        }
    }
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
    /// Other uses sharing this lookup still own their edges and gaps.
    others: Vec<(NodeId, u32, u32)>,
    report_missing: bool,
    name: String,
    /// The macro call whose arguments hold the use, unique across the plan.
    group: Option<usize>,
}

impl Query {
    fn uses(&self) -> impl Iterator<Item = (&NodeId, u32, u32)> {
        std::iter::once((&self.from, self.line, self.character)).chain(
            self.others
                .iter()
                .map(|(id, line, column)| (id, *line, *column)),
        )
    }

    fn misses<'a>(
        &'a self,
        language: &'a str,
        reason: Option<&'a str>,
    ) -> impl Iterator<Item = (NodeId, UnresolvedImport)> + 'a {
        self.uses().map(move |(from, line, _)| {
            (
                from.clone(),
                UnresolvedImport {
                    path: self.path.clone(),
                    line: line + 1,
                    name: self.name.clone(),
                    language: language.to_owned(),
                    reason: reason.map(str::to_owned),
                },
            )
        })
    }

    /// Start of the final identifier in a qualified Rust path. A bare name
    /// cannot borrow the resolution of a neighbouring call.
    fn path_end(&self, line: u32, column: u32) -> Option<u64> {
        let text = self.document.text();
        let start = self.document.byte_offset(line, column).ok()?;
        let mut rest = text.get(start..)?.strip_prefix(&self.name)?.trim_start();
        let mut last = None;
        while let Some(next) = rest.strip_prefix("::") {
            let segment = next.trim_start();
            let ident = segment.strip_prefix("r#").unwrap_or(segment);
            rest = ident.trim_start_matches(|c: char| c == '_' || c.is_alphanumeric());
            if rest.len() == ident.len() {
                break;
            }
            last = Some((text.len() - segment.len()) as u64);
            rest = rest.trim_start();
        }
        last
    }
}

/// One language's work: every query, in file order, and where each of its
/// files declares a name.
#[derive(Debug, Default)]
struct Plan {
    queries: Vec<Query>,
    /// Kept out of value batches, including their chunk-size calculation.
    field_types: Vec<Query>,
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
        let served = |queries: &[Query]| {
            queries
                .iter()
                .filter(|q| scope.serves(&q.path))
                .cloned()
                .collect()
        };
        Self {
            queries: served(&self.queries),
            field_types: served(&self.field_types),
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
pub(crate) struct Definition {
    from: NodeId,
    from_file: NodeId,
    path: String,
    line: u32,
    character: u32,
    file_only: bool,
    field: bool,
    /// A module prefix and a resolved call must agree at this exact use.
    path_end: Option<(Utf8PathBuf, u64)>,
}

/// What the pass asks each served language, and the files its answers
/// resolve onto. Built without a server.
#[cfg_attr(test, derive(Default))]
pub(crate) struct ImportsPlan {
    plans: BTreeMap<String, Plan>,
    index: BTreeMap<Utf8PathBuf, FileIndex>,
}

/// Plans definition lookups in `served` languages. Each use belongs to its
/// innermost unit even when several units share the same binding.
///
/// # Errors
/// [`ImportEdgeError`] when a file cannot be read or a node classified.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    served: &HashSet<String>,
    units: &EmbeddingUnits,
    documents: &Documents,
    names: &HashMap<NodeId, u64>,
    facts: &[FileFacts],
    artifact: &ArtifactRef,
    nodes: &[Node],
    depth: &ContainmentDepth,
) -> Result<ImportsPlan, ImportEdgeError> {
    let mut declared: HashMap<Utf8PathBuf, HashSet<u64>> = HashMap::new();
    for named in symbols::named_inside(nodes, names) {
        declared
            .entry(named.path.to_owned())
            .or_default()
            .insert(named.at);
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
                    field_units: Vec::new(),
                    module_values: HashMap::new(),
                },
            );
        }
        language_files
            .entry(language.to_owned())
            .or_default()
            .insert(path.clone());
        let is_unit = units
            .is_unit(&node.core)
            .map_err(|e| ImportEdgeError::Units(Box::new(e)))?;
        let field_container = matches!(language, "typescript" | "tsx")
            && matches!(
                node.core.kind.as_str(),
                "code.class_declaration"
                    | "code.abstract_class_declaration"
                    | "code.class"
                    | "code.interface_declaration"
            );
        if is_unit || field_container {
            let file = index.get_mut(path).expect("the file was just indexed");
            let entries = if is_unit {
                &mut file.units
            } else {
                &mut file.field_units
            };
            entries.push(Unit {
                id: node.core.id.clone(),
                start: locator.start_byte,
                end: locator.end_byte,
                binding: symbols::binding_of(names, &node.core.id, locator.start_byte),
                depth: depth.of_node(&node.core.id),
                named: names.contains_key(&node.core.id),
            });
        }
    }
    for file in index.values_mut() {
        let order = |u: &Unit| (u.start, std::cmp::Reverse(u.end));
        file.units.sort_by_key(order);
        if !file.field_units.is_empty() {
            file.field_units.extend_from_slice(&file.units);
            file.field_units.sort_by_key(order);
        }
    }

    // Only a file served by this session can supply a lookup position.
    let owner: BTreeMap<&Utf8Path, &str> = language_files
        .iter()
        .flat_map(|(language, files)| {
            files
                .iter()
                .map(move |path| (path.as_path(), language.as_str()))
        })
        .collect();
    let mut plans: BTreeMap<String, Plan> = BTreeMap::new();
    let mut lexical = HashMap::new();
    for node in nodes {
        if node.core.kind.as_str() == "code.lexical_declaration"
            && let Some(span) = &node.core.locator
            && let Some(&at) = names.get(&node.core.id)
        {
            lexical.insert(
                (span.file_path.as_path(), at),
                (&node.core.id, span.start_byte..span.end_byte),
            );
        }
    }
    let mut groups = 0;
    for file in facts {
        let path = &file.linkage.file_path;
        let (Some(language), Some(entry), Some(scopes)) = (
            owner.get(path.as_path()).copied(),
            index.get_mut(path),
            file.scopes.as_ref(),
        ) else {
            continue;
        };
        let plan = plans.entry(language.to_owned()).or_default();
        if let Some(at) = declared.remove(path) {
            plan.declared.insert(path.clone(), at);
        }
        // Each macro call of the file, by its index, as the group of its uses.
        let mut calls: HashMap<usize, usize> = HashMap::new();
        let declared = plan.declared.get(path);
        // A named node can itself be a use, e.g. `Room` in a match arm.
        // Only the binding's own position is a declaration to skip.
        let items: HashMap<_, _> = scopes
            .scopes
            .iter()
            .enumerate()
            .filter(|(_, scope)| scope.kind == bage::facts::ScopeKind::Module)
            .flat_map(|(index, scope)| scope.bindings.iter().map(move |b| (index, b)))
            .filter(|(_, binding)| {
                declared.is_some_and(|set| set.contains(&(binding.start_byte as u64)))
            })
            .map(|(index, binding)| ((index, binding.name.as_str()), binding.start_byte))
            .collect();
        if matches!(language, "typescript" | "tsx") {
            for &start in items.values() {
                let byte = start as u64;
                if let Some((id, span)) = lexical.remove(&(path.as_path(), byte)) {
                    entry.module_values.insert(byte, (id.clone(), span));
                }
            }
        }
        let mut add = |queries: &mut Vec<Query>,
                       index: &mut Option<usize>,
                       endpoints: &[Unit],
                       start: usize,
                       name: &str,
                       report_missing,
                       call: Option<usize>| {
            let Ok((line, character)) = entry.document.position_at(start) else {
                return;
            };
            let from = innermost(endpoints, start as u64)
                .map_or_else(|| entry.file_id.clone(), |u| u.id.clone());
            if let Some(i) = *index {
                queries[i].others.push((from, line, character));
                return;
            }
            *index = Some(queries.len());
            queries.push(Query {
                from,
                others: Vec::new(),
                report_missing,
                from_file: entry.file_id.clone(),
                path: path.clone(),
                document: Arc::clone(&entry.document),
                line,
                character,
                name: name.to_owned(),
                group: call.map(|call| {
                    *calls.entry(call).or_insert_with(|| {
                        groups += 1;
                        groups
                    })
                }),
            });
        };
        let mut seen = HashMap::new();
        for occurrence in &scopes.occurrences {
            let byte = occurrence.start_byte as u64;
            let call = in_macro_call(&file.macro_calls, occurrence.start_byte);
            let imported = occurrence.resolution == Resolution::ImportedName;
            let binding = match occurrence.resolution {
                Resolution::ImportedName => None,
                _ if call.is_some() => continue,
                // A macro invocation names a macro, not a value. `!=` is not an invocation.
                _ if !file.macro_calls.is_empty()
                    && entry.document.text()[occurrence.end_byte..]
                        .trim_start()
                        .strip_prefix('!')
                        .is_some_and(|rest| rest.trim_start().starts_with(['(', '[', '{'])) =>
                {
                    continue;
                }
                Resolution::LocalBinding { scope } => {
                    if items
                        .get(&(scope, occurrence.name.as_str()))
                        .is_none_or(|&at| at == occurrence.start_byte)
                    {
                        continue;
                    }
                    Some(scope)
                }
                Resolution::Undecidable if declared.is_some_and(|set| set.contains(&byte)) => {
                    continue;
                }
                Resolution::Undecidable => None,
            };
            // Only a resolved binding can share its answer across use scopes.
            let key = (
                binding,
                binding.unwrap_or(occurrence.scope),
                imported,
                &occurrence.name,
                call,
            );
            add(
                &mut plan.queries,
                seen.entry(key).or_default(),
                &entry.units,
                occurrence.start_byte,
                &occurrence.name,
                imported,
                call,
            );
        }
        // A type cannot borrow a value's answer or a differently qualified
        // type's answer. Keep existing path-head lookups and ask at the tail.
        let mut types = HashMap::new();
        for site in &file.field_types {
            let key = (site.scope, &site.qualifier, &site.name);
            add(
                &mut plan.field_types,
                types.entry(key).or_default(),
                entry.endpoints(true),
                site.start_byte,
                &site.name,
                true,
                None,
            );
        }
    }

    Ok(ImportsPlan { plans, index })
}

/// The index of the call in `calls`, argument spans in source order, whose
/// arguments hold `byte`.
fn in_macro_call(calls: &[std::ops::Range<usize>], byte: usize) -> Option<usize> {
    let at = calls.partition_point(|call| call.end <= byte);
    calls.get(at).filter(|call| call.start <= byte).map(|_| at)
}

impl ImportsPlan {
    /// One session's share of the pass, on the blocking pool: its gate, then
    /// every planned use in the files it answers for.
    pub(crate) fn ask_session(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        root: &Utf8Path,
        ready: &ReadyGates,
        in_flight: NonZeroUsize,
        deadlines: &mut Deadlines,
    ) -> Result<Asked, PassFailure> {
        let Some(plan) = self.plans.get(scope.language()) else {
            return Ok((Vec::new(), Vec::new()));
        };
        definitions(
            client,
            Targets {
                root,
                index: &self.index,
            },
            scope,
            &plan.within(scope),
            ready,
            in_flight,
            deadlines,
        )
    }
}

/// One session's definitions and unresolved imports, including partial gaps.
pub(crate) type Asked = (Vec<Definition>, Vec<(NodeId, UnresolvedImport)>);

/// Turns the sessions' answers into the pass's edges. Asks nothing: the first
/// failed session, in the order given, fails the pass.
///
/// # Errors
/// [`ImportEdgeError`] naming the server that failed, or a position on a line
/// that is not UTF-8 text.
pub(crate) fn fold(
    plan: &ImportsPlan,
    resolved: &HashMap<Utf8PathBuf, HashSet<u64>>,
    answers: Vec<SessionOutput<Result<Asked, PassFailure>>>,
    root: &Utf8Path,
    artifact: &ArtifactRef,
    version: Snapshot,
) -> Result<ImportEdges, ImportEdgeError> {
    let index = &plan.index;
    let mut pairs: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut same_file: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut external: BTreeMap<String, usize> = BTreeMap::new();
    let mut unresolved = Vec::new();
    let mut gap_sources = HashSet::new();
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
        for (from, missing) in stayed {
            if missing.reason.is_some() {
                gap_sources.insert(from);
            }
            unresolved.push(missing);
        }
        for definition in found {
            let Some((path, target)) = Utf8Path::new(&definition.path)
                .strip_prefix(root)
                .ok()
                .and_then(|rel| index.get_key_value(rel))
            else {
                *external.entry(definition.path.clone()).or_default() += 1;
                continue;
            };
            // An empty range at the file origin names the file, not an item
            // that happens to start at byte zero.
            if definition.file_only {
                // A resolved call already carries the precise dependency. Its
                // prefix must not make edits anywhere in the module reach it.
                if definition.path_end.is_some_and(|(source, site)| {
                    resolved
                        .get(&source)
                        .is_some_and(|sites| sites.contains(&site))
                }) {
                    continue;
                }
                if target.file_id != definition.from_file {
                    pairs.insert((definition.from_file, target.file_id.clone()));
                    pairs.insert((definition.from, target.file_id.clone()));
                }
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
            // A definition in the file that asked is no `imports` edge: the
            // file holds what it names. A unit it names is a `references` edge.
            let endpoints = target.endpoints(definition.field);
            if target.file_id == definition.from_file {
                let declared = plan
                    .plans
                    .get(&answer.language)
                    .and_then(|language| language.declared.get(path));
                for to in same_file_target(target, endpoints, declared, &definition.from, byte) {
                    same_file.insert((definition.from.clone(), to));
                }
                continue;
            }
            pairs.insert((definition.from_file.clone(), target.file_id.clone()));
            match bound_or_innermost(endpoints, byte) {
                Some(to) => pairs.extend(
                    pieces(endpoints, &to.id)
                        .into_iter()
                        .map(|to| (definition.from.clone(), to)),
                ),
                None if definition.from != definition.from_file => {
                    pairs.insert((definition.from, target.file_id.clone()));
                }
                None => {}
            }
        }
    }

    unresolved.sort();
    let scope = Scope::Artifact(artifact.clone());
    Ok(ImportEdges {
        edges: pairs
            .into_iter()
            .map(|(from, to)| imports_edge(from, to, &scope, version))
            .chain(
                same_file
                    .into_iter()
                    .map(|(from, to)| same_file_references_edge(from, to, &scope, version)),
            )
            .collect(),
        external,
        unresolved,
        gap_sources,
    })
}

/// The module value or unit pieces named at `byte` in the file of `from`.
/// The answer must stand on a declared name, the use must sit in a unit,
/// and the target cannot be that unit or one holding it. A
/// later piece of the named unit reaches the named piece only.
///
/// A unit holding the use already holds it by containment, and a dependency on
/// it would make the container wait on its own member's summary. An answer on
/// no declaration's name is the import itself: no edge.
fn same_file_target(
    file: &FileIndex,
    units: &[Unit],
    declared: Option<&HashSet<u64>>,
    from: &NodeId,
    byte: u64,
) -> Vec<NodeId> {
    if !declared.is_some_and(|names| names.contains(&byte)) {
        return Vec::new();
    }
    let Some(from) = units.iter().find(|u| &u.id == from) else {
        return Vec::new();
    };
    // A bound function owns its binding before the surrounding declaration does.
    let Some(to) = bound_or_innermost(units, byte) else {
        return file
            .module_values
            .get(&byte)
            .filter(|(id, span)| id != &from.id && !span.contains(&from.start))
            .map(|(id, _)| id.clone())
            .into_iter()
            .collect();
    };
    if to.id == from.id {
        return Vec::new();
    }
    let pieces = pieces(units, &to.id);
    // A later piece naming its own unit depends on the piece the name stands
    // on, so that piece is re-summarised when the named one changes.
    if pieces.contains(&from.id) {
        return vec![to.id.clone()];
    }
    // A split keeps each child inside the piece that holds its first byte, so
    // a shallower unit holding that byte is one of its containers.
    let holds_from = |u: &Unit| u.depth < from.depth && u.start <= from.start && from.start < u.end;
    pieces
        .into_iter()
        .filter(|piece| !units.iter().any(|u| &u.id == piece && holds_from(u)))
        .collect()
}

/// Runs on the blocking pool: gate, then every definition query of one
/// language, up to `in_flight` at once. A gap never erases a known definition.
fn definitions(
    client: &mut Client,
    targets: Targets<'_>,
    scope: &SessionScope,
    plan: &Plan,
    ready: &ReadyGates,
    in_flight: NonZeroUsize,
    deadlines: &mut Deadlines,
) -> Result<Asked, PassFailure> {
    let root = targets.root;
    if plan.queries.is_empty() && plan.field_types.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    // Never an import position as the fallback: a server answers nothing
    // outside the file at the use of a package it cannot find, however loaded
    // it is. A scope declaring anything has a planned gate; one
    // declaring nothing has no declaration to judge readiness at, and each
    // use its server leaves in the file is reported unresolved below.
    match ready.wait(scope, client, root, None) {
        Ok(()) => deadlines.begin_imports(),
        // Without values this gate exists only for fields. A failed probe
        // must not prevent the session from attempting its remaining passes.
        Err(failure) if plan.queries.is_empty() => {
            let kind = field_error_kind(&failure.source);
            let reason = format!("Field lookup not sent: readiness failed ({kind}).");
            let gaps = plan
                .field_types
                .iter()
                .flat_map(|query| query.misses(scope.language(), Some(&reason)))
                .collect();
            return Ok((Vec::new(), gaps));
        }
        // After calls went silent, a silent repeat probe leaves imports unsent. A withdrawn ready signal
        // or a broken connection still stops publication.
        Err(failure)
            if deadlines.exhausted()
                && matches!(
                    failure.source.as_ref(),
                    LspError::ReadyProbeDeadline { .. } | LspError::ReadyProbesDeadline { .. }
                ) => {}
        Err(failure) => return Err(failure.into()),
    }
    if !deadlines.exhausted() {
        symbols::open_first(
            client,
            root,
            plan.queries
                .iter()
                .map(|query| (query.path.as_path(), query.document.text())),
        )?;
    }
    let mut progress = symbols::QueryProgress::new(PASS, scope.label(), plan.queries.len());
    plan.lookup(
        targets,
        scope.language(),
        in_flight,
        &mut progress,
        deadlines,
        |asked| {
            #[cfg(test)]
            if let Some(answer) = scope.import_answer {
                return asked
                    .iter()
                    .map(|ask| answer.definition(root, ask))
                    .collect();
            }
            symbols::definition_many(client, root, asked, in_flight)
        },
    )
}

/// The same indexed documents that fold will use. External targets have no
/// local coordinates to check. Never follow or store a clamped field answer.
#[derive(Clone, Copy)]
struct Targets<'a> {
    root: &'a Utf8Path,
    index: &'a BTreeMap<Utf8PathBuf, FileIndex>,
}

impl Targets<'_> {
    fn valid(self, at: &SymbolLocation) -> bool {
        let Some(file) = Utf8Path::new(&at.path)
            .strip_prefix(self.root)
            .ok()
            .and_then(|path| self.index.get(path))
        else {
            return true;
        };
        file.document
            .byte_offset(at.start_line, at.start_char)
            .and_then(|byte| file.document.position_at(byte))
            .is_ok_and(|pos| pos == (at.start_line, at.start_char))
    }
}

impl Plan {
    fn lookup(
        &self,
        targets: Targets<'_>,
        language: &str,
        in_flight: NonZeroUsize,
        progress: &mut symbols::QueryProgress<'_>,
        deadlines: &mut Deadlines,
        mut send: impl FnMut(&[Ask<'_>]) -> Vec<Reply<SymbolLocation>>,
    ) -> Result<Asked, PassFailure> {
        let root = targets.root;
        let values = reached(
            targets,
            &self.queries,
            in_flight,
            progress,
            deadlines,
            FailurePolicy::Stop,
            &mut send,
        )?;
        // Finish every value batch and follow-up first. An exhausted server
        // gets no more asks: reached names each field UNSENT. Otherwise even
        // a single value deadline must not shorten the field pass's budget.
        let fields = if self.field_types.is_empty() {
            Vec::new()
        } else {
            let mut field_budget = Deadlines::default();
            let budget = if deadlines.exhausted() {
                deadlines
            } else {
                &mut field_budget
            };
            let mut progress =
                symbols::QueryProgress::new("field types", language, self.field_types.len());
            reached(
                targets,
                &self.field_types,
                in_flight,
                &mut progress,
                budget,
                FailurePolicy::FieldGaps,
                send,
            )
            .unwrap_or_else(|failure| {
                // A malformed batch cannot be paired with its sites.
                let kind = match failure {
                    PassFailure::Server(error) => field_error_kind(&error),
                    PassFailure::Refused { .. } => "refused request",
                };
                self.field_types
                    .iter()
                    .map(|_| vec![Reached::FieldFailure(kind)])
                    .collect()
            })
        };
        let mut found = Vec::new();
        let mut stayed = Vec::new();
        for (field, (query, answers)) in self
            .queries
            .iter()
            .zip(values)
            .map(|answer| (false, answer))
            .chain(
                self.field_types
                    .iter()
                    .zip(fields)
                    .map(|answer| (true, answer)),
            )
        {
            let absolute = root.join(&query.path);
            let mut reason = None;
            let mut resolved = !query.report_missing;
            for answer in answers {
                let at = match answer {
                    Reached::Location(at) => at,
                    Reached::Gap(why) => {
                        reason.get_or_insert_with(|| why.to_owned());
                        continue;
                    }
                    Reached::FieldFailure(kind) => {
                        reason.get_or_insert_with(|| format!("Field lookup failed: {kind}."));
                        continue;
                    }
                };
                resolved = resolved
                    || !crate::lsp::ready::same_file(&at.path, &absolute)
                    || query
                        .document
                        .byte_offset(at.start_line, at.start_char)
                        .is_ok_and(|byte| {
                            self.declared
                                .get(&query.path)
                                .is_some_and(|names| names.contains(&(byte as u64)))
                        });
                let file_only =
                    (at.start_line, at.start_char, at.end_line, at.end_char) == (0, 0, 0, 0);
                found.extend(query.uses().map(|(from, line, column)| Definition {
                    from: from.clone(),
                    from_file: query.from_file.clone(),
                    path: at.path.clone(),
                    line: at.start_line,
                    character: at.start_char,
                    file_only,
                    field,
                    path_end: if file_only && language == "rust" {
                        query
                            .path_end(line, column)
                            .map(|site| (query.path.clone(), site))
                    } else {
                        None
                    },
                }));
            }
            if reason.is_some() || !resolved {
                stayed.extend(query.misses(language, reason.as_deref()));
            }
        }
        Ok((found, stayed))
    }
}

/// Only a category belongs in a stored gap, not the server's stderr or paths.
fn field_error_kind(error: &LspError) -> &'static str {
    match error {
        LspError::MissingExecutable { .. } => "missing executable",
        LspError::Closed { .. } => "closed connection",
        LspError::Io(_) => "I/O error",
        LspError::Rpc { .. } => "RPC error",
        LspError::Unsupported { .. } => "unsupported request",
        LspError::BatchStopped { cause, .. } => field_error_kind(cause),
        LspError::NotReadyDeadline { .. }
        | LspError::ReadySignalDeadline { .. }
        | LspError::ReadyProbeDeadline { .. }
        | LspError::ReadyProbesDeadline { .. }
        | LspError::Timeout { .. }
        | LspError::QueryDeadline { .. } => "deadline",
        LspError::ServerReported { .. } => "server diagnostic",
        LspError::MalformedUtf8(_) => "invalid text",
        _ => "language server error",
    }
}

const SILENT: &str = "The language server did not answer before the deadline.";
const STOPPED: &str = "This lookup stopped because another lookup reached its deadline.";

#[derive(Debug, PartialEq)]
enum Reached {
    Location(SymbolLocation),
    Gap(&'static str),
    FieldFailure(&'static str),
}

fn gap(error: &LspError) -> Option<&'static str> {
    let (cause, reason) = match error {
        LspError::BatchStopped { cause, .. } => (cause.as_ref(), STOPPED),
        other => (other, SILENT),
    };
    matches!(
        cause,
        LspError::QueryDeadline { .. } | LspError::Timeout { .. }
    )
    .then_some(reason)
}

const UNSENT: &str = "This lookup was not sent after two deadlines.";

type Reply<T> = Result<Vec<T>, LspError>;
type CallReplies<T> = Result<Vec<Result<Vec<T>, &'static str>>, crate::lsp::calls::Failed>;

/// Calls stop after two consecutive silent batches. Passing the import
/// readiness gate starts a separate budget of two total import expiries.
#[derive(Default)]
pub(crate) struct Deadlines(u8);

impl Deadlines {
    pub(super) fn begin_imports(&mut self) {
        self.0 = 0;
    }

    fn exhausted(&self) -> bool {
        self.0 >= 2
    }

    /// Keep the original indices on retry so each answer names its own caller.
    pub(crate) fn batch<T>(
        &mut self,
        queries: &[&symbols::Query],
        mut send: impl FnMut(&[usize]) -> Vec<Reply<T>>,
    ) -> CallReplies<T> {
        use crate::lsp::ready::{GateAsked, NotReady};

        if self.exhausted() {
            return Ok(queries.iter().map(|_| Err(UNSENT)).collect());
        }
        let indices: Vec<_> = (0..queries.len()).collect();
        let replies = self.ask(
            &indices,
            FailurePolicy::Calls,
            |i| &queries[i].path,
            &mut send,
        );
        replies
            .into_iter()
            .zip(queries)
            .map(|(reply, query)| match reply {
                Ok(answer) => Ok(Ok(answer)),
                Err(error) => match gap(&error) {
                    Some(reason) => Ok(Err(reason)),
                    None => Err(NotReady {
                        path: query.path.clone(),
                        source: Box::new(error),
                        asked: GateAsked::Nowhere,
                    }),
                },
            })
            .collect()
    }

    fn ask<'a, A: Copy, T>(
        &mut self,
        asks: &[A],
        policy: FailurePolicy,
        path: impl Fn(A) -> &'a Utf8Path,
        send: &mut impl FnMut(&[A]) -> Vec<Reply<T>>,
    ) -> Vec<Reply<T>> {
        if asks.is_empty() || self.exhausted() {
            return Vec::new();
        }
        let mut replies = send(asks);
        if replies.len() != asks.len() {
            let pass = match policy {
                FailurePolicy::Calls => "calls",
                FailurePolicy::Stop | FailurePolicy::FieldGaps => PASS,
            };
            // No reply in a short batch can be paired with a site. In a
            // partial pass, padding with empty answers would hide the error.
            return asks
                .iter()
                .map(|_| {
                    Err(symbols::short_batch(
                        pass,
                        path(asks[0]),
                        asks.len(),
                        replies.len(),
                    ))
                })
                .collect();
        }
        let mut stopped = Vec::new();
        let mut expired = false;
        for (i, reply) in replies.iter().enumerate() {
            if let Err(error) = reply {
                match gap(error) {
                    Some(STOPPED) => stopped.push(i),
                    Some(_) => expired = true,
                    None if policy != FailurePolicy::Calls
                        && matches!(error, LspError::Refused { .. }) => {}
                    None if policy.isolated(error) => {}
                    None => return replies,
                }
            }
        }
        // Count actual sends, including retries. A successful empty answer
        // is progress; the empty ask above never reached the server.
        if policy == FailurePolicy::Calls && replies.iter().any(Result::is_ok) {
            self.0 = 0;
        } else if expired || !stopped.is_empty() {
            self.0 += 1;
        }
        if !self.exhausted() && !stopped.is_empty() {
            let retry: Vec<_> = stopped.iter().map(|&i| asks[i]).collect();
            let answers = self.ask(&retry, policy, path, send);
            for (i, answer) in stopped.into_iter().zip(answers) {
                replies[i] = answer;
            }
        }
        replies
    }
}

/// Where one first answer leads.
enum Hop {
    Final(Reached),
    /// The asking file: the answer at this index of the chunk's second asks
    /// takes its place.
    Again(usize, SymbolLocation),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FailurePolicy {
    Calls,
    Stop,
    FieldGaps,
}

impl FailurePolicy {
    // A direct RPC error belongs to one position, not the transport.
    fn isolated(self, error: &LspError) -> bool {
        self == Self::FieldGaps && matches!(error, LspError::Rpc { .. })
    }
}

/// Every query's definitions, a chunk at a time through `send`: first at each
/// use, then once more for answers that stayed inside the asking file. The
/// uses inside one macro call go out as [`symbols::ask_grouped`] says.
///
/// An answer inside the asking file says nothing about another file: a package
/// qualifier resolves to its own import declaration (gopls does exactly this).
/// The server is asked again where IT pointed, one bounded hop, so the target
/// is still the server's answer and never an inference of ours.
///
/// A refusal supplies no new target. Only stopped neighbours may be retried.
/// A silent macro lead leaves its siblings unasked. A fatal reply stops
/// further sends. For fields, retain the other replies and name every gap.
fn reached(
    targets: Targets<'_>,
    queries: &[Query],
    in_flight: NonZeroUsize,
    progress: &mut symbols::QueryProgress<'_>,
    deadlines: &mut Deadlines,
    policy: FailurePolicy,
    mut send: impl FnMut(&[Ask<'_>]) -> Vec<Result<Vec<SymbolLocation>, LspError>>,
) -> symbols::Answers<Reached> {
    let asks: Vec<Ask<'_>> = queries
        .iter()
        .map(|query| Ask {
            path: &query.path,
            text: query.document.text(),
            line: query.line,
            character: query.character,
        })
        .collect();
    let groups: Vec<Option<usize>> = queries.iter().map(|query| query.group).collect();
    let mut silent_groups = HashSet::new();
    let mut failed = None;
    symbols::ask_grouped(
        PASS,
        &asks,
        &groups,
        in_flight,
        OnRefusal::Empty,
        progress,
        |chunk, indices| {
            if let Some(kind) = failed {
                return chunk
                    .iter()
                    .map(|_| Ok(vec![Reached::FieldFailure(kind)]))
                    .collect();
            }
            if deadlines.exhausted() {
                return chunk
                    .iter()
                    .map(|_| Ok(vec![Reached::Gap(UNSENT)]))
                    .collect();
            }
            let group = |i: usize| indices.get(i).and_then(|&at| groups[at]);
            let skipped = |i| group(i).is_some_and(|id| silent_groups.contains(&id));
            let filtered: Vec<_> = if silent_groups.is_empty() {
                Vec::new()
            } else {
                chunk
                    .iter()
                    .enumerate()
                    .filter_map(|(i, ask)| (!skipped(i)).then_some(*ask))
                    .collect()
            };
            let active = if silent_groups.is_empty() {
                chunk
            } else {
                &filtered
            };
            let first = deadlines.ask(active, policy, |ask| ask.path, &mut send);
            let mut first = first.into_iter();
            let mut again: Vec<Ask<'_>> = Vec::new();
            let mut hops = Vec::with_capacity(chunk.len());
            let mut fatal = false;
            let mut silent = Vec::new();
            for (i, ask) in chunk.iter().enumerate() {
                if skipped(i) {
                    hops.push(Ok(vec![Hop::Final(Reached::Gap(
                        "This macro's first lookup reached its deadline.",
                    ))]));
                    continue;
                }
                let answer = first.next().expect("one reply per active use");
                if answer.as_ref().is_err_and(|e| gap(e) == Some(SILENT))
                    && let Some(id) = group(i)
                    && !groups[..indices[i]].contains(&Some(id))
                {
                    silent.push(id);
                }
                let answer = match answer {
                    Ok(answer) => answer,
                    Err(e) => {
                        if let Some(reason) = gap(&e) {
                            hops.push(Ok(vec![Hop::Final(Reached::Gap(reason))]));
                        } else if policy == FailurePolicy::FieldGaps
                            && !matches!(e, LspError::Refused { .. })
                        {
                            let kind = field_error_kind(&e);
                            if !policy.isolated(&e) {
                                failed.get_or_insert(kind);
                            }
                            hops.push(Ok(vec![Hop::Final(Reached::FieldFailure(kind))]));
                        } else {
                            fatal |= !matches!(e, LspError::Refused { .. });
                            hops.push(Err(e));
                        }
                        continue;
                    }
                };
                let absolute = targets.root.join(ask.path);
                hops.push(Ok(answer
                    .into_iter()
                    .map(|at| {
                        if policy == FailurePolicy::FieldGaps && !targets.valid(&at) {
                            Hop::Final(Reached::FieldFailure("invalid definition position"))
                        } else if at.path == absolute.as_str() {
                            again.push(Ask {
                                line: at.start_line,
                                character: at.start_char,
                                ..*ask
                            });
                            Hop::Again(again.len() - 1, at)
                        } else {
                            Hop::Final(Reached::Location(at))
                        }
                    })
                    .collect()));
            }
            silent_groups.extend(silent);
            if fatal {
                return hops
                    .into_iter()
                    .map(|hops| hops.map(|_| Vec::new()))
                    .collect();
            }
            let exhausted = deadlines.exhausted();
            let blocked = failed;
            let mut second = if blocked.is_some() {
                Vec::new()
            } else {
                deadlines.ask(&again, policy, |ask| ask.path, &mut send)
            };
            hops.into_iter()
                .map(|hops| {
                    let mut found = Vec::new();
                    for hop in hops? {
                        let (index, first) = match hop {
                            Hop::Final(answer) => {
                                found.push(answer);
                                continue;
                            }
                            Hop::Again(_, first) if exhausted => {
                                found.push(Reached::Location(first));
                                found.push(Reached::Gap(UNSENT));
                                continue;
                            }
                            Hop::Again(index, first) => {
                                if let Some(kind) = blocked {
                                    found.push(Reached::Location(first));
                                    found.push(Reached::FieldFailure(kind));
                                    continue;
                                }
                                (index, first)
                            }
                        };
                        match std::mem::replace(&mut second[index], Ok(Vec::new())) {
                            // An empty follow-up does not retract a confirmed declaration.
                            Ok(answers) if answers.is_empty() => {
                                found.push(Reached::Location(first))
                            }
                            Ok(answers) => found.extend(answers.into_iter().map(|at| {
                                if policy == FailurePolicy::FieldGaps && !targets.valid(&at) {
                                    Reached::FieldFailure("invalid definition position")
                                } else {
                                    Reached::Location(at)
                                }
                            })),
                            Err(LspError::Refused { message, .. }) => {
                                let ask = &again[index];
                                tracing::debug!(
                                    pass = PASS,
                                    path = %ask.path,
                                    line = ask.line,
                                    character = ask.character,
                                    %message,
                                    "the server refused a follow-up; keep its first answer"
                                );
                                found.push(Reached::Location(first));
                            }
                            Err(e) => match gap(&e) {
                                Some(reason) => {
                                    // The first answer may already name a declaration.
                                    // same_file_target rejects import statements.
                                    found.push(Reached::Location(first));
                                    found.push(Reached::Gap(reason));
                                }
                                None if policy == FailurePolicy::FieldGaps => {
                                    let kind = field_error_kind(&e);
                                    if !policy.isolated(&e) {
                                        failed.get_or_insert(kind);
                                    }
                                    found.push(Reached::Location(first));
                                    found.push(Reached::FieldFailure(kind));
                                }
                                None => return Err(e),
                            },
                        }
                    }
                    Ok(found)
                })
                .collect()
        },
    )
}

/// The unit a definition at `byte` names: a function expression whose binding
/// stands there (`export const f = () => …`), else the [`innermost`] unit
/// holding it.
fn bound_or_innermost(units: &[Unit], byte: u64) -> Option<&Unit> {
    units
        .iter()
        .find(|u| u.binding == Some(byte))
        .or_else(|| innermost(units, byte))
}

/// Every piece of the unit `bound` names ([`symbols::pieces_of`]).
fn pieces(units: &[Unit], bound: &NodeId) -> Vec<NodeId> {
    symbols::pieces_of(units, bound, |u| (&u.id, u.start, u.end, u.named))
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

pub(crate) fn imports_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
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

fn same_file_references_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        relation_kind: Some(SAME_FILE_REFERENCES_VERB.into()),
        algo_provenance: LSP_SAME_FILE_REFERENCES_PROVENANCE.into(),
        ..imports_edge(from, to, scope, version)
    }
}

#[cfg(test)]
mod tests {
    use super::Reached::{Gap, Location};
    use super::*;

    fn unit(segment: &str, start: u64, end: u64, depth: u32) -> Unit {
        let artifact = ArtifactRef::new("example/imports", "main").expect("artifact");
        Unit {
            id: hylla_model::NodeIdBuilder::new(&artifact)
                .segment(segment)
                .build(),
            start,
            end,
            binding: None,
            depth,
            named: false,
        }
    }

    const FOUR: NonZeroUsize = NonZeroUsize::new(4).unwrap();

    /// Ten uses on lines 0 to 9 of `src/lib.rs`.
    fn queries() -> Vec<Query> {
        let document = Arc::new(Document::new("x\n".repeat(50)));
        let file = unit("src/lib.rs", 0, 100, 0).id;
        (0..10u32)
            .map(|n| Query {
                from: unit(&format!("u{n}"), 0, 1, 1).id,
                others: Vec::new(),
                report_missing: true,
                from_file: file.clone(),
                path: "src/lib.rs".into(),
                document: Arc::clone(&document),
                line: n,
                character: 4,
                name: format!("n{n}"),
                group: None,
            })
            .collect()
    }

    fn at(path: &str, line: u32) -> SymbolLocation {
        SymbolLocation {
            path: path.to_owned(),
            start_line: line,
            start_char: 0,
            end_line: line,
            end_char: 1,
        }
    }

    fn reached_by(
        queries: &[Query],
        send: impl FnMut(&[Ask<'_>]) -> Vec<Result<Vec<SymbolLocation>, LspError>>,
    ) -> symbols::Answers<Reached> {
        let mut progress = symbols::QueryProgress::new(PASS, "rust", queries.len());
        reached(
            Targets {
                root: Utf8Path::new("/root"),
                index: &BTreeMap::new(),
            },
            queries,
            FOUR,
            &mut progress,
            &mut Deadlines::default(),
            FailurePolicy::Stop,
            send,
        )
    }

    #[test]
    fn imports_get_two_expiries_even_after_calls_went_silent() {
        let queries = queries();
        let timeout = || LspError::QueryDeadline {
            method: "textDocument/definition".into(),
            path: "/root/src/lib.rs".into(),
            after: std::time::Duration::from_secs(1),
            last: "no response".into(),
        };
        let mut budget = Deadlines::default();
        let call = symbols::Query {
            node: queries[0].from.clone(),
            path: queries[0].path.clone(),
            document: queries[0].document.clone(),
            line: 0,
            character: 0,
            start: 0,
            end: 1,
        };
        for _ in 0..2 {
            assert_eq!(
                budget
                    .batch::<u32>(&[&call], |_| vec![Err(timeout())])
                    .unwrap(),
                [Err(SILENT)]
            );
        }
        budget.begin_imports();
        let mut progress = symbols::QueryProgress::new(PASS, "rust", queries.len());
        let answers = reached(
            Targets {
                root: Utf8Path::new("/root"),
                index: &BTreeMap::new(),
            },
            &queries,
            FOUR,
            &mut progress,
            &mut budget,
            FailurePolicy::Stop,
            |chunk| {
                chunk
                    .iter()
                    .map(|ask| match ask.line {
                        0 | 4 => Err(timeout()),
                        line => in_another_file(line),
                    })
                    .collect()
            },
        )
        .unwrap();
        assert_eq!(answers[0], [Gap(SILENT)]);
        assert_eq!(answers[4], [Gap(SILENT)]);
        assert_eq!(answers[5], [Location(at("/root/src/a.rs", 5))]);
        assert_eq!(answers[8], [Gap(UNSENT)]);
    }

    /// Use 1's first answer is inside its own file, so the server is asked
    /// again there and that answer takes its place; use 2's first answer is
    /// refused, which is no answer. Every other use is answered in another
    /// file at its own line.
    #[test]
    fn an_answer_in_the_asking_file_is_asked_again_and_a_refusal_is_none() {
        let queries = queries();
        let mut sent = Vec::new();
        let answers = reached_by(&queries, |chunk| {
            chunk
                .iter()
                .map(|ask| {
                    sent.push(ask.line);
                    match ask.line {
                        1 => Ok(vec![at("/root/src/lib.rs", 30), at("/root/src/b.rs", 1)]),
                        2 => Err(LspError::Refused {
                            method: "textDocument/definition".to_owned(),
                            code: Some(0),
                            message: "no package".to_owned(),
                        }),
                        30 => Ok(vec![at("/root/src/a.rs", 40)]),
                        line => Ok(vec![at("/root/src/a.rs", line)]),
                    }
                })
                .collect()
        })
        .expect("every use answered");
        assert_eq!(answers.len(), 10);
        assert_eq!(
            answers[1],
            [
                Location(at("/root/src/a.rs", 40)),
                Location(at("/root/src/b.rs", 1))
            ],
            "the second answer stands where the first was, in order"
        );
        assert!(answers[2].is_empty());
        for n in [0, 3, 4, 9] {
            assert_eq!(answers[n], [Location(at("/root/src/a.rs", n as u32))]);
        }
        assert_eq!(
            sent,
            [0, 1, 2, 3, 30, 4, 5, 6, 7, 8, 9],
            "the second ask follows its chunk's first asks"
        );
    }

    #[test]
    fn a_closed_connection_on_a_value_follow_up_still_fails_imports() {
        let result = reached_by(&queries()[..1], |batch| {
            batch
                .iter()
                .map(|ask| match ask.line {
                    0 => Ok(vec![at("/root/src/lib.rs", 30)]),
                    _ => Err(LspError::Closed {
                        method: "textDocument/definition".into(),
                    }),
                })
                .collect()
        });
        assert!(matches!(
            result,
            Err(PassFailure::Server(LspError::Closed { .. }))
        ));
    }

    /// Only a fatal error at use 2 prevents the second hop for use 1.
    #[test]
    fn no_second_ask_follows_a_failure_that_fails_the_chunk() {
        type Answer = Result<Vec<SymbolLocation>, LspError>;
        struct Case {
            name: &'static str,
            use_two: fn() -> Answer,
            sent: &'static [u32],
            expected: Option<Vec<Reached>>,
        }
        const EVERY_CHUNK: &[u32] = &[0, 1, 2, 3, 30, 4, 5, 6, 7, 8, 9];
        let cases = [
            Case {
                name: "nothing failed",
                use_two: || Ok(vec![at("/root/src/a.rs", 2)]),
                sent: EVERY_CHUNK,
                expected: Some(vec![Location(at("/root/src/a.rs", 2))]),
            },
            Case {
                name: "a refusal is none",
                use_two: || {
                    Err(LspError::Refused {
                        method: "textDocument/definition".to_owned(),
                        code: Some(0),
                        message: "no package".to_owned(),
                    })
                },
                sent: EVERY_CHUNK,
                expected: Some(Vec::new()),
            },
            Case {
                name: "a deadline leaves one gap",
                use_two: || {
                    Err(LspError::QueryDeadline {
                        method: "textDocument/definition".to_owned(),
                        path: "/root/src/lib.rs".to_owned(),
                        after: std::time::Duration::from_secs(600),
                        last: "no response after 600s".to_owned(),
                    })
                },
                sent: EVERY_CHUNK,
                expected: Some(vec![Gap(SILENT)]),
            },
            Case {
                name: "a closed server fails the chunk",
                use_two: || {
                    Err(LspError::Closed {
                        method: "textDocument/definition".to_owned(),
                    })
                },
                sent: &[0, 1, 2, 3],
                expected: None,
            },
        ];
        let queries = queries();
        for case in cases {
            let mut sent = Vec::new();
            let answers = reached_by(&queries, |chunk| {
                chunk
                    .iter()
                    .map(|ask| {
                        sent.push(ask.line);
                        match ask.line {
                            1 => Ok(vec![at("/root/src/lib.rs", 30)]),
                            2 => (case.use_two)(),
                            30 => Ok(vec![at("/root/src/a.rs", 40)]),
                            line => Ok(vec![at("/root/src/a.rs", line)]),
                        }
                    })
                    .collect()
            });
            assert_eq!(sent, case.sent, "{}: asks sent", case.name);
            match (answers, case.expected) {
                (Ok(answers), Some(expected)) => {
                    let name = case.name;
                    assert_eq!(answers[1], [Location(at("/root/src/a.rs", 40))], "{name}");
                    assert_eq!(answers[2], expected, "{name}");
                    assert_eq!(answers[3], [Location(at("/root/src/a.rs", 3))], "{name}");
                }
                (Err(PassFailure::Server(LspError::Closed { .. })), None) => {}
                (answers, want) => panic!("{}: {answers:?}, want {want:?}", case.name),
            }
        }
    }

    /// The stop rule: a closed server at use 5's ask fails the pass, and no
    /// use of the chunk after it is asked.
    #[test]
    fn a_failure_stops_the_pass_before_the_next_chunk() {
        let queries = queries();
        let mut sent = Vec::new();
        let failure = reached_by(&queries, |chunk| {
            chunk
                .iter()
                .map(|ask| {
                    sent.push(ask.line);
                    if ask.line == 5 {
                        Err(LspError::Closed {
                            method: "textDocument/definition".to_owned(),
                        })
                    } else {
                        Ok(vec![at("/root/src/a.rs", ask.line)])
                    }
                })
                .collect()
        })
        .expect_err("a closed server fails the pass");
        assert!(
            matches!(failure, PassFailure::Server(LspError::Closed { .. })),
            "{failure:?}"
        );
        assert_eq!(
            sent,
            (0..8).collect::<Vec<_>>(),
            "chunk three is never sent"
        );
    }

    /// `n` uses on lines 0 to `n - 1` of `src/lib.rs`, each in the macro call
    /// `group` gives its line.
    fn uses(n: u32, group: impl Fn(u32) -> Option<usize>) -> Vec<Query> {
        let document = Arc::new(Document::new("x\n".repeat(50)));
        let file = unit("src/lib.rs", 0, 100, 0).id;
        (0..n)
            .map(|line| Query {
                from: unit(&format!("u{line}"), 0, 1, 1).id,
                others: Vec::new(),
                report_missing: true,
                from_file: file.clone(),
                path: "src/lib.rs".into(),
                document: Arc::clone(&document),
                line,
                character: 4,
                name: format!("n{line}"),
                group: group(line),
            })
            .collect()
    }

    /// Eight uses inside one macro call, lines 0 to 7, then twenty outside
    /// every call.
    fn one_call_then_twenty() -> Vec<Query> {
        uses(28, |line| (line < 8).then_some(1))
    }

    /// A stand-in server with four slots, filled in the order sent as bage's
    /// window fills them. An ask inside a macro call the server has not yet
    /// expanded is held: it is answered only once no other ask can be, and its
    /// answer expands the call, as rust-analyzer's first answer inside a large
    /// macro does. Every other ask is answered in the order it went out.
    struct Holding {
        group_of: HashMap<u32, usize>,
        answer: fn(u32) -> Result<Vec<SymbolLocation>, LspError>,
        expanded: HashSet<usize>,
        /// Every ask, by line, in the order it went out.
        sent: Vec<u32>,
        /// The lines of each batch.
        batches: Vec<Vec<u32>>,
        /// Asks answered while an ask of an unexpanded call held a slot.
        passed: usize,
        /// The most asks of one unexpanded call outstanding at once.
        most_cold: usize,
        /// The most unexpanded calls with an ask outstanding at once.
        most_cold_calls: usize,
    }

    fn in_another_file(line: u32) -> Result<Vec<SymbolLocation>, LspError> {
        Ok(vec![at("/root/src/a.rs", line)])
    }

    impl Holding {
        fn new(
            queries: &[Query],
            answer: fn(u32) -> Result<Vec<SymbolLocation>, LspError>,
        ) -> Self {
            Self {
                group_of: queries
                    .iter()
                    .filter_map(|q| q.group.map(|group| (q.line, group)))
                    .collect(),
                answer,
                expanded: HashSet::new(),
                sent: Vec::new(),
                batches: Vec::new(),
                passed: 0,
                most_cold: 0,
                most_cold_calls: 0,
            }
        }

        fn cold(&self, line: u32) -> Option<usize> {
            self.group_of
                .get(&line)
                .copied()
                .filter(|group| !self.expanded.contains(group))
        }

        fn send(&mut self, batch: &[Ask<'_>]) -> Vec<Result<Vec<SymbolLocation>, LspError>> {
            self.batches
                .push(batch.iter().map(|ask| ask.line).collect());
            let mut answers: Vec<Option<_>> = batch.iter().map(|_| None).collect();
            let (mut out, mut next): (Vec<usize>, usize) = (Vec::new(), 0);
            loop {
                while out.len() < FOUR.get() && next < batch.len() {
                    self.sent.push(batch[next].line);
                    out.push(next);
                    next += 1;
                }
                if out.is_empty() {
                    break;
                }
                let mut cold: HashMap<usize, usize> = HashMap::new();
                for &i in &out {
                    if let Some(group) = self.cold(batch[i].line) {
                        *cold.entry(group).or_default() += 1;
                    }
                }
                self.most_cold = self
                    .most_cold
                    .max(cold.values().copied().max().unwrap_or(0));
                self.most_cold_calls = self.most_cold_calls.max(cold.len());
                let pick = out
                    .iter()
                    .position(|&i| self.cold(batch[i].line).is_none())
                    .unwrap_or(0);
                let i = out.remove(pick);
                let line = batch[i].line;
                if self.cold(line).is_none() && !cold.is_empty() {
                    self.passed += 1;
                }
                if let Some(group) = self.group_of.get(&line) {
                    self.expanded.insert(*group);
                }
                answers[i] = Some((self.answer)(line));
            }
            answers
                .into_iter()
                .map(|answer| answer.expect("every ask is answered"))
                .collect()
        }
    }

    /// Every use of `queries` is asked once, in batches no longer than the
    /// pass's chunks, and each use of a call after the batch of its first.
    fn assert_bounded_and_led(queries: &[Query], server: &Holding) {
        let len = symbols::chunk_len(queries.len(), FOUR);
        assert!(
            server.batches.iter().all(|batch| batch.len() <= len),
            "no batch is longer than a chunk of {len}: {:?}",
            server.batches
        );
        let mut sent = server.sent.clone();
        sent.sort_unstable();
        let lines: Vec<u32> = queries.iter().map(|q| q.line).collect();
        assert_eq!(sent, lines, "each use is asked once");
        let batch_of = |line: u32| {
            server
                .batches
                .iter()
                .position(|batch| batch.contains(&line))
                .expect("every use is asked")
        };
        let mut led: HashMap<usize, usize> = HashMap::new();
        for query in queries {
            let Some(group) = query.group else { continue };
            let batch = batch_of(query.line);
            match led.get(&group) {
                None => {
                    led.insert(group, batch);
                }
                Some(&first) => assert!(
                    batch > first,
                    "use {} goes out after its call's first is answered: {:?}",
                    query.line,
                    server.batches
                ),
            }
        }
    }

    /// While the first ask inside a macro call is held, every other slot of
    /// its batch is asked and answered beside it, and no second ask of the
    /// call is outstanding. Once it is answered, the rest of the call goes
    /// out. No batch is longer than a chunk.
    #[test]
    fn a_held_first_ask_in_a_macro_call_holds_one_slot_of_a_chunk() {
        let queries = one_call_then_twenty();
        let mut server = Holding::new(&queries, in_another_file);
        let answers = reached_by(&queries, |batch| server.send(batch)).expect("every use answered");
        assert_eq!(answers.len(), 28);
        assert_eq!(server.passed, FOUR.get() - 1, "{:?}", server.batches);
        assert_eq!(server.most_cold, 1, "{:?}", server.batches);
        assert_bounded_and_led(&queries, &server);
    }

    /// With more slow calls than slots, at most half the slots wait on calls
    /// not yet expanded; the other half keep passing the rest of the pass.
    #[test]
    fn many_slow_calls_hold_at_most_half_the_slots() {
        // Six calls of three uses each, lines 0 to 17, then ten uses outside.
        let queries = uses(28, |line| (line < 18).then_some(line as usize / 3 + 1));
        let mut server = Holding::new(&queries, in_another_file);
        reached_by(&queries, |batch| server.send(batch)).expect("every use answered");
        assert_eq!(server.most_cold, 1, "{:?}", server.batches);
        assert!(
            server.most_cold_calls <= FOUR.get() / 2,
            "{} calls held slots at once: {:?}",
            server.most_cold_calls,
            server.batches
        );
        assert_bounded_and_led(&queries, &server);
    }

    /// Grouping changes when a use is asked, never its answer: the answers,
    /// so the edges folded from them, are those of the same uses asked with
    /// no call, and each use is asked once either way.
    #[test]
    fn grouping_the_uses_of_a_call_changes_no_answer() {
        let grouped = one_call_then_twenty();
        let plain = uses(28, |_| None);
        let mut runs = Vec::new();
        for queries in [&grouped, &plain] {
            let mut server = Holding::new(queries, in_another_file);
            let answers = reached_by(queries, |batch| server.send(batch)).expect("answered");
            assert_eq!(server.sent.len(), 28, "{:?}", server.batches);
            runs.push(answers);
        }
        assert_eq!(runs[0], runs[1]);
    }

    /// Both outcomes let the rest of the call proceed, but only silence names a gap.
    #[test]
    fn a_refused_or_timed_out_first_ask_in_a_call_ends_as_any_ask_does() {
        let refused: fn(u32) -> Result<Vec<SymbolLocation>, LspError> = |line| match line {
            0 => Err(LspError::Refused {
                method: "textDocument/definition".to_owned(),
                code: Some(0),
                message: "no package".to_owned(),
            }),
            line => in_another_file(line),
        };
        let timed_out: fn(u32) -> Result<Vec<SymbolLocation>, LspError> = |line| match line {
            0 => Err(LspError::Timeout {
                method: "textDocument/definition".to_owned(),
                after: std::time::Duration::from_secs(1),
                request: None,
            }),
            line => in_another_file(line),
        };
        let queries = one_call_then_twenty();

        for (name, answer, expected) in [
            ("refused", refused, vec![]),
            ("timed out", timed_out, vec![Gap(SILENT)]),
        ] {
            let mut server = Holding::new(&queries, answer);
            let answers = reached_by(&queries, |batch| server.send(batch)).expect(name);
            assert_eq!(answers[0], expected, "{name}");
            if name == "timed out" {
                assert!(
                    answers[1..8]
                        .iter()
                        .all(|a| a == &[Gap("This macro's first lookup reached its deadline.")])
                );
                assert_eq!(answers[8], [Location(at("/root/src/a.rs", 8))]);
            } else {
                assert_eq!(answers[1], [Location(at("/root/src/a.rs", 1))], "{name}");
                assert_bounded_and_led(&queries, &server);
            }
        }
    }

    #[tokio::test]
    async fn a_silent_macro_does_not_hold_the_next_call_in_the_same_scope() {
        let src = "use std::mem::{take, swap};\nfn f() {\n    vec![take, swap];\n    vec![take, swap];\n}\n";
        let (_dir, documents, built) = symbols::built_one("lib.rs", src).await;
        let (_, facts) = crate::testing::shipped_parser()
            .parse_with_facts(Utf8Path::new("lib.rs"), src.as_bytes(), |_| None)
            .unwrap();
        let plan = plan(
            &HashSet::from(["rust".to_owned()]),
            &crate::testing::shipped_embedding_units(),
            &documents,
            &built.name_starts.iter().cloned().collect(),
            &[facts.unwrap()],
            &ArtifactRef::new("example/symbols", "main").unwrap(),
            &built.nodes,
            &ContainmentDepth::of(&built.edges),
        )
        .unwrap();
        let answers = reached_by(&plan.plans["rust"].queries, |asks| {
            asks.iter()
                .map(|ask| match (ask.line, ask.character) {
                    (2, 9) => Err(LspError::Timeout {
                        method: "textDocument/definition".into(),
                        after: std::time::Duration::from_secs(1),
                        request: None,
                    }),
                    (_, column) => in_another_file(column),
                })
                .collect()
        })
        .unwrap();
        assert_eq!(
            answers,
            [
                vec![Gap(SILENT)],
                vec![Gap("This macro's first lookup reached its deadline.")],
                vec![Location(at("/root/src/a.rs", 9))],
                vec![Location(at("/root/src/a.rs", 15))],
            ]
        );
    }

    /// With no call holding two uses, the pass sends the chunks it sent
    /// before calls were grouped: a non-Rust language has no macro call.
    #[test]
    fn with_no_call_of_two_uses_the_chunks_are_unchanged() {
        let cases = [
            ("no call", uses(10, |_| None)),
            (
                "one use per call",
                uses(10, |line| usize::try_from(line).ok()),
            ),
        ];
        for (case, queries) in cases {
            let mut server = Holding::new(&queries, in_another_file);
            reached_by(&queries, |batch| server.send(batch)).expect("answered");
            assert_eq!(
                server.batches,
                [vec![0, 1, 2, 3], vec![4, 5, 6, 7], vec![8, 9]],
                "{case}"
            );
        }
    }

    /// A use belongs to the call whose arguments hold its first byte.
    #[test]
    fn a_use_belongs_to_the_call_whose_arguments_hold_it() {
        let calls = [10..20, 30..40];
        let cases = [
            (9, None),
            (10, Some(0)),
            (19, Some(0)),
            (20, None),
            (35, Some(1)),
            (40, None),
        ];
        for (byte, call) in cases {
            assert_eq!(in_macro_call(&calls, byte), call, "byte {byte}");
        }
        assert_eq!(in_macro_call(&[], 5), None);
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

    /// A definition at a function's binding (`export const panel = () => …`)
    /// names that function, which spells no name inside its own bytes; a
    /// definition inside a declaration names the innermost unit holding it,
    /// and one outside every unit names none.
    #[tokio::test]
    async fn a_definition_at_a_binding_names_the_bound_function() {
        let src = "export const panel = () => 1;\nexport function width() { return 2; }\n";
        let (_dir, documents, built) = symbols::built_one("a.ts", src).await;
        let names: HashMap<NodeId, u64> = built.name_starts.iter().cloned().collect();
        let artifact = ArtifactRef::new("example/symbols", "main").expect("artifact");
        let plan = plan(
            &HashSet::from(["typescript".to_owned()]),
            &crate::testing::shipped_embedding_units(),
            &documents,
            &names,
            &[],
            &artifact,
            &built.nodes,
            &ContainmentDepth::of(&built.edges),
        )
        .expect("plan");
        let units = &plan.index[Utf8Path::new("a.ts")].units;
        let named = |kind: &str, name: &str| {
            built
                .nodes
                .iter()
                .find(|n| n.core.kind.as_str() == kind && n.core.name == name)
                .map(|n| n.core.id.clone())
                .expect("the node exists")
        };
        let rows = [
            (
                "the binding of an arrow",
                "panel",
                Some(named("code.arrow_function", "panel")),
            ),
            (
                "a function's own name",
                "width",
                Some(named("code.function_declaration", "width")),
            ),
            ("outside every unit", "export", None),
        ];
        for (case, at, expected) in rows {
            let byte = src.find(at).expect("in text") as u64;
            assert_eq!(
                bound_or_innermost(units, byte).map(|u| u.id.clone()),
                expected,
                "{case}"
            );
        }
    }

    /// Links 1 (fd7f0279-27bc-4dc8-acd9-a91bc092e8ae): a glob and a named
    /// import both expose values. Type positions are not value occurrences.
    #[tokio::test]
    async fn named_and_glob_values_are_asked_but_type_positions_are_not() {
        let src = "pub struct Foo;\npub const LIMIT: u32 = 3;\n\nmod named {\n    \
                   use super::Foo;\n\n    fn typed() {\n        let _t: Foo;\n    }\n\n    \
                   fn valued() {\n        let _v = Foo;\n    }\n}\n\nmod glob {\n    \
                   use super::*;\n\n    fn counts() {\n        let _l = LIMIT;\n    }\n}\n";
        let (_dir, documents, built) = symbols::built_one("lib.rs", src).await;
        let (_, facts) = crate::parser::FileParser::new()
            .parse_with_facts(Utf8Path::new("lib.rs"), src.as_bytes(), |_| None)
            .expect("parse");
        let facts = facts.expect("rust has facts");
        let names: HashMap<NodeId, u64> = built.name_starts.iter().cloned().collect();
        let artifact = ArtifactRef::new("example/symbols", "main").expect("artifact");
        let plan = plan(
            &HashSet::from(["rust".to_owned()]),
            &crate::testing::shipped_embedding_units(),
            &documents,
            &names,
            std::slice::from_ref(&facts),
            &artifact,
            &built.nodes,
            &ContainmentDepth::of(&built.edges),
        )
        .expect("plan");
        let name_of = |id: &NodeId| {
            built
                .nodes
                .iter()
                .find(|n| &n.core.id == id)
                .map_or_else(|| id.to_string(), |n| n.core.name.to_string())
        };
        let asked: Vec<(String, String)> = plan
            .plans
            .get("rust")
            .map(|p| {
                p.queries
                    .iter()
                    .map(|q| (q.name.clone(), name_of(&q.from)))
                    .collect()
            })
            .unwrap_or_default();
        let occurrences: Vec<(&str, &Resolution)> = facts
            .scopes
            .as_ref()
            .map(|s| {
                s.occurrences
                    .iter()
                    .map(|o| (o.name.as_str(), &o.resolution))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(
            asked,
            [
                ("Foo".to_owned(), "valued".to_owned()),
                ("LIMIT".to_owned(), "counts".to_owned())
            ],
            "the parser read these occurrences: {occurrences:?}"
        );
    }

    #[tokio::test]
    async fn rust_field_types_reach_the_declaring_unit() {
        check_value_links([
            (
                "named, repeated and generic",
                "struct Item;\nstruct Pair<T> { first: Item, second: Item, extra: T }\n",
                "Item",
                7,
                &["Pair"][..],
            ),
            (
                "unit struct as both type and value",
                "struct Item;\nstruct Pair { item: Item, bytes: [u8; size_of_val(&Item)] }\n",
                "Item",
                7,
                &["Pair"],
            ),
            (
                "tuple and both variant forms through a glob",
                "struct Item;\nmod child { use super::*; struct Wrap(Item); enum Choice { A(Item), B { item: Item } } }\n",
                "Item",
                7,
                &["Wrap", "Choice"],
            ),
        ])
        .await;
    }

    #[tokio::test]
    async fn a_failed_field_only_gate_names_unsent_types() {
        let src = "struct Packet { item: Item }";
        let (_dir, documents, built) = symbols::built_one("lib.rs", src).await;
        let scope = SessionScope::language_wide("rust");
        let ready = ReadyGates::plan(
            std::slice::from_ref(&scope),
            &[],
            &built.nodes,
            &built.name_starts.iter().cloned().collect(),
            &documents,
            &crate::testing::shipped_embedding_units(),
        )
        .unwrap();
        let (_, plan) = rust_plan(src, "").await;
        let mut client =
            crate::lsp::peer::Script::Missing("textDocument/definition", "Packet").client(&[]);
        let mut config = client.config();
        config.missing_executable_patterns = vec![bage::lsp::MissingExecutablePattern {
            prefix: "needed [".into(),
            suffix: "] missing".into(),
        }];
        client.configure(config).unwrap();
        client.initialize("file:///root").unwrap();
        let (found, gaps) = plan
            .ask_session(
                &scope,
                &mut client,
                Utf8Path::new("/root"),
                &ready,
                FOUR,
                &mut Deadlines::default(),
            )
            .unwrap();
        assert!(found.is_empty());
        let [(_, gap)] = gaps.as_slice() else {
            panic!("expected one unsent field")
        };
        assert_eq!(gap.name, "Item");
        assert_eq!(
            gap.reason.as_deref(),
            Some("Field lookup not sent: readiness failed (missing executable).")
        );
        // The very same readiness error must still fail a value session.
        let (_, mixed) = rust_plan(src, "fn run() { work(); }").await;
        assert!(matches!(
            mixed.ask_session(
                &scope,
                &mut client,
                Utf8Path::new("/root"),
                &ready,
                FOUR,
                &mut Deadlines::default()
            ),
            Err(PassFailure::Server(LspError::MissingExecutable { .. }))
        ));
    }

    async fn rust_plan(src: &str, target: &str) -> (ArtifactRef, ImportsPlan) {
        two_file_plan("rust", "lib.rs", src, "b.rs", target).await
    }

    async fn two_file_plan(
        language: &str,
        source: &str,
        src: &str,
        other_path: &str,
        target: &str,
    ) -> (ArtifactRef, ImportsPlan) {
        let (dir, documents, mut built) = symbols::built_one(source, src).await;
        let artifact = ArtifactRef::new("example/symbols", "main").unwrap();
        let parser = crate::testing::shipped_parser();
        let (_, facts) = parser
            .parse_with_facts(Utf8Path::new(source), src.as_bytes(), |_| None)
            .unwrap();
        std::fs::write(dir.path().join(other_path), target).unwrap();
        let (parsed, other_facts) = parser
            .parse_with_facts(Utf8Path::new(other_path), target.as_bytes(), |_| None)
            .unwrap();
        let other = crate::builder::CodeBuilder::new()
            .build_file(&artifact, Snapshot::new(1), &parsed)
            .unwrap();
        built.nodes.extend(other.nodes);
        built.name_starts.extend(other.name_starts);
        built.edges.extend(other.edges);
        let plan = plan(
            &HashSet::from([language.to_owned()]),
            &crate::testing::shipped_embedding_units(),
            &documents,
            &built.name_starts.iter().cloned().collect(),
            &[facts.unwrap(), other_facts.unwrap()],
            &artifact,
            &built.nodes,
            &ContainmentDepth::of(&built.edges),
        )
        .unwrap();
        (artifact, plan)
    }

    fn typescript_imports(
        artifact: &ArtifactRef,
        plan: &ImportsPlan,
        mut client: Client,
    ) -> ImportEdges {
        client.initialize("file:///root").unwrap();
        let root = Utf8Path::new("/root");
        let output = plan.ask_session(
            &SessionScope::language_wide("typescript"),
            &mut client,
            root,
            &ReadyGates::default(),
            FOUR,
            &mut Deadlines::default(),
        );
        fold(
            plan,
            &HashMap::new(),
            vec![SessionOutput {
                language: "typescript".into(),
                command: "test".into(),
                install_hint: None,
                query_bounds: None,
                output,
            }],
            root,
            artifact,
            Snapshot::new(1),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn field_positions_round_trip_utf16_but_not_half_a_surrogate_pair() {
        let (artifact, plan) = two_file_plan(
            "typescript",
            "lib.ts",
            "/*é😀*/ interface Item {}\ninterface Packet {\n /*é😀*/ a: Item;\n /*é😀*/ b: Lost;\n}",
            "other.ts",
            "",
        ).await;
        // é😀 occupies three UTF-16 units, six bytes and two scalar values.
        // On the declaration line the emoji spans columns 3..5.
        const LOCAL: &str = "file:///root/lib.ts";
        let client = crate::lsp::peer::Script::Definitions(&[
            ((2, 12), (LOCAL, 0, 18)),
            ((3, 12), (LOCAL, 0, 4)),
        ])
        .client(&[]);
        let result = typescript_imports(&artifact, &plan, client);
        let [edge] = result.edges.as_slice() else {
            panic!("expected one field link: {:?}", result.edges)
        };
        assert_eq!(edge.relation_kind.as_deref(), Some("references"));
        assert_eq!(edge.from.as_str(), "example/symbols@main/lib.ts/Packet");
        assert_eq!(edge.to.as_str(), "example/symbols@main/lib.ts/Item");
        let [gap] = result.unresolved.as_slice() else {
            panic!("expected one bad position: {:?}", result.unresolved)
        };
        assert_eq!((gap.name.as_str(), gap.line), ("Lost", 4));
        assert_eq!(
            gap.reason.as_deref(),
            Some("Field lookup failed: invalid definition position.")
        );
    }

    #[tokio::test]
    async fn typescript_field_imports_follow_one_hop_and_only_link_confirmed_targets() {
        use crate::lsp::peer::Script;
        let src = "import type { A, B } from './index';
import { C } from './index';
import * as ns from './index';
interface Request<T> {
 a: A;
 b: B;
 c: C;
 d: ns.A;
 e: Array<Promise<Record<string, T>>>;
 f: typeof x;
 g: number;
 h: Missing;
 i: (x: A) => B;
 j: Forwarded;
}
enum State { Ready }
function ignore(x: Param): Result { throw 0; }
";
        const LOCAL: &str = "file:///root/lib.ts";
        const TYPES: &str = "file:///root/index.d.ts";
        const LIB: &str = "file:///lib/lib.es.d.ts";
        let (artifact, plan) = two_file_plan(
            "typescript",
            "lib.ts",
            src,
            "index.d.ts",
            "export interface A {}\nexport class C {}\nexport interface Other {}\nexport { Forwarded } from './other';\n",
        )
        .await;
        let client = Script::Definitions(&[
            ((4, 4), (LOCAL, 0, 14)),
            ((0, 14), (TYPES, 0, 17)),
            ((5, 4), (LOCAL, 0, 17)),
            ((0, 17), (LOCAL, 0, 17)),
            ((6, 4), (TYPES, 1, 13)),
            // The old namespace head is an undecided value, separate from the type tail.
            ((7, 4), ("file:///lib/namespace.ts", 1, 0)),
            ((7, 7), (TYPES, 2, 17)),
            ((8, 4), (LIB, 1, 0)),
            ((8, 10), (LIB, 2, 0)),
            ((8, 18), (LIB, 3, 0)),
            // An answer on a re-export names the file, not the forwarded declaration.
            ((13, 4), (TYPES, 3, 9)),
        ])
        .client(&[]);
        let result = typescript_imports(&artifact, &plan, client);
        assert_eq!(
            result.external,
            BTreeMap::from([
                ("/lib/lib.es.d.ts".into(), 3),
                ("/lib/namespace.ts".into(), 1)
            ])
        );
        let links: BTreeSet<_> = result
            .edges
            .iter()
            .map(|e| {
                assert_eq!(e.relation_kind.as_deref(), Some("imports"));
                format!("{} -> {}", e.from, e.to)
            })
            .collect();
        assert_eq!(
            links,
            BTreeSet::from([
                "example/symbols@main/lib.ts -> example/symbols@main/index.d.ts".to_owned(),
                "example/symbols@main/lib.ts/Request -> example/symbols@main/index.d.ts".to_owned(),
                "example/symbols@main/lib.ts/Request -> example/symbols@main/index.d.ts/A"
                    .to_owned(),
                "example/symbols@main/lib.ts/Request -> example/symbols@main/index.d.ts/C"
                    .to_owned(),
                "example/symbols@main/lib.ts/Request -> example/symbols@main/index.d.ts/Other"
                    .to_owned(),
            ])
        );
        let misses: Vec<_> = result
            .unresolved
            .iter()
            .map(|g| (g.line, g.name.as_str()))
            .collect();
        assert_eq!(misses, [(6, "B"), (12, "Missing"), (13, "B")]);
    }

    async fn deadline_fixture(fields: bool, silent_values: u32) -> ImportEdges {
        let src = if fields {
            "pub fn work() {}\nstruct Packet(A, B, C);"
        } else {
            "pub fn work() {}"
        };
        let (artifact, plan) = rust_plan(
            src,
            "use crate::{work, missing};\nfn run() {\n    work();\n    missing();\n}",
        )
        .await;
        let root = Utf8Path::new("/root");
        let session = &plan.plans["rust"];
        let output = session.lookup(
            Targets {
                root,
                index: &plan.index,
            },
            "rust",
            NonZeroUsize::MIN,
            &mut symbols::QueryProgress::new(PASS, "rust", session.queries.len()),
            &mut Deadlines::default(),
            |asks| {
                asks.iter()
                    .map(|ask| {
                        if ask.path == "lib.rs" || ask.line < 2 + silent_values {
                            Err(LspError::Timeout {
                                method: "textDocument/definition".into(),
                                after: std::time::Duration::from_secs(1),
                                request: None,
                            })
                        } else if ask.line == 2 {
                            Ok(vec![SymbolLocation {
                                start_char: 7,
                                end_char: 11,
                                ..at("/root/lib.rs", 0)
                            }])
                        } else {
                            Ok(vec![])
                        }
                    })
                    .collect()
            },
        );
        fold(
            &plan,
            &HashMap::new(),
            vec![SessionOutput {
                language: "rust".into(),
                command: "test".into(),
                install_hint: None,
                query_bounds: None,
                output,
            }],
            root,
            &artifact,
            Snapshot::new(1),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn field_deadlines_leave_value_links_and_misses_unchanged() {
        let old = deadline_fixture(false, 0).await;
        assert_eq!(old.edges.len(), 2);
        assert_eq!(old.unresolved.len(), 1);
        let mut new = deadline_fixture(true, 0).await;
        new.unresolved.retain(|gap| gap.path == "b.rs");
        assert_eq!(new.edges, old.edges);
        assert_eq!(new.unresolved, old.unresolved);
    }

    #[tokio::test]
    async fn field_deadlines_get_a_fresh_budget_unless_values_exhausted_theirs() {
        for (silent, expected) in [(1, [SILENT, SILENT, UNSENT]), (2, [UNSENT; 3])] {
            let result = deadline_fixture(true, silent).await;
            let gaps: Vec<_> = result
                .unresolved
                .iter()
                .filter(|gap| gap.path == "lib.rs")
                .map(|gap| (gap.name.as_str(), gap.reason.as_deref()))
                .collect();
            assert_eq!(
                gaps,
                [
                    ("A", Some(expected[0])),
                    ("B", Some(expected[1])),
                    ("C", Some(expected[2]))
                ]
            );
        }
    }

    #[tokio::test]
    async fn field_rpc_errors_leave_follow_ups_and_later_batches_available() {
        let (_, plan) = rust_plan("struct Packet(A, B, C, D, E);", "pub struct E;").await;
        let (found, gaps) = plan.plans["rust"]
            .lookup(
                Targets {
                    root: Utf8Path::new("/root"),
                    index: &plan.index,
                },
                "rust",
                FOUR,
                &mut symbols::QueryProgress::new(PASS, "rust", 0),
                &mut Deadlines::default(),
                |asks| {
                    asks.iter()
                        .map(|ask| match ask.character {
                            14 | 0 => Err(LspError::Rpc {
                                method: "textDocument/definition".into(),
                                message: "private detail".into(),
                            }),
                            17 => Ok(vec![at("/root/lib.rs", 0)]),
                            20 | 23 | 26 => Ok(vec![at("/root/b.rs", 0)]),
                            _ => unreachable!(),
                        })
                        .collect()
                },
            )
            .unwrap();
        assert_eq!(found.len(), 4);
        let misses: Vec<_> = gaps
            .iter()
            .map(|(_, g)| (g.name.as_str(), g.reason.as_deref()))
            .collect();
        let rpc = Some("Field lookup failed: RPC error.");
        assert_eq!(misses, [("A", rpc), ("B", rpc)]);
    }

    #[tokio::test]
    async fn field_rpc_errors_do_not_hide_deadlines_in_the_same_batch() {
        let (_, plan) = rust_plan("struct Packet(A, B, C, D, E);", "").await;
        let (_, gaps) = plan.plans["rust"]
            .lookup(
                Targets {
                    root: Utf8Path::new("/root"),
                    index: &plan.index,
                },
                "rust",
                NonZeroUsize::new(2).unwrap(),
                &mut symbols::QueryProgress::new(PASS, "rust", 0),
                &mut Deadlines::default(),
                |asks| {
                    asks.iter()
                        .map(|ask| match ask.character {
                            14 => Err(LspError::Rpc {
                                method: "textDocument/definition".into(),
                                message: "private detail".into(),
                            }),
                            17 | 20 => Err(LspError::Timeout {
                                method: "textDocument/definition".into(),
                                after: std::time::Duration::ZERO,
                                request: None,
                            }),
                            23 => Err(LspError::Refused {
                                method: "textDocument/definition".into(),
                                code: None,
                                message: "no target".into(),
                            }),
                            _ => Ok(vec![]),
                        })
                        .collect()
                },
            )
            .unwrap();
        let reasons: Vec<_> = gaps.iter().map(|(_, gap)| gap.reason.as_deref()).collect();
        assert_eq!(
            reasons,
            [
                Some("Field lookup failed: RPC error."),
                Some(SILENT),
                Some(SILENT),
                None,
                Some(UNSENT)
            ]
        );
    }

    #[tokio::test]
    async fn stale_field_positions_are_gaps_not_clamped_links() {
        let (artifact, plan) = rust_plan("struct Packet(A, B, C, D, A, E);", "pub struct D;").await;
        let root = Utf8Path::new("/root");
        let output = plan.plans["rust"].lookup(
            Targets {
                root,
                index: &plan.index,
            },
            "rust",
            FOUR,
            &mut symbols::QueryProgress::new(PASS, "rust", 0),
            &mut Deadlines::default(),
            |asks| {
                asks.iter()
                    .map(|ask| {
                        Ok(vec![match ask.character {
                            14 => at("/root/b.rs", 99),
                            17 => SymbolLocation {
                                start_char: 99,
                                ..at("/root/b.rs", 0)
                            },
                            20 => at("/root/lib.rs", 99),
                            23 => SymbolLocation {
                                start_char: 11,
                                ..at("/root/b.rs", 0)
                            },
                            29 => at("/root/lib.rs", 0),
                            0 if ask.line == 0 => at("/root/b.rs", 99),
                            _ => at("/root/wrong.rs", 0),
                        }])
                    })
                    .collect()
            },
        );
        let result = fold(
            &plan,
            &HashMap::new(),
            vec![SessionOutput {
                language: "rust".into(),
                command: "test".into(),
                install_hint: None,
                query_bounds: None,
                output,
            }],
            root,
            &artifact,
            Snapshot::new(1),
        )
        .unwrap();
        let misses: Vec<_> = result
            .unresolved
            .iter()
            .map(|g| (g.name.as_str(), g.reason.as_deref()))
            .collect();
        let bad = Some("Field lookup failed: invalid definition position.");
        assert_eq!(
            misses,
            [("A", bad), ("A", bad), ("B", bad), ("C", bad), ("E", bad)]
        );
        assert!(result.external.is_empty());
        assert_eq!(result.edges.len(), 2);
        assert!(
            result
                .edges
                .iter()
                .any(|e| e.to.to_string().ends_with("/b.rs/D"))
        );
    }

    #[tokio::test]
    async fn a_short_field_batch_names_every_site_without_pairing_replies() {
        let (_, plan) = rust_plan("struct Pair(A, B);", "").await;
        let (found, gaps) = plan.plans["rust"]
            .lookup(
                Targets {
                    root: Utf8Path::new("/root"),
                    index: &plan.index,
                },
                "rust",
                FOUR,
                &mut symbols::QueryProgress::new(PASS, "rust", 0),
                &mut Deadlines::default(),
                |_| vec![in_another_file(0)],
            )
            .unwrap();
        assert!(found.is_empty());
        let reasons: Vec<_> = gaps.iter().map(|(_, gap)| gap.reason.as_deref()).collect();
        assert_eq!(reasons, [Some("Field lookup failed: I/O error."); 2]);
    }

    #[tokio::test]
    async fn a_failed_field_follow_up_keeps_the_first_location_and_reports_only_the_kind() {
        let (_, plan) = rust_plan("struct Item;\nstruct Packet(Item);", "").await;
        let method = || "textDocument/definition".to_owned();
        for (error, kind) in [
            (
                LspError::Rpc {
                    method: method(),
                    message: "private detail".into(),
                },
                "RPC error",
            ),
            (
                LspError::Unsupported {
                    method: method(),
                    capability: "definitionProvider".into(),
                },
                "unsupported request",
            ),
            (
                LspError::Io(std::io::Error::other("private detail")),
                "I/O error",
            ),
            (LspError::MalformedUtf8(1), "invalid text"),
            (
                LspError::BatchStopped {
                    method: method(),
                    path: "lib.rs".into(),
                    sent: false,
                    at: 0,
                    cause: Box::new(LspError::Closed { method: method() }),
                },
                "closed connection",
            ),
            (
                LspError::ServerReported {
                    method: method(),
                    message: "private detail".into(),
                    locations: vec![],
                    stderr: Default::default(),
                },
                "server diagnostic",
            ),
            (
                LspError::NotReadyDeadline {
                    method: method(),
                    path: "lib.rs".into(),
                    after: std::time::Duration::ZERO,
                    signal: None,
                    latest: None,
                    withdrawals: 1,
                },
                "deadline",
            ),
        ] {
            let mut error = Some(error);
            let (found, gaps) = plan.plans["rust"]
                .lookup(
                    Targets {
                        root: Utf8Path::new("/root"),
                        index: &plan.index,
                    },
                    "rust",
                    FOUR,
                    &mut symbols::QueryProgress::new(PASS, "rust", 0),
                    &mut Deadlines::default(),
                    |asks| {
                        asks.iter()
                            .map(|ask| {
                                if ask.line == 1 {
                                    Ok(vec![SymbolLocation {
                                        start_char: 7,
                                        end_char: 11,
                                        ..at("/root/lib.rs", 0)
                                    }])
                                } else {
                                    Err(error.take().unwrap())
                                }
                            })
                            .collect()
                    },
                )
                .unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(gaps.len(), 1);
            assert_eq!(
                gaps[0].1.reason,
                Some(format!("Field lookup failed: {kind}."))
            );
        }
    }

    #[tokio::test]
    async fn a_failed_field_keeps_its_answered_neighbour_and_names_unsent_sites() {
        let (_, plan) = rust_plan("struct Packet(A, B, C, D, E, E);", "pub struct A;").await;
        let (found, gaps) = plan.plans["rust"]
            .lookup(
                Targets {
                    root: Utf8Path::new("/root"),
                    index: &plan.index,
                },
                "rust",
                FOUR,
                &mut symbols::QueryProgress::new(PASS, "rust", 0),
                &mut Deadlines::default(),
                |asks| {
                    asks.iter()
                        .map(|ask| match ask.character {
                            14 => Ok(vec![at("/root/b.rs", 0)]),
                            17 => Err(LspError::Closed {
                                method: "textDocument/definition".into(),
                            }),
                            20 | 23 => Ok(vec![]),
                            _ => panic!("no later batch after a closed connection"),
                        })
                        .collect()
                },
            )
            .unwrap();
        assert_eq!(found.len(), 1);
        let misses: Vec<_> = gaps
            .iter()
            .map(|(_, g)| (g.name.as_str(), g.reason.as_deref()))
            .collect();
        let closed = Some("Field lookup failed: closed connection.");
        assert_eq!(
            misses,
            [
                ("B", closed),
                ("C", None),
                ("D", None),
                ("E", closed),
                ("E", closed)
            ]
        );
    }

    #[tokio::test]
    async fn rust_field_types_add_tails_keep_value_heads_and_report_missing_sites() {
        let src = "struct Packet<G> {\n    a: a::b::T,\n    b: a::b::T,\n    c: other::T,\n    d: G,\n    e: Missing,\n    f: Late,\n}\n";
        let (artifact, plan) = rust_plan(src, "pub struct T;").await;
        let root = Utf8Path::new("/root");
        let session = &plan.plans["rust"];
        let mut asked = Vec::new();
        let output = session.lookup(
            Targets {
                root,
                index: &plan.index,
            },
            "rust",
            FOUR,
            &mut symbols::QueryProgress::new(PASS, "rust", session.queries.len()),
            &mut Deadlines::default(),
            |asks| {
                asks.iter()
                    .map(|ask| {
                        asked.push((ask.line, ask.character));
                        match (ask.line, ask.character) {
                            // Both the existing value head and the new type tail
                            // resolve to the same file. Store the file pair once.
                            (1, 7) => Ok(vec![SymbolLocation {
                                end_char: 0,
                                ..at("/root/b.rs", 0)
                            }]),
                            (1, 13) => Ok(vec![SymbolLocation {
                                start_char: 11,
                                end_char: 12,
                                ..at("/root/b.rs", 0)
                            }]),
                            (3, 14) => Ok(vec![at("/dependency/lib.rs", 5)]),
                            (6, 7) => Err(LspError::QueryDeadline {
                                method: "textDocument/definition".into(),
                                path: "/root/lib.rs".into(),
                                after: std::time::Duration::from_secs(1),
                                last: "no response".into(),
                            }),
                            _ => Ok(vec![]),
                        }
                    })
                    .collect()
            },
        );
        asked.sort_unstable();
        assert_eq!(asked, [(1, 7), (1, 13), (3, 7), (3, 14), (5, 7), (6, 7)]);
        let result = fold(
            &plan,
            &HashMap::new(),
            vec![SessionOutput {
                language: "rust".into(),
                command: "test".into(),
                install_hint: None,
                query_bounds: None,
                output,
            }],
            root,
            &artifact,
            Snapshot::new(1),
        )
        .unwrap();
        let mut links: Vec<_> = result
            .edges
            .iter()
            .map(|edge| {
                assert_eq!(edge.relation_kind.as_deref(), Some("imports"));
                (edge.from.to_string(), edge.to.to_string())
            })
            .collect();
        links.sort();
        assert_eq!(
            links,
            [
                (
                    "example/symbols@main/lib.rs".to_owned(),
                    "example/symbols@main/b.rs".to_owned()
                ),
                (
                    "example/symbols@main/lib.rs/Packet".to_owned(),
                    "example/symbols@main/b.rs".to_owned()
                ),
                (
                    "example/symbols@main/lib.rs/Packet".to_owned(),
                    "example/symbols@main/b.rs/T".to_owned()
                ),
            ]
        );
        assert_eq!(
            result.external,
            BTreeMap::from([("/dependency/lib.rs".into(), 1)])
        );
        let misses: Vec<_> = result
            .unresolved
            .iter()
            .map(|u| (u.line, u.name.as_str(), u.reason.as_deref()))
            .collect();
        assert_eq!(misses, [(6, "Missing", None), (7, "Late", Some(SILENT))]);
    }

    #[tokio::test]
    async fn typescript_module_constant_is_referenced() {
        check_value_links([(
            "typescript",
            "export const LIMIT = 1;\nexport function read() { return LIMIT; }\n",
            "LIMIT",
            13,
            &["read"][..],
        )])
        .await;
    }

    #[tokio::test]
    async fn an_undecided_self_use_reaches_the_type_through_its_impl() {
        check_value_links([(
            "undecided Self",
            "struct Ring;\nimpl Ring {\n    fn new() -> Self { Self::restore() }\n    fn restore() -> Self { loop {} }\n}\n",
            "Ring",
            7,
            &["new"][..],
        )])
        .await;
    }

    #[tokio::test]
    async fn value_links_follow_server_positions_not_spelling() {
        check_value_links([
            ("refused follow-up", "fn handler() {}\nfn router() { get(handler); }\n", "handler", 3, &["router"][..]),
            (
                "static",
                "static LIMIT: usize = 1;\nfn read() -> usize { LIMIT }\n",
                "LIMIT",
                7,
                &["read"][..],
            ),
            (
                "typescript",
                "export function handler() {}\nexport function router() { return handler; }\n",
                "handler",
                16,
                &["router"],
            ),
            (
                "python",
                "def handler():\n    pass\ndef router():\n    return handler\n",
                "handler",
                4,
                &["router"],
            ),
            (
                "go",
                "package example\nfunc handler() {}\nfunc router() func() { return handler }\n",
                "handler",
                5,
                &["router"],
            ),
            (
                "indirect",
                "enum Room { Shared { kept: usize } }\nfn walk(room: Room) { if let Room::Shared { kept } = room { consume(kept); } }\n",
                "Room",
                5,
                &["walk"],
            ),
            (
                "import alias",
                "fn handler() {}\nmod nested {\n    use super::handler as run;\n    fn invoke() { run(); }\n}\n",
                "handler",
                3,
                &["invoke"][..],
            ),
            (
                "shared value",
                "fn handler() {}\nfn router() { get(handler); }\nfn other() { get(handler); }\n",
                "handler",
                3,
                &["router", "other"][..],
            ),
            (
                "shadow",
                "fn handler() {}\nfn local() { let handler = 1; get(handler); }\n",
                "handler",
                3,
                &[],
            ),
            ("self", "fn recurse() { recurse(); }\n", "recurse", 3, &[]),
            (
                "constant",
                "const LIMIT: u32 = 3;\nfn read() { consume(LIMIT); }\n",
                "LIMIT",
                6,
                &["read"],
            ),
            (
                "variant path head",
                "enum Error { Io(u32) }\nfn convert() { result.map_err(Error::Io); }\n",
                "Error",
                5,
                &["convert"],
            ),
        ]).await;
    }

    type ValueCase = (
        &'static str,
        &'static str,
        &'static str,
        u32,
        &'static [&'static str],
    );

    async fn check_value_links<const N: usize>(cases: [ValueCase; N]) {
        let mut failures = Vec::new();
        for (case, src, spelling, column, expected) in cases {
            let (language, path, declaration) = match case {
                "typescript" => ("typescript", "lib.ts", 0),
                "python" => ("python", "lib.py", 0),
                "go" => ("go", "lib.go", 1),
                _ => ("rust", "lib.rs", 0),
            };
            let absolute = format!("/root/{path}");
            let (_dir, documents, built) = symbols::built_one(path, src).await;
            let (_, facts) = crate::parser::FileParser::new()
                .parse_with_facts(Utf8Path::new(path), src.as_bytes(), |_| None)
                .unwrap();
            let artifact = ArtifactRef::new("example/symbols", "main").unwrap();
            let facts = facts.unwrap();
            let plan = plan(
                &HashSet::from([language.to_owned()]),
                &crate::testing::shipped_embedding_units(),
                &documents,
                &built.name_starts.iter().cloned().collect(),
                std::slice::from_ref(&facts),
                &artifact,
                &built.nodes,
                &ContainmentDepth::of(&built.edges),
            )
            .unwrap();
            let session = &plan.plans[language];
            let root = Utf8Path::new("/root");
            let mut progress = symbols::QueryProgress::new(PASS, language, session.queries.len());
            let mut deadlines = Deadlines::default();
            let output = session.lookup(
                Targets {
                    root,
                    index: &plan.index,
                },
                language,
                FOUR,
                &mut progress,
                &mut deadlines,
                |asks| {
                    asks.iter()
                        .map(|ask| {
                            let line = src.lines().nth(ask.line as usize).unwrap();
                            if case == "refused follow-up" && (ask.line, ask.character) == (0, 3) {
                                return Err(LspError::Refused {
                                    method: "textDocument/definition".into(),
                                    code: None,
                                    message: "not available".into(),
                                });
                            }
                            let hit = if case == "undecided Self" {
                                match (ask.line, ask.character) {
                                    (2, 23) => {
                                        return Ok(vec![SymbolLocation {
                                            start_char: 5,
                                            end_char: 9,
                                            ..at(&absolute, 1)
                                        }]);
                                    }
                                    (1, 5) => true,
                                    _ => false,
                                }
                            } else if case == "import alias" {
                                match (ask.line, ask.character) {
                                    (3, 18) => {
                                        return Ok(vec![SymbolLocation {
                                            start_char: 26,
                                            end_char: 29,
                                            ..at("/root/lib.rs", 2)
                                        }]);
                                    }
                                    (2, 26) => true,
                                    _ => false,
                                }
                            } else {
                                if case == "indirect"
                                    && ask.line == 1
                                    && line[ask.character as usize..].starts_with("Room")
                                {
                                    return Ok(vec![SymbolLocation {
                                        start_char: 12,
                                        end_char: 18,
                                        ..at(&absolute, 0)
                                    }]);
                                }
                                (case == "indirect" && (ask.line, ask.character) == (0, 12))
                                    || ((ask.line != declaration || ask.character != column)
                                        && line[ask.character as usize..].starts_with(spelling))
                            };
                            Ok(if hit {
                                vec![SymbolLocation {
                                    start_char: column,
                                    end_char: column + 1,
                                    ..at(&absolute, declaration)
                                }]
                            } else {
                                Vec::new()
                            })
                        })
                        .collect()
                },
            );
            let result = fold(
                &plan,
                &HashMap::new(),
                vec![SessionOutput {
                    language: language.into(),
                    command: "test".into(),
                    install_hint: None,
                    query_bounds: None,
                    output,
                }],
                root,
                &artifact,
                Snapshot::new(1),
            )
            .unwrap();
            assert!(
                result.unresolved.is_empty(),
                "{case}: {:?}",
                result.unresolved
            );
            let name = |id: &NodeId| {
                built
                    .nodes
                    .iter()
                    .find(|n| &n.core.id == id)
                    .unwrap()
                    .core
                    .name
                    .to_string()
            };
            let links: BTreeSet<_> = result
                .edges
                .iter()
                .map(|edge| {
                    assert_eq!(edge.relation_kind.as_deref(), Some("references"), "{case}");
                    assert_eq!(
                        edge.algo_provenance.as_str(),
                        "lsp.definition.same_file@0.1.0"
                    );
                    (name(&edge.from), name(&edge.to))
                })
                .collect();
            let wanted: BTreeSet<_> = expected
                .iter()
                .map(|from| (from.to_string(), spelling.to_owned()))
                .collect();
            if links != wanted {
                failures.push((case, links, wanted));
            }
        }
        assert!(
            failures.is_empty(),
            "(case, actual, expected): {failures:?}"
        );
    }

    /// One file of 400 bytes on a single line, so a byte is its character,
    /// and a second file `src/b.rs` holding the unit `g` named at byte 3.
    ///
    /// `src/lib.rs` holds `Foo` (named at 11), `outer` (named at 103) with
    /// `inner` (named at 123) inside it, and `builds` (named at 253) inside
    /// a module that is no unit and is named at 243. Byte 5 is no name.
    fn two_files() -> ImportsPlan {
        let line = Arc::new(Document::new("x".repeat(400)));
        let units = vec![
            unit("src/lib.rs/Foo", 0, 20, 1),
            unit("src/lib.rs/outer", 100, 200, 1),
            unit("src/lib.rs/outer/inner", 120, 180, 2),
            unit("src/lib.rs/tests/builds", 250, 300, 2),
        ];
        let b_units = vec![unit("src/b.rs/g", 0, 10, 1)];
        let index = BTreeMap::from([
            (
                Utf8PathBuf::from("src/lib.rs"),
                FileIndex {
                    document: Arc::clone(&line),
                    file_id: unit("src/lib.rs", 0, 400, 0).id,
                    field_units: Vec::new(),
                    module_values: HashMap::new(),
                    units,
                },
            ),
            (
                Utf8PathBuf::from("src/b.rs"),
                FileIndex {
                    document: line,
                    file_id: unit("src/b.rs", 0, 400, 0).id,
                    units: b_units,
                    field_units: Vec::new(),
                    module_values: HashMap::new(),
                },
            ),
        ]);
        let declared = HashMap::from([
            (
                Utf8PathBuf::from("src/lib.rs"),
                HashSet::from([11, 103, 123, 243, 253]),
            ),
            (Utf8PathBuf::from("src/b.rs"), HashSet::from([3])),
        ]);
        ImportsPlan {
            plans: BTreeMap::from([(
                "rust".to_owned(),
                Plan {
                    queries: Vec::new(),
                    field_types: Vec::new(),
                    declared,
                },
            )]),
            index,
        }
    }

    fn id_of(segment: &str) -> NodeId {
        unit(segment, 0, 1, 0).id
    }

    /// A definition the server gave a use in `from`, at `character` of
    /// `path`'s line `line`.
    fn answered(from: &str, path: &str, line: u32, character: u32) -> Definition {
        Definition {
            from: id_of(from),
            from_file: id_of("src/lib.rs"),
            path: format!("/root/{path}"),
            line,
            character,
            file_only: false,
            field: false,
            path_end: None,
        }
    }

    /// Every edge `fold` makes of `found`, as (from, to, verb, provenance).
    fn folded(found: Vec<Definition>) -> BTreeSet<(NodeId, NodeId, String, String)> {
        let artifact = ArtifactRef::new("example/imports", "main").expect("artifact");
        let answers = vec![SessionOutput {
            language: "rust".to_owned(),
            command: "rust-analyzer".to_owned(),
            install_hint: None,
            query_bounds: None,
            output: Ok((found, Vec::new())),
        }];
        let edges = fold(
            &two_files(),
            &HashMap::new(),
            answers,
            Utf8Path::new("/root"),
            &artifact,
            Snapshot::new(1),
        )
        .expect("fold");
        assert!(edges.external.is_empty() && edges.unresolved.is_empty());
        edges
            .edges
            .into_iter()
            .map(|edge| {
                assert_eq!(edge.edge_family, EdgeFamily::DependsOn);
                (
                    edge.from,
                    edge.to,
                    edge.relation_kind
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    edge.algo_provenance.to_string(),
                )
            })
            .collect()
    }

    /// A use in `builds` the server places on `Foo`'s name in the same file
    /// is one `references` edge from unit to unit, under its own origin; the
    /// same answer twice is still one edge, and there is no file-to-file edge.
    #[test]
    fn a_same_file_definition_is_one_references_edge_between_units() {
        let at_foo = || answered("src/lib.rs/tests/builds", "src/lib.rs", 0, 11);
        assert_eq!(
            folded(vec![at_foo(), at_foo()]),
            BTreeSet::from([(
                id_of("src/lib.rs/tests/builds"),
                id_of("src/lib.rs/Foo"),
                "references".to_owned(),
                "lsp.definition.same_file@0.1.0".to_owned(),
            )])
        );
    }

    /// A same-file answer makes no edge when it names nothing apart from the
    /// unit that uses it.
    #[test]
    fn same_file_answers_that_name_no_other_unit_make_no_edge() {
        let cases = [
            (
                "the using unit itself",
                answered("src/lib.rs/tests/builds", "src/lib.rs", 0, 253),
            ),
            (
                "a unit holding the use",
                answered("src/lib.rs/outer/inner", "src/lib.rs", 0, 103),
            ),
            (
                "a use outside every unit",
                answered("src/lib.rs", "src/lib.rs", 0, 11),
            ),
            (
                "no declaration's name",
                answered("src/lib.rs/tests/builds", "src/lib.rs", 0, 5),
            ),
            (
                "a declaration outside every unit",
                answered("src/lib.rs/tests/builds", "src/lib.rs", 0, 243),
            ),
            (
                "a line past the file's end, placed at its end",
                answered("src/lib.rs/tests/builds", "src/lib.rs", 3, 0),
            ),
        ];
        for (case, definition) in cases {
            assert_eq!(folded(vec![definition]), BTreeSet::new(), "{case}");
        }
    }

    /// A same-file answer on a split unit's name reaches every piece of it. A
    /// later piece naming its own unit reaches the head only, the piece that
    /// holds the name; the head naming it is no edge; and a unit nested in a
    /// piece reaches every piece but the one holding it.
    #[test]
    fn a_same_file_answer_on_a_split_unit_reaches_its_pieces_but_never_its_container() {
        let mut units = vec![
            unit("lib.rs/wide_0", 0, 100, 1),
            unit("lib.rs/wide_1", 100, 200, 1),
            unit("lib.rs/wide_2", 200, 300, 1),
            unit("lib.rs/wide/inner", 220, 260, 2),
            unit("lib.rs/other", 300, 400, 1),
        ];
        units[0].named = true;
        units[3].named = true;
        units[4].named = true;
        let file = FileIndex {
            document: Arc::new(Document::new("x".repeat(400))),
            file_id: id_of("lib.rs"),
            field_units: Vec::new(),
            module_values: HashMap::new(),
            units,
        };
        let declared = HashSet::from([3]);
        let ids = |names: &[&str]| names.iter().copied().map(id_of).collect::<Vec<_>>();
        for (case, from, expected) in [
            (
                "another unit",
                "lib.rs/other",
                ids(&["lib.rs/wide_0", "lib.rs/wide_1", "lib.rs/wide_2"]),
            ),
            ("a later piece", "lib.rs/wide_1", ids(&["lib.rs/wide_0"])),
            ("the head", "lib.rs/wide_0", Vec::new()),
            (
                "a unit nested in a later piece",
                "lib.rs/wide/inner",
                ids(&["lib.rs/wide_0", "lib.rs/wide_1"]),
            ),
        ] {
            assert_eq!(
                same_file_target(&file, &file.units, Some(&declared), &id_of(from), 3),
                expected,
                "{case}"
            );
        }
    }

    #[tokio::test]
    async fn a_module_location_does_not_name_the_first_function_in_the_file() {
        let src =
            "pub mod wide;\npub fn caller() { wide::wide(); }\npub fn reader() { wide::OTHER; }\n";
        let (_dir, documents, built) = symbols::built_one("lib.rs", src).await;
        let (_, facts) = crate::parser::FileParser::new()
            .parse_with_facts(Utf8Path::new("lib.rs"), src.as_bytes(), |_| None)
            .unwrap();
        let artifact = ArtifactRef::new("example/symbols", "main").unwrap();
        let mut plan = plan(
            &HashSet::from(["rust".to_owned()]),
            &crate::testing::shipped_embedding_units(),
            &documents,
            &built.name_starts.iter().cloned().collect(),
            &[facts.unwrap()],
            &artifact,
            &built.nodes,
            &ContainmentDepth::of(&built.edges),
        )
        .unwrap();
        let caller = built
            .nodes
            .iter()
            .find(|n| n.core.name == "caller")
            .unwrap();
        let file = id_of("wide.rs");
        plan.index.insert(
            "wide.rs".into(),
            FileIndex {
                document: Arc::new(Document::new("pub fn unrelated() {}".into())),
                file_id: file.clone(),
                units: vec![unit("wide.rs/unrelated", 0, 21, 1)],
                field_units: Vec::new(),
                module_values: HashMap::new(),
            },
        );
        let root = Utf8Path::new("/root");
        let session = &plan.plans["rust"];
        let output = session.lookup(
            Targets {
                root,
                index: &plan.index,
            },
            "rust",
            FOUR,
            &mut symbols::QueryProgress::new(PASS, "rust", session.queries.len()),
            &mut Deadlines::default(),
            |asks| {
                asks.iter()
                    .map(|ask| {
                        Ok(match (ask.line, ask.character) {
                            (1, 18) => vec![SymbolLocation {
                                start_char: 8,
                                end_char: 12,
                                ..at("/root/lib.rs", 0)
                            }],
                            (0, 8) => vec![SymbolLocation {
                                end_char: 0,
                                ..at("/root/wide.rs", 0)
                            }],
                            _ => vec![],
                        })
                    })
                    .collect()
            },
        );
        let resolved = HashMap::from([(
            Utf8PathBuf::from("lib.rs"),
            HashSet::from([src.find("wide()").unwrap() as u64]),
        )]);
        let edges = fold(
            &plan,
            &resolved,
            vec![SessionOutput {
                language: "rust".into(),
                command: "test".into(),
                install_hint: None,
                query_bounds: None,
                output,
            }],
            root,
            &artifact,
            Snapshot::new(1),
        )
        .unwrap()
        .edges;
        let reader = built
            .nodes
            .iter()
            .find(|n| n.core.name == "reader")
            .unwrap();
        assert!(
            edges
                .iter()
                .any(|e| e.from == reader.core.id && e.to == file)
        );
        assert!(!edges.iter().any(|e| e.from == caller.core.id), "{edges:?}");
    }

    /// An answer in another file is still an `imports` edge from file to file
    /// and from unit to unit, beside the same-file edges.
    #[test]
    fn an_answer_in_another_file_is_unchanged_by_same_file_edges() {
        let imports = |from: &str, to: &str| {
            (
                id_of(from),
                id_of(to),
                "imports".to_owned(),
                LSP_IMPORTS_PROVENANCE.to_owned(),
            )
        };
        assert_eq!(
            folded(vec![answered("src/lib.rs/outer/inner", "src/b.rs", 0, 3)]),
            BTreeSet::from([
                imports("src/lib.rs", "src/b.rs"),
                imports("src/lib.rs/outer/inner", "src/b.rs/g"),
            ])
        );
    }
}
