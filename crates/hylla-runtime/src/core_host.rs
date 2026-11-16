//! The core's start and tick registry, and a host for tests.
//!
//! A piece of the core registers a function to call at start, a function to call on a tick, or
//! both. A host calls them with a time it is given. Nothing here reads a clock, sets a timer or
//! starts a process: the host owns when calls happen, and this module only says what runs.
//!
//! Each function returns the next time it wants to be woken, or `None`. A host call reports the
//! earliest such time among all pieces, so the real host can sleep until then instead of polling.
//!
//! A piece's name is a `&'static str`: pieces are fixed parts of the core, named in its code.

use std::error::Error;
use std::future::Future;
use std::time::SystemTime;

use futures::future::BoxFuture;

/// The error a piece's function returned, kept whole.
type PieceError = Box<dyn Error + Send + Sync + 'static>;

/// What a registered function gives back: the next time it wants to be woken, or `None`.
type PieceResult = Result<Option<SystemTime>, PieceError>;

type PieceFn = Box<dyn Fn(SystemTime) -> BoxFuture<'static, PieceResult> + Send + Sync>;

/// A piece whose function failed, named with the error it returned.
#[derive(Debug, thiserror::Error)]
#[error("{piece}: {error}")]
pub struct PieceFailed {
    /// The name the piece registered under.
    pub piece: &'static str,
    /// The error the piece's function returned.
    pub error: PieceError,
}

/// A piece whose function ran and succeeded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PieceRan {
    /// The name the piece registered under.
    pub piece: &'static str,
    /// The next time the piece wants to be woken, or `None`.
    pub wake_at: Option<SystemTime>,
}

/// What one host call did: each piece it called, in registration order, with its result.
#[derive(Debug, Default)]
pub struct HostCall {
    /// One entry per piece called. Empty when nothing ran.
    pub results: Vec<Result<PieceRan, PieceFailed>>,
}

impl HostCall {
    /// The earliest time any piece wants to be woken, or `None` when no piece wants one.
    ///
    /// A failed piece wants no wake time.
    #[must_use]
    pub fn earliest_wake(&self) -> Option<SystemTime> {
        self.results
            .iter()
            .filter_map(|result| result.as_ref().ok().and_then(|ran| ran.wake_at))
            .min()
    }
}

/// The functions the core calls at its start and on each tick.
///
/// A host call runs the functions one after another on the caller's task. A returned error is
/// recorded and the rest still run. A panic is not caught: it ends the call, and the later
/// functions do not run. A function that never returns holds the whole call. Time limits and
/// panic handling belong to the core's real host.
#[derive(Default)]
pub struct CoreRegistry {
    starts: Vec<(&'static str, PieceFn)>,
    ticks: Vec<(&'static str, PieceFn)>,
}

impl CoreRegistry {
    /// An empty registry: a host call on it runs nothing.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `f` to run once when the core starts, given the start time.
    pub fn on_start<F, Fut, E>(&mut self, piece: &'static str, f: F)
    where
        F: Fn(SystemTime) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<SystemTime>, E>> + Send + 'static,
        E: Error + Send + Sync + 'static,
    {
        self.starts.push((piece, boxed(f)));
    }

    /// Registers `f` to run on each tick, given the tick's time.
    pub fn on_tick<F, Fut, E>(&mut self, piece: &'static str, f: F)
    where
        F: Fn(SystemTime) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<SystemTime>, E>> + Send + 'static,
        E: Error + Send + Sync + 'static,
    {
        self.ticks.push((piece, boxed(f)));
    }

    /// Calls every start function once, in registration order, with `now`.
    pub(crate) async fn call_starts(&self, now: SystemTime) -> HostCall {
        call_each(&self.starts, now).await
    }

    /// Calls every tick function once, in registration order, with `now`.
    pub(crate) async fn call_ticks(&self, now: SystemTime) -> HostCall {
        call_each(&self.ticks, now).await
    }
}

fn boxed<F, Fut, E>(f: F) -> PieceFn
where
    F: Fn(SystemTime) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Option<SystemTime>, E>> + Send + 'static,
    E: Error + Send + Sync + 'static,
{
    Box::new(move |now| {
        let fut = f(now);
        Box::pin(async move { fut.await.map_err(PieceError::from) })
    })
}

/// Calls each function in turn. A returned error is recorded by name and the rest still run. A
/// panic is not caught and ends the call.
async fn call_each(pieces: &[(&'static str, PieceFn)], now: SystemTime) -> HostCall {
    let mut results = Vec::with_capacity(pieces.len());
    for (piece, f) in pieces {
        let piece = *piece;
        results.push(match f(now).await {
            Ok(wake_at) => Ok(PieceRan { piece, wake_at }),
            Err(error) => Err(PieceFailed { piece, error }),
        });
    }
    HostCall { results }
}

/// A host for tests: no process, no timer, no clock. The test drives it with the times it builds.
///
/// It runs the start functions on its first `start` only. It does not check that `start` came
/// before `tick`: the core's real host owns that order.
pub struct TestHost {
    registry: CoreRegistry,
    started: bool,
}

impl TestHost {
    /// A host over `registry` that has not started.
    #[must_use]
    pub fn new(registry: CoreRegistry) -> Self {
        Self {
            registry,
            started: false,
        }
    }

    /// Calls every start function once, with `now`. A later call runs nothing and returns an
    /// empty [`HostCall`]. The host counts as started even when a start function panics or the
    /// call is dropped part way.
    pub async fn start(&mut self, now: SystemTime) -> HostCall {
        if self.started {
            return HostCall::default();
        }
        self.started = true;
        self.registry.call_starts(now).await
    }

    /// Calls every tick function once, with `now`.
    pub async fn tick(&mut self, now: SystemTime) -> HostCall {
        self.registry.call_ticks(now).await
    }
}
