//! Source geometry and file drift must not change an unchanged unit's own window.

use std::{num::NonZeroU32, time::Duration};

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::{
    embedding::{
        ContentEmbeddingRuntime, EmbeddingCapability, EmbeddingPlan, plan_content_embeddings,
        resolve_embedding_inputs,
    },
    pipeline::IngestPipeline,
    testing,
};
use hylla_llm::{
    CL100K_BASE, DeclaredWidth, FallbackPolicy, GuardConfig, OpenAiCompat, TokenCounter,
};
use hylla_model::{
    ArtifactRef, EdgeFamily, EdgeQuery, Node, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot,
    SnapshotPredicate,
};
use hylla_storage_sqlite::{SqliteStorage, test_support::EmbeddingRowSnapshot};
use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_embeddings_server};
use tempfile::TempDir;

const MANIFEST: &str =
    "[package]\nname = \"source_frozen\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n";
const BASE: &str =
    "pub fn a() -> i32 { b() + 1 }\npub fn b() -> i32 { 9 }\npub fn c() -> i32 { 3 }\n";
const A: &str = "pub fn a() -> i32 { b() + 1 }";
const B: &str = "pub fn b() -> i32 { 9 }";
const C: &str = "pub fn c() -> i32 { 3 }";
const A_CHANGED: &str = "pub fn a() -> i32 { b() + 2 }";
const INSERTED: &str = "pub fn inserted() -> i32 { 7 }";

#[derive(Clone, Copy)]
enum Edit {
    ChangeAndDelete,
    InsertAbove,
    EqualLength,
}

impl Edit {
    fn source(self) -> &'static str {
        match self {
            Self::ChangeAndDelete => "pub fn a() -> i32 { b() + 2 }\npub fn b() -> i32 { 9 }\n",
            Self::InsertAbove => {
                "pub fn a() -> i32 { b() + 1 }\npub fn inserted() -> i32 { 7 }\npub fn b() -> i32 { 9 }\npub fn c() -> i32 { 3 }\n"
            }
            Self::EqualLength => {
                "pub fn a() -> i32 { b() + 2 }\npub fn b() -> i32 { 9 }\npub fn c() -> i32 { 3 }\n"
            }
        }
    }
}

fn utf8(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_owned()).expect("UTF-8 fixture path")
}

fn vector(literal: &str) -> Vec<u8> {
    testing::text_vector(literal)
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect()
}

fn sort_vectors(rows: &mut [EmbeddingRowSnapshot]) {
    rows.sort_by(|a, b| {
        (
            a.node_id.as_str(),
            a.facet.as_str(),
            a.version_start.value(),
        )
            .cmp(&(
                b.node_id.as_str(),
                b.facet.as_str(),
                b.version_start.value(),
            ))
    });
}

fn assert_source(node: &Node, file: &str, own: &str) {
    let start = file.find(own).expect("independent literal membership");
    assert_eq!(file.matches(own).count(), 1);
    let end = start + own.len();
    let loc = node.core.locator.as_ref().expect("source locator");
    assert_eq!(loc.file_path.as_str(), "src/lib.rs");
    assert_eq!(
        (loc.start_byte, loc.end_byte),
        (start as u64, end as u64),
        "point locator follows this pin's source"
    );
    let position = |offset: usize| {
        let prefix = &file[..offset];
        (
            prefix.bytes().filter(|b| *b == b'\n').count() as u32 + 1,
            prefix.rfind('\n').map_or(offset, |n| offset - n - 1) as u32,
        )
    };
    assert_eq!((loc.start_line, loc.start_col), position(start));
    assert_eq!((loc.end_line, loc.end_col), position(end));
    assert_eq!(
        loc.file_raw_hash.as_str(),
        bage::hashing::raw_hash(&bage::hashing::XxHasher, file.as_bytes()),
        "whole-file drift hash must match independently pinned bytes"
    );
    if let Some(content) = &node.core.content {
        assert_eq!(content, own);
    }
    let plan = plan_content_embeddings(
        EmbeddingCapability::Configured {
            dim: testing::dimension(),
        },
        &node.core.scope,
        &testing::shipped_embedding_units(),
        [node],
    )
    .expect("real read plan");
    let EmbeddingPlan::Ready(plan) = plan else {
        panic!("configured source read must be ready")
    };
    let batch = resolve_embedding_inputs(plan, |path| {
        assert_eq!(path.as_str(), "src/lib.rs");
        Ok(file.as_bytes().to_vec())
    })
    .expect("resolver accepts real fingerprints against independent pinned source");
    assert_eq!(batch.inputs().len(), 1);
    assert_eq!(batch.inputs()[0].text(), own);
}

