//! A deterministic stand-in for a MODEL-driven enrichment agent, spending no tokens.
//!
//! DL-193 puts every summary behind a spawned harness agent, so nothing can observe a spawn end to
//! end without a program that behaves like one. This is that program: it reads the `.mcp.json` its
//! run dir was seeded with, opens a real stdio MCP session against whatever upstream that file
//! DECLARES, and drains the enrichment frontier through the shipped wire tools. It is test
//! orchestration driving the production surface — never a substitute for it, and never a second
//! implementation of anything the server owns.
//!
//! Invoked exactly the way the harness invokes a real agent: generated isolation flags first, the
//! task as the final positional argument.
//!
//! ```text
//! scripted_enrichment_agent --mcp-config <path> '{"artifact_id":"…","branch":"…"}'
//! ```
//!
//! Exit 0 means the frontier reported empty. EVERY other outcome is a non-zero exit whose stderr
//! line names the wire method that broke, because a caller that read a refusal as a completed
//! drain would grade an unsummarized corpus as enriched.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use serde_json::{Value, json};

/// The wire dialect this client DECLARES. Matches `hylla-runtime`'s own probe so both clients
/// negotiate identically against one server.
const PROTOCOL_VERSION: &str = "2025-11-25";

/// Ceiling on any single response. A scripted agent that waits forever wedges the suite that
/// spawned it, and a wedge is harder to diagnose than a named timeout.
const RESPONSE_CEILING: Duration = Duration::from_secs(60);

/// Bound on drain passes. The loop terminates on an empty frontier; this exists so a server that
/// keeps re-offering an unsummarizable unit fails LOUD instead of spinning.
const MAX_PASSES: usize = 256;

/// Stamped onto every submission so a corpus read can tell this agent's prose from a model's.
const ALGO_PROVENANCE: &str = "scripted-enrichment-agent@0.1.0";

/// The prompt/algorithm version this agent's summaries were produced under.
const ALGO_VERSION: &str = "1";

fn main() {
    if let Err(failure) = run() {
        eprintln!("scripted_enrichment_agent: {failure}");
        std::process::exit(1);
    }
}

/// What the task argument must carry: the mandatory authority triple every enrichment tool pins on.
struct Task {
    artifact_id: String,
    branch: String,
    version_pin: String,
}

/// Parse `--mcp-config <path>` plus the trailing task JSON.
///
/// Unknown flags are REFUSED rather than skipped: a misspelled flag that silently becomes a
/// positional would make the task argument whatever happened to come last.
fn parse_args() -> Result<(String, Task), String> {
    let mut mcp_config = None;
    let mut task_json = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mcp-config" => {
                mcp_config = Some(
                    args.next()
                        .ok_or_else(|| "--mcp-config needs a path".to_string())?,
                );
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown flag `{other}`"));
            }
            other => task_json = Some(other.to_string()),
        }
    }

    let mcp_config = mcp_config.ok_or_else(|| "--mcp-config <path> is required".to_string())?;
    let task_json = task_json
        .ok_or_else(|| "the task JSON is required as the final positional argument".to_string())?;
    let task: Value = serde_json::from_str(&task_json)
        .map_err(|err| format!("the task argument is not JSON: {err}"))?;
    let field = |name: &str| -> Result<String, String> {
        task.get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| format!("the task JSON has no string `{name}`"))
    };

    Ok((
        mcp_config,
        Task {
            artifact_id: field("artifact_id")?,
            branch: field("branch")?,
            // A pin the task did not state is the request for latest, matching the wire default
            // every read surface owes.
            version_pin: task
                .get("version_pin")
                .and_then(Value::as_str)
                .unwrap_or("@LATEST")
                .to_owned(),
        },
    ))
}

/// The upstream a seeded `.mcp.json` DECLARES.
struct Upstream {
    command: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
}

