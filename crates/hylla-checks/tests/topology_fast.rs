//! Fast integration tier (in-process SQLite, no Docker): `GodObjectCheck`
//! flags a synthetic god-object built from a real applied graph.

mod support;

use hylla_checks::{GodObjectCheck, GraphCheck};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::Storage;
use pretty_assertions::assert_eq;
use support::TestStore;

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/topology-fixture", "main").unwrap()
}

fn position() -> hylla_model::IngestPosition {
    hylla_model::IngestPosition {
        release: hylla_model::ReleasePosition {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            value: 1 << 42,
            draft: false,
        },
        git: Some(7),
        snapshot: hylla_model::IngestCount::try_from(3).unwrap(),
    }
}

fn node(artifact: &ArtifactRef, name: &str) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(artifact).segment(name).build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: "code.Function".into(),
            name: name.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        axes: hylla_model::AxisWindows::open(position()).unwrap(),
        version: SnapshotWindow::open(Snapshot::new(1)),
        enrichment: None,
    }
}

fn edge(from: &NodeId, to: &NodeId, scope: &Scope) -> Edge {
    Edge {
        from: from.clone(),
        to: to.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("calls".into()),
        scope: scope.clone(),
        algo_provenance: "tree-sitter@0.1.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        axes: hylla_model::AxisWindows::open(position()).unwrap(),
        version: SnapshotWindow::open(Snapshot::new(1)),
    }
}

/// Builds a fixture where one "god" node is called by (fan-in) or calls
/// (fan-out) every one of `n` leaf nodes, and every leaf touches only the
/// god node — the god node's total degree is `2 * n`, every leaf's is 1.
async fn seed_god_object_fixture(
    store: &TestStore,
    artifact: &ArtifactRef,
    leaf_count: usize,
) -> NodeId {
    let scope = Scope::Artifact(artifact.clone());
    let god = node(artifact, "god");
    let god_id = god.core.id.clone();

    let mut nodes = vec![god];
    let mut edges = Vec::new();
    for i in 0..leaf_count {
        let leaf = node(artifact, &format!("leaf_{i}"));
        // Half the leaves call the god node (fan-in), half are called by it
        // (fan-out) — proves the check sums both directions, not just one.
        if i % 2 == 0 {
            edges.push(edge(&leaf.core.id, &god_id, &scope));
        } else {
            edges.push(edge(&god_id, &leaf.core.id, &scope));
        }
        nodes.push(leaf);
    }

    store
        .apply(ChangeSet {
            position: position(),
            scope,
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        })
        .await
        .expect("seed god-object fixture");

    god_id
}

/// The acceptance case: a node with 10 total edges (5 fan-in + 5 fan-out)
/// against a threshold of 5 is flagged; the leaf nodes (1 edge each) are
/// not.
#[tokio::test]
async fn god_object_check_flags_the_high_degree_node_and_nothing_else() {
    let store = TestStore::open().await;
    let artifact = artifact();
    let god_id = seed_god_object_fixture(&store, &artifact, 10).await;

    let check = GodObjectCheck::new(5);
    let findings = check
        .run(&store, &artifact)
        .await
        .expect("god-object check run");

    assert_eq!(findings.len(), 1, "only the god node exceeds the threshold");
    let finding = &findings[0];
    assert_eq!(finding.tool_name, "hylla-checks");
    assert_eq!(finding.rule_id, "topology/god-object");
    assert!(
        finding.reasons[0].contains(god_id.as_str()),
        "reason must name the flagged node: {:?}",
        finding.reasons
    );
    assert!(finding.reasons[0].contains("10 total edges"));
    assert!(finding.source_location.is_some());

    // Falsifiability invariant holds for a check-produced finding too, not
    // just SARIF-sourced ones.
    finding.validate().expect("check findings are falsifiable");
}

/// A graph with no node over the threshold produces zero findings — the
/// check does not fabricate a result when nothing is actually wrong.
#[tokio::test]
async fn god_object_check_finds_nothing_below_threshold() {
    let store = TestStore::open().await;
    let artifact = artifact();
    seed_god_object_fixture(&store, &artifact, 4).await; // god node: 4 total edges

    let check = GodObjectCheck::new(20);
    let findings = check.run(&store, &artifact).await.expect("run");
    assert!(findings.is_empty());
}
