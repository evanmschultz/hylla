//! Endpoint validity for the analytics projections: the ONE node read this
//! module answers "is this edge endpoint actually present at the pin?" with.
//!
//! Storage retires nodes and edges independently — an `apply` may close a node
//! window while an incident edge stays open, and a batch may mint an edge onto
//! an endpoint that never existed — so endpoint existence is READ-SIDE-DEFENDED
//! (`hylla-storage-sqlite/src/apply.rs`, `close_incident_edges`). Every
//! consumer here that turns an edge into a node id owes that defence.
//!
//! A SET, not a point read: `NodeQuery` carries no id filter, so every per-id
//! existence check through it is a full scope scan (`hylla-skill`'s
//! `node_exists_at`, and its production impl in `hylla-mcp/src/tools/skill.rs`).
//! One drain per call keeps a group of N members at one scan instead of N. A
//! consumer that knows the few ids it must judge, as a bounded walk does, asks
//! for those alone through [`open_node_labels_by_ids`], which reads only the
//! named rows.
//!
//! TWO reads, ONE predicate: membership drains `Storage::node_ids` and labels
//! drain `Storage::nodes`, because a consumer that only tests presence must not
//! pay for payload it discards. They cannot disagree — the storage port holds
//! the id read to the row read's own rows (`storage_contract_suite`), so the
//! definition of present-at-pin stays single-sourced in SQL either way.
//!
//! A caller that already HOLDS the pin's node rows, because it drew them,
//! judges an edge against those rows with [`judge_endpoints`] instead: a
//! second drain of the same scope at the same pin would read every id again
//! to learn what the caller already knows.

use std::collections::{HashMap, HashSet};

use futures::StreamExt;
use hylla_model::{NodeId, NodeQuery, Scope, SnapshotPredicate};
use hylla_storage::Storage;

use crate::SearchError;

/// What a present node CALLS ITSELF — carried alongside membership because a
/// consumer that ranks or renders an endpoint needs the row's own name and
/// kind, and re-reading them would be a second scan of the same scope.
pub(crate) struct NodeLabel {
    /// Display name, read from the node's own open row.
    pub name: String,
    /// Structural kind, read from the node's own open row.
    pub kind: String,
    /// Durable external-fact weight, read from the node's own open row, so a
    /// consumer that ranks what it walked needs no second fetch. A stored value
    /// outside `[0, 1]` is refused at the write boundary; one that reaches here
    /// anyway reads as unasserted rather than breaking the rank blend's range.
    pub veracity: Option<hylla_model::Veracity>,
}

/// THE LABEL drain — one scan of the scope for a consumer that must SHOW what
/// survived, so a rank-and-render pass never reads a scope twice.
///
/// Presence is decided by the node stream alone, so an endpoint retired by a
/// write route that does not exist yet is excluded with no change here; no
/// caller may substitute an id, kind or route enumeration.
///
/// STORAGE OWNS THE BAND RULE — this holds no predicate of its own, so there is
/// one definition of "working" rather than a Rust copy that can drift from it. A
/// COMMITTED `At` pin routes through `push_exclude_working_band`
/// (`hylla-storage-sqlite/src/window.rs`), which excludes the scaled in-flight
/// overlay (`snapshot_start >= SCALE` off a boundary) while deliberately KEEPING
/// legacy band-0 raw committed content (`snapshot_start` below `SCALE`) — a
/// Rust-side band test cannot express that, because `Snapshot`'s modulo reports
/// such a raw row as in-flight. A WORKING `At` pin resolves that session's own
/// overlay as a plain half-open window. Every inequality comparator excludes the
/// working band via `push_committed_only`. HEAD (`None`) is open windows only.
///
/// `scope: None` spans every scope; the stream is drained to completion (NO
/// SILENT CAPS).
async fn drain_open_nodes(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: Option<SnapshotPredicate>,
) -> Result<HashMap<NodeId, NodeLabel>, SearchError> {
    let mut nodes = storage.nodes(NodeQuery {
        scope,
        snapshot: at,
        ..Default::default()
    });

    let mut present = HashMap::new();
    while let Some(node) = nodes.next().await {
        let node = node?;
        present.insert(
            node.core.id,
            NodeLabel {
                name: node.core.name.to_string(),
                kind: node.core.kind.to_string(),
                veracity: node
                    .core
                    .veracity
                    .and_then(|v| hylla_model::Veracity::new(v).ok()),
            },
        );
    }
    Ok(present)
}

