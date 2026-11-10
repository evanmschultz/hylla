//! `hylla ingest` under fallback `split` turns an over-size unit into `_N`
//! nodes that each carry a vector, instead of aborting — for a long Rust
//! function and a long Markdown paragraph alike — and refuses up front a
//! declared split size the embedding model could never take.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroUsize;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_cli::cmd::ingest::{IngestArgs, IngestMode, run};
use hylla_test_support::fixtures::{FIXTURE_EMBEDDING_DIM, write_rust_crate};

/// Well under a single unsplit unit's token count, so without the split this
/// ingest can only abort.
const CAP_TOKENS: usize = 200;

/// Under [`CAP_TOKENS`] in characters, so every piece fits the model.
const SPLIT_CHARS: usize = 150;

/// `drain`'s STD import is the readiness probe. Without one the probe falls
/// back to a query's own position, which resolves while the workspace is still
/// loading; the call hierarchy then answers EMPTY and `narrow` calls nothing.
fn rust_source() -> String {
    let body: String = (0..40)
        .map(|i| format!("    let value_{i} = {i} * 2 + 1;\n"))
        .collect();
    format!(
        "use std::mem::take;\n\npub fn wide() -> u32 {{\n{body}    value_0\n}}\n\npub fn narrow() -> u32 {{\n    wide()\n}}\n\npub fn drain(values: &mut Vec<u32>) -> Vec<u32> {{\n    take(values)\n}}\n"
    )
}

/// The bytes of `wide` alone: what its pieces must rebuild.
fn wide_text(source: &str) -> &str {
    let start = source.find("pub fn wide").expect("fixture declares `wide`");
    let end = source
        .find("\n\npub fn narrow")
        .expect("fixture declares `narrow`");
    &source[start..end]
}

fn markdown_source() -> String {
    let paragraph: Vec<String> = (0..120).map(|i| format!("word{i}")).collect();
    format!("# Notes\n\n{}\n", paragraph.join(" "))
}

/// The rows an operator stores for this fixture: the corpus, the embedding
/// route at `cap` tokens under `policy`, and the global split size.
fn declaration(
    base_url: &str,
    cap: usize,
    split_chars: usize,
    policy: &str,
    corpus: &Utf8Path,
) -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("storage", serde_json::json!({ "db_path": corpus.as_str() })),
        (
            "models.embed_content",
            serde_json::json!({
                "model": "fixture/text-embedding-fixture",
                "embedding_dim": FIXTURE_EMBEDDING_DIM,
                "max_input_tokens": cap,
                "margin": 0,
                "tokenizer": "cl100k_base",
                "fallback_policy": policy,
            }),
        ),
        (
            "providers.fixture",
            serde_json::json!({
                "base_url": base_url,
                "auth_mode": "none",
                "timeout_ms": 30000,
                "connect_timeout_ms": 5000,
            }),
        ),
        (
            "ingest.split",
            serde_json::json!({ "max_chars": split_chars }),
        ),
    ]
}

struct World {
    _repo: tempfile::TempDir,
    state: tempfile::TempDir,
    repo: Utf8PathBuf,
    /// What the data root's `settings.db` declares, stored before each ingest.
    rows: Vec<(&'static str, serde_json::Value)>,
    /// The global `ingest.split.max_chars` the rows declare.
    split_chars: usize,
}

fn world(cap: usize, split_chars: usize) -> World {
    world_under(cap, split_chars, "split")
}

fn world_under(cap: usize, split_chars: usize, policy: &str) -> World {
    world_writing(cap, split_chars, policy, |repo| {
        write_rust_crate(repo, &rust_source());
        std::fs::write(repo.join("NOTES.md"), markdown_source()).expect("write markdown");
    })
}

fn world_writing(
    cap: usize,
    split_chars: usize,
    policy: &str,
    write: impl FnOnce(&std::path::Path),
) -> World {
    let repo_dir = tempfile::tempdir().expect("repo tempdir");
    write(repo_dir.path());
    let state = tempfile::tempdir().expect("state tempdir");
    let base_url = format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(FIXTURE_EMBEDDING_DIM)
    );
    let corpus = Utf8PathBuf::from_path_buf(state.path().join("corpus.sqlite3")).expect("utf8");
    let rows = declaration(&base_url, cap, split_chars, policy, &corpus);
    let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8");
    World {
        _repo: repo_dir,
        state,
        repo,
        rows,
        split_chars,
    }
}