async fn assert_b_span(
    storage: &SqliteStorage,
    scope: &Scope,
    id: &NodeId,
    pin: Snapshot,
    file: &str,
    ordinal: u32,
) {
    let edges: Vec<hylla_model::Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(pin)),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("pinned containment");
    let spans: Vec<_> = edges
        .iter()
        .filter(|e| e.edge_family == EdgeFamily::Contains && &e.to == id && e.span.is_some())
        .collect();
    assert_eq!(spans.len(), 1, "one source-piece containment for b");
    let start = file.find(B).expect("literal b in pinned file") as u64;
    assert_eq!(
        spans[0].span,
        Some(hylla_model::ContainsSpan {
            ordinal,
            start,
            end: start + B.len() as u64
        }),
        "containment geometry follows source independently of b's own window"
    );
}

async fn case(edit: Edit) {
    let (url, history) = spawn_embeddings_server(|call| {
        EmbeddingsReply::Vectors(
            call.inputs
                .iter()
                .map(|s| testing::text_vector(s))
                .collect(),
        )
    });
    let runtime = ContentEmbeddingRuntime::new(
        OpenAiCompat::new(
            format!("{url}/v1"),
            testing::MODEL,
            None,
            Duration::from_secs(10),
            Duration::from_secs(5),
        )
        .expect("real HTTP client")
        .into_bounded(DeclaredWidth {
            width: testing::dimension(),
            request: false,
        }),
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: testing::one_request_limits(),
            flow: testing::shipped_flow(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("real tokenizer"),
        testing::MODEL,
        testing::dimension(),
        FallbackPolicy::Reject,
    )
    .expect("declared runtime");
    let storage = SqliteStorage::open_in_memory().await.expect("fresh SQLite");
    storage
        .configure_embedding_dim(testing::dimension())
        .expect("dimension");
    storage.ensure_schema().await.expect("schema");
    let repo = TempDir::new().expect("fresh corpus");
    let blob_dir = TempDir::new().expect("private blobs");
    let workspace = TempDir::new().expect("private LSP workspace");
    let root = utf8(&repo);
    std::fs::create_dir(root.join("src")).expect("source dir");
    std::fs::write(root.join("Cargo.toml"), MANIFEST).expect("manifest");
    std::fs::write(root.join("src/lib.rs"), BASE).expect("source");
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(
        storage.clone(),
        None,
        FsBlobStore::new(utf8(&blob_dir)),
    )
    .with_content_embedding(runtime)
    .with_embedding_units(testing::shipped_embedding_units())
    .with_language_servers(
        testing::rust_analyzer()
            .with_language_requirements([("rust".to_owned(), true), ("toml".to_owned(), false)])
            .in_workspace_root(utf8(&workspace))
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
                query_in_flight: std::num::NonZeroUsize::new(4).unwrap(),
            }),
    );
    let artifact = ArtifactRef::new("example/source-frozen", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let s1 = Snapshot::committed(1).unwrap();
    let s2 = Snapshot::committed(2).unwrap();
    let s3 = Snapshot::committed(3).unwrap();
    pipeline
        .ingest(&root, artifact.clone(), s1)
        .await
        .expect("accepted baseline with actual rust-analyzer readiness");
    let nodes = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .unwrap();
    assert!(!nodes.truncated);
    let functions: Vec<_> = nodes
        .items
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.function_item")
        .collect();
    let mut names: Vec<_> = functions.iter().map(|n| n.core.name.as_str()).collect();
    names.sort();
    assert_eq!(
        names,
        ["a", "b", "c"],
        "independent complete function membership"
    );
    let named = |name: &str| {
        functions
            .iter()
            .find(|n| n.core.name == name)
            .unwrap()
            .core
            .id
            .clone()
    };
    let a = named("a");
    let b = named("b");
    let c = named("c");
    let manifest = NodeIdBuilder::new(&artifact).segment("Cargo.toml").build();
    let edges: Vec<hylla_model::Edge> = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .unwrap();
    assert!(
        edges.iter().any(|e| e.from == a
            && e.to == b
            && e.relation_kind.as_deref() == Some("calls")
            && e.algo_provenance.as_str() == "lsp.call_hierarchy@0.1.0"),
        "real language-server call result required, not tree-sitter alone"
    );
    let mut inputs: Vec<_> = history
        .lock()
        .unwrap()
        .iter()
        .flat_map(|call| {
            assert_eq!(call.model, testing::MODEL);
            call.inputs.clone()
        })
        .collect();
    inputs.sort();
    let mut expected_inputs = vec![
        MANIFEST.to_owned(),
        A.to_owned(),
        B.to_owned(),
        C.to_owned(),
    ];
    expected_inputs.sort();
    assert_eq!(
        inputs, expected_inputs,
        "declared TOML file plus function units; containers and gaps are ineligible"
    );
    let mut expected_vectors = storage.embedding_rows_snapshot(&scope).await.unwrap();
    assert_eq!(expected_vectors.len(), 4);
    for (id, text) in [(&manifest, MANIFEST), (&a, A), (&b, B), (&c, C)] {
        let rows: Vec<_> = expected_vectors
            .iter()
            .filter(|r| &r.node_id == id)
            .collect();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].uuid.is_empty());
        assert_eq!(rows[0].scope, scope);
        assert_eq!(rows[0].facet, hylla_model::EmbeddingFacet::Content);
        assert_eq!(rows[0].version_start, s1);
        assert_eq!(rows[0].version_end, None);
        assert_eq!(rows[0].embedding, vector(text));
    }
    assert_eq!(
        expected_vectors
            .iter()
            .map(|r| &r.uuid)
            .collect::<std::collections::HashSet<_>>()
            .len(),
        4
    );
    let mut original_windows = Vec::new();
    for (id, text) in [(&a, A), (&b, B), (&c, C)] {
        let windows = storage.node_windows(&scope, id).await.unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].start.snapshot, s1);
        assert!(windows[0].end.is_none());
        original_windows.push(windows[0].uuid.clone());
        assert_source(&storage.get_node(&scope, id).await.unwrap(), BASE, text);
    }
    assert_b_span(&storage, &scope, &b, s1, BASE, 2).await;
    let requests = history.lock().unwrap().len();
    pipeline
        .ingest(&root, artifact.clone(), s2)
        .await
        .expect("accepted unchanged control");
    for (id, uuid) in [&a, &b, &c].into_iter().zip(&original_windows) {
        let windows = storage.node_windows(&scope, id).await.unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!(&windows[0].uuid, uuid);
        assert_eq!(windows[0].start.snapshot, s1);
        assert!(windows[0].end.is_none());
    }
    assert_eq!(
        storage.embedding_rows_snapshot(&scope).await.unwrap(),
        expected_vectors
    );
    assert_eq!(history.lock().unwrap().len(), requests);
    let changed = edit.source();
    if matches!(edit, Edit::EqualLength) {
        assert_eq!(changed.len(), BASE.len());
    }
    std::fs::write(root.join("src/lib.rs"), changed).expect("literal source mutation");
    pipeline
        .ingest(&root, artifact, s3)
        .await
        .expect("accepted edited ingest");

    // Source/window assertions precede provider deltas so re-embedding cannot mask them.
    let current_b = storage.get_node(&scope, &b).await.unwrap();
    assert_source(&current_b, changed, B);
    assert_b_span(
        &storage,
        &scope,
        &b,
        s3,
        changed,
        if matches!(edit, Edit::InsertAbove) {
            4
        } else {
            2
        },
    )
    .await;
    let b_windows = storage.node_windows(&scope, &b).await.unwrap();
    assert_eq!(
        b_windows.len(),
        1,
        "retained b keeps its own window despite source geometry or file drift"
    );
    assert_eq!(b_windows[0].uuid, original_windows[1]);
    assert_eq!(b_windows[0].start.snapshot, s1);
    assert!(b_windows[0].end.is_none());
    if matches!(edit, Edit::EqualLength) {
        let old = functions
            .iter()
            .find(|n| n.core.id == b)
            .unwrap()
            .core
            .locator
            .as_ref()
            .unwrap();
        let new = current_b.core.locator.as_ref().unwrap();
        assert_eq!(
            (
                old.start_byte,
                old.end_byte,
                old.start_line,
                old.start_col,
                old.end_line,
                old.end_col
            ),
            (
                new.start_byte,
                new.end_byte,
                new.start_line,
                new.start_col,
                new.end_line,
                new.end_col
            )
        );
        assert_ne!(old.file_raw_hash, new.file_raw_hash);
        assert_ne!(old.file_norm_hash, new.file_norm_hash);
        assert_eq!(old.region_hash, new.region_hash);
    }
    for (index, (id, old_text)) in [(&a, A), (&b, B), (&c, C)].into_iter().enumerate() {
        for pin in [s1, s2] {
            assert_source(
                &storage.get_node_at(&scope, id, pin).await.unwrap(),
                BASE,
                old_text,
            );
        }
        let deleted = index == 2 && matches!(edit, Edit::ChangeAndDelete);
        let own_changed = index == 0 && !matches!(edit, Edit::InsertAbove);
        let windows = storage.node_windows(&scope, id).await.unwrap();
        assert_eq!(windows.len(), if own_changed { 2 } else { 1 });
        let original = windows
            .iter()
            .find(|w| w.uuid == original_windows[index])
            .unwrap();
        assert_eq!(original.start.snapshot, s1);
        assert_eq!(
            original.end.as_ref().map(|e| e.snapshot),
            (deleted || own_changed).then_some(s3)
        );
        if deleted {
            assert!(matches!(
                storage.get_node(&scope, id).await,
                Err(hylla_storage_sqlite::SqliteError::NodeNotFound { .. })
            ));
            assert!(matches!(
                storage.get_node_at(&scope, id, s3).await,
                Err(hylla_storage_sqlite::SqliteError::NodeNotFound { .. })
            ));
        } else {
            let text = if own_changed { A_CHANGED } else { old_text };
            assert_source(
                &storage.get_node_at(&scope, id, s3).await.unwrap(),
                changed,
                text,
            );
            assert_source(&storage.get_node(&scope, id).await.unwrap(), changed, text);
            let live = windows.iter().find(|w| w.end.is_none()).unwrap();
            assert_eq!(live.start.snapshot, if own_changed { s3 } else { s1 });
            if own_changed {
                assert_ne!(live.uuid, original.uuid);
            }
        }
    }
    for pin in [s1, s2] {
        assert_b_span(&storage, &scope, &b, pin, BASE, 2).await;
    }
    let current = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
            NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .unwrap();
    assert!(!current.truncated);
    let mut names: Vec<_> = current
        .items
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.function_item")
        .map(|n| n.core.name.as_str())
        .collect();
    names.sort();
    assert_eq!(
        names,
        match edit {
            Edit::ChangeAndDelete => vec!["a", "b"],
            Edit::InsertAbove => vec!["a", "b", "c", "inserted"],
            Edit::EqualLength => vec!["a", "b", "c"],
        }
    );
    let (changed_id, delta) = if matches!(edit, Edit::InsertAbove) {
        let node = current
            .items
            .iter()
            .find(|n| n.core.name == "inserted" && n.core.kind.as_str() == "code.function_item")
            .unwrap();
        assert_source(node, changed, INSERTED);
        let windows = storage.node_windows(&scope, &node.core.id).await.unwrap();
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].start.snapshot, s3);
        assert!(windows[0].end.is_none());
        for pin in [s1, s2] {
            assert!(matches!(
                storage.get_node_at(&scope, &node.core.id, pin).await,
                Err(hylla_storage_sqlite::SqliteError::NodeNotFound { .. })
            ));
        }
        (node.core.id.clone(), INSERTED)
    } else {
        (a.clone(), A_CHANGED)
    };
    let rows = storage.embedding_rows_snapshot(&scope).await.unwrap();
    if !matches!(edit, Edit::InsertAbove) {
        expected_vectors
            .iter_mut()
            .find(|r| r.node_id == a)
            .unwrap()
            .version_end = Some(s3);
    }
    if matches!(edit, Edit::ChangeAndDelete) {
        expected_vectors
            .iter_mut()
            .find(|r| r.node_id == c)
            .unwrap()
            .version_end = Some(s3);
    }
    let fresh: Vec<_> = rows
        .iter()
        .filter(|r| r.node_id == changed_id && r.version_end.is_none())
        .collect();
    assert_eq!(fresh.len(), 1);
    assert!(!fresh[0].uuid.is_empty());
    assert!(expected_vectors.iter().all(|r| r.uuid != fresh[0].uuid));
    expected_vectors.push(EmbeddingRowSnapshot {
        scope,
        node_id: changed_id,
        facet: hylla_model::EmbeddingFacet::Content,
        uuid: fresh[0].uuid.clone(),
        version_start: s3,
        version_end: None,
        embedding: vector(delta),
    });
    sort_vectors(&mut expected_vectors);
    assert_eq!(
        rows, expected_vectors,
        "complete raw vector history: retained b untouched; changed a and deleted c close atomically"
    );
    let delta_inputs: Vec<_> = history.lock().unwrap()[requests..]
        .iter()
        .flat_map(|call| {
            assert_eq!(call.model, testing::MODEL);
            call.inputs.clone()
        })
        .collect();
    assert_eq!(
        delta_inputs,
        vec![delta.to_owned()],
        "only the unit with new own bytes embeds"
    );
}

