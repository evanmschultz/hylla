//! Fast integration tier (SPEC "fast" = in-process SQLite, real bage parse,
//! real fixture repo, no Docker) — the U2.6 acceptance test for
//! [`hylla_ingest::pipeline::IngestPipeline`]: ingesting a real small
//! multi-language fixture repo populates the graph with real non-zero
//! counts, and a second ingest at a version that is not forward of the
//! first is rejected with a structured error before touching storage.

use camino::Utf8PathBuf;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::pipeline::{IngestError, IngestPipeline};
use hylla_ingest::testing;
use hylla_model::{ArtifactRef, Snapshot};
use hylla_storage::{ArtifactMeta, Storage, StorageError, WorkingOpen, WorkingSetOp};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::make_located_node;
use tempfile::TempDir;

async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// Store matching the shared fixture declaration's vector width.
async fn embedding_store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

/// Pipeline carrying the shared fixture embedding declaration, for the tests
/// whose subject is downstream of the eligible-content declaration gate.
fn embedding_pipeline(
    storage: SqliteStorage,
    blobs: FsBlobStore,
) -> IngestPipeline<SqliteStorage, PdfiumDocLoader, FsBlobStore> {
    IngestPipeline::new(storage, None, blobs)
        .with_language_servers(testing::serverless_languages())
        .with_content_embedding(testing::content_embedding_runtime())
        .with_embedding_units(testing::shipped_embedding_units())
}

/// A small, real multi-language fixture repo: Rust source, a Markdown doc,
/// and a JSON config — enough to exercise both `Route::Bage` forks
/// ([`hylla_ingest::builder::code::CodeBuilder`] and
/// [`hylla_ingest::builder::doc::DocBuilder`]) without needing the native
/// pdfium library (no PDF/EPUB fixture here — that path is covered
/// separately by `tests/builder_doc.rs`'s real-pdfium test).
fn fixture_repo() -> TempDir {
    let dir = TempDir::new().expect("tempdir");
    let root = dir.path();

    std::fs::write(
        root.join("lib.rs"),
        "fn foo() -> i32 {\n    1\n}\n\nfn bar() -> i32 {\n    2\n}\n",
    )
    .expect("write lib.rs");
    std::fs::write(
        root.join("README.md"),
        "# Fixture\n\nIntro.\n\n## Usage\n\nUse it.\n",
    )
    .expect("write README.md");
    std::fs::write(root.join("config.json"), "{\n  \"name\": \"fixture\"\n}\n")
        .expect("write config.json");

    dir
}

fn blob_store() -> (FsBlobStore, TempDir) {
    let dir = TempDir::new().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
    (FsBlobStore::new(root), dir)
}

fn utf8_root(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("temp dir path is valid UTF-8")
}

const RESTATE_MANIFEST: &str = "[package]\nname = \"content_restate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n";
const RESTATE_CALLER_FILE: &str =
    "mod callee;\npub fn caller() -> i32 {\n    callee::target()\n}\n";
const RESTATE_CALLEE_FILE: &str =
    "pub fn target() -> i32 {\n    1\n}\npub fn sibling() -> i32 {\n    9\n}\n";

fn restate_vector_bytes(literal: &str) -> Vec<u8> {
    testing::text_vector(literal)
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect()
}

fn sort_restate_vectors(rows: &mut [hylla_storage_sqlite::test_support::EmbeddingRowSnapshot]) {
    rows.sort_by(|left, right| {
        (
            left.node_id.as_str(),
            left.facet.as_str(),
            left.version_start.value(),
        )
            .cmp(&(
                right.node_id.as_str(),
                right.facet.as_str(),
                right.version_start.value(),
            ))
    });
}

#[derive(Clone, Copy)]
enum ContentRestateEdit {
    Body,
    Insert,
    Comment,
}

/// Literal source bytes keep the range and text oracles independent of stored hashes.
fn assert_content_restate_readback(
    node: &hylla_model::Node,
    file_path: &str,
    file: &str,
    function: &str,
) {
    use hylla_ingest::embedding::{
        EmbeddingCapability, EmbeddingPlan, plan_content_embeddings, resolve_embedding_inputs,
    };

    let start = file
        .find(function)
        .expect("literal function in literal file");
    assert_eq!(
        file.matches(function).count(),
        1,
        "unambiguous literal oracle"
    );
    let end = start + function.len();
    let position = |offset: usize| {
        let prefix = &file[..offset];
        let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
        let column = prefix
            .rfind('\n')
            .map_or(offset, |newline| offset - newline - 1);
        (line as u32, column as u32)
    };
    let locator = node.core.locator.as_ref().expect("stored function locator");
    assert_eq!(locator.file_path.as_str(), file_path);
    assert_eq!(
        (locator.start_byte, locator.end_byte),
        (start as u64, end as u64)
    );
    assert_eq!((locator.start_line, locator.start_col), position(start));
    assert_eq!((locator.end_line, locator.end_col), position(end));
    if let Some(content) = &node.core.content {
        assert_eq!(
            content, function,
            "stored direct content must match literal bytes"
        );
    }
    let plan = plan_content_embeddings(
        EmbeddingCapability::Configured {
            dim: testing::dimension(),
        },
        &node.core.scope,
        &testing::shipped_embedding_units(),
        [node],
    )
    .expect("stored function read plan");
    let EmbeddingPlan::Ready(plan) = plan else {
        panic!("configured function read must be ready");
    };
    let batch = resolve_embedding_inputs(plan, |path| {
        assert_eq!(path.as_str(), file_path);
        Ok(file.as_bytes().to_vec())
    })
    .expect("real resolver against independently pinned source bytes");
    assert_eq!(batch.inputs().len(), 1);
    assert_eq!(batch.inputs()[0].text(), function);
}

