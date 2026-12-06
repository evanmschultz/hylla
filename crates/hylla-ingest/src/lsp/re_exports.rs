//! `re-exports` edges from each language server's go-to-definition at the
//! names a re-exporting statement forwards.
//!
//! Which statements re-export, and which names inside them are asked about, is
//! the language's DECLARED rule ([`hylla_model::ReExportRule`]), read off the
//! parse ([`crate::parser::ReExportSite`]). Where each name is defined is the
//! server's answer. The edge runs from the innermost declaration holding the
//! statement — usually the file — to that definition, and it is a DEPENDENCY
//! edge: a barrel or `__init__` is summarised only once what it exposes carries
//! a summary, and that summary is part of its grounding.
//!
//! Only the names a statement EXPOSES are asked about — a path's last segment,
//! an alias, a list's items — never a module the path passes through, which
//! would make a module depend on its own parent. The rule decides which names
//! those are, so every answer is kept.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;

use bage::lsp::{Client, LspError, SymbolLocation};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, RE_EXPORTS_VERB, Scope, Snapshot,
    SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::EmbeddingUnits;
use crate::lsp::calls::ServerNotReady;
use crate::lsp::documents::{Document, Documents};
use crate::lsp::ready::{PassFailure, ReadyGates};
use crate::lsp::session::{SessionOutput, SessionScope};
use crate::lsp::symbols::{
    self, Ask, ByLanguage, ContainmentDepth, OnRefusal, Symbol, SymbolError,
};
use crate::parser::FileFacts;
use crate::report::{ReExportGap, ReExportGapReason};

/// Provenance of every edge this pass builds: the server's go-to-definition.
pub const LSP_RE_EXPORTS_PROVENANCE: &str = "lsp.definition@0.1.0";

/// The pass's name in its progress lines and failures.
const PASS: &str = "re-exports";

/// The re-export pass could not build its edges.
#[derive(Debug, Error)]
pub enum ReExportError {
    /// Missing toolchains cannot be repaired by a longer deadline.
    #[error(transparent)]
    MissingExecutable(Box<crate::lsp::session::MissingServerExecutable>),
    /// The declarations answers resolve onto could not be gathered.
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
    /// A position, or a byte, is on a line bage could not read as UTF-8 text.
    /// A position past the end of the file is no error: bage clamps it to the
    /// end. For a byte that could not be placed, `line` and
    /// `character` are 0 and `cause` names the byte.
    #[error(
        "`{language}` position {path}:{line}:{character} is on a line that is not UTF-8 text: {cause}"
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
pub struct ReExportEdges {
    /// One `re-exports` edge per distinct (re-exporter, exposed) pair.
    pub edges: Vec<Edge>,
    /// Every exposed name, and every statement with none, left with no edge,
    /// and why.
    pub gaps: Vec<ReExportGap>,
    /// Root-relative paths of definitions the server placed outside the
    /// ingested tree, with how many answers reached each.
    pub external: BTreeMap<String, usize>,
}

/// One re-exporting statement, resolved to its holder, with each declared
/// name inside it.
#[derive(Debug, Clone)]
struct Site {
    from: NodeId,
    path: Utf8PathBuf,
    document: Arc<Document>,
    span: (u64, u64),
    names: Vec<Name>,
}

/// One exposed name: where to ask, and what a gap calls it.
#[derive(Debug, Clone)]
struct Name {
    line: u32,
    character: u32,
    text: String,
}

/// One language's work.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    sites: Vec<Site>,
}

impl Plan {
    /// The sites in files `scope` answers for, in the same order.
    fn within(&self, scope: &SessionScope) -> Self {
        Self {
            sites: self
                .sites
                .iter()
                .filter(|s| scope.serves(&s.path))
                .cloned()
                .collect(),
        }
    }
}

/// What the pass asks each served language, the declarations its answers
/// resolve onto, and the gaps planning already found. Built without a server.
#[cfg_attr(test, derive(Default))]
pub(crate) struct ReExportsPlan {
    declared: ByLanguage,
    /// Root-relative path of every file of the candidate: an answer elsewhere
    /// is external.
    files: HashSet<String>,
    plans: BTreeMap<String, Plan>,
    /// Statements with no name to place.
    gaps: Vec<ReExportGap>,
}

