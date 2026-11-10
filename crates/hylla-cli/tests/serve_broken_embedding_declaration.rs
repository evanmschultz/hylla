//! Integration test: through the real binary, `hylla serve` starts when the
//! embedding declaration is part-declared or malformed, wherever it is
//! declared: a settings.db row, the environment, or a row no settings surface
//! would accept. The board works through it, the startup notice names the key
//! or row at fault and why, and each embedding feature refuses with the typed
//! error naming it.

use std::path::Path;

use serde_json::{Value, json};

mod serve_embed;
mod settings_approval;
mod settings_rows;

use serve_embed::{Env, ORCH, PROVIDER};

const ARTIFACT: &str = "github.com/hylla-io/broken-embedding";

/// Card create, a board read and a keyword board search, one session each so
/// each sees the write before it, under `env`. Returns every session's stderr.
fn drive_the_board(data_dir: &Path, env: &[(&str, &str)]) -> Vec<String> {
    let mut stderr = Vec::new();
    let mut call = |name: &str, args: Value| {
        let mut served = serve_embed::serve_with_env(data_dir, None, env, &[(name, args)]);
        serve_embed::assert_stdout_is_json_rpc(&served);
        let response = served.responses.remove(0);
        assert!(
            response.get("error").is_none() && response["result"]["isError"] != json!(true),
            "{name}: {response}\nstderr: {}",
            served.stderr
        );
        stderr.push(served.stderr);
        response["result"]["structuredContent"].clone()
    };
    let card = call(
        "hylla_card_create",
        json!({"card_id": "heron", "author": ORCH, "column": "backlog",
            "title": "Count the herons", "body": "Count the herons at dawn."}),
    );
    assert_eq!(card["card_id"], json!("heron"), "{card}");
    let board = call("hylla_board_get", json!({}));
    assert!(
        board["cards"]
            .as_array()
            .expect("cards")
            .iter()
            .any(|c| c["card_id"] == json!("heron")),
        "the card is on the board: {board}"
    );
    let found = call("hylla_board_search", json!({"query": "herons"}));
    assert_eq!(found["cards"][0]["card_id"], json!("heron"), "{found}");
    stderr
}

/// Every notice says embeddings are off and names each of `needles`.
fn assert_notices_name(stderr: &[String], needles: &[&str]) {
    for notice in stderr {
        assert!(
            notice.contains("hylla serve: embeddings are off"),
            "the notice says embeddings are off: {notice}"
        );
        for needle in needles {
            assert!(notice.contains(needle), "{needle:?} unnamed: {notice}");
        }
    }
}

/// An embeddings ingest refuses with the typed error naming every one of
/// `needles`, and writes no node. Returns the refusal.
fn assert_ingest_refuses(env: &Env, vars: &[(&str, &str)], needles: &[&str]) -> Value {
    let mut served = serve_embed::serve_with_env(
        &env.data_dir,
        None,
        vars,
        &[(
            "hylla_ingest",
            serve_embed::ingest_args(env, ARTIFACT, "embeddings"),
        )],
    );
    let response = served.responses.remove(0);
    for needle in needles {
        serve_embed::assert_embedding_refusal("hylla_ingest", &response, needle);
    }
    assert_eq!(serve_embed::node_count(&env.data_dir, ARTIFACT), 0);
    response
}

/// A vector search over a structurally ingested artifact refuses naming every
/// one of `needles`, while a keyword search over it serves.
fn assert_vector_search_refuses(env: &Env, vars: &[(&str, &str)], needles: &[&str]) {
    let mut served = serve_embed::serve_with_env(
        &env.data_dir,
        None,
        vars,
        &[(
            "hylla_ingest",
            serve_embed::ingest_args(env, ARTIFACT, "structural"),
        )],
    );
    let ingested = served.responses.remove(0);
    assert!(ingested.get("error").is_none(), "{ingested}");
    let mut served = serve_embed::serve_with_env(
        &env.data_dir,
        None,
        vars,
        &[
            (
                "hylla_search",
                json!({"artifact_id": ARTIFACT, "branch": "main", "query": "herons",
                    "mode": {"k": 5}}),
            ),
            (
                "hylla_search",
                json!({"artifact_id": ARTIFACT, "branch": "main", "query": "herons"}),
            ),
        ],
    );
    let keyword = served.responses.remove(1);
    let vector = served.responses.remove(0);
    for needle in needles {
        serve_embed::assert_embedding_refusal("hylla_search", &vector, needle);
    }
    assert!(keyword.get("error").is_none(), "keyword search: {keyword}");
}