/// Every node id PRESENT at `at` within `scope` — the set an endpoint filter
/// tests membership against.
///
/// Reads the id stream, not the row stream: a membership set holds ids alone,
/// so hydrating a whole scope's content and enrichment to drop them is memory
/// a bounded traversal cannot afford. Presence is decided by the same storage
/// predicate the row read uses — see [`drain_open_nodes`] for what that
/// predicate is, and the storage contract suite for what holds the two reads
/// to one answer.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the node id stream.
pub(crate) async fn open_node_ids(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: Option<SnapshotPredicate>,
) -> Result<HashSet<NodeId>, SearchError> {
    let mut ids = storage.node_ids(NodeQuery {
        scope,
        snapshot: at,
        ..Default::default()
    });

    let mut present = HashSet::new();
    while let Some(id) = ids.next().await {
        present.insert(id?);
    }
    Ok(present)
}

/// Every node PRESENT at `at` within `scope`, with its label — the same
/// membership [`open_node_ids`] answers, for a consumer that must also SHOW
/// what survived.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the node stream.
pub(crate) async fn open_node_labels(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: Option<SnapshotPredicate>,
) -> Result<HashMap<NodeId, NodeLabel>, SearchError> {
    drain_open_nodes(storage, scope, at).await
}

/// The ids of `ids` PRESENT at `at` within `scope`, with their labels: the
/// answer [`open_node_labels`] gives for those ids, read from their own rows
/// only, so a walk over a few nodes of a large scope pays for those few.
///
/// Presence is storage's own rule, the one [`Storage::nodes`] applies; an id
/// with no row at the pin is absent from the map.
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the label stream,
/// including an adapter that cannot read labels by id.
pub(crate) async fn open_node_labels_by_ids(
    storage: &dyn Storage,
    scope: &Scope,
    ids: &[NodeId],
    at: Option<SnapshotPredicate>,
) -> Result<HashMap<NodeId, NodeLabel>, SearchError> {
    let mut rows = storage.node_labels_by_ids(scope, ids, at);
    let mut present = HashMap::with_capacity(ids.len());
    while let Some(row) = rows.next().await {
        let row = row?;
        present.insert(
            row.id,
            NodeLabel {
                name: row.name,
                kind: row.kind,
                veracity: row
                    .veracity
                    .and_then(|v| hylla_model::Veracity::new(v).ok()),
            },
        );
    }
    Ok(present)
}

/// Why an edge cannot be drawn: an endpoint is missing from the drawn rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EndpointGap {
    /// Every missing endpoint is a row the caller read and chose not to draw,
    /// so widening the caller's filter would bring the edge back.
    Filtered,
    /// At least one endpoint is no row the caller read at the pin: outside the
    /// scope, on a closed window, or an id no node carries.
    Unresolved,
}

