//! The core daemon's answer to an ingest ask: it checks the ask, then runs the ingest on the
//! ingest host's runtime with the host's one pool of language servers, so a later ingest finds
//! its servers warm. The ingest never runs on the asking connection's thread or the accept
//! loop, and a panic in it costs only its own ask.
//!
//! What an ask carries is resolved by its client and holds no secret. Building the pipeline from
//! it is the [`IngestRunner`]'s work; see [`NotWired`] for where that stands.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use hylla_ingest::{CancelToken, LspSessionPool};
use hylla_sessions::ingest::{
    INGEST_PANICKED_CODE, IngestHandler, IngestReply, IngestStop, ProgressSink,
};
use hylla_sessions::{IngestAnswer, IngestAsk, IngestAskMode, NOT_HOSTED_CODE};
use tokio::runtime::Handle;
use tokio::sync::watch;

use crate::ingest_host::IngestHost;

/// The code of the refusal of an ask from another build than the daemon's.
pub const BUILD_MISMATCH_CODE: &str = "ingest-build-mismatch";

/// The code of the refusal of an ask whose ingest needs the embedding key.
pub const NEEDS_A_KEY_CODE: &str = "ingest-needs-a-key";

/// The code of the refusal of an ask for an artifact and branch whose ingest already runs here.
pub const BUSY_CODE: &str = "ingest-busy";

/// The code of the refusal the daemon gives while its runner is not wired to the pipeline.
pub const NOT_WIRED_CODE: &str = "ingest-not-wired";

/// The code of the failure of an ingest whose runtime stopped before it ended.
pub const STOPPED_CODE: &str = "ingest-runtime-stopped";

/// The words of the refusal of an ask whose ingest needs the embedding key.
///
/// A visible stopgap: where the daemon reads the embedding key is not decided yet (question c
/// on card speed-change-2-the-language-servers-start-early-and-stay-running-tickets-2026-11-30).
/// The key never travels in the ask, so until a route is ruled, the daemon refuses such an ask
/// and the client runs that ingest itself. Removed once the ruled route is built.
pub const NEEDS_A_KEY_WORDS: &str = "this ingest embeds content and needs the embedding key; \
     embeddings through the daemon are not built yet, so nothing was ingested; run this ingest \
     in the client itself, without the daemon";

/// The words of the refusal of a [`NotWired`] runner.
pub const NOT_WIRED_WORDS: &str = "the daemon's ingest is not wired to the pipeline yet: it \
     cannot read the declared language servers, skip list or embedding units, or open the \
     corpus, without a client crate; nothing was ingested; run this ingest in the client itself";

/// An ingest a runner started, to its answer.
pub type IngestRun = Pin<Box<dyn Future<Output = IngestAnswer> + Send>>;

/// Runs one checked ask's ingest. The slow edge of the ingest ask: the daemon runs the real
/// pipeline through it, a test a small fake.
pub trait IngestRunner: Send + Sync {
    /// The ingest of `job`. It runs on the ingest host's runtime; a panic in it is answered as
    /// a failure.
    fn run(&self, job: IngestJob) -> IngestRun;
}

/// What a runner is given for one ask.
pub struct IngestJob {
    /// The ask, checked: it is from this daemon's build and needs no key.
    pub ask: IngestAsk,
    /// The pool every ingest of this daemon shares; the pipeline takes it with
    /// `IngestPipeline::with_session_pool`.
    pub pool: Arc<LspSessionPool>,
    /// Latched when the asker cancels or leaves; the pipeline polls it.
    pub cancel: CancelToken,
    /// Turns `true` at the same moment, for a runner that awaits the stop.
    pub stopped: watch::Receiver<bool>,
    /// Where the ingest says how it goes. It never waits on the asker.
    pub progress: ProgressSink,
}

