//! [`community_projection`] — the corpus graph at one pin as the undirected
//! weighted edge list community detection consumes.
//!
//! What an edge kind WEIGHS is the user's declaration ([`EdgeKindWeights`]),
//! never a compiled taxonomy: no candidate objective resolves a graph mixing
//! containment, imports and semantic edges, so the projection holds no label
//! name and no fallback weight. A kind the graph carries and the declaration
//! omits is refused, naming it.
//!
//! A node participates when its window is open at the pin in the queried
//! scope and it is a graph member rather than a row the graph keeps about
//! itself ([`NON_MEMBER_KINDS`]). An edge row participates when its own window
//! is open AND both endpoints participate — storage retires nodes and edges
//! independently, so an open edge onto a retired endpoint is
//! read-side-defended here as in every analytics projection, and an edge onto
//! a non-member drops with it.
//!
//! The pin is ONE instant. A range comparator selects every historical row by
//! `version_start`, so it would resurrect retired nodes and sum one weight per
//! re-stated edge; it is refused, never answered.
//!
//! A self-edge (a recursive `calls`) has no flow meaning the detector will
//! invent, so the declaration also says how to treat one
//! ([`SelfLinkTreatment`]), with no default.
//!
//! Every row left out is counted by reason ([`DroppedRows`]), so a small
//! result can never pass for a small graph.
//!
//! Output is a function of the graph alone, never of read order: nodes and
//! pairs ascend by stable path-derived id, and rows are sorted before their
//! weights are summed, so float accumulation order is fixed too.

use std::collections::{BTreeMap, BTreeSet};

use futures::StreamExt;
use hylla_model::{EdgeQuery, NodeId, Scope, SnapshotPredicate};
use hylla_storage::Storage;
use serde::{Deserialize, Serialize};

use crate::SearchError;
use crate::analytics::endpoint::open_node_labels;

/// Node kinds that are rows the graph keeps about itself, never units of the
/// artifact, so they are never community members. A slot anchor is the
/// rename registry's per-node shadow, minted beside every real node; an
/// import target is a stub for an uningested dependency — it has no producer,
/// but a corpus written before that may still hold one, and an absent
/// dependency is data on its dependant, never a node.
const NON_MEMBER_KINDS: &[&str] = &[hylla_model::node::SLOT_ANCHOR_KIND, "code.ImportTarget"];

/// Failures of a community projection. Label lists ascend so the same bad
/// declaration always names the same labels in the same order.
#[derive(Debug, thiserror::Error)]
pub enum CommunityError {
    /// The pin is a range comparator. A projection is the graph at ONE
    /// instant; a range yields every historical row, so answering it would
    /// return retired nodes and multiply re-stated edge weights.
    #[error(
        "parameter `{parameter}` must pin one instant (At) or be absent; refused: {predicate:?}"
    )]
    RangePin {
        /// The refused parameter's name.
        parameter: &'static str,
        /// The predicate as received.
        predicate: SnapshotPredicate,
    },
    /// Declared weights that are negative or not finite: a flow weight must be
    /// a non-negative real, and a silent clamp would change what was declared.
    #[error("edge-kind weights must be finite and non-negative; invalid: {labels:?}")]
    InvalidWeight {
        /// Every offending label, ascending.
        labels: Vec<String>,
    },
    /// Edge kinds present among eligible edges with no declared weight.
    #[error("edge kinds carry no declared weight: {labels:?}")]
    UndeclaredEdgeKinds {
        /// Every undeclared label, ascending.
        labels: Vec<String>,
    },
    /// A pair's summed weight overflowed to infinity; the downstream flow
    /// model cannot represent it and must not see a clamped substitute.
    #[error("summed weight of pair ({a}, {b}) is not finite")]
    NonFiniteWeight {
        /// Lesser endpoint id.
        a: NodeId,
        /// Greater endpoint id.
        b: NodeId,
    },
    /// Self-edges under [`SelfLinkTreatment::Refuse`].
    #[error("self-edges refused by the declaration: {links:?}")]
    SelfLinks {
        /// Every distinct node and edge kind, ascending.
        links: Vec<SelfLink>,
    },
    /// The storage read failed.
    #[error(transparent)]
    Search(#[from] SearchError),
}

