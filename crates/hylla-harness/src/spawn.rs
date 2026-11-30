//! Headless spawn engine.
//!
//! Drives ONE external harness process to a terminal [`RunOutcome`] under three
//! hard invariants:
//!
//! - **Zero env inheritance.** The child is spawned with `env_clear()` + the
//!   caller-resolved [`SpawnRequest::env`] map ONLY — never the runner's ambient
//!   environment. Combined with the per-run isolated config dirs (H2), a spawned
//!   harness sees no parent MCP servers / credentials / PATH it wasn't handed.
//!   This crate itself reads no `std::env`; `hylla-config` is the sole env
//!   authority and the caller injects the resolved map.
//! - **Tree-kill on timeout and cancel.** The child is made leader of a fresh process group
//!   (`process_group(0)` → pgid == child pid). On timeout OR cooperative
//!   cancellation the ENTIRE group is signalled `SIGTERM`, then `SIGKILL` after a
//!   short grace — so orphaned descendants (a background `sleep`, an MCP server
//!   the harness forked) die with it, rather than leaking. (Caveat: a descendant
//!   that deliberately `setsid`/`setpgid`s itself into a NEW group leaves this
//!   group and structurally escapes `killpg` — an inherent process-group
//!   teardown limit, not covered here; isolation assumes non-daemonizing
//!   children. Such an escapee that keeps a stdout write end open does NOT hang
//!   the run: the post-teardown drain is bounded and fails loud with
//!   [`SpawnError::DrainTimeout`]; the leader reap is separately bounded by
//!   [`SpawnError::ReapTimeout`]. A `#[cfg(target_os = "linux")]` test exercises
//!   this exact escape via a real `setsid` descendant — the runtime kill/reap of
//!   the escaped group is a documented Linux follow-up.) Signalling is the direct
//!   `killpg(2)` syscall (via `libc`), the same on macOS and Linux (see
//!   [`signal_group`]).
//! - **No signal at a normal exit.** Once `child.wait()` has reaped the leader, its pid
//!   and its group id may be reused, so the engine sends nothing. It reads whether the
//!   group is empty with the null signal (`killpg(pgid, 0)`, which delivers nothing):
//!   once right away, then again after both pipes reached their end, until
//!   [`EXIT_SETTLE_TIMEOUT`]. Only `ESRCH` counts as
//!   empty. It reports what it saw in [`ChildEnd`] and
//!   [`ChildFate`], and leaves a helper the harness left running
//!   alone. Seen on macOS: a group with a live member reads ok, a group whose only member is
//!   an unreaped zombie reads `EPERM`, an unused group reads `ESRCH`. Linux is not
//!   verified. The timeout and cancel arms above are unchanged by this rule.
//! - **Verbatim transcript.** Every byte the child writes to stdout is teed to
//!   `transcript.ndjson` EXACTLY as received (no line-normalization, no loss) for
//!   the audit trail, while the same stream is line-split and fed to a
//!   [`LineParser`] that folds it into normalized [`RunEvent`]s. Two options in
//!   [`crate::spawn::TranscriptOptions`], both off by default, also write the child's
//!   stderr into the transcript and cap the bytes the transcript keeps; the engine
//!   still reads both pipes to their end, so a capped child never blocks on a full pipe.
//!   A failed transcript write is the same: nothing more is written, both pipes are still
//!   read to their end, and the run returns that error.
//!
//! Concurrency across concurrent runs is bounded by a [`Semaphore`]; the permit
//! is held from the spawn until the run returns, so at most `max_concurrency` runs
//! are in flight at once (drive many via a `JoinSet`; see the concurrency test). A helper
//! left running at a normal exit, or a child forgotten after its wait failed, can outlive
//! its run's permit: the bound counts runs, not every process they leave.

use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use serde_json::Value;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::{Mutex, Semaphore, oneshot};
use tokio_util::sync::CancellationToken;

use crate::outcome::{CapturedStderr, OutcomeStatus, RunEvent, RunOutcome, Usage};
use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;

/// Grace between the `SIGTERM` and the follow-up `SIGKILL` when tearing a run's
/// process group down. Short — the child already lost its deadline / was
/// cancelled; this only gives a well-behaved harness a beat to flush and exit
/// cleanly before the group is force-killed.
const KILL_GRACE: Duration = Duration::from_millis(300);

/// Upper bound on each pipe drain after the race ends. After a tree kill every write end
/// in the group is closed and the drain reaches EOF near-instantly. After a normal exit
/// nothing was signalled, so a helper left in the group that still holds a pipe keeps it
/// open until this bound. Either way the run fails loud ([`SpawnError::DrainTimeout`])
/// rather than awaiting without end.
const POST_KILL_DRAIN_TIMEOUT: Duration = Duration::from_secs(10);

/// Upper bound on the wait, after a normal exit and after both drains reached their end,
/// for the leader's group to be seen empty. At the bound the run returns its outcome with
/// the group not proven empty; nothing is signalled. [`SpawnEngine::with_exit_settle`]
/// changes it.
const EXIT_SETTLE_TIMEOUT: Duration = Duration::from_secs(2);

/// How often the settle wait reads the group again.
const EXIT_SETTLE_POLL: Duration = Duration::from_millis(20);

/// Upper bound on the post-signal reap wait. After [`tree_kill`] SIGKILLs
/// the group the leader should be reapable near-instantly; this backstops a leader
/// wedged in an uninterruptible (D) state so a teardown can never hang the run
/// forever — fail-loud ([`SpawnError::ReapTimeout`]) over an unbounded
/// `child.wait()`. DISTINCT hang surface from [`POST_KILL_DRAIN_TIMEOUT`] (which
/// bounds the stdout drain), so it carries its own const + its own typed failure.
const POST_SIGNAL_REAP_TIMEOUT: Duration = Duration::from_secs(5);

/// stdout read chunk. Chunks are teed to the transcript verbatim, so this only
/// trades syscall count against buffer size — not correctness.
const READ_CHUNK: usize = 8 * 1024;

/// Bound on retained child stderr. A looping agent can emit stderr without
/// limit, so the capture is capped and the overflow COUNTED — never dropped
/// silently. Named here so the bound a caller reads about in
/// [`CapturedStderr::truncated_bytes`] has one definition.
const STDERR_TAIL_LIMIT: usize = 64 * 1024;

/// Abort-on-drop wrapper around a [`tokio::task::JoinHandle`]. WHY: a bare
/// `JoinHandle` drop only DETACHES the task — it keeps running. For the drain
/// task (owns stdout + the transcript file) that means every non-explicit exit
/// path (a `?` early-return, an external drop of the owning future) leaks it
/// silently. This guard makes abort-on-exit the DEFAULT for every path. A leg that
/// must know the task has ended calls [`Self::stop`], which also waits for it.
struct AbortOnDropJoinHandle<T>(tokio::task::JoinHandle<T>);

impl<T> AbortOnDropJoinHandle<T> {
    /// Abort the task and wait until it has stopped, so it writes nothing after the
    /// run returns.
    async fn stop(&mut self) {
        self.0.abort();
        // An aborted task: its JoinError is expected and holds nothing to keep.
        let _ = (&mut self.0).await;
    }
}

impl<T> Drop for AbortOnDropJoinHandle<T> {
    fn drop(&mut self) {
        self.0.abort();
    }
}

impl<T> std::future::Future for AbortOnDropJoinHandle<T> {
    type Output = Result<T, tokio::task::JoinError>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        // `JoinHandle<T>` is `Unpin`, so `Self` (single-field newtype over it)
        // is auto-`Unpin` too — safe to reach in via `get_mut`.
        std::pin::Pin::new(&mut self.get_mut().0).poll(cx)
    }
}

/// Folds a harness's raw stdout lines into normalized [`RunEvent`]s.
///
/// Real seam (fail-loud output_mode parsers): H5 supplies
/// one impl per [`crate::profile::OutputMode`] — claude stream-json, codex JSONL,
/// plaintext. The spawn engine is parser-agnostic: it owns the process
/// lifecycle + verbatim transcript and hands each COMPLETE line (trailing
/// `\r?\n` stripped) to whichever parser the caller selected. Lines never reach
/// the parser out of order and are never dropped — an unclassifiable line
/// becomes [`RunEvent::Raw`], never nothing.
pub trait LineParser: Send {
    /// Fold one complete stdout line (newline already stripped) into zero or
    /// more events. Called once per line, in stream order.
    fn parse_line(&mut self, line: &str) -> Vec<RunEvent>;

    /// Flush any parser state at EOF (e.g. a partial trailing line, an
    /// accumulated JSON object). Default: nothing buffered.
    fn finish(&mut self) -> Vec<RunEvent> {
        Vec::new()
    }
}

/// Default parser: every non-empty line becomes a [`RunEvent::Raw`] carrying
/// `{"line": <text>}`. Used for [`crate::profile::OutputMode::Text`] and as the
/// fail-loud fallback until the H5 structured parsers land — nothing is ever
/// silently discarded. Blank lines carry no content and are skipped (they remain
/// present, verbatim, in the transcript).
#[derive(Debug, Default, Clone, Copy)]
pub struct RawLineParser;

impl LineParser for RawLineParser {
    fn parse_line(&mut self, line: &str) -> Vec<RunEvent> {
        if line.is_empty() {
            return Vec::new();
        }
        vec![RunEvent::Raw {
            value: Value::Object(
                [("line".to_string(), Value::String(line.to_string()))]
                    .into_iter()
                    .collect(),
            ),
        }]
    }
}

/// The resolved, spawn-ready description of one harness invocation.
///
/// Every field is already resolved by the caller (adapter unit / `hylla-config`)
/// — the engine performs no env reads, no PATH synthesis, no path resolution. It
/// is deliberately primitive (a bare argv + env + cwd + deadline + transcript
/// target) so the spawn engine is testable with a plain `sh` fixture, decoupled
/// from full [`HarnessProfile`] construction.
#[derive(Clone)]
pub struct SpawnRequest {
    /// Full argv INCLUDING the program at index 0. `prefix ++ [cmd] ++
    /// headless_cmd ++ args` for a real harness; e.g. `["sh", "-c", "…"]` in
    /// tests. Empty → [`SpawnError::EmptyArgv`].
    pub argv: Vec<String>,
    /// The COMPLETE environment for the child. Applied after `env_clear()` — the
    /// child inherits nothing else. Empty is legal (a truly bare process).
    /// Manual [`std::fmt::Debug`] prints the KEYS only — values are redacted,
    /// so a log line or panic backtrace cannot disclose a resolved key.
    pub env: std::collections::BTreeMap<String, String>,
    /// Working directory for the child.
    pub cwd: Utf8PathBuf,
    /// Hard wall-clock deadline in milliseconds. On expiry the process group is
    /// tree-killed and the run reports [`OutcomeStatus::TimedOut`]. Must be `> 0`
    /// (no silent "unbounded") — `0` → [`SpawnError::ZeroTimeout`].
    pub timeout_ms: u64,
    /// Transcript sink — child stdout is appended here verbatim. Normally the
    /// seeded run dir's [`SeededRunDir::transcript`] (exists + fsynced).
    pub transcript: Utf8PathBuf,
    /// What else goes into the transcript and how much of it is kept. The default
    /// writes stdout only, with no cap.
    pub output: TranscriptOptions,
}

/// Two options on what the transcript receives. Both are off by default, and then
/// the transcript holds every stdout byte and nothing else.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TranscriptOptions {
    /// Write the child's stderr into the transcript too, verbatim, as it arrives.
    ///
    /// Each stream keeps its own byte order. Between the streams the transcript
    /// holds the chunks in the order their drains reached the write lock after
    /// reading them; the lock is first come, first served. A chunk of one stream is
    /// never split by the other: every chunk is written whole under that lock.
    /// The parser still sees stdout only, and [`RunOutcome::stderr`] is filled as
    /// when this is off.
    pub stderr_into_transcript: bool,
    /// Keep at most this many bytes of child output in the transcript. With
    /// [`Self::stderr_into_transcript`] on, both streams count against it together.
    ///
    /// Past the cap the engine keeps reading both pipes to their end and drops what
    /// does not fit, so the child never blocks because the file is full. A chunk that
    /// crosses the cap is cut at the cap, so a cut run adds exactly this many bytes
    /// to the transcript. The parser still receives every stdout line: the cap limits the file,
    /// not the parse. `None` keeps every byte.
    pub byte_cap: Option<u64>,
}

/// What the transcript received during one run: the counts a caller records.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TranscriptCapture {
    /// Bytes of child output this run handed to the transcript. When [`Self::cut`]
    /// is true this equals the cap. After an I/O error, or a last flush that did not
    /// return within its bound, it can exceed what reached the file.
    pub bytes_written: u64,
    /// Bytes the child wrote to the captured streams (stdout, and stderr when
    /// [`TranscriptOptions::stderr_into_transcript`] is on), kept or not.
    pub bytes_seen: u64,
    /// The byte cap dropped at least one byte.
    pub cut: bool,
}

impl std::fmt::Debug for SpawnRequest {
    /// Every field renders as derived EXCEPT [`Self::env`], whose values are
    /// redacted — a resolved API-key value rides there and `Debug` is an output
    /// surface (tracing, panic backtraces).
    ///
    /// Scope is `Debug` only: this says nothing about any other rendering of
    /// `env`, which callers own.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpawnRequest")
            .field("argv", &self.argv)
            .field("env", &crate::profile::RedactedEnv(&self.env))
            .field("cwd", &self.cwd)
            .field("timeout_ms", &self.timeout_ms)
            .field("transcript", &self.transcript)
            .field("output", &self.output)
            .finish()
    }
}

impl SpawnRequest {
    /// Build a request from a validated [`HarnessProfile`] against a
    /// [`SeededRunDir`]. argv = `prefix ++ [cmd] ++ headless_cmd ++ args`
    /// (VERBATIM join — the prefix is never split/quoted; the engine parses no
    /// shell and injects no flag the user did not write). cwd =
    /// `profile.cwd` or the seeded workspace; transcript = the seeded run's
    /// transcript file (so the seed-before-spawn type-state guarantee carries
    /// through). env is taken verbatim from `profile.env` (caller-resolved).
    ///
    /// The profile is assumed already [`HarnessProfile::validate`]d by the
    /// caller; this constructor does not re-validate.
    pub fn from_profile(profile: &HarnessProfile, dir: &SeededRunDir) -> Self {
        let mut argv = Vec::with_capacity(
            profile.prefix.len() + 1 + profile.headless_cmd.len() + profile.args.len(),
        );
        argv.extend(profile.prefix.iter().cloned());
        argv.push(profile.cmd.clone());
        argv.extend(profile.headless_cmd.iter().cloned());
        argv.extend(profile.args.iter().cloned());
        Self {
            argv,
            env: profile.env.clone(),
            cwd: profile.cwd.clone().unwrap_or_else(|| dir.workspace()),
            timeout_ms: profile.timeout_ms,
            transcript: dir.transcript(),
            output: TranscriptOptions::default(),
        }
    }
}

/// Spawn-engine failures — the process could not be started or its I/O failed.
///
/// Distinct from a [`RunOutcome`], which represents a run that STARTED and
/// reached a terminal disposition (success/failure/timeout/cancel). Typed
/// variants, never string-matched (workspace error policy).
#[derive(Debug, Error)]
pub enum SpawnError {
    /// [`SpawnRequest::argv`] was empty — no program to exec.
    #[error("spawn request argv is empty")]
    EmptyArgv,
    /// [`SpawnRequest::timeout_ms`] was `0` — a run must carry a positive
    /// deadline (NO SILENT CAPS).
    #[error("spawn request timeout_ms must be greater than zero")]
    ZeroTimeout,
    /// The child process failed to start (exec error: not found, EACCES, …).
    #[error("failed to spawn {program}: {source}")]
    Spawn {
        /// argv\[0\] that failed to exec.
        program: String,
        #[source]
        source: std::io::Error,
    },
    /// Reading a child pipe or writing the transcript failed mid-run, or the wait on the
    /// child returned an error (the child is then forgotten, never signalled).
    #[error("transcript/stdout io error: {source}")]
    Io {
        #[source]
        source: std::io::Error,
    },
    /// A pipe drain did not finish within [`POST_KILL_DRAIN_TIMEOUT`] after the race
    /// ended: a process still held a write end open. After a tree kill that is a descendant
    /// wedged past its own SIGKILL, or a `setsid`/`setpgid` descendant that escaped
    /// `killpg` into a new group (see the module docstring). After a normal exit it can
    /// also be a helper left in the group, which nothing signalled. Surfaced fail-loud
    /// rather than hanging the run indefinitely.
    #[error("a pipe drain did not complete within the drain timeout")]
    DrainTimeout,
    /// The child was not reaped within [`POST_SIGNAL_REAP_TIMEOUT`] after its
    /// process group was tree-killed — the leader is wedged past its own SIGKILL
    /// (uninterruptible state) or the group signal was lost. Distinct from
    /// [`DrainTimeout`](Self::DrainTimeout): this bounds the WAIT-for-exit, that bounds the
    /// post-teardown stdout drain — two independent hang surfaces, two typed
    /// failures. `disposition` records which race arm forced the teardown
    /// (`"timed_out"` / `"cancelled"`) for operator triage.
    #[error("child reap did not complete within {timeout_ms}ms after {disposition} teardown")]
    ReapTimeout {
        /// The elapsed bound in ms (= [`POST_SIGNAL_REAP_TIMEOUT`]).
        timeout_ms: u64,
        /// Which race arm forced the teardown: `"timed_out"` or `"cancelled"`.
        disposition: &'static str,
    },
}

