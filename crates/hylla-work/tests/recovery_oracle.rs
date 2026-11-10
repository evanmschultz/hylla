#[path = "../../../app/src-tauri/tests/real_app/recovery_oracle.rs"]
mod recovery_oracle;

use std::panic::AssertUnwindSafe;

use futures::{FutureExt, TryStreamExt};
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, NodeId, Scope, Snapshot,
    SnapshotWindow,
};
use hylla_work::{
    Author, NewNotice, NewWorkNode, NoticeKind, NoticeSource, WorkEdgeKind, WorkGraph, WorkNode,
    WorkNodeKind,
};
use uuid::Uuid;

struct Fixture {
    _dir: tempfile::TempDir,
    graph: WorkGraph,
    a: WorkNode,
    b: WorkNode,
    comment: WorkNode,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("oracle tempdir");
    let mut declaration = hylla_config::Cascade::new();
    declaration.push(
        hylla_config::Layer::defaults(hylla_config::STORAGE_WRITE_DEFAULTS_TOML)
            .expect("storage defaults"),
    );
    declaration.push(
        hylla_config::Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML)
            .expect("work defaults"),
    );
    let path =
        camino::Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("owned work path");
    let graph = WorkGraph::open_at(&path, &declaration)
        .await
        .expect("real work adapter");
    let a = board_card(&graph, "oracle-card-a").await;
    let b = board_card(&graph, "oracle-card-b").await;
    let comment = add(
        &graph,
        WorkNodeKind::Comment,
        "oracle-comment",
        &[(WorkEdgeKind::On, a.id.clone())],
    )
    .await;
    Fixture {
        _dir: dir,
        graph,
        a,
        b,
        comment,
    }
}

/// A card sits in a column or belongs to a run; a board card needs no run.
async fn board_card(graph: &WorkGraph, key: &str) -> WorkNode {
    graph
        .create_card(
            hylla_work::NewCard {
                key: key.into(),
                author: Author::new("oracle-fixture").expect("fixture author"),
                title: key.into(),
                column: "todo".into(),
                body: key.into(),
                to: Vec::new(),
            },
            &hylla_work::DeclaredColumns::new(["todo"]).expect("declared columns"),
        )
        .await
        .expect("fixture card")
}

async fn add(
    graph: &WorkGraph,
    kind: WorkNodeKind,
    key: &str,
    links: &[(WorkEdgeKind, NodeId)],
) -> WorkNode {
    graph
        .create(
            NewWorkNode {
                kind,
                key: key.into(),
                author: Author::new("oracle-fixture").expect("fixture author"),
                body: key.into(),
                to: Vec::new(),
            },
            links,
        )
        .await
        .expect("fixture node")
}

async fn band(graph: &WorkGraph) -> i64 {
    graph
        .high_water()
        .await
        .expect("committed high water")
        .value()
        / Snapshot::SCALE
}

fn scope() -> Scope {
    Scope::Artifact(ArtifactRef::new("hylla.work", "main").expect("work scope"))
}

fn evidence(first: i64, last: i64, fixture: &Fixture) -> serde_json::Value {
    serde_json::json!({
        "failure": first,
        "recovery": last,
        "comments": [fixture.comment.id.as_str()],
    })
}

fn notice(comment: &str) -> NewNotice {
    NewNotice {
        key: Uuid::new_v4(),
        source: NoticeSource::Terminal,
        agent: "oracle-fixture".into(),
        kind: NoticeKind::Question,
        tab_id: 0,
        leaf_id: 0,
        session: None,
        shell_pid: None,
        title: Some("fixture notice".into()),
        question_id: Some(comment.into()),
        origin: Some("oracle".into()),
        read: false,
    }
}

