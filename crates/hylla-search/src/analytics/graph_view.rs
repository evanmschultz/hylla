//! [`graph_view()`] — one scope's drawable graph: every node that passes the
//! decl-level kind filter and every edge, each slim-projected, with true
//! totals and an account of what could not be drawn, plus the optional
//! concept-group overlay. The background kinds (package and lock file nodes),
//! and their edges, are left out unless the caller asks for them or names
//! their kind.
//!
//! Both reads are cursor-drained to completion, never a bounded page, so the
//! totals are the scan's own counts. Both are narrow: storage selects only the
//! columns the wire keeps ([`Storage::graph_nodes`], [`Storage::graph_edges`]),
//! never a row body.

use futures::StreamExt;
use hylla_model::{EdgeFamily, EdgeQuery, NodeId, NodeQuery, Scope, is_lock_graph_kind};
use hylla_storage::{Storage, StorageError};
use serde::Serialize;
use thiserror::Error;

use super::concept_group::{ConceptGroup, get_concept_group};
use super::endpoint::{EndpointGap, judge_endpoints};
use crate::SearchError;

/// Structural kinds excluded from the DEFAULT decl-level [`GraphView`] when
/// a caller passes no explicit `kinds` allow-list: `registry.SlotAnchor` is
/// pure rename-tracking bookkeeping and `code.ImportTarget` is a contentless
/// stub no builder mints and no eviction predicate can reach, so a corpus may
/// still hold one — neither is a declaration a human or agent viewing the graph
/// wants to see by default.
pub const DECL_LEVEL_EXCLUDED_KINDS: &[&str] = &["registry.SlotAnchor", "code.ImportTarget"];

/// Returns whether `kind` should appear in a [`GraphView`] under `allow`
/// (the caller's explicit kind filter).
///
/// An empty `allow` list means "decl-level default": everything except
/// [`DECL_LEVEL_EXCLUDED_KINDS`]. A non-empty `allow` list is an exact
/// allow-list — `kind` must be one of the named kinds. Matches the
/// "empty filter = permissive" convention `hylla_model::NodeQuery::kinds`
/// itself already documents.
pub fn passes_decl_level_filter(kind: &str, allow: &[String]) -> bool {
    if allow.is_empty() {
        !DECL_LEVEL_EXCLUDED_KINDS.contains(&kind)
    } else {
        allow.iter().any(|k| k == kind)
    }
}

/// Whether a [`GraphView`] leaves `kind` out, with every edge to or from it: a
/// background kind, a package or lock file node
/// ([`hylla_model::LOCK_GRAPH_KIND_PREFIXES`]), under the decl-level default
/// (an empty `allow`) while `include_packages` is off. The developer ruled that
/// they stay in the graph, so the dependency chain can be walked on request,
/// and stay out of the default view. A caller that names their kind in `allow`
/// gets them, as a search that names it does.
pub fn left_out_by_default(kind: &str, allow: &[String], include_packages: bool) -> bool {
    allow.is_empty() && !include_packages && is_lock_graph_kind(kind)
}

/// One [`GraphView`] node — the SLIM wire projection the FE graph render
/// needs, NOT a full `hylla_model::Node`.
///
/// FE2A fork-A projection (NOT a cap): every node in scope is still returned
/// and `GraphView::node_total` stays the true count — only each node's HEAVY
/// per-node body (`content`, `locator`, `scope`, `version` window,
/// `enrichment` payload) is dropped from the graph-view wire, because the
/// canvas render only needs identity + a kind glyph + fold/enrich affordances.
/// A caller wanting a node's full body pulls it from
/// `node_detail` on click — one round trip per opened
/// node, not the whole heavy corpus on every graph fetch.
#[derive(Debug, Clone, Serialize)]
pub struct GraphNode {
    /// Stable node identity (the `node_detail` lookup key).
    pub id: NodeId,
    /// Human-readable display name (`hylla_model::NodeCore::name`).
    pub name: String,
    /// Structural kind (`hylla_model::NodeCore::kind`, e.g. `code.Function`) —
    /// drives the render glyph/color.
    pub kind: String,
    /// True if some returned edge is a `contains` edge originating at this
    /// node (i.e. it has at least one containment child in this view) — the
    /// fold/expand affordance, computed without a second round trip.
    pub has_children: bool,
    /// True iff the source node carries `enrichment.is_some()` — a BOOLEAN
    /// presence flag for the "summarized" badge, never the summary body
    /// (which rides `node_detail`).
    pub enriched: bool,
}

/// One [`GraphView`] edge — the SLIM wire projection, NOT a full
/// `hylla_model::Edge`.
///
/// FE2A fork-A projection (NOT a cap): every edge in scope is still returned
/// and `GraphView::edge_total` stays true — only the per-edge provenance body
/// (`scope`, `algo_provenance`, `confidence`, `confidence_tier`, `veracity`,
/// `version` window) is dropped, since the canvas render only needs the two
/// endpoints and a relation label. Full edge provenance rides
/// `node_detail`'s incoming/outgoing sets.
#[derive(Debug, Clone, Serialize)]
pub struct GraphViewEdge {
    /// Source node id.
    pub from: NodeId,
    /// Target node id.
    pub to: NodeId,
    /// Structural edge-table family (the primary discriminator) — drives the
    /// render style.
    pub edge_family: EdgeFamily,
    /// Dependency verb refining a `depends_on` row (`imports`/`calls`/…);
    /// `None` on `contains`/`defines_value_of` (`hylla_model::Edge`
    /// invariant: `Some` iff `edge_family == DependsOn`).
    pub relation_kind: Option<String>,
}

