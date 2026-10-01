//! `calls` edges from each language server's call hierarchy.
//!
//! Every unit of a served language whose kind the language declares a
//! call-hierarchy kind is asked for its outgoing calls;
//! each callee the server names is attached to the innermost declared unit
//! whose span holds the callee's name. A callee outside every unit of the
//! graph — the standard library, an uningested dependency — gets no node and
//! no edge: it is not in the graph, so nothing is fabricated to stand in for it.
//! It is recorded on the calling unit instead, so the edge can be made once
//! the callee is ingested.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use bage::lsp::{Client, LspError, SymbolLocation, byte_offset};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, ExternalCall, Node, NodeId, Scope, Snapshot,
    SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::EmbeddingUnits;
use crate::lsp::ready::{self, ServerNotLoaded};
use crate::lsp::session::LspSessions;
use crate::lsp::symbols::{self, ContainmentDepth, Plan, SymbolError};
use crate::source::SourceTree;

pub use crate::lsp::symbols::first_import_uses;

/// Provenance of every edge this pass builds.
pub const LSP_CALLS_PROVENANCE: &str = "lsp.call_hierarchy@0.1.0";

/// What [`CallEdgeError::TimedOut`] says: which server, about which file, and
/// which declared bound expired.
#[derive(Debug, Error)]
#[error(
    "`{language}` server `{command}` did not answer {request} for {path} within the declared \
     {bound} = {} ms. This is a time limit on this system, not a defect in the ingested code, \
     and nothing was published: retry when the machine is less loaded, or declare a longer \
     {bound}. Last seen: {cause}",
    after.as_millis()
)]
pub struct ServerTimedOut {
    /// Parser language name.
    pub language: String,
    /// Executable as declared.
    pub command: String,
    /// Root-relative file the unanswered request was about.
    pub path: Utf8PathBuf,
    /// What was asked: the request method.
    pub request: String,
    /// The declared session bound that expired, by its settings name.
    pub bound: &'static str,
    /// The declared value of `bound`.
    pub after: Duration,
    /// bage's refusal, verbatim.
    pub cause: String,
}

/// The call pass could not build its edges.
#[derive(Debug, Error)]
pub enum CallEdgeError {
    /// The units to query could not be gathered.
    #[error(transparent)]
    Symbols(#[from] SymbolError),
    /// A served language holds units but declares no kind its call hierarchy
    /// is asked about, so every call edge of it would be dropped unasked.
    #[error(
        "`{language}` has a language server but declares no call-hierarchy unit kind: declare which unit kinds are callables"
    )]
    NoCallHierarchyKinds {
        /// Parser language name.
        language: String,
    },
    /// A server never loaded the project: it reported a failed load, or never
    /// became ready.
    #[error(transparent)]
    NotLoaded(Box<ServerNotLoaded>),
    /// A loaded server did not answer a request within a declared time bound.
    ///
    /// Its own variant because the remedy differs from every other refusal: the
    /// ingested code is not at fault, and waiting longer or on a quieter
    /// machine can succeed. Read as an empty answer it would publish a graph
    /// with no `calls` edges, which nothing downstream could tell from code
    /// that calls nothing.
    #[error(transparent)]
    TimedOut(Box<ServerTimedOut>),
    /// A server refused or failed a call-hierarchy query for a reason other
    /// than time.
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