/// One refused self-edge: the node and the edge kind it carries.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct SelfLink {
    /// The node linking to itself.
    pub node: NodeId,
    /// The edge kind of the self row.
    pub label: String,
}

/// What a self-edge means to the projection. Declared, never defaulted: the
/// detector refuses self links, so any choice here is the user's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SelfLinkTreatment {
    /// Fail the projection, naming every self-edge.
    Refuse,
    /// Leave self-edges out and count them in [`DroppedRows::self_link`].
    Drop,
}

/// A user declaration: edge label ([`hylla_model::Edge::label`], the key
/// `graph_stats` reports under `edges_by_kind`) to weight, plus the
/// self-edge treatment.
///
/// No `Default`, no public field, and every serde field required:
/// [`EdgeKindWeights::new`] is the only route in, so an invalid weight or a
/// missing treatment cannot reach a projection.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "Declaration")]
pub struct EdgeKindWeights {
    by_label: BTreeMap<String, f64>,
    self_links: SelfLinkTreatment,
}

/// Wire shape of [`EdgeKindWeights`]; routes parsing through validation.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Declaration {
    weights: BTreeMap<String, f64>,
    self_links: SelfLinkTreatment,
}

impl TryFrom<Declaration> for EdgeKindWeights {
    type Error = CommunityError;

    fn try_from(d: Declaration) -> Result<Self, Self::Error> {
        Self::new(d.weights, d.self_links)
    }
}

impl EdgeKindWeights {
    /// Validates every entry before accepting any.
    ///
    /// # Errors
    /// [`CommunityError::InvalidWeight`] naming every negative or non-finite
    /// entry.
    pub fn new(
        declared: BTreeMap<String, f64>,
        self_links: SelfLinkTreatment,
    ) -> Result<Self, CommunityError> {
        let labels: Vec<String> = declared
            .iter()
            .filter(|(_, w)| !w.is_finite() || **w < 0.0)
            .map(|(label, _)| label.clone())
            .collect();
        if !labels.is_empty() {
            return Err(CommunityError::InvalidWeight { labels });
        }
        Ok(Self {
            by_label: declared,
            self_links,
        })
    }

    /// The declared weight, or `None` when the label was not declared — never
    /// a compiled fallback.
    #[must_use]
    pub fn weight(&self, label: &str) -> Option<f64> {
        self.by_label.get(label).copied()
    }

    /// The declared self-edge treatment.
    #[must_use]
    pub fn self_links(&self) -> SelfLinkTreatment {
        self.self_links
    }
}

/// Rows read at the pin and left out of [`CommunityProjection::edges`], by
/// reason. Each row counts once, under the first reason that applies in field
/// order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct DroppedRows {
    /// An endpoint is an open node that is not a graph member
    /// ([`NON_MEMBER_KINDS`]).
    pub non_member_endpoint: u64,
    /// An endpoint is no open node in the queried scope: retired, in another
    /// scope, or never minted (a dangling alias).
    pub endpoint_not_open: u64,
    /// Both endpoints are one member, under [`SelfLinkTreatment::Drop`].
    pub self_link: u64,
    /// The row's pair sums to zero declared weight.
    pub zero_weight: u64,
}

/// One undirected pair and its summed declared weight; `a <= b`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WeightedEdge {
    /// Lesser endpoint id.
    pub a: NodeId,
    /// Greater endpoint id; never equal to `a`.
    pub b: NodeId,
    /// Sum of the declared weights of every eligible row between the two,
    /// in either direction. Always finite and strictly positive.
    pub weight: f64,
}

/// The weighted graph at one pin.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CommunityProjection {
    /// Every present node, ascending — including nodes left with no positive
    /// pair, which remain singleton candidates.
    pub nodes: Vec<NodeId>,
    /// Pairs with a strictly positive summed weight, ascending by `(a, b)`.
    pub edges: Vec<WeightedEdge>,
    /// Rows left out of `edges`, by reason.
    pub dropped: DroppedRows,
}

