//! Drives a host binary's built-in lagom gate the way a spawned agent's `.mcp.json` entry does.
//!
//! Every host that spawns agents names its own executable as their gate and answers the gate argv
//! first. A library test cannot see that branch — it lives in `main` — so this launches the built
//! binary with the gate argv over a minted record and a stub upstream, with a `PATH` holding no
//! `lagom`, and judges what reaches each side of it.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::warm_up::write_admitted_script;

/// The one tool the record keeps. Its `branch` is pinned and its `secret` forbidden.
pub const KEPT_TOOL: &str = "stub_read";
/// A tool the upstream offers and the record drops.
pub const DROPPED_TOOL: &str = "stub_write";
/// The value the record pins `branch` to.
pub const PINNED_BRANCH: &str = "gate-probe-pinned-branch";

const RESPONSE_CEILING: Duration = Duration::from_secs(60);

/// What the probe saw, for a caller that asserts more than [`assert_serves_the_gate`] does.
#[derive(Debug)]
pub struct GateProbe {
    /// The gate's `tools/list` result.
    pub listing: Value,
    /// The gate's answer to a call naming the forbidden argument.
    pub forbidden: Value,
    /// The gate's answer to a clean call.
    pub clean: Value,
    /// Every `tools/call` line the upstream received, as received.
    pub upstream_calls: Vec<String>,
}

/// Launches `binary` as the gate and asserts it projects the listing, refuses the forbidden
/// argument before the upstream sees it, and injects the pin into the clean call.
///
/// # Panics
/// On any failed assertion, or when the gate cannot be launched or answered.
pub fn assert_serves_the_gate(binary: &Path) -> GateProbe {
    assert_command_serves_the_gate(Command::new(binary))
}

/// As [`assert_serves_the_gate`], using a command with the caller's fixture environment.
///
/// # Panics
/// On any failed assertion, or when the gate cannot be launched or answered.
pub fn assert_command_serves_the_gate(command: Command) -> GateProbe {
    let probe = probe_gate_command(command);

    let tools = probe.listing["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("the gate listed no tools: {}", probe.listing));
    let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
    assert_eq!(names, [KEPT_TOOL], "the listing is not the projection");
    let properties = &tools[0]["inputSchema"]["properties"];
    assert!(
        properties.get("branch").is_none(),
        "the pinned argument is still offered: {properties}"
    );
    assert!(
        properties.get("query").is_some(),
        "the passthrough argument is gone: {properties}"
    );

    assert!(
        probe.forbidden.get("error").is_some(),
        "a call naming the forbidden argument was not refused: {}",
        probe.forbidden
    );
    assert!(
        probe.clean.get("result").is_some(),
        "the clean call was not answered: {}",
        probe.clean
    );
    assert_eq!(
        probe.upstream_calls.len(),
        1,
        "only the clean call may reach the upstream: {:?}",
        probe.upstream_calls
    );
    let forwarded: Value =
        serde_json::from_str(&probe.upstream_calls[0]).expect("the forwarded call is JSON");
    assert_eq!(
        forwarded["params"]["arguments"]["branch"], PINNED_BRANCH,
        "the gate did not inject the pin: {forwarded}"
    );
    probe
}

/// As [`assert_serves_the_gate`], returning what was seen without judging it.
///
/// # Panics
/// When the gate cannot be launched, dies, or does not answer within the ceiling.
#[must_use]
pub fn probe_gate(binary: &Path) -> GateProbe {
    probe_gate_command(Command::new(binary))
}

fn probe_gate_command(mut command: Command) -> GateProbe {
    let dir = tempfile::tempdir().expect("tempdir");
    let calls_log = dir.path().join("upstream-calls.log");
    let upstream = write_stub_upstream(dir.path(), &calls_log);
    let upstream = upstream.to_str().expect("utf8 tempdir").to_owned();
    let record = dir.path().join("mint.json");
    let record_bytes = mint_record(&upstream).to_string();
    std::fs::write(&record, &record_bytes).expect("write the record");
    // The entry carries the record's SHA-256, as a mint writes it; the gate refuses without it.
    let digest: String = Sha256::digest(record_bytes.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let empty = dir.path().join("empty-path");
    std::fs::create_dir_all(&empty).expect("create the empty PATH dir");

    let mut child = command
        .args([
            "lagom-gate",
            "refire",
            "--record",
            record.to_str().expect("utf8 tempdir"),
            "--sha256",
            &digest,
            "--",
            &upstream,
        ])
        .env("PATH", &empty)
        // A host that skipped its gate branch would start for real: keep it off real state.
        .env("HYLLA_DATA_DIR", dir.path().join("state"))
        .env_remove("RUST_LOG")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("launch {:?} as the gate: {e}", command.get_program()));
    let mut session = Session {
        stdin: child.stdin.take().expect("piped stdin"),
        responses: drain(child.stdout.take().expect("piped stdout")),
        next_id: 1,
    };

    let init = session.request(
        &mut child,
        "initialize",
        json!({
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "gate-probe", "version": "0.1.0"},
        }),
    );
    assert!(init.get("result").is_some(), "initialize refused: {init}");
    session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    let listing = session.request(&mut child, "tools/list", json!({}));
    let forbidden = session.request(
        &mut child,
        "tools/call",
        json!({"name": KEPT_TOOL, "arguments": {"query": "q", "secret": "must-not-pass"}}),
    );
    let clean = session.request(
        &mut child,
        "tools/call",
        json!({"name": KEPT_TOOL, "arguments": {"query": "q"}}),
    );
    drop(session);
    // The gate ends when its stdin closes; a kill covers one that does not.
    let _ = child.kill();
    let _ = child.wait();

    let upstream_calls = std::fs::read_to_string(&calls_log)
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect();
    GateProbe {
        listing,
        forbidden,
        clean,
        upstream_calls,
    }
}