/// The data root's own `settings.db`.
async fn settings(world: &World) -> hylla_settings::SettingsDb {
    hylla_settings::SettingsDb::open(
        &Utf8PathBuf::from_path_buf(world.state.path().join("settings.db")).expect("utf8"),
    )
    .await
    .expect("open settings.db")
}

/// The environment an ingest of `world` reads: its data root and nothing else.
fn env_of(world: &World) -> hylla_cli::cmd::common::HostEnv {
    hylla_cli::cmd::common::HostEnv::with_data_dir(
        &Utf8PathBuf::from_path_buf(world.state.path().to_path_buf()).expect("utf8"),
    )
}

async fn ingest(world: &World, artifact: &str) -> anyhow::Result<()> {
    ingest_declaring(world, artifact, IngestMode::Embeddings, None).await
}

/// Declares the size this ingest splits at on the `code` type, as a user
/// would, so the type and the ingest name one size (DL-395 item 3).
async fn declare_code_split(world: &World, chars: usize) {
    let db = settings(world).await;
    for (key, row) in &world.rows {
        db.setting_set(key, row)
            .await
            .expect("store the declaration");
    }
    db.seed_default_artifact_types()
        .await
        .expect("the shipped types");
    let code = hylla_settings::ProfileName::parse("code").expect("type");
    let row = db.artifact_type_get(&code).await.expect("code");
    db.artifact_type_update(
        &code,
        &row.description,
        &row.covers,
        hylla_model::TypeSplit {
            splitter: hylla_model::Splitter::Lines,
            max_chars: NonZeroUsize::new(chars).expect("positive"),
        },
    )
    .await
    .expect("declare the split");
}

async fn ingest_declaring(
    world: &World,
    artifact: &str,
    mode: IngestMode,
    split_max_chars: Option<usize>,
) -> anyhow::Result<()> {
    declare_code_split(world, split_max_chars.unwrap_or(world.split_chars)).await;
    run(
        &env_of(world),
        IngestArgs {
            repo: world.repo.clone(),
            mode,
            artifact_id: artifact.to_owned(),
            branch: "main".to_owned(),
            release_version: None,
            release_label: None,
            allow_dirty: false,
            doi: None,
            split_max_chars: split_max_chars
                .map(|c| NonZeroUsize::new(c).expect("a positive per-ingest size")),
            artifact_type: "code".to_owned(),
            prompt_profile: "default".to_owned(),
            ignore: Vec::new(),
            request_trace_path: None,
            request_trace_capacity: None,
            plain_text: false,
        },
    )
    .await
    .map(|_| ())
}

fn corpus(world: &World) -> rusqlite::Connection {
    rusqlite::Connection::open(world.state.path().join("corpus.sqlite3")).expect("open corpus")
}

struct Row {
    kind: String,
    file_path: Option<String>,
    start: Option<i64>,
    end: Option<i64>,
    start_line: Option<i64>,
    start_col: Option<i64>,
    end_line: Option<i64>,
    end_col: Option<i64>,
    content: Option<String>,
}

/// Every open node of `artifact`, keyed by id.
fn open_nodes(conn: &rusqlite::Connection, artifact: &str) -> BTreeMap<String, Row> {
    conn.prepare(
        "SELECT n.node_id, n.kind, json_extract(l.locator_json, '$.file_path'), \
           json_extract(l.locator_json, '$.start_byte'), json_extract(l.locator_json, '$.end_byte'), \
           json_extract(l.locator_json, '$.start_line'), json_extract(l.locator_json, '$.start_col'), \
           json_extract(l.locator_json, '$.end_line'), json_extract(l.locator_json, '$.end_col'), \
           n.content, count(l.uuid) OVER (PARTITION BY n.uuid) \
         FROM nodes n LEFT JOIN node_locators l \
           ON l.scope_kind = n.scope_kind AND l.artifact_id = n.artifact_id \
           AND l.branch = n.branch AND l.node_id = n.node_id \
           AND l.generation_start = n.version_start AND l.generation_uuid = n.uuid \
           AND l.version_end IS NULL \
         WHERE n.scope_kind = 'artifact' AND n.artifact_id = ?1 \
           AND n.branch = 'main' AND n.version_end IS NULL",
    )
    .expect("prepare open nodes")
    .query_map([artifact], |row| {
        assert_eq!(
            row.get::<_, i64>(10)?,
            1,
            "every open node must have exactly one open locator"
        );
        Ok((
            row.get::<_, String>(0)?,
            Row {
                kind: row.get(1)?,
                file_path: row.get(2)?,
                start: row.get(3)?,
                end: row.get(4)?,
                start_line: row.get(5)?,
                start_col: row.get(6)?,
                end_line: row.get(7)?,
                end_col: row.get(8)?,
                content: row.get(9)?,
            },
        ))
    })
    .expect("open nodes")
    .collect::<Result<_, _>>()
    .expect("row")
}