/// An eligible edge row: its endpoints and label. Confidence and veracity are
/// deliberately absent — only the declaration decides a weight.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Row {
    from: NodeId,
    to: NodeId,
    label: String,
}

/// Projects `scope` (every scope when `None`) at `at` into a
/// [`CommunityProjection`] weighted by `weights`.
///
/// `at: None` is HEAD — open windows only. A version or git pin resolves to a
/// snapshot before it reaches storage, so it arrives here as `Some`.
///
/// Both streams drain to completion; nothing is paged, so nothing is
/// truncated and there is no partial result to report.
///
/// # Errors
/// [`CommunityError::RangePin`] before any read when `at` is a range
/// comparator; [`CommunityError::SelfLinks`] when a member carries a self-edge
/// under [`SelfLinkTreatment::Refuse`];
/// [`CommunityError::UndeclaredEdgeKinds`] when an eligible row's
/// label is not declared; [`CommunityError::NonFiniteWeight`] when a pair's
/// sum overflows; [`CommunityError::Search`] on a storage failure.
pub async fn community_projection(
    storage: &dyn Storage,
    scope: Option<Scope>,
    at: Option<SnapshotPredicate>,
    weights: &EdgeKindWeights,
) -> Result<CommunityProjection, CommunityError> {
    // No wildcard: a new comparator must be classified here before it compiles.
    match at {
        None | Some(SnapshotPredicate::At(_)) => {}
        Some(
            predicate @ (SnapshotPredicate::Before(_)
            | SnapshotPredicate::AtOrBefore(_)
            | SnapshotPredicate::After(_)
            | SnapshotPredicate::AtOrAfter(_)),
        ) => {
            return Err(CommunityError::RangePin {
                parameter: "at",
                predicate,
            });
        }
    }

    let mut nodes = BTreeSet::new();
    let mut non_members = BTreeSet::new();
    for (id, label) in open_node_labels(storage, scope.clone(), at).await? {
        if NON_MEMBER_KINDS.contains(&label.kind.as_str()) {
            non_members.insert(id);
        } else {
            nodes.insert(id);
        }
    }

    let mut stream = storage.edges(EdgeQuery {
        scope,
        snapshot: at,
        ..Default::default()
    });
    let mut rows = Vec::new();
    let mut dropped = DroppedRows::default();
    while let Some(edge) = stream.next().await {
        let edge = edge.map_err(SearchError::from)?;
        if nodes.contains(&edge.from) && nodes.contains(&edge.to) {
            rows.push(Row {
                label: edge.label().to_owned(),
                from: edge.from,
                to: edge.to,
            });
        } else if non_members.contains(&edge.from) || non_members.contains(&edge.to) {
            dropped.non_member_endpoint += 1;
        } else {
            dropped.endpoint_not_open += 1;
        }
    }

    project(nodes, rows, weights, dropped)
}

