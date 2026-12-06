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
//! part of what the implementor's summary accumulates from.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;

use bage::lsp::{Client, LspError, PositionQuery, SymbolLocation};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeId, Scope, Snapshot, SnapshotWindow,
};
use thiserror::Error;

use crate::embedding::EmbeddingUnits;
use crate::lsp::calls::ServerNotReady;
use crate::lsp::documents::Documents;
use crate::lsp::ready::{PassFailure, ReadyGates};
use crate::lsp::session::{SessionOutput, SessionScope};
use crate::lsp::symbols::{
    self, Ask, ByLanguage, LanguageSymbols, OnRefusal, Plan, Query, SymbolError,
};
use crate::report::{ImplementsGap, ImplementsGapReason};

/// Provenance of every edge this pass builds.
pub const LSP_IMPLEMENTS_PROVENANCE: &str = "lsp.implementation@0.1.0";

/// The pass's name in its progress lines and failures.
const PASS: &str = "implements";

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
    /// A server named an implementor position on a line bage could not read as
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
    /// Served languages whose declared rules class nothing implementable, so
    /// the server was asked nothing at all. Named for the same reason: zero
    /// edges from a language nobody queried is evidence about the declaration,
    /// never about the code.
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
pub(crate) struct Implementor {
    /// The declaration that was queried: what is implemented.
    of: NodeId,
    /// Absolute path the server named.
    path: String,
    line: u32,
    character: u32,
}

/// One language's answers, and whether its server can answer at all.
#[derive(Default)]
pub(crate) struct Answered {
    found: Vec<Implementor>,
    unsupported: bool,
}

/// What the pass asks each served language, and the declarations its answers
/// resolve onto. Built without a server.
#[cfg_attr(test, derive(Default))]
pub(crate) struct ImplementsPlan {
    by_language: ByLanguage,
    queries: BTreeMap<String, Plan>,
    unnamed_declarations: Vec<NodeId>,
    unqueried_languages: Vec<String>,
}

/// Plans the pass: every implementable declaration of a `served` language,
/// at its own name.
///
/// # Errors
/// [`ImplementsEdgeError::Symbols`] when the declarations cannot be gathered.
pub(crate) fn plan(
    served: &HashSet<String>,
    units: &EmbeddingUnits,
    documents: &Documents,
    names: &HashMap<NodeId, u64>,
    nodes: &[Node],
    depth: &symbols::ContainmentDepth,
) -> Result<ImplementsPlan, ImplementsEdgeError> {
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
    let (queries, unnamed_declarations) = symbols::plan(&mut by_language);
    let unqueried_languages = unqueried(served, &queries);
    Ok(ImplementsPlan {
        by_language,
        queries,
        unnamed_declarations,
        unqueried_languages,
    })
}

impl ImplementsPlan {
    /// One session's share of the pass, on the blocking pool: its gate, then
    /// every planned declaration in the files it answers for.
    pub(crate) fn ask_session(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        root: &Utf8Path,
        ready: &ReadyGates,
        in_flight: NonZeroUsize,
    ) -> Result<Answered, PassFailure> {
        let language = scope.language();
        let (Some(plan), Some(declared)) =
            (self.queries.get(language), self.by_language.get(language))
        else {
            return Ok(Answered::default());
        };
        implementors(
            client,
            root,
            scope,
            &plan.within(scope),
            declared,
            ready,
            in_flight,
        )
    }
}

/// Turns the sessions' answers into the pass's edges and gaps. Asks nothing:
/// the first failed session, in the order given, fails the pass.
///
/// # Errors
/// [`ImplementsEdgeError`] naming the server that failed, or a position on a
/// line that is not UTF-8 text.
pub(crate) fn fold(
    plan: &ImplementsPlan,
    answers: Vec<SessionOutput<Result<Answered, PassFailure>>>,
    root: &Utf8Path,
    artifact: &ArtifactRef,
    version: Snapshot,
) -> Result<ImplementsEdges, ImplementsEdgeError> {
    let ImplementsPlan {
        by_language,
        unnamed_declarations,
        unqueried_languages,
        ..
    } = plan;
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
        let homes: HashMap<&NodeId, (&Utf8PathBuf, &[symbols::Symbol])> = declared
            .files
            .iter()
            .flat_map(|(path, (_, file_symbols))| {
                file_symbols
                    .iter()
                    .map(move |s| (&s.id, (path, file_symbols.as_slice())))
            })
            .collect();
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
            let home = homes.get(&implementor.of).copied();
            let at = home.filter(|(home, _)| *home == path).map(|_| byte);
            pairs.extend(
                implemented(&from.id, implementor.of, home.map(|(_, s)| s), at)
                    .into_iter()
                    .map(|to| (from.id.clone(), to)),
            );
        }
    }

    let scope = Scope::Artifact(artifact.clone());
    Ok(ImplementsEdges {
        edges: pairs
            .into_iter()
            .map(|(from, to)| implements_edge(from, to, &scope, version))
            .collect(),
        unnamed_declarations: unnamed_declarations.clone(),
        unsupported_languages,
        unqueried_languages: unqueried_languages.clone(),
    })
}

/// What an implementor `from` of `of` binds to: every piece of `of` when a
/// split cut it, less the one holding the implementor's site `at`. `home`
/// is the file `of` is declared in, and `at` is set only in that file.
fn implemented(
    from: &NodeId,
    of: NodeId,
    home: Option<&[symbols::Symbol]>,
    at: Option<u64>,
) -> Vec<NodeId> {
    // A type is among its own implementations wherever the server
    // reads the impl header as naming it; that is not a dependency.
    if from == &of {
        return Vec::new();
    }
    let Some(home) = home else {
        return vec![of];
    };
    let pieces = symbols::pieces_of(home, &of, symbols::piece_span);
    // A later piece naming its own unit depends on the piece that was asked,
    // so that piece is re-summarised when the asked one changes.
    if pieces.contains(from) {
        return vec![of];
    }
    symbols::outside(pieces, home, at, symbols::piece_span)
}

/// Served languages this pass asks nothing at all, sorted.
///
/// A language whose declared rules class no declaration implementable — Go,
/// whose `type_declaration` is a `unit` — yields an empty plan, and an empty
/// plan is indistinguishable at the edge set from "the server found nothing".
/// Naming it is what keeps zero edges evidence about the declaration rather
/// than a silent absence.
fn unqueried(served: &HashSet<String>, queries: &BTreeMap<String, Plan>) -> Vec<String> {
    let mut unqueried: Vec<String> = served
        .iter()
        .filter(|language| {
            queries
                .get(*language)
                .is_none_or(|plan| plan.queries.is_empty())
        })
        .cloned()
        .collect();
    unqueried.sort();
    unqueried
}

/// Runs on the blocking pool: gate, then every query of one language, each
/// answer resolved back to a declaration by the same server, up to
/// `in_flight` requests outstanding at once.
fn implementors(
    client: &mut Client,
    root: &Utf8Path,
    scope: &SessionScope,
    plan: &Plan,
    declared: &LanguageSymbols,
    ready: &ReadyGates,
    in_flight: NonZeroUsize,
) -> Result<Answered, PassFailure> {
    let Some(first) = plan.queries.first() else {
        return Ok(Answered::default());
    };
    ready.wait(scope, client, root, Some(&first.probe()))?;
    let mut progress = symbols::QueryProgress::new(PASS, scope.label(), plan.queries.len());
    answered(
        root,
        &plan.queries,
        declared,
        in_flight,
        &mut progress,
        |hop, asked| match hop {
            Hop::Implementation => client.implementation_many(asked, in_flight),
            Hop::Definition => client.definition_many(asked, in_flight),
        },
    )
}

