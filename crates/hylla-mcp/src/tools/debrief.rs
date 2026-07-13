//! `hylla_debrief_run` / `hylla_debrief_list` — the deterministic recipe
//! layer (SPEC §6.13/§1.1.20).
//!
//! `hylla-debrief` is pure domain logic with no filesystem recipe loader yet
//! (`.hylla/debriefs/*.toml` config-cascade loading is a later build unit,
//! not this one — see `docs/RUST_REWRITE_EVALUATION.md`'s "debrief-engine"
//! open questions). This module ships a small, fixed [`BUILTIN_RECIPES`]
//! table instead of inventing a loader outside this unit's file scope: every
//! entry is a real, valid [`hylla_debrief::Recipe`] TOML, `hylla_debrief_list`
//! reflects it verbatim, and `hylla_debrief_run` resolves a request's
//! `recipe_name` against it before delegating to
//! [`hylla_debrief::run_debrief`] — the actual bounded-BFS engine this unit
//! wires up, unchanged.
//!
//! Every field [`hylla_debrief::DebriefResult`] carries maps straight onto
//! the wire output below (group + findings + suggested_next + unknowns) —
//! by construction there is no verdict/decision field to add (SPEC §1.1.20).

use futures::TryStreamExt;
use hylla_model::{EdgeQuery, NodeId, Scope};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Every tool method in this module ultimately fails with one of these — see
/// `tools::enrich::EnrichToolError`'s doc for why this is a local type
/// rather than a shared one.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DebriefToolError {
    /// The built-in recipe's TOML failed to parse/validate (should never
    /// happen for a recipe shipped in [`BUILTIN_RECIPES`] — surfaced as a
    /// typed error rather than a panic anyway, since a future recipe added
    /// to the table could still have a mistake in it).
    #[error(transparent)]
    Recipe(#[from] hylla_debrief::RecipeError),
    /// The debrief engine itself failed (a scope-resolution miss, or the
    /// underlying storage read).
    #[error(transparent)]
    Debrief(#[from] hylla_debrief::DebriefError<hylla_storage::StorageError>),
    /// `ArtifactRef::new` rejected an empty `artifact_id`/`branch`.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
    /// `recipe_name` did not match any entry in [`BUILTIN_RECIPES`].
    #[error("no built-in debrief recipe named `{name}`")]
    RecipeNotFound {
        /// The unresolved name.
        name: String,
    },
}

impl From<DebriefToolError> for rmcp::ErrorData {
    fn from(err: DebriefToolError) -> Self {
        rmcp::ErrorData::internal_error(err.to_string(), None)
    }
}

/// Adapts `&dyn hylla_storage::Storage` to [`hylla_debrief::GraphSource`] —
/// same one-line-forwarding rationale as `tools::enrich::StorageAdapter`.
struct StorageSource<'a>(&'a dyn hylla_storage::Storage);

impl hylla_debrief::GraphSource for StorageSource<'_> {
    type Error = hylla_storage::StorageError;

    async fn outgoing_edges(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Vec<hylla_model::Edge>, Self::Error> {
        self.0
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(id.clone()),
                ..Default::default()
            })
            .try_collect()
            .await
    }
}

/// `(name, one-line summary, recipe TOML)` for every built-in debrief this
/// spawn exposes — see module doc for why this is fixed rather than loaded
/// from `.hylla/debriefs/`.
const BUILTIN_RECIPES: &[(&str, &str, &str)] = &[
    (
        "trace-imports",
        "Bounded BFS along imports edges from the given seeds.",
        r#"
        name = "trace-imports"
        scope_key = "target"
        edge_kinds = ["imports"]
        bound = 50
        "#,
    ),
    (
        "trace-calls",
        "Bounded BFS along calls edges from the given seeds.",
        r#"
        name = "trace-calls"
        scope_key = "target"
        edge_kinds = ["calls"]
        bound = 50
        "#,
    ),
];

/// One built-in recipe, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DebriefListEntry {
    /// The recipe's name, the `recipe_name` a `hylla_debrief_run` call
    /// resolves.
    pub name: String,
    /// One-line purpose.
    pub summary: String,
}

/// `hylla_debrief_list` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DebriefListOutput {
    /// Every debrief recipe available to the current spawn.
    pub recipes: Vec<DebriefListEntry>,
}

/// Wire params for `hylla_debrief_run`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct DebriefRunParams {
    /// The recipe to run, by name (see `hylla_debrief_list`).
    pub recipe_name: String,
    /// The artifact the recipe's `scope_key` resolves to.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// The BFS seed node ids (typically a prior `hylla_search` result).
    pub seeds: Vec<String>,
}

/// A bounded-BFS graph pull, wire-shaped — mirrors
/// [`hylla_debrief::GraphGroup`] field-for-field.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphGroupDto {
    /// Nodes visited, in BFS discovery order.
    pub nodes: Vec<String>,
    /// The bound this walk was run with.
    pub bound: u32,
    /// True when more nodes were reachable than `bound` allowed in — the
    /// explicit, non-silent truncation signal (SPEC §1.1.22).
    pub truncated: bool,
}

/// One suggested follow-up, wire-shaped — never a verdict, just "this edge
/// leads somewhere the bounded walk didn't go" (SPEC §1.1.20).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SuggestedNextDto {
    /// The node just outside the group's boundary.
    pub node: String,
    /// The kind of the edge that leads to it.
    pub via_edge_kind: String,
}

