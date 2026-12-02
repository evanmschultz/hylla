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

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::Duration;

use bage::lsp::{CallTarget, Client, LspError, PositionQuery, SymbolLocation};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, ExternalCall, Node, NodeId, Scope, Snapshot,
    SnapshotWindow,
};
use serde::Serialize;
use thiserror::Error;

use crate::embedding::EmbeddingUnits;
use crate::lsp::documents::{Document, Documents};
use crate::lsp::ready::{NotReady, ReadyGates};
use crate::lsp::session::{LspSessions, SessionOutput, SessionScope};
use crate::lsp::symbols::{self, ByLanguage, ContainmentDepth, Plan, SymbolError};

/// Provenance of every edge this pass builds.
pub const LSP_CALLS_PROVENANCE: &str = "lsp.call_hierarchy@0.1.0";

/// What [`CallEdgeError::TimedOut`] says: which server, about which file, and
/// which declared bound expired; what that bound expiring means; and the
/// command that declares a longer one.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize)]
#[error(
    "`{language}` server `{command}` did not answer {request} for {path} within the declared \
     {} = {} ms{}. Nothing was published. {} If it is still loading, declare a longer bound: {}. \
     Last seen: {cause}",
    Declared(bound, language, *own_bound),
    after.as_millis(),
    per_attempt.map_or_else(String::new, |each| format!(
        ", each attempt waiting at most {} = {} ms",
        Declared("call_timeout_ms", language, *own_bound),
        each.as_millis()
    )),
    Meaning(bound, *still_loading),
    Fix(bound, language, *own_bound)
)]
pub struct ServerTimedOut {
    /// Parser language name.
    pub language: String,
    /// Executable as declared.
    pub command: String,
    /// Root-relative file the unanswered request was about.
    pub path: Utf8PathBuf,
    /// What was asked: the readiness probe or the request method.
    pub request: String,
    /// The declared session bound that expired, by its settings name.
    pub bound: &'static str,
    /// The declared value of `bound`.
    #[serde(rename = "after_ms", serialize_with = "millis")]
    pub after: Duration,
    /// For a query deadline, the declared `call_timeout_ms`: an attempt
    /// unanswered that long is abandoned and asked again, so a server slower
    /// than it fails however long the deadline is.
    #[serde(rename = "per_attempt_ms", serialize_with = "optional_millis")]
    pub per_attempt: Option<Duration>,
    /// Whether the server still said it was loading when the bound ran out:
    /// its declared ready signal never held. Time can cure that; a probe that
    /// never left its file, with the signal held, it cannot.
    pub still_loading: bool,
    /// Whether `bound` is declared by the server's own declaration
    /// (`query_bounds`) rather than the session-wide `lsp.session_bounds`, so
    /// the message points at the setting that really holds it.
    #[serde(rename = "declared_by_server")]
    pub own_bound: bool,
    /// bage's refusal, verbatim.
    pub cause: String,
}

/// Where a bound is declared, as its settings name.
struct Declared<'a>(&'a str, &'a str, bool);

impl std::fmt::Display for Declared<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(bound, language, own) = self;
        if *own {
            write!(f, "`{language}` server declaration's query_bounds.{bound}")
        } else {
            write!(f, "lsp.session_bounds.{bound}")
        }
    }
}

/// The command that declares a longer `bound` where it is declared.
struct Fix<'a>(&'a str, &'a str, bool);

impl std::fmt::Display for Fix<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(bound, language, own) = self;
        if *own {
            write!(
                f,
                "`hylla lsp add {language} … --query-bounds '{{\"call_timeout_ms\": <ms>, \
                 \"query_deadline_ms\": <ms>}}'`, with the rest of its declaration as `hylla lsp \
                 list` shows it"
            )
        } else {
            write!(
                f,
                "`hylla settings set lsp.session_bounds '{{\"{bound}\": <ms>}}'`"
            )
        }
    }
}

/// What one expired bound says about the server, so the message names the
/// likely cause rather than blaming the machine.
struct Meaning<'a>(&'a str, bool);

impl std::fmt::Display for Meaning<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            "ready_deadline_ms" if self.1 => f.write_str(
                "The server was still loading its project when the bound ran out: its own \
                 ready signal never said it had finished. A first ingest of a branch builds \
                 the project's build scripts and proc macros, kept for the next ingest of the \
                 same branch, so a later ingest loads faster.",
            ),
            "ready_deadline_ms" => f.write_str(
                "The server never showed that it had loaded a project holding this file: no name \
                 used there was followed out of the file, or its ready signal never held. Most \
                 often the file belongs to a project the server was not told to load, such as a \
                 workspace nested below the ingest root that is not among the server's linked \
                 projects (`hylla lsp list` shows the declaration); waiting longer does not cure \
                 that.",
            ),
            _ => f.write_str(
                "The server is running but did not answer this request. It may still be \
                 indexing a large project, or be unable to answer for this file.",
            ),
        }
    }
}

