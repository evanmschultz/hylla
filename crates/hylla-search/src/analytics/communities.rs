//! [`communities`] — topological community detection over the corpus graph at
//! one pin: the hierarchical map equation ([`mapeq::detect`], DL-309) run on
//! the weighted [`community_projection`].
//!
//! Computed on demand and stored nowhere, so a result is always the graph at
//! the pin it names and there is no second copy to go stale.
//!
//! The weights are the shipped definition unless the caller passes an
//! override, and the result reports the weights it ran with and which labels
//! the override changed, so two results are comparable only when their
//! weights are.

use std::collections::BTreeMap;

use hylla_model::{NodeId, Scope, SnapshotPredicate};
use hylla_storage::Storage;
use serde::Serialize;

use crate::analytics::community_projection::{
    CommunityError, DroppedRows, EdgeKindWeights, community_projection,
};

/// One community: a leaf holding nodes, or an internal community holding
/// sub-communities. Members ascend by id and children by their smallest
/// member, so equal partitions serialize to equal bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Community {
    /// Nodes grouped with nothing finer inside.
    Leaf(Vec<NodeId>),
    /// Sub-communities.
    Internal(Vec<Community>),
}

impl Community {
    fn from_module(module: &mapeq::Module<NodeId>) -> Self {
        match module {
            mapeq::Module::Leaf(ids) => Self::Leaf(ids.clone()),
            mapeq::Module::Internal(children) => {
                Self::Internal(children.iter().map(Self::from_module).collect())
            }
        }
    }
}

/// The community hierarchy at one pin, with what it was computed from.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Communities {
    /// Top-level communities. Every node present at the pin sits in exactly
    /// one leaf; a node with no positively weighted edge is its own leaf.
    pub communities: Vec<Community>,
    /// Nodes present at the pin.
    pub node_count: usize,
    /// Node pairs with a positive summed weight.
    pub edge_count: usize,
    /// Rows read at the pin and left out of detection, by reason.
    pub dropped: DroppedRows,
    /// The weight each edge label ran with, ascending by label.
    pub weights: BTreeMap<String, f64>,
    /// Labels whose weight came from the caller's override, ascending.
    pub overridden: Vec<String>,
}

