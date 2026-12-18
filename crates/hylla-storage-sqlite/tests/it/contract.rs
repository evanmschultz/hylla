//! Runs `hylla_test_support::storage_contract_suite` against a real,
//! in-process (no Docker) [`SqliteStorage`] — the executable proof that this
//! adapter honors the `Storage` port (ONE trait, ONE adapter).
//!
//! This is an integration test (`tests/`, its own binary) rather than a
//! `#[cfg(test)]` unit test because the contract suite lives in a separate
//! crate (`hylla-test-support`, a dev-dependency) and exercises this
//! adapter purely through its public `Storage` trait impl — the same
//! surface any real consumer (FE API, MCP tool handlers, `GraphCheck::run`)
//! would use, not this crate's internal inherent methods.

use std::num::NonZeroU32;

use futures::TryStreamExt;
use hylla_model::{
    ArtifactRef, Edge, EdgeFamily, EdgeQuery, Node, NodeIdBuilder, NodeQuery, Scope, Snapshot,
    SnapshotPredicate,
};
use hylla_storage::{DoiBinding, ExternalFact, GraphHead, Storage};
use hylla_storage_sqlite::SqliteStorage;
use hylla_test_support::fixtures::{make_changeset, make_node};

/// Every other test in this binary is evidence about stock SQLite only if the
/// binary's one SQLite engine IS stock SQLite. A second engine linked in
/// exports the same C symbols, and the linker then decides which one answers.
#[test]
fn this_binary_runs_on_stock_sqlite_and_no_other_engine() {
    let conn = rusqlite::Connection::open_in_memory().expect("open");
    let version: String = conn
        .query_row("SELECT sqlite_version()", [], |row| row.get(0))
        .expect("engine version");
    assert_eq!(version, "3.54.1");
    conn.query_row("SELECT libsql_version()", [], |row| row.get::<_, String>(0))
        .expect_err("stock SQLite defines no fork-only function");
}

#[tokio::test]
async fn sqlite_storage_passes_the_full_storage_contract_suite() {
    checked_contract(None).await;
}

// Check each case's store before releasing it. Keeping every in-memory store
// until the end would also keep its connection worker and indexes alive.
async fn checked_contract(width: Option<NonZeroU32>) {
    let previous = std::cell::RefCell::new(None::<SqliteStorage>);
    hylla_test_support::storage_contract_suite(|| async {
        let finished = previous.take();
        if let Some(store) = finished {
            store.check_corpus_head_counts().await.unwrap();
        }
        let store = SqliteStorage::open_in_memory().await.unwrap();
        if let Some(width) = width {
            store.configure_embedding_dim(width).unwrap();
        }
        previous.replace(Some(store.clone()));
        store
    })
    .await;
    previous
        .into_inner()
        .unwrap()
        .check_corpus_head_counts()
        .await
        .unwrap();
}

/// The default suite run above opens vector-LESS stores (no width configured),
/// so `search_and_vector_recall_smoke`'s `Some(vector)` arm SKIPs — the real
/// adapter's `Storage::vector()` / `dim()` / `top_k` PORT path never executes in
/// any test. Re-run the FULL suite over CONFIGURED-dim stores (the width latched
/// BEFORE each per-test `ensure_schema` renders the vector table's DDL) so that
/// arm exercises a real, configured-dim `top_k` round-trip THROUGH the port —
/// keeping the vector contract live in-tree, not dead behind a probe-`None`
/// skip.
#[tokio::test]
async fn sqlite_storage_passes_the_contract_suite_with_a_configured_vector_dim() {
    checked_contract(Some(NonZeroU32::new(8).unwrap())).await;
}

/// Opens a schema-ready adapter behind the `Storage` port — the exact
/// `&dyn Storage` shape every real consumer holds, proving the external-fact
/// OVERRIDE fires through the trait, not just the inherent method.
async fn port() -> std::sync::Arc<dyn Storage> {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    Storage::ensure_schema(&storage)
        .await
        .expect("ensure_schema");
    std::sync::Arc::new(storage)
}