#[tokio::test]
async fn open_node_oracle_refuses_missing_or_closed_locator() {
    let dir = tempfile::tempdir().expect("scratch");
    let path = dir.path().join("corpus.sqlite3");
    let storage = hylla_storage_sqlite::SqliteStorage::open_local(&path)
        .await
        .expect("open");
    storage.ensure_schema().await.expect("schema");
    drop(storage);
    let conn = rusqlite::Connection::open(path).expect("connection");
    conn.execute_batch(
        "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start)
         VALUES ('artifact', 'oracle', 'main', 'oracle@main/n', 'code.function_item', 'n', 1000000);",
    ).expect("node and locator");
    assert_eq!(open_nodes(&conn, "oracle").len(), 1);
    conn.execute_batch("UPDATE node_locators SET version_end=2000000")
        .expect("premature locator close");
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            open_nodes(&conn, "oracle")
        }))
        .is_err(),
        "a closed locator must not hide an open node"
    );
    conn.execute_batch("DELETE FROM node_locators")
        .expect("missing locator");
    assert!(
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            open_nodes(&conn, "oracle")
        }))
        .is_err(),
        "a missing locator must not hide an open node"
    );
}

/// Ids holding an open content vector.
fn embedded(conn: &rusqlite::Connection, artifact: &str) -> BTreeSet<String> {
    conn.prepare(
        "SELECT node_id FROM node_embeddings \
         WHERE artifact_id = ?1 AND version_end IS NULL AND facet = 'content'",
    )
    .expect("prepare embeddings")
    .query_map([artifact], |row| row.get(0))
    .expect("embeddings")
    .collect::<Result<_, _>>()
    .expect("row")
}

/// Every open edge as `(from, to, family, relation)`.
fn open_edges(
    conn: &rusqlite::Connection,
    artifact: &str,
) -> Vec<(String, String, String, String)> {
    conn.prepare(
        "SELECT from_id, to_id, edge_family, relation_kind FROM edges \
         WHERE artifact_id = ?1 AND version_end IS NULL",
    )
    .expect("prepare edges")
    .query_map([artifact], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
    })
    .expect("edges")
    .collect::<Result<_, _>>()
    .expect("row")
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

    let conn = corpus(&world);
    let nodes = open_nodes(&conn, artifact);
    let wide = pieces_of(&nodes, &format!("{artifact}@main/lib.rs/wide"));
    let notes = pieces_of(&nodes, &format!("{artifact}@main/NOTES.md/notes"));
    assert!(wide.len() > 1, "the long function must land as `_N` pieces");
    assert!(notes.len() > 1, "the long section must land as `_N` pieces");

    let vectors = embedded(&conn, artifact);
    for piece in wide.iter().chain(&notes) {
        assert!(
            vectors.contains(piece),
            "piece {piece} ({}) carries no content vector",
            nodes[piece].kind
        );
    }

    let source = rust_source();
    assert_pieces_tile(&world.repo, &nodes, &wide, Some(wide_text(&source)));
    assert_pieces_tile(&world.repo, &nodes, &notes, Some(&markdown_source()));

    let edges = open_edges(&conn, artifact);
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

/// The longest piece of `original`, in bytes — the fixture is ASCII, so this is
/// its character length too.
fn widest_piece(nodes: &BTreeMap<String, Row>, pieces: &[String]) -> i64 {
    pieces
        .iter()
        .map(|piece| {
            let row = &nodes[piece];
            row.end.expect("piece has an end") - row.start.expect("piece has a start")
        })
        .max()
        .expect("a split unit has pieces")
}

