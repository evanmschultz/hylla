//! The five language-server passes, asked as one chain per session.
//!
//! Every pass is planned before any server is asked: planning is local, so a
//! refusal it finds costs no query. Each session then waits on its own
//! readiness gate and, once it is ready, takes one slot and asks calls,
//! imports, implements, re-exports and declared bodies in that order, so no
//! session waits for a slower one between passes. The answers are folded pass
//! by pass in that same order, so the edges, the gaps and the error a failing
//! run reports never depend on which session finished first.
//!
//! A failure stops every session early. Once a session fails a pass, no
//! session begins a later one, but each still asks that pass and every one
//! before it: the fold then has each of those passes whole, and reports the
//! same pass and the same session's error whatever the timing. A failed
//! request trace stops every session before its next pass.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bage::lsp::{Client, RequestTraceSink};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{ArtifactRef, Edge, EdgeFamily, Node, NodeId, Snapshot};

use crate::embedding::EmbeddingUnits;
use crate::lsp::bodies::{self, BodiesPlan, DeclaredBodyEdges, DeclaredBodyError};
use crate::lsp::calls::{self, CallEdgeError, CallEdges, CallsPlan};
use crate::lsp::documents::Documents;
use crate::lsp::implements::{self, ImplementsEdgeError, ImplementsEdges, ImplementsPlan};
use crate::lsp::imports::{self, Deadlines, ImportEdgeError, ImportEdges, ImportsPlan};
use crate::lsp::re_exports::{self, ReExportEdges, ReExportError, ReExportsPlan};
use crate::lsp::ready::{PassFailure, ReadyGates};
use crate::lsp::session::{Asking, LspSessions, SessionOutput, SessionScope};
use crate::lsp::symbols::ContainmentDepth;
use crate::lsp::trace::{RunTrace, TraceCheck, TraceError};
use crate::parser::FileFacts;

/// Each pass's phase, in the order every session asks them. A pass's
/// requests are traced under its phase, and its time is recorded under it.
pub(crate) const PASSES: [&str; 5] = [
    "lsp.calls",
    "lsp.imports",
    "lsp.implements",
    "lsp.re_exports",
    "lsp.declared_bodies",
];

/// The sink each pass's requests are recorded in, in [`PASSES`] order; `None`
/// logs them at debug level.
pub(crate) type Sinks = [Option<Arc<dyn RequestTraceSink>>; 5];

/// Every pass, planned before any server is asked.
#[cfg_attr(test, derive(Default))]
pub(crate) struct Plans {
    calls: CallsPlan,
    imports: ImportsPlan,
    implements: ImplementsPlan,
    re_exports: ReExportsPlan,
    bodies: BodiesPlan,
}

/// The first pass that failed, in [`PASSES`] order, with its own refusal.
#[derive(Debug)]
pub(crate) enum PassError {
    Calls(CallEdgeError),
    Imports(ImportEdgeError),
    Implements(ImplementsEdgeError),
    ReExports(ReExportError),
    Bodies(DeclaredBodyError),
    /// The run's request trace failed before every session had asked the
    /// first pass it cut short, and no session failed that pass.
    Trace(TraceError),
}

/// Plans every pass for the languages `sessions` serve. Declared bodies are
/// planned from `edges` as they stand before any pass: they read only
/// `contains` edges, and no pass emits one.
///
/// # Errors
/// [`PassError`] of the first pass, in [`PASSES`] order, that could not be
/// planned.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    sessions: &LspSessions,
    units: &EmbeddingUnits,
    documents: &Documents,
    names: &HashMap<NodeId, u64>,
    facts: &[FileFacts],
    artifact: &ArtifactRef,
    nodes: &[Node],
    edges: &[Edge],
    depth: &ContainmentDepth,
) -> Result<Plans, PassError> {
    let served: HashSet<String> = sessions.languages().map(str::to_owned).collect();
    Ok(Plans {
        calls: calls::plan(&served, units, documents, names, nodes, depth)
            .map_err(PassError::Calls)?,
        imports: imports::plan(
            &served, units, documents, names, facts, artifact, nodes, depth,
        )
        .map_err(PassError::Imports)?,
        implements: implements::plan(&served, units, documents, names, nodes, depth)
            .map_err(PassError::Implements)?,
        re_exports: re_exports::plan(
            &served, units, documents, names, facts, artifact, nodes, depth,
        )
        .map_err(PassError::ReExports)?,
        bodies: bodies::plan(&served, units, documents, names, nodes, edges, depth)
            .map_err(PassError::Bodies)?,
    })
}

/// One session's share of every pass, and the wait before them. The real one
/// asks the planned questions; a test's stands in for a server.
pub(crate) trait Asks: Send + Sync + 'static {
    /// Blocks until the session's server is ready.
    fn wait(&self, scope: &SessionScope, client: &mut Client) -> Result<(), calls::Failed>;
    fn calls(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        deadlines: &mut Deadlines,
    ) -> Result<calls::Asked, calls::Failed>;
    fn imports(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        deadlines: &mut Deadlines,
    ) -> Result<imports::Asked, PassFailure>;
    fn implements(
        &self,
        scope: &SessionScope,
        client: &mut Client,
    ) -> Result<implements::Answered, PassFailure>;
    fn re_exports(
        &self,
        scope: &SessionScope,
        client: &mut Client,
    ) -> Result<re_exports::Asked, PassFailure>;
    fn bodies(
        &self,
        scope: &SessionScope,
        client: &mut Client,
    ) -> Result<Vec<bodies::Answer>, PassFailure>;
}