/// Read the run dir's MCP config and return the single upstream it declares.
///
/// The ONLY source of the program to spawn. There is deliberately no compiled program name and no
/// PATH lookup to fall back to: a fallback would let an agent talk to a server nobody declared, and
/// the whole isolation contract is that the seeded file decides.
///
/// Two servers is an error, not a choice — silent precedence over a declaration is the failure mode
/// this refuses.
fn read_upstream(path: &str) -> Result<Upstream, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("the declared MCP config `{path}` could not be read: {err}"))?;
    let config: Value = serde_json::from_str(&text)
        .map_err(|err| format!("the declared MCP config `{path}` is not JSON: {err}"))?;
    let servers = config
        .get("mcpServers")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("the declared MCP config `{path}` has no `mcpServers` object"))?;
    if servers.len() != 1 {
        return Err(format!(
            "the declared MCP config `{path}` names {} servers; exactly one is required",
            servers.len()
        ));
    }
    let (name, entry) = servers.iter().next().expect("length checked above");
    let command = entry
        .get("command")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("MCP server `{name}` declares no `command`"))?
        .to_owned();
    let args = match entry.get("args") {
        None => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                item.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("MCP server `{name}` has a non-string arg"))
            })
            .collect::<Result<Vec<_>, _>>()?,
        Some(_) => return Err(format!("MCP server `{name}`'s `args` is not an array")),
    };
    let env = match entry.get("env") {
        None => BTreeMap::new(),
        Some(Value::Object(map)) => map
            .iter()
            .map(|(key, value)| {
                value
                    .as_str()
                    .map(|value| (key.clone(), value.to_owned()))
                    .ok_or_else(|| format!("MCP server `{name}`'s env `{key}` is not a string"))
            })
            .collect::<Result<BTreeMap<_, _>, _>>()?,
        Some(_) => return Err(format!("MCP server `{name}`'s `env` is not an object")),
    };
    Ok(Upstream { command, args, env })
}

/// One newline-delimited JSON-RPC session over a child's stdio.
struct Session {
    stdin: ChildStdin,
    responses: Receiver<Value>,
    next_id: i64,
}

impl Session {
    /// Complete the handshake, or fail naming `initialize`.
    fn open(stdin: ChildStdin, stdout: ChildStdout) -> Result<Self, String> {
        let mut session = Self {
            stdin,
            responses: drain(stdout),
            next_id: 1,
        };
        let response = session.request(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "scripted-enrichment-agent", "version": "0.1.0"},
            }),
        )?;
        if response.get("result").is_none() {
            return Err(format!("initialize was refused: {response}"));
        }
        session.notify("notifications/initialized")?;
        Ok(session)
    }

    /// Send a notification (no id, no answer).
    fn notify(&mut self, method: &str) -> Result<(), String> {
        self.send(&json!({"jsonrpc": "2.0", "method": method}))
    }

    /// Send an id-bearing request and await its answer.
    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            match self.responses.recv_timeout(RESPONSE_CEILING) {
                // Ids are issued strictly in order over one connection, so the first id-bearing
                // message IS this request's answer; notifications are skipped, never mistaken for
                // one.
                Ok(message) if message.get("id").is_some() => return Ok(message),
                Ok(_) => continue,
                Err(RecvTimeoutError::Timeout) => {
                    return Err(format!("`{method}` sent no response before the ceiling"));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!("the upstream died during `{method}`"));
                }
            }
        }
    }

    /// Call one tool and return its structured output.
    ///
    /// A refusal, a tool-level error, or a response missing `structuredContent` all fail LOUD
    /// naming the tool, so a caller can never read a broken exchange as a completed step.
    fn call_tool(&mut self, tool: &str, arguments: Value) -> Result<Value, String> {
        let response = self.request("tools/call", json!({"name": tool, "arguments": arguments}))?;
        if let Some(error) = response.get("error") {
            return Err(format!("`{tool}` was refused: {error}"));
        }
        let result = response
            .get("result")
            .ok_or_else(|| format!("`{tool}` answered without a result: {response}"))?;
        if result.get("isError") == Some(&Value::Bool(true)) {
            return Err(format!("`{tool}` reported a tool error: {result}"));
        }
        result
            .get("structuredContent")
            .cloned()
            .ok_or_else(|| format!("`{tool}` answered without structuredContent: {result}"))
    }

    fn send(&mut self, message: &Value) -> Result<(), String> {
        writeln!(self.stdin, "{message}")
            .and_then(|()| self.stdin.flush())
            .map_err(|err| format!("writing to the upstream failed: {err}"))
    }
}

/// Read the child's stdout on its own thread so every wait can be bounded.
///
/// Undecodable lines are skipped: a server that prints a stray line must not make its real
/// responses unreachable.
fn drain(stdout: ChildStdout) -> Receiver<Value> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(message) = serde_json::from_str::<Value>(&line)
                && tx.send(message).is_err()
            {
                return;
            }
        }
    });
    rx
}

