//! Leaves the rows a re-ingest would write identically where they are.
//!
//! A row restated with the bytes it already holds would close its open window
//! and open an identical one: no fact changes, yet every row is rewritten and
//! every window churns, so an unchanged tree costs a whole graph's writes. A
//! row that is identical stays open instead, and only what changed is written
//! (DL-547: the work is counted, and an unchanged re-ingest writes none).
//!
//! Ordinary apply keeps whole files only when their nodes and outbound sets match.
//! Candidate apply can retain a known generation within an evicted file and
//! replace its outbound set independently, guarded by exact base-row identity.
//! Unknown own-content keys and incomplete source evidence use the ordinary path.
//!
//! Summary freshness does not define structural identity. A retained caller
//! keeps its content vector while the candidate atomically invalidates its
//! summary against the changed dependency context.

use std::collections::{HashMap, HashSet};

use camino::Utf8PathBuf;
use hylla_model::{ChangeSet, Edge, Node, NodeId, Snapshot, evict_id_bounds};
use hylla_storage::{
    CandidateGenerationGuard, RetainedCandidateNode, RowWindowTimes, Storage, StorageError,
};

/// A planning read must identify one exact generation at the published base.
#[derive(Debug, thiserror::Error)]
pub enum CandidatePlanError {
    #[error("read candidate node windows: {0}")]
    Read(#[from] StorageError),
    #[error("candidate node {node_id} has no unique exact generation at base {base:?}")]
    Generation { node_id: NodeId, base: Snapshot },
}

fn generation_at_base(
    prior: &Node,
    base: Snapshot,
    windows: &[RowWindowTimes],
) -> Result<CandidateGenerationGuard, CandidatePlanError> {
    let visible: Vec<_> = windows
        .iter()
        .filter(|row| {
            row.scope == prior.core.scope
                && row.kind == hylla_storage::VersionedRowKind::Node
                && row.start.snapshot <= base
                && row.end.as_ref().is_none_or(|end| end.snapshot > base)
        })
        .collect();
    match visible.as_slice() {
        [row] if row.start.snapshot == prior.version.version_start && !row.uuid.is_empty() => {
            Ok(CandidateGenerationGuard {
                node_id: prior.core.id.clone(),
                expected_uuid: row.uuid.clone(),
                expected_version_start: row.start.snapshot,
            })
        }
        _ => Err(CandidatePlanError::Generation {
            node_id: prior.core.id.clone(),
            base,
        }),
    }
}

fn same_known_content(prior: &Node, node: &Node) -> bool {
    if node.core.own_content_fingerprint.is_none()
        || prior.core.own_content_fingerprint != node.core.own_content_fingerprint
    {
        return false;
    }
    let mut before = prior.core.clone();
    let mut after = node.core.clone();
    match (&before.locator, &after.locator) {
        (Some(a), Some(b)) if a.file_path == b.file_path && a.region_hash == b.region_hash => {}
        (None, None) => return before == after,
        _ => return false,
    }
    before.locator = None;
    after.locator = None;
    before == after
}

/// Complete outbound evidence and guarded geometry may change independently of bytes.
pub async fn keep_candidate_unchanged<S: Storage + ?Sized>(
    storage: &S,
    base: Option<Snapshot>,
    cs: &mut ChangeSet,
    previous: &HashMap<NodeId, Node>,
    previous_edges: &[Edge],
    restated: &HashSet<NodeId>,
    incomplete: &HashSet<NodeId>,
) -> Result<
    (
        UnchangedReport,
        Vec<RetainedCandidateNode>,
        Vec<CandidateGenerationGuard>,
    ),
    CandidatePlanError,
> {
    let mut sources = Vec::new();
    if let Some(base) = base {
        for node in &cs.nodes {
            if incomplete.contains(&node.core.id) {
                continue;
            }
            let Some(prior) = previous.get(&node.core.id) else {
                continue;
            };
            if node.core.scope != cs.scope || !same_known_content(prior, node) {
                continue;
            }
            let windows = storage.node_windows(&cs.scope, &node.core.id).await?;
            let guard = generation_at_base(prior, base, &windows)?;
            if prior.core.locator != node.core.locator {
                let supported = node.core.kind.as_str().starts_with("code.")
                    || node.core.kind.as_str() == hylla_model::node::SOURCE_FILE_KIND;
                let Some(artifact) = cs.scope.artifact() else {
                    continue;
                };
                if !supported
                    || storage
                        .candidate_placement(artifact, &guard)
                        .await?
                        .is_none()
                {
                    continue;
                }
            }
            sources.push(guard);
        }
    }
    sources.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    let authorized: HashSet<_> = sources.iter().map(|guard| guard.node_id.clone()).collect();
    let report = keep_unchanged_inner(cs, previous, previous_edges, restated, &authorized);
    let mut retained = Vec::new();
    if let Some(artifact) = cs.scope.artifact() {
        for guard in &sources {
            let prior = &previous[&guard.node_id];
            if let Some(path) = cs.evict_file_paths.iter().find(|path| {
                let bounds = evict_id_bounds(artifact, path);
                let id = guard.node_id.as_str();
                prior
                    .core
                    .locator
                    .as_ref()
                    .is_some_and(|locator| locator.file_path == **path)
                    || id == bounds.exact_primary.as_str()
                    || id == bounds.exact_content_anchor.as_str()
                    || (id >= bounds.primary_children.start.as_str()
                        && id < bounds.primary_children.end.as_str())
                    || (id >= bounds.content_anchor_children.start.as_str()
                        && id < bounds.content_anchor_children.end.as_str())
            }) {
                retained.push(RetainedCandidateNode {
                    generation: guard.clone(),
                    file_path: path.to_string(),
                    expected_own_content: prior
                        .core
                        .own_content_fingerprint
                        .clone()
                        .expect("authorized known key"),
                });
            }
        }
    }
    Ok((report, retained, sources))
}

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
    keep_unchanged_inner(cs, previous, previous_edges, _restated, &HashSet::new())
}

