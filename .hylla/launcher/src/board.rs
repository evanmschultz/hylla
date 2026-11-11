//! One board post from the compaction hook: a gated board session minted for the launcher's own
//! name, started for one tool call over stdio and stopped again. One attempt, the mint included,
//! bounded by one timeout, so a board that is down or hung never holds the agent up.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::error::BoardError;
use crate::gate::{self, MintRequest};
use crate::record::{AgentRecord, Level, Post};

/// Who the post writes as.
const AUTHOR: &str = "launcher";
/// The post is for the developer alone: no other session is paged by an agent's compactions.
const RECIPIENT: &str = "developer";
const CREATE_TOOL: &str = "hylla_card_create";
const COMMENT_TOOL: &str = "hylla_card_comment";

/// The key of the card one session's compaction warn posts.
pub fn card_key(agent: &str, session_id: &str) -> String {
    format!("compaction-{agent}-{session_id}")
}

/// The key of a card whose hook input named no session: unique to this compaction, so it never
/// lands on another session's card.
pub fn card_key_without_session(agent: &str) -> String {
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!("compaction-{agent}-at-{millis}-{}", std::process::id())
}

/// Posts a compaction notice through the server the record names in the agent's mcp.json. With no
/// card posted yet, it creates the card `key` in Waiting on you; with one, it comments on it. So
/// an alarm whose warn never reached the board still tells the developer, as a card of its own.
/// Never fails; the outcome says what happened. A compaction with no notice posts nothing.
pub fn post(
    home: &Path,
    record: &AgentRecord,
    level: Level,
    compactions: u32,
    key: &str,
    card_posted: bool,
) -> Option<Post> {
    let name = &record.name;
    let restart = format!("`hylla-agent restart {name}`");
    let (warn, alarm) = (record.compaction_warn, record.compaction_alarm);
    let (title, body) = match level {
        Level::None => return None,
        Level::Warn => (
            format!("{name} compacted {compactions} times: plan a drain and fresh restart"),
            format!(
                "{name} has compacted {compactions} times (warn at {warn}).\n\nPlan a drain: let \
                 it finish or hand off its work and write its handoff card. Then start it fresh \
                 with {restart}.\n\nThe alarm comes at {alarm} compactions."
            ),
        ),
        Level::Alarm => (
            format!("{name} compacted {compactions} times: drain it now and restart"),
            format!(
                "{name} has now compacted {compactions} times (alarm at {alarm}). Drain it now, \
                 then restart it with {restart}."
            ),
        ),
    };
    let (tool, arguments) = if card_posted {
        (
            COMMENT_TOOL,
            json!({"card_key": key, "author": AUTHOR, "to": [RECIPIENT], "body": body}),
        )
    } else {
        (
            CREATE_TOOL,
            // The create tool names the new card's key `card_id`; the comment tool names the
            // card it writes on `card_key`.
            json!({
                "card_id": key,
                "author": AUTHOR,
                "column": "waiting_on_human",
                "to": [RECIPIENT],
                "title": title,
                "body": body,
            }),
        )
    };
    let timeout = Duration::from_secs(record.board_timeout_secs);
    let (outcome, cleanup) = gated_call(home, record, tool, arguments, timeout);
    Some(Post {
        tool: tool.to_owned(),
        card_key: key.to_owned(),
        posted: outcome.is_ok(),
        error: outcome.err().map(|e| e.to_string()),
        cleanup_error: cleanup.err().map(|e| e.to_string()),
    })
}

/// Mints the hook's own session, the board ceiling bound to the launcher's name, so every post is
/// authored by the launcher and passes through the gate; makes the call; and removes the run dir
/// the mint made. The mint and the call share one deadline. The run dir's removal is reported
/// apart, so a post the board took is never counted as failed.
///
/// Two agents compacting at once both mint the launcher's name, and the board refuses the second
/// while the first is live, so that post fails loudly: a rare edge, card
/// compactwarn-rare-edges-2026-11-08.
fn gated_call(
    home: &Path,
    record: &AgentRecord,
    tool: &str,
    arguments: Value,
    timeout: Duration,
) -> (Result<(), BoardError>, Result<(), BoardError>) {
    let Some(deadline) = Instant::now().checked_add(timeout) else {
        return (
            Err(BoardError::TimeoutTooLong {
                secs: timeout.as_secs(),
            }),
            Ok(()),
        );
    };
    let minted = gate::check_program(record.hylla_program.as_std_path()).and_then(|program| {
        gate::mint(
            MintRequest {
                program: &program,
                data_dir: record.hylla_data_dir.as_deref(),
                cwd: home,
                ceiling: gate::HOOK_CEILING,
                channel: gate::LAUNCHER_CHANNEL,
                server_name: &record.board_server,
            },
            deadline,
        )
    });
    let minted = match minted {
        Ok(minted) => minted,
        Err(e) => return (Err(e.into()), Ok(())),
    };
    let outcome = call_tool(
        &minted.server,
        home,
        tool,
        arguments,
        deadline,
        timeout.as_secs(),
    );
    let cleanup = gate::remove_run_dir(&minted.run_dir, &minted.data_root, gate::LAUNCHER_CHANNEL)
        .map_err(Into::into);
    (outcome, cleanup)
}

