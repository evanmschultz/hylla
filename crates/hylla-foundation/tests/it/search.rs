//! Vector search is EXACT by default and never silently under-returns; the
//! approximate index is a declared mode that says so; the keyword index holds
//! no second copy of content.
//!
//! Contract later units must meet, because these tests read it:
//! - `VectorIndex::top_k` with no mode argument is the exact path, returning the
//!   brute-force cosine-distance order over open rows;
//! - hits from the approximate index serialize containing the word
//!   `approximate` (a field name or value);
//! - the keyword index is the FTS5 table `nodes_fts` and no `nodes_fts_content`
//!   shadow table exists.

use crate::support;

use hylla_storage::Storage;
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::rows::open_sql;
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

/// A vector as the corpus stores it: its components' little-endian bytes.
fn stored(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|c| c.to_le_bytes()).collect()
}

/// Cosine distance computed here, so the ranking the search is held to does
/// not come from the code under test.
fn cosine_distance(query: &[f32], stored: &[u8]) -> f64 {
    let (components, rest) = stored.as_chunks::<4>();
    assert!(
        rest.is_empty() && components.len() == query.len(),
        "setup: a stored vector of the query's width"
    );
    let (mut dot, mut query_norm, mut stored_norm) = (0.0_f64, 0.0_f64, 0.0_f64);
    for (q, s) in query.iter().zip(components) {
        let (q, s) = (f64::from(*q), f64::from(f32::from_le_bytes(*s)));
        dot += q * s;
        query_norm += q * q;
        stored_norm += s * s;
    }
    1.0 - dot / (query_norm * stored_norm).sqrt()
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
    let conn = world.raw();
    let rowids: Vec<i64> = conn
        .prepare(&format!(
            "SELECT rowid FROM node_embeddings WHERE {open}",
            open = open_sql("")
        ))
        .expect("setup: prepare the vector row list")
        .query_map((), |row| row.get(0))
        .expect("setup: list vector rows")
        .collect::<Result<_, _>>()
        .expect("setup: vector row");
    assert!(
        rowids.len() > GENERATED_FUNCTIONS,
        "precondition: corpus holds the generated vectors ({} rows)",
        rowids.len()
    );
    {
        let mut spread = conn
            .prepare("UPDATE node_embeddings SET embedding = ?1 WHERE rowid = ?2 RETURNING rowid")
            .expect("setup: prepare the spread");
        for rowid in &rowids {
            let rewritten: Vec<i64> = spread
                .query_map(
                    rusqlite::params![stored(&spread_vector(*rowid as u64, dim)), rowid],
                    |row| row.get(0),
                )
                .expect("setup: spread vector")
                .collect::<Result<_, _>>()
                .expect("setup: rewritten row");
            assert_eq!(rewritten, [*rowid], "setup: one vector row rewritten");
        }
    }

    let query = spread_vector(u64::MAX, dim);
    let k = u32::try_from(rowids.len() - 1).expect("setup: k fits");
    let mut ranked: Vec<(f64, String)> = conn
        .prepare(&format!(
            "SELECT node_id, embedding FROM node_embeddings WHERE {open}",
            open = open_sql("")
        ))
        .expect("setup: prepare the brute-force read")
        .query_map((), |row| {
            Ok((
                cosine_distance(&query, &row.get::<_, Vec<u8>>(1)?),
                row.get::<_, String>(0)?,
            ))
        })
        .expect("setup: brute-force ranking")
        .collect::<Result<_, _>>()
        .expect("setup: exact row");
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let exact: Vec<String> = ranked
        .into_iter()
        .take(k as usize)
        .map(|(_, node_id)| node_id)
        .collect();

    let storage = world.storage().await;
    let index = <SqliteStorage as Storage>::vector(&storage)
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

/// Every vector hit states whether an approximate index produced it, so an
/// approximate answer can never pass for an exact one.
#[tokio::test(flavor = "multi_thread")]
async fn ann_mode_reports_itself_approximate() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let storage = world.storage().await;
    let index = <SqliteStorage as Storage>::vector(&storage)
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
    let ddl: Vec<String> = world
        .raw()
        .prepare(
            "SELECT sql FROM sqlite_master WHERE name = 'nodes_fts' OR name = 'nodes_fts_content'",
        )
        .expect("setup: prepare the fts schema read")
        .query_map((), |row| row.get(0))
        .expect("setup: read fts schema")
        .collect::<Result<_, _>>()
        .expect("setup: schema row");
    assert!(
        !ddl.iter().any(|s| s.contains("nodes_fts_content")),
        "the keyword index stores its own copy of node content: {ddl:#?}"
    );
}
