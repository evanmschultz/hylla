//! Headless spawn engine (INV-200).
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
//! - **Tree-kill.** The child is made leader of a fresh process group
//!   (`process_group(0)` → pgid == child pid). On timeout OR cooperative
//!   cancellation the ENTIRE group is signalled `SIGTERM`, then `SIGKILL` after a
//!   short grace — so orphaned descendants (a background `sleep`, an MCP server
//!   the harness forked) die with it, rather than leaking. (Caveat: a descendant
//!   that deliberately `setsid`/`setpgid`s itself into a NEW group leaves this
//!   group and structurally escapes `killpg` — an inherent process-group
//!   teardown limit, not covered here; §14.1 isolation assumes non-daemonizing
//!   children. Such an escapee that keeps a stdout write end open does NOT hang
//!   the run: the post-teardown drain is bounded and fails loud with
//!   [`SpawnError::DrainTimeout`]; the leader reap is separately bounded by
//!   [`SpawnError::ReapTimeout`]. A `#[cfg(target_os = "linux")]` test exercises
//!   this exact escape via a real `setsid` descendant — the runtime kill/reap of
//!   the escaped group is a documented Linux follow-up.) Signalling is the direct
//!   `killpg(2)` syscall (via `libc`) — portable across macOS + Linux, unlike the
//!   prior `kill(1)` negative-pgid shell-out which Linux util-linux misparsed,
//!   silently failing the group signal and leaking descendants (see
//!   [`signal_group`]).
//! - **Verbatim transcript.** Every byte the child writes to stdout is teed to
//!   `transcript.ndjson` EXACTLY as received (no line-normalization, no loss) for
//!   the audit trail, while the same stream is line-split and fed to a
//!   [`LineParser`] that folds it into normalized [`RunEvent`]s.
//!
//! Concurrency across concurrent runs is bounded by a [`Semaphore`]; the permit
//! is held for the full spawn→reap lifetime so at most `max_concurrency` children
//! run at once (drive many via a `JoinSet`; see the concurrency test).

use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use camino::Utf8PathBuf;
use serde_json::Value;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::outcome::{CapturedStderr, OutcomeStatus, RunEvent, RunOutcome, Usage};
use crate::profile::HarnessProfile;
use crate::rundir::SeededRunDir;

/// Grace between the `SIGTERM` and the follow-up `SIGKILL` when tearing a run's
/// process group down. Short — the child already lost its deadline / was
/// cancelled; this only gives a well-behaved harness a beat to flush and exit
/// cleanly before the group is force-killed.
const KILL_GRACE: Duration = Duration::from_millis(300);

/// Upper bound on the post-teardown stdout drain. Once the process group has
/// been torn down (SIGKILL swept every member), all stdout write ends are closed
/// and the drain reaches EOF near-instantly; this only backstops a descendant
/// wedged in an uninterruptible state so it can never hang a run forever —
/// fail-loud ([`SpawnError::DrainTimeout`]) over an unbounded await.
const POST_KILL_DRAIN_TIMEOUT: Duration = Duration::from_secs(10);

/// Upper bound on the post-signal reap wait (DL-37). After [`tree_kill`] SIGKILLs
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
/// silently (SPEC §1.1.22). Named here so the bound a caller reads about in
/// [`CapturedStderr::truncated_bytes`] has one definition.
const STDERR_TAIL_LIMIT: usize = 64 * 1024;

/// Abort-on-drop wrapper around a [`tokio::task::JoinHandle`]. WHY: a bare
/// `JoinHandle` drop only DETACHES the task — it keeps running. For the drain
/// task (owns stdout + the transcript file) that means every non-explicit exit
/// path (a `?` early-return, an external drop of the owning future) leaks it
/// silently. This guard makes abort-on-exit the DEFAULT for every path;
/// `abort()` is idempotent so it composes with the existing explicit
/// abort+join calls on the elapsed/error legs (harmless double-abort).
struct AbortOnDropJoinHandle<T>(tokio::task::JoinHandle<T>);

