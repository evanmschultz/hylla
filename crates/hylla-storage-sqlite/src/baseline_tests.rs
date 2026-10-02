//! The answers recorded on the committed legacy corpora reproduce on this
//! adapter: exact vector search returns the same ids in the same order at the
//! same distances, and full-text search returns the same rows at the same
//! scores.
//!
//! The corpora were written by the engine this adapter replaced, with real
//! `openai/text-embedding-3-small` vectors, and `baseline.json` holds what
//! that engine answered. Each test works on a scratch copy and never opens a
//! committed file.
//!
//! The copy's first operation migrates it ([`crate::legacy_corpus`]), so every
//! answer below is given by a migrated corpus: the stored bytes came across
//! unchanged, and each distance is computed from the vectors the recorded
//! answers were computed from.

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};

use hylla_model::{ArtifactRef, Scope, SearchQuery};
use hylla_storage::{Storage, VectorIndex};
use rusqlite::Connection;
use serde_json::Value as Json;

use crate::SqliteStorage;
use crate::distance::COS_DISTANCE_FN;

/// The recorded embedding model's width.
const DIM: u32 = 1536;
/// More than every stored vector, as the recording used.
const TOP_K: u32 = 64;
/// How far a distance or a similarity may sit from its recorded value. The
/// recorded distances sit within `6e-8` of a single-precision sum over these
/// vectors and within `7.3e-7` of this adapter's double-precision one, so
/// this is the smallest round bound the more exact sum meets.
const VECTOR_TOLERANCE: f64 = 1e-6;
/// Vectors each corpus holds: fifteen open, two closed by a revision.
const STORED_VECTORS: i64 = 17;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../hylla-test-support/fixtures/legacy")
}

fn baseline() -> Json {
    let text = std::fs::read_to_string(fixtures().join("baseline.json")).expect("baseline.json");
    serde_json::from_str(&text).expect("baseline JSON")
}

fn scope() -> Scope {
    Scope::Artifact(
        ArtifactRef::new("github.com/hylla-fixture/legacy-inventory", "main").expect("artifact"),
    )
}

fn text(value: &Json) -> &str {
    value
        .as_str()
        .unwrap_or_else(|| panic!("not text: {value}"))
}

/// A recorded score. The baseline writes floats as text so they read back to
/// the bits that were written.
fn number(value: &Json) -> f64 {
    text(value)
        .parse()
        .unwrap_or_else(|_| panic!("not a number: {value}"))
}

fn list(value: &Json) -> &[Json] {
    value
        .as_array()
        .unwrap_or_else(|| panic!("not a list: {value}"))
}

fn f32_from_le_hex(hex: &str) -> Vec<f32> {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"))
        .collect();
    let (floats, rest) = bytes.as_chunks::<4>();
    assert!(rest.is_empty(), "whole floats");
    floats.iter().map(|c| f32::from_le_bytes(*c)).collect()
}

/// A scratch copy of one committed corpus, opened by this adapter and
/// migrated by the schema call that is its first operation.
///
/// `indexed` is whether the committed file carries the replaced engine's
/// vector index, read from the schema table alone: stock SQLite misreads a
/// table while an index it cannot evaluate covers it.
async fn open_copy(corpus: &str, indexed: bool) -> (tempfile::TempDir, SqliteStorage) {
    let scratch = tempfile::tempdir().expect("tempdir");
    let path = scratch.path().join("hylla.db");
    std::fs::copy(fixtures().join(corpus).join("hylla.db"), &path).expect("copy the corpus");

    {
        let raw = Connection::open(&path).expect("raw connection");
        let indexes: Vec<String> = raw
            .prepare(
                "SELECT name FROM sqlite_master
                  WHERE type = 'index' AND tbl_name = 'node_embeddings' AND sql IS NOT NULL",
            )
            .expect("prepare")
            .query_map((), |row| row.get(0))
            .expect("declared indexes")
            .collect::<Result<_, _>>()
            .expect("index names");
        assert_eq!(
            indexes.len(),
            usize::from(indexed),
            "{corpus}: the committed corpus is not the shape this test was written for: \
             {indexes:?}"
        );
    }

    let storage = SqliteStorage::open_local(&path).await.expect("open");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIM).expect("dim"))
        .expect("configure dim");
    storage.ensure_schema().await.expect("ensure_schema");
    (scratch, storage)
}

/// Every stored vector's identity and size, in the baseline's order.
async fn stored_vectors(storage: &SqliteStorage) -> Vec<(String, String, i64, Option<i64>, i64)> {
    let mut rows = storage
        .conn
        .query(
            "SELECT node_id, facet, version_start, version_end, length(embedding)
               FROM node_embeddings ORDER BY node_id, facet, version_start",
            (),
        )
        .await
        .expect("stored vectors");
    let mut out = Vec::new();
    while let Some(row) = rows.next().await.expect("row") {
        out.push((
            row.get(0).expect("node_id"),
            row.get(1).expect("facet"),
            row.get(2).expect("version_start"),
            row.get(3).expect("version_end"),
            row.get(4).expect("bytes"),
        ));
    }
    out
}