/// The ledger covers every eligible byte source, including the TOML file unit.
/// Rust files/modules and TOML tables are summary-only under the shipped rules.
async fn content_restate_case(edit: ContentRestateEdit) {
    use futures::TryStreamExt;
    use hylla_ingest::embedding::ContentEmbeddingRuntime;
    use hylla_llm::{
        CL100K_BASE, DeclaredWidth, FallbackPolicy, GuardConfig, OpenAiCompat, TokenCounter,
    };
    use hylla_model::{EdgeQuery, NodeQuery, Scope, SnapshotPredicate};
    use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_embeddings_server};
    use std::time::Duration;

    let (changed_file, expected_delta, changed_name) = match edit {
        ContentRestateEdit::Body => (
            "pub fn target() -> i32 {\n    2\n}\npub fn sibling() -> i32 {\n    9\n}\n",
            "pub fn target() -> i32 {\n    2\n}",
            "target",
        ),
        ContentRestateEdit::Insert => (
            "pub fn target() -> i32 {\n    1\n}\npub fn inserted() -> i32 {\n    7\n}\npub fn sibling() -> i32 {\n    9\n}\n",
            "pub fn inserted() -> i32 {\n    7\n}",
            "inserted",
        ),
        ContentRestateEdit::Comment => (
            "pub fn target() -> i32 {\n    // Keep the same value.\n    1\n}\npub fn sibling() -> i32 {\n    9\n}\n",
            "pub fn target() -> i32 {\n    // Keep the same value.\n    1\n}",
            "target",
        ),
    };
    let (base_url, history) = spawn_embeddings_server(|call| {
        EmbeddingsReply::Vectors(
            call.inputs
                .iter()
                .map(|text| testing::text_vector(text))
                .collect(),
        )
    });
    let client = OpenAiCompat::new(
        format!("{base_url}/v1"),
        testing::MODEL,
        None,
        Duration::from_secs(10),
        Duration::from_secs(5),
    )
    .expect("real provider client")
    .into_bounded(DeclaredWidth {
        width: testing::dimension(),
        request: false,
    });
    let runtime = ContentEmbeddingRuntime::new(
        client,
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: testing::one_request_limits(),
            flow: testing::shipped_flow(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("tokenizer"),
        testing::MODEL,
        testing::dimension(),
        FallbackPolicy::Reject,
    )
    .expect("unchanging embedding declaration");
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let repo = TempDir::new().expect("fresh source tree");
    let root = utf8_root(&repo);
    let workspace_dir = TempDir::new().expect("private LSP workspace");
    std::fs::create_dir(root.join("src")).expect("source directory");
    for (path, bytes) in [
        ("Cargo.toml", RESTATE_MANIFEST),
        ("src/lib.rs", RESTATE_CALLER_FILE),
        ("src/callee.rs", RESTATE_CALLEE_FILE),
    ] {
        std::fs::write(root.join(path), bytes).expect("literal baseline fixture");
    }
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_content_embedding(runtime)
        .with_embedding_units(testing::shipped_embedding_units())
        .with_language_servers(
            testing::rust_analyzer()
                .with_language_requirements([("rust".to_owned(), true), ("toml".to_owned(), false)])
                .in_workspace_root(utf8_root(&workspace_dir))
                .with_session_bounds(hylla_ingest::SessionBounds {
                    initialize_timeout: Duration::from_secs(60),
                    call_timeout: Duration::from_secs(10),
                    rename_deadline: Duration::from_secs(10),
                    rename_retry: Duration::from_millis(50),
                    query_deadline: Duration::from_secs(10),
                    query_retry: Duration::from_millis(50),
                    ready_deadline: Duration::from_secs(120),
                    ready_retry: Duration::from_millis(50),
                    shutdown_timeout: Duration::from_secs(2),
                    exit_deadline: Duration::from_secs(2),
                    exit_poll: Duration::from_millis(20),
                    ..Default::default()
                })
                .with_session_pool_policy(hylla_ingest::SessionPoolPolicy {
                    idle_timeout: Duration::ZERO,
                    max_idle: 0,
                    query_parallelism: std::num::NonZeroUsize::MIN,
                    query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
                }),
        );
    let artifact = ArtifactRef::new("example/content-restate", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let s1 = Snapshot::committed(1).unwrap();
    let s2 = Snapshot::committed(2).unwrap();
    let s3 = Snapshot::committed(3).unwrap();
    pipeline
        .ingest(&root, artifact.clone(), s1)
        .await
        .expect("baseline ingest");
    let mut baseline_inputs: Vec<_> = history
        .lock()
        .expect("provider log")
        .iter()
        .flat_map(|call| {
            assert_eq!(
                call.model,
                testing::MODEL,
                "exact declared model on every request"
            );
            call.inputs.clone()
        })
        .collect();
    // Independent literal multiset: no planner, locator, split or fingerprint oracle.
    let mut expected_baseline = vec![
        RESTATE_MANIFEST.to_owned(),
        "pub fn caller() -> i32 {\n    callee::target()\n}".to_owned(),
        "pub fn target() -> i32 {\n    1\n}".to_owned(),
        "pub fn sibling() -> i32 {\n    9\n}".to_owned(),
    ];
    baseline_inputs.sort();
    expected_baseline.sort();
    assert_eq!(
        baseline_inputs, expected_baseline,
        "complete baseline eligibility ledger; containers without summaries send no content"
    );
    let baseline = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(s1)),
                ..Default::default()
            },
            std::num::NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .expect("baseline nodes");
    assert!(!baseline.truncated);
    let function_id = |name: &str| {
        baseline
            .items
            .iter()
            .find(|node| node.core.kind.as_str() == "code.function_item" && node.core.name == name)
            .expect("named baseline function")
            .core
            .id
            .clone()
    };
    let caller = function_id("caller");
    let target = function_id("target");
    let sibling = function_id("sibling");
    let manifest = hylla_model::NodeIdBuilder::new(&artifact)
        .segment("Cargo.toml")
        .build();
    let baseline_vectors = storage
        .embedding_rows_snapshot(&scope)
        .await
        .expect("baseline physical vectors");
    let eligible = [
        (&manifest, RESTATE_MANIFEST),
        (&caller, "pub fn caller() -> i32 {\n    callee::target()\n}"),
        (&target, "pub fn target() -> i32 {\n    1\n}"),
        (&sibling, "pub fn sibling() -> i32 {\n    9\n}"),
    ];
    assert_eq!(
        baseline_vectors.len(),
        eligible.len(),
        "complete vector ledger, with no summary facets or extra owners"
    );
    let mut expected_vectors = Vec::new();
    for (id, literal) in eligible {
        let rows: Vec<_> = baseline_vectors
            .iter()
            .filter(|row| &row.node_id == id)
            .collect();
        assert_eq!(
            rows.len(),
            1,
            "one physical vector for each independently named eligible owner: {id}"
        );
        let row = rows[0];
        assert!(!row.uuid.is_empty());
        expected_vectors.push(hylla_storage_sqlite::test_support::EmbeddingRowSnapshot {
            scope: scope.clone(),
            node_id: id.clone(),
            facet: hylla_model::EmbeddingFacet::Content,
            uuid: row.uuid.clone(),
            version_start: s1,
            version_end: None,
            embedding: restate_vector_bytes(literal),
        });
    }
    let vector_uuids: std::collections::HashSet<_> =
        baseline_vectors.iter().map(|row| &row.uuid).collect();
    assert_eq!(
        vector_uuids.len(),
        eligible.len(),
        "distinct physical vector identities"
    );
    sort_restate_vectors(&mut expected_vectors);
    assert_eq!(
        baseline_vectors, expected_vectors,
        "exact baseline ownership, facet, window and little-endian vector bytes"
    );
    let baseline_edges: Vec<hylla_model::Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("real LSP edges");
    assert!(
        baseline_edges.iter().any(|edge| edge.from == caller
            && edge.to == target
            && edge.relation_kind.as_deref() == Some("calls")
            && edge.algo_provenance.as_str() == "lsp.call_hierarchy@0.1.0"),
        "baseline caller-to-target edge must come from rust-analyzer"
    );
    let baseline_calls = storage
        .edge_windows(&scope, &caller, &target, "depends_on", Some("calls"))
        .await
        .expect("baseline call windows");
    assert_eq!(baseline_calls.len(), 1);
    let baseline_call_uuid = baseline_calls[0].uuid.clone();
    let mut baseline_windows = Vec::new();
    for id in [&caller, &target, &sibling] {
        let windows = storage
            .node_windows(&scope, id)
            .await
            .expect("baseline windows");
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].start.snapshot, s1);
        assert!(windows[0].end.is_none());
        baseline_windows.push(windows[0].uuid.clone());
    }
    let request_count = history.lock().expect("provider log").len();
    pipeline
        .ingest(&root, artifact.clone(), s2)
        .await
        .expect("accepted unchanged forward ingest");
    assert_eq!(
        history.lock().expect("provider log").len(),
        request_count,
        "unchanged control must send no provider inputs"
    );
    for (id, uuid) in [&caller, &target, &sibling]
        .into_iter()
        .zip(&baseline_windows)
    {
        let windows = storage
            .node_windows(&scope, id)
            .await
            .expect("control windows");
        assert_eq!(windows.len(), 1);
        assert_eq!(&windows[0].uuid, uuid);
        assert_eq!(windows[0].start.snapshot, s1);
        assert!(windows[0].end.is_none());
    }
    assert_eq!(
        storage
            .embedding_rows_snapshot(&scope)
            .await
            .expect("unchanged physical vectors"),
        baseline_vectors,
        "unchanged control preserves every UUID, window, facet, owner and byte"
    );
    std::fs::write(root.join("src/callee.rs"), changed_file).expect("one literal file mutation");
    pipeline
        .ingest(&root, artifact, s3)
        .await
        .expect("changed ingest under the same declaration");
    let delta: Vec<_> = history.lock().expect("provider log")[request_count..]
        .iter()
        .flat_map(|call| {
            assert_eq!(call.model, testing::MODEL);
            call.inputs.clone()
        })
        .collect();
    assert_eq!(
        delta,
        vec![expected_delta.to_owned()],
        "only the changed or new function embeds, once; untouched file neighbours never restate"
    );
    for (index, id) in [&caller, &target, &sibling].into_iter().enumerate() {
        let windows = storage
            .node_windows(&scope, id)
            .await
            .expect("mutation windows");
        let target_changed = index == 1 && !matches!(edit, ContentRestateEdit::Insert);
        if target_changed {
            assert_eq!(windows.len(), 2, "only changed target re-versions");
            let old = windows
                .iter()
                .find(|window| window.uuid == baseline_windows[index])
                .expect("historical target");
            assert_eq!(old.end.as_ref().map(|end| end.snapshot), Some(s3));
            let new = windows
                .iter()
                .find(|window| window.end.is_none())
                .expect("current target");
            assert_ne!(new.uuid, old.uuid);
            assert_eq!(new.start.snapshot, s3);
        } else {
            assert_eq!(
                windows.len(),
                1,
                "unchanged function keeps its complete window"
            );
            assert_eq!(windows[0].uuid, baseline_windows[index]);
            assert_eq!(windows[0].start.snapshot, s1);
            assert!(windows[0].end.is_none());
        }
    }
    let current = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            std::num::NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .expect("current nodes");
    assert!(!current.truncated);
    let changed = current
        .items
        .iter()
        .find(|node| {
            node.core.kind.as_str() == "code.function_item" && node.core.name == changed_name
        })
        .expect("changed or inserted function");
    if matches!(edit, ContentRestateEdit::Insert) {
        assert!(
            !baseline
                .items
                .iter()
                .any(|node| node.core.id == changed.core.id)
        );
        let windows = storage
            .node_windows(&scope, &changed.core.id)
            .await
            .expect("inserted windows");
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].start.snapshot, s3);
        assert!(windows[0].end.is_none());
    }
    let mutation_vectors = storage
        .embedding_rows_snapshot(&scope)
        .await
        .expect("mutation physical vector history");
    let changed_vectors: Vec<_> = mutation_vectors
        .iter()
        .filter(|row| row.node_id == changed.core.id && row.version_end.is_none())
        .collect();
    assert_eq!(
        changed_vectors.len(),
        1,
        "one current vector owned by the changed or inserted function"
    );
    let new_uuid = &changed_vectors[0].uuid;
    assert!(!new_uuid.is_empty());
    assert!(
        baseline_vectors.iter().all(|row| &row.uuid != new_uuid),
        "mutation vector has a fresh identity, distinct from all baseline rows"
    );
    if !matches!(edit, ContentRestateEdit::Insert) {
        let old = expected_vectors
            .iter_mut()
            .find(|row| row.node_id == target)
            .expect("independently named baseline target vector");
        assert_ne!(
            old.embedding,
            restate_vector_bytes(expected_delta),
            "mutation distinguishes the literal vector oracle"
        );
        old.version_end = Some(s3);
    }
    expected_vectors.push(hylla_storage_sqlite::test_support::EmbeddingRowSnapshot {
        scope: scope.clone(),
        node_id: changed.core.id.clone(),
        facet: hylla_model::EmbeddingFacet::Content,
        uuid: new_uuid.clone(),
        version_start: s3,
        version_end: None,
        embedding: restate_vector_bytes(expected_delta),
    });
    sort_restate_vectors(&mut expected_vectors);
    assert_eq!(
        mutation_vectors, expected_vectors,
        "complete physical history: only the changed target closes; retained owners keep exact UUIDs, windows and bytes; no summary facets or extra vectors"
    );
    if matches!(edit, ContentRestateEdit::Insert) {
        for pin in [s1, s2] {
            assert!(
                matches!(storage.get_node_at(&scope, &changed.core.id, pin).await,
                Err(hylla_storage_sqlite::SqliteError::NodeNotFound { scope: missing_scope, id })
                    if missing_scope == scope && id == changed.core.id),
                "inserted function must not exist before its insertion"
            );
        }
    }
    let baseline_target = "pub fn target() -> i32 {\n    1\n}";
    let current_target = if matches!(edit, ContentRestateEdit::Insert) {
        baseline_target
    } else {
        expected_delta
    };
    for (id, path, baseline_file, current_file, baseline_text, current_text) in [
        (
            &caller,
            "src/lib.rs",
            RESTATE_CALLER_FILE,
            RESTATE_CALLER_FILE,
            "pub fn caller() -> i32 {\n    callee::target()\n}",
            "pub fn caller() -> i32 {\n    callee::target()\n}",
        ),
        (
            &target,
            "src/callee.rs",
            RESTATE_CALLEE_FILE,
            changed_file,
            baseline_target,
            current_target,
        ),
        (
            &sibling,
            "src/callee.rs",
            RESTATE_CALLEE_FILE,
            changed_file,
            "pub fn sibling() -> i32 {\n    9\n}",
            "pub fn sibling() -> i32 {\n    9\n}",
        ),
    ] {
        for pin in [s1, s2] {
            let historical = storage
                .get_node_at(&scope, id, pin)
                .await
                .expect("pinned function");
            assert_content_restate_readback(&historical, path, baseline_file, baseline_text);
        }
        let pinned_current = storage
            .get_node_at(&scope, id, s3)
            .await
            .expect("mutation pin");
        assert_content_restate_readback(&pinned_current, path, current_file, current_text);
        let open = storage.get_node(&scope, id).await.expect("open function");
        assert_content_restate_readback(&open, path, current_file, current_text);
    }
    if matches!(edit, ContentRestateEdit::Insert) {
        assert_content_restate_readback(changed, "src/callee.rs", changed_file, expected_delta);
        let pinned = storage
            .get_node_at(&scope, &changed.core.id, s3)
            .await
            .expect("pinned insertion");
        assert_content_restate_readback(&pinned, "src/callee.rs", changed_file, expected_delta);
    }
    for pin in [s1, s2, s3] {
        let edges: Vec<hylla_model::Edge> = storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(pin)),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("pinned call provenance");
        let calls: Vec<_> = edges
            .iter()
            .filter(|edge| {
                edge.from == caller
                    && edge.to == target
                    && edge.relation_kind.as_deref() == Some("calls")
            })
            .collect();
        assert_eq!(calls.len(), 1, "one call at each temporal pin");
        assert_eq!(
            calls[0].algo_provenance.as_str(),
            "lsp.call_hierarchy@0.1.0"
        );
    }
    let calls = storage
        .edge_windows(&scope, &caller, &target, "depends_on", Some("calls"))
        .await
        .expect("incident call windows");
    if matches!(edit, ContentRestateEdit::Insert) {
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].uuid, baseline_call_uuid);
        assert_eq!(calls[0].start.snapshot, s1);
        assert!(calls[0].end.is_none());
    } else {
        assert_eq!(calls.len(), 2);
        let historical = calls
            .iter()
            .find(|edge| edge.uuid == baseline_call_uuid)
            .expect("original call edge UUID remains historical");
        assert_eq!(historical.start.snapshot, s1);
        assert_eq!(historical.end.as_ref().map(|end| end.snapshot), Some(s3));
        let current_call = calls
            .iter()
            .find(|edge| edge.end.is_none())
            .expect("current call edge");
        assert_ne!(current_call.uuid, baseline_call_uuid);
        assert_eq!(current_call.start.snapshot, s3);
        assert!(calls.iter().any(|edge| edge.start.snapshot == s1
            && edge.end.as_ref().map(|end| end.snapshot) == Some(s3)));
        assert!(
            calls
                .iter()
                .any(|edge| edge.start.snapshot == s3 && edge.end.is_none())
        );
    }
    assert!(
        open_edge_endpoint_violations(&storage, &scope)
            .await
            .is_empty()
    );
}