// Explicit fixture membership also proves edge-only faults leave node payloads unchanged.
async fn expect_band(
    f: &Fixture,
    at: i64,
    notices: &[WorkNode],
    edges: &[(NodeId, WorkEdgeKind, NodeId)],
) {
    let head = f
        .graph
        .head_at(Snapshot::committed(at).expect("fixture band"))
        .await
        .expect("real temporal read");
    let mut cards = head.ids_of(WorkNodeKind::Card);
    cards.sort();
    let mut expected_cards = vec![f.a.id.clone(), f.b.id.clone()];
    expected_cards.sort();
    assert_eq!(
        cards, expected_cards,
        "ORACLE_SETUP: card membership at={at}"
    );
    assert_eq!(
        head.ids_of(WorkNodeKind::Comment),
        vec![f.comment.id.clone()],
        "ORACLE_SETUP: comment membership at={at}"
    );
    let mut actual_notices = head.ids_of(WorkNodeKind::Notice);
    actual_notices.sort();
    let mut expected_notices: Vec<_> = notices
        .iter()
        .filter(|n| n.kind == WorkNodeKind::Notice)
        .map(|n| n.id.clone())
        .collect();
    expected_notices.sort();
    assert_eq!(
        actual_notices, expected_notices,
        "ORACLE_SETUP: Notice membership at={at}"
    );
    let mut actual_edges = Vec::new();
    for node in [&f.a, &f.b, &f.comment].into_iter().chain(notices.iter()) {
        assert_eq!(
            head.node(&node.id).expect("fixture node at band"),
            *node,
            "ORACLE_SETUP: node payload at={at}"
        );
        for edge in head.edges_from(&node.id).expect("typed fixture edges") {
            actual_edges.push((edge.from, edge.kind, edge.to));
        }
    }
    assert_eq!(
        actual_edges.len(),
        edges.len(),
        "ORACLE_SETUP: edge count at={at}"
    );
    for expected in edges {
        assert!(
            actual_edges.contains(expected),
            "ORACLE_SETUP: missing edge at={at}: {expected:?}"
        );
    }
    // Both board cards land with the one node of the column they sit in.
    assert_eq!(
        head.ids_of(WorkNodeKind::Column).len(),
        1,
        "ORACLE_SETUP: column membership at={at}"
    );
    assert_eq!(
        head.rows_read(),
        3 + 1 + notices.len() + edges.len(),
        "ORACLE_SETUP: undeclared rows at={at}"
    );
}

fn on(f: &Fixture) -> (NodeId, WorkEdgeKind, NodeId) {
    (f.comment.id.clone(), WorkEdgeKind::On, f.a.id.clone())
}

async fn check(f: &Fixture, first: i64, last: i64) -> Result<(), Box<dyn std::any::Any + Send>> {
    AssertUnwindSafe(recovery_oracle::check_recovery(
        &f.graph,
        &evidence(first, last, f),
    ))
    .catch_unwind()
    .await
}

#[tokio::test]
async fn recovery_control_requires_the_committed_offender_inside_its_window() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    let offender = add(&f.graph, WorkNodeKind::Comment, "committed-offender", &[]).await;
    let last = band(&f.graph).await;
    let evidence = serde_json::json!({
        "failure": first,
        "recovery": last,
        "comments": [f.comment.id.as_str(), offender.id.as_str()],
        "offender": { "band": last, "id": offender.id.as_str() },
    });
    recovery_oracle::require_committed_offender(&f.graph, &evidence).await;
}

#[tokio::test]
async fn recovery_control_unchanged_committed_band() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    expect_band(&f, first, &[], &[on(&f)]).await;
    assert!(
        check(&f, first, first).await.is_ok(),
        "ORACLE_CONTROL: unchanged band rejected"
    );
}