/// The planned questions, asked of a real server.
struct Planned {
    plans: Arc<Plans>,
    gate: Arc<calls::Gate>,
    root: Utf8PathBuf,
    ready: Arc<ReadyGates>,
    in_flight: NonZeroUsize,
}

impl Asks for Planned {
    fn wait(&self, scope: &SessionScope, client: &mut Client) -> Result<(), calls::Failed> {
        self.gate.wait(scope, client)
    }

    fn calls(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        deadlines: &mut Deadlines,
    ) -> Result<calls::Asked, calls::Failed> {
        let Self {
            plans,
            root,
            ready,
            in_flight,
            ..
        } = self;
        plans
            .calls
            .ask_session(scope, client, root, ready, *in_flight, deadlines)
    }

    fn imports(
        &self,
        scope: &SessionScope,
        client: &mut Client,
        deadlines: &mut Deadlines,
    ) -> Result<imports::Asked, PassFailure> {
        let Self {
            plans,
            root,
            ready,
            in_flight,
            ..
        } = self;
        plans
            .imports
            .ask_session(scope, client, root, ready, *in_flight, deadlines)
    }

    fn implements(
        &self,
        scope: &SessionScope,
        client: &mut Client,
    ) -> Result<implements::Answered, PassFailure> {
        let Self {
            plans,
            root,
            ready,
            in_flight,
            ..
        } = self;
        plans
            .implements
            .ask_session(scope, client, root, ready, *in_flight)
    }

    fn re_exports(
        &self,
        scope: &SessionScope,
        client: &mut Client,
    ) -> Result<re_exports::Asked, PassFailure> {
        let Self {
            plans,
            root,
            ready,
            in_flight,
            ..
        } = self;
        plans
            .re_exports
            .ask_session(scope, client, root, ready, *in_flight)
    }

    fn bodies(
        &self,
        scope: &SessionScope,
        client: &mut Client,
    ) -> Result<Vec<bodies::Answer>, PassFailure> {
        let Self {
            plans,
            root,
            ready,
            in_flight,
            ..
        } = self;
        plans
            .bodies
            .ask_session(scope, client, root, ready, *in_flight)
    }
}

/// When one session began and ended one pass.
type Span = (Instant, Instant);

/// One session's answers, pass by pass, as far as its chain went. Each pass
/// it did not ask is `None`: after its own failure, after a pass another
/// session failed, or once the trace failed. The fold reports the earliest
/// failed pass before it reads any later one.
#[derive(Default)]
pub(crate) struct Chain {
    calls: Option<Result<calls::Asked, calls::Failed>>,
    imports: Option<Result<imports::Asked, PassFailure>>,
    implements: Option<Result<implements::Answered, PassFailure>>,
    re_exports: Option<Result<re_exports::Asked, PassFailure>>,
    bodies: Option<Result<Vec<bodies::Answer>, PassFailure>>,
    spans: [Option<Span>; 5],
    /// The trace's failure, when it stopped this chain.
    trace: Option<TraceError>,
}

impl Chain {
    /// A session whose server never became ready: its calls pass failed.
    fn not_ready(failed: calls::Failed) -> Self {
        Self {
            calls: Some(Err(failed)),
            ..Self::default()
        }
    }
}

/// What the chains share beyond their own sessions: the run's request trace,
/// read before each pass, and each failure, told once every other chain can
/// see it. The real one is the run's trace; a test's records the failures.
pub(crate) trait Watch: Send + Sync + 'static {
    /// The trace's failure, once a request could not be recorded.
    fn traced(&self) -> Result<(), TraceError>;

    /// A session failed pass `at`, and every chain now stops after it.
    fn failed(&self, _at: usize) {}
}

impl Watch for TraceCheck {
    fn traced(&self) -> Result<(), TraceError> {
        self.check()
    }
}

/// What every session's chain reads before each pass, so one session's
/// failure stops the others.
struct Stop {
    /// The lowest pass, in [`PASSES`] order, any session failed; past the
    /// last pass while none has.
    failed_at: AtomicUsize,
    watch: Arc<dyn Watch>,
}

impl Stop {
    fn new(watch: Arc<dyn Watch>) -> Self {
        Self {
            failed_at: AtomicUsize::new(PASSES.len()),
            watch,
        }
    }

    fn failed(&self, at: usize) {
        self.failed_at.fetch_min(at, Ordering::SeqCst);
        self.watch.failed(at);
    }

    /// Whether pass `at` is still asked: no session failed a pass before it.
    /// The failed pass itself is asked, so its fold sees every session's
    /// answer and names the same failure whatever the timing.
    fn asks(&self, at: usize) -> bool {
        at <= self.failed_at.load(Ordering::SeqCst)
    }
}

/// Runs `pass` as pass number `at` of [`PASSES`]: its requests go to that
/// pass's sink, and its span is kept. `None` when `stop` says the pass is
/// not asked.
fn step<T, E>(
    chain: &mut Chain,
    at: usize,
    asking: &mut Asking<'_>,
    sinks: &Sinks,
    stop: &Stop,
    pass: impl FnOnce(&mut Client) -> Result<T, E>,
) -> Option<Result<T, E>> {
    if let Err(failed) = stop.watch.traced() {
        chain.trace = Some(failed);
        return None;
    }
    if !stop.asks(at) {
        return None;
    }
    asking.set_trace(sinks[at].clone());
    let began = Instant::now();
    let answered = pass(asking.client());
    chain.spans[at] = Some((began, Instant::now()));
    if answered.is_err() {
        stop.failed(at);
    }
    Some(answered)
}