impl<T> AbortOnDropJoinHandle<T> {
    /// Delegates to the inner handle; idempotent (safe to call again in
    /// [`Drop::drop`] or after an explicit abort elsewhere).
    fn abort(&self) {
        self.0.abort();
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
/// Real seam (SPEC §1.1.22 fail-loud, §14.1 output_mode parsers): H5 supplies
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
    /// (no silent "unbounded", SPEC §1.1.22) — `0` → [`SpawnError::ZeroTimeout`].
    pub timeout_ms: u64,
    /// Transcript sink — child stdout is appended here verbatim. Normally the
    /// seeded run dir's [`SeededRunDir::transcript`] (exists + fsynced).
    pub transcript: Utf8PathBuf,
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
            .finish()
    }
}

impl SpawnRequest {
    /// Build a request from a validated [`HarnessProfile`] against a
    /// [`SeededRunDir`]. argv = `prefix ++ [cmd] ++ headless_cmd ++ args`
    /// (VERBATIM join — the prefix is never split/quoted; INV-204 parses no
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
    /// deadline (SPEC §1.1.22 NO SILENT CAPS).
    #[error("spawn request timeout_ms must be greater than zero")]
    ZeroTimeout,
    /// The child process failed to start (exec error: not found, EACCES, …).
    #[error("failed to spawn {program}: {source}")]
    Spawn {
        /// argv[0] that failed to exec.
        program: String,
        #[source]
        source: std::io::Error,
    },
    /// Reading child stdout or writing the transcript failed mid-run.
    #[error("transcript/stdout io error: {source}")]
    Io {
        #[source]
        source: std::io::Error,
    },
    /// The stdout drain did not finish within [`POST_KILL_DRAIN_TIMEOUT`] after
    /// the process group was torn down — a descendant held the pipe open past
    /// its own SIGKILL (uninterruptible state, OR a `setsid`/`setpgid` descendant
    /// that escaped `killpg` into a new group and kept a write end open; see the
    /// module docstring). Surfaced fail-loud rather than hanging the run
    /// indefinitely.
    #[error("stdout drain did not complete within the post-kill timeout")]
    DrainTimeout,
    /// The child was not reaped within [`POST_SIGNAL_REAP_TIMEOUT`] after its
    /// process group was tree-killed — the leader is wedged past its own SIGKILL
    /// (uninterruptible state) or the group signal was lost. Distinct from
    /// [`DrainTimeout`]: this bounds the WAIT-for-exit, that bounds the
    /// post-teardown stdout drain — two independent hang surfaces, two typed
    /// failures (DL-37). `disposition` records which race arm forced the teardown
    /// (`"timed_out"` / `"cancelled"`) for operator triage.
    #[error("child reap did not complete within {timeout_ms}ms after {disposition} teardown")]
    ReapTimeout {
        /// The elapsed bound in ms (= [`POST_SIGNAL_REAP_TIMEOUT`]).
        timeout_ms: u64,
        /// Which race arm forced the teardown: `"timed_out"` or `"cancelled"`.
        disposition: &'static str,
    },
}

/// Bounded headless spawn engine.
///
/// Holds a shared [`Semaphore`] capping concurrent live children at
/// `max_concurrency`. Cheap to [`Clone`] (the semaphore is `Arc`-shared) so one
/// engine can be handed to many concurrently-driven runs.
#[derive(Debug, Clone)]
pub struct SpawnEngine {
    permits: Arc<Semaphore>,
}

impl SpawnEngine {
    /// New engine bounding concurrent runs at `max_concurrency` (must be `≥ 1`;
    /// `0` would deadlock every run — a programmer error, so it panics rather
    /// than silently coercing).
    pub fn new(max_concurrency: usize) -> Self {
        assert!(max_concurrency >= 1, "max_concurrency must be >= 1");
        Self {
            permits: Arc::new(Semaphore::new(max_concurrency)),
        }
    }

