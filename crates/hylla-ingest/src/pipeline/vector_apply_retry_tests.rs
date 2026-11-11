use std::num::NonZeroU32;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_llm::{
    BoundedEmbedder, CL100K_BASE, DeclaredWidth, FallbackPolicy, GuardConfig, OpenAiCompat,
    TokenCounter,
};
use hylla_model::{
    ArtifactRef, Edge, EdgeQuery, Node, NodeQuery, Scope, Snapshot, SnapshotPredicate,
};
use hylla_storage::{IngestCheckpointState, Storage};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_embeddings_server};
use tempfile::TempDir;

use super::tests::{fixture_position, fixture_request};
use super::{IngestError, IngestPipeline};
use crate::embedding::ContentEmbeddingRuntime;

const MODEL: &str = "test/content-derived-v1";
const DIMENSION: u32 = 2;

/// Hylla's own client against a loopback provider whose vector follows the
/// content (`43` points one way, anything else the other), plus a count of the
/// requests it received.
struct ContentDerivedEmbedder {
    calls: Arc<AtomicUsize>,
    bounded: BoundedEmbedder,
}

fn content_derived_embedder() -> ContentDerivedEmbedder {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let (base_url, _) = spawn_embeddings_server(move |call| {
        counted.fetch_add(1, Ordering::SeqCst);
        EmbeddingsReply::Vectors(
            call.inputs
                .iter()
                .map(|input| {
                    if input.contains("43") {
                        vec![0.9, 0.1]
                    } else {
                        vec![0.1, 0.9]
                    }
                })
                .collect(),
        )
    });
    let bounded = OpenAiCompat::new(
        format!("{base_url}/v1"),
        MODEL,
        None,
        std::time::Duration::from_secs(10),
        std::time::Duration::from_secs(5),
    )
    .expect("a loopback client builds")
    .into_bounded(DeclaredWidth {
        width: NonZeroU32::new(DIMENSION).expect("non-zero"),
        request: false,
    });
    ContentDerivedEmbedder { calls, bounded }
}

async fn store(dimension: NonZeroU32) -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open SQLite");
    storage
        .configure_embedding_dim(dimension)
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure schema");
    storage
}

fn blob_store() -> (FsBlobStore, TempDir) {
    let dir = TempDir::new().expect("blob tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 blob tempdir");
    (FsBlobStore::new(root), dir)
}

fn repo_with_answer(answer: u32) -> TempDir {
    let dir = TempDir::new().expect("repo tempdir");
    write_answer(&dir, answer);
    dir
}

fn write_answer(repo: &TempDir, answer: u32) {
    std::fs::write(
        repo.path().join("lib.rs"),
        format!("/// Stable function identity.\npub fn answer() -> u32 {{ {answer} }}\n"),
    )
    .expect("write fixture source");
}

fn utf8_root(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 repo tempdir")
}

async fn temporal_view(
    storage: &SqliteStorage,
    scope: &Scope,
    snapshot: Snapshot,
) -> (Vec<Node>, Vec<Edge>) {
    let mut nodes: Vec<Node> = storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(snapshot)),
            ..Default::default()
        })
        .map(|row| row.expect("stream temporal node"))
        .collect()
        .await;
    nodes.sort_by(|left, right| left.core.id.cmp(&right.core.id));
    let mut edges: Vec<Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(snapshot)),
            ..Default::default()
        })
        .map(|row| row.expect("stream temporal edge"))
        .collect()
        .await;
    edges.sort_by(|left, right| {
        (&left.from, &left.to, left.label()).cmp(&(&right.from, &right.to, right.label()))
    });
    (nodes, edges)
}

fn answer_node(nodes: &[Node]) -> &Node {
    nodes
        .iter()
        .find(|node| node.core.kind.as_str() == "code.function_item" && node.core.name == "answer")
        .expect("answer function node")
}

