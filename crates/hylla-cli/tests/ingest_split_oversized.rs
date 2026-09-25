//! `hylla ingest` under fallback `split` turns an over-size unit into `_N`
//! nodes that each carry a vector, instead of aborting — for a long Rust
//! function and a long Markdown paragraph alike — and refuses up front a
//! declared split size the embedding model could never take.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_cli::cmd::ingest::{IngestArgs, IngestMode, run};
use hylla_test_support::fixtures::{FIXTURE_EMBEDDING_DIM, write_rust_crate};

/// Well under a single unsplit unit's token count, so without the split this
/// ingest can only abort.
const CAP_TOKENS: usize = 200;

/// Under [`CAP_TOKENS`] in characters, so every piece fits the model.
const SPLIT_CHARS: usize = 150;

fn rust_source() -> String {
    let body: String = (0..40)
        .map(|i| format!("    let value_{i} = {i} * 2 + 1;\n"))
        .collect();
    format!(
        "pub fn wide() -> u32 {{\n{body}    value_0\n}}\n\npub fn narrow() -> u32 {{\n    wide()\n}}\n"
    )
}

fn markdown_source() -> String {
    let paragraph: Vec<String> = (0..120).map(|i| format!("word{i}")).collect();
    format!("# Notes\n\n{}\n", paragraph.join(" "))
}

fn declaration(base_url: &str, cap: usize, split_chars: usize) -> String {
    format!(
        "[models.embed_content]\n\
         model = \"fixture/text-embedding-fixture\"\n\
         embedding_dim = {FIXTURE_EMBEDDING_DIM}\n\
         max_input_tokens = {cap}\n\
         margin = 0\n\
         tokenizer = \"cl100k_base\"\n\
         fallback_policy = \"split\"\n\
         \n\
         [providers.fixture]\n\
         base_url = \"{base_url}\"\n\
         auth_mode = \"none\"\n\
         timeout_ms = 30000\n\
         connect_timeout_ms = 5000\n\
         \n\
         [ingest.split]\n\
         max_chars = {split_chars}\n"
    )
}

struct World {
    _repo: tempfile::TempDir,
    state: tempfile::TempDir,
    repo: Utf8PathBuf,
    config: Utf8PathBuf,
}

fn world(cap: usize, split_chars: usize) -> World {
    let repo_dir = tempfile::tempdir().expect("repo tempdir");
    write_rust_crate(repo_dir.path(), &rust_source());
    std::fs::write(repo_dir.path().join("NOTES.md"), markdown_source()).expect("write markdown");
    let state = tempfile::tempdir().expect("state tempdir");
    let config = Utf8PathBuf::from_path_buf(state.path().join("hylla.toml")).expect("utf8");
    let base_url = format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(FIXTURE_EMBEDDING_DIM)
    );
    std::fs::write(
        &config,
        format!(
            "data_dir = {0:?}\n[storage]\ndb_path = {1:?}\n{2}",
            state.path().to_str().expect("utf8"),
            state.path().join("corpus.sqlite3").to_str().expect("utf8"),
            declaration(&base_url, cap, split_chars)
        ),
    )
    .expect("write config");
    let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8");
    World {
        _repo: repo_dir,
        state,
        repo,
        config,
    }
}

async fn ingest(world: &World, artifact: &str) -> anyhow::Result<()> {
    run(
        Some(world.config.as_path()),
        IngestArgs {
            repo: world.repo.clone(),
            mode: IngestMode::Embeddings,
            artifact_id: artifact.to_owned(),
            branch: "main".to_owned(),
            release_version: None,
            release_label: None,
            allow_dirty: false,
            doi: None,
        },
    )
    .await
    .map(|_| ())
}

async fn corpus(world: &World) -> libsql::Connection {
    libsql::Builder::new_local(world.state.path().join("corpus.sqlite3"))
        .build()
        .await
        .expect("open corpus")
        .connect()
        .expect("connect corpus")
}

struct Row {
    kind: String,
    file_path: Option<String>,
    start: Option<i64>,
    end: Option<i64>,
}

/// Every open node of `artifact`, keyed by id.
async fn open_nodes(conn: &libsql::Connection, artifact: &str) -> BTreeMap<String, Row> {
    let mut rows = conn
        .query(
            "SELECT node_id, kind, file_path, \
               json_extract(locator_json, '$.start_byte'), json_extract(locator_json, '$.end_byte') \
             FROM nodes WHERE artifact_id = ?1 AND version_end IS NULL",
            [artifact],
        )
        .await
        .expect("open nodes");
    let mut out = BTreeMap::new();
    while let Some(row) = rows.next().await.expect("row") {
        out.insert(
            row.get::<String>(0).expect("id"),
            Row {
                kind: row.get(1).expect("kind"),
                file_path: row.get(2).expect("file_path"),
                start: row.get(3).expect("start"),
                end: row.get(4).expect("end"),
            },
        );
    }
    out
}

/// Ids holding an open content vector, read by `node_id` (never `count(*)`).
async fn embedded(conn: &libsql::Connection, artifact: &str) -> BTreeSet<String> {
    let mut rows = conn
        .query(
            "SELECT node_id FROM node_embeddings \
             WHERE artifact_id = ?1 AND version_end IS NULL AND facet = 'content'",
            [artifact],
        )
        .await
        .expect("embeddings");
    let mut out = BTreeSet::new();
    while let Some(row) = rows.next().await.expect("row") {
        out.insert(row.get::<String>(0).expect("id"));
    }
    out
}

