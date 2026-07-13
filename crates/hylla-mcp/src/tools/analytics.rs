//! Graphify-parity analytics MCP tools: `hylla_god_nodes`,
//! `hylla_shortest_path`, `hylla_graph_stats`, `hylla_community`.
//!
//! Each is a thin `#[tool]` wrapper over the matching function in
//! `hylla_search::analytics` — this module's own job is wire-shape
//! translation (params → the underlying function's arguments, its typed
//! result → a `schemars`-derivable DTO) plus the scope-result filter every
//! read tool in this crate applies before returning (SPEC §1.1.16).

use std::num::NonZeroU32;

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::search::{ToolError, artifact_scope, parse_node_id, visible};
use crate::HyllaServer;

/// Wire params shared by every analytics tool that accepts an optional
/// artifact scope.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ScopedParams {
    /// Restrict to one artifact — must be given together with `branch`.
    #[serde(default)]
    pub artifact_id: Option<String>,
    /// The artifact's branch — must be given together with `artifact_id`.
    #[serde(default)]
    pub branch: Option<String>,
}

/// Wire params for `hylla_god_nodes`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GodNodesParams {
    /// Restrict to one artifact — must be given together with `branch`.
    #[serde(default)]
    pub artifact_id: Option<String>,
    /// The artifact's branch — must be given together with `artifact_id`.
    #[serde(default)]
    pub branch: Option<String>,
    /// Maximum number of ranked nodes to return; required (SPEC §1.1.22 NO
    /// SILENT CAPS — there is no default `limit`).
    pub limit: u32,
    /// Explicit kind allow-list overriding the default behavior-carrier
    /// filter (see [`hylla_search::analytics::is_behavior_carrier`]) — only
    /// nodes whose kind exactly matches one of these are ranked. Ignored
    /// when `include_all` is set. Empty (the default) means "use the
    /// behavior-carrier default", never "match nothing".
    #[serde(default)]
    pub include_kinds: Vec<String>,
    /// Rank every node touched by an edge regardless of kind, bypassing both
    /// the default behavior-carrier filter and `include_kinds`. Off by
    /// default: the bake-off bug this override exists for is exactly a
    /// caller who *wants* the unfiltered view for once, not the everyday
    /// case.
    #[serde(default)]
    pub include_all: bool,
}

/// One node's position in the global degree ranking, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NodeRankDto {
    /// The ranked node's id.
    pub id: String,
    /// Human-readable display name.
    pub name: String,
    /// Structural kind.
    pub kind: String,
    /// Count of edges terminating at this node.
    pub in_degree: u64,
    /// Count of edges originating at this node.
    pub out_degree: u64,
}

/// `hylla_god_nodes` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GodNodesOutput {
    /// The ranked, scope-visible nodes (highest degree first).
    pub items: Vec<NodeRankDto>,
    /// True when `limit` cut the ranking short.
    pub truncated: bool,
    /// Which kind filter this ranking applied — SPEC §1.1.22 NO SILENT
    /// CAPS: a caller must always be told whether they saw the default
    /// behavior-carrier-only view, an `include_kinds` override, or the
    /// fully unfiltered `include_all` ranking, never left to assume "every
    /// node" when it wasn't.
    pub kind_filter_applied: String,
}

/// Wire params for `hylla_shortest_path`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShortestPathParams {
    /// Restrict to one artifact — must be given together with `branch`.
    #[serde(default)]
    pub artifact_id: Option<String>,
    /// The artifact's branch — must be given together with `artifact_id`.
    #[serde(default)]
    pub branch: Option<String>,
    /// The path's starting node id.
    pub from: String,
    /// The path's ending node id.
    pub to: String,
}

/// `hylla_shortest_path` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShortestPathOutput {
    /// Every hop of the shortest directed path, `from` first and `to` last
    /// inclusive, or `None` if no path exists. Unlike `hylla_graph_nav`,
    /// [`hylla_search::analytics::shortest_path`] carries no per-hop `kind`
    /// this tool could scope-filter on — a caller resolving hop kinds should
    /// follow up with `hylla_node_full` per id.
    pub path: Option<Vec<String>>,
}

