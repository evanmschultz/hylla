//! `hylla_graph_nav` (one-call multi-hop subgraph, scope-tunneling) and
//! `hylla_imports_find` (the import-site reverse lookup facet).
//!
//! `hylla_graph_nav` answers a neighbourhood question in ONE call: the
//! nodes AND the edges between them, out to `max_hops`, in the declared
//! direction and edge kinds, at the pin — absent pin = latest. The walk is
//! [`hylla_search::analytics::neighbourhood()`]; this module projects it through
//! the caller's scope binding. A hidden node is never shown; a visible node
//! reached THROUGH hidden ones is, with a tunnel entry naming how many hidden
//! hops it crossed, and a directed cycle made only of hidden nodes is the loud
//! [`crate::McpError::FilteredCycleDetected`]. Every bound that
//! cut the answer is reported. `hylla_imports_find` is a thinner wrapper,
//! mirroring `hylla_search`'s own structure.

use std::collections::HashMap;
use std::num::NonZeroU32;

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::search::{SearchHitDto, SearchOutput, ToolError, parse_node_id, visible};
use crate::HyllaServer;
use crate::filter::ScopedItem;
use crate::query_settings::{DeclaredValue, Resolved};

/// One item [`crate::filter::tunnel_visible`] checks: a node, or the far end of
/// an edge between two nodes (with the near end as its parent).
struct NavHop {
    id: hylla_model::NodeId,
    kind: String,
    /// The edge's `from` for an edge item, `None` for a node item. Only edges
    /// carry a parent, so the filter's cycle check sees the stored edge
    /// direction and nothing else — a `both` walk meeting one edge from each end
    /// is not a cycle.
    parent_id: Option<hylla_model::NodeId>,
}

impl ScopedItem for NavHop {
    fn id(&self) -> &str {
        self.id.as_str()
    }
    fn kind(&self) -> &str {
        &self.kind
    }
    fn language(&self) -> Option<&str> {
        // `NodeCore` carries no language field (only `SearchHit` does) — see
        // `tools::read`'s identical reasoning.
        None
    }
    fn parent_id(&self) -> Option<&str> {
        self.parent_id.as_ref().map(hylla_model::NodeId::as_str)
    }
}

/// Wire params for `hylla_graph_nav`.
///
/// `deny_unknown_fields`: an extra/misspelled param is a loud deserialization
/// error, never a silently-dropped no-op (NO SILENT CAPS).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphNavParams {
    /// The traversal's starting node id.
    pub start: String,
    /// The bound artifact this traversal walks — MANDATORY authority; the
    /// whole walk is artifact/branch/snapshot-pinned, so the
    /// frontier can never cross into another branch or past the ceiling.
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot pin the whole traversal reads AS OF (`@LATEST` |
    /// `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`). Omit for the
    /// latest snapshot this caller may read.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`); its resolved upper may
    /// never exceed the pin (AC3).
    #[serde(default)]
    pub version_range: Option<String>,
    /// Hops from `start`; required, never implicitly unbounded.
    pub max_hops: u32,
    /// `out` (default), `in` or `both`, relative to each node expanded.
    #[serde(default)]
    pub direction: NavDirection,
    /// Follow only these edge kinds (`calls`, `imports`, `contains`, ...); empty
    /// follows every edge.
    #[serde(default)]
    pub edge_kinds: Vec<String>,
    /// Most nodes returned, `start` included. Omit for the declared
    /// `query.graph.max_nodes`; a cut is reported in `truncation`.
    #[serde(default)]
    pub max_nodes: Option<u32>,
}

/// Which edges a hop follows, relative to the node being expanded.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NavDirection {
    /// Edges leaving the node.
    #[default]
    Out,
    /// Edges arriving at the node.
    In,
    /// Both.
    Both,
}

impl From<NavDirection> for hylla_search::analytics::Direction {
    fn from(d: NavDirection) -> Self {
        match d {
            NavDirection::Out => Self::Out,
            NavDirection::In => Self::In,
            NavDirection::Both => Self::Both,
        }
    }
}

/// One scope-visible node of the walk.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NavNodeDto {
    /// The node's id.
    pub id: String,
    /// Structural kind.
    pub kind: String,
    /// Display name.
    pub name: String,
    /// Hops from the nearest start.
    pub depth: u32,
}

/// One edge between two scope-visible nodes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NavEdgeDto {
    /// Source node id.
    pub from: String,
    /// Target node id.
    pub to: String,
    /// The edge's label: its verb (`calls`, `imports`, ...) or, where it has
    /// none, its family (`contains`, ...).
    pub kind: String,
    /// Structural family: `contains`, `depends_on` or `defines_value_of`.
    pub family: String,
    /// Provenance trust in `[0, 1]`.
    pub confidence: f32,
}

/// A visible node reached through hidden ones: the scope binding hides the
/// nodes between, and this says they were crossed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NavTunnelDto {
    /// The visible node the walk came from.
    pub from: String,
    /// The visible node it reached.
    pub to: String,
    /// Hidden nodes crossed.
    pub hidden_hops: u32,
}

/// What cut the answer. All zero / `false` means it is complete.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NavTruncationDto {
    /// Stopped at `max_hops` with more graph beyond. A walk `max_nodes` stopped
    /// says so in `nodes_cut`, not here.
    pub depth_limited: bool,
    /// Nodes next to a returned node that `max_nodes` kept out. At least this
    /// many: nodes past a cut node were never read.
    pub nodes_cut: usize,
    /// Edges from a returned node to a cut node. At least this many.
    pub edges_cut: usize,
    /// Nodes the scope binding hides.
    pub hidden_nodes: usize,
    /// Edges not shown because an endpoint is hidden.
    pub hidden_edges: usize,
    /// Starts absent at the pin.
    pub missing_starts: Vec<String>,
    /// Nodes whose edges were not all read, because they have more than the edge
    /// cap on one side, in the order the walk met them. Always present, empty when
    /// none. A hub the scope hides is not listed.
    pub capped_hubs: Vec<NavCappedHubDto>,
}

