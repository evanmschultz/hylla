use super::*;
use pretty_assertions::assert_eq;
use hylla_model::{EmbeddingFacet, OwnContentFingerprint, PlacementWindow};
use hylla_storage::{
    CandidateGenerationGuard, CandidatePlacementEffect, CandidatePlacementTarget, IngestCandidateApply,
    IngestDigest, IngestFinalize, PlacementCoordinates,
};
use hylla_test_support::fixture_server::{EmbeddingsReply, spawn_embeddings_server};
use std::time::Duration;

fn held_runtime() -> (
    hylla_ingest::embedding::ContentEmbeddingRuntime,
    tokio::sync::oneshot::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    let (entered, waiting) = tokio::sync::oneshot::channel();
    let entered = std::sync::Mutex::new(Some(entered));
    let (release, released) = std::sync::mpsc::channel();
    let (base, _) = spawn_embeddings_server(move |call| {
        if call.inputs.iter().any(|text| text == "held grounding") {
            if let Some(entered) = entered.lock().unwrap().take() {
                entered.send(()).unwrap();
                released.recv_timeout(Duration::from_secs(5)).expect("test releases held provider");
            }
        }
        EmbeddingsReply::Vectors(vec![crate::testing::expected_vector(); call.inputs.len()])
    });
    let model = "moved-anchor-fixture";
    let width = crate::testing::dimension();
    let client = hylla_llm::OpenAiCompat::bounded(
        format!("{base}/v1"), model, None, Duration::from_secs(10), Duration::from_secs(5),
        hylla_llm::DeclaredWidth { width, request: false },
    ).unwrap();
    let runtime = hylla_ingest::embedding::ContentEmbeddingRuntime::new(
        client,
        hylla_llm::GuardConfig {
            max_input_tokens: 8192, margin: 0, batch: crate::testing::one_request_limits(),
            flow: hylla_ingest::testing::shipped_flow(),
        },
        hylla_llm::TokenCounter::resolve(hylla_llm::CL100K_BASE).unwrap(),
        model, width, hylla_llm::FallbackPolicy::Reject,
    ).unwrap();
    (runtime, waiting, release)
}

fn pin(band: i64) -> Snapshot {
    Snapshot::committed(band).unwrap()
}

fn located(name: &str, text: Option<&str>, start: u64, end: u64, source: &str, band: i64) -> ModelNode {
    let hash = |text: &str| OwnContentFingerprint::from_unit_bytes(text.as_bytes()).as_hash().clone();
    let mut n = hylla_test_support::fixtures::make_located_node(
        &artifact(), name, pin(band).value(), "0000000000000000",
    );
    if name == "parent" {
        n.core.kind = "file.Source".into();
    }
    n.core.content = text.map(str::to_owned);
    let l = n.core.locator.as_mut().unwrap();
    l.start_byte = start;
    l.end_byte = end;
    l.start_col = start as u32;
    l.end_col = end as u32;
    l.file_raw_hash = hash(source);
    l.file_norm_hash = hash(source);
    l.region_hash = hash(&source[start as usize..end as usize]);
    n
}

fn geometry(n: &ModelNode, band: i64) -> CandidatePlacementEffect {
    let l = n.core.locator.as_ref().unwrap();
    CandidatePlacementEffect {
        target: CandidatePlacementTarget::CandidateNew(n.core.id.clone()),
        expected: None,
        coordinates: PlacementCoordinates {
            file_path: l.file_path.to_string(), start_byte: l.start_byte, end_byte: l.end_byte,
            start_line: l.start_line, start_col: l.start_col, end_line: l.end_line, end_col: l.end_col,
        },
        valid_during: PlacementWindow::snapshot(SnapshotWindow::open(pin(band))).unwrap(),
    }
}