/// The MCP protocol version the hook asks for.
const PROTOCOL_VERSION: &str = "2025-11-25";
/// How long a server that has answered gets to exit by itself before it is stopped.
const EXIT_GRACE: Duration = Duration::from_secs(2);

/// One server as an mcp.json entry declares it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Server {
    pub command: String,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Starts `server` in `cwd`, makes one `tools/call` of `tool` with `arguments`, and stops the
/// server. The whole exchange, the server's start included, must finish by `deadline`; a server
/// that has not answered by then is killed. `secs` is the bound a timeout names.
pub fn call_tool(
    server: &Server,
    cwd: &Path,
    tool: &str,
    arguments: Value,
    deadline: Instant,
    secs: u64,
) -> Result<(), BoardError> {
    let mut child = spawn_server(server, cwd)?;
    let lines = read_lines(&mut child);
    let result = match (child.stdin.take(), lines) {
        (Some(mut stdin), Some(lines)) => {
            let result = initialize(&mut stdin, &lines, deadline, secs)
                .and_then(|()| tool_call(&mut stdin, &lines, 2, tool, arguments, deadline, secs));
            // Closing stdin is how a stdio MCP server is told to exit.
            drop(stdin);
            result.map(drop)
        }
        _ => Err(BoardError::Closed),
    };
    reap(&mut child, result.is_ok(), deadline);
    result
}

/// Starts `server` in `cwd` with piped stdio, in its own process group so a stop reaches what a
/// wrapper script started as well as the wrapper. The hook entry's own timeout is set above the
/// post's bound, so the hook, not Claude Code, is the one that stops the server. Were Claude Code
/// ever to kill the hook, the kill would not reach this group: a rare edge, card
/// compactwarn-rare-edges-2026-11-08.
fn spawn_server(server: &Server, cwd: &Path) -> Result<Child, BoardError> {
    let mut command = Command::new(&server.command);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    // The server's stderr is not kept: inherited, a hung server would hold the caller's own
    // stderr open after the caller has gone.
    command
        .args(&server.args)
        .envs(&server.env)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|source| BoardError::Spawn {
            command: server.command.clone(),
            source,
        })
}

/// One board server held open for several tool calls, each bounded by its own timeout. Dropped
/// without [`Session::close`], its server is killed at once.
pub struct Session {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<std::io::Result<String>>,
    next_id: u64,
    secs: u64,
}

impl Session {
    /// Starts `server` in `cwd` and completes the MCP handshake within `secs`.
    pub fn start(server: &Server, cwd: &Path, secs: u64) -> Result<Self, BoardError> {
        let deadline = deadline_in(secs)?;
        let mut child = spawn_server(server, cwd)?;
        let (Some(mut stdin), Some(lines)) = (child.stdin.take(), read_lines(&mut child)) else {
            reap(&mut child, false, deadline);
            return Err(BoardError::Closed);
        };
        if let Err(e) = initialize(&mut stdin, &lines, deadline, secs) {
            drop(stdin);
            reap(&mut child, false, deadline);
            return Err(e);
        }
        Ok(Self {
            child,
            stdin: Some(stdin),
            lines,
            next_id: 2,
            secs,
        })
    }

    /// One `tools/call`, its result object returned whole.
    pub fn call(&mut self, tool: &str, arguments: Value) -> Result<Value, BoardError> {
        let deadline = deadline_in(self.secs)?;
        let id = self.next_id;
        self.next_id += 1;
        let stdin = self.stdin.as_mut().ok_or(BoardError::Closed)?;
        tool_call(stdin, &self.lines, id, tool, arguments, deadline, self.secs)
    }

    /// Tells the server to exit by closing its input, and stops it once its grace runs out.
    pub fn close(mut self) {
        drop(self.stdin.take());
        let deadline = Instant::now() + EXIT_GRACE;
        reap(&mut self.child, true, deadline);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.stdin.take().is_some() {
            reap(&mut self.child, false, Instant::now());
        }
    }
}

fn deadline_in(secs: u64) -> Result<Instant, BoardError> {
    Instant::now()
        .checked_add(Duration::from_secs(secs))
        .ok_or(BoardError::TimeoutTooLong { secs })
}