/// Whether a pass ran and succeeded, so the chain goes on.
fn answered<T, E>(pass: &Option<Result<T, E>>) -> bool {
    matches!(pass, Some(Ok(_)))
}

/// Asks one session every pass in [`PASSES`] order, stopping at its first
/// failure or at the first pass `stop` says is not asked.
fn chain<A: Asks>(
    asks: &A,
    scope: &SessionScope,
    asking: &mut Asking<'_>,
    sinks: &Sinks,
    stop: &Stop,
) -> Chain {
    let mut chain = Chain::default();
    let mut deadlines = Deadlines::default();
    chain.calls = step(&mut chain, 0, asking, sinks, stop, |c| {
        asks.calls(scope, c, &mut deadlines)
    });
    if !answered(&chain.calls) {
        return chain;
    }
    chain.imports = step(&mut chain, 1, asking, sinks, stop, |c| {
        asks.imports(scope, c, &mut deadlines)
    });
    if !answered(&chain.imports) {
        return chain;
    }
    chain.implements = step(&mut chain, 2, asking, sinks, stop, |c| {
        asks.implements(scope, c)
    });
    if !answered(&chain.implements) {
        return chain;
    }
    chain.re_exports = step(&mut chain, 3, asking, sinks, stop, |c| {
        asks.re_exports(scope, c)
    });
    if !answered(&chain.re_exports) {
        return chain;
    }
    chain.bodies = step(&mut chain, 4, asking, sinks, stop, |c| {
        asks.bodies(scope, c)
    });
    chain
}

/// Every session waits on its gate at once, then runs its whole chain in one
/// of `parallelism` slots: a session still loading holds none. A server that
/// never gets ready fails calls, as a failed calls request would. `watch`'s
/// trace is read before each pass. One output per session, in language
/// order, each with how long its session waited.
pub(crate) async fn ask_chains<A: Asks>(
    sessions: &mut LspSessions,
    asks: Arc<A>,
    parallelism: NonZeroUsize,
    sinks: Sinks,
    watch: Arc<dyn Watch>,
) -> Vec<SessionOutput<(Duration, Chain)>> {
    let stop = Arc::new(Stop::new(watch));
    let (waiting, stopping) = (Arc::clone(&asks), Arc::clone(&stop));
    sessions
        .run_each_ready(
            parallelism,
            move |scope, client| {
                let waited = waiting.wait(scope, client);
                if waited.is_err() {
                    stopping.failed(0);
                }
                waited
            },
            move |scope, asking| Ok(chain(&*asks, scope, asking, &sinks, &stop)),
        )
        .await
        .into_iter()
        .map(|session| {
            session.map(|(waited, chain)| (waited, chain.unwrap_or_else(Chain::not_ready)))
        })
        .collect()
}

/// What the sessions answered, before any fold.
pub(crate) struct Asked {
    /// The wall time until the last server was ready.
    pub(crate) warm_up: Duration,
    /// Every pass, as its index in [`PASSES`] and the time from the first
    /// session beginning it to the last ending it: the passes some session
    /// asked in the order they ended, then each pass none asked, at zero. The
    /// passes run side by side, so these overlap and do not sum to the wall
    /// time.
    pub(crate) spans: Vec<(usize, Duration)>,
    chains: Vec<SessionOutput<Chain>>,
}

impl Asked {
    fn of(sessions: Vec<SessionOutput<(Duration, Chain)>>) -> Self {
        let warm_up = sessions
            .iter()
            .map(|session| session.output.0)
            .max()
            .unwrap_or_default();
        let (mut ended, mut unasked) = (Vec::new(), Vec::new());
        for at in 0..PASSES.len() {
            let reached = || sessions.iter().filter_map(|s| s.output.1.spans[at]);
            match (
                reached().map(|(began, _)| began).min(),
                reached().map(|(_, ended)| ended).max(),
            ) {
                (Some(began), Some(last)) => ended.push((last, at, last - began)),
                _ => unasked.push((at, Duration::ZERO)),
            }
        }
        ended.sort_unstable();
        let spans = ended
            .into_iter()
            .map(|(_, at, span)| (at, span))
            .chain(unasked)
            .collect();
        Self {
            warm_up,
            spans,
            chains: sessions
                .into_iter()
                .map(|session| session.map(|(_, chain)| chain))
                .collect(),
        }
    }
}

/// Asks every session, opened at `root`, its share of every pass, each
/// pass's requests recorded in `trace` under that pass. The servers' warm-up
/// runs first, inside each session's own task.
pub(crate) async fn ask(
    sessions: &mut LspSessions,
    plans: &Arc<Plans>,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    in_flight: NonZeroUsize,
    ready: &Arc<ReadyGates>,
    trace: &RunTrace,
) -> Asked {
    let warm_up = calls::WarmUp::start(sessions, ready, root);
    let planned = Arc::new(Planned {
        plans: Arc::clone(plans),
        gate: warm_up.gate(),
        root: root.to_owned(),
        ready: Arc::clone(ready),
        in_flight,
    });
    let sinks = PASSES.map(|pass| trace.sink(pass));
    let chains = ask_chains(
        sessions,
        planned,
        parallelism,
        sinks,
        Arc::new(trace.checker()),
    )
    .await;
    drop(warm_up);
    Asked::of(chains)
}

