//! Own-content and publication checks use the real adapter's public typed operations.
//! Point reads do not prove independent locator-window or range-history contracts.

use std::collections::BTreeMap;

use futures::TryStreamExt;

use hylla_model::{
    ArtifactRef, ChangeSet, Enrichment, EnrichmentStatus, HashHex, Node, OwnContentFingerprint,
    Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::{
    CasExpectation, CasIntent, INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest,
    IngestFinalize, Storage, StorageError, SummaryContentAnchor,
};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::make_located_node;

const BODY_B: &str = "fn b() { 2 }";
const REGION_B: &str = "0123456789abcdef";

fn artifact() -> ArtifactRef {
    ArtifactRef::new("source-frozen", "main").expect("artifact")
}

fn scope() -> Scope {
    Scope::Artifact(artifact())
}

fn snapshot(n: u32) -> Snapshot {
    Snapshot::committed(n.into()).expect("committed snapshot")
}

fn node_b() -> Node {
    let mut node = make_located_node(&artifact(), "b", snapshot(1).value(), REGION_B);
    node.core.content = Some(BODY_B.into());
    node.core.own_content_fingerprint =
        Some(OwnContentFingerprint::from_unit_bytes(BODY_B.as_bytes()));
    let locator = node.core.locator.as_mut().expect("locator");
    locator.end_byte = BODY_B.len() as u64;
    locator.end_col = BODY_B.len() as u32;
    node
}

fn moved_b(original: &Node) -> Node {
    let mut moved = original.clone();
    let locator = moved.core.locator.as_mut().expect("locator");
    locator.start_byte += 19;
    locator.end_byte += 19;
    locator.start_line += 2;
    locator.end_line += 2;
    locator.file_raw_hash = HashHex::parse("aaaaaaaaaaaaaaaa").expect("raw hash");
    locator.file_norm_hash = HashHex::parse("bbbbbbbbbbbbbbbb").expect("normal hash");
    moved
}

fn changes(nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        scope: scope(),
        nodes,
        edges: Vec::new(),
        evict_file_paths: Vec::new(),
    }
}

async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("real SQLite");
    storage.ensure_schema().await.expect("schema");
    storage
}

fn summary() -> Enrichment {
    Enrichment {
        algo_provenance: "source-frozen@0.0.1".into(),
        algo_version: "1".into(),
        review_due: false,
        last_reviewed_at: None,
        review_pass: 1,
        status: EnrichmentStatus::Enriched,
        summary: "B returns two.".into(),
    }
}

async fn submit_from_read(
    storage: &SqliteStorage,
    read: &Node,
) -> Result<hylla_model::ApplyReport, StorageError> {
    let mut submitted = read.clone();
    submitted.enrichment = Some(summary());
    Storage::apply_cas(
        storage,
        changes(vec![submitted]),
        CasExpectation {
            node_id: read.core.id.clone(),
            expected_version_start: read.version.version_start,
            intent: CasIntent::OwnContentEnrichmentSubmit {
                expected_content: SummaryContentAnchor::from_core(&read.core)?,
                expected_prior_enrichment: read.enrichment.clone(),
                children: BTreeMap::new(),
            },
        },
    )
    .await
}

#[test]
fn own_content_fingerprint_ignores_placement_and_file_hash_only_drift() {
    let original = node_b();
    let moved = moved_b(&original);
    assert_eq!(original.core.content.as_deref(), Some(BODY_B));
    assert_eq!(original.core.content, moved.core.content);
    assert_eq!(
        original.core.locator.as_ref().unwrap().region_hash,
        moved.core.locator.as_ref().unwrap().region_hash,
    );
    assert_ne!(original.core.locator, moved.core.locator);
    assert_eq!(
        SummaryContentAnchor::from_core(&original.core).expect("known original own content"),
        SummaryContentAnchor::from_core(&moved.core).expect("known moved own content"),
        "own-content identity must not change when literal B is unchanged",
    );
}

#[tokio::test]
async fn own_content_cas_accepts_unchanged_sqlite_control() {
    let storage = store().await;
    let original = published_b(&storage).await;
    submit_from_read(&storage, &original)
        .await
        .expect("unchanged CAS control");
    let accepted = Storage::get_node(&storage, &scope(), &original.core.id)
        .await
        .unwrap();
    assert_eq!(accepted.enrichment, Some(summary()));
    assert_eq!(accepted.version, original.version);
    assert_eq!(accepted.core.content.as_deref(), Some(BODY_B));
}

#[tokio::test]
async fn own_content_cas_accepts_placement_only_drift_in_real_sqlite() {
    let storage = store().await;
    let original = published_b(&storage).await;
    let moved = moved_b(&original);
    Storage::apply(&storage, changes(vec![moved.clone()]))
        .await
        .expect("typed placement drift fixture");
    let current = Storage::get_node(&storage, &scope(), &original.core.id)
        .await
        .unwrap();
    assert_eq!(current.version, original.version);
    assert_eq!(current.core.content.as_deref(), Some(BODY_B));
    assert_eq!(current.core.locator, moved.core.locator);
    submit_from_read(&storage, &original)
        .await
        .expect("own-content CAS must accept unchanged B despite placement drift");
    let accepted = Storage::get_node(&storage, &scope(), &original.core.id)
        .await
        .unwrap();
    assert_eq!(accepted.enrichment, Some(summary()));
    assert_eq!(accepted.version, original.version);
    assert_eq!(accepted.core.locator, moved.core.locator);
}

