//! `hylla_graph_nav` (bounded, scope-tunneling multi-hop navigation) and
//! `hylla_imports_find` (the import-site reverse lookup facet).
//!
//! `hylla_graph_nav` is the one tool in this crate that owns its own
//! traversal (SPEC §1.1.16's tunneling contract is specifically about
//! multi-hop nav — every OTHER read tool here just filters a single already
//! -fetched result). It walks outgoing edges breadth-first, up to an
//! explicit `max_hops` bound (the sole, non-silent cap — SPEC §1.1.22), then
//! hands the raw walk to [`crate::filter::tunnel_visible`] so filtered
//! intermediate nodes are transparently passed through rather than breaking
//! the traversal, with a loud [`crate::McpError::FilteredCycleDetected`] if
//! the filtered portion of the walk loops. `hylla_imports_find` is a thinner
//! wrapper, mirroring `hylla_search`'s own structure.

use std::num::NonZeroU32;

use futures::StreamExt;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::search::{
    SearchHitDto, SearchOutput, ToolError, artifact_scope, parse_node_id, visible,
};
use crate::HyllaServer;
use crate::filter::ScopedItem;

/// One hop discovered during a [`crate::tools::link`] traversal — the raw,
/// not-yet-scope-filtered unit [`crate::filter::tunnel_visible`] operates on.
struct NavHop {
    id: hylla_model::NodeId,
    kind: String,
    /// The id of the node whose outgoing edge produced this hop, `None` for
    /// the traversal's start — required by [`ScopedItem::parent_id`] so
    /// `tunnel_visible` can tell a genuine filtered cycle apart from two
    /// unrelated BFS branches that merely happen to revisit the same
    /// filtered id in this level-by-level walk's flat, interleaved order.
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
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphNavParams {
    /// The traversal's starting node id.
    pub start: String,
    /// The starting node's artifact — must be given together with `branch`;
    /// when either is absent, the start node is looked up at corpus scope.
    #[serde(default)]
    pub artifact_id: Option<String>,
    /// The starting node's artifact branch — must be given together with
    /// `artifact_id`.
    #[serde(default)]
    pub branch: Option<String>,
    /// Maximum breadth-first depth to explore; required (SPEC §1.1.22 NO
    /// SILENT CAPS — a traversal is never implicitly unbounded).
    pub max_hops: u32,
    /// Restrict traversed edges to these kinds; empty means any kind.
    #[serde(default)]
    pub edge_kinds: Vec<String>,
}

/// One visited (and scope-visible) node.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NavHopDto {
    /// The node's id.
    pub id: String,
    /// Structural kind.
    pub kind: String,
}

/// `hylla_graph_nav` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphNavOutput {
    /// Every distinct scope-visible node reached, tunneling through
    /// filtered intermediates, in first-visited order.
    pub visited: Vec<NavHopDto>,
}

/// Wire params for `hylla_imports_find`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ImportsFindParams {
    /// The imported package/module name to find importers of.
    pub import_name: String,
    /// Restrict to one artifact — must be given together with `branch`.
    #[serde(default)]
    pub artifact_id: Option<String>,
    /// The artifact's branch — must be given together with `artifact_id`.
    #[serde(default)]
    pub branch: Option<String>,
}