async fn publish(storage: &SqliteStorage, band: i64, mut nodes: Vec<ModelNode>, moved: Option<CandidatePlacementEffect>) {
    let mut edge = contains_edge(&artifact(), "parent", "child");
    edge.version = SnapshotWindow::open(pin(band));
    edge.span = Some(hylla_model::ContainsSpan {
        ordinal: 0, start: if band == 1 { 0 } else { 1 }, end: if band == 1 { 2 } else { 3 },
    });
    let mut edges = vec![edge];
    if band > 1 {
        let mut prefix = located("prefix", Some("x"), 0, 1, "xcd", band);
        prefix.core.kind = "code.block".into();
        nodes.push(prefix);
        let mut prefix_edge = contains_edge(&artifact(), "parent", "prefix");
        prefix_edge.version = SnapshotWindow::open(pin(band));
        prefix_edge.span = Some(hylla_model::ContainsSpan { ordinal: 0, start: 0, end: 1 });
        edges[0].span.as_mut().unwrap().ordinal = 1;
        edges.push(prefix_edge);
    }
    let mut effects = nodes.iter().map(|n| geometry(n, band)).collect::<Vec<_>>();
    effects.extend(moved);
    let digest = IngestDigest::new("a".repeat(64)).unwrap();
    storage.apply_ingest_candidate(IngestCandidateApply {
        artifact: artifact(), expected_base: (band > 1).then(|| pin(band - 1)),
        expected_mutation_epoch: storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
        candidate: pin(band), publication_mapping: None, request_digest: digest.clone(),
        write_digest: IngestDigest::new("b".repeat(64)).unwrap(),
        changes: ChangeSet { scope: Scope::Artifact(artifact()), nodes, edges, evict_file_paths: vec![] },
        retained_nodes: vec![], geometry_effects: effects, authoritative_outbound_sources: vec![],
        retained_summary_invalidations: vec![], embeddings: vec![],
        payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION, receipt_seed: vec![1],
    }).await.unwrap();
    storage.finalize_ingest_candidate(IngestFinalize {
        artifact: artifact(), candidate: pin(band), publication_mapping: None, request_digest: digest,
        payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION, result_receipt: vec![2],
        split_label: None, structural_only: true,
    }).await.unwrap();
}

async fn moved_store() -> (Arc<SqliteStorage>, ModelNode) {
    let storage = Arc::new(SqliteStorage::open_in_memory().await.unwrap());
    storage.configure_embedding_dim(crate::testing::dimension()).unwrap();
    storage.ensure_schema().await.unwrap();
    let child = located("child", Some("cd"), 0, 2, "cd", 1);
    publish(&storage, 1, vec![located("parent", None, 0, 2, "cd", 1), child.clone()], None).await;
    let scope = Scope::Artifact(artifact());
    let windows = storage.node_windows(&scope, &child.core.id).await.unwrap();
    let guard = CandidateGenerationGuard {
        node_id: child.core.id.clone(), expected_uuid: windows[0].uuid.clone(),
        expected_version_start: child.version.version_start,
    };
    let expected = storage.candidate_placement(&artifact(), &guard).await.unwrap().unwrap();
    let mut effect = geometry(&located("child", Some("cd"), 1, 3, "xcd", 2), 2);
    effect.target = CandidatePlacementTarget::Existing(guard);
    effect.expected = Some(expected);
    publish(&storage, 2, vec![located("parent", None, 0, 3, "xcd", 2)], Some(effect)).await;
    let raw = storage.get_mutation_node(&scope, &child.core.id).await.unwrap();
    assert_eq!(raw, child);
    let served = storage.get_node(&scope, &child.core.id).await.unwrap();
    assert_eq!(served.core.locator.as_ref().unwrap().start_byte, 1);
    assert_eq!(raw.core.locator.as_ref().unwrap().start_byte, 0);
    assert_ne!(served.core.content_fingerprint(), raw.core.content_fingerprint());
    (storage, child)
}

fn params(n: &ModelNode, summary: &str) -> SubmitSummaryParams {
    SubmitSummaryParams {
        caller_id: None, node_id: None, artifact_id: artifact().artifact_id.to_string(),
        branch: artifact().branch.to_string(), items: vec![SummarySubmissionParam {
            node_id: n.core.id.to_string(), summary: summary.into(),
            algo_provenance: "summary-fixture@1".into(), algo_version: "1".into(),
        }],
    }
}

fn item(n: &ModelNode) -> hylla_enrich::SummarySubmission {
    hylla_enrich::SummarySubmission {
        node_id: n.core.id.clone(),
        enrichment: hylla_model::Enrichment {
            algo_provenance: "summary-fixture@1".into(), algo_version: "1".into(),
            review_due: false, last_reviewed_at: None, review_pass: 0,
            status: hylla_model::EnrichmentStatus::Enriched, summary: "grounded fixture summary".into(),
        },
    }
}

