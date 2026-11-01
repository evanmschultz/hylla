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

#[tokio::test]
async fn source_frozen_change_a_retain_b_delete_c() {
    case(Edit::ChangeAndDelete).await;
}

#[tokio::test]
async fn source_frozen_insertion_moves_b_locator_and_containment_not_own_window() {
    case(Edit::InsertAbove).await;
}

#[tokio::test]
async fn source_frozen_equal_length_a_edit_updates_b_file_hash_not_geometry_or_own_window() {
    case(Edit::EqualLength).await;
}
