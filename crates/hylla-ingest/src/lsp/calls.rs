//! `calls` edges from each language server's call hierarchy.
//!
//! Every unit of a served language whose kind the language declares a
//! call-hierarchy kind is asked for its outgoing calls, at its name;
//! each callee the server names is attached to the unit declared at the
//! callee's name, in a file of any served language, and each call to the
//! innermost unit whose bytes hold its site. A callee outside every unit of the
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
use crate::lsp::imports::Deadlines;
pub use crate::lsp::ready::AskedAt;
use crate::lsp::ready::{GateAsked, NotReady, ReadyGates};
use crate::lsp::session::{LspSessions, SessionOutput, SessionScope};
use crate::lsp::symbols::{self, ByLanguage, ContainmentDepth, Plan, SymbolError};

/// Provenance of every edge this pass builds.
pub const LSP_CALLS_PROVENANCE: &str = "lsp.call_hierarchy@0.1.0";

/// What [`CallEdgeError::TimedOut`] says: which server, about which file, and
/// which declared bound expired; what that bound expiring means; and the
/// command that declares a longer one.
#[derive(Debug, Clone, PartialEq, Eq, Error, Serialize)]
#[error(
    "`{language}` server `{command}` did not answer {} within the declared {} = {} ms{}. Nothing \
     was published. {} If it is still loading, declare a longer bound: {}. {}: {cause}",
    About(request, *asked_at, path),
    Declared(bound, language, *own_bound),
    after.as_millis(),
    per_attempt.map_or_else(String::new, |each| format!(
        ", each attempt waiting at most {} = {} ms",
        Declared("call_timeout_ms", language, *own_bound),
        each.as_millis()
    )),
    Meaning(bound, *still_loading, *asked_at),
    Fix(bound, language, *own_bound),
    LastSeen(*asked_at)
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
    /// Which readiness gate asked, if one did; the message reads this, never
    /// the words of `request`. Not serialized: `request` already names it.
    #[serde(skip)]
    pub asked_at: AskedAt,
    /// The declared bound that expired, by its settings name.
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
    /// the message points at the setting that really holds it; the ready bound
    /// is the server's own only when its declaration names one.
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
            let ready = if *bound == "ready_deadline_ms" {
                ", \"ready_deadline_ms\": <ms>"
            } else {
                ""
            };
            write!(
                f,
                "`hylla lsp add {language} … --query-bounds '{{\"call_timeout_ms\": <ms>, \
                 \"query_deadline_ms\": <ms>{ready}}}'`, with the rest of its declaration as \
                 `hylla lsp list` shows it"
            )
        } else {
            write!(
                f,
                "`hylla settings set lsp.session_bounds '{{\"{bound}\": <ms>}}'`"
            )
        }
    }
}

/// What was asked, and about which file where the request does not name
/// its places itself: a readiness probe that names them may have asked in
/// several files.
struct About<'a>(&'a str, AskedAt, &'a Utf8Path);

impl std::fmt::Display for About<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(request, asked_at, path) = self;
        if *asked_at != AskedAt::Unnamed {
            write!(f, "{request} ({PROBED_STYLE})")
        } else {
            write!(f, "{request} for {path}")
        }
    }
}

/// How the probed places a gate names are written.
const PROBED_STYLE: &str = "lines and columns one-based, paths relative to the root";

/// How bage writes the places in its own words.
const BAGE_STYLE: &str = "lines and columns zero-based, paths absolute";

/// The label of bage's own words: where the message also names our probed
/// places, it says that bage writes places in another style.
struct LastSeen(AskedAt);

impl std::fmt::Display for LastSeen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0 == AskedAt::Unnamed {
            f.write_str("Last seen")
        } else {
            write!(f, "Last seen, in bage's words ({BAGE_STYLE})")
        }
    }
}

/// What one expired bound says about the server, given whether it said it
/// was still loading and what was asked, so the message names the likely
/// cause rather than blaming the machine.
struct Meaning<'a>(&'a str, bool, AskedAt);

impl std::fmt::Display for Meaning<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            "ready_deadline_ms" if self.1 => f.write_str(
                "The server was still loading its project when the bound ran out: its own \
                 ready signal never said it had finished. A first ingest of a branch builds \
                 the project's build scripts and proc macros, kept for the next ingest of the \
                 same branch, so a later ingest loads faster.",
            ),
            "ready_deadline_ms" if self.2 == AskedAt::OwnName => f.write_str(
                "The server gave no answer at the declaration's own name it was asked about \
                 within the bound, though a server that has loaded a project holding the file \
                 answers there at least with the declaration itself. It may still be loading \
                 without saying so, or the file belongs to a project it was not told to load \
                 (`hylla lsp list` shows the declaration).",
            ),
            "ready_deadline_ms" => f.write_str(
                "The server never showed that it had loaded a project holding the probed files: \
                 none of the probed places led out of its file within the bound. The first \
                 places probed use names that a project file declares. So the server most \
                 likely did not load the project that holds them: it was not told to load it \
                 (`hylla lsp list` shows the declaration), or its project config does not map \
                 the path alias or workspace package those names come through. Waiting longer \
                 does not cure that. It cures only a server that is still loading and has no \
                 ready signal to say so.",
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
    /// The declared bound that ran out, by its settings name.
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
    /// A server named a callee position on a line bage could not read as UTF-8
    /// text.
    /// A position past the end of the file is no error: bage clamps it to the
    /// end.
    #[error(
        "`{language}` server named {path}:{line}:{character}, on a line that is not UTF-8 text: {cause}"
    )]
    Position {
        /// Parser language name of the file named.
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
    /// Call positions already bound to graph units, by caller file.
    pub(super) resolved_sites: HashMap<Utf8PathBuf, HashSet<u64>>,
    /// Per calling unit, the distinct callees that lie outside every unit of
    /// the graph, sorted.
    pub external: BTreeMap<NodeId, Vec<ExternalCall>>,
    /// Units no position names to a server: no name occurs in their own
    /// span, and their server places no call item at their binding name
    /// (`let f = () => …`, an object key, an assignment).
    pub unnamed_units: Vec<NodeId>,
    /// Units the server, while ready, placed no call-hierarchy item at,
    /// sorted: never asked for their calls.
    pub unplaced: Vec<NodeId>,
    /// Units missing a preparation or outgoing answer, by reason.
    pub(crate) missed: BTreeMap<NodeId, &'static str>,
    pub(super) gap_sources: HashSet<NodeId>,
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

/// What the pass asks each served language, and the units its answers
/// resolve onto. Built without a server.
#[cfg_attr(test, derive(Default))]
pub(crate) struct CallsPlan {
    by_language: ByLanguage,
    queries: BTreeMap<String, Plan>,
    unnamed_units: Vec<NodeId>,
}

/// Plans the pass: every declared callable of a `served` language, at its
/// own name, and each function expression bound to a name
/// (`const f = () => …`) at that name, where its server places a call item
/// there.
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
    let (by_language, queries, unnamed_units) =
        plan_calls(served, units, documents, names, nodes, depth)?;
    Ok(CallsPlan {
        by_language,
        queries,
        unnamed_units,
    })
}

