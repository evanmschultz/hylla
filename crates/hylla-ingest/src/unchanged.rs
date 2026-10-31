//! Leaves the rows a re-ingest would write identically where they are.
//!
//! A row restated with the bytes it already holds would close its open window
//! and open an identical one: no fact changes, yet every row is rewritten and
//! every window churns, so an unchanged tree costs a whole graph's writes. A
//! row that is identical stays open instead, and only what changed is written
//! (DL-547: the work is counted, and an unchanged re-ingest writes none).
//!
//! Eviction is per walked file, so a file is kept or restated WHOLE: kept only
//! when every node under it is identical to its open row with an identical set
//! of outbound edges, and no open node under it is missing from the candidate.
//! Any other file is restated as before, every node and every outbound edge,
//! because the store retires a restated node's outbound edges the batch does
//! not carry. A node under no walked file is kept on the same test alone.
//!
//! Summary freshness does not define structural identity. A retained caller
//! keeps its content vector while the candidate atomically invalidates its
//! summary against the changed dependency context.

use std::collections::{HashMap, HashSet};

use camino::Utf8PathBuf;
use hylla_model::{ChangeSet, Edge, Node, NodeId, evict_id_bounds};

use crate::report::UnchangedReport;

/// Drops from `cs` every node and edge identical to its open row in
/// `previous` / `previous_edges` (the open graph at the ingest's base), and
/// every walked file whose rows are all kept from `cs.evict_file_paths`.
///
/// `previous_edges` are every open edge of the artifact at that base.
/// A retry's base rows can now be closed without changing their validity at the base.
/// Summary invalidation is independent of this structural keep decision.
pub fn keep_unchanged(
    cs: &mut ChangeSet,
    previous: &HashMap<NodeId, Node>,
    previous_edges: &[Edge],
    _restated: &HashSet<NodeId>,
) -> UnchangedReport {
    let Some(artifact) = cs.scope.artifact().cloned() else {
        return UnchangedReport::default();
    };
    if previous.is_empty() {
        return UnchangedReport::default();
    }

    // Each walked file's two id roots, so a node finds the file whose
    // eviction reaches it by its id as the store does, locator-less or not.
    let mut root_of: HashMap<String, usize> = HashMap::new();
    let mut by_path: HashMap<&Utf8PathBuf, usize> = HashMap::new();
    for (index, path) in cs.evict_file_paths.iter().enumerate() {
        let bounds = evict_id_bounds(&artifact, path);
        root_of.insert(bounds.exact_primary.as_str().to_owned(), index);
        root_of.insert(bounds.exact_content_anchor.as_str().to_owned(), index);
        by_path.insert(path, index);
    }
    let owners = |node: &Node| -> Vec<usize> {
        let mut found = Vec::new();
        if let Some(index) = node
            .core
            .locator
            .as_ref()
            .and_then(|locator| by_path.get(&locator.file_path))
        {
            found.push(*index);
        }
        let id = node.core.id.as_str();
        let ends = id
            .match_indices('/')
            .map(|(at, _)| at)
            .chain(std::iter::once(id.len()));
        for end in ends {
            if let Some(index) = root_of.get(&id[..end])
                && !found.contains(index)
            {
                found.push(*index);
            }
        }
        found
    };

    let outbound = |edges: &'_ [Edge]| -> HashMap<NodeId, Vec<usize>> {
        let mut out: HashMap<NodeId, Vec<usize>> = HashMap::new();
        for (index, edge) in edges.iter().enumerate() {
            out.entry(edge.from.clone()).or_default().push(index);
        }
        out
    };
    let before = outbound(previous_edges);
    let after = outbound(&cs.edges);

    let same_outbound = |id: &NodeId| -> bool {
        let mut old: Vec<&Edge> = before
            .get(id)
            .map(|at| at.iter().map(|i| &previous_edges[*i]).collect())
            .unwrap_or_default();
        let mut new: Vec<&Edge> = after
            .get(id)
            .map(|at| at.iter().map(|i| &cs.edges[*i]).collect())
            .unwrap_or_default();
        if old.len() != new.len() {
            return false;
        }
        old.sort_by(|a, b| edge_key(a).cmp(&edge_key(b)));
        new.sort_by(|a, b| edge_key(a).cmp(&edge_key(b)));
        old.iter().zip(&new).all(|(a, b)| same_edge(a, b))
    };
    let same: Vec<bool> = cs
        .nodes
        .iter()
        .map(|node| {
            previous
                .get(&node.core.id)
                .is_some_and(|prior| prior.core == node.core)
                && same_outbound(&node.core.id)
        })
        .collect();

    // A file is restated whole when anything under it changed, appeared, or
    // went missing.
    let mut changed = vec![false; cs.evict_file_paths.len()];
    let candidate_ids: HashSet<&NodeId> = cs.nodes.iter().map(|n| &n.core.id).collect();
    let mut node_owners: Vec<Vec<usize>> = Vec::with_capacity(cs.nodes.len());
    for (node, same) in cs.nodes.iter().zip(&same) {
        let at = owners(node);
        if !same {
            for index in &at {
                changed[*index] = true;
            }
        }
        node_owners.push(at);
    }
    for prior in previous.values() {
        if candidate_ids.contains(&prior.core.id) {
            continue;
        }
        for index in owners(prior) {
            changed[index] = true;
        }
    }

    let kept: Vec<bool> = same
        .iter()
        .zip(&node_owners)
        .map(|(same, at)| *same && at.iter().all(|index| !changed[*index]))
        .collect();
    let dropped: HashSet<NodeId> = cs
        .nodes
        .iter()
        .zip(&kept)
        .filter(|(_, kept)| **kept)
        .map(|(node, _)| node.core.id.clone())
        .collect();

    let files_before = cs.evict_file_paths.len();
    let nodes_before = cs.nodes.len();
    let edges_before = cs.edges.len();
    let mut keep_path = changed.into_iter();
    cs.evict_file_paths
        .retain(|_| keep_path.next().expect("one flag per walked file"));
    let mut keep_node = kept.into_iter();
    cs.nodes
        .retain(|_| !keep_node.next().expect("one flag per candidate node"));
    // A retained source still owes a new edge generation when its target
    // changes generation. Keeping the emitted edge lets storage close/reopen it.
    let rewritten: HashSet<_> = cs.nodes.iter().map(|node| &node.core.id).collect();
    cs.edges
        .retain(|edge| !dropped.contains(&edge.from) || rewritten.contains(&edge.to));

    UnchangedReport {
        files: count(files_before - cs.evict_file_paths.len()),
        nodes: count(nodes_before - cs.nodes.len()),
        edges: count(edges_before - cs.edges.len()),
    }
}