/// A data root whose settings.db exists, so a raw row can be put in it.
fn env_with_settings() -> Env {
    let env = serve_embed::env();
    serve_embed::serve(&env.data_dir, None, &[]);
    env
}

/// The provider row every case routes through; never dialled.
fn declare_provider(data_dir: &Path) {
    settings_rows::settings_set(
        data_dir,
        &format!("providers.{PROVIDER}"),
        &json!({"base_url": "http://127.0.0.1:1/v1", "auth_mode": "none",
            "timeout_ms": 10000, "connect_timeout_ms": 5000})
        .to_string(),
    );
}

/// `models.embed_content` declared with no `embedding_dim`, which `settings
/// set` accepts.
#[test]
fn a_content_row_without_a_width_serves_and_names_the_missing_width() {
    let env = serve_embed::env();
    declare_provider(&env.data_dir);
    settings_rows::settings_set(
        &env.data_dir,
        "models.embed_content",
        &json!({"model": format!("{PROVIDER}/content-embedder"), "max_input_tokens": 8192,
            "tokenizer": "cl100k_base", "fallback_policy": "split"})
        .to_string(),
    );
    let stderr = drive_the_board(&env.data_dir, &[]);
    assert_notices_name(&stderr, &["models.embed_content", "embedding_dim"]);
    let refused = assert_ingest_refuses(&env, &[], &["models.embed_content", "embedding_dim"]);
    // Declared but broken, never "nothing declared".
    serve_embed::assert_refusal_reason("hylla_ingest", &refused, "corpus-width-invalid");
    assert_vector_search_refuses(&env, &[], &["embedding_dim"]);
}

/// Only the width is declared, by variable, with no model.
#[test]
fn a_width_declared_by_variable_alone_serves_and_names_the_missing_model() {
    let env = serve_embed::env();
    let vars = [("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", "1536")];
    let stderr = drive_the_board(&env.data_dir, &vars);
    assert_notices_name(&stderr, &["models.embed_content.model"]);
    assert_ingest_refuses(&env, &vars, &["models.embed_content.model"]);
}

/// A width variable that is not a number: the notice and the refusal name the
/// variable it came from, so the operator knows where to look.
#[test]
fn a_garbage_width_variable_serves_and_names_the_variable() {
    const WIDTH_VAR: &str = "HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM";
    let env = serve_embed::env();
    let vars = [
        (
            "HYLLA_MODELS__EMBED_CONTENT__MODEL",
            "localcompat/content-embedder",
        ),
        (WIDTH_VAR, "wide"),
    ];
    let stderr = drive_the_board(&env.data_dir, &vars);
    assert_notices_name(&stderr, &["embedding_dim", WIDTH_VAR]);
    let refused = assert_ingest_refuses(&env, &vars, &["embedding_dim", WIDTH_VAR]);
    serve_embed::assert_refusal_reason("hylla_ingest", &refused, "corpus-width-invalid");
}

