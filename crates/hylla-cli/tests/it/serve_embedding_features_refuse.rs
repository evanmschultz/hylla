//! Integration test: through the real binary, with the declared embedding
//! key absent from the server's environment, every feature that needs an
//! embedding refuses loudly when it is used: the caller's error, tagged,
//! naming the missing variable, and nothing written. A search by meaning is
//! the exception: a vector search, and a query's vector part, answer without
//! it, marked limited, naming the variable.
//!
//! Each refusal has a control: the same call with the key present gets past
//! the embedding check, so the refusal is the key's and nothing else's.

use serde_json::{Value, json};

use crate::serve_embed;

use serve_embed::{DUMMY_TOKEN, Env, KEY_VAR, ORCH, card_embedded_by_a_serve};

const ARTIFACT: &str = "github.com/hylla-io/embed-refusal";

/// A data root whose content and board models both route through the
/// fixture provider, keyed by [`KEY_VAR`].
fn declared() -> Env {
    let env = serve_embed::env();
    let base = hylla_test_support::fixture_server::spawn_echo_embeddings_server(
        hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM,
    );
    serve_embed::declare_content_embedding(&env.data_dir, &format!("{base}/v1"));
    serve_embed::declare_board_embedding(&env.data_dir);
    env
}

/// A structural ingest of the repository: it needs no embedding, so it runs
/// with the key absent, and gives the searches an artifact to search.
fn structural_ingest(env: &Env) {
    let out = serve_embed::ok(
        &env.data_dir,
        None,
        "hylla_ingest",
        serve_embed::ingest_args(env, ARTIFACT, "structural"),
    );
    assert!(
        serve_embed::node_count(&env.data_dir, ARTIFACT) > 0,
        "a structural ingest wrote nodes: {out}"
    );
}

/// The key-absent call, refused naming the variable.
fn refused(env: &Env, name: &str, args: Value) {
    let (response, served) = serve_embed::one(&env.data_dir, None, name, args);
    serve_embed::assert_stdout_is_json_rpc(&served);
    serve_embed::assert_embedding_refusal(name, &response, KEY_VAR);
}

/// The same call with the key present: whatever it answers, it is not the
/// embedding refusal.
fn not_refused_for_embeddings(env: &Env, name: &str, args: Value) -> Value {
    let (response, _) = serve_embed::one(&env.data_dir, Some(DUMMY_TOKEN), name, args);
    assert_ne!(
        response["error"]["data"]["hylla_error"],
        json!("embedding-unavailable"),
        "{name} with the key present: {response}"
    );
    response
}

#[test]
fn an_embeddings_ingest_refuses_and_writes_nothing() {
    let env = declared();
    refused(
        &env,
        "hylla_ingest",
        serve_embed::ingest_args(&env, ARTIFACT, "embeddings"),
    );
    assert_eq!(serve_embed::node_count(&env.data_dir, ARTIFACT), 0);
    assert_eq!(
        serve_embed::corpus_count(
            &env.data_dir,
            "artifacts",
            &format!("SELECT count(artifact_id) FROM artifacts WHERE artifact_id = '{ARTIFACT}'"),
        ),
        0
    );

    // Control: the same ingest with the key present lands, with vectors.
    let response = not_refused_for_embeddings(
        &env,
        "hylla_ingest",
        serve_embed::ingest_args(&env, ARTIFACT, "embeddings"),
    );
    assert!(response.get("error").is_none(), "{response}");
    assert!(serve_embed::node_count(&env.data_dir, ARTIFACT) > 0);
    assert!(
        serve_embed::corpus_count(
            &env.data_dir,
            "node_embeddings",
            "SELECT count(node_id) FROM node_embeddings",
        ) > 0,
        "the keyed ingest wrote vectors"
    );
}

#[test]
fn a_structural_ingest_is_not_refused() {
    let env = declared();
    structural_ingest(&env);
}

#[test]
fn a_summary_submit_refuses_before_reading_an_item() {
    let env = declared();
    structural_ingest(&env);
    let args = json!({"artifact_id": ARTIFACT, "branch": "main", "items": []});
    refused(&env, "hylla_submit_summary", args.clone());
    not_refused_for_embeddings(&env, "hylla_submit_summary", args);
}

/// The ids of a search answer's hits, sorted.
fn hit_ids(answer: &Value) -> Vec<String> {
    let mut ids: Vec<String> = answer["items"]
        .as_array()
        .unwrap_or_else(|| panic!("items: {answer}"))
        .iter()
        .map(|hit| hit["id"].as_str().expect("hit id").to_owned())
        .collect();
    ids.sort();
    ids
}

#[test]
fn a_vector_search_answers_keyword_hits_marked_limited() {
    const K: usize = 5;
    let env = declared();
    // Ingested with the key, so the artifact has vectors to search.
    serve_embed::ok(
        &env.data_dir,
        Some(DUMMY_TOKEN),
        "hylla_ingest",
        serve_embed::ingest_args(&env, ARTIFACT, "embeddings"),
    );
    let vector = json!({"artifact_id": ARTIFACT, "branch": "main", "query": "herons",
        "mode": {"k": K}});
    let keyword = serve_embed::ok(
        &env.data_dir,
        None,
        "hylla_search",
        json!({"artifact_id": ARTIFACT, "branch": "main", "query": "herons"}),
    );
    assert!(keyword.get("limited").is_none(), "{keyword}");
    let keyword_ids = hit_ids(&keyword);
    assert!(
        !keyword_ids.is_empty() && keyword_ids.len() <= K,
        "precondition: one page of keyword hits under k: {keyword}"
    );

    let limited = serve_embed::ok(&env.data_dir, None, "hylla_search", vector.clone());
    assert_eq!(
        limited["limited"]["reason"],
        json!("meaning-search-failed"),
        "{limited}"
    );
    assert_eq!(
        limited["limited"]["kind"],
        json!("declaration-broken"),
        "{limited}"
    );
    let cause = limited["limited"]["cause"].as_str().expect("a named cause");
    assert!(cause.contains(KEY_VAR), "{limited}");
    assert_eq!(
        hit_ids(&limited),
        keyword_ids,
        "the keyword hits: {limited}"
    );

    // Control: with the key present the meaning search runs, unmarked.
    let embedded = serve_embed::ok(&env.data_dir, Some(DUMMY_TOKEN), "hylla_search", vector);
    assert!(embedded.get("limited").is_none(), "{embedded}");
}