#[tokio::test]
async fn applied_checkpoint_retry_finalizes_without_provider_or_temporal_drift() {
    let dimension = NonZeroU32::new(DIMENSION).expect("non-zero dimension");
    let storage = store(dimension).await;
    let embedder = content_derived_embedder();
    let runtime = ContentEmbeddingRuntime::new(
        embedder.bounded.clone(),
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: crate::testing::one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        dimension,
        FallbackPolicy::Reject,
    )
    .expect("validated embedding runtime");
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(fixture_request())
        .with_language_servers(crate::testing::serverless_languages())
        .with_content_embedding(runtime)
        .with_embedding_units(crate::testing::shipped_embedding_units());
    let repo = repo_with_answer(42);
    let artifact = ArtifactRef::new("example/checkpoint-retry", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let v1 = Snapshot::committed(1).expect("v1");
    let v2 = Snapshot::committed(2).expect("v2");

    pipeline
        .ingest(&utf8_root(&repo), artifact.clone(), v1, fixture_position(1))
        .await
        .expect("baseline ingest");
    let v1_before = temporal_view(&storage, &scope, v1).await;
    let v1_answer = answer_node(&v1_before.0).clone();

    write_answer(&repo, 43);
    pipeline.arm_test_stop_after_candidate_apply();
    let error = pipeline
        .ingest(&utf8_root(&repo), artifact.clone(), v2, fixture_position(2))
        .await
        .expect_err("test seam must stop between candidate apply and finalize");
    assert!(matches!(error, IngestError::TestStopAfterCandidateApply));
    assert_eq!(embedder.calls.load(Ordering::Relaxed), 2);
    assert_eq!(
        storage
            .get_artifact(&artifact)
            .await
            .expect("prior artifact head remains")
            .latest_version,
        v1,
        "candidate application must not publish the artifact head"
    );
    let applied = storage
        .ingest_checkpoint(&artifact)
        .await
        .expect("read applied checkpoint")
        .expect("applied checkpoint exists");
    assert_eq!(applied.state, IngestCheckpointState::Applied);
    assert_eq!(applied.base_snapshot, Some(v1));
    assert_eq!(applied.candidate_snapshot, v2);
    assert!(applied.apply_report.nodes_written > 0);
    assert!(applied.embedding_report.embedded > 0);
    assert!(applied.result_receipt.is_none());

    let v1_after_apply = temporal_view(&storage, &scope, v1).await;
    let v2_after_apply = temporal_view(&storage, &scope, v2).await;
    // Pins `v1_after_apply` NON-degenerate. The retry check below asserts
    // `temporal_view(v1) == v1_after_apply`; without this, two EMPTY views would
    // satisfy that equality and a v1-history wipe would read as "no drift".
    // `answer_node` panics on absence, so an emptied v1 view fails here instead.
    assert_eq!(
        answer_node(&v1_after_apply.0).core.id,
        v1_answer.core.id,
        "candidate apply must leave the v1 answer node readable at v1"
    );
    let v2_answer = answer_node(&v2_after_apply.0);
    assert_eq!(v2_answer.core.id, v1_answer.core.id);
    assert_eq!(v1_answer.version.version_start, v1);
    assert_eq!(v2_answer.version.version_start, v2);
    assert!(
        v1_answer
            .core
            .content
            .as_deref()
            .is_some_and(|content| content.contains("42"))
    );
    assert!(
        v2_answer
            .core
            .content
            .as_deref()
            .is_some_and(|content| content.contains("43"))
    );
    assert_ne!(
        v1_answer.core.content_fingerprint(),
        v2_answer.core.content_fingerprint(),
        "changed answer bytes must carry a distinct content lineage anchor"
    );
    let hits = storage
        .vector()
        .expect("configured vector capability")
        .top_k(
            &[0.9, 0.1],
            NonZeroU32::new(100).expect("non-zero limit"),
            Some(&scope),
        )
        .await
        .expect("query v2 vector");
    // Bare MEMBERSHIP here would be tautological: the `assert_eq!` above pins
    // `v2_answer.core.id == v1_answer.core.id`, so the v1 ingest already indexed
    // this id, and `k` exceeds the fixture's entire vector population — the id
    // comes back whether or not the changed-content vector ever landed. Only the
    // SCORE separates the two states. `ContentDerivedEmbedder` emits exactly two
    // directions, and `SearchHit::score` is `1 - vector_distance_cos`
    // (hylla-storage-sqlite `embedding_row_to_hit`), so against this v2 query the
    // open row scores 1.0 when it holds v2's `[0.9, 0.1]` and 0.18/0.82 = 0.21951
    // when v1's `[0.1, 0.9]` is still open. Both endpoints were measured: 1.0 on
    // the honest path, and 0.21951222 under two separate mutants (content-blind
    // embedder; querying v1's direction). The floor sits in that 0.78 gap.
    const V2_CONTENT_SIMILARITY_FLOOR: f32 = 0.99;
    let v2_hit = hits
        .iter()
        .find(|hit| hit.id == v2_answer.core.id)
        .expect("answer node must have an open HEAD vector row after candidate apply");
    assert!(
        v2_hit.score > V2_CONTENT_SIMILARITY_FLOOR,
        "candidate apply must leave the CHANGED content's vector open at HEAD: \
         querying with v2's own embedding scored {}, but v2's vector scores 1.0 \
         and v1's superseded vector scores 0.21951 — this score means the open \
         row still holds the pre-change embedding",
        v2_hit.score
    );

    let report = pipeline
        .ingest(&utf8_root(&repo), artifact.clone(), v2, fixture_position(2))
        .await
        .expect("retry finalizes applied checkpoint");
    assert_eq!(
        embedder.calls.load(Ordering::Relaxed),
        2,
        "recovery retry must not call the provider again"
    );
    assert_eq!(temporal_view(&storage, &scope, v1).await, v1_after_apply);
    assert_eq!(temporal_view(&storage, &scope, v2).await, v2_after_apply);
    assert_eq!(
        storage
            .get_artifact(&artifact)
            .await
            .expect("finalized artifact")
            .latest_version,
        v2
    );
    let finalized = storage
        .ingest_checkpoint(&artifact)
        .await
        .expect("read finalized checkpoint")
        .expect("finalized checkpoint exists");
    assert_eq!(finalized.state, IngestCheckpointState::Finalized);
    let receipt = finalized
        .result_receipt
        .clone()
        .expect("finalized receipt bytes");

    let replay = pipeline
        .ingest(&utf8_root(&repo), artifact.clone(), v2, fixture_position(2))
        .await
        .expect("finalized lost-ack replay");
    assert_eq!(replay, report);
    assert_eq!(embedder.calls.load(Ordering::Relaxed), 2);
    let replayed = storage
        .ingest_checkpoint(&artifact)
        .await
        .expect("read replayed checkpoint")
        .expect("replayed checkpoint exists");
    assert_eq!(
        replayed.result_receipt.as_deref(),
        Some(receipt.as_slice()),
        "finalized replay must preserve byte-identical receipt bytes"
    );
}
