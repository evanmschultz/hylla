//! D3s-2 working-EDGE lifecycle round-trips over the PUBLIC SQLite adapter API
//! (real embedded SQLite, no mocks): mint working edges via the real
//! `advance_working_set` fold, then exercise each terminal leg —
//! `promote_working` (commit), `reconcile_working_band` (crash sweep),
//! `abandon_working_band` (explicit discard) — plus the
//! committed-`as_of` exclusion. Each test is a discriminator: it FAILS if the
//! edge leg is absent (edges silently left in the working band) or if a
//! committed read leaks the working overlay.

use futures::StreamExt;
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, HashHex, Locator, Node,
    NodeCore, NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
};
use std::sync::Arc;

use hylla_storage::{
    PromoteWorking, Storage, WorkingAdvance, WorkingEdgeClose, WorkingEdgeOpen, WorkingSetOp,
    edge_content_fingerprint,
};
use hylla_storage_sqlite::SqliteStorage;

const REGION_A: &str = "ef46db3751d8e999";

fn artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/working-edge-fixture", "main").expect("non-empty ref")
}

async fn fresh() -> (SqliteStorage, ArtifactRef) {
    let store = SqliteStorage::open_in_memory().await.expect("open");
    store.ensure_schema().await.expect("schema");
    (store, artifact())
}

fn id_of(a: &ArtifactRef, segment: &str) -> NodeId {
    NodeIdBuilder::new(a).segment(segment).build()
}

/// Seeds a COMMITTED anchor node at `committed(band)` so the artifact's in-txn
/// session head lands at `band` — the minimal committed content a
/// working-band `EdgeOpen` at `band` now requires (mint band == `max(head, 1)`,
/// W11-5b). A DISTINCT identity ("anchor") so it never collides with the edge
/// endpoints the test drives and never appears in `head_edges`.
async fn seed_committed_head(store: &SqliteStorage, a: &ArtifactRef, band: i64) {
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![located_node(
                a,
                "anchor",
                Snapshot::committed(band).unwrap().value(),
                "anchor",
            )],
            edges: Vec::new(),
        })
        .await
        .expect("seed committed anchor head");
}

async fn seed_endpoints(store: &SqliteStorage, a: &ArtifactRef, band: i64, names: &[&str]) {
    let at = Snapshot::committed(band).unwrap().value();
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(a.clone()),
            nodes: names
                .iter()
                .map(|name| located_node(a, name, at, name))
                .collect(),
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
}

/// A located node opened at packed snapshot `snapshot`, named `name`.
fn located_node(a: &ArtifactRef, segment: &str, snapshot: i64, name: &str) -> Node {
    Node {
        core: NodeCore {
            id: id_of(a, segment),
            scope: Scope::Artifact(a.clone()),
            kind: "code.Function".into(),
            name: name.into(),
            locator: Some(Locator {
                file_path: String::from("src/lib.rs").into(),
                start_byte: 0,
                end_byte: 10,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 10,
                region_hash: HashHex::parse(REGION_A).expect("valid hash"),
                file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("valid hash"),
                file_norm_hash: HashHex::parse("eff696b098387009").expect("valid hash"),
            }),
            content: Some(name.to_string()),
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
        enrichment: None,
        position: None,
    }
}

/// A `DependsOn`/`imports` edge between two segments, opened at `snapshot`.
fn edge_at(a: &ArtifactRef, from: &str, to: &str, snapshot: i64) -> Edge {
    Edge {
        from: id_of(a, from),
        to: id_of(a, to),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("imports".into()),
        scope: Scope::Artifact(a.clone()),
        algo_provenance: "tree-sitter@1.0.0".into(),
        confidence: 0.9,
        confidence_tier: ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(snapshot)),
    }
}

fn fingerprint(edge: &Edge) -> HashHex {
    edge_content_fingerprint(
        edge.edge_family,
        edge.relation_kind.as_deref(),
        edge.algo_provenance.as_str(),
        edge.confidence,
        edge.confidence_tier,
    )
}

async fn head_edges(store: &SqliteStorage, a: &ArtifactRef) -> Vec<Edge> {
    store
        .edges(EdgeQuery {
            scope: Some(Scope::Artifact(a.clone())),
            ..Default::default()
        })
        .map(|r| r.expect("edge row"))
        .collect()
        .await
}

async fn edges_at(store: &SqliteStorage, a: &ArtifactRef, pred: SnapshotPredicate) -> Vec<Edge> {
    store
        .edges(EdgeQuery {
            scope: Some(Scope::Artifact(a.clone())),
            snapshot: Some(pred),
            ..Default::default()
        })
        .map(|r| r.expect("edge row"))
        .collect()
        .await
}

#[tokio::test]
async fn edge_is_live_only_while_both_endpoint_rows_are_live() {
    let (store, a) = fresh().await;
    let mut target = located_node(&a, "dst", 2, "target");
    target.version = target.version.close(Snapshot::new(4)).unwrap();
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: vec![],
            nodes: vec![located_node(&a, "src", 1, "source"), target],
            edges: vec![edge_at(&a, "src", "dst", 2)],
        })
        .await
        .unwrap();
    for (v, count) in [(1, 0), (2, 1), (3, 1), (4, 0)] {
        let edges = edges_at(&store, &a, SnapshotPredicate::At(Snapshot::new(v))).await;
        assert_eq!(edges.len(), count, "snapshot {v}");
    }
    assert!(head_edges(&store, &a).await.is_empty());
    let scope = Scope::Artifact(a.clone());
    let q = EdgeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    };
    let page = store
        .edges_page(q.clone(), std::num::NonZeroU32::MIN, None)
        .await
        .unwrap();
    assert!(page.items.is_empty());
    let groups = store
        .edge_counts(EdgeQuery {
            snapshot: Some(SnapshotPredicate::At(Snapshot::new(3))),
            ..q.clone()
        })
        .await
        .unwrap();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].label, "imports");
    assert_eq!(groups[0].confidence_tier, ConfidenceTier::Extracted);
    assert_eq!(groups[0].edges, 1);
    assert!(store.edge_counts(q).await.unwrap().is_empty());
    let dst = id_of(&a, "dst");
    let incoming = |at| {
        store.edge_ends_into_at(
            &scope,
            std::slice::from_ref(&dst),
            "imports",
            Snapshot::new(at),
        )
    };
    assert_eq!(
        incoming(3).await.unwrap(),
        vec![(dst.clone(), id_of(&a, "src"))]
    );
    assert!(incoming(4).await.unwrap().is_empty());
    let head = store.graph_head(Some(scope)).await.unwrap();
    assert_eq!(
        (head.node_count, head.edge_count, head.max_snapshot),
        (1, 0, 2)
    );
    store.check_corpus_head_counts().await.unwrap();
}