/// Keeps fixture diagnostics scoped to retention decisions, without provider payloads.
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
async fn source_frozen_change_a_retain_b_delete_c() {
    use tracing::instrument::WithSubscriber;
    case(Edit::ChangeAndDelete)
        .with_subscriber(RetentionDiagnostics)
        .await;
}

#[tokio::test]
async fn source_frozen_insertion_moves_b_locator_and_containment_not_own_window() {
    use tracing::instrument::WithSubscriber;
    case(Edit::InsertAbove)
        .with_subscriber(RetentionDiagnostics)
        .await;
}

#[tokio::test]
async fn source_frozen_equal_length_a_edit_updates_b_file_hash_not_geometry_or_own_window() {
    use tracing::instrument::WithSubscriber;
    case(Edit::EqualLength)
        .with_subscriber(RetentionDiagnostics)
        .await;
}

const FILE_HISTORY_S1: &str = "fn a() { \"é\"; b(); }\r\nfn b() {}\r\n";
const FILE_HISTORY_S2: &str = "fn a() { \"ø\"; b(); }\r\nfn b() {}\r\n";
const FILE_HISTORY_S3: &str = "fn a() { \"ø\"; b(); }\r\n// λ\r\nfn b() {}\r\n";
const FILE_HISTORY_B: &str = "fn b() {}";

