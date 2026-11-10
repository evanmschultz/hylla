//! Fixture write order must preserve the full temporal graph and recipient routes.

#[path = "support/big_board.rs"]
mod big_board;

use camino::{Utf8Path, Utf8PathBuf};
use futures::TryStreamExt;
use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
use hylla_model::{Edge, EdgeQuery, Node, NodeQuery, Scope, Snapshot, SnapshotPredicate};
use hylla_work::{WorkGraph, WorkLimits};

type History = (Vec<String>, Vec<String>);

fn serialized(nodes: &[Node], edges: &[Edge]) -> History {
    let mut nodes: Vec<_> = nodes
        .iter()
        .map(|row| serde_json::to_string(row).expect("node json"))
        .collect();
    let mut edges: Vec<_> = edges
        .iter()
        .map(|row| serde_json::to_string(row).expect("edge json"))
        .collect();
    nodes.sort();
    edges.sort();
    (nodes, edges)
}

/// `work` fenced by a settings store of its own, as every process opens it.
async fn fenced(work: WorkGraph) -> WorkGraph {
    let settings = hylla_settings::SettingsDb::open_in_memory()
        .await
        .expect("settings");
    work.with_board_settings(&settings)
        .await
        .expect("board settings")
}

async fn history(work: &WorkGraph, scope: &Scope) -> (Vec<Node>, Vec<Edge>) {
    let snapshot = Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0)));
    let nodes = work
        .storage()
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot,
            ..NodeQuery::default()
        })
        .try_collect()
        .await
        .expect("all node windows");
    let edges = work
        .storage()
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot,
            ..EdgeQuery::default()
        })
        .try_collect()
        .await
        .expect("all edge windows");
    (nodes, edges)
}

async fn assert_current_receipts(
    work: &WorkGraph,
    scope: &Scope,
    expected: &[hylla_storage::WorkReceiptMetadata],
    nodes: &[Node],
    edges: &[Edge],
) {
    let mut actual = work
        .storage()
        .work_current_metadata(scope)
        .await
        .expect("current receipt metadata")
        .receipts;
    let mut expected = expected.to_vec();
    actual.sort_by(|left, right| left.id.cmp(&right.id));
    expected.sort_by(|left, right| left.id.cmp(&right.id));
    assert_eq!(actual, expected, "exact current receipt payloads");
    let receipt_ids: std::collections::HashSet<_> =
        expected.iter().map(|receipt| &receipt.id).collect();
    assert!(
        nodes.iter().all(|node| {
            node.core.kind.as_str() != "work.receipt" && !receipt_ids.contains(&node.core.id)
        }),
        "receipts must be absent from every graph node window"
    );
    assert!(
        edges.iter().all(|edge| {
            edge.relation_kind.as_deref() != Some("receipt_of")
                && !receipt_ids.contains(&edge.from)
                && !receipt_ids.contains(&edge.to)
        }),
        "receipt routes must be absent from every graph edge window"
    );
}

// Projection UUIDs are minted independently. Their route keys and validated content
// must match, but their UUIDs and trigger-generation counters need not.
fn projection(path: &Utf8Path) -> Vec<Vec<String>> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("read projection");
    [
        "SELECT json_array(scope_kind,artifact_id,branch,node_id,version_start,recipient) FROM work_receipt_routes ORDER BY scope_kind,artifact_id,branch,node_id,version_start,recipient",
        "SELECT json_array(scope_kind,artifact_id,branch,node_id,version_start,recipient) FROM work_addressed_routes ORDER BY scope_kind,artifact_id,branch,node_id,version_start,recipient",
        "SELECT json_array(scope_kind,artifact_id,branch,node_id,version_start,validation_content) FROM work_addressed_versions ORDER BY scope_kind,artifact_id,branch,node_id,version_start",
    ]
    .iter()
    .map(|sql| {
        conn.prepare(sql)
            .expect("projection query")
            .query_map([], |row| row.get::<_, String>(0))
            .expect("projection rows")
            .collect::<Result<Vec<_>, _>>()
            .expect("complete projection")
    })
    .collect()
}