/// A `models.embed_content` row no settings surface would write.
#[test]
fn a_malformed_content_row_serves_and_names_the_row() {
    let env = env_with_settings();
    declare_provider(&env.data_dir);
    serve_embed::put_raw_row(&env.data_dir, "models.embed_content", r#"{"model": 7}"#);
    let stderr = drive_the_board(&env.data_dir, &[]);
    assert_notices_name(&stderr, &["models.embed_content", "settings.db row"]);
    assert_ingest_refuses(&env, &[], &["models.embed_content", "settings.db row"]);
    assert_vector_search_refuses(&env, &[], &["models.embed_content"]);
}

/// A content row broken after a serve opened the corpus WITH vectors: the
/// next serve opens that corpus without its width and still starts.
#[test]
fn a_content_row_broken_after_vectors_existed_still_serves() {
    let env = serve_embed::env();
    serve_embed::declare_content_embedding(&env.data_dir, "http://127.0.0.1:1/v1");
    serve_embed::serve(&env.data_dir, Some(serve_embed::DUMMY_TOKEN), &[]);
    let vector_tables: i64 = rusqlite::Connection::open(env.data_dir.join("hylla.db"))
        .expect("open the corpus")
        .query_row(
            "SELECT count(name) FROM sqlite_master WHERE name = 'node_embeddings'",
            [],
            |row| row.get(0),
        )
        .expect("read sqlite_master");
    assert_eq!(
        vector_tables, 1,
        "precondition: the first serve opened the corpus with its vector table"
    );
    serve_embed::put_raw_row(&env.data_dir, "models.embed_content", r#"{"model": 7}"#);
    let stderr = drive_the_board(&env.data_dir, &[]);
    assert_notices_name(&stderr, &["models.embed_content", "settings.db row"]);
}

/// A malformed `providers.<p>` row under a readable content row.
#[test]
fn a_malformed_provider_row_serves_and_names_the_row() {
    let env = env_with_settings();
    serve_embed::declare_content_embedding(&env.data_dir, "http://127.0.0.1:1/v1");
    let row = format!("providers.{PROVIDER}");
    serve_embed::put_raw_row(&env.data_dir, &row, r#"{"base_url": 3}"#);
    let stderr = drive_the_board(&env.data_dir, &[]);
    assert_notices_name(&stderr, &[&row, "settings.db row"]);
    assert_ingest_refuses(&env, &[], &[&row, "settings.db row"]);
}

/// A malformed row for the model board search names: keyword board search
/// serves, and vector board search refuses naming the row.
#[test]
fn a_malformed_board_model_row_serves_and_board_vector_search_names_the_row() {
    let env = env_with_settings();
    serve_embed::declare_content_embedding(&env.data_dir, "http://127.0.0.1:1/v1");
    serve_embed::declare_board_embedding(&env.data_dir);
    serve_embed::put_raw_row(&env.data_dir, "models.embed_board", r#"{"model": []}"#);
    let key = [(serve_embed::KEY_VAR, serve_embed::DUMMY_TOKEN)];
    let stderr = drive_the_board(&env.data_dir, &key);
    for notice in &stderr {
        assert!(
            notice.contains("board vector and mixed search are off")
                && notice.contains("models.embed_board"),
            "the notice names the board row: {notice}"
        );
    }
    for mode in ["vector", "mixed"] {
        let (response, _) = serve_embed::one(
            &env.data_dir,
            Some(serve_embed::DUMMY_TOKEN),
            "hylla_board_search",
            json!({"query": "herons", "mode": mode}),
        );
        let error = serve_embed::error_of("hylla_board_search", &response);
        assert_eq!(error["code"], json!(-32602), "{mode}: {error}");
        assert_eq!(
            error["data"]["hylla_error"],
            json!("board-embedding-model-invalid"),
            "{error}"
        );
        let message = error["message"].as_str().expect("message");
        assert!(
            message.contains("models.embed_board") && message.contains("settings.db row"),
            "{message}"
        );
        assert!(message.contains("invalid type: sequence"), "{message}");
    }
}

/// A malformed `board.search` row: keyword board search serves, and a vector
/// or mixed board search refuses as the operator's declaration to fix — the
/// caller's error class, tagged, naming the row — never a server fault.
#[test]
fn a_malformed_board_search_row_serves_keyword_search_and_names_the_row() {
    let env = env_with_settings();
    serve_embed::put_raw_row(&env.data_dir, "board.search", r#"{"embeddings": "yes"}"#);
    let stderr = drive_the_board(&env.data_dir, &[]);
    for notice in &stderr {
        assert!(
            notice.contains("board.search"),
            "the notice names the row: {notice}"
        );
    }
    for mode in ["vector", "mixed"] {
        let (response, _) = serve_embed::one(
            &env.data_dir,
            None,
            "hylla_board_search",
            json!({"query": "herons", "mode": mode}),
        );
        let error = serve_embed::error_of("hylla_board_search", &response);
        assert_eq!(error["code"], json!(-32602), "{mode}: {error}");
        assert_eq!(
            error["data"]["hylla_error"],
            json!("board-search-unreadable"),
            "{mode}: {error}"
        );
        assert_eq!(error["data"]["setting"], json!("board.search"), "{error}");
        let message = error["message"].as_str().expect("message");
        assert!(message.contains("board.search"), "{error}");
    }
}

/// A malformed row for a model no embedding uses: serve starts, the board
/// works, and the notice names the row it left out.
#[test]
fn a_malformed_non_embedding_model_row_serves_and_names_the_row() {
    let env = env_with_settings();
    serve_embed::put_raw_row(&env.data_dir, "models.summarize", r#"{"model": false}"#);
    let stderr = drive_the_board(&env.data_dir, &[]);
    for notice in &stderr {
        assert!(
            notice.contains("models.summarize") && notice.contains("settings.db row"),
            "the notice names the row: {notice}"
        );
    }
}