/// What [`CallEdgeError::NotReady`] says: which server, about which file and
/// request, which declared ready signal did not hold, how often the server
/// withdrew it, and the declared bound that ran out with the command that
/// declares a longer one.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize)]
#[error(
    "`{language}` server `{command}` never answered {request} for {path} while ready within the \
     declared {} = {} ms: {}. It withdrew its ready signal {withdrawals} \
     time(s) while the pass ran. A server that is reloading its project answers incompletely, so \
     nothing it answered meanwhile was taken. Nothing was published. A reload of a large project \
     on a loaded machine can outlast the bound: declare a longer one with {}. Last seen: {cause}",
    Declared(bound, language, *own_bound),
    after.as_millis(),
    signal.as_deref().map_or_else(
        || "every declared ready signal held at the end, but one was withdrawn while the last \
            answer was on its way"
            .to_owned(),
        |signal| format!("its declared ready signal {signal} did not hold")
    ),
    Fix(bound, language, *own_bound)
)]
pub struct ServerNotReady {
    /// Parser language name.
    pub language: String,
    /// Executable as declared.
    pub command: String,
    /// Root-relative file the unanswered request was about.
    pub path: Utf8PathBuf,
    /// The request method, quoted.
    pub request: String,
    /// The declared ready signal that did not hold when the bound ran out, as
    /// its method and the params it waits for; `None` when every signal held
    /// then and the last answer was refused for a withdrawal on its way.
    pub signal: Option<String>,
    /// The latest params the server sent for that signal, as JSON text.
    pub latest: Option<String>,
    /// How many times the server withdrew its ready signal while the batch
    /// this request belongs to ran.
    pub withdrawals: u64,
    /// The declared session bound that ran out, by its settings name.
    pub bound: &'static str,
    /// The declared value of `bound`.
    #[serde(rename = "after_ms", serialize_with = "millis")]
    pub after: Duration,
    /// Whether `bound` is declared by the server's own declaration
    /// (`query_bounds`) rather than the session-wide `lsp.session_bounds`.
    #[serde(rename = "declared_by_server")]
    pub own_bound: bool,
    /// bage's refusal, verbatim.
    pub cause: String,
}

impl ServerNotReady {
    /// The refusal `source` is when a query found no moment its server was
    /// ready within the declared query bound; `None` for any other failure.
    /// `path` is the root-relative file the query was about; `own_bound`
    /// whether the server's own declaration holds that bound.
    pub(crate) fn of(
        language: &str,
        command: &str,
        path: Utf8PathBuf,
        source: &LspError,
        own_bound: bool,
    ) -> Option<Box<Self>> {
        let LspError::NotReadyDeadline {
            method,
            after,
            signal,
            latest,
            withdrawals,
            ..
        } = source
        else {
            return None;
        };
        Some(Box::new(Self {
            language: language.to_owned(),
            command: command.to_owned(),
            path,
            request: format!("`{method}`"),
            signal: signal
                .as_ref()
                .map(|s| format!("`{}` {}", s.method, s.when)),
            latest: latest.as_ref().map(|params| params.to_string()),
            withdrawals: *withdrawals,
            bound: "query_deadline_ms",
            after: *after,
            own_bound,
            cause: source.to_string(),
        }))
    }

    /// [`Self::of`] for a pass that asks about files under `root`, the
    /// directory its server was opened at: the file is the one the server was
    /// asked about, made root-relative.
    pub(crate) fn of_pass(
        language: &str,
        command: &str,
        root: &Utf8Path,
        source: &LspError,
        own_bound: bool,
    ) -> Option<Box<Self>> {
        let LspError::NotReadyDeadline { path, .. } = source else {
            return None;
        };
        let path = Utf8Path::new(path);
        let path = path.strip_prefix(root).unwrap_or(path).to_owned();
        Self::of(language, command, path, source, own_bound)
    }
}

/// A bound as the milliseconds it is declared in.
fn millis<S: serde::Serializer>(after: &Duration, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_u128(after.as_millis())
}

fn optional_millis<S: serde::Serializer>(
    after: &Option<Duration>,
    to: S,
) -> Result<S::Ok, S::Error> {
    match after {
        Some(after) => millis(after, to),
        None => to.serialize_none(),
    }
}

/// The call pass could not build its edges.
#[derive(Debug, Error)]
pub enum CallEdgeError {
    /// Missing toolchains cannot be repaired by a longer deadline.
    #[error(transparent)]
    MissingExecutable(Box<crate::lsp::session::MissingServerExecutable>),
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
    /// A server did not answer within a declared time bound.
    ///
    /// Its own variant because the remedy differs from every other refusal: the
    /// ingested code is not at fault, and waiting longer or on a quieter
    /// machine can succeed. Read as an empty answer it would publish a graph
    /// with no `calls` edges, which nothing downstream could tell from code
    /// that calls nothing.
    #[error(transparent)]
    TimedOut(Box<ServerTimedOut>),
    /// A server stopped saying it was ready — it was reloading its project —
    /// and did not say so again, with an answer, within the declared query
    /// bound.
    ///
    /// Its own variant because its cause differs from a silent server: the
    /// server answered, but only while its own ready signal said its answers
    /// may be incomplete, so none of them was taken. Time can cure it.
    #[error(transparent)]
    NotReady(Box<ServerNotReady>),
    /// A server refused or failed a readiness probe or call-hierarchy query
    /// for a reason other than time.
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
    /// Units the server, while ready, placed no call-hierarchy item at,
    /// sorted: never asked for their calls.
    pub unplaced: Vec<NodeId>,
}

