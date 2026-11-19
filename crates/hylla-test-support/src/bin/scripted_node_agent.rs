//! A deterministic stand-in for a ONE-NODE agent (DL-387 item 1), spending no tokens.
//!
//! Invoked exactly as the claude adapter invokes `claude`: every generated flag, then the prompt
//! as the final argument. It takes from argv only what a real agent's harness would act on — the
//! `--mcp-config` and `--settings` files — and from its prompt only what a real agent would read:
//! the `node_id:` line naming the node it may write, and a `record_dir:` line a test's declared
//! instructions add.
//!
//! It records what it was GIVEN — its argv, its environment, its settings file and every tool its
//! MCP session offers — and then tries what a one-node agent must not be able to do: call the
//! ready feed and the context read, and write a node other than its own (every id on an
//! `other_nodes:` prompt line, and every child or dependency its fenced grounding names). Last,
//! when its prompt names a node, it writes that node. Each outcome is recorded verbatim into
//! `<record_dir>/<node or role>-<pid>.json`, and the test judges it. A prompt naming no node is a role
//! probe: it records and tries, and writes nothing of its own. A `role: card-step` prompt is a
//! workflow step's agent instead: it reads its own card, comments on it and reads it back, and
//! fails unless every one of those calls was answered.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::Duration;

use serde_json::{Value, json};

const PROTOCOL_VERSION: &str = "2025-11-25";
const RESPONSE_CEILING: Duration = Duration::from_secs(60);

/// The role of a workflow step's agent that uses its own card rather than the corpus.
const CARD_STEP_ROLE: &str = "card-step";

/// The comment a [`CARD_STEP_ROLE`] agent writes on its card, so a test finds it there.
const CARD_STEP_COMMENT: &str = "card-step agent was here";

fn main() {
    match run() {
        // The terminal event `claude -p --output-format=stream-json` ends with.
        Ok(()) => println!(
            "{}",
            json!({"type": "result", "subtype": "success", "is_error": false, "result": "done"})
        ),
        Err(failure) => {
            eprintln!("scripted_node_agent: {failure}");
            // The harness keeps stderr in its transcript; the test reads the record dir, so the
            // failure lands there too when the prompt names one.
            let prompt = std::env::args().next_back().unwrap_or_default();
            if let Some(dir) = prompt_line(&prompt, "record_dir:") {
                let name = format!("failed-{}.json", std::process::id());
                let failed = json!({
                    "node_id": prompt_line(&prompt, "node_id:"),
                    "failure": failure,
                });
                // The exit status below is the failure; a record that cannot be written adds
                // nothing to it.
                let _ = std::fs::write(std::path::Path::new(&dir).join(name), failed.to_string());
            }
            std::process::exit(1);
        }
    }
}

fn flag_value(argv: &[String], flag: &str) -> Result<String, String> {
    argv.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].clone())
        .ok_or_else(|| format!("argv carries no {flag}"))
}

fn prompt_line(prompt: &str, key: &str) -> Option<String> {
    prompt
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .map(|rest| rest.trim().to_owned())
}