fn count(n: usize) -> u64 {
    u64::try_from(n).expect("usize count fits the u64 wire width")
}

/// The store's identity of an edge row.
fn edge_key(edge: &Edge) -> (&str, &str, &str, &str) {
    (
        edge.from.as_str(),
        edge.to.as_str(),
        edge.edge_family.as_str(),
        edge.relation_kind.as_deref().unwrap_or(""),
    )
}

/// Every stored field but the window.
fn same_edge(a: &Edge, b: &Edge) -> bool {
    edge_key(a) == edge_key(b)
        && a.scope == b.scope
        && a.algo_provenance == b.algo_provenance
        && a.confidence.to_bits() == b.confidence.to_bits()
        && a.confidence_tier == b.confidence_tier
        && a.veracity.map(f32::to_bits) == b.veracity.map(f32::to_bits)
        && a.span == b.span
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, EdgeFamily, NodeCore, NodeIdBuilder, Scope, Snapshot,
        SnapshotWindow,
    };

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/unchanged", "main").expect("artifact")
    }

    fn id(path: &str) -> NodeId {
        NodeIdBuilder::new(&artifact()).segment(path).build()
    }

    /// A node under `path`'s file by its id alone: locator-less, as the
    /// store's id-family eviction reaches it.
    fn node(path: &str, content: &str, at: i64) -> Node {
        Node {
            core: NodeCore {
                id: id(path),
                scope: Scope::Artifact(artifact()),
                kind: "code.Function".into(),
                name: path.rsplit('/').next().expect("name").into(),
                content: Some(content.to_owned()),
                ..NodeCore::default()
            },
            version: SnapshotWindow::open(Snapshot::new(at)),
            enrichment: None,
        }
    }

    fn calls(from: &str, to: &str, at: i64) -> Edge {
        Edge {
            from: id(from),
            to: id(to),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "test".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(at)),
            span: None,
        }
    }

    /// The prior graph: `a.rs/f` calls `b.rs/g`, at snapshot 1.
    fn prior() -> (HashMap<NodeId, Node>, Vec<Edge>) {
        let nodes = [
            node("a.rs/f", "fn f() { g() }", 1),
            node("b.rs/g", "fn g() {}", 1),
        ];
        (
            nodes.into_iter().map(|n| (n.core.id.clone(), n)).collect(),
            vec![calls("a.rs/f", "b.rs/g", 1)],
        )
    }

    fn candidate(g_body: &str) -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: vec!["a.rs".into(), "b.rs".into()],
            nodes: vec![
                node("a.rs/f", "fn f() { g() }", 2),
                node("b.rs/g", g_body, 2),
            ],
            edges: vec![calls("a.rs/f", "b.rs/g", 2)],
        }
    }

    #[test]
    fn an_identical_candidate_keeps_every_row_and_evicts_no_file() {
        let (nodes, edges) = prior();
        let mut cs = candidate("fn g() {}");
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new());
        assert_eq!(
            kept,
            UnchangedReport {
                files: 2,
                nodes: 2,
                edges: 1
            }
        );
        assert!(cs.nodes.is_empty() && cs.edges.is_empty() && cs.evict_file_paths.is_empty());
    }

    #[test]
    fn a_retry_keeps_the_same_rows_when_its_base_windows_have_since_closed() {
        let (nodes, edges) = prior();
        let mut first = candidate("fn g() { 1 }");
        let first_report = keep_unchanged(&mut first, &nodes, &edges, &HashSet::new());
        assert_eq!(first.evict_file_paths, [Utf8PathBuf::from("b.rs")]);
        assert_eq!(first.nodes, [node("b.rs/g", "fn g() { 1 }", 2)]);
        assert_eq!(first.edges, [calls("a.rs/f", "b.rs/g", 2)]);

        let mut historical_nodes = nodes.clone();
        historical_nodes
            .get_mut(&id("b.rs/g"))
            .unwrap()
            .version
            .version_end = Some(Snapshot::new(2));
        let mut historical_edges = edges.clone();
        historical_edges[0].version.version_end = Some(Snapshot::new(2));
        let mut retry = candidate("fn g() { 1 }");
        let retry_report = keep_unchanged(
            &mut retry,
            &historical_nodes,
            &historical_edges,
            &HashSet::new(),
        );
        assert_eq!(retry_report, first_report);
        assert_eq!(
            retry, first,
            "a pinned base must reconstruct the exact write set"
        );
        assert_eq!(
            historical_nodes[&id("b.rs/g")].version.version_end,
            Some(Snapshot::new(2)),
            "comparison must not erase the historical close stamp"
        );
        assert_eq!(
            historical_edges[0].version.version_end,
            Some(Snapshot::new(2))
        );
    }

    #[test]
    fn a_changed_file_is_restated_whole_and_the_rest_is_kept() {
        let (nodes, edges) = prior();
        let mut cs = candidate("fn g() { 1 }");
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new());
        assert_eq!(
            kept,
            UnchangedReport {
                files: 1,
                nodes: 1,
                edges: 0
            }
        );
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("b.rs")]);
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(ids, [id("b.rs/g").as_str()]);
        assert_eq!(
            cs.edges,
            [calls("a.rs/f", "b.rs/g", 2)],
            "changed target needs a new call generation"
        );
    }

    /// A node whose own row is identical but whose outbound edges differ is
    /// restated with its file: the store retires only what a restatement
    /// leaves out.
    #[test]
    fn a_dropped_outbound_edge_restates_its_node_and_file() {
        let (nodes, edges) = prior();
        let mut cs = candidate("fn g() {}");
        cs.edges.clear();
        keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new());
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("a.rs")]);
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(ids, [id("a.rs/f").as_str()]);
    }

    /// A node gone from a file restates that file, so its eviction retires it;
    /// the file's identical nodes are written with it, or that same eviction
    /// would retire them too and the graph would lose them.
    #[test]
    fn a_node_missing_from_its_file_restates_the_file() {
        let (mut nodes, mut edges) = prior();
        let extra = node("b.rs/h", "fn h() {}", 1);
        nodes.insert(extra.core.id.clone(), extra);
        // `g` calls a sibling that stays, so its file's restatement must carry
        // the call too: the store retires what a restated node leaves out.
        let kept_sibling = node("b.rs/k", "fn k() {}", 1);
        nodes.insert(kept_sibling.core.id.clone(), kept_sibling);
        edges.push(calls("b.rs/g", "b.rs/k", 1));
        let mut cs = candidate("fn g() {}");
        cs.nodes.push(node("b.rs/k", "fn k() {}", 2));
        cs.edges.push(calls("b.rs/g", "b.rs/k", 2));
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new());
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("b.rs")]);
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(
            ids,
            [id("b.rs/g").as_str(), id("b.rs/k").as_str()],
            "every identical node of the restated file is written"
        );
        assert_eq!(
            cs.edges,
            [calls("a.rs/f", "b.rs/g", 2), calls("b.rs/g", "b.rs/k", 2)],
            "both incident call generations reopen"
        );
        assert_eq!(
            kept,
            UnchangedReport {
                files: 1,
                nodes: 1,
                edges: 0
            }
        );
    }

    /// Dependency staleness must not churn a content generation.
    #[test]
    fn a_stale_dependant_keeps_its_structural_generation() {
        let (nodes, edges) = prior();
        let mut cs = candidate("fn g() {}");
        let restated: HashSet<NodeId> = [id("a.rs/f")].into_iter().collect();
        keep_unchanged(&mut cs, &nodes, &edges, &restated);
        assert!(cs.evict_file_paths.is_empty());
        assert!(cs.nodes.is_empty());
        assert!(cs.edges.is_empty());
    }

    /// Summary completion is independent of structural row equality.
    #[test]
    fn a_node_whose_summary_differs_keeps_its_structural_generation() {
        let (mut nodes, edges) = prior();
        let f = nodes.get_mut(&id("a.rs/f")).expect("f");
        f.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "calls g".into(),
        });
        let mut cs = candidate("fn g() {}");
        keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new());
        assert!(cs.nodes.is_empty());
    }

    /// A first ingest has no prior rows, so nothing is kept.
    #[test]
    fn a_first_ingest_keeps_nothing() {
        let mut cs = candidate("fn g() {}");
        let kept = keep_unchanged(&mut cs, &HashMap::new(), &[], &HashSet::new());
        assert_eq!(kept, UnchangedReport::default());
        assert_eq!(cs.nodes.len(), 2);
    }
}