#[tokio::test]
async fn recovery_control_fixture_notice_creation_and_retirement() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    let baseline = recovery_oracle::metadata_checkpoint(&f.graph).await;
    let input = notice(f.comment.id.as_str());
    let key = input.key;
    f.graph
        .notice_add(input)
        .await
        .expect("fixture Notice creation");
    let added = band(&f.graph).await;
    assert_eq!(added, first, "ORACLE_SETUP: Notice preserves graph band");
    let created = recovery_oracle::metadata_checkpoint(&f.graph).await;
    assert_eq!(created.revision, baseline.revision + 1);
    assert_eq!(created.notices.len(), 1, "ORACLE_SETUP: one Notice");
    assert_eq!(
        created.notices[0].record.question_id.as_deref(),
        Some(f.comment.id.as_str()),
        "ORACLE_SETUP: fixture Notice target"
    );
    f.graph
        .notices_clear(&[key])
        .await
        .expect("fixture Notice retirement");
    let last = band(&f.graph).await;
    assert_eq!(
        last, added,
        "ORACLE_SETUP: Notice retirement preserves graph band"
    );
    let retired = recovery_oracle::metadata_checkpoint(&f.graph).await;
    assert_eq!(retired.revision, created.revision + 1);
    assert!(retired.notices.is_empty());
    expect_band(&f, first, &[], &[on(&f)]).await;
    recovery_oracle::check_recovery_with_checkpoints(
        &f.graph,
        &evidence(first, last, &f),
        &[baseline, created, retired],
    )
    .await;
}

#[tokio::test]
async fn recovery_control_rejects_transient_forbidden_row_between_equal_endpoints() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    let baseline = recovery_oracle::metadata_checkpoint(&f.graph).await;
    let input = notice("hylla.work@main/comment/not-the-fixture");
    let key = input.key;
    f.graph
        .notice_add(input)
        .await
        .expect("foreign Notice creation");
    let middle = band(&f.graph).await;
    assert_eq!(
        middle, first,
        "ORACLE_SETUP: transient notice preserves graph band"
    );
    let created = recovery_oracle::metadata_checkpoint(&f.graph).await;
    assert_eq!(created.revision, baseline.revision + 1);
    assert_eq!(
        created.notices.len(),
        1,
        "ORACLE_SETUP: one transient Notice"
    );
    assert_eq!(created.notices[0].key, key);
    f.graph
        .notices_clear(&[key])
        .await
        .expect("foreign Notice retirement");
    let last = band(&f.graph).await;
    assert_eq!(
        last, middle,
        "ORACLE_SETUP: transient retirement preserves graph band"
    );
    let retired = recovery_oracle::metadata_checkpoint(&f.graph).await;
    assert_eq!(retired.revision, created.revision + 1);
    assert_eq!(
        baseline.notices, retired.notices,
        "equal endpoints must not hide transient state"
    );
    expect_band(&f, first, &[], &[on(&f)]).await;
    let panic = AssertUnwindSafe(recovery_oracle::check_recovery_with_checkpoints(
        &f.graph,
        &evidence(first, last, &f),
        &[baseline, created, retired],
    ))
    .catch_unwind()
    .await
    .expect_err("ORACLE_CONTROL: transient forbidden row accepted");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .expect("oracle panic text");
    assert!(
        message.contains("Notice is not for fixture comment"),
        "ORACLE_CONTROL: wrong rejection: {message}"
    );
}

fn expect_rejection(panic: Box<dyn std::any::Any + Send>, expected: &str) {
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied())
        .expect("oracle panic text");
    assert!(
        message.contains(expected),
        "ORACLE_CONTROL: wrong rejection: {message}"
    );
}

