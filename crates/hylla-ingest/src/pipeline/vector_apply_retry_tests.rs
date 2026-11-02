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
    let storage = SqliteStorage::open_in_memory().await.expect("open SQLite");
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
            flow: crate::testing::shipped_flow(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        dimension,
        FallbackPolicy::Reject,
    )
    .expect("validated embedding runtime");
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_language_servers(crate::testing::serverless_languages())
        .with_content_embedding(runtime)
        .with_embedding_units(crate::testing::shipped_embedding_units());
    let repo = repo_with_answer(42);
    let artifact = ArtifactRef::new("example/checkpoint-retry", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let v1 = Snapshot::committed(1).expect("v1");
    let v2 = Snapshot::committed(2).expect("v2");

    pipeline
        .ingest(&utf8_root(&repo), artifact.clone(), v1)
        .await
        .expect("baseline ingest");
    let v1_before = temporal_view(&storage, &scope, v1).await;
    let v1_answer = answer_node(&v1_before.0).clone();

    write_answer(&repo, 43);
    pipeline.arm_test_stop_after_candidate_apply();
    let error = pipeline
        .ingest(&utf8_root(&repo), artifact.clone(), v2)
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
    assert_eq!(
        v1_after_apply, v1_before,
        "candidate apply must preserve the complete published historical view"
    );
    let v2_after_apply = temporal_view(&storage, &scope, v2).await;
    assert!(
        v2_after_apply
            .0
            .iter()
            .all(|node| node.version.version_start != v2),
        "an applied candidate must not be visible before finalization"
    );
    let published_answer = storage
        .get_node(&scope, &v1_answer.core.id)
        .await
        .expect("published base remains readable before finalization");
    assert_eq!(published_answer.core.content, v1_answer.core.content);
    assert_eq!(published_answer.version.version_start, v1);
    // A non-empty historical view prevents a history wipe from passing as no drift.
    assert_eq!(
        answer_node(&v1_after_apply.0).core.id,
        v1_answer.core.id,
        "candidate apply must leave the v1 answer node readable at v1"
    );
    assert_eq!(
        answer_node(&v1_after_apply.0).version.version_end,
        None,
        "the published base window stays open while the candidate is applied"
    );
    let vectors_after_apply = storage
        .embedding_rows_snapshot(&scope)
        .await
        .expect("capture physical vector rows before finalization");
    assert!(
        vectors_after_apply
            .iter()
            .any(|row| row.node_id == v1_answer.core.id),
        "physical vector evidence must include the answer"
    );
    let report = pipeline
        .ingest(&utf8_root(&repo), artifact.clone(), v2)
        .await
        .expect("retry finalizes applied checkpoint");
    assert_eq!(
        embedder.calls.load(Ordering::Relaxed),
        2,
        "recovery retry must not call the provider again"
    );
    let v1_after_finalize = temporal_view(&storage, &scope, v1).await;
    assert_eq!(
        answer_node(&v1_after_finalize.0).version.version_end,
        Some(v2),
        "finalization exposes the historical answer's candidate-stamped close"
    );
    // Publication may expose a pending close, but must preserve historical payloads.
    let mut expected_history = v1_after_apply.clone();
    for node in &mut expected_history.0 {
        if node.version.version_end.is_none() {
            let finalized_node = v1_after_finalize
                .0
                .iter()
                .find(|finalized| finalized.core.id == node.core.id)
                .expect("historical node survives finalization");
            assert!(
                finalized_node.version.version_end.is_none()
                    || finalized_node.version.version_end == Some(v2),
                "a newly visible historical close must be at the candidate snapshot"
            );
            node.version.version_end = finalized_node.version.version_end;
        }
    }
    for edge in &mut expected_history.1 {
        if edge.version.version_end.is_none() {
            let finalized_edge = v1_after_finalize
                .1
                .iter()
                .find(|finalized| {
                    finalized.from == edge.from
                        && finalized.to == edge.to
                        && finalized.label() == edge.label()
                })
                .expect("historical edge survives finalization");
            assert!(
                finalized_edge.version.version_end.is_none()
                    || finalized_edge.version.version_end == Some(v2),
                "a newly visible historical edge close must be at the candidate snapshot"
            );
            edge.version.version_end = finalized_edge.version.version_end;
        }
    }
    assert_eq!(v1_after_finalize, expected_history);
    let vectors_after_finalize = storage
        .embedding_rows_snapshot(&scope)
        .await
        .expect("capture physical vector rows after finalization");
    assert_eq!(
        vectors_after_finalize, vectors_after_apply,
        "finalization must not alter physical vector windows, identities or bytes"
    );
    let v2_after_finalize = temporal_view(&storage, &scope, v2).await;
    let v2_answer = answer_node(&v2_after_finalize.0);
    let published_answer = storage
        .get_node(&scope, &v1_answer.core.id)
        .await
        .expect("published successor after finalization");
    assert_eq!(published_answer, *v2_answer);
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
    // The stable id matches either generation. Only the score distinguishes
    // v2's vector (1.0) from v1's vector (0.21951) against the changed content.
    const V2_CONTENT_SIMILARITY_FLOOR: f32 = 0.99;
    let v2_hit = hits
        .iter()
        .find(|hit| hit.id == v2_answer.core.id)
        .expect("answer node must have an open HEAD vector row after finalization");
    assert!(
        v2_hit.score > V2_CONTENT_SIMILARITY_FLOOR,
        "finalization must leave the CHANGED content's vector open at HEAD: \
         querying with v2's own embedding scored {}, but v2's vector scores 1.0 \
         and v1's superseded vector scores 0.21951 — this score means the open \
         row still holds the pre-change embedding",
        v2_hit.score
    );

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
        .ingest(&utf8_root(&repo), artifact.clone(), v2)
        .await
        .expect("finalized lost-ack replay");
    assert_eq!(replay, report);
    assert_eq!(embedder.calls.load(Ordering::Relaxed), 2);
    assert_eq!(temporal_view(&storage, &scope, v1).await, v1_after_finalize);
    assert_eq!(temporal_view(&storage, &scope, v2).await, v2_after_finalize);
    assert_eq!(
        storage
            .embedding_rows_snapshot(&scope)
            .await
            .expect("capture physical vector rows after replay"),
        vectors_after_finalize,
        "replay must preserve every physical vector window, identity and byte"
    );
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