#[tokio::test]
#[ignore = "EVIDENCE: run explicitly at final HEAD; card flake-write-cost-tests-time-out-under-load-2026-11-06"]
async fn full_size_fixture_write_order_preserves_history_and_recipient_projection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("write defaults"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits defaults"));
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    let fixture = big_board::prepare_fixture(&cascade, &limits).await;
    let scope = &fixture.bulk.scope;
    let (template_nodes, template_edges) = history(&fixture.templates, scope).await;
    assert!(
        template_nodes
            .iter()
            .any(|node| node.version.version_end.is_some())
    );
    let mut all_nodes = template_nodes.clone();
    all_nodes.extend(fixture.bulk.nodes.iter().cloned());
    let mut all_edges = template_edges;
    all_edges.extend(fixture.bulk.edges.iter().cloned());
    let expected = serialized(&all_nodes, &all_edges);
    assert_eq!(
        fixture.bulk.nodes.len(),
        big_board::CARDS - 3 + 2 * big_board::QUESTIONS + big_board::COMMENTS
    );
    assert_eq!(
        fixture.bulk.edges.len(),
        2 * big_board::QUESTIONS + big_board::COMMENTS
    );
    assert_eq!(fixture.receipt_rows.len(), big_board::RECEIPTS + 2);
    let bridge = fixture
        .bulk
        .edges
        .iter()
        .find(|edge| template_nodes.iter().any(|node| node.core.id == edge.to))
        .expect("generated-to-template edge");

    // These controls exercise the same complete-history oracle without another
    // full-size database build for each deliberately damaged graph.
    assert_ne!(
        serialized(&fixture.bulk.nodes, &fixture.bulk.edges),
        expected,
        "missing template history must differ"
    );
    let mut missing_bridge = all_edges.clone();
    let index = missing_bridge
        .iter()
        .position(|edge| {
            edge.from == bridge.from
                && edge.to == bridge.to
                && edge.relation_kind == bridge.relation_kind
        })
        .expect("bridge in full history");
    missing_bridge.remove(index);
    assert_ne!(
        serialized(&all_nodes, &missing_bridge),
        expected,
        "missing bridge must differ"
    );
    let mut altered_window = all_nodes.clone();
    let closed = altered_window
        .iter_mut()
        .find(|node| node.version.version_end.is_some())
        .expect("closed template window");
    closed.version.version_end = None;
    assert_ne!(
        serialized(&altered_window, &all_edges),
        expected,
        "altered window must differ"
    );

    let path = |name: &str| Utf8PathBuf::from_path_buf(dir.path().join(name)).expect("utf8 path");
    let baseline_path = path("baseline.db");
    let candidate_path = path("candidate.db");
    let baseline = fenced(
        WorkGraph::open_at(&baseline_path, &cascade)
            .await
            .expect("baseline"),
    )
    .await;
    let candidate = fenced(
        WorkGraph::open_at(&candidate_path, &cascade)
            .await
            .expect("candidate"),
    )
    .await;
    big_board::copy_template_history(&fixture.templates, &baseline, scope).await;
    baseline
        .storage()
        .apply(fixture.bulk.clone())
        .await
        .expect("template-first bulk");
    candidate
        .storage()
        .apply(fixture.bulk.clone())
        .await
        .expect("bulk-first bulk");
    let (nodes, edges) = history(&candidate, scope).await;
    assert_ne!(
        serialized(&nodes, &edges),
        expected,
        "unreplayed candidate control"
    );
    big_board::copy_template_history(&fixture.templates, &candidate, scope).await;
    for work in [&baseline, &candidate] {
        work.storage()
            .write_work_receipt_metadata(scope, &fixture.receipt_rows)
            .await
            .expect("current receipt fixture");
    }

    for work in [&baseline, &candidate] {
        let (nodes, edges) = history(work, scope).await;
        assert_eq!(
            serialized(&nodes, &edges),
            expected,
            "complete serialized history"
        );
        assert_current_receipts(work, scope, &fixture.receipt_rows, &nodes, &edges).await;
        let pin = work.high_water().await.expect("mark");
        assert_eq!(
            pin, fixture.bulk.nodes[0].version.version_start,
            "generated high water"
        );
        let names = vec![big_board::READER.to_owned()];
        // The first read backfills; the next must use the settled projections.
        for _ in 0..2 {
            let mut pending = work
                .recipient_ids_at(&names, pin)
                .await
                .expect("recipient selection");
            pending.sort();
            assert_eq!(pending, fixture.seeded.expected, "exact pending membership");
            assert!(
                work.receipt_projection_status()
                    .await
                    .expect("projection readiness")
            );
        }
    }
    assert_eq!(
        baseline.high_water().await.expect("baseline mark"),
        candidate.high_water().await.expect("candidate mark")
    );
    let baseline_projection = projection(&baseline_path);
    assert!(
        baseline_projection[0].is_empty(),
        "current receipt metadata must not populate retired graph routes"
    );
    assert_eq!(
        baseline_projection[1].len(),
        big_board::COMMENTS + big_board::QUESTIONS + 1,
        "generated comments and answers plus the self-addressed template answer"
    );
    assert_eq!(
        projection(&candidate_path),
        baseline_projection,
        "exact settled route and validation content"
    );
}