/// One outgoing call as the server reported it: the caller unit queried, where
/// the call appears in that unit's own file, and the callee's name,
/// description and name position.
pub(crate) struct Callee {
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
    /// The callee as data on its caller, every path inside `root` written
    /// relative to it. `root` is the workspace this run's server was opened at,
    /// which differs per run and per machine, and a server can name a callee by
    /// its file (a dynamically imported module), not only place it there.
    fn external(&self, root: &Utf8Path) -> ExternalCall {
        ExternalCall {
            name: root_relative(root, &self.name),
            detail: root_relative(root, &self.detail),
            path: root_relative(root, &self.path),
            line: self.line,
            character: self.character,
        }
    }
}

/// `text` with every absolute path inside `root` made relative to it.
fn root_relative(root: &Utf8Path, text: &str) -> String {
    let inside = format!("{}/", root.as_str().trim_end_matches('/'));
    text.replace(&inside, "")
}

/// Asks every session for the outgoing calls of its language's declared units
/// and joins the answers onto `nodes`.
///
/// `root` is the absolute directory the servers were opened at, holding the
/// same bytes `documents` reads. Each server first passes its readiness gate
/// (`ready`): an empty call list from a server that has not loaded the
/// project would otherwise read as "calls nothing". Every server waits on its
/// own gate at once, and is asked as soon as it passes: this is the servers'
/// warm-up, and later passes pass the same gates at once.
///
/// # Errors
/// [`CallEdgeError`] naming the node, file, or server that failed.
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
    depth: &ContainmentDepth,
) -> (Duration, Result<CallEdges, CallEdgeError>) {
    let served: HashSet<String> = sessions.languages().map(str::to_owned).collect();
    let plan = match plan(&served, units, documents, names, nodes, depth) {
        Ok(plan) => Arc::new(plan),
        Err(e) => return (Duration::ZERO, Err(e)),
    };
    let (warm_up, answers) = ask(sessions, &plan, root, parallelism, in_flight, ready).await;
    let session_call_timeout = sessions.call_timeout();
    (
        warm_up,
        fold(
            &plan,
            answers,
            root,
            session_call_timeout,
            artifact,
            version,
        ),
    )
}

/// What the pass asks each served language, and the units its answers
/// resolve onto. Built without a server.
pub(crate) struct CallsPlan {
    by_language: ByLanguage,
    queries: BTreeMap<String, Plan>,
    unnamed_units: Vec<NodeId>,
}

