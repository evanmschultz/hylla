use std::sync::Arc;

use hylla_model::{Scope, Snapshot};
use hylla_storage::{
    ArtifactMeta, INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest,
    IngestFinalize, Storage,
};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::{make_changeset, make_node, test_artifact};

use super::{CompactGraph, published_snapshot};

#[tokio::test]
async fn published_snapshot_accepts_only_positive_commits() {
    let db = SqliteStorage::open_in_memory().await.unwrap();
    Storage::ensure_schema(&db).await.unwrap();
    let artifact = test_artifact();
    for (raw, expected) in [(0, None), (1_000_001, None), (2_000_000, Some(2_000_000))] {
        db.upsert_artifact(
            &artifact,
            &ArtifactMeta {
                display_name: "sample".into(),
                latest_version: Snapshot::new(raw),
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            published_snapshot(&db, &artifact)
                .await
                .unwrap()
                .map(Snapshot::value),
            expected,
            "{raw}"
        );
    }
}

#[tokio::test]
async fn compact_graph_tracks_publication_not_candidate_application() {
    let db = Arc::new(SqliteStorage::open_in_memory().await.unwrap());
    Storage::ensure_schema(db.as_ref()).await.unwrap();
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let base = Snapshot::committed(1).unwrap();
    let candidate = Snapshot::committed(2).unwrap();
    db.upsert_artifact(
        &artifact,
        &ArtifactMeta {
            display_name: "sample".into(),
            latest_version: base,
            split_label: None,
            structural_only: false,
        },
    )
    .await
    .unwrap();
    db.apply(make_changeset(
        scope.clone(),
        vec![make_node(&artifact, "published", base.0)],
    ))
    .await
    .unwrap();
    let digest = IngestDigest::new("a".repeat(64)).unwrap();
    db.apply_ingest_candidate(IngestCandidateApply {
        artifact: artifact.clone(),
        expected_base: Some(base),
        expected_mutation_epoch: db.artifact_mutation_epoch(&artifact).await.unwrap(),
        candidate,
        publication_mapping: None,
        request_digest: digest.clone(),
        write_digest: IngestDigest::new("b".repeat(64)).unwrap(),
        changes: make_changeset(scope, vec![make_node(&artifact, "pending", candidate.0)]),
        embeddings: vec![],
        payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
        receipt_seed: vec![1],
    })
    .await
    .unwrap();

    // A cold reader cannot rely on an earlier view masking the applied candidate.
    let graph = CompactGraph::new(db.clone());
    assert_eq!(
        published_snapshot(db.as_ref(), &artifact).await.unwrap(),
        Some(base)
    );
    let raw = graph.header(&artifact, &[], false, false).await.unwrap();
    let before: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(before["snapshot"], 1_000_000);
    assert_eq!(before["node_total"], 1);
    assert!(
        before["preparation_ms"]
            .as_f64()
            .is_some_and(|ms| ms >= 0.0)
    );
    let token = before["token"].as_str().unwrap();
    let part = graph.part(token, 0).await.unwrap();
    assert!(part.ends_with(b"/publishedpublished"));
    assert!(graph.part(token, part.len()).await.is_err());
    let marker = graph.published(&artifact).await.unwrap();
    assert_eq!((marker.max_snapshot, marker.node_count), (1_000_000, 1));
    assert_eq!(
        graph.header(&artifact, &[], false, false).await.unwrap(),
        raw
    );
    db.finalize_ingest_candidate(IngestFinalize {
        artifact: artifact.clone(),
        candidate,
        publication_mapping: None,
        request_digest: digest,
        payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
        result_receipt: vec![2],
        split_label: None,
        structural_only: false,
    })
    .await
    .unwrap();
    assert_eq!(
        published_snapshot(db.as_ref(), &artifact).await.unwrap(),
        Some(candidate)
    );
    assert_eq!(graph.part(token, 0).await.unwrap(), part);
    let raw = graph.header(&artifact, &[], false, false).await.unwrap();
    let after: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(after["snapshot"], 2_000_000);
    assert_eq!(after["node_total"], 2);
    let marker = graph.published(&artifact).await.unwrap();
    assert_eq!((marker.max_snapshot, marker.node_count), (2_000_000, 2));
    assert_eq!(graph.published(&artifact).await.unwrap(), marker);
    assert_ne!(after["token"], before["token"]);
    assert!(graph.part(token, 0).await.is_err());
}

#[tokio::test]
async fn parts_keep_only_drawable_links_and_refresh_the_global_catalogue() {
    use hylla_model::{ConfidenceTier, Edge, EdgeFamily, SnapshotWindow};
    use serde_json::{Value, json};

    let db = Arc::new(SqliteStorage::open_in_memory().await.unwrap());
    Storage::ensure_schema(db.as_ref()).await.unwrap();
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let at = Snapshot::committed(1).unwrap();
    db.upsert_artifact(
        &artifact,
        &ArtifactMeta {
            display_name: "sample".into(),
            latest_version: at,
            split_label: None,
            structural_only: false,
        },
    )
    .await
    .unwrap();
    let a = make_node(&artifact, "a", at.0);
    let b = make_node(&artifact, "β", at.0);
    let mut hidden = make_node(&artifact, "hidden", at.0);
    hidden.core.kind = "code.ImportTarget".into();
    let mut package = make_node(&artifact, "package", at.0);
    package.core.kind = "deps.Package.npm".into();
    let mut concept = make_node(
        &hylla_concept::handlers::corpus_concept_namespace(),
        "example",
        at.0,
    );
    concept.core.scope = Scope::Corpus;
    concept.core.kind = "concept.Concept".into();
    concept.core.content = Some("A grounded summary".into());
    let mut changes = make_changeset(
        scope.clone(),
        vec![b.clone(), hidden.clone(), a.clone(), package.clone()],
    );
    for (to, verb) in [
        (&b, None),
        (&hidden, Some("imports")),
        (&package, Some("imports")),
        (&concept, Some("expresses")),
    ] {
        changes.edges.push(Edge {
            from: a.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: if verb.is_some() {
                EdgeFamily::DependsOn
            } else {
                EdgeFamily::Contains
            },
            relation_kind: verb.map(Into::into),
            scope: scope.clone(),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(at),
        });
    }
    db.apply(changes).await.unwrap();
    let graph = CompactGraph::new(db.clone());
    let raw = graph.header(&artifact, &[], false, true).await.unwrap();
    let h: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(h["concept_groups"], json!([]));
    assert_eq!(h["node_total"], 2);
    assert_eq!(h["edge_total"], 3);
    assert_eq!(h["link_count"], 1);
    assert_eq!(h["edge_types"], json!([["contains", null]]));
    assert_eq!(h["kind_names"], json!(["code.Function"]));
    assert_eq!(
        h["excluded"],
        json!({"nodes":2,"nodes_by_kind":{"deps.Package.npm":1,"code.ImportTarget":1},"edges_dangling_filtered":1,"edges_dangling_unresolved":1,"edges_left_out":1})
    );
    let token = h["token"].as_str().unwrap();
    let bytes = graph.part(token, 0).await.unwrap();
    assert_eq!(h["byte_length"], bytes.len());
    assert_eq!(&bytes[16..24], &[0, 0, 0, 0, 1, 0, 0, 0]);
    assert_eq!(&bytes[24..36], &[0; 12]);
    assert_eq!(&bytes[56..58], &[2, 0]);
    assert_eq!(
        &bytes[58..],
        format!("{}a{}β", a.core.id.as_str(), b.core.id.as_str()).as_bytes()
    );
    assert_eq!(graph.part(token, 58).await.unwrap(), bytes[58..]);
    db.apply(make_changeset(Scope::Corpus, vec![concept]))
        .await
        .unwrap();
    let fresh: Value =
        serde_json::from_slice(&graph.header(&artifact, &[], false, true).await.unwrap()).unwrap();
    assert_eq!(fresh["concept_groups"][0]["summary"], "A grounded summary");
    assert_eq!(fresh["concept_groups"][0]["members"], json!([a.core.id]));
    assert_ne!(fresh["token"], h["token"]);
    let packages: Value =
        serde_json::from_slice(&graph.header(&artifact, &[], true, false).await.unwrap()).unwrap();
    assert_eq!(packages["link_count"], 2);
    assert_eq!(packages["node_total"], 3);
    assert_eq!(packages["concept_groups"], json!([]));
}