/// One node side whose edge read stopped at the edge cap.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NavCappedHubDto {
    /// The node's id.
    pub id: String,
    /// The capped side: `out` (edges leaving the node) or `in` (edges arriving).
    pub side: String,
    /// Followable links kept on that side.
    pub shown: usize,
    /// A lower bound on further links, or null if the scan stopped before judging them.
    pub more: Option<usize>,
}

/// A walked neighbourhood, projected through the caller's scope binding.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SubgraphDto {
    /// Visible nodes, breadth-first from the starts.
    pub nodes: Vec<NavNodeDto>,
    /// Edges whose two endpoints are both visible, each once.
    pub edges: Vec<NavEdgeDto>,
    /// Visible nodes reached through hidden ones.
    pub tunnels: Vec<NavTunnelDto>,
    /// What cut the answer.
    pub truncation: NavTruncationDto,
}

/// Missing call coverage in the language of this question.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum CallsNotAnsweredDto {
    /// The snapshot does not establish coverage.
    Unknown {
        /// Why there are no counts.
        reason: String,
    },
    /// Known gaps for this language.
    Gaps {
        /// Functions with missing answers.
        functions: usize,
        /// Nameless functions never queried.
        unnamed: usize,
        /// Up to ten affected declarations, the queried one first.
        examples: Vec<super::ingest::CallGapExampleDto>,
        /// Known gaps may undercount missing calls while the server loaded.
        #[serde(skip_serializing_if = "Option::is_none")]
        ready_signal_warning: Option<String>,
    },
}

impl From<hylla_ingest::pipeline::CallsNotAnswered> for CallsNotAnsweredDto {
    fn from(note: hylla_ingest::pipeline::CallsNotAnswered) -> Self {
        use hylla_ingest::pipeline::CallsNotAnswered;
        match note {
            CallsNotAnswered::Unknown(reason) => Self::Unknown {
                reason: reason.into(),
            },
            CallsNotAnswered::Gaps {
                functions,
                unnamed,
                examples,
                ready_signal_warning,
            } => Self::Gaps {
                ready_signal_warning: ready_signal_warning.map(str::to_owned),
                functions,
                unnamed,
                examples: examples
                    .into_iter()
                    .map(|(node_id, reason)| super::ingest::CallGapExampleDto { node_id, reason })
                    .collect(),
            },
        }
    }
}

/// `hylla_graph_nav` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphNavOutput {
    /// The neighbourhood: nodes, edges, tunnels, and what was cut.
    #[serde(flatten)]
    pub subgraph: SubgraphDto,
    /// Coverage includes calls from declared functions only. Missing answers in
    /// the start language can hide incoming or outgoing calls even on an empty walk.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calls_not_answered: Option<CallsNotAnsweredDto>,
    /// The snapshot the walk read.
    pub read_at: i64,
    /// The node limit the walk ran with, and where it came from.
    pub max_nodes: DeclaredValue,
}

/// Wire params for `hylla_imports_find`.
///
/// `deny_unknown_fields`: an extra/misspelled param is a loud deserialization
/// error, never a silently-dropped no-op (NO SILENT CAPS).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportsFindParams {
    /// The imported package/module name to find importers of.
    pub import_name: String,
    /// The bound artifact this lookup reads — MANDATORY authority;
    /// artifact/branch/snapshot-pinned before storage.
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot pin the reverse lookup reads AS OF, in canonical wire
    /// spelling (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` |
    /// `git_hash:<hash>`). Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`); its resolved upper may
    /// never exceed the pin (AC3).
    #[serde(default)]
    pub version_range: Option<String>,
}

