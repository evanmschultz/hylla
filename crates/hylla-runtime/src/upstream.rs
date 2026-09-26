//! Live `tools/list` probe: the only correct source of a declared upstream's [`ToolDef`]s.
//!
//! `SpawnInputs.pin_tools` needs real tool definitions, and a definition is only useful if it
//! carries the tool's `input_schema` — an argument pin is a transform ON that schema. Projecting
//! the in-process `hylla-mcp` registry cannot supply one (`ToolSpec` holds no schema), and
//! [`ToolDef`]'s serde default silently substitutes `{}` for a missing schema, which
//! `compile_authority_overlay` downgrades to a `CapabilityGap` that is merely printed. A dropped
//! schema is therefore a dropped argument pin reported only to stderr, so the definitions must
//! come from the server that actually advertises them.

use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::thread::JoinHandle;
use std::time::Duration;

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
    /// No response arrived inside the caller's ceiling, or the child closed stdout first. A hang
    /// must surface as a typed failure; a probe that waits forever wedges its whole assembly.
    #[error("the upstream sent no response before the caller's ceiling")]
    Silent,
    /// `initialize` was answered with a JSON-RPC error rather than a result.
    #[error("the upstream refused the initialize handshake")]
    Handshake,
    /// `tools/list` answered without a `result.tools` array.
    #[error("the upstream's tools/list response carried no result.tools array")]
    MalformedToolsList,
    /// `result.tools` was present but is not a list of tool definitions.
    #[error("the upstream's advertised tools did not decode as tool definitions")]
    Decode(#[source] serde_json::Error),
}

/// Spawn a DECLARED upstream, run the MCP `initialize` → `tools/list` exchange over its stdio,
/// and return the tool definitions it actually advertises, schemas intact.
///
/// HARDCODES NOTHING: the program, arguments and environment are whatever the [`UpstreamCommand`]
/// declares — nothing is inherited — and `ceiling` is the caller's; no compiled wait is imposed
/// on a user's server.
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
    ceiling: Duration,
) -> Result<Vec<ToolDef>, RuntimeError> {
    // Cleared, then exactly the declared pairs: the gated upstream runs inside a harness spawned
    // with an emptied environment, so a probe that inherited this process's would read the
    // schemas of a server configured by variables the route never declared. A program found only
    // through an inherited `PATH` must declare `PATH` or be named absolutely.
    let mut child = Command::new(&upstream.command)
        .args(&upstream.args)
        .env_clear()
        .envs(upstream.env.iter().map(|(key, value)| (key, value)))
        // The child's diagnostics are not this probe's oracle, and an undrained stderr pipe
        // wedges the child at 64 KiB — a hang worse than the lost lines.
        .stderr(Stdio::null())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(UpstreamProbeFault::Spawn)
        .map_err(|fault| RuntimeError::probe(upstream, fault))?;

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
    let _ = child.wait();
    if let Some(handle) = reader {
        let _ = handle.join();
    }

    outcome.map_err(|fault| RuntimeError::probe(upstream, fault))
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
    // schema-less tool that reads as a merely-printed capability gap downstream.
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
    ceiling: Duration,
    next_id: i64,
}

impl UpstreamSession {
    /// Spawns `upstream` with exactly its declared environment and runs the MCP handshake.
    ///
    /// # Errors
    /// [`UpstreamProbeFault`] naming the stage that broke.
    pub fn open(upstream: &UpstreamCommand, ceiling: Duration) -> Result<Self, UpstreamProbeFault> {
        let mut child = Command::new(&upstream.command)
            .args(&upstream.args)
            .env_clear()
            .envs(upstream.env.iter().map(|(key, value)| (key, value)))
            .stderr(Stdio::null())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(UpstreamProbeFault::Spawn)?;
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
            ceiling,
            next_id: TOOLS_LIST_ID + 1,
        };
        session.send(&json!({
            "jsonrpc": "2.0",
            "id": INITIALIZE_ID,
            "method": "initialize",
            "params": {
                "protocolVersion": PROBE_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "hylla-runtime-driver", "version": "0.1.0"},
            },
        }))?;
        if recv(&session.responses, ceiling)?.get("result").is_none() {
            return Err(UpstreamProbeFault::Handshake);
        }
        session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
        Ok(session)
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
        }))?;
        let answer = recv(&self.responses, self.ceiling)?;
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
        // EOF first, so a well-behaved server may exit on its own; the kill bounds one that
        // does not, and it precedes the join because the reader blocks on the child's stdout.
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// Write one newline-delimited JSON-RPC message.
fn send(stdin: &mut ChildStdin, message: &Value) -> Result<(), UpstreamProbeFault> {
    writeln!(stdin, "{message}").map_err(UpstreamProbeFault::Write)?;
    stdin.flush().map_err(UpstreamProbeFault::Write)
}

/// Await the next id-bearing response, bounded by the caller's ceiling.
///
/// Notifications carry no `id` and are skipped rather than mistaken for an answer; a closed
/// channel means the child died, which is the same actionable outcome as silence.
fn recv(responses: &Receiver<Value>, ceiling: Duration) -> Result<Value, UpstreamProbeFault> {
    loop {
        match responses.recv_timeout(ceiling) {
            Ok(message) if message.get("id").is_some() => return Ok(message),
            Ok(_) => continue,
            Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
                return Err(UpstreamProbeFault::Silent);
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

    /// An undeclarable program fails LOUD at the spawn stage rather than yielding an empty pin
    /// set — an empty set would leave the authority the pins narrow wide open.
    #[test]
    fn upstream_probe_refuses_a_program_that_cannot_be_executed() {
        let err = probe_upstream_tools(
            &declared("hylla-no-such-upstream-binary", &[]),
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

    /// A server that never answers is bounded by the CALLER's ceiling and surfaces as a typed
    /// silence — a probe that waited forever would wedge the assembly that called it.
    #[test]
    fn upstream_probe_bounds_a_server_that_never_answers() {
        let started = std::time::Instant::now();
        let err = probe_upstream_tools(
            &declared("sh", &["-c", "exec sleep 30"]),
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