    /// Drive `req` to a terminal [`RunOutcome`].
    ///
    /// Acquires a concurrency permit (held for the full spawn→reap lifetime),
    /// spawns the child in a fresh process group with a cleared environment,
    /// tees stdout to the transcript while folding it through `parser`, and
    /// races process exit against the deadline and `cancel`:
    ///
    /// - clean exit → [`OutcomeStatus::Success`] (code 0) / [`Failed`] (nonzero)
    ///   / [`Killed`] (died by a signal we did not send);
    /// - deadline expiry → group tree-killed → [`TimedOut`];
    /// - `cancel` fired → group tree-killed → [`Cancelled`].
    ///
    /// In every terminal path the child and all its descendants are reaped
    /// before returning (no leaked processes), and the full transcript/event
    /// stream captured up to that point is returned.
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
        if req.argv.is_empty() {
            return Err(SpawnError::EmptyArgv);
        }
        if req.timeout_ms == 0 {
            return Err(SpawnError::ZeroTimeout);
        }

        // Duration clock starts BEFORE the queue wait so a request cancelled while
        // still queued reports a truthful (non-zero) duration.
        let started = Instant::now();

        // Held for the whole lifetime → caps concurrent live children. `_permit`
        // dropped on return releases the slot. Race acquisition against `cancel`:
        // a request cancelled WHILE QUEUED (all permits busy) must return without
        // ever spawning a process — biased so a fired token wins a free permit.
        // Semaphore is never closed, so the acquire itself cannot error.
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

        let transcript = tokio::fs::OpenOptions::new()
            .write(true)
            .append(true)
            .open(req.transcript.as_std_path())
            .await
            .map_err(|source| SpawnError::Io { source })?;

        let mut child = build_command(&req)
            .spawn()
            .map_err(|source| SpawnError::Spawn {
                program: req.argv[0].clone(),
                source,
            })?;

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
        // can't fill the pipe and deadlock us. It owns stdout + the transcript
        // file + the parser, returning the folded events at EOF. Wrapped in an
        // abort-on-drop guard: a bare `JoinHandle` merely DETACHES on drop, so
        // the `child.wait()` `?` early-return below (or any external drop of
        // this `run()` future) would otherwise leak the task holding stdout +
        // the transcript file open. Explicit abort+join on the elapsed legs
        // stays — `abort()` is idempotent, so this composes safely with them.
        let mut drain =
            AbortOnDropJoinHandle(tokio::spawn(drain_stdout(stdout, transcript, parser)));
        // Same reason stdout is drained concurrently: a child that fills the
        // stderr pipe while we wait on exit would deadlock. Separate task, and
        // its bytes never touch the transcript.
        let mut errdrain = AbortOnDropJoinHandle(tokio::spawn(drain_stderr(stderr)));

        let reason = {
            let deadline = tokio::time::sleep(Duration::from_millis(req.timeout_ms));
            tokio::pin!(deadline);
            tokio::select! {
                // Biased: on a real exit prefer reporting it over a
                // simultaneously-firing deadline (avoids a spurious TimedOut for a
                // process that finished on the deadline boundary).
                biased;
                status = child.wait() => {
                    TermReason::Exited(status.map_err(|source| SpawnError::Io { source })?)
                }
                _ = cancel.cancelled() => TermReason::Cancelled,
                _ = &mut deadline => TermReason::TimedOut,
            }
        };