#[tokio::test]
async fn only_recorded_endpoints_constrain_a_corpus_edge_window() {
    for (name, source, target, at_four) in [
        ("both live", Some(false), Some(false), 1),
        ("closed source", Some(true), Some(false), 0),
        ("closed target", Some(false), Some(true), 0),
        ("missing source", None, Some(false), 1),
        ("missing target", Some(false), None, 1),
        ("missing source and closed target", None, Some(true), 0),
        ("closed source and missing target", Some(true), None, 0),
        ("both missing", None, None, 1),
    ] {
        let (store, a) = fresh().await;
        let nodes = [("src", source), ("dst", target)]
            .into_iter()
            .filter_map(|(id, end)| {
                let closed = end?;
                let mut node = located_node(&a, id, 1, id);
                if closed {
                    node.version = node.version.close(Snapshot::new(4)).unwrap();
                }
                Some(node)
            })
            .collect();
        let mut edge = edge_at(&a, "src", "dst", 2);
        edge.version = edge.version.close(Snapshot::new(6)).unwrap();
        store
            .apply(ChangeSet {
                scope: Scope::Artifact(a.clone()),
                nodes,
                edges: vec![edge],
                evict_file_paths: vec![],
            })
            .await
            .unwrap();
        for (pin, expected) in [(1, 0), (2, 1), (4, at_four), (6, 0)] {
            assert_eq!(
                edges_at(&store, &a, SnapshotPredicate::At(Snapshot::new(pin)))
                    .await
                    .len(),
                expected,
                "{name} at {pin}"
            );
        }
        assert!(
            head_edges(&store, &a).await.is_empty(),
            "closed edge at HEAD: {name}"
        );
        store.check_corpus_head_counts().await.unwrap();
    }
}

#[tokio::test]
async fn working_edge_open_records_present_endpoint_rows_and_keeps_missing_targets() {
    let (store, a) = fresh().await;
    let scope = Scope::Artifact(a.clone());
    let committed = Snapshot::committed(2).unwrap().value();
    let working = Snapshot::working(2, 1).unwrap().value();
    store
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: vec![],
            edges: vec![],
            nodes: vec![
                located_node(&a, "src", committed, "source"),
                located_node(&a, "dst", committed, "target"),
            ],
        })
        .await
        .unwrap();
    let src = id_of(&a, "src");
    let src_row = store.node_windows(&scope, &src).await.unwrap()[0]
        .uuid
        .clone();
    let dst_row = store.node_windows(&scope, &id_of(&a, "dst")).await.unwrap()[0]
        .uuid
        .clone();
    store
        .advance_working_set(
            ["dst", "missing"]
                .map(|to| {
                    WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                        edge: edge_at(&a, "src", to, working),
                    })
                })
                .into(),
        )
        .await
        .unwrap();
    for (to, expected) in [("dst", Some(dst_row)), ("missing", None)] {
        let rows = store
            .edge_windows(&scope, &src, &id_of(&a, to), "depends_on", Some("imports"))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "working edge to {to} must be written");
        assert_eq!(
            store.edge_endpoint_rows(&rows[0].uuid).await.unwrap(),
            Some((Some(src_row.clone()), expected)),
            "endpoint pair for {to}"
        );
    }
    store.check_corpus_head_counts().await.unwrap();
}

#[tokio::test]
async fn promote_never_leaves_an_edge_pointing_at_a_deleted_node_row() {
    let (store, a) = fresh().await;
    let scope = Scope::Artifact(a.clone());
    let working = Snapshot::working(2, 1).unwrap();
    seed_committed_head(&store, &a, 2).await;
    let target = id_of(&a, "target");
    store
        .advance_working_set(vec![WorkingSetOp::Open(hylla_storage::WorkingOpen {
            node: located_node(&a, "target", working.value(), "temporary"),
        })])
        .await
        .unwrap();
    let edge = edge_at(&a, "anchor", "target", working.value());
    store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: edge.clone(),
        })])
        .await
        .unwrap();
    let before = store
        .edge_windows(&scope, &edge.from, &target, "depends_on", Some("imports"))
        .await
        .unwrap();
    let target_rows = store.node_windows(&scope, &target).await.unwrap();
    assert_eq!(target_rows.len(), 1);
    assert_eq!(before.len(), 1);
    assert_eq!(
        store
            .edge_endpoint_rows(&before[0].uuid)
            .await
            .unwrap()
            .unwrap()
            .1
            .as_deref(),
        Some(target_rows[0].uuid.as_str())
    );
    store
        .advance_working_set(vec![WorkingSetOp::Close(hylla_storage::WorkingClose {
            scope: scope.clone(),
            id: target.clone(),
            expected_snapshot: working,
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })])
        .await
        .unwrap();
    let report = store
        .promote_working(PromoteWorking {
            artifact: a,
            band: 2,
            version: None,
            label: None,
            git_hash: None,
        })
        .await
        .unwrap();
    assert_eq!(report.rows_promoted, 0);
    assert_eq!(report.residue_deleted, 2, "one node and its open edge");
    assert!(
        store
            .node_windows(&scope, &target)
            .await
            .unwrap()
            .is_empty()
    );
    let remaining = store
        .edge_windows(&scope, &edge.from, &target, "depends_on", Some("imports"))
        .await
        .unwrap();
    assert!(
        remaining.is_empty(),
        "deleting the target row must delete its incident edge"
    );
    store.check_corpus_head_counts().await.unwrap();
}

