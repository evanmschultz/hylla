//! Headless spawn engine (unit H3, SPEC §14.1).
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
//!   children.) Signalling is the direct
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

use crate::outcome::{OutcomeStatus, RunEvent, RunOutcome, Usage};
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

/// stdout read chunk. Chunks are teed to the transcript verbatim, so this only
/// trades syscall count against buffer size — not correctness.
const READ_CHUNK: usize = 8 * 1024;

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
#[derive(Debug, Clone)]
pub struct SpawnRequest {
    /// Full argv INCLUDING the program at index 0. `prefix ++ [cmd] ++
    /// headless_cmd ++ args` for a real harness; e.g. `["sh", "-c", "…"]` in
    /// tests. Empty → [`SpawnError::EmptyArgv`].
    pub argv: Vec<String>,
    /// The COMPLETE environment for the child. Applied after `env_clear()` — the
    /// child inherits nothing else. Empty is legal (a truly bare process).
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

impl SpawnRequest {
    /// Build a request from a validated [`HarnessProfile`] against a
    /// [`SeededRunDir`]. argv = `prefix ++ [cmd] ++ headless_cmd ++ args`
    /// (VERBATIM join — the prefix is never split/quoted, SPEC §14.1). cwd =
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
    /// its own SIGKILL (uninterruptible state). Surfaced fail-loud rather than
    /// hanging the run indefinitely.
    #[error("stdout drain did not complete within the post-kill timeout")]
    DrainTimeout,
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

        // Held for the whole lifetime → caps concurrent live children. `_permit`
        // dropped on return releases the slot. Semaphore is never closed, so the
        // acquire cannot error.
        let _permit = self
            .permits
            .clone()
            .acquire_owned()
            .await
            .expect("spawn-engine semaphore is never closed");

        let started = Instant::now();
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

        // Drain runs concurrently with the deadline/cancel race so a chatty child
        // can't fill the pipe and deadlock us. It owns stdout + the transcript
        // file + the parser, returning the folded events at EOF.
        let drain = tokio::spawn(drain_stdout(stdout, transcript, parser));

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
                // Reap the (now-killed) child so it isn't left a zombie.
                child
                    .wait()
                    .await
                    .map_err(|source| SpawnError::Io { source })?
            }
        };

        // The group is now down, so every stdout write end is closed and the drain
        // reaches EOF promptly. Bound it anyway (fail-loud over an unbounded await):
        // a descendant wedged past its SIGKILL must not hang the run forever.
        // JoinError only on panic/cancel of the drain task (we never cancel it);
        // surface as an io error rather than swallow.
        let (events, drain_err) = tokio::time::timeout(POST_KILL_DRAIN_TIMEOUT, drain)
            .await
            .map_err(|_elapsed| SpawnError::DrainTimeout)?
            .map_err(|e| SpawnError::Io {
                source: std::io::Error::other(e),
            })?;
        if let Some(source) = drain_err {
            return Err(SpawnError::Io { source });
        }

        let outcome_status = match reason {
            TermReason::TimedOut => OutcomeStatus::TimedOut,
            TermReason::Cancelled => OutcomeStatus::Cancelled,
            TermReason::Exited(_) => classify_exit(&status),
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

/// Build the child `Command`: cleared env + resolved map ONLY, cwd, piped stdout,
/// null stdin/stderr, and (unix) a fresh process group for tree-kill.
fn build_command(req: &SpawnRequest) -> Command {
    let mut cmd = Command::new(&req.argv[0]);
    cmd.args(&req.argv[1..])
        .current_dir(req.cwd.as_std_path())
        .env_clear()
        .envs(&req.env)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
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
/// unix-only surface today (SPEC §14.1), so this only keeps the crate compiling.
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

/// Map a self-terminated child's exit status to an [`OutcomeStatus`]. Exit 0 =
/// success; nonzero code = failure; no code (died by signal we did not send) =
/// externally killed.
fn classify_exit(status: &std::process::ExitStatus) -> OutcomeStatus {
    if status.success() {
        OutcomeStatus::Success
    } else if status.code().is_some() {
        OutcomeStatus::Failed
    } else {
        OutcomeStatus::Killed
    }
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

    /// Whether an EXACT pid is still live (`kill -0 <pid>` succeeds). Used to
    /// assert a specific forked descendant was reaped — never `pkill -f` (which
    /// would reach other sessions' processes).
    async fn pid_alive(pid: i32) -> bool {
        Command::new("kill")
            .arg("-0")
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map(|s| s.success())
            .unwrap_or(false)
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
