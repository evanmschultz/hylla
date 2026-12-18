use std::sync::Arc;

use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::{
    ArtifactMeta, INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest,
    IngestFinalize, Storage,
};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::{make_changeset, make_node, test_artifact};
use serde_json::{Value, json};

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
    // The poll triggers the reload, so it must see publication before header() does.
    let published = graph.published(&artifact).await.unwrap();
    assert_eq!(
        (published.max_snapshot, published.node_count),
        (2_000_000, 2)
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

fn link(from: &Node, to: &Node, verb: Option<&str>, at: Snapshot) -> Edge {
    Edge {
        from: from.core.id.clone(),
        to: to.core.id.clone(),
        edge_family: if verb.is_some() {
            EdgeFamily::DependsOn
        } else {
            EdgeFamily::Contains
        },
        relation_kind: verb.map(Into::into),
        scope: from.core.scope.clone(),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(at),
    }
}

async fn publish(db: &SqliteStorage, artifact: &ArtifactRef, latest_version: Snapshot) {
    db.upsert_artifact(
        artifact,
        &ArtifactMeta {
            display_name: "sample".into(),
            latest_version,
            split_label: None,
            structural_only: false,
        },
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn parts_keep_only_drawable_links_and_refresh_the_global_catalogue() {
    let db = Arc::new(SqliteStorage::open_in_memory().await.unwrap());
    Storage::ensure_schema(db.as_ref()).await.unwrap();
    let artifact = test_artifact();
    let scope = Scope::Artifact(artifact.clone());
    let at = Snapshot::committed(1).unwrap();
    publish(&db, &artifact, at).await;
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
        changes.edges.push(link(&a, to, verb, at));
    }
    db.apply(changes).await.unwrap();
    let graph = CompactGraph::new(db.clone());
    let raw = graph.header(&artifact, &[], false, true).await.unwrap();
    let h: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(h["concept_groups"], json!([]));
    let marker = graph.published(&artifact).await.unwrap();
    assert_eq!((marker.node_count, marker.edge_count), (4, 4));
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
    // Two points on the canvas's 4096-unit seed disc, one golden angle apart.
    let (coordinates, _) = bytes[..16].as_chunks::<4>();
    for (&xy, expected) in coordinates.iter().zip([2662.4, 2048.0, 1263.313, 2766.838]) {
        let position = f32::from_le_bytes(xy);
        assert!(
            (position - expected).abs() < 0.001,
            "{position} != {expected}"
        );
    }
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

#[tokio::test]
async fn parts_split_at_four_mib_without_truncating_text() {
    let db = Arc::new(SqliteStorage::open_in_memory().await.unwrap());
    Storage::ensure_schema(db.as_ref()).await.unwrap();
    let artifact = test_artifact();
    let at = Snapshot::committed(1).unwrap();
    publish(&db, &artifact, at).await;
    let mut a = make_node(&artifact, "a", at.0);
    let mut b = make_node(&artifact, "b", at.0);
    a.core.name = "a".repeat(2_097_152).into();
    b.core.name = "b".repeat(2_097_152).into();
    db.apply(make_changeset(
        Scope::Artifact(artifact.clone()),
        vec![a, b],
    ))
    .await
    .unwrap();
    let graph = CompactGraph::new(db);
    let h: Value =
        serde_json::from_slice(&graph.header(&artifact, &[], false, false).await.unwrap()).unwrap();
    let token = h["token"].as_str().unwrap();
    let first = graph.part(token, 0).await.unwrap();
    assert_eq!(first.len(), 4_194_304);
    let last = graph.part(token, first.len()).await.unwrap();
    assert_eq!(h["byte_length"], first.len() + last.len());
    assert!(last.iter().all(|&byte| byte == b'b'));
}

#[tokio::test]
async fn repeated_verbs_share_a_code_but_only_containment_marks_a_parent() {
    let db = Arc::new(SqliteStorage::open_in_memory().await.unwrap());
    Storage::ensure_schema(db.as_ref()).await.unwrap();
    let artifact = test_artifact();
    let at = Snapshot::committed(1).unwrap();
    publish(&db, &artifact, at).await;
    let a = make_node(&artifact, "a", at.0);
    let b = make_node(&artifact, "b", at.0);
    let mut changes = make_changeset(
        Scope::Artifact(artifact.clone()),
        vec![a.clone(), b.clone()],
    );
    changes.edges = vec![
        link(&a, &b, None, at),
        link(&a, &b, Some("calls"), at),
        link(&a, &b, Some("imports"), at),
        link(&b, &a, Some("calls"), at),
    ];
    db.apply(changes).await.unwrap();
    let graph = CompactGraph::new(db);
    let h: Value =
        serde_json::from_slice(&graph.header(&artifact, &[], false, false).await.unwrap()).unwrap();
    assert_eq!(
        h["edge_types"],
        json!([
            ["contains", null],
            ["depends_on", "calls"],
            ["depends_on", "imports"]
        ])
    );
    let bytes = graph.part(h["token"].as_str().unwrap(), 0).await.unwrap();
    // 16 position bytes, 32 endpoint bytes, 8 kind bytes, then four edge codes.
    assert_eq!(
        &bytes[56..72],
        &[0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 1, 0, 0, 0]
    );
    assert_eq!(&bytes[92..94], &[2, 0]);
}

#[tokio::test]
async fn groups_use_only_corpus_concepts_and_each_artifacts_published_edges() {
    let db = Arc::new(SqliteStorage::open_in_memory().await.unwrap());
    Storage::ensure_schema(db.as_ref()).await.unwrap();
    let one = Snapshot::committed(1).unwrap();
    let two = Snapshot::committed(2).unwrap();
    let namespace = hylla_concept::handlers::corpus_concept_namespace();
    let mut concept = make_node(&namespace, "topic", one.0);
    concept.core.scope = Scope::Corpus;
    concept.core.kind = "concept.Concept".into();
    let mut alias = make_node(&namespace, "alias", one.0);
    alias.core.scope = Scope::Corpus;
    alias.core.kind = "concept.ConceptAlias".into();
    db.apply(make_changeset(Scope::Corpus, vec![concept.clone(), alias]))
        .await
        .unwrap();

    // Different scopes can spell the same node id. Only the second expresses topic.
    let a = ArtifactRef::new("a@b", "c").unwrap();
    let b = ArtifactRef::new("a", "b@c").unwrap();
    let local = make_node(&a, "same", one.0);
    let mut decoy = make_node(&a, "decoy", one.0);
    decoy.core.kind = "concept.Concept".into();
    let mut changes = make_changeset(
        Scope::Artifact(a.clone()),
        vec![local.clone(), decoy.clone()],
    );
    changes.edges = vec![
        link(&local, &concept, Some("imports"), one),
        link(&local, &decoy, Some("expresses"), one),
    ];
    db.apply(changes).await.unwrap();
    let other = make_node(&b, "same", one.0);
    let later = make_node(&b, "later", one.0);
    let second = make_node(&b, "second", two.0);
    let mut initial = make_changeset(
        Scope::Artifact(b.clone()),
        vec![other.clone(), later.clone()],
    );
    initial
        .edges
        .push(link(&other, &concept, Some("expresses"), one));
    db.apply(initial).await.unwrap();
    let mut edges = make_changeset(Scope::Artifact(b.clone()), vec![second.clone()]);
    edges
        .edges
        .push(link(&second, &concept, Some("expresses"), two));
    db.apply(edges).await.unwrap();
    let mut pending = make_changeset(Scope::Artifact(b.clone()), vec![]);
    pending.edges.push(link(
        &later,
        &concept,
        Some("expresses"),
        Snapshot::committed(3).unwrap(),
    ));
    db.apply(pending).await.unwrap();
    publish(&db, &a, one).await;
    let graph = CompactGraph::new(db.clone());
    for (pin, members) in [
        (two, json!([other.core.id, second.core.id])),
        (Snapshot::new(2_000_001), json!([])),
    ] {
        publish(&db, &b, pin).await;
        let h: Value =
            serde_json::from_slice(&graph.header(&a, &[], false, true).await.unwrap()).unwrap();
        assert_eq!(
            h["concept_groups"],
            json!([{"concept_id":concept.core.id,"slug":"topic","summary":"","summary_missing":true,"members":members}])
        );
    }
}