#[tokio::test]
async fn promote_keeps_open_edge_to_reopened_target() {
    let (store, a) = fresh().await;
    let scope = Scope::Artifact(a.clone());
    seed_committed_head(&store, &a, 2).await;
    let at = |seq| Snapshot::working(2, seq).unwrap();
    let open = |seq, name| {
        WorkingSetOp::Open(hylla_storage::WorkingOpen {
            node: located_node(&a, "target", at(seq).value(), name),
        })
    };
    let edge = edge_at(&a, "anchor", "target", at(3).value());
    store
        .advance_working_set(vec![open(2, "first")])
        .await
        .unwrap();
    store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: edge.clone(),
        })])
        .await
        .unwrap();
    let windows =
        || store.edge_windows(&scope, &edge.from, &edge.to, "depends_on", Some("imports"));
    let original = windows().await.unwrap().remove(0);
    let first = store
        .node_windows(&scope, &edge.to)
        .await
        .unwrap()
        .remove(0);
    let (source, target) = store
        .edge_endpoint_rows(&original.uuid)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(target.as_deref(), Some(first.uuid.as_str()));
    store
        .advance_working_set(vec![WorkingSetOp::Close(hylla_storage::WorkingClose {
            scope: scope.clone(),
            id: edge.to.clone(),
            expected_snapshot: at(2),
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })])
        .await
        .unwrap();
    store
        .advance_working_set(vec![open(7, "replacement")])
        .await
        .unwrap();
    store
        .advance_working_set(vec![WorkingSetOp::Close(hylla_storage::WorkingClose {
            scope: scope.clone(),
            id: edge.to.clone(),
            expected_snapshot: at(7),
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })])
        .await
        .unwrap();
    store
        .advance_working_set(vec![open(10, "last replacement")])
        .await
        .unwrap();
    // The source was committed before this band: its original row stays as history.
    let committed_source = store
        .node_windows(&scope, &edge.from)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(source.as_deref(), Some(committed_source.uuid.as_str()));
    store
        .advance_working(WorkingAdvance {
            node: located_node(&a, "anchor", 0, "edited source"),
            expected_snapshot: Snapshot::committed(2).unwrap(),
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })
        .await
        .unwrap();
    let history = windows().await.unwrap();
    let open: Vec<_> = history.iter().filter(|row| row.end.is_none()).collect();
    assert_eq!(open.len(), 1);
    let successor = &open[0].uuid;
    assert_ne!(successor, &original.uuid, "reopen wrote a successor edge");
    let report = store
        .promote_working(PromoteWorking {
            artifact: a.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: None,
        })
        .await
        .unwrap();
    let remaining = windows().await.unwrap();
    assert_eq!(
        remaining.len(),
        1,
        "open edge to a reopened target must survive promotion"
    );
    assert_eq!(&remaining[0].uuid, successor);
    let live = store.node_windows(&scope, &edge.to).await.unwrap();
    assert_eq!(live.len(), 1);
    assert_ne!(live[0].uuid, first.uuid);
    let sources = store.node_windows(&scope, &edge.from).await.unwrap();
    let live_source = sources.iter().find(|row| row.end.is_none()).unwrap();
    assert_ne!(live_source.uuid, committed_source.uuid);
    assert_eq!(
        store.edge_endpoint_rows(successor).await.unwrap(),
        Some((Some(live_source.uuid.clone()), Some(live[0].uuid.clone())))
    );
    assert_eq!(report.rows_promoted, 3, "two live nodes and one open edge");
    let closed_edges = history.iter().filter(|row| row.end.is_some()).count() as u64;
    assert_eq!(
        report.residue_deleted,
        2 + closed_edges,
        "both unpublished target rows and their superseded link generations"
    );
    store.check_corpus_head_counts().await.unwrap();
}