/// SPEC DES-120: the `_N` enumeration is scoped to the ONE parent unit being
/// split, so inserting a sibling ABOVE it renumbers nothing. A document-wide
/// counter would fail here, which is the point.
///
/// Both halves are read from the rows: that the ids held, and that the bytes
/// genuinely moved — an insert that shifted nothing would make the first half
/// vacuous.
#[tokio::test(flavor = "multi_thread")]
async fn chunk_ids_stable_under_sibling_insert() {
    let world = world(CAP_TOKENS, SPLIT_CHARS);
    let artifact = "github.com/hylla-io/split-sibling-insert";
    let unit = format!("{artifact}@main/lib.rs/wide");
    ingest(&world, artifact).await.expect("first ingest");

    let before_nodes = open_nodes(&corpus(&world), artifact);
    let before = pieces_of(&before_nodes, &unit);
    assert!(
        !before.is_empty(),
        "the unit must enumerate from `_0`; ids = {:?}",
        before_nodes.keys().collect::<Vec<_>>()
    );
    let before_start = before_nodes[&before[0]].start.expect("piece has a start");

    std::fs::write(
        world.repo.join("lib.rs"),
        format!(
            "pub fn inserted() -> u32 {{\n    7\n}}\n\n{}",
            rust_source()
        ),
    )
    .expect("insert a sibling above the split unit");
    ingest(&world, artifact).await.expect("re-ingest");

    let after_nodes = open_nodes(&corpus(&world), artifact);
    let after = pieces_of(&after_nodes, &unit);
    assert_eq!(
        before, after,
        "a sibling insert renumbered another unit's pieces"
    );
    assert!(
        after_nodes.contains_key(&format!("{artifact}@main/lib.rs/inserted")),
        "the sibling never landed, so nothing was actually inserted"
    );
    assert_ne!(
        after_nodes[&after[0]].start.expect("piece has a start"),
        before_start,
        "the insert shifted no bytes, so stable ids prove nothing here"
    );
}

/// DL-319's "per ingest" half: THIS call's size decides the pieces, and the
/// global declaration does not. Read from the rows, never from the report —
/// the piece widths are what prove which number the walk actually used.
#[tokio::test(flavor = "multi_thread")]
async fn a_per_ingest_size_decides_the_pieces_and_the_global_declaration_does_not() {
    const GLOBAL: usize = 190;
    const PER_INGEST: usize = 60;
    let world = world(CAP_TOKENS, GLOBAL);
    let artifact = "github.com/hylla-io/split-per-ingest";
    ingest_declaring(&world, artifact, IngestMode::Embeddings, Some(PER_INGEST))
        .await
        .expect("a per-ingest size must publish");

    let conn = corpus(&world);
    let nodes = open_nodes(&conn, artifact);
    let wide = pieces_of(&nodes, &format!("{artifact}@main/lib.rs/wide"));
    let notes = pieces_of(&nodes, &format!("{artifact}@main/NOTES.md/notes"));

    let widest = widest_piece(&nodes, &wide).max(widest_piece(&nodes, &notes));
    assert!(
        widest <= i64::try_from(PER_INGEST).expect("fits"),
        "the walk split at the GLOBAL {GLOBAL}, not the per-ingest {PER_INGEST}: widest piece is \
         {widest} bytes"
    );

    let vectors = embedded(&conn, artifact);
    for piece in wide.iter().chain(&notes) {
        assert!(vectors.contains(piece), "piece {piece} carries no vector");
    }
    let source = rust_source();
    assert_pieces_tile(&world.repo, &nodes, &wide, Some(wide_text(&source)));
    assert_pieces_tile(&world.repo, &nodes, &notes, Some(&markdown_source()));
}

/// The per-ingest size goes through the SAME cap check as the global one, so a
/// size no piece could ever be embedded at refuses before any write rather than
/// reaching the walk and aborting there.
#[tokio::test(flavor = "multi_thread")]
async fn a_per_ingest_size_above_the_model_cap_fails_loud_before_any_write() {
    let world = world(CAP_TOKENS, SPLIT_CHARS);
    let artifact = "github.com/hylla-io/split-per-ingest-above-cap";
    let error = ingest_declaring(&world, artifact, IngestMode::Embeddings, Some(500))
        .await
        .expect_err("500 chars can never fit a 200-token cap");
    let chain = format!("{error:#}");
    assert!(
        chain.contains("500") && chain.contains("200"),
        "the refusal names both numbers: {chain}"
    );
    let conn = corpus(&world);
    assert!(
        open_nodes(&conn, artifact).is_empty(),
        "a refused per-ingest size wrote graph rows"
    );
}

