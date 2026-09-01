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
/// A committed pin (`Some`) drops working-band rows: another GDD session's
/// in-flight window straddles the pin and must never count as present there.
/// HEAD (`None`) counts them — the rule `get_node` and `hylla-skill`'s
/// `node_exists_at` already apply.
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
    let skip_working = at.is_some();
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
