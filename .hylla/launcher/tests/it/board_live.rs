//! The compaction hook's board post, through the real `hylla policy mint` and lagom gate.
//!
//! `tests/it/cli.rs` proves the hook's side of the exchange through a shell stand-in. This tier
//! proves the real board takes what the hook sends through its own gated session, minted with
//! the board ceiling under the launcher's name: the warn makes a card in Waiting on you for the
//! developer alone, authored launcher, the alarm comments on that same card, and a read through
//! the real server shows both.
//!
//! All Hylla state goes to a temp data dir: every inherited `HYLLA_` variable is removed, the
//! declared MCP config names `HYLLA_DATA_DIR`, and `HOME` points into the temp dir as well. Under
//! nextest the `NEXTEST` marker also makes hylla-config refuse the platform data dir.
//!
//! # Gating (SKIP is never a false PASS)
//! `#[ignore]` AND `HYLLA_TEST_HARNESS=1`, with `HYLLA_TEST_HYLLA_BIN` naming a built `hylla`:
//!
//! ```text
//! HYLLA_TEST_HARNESS=1 HYLLA_TEST_HYLLA_BIN=<target>/debug/hylla \
//!   cargo nextest run -p hylla-agent-launch --run-ignored only -E 'binary(=it) & test(/^board_live::/)'
//! ```

use crate::common;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use common::World;
use serde_json::{Value, json};

const AGENT: &str = "o1";
const SESSION: &str = "s-live";

fn require_opt_in() {
    assert_eq!(
        std::env::var("HYLLA_TEST_HARNESS").as_deref(),
        Ok("1"),
        "HYLLA_TEST_HARNESS=1 must be set to run this live tier (spawns the real hylla binary)"
    );
}

/// The real `hylla` binary. Opted in but unnamed is a loud failure, never a skip.
fn hylla_bin() -> PathBuf {
    let path = std::env::var("HYLLA_TEST_HYLLA_BIN")
        .unwrap_or_else(|_| panic!("HYLLA_TEST_HARNESS=1 needs HYLLA_TEST_HYLLA_BIN set"));
    let path = PathBuf::from(path);
    assert!(path.is_file(), "HYLLA_TEST_HYLLA_BIN {path:?} is no file");
    path
}

/// `command` with no inherited `HYLLA_` variable and no moved Claude Code config or temp folder,
/// so the operator's own paths, declarations and settings cannot reach the test.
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

fn ok(cmd: &mut Command) -> String {
    let out = cmd.stdin(Stdio::null()).output().expect("run hylla-agent");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("utf8 stdout")
}

/// Runs the agent's PostCompact command through a shell, as Claude Code does.
fn fire(command: &str, user_home: &Path, stdin: &str) -> Output {
    let mut sh = Command::new("/bin/sh");
    sh.args(["-c", command])
        .env("HOME", user_home)
        .env_remove("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD");
    let mut child = scrubbed(sh)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn the hook");
    child
        .stdin
        .take()
        .expect("hook stdin")
        .write_all(stdin.as_bytes())
        .expect("write hook input");
    child.wait_with_output().expect("wait on the hook")
}

fn notice(records: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(records.join("notice.json")).expect("notice"))
        .expect("notice json")
}

/// Reads card `key` through the real server on `data_dir`, over stdio.
fn card_get(hylla: &Path, data_dir: &Path, user_home: &Path, key: &str) -> Value {
    let mut serve = Command::new(hylla);
    serve
        .arg("serve")
        .env("HOME", user_home)
        .env("HYLLA_DATA_DIR", data_dir);
    let mut child = scrubbed(serve)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("serve stdin");
        for message in [
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "initialize",
                "params": {
                    "protocolVersion": "2025-11-25",
                    "capabilities": {},
                    "clientInfo": {"name": "board-live-test", "version": "0"},
                },
            }),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({
                "jsonrpc": "2.0", "id": 2, "method": "tools/call",
                "params": {"name": "hylla_card_get", "arguments": {"card_id": key, "include_threads": true}},
            }),
        ] {
            writeln!(stdin, "{message}").expect("write to serve");
        }
        stdin.flush().expect("flush serve stdin");
    }
    let out = child.wait_with_output().expect("serve exits on stdin EOF");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let response = stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v["id"] == json!(2))
        .unwrap_or_else(|| {
            panic!(
                "no card_get reply: stdout={stdout} stderr={}",
                String::from_utf8_lossy(&out.stderr)
            )
        });
    let result = &response["result"];
    assert_ne!(result["isError"], true, "card_get failed: {response}");
    result["structuredContent"].clone()
}

