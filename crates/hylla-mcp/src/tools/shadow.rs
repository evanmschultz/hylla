//! `hylla_shadow_copy` / `hylla_shadow_diff` / `hylla_shadow_merge` — the
//! shadow-workspace lifecycle (SPEC §6.7.6.3).
//!
//! `hylla-storage` has no dedicated shadow schema/namespace (a
//! prefix-per-shadow storage strategy would be a storage feature that does
//! not exist yet — `Scope` has exactly two variants, `Artifact`/`Corpus`, no
//! `Shadow`). Rather than invent that storage
//! surface from inside this crate's file scope (out of bounds — that is
//! `hylla-model`/`hylla-storage`'s job), this module models a shadow as a
//! REAL, ordinary sibling branch of the same `artifact_id`
//! (`ArtifactRef{artifact_id, branch: "shadow/<uuid>"}`): every read/write
//! here goes through the exact same `Storage::nodes`/`edges`/`apply` surface
//! every other tool in this crate uses, so a shadow is fully queryable
//! (`hylla_search`, `hylla_node_full`, ...) with zero additional storage
//! code, at the cost of the isolation being branch-scoped rather than a
//! dedicated shadow predicate space.
//!
//! `NodeId`/`Edge` identities are branch-qualified strings
//! (`<artifact_id>@<branch>/...`, see `hylla_model::ids`), so copying a
//! node into a shadow branch means rewriting its id's `@<branch>` component
//! — [`rebranch_id`] does that by string surgery against the KNOWN source
//! prefix (never a generic `@`-scan, which would misparse an `artifact_id`
//! that itself contains `@`).

use std::collections::HashMap;

use futures::StreamExt;
use hylla_model::{
    ArtifactRef, ChangeSet, Edge, EdgeQuery, Node, NodeId, NodeQuery, Scope, Snapshot,
    SnapshotWindow,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Every `hylla_shadow_*` failure mode.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ShadowToolError {
    /// A `hylla-storage` read/write failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// `ArtifactRef::new` rejected an empty `artifact_id`/`branch`.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
    /// Deriving the committed MERGE snapshot (`committed(merge_band)`) failed —
    /// a data-derived top-band overflow (BC1: shadow merges commit at
    /// `band+1`, never a raw sub-`SCALE` value a GDD edit / reconcile sweep
    /// would treat as working residue). Kept distinct from `InvalidArtifactRef`
    /// so a band overflow is never mislabelled an artifact-ref error. Typed via
    /// the domain model, never a silent `i64` wrap. (The FIXED band-1 copy site
    /// uses the const-literal `Snapshot(Snapshot::SCALE)`, no fallible arm.)
    #[error(transparent)]
    SnapshotDerive(hylla_model::ModelError),
}

impl From<ShadowToolError> for rmcp::ErrorData {
    fn from(err: ShadowToolError) -> Self {
        rmcp::ErrorData::internal_error(err.to_string(), None)
    }
}

/// Rewrites `id`'s `<artifact_id>@<branch>` prefix to `<artifact_id>@
/// <new_branch>`, leaving every path segment after it untouched. Strips the
/// exact known `<artifact_id>@<old_branch>` prefix (both supplied by the
/// caller, never re-derived by scanning for `@`) so an `artifact_id`
/// containing `@` cannot be misparsed.
fn rebranch_id(id: &NodeId, artifact_id: &str, old_branch: &str, new_branch: &str) -> NodeId {
    let old_prefix = format!("{artifact_id}@{old_branch}");
    let new_prefix = format!("{artifact_id}@{new_branch}");
    let rest = id.as_str().strip_prefix(&old_prefix).unwrap_or("");
    super::search::parse_node_id(format!("{new_prefix}{rest}"))
}

/// Strips `<artifact_id>@<branch>` off `id`, leaving just the path-segment
/// suffix — the branch-independent identity [`run_shadow_diff`] compares
/// live vs. shadow nodes by.
fn suffix(id: &NodeId, artifact_id: &str, branch: &str) -> String {
    let prefix = format!("{artifact_id}@{branch}");
    id.as_str().strip_prefix(&prefix).unwrap_or("").to_string()
}

/// Wire params for `hylla_shadow_copy`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShadowCopyParams {
    /// The artifact to copy from.
    pub artifact_id: String,
    /// The live branch to snapshot.
    pub branch: String,
    /// The shadow branch name to create; a fresh `shadow/<uuid>` is
    /// generated when omitted.
    pub shadow_branch: Option<String>,
}