/// `hylla_query` with a vector part does not refuse for the key: it drops the
/// vector part, answers with the rest, and marks the answer limited naming the
/// variable. With the key present the vector part runs, unmarked.
#[test]
fn a_query_with_a_vector_part_drops_it_and_is_marked_limited() {
    let env = declared();
    // Ingested with the key, so the artifact has vectors to search.
    serve_embed::ok(
        &env.data_dir,
        Some(DUMMY_TOKEN),
        "hylla_ingest",
        serve_embed::ingest_args(&env, ARTIFACT, "embeddings"),
    );
    let args = json!({"artifact_id": ARTIFACT, "branch": "main",
        "keyword": {"text": "herons"}, "vector": {}});
    let limited = serve_embed::ok(&env.data_dir, None, "hylla_query", args.clone());
    assert_eq!(
        limited["limited"]["kind"],
        json!("declaration-broken"),
        "{limited}"
    );
    let cause = limited["limited"]["cause"].as_str().expect("a named cause");
    assert!(cause.contains(KEY_VAR), "{limited}");
    assert!(
        limited.get("vector").is_none(),
        "the vector part did not run: {limited}"
    );

    // Control: with the key present the vector part runs, unmarked.
    let embedded = serve_embed::ok(&env.data_dir, Some(DUMMY_TOKEN), "hylla_query", args);
    assert!(embedded.get("limited").is_none(), "{embedded}");
    assert!(embedded.get("vector").is_some(), "{embedded}");
}

#[test]
fn a_concept_submit_refuses_and_writes_no_concept() {
    let env = declared();
    structural_ingest(&env);
    let concepts = || {
        serve_embed::corpus_count(
            &env.data_dir,
            "nodes",
            "SELECT count(node_id) FROM nodes WHERE kind = 'concept.Concept'",
        )
    };
    let args = json!({"artifact_id": ARTIFACT, "branch": "main", "edge_version": 1,
        "concepts": [{"name": "heron", "summary": "A wading bird.", "domain": "birds",
            "node_ids": []}]});
    refused(&env, "hylla_submit_concepts", args.clone());
    assert_eq!(concepts(), 0, "a refused submit wrote a concept");
    not_refused_for_embeddings(&env, "hylla_submit_concepts", args);
}

#[test]
fn a_concept_split_refuses_and_a_prune_does_not() {
    let env = declared();
    let split = json!({"at_band": 1, "refine": {"op": "split",
        "source": "__corpus__@concepts/heron",
        "targets": [{"member": "x", "target": "__corpus__@concepts/egret"}]}});
    refused(&env, "hylla_concept_refine", split.clone());
    not_refused_for_embeddings(&env, "hylla_concept_refine", split);
    // A prune queues nothing to embed: refused, if at all, for another reason.
    let (prune, _) = serve_embed::one(
        &env.data_dir,
        None,
        "hylla_concept_refine",
        json!({"at_band": 1, "refine": {"op": "prune", "sense_id": "__corpus__@concepts/heron"}}),
    );
    assert_ne!(
        prune["error"]["data"]["hylla_error"],
        json!("embedding-unavailable"),
        "{prune}"
    );
}

#[test]
fn a_vector_or_mixed_board_search_refuses_naming_the_variable() {
    let env = declared();
    serve_embed::ok(
        &env.data_dir,
        None,
        "hylla_card_create",
        json!({"card_id": "heron", "author": ORCH, "column": "backlog",
            "title": "heron", "body": "count the herons"}),
    );
    for mode in ["vector", "mixed"] {
        let (response, served) = serve_embed::one(
            &env.data_dir,
            None,
            "hylla_board_search",
            json!({"query": "herons", "mode": mode}),
        );
        let error = serve_embed::error_of("hylla_board_search", &response);
        assert_eq!(
            error["data"]["hylla_error"],
            json!("board-embedding-model-invalid"),
            "{mode}: {error}"
        );
        let message = error["message"].as_str().expect("message");
        assert!(message.contains(KEY_VAR), "{mode}: {message}");
        assert!(
            served
                .stderr
                .contains("board vector and mixed search are off"),
            "the startup notice names the board model too: {}",
            served.stderr
        );
    }
    // Keyword board search is not an embedding feature.
    let found = serve_embed::ok(
        &env.data_dir,
        None,
        "hylla_board_search",
        json!({"query": "herons"}),
    );
    assert_eq!(found["cards"][0]["card_id"], json!("heron"), "{found}");
    // Control: with the key present, the serve's embed worker embeds the
    // card and vector board search serves.
    // In the backlog: the person's yes to turning it on is a card too, and
    // the fixture model scores every text alike.
    card_embedded_by_a_serve(&env.data_dir, "heron");
    let vector = serve_embed::ok(
        &env.data_dir,
        Some(DUMMY_TOKEN),
        "hylla_board_search",
        json!({"query": "herons", "mode": "vector", "columns": ["backlog"]}),
    );
    assert_eq!(vector["cards"][0]["card_id"], json!("heron"), "{vector}");
}