/// One outgoing call as the server reported it: the caller unit queried, where
/// the call appears in that unit's own file, and the callee's name,
/// description and name position.
struct Callee {
    from: NodeId,
    /// Root-relative file of the queried unit, and the call's byte offset in
    /// it. `None` when the server named no site inside that file, which is the
    /// only case the queried unit itself has to answer for the call.
    from_path: Utf8PathBuf,
    site: Option<u64>,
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
    depth: &ContainmentDepth,
) -> Result<CallEdges, CallEdgeError> {
    let served: HashSet<String> = sessions.languages().map(str::to_owned).collect();
    // Every unit resolves an answer; only a declared callable is asked. A type
    // is a unit too, and gopls refuses it outright ("X is not a function")
    // rather than answering it empty.
    let mut by_language = symbols::collect(
        &served,
        units,
        source,
        nodes,
        depth,
        EmbeddingUnits::is_unit as symbols::Select,
        EmbeddingUnits::asks_call_hierarchy as symbols::Select,
    )?;
    if let Some(language) = by_language
        .keys()
        .find(|language| !units.declares_call_hierarchy(language))
    {
        return Err(CallEdgeError::NoCallHierarchyKinds {
            language: language.clone(),
        });
    }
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
    let mut record_external = |from: &NodeId, callee: &Callee| {
        external
            .entry(from.clone())
            .or_default()
            .insert(callee.external(root));
    };
    for answer in answers {
        if let Err(failed) = &answer.output
            && let Some(not_loaded) =
                ready::not_loaded(artifact, root, &answer.asked(), &failed.source)
        {
            return Err(CallEdgeError::NotLoaded(not_loaded));
        }
        let callees = answer
            .output
            .map_err(|failed| refusal(&answer.language, &answer.command, failed))?;
        let Some(units) = by_language.get(&answer.language) else {
            callees
                .iter()
                .for_each(|callee| record_external(&callee.from, callee));
            continue;
        };
        for callee in callees {
            let from = calling_unit(&callee, units);
            let Some((path, (text, file_units))) = Utf8Path::new(&callee.path)
                .strip_prefix(root)
                .ok()
                .and_then(|rel| units.files.get_key_value(rel))
            else {
                record_external(&from, &callee);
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
                record_external(&from, &callee);
                continue;
            };
            // Only a TRUE self-loop is recursion, so this is judged against the
            // unit the call is ATTRIBUTED to. A later piece calling its own
            // head is a real dependency: without the edge that piece computes
            // dependency level 0 and is never re-summarised when the head
            // changes (DL-348 items 2, 3).
            if target.id != from {
                pairs.insert((from, target.id.clone()));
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

/// A server failure and the root-relative file being asked about when it
/// happened. bage's time-bound errors name a request method but not always a
/// file, and a refusal a user can act on names both.
struct Failed {
    path: Utf8PathBuf,
    source: Box<LspError>,
}

/// Binds a file to whatever its request fails with.
fn about(path: &Utf8Path) -> impl Fn(LspError) -> Failed + '_ {
    move |source| Failed {
        path: path.to_owned(),
        source: Box::new(source),
    }
}

/// The typed refusal for a loaded server's failure: an expired declared bound
/// is told apart from every other cause, because only it is cured by time.
fn refusal(language: &str, command: &str, failed: Failed) -> CallEdgeError {
    let cause = failed.source.to_string();
    let expired = match *failed.source {
        // A single unanswered call is retried by bage and only ever surfaces
        // as this deadline.
        LspError::QueryDeadline { method, after, .. } => {
            Some((format!("`{method}`"), "query_deadline_ms", after))
        }
        _ => None,
    };
    match expired {
        Some((request, bound, after)) => CallEdgeError::TimedOut(Box::new(ServerTimedOut {
            language: language.to_owned(),
            command: command.to_owned(),
            path: failed.path,
            request,
            bound,
            after,
            cause,
        })),
        None => CallEdgeError::Query {
            language: language.to_owned(),
            command: command.to_owned(),
            cause,
        },
    }
}

/// Runs on the blocking pool: gate, then every query of one language.
fn outgoing(
    client: &mut Client,
    root: &Utf8Path,
    language: &str,
    plan: &Plan,
    texts: &BTreeMap<(String, Utf8PathBuf), String>,
) -> Result<Vec<Callee>, Failed> {
    let text = |path: &Utf8Path| {
        texts
            .get(&(language.to_owned(), path.to_owned()))
            .map(String::as_str)
            .expect("every query's file text is held")
    };
    let Some(probe) = symbols::readiness_probe(plan) else {
        return Ok(Vec::new());
    };
    client
        .await_ready(
            root.join(&probe.path).as_str(),
            text(&probe.path),
            probe.line,
            probe.character,
        )
        .map_err(about(&probe.path))?;
    let mut callees = Vec::new();
    let mut progress = symbols::QueryProgress::new("calls", language, plan.queries.len());
    for query in &plan.queries {
        progress.tick();
        let failed = about(&query.path);
        let targets = client
            .prepare_call_hierarchy(
                root.join(&query.path).as_str(),
                text(&query.path),
                query.line,
                query.character,
            )
            .map_err(&failed)?;
        let caller = text(&query.path).as_bytes();
        for target in targets {
            if !declares(query, root, caller, &target.location).map_err(&failed)? {
                continue;
            }
            for call in client.outgoing_calls(&target).map_err(&failed)? {
                // One callee per SITE: a unit that calls the same callee from
                // two places may have been split between them, and one row per
                // callee could only name one of the two pieces.
                let mut sites: Vec<Option<u64>> = call
                    .call_sites
                    .iter()
                    .filter(|site| {
                        Utf8Path::new(&site.path).strip_prefix(root).ok()
                            == Some(query.path.as_path())
                    })
                    .map(|site| {
                        byte_offset(caller, site.start_line, site.start_char)
                            .map(|byte| Some(byte as u64))
                    })
                    .collect::<Result<_, _>>()
                    .map_err(&failed)?;
                if sites.is_empty() {
                    sites.push(None);
                }
                let at = call.to.location;
                for site in sites {
                    callees.push(Callee {
                        from: query.node.clone(),
                        from_path: query.path.clone(),
                        site,
                        name: call.to.name.clone(),
                        detail: call.to.detail.clone(),
                        path: at.path.clone(),
                        line: at.start_line,
                        character: at.start_char,
                    });
                }
            }
        }
    }
    Ok(callees)
}

/// Whether the server answered about the DECLARATION the query names.
///
/// A position naming an identifier can be a USE of it, and every piece of a
/// split unit inherits the unit's name, so a piece whose bytes merely mention
/// that name is asked about a symbol it does not declare — often one in
/// another file, whose own call sites the site filter below then discards,
/// leaving the call attributed to the piece that asked. A prepared item's
/// `location` is the server's own statement of where the symbol it resolved is
/// declared, so an item outside the queried span answers a question this pass
/// did not ask. Dropped rather than kept: a wrong edge mis-levels a node and
/// re-summarises the wrong thing (DL-348 items 2, 3).
///
/// # Errors
/// The server named a position the file it was given does not have. Raised,
/// never read as a "no": a parse failure that looked like an absent declaration
/// is how the fabricated edge this test exists to stop went unseen.
fn declares(
    query: &symbols::Query,
    root: &Utf8Path,
    caller: &[u8],
    at: &SymbolLocation,
) -> Result<bool, LspError> {
    if Utf8Path::new(&at.path).strip_prefix(root).ok() != Some(query.path.as_path()) {
        return Ok(false);
    }
    let byte = byte_offset(caller, at.start_line, at.start_char)? as u64;
    Ok((query.start..query.end).contains(&byte))
}

/// The unit whose BYTES hold the call, not the one that was QUERIED.
///
/// A split unit is queried only at its head — the pieces below it carry no
/// declaration name for a server to prepare at — so attributing by query would
/// leave every piece but the first depending on nothing, computing dependency
/// level 0 and never re-summarising when its callee changes (DL-348 items 2, 3).
///
/// Falls back to the queried unit when the server named no site in that unit's
/// own file: there is then nothing to place the call by, and the unit asked is
/// the only one that answered for it.
fn calling_unit(callee: &Callee, units: &symbols::LanguageSymbols) -> NodeId {
    callee
        .site
        .zip(units.files.get(&callee.from_path))
        .and_then(|(byte, (_, file_units))| symbols::innermost(file_units, byte))
        .map_or_else(|| callee.from.clone(), |unit| unit.id.clone())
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
    use hylla_model::NodeIdBuilder;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::lsp::symbols::{LanguageSymbols, Symbol};

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/calls", "main").expect("artifact")
    }

    fn unit(name: &str) -> NodeId {
        NodeIdBuilder::new(&artifact())
            .segment("lib.rs")
            .segment(name)
            .build()
    }

    /// One split unit as the graph holds it after the transform: pieces tiling
    /// the original's bytes, only the head carrying its declaration name.
    fn split_unit_symbols() -> LanguageSymbols {
        let mut symbols = LanguageSymbols::default();
        symbols.files.insert(
            Utf8PathBuf::from("lib.rs"),
            (
                String::new(),
                vec![
                    Symbol {
                        id: unit("wide_0"),
                        name: "wide".to_owned(),
                        start: 0,
                        end: 100,
                        depth: 1,
                        queryable: true,
                    },
                    Symbol {
                        id: unit("wide_1"),
                        name: "wide".to_owned(),
                        start: 100,
                        end: 200,
                        depth: 1,
                        queryable: true,
                    },
                ],
            ),
        );
        symbols
    }

    fn callee(site: Option<u64>) -> Callee {
        Callee {
            from: unit("wide_0"),
            from_path: Utf8PathBuf::from("lib.rs"),
            site,
            name: "helper".to_owned(),
            detail: String::new(),
            path: "/root/other.rs".to_owned(),
            line: 0,
            character: 0,
        }
    }

    #[test]
    fn a_call_in_a_later_piece_is_attributed_to_that_piece() {
        assert_eq!(
            calling_unit(&callee(Some(150)), &split_unit_symbols()),
            unit("wide_1"),
            "a call at byte 150 belongs to the piece holding byte 150"
        );
    }

    #[test]
    fn a_call_with_no_site_stays_on_the_queried_unit() {
        assert_eq!(
            calling_unit(&callee(None), &split_unit_symbols()),
            unit("wide_0"),
            "nothing places it, so the unit that answered owns it"
        );
    }

    #[test]
    fn a_site_outside_every_unit_stays_on_the_queried_unit() {
        assert_eq!(
            calling_unit(&callee(Some(5_000)), &split_unit_symbols()),
            unit("wide_0")
        );
    }

    fn query() -> symbols::Query {
        symbols::Query {
            node: unit("wide_0"),
            path: Utf8PathBuf::from("lib.rs"),
            line: 0,
            character: 7,
            start: 0,
            end: 100,
        }
    }

    fn at(line: u32, character: u32) -> SymbolLocation {
        SymbolLocation {
            path: "/root/lib.rs".to_owned(),
            start_line: line,
            start_char: character,
            end_line: line,
            end_char: character,
        }
    }

    #[test]
    fn a_declaration_inside_the_queried_span_is_the_one_asked_about() {
        assert!(
            declares(
                &query(),
                Utf8Path::new("/root"),
                b"pub fn wide() {}\n",
                &at(0, 7)
            )
            .expect("a well-formed position resolves")
        );
    }

    #[test]
    fn a_declaration_outside_the_queried_span_answers_another_question() {
        let long = "x".repeat(200) + "\npub fn wide() {}\n";
        assert!(
            !declares(&query(), Utf8Path::new("/root"), long.as_bytes(), &at(1, 7))
                .expect("a well-formed position resolves")
        );
    }

    /// A position the caller's bytes cannot resolve is an ERROR, never a "no":
    /// read as absence it would silently drop every call of the unit, which is
    /// how the fabricated-edge class hid.
    #[test]
    fn a_position_the_caller_bytes_cannot_resolve_is_raised_not_read_as_absent() {
        let error = declares(
            &query(),
            Utf8Path::new("/root"),
            &[b'p', b'u', b'b', 0xff, 0xfe],
            &at(0, 4),
        )
        .expect_err("malformed bytes cannot resolve a position");
        assert!(
            matches!(error, LspError::MalformedUtf8(_)),
            "the server's own refusal is passed up: {error}"
        );
    }
}