/// What a [`GraphView`] did NOT draw, counted where the drop happens.
///
/// NO SILENT CAPS: the kind filter removes real nodes, so a viewer told only
/// `node_total` is told a number it cannot reconcile against what the same
/// scan saw. The per-kind breakdown is what lets a surface say WHICH
/// declarations are absent rather than only how many.
///
/// Every count here is HEAD. `graph_view` sends no snapshot, version or
/// git predicate, so its scan returns open windows only and a closed-window
/// node is in neither `node_total` nor `nodes`.
///
/// The two edge counts are SEPARATE because they answer different questions
/// and have different fixes: one is the viewer's own filter talking back, the
/// other is an endpoint this call never saw at all. A single merged figure
/// cannot tell a reader whether widening `kinds` would bring the edge back.
#[derive(Debug, Clone, Default, Serialize)]
pub struct GraphExclusions {
    /// Nodes dropped by the kind filter, the background nodes (package and
    /// lock file nodes) the default leaves out ([`left_out_by_default`])
    /// among them. `node_total + nodes` equals the open-window node count of
    /// `scope`.
    pub nodes: u64,
    /// The same total split by node kind — the filter's own accounting, never
    /// a re-scan.
    pub nodes_by_kind: std::collections::BTreeMap<String, u64>,
    /// Undrawable edges whose every missing endpoint WAS dropped by this
    /// call's kind filter — so widening `kinds` would restore them. These
    /// edges ARE still in `edges` and DO count toward `edge_total`; nothing is
    /// filtered twice.
    pub edges_dangling_filtered: u64,
    /// Undrawable edges with at least one endpoint this call never scanned at
    /// all: outside `scope`, on a closed window, or an id no node carries.
    /// Widening `kinds` would NOT restore these, which is exactly why they are
    /// not pooled with the filtered count.
    ///
    /// An edge missing endpoints of both classes lands HERE: the unresolved
    /// endpoint is the cause the viewer cannot act on, and the buckets stay
    /// disjoint so their sum is the true undrawable total.
    pub edges_dangling_unresolved: u64,
    /// Edges to or from a background node (a package or lock file node) the
    /// default leaves out ([`left_out_by_default`]). They are NOT in `edges`
    /// and NOT in `edge_total`: an edge into the dependency chain leads
    /// nowhere the view draws. Asking for packages brings them back.
    pub edges_left_out: u64,
}

/// A [`graph_view()`] result.
///
/// `node_total`/`edge_total` are the TRUE counts of what this call's
/// underlying scan found (both `graph_nodes`/`graph_edges` storage reads are
/// cursor-drained to completion, never a bounded page) — `truncated` stays
/// `false` unconditionally because this method never bounds its own read,
/// closing the exact "`GraphForArtifact` silently truncates AND lies about
/// totals" gap the v1 postmortem calls out (NO SILENT CAPS).
///
/// `nodes`/`edges` are SLIM projections ([`GraphNode`]/[`GraphViewEdge`], not
/// `hylla_model::Node`/`Edge`): every node/edge is still present and the
/// totals stay true (`truncated: false`) — only each row's heavy per-item body
/// is dropped from the graph wire, since it lives on `node_detail`. This is a
/// wire shape, NOT a NO-SILENT-CAPS violation: nothing is omitted, only
/// per-row detail deferred.
#[derive(Debug, Clone, Serialize)]
pub struct GraphView {
    /// Every node passing the kind filter, slim-projected.
    pub nodes: Vec<GraphNode>,
    /// Every edge in `scope`, slim-projected.
    pub edges: Vec<GraphViewEdge>,
    /// `nodes.len()` — named explicitly (rather than left implicit) so a
    /// caller has one field to compare against `nodes.len()` as a
    /// self-consistency check.
    pub node_total: u64,
    /// `edges.len()`, same rationale as `node_total`.
    pub edge_total: u64,
    /// Always `false` — see the struct doc.
    pub truncated: bool,
    /// What this call could not draw, so a viewer can reconcile `node_total`
    /// against the open-window node count of `scope` and can tell a
    /// filtered-out endpoint from one that was never scanned.
    pub excluded: GraphExclusions,
    /// Populated only when the request set `include_concept_groups: true`.
    pub concept_groups: Vec<ConceptGroup>,
}

/// Why [`graph_view()`] failed, kept apart by source: a failed node or edge
/// read is a storage fault a caller may branch on, while a refused
/// concept-group overlay is a search failure.
#[derive(Debug, Error)]
pub enum GraphViewError {
    /// The node or edge read failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// The concept-group overlay failed.
    #[error(transparent)]
    ConceptGroups(SearchError),
}

