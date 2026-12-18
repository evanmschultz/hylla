//! Graphify-parity analytics MCP tools: `hylla_god_nodes`,
//! `hylla_shortest_path`, `hylla_graph_stats`, `hylla_concept_group`.
//!
//! Each is a thin `#[tool]` wrapper over the matching function in
//! `hylla_search::analytics` — this module's own job is wire-shape
//! translation (params → the underlying function's arguments, its typed
//! result → a `schemars`-derivable DTO) plus the scope-result filter every
//! read tool in this crate applies before returning.

use std::num::NonZeroU32;

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::search::{ToolError, parse_node_id, visible};
use crate::HyllaServer;

/// Wire params for `hylla_graph_stats` — the mandatory authority triple every
/// bounded read tool now carries (G14-B4a): the aggregate is
/// artifact/branch/snapshot-pinned BEFORE any storage touch via
/// [`HyllaServer::resolve_authority`], never the retired optional-pair widening.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphStatsParams {
    /// The bound artifact this aggregate reads — MANDATORY authority.
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot pin this read is fixed at, in canonical wire spelling
    /// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`).
    /// Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`); resolved upper may never
    /// exceed the pin.
    #[serde(default)]
    pub version_range: Option<String>,
}

/// Wire params for `hylla_god_nodes`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GodNodesParams {
    /// The bound artifact this ranking reads — MANDATORY authority.
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot pin this read is fixed at, in canonical wire spelling
    /// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`).
    /// Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`); resolved upper may never
    /// exceed the pin.
    #[serde(default)]
    pub version_range: Option<String>,
    /// Maximum number of ranked nodes to return; required (NO SILENT CAPS —
    /// there is no default `limit`).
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
    /// The snapshot used for this ranking.
    pub read_at: i64,
    /// The ranked, scope-visible nodes (highest degree first).
    pub items: Vec<NodeRankDto>,
    /// True when `limit` cut the ranking short.
    pub truncated: bool,
    /// Which kind filter this ranking applied — NO SILENT CAPS: a caller
    /// must always be told whether they saw the default
    /// behavior-carrier-only view, an `include_kinds` override, or the
    /// fully unfiltered `include_all` ranking, never left to assume "every
    /// node" when it wasn't.
    pub kind_filter_applied: String,
}

/// Wire params for `hylla_shortest_path`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShortestPathParams {
    /// The bound artifact this search reads — MANDATORY authority.
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot pin this read is fixed at, in canonical wire spelling
    /// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`).
    /// Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`); resolved upper may never
    /// exceed the pin.
    #[serde(default)]
    pub version_range: Option<String>,
    /// The path's starting node id.
    pub from: String,
    /// The path's ending node id.
    pub to: String,
}

/// `hylla_shortest_path` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShortestPathOutput {
    /// The snapshot used for this path search.
    pub read_at: i64,
    /// Every hop of the shortest directed path, `from` first and `to` last
    /// inclusive, or `None` with a reason when no path was found. Unlike `hylla_graph_nav`,
    /// [`hylla_search::analytics::shortest_path()`] carries no per-hop `kind`
    /// this tool could scope-filter on — a caller resolving hop kinds should
    /// follow up with `hylla_node_full` per id.
    pub path: Option<Vec<String>>,
    /// On a miss, whether the search finished or which limit stopped it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// `hylla_graph_stats` output — mirrors [`hylla_search::analytics::GraphStats`]
/// field-for-field; already plain-`String`-keyed maps, so no DTO conversion
/// beyond the type itself is needed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphStatsOutput {
    /// The snapshot used for these counts.
    pub read_at: i64,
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

/// Wire params for `hylla_concept_group` (G14-B4b): the concept CATALOGUE is
/// corpus-global metadata, but MEMBERSHIP is authority-pinned — a bound call
/// returns only the members reachable at this artifact/branch/snapshot, never
/// every branch's members. Carries the same mandatory authority triple every
/// bounded read tool does.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptGroupParams {
    /// The bound artifact whose members this read surfaces — MANDATORY
    /// authority.
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot pin membership is fixed at, in canonical wire spelling
    /// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`).
    /// Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`); resolved upper may never
    /// exceed the pin.
    #[serde(default)]
    pub version_range: Option<String>,
}

/// One concept group, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConceptGroupDto {
    /// The concept node's id.
    pub concept_id: String,
    /// The concept's stable slug.
    pub slug: String,
    /// The concept's grounded summary, as its mint wrote it. Never the slug. Empty only when
    /// `summary_missing` is set.
    pub summary: String,
    /// `true` when the concept holds no grounded summary yet. The group is still listed with its
    /// members; one unfinished concept never fails the call.
    pub summary_missing: bool,
    /// Every node expressing this concept, scope-filtered.
    pub members: Vec<String>,
}