/// A committed edge cannot depend on a discarded working row. Undoing an
/// unpublished candidate instead removes all edges of that candidate.
#[tokio::test]
async fn discarding_node_rows_removes_incident_edges_outside_the_swept_snapshot() {
    use hylla_storage::{INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest};
    enum Removal {
        Reconcile,
        Abandon,
        UndoCandidate,
    }
    let mut leftover = Vec::new();
    for (name, route) in [
        ("reconcile", Removal::Reconcile),
        ("abandon", Removal::Abandon),
        ("undo candidate", Removal::UndoCandidate),
    ] {
        let (store, a) = fresh().await;
        let scope = Scope::Artifact(a.clone());
        let candidate = Snapshot::committed(1).unwrap();
        let node = |at: Snapshot| located_node(&a, "target", at.value(), "temporary");
        let undo = matches!(route, Removal::UndoCandidate);
        let at = if undo {
            candidate
        } else {
            Snapshot::committed(3).unwrap()
        }
        .value();
        let edges = [
            edge_at(&a, "target", "other", at),
            edge_at(&a, "other", "target", at),
            edge_at(&a, "unrelated", "other", at),
        ];
        if undo {
            store
                .apply_ingest_candidate(IngestCandidateApply {
                    artifact: a.clone(),
                    expected_base: None,
                    expected_mutation_epoch: store.artifact_mutation_epoch(&a).await.unwrap(),
                    candidate,
                    publication_mapping: None,
                    request_digest: IngestDigest::new("a".repeat(64)).unwrap(),
                    write_digest: IngestDigest::new("b".repeat(64)).unwrap(),
                    changes: ChangeSet {
                        scope: scope.clone(),
                        evict_file_paths: vec![],
                        nodes: vec![node(candidate)],
                        edges: edges.to_vec(),
                    },
                    embeddings: vec![],
                    payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
                    receipt_seed: vec![1],
                })
                .await
                .unwrap();
        } else {
            seed_committed_head(&store, &a, 2).await;
            store
                .advance_working_set(vec![WorkingSetOp::Open(hylla_storage::WorkingOpen {
                    node: node(Snapshot::working(2, 1).unwrap()),
                })])
                .await
                .unwrap();
            store
                .apply(ChangeSet {
                    scope: scope.clone(),
                    nodes: vec![],
                    evict_file_paths: vec![],
                    edges: edges.to_vec(),
                })
                .await
                .unwrap();
        }
        let target = id_of(&a, "target");
        let target_rows = store.node_windows(&scope, &target).await.unwrap();
        assert_eq!(target_rows.len(), 1, "{name}");
        let uuid = &target_rows[0].uuid;
        for (index, e) in edges.iter().enumerate() {
            let rows = store
                .edge_windows(&scope, &e.from, &e.to, "depends_on", Some("imports"))
                .await
                .unwrap();
            assert_eq!(rows.len(), 1, "{name}");
            let pair = store
                .edge_endpoint_rows(&rows[0].uuid)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(
                (pair.0.as_ref(), pair.1.as_ref()),
                (
                    (undo && index == 0).then_some(uuid),
                    (undo && index == 1).then_some(uuid)
                ),
                "{name}"
            );
        }
        match route {
            Removal::Reconcile => {
                store.reconcile_working_band(&a, 2).await.unwrap();
            }
            Removal::Abandon => {
                store.abandon_working_band(&a).await.unwrap();
            }
            Removal::UndoCandidate => {
                store.abandon_ingest_candidate(&a, candidate).await.unwrap();
            }
        }
        assert!(
            store
                .node_windows(&scope, &target)
                .await
                .unwrap()
                .is_empty(),
            "{name}"
        );
        for (index, e) in edges.iter().enumerate() {
            let rows = store
                .edge_windows(&scope, &e.from, &e.to, "depends_on", Some("imports"))
                .await
                .unwrap();
            // Undo removes the whole unpublished candidate, including its unrelated edge.
            if rows.len() != usize::from(!undo) {
                leftover.push((name, index, rows.len()));
            }
        }
        store.check_corpus_head_counts().await.unwrap();
    }
    assert!(
        leftover.is_empty(),
        "wrong surviving edge counts: {leftover:?}"
    );
}

/// mint(EdgeOpen) → promote: an OPEN working edge re-stamps to committed(N+1)
/// (present at HEAD, no working residue); a CLOSED working edge (open-then-close
/// mid-session) is DELETED. Folded promote counts include the edge rows.
#[tokio::test]
async fn promote_restamps_open_working_edge_and_deletes_closed_residue() {
    let (store, a) = fresh().await;
    // Committed head band 2 ⇒ the working(2,1) edge opens are session-band legal;
    // the test still discriminates promote's re-stamp of the OPEN edge
    // to committed(3) + DELETE of the closed-mid-session residue edge.
    seed_endpoints(&store, &a, 2, &["src", "keep", "ghost"]).await;
    let keep = edge_at(&a, "src", "keep", Snapshot::working(2, 1).unwrap().value());
    let ghost = edge_at(&a, "src", "ghost", Snapshot::working(2, 1).unwrap().value());

    // Open both edges in one working fold.
    store
        .advance_working_set(vec![
            WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge: keep.clone() }),
            WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                edge: ghost.clone(),
            }),
        ])
        .await
        .expect("open two working edges");
    // Close `ghost` mid-session → a CLOSED working-band residue row.
    store
        .advance_working_set(vec![WorkingSetOp::EdgeClose(WorkingEdgeClose {
            scope: Scope::Artifact(a.clone()),
            from: id_of(&a, "src"),
            to: id_of(&a, "ghost"),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            expected_snapshot: Snapshot::working(2, 1).unwrap(),
            expected_content_hash: fingerprint(&ghost),
        })])
        .await
        .expect("close ghost edge");

    let report = store
        .promote_working(PromoteWorking {
            artifact: a.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: None,
        })
        .await
        .expect("promote");

    assert_eq!(report.committed_snapshot, Snapshot::committed(3).unwrap());
    assert_eq!(report.rows_promoted, 1, "the open working edge re-stamped");
    assert_eq!(report.residue_deleted, 1, "the closed working edge deleted");

    // HEAD: exactly `keep`, now at committed(3); `ghost` gone entirely.
    let head = head_edges(&store, &a).await;
    assert_eq!(head.len(), 1, "only the promoted edge survives at HEAD");
    assert_eq!(head[0].to, id_of(&a, "keep"));
    assert_eq!(
        head[0].version.snapshot_start,
        Snapshot::committed(3).unwrap(),
        "re-stamped to committed(N+1)"
    );

    assert!(
        edges_at(
            &store,
            &a,
            SnapshotPredicate::At(Snapshot::working(2, 1).unwrap())
        )
        .await
        .is_empty(),
        "no working-band edge row remains after promote"
    );
    store.check_corpus_head_counts().await.unwrap();
}

