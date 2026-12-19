//! Live `tools/list` probe: the only correct source of a declared upstream's [`ToolDef`](crate::upstream::ToolDef)s.
//!
//! `SpawnInputs.pin_tools` needs real tool definitions, and a definition is only useful if it
//! carries the tool's `input_schema` — an argument pin is a transform ON that schema. Projecting
//! the in-process `hylla-mcp` registry cannot supply one (`ToolSpec` holds no schema), and
//! [`ToolDef`](crate::upstream::ToolDef)'s serde default silently substitutes `{}` for a missing schema, which
//! `compile_authority_overlay` reads as a tool with no authority argument, so it pins nothing. A
//! dropped schema is therefore a dropped argument pin with no refusal anywhere, so the
//! definitions must come from the server that actually advertises them.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use hylla_harness::{RunDir, SeededRunDir};
/// Re-exported so a caller can DECLARE an upstream and read the definitions back without taking
/// its own `hylla-harness` edge: this crate is the producer, so the produced types belong on its
/// surface. Both are lagom's own shapes, re-exported by harness at `gate.rs:42`.
pub use hylla_harness::{ToolDef, UpstreamCommand};
use serde_json::{Value, json};

use crate::RuntimeError;

/// MCP protocol version this probe DECLARES when it opens the session.
///
/// A mechanism constant, not policy: it names the wire dialect the exchange below speaks, the
/// same way `Content-Type` names an encoding. Servers negotiate downward and lagom's own drift
/// probe declares the identical version, so a matching declaration keeps the definitions this
/// probe reads identical to the ones lagom will later compile against.
const PROBE_PROTOCOL_VERSION: &str = "2025-11-25";

/// Request id of the `initialize` call. Ids are matched only by ORDER of arrival here, so they
/// exist to keep the envelope well formed rather than to correlate.
const INITIALIZE_ID: i64 = 1;

/// Request id of the `tools/list` call.
const TOOLS_LIST_ID: i64 = 2;

