//! Integration test: through the real binary, the orchestrator searches the
//! board in one call. Board embeddings ship off, so the live tool list offers
//! keyword alone and a vector search is refused naming the setting; turning
//! them on with a declared model offers and serves vector and mixed search.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::serve_embed;
use crate::settings_approval;
use crate::settings_rows;

struct Env {
    _dir: tempfile::TempDir,
    data_dir: PathBuf,
}

fn env() -> Env {
    let dir = tempfile::tempdir().expect("tempdir");
    let data_dir = dir.path().join("state");
    std::fs::create_dir_all(&data_dir).expect("data dir");
    Env {
        _dir: dir,
        data_dir,
    }
}

/// One serve session running `calls` in order; returns each response.
fn serve(data_dir: &Path, calls: &[(&str, Value)]) -> Vec<Value> {
    let mut child = settings_rows::hylla(data_dir)
        .arg("serve")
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
                "clientInfo": {"name": "board-search-test", "version": "0.1.0"}}})
        )
        .expect("initialize");
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .expect("initialized");
        for (i, (name, args)) in calls.iter().enumerate() {
            let method = if *name == "tools/list" {
                json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/list", "params": {}})
            } else {
                json!({"jsonrpc": "2.0", "id": i + 2, "method": "tools/call",
                    "params": {"name": name, "arguments": args}})
            };
            writeln!(stdin, "{method}").expect("call");
        }
    }
    let output = child.wait_with_output().expect("wait");
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    (0..calls.len())
        .map(|i| {
            stdout
                .lines()
                .filter_map(|l| serde_json::from_str::<Value>(l).ok())
                .find(|v| v.get("id") == Some(&json!(i + 2)))
                .unwrap_or_else(|| {
                    panic!(
                        "no answer to call {i}; stderr: {}",
                        String::from_utf8_lossy(&output.stderr)
                    )
                })
        })
        .collect()
}