/// Plans the pass: every name a re-exporting statement of a `served`
/// language exposes, at its own position.
///
/// # Errors
/// [`ReExportError`] when the declarations cannot be gathered or a position
/// is on a line that is not UTF-8 text.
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
) -> Result<ReExportsPlan, ReExportError> {
    let mut declared = symbols::collect(
        served,
        units,
        documents,
        names,
        nodes,
        depth,
        EmbeddingUnits::is_named_declaration as symbols::Select,
        EmbeddingUnits::is_named_declaration as symbols::Select,
    )?;
    for symbols in declared.values_mut() {
        for (_, file_symbols) in symbols.files.values_mut() {
            file_symbols.sort_by_key(|s| (s.start, std::cmp::Reverse(s.end)));
        }
    }
    let files: HashSet<String> = nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == hylla_model::node::SOURCE_FILE_KIND)
        .map(|n| n.core.name.to_string())
        .collect();

    let mut plans: BTreeMap<String, Plan> = BTreeMap::new();
    let mut gaps = Vec::new();
    for file in facts.iter().filter(|f| !f.re_exports.is_empty()) {
        let path = &file.linkage.file_path;
        let language = file.linkage.lang.name();
        if !served.contains(language) || !files.contains(path.as_str()) {
            continue;
        }
        let document = documents.get(path)?;
        let file_id = crate::builder::code::file_node_id(artifact, path.as_str());
        let held = declared
            .get(language)
            .and_then(|d| d.files.get(path))
            .map_or(&[][..], |(_, s)| s.as_slice());
        let plan = plans.entry(language.to_owned()).or_default();
        for site in &file.re_exports {
            let from = symbols::innermost(held, site.start_byte as u64)
                .map_or_else(|| file_id.clone(), |s| s.id.clone());
            if site.names.is_empty() {
                let (line, _) = position(language, path, &document, site.start_byte)?;
                gaps.push(gap(
                    &from,
                    path,
                    line,
                    None,
                    ReExportGapReason::NoNameToPlace,
                ));
                continue;
            }
            let names = site
                .names
                .iter()
                .map(|span| {
                    let (line, character) = position(language, path, &document, span.start)?;
                    Ok(Name {
                        line,
                        character,
                        text: document
                            .text()
                            .get(span.clone())
                            .unwrap_or_default()
                            .to_owned(),
                    })
                })
                .collect::<Result<Vec<_>, ReExportError>>()?;
            plan.sites.push(Site {
                from,
                path: path.clone(),
                document: Arc::clone(&document),
                span: (site.start_byte as u64, site.end_byte as u64),
                names,
            });
        }
    }

    Ok(ReExportsPlan {
        declared,
        files,
        plans,
        gaps,
    })
}

/// What one session answered: the sites it was asked about, which travel with
/// their answers because a language may be split across project sessions, and
/// per site one answer list per name.
pub(crate) type Asked = (Plan, Vec<Vec<Vec<SymbolLocation>>>);

impl ReExportsPlan {
    /// One session's share of the pass, on the blocking pool: its gate, then
    /// every planned name in the files it answers for.
    pub(crate) fn ask_session(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        root: &Utf8Path,
        ready: &ReadyGates,
        in_flight: NonZeroUsize,
    ) -> Result<Asked, PassFailure> {
        let Some(plan) = self.plans.get(scope.language()) else {
            return Ok((Plan::default(), Vec::new()));
        };
        let plan = plan.within(scope);
        definitions(client, root, scope, &plan, ready, in_flight).map(|found| (plan, found))
    }
}