/// A per-ingest size a run cannot apply is REFUSED, never dropped: structural
/// writes no embeddings, so no unit is an embedding unit to split.
#[tokio::test(flavor = "multi_thread")]
async fn a_per_ingest_size_is_refused_when_the_run_writes_no_embeddings() {
    let world = world(CAP_TOKENS, SPLIT_CHARS);
    let artifact = "github.com/hylla-io/split-per-ingest-structural";
    let error = ingest_declaring(&world, artifact, IngestMode::Structural, Some(60))
        .await
        .expect_err("a structural run has nowhere to apply a split size");
    let chain = format!("{error:#}");
    assert!(
        chain.contains("--split-max-chars") && chain.contains("embeddings"),
        "the refusal names the flag and why it cannot apply: {chain}"
    );
    // Refused beside the mode it contradicts, so the corpus is not even opened
    // — a stronger zero-mutation claim than an empty `nodes` table.
    assert!(
        !world.state.path().join("corpus.sqlite3").exists(),
        "a refused per-ingest size opened the corpus"
    );
}

/// `reject` is the operator asking for refusal of an over-cap unit. A per-call
/// size must not quietly convert that policy into a split.
#[tokio::test(flavor = "multi_thread")]
async fn a_per_ingest_size_is_refused_under_the_reject_fallback() {
    let world = world_under(CAP_TOKENS, SPLIT_CHARS, "reject");
    let artifact = "github.com/hylla-io/split-per-ingest-reject";
    let error = ingest_declaring(&world, artifact, IngestMode::Embeddings, Some(60))
        .await
        .expect_err("a per-call size cannot override the declared reject policy");
    let chain = format!("{error:#}");
    assert!(
        chain.contains("--split-max-chars") && chain.contains("fallback_policy"),
        "the refusal names the flag and the policy that refuses it: {chain}"
    );
    let conn = corpus(&world);
    assert!(
        open_nodes(&conn, artifact).is_empty(),
        "a refused per-ingest size wrote graph rows"
    );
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
    let conn = corpus(&world);
    assert!(
        open_nodes(&conn, artifact).is_empty(),
        "a refused size wrote graph rows"
    );
}

const NESTED_SPLIT_CHARS: usize = 90;

/// Every shape a split unit meets a language server in, in one file: the unit
/// calls ITSELF from a later piece, its name occurs in a comment and as a
/// method on another type, a nested unit straddles its piece boundaries and
/// splits in turn, and one callee lives in another file.
const RECURSIVE_LIB: &str = r#"mod helpers;

pub struct Gadget;

impl Gadget {
    pub fn wide(&self) -> u32 {
        7
    }
}

/// Recurses, names itself in prose, and reaches another file.
pub fn wide(depth: u32) -> u32 {
    fn inner(seed: u32) -> u32 {
        let first = seed + 1;
        let second = first + 2;
        let third = second + 3;
        let fourth = third + 4;
        first + second + third + fourth
    }
    let mut total = inner(depth);
    total += helpers::assist(total);
    let gadget = Gadget;
    // wide reaches the wide method just below
    total += gadget.wide();
    if depth > 0 {
        total += wide(depth - 1);
    }
    total
}
"#;

/// `drain`'s STD import is the readiness probe: `helpers.rs` sorts before
/// `lib.rs`, so this is the first import use the plan finds. Without one the
/// probe falls back to a query's own position, which resolves while the
/// workspace is still loading; the call hierarchy then answers EMPTY and the
/// cross-file calls below read as "calls nothing".
const RECURSIVE_HELPERS: &str = "use std::mem::take;\n\n\
     pub fn assist(value: u32) -> u32 {\n    value + 1\n}\n\n\
     pub fn drain(values: &mut Vec<u32>) -> Vec<u32> {\n    take(values)\n}\n";

fn nested_world() -> World {
    world_writing(CAP_TOKENS, NESTED_SPLIT_CHARS, "split", |repo| {
        write_rust_crate(repo, RECURSIVE_LIB);
        std::fs::write(repo.join("helpers.rs"), RECURSIVE_HELPERS).expect("write helpers.rs");
    })
}