/// Plans the pass: every declared callable of a `served` language, at its
/// own name.
///
/// # Errors
/// [`CallEdgeError::Symbols`] when the units cannot be gathered;
/// [`CallEdgeError::NoCallHierarchyKinds`] for a served language that holds
/// units but declares no call-hierarchy kind.
pub(crate) fn plan(
    served: &HashSet<String>,
    units: &EmbeddingUnits,
    documents: &Documents,
    names: &HashMap<NodeId, u64>,
    nodes: &[Node],
    depth: &ContainmentDepth,
) -> Result<CallsPlan, CallEdgeError> {
    // Every unit resolves an answer; only a declared callable is asked. A type
    // is a unit too, and gopls refuses it outright ("X is not a function")
    // rather than answering it empty.
    let mut by_language = symbols::collect(
        served,
        units,
        documents,
        names,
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
    let (queries, unnamed_units) = symbols::plan(&mut by_language);
    Ok(CallsPlan {
        by_language,
        queries,
        unnamed_units,
    })
}

/// What one session answered: the callees, and the units its ready server
/// placed no item at.
pub(crate) type Asked = (Vec<Callee>, Vec<NodeId>);

impl CallsPlan {
    /// One session's share of the pass, on the blocking pool: its gate, then
    /// every planned unit in the files it answers for.
    pub(crate) fn ask_session(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        root: &Utf8Path,
        ready: &ReadyGates,
        in_flight: NonZeroUsize,
    ) -> Result<Asked, Failed> {
        let Some(plan) = self.queries.get(scope.language()) else {
            return Ok((Vec::new(), Vec::new()));
        };
        outgoing(client, root, scope, &plan.within(scope), ready, in_flight)
    }
}

/// Every session waits on its own gate at once, then asks its share of
/// `plan` in one of `parallelism` slots. Returns the warm-up, the wall time
/// until the last server was ready, and one output per session, in language
/// order.
pub(crate) async fn ask(
    sessions: &mut LspSessions,
    plan: &Arc<CallsPlan>,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    in_flight: NonZeroUsize,
    ready: &Arc<ReadyGates>,
) -> (Duration, Vec<SessionOutput<Result<Asked, Failed>>>) {
    let absolute = root.to_owned();
    let started = std::time::Instant::now();
    let loading: Arc<std::sync::Mutex<BTreeSet<String>>> = Arc::new(std::sync::Mutex::new(
        sessions.scopes().map(|s| s.label().to_owned()).collect(),
    ));
    let reporter = still_loading(Arc::clone(&loading), sessions.ready_deadline(), started);
    let answers = {
        let plan = Arc::clone(plan);
        let waiting = Arc::clone(ready);
        let ready = Arc::clone(ready);
        let wait_root = absolute.clone();
        let loading = Arc::clone(&loading);
        sessions
            .run_each_ready(
                parallelism,
                move |scope, client| {
                    let outcome = waiting.wait(scope, client, &wait_root, None);
                    tracing::info!(
                        server = scope.label(),
                        elapsed_ms = started.elapsed().as_millis() as u64,
                        ready = outcome.is_ok(),
                        "language server warm-up ended"
                    );
                    loading
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .remove(scope.label());
                    outcome
                },
                move |scope, client| plan.ask_session(scope, client, &absolute, &ready, in_flight),
            )
            .await
    };
    reporter.abort();
    let warm_up = answers
        .iter()
        .map(|answer| answer.output.0)
        .max()
        .unwrap_or_default();
    let answers = answers
        .into_iter()
        .map(|answer| answer.map(|(_, asked)| asked))
        .collect();
    (warm_up, answers)
}

/// Turns the sessions' answers into the pass's edges and the calls it
/// records on their callers. Asks nothing: the first failed session, in the
/// order given, fails the pass. `session_call_timeout` is the session-wide
/// per-request wait, named in a time-bound refusal.
///
/// # Errors
/// [`CallEdgeError`] naming the server that failed, or a position outside
/// its file.
pub(crate) fn fold(
    plan: &CallsPlan,
    answers: Vec<SessionOutput<Result<Asked, Failed>>>,
    root: &Utf8Path,
    session_call_timeout: Duration,
    artifact: &ArtifactRef,
    version: Snapshot,
) -> Result<CallEdges, CallEdgeError> {
    let CallsPlan {
        by_language,
        unnamed_units,
        ..
    } = plan;
    let mut pairs: BTreeSet<(NodeId, NodeId)> = BTreeSet::new();
    let mut external: BTreeMap<NodeId, BTreeSet<ExternalCall>> = BTreeMap::new();
    let mut record_external = |from: &NodeId, callee: &Callee| {
        external
            .entry(from.clone())
            .or_default()
            .insert(callee.external(root));
    };
    let mut unplaced: Vec<NodeId> = Vec::new();
    for answer in answers {
        let query_bounds = answer.query_bounds;
        let (callees, placed_nowhere) = answer.output.map_err(|failed| {
            refusal_with_hint(
                &answer.language,
                &answer.command,
                answer.install_hint.as_deref(),
                failed,
                session_call_timeout,
                query_bounds,
            )
        })?;
        unplaced.extend(placed_nowhere);
        let Some(units) = by_language.get(&answer.language) else {
            callees
                .iter()
                .for_each(|callee| record_external(&callee.from, callee));
            continue;
        };
        for callee in callees {
            let from = calling_unit(&callee, units);
            let Some((path, (document, file_units))) = Utf8Path::new(&callee.path)
                .strip_prefix(root)
                .ok()
                .and_then(|rel| units.files.get_key_value(rel))
            else {
                record_external(&from, &callee);
                continue;
            };
            let byte = document
                .byte_offset(callee.line, callee.character)
                .map_err(|e| CallEdgeError::Position {
                    language: answer.language.clone(),
                    path: path.clone(),
                    line: callee.line,
                    character: callee.character,
                    cause: e.to_string(),
                })? as u64;
            let Some(target) = symbols::innermost(file_units, byte) else {
                record_external(&from, &callee);
                continue;
            };
            // Only a TRUE self-loop is recursion, so this is judged against the
            // unit the call is ATTRIBUTED to. A later piece calling its own
            // head is a real dependency: without the edge that piece computes
            // dependency level 0 and is never re-summarised when the head
            // changes.
            if target.id != from {
                pairs.insert((from, target.id.clone()));
            }
        }
    }

    let scope = Scope::Artifact(artifact.clone());
    unplaced.sort();
    Ok(CallEdges {
        unplaced,
        edges: pairs
            .into_iter()
            .map(|(from, to)| calls_edge(from, to, &scope, version))
            .collect(),
        external: external
            .into_iter()
            .map(|(from, calls)| (from, calls.into_iter().collect()))
            .collect(),
        unnamed_units: unnamed_units.clone(),
    })
}

/// Why one server's share of the pass failed: a server failure and the
/// root-relative file being asked about when it happened. bage's time-bound
/// errors name a request method but not always a file, and a refusal a user
/// can act on names both.
pub(crate) type Failed = NotReady;

/// Binds a file to whatever its request fails with.
fn about(path: &Utf8Path) -> impl Fn(LspError) -> Failed + '_ {
    move |source| NotReady {
        path: path.to_owned(),
        source: Box::new(source),
    }
}

/// Says, at each twentieth of the declared ready deadline, which servers are
/// still loading their projects and how much of the deadline has gone, until
/// none is: a warm-up that runs for minutes otherwise reads as a hang.
fn still_loading(
    loading: Arc<std::sync::Mutex<BTreeSet<String>>>,
    deadline: Duration,
    started: std::time::Instant,
) -> tokio::task::JoinHandle<()> {
    let every = (deadline / 20).max(Duration::from_millis(1));
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        tick.tick().await;
        loop {
            tick.tick().await;
            let waiting: Vec<String> = loading
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .cloned()
                .collect();
            if waiting.is_empty() {
                break;
            }
            tracing::info!(
                loading = ?waiting,
                elapsed_s = started.elapsed().as_secs(),
                ready_deadline_s = deadline.as_secs(),
                "language servers still loading their projects ({} of {} s of the declared \
                 lsp.session_bounds.ready_deadline_ms): {}",
                started.elapsed().as_secs(),
                deadline.as_secs(),
                waiting.join(", ")
            );
        }
    })
}