#[tokio::test]
async fn own_content_cas_rejects_actual_b_change_without_mutation() {
    let storage = store().await;
    let original = published_b(&storage).await;
    let mut changed = original.clone();
    changed.core.content = Some("fn b() { 3 }".into());
    assert_eq!(
        changed.core.own_content_fingerprint, original.core.own_content_fingerprint,
        "changed stored bytes deliberately retain the stale declared key",
    );
    Storage::apply(&storage, changes(vec![changed.clone()]))
        .await
        .expect("typed own-content drift");
    let before = Storage::get_node(&storage, &scope(), &original.core.id)
        .await
        .unwrap();
    assert_ne!(
        before.core.content_fingerprint(),
        original.core.content_fingerprint()
    );
    assert!(matches!(
        submit_from_read(&storage, &original).await,
        Err(StorageError::CasDrift {
            cause: hylla_storage::CasDriftCause::AnchorDrift,
            ..
        })
    ));
    assert_eq!(
        Storage::get_node(&storage, &scope(), &original.core.id)
            .await
            .unwrap(),
        before,
        "a refused stale summary must change no node fields",
    );
}

#[test]
fn summary_anchor_refuses_unknown_and_malformed_own_keys() {
    let mut unknown = node_b();
    unknown.core.own_content_fingerprint = None;
    assert!(matches!(
        SummaryContentAnchor::from_core(&unknown.core),
        Err(StorageError::CasDrift {
            cause: hylla_storage::CasDriftCause::MalformedIntent,
            ..
        })
    ));
    assert!(serde_json::from_str::<OwnContentFingerprint>("\"not-a-hash\"").is_err());
}

#[tokio::test]
async fn own_content_cas_rejects_repeated_grounding_without_mutation() {
    let storage = store().await;
    let original = published_b(&storage).await;
    submit_from_read(&storage, &original)
        .await
        .expect("first summary accepts");
    let before = Storage::get_node(&storage, &scope(), &original.core.id)
        .await
        .unwrap();
    assert!(matches!(
        submit_from_read(&storage, &original).await,
        Err(StorageError::CasDrift {
            cause: hylla_storage::CasDriftCause::AnchorDrift,
            ..
        })
    ));
    assert_eq!(
        Storage::get_node(&storage, &scope(), &original.core.id)
            .await
            .unwrap(),
        before,
    );
}

fn digest(token: char) -> IngestDigest {
    IngestDigest::new(token.to_string().repeat(64)).expect("digest")
}

async fn candidate(
    storage: &SqliteStorage,
    base: Option<Snapshot>,
    at: Snapshot,
    nodes: Vec<Node>,
) -> IngestCandidateApply {
    IngestCandidateApply {
        artifact: artifact(),
        expected_base: base,
        expected_mutation_epoch: Storage::artifact_mutation_epoch(storage, &artifact())
            .await
            .unwrap(),
        candidate: at,
        publication_mapping: None,
        request_digest: digest('a'),
        write_digest: digest('b'),
        changes: changes(nodes),
        retained_nodes: Vec::new(),
        geometry_effects: Vec::new(),
        authoritative_outbound_sources: Vec::new(),
        retained_summary_invalidations: Vec::new(),
        embeddings: Vec::new(),
        payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
        receipt_seed: vec![1],
    }
}

async fn finalize(storage: &SqliteStorage, request: &IngestCandidateApply) {
    Storage::finalize_ingest_candidate(
        storage,
        IngestFinalize {
            artifact: request.artifact.clone(),
            candidate: request.candidate,
            publication_mapping: None,
            request_digest: request.request_digest.clone(),
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: vec![2],
            split_label: None,
            structural_only: true,
        },
    )
    .await
    .expect("finalize");
}

async fn published_b(storage: &SqliteStorage) -> Node {
    let original = node_b();
    let request = candidate(storage, None, snapshot(1), vec![original.clone()]).await;
    Storage::apply_ingest_candidate(storage, request.clone())
        .await
        .expect("first candidate");
    finalize(storage, &request).await;
    Storage::get_node(storage, &scope(), &original.core.id)
        .await
        .expect("published B")
}

async fn moved_candidate(storage: &SqliteStorage, original: &Node) -> IngestCandidateApply {
    let mut moved = moved_b(original);
    moved.version = SnapshotWindow::open(snapshot(2));
    let mut request = candidate(storage, Some(snapshot(1)), snapshot(2), vec![moved]).await;
    request.changes.evict_file_paths =
        vec![original.core.locator.as_ref().unwrap().file_path.clone()];
    request
}