#[tokio::test]
async fn small_fixture_write_order_preserves_history_and_recipient_projection() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("write defaults"));
    cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits defaults"));
    let limits = WorkLimits::resolve(&cascade).expect("limits");
    let fixture = big_board::prepare_fixture_sized(
        &cascade,
        &limits,
        big_board::FixtureSize {
            cards: 7,
            questions: 4,
            comments: 12,
            receipts: 17,
            addressed_to_reader: 6,
            receipts_for_reader: 9,
            pending_every: 3,
        },
    )
    .await;
    let scope = &fixture.bulk.scope;
    let (template_nodes, template_edges) = history(&fixture.templates, scope).await;
    assert!(
        template_nodes
            .iter()
            .any(|node| node.version.version_end.is_some())
    );
    assert_eq!(fixture.bulk.nodes.len(), 7 - 3 + 2 * 4 + 12);
    assert_eq!(fixture.bulk.edges.len(), 2 * 4 + 12);
    assert_eq!(fixture.receipt_rows.len(), 17 + 2);
    for (kind, count) in [("on", 16), ("answers", 4), ("receipt_of", 0)] {
        assert_eq!(
            fixture
                .bulk
                .edges
                .iter()
                .filter(|edge| { edge.relation_kind.as_deref() == Some(kind) })
                .count(),
            count,
            "generated {kind} edges"
        );
    }
    let bridge = fixture
        .bulk
        .edges
        .iter()
        .find(|edge| {
            fixture
                .bulk
                .nodes
                .iter()
                .any(|node| node.core.id == edge.from)
                && template_nodes.iter().any(|node| node.core.id == edge.to)
        })
        .expect("generated-to-template edge");
    let mut all_nodes = template_nodes.clone();
    all_nodes.extend(fixture.bulk.nodes.iter().cloned());
    let mut all_edges = template_edges;
    all_edges.extend(fixture.bulk.edges.iter().cloned());
    let expected = serialized(&all_nodes, &all_edges);
    assert_ne!(
        serialized(&fixture.bulk.nodes, &fixture.bulk.edges),
        expected
    );
    let mut missing_bridge = all_edges.clone();
    let index = missing_bridge
        .iter()
        .position(|edge| {
            edge.from == bridge.from
                && edge.to == bridge.to
                && edge.relation_kind == bridge.relation_kind
        })
        .expect("bridge in full history");
    missing_bridge.remove(index);
    assert_ne!(serialized(&all_nodes, &missing_bridge), expected);
    let mut altered_window = all_nodes.clone();
    altered_window
        .iter_mut()
        .find(|node| node.version.version_end.is_some())
        .expect("closed template window")
        .version
        .version_end = None;
    assert_ne!(serialized(&altered_window, &all_edges), expected);

    let path = |name: &str| Utf8PathBuf::from_path_buf(dir.path().join(name)).expect("utf8 path");
    let baseline_path = path("baseline.db");
    let candidate_path = path("candidate.db");
    let baseline = fenced(
        WorkGraph::open_at(&baseline_path, &cascade)
            .await
            .expect("baseline"),
    )
    .await;
    let candidate = fenced(
        WorkGraph::open_at(&candidate_path, &cascade)
            .await
            .expect("candidate"),
    )
    .await;
    big_board::copy_template_history(&fixture.templates, &baseline, scope).await;
    baseline
        .storage()
        .apply(fixture.bulk.clone())
        .await
        .expect("template-first bulk");
    candidate
        .storage()
        .apply(fixture.bulk.clone())
        .await
        .expect("bulk-first bulk");
    let (nodes, edges) = history(&candidate, scope).await;
    assert_ne!(
        serialized(&nodes, &edges),
        expected,
        "unreplayed candidate control"
    );
    big_board::copy_template_history(&fixture.templates, &candidate, scope).await;
    for work in [&baseline, &candidate] {
        work.storage()
            .write_work_receipt_metadata(scope, &fixture.receipt_rows)
            .await
            .expect("current receipt fixture");
    }

    assert_eq!(
        fixture.seeded.expected.len(),
        2,
        "pending and received controls"
    );
    for (work, database_path) in [(&baseline, &baseline_path), (&candidate, &candidate_path)] {
        let (nodes, edges) = history(work, scope).await;
        assert_eq!(
            serialized(&nodes, &edges),
            expected,
            "complete serialized history"
        );
        assert_current_receipts(work, scope, &fixture.receipt_rows, &nodes, &edges).await;
        let pin = work.high_water().await.expect("mark");
        assert_eq!(pin, fixture.bulk.nodes[0].version.version_start);
        let names = vec![big_board::READER.to_owned()];
        // A second read must use the settled projections without changing their content.
        let mut settled = None;
        for _ in 0..2 {
            let mut pending = work
                .recipient_ids_at(&names, pin)
                .await
                .expect("recipient selection");
            pending.sort();
            assert_eq!(pending, fixture.seeded.expected, "exact pending membership");
            assert!(
                work.receipt_projection_status()
                    .await
                    .expect("projection readiness")
            );
            let current = projection(database_path);
            if let Some(previous) = &settled {
                assert_eq!(&current, previous, "settled read leaves routes unchanged");
            }
            settled = Some(current);
        }
    }
    assert_eq!(
        baseline.high_water().await.expect("baseline mark"),
        candidate.high_water().await.expect("candidate mark")
    );
    let baseline_projection = projection(&baseline_path);
    assert!(
        baseline_projection[0].is_empty(),
        "current receipt metadata must not populate retired graph routes"
    );
    assert_eq!(
        baseline_projection[1].len(),
        12 + 4 + 1,
        "comments, answers and template answer"
    );
    assert!(
        !baseline_projection[2].is_empty(),
        "validated addressed content"
    );
    assert_eq!(
        projection(&candidate_path),
        baseline_projection,
        "exact settled route and validation content"
    );
}