#[tool_router(router = link_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Bounded, scope-tunneling multi-hop graph navigation (SPEC §1.1.16).
    #[tool(
        name = "hylla_graph_nav",
        description = "Bounded multi-hop graph navigation from a start node, tunneling through scope-filtered intermediates."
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

    /// Reverse-lookup: artifacts importing a given import path (SPEC §5.9).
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
        // Kept as `Vec<String>` (not `Vec<smol_str::SmolStr>`) because this
        // crate has no direct dependency on `smol_str` — converted into
        // `EdgeQuery::kinds`'s `Vec<SmolStr>` field type via inference at
        // each `.clone().into_iter().map(Into::into)` call site below.
        let edge_kinds = params.edge_kinds;

        let start_scope = artifact_scope(params.artifact_id.as_deref(), params.branch.as_deref())?
            .unwrap_or(hylla_model::Scope::Corpus);
        let start_id = parse_node_id(params.start);
        let start_node = self.storage().get_node(&start_scope, &start_id).await?;

        let mut walk = vec![NavHop {
            id: start_id.clone(),
            kind: start_node.core.kind.to_string(),
            parent_id: None,
        }];
        // Frontier carries each node's OWN scope (from the edge that
        // reached it, or `start_scope` for the seed) rather than a single
        // fixed scope for the whole traversal — this is what lets
        // `hylla_graph_nav` walk cross-artifact edges (an edge's `scope`
        // need not match its `from` node's home artifact).
        let mut frontier = vec![(start_scope, start_id)];

        for _ in 0..max_hops.get() {
            let mut next_frontier = Vec::new();
            for (_scope, current_id) in &frontier {
                let mut edges = self.storage().edges(hylla_model::EdgeQuery {
                    scope: None,
                    kinds: edge_kinds.iter().cloned().map(Into::into).collect(),
                    from: Some(current_id.clone()),
                    to: None,
                    as_of_version: None,
                });
                while let Some(edge) = edges.next().await {
                    let edge = edge?;
                    let target = match self.storage().get_node(&edge.scope, &edge.to).await {
                        Ok(node) => node,
                        // A dangling edge endpoint is skipped, not fatal —
                        // same reasoning as `hylla_search::imports::imports_find`.
                        Err(hylla_storage::StorageError::NodeNotFound { .. }) => continue,
                        Err(other) => return Err(other.into()),
                    };
                    walk.push(NavHop {
                        id: edge.to.clone(),
                        kind: target.core.kind.to_string(),
                        parent_id: Some(current_id.clone()),
                    });
                    next_frontier.push((edge.scope, edge.to));
                }
            }
            if next_frontier.is_empty() {
                break;
            }
            frontier = next_frontier;
        }

        let visible_hops = crate::filter::tunnel_visible(self.scope(), &walk)?;

        let mut seen = std::collections::HashSet::new();
        let mut visited = Vec::new();
        for hop in visible_hops {
            if seen.insert(hop.id.clone()) {
                visited.push(NavHopDto {
                    id: hop.id.to_string(),
                    kind: hop.kind.clone(),
                });
            }
        }

        Ok(GraphNavOutput { visited })
    }

    async fn run_imports_find(&self, params: ImportsFindParams) -> Result<SearchOutput, ToolError> {
        let scope = artifact_scope(params.artifact_id.as_deref(), params.branch.as_deref())?;
        let page =
            hylla_search::imports_find(self.storage(), scope.as_ref(), &params.import_name).await?;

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
            })
            .collect();

        Ok(SearchOutput {
            items,
            truncated: page.truncated,
            next_cursor: page.next_cursor.map(|c| c.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-link-fixture", "main").unwrap()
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
            .run_graph_nav(GraphNavParams {
                start: start.core.id.to_string(),
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                max_hops: 3,
                edge_kinds: Vec::new(),
            })
            .await
            .expect("graph_nav");

        let ids: Vec<_> = out.visited.iter().map(|h| h.id.clone()).collect();
        assert_eq!(
            ids,
            vec![start.core.id.to_string(), end.core.id.to_string()],
            "the code.Class intermediate must be tunneled through, not surfaced"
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
            .run_graph_nav(GraphNavParams {
                start: start.core.id.to_string(),
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                max_hops: 4,
                edge_kinds: Vec::new(),
            })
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
        let importer = node(&artifact, "main.rs", "code.File", "main.rs");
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
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
            })
            .await
            .expect("imports_find");
        assert_eq!(out.items.len(), 1);
        assert_eq!(out.items[0].id, importer.core.id.to_string());
    }
}