/// `hylla_shadow_copy` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShadowCopyOutput {
    /// The shadow branch the snapshot landed in.
    pub shadow_branch: String,
    /// Nodes copied into the shadow.
    pub nodes_copied: u64,
    /// Edges copied into the shadow (only edges whose both endpoints were
    /// themselves in-scope and copied).
    pub edges_copied: u64,
    /// Nodes present live but excluded from the copy by the caller's scope
    /// binding (SPEC §1.1.16 — symmetrically scope-gated writes).
    pub nodes_skipped_out_of_scope: u64,
}

/// Wire params for `hylla_shadow_diff`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShadowDiffParams {
    /// The artifact both branches belong to.
    pub artifact_id: String,
    /// The live branch.
    pub branch: String,
    /// The shadow branch to diff against it.
    pub shadow_branch: String,
}

/// `hylla_shadow_diff` output: node identities (branch-independent
/// suffixes) present only in the shadow, present only live, or present in
/// both with a different `kind`/`name`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShadowDiffOutput {
    /// In the shadow but not live.
    pub added: Vec<String>,
    /// Live but not in the shadow.
    pub removed: Vec<String>,
    /// In both, but `kind` or `name` differs.
    pub changed: Vec<String>,
}

/// Wire params for `hylla_shadow_merge`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShadowMergeParams {
    /// The artifact both branches belong to.
    pub artifact_id: String,
    /// The live branch the shadow promotes onto.
    pub branch: String,
    /// The shadow branch to promote.
    pub shadow_branch: String,
}

/// `hylla_shadow_merge` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShadowMergeOutput {
    /// Nodes promoted onto the live branch as a new version.
    pub nodes_merged: u64,
    /// Edges promoted onto the live branch as a new version.
    pub edges_merged: u64,
    /// Shadow nodes excluded from the merge by the caller's scope binding.
    pub nodes_skipped_out_of_scope: u64,
}