/// The typed refusal for one server's failure: an expired declared bound is
/// told apart from every other cause, because only it is cured by time, and a
/// server that stayed not ready is told apart from one that stayed silent.
fn refusal_with_hint(
    language: &str,
    command: &str,
    install_hint: Option<&str>,
    failed: Failed,
    session_call_timeout: Duration,
    own: Option<crate::lsp::detect::QueryBounds>,
) -> CallEdgeError {
    let NotReady { path, source } = failed;
    if let Some(missing) =
        crate::lsp::session::MissingServerExecutable::of(language, command, install_hint, &source)
    {
        return CallEdgeError::MissingExecutable(missing);
    }
    // The limits the session really ran under: the server's own when its
    // declaration carries them, else the session-wide ones.
    let call_timeout = own.map_or(session_call_timeout, |b| b.call_timeout);
    if let Some(not_ready) =
        ServerNotReady::of(language, command, path.clone(), &source, own.is_some())
    {
        return CallEdgeError::NotReady(not_ready);
    }
    // Every call question is asked at a callable's own name, or at the item
    // the server itself prepared there, so a ready server's refusal is a
    // wrong position or a broken server, never "calls nothing": it fails the
    // pass, naming the file, and is not mistaken for a timeout.
    if let LspError::Refused {
        method,
        code,
        message,
    } = *source
    {
        let code = code
            .map(|c| format!(" (JSON-RPC code {c})"))
            .unwrap_or_default();
        return CallEdgeError::Query {
            language: language.to_owned(),
            command: command.to_owned(),
            cause: format!(
                "the calls pass asked `{method}` about {path} and the server, which had said it \
                 was ready, refused: {message}{code}. A ready server's refusal is its final \
                 answer, so it was asked once and not again. The calls pass has no gap to report \
                 it under, so the ingest stops here and nothing was published."
            ),
        };
    }
    let cause = source.to_string();
    let expired = match *source {
        // One declared bound covers both halves of the readiness gate; which
        // half ran out decides what the refusal says: a signal that never held
        // is a server still loading, a probe that never resolved one that
        // loaded something else.
        LspError::ReadySignalDeadline { after, .. } => Some((
            "the readiness probe".to_owned(),
            "ready_deadline_ms",
            after,
            None,
            true,
        )),
        LspError::ReadyProbeDeadline { after, .. }
        | LspError::ReadyProbesDeadline { after, .. } => Some((
            "the readiness probe".to_owned(),
            "ready_deadline_ms",
            after,
            None,
            false,
        )),
        // A single unanswered call is retried by bage and only ever surfaces
        // as this deadline.
        LspError::QueryDeadline { method, after, .. } => Some((
            format!("`{method}`"),
            "query_deadline_ms",
            after,
            Some(call_timeout),
            false,
        )),
        _ => None,
    };
    match expired {
        Some((request, bound, after, per_attempt, still_loading)) => {
            CallEdgeError::TimedOut(Box::new(ServerTimedOut {
                language: language.to_owned(),
                command: command.to_owned(),
                path,
                request,
                bound,
                after,
                per_attempt,
                still_loading,
                // The readiness bound is always session-wide.
                own_bound: own.is_some() && bound != "ready_deadline_ms",
                cause,
            }))
        }
        None => CallEdgeError::Query {
            language: language.to_owned(),
            command: command.to_owned(),
            cause,
        },
    }
}

/// Asks the server for the call-hierarchy items at `queries`' declaration
/// names, up to `in_flight` at once; one outcome per query, in order.
fn prepare(
    client: &mut Client,
    root: &Utf8Path,
    queries: &[&symbols::Query],
    in_flight: NonZeroUsize,
) -> Vec<Result<Vec<CallTarget>, LspError>> {
    let paths: Vec<Utf8PathBuf> = queries.iter().map(|q| root.join(&q.path)).collect();
    let asks: Vec<PositionQuery<'_>> = queries
        .iter()
        .zip(&paths)
        .map(|(query, path)| PositionQuery {
            path: path.as_str(),
            content: query.document.text(),
            line: query.line,
            character: query.character,
        })
        .collect();
    client.prepare_call_hierarchy_many(&asks, in_flight)
}

/// Queues every item of `found` that names `query`'s own declaration, to be
/// asked for its outgoing calls.
fn keep_declared<'q>(
    query: &'q symbols::Query,
    found: Vec<CallTarget>,
    root: &Utf8Path,
    asking: &mut Vec<&'q symbols::Query>,
    targets: &mut Vec<CallTarget>,
) -> Result<(), Failed> {
    let failed = about(&query.path);
    for target in found {
        if declares(query, root, query.document.as_ref(), &target.location).map_err(&failed)? {
            asking.push(query);
            targets.push(target);
        }
    }
    Ok(())
}