/// Only retention fields reach test output; provider payloads stay outside the sink.
struct RetentionDiagnostics;

impl tracing::Subscriber for RetentionDiagnostics {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        metadata.target() == "hylla_ingest::retention_diagnostics"
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        if !self.enabled(event.metadata()) {
            return;
        }
        let mut fields = String::new();
        event.record(
            &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                use std::fmt::Write;
                write!(&mut fields, " {}={value:?};", field.name()).unwrap();
            },
        );
        eprintln!("retention_diagnostics{fields}");
    }
}

#[tokio::test]
async fn content_restate_body_edit_embeds_only_target() {
    use tracing::instrument::WithSubscriber;
    content_restate_case(ContentRestateEdit::Body)
        .with_subscriber(RetentionDiagnostics)
        .await;
}

#[tokio::test]
async fn content_restate_insertion_preserves_shifted_sibling() {
    use tracing::instrument::WithSubscriber;
    content_restate_case(ContentRestateEdit::Insert)
        .with_subscriber(RetentionDiagnostics)
        .await;
}

#[tokio::test]
async fn content_restate_comment_edit_embeds_only_target() {
    use tracing::instrument::WithSubscriber;
    content_restate_case(ContentRestateEdit::Comment)
        .with_subscriber(RetentionDiagnostics)
        .await;
}