/// `hylla_concept_group` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConceptGroupOutput {
    /// Every corpus concept group, scope-filtered on membership.
    pub concept_groups: Vec<ConceptGroupDto>,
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
        description = "Finds the shortest directed path at the snapshot. If path is null, reason says whether the search finished or hit a limit."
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
        Parameters(params): Parameters<GraphStatsParams>,
    ) -> Result<Json<GraphStatsOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_stats")?;
        self.run_graph_stats(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Corpus concept groups with authority-pinned membership (graphify
    /// parity).
    #[tool(
        name = "hylla_concept_group",
        description = "Lists corpus concept groups; membership pinned to the bound artifact/branch/snapshot."
    )]
    async fn hylla_concept_group_tool(
        &self,
        Parameters(params): Parameters<ConceptGroupParams>,
    ) -> Result<Json<ConceptGroupOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_concept_group")?;
        self.run_concept_group(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

/// Renders a [`hylla_search::analytics::KindFilter`] as the human-readable
/// string [`GodNodesOutput::kind_filter_applied`] reports — kept as a plain
/// `String` on the DTO (rather than re-deriving `schemars`/`Serialize` for an
/// upstream enum this crate doesn't own) while still stating exactly which
/// filter ran (no silent caps).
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
        // Authority mandatory: artifact+branch+snapshot resolved BEFORE storage;
        // `bounded.at` (the resolved pin) bounds EVERY inner node/edge stream,
        // and the bound artifact scope replaces the retired optional-pair
        // widening (G14-B4a temporal correctness).
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let limit = NonZeroU32::new(params.limit).ok_or(ToolError::ZeroBound { field: "limit" })?;

        let result = hylla_search::analytics::god_nodes(
            self.storage(),
            Some(scope),
            bounded.at,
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
            read_at: super::link::read_at(bounded.at),
            items,
            truncated: result.page.truncated,
            kind_filter_applied,
        })
    }

    async fn run_shortest_path(
        &self,
        params: ShortestPathParams,
    ) -> Result<ShortestPathOutput, ToolError> {
        // Authority mandatory: `bounded.at` bounds every per-frontier edge query,
        // so a route through a node/edge that only exists at a later band is
        // genuinely unreachable at an earlier pin (G14-B4a temporal correctness).
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let from = parse_node_id(params.from);
        let to = parse_node_id(params.to);

        use hylla_search::{
            SearchError,
            analytics::shortest_path::{DEFAULT_MAX_DEPTH, PathResult, shortest_path_result},
        };
        let (found, reason) =
            match shortest_path_result(self.storage(), scope, bounded.at, from, to).await {
                Ok(PathResult::Found(path)) => (Some(path), None),
                Ok(PathResult::Missing(ids)) => (
                    None,
                    Some(
                        ids.iter()
                            .map(|id| format!("node {id} not found at this snapshot"))
                            .collect::<Vec<_>>()
                            .join("; "),
                    ),
                ),
                Ok(PathResult::Unreachable) => (
                    None,
                    Some(format!(
                        "no path within {DEFAULT_MAX_DEPTH} steps: search complete"
                    )),
                ),
                Err(SearchError::MaxDepthExceeded { max_depth }) => (
                    None,
                    Some(format!(
                        "no path within {max_depth} steps: step limit reached"
                    )),
                ),
                Err(error @ SearchError::LinkBudgetExceeded { .. }) => {
                    (None, Some(error.to_string()))
                }
                Err(SearchError::NodeBudgetExceeded { node_budget }) => (
                    None,
                    Some(format!(
                        "search stopped at the limit of {node_budget} visited nodes"
                    )),
                ),
                Err(error) => return Err(error.into()),
            };
        Ok(ShortestPathOutput {
            reason,
            read_at: super::link::read_at(bounded.at),
            path: found.map(|hops| hops.into_iter().map(|id| id.to_string()).collect()),
        })
    }

    async fn run_graph_stats(
        &self,
        params: GraphStatsParams,
    ) -> Result<GraphStatsOutput, ToolError> {
        // Authority mandatory: counts are AS OF `bounded.at`, never a
        // HEAD-unbounded aggregate over another branch/band (G14-B4a).
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let stats =
            hylla_search::analytics::graph_stats(self.storage(), Some(scope), bounded.at).await?;
        Ok(GraphStatsOutput {
            read_at: super::link::read_at(bounded.at),
            node_count: stats.node_count,
            edge_count: stats.edge_count,
            nodes_by_kind: stats.nodes_by_kind,
            edges_by_kind: stats.edges_by_kind,
            edges_by_confidence_tier: stats.edges_by_confidence_tier,
        })
    }

    async fn run_concept_group(
        &self,
        params: ConceptGroupParams,
    ) -> Result<ConceptGroupOutput, ToolError> {
        // Authority mandatory: membership is pinned to ONE artifact+branch AS OF
        // `bounded.at` BEFORE any storage touch (G14-B4b). The concept CATALOGUE
        // stays corpus-global (metadata, one per slug); only the members are
        // scope/snapshot-bounded, so a bound spawn never sees another branch's
        // members or a not-yet-committed successor's.
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;

        // Every `ConceptGroup` is rooted at a `concept.Concept` node (see
        // `hylla_search::analytics::get_concept_group_bounded`'s own doc), so
        // the concept-level gate is the same check for all of them; individual
        // member kinds aren't checked because `ConceptGroup` doesn't carry
        // per-member kind data to filter on (a caller wanting per-member
        // scope-gating should follow up with `hylla_node_full`).
        let concept_kind_visible = visible(self.scope(), "concept.Concept", None);
        if !concept_kind_visible {
            return Ok(ConceptGroupOutput {
                concept_groups: Vec::new(),
            });
        }

        let member_scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let concept_groups = hylla_search::analytics::get_concept_group_bounded(
            self.storage(),
            Some(member_scope),
            Some(bounded.at),
        )
        .await?
        .into_iter()
        .map(|c| ConceptGroupDto {
            concept_id: c.concept_id.to_string(),
            slug: c.slug,
            summary: c.summary,
            summary_missing: c.summary_missing,
            members: c.members.into_iter().map(|id| id.to_string()).collect(),
        })
        .collect();
        Ok(ConceptGroupOutput { concept_groups })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_concept::handlers::corpus_concept_namespace;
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
    /// Wire pin spelling for committed band 1 (`committed(1).value() == SCALE`).
    const PIN_BAND_1: &str = "snapshot:1000000";
    /// Wire pin spelling for committed band 2.
    const PIN_BAND_2: &str = "snapshot:2000000";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-analytics-fixture", "main").unwrap()
    }

    fn dev_artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-analytics-fixture", "dev").unwrap()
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

    /// Full-authority `hylla_god_nodes` params pinned at `pin`, default filter.
    fn god_params(artifact: &ArtifactRef, pin: &str) -> GodNodesParams {
        GodNodesParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
            limit: 10,
            include_kinds: Vec::new(),
            include_all: false,
        }
    }

    fn stats_params(artifact: &ArtifactRef, pin: &str) -> GraphStatsParams {
        GraphStatsParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
        }
    }

    fn concept_group_params(artifact: &ArtifactRef, pin: &str) -> ConceptGroupParams {
        ConceptGroupParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
        }
    }

    fn path_params(artifact: &ArtifactRef, pin: &str, from: &str, to: &str) -> ShortestPathParams {
        ShortestPathParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
            from: from.into(),
            to: to.into(),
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

    /// Applies each `(scope, nodes, edges)` changeset in order so a fixture can
    /// span multiple committed bands and/or branches (forward-only per
    /// artifact+branch); a single `apply` cannot mint band N then band N+1.
    async fn server_with_bands(
        changesets: Vec<(Scope, Vec<Node>, Vec<Edge>)>,
        binding: ScopeBinding,
    ) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        for (scope, nodes, edges) in changesets {
            storage
                .apply(ChangeSet {
                    scope,
                    evict_file_paths: Vec::new(),
                    nodes,
                    edges,
                })
                .await
                .expect("apply band");
        }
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
            .run_god_nodes(god_params(&artifact, PIN_BAND_1))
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
        // One `blob -> leaf` edge — the prior triple was the SAME identity
        // (family/relation/version), which collapsed to one row under the old
        // silent last-wins upsert; a duplicate-identity batch is now rejected
        // LOUD, so the redundant copies are dropped (degree is unchanged —
        // they never counted as distinct edges).
        let edges = vec![
            edge(scope.clone(), &decl, &leaf),
            edge(scope.clone(), &blob, &leaf),
        ];
        let server = server_with(
            vec![decl.clone(), blob.clone(), leaf],
            edges,
            scope,
            ScopeBinding::unrestricted(),
        )
        .await;

        let default_out = server
            .run_god_nodes(god_params(&artifact, PIN_BAND_1))
            .await
            .expect("god_nodes default");
        assert!(
            default_out.items.iter().all(|i| i.kind != "code.object"),
            "the JSON blob's data-grammar kind must not appear in the default ranking"
        );

        let include_all_params = GodNodesParams {
            include_all: true,
            ..god_params(&artifact, PIN_BAND_1)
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
        let artifact = artifact();
        let server = server_with(
            vec![node(&artifact, "a.rs", "code.Function", "a")],
            Vec::new(),
            Scope::Artifact(artifact.clone()),
            ScopeBinding::unrestricted(),
        )
        .await;
        let err = server
            .run_god_nodes(GodNodesParams {
                limit: 0,
                ..god_params(&artifact, PIN_BAND_1)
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
            .run_shortest_path(path_params(
                &artifact,
                PIN_BAND_1,
                &a.core.id.to_string(),
                &c.core.id.to_string(),
            ))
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
    async fn hylla_shortest_path_names_missing_endpoints_at_the_snapshot() {
        let (server, a, c, _) = temporal_server().await;
        let here = a.core.id.as_str();
        let absent = c.core.id.as_str();
        for (from, to) in [(here, absent), (absent, here), (absent, absent)] {
            let out = server
                .run_shortest_path(path_params(&artifact(), PIN_BAND_1, from, to))
                .await
                .unwrap();
            assert_eq!(out.path, None);
            assert_eq!(
                out.reason,
                Some(format!("node {absent} not found at this snapshot"))
            );
        }
    }

    #[tokio::test]
    async fn hylla_shortest_path_names_exhaustion_and_step_limits() {
        let a = artifact();
        let scope = Scope::Artifact(a.clone());
        let nodes: Vec<_> = (0..66)
            .map(|i| node(&a, &format!("n{i}"), "code.Function", "step"))
            .collect();
        let edges = nodes
            .windows(2)
            .map(|pair| edge(scope.clone(), &pair[0], &pair[1]))
            .collect();
        let start = nodes[0].core.id.to_string();
        let end = nodes[65].core.id.to_string();
        let server = server_with(nodes, edges, scope, ScopeBinding::unrestricted()).await;
        for (from, to, reason) in [
            (&end, &start, "no path within 64 steps: search complete"),
            (&start, &end, "no path within 64 steps: step limit reached"),
        ] {
            let output = server
                .run_shortest_path(path_params(&a, PIN_BAND_1, from, to))
                .await
                .unwrap();
            let wire = serde_json::to_value(output).unwrap();
            assert!(wire["path"].is_null());
            assert_eq!(wire["reason"], reason);
        }
    }

    #[tokio::test]
    async fn hylla_shortest_path_names_the_link_limit_on_a_dense_cycle() {
        let a = artifact();
        let scope = Scope::Artifact(a.clone());
        let mut nodes: Vec<_> = (0..145)
            .map(|i| node(&a, &format!("n{i}"), "code.Function", "step"))
            .collect();
        let mut edges = Vec::new();
        for from in &nodes {
            for to in &nodes {
                if from.core.id != to.core.id {
                    edges.push(edge(scope.clone(), from, to));
                }
            }
        }
        let isolated = node(&a, "isolated", "code.Function", "isolated");
        let params = path_params(
            &a,
            PIN_BAND_1,
            nodes[0].core.id.as_str(),
            isolated.core.id.as_str(),
        );
        nodes.push(isolated);
        let server = server_with(nodes, edges, scope, ScopeBinding::unrestricted()).await;
        let out = server.run_shortest_path(params).await.unwrap();
        assert_eq!(out.path, None);
        assert_eq!(
            out.reason.as_deref(),
            Some("search stopped at the limit of 20000 links examined")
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
            .run_graph_stats(stats_params(&artifact, PIN_BAND_1))
            .await
            .expect("graph_stats");
        assert_eq!(out.node_count, 2);
        assert_eq!(out.edge_count, 1);
    }

    // --- AC4 temporal/authority matrix, per rewired tool -------------------

    /// A two-band, two-branch fixture: main carries `a -> b` at band 1 and a
    /// band-2-only node `c` (with `a -> c`); dev carries a RANKABLE `d -> e`
    /// (so a branch-leak would actually surface `d`, not merely omit an
    /// edgeless node).
    async fn temporal_server() -> (HyllaServer, Node, Node, Node) {
        let main = artifact();
        let dev = dev_artifact();
        let main_scope = Scope::Artifact(main.clone());
        let dev_scope = Scope::Artifact(dev.clone());
        let a = node(&main, "a.rs", "code.Function", "a");
        let b = node(&main, "b.rs", "code.Function", "b");
        let two = Snapshot::committed(2).unwrap();
        let c = node_at(&main, "c.rs", "code.Function", "c", two);
        let d = node(&dev, "d.rs", "code.Function", "d");
        let e = node(&dev, "e.rs", "code.Function", "e");
        let server = server_with_bands(
            vec![
                (
                    main_scope.clone(),
                    vec![a.clone(), b.clone()],
                    vec![edge(main_scope.clone(), &a, &b)],
                ),
                (
                    main_scope.clone(),
                    vec![c.clone()],
                    vec![edge_at(main_scope.clone(), &a, &c, two)],
                ),
                (
                    dev_scope.clone(),
                    vec![d.clone(), e.clone()],
                    vec![edge(dev_scope.clone(), &d, &e)],
                ),
            ],
            ScopeBinding::unrestricted(),
        )
        .await;
        (server, a, c, d)
    }

    #[tokio::test]
    async fn hylla_god_nodes_pin_n_cannot_see_n_plus_1() {
        let (server, _a, c, _d) = temporal_server().await;
        let artifact = artifact();
        let at1 = server
            .run_god_nodes(god_params(&artifact, PIN_BAND_1))
            .await
            .expect("god_nodes band 1");
        assert!(
            at1.items.iter().all(|i| i.id != c.core.id.to_string()),
            "band-1 pin must never rank the band-2-only node c"
        );
        let at2 = server
            .run_god_nodes(god_params(&artifact, PIN_BAND_2))
            .await
            .expect("god_nodes band 2");
        assert!(
            at2.items.iter().any(|i| i.id == c.core.id.to_string()),
            "band-2 pin sees c once its edge is in-window"
        );
    }

    #[tokio::test]
    async fn hylla_god_nodes_branch_a_cannot_see_branch_b() {
        let (server, _a, _c, d) = temporal_server().await;
        let main = artifact();
        let out = server
            .run_god_nodes(GodNodesParams {
                include_all: true,
                ..god_params(&main, "@LATEST")
            })
            .await
            .expect("god_nodes main");
        assert!(
            out.items.iter().all(|i| i.id != d.core.id.to_string()),
            "a main-bound ranking never surfaces a dev-branch node"
        );
    }

    #[tokio::test]
    async fn hylla_god_nodes_working_row_never_surfaces() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        // Committed located node + a leaf it links to, so it ranks by degree.
        let mut hub = make_located_node(
            &artifact,
            "hub.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        hub.core.name = "committedhubname".into();
        let leaf = node(&artifact, "leaf.rs", "code.Function", "leaf");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![hub.clone(), leaf.clone()],
                edges: vec![edge(scope.clone(), &hub, &leaf)],
            })
            .await
            .expect("apply committed");
        // In-flight working rename — never a committed row.
        let mut wip = make_located_node(&artifact, "hub.rs", 0, REGION_HEX);
        wip.core.name = "workinginflightname".into();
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
            .run_god_nodes(god_params(&artifact, "@LATEST"))
            .await
            .expect("god_nodes");
        let hub_rank = out
            .items
            .iter()
            .find(|i| i.id == hub.core.id.to_string())
            .expect("the committed hub still ranks");
        assert_eq!(
            hub_rank.name, "committedhubname",
            "the committed name surfaces; the working-band rename never does"
        );
        assert!(
            out.items.iter().all(|i| i.name != "workinginflightname"),
            "a working-band edit must never surface in a committed-pinned ranking"
        );
    }

    #[tokio::test]
    async fn hylla_god_nodes_partial_authority_is_authority_missing_before_storage() {
        let artifact = artifact();
        let server = server_with(
            Vec::new(),
            Vec::new(),
            Scope::Artifact(artifact.clone()),
            ScopeBinding::unrestricted(),
        )
        .await;
        let err = server
            .run_god_nodes(GodNodesParams {
                artifact_id: String::new(),
                ..god_params(&artifact, PIN_BAND_1)
            })
            .await
            .expect_err("empty artifact_id must fail loud");
        assert!(matches!(
            err,
            ToolError::Scope(crate::McpError::AuthorityMissing { .. })
        ));
    }

    #[tokio::test]
    async fn hylla_graph_stats_pin_n_cannot_see_n_plus_1() {
        let (server, _a, _c, _d) = temporal_server().await;
        let artifact = artifact();
        let at1 = server
            .run_graph_stats(stats_params(&artifact, PIN_BAND_1))
            .await
            .expect("graph_stats band 1");
        assert_eq!(at1.node_count, 2, "band-1 pin counts only a + b");
        let at2 = server
            .run_graph_stats(stats_params(&artifact, PIN_BAND_2))
            .await
            .expect("graph_stats band 2");
        assert_eq!(at2.node_count, 3, "band-2 pin counts a + b + c");
    }

    #[tokio::test]
    async fn hylla_graph_stats_branch_a_cannot_see_branch_b() {
        let (server, _a, _c, _d) = temporal_server().await;
        let dev = dev_artifact();
        let out = server
            .run_graph_stats(stats_params(&dev, "@LATEST"))
            .await
            .expect("graph_stats dev");
        assert_eq!(
            out.node_count, 2,
            "the dev branch sees only its own d + e, never main's a/b/c rows"
        );
    }

    #[tokio::test]
    async fn hylla_graph_stats_working_row_never_surfaces() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let seed = make_located_node(
            &artifact,
            "wip.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![seed.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed");
        let mut wip = make_located_node(&artifact, "wip.rs", 0, REGION_HEX);
        wip.core.name = "workinginflightname".into();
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
            .run_graph_stats(stats_params(&artifact, "@LATEST"))
            .await
            .expect("graph_stats");
        assert_eq!(
            out.node_count, 1,
            "the working-band row must never be counted on top of the committed row"
        );
    }

    #[tokio::test]
    async fn hylla_graph_stats_partial_authority_is_authority_missing_before_storage() {
        let artifact = artifact();
        let server = server_with(
            Vec::new(),
            Vec::new(),
            Scope::Artifact(artifact.clone()),
            ScopeBinding::unrestricted(),
        )
        .await;
        let err = server
            .run_graph_stats(GraphStatsParams {
                artifact_id: String::new(),
                ..stats_params(&artifact, PIN_BAND_1)
            })
            .await
            .expect_err("empty artifact_id must fail loud");
        assert!(matches!(
            err,
            ToolError::Scope(crate::McpError::AuthorityMissing { .. })
        ));
    }

    #[tokio::test]
    async fn hylla_shortest_path_pin_n_cannot_cross_a_node_that_only_exists_at_n_plus_1() {
        let (server, a, c, _d) = temporal_server().await;
        let artifact = artifact();
        // The ONLY route a -> c runs through the band-2 edge a -> c.
        let at1 = server
            .run_shortest_path(path_params(
                &artifact,
                PIN_BAND_1,
                &a.core.id.to_string(),
                &c.core.id.to_string(),
            ))
            .await
            .expect("shortest_path band 1");
        assert_eq!(
            at1.path, None,
            "band-1 pin cannot reach the band-2-only node c"
        );
        let at2 = server
            .run_shortest_path(path_params(
                &artifact,
                PIN_BAND_2,
                &a.core.id.to_string(),
                &c.core.id.to_string(),
            ))
            .await
            .expect("shortest_path band 2");
        assert_eq!(
            at2.path,
            Some(vec![a.core.id.to_string(), c.core.id.to_string()]),
            "band-2 pin reaches c directly"
        );
    }

    #[tokio::test]
    async fn hylla_shortest_path_branch_a_cannot_see_branch_b() {
        let (server, a, _c, d) = temporal_server().await;
        let main = artifact();
        // `a` is a main node, `d` a dev node — a main-bound search can never
        // even resolve, let alone reach, a dev-branch endpoint.
        let out = server
            .run_shortest_path(path_params(
                &main,
                "@LATEST",
                &a.core.id.to_string(),
                &d.core.id.to_string(),
            ))
            .await
            .expect("shortest_path main");
        assert_eq!(out.path, None, "no path crosses the branch boundary");
    }

    #[tokio::test]
    async fn hylla_shortest_path_working_row_never_surfaces() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        // Committed a -> b (b located so it can take a working advance).
        let a = node(&artifact, "a.rs", "code.Function", "a");
        let mut b = make_located_node(
            &artifact,
            "b.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        b.core.name = "committedbname".into();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges: vec![edge(scope.clone(), &a, &b)],
            })
            .await
            .expect("apply committed");
        // Working rename of b — a node-only in-flight edit; shortest_path reads
        // edges (committed band only), so the working row is structurally
        // invisible to it and cannot perturb the route.
        let mut wip = make_located_node(&artifact, "b.rs", 0, REGION_HEX);
        wip.core.name = "workinginflightname".into();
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
            .run_shortest_path(path_params(
                &artifact,
                "@LATEST",
                &a.core.id.to_string(),
                &b.core.id.to_string(),
            ))
            .await
            .expect("shortest_path");
        assert_eq!(
            out.path,
            Some(vec![a.core.id.to_string(), b.core.id.to_string()]),
            "the committed route is found unchanged; the working-band edit never surfaces"
        );
    }

    #[tokio::test]
    async fn hylla_shortest_path_partial_authority_is_authority_missing_before_storage() {
        let artifact = artifact();
        let server = server_with(
            Vec::new(),
            Vec::new(),
            Scope::Artifact(artifact.clone()),
            ScopeBinding::unrestricted(),
        )
        .await;
        let err = server
            .run_shortest_path(ShortestPathParams {
                artifact_id: String::new(),
                ..path_params(&artifact, PIN_BAND_1, "from", "to")
            })
            .await
            .expect_err("empty artifact_id must fail loud");
        assert!(matches!(
            err,
            ToolError::Scope(crate::McpError::AuthorityMissing { .. })
        ));
    }

    const BINARY_SEARCH_SUMMARY: &str = "halves a sorted range each step until the key is found";

    /// A server over one `binary-search` concept, its `content` as given, expressed by one member.
    async fn one_concept_server(content: Option<String>) -> (HyllaServer, Node, Node) {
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
                content,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
            position: None,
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
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        };

        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![member.clone()],
                edges: vec![expresses],
            })
            .await
            .expect("member apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        (server, concept, member)
    }

    #[tokio::test]
    async fn hylla_concept_group_lists_a_concept_with_its_members_and_grounded_summary() {
        let (server, _, member) = one_concept_server(Some(BINARY_SEARCH_SUMMARY.into())).await;
        let out = server
            .run_concept_group(concept_group_params(&artifact(), PIN_BAND_1))
            .await
            .expect("concept group");
        assert_eq!(out.concept_groups.len(), 1);
        assert_eq!(out.concept_groups[0].slug, "binary-search");
        assert_eq!(out.concept_groups[0].summary, BINARY_SEARCH_SUMMARY);
        assert!(!out.concept_groups[0].summary_missing);
        assert_eq!(
            out.concept_groups[0].members,
            vec![member.core.id.to_string()]
        );
    }

    /// A concept with no grounded summary is listed with its members and marked
    /// `summary_missing`; it never fails the call.
    #[tokio::test]
    async fn hylla_concept_group_lists_a_concept_with_no_grounded_summary_as_missing_it() {
        let (server, concept, member) = one_concept_server(None).await;
        let out = server
            .run_concept_group(concept_group_params(&artifact(), PIN_BAND_1))
            .await
            .expect("an unfinished concept never fails the call");
        assert_eq!(out.concept_groups.len(), 1);
        let group = &out.concept_groups[0];
        assert_eq!(group.concept_id, concept.core.id.to_string());
        assert!(group.summary_missing);
        assert_eq!(group.summary, "");
        assert_eq!(group.members, vec![member.core.id.to_string()]);
    }

    // --- AC4 concept-group authority matrix ---------------------------------

    /// Builds a corpus concept `expressed` from main (band 1) + a band-2 main
    /// member + dev (band 1), so a bound `hylla_concept_group` read can be
    /// probed for branch/pin/working leaks. Returns
    /// `(server, main_b1, main_b2, dev)` member nodes.
    async fn concept_group_server() -> (HyllaServer, Node, Node, Node) {
        let main = artifact();
        let dev = dev_artifact();
        let main_scope = Scope::Artifact(main.clone());
        let dev_scope = Scope::Artifact(dev.clone());
        let concept_artifact = corpus_concept_namespace();
        let concept = Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&concept_artifact)
                    .segment("shared")
                    .build(),
                scope: Scope::Corpus,
                kind: "concept.Concept".into(),
                name: "shared".into(),
                locator: None,
                content: Some("one idea both branches express".into()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
            position: None,
        };
        let two = Snapshot::committed(2).unwrap();
        let main_b1 = node(&main, "m1.rs", "code.Function", "m1");
        let main_b2 = node_at(&main, "m2.rs", "code.Function", "m2", two);
        let dev_m = node(&dev, "d.rs", "code.Function", "d");
        let expresses = |scope: Scope, from: &Node, snap: Snapshot| Edge {
            from: from.core.id.clone(),
            to: concept.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("expresses".into()),
            scope,
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(snap),
        };
        let one = Snapshot::committed(1).unwrap();
        let server = server_with_bands(
            vec![
                (Scope::Corpus, vec![concept.clone()], Vec::new()),
                (
                    main_scope.clone(),
                    vec![main_b1.clone()],
                    vec![expresses(main_scope.clone(), &main_b1, one)],
                ),
                (
                    main_scope.clone(),
                    vec![main_b2.clone()],
                    vec![expresses(main_scope.clone(), &main_b2, two)],
                ),
                (
                    dev_scope.clone(),
                    vec![dev_m.clone()],
                    vec![expresses(dev_scope.clone(), &dev_m, one)],
                ),
            ],
            ScopeBinding::unrestricted(),
        )
        .await;
        (server, main_b1, main_b2, dev_m)
    }

    #[tokio::test]
    async fn hylla_concept_group_branch_a_cannot_see_branch_b() {
        let (server, main_b1, main_b2, dev_m) = concept_group_server().await;
        let main = artifact();
        let out = server
            .run_concept_group(concept_group_params(&main, "@LATEST"))
            .await
            .expect("concept group main");
        assert_eq!(out.concept_groups.len(), 1, "the corpus concept is listed");
        let mut members = out.concept_groups[0].members.clone();
        members.sort();
        let mut expected = vec![main_b1.core.id.to_string(), main_b2.core.id.to_string()];
        expected.sort();
        assert_eq!(
            members, expected,
            "a main-bound read returns only main members, never the dev member"
        );
        assert!(
            !out.concept_groups[0]
                .members
                .contains(&dev_m.core.id.to_string()),
            "the dev member must never leak into a main-bound concept group"
        );
    }

    #[tokio::test]
    async fn hylla_concept_group_pin_n_cannot_see_n_plus_1() {
        let (server, main_b1, main_b2, _dev) = concept_group_server().await;
        let main = artifact();
        let at1 = server
            .run_concept_group(concept_group_params(&main, PIN_BAND_1))
            .await
            .expect("concept group band 1");
        assert_eq!(
            at1.concept_groups[0].members,
            vec![main_b1.core.id.to_string()],
            "band-1 pin sees only the band-1 member, never the band-2 successor"
        );
        let at2 = server
            .run_concept_group(concept_group_params(&main, PIN_BAND_2))
            .await
            .expect("concept group band 2");
        assert!(
            at2.concept_groups[0]
                .members
                .contains(&main_b2.core.id.to_string()),
            "band-2 pin sees the band-2 member once its expresses edge is in-window"
        );
    }

    /// All four analytics tools: no pin reads the latest band. The
    /// fixture's HEAD is band 2, and each tool's band-2-only fact — the node
    /// `c`, the edge `a -> c`, the member `m2` — is present unpinned.
    #[tokio::test]
    async fn every_analytics_tool_without_a_pin_reads_the_latest() {
        let (server, a, c, _d) = temporal_server().await;
        let main = artifact();
        let c_id = c.core.id.to_string();

        let stats = server
            .run_graph_stats(GraphStatsParams {
                version_pin: None,
                ..stats_params(&main, PIN_BAND_1)
            })
            .await
            .expect("graph_stats unpinned");
        assert_eq!(stats.node_count, 3, "latest counts a + b + c");

        let gods = server
            .run_god_nodes(GodNodesParams {
                version_pin: None,
                ..god_params(&main, PIN_BAND_1)
            })
            .await
            .expect("god_nodes unpinned");
        assert!(gods.items.iter().any(|i| i.id == c_id), "latest ranks c");

        let path = server
            .run_shortest_path(ShortestPathParams {
                version_pin: None,
                ..path_params(&main, PIN_BAND_1, &a.core.id.to_string(), &c_id)
            })
            .await
            .expect("shortest_path unpinned");
        assert_eq!(path.path, Some(vec![a.core.id.to_string(), c_id]));

        let (server, _m1, m2, _dev) = concept_group_server().await;
        let groups = server
            .run_concept_group(ConceptGroupParams {
                version_pin: None,
                ..concept_group_params(&main, PIN_BAND_1)
            })
            .await
            .expect("concept_group unpinned");
        assert!(
            groups.concept_groups[0]
                .members
                .contains(&m2.core.id.to_string()),
            "latest includes the band-2 member"
        );
    }

    #[tokio::test]
    async fn hylla_concept_group_working_row_never_surfaces() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let concept_artifact = corpus_concept_namespace();
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let concept = Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&concept_artifact)
                    .segment("wipconcept")
                    .build(),
                scope: Scope::Corpus,
                kind: "concept.Concept".into(),
                name: "wipconcept".into(),
                locator: None,
                content: Some("an in-flight edit shared by the working rows".into()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
            position: None,
        };
        // Committed located member + its committed expresses edge.
        let mut member = make_located_node(
            &artifact,
            "member.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        member.core.name = "committedmembername".into();
        let expresses = Edge {
            from: member.core.id.clone(),
            to: concept.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("expresses".into()),
            scope: scope.clone(),
            algo_provenance: "human-curated".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        };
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
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![member.clone()],
                edges: vec![expresses],
            })
            .await
            .expect("member apply");
        // In-flight working rename of the member — never a committed row.
        let mut wip = make_located_node(&artifact, "member.rs", 0, REGION_HEX);
        wip.core.name = "workinginflightname".into();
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
            .run_concept_group(concept_group_params(&artifact, "@LATEST"))
            .await
            .expect("concept group");
        assert_eq!(
            out.concept_groups[0].members,
            vec![member.core.id.to_string()],
            "the committed member surfaces exactly once; the working-band edit adds no phantom member"
        );
    }

    #[tokio::test]
    async fn hylla_concept_group_partial_authority_is_authority_missing_before_storage() {
        let artifact = artifact();
        let server = server_with(
            Vec::new(),
            Vec::new(),
            Scope::Artifact(artifact.clone()),
            ScopeBinding::unrestricted(),
        )
        .await;
        let err = server
            .run_concept_group(ConceptGroupParams {
                artifact_id: String::new(),
                ..concept_group_params(&artifact, PIN_BAND_1)
            })
            .await
            .expect_err("empty artifact_id must fail loud");
        assert!(matches!(
            err,
            ToolError::Scope(crate::McpError::AuthorityMissing { .. })
        ));
    }
}