#[tokio::test]
async fn recovery_control_receipt_allowlist_and_forbidden_insertions() {
    for (target_fixture, recipient, stage, allowed) in [
        (true, "developer", hylla_work::ReceiptStage::Received, true),
        (
            false,
            "developer",
            hylla_work::ReceiptStage::Received,
            false,
        ),
        (
            true,
            "oracle-fixture",
            hylla_work::ReceiptStage::Received,
            false,
        ),
        (
            true,
            "developer",
            hylla_work::ReceiptStage::Delivered,
            false,
        ),
        (true, "developer", hylla_work::ReceiptStage::Pushed, false),
    ] {
        let f = fixture().await;
        let first = band(&f.graph).await;
        let baseline = recovery_oracle::metadata_checkpoint(&f.graph).await;
        assert!(baseline.receipts.is_empty(), "ORACLE_SETUP: empty receipts");
        let target = if target_fixture {
            &f.comment.id
        } else {
            &f.b.id
        };
        let write = f
            .graph
            .record_receipt(
                target,
                &Author::new(recipient).expect("control recipient"),
                stage,
            )
            .await
            .expect("real receipt insertion");
        assert!(write.written, "ORACLE_SETUP: first receipt insertion");
        let inserted = recovery_oracle::metadata_checkpoint(&f.graph).await;
        assert_eq!(inserted.revision, baseline.revision + 1);
        assert_eq!(inserted.receipts.len(), 1);
        let receipt = &inserted.receipts[0];
        assert_eq!(&receipt.item, target);
        assert_eq!(receipt.recipient, recipient);
        assert_eq!(receipt.stage, stage);
        assert_eq!(receipt.id, write.node.id);
        assert!(!receipt.uuid.is_empty() && !receipt.at.is_empty());
        assert_eq!(band(&f.graph).await, first, "receipt preserves graph band");
        expect_band(&f, first, &[], &[on(&f)]).await;
        let mut declared = evidence(first, first, &f);
        declared["receipt_items"] = serde_json::json!([f.comment.id.as_str()]);
        let checkpoints = [baseline, inserted];
        if allowed {
            expect_rejection(
                AssertUnwindSafe(recovery_oracle::check_recovery_with_checkpoints(
                    &f.graph,
                    &evidence(first, first, &f),
                    &checkpoints,
                ))
                .catch_unwind()
                .await
                .expect_err("undeclared fixture receipt accepted"),
                "RECOVERY_RECEIPT_INSERTION",
            );
        }
        let result = AssertUnwindSafe(recovery_oracle::check_recovery_with_checkpoints(
            &f.graph,
            &declared,
            &checkpoints,
        ))
        .catch_unwind()
        .await;
        if allowed {
            assert!(result.is_ok(), "ORACLE_CONTROL: declared Received rejected");
        } else {
            expect_rejection(
                result.expect_err("forbidden receipt accepted"),
                "RECOVERY_RECEIPT_INSERTION",
            );
        }
    }
}

#[tokio::test]
async fn recovery_control_receipt_payload_conservation() {
    let f = fixture().await;
    f.graph
        .record_receipt(
            &f.comment.id,
            &Author::new("developer").expect("recipient"),
            hylla_work::ReceiptStage::Received,
        )
        .await
        .expect("real baseline receipt");
    let baseline = recovery_oracle::metadata_checkpoint(&f.graph).await;
    assert_eq!(baseline.receipts.len(), 1);
    let comments = [f.comment.id.to_string()].into_iter().collect();
    // Synthetic checkpoint controls isolate every field of an existing real row.
    for field in [
        "id",
        "uuid",
        "item",
        "recipient",
        "stage",
        "author_id",
        "at",
        "removed",
    ] {
        let mut changed = baseline.clone();
        changed.revision += 1;
        let row = &mut changed.receipts[0];
        match field {
            "id" => row.id = f.b.id.clone(),
            "uuid" => row.uuid = Uuid::new_v4().to_string(),
            "item" => row.item = f.b.id.clone(),
            "recipient" => row.recipient = "oracle-fixture".into(),
            "stage" => row.stage = hylla_work::ReceiptStage::Delivered,
            "author_id" => row.author_id = Some("forbidden-author-identity".into()),
            "at" => row.at = "2000-01-01T00:00:00Z".into(),
            "removed" => changed.receipts.clear(),
            _ => unreachable!(),
        }
        expect_rejection(
            std::panic::catch_unwind(|| {
                recovery_oracle::check_metadata_checkpoints(
                    &[baseline.clone(), changed],
                    &comments,
                    &comments,
                );
            })
            .expect_err("existing receipt mutation accepted"),
            "RECOVERY_RECEIPT_CONSERVATION",
        );
    }
    let duplicate = f
        .graph
        .record_receipt(
            &f.comment.id,
            &Author::new("developer").expect("recipient"),
            hylla_work::ReceiptStage::Received,
        )
        .await
        .expect("duplicate acknowledgment");
    assert!(!duplicate.written, "ORACLE_SETUP: duplicate must not write");
    let unchanged = recovery_oracle::metadata_checkpoint(&f.graph).await;
    assert_eq!(unchanged.revision, baseline.revision);
    assert_eq!(
        unchanged.receipts, baseline.receipts,
        "complete first-write payload retained"
    );
    recovery_oracle::check_metadata_checkpoints(
        &[baseline.clone(), unchanged],
        &comments,
        &comments,
    );
    let first = band(&f.graph).await;
    // Later channel activity is outside the declared stopped observation interval.
    f.graph
        .record_receipt(
            &f.b.id,
            &Author::new("oracle-fixture").expect("later recipient"),
            hylla_work::ReceiptStage::Pushed,
        )
        .await
        .expect("post-stop channel activity");
    recovery_oracle::check_recovery_with_checkpoints(
        &f.graph,
        &evidence(first, first, &f),
        &[baseline.clone(), baseline],
    )
    .await;
}

