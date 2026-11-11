//! Real-SQLite pipeline coverage for the value-only content-embedding report.

use std::{
    num::NonZeroU32,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use camino::Utf8PathBuf;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::{
    IngestPipeline,
    embedding::{ContentEmbeddingRuntime, EmbeddingLowerError},
    pipeline::{EmbeddingExecutionError, IngestError},
};
use hylla_llm::{
    BoundedEmbedder, CL100K_BASE, DeclaredWidth, FallbackPolicy, GuardConfig, LlmError,
    OpenAiCompat, TokenCounter,
};
use hylla_model::{ArtifactRef, Scope, Snapshot};
use hylla_storage::{Storage, StorageError};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixture_server::{
    EmbeddingsCall, EmbeddingsReply, spawn_embeddings_server,
};
use tempfile::TempDir;

const MODEL: &str = "test/tiny-embed-v1";
const DIMENSION: u32 = 2;

/// Hylla's own client against a loopback provider answering each request with
/// `answer`, plus a count of the requests it received. The client is never
/// stood in for; only the provider is.
fn provider<F>(answer: F) -> (BoundedEmbedder, Arc<AtomicUsize>)
where
    F: Fn(&EmbeddingsCall) -> EmbeddingsReply + Send + 'static,
{
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let (base_url, _) = spawn_embeddings_server(move |call| {
        counted.fetch_add(1, Ordering::SeqCst);
        answer(call)
    });
    let embedder = OpenAiCompat::new(
        format!("{base_url}/v1"),
        MODEL,
        None,
        Duration::from_secs(10),
        Duration::from_secs(5),
    )
    .expect("a loopback client builds")
    .into_bounded(DeclaredWidth {
        width: NonZeroU32::new(DIMENSION).expect("non-zero"),
        request: false,
    });
    (embedder, calls)
}

/// A provider answering one constant vector per input.
fn tiny_provider() -> (BoundedEmbedder, Arc<AtomicUsize>) {
    provider(|call| {
        EmbeddingsReply::Vectors(call.inputs.iter().map(|_| vec![0.25, 0.75]).collect())
    })
}

/// The body this test's failing provider answers with.
const PROVIDER_DOWN: &str = r#"{"error":{"message":"test provider failure"}}"#;

async fn store(dimension: Option<NonZeroU32>) -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open SQLite");
    if let Some(dimension) = dimension {
        storage
            .configure_embedding_dim(dimension)
            .expect("configure embedding dimension before schema");
    }
    storage.ensure_schema().await.expect("ensure schema");
    storage
}

fn blob_store() -> (FsBlobStore, TempDir) {
    let dir = TempDir::new().expect("blob tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 blob tempdir");
    (FsBlobStore::new(root), dir)
}

fn fixture_repo() -> TempDir {
    let dir = TempDir::new().expect("repo tempdir");
    std::fs::write(
        dir.path().join("lib.rs"),
        "/// A tiny embeddable item.\npub fn answer() -> u32 { 42 }\n",
    )
    .expect("write fixture source");
    dir
}

fn utf8_root(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 repo tempdir")
}

/// A graph containing eligible content may not publish without vectors
/// (DL-161), so the undeclared ingest of a content-bearing fixture is a typed
/// reject naming the eligible count — never a vectorless success report.
#[tokio::test]
async fn vectorless_pipeline_rejects_eligible_content_without_a_declaration() {
    let storage = store(None).await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages());
    let repo = fixture_repo();
    let artifact = ArtifactRef::new("example/vectorless", "main").expect("artifact");

    let error = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect_err("undeclared ingest of eligible content must reject");

    assert!(
        matches!(
            error,
            IngestError::MissingEmbeddingDeclaration { eligible_nodes } if eligible_nodes > 0
        ),
        "expected MissingEmbeddingDeclaration with a real eligible count, got {error:?}"
    );
    assert!(matches!(
        Storage::get_artifact(&storage, &artifact).await,
        Err(StorageError::ArtifactNotFound(_))
    ));
}