/// Whether an ask from build `client` may run on this daemon's build `daemon`: only the same
/// build may, since ingest code of another build can write other edges. The one place this
/// rule is decided, so a ruling to warn instead changes this function only.
///
/// # Errors
/// The refusal, coded [`BUILD_MISMATCH_CODE`], naming both builds.
pub fn check_build(client: &str, daemon: &str) -> Result<(), IngestAnswer> {
    if client == daemon {
        return Ok(());
    }
    Err(refused(
        BUILD_MISMATCH_CODE,
        format!(
            "this ingest was asked by build {client} and the daemon runs build {daemon}; ingest \
             code of another build can write other edges, so nothing was ingested; restart the \
             daemon from this build to ingest through it"
        ),
    ))
}

/// Whether an ingest in `mode` can run in the daemon: one that needs the embedding key cannot
/// yet; see [`NEEDS_A_KEY_WORDS`].
///
/// # Errors
/// The refusal, coded [`NEEDS_A_KEY_CODE`].
pub fn check_key(mode: IngestAskMode) -> Result<(), IngestAnswer> {
    if mode.needs_a_key() {
        return Err(refused(NEEDS_A_KEY_CODE, NEEDS_A_KEY_WORDS));
    }
    Ok(())
}

/// The daemon's runner until the pipeline can be built from core crates alone: it refuses every
/// ask with [`NOT_WIRED_WORDS`]. A visible stopgap for card
/// speed-change-2-the-language-servers-start-early-and-stay-running-tickets-2026-11-30: the
/// declaration readers must move out of `hylla-mcp` (ticket T3a), and the corpus and settings
/// resolution out of `hylla-cli`, before a runner here can build the pipeline. Removed then.
pub struct NotWired;

impl IngestRunner for NotWired {
    fn run(&self, _job: IngestJob) -> IngestRun {
        Box::pin(async { refused(NOT_WIRED_CODE, NOT_WIRED_WORDS) })
    }
}

/// The artifacts and branches whose ingest runs in this daemon now.
type Busy = Arc<Mutex<HashSet<(String, String)>>>;

/// Holds one artifact and branch busy while its ingest runs, and frees it however the ingest
/// ends, a panic or the runtime's shutdown too.
struct Held {
    busy: Busy,
    key: (String, String),
}

impl Drop for Held {
    fn drop(&mut self) {
        self.busy
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.key);
    }
}

/// The daemon's ingest handler: the checks, then the run on the ingest host's runtime. It holds
/// no share of the host's pool, so a host the daemon dropped is not kept alive by it.
pub struct IngestAsks {
    pool: Weak<LspSessionPool>,
    runtime: Handle,
    runner: Arc<dyn IngestRunner>,
    build: String,
    busy: Busy,
    say: fn(&str),
}

impl IngestAsks {
    /// The handler of a daemon whose ingest host is `host`, whose build is `build` and whose
    /// ingests `runner` runs. Each thing it reports is one line to `say`.
    #[must_use]
    pub fn new(
        host: &IngestHost,
        runner: Arc<dyn IngestRunner>,
        build: impl Into<String>,
        say: fn(&str),
    ) -> Self {
        Self {
            pool: Arc::downgrade(&host.pool()),
            runtime: host.handle(),
            runner,
            build: build.into(),
            busy: Busy::default(),
            say,
        }
    }

    /// The handler the daemon's ingest slot takes.
    pub fn into_handler(self) -> IngestHandler {
        Box::new(move |ask, reply| self.start(ask, reply))
    }