/// Mechanism failure of a live upstream probe, distinguished so an operator sees WHICH stage of
/// the exchange broke. Callers branch on [`RuntimeError::UpstreamProbe`]; this narrows diagnosis
/// without ever becoming a string to match.
#[derive(Debug, thiserror::Error)]
pub enum UpstreamProbeFault {
    /// The declared program could not be executed at all.
    #[error("spawning the declared upstream failed")]
    Spawn(#[source] std::io::Error),
    /// The spawned child exposed no piped stdin/stdout, so no session is possible.
    #[error("the spawned upstream exposed no stdio pipes")]
    NoStdio,
    /// Writing a request to the child failed — the session died mid-exchange.
    #[error("writing to the upstream's stdin failed")]
    Write(#[source] std::io::Error),
    /// No response arrived inside the caller's ceiling. A hang must surface as a typed failure; a
    /// probe that waits forever wedges its whole assembly.
    #[error("the upstream sent no response before the caller's ceiling")]
    Silent,
    /// The child closed its stdout before answering: it exited. Its own stderr is its reason, so
    /// the tail of it rides the fault.
    #[error("the upstream exited before answering ({status}); its stderr:\n{stderr}")]
    Exited {
        /// How the child ended, as the platform reports it.
        status: String,
        /// The END of what the child wrote to stderr, bounded; a cut is stated in the text.
        stderr: String,
    },
    /// `initialize` was answered with a JSON-RPC error rather than a result.
    #[error("the upstream refused the initialize handshake")]
    Handshake,
    /// `tools/list` answered without a `result.tools` array.
    #[error("the upstream's tools/list response carried no result.tools array")]
    MalformedToolsList,
    /// `result.tools` was present but is not a list of tool definitions.
    #[error("the upstream's advertised tools did not decode as tool definitions")]
    Decode(#[source] serde_json::Error),
    /// The blocking task that ran the probe panicked or was cancelled, so no answer exists.
    #[error("the probe stopped before it finished")]
    Stopped(#[source] tokio::task::JoinError),
}

/// Mints the RunDir a server Hylla starts for itself runs in, under `run_root`: its workspace is
/// the server's working dir, as an agent's is. The tree is removed when the handle drops, so the
/// caller holds it for as long as the server lives.
///
/// # Errors
/// [`RuntimeError::UpstreamRunDir`] when the tree cannot be made.
pub async fn upstream_run_dir(run_root: &str) -> Result<SeededRunDir, RuntimeError> {
    RunDir::new(run_root, format!("upstream-{}", uuid::Uuid::new_v4()))
        .seed()
        .await
        .map_err(RuntimeError::UpstreamRunDir)
}

/// Spawn a DECLARED upstream, run the MCP `initialize` → `tools/list` exchange over its stdio,
/// and return the tool definitions it actually advertises, schemas intact.
///
/// HARDCODES NOTHING: the program, arguments and environment are whatever the [`UpstreamCommand`]
/// declares — nothing is inherited — and `ceiling` is the caller's; no compiled wait is imposed
/// on a user's server.
///
/// `cwd` is the working dir the server starts in, and the caller must name one: inheriting this
/// process's would start the server in whatever checkout the run was launched from, and anything
/// the server writes relative to its working dir would land in that tree.
///
/// The child is killed and reaped before returning on EVERY path, so a probe leaves no orphan
/// even when the exchange fails.
///
/// # Errors
/// [`RuntimeError::UpstreamProbe`] carrying the declared program and the [`UpstreamProbeFault`]
/// naming the stage that broke. Never a partial or empty definition list standing in for a
/// failure — a silently empty pin set would open the authority the pins exist to narrow.
pub fn probe_upstream_tools(
    upstream: &UpstreamCommand,
    cwd: &Path,
    ceiling: Duration,
) -> Result<Vec<ToolDef>, RuntimeError> {
    // Cleared, then exactly the declared pairs: the gated upstream runs inside a harness spawned
    // with an emptied environment, so a probe that inherited this process's would read the
    // schemas of a server configured by variables the route never declared. A program found only
    // through an inherited `PATH` must declare `PATH` or be named absolutely.
    let mut child = Command::new(&upstream.command)
        .args(&upstream.args)
        .current_dir(cwd)
        .env_clear()
        .envs(upstream.env.iter().map(|(key, value)| (key, value)))
        // Drained on its own thread: an undrained pipe wedges the child at 64 KiB, and a server
        // that exits early says why only here.
        .stderr(Stdio::piped())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(UpstreamProbeFault::Spawn)
        .map_err(|fault| RuntimeError::probe(upstream, fault))?;
    let stderr = child.stderr.take().map(drain_stderr);

    let mut reader = None;
    let outcome = match (child.stdin.take(), child.stdout.take()) {
        (Some(mut stdin), Some(stdout)) => {
            let (responses, handle) = drain(stdout);
            reader = Some(handle);
            let tools = exchange(&mut stdin, &responses, ceiling);
            // EOF is the documented cancellation point; dropping stdin frees a well-behaved
            // upstream to exit on its own before the kill below.
            drop(stdin);
            tools
        }
        _ => Err(UpstreamProbeFault::NoStdio),
    };

    // Kill unconditionally, and BEFORE the join: the reader blocks on the child's stdout, so a
    // child that outlives the ceiling would otherwise re-impose its own lifetime as the wait and
    // the caller's bound would be advisory only. Already-exited is not an error.
    let _ = child.kill();
    let status = child.wait();
    // Bounded too: a grandchild still holding a pipe outlives the kill.
    let pipes = std::time::Instant::now() + ceiling;
    if let Some(handle) = reader {
        let _ = join_within(handle, remaining(pipes));
    }
    let stderr = stderr.map(|drain| collect_stderr(drain, remaining(pipes)));

    outcome.map_err(|fault| RuntimeError::probe(upstream, with_exit(fault, status, stderr)))
}

/// How much of an upstream's stderr a fault carries: the END, where a refusal is printed.
const STDERR_TAIL_BYTES: usize = 8 * 1024;

/// What a stderr reader has kept so far: the last [`STDERR_TAIL_BYTES`], the count cut before
/// them, and why reading stopped if it failed.
#[derive(Default)]
struct StderrTail {
    tail: Vec<u8>,
    dropped: u64,
    unreadable: Option<String>,
}

/// A child's stderr being read on its own thread. Shared, so the tail read so far is reportable
/// even while the pipe is still held open.
struct StderrDrain {
    kept: std::sync::Arc<std::sync::Mutex<StderrTail>>,
    handle: JoinHandle<()>,
}

/// Reads `stderr` to its end on its own thread, keeping only the last [`STDERR_TAIL_BYTES`] and
/// counting how much was cut.
fn drain_stderr(mut stderr: ChildStderr) -> StderrDrain {
    let kept = std::sync::Arc::new(std::sync::Mutex::new(StderrTail::default()));
    let shared = std::sync::Arc::clone(&kept);
    let handle = std::thread::spawn(move || {
        let mut buf = [0_u8; 4096];
        loop {
            let read = stderr.read(&mut buf);
            let Ok(mut kept) = shared.lock() else { return };
            match read {
                Ok(0) => return,
                Ok(n) => {
                    kept.tail.extend_from_slice(&buf[..n]);
                    if kept.tail.len() > STDERR_TAIL_BYTES {
                        let excess = kept.tail.len() - STDERR_TAIL_BYTES;
                        kept.tail.drain(..excess);
                        kept.dropped += excess as u64;
                    }
                }
                Err(err) => {
                    kept.unreadable = Some(err.to_string());
                    return;
                }
            }
        }
    });
    StderrDrain { kept, handle }
}

/// Waits for `handle` up to `ceiling`, polling: a pipe a surviving grandchild still holds never
/// reaches EOF, so an unbounded join would hand the caller that grandchild's lifetime. A reader
/// left running exits when the pipe finally closes; it owns nothing the caller needs.
fn join_within<T>(handle: JoinHandle<T>, ceiling: Duration) -> Option<T> {
    let deadline = std::time::Instant::now() + ceiling;
    while !handle.is_finished() {
        if std::time::Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    handle.join().ok()
}

fn remaining(deadline: std::time::Instant) -> Duration {
    deadline.saturating_duration_since(std::time::Instant::now())
}

/// The stderr tail, waiting at most `ceiling` for the pipe to close; a pipe still open says so.
fn collect_stderr(drain: StderrDrain, ceiling: Duration) -> String {
    let finished = join_within(drain.handle, ceiling).is_some();
    let Ok(kept) = drain.kept.lock() else {
        return "[the stderr reader panicked]".to_owned();
    };
    let mut lines = Vec::new();
    if kept.dropped > 0 {
        lines.push(format!("[{} earlier bytes not shown]", kept.dropped));
    }
    let tail = String::from_utf8_lossy(&kept.tail).trim_end().to_owned();
    if !tail.is_empty() {
        lines.push(tail);
    }
    if let Some(err) = &kept.unreadable {
        lines.push(format!("[stderr stopped being readable: {err}]"));
    }
    if !finished {
        lines.push("[stderr still held open by another process; shown up to now]".to_owned());
    }
    if lines.is_empty() {
        return "(nothing)".to_owned();
    }
    lines.join("\n")
}

/// `fault` with the child's end filled in when it is [`UpstreamProbeFault::Exited`].
fn with_exit(
    fault: UpstreamProbeFault,
    status: std::io::Result<std::process::ExitStatus>,
    stderr: Option<String>,
) -> UpstreamProbeFault {
    match fault {
        UpstreamProbeFault::Exited { .. } => UpstreamProbeFault::Exited {
            status: match status {
                Ok(status) => status.to_string(),
                Err(err) => format!("exit status unreadable: {err}"),
            },
            stderr: stderr.unwrap_or_else(|| "(not captured)".to_owned()),
        },
        other => other,
    }
}

/// The linear JSON-RPC exchange: initialize, initialized, tools/list, decode.
fn exchange(
    stdin: &mut ChildStdin,
    responses: &Receiver<Value>,
    ceiling: Duration,
) -> Result<Vec<ToolDef>, UpstreamProbeFault> {
    send(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": INITIALIZE_ID,
            "method": "initialize",
            "params": {
                "protocolVersion": PROBE_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "hylla-runtime-probe", "version": "0.1.0"},
            },
        }),
    )?;
    if recv(responses, ceiling)?.get("result").is_none() {
        return Err(UpstreamProbeFault::Handshake);
    }

    send(
        stdin,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )?;
    send(
        stdin,
        &json!({"jsonrpc": "2.0", "id": TOOLS_LIST_ID, "method": "tools/list", "params": {}}),
    )?;

    let advertised = recv(responses, ceiling)?
        .get("result")
        .and_then(|result| result.get("tools"))
        .cloned()
        .ok_or(UpstreamProbeFault::MalformedToolsList)?;

    // Decoded WHOLE, never field-by-field: `input_schema` is what a pin transforms, and
    // reconstructing a definition from name and description hands serde's `{}` default a
    // schema-less tool the authority compiler then pins nothing on.
    serde_json::from_value(advertised).map_err(UpstreamProbeFault::Decode)
}

/// Why one call on an open [`UpstreamSession`] failed.
#[derive(Debug, thiserror::Error)]
pub enum UpstreamCallFault {
    /// The session could not be opened or died mid-exchange.
    #[error(transparent)]
    Session(#[from] UpstreamProbeFault),
    /// The upstream answered the call with a JSON-RPC error.
    #[error("tool `{tool}` refused: {message}")]
    Refused {
        /// The tool called.
        tool: String,
        /// The upstream's own refusal text.
        message: String,
    },
    /// The answer carried neither structured content nor a JSON text block.
    #[error("tool `{tool}` answered with no JSON result")]
    NoResult {
        /// The tool called.
        tool: String,
    },
}

/// A live MCP session with a DECLARED upstream, for Hylla itself to call tools on.
///
/// Hylla drives a one-node dispatch through this: the ready feed and each node's context are
/// read by Hylla, not by the agent, so the agent's own session can keep nothing but its write.
/// Every wait is bounded by the caller's ceiling, and the child is killed and reaped on drop, so
/// a session leaves no orphan on any path.
pub struct UpstreamSession {
    child: std::process::Child,
    stdin: Option<ChildStdin>,
    responses: Receiver<Value>,
    reader: Option<JoinHandle<()>>,
    stderr: Option<StderrDrain>,
    ceiling: Duration,
    next_id: i64,
}

impl UpstreamSession {
    /// Spawns `upstream` in `cwd` with exactly its declared environment and runs the MCP
    /// handshake. The working dir is the caller's to name, for the reason
    /// [`probe_upstream_tools`] gives.
    ///
    /// # Errors
    /// [`UpstreamProbeFault`] naming the stage that broke.
    pub fn open(
        upstream: &UpstreamCommand,
        cwd: &Path,
        ceiling: Duration,
    ) -> Result<Self, UpstreamProbeFault> {
        let mut child = Command::new(&upstream.command)
            .args(&upstream.args)
            .current_dir(cwd)
            .env_clear()
            .envs(upstream.env.iter().map(|(key, value)| (key, value)))
            .stderr(Stdio::piped())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(UpstreamProbeFault::Spawn)?;
        let stderr = child.stderr.take().map(drain_stderr);
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(UpstreamProbeFault::NoStdio);
        };
        let (responses, reader) = drain(stdout);
        let mut session = Self {
            child,
            stdin: Some(stdin),
            responses,
            reader: Some(reader),
            stderr,
            ceiling,
            next_id: TOOLS_LIST_ID + 1,
        };
        session.handshake().map_err(|fault| session.ended(fault))?;
        Ok(session)
    }

    /// Reaps the child and fills in how it ended when `fault` says it exited.
    fn ended(&mut self, fault: UpstreamProbeFault) -> UpstreamProbeFault {
        if !matches!(fault, UpstreamProbeFault::Exited { .. }) {
            return fault;
        }
        drop(self.stdin.take());
        let _ = self.child.kill();
        let status = self.child.wait();
        let ceiling = self.ceiling;
        let stderr = self
            .stderr
            .take()
            .map(|drain| collect_stderr(drain, ceiling));
        with_exit(fault, status, stderr)
    }

    fn handshake(&mut self) -> Result<(), UpstreamProbeFault> {
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": INITIALIZE_ID,
            "method": "initialize",
            "params": {
                "protocolVersion": PROBE_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "hylla-runtime-driver", "version": "0.1.0"},
            },
        }))?;
        if recv(&self.responses, self.ceiling)?.get("result").is_none() {
            return Err(UpstreamProbeFault::Handshake);
        }
        self.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
    }

    fn send(&mut self, message: &Value) -> Result<(), UpstreamProbeFault> {
        let stdin = self.stdin.as_mut().ok_or(UpstreamProbeFault::NoStdio)?;
        send(stdin, message)
    }

    /// Calls `tool` with `arguments` and returns its JSON result.
    ///
    /// # Errors
    /// [`UpstreamCallFault`]: a dead session, the upstream's own refusal, or an answer with no
    /// JSON result.
    pub fn call_tool(&mut self, tool: &str, arguments: Value) -> Result<Value, UpstreamCallFault> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": tool, "arguments": arguments},
        }))
        .map_err(|fault| self.ended(fault))?;
        let answer = recv(&self.responses, self.ceiling).map_err(|fault| self.ended(fault))?;
        let refused = |message: String| UpstreamCallFault::Refused {
            tool: tool.to_owned(),
            message,
        };
        if let Some(error) = answer.get("error") {
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("no message")
                .to_owned();
            return Err(refused(message));
        }
        let result = answer.get("result").cloned().unwrap_or(Value::Null);
        let text = result
            .get("content")
            .and_then(Value::as_array)
            .and_then(|blocks| blocks.first())
            .and_then(|block| block.get("text"))
            .and_then(Value::as_str);
        if result.get("isError").and_then(Value::as_bool) == Some(true) {
            return Err(refused(text.unwrap_or("no message").to_owned()));
        }
        if let Some(structured) = result.get("structuredContent") {
            return Ok(structured.clone());
        }
        text.and_then(|t| serde_json::from_str(t).ok())
            .ok_or_else(|| UpstreamCallFault::NoResult {
                tool: tool.to_owned(),
            })
    }
}