#[tokio::test]
async fn recovery_control_rejects_metadata_gap_and_unrevisioned_receipt() {
    let f = fixture().await;
    let baseline = recovery_oracle::metadata_checkpoint(&f.graph).await;
    f.graph
        .record_receipt(
            &f.comment.id,
            &Author::new("developer").expect("recipient"),
            hylla_work::ReceiptStage::Received,
        )
        .await
        .expect("real receipt");
    let inserted = recovery_oracle::metadata_checkpoint(&f.graph).await;
    let comments = [f.comment.id.to_string()].into_iter().collect();
    let mut gap = inserted.clone();
    gap.revision = baseline.revision + 2;
    expect_rejection(
        std::panic::catch_unwind(|| {
            recovery_oracle::check_metadata_checkpoints(
                &[baseline.clone(), gap],
                &comments,
                &comments,
            );
        })
        .expect_err("metadata gap accepted"),
        "missing intermediate metadata checkpoint",
    );
    let mut unrevisioned = inserted;
    unrevisioned.revision = baseline.revision;
    expect_rejection(
        std::panic::catch_unwind(|| {
            recovery_oracle::check_metadata_checkpoints(
                &[baseline, unrevisioned],
                &comments,
                &comments,
            );
        })
        .expect_err("unrevisioned receipt accepted"),
        "receipt state changed without a metadata revision",
    );
}