/// Turns the sessions' answers into the pass's edges and gaps. Asks nothing:
/// the first failed session, in the order given, fails the pass.
///
/// # Errors
/// [`ReExportError`] naming the server that failed, or a position on a line
/// that is not UTF-8 text.
pub(crate) fn fold(
    plan: &ReExportsPlan,
    answers: Vec<SessionOutput<Result<Asked, PassFailure>>>,
    root: &Utf8Path,
    documents: &Documents,
    artifact: &ArtifactRef,
    version: Snapshot,
) -> Result<ReExportEdges, ReExportError> {
    let ReExportsPlan {
        declared,
        files,
        gaps,
        ..
    } = plan;
    let mut gaps = gaps.clone();
    let mut pairs: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut external: BTreeMap<String, usize> = BTreeMap::new();
    for answer in answers {
        let (plan, answered) = answer.output.map_err(|e| {
            if let Some(missing) = e.missing_executable(
                &answer.language,
                &answer.command,
                answer.install_hint.as_deref(),
            ) {
                return ReExportError::MissingExecutable(missing);
            }
            e.not_ready(
                &answer.language,
                &answer.command,
                root,
                answer.query_bounds.is_some(),
            )
            .map_or_else(
                || ReExportError::Query {
                    language: answer.language.clone(),
                    command: answer.command.clone(),
                    cause: e.to_string(),
                },
                ReExportError::NotReady,
            )
        })?;
        let held = declared.get(&answer.language);
        for (site, per_name) in plan.sites.iter().zip(&answered) {
            for (name, locations) in site.names.iter().zip(per_name) {
                let (mut placed, mut itself) = (false, false);
                for at in locations {
                    let Some(path) = Utf8Path::new(&at.path)
                        .strip_prefix(root)
                        .ok()
                        .filter(|rel| files.contains(rel.as_str()))
                        .map(Utf8Path::to_owned)
                    else {
                        *external.entry(at.path.clone()).or_default() += 1;
                        placed = true;
                        continue;
                    };
                    let document = documents.get(&path)?;
                    let start = offset(
                        &answer.language,
                        &path,
                        &document,
                        at.start_line,
                        at.start_char,
                    )?;
                    let end = offset(&answer.language, &path, &document, at.end_line, at.end_char)?;
                    // The statement itself is where a server puts a name it
                    // cannot follow; the same file elsewhere is a real target.
                    if path == site.path && site.span.0 <= start && end <= site.span.1 {
                        continue;
                    }
                    let file_symbols = held
                        .and_then(|d| d.files.get(&path))
                        .map_or(&[][..], |(_, s)| s.as_slice());
                    let to = resolve(artifact, &path, document.text(), file_symbols, start, end);
                    let at = (path == site.path).then_some(site.span.0);
                    let Some(to) = targets(file_symbols, to, &site.from, at) else {
                        itself = true;
                        continue;
                    };
                    placed = true;
                    pairs.extend(to.into_iter().map(|to| (site.from.clone(), to)));
                }
                if !placed {
                    let reason = if itself {
                        ReExportGapReason::ReExportsItself
                    } else {
                        ReExportGapReason::ServerPlacedNowhere
                    };
                    gaps.push(gap(
                        &site.from,
                        &site.path,
                        name.line,
                        Some(&name.text),
                        reason,
                    ));
                }
            }
        }
    }

    gaps.sort_by(|a, b| {
        (&a.path, a.line, &a.node_id, &a.name).cmp(&(&b.path, b.line, &b.node_id, &b.name))
    });
    let scope = Scope::Artifact(artifact.clone());
    Ok(ReExportEdges {
        edges: pairs
            .into_iter()
            .map(|(from, to)| re_exports_edge(from, to, &scope, version))
            .collect(),
        gaps,
        external,
    })
}

/// Runs on the blocking pool: gate, then every name's definition, up to
/// `in_flight` at once; per site, one answer list per name, in plan order.
fn definitions(
    client: &mut Client,
    root: &Utf8Path,
    scope: &SessionScope,
    plan: &Plan,
    ready: &ReadyGates,
    in_flight: NonZeroUsize,
) -> Result<Vec<Vec<Vec<SymbolLocation>>>, PassFailure> {
    if plan.sites.iter().all(|site| site.names.is_empty()) {
        return Ok(Vec::new());
    }
    // Never a re-exported name as the fallback: it sits in a `use`, and a
    // server answers nothing there for a package it cannot find, however
    // loaded it is. A scope declaring anything has a planned gate.
    ready.wait(scope, client, root, None)?;
    let asks = asks(&plan.sites);
    let mut progress = symbols::QueryProgress::new(PASS, scope.label(), asks.len());
    answers(&plan.sites, &asks, in_flight, &mut progress, |chunk| {
        symbols::definition_many(client, root, chunk, in_flight)
    })
}

/// Every name of every site, flattened in site and name order.
fn asks(sites: &[Site]) -> Vec<Ask<'_>> {
    sites
        .iter()
        .flat_map(|site| {
            site.names.iter().map(|name| Ask {
                path: &site.path,
                text: site.document.text(),
                line: name.line,
                character: name.character,
            })
        })
        .collect()
}