#[test]
#[ignore = "spawns the real hylla serve; set HYLLA_TEST_HARNESS=1 and HYLLA_TEST_HYLLA_BIN"]
fn the_real_board_takes_the_warn_card_and_the_alarm_comment_for_the_developer() {
    require_opt_in();
    let hylla = hylla_bin();
    let w = World::new();
    let data_dir = w.base().join("hylla-data");
    let user_home = w.base().join("user");
    std::fs::create_dir_all(&user_home).expect("create fake home");
    // The hook's gated serve is bound to the launcher's name, which needs the channel cadence,
    // declared as an operator does.
    let declared = scrubbed(Command::new(&hylla))
        .env("HYLLA_DATA_DIR", &data_dir)
        .env("HOME", &user_home)
        .args([
            "settings",
            "set",
            "board.channel",
            r#"{"poll_interval_ms":50}"#,
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run hylla settings set");
    assert!(declared.status.success(), "{declared:?}");
    std::fs::write(
        &w.mcp,
        serde_json::to_vec_pretty(&json!({"mcpServers": {"hylla_board": {
            "command": hylla,
            "env": {"HYLLA_DATA_DIR": data_dir},
        }}}))
        .expect("mcp json"),
    )
    .expect("write mcp.json");

    let mut new = scrubbed(Command::new(env!("CARGO_BIN_EXE_hylla-agent")));
    new.env("HOME", &user_home)
        .arg("--root")
        .arg(&w.root)
        .args(["new", AGENT, "--role", "builder", "--source"])
        .arg(&w.source)
        .arg("--settings")
        .arg(&w.settings)
        .arg("--mcp-config")
        .arg(&w.mcp)
        .arg("--hylla")
        .arg(&hylla)
        .args(["--compaction-warn", "1", "--compaction-alarm", "2"]);
    ok(&mut new);
    let records = w.records(AGENT);
    let hooks: Value =
        serde_json::from_slice(&std::fs::read(records.join("settings.json")).expect("settings"))
            .expect("hooks json");
    let command = hooks["hooks"]["PostCompact"][0]["hooks"][0]["command"]
        .as_str()
        .expect("a PostCompact command")
        .to_owned();
    let input = json!({"session_id": SESSION, "hook_event_name": "PostCompact", "trigger": "auto"})
        .to_string();
    let key = format!("compaction-{AGENT}-{SESSION}");

    let warn = fire(&command, &user_home, &input);
    assert!(warn.status.success(), "{warn:?}");
    let warned = notice(&records);
    assert_eq!(warned["level"], "warn", "{warned}");
    assert_eq!(warned["post"]["tool"], "hylla_card_create", "{warned}");
    assert_eq!(warned["post"]["card_key"], json!(key), "{warned}");
    assert_eq!(warned["post"]["posted"], true, "{warned}");
    let work_db = data_dir.join("work.db");
    assert!(
        work_db.is_file(),
        "the board wrote outside the temp data dir: no {work_db:?}"
    );
    // The post went through a mint of its own, under the data dir, and its run is gone.
    let runs = data_dir.join("agent-runs/runs");
    assert!(runs.is_dir(), "the hook minted no run under {runs:?}");
    let left: Vec<_> = std::fs::read_dir(&runs)
        .expect("runs")
        .map(|e| e.expect("entry").path())
        .collect();
    assert!(left.is_empty(), "the post's run dir is left: {left:?}");

    let alarm = fire(&command, &user_home, &input);
    assert!(alarm.status.success(), "{alarm:?}");
    let alarmed = notice(&records);
    assert_eq!(alarmed["level"], "alarm", "{alarmed}");
    assert_eq!(alarmed["post"]["tool"], "hylla_card_comment", "{alarmed}");
    assert_eq!(alarmed["post"]["card_key"], json!(key), "{alarmed}");
    assert_eq!(alarmed["post"]["posted"], true, "{alarmed}");

    let card = card_get(&hylla, &data_dir, &user_home, &key);
    assert_eq!(card["card_id"], json!(key), "{card}");
    assert_eq!(card["column"], "waiting_on_human", "{card}");
    assert_eq!(card["author"], "launcher", "{card}");
    assert_eq!(card["to"], json!(["developer"]), "{card}");
    let comments = card["comments"].as_array().expect("a comments list");
    assert_eq!(comments.len(), 1, "one alarm comment: {card}");
    let comment = &comments[0];
    assert_eq!(comment["author"], "launcher", "{comment}");
    assert_eq!(comment["to"], json!(["developer"]), "{comment}");
    assert_ne!(comment["escalated"], true, "{comment}");
    assert!(
        comment["body"]
            .as_str()
            .is_some_and(|b| b.contains("compacted 2 times")),
        "{comment}"
    );
}