#[tokio::test]
async fn recovery_control_rejects_transient_non_notice_between_equal_endpoints() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    let row = add(&f.graph, WorkNodeKind::Run, "transient-run", &[]).await;
    let middle = band(&f.graph).await;
    assert_eq!(middle, first + 1, "ORACLE_SETUP: Run creation band");
    let mut stored = f
        .graph
        .storage()
        .get_node(&scope(), &row.id)
        .await
        .expect("real transient Run row");
    stored.version = stored
        .version
        .close(Snapshot::committed(middle + 1).expect("retire band"))
        .expect("close transient Run");
    f.graph
        .storage()
        .apply(ChangeSet {
            scope: scope(),
            nodes: vec![stored],
            edges: Vec::new(),
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("owned transient Run retirement");
    let last = band(&f.graph).await;
    assert_eq!(last, middle + 1, "ORACLE_SETUP: Run retirement band");
    expect_band(&f, first, &[], &[on(&f)]).await;
    expect_band(&f, middle, std::slice::from_ref(&row), &[on(&f)]).await;
    expect_band(&f, last, &[], &[on(&f)]).await;
    for (at, expected) in [
        (first, Vec::new()),
        (middle, vec![row.id]),
        (last, Vec::new()),
    ] {
        let head = f
            .graph
            .head_at(Snapshot::committed(at).expect("Run control band"))
            .await
            .expect("real temporal Run membership");
        assert_eq!(
            head.ids_of(WorkNodeKind::Run),
            expected,
            "ORACLE_SETUP: Run membership at={at}"
        );
    }
    expect_rejection(
        check(&f, first, last)
            .await
            .expect_err("transient Run accepted"),
        "non-Notice added during recovery",
    );
}

async fn apply_edges(f: &Fixture, edges: Vec<Edge>) {
    f.graph
        .storage()
        .apply(ChangeSet {
            scope: scope(),
            nodes: Vec::new(),
            edges,
            evict_file_paths: Vec::new(),
        })
        .await
        .expect("owned edge-only fixture write");
}

fn extra_edge(f: &Fixture, at: i64) -> Edge {
    Edge {
        from: f.a.id.clone(),
        to: f.b.id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("refers_to".into()),
        scope: scope(),
        algo_provenance: "fixture".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        version: SnapshotWindow::open(Snapshot::committed(at).expect("edge band")),
        span: None,
    }
}

#[tokio::test]
async fn recovery_red_rejects_edge_only_creation() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    apply_edges(&f, vec![extra_edge(&f, first + 1)]).await;
    let last = band(&f.graph).await;
    assert_eq!(last, first + 1, "ORACLE_SETUP: edge creation band");
    expect_band(&f, first, &[], &[on(&f)]).await;
    expect_band(
        &f,
        last,
        &[],
        &[
            on(&f),
            (f.a.id.clone(), WorkEdgeKind::RefersTo, f.b.id.clone()),
        ],
    )
    .await;
    expect_rejection(check(&f, first, last).await.expect_err(
        "ORACLE_RED_EDGE_CREATION: shared real-app observer accepted forbidden edge-only creation"),
        "RECOVERY_EDGE_CONSERVATION");
}

async fn existing_on_edge(f: &Fixture) -> Edge {
    let edges: Vec<_> = f
        .graph
        .storage()
        .edges(EdgeQuery {
            scope: Some(scope()),
            from: Some(f.comment.id.clone()),
            to: Some(f.a.id.clone()),
            ..EdgeQuery::default()
        })
        .try_collect()
        .await
        .expect("real existing edge");
    assert_eq!(edges.len(), 1, "ORACLE_SETUP: unique fixture On edge");
    edges.into_iter().next().expect("On edge")
}

#[tokio::test]
async fn recovery_red_rejects_edge_only_closure() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    let mut edge = existing_on_edge(&f).await;
    edge.version = edge
        .version
        .close(Snapshot::committed(first + 1).expect("close band"))
        .expect("close existing edge");
    apply_edges(&f, vec![edge]).await;
    let last = band(&f.graph).await;
    assert_eq!(last, first + 1, "ORACLE_SETUP: edge closure band");
    expect_band(&f, first, &[], &[on(&f)]).await;
    expect_band(&f, last, &[], &[]).await;
    expect_rejection(check(&f, first, last).await.expect_err(
        "ORACLE_RED_EDGE_CLOSURE: shared real-app observer accepted forbidden edge-only closure"),
        "RECOVERY_EDGE_CONSERVATION");
}

#[tokio::test]
async fn recovery_red_rejects_edge_only_endpoint_change() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    let mut closed = existing_on_edge(&f).await;
    let mut opened = closed.clone();
    let at = Snapshot::committed(first + 1).expect("endpoint change band");
    closed.version = closed.version.close(at).expect("close old endpoint");
    opened.to = f.b.id.clone();
    opened.version = SnapshotWindow::open(at);
    apply_edges(&f, vec![closed, opened]).await;
    let last = band(&f.graph).await;
    assert_eq!(last, first + 1, "ORACLE_SETUP: endpoint change band");
    expect_band(&f, first, &[], &[on(&f)]).await;
    expect_band(
        &f,
        last,
        &[],
        &[(f.comment.id.clone(), WorkEdgeKind::On, f.b.id.clone())],
    )
    .await;
    expect_rejection(check(&f, first, last).await.expect_err(
        "ORACLE_RED_EDGE_ENDPOINT: shared real-app observer accepted forbidden edge-only endpoint change"),
        "RECOVERY_EDGE_CONSERVATION");
}