        // Tear the process GROUP down on every terminal path — the leader exiting
        // does NOT reap descendants it forked (a background MCP server, a `sleep &`).
        // Left alive they leak AND can hold the stdout pipe open, hanging the drain.
        let status = match reason {
            TermReason::Exited(status) => {
                // Leader already reaped by `child.wait()` in the select. SIGKILL the
                // group with NO grace (the leader is gone — nothing left to flush)
                // to sweep any orphaned descendant. An already-empty group ⇒ ESRCH ⇒
                // harmless no-op, so a clean run with no forks pays no grace delay.
                if let Some(pgid) = pgid {
                    signal_group(pgid, libc::SIGKILL);
                }
                status
            }
            TermReason::TimedOut | TermReason::Cancelled => {
                if let Some(pgid) = pgid {
                    tree_kill(pgid).await;
                }
                // Reap the (now-killed) child so it isn't left a zombie — BOUNDED
                // (DL-37): a leader wedged past SIGKILL must not hang the run
                // forever. On elapse abort+join the drain (it may be blocked on a
                // still-open pipe) so it can never outlive this call, then fail
                // loud with the teardown disposition.
                match bounded_reap(&mut child, POST_SIGNAL_REAP_TIMEOUT, reason.disposition()).await
                {
                    Ok(status) => status,
                    Err(e) => {
                        drain.abort();
                        // Aborted task: JoinError(Cancelled) expected, nothing to
                        // salvage — awaited only to guarantee it has stopped.
                        let _ = (&mut drain).await;
                        return Err(e);
                    }
                }
            }
        };

        // The group is now down, so every stdout write end is closed and the drain
        // reaches EOF promptly. Bound it anyway (fail-loud over an unbounded await):
        // a descendant wedged past its SIGKILL — OR a `setsid` descendant that
        // escaped `killpg` and kept a write end open (see module docstring) — must
        // not hang the run forever. Bound via `&mut drain` so on elapse we still
        // hold the handle to abort+join it (a dropped `JoinHandle` merely detaches,
        // leaking the task); the transcript bytes are already durably written, so
        // the abort loses nothing. JoinError only on panic/abort; surface as io.
        let (events, drain_err) =
            match tokio::time::timeout(POST_KILL_DRAIN_TIMEOUT, &mut drain).await {
                Ok(joined) => joined.map_err(|e| SpawnError::Io {
                    source: std::io::Error::other(e),
                })?,
                Err(_elapsed) => {
                    drain.abort();
                    // Aborted task: awaited only to guarantee it has stopped.
                    let _ = (&mut drain).await;
                    return Err(SpawnError::DrainTimeout);
                }
            };
        if let Some(source) = drain_err {
            return Err(SpawnError::Io { source });
        }

        // Bounded for the same reason as the stdout drain — the group is down,
        // so EOF is prompt, and an escapee holding the write end must not hang
        // the run. Surfaced fail-loud rather than yielding a silently empty
        // diagnostic, which is the defect this capture exists to fix.
        let (stderr, stderr_err) =
            match tokio::time::timeout(POST_KILL_DRAIN_TIMEOUT, &mut errdrain).await {
                Ok(joined) => joined.map_err(|e| SpawnError::Io {
                    source: std::io::Error::other(e),
                })?,
                Err(_elapsed) => {
                    errdrain.abort();
                    // Aborted task: awaited only to guarantee it has stopped.
                    let _ = (&mut errdrain).await;
                    return Err(SpawnError::DrainTimeout);
                }
            };
        if let Some(source) = stderr_err {
            return Err(SpawnError::Io { source });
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
    /// TimedOut/Cancelled reach the bounded reap; `Exited` never times out there
    /// (already reaped by `child.wait()` in the select), so its label is
    /// diagnostic-only.
    fn disposition(&self) -> &'static str {
        match self {
            TermReason::Exited(_) => "exited",
            TermReason::TimedOut => "timed_out",
            TermReason::Cancelled => "cancelled",
        }
    }
}

