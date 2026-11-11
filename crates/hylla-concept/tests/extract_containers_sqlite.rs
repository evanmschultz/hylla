//! The per-container concept-extract feed over a REAL SQLite store: a
//! container is offered once every summary is in, a unit never is, and a mark
//! takes a container out of the feed for good.

use hylla_concept::handlers::{
    CONTAINER_EXTRACT_DONE_KIND, ExtractReadyError, container_grounding, extract_containers,
    mark_container_extracted,
};
use hylla_enrich::DeclaredEligibilityPolicy;
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus, Node,
    NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
    UnitClass, UnitRules,
};
use hylla_storage_sqlite::SqliteStorage;
use pretty_assertions::assert_eq;

mod engine_guard;

/// Every node routes to `fixture`, whose functions are units, whose classes
/// are containers and whose statements are graph-only.
fn policy() -> DeclaredEligibilityPolicy {
    let rules = UnitRules::new(
        "fixture",
        [
            ("function".to_string(), UnitClass::Unit),
            ("class".to_string(), UnitClass::Container),
            ("statement".to_string(), UnitClass::GraphOnly),
        ],
    )
    .expect("rules");
    DeclaredEligibilityPolicy::new([rules], |_| Some("fixture")).expect("one language")
}

async fn store() -> SqliteStorage {
    let s = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
        .await
        .expect("open");
    s.ensure_schema().await.expect("schema");
    s
}

fn artifact(id: &str) -> ArtifactRef {
    ArtifactRef::new(id, "main").unwrap()
}

fn position() -> hylla_model::IngestPosition {
    hylla_model::IngestPosition {
        release: hylla_model::ReleasePosition {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            value: 7 << 42,
            draft: false,
        },
        git: Some(43),
        snapshot: hylla_model::IngestCount::try_from(1).unwrap(),
    }
}

fn pin() -> SnapshotPredicate {
    SnapshotPredicate::at(Snapshot::committed(1).unwrap())
}

fn id(artifact: &ArtifactRef, segment: &str) -> NodeId {
    NodeIdBuilder::new(artifact).segment(segment).build()
}

fn node(artifact: &ArtifactRef, segment: &str, kind: &str, enriched: bool) -> Node {
    Node {
        core: NodeCore {
            id: id(artifact, segment),
            scope: Scope::Artifact(artifact.clone()),
            kind: kind.into(),
            name: segment.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        axes: hylla_model::AxisWindows::open(position()).unwrap(),
        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        enrichment: enriched.then(|| Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "a grounded summary".to_string(),
        }),
    }
}

fn contains(artifact: &ArtifactRef, from: &str, to: &str) -> Edge {
    Edge {
        from: id(artifact, from),
        to: id(artifact, to),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: Scope::Artifact(artifact.clone()),
        algo_provenance: "structural-ingest@v1".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        axes: hylla_model::AxisWindows::open(position()).unwrap(),
        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
    }
}

async fn seed(store: &SqliteStorage, artifact: &ArtifactRef, nodes: Vec<Node>, edges: Vec<Edge>) {
    store
        .apply(ChangeSet {
            position: position(),
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        })
        .await
        .expect("seed");
}

async fn mark(
    store: &SqliteStorage,
    a: &ArtifactRef,
    segment: &str,
    pairs_cut: u64,
) -> Result<bool, ExtractReadyError> {
    let grounding = container_grounding(store, &policy(), a, &id(a, segment), pin()).await?;
    mark_container_extracted(store, &grounding, pairs_cut, position()).await
}

/// A package holding a file holding two functions, one of which holds a
/// graph-only statement. `enriched` decides whether every summary is in.
async fn tree(store: &SqliteStorage, a: &ArtifactRef, enriched: bool) {
    seed(
        store,
        a,
        vec![
            node(a, "pkg", "container.package", true),
            node(a, "pkg/f.rs", "file.Source", true),
            node(a, "pkg/f.rs/one", "code.function", true),
            node(a, "pkg/f.rs/two", "code.function", enriched),
            node(a, "pkg/f.rs/one/s", "code.statement", false),
        ],
        vec![
            contains(a, "pkg", "pkg/f.rs"),
            contains(a, "pkg/f.rs", "pkg/f.rs/one"),
            contains(a, "pkg/f.rs", "pkg/f.rs/two"),
            contains(a, "pkg/f.rs/one", "pkg/f.rs/one/s"),
        ],
    )
    .await;
}

