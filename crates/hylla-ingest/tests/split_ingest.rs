//! Real-SQLite proof that a declared split size lands `_N` pieces with their
//! edges attached — the ruled behaviour DL-319/DL-320 requires of ingest.

use std::{
    num::{NonZeroU32, NonZeroUsize},
    time::Duration,
};

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::{
    IngestPipeline,
    embedding::ContentEmbeddingRuntime,
    split::{SplitSize, split_oversized_content},
};
use hylla_llm::{
    BoundedEmbedder, CL100K_BASE, DeclaredWidth, FallbackPolicy, GuardConfig, OpenAiCompat,
    TokenCounter,
};
use hylla_model::{ArtifactRef, EdgeQuery, NodeQuery, Scope, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_embeddings_server};
use tempfile::TempDir;

const MODEL: &str = "test/tiny-embed-v1";
const DIMENSION: u32 = 2;

/// The declared size, in characters. Small enough that the fixture's one long
/// function must split, large enough that its neighbours must not.
const SPLIT_CHARS: usize = 120;

/// Hylla's own client against a loopback provider answering one constant
/// vector per input: the client is never stood in for, only the provider.
fn tiny_embedder() -> BoundedEmbedder {
    let (base_url, _) = spawn_embeddings_server(|call| {
        EmbeddingsReply::Vectors(call.inputs.iter().map(|_| vec![0.25, 0.75]).collect())
    });
    OpenAiCompat::new(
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
    })
}

async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open SQLite");
    storage
        .configure_embedding_dim(NonZeroU32::new(DIMENSION).expect("non-zero"))
        .expect("configure embedding dimension before schema");
    storage.ensure_schema().await.expect("ensure schema");
    storage
}

fn blob_store() -> (FsBlobStore, TempDir) {
    let dir = TempDir::new().expect("blob tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 blob tempdir");
    (FsBlobStore::new(root), dir)
}

/// One function whose body is far over the declared size, beside a small one
/// that calls it: the split must re-point that call.
fn oversized_repo() -> TempDir {
    let dir = TempDir::new().expect("repo tempdir");
    let body: String = (0..40)
        .map(|i| format!("    let value_{i} = {i} * 2 + 1;\n"))
        .collect();
    let source = format!(
        "/// A long item.\npub fn wide() -> u32 {{\n{body}    value_0\n}}\n\npub fn narrow() -> u32 {{ wide() }}\n"
    );
    std::fs::write(dir.path().join("lib.rs"), source).expect("write fixture source");
    dir
}

fn utf8_root(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 repo tempdir")
}

/// A `split`-policy runtime carrying NO declared size — the control's route,
/// and the base the declared one is built from.
fn runtime_without_a_declared_size() -> ContentEmbeddingRuntime {
    ContentEmbeddingRuntime::new(
        tiny_embedder(),
        GuardConfig {
            // Below the unsplit function's own token count and above a piece's:
            // without the split this ingest takes the `SplitDeferred` abort, so
            // a pass here cannot come from a cap nothing reaches. A character is
            // never fewer than one token, so it must also clear [`SPLIT_CHARS`]
            // or the size itself is one no piece could ever be embedded at.
            max_input_tokens: 150,
            margin: 0,
            batch: hylla_ingest::testing::one_request_limits(),
        },
        TokenCounter::resolve(CL100K_BASE).expect("cl100k tokenizer"),
        MODEL,
        NonZeroU32::new(DIMENSION).expect("non-zero"),
        FallbackPolicy::Split,
    )
    .expect("split runtime is valid")
}

/// The runtime is the ONE route a split size reaches ingest by, because it is
/// the one constructor that checks the size against the model's cap.
fn runtime() -> ContentEmbeddingRuntime {
    runtime_without_a_declared_size()
        .with_split_size(NonZeroUsize::new(SPLIT_CHARS).expect("positive"))
        .expect("the declared size fits this model's cap")
}