#[tokio::test]
async fn configured_pipeline_persists_vectors_and_reports_completed_counts() {
    let dimension = NonZeroU32::new(DIMENSION).expect("non-zero dimension");
    let storage = store(Some(dimension)).await;
    let (blobs, _blob_dir) = blob_store();
    let runtime = ContentEmbeddingRuntime::new(
        tiny_provider().0,
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: hylla_ingest::testing::one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        dimension,
        FallbackPolicy::Reject,
    )
    .expect("validated embedding runtime");
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime)
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = fixture_repo();
    let artifact = ArtifactRef::new("example/configured", "main").expect("artifact");

    let report = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect("configured ingest succeeds");

    let embedding = &report.embedding;
    let nodes_seen = embedding.nodes_seen().expect("completed nodes_seen");
    let prepared = embedding
        .prepared_count()
        .expect("completed prepared_count");
    let ineligible = embedding.ineligible().expect("completed omissions");
    let invalid_utf8 = embedding.invalid_utf8().expect("completed UTF-8 omissions");
    assert!(!embedding.is_vectorless());
    assert!(prepared > 0, "fixture must produce provider-ready content");
    assert_eq!(embedding.embedded(), Some(prepared));
    assert_eq!(embedding.rejected_over_cap(), Some(0));
    assert!(
        embedding
            .fallback_events()
            .expect("completed fallbacks")
            .is_empty()
    );
    assert_eq!(
        nodes_seen,
        prepared
            + u64::try_from(ineligible.len()).expect("count")
            + u64::try_from(invalid_utf8.len()).expect("count"),
        "all supplied nodes have exactly one preparation outcome"
    );

    let scope = Scope::Artifact(artifact);
    let hits = storage
        .vector()
        .expect("configured vector capability")
        .top_k(
            &[0.25, 0.75],
            NonZeroU32::new(1).expect("non-zero top_k"),
            Some(&scope),
        )
        .await
        .expect("real vector query");
    assert_eq!(
        hits.len(),
        1,
        "persisted embedding is queryable through SQLite"
    );
}

#[tokio::test]
async fn runtime_storage_dimension_mismatch_rejects_before_provider_or_candidate_state() {
    let storage = store(NonZeroU32::new(DIMENSION)).await;
    let (blobs, _blob_dir) = blob_store();
    let (embedder, calls) = tiny_provider();
    let runtime = ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: hylla_ingest::testing::one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        NonZeroU32::new(DIMENSION + 1).expect("non-zero mismatched dimension"),
        FallbackPolicy::Reject,
    )
    .expect("runtime itself is valid");
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime)
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = fixture_repo();
    let artifact = ArtifactRef::new("example/dimension-mismatch", "main").expect("artifact");

    let error = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect_err("runtime/storage dimension mismatch must reject");
    assert!(matches!(
        error,
        IngestError::EmbeddingDimensionMismatch {
            runtime,
            storage: configured,
        } if runtime == NonZeroU32::new(DIMENSION + 1).unwrap()
            && configured == NonZeroU32::new(DIMENSION).unwrap()
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        storage
            .graph_head(Some(Scope::Artifact(artifact.clone())))
            .await
            .expect("graph head"),
        Default::default(),
        "dimension preflight must not land structural rows"
    );
    assert!(matches!(
        Storage::get_artifact(&storage, &artifact).await,
        Err(StorageError::ArtifactNotFound(_))
    ));
}