    /// Checks `ask` and starts its ingest on the host's runtime; returns at once with how to
    /// stop it. A refused ask is answered before this returns, and nothing runs.
    fn start(&self, ask: IngestAsk, reply: IngestReply) -> IngestStop {
        let nothing: IngestStop = Box::new(|| {});
        if let Err(refusal) =
            check_build(&ask.build, &self.build).and_then(|()| check_key(ask.mode))
        {
            reply.answer(refusal);
            return nothing;
        }
        let Some(pool) = self.pool.upgrade() else {
            reply.answer(refused(
                NOT_HOSTED_CODE,
                "the daemon's ingest host is gone; nothing was ingested",
            ));
            return nothing;
        };
        let key = (ask.artifact_id.clone(), ask.branch.clone());
        let fresh = self
            .busy
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key.clone());
        if !fresh {
            reply.answer(refused(
                BUSY_CODE,
                format!(
                    "an ingest of {} on {} already runs in this daemon; nothing was ingested; ask \
                     again once it ends",
                    key.0, key.1
                ),
            ));
            return nothing;
        }
        let held = Held {
            busy: Arc::clone(&self.busy),
            key,
        };
        let cancel = CancelToken::new();
        let (stop, stopped) = watch::channel(false);
        let job = IngestJob {
            ask,
            pool,
            cancel: cancel.clone(),
            stopped,
            progress: reply.progress(),
        };
        let runner = Arc::clone(&self.runner);
        let runtime = self.runtime.clone();
        let say = self.say;
        // A runtime already shut down drops this task unrun: the reply goes with it, and the
        // asker is told the ingest ended with no answer.
        drop(self.runtime.spawn(async move {
            // Its own task, so a panic in the runner ends that task only and is read here.
            let run = runtime.spawn(async move { runner.run(job).await });
            let answer = match run.await {
                Ok(answer) => answer,
                Err(e) if e.is_panic() => {
                    say("hylla-core: ingest ask: the ingest panicked; the daemon serves on");
                    IngestAnswer::Failed {
                        code: INGEST_PANICKED_CODE.to_owned(),
                        words: "the ingest stopped on a panic inside the daemon, which serves on; \
                                whether it published is not known; the daemon's log has the panic"
                            .to_owned(),
                    }
                }
                Err(_) => IngestAnswer::Failed {
                    code: STOPPED_CODE.to_owned(),
                    words: "the daemon's ingest runtime stopped before the ingest ended; whether \
                            it published is not known"
                        .to_owned(),
                },
            };
            // Freed before the answer goes, so an asker that reads it and asks again at once is
            // not refused as busy.
            drop(held);
            reply.answer(answer);
        }));
        Box::new(move || {
            cancel.cancel();
            // No receiver left means the ingest already ended.
            let _ = stop.send(true);
        })
    }
}

fn refused(code: &str, words: impl Into<String>) -> IngestAnswer {
    IngestAnswer::Refused {
        code: code.to_owned(),
        words: words.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code_of(answer: &IngestAnswer) -> &str {
        match answer {
            IngestAnswer::Refused { code, .. } | IngestAnswer::Failed { code, .. } => code,
            IngestAnswer::Done { .. } => "done",
            IngestAnswer::Cancelled { .. } => "cancelled",
        }
    }

    /// It fails when the same build is refused, or another build, older or newer, is let
    /// through or refused without naming both builds.
    #[test]
    fn only_the_same_build_passes_the_check() {
        let cases = [
            ("same", "0.0.7", "0.0.7", None),
            ("older daemon", "0.0.8", "0.0.7", Some(BUILD_MISMATCH_CODE)),
            ("newer daemon", "0.0.7", "0.0.8", Some(BUILD_MISMATCH_CODE)),
            ("empty client", "", "0.0.7", Some(BUILD_MISMATCH_CODE)),
        ];
        for (name, client, daemon, refusal) in cases {
            let got = check_build(client, daemon);
            assert_eq!(got.as_ref().err().map(code_of), refusal, "{name}");
            if let Err(IngestAnswer::Refused { words, .. }) = got {
                assert!(
                    words.contains(client) && words.contains(daemon),
                    "{name}: {words}"
                );
            }
        }
    }

    /// It fails when a mode that needs the embedding key passes, or the structural mode, which
    /// needs none, is refused.
    #[test]
    fn only_an_ingest_with_no_key_passes_the_check() {
        let cases = [
            (IngestAskMode::Structural, None),
            (IngestAskMode::Embeddings, Some(NEEDS_A_KEY_CODE)),
            (IngestAskMode::Full, Some(NEEDS_A_KEY_CODE)),
        ];
        for (mode, refusal) in cases {
            assert_eq!(
                check_key(mode).as_ref().err().map(code_of),
                refusal,
                "{mode:?}"
            );
        }
    }
}
