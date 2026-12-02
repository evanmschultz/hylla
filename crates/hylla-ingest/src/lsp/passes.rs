//! The five language-server passes, asked as one chain per session.
//!
//! Every pass is planned before any server is asked: planning is local, so a
//! refusal it finds costs no query. Each session then waits on its own
//! readiness gate and, once it is ready, takes one slot and asks calls,
//! imports, implements, re-exports and declared bodies in that order, so no
//! session waits for a slower one between passes. The answers are folded pass
//! by pass in that same order, so the edges, the gaps and the error a failing
//! run reports never depend on which session finished first.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bage::lsp::{Client, RequestTraceSink};
use camino::{Utf8Path, Utf8PathBuf};
use hylla_model::{ArtifactRef, Edge, EdgeFamily, Node, NodeId, Snapshot};

use crate::embedding::EmbeddingUnits;
use crate::lsp::bodies::{self, BodiesPlan, DeclaredBodyEdges, DeclaredBodyError};
use crate::lsp::calls::{self, CallEdgeError, CallEdges, CallsPlan};
use crate::lsp::documents::Documents;
use crate::lsp::implements::{self, ImplementsEdgeError, ImplementsEdges, ImplementsPlan};
use crate::lsp::imports::{self, ImportEdgeError, ImportEdges, ImportsPlan};
use crate::lsp::re_exports::{self, ReExportEdges, ReExportError, ReExportsPlan};
use crate::lsp::ready::{PassFailure, ReadyGates};
use crate::lsp::session::{Asking, LspSessions, SessionOutput, SessionScope};
use crate::lsp::symbols::ContainmentDepth;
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
    ) -> Result<calls::Asked, calls::Failed>;
    fn imports(
        &self,
        scope: &SessionScope,
        client: &mut Client,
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
            .ask_session(scope, client, root, ready, *in_flight)
    }

    fn imports(
        &self,
        scope: &SessionScope,
        client: &mut Client,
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
            .ask_session(scope, client, root, ready, *in_flight)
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

/// One session's answers, pass by pass, as far as its chain went. A session
/// stops at its own first failure, so each pass after it is `None`; the fold
/// of the failed pass reports it before any later pass is read.
#[derive(Default)]
pub(crate) struct Chain {
    calls: Option<Result<calls::Asked, calls::Failed>>,
    imports: Option<Result<imports::Asked, PassFailure>>,
    implements: Option<Result<implements::Answered, PassFailure>>,
    re_exports: Option<Result<re_exports::Asked, PassFailure>>,
    bodies: Option<Result<Vec<bodies::Answer>, PassFailure>>,
    spans: [Option<Span>; 5],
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

/// Runs `pass` as pass number `at` of [`PASSES`]: its requests go to that
/// pass's sink, and its span is kept.
fn step<T, E>(
    chain: &mut Chain,
    at: usize,
    asking: &mut Asking<'_>,
    sinks: &Sinks,
    pass: impl FnOnce(&mut Client) -> Result<T, E>,
) -> Option<Result<T, E>> {
    asking.set_trace(sinks[at].clone());
    let began = Instant::now();
    let answered = pass(asking.client());
    chain.spans[at] = Some((began, Instant::now()));
    Some(answered)
}

/// Whether a pass ran and succeeded, so the chain goes on.
fn answered<T, E>(pass: &Option<Result<T, E>>) -> bool {
    matches!(pass, Some(Ok(_)))
}

/// Asks one session every pass in [`PASSES`] order, stopping at its first
/// failure.
fn chain<A: Asks>(asks: &A, scope: &SessionScope, asking: &mut Asking<'_>, sinks: &Sinks) -> Chain {
    let mut chain = Chain::default();
    chain.calls = step(&mut chain, 0, asking, sinks, |c| asks.calls(scope, c));
    if !answered(&chain.calls) {
        return chain;
    }
    chain.imports = step(&mut chain, 1, asking, sinks, |c| asks.imports(scope, c));
    if !answered(&chain.imports) {
        return chain;
    }
    chain.implements = step(&mut chain, 2, asking, sinks, |c| asks.implements(scope, c));
    if !answered(&chain.implements) {
        return chain;
    }
    chain.re_exports = step(&mut chain, 3, asking, sinks, |c| asks.re_exports(scope, c));
    if !answered(&chain.re_exports) {
        return chain;
    }
    chain.bodies = step(&mut chain, 4, asking, sinks, |c| asks.bodies(scope, c));
    chain
}

/// Every session waits on its gate at once, then runs its whole chain in one
/// of `parallelism` slots: a session still loading holds none. One output per
/// session, in language order, each with how long its session waited.
pub(crate) async fn ask_chains<A: Asks>(
    sessions: &mut LspSessions,
    asks: Arc<A>,
    parallelism: NonZeroUsize,
    sinks: Sinks,
) -> Vec<SessionOutput<(Duration, Chain)>> {
    let waiting = Arc::clone(&asks);
    sessions
        .run_each_ready(
            parallelism,
            move |scope, client| waiting.wait(scope, client),
            move |scope, asking| Ok(chain(&*asks, scope, asking, &sinks)),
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
    /// Per pass, in [`PASSES`] order, from the first session beginning it to
    /// the last ending it; zero for a pass no session reached. The passes run
    /// side by side, so these overlap and do not sum to the wall time.
    pub(crate) spans: [Duration; 5],
    chains: Vec<SessionOutput<Chain>>,
}

impl Asked {
    fn of(sessions: Vec<SessionOutput<(Duration, Chain)>>) -> Self {
        let warm_up = sessions
            .iter()
            .map(|session| session.output.0)
            .max()
            .unwrap_or_default();
        let spans = std::array::from_fn(|at| {
            let reached = || sessions.iter().filter_map(|s| s.output.1.spans[at]);
            match (
                reached().map(|(began, _)| began).min(),
                reached().map(|(_, ended)| ended).max(),
            ) {
                (Some(began), Some(ended)) => ended - began,
                _ => Duration::ZERO,
            }
        });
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

/// Asks every session, opened at `root`, its share of every pass. The
/// servers' warm-up runs first, inside each session's own task.
pub(crate) async fn ask(
    sessions: &mut LspSessions,
    plans: &Arc<Plans>,
    root: &Utf8Path,
    parallelism: NonZeroUsize,
    in_flight: NonZeroUsize,
    ready: &Arc<ReadyGates>,
    sinks: Sinks,
) -> Asked {
    let warm_up = calls::WarmUp::start(sessions, ready, root);
    let planned = Arc::new(Planned {
        plans: Arc::clone(plans),
        gate: warm_up.gate(),
        root: root.to_owned(),
        ready: Arc::clone(ready),
        in_flight,
    });
    let chains = ask_chains(sessions, planned, parallelism, sinks).await;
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
fn answers<T>(
    chains: &mut [SessionOutput<Chain>],
    pass: impl Fn(&mut Chain) -> Option<T>,
) -> Vec<SessionOutput<T>> {
    chains
        .iter_mut()
        .map(|session| {
            let answered = pass(&mut session.output)
                .expect("a chain stops only at a failure, which an earlier pass's fold reports");
            session.with(answered)
        })
        .collect()
}

/// Folds the answers pass by pass in [`PASSES`] order. The first pass with a
/// failed session fails them all, whichever session failed first in time.
/// `session_call_timeout` is the session-wide per-request wait, named in a
/// time-bound refusal.
///
/// # Errors
/// [`PassError`] of the first pass, in [`PASSES`] order, that failed.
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
        answers(&mut chains, |c| c.calls.take()),
        root,
        session_call_timeout,
        artifact,
        version,
    )
    .map_err(PassError::Calls)?;
    let imports = imports::fold(
        &plans.imports,
        answers(&mut chains, |c| c.imports.take()),
        root,
        artifact,
        version,
    )
    .map_err(PassError::Imports)?;
    let implements = implements::fold(
        &plans.implements,
        answers(&mut chains, |c| c.implements.take()),
        root,
        artifact,
        version,
    )
    .map_err(PassError::Implements)?;
    let re_exports = re_exports::fold(
        &plans.re_exports,
        answers(&mut chains, |c| c.re_exports.take()),
        root,
        documents,
        artifact,
        version,
    )
    .map_err(PassError::ReExports)?;
    let bodies = bodies::fold(
        &plans.bodies,
        answers(&mut chains, |c| c.bodies.take()),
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
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use bage::lsp::{LspError, RequestTraceEvent};
    use hylla_model::{NodeIdBuilder, Scope};

    use super::*;
    use crate::lsp::ready::NotReady;
    use crate::lsp::session::IdleSessions;
    use crate::source::SourceTree;

    /// A stand-in for the servers: each session waits and answers each pass
    /// after the delay the test gives it, failing the passes it is told to.
    #[derive(Default)]
    struct Script {
        waits: BTreeMap<&'static str, Duration>,
        delays: BTreeMap<(String, usize), Duration>,
        failures: BTreeSet<(&'static str, usize)>,
        /// Each pass also asks the idle server one hover at the pass's own
        /// line, at `root`, so its trace lines can be read.
        hover_at: Option<Utf8PathBuf>,
        /// Per session and pass, when it began and ended.
        ran: Mutex<BTreeMap<(String, usize), Span>>,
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
        fn wait_for(mut self, session: &'static str, wait: Duration) -> Self {
            self.waits.insert(session, wait);
            self
        }

        fn slow(mut self, session: &'static str, pass: usize, delay: Duration) -> Self {
            self.delays.insert((session.to_owned(), pass), delay);
            self
        }

        fn every_pass(mut self, sessions: &[&'static str], delay: Duration) -> Self {
            for session in sessions {
                for pass in 0..PASSES.len() {
                    self.delays.insert(((*session).to_owned(), pass), delay);
                }
            }
            self
        }

        fn fails(mut self, session: &'static str, pass: usize) -> Self {
            self.failures.insert((session, pass));
            self
        }

        fn run(
            &self,
            scope: &SessionScope,
            client: &mut Client,
            pass: usize,
        ) -> Result<(), LspError> {
            let label = scope.label();
            let now = self.asking.fetch_add(1, Ordering::SeqCst) + 1;
            self.most_asking.fetch_max(now, Ordering::SeqCst);
            let began = Instant::now();
            if let Some(root) = &self.hover_at {
                let path = root.join("a.rs");
                let _ = client.hover(path.as_str(), "fn a() {}\n", pass as u32, 0);
            }
            if let Some(delay) = self.delays.get(&(label.to_owned(), pass)) {
                std::thread::sleep(*delay);
            }
            self.ran
                .lock()
                .unwrap()
                .insert((label.to_owned(), pass), (began, Instant::now()));
            self.asking.fetch_sub(1, Ordering::SeqCst);
            if self.failures.iter().any(|(s, p)| *s == label && *p == pass) {
                Err(refused())
            } else {
                Ok(())
            }
        }

        fn ran(&self) -> BTreeMap<(String, usize), Span> {
            self.ran.lock().unwrap().clone()
        }

        fn passes_of(&self, session: &str) -> Vec<usize> {
            self.ran()
                .keys()
                .filter(|(s, _)| s == session)
                .map(|(_, pass)| *pass)
                .collect()
        }
    }

    impl Asks for Script {
        fn wait(&self, scope: &SessionScope, _: &mut Client) -> Result<(), calls::Failed> {
            if let Some(wait) = self.waits.iter().find(|(s, _)| **s == scope.label()) {
                std::thread::sleep(*wait.1);
            }
            Ok(())
        }

        fn calls(
            &self,
            scope: &SessionScope,
            client: &mut Client,
        ) -> Result<calls::Asked, calls::Failed> {
            self.run(scope, client, 0)
                .map(|()| (Vec::new(), Vec::new()))
                .map_err(|source| NotReady {
                    path: Utf8PathBuf::from("a.rs"),
                    source: Box::new(source),
                })
        }

        fn imports(
            &self,
            scope: &SessionScope,
            client: &mut Client,
        ) -> Result<imports::Asked, PassFailure> {
            self.run(scope, client, 1)
                .map(|()| (Vec::new(), Vec::new()))
                .map_err(PassFailure::Server)
        }

        fn implements(
            &self,
            scope: &SessionScope,
            client: &mut Client,
        ) -> Result<implements::Answered, PassFailure> {
            self.run(scope, client, 2)
                .map(|()| implements::Answered::default())
                .map_err(PassFailure::Server)
        }

        fn re_exports(
            &self,
            scope: &SessionScope,
            client: &mut Client,
        ) -> Result<re_exports::Asked, PassFailure> {
            self.run(scope, client, 3)
                .map(|()| (re_exports::Plan::default(), Vec::new()))
                .map_err(PassFailure::Server)
        }

        fn bodies(
            &self,
            scope: &SessionScope,
            client: &mut Client,
        ) -> Result<Vec<bodies::Answer>, PassFailure> {
            self.run(scope, client, 4)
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

    /// A session that is ready goes on to its next pass at once: it never
    /// waits for a slower session to end the pass before.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_ready_session_starts_imports_while_a_slower_one_is_still_on_calls() {
        let mut idle = IdleSessions::start(&["go", "rust"], Duration::from_secs(5)).await;
        let script = Arc::new(Script::default().slow("go", 0, Duration::from_millis(1500)));
        ask_chains(
            &mut idle.sessions,
            Arc::clone(&script),
            slots(2),
            no_sinks(),
        )
        .await;
        idle.sessions.close().await;
        let ran = script.ran();
        let go_calls_ended = ran[&("go".to_owned(), 0)].1;
        let rust_imports_began = ran[&("rust".to_owned(), 1)].0;
        assert!(
            rust_imports_began < go_calls_ended,
            "rust waited for go's calls before its imports: {ran:?}"
        );
        assert_eq!(script.passes_of("go"), [0, 1, 2, 3, 4]);
        assert_eq!(script.passes_of("rust"), [0, 1, 2, 3, 4]);
    }

    /// The error reported is the earliest pass's, never the first to happen:
    /// go fails imports at once, rust fails calls later, and calls wins. A
    /// session stops at its own failure; every other runs its whole chain.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_earliest_pass_fails_the_run_whichever_failed_first() {
        let mut idle =
            IdleSessions::start(&["go", "rust", "typescript"], Duration::from_secs(5)).await;
        let root = idle.sessions.root().to_owned();
        let script = Arc::new(
            Script::default()
                .fails("go", 1)
                .slow("rust", 0, Duration::from_millis(500))
                .fails("rust", 0),
        );
        let chains = ask_chains(
            &mut idle.sessions,
            Arc::clone(&script),
            slots(3),
            no_sinks(),
        )
        .await;
        idle.sessions.close().await;
        let ran = script.ran();
        assert!(
            ran[&("go".to_owned(), 1)].1 < ran[&("rust".to_owned(), 0)].1,
            "go's imports failure came first in time: {ran:?}"
        );
        assert_eq!(script.passes_of("go"), [0, 1]);
        assert_eq!(script.passes_of("rust"), [0]);
        assert_eq!(script.passes_of("typescript"), [0, 1, 2, 3, 4]);
        let documents = Documents::new(Arc::new(SourceTree::dir(root.clone())));
        let folded = fold(
            &Plans::default(),
            Asked::of(chains),
            &root,
            Duration::from_secs(5),
            &documents,
            &artifact(),
            Snapshot::committed(1).unwrap(),
        );
        assert!(
            matches!(folded, Err(PassError::Calls(_))),
            "{:?}",
            folded.err()
        );
    }

    /// With six sessions and four slots, a session still loading holds no
    /// slot, so the four that are ready all start at once; and no more than
    /// four sessions ever ask at once.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_loading_session_holds_no_slot_and_at_most_the_slots_ask_at_once() {
        let names = ["l0", "l1", "l2", "l3", "l4", "l5"];
        let mut idle = IdleSessions::start(&names, Duration::from_secs(5)).await;
        let script = Arc::new(
            Script::default()
                .wait_for("l0", Duration::from_millis(600))
                .wait_for("l1", Duration::from_millis(600))
                .every_pass(&names, Duration::from_millis(150)),
        );
        let started = Instant::now();
        ask_chains(
            &mut idle.sessions,
            Arc::clone(&script),
            slots(4),
            no_sinks(),
        )
        .await;
        idle.sessions.close().await;
        let ran = script.ran();
        for ready in ["l2", "l3", "l4", "l5"] {
            let began = ran[&(ready.to_owned(), 0)].0 - started;
            assert!(
                began < Duration::from_millis(400),
                "{ready} waited {began:?} for a slot a loading session held"
            );
        }
        for loading in ["l0", "l1"] {
            assert!(ran[&(loading.to_owned(), 0)].0 - started >= Duration::from_millis(600));
            assert_eq!(script.passes_of(loading), [0, 1, 2, 3, 4]);
        }
        assert_eq!(script.most_asking.load(Ordering::SeqCst), 4, "{ran:?}");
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
        ask_chains(&mut idle.sessions, Arc::clone(&script), slots(2), sinks).await;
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