/// Judges an edge's two endpoints against node rows the caller already read at
/// the edge read's own pin, with no storage read.
///
/// `drawn` holds the ids the caller shows; `filtered` the ids it read and
/// dropped. `None` means both endpoints are drawn. An endpoint in neither set
/// is never treated as present, which is the defence this module owes.
///
/// Unresolved wins over filtered: it is the cause widening a filter cannot fix,
/// so naming the filtered cause would promise an edge that would not come back.
pub(crate) fn judge_endpoints(
    from: &NodeId,
    to: &NodeId,
    drawn: &HashSet<&NodeId>,
    filtered: &HashSet<NodeId>,
) -> Option<EndpointGap> {
    let mut gap = None;
    for endpoint in [from, to] {
        if drawn.contains(endpoint) {
            continue;
        }
        if !filtered.contains(endpoint) {
            return Some(EndpointGap::Unresolved);
        }
        gap = Some(EndpointGap::Filtered);
    }
    gap
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage::{WorkingOpen, WorkingSetOp};
    use hylla_storage_sqlite::SqliteStorage;

    use super::*;

    /// The helper answers exactly what the node read answers, on all three
    /// bands that differ. A WORKING `At` pin resolves the in-flight overlay, so
    /// dropping it would call an endpoint `get_node` returns at that pin
    /// absent. A COMMITTED pin is another caller's question and never sees that
    /// overlay. A legacy band-0 RAW row (`snapshot_start` below `SCALE`) reads
    /// as in-flight by the modulo yet is committed content storage deliberately
    /// KEEPS at a committed pin — the arm a Rust-side band predicate gets wrong.
    #[tokio::test]
    async fn a_working_row_is_present_at_a_working_pin_absent_at_a_committed_pin_and_a_legacy_raw_row_is_kept()
     {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");

        let artifact = ArtifactRef::new("github.com/hylla-io/endpoint-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let legacy = Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment("legacy.rs").build(),
                scope: scope.clone(),
                kind: "code.Function".into(),
                name: "legacy.rs".into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(7)),
            enrichment: None,
            position: None,
        };
        let wip = Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment("wip.rs").build(),
                scope: scope.clone(),
                kind: "code.Function".into(),
                name: "wip.rs".into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::working(1, 1).unwrap()),
            enrichment: None,
            position: None,
        };

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![legacy.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("legacy apply");
        storage
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen { node: wip.clone() })])
            .await
            .expect("working open");

        let at_working = open_node_ids(
            &storage,
            Some(scope.clone()),
            Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
        )
        .await
        .expect("working pin");
        assert!(
            at_working.contains(&wip.core.id),
            "a working pin resolves its own in-flight overlay, as get_node does"
        );

        let committed_pin = SnapshotPredicate::at(Snapshot::committed(2).unwrap());
        let at_committed = open_node_ids(&storage, Some(scope.clone()), Some(committed_pin))
            .await
            .expect("committed pin");
        assert!(
            !at_committed.contains(&wip.core.id),
            "a committed pin never counts another session's working row"
        );

        let mut stream = storage.nodes(NodeQuery {
            scope: Some(scope),
            snapshot: Some(committed_pin),
            ..Default::default()
        });
        let mut from_storage = HashSet::new();
        while let Some(node) = stream.next().await {
            from_storage.insert(node.expect("node row").core.id);
        }
        assert!(
            from_storage.contains(&legacy.core.id),
            "storage keeps legacy band-0 raw committed content at a committed pin"
        );
        assert_eq!(
            at_committed, from_storage,
            "the helper is the storage node read; the band rule lives in SQL alone"
        );
    }

    /// Each endpoint case, in both positions: an endpoint in neither set is
    /// reported unresolved and never counted drawn, and unresolved wins over a
    /// filtered endpoint on the same edge.
    #[test]
    fn judge_endpoints_reports_an_endpoint_outside_the_held_rows() {
        let artifact = ArtifactRef::new("github.com/hylla-io/endpoint-fixture", "main").unwrap();
        let id = |s: &str| NodeIdBuilder::new(&artifact).segment(s).build();
        let (shown, dropped, gone) = (id("shown"), id("dropped"), id("gone"));
        let drawn: HashSet<&NodeId> = [&shown].into_iter().collect();
        let filtered: HashSet<NodeId> = [dropped.clone()].into_iter().collect();

        let cases = [
            (&shown, &shown, None),
            (&shown, &dropped, Some(EndpointGap::Filtered)),
            (&dropped, &shown, Some(EndpointGap::Filtered)),
            (&dropped, &dropped, Some(EndpointGap::Filtered)),
            (&shown, &gone, Some(EndpointGap::Unresolved)),
            (&gone, &shown, Some(EndpointGap::Unresolved)),
            (&dropped, &gone, Some(EndpointGap::Unresolved)),
            (&gone, &dropped, Some(EndpointGap::Unresolved)),
            (&gone, &gone, Some(EndpointGap::Unresolved)),
        ];
        for (from, to, want) in cases {
            assert_eq!(
                judge_endpoints(from, to, &drawn, &filtered),
                want,
                "{from:?} -> {to:?}"
            );
        }
    }
}