/// The two requests the pass sends: what implements a queried declaration,
/// then where the implementor named at a site is declared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hop {
    Implementation,
    Definition,
}

/// One server answer per position asked, in the order asked.
type Sent = Vec<Result<Vec<SymbolLocation>, LspError>>;

/// Asks what implements every query, a chunk at a time through `send`; follows
/// each implementor site a chunk's answers name to its declaration, in one
/// request per position the session has no non-empty answer for, sent
/// together; and pairs
/// every declaration found with the query whose site led to it.
///
/// Each query is asked at a declaration's own name in the project, so a ready
/// server's refusal there is a wrong position or a broken server, never
/// "implemented by nothing": it fails the pass, named. A failure stops the
/// pass at the first query, in plan order, whose asking or following failed,
/// and no query of a later chunk is asked. A server that does not advertise
/// implementations answers nothing at all.
fn answered(
    root: &Utf8Path,
    queries: &[Query],
    declared: &LanguageSymbols,
    in_flight: NonZeroUsize,
    progress: &mut symbols::QueryProgress<'_>,
    mut send: impl FnMut(Hop, &[PositionQuery<'_>]) -> Sent,
) -> Result<Answered, PassFailure> {
    let asks: Vec<Ask<'_>> = queries.iter().map(Query::ask).collect();
    // The chunks come in plan order, so each one's queries follow the last's.
    let mut next = 0;
    let mut unsupported = false;
    // A failed chunk's first failure, when it is a refusal at a site: named
    // where the site is, not where its query was asked.
    let mut site_refusal = None;
    let mut known = Known::new();
    let found =
        symbols::ask_in_chunks(PASS, &asks, in_flight, OnRefusal::Fail, progress, |chunk| {
            let chunk_queries = &queries[next..next + chunk.len()];
            next += chunk.len();
            let followed = follow(root, chunk, chunk_queries, declared, &mut known, &mut send);
            unsupported |= followed.unsupported;
            site_refusal = followed.site_refusal;
            followed.per_query
        });
    match found {
        Ok(per_query) => Ok(Answered {
            found: per_query.into_iter().flatten().collect(),
            unsupported: false,
        }),
        Err(PassFailure::Server(LspError::Unsupported { .. })) if unsupported => Ok(Answered {
            found: Vec::new(),
            unsupported: true,
        }),
        Err(failure) => Err(site_refusal.unwrap_or(failure)),
    }
}

/// One chunk's implementors, one answer per query.
struct Followed {
    per_query: Vec<Result<Vec<Implementor>, LspError>>,
    /// The server does not advertise implementations.
    unsupported: bool,
    /// The chunk's first failure, when it is a refusal at a site.
    site_refusal: Option<PassFailure>,
}

/// What one query's sites came to before they are followed.
enum Step {
    /// Follow the site at this index of the chunk's definition requests.
    Follow(usize),
    /// Follow the site at this index, inside the queried declaration itself,
    /// to learn what the declaration's own name refers to: never an
    /// implementor of it ([`names_its_own_obligation`]).
    Names(usize),
    /// The server named a site on a line bage could not read as UTF-8 text.
    Unplaceable(LspError),
}

/// A site to follow, as the server named it.
struct Site<'d> {
    path: String,
    rel: Utf8PathBuf,
    text: &'d str,
    line: u32,
    character: u32,
}

/// Non-empty definition answers an earlier chunk of the session got, by the
/// path the server named a site at, then the site's line and character. An
/// empty answer is kept for its own chunk only: a server still indexing can
/// answer a site empty, so a later chunk asks that site again.
type Known = HashMap<String, HashMap<(u32, u32), Vec<SymbolLocation>>>;

/// Both hops for one chunk: what implements each query, then each remaining
/// site's declaration. No site of a query after the chunk's first failure is
/// followed, since that failure is the one the chunk reports.
///
/// Many queries can name one site: rust-analyzer names every impl block of a
/// type to each inherent impl of it. A definition answer depends only on the
/// position, so the batch holds no position twice and none in `known`, and
/// each site reads the answer of its position. `known` gains the chunk's
/// non-empty answers. A batch answered with more or fewer answers than
/// positions fails every query that reads it: pairing them up would hand a
/// site another site's answer.
///
/// A chunk whose implementation answers hold a failure that is no refusal,
/// at any ask, follows no site: the chunk fails either way, so a server that
/// went silent costs one `query_deadline`, not two. That holds when the call
/// timeout is at least the query deadline. A refusal alone still lets the
/// sites before it be followed, since a refusal at one of them is the failure
/// the chunk names. When bage stopped a batch, the pass fails with the
/// deadline of the ask that ran out ([`symbols::ran_out`]). When bage cannot
/// write the cancel of a stopped ask, that ask ends with the transport error
/// instead of `BatchStopped`.
fn follow<'d>(
    root: &Utf8Path,
    chunk: &[Ask<'_>],
    queries: &[Query],
    declared: &'d LanguageSymbols,
    known: &mut Known,
    send: &mut impl FnMut(Hop, &[PositionQuery<'_>]) -> Sent,
) -> Followed {
    let paths: Vec<Utf8PathBuf> = chunk.iter().map(|ask| root.join(ask.path)).collect();
    let asked: Vec<PositionQuery<'_>> = chunk
        .iter()
        .zip(&paths)
        .map(|(ask, path)| PositionQuery {
            path: path.as_str(),
            content: ask.text,
            line: ask.line,
            character: ask.character,
        })
        .collect();
    let mut unsupported = false;
    let mut sites: Vec<Site<'d>> = Vec::new();
    let mut steps: Vec<Result<Vec<Step>, LspError>> = Vec::with_capacity(queries.len());
    let mut stopped = false;
    // A first-hop failure that is no refusal, at any ask of the chunk, fails
    // the chunk whatever the sites would answer: a refusal followed by a
    // silent server's deadline is still one deadline spent.
    let mut failed = false;
    let fails_the_chunk = |e: &LspError| !matches!(e, LspError::Refused { .. });
    let answers = send(Hop::Implementation, &asked);
    if answers.len() != asked.len() {
        let wrong = wrong_length(Hop::Implementation, asked.len(), answers.len());
        return Followed {
            per_query: queries.iter().map(|_| Err(copied(&wrong))).collect(),
            unsupported: false,
            site_refusal: None,
        };
    }
    for (query, answer) in queries.iter().zip(answers) {
        if stopped {
            failed |= answer.as_ref().is_err_and(fails_the_chunk);
            steps.push(Ok(Vec::new()));
            continue;
        }
        let answer = match answer {
            Ok(answer) => answer,
            Err(e) => {
                unsupported |= matches!(e, LspError::Unsupported { .. });
                failed |= fails_the_chunk(&e);
                stopped = true;
                steps.push(Err(e));
                continue;
            }
        };
        let mut own = Vec::new();
        let mut named = Vec::new();
        for site in answer {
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
            let at = match site_document.byte_offset(site.start_line, site.start_char) {
                Ok(at) => at as u64,
                Err(e) => {
                    own.push(Step::Unplaceable(e));
                    stopped = true;
                    break;
                }
            };
            let site = Site {
                path: site.path,
                rel,
                text: site_document.text(),
                line: site.start_line,
                character: site.start_char,
            };
            if names_its_own_obligation(site_symbols, at, &query.node) {
                named.push(site);
                continue;
            }
            own.push(Step::Follow(sites.len()));
            sites.push(site);
        }
        // A site inside the query names what the query's own name refers to:
        // rust-analyzer answers an inherent impl with every impl block of its
        // type, its own among them, and every block's header leads to the
        // type. It is followed only when there are implementors to judge.
        if !stopped && !own.is_empty() {
            for site in named {
                own.push(Step::Names(sites.len()));
                sites.push(site);
            }
        }
        steps.push(Ok(own));
    }

    // On a silent server each batch costs a whole deadline, so no site is
    // followed for a chunk that fails anyway. A query that named an
    // unplaceable site keeps that failure: it stopped the loop, so it is the
    // chunk's first.
    if failed {
        return Followed {
            per_query: unfollowed(steps),
            unsupported,
            site_refusal: None,
        };
    }

    let is_known = |site: &Site<'_>| {
        known
            .get(&site.path)
            .is_some_and(|at| at.contains_key(&(site.line, site.character)))
    };
    let mut unasked = HashSet::new();
    let followed: Vec<PositionQuery<'_>> = sites
        .iter()
        .filter(|site| {
            !is_known(site) && unasked.insert((site.path.as_str(), site.line, site.character))
        })
        .map(|site| PositionQuery {
            path: &site.path,
            content: site.text,
            line: site.line,
            character: site.character,
        })
        .collect();
    let mut fresh: HashMap<(&str, u32, u32), Result<Vec<SymbolLocation>, LspError>> =
        HashMap::with_capacity(followed.len());
    if !followed.is_empty() {
        let positions = followed
            .iter()
            .map(|asked| (asked.path, asked.line, asked.character));
        let answers = send(Hop::Definition, &followed);
        if answers.len() == followed.len() {
            fresh.extend(positions.zip(answers));
        } else {
            let short = wrong_length(Hop::Definition, followed.len(), answers.len());
            fresh.extend(positions.map(|position| (position, Err(copied(&short)))));
        }
    }

    let mut refused_at = Vec::with_capacity(queries.len());
    let per_query: Vec<Result<Vec<Implementor>, LspError>> = queries
        .iter()
        .zip(steps)
        .map(|(query, steps)| {
            let mut failed_site = None;
            let answer = steps.and_then(|steps| {
                let mut found = Vec::new();
                let mut referred = Vec::new();
                for step in steps {
                    let (index, names) = match step {
                        Step::Follow(index) => (index, false),
                        Step::Names(index) => (index, true),
                        Step::Unplaceable(e) => return Err(e),
                    };
                    let site = &sites[index];
                    let answer = match known
                        .get(&site.path)
                        .and_then(|at| at.get(&(site.line, site.character)))
                    {
                        Some(answer) => Ok(answer.clone()),
                        None => share(
                            fresh
                                .get_mut(&(site.path.as_str(), site.line, site.character))
                                .expect("one definition answer per position followed"),
                        ),
                    };
                    let answer = match answer {
                        // A site the query names itself only takes out what
                        // the query's own name refers to, so a refusal there
                        // takes nothing out and ends nothing.
                        Err(LspError::Refused { .. }) if names => Vec::new(),
                        // Any other site is a position the same server just
                        // named in the project, so its refusal to follow it
                        // is not a gap either: it fails the pass, named at
                        // the site.
                        answer => answer.inspect_err(|_| failed_site = Some(index))?,
                    };
                    let declarations = answer.into_iter().map(|declaration| Implementor {
                        of: query.node.clone(),
                        path: declaration.path,
                        line: declaration.start_line,
                        character: declaration.start_char,
                    });
                    if names {
                        referred.extend(declarations);
                    } else {
                        found.extend(declarations);
                    }
                }
                // What the query's own name refers to is not its implementor,
                // as the server places both.
                found.retain(|i| {
                    !referred
                        .iter()
                        .any(|r| (&r.path, r.line, r.character) == (&i.path, i.line, i.character))
                });
                Ok(found)
            });
            refused_at.push(failed_site);
            answer
        })
        .collect();
    let site_refusal = per_query
        .iter()
        .position(Result::is_err)
        .and_then(|first| Some((refused_at[first]?, &per_query[first])))
        .and_then(|(index, answer)| match answer {
            Err(LspError::Refused {
                method,
                code,
                message,
            }) => {
                let site = &sites[index];
                Some(PassFailure::asked_at(
                    PASS,
                    &site.rel,
                    site.line,
                    site.character,
                )(LspError::Refused {
                    method: method.clone(),
                    code: *code,
                    message: message.clone(),
                }))
            }
            _ => None,
        });
    for ((path, line, character), answer) in fresh {
        let Ok(answer) = answer else {
            continue;
        };
        if answer.is_empty() {
            continue;
        }
        known
            .entry(path.to_owned())
            .or_default()
            .insert((line, character), answer);
    }
    Followed {
        per_query,
        unsupported,
        site_refusal,
    }
}

/// The failure of a batch of `asked` asks of `hop` that the server answered
/// with `answered` answers: pairing them up would hand a position another
/// position's answer.
fn wrong_length(hop: Hop, asked: usize, answered: usize) -> LspError {
    let hop = match hop {
        Hop::Implementation => "implementation",
        Hop::Definition => "definition",
    };
    LspError::Io(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!(
            "the {PASS} pass sent a batch of {asked} {hop} asks and was answered \
             {answered} of {asked}"
        ),
    ))
}

/// Each query's answer when its chunk's sites are not followed: its failure,
/// or its unplaceable site's, else nothing found.
fn unfollowed(steps: Vec<Result<Vec<Step>, LspError>>) -> Vec<Result<Vec<Implementor>, LspError>> {
    steps
        .into_iter()
        .map(|steps| {
            steps.and_then(|steps| {
                steps
                    .into_iter()
                    .find_map(|step| match step {
                        Step::Unplaceable(e) => Some(e),
                        Step::Follow(_) | Step::Names(_) => None,
                    })
                    .map_or(Ok(Vec::new()), Err)
            })
        })
        .collect()
}

/// One site's copy of the answer at its position. The first site to read a
/// failure takes the server's own error; a later site gets a copy of it.
fn share(
    answer: &mut Result<Vec<SymbolLocation>, LspError>,
) -> Result<Vec<SymbolLocation>, LspError> {
    let again = match &*answer {
        Ok(found) => return Ok(found.clone()),
        Err(error) => copied(error),
    };
    std::mem::replace(answer, Err(again))
}

/// The same failure again, variant and fields, a `BatchStopped`'s copy of
/// the deadline that stopped its batch too. `LspError` is not `Clone`
/// because `std::io::Error` is not, so an I/O source is rebuilt from its kind
/// and message only: the copy loses the raw OS error code and the source
/// chain.
fn copied(error: &LspError) -> LspError {
    use LspError as E;
    let io = |source: &std::io::Error| std::io::Error::new(source.kind(), source.to_string());
    match error {
        E::InvalidMissingExecutablePattern => E::InvalidMissingExecutablePattern,
        E::MalformedUtf8(at) => E::MalformedUtf8(*at),
        E::Read { path, source } => E::Read {
            path: path.clone(),
            source: io(source),
        },
        E::EmptyCommand => E::EmptyCommand,
        E::Spawn { command, source } => E::Spawn {
            command: command.clone(),
            source: io(source),
        },
        E::WorkingDir { dir, source } => E::WorkingDir {
            dir: dir.clone(),
            source: io(source),
        },
        E::Rpc { method, message } => E::Rpc {
            method: method.clone(),
            message: message.clone(),
        },
        E::Refused {
            method,
            code,
            message,
        } => E::Refused {
            method: method.clone(),
            code: *code,
            message: message.clone(),
        },
        E::MissingExecutable {
            method,
            executable,
            message,
            locations,
            stderr,
        } => E::MissingExecutable {
            method: method.clone(),
            executable: executable.clone(),
            message: message.clone(),
            locations: locations.clone(),
            stderr: stderr.clone(),
        },
        E::Closed { method } => E::Closed {
            method: method.clone(),
        },
        E::Timeout {
            method,
            after,
            request,
        } => E::Timeout {
            method: method.clone(),
            after: *after,
            request: request.clone(),
        },
        E::RenameDeadline { path, after, last } => E::RenameDeadline {
            path: path.clone(),
            after: *after,
            last: last.clone(),
        },
        E::QueryDeadline {
            method,
            path,
            after,
            last,
        } => E::QueryDeadline {
            method: method.clone(),
            path: path.clone(),
            after: *after,
            last: last.clone(),
        },
        E::BatchStopped {
            method,
            path,
            sent,
            at,
            cause,
        } => E::BatchStopped {
            method: method.clone(),
            path: path.clone(),
            sent: *sent,
            at: *at,
            cause: Box::new(copied(cause)),
        },
        E::NotReadyDeadline {
            method,
            path,
            after,
            signal,
            latest,
            withdrawals,
        } => E::NotReadyDeadline {
            method: method.clone(),
            path: path.clone(),
            after: *after,
            signal: signal.clone(),
            latest: latest.clone(),
            withdrawals: *withdrawals,
        },
        E::ReadySignalDeadline {
            signal,
            latest,
            after,
            stderr,
        } => E::ReadySignalDeadline {
            signal: signal.clone(),
            latest: latest.clone(),
            after: *after,
            stderr: stderr.clone(),
        },
        E::ReadyProbeDeadline {
            path,
            line,
            character,
            after,
            last,
            stderr,
        } => E::ReadyProbeDeadline {
            path: path.clone(),
            line: *line,
            character: *character,
            after: *after,
            last: last.clone(),
            stderr: stderr.clone(),
        },
        E::ReadyProbesDeadline {
            probes,
            after,
            stderr,
        } => E::ReadyProbesDeadline {
            probes: probes.clone(),
            after: *after,
            stderr: stderr.clone(),
        },
        E::NoReadyProbe => E::NoReadyProbe,
        E::BlankProbe {
            path,
            line,
            character,
        } => E::BlankProbe {
            path: path.clone(),
            line: *line,
            character: *character,
        },
        E::ServerReported {
            method,
            message,
            locations,
            stderr,
        } => E::ServerReported {
            method: method.clone(),
            message: message.clone(),
            locations: locations.clone(),
            stderr: stderr.clone(),
        },
        E::Unsupported { method, capability } => E::Unsupported {
            method: method.clone(),
            capability: capability.clone(),
        },
        E::DiagnosticsTimeout { path, after } => E::DiagnosticsTimeout {
            path: path.clone(),
            after: *after,
        },
        E::Io(source) => E::Io(io(source)),
        E::PoolShutdown => E::PoolShutdown,
        E::CellInvalidated => E::CellInvalidated,
    }
}

/// Whether the site at `at` is the queried declaration NAMING what it
/// implements, rather than something implementing it.
///
/// An impl block names its trait or its type inside its own span, so asking a
/// server about that block answers with a position no declaration narrower
/// than the block holds. A NESTED declaration at the site — `class B(A)`
/// written inside `class A` — is a real implementor, which a plain "inside
/// the query's span" test would have dropped silently.
fn names_its_own_obligation(site_symbols: &[symbols::Symbol], at: u64, query: &NodeId) -> bool {
    symbols::innermost(site_symbols, at).is_some_and(|s| &s.id == query)
}

pub(crate) fn implements_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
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
    use std::sync::Arc;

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
            binding: None,
            depth,
            queryable: true,
        }
    }

    const FOUR: NonZeroUsize = NonZeroUsize::new(4).unwrap();

    fn refused() -> LspError {
        LspError::Refused {
            method: "textDocument/definition".to_owned(),
            code: Some(0),
            message: "no identifier found".to_owned(),
        }
    }

    /// Ten queries on lines 0 to 9 of one file. The server names query `n`'s
    /// implementor at a site on line `10 + n` and declares it on line
    /// `20 + n`. Query 3's site is inside its own declaration, so it is never
    /// followed.
    struct World {
        queries: Vec<Query>,
        declared: LanguageSymbols,
    }

    impl World {
        fn new() -> Self {
            // Two bytes a line, so line `n` starts at byte `2 * n`.
            let document = Arc::new(crate::lsp::documents::Document::new("x\n".repeat(40)));
            let queries: Vec<Query> = (0..10u32)
                .map(|n| Query {
                    node: symbol(&format!("T{n}"), u64::from(n) * 2, u64::from(n) * 2 + 1, 1).id,
                    path: "src/lib.rs".into(),
                    document: Arc::clone(&document),
                    line: n,
                    character: 0,
                    start: u64::from(n) * 2,
                    end: u64::from(n) * 2 + 1,
                })
                .collect();
            let mut own = symbol("T3", 26, 28, 1);
            own.id = queries[3].node.clone();
            let mut declared = LanguageSymbols::default();
            declared
                .files
                .insert("src/lib.rs".into(), (document, vec![own]));
            Self { queries, declared }
        }

        fn answered(
            &self,
            send: impl FnMut(Hop, &[PositionQuery<'_>]) -> Sent,
        ) -> Result<Answered, PassFailure> {
            let mut progress = symbols::QueryProgress::new(PASS, "rust", self.queries.len());
            answered(
                Utf8Path::new("/root"),
                &self.queries,
                &self.declared,
                FOUR,
                &mut progress,
                send,
            )
        }
    }

    /// The server's answer at a site or a declaration, `lines` below the asked
    /// position.
    fn below(asked: &PositionQuery<'_>, lines: u32) -> SymbolLocation {
        SymbolLocation {
            path: "/root/src/lib.rs".to_owned(),
            start_line: asked.line + lines,
            start_char: 0,
            end_line: asked.line + lines,
            end_char: 1,
        }
    }

    /// Records every position asked, by hop, and answers as [`World`] says,
    /// except a refusal planted at one hop and line.
    fn server(
        sent: &mut Vec<(Hop, u32)>,
        refuse: Option<(Hop, u32)>,
    ) -> impl FnMut(Hop, &[PositionQuery<'_>]) -> Sent + '_ {
        move |hop, asked| {
            asked
                .iter()
                .map(|q| {
                    sent.push((hop, q.line));
                    if refuse == Some((hop, q.line)) {
                        return Err(refused());
                    }
                    Ok(vec![below(q, 10)])
                })
                .collect()
        }
    }

    /// Each declaration a site leads to is paired with the query whose site it
    /// is, across chunks; a site inside the query's own declaration is not
    /// followed.
    #[test]
    fn site_definitions_are_attributed_to_their_query_after_the_regroup() {
        let world = World::new();
        let mut sent = Vec::new();
        let answered = world
            .answered(server(&mut sent, None))
            .expect("every ask answered");
        assert!(!answered.unsupported);
        let found: Vec<(&NodeId, u32)> = answered.found.iter().map(|i| (&i.of, i.line)).collect();
        let want: Vec<(&NodeId, u32)> = world
            .queries
            .iter()
            .zip(0u32..)
            .filter(|(_, n)| *n != 3)
            .map(|(q, n)| (&q.node, 20 + n))
            .collect();
        assert_eq!(found, want);
        assert!(
            answered.found.iter().all(|i| i.path == "/root/src/lib.rs"),
            "the path is the server's own"
        );
        let followed: Vec<u32> = sent
            .iter()
            .filter(|(hop, _)| *hop == Hop::Definition)
            .map(|(_, line)| *line)
            .collect();
        assert_eq!(followed, [10, 11, 12, 14, 15, 16, 17, 18, 19]);
    }

    /// A server that advertises no implementations is asked nothing more and
    /// answers nothing, which the pass names as unsupported.
    #[test]
    fn an_unsupported_server_answers_nothing_and_is_named() {
        let world = World::new();
        let mut followed = 0;
        let answered = world
            .answered(|hop, asked| {
                assert_eq!(hop, Hop::Implementation, "nothing is followed");
                followed += 1;
                asked
                    .iter()
                    .map(|_| {
                        Err(LspError::Unsupported {
                            method: "textDocument/implementation".to_owned(),
                            capability: "implementationProvider".to_owned(),
                        })
                    })
                    .collect()
            })
            .expect("unsupported is an answer");
        assert!(answered.unsupported);
        assert!(answered.found.is_empty());
        assert_eq!(followed, 1, "no chunk after the first is sent");
    }

    /// The stop rule: a refusal at query 5's implementation ask fails the pass
    /// naming query 5; a refusal at query 2's site fails it naming the site.
    /// Either way, no ask of a later chunk is sent.
    #[test]
    fn a_refusal_stops_the_pass_before_the_next_chunk() {
        let world = World::new();
        let mut sent = Vec::new();
        let failure = world
            .answered(server(&mut sent, Some((Hop::Implementation, 5))))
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
        let asked: Vec<u32> = sent
            .iter()
            .filter(|(hop, _)| *hop == Hop::Implementation)
            .map(|(_, line)| *line)
            .collect();
        assert_eq!(
            asked,
            (0..8).collect::<Vec<_>>(),
            "chunk three is never sent"
        );

        let mut sent = Vec::new();
        let failure = world
            .answered(server(&mut sent, Some((Hop::Definition, 12))))
            .err()
            .expect("the site's refusal fails the pass");
        assert!(
            matches!(
                &failure,
                PassFailure::Refused { pass: PASS, line: 12, method, .. }
                    if method == "textDocument/definition"
            ),
            "named at the site: {failure:?}"
        );
        assert!(
            sent.iter()
                .all(|(_, line)| !(4..10).contains(line) && *line < 20),
            "chunk two is never sent: {sent:?}"
        );
    }

    /// What an implementation ask ends with, in a case of
    /// `no_definition_batch_follows_a_failure_that_fails_the_chunk`.
    type Planted = fn() -> LspError;

    /// The deadline the ask on `line` ran out, on a silent server.
    fn ran_out(line: u32) -> LspError {
        LspError::QueryDeadline {
            method: "textDocument/implementation".to_owned(),
            path: format!("/root/src/lib.rs:{line}"),
            after: std::time::Duration::from_secs(600),
            last: "no response after 600s".to_owned(),
        }
    }

    /// The first chunk's definition batch follows the sites of the queries
    /// before its first failure, unless the chunk fails anyway: a refusal
    /// alone is followed past, since a refusal at an earlier site is the one
    /// the chunk names, but after a deadline or a closed server anywhere in
    /// the chunk, a refusal's later asks too, no definition batch goes out,
    /// so a silent server costs one deadline, not two. A batch the server
    /// stopped fails the pass with the deadline of the ask that ran out. With
    /// nothing failing every site is followed.
    #[test]
    fn no_definition_batch_follows_a_failure_that_fails_the_chunk() {
        struct Case {
            name: &'static str,
            /// Query 1's implementation answer, and query 2's and 3's when set.
            one: Option<Planted>,
            rest: Option<(Planted, Planted)>,
            followed: &'static [u32],
            failure: Option<String>,
        }
        let cases = [
            Case {
                name: "nothing failed",
                one: None,
                rest: None,
                followed: &[10, 11, 12, 14, 15, 16, 17, 18, 19],
                failure: None,
            },
            Case {
                name: "a refusal",
                one: Some(|| LspError::Refused {
                    method: "textDocument/implementation".to_owned(),
                    code: Some(0),
                    message: "no identifier found".to_owned(),
                }),
                rest: None,
                followed: &[10],
                failure: Some("Refused".to_owned()),
            },
            Case {
                name: "a deadline",
                one: Some(|| ran_out(1)),
                rest: None,
                followed: &[],
                failure: Some(format!("Server({:?})", ran_out(1))),
            },
            Case {
                name: "a closed server",
                one: Some(|| LspError::Closed {
                    method: "textDocument/implementation".to_owned(),
                }),
                rest: None,
                followed: &[],
                failure: Some("Server(Closed".to_owned()),
            },
            Case {
                name: "a batch stopped at query 2, before it a retried query 1",
                one: Some(|| LspError::BatchStopped {
                    method: "textDocument/implementation".to_owned(),
                    path: "/root/src/lib.rs:1".to_owned(),
                    sent: true,
                    at: 2,
                    cause: Box::new(ran_out(2)),
                }),
                rest: Some((
                    || ran_out(2),
                    || LspError::BatchStopped {
                        method: "textDocument/implementation".to_owned(),
                        path: "/root/src/lib.rs:3".to_owned(),
                        sent: false,
                        at: 2,
                        cause: Box::new(ran_out(2)),
                    },
                )),
                followed: &[],
                failure: Some(format!("Server({:?})", ran_out(2))),
            },
            Case {
                name: "a refusal, then the server went silent",
                one: Some(|| LspError::Refused {
                    method: "textDocument/implementation".to_owned(),
                    code: Some(0),
                    message: "no identifier found".to_owned(),
                }),
                rest: Some((
                    || LspError::BatchStopped {
                        method: "textDocument/implementation".to_owned(),
                        path: "/root/src/lib.rs:2".to_owned(),
                        sent: true,
                        at: 3,
                        cause: Box::new(ran_out(3)),
                    },
                    || ran_out(3),
                )),
                followed: &[],
                failure: Some("Refused".to_owned()),
            },
        ];
        let world = World::new();
        for case in cases {
            let mut sent = Vec::new();
            let answered = world.answered(|hop, asked| {
                asked
                    .iter()
                    .map(|q| {
                        sent.push((hop, q.line));
                        let planted = match (hop, q.line) {
                            (Hop::Implementation, 1) => case.one,
                            (Hop::Implementation, 2) => case.rest.map(|(two, _)| two),
                            (Hop::Implementation, 3) => case.rest.map(|(_, three)| three),
                            _ => None,
                        };
                        planted.map_or_else(|| Ok(vec![below(q, 10)]), |error| Err(error()))
                    })
                    .collect()
            });
            let followed: Vec<u32> = sent
                .iter()
                .filter(|(hop, _)| *hop == Hop::Definition)
                .map(|(_, line)| *line)
                .collect();
            assert_eq!(followed, case.followed, "{}: sites followed", case.name);
            match (answered, &case.failure) {
                (Ok(answered), None) => assert_eq!(answered.found.len(), 9, "{}", case.name),
                (Err(failure), Some(want)) => assert!(
                    format!("{failure:?}").starts_with(want.as_str()),
                    "{}: {failure:?}, want {want}",
                    case.name
                ),
                (answered, want) => panic!(
                    "{}: {:?}, want {want:?}",
                    case.name,
                    answered.map(|a| a.found.len())
                ),
            }
        }
    }

    /// A chunk whose sites are not followed still fails each query that
    /// failed, or that named a site on a line that is not UTF-8 text, and
    /// finds nothing for
    /// the rest: a ran-out chunk never reads as an empty success.
    #[test]
    fn an_unfollowed_chunk_keeps_every_failure() {
        type Case = (
            &'static str,
            Result<Vec<Step>, LspError>,
            Result<(), LspError>,
        );
        let closed = || LspError::Closed {
            method: "textDocument/implementation".to_owned(),
        };
        let malformed = || LspError::MalformedUtf8(7);
        let cases: [Case; 5] = [
            ("nothing named", Ok(Vec::new()), Ok(())),
            (
                "sites to follow",
                Ok(vec![Step::Follow(0), Step::Follow(1)]),
                Ok(()),
            ),
            (
                "a site on a line that is not UTF-8 text",
                Ok(vec![Step::Follow(0), Step::Unplaceable(malformed())]),
                Err(malformed()),
            ),
            ("a failed ask", Err(closed()), Err(closed())),
            ("a refused ask", Err(refused()), Err(refused())),
        ];
        for (name, steps, want) in cases {
            let got = unfollowed(vec![steps]);
            let got: Vec<Result<usize, String>> = got
                .into_iter()
                .map(|answer| {
                    answer
                        .map(|found| found.len())
                        .map_err(|e| format!("{e:?}"))
                })
                .collect();
            assert_eq!(
                got,
                [want.map(|()| 0).map_err(|e| format!("{e:?}"))],
                "{name}"
            );
        }
    }

    /// The server's answer at `line` and `character` of `file`, a
    /// root-relative path.
    fn at(file: &str, line: u32, character: u32) -> SymbolLocation {
        SymbolLocation {
            path: format!("/root/{file}"),
            start_line: line,
            start_char: character,
            end_line: line,
            end_char: character + 1,
        }
    }

    /// A definition answer, given how often its position was asked before.
    type Definition = fn(&PositionQuery<'_>, usize) -> Result<Vec<SymbolLocation>, LspError>;

    /// One position the fake server names or is asked, as (path, line,
    /// character).
    type Position = (String, u32, u32);

    /// Names every query's implementors at the same `sites` (file, line,
    /// character), as rust-analyzer names every impl block of a type to each
    /// inherent impl of it; declares a site as `definition` says. Records each
    /// definition batch.
    fn shared_sites<'s>(
        sites: &'s [(&'s str, u32, u32)],
        batches: &'s mut Vec<Vec<Position>>,
        definition: Definition,
    ) -> impl FnMut(Hop, &[PositionQuery<'_>]) -> Sent + 's {
        let mut asked_before: HashMap<Position, usize> = HashMap::new();
        move |hop, asked| match hop {
            Hop::Implementation => asked
                .iter()
                .map(|_| {
                    Ok(sites
                        .iter()
                        .map(|(file, line, character)| at(file, *line, *character))
                        .collect())
                })
                .collect(),
            Hop::Definition => {
                let batch: Vec<Position> = asked
                    .iter()
                    .map(|q| (q.path.to_owned(), q.line, q.character))
                    .collect();
                let answers = asked
                    .iter()
                    .zip(&batch)
                    .map(|(q, position)| {
                        let before = asked_before.entry(position.clone()).or_default();
                        let answer = definition(q, *before);
                        *before += 1;
                        answer
                    })
                    .collect();
                batches.push(batch);
                answers
            }
        }
    }

    fn five_below(q: &PositionQuery<'_>, _before: usize) -> Result<Vec<SymbolLocation>, LspError> {
        Ok(vec![below(q, 5)])
    }

    /// What every query found, as (query, declaration line), in order.
    fn found(answered: &Answered) -> Vec<(&NodeId, u32)> {
        answered.found.iter().map(|i| (&i.of, i.line)).collect()
    }

    /// Ten queries, in chunks of four, four and two, all naming the same
    /// sites. Each case pins every definition batch and the declaration lines
    /// each query finds, by query number.
    #[test]
    fn shared_sites_are_asked_once_per_position_and_empty_ones_again_per_chunk() {
        struct Case {
            name: &'static str,
            sites: &'static [(&'static str, u32, u32)],
            definition: Definition,
            batches: &'static [&'static [(&'static str, u32, u32)]],
            found: fn(usize) -> &'static [u32],
        }
        const LIB: &str = "/root/src/lib.rs";
        const WIDE: &str = "/root/src/wide.rs";
        let cases = [
            Case {
                name: "a site many queries name is asked once in the pass",
                sites: &[("src/lib.rs", 30, 0), ("src/lib.rs", 31, 0)],
                definition: five_below,
                batches: &[&[(LIB, 30, 0), (LIB, 31, 0)]],
                found: |_| &[35, 36],
            },
            Case {
                name: "an empty answer is shared in its chunk and asked again in the next",
                sites: &[("src/lib.rs", 30, 0), ("src/lib.rs", 31, 0)],
                definition: |q, before| {
                    if q.line == 30 {
                        Ok(Vec::new())
                    } else {
                        five_below(q, before)
                    }
                },
                batches: &[
                    &[(LIB, 30, 0), (LIB, 31, 0)],
                    &[(LIB, 30, 0)],
                    &[(LIB, 30, 0)],
                ],
                found: |_| &[36],
            },
            Case {
                name: "a site empty while the server indexes gives its edge to a later chunk",
                sites: &[("src/lib.rs", 30, 0), ("src/lib.rs", 31, 0)],
                definition: |q, before| {
                    if q.line == 30 && before == 0 {
                        Ok(Vec::new())
                    } else {
                        five_below(q, before)
                    }
                },
                batches: &[&[(LIB, 30, 0), (LIB, 31, 0)], &[(LIB, 30, 0)]],
                found: |n| if n < 4 { &[36] } else { &[35, 36] },
            },
            Case {
                name: "sites that differ only by character are two positions",
                sites: &[("src/wide.rs", 30, 0), ("src/wide.rs", 30, 4)],
                definition: five_below,
                batches: &[&[(WIDE, 30, 0), (WIDE, 30, 4)]],
                found: |_| &[35, 35],
            },
        ];
        let mut world = World::new();
        let wide = Arc::new(crate::lsp::documents::Document::new(
            "xxxxxxxx\n".repeat(40),
        ));
        world
            .declared
            .files
            .insert("src/wide.rs".into(), (wide, Vec::new()));
        for case in cases {
            let mut batches = Vec::new();
            let answered = world
                .answered(shared_sites(case.sites, &mut batches, case.definition))
                .unwrap_or_else(|e| panic!("{}: {e:?}", case.name));
            let asked: Vec<Vec<(&str, u32, u32)>> = batches
                .iter()
                .map(|batch| batch.iter().map(|(p, l, c)| (p.as_str(), *l, *c)).collect())
                .collect();
            assert_eq!(asked, case.batches, "{}: definition batches", case.name);
            let want: Vec<(&NodeId, u32)> = world
                .queries
                .iter()
                .enumerate()
                .flat_map(|(n, q)| (case.found)(n).iter().map(move |line| (&q.node, *line)))
                .collect();
            assert_eq!(found(&answered), want, "{}: found", case.name);
        }
    }

    /// A definition batch answered with fewer answers than positions fails
    /// the pass with a named error, and no later chunk is sent.
    #[test]
    fn a_short_definition_batch_fails_the_pass_named() {
        let world = World::new();
        let mut definition_batches = 0;
        let failure = world
            .answered(|hop, asked| match hop {
                Hop::Implementation => asked
                    .iter()
                    .map(|_| Ok(vec![at("src/lib.rs", 30, 0), at("src/lib.rs", 31, 0)]))
                    .collect(),
                Hop::Definition => {
                    definition_batches += 1;
                    asked.iter().skip(1).map(|q| five_below(q, 0)).collect()
                }
            })
            .err()
            .expect("a short batch fails the pass");
        assert!(
            matches!(
                &failure,
                PassFailure::Server(LspError::Io(e))
                    if e.kind() == std::io::ErrorKind::InvalidData
                        && e.to_string().contains("answered 1 of 2")
            ),
            "{failure:?}"
        );
        assert_eq!(definition_batches, 1, "no later chunk is sent");
    }

    /// An implementation batch answered with fewer or more answers than
    /// positions fails the pass with a named error, follows no site, and no
    /// later chunk is sent: pairing them up would hand a query another
    /// query's implementors.
    #[test]
    fn an_implementation_batch_of_the_wrong_length_fails_the_pass_named() {
        for (name, answers) in [("short", 3), ("long", 5)] {
            let world = World::new();
            let mut implementation_batches = 0;
            let mut definition_batches = 0;
            let failure = world
                .answered(|hop, asked| match hop {
                    Hop::Implementation => {
                        implementation_batches += 1;
                        asked
                            .iter()
                            .cycle()
                            .take(answers)
                            .map(|q| Ok(vec![below(q, 10)]))
                            .collect()
                    }
                    Hop::Definition => {
                        definition_batches += 1;
                        asked.iter().map(|q| five_below(q, 0)).collect()
                    }
                })
                .err()
                .unwrap_or_else(|| panic!("{name}: a batch of the wrong length fails the pass"));
            assert!(
                matches!(
                    &failure,
                    PassFailure::Server(LspError::Io(e))
                        if e.kind() == std::io::ErrorKind::InvalidData
                            && e.to_string().contains(&format!(
                                "4 implementation asks and was answered {answers} of 4"
                            ))
                ),
                "{name}: {failure:?}"
            );
            assert_eq!(implementation_batches, 1, "{name}: no later chunk is sent");
            assert_eq!(
                definition_batches, 0,
                "{name}: no site of the batch is followed"
            );
        }
    }

    /// Every query that reads a failed site gets the server's failure: the
    /// first reader takes it, each later one a copy with the same variant and
    /// fields, an I/O source's kind and message too.
    #[test]
    fn every_reader_of_a_failed_site_gets_the_same_failure() {
        let method = || "textDocument/definition".to_owned();
        let after = std::time::Duration::from_secs(5);
        let failures = || {
            [
                ("refused", refused()),
                (
                    "io",
                    LspError::Io(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "short batch",
                    )),
                ),
                ("closed", LspError::Closed { method: method() }),
                (
                    "timeout",
                    LspError::Timeout {
                        method: method(),
                        after,
                        request: None,
                    },
                ),
                (
                    "query deadline",
                    LspError::QueryDeadline {
                        method: method(),
                        path: "/root/src/lib.rs".to_owned(),
                        after,
                        last: "content modified".to_owned(),
                    },
                ),
                (
                    "batch stopped",
                    LspError::BatchStopped {
                        method: method(),
                        path: "/root/src/lib.rs".to_owned(),
                        sent: true,
                        at: 2,
                        cause: Box::new(LspError::QueryDeadline {
                            method: method(),
                            path: "/root/src/other.rs".to_owned(),
                            after,
                            last: "no response".to_owned(),
                        }),
                    },
                ),
            ]
        };
        for ((name, error), (_, same)) in failures().into_iter().zip(failures()) {
            let want = format!("{:?}", Err::<Vec<SymbolLocation>, _>(same));
            let mut answer = Err(error);
            let first = share(&mut answer);
            let later = share(&mut answer);
            assert_eq!(format!("{first:?}"), want, "{name}: the first reader");
            assert_eq!(format!("{later:?}"), want, "{name}: a later reader");
        }
    }

    /// A refusal at a site the first chunk's queries share fails the pass as
    /// one refusal per query did: named at that site, with the server's own
    /// words, and no later chunk is sent.
    #[test]
    fn a_refusal_at_a_shared_site_fails_the_pass_named_at_the_site() {
        let world = World::new();
        let mut batches = Vec::new();
        let sites = [("src/lib.rs", 30, 0), ("src/lib.rs", 31, 0)];
        let failure = world
            .answered(shared_sites(&sites, &mut batches, |q, before| {
                if q.line == 30 {
                    Err(refused())
                } else {
                    five_below(q, before)
                }
            }))
            .err()
            .expect("the refusal fails the pass");
        assert!(
            matches!(
                &failure,
                PassFailure::Refused { pass: PASS, line: 30, method, message, .. }
                    if method == "textDocument/definition" && message == "no identifier found"
            ),
            "{failure:?}"
        );
        assert_eq!(
            batches,
            [vec![
                ("/root/src/lib.rs".to_owned(), 30, 0),
                ("/root/src/lib.rs".to_owned(), 31, 0)
            ]],
            "the first chunk asks each site once, and no later chunk is sent"
        );
    }

    /// Sites at the same line and character of two files are two positions;
    /// so are the same site asked by two sessions, each its own pass.
    #[test]
    fn sites_of_another_file_or_session_are_asked_on_their_own() {
        let mut world = World::new();
        let document = Arc::new(crate::lsp::documents::Document::new("x\n".repeat(40)));
        world
            .declared
            .files
            .insert("src/other.rs".into(), (document, Vec::new()));
        let sites = [("src/lib.rs", 30, 0), ("src/other.rs", 30, 0)];
        for session in ["first", "second"] {
            let mut batches = Vec::new();
            world
                .answered(shared_sites(&sites, &mut batches, five_below))
                .expect("every ask answered");
            assert_eq!(
                batches.into_iter().flatten().collect::<Vec<_>>(),
                [
                    ("/root/src/lib.rs".to_owned(), 30, 0),
                    ("/root/src/other.rs".to_owned(), 30, 0)
                ],
                "{session} session"
            );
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
        assert_eq!(unqueried(&served, &queries), ["go", "python"]);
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

    /// An implements edge to a split trait reaches every piece of it. A later
    /// piece naming its own trait reaches the piece that was asked, its head;
    /// the trait naming itself is no edge; and a declaration nested in a piece
    /// reaches every piece but the one holding it.
    #[test]
    fn an_implementor_of_a_split_trait_reaches_every_piece_but_its_container() {
        let artifact = ArtifactRef::new("example/implements", "main").expect("artifact");
        let id = |name: &str| {
            hylla_model::NodeIdBuilder::new(&artifact)
                .segment(name)
                .build()
        };
        let piece = |name: &str, start, end, depth, named: bool| Symbol {
            id: id(name),
            name_at: named.then_some(start + 1),
            ..symbol(name, start, end, depth)
        };
        let home = [
            piece("Shape_0", 0, 100, 1, true),
            piece("Shape_1", 100, 200, 1, false),
            piece("Shape_2", 200, 300, 1, false),
            piece("Square", 220, 260, 2, true),
        ];
        let ids = |names: &[&str]| names.iter().copied().map(id).collect::<Vec<_>>();
        for (case, from, at, expected) in [
            (
                "an implementor in another file",
                "Circle",
                None,
                ids(&["Shape_0", "Shape_1", "Shape_2"]),
            ),
            ("a later piece", "Shape_1", Some(150), ids(&["Shape_0"])),
            ("the trait itself", "Shape_0", Some(50), Vec::new()),
            (
                "an implementor nested in a later piece",
                "Square",
                Some(230),
                ids(&["Shape_0", "Shape_1"]),
            ),
        ] {
            assert_eq!(
                implemented(&id(from), id("Shape_0"), Some(&home), at),
                expected,
                "{case}"
            );
        }
    }

    /// rust-analyzer names every impl block of a type, its own included, to
    /// a query at an inherent impl's header, and each block's header leads to
    /// the type: an inherent impl is implemented by nothing, so no query of
    /// one finds an implementor. A trait's implementors are still found,
    /// `Many` among them, whatever the chunks.
    #[test]
    fn an_inherent_impl_is_implemented_by_nothing() {
        // Two bytes a line, so line `n` is the one-byte span at `2 * n`.
        let line = |name: &str, n: u64, queryable: bool| Symbol {
            queryable,
            ..symbol(name, 2 * n, 2 * n + 1, 1)
        };
        let decls = vec![
            line("Many", 0, false),
            line("impl Many 1", 1, true),
            line("impl Many 2", 2, true),
            line("impl Many 3", 3, true),
            line("Shape", 4, true),
            line("Square", 5, false),
            line("impl Shape for Square", 6, false),
            line("impl Shape for Many", 7, false),
        ];
        let document = Arc::new(crate::lsp::documents::Document::new("x\n".repeat(40)));
        let queries: Vec<Query> = (1..=4u32)
            .map(|n| Query {
                node: decls[n as usize].id.clone(),
                path: "src/lib.rs".into(),
                document: Arc::clone(&document),
                line: n,
                character: 0,
                start: u64::from(n) * 2,
                end: u64::from(n) * 2 + 1,
            })
            .collect();
        let mut declared = LanguageSymbols::default();
        declared
            .files
            .insert("src/lib.rs".into(), (document, decls.clone()));
        let lines = |lines: &[u32]| -> Vec<SymbolLocation> {
            lines.iter().map(|&n| at("src/lib.rs", n, 0)).collect()
        };
        for in_flight in [1, 2, 4] {
            let in_flight = NonZeroUsize::new(in_flight).expect("nonzero");
            let mut progress = symbols::QueryProgress::new(PASS, "rust", queries.len());
            let answered = answered(
                Utf8Path::new("/root"),
                &queries,
                &declared,
                in_flight,
                &mut progress,
                |hop, asked| {
                    asked
                        .iter()
                        .map(|q| {
                            Ok(match (hop, q.line) {
                                (Hop::Implementation, 1..=3) => lines(&[1, 2, 3, 7]),
                                (Hop::Implementation, 4) => lines(&[6, 7]),
                                (Hop::Definition, 1..=3 | 7) => lines(&[0]),
                                (Hop::Definition, 6) => lines(&[5]),
                                (hop, n) => panic!("{hop:?} asked at line {n}"),
                            })
                        })
                        .collect()
                },
            )
            .expect("every ask answered");
            let found: Vec<(&NodeId, u32)> =
                answered.found.iter().map(|i| (&i.of, i.line)).collect();
            assert_eq!(
                found,
                [(&decls[4].id, 5), (&decls[4].id, 0)],
                "{in_flight} in flight: only Shape is implemented, by Square and Many"
            );
        }
    }

    /// A site inside the query's own declaration is followed only to take
    /// out what the query's own name refers to. A refusal there leaves the
    /// query's implementors as they were before that site was followed, and
    /// the pass goes on; any other failure there still fails the pass.
    #[test]
    fn a_refusal_at_the_querys_own_site_only_leaves_nothing_taken_out() {
        type Own = fn() -> Result<Vec<SymbolLocation>, LspError>;
        /// Query 3's implementor lines, or words its failure names.
        type Want = Result<&'static [u32], &'static str>;
        let cases: [(&str, Own, Want); 3] = [
            ("answered", || Ok(vec![at("src/lib.rs", 40, 0)]), Ok(&[])),
            ("refused", || Err(refused()), Ok(&[40])),
            (
                "closed",
                || {
                    Err(LspError::Closed {
                        method: "textDocument/definition".to_owned(),
                    })
                },
                Err("Server(Closed"),
            ),
        ];
        let world = World::new();
        for (name, own, want) in cases {
            // Query 3 names its own header at line 13 and an implementor at
            // line 30, declared at line 40.
            let answered = world.answered(|hop, asked| {
                asked
                    .iter()
                    .map(|q| match (hop, q.line) {
                        (Hop::Implementation, 3) => Ok(vec![below(q, 10), below(q, 27)]),
                        (Hop::Definition, 13) => own(),
                        _ => Ok(vec![below(q, 10)]),
                    })
                    .collect()
            });
            match (answered, want) {
                (Ok(answered), Ok(three)) => {
                    let found: Vec<(&NodeId, u32)> =
                        answered.found.iter().map(|i| (&i.of, i.line)).collect();
                    let want: Vec<(&NodeId, u32)> = world
                        .queries
                        .iter()
                        .zip(0u32..)
                        .flat_map(|(q, n)| {
                            let lines = if n == 3 { three.to_vec() } else { vec![20 + n] };
                            lines.into_iter().map(move |line| (&q.node, line))
                        })
                        .collect();
                    assert_eq!(found, want, "{name}");
                }
                (Err(failure), Err(named)) => {
                    assert!(
                        format!("{failure:?}").contains(named),
                        "{name}: {failure:?}"
                    );
                }
                (answered, _) => panic!("{name}: {:?}", answered.map(|a| a.found.len())),
            }
        }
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
