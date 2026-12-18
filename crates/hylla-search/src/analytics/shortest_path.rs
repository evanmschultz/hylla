//! Fewest directed hops at one pin. A scoped search reads the two endpoints,
//! then edges from the current breadth-first frontier and labels of their
//! destinations. Numbered functions are grouped by pinned file. Batches bound
//! edge lookahead even when one node has many edges.

use std::collections::HashMap;
use std::num::NonZeroU32;

use super::neighbourhood::Presence;
use futures::{StreamExt, TryStreamExt};
use hylla_model::{EdgeQuery, NodeId, Scope, SnapshotPredicate};
use hylla_storage::Storage;

use crate::SearchError;
use crate::analytics::endpoint::open_node_ids;

/// Count even links to absent or already visited nodes. A dense cycle can
/// otherwise scan the entire graph without ever reaching the node limit.
pub const LINK_BUDGET: usize = 20_000;

/// Default total-nodes-visited ceiling for [`shortest_path`] (the
/// unbounded-signature convenience wrapper around
/// [`shortest_path_bounded`]). Generous enough that no real test-scale graph
/// or reasonable single-artifact corpus trips it, while still turning a
/// pathological/near-complete scope graph into a reported error instead of
/// an unbounded in-memory materialization.
pub const DEFAULT_NODE_BUDGET: u32 = 10_000;

/// Default BFS round ceiling for [`shortest_path`] — see
/// [`DEFAULT_NODE_BUDGET`]'s doc for the same rationale applied to search
/// depth instead of breadth.
pub const DEFAULT_MAX_DEPTH: usize = 64;

/// Finds the shortest (fewest-hops) directed path from `from` to `to` over
/// every edge in `scope` (or the whole store when `scope` is `None`) AS OF
/// `at`, using [`DEFAULT_NODE_BUDGET`]/[`DEFAULT_MAX_DEPTH`] as the search's
/// explicit bounds. See [`shortest_path_bounded`] for a caller-supplied-bound
/// variant and the full contract.
pub async fn shortest_path(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: SnapshotPredicate,
    from: NodeId,
    to: NodeId,
) -> Result<Option<Vec<NodeId>>, SearchError> {
    let node_budget =
        NonZeroU32::new(DEFAULT_NODE_BUDGET).expect("DEFAULT_NODE_BUDGET is a nonzero literal");
    shortest_path_bounded(storage, scope, at, from, to, node_budget, DEFAULT_MAX_DEPTH).await
}

/// Finds the shortest (fewest-hops) directed path from `from` to `to`,
/// exploring at most `node_budget` distinct nodes over at most `max_depth`
/// BFS rounds (hops).
///
/// Returns `Some(path)` where `path[0] == from` and `path.last() == Some(to)`
/// inclusive of both endpoints, or `None` if the search exhausted every node
/// reachable from `from` within `node_budget`/`max_depth` without finding
/// `to` (a genuine, fully-explored "no path exists" answer). `from == to`
/// trivially returns a one-element path without needing either endpoint to
/// have an edge. At a scoped pin, a verified split function at either end
/// represents all of its pieces. Two aliases of one function return just `from`.
///
/// Edges and nodes retire independently. Check both at `at` before admitting
/// a hop. Absent endpoints spend no node budget. Only the unscoped variant
/// needs the full ID set: storage looks up named labels within a scope.
///
/// # Errors
/// - Propagates storage failures.
/// - Returns [`SearchError::LinkBudgetExceeded`] past [`LINK_BUDGET`] edges.
/// - Returns [`SearchError::NodeBudgetExceeded`] if the search would need to
///   visit more than `node_budget` distinct nodes to keep searching — the
///   caller cannot conclude "no path exists" here, only "not found within
///   budget", so this is a loud error rather than a silent `None`.
/// - Returns [`SearchError::MaxDepthExceeded`] the same way when the BFS
///   frontier is still non-empty (more nodes to explore) after `max_depth`
///   rounds.
pub async fn shortest_path_bounded(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: SnapshotPredicate,
    from: NodeId,
    to: NodeId,
    node_budget: NonZeroU32,
    max_depth: usize,
) -> Result<Option<Vec<NodeId>>, SearchError> {
    Ok(
        match path_result(storage, scope, at, from, to, node_budget, max_depth).await? {
            PathResult::Found(path) => Some(path),
            PathResult::Missing(_) | PathResult::Unreachable => None,
        },
    )
}