/// Runs on the blocking pool: gate, then every query of one language.
/// Returns the callees, and the units a ready server placed no item at.
///
/// Up to `in_flight` requests are outstanding on the server at once; answers
/// are matched to their questions by request, so the edges are those a
/// one-at-a-time pass builds. The queries go in chunks so progress is still
/// reported while a large pass runs.
///
/// A declaration's own name with NO item is the ready server's own answer.
/// rust-analyzer reloads its workspace in the middle of a pass and, until it
/// is ready again, answers these questions with an empty success. bage takes
/// an answer only while the server's declared ready signal held from the ask
/// to the answer, and asks again otherwise, so an empty item here is code the
/// server's build configuration leaves out. It is returned, to be reported,
/// not dropped. A server with no declared signal cannot be told apart this
/// way, and the report names it.
fn outgoing(
    client: &mut Client,
    root: &Utf8Path,
    scope: &SessionScope,
    plan: &Plan,
    ready: &ReadyGates,
    in_flight: NonZeroUsize,
) -> Result<(Vec<Callee>, Vec<NodeId>), Failed> {
    let Some(first) = plan.queries.first() else {
        return Ok((Vec::new(), Vec::new()));
    };
    ready.wait(scope, client, root, Some(&first.probe()))?;
    let mut callees = Vec::new();
    let mut unplaced = Vec::new();
    let mut progress = symbols::QueryProgress::new("calls", scope.label(), plan.queries.len());
    for chunk in plan
        .queries
        .chunks(symbols::chunk_len(plan.queries.len(), in_flight))
    {
        let mut asking: Vec<&symbols::Query> = Vec::new();
        let mut targets: Vec<CallTarget> = Vec::new();
        let all: Vec<&symbols::Query> = chunk.iter().collect();
        for (query, answer) in all.iter().zip(prepare(client, root, &all, in_flight)) {
            let found = answer.map_err(about(&query.path))?;
            if found.is_empty() {
                unplaced.push(query.node.clone());
            } else {
                keep_declared(query, found, root, &mut asking, &mut targets)?;
            }
        }
        let answers = client.outgoing_calls_many(&targets, in_flight);
        for (query, calls) in asking.into_iter().zip(answers) {
            let failed = about(&query.path);
            let caller = query.document.as_ref();
            for call in calls.map_err(&failed)? {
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
                        caller
                            .byte_offset(site.start_line, site.start_char)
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
        chunk.iter().for_each(|_| progress.tick());
    }
    // How often the server stopped being ready is what decides whether the
    // declared query bound is long enough, and nothing else records it.
    tracing::info!(
        server = scope.label(),
        queries = plan.queries.len(),
        unplaced = unplaced.len(),
        ready_withdrawals = client.ready_withdrawals(),
        "call pass ended"
    );
    Ok((callees, unplaced))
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
/// re-summarises the wrong thing.
///
/// # Errors
/// The server named a position the file it was given does not have. Raised,
/// never read as a "no": a parse failure that looked like an absent declaration
/// is how the fabricated edge this test exists to stop went unseen.
fn declares(
    query: &symbols::Query,
    root: &Utf8Path,
    caller: &Document,
    at: &SymbolLocation,
) -> Result<bool, LspError> {
    if Utf8Path::new(&at.path).strip_prefix(root).ok() != Some(query.path.as_path()) {
        return Ok(false);
    }
    let byte = caller.byte_offset(at.start_line, at.start_char)? as u64;
    Ok((query.start..query.end).contains(&byte))
}

/// The unit whose BYTES hold the call, not the one that was QUERIED.
///
/// A split unit is queried only at its head — the pieces below it carry no
/// declaration name for a server to prepare at — so attributing by query would
/// leave every piece but the first depending on nothing, computing dependency
/// level 0 and never re-summarising when its callee changes.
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
                Arc::new(Document::new(String::new())),
                vec![
                    Symbol {
                        id: unit("wide_0"),
                        start: 0,
                        end: 100,
                        name_at: Some(7),
                        depth: 1,
                        queryable: true,
                    },
                    Symbol {
                        id: unit("wide_1"),
                        start: 100,
                        end: 200,
                        name_at: None,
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

    /// Every field the server wrote a workspace path into is stored relative to
    /// the root, and a path outside it is kept as the server reported it.
    #[test]
    fn an_external_callee_carries_no_workspace_path() {
        let root = Utf8Path::new("/data/lsp-workspaces/41-0");
        let mut module = callee(None);
        module.name = "/data/lsp-workspaces/41-0/src/data.json".to_owned();
        module.detail = "import(\"/data/lsp-workspaces/41-0/src/data.json\")".to_owned();
        module.path = "/data/lsp-workspaces/41-0/src/data.json".to_owned();
        let stored = module.external(root);
        assert_eq!(stored.name, "src/data.json");
        assert_eq!(stored.detail, "import(\"src/data.json\")");
        assert_eq!(stored.path, "src/data.json");

        let std_callee = callee(None).external(root);
        assert_eq!(
            std_callee.path, "/root/other.rs",
            "outside the root: as reported"
        );
        assert_eq!(std_callee.name, "helper");
    }

    fn not_ready_deadline(signal: Option<bage::lsp::ReadySignal>) -> Failed {
        NotReady {
            path: Utf8PathBuf::from("src/lib.rs"),
            source: Box::new(LspError::NotReadyDeadline {
                method: "textDocument/prepareCallHierarchy".to_owned(),
                path: "/root/src/lib.rs".to_owned(),
                after: Duration::from_millis(45_000),
                signal: signal.map(Box::new),
                latest: Some(Box::new(serde_json::json!({"quiescent": false}))),
                withdrawals: 3,
            }),
        }
    }

    /// A server that stayed not ready past the query bound is its own typed
    /// refusal, naming the request, the signal, the bound and the setting
    /// that declares it, never the generic query failure.
    #[test]
    fn a_server_not_ready_by_the_query_deadline_is_its_own_refusal() {
        let signal = bage::lsp::ReadySignal {
            method: "experimental/serverStatus".to_owned(),
            when: serde_json::json!({"quiescent": true}),
            mode: bage::lsp::ReadyMode::Latest,
        };
        let refused = refusal_with_hint(
            "rust",
            "rust-analyzer",
            None,
            not_ready_deadline(Some(signal)),
            Duration::from_secs(30),
            None,
        );
        let CallEdgeError::NotReady(not_ready) = &refused else {
            panic!("expected the not-ready refusal, got {refused:?}");
        };
        assert_eq!(
            (
                not_ready.path.as_str(),
                not_ready.request.as_str(),
                not_ready.bound,
                not_ready.after,
                not_ready.withdrawals,
            ),
            (
                "src/lib.rs",
                "`textDocument/prepareCallHierarchy`",
                "query_deadline_ms",
                Duration::from_millis(45_000),
                3,
            )
        );
        assert_eq!(
            not_ready.signal.as_deref(),
            Some(r#"`experimental/serverStatus` {"quiescent":true}"#)
        );
        assert_eq!(not_ready.latest.as_deref(), Some(r#"{"quiescent":false}"#));
        let told = refused.to_string();
        for needle in [
            "`rust-analyzer`",
            "`textDocument/prepareCallHierarchy` for src/lib.rs",
            "lsp.session_bounds.query_deadline_ms = 45000 ms",
            r#"its declared ready signal `experimental/serverStatus` {"quiescent":true} did not hold"#,
            "withdrew its ready signal 3 time(s)",
            r#"hylla settings set lsp.session_bounds '{"query_deadline_ms": <ms>}'"#,
        ] {
            assert!(told.contains(needle), "missing {needle:?} in {told}");
        }
    }

    /// With every signal holding at the end, the refusal says a withdrawal
    /// fell while the answer was on its way rather than naming a signal.
    #[test]
    fn a_withdrawal_while_the_answer_was_on_its_way_is_named() {
        let refused = refusal_with_hint(
            "rust",
            "rust-analyzer",
            None,
            not_ready_deadline(None),
            Duration::from_secs(30),
            None,
        );
        let CallEdgeError::NotReady(not_ready) = &refused else {
            panic!("expected the not-ready refusal, got {refused:?}");
        };
        assert_eq!(not_ready.signal, None);
        assert!(
            refused
                .to_string()
                .contains("one was withdrawn while the last answer was on its way"),
            "{refused}"
        );
    }

    /// A server whose declaration carries its own query limits is refused
    /// naming THOSE limits and that declaration, never the session-wide row
    /// it did not run under; the readiness bound stays session-wide.
    #[test]
    fn a_servers_own_query_limit_is_named_where_it_is_declared() {
        let own = Some(crate::lsp::detect::QueryBounds {
            call_timeout: Duration::from_secs(300),
            query_deadline: Duration::from_secs(300),
        });
        let expired = NotReady {
            path: Utf8PathBuf::from("src/lib.rs"),
            source: Box::new(LspError::QueryDeadline {
                method: "textDocument/definition".to_owned(),
                path: "/root/src/lib.rs".to_owned(),
                after: Duration::from_secs(300),
                last: "no response".to_owned(),
            }),
        };
        let refused = refusal_with_hint(
            "rust",
            "rust-analyzer",
            None,
            expired,
            Duration::from_secs(120),
            own,
        );
        let CallEdgeError::TimedOut(timed) = &refused else {
            panic!("expected the time-bound refusal, got {refused:?}");
        };
        assert_eq!(timed.per_attempt, Some(Duration::from_secs(300)));
        assert!(timed.own_bound);
        let told = refused.to_string();
        for needle in [
            "`rust` server declaration's query_bounds.query_deadline_ms = 300000 ms",
            "`rust` server declaration's query_bounds.call_timeout_ms = 300000 ms",
            "hylla lsp add rust … --query-bounds",
        ] {
            assert!(told.contains(needle), "missing {needle:?} in {told}");
        }
        assert!(!told.contains("lsp.session_bounds"), "{told}");

        let not_ready = refusal_with_hint(
            "rust",
            "rust-analyzer",
            None,
            not_ready_deadline(None),
            Duration::from_secs(120),
            own,
        );
        assert!(
            not_ready
                .to_string()
                .contains("`rust` server declaration's query_bounds.query_deadline_ms = 45000 ms"),
            "{not_ready}"
        );

        let probe = NotReady {
            path: Utf8PathBuf::from("src/lib.rs"),
            source: Box::new(LspError::ReadySignalDeadline {
                signal: Box::new(bage::lsp::ReadySignal {
                    method: "experimental/serverStatus".to_owned(),
                    when: serde_json::json!({"quiescent": true}),
                    mode: bage::lsp::ReadyMode::Latest,
                }),
                latest: None,
                after: Duration::from_secs(120),
                stderr: bage::lsp::StderrTail::default(),
            }),
        };
        let loading = refusal_with_hint(
            "rust",
            "rust-analyzer",
            None,
            probe,
            Duration::from_secs(120),
            own,
        );
        assert!(
            loading
                .to_string()
                .contains("lsp.session_bounds.ready_deadline_ms = 120000 ms"),
            "{loading}"
        );
    }

    /// A ready server's refusal of a call question fails the pass naming the
    /// file and the server's own words, never as a timeout.
    #[test]
    fn a_ready_servers_refusal_of_a_call_question_is_named_plainly() {
        let refused = refusal_with_hint(
            "go",
            "gopls",
            None,
            NotReady {
                path: Utf8PathBuf::from("pkg/a.go"),
                source: Box::new(LspError::Refused {
                    method: "textDocument/prepareCallHierarchy".to_owned(),
                    code: Some(0),
                    message: "X is not a function".to_owned(),
                }),
            },
            Duration::from_secs(120),
            None,
        );
        let CallEdgeError::Query { cause, .. } = &refused else {
            panic!("expected the query refusal, got {refused:?}");
        };
        for needle in [
            "`textDocument/prepareCallHierarchy` about pkg/a.go",
            "refused: X is not a function (JSON-RPC code 0)",
            "asked once",
        ] {
            assert!(cause.contains(needle), "missing {needle:?} in {cause}");
        }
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
            document: Arc::new(Document::new(String::new())),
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

    /// A classified RPC failure keeps its typed tool and declared server advice.
    #[test]
    fn missing_tool_rpc_keeps_typed_dependency_and_server_hint() {
        let script = r#"
import json, sys
while True:
    length = 0
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            sys.exit(0)
        if line == b'\r\n':
            break
        if line.lower().startswith(b'content-length:'):
            length = int(line.split(b':')[1])
    msg = json.loads(sys.stdin.buffer.read(length))
    method = msg.get('method')
    if method == 'exit':
        break
    if 'id' not in msg:
        continue
    if method == 'initialize':
        reply = {'result': {'capabilities': {'definitionProvider': True}}}
    elif method == 'shutdown':
        reply = {'result': None}
    else:
        reply = {'error': {'code': -32603, 'message': 'needed [compiler-tool] missing'}}
    body = json.dumps(dict(jsonrpc='2.0', id=msg['id'], **reply)).encode()
    sys.stdout.buffer.write(b'Content-Length: %d\r\n\r\n' % len(body) + body)
    sys.stdout.buffer.flush()
"#;
        let mut client =
            Client::new_stdio(&["python3".into(), "-u".into(), "-c".into(), script.into()])
                .expect("spawn");
        client
            .configure(bage::lsp::ClientConfig {
                missing_executable_patterns: vec![bage::lsp::MissingExecutablePattern {
                    prefix: "needed [".into(),
                    suffix: "] missing".into(),
                }],
                ..bage::lsp::ClientConfig::default()
            })
            .expect("configure");
        client.initialize("file:///work").expect("initialize");
        let failure = client
            .definition("/work/lib.rs", "fn main() {}", 0, 3)
            .expect_err("missing tool");
        client.close().expect("close");
        assert!(
            matches!(&failure, LspError::MissingExecutable { executable, .. } if executable == "compiler-tool")
        );
        let error = refusal_with_hint(
            "rust",
            "custom-server",
            Some("install-custom-server"),
            NotReady {
                path: Utf8PathBuf::from("lib.rs"),
                source: Box::new(failure),
            },
            Duration::from_secs(5),
            None,
        );
        assert!(matches!(&error, CallEdgeError::MissingExecutable(missing)
            if missing.command == "custom-server" && missing.executable == "compiler-tool"));
        let message = error.to_string();
        assert!(
            message.contains("the server's declared install hint is `install-custom-server`"),
            "{message}"
        );
    }

    #[test]
    fn a_declaration_inside_the_queried_span_is_the_one_asked_about() {
        assert!(
            declares(
                &query(),
                Utf8Path::new("/root"),
                &Document::new("pub fn wide() {}\n".to_owned()),
                &at(0, 7)
            )
            .expect("a well-formed position resolves")
        );
    }

    #[test]
    fn a_declaration_outside_the_queried_span_answers_another_question() {
        let long = "x".repeat(200) + "\npub fn wide() {}\n";
        assert!(
            !declares(
                &query(),
                Utf8Path::new("/root"),
                &Document::new(long),
                &at(1, 7)
            )
            .expect("a well-formed position resolves")
        );
    }

    /// Bytes no position can be read in are refused when the document is
    /// read, naming the file — never handed to a pass whose every position
    /// in them would then read as "no declaration here", which is how the
    /// fabricated-edge class hid.
    #[test]
    fn a_file_whose_positions_cannot_be_read_is_refused_not_read_as_absent() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8Path::from_path(dir.path()).expect("utf8").to_owned();
        std::fs::write(root.join("lib.rs"), [b'p', b'u', b'b', 0xff, 0xfe]).expect("write");
        let documents = Documents::new(Arc::new(crate::source::SourceTree::dir(root)));
        let error = documents
            .get(Utf8Path::new("lib.rs"))
            .expect_err("malformed bytes are no document");
        assert!(
            matches!(&error, SymbolError::Read { path, .. } if path == "lib.rs"),
            "{error}"
        );
    }
}
