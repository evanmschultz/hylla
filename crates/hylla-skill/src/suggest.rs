//! `suggest_next` — deterministically turns a [`GraphGroup`]'s boundary
//! edges into next-step candidates.
//!
//! Hylla is a provider, never a verdict-giver (SPEC §1.1.20): a skill
//! result never tells the consuming agent what to do next, it only surfaces
//! *candidates* the agent may choose to pull further. Those candidates are
//! exactly the edges in the group that point at a node the bounded BFS
//! never visited — the traversal boundary [`crate::group::build_graph_group`]
//! already recorded when [`crate::group::GraphGroup::truncated`] is set (or,
//! even without truncation, any edge kind filter left neighbors
//! unexplored).

use std::collections::{BTreeMap, HashSet};

use hylla_model::NodeId;

use crate::group::GraphGroup;

/// One candidate the caller may choose to pull into a follow-up skill —
/// never a ranked/verdict output, just "this edge leads somewhere the
/// bounded walk didn't go."
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedNext {
    /// The node just outside the group's boundary.
    pub node: NodeId,
    /// The kind of the edge that leads to it (the first one encountered, in
    /// deterministic node-id order — see this module's doc for why sort
    /// order, not discovery order, drives determinism here).
    pub via_edge_kind: String,
}

/// Computes the deterministic set of boundary candidates for `group`.
///
/// Determinism is anchored on [`NodeId`]'s `Ord` (a [`BTreeMap`] key), not
/// on `group.edges`' iteration order: two `GraphGroup`s with the same nodes
/// and edges but a different edge-collection order must still produce the
/// same `suggest_next` output, because a consuming agent harness re-running
/// the same skill must see the same suggestions regardless of storage
/// adapter iteration order.
pub fn suggest_next(group: &GraphGroup) -> Vec<SuggestedNext> {
    let visited: HashSet<&NodeId> = group.nodes.iter().collect();
    let mut candidates: BTreeMap<NodeId, String> = BTreeMap::new();

    for edge in &group.edges {
        if !visited.contains(&edge.to) {
            candidates
                .entry(edge.to.clone())
                .or_insert_with(|| edge.label().to_string());
        }
    }

    candidates
        .into_iter()
        .map(|(node, via_edge_kind)| SuggestedNext {
            node,
            via_edge_kind,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, EdgeFamily, NodeIdBuilder, Scope, Snapshot,
        SnapshotWindow,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn node_id(artifact: &ArtifactRef, segment: &str) -> NodeId {
        NodeIdBuilder::new(artifact).segment(segment).build()
    }

    fn edge(from: NodeId, to: NodeId, kind: &str) -> Edge {
        Edge {
            from,
            to,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(kind.into()),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    #[test]
    fn suggests_nodes_reachable_but_outside_the_group() {
        let artifact = artifact();
        let a = node_id(&artifact, "a");
        let b = node_id(&artifact, "b");
        let c = node_id(&artifact, "c");

        let group = GraphGroup {
            nodes: vec![a.clone()],
            edges: vec![
                edge(a.clone(), b.clone(), "imports"),
                edge(a, c.clone(), "calls"),
            ],
            bound: NonZeroU32::new(1).unwrap(),
            truncated: true,
        };

        let suggestions = suggest_next(&group);
        let nodes: Vec<&NodeId> = suggestions.iter().map(|s| &s.node).collect();
        assert_eq!(nodes.len(), 2);
        assert!(nodes.contains(&&b));
        assert!(nodes.contains(&&c));
    }

    #[test]
    fn nodes_already_in_the_group_are_never_suggested() {
        let artifact = artifact();
        let a = node_id(&artifact, "a");
        let b = node_id(&artifact, "b");

        let group = GraphGroup {
            nodes: vec![a.clone(), b.clone()],
            edges: vec![edge(a, b, "imports")],
            bound: NonZeroU32::new(10).unwrap(),
            truncated: false,
        };

        assert!(suggest_next(&group).is_empty());
    }

    #[test]
    fn output_order_is_deterministic_regardless_of_edge_collection_order() {
        let artifact = artifact();
        let a = node_id(&artifact, "a");
        let b = node_id(&artifact, "b");
        let c = node_id(&artifact, "c");

        let forward = GraphGroup {
            nodes: vec![a.clone()],
            edges: vec![
                edge(a.clone(), b.clone(), "imports"),
                edge(a.clone(), c.clone(), "calls"),
            ],
            bound: NonZeroU32::new(1).unwrap(),
            truncated: true,
        };
        let reversed = GraphGroup {
            nodes: vec![a.clone()],
            edges: vec![edge(a.clone(), c, "calls"), edge(a, b, "imports")],
            bound: NonZeroU32::new(1).unwrap(),
            truncated: true,
        };

        assert_eq!(suggest_next(&forward), suggest_next(&reversed));
    }
}