#[tool_router(router = link_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// One-call multi-hop subgraph, scope-tunneling.
    #[tool(
        name = "hylla_graph_nav",
        description = "Returns the neighbourhood of a start node in one call: nodes AND the edges \
                       between them, out to max_hops. direction: out (default), in or both. \
                       edge_kinds filters edges. No version_pin = latest. Every cut is reported \
                       in truncation: the hop limit, max_nodes (default from settings), and nodes \
                       the scope hides; capped_hubs lists sides stopped by an edge or scan limit. \
                       A null more means the number of further links is unknown. Visible nodes \
                       reached through hidden ones appear with a tunnel entry."
    )]
    async fn hylla_graph_nav_tool(
        &self,
        Parameters(params): Parameters<GraphNavParams>,
    ) -> Result<Json<GraphNavOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_nav")?;
        self.run_graph_nav(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reverse-lookup: artifacts importing a given import path.
    #[tool(
        name = "hylla_imports_find",
        description = "Finds every node with an imports edge targeting the given import name, scope-filtered."
    )]
    async fn hylla_imports_find_tool(
        &self,
        Parameters(params): Parameters<ImportsFindParams>,
    ) -> Result<Json<SearchOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_imports_find")?;
        self.run_imports_find(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn run_graph_nav(&self, params: GraphNavParams) -> Result<GraphNavOutput, ToolError> {
        let max_hops =
            NonZeroU32::new(params.max_hops).ok_or(ToolError::ZeroBound { field: "max_hops" })?;
        let mut declared =
            Resolved::new(crate::query_settings::resolve(self.settings.as_ref()).await?);
        if let Some(n) = params.max_nodes {
            declared.override_with("query.graph.max_nodes", n.into())?;
        }
        let max_nodes = declared.count("query.graph.max_nodes");
        let max_nodes_value = declared
            .report()
            .into_iter()
            .find(|v| v.key == "query.graph.max_nodes")
            .expect("declared key");

        // The whole walk reads ONE artifact+branch at ONE snapshot: every edge
        // and node read carries the same bound scope and `at`, so the frontier
        // cannot follow an edge into another branch or past the ceiling (AC4).
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let reads_callers =
            params.edge_kinds.is_empty() || params.edge_kinds.iter().any(|kind| kind == "calls");
        let start = parse_node_id(params.start);
        let walk = hylla_search::analytics::neighbourhood(
            self.storage(),
            &scope,
            bounded.at,
            std::slice::from_ref(&start),
            &hylla_search::analytics::TraversalBounds {
                direction: params.direction.into(),
                edge_kinds: params.edge_kinds,
                max_hops,
                max_nodes,
                max_edges_per_node: hylla_search::analytics::WIDE_EDGE_CAP,
            },
        )
        .await?;
        if walk.missing_starts.contains(&start) {
            return Err(hylla_storage::StorageError::NodeNotFound { scope, id: start }.into());
        }
        let subgraph = project_subgraph(self.scope(), &walk)?;
        let calls_not_answered = if reads_callers {
            self.call_coverage
                .calls_not_answered(
                    &bounded.artifact_ref,
                    bounded.at,
                    &start,
                    |kind, language| visible(self.scope(), kind, Some(language)),
                )
                .await
                .map(Into::into)
        } else {
            None
        };
        Ok(GraphNavOutput {
            subgraph,
            calls_not_answered,
            read_at: read_at(bounded.at),
            max_nodes: max_nodes_value,
        })
    }

    async fn run_imports_find(&self, params: ImportsFindParams) -> Result<SearchOutput, ToolError> {
        // Authority mandatory: the reverse lookup is scope-pinned to the bound
        // artifact+branch and read AS OF the resolved pin (`bounded.at` → the
        // `imports_find` snapshot arg — fixes the arity break at the call site).
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let page = hylla_search::imports_find(
            self.storage(),
            Some(&scope),
            &params.import_name,
            Some(bounded.at),
        )
        .await?;

        let scope_binding = self.scope();
        let items = page
            .items
            .into_iter()
            .filter(|hit| visible(scope_binding, hit.kind.as_str(), hit.language.as_deref()))
            .map(|hit| SearchHitDto {
                id: hit.id.to_string(),
                kind: hit.kind.to_string(),
                name: hit.name.to_string(),
                language: hit.language.map(|l| l.to_string()),
                score: hit.score,
                explored: hit.explored,
                reasons: Vec::new(),
            })
            .collect();

        Ok(SearchOutput {
            read_at: read_at(bounded.at),
            items,
            truncated: page.truncated,
            next_cursor: page.next_cursor.map(|c| c.to_string()),
            approximate: false,
            limited: None,
        })
    }
}

/// The snapshot a resolved read is fixed at. The authority gate always resolves
/// a pin to one concrete snapshot.
pub(crate) fn read_at(at: hylla_model::SnapshotPredicate) -> i64 {
    match at {
        hylla_model::SnapshotPredicate::At(snap) => snap.value(),
        other => unreachable!("resolve_bounded_read always yields At(_): {other:?}"),
    }
}