async fn raw_context(server: &HyllaServer, n: &ModelNode) -> hylla_enrich::EnrichmentContext {
    let adapter = StorageAdapter(server.storage());
    let scope = &n.core.scope;
    let raw = server.storage().get_mutation_node(scope, &n.core.id).await.unwrap();
    let children = hylla_enrich::handlers::context::containment_children(&adapter, scope, &n.core.id).await.unwrap();
    hylla_enrich::EnrichmentContext {
        node: raw, target_eligibility: hylla_enrich::Eligibility::Summarizable,
        children: hylla_enrich::handlers::context::resolve_children(
            &adapter, server.eligibility().unwrap(), scope, &children,
        ).await.unwrap(),
        dependencies: vec![], own_content: None,
    }
}

async fn handler_submit(server: &HyllaServer, context: hylla_enrich::EnrichmentContext, n: &ModelNode)
    -> Result<(), hylla_enrich::HandlerError<hylla_storage::StorageError>>
{
    let content = server.content_embedding().unwrap();
    let runtime = hylla_enrich::SummaryEmbeddingRuntime::new(
        content.bounded(), content.guard().clone(), *content.token_counter(), content.model(), content.dimension(),
    ).unwrap();
    hylla_enrich::handlers::submit::submit_summary(&StorageAdapter(server.storage()), &runtime, &n.core.scope, context, item(n)).await
}