/// A declared split size makes an over-size unit SEVERAL NODES that ingest
/// publishes, with every edge landing on a live id — never the `SplitDeferred`
/// abort the undeclared route still takes.
#[tokio::test]
async fn a_declared_split_size_publishes_enumerated_pieces_with_live_edges() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime())
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = oversized_repo();
    let artifact = ArtifactRef::new("example/split-lands", "main").expect("artifact");

    let report = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect("a declared split size must publish, never defer");

    let scope = Scope::Artifact(artifact.clone());
    let nodes: Vec<_> = storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .map(|n| n.expect("node row"))
        .collect();
    let edges: Vec<_> = storage
        .edges(EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        })
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .map(|e| e.expect("edge row"))
        .collect();

    let pieces: Vec<&str> = nodes
        .iter()
        .map(|n| n.core.id.as_str())
        .filter(|id| id.ends_with("_0") || id.ends_with("_1") || id.ends_with("_2"))
        .collect();
    assert!(
        pieces.len() >= 2,
        "the over-size function must land as enumerated pieces; got {:?}",
        nodes.iter().map(|n| n.core.id.as_str()).collect::<Vec<_>>()
    );

    // A unit silently becoming several nodes is what NO SILENT CAPS forbids:
    // the report names the size, the unit and every piece, and every piece it
    // names is a ROW in the corpus.
    assert_eq!(
        report.content_splits.limit_chars,
        Some(SPLIT_CHARS),
        "the report states the size that governed the walk"
    );
    assert_eq!(
        report.content_splits.units.len(),
        1,
        "one unit was over the declared size: {:?}",
        report.content_splits.units
    );
    let reported = &report.content_splits.units[0];
    assert!(reported.chars > SPLIT_CHARS);
    assert!(reported.pieces.len() >= 2);

    let live: std::collections::HashSet<&str> = nodes.iter().map(|n| n.core.id.as_str()).collect();
    for piece in &reported.pieces {
        assert!(
            live.contains(piece.as_str()),
            "the report names {piece}, which no node row carries"
        );
    }
    assert!(
        !live.contains(reported.original.as_str()),
        "the split id {} is gone, which is why the report must name the pieces",
        reported.original
    );
    for edge in &edges {
        assert!(
            live.contains(edge.from.as_str()) && live.contains(edge.to.as_str()),
            "edge {} -> {} names an id no node carries",
            edge.from,
            edge.to
        );
    }

    for node in &nodes {
        if let Some(content) = node.core.content.as_deref() {
            assert!(
                content.chars().count() <= SPLIT_CHARS
                    || edges.iter().any(|e| e.from == node.core.id
                        && e.edge_family == hylla_model::EdgeFamily::Contains),
                "leaf {} kept {} chars over the declared {SPLIT_CHARS}",
                node.core.id,
                content.chars().count()
            );
        }
    }
}

/// The control on the test above: the SAME fixture and the SAME cap with NO
/// declared size still aborts, so the pass there comes from the split and not
/// from a cap nothing reached.
#[tokio::test]
async fn the_same_ingest_without_a_declared_size_still_aborts() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime_without_a_declared_size())
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = oversized_repo();
    let artifact = ArtifactRef::new("example/split-undeclared", "main").expect("artifact");

    let error = pipeline
        .ingest(
            &utf8_root(&repo),
            artifact,
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect_err("no declared size leaves the unit over cap");
    assert!(
        format!("{error:?}").contains("SplitDeferred"),
        "expected the undeclared route to defer, got {error:?}"
    );
}