fn keep_unchanged_inner(
    cs: &mut ChangeSet,
    previous: &HashMap<NodeId, Node>,
    previous_edges: &[Edge],
    _restated: &HashSet<NodeId>,
    authorized: &HashSet<NodeId>,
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
            previous.get(&node.core.id).is_some_and(|prior| {
                if authorized.contains(&node.core.id) {
                    same_known_content(prior, node)
                } else {
                    prior.core == node.core
                }
            }) && (authorized.contains(&node.core.id) || same_outbound(&node.core.id))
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
        .zip(&cs.nodes)
        .map(|((same, at), node)| {
            *same && (authorized.contains(&node.core.id) || at.iter().all(|index| !changed[*index]))
        })
        .collect();
    let dropped: HashSet<NodeId> = cs
        .nodes
        .iter()
        .zip(&kept)
        .filter(|(_, kept)| **kept)
        .map(|(node, _)| node.core.id.clone())
        .collect();

    let retired: HashSet<_> = previous
        .values()
        .filter(|node| !dropped.contains(&node.core.id))
        .filter(|node| owners(node).iter().any(|index| changed[*index]))
        .map(|node| &node.core.id)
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
    // Complete authority is evidence even when storage leaves its edge rows open.
    // A removed endpoint or a new endpoint generation still closes the old edge.
    let preserved_authority = cs
        .edges
        .iter()
        .filter(|edge| {
            authorized.contains(&edge.from)
                && edge.version.version_end.is_none()
                && !rewritten.contains(&edge.from)
                && !rewritten.contains(&edge.to)
                && !retired.contains(&edge.from)
                && !retired.contains(&edge.to)
                && before.get(&edge.from).is_some_and(|indices| {
                    indices
                        .iter()
                        .any(|index| same_edge(&previous_edges[*index], edge))
                })
        })
        .count();
    cs.edges.retain(|edge| {
        authorized.contains(&edge.from)
            || !dropped.contains(&edge.from)
            || rewritten.contains(&edge.to)
    });

    UnchangedReport {
        files: count(files_before - cs.evict_file_paths.len()),
        nodes: count(nodes_before - cs.nodes.len()),
        edges: count(edges_before - cs.edges.len() + preserved_authority),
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

    /// Without a known candidate guard, ordinary apply must still restate the source.
    #[test]
    fn an_unknown_source_with_a_dropped_edge_uses_the_ordinary_path() {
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

    async fn guarded_prior() -> (
        hylla_storage_sqlite::SqliteStorage,
        HashMap<NodeId, Node>,
        Vec<Edge>,
    ) {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let (mut nodes, edges) = prior();
        for node in nodes.values_mut() {
            node.core.own_content_fingerprint =
                Some(hylla_model::OwnContentFingerprint::from_unit_bytes(
                    node.core.content.as_ref().unwrap().as_bytes(),
                ));
        }
        Storage::apply(
            &storage,
            ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes: nodes.values().cloned().collect(),
                edges: edges.clone(),
            },
        )
        .await
        .unwrap();
        (storage, nodes, edges)
    }

    fn known_candidate(nodes: &HashMap<NodeId, Node>) -> ChangeSet {
        let mut cs = candidate("fn g() {}");
        for node in &mut cs.nodes {
            node.core.own_content_fingerprint =
                nodes[&node.core.id].core.own_content_fingerprint.clone();
        }
        cs
    }

    #[tokio::test]
    async fn candidate_changed_bytes_or_nonplacement_fields_are_not_retained() {
        let (storage, nodes, edges) = guarded_prior().await;
        for mutation in 0..4 {
            let mut cs = known_candidate(&nodes);
            let changed = cs
                .nodes
                .iter_mut()
                .find(|n| n.core.id == id("b.rs/g"))
                .unwrap();
            match mutation {
                0 => {
                    changed.core.content = Some("fn g() { 1 }".into());
                    changed.core.own_content_fingerprint = Some(
                        hylla_model::OwnContentFingerprint::from_unit_bytes(b"fn g() { 1 }"),
                    );
                }
                // Even a stale or forged key cannot authorize replacing stored bytes.
                1 => changed.core.content = Some("fn g() { 1 }".into()),
                2 => changed.core.name = "renamed".into(),
                3 => changed.core.structural_only = true,
                _ => unreachable!(),
            }
            let (_, retained, sources) = keep_candidate_unchanged(
                &storage,
                Some(Snapshot::new(1)),
                &mut cs,
                &nodes,
                &edges,
                &HashSet::new(),
                &HashSet::new(),
            )
            .await
            .unwrap();
            assert!(cs.nodes.iter().any(|n| n.core.id == id("b.rs/g")));
            assert!(!sources.iter().any(|g| g.node_id == id("b.rs/g")));
            assert!(
                !retained
                    .iter()
                    .any(|g| g.generation.node_id == id("b.rs/g"))
            );
            assert_eq!(
                storage
                    .get_node(&Scope::Artifact(artifact()), &id("b.rs/g"))
                    .await
                    .unwrap()
                    .core,
                nodes[&id("b.rs/g")].core
            );
        }
    }

    #[tokio::test]
    async fn candidate_accounting_conserves_unchanged_edges_and_complete_authority() {
        let (storage, nodes, edges) = guarded_prior().await;
        let mut cs = known_candidate(&nodes);
        let (report, _, sources) = keep_candidate_unchanged(
            &storage,
            Some(Snapshot::new(1)),
            &mut cs,
            &nodes,
            &edges,
            &HashSet::new(),
            &HashSet::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            report,
            UnchangedReport {
                files: 2,
                nodes: 2,
                edges: 1
            }
        );
        assert_eq!(cs.edges, [calls("a.rs/f", "b.rs/g", 2)]);
        assert!(cs.nodes.is_empty() && cs.evict_file_paths.is_empty());
        assert!(sources.iter().any(|guard| guard.node_id == id("a.rs/f")));

        let mut historical_edges = edges.clone();
        historical_edges[0].version.version_end = Some(Snapshot::new(2));
        let mut retry = known_candidate(&nodes);
        let (retry_report, _, retry_sources) = keep_candidate_unchanged(
            &storage,
            Some(Snapshot::new(1)),
            &mut retry,
            &nodes,
            &historical_edges,
            &HashSet::new(),
            &HashSet::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            retry_report, report,
            "the pinned base conserves the winner's counts"
        );
        assert_eq!(retry, cs);
        assert_eq!(retry_sources, sources);
    }

    #[tokio::test]
    async fn candidate_accounting_excludes_reopened_target_and_metadata_edges() {
        let (storage, nodes, edges) = guarded_prior().await;
        for changed_target in [true, false] {
            let mut cs = known_candidate(&nodes);
            if changed_target {
                let target = cs
                    .nodes
                    .iter_mut()
                    .find(|node| node.core.id == id("b.rs/g"))
                    .unwrap();
                target.core.content = Some("fn g() { 1 }".into());
                target.core.own_content_fingerprint = Some(
                    hylla_model::OwnContentFingerprint::from_unit_bytes(b"fn g() { 1 }"),
                );
            } else {
                cs.edges[0].confidence = 0.5;
            }
            let (report, _, sources) = keep_candidate_unchanged(
                &storage,
                Some(Snapshot::new(1)),
                &mut cs,
                &nodes,
                &edges,
                &HashSet::new(),
                &HashSet::new(),
            )
            .await
            .unwrap();
            assert_eq!(report.edges, 0, "a reopened edge is not unchanged");
            assert_eq!(
                cs.edges.len(),
                1,
                "the full new authority must reach storage"
            );
            assert!(sources.iter().any(|guard| guard.node_id == id("a.rs/f")));
            assert_eq!(cs.nodes.len(), usize::from(changed_target));
        }
    }

    #[tokio::test]
    async fn candidate_dropped_outbound_keeps_source_with_complete_empty_evidence() {
        let (storage, nodes, edges) = guarded_prior().await;
        let mut cs = known_candidate(&nodes);
        cs.edges.clear();
        let (report, retained, sources) = keep_candidate_unchanged(
            &storage,
            Some(Snapshot::new(1)),
            &mut cs,
            &nodes,
            &edges,
            &HashSet::new(),
            &HashSet::new(),
        )
        .await
        .unwrap();
        assert_eq!(report.edges, 0, "a dropped edge is retired, not unchanged");
        assert!(cs.nodes.is_empty());
        assert!(cs.evict_file_paths.is_empty());
        assert!(cs.edges.is_empty());
        assert!(
            retained.is_empty(),
            "no eviction means no retention exemption"
        );
        assert!(
            sources.iter().any(|guard| guard.node_id == id("a.rs/f")),
            "a complete empty set must retire the stored call without rewriting f"
        );
        assert_eq!(edges, [calls("a.rs/f", "b.rs/g", 1)]);
    }

    #[tokio::test]
    async fn candidate_changed_outbound_preserves_the_full_new_set() {
        let (storage, nodes, edges) = guarded_prior().await;
        let mut cs = known_candidate(&nodes);
        cs.edges = vec![calls("a.rs/f", "a.rs/f", 2)];
        let (_, _, sources) = keep_candidate_unchanged(
            &storage,
            Some(Snapshot::new(1)),
            &mut cs,
            &nodes,
            &edges,
            &HashSet::new(),
            &HashSet::new(),
        )
        .await
        .unwrap();
        assert!(cs.nodes.is_empty());
        assert_eq!(cs.edges, [calls("a.rs/f", "a.rs/f", 2)]);
        assert!(sources.iter().any(|guard| guard.node_id == id("a.rs/f")));
    }

    #[tokio::test]
    async fn candidate_retains_b_but_keeps_deleted_c_file_eviction() {
        let (storage, mut nodes, edges) = guarded_prior().await;
        let c = node("b.rs/c", "fn c() {}", 1);
        Storage::apply(
            &storage,
            ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes: vec![c.clone()],
                edges: Vec::new(),
            },
        )
        .await
        .unwrap();
        nodes.insert(c.core.id.clone(), c);
        let mut cs = known_candidate(&nodes);
        let (_, retained, sources) = keep_candidate_unchanged(
            &storage,
            Some(Snapshot::new(1)),
            &mut cs,
            &nodes,
            &edges,
            &HashSet::new(),
            &HashSet::new(),
        )
        .await
        .unwrap();
        assert!(cs.nodes.is_empty());
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("b.rs")]);
        assert_eq!(retained.len(), 1);
        assert_eq!(retained[0].generation.node_id, id("b.rs/g"));
        assert!(!sources.iter().any(|guard| guard.node_id == id("b.rs/c")));
        assert_eq!(cs.edges, [calls("a.rs/f", "b.rs/g", 2)]);
    }

    #[tokio::test]
    async fn unknown_and_incomplete_sources_get_no_candidate_authority() {
        let (storage, mut nodes, edges) = guarded_prior().await;
        nodes
            .get_mut(&id("a.rs/f"))
            .unwrap()
            .core
            .own_content_fingerprint = None;
        let mut cs = known_candidate(&nodes);
        cs.edges.clear();
        let (_, _, sources) = keep_candidate_unchanged(
            &storage,
            Some(Snapshot::new(1)),
            &mut cs,
            &nodes,
            &edges,
            &HashSet::new(),
            &HashSet::new(),
        )
        .await
        .unwrap();
        assert!(!sources.iter().any(|guard| guard.node_id == id("a.rs/f")));
        assert!(cs.nodes.iter().any(|node| node.core.id == id("a.rs/f")));

        let (storage, nodes, edges) = guarded_prior().await;
        let mut cs = known_candidate(&nodes);
        cs.edges.clear();
        let incomplete = [id("a.rs/f")].into_iter().collect();
        let (_, _, sources) = keep_candidate_unchanged(
            &storage,
            Some(Snapshot::new(1)),
            &mut cs,
            &nodes,
            &edges,
            &HashSet::new(),
            &incomplete,
        )
        .await
        .unwrap();
        assert!(!sources.iter().any(|guard| guard.node_id == id("a.rs/f")));
        assert!(cs.nodes.iter().any(|node| node.core.id == id("a.rs/f")));
    }

    #[tokio::test]
    async fn candidate_history_guard_requires_unique_exact_start_at_base() {
        let (storage, nodes, _) = guarded_prior().await;
        let prior = &nodes[&id("a.rs/f")];
        let windows = storage
            .node_windows(&prior.core.scope, &prior.core.id)
            .await
            .unwrap();
        let guard = generation_at_base(prior, Snapshot::new(1), &windows).unwrap();
        assert_eq!(guard.expected_uuid, windows[0].uuid);
        let mut wrong_start = prior.clone();
        wrong_start.version.version_start = Snapshot::new(0);
        assert!(generation_at_base(&wrong_start, Snapshot::new(1), &windows).is_err());
        let mut duplicate = windows.clone();
        duplicate.push(windows[0].clone());
        assert!(generation_at_base(prior, Snapshot::new(1), &duplicate).is_err());
        let mut closed = windows.clone();
        closed[0].end = Some(hylla_storage::SnapshotTime {
            snapshot: Snapshot::new(2),
            created_at: "2026-01-01T00:00:00.000Z".into(),
            backfilled: false,
        });
        assert_eq!(
            generation_at_base(prior, Snapshot::new(1), &closed).unwrap(),
            guard
        );
        assert!(generation_at_base(prior, Snapshot::new(2), &closed).is_err());
        let mut foreign = windows.clone();
        foreign[0].scope = Scope::Corpus;
        assert!(generation_at_base(prior, Snapshot::new(1), &foreign).is_err());
    }

    #[tokio::test]
    async fn moved_source_requires_supported_kind_and_stored_placement() {
        use hylla_storage::{
            CandidatePlacementEffect, CandidatePlacementTarget, IngestCandidateApply, IngestDigest,
            IngestFinalize, PlacementCoordinates,
        };
        for (kind, placed, expected) in [
            (hylla_model::node::SOURCE_FILE_KIND, true, true),
            ("code.Function", true, true),
            ("code.Function", false, false),
            ("doc.Paragraph", true, false),
        ] {
            let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
                .await
                .unwrap();
            storage.ensure_schema().await.unwrap();
            let base = Snapshot::committed(1).unwrap();
            let candidate = Snapshot::committed(2).unwrap();
            let mut old = node("a.rs/f", "x", base.value());
            old.core.kind = kind.into();
            old.core.own_content_fingerprint =
                Some(hylla_model::OwnContentFingerprint::from_unit_bytes(b"x"));
            old.core.locator = Some(hylla_model::Locator {
                file_path: "a.rs".into(),
                start_byte: 0,
                end_byte: 1,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 1,
                region_hash: hylla_model::HashHex::parse("ef46db3751d8e999").unwrap(),
                file_raw_hash: hylla_model::HashHex::parse("ef46db3751d8e999").unwrap(),
                file_norm_hash: hylla_model::HashHex::parse("ef46db3751d8e999").unwrap(),
            });
            let digest = IngestDigest::new("ab".repeat(32)).unwrap();
            let effects = if placed {
                vec![CandidatePlacementEffect {
                    target: CandidatePlacementTarget::CandidateNew(old.core.id.clone()),
                    expected: None,
                    coordinates: PlacementCoordinates {
                        file_path: "a.rs".into(),
                        start_byte: 0,
                        end_byte: 1,
                        start_line: 1,
                        start_col: 0,
                        end_line: 1,
                        end_col: 1,
                    },
                    valid_during: hylla_model::PlacementWindow::snapshot(SnapshotWindow::open(
                        base,
                    ))
                    .unwrap(),
                }]
            } else {
                vec![]
            };
            storage
                .apply_ingest_candidate(IngestCandidateApply {
                    artifact: artifact(),
                    expected_base: None,
                    expected_mutation_epoch: storage
                        .artifact_mutation_epoch(&artifact())
                        .await
                        .unwrap(),
                    candidate: base,
                    publication_mapping: None,
                    request_digest: digest.clone(),
                    write_digest: digest.clone(),
                    changes: ChangeSet {
                        scope: Scope::Artifact(artifact()),
                        evict_file_paths: vec![],
                        nodes: vec![old.clone()],
                        edges: vec![],
                    },
                    retained_nodes: vec![],
                    geometry_effects: effects,
                    authoritative_outbound_sources: vec![],
                    retained_summary_invalidations: vec![],
                    embeddings: vec![],
                    payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                    receipt_seed: vec![1],
                })
                .await
                .unwrap();
            storage
                .finalize_ingest_candidate(IngestFinalize {
                    artifact: artifact(),
                    candidate: base,
                    publication_mapping: None,
                    request_digest: digest,
                    payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                    result_receipt: vec![2],
                    split_label: None,
                    structural_only: true,
                })
                .await
                .unwrap();
            let mut moved = old.clone();
            moved.version = SnapshotWindow::open(candidate);
            let locator = moved.core.locator.as_mut().unwrap();
            locator.start_byte = 1;
            locator.end_byte = 2;
            locator.start_col = 1;
            locator.end_col = 2;
            let previous = HashMap::from([(old.core.id.clone(), old)]);
            let mut cs = ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: vec!["a.rs".into()],
                nodes: vec![moved],
                edges: vec![],
            };
            let (_, _, sources) = keep_candidate_unchanged(
                &storage,
                Some(base),
                &mut cs,
                &previous,
                &[],
                &HashSet::new(),
                &HashSet::new(),
            )
            .await
            .unwrap();
            assert_eq!(
                !sources.is_empty(),
                expected,
                "kind={kind}, placed={placed}"
            );
            assert_eq!(
                cs.nodes.is_empty(),
                expected,
                "kind={kind}, placed={placed}"
            );
        }
    }

    #[tokio::test]
    async fn candidate_retention_matches_exact_eviction_roots_and_lexical_bounds() {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory()
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        // The sibling ending in `0` is exactly the excluded upper bound, not a child.
        let cases = [
            ("a.rs", true),
            ("#content:a.rs", true),
            ("a.rs/f", true),
            ("#content:a.rs/f", true),
            ("a.rs0", false),
            ("#content:a.rs0", false),
            ("a.rs.other", false),
            ("#content:a.rs.other", false),
            ("other.rs/f", false),
        ];
        let mut nodes: HashMap<_, _> = cases
            .iter()
            .map(|(path, _)| {
                let mut n = node(path, "unchanged", 1);
                n.core.own_content_fingerprint = Some(
                    hylla_model::OwnContentFingerprint::from_unit_bytes(b"unchanged"),
                );
                (n.core.id.clone(), n)
            })
            .collect();
        let deleted = node("a.rs/deleted", "removed", 1);
        nodes.insert(deleted.core.id.clone(), deleted);
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: vec![],
                nodes: nodes.values().cloned().collect(),
                edges: vec![],
            })
            .await
            .unwrap();
        let mut cs = ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: vec!["a.rs".into()],
            nodes: cases
                .iter()
                .map(|(path, _)| {
                    let mut n = nodes[&id(path)].clone();
                    n.version = SnapshotWindow::open(Snapshot::new(2));
                    n
                })
                .collect(),
            edges: vec![],
        };
        let (_, retained, sources) = keep_candidate_unchanged(
            &storage,
            Some(Snapshot::new(1)),
            &mut cs,
            &nodes,
            &[],
            &HashSet::new(),
            &HashSet::new(),
        )
        .await
        .unwrap();
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("a.rs")]);
        assert!(cs.nodes.is_empty());
        assert_eq!(sources.len(), cases.len());
        let actual: HashSet<_> = retained
            .iter()
            .map(|r| r.generation.node_id.clone())
            .collect();
        let expected: HashSet<_> = cases
            .iter()
            .filter(|(_, retained)| *retained)
            .map(|(path, _)| id(path))
            .collect();
        assert_eq!(actual, expected);
        assert!(retained.iter().all(|r| r.file_path == "a.rs"));
        assert_eq!(
            id("a.rs0").as_str(),
            evict_id_bounds(&artifact(), camino::Utf8Path::new("a.rs"))
                .primary_children
                .end
        );
        assert_eq!(
            id("#content:a.rs0").as_str(),
            evict_id_bounds(&artifact(), camino::Utf8Path::new("a.rs"))
                .content_anchor_children
                .end
        );
    }

    #[test]
    fn ordinary_outbound_comparison_preserves_identity_and_ignores_order() {
        let (nodes, _) = prior();
        let old = vec![calls("a.rs/f", "b.rs/g", 1), calls("a.rs/f", "a.rs/f", 1)];
        let mut reordered = candidate("fn g() {}");
        reordered.edges = old
            .iter()
            .rev()
            .cloned()
            .map(|mut e| {
                e.version = SnapshotWindow::open(Snapshot::new(2));
                e
            })
            .collect();
        let report = keep_unchanged(&mut reordered, &nodes, &old, &HashSet::new());
        assert_eq!(report.edges, 2);
        assert!(reordered.edges.is_empty() && reordered.nodes.is_empty());
        for field in 0..4 {
            let old = vec![calls("a.rs/f", "b.rs/g", 1)];
            let mut cs = candidate("fn g() {}");
            match field {
                0 => cs.edges[0].to = id("a.rs/f"),
                1 => {
                    cs.edges[0].edge_family = EdgeFamily::Contains;
                    cs.edges[0].relation_kind = None;
                }
                2 => cs.edges[0].relation_kind = Some("imports".into()),
                3 => cs.edges[0].confidence = 0.5,
                _ => unreachable!(),
            }
            let expected = cs.edges.clone();
            let report = keep_unchanged(&mut cs, &nodes, &old, &HashSet::new());
            assert_eq!(report.edges, 0, "changed identity or metadata arm {field}");
            assert_eq!(cs.edges, expected);
            assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("a.rs")]);
            assert_eq!(cs.nodes, [node("a.rs/f", "fn f() { g() }", 2)]);
        }
        let edge = calls("a.rs/f", "b.rs/g", 1);
        let mut other_source = edge.clone();
        other_source.from = id("b.rs/g");
        assert!(!same_edge(&edge, &other_source));
        assert!(same_edge(&edge, &edge));
    }

    #[tokio::test]
    async fn retained_authority_counts_only_edges_whose_endpoints_survive_eviction() {
        let (storage, mut nodes, mut edges) = guarded_prior().await;
        let deleted = node("b.rs/deleted", "removed", 1);
        let deleted_id = deleted.core.id.clone();
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact()),
                evict_file_paths: vec![],
                nodes: vec![deleted.clone()],
                edges: vec![],
            })
            .await
            .unwrap();
        nodes.insert(deleted_id.clone(), deleted);
        edges.push(calls("a.rs/f", "b.rs/deleted", 1));
        for (target, expected) in [("b.rs/g", 1), ("b.rs/deleted", 0)] {
            let mut cs = known_candidate(&nodes);
            cs.edges = vec![calls("a.rs/f", target, 2)];
            let (report, retained, _) = keep_candidate_unchanged(
                &storage,
                Some(Snapshot::new(1)),
                &mut cs,
                &nodes,
                &edges,
                &HashSet::new(),
                &HashSet::new(),
            )
            .await
            .unwrap();
            assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("b.rs")]);
            assert!(cs.nodes.is_empty());
            assert_eq!(report.edges, expected, "target {target}");
            assert_eq!(retained.len(), 1);
            assert_eq!(retained[0].generation.node_id, id("b.rs/g"));
            assert_eq!(
                cs.edges,
                [calls("a.rs/f", target, 2)],
                "complete authority still reaches storage"
            );
        }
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