/// The file and the package are offered, each once; the functions never are,
/// even the one holding a statement.
#[tokio::test]
async fn containers_are_offered_and_units_never_are() {
    let store = store().await;
    let a = artifact("github.com/me/tree");
    tree(&store, &a, true).await;

    let frontier = extract_containers(&store, &policy(), &a, pin())
        .await
        .expect("frontier");
    assert_eq!(frontier.summary_frontier_remaining, 0);
    assert_eq!(frontier.containers, 2);
    assert_eq!(frontier.ready, vec![id(&a, "pkg"), id(&a, "pkg/f.rs")]);
}

/// A function holding a function is still a unit: the declaration, not the
/// shape of the tree, decides. A declared container inside a file is offered
/// beside the file.
#[tokio::test]
async fn a_nested_function_is_never_offered_and_a_declared_class_is() {
    let store = store().await;
    let a = artifact("github.com/me/nested");
    seed(
        &store,
        &a,
        vec![
            node(&a, "f.py", "file.Source", true),
            node(&a, "f.py/outer", "code.function", true),
            node(&a, "f.py/outer/inner", "code.function", true),
            node(&a, "f.py/Shape", "code.class", true),
            node(&a, "f.py/Shape/area", "code.function", true),
        ],
        vec![
            contains(&a, "f.py", "f.py/outer"),
            contains(&a, "f.py/outer", "f.py/outer/inner"),
            contains(&a, "f.py", "f.py/Shape"),
            contains(&a, "f.py/Shape", "f.py/Shape/area"),
        ],
    )
    .await;

    let frontier = extract_containers(&store, &policy(), &a, pin())
        .await
        .expect("frontier");
    assert_eq!(frontier.ready, vec![id(&a, "f.py"), id(&a, "f.py/Shape")]);
    assert_eq!(frontier.containers, 2);
}

/// A file of top-level statements holds no summarized node, and is still a
/// container: it is a file.
#[tokio::test]
async fn a_file_of_only_statements_is_offered() {
    let store = store().await;
    let a = artifact("github.com/me/script");
    seed(
        &store,
        &a,
        vec![
            node(&a, "run.py", "file.Source", true),
            node(&a, "run.py/s", "code.statement", false),
        ],
        vec![contains(&a, "run.py", "run.py/s")],
    )
    .await;

    let frontier = extract_containers(&store, &policy(), &a, pin())
        .await
        .expect("frontier");
    assert_eq!(frontier.ready, vec![id(&a, "run.py")]);
}

/// While any summary is owed, nothing is offered — and the reason is counted.
#[tokio::test]
async fn nothing_is_offered_while_a_summary_is_owed() {
    let store = store().await;
    let a = artifact("github.com/me/pending");
    tree(&store, &a, false).await;

    let frontier = extract_containers(&store, &policy(), &a, pin())
        .await
        .expect("frontier");
    assert!(frontier.ready.is_empty());
    assert!(frontier.summary_frontier_remaining > 0);
    assert_eq!(frontier.containers, 2);
}

/// A mark takes one container out of the feed; a second mark is a no-op that
/// says so; the marker never enters the artifact's own frontier.
#[tokio::test]
async fn a_marked_container_leaves_the_feed_and_marking_is_idempotent() {
    let store = store().await;
    let a = artifact("github.com/me/marks");
    tree(&store, &a, true).await;

    assert!(mark(&store, &a, "pkg/f.rs", 0).await.expect("mark"));
    assert!(!mark(&store, &a, "pkg/f.rs", 3).await.expect("re-mark"));
    let frontier = extract_containers(&store, &policy(), &a, pin())
        .await
        .expect("frontier");
    assert_eq!(frontier.ready, vec![id(&a, "pkg")]);
    assert_eq!(frontier.done, 1);
    assert_eq!(frontier.changed, 0);
    assert_eq!(frontier.pairs_cut, 3, "the latest mark's cut is reported");
    assert_eq!(frontier.summary_frontier_remaining, 0);

    let markers: Vec<_> = futures::StreamExt::collect::<Vec<_>>(store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        kinds: vec![CONTAINER_EXTRACT_DONE_KIND.into()],
        ..Default::default()
    }))
    .await;
    assert_eq!(markers.len(), 1);
    let persisted = markers[0].as_ref().expect("marker row");
    assert_eq!(
        persisted.axes,
        hylla_model::AxisWindows::open(position()).unwrap()
    );
    assert_eq!(persisted.axes.endpoints().git_start, 43);
    assert_eq!(persisted.axes.endpoints().snapshot_start, 1);
}