/// `hylla_graph_stats` output — mirrors [`hylla_search::analytics::GraphStats`]
/// field-for-field; already plain-`String`-keyed maps, so no DTO conversion
/// beyond the type itself is needed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphStatsOutput {
    /// Total node count across every kind.
    pub node_count: u64,
    /// Total edge count across every kind.
    pub edge_count: u64,
    /// Node count per structural kind.
    pub nodes_by_kind: std::collections::BTreeMap<String, u64>,
    /// Edge count per relationship kind.
    pub edges_by_kind: std::collections::BTreeMap<String, u64>,
    /// Edge count per confidence tier.
    pub edges_by_confidence_tier: std::collections::BTreeMap<String, u64>,
}

/// One concept group, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CommunityDto {
    /// The concept node's id.
    pub concept_id: String,
    /// The concept's stable slug.
    pub slug: String,
    /// A human-readable group label.
    pub summary: String,
    /// Every node expressing this concept, scope-filtered.
    pub members: Vec<String>,
}

/// `hylla_community` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CommunityOutput {
    /// Every corpus concept group, scope-filtered on membership.
    pub communities: Vec<CommunityDto>,
}

#[tool_router(router = analytics_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Global degree/centrality ranking (graphify parity).
    #[tool(
        name = "hylla_god_nodes",
        description = "Ranks nodes by total edge degree, scope-filtered, bounded by an explicit limit."
    )]
    async fn hylla_god_nodes_tool(
        &self,
        Parameters(params): Parameters<GodNodesParams>,
    ) -> Result<Json<GodNodesOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_god_nodes")?;
        self.run_god_nodes(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Unweighted shortest path between two nodes (graphify parity).
    #[tool(
        name = "hylla_shortest_path",
        description = "Finds the fewest-hops directed path between two nodes, scope-filtered."
    )]
    async fn hylla_shortest_path_tool(
        &self,
        Parameters(params): Parameters<ShortestPathParams>,
    ) -> Result<Json<ShortestPathOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_shortest_path")?;
        self.run_shortest_path(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Whole-scope node/edge/kind counts (graphify parity).
    #[tool(
        name = "hylla_graph_stats",
        description = "Exhaustive node/edge counts by kind and confidence tier for a scope."
    )]
    async fn hylla_graph_stats_tool(
        &self,
        Parameters(params): Parameters<ScopedParams>,
    ) -> Result<Json<GraphStatsOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_stats")?;
        self.run_graph_stats(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Corpus concept groups with full membership (graphify parity).
    #[tool(
        name = "hylla_community",
        description = "Lists corpus concept groups as communities with their member nodes."
    )]
    async fn hylla_community_tool(&self) -> Result<Json<CommunityOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_community")?;
        self.run_community()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

/// Renders a [`hylla_search::analytics::KindFilter`] as the human-readable
/// string [`GodNodesOutput::kind_filter_applied`] reports — kept as a plain
/// `String` on the DTO (rather than re-deriving `schemars`/`Serialize` for an
/// upstream enum this crate doesn't own) while still stating exactly which
/// filter ran, per this module's SPEC §1.1.22 no-silent-caps doc comment.
fn describe_kind_filter(filter: &hylla_search::analytics::KindFilter) -> String {
    use hylla_search::analytics::KindFilter;
    match filter {
        KindFilter::All => "include_all: every touched node, regardless of kind".to_string(),
        KindFilter::Include { include_kinds } => {
            format!("include_kinds override: {}", include_kinds.join(", "))
        }
        KindFilter::BehaviorCarrierDefault => {
            "default: behavior-carrier kinds only (named code declarations + doc sections)"
                .to_string()
        }
    }
}

impl HyllaServer {
    async fn run_god_nodes(&self, params: GodNodesParams) -> Result<GodNodesOutput, ToolError> {
        let scope = artifact_scope(params.artifact_id.as_deref(), params.branch.as_deref())?;
        let limit = NonZeroU32::new(params.limit).ok_or(ToolError::ZeroBound { field: "limit" })?;

        let result = hylla_search::analytics::god_nodes(
            self.storage(),
            scope,
            limit,
            &params.include_kinds,
            params.include_all,
        )
        .await?;
        let kind_filter_applied = describe_kind_filter(&result.kind_filter);
        let scope_binding = self.scope();
        let items = result
            .page
            .items
            .into_iter()
            .filter(|rank| visible(scope_binding, &rank.kind, None))
            .map(|rank| NodeRankDto {
                id: rank.id.to_string(),
                name: rank.name,
                kind: rank.kind,
                in_degree: rank.in_degree,
                out_degree: rank.out_degree,
            })
            .collect();

        Ok(GodNodesOutput {
            items,
            truncated: result.page.truncated,
            kind_filter_applied,
        })
    }