/// `hylla_debrief_run` output — group + findings + suggested_next +
/// unknowns, and by construction (this type has exactly these four public
/// fields) never a verdict or decision.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DebriefRunOutput {
    /// The bounded graph pull this debrief performed.
    pub group: GraphGroupDto,
    /// Observations surfaced while building `group`.
    pub findings: Vec<String>,
    /// Deterministic follow-up candidates.
    pub suggested_next: Vec<SuggestedNextDto>,
    /// Free-text gaps the caller should know about.
    pub unknowns: Vec<String>,
}

#[tool_router(router = debrief_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Lists the debrief recipes available to the current spawn.
    #[tool(
        name = "hylla_debrief_list",
        description = "Lists the debrief recipes available to the current spawn."
    )]
    async fn hylla_debrief_list_tool(&self) -> Result<Json<DebriefListOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_debrief_list")?;
        Ok(self.run_debrief_list())
    }

    /// Runs a named debrief recipe: a bounded, scope-resolved graph pull
    /// returning a `GraphGroup` + findings + `suggested_next` + unknowns —
    /// never a verdict (SPEC §1.1.20/§6.13).
    #[tool(
        name = "hylla_debrief_run",
        description = "Runs a named debrief recipe."
    )]
    async fn hylla_debrief_run_tool(
        &self,
        Parameters(params): Parameters<DebriefRunParams>,
    ) -> Result<Json<DebriefRunOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_debrief_run")?;
        self.run_debrief_run(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    fn run_debrief_list(&self) -> Json<DebriefListOutput> {
        Json(DebriefListOutput {
            recipes: BUILTIN_RECIPES
                .iter()
                .map(|(name, summary, _)| DebriefListEntry {
                    name: (*name).to_string(),
                    summary: (*summary).to_string(),
                })
                .collect(),
        })
    }

    async fn run_debrief_run(
        &self,
        params: DebriefRunParams,
    ) -> Result<DebriefRunOutput, DebriefToolError> {
        let (_, _, toml) = BUILTIN_RECIPES
            .iter()
            .find(|(name, _, _)| *name == params.recipe_name)
            .ok_or_else(|| DebriefToolError::RecipeNotFound {
                name: params.recipe_name.clone(),
            })?;
        let recipe = hylla_debrief::Recipe::from_toml(toml)?;

        let artifact = hylla_model::ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let mut scopes = hylla_debrief::ScopeRegistry::new();
        scopes.register(recipe.scope_key.clone(), Scope::Artifact(artifact));

        let seeds: Vec<NodeId> = params
            .seeds
            .into_iter()
            .map(super::search::parse_node_id)
            .collect();

        let source = StorageSource(self.storage());
        let result = hylla_debrief::run_debrief(&source, &scopes, &recipe, &seeds).await?;

        Ok(DebriefRunOutput {
            group: GraphGroupDto {
                nodes: result
                    .group
                    .nodes
                    .into_iter()
                    .map(|n| n.to_string())
                    .collect(),
                bound: result.group.bound.get(),
                truncated: result.group.truncated,
            },
            findings: result.findings.into_iter().map(|f| f.message).collect(),
            suggested_next: result
                .suggested_next
                .into_iter()
                .map(|s| SuggestedNextDto {
                    node: s.node.to_string(),
                    via_edge_kind: s.via_edge_kind,
                })
                .collect(),
            unknowns: result.unknowns,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder,
        Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-debrief-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn imports_edge(artifact: &ArtifactRef, from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    #[tokio::test]
    async fn hylla_debrief_list_returns_every_builtin_recipe() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let Json(out) = server.run_debrief_list();
        assert_eq!(out.recipes.len(), BUILTIN_RECIPES.len());
        assert!(out.recipes.iter().any(|r| r.name == "trace-imports"));
    }

    /// The load-bearing acceptance behavior: `hylla_debrief_run` returns a
    /// real, bounded `GraphGroup` (with truncation reported) walked over a
    /// real libsql-backed store.
    #[tokio::test]
    async fn hylla_debrief_run_returns_a_bounded_graph_group() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node(&artifact, "a.rs");
        let b = node(&artifact, "b.rs");
        let c = node(&artifact, "c.rs");
        let edges = vec![
            imports_edge(&artifact, &a, &b),
            imports_edge(&artifact, &b, &c),
        ];

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone(), c.clone()],
                edges,
            })
            .await
            .expect("apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let out = server
            .run_debrief_run(DebriefRunParams {
                recipe_name: "trace-imports".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                seeds: vec![a.core.id.to_string()],
            })
            .await
            .expect("debrief_run");

        // `trace-imports`'s bound (50) comfortably fits this 3-node chain,
        // so the walk visits every reachable node and reports no
        // truncation.
        assert_eq!(
            out.group.nodes,
            vec![
                a.core.id.to_string(),
                b.core.id.to_string(),
                c.core.id.to_string()
            ]
        );
        assert!(!out.group.truncated);
        assert_eq!(out.unknowns.len(), 0);
    }

    #[tokio::test]
    async fn hylla_debrief_run_rejects_an_unknown_recipe_name() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let artifact = artifact();

        let err = server
            .run_debrief_run(DebriefRunParams {
                recipe_name: "does-not-exist".into(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                seeds: Vec::new(),
            })
            .await
            .expect_err("an unknown recipe name must be a typed error");
        assert!(matches!(
            err,
            DebriefToolError::RecipeNotFound { name } if name == "does-not-exist"
        ));
    }
}