/// Read the offered choices from the served property, not an unused definition.
fn advertised_modes(list: &Value) -> Vec<String> {
    let tool = list["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .find(|t| t["name"] == json!("hylla_board_search"))
        .expect("hylla_board_search is listed");
    fn choices(schema: &Value) -> Vec<String> {
        if let Some(arms) = schema.get("anyOf").and_then(Value::as_array) {
            let non_null: Vec<_> = arms.iter().filter(|arm| arm["type"] != "null").collect();
            assert_eq!(non_null.len(), 1, "expected nullable mode: {schema}");
            return choices(non_null[0]);
        }
        let names: Vec<_> = match schema.get("enum").and_then(Value::as_array) {
            Some(names) => names
                .iter()
                .map(|name| {
                    name.as_str()
                        .expect("mode enum member is a string")
                        .to_owned()
                })
                .collect(),
            None => schema["oneOf"]
                .as_array()
                .expect("inline mode enum or oneOf")
                .iter()
                .map(|arm| {
                    arm["const"]
                        .as_str()
                        .expect("mode const is a string")
                        .to_owned()
                })
                .collect(),
        };
        assert!(
            !names.is_empty(),
            "mode choices must not be empty: {schema}"
        );
        names
    }
    choices(&tool["inputSchema"]["properties"]["mode"])
}

#[test]
fn advertised_modes_reads_inline_choices_not_stale_definitions() {
    for mode in [
        json!({"type": "string", "enum": ["keyword"]}),
        json!({"oneOf": [{"const": "keyword"}]}),
        json!({"anyOf": [{"type": "string", "enum": ["keyword"]}, {"type": "null"}]}),
        json!({"anyOf": [{"type": "null"}, {"oneOf": [{"const": "keyword"}]}]}),
    ] {
        let list = json!({"result": {"tools": [{"name": "hylla_board_search", "inputSchema": {
            "$defs": {"BoardSearchMode": {"enum": ["keyword", "vector", "mixed"]}},
            "properties": {"mode": mode}
        }}]}});
        assert_eq!(advertised_modes(&list), ["keyword"], "{list}");
    }
}

#[test]
fn advertised_modes_retains_every_inline_choice() {
    let list = json!({"result": {"tools": [{"name": "hylla_board_search", "inputSchema": {
        "properties": {"mode": {"anyOf": [
            {"enum": ["keyword", "vector", "mixed"]}, {"type": "null"}
        ]}}
    }}]}});
    assert_eq!(advertised_modes(&list), ["keyword", "vector", "mixed"]);
}

#[test]
fn advertised_modes_refuses_missing_or_malformed_inline_choices() {
    for mode in [
        Value::Null,
        json!({"$ref": "#/$defs/BoardSearchMode"}),
        json!({"enum": []}),
        json!({"enum": ["keyword", 7]}),
        json!({"oneOf": [{"const": "keyword"}, {"type": "string"}]}),
        json!({"anyOf": [{"enum": ["keyword"]}, {"enum": ["vector"]}]}),
    ] {
        let list = json!({"result": {"tools": [{"name": "hylla_board_search", "inputSchema": {
            "$defs": {"BoardSearchMode": {"enum": ["keyword"]}},
            "properties": {"mode": mode}
        }}]}});
        assert!(
            std::panic::catch_unwind(|| advertised_modes(&list)).is_err(),
            "malformed inline choices must fail: {list}"
        );
    }
}

fn create(key: &str, body: &str) -> (&'static str, Value) {
    (
        "hylla_card_create",
        json!({"card_id": key, "author": "orchestrator", "column": "backlog",
            "title": key, "body": body}),
    )
}

/// One call on its own serve session, so calls land in order: one session
/// answers its calls concurrently.
fn one(data_dir: &Path, call: (&str, Value)) -> Value {
    serve(data_dir, &[call]).remove(0)
}

/// Asks to turn meaning search on with `embed_board`; the call waits for the
/// person's yes.
fn turn_on_embeddings(data_dir: &Path) -> Value {
    one(
        data_dir,
        (
            "hylla_settings_board_search_set",
            json!({"embeddings": true, "embedding_model": "embed_board",
                "similarity_threshold": 0.3, "keyword_weight": 1.0, "vector_weight": 1.0,
                "search_deadline_ms": 30_000}),
        ),
    )
}

/// [`one`] for a call that must succeed.
fn ok(data_dir: &Path, call: (&str, Value)) -> Value {
    let response = one(data_dir, call);
    assert!(response.get("error").is_none(), "{response}");
    response
}

#[test]
fn with_embeddings_off_the_live_list_offers_keyword_alone_and_vector_is_refused() {
    let env = env();
    let dir = env.data_dir.as_path();
    ok(dir, create("heron", "count the herons at dawn"));
    ok(dir, create("finch", "feed the finches"));
    let listed = one(dir, ("tools/list", json!({})));
    assert_eq!(advertised_modes(&listed), vec!["keyword"]);

    let searched = ok(
        dir,
        (
            "hylla_board_search",
            json!({"query": "herons", "columns": ["backlog"]}),
        ),
    );
    let found = &searched["result"]["structuredContent"];
    let keys: Vec<&str> = found["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .filter_map(|c| c["card_id"].as_str())
        .collect();
    assert_eq!(keys, vec!["heron"], "{found}");
    assert_eq!(found["filtered"]["not_matched"], json!(1));

    // Typed a letter at a time: the last word begins "herons".
    let typing = ok(dir, ("hylla_board_search", json!({"query": "hero"})));
    let typing = &typing["result"]["structuredContent"];
    assert_eq!(typing["cards"][0]["card_id"], json!("heron"), "{typing}");
    let mut terms: Vec<&str> = typing["cards"][0]["reasons"]
        .as_array()
        .expect("reasons")
        .iter()
        .flat_map(|r| r["terms"].as_array().expect("terms"))
        .filter_map(Value::as_str)
        .collect();
    terms.sort_unstable();
    terms.dedup();
    assert_eq!(terms, vec!["heron", "herons"], "{typing}");
    assert_eq!(typing["matched"], json!({"exactly": 1}));

    for args in [
        json!({"query": "herons", "mode": "vector"}),
        json!({"mode": "vector"}),
        json!({"mode": "mixed"}),
    ] {
        let vector = one(dir, ("hylla_board_search", args.clone()));
        let refused = &vector["error"];
        assert_eq!(
            refused["data"]["hylla_error"],
            json!("board-embeddings-off"),
            "{args}: {refused}"
        );
        assert_eq!(refused["data"]["setting"], json!("board.search"));
    }
    let read = ok(dir, ("hylla_settings_board_search_get", json!({})));
    let setting = &read["result"]["structuredContent"]["settings"];
    assert_eq!(
        setting["embeddings"],
        json!(false),
        "the shipped row is seeded off"
    );
}

/// The on path through the real binary: a model declared as settings rows
/// before the serve starts, the setting turned on through the tool, and a
/// loopback embeddings endpoint answering. Constant vectors: wiring, not
/// meaning.
#[test]
fn turning_embeddings_on_offers_and_serves_vector_and_mixed() {
    let env = env();
    let base = hylla_test_support::fixture_server::spawn_echo_embeddings_server(8);
    settings_rows::settings_set(
        &env.data_dir,
        "models.embed_board",
        &json!({"model": "boardfix/fixture-embed", "embedding_dim": 8,
            "max_input_tokens": 8192, "tokenizer": "cl100k_base"})
        .to_string(),
    );
    settings_rows::settings_set(
        &env.data_dir,
        "providers.boardfix",
        &json!({"base_url": format!("{base}/v1"), "auth_mode": "none",
            "timeout_ms": 5000, "connect_timeout_ms": 2000})
        .to_string(),
    );
    let dir = env.data_dir.as_path();
    ok(dir, create("heron", "count the herons at dawn"));
    settings_approval::approve(dir, &turn_on_embeddings(dir));
    let listed = one(dir, ("tools/list", json!({})));
    assert_eq!(
        advertised_modes(&listed),
        vec!["keyword", "vector", "mixed"]
    );

    // A search embeds its query alone, so the serve's embed worker stores the
    // card's vector first.
    serve_embed::card_embedded_by_a_serve(dir, "heron");

    // In the backlog: the person's yes to turning it on is a card too, in the
    // column that waits on them, and the fixture model scores every text alike.
    let vector = ok(
        dir,
        (
            "hylla_board_search",
            json!({"query": "birds", "mode": "vector", "columns": ["backlog"]}),
        ),
    );
    let vector = &vector["result"]["structuredContent"];
    assert_eq!(vector["cards"][0]["card_id"], json!("heron"), "{vector}");
    assert_eq!(vector["matched"], json!({"exactly": 1}), "{vector}");
    assert_eq!(vector["filtered"]["not_embedded_yet"], json!(0), "{vector}");
    assert_eq!(vector["filtered"]["embedded_now"], json!(0), "{vector}");

    let mixed = ok(
        dir,
        (
            "hylla_board_search",
            json!({"query": "herons", "mode": "mixed", "columns": ["backlog"]}),
        ),
    );
    let mixed = &mixed["result"]["structuredContent"];
    assert_eq!(mixed["filtered"]["embedded_now"], json!(0), "{mixed}");
    assert_eq!(mixed["cards"][0]["card_id"], json!("heron"), "{mixed}");
    let vias: Vec<&str> = mixed["cards"][0]["reasons"]
        .as_array()
        .expect("reasons")
        .iter()
        .filter_map(|r| r["via"].as_str())
        .collect();
    assert_eq!(mixed["filtered"]["not_embedded_yet"], json!(0), "{mixed}");
    assert!(
        vias.contains(&"keyword") && vias.contains(&"vector"),
        "{mixed}"
    );
}

/// How long the card-pinned serve is held open. The unpinned serve that
/// follows must store the card's vector in less, or the wait proved nothing.
const PINNED_WAIT: Duration = Duration::from_secs(5);

/// Rows in `work.db`'s `board_embed_state`: a worker's first claim writes one.
fn board_embed_state_rows(data_dir: &Path) -> i64 {
    let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
    let conn = rusqlite::Connection::open_with_flags(data_dir.join("work.db"), flags)
        .expect("open work.db");
    let tables: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'board_embed_state'",
            [],
            |row| row.get(0),
        )
        .expect("read the schema");
    if tables == 0 {
        return 0;
    }
    conn.query_row("SELECT count(*) FROM board_embed_state", [], |row| {
        row.get(0)
    })
    .expect("count state rows")
}

/// Holds a serve pinned to `card` open for [`PINNED_WAIT`], with the key set,
/// and returns its answer to `tools/list`, which shows it served.
fn hold_a_pinned_serve(data_dir: &Path, card: &str) -> Value {
    let mut child = settings_rows::hylla(data_dir)
        .args(["serve", "--card-id", card, "--agent-id", "builder-pinned"])
        .env(serve_embed::KEY_VAR, serve_embed::DUMMY_TOKEN)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn a pinned hylla serve");
    let mut stdin = child.stdin.take().expect("stdin");
    for message in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "board-search-test", "version": "0.1.0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}),
    ] {
        writeln!(stdin, "{message}").expect("write to the pinned serve");
    }
    std::thread::sleep(PINNED_WAIT);
    drop(stdin);
    let output = child.wait_with_output().expect("wait for the pinned serve");
    let stdout = String::from_utf8(output.stdout).expect("utf8");
    stdout
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("id") == Some(&json!(2)))
        .unwrap_or_else(|| {
            panic!(
                "the pinned serve did not serve; exit {:?}\nstderr: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr)
            )
        })
}