/// A record keeping [`KEPT_TOOL`] only, `branch` pinned and `secret` forbidden, over `upstream`.
fn mint_record(upstream: &str) -> Value {
    let command = json!({"command": upstream, "args": [], "env": []});
    json!({
        "run_id": "gate-probe-run",
        "sources": {"config_paths": [], "upstream": command, "dynamic_inputs": null},
        "resolved": {
            "policy": {
                "default_presence": "drop",
                "tools": {
                    KEPT_TOOL: {
                        "presence": "keep",
                        "args": {
                            "branch": {"pin": PINNED_BRANCH},
                            "secret": "forbid",
                        },
                    },
                },
            },
            "upstream": command,
        },
    })
}

/// A `/bin/sh` MCP server using builtins only — the gate hands it no `PATH` worth the name.
/// Every answer echoes its request's id; every `tools/call` line is appended to `calls_log`.
/// macOS has already started it once, logging nothing, so [`RESPONSE_CEILING`] times the gate,
/// not the OS's check of a new file.
fn write_stub_upstream(dir: &Path, calls_log: &Path) -> std::path::PathBuf {
    let schema = json!({
        "type": "object",
        "properties": {
            "query": {"type": "string"},
            "branch": {"type": "string"},
            "secret": {"type": "string"},
        },
        "required": ["query", "branch"],
    });
    let tool =
        |name: &str| json!({"name": name, "description": "stub tool", "inputSchema": schema});
    let initialize = json!({
        "protocolVersion": "2025-11-25",
        "capabilities": {"tools": {}},
        "serverInfo": {"name": "gate-probe-upstream", "version": "0.0.0"},
    });
    let listing = json!({"tools": [tool(KEPT_TOOL), tool(DROPPED_TOOL)]});
    let answered = json!({"content": [{"type": "text", "text": "stub answer"}]});
    let path = dir.join("stub-upstream.sh");
    write_admitted_script(
        &path,
        &format!(
            "#!/bin/sh\n\
             reply() {{ rest=${{line#*\\\"id\\\":}}; id=${{rest%%,*}}; id=${{id%%\\}}*}}; \
             printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":%s}}\\n' \"$id\" \"$1\"; }}\n\
             while IFS= read -r line; do\n\
             case \"$line\" in\n\
             *'\"method\":\"initialize\"'*) reply '{initialize}' ;;\n\
             *'\"method\":\"tools/list\"'*) reply '{listing}' ;;\n\
             *'\"method\":\"tools/call\"'*) printf '%s\\n' \"$line\" >> \"{log}\"; \
             reply '{answered}' ;;\n\
             esac\n\
             done\n",
            log = calls_log.display(),
        ),
    );
    path
}

struct Session {
    stdin: ChildStdin,
    responses: Receiver<Value>,
    next_id: i64,
}

impl Session {
    fn request(&mut self, child: &mut Child, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            match self.responses.recv_timeout(RESPONSE_CEILING) {
                Ok(message) if message.get("id") == Some(&json!(id)) => return message,
                Ok(_) => {}
                Err(e) => panic!(
                    "no answer to `{method}` ({e}); gate stderr: {}",
                    stderr_after_exit(child)
                ),
            }
        }
    }

    fn send(&mut self, message: &Value) {
        writeln!(self.stdin, "{message}")
            .and_then(|()| self.stdin.flush())
            .expect("write to the gate");
    }
}

/// The gate's stderr once it is stopped: its only account of why it stopped answering.
fn stderr_after_exit(child: &mut Child) -> String {
    // Already exited is the likely case; either way the panic that follows is the report.
    let _ = child.kill();
    let _ = child.wait();
    let mut text = String::new();
    if let Some(stderr) = child.stderr.as_mut() {
        // A partial read is still the best account available.
        let _ = std::io::Read::read_to_string(stderr, &mut text);
    }
    text
}

fn drain(stdout: std::process::ChildStdout) -> Receiver<Value> {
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