fn file_history_source(node: &Node, source: &str, start: u64, end: u64, line: u32) {
    let loc = node.core.locator.as_ref().expect("real source locator");
    assert_eq!(loc.file_path.as_str(), "src/lib.rs");
    assert_eq!((loc.start_byte, loc.end_byte), (start, end));
    assert_eq!((loc.start_line, loc.start_col), (line, 0));
    assert_eq!((loc.end_line, loc.end_col), (line, 9));
    assert_eq!(node.core.content.as_deref(), Some(FILE_HISTORY_B));
    assert_eq!(
        loc.file_raw_hash.as_str(),
        bage::hashing::raw_hash(&bage::hashing::XxHasher, source.as_bytes())
    );
    assert_eq!(
        loc.file_norm_hash.as_str(),
        bage::hashing::norm_hash(&bage::hashing::XxHasher, source.as_bytes())
    );
    assert_eq!(
        loc.region_hash.as_str(),
        bage::region::hash_region(source.as_bytes(), start as usize, end as usize)
    );
}

async fn file_history_case(require_retention: bool) {
    file_history_case_inner(require_retention, false).await;
}

async fn file_history_case_inner(require_retention: bool, first_publication_only: bool) {
    // Snapshot is the selected axis. Version/git bounds and placement-history
    // projection need their own public APIs; these assertions do not emulate them.
    for (source, size, a, b) in [
        (FILE_HISTORY_S1, 34, "fn a() { \"é\"; b(); }", (23, 32)),
        (FILE_HISTORY_S2, 34, "fn a() { \"ø\"; b(); }", (23, 32)),
        (FILE_HISTORY_S3, 41, "fn a() { \"ø\"; b(); }", (30, 39)),
    ] {
        assert_eq!(source.len(), size);
        assert_eq!(&source.as_bytes()[0..21], a.as_bytes());
        assert_eq!(&source.as_bytes()[b.0..b.1], FILE_HISTORY_B.as_bytes());
    }
    let (url, history) = spawn_embeddings_server(|call| {
        EmbeddingsReply::Vectors(
            call.inputs
                .iter()
                .map(|s| testing::text_vector(s))
                .collect(),
        )
    });
    let runtime = ContentEmbeddingRuntime::new(
        OpenAiCompat::new(
            format!("{url}/v1"),
            testing::MODEL,
            None,
            Duration::from_secs(10),
            Duration::from_secs(5),
        )
        .unwrap()
        .into_bounded(DeclaredWidth {
            width: testing::dimension(),
            request: false,
        }),
        GuardConfig {
            max_input_tokens: 8_192,
            margin: 0,
            batch: testing::one_request_limits(),
            flow: testing::shipped_flow(),
        },
        TokenCounter::resolve(CL100K_BASE).unwrap(),
        testing::MODEL,
        testing::dimension(),
        FallbackPolicy::Reject,
    )
    .unwrap();
    let storage = SqliteStorage::open_in_memory().await.unwrap();
    storage
        .configure_embedding_dim(testing::dimension())
        .unwrap();
    storage.ensure_schema().await.unwrap();
    let repo = TempDir::new().unwrap();
    let blobs = TempDir::new().unwrap();
    let workspace = TempDir::new().unwrap();
    let root = utf8(&repo);
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(root.join("Cargo.toml"), MANIFEST).unwrap();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(
        storage.clone(),
        None,
        FsBlobStore::new(utf8(&blobs)),
    )
    .with_content_embedding(runtime)
    .with_embedding_units(testing::shipped_embedding_units())
    .with_language_servers(
        testing::rust_analyzer()
            .with_language_requirements([("rust".to_owned(), true), ("toml".to_owned(), false)])
            .in_workspace_root(utf8(&workspace))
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
                query_in_flight: std::num::NonZeroUsize::new(4).unwrap(),
            }),
    );
    let artifact = ArtifactRef::new("example/file-history", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let s1 = Snapshot::committed(1).unwrap();
    let s2 = Snapshot::committed(2).unwrap();
    let s3 = Snapshot::committed(3).unwrap();
    std::fs::write(root.join("src/lib.rs"), FILE_HISTORY_S1).unwrap();
    pipeline.ingest(&root, artifact.clone(), s1).await.unwrap();
    let page = storage
        .nodes_page(
            NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(s1)),
                ..Default::default()
            },
            NonZeroU32::new(100).unwrap(),
            None,
        )
        .await
        .unwrap();
    assert!(!page.truncated);
    let b = page
        .items
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item" && n.core.name == "b")
        .unwrap();
    let b_id = b.core.id.clone();
    file_history_source(b, FILE_HISTORY_S1, 23, 32, 2);
    let b_uuid = storage.node_windows(&scope, &b_id).await.unwrap()[0]
        .uuid
        .clone();
    let original_vectors: Vec<_> = storage
        .embedding_rows_snapshot(&scope)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.node_id == b_id)
        .collect();
    assert_eq!(original_vectors.len(), 1);
    assert_eq!(original_vectors[0].embedding, vector(FILE_HISTORY_B));
    let holder_id = NodeIdBuilder::new(&artifact).segment("src/lib.rs").build();
    let holder = storage.get_node_at(&scope, &holder_id, s1).await.unwrap();
    assert_eq!(holder.core.kind.as_str(), "file.Source");
    assert_eq!(holder.core.content, None);
    let first_locator = holder.core.locator.as_ref().unwrap();
    assert_eq!((first_locator.start_byte, first_locator.end_byte), (0, 34));
    assert_eq!(
        first_locator.file_raw_hash.as_str(),
        bage::hashing::raw_hash(&bage::hashing::XxHasher, FILE_HISTORY_S1.as_bytes())
    );
    assert_eq!(
        first_locator.file_norm_hash.as_str(),
        bage::hashing::norm_hash(&bage::hashing::XxHasher, FILE_HISTORY_S1.as_bytes())
    );
    assert_eq!(
        first_locator.region_hash.as_str(),
        bage::region::hash_region(FILE_HISTORY_S1.as_bytes(), 0, 34)
    );
    let holder_uuid = storage.node_windows(&scope, &holder_id).await.unwrap()[0]
        .uuid
        .clone();
    if first_publication_only {
        let projection = storage
            .node_projection_at(&artifact, &holder_id, s1)
            .await
            .expect("published source holder has its own exact geometry");
        assert_eq!(projection.node, holder);
        let hylla_model::PlacementSelection::Selected(selected) = projection.placement else {
            panic!("first source publication must be byte-addressable")
        };
        assert_eq!(selected.geometry.content_generation.as_str(), holder_uuid);
        assert_eq!(selected.source_generation.as_str(), holder_uuid);
        assert_eq!(selected.geometry.file_path.as_str(), "src/lib.rs");
        assert_eq!(
            (selected.geometry.start_byte, selected.geometry.end_byte),
            (0, 34)
        );
        assert_eq!(
            (
                selected.geometry.start_line,
                selected.geometry.start_col,
                selected.geometry.end_line,
                selected.geometry.end_col
            ),
            (1, 0, 3, 0)
        );
        assert_eq!(
            selected.requested,
            hylla_model::PlacementSelector::SnapshotAt(s1)
        );
        assert_eq!(selected.selected_at.as_snapshot(), s1);
        assert_eq!(
            selected.valid_during,
            hylla_model::PlacementWindow::snapshot(hylla_model::SnapshotWindow::open(s1)).unwrap()
        );
        let reconstructed = storage
            .reconstruct_code_source_at(&artifact, &holder_id, s1)
            .await
            .expect("real builder partition reconstructs the complete pinned source");
        assert_eq!(
            reconstructed.text,
            "fn a() { \"é\"; b(); }\r\nfn b() {}\r\n"
        );
        assert_eq!(reconstructed.extent, 0..34);
        assert_eq!(reconstructed.holder, holder_id);
        assert_eq!(reconstructed.window, hylla_model::SnapshotWindow::open(s1));
        for (name, own, bytes, positions) in [
            ("a", "fn a() { \"é\"; b(); }", (0, 21), (1, 0, 1, 21)),
            ("b", "fn b() {}", (23, 32), (2, 0, 2, 9)),
        ] {
            let node = page
                .items
                .iter()
                .find(|node| {
                    node.core.kind.as_str() == "code.function_item" && node.core.name == name
                })
                .unwrap();
            assert_eq!(node.core.content.as_deref(), Some(own));
            let windows = storage.node_windows(&scope, &node.core.id).await.unwrap();
            assert_eq!(windows.len(), 1);
            assert_eq!(windows[0].start.snapshot, s1);
            assert!(windows[0].end.is_none());
            let projection = storage
                .node_projection_at(&artifact, &node.core.id, s1)
                .await
                .expect("published candidate geometry joins its exact source owner");
            assert_eq!(
                projection.node, *node,
                "projection does not replace ordinary locator reads"
            );
            let hylla_model::PlacementSelection::Selected(selected) = projection.placement else {
                panic!("first publication must be byte-addressable")
            };
            assert_eq!(
                selected.geometry.content_generation.as_str(),
                windows[0].uuid
            );
            assert_eq!(selected.source_generation.as_str(), holder_uuid);
            assert_ne!(
                selected.geometry.content_generation,
                selected.source_generation
            );
            assert_eq!(selected.geometry.file_path.as_str(), "src/lib.rs");
            assert_eq!(
                (selected.geometry.start_byte, selected.geometry.end_byte),
                bytes
            );
            assert_eq!(
                (
                    selected.geometry.start_line,
                    selected.geometry.start_col,
                    selected.geometry.end_line,
                    selected.geometry.end_col
                ),
                positions
            );
            assert_eq!(
                selected.requested,
                hylla_model::PlacementSelector::SnapshotAt(s1)
            );
            assert_eq!(selected.selected_at.as_snapshot(), s1);
            assert_eq!(
                selected.valid_during,
                hylla_model::PlacementWindow::snapshot(hylla_model::SnapshotWindow::open(s1))
                    .unwrap()
            );
        }
        let plan = plan_content_embeddings(
            EmbeddingCapability::Configured {
                dim: testing::dimension(),
            },
            &scope,
            &testing::shipped_embedding_units(),
            page.items.iter(),
        )
        .unwrap();
        let EmbeddingPlan::Ready(plan) = plan else {
            panic!("configured real input plan")
        };
        let prepared = resolve_embedding_inputs(plan, |path| match path.as_str() {
            "src/lib.rs" => Ok(FILE_HISTORY_S1.as_bytes().to_vec()),
            "Cargo.toml" => Ok(MANIFEST.as_bytes().to_vec()),
            other => panic!("unexpected provider source {other}"),
        })
        .unwrap();
        // Rust functions and the whole TOML file are declared units. Rust's
        // file, TOML tables and interstitial runs do not embed their content.
        let mut expected = vec![
            "fn a() { \"é\"; b(); }".to_owned(),
            "fn b() {}".to_owned(),
            "[package]\nname = \"source_frozen\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n".to_owned(),
        ];
        expected.sort();
        let mut planned: Vec<_> = prepared
            .inputs()
            .iter()
            .map(|input| input.text().to_owned())
            .collect();
        planned.sort();
        assert_eq!(
            planned, expected,
            "planner must preserve the independent complete input multiset"
        );
        let calls = history.lock().unwrap();
        assert!(!calls.is_empty());
        assert!(calls.iter().all(|call| call.model == testing::MODEL));
        let mut actual: Vec<_> = calls
            .iter()
            .flat_map(|call| call.inputs.iter().cloned())
            .collect();
        actual.sort();
        assert_eq!(
            actual, expected,
            "geometry must neither add nor lose eligible provider inputs"
        );
        return;
    }
    for (pin, source, size, start, end, line) in [
        (s2, FILE_HISTORY_S2, 34, 23, 32, 2),
        (s3, FILE_HISTORY_S3, 41, 30, 39, 3),
    ] {
        std::fs::write(root.join("src/lib.rs"), source).unwrap();
        pipeline.ingest(&root, artifact.clone(), pin).await.unwrap();
        let current = storage.get_node_at(&scope, &b_id, pin).await.unwrap();
        file_history_source(&current, source, start, end, line);
        let current_holder = storage.get_node_at(&scope, &holder_id, pin).await.unwrap();
        assert_eq!(current_holder.core.id, holder_id);
        assert_eq!(current_holder.core.kind.as_str(), "file.Source");
        assert_eq!(current_holder.core.content, None);
        let loc = current_holder.core.locator.as_ref().unwrap();
        assert_eq!((loc.start_byte, loc.end_byte), (0, size));
        assert_eq!(
            loc.file_raw_hash.as_str(),
            bage::hashing::raw_hash(&bage::hashing::XxHasher, source.as_bytes())
        );
        assert_eq!(
            loc.file_norm_hash.as_str(),
            bage::hashing::norm_hash(&bage::hashing::XxHasher, source.as_bytes())
        );
        assert_eq!(
            loc.region_hash.as_str(),
            bage::region::hash_region(source.as_bytes(), 0, size as usize)
        );
        let windows = storage.node_windows(&scope, &holder_id).await.unwrap();
        let live = windows.iter().find(|w| w.end.is_none()).unwrap();
        assert_eq!(live.start.snapshot, pin);
        assert_ne!(live.uuid, holder_uuid);
        assert_eq!(
            windows
                .iter()
                .find(|w| w.uuid == holder_uuid)
                .unwrap()
                .end
                .as_ref()
                .unwrap()
                .snapshot,
            s2
        );
        let old_holder = storage.get_node_at(&scope, &holder_id, s1).await.unwrap();
        assert_eq!(old_holder.core, holder.core);
        if require_retention {
            let old_loc = b.core.locator.as_ref().unwrap();
            let new_loc = current.core.locator.as_ref().unwrap();
            assert_eq!(old_loc.region_hash, new_loc.region_hash);
            assert_ne!(old_loc.file_raw_hash, new_loc.file_raw_hash);
            assert_ne!(old_loc.file_norm_hash, new_loc.file_norm_hash);
            let windows = storage.node_windows(&scope, &b_id).await.unwrap();
            assert_eq!(
                windows.len(),
                1,
                "unchanged B must survive whole-core inequality caused by file hashes/placement"
            );
            assert_eq!(windows[0].uuid, b_uuid);
            assert_eq!(windows[0].start.snapshot, s1);
            assert!(windows[0].end.is_none());
            let vectors: Vec<_> = storage
                .embedding_rows_snapshot(&scope)
                .await
                .unwrap()
                .into_iter()
                .filter(|r| r.node_id == b_id)
                .collect();
            assert_eq!(
                vectors, original_vectors,
                "B generation and raw vector remain untouched"
            );
            file_history_source(
                &storage.get_node_at(&scope, &b_id, s1).await.unwrap(),
                FILE_HISTORY_S1,
                23,
                32,
                2,
            );
        }
    }
    assert!(
        history
            .lock()
            .unwrap()
            .iter()
            .all(|call| call.model == testing::MODEL)
    );
}