#[tokio::test]
async fn split_fallback_defers_after_clean_reconcile_without_candidate_artifact_or_head() {
    let dimension = NonZeroU32::new(DIMENSION).expect("non-zero dimension");
    let storage = store(Some(dimension)).await;
    let (blobs, _blob_dir) = blob_store();
    let (embedder, calls) = tiny_provider();
    let runtime = ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens: 1,
            margin: 0,
            batch: hylla_ingest::testing::one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        dimension,
        FallbackPolicy::Split,
    )
    .expect("split runtime is valid");
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime)
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = fixture_repo();
    let artifact = ArtifactRef::new("example/split-deferred", "main").expect("artifact");

    let error = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect_err("over-cap split fallback must defer");
    match error {
        IngestError::EmbeddingAfterReconcile {
            reconcile,
            source: EmbeddingExecutionError::Preflight(source),
        } => {
            assert!(reconcile.is_clean(), "fresh store has no working residue");
            assert!(matches!(*source, EmbeddingLowerError::SplitDeferred { .. }));
        }
        other => panic!("expected split-deferred embedding failure, got {other:?}"),
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        storage
            .graph_head(Some(Scope::Artifact(artifact.clone())))
            .await
            .expect("graph head"),
        Default::default(),
        "SplitDeferred must stop before structural apply"
    );
    assert!(matches!(
        Storage::get_artifact(&storage, &artifact).await,
        Err(StorageError::ArtifactNotFound(_))
    ));
}

/// A provider that accepts and never answers must STOP the ingest with the
/// typed timeout, landing nothing. The client's own declared request bound is
/// the only one that can fire; the outer bound makes its absence a red test
/// instead of a hung suite.
#[tokio::test]
async fn hung_provider_times_out_and_aborts_ingest_with_typed_timeout() {
    let dimension = NonZeroU32::new(DIMENSION).expect("non-zero dimension");
    let storage = store(Some(dimension)).await;
    let (blobs, _blob_dir) = blob_store();
    let silent = hylla_test_support::fixture_server::spawn_silent_server();
    let runtime = ContentEmbeddingRuntime::new(
        OpenAiCompat::new(
            format!("{silent}/v1"),
            MODEL,
            None,
            Duration::from_millis(200),
            Duration::from_millis(200),
        )
        .expect("client builds")
        .into_bounded(DeclaredWidth {
            width: dimension,
            request: false,
        }),
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: hylla_ingest::testing::one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        dimension,
        FallbackPolicy::Reject,
    )
    .expect("hung-provider runtime is valid");
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime)
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = fixture_repo();
    let artifact = ArtifactRef::new("example/hung-provider", "main").expect("artifact");

    let error = tokio::time::timeout(
        Duration::from_secs(30),
        pipeline.ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        ),
    )
    .await
    .expect("embedding deadline must stop the ingest; it hung instead")
    .expect_err("hung provider must abort ingest");
    match error {
        IngestError::EmbeddingAfterReconcile {
            source: EmbeddingExecutionError::Provider(source),
            ..
        } => assert!(
            matches!(*source, LlmError::Timeout { .. }),
            "expected typed timeout, got {source:?}"
        ),
        other => panic!("expected provider timeout, got {other:?}"),
    }
    assert!(matches!(
        Storage::get_artifact(&storage, &artifact).await,
        Err(StorageError::ArtifactNotFound(_))
    ));
}

/// One small function under the cap beside one far over it, so a guard that
/// embeds survivors and parks the offender would make a real request.
fn over_cap_repo() -> TempDir {
    let dir = TempDir::new().expect("repo tempdir");
    let numbers = (0..4_000)
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    std::fs::write(
        dir.path().join("lib.rs"),
        format!(
            "pub fn answer() -> u32 {{ 42 }}\n\npub fn huge() -> usize {{ [{numbers}].len() }}\n"
        ),
    )
    .expect("write over-cap fixture source");
    dir
}

