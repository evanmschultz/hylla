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
//! existence check is a full scope scan (`hylla-skill`'s `node_exists_at`, and
//! its production impl in `hylla-mcp/src/tools/skill.rs`). One drain per call
//! keeps a group of N members at one scan instead of N.
//!
//! TWO reads, ONE predicate: membership drains `Storage::node_ids` and labels
//! drain `Storage::nodes`, because a consumer that only tests presence must not
//! pay for payload it discards. They cannot disagree — the storage port holds
//! the id read to the row read's own rows (`storage_contract_suite`), so the
//! definition of present-at-pin stays single-sourced in SQL either way.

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
/// (`hylla-storage-sqlite/src/reads.rs`), which excludes the scaled in-flight
/// overlay (`version_start >= SCALE` off a boundary) while deliberately KEEPING
/// legacy band-0 raw committed content (`version_start` below `SCALE`) — a
/// Rust-side band test cannot express that, because `Snapshot`'s modulo reports
/// such a raw row as in-flight. A WORKING `At` pin resolves that session's own
/// overlay as a plain half-open window. Every inequality comparator excludes the
/// working band via `push_committed_only`. HEAD (`None`) is open windows only.
///
/// `scope: None` spans every scope; the stream is drained to completion (SPEC
/// §1.1.22 NO SILENT CAPS).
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
    /// overlay. A legacy band-0 RAW row (`version_start` below `SCALE`) reads
    /// as in-flight by the modulo yet is committed content storage deliberately
    /// KEEPS at a committed pin — the arm a Rust-side band predicate gets wrong.
    #[tokio::test]
    async fn a_working_row_is_present_at_a_working_pin_absent_at_a_committed_pin_and_a_legacy_raw_row_is_kept()
     {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::new(7)),
            enrichment: None,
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
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::working(1, 1).unwrap()),
            enrichment: None,
        };

        storage
            .apply(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![legacy.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("legacy apply");
        storage
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen {
                position: hylla_test_support::fixtures::fixture_position(),
                node: wip.clone(),
            })])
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
}