/// Distinguish an absent endpoint from a search that exhausted the graph.
pub enum PathResult {
    /// Directed route including the endpoints.
    Found(Vec<NodeId>),
    /// Endpoints missing at the requested pin, origin first.
    Missing(Vec<NodeId>),
    /// Both endpoints exist, but no route connects them.
    Unreachable,
}

/// Like [`shortest_path`], preserving missing endpoints for the caller.
///
/// # Errors
/// Returns the same storage and traversal errors as [`shortest_path_bounded`].
pub async fn shortest_path_result(
    storage: &dyn Storage,
    scope: Scope,
    at: SnapshotPredicate,
    from: NodeId,
    to: NodeId,
) -> Result<PathResult, SearchError> {
    path_result(
        storage,
        Some(scope),
        at,
        from,
        to,
        NonZeroU32::new(DEFAULT_NODE_BUDGET).unwrap(),
        DEFAULT_MAX_DEPTH,
    )
    .await
}

/// A missing plain id is an alias only if its first piece belongs to a
/// verified run. Keep the requested spelling for the returned path.
async fn endpoint(
    storage: &dyn Storage,
    scope: &Scope,
    at: SnapshotPredicate,
    id: &NodeId,
    present: bool,
) -> Result<Vec<NodeId>, SearchError> {
    let physical = if present { id.clone() } else { id.piece(0) };
    let mut ids = super::function_text::call_pieces(storage, scope, at, &physical).await?;
    if ids.is_empty() && present {
        ids.push(physical);
    }
    Ok(ids)
}

async fn path_result(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: SnapshotPredicate,
    from: NodeId,
    to: NodeId,
    node_budget: NonZeroU32,
    max_depth: usize,
) -> Result<PathResult, SearchError> {
    let mut presence = Presence::default();
    let (origins, destinations, all) = if let Some(scope) = &scope {
        presence
            .learn(storage, scope, Some(at), &[from.clone(), to.clone()])
            .await?;
        if from == to && presence.present.contains_key(&from) {
            return Ok(PathResult::Found(vec![from]));
        }
        let origins = endpoint(
            storage,
            scope,
            at,
            &from,
            presence.present.contains_key(&from),
        )
        .await?;
        let destinations = if from == to {
            origins.clone()
        } else {
            endpoint(storage, scope, at, &to, presence.present.contains_key(&to)).await?
        };
        (origins, destinations, None)
    } else {
        let open = open_node_ids(storage, None, Some(at)).await?;
        (
            open.get(&from).cloned().into_iter().collect(),
            open.get(&to).cloned().into_iter().collect(),
            Some(open),
        )
    };
    let mut missing = Vec::new();
    if origins.is_empty() {
        missing.push(from.clone());
    }
    if destinations.is_empty() && from != to {
        missing.push(to.clone());
    }
    if !missing.is_empty() {
        return Ok(PathResult::Missing(missing));
    }
    if origins.first() == destinations.first() {
        return Ok(PathResult::Found(vec![from]));
    }
    let node_budget = node_budget.get();
    let mut parent_of = HashMap::from([(from.clone(), None)]);
    let mut frontier = origins.clone();
    let origins: std::collections::HashSet<_> = origins.into_iter().collect();
    let destinations: std::collections::HashSet<_> = destinations.into_iter().collect();
    let mut remaining = LINK_BUDGET;
    for _ in 0..max_depth {
        let mut next = Vec::new();
        let edges = match (&scope, at) {
            (Some(scope), SnapshotPredicate::At(pin)) => {
                storage.edges_by_ids_at(scope, &frontier, false, &[], pin)
            }
            _ => futures::stream::iter(frontier)
                .flat_map(|node| {
                    storage.edges(EdgeQuery {
                        scope: scope.clone(),
                        from: Some(node),
                        snapshot: Some(at),
                        ..Default::default()
                    })
                })
                .boxed(),
        };
        let mut batches = edges.take(remaining + 1).try_chunks(512);
        while let Some(batch) = batches.next().await {
            let batch = batch.map_err(|err| err.1)?;
            if let Some(scope) = &scope {
                let ids: Vec<_> = batch.iter().map(|edge| edge.to.clone()).collect();
                presence.learn(storage, scope, Some(at), &ids).await?;
                presence.learn_functions(storage, scope, at, &ids).await?;
            }
            for edge in batch {
                if remaining == 0 {
                    return Err(SearchError::LinkBudgetExceeded { limit: LINK_BUDGET });
                }
                remaining -= 1;
                // Check the physical row before mapping it to an endpoint.
                // An orphan edge to the plain name cannot stand for a piece.
                let present = match &all {
                    Some(open) => open.contains(&edge.to),
                    None => presence.present.contains_key(&edge.to),
                };
                if !present || origins.contains(&edge.to) {
                    continue;
                }
                let target = if destinations.contains(&edge.to) {
                    to.clone()
                } else {
                    presence.representative(edge.to)
                };
                if parent_of.contains_key(&target) {
                    continue;
                }
                if parent_of.len() >= node_budget as usize {
                    return Err(SearchError::NodeBudgetExceeded { node_budget });
                }
                let parent = if origins.contains(&edge.from) {
                    from.clone()
                } else {
                    presence.representative(edge.from)
                };
                parent_of.insert(target.clone(), Some(parent));
                if target == to {
                    return Ok(PathResult::Found(reconstruct_path(&parent_of, to)));
                }
                presence.expand(target, &mut next);
            }
        }
        if next.is_empty() {
            return Ok(PathResult::Unreachable);
        }
        frontier = next;
    }
    Err(SearchError::MaxDepthExceeded { max_depth })
}

