//! Drives the real `hylla serve` binary for the tests that prove the server
//! starts whatever the embedding declaration's state, and that each feature
//! needing an embedding refuses loudly when it is used.
//!
//! Each session runs its calls and then closes stdin, so both pipes are read
//! whole once the child exits: stdout must hold JSON-RPC lines alone, and the
//! startup notice lands on stderr.

// Each test binary compiles this module on its own, so a helper only one of
// them needs is genuinely dead in the others.
#![allow(dead_code)]

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::settings_rows;
use hylla_test_support::rows::open_sql;

/// The key variable the declared provider names. Nothing in a test
/// environment sets it; the child is started without it, or with a dummy
/// token, never a real key.
pub const KEY_VAR: &str = "HYLLA_TEST_ABSENT_EMBED_KEY";

/// A dummy bearer token for the fixture server. Not a secret: it reaches only
/// a loopback fixture this process started.
pub const DUMMY_TOKEN: &str = "fixture-token-not-a-secret";

/// The provider every route here is declared under. Not `openrouter`: no
/// provider is assumed.
pub const PROVIDER: &str = "localcompat";

pub const ORCH: &str = "orchestrator";

/// The content model's wire id.
pub const CONTENT_WIRE_MODEL: &str = "content-embedder";

/// The board model's wire id, distinct from the content one so the fixture's
/// log says which surface sent each request.
pub const BOARD_WIRE_MODEL: &str = "board-embedder";

pub struct Env {
    _dir: tempfile::TempDir,
    pub data_dir: PathBuf,
    pub repo: PathBuf,
}

/// A data root declaring nothing, and a one-file Markdown repository.
pub fn env() -> Env {
    assert!(
        std::env::var_os(KEY_VAR).is_none(),
        "{KEY_VAR} must be unset in the test environment"
    );
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    std::fs::write(
        repo.join("README.md"),
        "# Herons\n\nHerons wade in shallow water at dawn.\n\n## Feeding\n\nThey eat fish.\n",
    )
    .expect("write the repo file");
    Env {
        _dir: dir,
        data_dir,
        repo,
    }
}

/// `models.embed_content` through [`PROVIDER`] at `base_url`, authenticated
/// by the key in [`KEY_VAR`], declared as rows the way an operator does.
pub fn declare_content_embedding(data_dir: &Path, base_url: &str) {
    settings_rows::settings_set(
        data_dir,
        "models.embed_content",
        &json!({
            "model": format!("{PROVIDER}/{CONTENT_WIRE_MODEL}"),
            "embedding_dim": hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
            "max_input_tokens": 8192,
            "margin": 0,
            "tokenizer": "cl100k_base",
            "fallback_policy": "split",
        })
        .to_string(),
    );
    settings_rows::settings_set(
        data_dir,
        &format!("providers.{PROVIDER}"),
        &json!({
            "base_url": base_url,
            "auth_mode": "api_key",
            "key_env_var": KEY_VAR,
            "timeout_ms": 10000,
            "connect_timeout_ms": 5000,
        })
        .to_string(),
    );
}

/// `models.embed_board` through the same provider, and the board setting
/// turned on naming it, through the tool an operator uses. Turning it on
/// resolves the model, so that one session holds the dummy token.
pub fn declare_board_embedding(data_dir: &Path) {
    settings_rows::settings_set(
        data_dir,
        "models.embed_board",
        &json!({
            "model": format!("{PROVIDER}/{BOARD_WIRE_MODEL}"),
            "embedding_dim": hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
            "max_input_tokens": 8192,
            "tokenizer": "cl100k_base",
        })
        .to_string(),
    );
    // The call waits for the person's yes, given as the app gives it.
    let (asked, _) = one(
        data_dir,
        Some(DUMMY_TOKEN),
        "hylla_settings_board_search_set",
        json!({
            "embeddings": true,
            "embedding_model": "embed_board",
            "similarity_threshold": 0.3,
            "keyword_weight": 1.0,
            "vector_weight": 1.0,
            "search_deadline_ms": 30_000,
        }),
    );
    crate::settings_approval::approve(data_dir, &asked);
}

/// What one serve session said.
pub struct Served {
    /// One response per call, in call order.
    pub responses: Vec<Value>,
    /// Everything the child wrote to stdout.
    pub stdout: String,
    /// Everything the child wrote to stderr.
    pub stderr: String,
}

/// One `hylla serve` session over `data_dir` running `calls` in order, with
/// [`KEY_VAR`] set to `key` or removed. Calls in one session are answered
/// concurrently, so a call that must see another's write goes in its own
/// session.
pub fn serve(data_dir: &Path, key: Option<&str>, calls: &[(&str, Value)]) -> Served {
    serve_with_env(data_dir, key, &[], calls)
}