/// Every pass's result.
pub(crate) struct Folded {
    pub(crate) calls: CallEdges,
    pub(crate) imports: ImportEdges,
    pub(crate) implements: ImplementsEdges,
    pub(crate) re_exports: ReExportEdges,
    pub(crate) bodies: DeclaredBodyEdges,
}

impl Folded {
    /// How many edges each pass made, in [`PASSES`] order.
    pub(crate) fn counts(&self) -> [usize; 5] {
        [
            self.calls.edges.len(),
            self.imports.edges.len(),
            self.implements.edges.len(),
            self.re_exports.edges.len(),
            self.bodies.edges.len(),
        ]
    }

    /// Every edge the passes made, in [`PASSES`] order.
    pub(crate) fn edges(&self) -> impl Iterator<Item = &Edge> {
        self.calls
            .edges
            .iter()
            .chain(&self.imports.edges)
            .chain(&self.implements.edges)
            .chain(&self.re_exports.edges)
            .chain(&self.bodies.edges)
    }
}

/// One pass's answers from every session, in language order.
///
/// A session with no answer to pass `at` leaves a gap. When some session's
/// answer to the pass failed, the gaps are skipped and the pass's fold
/// reports that failure, so a trace that failed and kept another session
/// from asking never hides it. A session stopped early by a failed pass
/// never gets here: the fold of that earlier pass reported it.
///
/// # Errors
/// When no answer failed, for the first session with a gap: the trace's
/// failure when it stopped that session, or else `unasked` of the session.
fn answers<T, E>(
    chains: &mut [SessionOutput<Chain>],
    at: usize,
    pass: impl Fn(&mut Chain) -> Option<Result<T, E>>,
    unasked: impl FnOnce(String, String, String) -> PassError,
) -> Result<Vec<SessionOutput<Result<T, E>>>, PassError> {
    let mut answered = Vec::with_capacity(chains.len());
    let mut gap = None;
    for session in chains.iter_mut() {
        match pass(&mut session.output) {
            Some(answer) => answered.push(session.with(answer)),
            None if gap.is_none() => {
                gap = Some((
                    session.language.clone(),
                    session.command.clone(),
                    session.output.trace.clone(),
                ));
            }
            None => {}
        }
    }
    match gap {
        Some((language, command, trace)) if !answered.iter().any(|s| s.output.is_err()) => {
            Err(match trace {
                Some(failed) => PassError::Trace(failed),
                None => unasked(
                    language,
                    command,
                    format!(
                        "the {} pass was not asked of this server, and no failure says why",
                        PASSES[at]
                    ),
                ),
            })
        }
        _ => Ok(answered),
    }
}