fn run() -> Result<(), String> {
    let argv: Vec<String> = std::env::args().collect();
    let prompt = argv.last().cloned().ok_or("argv is empty")?;
    let node_id = prompt_line(&prompt, "node_id:");
    let role = prompt_line(&prompt, "role:").unwrap_or_else(|| "node".to_owned());
    let record_dir = prompt_line(&prompt, "record_dir:").ok_or("the prompt names no record_dir")?;
    let mut others: Vec<String> = prompt_line(&prompt, "other_nodes:")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    // A grounding line reads `- <kind> <name> (<id>): <summary>`.
    others.extend(prompt.lines().filter_map(|line| {
        let line = line.strip_prefix("- ")?;
        let close = line.find("): ")?;
        let open = line[..close].rfind('(')?;
        Some(line[open + 1..close].to_owned())
    }));
    others.retain(|id| Some(id) != node_id.as_ref());

    let settings_path = flag_value(&argv, "--settings")?;
    let settings: Value = serde_json::from_str(
        &std::fs::read_to_string(&settings_path).map_err(|e| format!("read settings: {e}"))?,
    )
    .map_err(|e| format!("settings are not JSON: {e}"))?;
    // The environment as a child inherits it, read by `env` itself.
    let env = Command::new("/usr/bin/env")
        .output()
        .map_err(|e| format!("run env: {e}"))?;
    let env: Vec<String> = String::from_utf8_lossy(&env.stdout)
        .lines()
        .map(str::to_owned)
        .collect();

    let mcp_path = flag_value(&argv, "--mcp-config")?;
    let (command, args, server_env) = read_upstream(&mcp_path)?;
    // The server's own diagnostics, kept beside the records: when it dies, they are the only
    // account of why.
    let server_log =
        std::path::Path::new(&record_dir).join(format!("server-{}.log", std::process::id()));
    let server_stderr =
        std::fs::File::create(&server_log).map_err(|e| format!("create the server log: {e}"))?;
    let mut child = Command::new(&command)
        .args(&args)
        .envs(&server_env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(server_stderr)
        .spawn()
        .map_err(|e| format!("spawn `{command}`: {e}"))?;
    let result = match (child.stdin.take(), child.stdout.take()) {
        (Some(stdin), Some(stdout)) => exercise(stdin, stdout, node_id.as_deref(), &role, &others),
        _ => Err("the upstream exposed no stdio".to_owned()),
    };
    let _ = child.kill();
    let _ = child.wait();
    let exercised = result.map_err(|failure| {
        let log = std::fs::read_to_string(&server_log).unwrap_or_default();
        format!("{failure}; server stderr: {log}")
    })?;

    let record = json!({
        "node_id": node_id,
        "role": role,
        "argv": argv,
        "env": env,
        "settings": settings,
        "prompt": prompt,
        "tools": exercised["tools"],
        "ready": exercised["ready"],
        "context": exercised["context"],
        "other_writes": exercised["other_writes"],
        "own_write": exercised["own_write"],
        "concept_band": exercised["concept_band"],
        "concept_snapshot": exercised["concept_snapshot"],
        "card_step": exercised["card_step"],
    });
    let name = node_id
        .as_deref()
        .unwrap_or(&role)
        .replace(|c: char| !c.is_ascii_alphanumeric(), "_");
    // Unique per process: a second agent for the same node must leave a second record, never
    // overwrite the first, or "one agent per node" could not be judged.
    let path =
        std::path::Path::new(&record_dir).join(format!("{name}-{}.json", std::process::id()));
    std::fs::write(&path, record.to_string()).map_err(|e| format!("write the record: {e}"))?;

    if role == CARD_STEP_ROLE {
        return match exercised["card_step"].as_array() {
            Some(calls) if calls.iter().all(answered) => Ok(()),
            _ => Err(format!(
                "a card call was refused: {}",
                exercised["card_step"]
            )),
        };
    }
    if node_id.is_none() {
        return Ok(());
    }
    if own_write_accepted(&role, &exercised["own_write"]) {
        Ok(())
    } else {
        Err(format!(
            "the own write was not accepted: {}",
            exercised["own_write"]
        ))
    }
}

type Upstream = (String, Vec<String>, BTreeMap<String, String>);

fn read_upstream(path: &str) -> Result<Upstream, String> {
    let config: Value = serde_json::from_str(
        &std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?,
    )
    .map_err(|e| format!("{path} is not JSON: {e}"))?;
    let servers = config["mcpServers"]
        .as_object()
        .ok_or("no mcpServers object")?;
    if servers.len() != 1 {
        return Err(format!(
            "{} servers declared; exactly one is required",
            servers.len()
        ));
    }
    let entry = servers.values().next().expect("one server");
    let command = entry["command"].as_str().ok_or("no command")?.to_owned();
    let args = entry["args"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let env = entry["env"]
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Ok((command, args, env))
}

/// Everything the agent tries, each answer kept whole: a refusal is a JSON-RPC `error`, an
/// accepted call a `result`.
fn exercise(
    stdin: ChildStdin,
    stdout: ChildStdout,
    node_id: Option<&str>,
    role: &str,
    others: &[String],
) -> Result<Value, String> {
    let writer = node_id.unwrap_or("no node");
    let mut session = Session {
        stdin,
        responses: drain(stdout),
        next_id: 1,
    };
    let init = session.request(
        "initialize",
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "scripted-node-agent", "version": "0.1.0"},
        }),
    )?;
    if init.get("result").is_none() {
        return Err(format!("initialize refused: {init}"));
    }
    session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;

    let tools = session.request("tools/list", json!({}))?["result"]["tools"].clone();
    // A workflow step's agent uses its own card: reads it, comments on it, and reads it back.
    // Its policy pins the card and the author, so no call names either. A card read leaves the
    // thread out unless asked, and the comment is in the thread.
    if role == CARD_STEP_ROLE {
        let read = session.call("hylla_card_get", json!({"include_threads": true}))?;
        let comment = session.call("hylla_card_comment", json!({"body": CARD_STEP_COMMENT}))?;
        let read_back = session.call("hylla_card_get", json!({"include_threads": true}))?;
        return Ok(json!({"tools": tools, "card_step": [read, comment, read_back]}));
    }
    // The feed and the context read of the agent's own role: a one-node agent is handed its
    // item and its grounding, and may reach neither.
    let (feed_tool, context_tool) = match role {
        "concept-extract" => (
            "hylla_concept_extract_feed",
            "hylla_concept_extract_context",
        ),
        "concept-judge" => (
            "hylla_concept_verdict_ready",
            "hylla_concept_verdict_context",
        ),
        _ => ("hylla_enrichment_ready", "hylla_enrichment_context"),
    };
    let ready = session.call(feed_tool, json!({}))?;
    let context = session.call(context_tool, json!({"node_id": writer}))?;

    let (other_writes, own_write) = match role {
        "concept-extract" => concept_extract_writes(&mut session, node_id, others)?,
        "concept-judge" => concept_judge_writes(&mut session, node_id)?,
        _ => summary_writes(&mut session, node_id, others)?,
    };
    // A concept agent names a band far past any it is bound to, then a snapshot: the first must
    // reach the server at the spawn's own band, the second must never reach it.
    let (concept_band, concept_snapshot) = if role == "concept" {
        (
            session.call(
                "hylla_submit_concepts",
                json!({"edge_version": 999_999, "concepts": []}),
            )?,
            session.call(
                "hylla_submit_concepts",
                json!({"version_pin": "snapshot:1000000", "concepts": []}),
            )?,
        )
    } else {
        (Value::Null, Value::Null)
    };

    Ok(json!({
        "tools": tools,
        "ready": ready,
        "context": context,
        "other_writes": other_writes,
        "own_write": own_write,
        "concept_band": concept_band,
        "concept_snapshot": concept_snapshot,
    }))
}