/// One open edge with its `contains` span: `(from, to, relation, ordinal,
/// span start, span end)`.
type Span = (
    String,
    String,
    String,
    Option<i64>,
    Option<i64>,
    Option<i64>,
);

/// Every open edge with its `contains` span.
fn open_spans(conn: &rusqlite::Connection, artifact: &str) -> Vec<Span> {
    conn.prepare(
        "SELECT from_id, to_id, relation_kind, span_ordinal, span_start, span_end FROM edges \
         WHERE artifact_id = ?1 AND version_end IS NULL",
    )
    .expect("prepare edges")
    .query_map([artifact], |row| {
        Ok((
            row.get(0)?,
            row.get(1)?,
            row.get(2)?,
            row.get(3)?,
            row.get(4)?,
            row.get(5)?,
        ))
    })
    .expect("edges")
    .collect::<Result<_, _>>()
    .expect("row")
}

/// The piece of `pieces` whose bytes hold `byte`.
fn piece_at(nodes: &BTreeMap<String, Row>, pieces: &[String], byte: i64) -> String {
    pieces
        .iter()
        .find(|piece| {
            let row = &nodes[*piece];
            row.start.is_some_and(|s| s <= byte) && row.end.is_some_and(|e| byte < e)
        })
        .unwrap_or_else(|| panic!("no piece of {pieces:?} holds byte {byte}"))
        .clone()
}

/// Line and column of `byte`, counted from the file's own bytes.
fn line_col(text: &str, byte: i64) -> (i64, i64) {
    let before = &text[..usize::try_from(byte).expect("offset fits")];
    let line = 1 + i64::try_from(before.matches('\n').count()).expect("lines fit");
    let col = i64::try_from(
        before
            .rfind('\n')
            .map_or(before.len(), |nl| before.len() - nl - 1),
    )
    .expect("columns fit");
    (line, col)
}

/// Every `calls` edge out of a split unit, and no other: a later piece calling
/// its own HEAD is a real dependency, and without it that piece depends on
/// nothing, computes dependency level 0 and is never re-summarised when the
/// head changes (DL-348 items 2, 3).
///
/// The same name also sits in a comment and on another type's method — both
/// SAME-FILE declarations, whose own call sites this file can place. So the
/// SET catches a missing or MIS-ATTRIBUTED edge and cannot catch a fabricated
/// one: fabrication needs a homonym in ANOTHER file, and is proven by
/// `hylla-ingest`'s `a_piece_naming_a_symbol_it_does_not_declare_builds_no_call_edge`.
#[tokio::test(flavor = "multi_thread")]
async fn a_split_unit_calling_itself_lands_a_calls_edge_on_its_own_head() {
    let world = nested_world();
    let artifact = "github.com/hylla-io/split-recursion";
    ingest(&world, artifact).await.expect("ingest");

    let conn = corpus(&world);
    let nodes = open_nodes(&conn, artifact);
    let edges = open_edges(&conn, artifact);
    let wide = pieces_of(&nodes, &format!("{artifact}@main/lib.rs/wide"));
    let inner = pieces_of(&nodes, &format!("{artifact}@main/lib.rs/wide/inner"));
    assert!(wide.len() > 1 && inner.len() > 1, "both units must split");

    let source = std::fs::read_to_string(world.repo.join("lib.rs")).expect("fixture bytes");
    let at = |needle: &str| {
        i64::try_from(
            source
                .find(needle)
                .unwrap_or_else(|| panic!("fixture holds {needle}")),
        )
        .expect("offset fits")
    };
    let recursion = piece_at(&nodes, &wide, at("wide(depth - 1)"));
    assert_ne!(
        recursion, wide[0],
        "the recursive call sits in the head piece, so nothing here is a \
         cross-piece dependency"
    );

    let mut calls: Vec<(String, String)> = edges
        .iter()
        .filter(|(from, _, _, relation)| relation == "calls" && wide.contains(from))
        .map(|(from, to, _, _)| (from.clone(), to.clone()))
        .collect();
    calls.sort();
    let mut expected = vec![
        (recursion.clone(), wide[0].clone()),
        (
            piece_at(&nodes, &wide, at("inner(depth)")),
            inner[0].clone(),
        ),
        (
            piece_at(&nodes, &wide, at("assist(total)")),
            format!("{artifact}@main/helpers.rs/assist"),
        ),
        (
            piece_at(&nodes, &wide, at("wide();")),
            format!("{artifact}@main/lib.rs/Gadget-2/wide"),
        ),
    ];
    expected.sort();
    assert_eq!(
        calls, expected,
        "the calls out of the split unit's pieces are not the ones its bytes make"
    );
    assert!(
        !edges.iter().any(|(from, to, _, _)| from == to),
        "a unit calling itself from its own piece is not a dependency on itself"
    );
}