/// Reads `scope`'s drawable graph: the nodes that pass
/// [`passes_decl_level_filter`] under `kinds`, every edge, the exclusion
/// account, and the concept groups when `include_concept_groups` is set.
/// The background kinds (package and lock file nodes) and their edges are left
/// out unless `include_packages` is set or `kinds` names them
/// ([`left_out_by_default`]).
///
/// Both storage reads are drained whole, with no limit, so the exclusion is
/// applied here, as each row streams in: no left-out row can take the place
/// of a drawn one, and every count is the scan's own.
///
/// # Errors
/// [`GraphViewError::Storage`] when the node or edge read fails;
/// [`GraphViewError::ConceptGroups`] when the overlay is refused.
pub async fn graph_view(
    storage: &dyn Storage,
    scope: &Scope,
    kinds: &[String],
    include_packages: bool,
    include_concept_groups: bool,
) -> Result<GraphView, GraphViewError> {
    let mut node_stream = storage.graph_nodes(NodeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    });
    let mut nodes = Vec::new();
    // Counted AT the drop, never re-derived by a second scan: a separate
    // pass could disagree with the filter and the viewer would have no way
    // to tell which number lied.
    let mut excluded = GraphExclusions::default();
    let mut filtered_ids: std::collections::HashSet<NodeId> = std::collections::HashSet::new();
    // The background nodes (package and lock file nodes) left out with their edges.
    let mut left_out_ids: std::collections::HashSet<NodeId> = std::collections::HashSet::new();
    while let Some(node) = node_stream.next().await {
        let node = node?;
        if left_out_by_default(&node.kind, kinds, include_packages) {
            excluded.nodes += 1;
            *excluded.nodes_by_kind.entry(node.kind).or_insert(0) += 1;
            left_out_ids.insert(node.id);
        } else if passes_decl_level_filter(&node.kind, kinds) {
            nodes.push(node);
        } else {
            excluded.nodes += 1;
            *excluded.nodes_by_kind.entry(node.kind).or_insert(0) += 1;
            // Kept so an undrawable edge can name WHICH cause cost it an
            // endpoint; a bare count cannot distinguish "widen `kinds`"
            // from "this endpoint is not in scope at all".
            filtered_ids.insert(node.id);
        }
    }

    let mut edge_stream = storage.graph_edges(EdgeQuery {
        scope: Some(scope.clone()),
        ..Default::default()
    });
    let mut edges = Vec::new();
    while let Some(edge) = edge_stream.next().await {
        let edge = edge?;
        if left_out_ids.contains(&edge.from) || left_out_ids.contains(&edge.to) {
            excluded.edges_left_out += 1;
            continue;
        }
        edges.push(edge);
    }

    let has_children_from: std::collections::HashSet<&NodeId> = edges
        .iter()
        .filter(|e| e.edge_family == EdgeFamily::Contains)
        .map(|e| &e.from)
        .collect();

    let node_total = nodes.len() as u64;
    let edge_total = edges.len() as u64;
    let drawn: std::collections::HashSet<&NodeId> = nodes.iter().map(|n| &n.id).collect();
    // The node rows were read at the edge read's own pin, so the endpoint
    // judgement tests them and reads nothing again. Each edge lands in at
    // most one bucket, so their sum is the true undrawable total.
    for edge in &edges {
        match judge_endpoints(&edge.from, &edge.to, &drawn, &filtered_ids) {
            Some(EndpointGap::Unresolved) => excluded.edges_dangling_unresolved += 1,
            Some(EndpointGap::Filtered) => excluded.edges_dangling_filtered += 1,
            None => {}
        }
    }
    // Storage never read a body: only identity, kind glyph and the
    // fold/enrich flags reach the graph wire; the full body lives on
    // `node_detail`. `enriched` is a boolean presence flag, NEVER the
    // summary payload.
    let graph_nodes = nodes
        .into_iter()
        .map(|node| GraphNode {
            has_children: has_children_from.contains(&node.id),
            enriched: node.enriched,
            id: node.id,
            name: node.name,
            kind: node.kind,
        })
        .collect();

    // Endpoints and relation label only; full provenance rides
    // `node_detail`'s incoming/outgoing sets.
    let graph_edges = edges
        .into_iter()
        .map(|edge| GraphViewEdge {
            from: edge.from,
            to: edge.to,
            edge_family: edge.edge_family,
            relation_kind: edge.relation_kind,
        })
        .collect();

    let concept_groups = if include_concept_groups {
        get_concept_group(storage)
            .await
            .map_err(GraphViewError::ConceptGroups)?
    } else {
        Vec::new()
    };

    Ok(GraphView {
        nodes: graph_nodes,
        edges: graph_edges,
        node_total,
        edge_total,
        truncated: false,
        excluded,
        concept_groups,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> Arc<dyn Storage> {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // Fully-qualified: `Storage::ensure_schema` chains the FTS5/vector
        // DDL on top of the inherent `SqliteStorage::ensure_schema`'s base
        // tables (see `hylla-storage-sqlite/src/lib.rs`'s trait-impl doc) —
        // calling `storage.ensure_schema()` here would silently resolve to
        // the inherent method by name resolution and leave search unusable.
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema");
        Arc::new(storage)
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/fe-api-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        }
    }

    #[test]
    fn empty_kind_filter_excludes_decl_level_bookkeeping_kinds() {
        assert!(!passes_decl_level_filter("registry.SlotAnchor", &[]));
        assert!(!passes_decl_level_filter("code.ImportTarget", &[]));
        assert!(passes_decl_level_filter("code.Function", &[]));
    }

    #[test]
    fn explicit_kind_filter_is_an_exact_allow_list() {
        let allow = vec!["code.Function".to_string()];
        assert!(passes_decl_level_filter("code.Function", &allow));
        assert!(!passes_decl_level_filter("file.Source", &allow));
        // Even a normally-excluded bookkeeping kind is allowed if the
        // caller explicitly asked for it.
        assert!(!passes_decl_level_filter("registry.SlotAnchor", &allow));
    }

    #[tokio::test]
    async fn graph_view_excludes_bookkeeping_kinds_by_default_and_reports_true_totals() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let visible = node(&artifact, "a.rs", "code.Function", "a");
        let bookkeeping = node(&artifact, "anchor-1", "registry.SlotAnchor", "a");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![visible.clone(), bookkeeping],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let view = graph_view(storage.as_ref(), &scope, &[], false, false)
            .await
            .expect("graph_view");

        assert_eq!(view.node_total, 1, "bookkeeping kind excluded by default");
        assert_eq!(view.nodes.len(), 1);
        assert_eq!(view.nodes[0].id, visible.core.id);
        assert!(!view.truncated, "graph_view never silently truncates");
    }

    /// The kind filter's own accounting must close against the node count the
    /// same scan sees — a viewer that cannot reconcile `node_total` with what
    /// the scope holds is being silently capped.
    ///
    /// Both sides carry no temporal predicate, so both are HEAD: closed
    /// windows are in neither, and this proves nothing about them.
    #[tokio::test]
    async fn graph_view_excluded_count_closes_against_the_head_node_count() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let visible = node(&artifact, "a.rs", "code.Function", "a");
        let anchor = node(&artifact, "anchor-1", "registry.SlotAnchor", "a");
        let import = node(&artifact, "import-1", "code.ImportTarget", "serde");
        // No node ever carries this id, so an edge touching it is undrawable
        // for a reason widening `kinds` cannot fix.
        let ghost = NodeIdBuilder::new(&artifact).segment("ghost").build();
        let depends = |from: NodeId, to: NodeId| hylla_model::Edge {
            from,
            to,
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        // Both filter directions are present ON PURPOSE: with only the `to`
        // case the `from` half of the dangling check is unfalsifiable and can
        // be deleted with the suite still green.
        let dangling_to = depends(visible.core.id.clone(), import.core.id.clone());
        let dangling_from = depends(import.core.id.clone(), visible.core.id.clone());
        let dangling_unresolved = depends(visible.core.id.clone(), ghost);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![visible, anchor, import],
                edges: vec![dangling_to, dangling_from, dangling_unresolved],
            })
            .await
            .expect("apply");

        // No snapshot/version/git predicate, so this is the OPEN-window count.
        let mut head_rows = 0u64;
        let mut stream = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(n) = stream.next().await {
            n.expect("node row");
            head_rows += 1;
        }
        drop(stream);

        let view = graph_view(storage.as_ref(), &scope, &[], false, false)
            .await
            .expect("graph_view");

        assert_eq!(
            head_rows, 3,
            "fixture holds one drawn node and two excluded"
        );
        assert_eq!(
            view.node_total + view.excluded.nodes,
            head_rows,
            "excluded count must close against the open-window node count"
        );
        assert_eq!(
            view.excluded.nodes_by_kind.get("registry.SlotAnchor"),
            Some(&1)
        );
        assert_eq!(
            view.excluded.nodes_by_kind.get("code.ImportTarget"),
            Some(&1)
        );
        assert_eq!(
            view.excluded.edges_dangling_filtered, 2,
            "both the `to`-side and the `from`-side filtered endpoint count"
        );
        assert_eq!(
            view.excluded.edges_dangling_unresolved, 1,
            "the edge into an id no node carries is not a filter effect"
        );
        assert_eq!(
            view.edge_total, 3,
            "an undrawable edge is still returned and still counted"
        );
    }

    /// RANGES over the classifier's whole input space instead of adding a
    /// fixture per cause. Each endpoint is in one of three states — drawn,
    /// dropped by this call's kind filter, or carried by no node the call
    /// scanned — so `from` × `to` is nine cells and there is no tenth.
    ///
    /// The common case is the one a per-cause fixture keeps missing: with
    /// every fixture dangling, `} else if filtered {` could be widened to a
    /// bare `} else {` and an edge joining two drawn nodes would be counted
    /// as undrawable with the suite still green. The both-drawn cell is what
    /// makes that mutation fatal.
    #[tokio::test]
    async fn graph_view_buckets_every_endpoint_state_combination() {
        /// What the classifier can see about one endpoint.
        #[derive(Clone, Copy, Debug)]
        enum End {
            Drawn,
            Filtered,
            Unresolved,
        }
        /// Which counter the edge must land in — `None` meaning neither.
        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Bucket {
            None,
            Filtered,
            Unresolved,
        }
        use Bucket as B;
        use End as E;

        let table = [
            (E::Drawn, E::Drawn, B::None),
            (E::Drawn, E::Filtered, B::Filtered),
            (E::Drawn, E::Unresolved, B::Unresolved),
            (E::Filtered, E::Drawn, B::Filtered),
            (E::Filtered, E::Filtered, B::Filtered),
            (E::Filtered, E::Unresolved, B::Unresolved),
            (E::Unresolved, E::Drawn, B::Unresolved),
            (E::Unresolved, E::Filtered, B::Unresolved),
            (E::Unresolved, E::Unresolved, B::Unresolved),
        ];

        for (from_state, to_state, expected) in table {
            let cell = format!("from {from_state:?} / to {to_state:?}");
            let storage = store().await;
            let artifact = artifact();
            let scope = Scope::Artifact(artifact.clone());

            // `code.Function` passes the decl-level default and
            // `code.ImportTarget` is dropped by it, so the node's KIND is what
            // puts an endpoint in the filtered state. An unresolved endpoint
            // mints no node at all — the id is well formed and nothing carries
            // it.
            let mut nodes = Vec::new();
            let mut endpoint = |state: End, segment: &str| {
                match state {
                    E::Drawn => nodes.push(node(&artifact, segment, "code.Function", segment)),
                    E::Filtered => {
                        nodes.push(node(&artifact, segment, "code.ImportTarget", segment))
                    }
                    E::Unresolved => {}
                }
                NodeIdBuilder::new(&artifact).segment(segment).build()
            };
            let from = endpoint(from_state, "from");
            let to = endpoint(to_state, "to");

            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes,
                    edges: vec![hylla_model::Edge {
                        from,
                        to,
                        edge_family: hylla_model::EdgeFamily::DependsOn,
                        relation_kind: Some("imports".into()),
                        scope: scope.clone(),
                        algo_provenance: "tree-sitter@0.1.0".into(),
                        confidence: 1.0,
                        confidence_tier: hylla_model::ConfidenceTier::Extracted,
                        veracity: None,
                        span: None,
                        version: SnapshotWindow::open(Snapshot::new(1)),
                    }],
                })
                .await
                .expect("apply");

            let view = graph_view(storage.as_ref(), &scope, &[], false, false)
                .await
                .expect("graph_view");

            // Precondition before verdict: a cell whose edge never came back
            // would report `B::None` and read as a pass.
            assert_eq!(view.edge_total, 1, "{cell}: the one edge must be returned");

            let counted = (
                view.excluded.edges_dangling_filtered,
                view.excluded.edges_dangling_unresolved,
            );
            // The match is exhaustive over PAIRS, so double-counting one edge
            // into both buckets is a panic rather than a silent reclassify.
            let got = match counted {
                (0, 0) => B::None,
                (1, 0) => B::Filtered,
                (0, 1) => B::Unresolved,
                other => panic!("{cell}: one edge produced counts {other:?}"),
            };
            assert_eq!(got, expected, "{cell}");
        }
    }

    #[tokio::test]
    async fn graph_view_marks_a_node_with_a_contains_edge_as_having_children() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let parent = node(&artifact, "file.rs", "file.Source", "file.rs");
        let child = node(&artifact, "file.rs#fn", "code.function_item", "fn");
        let contains = hylla_model::Edge {
            from: parent.core.id.clone(),
            to: child.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::Contains,
            relation_kind: None,
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent.clone(), child.clone()],
                edges: vec![contains],
            })
            .await
            .expect("apply");

        let view = graph_view(storage.as_ref(), &scope, &[], false, false)
            .await
            .expect("graph_view");

        let parent_view = view
            .nodes
            .iter()
            .find(|n| n.id == parent.core.id)
            .expect("parent present");
        assert!(parent_view.has_children);
        let child_view = view
            .nodes
            .iter()
            .find(|n| n.id == child.core.id)
            .expect("child present");
        assert!(!child_view.has_children);
    }

    /// A scratch folder for one test's database file, removed when the test
    /// ends, pass or fail.
    struct ScratchDir(std::path::PathBuf);

    impl ScratchDir {
        fn new(test: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("{test}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).expect("scratch folder");
            Self(dir)
        }
    }

    impl Drop for ScratchDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A whole-scope drawing reads only the columns it draws. Every node row
    /// of the scope is broken in its locator and the contains edge in its
    /// confidence tier, columns the narrow reads never take: the full row
    /// reads refuse them, so a drawing that fell back to either full read
    /// would fail here. The concept-group overlay reads its concept row in
    /// full, and only that row.
    #[tokio::test]
    async fn graph_view_reads_only_the_columns_it_draws() {
        let scratch = ScratchDir::new("graph-view-reads-only-the-columns-it-draws");
        let path = scratch.0.join("graph.db");
        let sqlite = SqliteStorage::open_local(&path).await.expect("open");
        Storage::ensure_schema(&sqlite)
            .await
            .expect("ensure_schema");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let parent = node(&artifact, "file.rs", "file.Source", "file.rs");
        let child = node(&artifact, "file.rs#fn", "code.Function", "fn");
        let anchor = node(&artifact, "anchor-1", "registry.SlotAnchor", "a");
        let mut concept = node(
            &hylla_concept::handlers::corpus_concept_namespace(),
            "binary-search",
            "concept.Concept",
            "binary-search",
        );
        concept.core.scope = Scope::Corpus;
        concept.core.content = Some("what every binary search has in common".into());
        let contains = edge(
            &scope,
            &parent,
            &child,
            hylla_model::EdgeFamily::Contains,
            None,
            1,
        );
        let expresses = edge(
            &scope,
            &child,
            &concept,
            hylla_model::EdgeFamily::DependsOn,
            Some("expresses"),
            1,
        );
        sqlite
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("concept apply");
        sqlite
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![parent, child.clone(), anchor],
                edges: vec![contains, expresses],
            })
            .await
            .expect("apply");

        assert_eq!(
            hylla_test_support::sqlite_fault::damage_with(
                &path,
                "UPDATE nodes SET locator_json = '{' WHERE kind != 'concept.Concept'",
            ),
            3,
            "every node row of the scope is broken"
        );
        assert_eq!(
            hylla_test_support::sqlite_fault::damage_with(
                &path,
                "UPDATE edges SET confidence_tier = 'NOT_A_TIER' WHERE edge_family = 'contains'",
            ),
            1,
            "the contains edge is broken"
        );
        {
            use futures::TryStreamExt;
            let rows: Result<Vec<Node>, _> = Storage::nodes(
                &sqlite,
                NodeQuery {
                    scope: Some(scope.clone()),
                    ..Default::default()
                },
            )
            .try_collect()
            .await;
            assert!(rows.is_err(), "the full node read must refuse: {rows:?}");
            let edges: Result<Vec<hylla_model::Edge>, _> = Storage::edges(
                &sqlite,
                EdgeQuery {
                    scope: Some(scope.clone()),
                    ..Default::default()
                },
            )
            .try_collect()
            .await;
            assert!(edges.is_err(), "the full edge read must refuse: {edges:?}");
        }

        for include_concept_groups in [false, true] {
            let before = sqlite.reader_payload_row_count();
            let view = graph_view(&sqlite, &scope, &[], false, include_concept_groups)
                .await
                .expect("graph_view reads no broken column");
            assert_eq!(view.node_total, 2);
            assert_eq!(view.edge_total, 2);
            let concept_rows = if include_concept_groups {
                assert_eq!(view.concept_groups.len(), 1, "the overlay is real");
                assert_eq!(view.concept_groups[0].concept_id, concept.core.id);
                assert_eq!(view.concept_groups[0].members, vec![child.core.id.clone()]);
                1
            } else {
                assert!(view.concept_groups.is_empty());
                0
            };
            assert_eq!(
                sqlite.reader_payload_row_count() - before,
                concept_rows,
                "graph_view read payload rows beyond the concept row (concept groups: {include_concept_groups})"
            );
        }
    }

    fn edge(
        scope: &Scope,
        from: &Node,
        to: &Node,
        edge_family: hylla_model::EdgeFamily,
        relation_kind: Option<&str>,
        band: i64,
    ) -> hylla_model::Edge {
        hylla_model::Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family,
            relation_kind: relation_kind.map(Into::into),
            scope: scope.clone(),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 1.0,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(band).unwrap()),
        }
    }

    fn at_band(mut node: Node, band: i64) -> Node {
        node.version = SnapshotWindow::open(Snapshot::committed(band).unwrap());
        node
    }

    fn summary() -> hylla_model::Enrichment {
        hylla_model::Enrichment {
            algo_provenance: "summarize@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "a summary".to_string(),
        }
    }

    /// The parity oracle: the view computed from the full node and edge rows.
    async fn full_row_view(
        storage: &dyn Storage,
        scope: &Scope,
        kinds: &[String],
        include_packages: bool,
        include_concept_groups: bool,
    ) -> GraphView {
        use futures::TryStreamExt;
        let rows: Vec<Node> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("drain nodes");
        let edges: Vec<hylla_model::Edge> = storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("drain edges");
        let mut excluded = GraphExclusions::default();
        let mut filtered_ids = std::collections::HashSet::new();
        let mut left_out_ids = std::collections::HashSet::new();
        let mut nodes = Vec::new();
        for node in rows {
            if left_out_by_default(node.core.kind.as_str(), kinds, include_packages) {
                excluded.nodes += 1;
                *excluded
                    .nodes_by_kind
                    .entry(node.core.kind.to_string())
                    .or_insert(0) += 1;
                left_out_ids.insert(node.core.id);
            } else if passes_decl_level_filter(node.core.kind.as_str(), kinds) {
                nodes.push(node);
            } else {
                excluded.nodes += 1;
                *excluded
                    .nodes_by_kind
                    .entry(node.core.kind.to_string())
                    .or_insert(0) += 1;
                filtered_ids.insert(node.core.id);
            }
        }
        let edges: Vec<hylla_model::Edge> = edges
            .into_iter()
            .filter(|edge| {
                let left_out = left_out_ids.contains(&edge.from) || left_out_ids.contains(&edge.to);
                if left_out {
                    excluded.edges_left_out += 1;
                }
                !left_out
            })
            .collect();
        let has_children_from: std::collections::HashSet<&NodeId> = edges
            .iter()
            .filter(|e| e.edge_family == EdgeFamily::Contains)
            .map(|e| &e.from)
            .collect();
        let drawn: std::collections::HashSet<&NodeId> = nodes.iter().map(|n| &n.core.id).collect();
        for edge in &edges {
            let mut filtered = false;
            let mut unresolved = false;
            for endpoint in [&edge.from, &edge.to] {
                if drawn.contains(endpoint) {
                    continue;
                }
                if filtered_ids.contains(endpoint) {
                    filtered = true;
                } else {
                    unresolved = true;
                }
            }
            if unresolved {
                excluded.edges_dangling_unresolved += 1;
            } else if filtered {
                excluded.edges_dangling_filtered += 1;
            }
        }
        let graph_nodes = nodes
            .iter()
            .map(|node| GraphNode {
                has_children: has_children_from.contains(&node.core.id),
                enriched: node.enrichment.is_some(),
                id: node.core.id.clone(),
                name: node.core.name.to_string(),
                kind: node.core.kind.to_string(),
            })
            .collect();
        let graph_edges = edges
            .iter()
            .map(|edge| GraphViewEdge {
                from: edge.from.clone(),
                to: edge.to.clone(),
                edge_family: edge.edge_family,
                relation_kind: edge.relation_kind.as_ref().map(ToString::to_string),
            })
            .collect();
        let concept_groups = if include_concept_groups {
            get_concept_group(storage).await.expect("concept groups")
        } else {
            Vec::new()
        };
        GraphView {
            node_total: nodes.len() as u64,
            edge_total: edges.len() as u64,
            nodes: graph_nodes,
            edges: graph_edges,
            truncated: false,
            excluded,
            concept_groups,
        }
    }

    /// The narrow reads give the view the full rows give, field for field and
    /// in the same order, on a fixture with several kinds, excluded kinds,
    /// rows closed by a later band, two artifacts, two branches, dangling
    /// edges of both causes, and a concept group with members in two artifacts.
    #[tokio::test]
    async fn graph_view_equals_the_view_the_full_rows_give() {
        use hylla_model::EdgeFamily as F;
        let sqlite = SqliteStorage::open_in_memory().await.expect("open");
        Storage::ensure_schema(&sqlite)
            .await
            .expect("ensure_schema");
        let a_main = artifact();
        let a_dev = ArtifactRef::new("github.com/hylla-io/fe-api-fixture", "dev").unwrap();
        let b_main = ArtifactRef::new("github.com/hylla-io/graph-other", "main").unwrap();
        let scope_a = Scope::Artifact(a_main.clone());
        let scope_dev = Scope::Artifact(a_dev.clone());
        let scope_b = Scope::Artifact(b_main.clone());

        let file = at_band(node(&a_main, "lib.rs", "file.Source", "lib.rs"), 1);
        let f1 = at_band(node(&a_main, "lib.rs#f1", "code.Function", "f1"), 1);
        let mut f2 = at_band(node(&a_main, "lib.rs#f2", "code.Function", "f2"), 1);
        f2.enrichment = Some(summary());
        f2.core.content = Some("fn f2() {}".into());
        let anchor = at_band(node(&a_main, "anchor-1", "registry.SlotAnchor", "f1"), 1);
        let import = at_band(node(&a_main, "import-1", "code.ImportTarget", "serde"), 1);
        let ghost = node(&a_main, "ghost", "code.Function", "ghost");
        let other = at_band(node(&b_main, "other.md", "doc.Section", "other"), 1);
        let calls = edge(&scope_a, &f1, &f2, F::DependsOn, Some("calls"), 1);
        sqlite
            .apply(ChangeSet {
                scope: scope_a.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    file.clone(),
                    f1.clone(),
                    f2.clone(),
                    anchor.clone(),
                    import.clone(),
                ],
                edges: vec![
                    edge(&scope_a, &file, &f1, F::Contains, None, 1),
                    edge(&scope_a, &file, &f2, F::Contains, None, 1),
                    calls.clone(),
                    edge(&scope_a, &f1, &import, F::DependsOn, Some("imports"), 1),
                    edge(&scope_a, &anchor, &f2, F::DependsOn, Some("references"), 1),
                    edge(&scope_a, &f2, &ghost, F::DependsOn, Some("calls"), 1),
                    edge(&scope_a, &f1, &other, F::DependsOn, Some("cites"), 1),
                    edge(&scope_a, &import, &ghost, F::DependsOn, Some("imports"), 1),
                ],
            })
            .await
            .expect("apply a/main band 1");

        // Band 2 revises f1 and `calls` and adds a kind: their band-1 rows
        // close, and the view must show only the open ones.
        let mut f1_v2 = at_band(f1.clone(), 2);
        f1_v2.enrichment = Some(summary());
        f1_v2.core.name = "f1_renamed".into();
        let t1 = at_band(node(&a_main, "lib.rs#T1", "code.Type", "T1"), 2);
        let mut calls_v2 = calls;
        calls_v2.confidence_tier = hylla_model::ConfidenceTier::Ambiguous;
        calls_v2.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        sqlite
            .apply(ChangeSet {
                scope: scope_a.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![f1_v2, t1.clone()],
                edges: vec![
                    calls_v2,
                    edge(&scope_a, &file, &t1, F::Contains, None, 2),
                    edge(&scope_a, &t1, &f2, F::DefinesValueOf, None, 2),
                ],
            })
            .await
            .expect("apply a/main band 2");

        let d1 = at_band(node(&a_dev, "lib.rs#f1", "code.Function", "f1"), 1);
        let d_anchor = at_band(node(&a_dev, "anchor-1", "registry.SlotAnchor", "f1"), 1);
        sqlite
            .apply(ChangeSet {
                scope: scope_dev.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![d1.clone(), d_anchor.clone()],
                edges: vec![edge(
                    &scope_dev,
                    &d_anchor,
                    &d1,
                    F::DependsOn,
                    Some("references"),
                    1,
                )],
            })
            .await
            .expect("apply a/dev");

        let mut concept = at_band(
            node(
                &hylla_concept::handlers::corpus_concept_namespace(),
                "graph-reads",
                "concept.Concept",
                "graph-reads",
            ),
            1,
        );
        concept.core.scope = Scope::Corpus;
        concept.core.content = Some("what every node reading the graph has in common".into());
        sqlite
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply concept");
        sqlite
            .apply(ChangeSet {
                scope: scope_b.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![other.clone()],
                edges: vec![edge(
                    &scope_b,
                    &other,
                    &concept,
                    F::DependsOn,
                    Some("expresses"),
                    1,
                )],
            })
            .await
            .expect("apply b/main");
        sqlite
            .apply(ChangeSet {
                scope: scope_a.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![edge(
                    &scope_a,
                    &f2,
                    &concept,
                    F::DependsOn,
                    Some("expresses"),
                    2,
                )],
            })
            .await
            .expect("apply a/main expresses");

        // The fixture holds what each comparison must see, so an empty view
        // on both sides cannot pass for parity.
        let head = full_row_view(&sqlite, &scope_a, &[], false, true).await;
        assert_eq!(head.node_total, 4, "file, f1, f2 and T1 are drawn");
        assert_eq!(head.excluded.nodes, 2);
        assert!(head.excluded.edges_dangling_filtered > 0);
        assert!(head.excluded.edges_dangling_unresolved > 0);
        assert_eq!(head.concept_groups.len(), 1);
        assert_eq!(head.concept_groups[0].members.len(), 2);

        let explicit = [
            "code.Function".to_string(),
            "registry.SlotAnchor".to_string(),
        ];
        for scope in [&scope_a, &scope_dev, &scope_b] {
            for kinds in [&[][..], &explicit[..]] {
                for (include_packages, include_concept_groups) in
                    [(false, false), (false, true), (true, false), (true, true)]
                {
                    let case = format!(
                        "{scope:?} kinds {kinds:?} packages {include_packages} concepts {include_concept_groups}"
                    );
                    let lean = graph_view(
                        &sqlite,
                        scope,
                        kinds,
                        include_packages,
                        include_concept_groups,
                    )
                    .await
                    .expect("graph_view");
                    let full = full_row_view(
                        &sqlite,
                        scope,
                        kinds,
                        include_packages,
                        include_concept_groups,
                    )
                    .await;
                    assert_eq!(
                        serde_json::to_value(&lean).expect("lean view serializes"),
                        serde_json::to_value(&full).expect("full view serializes"),
                        "{case}"
                    );
                }
            }
        }
    }

    /// The background kinds (package and lock file nodes) stay out of the
    /// default view with every edge that touches one, and are counted where
    /// they are left out; the flag brings them back, and a caller that names
    /// the kind gets it. Each case also equals the view the full rows give.
    #[tokio::test]
    async fn graph_view_leaves_packages_and_lock_files_out_by_default() {
        use hylla_model::EdgeFamily as F;
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let main_fn = at_band(node(&artifact, "main.rs#main", "code.Function", "main"), 1);
        let lock = at_band(
            node(
                &artifact,
                "Cargo.lock",
                "build.Lockfile.cargo",
                "Cargo.lock",
            ),
            1,
        );
        let serde = at_band(
            node(&artifact, "pkg/serde", "deps.Package.cargo", "serde"),
            1,
        );
        let derive = at_band(
            node(
                &artifact,
                "pkg/serde_derive",
                "deps.Package.cargo",
                "serde_derive",
            ),
            1,
        );
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![main_fn.clone(), lock.clone(), serde.clone(), derive.clone()],
                edges: vec![
                    edge(&scope, &main_fn, &serde, F::DependsOn, Some("imports"), 1),
                    edge(&scope, &lock, &serde, F::Contains, None, 1),
                    edge(&scope, &serde, &derive, F::DependsOn, Some("requires"), 1),
                ],
            })
            .await
            .expect("apply");

        let named = vec![
            "code.Function".to_string(),
            "deps.Package.cargo".to_string(),
        ];
        // (case, kinds, include_packages, [node_total, edge_total, excluded
        // nodes, edges left out, edges dangling filtered])
        let cases: [(&str, &[String], bool, [u64; 5]); 3] = [
            ("default", &[], false, [1, 0, 3, 3, 0]),
            ("packages asked for", &[], true, [4, 3, 0, 0, 0]),
            ("package kind named", &named, false, [3, 3, 1, 0, 1]),
        ];
        for (case, kinds, include_packages, counts) in cases {
            let [nodes, edges, excluded, left_out, dangling] = counts;
            let view = graph_view(storage.as_ref(), &scope, kinds, include_packages, false)
                .await
                .expect("graph_view");
            assert_eq!(view.node_total, nodes, "{case}: node_total");
            assert_eq!(view.nodes.len() as u64, nodes, "{case}: nodes");
            assert_eq!(view.edge_total, edges, "{case}: edge_total");
            assert_eq!(view.edges.len() as u64, edges, "{case}: edges");
            assert_eq!(view.excluded.nodes, excluded, "{case}: excluded nodes");
            assert_eq!(
                view.excluded.edges_left_out, left_out,
                "{case}: edges left out"
            );
            assert_eq!(
                view.excluded.edges_dangling_filtered, dangling,
                "{case}: dangling filtered"
            );
            assert_eq!(
                view.excluded.edges_dangling_unresolved, 0,
                "{case}: unresolved"
            );
            let full =
                full_row_view(storage.as_ref(), &scope, kinds, include_packages, false).await;
            assert_eq!(
                serde_json::to_value(&view).expect("view serializes"),
                serde_json::to_value(&full).expect("full view serializes"),
                "{case}: parity"
            );
        }

        let default = graph_view(storage.as_ref(), &scope, &[], false, false)
            .await
            .expect("graph_view");
        assert_eq!(default.nodes[0].id, main_fn.core.id);
        assert_eq!(
            default.excluded.nodes_by_kind,
            std::collections::BTreeMap::from([
                ("build.Lockfile.cargo".to_string(), 1),
                ("deps.Package.cargo".to_string(), 2),
            ]),
            "the left-out nodes are counted by kind"
        );
    }

    #[test]
    fn only_the_default_view_without_the_flag_leaves_lock_graph_kinds_out() {
        let named = vec!["deps.Package.cargo".to_string()];
        let cases: [(&str, &[String], bool, bool); 6] = [
            ("deps.Package.npm", &[], false, true),
            ("build.Lockfile.cargo", &[], false, true),
            ("code.Function", &[], false, false),
            ("deps.Package.npm", &[], true, false),
            ("deps.Package.cargo", &named, false, false),
            ("build.Lockfile.cargo", &named, false, false),
        ];
        for (kind, allow, include_packages, expected) in cases {
            assert_eq!(
                left_out_by_default(kind, allow, include_packages),
                expected,
                "{kind} allow {allow:?} packages {include_packages}"
            );
        }
    }
}