async fn published_incident_links() -> (SqliteStorage, ArtifactRef, Snapshot, [Edge; 3]) {
    let (store, a) = fresh().await;
    let pin = Snapshot::committed(2).unwrap();
    let ns = hylla_model::corpus_concept_namespace();
    let mut concept = located_node(&ns, "idea", pin.value(), "idea");
    concept.core.scope = Scope::Corpus;
    concept.core.kind = "concept.Concept".into();
    concept.core.locator = None;
    store
        .apply(ChangeSet {
            scope: Scope::Corpus,
            nodes: vec![concept.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
    let mut membership = edge_at(&a, "edited", "idea", pin.value());
    membership.to = concept.core.id;
    membership.relation_kind = Some("expresses".into());
    let cases = [
        edge_at(&a, "source", "edited", pin.value()),
        edge_at(&a, "edited", "target", pin.value()),
        membership,
    ];
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(a.clone()),
            nodes: ["source", "edited", "target"]
                .map(|id| located_node(&a, id, pin.value(), id))
                .to_vec(),
            edges: cases.to_vec(),
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
    (store, a, pin, cases)
}

fn incident_counts(cases: &[Edge; 3], rows: Vec<Edge>) -> [usize; 3] {
    cases.each_ref().map(|expected| {
        rows.iter()
            .filter(|e| {
                e.from == expected.from && e.to == expected.to && e.label() == expected.label()
            })
            .count()
    })
}

#[tokio::test]
async fn first_edit_preserves_incident_links_at_head_and_the_published_pin() {
    let (store, a, pin, cases) = published_incident_links().await;
    let counts = |rows| incident_counts(&cases, rows);
    assert_eq!(
        counts(head_edges(&store, &a).await),
        [1, 1, 1],
        "HEAD before edit: incoming, outgoing, membership"
    );
    store
        .advance_working(WorkingAdvance {
            node: located_node(&a, "edited", 0, "new name"),
            expected_snapshot: pin,
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })
        .await
        .unwrap();
    assert_eq!(
        counts(edges_at(&store, &a, SnapshotPredicate::At(pin)).await),
        [1, 1, 1],
        "published pin after edit: incoming, outgoing, membership"
    );
    assert_eq!(
        counts(head_edges(&store, &a).await),
        [1, 1, 1],
        "HEAD after edit: incoming, outgoing, membership"
    );
    let state = store.working_band_state(&a).await.unwrap().unwrap();
    // The node and each of the three links contribute a close and an open.
    assert_eq!((state.row_count, state.edge_row_count), (8, 6));
    store.check_corpus_head_counts().await.unwrap();
}

#[tokio::test]
async fn explicit_link_change_survives_endpoint_edit_in_either_order() {
    for (close, edge_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let (store, a, pin, _) = published_incident_links().await;
        let start = Snapshot::working(2, 1).unwrap();
        let edge = edge_at(&a, "target", "edited", start.value());
        let open = || WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge: edge.clone() });
        let change = if close {
            store.advance_working_set(vec![open()]).await.unwrap();
            WorkingSetOp::EdgeClose(WorkingEdgeClose {
                scope: edge.scope.clone(),
                from: edge.from.clone(),
                to: edge.to.clone(),
                edge_family: edge.edge_family,
                relation_kind: edge.relation_kind.as_deref().map(str::to_owned),
                expected_snapshot: start,
                expected_content_hash: fingerprint(&edge),
            })
        } else {
            open()
        };
        let edit = WorkingSetOp::Advance(WorkingAdvance {
            node: located_node(&a, "edited", 0, "changed"),
            expected_snapshot: pin,
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        });
        let ops = if edge_first {
            vec![change, edit]
        } else {
            vec![edit, change]
        };
        store.advance_working_set(ops).await.unwrap();
        let matches = |rows: Vec<Edge>| {
            rows.iter()
                .filter(|e| e.from == edge.from && e.to == edge.to && e.label() == edge.label())
                .count()
        };
        assert_eq!(
            matches(head_edges(&store, &a).await),
            usize::from(!close),
            "close={close} edge_first={edge_first}"
        );
        assert_eq!(
            matches(edges_at(&store, &a, SnapshotPredicate::At(pin)).await),
            0
        );
        let history = store
            .edge_windows(
                &edge.scope,
                &edge.from,
                &edge.to,
                "depends_on",
                Some("imports"),
            )
            .await
            .unwrap();
        assert_eq!(
            history.iter().filter(|row| row.end.is_none()).count(),
            usize::from(!close),
            "stored open rows: close={close} edge_first={edge_first}"
        );
        store.check_corpus_head_counts().await.unwrap();
    }
}

#[tokio::test]
async fn editing_both_endpoints_copies_the_shared_link_once() {
    for order in [["source", "edited"], ["edited", "source"]] {
        let (store, a, pin, cases) = published_incident_links().await;
        let ops = order.map(|id| {
            WorkingSetOp::Advance(WorkingAdvance {
                node: located_node(&a, id, 0, "changed"),
                expected_snapshot: pin,
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
        });
        store.advance_working_set(Vec::from(ops)).await.unwrap();
        assert_eq!(
            incident_counts(&cases, head_edges(&store, &a).await),
            [1; 3],
            "HEAD: {order:?}"
        );
        assert_eq!(
            incident_counts(
                &cases,
                edges_at(&store, &a, SnapshotPredicate::At(pin)).await
            ),
            [1; 3],
            "published: {order:?}"
        );
        let shared = &cases[0];
        let history = store
            .edge_windows(
                &shared.scope,
                &shared.from,
                &shared.to,
                "depends_on",
                Some("imports"),
            )
            .await
            .unwrap();
        assert_eq!(
            history.len(),
            2,
            "one original and one successor: {order:?}"
        );
        store.check_corpus_head_counts().await.unwrap();
    }
}

#[tokio::test]
async fn reopening_edited_node_restores_its_incident_links() {
    let (store, a, pin, cases) = published_incident_links().await;
    let edit = store
        .advance_working(WorkingAdvance {
            node: located_node(&a, "edited", 0, "first edit"),
            expected_snapshot: pin,
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })
        .await
        .unwrap();
    store
        .advance_working_set(vec![WorkingSetOp::Close(hylla_storage::WorkingClose {
            scope: Scope::Artifact(a.clone()),
            id: id_of(&a, "edited"),
            expected_snapshot: edit.new_snapshot,
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })])
        .await
        .unwrap();
    assert_eq!(
        incident_counts(&cases, head_edges(&store, &a).await),
        [0; 3],
        "while closed"
    );
    store
        .advance_working_set(vec![WorkingSetOp::Open(hylla_storage::WorkingOpen {
            node: located_node(
                &a,
                "edited",
                Snapshot::working(2, 4).unwrap().value(),
                "reopened",
            ),
        })])
        .await
        .unwrap();
    assert_eq!(
        incident_counts(
            &cases,
            edges_at(&store, &a, SnapshotPredicate::At(pin)).await
        ),
        [1; 3],
        "original published pin"
    );
    let gap = Snapshot::working(2, 3).unwrap();
    assert_eq!(
        incident_counts(
            &cases,
            edges_at(&store, &a, SnapshotPredicate::At(gap)).await
        ),
        [0; 3],
        "reopening must not fill the historical gap"
    );
    assert_eq!(
        incident_counts(&cases, head_edges(&store, &a).await),
        [1; 3],
        "reopened HEAD"
    );
    store.check_corpus_head_counts().await.unwrap();
}

async fn edit_linked_node(store: &SqliteStorage, a: &ArtifactRef, pin: Snapshot) {
    store
        .advance_working(WorkingAdvance {
            node: located_node(a, "edited", 0, "new name"),
            expected_snapshot: pin,
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn promoting_edited_node_preserves_its_incident_links() {
    let (store, a, pin, cases) = published_incident_links().await;
    edit_linked_node(&store, &a, pin).await;
    store
        .promote_working(PromoteWorking {
            artifact: a.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: None,
        })
        .await
        .unwrap();
    for at in [pin, Snapshot::committed(3).unwrap()] {
        assert_eq!(
            incident_counts(
                &cases,
                edges_at(&store, &a, SnapshotPredicate::At(at)).await
            ),
            [1; 3],
            "promoted history at {at:?}"
        );
    }
    assert_eq!(
        incident_counts(&cases, head_edges(&store, &a).await),
        [1; 3]
    );
    assert!(
        store.abandon_working_band(&a).await.unwrap().is_clean(),
        "nothing provisional remains after promotion"
    );
    store.check_corpus_head_counts().await.unwrap();
}

#[tokio::test]
async fn abandoning_edited_node_restores_its_published_incident_links() {
    let (store, a, pin, cases) = published_incident_links().await;
    edit_linked_node(&store, &a, pin).await;
    store.abandon_working_band(&a).await.unwrap();
    assert_eq!(
        incident_counts(&cases, head_edges(&store, &a).await),
        [1; 3]
    );
    for edge in cases {
        let history = store
            .edge_windows(
                &edge.scope,
                &edge.from,
                &edge.to,
                edge.edge_family.as_str(),
                edge.relation_kind.as_deref(),
            )
            .await
            .unwrap();
        assert_eq!(
            history.len(),
            1,
            "only the published generation remains for {}",
            edge.label()
        );
        assert_eq!(history[0].start.snapshot, pin);
        assert!(history[0].end.is_none());
    }
    store.check_corpus_head_counts().await.unwrap();
}

/// A mixed node + edge working fold promotes together; the folded
/// `rows_promoted` counts BOTH tables (NO SILENT CAP).
#[tokio::test]
async fn promote_folds_node_and_edge_restamp_counts() {
    let (store, a) = fresh().await;
    seed_endpoints(&store, &a, 2, &["dep"]).await;
    // Committed node, first-edited into the working band.
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![located_node(
                &a,
                "n",
                Snapshot::committed(2).unwrap().value(),
                "v0",
            )],
            edges: Vec::new(),
        })
        .await
        .expect("seed committed node");
    store
        .advance_working(WorkingAdvance {
            node: located_node(&a, "n", 0, "v1"),
            expected_snapshot: Snapshot::committed(2).unwrap(),
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })
        .await
        .expect("first edit → working node");
    // A fresh working edge in the same band.
    store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: edge_at(&a, "n", "dep", Snapshot::working(2, 1).unwrap().value()),
        })])
        .await
        .expect("open working edge");

    let report = store
        .promote_working(PromoteWorking {
            artifact: a.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: None,
        })
        .await
        .expect("promote");
    assert_eq!(
        report.rows_promoted, 2,
        "one node + one edge re-stamped, counts folded"
    );
    assert_eq!(head_edges(&store, &a).await.len(), 1, "edge at HEAD");
    store.check_corpus_head_counts().await.unwrap();
}