/// [`serve`] with `env` added to the child's environment, the way an operator
/// declares a setting by variable.
pub fn serve_with_env(
    data_dir: &Path,
    key: Option<&str>,
    env: &[(&str, &str)],
    calls: &[(&str, Value)],
) -> Served {
    let mut command = settings_rows::hylla(data_dir);
    // No test reads the person's login shell: with `SHELL` unset the server knows no terminal,
    // so a key it lacks is refused by name at its start.
    command.arg("serve").env_remove(KEY_VAR).env_remove("SHELL");
    if let Some(key) = key {
        command.env(KEY_VAR, key);
    }
    for (name, value) in env {
        command.env(name, value);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    {
        let mut stdin = child.stdin.take().expect("stdin");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-11-25", "capabilities": {},
                "clientInfo": {"name": "serve-embed-test", "version": "0.1.0"}}})
        )
        .expect("initialize");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("initialized");
        for (i, (name, args)) in calls.iter().enumerate() {
            let message = json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/call",
                "params": {"name": name, "arguments": args}});
            writeln!(stdin, "{message}").expect("call");
        }
    }
    let output = child.wait_with_output().expect("wait for serve");
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let responses = (0..calls.len())
        .map(|i| {
            stdout
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| v.get("id") == Some(&json!(i + 2)))
                .unwrap_or_else(|| {
                    panic!(
                        "no answer to call {i} ({}); exit {:?}\nstderr: {stderr}",
                        calls[i].0, output.status
                    )
                })
        })
        .collect();
    Served {
        responses,
        stdout,
        stderr,
    }
}

/// Writes `value` into settings.db under `key` as it stands, past every
/// settings surface's validation: how a row an older build wrote, or a hand
/// edit, reaches a serve. The file must exist; [`serve`] with no calls makes it.
pub fn put_raw_row(data_dir: &Path, key: &str, value: &str) {
    let path = data_dir.join("settings.db");
    assert!(path.is_file(), "settings.db exists before a raw row is put");
    let conn = rusqlite::Connection::open(&path).expect("open settings.db");
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, '2026-10-12T00:00:00Z')
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        [key, value],
    )
    .expect("put the raw row");
}

/// Open vectors of card `key` in `work.db`, or 0 before the file or its
/// index exists.
pub fn open_card_vectors(data_dir: &Path, key: &str) -> i64 {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let Ok(conn) = rusqlite::Connection::open_with_flags(data_dir.join("work.db"), flags) else {
        return 0;
    };
    conn.query_row(
        &format!(
            "SELECT count(node_id) FROM node_embeddings WHERE node_id = ?1 AND {open}",
            open = open_sql("")
        ),
        [format!("hylla.work@main/card/{key}")],
        |row| row.get(0),
    )
    .unwrap_or(0)
}

/// Holds one serve open, with [`KEY_VAR`] set to [`DUMMY_TOKEN`] and the rest
/// of this process's environment passed on, until its board embed worker has
/// stored a vector for card `key`: a search embeds only its query, so the
/// board's texts get their vectors from a running serve.
pub fn card_embedded_by_a_serve(data_dir: &Path, key: &str) {
    let mut child = settings_rows::hylla(data_dir)
        .arg("serve")
        .env(KEY_VAR, DUMMY_TOKEN)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hylla serve");
    let mut stdin = child.stdin.take().expect("stdin");
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "serve-embed-test", "version": "0.1.0"}}})
    )
    .expect("initialize");
    let deadline = Instant::now() + Duration::from_secs(30);
    // The lease row is read while the serve still runs, so a failure names
    // who held the lease as its worker saw it.
    let lease = loop {
        if open_card_vectors(data_dir, key) > 0 {
            break None;
        }
        if Instant::now() > deadline {
            break Some(lease_rows(data_dir));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    drop(stdin);
    let output = child.wait_with_output().expect("wait for serve");
    if let Some(lease) = lease {
        panic!(
            "the serve's board embed worker stored no vector for {key}\nlease: {lease}\nstderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// Each `board_embed_state` row of `work.db` as one line: its owner, epoch
/// and lease end against this process's wall clock now.
fn lease_rows(data_dir: &Path) -> String {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let conn = match rusqlite::Connection::open_with_flags(data_dir.join("work.db"), flags) {
        Ok(conn) => conn,
        Err(e) => return format!("work.db could not be opened: {e}"),
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    let rows = conn
        .prepare("SELECT owner, epoch, lease_until_ms FROM board_embed_state")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| {
                    let owner: Option<String> = row.get(0)?;
                    let epoch: i64 = row.get(1)?;
                    let until: Option<i64> = row.get(2)?;
                    let end = until.map_or_else(
                        || "no lease end".to_owned(),
                        |until| format!("lease ends {until} ms, {} ms from now", until - now_ms),
                    );
                    Ok(format!("owner {owner:?}, epoch {epoch}, {end}"))
                })?
                .collect::<Result<Vec<_>, _>>()
        });
    match rows {
        Ok(rows) if rows.is_empty() => format!("no board_embed_state row (now {now_ms} ms)"),
        Ok(rows) => format!("{} (now {now_ms} ms)", rows.join("; ")),
        Err(e) => format!("board_embed_state could not be read: {e}"),
    }
}

/// One call on its own session; returns the response and the session.
pub fn one(data_dir: &Path, key: Option<&str>, name: &str, args: Value) -> (Value, Served) {
    let mut served = serve(data_dir, key, &[(name, args)]);
    let response = served.responses.remove(0);
    (response, served)
}

/// [`one`] for a call that must succeed; returns its structured content.
pub fn ok(data_dir: &Path, key: Option<&str>, name: &str, args: Value) -> Value {
    let (response, served) = one(data_dir, key, name, args);
    assert!(
        response.get("error").is_none() && response["result"]["isError"] != json!(true),
        "{name}: {response}\nstderr: {}",
        served.stderr
    );
    response["result"]["structuredContent"].clone()
}

/// The JSON-RPC error a refused call carries.
pub fn error_of<'a>(name: &str, response: &'a Value) -> &'a Value {
    response
        .get("error")
        .unwrap_or_else(|| panic!("{name} must be refused: {response}"))
}