/// A split unit's children are redistributed across its pieces, so every child
/// must OPEN inside the parent it now hangs from. Placed once for the whole
/// fan, a child's later pieces land on a parent whose bytes end before they
/// begin.
///
/// **Opens inside, not lies inside.** A child wider than the declared size is
/// still crossed by a piece boundary, so its span can run past the parent's
/// end. The parent is not cut clear of such a child, because that makes a piece
/// as over-size as the child and the ingest aborts over cap; nor on the child's
/// own cuts, because byte-identical parent and child pieces leave the LSP pass
/// no way to tell which one holds a site.
#[tokio::test(flavor = "multi_thread")]
async fn every_contains_span_opens_inside_the_parent_it_hangs_from() {
    let world = nested_world();
    let artifact = "github.com/hylla-io/split-spans";
    ingest(&world, artifact).await.expect("ingest");

    let conn = corpus(&world);
    let nodes = open_nodes(&conn, artifact);
    let spans = open_spans(&conn, artifact);
    let wide = pieces_of(&nodes, &format!("{artifact}@main/lib.rs/wide"));
    let inner = pieces_of(&nodes, &format!("{artifact}@main/lib.rs/wide/inner"));
    assert!(
        wide.len() > 1 && inner.len() > 1,
        "precondition: both sides of a contains edge split, which is what fans \
         several children onto several parents"
    );

    let mut spanned = 0;
    for (from, to, _, _, start, end) in &spans {
        let (Some(start), Some(end)) = (start, end) else {
            continue;
        };
        let parent = &nodes[from];
        let (Some(open), Some(close)) = (parent.start, parent.end) else {
            continue;
        };
        spanned += 1;
        assert!(
            open <= *start && *start < close,
            "{to} spans {start}..{end}, opening outside its parent {from}'s {open}..{close}"
        );
    }
    assert!(spanned > 0, "no spanned contains edge was checked");
    assert!(
        inner
            .iter()
            .filter_map(|piece| spans.iter().find(|(_, to, ..)| to == piece))
            .map(|(from, ..)| from)
            .collect::<BTreeSet<_>>()
            .len()
            > 1,
        "every piece of the nested unit hangs from one parent piece"
    );
    // DL-348 item 7 read off the rows: the children hold these bytes, so no
    // piece keeps a second copy of them.
    for piece in &wide {
        assert_eq!(
            nodes[piece].content, None,
            "{piece} stores bytes its children already carry"
        );
    }
}

/// A locator points at a PLACE. Left as the original's, everything that opens a
/// node at its locator lands somewhere else.
#[tokio::test(flavor = "multi_thread")]
async fn each_piece_opens_and_closes_where_its_own_bytes_do() {
    let world = nested_world();
    let artifact = "github.com/hylla-io/split-locators";
    ingest(&world, artifact).await.expect("ingest");

    let conn = corpus(&world);
    let nodes = open_nodes(&conn, artifact);
    let source = std::fs::read_to_string(world.repo.join("lib.rs")).expect("fixture bytes");
    let wide = pieces_of(&nodes, &format!("{artifact}@main/lib.rs/wide"));
    assert!(wide.len() > 1, "the unit must split");
    assert!(
        wide.iter()
            .map(|piece| nodes[piece].start_line)
            .collect::<BTreeSet<_>>()
            .len()
            > 1,
        "every piece kept the original's start line"
    );
    for piece in &wide {
        let row = &nodes[piece];
        assert_eq!(
            (
                row.start_line.expect("piece has a start line"),
                row.start_col.expect("piece has a start column")
            ),
            line_col(&source, row.start.expect("piece has a start byte")),
            "{piece} opens at the wrong place"
        );
        assert_eq!(
            (
                row.end_line.expect("piece has an end line"),
                row.end_col.expect("piece has an end column")
            ),
            line_col(&source, row.end.expect("piece has an end byte")),
            "{piece} closes at the wrong place"
        );
    }
}
