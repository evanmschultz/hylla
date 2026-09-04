//! Endpoint validity for the analytics projections: the ONE node read this
//! module answers "is this edge endpoint actually present at the pin?" with.
//!
//! Storage retires nodes and edges independently — an `apply` may close a node
//! window while an incident edge stays open, and a batch may mint an edge onto
//! an endpoint that never existed — so endpoint existence is READ-SIDE-DEFENDED
//! (`hylla-storage-libsql/src/apply.rs`, `close_incident_edges`). Every
//! consumer here that turns an edge into a node id owes that defence.
//!
//! A SET, not a point read: `NodeQuery` carries no id filter, so every per-id
//! existence check is a full scope scan (`hylla-skill`'s `node_exists_at`, and
//! its production impl in `hylla-mcp/src/tools/skill.rs`). One drain per call
//! keeps a group of N members at one scan instead of N.

use std::collections::HashSet;

use futures::StreamExt;
use hylla_model::{NodeId, NodeQuery, Scope, SnapshotPredicate};
use hylla_storage::Storage;

use crate::SearchError;

/// Every node id PRESENT at `at` within `scope` — the set an endpoint filter
/// tests membership against.
///
/// Membership is decided by the node stream alone, so an endpoint retired by a
/// write route that does not exist yet is excluded with no change here; no
/// caller may substitute an id, kind or route enumeration.
///
/// The band decides, never the mere presence of a pin. A COMMITTED `At` pin
/// drops working-band rows: another GDD session's in-flight window straddles
/// the pin and must never count as present there. A WORKING `At` pin is that
/// session reading its OWN overlay, so those rows COUNT — the rule `get_node`
/// and `hylla-skill`'s `node_exists_at` already apply. HEAD (`None`) counts
/// them too.
///
/// `scope: None` spans every scope; the stream is drained to completion (SPEC
/// §1.1.22 NO SILENT CAPS).
///
/// # Errors
/// Propagates any [`hylla_storage::StorageError`] from the node stream.
pub(crate) async fn open_node_ids(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: Option<SnapshotPredicate>,
) -> Result<HashSet<NodeId>, SearchError> {
    // Only `At` discriminates. Every inequality comparator already excludes the
    // working band in SQL (`push_committed_only`,
    // `hylla-storage-libsql/src/reads.rs`), and a WORKING `At` pin deliberately
    // resolves the in-flight overlay there as a plain half-open window — so
    // inferring the skip from `at.is_some()` would answer differently from
    // `get_node` on exactly the pin a GDD session supplies.
    let skip_working = matches!(at, Some(SnapshotPredicate::At(v)) if v.is_committed());
    let mut nodes = storage.nodes(NodeQuery {
        scope,
        snapshot: at,
        ..Default::default()
    });

    let mut present = HashSet::new();
    while let Some(node) = nodes.next().await {
        let node = node?;
        if skip_working && node.version.version_start.is_working() {
            continue;
        }
        present.insert(node.core.id);
    }
    Ok(present)
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, Node, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow};
    use hylla_storage::{WorkingOpen, WorkingSetOp};
    use hylla_storage_libsql::LibsqlStorage;

    use super::*;

    /// The band rule, on the only pin that discriminates: a WORKING `At` pin is
    /// a GDD session reading its own overlay — storage resolves the row there,
    /// so an endpoint filter that dropped it would call a node `get_node`
    /// returns at that very pin an absent endpoint. A COMMITTED pin is another
    /// caller's question and never sees the in-flight row.
    #[tokio::test]
    async fn a_working_row_is_present_at_a_working_pin_and_absent_at_a_committed_pin() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");

        let artifact = ArtifactRef::new("github.com/hylla-io/endpoint-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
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
            },
            version: SnapshotWindow::open(Snapshot::working(1, 1).unwrap()),
            enrichment: None,
        };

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

        let at_committed = open_node_ids(
            &storage,
            Some(scope),
            Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap())),
        )
        .await
        .expect("committed pin");
        assert!(
            !at_committed.contains(&wip.core.id),
            "a committed pin never counts another session's working row"
        );
    }
}