/// Asserts the corpus answers every recorded question as recorded.
async fn assert_answers_as_recorded(corpus: &str, indexed: bool) {
    let baseline = baseline();
    let recorded = &baseline["corpora"][corpus];
    let (_scratch, storage) = open_copy(corpus, indexed).await;
    let scope = scope();

    // The vectors searched are the recorded ones: same identities, same
    // windows, same sizes.
    let wanted: Vec<_> = list(&recorded["stored_vectors"])
        .iter()
        .map(|v| {
            (
                text(&v["node_id"]).to_owned(),
                text(&v["facet"]).to_owned(),
                v["version_start"].as_i64().expect("version_start"),
                v["version_end"].as_i64(),
                v["bytes"].as_i64().expect("bytes"),
            )
        })
        .collect();
    assert_eq!(stored_vectors(&storage).await, wanted, "{corpus}");
    let mut rows = storage
        .conn
        .query("SELECT count(node_id) FROM node_embeddings", ())
        .await
        .expect("count");
    let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
    assert_eq!(count, STORED_VECTORS, "{corpus}");

    let mut worst_distance = 0.0_f64;
    let exact = list(&recorded["exact"]);
    assert_eq!(exact.len(), 5, "{corpus}: five recorded questions");
    for question in exact {
        let asked = text(&question["text"]);
        let vector = f32_from_le_hex(text(&question["vector_f32_le_hex"]));
        assert_eq!(vector.len(), DIM as usize, "{asked}");

        let hits = VectorIndex::top_k(
            &storage,
            &vector,
            NonZeroU32::new(TOP_K).expect("k"),
            Some(&scope),
        )
        .await
        .expect("top_k");
        let recorded_hits = list(&question["top_k"]);
        assert!(
            !recorded_hits.is_empty(),
            "{asked}: an empty recording proves nothing"
        );
        let ids: Vec<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        let recorded_ids: Vec<&str> = recorded_hits.iter().map(|h| text(&h["id"])).collect();
        assert_eq!(
            ids, recorded_ids,
            "{corpus}: {asked}: ids or their order moved"
        );
        for (hit, was) in hits.iter().zip(recorded_hits) {
            let moved = (f64::from(hit.score) - number(&was["score"])).abs();
            assert!(
                moved <= VECTOR_TOLERANCE,
                "{corpus}: {asked}: {} scored {} against a recorded {}",
                hit.id,
                hit.score,
                was["score"]
            );
            assert_eq!(
                hit.matched_facet.map(|facet| format!("{facet:?}")),
                was["facet"].as_str().map(str::to_owned),
                "{asked}"
            );
            assert_eq!(hit.approximate, was["approximate"].as_bool(), "{asked}");
            assert_eq!(hit.approximate, Some(false), "{asked}");
        }

        // The distance of every open vector, hit or not, in distance order.
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT node_id, facet, {COS_DISTANCE_FN}(embedding, ?1)
                       FROM node_embeddings WHERE version_end IS NULL
                      ORDER BY 3 ASC, node_id ASC, facet ASC"
                ),
                [vector
                    .iter()
                    .flat_map(|c| c.to_le_bytes())
                    .collect::<Vec<u8>>()],
            )
            .await
            .expect("distances");
        let recorded_distances = list(&question["sql_distances"]);
        let mut seen = 0;
        while let Some(row) = rows.next().await.expect("row") {
            let was = recorded_distances
                .get(seen)
                .unwrap_or_else(|| panic!("{asked}: more open vectors than recorded"));
            assert_eq!(
                row.get::<String>(0).expect("node_id"),
                text(&was["node_id"]),
                "{asked}"
            );
            assert_eq!(
                row.get::<String>(1).expect("facet"),
                text(&was["facet"]),
                "{asked}"
            );
            let distance: f64 = row.get(2).expect("a recorded vector has a direction");
            let moved = (distance - number(&was["distance"])).abs();
            assert!(
                moved <= VECTOR_TOLERANCE,
                "{corpus}: {asked}: {} is at {distance}, recorded {}",
                text(&was["node_id"]),
                was["distance"]
            );
            worst_distance = worst_distance.max(moved);
            seen += 1;
        }
        assert_eq!(
            seen,
            recorded_distances.len(),
            "{asked}: fewer open vectors than recorded"
        );
    }

    let mut worst_bm25 = 0.0_f64;
    let fts = list(&recorded["fts"]);
    assert_eq!(fts.len(), 5, "{corpus}: five recorded full-text questions");
    for question in fts {
        let asked = text(&question["query"]);
        let mut rows = storage
            .conn
            .query(
                "SELECT nodes_fts.rowid, n.node_id, n.version_start, bm25(nodes_fts)
                   FROM nodes_fts JOIN nodes n ON n.rowid = nodes_fts.rowid
                  WHERE nodes_fts MATCH ?1 ORDER BY rank, nodes_fts.rowid",
                [asked],
            )
            .await
            .expect("bm25");
        let recorded_rows = list(&question["bm25"]);
        assert!(
            !recorded_rows.is_empty(),
            "{asked}: an empty recording proves nothing"
        );
        let mut seen = 0;
        while let Some(row) = rows.next().await.expect("row") {
            let was = recorded_rows
                .get(seen)
                .unwrap_or_else(|| panic!("{asked}: more matches than recorded"));
            assert_eq!(
                row.get::<i64>(0).expect("rowid"),
                was["rowid"].as_i64().unwrap(),
                "{asked}"
            );
            assert_eq!(
                row.get::<String>(1).expect("node_id"),
                text(&was["node_id"]),
                "{asked}"
            );
            assert_eq!(
                row.get::<i64>(2).expect("version_start"),
                was["version_start"].as_i64().unwrap(),
                "{asked}"
            );
            let score: f64 = row.get(3).expect("bm25");
            let recorded_score = number(&was["bm25"]);
            let moved = (score - recorded_score).abs();
            // One part in 10^12: a maths library's last-digit rounding and
            // nothing a change in ranking could hide inside.
            assert!(
                moved <= 1e-12 * recorded_score.abs().max(1.0),
                "{corpus}: {asked}: bm25 {score} against a recorded {recorded_score}"
            );
            worst_bm25 = worst_bm25.max(moved);
            seen += 1;
        }
        assert_eq!(
            seen,
            recorded_rows.len(),
            "{asked}: fewer matches than recorded"
        );

        let page = Storage::search(
            &storage,
            SearchQuery {
                query: asked.to_owned(),
                scope: Some(scope.clone()),
                ..Default::default()
            },
        )
        .await
        .expect("search");
        let recorded_search = list(&question["search"]);
        let ids: Vec<&str> = page.items.iter().map(|h| h.id.as_str()).collect();
        let recorded_ids: Vec<&str> = recorded_search.iter().map(|h| text(&h["id"])).collect();
        assert_eq!(
            ids, recorded_ids,
            "{corpus}: {asked}: search ids or order moved"
        );
        for (hit, was) in page.items.iter().zip(recorded_search) {
            let recorded_score = number(&was["score"]);
            assert!(
                (f64::from(hit.score) - recorded_score).abs()
                    <= 1e-12 * recorded_score.abs().max(1.0),
                "{corpus}: {asked}: {} scored {} against a recorded {recorded_score}",
                hit.id,
                hit.score
            );
        }
        assert_eq!(
            Some(page.truncated),
            question["search_truncated"].as_bool(),
            "{asked}"
        );
    }

    // Shown with `--no-capture`: how much of each tolerance the run used.
    eprintln!(
        "{corpus}: largest distance difference {worst_distance:e}, largest bm25 difference \
         {worst_bm25:e}"
    );
}