#[tokio::test]
async fn edge_only_unchanged_caller_reexport_switch_preserves_node_window() {
    use std::{num::NonZeroU32, time::Duration};

    use futures::TryStreamExt;
    use hylla_model::{Edge, EdgeFamily, EdgeQuery, NodeQuery, Scope, SnapshotPredicate};

    const MANIFEST: &str = "[package]\nname = \"edge_only_reexport\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n";
    const CALLER_FILE: &str =
        "pub mod targets;\npub mod route;\npub fn caller() -> i32 {\n    route::selected()\n}\n";
    const CALLER: &str = "pub fn caller() -> i32 {\n    route::selected()\n}";
    const TARGETS: &str = "pub fn old_target() -> i32 { 11 }\npub fn new_target() -> i32 { 22 }\n";
    const OLD_ROUTE: &str = "pub use crate::targets::old_target as selected;\n";
    const NEW_ROUTE: &str = "pub use crate::targets::new_target as selected;\n";

    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let repo = TempDir::new().expect("fresh corpus");
    let root = utf8_root(&repo);
    let workspace = TempDir::new().expect("private LSP workspace");
    std::fs::create_dir(root.join("src")).expect("source directory");
    for (path, source) in [
        ("Cargo.toml", MANIFEST),
        ("src/lib.rs", CALLER_FILE),
        ("src/targets.rs", TARGETS),
        ("src/route.rs", OLD_ROUTE),
    ] {
        std::fs::write(root.join(path), source).expect("literal baseline fixture");
    }
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_content_embedding(testing::content_embedding_runtime())
        .with_embedding_units(testing::shipped_embedding_units())
        .with_language_servers(
            testing::rust_analyzer()
                .with_language_requirements([("rust".to_owned(), true), ("toml".to_owned(), false)])
                .in_workspace_root(utf8_root(&workspace))
                .with_session_bounds(hylla_ingest::SessionBounds {
                    initialize_timeout: Duration::from_secs(60),
                    call_timeout: Duration::from_secs(10),
                    ready_deadline: Duration::from_secs(120),
                    ready_retry: Duration::from_millis(50),
                    query_deadline: Duration::from_secs(10),
                    query_retry: Duration::from_millis(50),
                    ..Default::default()
                })
                .with_session_pool_policy(hylla_ingest::SessionPoolPolicy {
                    idle_timeout: Duration::ZERO,
                    max_idle: 0,
                    query_parallelism: std::num::NonZeroUsize::MIN,
                    query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
                }),
        );
    let artifact = ArtifactRef::new("example/edge-only-reexport", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let s1 = Snapshot::committed(1).unwrap();
    let s2 = Snapshot::committed(2).unwrap();
    let s3 = Snapshot::committed(3).unwrap();
    pipeline
        .ingest(&root, artifact.clone(), s1)
        .await
        .expect("accepted real-LSP baseline");
    let baseline = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .expect("complete baseline nodes");
    assert!(!baseline.truncated);
    let mut functions: Vec<_> = baseline
        .items
        .iter()
        .filter(|node| node.core.kind.as_str() == "code.function_item")
        .map(|node| node.core.name.as_str())
        .collect();
    functions.sort();
    assert_eq!(functions, ["caller", "new_target", "old_target"]);
    let named = |name: &str| {
        baseline
            .items
            .iter()
            .find(|node| node.core.kind.as_str() == "code.function_item" && node.core.name == name)
            .expect("independent named function")
            .core
            .id
            .clone()
    };
    let caller = named("caller");
    let old_target = named("old_target");
    let new_target = named("new_target");
    assert_ne!(old_target, new_target);
    let original = storage
        .get_node(&scope, &caller)
        .await
        .expect("baseline caller");
    assert_content_restate_readback(&original, "src/lib.rs", CALLER_FILE, CALLER);
    let original_windows = storage
        .node_windows(&scope, &caller)
        .await
        .expect("baseline caller history");
    assert_eq!(original_windows.len(), 1);
    assert_eq!(original_windows[0].start.snapshot, s1);
    assert!(original_windows[0].end.is_none());
    let original_uuid = original_windows[0].uuid.clone();
    let baseline_edges: Vec<Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("baseline call hierarchy");
    let baseline_calls: Vec<_> = baseline_edges
        .iter()
        .filter(|edge| edge.from == caller && edge.relation_kind.as_deref() == Some("calls"))
        .collect();
    assert_eq!(
        baseline_calls.len(),
        1,
        "re-export resolves to exactly one real target"
    );
    assert_eq!(baseline_calls[0].to, old_target);
    assert_eq!(baseline_calls[0].edge_family, EdgeFamily::DependsOn);
    assert_eq!(
        baseline_calls[0].algo_provenance.as_str(),
        "lsp.call_hierarchy@0.1.0"
    );
    let baseline_call_windows = storage
        .edge_windows(&scope, &caller, &old_target, "depends_on", Some("calls"))
        .await
        .expect("baseline call UUID");
    assert_eq!(baseline_call_windows.len(), 1);
    let baseline_call_uuid = baseline_call_windows[0].uuid.clone();

    pipeline
        .ingest(&root, artifact.clone(), s2)
        .await
        .expect("accepted identical replay");
    let replay_windows = storage
        .node_windows(&scope, &caller)
        .await
        .expect("replay caller history");
    assert_eq!(replay_windows.len(), 1);
    assert_eq!(replay_windows[0].uuid, original_uuid);
    assert_eq!(replay_windows[0].start.snapshot, s1);
    assert!(replay_windows[0].end.is_none());
    let replay_call_windows = storage
        .edge_windows(&scope, &caller, &old_target, "depends_on", Some("calls"))
        .await
        .expect("replay call history");
    assert_eq!(replay_call_windows.len(), 1);
    assert_eq!(replay_call_windows[0].uuid, baseline_call_uuid);
    assert_eq!(replay_call_windows[0].start.snapshot, s1);
    assert!(replay_call_windows[0].end.is_none());

    // Only name resolution changes; the caller's entire file and both targets stay fixed.
    assert_eq!(OLD_ROUTE.len(), NEW_ROUTE.len());
    std::fs::write(root.join("src/route.rs"), NEW_ROUTE).expect("switch the re-export only");
    assert_eq!(
        std::fs::read(root.join("src/lib.rs")).unwrap(),
        CALLER_FILE.as_bytes()
    );
    assert_eq!(
        std::fs::read(root.join("src/targets.rs")).unwrap(),
        TARGETS.as_bytes()
    );
    pipeline
        .ingest(&root, artifact, s3)
        .await
        .expect("accepted re-export transition");

    // Prove the LSP transition before the node-window assertion can claim this red.
    for (pin, expected) in [(s1, &old_target), (s2, &old_target), (s3, &new_target)] {
        let edges: Vec<Edge> = storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(pin)),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("drained pinned edge set");
        let calls: Vec<_> = edges
            .iter()
            .filter(|edge| edge.from == caller && edge.relation_kind.as_deref() == Some("calls"))
            .collect();
        assert_eq!(calls.len(), 1, "exact caller endpoint set at {pin:?}");
        assert_eq!(&calls[0].to, expected);
        assert_eq!(calls[0].edge_family, EdgeFamily::DependsOn);
        assert_eq!(
            calls[0].algo_provenance.as_str(),
            "lsp.call_hierarchy@0.1.0"
        );
        let node = storage
            .get_node_at(&scope, &caller, pin)
            .await
            .expect("pinned unchanged caller");
        assert_content_restate_readback(&node, "src/lib.rs", CALLER_FILE, CALLER);
        assert_eq!(
            node.core.locator, original.core.locator,
            "geometry, region and whole-file hashes stay identical; this is not file drift"
        );
    }
    let current = storage
        .get_node(&scope, &caller)
        .await
        .expect("HEAD caller");
    assert_content_restate_readback(&current, "src/lib.rs", CALLER_FILE, CALLER);
    assert_eq!(current.core.locator, original.core.locator);
    let head_edges: Vec<Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("HEAD edge set");
    let head_calls: Vec<_> = head_edges
        .iter()
        .filter(|edge| edge.from == caller && edge.relation_kind.as_deref() == Some("calls"))
        .collect();
    assert_eq!(head_calls.len(), 1);
    assert_eq!(head_calls[0].to, new_target);
    assert_eq!(
        head_calls[0].algo_provenance.as_str(),
        "lsp.call_hierarchy@0.1.0"
    );

    let history: Vec<Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::AtOrAfter(s1)),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("full history from baseline opening, not transition");
    let calls: Vec<_> = history
        .iter()
        .filter(|edge| edge.from == caller && edge.relation_kind.as_deref() == Some("calls"))
        .collect();
    assert_eq!(
        calls.len(),
        2,
        "one retired old call and one current new call, no replay churn"
    );
    let old = calls
        .iter()
        .find(|edge| edge.to == old_target)
        .expect("old call remains historical");
    let new = calls
        .iter()
        .find(|edge| edge.to == new_target)
        .expect("new call opens");
    assert_eq!(old.version.version_start, s1);
    assert_eq!(old.version.version_end, Some(s3));
    assert_eq!(new.version.version_start, s3);
    assert_eq!(new.version.version_end, None);
    for edge in &calls {
        assert_eq!(edge.algo_provenance.as_str(), "lsp.call_hierarchy@0.1.0");
    }
    let old_windows = storage
        .edge_windows(&scope, &caller, &old_target, "depends_on", Some("calls"))
        .await
        .expect("complete old edge UUID history");
    let new_windows = storage
        .edge_windows(&scope, &caller, &new_target, "depends_on", Some("calls"))
        .await
        .expect("complete new edge UUID history");
    assert_eq!(old_windows.len(), 1);
    assert_eq!(old_windows[0].uuid, baseline_call_uuid);
    assert_eq!(old_windows[0].start.snapshot, s1);
    assert_eq!(
        old_windows[0].end.as_ref().map(|end| end.snapshot),
        Some(s3)
    );
    assert_eq!(new_windows.len(), 1);
    assert_ne!(new_windows[0].uuid, baseline_call_uuid);
    assert_eq!(new_windows[0].start.snapshot, s3);
    assert!(new_windows[0].end.is_none());

    let windows = storage
        .node_windows(&scope, &caller)
        .await
        .expect("complete caller UUID history");
    assert_eq!(
        windows.len(),
        1,
        "changed outbound resolution must not re-version byte-identical caller via same_outbound or whole-file coupling"
    );
    assert_eq!(windows[0].uuid, original_uuid);
    assert_eq!(windows[0].start.snapshot, s1);
    assert!(windows[0].end.is_none());
}

