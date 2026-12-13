//! Integration test: through the real binary, `hylla serve` starts when the
//! declared embedding width disagrees with the width an existing corpus's
//! vectors were written at, whether the row or a variable declares it.
//!
//! The corpus opens without vectors and its vector history stays as it was:
//! nothing is rebuilt at the declared width. The board works, the startup
//! notice names both widths, and each embedding feature refuses with the typed
//! cause; a vector search answers with keyword hits marked limited, as the
//! store opened holds no vectors. That a delete through this open still closes a retired node's
//! embedding windows is proven where the open is, in `cmd::common`.

use serde_json::{Value, json};

use crate::serve_embed;
use crate::settings_rows;

use hylla_test_support::rows::{closed_sql, open_sql};
use serve_embed::{DUMMY_TOKEN, Env, ORCH};

const ARTIFACT: &str = "github.com/hylla-io/width-disagrees";

/// The width the corpus is first written at.
const CORPUS_WIDTH: usize = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM;

/// The width declared afterwards, which the corpus cannot take.
const DECLARED_WIDTH: usize = 2 * CORPUS_WIDTH;

const WIDTH_VAR: &str = "HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM";

/// A corpus whose vectors are [`CORPUS_WIDTH`] wide, written by a real
/// embeddings ingest through the fixture provider.
fn corpus_with_vectors() -> Env {
    let env = serve_embed::env();
    let base = hylla_test_support::fixture_server::spawn_echo_embeddings_server(CORPUS_WIDTH);
    serve_embed::declare_content_embedding(&env.data_dir, &format!("{base}/v1"));
    serve_embed::ok(
        &env.data_dir,
        Some(DUMMY_TOKEN),
        "hylla_ingest",
        serve_embed::ingest_args(&env, ARTIFACT, "embeddings"),
    );
    assert!(
        vector_rows(&env) > 0,
        "precondition: the ingest wrote vectors"
    );
    assert!(
        vector_table_ddl(&env).contains(&format!("4 * {CORPUS_WIDTH})")),
        "precondition: the vector table is {CORPUS_WIDTH} wide: {}",
        vector_table_ddl(&env)
    );
    env
}

/// The `models.embed_content` row, as [`serve_embed::declare_content_embedding`]
/// declares it, at `width`.
fn redeclare_row_width(env: &Env, width: usize) {
    let mut row: Value = serde_json::from_str(&settings_row(env, "models.embed_content"))
        .expect("the content row is JSON");
    row["embedding_dim"] = json!(width);
    settings_rows::settings_set(&env.data_dir, "models.embed_content", &row.to_string());
}

fn settings_row(env: &Env, key: &str) -> String {
    let conn = rusqlite::Connection::open(env.data_dir.join("settings.db")).expect("settings.db");
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
        row.get(0)
    })
    .expect("the row is declared")
}

fn vector_rows(env: &Env) -> i64 {
    serve_embed::corpus_count(
        &env.data_dir,
        "node_embeddings",
        "SELECT count(node_id) FROM node_embeddings",
    )
}

fn vector_table_ddl(env: &Env) -> String {
    rusqlite::Connection::open(env.data_dir.join("hylla.db"))
        .expect("open the corpus")
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'node_embeddings'",
            [],
            |row| row.get(0),
        )
        .expect("the vector table exists")
}

/// Open embedding rows whose node is no longer open: each is a vector a
/// retired node left behind.
fn orphaned_open_vectors(env: &Env) -> i64 {
    serve_embed::corpus_count(
        &env.data_dir,
        "node_embeddings",
        &format!(
            "SELECT count(e.node_id) FROM node_embeddings AS e
         WHERE {open_e} AND NOT EXISTS (
             SELECT 1 FROM nodes AS n
             WHERE n.node_id = e.node_id AND n.artifact_id = e.artifact_id
               AND n.branch = e.branch AND {open_n})",
            open_e = open_sql("e."),
            open_n = open_sql("n.")
        ),
    )
}

fn closed_vectors(env: &Env) -> i64 {
    serve_embed::corpus_count(
        &env.data_dir,
        "node_embeddings",
        &format!(
            "SELECT count(node_id) FROM node_embeddings WHERE {closed}",
            closed = closed_sql("")
        ),
    )
}