fn run() -> Result<(), String> {
    let (mcp_config, task) = parse_args()?;
    let upstream = read_upstream(&mcp_config)?;

    let mut child = Command::new(&upstream.command)
        .args(&upstream.args)
        .envs(&upstream.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // Inherited, not nulled: the upstream's own diagnostics are the only explanation a caller
        // gets when the server exits before it answers.
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|err| {
            format!(
                "spawning the declared upstream `{}` failed: {err}",
                upstream.command
            )
        })?;

    let outcome = match (child.stdin.take(), child.stdout.take()) {
        (Some(stdin), Some(stdout)) => Session::open(stdin, stdout).and_then(|mut session| {
            let submitted = drain_frontier(&mut session, &task)?;
            // stdin drops with the session, which is the documented cancellation point.
            drop(session);
            Ok(submitted)
        }),
        _ => Err("the spawned upstream exposed no stdio pipes".to_string()),
    };

    let _ = child.kill();
    let _ = child.wait();

    let submitted = outcome?;
    // The report is a convenience for a caller choosing WHICH nodes to inspect; the corpus is what
    // says whether they were enriched.
    println!("{}", json!({"submitted": submitted}));
    Ok(())
}

/// Poll the ready feed, summarize everything it offers, and re-poll until it reports empty.
///
/// Re-polling is the whole point: a containment parent only becomes ready once its children carry
/// summaries, so a single pass leaves the chain half done.
fn drain_frontier(session: &mut Session, task: &Task) -> Result<Vec<String>, String> {
    let authority = json!({
        "artifact_id": task.artifact_id,
        "branch": task.branch,
        "version_pin": task.version_pin,
    });
    let mut submitted = Vec::new();

    for _ in 0..MAX_PASSES {
        let ready = session.call_tool("hylla_enrichment_ready", authority.clone())?;
        let units = ready
            .get("units")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("`hylla_enrichment_ready` answered without units: {ready}"))?
            .clone();
        if units.is_empty() {
            return Ok(submitted);
        }

        let mut submitted_this_pass = 0usize;
        for unit in &units {
            let node_ids = unit
                .get("node_ids")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    format!("`hylla_enrichment_ready` returned a unit without node_ids: {unit}")
                })?;
            for node_id in node_ids {
                let node_id = node_id.as_str().ok_or_else(|| {
                    format!("`hylla_enrichment_ready` returned a non-string node id: {unit}")
                })?;
                summarize(session, &authority, node_id)?;
                submitted.push(node_id.to_owned());
                submitted_this_pass += 1;
            }
        }
        // A frontier that offers work nothing can take would otherwise spin to MAX_PASSES.
        if submitted_this_pass == 0 {
            return Err(
                "`hylla_enrichment_ready` offered units carrying no nodes — the frontier cannot \
                 drain"
                    .to_string(),
            );
        }
    }

    Err(format!(
        "the ready frontier still offered work after {MAX_PASSES} passes"
    ))
}

/// Read one node's grounding context, then submit its summary. A rejected item is fatal.
fn summarize(session: &mut Session, authority: &Value, node_id: &str) -> Result<(), String> {
    let mut context_args = authority.clone();
    context_args["node_id"] = json!(node_id);
    // Called for its REFUSALS as much as its prose: an agent that submitted without reading
    // grounding would pass a gate that only checks the write.
    session.call_tool("hylla_enrichment_context", context_args)?;

    let output = session.call_tool(
        "hylla_submit_summary",
        json!({
            "artifact_id": authority["artifact_id"],
            "branch": authority["branch"],
            "items": [{
                "node_id": node_id,
                "summary": format!("scripted grounded summary of {node_id}"),
                "algo_provenance": ALGO_PROVENANCE,
                "algo_version": ALGO_VERSION,
            }],
        }),
    )?;

    let outcomes = output
        .get("outcomes")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("`hylla_submit_summary` answered without outcomes: {output}"))?;
    for outcome in outcomes {
        if outcome.get("accepted") != Some(&Value::Bool(true)) {
            return Err(format!(
                "`hylla_submit_summary` rejected `{node_id}`: {outcome}"
            ));
        }
    }
    Ok(())
}