#[derive(Clone, Copy)]
enum RetainedCallerRoute {
    Full,
    Update,
}

impl RetainedCallerRoute {
    fn name(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Update => "update",
        }
    }
}

/// A newer row at the same path must not hide an edge's closed endpoint generation.
async fn open_edge_endpoint_violations(
    storage: &SqliteStorage,
    scope: &hylla_model::Scope,
) -> Vec<(
    hylla_model::NodeId,
    hylla_model::NodeId,
    hylla_model::NodeId,
)> {
    use futures::TryStreamExt;
    use hylla_model::EdgeQuery;

    let edges: Vec<hylla_model::Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("open edges");
    assert!(!edges.is_empty(), "endpoint oracle must read an open edge");
    let mut violations = Vec::new();
    for edge in edges {
        for endpoint in [&edge.from, &edge.to] {
            let windows = storage
                .node_windows(scope, endpoint)
                .await
                .expect("endpoint windows");
            let endpoint_at_open = windows.iter().find(|window| {
                window.start.snapshot <= edge.version.version_start
                    && window
                        .end
                        .as_ref()
                        .is_none_or(|end| edge.version.version_start < end.snapshot)
            });
            if endpoint_at_open.is_none_or(|window| window.end.is_some()) {
                violations.push((edge.from.clone(), edge.to.clone(), endpoint.clone()));
            }
        }
    }
    violations
}

async fn retained_caller_reversioned_target_case(route: RetainedCallerRoute) {
    use hylla_model::{NodeQuery, Scope, SnapshotPredicate};

    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let repo = TempDir::new().expect("tempdir");
    let root = utf8_root(&repo);
    let workspace_dir = TempDir::new().expect("workspace tempdir");
    let workspace = utf8_root(&workspace_dir);
    let pipeline = embedding_pipeline(storage.clone(), blobs).with_language_servers(
        testing::rust_analyzer()
            .in_workspace_root(workspace.clone())
            .with_session_bounds(hylla_ingest::SessionBounds {
                initialize_timeout: std::time::Duration::from_secs(60),
                call_timeout: std::time::Duration::from_secs(10),
                rename_deadline: std::time::Duration::from_secs(10),
                rename_retry: std::time::Duration::from_millis(50),
                query_deadline: std::time::Duration::from_secs(10),
                query_retry: std::time::Duration::from_millis(50),
                ready_deadline: std::time::Duration::from_secs(120),
                ready_retry: std::time::Duration::from_millis(50),
                shutdown_timeout: std::time::Duration::from_secs(2),
                exit_deadline: std::time::Duration::from_secs(2),
                exit_poll: std::time::Duration::from_millis(20),
                ..Default::default()
            })
            .with_session_pool_policy(hylla_ingest::SessionPoolPolicy {
                idle_timeout: std::time::Duration::ZERO,
                max_idle: 0,
                query_parallelism: std::num::NonZeroUsize::MIN,
                query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
            }),
    );
    std::fs::create_dir(root.join("src")).expect("src dir");
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"edge_lock\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .expect("manifest");
    std::fs::write(
        root.join("src/lib.rs"),
        "mod callee;\nuse std::mem::take;\nuse callee::bar;\npub fn drain(values: &mut Vec<i32>) -> Vec<i32> {\n    take(values)\n}\npub fn foo() -> i32 {\n    bar()\n}\n",
    )
    .expect("caller file");
    std::fs::write(
        root.join("src/callee.rs"),
        "pub fn bar() -> i32 {\n    2\n}\n",
    )
    .expect("callee file");
    let artifact =
        ArtifactRef::new(format!("github.com/me/edge-{}", route.name()), "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    async fn call_windows(
        storage: &SqliteStorage,
        scope: &Scope,
        from: &hylla_model::NodeId,
        to: &hylla_model::NodeId,
    ) -> Vec<hylla_storage::RowWindowTimes> {
        storage
            .edge_windows(scope, from, to, "depends_on", Some("calls"))
            .await
            .expect("call edge windows")
    }
    let (s1, s2) = (
        Snapshot::committed(1).unwrap(),
        Snapshot::committed(2).unwrap(),
    );
    pipeline
        .ingest(&root, artifact.clone(), s1)
        .await
        .expect("seed caller and callee");
    let at_s1 = NodeQuery {
        scope: Some(scope.clone()),
        snapshot: Some(SnapshotPredicate::at(s1)),
        ..Default::default()
    };
    let old_nodes = storage
        .nodes_page(at_s1, std::num::NonZeroU32::new(100).unwrap(), None)
        .await
        .expect("snapshot-one nodes");
    assert!(!old_nodes.truncated);
    let caller_id = old_nodes
        .items
        .iter()
        .find(|node| {
            node.core.name == "foo"
                && node
                    .core
                    .locator
                    .as_ref()
                    .is_some_and(|locator| locator.file_path == "src/lib.rs")
        })
        .expect("caller function in its own file")
        .core
        .id
        .clone();
    let callee_id = old_nodes
        .items
        .iter()
        .find(|node| {
            node.core.name == "bar"
                && node
                    .core
                    .locator
                    .as_ref()
                    .is_some_and(|locator| locator.file_path == "src/callee.rs")
        })
        .expect("callee function in its own file")
        .core
        .id
        .clone();
    let old_windows = storage
        .node_windows(&scope, &caller_id)
        .await
        .expect("caller windows");
    let old_caller = old_windows[0].uuid.clone();
    let old_windows = storage
        .node_windows(&scope, &callee_id)
        .await
        .expect("callee windows");
    let old_callee = old_windows[0].uuid.clone();
    let old_edge = call_windows(&storage, &scope, &caller_id, &callee_id).await;
    assert_eq!(old_edge.len(), 1, "one caller-to-callee edge");
    let old_edge_uuid = old_edge[0].uuid.clone();

    std::fs::write(
        repo.path().join("src/callee.rs"),
        "pub fn bar() -> i32 {\n    3\n}\n",
    )
    .expect("edit only the callee declaration");
    if matches!(route, RetainedCallerRoute::Full) {
        let pipeline =
            IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blob_store().0)
                .with_content_embedding(testing::content_embedding_runtime_for_model(
                    "full-route-model",
                ))
                .with_embedding_units(testing::shipped_embedding_units())
                .with_language_servers(testing::serverless_languages())
                .with_language_servers(
                    testing::rust_analyzer()
                        .in_workspace_root(workspace.clone())
                        .with_session_bounds(hylla_ingest::SessionBounds {
                            initialize_timeout: std::time::Duration::from_secs(60),
                            call_timeout: std::time::Duration::from_secs(10),
                            rename_deadline: std::time::Duration::from_secs(10),
                            rename_retry: std::time::Duration::from_millis(50),
                            query_deadline: std::time::Duration::from_secs(10),
                            query_retry: std::time::Duration::from_millis(50),
                            ready_deadline: std::time::Duration::from_secs(120),
                            ready_retry: std::time::Duration::from_millis(50),
                            shutdown_timeout: std::time::Duration::from_secs(2),
                            exit_deadline: std::time::Duration::from_secs(2),
                            exit_poll: std::time::Duration::from_millis(20),
                            ..Default::default()
                        })
                        .with_session_pool_policy(hylla_ingest::SessionPoolPolicy {
                            idle_timeout: std::time::Duration::ZERO,
                            max_idle: 0,
                            query_parallelism: std::num::NonZeroUsize::MIN,
                            query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
                        }),
                );
        let full = pipeline
            .ingest(&root, artifact.clone(), s2)
            .await
            .expect("full restatement");
        assert_eq!(full.unchanged.nodes, 0);
    } else {
        pipeline
            .ingest(&root, artifact.clone(), s2)
            .await
            .expect("re-ingest changed callee");
    }

    let new_nodes = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            std::num::NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .expect("open nodes");
    assert!(!new_nodes.truncated);
    if matches!(route, RetainedCallerRoute::Update) {
        let caller_at = |nodes: &[hylla_model::Node]| {
            nodes
                .iter()
                .find(|node| node.core.id == caller_id)
                .expect("the same caller path identity remains present")
                .core
                .locator
                .clone()
                .expect("caller carries persisted file identity")
        };
        let before = caller_at(&old_nodes.items);
        let after = caller_at(&new_nodes.items);
        assert_eq!(before.file_path, Utf8PathBuf::from("src/lib.rs"));
        assert_eq!(after, before, "caller file hashes and span stay identical");
        let callee_at = |nodes: &[hylla_model::Node]| {
            nodes
                .iter()
                .find(|node| node.core.id == callee_id)
                .expect("callee path identity remains present")
                .core
                .locator
                .clone()
                .expect("callee carries persisted file identity")
        };
        assert_ne!(
            callee_at(&old_nodes.items).file_raw_hash,
            callee_at(&new_nodes.items).file_raw_hash,
            "the edited callee must not retain its old file-byte identity"
        );
        // A dependent's file-byte identity can survive while its row UUID changes.
    }
    let new_caller = storage
        .node_windows(&scope, &caller_id)
        .await
        .expect("caller windows")
        .into_iter()
        .find(|window| window.end.is_none())
        .expect("open caller")
        .uuid;
    let new_callee = storage
        .node_windows(&scope, &callee_id)
        .await
        .expect("callee windows")
        .into_iter()
        .find(|window| window.end.is_none())
        .expect("open callee")
        .uuid;
    assert_ne!(
        old_callee, new_callee,
        "callee UUID changes at snapshot two"
    );
    for (id, old_uuid, new_uuid) in [
        (&caller_id, &old_caller, &new_caller),
        (&callee_id, &old_callee, &new_callee),
    ] {
        let windows = storage
            .node_windows(&scope, id)
            .await
            .expect("node windows");
        let old = windows
            .iter()
            .find(|w| &w.uuid == old_uuid)
            .expect("old window");
        let new = windows
            .iter()
            .find(|w| &w.uuid == new_uuid)
            .expect("new window");
        if old_uuid == new_uuid {
            assert_eq!(windows.len(), 1, "kept caller has one generation");
            assert_eq!(old.start.snapshot, s1);
            assert!(old.end.is_none());
        } else {
            assert_eq!(old.end.as_ref().map(|end| end.snapshot), Some(s2));
            assert_eq!(new.start.snapshot, s2);
            assert!(new.end.is_none());
        }
    }

    let calls = call_windows(&storage, &scope, &caller_id, &callee_id).await;
    let old = calls
        .iter()
        .find(|edge| edge.uuid == old_edge_uuid)
        .expect("old call generation");
    assert_eq!(old.end.as_ref().map(|end| end.snapshot), Some(s2));
    let replacement = calls
        .iter()
        .find(|edge| edge.start.snapshot == s2 && edge.end.is_none())
        .expect("replacement call generation");
    assert_ne!(replacement.uuid, old_edge_uuid);
    for endpoint in [&caller_id, &callee_id] {
        let windows = storage
            .node_windows(&scope, endpoint)
            .await
            .expect("endpoint windows");
        assert!(
            windows.iter().any(|window| window.end.is_none()),
            "open edge endpoint {endpoint} has no open generation"
        );
    }

    assert_eq!(
        open_edge_endpoint_violations(&storage, &scope).await,
        Vec::new(),
        "every open edge must retain the endpoint generations at which it opened"
    );
    if matches!(route, RetainedCallerRoute::Update) {
        assert_eq!(
            old_caller, new_caller,
            "kept-caller prerequisite: identical caller bytes must retain the caller generation; endpoint and history assertions passed, but this sample cannot prove a kept-caller edge defect"
        );
    } else {
        assert_ne!(
            old_caller, new_caller,
            "full restatement re-versions caller"
        );
    }
}