/// The serve starts under `vars` and the declared width, the board works, and
/// every notice names both widths. The key is present throughout, so the
/// width is the only thing off.
fn assert_the_board_works(env: &Env, vars: &[(&str, &str)]) {
    let calls = [
        (
            "hylla_card_create",
            json!({"card_id": "heron", "author": ORCH, "column": "backlog",
                "title": "Count the herons", "body": "Count the herons at dawn."}),
        ),
        ("hylla_board_get", json!({})),
        ("hylla_board_search", json!({"query": "herons"})),
    ];
    for (name, args) in calls {
        let mut served =
            serve_embed::serve_with_env(&env.data_dir, Some(DUMMY_TOKEN), vars, &[(name, args)]);
        serve_embed::assert_stdout_is_json_rpc(&served);
        let response = served.responses.remove(0);
        assert!(
            response.get("error").is_none() && response["result"]["isError"] != json!(true),
            "{name}: {response}\nstderr: {}",
            served.stderr
        );
        for needle in [
            "hylla serve: embeddings are off",
            &format!("{CORPUS_WIDTH} wide"),
            &format!("declares {DECLARED_WIDTH}"),
        ] {
            assert!(
                served.stderr.contains(needle),
                "{needle:?} unnamed: {}",
                served.stderr
            );
        }
    }
    let (board, _) = serve_embed::one(&env.data_dir, None, "hylla_board_get", json!({}));
    assert!(
        board["result"]["structuredContent"]["cards"]
            .as_array()
            .expect("cards")
            .iter()
            .any(|c| c["card_id"] == json!("heron")),
        "the card is on the board: {board}"
    );
}

/// An embeddings ingest refuses with the width cause naming both widths, a
/// vector search answers with keyword hits marked limited because the corpus
/// opened without vectors, and nothing is written.
fn assert_embedding_features_refuse(env: &Env, vars: &[(&str, &str)]) {
    let nodes = serve_embed::node_count(&env.data_dir, ARTIFACT);
    let vectors = vector_rows(env);
    let mut args = serve_embed::ingest_args(env, ARTIFACT, "embeddings");
    args["version"] = json!("0.0.9");
    let mut served = serve_embed::serve_with_env(
        &env.data_dir,
        Some(DUMMY_TOKEN),
        vars,
        &[
            ("hylla_ingest", args),
            (
                "hylla_search",
                json!({"artifact_id": ARTIFACT, "branch": "main", "query": "herons",
                    "mode": {"k": 5}}),
            ),
        ],
    );
    let search = served.responses.remove(1);
    let ingest = served.responses.remove(0);
    serve_embed::assert_refusal_reason("hylla_ingest", &ingest, "corpus-width-disagrees");
    assert!(
        search.get("error").is_none() && search["result"]["isError"] != json!(true),
        "hylla_search: {search}"
    );
    let limited = &search["result"]["structuredContent"]["limited"];
    assert_eq!(
        limited["reason"],
        json!("meaning-search-failed"),
        "{search}"
    );
    assert_eq!(limited["kind"], json!("no-vectors"), "{search}");
    for needle in [CORPUS_WIDTH.to_string(), DECLARED_WIDTH.to_string()] {
        serve_embed::assert_embedding_refusal("hylla_ingest", &ingest, &needle);
    }
    assert_eq!(serve_embed::node_count(&env.data_dir, ARTIFACT), nodes);
    assert_eq!(vector_rows(env), vectors, "no vector was written");
}

/// The vector history is the one the corpus held: no row lost, no window
/// closed, no vector left without its node, and the table at its own width,
/// never rebuilt at the declared one.
fn assert_history_kept(env: &Env, before: i64) {
    assert_eq!(vector_rows(env), before, "the vector history is kept");
    assert_eq!(closed_vectors(env), 0, "no window was closed");
    assert_eq!(orphaned_open_vectors(env), 0, "no vector outlives its node");
    let ddl = vector_table_ddl(env);
    assert!(ddl.contains(&format!("4 * {CORPUS_WIDTH})")), "{ddl}");
    assert!(!ddl.contains(&format!("4 * {DECLARED_WIDTH})")), "{ddl}");
}

/// The row declares the new width.
#[test]
fn a_row_width_the_corpus_cannot_take_serves_without_vectors() {
    let env = corpus_with_vectors();
    let before = vector_rows(&env);
    redeclare_row_width(&env, DECLARED_WIDTH);
    assert_the_board_works(&env, &[]);
    assert_embedding_features_refuse(&env, &[]);
    assert_history_kept(&env, before);
}

/// A variable declares the new width over the row's.
#[test]
fn a_variable_width_the_corpus_cannot_take_serves_without_vectors() {
    let env = corpus_with_vectors();
    let before = vector_rows(&env);
    let width = DECLARED_WIDTH.to_string();
    let vars = [(WIDTH_VAR, width.as_str())];
    assert_the_board_works(&env, &vars);
    assert_embedding_features_refuse(&env, &vars);
    let (response, served) = {
        let mut served = serve_embed::serve_with_env(
            &env.data_dir,
            Some(DUMMY_TOKEN),
            &vars,
            &[(
                "hylla_ingest",
                serve_embed::ingest_args(&env, ARTIFACT, "embeddings"),
            )],
        );
        (served.responses.remove(0), served)
    };
    serve_embed::assert_embedding_refusal("hylla_ingest", &response, WIDTH_VAR);
    assert!(served.stderr.contains(WIDTH_VAR), "{}", served.stderr);
    assert_history_kept(&env, before);
}