/// Pure half of [`community_projection`], separated so read-order
/// independence is testable on permuted input. `dropped` carries the counts
/// of rows already left out by endpoint.
fn project(
    nodes: BTreeSet<NodeId>,
    mut rows: Vec<Row>,
    weights: &EdgeKindWeights,
    mut dropped: DroppedRows,
) -> Result<CommunityProjection, CommunityError> {
    for row in &mut rows {
        if row.to < row.from {
            std::mem::swap(&mut row.from, &mut row.to);
        }
    }
    rows.sort_unstable();

    // Before weight lookup: a self-edge is settled by its treatment, so its
    // label needs no declared weight.
    let (self_rows, rows): (Vec<Row>, Vec<Row>) = rows.into_iter().partition(|r| r.from == r.to);
    if !self_rows.is_empty() {
        match weights.self_links() {
            SelfLinkTreatment::Drop => dropped.self_link += self_rows.len() as u64,
            SelfLinkTreatment::Refuse => {
                let links: BTreeSet<SelfLink> = self_rows
                    .into_iter()
                    .map(|r| SelfLink {
                        node: r.from,
                        label: r.label,
                    })
                    .collect();
                return Err(CommunityError::SelfLinks {
                    links: links.into_iter().collect(),
                });
            }
        }
    }

    let mut undeclared = BTreeSet::new();
    let mut sums: BTreeMap<(NodeId, NodeId), (f64, u64)> = BTreeMap::new();
    for row in rows {
        match weights.weight(&row.label) {
            Some(w) => {
                let (sum, count) = sums.entry((row.from, row.to)).or_insert((0.0, 0));
                *sum += w;
                *count += 1;
            }
            None => {
                undeclared.insert(row.label);
            }
        }
    }
    if !undeclared.is_empty() {
        return Err(CommunityError::UndeclaredEdgeKinds {
            labels: undeclared.into_iter().collect(),
        });
    }

    let mut edges = Vec::with_capacity(sums.len());
    for ((a, b), (weight, count)) in sums {
        if !weight.is_finite() {
            return Err(CommunityError::NonFiniteWeight { a, b });
        }
        if weight > 0.0 {
            edges.push(WeightedEdge { a, b, weight });
        } else {
            dropped.zero_weight += count;
        }
    }

    Ok(CommunityProjection {
        nodes: nodes.into_iter().collect(),
        edges,
        dropped,
    })
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;

    fn committed(n: i64) -> Snapshot {
        Snapshot::committed(n).unwrap()
    }

    fn pin(n: i64) -> Option<SnapshotPredicate> {
        Some(SnapshotPredicate::at(committed(n)))
    }

    fn main_ref() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/cdproj-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, band: i64) -> Node {
        kinded(artifact, segment, "code.Function", band)
    }

    fn kinded(artifact: &ArtifactRef, segment: &str, kind: &str, band: i64) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
            },
            version: SnapshotWindow::open(committed(band)),
            enrichment: None,
        }
    }

    /// `label == "contains"` builds a containment-family row, whose label is
    /// the family token; every other label is a `depends_on` verb.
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
            scope: from.core.scope.clone(),
            algo_provenance: "fixture@0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(committed(1)),
        }
    }

    fn weights(pairs: &[(&str, f64)]) -> EdgeKindWeights {
        weights_with(pairs, SelfLinkTreatment::Refuse)
    }

    fn weights_with(pairs: &[(&str, f64)], self_links: SelfLinkTreatment) -> EdgeKindWeights {
        EdgeKindWeights::new(
            pairs.iter().map(|(l, w)| ((*l).to_owned(), *w)).collect(),
            self_links,
        )
        .expect("valid declaration")
    }

    fn declared() -> EdgeKindWeights {
        weights(&[
            ("calls", 2.0),
            ("contains", 5.0),
            ("imports", 1.0),
            ("references", 0.0),
        ])
    }

    fn we(a: &Node, b: &Node, weight: f64) -> WeightedEdge {
        let (a, b) = if a.core.id <= b.core.id {
            (a.core.id.clone(), b.core.id.clone())
        } else {
            (b.core.id.clone(), a.core.id.clone())
        };
        WeightedEdge { a, b, weight }
    }

    fn ids(nodes: &[&Node]) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = nodes.iter().map(|n| n.core.id.clone()).collect();
        out.sort();
        out
    }

    struct Fixture {
        storage: LibsqlStorage,
        scope: Scope,
        a: Node,
        b: Node,
        c: Node,
        d: Node,
        e: Node,
        late: Node,
    }

    /// Band 1: `a..e` on `main`, plus an `alt` branch whose only edge label is
    /// undeclared. Beside them, the rows ingest writes that are not graph
    /// members: a slot anchor per real node (as `builder::code::anchor_node`
    /// mints them, contentless and locator-less), a legacy `code.ImportTarget`
    /// stub `a` imports under an undeclared label, and a `renamed-to` alias
    /// onto an id no node carries. Band 2: `d` retires while its incident edge
    /// stays open, and the `a -> c` containment row closes while both
    /// endpoints stay open. Band 3: `late` is minted.
    async fn fixture() -> Fixture {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");

        let main = main_ref();
        let scope = Scope::Artifact(main.clone());
        let a = node(&main, "a.rs", 1);
        let b = node(&main, "b.rs", 1);
        let c = node(&main, "c.rs", 1);
        let d = node(&main, "d.rs", 1);
        let e = node(&main, "e.rs", 1);
        let ghost = node(&main, "ghost.rs", 1);
        let stub = kinded(&main, "std::io", "code.ImportTarget", 1);
        let renamed = node(&main, "b-new.rs", 1);
        let a_contains_c = edge(&a, &c, "contains");

        let mut nodes = vec![a.clone(), b.clone(), c.clone(), d.clone(), e.clone()];
        let anchors: Vec<Node> = nodes
            .iter()
            .map(|n| {
                kinded(
                    &main,
                    &format!("anchor-{}", n.core.name),
                    hylla_model::node::SLOT_ANCHOR_KIND,
                    1,
                )
            })
            .collect();
        nodes.extend(anchors);
        nodes.push(stub.clone());

        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes,
                edges: vec![
                    edge(&a, &b, "calls"),
                    edge(&b, &a, "calls"),
                    edge(&a, &b, "imports"),
                    a_contains_c.clone(),
                    edge(&c, &d, "imports"),
                    edge(&b, &e, "references"),
                    edge(&a, &ghost, "calls"),
                    edge(&a, &stub, "imports-external"),
                    edge(&b, &renamed, "renamed-to"),
                ],
            })
            .await
            .expect("apply main band 1");

        let alt = ArtifactRef::new("github.com/hylla-io/cdproj-fixture", "alt").unwrap();
        let alt_scope = Scope::Artifact(alt.clone());
        let x = node(&alt, "x.rs", 1);
        let y = node(&alt, "y.rs", 1);
        storage
            .apply(ChangeSet {
                scope: alt_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![x.clone(), y.clone()],
                edges: vec![edge(&x, &y, "cites")],
            })
            .await
            .expect("apply alt band 1");

        let mut retired = d.clone();
        retired.version = SnapshotWindow::open(committed(1))
            .close(committed(2))
            .expect("forward close");
        let mut closed_edge = a_contains_c;
        closed_edge.version = SnapshotWindow::open(committed(1))
            .close(committed(2))
            .expect("forward close");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![retired],
                edges: vec![closed_edge],
            })
            .await
            .expect("apply band 2");

        let late = node(&main, "late.rs", 3);
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![late.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 3");

        Fixture {
            storage,
            scope,
            a,
            b,
            c,
            d,
            e,
            late,
        }
    }

    /// Band 1: reciprocal `calls` plus `imports` sum into one pair (2+2+1);
    /// the zero-weight `references` pair is dropped while `e` stays a node;
    /// the dangling `ghost` row and the `alt` branch never enter; anchors and
    /// the stub are not members, so neither they nor the undeclared label on
    /// the stub's edge reach the result, and the alias onto a missing id drops
    /// without needing a declared weight.
    #[tokio::test]
    async fn declared_weights_project_the_expected_weighted_edges() {
        let f = fixture().await;
        let got = community_projection(&f.storage, Some(f.scope.clone()), pin(1), &declared())
            .await
            .expect("projection");
        let mut want_edges = vec![
            we(&f.a, &f.b, 5.0),
            we(&f.a, &f.c, 5.0),
            we(&f.c, &f.d, 1.0),
        ];
        want_edges.sort_by(|x, y| (&x.a, &x.b).cmp(&(&y.a, &y.b)));
        assert_eq!(
            got,
            CommunityProjection {
                nodes: ids(&[&f.a, &f.b, &f.c, &f.d, &f.e]),
                edges: want_edges,
                dropped: DroppedRows {
                    non_member_endpoint: 1,
                    endpoint_not_open: 2,
                    self_link: 0,
                    zero_weight: 1,
                },
            }
        );
    }

    /// Adds a band-4 recursive `a -> a` call to the fixture. At HEAD every
    /// reason fires: the stub row (non-member), the `ghost` row, the dangling
    /// alias and the row onto retired `d` (not open), the self call, and the
    /// zero-weight `references` row.
    async fn fixture_with_self_call() -> Fixture {
        let f = fixture().await;
        let mut recursive = edge(&f.a, &f.a, "calls");
        recursive.version = SnapshotWindow::open(committed(4));
        f.storage
            .apply(ChangeSet {
                scope: f.scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![recursive],
            })
            .await
            .expect("apply band 4");
        f
    }

    #[tokio::test]
    async fn drop_leaves_the_self_edge_out_and_counts_every_reason() {
        let f = fixture_with_self_call().await;
        let w = weights_with(
            &[
                ("calls", 2.0),
                ("contains", 5.0),
                ("imports", 1.0),
                ("references", 0.0),
            ],
            SelfLinkTreatment::Drop,
        );
        let got = community_projection(&f.storage, Some(f.scope.clone()), None, &w)
            .await
            .expect("projection");
        assert_eq!(got.edges, vec![we(&f.a, &f.b, 5.0)]);
        assert_eq!(
            got.dropped,
            DroppedRows {
                non_member_endpoint: 1,
                endpoint_not_open: 3,
                self_link: 1,
                zero_weight: 1,
            }
        );
    }

    #[tokio::test]
    async fn refuse_names_the_self_edge() {
        let f = fixture_with_self_call().await;
        let err = community_projection(&f.storage, Some(f.scope.clone()), None, &declared())
            .await
            .expect_err("a self-edge must refuse");
        match err {
            CommunityError::SelfLinks { links } => assert_eq!(
                links,
                vec![SelfLink {
                    node: f.a.core.id.clone(),
                    label: "calls".to_owned(),
                }]
            ),
            other => panic!("expected SelfLinks, got {other:?}"),
        }
    }

    /// Every self row is named once per (node, kind), ascending, even under a
    /// label with no declared weight.
    #[test]
    fn refuse_names_every_distinct_self_edge() {
        let w = weights(&[("calls", 1.0)]);
        let nodes: BTreeSet<NodeId> = ["m", "n"].iter().map(|s| id(s)).collect();
        let err = project(
            nodes,
            vec![
                row("n", "n", "calls"),
                row("m", "m", "recurse"),
                row("m", "m", "calls"),
                row("m", "m", "calls"),
                row("m", "n", "calls"),
            ],
            &w,
            DroppedRows::default(),
        )
        .expect_err("self-edges must refuse");
        let link = |n: &str, l: &str| SelfLink {
            node: id(n),
            label: l.to_owned(),
        };
        match err {
            CommunityError::SelfLinks { links } => assert_eq!(
                links,
                vec![link("m", "calls"), link("m", "recurse"), link("n", "calls")]
            ),
            other => panic!("expected SelfLinks, got {other:?}"),
        }
    }

    #[test]
    fn a_declaration_without_a_self_link_treatment_is_refused() {
        let err = serde_json::from_str::<EdgeKindWeights>(r#"{"weights":{"calls":1.0}}"#)
            .expect_err("missing treatment must refuse");
        assert!(
            err.to_string().contains("missing field `self_links`"),
            "{err}"
        );

        let parsed: EdgeKindWeights =
            serde_json::from_str(r#"{"weights":{"calls":1.0},"self_links":"drop"}"#)
                .expect("complete declaration");
        assert_eq!(
            parsed,
            weights_with(&[("calls", 1.0)], SelfLinkTreatment::Drop)
        );

        let err = serde_json::from_str::<EdgeKindWeights>(
            r#"{"weights":{"calls":-1.0},"self_links":"refuse"}"#,
        )
        .expect_err("parse runs weight validation");
        assert!(err.to_string().contains("calls"), "{err}");
    }

    #[tokio::test]
    async fn an_undeclared_edge_kind_is_refused_naming_every_one() {
        let f = fixture().await;
        let partial = weights(&[("calls", 2.0), ("contains", 5.0)]);
        let err = community_projection(&f.storage, Some(f.scope.clone()), pin(1), &partial)
            .await
            .expect_err("undeclared kinds must refuse");
        match err {
            CommunityError::UndeclaredEdgeKinds { labels } => {
                assert_eq!(labels, vec!["imports".to_owned(), "references".to_owned()]);
            }
            other => panic!("expected UndeclaredEdgeKinds, got {other:?}"),
        }
    }

    /// `d` retires at band 2, so a band-2 pin and HEAD drop it and its open
    /// incident row; the `a -> c` row closed at band 2 drops too though both
    /// endpoints live; `late` appears only once the pin reaches band 3.
    #[tokio::test]
    async fn the_pin_decides_which_nodes_and_rows_participate() {
        let f = fixture().await;
        let project_at = |at| {
            let storage = &f.storage;
            let scope = f.scope.clone();
            async move {
                community_projection(storage, Some(scope), at, &declared())
                    .await
                    .expect("projection")
            }
        };

        let at1 = project_at(pin(1)).await;
        assert!(at1.nodes.contains(&f.d.core.id));
        assert!(!at1.nodes.contains(&f.late.core.id));

        let at2 = project_at(pin(2)).await;
        assert_eq!(at2.nodes, ids(&[&f.a, &f.b, &f.c, &f.e]));
        assert_eq!(at2.edges, vec![we(&f.a, &f.b, 5.0)]);

        let head = project_at(None).await;
        assert_eq!(head.nodes, ids(&[&f.a, &f.b, &f.c, &f.e, &f.late]));
        assert_eq!(head.edges, vec![we(&f.a, &f.b, 5.0)]);
    }

    /// Every range comparator is refused naming `at`, at a snapshot where an
    /// answer would otherwise resurrect the retired `d` and the closed `a -> c`.
    #[tokio::test]
    async fn a_range_pin_is_refused_naming_the_parameter() {
        let f = fixture().await;
        for predicate in [
            SnapshotPredicate::Before(committed(5)),
            SnapshotPredicate::AtOrBefore(committed(5)),
            SnapshotPredicate::After(committed(1)),
            SnapshotPredicate::AtOrAfter(committed(1)),
        ] {
            let err = community_projection(
                &f.storage,
                Some(f.scope.clone()),
                Some(predicate),
                &declared(),
            )
            .await
            .expect_err("a range pin must refuse");
            match err {
                CommunityError::RangePin {
                    parameter,
                    predicate: refused,
                } => {
                    assert_eq!(parameter, "at");
                    assert_eq!(refused, predicate);
                }
                other => panic!("expected RangePin for {predicate:?}, got {other:?}"),
            }
        }
    }

    #[tokio::test]
    async fn two_reads_yield_identical_output() {
        let f = fixture().await;
        let first = community_projection(
            &f.storage,
            None,
            pin(1),
            &weights(&[
                ("calls", 2.0),
                ("contains", 5.0),
                ("imports", 1.0),
                ("references", 0.0),
                ("cites", 3.0),
            ]),
        )
        .await
        .expect("first read");
        let second = community_projection(
            &f.storage,
            None,
            pin(1),
            &weights(&[
                ("calls", 2.0),
                ("contains", 5.0),
                ("imports", 1.0),
                ("references", 0.0),
                ("cites", 3.0),
            ]),
        )
        .await
        .expect("second read");
        assert_eq!(
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&second).unwrap()
        );
        assert_eq!(first.nodes.len(), 7, "both branches when scope is None");
    }

    fn id(s: &str) -> NodeId {
        NodeIdBuilder::new(&main_ref()).segment(s).build()
    }

    fn row(from: &str, to: &str, label: &str) -> Row {
        Row {
            from: id(from),
            to: id(to),
            label: label.to_owned(),
        }
    }

    /// Weights chosen so float addition is order-sensitive:
    /// `(0.1 + 0.2) + 0.3 != 0.1 + (0.2 + 0.3)`, so a sum taken in read order
    /// would differ between the permutations below.
    #[test]
    fn output_does_not_depend_on_row_order() {
        assert_ne!((0.1_f64 + 0.2) + 0.3, 0.1_f64 + (0.2 + 0.3), "precondition");
        let w = weights_with(
            &[("p", 0.1), ("q", 0.2), ("r", 0.3)],
            SelfLinkTreatment::Drop,
        );
        let nodes: BTreeSet<NodeId> = ["m", "n", "o"].iter().map(|s| id(s)).collect();
        let rows = vec![
            row("m", "n", "p"),
            row("n", "m", "q"),
            row("m", "n", "r"),
            row("o", "m", "p"),
            row("o", "o", "q"),
        ];
        let forward =
            project(nodes.clone(), rows.clone(), &w, DroppedRows::default()).expect("forward");
        assert_eq!(forward.dropped.self_link, 1);
        for rotate in 0..rows.len() {
            let mut permuted = rows.clone();
            permuted.rotate_left(rotate);
            permuted.reverse();
            let got =
                project(nodes.clone(), permuted, &w, DroppedRows::default()).expect("permuted");
            assert_eq!(got, forward, "rotation {rotate}");
        }
        let pairs: Vec<(NodeId, NodeId)> = forward
            .edges
            .iter()
            .map(|e| (e.a.clone(), e.b.clone()))
            .collect();
        let mut sorted = pairs.clone();
        sorted.sort();
        assert_eq!(pairs, sorted);
    }

    #[test]
    fn a_non_finite_pair_sum_is_refused_naming_the_pair() {
        let w = weights(&[("imports", f64::MAX)]);
        let nodes: BTreeSet<NodeId> = ["m", "n"].iter().map(|s| id(s)).collect();
        let err = project(
            nodes,
            vec![row("n", "m", "imports"), row("m", "n", "imports")],
            &w,
            DroppedRows::default(),
        )
        .expect_err("overflow must refuse");
        match err {
            CommunityError::NonFiniteWeight { a, b } => {
                assert_eq!((a, b), (id("m"), id("n")));
            }
            other => panic!("expected NonFiniteWeight, got {other:?}"),
        }
    }

    /// Two zero-weight rows on one pair: the count is per row, not per pair.
    #[test]
    fn every_zero_weight_row_on_a_pair_is_counted() {
        let w = weights(&[("references", 0.0), ("cites", 0.0)]);
        let nodes: BTreeSet<NodeId> = ["m", "n"].iter().map(|s| id(s)).collect();
        let got = project(
            nodes,
            vec![row("m", "n", "references"), row("n", "m", "cites")],
            &w,
            DroppedRows::default(),
        )
        .expect("projection");
        assert!(got.edges.is_empty());
        assert_eq!(got.dropped.zero_weight, 2);
    }

    #[test]
    fn a_declaration_with_an_unknown_key_is_refused_naming_it() {
        let err = serde_json::from_str::<EdgeKindWeights>(
            r#"{"weights":{"calls":1.0},"self_links":"drop","weight_floor":0.5}"#,
        )
        .expect_err("unknown key must refuse");
        let msg = err.to_string();
        assert!(msg.contains("unknown field `weight_floor`"), "{msg}");
    }

    #[test]
    fn a_declaration_refuses_every_negative_or_non_finite_weight() {
        let declared: BTreeMap<String, f64> = [
            ("a", -1.0),
            ("b", 1.0),
            ("c", f64::NAN),
            ("d", f64::INFINITY),
            ("e", -0.0),
            ("f", f64::NEG_INFINITY),
            ("g", 0.0),
        ]
        .into_iter()
        .map(|(l, w)| (l.to_owned(), w))
        .collect();
        match EdgeKindWeights::new(declared, SelfLinkTreatment::Refuse) {
            Err(CommunityError::InvalidWeight { labels }) => {
                assert_eq!(labels, vec!["a", "c", "d", "f"]);
            }
            other => panic!("expected InvalidWeight, got {other:?}"),
        }
        let ok = weights(&[("e", -0.0), ("g", 0.0), ("h", f64::MAX)]);
        assert_eq!(ok.weight("h"), Some(f64::MAX));
        assert_eq!(ok.weight("undeclared"), None);
    }
}
