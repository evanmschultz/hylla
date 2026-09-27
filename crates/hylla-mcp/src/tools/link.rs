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

use super::search::{SearchHitDto, SearchOutput, ToolError, parse_node_id, read_node_at, visible};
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
///
/// `deny_unknown_fields`: an extra/misspelled param is a loud deserialization
/// error, never a silently-dropped no-op (SPEC §1.1.22 NO SILENT CAPS).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphNavParams {
    /// The traversal's starting node id.
    pub start: String,
    /// The bound artifact this traversal walks — MANDATORY authority (SPEC
    /// §3.1.3); the whole walk is artifact/branch/snapshot-pinned, so the
    /// frontier can never cross into another branch or past the ceiling.
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot pin the whole traversal reads AS OF, in canonical wire
    /// spelling (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` |
    /// `git_hash:<hash>`). Omit it to read the latest.
    #[serde(default)]
    pub version_pin: Option<String>,
    /// Optional fixed diff window (`<lower>..<upper>`); its resolved upper may
    /// never exceed the pin (AC3).
    #[serde(default)]
    pub version_range: Option<String>,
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
///
/// `deny_unknown_fields`: an extra/misspelled param is a loud deserialization
/// error, never a silently-dropped no-op (SPEC §1.1.22 NO SILENT CAPS).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportsFindParams {
    /// The imported package/module name to find importers of.
    pub import_name: String,
    /// The bound artifact this lookup reads — MANDATORY authority (SPEC
    /// §3.1.3); artifact/branch/snapshot-pinned before storage.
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

        // Authority mandatory: the entire walk is pinned to ONE artifact+branch
        // at a concrete snapshot. Every edge/node read carries the SAME bound
        // scope + `at`, so the frontier can NEVER follow an edge into another
        // branch/artifact (a cross-scope edge is not returned by the
        // scope-filtered `edges` query) nor past the ceiling (AC4).
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                params.version_pin.as_deref(),
                params.version_range.as_deref(),
            )
            .await?;
        let scope = hylla_model::Scope::Artifact(bounded.artifact_ref.clone());
        let at = bounded.at;
        let start_id = parse_node_id(params.start);
        let start_node = read_node_at(self.storage(), &scope, &start_id, at).await?;

        let mut walk = vec![NavHop {
            id: start_id.clone(),
            kind: start_node.core.kind.to_string(),
            parent_id: None,
        }];
        let mut frontier = vec![start_id];

        for _ in 0..max_hops.get() {
            let mut next_frontier = Vec::new();
            for current_id in &frontier {
                let mut edges = self.storage().edges(hylla_model::EdgeQuery {
                    scope: Some(scope.clone()),
                    kinds: edge_kinds.iter().cloned().map(Into::into).collect(),
                    from: Some(current_id.clone()),
                    to: None,
                    snapshot: Some(at),
                });
                while let Some(edge) = edges.next().await {
                    let edge = edge?;
                    // Target read is bound to the SAME scope+pin: an edge whose
                    // `to` lives on another branch (a different-scope node id)
                    // resolves to NodeNotFound and is skipped — the walk never
                    // tunnels across the branch boundary. A genuinely dangling
                    // endpoint is skipped too (same as `imports_find`).
                    let target = match read_node_at(self.storage(), &scope, &edge.to, at).await {
                        Ok(node) => node,
                        Err(ToolError::Storage(hylla_storage::StorageError::NodeNotFound {
                            ..
                        })) => continue,
                        Err(other) => return Err(other),
                    };
                    walk.push(NavHop {
                        id: edge.to.clone(),
                        kind: target.core.kind.to_string(),
                        parent_id: Some(current_id.clone()),
                    });
                    next_frontier.push(edge.to);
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
            })
            .collect();

        Ok(SearchOutput {
            items,
            truncated: page.truncated,
            next_cursor: page.next_cursor.map(|c| c.to_string()),
            approximate: false,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Node, NodeCore,
        NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage::WorkingAdvance;
    use hylla_storage_libsql::LibsqlStorage;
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
            edge_kinds: Vec::new(),
        }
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
            },
            version: SnapshotWindow::open(snap),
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
            .run_graph_nav(nav_params(&start.core.id.to_string(), &artifact, 3))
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

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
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
        let ids: Vec<_> = out.visited.iter().map(|h| h.id.clone()).collect();
        assert_eq!(
            ids,
            vec![start.core.id.to_string()],
            "the dev-branch target must never be reached from a main-bound walk"
        );
    }

    /// DL-257: a `graph_nav` with no pin walks the latest band. The only edge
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

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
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
        let ids = |out: GraphNavOutput| -> Vec<String> {
            out.visited.into_iter().map(|h| h.id).collect()
        };
        assert_eq!(
            ids(server.run_graph_nav(params).await.expect("unpinned nav")),
            vec![start.core.id.to_string(), late.core.id.to_string()]
        );
        assert_eq!(
            ids(server
                .run_graph_nav(GraphNavParams {
                    version_pin: Some("snapshot:1000000".into()),
                    ..nav_params(&start.core.id.to_string(), &artifact, 2)
                })
                .await
                .expect("band-1 nav")),
            vec![start.core.id.to_string()],
            "control: a band-1 pin never reaches the band-2 edge"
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

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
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

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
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

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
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