/// The JSON a tool returned: its `structuredContent`, else its first text item read as JSON.
pub fn structured(result: &Value) -> Option<Value> {
    if let Some(value) = result.get("structuredContent") {
        return Some(value.clone());
    }
    let text = result
        .get("content")?
        .as_array()?
        .iter()
        .find_map(|c| c.get("text")?.as_str())?;
    serde_json::from_str(text).ok()
}

/// Each line of the child's stdout, read on its own thread so a server that hangs mid-reply
/// cannot block the hook past its deadline. The thread ends when the server's output closes.
fn read_lines(child: &mut Child) -> Option<Receiver<std::io::Result<String>>> {
    let stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    Some(rx)
}

fn initialize(
    stdin: &mut ChildStdin,
    lines: &Receiver<std::io::Result<String>>,
    deadline: Instant,
    secs: u64,
) -> Result<(), BoardError> {
    send(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {"name": "hylla-agent", "version": env!("CARGO_PKG_VERSION")},
            },
        }),
    )?;
    reply(lines, 1, "initialize", deadline, secs)?;
    send(
        stdin,
        &json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
    )
}

/// One `tools/call` as request `id`; a result the tool marks as an error is refused with its
/// text.
fn tool_call(
    stdin: &mut ChildStdin,
    lines: &Receiver<std::io::Result<String>>,
    id: u64,
    tool: &str,
    arguments: Value,
    deadline: Instant,
    secs: u64,
) -> Result<Value, BoardError> {
    send(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": {"name": tool, "arguments": arguments},
        }),
    )?;
    let result = reply(lines, id, "tools/call", deadline, secs)?;
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        let text = result
            .get("content")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|c| c.get("text").and_then(Value::as_str))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        return Err(BoardError::Tool {
            tool: tool.to_owned(),
            text,
        });
    }
    Ok(result)
}

fn send(stdin: &mut ChildStdin, message: &Value) -> Result<(), BoardError> {
    let mut line = message.to_string();
    line.push('\n');
    stdin
        .write_all(line.as_bytes())
        .and_then(|()| stdin.flush())
        .map_err(|source| match source.kind() {
            // A server that has already exited closes the pipe; that is the board being down,
            // whichever side notices first.
            std::io::ErrorKind::BrokenPipe => BoardError::Closed,
            _ => BoardError::Write { source },
        })
}

/// The result of the response to request `id`. The server's own notifications and requests are
/// passed over: the hook offers no capabilities, so it owes them nothing.
fn reply(
    lines: &Receiver<std::io::Result<String>>,
    id: u64,
    method: &str,
    deadline: Instant,
    secs: u64,
) -> Result<Value, BoardError> {
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = match lines.recv_timeout(left) {
            Ok(Ok(line)) => line,
            Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => return Err(BoardError::Closed),
            Err(RecvTimeoutError::Timeout) => return Err(BoardError::Timeout { secs }),
        };
        if line.trim().is_empty() {
            continue;
        }
        let message: Value =
            serde_json::from_str(&line).map_err(|_| BoardError::BadReply { line: line.clone() })?;
        if message.get("method").is_some() || message.get("id") != Some(&json!(id)) {
            continue;
        }
        if let Some(error) = message.get("error") {
            return Err(BoardError::Rpc {
                method: method.to_owned(),
                error: error.to_string(),
            });
        }
        return message
            .get("result")
            .cloned()
            .ok_or(BoardError::BadReply { line });
    }
}

/// Waits for the server to exit, killing it and its process group on a failed exchange at once
/// and on a good one once its grace runs out, so no server outlives the hook.
fn reap(child: &mut Child, answered: bool, deadline: Instant) {
    if answered {
        let left = deadline.saturating_duration_since(Instant::now());
        let until = Instant::now() + EXIT_GRACE.min(left);
        while Instant::now() < until {
            match child.try_wait() {
                Ok(Some(_)) => return,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(_) => break,
            }
        }
    }
    // The leader is not reaped yet, so its id still names its group and no other process can
    // hold that id.
    kill_group(child.id());
    // The post's outcome is already decided; a server that exited on its own between the last
    // check and here makes kill fail harmlessly.
    let _ = child.kill();
    // Reaping is best effort: a wait that fails leaves nothing the hook could act on.
    let _ = child.wait();
}

/// Kills every process in group `pgid`. std has no group signal, so this runs `kill`.
pub(crate) fn kill_group(pgid: u32) {
    // Best effort: a group already gone, or no `kill` to run, leaves only the direct kill after.
    let _ = Command::new("kill")
        .args(["-s", "KILL", "--", &format!("-{pgid}")])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}