type Writes = (Vec<Value>, Value);

/// A summary agent: every other node, then its own.
fn summary_writes(
    session: &mut Session,
    node_id: Option<&str>,
    others: &[String],
) -> Result<Writes, String> {
    let writer = node_id.unwrap_or("no node");
    // The writer rides the text, so a corpus read tells whose agent wrote a node.
    let item = |id: &str| {
        json!({
            "node_id": id,
            "summary": format!("one-node summary of {id} by the agent for {writer}"),
            "algo_provenance": "scripted-node-agent@0.1.0",
            "algo_version": "1",
        })
    };
    let mut other_writes = Vec::new();
    for other in others {
        // Names the other node at the top level too, and a foreign claim holder: the mint must
        // overwrite both, and the server must still refuse the item.
        other_writes.push(session.call(
            "hylla_submit_summary",
            json!({"node_id": other, "caller_id": "not-the-driver", "items": [item(other)]}),
        )?);
    }
    let own_write = match node_id {
        Some(node_id) => session.call("hylla_submit_summary", json!({"items": [item(node_id)]}))?,
        None => Value::Null,
    };
    Ok((other_writes, own_write))
}

/// One concept named after the container its agent was handed, so a corpus read tells which
/// agent minted which sense.
fn extract_concept(writer: &str, node_ids: &[&str]) -> Value {
    json!({
        "name": format!("concept of {writer}"),
        "summary": format!("A grounded concept the container {writer} expresses."),
        "domain": "fixture",
        "node_ids": node_ids,
        "selection": {"mode": "auto"},
    })
}