/// A card-pinned serve is a short-lived agent's: it starts no board embed
/// worker, so it neither embeds a waiting card nor claims the lease, which
/// would arm the vector guard for the scope. An unpinned serve then embeds
/// the same card in less than the wait.
#[test]
fn a_card_pinned_serve_starts_no_board_embed_worker() {
    let env = env();
    let base = hylla_test_support::fixture_server::spawn_echo_embeddings_server(8);
    settings_rows::settings_set(
        &env.data_dir,
        "models.embed_board",
        &json!({"model": "boardkey/fixture-embed", "embedding_dim": 8,
            "max_input_tokens": 8192, "tokenizer": "cl100k_base"})
        .to_string(),
    );
    settings_rows::settings_set(
        &env.data_dir,
        "providers.boardkey",
        &json!({"base_url": format!("{base}/v1"), "auth_mode": "api_key",
            "key_env_var": serve_embed::KEY_VAR, "timeout_ms": 5000,
            "connect_timeout_ms": 2000})
        .to_string(),
    );
    let dir = env.data_dir.as_path();
    ok(dir, create("heron", "count the herons at dawn"));
    let (asked, _) = serve_embed::one(
        dir,
        Some(serve_embed::DUMMY_TOKEN),
        "hylla_settings_board_search_set",
        json!({"embeddings": true, "embedding_model": "embed_board",
            "similarity_threshold": 0.3, "keyword_weight": 1.0, "vector_weight": 1.0,
            "search_deadline_ms": 30_000}),
    );
    settings_approval::approve(dir, &asked);

    let listed = hold_a_pinned_serve(dir, "heron");

    assert!(listed.get("error").is_none(), "{listed}");
    assert_eq!(
        serve_embed::open_card_vectors(dir, "heron"),
        0,
        "the pinned serve stored a vector"
    );
    assert_eq!(
        board_embed_state_rows(dir),
        0,
        "the pinned serve claimed the lease"
    );

    let started = Instant::now();
    serve_embed::card_embedded_by_a_serve(dir, "heron");
    let took = started.elapsed();
    assert!(
        took < PINNED_WAIT,
        "the unpinned serve took {took:?}, not less than the pinned wait {PINNED_WAIT:?}"
    );
}

