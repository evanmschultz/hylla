//! Rename = versioned bulk transition (SPEC §6.7.7).
//!
//! Node identity is path-based and intentionally NOT stable across a
//! rename: this module closes the OLD identity's version window, opens a
//! NEW node version under the renamed identity (carrying `kind`/`locator`/
//! `enrichment` forward unchanged — a rename does not re-trigger
//! enrichment either), and migrates every edge that touched the old
//! identity to the new one — all as one [`ChangeSet`], so `Storage::apply`
//! lands the whole transition atomically. Every migrated edge is ALSO
//! closed under its old `(from, to, kind)` identity in the same batch:
//! without that explicit close, the old edge row would stay open forever
//! (a storage adapter only auto-closes a PRIOR window sharing the exact
//! same identity, and the migrated edge has a different one) — that is
//! precisely the "no orphaned edges" contract this module exists to keep.

#[cfg(test)]
use hylla_model::EdgeFamily;
use hylla_model::{
    AxisWindows, ChangeSet, Edge, IngestPosition, ModelError, Node, NodeId, Scope, Snapshot,
    SnapshotWindow, TemporalError,
};
use thiserror::Error;

/// Errors building a rename [`ChangeSet`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RenameError {
    /// `next_version` was not strictly forward of the node's (or one of its
    /// edges') current open `version_start` — propagated from
    /// [`SnapshotWindow::close`], the same forward-only guard the storage
    /// `apply()` layer itself enforces.
    #[error(transparent)]
    NonForwardVersion(#[from] ModelError),
    /// Invalid or backward corpus coordinates, including changed git availability.
    #[error(transparent)]
    Temporal(#[from] TemporalError),
}

/// The inputs a rename transition needs: the node's OLD row (still open,
/// HEAD), its new identity, the version the whole transition lands at, and
/// every edge currently touching the old identity — gathered by the caller
/// via a cursor-drained `Storage::edges` read on both endpoints (this
/// module stays storage-agnostic; it only builds the `ChangeSet`, it does
/// not read).
pub struct RenamePlan {
    /// The scope every node/edge in the resulting batch shares.
    pub scope: Scope,
    /// The node's current (open) row, under its old identity.
    pub old: Node,
    /// The new identity to open a fresh version under.
    pub new_id: NodeId,
    /// The version this whole transition lands at — strictly forward of
    /// `old`'s (and every touching edge's) current `version_start`.
    pub next_version: Snapshot,
    /// Corpus coordinates resolved by the caller from publication provenance.
    pub position: IngestPosition,
    /// Authoritative git availability from the caller's resolved scope.
    /// Never infer this from a stored git start: ordinal zero is valid.
    pub scope_has_git: bool,
    /// Every edge whose `from` or `to` is `old.core.id` (both directions;
    /// the caller may pass either endpoint's edges or both).
    pub touching_edges: Vec<Edge>,
}

/// Builds the one atomic [`ChangeSet`] that performs `plan`'s rename: closes
/// the old node identity, opens the new one (enrichment carried forward
/// unchanged), and for every touching edge closes its old endpoint-pair
/// identity while opening the migrated version with the renamed endpoint(s)
/// substituted in.
///
/// # Errors
/// [`RenameError::NonForwardVersion`] if `plan.next_version` is not
/// strictly forward of the old node's, or any touching edge's, current
/// `version_start`.
pub fn rename_changeset(plan: RenamePlan) -> Result<ChangeSet, RenameError> {
    let RenamePlan {
        scope,
        old,
        new_id,
        next_version,
        position,
        scope_has_git,
        touching_edges,
    } = plan;

    let mut close_old_node = old.clone();
    close_old_node.version = old.version.close(next_version)?;
    close_old_node.axes = old.axes.close(position, scope_has_git)?;

    let mut open_new_node = old.clone();
    open_new_node.core.id = new_id.clone();
    open_new_node.version = SnapshotWindow::open(next_version);
    open_new_node.axes = AxisWindows::open(position)?;

    let nodes = vec![close_old_node, open_new_node];

    let mut edges = Vec::with_capacity(touching_edges.len() * 2);
    for edge in touching_edges {
        let mut close_old_edge = edge.clone();
        close_old_edge.version = edge.version.close(next_version)?;
        close_old_edge.axes = edge.axes.close(position, scope_has_git)?;
        edges.push(close_old_edge);

        let mut migrated = edge;
        if migrated.from == old.core.id {
            migrated.from = new_id.clone();
        }
        if migrated.to == old.core.id {
            migrated.to = new_id.clone();
        }
        migrated.version = SnapshotWindow::open(next_version);
        migrated.axes = AxisWindows::open(position)?;
        edges.push(migrated);
    }

    Ok(ChangeSet {
        scope,
        position,
        evict_file_paths: Vec::new(),
        nodes,
        edges,
    })
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, ConfidenceTier, NodeCore, NodeIdBuilder};
    use pretty_assertions::assert_eq;

    use super::*;

    fn position(snapshot: i64) -> IngestPosition {
        IngestPosition {
            release: hylla_model::ReleasePosition {
                scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                value: 17 + snapshot,
                draft: true,
            },
            git: Some(snapshot - 1),
            snapshot: snapshot.try_into().unwrap(),
        }
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn node(segment: &str, version: i64) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(version)),
            axes: AxisWindows::open(position(version)).unwrap(),
            enrichment: None,
        }
    }

    fn edge(from: &NodeId, to: &NodeId, version: i64) -> Edge {
        Edge {
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(version)),
            axes: AxisWindows::open(position(version)).unwrap(),
        }
    }

    #[test]
    fn rename_closes_the_old_node_and_opens_the_new_one() {
        let old = node("old.go/a", 1);
        let new_id = NodeIdBuilder::new(&artifact()).segment("new.go/a").build();

        let cs = rename_changeset(RenamePlan {
            scope: old.core.scope.clone(),
            old: old.clone(),
            new_id: new_id.clone(),
            next_version: Snapshot::new(2),
            position: position(2),
            scope_has_git: true,
            touching_edges: Vec::new(),
        })
        .unwrap();

        assert_eq!(cs.nodes.len(), 2);
        let closed = cs.nodes.iter().find(|n| n.core.id == old.core.id).unwrap();
        assert_eq!(closed.version.version_start, Snapshot::new(1));
        assert_eq!(closed.version.version_end, Some(Snapshot::new(2)));

        let opened = cs.nodes.iter().find(|n| n.core.id == new_id).unwrap();
        assert!(opened.version.is_open());
        assert_eq!(opened.version.version_start, Snapshot::new(2));
        assert_eq!(opened.core.kind, old.core.kind, "kind carries forward");
    }

    #[test]
    fn rename_migrates_every_touching_edge_with_no_orphans() {
        let old = node("old.go/a", 1);
        let other = node("b.go/b", 1);
        let new_id = NodeIdBuilder::new(&artifact()).segment("new.go/a").build();

        // one edge FROM old, one edge TO old.
        let out_edge = edge(&old.core.id, &other.core.id, 1);
        let in_edge = edge(&other.core.id, &old.core.id, 1);

        let cs = rename_changeset(RenamePlan {
            scope: old.core.scope.clone(),
            old: old.clone(),
            new_id: new_id.clone(),
            next_version: Snapshot::new(2),
            position: position(2),
            scope_has_git: true,
            touching_edges: vec![out_edge.clone(), in_edge.clone()],
        })
        .unwrap();

        // Every migrated edge's endpoint is repointed at `new_id`, never
        // left referencing the closed-away `old.core.id`.
        assert_eq!(cs.edges.len(), 4, "2 closes + 2 migrated opens");
        let opened: Vec<&Edge> = cs.edges.iter().filter(|e| e.version.is_open()).collect();
        assert_eq!(opened.len(), 2);
        assert!(
            opened
                .iter()
                .all(|e| e.from != old.core.id && e.to != old.core.id),
            "no open edge still references the renamed-away identity"
        );
        assert!(
            opened
                .iter()
                .any(|e| e.from == new_id && e.to == other.core.id)
        );
        assert!(
            opened
                .iter()
                .any(|e| e.from == other.core.id && e.to == new_id)
        );

        let closed: Vec<&Edge> = cs.edges.iter().filter(|e| !e.version.is_open()).collect();
        assert_eq!(closed.len(), 2);
        assert!(
            closed
                .iter()
                .all(|e| e.version.version_end == Some(Snapshot::new(2)))
        );
    }

    #[test]
    fn rename_axes_cover_gitless_and_ordinal_zero_scopes() {
        for git in [None, Some(0)] {
            let mut old = node("old.go/a", 1);
            let other = node("b.go/b", 1);
            let mut birth = position(1);
            birth.git = git;
            old.axes = AxisWindows::open(birth).unwrap();
            let mut touching = edge(&old.core.id, &other.core.id, 1);
            touching.axes = old.axes;
            let mut publication = position(2);
            publication.git = git;
            let cs = rename_changeset(RenamePlan {
                scope: old.core.scope.clone(),
                old: old.clone(),
                new_id: NodeIdBuilder::new(&artifact()).segment("new.go/a").build(),
                next_version: Snapshot::new(2),
                position: publication,
                scope_has_git: git.is_some(),
                touching_edges: vec![touching],
            })
            .unwrap();
            cs.validate().unwrap();
            let closed = old.axes.close(publication, git.is_some()).unwrap();
            let opened = AxisWindows::open(publication).unwrap();
            assert_eq!(cs.nodes[0].axes, closed);
            assert_eq!(cs.nodes[1].axes, opened);
            assert_eq!(cs.edges[0].axes, closed);
            assert_eq!(cs.edges[1].axes, opened);
        }
    }

    #[test]
    fn rename_propagates_temporal_errors() {
        let old = node("old.go/a", 1);
        let err = rename_changeset(RenamePlan {
            scope: old.core.scope.clone(),
            old,
            new_id: NodeIdBuilder::new(&artifact()).segment("new.go/a").build(),
            next_version: Snapshot::new(2),
            position: position(2),
            scope_has_git: false,
            touching_edges: vec![],
        })
        .unwrap_err();
        assert_eq!(
            err,
            RenameError::Temporal(TemporalError::GitAvailabilityChanged)
        );
    }

    #[test]
    fn non_forward_version_is_a_typed_rejection() {
        let old = node("old.go/a", 5);
        let new_id = NodeIdBuilder::new(&artifact()).segment("new.go/a").build();

        let err = rename_changeset(RenamePlan {
            scope: old.core.scope.clone(),
            old,
            new_id,
            next_version: Snapshot::new(5),
            position: position(5),
            scope_has_git: true,
            touching_edges: Vec::new(),
        })
        .unwrap_err();

        assert_eq!(
            err,
            RenameError::NonForwardVersion(ModelError::NonForwardVersion { start: 5, end: 5 })
        );
    }
}
