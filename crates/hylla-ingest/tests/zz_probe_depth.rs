//! TEMPORARY REVIEW PROBE — delete after reading.

use hylla_ingest::refutation::{RefutationPolicy, SEED_CREDIBILITY_FACTOR, mark_refuted};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Enrichment, EnrichmentStatus, Node,
    NodeCore, NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::Storage;
use hylla_storage_libsql::LibsqlStorage;
use smol_str::SmolStr;

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/me/lib", "main").expect("artifact ref")
}
fn scope() -> Scope {
    Scope::Artifact(artifact())
}
fn id(segment: &str) -> NodeId {
    NodeIdBuilder::new(&artifact()).segment(segment).build()
}
fn node(segment: &str) -> Node {
    Node {
        core: NodeCore {
            id: id(segment),
            scope: scope(),
            kind: SmolStr::from("code.Function"),
            name: SmolStr::from(segment),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
        },
        version: SnapshotWindow::open(Snapshot::committed(1).expect("c1")),
        enrichment: Some(Enrichment {
            algo_provenance: SmolStr::from("summarize@0.1.0"),
            algo_version: SmolStr::from("v1"),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: format!("summary of {segment}"),
        }),
    }
}
fn dep_edge(from: &str, to: &str) -> Edge {
    Edge {
        from: id(from),
        to: id(to),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some(SmolStr::from("calls")),
        scope: scope(),
        algo_provenance: SmolStr::from("tree-sitter@0.1.0"),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(Snapshot::committed(1).expect("c1")),
        span: None,
    }
}

#[tokio::test]
async fn zz_probe_depth_truncation_reports_only_the_frontier_edge() {
    let store = LibsqlStorage::open_in_memory().await.expect("open");
    store.ensure_schema().await.expect("schema");
    // hop1 -> refuted, hop2 -> hop1, hop3 -> hop2
    Storage::apply(
        &store,
        ChangeSet {
            scope: scope(),
            evict_file_paths: Vec::new(),
            nodes: ["refuted", "hop1", "hop2", "hop3"]
                .into_iter()
                .map(node)
                .collect(),
            edges: vec![
                dep_edge("hop1", "refuted"),
                dep_edge("hop2", "hop1"),
                dep_edge("hop3", "hop2"),
            ],
        },
    )
    .await
    .expect("seed");

    let policy = RefutationPolicy {
        credibility_factor: SEED_CREDIBILITY_FACTOR,
        dependency_verbs: vec![SmolStr::from("calls")],
        include_containment_ancestors: false,
        max_depth: Some(1),
    };
    let report = mark_refuted(&store, &scope(), &id("refuted"), &policy)
        .await
        .expect("mark");
    panic!(
        "PROBE reached={} truncated={:?}  (hop2 AND hop3 are both unreached)",
        report.dependants_reached, report.depth_truncated
    );
}