#[tokio::test]
async fn open_edge_endpoint_oracle_rejects_a_closed_only_endpoint() {
    use futures::TryStreamExt;
    use hylla_model::{ChangeSet, EdgeQuery, NodeQuery, Scope};

    let source = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let repo = fixture_repo();
    let artifact = ArtifactRef::new("example/closed-endpoint-oracle", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let s1 = Snapshot::committed(1).unwrap();
    let s2 = Snapshot::committed(2).unwrap();
    embedding_pipeline(source.clone(), blobs)
        .ingest(&utf8_root(&repo), artifact, s1)
        .await
        .expect("real bage fixture");
    let edges: Vec<hylla_model::Edge> = source
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("fixture edges");
    let edge = edges
        .into_iter()
        .find(|edge| edge.from != edge.to)
        .expect("fixture has a non-self containment edge");
    let nodes = source
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            std::num::NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .expect("bage nodes");
    assert!(!nodes.truncated);
    let pair: Vec<_> = nodes
        .items
        .into_iter()
        .filter(|node| node.core.id == edge.from || node.core.id == edge.to)
        .collect();
    assert_eq!(pair.len(), 2, "both real endpoints must be present");
    for (closed_endpoint, replacement) in [
        (None, false),
        (Some(&edge.from), false),
        (Some(&edge.to), false),
        (Some(&edge.from), true),
        (Some(&edge.to), true),
    ] {
        let closed_only = closed_endpoint.is_some();
        let storage = store().await;
        let mut control_nodes = pair.clone();
        if let Some(id) = closed_endpoint {
            let endpoint = control_nodes
                .iter_mut()
                .find(|node| &node.core.id == id)
                .expect("controlled endpoint");
            endpoint.version = endpoint.version.close(s2).expect("forward close");
            if replacement {
                let mut reopened = endpoint.clone();
                reopened.version = hylla_model::SnapshotWindow::open(s2);
                control_nodes.push(reopened);
            }
        }
        for node in control_nodes {
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![node],
                    edges: Vec::new(),
                })
                .await
                .expect("persist controlled endpoint window");
        }
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![edge.clone()],
            })
            .await
            .expect("persist the oracle control edge");
        let windows = storage
            .node_windows(&scope, &edge.to)
            .await
            .expect("target windows");
        assert_eq!(
            windows.len(),
            1 + usize::from(replacement && closed_endpoint == Some(&edge.to))
        );
        assert_eq!(
            windows[0].end.as_ref().map(|end| end.snapshot),
            (closed_endpoint == Some(&edge.to)).then_some(s2)
        );
        let violations = open_edge_endpoint_violations(&storage, &scope).await;
        if closed_only {
            assert_eq!(
                violations,
                vec![(
                    edge.from.clone(),
                    edge.to.clone(),
                    closed_endpoint.unwrap().clone()
                )],
                "guard must identify the edge and its closed-only endpoint"
            );
        } else {
            assert!(violations.is_empty(), "normal open endpoints must pass");
        }
    }
}

#[tokio::test]
async fn retained_caller_reversioned_target_full_route() {
    retained_caller_reversioned_target_case(RetainedCallerRoute::Full).await;
}

#[tokio::test]
async fn retained_caller_reversioned_target_update_route() {
    retained_caller_reversioned_target_case(RetainedCallerRoute::Update).await;
}

#[tokio::test]
async fn ingest_pipeline_ingests_a_real_multi_lang_fixture_repo_with_non_zero_counts() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    // No native pdfium library is bound in this test — `None` here proves a
    // code+markdown-only repo ingests without one (SPEC "no doc loader
    // configured" -> reported skip, not a hard failure, and this fixture has
    // no PDF/EPUB to even trigger that path).
    let pipeline = embedding_pipeline(storage, blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/fixture", "main").unwrap();

    let report = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("first ingest succeeds");

    assert_eq!(report.files_walked, 3, "lib.rs, README.md, config.json");
    assert_eq!(
        report.files_ingested, 3,
        "every walked file in this fixture is bage-routed and builds cleanly"
    );
    assert_eq!(report.files_skipped, 0);
    assert!(report.skipped.is_empty());
    assert!(
        report.nodes_written > 0,
        "expected real non-zero node count, got {report:?}"
    );
    assert!(
        report.edges_written > 0,
        "expected real non-zero edge count (at least the containment tree), got {report:?}"
    );
    assert_eq!(
        report.blobs_stored, 0,
        "no doc-pipeline (PDF/EPUB) files in this fixture"
    );
    assert_eq!(
        report.windows_closed, 0,
        "first-ever ingest has no prior open window to close"
    );
}