/// The adapter OVERRIDES the fail-loud
/// default — `record_external_facts` persists, `list_external_facts` reads them
/// back cursor-drained and DOI-isolated, through the `Storage` port.
#[tokio::test]
async fn external_facts_round_trip_through_the_storage_port() {
    let store = port().await;
    let facts = vec![
        ExternalFact {
            doi: "10.1/a".into(),
            fact_kind: "retracted".into(),
            source: "retraction-watch".into(),
            payload_json: r#"{"nature":"Retraction"}"#.into(),
            retrieved_at: 100,
        },
        ExternalFact {
            doi: "10.2/b".into(),
            fact_kind: "concern".into(),
            source: "crossref".into(),
            payload_json: "{}".into(),
            retrieved_at: 200,
        },
    ];
    store.record_external_facts(&facts).await.expect("record");

    let a = store.list_external_facts("10.1/a").await.expect("list a");
    assert_eq!(
        a,
        vec![facts[0].clone()],
        "DOI filter isolates + payload exact"
    );
    assert!(
        store
            .list_external_facts("10.9/none")
            .await
            .expect("absent doi is empty, never Unsupported after override")
            .is_empty()
    );
}

/// DOI binding round-trips through the port.
#[tokio::test]
async fn doi_binding_round_trips_through_the_storage_port() {
    let store = port().await;
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let node_id = NodeIdBuilder::new(&artifact).segment("paper").build();
    store
        .record_doi_binding("10.1/a", &Scope::Artifact(artifact.clone()), &node_id)
        .await
        .expect("bind");
    let bindings = store.doi_bindings("10.1/a").await.expect("read");
    assert_eq!(
        bindings,
        vec![DoiBinding {
            doi: "10.1/a".into(),
            scope: Scope::Artifact(artifact),
            node_id,
        }]
    );
}

/// A fact append + a `--doi` bind write ZERO
/// `nodes` rows — the side-store is provenance, never graph content — verified
/// through the port's own `nodes_page` reader.
#[tokio::test]
async fn side_store_writes_leave_the_graph_empty_through_the_port() {
    let store = port().await;
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let node_id = NodeIdBuilder::new(&artifact).segment("p").build();
    store
        .record_external_facts(&[ExternalFact {
            doi: "10.1/a".into(),
            fact_kind: "retracted".into(),
            source: "retraction-watch".into(),
            payload_json: "{}".into(),
            retrieved_at: 1,
        }])
        .await
        .expect("record fact");
    store
        .record_doi_binding("10.1/a", &Scope::Artifact(artifact.clone()), &node_id)
        .await
        .expect("bind");

    let page = store
        .nodes_page(
            NodeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            },
            NonZeroU32::new(16).unwrap(),
            None,
        )
        .await
        .expect("read nodes");
    assert!(
        page.items.is_empty(),
        "side-store writes minted no graph nodes"
    );
}

/// Cursor-DRAINS every node in `scope` at `pred` through the port, returning
/// FULL [`Node`] structs (identity + locator + veracity + lineage window +
/// enrichment) — not a lossy `(id, name)` projection. The stronger observation
/// surface the temporal-isolation check compares before/after an activation
/// write, so a regression mutating ANY node field (not just id/name) fails the
/// byte-identical lock. `nodes` is the cursor-drained DEFAULT reader (no
/// implicit page cap), so this sees every matching row.
async fn nodes_at(
    store: &std::sync::Arc<dyn Storage>,
    scope: &Scope,
    pred: Option<SnapshotPredicate>,
) -> Vec<Node> {
    let mut out: Vec<Node> = store
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: pred,
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("drain nodes");
    out.sort_by(|a, b| a.core.id.as_str().cmp(b.core.id.as_str()));
    out
}

/// Cursor-DRAINS every edge in `scope` through the port as full [`Edge`]
/// structs — the second half of the byte-identical observation surface (an
/// activation write must perturb neither nodes NOR edges).
async fn edges_all(store: &std::sync::Arc<dyn Storage>, scope: &Scope) -> Vec<Edge> {
    let mut out: Vec<Edge> = store
        .edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .try_collect()
        .await
        .expect("drain edges");
    out.sort_by(|a, b| {
        (a.from.as_str(), a.to.as_str(), a.label()).cmp(&(
            b.from.as_str(),
            b.to.as_str(),
            b.label(),
        ))
    });
    out
}

