//! Integration test: through the real binary, a user-declared
//! OpenAI-compatible provider that is not OpenRouter carries every embedding
//! surface: an MCP ingest, a corpus vector search and a board vector search
//! all reach it, under its declared bearer token and each model's wire id.
//! No provider is assumed anywhere on the route.

use serde_json::json;

use crate::serve_embed;

use serve_embed::{
    BOARD_WIRE_MODEL, CONTENT_WIRE_MODEL, DUMMY_TOKEN, ORCH, card_embedded_by_a_serve,
};

const ARTIFACT: &str = "github.com/hylla-io/second-provider";

#[test]
fn a_second_openai_compatible_provider_carries_every_embedding_surface() {
    let env = serve_embed::env();
    let (base, seen) = hylla_test_support::fixture_server::spawn_recording_echo_embeddings_server(
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
    );
    serve_embed::declare_content_embedding(&env.data_dir, &format!("{base}/v1"));
    serve_embed::declare_board_embedding(&env.data_dir);
    let dir = env.data_dir.as_path();

    // Corpus: an embeddings ingest, read back as vector rows.
    serve_embed::ok(
        dir,
        Some(DUMMY_TOKEN),
        "hylla_ingest",
        serve_embed::ingest_args(&env, ARTIFACT, "embeddings"),
    );
    let vectors = serve_embed::corpus_count(
        dir,
        "node_embeddings",
        "SELECT count(node_id) FROM node_embeddings",
    );
    assert!(vectors > 0, "the ingest wrote no vector rows");
    let after_ingest = seen.lock().expect("fixture log").len();
    assert!(after_ingest > 0, "the ingest never reached the provider");

    // Corpus: a vector search embeds its query through the same route.
    let hits = serve_embed::ok(
        dir,
        Some(DUMMY_TOKEN),
        "hylla_search",
        json!({"artifact_id": ARTIFACT, "branch": "main", "query": "herons",
            "mode": {"k": 5}}),
    );
    assert!(
        !hits["items"].as_array().expect("items").is_empty(),
        "{hits}"
    );
    assert!(
        hits.get("limited").is_none(),
        "the meaning search ran: {hits}"
    );

    // Board: the serve's embed worker embeds the card, and a vector search
    // embeds the query.
    serve_embed::ok(
        dir,
        Some(DUMMY_TOKEN),
        "hylla_card_create",
        json!({"card_id": "heron", "author": ORCH, "column": "backlog",
            "title": "heron", "body": "count the herons"}),
    );
    card_embedded_by_a_serve(dir, "heron");
    let board = serve_embed::ok(
        dir,
        Some(DUMMY_TOKEN),
        "hylla_board_search",
        // In the backlog: the person's yes to turning it on is a card too,
        // and the fixture model scores every text alike.
        json!({"query": "birds", "mode": "vector", "columns": ["backlog"]}),
    );
    assert_eq!(board["cards"][0]["card_id"], json!("heron"), "{board}");

    let log = seen.lock().expect("fixture log").clone();
    let mut models = std::collections::BTreeSet::new();
    for request in &log {
        assert_eq!(
            request.request_line, "POST /v1/embeddings HTTP/1.1",
            "every request is the declared embeddings route"
        );
        assert_eq!(
            request.header_values("authorization"),
            vec![format!("Bearer {DUMMY_TOKEN}")],
            "every request carries the declared provider's token"
        );
        models.insert(
            request.json()["model"]
                .as_str()
                .expect("model on the wire")
                .to_owned(),
        );
    }
    assert_eq!(
        models,
        [CONTENT_WIRE_MODEL.to_owned(), BOARD_WIRE_MODEL.to_owned()]
            .into_iter()
            .collect(),
        "both surfaces reached this provider, each under its own model"
    );
}