#[tokio::test]
async fn ingest_pipeline_rejects_a_re_ingest_at_a_non_forward_version() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage, blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/fixture-forward", "main").unwrap();

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(5).unwrap())
        .await
        .expect("first ingest at committed band 5 succeeds");

    let err = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(3).unwrap())
        .await
        .expect_err("re-ingest at a lower committed band must be rejected");

    // Values are the PACKED snapshots (committed = band×SCALE), not the bare
    // band index — the forward guard reports `version.value()`.
    match err {
        IngestError::NotForward { attempted, current } => {
            assert_eq!(attempted, Snapshot::committed(3).unwrap().value());
            assert_eq!(current, Snapshot::committed(5).unwrap().value());
        }
        other => panic!("expected IngestError::NotForward, got {other:?}"),
    }
}

/// The forward-only guard must reject BEFORE any walking/building/writing —
/// proven by asserting the artifact's recorded `latest_version` is
/// unchanged after a rejected re-ingest (a partial side effect would bump it
/// or leave stray graph content behind).
#[tokio::test]
async fn rejected_reingest_is_a_pure_no_op_against_storage() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/fixture-noop", "main").unwrap();

    let first = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect("first ingest at committed band 2 succeeds");

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect_err("backward re-ingest must be rejected");

    // A FORWARD ingest after the rejected backward attempt still succeeds
    // and finds exactly the graph the first ingest wrote — every row
    // identical, so every row kept open and none written — proving the
    // rejected call left no intermediate state behind for the next valid
    // ingest to trip over.
    let third = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(3).unwrap())
        .await
        .expect("a forward ingest after a rejected backward one still succeeds");
    assert_eq!(
        (
            third.nodes_written,
            third.edges_written,
            third.windows_closed
        ),
        (0, 0, 0),
        "{third:?}"
    );
    assert_eq!(
        (third.unchanged.nodes, third.unchanged.edges),
        (first.nodes_written, first.edges_written),
        "the forward ingest found other rows than the first wrote: {third:?}"
    );
    assert_eq!(
        Storage::get_artifact(&storage, &artifact)
            .await
            .expect("artifact")
            .latest_version,
        Snapshot::committed(3).unwrap(),
        "the head advanced to the forward ingest"
    );
}

/// DL-66 ruling 2 (call-site discriminator): an out-of-band `display_name`
/// (e.g. an FE/orch rename) survives a re-ingest. The atomic band-advance
/// PRESERVES an existing row's `display_name`; the superseded blind
/// `upsert_artifact` leg clobbered it back to `artifact_id`. Reverting
/// pipeline.rs's advance call to a blind upsert MUST fail this assertion.
#[tokio::test]
async fn display_name_is_preserved_through_a_reingest() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/rename", "main").unwrap();

    // First ingest seeds the artifact row (display_name defaults to artifact_id).
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("first ingest seeds the artifact row");

    // Out-of-band rename: a human label distinct from the artifact_id.
    Storage::upsert_artifact(
        &storage,
        &artifact,
        &ArtifactMeta {
            display_name: "Human Label".to_string(),
            latest_version: Snapshot::committed(1).unwrap(),
            split_label: None,
            structural_only: false,
        },
    )
    .await
    .expect("set custom display_name");

    // Re-ingest at the next committed band must NOT clobber display_name.
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect("re-ingest at the next band");

    let meta = Storage::get_artifact(&storage, &artifact)
        .await
        .expect("artifact recorded");
    assert_eq!(
        meta.display_name, "Human Label",
        "re-ingest must preserve the out-of-band display_name, not clobber it to artifact_id"
    );
    assert_eq!(
        meta.latest_version,
        Snapshot::committed(2).unwrap(),
        "the head advanced to the re-ingest band"
    );
}

/// DL-595 item 1 on a real ingest: every node version row a real ingest
/// writes dates itself through its snapshots, with no time of its own. A
/// second ingest after an edit closes windows at its own snapshot, and the
/// closed windows read back ending then.
#[tokio::test]
async fn every_ingested_node_window_is_dated_through_its_snapshots() {
    use hylla_model::{NodeQuery, Scope};

    let db_dir = TempDir::new().expect("tempdir");
    let storage = SqliteStorage::open_local(db_dir.path().join("hylla.db"))
        .await
        .expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);
    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/dated", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let (c1, c2) = (
        Snapshot::committed(1).unwrap(),
        Snapshot::committed(2).unwrap(),
    );

    pipeline
        .ingest(&root, artifact.clone(), c1)
        .await
        .expect("first ingest");
    std::fs::write(
        repo.path().join("lib.rs"),
        "fn foo() -> i32 {\n    10\n}\n\nfn bar() -> i32 {\n    2\n}\n",
    )
    .expect("edit lib.rs");
    pipeline
        .ingest(&root, artifact.clone(), c2)
        .await
        .expect("second ingest");

    let first = storage
        .snapshot_time(&scope, c1)
        .await
        .expect("read")
        .expect("the first ingest's snapshot is dated");
    let second = storage
        .snapshot_time(&scope, c2)
        .await
        .expect("read")
        .expect("the second ingest's snapshot is dated");
    assert!(!first.backfilled && !second.backfilled);
    assert!(first.created_at <= second.created_at);

    let page = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            std::num::NonZeroU32::new(10_000).unwrap(),
            None,
        )
        .await
        .expect("open nodes");
    assert!(!page.truncated);
    assert!(!page.items.is_empty(), "the ingest wrote nodes");
    let mut closed = 0;
    let mut uuids = std::collections::HashSet::new();
    for node in &page.items {
        let windows = storage
            .node_windows(&scope, &node.core.id)
            .await
            .expect("windows");
        assert!(!windows.is_empty(), "{} has a dated window", node.core.id);
        for window in &windows {
            assert!(uuids.insert(window.uuid.clone()), "{} repeats", window.uuid);
            assert!([c1, c2].contains(&window.start.snapshot));
            if let Some(end) = &window.end {
                assert_eq!(end.created_at, second.created_at);
                closed += 1;
            }
            let by_uuid = storage
                .row_window_times(&window.uuid)
                .await
                .expect("read")
                .expect("found by its uuid");
            assert_eq!(&by_uuid, window);
        }
        assert!(
            windows.last().is_some_and(|w| w.end.is_none()),
            "HEAD is open"
        );
    }
    assert!(
        closed > 0,
        "the edit closed at least one window at the second ingest"
    );
}

/// DL-66 ruling 2 / M-D1b ruling 1 (THE CLASS discriminator): a NON-COMMITTED
/// (working-band) ingest snapshot is a TYPED [`IngestError::NonCommittedSnapshot`]
/// reject at the ingest boundary, BEFORE reconcile / walk / apply — the
/// artifact row is never seeded and no graph content lands. Reverting the
/// up-front guard would NOT let rows land on the working path (`Storage::apply`
/// itself refuses a working-band write, `reject_working_band`) — but it WOULD
/// (a) surface a generic `StorageError` instead of this typed variant, and
/// (b) run the `reconcile_working_band` WRITE before that reject, breaking the
/// pure-no-op guarantee. This test locks the typed-reject-before-any-write
/// shape; the residue-untouched ordering is locked separately by
/// `non_committed_ingest_rejects_above_reconcile`.
#[tokio::test]
async fn non_committed_snapshot_is_rejected_through_the_pipeline_before_any_write() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_language_servers(testing::serverless_languages());

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/working-band", "main").unwrap();

    // Working-band snapshot (band 1, seq 5) — off a committed boundary.
    let working = Snapshot::working(1, 5).unwrap();
    let err = pipeline
        .ingest(&root, artifact.clone(), working)
        .await
        .expect_err("a non-committed (working-band) ingest snapshot must be rejected");

    match err {
        IngestError::NonCommittedSnapshot { attempted, scale } => {
            assert_eq!(attempted, working.value());
            assert_eq!(scale, Snapshot::SCALE);
        }
        other => panic!("expected IngestError::NonCommittedSnapshot, got {other:?}"),
    }

    // Pure no-op: the pre-apply reject writes nothing, so the artifact is absent.
    let read = Storage::get_artifact(&storage, &artifact).await;
    assert!(
        matches!(read, Err(StorageError::ArtifactNotFound(_))),
        "rejected non-committed ingest must write nothing, got {read:?}"
    );
}