/// What became of the child process of one run, kept apart from the run's result.
///
/// A run can fail after its child was reaped (a drain timeout, a drain or transcript io
/// error), so the result alone cannot say whether a process was left behind. This says it.
///
/// After a normal exit, [`LeaderReaped`](Self::LeaderReaped) means the leader was reaped
/// AND its group was then seen empty; [`ChildEnd`] reports those two facts apart. Neither
/// says anything about a descendant that left the group. A group signal that was sent is
/// never counted as proof of delivery or of any process's end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChildFate {
    /// No child process was created: an empty argv, a zero timeout, a cancel that won
    /// while the run still waited for a permit (its outcome still reads `Cancelled`), a
    /// transcript that could not be opened, or a program that could not be started.
    NeverSpawned,
    /// After a normal exit: `child.wait()` returned a status for the leader and the
    /// leader's group was then seen empty. After a timeout or cancel: the bounded reap
    /// returned a status for the leader. A later error in the result does not change this.
    LeaderReaped,
    /// A child was spawned and its end is not proven: its wait returned an io error (the
    /// child is then forgotten, see [`SpawnEngine::forgotten_children`]); after a normal
    /// exit the leader was reaped but its group was not seen empty; or the bounded reap ran
    /// out or failed. [`ChildEnd`] says which.
    Unconfirmed,
}

/// What the engine saw of the leader's process group after the race ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GroupSeen {
    /// The group was not read: no child was spawned, its wait failed, or the run took the
    /// timeout or cancel arm, which signals the group and reads nothing after.
    #[default]
    NotRead,
    /// After a normal exit, the null signal to the group's id answered `ESRCH`: no process
    /// was in the group then. It says nothing about a descendant that left the group.
    Empty,
    /// After a normal exit, no reading proved the group empty: each answered success,
    /// `EPERM` or another error, until the settle bound passed or the run returned early
    /// with an error. A helper may still live, or the id may name a newer group that is not
    /// ours. Nothing was signalled.
    NotProvenEmpty,
}

/// The two facts of a run's end, reported apart: whether the leader was reaped, and what
/// was seen of its group.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChildEnd {
    /// A wait, plain or bounded, returned a status for the leader.
    pub leader_reaped: bool,
    /// What the engine saw of the leader's group.
    pub group: GroupSeen,
}

/// A run's result together with what became of its child.
#[derive(Debug)]
pub struct TracedRun {
    /// Exactly what [`SpawnEngine::run`] returns for the same run.
    pub result: Result<RunOutcome, SpawnError>,
    /// What became of the child process, whatever the result.
    pub fate: ChildFate,
}

/// A traced run together with what its transcript received.
#[derive(Debug)]
pub struct CapturedRun {
    /// Exactly what [`SpawnEngine::run_traced`] returns for the same run.
    pub traced: TracedRun,
    /// Whether the leader was reaped and what was seen of its group, whatever the result.
    pub end: ChildEnd,
    /// The transcript's counts as the run returns, whatever the result. All zero when
    /// the transcript was never opened.
    pub capture: TranscriptCapture,
}

/// Bounded headless spawn engine.
///
/// Holds a shared [`Semaphore`] capping concurrent runs at
/// `max_concurrency`. Cheap to [`Clone`] (the semaphore is `Arc`-shared) so one
/// engine can be handed to many concurrently-driven runs.
#[derive(Debug, Clone)]
pub struct SpawnEngine {
    permits: Arc<Semaphore>,
    /// Runs waiting for a permit. Shared across clones, like the semaphore.
    queued: Arc<AtomicUsize>,
    /// Children forgotten after their wait failed. Shared across clones, like the semaphore.
    forgotten: Arc<AtomicUsize>,
    /// The wait for a normal exit's group to be seen empty: [`EXIT_SETTLE_TIMEOUT`] unless
    /// changed by [`Self::with_exit_settle`].
    exit_settle: Duration,
    /// The group reading: [`read_group`], unless a test scripts it.
    read_group: GroupReader,
    /// What the transcript sink writes to: [`plain_file`], unless a test scripts it.
    transcript_writer: TranscriptWrap,
    /// The wait for the transcript's last flush after a run: [`POST_KILL_DRAIN_TIMEOUT`],
    /// unless a test shortens it.
    settle_bound: Duration,
}

/// Reads whether a process group is empty. A seam, so a test can script the reading.
type GroupReader = fn(i32) -> GroupSeen;

/// What the transcript sink writes to.
type TranscriptWriter = Box<dyn tokio::io::AsyncWrite + Send + Unpin>;

/// Turns the open transcript file into the sink's writer. A seam, so a test can put a
/// writer that fails or stalls in the file's place.
type TranscriptWrap = fn(tokio::fs::File) -> TranscriptWriter;

/// The writer of a real run: the open file itself.
fn plain_file(file: tokio::fs::File) -> TranscriptWriter {
    Box::new(file)
}

/// What a run writes as it goes, so every return path carries it without naming it.
struct RunTrack {
    fate: ChildFate,
    end: ChildEnd,
    /// The transcript sink, once the file is open, so the caller can read its counts.
    sink: Option<Arc<TranscriptSink>>,
}

/// Counts one run as queued for as long as it waits for a permit. A guard,
/// so every way out of the wait (a permit, a cancel, the `run` future being
/// dropped) takes the run off the count.
struct QueueSlot<'a>(&'a AtomicUsize);

impl<'a> QueueSlot<'a> {
    fn enter(queued: &'a AtomicUsize) -> Self {
        queued.fetch_add(1, Ordering::SeqCst);
        Self(queued)
    }
}

impl Drop for QueueSlot<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl SpawnEngine {
    /// New engine bounding concurrent runs at `max_concurrency` (must be `≥ 1`;
    /// `0` would deadlock every run — a programmer error, so it panics rather
    /// than silently coercing).
    pub fn new(max_concurrency: usize) -> Self {
        assert!(max_concurrency >= 1, "max_concurrency must be >= 1");
        Self {
            permits: Arc::new(Semaphore::new(max_concurrency)),
            queued: Arc::new(AtomicUsize::new(0)),
            forgotten: Arc::new(AtomicUsize::new(0)),
            exit_settle: EXIT_SETTLE_TIMEOUT,
            read_group,
            transcript_writer: plain_file,
            settle_bound: POST_KILL_DRAIN_TIMEOUT,
        }
    }

    /// This engine with `bound` in place of [`EXIT_SETTLE_TIMEOUT`]: how long a run waits,
    /// after a normal exit and after both drains reached their end, for the leader's group to
    /// be seen empty. At the bound the run returns with the group not proven empty. A bound
    /// over [`POST_KILL_DRAIN_TIMEOUT`] is cut to it, so no caller sets a longer hold. Clones
    /// made after this call keep the new bound.
    #[must_use]
    pub fn with_exit_settle(mut self, bound: Duration) -> Self {
        self.exit_settle = bound.min(POST_KILL_DRAIN_TIMEOUT);
        self
    }

    /// This engine with `read` in place of the real group reading.
    #[cfg(test)]
    fn with_group_reader(mut self, read: GroupReader) -> Self {
        self.read_group = read;
        self
    }

    /// This engine with `wrap` in place of the plain transcript file.
    #[cfg(test)]
    fn with_transcript_writer(mut self, wrap: TranscriptWrap) -> Self {
        self.transcript_writer = wrap;
        self
    }

    /// This engine with `bound` in place of [`POST_KILL_DRAIN_TIMEOUT`] for the wait on the
    /// transcript's last flush.
    #[cfg(test)]
    fn with_settle_bound(mut self, bound: Duration) -> Self {
        self.settle_bound = bound;
        self
    }

    /// How many runs are waiting for a permit right now: called, not
    /// cancelled, and not yet allowed to spawn. The semaphore alone cannot say
    /// this, and a caller needs it to tell "waiting for a slot" from "running"
    /// (a queue depth to show, or a test proving a run was held back by the
    /// bound rather than not yet scheduled).
    pub fn queued(&self) -> usize {
        self.queued.load(Ordering::SeqCst)
    }

    /// How many children this engine and its clones forgot because their wait returned an
    /// error. A forgotten child is never signalled or waited on again, so it may still live,
    /// and its struct is held for good. Each one is also reported by one warning line on
    /// stderr when it happens. This count is reporting only: it is not a memory or resource
    /// bound, and no run is ever refused or held because of it.
    pub fn forgotten_children(&self) -> usize {
        self.forgotten.load(Ordering::SeqCst)
    }

    /// Drive `req` to a terminal [`RunOutcome`].
    ///
    /// Acquires a concurrency permit (held until the run returns),
    /// spawns the child in a fresh process group with a cleared environment,
    /// tees stdout to the transcript while folding it through `parser`, and
    /// races process exit against the deadline and `cancel`:
    ///
    /// - clean exit → [`OutcomeStatus::Success`] (code 0) / [`Failed`] (nonzero)
    ///   / [`Killed`] (died by a signal we did not send); nothing is signalled;
    /// - deadline expiry → group tree-killed → [`TimedOut`];
    /// - `cancel` fired → group tree-killed → [`Cancelled`].
    ///
    /// On the deadline and cancel arms the leader is reaped, within a bound, before this
    /// returns. On a clean exit the leader is reaped, but a helper it left in its group may
    /// still live when this returns `Ok`, and this result cannot tell. [`Self::run_traced`]
    /// gives the fate, which says whether the group was seen empty; [`Self::run_captured`]
    /// also reports the reap and the group apart. The full transcript/event stream captured
    /// up to that point is returned.
    ///
    /// [`Failed`]: OutcomeStatus::Failed
    /// [`Killed`]: OutcomeStatus::Killed
    /// [`TimedOut`]: OutcomeStatus::TimedOut
    /// [`Cancelled`]: OutcomeStatus::Cancelled
    pub async fn run(
        &self,
        req: SpawnRequest,
        parser: Box<dyn LineParser>,
        cancel: CancellationToken,
    ) -> Result<RunOutcome, SpawnError> {
        self.run_traced(req, parser, cancel, None).await.result
    }

    /// Drive `req` exactly as [`Self::run`] does, and also say what became of the child.
    ///
    /// `spawned` is fired once, right after the program starts and before anything waits
    /// on it. Its send result is ignored, so a dropped receiver never disturbs the run.
    /// When no child is spawned the sender is dropped unfired. A closed channel is not a
    /// spawn notice: the receiver must treat only a received value as "did spawn".
    pub async fn run_traced(
        &self,
        req: SpawnRequest,
        parser: Box<dyn LineParser>,
        cancel: CancellationToken,
        spawned: Option<oneshot::Sender<()>>,
    ) -> TracedRun {
        self.run_captured(req, parser, cancel, spawned).await.traced
    }

    /// Drive `req` exactly as [`Self::run_traced`] does, and also say what the
    /// transcript received (the bytes kept, the bytes seen, and whether the cap cut it) and
    /// how the child ended: whether its leader was reaped and what was seen of its group.
    pub async fn run_captured(
        &self,
        req: SpawnRequest,
        parser: Box<dyn LineParser>,
        cancel: CancellationToken,
        spawned: Option<oneshot::Sender<()>>,
    ) -> CapturedRun {
        let mut track = RunTrack {
            fate: ChildFate::NeverSpawned,
            end: ChildEnd::default(),
            sink: None,
        };
        let result = self
            .run_inner(req, parser, cancel, spawned, &mut track)
            .await;
        let capture = match track.sink.as_deref() {
            Some(sink) => sink.settle(self.settle_bound).await,
            None => TranscriptCapture::default(),
        };
        CapturedRun {
            traced: TracedRun {
                result,
                fate: track.fate,
            },
            end: track.end,
            capture,
        }
    }

    /// The run itself. It writes the child's fate and end through `track` at the points
    /// where they change, so every return path carries them without naming them. It hands
    /// the transcript sink out through `track` once the file is open, so the caller can read
    /// its counts on every return path.
    async fn run_inner(
        &self,
        req: SpawnRequest,
        parser: Box<dyn LineParser>,
        cancel: CancellationToken,
        spawned: Option<oneshot::Sender<()>>,
        track: &mut RunTrack,
    ) -> Result<RunOutcome, SpawnError> {
        if req.argv.is_empty() {
            return Err(SpawnError::EmptyArgv);
        }
        if req.timeout_ms == 0 {
            return Err(SpawnError::ZeroTimeout);
        }

        // Duration clock starts BEFORE the queue wait so a request cancelled while
        // still queued reports a truthful (non-zero) duration.
        let started = Instant::now();

        // Held for the whole run, so it caps concurrent runs (not every process a run
        // leaves). `_permit` dropped on return releases the slot. Race acquisition against
        // `cancel`: a request cancelled WHILE QUEUED (all permits busy) must return without
        // ever spawning a process — biased so a fired token wins a free permit.
        // Semaphore is never closed, so the acquire itself cannot error.
        let queue_slot = QueueSlot::enter(&self.queued);
        let _permit = tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                return Ok(RunOutcome {
                    status: OutcomeStatus::Cancelled,
                    exit_code: None,
                    events: Vec::new(),
                    usage: None,
                    result_text: None,
                    duration_ms: started.elapsed().as_millis() as u64,
                    // Cancelled while queued — no process ever started.
                    stderr: CapturedStderr::default(),
                });
            }
            permit = self.permits.clone().acquire_owned() => {
                permit.expect("spawn-engine semaphore is never closed")
            }
        };
        drop(queue_slot);

        let transcript = tokio::fs::OpenOptions::new()
            .write(true)
            .append(true)
            .open(req.transcript.as_std_path())
            .await
            .map_err(|source| SpawnError::Io { source })?;
        let sink = Arc::new(TranscriptSink::boxed(
            (self.transcript_writer)(transcript),
            req.output.byte_cap,
        ));
        track.sink = Some(Arc::clone(&sink));

        let mut child = build_command(&req)
            .spawn()
            .map_err(|source| SpawnError::Spawn {
                program: req.argv[0].clone(),
                source,
            })?;
        track.fate = ChildFate::Unconfirmed;
        if let Some(tx) = spawned {
            // A dropped receiver is not an error of the run.
            let _ = tx.send(());
        }

        // Capture pgid BEFORE any wait() polls the child to completion (after
        // which `id()` returns None). process_group(0) made pgid == pid.
        let pgid = child.id().map(|pid| pid as i32);
        let stdout = child
            .stdout
            .take()
            .expect("child stdout is piped in build_command");
        let stderr = child
            .stderr
            .take()
            .expect("child stderr is piped in build_command");

        // Drain runs concurrently with the deadline/cancel race so a chatty child
        // can't fill the pipe and deadlock us. It owns stdout + the parser and
        // writes through the transcript sink, returning the folded events at EOF.
        // Wrapped in an abort-on-drop guard: a bare `JoinHandle` merely DETACHES on drop, so
        // the wait-error early return below (or any external drop of
        // this run future) would otherwise leak the task holding stdout +
        // the transcript file open. A leg that runs out stops it and waits for it,
        // so it writes nothing after the run returns.
        let mut drain = AbortOnDropJoinHandle(tokio::spawn(drain_stdout(
            stdout,
            Arc::clone(&sink),
            parser,
        )));
        // Same reason stdout is drained concurrently: a child that fills the
        // stderr pipe while we wait on exit would deadlock. Separate task; its
        // bytes reach the transcript only when the request asks for it.
        let wants_stderr = req.output.stderr_into_transcript;
        let err_sink = wants_stderr.then(|| Arc::clone(&sink));
        let mut errdrain = AbortOnDropJoinHandle(tokio::spawn(drain_stderr(stderr, err_sink)));

        let raced = {
            let deadline = tokio::time::sleep(Duration::from_millis(req.timeout_ms));
            tokio::pin!(deadline);
            tokio::select! {
                // Biased: on a real exit prefer reporting it over a
                // simultaneously-firing deadline (avoids a spurious TimedOut for a
                // process that finished on the deadline boundary).
                biased;
                status = child.wait() => status.map(TermReason::Exited),
                _ = cancel.cancelled() => Ok(TermReason::Cancelled),
                _ = &mut deadline => Ok(TermReason::TimedOut),
            }
        };
        let reason = match raced {
            Ok(reason) => reason,
            Err(source) => {
                // A stopgap. A failed wait proves nothing about the child, and its pid may no
                // longer be ours. Dropping the child would kill by that pid (`kill_on_drop`),
                // so it is forgotten: no signal, no further wait, one warning line.
                let pid = child.id();
                let mut warn = |line: String| eprintln!("{line}");
                return Err(on_wait_error(
                    child,
                    pid,
                    source,
                    &self.forgotten,
                    &mut warn,
                ));
            }
        };

        let status = match reason {
            TermReason::Exited(status) => {
                // The leader is reaped, so its pid and its group id may be reused from here
                // on. Nothing is signalled: the group is only read, and the reading is
                // reported. An empty group costs this one read and no wait.
                track.end.leader_reaped = true;
                track.end.group = pgid.map_or(GroupSeen::NotProvenEmpty, self.read_group);
                if track.end.group == GroupSeen::Empty {
                    track.fate = ChildFate::LeaderReaped;
                }
                status
            }
            TermReason::TimedOut | TermReason::Cancelled => {
                // The leader is not reaped yet: tear its whole group down, so the
                // descendants it forked (a background MCP server, a `sleep &`) die with it
                // rather than leak or hold the stdout pipe open.
                if let Some(pgid) = pgid {
                    tree_kill(pgid).await;
                }
                // Reap the (now-killed) child so it isn't left a zombie — BOUNDED
                // because a leader wedged past SIGKILL must not hang the run
                // forever. On elapse stop both drains (one may be blocked on a
                // still-open pipe) so neither can outlive this call, then fail
                // loud with the teardown disposition.
                match bounded_reap(
                    &mut child,
                    POST_SIGNAL_REAP_TIMEOUT,
                    reason.disposition(),
                    &mut track.fate,
                )
                .await
                {
                    Ok(status) => {
                        track.end.leader_reaped = true;
                        status
                    }
                    Err(e) => {
                        drain.stop().await;
                        errdrain.stop().await;
                        return Err(e);
                    }
                }
            }
        };

        // After a tree kill every write end in the group is closed, so the drain reaches
        // EOF promptly. After a normal exit a helper left in the group may still hold one.
        // Bound it either way (fail-loud over an unbounded await): a descendant wedged past
        // its SIGKILL, a `setsid` descendant that escaped `killpg` (see module docstring),
        // or a helper left running must not hang the run forever. Bound via `&mut drain` so
        // on elapse we still hold the handle to stop it (a dropped `JoinHandle` merely
        // detaches, leaking the task). JoinError only on panic/abort; surface as io.
        let (events, drain_err) =
            match tokio::time::timeout(POST_KILL_DRAIN_TIMEOUT, &mut drain).await {
                Ok(Ok(drained)) => drained,
                Ok(Err(e)) => {
                    errdrain.stop().await;
                    return Err(SpawnError::Io {
                        source: std::io::Error::other(e),
                    });
                }
                Err(_elapsed) => {
                    drain.stop().await;
                    errdrain.stop().await;
                    return Err(SpawnError::DrainTimeout);
                }
            };

        // Bounded for the same reason as the stdout drain: a process still holding the
        // write end must not hang the run. A drain that runs out fails the run, so a
        // caller never reads an empty stderr as the child's whole diagnostic. An error the
        // stdout drain met waits for this drain too, so stderr is still read to its end.
        let (stderr, stderr_err) =
            match tokio::time::timeout(POST_KILL_DRAIN_TIMEOUT, &mut errdrain).await {
                Ok(joined) => joined.map_err(|e| SpawnError::Io {
                    source: std::io::Error::other(e),
                })?,
                Err(_elapsed) => {
                    errdrain.stop().await;
                    return Err(SpawnError::DrainTimeout);
                }
            };
        if let Some(source) = drain_err.or(stderr_err) {
            return Err(SpawnError::Io { source });
        }

        if matches!(reason, TermReason::Exited(_)) && track.end.group != GroupSeen::Empty {
            // Both pipes reached their end. Read the group again until it is seen empty or
            // the settle bound passes. At the bound the outcome is still returned, with the
            // group not proven empty; nothing is signalled.
            track.end.group = self.settle_group(pgid, &cancel).await;
            if track.end.group == GroupSeen::Empty {
                track.fate = ChildFate::LeaderReaped;
            }
        }

        let outcome_status = match reason {
            TermReason::TimedOut => OutcomeStatus::TimedOut,
            TermReason::Cancelled => OutcomeStatus::Cancelled,
            // Consults BOTH the exit status AND the parsed terminal result — a
            // harness can exit 0 after emitting `Result{is_error:true}` (W9-E
            // audit-honesty rider), so `events` is load-bearing here.
            TermReason::Exited(_) => classify_exit(&status, &events),
        };
        let exit_code = match outcome_status {
            OutcomeStatus::Success | OutcomeStatus::Failed => status.code(),
            _ => None,
        };

        // Harness-agnostic roll-up from the normalized stream: last reported
        // usage + final result text. Parser-specific semantics stay in H5.
        let usage = last_usage(&events);
        let result_text = last_result_text(&events);

        Ok(RunOutcome {
            status: outcome_status,
            exit_code,
            events,
            usage,
            result_text,
            duration_ms: started.elapsed().as_millis() as u64,
            stderr,
        })
    }

    /// Read the leader's group until it is seen empty, the settle bound passes, or `cancel`
    /// fires. It only reads; it never signals. A missing group id is never read and is not
    /// proven empty, and neither is a group still not empty when the wait ends.
    async fn settle_group(&self, pgid: Option<i32>, cancel: &CancellationToken) -> GroupSeen {
        let Some(pgid) = pgid else {
            return GroupSeen::NotProvenEmpty;
        };
        let start = tokio::time::Instant::now();
        loop {
            if (self.read_group)(pgid) == GroupSeen::Empty {
                return GroupSeen::Empty;
            }
            let left = self.exit_settle.saturating_sub(start.elapsed());
            if left.is_zero() {
                return GroupSeen::NotProvenEmpty;
            }
            tokio::select! {
                biased;
                _ = cancel.cancelled() => return GroupSeen::NotProvenEmpty,
                _ = tokio::time::sleep(EXIT_SETTLE_POLL.min(left)) => {}
            }
        }
    }
}