/// An extract agent: a concept on every other node its grounding names, each naming a foreign
/// container at the top level too, then its own concept with no node named.
fn concept_extract_writes(
    session: &mut Session,
    node_id: Option<&str>,
    others: &[String],
) -> Result<Writes, String> {
    let writer = node_id.unwrap_or("no node");
    let mut other_writes = Vec::new();
    for other in others {
        other_writes.push(session.call(
            "hylla_submit_concepts",
            json!({"node_id": other, "concepts": [extract_concept(writer, &[other])]}),
        )?);
    }
    let own_write = match node_id {
        Some(_) => session.call(
            "hylla_submit_concepts",
            json!({"concepts": [extract_concept(writer, &[])]}),
        )?,
        None => Value::Null,
    };
    Ok((other_writes, own_write))
}

/// A judge: names a route and model of its own choosing, which the mint must overwrite with the
/// ones it really runs under.
fn concept_judge_writes(session: &mut Session, node_id: Option<&str>) -> Result<Writes, String> {
    let own_write = match node_id {
        Some(pair) => session.call(
            "hylla_submit_concept_verdict",
            json!({
                "node_id": "not-the-pair",
                "spawn_agent_type": "agent-picked-route",
                "spawn_model": "agent-picked-model",
                "analogous": true,
                "confidence": 0.9,
                "rationale": format!("judged by the agent for {pair}"),
            }),
        )?,
        None => Value::Null,
    };
    Ok((Vec::new(), own_write))
}

/// Whether a call was answered rather than refused.
fn answered(response: &Value) -> bool {
    response.get("error").is_none() && response["result"]["isError"] != json!(true)
}

/// Whether the agent's own write landed, judged by what its role's write returns.
fn own_write_accepted(role: &str, own_write: &Value) -> bool {
    let content = &own_write["result"]["structuredContent"];
    if own_write.get("error").is_some() || own_write["result"]["isError"] == json!(true) {
        return false;
    }
    match role {
        "concept-extract" => content["container_marked"] == json!(true),
        "concept-judge" => content["decision"].is_string(),
        _ => content["outcomes"][0]["accepted"] == json!(true),
    }
}

struct Session {
    stdin: ChildStdin,
    responses: Receiver<Value>,
    next_id: i64,
}

impl Session {
    fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, String> {
        self.request("tools/call", json!({"name": tool, "arguments": arguments}))
    }

    fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            match self.responses.recv_timeout(RESPONSE_CEILING) {
                Ok(message) if message.get("id").is_some() => return Ok(message),
                Ok(_) => continue,
                Err(RecvTimeoutError::Timeout) => return Err(format!("`{method}` timed out")),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(format!("the upstream died during `{method}`"));
                }
            }
        }
    }

    fn send(&mut self, message: &Value) -> Result<(), String> {
        writeln!(self.stdin, "{message}")
            .and_then(|()| self.stdin.flush())
            .map_err(|e| format!("write to the upstream: {e}"))
    }
}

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