/// M-D1b ruling 2 (executed P1): a NEGATIVE multiple of `SCALE` is NOT a
/// committed snapshot even though `is_working()` is FALSE for it
/// (`-SCALE % SCALE == 0`). The old `if version.is_working()` guard admitted
/// it, and `Storage::apply`'s `reject_working_band` also misses it (only tests
/// `is_working`) — so a negative band would write rows uncaught. The
/// broadened `is_working() || value < 0` guard typed-rejects it up front.
#[tokio::test]
async fn negative_multiple_of_scale_is_rejected_through_the_pipeline() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_language_servers(testing::serverless_languages());

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/negative-band", "main").unwrap();

    // Band -1: a NON-negative-multiple committed shape (`is_working()` FALSE).
    let negative = Snapshot::new(-Snapshot::SCALE);
    assert!(
        !negative.is_working(),
        "guard-condition premise: -SCALE reads committed"
    );

    let err = pipeline
        .ingest(&root, artifact.clone(), negative)
        .await
        .expect_err("a negative-band snapshot must be rejected");
    match err {
        IngestError::NonCommittedSnapshot { attempted, scale } => {
            assert_eq!(attempted, negative.value());
            assert_eq!(scale, Snapshot::SCALE);
        }
        other => panic!("expected IngestError::NonCommittedSnapshot, got {other:?}"),
    }

    // Pure no-op: nothing written.
    let read = Storage::get_artifact(&storage, &artifact).await;
    assert!(
        matches!(read, Err(StorageError::ArtifactNotFound(_))),
        "rejected negative-band ingest must write nothing, got {read:?}"
    );
}

/// M-D1b ruling 5 (guard-PLACEMENT discriminator): the committedness guard sits
/// ABOVE the `reconcile_working_band` sweep — and reconcile is a WRITE (it
/// DELETES stranded GDD working residue). Seed an open working-band residue row,
/// then attempt a non-committed ingest whose `version` IS forward of the head
/// (so the counterfactual "guard below reconcile" WOULD reach + run reconcile).
/// The typed reject fires first, so the residue is UNTOUCHED — proven by a
/// POST-check reconcile that still finds + removes it. If the guard were below
/// reconcile, the ingest's own sweep would have removed the residue and this
/// post-check would be clean.
#[tokio::test]
async fn non_committed_ingest_rejects_above_reconcile() {
    let storage = embedding_store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/residue", "main").unwrap();

    // Committed head at band 1 (so reconcile's head_band == 1 in a real ingest).
    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("seed committed band 1");

    // Seed an OPEN working-band residue row (a crashed/abandoned GDD create):
    // it only ever existed as working(1,1), so reconcile removes it with no
    // committed original to reopen.
    let residue = make_located_node(
        &artifact,
        "residue",
        Snapshot::working(1, 1).unwrap().value(),
        "aaaaaaaaaaaaaaaa",
    );
    Storage::advance_working_set(
        &storage,
        vec![WorkingSetOp::Open(WorkingOpen { node: residue })],
    )
    .await
    .expect("seed open working residue");

    // A non-committed ingest whose value IS forward of the head (2*SCALE+5 >
    // 1*SCALE) — the forward guard would pass, so only the committedness guard's
    // placement ABOVE reconcile keeps the sweep from running.
    let working = Snapshot::working(2, 5).unwrap();
    let err = pipeline
        .ingest(&root, artifact.clone(), working)
        .await
        .expect_err("non-committed ingest must be rejected");
    assert!(
        matches!(err, IngestError::NonCommittedSnapshot { .. }),
        "expected NonCommittedSnapshot, got {err:?}"
    );

    // Residue UNTOUCHED: the post-check reconcile still finds + removes it,
    // proving the rejected ingest never ran its own reconcile write.
    let report = storage
        .reconcile_working_band(&artifact, 1)
        .await
        .expect("post-check reconcile");
    assert_eq!(
        report.working_rows_removed, 1,
        "the residue survived the rejected ingest (guard is above reconcile): {report:?}"
    );
}

/// M-D1b ruling 3 (meta-committedness coherence; kills executed S2): a
/// POLLUTED/legacy `latest_version` (a negative multiple, seeded out-of-band
/// via a raw `upsert_artifact`) is a typed [`IngestError::NonCommittedMeta`]
/// reject at the forward-read leg. Without it, the raw-value `>` forward guard
/// admits a same-band committed re-ingest that REWRITES rows in place: seed meta
/// `-1`, then `committed(0)` re-ingests twice both `Ok` (the head never advances
/// past `-1`, so the guard keeps passing). The fail-loud reject closes that.
#[tokio::test]
async fn polluted_meta_latest_version_is_typed_reject() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_language_servers(testing::serverless_languages());

    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/polluted-meta", "main").unwrap();

    // Seed the artifact row via a raw out-of-band upsert with a NON-committed
    // (negative) latest_version — the S2 pollution shape.
    Storage::upsert_artifact(
        &storage,
        &artifact,
        &ArtifactMeta {
            display_name: artifact.artifact_id.to_string(),
            latest_version: Snapshot::new(-1),
            split_label: None,
            structural_only: false,
        },
    )
    .await
    .expect("seed polluted meta");

    let err = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(0).unwrap())
        .await
        .expect_err("a polluted non-committed head must be a typed reject");
    match err {
        IngestError::NonCommittedMeta { current, scale } => {
            assert_eq!(current, -1);
            assert_eq!(scale, Snapshot::SCALE);
        }
        other => panic!("expected IngestError::NonCommittedMeta, got {other:?}"),
    }

    // The head is UNCHANGED (still the polluted -1) — the reject wrote nothing,
    // so a second identical re-ingest hits the SAME typed reject, never the
    // rewrite-in-place S2 admitted.
    let meta = Storage::get_artifact(&storage, &artifact)
        .await
        .expect("meta still present");
    assert_eq!(
        meta.latest_version,
        Snapshot::new(-1),
        "reject left the head untouched"
    );
    let err2 = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(0).unwrap())
        .await
        .expect_err("second re-ingest is the SAME typed reject, not a silent rewrite");
    assert!(matches!(err2, IngestError::NonCommittedMeta { .. }));
}

/// An open edit session SURVIVES a re-ingest of its own artifact. The product
/// goal is that agents edit through GDD tools rather than their built-in file
/// tools, which holds only while a session is durable against ordinary
/// re-ingest; a sweep that deletes a live session's rows is silent data loss.
///
/// On-disk store, because durability is the subject: the surviving rows are
/// read back through a SEPARATE connection to the same file, so the assertion
/// rests on committed bytes rather than one handle's view.
#[tokio::test]
async fn reingest_refuses_and_the_open_edit_session_survives_on_disk() {
    let db_dir = TempDir::new().expect("tempdir");
    let db_path = db_dir.path().join("hylla.db");
    let storage = SqliteStorage::open_local(&db_path).await.expect("open");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure_schema");

    let (blobs, _blob_dir) = blob_store();
    let pipeline = embedding_pipeline(storage.clone(), blobs);
    let repo = fixture_repo();
    let root = utf8_root(&repo);
    let artifact = ArtifactRef::new("github.com/me/live-session", "main").unwrap();

    pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
        .await
        .expect("seed committed band 1");

    // The edit session: one open working row over the committed band.
    let edited = make_located_node(
        &artifact,
        "live-edit",
        Snapshot::working(1, 1).unwrap().value(),
        "bbbbbbbbbbbbbbbb",
    );
    Storage::advance_working_set(
        &storage,
        vec![WorkingSetOp::Open(WorkingOpen { node: edited })],
    )
    .await
    .expect("open an edit session");

    let before = Storage::working_band_state(&storage, &artifact)
        .await
        .expect("read band state")
        .expect("the session exists before the re-ingest");
    assert_eq!(before.row_count, 1, "one open working row: {before:?}");

    // The re-ingest a user runs without realising the session is open.
    let err = pipeline
        .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
        .await
        .expect_err("ingest must REFUSE while an edit session is open");
    assert!(
        matches!(err, IngestError::EditSessionOpen { .. }),
        "expected EditSessionOpen, got {err:?}"
    );

    // Read the rows back from a fresh connection to the same file: the session
    // is still on disk, unswept.
    drop(storage);
    let reopened = SqliteStorage::open_local(&db_path)
        .await
        .expect("reopen the same file");
    let after = Storage::working_band_state(&reopened, &artifact)
        .await
        .expect("read band state after the refusal")
        .expect("the session SURVIVED the re-ingest");
    assert_eq!(
        after, before,
        "the refused ingest must leave the edit session byte-identical"
    );

    // Zero mutation: the refusal did not advance the head either.
    let meta = Storage::get_artifact(&reopened, &artifact)
        .await
        .expect("meta present");
    assert_eq!(
        meta.latest_version,
        Snapshot::committed(1).unwrap(),
        "a refused ingest advances nothing"
    );
}
