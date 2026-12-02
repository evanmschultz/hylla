//! Every agent the launcher starts reaches the board only through Hylla's built-in lagom gate,
//! against the real `hylla` binary.
//!
//! A start mints the role's ceiling with `hylla policy mint` and writes the printed entry as the
//! agent's mcp.json, in its records outside the home. This tier spawns that entry exactly as written and reads what the session is
//! offered, and proves a second start removes the first start's run dir.
//!
//! All Hylla state goes to a temp data dir declared in the agent's MCP config: every inherited
//! `HYLLA_` variable is removed and `HOME` points into the temp dir. Claude Code is never run: a
//! script stands in for it and only records its arguments.
//!
//! # Gating (SKIP is never a false PASS)
//! `#[ignore]` AND `HYLLA_TEST_HARNESS=1`, with `HYLLA_TEST_HYLLA_BIN` naming a built `hylla`:
//!
//! ```text
//! HYLLA_TEST_HARNESS=1 HYLLA_TEST_HYLLA_BIN=<target>/debug/hylla \
//!   cargo nextest run -p hylla-agent-launch --run-ignored only -E 'binary(=it) & test(/^gate_live::/)'
//! ```

use crate::common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use common::World;
use serde_json::{Value, json};

const AGENT: &str = "b1";

fn require_opt_in() {
    assert_eq!(
        std::env::var("HYLLA_TEST_HARNESS").as_deref(),
        Ok("1"),
        "HYLLA_TEST_HARNESS=1 must be set to run this live tier (spawns the real hylla binary)"
    );
}

/// The real `hylla` binary, canonical. Opted in but unnamed is a loud failure, never a skip.
fn hylla_bin() -> PathBuf {
    let path = std::env::var("HYLLA_TEST_HYLLA_BIN")
        .unwrap_or_else(|_| panic!("HYLLA_TEST_HARNESS=1 needs HYLLA_TEST_HYLLA_BIN set"));
    let path = PathBuf::from(path);
    assert!(path.is_file(), "HYLLA_TEST_HYLLA_BIN {path:?} is no file");
    std::fs::canonicalize(path).expect("canonical hylla")
}

/// `command` with no inherited `HYLLA_` variable and no moved Claude Code config or temp folder,
/// so the operator's own paths, declarations and settings cannot reach the mint or the server.
fn scrubbed(mut command: Command) -> Command {
    for (key, _) in std::env::vars_os() {
        if key.as_encoded_bytes().starts_with(b"HYLLA_") {
            command.env_remove(key);
        }
    }
    command
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("CLAUDE_CODE_TMPDIR");
    command
}