/// Projects a walk through the caller's scope binding: hidden nodes and every
/// edge touching one are withheld and counted, and a visible node reached only
/// through hidden ones gets a tunnel entry instead of a dangling edge.
///
/// A directed cycle made only of hidden nodes is refused; a
/// hidden dead end is not.
pub(crate) fn project_subgraph(
    scope: &crate::ScopeBinding,
    walk: &hylla_search::analytics::Subgraph,
) -> Result<SubgraphDto, ToolError> {
    let by_id: HashMap<&hylla_model::NodeId, &hylla_search::analytics::SubgraphNode> =
        walk.nodes.iter().map(|n| (&n.id, n)).collect();
    let shown = |id: &hylla_model::NodeId| {
        by_id
            .get(id)
            .is_some_and(|n| visible(scope, n.kind.as_str(), None))
    };

    let mut items: Vec<NavHop> = walk
        .nodes
        .iter()
        .map(|n| NavHop {
            id: n.id.clone(),
            kind: n.kind.clone(),
            parent_id: None,
        })
        .collect();
    for edge in &walk.edges {
        if !shown(&edge.from) && !shown(&edge.to) {
            items.push(NavHop {
                id: edge.to.clone(),
                kind: by_id[&edge.to].kind.clone(),
                parent_id: Some(edge.from.clone()),
            });
        }
    }
    crate::filter::tunnel_visible(scope, &items)?;

    let nodes: Vec<NavNodeDto> = walk
        .nodes
        .iter()
        .filter(|n| shown(&n.id))
        .map(|n| NavNodeDto {
            id: n.id.to_string(),
            kind: n.kind.clone(),
            name: n.name.clone(),
            depth: n.depth,
        })
        .collect();
    let edges: Vec<NavEdgeDto> = walk
        .edges
        .iter()
        .filter(|e| shown(&e.from) && shown(&e.to))
        .map(|e| NavEdgeDto {
            from: e.from.to_string(),
            to: e.to.to_string(),
            kind: e.label().to_string(),
            family: e.edge_family.as_str().to_string(),
            confidence: e.confidence,
        })
        .collect();

    let mut tunnels = Vec::new();
    for node in walk.nodes.iter().filter(|n| shown(&n.id)) {
        let mut hidden_hops = 0u32;
        let mut origin = node.via.as_ref();
        while let Some(id) = origin.filter(|id| !shown(id)) {
            hidden_hops += 1;
            origin = by_id.get(id).and_then(|n| n.via.as_ref());
        }
        if hidden_hops > 0
            && let Some(from) = origin
        {
            tunnels.push(NavTunnelDto {
                from: from.to_string(),
                to: node.id.to_string(),
                hidden_hops,
            });
        }
    }

    let truncation = NavTruncationDto {
        depth_limited: walk.truncation.depth_limited,
        nodes_cut: walk.truncation.nodes_cut,
        edges_cut: walk.truncation.edges_cut,
        hidden_nodes: walk.nodes.len() - nodes.len(),
        hidden_edges: walk.edges.len() - edges.len(),
        missing_starts: walk
            .missing_starts
            .iter()
            .map(ToString::to_string)
            .collect(),
        capped_hubs: walk
            .truncation
            .capped_hubs
            .iter()
            .filter(|hub| shown(&hub.id))
            .map(|hub| NavCappedHubDto {
                id: hub.id.to_string(),
                side: match hub.side {
                    hylla_search::analytics::Direction::In => "in",
                    _ => "out",
                }
                .to_owned(),
                shown: hub.shown,
                more: hub.more,
            })
            .collect(),
    };
    Ok(SubgraphDto {
        nodes,
        edges,
        tunnels,
        truncation,
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Node, NodeCore,
        NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage::WorkingAdvance;
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::make_located_node;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    /// xxHash64-shaped `region_hash` a first-edit working advance anchors on.
    const REGION_HEX: &str = "ef46db3751d8e999";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-link-fixture", "main").unwrap()
    }

    /// `graph_nav` params pinned to `@LATEST` with `max_hops`.
    fn nav_params(start: &str, artifact: &ArtifactRef, max_hops: u32) -> GraphNavParams {
        GraphNavParams {
            start: start.into(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some("@LATEST".into()),
            version_range: None,
            max_hops,
            direction: NavDirection::Out,
            edge_kinds: Vec::new(),
            max_nodes: None,
        }
    }

    fn node_ids(out: &GraphNavOutput) -> Vec<String> {
        out.subgraph.nodes.iter().map(|n| n.id.clone()).collect()
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        node_at(
            artifact,
            segment,
            kind,
            name,
            Snapshot::committed(1).unwrap(),
        )
    }

    /// Like [`node`] but opens the window at an explicit committed band — lets a
    /// fixture mint the SAME identity at band N then band N+1 (a genuine rename).
    fn node_at(
        artifact: &ArtifactRef,
        segment: &str,
        kind: &str,
        name: &str,
        snap: Snapshot,
    ) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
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

    fn edge(scope: Scope, from: &Node, to: &Node, kind: &str) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(kind.into()),
            scope,
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        }
    }

    async fn server_with(
        nodes: Vec<Node>,
        edges: Vec<Edge>,
        scope: Scope,
        binding: ScopeBinding,
    ) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("apply");
        HyllaServer::new(binding, Arc::new(storage))
    }

    #[tokio::test]
    async fn hylla_graph_nav_tunnels_through_a_single_filtered_intermediate() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let start = node(&artifact, "start.rs", "code.Function", "start");
        let mid = node(&artifact, "mid.rs", "code.Class", "mid");
        let end = node(&artifact, "end.rs", "code.Function", "end");
        let edges = vec![
            edge(scope.clone(), &start, &mid, "calls"),
            edge(scope.clone(), &mid, &end, "calls"),
        ];

        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_allow = Some(std::collections::HashSet::from([String::from(
            "code.Function",
        )]));
        let server =
            server_with(vec![start.clone(), mid, end.clone()], edges, scope, binding).await;

        let out = server
            .run_graph_nav(nav_params(&start.core.id.to_string(), &artifact, 3))
            .await
            .expect("graph_nav");

        assert_eq!(
            node_ids(&out),
            vec![start.core.id.to_string(), end.core.id.to_string()],
            "the code.Class intermediate must be tunneled through, not surfaced"
        );
        assert!(
            out.subgraph.edges.is_empty(),
            "both edges touch the hidden node, so neither is shown"
        );
        assert_eq!(out.subgraph.tunnels.len(), 1);
        let tunnel = &out.subgraph.tunnels[0];
        assert_eq!(
            (tunnel.from.as_str(), tunnel.to.as_str(), tunnel.hidden_hops),
            (start.core.id.as_str(), end.core.id.as_str(), 1)
        );
        assert_eq!(out.subgraph.truncation.hidden_nodes, 1);
        assert_eq!(out.subgraph.truncation.hidden_edges, 2);
        let wire = serde_json::to_string(&out).expect("serialize");
        assert!(
            !wire.contains("mid.rs"),
            "a hidden node never reaches the wire: {wire}"
        );
    }

    /// A hub whose edge read the walk capped is named in the answer, in the core's
    /// order, and a hub the scope hides never reaches the wire.
    #[test]
    fn project_subgraph_names_the_capped_hubs_the_core_reports() {
        use hylla_search::analytics::{CappedHub, Direction, Subgraph, SubgraphNode, Truncation};

        let artifact = artifact();
        let hub = node(&artifact, "hub.rs", "code.Function", "hub");
        let hidden = node(&artifact, "hidden.rs", "code.Class", "hidden");
        let walked = |n: &Node| SubgraphNode {
            id: n.core.id.clone(),
            kind: n.core.kind.to_string(),
            name: n.core.name.to_string(),
            veracity: None,
            depth: 0,
            via: None,
        };
        let capped = |n: &Node, side| CappedHub {
            id: n.core.id.clone(),
            side,
            shown: 10_000,
            more: Some(1),
        };
        let mut walk = Subgraph {
            nodes: vec![walked(&hub), walked(&hidden)],
            truncation: Truncation {
                capped_hubs: vec![
                    capped(&hub, Direction::Out),
                    capped(&hidden, Direction::In),
                    capped(&hub, Direction::In),
                ],
                ..Truncation::default()
            },
            ..Subgraph::default()
        };

        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_allow = Some(std::collections::HashSet::from([String::from(
            "code.Function",
        )]));
        let out = project_subgraph(&binding, &walk).expect("project");
        let got: Vec<_> = out
            .truncation
            .capped_hubs
            .iter()
            .map(|h| (h.id.as_str(), h.side.as_str(), h.shown, h.more))
            .collect();
        let hub_id = hub.core.id.as_str();
        assert_eq!(
            got,
            vec![
                (hub_id, "out", 10_000, Some(1)),
                (hub_id, "in", 10_000, Some(1))
            ]
        );
        let wire = serde_json::to_value(&out).expect("serialize");
        assert_eq!(
            wire["truncation"]["capped_hubs"][0],
            serde_json::json!({"id": hub_id, "side": "out", "shown": 10_000, "more": 1})
        );
        assert!(!wire.to_string().contains("hidden.rs"), "{wire}");

        walk.truncation.capped_hubs.clear();
        let out = project_subgraph(&ScopeBinding::unrestricted(), &walk).expect("project");
        let wire = serde_json::to_value(&out).expect("serialize");
        assert_eq!(
            wire["truncation"]["capped_hubs"],
            serde_json::json!([]),
            "always present, empty when none"
        );
    }

    /// One call answers an incoming-edge question, with the edges, and
    /// the node limit's cut is reported rather than silent.
    #[tokio::test]
    async fn hylla_graph_nav_returns_incoming_edges_in_one_call_and_reports_cuts() {
        use NavDirection::{In, Out};

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let hub = node(&artifact, "hub.rs", "code.Function", "hub");
        let a = node(&artifact, "a.rs", "code.Function", "a");
        let b = node(&artifact, "b.rs", "code.Function", "b");
        let callee = node(&artifact, "callee.rs", "code.Function", "callee");
        let edges = vec![
            edge(scope.clone(), &a, &hub, "calls"),
            edge(scope.clone(), &b, &hub, "imports"),
            edge(scope.clone(), &hub, &callee, "calls"),
        ];
        let server = server_with(
            vec![hub.clone(), a.clone(), b.clone(), callee.clone()],
            edges,
            scope,
            ScopeBinding::unrestricted(),
        )
        .await;

        let mut params = nav_params(hub.core.id.as_str(), &artifact, 1);
        params.direction = NavDirection::In;
        let incoming = server.run_graph_nav(params).await.expect("in");
        // Without a matching receipt even an empty list cannot rule out calls.
        for (case, start, direction, kind, count) in [
            ("incoming", &hub, In, "calls", 1),
            ("no callers", &a, In, "calls", 0),
            ("outgoing", &hub, Out, "calls", 1),
            ("no callees", &callee, Out, "calls", 0),
            ("importers", &hub, In, "imports", 1),
            ("imports", &b, Out, "imports", 1),
        ] {
            let mut query = nav_params(start.core.id.as_str(), &artifact, 1);
            query.direction = direction;
            query.edge_kinds = vec![kind.into()];
            let answer = server.run_graph_nav(query).await.expect(case);
            assert_eq!(answer.subgraph.edges.len(), count, "{case}");
            let wire = serde_json::to_value(answer).unwrap();
            assert!(wire.get("callers_may_be_incomplete").is_none(), "{case}");
            if kind == "calls" {
                let warning = &wire["calls_not_answered"];
                let reason = warning["reason"].as_str().expect(case);
                assert!(reason.contains("snapshot"), "{case}: {reason}");
                assert_eq!(warning, &serde_json::json!({"reason": reason}), "{case}");
            } else {
                assert!(wire.get("calls_not_answered").is_none(), "{case}");
            }
        }
        let mut names: Vec<_> = incoming
            .subgraph
            .nodes
            .iter()
            .map(|n| n.name.clone())
            .collect();
        names.sort();
        assert_eq!(names, vec!["a", "b", "hub"]);
        let mut kinds: Vec<_> = incoming
            .subgraph
            .edges
            .iter()
            .map(|e| (e.to.clone(), e.kind.clone()))
            .collect();
        kinds.sort();
        assert_eq!(
            kinds,
            vec![
                (hub.core.id.to_string(), "calls".to_string()),
                (hub.core.id.to_string(), "imports".to_string()),
            ]
        );

        let mut params = nav_params(hub.core.id.as_str(), &artifact, 1);
        params.direction = NavDirection::Both;
        params.edge_kinds = vec!["calls".into()];
        params.max_nodes = Some(2);
        let cut = server.run_graph_nav(params).await.expect("both");
        assert_eq!(cut.subgraph.nodes.len(), 2);
        assert_eq!(
            cut.subgraph.truncation.nodes_cut, 1,
            "b is an imports edge, not cut"
        );
        assert_eq!(
            (cut.max_nodes.value, cut.max_nodes.source),
            (2.0, crate::query_settings::ValueSource::Query)
        );
    }

    #[tokio::test]
    async fn hylla_graph_nav_scopes_calls_not_answered_to_the_walk_language() {
        use hylla_storage::{
            INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest, IngestFinalize,
        };
        use hylla_test_support::fixtures::make_changeset;
        use serde_json::json;

        let artifact = artifact();
        let candidate = Snapshot::committed(1).unwrap();
        let located = |name: &str, path: &str| {
            let mut node = make_located_node(&artifact, name, candidate.value(), REGION_HEX);
            node.core.locator.as_mut().unwrap().file_path = path.to_owned().into();
            node
        };
        let rust = located("rust_target", "target.rs");
        let ts = located("ts_target", "target.ts");
        let go = located("go_target", "target.go");
        let python = located("python_target", "target.py");
        // An unanswered caller can be outside the neighbourhood it affects.
        let rust_caller = located("rust_caller", "caller.rs");
        let ts_caller = located("ts_caller", "caller.ts");
        let rs_id = rust_caller.core.id.to_string();
        let ts_id = ts_caller.core.id.to_string();
        let payload_version = INGEST_RECEIPT_PAYLOAD_VERSION;
        // Exercise JSON traversal as well as the SQLite read. Only the final
        // few percent are padding; the rest are unrelated file gaps.
        let files: Vec<_> = (0..205_000)
            .map(|i| format!("src/{i:06}/{}.rs", "x".repeat(64)))
            .collect();
        let mut receipt_seed = serde_json::to_vec(&json!({
            "version": payload_version,
            "kind": "ingest_report_seed",
            "payload": {
                "unserved_languages": [],
                "servers_without_ready_signal": [{"language": "go", "command": "gopls"}, {"language": "rust", "command": "rust-analyzer"}],
                "call_hierarchy_gaps": [
                    {"node_id": rs_id, "path": "caller.rs", "reason": "no answer"},
                    {"node_id": ts_id, "path": "caller.ts", "reason": "timed out"}
                ],
                "call_gap_kinds": {(rs_id.as_str()): "code.Function", (ts_id.as_str()): "code.Function"},
                "unnamed_calls": [],
                "gap_files": files
            }
        }))
        .unwrap();
        assert!(receipt_seed.len() <= 17_000_000);
        receipt_seed.resize(17_000_000, b' ');
        let storage = SqliteStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let request_digest = IngestDigest::new("a".repeat(64)).unwrap();
        storage
            .apply_ingest_candidate(IngestCandidateApply {
                artifact: artifact.clone(),
                expected_base: None,
                expected_mutation_epoch: 0,
                candidate,
                publication_mapping: None,
                request_digest: request_digest.clone(),
                write_digest: IngestDigest::new("b".repeat(64)).unwrap(),
                changes: make_changeset(
                    Scope::Artifact(artifact.clone()),
                    vec![
                        rust.clone(),
                        ts.clone(),
                        go.clone(),
                        python.clone(),
                        rust_caller,
                        ts_caller,
                    ],
                ),
                embeddings: Vec::new(),
                payload_version,
                receipt_seed,
            })
            .await
            .expect("apply candidate");
        storage
            .finalize_ingest_candidate(IngestFinalize {
                artifact: artifact.clone(),
                candidate,
                publication_mapping: None,
                request_digest,
                payload_version,
                result_receipt: b"{}".to_vec(),
                split_label: None,
                structural_only: false,
            })
            .await
            .expect("publish candidate");
        let storage = Arc::new(storage);
        let server = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
        let rust_gap = json!({
            "functions": 1,
            "examples": [{"node_id": rs_id, "reason": "no answer"}],
            "unnamed": 0,
            "ready_signal_warning": hylla_ingest::NO_READY_SIGNAL_WARNING,
        });
        let ts_gap = json!({
            "functions": 1,
            "examples": [{"node_id": ts_id, "reason": "timed out"}],
            "unnamed": 0,
        });
        let go_warning = json!({"reason": hylla_ingest::NO_READY_SIGNAL_WARNING});
        for (case, target, expected) in [
            ("cold Rust", &rust, Some(&rust_gap)),
            ("second Rust", &rust, Some(&rust_gap)),
            ("TypeScript", &ts, Some(&ts_gap)),
            ("unready Go", &go, Some(&go_warning)),
            ("complete Python", &python, None),
        ] {
            let mut query = nav_params(target.core.id.as_str(), &artifact, 1);
            query.direction = NavDirection::In;
            query.edge_kinds = vec!["calls".into()];
            let Json(answer) = server
                .hylla_graph_nav_tool(Parameters(query))
                .await
                .expect(case);
            let wire = serde_json::to_value(answer).unwrap();
            assert_eq!(wire.get("calls_not_answered"), expected, "{case}");
        }

        // Replace the checkpoint, not the published graph. The next walk can
        // only see the old gap if the small projection of the large seed stuck.
        let next = Snapshot::committed(2).unwrap();
        storage
            .apply_ingest_candidate(IngestCandidateApply {
                artifact: artifact.clone(),
                expected_base: Some(candidate),
                expected_mutation_epoch: hylla_storage::Storage::artifact_mutation_epoch(
                    storage.as_ref(),
                    &artifact,
                )
                .await
                .unwrap(),
                candidate: next,
                publication_mapping: None,
                request_digest: IngestDigest::new("c".repeat(64)).unwrap(),
                write_digest: IngestDigest::new("d".repeat(64)).unwrap(),
                changes: make_changeset(Scope::Artifact(artifact.clone()), vec![]),
                embeddings: Vec::new(),
                payload_version,
                receipt_seed: b"{}".to_vec(),
            })
            .await
            .unwrap();
        let mut query = nav_params(rust.core.id.as_str(), &artifact, 1);
        query.direction = NavDirection::In;
        query.edge_kinds = vec!["calls".into()];
        let Json(answer) = server
            .hylla_graph_nav_tool(Parameters(query))
            .await
            .unwrap();
        let wire = serde_json::to_value(answer).unwrap();
        assert_eq!(wire["calls_not_answered"], rust_gap);
    }

    /// No pin reads latest; a bound spawn with no pin reads at its own ceiling,
    /// never past it.
    #[tokio::test]
    async fn hylla_graph_nav_with_no_pin_reads_the_latest_the_caller_may_see() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let start = node(&artifact, "start.rs", "code.Function", "start");
        let old = node(&artifact, "old.rs", "code.Function", "old");
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![start.clone(), old.clone()],
                edges: vec![edge(scope.clone(), &start, &old, "calls")],
            })
            .await
            .expect("band 1");
        let new = node_at(
            &artifact,
            "new.rs",
            "code.Function",
            "new",
            Snapshot::committed(2).unwrap(),
        );
        let mut late = edge(scope.clone(), &start, &new, "calls");
        late.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![new.clone()],
                edges: vec![late],
            })
            .await
            .expect("band 2");
        let storage: Arc<dyn hylla_storage::Storage> = Arc::new(storage);

        let mut params = nav_params(start.core.id.as_str(), &artifact, 1);
        params.version_pin = None;
        let unbound = HyllaServer::new(ScopeBinding::unrestricted(), storage.clone());
        let head = unbound.run_graph_nav(params).await.expect("unbound");
        assert_eq!(head.subgraph.nodes.len(), 3, "latest holds both callees");
        assert_eq!(head.read_at, Snapshot::committed(2).unwrap().value());

        let mut binding = ScopeBinding::unrestricted();
        binding.authority = Some(crate::AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: "snapshot:1000000".parse().unwrap(),
            version_range: None,
            identity: None,
        });
        let bound = HyllaServer::new(binding, storage);
        let mut params = nav_params(start.core.id.as_str(), &artifact, 1);
        params.version_pin = None;
        let ceiling = bound.run_graph_nav(params).await.expect("bound");
        assert_eq!(
            node_ids(&ceiling),
            vec![start.core.id.to_string(), old.core.id.to_string()],
            "a bound spawn with no pin reads its own ceiling"
        );
    }

    #[tokio::test]
    async fn hylla_graph_nav_raises_filtered_cycle_detected_for_an_all_hidden_loop() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let start = node(&artifact, "start.rs", "code.Function", "start");
        let loop_a = node(&artifact, "loop_a.rs", "code.Class", "loop_a");
        let loop_b = node(&artifact, "loop_b.rs", "code.Class", "loop_b");
        let edges = vec![
            edge(scope.clone(), &start, &loop_a, "calls"),
            edge(scope.clone(), &loop_a, &loop_b, "calls"),
            edge(scope.clone(), &loop_b, &loop_a, "calls"),
        ];

        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_allow = Some(std::collections::HashSet::from([String::from(
            "code.Function",
        )]));
        let server = server_with(vec![start.clone(), loop_a, loop_b], edges, scope, binding).await;

        let err = server
            .run_graph_nav(nav_params(&start.core.id.to_string(), &artifact, 4))
            .await
            .expect_err("an all-filtered cycle must fail loudly");
        assert!(matches!(
            err,
            ToolError::Scope(crate::McpError::FilteredCycleDetected { .. })
        ));
    }

    #[tokio::test]
    async fn hylla_imports_find_returns_the_importer_scope_filtered() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let importer = node(&artifact, "main.rs", "file.Source", "main.rs");
        let package = node(&artifact, "pkg-glamour", "code.Import", "glamour");
        let edges = vec![edge(scope.clone(), &importer, &package, "imports")];
        let server = server_with(
            vec![importer.clone(), package],
            edges,
            scope,
            ScopeBinding::unrestricted(),
        )
        .await;

        let out = server
            .run_imports_find(ImportsFindParams {
                import_name: "glamour".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some("@LATEST".into()),
                version_range: None,
            })
            .await
            .expect("imports_find");
        assert_eq!(out.items.len(), 1);
        assert_eq!(out.items[0].id, importer.core.id.to_string());
    }

    /// AC4/AC6: `graph_nav` never follows an edge whose target lives on another
    /// branch — the frontier is scope-pinned to the bound artifact+branch.
    #[tokio::test]
    async fn hylla_graph_nav_does_not_follow_a_cross_branch_edge() {
        let main = artifact();
        let dev = ArtifactRef::new("github.com/hylla-io/mcp-link-fixture", "dev").unwrap();
        let start = node(&main, "start.rs", "code.Function", "start");
        let main_scope = Scope::Artifact(main.clone());
        // A node with the SAME name on the dev branch (distinct id: ids embed
        // `@branch`) — the edge below points at it from a main node.
        let dev_target = node(&dev, "dev_target.rs", "code.Function", "dev_target");
        // Edge lives in the MAIN scope but its `to` endpoint is the dev node id.
        let cross = edge(main_scope.clone(), &start, &dev_target, "calls");

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: main_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![start.clone()],
                edges: vec![cross],
            })
            .await
            .expect("apply main");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(dev.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![dev_target.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply dev");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server
            .run_graph_nav(nav_params(&start.core.id.to_string(), &main, 3))
            .await
            .expect("graph_nav");
        assert_eq!(
            node_ids(&out),
            vec![start.core.id.to_string()],
            "the dev-branch target must never be reached from a main-bound walk"
        );
    }

    /// A `graph_nav` with no pin walks the latest band. The only edge
    /// to `late` opens at band 2, so reaching it proves the walk ran at HEAD,
    /// and the band-1 pin control proves it would not have otherwise.
    #[tokio::test]
    async fn hylla_graph_nav_without_a_pin_walks_the_latest() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let start = node(&artifact, "start.rs", "code.Function", "start");
        let late = node_at(
            &artifact,
            "late.rs",
            "code.Function",
            "late",
            Snapshot::committed(2).unwrap(),
        );
        let mut late_edge = edge(scope.clone(), &start, &late, "calls");
        late_edge.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        for (nodes, edges) in [
            (vec![start.clone()], Vec::new()),
            (vec![late.clone()], vec![late_edge]),
        ] {
            storage
                .apply(ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes,
                    edges,
                })
                .await
                .expect("apply");
        }
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let params = serde_json::from_value::<GraphNavParams>(serde_json::json!({
            "start": start.core.id.to_string(),
            "artifact_id": artifact.artifact_id.to_string(),
            "branch": artifact.branch.to_string(),
            "max_hops": 2,
        }))
        .expect("version_pin is optional");
        assert_eq!(
            node_ids(&server.run_graph_nav(params).await.expect("unpinned nav")),
            vec![start.core.id.to_string(), late.core.id.to_string()]
        );
        assert_eq!(
            node_ids(
                &server
                    .run_graph_nav(GraphNavParams {
                        version_pin: Some("snapshot:1000000".into()),
                        ..nav_params(&start.core.id.to_string(), &artifact, 2)
                    })
                    .await
                    .expect("band-1 nav")
            ),
            vec![start.core.id.to_string()],
            "control: a band-1 pin never reaches the band-2 edge"
        );
    }

    /// The pin is optional on the wire; the artifact and branch are not, and an
    /// unknown field is still loud.
    #[test]
    fn hylla_graph_nav_request_needs_artifact_and_branch_but_not_a_pin() {
        let params = serde_json::from_value::<GraphNavParams>(serde_json::json!({
            "start": "x",
            "artifact_id": "github.com/me/foo",
            "branch": "main",
            "max_hops": 2,
        }))
        .expect("no pin = latest");
        assert_eq!(params.version_pin, None);
        assert_eq!(params.direction, NavDirection::Out);

        let err = serde_json::from_value::<GraphNavParams>(serde_json::json!({
            "start": "x",
            "artifact_id": "github.com/me/foo",
            "max_hops": 2,
        }))
        .expect_err("branch is an identity key");
        assert!(err.to_string().contains("branch"));

        assert!(
            serde_json::from_value::<GraphNavParams>(serde_json::json!({
                "start": "x",
                "artifact_id": "github.com/me/foo",
                "branch": "main",
                "max_hops": 2,
                "dirction": "in",
            }))
            .is_err()
        );
    }

    /// AC6: an `imports_find` pinned at band N returns the importer's band-N
    /// name, never the band-N+1 rename — the endpoint is hydrated AS OF the pin,
    /// not at HEAD (the G14-B3 pin-drop-on-hydration falsification).
    #[tokio::test]
    async fn hylla_imports_find_pin_n_cannot_see_n_plus_1() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let importer_v1 = node_at(
            &artifact,
            "imp.rs",
            "file.Source",
            "oldimporter",
            Snapshot::committed(1).unwrap(),
        );
        let glamour = node(&artifact, "pkg-glamour", "code.Import", "glamour");
        let imports_edge = edge(scope.clone(), &importer_v1, &glamour, "imports");

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer_v1.clone(), glamour],
                edges: vec![imports_edge],
            })
            .await
            .expect("apply band 1");
        // A genuine rename of the SAME importer identity at band 2, which closes
        // the band-1 window and opens a band-2 one carrying the new name.
        let importer_v2 = node_at(
            &artifact,
            "imp.rs",
            "file.Source",
            "newimporter",
            Snapshot::committed(2).unwrap(),
        );
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer_v2],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 2 rename");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let params = |pin: &str| ImportsFindParams {
            import_name: "glamour".into(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
        };

        let unpinned = server
            .run_imports_find(ImportsFindParams {
                version_pin: None,
                ..params("snapshot:1000000")
            })
            .await
            .expect("imports_find unpinned");
        assert_eq!(
            unpinned
                .items
                .iter()
                .map(|h| h.name.as_str())
                .collect::<Vec<_>>(),
            vec!["newimporter"],
            "no pin reads the latest, never the closed band-1 name"
        );

        let at_1 = server
            .run_imports_find(params("snapshot:1000000"))
            .await
            .expect("imports_find band 1");
        assert_eq!(at_1.items.len(), 1);
        assert_eq!(
            at_1.items[0].name, "oldimporter",
            "a band-1 pin returns the band-1 importer name, never the band-2 rename"
        );

        let at_head = server
            .run_imports_find(params("@LATEST"))
            .await
            .expect("imports_find HEAD");
        assert_eq!(at_head.items.len(), 1);
        assert_eq!(
            at_head.items[0].name, "newimporter",
            "@LATEST (band 2) sees the renamed importer"
        );
    }

    /// AC6: an in-flight GDD working edit renaming the importer never surfaces
    /// in a committed-pinned `imports_find` — endpoint hydration skips working
    /// rows.
    #[tokio::test]
    async fn hylla_imports_find_working_row_never_surfaces() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        // Committed, located importer so a first-edit working advance has a real
        // open row to anchor on.
        let mut importer = make_located_node(
            &artifact,
            "wip.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        importer.core.name = "committedimporter".into();
        let glamour = node(&artifact, "pkg-glamour", "code.Import", "glamour");
        let imports_edge = edge(scope.clone(), &importer, &glamour, "imports");

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![importer.clone(), glamour],
                edges: vec![imports_edge],
            })
            .await
            .expect("apply committed");
        // In-flight working edit renaming the importer — never a committed row.
        let mut wip = make_located_node(&artifact, "wip.rs", 0, REGION_HEX);
        wip.core.name = "workinginflightimporter".into();
        storage
            .advance_working(WorkingAdvance {
                node: wip,
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_HEX).unwrap(),
            })
            .await
            .expect("advance working");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server
            .run_imports_find(ImportsFindParams {
                import_name: "glamour".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                version_pin: Some("@LATEST".into()),
                version_range: None,
            })
            .await
            .expect("imports_find");
        assert_eq!(out.items.len(), 1);
        assert_eq!(
            out.items[0].name, "committedimporter",
            "the working-band edit's name must never surface for a committed-pinned read"
        );
    }

    /// AC6: a main-bound `imports_find` never surfaces a dev-branch importer —
    /// the whole lookup is scope-pinned to the bound artifact+branch.
    #[tokio::test]
    async fn hylla_imports_find_branch_a_cannot_see_branch_b() {
        let main = artifact();
        let dev = ArtifactRef::new("github.com/hylla-io/mcp-link-fixture", "dev").unwrap();
        let main_scope = Scope::Artifact(main.clone());
        let dev_scope = Scope::Artifact(dev.clone());
        let main_importer = node(&main, "m.rs", "file.Source", "mainimporter");
        let main_glamour = node(&main, "pkg-glamour", "code.Import", "glamour");
        let dev_importer = node(&dev, "d.rs", "file.Source", "devimporter");
        let dev_glamour = node(&dev, "pkg-glamour", "code.Import", "glamour");
        let main_edge = edge(main_scope.clone(), &main_importer, &main_glamour, "imports");
        let dev_edge = edge(dev_scope.clone(), &dev_importer, &dev_glamour, "imports");

        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: main_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![main_importer.clone(), main_glamour],
                edges: vec![main_edge],
            })
            .await
            .expect("apply main");
        storage
            .apply(ChangeSet {
                scope: dev_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![dev_importer, dev_glamour],
                edges: vec![dev_edge],
            })
            .await
            .expect("apply dev");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server
            .run_imports_find(ImportsFindParams {
                import_name: "glamour".into(),
                artifact_id: main.artifact_id.to_string(),
                branch: main.branch.to_string(),
                version_pin: Some("@LATEST".into()),
                version_range: None,
            })
            .await
            .expect("imports_find main");
        let ids: Vec<_> = out.items.iter().map(|h| h.id.clone()).collect();
        assert_eq!(
            ids,
            vec![main_importer.core.id.to_string()],
            "a main-bound imports_find never surfaces a dev importer"
        );
    }
}