#[tokio::test]
async fn applied_candidate_is_not_public_current_until_finalize() {
    let storage = store().await;
    let published = published_b(&storage).await;
    let request = moved_candidate(&storage, &published).await;
    Storage::apply_ingest_candidate(&storage, request.clone())
        .await
        .expect("candidate TX1");
    let before_finalize = Storage::get_node(&storage, &scope(), &published.core.id)
        .await
        .unwrap();
    finalize(&storage, &request).await;
    let after_finalize = Storage::get_node(&storage, &scope(), &published.core.id)
        .await
        .unwrap();
    assert_eq!(
        after_finalize.core.locator,
        request.changes.nodes[0].core.locator
    );
    assert_eq!(after_finalize.version.version_start, snapshot(2));
    assert_eq!(
        before_finalize, published,
        "public current get_node must still serve the published generation before TX2",
    );
}

#[tokio::test]
async fn abandoned_candidate_restores_published_position_and_pinned_point_facts() {
    let storage = store().await;
    let published = published_b(&storage).await;
    let old_point = Storage::get_node_at(&storage, &scope(), &published.core.id, snapshot(1))
        .await
        .unwrap();
    let request = moved_candidate(&storage, &published).await;
    Storage::apply_ingest_candidate(&storage, request)
        .await
        .expect("candidate TX1");
    Storage::abandon_ingest_candidate(&storage, &artifact(), snapshot(2))
        .await
        .expect("abandon");
    assert_eq!(
        Storage::get_node(&storage, &scope(), &published.core.id)
            .await
            .unwrap(),
        published
    );
    assert_eq!(
        Storage::get_node_at(&storage, &scope(), &published.core.id, snapshot(1))
            .await
            .unwrap(),
        old_point,
    );
    assert_eq!(
        Storage::get_artifact(&storage, &artifact())
            .await
            .unwrap()
            .latest_version,
        snapshot(1)
    );
    assert!(
        Storage::ingest_checkpoint(&storage, &artifact())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn applied_candidate_stays_out_of_node_streams_and_closed_history() {
    let storage = store().await;
    let published = published_b(&storage).await;
    let request = moved_candidate(&storage, &published).await;
    Storage::apply_ingest_candidate(&storage, request.clone())
        .await
        .unwrap();

    let current: Vec<Node> = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope()),
            ..Default::default()
        })
        .try_collect()
        .await
        .unwrap();
    assert_eq!(current, vec![published.clone()]);
    let historical = Storage::get_node_at(&storage, &scope(), &published.core.id, snapshot(1))
        .await
        .unwrap();
    assert_eq!(historical, published);
    for predicate in [
        hylla_model::SnapshotPredicate::At(snapshot(2)),
        hylla_model::SnapshotPredicate::AtOrAfter(snapshot(2)),
        hylla_model::SnapshotPredicate::ClosedAfter(snapshot(1)),
    ] {
        let selected: Vec<Node> = storage
            .nodes(hylla_model::NodeQuery {
                scope: Some(scope()),
                snapshot: Some(predicate),
                ..Default::default()
            })
            .try_collect()
            .await
            .unwrap();
        assert!(selected.is_empty(), "unpublished candidate: {predicate:?}");
    }

    finalize(&storage, &request).await;
    let current = Storage::get_node(&storage, &scope(), &published.core.id)
        .await
        .unwrap();
    assert_eq!(current.core.locator, request.changes.nodes[0].core.locator);
    assert_eq!(current.version.version_start, snapshot(2));
    let closed: Vec<Node> = storage
        .nodes(hylla_model::NodeQuery {
            scope: Some(scope()),
            snapshot: Some(hylla_model::SnapshotPredicate::ClosedAfter(snapshot(1))),
            ..Default::default()
        })
        .try_collect()
        .await
        .unwrap();
    assert_eq!(closed.len(), 1);
    assert_eq!(closed[0].version.version_end, Some(snapshot(2)));
}

#[tokio::test]
async fn empty_candidate_retains_b_generation_and_pinned_point_without_fanout() {
    let storage = store().await;
    let published = published_b(&storage).await;
    let old_point = Storage::get_node_at(&storage, &scope(), &published.core.id, snapshot(1))
        .await
        .unwrap();
    let request = candidate(&storage, Some(snapshot(1)), snapshot(2), Vec::new()).await;
    let applied = Storage::apply_ingest_candidate(&storage, request.clone())
        .await
        .unwrap();
    assert_eq!(applied.checkpoint.embedding_report, Default::default());
    finalize(&storage, &request).await;
    assert_eq!(
        Storage::get_node(&storage, &scope(), &published.core.id)
            .await
            .unwrap(),
        published
    );
    assert_eq!(
        Storage::get_node_at(&storage, &scope(), &published.core.id, snapshot(1))
            .await
            .unwrap(),
        old_point,
    );
    assert_eq!(
        Storage::get_artifact(&storage, &artifact())
            .await
            .unwrap()
            .latest_version,
        snapshot(2)
    );
}