/// mint(EdgeOpen) → reconcile: a stranded working edge (crashed session) is
/// swept and reported; a second sweep is clean.
#[tokio::test]
async fn reconcile_sweeps_stranded_working_edge() {
    let (store, a) = fresh().await;
    // Committed head band 2 ⇒ the working(2,1) edge open is session-band legal;
    // the test still discriminates that reconcile SWEEPS the stranded
    // working edge (folded into working_rows_removed) and a re-sweep is clean.
    seed_endpoints(&store, &a, 2, &["src", "dep"]).await;
    store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: edge_at(&a, "src", "dep", Snapshot::working(2, 1).unwrap().value()),
        })])
        .await
        .expect("open working edge");
    assert_eq!(
        head_edges(&store, &a).await.len(),
        1,
        "working edge at HEAD"
    );

    let report = store
        .reconcile_working_band(&a, 2)
        .await
        .expect("reconcile");
    assert_eq!(
        report.working_rows_removed, 1,
        "the stranded working edge is swept (folded count)"
    );
    assert!(report.bands_ahead.is_empty(), "band 2 == head, not ahead");
    assert!(head_edges(&store, &a).await.is_empty(), "edge gone");

    let again = store.reconcile_working_band(&a, 2).await.expect("resweep");
    assert!(again.is_clean(), "second sweep clean: {again:?}");
    store.check_corpus_head_counts().await.unwrap();
}