/// A ready server's empty preparation is distinct from a missing answer.
#[derive(Default)]
pub(crate) struct Asked {
    callees: Vec<Callee>,
    unplaced: Vec<NodeId>,
    missed: BTreeMap<NodeId, &'static str>,
}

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
        deadlines: &mut Deadlines,
    ) -> Result<Asked, Failed> {
        let Some(plan) = self.queries.get(scope.language()) else {
            return Ok(Asked::default());
        };
        outgoing(
            client,
            root,
            scope,
            &plan.within(scope),
            ready,
            in_flight,
            deadlines,
        )
    }
}

/// The servers' warm-up: every session waits on its own readiness gate at
/// once, before any pass asks it. An empty call list from a server that has
/// not loaded its project would otherwise read as "calls nothing". Each wait
/// is said as it ends, and while any server is still loading a reporter says
/// which; later passes pass the same gates at once. Dropping it stops the
/// reporter.
pub(crate) struct WarmUp {
    gate: Arc<Gate>,
    reporter: tokio::task::JoinHandle<()>,
}

/// One session's wait on its gate, as [`WarmUp`] runs it.
pub(crate) struct Gate {
    ready: Arc<ReadyGates>,
    root: Utf8PathBuf,
    loading: Arc<std::sync::Mutex<BTreeSet<String>>>,
    started: std::time::Instant,
}

impl WarmUp {
    /// Starts the warm-up of every session of `sessions`, opened at `root`.
    pub(crate) fn start(sessions: &LspSessions, ready: &Arc<ReadyGates>, root: &Utf8Path) -> Self {
        let started = std::time::Instant::now();
        let loading: Arc<std::sync::Mutex<BTreeSet<String>>> = Arc::new(std::sync::Mutex::new(
            sessions.scopes().map(|s| s.label().to_owned()).collect(),
        ));
        let reporter = still_loading(Arc::clone(&loading), sessions.ready_wait().clone(), started);
        Self {
            gate: Arc::new(Gate {
                ready: Arc::clone(ready),
                root: root.to_owned(),
                loading,
                started,
            }),
            reporter,
        }
    }

    /// The wait each session runs, on the blocking pool.
    pub(crate) fn gate(&self) -> Arc<Gate> {
        Arc::clone(&self.gate)
    }
}

impl Drop for WarmUp {
    fn drop(&mut self) {
        self.reporter.abort();
    }
}

impl Gate {
    /// Blocks until the server of `scope` is ready, or its declared bound
    /// runs out.
    ///
    /// # Errors
    /// [`Failed`] when the gate never opened.
    pub(crate) fn wait(&self, scope: &SessionScope, client: &mut Client) -> Result<(), Failed> {
        let outcome = self.ready.wait(scope, client, &self.root, None);
        tracing::info!(
            server = scope.label(),
            elapsed_ms = self.started.elapsed().as_millis() as u64,
            ready = outcome.is_ok(),
            "language server warm-up ended"
        );
        self.loading
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(scope.label());
        outcome
    }
}

/// Turns the sessions' answers into the pass's edges and the calls it
/// records on their callers. Asks nothing: the first failed session, in the
/// order given, fails the pass. `session_call_timeout` is the session-wide
/// per-request wait, named in a time-bound refusal.
///
/// # Errors
/// [`CallEdgeError`] naming the server that failed, or a position on a line
/// that is not UTF-8 text.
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
    let mut unplaced = Vec::new();
    let mut missed = BTreeMap::new();
    let mut resolved_sites = HashMap::<Utf8PathBuf, HashSet<u64>>::new();
    for answer in answers {
        let query_bounds = answer.query_bounds;
        let asked = answer.output.map_err(|failed| {
            refusal_with_hint(
                &answer.language,
                &answer.command,
                answer.install_hint.as_deref(),
                failed,
                session_call_timeout,
                query_bounds,
                root,
            )
        })?;
        unplaced.extend(asked.unplaced);
        missed.extend(asked.missed);
        for callee in asked.callees {
            match bind(by_language, &answer.language, root, &callee)? {
                Bound::Calls(from, to) => {
                    pairs.extend(to.into_iter().map(|to| (from.clone(), to)));
                }
                Bound::Recursion(_) => {}
                Bound::External(from) => {
                    record_external(&from, &callee);
                    continue;
                }
            }
            if answer.language == "rust"
                && let Some(site) = callee.site
            {
                resolved_sites
                    .entry(callee.from_path)
                    .or_default()
                    .insert(site);
            }
        }
    }

    let scope = Scope::Artifact(artifact.clone());
    unplaced.sort();
    Ok(CallEdges {
        resolved_sites,
        unplaced,
        gap_sources: super::call_retention::missed_sources(
            by_language,
            missed.keys().cloned().collect(),
        ),
        missed,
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

/// What [`plan_calls`] gives the pass: every unit by language and file, one
/// plan per language, and the callables no position names.
type PlannedCalls = (symbols::ByLanguage, BTreeMap<String, Plan>, Vec<NodeId>);

/// Every unit of the `served` languages, by language and file, and one query
/// per declared callable at its name, with the callables no name places.
///
/// Every unit resolves an answer; only a declared callable is asked. A type is
/// a unit too, and gopls refuses it outright ("X is not a function") rather
/// than answering it empty.
///
/// # Errors
/// [`CallEdgeError`] when a unit cannot be read or classified, or a served
/// language declares no call-hierarchy kinds.
fn plan_calls(
    served: &HashSet<String>,
    units: &EmbeddingUnits,
    documents: &Documents,
    names: &HashMap<NodeId, u64>,
    nodes: &[Node],
    depth: &ContainmentDepth,
) -> Result<PlannedCalls, CallEdgeError> {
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
    // A function expression bound to a name (`const f = () => …`) is found as
    // a callee at that name, and asked about there where its server places it.
    symbols::admit_bound_names(&mut by_language, symbols::named_inside(nodes, names));
    if let Some(language) = by_language
        .keys()
        .find(|language| !units.declares_call_hierarchy(language))
    {
        return Err(CallEdgeError::NoCallHierarchyKinds {
            language: language.clone(),
        });
    }
    let (queries, unnamed_units) = symbols::plan(&mut by_language);
    Ok((by_language, queries, unnamed_units))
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
        asked: GateAsked::Nowhere,
    }
}

/// Says, at each twentieth of the longest declared ready deadline, which
/// servers are still loading their projects and how much of that deadline
/// has gone, naming where it is declared, until none is: a warm-up that runs
/// for minutes otherwise reads as a hang.
fn still_loading(
    loading: Arc<std::sync::Mutex<BTreeSet<String>>>,
    wait: crate::lsp::session::ReadyWait,
    started: std::time::Instant,
) -> tokio::task::JoinHandle<()> {
    let deadline = wait.deadline;
    let declared = match &wait.declared_by {
        Some(language) => Declared("ready_deadline_ms", language, true).to_string(),
        None => Declared("ready_deadline_ms", "", false).to_string(),
    };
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
                 {declared}): {}",
                started.elapsed().as_secs(),
                deadline.as_secs(),
                waiting.join(", ")
            );
        }
    })
}