/// Walks `parent_of` backwards from `to` to `from` (whose entry is `None`),
/// then reverses the result so the returned path reads start-to-end.
fn reconstruct_path(parent_of: &HashMap<NodeId, Option<NodeId>>, to: NodeId) -> Vec<NodeId> {
    let mut path = vec![to];
    loop {
        let current = path.last().expect("just pushed at least one element");
        match parent_of.get(current).expect("every path node was visited") {
            Some(parent) => path.push(parent.clone()),
            None => break,
        }
    }
    path.reverse();
    path
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Snapshot, SnapshotPredicate, SnapshotWindow,
    };
    use hylla_storage::{WorkingEdgeOpen, WorkingOpen, WorkingSetOp};
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    /// The committed band-1 pin every non-temporal test searches at.
    fn at1() -> SnapshotPredicate {
        SnapshotPredicate::at(Snapshot::committed(1).unwrap())
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/shortest-path-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str) -> Node {
        node_at(artifact, segment, Snapshot::committed(1).unwrap())
    }

    fn node_at(artifact: &ArtifactRef, segment: &str, snap: Snapshot) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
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
            version: SnapshotWindow::open(snap),
            enrichment: None,
            position: None,
        }
    }

    fn edge(scope: Scope, from: &Node, to: &Node) -> Edge {
        edge_at(scope, from, to, Snapshot::committed(1).unwrap())
    }

    fn edge_at(scope: Scope, from: &Node, to: &Node, snap: Snapshot) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope,
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(snap),
        }
    }

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn parts(a: &ArtifactRef, name: &str) -> Vec<Node> {
        (0..3)
            .map(|n| {
                let mut part = hylla_test_support::fixtures::make_located_node(
                    a,
                    &format!("{name}_{n}"),
                    Snapshot::committed(1).unwrap().value(),
                    "1111111111111111",
                );
                part.core.kind = "code.Function".into();
                part.core.name = name.into();
                let span = part.core.locator.as_mut().unwrap();
                span.start_byte = n * 10;
                span.end_byte = n * 10 + 10;
                part
            })
            .collect::<Vec<_>>()
    }

    #[tokio::test]
    async fn shortest_path_counts_a_split_middle_once_and_keeps_the_pin() {
        let db = store().await;
        let a = artifact();
        let scope = Scope::Artifact(a.clone());
        let start = node(&a, "entry");
        let end = node(&a, "exit");
        let mut middle = parts(&a, "bridge");
        let first = middle[0].core.id.clone();
        let two = Snapshot::committed(2).unwrap();
        middle[1].version = middle[1].version.close(two).unwrap();
        let edges = vec![
            edge(scope.clone(), &start, &middle[2]),
            edge(scope.clone(), &middle[0], &end),
            edge(scope.clone(), &middle[0], &middle[1]),
        ];
        middle.extend([start.clone(), end.clone()]);
        db.apply(ChangeSet {
            scope: scope.clone(),
            nodes: middle,
            edges,
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
        let route = |at, budget, depth| {
            shortest_path_bounded(
                &db,
                Some(scope.clone()),
                at,
                start.core.id.clone(),
                end.core.id.clone(),
                NonZeroU32::new(budget).unwrap(),
                depth,
            )
        };
        assert_eq!(
            route(at1(), 3, 2).await.unwrap(),
            Some(vec![start.core.id.clone(), first, end.core.id.clone()])
        );
        assert!(matches!(
            route(at1(), 2, 2).await,
            Err(SearchError::NodeBudgetExceeded { .. })
        ));
        assert!(matches!(
            route(at1(), 3, 1).await,
            Err(SearchError::MaxDepthExceeded { .. })
        ));
        assert_eq!(route(SnapshotPredicate::At(two), 3, 2).await.unwrap(), None);
    }

    #[tokio::test]
    async fn shortest_path_reads_numbered_declarations_in_one_file_once() {
        use crate::analytics::counting_storage::CountingNodeRows;
        use std::sync::atomic::Ordering;
        let db = store().await;
        let a = artifact();
        let scope = Scope::Artifact(a.clone());
        let mut nodes = vec![node(&a, "start")];
        for n in 0..8 {
            let mut row = parts(&a, "run")[0].clone();
            row.core.id = node(&a, &format!("run_{n}")).core.id;
            row.core.name = format!("run_{n}").into();
            nodes.push(row);
        }
        nodes.push(node(&a, "end"));
        let start = nodes[0].core.id.clone();
        let end = nodes[9].core.id.clone();
        let edges = nodes
            .windows(2)
            .map(|w| edge(scope.clone(), &w[0], &w[1]))
            .collect();
        // The same path in another branch and unrelated declarations in
        // this file must not add work to the pinned function read.
        let other = ArtifactRef::new(a.artifact_id.as_str(), "other").unwrap();
        db.apply(ChangeSet {
            scope: Scope::Artifact(other.clone()),
            nodes: parts(&other, "other"),
            edges: vec![],
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
        let mut unrelated = parts(&a, "unrelated");
        for row in &mut unrelated {
            row.core.kind = "code.Class".into();
        }
        nodes.extend(unrelated);
        db.apply(ChangeSet {
            scope: scope.clone(),
            nodes,
            edges,
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
        let counted = CountingNodeRows::new(db);
        let path = shortest_path(&counted, Some(scope), at1(), start, end)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(path.len(), 10);
        // Ten labels, one numbered candidate, eight declarations in the file.
        assert!(counted.node_rows.load(Ordering::SeqCst) <= 19);
    }

    #[tokio::test]
    async fn shortest_path_accepts_any_piece_or_plain_id_at_both_ends() {
        let db = store().await;
        let a = artifact();
        let scope = Scope::Artifact(a.clone());
        let left = parts(&a, "left");
        let right = parts(&a, "right");
        let mid = node(&a, "middle");
        let edges = vec![
            edge(scope.clone(), &left[1], &mid),
            // A stale direct edge to the absent plain id is not a shortcut.
            edge(scope.clone(), &left[1], &node(&a, "right")),
            edge(scope.clone(), &mid, &right[2]),
        ];
        let mut nodes = left;
        nodes.extend(right);
        nodes.push(mid.clone());
        db.apply(ChangeSet {
            scope: scope.clone(),
            nodes,
            edges,
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
        let left = node(&a, "left").core.id;
        let right = node(&a, "right").core.id;
        for start in [left.clone(), left.piece(0), left.piece(2)] {
            for end in [right.clone(), right.piece(0), right.piece(1)] {
                let path =
                    shortest_path(&db, Some(scope.clone()), at1(), start.clone(), end.clone())
                        .await
                        .unwrap();
                assert_eq!(path, Some(vec![start.clone(), mid.core.id.clone(), end]));
            }
        }
        assert_eq!(
            shortest_path(&db, Some(scope.clone()), at1(), left.clone(), left.piece(1))
                .await
                .unwrap(),
            Some(vec![left.clone()])
        );
        assert_eq!(
            shortest_path(&db, Some(scope), at1(), right, left)
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn shortest_path_reads_only_the_endpoints_for_self_and_direct_paths() {
        use crate::analytics::counting_storage::CountingNodeRows;
        use std::sync::atomic::Ordering;
        let db = store().await;
        let artifact = artifact();
        let nodes = chain_of_five(&db, &artifact).await;
        let start = nodes[0].core.id.clone();
        for (target, expected) in [
            (start.clone(), vec![start.clone()]),
            (
                nodes[1].core.id.clone(),
                vec![start.clone(), nodes[1].core.id.clone()],
            ),
        ] {
            let storage = CountingNodeRows::new(db.clone());
            let path = shortest_path(
                &storage,
                Some(Scope::Artifact(artifact.clone())),
                at1(),
                start.clone(),
                target,
            )
            .await
            .unwrap();
            assert_eq!(storage.node_rows.load(Ordering::SeqCst), expected.len());
            assert_eq!(path, Some(expected));
        }
    }

    #[tokio::test]
    async fn shortest_path_without_a_scope_still_follows_only_outgoing_links_at_the_pin() {
        let db = store().await;
        let a = artifact();
        let from = node(&a, "from");
        let other = node(&a, "other");
        let to = node(&a, "to");
        let scope = Scope::Artifact(a);
        let two = Snapshot::committed(2).unwrap();
        db.apply(ChangeSet {
            nodes: vec![from.clone(), other.clone(), to.clone()],
            edges: vec![
                edge(scope.clone(), &other, &to),
                edge_at(scope.clone(), &from, &to, two),
            ],
            scope,
            evict_file_paths: vec![],
        })
        .await
        .unwrap();
        let start = from.core.id;
        let end = to.core.id;
        assert_eq!(
            shortest_path(&db, None, at1(), start.clone(), end.clone())
                .await
                .unwrap(),
            None
        );
        assert_eq!(
            shortest_path(
                &db,
                None,
                SnapshotPredicate::At(two),
                start.clone(),
                end.clone()
            )
            .await
            .unwrap(),
            Some(vec![start, end])
        );
    }

    #[tokio::test]
    async fn shortest_path_finds_a_multi_hop_route() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let a = node(&artifact, "a.rs");
        let b = node(&artifact, "b.rs");
        let c = node(&artifact, "c.rs");
        let d = node(&artifact, "d.rs");
        // a -> b -> c -> d is the only route (a direct a -> d edge would
        // make this test pass even with a broken pathfinder).
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone(), c.clone(), d.clone()],
                edges: vec![
                    edge(scope.clone(), &a, &b),
                    edge(scope.clone(), &b, &c),
                    edge(scope.clone(), &c, &d),
                ],
            })
            .await
            .expect("apply");

        let path = shortest_path(
            &storage,
            Some(scope),
            at1(),
            a.core.id.clone(),
            d.core.id.clone(),
        )
        .await
        .expect("shortest_path")
        .expect("a path exists");
        assert_eq!(
            path,
            vec![a.core.id, b.core.id, c.core.id, d.core.id],
            "must return every hop of the only route, in order"
        );
    }

    #[tokio::test]
    async fn shortest_path_returns_none_when_unreachable() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let a = node(&artifact, "a.rs");
        let b = node(&artifact, "b.rs");
        let isolated = node(&artifact, "isolated.rs");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone(), isolated.clone()],
                edges: vec![edge(scope.clone(), &a, &b)],
            })
            .await
            .expect("apply");

        let path = shortest_path(
            &storage,
            Some(scope),
            at1(),
            a.core.id.clone(),
            isolated.core.id.clone(),
        )
        .await
        .expect("shortest_path");
        assert_eq!(path, None);
    }

    #[tokio::test]
    async fn shortest_path_from_a_node_to_itself_is_a_trivial_one_element_path() {
        let storage = store().await;
        let artifact = artifact();
        let a = node(&artifact, "a.rs");
        // The trivial answer is about an id PRESENT at the pin, so the fixture
        // has to put it there — an unstored id is the absent case, which its
        // sibling below owns.
        storage
            .apply(ChangeSet {
                scope: a.core.scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        let path = shortest_path(&storage, None, at1(), a.core.id.clone(), a.core.id.clone())
            .await
            .expect("shortest_path")
            .expect("trivial path always exists");
        assert_eq!(path, vec![a.core.id]);
    }

    /// Builds the `a -> b -> c -> d -> e` chain fixture shared by the
    /// bounded-search tests below.
    async fn chain_of_five(storage: &SqliteStorage, artifact: &ArtifactRef) -> Vec<Node> {
        let scope = Scope::Artifact(artifact.clone());
        let names = ["a.rs", "b.rs", "c.rs", "d.rs", "e.rs"];
        let nodes: Vec<Node> = names.iter().map(|n| node(artifact, n)).collect();
        let edges: Vec<Edge> = nodes
            .windows(2)
            .map(|pair| edge(scope.clone(), &pair[0], &pair[1]))
            .collect();
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: nodes.clone(),
                edges,
            })
            .await
            .expect("apply");
        nodes
    }

    #[tokio::test]
    async fn shortest_path_bounded_still_finds_the_correct_route_within_a_tight_budget() {
        let storage = store().await;
        let artifact = artifact();
        let nodes = chain_of_five(&storage, &artifact).await;
        let scope = Scope::Artifact(artifact.clone());

        // Exactly 5 nodes in the chain — a budget of 5 is tight but
        // sufficient, proving the bound isn't just "big enough to not
        // matter".
        let path = shortest_path_bounded(
            &storage,
            Some(scope),
            at1(),
            nodes[0].core.id.clone(),
            nodes[4].core.id.clone(),
            NonZeroU32::new(5).unwrap(),
            10,
        )
        .await
        .expect("shortest_path_bounded")
        .expect("a path exists within budget");
        assert_eq!(
            path,
            nodes.iter().map(|n| n.core.id.clone()).collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn shortest_path_bounded_reports_node_budget_exceeded_instead_of_a_silent_none() {
        let storage = store().await;
        let artifact = artifact();
        let nodes = chain_of_five(&storage, &artifact).await;
        let scope = Scope::Artifact(artifact.clone());

        // The target is 4 hops away but the budget only allows 2 nodes to
        // ever be visited — the search cannot conclude "unreachable", so it
        // must fail loudly rather than return `Ok(None)`.
        let err = shortest_path_bounded(
            &storage,
            Some(scope),
            at1(),
            nodes[0].core.id.clone(),
            nodes[4].core.id.clone(),
            NonZeroU32::new(2).unwrap(),
            10,
        )
        .await
        .expect_err("must report the truncation, not silently return None");
        assert!(matches!(
            err,
            SearchError::NodeBudgetExceeded { node_budget: 2 }
        ));
    }

    #[tokio::test]
    async fn shortest_path_bounded_reports_max_depth_exceeded_instead_of_a_silent_none() {
        let storage = store().await;
        let artifact = artifact();
        let nodes = chain_of_five(&storage, &artifact).await;
        let scope = Scope::Artifact(artifact.clone());

        // The target is 2 hops away but max_depth only allows 1 BFS round —
        // same "cannot conclude unreachable" loud-failure requirement as
        // the node-budget case, just bounding depth instead of breadth.
        let err = shortest_path_bounded(
            &storage,
            Some(scope),
            at1(),
            nodes[0].core.id.clone(),
            nodes[2].core.id.clone(),
            NonZeroU32::new(1_000).unwrap(),
            1,
        )
        .await
        .expect_err("must report the truncation, not silently return None");
        assert!(matches!(
            err,
            SearchError::MaxDepthExceeded { max_depth: 1 }
        ));
    }

    /// Temporal correctness: the ONLY route `a -> to` runs through a bridge node
    /// `mid` whose two edges (`a -> mid`, `mid -> to`) are minted at band 2. At a
    /// band-1 pin those edges are out-of-window, so `to` is genuinely
    /// unreachable; at band 2 the full route appears.
    #[tokio::test]
    async fn shortest_path_at_pin_n_does_not_cross_a_node_that_only_exists_at_n_plus_1() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        // Band 1: a and to exist but with NO connecting edge.
        let a = node(&artifact, "a.rs");
        let to = node(&artifact, "to.rs");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), to.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 1");
        // Band 2: the bridge `mid` + both edges that make `to` reachable.
        let two = Snapshot::committed(2).unwrap();
        let mid = node_at(&artifact, "mid.rs", two);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![mid.clone()],
                edges: vec![
                    edge_at(scope.clone(), &a, &mid, two),
                    edge_at(scope.clone(), &mid, &to, two),
                ],
            })
            .await
            .expect("apply band 2");

        let at_1 = shortest_path(
            &storage,
            Some(scope.clone()),
            at1(),
            a.core.id.clone(),
            to.core.id.clone(),
        )
        .await
        .expect("shortest_path at band 1");
        assert_eq!(
            at_1, None,
            "at band 1 the band-2 bridge is out-of-window, so `to` is unreachable"
        );

        let at_2 = shortest_path(
            &storage,
            Some(scope),
            SnapshotPredicate::at(two),
            a.core.id.clone(),
            to.core.id.clone(),
        )
        .await
        .expect("shortest_path at band 2")
        .expect("the full route exists at band 2");
        assert_eq!(at_2, vec![a.core.id, mid.core.id, to.core.id]);
    }

    /// The BACKWARD direction of the temporal contract: the bridge's
    /// node window CLOSES at band 2 while both incident edges stay OPEN — the
    /// shape storage declines to prevent write-side. The same fixture read at
    /// band 1 returns the route and at band 2 must return `None`, so the answer
    /// is decided by the endpoint's own window and not by the edge's.
    #[tokio::test]
    async fn shortest_path_does_not_route_through_an_endpoint_closed_at_the_pin() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let one = Snapshot::committed(1).unwrap();
        let two = Snapshot::committed(2).unwrap();

        let a = node(&artifact, "a.rs");
        let to = node(&artifact, "to.rs");
        let mut mid = node(&artifact, "mid.rs");
        mid.version = SnapshotWindow::open(one)
            .close(two)
            .expect("forward window");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), mid.clone(), to.clone()],
                edges: vec![
                    edge(scope.clone(), &a, &mid),
                    edge(scope.clone(), &mid, &to),
                ],
            })
            .await
            .expect("apply");

        let at_1 = shortest_path(
            &storage,
            Some(scope.clone()),
            at1(),
            a.core.id.clone(),
            to.core.id.clone(),
        )
        .await
        .expect("shortest_path at band 1")
        .expect("the bridge is in-window at band 1");
        assert_eq!(
            at_1,
            vec![a.core.id.clone(), mid.core.id, to.core.id.clone()],
            "before the endpoint closes the route is the only one there is"
        );

        let at_2 = shortest_path(
            &storage,
            Some(scope),
            SnapshotPredicate::at(two),
            a.core.id.clone(),
            to.core.id.clone(),
        )
        .await
        .expect("shortest_path at band 2");
        assert_eq!(
            at_2, None,
            "the bridge is absent at band 2 though its edges are still open"
        );
    }

    /// The DESTINATION position of the funnel: `to` itself is the absent
    /// endpoint, reached by an edge still open at the pin. Returning it would
    /// hand the caller a path ending in something that does not exist there.
    #[tokio::test]
    async fn shortest_path_does_not_return_a_destination_absent_at_the_pin() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let one = Snapshot::committed(1).unwrap();
        let two = Snapshot::committed(2).unwrap();

        let a = node(&artifact, "a.rs");
        let mut to = node(&artifact, "to.rs");
        to.version = SnapshotWindow::open(one)
            .close(two)
            .expect("forward window");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), to.clone()],
                edges: vec![edge(scope.clone(), &a, &to)],
            })
            .await
            .expect("apply");

        let at_2 = shortest_path(
            &storage,
            Some(scope),
            SnapshotPredicate::at(two),
            a.core.id.clone(),
            to.core.id.clone(),
        )
        .await
        .expect("shortest_path at band 2");
        assert_eq!(
            at_2, None,
            "the destination is absent at band 2 though the edge into it is open"
        );
    }

    /// The SEEDING position of the funnel: the search STARTS at an id absent at
    /// the pin. Its outgoing edge is still open, so an unchecked seed walks off
    /// a node that does not exist there.
    #[tokio::test]
    async fn shortest_path_from_an_origin_absent_at_the_pin_is_none() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let one = Snapshot::committed(1).unwrap();
        let two = Snapshot::committed(2).unwrap();

        let mut a = node(&artifact, "a.rs");
        a.version = SnapshotWindow::open(one)
            .close(two)
            .expect("forward window");
        let b = node(&artifact, "b.rs");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges: vec![edge(scope.clone(), &a, &b)],
            })
            .await
            .expect("apply");

        let at_2 = shortest_path(
            &storage,
            Some(scope),
            SnapshotPredicate::at(two),
            a.core.id.clone(),
            b.core.id.clone(),
        )
        .await
        .expect("shortest_path at band 2");
        assert_eq!(
            at_2, None,
            "a search cannot start from an id absent at the pin"
        );
    }

    /// A WORKING pin resolves the session's OWN in-flight overlay, so a node the
    /// session opened is a legitimate hop there — the arm that fails if the
    /// admission set drops working rows whenever any pin is supplied. The same
    /// route is absent at a committed pin, which is another caller's question.
    #[tokio::test]
    async fn shortest_path_at_a_working_pin_routes_through_the_sessions_own_node() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let working = Snapshot::working(1, 1).unwrap();

        let a = node(&artifact, "a.rs");
        let to = node(&artifact, "to.rs");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), to.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 1");

        let wip = node_at(&artifact, "wip.rs", working);
        storage
            .advance_working_set(vec![
                WorkingSetOp::Open(WorkingOpen { node: wip.clone() }),
                WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                    edge: edge_at(scope.clone(), &a, &wip, working),
                }),
                WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                    edge: edge_at(scope.clone(), &wip, &to, working),
                }),
            ])
            .await
            .expect("working open");

        let at_working = shortest_path(
            &storage,
            Some(scope.clone()),
            SnapshotPredicate::at(working),
            a.core.id.clone(),
            to.core.id.clone(),
        )
        .await
        .expect("shortest_path at the working pin")
        .expect("the session sees its own in-flight route");
        assert_eq!(
            at_working,
            vec![a.core.id.clone(), wip.core.id, to.core.id.clone()],
            "a working pin resolves the overlay it opened"
        );

        let at_committed = shortest_path(
            &storage,
            Some(scope),
            at1(),
            a.core.id.clone(),
            to.core.id.clone(),
        )
        .await
        .expect("shortest_path at the committed pin");
        assert_eq!(
            at_committed, None,
            "a committed pin never routes through another session's working row"
        );
    }

    /// The trivial case is RESOLVED, not exempted: `from == to` on an id absent
    /// at the pin is the same leak as an interior hop, so it answers `None`,
    /// while its open-id sibling above still answers the one-element path.
    #[tokio::test]
    async fn shortest_path_from_a_node_to_itself_is_none_when_it_is_absent_at_the_pin() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let one = Snapshot::committed(1).unwrap();
        let two = Snapshot::committed(2).unwrap();

        let mut a = node(&artifact, "a.rs");
        a.version = SnapshotWindow::open(one)
            .close(two)
            .expect("forward window");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let present = shortest_path(
            &storage,
            Some(scope.clone()),
            at1(),
            a.core.id.clone(),
            a.core.id.clone(),
        )
        .await
        .expect("shortest_path at band 1")
        .expect("an in-window id still answers trivially");
        assert_eq!(present, vec![a.core.id.clone()]);

        let absent = shortest_path(
            &storage,
            Some(scope),
            SnapshotPredicate::at(two),
            a.core.id.clone(),
            a.core.id.clone(),
        )
        .await
        .expect("shortest_path at band 2");
        assert_eq!(
            absent, None,
            "answering a one-element path here would be a fresh instance of the leak"
        );
    }

    /// Budget counts nodes the search ENTERS, and a filtered-out endpoint is
    /// never entered: the `a -> b -> c` route fits a budget of 3 even though a
    /// fourth, absent endpoint hangs off `a`. Counting it would turn a findable
    /// path into a `NodeBudgetExceeded`.
    #[tokio::test]
    async fn a_filtered_out_endpoint_does_not_consume_node_budget() {
        let storage = store().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let one = Snapshot::committed(1).unwrap();
        let two = Snapshot::committed(2).unwrap();

        let a = node(&artifact, "a.rs");
        let b = node(&artifact, "b.rs");
        let c = node(&artifact, "c.rs");
        let mut ghost = node(&artifact, "ghost.rs");
        ghost.version = SnapshotWindow::open(one)
            .close(two)
            .expect("forward window");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone(), c.clone(), ghost.clone()],
                edges: vec![
                    edge(scope.clone(), &a, &b),
                    edge(scope.clone(), &b, &c),
                    edge(scope.clone(), &a, &ghost),
                ],
            })
            .await
            .expect("apply");

        let path = shortest_path_bounded(
            &storage,
            Some(scope),
            SnapshotPredicate::at(two),
            a.core.id.clone(),
            c.core.id.clone(),
            NonZeroU32::new(3).unwrap(),
            10,
        )
        .await
        .expect("the absent endpoint must not spend budget")
        .expect("a path exists within budget");
        assert_eq!(path, vec![a.core.id, b.core.id, c.core.id]);
    }
}
