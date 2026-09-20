//! Summary carry-over across a re-ingest.
//!
//! A node that depends on nothing that changed KEEPS its summary; a node whose
//! own bytes changed, or any of whose dependencies changed, owes a new one all
//! the way up to the artifact (DL-348 item 3). Without this, every re-ingest
//! re-spends the whole corpus's tokens.
//!
//! "Changed" is the node's [`hylla_model::content_fingerprint`], which already
//! folds in the file hashes, so any edit to a file drifts every node located in
//! it. "Depends on" is [`Edge::is_dependency_ordering`] plus containment: a
//! container's summary accumulates from its children, which is what carries
//! staleness up to the artifact node.

use std::collections::HashMap;

use hylla_model::{Edge, EdgeFamily, Node, NodeId};

/// What the carry-over decided, for the ingest report.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CarryOverReport {
    /// Candidate nodes that kept the previous summary.
    pub summaries_carried: usize,
    /// Candidate nodes the previous ingest had summarised that now owe a new
    /// one.
    pub summaries_invalidated: usize,
}

/// Copies each previous summary onto its candidate node, except where the node
/// or anything it depends on changed.
///
/// `previous` is the open node set at the base snapshot; `nodes` are the
/// candidate's nodes, which ingest builds with no enrichment.
pub fn carry_summaries(
    previous: &HashMap<NodeId, Node>,
    nodes: &mut [Node],
    edges: &[Edge],
) -> CarryOverReport {
    let index: HashMap<&NodeId, usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (&n.core.id, i))
        .collect();

    let mut stale: Vec<bool> = nodes
        .iter()
        .map(|n| match previous.get(&n.core.id) {
            None => true,
            Some(prev) => prev.core.content_fingerprint() != n.core.content_fingerprint(),
        })
        .collect();

    // dependants[i] = the candidate nodes whose summary accumulates node i.
    let mut dependants: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
    for edge in edges {
        let accumulates = edge.edge_family == EdgeFamily::Contains || edge.is_dependency_ordering();
        if !accumulates {
            continue;
        }
        if let (Some(&from), Some(&to)) = (index.get(&edge.from), index.get(&edge.to)) {
            dependants[to].push(from);
        }
    }

    // A cycle (mutual recursion, an SCC of calls) settles because a node is
    // pushed only on the transition to stale.
    let mut frontier: Vec<usize> = stale
        .iter()
        .enumerate()
        .filter_map(|(i, &s)| s.then_some(i))
        .collect();
    while let Some(i) = frontier.pop() {
        for &dependant in &dependants[i] {
            if !stale[dependant] {
                stale[dependant] = true;
                frontier.push(dependant);
            }
        }
    }

    let mut report = CarryOverReport::default();
    for (i, node) in nodes.iter_mut().enumerate() {
        let Some(enrichment) = previous
            .get(&node.core.id)
            .and_then(|prev| prev.enrichment.as_ref())
        else {
            continue;
        };
        if stale[i] {
            report.summaries_invalidated += 1;
        } else {
            node.enrichment = Some(enrichment.clone());
            report.summaries_carried += 1;
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Enrichment, EnrichmentStatus, NodeCore, NodeIdBuilder, Scope,
        Snapshot, SnapshotWindow,
    };

    use super::*;

    const PIN: i64 = 1;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("carryover/fixture", "main").expect("artifact ref")
    }

    fn window() -> SnapshotWindow {
        SnapshotWindow::open(Snapshot::committed(PIN).expect("committed pin"))
    }

    fn id(path: &str) -> NodeId {
        NodeIdBuilder::new(&artifact()).segment(path).build()
    }

    fn node(path: &str, content: &str) -> Node {
        Node {
            core: NodeCore {
                id: id(path),
                scope: Scope::Artifact(artifact()),
                kind: "code.Function".into(),
                name: path.into(),
                locator: None,
                content: Some(content.to_owned()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
            },
            version: window(),
            enrichment: None,
        }
    }

    fn summarized(path: &str, content: &str) -> Node {
        let mut n = node(path, content);
        n.enrichment = Some(Enrichment {
            algo_provenance: "test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 0,
            status: EnrichmentStatus::Enriched,
            summary: format!("summary of {path}"),
        });
        n
    }

    fn edge(from: &str, to: &str, family: EdgeFamily, verb: Option<&str>) -> Edge {
        Edge {
            from: id(from),
            to: id(to),
            edge_family: family,
            relation_kind: verb.map(Into::into),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: window(),
            span: None,
        }
    }

    fn previous_of(nodes: Vec<Node>) -> HashMap<NodeId, Node> {
        nodes.into_iter().map(|n| (n.core.id.clone(), n)).collect()
    }

    fn summary_of(nodes: &[Node], path: &str) -> Option<String> {
        nodes
            .iter()
            .find(|n| n.core.id == id(path))
            .expect("node in candidate")
            .enrichment
            .as_ref()
            .map(|e| e.summary.clone())
    }

    /// `caller` calls `callee`; `unrelated` calls nothing. Only `callee`'s
    /// bytes change.
    fn world() -> (HashMap<NodeId, Node>, Vec<Node>, Vec<Edge>) {
        let previous = previous_of(vec![
            summarized("artifact", ""),
            summarized("callee", "old"),
            summarized("caller", "caller body"),
            summarized("unrelated", "unrelated body"),
        ]);
        let candidate = vec![
            node("artifact", ""),
            node("callee", "new"),
            node("caller", "caller body"),
            node("unrelated", "unrelated body"),
        ];
        let edges = vec![
            edge("artifact", "callee", EdgeFamily::Contains, None),
            edge("artifact", "caller", EdgeFamily::Contains, None),
            edge("artifact", "unrelated", EdgeFamily::Contains, None),
            edge("caller", "callee", EdgeFamily::DependsOn, Some("calls")),
        ];
        (previous, candidate, edges)
    }

    #[test]
    fn a_node_whose_own_bytes_changed_loses_its_summary() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &mut candidate, &edges);
        assert_eq!(summary_of(&candidate, "callee"), None);
    }

    #[test]
    fn a_node_whose_dependency_changed_loses_its_summary() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &mut candidate, &edges);
        assert_eq!(
            summary_of(&candidate, "caller"),
            None,
            "`caller` calls the changed `callee`, so its summary no longer holds"
        );
    }

    #[test]
    fn staleness_reaches_the_artifact_through_containment() {
        let (previous, mut candidate, edges) = world();
        carry_summaries(&previous, &mut candidate, &edges);
        assert_eq!(summary_of(&candidate, "artifact"), None);
    }

    #[test]
    fn an_unrelated_node_keeps_its_summary() {
        let (previous, mut candidate, edges) = world();
        let report = carry_summaries(&previous, &mut candidate, &edges);
        assert_eq!(
            summary_of(&candidate, "unrelated"),
            Some("summary of unrelated".to_owned())
        );
        assert_eq!(
            report,
            CarryOverReport {
                summaries_carried: 1,
                summaries_invalidated: 3,
            }
        );
    }

    /// `cites` shares the family but carries no ordering, so a change on the
    /// cited node must not invalidate the citer.
    #[test]
    fn a_non_ordering_verb_does_not_propagate_staleness() {
        let previous = previous_of(vec![
            summarized("cited", "old"),
            summarized("citer", "citer body"),
        ]);
        let mut candidate = vec![node("cited", "new"), node("citer", "citer body")];
        let edges = vec![edge("citer", "cited", EdgeFamily::DependsOn, Some("cites"))];
        carry_summaries(&previous, &mut candidate, &edges);
        assert_eq!(
            summary_of(&candidate, "citer"),
            Some("summary of citer".to_owned())
        );
    }

    /// Mutual recursion is a cycle in the dependency graph: it must settle,
    /// and both members must go stale when one of them changes.
    #[test]
    fn a_dependency_cycle_settles_and_both_members_go_stale() {
        let previous = previous_of(vec![summarized("ping", "old"), summarized("pong", "pong")]);
        let mut candidate = vec![node("ping", "new"), node("pong", "pong")];
        let edges = vec![
            edge("ping", "pong", EdgeFamily::DependsOn, Some("calls")),
            edge("pong", "ping", EdgeFamily::DependsOn, Some("calls")),
        ];
        carry_summaries(&previous, &mut candidate, &edges);
        assert_eq!(summary_of(&candidate, "ping"), None);
        assert_eq!(summary_of(&candidate, "pong"), None);
    }

    /// A first ingest has no base: nothing to carry, and no panic.
    #[test]
    fn an_empty_previous_carries_nothing() {
        let (_, mut candidate, edges) = world();
        let report = carry_summaries(&HashMap::new(), &mut candidate, &edges);
        assert_eq!(report, CarryOverReport::default());
        assert!(candidate.iter().all(|n| n.enrichment.is_none()));
    }
}