/// The root-relative file `cause`, the deadline that stopped a batch, was
/// asked about, when it names one inside `root`.
fn cause_file(root: &Utf8Path, cause: &LspError) -> Option<Utf8PathBuf> {
    let (LspError::QueryDeadline { path, .. } | LspError::NotReadyDeadline { path, .. }) = cause
    else {
        return None;
    };
    Utf8Path::new(path)
        .strip_prefix(root)
        .ok()
        .map(Utf8Path::to_owned)
}

/// The typed refusal for one server's failure: an expired declared bound is
/// told apart from every other cause, because only it is cured by time, and a
/// server that stayed not ready is told apart from one that stayed silent.
///
/// A call question a silent server's batch gave up (`BatchStopped`) is
/// refused as the deadline that stopped the batch: the same timeout, with the
/// same `query_deadline_ms` hint and file, as the ask that ran out. A file
/// the deadline names outside `root` leaves the given ask's file.
fn refusal_with_hint(
    language: &str,
    command: &str,
    install_hint: Option<&str>,
    failed: Failed,
    session_call_timeout: Duration,
    own: Option<crate::lsp::detect::QueryBounds>,
    root: &Utf8Path,
) -> CallEdgeError {
    let NotReady {
        path,
        source,
        asked,
    } = failed;
    // A readiness probe names every place it asked at, so a reader sees
    // which names never led out of their files.
    let probe = asked.request();
    let asked_at = asked.kind();
    let (path, source) = match *source {
        LspError::BatchStopped { cause, .. } => (cause_file(root, &cause).unwrap_or(path), cause),
        source => (path, Box::new(source)),
    };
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
                 answer, so it was asked once and not again. A refusal is not a missing answer, \
                 so the ingest stops here and nothing was published."
            ),
        };
    }
    let cause = source.to_string();
    let expired = match *source {
        // One declared bound covers both halves of the readiness gate; which
        // half ran out decides what the refusal says: a signal that never held
        // is a server still loading, a probe that never resolved one that
        // loaded something else.
        LspError::ReadySignalDeadline { after, .. } => {
            Some((probe, asked_at, "ready_deadline_ms", after, None, true))
        }
        LspError::ReadyProbeDeadline { after, .. }
        | LspError::ReadyProbesDeadline { after, .. } => {
            Some((probe, asked_at, "ready_deadline_ms", after, None, false))
        }
        // A single unanswered call is retried by bage and only ever surfaces
        // as this deadline.
        LspError::QueryDeadline { method, after, .. } => Some((
            format!("`{method}`"),
            AskedAt::Unnamed,
            "query_deadline_ms",
            after,
            Some(call_timeout),
            false,
        )),
        _ => None,
    };
    match expired {
        Some((request, asked_at, bound, after, per_attempt, still_loading)) => {
            CallEdgeError::TimedOut(Box::new(ServerTimedOut {
                language: language.to_owned(),
                command: command.to_owned(),
                path,
                request,
                asked_at,
                bound,
                after,
                per_attempt,
                still_loading,
                own_bound: if bound == "ready_deadline_ms" {
                    own.is_some_and(|b| b.ready_deadline.is_some())
                } else {
                    own.is_some()
                },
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
///
/// Both stages share the call pass's silence budget. A missing answer names
/// the queried unit, even when another item for that unit yielded calls.
/// Transport errors, refusals and malformed batches still fail the pass.
fn outgoing(
    client: &mut Client,
    root: &Utf8Path,
    scope: &SessionScope,
    plan: &Plan,
    ready: &ReadyGates,
    in_flight: NonZeroUsize,
    deadlines: &mut Deadlines,
) -> Result<Asked, Failed> {
    let mut asked = Asked::default();
    let Some(first) = plan.queries.first() else {
        return Ok(asked);
    };
    ready.wait(scope, client, root, Some(&first.probe()))?;
    let mut progress = symbols::QueryProgress::new("calls", scope.label(), plan.queries.len());
    for chunk in plan
        .queries
        .chunks(symbols::chunk_len(plan.queries.len(), in_flight))
    {
        let mut asking: Vec<&symbols::Query> = Vec::new();
        let mut targets: Vec<CallTarget> = Vec::new();
        let all: Vec<&symbols::Query> = chunk.iter().collect();
        let prepared = deadlines.batch(&all, |indices| {
            let selected: Vec<_> = indices.iter().map(|&i| all[i]).collect();
            prepare(client, root, &selected, in_flight)
        })?;
        for (query, answer) in all.into_iter().zip(prepared) {
            match answer {
                Err(reason) => {
                    asked.missed.insert(query.node.clone(), reason);
                }
                Ok(found) if found.is_empty() => asked.unplaced.push(query.node.clone()),
                Ok(found) => keep_declared(query, found, root, &mut asking, &mut targets)?,
            }
        }
        let answers = deadlines.batch(&asking, |indices| {
            if indices.len() == targets.len() {
                return client.outgoing_calls_many(&targets, in_flight);
            }
            let selected: Vec<_> = indices.iter().map(|&i| targets[i].clone()).collect();
            client.outgoing_calls_many(&selected, in_flight)
        })?;
        for (query, answer) in asking.into_iter().zip(answers) {
            let calls = match answer {
                Ok(calls) => calls,
                Err(reason) => {
                    asked.missed.insert(query.node.clone(), reason);
                    continue;
                }
            };
            let failed = about(&query.path);
            let caller = query.document.as_ref();
            for call in calls {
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
                    asked.callees.push(Callee {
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
        unplaced = asked.unplaced.len(),
        missed = asked.missed.len(),
        ready_withdrawals = client.ready_withdrawals(),
        "call pass ended"
    );
    Ok(asked)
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
/// did not ask, unless it stands at the very position asked: a function
/// expression bound to a name is declared at that name, before its own bytes.
/// Any other item is dropped rather than kept: a wrong edge mis-levels a node
/// and re-summarises the wrong thing.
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
    Ok((query.start..query.end).contains(&byte)
        || (at.start_line, at.start_char) == (query.line, query.character))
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

/// What one callee a server named becomes.
#[derive(Debug, PartialEq, Eq)]
enum Bound {
    /// A `calls` edge from the unit that holds the call to each piece of the
    /// callee's unit: one when no split cut it.
    Calls(NodeId, Vec<NodeId>),
    /// The unit that holds the call is the callee: recursion, which is no edge.
    Recursion(NodeId),
    /// The callee lies outside every unit of the graph; it is recorded on the
    /// unit that holds the call.
    External(NodeId),
}

/// Binds one callee `language`'s server named: the call is credited to the
/// unit whose bytes hold its site ([`calling_unit`]), and the callee is the
/// unit [`callee_unit`] finds at its name.
///
/// # Errors
/// [`CallEdgeError::Position`] when the server named a position on a line
/// that is not UTF-8 text.
fn bind(
    by_language: &symbols::ByLanguage,
    language: &str,
    root: &Utf8Path,
    callee: &Callee,
) -> Result<Bound, CallEdgeError> {
    let Some(units) = by_language.get(language) else {
        return Ok(Bound::External(callee.from.clone()));
    };
    let from = calling_unit(callee, units);
    let Some((target, path, file_units)) = callee_unit(by_language, root, callee)? else {
        return Ok(Bound::External(from));
    };
    // Only a TRUE self-loop is recursion, so this is judged against the unit
    // the call is ATTRIBUTED to. A later piece calling its own head is a real
    // dependency: without the edge that piece computes dependency level 0 and
    // is never re-summarised when the head changes.
    if target.id == from {
        return Ok(Bound::Recursion(from));
    }
    let pieces = symbols::pieces_of(file_units, &target.id, symbols::piece_span);
    if pieces.contains(&from) {
        return Ok(Bound::Calls(from, vec![target.id.clone()]));
    }
    let site = callee.site.filter(|_| callee.from_path == *path);
    Ok(Bound::Calls(
        from,
        symbols::outside(pieces, file_units, site, symbols::piece_span),
    ))
}

/// The unit a callee a server named lands on, with its file and every unit of it;
/// `None` when the callee lies outside every unit of the graph.
///
/// The callee's file is looked up among the files of every served language,
/// not only those of the language whose server answered: one server answers
/// for sibling languages, and a `.tsx` file calls into a `.ts` one. A file
/// belongs to one language, so a callee in the caller's own language is found
/// exactly as before.
///
/// In that file the callee is the unit whose binding was read at the callee's
/// position, before its own bytes: a function expression bound to a name
/// (`const f = () => …`), which a server places at that name. Else it is the
/// innermost unit holding the position.
///
/// # Errors
/// [`CallEdgeError::Position`] when the server named a position on a line
/// that is not UTF-8 text, under the language of that file.
fn callee_unit<'s>(
    by_language: &'s symbols::ByLanguage,
    root: &Utf8Path,
    callee: &Callee,
) -> Result<Option<CalleeUnit<'s>>, CallEdgeError> {
    let Some((language, path, (document, file_units))) = Utf8Path::new(&callee.path)
        .strip_prefix(root)
        .ok()
        .and_then(|rel| {
            by_language.iter().find_map(|(language, units)| {
                units
                    .files
                    .get_key_value(rel)
                    .map(|(path, file)| (language, path, file))
            })
        })
    else {
        return Ok(None);
    };
    let byte = document
        .byte_offset(callee.line, callee.character)
        .map_err(|e| CallEdgeError::Position {
            language: language.clone(),
            path: path.clone(),
            line: callee.line,
            character: callee.character,
            cause: e.to_string(),
        })? as u64;
    Ok(symbols::bound_at(file_units, byte)
        .or_else(|| symbols::innermost(file_units, byte))
        .map(|target| (target, path, file_units.as_slice())))
}

/// The unit a callee lands on, its file's path, and every unit of that file.
type CalleeUnit<'s> = (&'s symbols::Symbol, &'s Utf8PathBuf, &'s [symbols::Symbol]);

pub(crate) fn calls_edge(from: NodeId, to: NodeId, scope: &Scope, version: Snapshot) -> Edge {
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
    use crate::lsp::ready;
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
                        binding: None,
                        depth: 1,
                        queryable: true,
                    },
                    Symbol {
                        id: unit("wide_1"),
                        start: 100,
                        end: 200,
                        name_at: None,
                        binding: None,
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

    const ROOT: &str = "/root";

    /// A unit's span and depth, its bytes being the first occurrence of
    /// `span` in `text`; its name inside them at the first occurrence of
    /// `name` from the span's start.
    fn declared(id: NodeId, text: &str, span: &str, name: Option<&str>, depth: u32) -> Symbol {
        let start = text.find(span).expect("span in text");
        Symbol {
            id,
            start: start as u64,
            end: (start + span.len()) as u64,
            name_at: name.map(|name| (start + text[start..].find(name).expect("name")) as u64),
            binding: None,
            depth,
            queryable: true,
        }
    }

    fn ts_unit(path: &str, name: &str) -> NodeId {
        NodeIdBuilder::new(&artifact())
            .segment(path)
            .segment(name)
            .build()
    }

    /// The callee `name` at its first occurrence after `declared_after` in
    /// `text` (the file `path`), called at the first occurrence of `site` in
    /// `caller_text` (the file `from_path`), as the server answered when
    /// asked about `from`.
    #[allow(clippy::too_many_arguments)]
    fn named_callee(
        from: NodeId,
        from_path: &str,
        caller_text: &str,
        site: &str,
        path: &str,
        text: &str,
        declared_after: &str,
        name: &str,
    ) -> Callee {
        let after = text.find(declared_after).expect("declaration in text");
        let at = after + text[after..].find(name).expect("name in text");
        let (line, character) = Document::new(text.to_owned())
            .position_at(at)
            .expect("position");
        Callee {
            from,
            from_path: Utf8PathBuf::from(from_path),
            site: Some(caller_text.find(site).expect("site in caller") as u64),
            name: name.to_owned(),
            detail: String::new(),
            path: format!("{ROOT}/{path}"),
            line,
            character,
        }
    }

    const GIVE_TS: &str = "export function rowOf() {\n  return 1;\n}\n";
    const LAYOUT_TSX: &str = "export function Layout() {\n  return rowOf();\n}\n";
    const PANELS_TS: &str = "export function width() {\n  return rowOf();\n}\n";

    /// Two sibling languages one server answers for, as `symbols::collect`
    /// gathers them: a `.ts` file and a `.tsx` file, each declaring one unit.
    fn sibling_languages() -> symbols::ByLanguage {
        let mut typescript = LanguageSymbols::default();
        typescript.files.insert(
            Utf8PathBuf::from("src/give.ts"),
            (
                Arc::new(Document::new(GIVE_TS.to_owned())),
                vec![declared(
                    ts_unit("src/give.ts", "rowOf"),
                    GIVE_TS,
                    GIVE_TS.trim_end(),
                    Some("rowOf"),
                    1,
                )],
            ),
        );
        typescript.files.insert(
            Utf8PathBuf::from("src/panels.ts"),
            (
                Arc::new(Document::new(PANELS_TS.to_owned())),
                vec![declared(
                    ts_unit("src/panels.ts", "width"),
                    PANELS_TS,
                    PANELS_TS.trim_end(),
                    Some("width"),
                    1,
                )],
            ),
        );
        let mut tsx = LanguageSymbols::default();
        tsx.files.insert(
            Utf8PathBuf::from("src/Layout.tsx"),
            (
                Arc::new(Document::new(LAYOUT_TSX.to_owned())),
                vec![declared(
                    ts_unit("src/Layout.tsx", "Layout"),
                    LAYOUT_TSX,
                    LAYOUT_TSX.trim_end(),
                    Some("Layout"),
                    1,
                )],
            ),
        );
        symbols::ByLanguage::from([
            ("typescript".to_owned(), typescript),
            ("tsx".to_owned(), tsx),
        ])
    }

    /// A `.tsx` caller's call into a `.ts` file binds to the unit there, the
    /// same edge a `.ts` caller's call gets; a callee in no ingested file stays
    /// external.
    #[test]
    fn a_call_binds_to_its_callee_in_a_sibling_languages_file() {
        let by_language = sibling_languages();
        let root = Utf8Path::new(ROOT);
        let rows = [
            (
                "a .tsx caller, a .ts callee",
                "tsx",
                ts_unit("src/Layout.tsx", "Layout"),
                "src/Layout.tsx",
                LAYOUT_TSX,
                "src/give.ts",
                GIVE_TS,
                Bound::Calls(
                    ts_unit("src/Layout.tsx", "Layout"),
                    vec![ts_unit("src/give.ts", "rowOf")],
                ),
            ),
            (
                "a .ts caller, a .ts callee",
                "typescript",
                ts_unit("src/panels.ts", "width"),
                "src/panels.ts",
                PANELS_TS,
                "src/give.ts",
                GIVE_TS,
                Bound::Calls(
                    ts_unit("src/panels.ts", "width"),
                    vec![ts_unit("src/give.ts", "rowOf")],
                ),
            ),
            (
                "a callee in no ingested file",
                "tsx",
                ts_unit("src/Layout.tsx", "Layout"),
                "src/Layout.tsx",
                LAYOUT_TSX,
                "node_modules/lib/give.d.ts",
                GIVE_TS,
                Bound::External(ts_unit("src/Layout.tsx", "Layout")),
            ),
        ];
        for (case, language, from, from_path, caller_text, path, text, expected) in rows {
            let callee = named_callee(
                from,
                from_path,
                caller_text,
                "rowOf()",
                path,
                text,
                "function",
                "rowOf",
            );
            assert_eq!(
                bind(&by_language, language, root, &callee).expect("bind"),
                expected,
                "{case}"
            );
        }
    }

    const MAIN_TSX: &str = "function Main() {
  const panel = (id: string) => id;
  const walk = (n: number): number => (n > 0 ? walk(n - 1) : 0);
  [1].map((a) => [2].map((b) => panel(String(a + b))));
  return panel(\"x\");
}
";
    const PANEL_ARROW: &str = "(id: string) => id";
    const WALK_ARROW: &str = "(n: number): number => (n > 0 ? walk(n - 1) : 0)";
    const OUTER_CLOSURE: &str = "(a) => [2].map((b) => panel(String(a + b)))";
    const INNER_CLOSURE: &str = "(b) => panel(String(a + b))";

    /// One `.tsx` file as the graph holds it: a function, two arrow functions
    /// bound to names inside it, and a closure nested in a closure. Each arrow's
    /// name is its binding's, read before its own bytes, as the builder records
    /// it.
    fn main_tsx() -> symbols::ByLanguage {
        let unit = |name: &str| ts_unit("src/Main.tsx", name);
        let mut tsx = LanguageSymbols::default();
        tsx.files.insert(
            Utf8PathBuf::from("src/Main.tsx"),
            (
                Arc::new(Document::new(MAIN_TSX.to_owned())),
                vec![
                    declared(unit("Main"), MAIN_TSX, MAIN_TSX.trim_end(), Some("Main"), 1),
                    declared(unit("panel"), MAIN_TSX, PANEL_ARROW, None, 2),
                    declared(unit("walk"), MAIN_TSX, WALK_ARROW, None, 2),
                    declared(unit("outer"), MAIN_TSX, OUTER_CLOSURE, None, 2),
                    declared(unit("inner"), MAIN_TSX, INNER_CLOSURE, None, 3),
                ],
            ),
        );
        let at = |name: &str| MAIN_TSX.find(name).expect("name") as u64;
        let names = HashMap::from([
            (unit("Main"), at("Main")),
            (unit("panel"), at("panel")),
            (unit("walk"), at("walk")),
        ]);
        for symbol in tsx.files.values_mut().flat_map(|(_, file)| file) {
            symbol.binding = symbols::binding_of(&names, &symbol.id, symbol.start);
        }
        let mut by_language = symbols::ByLanguage::from([("tsx".to_owned(), tsx)]);
        let declaration = |text: &str, name: &str| {
            let start = MAIN_TSX.find(text).expect("declaration");
            symbols::NamedSpan {
                path: Utf8Path::new("src/Main.tsx"),
                at: at(name),
                start: start as u64,
                end: (start + text.len()) as u64,
            }
        };
        symbols::admit_bound_names(
            &mut by_language,
            [
                declaration("const panel = (id: string) => id;", "panel"),
                declaration(
                    "const walk = (n: number): number => (n > 0 ? walk(n - 1) : 0);",
                    "walk",
                ),
            ],
        );
        by_language
    }

    /// A call to a function bound to a name binds to that function, credited to
    /// the innermost unit whose bytes hold the call; only a call the function
    /// makes to itself is recursion.
    #[test]
    fn a_call_to_a_function_bound_to_a_name_binds_to_that_function() {
        let by_language = main_tsx();
        let unit = |name: &str| ts_unit("src/Main.tsx", name);
        let rows = [
            (
                "called from the body that declares it",
                "panel(\"x\")",
                "const panel",
                "panel",
                Bound::Calls(unit("Main"), vec![unit("panel")]),
            ),
            (
                "called from a closure nested in a closure",
                "panel(String",
                "const panel",
                "panel",
                Bound::Calls(unit("inner"), vec![unit("panel")]),
            ),
            (
                "calling itself",
                "walk(n - 1)",
                "const walk",
                "walk",
                Bound::Recursion(unit("walk")),
            ),
        ];
        for (case, site, declared_after, name, expected) in rows {
            let callee = named_callee(
                unit("Main"),
                "src/Main.tsx",
                MAIN_TSX,
                site,
                "src/Main.tsx",
                MAIN_TSX,
                declared_after,
                name,
            );
            assert_eq!(
                bind(&by_language, "tsx", Utf8Path::new(ROOT), &callee).expect("bind"),
                expected,
                "{case}"
            );
        }
    }

    /// The server places a function bound to a name at that name, before the
    /// function's own bytes: asked there, its item is the declaration asked
    /// about. An item at any other position outside the bytes is not.
    #[test]
    fn a_function_bound_to_a_name_is_declared_at_that_name() {
        let document = Arc::new(Document::new(MAIN_TSX.to_owned()));
        let start = MAIN_TSX.find(PANEL_ARROW).expect("arrow");
        let at = |byte: usize| document.position_at(byte).expect("position");
        let (line, character) = at(MAIN_TSX.find("panel").expect("panel"));
        let query = symbols::Query {
            node: ts_unit("src/Main.tsx", "panel"),
            path: Utf8PathBuf::from("src/Main.tsx"),
            document: Arc::clone(&document),
            line,
            character,
            start: start as u64,
            end: (start + PANEL_ARROW.len()) as u64,
        };
        let location = |(line, character): (u32, u32)| SymbolLocation {
            path: format!("{ROOT}/src/Main.tsx"),
            start_line: line,
            start_char: character,
            end_line: line,
            end_char: character,
        };
        let root = Utf8Path::new(ROOT);
        assert!(
            declares(&query, root, &document, &location((line, character))).expect("in file"),
            "the item at the asked name is the declaration asked about"
        );
        assert!(
            !declares(
                &query,
                root,
                &document,
                &location(at(MAIN_TSX.find("Main").expect("Main")))
            )
            .expect("in file"),
            "an item at another name outside the bytes is another declaration"
        );
    }

    /// One TypeScript file as the parser and builder make it, planned by the
    /// calls pass. A function bound to a name is asked about at that name only
    /// where the server places a call item there; elsewhere it is left
    /// unnamed, never asked to come back as a gap.
    #[tokio::test]
    async fn a_function_bound_to_a_name_is_asked_only_where_its_server_places_it() {
        let src = "export const c1 = () => 1;
let l1 = () => 2;
const o = { p1: () => 3 };
let a1: () => number;
a1 = () => 4;
class K {
  f1 = () => 5;
}
";
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8Path::from_path(dir.path()).expect("utf8").to_owned();
        std::fs::write(root.join("bound.ts"), src).expect("write");
        let parsed = crate::parser::FileParser::new()
            .parse_bytes(Utf8Path::new("bound.ts"), src.as_bytes())
            .expect("parse");
        let built = crate::builder::CodeBuilder::new()
            .build_file(
                &artifact(),
                Snapshot::committed(1).expect("snapshot"),
                &parsed,
            )
            .expect("build");
        let names: HashMap<NodeId, u64> = built.name_starts.iter().cloned().collect();
        let (_, plans, unnamed) = plan_calls(
            &HashSet::from(["typescript".to_owned()]),
            &crate::testing::shipped_embedding_units(),
            &Documents::new(Arc::new(crate::source::SourceTree::dir(root))),
            &names,
            &built.nodes,
            &ContainmentDepth::of(&built.edges),
        )
        .expect("plan");
        let asked: HashSet<&NodeId> = plans["typescript"]
            .queries
            .iter()
            .map(|query| &query.node)
            .collect();
        let rows = [
            ("const", "c1", true),
            ("let", "l1", false),
            ("object key", "p1", false),
            ("assignment", "a1", false),
            ("class field", "f1", true),
        ];
        for (case, name, expected) in rows {
            let arrow = built
                .nodes
                .iter()
                .find(|n| n.core.kind.ends_with("arrow_function") && n.core.name == name)
                .unwrap_or_else(|| panic!("{case}: the arrow {name}"));
            assert_eq!(asked.contains(&arrow.core.id), expected, "{case}: asked");
            assert_eq!(
                unnamed.contains(&arrow.core.id),
                !expected,
                "{case}: left unnamed"
            );
        }
    }

    /// A call into a split function binds to every piece of it. A later piece
    /// calling its own function binds to the head only, the piece the call
    /// names, and the head calling it is recursion. A unit nested in a piece
    /// binds to every piece but the one holding it.
    #[test]
    fn a_call_into_a_split_function_binds_to_every_piece_and_a_later_piece_to_its_head() {
        let mut by_language = symbols::ByLanguage::new();
        let mut wide = split_unit_symbols();
        let lib = wide.files.get_mut(Utf8Path::new("lib.rs")).expect("lib.rs");
        lib.0 = Arc::new(Document::new("x".repeat(200)));
        lib.1.push(Symbol {
            id: unit("nested"),
            start: 120,
            end: 180,
            name_at: Some(125),
            binding: None,
            depth: 2,
            queryable: true,
        });
        let other = Symbol {
            id: unit("other"),
            start: 0,
            end: 50,
            name_at: Some(7),
            binding: None,
            depth: 1,
            queryable: true,
        };
        wide.files.insert(
            Utf8PathBuf::from("other.rs"),
            (Arc::new(Document::new("x".repeat(50))), vec![other]),
        );
        by_language.insert("rust".to_owned(), wide);
        let pieces = vec![unit("wide_0"), unit("wide_1")];
        for (case, from, from_path, site, expected) in [
            (
                "a call from another file",
                unit("other"),
                "other.rs",
                Some(10),
                Bound::Calls(unit("other"), pieces.clone()),
            ),
            (
                "the head calls its own function",
                unit("wide_0"),
                "lib.rs",
                Some(50),
                Bound::Recursion(unit("wide_0")),
            ),
            (
                "a later piece calls its own function",
                unit("wide_0"),
                "lib.rs",
                Some(110),
                Bound::Calls(unit("wide_1"), vec![unit("wide_0")]),
            ),
            (
                "a unit nested in a later piece calls the function",
                unit("wide_0"),
                "lib.rs",
                Some(150),
                Bound::Calls(unit("nested"), vec![unit("wide_0")]),
            ),
        ] {
            let call = Callee {
                from,
                from_path: Utf8PathBuf::from(from_path),
                path: "/root/lib.rs".to_owned(),
                line: 0,
                character: 7,
                ..callee(site)
            };
            assert_eq!(
                bind(&by_language, "rust", Utf8Path::new(ROOT), &call).expect("binds"),
                expected,
                "{case}"
            );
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
            asked: GateAsked::Nowhere,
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
            Utf8Path::new("/root"),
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
            Utf8Path::new("/root"),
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
    /// it did not run under; its readiness bound is named where it is
    /// declared too: in the server's declaration when it declares one, else
    /// session-wide.
    #[test]
    fn a_servers_own_query_limit_is_named_where_it_is_declared() {
        let own = Some(crate::lsp::detect::QueryBounds {
            call_timeout: Duration::from_secs(300),
            query_deadline: Duration::from_secs(300),
            ready_deadline: None,
        });
        let expired = NotReady {
            path: Utf8PathBuf::from("src/lib.rs"),
            source: Box::new(LspError::QueryDeadline {
                method: "textDocument/definition".to_owned(),
                path: "/root/src/lib.rs".to_owned(),
                after: Duration::from_secs(300),
                last: "no response".to_owned(),
            }),
            asked: GateAsked::Nowhere,
        };
        let refused = refusal_with_hint(
            "rust",
            "rust-analyzer",
            None,
            expired,
            Duration::from_secs(120),
            own,
            Utf8Path::new("/root"),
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
            Utf8Path::new("/root"),
        );
        assert!(
            not_ready
                .to_string()
                .contains("`rust` server declaration's query_bounds.query_deadline_ms = 45000 ms"),
            "{not_ready}"
        );

        let probe = |after| NotReady {
            path: Utf8PathBuf::from("src/lib.rs"),
            source: Box::new(LspError::ReadySignalDeadline {
                signal: Box::new(bage::lsp::ReadySignal {
                    method: "experimental/serverStatus".to_owned(),
                    when: serde_json::json!({"quiescent": true}),
                    mode: bage::lsp::ReadyMode::Latest,
                }),
                latest: None,
                after,
                stderr: bage::lsp::StderrTail::default(),
            }),
            asked: GateAsked::Nowhere,
        };
        let own_ready = own.map(|b| crate::lsp::detect::QueryBounds {
            ready_deadline: Some(Duration::from_secs(600)),
            ..b
        });
        for (case, bounds, after, named, fix) in [
            (
                "own query bounds, session-wide ready bound",
                own,
                120,
                "lsp.session_bounds.ready_deadline_ms = 120000 ms",
                "hylla settings set lsp.session_bounds '{\"ready_deadline_ms\": <ms>}'",
            ),
            (
                "own ready bound",
                own_ready,
                600,
                "`rust` server declaration's query_bounds.ready_deadline_ms = 600000 ms",
                "--query-bounds '{\"call_timeout_ms\": <ms>, \"query_deadline_ms\": <ms>, \"ready_deadline_ms\": <ms>}'",
            ),
        ] {
            let loading = refusal_with_hint(
                "rust",
                "rust-analyzer",
                None,
                probe(Duration::from_secs(after)),
                Duration::from_secs(120),
                bounds,
                Utf8Path::new("/root"),
            );
            let CallEdgeError::TimedOut(timed) = &loading else {
                panic!("{case}: expected the time-bound refusal, got {loading:?}");
            };
            assert_eq!(timed.own_bound, bounds == own_ready, "{case}");
            let told = loading.to_string();
            for needle in [named, fix] {
                assert!(
                    told.contains(needle),
                    "{case}: missing {needle:?} in {told}"
                );
            }
        }
    }

    /// A call question a silent server's batch gave up is refused as the
    /// timeout of the ask that ran out: the same request, bound, setting,
    /// words and file, under the session's bounds or the server's own, though
    /// the ask the batch gave up was about another file.
    #[test]
    fn a_stopped_batch_is_refused_as_the_deadline_that_stopped_it() {
        let deadline = || LspError::QueryDeadline {
            method: "textDocument/prepareCallHierarchy".to_owned(),
            path: "/root/src/late.rs".to_owned(),
            after: Duration::from_secs(600),
            last: "no response after 600s".to_owned(),
        };
        let stopped = || LspError::BatchStopped {
            method: "textDocument/prepareCallHierarchy".to_owned(),
            path: "/root/src/early.rs".to_owned(),
            sent: false,
            at: 3,
            cause: Box::new(deadline()),
        };
        let own = Some(crate::lsp::detect::QueryBounds {
            call_timeout: Duration::from_secs(300),
            query_deadline: Duration::from_secs(600),
            ready_deadline: None,
        });
        for (name, bounds) in [("session bounds", None), ("own bounds", own)] {
            let refused = |path: &str, source: LspError| {
                refusal_with_hint(
                    "rust",
                    "rust-analyzer",
                    None,
                    NotReady {
                        path: Utf8PathBuf::from(path),
                        source: Box::new(source),
                        asked: GateAsked::Nowhere,
                    },
                    Duration::from_secs(120),
                    bounds,
                    Utf8Path::new("/root"),
                )
            };
            let from_stop = refused("src/early.rs", stopped());
            assert!(
                matches!(&from_stop, CallEdgeError::TimedOut(timed) if timed.bound == "query_deadline_ms"),
                "{name}: {from_stop:?}"
            );
            assert_eq!(
                format!("{from_stop:?}"),
                format!("{:?}", refused("src/late.rs", deadline())),
                "{name}"
            );
        }
    }

    #[test]
    fn call_budget_stops_only_after_two_consecutive_silent_batches() {
        let query = query();
        let timeout = || {
            Err::<Vec<u32>, _>(LspError::QueryDeadline {
                method: "textDocument/prepareCallHierarchy".into(),
                path: "/root/lib.rs".into(),
                after: Duration::from_secs(1),
                last: "no response".into(),
            })
        };
        let silent = "The language server did not answer before the deadline.";
        let mut budget = Deadlines::default();
        for _ in 0..2 {
            let partial = budget
                .batch(&[&query, &query], |_| vec![timeout(), Ok(vec![7])])
                .unwrap();
            assert_eq!(partial, [Err(silent), Ok(vec![7])]);
        }
        let healthy = budget.batch(&[&query], |_| vec![Ok(vec![8])]).unwrap();
        assert_eq!(healthy, [Ok(vec![8])]);

        let miss = |budget: &mut Deadlines| budget.batch(&[&query], |_| vec![timeout()]).unwrap();
        assert_eq!(miss(&mut budget), [Err(silent)]);
        // A completed empty answer is progress, unlike an empty outgoing stage.
        assert_eq!(
            budget
                .batch::<u32>(&[&query], |_| vec![Ok(vec![])])
                .unwrap(),
            [Ok(vec![])]
        );
        assert_eq!(miss(&mut budget), [Err(silent)]);
        assert!(budget.batch::<u32>(&[], |_| vec![]).unwrap().is_empty());
        assert_eq!(miss(&mut budget), [Err(silent)]);
        assert_eq!(
            budget.batch(&[&query], |_| vec![Ok(vec![9])]).unwrap(),
            [Err("This lookup was not sent after two deadlines.")]
        );
    }

    #[test]
    fn a_stopped_call_batch_keeps_answers_but_never_hides_transport_failure() {
        let deadline = || LspError::QueryDeadline {
            method: "textDocument/prepareCallHierarchy".to_owned(),
            path: "/root/c.rs".to_owned(),
            after: Duration::from_secs(600),
            last: "no response after 600s".to_owned(),
        };
        let stopped = || LspError::BatchStopped {
            method: "textDocument/prepareCallHierarchy".to_owned(),
            path: "/root/b.rs".to_owned(),
            sent: true,
            at: 2,
            cause: Box::new(deadline()),
        };
        let closed = || LspError::Closed {
            method: "textDocument/prepareCallHierarchy".to_owned(),
        };
        let queries: Vec<symbols::Query> = ["a.rs", "b.rs", "c.rs"]
            .into_iter()
            .map(|path| symbols::Query {
                path: path.into(),
                ..query()
            })
            .collect();
        let asked: Vec<&symbols::Query> = queries.iter().collect();
        let answers = Deadlines::default()
            .batch(&asked, |indices| match indices {
                [1] => vec![Ok(vec![1])],
                _ => vec![Ok(vec![0]), Err(stopped()), Err(deadline())],
            })
            .expect("silence leaves a gap");
        assert_eq!(
            answers,
            [
                Ok(vec![0]),
                Ok(vec![1]),
                Err("The language server did not answer before the deadline.")
            ]
        );
        let failed = Deadlines::default()
            .batch::<u32>(&asked, |_| {
                vec![Err(stopped()), Err(closed()), Err(deadline())]
            })
            .expect_err("transport failure is fatal");
        assert_eq!(failed.path.as_str(), "b.rs");
        assert!(matches!(*failed.source, LspError::Closed { .. }));
    }

    /// A call batch is read only when it holds one answer per ask: a batch
    /// with fewer or more answers fails, named at the first ask's file, with
    /// the symbol passes' failure for a short batch.
    #[test]
    fn a_call_batch_with_more_or_fewer_answers_than_asks_fails() {
        let queries: Vec<symbols::Query> = ["a.rs", "b.rs", "c.rs"]
            .into_iter()
            .map(|path| symbols::Query {
                path: path.into(),
                ..query()
            })
            .collect();
        let asked: Vec<&symbols::Query> = queries.iter().collect();
        let batch = |answers: usize| -> Vec<Result<Vec<u32>, LspError>> {
            (0..answers).map(|n| Ok(vec![n as u32])).collect()
        };
        let short = |answered: usize| {
            format!(
                "{:?}",
                symbols::short_batch("calls", "a.rs", asked.len(), answered)
            )
        };
        let cases: [(&str, usize, Option<String>); 4] = [
            ("one answer per ask", 3, None),
            ("one answer short", 2, Some(short(2))),
            ("no answer", 0, Some(short(0))),
            ("one answer too many", 4, Some(short(4))),
        ];
        for (name, answers, want) in cases {
            match (Deadlines::default().batch(&asked, |_| batch(answers)), want) {
                (Ok(read), None) => {
                    let read: Vec<Vec<u32>> = read
                        .into_iter()
                        .map(|answer| answer.expect("an answer"))
                        .collect();
                    assert_eq!(read, [vec![0], vec![1], vec![2]], "{name}");
                }
                (Err(failed), Some(want)) => assert_eq!(
                    (failed.path.as_str(), format!("{:?}", failed.source)),
                    ("a.rs", want),
                    "{name}"
                ),
                (got, want) => panic!("{name}: {:?}, want {want:?}", got.map(|read| read.len())),
            }
        }
    }

    /// A readiness gate that ran out its bound names each place it asked at,
    /// with the name there, never only the first file, and says what that
    /// gate's silence means: uses of imported names that never led out of
    /// their files, or a declaration's own name never answered. It names no
    /// cause it did not detect, such as a nested workspace.
    #[test]
    fn a_readiness_refusal_names_the_places_it_asked_at() {
        let place = |path: &str, line, character, name: &str| ready::Probed {
            path: Utf8PathBuf::from(path),
            line,
            character,
            name: name.to_owned(),
        };
        let tried = |path: &str| bage::lsp::ProbeTried {
            path: format!("/root/{path}"),
            line: 3,
            character: 9,
            last: bage::lsp::ProbeAnswer::Empty,
        };
        let cases = [
            (
                "uses of imported names",
                LspError::ReadyProbesDeadline {
                    probes: vec![tried("web/run.mjs"), tried("web/counter.ts")],
                    after: Duration::from_secs(120),
                    stderr: bage::lsp::StderrTail::default(),
                },
                GateAsked::Uses(vec![
                    place("web/run.mjs", 3, 9, "spawn"),
                    place("web/counter.ts", 3, 9, "twice"),
                ]),
                "the readiness probe at the uses of imported names `spawn` at web/run.mjs:4:10, \
                 `twice` at web/counter.ts:4:10",
                "none of the probed places led out of its file within the bound",
                [
                    "for web/run.mjs",
                    "the declaration's own name it was asked about",
                ],
            ),
            (
                "a declaration's own name",
                LspError::ReadyProbeDeadline {
                    path: "/root/src/lib.rs".to_owned(),
                    line: 3,
                    character: 9,
                    after: Duration::from_secs(120),
                    last: bage::lsp::ProbeAnswer::Empty,
                    stderr: bage::lsp::StderrTail::default(),
                },
                GateAsked::OwnName(place("src/lib.rs", 3, 9, "run")),
                "the readiness probe at the declaration's own name `run` at src/lib.rs:4:10",
                "gave no answer at the declaration's own name it was asked about within the bound",
                ["for src/lib.rs", "none of the probed places"],
            ),
        ];
        for (name, source, asked, request, meaning, absent) in cases {
            let path = match &asked {
                GateAsked::Uses(places) => places[0].path.clone(),
                GateAsked::OwnName(place) => place.path.clone(),
                GateAsked::Nowhere => unreachable!("every row names its places"),
            };
            let refused = refusal_with_hint(
                "javascript",
                "tsserver",
                None,
                NotReady {
                    path,
                    source: Box::new(source),
                    asked,
                },
                Duration::from_secs(120),
                None,
                Utf8Path::new("/root"),
            );
            let CallEdgeError::TimedOut(timed) = &refused else {
                panic!("{name}: expected the time-bound refusal, got {refused:?}");
            };
            assert_eq!(timed.request, request, "{name}");
            let told = refused.to_string();
            let probed = format!("{request} ({PROBED_STYLE})");
            let last_seen = format!("Last seen, in bage's words ({BAGE_STYLE}): ");
            for needle in [probed.as_str(), meaning, "not told to load", &last_seen] {
                assert!(
                    told.contains(needle),
                    "{name}: missing {needle:?} in {told}"
                );
            }
            for needle in absent.into_iter().chain(["nested below"]) {
                assert!(!told.contains(needle), "{name}: {needle:?} in {told}");
            }
        }
    }

    /// The message reads which gate asked from its kind, never from the
    /// request's words: a request that only opens with a gate's words is
    /// named with its file and gets no gate's meaning.
    #[test]
    fn a_request_worded_like_a_gate_is_not_read_as_one() {
        let timed = ServerTimedOut {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            path: "src/lib.rs".into(),
            request: format!("{} as a method name", ready::AT_OWN_NAME),
            asked_at: AskedAt::Unnamed,
            bound: "ready_deadline_ms",
            after: Duration::from_secs(120),
            per_attempt: None,
            still_loading: false,
            own_bound: false,
            cause: "lsp: not ready".into(),
        };
        let told = timed.to_string();
        assert!(told.contains("as a method name for src/lib.rs"), "{told}");
        assert!(
            !told.contains("the declaration's own name it was asked about"),
            "{told}"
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
                asked: GateAsked::Nowhere,
            },
            Duration::from_secs(120),
            None,
            Utf8Path::new("/root"),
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
        // The scripted server refuses every definition question with the
        // declared missing-tool text.
        let argv = [
            [crate::testing::scripted_server_program(), "0".to_owned()].as_slice(),
            &crate::testing::refuse(
                "textDocument/definition",
                "",
                "needed [compiler-tool] missing",
            ),
        ]
        .concat();
        let mut client = Client::new_stdio(&argv).expect("spawn");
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
                asked: GateAsked::Nowhere,
            },
            Duration::from_secs(5),
            None,
            Utf8Path::new("/root"),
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