/// Under `reject` an over-cap input is a loud refusal, not a terminal row: the
/// ingest stops before a single request reaches the provider and before any
/// candidate, embedding row or checkpoint is written, and it names the node.
#[tokio::test]
async fn reject_refuses_over_cap_content_before_any_provider_request_or_write() {
    let dimension = NonZeroU32::new(DIMENSION).expect("non-zero dimension");
    let storage = store(Some(dimension)).await;
    let (blobs, _blob_dir) = blob_store();
    let (base_url, requests) =
        hylla_test_support::fixture_server::spawn_counting_echo_embeddings_server(
            usize::try_from(DIMENSION).expect("dimension fits usize"),
        );
    let embedder = hylla_llm::OpenAiCompat::bounded(
        format!("{base_url}/v1"),
        MODEL,
        None,
        std::time::Duration::from_secs(5),
        std::time::Duration::from_secs(5),
        hylla_llm::DeclaredWidth {
            width: dimension,
            request: false,
        },
    )
    .expect("bounded fixture embedder");
    let runtime = ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens: 256,
            margin: 0,
            batch: hylla_ingest::testing::one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        dimension,
        FallbackPolicy::Reject,
    )
    .expect("reject runtime is valid");
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime)
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = over_cap_repo();
    let artifact = ArtifactRef::new("example/reject-over-cap", "main").expect("artifact");

    let result = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await;
    let sent = requests.load(Ordering::SeqCst);
    let error = result.expect_err("over-cap content under reject must refuse the ingest");
    let rendered = error.to_string();
    assert!(
        rendered.contains("example/reject-over-cap@main/lib.rs/huge ("),
        "refusal must name the offending node, got: {rendered}"
    );
    match error {
        IngestError::EmbeddingAfterReconcile {
            source: EmbeddingExecutionError::Preflight(source),
            ..
        } => match *source {
            EmbeddingLowerError::OverCapRefused { events } => {
                let nodes: Vec<&str> = events.iter().map(|event| event.node.as_str()).collect();
                assert!(
                    nodes.contains(&"example/reject-over-cap@main/lib.rs/huge"),
                    "offenders must include the huge function, got {nodes:?}"
                );
                assert!(
                    !nodes.iter().any(|node| node.ends_with("/answer")),
                    "an under-cap sibling is not an offender, got {nodes:?}"
                );
                assert!(events.iter().all(|event| event.cap == 256
                    && event.tokens.is_some_and(|tokens| tokens > 256)
                    && event.policy == "reject"));
            }
            other => panic!("expected OverCapRefused, got {other:?}"),
        },
        other => panic!("expected a preflight refusal, got {other:?}"),
    }
    assert_eq!(sent, 0, "no request may reach the provider");
    assert_eq!(
        storage
            .graph_head(Some(Scope::Artifact(artifact.clone())))
            .await
            .expect("graph head"),
        Default::default(),
        "refusal must precede structural apply"
    );
    assert!(matches!(
        Storage::get_artifact(&storage, &artifact).await,
        Err(StorageError::ArtifactNotFound(_))
    ));
    assert_eq!(
        storage
            .ingest_checkpoint(&artifact)
            .await
            .expect("read refusal checkpoint"),
        None,
        "refusal must not create a durable checkpoint"
    );
    let hits = storage
        .vector()
        .expect("configured vector capability")
        .top_k(
            &[0.5, 0.5],
            NonZeroU32::new(1_000).expect("non-zero top_k"),
            Some(&Scope::Artifact(artifact)),
        )
        .await
        .expect("real vector query");
    assert!(hits.is_empty(), "refusal must write no embedding row");
}

/// Real captured provider 400 for an over-length input.
const LENGTH_REJECTION: &str =
    include_str!("../../hylla-llm/tests/fixtures/openai_input_too_long_400.json");