#[tool_router(router = shadow_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Creates a shadow workspace from a live snapshot (SPEC §6.7.6.3).
    #[tool(
        name = "hylla_shadow_copy",
        description = "Creates a shadow workspace (a sibling branch) from a live artifact snapshot."
    )]
    async fn hylla_shadow_copy_tool(
        &self,
        Parameters(params): Parameters<ShadowCopyParams>,
    ) -> Result<Json<ShadowCopyOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_shadow_copy")?;
        self.run_shadow_copy(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Diffs a shadow workspace against its live parent.
    #[tool(
        name = "hylla_shadow_diff",
        description = "Diffs a shadow branch's nodes against its live parent branch."
    )]
    async fn hylla_shadow_diff_tool(
        &self,
        Parameters(params): Parameters<ShadowDiffParams>,
    ) -> Result<Json<ShadowDiffOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_shadow_diff")?;
        self.run_shadow_diff(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Promotes a shadow workspace onto its live parent as one new snapshot.
    #[tool(
        name = "hylla_shadow_merge",
        description = "Promotes a shadow branch's nodes/edges onto its live parent as one new version."
    )]
    async fn hylla_shadow_merge_tool(
        &self,
        Parameters(params): Parameters<ShadowMergeParams>,
    ) -> Result<Json<ShadowMergeOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_shadow_merge")?;
        self.run_shadow_merge(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn run_shadow_copy(
        &self,
        params: ShadowCopyParams,
    ) -> Result<ShadowCopyOutput, ShadowToolError> {
        let source = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let shadow_branch = params
            .shadow_branch
            .unwrap_or_else(|| format!("shadow/{}", uuid::Uuid::new_v4()));
        let dest = ArtifactRef::new(&params.artifact_id, &shadow_branch)?;
        let source_scope = Scope::Artifact(source);
        let dest_scope = Scope::Artifact(dest);

        // BC1: copies land at committed band 1 (`SCALE`), NOT a raw band-0
        // `Snapshot::new(1)`. A raw sub-`SCALE` value on a committed graph is
        // what `reconcile_working_band` DESTROYS as working residue on the
        // next ingest (DL-18/DL-25). Band is a FIXED compile-time const `1`, so
        // the const-literal `Snapshot(Snapshot::SCALE)` (== `committed(1)`) is
        // used rather than the fallible `committed(1)?` — a literal `1` can
        // never overflow, so the fallible form only adds a structurally-dead
        // error arm. Converges on the concept-fix const choice; the genuinely
        // data-derived `run_shadow_merge` band keeps `committed(..)?`.
        let copy_snapshot = Snapshot(Snapshot::SCALE);

        let mut id_map: HashMap<NodeId, NodeId> = HashMap::new();
        let mut copied_nodes = Vec::new();
        let mut skipped = 0u64;
        let mut nodes = self.storage().nodes(NodeQuery {
            scope: Some(source_scope.clone()),
            kinds: Vec::new(),
            file_path: None,
            snapshot: None,
        });
        while let Some(node) = nodes.next().await {
            let node = node?;
            if self.scope().check_write(node.core.kind.as_str()).is_err() {
                skipped += 1;
                continue;
            }
            let new_id = rebranch_id(
                &node.core.id,
                &params.artifact_id,
                &params.branch,
                &shadow_branch,
            );
            id_map.insert(node.core.id.clone(), new_id.clone());
            copied_nodes.push(Node {
                core: hylla_model::NodeCore {
                    id: new_id,
                    scope: dest_scope.clone(),
                    ..node.core
                },
                version: SnapshotWindow::open(copy_snapshot),
                enrichment: node.enrichment,
            });
        }
        drop(nodes);

        let mut copied_edges = Vec::new();
        let mut edges = self.storage().edges(EdgeQuery {
            scope: Some(source_scope),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
        });
        while let Some(edge) = edges.next().await {
            let edge = edge?;
            let (Some(from), Some(to)) = (id_map.get(&edge.from), id_map.get(&edge.to)) else {
                continue;
            };
            copied_edges.push(Edge {
                from: from.clone(),
                to: to.clone(),
                scope: dest_scope.clone(),
                version: SnapshotWindow::open(copy_snapshot),
                ..edge
            });
        }
        drop(edges);

        let nodes_copied = copied_nodes.len() as u64;
        let edges_copied = copied_edges.len() as u64;
        if nodes_copied > 0 || edges_copied > 0 {
            self.storage()
                .apply(ChangeSet {
                    scope: dest_scope,
                    evict_file_paths: Vec::new(),
                    nodes: copied_nodes,
                    edges: copied_edges,
                })
                .await?;
        }

        Ok(ShadowCopyOutput {
            shadow_branch,
            nodes_copied,
            edges_copied,
            nodes_skipped_out_of_scope: skipped,
        })
    }

    async fn run_shadow_diff(
        &self,
        params: ShadowDiffParams,
    ) -> Result<ShadowDiffOutput, ShadowToolError> {
        let live_scope = Scope::Artifact(ArtifactRef::new(&params.artifact_id, &params.branch)?);
        let shadow_scope = Scope::Artifact(ArtifactRef::new(
            &params.artifact_id,
            &params.shadow_branch,
        )?);

        let live_by_suffix = self
            .collect_by_suffix(live_scope, &params.artifact_id, &params.branch)
            .await?;
        let shadow_by_suffix = self
            .collect_by_suffix(shadow_scope, &params.artifact_id, &params.shadow_branch)
            .await?;

        let mut added = Vec::new();
        let mut changed = Vec::new();
        for (suffix, shadow_node) in &shadow_by_suffix {
            match live_by_suffix.get(suffix) {
                None => added.push(suffix.clone()),
                Some(live_node) => {
                    if live_node.core.kind != shadow_node.core.kind
                        || live_node.core.name != shadow_node.core.name
                    {
                        changed.push(suffix.clone());
                    }
                }
            }
        }
        let mut removed: Vec<String> = live_by_suffix
            .keys()
            .filter(|s| !shadow_by_suffix.contains_key(*s))
            .cloned()
            .collect();

        added.sort();
        changed.sort();
        removed.sort();
        Ok(ShadowDiffOutput {
            added,
            removed,
            changed,
        })
    }

    /// Streams every node in `scope`, keyed by its branch-independent
    /// [`suffix`] — the shared read [`run_shadow_diff`] runs twice (once per
    /// side of the diff).
    async fn collect_by_suffix(
        &self,
        scope: Scope,
        artifact_id: &str,
        branch: &str,
    ) -> Result<HashMap<String, Node>, ShadowToolError> {
        let mut out = HashMap::new();
        let mut nodes = self.storage().nodes(NodeQuery {
            scope: Some(scope),
            kinds: Vec::new(),
            file_path: None,
            snapshot: None,
        });
        while let Some(node) = nodes.next().await {
            let node = node?;
            out.insert(suffix(&node.core.id, artifact_id, branch), node);
        }
        Ok(out)
    }

    async fn run_shadow_merge(
        &self,
        params: ShadowMergeParams,
    ) -> Result<ShadowMergeOutput, ShadowToolError> {
        let live_artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let shadow_scope = Scope::Artifact(ArtifactRef::new(
            &params.artifact_id,
            &params.shadow_branch,
        )?);
        let live_scope = Scope::Artifact(live_artifact);

        // Existing live version_starts, so a merged node closes its prior
        // window (real time-travel) instead of overwriting it in place.
        let live_versions: HashMap<NodeId, Snapshot> = self
            .collect_by_suffix(live_scope.clone(), &params.artifact_id, &params.branch)
            .await?
            .into_values()
            .map(|n| (n.core.id.clone(), n.version.version_start))
            .collect();

        // The merge lands as ONE new COMMITTED version on the live branch: the
        // band just past every existing live window, so each merged node closes
        // its prior row (real time-travel) at a committed `SCALE` boundary. The
        // old raw `v.value() + 1` minted a WORKING-band snapshot (`N*SCALE + 1`)
        // on a committed graph — which `reconcile_working_band` DESTROYS on the
        // next ingest, stranding the merged edges (F1 data loss). A shadow merge
        // is a graph mutation, NEVER a GDD edit session, so it commits. On a
        // legacy raw sub-`SCALE` live graph (band 0) this yields `committed(1)`,
        // still forward of every raw prior.
        let merge_band = live_versions
            .values()
            .map(|v| v.band())
            .max()
            .map(|b| b + 1)
            .unwrap_or(1);
        // `merge_band` is data-derived (top-band overflow reachable), so this
        // is the genuinely-fallible snapshot-derive site — map to `SnapshotDerive`
        // explicitly, NOT the `#[from] InvalidArtifactRef` a bare `?` would route
        // a `ModelError` through (which would mislabel a band overflow).
        let merge_version =
            Snapshot::committed(merge_band).map_err(ShadowToolError::SnapshotDerive)?;

        let mut id_map: HashMap<NodeId, NodeId> = HashMap::new();
        let mut merged_nodes = Vec::new();
        let mut skipped = 0u64;
        let mut nodes = self.storage().nodes(NodeQuery {
            scope: Some(shadow_scope.clone()),
            kinds: Vec::new(),
            file_path: None,
            snapshot: None,
        });
        while let Some(node) = nodes.next().await {
            let node = node?;
            if self.scope().check_write(node.core.kind.as_str()).is_err() {
                skipped += 1;
                continue;
            }
            let live_id = rebranch_id(
                &node.core.id,
                &params.artifact_id,
                &params.shadow_branch,
                &params.branch,
            );
            id_map.insert(node.core.id.clone(), live_id.clone());
            merged_nodes.push(Node {
                core: hylla_model::NodeCore {
                    id: live_id,
                    scope: live_scope.clone(),
                    ..node.core
                },
                version: SnapshotWindow::open(merge_version),
                enrichment: node.enrichment,
            });
        }
        drop(nodes);

        let mut merged_edges = Vec::new();
        let mut edges = self.storage().edges(EdgeQuery {
            scope: Some(shadow_scope),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
        });
        while let Some(edge) = edges.next().await {
            let edge = edge?;
            let (Some(from), Some(to)) = (id_map.get(&edge.from), id_map.get(&edge.to)) else {
                continue;
            };
            merged_edges.push(Edge {
                from: from.clone(),
                to: to.clone(),
                scope: live_scope.clone(),
                version: SnapshotWindow::open(merge_version),
                ..edge
            });
        }
        drop(edges);

        let nodes_merged = merged_nodes.len() as u64;
        let edges_merged = merged_edges.len() as u64;
        if nodes_merged > 0 || edges_merged > 0 {
            self.storage()
                .apply(ChangeSet {
                    scope: live_scope,
                    evict_file_paths: Vec::new(),
                    nodes: merged_nodes,
                    edges: merged_edges,
                })
                .await?;
        }

        Ok(ShadowMergeOutput {
            nodes_merged,
            edges_merged,
            nodes_skipped_out_of_scope: skipped,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{ConfidenceTier, EdgeFamily, NodeCore, NodeIdBuilder};
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-shadow-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn edge(artifact: &ArtifactRef, from: &str, to: &str) -> Edge {
        Edge {
            from: NodeIdBuilder::new(artifact).segment(from).build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            // The ONE canonical containment family real ingest writes
            // (`EdgeFamily::Contains`, relation_kind None) — matches
            // `crate::tools::enrich`'s fixture for the same structural edge.
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    async fn live_server(nodes: Vec<Node>, edges: Vec<Edge>, scope: Scope) -> HyllaServer {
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
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    #[test]
    fn rebranch_id_rewrites_only_the_branch_component() {
        let artifact = artifact();
        let id = NodeIdBuilder::new(&artifact).segment("a.rs").build();
        let rebranched = rebranch_id(&id, &artifact.artifact_id, &artifact.branch, "shadow/x");
        assert_eq!(
            rebranched.as_str(),
            "github.com/hylla-io/mcp-shadow-fixture@shadow/x/a.rs"
        );
    }

    #[tokio::test]
    async fn shadow_copy_lands_every_node_and_edge_under_the_new_branch() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let parent = node(&artifact, "parent", "code.File");
        let child = node(&artifact, "child", "code.Function");
        let server = live_server(
            vec![parent.clone(), child.clone()],
            vec![edge(&artifact, "parent", "child")],
            scope,
        )
        .await;

        let out = server
            .run_shadow_copy(ShadowCopyParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/1".into()),
            })
            .await
            .expect("shadow copy");

        assert_eq!(out.shadow_branch, "shadow/1");
        assert_eq!(out.nodes_copied, 2);
        assert_eq!(out.edges_copied, 1);
        assert_eq!(out.nodes_skipped_out_of_scope, 0);

        let shadow_scope =
            Scope::Artifact(ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/1").unwrap());
        let shadow_child_id = NodeIdBuilder::new(
            &ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/1").unwrap(),
        )
        .segment("child")
        .build();
        let copied = server
            .storage()
            .get_node(&shadow_scope, &shadow_child_id)
            .await
            .expect("shadow node exists");
        assert_eq!(copied.core.kind, child.core.kind);
        // BC1 acceptance: the copied node lands committed-band (`value() %
        // SCALE == 0`), specifically `committed(1)` — never a raw band-0
        // value a GDD edit / reconcile sweep would destroy (DL-18/DL-25).
        let start = copied.version.version_start;
        assert_eq!(
            start.value() % Snapshot::SCALE,
            0,
            "copied node must be committed-band, got {start:?}"
        );
        assert_eq!(start, Snapshot::committed(1).unwrap());

        // Same for the copied edge (the second converted site).
        let mut edges = server.storage().edges(hylla_model::EdgeQuery {
            scope: Some(shadow_scope.clone()),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
        });
        let mut edge_count = 0u64;
        while let Some(edge) = edges.next().await {
            let edge = edge.expect("edge read");
            let es = edge.version.version_start;
            assert_eq!(
                es.value() % Snapshot::SCALE,
                0,
                "copied edge must be committed-band, got {es:?}"
            );
            assert_eq!(es, Snapshot::committed(1).unwrap());
            edge_count += 1;
        }
        assert_eq!(edge_count, 1, "exactly one edge expected in shadow");
    }

    #[tokio::test]
    async fn shadow_copy_skips_a_kind_outside_the_scope_binding() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let leaf = node(&artifact, "leaf", "code.Function");
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![leaf],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from("code.Function")]);
        let server = HyllaServer::new(binding, Arc::new(storage));

        let out = server
            .run_shadow_copy(ShadowCopyParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/2".into()),
            })
            .await
            .expect("shadow copy");

        assert_eq!(out.nodes_copied, 0);
        assert_eq!(out.nodes_skipped_out_of_scope, 1);
    }

    #[tokio::test]
    async fn shadow_diff_reports_added_removed_and_changed() {
        let artifact = artifact();
        let live_scope = Scope::Artifact(artifact.clone());
        let unchanged = node(&artifact, "unchanged", "code.Function");
        let will_be_removed = node(&artifact, "removed", "code.Function");
        let server = live_server(
            vec![unchanged.clone(), will_be_removed],
            Vec::new(),
            live_scope,
        )
        .await;

        // Build the shadow branch's content DIRECTLY (rather than via
        // `run_shadow_copy`, which would copy every live node including
        // `removed`): `unchanged` renamed, `removed`'s counterpart absent,
        // and one brand-new node — the three diff outcomes this test
        // proves, all via the same real `Storage::apply` surface a GDD edit
        // would use.
        let shadow_artifact = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/3").unwrap();
        let shadow_scope = Scope::Artifact(shadow_artifact.clone());
        let mut renamed = unchanged.clone();
        renamed.core.id = NodeIdBuilder::new(&shadow_artifact)
            .segment("unchanged")
            .build();
        renamed.core.scope = shadow_scope.clone();
        renamed.core.name = "renamed".into();
        renamed.version = SnapshotWindow::open(Snapshot::new(1));
        let added = node(&shadow_artifact, "brand-new", "code.Function");
        server
            .storage()
            .apply(ChangeSet {
                scope: shadow_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![renamed, added],
                edges: Vec::new(),
            })
            .await
            .expect("build shadow");

        let diff = server
            .run_shadow_diff(ShadowDiffParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/3".into(),
            })
            .await
            .expect("shadow diff");

        assert_eq!(diff.added, vec!["/brand-new".to_string()]);
        assert_eq!(diff.removed, vec!["/removed".to_string()]);
        assert_eq!(diff.changed, vec!["/unchanged".to_string()]);
    }

    #[tokio::test]
    async fn shadow_merge_promotes_shadow_nodes_onto_live_as_a_new_version() {
        let artifact = artifact();
        let live_scope = Scope::Artifact(artifact.clone());
        let existing = node(&artifact, "existing", "code.Function");
        let server = live_server(vec![existing.clone()], Vec::new(), live_scope.clone()).await;

        server
            .run_shadow_copy(ShadowCopyParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/4".into()),
            })
            .await
            .expect("shadow copy");

        // Add a brand-new node in the shadow that has no live counterpart.
        let shadow_artifact = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/4").unwrap();
        let shadow_scope = Scope::Artifact(shadow_artifact.clone());
        let new_in_shadow = node(&shadow_artifact, "brand-new", "code.Function");
        server
            .storage()
            .apply(ChangeSet {
                scope: shadow_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![new_in_shadow],
                edges: Vec::new(),
            })
            .await
            .expect("mutate shadow");

        let out = server
            .run_shadow_merge(ShadowMergeParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/4".into(),
            })
            .await
            .expect("shadow merge");

        assert_eq!(out.nodes_merged, 2);

        let existing_id = existing.core.id.clone();
        let promoted_existing = server
            .storage()
            .get_node(&live_scope, &existing_id)
            .await
            .expect("existing node still resolvable live");
        // Live "existing" was seeded raw at band 0 (`Snapshot::new(1)`), so the
        // merge lands one band forward on a COMMITTED boundary (`committed(1)`),
        // closing the prior window — never a working-band `+1` (F1).
        assert_eq!(
            promoted_existing.version.version_start,
            Snapshot::committed(1).unwrap(),
            "merge closed the prior window and opened a new COMMITTED one"
        );

        let new_id = NodeIdBuilder::new(&artifact).segment("brand-new").build();
        let promoted_new = server
            .storage()
            .get_node(&live_scope, &new_id)
            .await
            .expect("brand-new shadow node landed live");
        assert_eq!(
            promoted_new.version.version_start,
            Snapshot::committed(1).unwrap(),
            "brand-new node opens at the same committed merge version"
        );
    }

    /// F1 REGRESSION LOCK: merging into a COMMITTED live graph must mint the
    /// merged rows on a committed `SCALE` boundary — never the old raw
    /// `v.value() + 1` working band (`N*SCALE + 1`), which the next ingest's
    /// `reconcile_working_band` DESTROYS, stranding the merged edges. Proven by
    /// running the real V7 sweep after the merge and asserting it finds NOTHING
    /// to remove, with node content + the merged edge intact afterwards.
    #[tokio::test]
    async fn shadow_merge_on_committed_graph_lands_committed_and_survives_reconcile() {
        let artifact = artifact();
        let live_scope = Scope::Artifact(artifact.clone());
        let mut root = node(&artifact, "root", "code.File");
        root.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        let server = live_server(vec![root.clone()], Vec::new(), live_scope.clone()).await;

        server
            .run_shadow_copy(ShadowCopyParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/5".into()),
            })
            .await
            .expect("shadow copy");

        // Add a child + a containment edge inside the shadow branch.
        let shadow_artifact = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/5").unwrap();
        let shadow_scope = Scope::Artifact(shadow_artifact.clone());
        let child = node(&shadow_artifact, "child", "code.Function");
        let child_edge = edge(&shadow_artifact, "root", "child");
        server
            .storage()
            .apply(ChangeSet {
                scope: shadow_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![child],
                edges: vec![child_edge],
            })
            .await
            .expect("mutate shadow");

        let out = server
            .run_shadow_merge(ShadowMergeParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/5".into(),
            })
            .await
            .expect("shadow merge");
        assert_eq!(out.nodes_merged, 2);
        assert_eq!(out.edges_merged, 1);

        // Merged rows land on a committed boundary (`% SCALE == 0`), the F1 fix.
        let child_id = NodeIdBuilder::new(&artifact).segment("child").build();
        let merged_child = server
            .storage()
            .get_node(&live_scope, &child_id)
            .await
            .expect("child landed live");
        assert_eq!(
            merged_child.version.version_start.value() % Snapshot::SCALE,
            0,
            "merged node is on a committed boundary, not a working band"
        );

        // The V7 reconcile sweep finds NOTHING to destroy: the merged rows are
        // committed content, never working residue. Pre-fix this deleted them.
        let report = server
            .storage()
            .reconcile_working_band(&artifact, 2)
            .await
            .expect("reconcile");
        assert!(
            report.is_clean(),
            "committed merge leaves no working residue: {report:?}"
        );

        // Content + the merged containment edge survive the sweep intact.
        let survived = server
            .storage()
            .get_node(&live_scope, &child_id)
            .await
            .expect("child survives reconcile");
        assert_eq!(survived.core.name.as_str(), "child");
        let mut edges = server.storage().edges(EdgeQuery {
            scope: Some(live_scope.clone()),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
        });
        let mut edge_survived = false;
        while let Some(e) = edges.next().await {
            if e.expect("edge row").to == child_id {
                edge_survived = true;
            }
        }
        assert!(edge_survived, "merged edge survives reconcile");
    }
}