#[tokio::test]
async fn handler_moved_retained_target_and_child_accept_fresh_raw_anchors() {
    let (storage, child) = moved_store().await;
    let scope = child.core.scope.clone();
    let windows = storage.node_windows(&scope, &child.core.id).await.unwrap();
    let server = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
    handler_submit(&server, raw_context(&server, &child).await, &child).await.unwrap();
    let parent = storage.get_mutation_node(&scope, &node(&artifact(), "parent", "file.Source").core.id).await.unwrap();
    let context = raw_context(&server, &parent).await;
    let raw_child = storage.get_mutation_node(&scope, &child.core.id).await.unwrap();
    assert_eq!(context.children.iter().find(|c| c.id == child.core.id).unwrap().content_fingerprint, raw_child.core.content_fingerprint());
    let child_vectors = storage.embedding_rows_snapshot(&scope).await.unwrap();
    assert_eq!(child_vectors.len(), 1);
    assert_eq!(child_vectors[0].node_id, child.core.id);
    handler_submit(&server, context, &parent).await.unwrap();
    assert_eq!(storage.node_windows(&scope, &child.core.id).await.unwrap(), windows);
    assert_eq!(storage.get_node(&scope, &child.core.id).await.unwrap().core.locator.unwrap().start_byte, 1);
    let rows = storage.embedding_rows_snapshot(&scope).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().find(|r| r.node_id == child.core.id).unwrap(), &child_vectors[0]);
    for row in rows {
        assert_eq!(row.facet, EmbeddingFacet::Summary);
        assert!(row.version_end.is_none());
        assert_eq!(row.embedding, crate::testing::expected_vector().iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn mcp_moved_retained_target_and_child_roundtrip() {
    let (storage, child) = moved_store().await;
    let server = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
    let parent = storage.get_mutation_node(&child.core.scope, &node(&artifact(), "parent", "file.Source").core.id).await.unwrap();
    let windows = storage.node_windows(&child.core.scope, &child.core.id).await.unwrap();
    for n in [&child, &parent] {
        let Json(out) = server.hylla_submit_summary_tool(Parameters(params(n, "grounded current summary"))).await.unwrap();
        assert_eq!(out.outcomes.len(), 1);
        assert!(out.outcomes[0].accepted, "{out:?}");
        assert_eq!(storage.get_mutation_node(&n.core.scope, &n.core.id).await.unwrap().enrichment.unwrap().review_pass, 1);
    }
    assert_eq!(storage.node_windows(&child.core.scope, &child.core.id).await.unwrap(), windows);
    assert_eq!(storage.get_node(&child.core.scope, &child.core.id).await.unwrap().core.locator.unwrap().start_byte, 1);
    let rows = storage.embedding_rows_snapshot(&child.core.scope).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.facet == EmbeddingFacet::Summary && r.version_end.is_none()));
    for n in [&child, &parent] {
        let row = rows.iter().find(|r| r.node_id == n.core.id).unwrap();
        assert_eq!(row.version_start, n.version.version_start);
        assert_eq!(row.embedding, crate::testing::expected_vector().iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn mcp_moved_retained_target_and_child_drift_leave_rows_unchanged() {
    use futures::TryStreamExt;
    for child_drift in [false, true] {
        let (storage, child) = moved_store().await;
        let scope = child.core.scope.clone();
        let (runtime, waiting, release) = held_runtime();
        let server = HyllaServer::with_ephemeral_gdd_wal(
            ScopeBinding::unrestricted(), storage.clone(), Ok(runtime),
        ).with_eligibility(crate::testing::eligibility_policy());
        let target = if child_drift {
            let out = server.run_submit_summary(params(&child, "accepted child control")).await.unwrap();
            assert!(out.outcomes[0].accepted, "{out:?}");
            storage.get_mutation_node(&scope, &node(&artifact(), "parent", "file.Source").core.id).await.unwrap()
        } else { child.clone() };
        let submit = server.hylla_submit_summary_tool(Parameters(params(&target, "held grounding")));
        let drift = async {
            tokio::time::timeout(Duration::from_secs(5), waiting).await.expect("submit reaches provider").unwrap();
            let mut changed = storage.get_mutation_node(&scope, &child.core.id).await.unwrap();
            changed.version = SnapshotWindow::open(pin(3));
            changed.enrichment = Some(item(&child).enrichment);
            changed.enrichment.as_mut().unwrap().summary = "concurrent current enrichment".into();
            storage.apply(ChangeSet {
                scope: scope.clone(), nodes: vec![changed], edges: vec![], evict_file_paths: vec![],
            }).await.unwrap();
            let query = NodeQuery {
                scope: Some(scope.clone()), snapshot: Some(hylla_model::SnapshotPredicate::AtOrAfter(pin(1))),
                ..Default::default()
            };
            let nodes = storage.nodes(query).try_collect::<Vec<_>>().await.unwrap();
            let target_windows = storage.node_windows(&scope, &target.core.id).await.unwrap();
            let child_windows = storage.node_windows(&scope, &child.core.id).await.unwrap();
            let vectors = storage.embedding_rows_snapshot(&scope).await.unwrap();
            release.send(()).unwrap();
            (nodes, target_windows, child_windows, vectors)
        };
        let (out, (before, target_windows, child_windows, vectors)) = tokio::join!(submit, drift);
        let Json(out) = out.unwrap();
        assert_eq!(out.outcomes.len(), 1);
        assert!(!out.outcomes[0].accepted, "{out:?}");
        assert!(out.outcomes[0].error.is_some());
        assert_eq!(storage.nodes(NodeQuery {
            scope: Some(scope.clone()), snapshot: Some(hylla_model::SnapshotPredicate::AtOrAfter(pin(1))),
            ..Default::default()
        }).try_collect::<Vec<_>>().await.unwrap(), before);
        assert_eq!(storage.node_windows(&scope, &target.core.id).await.unwrap(), target_windows);
        assert_eq!(storage.node_windows(&scope, &child.core.id).await.unwrap(), child_windows);
        assert_eq!(storage.embedding_rows_snapshot(&scope).await.unwrap(), vectors);
    }
}

#[tokio::test]
async fn handler_moved_retained_target_and_child_drift_leave_rows_unchanged() {
    for child_drift in [false, true] {
        let (storage, child) = moved_store().await;
        let scope = child.core.scope.clone();
        let server = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
        let target = if child_drift {
            handler_submit(&server, raw_context(&server, &child).await, &child).await.unwrap();
            storage.get_mutation_node(&scope, &node(&artifact(), "parent", "file.Source").core.id).await.unwrap()
        } else { child.clone() };
        let context = raw_context(&server, &target).await;
        let mut changed = storage.get_mutation_node(&scope, &child.core.id).await.unwrap();
        changed.version = SnapshotWindow::open(pin(3));
        // Enrichment drift leaves byte ownership and serving geometry valid.
        changed.enrichment = Some(item(&child).enrichment);
        changed.enrichment.as_mut().unwrap().summary = "concurrent child summary".into();
        storage.apply(ChangeSet { scope: scope.clone(), nodes: vec![changed], edges: vec![], evict_file_paths: vec![] }).await.unwrap();
        let before = storage.get_mutation_node(&scope, &target.core.id).await.unwrap();
        let windows = storage.node_windows(&scope, &target.core.id).await.unwrap();
        let vectors = storage.embedding_rows_snapshot(&scope).await.unwrap();
        let error = handler_submit(&server, context, &target).await.unwrap_err();
        assert!(matches!(error, hylla_enrich::HandlerError::Store(hylla_storage::StorageError::CasDrift { .. })), "{error:?}");
        assert_eq!(storage.get_mutation_node(&scope, &target.core.id).await.unwrap(), before);
        assert_eq!(storage.node_windows(&scope, &target.core.id).await.unwrap(), windows);
        assert_eq!(storage.embedding_rows_snapshot(&scope).await.unwrap(), vectors);
    }
}