/// Reap `child`, BOUNDED by `timeout` (DL-37). Returns the exit status once the
/// (already-signalled) child is reaped, or [`SpawnError::ReapTimeout`] tagged with
/// `disposition` if the wait outlives the bound — never an unbounded `child.wait()`
/// that a wedged leader could hang forever. The caller owns any drain-abort on the
/// elapsed leg; this helper only wraps the wait so it is unit-testable against a
/// real, deliberately-unsignalled child.
async fn bounded_reap(
    child: &mut tokio::process::Child,
    timeout: Duration,
    disposition: &'static str,
) -> Result<std::process::ExitStatus, SpawnError> {
    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(status) => status.map_err(|source| SpawnError::Io { source }),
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
/// else. It is drained into [`RunOutcome::stderr`], never the transcript.
fn build_command(req: &SpawnRequest) -> Command {
    let mut cmd = Command::new(&req.argv[0]);
    cmd.args(&req.argv[1..])
        .current_dir(req.cwd.as_std_path())
        .env_clear()
        .envs(&req.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Reap on drop as a backstop, though every run() path reaps explicitly.
        .kill_on_drop(true);
    // pgid 0 ⇒ the child becomes leader of a new group whose id == its pid, so a
    // single killpg tears down the harness AND anything it forked.
    #[cfg(unix)]
    cmd.process_group(0);
    cmd
}

/// Tee child stdout to the transcript VERBATIM while folding complete lines
/// through `parser`. Returns the folded events plus any I/O error (returned
/// alongside, not via `Result`, so a mid-stream failure still yields the events
/// captured up to that point). Bytes hit the transcript exactly as received;
/// only the parser's view is line-split (and newline-trimmed) — the transcript
/// keeps every original byte, including blank lines and the final newline.
async fn drain_stdout(
    mut stdout: tokio::process::ChildStdout,
    mut transcript: tokio::fs::File,
    mut parser: Box<dyn LineParser>,
) -> (Vec<RunEvent>, Option<std::io::Error>) {
    let mut events = Vec::new();
    let mut line: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; READ_CHUNK];

    let io_err = loop {
        let n = match stdout.read(&mut buf).await {
            Ok(0) => break None,
            Ok(n) => n,
            Err(e) => break Some(e),
        };
        let chunk = &buf[..n];
        if let Err(e) = transcript.write_all(chunk).await {
            break Some(e);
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
    (events, io_err.or(flush_err))
}

/// Drain child stderr into a BOUNDED tail, counting whatever the bound drops.
/// Returns the capture plus any I/O error alongside (not via `Result`) so a
/// mid-stream failure still yields the bytes read so far. Never touches the
/// transcript: stdout is the audit stream, stderr is the diagnostic.
async fn drain_stderr(
    mut stderr: tokio::process::ChildStderr,
) -> (CapturedStderr, Option<std::io::Error>) {
    let mut tail: Vec<u8> = Vec::new();
    let mut truncated_bytes: u64 = 0;
    let mut buf = vec![0u8; READ_CHUNK];

    let io_err = loop {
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
    };

    (
        CapturedStderr {
            // Lossy: a truncated head can split a multi-byte char, and an
            // undecodable diagnostic is still a diagnostic.
            text: String::from_utf8_lossy(&tail).into_owned(),
            truncated_bytes,
        },
        io_err,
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
/// Replaces a prior `kill(1)` shell-out (`kill -SIG -pgid`): the negative-pgid
/// group form is NOT portable — macOS `/bin/kill` accepts it, but Linux
/// util-linux `kill` misparses the leading-dash pgid as an option cluster (needs
/// `--`), so the group signal SILENTLY FAILED there and forked descendants
/// orphaned to PID 1 and survived, hanging the run (a §14.1 orphan-reap defect).
/// `killpg` is identical on macOS + Linux, atomic (no pgid-reuse race against a
/// spawned subprocess), and needs no PATH/`sh`.
///
/// Two errno are benign terminal states for this best-effort teardown, both
/// meaning "the group is already dead / not ours to touch" — no-op'd, never
/// fail-loud:
/// - `ESRCH`: the group is empty/vanished (every member reaped). The intended
///   end state on the clean-exit fast path and after a full reap.
/// - `EPERM`: the group holds ONLY zombies — dead-but-unreaped members. macOS
///   returns `EPERM` (NOT `ESRCH`) here, and it is the NORMAL post-`SIGTERM`
///   state on the tree-kill path: `tree_kill` `SIGTERM`s the group, then
///   `SIGKILL`s it while the leader is still an unreaped zombie (our
///   `child.wait()` reaps it only AFTER `tree_kill` returns). `EPERM` can ALSO
///   mean the pgid was recycled into a foreign group we may not signal. Both
///   are non-actionable — the group is already down or was never ours — so
///   emitting a fail-loud line per teardown would be pure noise that masks a
///   real signal. (Verified empirically on macOS: `killpg` on a zombie-only
///   group ⇒ `EPERM`; after reap ⇒ `ESRCH`.)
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
    /// unexpected errno would eprintln, but must never panic) — the clean-exit
    /// fast path relies on this returning cleanly.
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

    fn req(dir: &SeededRunDir, argv: Vec<&str>, timeout_ms: u64) -> SpawnRequest {
        SpawnRequest {
            argv: argv.into_iter().map(String::from).collect(),
            env: path_env(),
            cwd: dir.workspace(),
            timeout_ms,
            transcript: dir.transcript(),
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

    /// Whether an EXACT pid is still live (`kill -0 <pid>` succeeds). Used to
    /// assert a specific forked descendant was reaped — never `pkill -f` (which
    /// would reach other sessions' processes).
    async fn pid_alive(pid: i32) -> bool {
        let status = Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            // Fail loud: a probe-spawn failure (missing `kill`, exec error) is
            // NOT the same as "reaped" — silently mapping it to `false` would
            // let a broken probe read as a false PASS on cleanup assertions.
            .expect("kill probe must spawn");
        status.success()
    }

    /// Count live processes whose full command line matches `marker`.
    async fn pgrep_count(marker: &str) -> usize {
        let out = Command::new("pgrep")
            .arg("-f")
            .arg(marker)
            .output()
            .await
            .expect("pgrep");
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| !l.trim().is_empty())
            .count()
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

    #[tokio::test]
    async fn timeout_kills_process_and_all_descendants() {
        let (_tmp, dir) = seeded("h3-timeout").await;
        let marker = "hylla_h3_timeout_marker_zzz";
        // Parent sh forks a long-lived grandchild `sleep`, then `wait`s on it —
        // so both parent and descendant outlive the deadline. The marker rides in
        // the sh -c arg (matched by pgrep -f). The grandchild's own cmdline is
        // just `sleep <N>`, so N is a test-unique magic duration to make the
        // descendant pgrep-able without colliding with other parallel tests.
        let script = format!("sleep 98701 & echo forked $!; wait # {marker}");
        let r = req(&dir, vec!["sh", "-c", &script], 300);

        assert_eq!(pgrep_count(marker).await, 0, "no stragglers pre-run");

        let out = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .expect("run");
        assert_eq!(out.status, OutcomeStatus::TimedOut);
        assert_eq!(out.exit_code, None);

        // The sh parent is gone. Assert the grandchild is dead too: pgrep the
        // test-unique sleep duration.
        let grandchild = pgrep_count("sleep 98701").await;
        assert_eq!(grandchild, 0, "descendant sleep must be tree-killed");
    }

    #[tokio::test]
    async fn clean_exit_reaps_forked_descendants() {
        // F2 regression: the leader forks a long-lived `sleep`, echoes its PID,
        // then exits 0 WITHOUT waiting. Pre-fix the Exited branch never killed the
        // group, so the sleeper leaked (falsifying the "all descendants reaped"
        // docstring). Post-fix the group is SIGKILLed on clean exit too.
        let (_tmp, dir) = seeded("h3-cleanexit-orphan").await;
        // Test-unique magic duration ⇒ the orphan is identifiable without pkill -f.
        let dur = 97313u32;
        let script = format!("sleep {dur} & echo $!; exit 0");
        let r = req(&dir, vec!["sh", "-c", &script], 10_000);

        let out = SpawnEngine::new(1)
            .run(r, Box::new(RawLineParser), CancellationToken::new())
            .await
            .expect("run");
        assert_eq!(out.status, OutcomeStatus::Success);

        // The forked PID rode stdout → first Raw event's `line`.
        let forked_pid: i32 = out
            .events
            .iter()
            .find_map(|e| match e {
                RunEvent::Raw { value } => value
                    .get("line")
                    .and_then(Value::as_str)
                    .and_then(|s| s.trim().parse().ok()),
                _ => None,
            })
            .expect("forked pid printed on stdout");

        // SIGKILL delivery + init reap is async; poll the EXACT pid briefly.
        let mut alive = true;
        for _ in 0..40 {
            if !pid_alive(forked_pid).await {
                alive = false;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        if alive {
            // Clean up ONLY this exact pid — never a pattern.
            let _ = Command::new("kill")
                .arg("-9")
                .arg(forked_pid.to_string())
                .status()
                .await;
        }
        assert!(
            !alive,
            "forked descendant pid {forked_pid} leaked after clean exit"
        );
        // Secondary check via the unique duration (no pattern-kill).
        assert_eq!(
            pgrep_count(&format!("sleep {dur}")).await,
            0,
            "no straggler by unique sleep duration"
        );
    }

    #[tokio::test]
    async fn cancellation_kills_and_reports_cancelled() {
        let (_tmp, dir) = seeded("h3-cancel").await;
        let r = req(&dir, vec!["sh", "-c", "sleep 90"], 60_000);
        let cancel = CancellationToken::new();
        let engine = SpawnEngine::new(1);

        let child_cancel = cancel.clone();
        let handle = tokio::spawn(async move {
            engine
                .run(r, Box::new(RawLineParser), child_cancel)
                .await
                .expect("run")
        });
        // Let the process actually start, then cancel.
        tokio::time::sleep(Duration::from_millis(200)).await;
        cancel.cancel();

        let out = handle.await.expect("join");
        assert_eq!(out.status, OutcomeStatus::Cancelled);
        assert_eq!(out.exit_code, None);
    }

    #[tokio::test]
    async fn concurrency_is_bounded_by_the_semaphore() {
        // Test-unique sleep duration = the pgrep marker, ANCHORED (`^…$`) so it
        // counts ONLY the leaf `sleep` process, never an `sh` wrapper. Rationale:
        // `sh -c 'sleep N'` is USUALLY exec-optimized in place (cmdline becomes
        // exactly `sleep 90011`), but under load macOS `sh` may instead fork a
        // `/bin/sh -c sleep 90011` parent + a `sleep 90011` child — an unanchored
        // substring match then counts BOTH per run, double-counting live children
        // and spuriously failing the `<= limit` assertion (observed flake). The
        // anchor matches only the argv `sleep 90011`, so the count is exactly one
        // live child per run regardless of sh's exec-vs-fork choice. N must not
        // collide with other parallel tests.
        let marker = "^sleep 90011$";
        let limit = 2usize;
        let total = 5usize;
        let engine = SpawnEngine::new(limit);

        // Each run gets its OWN seeded dir — SeededRunDir's Drop-GC removes the
        // run tree, so a shared/cloned dir would nuke siblings' transcripts.
        let mut dirs = Vec::new();
        for i in 0..total {
            dirs.push(seeded(&format!("h3-conc-{i}")).await);
        }

        // All runs block on the same long `sleep`; with `limit` permits at most
        // `limit` children are ever live simultaneously.
        let cancel = CancellationToken::new();
        let mut set = tokio::task::JoinSet::new();
        for (_tmp, d) in dirs {
            let e = engine.clone();
            let c = cancel.clone();
            set.spawn(async move {
                // Keep the tempdir alive for the run's duration.
                let _tmp = _tmp;
                let r = req(&d, vec!["sh", "-c", "sleep 90011"], 60_000);
                e.run(r, Box::new(RawLineParser), c).await
            });
        }

        // Poll live child count; the max observed must never exceed `limit`.
        let mut max_seen = 0usize;
        for _ in 0..15 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let n = pgrep_count(marker).await;
            max_seen = max_seen.max(n);
        }

        cancel.cancel();
        while let Some(res) = set.join_next().await {
            let out = res.expect("join").expect("run");
            assert_eq!(out.status, OutcomeStatus::Cancelled);
        }

        assert!(
            max_seen <= limit,
            "observed {max_seen} concurrent children, limit was {limit}"
        );
        assert!(
            max_seen >= 2,
            "expected the semaphore to admit up to the limit, saw only {max_seen}"
        );
        // All children reaped after cancel.
        assert_eq!(pgrep_count(marker).await, 0, "no leaked children");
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

        // Unsignalled live child ⇒ wait outlives the bound ⇒ ReapTimeout.
        let err = bounded_reap(&mut child, Duration::from_millis(100), "timed_out")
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
        let status = bounded_reap(&mut child, Duration::from_secs(5), "timed_out")
            .await
            .expect("reap after SIGKILL");
        assert!(!status.success(), "killed child is not a success exit");

        // Exact-pid liveness poll ⇒ no leak (never a pattern match).
        let mut alive = true;
        for _ in 0..40 {
            if !pid_alive(pid).await {
                alive = false;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!alive, "reaped pid {pid} must be gone");
    }

    /// Acceptance-(3): a request cancelled WHILE QUEUED on the semaphore never
    /// spawns a process. One permit, held by a blocker; a second run queues on
    /// acquire; cancel it while queued ⇒ it returns `Cancelled` with EMPTY events
    /// and its argv marker NEVER appears in the process table (pgrep == 0 both
    /// during the queue wait and after).
    #[tokio::test]
    async fn queued_cancelled_request_never_starts_a_process() {
        let engine = SpawnEngine::new(1);

        // Blocker occupies the single permit for the whole test.
        let (_tmp0, d0) = seeded("h3-q-blocker").await;
        let cancel0 = CancellationToken::new();
        let (e0, c0) = (engine.clone(), cancel0.clone());
        let blocker = tokio::spawn(async move {
            let _tmp0 = _tmp0;
            let r = req(&d0, vec!["sh", "-c", "sleep 90"], 60_000);
            e0.run(r, Box::new(RawLineParser), c0).await
        });
        tokio::time::sleep(Duration::from_millis(200)).await; // ensure permit taken

        // Queued run: its unique marker must never reach the process table.
        let marker = "hylla_q_marker_never_runs_91733";
        let (_tmp1, d1) = seeded("h3-q-queued").await;
        let cancel1 = CancellationToken::new();
        let (e1, c1) = (engine.clone(), cancel1.clone());
        let queued = tokio::spawn(async move {
            let _tmp1 = _tmp1;
            let script = format!("echo started; sleep 91733 # {marker}");
            let r = req(&d1, vec!["sh", "-c", &script], 60_000);
            e1.run(r, Box::new(RawLineParser), c1).await
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            pgrep_count(marker).await,
            0,
            "queued run must not spawn while blocked on the permit"
        );

        cancel1.cancel();
        let out = queued.await.expect("join queued").expect("run");
        assert_eq!(out.status, OutcomeStatus::Cancelled);
        assert!(
            out.events.is_empty(),
            "cancelled-while-queued run produced no output: {:?}",
            out.events
        );
        assert_eq!(
            pgrep_count(marker).await,
            0,
            "queued cancelled run must never have started a process"
        );

        // Release the blocker.
        cancel0.cancel();
        let _ = blocker.await.expect("join blocker");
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
        let mut alive = true;
        for _ in 0..40 {
            if !pid_alive(escaped).await {
                alive = false;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(!alive, "escaped pid {escaped} must be cleaned up");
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
}