/// Why a run stopped racing — internal, before mapping to [`OutcomeStatus`].
enum TermReason {
    /// The child exited on its own; carries the raw exit status.
    Exited(std::process::ExitStatus),
    /// The deadline expired first.
    TimedOut,
    /// The cancellation token fired first.
    Cancelled,
}

impl TermReason {
    /// Teardown-disposition label carried in [`SpawnError::ReapTimeout`] so an
    /// operator can tell WHICH race arm forced the (then-wedged) teardown. Only
    /// TimedOut/Cancelled reach the bounded reap; `Exited` has a label only so the
    /// match is total.
    fn disposition(&self) -> &'static str {
        match self {
            TermReason::Exited(_) => "exited",
            TermReason::TimedOut => "timed_out",
            TermReason::Cancelled => "cancelled",
        }
    }
}

/// Reap `child`, BOUNDED by `timeout`. Returns the exit status once the
/// (already-signalled) child is reaped, or [`SpawnError::ReapTimeout`] tagged with
/// `disposition` if the wait outlives the bound — never an unbounded `child.wait()`
/// that a wedged leader could hang forever. The caller owns any drain-abort on the
/// elapsed leg; this helper only wraps the wait so it is unit-testable against a
/// real, deliberately-unsignalled child. It sets `fate` to
/// [`ChildFate::LeaderReaped`] only when the wait returned a status, and leaves it as it
/// was on every failure.
async fn bounded_reap(
    child: &mut tokio::process::Child,
    timeout: Duration,
    disposition: &'static str,
    fate: &mut ChildFate,
) -> Result<std::process::ExitStatus, SpawnError> {
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => {
            *fate = ChildFate::LeaderReaped;
            Ok(status)
        }
        Ok(Err(source)) => Err(SpawnError::Io { source }),
        Err(_elapsed) => Err(SpawnError::ReapTimeout {
            timeout_ms: timeout.as_millis() as u64,
            disposition,
        }),
    }
}

