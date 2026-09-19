//! Vector search is EXACT by default and never silently under-returns; the
//! approximate index is a declared mode that says so; the keyword index holds
//! no second copy of content (DL-348 item 8, DL-345 (6)).
//!
//! Contract later units must meet, because these tests read it:
//! - `VectorIndex::top_k` with no mode argument is the exact path, returning the
//!   brute-force `vector_distance_cos` order over open rows;
//! - hits from the approximate index serialize containing the word
//!   `approximate` (a field name or value);
//! - the keyword index is the FTS5 table `nodes_fts` and no `nodes_fts_content`
//!   shadow table exists.

mod support;

use hylla_storage::Storage;
use hylla_storage_libsql::LibsqlStorage;
use support::*;

/// Functions added only for the search test, so the corpus holds more vectors
/// than any default approximate candidate list.
const GENERATED_FUNCTIONS: usize = 300;

/// Deterministic, well-spread 8-dimensional vectors (a fixed LCG).
fn spread_vector(seed: u64, dim: usize) -> Vec<f32> {
    let mut state = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (0..dim)
        .map(|_| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 33) as f32 / (1u64 << 31) as f32) - 0.5
        })
        .collect()
}

fn literal(v: &[f32]) -> String {
    format!(
        "[{}]",
        v.iter().map(f32::to_string).collect::<Vec<_>>().join(",")
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn exact_vector_search_returns_true_top_k_beyond_search_l() {
    let mut files = fixture_files();
    let generated: String = (0..GENERATED_FUNCTIONS)
        .map(|i| format!("def generated_{i}(x):\n    return x + {i}\n\n\n"))
        .collect();
    files.insert("python/pkg/generated.py".to_owned(), generated.into_bytes());
    let world = Foundation::with_files(files);
    world.ingest_ok().await;

    let dim = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM;
    let conn = world.raw().await;
    let mut rows = conn
        .query(
            "SELECT rowid FROM node_embeddings WHERE version_end IS NULL",
            (),
        )
        .await
        .expect("setup: list vector rows");
    let mut rowids = Vec::new();
    while let Some(row) = rows.next().await.expect("setup: vector row") {
        rowids.push(row.get::<i64>(0).expect("setup: rowid"));
    }
    assert!(
        rowids.len() > GENERATED_FUNCTIONS,
        "precondition: corpus holds the generated vectors ({} rows)",
        rowids.len()
    );
    for rowid in &rowids {
        conn.execute(
            "UPDATE node_embeddings SET embedding = vector(?1) WHERE rowid = ?2",
            libsql::params![literal(&spread_vector(*rowid as u64, dim)), *rowid],
        )
        .await
        .expect("setup: spread vector");
    }

    let query = spread_vector(u64::MAX, dim);
    let k = u32::try_from(rowids.len() - 1).expect("setup: k fits");
    let mut exact_rows = conn
        .query(
            "SELECT node_id FROM node_embeddings WHERE version_end IS NULL \
             ORDER BY vector_distance_cos(embedding, vector(?1)) ASC LIMIT ?2",
            libsql::params![literal(&query), i64::from(k)],
        )
        .await
        .expect("setup: brute-force ranking");
    let mut exact = Vec::new();
    while let Some(row) = exact_rows.next().await.expect("setup: exact row") {
        exact.push(row.get::<String>(0).expect("setup: node id"));
    }

    let storage = world.storage().await;
    let index = <LibsqlStorage as Storage>::vector(&storage)
        .expect("precondition: corpus exposes vector capability");
    let hits = index
        .top_k(&query, nonzero(k), Some(&scope()))
        .await
        .expect("setup: top_k");
    let returned: Vec<String> = hits.iter().map(|h| h.id.to_string()).collect();
    let first_divergence = exact.iter().zip(&returned).position(|(a, b)| a != b);
    assert!(
        returned == exact,
        "default vector search is not exact: k={k}, brute force returned {}, search returned {}, \
         first rank divergence at {first_divergence:?}",
        exact.len(),
        returned.len()
    );
}

/// The shipped vector path is `vector_top_k`, an approximate index; its
/// results must say they are approximate.
#[tokio::test(flavor = "multi_thread")]
async fn ann_mode_reports_itself_approximate() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let storage = world.storage().await;
    let index = <LibsqlStorage as Storage>::vector(&storage)
        .expect("precondition: corpus exposes vector capability");
    let query = vec![0.5_f32; hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM];
    let hits = index
        .top_k(&query, nonzero(5), Some(&scope()))
        .await
        .expect("setup: top_k");
    assert!(
        !hits.is_empty(),
        "precondition: vector search returned hits"
    );
    let json = serde_json::to_string(&hits).expect("setup: hits serialize");
    assert!(
        json.contains("approximate"),
        "approximate-index results carry no statement that they are approximate: {json}"
    );
}

/// FTS5 over `nodes` with external content: the index keeps terms, never a
/// second copy of the text (`nodes_fts_content` exists only for a
/// self-contained FTS5 table).
#[tokio::test(flavor = "multi_thread")]
async fn keyword_index_holds_no_second_copy() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let conn = world.raw().await;
    let mut rows = conn
        .query(
            "SELECT sql FROM sqlite_master WHERE name = 'nodes_fts' OR name = 'nodes_fts_content'",
            (),
        )
        .await
        .expect("setup: read fts schema");
    let mut ddl = Vec::new();
    while let Some(row) = rows.next().await.expect("setup: schema row") {
        ddl.push(row.get::<String>(0).expect("setup: ddl"));
    }
    assert!(
        !ddl.iter().any(|s| s.contains("nodes_fts_content")),
        "the keyword index stores its own copy of node content: {ddl:#?}"
    );
}