#[tokio::test]
async fn first_publication_candidate_geometry_roundtrips_real_code_and_provider_inputs() {
    file_history_case_inner(false, true).await;
}

#[tokio::test]
async fn file_history_source_holder_revises_on_equal_length_utf8_edit_control() {
    file_history_case(false).await;
}

#[tokio::test]
async fn file_history_unchanged_b_retains_generation_and_vector_across_file_edits() {
    use tracing::instrument::WithSubscriber;
    file_history_case(true)
        .with_subscriber(RetentionDiagnostics)
        .await;
}

#[tokio::test]
async fn file_history_doc_holder_observed_through_real_builder_control() {
    let storage = SqliteStorage::open_in_memory().await.unwrap();
    storage.ensure_schema().await.unwrap();
    let artifact = ArtifactRef::new("example/file-history-doc", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let lookup = hylla_ingest::StorageNodeLookup::read(&storage, &scope, None)
        .await
        .unwrap();
    let out = hylla_ingest::builder::DocBuilder::new(&lookup)
        .build_bytes(
            &artifact,
            Snapshot::committed(1).unwrap(),
            camino::Utf8Path::new("README.md"),
            "# Title\r\n\r\né\r\n".as_bytes(),
        )
        .await
        .unwrap();
    let holder_id = NodeIdBuilder::new(&artifact).segment("README.md").build();
    let holder = out.nodes.iter().find(|n| n.core.id == holder_id).unwrap();
    assert_eq!(holder.core.kind.as_str(), "doc.File");
    assert_eq!(holder.core.name, "README.md");
    assert_eq!(holder.core.locator, None);
    assert_eq!(holder.core.content, None);
    assert_eq!(holder.core.own_content_fingerprint, None);
    assert!(
        out.nodes
            .iter()
            .any(|n| n.core.kind.as_str() == "doc.Section" && n.core.locator.is_some())
    );
}