/// Asserts `response` is the loud embedding refusal: the caller's
/// (`-32602`), tagged, naming `needle`, one short line.
pub fn assert_embedding_refusal(name: &str, response: &Value, needle: &str) {
    let error = error_of(name, response);
    assert_eq!(error["code"], json!(-32602), "{name}: {error}");
    assert_eq!(
        error["data"]["hylla_error"],
        json!("embedding-unavailable"),
        "{name}: {error}"
    );
    let message = error["message"].as_str().expect("message");
    assert!(
        message.contains(needle),
        "{name}: {needle:?} unnamed: {message}"
    );
    assert!(!message.contains('\n'), "{name}: one line: {message}");
}

/// Asserts `response` is the embedding refusal for exactly `reason`, the typed
/// cause's own name on the wire, so a test pins the cause and not a word in
/// its sentence.
pub fn assert_refusal_reason(name: &str, response: &Value, reason: &str) {
    let error = error_of(name, response);
    assert_eq!(
        error["data"]["hylla_error"],
        json!("embedding-unavailable"),
        "{name}: {error}"
    );
    assert_eq!(error["data"]["reason"], json!(reason), "{name}: {error}");
}

/// Every stdout line is a JSON-RPC message: the startup notice must never
/// reach the MCP channel.
pub fn assert_stdout_is_json_rpc(served: &Served) {
    for line in served.stdout.lines().filter(|l| !l.trim().is_empty()) {
        let value: Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line:?}"));
        assert_eq!(value["jsonrpc"], json!("2.0"), "{line}");
    }
}

/// `SELECT count(<column>) ...` on the corpus file, or 0 when the table does
/// not exist. Never `count(*)` (a vector table counts its shadow rows).
pub fn corpus_count(data_dir: &Path, table: &str, sql: &str) -> i64 {
    let path = data_dir.join("hylla.db");
    if !path.is_file() {
        return 0;
    }
    let conn = rusqlite::Connection::open(&path).expect("open the corpus file");
    let present: i64 = conn
        .query_row(
            "SELECT count(name) FROM sqlite_master WHERE type IN ('table', 'view') AND name = ?1",
            [table],
            |row| row.get(0),
        )
        .expect("sqlite_master");
    if present == 0 {
        return 0;
    }
    conn.query_row(sql, [], |row| row.get(0)).expect("count")
}

/// Open nodes of `artifact` in the corpus.
pub fn node_count(data_dir: &Path, artifact: &str) -> i64 {
    corpus_count(
        data_dir,
        "nodes",
        &format!("SELECT count(node_id) FROM nodes WHERE artifact_id = '{artifact}'"),
    )
}

/// `hylla_ingest` arguments for [`Env::repo`] under `artifact`.
pub fn ingest_args(env: &Env, artifact: &str, mode: &str) -> Value {
    json!({
        "repo": env.repo.to_str().expect("utf8 repo"),
        "artifact_id": artifact,
        "branch": "main",
        "version": "0.0.1",
        "mode": mode,
        "artifact_type": "docs",
        "prompt_profile": "default",
    })
}
