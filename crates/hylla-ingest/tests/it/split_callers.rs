//! A call into a function split into pieces is one `calls` edge per piece,
//! made by the language-server pass itself, so a change in any piece makes
//! the caller stale on the next ingest. The scripted server stands in for
//! rust-analyzer and names the call.

use std::collections::HashMap;
use std::time::Duration;

use camino::Utf8PathBuf;
use futures::TryStreamExt;
use hylla_blob_fs::FsBlobStore;
use hylla_doc::PdfiumDocLoader;
use hylla_ingest::{IngestPipeline, carryover::restated, testing};
use hylla_model::{ArtifactRef, Edge, EdgeQuery, Node, NodeId, NodeQuery, Scope, Snapshot};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

use super::split_ingest::{SPLIT_CHARS, runtime, store};

/// `wide`, long enough to split into three pieces at [`SPLIT_CHARS`], with
/// `marked` as the operator of its sixth term, which the second piece holds.
/// Its body is one expression: no unit nests in it, so each piece holds its
/// own bytes.
fn wide(marked: &str) -> String {
    let terms: String = (0..9)
        .map(|i| {
            let operator = if i == 5 { marked } else { "*" };
            format!("    + {i} {operator} 2 + 1 + 10000000\n")
        })
        .collect();
    format!("pub fn wide() -> u32 {{\n    0\n{terms}}}\n")
}

fn utf8(dir: &TempDir) -> Utf8PathBuf {
    Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir")
}

/// Every open node and edge of `scope`.
async fn graph(storage: &SqliteStorage, scope: &Scope) -> (Vec<Node>, Vec<Edge>) {
    let nodes = storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("open nodes");
    let edges = storage
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("open edges");
    (nodes, edges)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_into_a_split_function_reaches_every_piece_and_a_change_in_one_restates_the_caller()
{
    let repo = TempDir::new().expect("repo tempdir");
    let root = utf8(&repo);
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, text).expect("write fixture file");
    };
    write(
        "Cargo.toml",
        "[package]\nname = \"split_callers\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
    );
    write(
        "src/lib.rs",
        "pub mod wide;\n\npub fn caller() -> u32 {\n    wide::wide()\n}\n",
    );
    write("src/wide.rs", &wide("*"));

    let workspace = TempDir::new().expect("workspace tempdir");
    let blobs = TempDir::new().expect("blob tempdir");
    let storage = store().await;
    let servers = testing::scripted_server_as(
        "rust",
        &[&testing::calls(&[("caller", "src/wide.rs#wide")])],
    )
    .in_workspace_root(utf8(&workspace))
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
    });
    let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(
        storage.clone(),
        None,
        FsBlobStore::new(utf8(&blobs)),
    )
    .with_content_embedding(runtime())
    .with_embedding_units(testing::shipped_embedding_units())
    .with_language_servers(servers);
    let artifact = ArtifactRef::new("example/split-callers", "main").expect("artifact");
    let scope = Scope::Artifact(artifact.clone());

    let report = pipeline
        .ingest(
            &root,
            artifact.clone(),
            Snapshot::committed(1).expect("snapshot"),
        )
        .await
        .expect("first ingest");
    let [unit] = report.content_splits.units.as_slice() else {
        panic!(
            "precondition: only wide splits: {:?}",
            report.content_splits.units
        );
    };
    assert_eq!(
        unit.pieces.len(),
        3,
        "precondition: wide splits into three pieces at {SPLIT_CHARS} chars"
    );
    let mut pieces = unit.pieces.clone();
    pieces.sort();

    let (previous_nodes, previous_edges) = graph(&storage, &scope).await;
    let caller = previous_nodes
        .iter()
        .map(|n| &n.core.id)
        .find(|id| id.as_str().ends_with("/src/lib.rs/caller"))
        .expect("the caller is a node")
        .clone();
    let mut called: Vec<NodeId> = previous_edges
        .iter()
        .filter(|e| e.from == caller && e.relation_kind.as_deref() == Some("calls"))
        .map(|e| e.to.clone())
        .collect();
    called.sort();
    assert_eq!(
        called,
        pieces,
        "one calls edge into each piece of wide: {:?}",
        previous_edges
            .iter()
            .filter(|e| e.relation_kind.as_deref() == Some("calls"))
            .map(|e| (&e.from, &e.to))
            .collect::<Vec<_>>()
    );

    let previous: HashMap<NodeId, Node> = previous_nodes
        .into_iter()
        .map(|n| (n.core.id.clone(), n))
        .collect();
    pipeline
        .ingest(
            &root,
            artifact.clone(),
            Snapshot::committed(2).expect("snapshot"),
        )
        .await
        .expect("unchanged ingest");
    let (same_nodes, same_edges) = graph(&storage, &scope).await;
    assert!(
        !restated(&previous, &previous_edges, &same_nodes, &same_edges).contains(&caller),
        "control: with no piece changed, the caller keeps its summary"
    );

    write("src/wide.rs", &wide("-"));
    pipeline
        .ingest(&root, artifact, Snapshot::committed(3).expect("snapshot"))
        .await
        .expect("changed ingest");
    let (nodes, edges) = graph(&storage, &scope).await;
    let owed = restated(&previous, &previous_edges, &nodes, &edges);

    let region = |nodes: &[Node], id: &NodeId| {
        nodes
            .iter()
            .find(|n| &n.core.id == id)
            .and_then(|n| n.core.locator.as_ref())
            .map(|l| l.region_hash.clone())
            .expect("each piece is a located node")
    };
    let before: Vec<Node> = previous.values().cloned().collect();
    let changed: Vec<bool> = pieces
        .iter()
        .map(|piece| region(&before, piece) != region(&nodes, piece))
        .collect();
    assert_eq!(
        changed,
        [false, true, false],
        "precondition: the edit is in the second piece only"
    );
    assert!(
        !owed.contains(&pieces[0]),
        "control: the head did not change and owes nothing: {owed:?}"
    );
    let head_only = |edges: &[Edge]| -> Vec<Edge> {
        edges
            .iter()
            .filter(|e| {
                !(e.from == caller
                    && e.relation_kind.as_deref() == Some("calls")
                    && e.to != pieces[0])
            })
            .cloned()
            .collect()
    };
    assert!(
        !restated(
            &previous,
            &head_only(&previous_edges),
            &nodes,
            &head_only(&edges)
        )
        .contains(&caller),
        "control: with the call bound to the head only, the caller would keep its summary"
    );
    assert!(
        owed.contains(&caller),
        "the second piece changed and the caller calls it: {owed:?}"
    );
}