/// Session-band consequence: a working EDGE band is
/// swept and folded into `working_rows_removed`, and the in-txn UNIFIED head
/// source FLOORS a STALE caller `head_band=1` UP to the real committed head 3 —
/// so a band that is AT the in-txn head is NOT false-flagged in `bands_ahead`.
///
/// A working row can only be OPENED at the current session band
/// `max(head, 1)`, so a legally-opened working band can never exceed the in-txn
/// committed head: the OLD "open an edge in band 3 over committed head 0" strand
/// is now an illegal `SessionBandMismatch`. This reworks it to the reachable
/// shape — committed head 3, a working edge legally in band 3, reconcile called
/// with a STALE lower floor (1) — and discriminates that (a) the edge leg is
/// still swept + counted (NO SILENT CAP on the edge table), and (b) the
/// in-txn head source dominates the stale floor so band 3 is correctly NOT
/// flagged ahead (a bare `> head_band=1` would FALSE-flag it). The genuine
/// crash-strand "band ahead of the real committed head" is covered by the
/// reconcile.rs unit tests via a raw seed (pub(crate), unreachable from here).
#[tokio::test]
async fn reconcile_edge_band_swept_and_not_false_flagged_ahead_of_stale_floor() {
    let (store, a) = fresh().await;
    // Committed head band 3 ⇒ the working(3,1) edge open is session-band legal.
    seed_committed_head(&store, &a, 3).await;
    store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: edge_at(&a, "src", "dep", Snapshot::working(3, 1).unwrap().value()),
        })])
        .await
        .expect("open working edge in band 3");

    // Caller passes a STALE floor of 1; the in-txn unified head source derives 3
    // and floors up, so band 3 is AT head — not ahead.
    let report = store
        .reconcile_working_band(&a, 1)
        .await
        .expect("reconcile");
    assert!(
        report.bands_ahead.is_empty(),
        "band 3 == in-txn head 3, NOT flagged ahead of the stale floor 1: {:?}",
        report.bands_ahead
    );
    assert_eq!(
        report.working_rows_removed, 1,
        "the working edge leg is still swept + counted (no silent cap)"
    );
    assert!(!report.is_clean(), "a swept row ⇒ not clean");
    store.check_corpus_head_counts().await.unwrap();
}

#[tokio::test]
async fn ingest_refuses_a_working_edit_and_plain_apply_keeps_the_committed_endpoint_across_abandon()
{
    use hylla_storage::{
        INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest, StorageError,
    };
    let (store, a) = fresh().await;
    let scope = Scope::Artifact(a.clone());
    let c2 = Snapshot::committed(2).unwrap();
    let c3 = Snapshot::committed(3).unwrap();
    seed_committed_head(&store, &a, 2).await;
    let target = id_of(&a, "anchor");
    let original = store.node_windows(&scope, &target).await.unwrap()[0]
        .uuid
        .clone();
    store
        .advance_working(WorkingAdvance {
            node: located_node(&a, "anchor", 0, "edited"),
            expected_snapshot: c2,
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })
        .await
        .unwrap();
    let edge = edge_at(&a, "source", "anchor", c3.value());
    let changes = ChangeSet {
        scope: scope.clone(),
        nodes: vec![],
        edges: vec![edge.clone()],
        evict_file_paths: vec![],
    };
    let candidate = Storage::apply_ingest_candidate(
        &store,
        IngestCandidateApply {
            artifact: a.clone(),
            expected_base: Some(c2),
            expected_mutation_epoch: store.artifact_mutation_epoch(&a).await.unwrap(),
            candidate: c3,
            publication_mapping: None,
            request_digest: IngestDigest::new("a".repeat(64)).unwrap(),
            write_digest: IngestDigest::new("b".repeat(64)).unwrap(),
            changes: changes.clone(),
            embeddings: vec![],
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1],
        },
    )
    .await;
    assert!(
        matches!(candidate, Err(StorageError::IngestWorkingStateDrift { .. })),
        "{candidate:?}"
    );
    store.apply(changes).await.unwrap();
    for after_abandon in [false, true] {
        if after_abandon {
            store.abandon_working_band(&a).await.unwrap();
        }
        let rows = store
            .edge_windows(&scope, &edge.from, &target, "depends_on", Some("imports"))
            .await
            .unwrap();
        assert_eq!(rows.len(), 1, "after abandon: {after_abandon}");
        assert_eq!(
            store
                .edge_endpoint_rows(&rows[0].uuid)
                .await
                .unwrap()
                .unwrap()
                .1
                .as_deref(),
            Some(original.as_str()),
            "after abandon: {after_abandon}"
        );
    }
    store.check_corpus_head_counts().await.unwrap();
}

/// mint(node first-edit + EdgeOpen) → abandon: ALL working rows (nodes AND
/// edges) discarded, committed node HEAD restored; report names node vs edge
/// counts separately.
#[tokio::test]
async fn abandon_discards_working_nodes_and_edges_and_restores_head() {
    let (store, a) = fresh().await;
    // Committed node, first-edited into the working band.
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![located_node(
                &a,
                "keep",
                Snapshot::committed(2).unwrap().value(),
                "v0",
            )],
            edges: Vec::new(),
        })
        .await
        .expect("seed committed node");
    store
        .advance_working(WorkingAdvance {
            node: located_node(&a, "keep", 0, "v1"),
            expected_snapshot: Snapshot::committed(2).unwrap(),
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })
        .await
        .expect("first edit");
    store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: edge_at(&a, "keep", "dep", Snapshot::working(2, 1).unwrap().value()),
        })])
        .await
        .expect("open working edge");

    let report = store.abandon_working_band(&a).await.expect("abandon");
    assert_eq!(report.nodes_removed, 1, "the working node edit discarded");
    assert_eq!(report.edges_removed, 1, "the working edge discarded");
    assert_eq!(
        report.committed_rows_reopened, 1,
        "the first-edit-closed committed original restored"
    );

    // HEAD: the pre-edit committed node is back; no edges remain.
    let head = store
        .get_node(&Scope::Artifact(a.clone()), &id_of(&a, "keep"))
        .await
        .expect("committed HEAD restored");
    assert_eq!(head.core.name.as_str(), "v0", "pre-edit content is HEAD");
    assert_eq!(head.version.snapshot_start, Snapshot::committed(2).unwrap());
    assert!(
        head_edges(&store, &a).await.is_empty(),
        "no working edge left"
    );

    // Idempotent: a second abandon touches nothing.
    let again = store.abandon_working_band(&a).await.expect("re-abandon");
    assert!(again.is_clean(), "second abandon clean: {again:?}");
    store.check_corpus_head_counts().await.unwrap();
}