/// A container whose grounding changed after it was extracted is offered
/// again: a re-summarised child changes what an extract agent would read.
#[tokio::test]
async fn a_container_whose_grounding_changed_is_offered_again() {
    let store = store().await;
    let a = artifact("github.com/me/changes");
    tree(&store, &a, true).await;
    mark(&store, &a, "pkg/f.rs", 2).await.expect("mark");

    let mut resummarised = node(&a, "pkg/f.rs/one", "code.function", true);
    resummarised.enrichment.as_mut().expect("enriched").summary = "a new summary".to_string();
    seed(&store, &a, vec![resummarised], Vec::new()).await;

    let frontier = extract_containers(&store, &policy(), &a, pin())
        .await
        .expect("frontier");
    assert_eq!(frontier.ready, vec![id(&a, "pkg"), id(&a, "pkg/f.rs")]);
    assert_eq!(frontier.done, 0);
    assert_eq!(frontier.changed, 1);
    assert_eq!(
        frontier.pairs_cut, 0,
        "a stale extract's cut no longer counts"
    );

    assert!(
        mark(&store, &a, "pkg/f.rs", 0).await.expect("re-extract"),
        "a mark over a changed grounding is a new one"
    );
    let frontier = extract_containers(&store, &policy(), &a, pin())
        .await
        .expect("frontier");
    assert_eq!(frontier.ready, vec![id(&a, "pkg")]);
    assert_eq!((frontier.done, frontier.changed), (1, 0));
}

/// Only a container can be marked: a unit was never offered, so marking one
/// would record an extract that never ran.
#[tokio::test]
async fn marking_a_unit_is_refused() {
    let store = store().await;
    let a = artifact("github.com/me/unit");
    tree(&store, &a, true).await;

    let err = mark(&store, &a, "pkg/f.rs/one", 0)
        .await
        .expect_err("a unit");
    assert!(
        matches!(err, ExtractReadyError::NotAContainer { .. }),
        "{err:?}"
    );
    let frontier = extract_containers(&store, &policy(), &a, pin())
        .await
        .expect("frontier");
    assert_eq!(frontier.done, 0);
}

/// A mark is scoped: the same container path on another branch is its own
/// item, and a node not live in the named artifact is refused.
#[tokio::test]
async fn marks_are_per_branch_and_foreign_nodes_are_refused() {
    let store = store().await;
    let main = artifact("github.com/me/branches");
    let feature = ArtifactRef::new("github.com/me/branches", "feature").unwrap();
    tree(&store, &main, true).await;
    tree(&store, &feature, true).await;

    mark(&store, &main, "pkg", 0).await.expect("mark main");
    let on_feature = extract_containers(&store, &policy(), &feature, pin())
        .await
        .expect("feature frontier");
    assert_eq!(on_feature.done, 0);
    assert_eq!(on_feature.ready.len(), 2);

    let err = mark(&store, &feature, "no/such/node", 0)
        .await
        .expect_err("a node not live under feature");
    assert!(
        matches!(err, ExtractReadyError::NotInArtifact { .. }),
        "{err:?}"
    );
    let err = container_grounding(&store, &policy(), &feature, &id(&main, "pkg"), pin())
        .await
        .expect_err("a main node marked under feature");
    assert!(
        matches!(err, ExtractReadyError::NotInArtifact { .. }),
        "{err:?}"
    );
}
