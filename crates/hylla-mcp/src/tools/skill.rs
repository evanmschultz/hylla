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
use hylla_model::{EdgeQuery, NodeId, NodeQuery, Scope};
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
    /// The call's authority tuple (`artifact_id`/`branch`/`version_pin`/
    /// `version_range`) was partial, unresolvable, or out of the spawn's bound
    /// — resolved through the shared [`HyllaServer::resolve_authority`] funnel
    /// BEFORE any traversal, exactly like every other read tool (SPEC §14.1).
    #[error(transparent)]
    Authority(#[from] super::search::ToolError),
    /// `recipe_name` did not match any entry in [`BUILTIN_RECIPES`].
    #[error("no built-in debrief recipe named `{name}`")]
    RecipeNotFound {
        /// The unresolved name.
        name: String,
    },
}

impl From<DebriefToolError> for rmcp::ErrorData {
    fn from(err: DebriefToolError) -> Self {
        match err {
            // Reuse `ToolError`'s own precise mapping so an authority refusal
            // keeps its SPEC-named `hylla_error` tag (authority-missing /
            // artifact-out-of-scope / branch-mismatch), not a flat internal.
            DebriefToolError::Authority(inner) => inner.into(),
            other => rmcp::ErrorData::internal_error(other.to_string(), None),
        }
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
        at: Option<hylla_model::SnapshotPredicate>,
    ) -> Result<Vec<hylla_model::Edge>, Self::Error> {
        let edges: Vec<hylla_model::Edge> = self
            .0
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(id.clone()),
                snapshot: at,
                ..Default::default()
            })
            .try_collect()
            .await?;
        // Drop working-band edges (an in-flight GDD edit's open row): its window
        // straddles a committed `At` pin, so an authority-bounded traversal must
        // never traverse it — mirrors `tools::search::read_node_at`'s is_working
        // skip (B3 hydration class). Committed reads only ever surface committed
        // graph structure.
        Ok(edges
            .into_iter()
            .filter(|e| !e.version.version_start.is_working())
            .collect())
    }

    async fn node_exists_at(
        &self,
        scope: &Scope,
        id: &NodeId,
        at: Option<hylla_model::SnapshotPredicate>,
    ) -> Result<bool, Self::Error> {
        // Point-read via the snapshot-honoring `nodes` stream (the trait exposes
        // no id filter on it) — mirrors `tools::search::read_node_at`. Detects an
        // endpoint whose window closed at the pin even though the incident edge's
        // window is still open. A committed pin (`Some`) skips working-band rows;
        // HEAD (`None`) counts them, matching `get_node`.
        let skip_working = at.is_some();
        let mut nodes = self.0.nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: at,
            ..Default::default()
        });
        while let Some(node) = nodes.try_next().await? {
            if &node.core.id == id && !(skip_working && node.version.version_start.is_working()) {
                return Ok(true);
            }
        }
        Ok(false)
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
///
/// Carries the SAME mandatory authority triple every other read tool does
/// (`artifact_id` + `branch` + `version_pin`, optional `version_range`): the
/// traversal is artifact/branch/snapshot-pinned through the shared
/// [`HyllaServer::resolve_authority`] funnel BEFORE any storage touch, so a
/// bound spawn structurally cannot walk another branch or a later snapshot
/// (SPEC §14.1). `deny_unknown_fields`: a misspelled/extra param is a loud
/// deserialization error, never a silently-ignored no-op (SPEC §1.1.22).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DebriefRunParams {
    /// The recipe to run, by name (see `hylla_debrief_list`).
    pub recipe_name: String,
    /// The bound artifact the recipe's `scope_key` resolves to — MANDATORY
    /// authority (SPEC §3.1.3).
    pub artifact_id: String,
    /// The bound artifact's branch — MANDATORY; branch is an identity key,
    /// never a wildcard.
    pub branch: String,
    /// The snapshot pin this traversal is fixed at, in canonical wire spelling
    /// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`) —
    /// resolved to a concrete committed snapshot BEFORE storage, then threaded
    /// into every edge read so the walk cannot cross it.
    pub version_pin: String,
    /// Optional fixed diff window (`<lower>..<upper>` in `version_pin`
    /// spellings); its resolved upper may never exceed the pin.
    #[serde(default)]
    pub version_range: Option<String>,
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

        // Authority mandatory: resolve the call's artifact/branch/pin through the
        // shared funnel BEFORE any traversal — `bounded.artifact_ref` is the ONE
        // scope the walk may touch and `bounded.at` the snapshot every edge read
        // is fixed at. A partial/out-of-scope tuple fails loud here, pre-storage.
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                &params.version_pin,
                params.version_range.as_deref(),
            )
            .await?;
        let mut scopes = hylla_debrief::ScopeRegistry::new();
        scopes.register(
            recipe.scope_key.clone(),
            Scope::Artifact(bounded.artifact_ref.clone()),
        );

        let seeds: Vec<NodeId> = params
            .seeds
            .into_iter()
            .map(super::search::parse_node_id)
            .collect();

        let source = StorageSource(self.storage());
        let result =
            hylla_debrief::run_debrief(&source, &scopes, &recipe, &seeds, Some(bounded.at)).await?;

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
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, Node, NodeCore,
        NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-debrief-fixture", "main").unwrap()
    }

    /// A node opened at COMMITTED band 1 (scaled) — so `@LATEST` and an explicit
    /// `snapshot:` pin both resolve deterministically through the authority
    /// funnel (unscaled `Snapshot::new` would collapse to a working-band head).
    fn node(artifact: &ArtifactRef, segment: &str) -> Node {
        node_at(artifact, segment, 1)
    }

    /// A node opened at COMMITTED band `band`.
    fn node_at(artifact: &ArtifactRef, segment: &str, band: i64) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: "code.Function".into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::committed(band).unwrap()),
            enrichment: None,
        }
    }

    fn imports_edge(artifact: &ArtifactRef, from: &Node, to: &Node) -> Edge {
        imports_edge_at(artifact, from, to, 1)
    }

    /// A COMMITTED-band node whose locator's `file_path` is `file`, so
    /// `evict_file_paths:[file]` closes exactly this node's window. `node_at`
    /// leaves `locator: None` (unmatchable by eviction) — the endpoint-eviction
    /// leak test needs a file-addressable row to evict.
    fn located_node_at(artifact: &ArtifactRef, file: &str, band: i64) -> Node {
        let mut n = node_at(artifact, file, band);
        n.core.locator = Some(Locator {
            file_path: file.into(),
            start_byte: 0,
            end_byte: 10,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 10,
            region_hash: HashHex::parse("ea797be75ac87c05").expect("valid hex"),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("valid hex"),
            file_norm_hash: HashHex::parse("eff696b098387009").expect("valid hex"),
        });
        n
    }

    /// An `imports` edge opened at COMMITTED band `band`; `snap` may also be a
    /// raw working-band value via [`Snapshot::new`] for the is-working guard test.
    fn imports_edge_at(artifact: &ArtifactRef, from: &Node, to: &Node, band: i64) -> Edge {
        edge_with_snapshot(artifact, from, to, Snapshot::committed(band).unwrap())
    }

    fn edge_with_snapshot(
        artifact: &ArtifactRef,
        from: &Node,
        to: &Node,
        version_start: Snapshot,
    ) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(version_start),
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
                version_pin: "@LATEST".into(),
                version_range: None,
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
                version_pin: "@LATEST".into(),
                version_range: None,
                seeds: Vec::new(),
            })
            .await
            .expect_err("an unknown recipe name must be a typed error");
        assert!(matches!(
            err,
            DebriefToolError::RecipeNotFound { name } if name == "does-not-exist"
        ));
    }

    /// Applies each `(nodes, edges)` band as its OWN changeset (forward-only per
    /// artifact+branch) so a fixture can span multiple committed bands and
    /// branches — a single changeset cannot mint band N then band N+1.
    async fn server_with_bands(bands: Vec<(Scope, Vec<Node>, Vec<Edge>)>) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        for (scope, nodes, edges) in bands {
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
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    fn run_params(artifact: &ArtifactRef, pin: &str, seeds: Vec<String>) -> DebriefRunParams {
        DebriefRunParams {
            recipe_name: "trace-imports".into(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: pin.into(),
            version_range: None,
            seeds,
        }
    }

    /// AC2: a band-1 pin excludes an edge (and its endpoint) minted at band 2 —
    /// the traversal read is snapshot-bounded, not a HEAD widening.
    #[tokio::test]
    async fn hylla_debrief_run_pin_n_cannot_see_n_plus_1() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node_at(&artifact, "a.rs", 1);
        let b = node_at(&artifact, "b.rs", 1);
        let c = node_at(&artifact, "c.rs", 2);
        let server = server_with_bands(vec![
            (
                scope.clone(),
                vec![a.clone(), b.clone()],
                vec![imports_edge_at(&artifact, &a, &b, 1)],
            ),
            (
                scope,
                vec![c.clone()],
                vec![imports_edge_at(&artifact, &a, &c, 2)],
            ),
        ])
        .await;

        let pin = format!("snapshot:{}", Snapshot::committed(1).unwrap().value());
        let at_1 = server
            .run_debrief_run(run_params(&artifact, &pin, vec![a.core.id.to_string()]))
            .await
            .expect("debrief at band 1");
        assert_eq!(
            at_1.group.nodes,
            vec![a.core.id.to_string(), b.core.id.to_string()],
            "band-1 pin sees a,b — never the band-2 endpoint c"
        );

        let head = server
            .run_debrief_run(run_params(
                &artifact,
                "@LATEST",
                vec![a.core.id.to_string()],
            ))
            .await
            .expect("debrief at HEAD");
        assert_eq!(head.group.nodes.len(), 3, "@LATEST (band 2) reaches c too");
    }

    /// AC: a main-bound debrief never traverses a dev-branch edge/endpoint.
    #[tokio::test]
    async fn hylla_debrief_run_branch_a_cannot_see_branch_b() {
        let main = artifact();
        let dev = ArtifactRef::new("github.com/hylla-io/mcp-debrief-fixture", "dev").unwrap();
        let main_a = node(&main, "a.rs");
        let main_b = node(&main, "b.rs");
        let dev_a = node(&dev, "a.rs");
        let dev_b = node(&dev, "b.rs");
        let server = server_with_bands(vec![
            (
                Scope::Artifact(main.clone()),
                vec![main_a.clone(), main_b.clone()],
                vec![imports_edge(&main, &main_a, &main_b)],
            ),
            (
                Scope::Artifact(dev.clone()),
                vec![dev_a.clone(), dev_b.clone()],
                vec![imports_edge(&dev, &dev_a, &dev_b)],
            ),
        ])
        .await;

        let out = server
            .run_debrief_run(run_params(
                &main,
                "@LATEST",
                vec![main_a.core.id.to_string()],
            ))
            .await
            .expect("debrief on main");
        assert_eq!(
            out.group.nodes,
            vec![main_a.core.id.to_string(), main_b.core.id.to_string()],
            "a main-bound traversal never crosses into dev"
        );
    }

    /// AC (B3 hydration class): a working-band edge (its open window straddles a
    /// committed `At` pin) never traverses in a committed-pinned debrief —
    /// mirrors `read_node_at`'s is_working skip. Built with a real `Snapshot::new`
    /// working-shaped edge `apply` accepts (band-0, sub-SCALE).
    #[tokio::test]
    async fn hylla_debrief_run_working_band_edge_never_surfaces() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = node_at(&artifact, "a.rs", 1);
        let b = node_at(&artifact, "b.rs", 1);
        let c = node_at(&artifact, "c.rs", 1);
        // Committed edge a->b (band 1) + a WORKING-band edge a->c (version_start
        // is_working): both windows contain committed(1), so only the guard drops c.
        let committed_edge = imports_edge_at(&artifact, &a, &b, 1);
        let working_edge = edge_with_snapshot(&artifact, &a, &c, Snapshot::new(1));
        assert!(
            working_edge.version.version_start.is_working(),
            "the fixture's a->c edge must be working-band for this guard test"
        );
        let server = server_with_bands(vec![(
            scope,
            vec![a.clone(), b.clone(), c.clone()],
            vec![committed_edge, working_edge],
        )])
        .await;

        let pin = format!("snapshot:{}", Snapshot::committed(1).unwrap().value());
        let out = server
            .run_debrief_run(run_params(&artifact, &pin, vec![a.core.id.to_string()]))
            .await
            .expect("committed-pinned debrief");
        assert_eq!(
            out.group.nodes,
            vec![a.core.id.to_string(), b.core.id.to_string()],
            "only the committed edge traverses; the working-band a->c is dropped"
        );
        assert!(
            !out.group.nodes.contains(&c.core.id.to_string()),
            "a working-band endpoint must never surface in a committed traversal"
        );
    }

    /// AC1/AC6: a partial authority tuple (empty `artifact_id`) fails loud as a
    /// typed `AuthorityMissing` BEFORE any traversal — the recipe is valid, so
    /// this reaches (and is rejected by) the authority funnel.
    #[tokio::test]
    async fn hylla_debrief_run_partial_authority_is_authority_missing_pre_storage() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let err = server
            .run_debrief_run(DebriefRunParams {
                recipe_name: "trace-imports".into(),
                artifact_id: String::new(),
                branch: "main".into(),
                version_pin: "@LATEST".into(),
                version_range: None,
                seeds: Vec::new(),
            })
            .await
            .expect_err("an empty artifact_id must fail loud pre-storage");
        assert!(matches!(
            err,
            DebriefToolError::Authority(super::super::search::ToolError::Scope(
                crate::McpError::AuthorityMissing { .. }
            ))
        ));
    }

    /// Finding-1 regression (endpoint-eviction leak): band-2 eviction closes
    /// b's NODE window but leaves the a->b edge's window OPEN, so a naive walk
    /// would leak the evicted endpoint b (and the dangling edge) into a band-2
    /// group. The per-endpoint existence gate drops both — band-2 seed=a yields
    /// ONLY a; band-1 (pre-eviction) yields both a and b.
    #[tokio::test]
    async fn hylla_debrief_run_evicted_endpoint_never_leaks_into_pinned_group() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let a = located_node_at(&artifact, "a.rs", 1);
        let b = located_node_at(&artifact, "b.rs", 1);

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        // Band 1: a, b + edge a->b.
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![a.clone(), b.clone()],
                edges: vec![imports_edge_at(&artifact, &a, &b, 1)],
            })
            .await
            .expect("apply band 1");
        // Band 2: evict b.rs (closes b's node window at committed(2)); the a->b
        // edge window stays open. A committed node c.rs supplies the batch
        // version eviction closes at.
        let c = located_node_at(&artifact, "c.rs", 2);
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: vec!["b.rs".into()],
                nodes: vec![c],
                edges: Vec::new(),
            })
            .await
            .expect("apply band 2 eviction");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let pin1 = format!("snapshot:{}", Snapshot::committed(1).unwrap().value());
        let at_1 = server
            .run_debrief_run(run_params(&artifact, &pin1, vec![a.core.id.to_string()]))
            .await
            .expect("debrief at band 1");
        assert_eq!(
            at_1.group.nodes,
            vec![a.core.id.to_string(), b.core.id.to_string()],
            "band-1 (pre-eviction) sees both a and b"
        );

        let pin2 = format!("snapshot:{}", Snapshot::committed(2).unwrap().value());
        let at_2 = server
            .run_debrief_run(run_params(&artifact, &pin2, vec![a.core.id.to_string()]))
            .await
            .expect("debrief at band 2");
        assert_eq!(
            at_2.group.nodes,
            vec![a.core.id.to_string()],
            "band-2: b's window closed → group has a ONLY, no evicted endpoint, no dangling edge"
        );
    }

    /// Finding-3 regression: a seed that does not exist at the pin (here a
    /// foreign id never applied) is dropped from the group, never echoed back.
    #[tokio::test]
    async fn hylla_debrief_run_nonexistent_seed_is_dropped_not_echoed() {
        let artifact = artifact();
        let a = node(&artifact, "a.rs");
        let server = server_with_bands(vec![(
            Scope::Artifact(artifact.clone()),
            vec![a],
            Vec::new(),
        )])
        .await;

        let ghost = NodeIdBuilder::new(&artifact).segment("ghost.rs").build();
        let out = server
            .run_debrief_run(run_params(&artifact, "@LATEST", vec![ghost.to_string()]))
            .await
            .expect("debrief with a ghost seed");
        assert!(
            out.group.nodes.is_empty(),
            "a nonexistent seed is dropped, never echoed into the group"
        );
    }
}