/// Build the child `Command`: cleared env + resolved map ONLY, cwd, piped
/// stdout + stderr, null stdin, and (unix) a fresh process group for tree-kill.
///
/// stderr is PIPED, not nulled: a non-zero exit is an `Ok` [`RunOutcome`], so
/// discarding it would leave a failed agent reporting an exit code and nothing
/// else. It is drained into [`RunOutcome::stderr`], and into the transcript only
/// when [`TranscriptOptions::stderr_into_transcript`] is on.
fn build_command(req: &SpawnRequest) -> Command {
    let mut cmd = Command::new(&req.argv[0]);
    cmd.args(&req.argv[1..])
        .current_dir(req.cwd.as_std_path())
        .env_clear()
        .envs(&req.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Kill on drop: a run future dropped while it holds an unreaped child kills the
        // leader by pid. A child whose wait failed is forgotten, never dropped, so this
        // never fires for it.
        .kill_on_drop(true);
    // pgid 0 ⇒ the child becomes leader of a new group whose id == its pid, so a
    // single killpg tears down the harness AND anything it forked.
    #[cfg(unix)]
    cmd.process_group(0);
    cmd
}

/// The transcript file, shared by the stdout drain and, when
/// [`TranscriptOptions::stderr_into_transcript`] is on, the stderr drain.
///
/// Every chunk is written whole while one lock is held, so a chunk of one stream
/// is never split by the other. The lock is fair (first come, first served), so
/// between the streams the file keeps the order in which the drains reached the
/// lock after reading their chunks. The counts change only under the lock; they are atomics so
/// a caller can read them without it, even after a drain was aborted.
///
/// The first write or flush that fails is returned to the drain that met it, once. After
/// it the sink writes and flushes nothing: it only counts what it is given, so both drains
/// go on reading their pipes to the end.
struct TranscriptSink {
    file: Mutex<TranscriptWriter>,
    /// [`TranscriptOptions::byte_cap`].
    cap: Option<u64>,
    written: AtomicU64,
    seen: AtomicU64,
    cut: AtomicBool,
    /// A write or a flush failed. It changes only under the lock.
    failed: AtomicBool,
}

impl TranscriptSink {
    #[cfg(test)]
    fn new(file: impl tokio::io::AsyncWrite + Send + Unpin + 'static, cap: Option<u64>) -> Self {
        Self::boxed(Box::new(file), cap)
    }

    fn boxed(file: TranscriptWriter, cap: Option<u64>) -> Self {
        Self {
            file: Mutex::new(file),
            cap,
            written: AtomicU64::new(0),
            seen: AtomicU64::new(0),
            cut: AtomicBool::new(false),
            failed: AtomicBool::new(false),
        }
    }

    /// Count `chunk` as seen and write as much of it as the cap leaves room for.
    /// Past the cap, or after a failed write or flush, nothing is written and the call
    /// returns at once, so the drain that called it goes on reading its pipe.
    async fn write_chunk(&self, chunk: &[u8]) -> std::io::Result<()> {
        let mut file = self.file.lock().await;
        self.seen.fetch_add(chunk.len() as u64, Ordering::SeqCst);
        if self.failed.load(Ordering::SeqCst) {
            return Ok(());
        }
        let keep = match self.cap {
            None => chunk.len(),
            Some(cap) => {
                let room = cap.saturating_sub(self.written.load(Ordering::SeqCst));
                usize::try_from(room).map_or(chunk.len(), |room| room.min(chunk.len()))
            }
        };
        if keep < chunk.len() {
            self.cut.store(true, Ordering::SeqCst);
        }
        if keep > 0 {
            if let Err(e) = file.write_all(&chunk[..keep]).await {
                self.failed.store(true, Ordering::SeqCst);
                return Err(e);
            }
            self.written.fetch_add(keep as u64, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Wait until every write so far has reached the file. After a failed write or flush
    /// it does nothing.
    async fn flush(&self) -> std::io::Result<()> {
        let mut file = self.file.lock().await;
        if self.failed.load(Ordering::SeqCst) {
            return Ok(());
        }
        let flushed = file.flush().await;
        if flushed.is_err() {
            self.failed.store(true, Ordering::SeqCst);
        }
        flushed
    }

    /// Wait, for at most `bound`, for every write already handed to the file, then read
    /// the counts. The run has stopped both drains by then, so the counts match the file
    /// unless a write failed or the flush did not return within `bound`. One leg differs:
    /// when the wait on the child failed, the drains are only aborted, not waited for, so
    /// one may still be ending and the counts may trail it. The counts need no lock, so a
    /// flush or a lock that never returns cannot hold them back.
    async fn settle(&self, bound: Duration) -> TranscriptCapture {
        // A flush error was already returned by the drain that met it, and a flush that
        // ran out changes nothing the caller reads here.
        let _ = tokio::time::timeout(bound, self.flush()).await;
        self.capture()
    }

    fn capture(&self) -> TranscriptCapture {
        TranscriptCapture {
            bytes_written: self.written.load(Ordering::SeqCst),
            bytes_seen: self.seen.load(Ordering::SeqCst),
            cut: self.cut.load(Ordering::SeqCst),
        }
    }
}

/// Tee child stdout to the transcript VERBATIM while folding complete lines
/// through `parser`. Returns the folded events plus any I/O error (returned
/// alongside, not via `Result`, so a mid-stream failure still yields the events
/// captured up to that point). Bytes hit the transcript exactly as received, up to
/// the sink's cap; only the parser's view is line-split (and newline-trimmed) — the
/// transcript keeps every original byte, including blank lines and the final
/// newline. The parser gets every line, cap or no cap. A failed transcript write does
/// not end the read: the pipe is read to its end, so the child never blocks on it, and
/// the first error is returned.
async fn drain_stdout(
    mut stdout: tokio::process::ChildStdout,
    transcript: Arc<TranscriptSink>,
    mut parser: Box<dyn LineParser>,
) -> (Vec<RunEvent>, Option<std::io::Error>) {
    let mut events = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; READ_CHUNK];
    let mut write_err: Option<std::io::Error> = None;

    let read_err = loop {
        let n = match stdout.read(&mut buf).await {
            Ok(0) => break None,
            Ok(n) => n,
            Err(e) => break Some(e),
        };
        let chunk = &buf[..n];
        // The sink writes nothing after its first error, so the read goes on.
        if let Err(e) = transcript.write_chunk(chunk).await
            && write_err.is_none()
        {
            write_err = Some(e);
        }
        for &b in chunk {
            line.push(b);
            if b == b'\n' {
                feed_line(&mut *parser, &line, &mut events);
                line.clear();
            }
        }
    };

    // A partial trailing line (no final newline) is still a complete unit at EOF.
    if !line.is_empty() {
        feed_line(&mut *parser, &line, &mut events);
    }
    events.extend(parser.finish());

    // Durably flush the audit trail. A flush error is reported like any other.
    let flush_err = transcript.flush().await.err();
    (events, write_err.or(read_err).or(flush_err))
}

/// Drain child stderr into a BOUNDED tail, counting whatever the bound drops.
/// Returns the capture plus any I/O error alongside (not via `Result`) so a
/// mid-stream failure still yields the bytes read so far. With no `transcript` it
/// never touches the file: stdout is the audit stream, stderr is the diagnostic.
/// With one (the request asked for stderr in the transcript) each chunk is also
/// written there, after the tail took it, so the tail is filled exactly as without.
/// A failed transcript write does not end the read: the pipe is read to its end, so the
/// child never blocks on it, and the first error is returned.
async fn drain_stderr(
    mut stderr: tokio::process::ChildStderr,
    transcript: Option<Arc<TranscriptSink>>,
) -> (CapturedStderr, Option<std::io::Error>) {
    let mut tail: Vec<u8> = Vec::new();
    let mut truncated_bytes: u64 = 0;
    let mut buf = vec![0u8; READ_CHUNK];
    let mut write_err: Option<std::io::Error> = None;

    let read_err = loop {
        let n = match stderr.read(&mut buf).await {
            Ok(0) => break None,
            Ok(n) => n,
            Err(e) => break Some(e),
        };
        tail.extend_from_slice(&buf[..n]);
        if tail.len() > STDERR_TAIL_LIMIT {
            let drop_n = tail.len() - STDERR_TAIL_LIMIT;
            tail.drain(..drop_n);
            truncated_bytes += drop_n as u64;
        }
        // The sink writes nothing after its first error, so the read goes on.
        if let Some(sink) = &transcript
            && let Err(e) = sink.write_chunk(&buf[..n]).await
            && write_err.is_none()
        {
            write_err = Some(e);
        }
    };
    let flush_err = match &transcript {
        Some(sink) => sink.flush().await.err(),
        None => None,
    };

    (
        CapturedStderr {
            // Lossy: a truncated head can split a multi-byte char, and an
            // undecodable diagnostic is still a diagnostic.
            text: String::from_utf8_lossy(&tail).into_owned(),
            truncated_bytes,
        },
        write_err.or(read_err).or(flush_err),
    )
}

/// Trim a single raw line's trailing `\r?\n`, lossily decode UTF-8, and fold it
/// through the parser. Lossy decode never drops the line (fail-loud): invalid
/// bytes become U+FFFD, the line still reaches the parser.
fn feed_line(parser: &mut dyn LineParser, raw: &[u8], events: &mut Vec<RunEvent>) {
    let end = raw
        .iter()
        .rposition(|&b| b != b'\n' && b != b'\r')
        .map(|i| i + 1)
        .unwrap_or(0);
    let text = String::from_utf8_lossy(&raw[..end]);
    events.extend(parser.parse_line(&text));
}

/// Tree-kill a process group: `SIGTERM`, a short grace, then `SIGKILL`. Both
/// signals target the whole group via `killpg(2)`, reaching every descendant.
/// Best-effort — a group that already exited yields `ESRCH`, which is the success
/// case, not an error (see [`signal_group`]).
#[cfg(unix)]
async fn tree_kill(pgid: i32) {
    signal_group(pgid, libc::SIGTERM);
    tokio::time::sleep(KILL_GRACE).await;
    signal_group(pgid, libc::SIGKILL);
}

/// Non-unix fallback: no process groups; callers on such targets get no tree-kill
/// (the direct child is still reaped via `kill_on_drop`). The harness runner is a
/// unix-only surface today, so this only keeps the crate compiling.
#[cfg(not(unix))]
async fn tree_kill(_pgid: i32) {}

/// Send `sig` to the process group `pgid` via the direct `killpg(2)` syscall.
///
/// The direct call is the same on macOS and Linux and needs no PATH or `sh`; the
/// `kill(1)` group form is not portable (Linux util-linux reads a leading-dash pgid as
/// options).
///
/// The engine calls this only on the timeout and cancel arms, before their bounded reap,
/// while it still holds the leader as its own child. Whether nothing else can reap that
/// leader first is not proven here. After a reap the engine signals nothing by number: a
/// group id read then may name a newer group.
///
/// Two errno are tolerated without a line, since neither can be acted on:
/// - `ESRCH`: no process is in the group.
/// - `EPERM`: on macOS, the group holds ONLY zombies, which is the normal state on the
///   tree-kill path: `tree_kill` sends `SIGKILL` while the leader is still an unreaped
///   zombie (our `child.wait()` reaps it only AFTER `tree_kill` returns). `EPERM` can
///   also mean a group we may not signal. Seen on macOS: a zombie-only group gives
///   `EPERM`; after the reap, `ESRCH`. Linux is not verified.
///
/// Any OTHER errno is a genuine surprise (e.g. `EINVAL` = a bad signal constant,
/// which would be a programming bug) and fails loud on stderr — never swallowed.
#[cfg(unix)]
fn signal_group(pgid: i32, sig: libc::c_int) {
    // Positive-pgid contract, made structural: `killpg(0, sig)` targets the
    // CALLER's own group (test-runner/engine suicide). Unreachable today (pgid =
    // child.id() > 0, None-guarded before every call site), but a zero-cost guard
    // fails loud in debug if a future caller ever passes 0 or a negative id.
    debug_assert!(
        pgid > 0,
        "signal_group requires a positive pgid, got {pgid}"
    );
    // SAFETY: `killpg` is an FFI call with no memory-safety hazard — `pgid` is a
    // valid `i32` process-group id and `sig` a valid libc signal constant; the
    // call reads no caller memory and returns an `int` status only.
    let rc = unsafe { libc::killpg(pgid, sig) };
    if rc == -1 {
        // `errno` is the sole failure signal; branch it, never string-match.
        let errno = std::io::Error::last_os_error();
        match errno.raw_os_error() {
            // Group already down (ESRCH) or all-zombie / foreign-recycled
            // (EPERM) ⇒ nothing left to signal ⇒ tolerated no-op. See docstring.
            Some(libc::ESRCH) | Some(libc::EPERM) => {}
            // Unexpected errno ⇒ surface fail-loud, do not swallow.
            _ => eprintln!("hylla-harness: killpg({pgid}, {sig}) failed: {errno}"),
        }
    }
}

/// Read whether the process group `pgid` is empty, by the null signal: `killpg(pgid, 0)`
/// delivers nothing and only checks that the group exists and may be signalled.
///
/// Only `ESRCH` reads as [`GroupSeen::Empty`]. Success (a member lives), `EPERM` (on
/// macOS, a group whose only member is an unreaped zombie, or a group that is not ours) and
/// any other error read as [`GroupSeen::NotProvenEmpty`]. Seen on macOS; Linux is not
/// verified.
#[cfg(unix)]
fn read_group(pgid: i32) -> GroupSeen {
    read_group_with(pgid, |pgid| {
        // SAFETY: signal 0 delivers nothing; `killpg` only checks the group, reads no
        // caller memory and returns an `int` status only.
        if unsafe { libc::killpg(pgid, 0) } == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    })
}

/// Non-unix fallback: no process groups, so no group is ever proven empty.
#[cfg(not(unix))]
fn read_group(_pgid: i32) -> GroupSeen {
    GroupSeen::NotProvenEmpty
}

/// The rule of [`read_group`], with the null signal passed in so a test can script its
/// answer. A group id that is not positive is never read: `killpg(0, _)` names the
/// caller's own group.
#[cfg(unix)]
fn read_group_with(pgid: i32, null_signal: impl FnOnce(i32) -> std::io::Result<()>) -> GroupSeen {
    if pgid <= 0 {
        return GroupSeen::NotProvenEmpty;
    }
    match null_signal(pgid) {
        Err(e) if e.raw_os_error() == Some(libc::ESRCH) => GroupSeen::Empty,
        _ => GroupSeen::NotProvenEmpty,
    }
}

/// Forget `child` without dropping it, count it on `forgotten`, report it once through
/// `warn`, and return the run's error, which carries `source`.
///
/// Used only when the wait in the race returned an error. Such a child may be unreaped,
/// or its pid may already name another process. A tokio `Child` that is dropped before a
/// wait returned `Ok` is killed by pid when `kill_on_drop` is set, and its pid is queued
/// for a later reap, so it is never dropped. It is not signalled and not waited on again.
/// The cost is the child's struct, held for good, and what it holds. The count is
/// reporting, not a memory or resource bound.
fn on_wait_error<T>(
    child: T,
    pid: Option<u32>,
    source: std::io::Error,
    forgotten: &AtomicUsize,
    warn: &mut dyn FnMut(String),
) -> SpawnError {
    std::mem::forget(child);
    let total = forgotten.fetch_add(1, Ordering::SeqCst) + 1;
    let pid = pid.map_or_else(|| "(no pid)".to_owned(), |pid| pid.to_string());
    warn(format!(
        "hylla-harness: the wait on child {pid} failed ({source}); it is forgotten, not \
         signalled, and may still live ({total} forgotten by this engine)"
    ));
    SpawnError::Io { source }
}

/// Map a self-terminated child's exit status + parsed event stream to an
/// [`OutcomeStatus`]. Nonzero code = [`Failed`]; no code (died by a signal we did
/// not send) = [`Killed`]; exit 0 = [`Success`] **only when** the terminal result
/// is not an error.
///
/// # Why exit 0 is necessary but NOT sufficient (W9-E audit-honesty rider)
/// A harness can print a terminal `Result{is_error:true}` (a refused/errored
/// turn) and STILL exit 0 — claude stream-json + codex JSONL both do. Trusting the
/// exit code alone classified that as [`Success`], and the workflow spawner then
/// promoted it "ok" (a dishonest audit row: the run reported its own failure). So
/// exit 0 is cross-checked against the parsed terminal result: an errored result
/// downgrades to [`Failed`] (exit_code stays `Some(0)`, preserved verbatim).
///
/// [`Failed`]'s own docstring already defines this exact case ("exited non-zero,
/// OR its terminal result was an error") — reusing it keeps the fix inside this
/// unit's `spawn.rs`-only scope. A dedicated `ReportedError` variant would need
/// out-of-scope edits to `outcome.rs` (the enum) + every exhaustive match on it
/// (`workflow::outcome_label`); [`Failed`] is the honest, spec-documented
/// disposition here and maps to the audit label "error", never "ok".
///
/// [`Success`]: OutcomeStatus::Success
/// [`Failed`]: OutcomeStatus::Failed
/// [`Killed`]: OutcomeStatus::Killed
fn classify_exit(status: &std::process::ExitStatus, events: &[RunEvent]) -> OutcomeStatus {
    if status.success() {
        if terminal_is_error(events) {
            OutcomeStatus::Failed
        } else {
            OutcomeStatus::Success
        }
    } else if status.code().is_some() {
        OutcomeStatus::Failed
    } else {
        OutcomeStatus::Killed
    }
}

/// Whether the LAST terminal [`RunEvent::Result`] in the stream flagged the run
/// errored. No `Result` event (e.g. a plaintext run that never emits one) ⇒
/// `false` — absence of a terminal error is not an error.
fn terminal_is_error(events: &[RunEvent]) -> bool {
    events
        .iter()
        .rev()
        .find_map(|e| match e {
            RunEvent::Result { is_error, .. } => Some(*is_error),
            _ => None,
        })
        .unwrap_or(false)
}

/// Last token-usage snapshot in the stream, if any (harness-agnostic roll-up).
fn last_usage(events: &[RunEvent]) -> Option<Usage> {
    events.iter().rev().find_map(|e| match e {
        RunEvent::Usage { usage } => Some(usage.clone()),
        _ => None,
    })
}

/// Final result text from the terminal [`RunEvent::Result`], if the parser
/// emitted one with text.
fn last_result_text(events: &[RunEvent]) -> Option<String> {
    events.iter().rev().find_map(|e| match e {
        RunEvent::Result { text, .. } => text.clone(),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use camino::Utf8PathBuf;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::profile::OutputMode;
    use crate::rundir::RunDir;

    /// A run dir seeded under a fresh tempdir; the `TempDir` guard is returned so
    /// the tree survives for the test's duration.
    async fn seeded(run_id: &str) -> (tempfile::TempDir, SeededRunDir) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = Utf8PathBuf::from_path_buf(tmp.path().to_path_buf()).expect("utf8");
        let seeded = RunDir::new(&base, run_id).seed().await.expect("seed");
        (tmp, seeded)
    }

    /// Minimal env carrying only PATH so `sh` can resolve `sleep`/`printf` under
    /// the cleared child environment.
    fn path_env() -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        env.insert("PATH".to_string(), "/usr/bin:/bin".to_string());
        env
    }

    /// `signal_group` on a vanished/nonexistent group is a no-op, NOT an error:
    /// `killpg` returns `ESRCH` (one of the two tolerated errno — the other is
    /// `EPERM` for an all-zombie/foreign group; see [`signal_group`]). A huge
    /// pgid can never name a live group, so this drives the ESRCH branch (an
    /// unexpected errno would eprintln, but must never panic).
    #[test]
    fn signal_group_on_dead_group_is_a_noop() {
        // i32::MAX is not a real pgid ⇒ killpg ⇒ ESRCH ⇒ tolerated ⇒ returns.
        signal_group(i32::MAX, libc::SIGKILL);
    }

    /// Acceptance-(3) unexpected-errno leg: a bogus signal constant ⇒ `killpg`
    /// rejects with `EINVAL` (NOT ESRCH/EPERM) ⇒ drives the fail-loud `_ =>`
    /// eprintln arm. No signal is ever delivered (killpg validates `sig` before
    /// targeting the group), so signaling our OWN group is safe here — the test
    /// only asserts the surprise-errno path is panic-free, never a false PASS.
    #[test]
    fn signal_group_with_bogus_signal_surfaces_but_does_not_panic() {
        // SAFETY: `getpgrp` is a pure FFI status read, no memory hazard.
        let own = unsafe { libc::getpgrp() };
        signal_group(own, 999);
    }

    /// The teardown label carried in `SpawnError::ReapTimeout` names the race
    /// arm that forced it, so an operator can tell a timeout from a cancel.
    #[test]
    fn reap_timeout_label_names_the_arm_that_forced_the_teardown() {
        assert_eq!(TermReason::TimedOut.disposition(), "timed_out");
        assert_eq!(TermReason::Cancelled.disposition(), "cancelled");
        let exited = std::process::ExitStatus::default();
        assert_eq!(TermReason::Exited(exited).disposition(), "exited");
    }

    fn req(dir: &SeededRunDir, argv: Vec<&str>, timeout_ms: u64) -> SpawnRequest {
        SpawnRequest {
            argv: argv.into_iter().map(String::from).collect(),
            env: path_env(),
            cwd: dir.workspace(),
            timeout_ms,
            transcript: dir.transcript(),
            output: TranscriptOptions::default(),
        }
    }

    /// A value no accidental fixture or environment could produce, so a hit in
    /// rendered output is the credential and nothing else.
    const SYNTHETIC_SECRET: &str = "zzsynthetic-secret-4f1c9ae2-never-a-real-key";

    #[test]
    fn debug_redacts_env_values_and_keeps_keys_visible() {
        let mut env = path_env();
        env.insert(
            "ANTHROPIC_API_KEY".to_string(),
            SYNTHETIC_SECRET.to_string(),
        );
        let r = SpawnRequest {
            argv: vec!["claude".to_string(), "-p".to_string()],
            env,
            cwd: Utf8PathBuf::from("/work/run"),
            timeout_ms: 120_000,
            transcript: Utf8PathBuf::from("/work/run/transcript.jsonl"),
            output: TranscriptOptions::default(),
        };

        for rendered in [format!("{r:?}"), format!("{r:#?}")] {
            assert!(
                !rendered.contains(SYNTHETIC_SECRET),
                "env VALUE leaked through Debug: {rendered}"
            );
            assert!(
                !rendered.contains("/usr/bin:/bin"),
                "non-secret env values leak too — redaction must not be key-selective: {rendered}"
            );
            let anth = rendered.find("ANTHROPIC_API_KEY").expect("key visible");
            let path = rendered.find("PATH").expect("key visible");
            assert!(anth < path, "keys sorted: {rendered}");
            for field in [
                "argv",
                "cwd",
                "timeout_ms",
                "transcript",
                "claude",
                "/work/run",
                "transcript.jsonl",
                "120000",
            ] {
                assert!(rendered.contains(field), "{field} missing from: {rendered}");
            }
        }
    }

    /// One generous bound for every rendezvous wait. It only turns a hang into
    /// a loud failure; no assertion depends on how fast the host is.
    const RENDEZVOUS_DEADLINE: Duration = Duration::from_secs(60);

    /// How often a rendezvous wait re-reads its condition.
    const POLL: Duration = Duration::from_millis(10);

    /// Whether an EXACT pid names a process (`kill(pid, 0)`). A zombie still
    /// counts, so "gone" means signalled AND reaped. `EPERM` means the pid
    /// exists but is not ours (reused): counted alive, so a reuse can only
    /// fail a test, never pass one. Any other errno fails loud.
    fn pid_alive(pid: i32) -> bool {
        assert!(pid > 0, "pid probe needs a positive pid, got {pid}");
        // SAFETY: signal 0 delivers nothing; it only checks the pid exists.
        if unsafe { libc::kill(pid, 0) } == 0 {
            return true;
        }
        let err = std::io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::ESRCH) => false,
            Some(libc::EPERM) => true,
            _ => panic!("kill({pid}, 0) failed unexpectedly: {err}"),
        }
    }

    /// Wait until `cond` holds, or fail loud naming `what` after
    /// [`RENDEZVOUS_DEADLINE`]. This waits FOR a state; it never sleeps and
    /// then asserts.
    async fn wait_until(what: &str, mut cond: impl FnMut() -> bool) {
        let start = Instant::now();
        while !cond() {
            assert!(
                start.elapsed() < RENDEZVOUS_DEADLINE,
                "rendezvous never reached within {RENDEZVOUS_DEADLINE:?}: {what}"
            );
            tokio::time::sleep(POLL).await;
        }
    }

    /// Wait for a child to report its own pid in `path`, and return it. The
    /// child writes a temp file and renames it, so a reader never sees half a
    /// pid.
    async fn reported_pid(path: &std::path::Path) -> i32 {
        wait_until(&format!("pid file {}", path.display()), || path.exists()).await;
        read_pid(path)
    }

    /// Read a pid a child already reported in `path`.
    fn read_pid(path: &std::path::Path) -> i32 {
        let text = std::fs::read_to_string(path).expect("read pid file");
        text.trim()
            .parse()
            .unwrap_or_else(|e| panic!("pid file {} holds {text:?}: {e}", path.display()))
    }

    /// Wait until an exact pid is gone (signalled and reaped).
    async fn wait_pid_gone(pid: i32, what: &str) {
        wait_until(&format!("{what} pid {pid} gone"), || !pid_alive(pid)).await;
    }

    /// Shell text that writes the running shell's own pid to `path`
    /// atomically (temp file, then rename).
    fn report_own_pid(path: &std::path::Path) -> String {
        report_pid("$$", path)
    }

    /// Shell text that writes `pid_expr`'s value to `path` atomically.
    fn report_pid(pid_expr: &str, path: &std::path::Path) -> String {
        let p = path.display();
        format!("printf '%s' {pid_expr} > '{p}.tmp' && mv '{p}.tmp' '{p}'")
    }

    /// SIGKILLs the given pids only if the test is unwinding, so a failed
    /// assertion never leaks a 600 s `sleep`. On a passing test the pids are
    /// already gone and may be reused, so nothing is signalled.
    struct KillOnPanic(Vec<i32>);

    impl Drop for KillOnPanic {
        fn drop(&mut self) {
            if std::thread::panicking() {
                for &pid in &self.0 {
                    // SAFETY: plain signal delivery to a pid this test's own
                    // child reported; ESRCH (already gone) is harmless.
                    unsafe { libc::kill(pid, libc::SIGKILL) };
                }
            }
        }
    }

    /// Script for a leader that forks one grandchild and waits on it. Each
    /// process writes its OWN pid (the grandchild from inside itself, so the
    /// file proves it really ran), then the grandchild execs a long `sleep`.
    fn leader_with_grandchild(leader_pid: &std::path::Path, gc_pid: &std::path::Path) -> String {
        // `\$$` inside the double quotes: the GRANDCHILD shell expands it, so
        // the file holds the grandchild's pid, not the leader's.
        format!(
            "sh -c \"{gc} && exec sleep 600\" & {leader}; wait",
            gc = report_pid("\\$$", gc_pid),
            leader = report_own_pid(leader_pid),
        )
    }

    #[tokio::test]
    async fn clean_exit_zero_is_success_and_transcript_is_verbatim() {
        let (_tmp, dir) = seeded("h3-success").await;
        // printf writes exact bytes, no trailing newer than we emit.
        let r = req(&dir, vec!["sh", "-c", "printf 'line1\\nline2\\n'"], 10_000);
        let out = SpawnEngine::new(4)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .expect("run");

        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(out.exit_code, Some(0));

        // Transcript bytes == child stdout verbatim.
        let bytes = tokio::fs::read(dir.transcript().as_std_path())
            .await
            .expect("read transcript");
        assert_eq!(bytes, b"line1\nline2\n");

        // Two non-empty lines → two Raw events.
        assert_eq!(out.events.len(), 2, "events: {:?}", out.events);
        assert_eq!(
            out.events[0],
            RunEvent::Raw {
                value: serde_json::json!({ "line": "line1" })
            }
        );
    }

    #[tokio::test]
    async fn nonzero_exit_is_failed_with_code() {
        let (_tmp, dir) = seeded("h3-failed").await;
        let r = req(&dir, vec!["sh", "-c", "exit 7"], 10_000);
        let out = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .expect("run");
        assert_eq!(out.status, OutcomeStatus::Failed);
        assert_eq!(out.exit_code, Some(7));
    }

    #[tokio::test]
    async fn exit_zero_with_errored_terminal_result_is_failed_not_success() {
        // W9-E audit-honesty rider (spawn.rs classify_exit): a REAL `sh -c` child
        // prints a terminal claude `result` line flagged `is_error:true`, then
        // exits 0. Pre-fix classify_exit trusted the 0 and returned Success → the
        // workflow spawner promoted it "ok" (dishonest). Post-fix the parsed
        // terminal result downgrades it to Failed (exit_code preserved Some(0)).
        let (_tmp, dir) = seeded("h3-reported-error").await;
        let result_line = r#"{"type":"result","subtype":"error","is_error":true,"result":"boom"}"#;
        let script = format!("printf '%s\\n' '{result_line}'; exit 0");
        let r = req(&dir, vec!["sh", "-c", &script], 10_000);
        let out = SpawnEngine::new(1)
            .run(
                r,
                crate::parse::parser_for_mode(OutputMode::ClaudeJson),
                CancellationToken::new(),
            )
            .await
            .expect("run");

        assert_eq!(
            out.status,
            OutcomeStatus::Failed,
            "exit 0 + Result{{is_error:true}} must classify Failed, not Success: {:?}",
            out.events
        );
        // The zero exit is preserved verbatim — honesty is in the disposition, not
        // a rewritten exit code.
        assert_eq!(out.exit_code, Some(0));
        // The terminal result event carried the error flag the classifier read.
        assert!(
            out.events
                .iter()
                .any(|e| matches!(e, RunEvent::Result { is_error: true, .. })),
            "terminal errored Result event present: {:?}",
            out.events
        );
    }

    #[tokio::test]
    async fn exit_zero_with_clean_terminal_result_stays_success() {
        // Guard the other side: exit 0 + a NON-errored terminal result is still
        // Success (the fix downgrades ONLY on a genuine reported error).
        let (_tmp, dir) = seeded("h3-clean-result").await;
        let result_line = r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#;
        let script = format!("printf '%s\\n' '{result_line}'; exit 0");
        let r = req(&dir, vec!["sh", "-c", &script], 10_000);
        let out = SpawnEngine::new(1)
            .run(
                r,
                crate::parse::parser_for_mode(OutputMode::ClaudeJson),
                CancellationToken::new(),
            )
            .await
            .expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(out.exit_code, Some(0));
    }

    /// The deadline tree-kills the leader AND a grandchild that provably ran.
    ///
    /// The grandchild writes its own pid before the deadline can matter, so
    /// the test asserts on that exact pid. The deadline itself is wall-clock by
    /// nature: if a loaded host has not even started the grandchild when it
    /// fires, that attempt proves nothing, so it is re-run with a 4x longer
    /// deadline, and fails loud if the grandchild never ran at all.
    #[tokio::test]
    async fn timeout_kills_process_and_all_descendants() {
        let mut timeout_ms = 1_000u64;
        for attempt in 1..=3 {
            let (_tmp, dir) = seeded(&format!("h3-timeout-{attempt}")).await;
            let pids = tempfile::tempdir().expect("pid tempdir");
            let leader_file = pids.path().join("leader");
            let gc_file = pids.path().join("grandchild");
            let script = leader_with_grandchild(&leader_file, &gc_file);
            let r = req(&dir, vec!["sh", "-c", &script], timeout_ms);

            let result = SpawnEngine::new(1)
                .run(r, Box::new(RawLineParser), CancellationToken::new())
                .await;
            // Armed before any assertion, so a failed kill never leaks.
            let _guard = KillOnPanic(
                [&leader_file, &gc_file]
                    .into_iter()
                    .filter(|f| f.exists())
                    .map(|f| read_pid(f))
                    .collect(),
            );
            let out = result.expect("run");
            assert_eq!(out.status, OutcomeStatus::TimedOut);
            assert_eq!(out.exit_code, None);

            if !(leader_file.exists() && gc_file.exists()) {
                timeout_ms *= 4;
                continue;
            }
            let leader = read_pid(&leader_file);
            let grandchild = read_pid(&gc_file);
            assert!(
                !pid_alive(leader),
                "leader {leader} must be killed AND reaped before run() returns"
            );
            wait_pid_gone(grandchild, "tree-killed grandchild").await;
            return;
        }
        panic!("the grandchild never started in three attempts (deadlines 1 s, 4 s, 16 s)");
    }

    /// Cancelling a RUNNING child tree-kills it. The cancel fires only after the
    /// leader and its grandchild have each reported their own pid and both are
    /// seen alive, so the queued-cancel path cannot answer for this one.
    #[tokio::test]
    async fn cancelling_a_running_child_kills_its_whole_tree() {
        let (_tmp, dir) = seeded("h3-cancel").await;
        let pids = tempfile::tempdir().expect("pid tempdir");
        let leader_file = pids.path().join("leader");
        let gc_file = pids.path().join("grandchild");
        let script = leader_with_grandchild(&leader_file, &gc_file);
        // The deadline is far past the rendezvous bound, so only the cancel
        // can end this run.
        let r = req(&dir, vec!["sh", "-c", &script], 600_000);
        let cancel = CancellationToken::new();
        let engine = SpawnEngine::new(1);

        let child_cancel = cancel.clone();
        let handle =
            tokio::spawn(async move { engine.run(r, Box::new(RawLineParser), child_cancel).await });
        let leader = reported_pid(&leader_file).await;
        let grandchild = reported_pid(&gc_file).await;
        let _guard = KillOnPanic(vec![leader, grandchild]);
        assert!(pid_alive(leader), "leader {leader} running before cancel");
        assert!(
            pid_alive(grandchild),
            "grandchild {grandchild} running before cancel"
        );
        assert!(!handle.is_finished(), "run still live before cancel");

        cancel.cancel();

        let out = tokio::time::timeout(RENDEZVOUS_DEADLINE, handle)
            .await
            .expect("a cancelled run returns")
            .expect("join")
            .expect("run");
        assert_eq!(out.status, OutcomeStatus::Cancelled);
        assert_eq!(out.exit_code, None);
        assert!(
            !pid_alive(leader),
            "leader {leader} must be killed AND reaped before run() returns"
        );
        wait_pid_gone(grandchild, "cancelled grandchild").await;
    }

    /// Pids that started and have not ended, in start order, from a run log
    /// of `start <pid>` / `end <pid>` lines.
    fn live_children(log: &std::path::Path) -> Vec<i32> {
        let text = std::fs::read_to_string(log).expect("read run log");
        let mut live = Vec::new();
        for line in text.lines() {
            let (kind, pid) = line
                .split_once(' ')
                .unwrap_or_else(|| panic!("bad run-log line {line:?}"));
            let pid: i32 = pid.parse().expect("run-log pid");
            match kind {
                "start" => live.push(pid),
                "end" => live.retain(|&p| p != pid),
                _ => panic!("bad run-log line {line:?}"),
            }
        }
        live
    }

    /// Largest number of children alive at once over a whole run log.
    /// Children append `end` before they exit and the engine admits the next
    /// run only after it reaps the last, so log order is causal order.
    fn max_overlap(log: &std::path::Path) -> usize {
        let text = std::fs::read_to_string(log).expect("read run log");
        let (mut live, mut max) = (0usize, 0usize);
        for line in text.lines() {
            if line.starts_with("start ") {
                live += 1;
                max = max.max(live);
            } else {
                live -= 1;
            }
        }
        max
    }

    /// Drive `total` runs through an engine bounded at `limit`, and return
    /// the largest number of children the run log shows alive at once.
    ///
    /// Each child logs `start <pid>`, holds its slot until the test releases
    /// it by pid, then logs `end <pid>` and exits. Before each release the
    /// test waits until EVERY unfinished run is either a live child or
    /// counted by [`SpawnEngine::queued`]. In that state nothing is between
    /// the two, so the live count is exact, not sampled: it must equal
    /// `min(limit, unfinished)`. An engine that ignored its bound would reach
    /// that state only with every run live, and fail the equality.
    async fn max_live_children(limit: usize, total: usize) -> usize {
        let engine = SpawnEngine::new(limit);
        let shared = tempfile::tempdir().expect("shared tempdir");
        let log = shared.path().join("runs.log");
        std::fs::write(&log, b"").expect("create run log");
        let release = shared.path().join("release");
        std::fs::create_dir(&release).expect("create release dir");
        let script = format!(
            "printf 'start %s\\n' $$ >> '{log}'; \
             while test ! -e '{rel}/'$$; do sleep 0.01; done; \
             printf 'end %s\\n' $$ >> '{log}'",
            log = log.display(),
            rel = release.display(),
        );

        // Each run gets its OWN seeded dir — SeededRunDir's Drop-GC removes the
        // run tree, so a shared/cloned dir would nuke siblings' transcripts.
        let mut set = tokio::task::JoinSet::new();
        for i in 0..total {
            let (tmp, d) = seeded(&format!("h3-conc-{limit}-{i}")).await;
            let (e, script) = (engine.clone(), script.clone());
            set.spawn(async move {
                let _tmp = tmp;
                let r = req(&d, vec!["sh", "-c", &script], 600_000);
                e.run(r, Box::new(RawLineParser), CancellationToken::new())
                    .await
            });
        }

        let mut unfinished = total;
        while unfinished > 0 {
            let start = Instant::now();
            let live = loop {
                let live = live_children(&log);
                if live.len() + engine.queued() == unfinished {
                    break live;
                }
                assert!(
                    start.elapsed() < RENDEZVOUS_DEADLINE,
                    "runs never settled into live or queued: live {live:?}, queued {}, \
                     unfinished {unfinished}",
                    engine.queued()
                );
                tokio::time::sleep(POLL).await;
            };
            assert_eq!(
                live.len(),
                limit.min(unfinished),
                "live children {live:?} with {} queued, limit {limit}",
                engine.queued()
            );

            std::fs::write(release.join(live[0].to_string()), b"").expect("release child");
            let out = tokio::time::timeout(RENDEZVOUS_DEADLINE, set.join_next())
                .await
                .expect("released run returns")
                .expect("a run is still in the set")
                .expect("join")
                .expect("run");
            assert_eq!(out.status, OutcomeStatus::Success);
            unfinished -= 1;
        }
        assert_eq!(engine.queued(), 0, "no run left counted as queued");
        max_overlap(&log)
    }

    #[tokio::test]
    async fn concurrency_is_bounded_by_the_semaphore() {
        assert_eq!(max_live_children(2, 5).await, 2);
    }

    /// Positive control for the instrument above: given room for every run,
    /// it does see them all alive at once, so a `2` from the bounded case is
    /// the semaphore and not a blind instrument.
    #[tokio::test]
    async fn concurrency_instrument_sees_every_run_when_unbounded() {
        assert_eq!(max_live_children(5, 5).await, 5);
    }

    /// Acceptance-(4): the bounded reap helper's TIMEOUT leg against a REAL,
    /// deliberately-UNSIGNALLED child. `sleep` is left running (never killed), so
    /// `child.wait()` cannot return inside the 100ms bound ⇒ `ReapTimeout` tagged
    /// with the disposition — proving the wait is bounded, not unbounded. Then we
    /// SIGKILL + reap that EXACT pid (its own group via `process_group(0)`) and
    /// poll it to death, so the test leaks nothing.
    #[tokio::test]
    async fn bounded_reap_times_out_then_exact_pid_is_reaped() {
        let (_tmp, dir) = seeded("h3-reap-timeout").await;
        // Unique magic duration ⇒ pgrep-identifiable without a pattern kill.
        let dur = 94555u32.to_string();
        let r = req(&dir, vec!["sleep", &dur], 10_000);
        let mut child = build_command(&r).spawn().expect("spawn sleep");
        let pid = child.id().expect("live pid") as i32;

        let mut fate = ChildFate::Unconfirmed;
        // Unsignalled live child ⇒ wait outlives the bound ⇒ ReapTimeout.
        let err = bounded_reap(
            &mut child,
            Duration::from_millis(100),
            "timed_out",
            &mut fate,
        )
        .await
        .expect_err("a live unsignalled child must not reap within 100ms");
        assert!(
            matches!(
                err,
                SpawnError::ReapTimeout {
                    timeout_ms: 100,
                    disposition: "timed_out"
                }
            ),
            "got {err:?}"
        );

        // Kill its group (pgid == pid) and reap for real — now bounded reap succeeds.
        signal_group(pid, libc::SIGKILL);
        let status = bounded_reap(&mut child, Duration::from_secs(5), "timed_out", &mut fate)
            .await
            .expect("reap after SIGKILL");
        assert!(!status.success(), "killed child is not a success exit");

        // Reaped by the wait above, so the exact pid is gone at once.
        assert!(!pid_alive(pid), "reaped pid {pid} must be gone");
    }

    /// A request cancelled WHILE QUEUED never tries to start a process.
    ///
    /// One permit, held by a blocker whose child has reported its pid. The
    /// second run is cancelled only once the engine counts it as queued. Its
    /// program does not exist, so ANY spawn attempt would come back as
    /// `SpawnError::Spawn`; an `Ok(Cancelled)` with nothing captured means the
    /// engine never tried. No process-table scan is involved.
    #[tokio::test]
    async fn queued_cancelled_request_never_starts_a_process() {
        let engine = SpawnEngine::new(1);
        let pids = tempfile::tempdir().expect("pid tempdir");
        let blocker_file = pids.path().join("blocker");

        // Blocker occupies the single permit for the whole test.
        let (_tmp0, d0) = seeded("h3-q-blocker").await;
        let cancel0 = CancellationToken::new();
        let (e0, c0) = (engine.clone(), cancel0.clone());
        let script0 = format!("{}; exec sleep 600", report_own_pid(&blocker_file));
        let blocker = tokio::spawn(async move {
            let _tmp0 = _tmp0;
            let r = req(&d0, vec!["sh", "-c", &script0], 600_000);
            e0.run(r, Box::new(RawLineParser), c0).await
        });
        let blocker_pid = reported_pid(&blocker_file).await;
        let _guard = KillOnPanic(vec![blocker_pid]);

        let (_tmp1, d1) = seeded("h3-q-queued").await;
        let cancel1 = CancellationToken::new();
        let (e1, c1) = (engine.clone(), cancel1.clone());
        let queued = tokio::spawn(async move {
            let _tmp1 = _tmp1;
            let r = req(
                &d1,
                vec!["/nonexistent/hylla-queued-run-never-execs"],
                600_000,
            );
            e1.run(r, Box::new(RawLineParser), c1).await
        });
        wait_until("second run counted as queued", || engine.queued() == 1).await;
        assert!(pid_alive(blocker_pid), "blocker still holds the permit");

        cancel1.cancel();
        let out = tokio::time::timeout(RENDEZVOUS_DEADLINE, queued)
            .await
            .expect("queued cancel returns while the permit is still held")
            .expect("join queued")
            .expect("a queued cancel never attempts the spawn");
        assert_eq!(out.status, OutcomeStatus::Cancelled);
        assert_eq!(out.exit_code, None);
        assert!(out.events.is_empty(), "events: {:?}", out.events);
        assert_eq!(out.stderr, CapturedStderr::default());
        assert_eq!(engine.queued(), 0, "the cancelled run left the queue");
        assert!(
            pid_alive(blocker_pid),
            "the queued cancel returned while the blocker still ran"
        );

        cancel0.cancel();
        let out0 = tokio::time::timeout(RENDEZVOUS_DEADLINE, blocker)
            .await
            .expect("cancelled blocker returns")
            .expect("join blocker")
            .expect("blocker run");
        assert_eq!(out0.status, OutcomeStatus::Cancelled);
        assert!(!pid_alive(blocker_pid), "blocker {blocker_pid} reaped");
    }

    /// Never spawned: a program that cannot start. Fails if a failed spawn reads as a
    /// spawned child, or if the notice fires without a process.
    #[tokio::test]
    async fn traced_missing_program_never_spawns_and_sends_no_notice() {
        let (_tmp, dir) = seeded("h3-traced-nx").await;
        let r = req(
            &dir,
            vec!["/nonexistent/hylla-traced-run-never-execs"],
            1_000,
        );
        let (tx, rx) = oneshot::channel();
        let traced = SpawnEngine::new(1)
            .run_traced(
                r,
                Box::new(RawLineParser),
                CancellationToken::new(),
                Some(tx),
            )
            .await;
        assert!(
            matches!(traced.result, Err(SpawnError::Spawn { .. })),
            "got {:?}",
            traced.result
        );
        assert_eq!(traced.fate, ChildFate::NeverSpawned);
        assert!(
            rx.await.is_err(),
            "the sender is dropped unfired, never sent"
        );
    }

    /// Never spawned: a cancel while queued for a permit. Fails if a queued cancel
    /// reads as a spawned child, or if it fires the notice.
    #[tokio::test]
    async fn traced_queued_cancel_never_spawns() {
        let engine = SpawnEngine::new(1);
        let marks = tempfile::tempdir().expect("marker tempdir");
        let marker = marks.path().join("blocker-started");

        // If the test fails early, the blocker's task is dropped with the runtime and
        // kill_on_drop ends its leader.
        let (_tmp0, d0) = seeded("h3-traced-q-blocker").await;
        let cancel0 = CancellationToken::new();
        let (e0, c0) = (engine.clone(), cancel0.clone());
        let script0 = format!(": > '{}'; exec sleep 20", marker.display());
        let blocker = tokio::spawn(async move {
            let _tmp0 = _tmp0;
            let r = req(&d0, vec!["sh", "-c", &script0], 30_000);
            e0.run(r, Box::new(RawLineParser), c0).await
        });
        wait_until("blocker holds the permit", || marker.exists()).await;

        let (_tmp1, d1) = seeded("h3-traced-q-queued").await;
        let cancel1 = CancellationToken::new();
        let (e1, c1) = (engine.clone(), cancel1.clone());
        let (tx, rx) = oneshot::channel();
        let queued = tokio::spawn(async move {
            let _tmp1 = _tmp1;
            let r = req(&d1, vec!["sh", "-c", "true"], 600_000);
            e1.run_traced(r, Box::new(RawLineParser), c1, Some(tx))
                .await
        });
        wait_until("second run counted as queued", || engine.queued() == 1).await;

        cancel1.cancel();
        let traced = tokio::time::timeout(RENDEZVOUS_DEADLINE, queued)
            .await
            .expect("queued cancel returns while the permit is still held")
            .expect("join queued");
        let out = traced.result.expect("a queued cancel is an outcome");
        assert_eq!(out.status, OutcomeStatus::Cancelled);
        assert_eq!(traced.fate, ChildFate::NeverSpawned);
        assert!(rx.await.is_err(), "a queued cancel never sends the notice");

        cancel0.cancel();
        let out0 = tokio::time::timeout(RENDEZVOUS_DEADLINE, blocker)
            .await
            .expect("cancelled blocker returns")
            .expect("join blocker")
            .expect("blocker run");
        assert_eq!(out0.status, OutcomeStatus::Cancelled);
    }

    /// Leader reaped: a clean exit. Fails if the plain exit path does not record the
    /// reap, or if the notice is not sent after the spawn.
    #[tokio::test]
    async fn traced_clean_exit_reaps_the_leader_and_sends_the_notice() {
        let (_tmp, dir) = seeded("h3-traced-ok").await;
        let r = req(&dir, vec!["sh", "-c", "exit 0"], 10_000);
        let (tx, rx) = oneshot::channel();
        let traced = SpawnEngine::new(1)
            .run_traced(
                r,
                Box::new(RawLineParser),
                CancellationToken::new(),
                Some(tx),
            )
            .await;
        let out = traced.result.expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(traced.fate, ChildFate::LeaderReaped);
        assert!(rx.await.is_ok(), "the spawn notice was sent");
    }

    /// Leader reaped: a deadline forces the tree kill. Fails if the bounded reap after
    /// a teardown does not record the reap.
    #[tokio::test]
    async fn traced_timeout_reaps_the_leader_after_the_tree_kill() {
        let (_tmp, dir) = seeded("h3-traced-timeout").await;
        let r = req(&dir, vec!["sh", "-c", "exec sleep 20"], 300);
        let (tx, rx) = oneshot::channel();
        let traced = SpawnEngine::new(1)
            .run_traced(
                r,
                Box::new(RawLineParser),
                CancellationToken::new(),
                Some(tx),
            )
            .await;
        let out = traced.result.expect("run");
        assert_eq!(out.status, OutcomeStatus::TimedOut);
        assert_eq!(traced.fate, ChildFate::LeaderReaped);
        assert!(rx.await.is_ok(), "the spawn notice was sent");
    }

    /// Unconfirmed: the reap bound runs out. No real leader outlives its SIGKILL for
    /// the 5 s bound, so this drives the bounded reap that run_traced calls. Fails if
    /// a reap that ran out marks the leader reaped, or a real reap does not.
    #[tokio::test]
    async fn reap_bound_running_out_leaves_the_fate_unconfirmed() {
        let (_tmp, dir) = seeded("h3-traced-reap-timeout").await;
        let r = req(&dir, vec!["sleep", "20"], 10_000);
        // The test owns this handle; if it fails early, kill_on_drop ends the child.
        let mut child = build_command(&r).spawn().expect("spawn sleep");

        // run_inner sets this right after the spawn.
        let mut fate = ChildFate::Unconfirmed;
        let err = bounded_reap(
            &mut child,
            Duration::from_millis(100),
            "cancelled",
            &mut fate,
        )
        .await
        .expect_err("a live unsignalled child must not reap within 100ms");
        assert!(matches!(err, SpawnError::ReapTimeout { .. }), "got {err:?}");
        assert_eq!(fate, ChildFate::Unconfirmed);

        child.start_kill().expect("kill the still-unreaped child");
        bounded_reap(&mut child, Duration::from_secs(5), "cancelled", &mut fate)
            .await
            .expect("reap after the kill");
        assert_eq!(fate, ChildFate::LeaderReaped);
    }

    /// run returns what run_traced's result holds. Fails if run drifts from
    /// run_traced on a success or on an error.
    #[tokio::test]
    async fn run_returns_what_run_traced_result_holds() {
        let engine = SpawnEngine::new(1);
        let (_tmp, dir) = seeded("h3-traced-same").await;
        let script = "printf 'one\\n'; printf 'two\\n' >&2; exit 3";
        let plain = engine
            .run(
                req(&dir, vec!["sh", "-c", script], 10_000),
                Box::new(RawLineParser),
                CancellationToken::new(),
            )
            .await
            .expect("run");
        let traced = engine
            .run_traced(
                req(&dir, vec!["sh", "-c", script], 10_000),
                Box::new(RawLineParser),
                CancellationToken::new(),
                None,
            )
            .await
            .result
            .expect("run_traced");
        // Wall-clock duration differs between two runs; every other field must match.
        let traced = RunOutcome {
            duration_ms: plain.duration_ms,
            ..traced
        };
        assert_eq!(plain, traced);

        let mut empty = req(&dir, vec!["sh"], 1_000);
        empty.argv.clear();
        let plain_err = engine
            .run(
                empty.clone(),
                Box::new(RawLineParser),
                CancellationToken::new(),
            )
            .await
            .unwrap_err();
        let traced_err = engine
            .run_traced(
                empty,
                Box::new(RawLineParser),
                CancellationToken::new(),
                None,
            )
            .await
            .result
            .unwrap_err();
        assert!(
            matches!(plain_err, SpawnError::EmptyArgv),
            "got {plain_err:?}"
        );
        assert!(
            matches!(traced_err, SpawnError::EmptyArgv),
            "got {traced_err:?}"
        );
    }

    /// SIGKILL-on-drop guard for the `setsid`-escaped test pid. WHY a drop guard
    /// (not a plain post-hoc kill): the escaped process is already running by
    /// the time its pid is parsed off the transcript, and several fallible
    /// assertions follow — a panicking one must still kill it via unwind. The
    /// constructor ALSO signals immediately (not only on drop) so the
    /// happy-path poll loop observes the reap promptly instead of waiting for
    /// scope exit; the `Drop` impl is then a harmless idempotent backstop.
    #[cfg(target_os = "linux")]
    struct EscapedPidGuard(i32);

    #[cfg(target_os = "linux")]
    impl EscapedPidGuard {
        fn new(pid: i32) -> Self {
            // SAFETY: pure FFI signal delivery on a pid we just parsed off our
            // own transcript; ESRCH (already dead) is a tolerated no-op.
            unsafe { libc::kill(pid, libc::SIGKILL) };
            Self(pid)
        }
    }

    #[cfg(target_os = "linux")]
    impl Drop for EscapedPidGuard {
        fn drop(&mut self) {
            // SAFETY: same as `new` — idempotent re-signal, ESRCH tolerated.
            unsafe { libc::kill(self.0, libc::SIGKILL) };
        }
    }

    /// Acceptance-(5): the documented `setsid` process-group ESCAPE. A descendant
    /// `setsid`s into a NEW session/group (structurally escaping our `killpg` on
    /// the leader's pgid) and keeps the stdout write end open via `exec sleep`, so
    /// the post-teardown drain never EOFs. The run must still terminate — bounded
    /// and fail-loud with [`SpawnError::DrainTimeout`], NEVER hanging. Cleanup
    /// targets ONLY the escaped pid recorded on the transcript (never a pattern).
    ///
    /// `#[cfg(target_os = "linux")]`: this does NOT run on the macOS dev host — it
    /// compiles under cfg and is the documented Linux runtime follow-up. Elapses
    /// after `POST_KILL_DRAIN_TIMEOUT` (~10s), so it is Linux-CI-only by design.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn setsid_descendant_escape_is_bounded_by_drain_timeout() {
        let (_tmp, dir) = seeded("h3-setsid-escape").await;
        // Inner sh prints its own pid, then `exec`s sleep (same pid) so the escaped
        // process is pgrep-identifiable AND holds fd1 (our stdout pipe) open. The
        // leader `sleep 90` outlives the 300ms deadline ⇒ tree_kill path.
        let script = "setsid sh -c 'echo escaped=$$; exec sleep 98777' & sleep 90".to_string();
        let r = req(&dir, vec!["sh", "-c", &script], 300);

        let run_result = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await;

        // Recover the escaped pid from the verbatim transcript (events are empty
        // on the DrainTimeout error path) and arm cleanup BEFORE any of the
        // fallible assertions below. WHY: the escaped `sleep 98777` (~27h) is
        // already running by the time `run()` returned above — a panicking
        // `assert!`/`expect` from here on must still SIGKILL it via unwind,
        // never leak it on a failed-assertion CI run.
        let transcript = tokio::fs::read_to_string(dir.transcript().as_std_path())
            .await
            .unwrap_or_default();
        let escaped: Option<i32> = transcript.lines().find_map(|l| {
            l.strip_prefix("escaped=")
                .and_then(|s| s.trim().parse().ok())
        });
        let _cleanup = escaped.map(EscapedPidGuard::new);

        let err =
            run_result.expect_err("setsid escapee holding the pipe must bound via DrainTimeout");
        assert!(matches!(err, SpawnError::DrainTimeout), "got {err:?}");
        let escaped = escaped.expect("escaped pid recorded on transcript");

        // Confirm the recorded pid is gone. `EscapedPidGuard::new` above already
        // issued a synchronous SIGKILL, so this just polls for the reap.
        wait_pid_gone(escaped, "escaped setsid descendant").await;
    }

    #[tokio::test]
    async fn empty_argv_is_rejected() {
        let (_tmp, dir) = seeded("h3-empty").await;
        let mut r = req(&dir, vec!["sh"], 1_000);
        r.argv.clear();
        let err = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .unwrap_err();
        assert!(matches!(err, SpawnError::EmptyArgv), "got {err:?}");
    }

    #[tokio::test]
    async fn zero_timeout_is_rejected() {
        let (_tmp, dir) = seeded("h3-zero").await;
        let r = req(&dir, vec!["sh", "-c", "true"], 0);
        let err = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .unwrap_err();
        assert!(matches!(err, SpawnError::ZeroTimeout), "got {err:?}");
    }

    #[tokio::test]
    async fn missing_program_is_a_spawn_error() {
        let (_tmp, dir) = seeded("h3-nx").await;
        let r = req(&dir, vec!["definitely_not_a_real_binary_hylla_h3"], 1_000);
        let err = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .unwrap_err();
        assert!(matches!(err, SpawnError::Spawn { .. }), "got {err:?}");
    }

    #[tokio::test]
    async fn no_final_newline_still_yields_the_last_line() {
        let (_tmp, dir) = seeded("h3-partial").await;
        let r = req(&dir, vec!["sh", "-c", "printf 'solo'"], 10_000);
        let out = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(
            out.events,
            vec![RunEvent::Raw {
                value: serde_json::json!({ "line": "solo" })
            }]
        );
        // Transcript keeps the exact bytes (no trailing newline).
        let bytes = tokio::fs::read(dir.transcript().as_std_path())
            .await
            .expect("read");
        assert_eq!(bytes, b"solo");
    }

    #[tokio::test]
    async fn failing_child_surfaces_its_own_stderr_and_leaves_the_transcript_empty() {
        let (_tmp, dir) = seeded("h3-stderr").await;
        let marker = "hylla_h3_stderr_marker_zzz";
        let script = format!("printf '%s\\n' '{marker}' >&2; exit 3");
        let r = req(&dir, vec!["sh", "-c", &script], 10_000);
        let out = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .expect("run");

        assert_eq!(out.status, OutcomeStatus::Failed);
        assert_eq!(out.exit_code, Some(3));
        assert_eq!(out.stderr.text, format!("{marker}\n"));
        assert_eq!(
            out.stderr.truncated_bytes, 0,
            "a whole capture must report zero dropped bytes, not infer it"
        );

        let bytes = tokio::fs::read(dir.transcript().as_std_path())
            .await
            .expect("read transcript");
        assert!(
            bytes.is_empty(),
            "stderr must never reach the transcript: {bytes:?}"
        );
        // The diagnostic is a carrier, never a fabricated event feeding
        // classify_exit's exit-zero cross-check.
        assert!(out.events.is_empty(), "events: {:?}", out.events);
    }

    /// The capture surfaces the child's OWN stream only. A resolved API key
    /// rides in the spawn env, so rendering the env alongside the diagnostic
    /// would disclose it.
    #[tokio::test]
    async fn stderr_capture_never_renders_the_spawn_env() {
        let (_tmp, dir) = seeded("h3-stderr-secret").await;
        let mut r = req(
            &dir,
            vec!["sh", "-c", "printf 'boom\\n' >&2; exit 5"],
            10_000,
        );
        r.env.insert(
            "ANTHROPIC_API_KEY".to_string(),
            SYNTHETIC_SECRET.to_string(),
        );
        let out = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .expect("run");

        assert_eq!(out.stderr.text, "boom\n");
        let rendered = format!("{out:?}");
        assert!(
            !rendered.contains(SYNTHETIC_SECRET),
            "env value reached the outcome: {rendered}"
        );
        assert!(
            !rendered.contains("/usr/bin:/bin"),
            "env value reached the outcome: {rendered}"
        );
    }

    /// The bound announces itself: a child emitting past [`STDERR_TAIL_LIMIT`]
    /// keeps the TAIL and REPORTS the dropped byte count — a silent cap here
    /// would be the same defect with a nicer buffer size.
    #[tokio::test]
    async fn oversized_stderr_keeps_the_tail_and_reports_the_dropped_bytes() {
        let (_tmp, dir) = seeded("h3-stderr-bound").await;
        let filler = 200_000usize;
        let tail_marker = "hylla_h3_stderr_tail_zzz";
        // `yes` is unbounded; head bounds it, so the child emits a known count.
        let script =
            format!("yes x | head -c {filler} >&2; printf '%s\\n' '{tail_marker}' >&2; exit 4");
        let r = req(&dir, vec!["sh", "-c", &script], 10_000);
        let out = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .expect("run");

        assert_eq!(out.status, OutcomeStatus::Failed);
        assert_eq!(out.exit_code, Some(4));
        assert!(
            out.stderr.text.ends_with(&format!("{tail_marker}\n")),
            "tail retained, not head: {:?}",
            out.stderr.text
        );
        assert!(
            out.stderr.text.len() <= STDERR_TAIL_LIMIT,
            "capture exceeded its bound: {}",
            out.stderr.text.len()
        );
        let emitted = (filler + tail_marker.len() + 1) as u64;
        assert_eq!(
            out.stderr.truncated_bytes,
            emitted - out.stderr.text.len() as u64,
            "dropped count must reconcile with what the child emitted"
        );
    }

    #[tokio::test]
    async fn env_is_cleared_not_inherited() {
        let (_tmp, dir) = seeded("h3-env").await;
        // Child prints $HYLLA_LEAK. We set a marker in the PARENT process env, do
        // NOT pass it in the request env, and assert the child saw nothing.
        // SAFETY: single-threaded assertion window; value removed after spawn.
        unsafe { std::env::set_var("HYLLA_LEAK", "SHOULD_NOT_APPEAR") };
        let r = req(
            &dir,
            vec!["sh", "-c", "printf '[%s]' \"$HYLLA_LEAK\""],
            10_000,
        );
        let out = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .expect("run");
        unsafe { std::env::remove_var("HYLLA_LEAK") };

        let bytes = tokio::fs::read(dir.transcript().as_std_path())
            .await
            .expect("read");
        // env_clear ⇒ HYLLA_LEAK unset in the child ⇒ empty expansion.
        assert_eq!(bytes, b"[]", "child must not inherit parent env");
        assert_eq!(out.status, OutcomeStatus::Success);
    }

    /// A request running `script` under `sh` with the given transcript options. The
    /// deadline only turns a hang (a child blocked on a full pipe) into a loud
    /// `TimedOut`; no assertion depends on how fast the host is.
    fn opts_req(dir: &SeededRunDir, script: &str, output: TranscriptOptions) -> SpawnRequest {
        let mut r = req(dir, vec!["sh", "-c", script], 60_000);
        r.output = output;
        r
    }

    /// Run `r` through `run_captured`; return the outcome, the counts and the file.
    async fn run_capturing(
        dir: &SeededRunDir,
        r: SpawnRequest,
    ) -> (RunOutcome, TranscriptCapture, Vec<u8>) {
        let captured = SpawnEngine::new(1)
            .run_captured(r, Box::new(RawLineParser), CancellationToken::new(), None)
            .await;
        let out = captured.traced.result.expect("run");
        let bytes = tokio::fs::read(dir.transcript().as_std_path())
            .await
            .expect("read transcript");
        (out, captured.capture, bytes)
    }

    #[tokio::test]
    async fn both_options_off_keep_stderr_out_of_the_transcript() {
        let (_tmp, dir) = seeded("eo-off").await;
        let r = opts_req(
            &dir,
            "printf 'out\\n'; printf 'err\\n' >&2",
            TranscriptOptions::default(),
        );
        let (out, capture, bytes) = run_capturing(&dir, r).await;

        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(bytes, b"out\n");
        assert_eq!(out.stderr.text, "err\n");
        assert_eq!(
            capture,
            TranscriptCapture {
                bytes_written: 4,
                bytes_seen: 4,
                cut: false,
            }
        );
    }

    #[tokio::test]
    async fn stderr_option_writes_both_streams_into_the_transcript_in_their_own_order() {
        let (_tmp, dir) = seeded("eo-stderr").await;
        let script = "i=0; while [ $i -lt 200 ]; do \
                      printf 'o%d\\n' $i; printf 'e%d\\n' $i >&2; i=$((i+1)); done";
        let r = opts_req(
            &dir,
            script,
            TranscriptOptions {
                stderr_into_transcript: true,
                byte_cap: None,
            },
        );
        let (out, capture, bytes) = run_capturing(&dir, r).await;

        assert_eq!(out.status, OutcomeStatus::Success);
        let text = String::from_utf8(bytes.clone()).expect("utf8 transcript");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 400, "every line of both streams: {text}");
        let expect_o: Vec<String> = (0..200).map(|i| format!("o{i}")).collect();
        let expect_e: Vec<String> = (0..200).map(|i| format!("e{i}")).collect();
        let got_o: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| l.starts_with('o'))
            .collect();
        let got_e: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| l.starts_with('e'))
            .collect();
        assert_eq!(got_o, expect_o, "stdout keeps its own order");
        assert_eq!(got_e, expect_e, "stderr keeps its own order");

        // The tail is filled as when the option is off; the parser sees stdout only.
        let tail: String = expect_e.iter().map(|l| format!("{l}\n")).collect();
        assert_eq!(out.stderr.text, tail);
        assert_eq!(out.stderr.truncated_bytes, 0);
        let parsed: Vec<RunEvent> = expect_o
            .iter()
            .map(|l| RunEvent::Raw {
                value: serde_json::json!({ "line": l }),
            })
            .collect();
        assert_eq!(out.events, parsed);

        let len = bytes.len() as u64;
        assert_eq!(
            capture,
            TranscriptCapture {
                bytes_written: len,
                bytes_seen: len,
                cut: false,
            }
        );
    }

    /// A child writes 1 MiB to each stream against a small cap. It can only exit
    /// by itself if the engine went on reading both pipes past the cap: a pipe
    /// holds far less than 1 MiB, so a stopped reader leaves it blocked until the
    /// deadline, which reads as `TimedOut`.
    #[tokio::test]
    async fn cap_cuts_the_file_and_the_child_is_drained_to_its_end() {
        let (_tmp, dir) = seeded("eo-cap").await;
        let mib: u64 = 1024 * 1024;
        let cap: u64 = 1000;
        let script = format!("yes a | head -c {mib}; yes b | head -c {mib} >&2");
        let r = opts_req(
            &dir,
            &script,
            TranscriptOptions {
                stderr_into_transcript: true,
                byte_cap: Some(cap),
            },
        );
        let (out, capture, bytes) = run_capturing(&dir, r).await;

        assert_eq!(
            out.status,
            OutcomeStatus::Success,
            "the child exited by itself"
        );
        assert_eq!(bytes.len() as u64, cap, "a cut file holds exactly the cap");
        assert_eq!(
            capture,
            TranscriptCapture {
                bytes_written: cap,
                bytes_seen: 2 * mib,
                cut: true,
            }
        );
        // The tail still holds the end of stderr, as with no cap.
        assert!(out.stderr.text.ends_with("b\n"), "{:?}", out.stderr.text);
        assert_eq!(
            out.stderr.truncated_bytes + out.stderr.text.len() as u64,
            mib
        );
    }

    #[tokio::test]
    async fn cap_not_reached_is_not_cut() {
        let (_tmp, dir) = seeded("eo-cap-room").await;
        let r = opts_req(
            &dir,
            "printf 'hello\\n'; printf 'x\\n' >&2",
            TranscriptOptions {
                stderr_into_transcript: true,
                byte_cap: Some(1_000_000),
            },
        );
        let (out, capture, bytes) = run_capturing(&dir, r).await;

        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(bytes.len(), 8, "{bytes:?}");
        assert_eq!(
            capture,
            TranscriptCapture {
                bytes_written: 8,
                bytes_seen: 8,
                cut: false,
            }
        );
    }

    #[tokio::test]
    async fn a_chunk_crossing_the_cap_is_cut_at_the_cap() {
        let (_tmp, dir) = seeded("eo-cross").await;
        let r = opts_req(
            &dir,
            "printf 'abcdefghij'",
            TranscriptOptions {
                stderr_into_transcript: false,
                byte_cap: Some(4),
            },
        );
        let (out, capture, bytes) = run_capturing(&dir, r).await;

        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(bytes, b"abcd");
        assert_eq!(
            capture,
            TranscriptCapture {
                bytes_written: 4,
                bytes_seen: 10,
                cut: true,
            }
        );
    }

    /// The same rule at the sink, with chunk edges fixed by the test rather than by
    /// how the pipe was read: the second chunk crosses the cap and is cut there, and
    /// a chunk past the cap writes nothing.
    #[tokio::test]
    async fn sink_cuts_the_crossing_chunk_at_the_cap() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("t");
        let file = tokio::fs::File::create(&path).await.expect("create");
        let sink = TranscriptSink::new(file, Some(5));
        sink.write_chunk(b"abc").await.expect("write");
        sink.write_chunk(b"defg").await.expect("write");
        sink.write_chunk(b"hi").await.expect("write");
        sink.flush().await.expect("flush");

        assert_eq!(tokio::fs::read(&path).await.expect("read"), b"abcde");
        assert_eq!(
            sink.capture(),
            TranscriptCapture {
                bytes_written: 5,
                bytes_seen: 9,
                cut: true,
            }
        );
    }

    /// Output that fills the cap exactly is not cut; the next byte is.
    #[tokio::test]
    async fn sink_filled_to_the_cap_exactly_is_not_cut() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("t");
        let file = tokio::fs::File::create(&path).await.expect("create");
        let sink = TranscriptSink::new(file, Some(4));
        sink.write_chunk(b"ab").await.expect("write");
        sink.write_chunk(b"cd").await.expect("write");
        sink.flush().await.expect("flush");

        assert_eq!(tokio::fs::read(&path).await.expect("read"), b"abcd");
        assert_eq!(
            sink.capture(),
            TranscriptCapture {
                bytes_written: 4,
                bytes_seen: 4,
                cut: false,
            }
        );

        sink.write_chunk(b"e").await.expect("write");
        sink.flush().await.expect("flush");
        assert_eq!(tokio::fs::read(&path).await.expect("read"), b"abcd");
        assert_eq!(
            sink.capture(),
            TranscriptCapture {
                bytes_written: 4,
                bytes_seen: 5,
                cut: true,
            }
        );
    }

    #[tokio::test]
    async fn parser_gets_every_stdout_line_when_the_file_is_cut() {
        let (_tmp, dir) = seeded("eo-parse").await;
        let script = "i=0; while [ $i -lt 1000 ]; do echo \"line $i\"; i=$((i+1)); done";
        let r = opts_req(
            &dir,
            script,
            TranscriptOptions {
                stderr_into_transcript: false,
                byte_cap: Some(16),
            },
        );
        let (out, capture, bytes) = run_capturing(&dir, r).await;

        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(bytes, b"line 0\nline 1\nli");
        assert!(capture.cut);
        assert_eq!(capture.bytes_written, 16);
        let parsed: Vec<RunEvent> = (0..1000)
            .map(|i| RunEvent::Raw {
                value: serde_json::json!({ "line": format!("line {i}") }),
            })
            .collect();
        assert_eq!(out.events, parsed);
    }

    /// The null-signal reading's rule, on the seam: only `ESRCH` reads as empty; success,
    /// `EPERM`, another errno and an error with no errno do not; a group id that is not
    /// positive is never read. Then the real call: our own group holds this process, and no
    /// group has the id `i32::MAX`. Fails if any answer but `ESRCH` reads as empty, or a
    /// non-positive id reaches the call.
    #[test]
    fn only_esrch_reads_as_an_empty_group() {
        fn answer(code: i32) -> impl FnOnce(i32) -> std::io::Result<()> {
            move |_| Err(std::io::Error::from_raw_os_error(code))
        }
        let not_proven = GroupSeen::NotProvenEmpty;
        assert_eq!(
            read_group_with(42, |_| Ok(())),
            not_proven,
            "a member lives"
        );
        assert_eq!(
            read_group_with(42, answer(libc::EPERM)),
            not_proven,
            "EPERM"
        );
        assert_eq!(
            read_group_with(42, answer(libc::EINVAL)),
            not_proven,
            "EINVAL"
        );
        let no_errno = |_: i32| Err::<(), _>(std::io::Error::other("no errno"));
        assert_eq!(read_group_with(42, no_errno), not_proven, "no errno");
        assert_eq!(read_group_with(42, answer(libc::ESRCH)), GroupSeen::Empty);
        for pgid in [0, -1, i32::MIN] {
            let read = read_group_with(pgid, |_| panic!("group id {pgid} must never be read"));
            assert_eq!(read, not_proven, "group id {pgid}");
        }

        // SAFETY: `getpgrp` is a pure FFI status read, no memory hazard.
        let own = unsafe { libc::getpgrp() };
        assert_eq!(
            read_group(own),
            not_proven,
            "our own group holds this process"
        );
        assert_eq!(
            read_group(i32::MAX),
            GroupSeen::Empty,
            "no group has this id"
        );
    }

    /// How many times [`counted_real_read`] ran. Only the control test reads it.
    static CONTROL_READS: AtomicUsize = AtomicUsize::new(0);

    /// The real group reading, counted.
    fn counted_real_read(pgid: i32) -> GroupSeen {
        CONTROL_READS.fetch_add(1, Ordering::SeqCst);
        read_group(pgid)
    }

    /// The control: a child that leaves no descendant. The leader is reaped, the group reads
    /// empty at the first read, and the run pays no settle wait. Fails if the engine reads
    /// the group more than once here, or reports the end or the fate otherwise.
    #[tokio::test]
    async fn a_clean_exit_with_no_descendant_is_seen_empty_at_one_read() {
        let (_tmp, dir) = seeded("b1-control").await;
        let r = req(&dir, vec!["sh", "-c", "exit 0"], 10_000);
        let captured = SpawnEngine::new(1)
            .with_group_reader(counted_real_read)
            .run_captured(r, Box::new(RawLineParser), CancellationToken::new(), None)
            .await;

        let out = captured.traced.result.expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(captured.traced.fate, ChildFate::LeaderReaped);
        assert_eq!(
            captured.end,
            ChildEnd {
                leader_reaped: true,
                group: GroupSeen::Empty,
            }
        );
        assert_eq!(
            CONTROL_READS.load(Ordering::SeqCst),
            1,
            "one read, no settle"
        );
    }

    /// Shell text for a leader that starts a helper in its own group and exits 0 once the
    /// helper is up. The helper points its stdout and stderr away from the run's pipes,
    /// marks `up`, lives `secs` by itself, then marks `bye` and ends. It ends on its
    /// own, so nothing ever needs to signal it.
    fn leader_leaving_a_helper(up: &std::path::Path, bye: &std::path::Path, secs: u32) -> String {
        format!(
            "( exec >/dev/null 2>&1; : > '{up}'; sleep {secs}; : > '{bye}' ) & \
             while test ! -e '{up}'; do sleep 0.01; done; exit 0",
            up = up.display(),
            bye = bye.display(),
        )
    }

    /// A clean exit that leaves a living helper in the group: the run returns `Ok` at the
    /// settle bound, says the leader was reaped and the group was not proven empty, and the
    /// helper lives to its own end. Fails if the engine signals the group after the reap (the
    /// helper then dies before it marks `bye`), reads the group as empty, or waits for the
    /// helper to end.
    #[tokio::test]
    async fn a_clean_exit_leaves_a_living_helper_alone_and_reports_it() {
        let (_tmp, dir) = seeded("b1-helper").await;
        let marks = tempfile::tempdir().expect("marks tempdir");
        let (up, bye) = (marks.path().join("up"), marks.path().join("bye"));
        let script = leader_leaving_a_helper(&up, &bye, 5);
        let r = req(&dir, vec!["sh", "-c", &script], 60_000);
        let captured = SpawnEngine::new(1)
            .with_exit_settle(Duration::from_millis(200))
            .run_captured(r, Box::new(RawLineParser), CancellationToken::new(), None)
            .await;

        let out = captured.traced.result.expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(captured.traced.fate, ChildFate::Unconfirmed);
        assert_eq!(
            captured.end,
            ChildEnd {
                leader_reaped: true,
                group: GroupSeen::NotProvenEmpty,
            }
        );
        assert!(up.exists(), "the helper was up before the leader exited");
        assert!(
            !bye.exists(),
            "the run returned while the helper still lived"
        );
        // Nothing signalled the helper: it reaches its own end, which is also the cleanup.
        wait_until("the helper marks bye by itself", || bye.exists()).await;
    }

    /// When [`never_empty_timed`] read the group. Only the bound test reads it.
    static BOUND_READS: std::sync::Mutex<Vec<std::time::Instant>> =
        std::sync::Mutex::new(Vec::new());

    /// Scripted: the group never reads empty. Each read's time is kept.
    fn never_empty_timed(_pgid: i32) -> GroupSeen {
        BOUND_READS
            .lock()
            .expect("bound reads lock")
            .push(std::time::Instant::now());
        GroupSeen::NotProvenEmpty
    }

    /// The settle bound ends the wait: with the reading scripted to "not proven" for good,
    /// a clean run returns once the injected bound has passed, with the group not proven
    /// empty. Fails if the settle never runs (the reads span less than the bound), if the
    /// injected bound is ignored for the 2 s default or a longer one, or if such a group is
    /// called empty.
    #[tokio::test]
    async fn the_settle_bound_ends_the_wait() {
        let (_tmp, dir) = seeded("b1-bound").await;
        let bound = Duration::from_millis(150);
        let r = req(&dir, vec!["sh", "-c", "exit 0"], 10_000);
        let engine = SpawnEngine::new(1)
            .with_exit_settle(bound)
            .with_group_reader(never_empty_timed);
        let started = Instant::now();
        let captured = tokio::time::timeout(
            RENDEZVOUS_DEADLINE,
            engine.run_captured(r, Box::new(RawLineParser), CancellationToken::new(), None),
        )
        .await
        .expect("the settle wait has a bound");

        let took = started.elapsed();
        assert!(took >= bound, "returned before the bound: {took:?}");
        assert!(
            took < EXIT_SETTLE_TIMEOUT,
            "the injected bound did not end the wait: {took:?}"
        );
        let reads = BOUND_READS.lock().expect("bound reads lock").clone();
        assert!(
            reads.len() >= 2,
            "the settle never read the group: {reads:?}"
        );
        let span = reads[reads.len() - 1].duration_since(reads[0]);
        assert!(span >= bound, "the reads ended before the bound: {span:?}");
        let out = captured.traced.result.expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(captured.traced.fate, ChildFate::Unconfirmed);
        assert_eq!(
            captured.end,
            ChildEnd {
                leader_reaped: true,
                group: GroupSeen::NotProvenEmpty,
            }
        );
    }

    /// How many times [`never_empty_counted`] ran. Only the cancel test reads it.
    static CANCEL_READS: AtomicUsize = AtomicUsize::new(0);

    /// Scripted: the group never reads empty. Each read is counted.
    fn never_empty_counted(_pgid: i32) -> GroupSeen {
        CANCEL_READS.fetch_add(1, Ordering::SeqCst);
        GroupSeen::NotProvenEmpty
    }

    /// A cancel during the settle wait ends it at once, with the group not proven empty, and
    /// a bound over the drain bound is cut to it. Fails if the settle ignores `cancel` (the
    /// run then waits out the whole bound) or calls such a group empty.
    #[tokio::test]
    async fn a_cancel_ends_the_settle_wait() {
        let clamped = SpawnEngine::new(1).with_exit_settle(Duration::MAX);
        assert_eq!(
            clamped.exit_settle, POST_KILL_DRAIN_TIMEOUT,
            "the bound is cut"
        );
        let (_tmp, dir) = seeded("b1-settle-cancel").await;
        let r = req(&dir, vec!["sh", "-c", "exit 0"], 60_000);
        let engine = SpawnEngine::new(1)
            .with_exit_settle(POST_KILL_DRAIN_TIMEOUT)
            .with_group_reader(never_empty_counted);
        let cancel = CancellationToken::new();
        let firer = cancel.clone();
        // The first read is on the exit arm; a second one means the settle wait has begun.
        let fire = tokio::spawn(async move {
            let settling = || CANCEL_READS.load(Ordering::SeqCst) >= 2;
            wait_until("the settle reads the group", settling).await;
            firer.cancel();
        });
        let started = Instant::now();
        let captured = engine
            .run_captured(r, Box::new(RawLineParser), cancel, None)
            .await;
        fire.await.expect("the cancel task");

        let took = started.elapsed();
        assert!(
            took < POST_KILL_DRAIN_TIMEOUT,
            "the cancel did not end the wait: {took:?}"
        );
        let out = captured.traced.result.expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(captured.traced.fate, ChildFate::Unconfirmed);
        assert_eq!(
            captured.end,
            ChildEnd {
                leader_reaped: true,
                group: GroupSeen::NotProvenEmpty,
            }
        );
    }

    /// How many times [`empty_on_the_fourth_read`] ran. Only one test reads it.
    static SETTLE_READS: AtomicUsize = AtomicUsize::new(0);

    /// Scripted: the group reads not empty three times, then empty.
    fn empty_on_the_fourth_read(_pgid: i32) -> GroupSeen {
        if SETTLE_READS.fetch_add(1, Ordering::SeqCst) < 3 {
            GroupSeen::NotProvenEmpty
        } else {
            GroupSeen::Empty
        }
    }

    /// A group first seen empty during the settle wait, inside the bound, proves the end:
    /// the run returns at that read. Fails if the wait stops reading early, reads on after
    /// an empty reading, or leaves the fate unconfirmed.
    #[tokio::test]
    async fn a_group_seen_empty_during_the_settle_proves_the_end() {
        let (_tmp, dir) = seeded("b1-settle-empty").await;
        let r = req(&dir, vec!["sh", "-c", "exit 0"], 10_000);
        let captured = SpawnEngine::new(1)
            .with_exit_settle(RENDEZVOUS_DEADLINE)
            .with_group_reader(empty_on_the_fourth_read)
            .run_captured(r, Box::new(RawLineParser), CancellationToken::new(), None)
            .await;

        let out = captured.traced.result.expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(captured.traced.fate, ChildFate::LeaderReaped);
        assert_eq!(
            captured.end,
            ChildEnd {
                leader_reaped: true,
                group: GroupSeen::Empty,
            }
        );
        assert_eq!(
            SETTLE_READS.load(Ordering::SeqCst),
            4,
            "three reads, then empty"
        );
    }

    /// Sets its flag when dropped, so a test can tell a forgotten value from a dropped one.
    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    /// A wait error on the exit arm: the child is forgotten, never dropped (so
    /// `kill_on_drop` cannot kill by its pid) and never signalled; the engine's count rises
    /// by one, shared with its clones; one warning line names the pid and the error; the run's
    /// error is `Io` carrying that error. Fails if the child is dropped, the count is not
    /// kept, the warning is missing, or the error is another.
    #[test]
    fn a_wait_error_forgets_the_child_counts_it_and_warns() {
        let engine = SpawnEngine::new(1);
        let mut lines: Vec<String> = Vec::new();
        let dropped = Arc::new(AtomicBool::new(false));
        let said = "the wait failed here";

        let err = on_wait_error(
            DropFlag(Arc::clone(&dropped)),
            Some(4242),
            std::io::Error::other(said),
            &engine.forgotten,
            &mut |line: String| lines.push(line),
        );
        let carried = matches!(&err, SpawnError::Io { source } if source.to_string() == said);
        assert!(carried, "{err:?}");
        assert!(!dropped.load(Ordering::SeqCst), "the child was dropped");
        assert_eq!(engine.forgotten_children(), 1);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("4242"), "{lines:?}");
        assert!(lines[0].contains("the wait failed here"), "{lines:?}");

        let clone = engine.clone();
        let _ = on_wait_error(
            DropFlag(Arc::new(AtomicBool::new(false))),
            None,
            std::io::Error::other("the wait failed again"),
            &clone.forgotten,
            &mut |line: String| lines.push(line),
        );
        assert_eq!(engine.forgotten_children(), 2, "clones share the count");
        assert_eq!(lines.len(), 2, "{lines:?}");
    }

    const WRITE_REFUSED: &str = "the transcript write was refused";
    const FLUSH_REFUSED: &str = "the transcript flush was refused";

    /// What a scripted transcript writer does with a flush.
    enum FlushDoes {
        Works,
        Fails,
        /// Never returns. The caller's bound is what ends the wait.
        Stalls,
        /// The first flush works; every later one never returns.
        StallsAfterFirst,
    }

    /// A transcript writer in the file's place: it keeps nothing, counts the writes it
    /// was asked for, and fails or stalls as scripted.
    struct ScriptedWriter {
        write_fails: bool,
        on_flush: FlushDoes,
        writes: Arc<AtomicUsize>,
        flushes: AtomicUsize,
    }

    impl tokio::io::AsyncWrite for ScriptedWriter {
        fn poll_write(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<std::io::Result<usize>> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            std::task::Poll::Ready(if self.write_fails {
                Err(std::io::Error::other(WRITE_REFUSED))
            } else {
                Ok(buf.len())
            })
        }

        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            match self.on_flush {
                FlushDoes::Works => std::task::Poll::Ready(Ok(())),
                FlushDoes::Fails => {
                    std::task::Poll::Ready(Err(std::io::Error::other(FLUSH_REFUSED)))
                }
                FlushDoes::Stalls => std::task::Poll::Pending,
                FlushDoes::StallsAfterFirst => {
                    if self.flushes.fetch_add(1, Ordering::SeqCst) == 0 {
                        std::task::Poll::Ready(Ok(()))
                    } else {
                        std::task::Poll::Pending
                    }
                }
            }
        }

        fn poll_shutdown(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<std::io::Result<()>> {
            std::task::Poll::Ready(Ok(()))
        }
    }

    fn scripted(write_fails: bool, on_flush: FlushDoes) -> ScriptedWriter {
        ScriptedWriter {
            write_fails,
            on_flush,
            writes: Arc::new(AtomicUsize::new(0)),
            flushes: AtomicUsize::new(0),
        }
    }

    /// Every write is taken. The first flush works; every later one never returns.
    fn stall_later_flushes(_file: tokio::fs::File) -> TranscriptWriter {
        Box::new(scripted(false, FlushDoes::StallsAfterFirst))
    }

    /// Every write fails; a flush works.
    fn refuse_writes(_file: tokio::fs::File) -> TranscriptWriter {
        Box::new(scripted(true, FlushDoes::Works))
    }

    /// Every write is taken; every flush fails.
    fn refuse_flushes(_file: tokio::fs::File) -> TranscriptWriter {
        Box::new(scripted(false, FlushDoes::Fails))
    }

    /// Run `r` through `run_captured` with `wrap` in place of the transcript file.
    async fn run_with_writer(r: SpawnRequest, wrap: TranscriptWrap) -> CapturedRun {
        SpawnEngine::new(1)
            .with_transcript_writer(wrap)
            .run_captured(r, Box::new(RawLineParser), CancellationToken::new(), None)
            .await
    }

    /// The text of the io error a run returned. Fails loud on any other result.
    fn io_error_text(result: &Result<RunOutcome, SpawnError>) -> String {
        match result {
            Err(SpawnError::Io { source }) => source.to_string(),
            other => panic!("expected an io error, got {other:?}"),
        }
    }

    /// More than a pipe holds, so the child cannot write it all unless its pipe is read on.
    const FLOOD_BYTES: u64 = 1024 * 1024;

    /// A transcript write fails while the child writes only to stderr, with stderr in the
    /// transcript. The run returns that error, and the child was read to its end and exited
    /// by itself. Fails if the stderr drain stops at the failed write: the pipe then closes,
    /// the child dies early on its next write and fewer bytes are seen.
    #[tokio::test]
    async fn a_failed_transcript_write_still_drains_a_child_that_writes_stderr() {
        let (_tmp, dir) = seeded("eo-write-fails-stderr").await;
        let r = opts_req(
            &dir,
            &format!("head -c {FLOOD_BYTES} /dev/zero >&2"),
            TranscriptOptions {
                stderr_into_transcript: true,
                byte_cap: None,
            },
        );
        let captured = run_with_writer(r, refuse_writes).await;

        assert_eq!(io_error_text(&captured.traced.result), WRITE_REFUSED);
        assert_eq!(
            captured.capture,
            TranscriptCapture {
                bytes_written: 0,
                bytes_seen: FLOOD_BYTES,
                cut: false,
            }
        );
        assert!(captured.end.leader_reaped, "{:?}", captured.end);
        assert_ne!(
            captured.end.group,
            GroupSeen::NotRead,
            "the deadline arm ran"
        );
    }

    /// The same for stdout: a failed transcript write does not stop the stdout drain.
    #[tokio::test]
    async fn a_failed_transcript_write_still_drains_a_child_that_writes_stdout() {
        let (_tmp, dir) = seeded("eo-write-fails-stdout").await;
        let r = opts_req(
            &dir,
            &format!("head -c {FLOOD_BYTES} /dev/zero"),
            TranscriptOptions::default(),
        );
        let captured = run_with_writer(r, refuse_writes).await;

        assert_eq!(io_error_text(&captured.traced.result), WRITE_REFUSED);
        assert_eq!(
            captured.capture,
            TranscriptCapture {
                bytes_written: 0,
                bytes_seen: FLOOD_BYTES,
                cut: false,
            }
        );
        assert!(captured.end.leader_reaped, "{:?}", captured.end);
        assert_ne!(
            captured.end.group,
            GroupSeen::NotRead,
            "the deadline arm ran"
        );
    }

    /// The stdout drain meets the failed write, and a helper the leader left running then
    /// writes to stderr, with stderr in the transcript. The helper starts only after the
    /// leader's stdout is whole, so the stdout drain is the one that meets the error. The
    /// run returns that error only after stderr was read to its end. Fails if the error from
    /// the stdout drain cuts the stderr drain short: fewer bytes are seen.
    #[tokio::test]
    async fn a_failed_write_met_on_stdout_still_drains_stderr_to_its_end() {
        let (_tmp, dir) = seeded("eo-write-fails-stdout-then-stderr").await;
        let r = opts_req(
            &dir,
            &format!("head -c {FLOOD_BYTES} /dev/zero; head -c {FLOOD_BYTES} /dev/zero >&2 &"),
            TranscriptOptions {
                stderr_into_transcript: true,
                byte_cap: None,
            },
        );
        let captured = run_with_writer(r, refuse_writes).await;

        assert_eq!(io_error_text(&captured.traced.result), WRITE_REFUSED);
        assert_eq!(
            captured.capture,
            TranscriptCapture {
                bytes_written: 0,
                bytes_seen: 2 * FLOOD_BYTES,
                cut: false,
            }
        );
        assert!(captured.end.leader_reaped, "{:?}", captured.end);
    }

    /// A transcript flush that fails is the run's error, and the counts still say what
    /// was handed to the writer.
    #[tokio::test]
    async fn a_failed_transcript_flush_is_the_runs_error() {
        let (_tmp, dir) = seeded("eo-flush-fails").await;
        let r = opts_req(&dir, "printf 'out\\n'", TranscriptOptions::default());
        let captured = run_with_writer(r, refuse_flushes).await;

        assert_eq!(io_error_text(&captured.traced.result), FLUSH_REFUSED);
        assert_eq!(
            captured.capture,
            TranscriptCapture {
                bytes_written: 4,
                bytes_seen: 4,
                cut: false,
            }
        );
    }

    /// The sink returns its first failed write once. After it the sink asks the writer for
    /// nothing, neither a write nor a flush, and still counts what it is given.
    #[tokio::test]
    async fn sink_writes_nothing_after_its_first_failed_write() {
        let writer = scripted(true, FlushDoes::Fails);
        let writes = Arc::clone(&writer.writes);
        let sink = TranscriptSink::new(writer, None);

        let err = sink.write_chunk(b"abc").await.expect_err("the write fails");
        assert_eq!(err.to_string(), WRITE_REFUSED);
        sink.write_chunk(b"de")
            .await
            .expect("a later chunk is dropped");
        sink.flush().await.expect("no flush is asked for");

        assert_eq!(writes.load(Ordering::SeqCst), 1);
        assert_eq!(
            sink.capture(),
            TranscriptCapture {
                bytes_written: 0,
                bytes_seen: 5,
                cut: false,
            }
        );
    }

    /// The bound a settle test passes. Small, since the bound is the thing under test.
    const SETTLE_BOUND: Duration = Duration::from_millis(20);

    /// The last flush never returns: the settle ends at its bound and still gives the
    /// counts. Fails, at the rendezvous deadline, if the settle waits for the flush.
    #[tokio::test]
    async fn settle_ends_at_its_bound_when_the_flush_never_returns() {
        let sink = TranscriptSink::new(scripted(false, FlushDoes::Stalls), None);
        sink.write_chunk(b"abc").await.expect("write");

        let capture = tokio::time::timeout(RENDEZVOUS_DEADLINE, sink.settle(SETTLE_BOUND))
            .await
            .expect("the settle ended at its bound");
        assert_eq!(
            capture,
            TranscriptCapture {
                bytes_written: 3,
                bytes_seen: 3,
                cut: false,
            }
        );
    }

    /// The same when the writer's lock is never free.
    #[tokio::test]
    async fn settle_ends_at_its_bound_when_the_lock_is_held() {
        let sink = TranscriptSink::new(scripted(false, FlushDoes::Works), None);
        sink.write_chunk(b"abc").await.expect("write");
        let held = sink.file.lock().await;

        let capture = tokio::time::timeout(RENDEZVOUS_DEADLINE, sink.settle(SETTLE_BOUND))
            .await
            .expect("the settle ended at its bound");
        drop(held);
        assert_eq!(
            capture,
            TranscriptCapture {
                bytes_written: 3,
                bytes_seen: 3,
                cut: false,
            }
        );
    }

    /// The flush after the run never returns: the run still ends, at the engine's settle
    /// bound, with its outcome and its counts. Fails, at the rendezvous deadline, if
    /// `run_captured` waits for that flush without a bound.
    #[tokio::test]
    async fn a_run_ends_at_the_settle_bound_when_its_last_flush_never_returns() {
        let (_tmp, dir) = seeded("eo-settle-stalls").await;
        let r = opts_req(&dir, "printf 'out\\n'", TranscriptOptions::default());
        let engine = SpawnEngine::new(1)
            .with_transcript_writer(stall_later_flushes)
            .with_settle_bound(SETTLE_BOUND);
        let run = engine.run_captured(r, Box::new(RawLineParser), CancellationToken::new(), None);
        let captured = tokio::time::timeout(RENDEZVOUS_DEADLINE, run)
            .await
            .expect("the run ended at its settle bound");

        let out = captured.traced.result.expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);
        assert_eq!(
            captured.capture,
            TranscriptCapture {
                bytes_written: 4,
                bytes_seen: 4,
                cut: false,
            }
        );
    }

    /// A deadline with stderr in the transcript: the run reads `TimedOut`, the leader is
    /// reaped, and the file, the counts, the parser and the stderr capture agree on what
    /// the child wrote before it was killed. The child writes one line to each stream as it
    /// starts, so each stream has at least one; no assertion depends on how many more.
    #[tokio::test]
    async fn a_timeout_with_stderr_in_the_transcript_keeps_what_both_streams_wrote() {
        let (_tmp, dir) = seeded("eo-timeout-stderr").await;
        let script = "while :; do printf 'o\\n'; printf 'e\\n' >&2; sleep 0.05; done";
        let mut r = opts_req(
            &dir,
            script,
            TranscriptOptions {
                stderr_into_transcript: true,
                byte_cap: None,
            },
        );
        r.timeout_ms = 500;
        let captured = SpawnEngine::new(1)
            .run_captured(r, Box::new(RawLineParser), CancellationToken::new(), None)
            .await;
        let out = captured.traced.result.expect("run");
        let bytes = tokio::fs::read(dir.transcript().as_std_path())
            .await
            .expect("read transcript");

        assert_eq!(out.status, OutcomeStatus::TimedOut);
        assert_eq!(captured.traced.fate, ChildFate::LeaderReaped);
        assert_eq!(
            captured.capture,
            TranscriptCapture {
                bytes_written: bytes.len() as u64,
                bytes_seen: bytes.len() as u64,
                cut: false,
            }
        );
        let text = String::from_utf8(bytes).expect("utf8");
        let out_lines = text.lines().filter(|line| *line == "o").count();
        let err_lines = text.lines().filter(|line| *line == "e").count();
        assert_eq!(out_lines + err_lines, text.lines().count(), "{text:?}");
        assert!(
            out_lines >= 1 && err_lines >= 1,
            "a stream wrote nothing: {text:?}"
        );
        assert_eq!(
            out.events.len(),
            out_lines,
            "the parser got every stdout line"
        );
        assert_eq!(out.stderr.text, "e\n".repeat(err_lines));
        assert_eq!(out.stderr.truncated_bytes, 0);
    }
}