/// The canonical embedding evidence through the real binary: OpenRouter
/// `openai/text-embedding-3-small`, declared as settings rows the way an
/// operator declares it. It spends money, so it runs only when asked:
///
/// `OPENROUTER_API_KEY=… cargo nextest run -p hylla-cli --test it -E 'test(/^serve_board_search::/)' --run-ignored ignored-only`
#[test]
#[ignore = "calls OpenRouter; set OPENROUTER_API_KEY and run ignored"]
fn real_model_meaning_search_returns_only_cards_above_the_declared_threshold() {
    let env = env();
    settings_rows::settings_set(
        &env.data_dir,
        "models.embed_board",
        &json!({"model": "openrouter/openai/text-embedding-3-small", "embedding_dim": 1536,
            "max_input_tokens": 8191, "tokenizer": "cl100k_base"})
        .to_string(),
    );
    settings_rows::settings_set(
        &env.data_dir,
        "providers.openrouter",
        &json!({"base_url": "https://openrouter.ai/api/v1", "auth_mode": "api_key",
            "key_env_var": "OPENROUTER_API_KEY", "timeout_ms": 30000, "connect_timeout_ms": 5000})
        .to_string(),
    );
    let dir = env.data_dir.as_path();
    ok(
        dir,
        create(
            "ship",
            "Deploy the release: push version 2 to production servers",
        ),
    );
    ok(
        dir,
        create("garden", "Water the tomatoes and weed the beds"),
    );
    settings_approval::approve(dir, &turn_on_embeddings(dir));
    // Meaning ranks only what the board's embed worker has embedded.
    serve_embed::card_embedded_by_a_serve(dir, "ship");
    serve_embed::card_embedded_by_a_serve(dir, "garden");

    // Words: the keyword leg, the last word typed as a beginning.
    let words = ok(dir, ("hylla_board_search", json!({"query": "tomat"})));
    let words = &words["result"]["structuredContent"];
    assert_eq!(words["cards"][0]["card_id"], json!("garden"), "{words}");
    assert_eq!(words["matched"], json!({"exactly": 1}), "{words}");

    // Meaning: no word shared with either card, and only the near one is
    // above the threshold.
    let meaning = ok(
        dir,
        (
            "hylla_board_search",
            json!({"query": "ship a new build to customers", "mode": "vector"}),
        ),
    );
    let meaning = &meaning["result"]["structuredContent"];
    assert_eq!(
        meaning["filtered"]["not_embedded_yet"],
        json!(0),
        "{meaning}"
    );
    let keys: Vec<&str> = meaning["cards"]
        .as_array()
        .expect("cards")
        .iter()
        .filter_map(|c| c["card_id"].as_str())
        .collect();
    assert_eq!(keys, vec!["ship"], "{meaning}");
    assert_eq!(
        meaning["filtered"]["below_threshold"],
        json!(1),
        "{meaning}"
    );
    assert_eq!(meaning["filtered"]["embedded_now"], json!(0), "{meaning}");
    let score = meaning["cards"][0]["score"].as_f64().expect("score");
    assert!(score >= 0.3, "{meaning}");
}