    async fn run_shortest_path(
        &self,
        params: ShortestPathParams,
    ) -> Result<ShortestPathOutput, ToolError> {
        let scope = artifact_scope(params.artifact_id.as_deref(), params.branch.as_deref())?;
        let from = parse_node_id(params.from);
        let to = parse_node_id(params.to);

        let found = hylla_search::analytics::shortest_path(self.storage(), scope, from, to).await?;
        Ok(ShortestPathOutput {
            path: found.map(|hops| hops.into_iter().map(|id| id.to_string()).collect()),
        })
    }

    async fn run_graph_stats(&self, params: ScopedParams) -> Result<GraphStatsOutput, ToolError> {
        let scope = artifact_scope(params.artifact_id.as_deref(), params.branch.as_deref())?;
        let stats = hylla_search::analytics::graph_stats(self.storage(), scope).await?;
        Ok(GraphStatsOutput {
            node_count: stats.node_count,
            edge_count: stats.edge_count,
            nodes_by_kind: stats.nodes_by_kind,
            edges_by_kind: stats.edges_by_kind,
            edges_by_confidence_tier: stats.edges_by_confidence_tier,
        })
    }

    async fn run_community(&self) -> Result<CommunityOutput, ToolError> {
        // Every `Community` is rooted at a `concept.Concept` node (see
        // `hylla_search::analytics::get_community`'s own doc), so the
        // concept-level gate is the same check for all of them; individual
        // member kinds aren't checked because `Community` doesn't carry
        // per-member kind data to filter on (a caller wanting per-member
        // scope-gating should follow up with `hylla_node_full`).
        let concept_kind_visible = visible(self.scope(), "concept.Concept", None);
        if !concept_kind_visible {
            return Ok(CommunityOutput {
                communities: Vec::new(),
            });
        }

        let communities = hylla_search::analytics::get_community(self.storage())
            .await?
            .into_iter()
            .map(|c| CommunityDto {
                concept_id: c.concept_id.to_string(),
                slug: c.slug,
                summary: c.summary,
                members: c.members.into_iter().map(|id| id.to_string()).collect(),
            })
            .collect();
        Ok(CommunityOutput { communities })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_concept::handlers::corpus_concept_namespace;
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-analytics-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str, name: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: None,
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn edge(scope: Scope, from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope,
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    async fn server_with(
        nodes: Vec<Node>,
        edges: Vec<Edge>,
        scope: Scope,
        binding: ScopeBinding,
    ) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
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
    async fn hylla_god_nodes_ranks_the_hub_first_and_reports_no_truncation() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let hub = node(&artifact, "hub.rs", "code.Function", "hub");
        let leaf = node(&artifact, "leaf.rs", "code.Function", "leaf");
        let edges = vec![edge(scope.clone(), &hub, &leaf)];
        let server = server_with(
            vec![hub.clone(), leaf],
            edges,
            scope,
            ScopeBinding::unrestricted(),
        )
        .await;

        let out = server
            .run_god_nodes(GodNodesParams {
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                limit: 10,
                include_kinds: Vec::new(),
                include_all: false,
            })
            .await
            .expect("god_nodes");
        assert!(!out.truncated);
        assert_eq!(out.items[0].id, hub.core.id.to_string());
        assert!(
            out.kind_filter_applied.contains("default"),
            "the tool must state which kind filter it applied: {}",
            out.kind_filter_applied
        );
    }

    /// The bake-off fix, exercised through the MCP tool: a data-grammar JSON
    /// node with far higher raw degree than a real code decl must not win
    /// the ranking by default, but `include_all` must recover it.
    #[tokio::test]
    async fn hylla_god_nodes_excludes_data_grammar_kinds_by_default_and_recovers_them_with_include_all()
     {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let decl = node(&artifact, "real.rs", "code.function_item", "RealFunction");
        let blob = node(&artifact, "blob.json", "code.object", "blob.json");
        let leaf = node(&artifact, "leaf.rs", "code.function_item", "leaf");
        let edges = vec![
            edge(scope.clone(), &decl, &leaf),
            edge(scope.clone(), &blob, &leaf),
            edge(scope.clone(), &blob, &leaf),
            edge(scope.clone(), &blob, &leaf),
        ];
        let server = server_with(
            vec![decl.clone(), blob.clone(), leaf],
            edges,
            scope,
            ScopeBinding::unrestricted(),
        )
        .await;

        let default_params = GodNodesParams {
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            limit: 10,
            include_kinds: Vec::new(),
            include_all: false,
        };
        let default_out = server
            .run_god_nodes(default_params)
            .await
            .expect("god_nodes default");
        assert!(
            default_out.items.iter().all(|i| i.kind != "code.object"),
            "the JSON blob's data-grammar kind must not appear in the default ranking"
        );

        let include_all_params = GodNodesParams {
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            limit: 10,
            include_kinds: Vec::new(),
            include_all: true,
        };
        let include_all_out = server
            .run_god_nodes(include_all_params)
            .await
            .expect("god_nodes include_all");
        assert!(
            include_all_out
                .items
                .iter()
                .any(|i| i.kind == "code.object"),
            "include_all must recover the JSON blob node"
        );
        assert!(include_all_out.kind_filter_applied.contains("include_all"));
    }

    #[tokio::test]
    async fn hylla_god_nodes_rejects_a_zero_limit() {
        let server = server_with(
            Vec::new(),
            Vec::new(),
            Scope::Artifact(artifact()),
            ScopeBinding::unrestricted(),
        )
        .await;
        let err = server
            .run_god_nodes(GodNodesParams {
                artifact_id: None,
                branch: None,
                limit: 0,
                include_kinds: Vec::new(),
                include_all: false,
            })
            .await
            .expect_err("limit=0 must be rejected");
        assert!(matches!(err, ToolError::ZeroBound { field: "limit" }));
    }

    #[tokio::test]
    async fn hylla_shortest_path_returns_every_hop_of_the_only_route() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs", "code.Function", "a");
        let b = node(&artifact, "b.rs", "code.Function", "b");
        let c = node(&artifact, "c.rs", "code.Function", "c");
        let edges = vec![edge(scope.clone(), &a, &b), edge(scope.clone(), &b, &c)];
        let server = server_with(
            vec![a.clone(), b.clone(), c.clone()],
            edges,
            scope,
            ScopeBinding::unrestricted(),
        )
        .await;

        let out = server
            .run_shortest_path(ShortestPathParams {
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: a.core.id.to_string(),
                to: c.core.id.to_string(),
            })
            .await
            .expect("shortest_path");
        assert_eq!(
            out.path,
            Some(vec![
                a.core.id.to_string(),
                b.core.id.to_string(),
                c.core.id.to_string()
            ])
        );
    }