#[tokio::test]
async fn edge_endpoints_name_the_rows_at_the_edge_start() {
    let store = SqliteStorage::open_in_memory().await.unwrap();
    store.ensure_schema().await.unwrap();
    let artifact = ArtifactRef::new("example/endpoint-rows", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let band = |n| Snapshot::committed(n).unwrap();
    let source = make_node(&artifact, "source", band(1).value());
    let local = make_node(&artifact, "local", band(1).value());
    let other = ArtifactRef::new("example/other", "main").unwrap();
    let other_scope = Scope::Artifact(other.clone());
    let target = make_node(&other, "target", band(1).value());
    let historical = make_node(&other, "historical", band(1).value());
    let mut later = historical.clone();
    later.version = hylla_model::SnapshotWindow::open(band(7));
    let missing = make_node(&artifact, "absent", band(1).value()).core.id;
    store
        .apply(make_changeset(
            other_scope.clone(),
            vec![target.clone(), historical.clone()],
        ))
        .await
        .unwrap();
    store
        .apply(make_changeset(other_scope.clone(), vec![later]))
        .await
        .unwrap();
    store
        .apply(make_changeset(
            scope.clone(),
            vec![source.clone(), local.clone()],
        ))
        .await
        .unwrap();
    let mut newer = source.clone();
    newer.version = hylla_model::SnapshotWindow::open(band(2));
    store
        .apply(make_changeset(scope.clone(), vec![newer]))
        .await
        .unwrap();
    let mut batch = make_changeset(scope.clone(), vec![]);
    for to in [
        target.core.id.clone(),
        historical.core.id.clone(),
        missing.clone(),
        local.core.id.clone(),
    ] {
        batch.edges.push(Edge {
            from: source.core.id.clone(),
            to,
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: scope.clone(),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: hylla_model::SnapshotWindow::open(band(1)),
        });
    }
    store.apply(batch).await.unwrap();
    let sources = store.node_windows(&scope, &source.core.id).await.unwrap();
    let targets = store
        .node_windows(&other_scope, &target.core.id)
        .await
        .unwrap();
    assert_eq!(sources.len(), 2);
    assert_eq!(targets.len(), 1);
    assert_eq!(
        store
            .node_windows(&other_scope, &historical.core.id)
            .await
            .unwrap()
            .len(),
        2
    );
    let locals = store.node_windows(&scope, &local.core.id).await.unwrap();
    assert_eq!(locals.len(), 1);
    for id in [
        &target.core.id,
        &historical.core.id,
        &missing,
        &local.core.id,
    ] {
        let edges = store
            .edge_windows(&scope, &source.core.id, id, "contains", None)
            .await
            .unwrap();
        assert_eq!(edges.len(), 1);
        let (from_row, to_row) = store
            .edge_endpoint_rows(&edges[0].uuid)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(from_row.as_deref(), Some(sources[0].uuid.as_str()));
        assert_eq!(
            to_row.as_deref(),
            (id == &local.core.id).then_some(locals[0].uuid.as_str())
        );
    }
}

#[tokio::test]
async fn replacing_a_callee_copies_kept_edges_but_not_a_fresh_close() {
    use hylla_model::SnapshotWindow;
    let store = SqliteStorage::open_in_memory().await.unwrap();
    store.ensure_schema().await.unwrap();
    let artifact = ArtifactRef::new("example/incident", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let first = Snapshot::committed(1).unwrap();
    let next = Snapshot::committed(2).unwrap();
    let nodes: Vec<_> = ["caller", "callee", "dropped", "concept", "alias"]
        .map(|name| make_node(&artifact, name, first.value()))
        .into();
    let mut seed = make_changeset(scope.clone(), nodes.clone());
    for (from, to, kind) in [
        (0, 1, "calls"),
        (2, 1, "calls"),
        (1, 3, "expresses"),
        (4, 1, "alias-of"),
    ] {
        seed.edges.push(Edge {
            from: nodes[from].core.id.clone(),
            to: nodes[to].core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(kind.into()),
            scope: scope.clone(),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(first),
        });
    }
    let edges = seed.edges.clone();
    store.apply(seed).await.unwrap();
    let mut replacement = nodes[1].clone();
    replacement.version = SnapshotWindow::open(next);
    let mut batch = make_changeset(scope.clone(), vec![replacement]);
    let mut dropped = edges[1].clone();
    dropped.version.snapshot_end = Some(next);
    batch.edges.push(dropped);
    let report = store.apply(batch).await.unwrap();
    assert_eq!(
        report.edges_written, 4,
        "one explicit close and three copies"
    );
    assert_eq!(report.windows_closed, 5, "one node and four edge windows");
    for (i, edge) in edges.iter().enumerate() {
        let windows = store
            .edge_windows(
                &scope,
                &edge.from,
                &edge.to,
                "depends_on",
                edge.relation_kind.as_deref(),
            )
            .await
            .unwrap();
        assert_eq!(
            windows.len(),
            if i == 1 { 1 } else { 2 },
            "{} -> {}",
            edge.from,
            edge.to
        );
        assert_eq!(windows[0].end.as_ref().map(|end| end.snapshot), Some(next));
        if i != 1 {
            assert!(windows[1].end.is_none());
            let from = store.node_windows(&scope, &edge.from).await.unwrap();
            let to = store.node_windows(&scope, &edge.to).await.unwrap();
            assert_eq!(
                store
                    .edge_endpoint_rows(&windows[1].uuid)
                    .await
                    .unwrap()
                    .unwrap(),
                (
                    Some(from.last().unwrap().uuid.clone()),
                    Some(to.last().unwrap().uuid.clone())
                )
            );
        }
    }
}

/// Activation is NON-VERSIONED — writing
/// activations must NOT perturb a temporal read. A snapshot/`as_of` read
/// returns byte-identical rows before and after `record_activation`, proving
/// the side-table never opens a window nor touches the graph.
#[tokio::test]
async fn activation_writes_leave_temporal_reads_byte_identical() {
    use hylla_model::SnapshotWindow;

    let store = port().await;
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    // TWO nodes + a real Contains edge, so the byte-identical lock covers the
    // edges table (and full Node fields), not just an (id,name) node projection.
    let parent = make_node(&artifact, "mod_x", 1);
    let child = make_node(&artifact, "fn_a", 1);
    let id = child.core.id.clone();
    let edge = Edge {
        from: parent.core.id.clone(),
        to: child.core.id.clone(),
        edge_family: EdgeFamily::Contains,
        relation_kind: None,
        scope: scope.clone(),
        algo_provenance: "human-curated".into(),
        confidence: 1.0,
        confidence_tier: hylla_model::ConfidenceTier::Extracted,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(1)),
    };
    let mut cs = make_changeset(scope.clone(), vec![parent, child]);
    cs.edges = vec![edge];
    store
        .apply(cs)
        .await
        .expect("apply nodes+edge at snapshot 1");

    // Full observation surface: FULL Node structs + FULL Edge structs + the
    // O(1) GraphHead marker, at both as_of(1) and HEAD.
    let as_of = Some(SnapshotPredicate::at(Snapshot::new(1)));
    let before_asof: Vec<Node> = nodes_at(&store, &scope, as_of).await;
    let before_head: Vec<Node> = nodes_at(&store, &scope, None).await;
    let before_edges: Vec<Edge> = edges_all(&store, &scope).await;
    let before_head_marker: GraphHead = store
        .graph_head(Some(scope.clone()))
        .await
        .expect("graph_head");
    assert!(!before_asof.is_empty(), "node visible at as_of(1)");
    assert!(
        !before_edges.is_empty(),
        "contains edge present before writes"
    );

    // Reinforce twice (recorded at a snapshot AHEAD of the read) — a busy
    // usage stream must not leak into history.
    store
        .record_activation(std::slice::from_ref(&id), Snapshot::new(1))
        .await
        .expect("reinforce");
    store
        .record_activation(std::slice::from_ref(&id), Snapshot::new(9))
        .await
        .expect("reinforce again");

    assert_eq!(
        nodes_at(&store, &scope, as_of).await,
        before_asof,
        "as_of read byte-identical (full Node structs) after activation writes"
    );
    assert_eq!(
        nodes_at(&store, &scope, None).await,
        before_head,
        "HEAD read byte-identical (full Node structs) after activation writes"
    );
    assert_eq!(
        edges_all(&store, &scope).await,
        before_edges,
        "edges byte-identical after activation writes (side-table touches no edge)"
    );
    assert_eq!(
        store.graph_head(Some(scope.clone())).await.expect("head"),
        before_head_marker,
        "GraphHead (counts + max_snapshot) unmoved by activation writes"
    );

    // The signal DID land in the side-table (usage_count=2), just not the graph.
    let map = store
        .activations(std::slice::from_ref(&id))
        .await
        .expect("read activation");
    assert_eq!(map[&id].usage_count, 2);
    assert_eq!(map[&id].last_used_snapshot, Snapshot::new(9));
}

/// The `apply()`/`ChangeSet` path carries
/// NO activation — applying a node leaves the activation side-table empty for
/// it. Only `record_activation` writes it.
#[tokio::test]
async fn apply_writes_no_activation_row() {
    let store = port().await;
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let node = make_node(&artifact, "fn_a", 1);
    let id = node.core.id.clone();
    store
        .apply(make_changeset(scope, vec![node]))
        .await
        .expect("apply");
    assert!(
        store
            .activations(&[id])
            .await
            .expect("read activation")
            .is_empty(),
        "apply() must never mint an activation row"
    );
}