/// Every open edge as `(from, to, family, relation)`.
async fn open_edges(
    conn: &libsql::Connection,
    artifact: &str,
) -> Vec<(String, String, String, String)> {
    let mut rows = conn
        .query(
            "SELECT from_id, to_id, edge_family, relation_kind FROM edges \
             WHERE artifact_id = ?1 AND version_end IS NULL",
            [artifact],
        )
        .await
        .expect("edges");
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.expect("row") {
        out.push((
            row.get(0).expect("from"),
            row.get(1).expect("to"),
            row.get(2).expect("family"),
            row.get(3).expect("relation"),
        ));
    }
    out
}

/// The `_N` pieces `original` split into, in ordinal order; asserts the
/// original id itself is gone.
fn pieces_of(nodes: &BTreeMap<String, Row>, original: &str) -> Vec<String> {
    assert!(
        !nodes.contains_key(original),
        "{original} survived whole; ids = {:?}",
        nodes.keys().collect::<Vec<_>>()
    );
    (0..)
        .map(|n| format!("{original}_{n}"))
        .take_while(|id| nodes.contains_key(id))
        .collect()
}

/// The pieces of `file`'s split unit tile one contiguous byte range, and those
/// bytes are exactly the file's bytes there: no eligible byte was lost.
fn assert_pieces_tile(
    repo: &Utf8Path,
    nodes: &BTreeMap<String, Row>,
    pieces: &[String],
    expect_whole: Option<&str>,
) {
    let file = nodes[&pieces[0]]
        .file_path
        .clone()
        .expect("a piece keeps its file");
    let bytes = std::fs::read(repo.join(&file)).expect("read source");
    let mut cursor = nodes[&pieces[0]].start.expect("piece has a locator");
    let first = cursor;
    for piece in pieces {
        let row = &nodes[piece];
        assert_eq!(row.start, Some(cursor), "{piece} leaves a gap or overlap");
        cursor = row.end.expect("piece has an end");
    }
    let joined = &bytes[usize::try_from(first).unwrap()..usize::try_from(cursor).unwrap()];
    if let Some(whole) = expect_whole {
        assert_eq!(
            std::str::from_utf8(joined).expect("utf8"),
            whole,
            "the pieces of {file} do not rebuild the unit"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn oversized_function_and_paragraph_publish_embedded_pieces_with_live_edges() {
    let world = world(CAP_TOKENS, SPLIT_CHARS);
    let artifact = "github.com/hylla-io/split-oversized";
    ingest(&world, artifact)
        .await
        .expect("fallback `split` with a declared size must publish, never abort");

    let conn = corpus(&world).await;
    let nodes = open_nodes(&conn, artifact).await;
    let wide = pieces_of(&nodes, &format!("{artifact}@main/lib.rs/wide"));
    let notes = pieces_of(&nodes, &format!("{artifact}@main/NOTES.md/notes"));
    assert!(wide.len() > 1, "the long function must land as `_N` pieces");
    assert!(notes.len() > 1, "the long section must land as `_N` pieces");

    let vectors = embedded(&conn, artifact).await;
    for piece in wide.iter().chain(&notes) {
        assert!(
            vectors.contains(piece),
            "piece {piece} ({}) carries no content vector",
            nodes[piece].kind
        );
    }

    let source = rust_source();
    let wide_text = &source[..source.find("\n\npub fn narrow").expect("fixture")];
    assert_pieces_tile(&world.repo, &nodes, &wide, Some(wide_text));
    assert_pieces_tile(&world.repo, &nodes, &notes, Some(&markdown_source()));

    let edges = open_edges(&conn, artifact).await;
    for (from, to, family, relation) in &edges {
        assert!(
            nodes.contains_key(from) && nodes.contains_key(to),
            "edge {from} -[{family}/{relation}]-> {to} names an id no open node carries"
        );
    }
    let narrow = format!("{artifact}@main/lib.rs/narrow");
    let calls: Vec<&String> = edges
        .iter()
        .filter(|(from, _, _, relation)| from == &narrow && relation == "calls")
        .map(|(_, to, _, _)| to)
        .collect();
    assert_eq!(
        calls,
        vec![&wide[0]],
        "the call into the split function lands on its head piece, once"
    );
    for pieces in [&wide, &notes] {
        for piece in pieces {
            assert!(
                edges
                    .iter()
                    .any(|(_, to, family, _)| to == piece && family == "contains"),
                "nothing contains piece {piece}"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_split_size_the_model_cannot_take_fails_loud_before_any_write() {
    let world = world(100, SPLIT_CHARS);
    let artifact = "github.com/hylla-io/split-above-cap";
    let error = ingest(&world, artifact)
        .await
        .expect_err("150 chars can never fit a 100-token cap");
    let chain = format!("{error:#}");
    assert!(
        chain.contains("ingest.split.max_chars") && chain.contains("150") && chain.contains("100"),
        "the refusal names the key and both numbers: {chain}"
    );
    let conn = corpus(&world).await;
    assert!(
        open_nodes(&conn, artifact).await.is_empty(),
        "a refused size wrote graph rows"
    );
}