impl Drop for UpstreamSession {
    fn drop(&mut self) {
        // EOF first, and the ceiling to act on it: a server closes its own records on EOF, and
        // a kill that lands first leaves them open. The kill bounds one that does not exit, and
        // it precedes the join because the reader blocks on the child's stdout.
        drop(self.stdin.take());
        let deadline = std::time::Instant::now() + self.ceiling;
        while matches!(self.child.try_wait(), Ok(None)) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let pipes = std::time::Instant::now() + self.ceiling;
        if let Some(reader) = self.reader.take() {
            let _ = join_within(reader, remaining(pipes));
        }
        if let Some(stderr) = self.stderr.take() {
            let _ = join_within(stderr.handle, remaining(pipes));
        }
    }
}

/// Write one newline-delimited JSON-RPC message.
fn send(stdin: &mut ChildStdin, message: &Value) -> Result<(), UpstreamProbeFault> {
    writeln!(stdin, "{message}").map_err(write_fault)?;
    stdin.flush().map_err(write_fault)
}

/// A broken pipe means the child closed its end, which is the same event as a closed stdout: it
/// is reported as an exit so the child's status and stderr say why, whichever end closed first.
fn write_fault(err: std::io::Error) -> UpstreamProbeFault {
    if err.kind() == std::io::ErrorKind::BrokenPipe {
        return UpstreamProbeFault::Exited {
            status: String::new(),
            stderr: String::new(),
        };
    }
    UpstreamProbeFault::Write(err)
}