/// An offender the provider isolates after the local preflight passed it is
/// refused the same way: no terminal row, no candidate, no checkpoint. The
/// provider refuses, with its own length bytes, any request carrying `huge` —
/// the case a local counter under-counts and only the provider catches.
#[tokio::test]
async fn reject_refuses_provider_isolated_over_cap_content_before_apply() {
    let dimension = NonZeroU32::new(DIMENSION).expect("non-zero dimension");
    let storage = store(Some(dimension)).await;
    let (blobs, _blob_dir) = blob_store();
    let (embedder, calls) = provider(|call| {
        if call.inputs.iter().any(|input| input.contains("huge")) {
            EmbeddingsReply::Status(400, LENGTH_REJECTION.to_owned())
        } else {
            EmbeddingsReply::Vectors(call.inputs.iter().map(|_| vec![0.25, 0.75]).collect())
        }
    });
    let runtime = ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens: 1_000_000,
            margin: 0,
            batch: hylla_ingest::testing::one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        dimension,
        FallbackPolicy::Reject,
    )
    .expect("reject runtime is valid");
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime)
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = over_cap_repo();
    let artifact = ArtifactRef::new("example/provider-over-cap", "main").expect("artifact");

    let error = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect_err("provider-isolated over-cap content under reject must refuse");
    match error {
        IngestError::EmbeddingAfterReconcile {
            source: EmbeddingExecutionError::Lower(source),
            ..
        } => match *source {
            EmbeddingLowerError::OverCapRefused { events } => {
                assert!(
                    events.iter().any(|event| event.node
                        == "example/provider-over-cap@main/lib.rs/huge"
                        && event.tokens.is_none()),
                    "provider-isolated offender must be named, got {events:?}"
                );
            }
            other => panic!("expected OverCapRefused, got {other:?}"),
        },
        other => panic!("expected a post-provider refusal, got {other:?}"),
    }
    assert!(calls.load(Ordering::SeqCst) > 0);
    assert_eq!(
        storage
            .graph_head(Some(Scope::Artifact(artifact.clone())))
            .await
            .expect("graph head"),
        Default::default(),
        "refusal must precede structural apply"
    );
    assert_eq!(
        storage
            .ingest_checkpoint(&artifact)
            .await
            .expect("read refusal checkpoint"),
        None,
        "refusal must not create a durable checkpoint"
    );
}

#[tokio::test]
async fn provider_failure_returns_typed_error_after_clean_reconcile_without_candidate_state() {
    let dimension = NonZeroU32::new(DIMENSION).expect("non-zero dimension");
    let storage = store(Some(dimension)).await;
    let (blobs, _blob_dir) = blob_store();
    let (embedder, calls) = provider(|_| EmbeddingsReply::Status(503, PROVIDER_DOWN.to_owned()));
    let runtime = ContentEmbeddingRuntime::new(
        embedder,
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: hylla_ingest::testing::one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        dimension,
        FallbackPolicy::Reject,
    )
    .expect("configured failing runtime is valid");
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime)
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = fixture_repo();
    let artifact = ArtifactRef::new("example/provider-failure", "main").expect("artifact");

    let error = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect_err("provider failure must abort ingest");
    match error {
        IngestError::EmbeddingAfterReconcile {
            reconcile,
            source: EmbeddingExecutionError::Provider(source),
        } => {
            assert_eq!(
                reconcile,
                Default::default(),
                "reconcile must be exactly clean"
            );
            assert!(
                matches!(
                    *source,
                    LlmError::Status { status: 503, ref body } if body.contains("test provider failure")
                ),
                "{source:?}"
            );
        }
        other => panic!("expected provider embedding failure, got {other:?}"),
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        storage
            .graph_head(Some(Scope::Artifact(artifact.clone())))
            .await
            .expect("graph head"),
        Default::default(),
        "provider failure must stop before structural apply"
    );
    assert!(matches!(
        Storage::get_artifact(&storage, &artifact).await,
        Err(StorageError::ArtifactNotFound(_))
    ));
    assert_eq!(
        storage
            .ingest_checkpoint(&artifact)
            .await
            .expect("read provider-failure checkpoint"),
        None,
        "provider failure must not create a durable checkpoint"
    );
    assert_eq!(
        storage
            .artifact_mutation_epoch(&artifact)
            .await
            .expect("read provider-failure mutation epoch"),
        0,
        "a clean reconcile and failed provider must leave no mutation token behind"
    );
}