/// Asks about every name through `send`, in chunks, and regroups the answers
/// per site, one list per name.
///
/// A ready server's refusal here fails the pass, named: rust-analyzer answers
/// an exposed name it cannot place empty (a gap), and no shipped language
/// whose server refuses declares re-exports, so a refusal means the position
/// asked at is wrong, not the code.
fn answers<T>(
    sites: &[Site],
    asks: &[Ask<'_>],
    in_flight: NonZeroUsize,
    progress: &mut symbols::QueryProgress<'_>,
    send: impl FnMut(&[Ask<'_>]) -> Vec<Result<Vec<T>, LspError>>,
) -> Result<Vec<Vec<Vec<T>>>, PassFailure> {
    let found = symbols::ask_in_chunks(PASS, asks, in_flight, OnRefusal::Fail, progress, send)?;
    Ok(regroup(sites, found))
}

/// Splits answers given in the order of [`asks`] back into one list per site,
/// each holding one answer per name of that site.
fn regroup<T>(sites: &[Site], flat: Vec<T>) -> Vec<Vec<T>> {
    let mut flat = flat.into_iter();
    sites
        .iter()
        .map(|site| flat.by_ref().take(site.names.len()).collect())
        .collect()
}

/// The node an answer names: the file when the range covers the file or is
/// empty at its start — how servers answer a module specifier — else the
/// function expression whose binding stands at the range's start
/// (`export const f = () => …`), else the innermost declaration holding it.
fn resolve(
    artifact: &ArtifactRef,
    path: &Utf8Path,
    text: &str,
    file_symbols: &[Symbol],
    start: u64,
    end: u64,
) -> NodeId {
    let whole = || crate::builder::code::file_node_id(artifact, path.as_str());
    let names_the_file = start == 0 && (end == 0 || end >= text.trim_end().len() as u64);
    if names_the_file {
        return whole();
    }
    symbols::bound_at(file_symbols, start)
        .or_else(|| symbols::innermost(file_symbols, start))
        .map_or_else(whole, |s| s.id.clone())
}

/// What a re-export in `from` binds to when its name resolves to `to`:
/// every piece of a split unit, less the one holding the site `at` (a byte
/// of `from` in the same file). `None` when `to` is `from` itself.
fn targets(
    file_symbols: &[Symbol],
    to: NodeId,
    from: &NodeId,
    at: Option<u64>,
) -> Option<Vec<NodeId>> {
    if &to == from {
        return None;
    }
    let pieces = symbols::pieces_of(file_symbols, &to, symbols::piece_span);
    // A later piece naming its own unit depends on the piece the name stands
    // on, so that piece is re-summarised when the named one changes.
    if pieces.contains(from) {
        return Some(vec![to]);
    }
    Some(symbols::outside(
        pieces,
        file_symbols,
        at,
        symbols::piece_span,
    ))
}

fn position(
    language: &str,
    path: &Utf8Path,
    document: &Document,
    byte: usize,
) -> Result<(u32, u32), ReExportError> {
    document
        .position_at(byte)
        .map_err(|e| ReExportError::Position {
            language: language.to_owned(),
            path: path.to_owned(),
            line: 0,
            character: 0,
            cause: format!("byte {byte}: {e}"),
        })
}

fn offset(
    language: &str,
    path: &Utf8Path,
    document: &Document,
    line: u32,
    character: u32,
) -> Result<u64, ReExportError> {
    document
        .byte_offset(line, character)
        .map(|b| b as u64)
        .map_err(|e| ReExportError::Position {
            language: language.to_owned(),
            path: path.to_owned(),
            line,
            character,
            cause: e.to_string(),
        })
}

fn gap(
    from: &NodeId,
    path: &Utf8Path,
    line: u32,
    name: Option<&str>,
    reason: ReExportGapReason,
) -> ReExportGap {
    ReExportGap {
        node_id: from.to_string(),
        path: path.to_string(),
        line: line + 1,
        name: name.map(str::to_owned),
        reason,
    }
}

pub(crate) fn re_exports_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
    Edge {
        from,
        to,
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(RE_EXPORTS_VERB.into()),
        scope: scope.clone(),
        algo_provenance: LSP_RE_EXPORTS_PROVENANCE.into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(version),
        // A span places a piece inside the bytes it tiles; forwarding a name
        // is not containment.
        span: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/re-exports", "main").expect("artifact")
    }

    fn id(segment: &str) -> NodeId {
        hylla_model::NodeIdBuilder::new(&artifact())
            .segment(segment)
            .build()
    }

    /// A re-export of a split unit reaches every piece of it. A later piece
    /// re-exporting its own unit reaches the head only, the piece its name
    /// stands on; the head re-exporting it re-exports itself; and a unit nested
    /// in a piece reaches every piece but the one holding it.
    #[test]
    fn a_re_export_of_a_split_unit_reaches_its_pieces_but_never_its_container() {
        let symbol = |name: &str, start, end, depth, named: bool| Symbol {
            id: id(name),
            start,
            end,
            name_at: named.then_some(start + 1),
            binding: None,
            depth,
            queryable: true,
        };
        let file_symbols = [
            symbol("wide_0", 0, 100, 1, true),
            symbol("wide_1", 100, 200, 1, false),
            symbol("wide_2", 200, 300, 1, false),
            symbol("inner", 220, 260, 2, true),
        ];
        let ids = |names: &[&str]| names.iter().copied().map(id).collect::<Vec<_>>();
        for (case, from, at, expected) in [
            (
                "a site in another file",
                "other",
                None,
                Some(ids(&["wide_0", "wide_1", "wide_2"])),
            ),
            ("a later piece", "wide_1", Some(150), Some(ids(&["wide_0"]))),
            ("the head", "wide_0", Some(50), None),
            (
                "a unit nested in a later piece",
                "inner",
                Some(230),
                Some(ids(&["wide_0", "wide_1"])),
            ),
        ] {
            assert_eq!(
                targets(&file_symbols, id("wide_0"), &id(from), at),
                expected,
                "{case}"
            );
        }
    }

    /// A module specifier's answer — the whole file, or an empty range at its
    /// start — names the file, never the first declaration in it.
    #[test]
    fn a_module_answer_names_the_file_not_its_first_declaration() {
        let text = "def first():\n    pass\n";
        let first = Symbol {
            id: id("first"),
            start: 0,
            end: text.trim_end().len() as u64,
            name_at: Some(4),
            binding: None,
            depth: 1,
            queryable: true,
        };
        let path = Utf8Path::new("pkg/m.py");
        let file = crate::builder::code::file_node_id(&artifact(), path.as_str());
        let symbols = [first.clone()];
        assert_eq!(resolve(&artifact(), path, text, &symbols, 0, 0), file);
        assert_eq!(
            resolve(&artifact(), path, text, &symbols, 0, text.len() as u64),
            file
        );
        assert_eq!(
            resolve(&artifact(), path, text, &symbols, 4, 9),
            first.id,
            "a range on the name is the declaration"
        );
    }

    /// Sites of the given name counts, each in its own file; name `n` of the
    /// whole plan sits on line `n`.
    fn sites(counts: &[usize]) -> Vec<Site> {
        let document = Arc::new(Document::new("x\n".repeat(16)));
        let mut line = 0;
        counts
            .iter()
            .enumerate()
            .map(|(s, &count)| Site {
                from: id(&format!("site{s}")),
                path: format!("src/s{s}.rs").into(),
                document: Arc::clone(&document),
                span: (0, 1),
                names: (0..count)
                    .map(|_| {
                        line += 1;
                        Name {
                            line: line - 1,
                            character: 4,
                            text: format!("n{}", line - 1),
                        }
                    })
                    .collect(),
            })
            .collect()
    }

    const FOUR: NonZeroUsize = NonZeroUsize::new(4).unwrap();

    /// One answer per ask: its file and line.
    type Echoed = Vec<Result<Vec<(String, u32)>, LspError>>;

    /// Answers each ask with its own file and line, and records each line sent.
    fn echo(sent: &mut Vec<u32>) -> impl FnMut(&[Ask<'_>]) -> Echoed + '_ {
        move |chunk| {
            chunk
                .iter()
                .map(|ask| {
                    sent.push(ask.line);
                    Ok(vec![(ask.path.to_string(), ask.line)])
                })
                .collect()
        }
    }

    /// Sites times names are asked flat, across chunk edges, and each answer
    /// comes back to its own site and name.
    #[test]
    fn the_flatten_and_regroup_keep_site_and_name_order() {
        let sites = sites(&[2, 1, 3]);
        let asks = asks(&sites);
        assert_eq!(
            asks.iter()
                .map(|a| (a.path.as_str(), a.line))
                .collect::<Vec<_>>(),
            [
                ("src/s0.rs", 0),
                ("src/s0.rs", 1),
                ("src/s1.rs", 2),
                ("src/s2.rs", 3),
                ("src/s2.rs", 4),
                ("src/s2.rs", 5),
            ]
        );
        let mut sent = Vec::new();
        let mut progress = symbols::QueryProgress::new(PASS, "rust", asks.len());
        let found = answers(&sites, &asks, FOUR, &mut progress, echo(&mut sent))
            .expect("every ask answered");
        assert_eq!(found.len(), sites.len());
        for (site, per_name) in sites.iter().zip(&found) {
            assert_eq!(per_name.len(), site.names.len());
            for (name, answer) in site.names.iter().zip(per_name) {
                assert_eq!(answer, &[(site.path.to_string(), name.line)]);
            }
        }
        assert_eq!(sent, (0..6).collect::<Vec<_>>());
    }

    /// A refusal at the sixth name fails the pass naming that name's site and
    /// line, and no name of the chunk after it is asked.
    #[test]
    fn a_refusal_stops_the_pass_before_the_next_chunk() {
        let sites = sites(&[4, 3, 3]);
        let asks = asks(&sites);
        let mut sent = Vec::new();
        let mut progress = symbols::QueryProgress::new(PASS, "rust", asks.len());
        let failure = answers(&sites, &asks, FOUR, &mut progress, |chunk| {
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
                        Ok(vec![ask.line])
                    }
                })
                .collect()
        })
        .expect_err("the refusal fails the pass");
        match &failure {
            PassFailure::Refused {
                pass, path, line, ..
            } => {
                assert_eq!((*pass, path.as_str(), *line), (PASS, "src/s1.rs", 5));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(
            sent,
            (0..8).collect::<Vec<_>>(),
            "chunk three is never sent"
        );
    }

    #[test]
    fn a_gap_reports_a_one_based_line() {
        let g = gap(
            &id("src/lib.rs"),
            Utf8Path::new("src/lib.rs"),
            0,
            None,
            ReExportGapReason::NoNameToPlace,
        );
        assert_eq!(g.line, 1);
        assert_eq!(g.path, "src/lib.rs");
    }

    #[test]
    fn the_edge_is_a_dependency_the_frontier_waits_on() {
        let edge = re_exports_edge(
            id("src/lib.rs"),
            id("B"),
            &Scope::Artifact(artifact()),
            Snapshot::committed(1).expect("committed"),
        );
        assert!(edge.is_dependency_ordering(), "{edge:?}");
        assert_eq!(edge.relation_kind.as_deref(), Some("re-exports"));
    }

    /// A definition at a function's binding (`export const panel = () => …`)
    /// names that function, which spells no name inside its own bytes, never
    /// the file around it.
    #[tokio::test]
    async fn a_definition_at_a_binding_names_the_bound_function() {
        let src = "export const panel = () => 1;\n";
        let (_dir, documents, built) = symbols::built_one("a.ts", src).await;
        let names: HashMap<NodeId, u64> = built.name_starts.iter().cloned().collect();
        let declared = symbols::collect(
            &HashSet::from(["typescript".to_owned()]),
            &crate::testing::shipped_embedding_units(),
            &documents,
            &names,
            &built.nodes,
            &ContainmentDepth::of(&built.edges),
            EmbeddingUnits::is_named_declaration as symbols::Select,
            EmbeddingUnits::is_named_declaration as symbols::Select,
        )
        .expect("collect");
        let path = Utf8Path::new("a.ts");
        let file_symbols = &declared["typescript"].files[path].1;
        let arrow = built
            .nodes
            .iter()
            .find(|n| n.core.kind.as_str() == "code.arrow_function")
            .expect("the arrow is a node");
        let at = src.find("panel").expect("name") as u64;
        assert_eq!(
            resolve(&artifact(), path, src, file_symbols, at, at + 5),
            arrow.core.id
        );
    }
}