/// Await the next id-bearing response, bounded by the caller's ceiling.
///
/// Notifications carry no `id` and are skipped rather than mistaken for an answer; a closed
/// channel means the child closed its stdout, reported as an exit so its own stderr can say why.
/// The ceiling bounds the whole wait, so a server that keeps notifying cannot stretch it.
fn recv(responses: &Receiver<Value>, ceiling: Duration) -> Result<Value, UpstreamProbeFault> {
    let deadline = std::time::Instant::now() + ceiling;
    loop {
        match responses.recv_timeout(remaining(deadline)) {
            Ok(message) if message.get("id").is_some() => return Ok(message),
            Ok(_) => continue,
            Err(RecvTimeoutError::Timeout) => return Err(UpstreamProbeFault::Silent),
            // The caller fills in how the child ended once it has reaped it.
            Err(RecvTimeoutError::Disconnected) => {
                return Err(UpstreamProbeFault::Exited {
                    status: String::new(),
                    stderr: String::new(),
                });
            }
        }
    }
}

/// Read the child's stdout on its own thread so every wait above can be bounded.
///
/// Undecodable lines are skipped, never fatal: a server that prints a stray line must not make
/// its real responses unreachable.
fn drain(stdout: ChildStdout) -> (Receiver<Value>, JoinHandle<()>) {
    let (tx, rx) = channel();
    let handle = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(message) = serde_json::from_str::<Value>(&line)
                && tx.send(message).is_err()
            {
                return;
            }
        }
    });
    (rx, handle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(command: &str, args: &[&str]) -> UpstreamCommand {
        UpstreamCommand {
            command: command.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
            env: Vec::new(),
        }
    }

    /// A working dir for an upstream whose cwd these tests do not look at.
    fn scratch() -> std::path::PathBuf {
        std::env::temp_dir()
    }

    /// A shell upstream that writes its working dir to `record`, then runs `rest`.
    fn records_its_cwd(record: &Path, rest: &str) -> UpstreamCommand {
        declared(
            "/bin/sh",
            &["-c", &format!("pwd -P > '{}'; {rest}", record.display())],
        )
    }

    /// The working dir `record` holds, and `dir`, both resolved, so a symlinked temp root reads
    /// the same on both sides.
    fn recorded_and_expected(
        record: &Path,
        dir: &Path,
    ) -> (std::path::PathBuf, std::path::PathBuf) {
        let written = std::fs::read_to_string(record).expect("the upstream recorded its cwd");
        (
            std::path::PathBuf::from(written.trim_end()),
            dir.canonicalize().expect("canonical dir"),
        )
    }

    /// The grandchild holds stderr until the test drops its private directory. Unlike a fixed
    /// sleep, it also ends when an assertion unwinds the test. No PID is used to send a signal.
    const HOLD_STDERR: &str = "dir=$PWD; (i=0; while [ -d \"$dir\" ] && [ $i -lt 600 ]; do sleep 0.05; i=$((i+1)); done) >/dev/null & echo $! > holder.pid";

    fn release_holder(dir: tempfile::TempDir) {
        let pid = std::fs::read_to_string(dir.path().join("holder.pid")).expect("holder pid");
        let pid: u32 = pid.trim().parse().expect("numeric pid");
        dir.close().expect("release stderr holder");
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let process = std::process::Command::new("ps")
                .args(["-p", &pid.to_string(), "-o", "pid="])
                .output()
                .expect("look up fixture pid");
            if process.status.code() == Some(1)
                && process.stdout.is_empty()
                && process.stderr.is_empty()
            {
                return;
            }
            assert!(process.status.success(), "fixture pid lookup failed");
            assert!(
                std::time::Instant::now() < deadline,
                "fixture holder {pid} still exists"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Closes stdin AND stdout before the probe's next write, then stays alive until the kill.
    /// Measured on macOS under load: a small write straight after the child's close can still
    /// succeed, because the pipe's read end is released a moment later. Closing stdout too means
    /// the probe meets the end on the write or, failing that, on its next read, so the outcome
    /// never depends on which comes first. `exec` leaves no shell behind to hold stderr.
    fn closes_stdin_and_stdout_after_answering() -> String {
        format!(
            "read line; exec 0<&-; echo 'the reason' >&2; \
             echo '{{\"jsonrpc\":\"2.0\",\"id\":{INITIALIZE_ID},\"result\":{{}}}}'; \
             exec 1>&-; exec sleep 3600"
        )
    }

    /// The fixture outlives the write that breaks, so the only way it ends is the kill: a status
    /// naming its own exit would mean the write met a dead process, not a closed stdin.
    fn assert_killed_while_alive(status: &str) {
        assert!(
            status.contains("SIGKILL"),
            "the upstream ended on its own ({status}), so the closed stdin was never what broke"
        );
    }

    mod real_program {
        use super::*;

        /// A probed server starts in the dir its caller names, never in this process's own, which
        /// is whatever checkout the run was launched from.
        #[test]
        fn a_probed_upstream_starts_in_the_named_dir() {
            let record_dir = tempfile::tempdir().expect("tempdir");
            let record = record_dir.path().join("cwd");
            let named = tempfile::tempdir().expect("tempdir");
            probe_upstream_tools(
                &records_its_cwd(&record, "exit 3"),
                named.path(),
                Duration::from_secs(30),
            )
            .expect_err("the upstream exits before answering");
            let (seen, want) = recorded_and_expected(&record, named.path());
            assert_eq!(seen, want);
            let own = std::env::current_dir()
                .expect("cwd")
                .canonicalize()
                .expect("canonical");
            assert_ne!(seen, own, "the probe inherited this process's working dir");
        }

        /// A driven session's server starts in the dir its caller names too.
        #[test]
        fn a_session_upstream_starts_in_the_named_dir() {
            let record_dir = tempfile::tempdir().expect("tempdir");
            let record = record_dir.path().join("cwd");
            let named = tempfile::tempdir().expect("tempdir");
            let answers = format!(
                "read line; echo '{{\"jsonrpc\":\"2.0\",\"id\":{INITIALIZE_ID},\"result\":{{}}}}'; \
             cat >/dev/null"
            );
            let session = UpstreamSession::open(
                &records_its_cwd(&record, &answers),
                named.path(),
                Duration::from_secs(30),
            )
            .unwrap_or_else(|err| panic!("the handshake completes: {err}"));
            drop(session);
            let (seen, want) = recorded_and_expected(&record, named.path());
            assert_eq!(seen, want);
        }

        /// An undeclarable program fails LOUD at the spawn stage rather than yielding an empty pin
        /// set — an empty set would leave the authority the pins narrow wide open.
        #[test]
        fn upstream_probe_refuses_a_program_that_cannot_be_executed() {
            let err = probe_upstream_tools(
                &declared("hylla-no-such-upstream-binary", &[]),
                &scratch(),
                Duration::from_secs(1),
            )
            .expect_err("a missing program cannot be probed");

            assert!(
                matches!(
                    err,
                    RuntimeError::UpstreamProbe {
                        fault: UpstreamProbeFault::Spawn(_),
                        ..
                    }
                ),
                "expected a Spawn fault, got {err:?}"
            );
        }

        /// A server that exits before answering is reported as an exit carrying its own stderr, not
        /// as silence; the wait ends with the process, not at the ceiling.
        #[test]
        fn an_upstream_that_exits_early_reports_its_own_stderr() {
            let started = std::time::Instant::now();
            let err = probe_upstream_tools(
                &declared(
                    "/bin/sh",
                    &["-c", "echo 'api key variable KEY_X is unset' >&2; exit 3"],
                ),
                &scratch(),
                Duration::from_secs(60),
            )
            .expect_err("a dead upstream cannot be probed");
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "the probe waited for the ceiling instead of the exit"
            );
            match &err {
                RuntimeError::UpstreamProbe {
                    fault: UpstreamProbeFault::Exited { status, stderr },
                    ..
                } => {
                    assert!(
                        stderr.contains("api key variable KEY_X is unset"),
                        "{stderr}"
                    );
                    assert!(status.contains('3'), "{status}");
                }
                other => panic!("expected an Exited fault, got {other:?}"),
            }
        }

        /// A grandchild still holding stderr after the upstream exits cannot make the probe wait out
        /// its lifetime: the return is bounded by the ceiling, and what was read so far is reported
        /// with the pipe named as still open.
        #[test]
        fn a_grandchild_holding_stderr_does_not_outlive_the_ceiling() {
            let dir = tempfile::tempdir().expect("holder directory");
            let server = format!("{HOLD_STDERR}; echo 'the reason' >&2; exit 3");
            let started = std::time::Instant::now();
            let err = probe_upstream_tools(
                &declared("/bin/sh", &["-c", &server]),
                dir.path(),
                Duration::from_millis(500),
            )
            .expect_err("a dead upstream cannot be probed");
            let elapsed = started.elapsed();
            assert!(
                elapsed < Duration::from_secs(10),
                "the probe waited {elapsed:?} on a pipe a grandchild held"
            );
            let RuntimeError::UpstreamProbe {
                fault: UpstreamProbeFault::Exited { stderr, .. },
                ..
            } = &err
            else {
                panic!("expected an Exited fault, got {err:?}");
            };
            assert!(stderr.contains("the reason"), "{stderr}");
            assert!(stderr.contains("still held open"), "{stderr}");
            release_holder(dir);
        }

        /// An upstream that closed stdin is reported as having ended, with its stderr, not as a
        /// broken pipe that hides its reason.
        #[test]
        fn a_write_to_a_closed_stdin_reports_the_exit_and_its_stderr() {
            let err = probe_upstream_tools(
                &declared(
                    "/bin/sh",
                    &["-c", &closes_stdin_and_stdout_after_answering()],
                ),
                &scratch(),
                Duration::from_secs(5),
            )
            .expect_err("an upstream that closed stdin cannot be probed");
            let RuntimeError::UpstreamProbe {
                fault: UpstreamProbeFault::Exited { status, stderr },
                ..
            } = &err
            else {
                panic!("expected an Exited fault, got {err:?}");
            };
            assert!(stderr.contains("the reason"), "{stderr}");
            assert_killed_while_alive(status);
        }

        /// A session call whose upstream closed stdin reports the exit and its stderr, not a bare
        /// broken pipe. The call carries more than any pipe buffer holds, so its write cannot finish
        /// into a pipe nobody reads: it blocks until the read end is released and then fails,
        /// whenever that release lands.
        #[test]
        fn a_session_call_into_a_closed_stdin_reports_the_exit_and_its_stderr() {
            let server = format!(
                "read line; \
             echo '{{\"jsonrpc\":\"2.0\",\"id\":{INITIALIZE_ID},\"result\":{{}}}}'; \
             read line; exec 0<&-; echo 'the reason' >&2; exec sleep 3600"
            );
            let mut session = UpstreamSession::open(
                &declared("/bin/sh", &["-c", &server]),
                &scratch(),
                Duration::from_secs(5),
            )
            .unwrap_or_else(|err| panic!("the handshake completes: {err}"));
            let err = session
                .call_tool("anything", json!({"pad": "x".repeat(8 * 1024 * 1024)}))
                .expect_err("a call into a closed stdin cannot succeed");
            let UpstreamCallFault::Session(UpstreamProbeFault::Exited { status, stderr }) = &err
            else {
                panic!("expected an Exited fault, got {err:?}");
            };
            assert!(stderr.contains("the reason"), "{stderr}");
            assert_killed_while_alive(status);
        }

        /// Dropping a session whose server left a grandchild holding stderr returns within the
        /// ceiling rather than that grandchild's lifetime.
        #[test]
        fn dropping_a_session_is_bounded_when_a_grandchild_holds_stderr() {
            let dir = tempfile::tempdir().expect("holder directory");
            let server = format!(
                "{HOLD_STDERR}; read line; \
             echo '{{\"jsonrpc\":\"2.0\",\"id\":{INITIALIZE_ID},\"result\":{{}}}}'; \
             exec cat >/dev/null"
            );
            let session = UpstreamSession::open(
                &declared("/bin/sh", &["-c", &server]),
                dir.path(),
                Duration::from_millis(500),
            )
            .unwrap_or_else(|err| panic!("the handshake completes: {err}"));
            let started = std::time::Instant::now();
            drop(session);
            let elapsed = started.elapsed();
            assert!(
                elapsed < Duration::from_secs(10),
                "the drop waited {elapsed:?} on a pipe a grandchild held"
            );
            release_holder(dir);
        }

        /// Only the end of a long stderr rides the fault, and the cut is stated.
        #[test]
        fn a_long_stderr_is_cut_to_its_end_and_says_so() {
            let err = probe_upstream_tools(
            &declared(
                "/bin/sh",
                &[
                    "-c",
                    "i=0; while [ $i -lt 2000 ]; do echo \"line $i of noise\" >&2; i=$((i+1)); done; \
                     echo 'the real reason' >&2; exit 1",
                ],
            ),
            &scratch(),
            Duration::from_secs(60),
        )
        .expect_err("a dead upstream cannot be probed");
            let RuntimeError::UpstreamProbe {
                fault: UpstreamProbeFault::Exited { stderr, .. },
                ..
            } = &err
            else {
                panic!("expected an Exited fault, got {err:?}");
            };
            assert!(stderr.ends_with("the real reason"), "{stderr}");
            assert!(stderr.contains("earlier bytes not shown"), "{stderr}");
            assert!(stderr.len() < STDERR_TAIL_BYTES + 128, "{}", stderr.len());
        }

        /// A notification the server sends before a reply carries no `id`, so it is never taken as
        /// that reply. A board-channel serve with items waiting does exactly this: it may push a
        /// `notifications/claude/channel` event the moment it is initialised.
        #[test]
        fn a_notification_before_a_reply_is_never_taken_as_the_reply() {
            let notify = r#"{"jsonrpc":"2.0","method":"notifications/claude/channel","params":{"content":"x"}}"#;
            let server = format!(
                "read line; echo '{notify}'; \
             echo '{{\"jsonrpc\":\"2.0\",\"id\":{INITIALIZE_ID},\"result\":{{}}}}'; \
             read line; read line; echo '{notify}'; \
             echo '{{\"jsonrpc\":\"2.0\",\"id\":{TOOLS_LIST_ID},\"result\":{{\"tools\":[]}}}}'; \
             cat >/dev/null"
            );
            let tools = probe_upstream_tools(
                &declared("/bin/sh", &["-c", &server]),
                &scratch(),
                Duration::from_secs(30),
            )
            .unwrap_or_else(|err| panic!("the probe reads past each notification: {err}"));
            assert!(tools.is_empty(), "{tools:?}");

            let session_server = format!(
                "read line; echo '{notify}'; \
             echo '{{\"jsonrpc\":\"2.0\",\"id\":{INITIALIZE_ID},\"result\":{{}}}}'; \
             read line; read line; echo '{notify}'; \
             echo '{{\"jsonrpc\":\"2.0\",\"id\":{},\"result\":{{\"structuredContent\":{{\"ok\":true}}}}}}'; \
             cat >/dev/null",
                TOOLS_LIST_ID + 1
            );
            let mut session = UpstreamSession::open(
                &declared("/bin/sh", &["-c", &session_server]),
                &scratch(),
                Duration::from_secs(30),
            )
            .unwrap_or_else(|err| panic!("the handshake reads past a notification: {err}"));
            let answer = session
                .call_tool("anything", serde_json::json!({}))
                .unwrap_or_else(|err| panic!("the call reads past a notification: {err}"));
            assert_eq!(answer, serde_json::json!({"ok": true}));
        }

        /// A server that keeps notifying but never answers cannot stretch the caller's ceiling: the
        /// bound covers the whole wait for the reply, not each line read on the way.
        #[test]
        fn notifications_cannot_stretch_the_ceiling() {
            let server = "read line; i=0; while [ $i -lt 200 ]; do \
             echo '{\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\",\"params\":{}}'; \
             sleep 0.05; i=$((i+1)); done; cat >/dev/null";
            let started = std::time::Instant::now();
            let err = probe_upstream_tools(
                &declared("/bin/sh", &["-c", server]),
                &scratch(),
                Duration::from_millis(300),
            )
            .expect_err("a server that never answers cannot be probed");
            let elapsed = started.elapsed();
            assert!(
                elapsed < Duration::from_secs(5),
                "the probe waited {elapsed:?}: each notification restarted the ceiling"
            );
            assert!(
                matches!(
                    err,
                    RuntimeError::UpstreamProbe {
                        fault: UpstreamProbeFault::Silent,
                        ..
                    }
                ),
                "expected a Silent fault, got {err:?}"
            );
        }

        /// A server that never answers is bounded by the CALLER's ceiling and surfaces as a typed
        /// silence — a probe that waited forever would wedge the assembly that called it.
        #[test]
        fn upstream_probe_bounds_a_server_that_never_answers() {
            let started = std::time::Instant::now();
            let err = probe_upstream_tools(
                &declared("sh", &["-c", "exec sleep 30"]),
                &scratch(),
                Duration::from_millis(200),
            )
            .expect_err("a silent upstream cannot be probed");
            let elapsed = started.elapsed();

            // The RETURN must be bounded, not merely the individual wait: joining the reader before
            // killing the child would still yield this fault after the child's own 30s lifetime.
            assert!(
                elapsed < Duration::from_secs(10),
                "the probe returned only after {elapsed:?} — the ceiling did not bound the call"
            );
            assert!(
                matches!(
                    err,
                    RuntimeError::UpstreamProbe {
                        fault: UpstreamProbeFault::Silent,
                        ..
                    }
                ),
                "expected a Silent fault, got {err:?}"
            );
        }
    }
}