/// The same declaration re-applied to the same bytes is a no-op: splitting is
/// idempotent, so a re-ingest cannot mint `_0_0`.
#[test]
fn re_splitting_already_split_pieces_changes_nothing() {
    use hylla_model::{Edge, HashHex, Locator, Node, NodeCore, NodeIdBuilder, SnapshotWindow};

    let artifact = ArtifactRef::new("example/idempotent", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());
    let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi";
    let id = NodeIdBuilder::new(&artifact)
        .segment("lib.rs")
        .segment("wide")
        .build();
    let locator = Locator {
        file_path: Utf8PathBuf::from("lib.rs"),
        start_byte: 0,
        end_byte: text.len() as u64,
        start_line: 1,
        start_col: 0,
        end_line: 1,
        end_col: 0,
        region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
        file_raw_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
        file_norm_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
    };
    let version = SnapshotWindow::open(Snapshot::committed(1).expect("snapshot"));
    let mut nodes = vec![Node {
        core: NodeCore {
            id: id.clone(),
            scope: scope.clone(),
            kind: "code.Function".into(),
            name: "wide".into(),
            locator: Some(locator),
            content: Some(text.to_owned()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        axes: hylla_model::AxisWindows::open(hylla_ingest::testing::first_gitless_position())
            .expect("fixture axes"),
        version,
        enrichment: None,
    }];
    let mut edges: Vec<Edge> = Vec::new();
    let size = SplitSize::checked_against_cap(NonZeroUsize::new(20).expect("positive"), u64::MAX)
        .expect("under any cap");

    let every_node_is_a_unit = |_: &Node| true;
    let first = split_oversized_content(&mut nodes, &mut edges, size, &every_node_is_a_unit)
        .expect("no piece id collision");
    let once = nodes.clone();
    let second = split_oversized_content(&mut nodes, &mut edges, size, &every_node_is_a_unit)
        .expect("no piece id collision");

    assert!(!first.is_empty(), "the first pass splits");
    assert!(second.is_empty(), "the second pass finds nothing over size");
    assert_eq!(nodes, once, "re-splitting is a no-op");
    assert!(
        nodes.iter().all(|n| !n.core.id.as_str().ends_with("_0_0")),
        "a piece is never re-enumerated: {:?}",
        nodes.iter().map(|n| n.core.id.as_str()).collect::<Vec<_>>()
    );
}

/// An over-size function holding an `impl` block that spans several of its
/// cuts. An `impl` is a container and never splits, so the function pieces
/// lying wholly inside it start no child of their own: a piece like that keeps
/// whatever content it was handed, while the method below the `impl` already
/// carries the same bytes. DL-348 item 7 — content is stored ONCE and the raw
/// file is reproducible from the graph alone — read off rows.
fn nested_repo() -> TempDir {
    let dir = TempDir::new().expect("repo tempdir");
    let body: String = (0..40).map(|_| "            + 1\n".to_owned()).collect();
    let source = format!(
        "pub fn wide() -> u32 {{\n    struct Holder;\n    impl Holder {{\n        fn inner() -> u32 {{\n            0\n{body}        }}\n    }}\n    Holder::inner()\n}}\n"
    );
    std::fs::write(dir.path().join("lib.rs"), source).expect("write fixture source");
    dir
}

#[tokio::test]
async fn no_two_published_nodes_carry_the_same_bytes_and_the_file_rebuilds_from_them() {
    let storage = store().await;
    let (blobs, _blob_dir) = blob_store();
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
        .with_position_request(hylla_ingest::testing::gitless_position_request())
        .with_language_servers(hylla_ingest::testing::serverless_languages())
        .with_content_embedding(runtime())
        .with_embedding_units(hylla_ingest::testing::shipped_embedding_units());
    let repo = nested_repo();
    let artifact = ArtifactRef::new("example/split-once", "main").expect("artifact");

    pipeline
        .ingest(
            &utf8_root(&repo),
            artifact.clone(),
            Snapshot::committed(1).expect("committed snapshot"),
            hylla_ingest::testing::first_gitless_position(),
        )
        .await
        .expect("a declared split size must publish, never defer");

    let nodes: Vec<_> = storage
        .nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        })
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .map(|n| n.expect("node row"))
        .collect();

    let mut carriers: Vec<(u64, u64, String, String)> = nodes
        .iter()
        .filter_map(|n| {
            let content = n.core.content.clone()?;
            let l = n.core.locator.as_ref()?;
            (l.file_path == "lib.rs")
                .then(|| (l.start_byte, l.end_byte, n.core.id.to_string(), content))
        })
        .collect();
    carriers.sort();
    assert!(!carriers.is_empty(), "the walk published no content rows");

    let mut cursor = 0u64;
    let mut rebuilt = String::new();
    for (start, end, id, content) in &carriers {
        assert!(
            *start >= cursor,
            "{id} carries bytes {start}..{end} that a node ending at {cursor} already holds"
        );
        rebuilt.push_str(content);
        cursor = *end;
    }
    let raw = std::fs::read_to_string(repo.path().join("lib.rs")).expect("fixture bytes");
    assert_eq!(
        rebuilt, raw,
        "the raw file must be reproducible from the content rows alone"
    );
}