/// Folds the answers pass by pass in [`PASSES`] order. The first pass with a
/// failed session fails them all, whichever session failed first in time; a
/// pass the failed trace kept a session from asking, and that no session
/// failed, fails them all with the trace's error. `session_call_timeout` is
/// the session-wide per-request wait, named in a time-bound refusal.
///
/// # Errors
/// [`PassError`] of the first pass, in [`PASSES`] order, that failed or that
/// a session did not ask.
pub(crate) fn fold(
    plans: &Plans,
    asked: Asked,
    root: &Utf8Path,
    session_call_timeout: Duration,
    documents: &Documents,
    artifact: &ArtifactRef,
    version: Snapshot,
) -> Result<Folded, PassError> {
    let mut chains = asked.chains;
    let calls = calls::fold(
        &plans.calls,
        answers(
            &mut chains,
            0,
            |c| c.calls.take(),
            |language, command, cause| {
                PassError::Calls(CallEdgeError::Query {
                    language,
                    command,
                    cause,
                })
            },
        )?,
        root,
        session_call_timeout,
        artifact,
        version,
    )
    .map_err(PassError::Calls)?;
    let imports = imports::fold(
        &plans.imports,
        &calls.resolved_sites,
        answers(
            &mut chains,
            1,
            |c| c.imports.take(),
            |language, command, cause| {
                PassError::Imports(ImportEdgeError::Query {
                    language,
                    command,
                    cause,
                })
            },
        )?,
        root,
        artifact,
        version,
    )
    .map_err(PassError::Imports)?;
    let implements = implements::fold(
        &plans.implements,
        answers(
            &mut chains,
            2,
            |c| c.implements.take(),
            |language, command, cause| {
                PassError::Implements(ImplementsEdgeError::Query {
                    language,
                    command,
                    cause,
                })
            },
        )?,
        root,
        artifact,
        version,
    )
    .map_err(PassError::Implements)?;
    let re_exports = re_exports::fold(
        &plans.re_exports,
        answers(
            &mut chains,
            3,
            |c| c.re_exports.take(),
            |language, command, cause| {
                PassError::ReExports(ReExportError::Query {
                    language,
                    command,
                    cause,
                })
            },
        )?,
        root,
        documents,
        artifact,
        version,
    )
    .map_err(PassError::ReExports)?;
    let bodies = bodies::fold(
        &plans.bodies,
        answers(
            &mut chains,
            4,
            |c| c.bodies.take(),
            |language, command, cause| {
                PassError::Bodies(DeclaredBodyError::Query {
                    language,
                    command,
                    cause,
                })
            },
        )?,
        root,
        documents,
        artifact,
        version,
    )
    .map_err(PassError::Bodies)?;
    let folded = Folded {
        calls,
        imports,
        implements,
        re_exports,
        bodies,
    };
    // Declared bodies were planned from the edges before any pass, which
    // holds only while no pass makes a `contains` edge.
    debug_assert!(
        folded
            .edges()
            .all(|edge| edge.edge_family != EdgeFamily::Contains),
        "a language-server pass made a contains edge"
    );
    Ok(folded)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex};

    use bage::lsp::{LspError, RequestTraceEvent};
    use hylla_model::{NodeIdBuilder, Scope};

    use super::*;
    use crate::lsp::imports::ImportEdgeError;
    use crate::lsp::ready::NotReady;
    use crate::lsp::session::IdleSessions;
    use crate::lsp::trace::TraceFailureKind;
    use crate::source::SourceTree;

    /// One step of a session: its readiness wait, or one pass.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    enum Step {
        Wait,
        Pass(usize),
    }

    /// A step beginning or ending, in the order the sessions reached them.
    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Event {
        Began(String, Step),
        Ended(String, Step),
        /// A session failed this pass, and every chain can see it.
        Stopped(usize),
    }

    fn began(session: &str, step: Step) -> Event {
        Event::Began(session.to_owned(), step)
    }

    fn ended(session: &str, step: Step) -> Event {
        Event::Ended(session.to_owned(), step)
    }

    fn stopped(at: usize) -> Event {
        Event::Stopped(at)
    }

    /// How long a held step waits before the test calls it stuck. It only
    /// turns a hang into a failure; no test reads the clock.
    const STUCK: Duration = Duration::from_secs(60);

    /// A stand-in for the servers. Each step answers at once, except a step
    /// the test holds until other steps have happened: each test sets the
    /// order it needs by events, never by time.
    #[derive(Default)]
    struct Script {
        /// A held step, once begun, ends only after every event listed.
        holds: BTreeMap<(String, Step), Vec<Event>>,
        failures: BTreeSet<(String, Step)>,
        /// The step during which the run's trace fails, as a full channel does.
        trace_fails_in: Option<(String, Step)>,
        trace: Mutex<Option<TraceError>>,
        /// Each pass also asks the idle server one hover at the pass's own
        /// line, at `root`, so its trace lines can be read.
        hover_at: Option<Utf8PathBuf>,
        events: Mutex<Vec<Event>>,
        happened: Condvar,
        asking: AtomicUsize,
        most_asking: AtomicUsize,
    }

    fn refused() -> LspError {
        LspError::Refused {
            method: "scripted".to_owned(),
            code: None,
            message: "scripted failure".to_owned(),
        }
    }

    impl Script {
        fn hold(
            mut self,
            session: &str,
            step: Step,
            until: impl IntoIterator<Item = Event>,
        ) -> Self {
            self.holds
                .insert((session.to_owned(), step), until.into_iter().collect());
            self
        }

        fn fails(mut self, session: &str, step: Step) -> Self {
            self.failures.insert((session.to_owned(), step));
            self
        }

        fn trace_fails_in(mut self, session: &str, step: Step) -> Self {
            self.trace_fails_in = Some((session.to_owned(), step));
            self
        }

        /// The run's trace check, failing once the scripted step has failed it.
        fn watch(self: &Arc<Self>) -> Arc<dyn Watch> {
            Arc::clone(self) as Arc<dyn Watch>
        }

        fn record(&self, event: Event) {
            self.events.lock().unwrap().push(event);
            self.happened.notify_all();
        }

        fn run(
            &self,
            scope: &SessionScope,
            client: &mut Client,
            step: Step,
        ) -> Result<(), LspError> {
            let label = scope.label().to_owned();
            if let Step::Pass(_) = step {
                let now = self.asking.fetch_add(1, Ordering::SeqCst) + 1;
                self.most_asking.fetch_max(now, Ordering::SeqCst);
            }
            self.record(Event::Began(label.clone(), step));
            if let (Some(root), Step::Pass(pass)) = (&self.hover_at, step) {
                let path = root.join("a.rs");
                let line = u32::try_from(pass).expect("a pass index fits a line");
                let _ = client.hover(path.as_str(), "fn a() {}\n", line, 0);
            }
            if let Some(until) = self.holds.get(&(label.clone(), step)) {
                let mut events = self.events.lock().unwrap();
                while let Some(missing) = until.iter().find(|event| !events.contains(event)) {
                    let (next, waited) = self.happened.wait_timeout(events, STUCK).unwrap();
                    events = next;
                    if waited.timed_out() {
                        let seen = events.clone();
                        drop(events);
                        panic!(
                            "{label} {step:?} waited for {missing:?}, which never happened: {seen:?}"
                        );
                    }
                }
            }
            if self.trace_fails_in.as_ref() == Some(&(label.clone(), step)) {
                *self.trace.lock().unwrap() = Some(TraceError {
                    path: "trace.jsonl".into(),
                    kind: TraceFailureKind::ChannelFull,
                    cause: "scripted full channel".to_owned(),
                });
            }
            if let Step::Pass(_) = step {
                self.asking.fetch_sub(1, Ordering::SeqCst);
            }
            let failed = self.failures.contains(&(label.clone(), step));
            self.record(Event::Ended(label, step));
            if failed { Err(refused()) } else { Ok(()) }
        }

        fn events(&self) -> Vec<Event> {
            self.events.lock().unwrap().clone()
        }

        /// The passes `session` began, in order.
        fn passes_of(&self, session: &str) -> Vec<usize> {
            self.events()
                .into_iter()
                .filter_map(|event| match event {
                    Event::Began(s, Step::Pass(pass)) if s == session => Some(pass),
                    _ => None,
                })
                .collect()
        }

        fn before(&self, first: &Event, then: &Event) -> bool {
            let events = self.events();
            let at = |event: &Event| events.iter().position(|e| e == event);
            matches!((at(first), at(then)), (Some(a), Some(b)) if a < b)
        }
    }

    impl Watch for Script {
        fn traced(&self) -> Result<(), TraceError> {
            self.trace.lock().unwrap().clone().map_or(Ok(()), Err)
        }

        fn failed(&self, at: usize) {
            self.record(Event::Stopped(at));
        }
    }

    impl Asks for Script {
        fn wait(&self, scope: &SessionScope, client: &mut Client) -> Result<(), calls::Failed> {
            self.run(scope, client, Step::Wait)
                .map_err(|source| NotReady {
                    path: Utf8PathBuf::from("a.rs"),
                    source: Box::new(source),
                    asked: crate::lsp::ready::GateAsked::Nowhere,
                })
        }

        fn calls(
            &self,
            scope: &SessionScope,
            client: &mut Client,
            _deadlines: &mut Deadlines,
        ) -> Result<calls::Asked, calls::Failed> {
            self.run(scope, client, Step::Pass(0))
                .map(|()| calls::Asked::default())
                .map_err(|source| NotReady {
                    path: Utf8PathBuf::from("a.rs"),
                    source: Box::new(source),
                    asked: crate::lsp::ready::GateAsked::Nowhere,
                })
        }

        fn imports(
            &self,
            scope: &SessionScope,
            client: &mut Client,
            _deadlines: &mut Deadlines,
        ) -> Result<imports::Asked, PassFailure> {
            self.run(scope, client, Step::Pass(1))
                .map(|()| (Vec::new(), Vec::new()))
                .map_err(PassFailure::Server)
        }

        fn implements(
            &self,
            scope: &SessionScope,
            client: &mut Client,
        ) -> Result<implements::Answered, PassFailure> {
            self.run(scope, client, Step::Pass(2))
                .map(|()| implements::Answered::default())
                .map_err(PassFailure::Server)
        }

        fn re_exports(
            &self,
            scope: &SessionScope,
            client: &mut Client,
        ) -> Result<re_exports::Asked, PassFailure> {
            self.run(scope, client, Step::Pass(3))
                .map(|()| (re_exports::Plan::default(), Vec::new()))
                .map_err(PassFailure::Server)
        }

        fn bodies(
            &self,
            scope: &SessionScope,
            client: &mut Client,
        ) -> Result<Vec<bodies::Answer>, PassFailure> {
            self.run(scope, client, Step::Pass(4))
                .map(|()| Vec::new())
                .map_err(PassFailure::Server)
        }
    }

    fn no_sinks() -> Sinks {
        std::array::from_fn(|_| None)
    }

    fn slots(n: usize) -> NonZeroUsize {
        NonZeroUsize::new(n).unwrap()
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/passes", "main").expect("artifact")
    }

    const EVERY_PASS: [usize; 5] = [0, 1, 2, 3, 4];

    /// Asks `script` of one idle session per language in `languages`,
    /// then folds the answers.
    async fn run(
        languages: &[&str],
        parallelism: usize,
        script: &Arc<Script>,
    ) -> Result<Folded, PassError> {
        let mut idle = IdleSessions::start(languages, Duration::from_secs(5)).await;
        let root = idle.sessions.root().to_owned();
        let chains = ask_chains(
            &mut idle.sessions,
            Arc::clone(script),
            slots(parallelism),
            no_sinks(),
            script.watch(),
        )
        .await;
        idle.sessions.close().await;
        folded(chains, &root)
    }

    fn folded(
        chains: Vec<SessionOutput<(Duration, Chain)>>,
        root: &Utf8Path,
    ) -> Result<Folded, PassError> {
        let documents = Documents::new(Arc::new(SourceTree::dir(root.to_owned())));
        fold(
            &Plans::default(),
            Asked::of(chains),
            root,
            Duration::from_secs(5),
            &documents,
            &artifact(),
            Snapshot::committed(1).unwrap(),
        )
    }

    /// A session that is ready goes on to its next pass at once: it never
    /// waits for a slower session to end the pass before. Go's calls end only
    /// once rust has begun its imports.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_ready_session_starts_imports_while_a_slower_one_is_still_on_calls() {
        let script =
            Arc::new(Script::default().hold("go", Step::Pass(0), [began("rust", Step::Pass(1))]));
        let folded = run(&["go", "rust"], 2, &script).await;
        assert!(folded.is_ok(), "{:?}", folded.err());
        assert!(
            script.before(&began("rust", Step::Pass(1)), &ended("go", Step::Pass(0))),
            "{:?}",
            script.events()
        );
        assert_eq!(script.passes_of("go"), EVERY_PASS);
        assert_eq!(script.passes_of("rust"), EVERY_PASS);
    }

    /// The error reported is the earliest pass's, never the first to happen:
    /// go fails imports first, rust fails calls after it, and calls wins.
    /// Typescript ends its calls once rust's failure stops the run, so it asks
    /// nothing more.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_earliest_pass_fails_the_run_whichever_failed_first() {
        let script = Arc::new(
            Script::default()
                .fails("go", Step::Pass(1))
                .hold("rust", Step::Pass(0), [ended("go", Step::Pass(1))])
                .fails("rust", Step::Pass(0))
                .hold("typescript", Step::Pass(0), [stopped(0)]),
        );
        let folded = run(&["go", "rust", "typescript"], 3, &script).await;
        assert!(
            matches!(folded, Err(PassError::Calls(_))),
            "{:?}",
            folded.err()
        );
        assert_eq!(script.passes_of("go"), [0, 1]);
        assert_eq!(script.passes_of("rust"), [0]);
        assert_eq!(script.passes_of("typescript"), [0]);
    }

    /// A failed pass stops every other session after that pass: a session
    /// still on it finishes it, so the failing pass is whole when it is
    /// folded, and asks no later pass.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_pass_stops_every_other_session_after_that_pass() {
        let script = Arc::new(Script::default().fails("go", Step::Pass(1)).hold(
            "rust",
            Step::Pass(1),
            [stopped(1)],
        ));
        let folded = run(&["go", "rust"], 2, &script).await;
        assert!(
            matches!(folded, Err(PassError::Imports(_))),
            "{:?}",
            folded.err()
        );
        assert_eq!(script.passes_of("go"), [0, 1]);
        assert_eq!(script.passes_of("rust"), [0, 1], "{:?}", script.events());
    }

    /// A server that never gets ready fails calls, so every other session
    /// asks calls and nothing after it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_that_never_gets_ready_stops_the_others_after_calls() {
        let script = Arc::new(Script::default().fails("go", Step::Wait).hold(
            "rust",
            Step::Pass(0),
            [stopped(0)],
        ));
        let folded = run(&["go", "rust"], 2, &script).await;
        assert!(
            matches!(folded, Err(PassError::Calls(_))),
            "{:?}",
            folded.err()
        );
        assert_eq!(script.passes_of("go"), [0; 0]);
        assert_eq!(script.passes_of("rust"), [0], "{:?}", script.events());
    }

    /// With six sessions and four slots, a session still loading holds no
    /// slot: the two loading ones get ready only once the four ready ones are
    /// all asking calls at once, which four slots allow and two would not.
    /// No more than four ever ask at once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_loading_session_holds_no_slot_and_at_most_the_slots_ask_at_once() {
        let ready = ["l2", "l3", "l4", "l5"];
        let all_asking = || ready.map(|session| began(session, Step::Pass(0)));
        let mut script = Script::default().hold("l0", Step::Wait, all_asking()).hold(
            "l1",
            Step::Wait,
            all_asking(),
        );
        for session in ready {
            script = script.hold(session, Step::Pass(0), all_asking());
        }
        let script = Arc::new(script);
        let folded = run(&["l0", "l1", "l2", "l3", "l4", "l5"], 4, &script).await;
        assert!(folded.is_ok(), "{:?}", folded.err());
        for session in ["l0", "l1", "l2", "l3", "l4", "l5"] {
            assert_eq!(script.passes_of(session), EVERY_PASS, "{session}");
        }
        assert_eq!(
            script.most_asking.load(Ordering::SeqCst),
            4,
            "{:?}",
            script.events()
        );
    }

    /// A failed trace stops every session before its next pass, and the
    /// trace's error is the run's: the passes it cut short are not whole.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_trace_stops_every_session_before_its_next_pass() {
        let script = Arc::new(
            Script::default()
                .hold("go", Step::Pass(1), [began("rust", Step::Pass(1))])
                .trace_fails_in("go", Step::Pass(1))
                .hold("rust", Step::Pass(1), [ended("go", Step::Pass(1))]),
        );
        let folded = run(&["go", "rust"], 2, &script).await;
        assert!(
            matches!(folded, Err(PassError::Trace(_))),
            "{:?}",
            folded.err()
        );
        assert_eq!(script.passes_of("go"), [0, 1]);
        assert_eq!(script.passes_of("rust"), [0, 1], "{:?}", script.events());
    }

    /// When the trace and a pass both fail, the earliest pass with a failure
    /// or a gap fails the run, and in that pass a session's own failure wins
    /// over the trace's: the failure is what the run reports, and the trace
    /// only kept other sessions from asking. A pass with gaps and no failure
    /// reports the trace's error.
    #[tokio::test(flavor = "multi_thread")]
    async fn when_the_trace_and_a_pass_both_fail_the_earlier_wins() {
        let cases = [
            (
                "trace fails during the failing pass, another session on it",
                Script::default()
                    .hold("go", Step::Pass(1), [began("rust", Step::Pass(1))])
                    .fails("go", Step::Pass(1))
                    .trace_fails_in("go", Step::Pass(1))
                    .hold("rust", Step::Pass(1), [ended("go", Step::Pass(1))]),
                "imports",
            ),
            (
                "trace fails during the failing pass, a later session never begins it",
                Script::default()
                    .hold("go", Step::Pass(1), [began("rust", Step::Pass(0))])
                    .fails("go", Step::Pass(1))
                    .trace_fails_in("go", Step::Pass(1))
                    .hold("rust", Step::Pass(0), [ended("go", Step::Pass(1))]),
                "imports",
            ),
            (
                "trace fails during the failing pass, an earlier session never begins it",
                Script::default()
                    .hold("rust", Step::Pass(1), [began("go", Step::Pass(0))])
                    .fails("rust", Step::Pass(1))
                    .trace_fails_in("rust", Step::Pass(1))
                    .hold("go", Step::Pass(0), [ended("rust", Step::Pass(1))]),
                "imports",
            ),
            (
                "trace fails a pass before the failing one",
                Script::default()
                    .fails("rust", Step::Pass(2))
                    .hold("go", Step::Pass(0), [ended("rust", Step::Pass(2))])
                    .trace_fails_in("go", Step::Pass(0)),
                "trace",
            ),
        ];
        for (case, script, wins) in cases {
            let script = Arc::new(script);
            let won = match run(&["go", "rust"], 2, &script).await {
                Err(PassError::Imports(_)) => "imports",
                Err(PassError::Implements(_)) => "implements",
                Err(PassError::Trace(_)) => "trace",
                other => panic!("{case}: {:?}", other.err()),
            };
            assert_eq!(won, wins, "{case}: {:?}", script.events());
        }
    }

    /// One traced request: the phase of the sink it reached, its session,
    /// method and line.
    type Line = (&'static str, String, String, Option<u64>);

    /// Records each traced request under the phase of the sink it reached.
    struct Recording {
        phase: &'static str,
        lines: Arc<Mutex<Vec<Line>>>,
    }

    impl RequestTraceSink for Recording {
        fn record(&self, event: &RequestTraceEvent) {
            self.lines.lock().unwrap().push((
                self.phase,
                event.session.clone(),
                event.method.clone(),
                event.line,
            ));
        }
    }

    /// Each pass asks at its own line, so a trace line under another pass's
    /// phase shows a request recorded in the wrong pass.
    #[tokio::test(flavor = "multi_thread")]
    async fn every_trace_line_keeps_its_own_pass_phase() {
        let mut idle = IdleSessions::start(&["go", "rust"], Duration::from_millis(100)).await;
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sinks: Sinks = PASSES.map(|phase| {
            Some(Arc::new(Recording {
                phase,
                lines: Arc::clone(&lines),
            }) as Arc<dyn RequestTraceSink>)
        });
        let script = Arc::new(Script {
            hover_at: Some(idle.sessions.root().to_owned()),
            ..Script::default()
        });
        ask_chains(
            &mut idle.sessions,
            Arc::clone(&script),
            slots(2),
            sinks,
            script.watch(),
        )
        .await;
        idle.sessions.close().await;
        let lines = lines.lock().unwrap();
        let hovers: Vec<_> = lines
            .iter()
            .filter(|(_, _, method, _)| method == "textDocument/hover")
            .collect();
        let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
        for (phase, session, _, line) in &hovers {
            let asked_in = line.and_then(|l| PASSES.get(l as usize)).copied();
            assert_eq!(Some(*phase), asked_in, "{hovers:?}");
            seen.insert((session.as_str(), phase));
        }
        let sessions: BTreeSet<&str> = hovers.iter().map(|(_, s, _, _)| s.as_str()).collect();
        assert_eq!(sessions.len(), 2, "{hovers:?}");
        assert_eq!(seen.len(), 2 * PASSES.len(), "{hovers:?}");
    }

    /// A session with no answer to a pass and nothing that says why is
    /// refused as that pass's error, never a panic.
    #[test]
    fn a_pass_a_session_was_not_asked_is_an_error_not_a_panic() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let root = Utf8Path::from_path(dir.path()).expect("utf8 tempdir");
        let only_calls = Chain {
            calls: Some(Ok(calls::Asked::default())),
            ..Chain::default()
        };
        let session = SessionOutput {
            language: "go".to_owned(),
            command: "gopls".to_owned(),
            install_hint: None,
            query_bounds: None,
            output: (Duration::ZERO, only_calls),
        };
        let folded = folded(vec![session], root);
        assert!(
            matches!(
                &folded,
                Err(PassError::Imports(ImportEdgeError::Query { language, .. })) if language == "go"
            ),
            "{:?}",
            folded.err()
        );
    }

    /// Declared bodies are planned from the edges before any pass, so no pass
    /// may make a `contains` edge.
    #[test]
    fn no_pass_makes_a_contains_edge() {
        let node = |name: &str| NodeIdBuilder::new(&artifact()).segment(name).build();
        let (from, to) = (node("a"), node("b"));
        let scope = Scope::Artifact(artifact());
        let version = Snapshot::committed(1).unwrap();
        let made = [
            calls::calls_edge(from.clone(), to.clone(), &scope, version),
            imports::imports_edge(from.clone(), to.clone(), &scope, version),
            implements::implements_edge(from.clone(), to.clone(), &scope, version),
            re_exports::re_exports_edge(from.clone(), to.clone(), &scope, version),
            bodies::declared_body_edge(from, to, &scope, version),
        ];
        for (pass, edge) in PASSES.iter().zip(&made) {
            assert_ne!(edge.edge_family, EdgeFamily::Contains, "{pass}");
        }
    }
}