#[tokio::test]
async fn recovery_control_rejects_same_identity_edge_payload_change() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    let original = existing_on_edge(&f).await;
    let mut changed = original.clone();
    changed.confidence = 0.25;
    changed.algo_provenance = "payload-conservation-control".into();
    changed.version =
        SnapshotWindow::open(Snapshot::committed(first + 1).expect("payload change band"));
    apply_edges(&f, vec![changed]).await;
    let last = band(&f.graph).await;
    assert_eq!(last, first + 1, "ORACLE_SETUP: payload change band");
    expect_band(&f, first, &[], &[on(&f)]).await;
    expect_band(&f, last, &[], &[on(&f)]).await;
    for (at, confidence, provenance) in [
        (
            first,
            original.confidence,
            original.algo_provenance.as_str(),
        ),
        (last, 0.25, "payload-conservation-control"),
    ] {
        let edges: Vec<_> = f
            .graph
            .storage()
            .edges(EdgeQuery {
                scope: Some(scope()),
                from: Some(f.comment.id.clone()),
                to: Some(f.a.id.clone()),
                snapshot: Some(hylla_model::SnapshotPredicate::At(
                    Snapshot::committed(at).expect("payload snapshot"),
                )),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await
            .expect("ORACLE_SETUP: historical payload edges");
        assert_eq!(edges.len(), 1, "ORACLE_SETUP: same edge count at={at}");
        assert_eq!(
            edges[0].confidence, confidence,
            "ORACLE_SETUP: confidence at={at}"
        );
        assert_eq!(
            edges[0].algo_provenance, provenance,
            "ORACLE_SETUP: provenance at={at}"
        );
        assert_eq!(
            edges[0].edge_family, original.edge_family,
            "ORACLE_SETUP: family at={at}"
        );
        assert_eq!(
            edges[0].relation_kind, original.relation_kind,
            "ORACLE_SETUP: relation at={at}"
        );
    }
    expect_rejection(
        check(&f, first, last).await.expect_err(
            "ORACLE_RED_EDGE_PAYLOAD: shared observer accepted same-identity payload change",
        ),
        "RECOVERY_EDGE_CONSERVATION",
    );
}

#[tokio::test]
async fn recovery_control_rejects_transient_edge_between_equal_endpoints() {
    let f = fixture().await;
    let first = band(&f.graph).await;
    let edge = extra_edge(&f, first + 1);
    apply_edges(&f, vec![edge.clone()]).await;
    let middle = band(&f.graph).await;
    assert_eq!(
        middle,
        first + 1,
        "ORACLE_SETUP: transient edge creation band"
    );
    let mut closed = edge;
    closed.version = closed
        .version
        .close(Snapshot::committed(middle + 1).expect("close band"))
        .expect("close transient edge");
    apply_edges(&f, vec![closed]).await;
    let last = band(&f.graph).await;
    assert_eq!(
        last,
        middle + 1,
        "ORACLE_SETUP: transient edge retirement band"
    );
    expect_band(&f, first, &[], &[on(&f)]).await;
    expect_band(
        &f,
        middle,
        &[],
        &[
            on(&f),
            (f.a.id.clone(), WorkEdgeKind::RefersTo, f.b.id.clone()),
        ],
    )
    .await;
    expect_band(&f, last, &[], &[on(&f)]).await;
    expect_rejection(
        check(&f, first, last)
            .await
            .expect_err("transient edge accepted"),
        "RECOVERY_EDGE_CONSERVATION",
    );
}