/// Declares the channel cadence a serve bound to a board name needs, as an operator does.
fn settings_set(hylla: &Path, data_dir: &Path, user_home: &Path) {
    let out = scrubbed(Command::new(hylla))
        .env("HYLLA_DATA_DIR", data_dir)
        .env("HOME", user_home)
        .args([
            "settings",
            "set",
            "board.channel",
            r#"{"poll_interval_ms":50}"#,
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run hylla settings set");
    assert!(
        out.status.success(),
        "settings set refused: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// The tools the shipped `builder` ceiling keeps, read from the seed the product ships.
fn builder_ceiling() -> Vec<String> {
    let seed = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/hylla-settings/seed/lagom_policies.json");
    let all: Value = serde_json::from_slice(&std::fs::read(&seed).expect("the seeded ceilings"))
        .expect("seed json");
    let builder = all
        .as_array()
        .expect("a list")
        .iter()
        .find(|c| c["name"] == "builder")
        .expect("builder ships");
    let mut kept: Vec<String> = builder["policy"]["tools"]
        .as_object()
        .expect("tools")
        .iter()
        .filter(|(_, t)| t["presence"] == "keep")
        .map(|(name, _)| name.clone())
        .collect();
    kept.sort();
    kept
}

/// One agent home over a temp data dir, and a stand-in claude that records its arguments.
struct Live {
    w: World,
    hylla: PathBuf,
    data_dir: PathBuf,
    user_home: PathBuf,
    claude: PathBuf,
}

impl Live {
    fn new() -> Self {
        require_opt_in();
        let hylla = hylla_bin();
        let w = World::new();
        let data_dir = w.base().join("hylla-data");
        let user_home = w.base().join("user");
        std::fs::create_dir_all(&user_home).expect("fake home");
        std::fs::write(
            &w.mcp,
            serde_json::to_vec_pretty(&json!({"mcpServers": {"hylla_board": {
                "command": hylla,
                "env": {"HYLLA_DATA_DIR": data_dir},
            }}}))
            .expect("mcp json"),
        )
        .expect("write mcp.json");
        settings_set(&hylla, &data_dir, &user_home);
        let claude = w.base().join("claude");
        common::script(&claude, "printf '%s\\n' \"$@\" > \"$0.args\"");
        Live {
            w,
            hylla,
            data_dir,
            user_home,
            claude,
        }
    }

    fn agent(&self) -> Command {
        let mut cmd = scrubbed(Command::new(env!("CARGO_BIN_EXE_hylla-agent")));
        cmd.env("HOME", &self.user_home)
            .env_remove("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD")
            .arg("--root")
            .arg(&self.w.root);
        cmd
    }

    fn ok(cmd: &mut Command) -> String {
        let out = cmd.stdin(Stdio::null()).output().expect("run hylla-agent");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).expect("utf8 stdout")
    }

    fn new_agent(&self, role: &str) {
        Self::ok(
            self.agent()
                .args(["new", AGENT, "--role", role, "--source"])
                .arg(&self.w.source)
                .arg("--settings")
                .arg(&self.w.settings)
                .arg("--mcp-config")
                .arg(&self.w.mcp)
                .arg("--hylla")
                .arg(&self.hylla),
        );
    }

    /// `start`, through to the stand-in claude.
    fn start(&self) {
        Self::ok(
            self.agent()
                .args(["start", AGENT, "--no-build-dir", "--claude"])
                .arg(&self.claude),
        );
        assert!(
            self.claude.with_extension("args").is_file(),
            "the start reached claude"
        );
    }

    fn records(&self) -> PathBuf {
        self.w.records(AGENT)
    }

    fn mcp(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.records().join("mcp.json")).expect("agent mcp"))
            .expect("mcp json")
    }

    fn entry(&self) -> Value {
        let mcp = self.mcp();
        let servers = mcp["mcpServers"].as_object().expect("servers");
        assert_eq!(servers.len(), 1, "one server, the gated board: {mcp}");
        servers["hylla_board"].clone()
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .expect("array")
        .iter()
        .map(|a| a.as_str().expect("string").to_owned())
        .collect()
}

/// The run dir an entry's record lives in: `<run>/lagom/mint.json`.
fn run_dir(entry: &Value) -> PathBuf {
    let args = strings(&entry["args"]);
    PathBuf::from(&args[3])
        .parent()
        .and_then(Path::parent)
        .expect("the record sits two folders down")
        .to_owned()
}

#[test]
#[ignore = "spawns the real hylla binary; set HYLLA_TEST_HARNESS=1 and HYLLA_TEST_HYLLA_BIN"]
fn a_started_builder_reaches_the_board_only_through_the_gate() {
    let live = Live::new();
    live.new_agent("builder");
    live.start();

    let mcp = live.mcp();
    for (name, entry) in mcp["mcpServers"].as_object().expect("servers") {
        assert_eq!(
            entry["command"],
            json!(live.hylla),
            "{name} runs the hylla binary: {entry}"
        );
        let args = strings(&entry["args"]);
        assert_eq!(
            args[..3],
            ["lagom-gate", "refire", "--record"],
            "{name} is gated: {entry}"
        );
        assert!(Path::new(&args[3]).is_file(), "the record exists: {entry}");
    }
    let entry = live.entry();
    let state: Value =
        serde_json::from_slice(&std::fs::read(live.records().join("state.json")).expect("state"))
            .expect("state json");
    assert_eq!(state["run_dir"], json!(run_dir(&entry)), "{state}");
}

/// A session launched as Claude Code would launch it: the entry's command, args and env, with an
/// empty `PATH`, so nothing but the binary the entry names can serve it.
struct Session {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    lines: Receiver<String>,
    _no_path: tempfile::TempDir,
}

impl Session {
    fn spawn(entry: &Value, user_home: &Path) -> Self {
        let no_path = tempfile::tempdir().expect("an empty PATH dir");
        let env: Vec<(String, String)> = entry["env"]
            .as_object()
            .map(|vars| {
                vars.iter()
                    .map(|(k, v)| (k.clone(), v.as_str().expect("string").to_owned()))
                    .collect()
            })
            .unwrap_or_default();
        let mut command = scrubbed(Command::new(entry["command"].as_str().expect("command")));
        let mut child = command
            .args(strings(&entry["args"]))
            .envs(env)
            .env("PATH", no_path.path())
            .env("HOME", user_home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn the entry");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Session {
            stdin: child.stdin.take(),
            child,
            lines,
            _no_path: no_path,
        }
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.stdin.as_mut().expect("stdin open");
        writeln!(stdin, "{message}").expect("write");
        stdin.flush().expect("flush");
    }

    fn reply(&self, id: u64) -> Value {
        loop {
            let line = self
                .lines
                .recv_timeout(Duration::from_secs(60))
                .unwrap_or_else(|e| panic!("no reply to {id}: {e}"));
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if message["id"] == json!(id) {
                return message;
            }
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        drop(self.stdin.take());
        // Reaped so no gate or server outlives the test; its status carries nothing asserted.
        let _ = self.child.wait();
    }
}

#[test]
#[ignore = "spawns the real hylla binary; set HYLLA_TEST_HARNESS=1 and HYLLA_TEST_HYLLA_BIN"]
fn the_gated_entry_offers_exactly_the_builder_ceiling_with_no_author_argument() {
    let live = Live::new();
    live.new_agent("builder");
    live.start();
    let mut session = Session::spawn(&live.entry(), &live.user_home);
    session.send(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "gate-live-test", "version": "0"},
        },
    }));
    let init = session.reply(1);
    assert!(init["result"].is_object(), "{init}");
    session.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
    session.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}));
    let listed = session.reply(2);
    let tools = listed["result"]["tools"].as_array().expect("tools");
    let mut names: Vec<String> = tools
        .iter()
        .map(|t| t["name"].as_str().expect("name").to_owned())
        .collect();
    names.sort();
    assert_eq!(names, builder_ceiling(), "the builder ceiling, exactly");
    for tool in tools {
        assert!(
            tool["inputSchema"]["properties"].get("author").is_none(),
            "{} offers the author argument: {tool}",
            tool["name"]
        );
    }
}

#[test]
#[ignore = "spawns the real hylla binary; set HYLLA_TEST_HARNESS=1 and HYLLA_TEST_HYLLA_BIN"]
fn a_second_start_removes_the_first_run_dir_and_keeps_its_own() {
    let live = Live::new();
    live.new_agent("builder");
    live.start();
    let first = run_dir(&live.entry());
    assert!(first.is_dir(), "{first:?}");
    live.start();
    let second = run_dir(&live.entry());
    assert_ne!(first, second, "each start mints its own run");
    assert!(!first.exists(), "the first run dir is removed: {first:?}");
    assert!(
        second.join("lagom/mint.json").is_file(),
        "the new run is kept"
    );
    assert!(
        second.starts_with(&live.data_dir),
        "the run lives under the declared data dir: {second:?}"
    );
}