/// At the PUBLIC edge read: a fresh working edge is a ghost at a
/// committed `as_of`, yet HEAD and the working-pinned read still resolve it.
#[tokio::test]
async fn committed_as_of_excludes_working_edge_but_head_keeps_it() {
    let (store, a) = fresh().await;
    let w = Snapshot::working(1, 1).unwrap();
    let committed = Snapshot::committed(1).unwrap().value();
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: vec![],
            nodes: vec![
                located_node(&a, "src", committed, "source"),
                located_node(&a, "dep", committed, "target"),
            ],
            edges: vec![],
        })
        .await
        .unwrap();
    store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: edge_at(&a, "src", "dep", w.value()),
        })])
        .await
        .expect("open working edge");

    assert_eq!(head_edges(&store, &a).await.len(), 1, "HEAD keeps overlay");
    assert_eq!(
        edges_at(&store, &a, SnapshotPredicate::At(w)).await.len(),
        1,
        "working-pinned read resolves its own overlay"
    );
    assert!(
        edges_at(
            &store,
            &a,
            SnapshotPredicate::At(Snapshot::committed(2).unwrap())
        )
        .await
        .is_empty(),
        "committed as_of excludes the working edge ghost"
    );
    store.check_corpus_head_counts().await.unwrap();
}

/// `abandon_working_band` is reachable through the
/// STORAGE PORT (`Arc<dyn Storage>`), mirroring `promote_working` — D7/D8 GDD
/// coordinators hold a trait object, so an inherent-only method was unreachable.
/// The `AbandonReport` is the port type re-exported from `hylla_storage`.
#[tokio::test]
async fn abandon_working_band_reachable_through_port() {
    let (store, a) = fresh().await;
    // First-edit a committed node into the working band, then abandon via dyn.
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![located_node(
                &a,
                "n",
                Snapshot::committed(2).unwrap().value(),
                "v0",
            )],
            edges: Vec::new(),
        })
        .await
        .expect("seed committed node");
    store
        .advance_working(WorkingAdvance {
            node: located_node(&a, "n", 0, "v1"),
            expected_snapshot: Snapshot::committed(2).unwrap(),
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })
        .await
        .expect("first edit");

    let port: Arc<dyn Storage> = Arc::new(store.clone());
    let report = port
        .abandon_working_band(&a)
        .await
        .expect("abandon via port");
    assert_eq!(report.nodes_removed, 1, "working node edit discarded");
    assert_eq!(
        report.committed_rows_reopened, 1,
        "committed original restored to HEAD via the port"
    );
    // HEAD restored to the pre-edit content through the same trait object.
    let head = port
        .get_node(&Scope::Artifact(a.clone()), &id_of(&a, "n"))
        .await
        .expect("HEAD restored");
    assert_eq!(head.core.name.as_str(), "v0");
    store.check_corpus_head_counts().await.unwrap();
}

/// Over the PUBLIC surface with a mixed node+edge session: a CLEAN
/// promote re-stamps the pre-session node close forward, so a following abandon
/// resurrects NOTHING (pre-fix reopened the pre-edit node, double-opening the
/// identity) and the promoted edge stays at HEAD.
#[tokio::test]
async fn clean_promote_then_abandon_resurrects_nothing() {
    let (store, a) = fresh().await;
    seed_endpoints(&store, &a, 2, &["dep"]).await;
    // Committed node first-edited into band 2 + a fresh working edge.
    store
        .apply(ChangeSet {
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![located_node(
                &a,
                "n",
                Snapshot::committed(2).unwrap().value(),
                "v0",
            )],
            edges: Vec::new(),
        })
        .await
        .expect("seed committed node");
    store
        .advance_working(WorkingAdvance {
            node: located_node(&a, "n", 0, "v1"),
            expected_snapshot: Snapshot::committed(2).unwrap(),
            expected_region_hash: HashHex::parse(REGION_A).unwrap(),
        })
        .await
        .expect("first edit");
    store
        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: edge_at(&a, "n", "dep", Snapshot::working(2, 1).unwrap().value()),
        })])
        .await
        .expect("open working edge");

    store
        .promote_working(PromoteWorking {
            artifact: a.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: None,
        })
        .await
        .expect("promote");

    // A following abandon must find nothing to reopen (the pre-session close was
    // re-stamped to committed(3)); pre-fix it reported 1 and double-opened `n`.
    let ab = store.abandon_working_band(&a).await.expect("abandon");
    assert_eq!(
        ab.committed_rows_reopened, 0,
        "clean promote left no reopenable pre-session close (pre-fix 1)"
    );
    assert!(
        ab.is_clean(),
        "abandon after clean promote is clean: {ab:?}"
    );

    // HEAD is the single edited node + the promoted edge — never resurrected.
    let head = store
        .get_node(&Scope::Artifact(a.clone()), &id_of(&a, "n"))
        .await
        .expect("HEAD");
    assert_eq!(head.core.name.as_str(), "v1", "edited content stays HEAD");
    assert_eq!(head.version.snapshot_start, Snapshot::committed(3).unwrap());
    let head_e = head_edges(&store, &a).await;
    assert_eq!(head_e.len(), 1, "promoted edge remains at HEAD");
    assert_eq!(
        head_e[0].version.snapshot_start,
        Snapshot::committed(3).unwrap()
    );
    store.check_corpus_head_counts().await.unwrap();
}