/// Detects communities in `scope` (every scope when `None`) at `at` (`None`
/// is HEAD: open windows only), weighting edges by the shipped definition
/// with `overrides` applied label by label.
///
/// # Errors
/// Every [`community_projection`] error; [`CommunityError::ShippedDefinition`]
/// when the shipped weights do not parse;
/// [`CommunityError::UnknownOverrideLabels`] when an override names a label
/// that neither the shipped weights nor any eligible row carries;
/// [`CommunityError::NoFlow`] when no pair carries positive weight;
/// [`CommunityError::NonFiniteStrength`] or [`CommunityError::NonFiniteTotal`]
/// when the weights overflow a node's degree or the graph's total;
/// [`CommunityError::Graph`] or [`CommunityError::Tree`] when detection
/// refuses what the projection built.
pub async fn communities(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: Option<SnapshotPredicate>,
    overrides: Option<&EdgeKindWeights>,
) -> Result<Communities, CommunityError> {
    let shipped = EdgeKindWeights::shipped()?;
    let (weights, overridden): (EdgeKindWeights, Vec<String>) = match overrides {
        Some(o) => (
            shipped.overridden_by(o),
            o.as_map().keys().cloned().collect(),
        ),
        None => (shipped.clone(), Vec::new()),
    };

    let projection = community_projection(storage, scope, at, &weights).await?;
    let unknown: Vec<String> = overridden
        .iter()
        .filter(|l| shipped.weight(l).is_none() && projection.labels.binary_search(l).is_err())
        .cloned()
        .collect();
    if !unknown.is_empty() {
        return Err(CommunityError::UnknownOverrideLabels { labels: unknown });
    }
    let node_count = projection.nodes.len();
    let edge_count = projection.edges.len();
    if projection.edges.is_empty() {
        return Err(CommunityError::NoFlow {
            nodes: node_count,
            dropped: projection.dropped,
        });
    }

    let mut edges = Vec::with_capacity(edge_count);
    for e in projection.edges {
        let weight = mapeq::Weight::new(e.weight).map_err(|_| CommunityError::NonFiniteWeight {
            a: e.a.clone(),
            b: e.b.clone(),
        })?;
        edges.push((e.a, e.b, weight));
    }
    let graph = mapeq::Graph::build(projection.nodes, edges).map_err(|e| match e {
        mapeq::GraphError::NonFinitePairSum { a, b } => CommunityError::NonFiniteWeight { a, b },
        mapeq::GraphError::NonFiniteStrength { key } => {
            CommunityError::NonFiniteStrength { node: key }
        }
        mapeq::GraphError::NonFiniteTotal => CommunityError::NonFiniteTotal,
        other @ (mapeq::GraphError::DuplicateNode { .. }
        | mapeq::GraphError::UnknownEndpoint { .. }
        | mapeq::GraphError::SelfLink { .. }) => CommunityError::Graph(other),
    })?;
    let tree = mapeq::detect(&graph).map_err(|e| match e {
        mapeq::TreeError::NoFlow => CommunityError::NoFlow {
            nodes: node_count,
            dropped: projection.dropped,
        },
        other => CommunityError::Tree(other),
    })?;

    Ok(Communities {
        communities: tree.children().iter().map(Community::from_module).collect(),
        node_count,
        edge_count,
        dropped: projection.dropped,
        weights: weights.as_map().clone(),
        overridden,
    })
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Snapshot, SnapshotWindow,
    };
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn committed(n: i64) -> Snapshot {
        Snapshot::committed(n).unwrap()
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/communities-fixture", "main").unwrap()
    }

    fn scope() -> Scope {
        Scope::Artifact(artifact())
    }

    fn node(segment: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact()).segment(segment).build(),
                scope: scope(),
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
            version: SnapshotWindow::open(committed(1)),
            enrichment: None,
        }
    }

    /// `contains` builds a containment row; every other label a `depends_on`
    /// verb.
    fn edge(from: &Node, to: &Node, label: &str) -> Edge {
        let (edge_family, relation_kind) = if label == "contains" {
            (EdgeFamily::Contains, None)
        } else {
            (EdgeFamily::DependsOn, Some(label.into()))
        };
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family,
            relation_kind,
            scope: scope(),
            algo_provenance: "fixture@0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(committed(1)),
        }
    }

    fn id(n: &Node) -> NodeId {
        n.core.id.clone()
    }

    fn sorted(nodes: &[&Node]) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = nodes.iter().map(|n| id(n)).collect();
        out.sort();
        out
    }

    struct Planted {
        storage: SqliteStorage,
        a: [Node; 3],
        b: [Node; 3],
        lone: Node,
    }

    /// Two triangles, one joined by `calls` and one by `imports`, bridged by a
    /// single `references` row, plus a node with no edge. Every label here has
    /// a shipped weight.
    async fn planted(extra: impl FnOnce(&[Node; 3], &[Node; 3]) -> Vec<Edge>) -> Planted {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let a = [node("a1"), node("a2"), node("a3")];
        let b = [node("b1"), node("b2"), node("b3")];
        let lone = node("lone");
        let mut edges = vec![
            edge(&a[0], &a[1], "calls"),
            edge(&a[1], &a[2], "calls"),
            edge(&a[0], &a[2], "calls"),
            edge(&b[0], &b[1], "imports"),
            edge(&b[1], &b[2], "imports"),
            edge(&b[0], &b[2], "imports"),
            edge(&a[2], &b[0], "references"),
        ];
        edges.extend(extra(&a, &b));
        let mut nodes: Vec<Node> = a.iter().chain(b.iter()).cloned().collect();
        nodes.push(lone.clone());
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("apply planted graph");
        Planted {
            storage,
            a,
            b,
            lone,
        }
    }

    fn weights(pairs: &[(&str, f64)]) -> EdgeKindWeights {
        EdgeKindWeights::new(pairs.iter().map(|(l, w)| ((*l).to_owned(), *w)).collect())
            .expect("valid override")
    }

    fn leaf_of<'a>(communities: &'a [Community], target: &NodeId) -> Option<&'a Vec<NodeId>> {
        communities.iter().find_map(|c| match c {
            Community::Leaf(ids) => ids.contains(target).then_some(ids),
            Community::Internal(children) => leaf_of(children, target),
        })
    }

    fn members(communities: &[Community], out: &mut Vec<NodeId>) {
        for c in communities {
            match c {
                Community::Leaf(ids) => out.extend(ids.iter().cloned()),
                Community::Internal(children) => members(children, out),
            }
        }
    }

    /// Relations the artifact itself states: each must carry positive weight.
    /// Labels are read from the writers' own constants where a light crate
    /// owns them. `hylla-ingest` owns the rename and retraction verbs and is
    /// far too heavy a dev-dependency for this crate, so those are spelled
    /// here, as is `cites`, the verb `EdgeFamily::DependsOn` names for papers.
    fn shipped_relations() -> Vec<&'static str> {
        let mut out: Vec<&str> = [EdgeFamily::Contains, EdgeFamily::DefinesValueOf]
            .iter()
            .map(EdgeFamily::as_str)
            .collect();
        out.extend(hylla_model::DEPENDENCY_VERBS);
        out.push(hylla_model::edge::ANNOTATES_VERB);
        out.push(hylla_deps::nav::DEPENDS_ON_KIND);
        out.extend(["cites", "retracts", "corrects", "concern", "reinstates"]);
        out
    }

    /// Rows layered over the artifact rather than stated by it: each must be
    /// weighed, at 0.0, so detection runs on the corpus's own topology.
    fn shipped_overlays() -> Vec<&'static str> {
        vec![
            "renamed-to",
            crate::analytics::concept_group::EXPRESSES_EDGE_KIND,
            hylla_concept::mint::ALIAS_OF,
            hylla_concept::handlers::link::ANALOGOUS_TO,
            hylla_concept::handlers::link::ANALOGOUS_TO_CANDIDATE,
            hylla_checks::sarif_ingest::FLAGS_EDGE_KIND,
            hylla_deps::join::FLAGS_EDGE_KIND,
        ]
    }

    /// Detection refuses an unweighed label, so a label shipped code writes
    /// with no shipped weight makes every corpus holding it need a
    /// declaration first. The key set is compared exactly, so a missing,
    /// misspelled or stale key fails here rather than in a user's corpus.
    #[test]
    fn the_shipped_weights_weigh_exactly_the_labels_shipped_code_writes() {
        let shipped = EdgeKindWeights::shipped().expect("the shipped definition parses");

        let unweighed: Vec<&str> = shipped_relations()
            .into_iter()
            .filter(|label| shipped.weight(label).is_none_or(|w| w <= 0.0))
            .collect();
        assert!(
            unweighed.is_empty(),
            "no positive shipped weight: {unweighed:?}"
        );

        let not_zero: Vec<&str> = shipped_overlays()
            .into_iter()
            .filter(|label| shipped.weight(label) != Some(0.0))
            .collect();
        assert!(not_zero.is_empty(), "no zero shipped weight: {not_zero:?}");

        let mut want: Vec<&str> = shipped_relations();
        want.extend(shipped_overlays());
        want.sort_unstable();
        want.dedup();
        let got: Vec<&str> = shipped.as_map().keys().map(String::as_str).collect();
        assert_eq!(
            got, want,
            "shipped keys against the labels shipped code writes"
        );
    }

    /// No declaration is needed: the shipped weights split the two triangles,
    /// the edgeless node is its own community, and every present node is in
    /// exactly one leaf.
    #[tokio::test]
    async fn with_no_override_the_shipped_weights_detect_the_planted_communities() {
        let p = planted(|_, _| Vec::new()).await;
        let got = communities(&p.storage, Some(scope()), None, None)
            .await
            .expect("detection with shipped weights");

        assert_eq!(
            got.communities,
            vec![
                Community::Leaf(sorted(&[&p.a[0], &p.a[1], &p.a[2]])),
                Community::Leaf(sorted(&[&p.b[0], &p.b[1], &p.b[2]])),
                Community::Leaf(vec![id(&p.lone)]),
            ]
        );
        assert_eq!((got.node_count, got.edge_count), (7, 7));
        assert_eq!(
            &got.weights,
            EdgeKindWeights::shipped().unwrap().as_map(),
            "the weights reported are the shipped ones"
        );
        assert!(got.overridden.is_empty());

        let mut all = Vec::new();
        members(&got.communities, &mut all);
        all.sort();
        let mut want = sorted(&[&p.a[0], &p.a[1], &p.a[2], &p.b[0], &p.b[1], &p.b[2]]);
        want.push(id(&p.lone));
        want.sort();
        assert_eq!(all, want, "every node once, none twice");
    }

    /// Zeroing `calls` leaves the first triangle without internal weight, so
    /// its two unbridged nodes stand alone; `imports` keeps its shipped weight
    /// and the second triangle stays whole. The result names what changed.
    #[tokio::test]
    async fn an_override_changes_only_the_labels_it_names() {
        let p = planted(|_, _| Vec::new()).await;
        let got = communities(
            &p.storage,
            Some(scope()),
            None,
            Some(&weights(&[("calls", 0.0)])),
        )
        .await
        .expect("detection with an override");

        assert_eq!(got.overridden, vec!["calls".to_owned()]);
        assert_eq!(got.weights.get("calls"), Some(&0.0));
        let shipped = EdgeKindWeights::shipped().unwrap();
        for (label, w) in shipped.as_map() {
            if label != "calls" {
                assert_eq!(got.weights.get(label), Some(w), "{label} keeps its weight");
            }
        }
        assert_eq!(got.dropped.zero_weight, 3);
        assert_eq!(
            leaf_of(&got.communities, &id(&p.a[0])),
            Some(&vec![id(&p.a[0])])
        );
        assert_eq!(
            leaf_of(&got.communities, &id(&p.a[1])),
            Some(&vec![id(&p.a[1])])
        );
        let b_leaf = leaf_of(&got.communities, &id(&p.b[1])).expect("b2 placed");
        for n in &p.b {
            assert!(
                b_leaf.contains(&id(n)),
                "{} stays with its triangle",
                n.core.name
            );
        }
    }

    /// A kind with no shipped weight is refused by name rather than guessed;
    /// an override that weighs it is all it takes.
    #[tokio::test]
    async fn an_edge_kind_with_no_weight_is_refused_until_an_override_weighs_it() {
        let p = planted(|a, b| vec![edge(&a[0], &b[2], "mentions")]).await;
        match communities(&p.storage, Some(scope()), None, None).await {
            Err(CommunityError::UndeclaredEdgeKinds { labels }) => {
                assert_eq!(labels, vec!["mentions".to_owned()]);
            }
            other => panic!("expected UndeclaredEdgeKinds, got {other:?}"),
        }
        let got = communities(
            &p.storage,
            Some(scope()),
            None,
            Some(&weights(&[("mentions", 1.0)])),
        )
        .await
        .expect("the override weighs the new kind");
        assert_eq!(got.weights.get("mentions"), Some(&1.0));
        assert_eq!(got.overridden, vec!["mentions".to_owned()]);
    }

    /// A recursive call is dropped and counted before detection, which refuses
    /// self links outright (DL-402 item 3).
    #[tokio::test]
    async fn a_self_link_never_reaches_detection() {
        let p = planted(|a, _| vec![edge(&a[0], &a[0], "calls")]).await;
        let got = communities(&p.storage, Some(scope()), None, None)
            .await
            .expect("a self link must drop, not reach mapeq");
        assert_eq!(got.dropped.self_link, 1);
        assert_eq!(
            leaf_of(&got.communities, &id(&p.a[0])),
            Some(&sorted(&[&p.a[0], &p.a[1], &p.a[2]]))
        );
    }

    /// Only zero-weight rows: nothing to partition, refused with the counts.
    #[tokio::test]
    async fn a_graph_with_no_positive_weight_is_refused_naming_its_size() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let (x, y, z) = (node("x"), node("y"), node("z"));
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes: vec![x.clone(), y.clone(), z],
                edges: vec![edge(&x, &y, "renamed-to")],
            })
            .await
            .expect("apply");
        match communities(&storage, Some(scope()), None, None).await {
            Err(CommunityError::NoFlow { nodes, dropped }) => {
                assert_eq!(nodes, 3);
                assert_eq!(
                    dropped,
                    DroppedRows {
                        zero_weight: 1,
                        ..DroppedRows::default()
                    }
                );
            }
            other => panic!("expected NoFlow, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_range_pin_is_refused() {
        let p = planted(|_, _| Vec::new()).await;
        let err = communities(
            &p.storage,
            Some(scope()),
            Some(SnapshotPredicate::AtOrBefore(committed(1))),
            None,
        )
        .await
        .expect_err("a range pin must refuse");
        assert!(
            matches!(
                err,
                CommunityError::RangePin {
                    parameter: "at",
                    ..
                }
            ),
            "{err:?}"
        );
    }

    /// A finding's `flags` row and a demoted analogy candidate are written by
    /// shipped code into the scopes detection reads, so detection must run on
    /// them with no declaration.
    #[tokio::test]
    async fn labels_shipped_code_writes_need_no_override() {
        let p = planted(|a, b| {
            vec![
                edge(&a[0], &b[2], "flags"),
                edge(&a[1], &b[1], "analogous-to-candidate"),
            ]
        })
        .await;
        let got = communities(&p.storage, Some(scope()), None, None)
            .await
            .expect("every label shipped code writes carries a shipped weight");
        assert!(got.overridden.is_empty());
    }

    /// A misspelled override would otherwise run with the real label at its
    /// shipped weight while reporting the misspelling as applied.
    #[tokio::test]
    async fn an_override_naming_a_label_nothing_carries_is_refused() {
        let p = planted(|_, _| Vec::new()).await;
        match communities(
            &p.storage,
            Some(scope()),
            None,
            Some(&weights(&[("call", 0.0), ("calls", 0.0), ("zeta", 1.0)])),
        )
        .await
        {
            Err(CommunityError::UnknownOverrideLabels { labels }) => {
                assert_eq!(labels, vec!["call".to_owned(), "zeta".to_owned()]);
            }
            other => panic!("expected UnknownOverrideLabels, got {other:?}"),
        }

        // A shipped label the graph does not carry is a valid override: one
        // set of weights can serve many corpora.
        let got = communities(
            &p.storage,
            Some(scope()),
            None,
            Some(&weights(&[("cites", 0.5)])),
        )
        .await
        .expect("a shipped label is always a known override");
        assert_eq!(got.overridden, vec!["cites".to_owned()]);
    }

    /// A validated weight large enough to overflow a node's weighted degree
    /// is a property of the weights in use, never a broken projection. Each
    /// `calls` pair holds 1e308, but `a1` sits in two of them.
    #[tokio::test]
    async fn an_overflowing_degree_is_reported_as_the_weights_fault() {
        let p = planted(|_, _| Vec::new()).await;
        match communities(
            &p.storage,
            Some(scope()),
            None,
            Some(&weights(&[("calls", 1e308)])),
        )
        .await
        {
            Err(CommunityError::NonFiniteStrength { node }) => assert_eq!(node, id(&p.a[0])),
            other => panic!("expected NonFiniteStrength, got {other:?}"),
        }
    }

    /// The bridge alone holds 1e308: both its endpoints' degrees stay finite,
    /// but the total counts it twice.
    #[tokio::test]
    async fn an_overflowing_total_is_reported_as_the_weights_fault() {
        let p = planted(|_, _| Vec::new()).await;
        match communities(
            &p.storage,
            Some(scope()),
            None,
            Some(&weights(&[("references", 1e308)])),
        )
        .await
        {
            Err(CommunityError::NonFiniteTotal) => {}
            other => panic!("expected NonFiniteTotal, got {other:?}"),
        }
    }

    /// Two groups of three 5-cliques: inside a group each pair of cliques
    /// shares one edge, and the groups share one edge. Detection nests the
    /// cliques under their group, and every level ascends by smallest member.
    #[tokio::test]
    async fn a_nested_graph_yields_internal_communities_in_canonical_order() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let n: Vec<Node> = (0..30).map(|i| node(&format!("n{i:02}"))).collect();
        let mut edges = Vec::new();
        for c in 0..6 {
            for x in 0..5 {
                for y in x + 1..5 {
                    edges.push(edge(&n[c * 5 + x], &n[c * 5 + y], "calls"));
                }
            }
        }
        for group in 0..2 {
            for x in 0..3 {
                for y in x + 1..3 {
                    let (cx, cy) = (group * 3 + x, group * 3 + y);
                    edges.push(edge(&n[cx * 5], &n[cy * 5 + 4], "calls"));
                }
            }
        }
        edges.push(edge(&n[0], &n[29], "calls"));
        storage
            .apply(ChangeSet {
                scope: scope(),
                evict_file_paths: Vec::new(),
                nodes: n.clone(),
                edges,
            })
            .await
            .expect("apply nested graph");

        let got = communities(&storage, Some(scope()), None, None)
            .await
            .expect("detection");
        let clique = |c: usize| Community::Leaf(n[c * 5..c * 5 + 5].iter().map(id).collect());
        assert_eq!(
            got.communities,
            vec![
                Community::Internal((0..3).map(clique).collect()),
                Community::Internal((3..6).map(clique).collect()),
            ]
        );
    }

    #[tokio::test]
    async fn two_reads_serialize_to_identical_bytes() {
        let p = planted(|_, _| Vec::new()).await;
        let pin = Some(SnapshotPredicate::at(committed(1)));
        let first = communities(&p.storage, Some(scope()), pin, None)
            .await
            .expect("first");
        let second = communities(&p.storage, Some(scope()), pin, None)
            .await
            .expect("second");
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap()
        );
    }
}