    #[tokio::test]
    async fn hylla_graph_stats_counts_nodes_and_edges() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs", "code.Function", "a");
        let b = node(&artifact, "b.rs", "code.Function", "b");
        let edges = vec![edge(scope.clone(), &a, &b)];
        let server = server_with(vec![a, b], edges, scope, ScopeBinding::unrestricted()).await;

        let out = server
            .run_graph_stats(ScopedParams {
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
            })
            .await
            .expect("graph_stats");
        assert_eq!(out.node_count, 2);
        assert_eq!(out.edge_count, 1);
    }

    #[tokio::test]
    async fn hylla_community_lists_a_concept_with_its_members() {
        let artifact = artifact();
        let concept_artifact = corpus_concept_namespace();
        let concept = Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&concept_artifact)
                    .segment("binary-search")
                    .build(),
                scope: Scope::Corpus,
                kind: "concept.Concept".into(),
                name: "binary-search".into(),
                locator: None,
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        };
        let member = node(&artifact, "member.rs", "code.Function", "member");
        let expresses = Edge {
            from: member.core.id.clone(),
            to: concept.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("expresses".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            version: SnapshotWindow::open(Snapshot::new(1)),
        };

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![concept.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("concept apply");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact),
                evict_file_paths: Vec::new(),
                nodes: vec![member.clone()],
                edges: vec![expresses],
            })
            .await
            .expect("member apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server.run_community().await.expect("community");
        assert_eq!(out.communities.len(), 1);
        assert_eq!(out.communities[0].slug, "binary-search");
        assert_eq!(out.communities[0].members, vec![member.core.id.to_string()]);
    }
}