/// The baseline was recorded from the real model at the width tested here; a
/// stand-in baseline would make the parity below parity with noise.
#[test]
fn the_baseline_is_the_real_model_at_this_width() {
    let baseline = baseline();
    assert_eq!(baseline["embeddings"]["source"], "model");
    assert_eq!(
        baseline["embeddings"]["model"],
        "openai/text-embedding-3-small"
    );
    assert_eq!(baseline["embeddings"]["dim"], DIM);
}

#[tokio::test]
async fn the_index_free_corpus_answers_as_recorded() {
    assert_answers_as_recorded("corpus-exact", false).await;
}

#[tokio::test]
async fn the_indexed_corpus_answers_as_recorded_once_its_index_is_dropped() {
    assert_answers_as_recorded("data", true).await;
}

/// The comparison can fail: one component of the question nudged moves a
/// recorded distance past the tolerance, so a green run above is the vectors
/// agreeing and not the check accepting anything.
#[tokio::test]
async fn a_moved_vector_is_seen_by_the_comparison() {
    let baseline = baseline();
    let question = &baseline["corpora"]["corpus-exact"]["exact"][0];
    let nearest = &question["sql_distances"][0];
    let vector = f32_from_le_hex(text(&question["vector_f32_le_hex"]));
    let (_scratch, storage) = open_copy("corpus-exact", false).await;

    let distance = |storage: SqliteStorage, vector: Vec<f32>, node_id: String| async move {
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT {COS_DISTANCE_FN}(embedding, ?1) FROM node_embeddings
                      WHERE version_end IS NULL AND node_id = ?2"
                ),
                (
                    vector
                        .iter()
                        .flat_map(|c| c.to_le_bytes())
                        .collect::<Vec<u8>>(),
                    node_id,
                ),
            )
            .await
            .expect("distance");
        rows.next().await.unwrap().unwrap().get::<f64>(0).unwrap()
    };
    let node_id = text(&nearest["node_id"]).to_owned();
    let recorded = number(&nearest["distance"]);
    let intact = distance(storage.clone(), vector.clone(), node_id.clone()).await;
    assert!((intact - recorded).abs() <= VECTOR_TOLERANCE);

    let mut nudged = vector;
    nudged[0] += 0.05;
    let moved = distance(storage, nudged, node_id).await;
    assert!(
        (moved - recorded).abs() > VECTOR_TOLERANCE,
        "a nudged query still read as the recorded distance: {moved} against {recorded}"
    );
}
