//! `hylla_shadow_copy` / `hylla_shadow_diff` / `hylla_shadow_merge` /
//! `hylla_shadow_delete` — the shadow-workspace lifecycle (SPEC §6.7.6.3).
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
//! — `rebranch_id` does that by string surgery against the KNOWN source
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

use super::publication_position::PublicationPosition;
use crate::HyllaServer;
use crate::authority::AuthorityBinding;
use crate::authority_gate::enforce_write_authority;
use crate::error::McpError;

/// The tool's OWN scratch-branch namespace. Shadow copies default their dest to
/// `shadow/<uuid>` and live promotion rides [`HyllaServer::run_shadow_merge`]'s
/// gated target, so a `shadow/`-prefixed dest is always in-band for a bound
/// spawn (contained; cross-shadow-session clobber = D7 session-registry
/// residual, roadmap). Single-sourced so the default-dest mint and the dest
/// authority check never disagree on what "the shadow band" is.
const SHADOW_BRANCH_PREFIX: &str = "shadow/";

/// D7 dest-branch authority for a bound shadow COPY. The SOURCE gate
/// ([`enforce_write_authority`]) already vetted artifact+branch+identity; a
/// copy's DEST legitimately differs in BRANCH (its whole purpose is landing
/// rows under a fresh `shadow/<uuid>` — gating the dest with the plain
/// [`enforce_write_authority`] BRICKS every meaningful bound copy, sol MAJOR).
/// So a bound dest is allowed iff its branch EQUALS the pinned live branch OR
/// sits in the tool's own [`SHADOW_BRANCH_PREFIX`] scratch namespace; ANY other
/// branch = the D4b cross-branch write hole (`(A,main)` spawn writing
/// `(A,"victim")`) → typed [`McpError::BranchMismatch`] BEFORE any read/`apply`.
/// Artifact is still gated identically (a bound spawn never writes another
/// artifact's subtree). Unbound serve (`None`) → no pinned authority, pass.
fn enforce_shadow_dest_authority(
    dest: &ArtifactRef,
    binding: Option<&AuthorityBinding>,
) -> Result<(), McpError> {
    let Some(b) = binding else {
        return Ok(());
    };
    if dest.artifact_id != b.artifact.artifact_id {
        return Err(McpError::ArtifactOutOfScope {
            artifact_id: dest.artifact_id.to_string(),
        });
    }
    if dest.branch != b.artifact.branch && !dest.branch.starts_with(SHADOW_BRANCH_PREFIX) {
        return Err(McpError::BranchMismatch {
            requested: dest.branch.to_string(),
            pinned: b.artifact.branch.to_string(),
        });
    }
    Ok(())
}

/// Every `hylla_shadow_*` failure mode.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ShadowToolError {
    /// A `hylla-storage` read/write failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// `ArtifactRef::new` rejected an empty `artifact_id`/`branch`.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
    /// The committed edit snapshot overflowed, or its window could not close.
    /// This edit clock is independent of the caller's publication coordinates.
    #[error(transparent)]
    SnapshotDerive(hylla_model::ModelError),
    /// Publication clocks are invalid or cannot close the persisted axes.
    #[error(transparent)]
    Temporal(#[from] hylla_model::TemporalError),
    /// F2 (D4b MAJOR — ungated shadow writes): the per-lagom AUTHORITY gate
    /// ([`enforce_write_authority`]) refused this shadow MUTATION — a bound spawn
    /// straying from its pinned `(artifact, branch)` ([`McpError::ArtifactOutOfScope`]
    /// / [`McpError::BranchMismatch`]) or carrying no fixed shadow identity
    /// ([`McpError::WriteIdentityRequired`]). `hylla_shadow_copy`/`hylla_shadow_merge`
    /// are WgS-class mutating tools; they MUST route the same gate every GDD write
    /// leg does, or a bound agent could copy/merge outside its authority. Refusal
    /// fires BEFORE any `apply`, so zero rows are staged. Copy gates BOTH the read
    /// `source` AND the write `dest` (D7 — `shadow_branch` is agent-controlled, so
    /// the dest branch is the real write target); merge gates its promote target
    /// (the pinned live branch), the shadow being a read source.
    #[error(transparent)]
    Authority(#[from] McpError),
    /// §1.1.30 READS-included: the per-lagom READ gate (`resolve_authority`)
    /// refused `hylla_shadow_diff`'s live artifact/branch/pin tuple — a bound
    /// spawn straying from its pinned `(artifact, branch)` (`ArtifactOutOfScope`/
    /// `BranchMismatch`) or an unresolvable pin (`AuthorityMissing`). Shadow DIFF
    /// is a bounded READ, not a write, so it funnels the SAME read gate every
    /// enrich/concept read does (binding pins WIN over params) rather than the
    /// write-identity gate copy/merge use — refused BEFORE any `storage.nodes()`
    /// drain, so zero data is returned. Carries the shared [`super::search::ToolError`]
    /// so the typed [`McpError`] tag survives to the wire unflattened.
    #[error(transparent)]
    AuthorityRead(#[from] super::search::ToolError),
    /// `hylla_shadow_delete` closes a whole branch, so it acts only inside the
    /// tool's own `shadow/` namespace: any other name could be a live branch.
    #[error(
        "`{shadow_branch}` is not a shadow branch; hylla_shadow_delete closes only branches \
         named `{SHADOW_BRANCH_PREFIX}…`"
    )]
    NotAShadowBranch {
        /// The branch the caller named.
        shadow_branch: String,
    },
    /// Nothing is open under the named shadow branch: a mistyped name, or a
    /// shadow already deleted.
    #[error("shadow branch `{shadow_branch}` has no open node or edge to delete")]
    ShadowBranchEmpty {
        /// The branch the caller named.
        shadow_branch: String,
    },
    /// The named branch carries the shadow prefix but an ingest recorded it,
    /// so it is live data, not a shadow copy.
    #[error(
        "`{shadow_branch}` is an ingested branch, not a shadow copy; hylla_shadow_delete \
         never closes an ingested branch"
    )]
    IngestedBranch {
        /// The branch the caller named.
        shadow_branch: String,
    },
    /// A spawn pinned to one artifact and branch asked to delete a shadow.
    /// Nothing records which spawn made which shadow, so none is provably its
    /// own.
    #[error(
        "a bound spawn cannot delete `{shadow_branch}`: nothing records which spawn made a \
         shadow, so none is provably its own"
    )]
    BoundCallerCannotDelete {
        /// The branch the caller named.
        shadow_branch: String,
    },
    /// Another write landed on the shadow between the delete reading it and
    /// closing it, so the rows read are no longer the shadow. Nothing closed;
    /// calling again reads the shadow as it is now.
    #[error(
        "shadow branch `{shadow_branch}` changed while it was being deleted; nothing was closed, \
         call hylla_shadow_delete again"
    )]
    ShadowChanged {
        /// The branch the caller named.
        shadow_branch: String,
    },
}

impl From<ShadowToolError> for rmcp::ErrorData {
    fn from(err: ShadowToolError) -> Self {
        match err {
            // Authority rejects are caller-fault refusal-class (`invalid_params`)
            // — route through `McpError`'s own typed wire mapping so a bound
            // client branches on the stable `hylla_error` tag, never a generic
            // internal error.
            ShadowToolError::Authority(e) => e.into(),
            ShadowToolError::Temporal(e) => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "temporal" })),
            ),
            // Read-gate refusals carry their own typed `McpError` wire tag through
            // `ToolError`'s conversion — reuse it verbatim, never flattened.
            ShadowToolError::AuthorityRead(e) => e.into(),
            ShadowToolError::NotAShadowBranch { .. } => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "not-a-shadow-branch" })),
            ),
            ShadowToolError::ShadowBranchEmpty { .. } => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "shadow-branch-empty" })),
            ),
            ShadowToolError::IngestedBranch { .. } => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "ingested-branch" })),
            ),
            ShadowToolError::BoundCallerCannotDelete { .. } => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "bound-caller-cannot-delete" })),
            ),
            ShadowToolError::ShadowChanged { .. } => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "shadow-changed" })),
            ),
            other => rmcp::ErrorData::internal_error(other.to_string(), None),
        }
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
/// suffix — the branch-independent identity [`run_shadow_diff`](HyllaServer::run_shadow_diff) compares
/// live vs. shadow nodes by.
fn suffix(id: &NodeId, artifact_id: &str, branch: &str) -> String {
    let prefix = format!("{artifact_id}@{branch}");
    id.as_str().strip_prefix(&prefix).unwrap_or("").to_string()
}

/// Wire params for `hylla_shadow_copy`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShadowCopyParams {
    /// Required resolved destination publication clocks; never inherited from the source.
    pub publication_position: PublicationPosition,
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
    /// Required resolved live publication clocks; never inferred from the edit band.
    pub publication_position: PublicationPosition,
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

/// Wire params for `hylla_shadow_delete`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ShadowDeleteParams {
    /// Required resolved retirement clocks; existing row starts are retained.
    pub publication_position: PublicationPosition,
    /// Whether the retiring shadow scope has a git axis; ordinal zero is valid.
    pub scope_has_git: bool,
    /// The artifact the shadow belongs to.
    pub artifact_id: String,
    /// The live branch the shadow was copied from.
    pub branch: String,
    /// The shadow branch to discard; must be named `shadow/…`.
    pub shadow_branch: String,
}

/// `hylla_shadow_delete` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ShadowDeleteOutput {
    /// The shadow branch that was discarded.
    pub shadow_branch: String,
    /// Shadow node windows closed.
    pub nodes_closed: u64,
    /// Shadow edge windows closed.
    pub edges_closed: u64,
    /// The committed snapshot every window closed at; a read pinned before it
    /// still sees the shadow.
    pub closed_at: i64,
}

#[tool_router(router = shadow_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Creates a shadow workspace from a live snapshot (SPEC §6.7.6.3).
    #[tool(
        name = "hylla_shadow_copy",
        description = "Creates a shadow workspace (a sibling branch) from a live artifact snapshot. Requires resolved publication_position (release_value, release_scheme, draft, git_ordinal, ingest_count). Supply explicit null git_ordinal only for a gitless scope. New rows open all axes at that position, never at the source clocks or edit band."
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
        description = "Promotes a shadow branch's nodes/edges onto its live parent as one new committed edit snapshot. Requires resolved publication_position (release_value, release_scheme, draft, git_ordinal, ingest_count), with explicit null git_ordinal only for gitless scopes. New rows open their axes at the supplied position, never at the source clocks or edit band."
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

    /// Discards a shadow workspace by closing every open window in it.
    #[tool(
        name = "hylla_shadow_delete",
        description = "Discards a shadow branch (named shadow/…): closes every open node and edge at one new committed edit snapshot. Requires resolved publication_position (release_value, release_scheme, draft, git_ordinal, ingest_count) and scope_has_git. Supply explicit null git_ordinal only for a gitless scope. Existing axis starts stay unchanged; all axis ends close at the supplied position. Earlier pinned reads retain history; the live branch is untouched. Refused for a bound spawn, an ingested branch, invalid clocks, or a concurrent shadow write; nothing closes on refusal."
    )]
    async fn hylla_shadow_delete_tool(
        &self,
        Parameters(params): Parameters<ShadowDeleteParams>,
    ) -> Result<Json<ShadowDeleteOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_shadow_delete")?;
        self.run_shadow_delete(params)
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
        // F2: AUTHORITY gate FIRST — a bound spawn copying outside its pinned
        // artifact/branch (or with no fixed shadow identity) is refused before
        // ANY read or `apply`, exactly like the GDD write legs. WgS-class writes
        // never bypass the gate.
        enforce_write_authority(&source, self.scope().authority.as_ref())?;
        let shadow_branch = params
            .shadow_branch
            .unwrap_or_else(|| format!("{SHADOW_BRANCH_PREFIX}{}", uuid::Uuid::new_v4()));
        let dest = ArtifactRef::new(&params.artifact_id, &shadow_branch)?;
        // D7: gate the WRITE DEST too. `shadow_branch` is agent-controlled, so a
        // bound spawn pinned to `(artifact, branch)` whose source gate PASSES on
        // its pinned live branch could still name a dest that lands rows in an
        // UNGATED sibling branch — the source check never sees the dest ref (D4b
        // hole: `(A,main)` spawn writing `(A,"victim")`). But the plain write
        // gate is TOO strict for a copy: its dest branch is MEANT to differ
        // (default `shadow/<uuid>`), so `enforce_write_authority(&dest, ..)`
        // would BranchMismatch every bound copy (sol MAJOR — bricked). The copy
        // dest gate ([`enforce_shadow_dest_authority`]) instead allows a bound
        // dest iff its branch == the pinned live branch OR is in the tool's own
        // `shadow/` scratch namespace, refusing any OTHER branch (the victim
        // case) BEFORE any read/`apply`. Unbound/orch context unaffected.
        enforce_shadow_dest_authority(&dest, self.scope().authority.as_ref())?;
        let position = params.publication_position.resolve()?;
        let axes = hylla_model::AxisWindows::open(position)?;
        let source_scope = Scope::Artifact(source);
        let dest_scope = Scope::Artifact(dest);

        // BC1: copies land at committed band 1 (`SCALE`), NOT a raw band-0
        // `Snapshot::new(1)`. A raw sub-`SCALE` value on a committed graph is
        // legacy-shaped, and every new write refuses it (DL-18/DL-25). Band is
        // a FIXED compile-time const `1`, so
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
            axes: None,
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
                axes,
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
            axes: None,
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
                axes,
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
                    position,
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
        // F2 (§1.1.30 READS-included): shadow DIFF is a bounded READ over the pinned
        // live branch — funnel the SAME `resolve_authority` gate every enrich/concept
        // read does so a bound spawn diffing outside its pinned `(artifact, branch)`
        // is a typed refusal BEFORE any `storage.nodes()` drain (binding pins WIN over
        // params; copy/merge already gate their writes, diff was the one ungated read
        // leg). `@LATEST` supplies the identity+ceiling gate only — the diff compares
        // full-branch node sets, not a pinned-snapshot slice, so `bounded.at` is not
        // threaded into the reads below.
        let bounded = self
            .resolve_authority(
                params.artifact_id.clone(),
                params.branch.clone(),
                Some("@LATEST"),
                None,
            )
            .await?;
        let live_scope = Scope::Artifact(bounded.artifact_ref);
        // §1.1.30 READS-included: `shadow_branch` is agent-controlled, so a bound
        // spawn whose LIVE read gate PASSES on its pinned branch could still name a
        // SIBLING `shadow_branch` (a REAL other branch, e.g. "dev") and drain ALL
        // its nodes via `collect_by_suffix` — a cross-branch READ leak the live
        // gate never sees. Route the shadow read target through the SAME dest
        // predicate copy uses: allowed iff the branch == the pinned live branch OR
        // sits in the tool's own `shadow/` scratch namespace; any OTHER branch =
        // typed `BranchMismatch` BEFORE any drain (zero diff data). Unbound serve
        // (`None` authority) unaffected.
        let shadow_ref = ArtifactRef::new(&params.artifact_id, &params.shadow_branch)?;
        enforce_shadow_dest_authority(&shadow_ref, self.scope().authority.as_ref())?;
        let shadow_scope = Scope::Artifact(shadow_ref);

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
    /// [`suffix`] — the shared read [`run_shadow_diff`](Self::run_shadow_diff) runs twice (once per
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
            axes: None,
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
        // F2: AUTHORITY gate FIRST — the merge PROMOTES onto the pinned live
        // branch, so a bound spawn straying from its pinned artifact/branch (or
        // with no fixed identity) is refused before any read or `apply`.
        enforce_write_authority(&live_artifact, self.scope().authority.as_ref())?;
        // §1.1.30 READS+WRITES: `shadow_branch` is agent-controlled, and merge both
        // READS it AND PROMOTES its content onto the pinned live branch. The live
        // write gate above never sees the shadow ref, so a bound `(A,main)` spawn
        // whose live gate PASSES could still name a SIBLING `shadow_branch` ("dev")
        // and promote ANOTHER branch's content onto main. Route the shadow SOURCE
        // through the SAME dest predicate: branch == pinned live branch OR
        // `shadow/`-prefixed, else typed `BranchMismatch` BEFORE any read/`apply`
        // (zero rows promoted). Unbound serve unaffected.
        let shadow_ref = ArtifactRef::new(&params.artifact_id, &params.shadow_branch)?;
        enforce_shadow_dest_authority(&shadow_ref, self.scope().authority.as_ref())?;
        let shadow_scope = Scope::Artifact(shadow_ref);
        let live_scope = Scope::Artifact(live_artifact);
        let position = params.publication_position.resolve()?;
        let axes = hylla_model::AxisWindows::open(position)?;

        // The merge lands as ONE new COMMITTED version on the live branch, at
        // the snapshot `land_forward` places it: each merged node closes its
        // prior row (real time-travel) there. A working-band snapshot
        // (`N*SCALE + k`) here would read as an open edit session that blocks
        // every ingest and that an abandon deletes: a shadow merge is a graph
        // mutation, NEVER a GDD edit session, so it commits. The rows below keep
        // their shadow windows until the landing replaces them.
        let mut id_map: HashMap<NodeId, NodeId> = HashMap::new();
        let mut merged_nodes = Vec::new();
        let mut skipped = 0u64;
        let mut nodes = self.storage().nodes(NodeQuery {
            scope: Some(shadow_scope.clone()),
            kinds: Vec::new(),
            file_path: None,
            snapshot: None,
            axes: None,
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
                version: node.version,
                axes,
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
            axes: None,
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
                axes,
                ..edge
            });
        }
        drop(edges);

        let nodes_merged = merged_nodes.len() as u64;
        let edges_merged = merged_edges.len() as u64;
        if nodes_merged > 0 || edges_merged > 0 {
            self.land_forward(&live_scope, |at| {
                let window = SnapshotWindow::open(at);
                Ok(ChangeSet {
                    scope: live_scope.clone(),
                    position,
                    evict_file_paths: Vec::new(),
                    nodes: merged_nodes
                        .iter()
                        .map(|n| Node {
                            version: window,
                            ..n.clone()
                        })
                        .collect(),
                    edges: merged_edges
                        .iter()
                        .map(|e| Edge {
                            version: window,
                            ..e.clone()
                        })
                        .collect(),
                })
            })
            .await?;
        }

        Ok(ShadowMergeOutput {
            nodes_merged,
            edges_merged,
            nodes_skipped_out_of_scope: skipped,
        })
    }

    /// Closes every open node and edge window of a `shadow/` branch in ONE
    /// write, at the committed band past everything the branch recorded,
    /// closes included, and only if nothing wrote the branch since it was
    /// read. Closing is the delete this versioned store has: the write retires
    /// each closed node's embedding window in the same transaction, and
    /// time-travel reads keep the history.
    async fn run_shadow_delete(
        &self,
        params: ShadowDeleteParams,
    ) -> Result<ShadowDeleteOutput, ShadowToolError> {
        let live_artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        enforce_write_authority(&live_artifact, self.scope().authority.as_ref())?;
        // Refused for every caller, bound or not: this closes a whole branch,
        // so it acts only inside the shadow namespace, and below only on a
        // branch no ingest recorded.
        if !params.shadow_branch.starts_with(SHADOW_BRANCH_PREFIX)
            || params.shadow_branch == params.branch
        {
            return Err(ShadowToolError::NotAShadowBranch {
                shadow_branch: params.shadow_branch,
            });
        }
        let shadow_ref = ArtifactRef::new(&params.artifact_id, &params.shadow_branch)?;
        enforce_shadow_dest_authority(&shadow_ref, self.scope().authority.as_ref())?;
        // Nothing records which spawn made which shadow, so a bound spawn
        // cannot be shown to own the one it names.
        if self.scope().authority.is_some() {
            return Err(ShadowToolError::BoundCallerCannotDelete {
                shadow_branch: params.shadow_branch,
            });
        }
        let position = params.publication_position.resolve()?;
        if params.scope_has_git != position.git.is_some() {
            return Err(hylla_model::TemporalError::GitAvailabilityChanged.into());
        }
        // Read before anything the close is built from. Every write to the
        // branch moves this epoch, a rewrite in place included, so the write
        // below lands only if the branch is still exactly what was read here.
        let epoch = self.storage().artifact_mutation_epoch(&shadow_ref).await?;
        // The prefix is a naming convention, not a guarantee: a git branch
        // can carry it too, and an ingest records every branch it reads.
        match self.storage().get_artifact(&shadow_ref).await {
            Ok(_) => {
                return Err(ShadowToolError::IngestedBranch {
                    shadow_branch: params.shadow_branch,
                });
            }
            Err(hylla_storage::StorageError::ArtifactNotFound(_)) => {}
            Err(other) => return Err(other.into()),
        }
        let shadow_scope = Scope::Artifact(shadow_ref);

        let mut open_nodes = Vec::new();
        let mut nodes = self.storage().nodes(NodeQuery {
            scope: Some(shadow_scope.clone()),
            kinds: Vec::new(),
            file_path: None,
            snapshot: None,
            axes: None,
        });
        while let Some(node) = nodes.next().await {
            let node = node?;
            // All or nothing: a kind the caller may not write keeps the whole
            // shadow open, never half of it.
            self.scope().check_write(node.core.kind.as_str())?;
            open_nodes.push(node);
        }
        drop(nodes);

        let mut open_edges = Vec::new();
        let mut edges = self.storage().edges(EdgeQuery {
            scope: Some(shadow_scope.clone()),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
            axes: None,
        });
        while let Some(edge) = edges.next().await {
            open_edges.push(edge?);
        }
        drop(edges);

        if open_nodes.is_empty() && open_edges.is_empty() {
            return Err(ShadowToolError::ShadowBranchEmpty {
                shadow_branch: params.shadow_branch,
            });
        }
        // Past everything the shadow recorded, closes included: an open row's
        // start alone can sit below an earlier close, and closing there would
        // change what a read pinned between the two already reported.
        let band = self.storage().high_water(&shadow_scope).await?.band() + 1;
        let closed_at = Snapshot::committed(band).map_err(ShadowToolError::SnapshotDerive)?;
        let nodes_closed = open_nodes.len() as u64;
        let edges_closed = open_edges.len() as u64;
        let close = |window: SnapshotWindow| {
            window
                .close(closed_at)
                .map_err(ShadowToolError::SnapshotDerive)
        };
        let closed_nodes = open_nodes
            .into_iter()
            .map(|n| {
                Ok(Node {
                    version: close(n.version)?,
                    axes: n.axes.close(position, params.scope_has_git)?,
                    ..n
                })
            })
            .collect::<Result<Vec<_>, ShadowToolError>>()?;
        let closed_edges = open_edges
            .into_iter()
            .map(|e| {
                Ok(Edge {
                    version: close(e.version)?,
                    axes: e.axes.close(position, params.scope_has_git)?,
                    ..e
                })
            })
            .collect::<Result<Vec<_>, ShadowToolError>>()?;
        // One attempt: a retry would close rows this call never checked the
        // caller may write, so a changed shadow is refused and nothing closes.
        let landed = self
            .storage()
            .apply_forward_at_epoch(
                ChangeSet {
                    scope: shadow_scope,
                    position,
                    evict_file_paths: Vec::new(),
                    nodes: closed_nodes,
                    edges: closed_edges,
                },
                epoch,
            )
            .await;
        match landed {
            Ok(_) => {}
            Err(hylla_storage::StorageError::MutationEpochDrift { .. }) => {
                return Err(ShadowToolError::ShadowChanged {
                    shadow_branch: params.shadow_branch,
                });
            }
            Err(other) => return Err(other.into()),
        }

        Ok(ShadowDeleteOutput {
            shadow_branch: params.shadow_branch,
            nodes_closed,
            edges_closed,
            closed_at: closed_at.value(),
        })
    }

    /// Lands the batch `build` makes for a snapshot one committed band past
    /// everything `scope` recorded, closes included, so no read already pinned
    /// changes its answer; returns that snapshot.
    ///
    /// The mark is read before the write, so another writer can move it first.
    /// The write transaction reads it again and refuses a landing at or below
    /// it, and the batch is rebuilt above the new mark. A run of refusals is
    /// sustained contention, and the last one is returned rather than spinning.
    ///
    /// # Errors
    /// Whatever `build` raises, [`ShadowToolError::SnapshotDerive`] on a band
    /// overflow, or the storage refusal.
    async fn land_forward(
        &self,
        scope: &Scope,
        build: impl Fn(Snapshot) -> Result<ChangeSet, ShadowToolError>,
    ) -> Result<Snapshot, ShadowToolError> {
        const ATTEMPTS: usize = 8;
        let mut attempt = 1;
        loop {
            // Data-derived, so a top-band overflow is reachable: mapped to
            // `SnapshotDerive`, never the `InvalidArtifactRef` a bare `?`
            // would route a `ModelError` through.
            let band = self.storage().high_water(scope).await?.band() + 1;
            let at = Snapshot::committed(band).map_err(ShadowToolError::SnapshotDerive)?;
            match self.storage().apply_forward(build(at)?).await {
                Err(hylla_storage::StorageError::CasDrift {
                    cause: hylla_storage::CasDriftCause::StaleSnapshot,
                    ..
                }) if attempt < ATTEMPTS => attempt += 1,
                landed => {
                    landed?;
                    return Ok(at);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{ConfidenceTier, EdgeFamily, NodeCore, NodeIdBuilder};
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::{fixture_axes, fixture_closed_axes, fixture_position};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;
    use crate::tools::publication_position::ReleaseScheme;

    fn publication_position(
        release_value: i64,
        git_ordinal: Option<i64>,
        ingest_count: i64,
    ) -> PublicationPosition {
        PublicationPosition {
            release_value,
            release_scheme: ReleaseScheme::SemverBitpack,
            draft: false,
            git_ordinal,
            ingest_count,
        }
    }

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
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            axes: fixture_axes(),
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
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
            axes: fixture_axes(),
        }
    }

    async fn live_server(nodes: Vec<Node>, edges: Vec<Edge>, scope: Scope) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                position: fixture_position(),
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
    fn shadow_mutation_wire_params_require_all_publication_fields() {
        fn accepts(tool: &str, value: serde_json::Value) -> bool {
            match tool {
                "copy" => serde_json::from_value::<ShadowCopyParams>(value).is_ok(),
                "merge" => serde_json::from_value::<ShadowMergeParams>(value).is_ok(),
                "delete" => serde_json::from_value::<ShadowDeleteParams>(value).is_ok(),
                _ => unreachable!(),
            }
        }

        for tool in ["copy", "merge", "delete"] {
            let complete = serde_json::json!({
                "artifact_id": "fixture",
                "branch": "main",
                "shadow_branch": "shadow/wire",
                "scope_has_git": false,
                "publication_position": {
                    "release_value": 0,
                    "release_scheme": "semver_bitpack",
                    "draft": false,
                    "git_ordinal": null,
                    "ingest_count": 0
                }
            });
            assert!(
                accepts(tool, complete.clone()),
                "{tool}: explicit null is valid"
            );
            let mut missing = complete.clone();
            missing
                .as_object_mut()
                .unwrap()
                .remove("publication_position");
            assert!(!accepts(tool, missing), "{tool}: provenance is required");
            for field in [
                "release_value",
                "release_scheme",
                "draft",
                "git_ordinal",
                "ingest_count",
            ] {
                let mut missing = complete.clone();
                missing["publication_position"]
                    .as_object_mut()
                    .unwrap()
                    .remove(field);
                assert!(!accepts(tool, missing), "{tool}: {field} is required");
            }
            let mut zero = complete.clone();
            zero["publication_position"]["git_ordinal"] = serde_json::json!(0);
            zero["scope_has_git"] = serde_json::json!(true);
            assert!(accepts(tool, zero), "{tool}: ordinal zero is not gitless");
            if tool == "delete" {
                let mut missing = complete;
                missing.as_object_mut().unwrap().remove("scope_has_git");
                assert!(
                    !accepts(tool, missing),
                    "delete: git availability is required"
                );
            }
        }
    }

    #[test]
    fn shadow_mutation_schemas_require_publication_provenance() {
        for (schema, is_delete) in [
            (
                serde_json::to_value(schemars::schema_for!(ShadowCopyParams)).unwrap(),
                false,
            ),
            (
                serde_json::to_value(schemars::schema_for!(ShadowMergeParams)).unwrap(),
                false,
            ),
            (
                serde_json::to_value(schemars::schema_for!(ShadowDeleteParams)).unwrap(),
                true,
            ),
        ] {
            let required = schema["required"].as_array().unwrap();
            assert!(required.contains(&serde_json::json!("publication_position")));
            if is_delete {
                assert!(required.contains(&serde_json::json!("scope_has_git")));
            }
        }
        let schema = serde_json::to_value(schemars::schema_for!(PublicationPosition)).unwrap();
        let required = schema["required"].as_array().unwrap();
        for field in [
            "release_value",
            "release_scheme",
            "draft",
            "git_ordinal",
            "ingest_count",
        ] {
            assert!(
                required.contains(&serde_json::json!(field)),
                "schema requires {field}"
            );
        }
    }

    #[tokio::test]
    async fn shadow_copy_and_merge_tools_use_supplied_axes_not_source_or_edit_clocks() {
        let artifact = artifact();
        let live_scope = Scope::Artifact(artifact.clone());
        let server = live_server(
            vec![
                node(&artifact, "parent", "file.Source"),
                node(&artifact, "child", "code.Function"),
            ],
            vec![edge(&artifact, "parent", "child")],
            live_scope.clone(),
        )
        .await;
        let copy_position = publication_position(2 << 42, Some(0), 41);
        let copy_axes = hylla_model::AxisWindows::open(copy_position.resolve().unwrap()).unwrap();
        server
            .hylla_shadow_copy_tool(Parameters(ShadowCopyParams {
                publication_position: copy_position,
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/axes".into()),
            }))
            .await
            .expect("copy tool accepts ordinal zero");
        let shadow = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/axes").unwrap();
        let shadow_scope = Scope::Artifact(shadow.clone());
        let copied = server
            .storage()
            .get_node(
                &shadow_scope,
                &NodeIdBuilder::new(&shadow).segment("child").build(),
            )
            .await
            .expect("copied node");
        assert_eq!(copied.axes, copy_axes);
        assert_ne!(copied.axes, fixture_axes());
        let copied_edges = open_edges(&server, &shadow_scope).await;
        assert_eq!(copied_edges.len(), 1);
        assert_eq!(copied_edges[0].axes, copy_axes);
        assert_ne!(
            copy_axes.endpoints().snapshot_start,
            copied.version.version_start.value()
        );

        let merge_position = publication_position(3 << 42, Some(29), 43);
        let merge_axes = hylla_model::AxisWindows::open(merge_position.resolve().unwrap()).unwrap();
        server
            .hylla_shadow_merge_tool(Parameters(ShadowMergeParams {
                publication_position: merge_position,
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/axes".into(),
            }))
            .await
            .expect("merge tool");
        let merged = server
            .storage()
            .get_node(
                &live_scope,
                &NodeIdBuilder::new(&artifact).segment("child").build(),
            )
            .await
            .expect("merged node");
        assert_eq!(merged.axes, merge_axes);
        assert_ne!(merged.axes, copy_axes);
        assert_ne!(merged.axes, fixture_axes());
        let merged_edges = open_edges(&server, &live_scope).await;
        assert_eq!(merged_edges.len(), 1);
        assert_eq!(merged_edges[0].axes, merge_axes);
        assert_ne!(
            merge_axes.endpoints().snapshot_start,
            merged.version.version_start.value()
        );
        assert_eq!(
            server
                .storage()
                .get_node(&shadow_scope, &copied.core.id)
                .await
                .unwrap()
                .axes,
            copy_axes
        );
    }

    #[tokio::test]
    async fn shadow_delete_tool_retains_starts_and_closes_supplied_axis_ends() {
        for git in [None, Some(0)] {
            let artifact = artifact();
            let live_scope = Scope::Artifact(artifact.clone());
            let server = live_server(
                vec![
                    node(&artifact, "parent", "file.Source"),
                    node(&artifact, "child", "code.Function"),
                ],
                vec![edge(&artifact, "parent", "child")],
                live_scope,
            )
            .await;
            let start = publication_position(2 << 42, git, 41);
            let open = hylla_model::AxisWindows::open(start.resolve().unwrap()).unwrap();
            server
                .hylla_shadow_copy_tool(Parameters(ShadowCopyParams {
                    publication_position: start,
                    artifact_id: artifact.artifact_id.to_string(),
                    branch: artifact.branch.to_string(),
                    shadow_branch: Some("shadow/retire-axes".into()),
                }))
                .await
                .expect("copy with explicit git availability");
            let end = publication_position(3 << 42, git, 43);
            let expected = open.close(end.resolve().unwrap(), git.is_some()).unwrap();
            let Json(out) = server
                .hylla_shadow_delete_tool(Parameters(ShadowDeleteParams {
                    publication_position: end,
                    scope_has_git: git.is_some(),
                    artifact_id: artifact.artifact_id.to_string(),
                    branch: artifact.branch.to_string(),
                    shadow_branch: "shadow/retire-axes".into(),
                }))
                .await
                .expect("delete tool");
            assert_eq!((out.nodes_closed, out.edges_closed), (2, 1));
            let scope = Scope::Artifact(
                ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/retire-axes").unwrap(),
            );
            let before_close = Snapshot::committed(1).unwrap();
            let nodes = nodes_at(&server, &scope, before_close).await;
            assert_eq!(nodes.len(), 2);
            for row in nodes {
                assert_eq!(row.axes, expected);
                assert_eq!(row.version.version_end, Some(Snapshot::new(out.closed_at)));
            }
            let mut edges = server.storage().edges(EdgeQuery {
                scope: Some(scope.clone()),
                kinds: Vec::new(),
                from: None,
                to: None,
                snapshot: Some(hylla_model::SnapshotPredicate::At(before_close)),
                axes: None,
            });
            let retired = edges.next().await.unwrap().unwrap();
            assert_eq!(retired.axes, expected);
            assert!(edges.next().await.is_none());
            assert!(scope_empty(&server, &scope).await);
            assert!(open_edges(&server, &scope).await.is_empty());
        }
    }

    #[tokio::test]
    async fn shadow_delete_invalid_clocks_refuse_with_zero_writes() {
        use hylla_model::TemporalAxis;

        for (release, git, count, has_git, axis) in [
            (3 << 42, None, 43, true, None),
            (3 << 42, Some(29), 43, false, None),
            (0, Some(29), 43, true, Some(TemporalAxis::Version)),
            (3 << 42, Some(0), 43, true, Some(TemporalAxis::Git)),
            (3 << 42, Some(29), 0, true, Some(TemporalAxis::Snapshot)),
        ] {
            let artifact = artifact();
            let shadow =
                ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/invalid-axes").unwrap();
            let scope = Scope::Artifact(shadow.clone());
            let server = live_server(
                vec![
                    node(&shadow, "parent", "file.Source"),
                    node(&shadow, "child", "code.Function"),
                ],
                vec![edge(&shadow, "parent", "child")],
                scope.clone(),
            )
            .await;
            let epoch = server
                .storage()
                .artifact_mutation_epoch(&shadow)
                .await
                .unwrap();
            let high_water = server.storage().high_water(&scope).await.unwrap();
            let mut params = delete_params(&artifact, "shadow/invalid-axes");
            params.publication_position = publication_position(release, git, count);
            params.scope_has_git = has_git;
            let err = server
                .run_shadow_delete(params)
                .await
                .expect_err("invalid close");
            match axis {
                Some(expected) => assert!(
                    matches!(err, ShadowToolError::Temporal(hylla_model::TemporalError::Backward { axis, .. }) if axis == expected),
                    "{err:?}"
                ),
                None => assert!(
                    matches!(
                        err,
                        ShadowToolError::Temporal(
                            hylla_model::TemporalError::GitAvailabilityChanged
                        )
                    ),
                    "{err:?}"
                ),
            }
            let wire = rmcp::ErrorData::from(err);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            assert_eq!(wire.data.unwrap()["hylla_error"], "temporal");
            assert_eq!(
                server
                    .storage()
                    .artifact_mutation_epoch(&shadow)
                    .await
                    .unwrap(),
                epoch
            );
            assert_eq!(
                server.storage().high_water(&scope).await.unwrap(),
                high_water
            );
            let nodes = nodes_at(&server, &scope, Snapshot::new(1)).await;
            assert_eq!(nodes.len(), 2);
            for row in nodes {
                assert_eq!(row.axes, fixture_axes());
                assert_eq!(row.version.version_end, None);
            }
            let edges = open_edges(&server, &scope).await;
            assert_eq!(edges.len(), 1);
            assert_eq!(edges[0].axes, fixture_axes());
            assert_eq!(edges[0].version.version_end, None);
        }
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
        let parent = node(&artifact, "parent", "file.Source");
        let child = node(&artifact, "child", "code.Function");
        let server = live_server(
            vec![parent.clone(), child.clone()],
            vec![edge(&artifact, "parent", "child")],
            scope,
        )
        .await;

        let out = server
            .run_shadow_copy(ShadowCopyParams {
                publication_position: publication_position(1 << 42, Some(17), 37),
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
            start.seq(),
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
            axes: None,
        });
        let mut edge_count = 0u64;
        while let Some(edge) = edges.next().await {
            let edge = edge.expect("edge read");
            let es = edge.version.version_start;
            assert_eq!(
                es.seq(),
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                position: fixture_position(),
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
                publication_position: publication_position(1 << 42, Some(17), 37),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/2".into()),
            })
            .await
            .expect("shadow copy");

        assert_eq!(out.nodes_copied, 0);
        assert_eq!(out.nodes_skipped_out_of_scope, 1);
    }

    // ---- F2 (D4b MAJOR): shadow writes route the authority gate ----

    /// A server AUTHORITY-BOUND to `pinned` (with a fixed shadow identity) over a
    /// live graph seeded under `seed_scope`. Mirrors the GDD `bound_server` — the
    /// pin the WgS gate enforces on the shadow write legs.
    async fn bound_shadow_server(
        pinned: &ArtifactRef,
        seed_scope: Scope,
        nodes: Vec<Node>,
        edges: Vec<Edge>,
    ) -> HyllaServer {
        use crate::authority::{AuthorityBinding, ShadowSessionIdentity, VersionPin};
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: seed_scope,
                evict_file_paths: Vec::new(),
                nodes,
                edges,
            })
            .await
            .expect("apply");
        let binding = ScopeBinding::unrestricted().with_authority(Some(AuthorityBinding {
            artifact: pinned.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: Some(ShadowSessionIdentity {
                session_id: Some("sess-1".into()),
                shadow_id: None,
            }),
        }));
        HyllaServer::new(binding, Arc::new(storage))
    }

    /// True iff `scope` holds NO nodes — the refusal-before-mutation witness.
    async fn scope_empty(server: &HyllaServer, scope: &Scope) -> bool {
        let mut rows = server.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            file_path: None,
            snapshot: None,
            axes: None,
        });
        rows.next().await.is_none()
    }

    /// `hylla_shadow_copy` bound to a DIFFERENT artifact is refused
    /// [`McpError::ArtifactOutOfScope`] and stages ZERO shadow rows — the WgS gate
    /// fires before any read/`apply` (D4b MAJOR: copy was ungated).
    #[tokio::test]
    async fn shadow_copy_bound_to_other_artifact_refuses_and_writes_nothing() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let other = ArtifactRef::new("github.com/evil/other", "main").unwrap();
        let server = bound_shadow_server(
            &other,
            scope,
            vec![node(&artifact, "n", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_copy(ShadowCopyParams {
                publication_position: publication_position(1 << 42, Some(17), 37),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/x".into()),
            })
            .await
            .expect_err("bound-to-other copy must be refused");
        assert!(
            matches!(
                err,
                ShadowToolError::Authority(McpError::ArtifactOutOfScope { .. })
            ),
            "expected ArtifactOutOfScope, got {err}"
        );
        let shadow_scope =
            Scope::Artifact(ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/x").unwrap());
        assert!(
            scope_empty(&server, &shadow_scope).await,
            "an authority-refused copy must stage no shadow rows"
        );
    }

    /// D7: `hylla_shadow_copy` bound to `(A, main)` that names a `shadow_branch`
    /// OTHER than its pinned branch is refused [`McpError::BranchMismatch`] on the
    /// WRITE DEST — a bound `(A,main)` spawn cannot land rows in `(A,"victim")`
    /// even though its source read is in-scope. Zero-mutation witness: no rows in
    /// the victim scope (gate fires before any `apply`).
    #[tokio::test]
    async fn shadow_copy_bound_dest_branch_mismatch_refuses_and_writes_nothing() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        // Pinned to the SAME artifact+branch the copy reads from, with a fixed
        // identity — the source gate passes; only the dest branch strays.
        let server = bound_shadow_server(
            &artifact,
            scope,
            vec![node(&artifact, "n", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_copy(ShadowCopyParams {
                publication_position: publication_position(1 << 42, Some(17), 37),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("victim".into()),
            })
            .await
            .expect_err("bound copy to an off-pin dest branch must be refused");
        assert!(
            matches!(
                err,
                ShadowToolError::Authority(McpError::BranchMismatch {
                    ref requested,
                    ref pinned,
                }) if requested == "victim" && pinned == "main"
            ),
            "expected BranchMismatch{{victim,main}}, got {err}"
        );
        let victim_scope =
            Scope::Artifact(ArtifactRef::new(artifact.artifact_id.as_str(), "victim").unwrap());
        assert!(
            scope_empty(&server, &victim_scope).await,
            "a dest-refused copy must stage no rows in the target branch"
        );
    }

    /// D7 (sol MAJOR fix): a bound copy landing in the DEFAULT `shadow/<uuid>`
    /// dest SUCCEEDS — the pre-fix dest gate (`enforce_write_authority`) bricked
    /// it (dest branch `shadow/<uuid>` != pinned `main` → BranchMismatch). The
    /// copy dest gate allows the tool's own `shadow/` scratch namespace, so a
    /// bound spawn can do the one thing a shadow copy is FOR.
    #[tokio::test]
    async fn shadow_copy_bound_to_default_shadow_dest_succeeds() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = bound_shadow_server(
            &artifact,
            scope,
            vec![node(&artifact, "n", "code.Function")],
            vec![],
        )
        .await;

        let out = server
            .run_shadow_copy(ShadowCopyParams {
                publication_position: publication_position(1 << 42, Some(17), 37),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                // None → default `shadow/<uuid>` — the previously-bricked shape.
                shadow_branch: None,
            })
            .await
            .expect("bound copy to the default shadow/<uuid> dest must succeed");
        assert!(
            out.shadow_branch.starts_with("shadow/"),
            "default dest lands in the shadow/ namespace, got {}",
            out.shadow_branch
        );
        assert_eq!(out.nodes_copied, 1);
        let shadow_scope = Scope::Artifact(
            ArtifactRef::new(artifact.artifact_id.as_str(), &out.shadow_branch).unwrap(),
        );
        assert!(
            !scope_empty(&server, &shadow_scope).await,
            "the bound copy must actually stage rows in its shadow branch"
        );
    }

    /// D7: an EXPLICIT `shadow/…` dest is likewise in-band for a bound spawn
    /// (the namespace check keys on the prefix, not the uuid mint) — proving the
    /// victim refusal above bites only NON-shadow off-pin branches.
    #[tokio::test]
    async fn shadow_copy_bound_to_explicit_shadow_dest_succeeds() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = bound_shadow_server(
            &artifact,
            scope,
            vec![node(&artifact, "n", "code.Function")],
            vec![],
        )
        .await;

        let out = server
            .run_shadow_copy(ShadowCopyParams {
                publication_position: publication_position(1 << 42, Some(17), 37),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/explicit".into()),
            })
            .await
            .expect("bound copy to an explicit shadow/ dest must succeed");
        assert_eq!(out.shadow_branch, "shadow/explicit");
        assert_eq!(out.nodes_copied, 1);
    }

    /// Regression: the SAME off-branch copy on an UNBOUND serve succeeds — the
    /// dest gate only bites a bound spawn, never manual/orch use.
    #[tokio::test]
    async fn shadow_copy_unbound_copies_to_any_branch() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = live_server(vec![node(&artifact, "n", "code.Function")], vec![], scope).await;

        let out = server
            .run_shadow_copy(ShadowCopyParams {
                publication_position: publication_position(1 << 42, Some(17), 37),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("victim".into()),
            })
            .await
            .expect("unbound copy to any branch succeeds");
        assert_eq!(out.shadow_branch, "victim");
        assert_eq!(out.nodes_copied, 1);
    }

    /// `hylla_shadow_merge` bound to a DIFFERENT branch is refused
    /// [`McpError::BranchMismatch`] and never promotes onto the live branch (D4b
    /// MAJOR: merge was ungated).
    #[tokio::test]
    async fn shadow_merge_bound_to_other_branch_refuses_and_writes_nothing() {
        let artifact = artifact();
        let shadow = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/m").unwrap();
        let other_branch = ArtifactRef::new(artifact.artifact_id.as_str(), "feature").unwrap();
        // Seed one shadow node so a mutation, if it fired, would be observable.
        let server = bound_shadow_server(
            &other_branch,
            Scope::Artifact(shadow.clone()),
            vec![node(&shadow, "s", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_merge(ShadowMergeParams {
                publication_position: publication_position(2 << 42, Some(23), 41),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/m".into(),
            })
            .await
            .expect_err("bound-to-other-branch merge must be refused");
        assert!(
            matches!(
                err,
                ShadowToolError::Authority(McpError::BranchMismatch { .. })
            ),
            "expected BranchMismatch, got {err}"
        );
        assert!(
            scope_empty(&server, &Scope::Artifact(artifact.clone())).await,
            "an authority-refused merge must promote nothing onto the live branch"
        );
    }

    /// §1.1.30 READS-included (F2): `hylla_shadow_diff` is a bounded READ, so a
    /// spawn bound to a DIFFERENT artifact is refused [`McpError::ArtifactOutOfScope`]
    /// BEFORE any `storage.nodes()` drain — it returns ZERO diff data (the read leg
    /// funnels the same authority gate copy/merge writes do; diff was the one
    /// ungated read leg). The identity mismatch fires pre-storage in
    /// `resolve_bounded_read`, so neither branch is seeded.
    #[tokio::test]
    async fn shadow_diff_bound_to_other_artifact_refuses_and_reads_nothing() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let other = ArtifactRef::new("github.com/evil/other", "main").unwrap();
        let server = bound_shadow_server(
            &other,
            scope,
            vec![node(&artifact, "n", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_diff(ShadowDiffParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/x".into(),
            })
            .await
            .expect_err("a bound-to-other diff must be refused before any read");
        assert!(
            matches!(
                err,
                ShadowToolError::AuthorityRead(super::super::search::ToolError::Scope(
                    McpError::ArtifactOutOfScope { .. }
                ))
            ),
            "expected ArtifactOutOfScope read refusal, got {err}"
        );
    }

    /// A main-bound spawn diffing a DIFFERENT live branch is refused
    /// [`McpError::BranchMismatch`] on the read gate (branch is an identity key),
    /// parameterizing the divergence axis of the shadow-diff read gate.
    #[tokio::test]
    async fn shadow_diff_bound_to_other_branch_refuses() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let other_branch = ArtifactRef::new(artifact.artifact_id.as_str(), "feature").unwrap();
        let server = bound_shadow_server(
            &other_branch,
            scope,
            vec![node(&artifact, "n", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_diff(ShadowDiffParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/x".into(),
            })
            .await
            .expect_err("a feature-bound spawn must not diff the main branch");
        assert!(
            matches!(
                err,
                ShadowToolError::AuthorityRead(super::super::search::ToolError::Scope(
                    McpError::BranchMismatch { .. }
                ))
            ),
            "expected BranchMismatch read refusal, got {err}"
        );
    }

    /// CLASS FIX (§1.1.30 READS-included): a spawn bound to `(A, main)` whose LIVE
    /// read gate PASSES can still name a SIBLING `shadow_branch` ("dev", a REAL
    /// other branch) and drain ALL its nodes — a cross-branch READ leak. The shadow
    /// read target now routes [`enforce_shadow_dest_authority`]: a non-`shadow/`
    /// off-pin branch is a typed [`McpError::BranchMismatch`] BEFORE any
    /// `collect_by_suffix` drain (zero diff data). Seeds `dev` with a node the leak
    /// would surface; the empty `added`/`changed`/`removed` never even compute.
    #[tokio::test]
    async fn shadow_diff_bound_sibling_shadow_branch_refuses_and_reads_nothing() {
        let artifact = artifact();
        let dev = ArtifactRef::new(artifact.artifact_id.as_str(), "dev").unwrap();
        // Pinned to (A, main) — the live read gate PASSES; only the shadow_branch
        // strays to a real sibling branch.
        let server = bound_shadow_server(
            &artifact,
            Scope::Artifact(dev.clone()),
            vec![node(&dev, "secret", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_diff(ShadowDiffParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "dev".into(),
            })
            .await
            .expect_err("a bound spawn must not diff a sibling branch as its shadow");
        assert!(
            matches!(
                err,
                ShadowToolError::Authority(McpError::BranchMismatch {
                    ref requested,
                    ref pinned,
                }) if requested == "dev" && pinned == "main"
            ),
            "expected BranchMismatch{{dev,main}} on the shadow read target, got {err}"
        );
    }

    /// The diff class fix bites only NON-shadow off-pin branches: a bound spawn
    /// diffing its own `shadow/`-prefixed workspace still succeeds (the allowed
    /// axis of the shadow read gate).
    #[tokio::test]
    async fn shadow_diff_bound_to_shadow_prefixed_branch_succeeds() {
        let artifact = artifact();
        // Live "main" holds one node; the empty `shadow/` branch → it's "removed".
        let server = bound_shadow_server(
            &artifact,
            Scope::Artifact(artifact.clone()),
            vec![node(&artifact, "only-live", "code.Function")],
            vec![],
        )
        .await;

        let diff = server
            .run_shadow_diff(ShadowDiffParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/ok".into(),
            })
            .await
            .expect("a bound diff of the tool's own shadow/ namespace must succeed");
        assert_eq!(diff.removed, vec!["/only-live".to_string()]);
        assert_eq!(diff.added, Vec::<String>::new());
        assert_eq!(diff.changed, Vec::<String>::new());
    }

    /// CLASS FIX (WORSE leg): a spawn bound to `(A, main)` whose LIVE write gate
    /// PASSES can still name a SIBLING `shadow_branch` ("dev") and PROMOTE that
    /// branch's content onto pinned main. The shadow SOURCE now routes
    /// [`enforce_shadow_dest_authority`]: a non-`shadow/` off-pin branch is a typed
    /// [`McpError::BranchMismatch`] BEFORE any read/`apply` — zero rows promoted.
    #[tokio::test]
    async fn shadow_merge_bound_sibling_shadow_branch_refuses_and_writes_nothing() {
        let artifact = artifact();
        let dev = ArtifactRef::new(artifact.artifact_id.as_str(), "dev").unwrap();
        // Pinned to (A, main) — the live write gate PASSES; seed dev content the
        // leak would promote onto main.
        let server = bound_shadow_server(
            &artifact,
            Scope::Artifact(dev.clone()),
            vec![node(&dev, "sibling", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_merge(ShadowMergeParams {
                publication_position: publication_position(2 << 42, Some(23), 41),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "dev".into(),
            })
            .await
            .expect_err("a bound spawn must not promote a sibling branch onto its live pin");
        assert!(
            matches!(
                err,
                ShadowToolError::Authority(McpError::BranchMismatch {
                    ref requested,
                    ref pinned,
                }) if requested == "dev" && pinned == "main"
            ),
            "expected BranchMismatch{{dev,main}} on the shadow source, got {err}"
        );
        assert!(
            scope_empty(&server, &Scope::Artifact(artifact.clone())).await,
            "a shadow-source-refused merge must promote nothing onto the live branch"
        );
    }

    /// The merge class fix bites only NON-shadow off-pin branches: a bound spawn
    /// promoting its own `shadow/`-prefixed workspace onto its pinned live branch
    /// still succeeds (the one thing a bound shadow merge is FOR).
    #[tokio::test]
    async fn shadow_merge_bound_to_shadow_prefixed_branch_succeeds() {
        let artifact = artifact();
        let shadow = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/ok").unwrap();
        let server = bound_shadow_server(
            &artifact,
            Scope::Artifact(shadow.clone()),
            vec![node(&shadow, "s", "code.Function")],
            vec![],
        )
        .await;

        let out = server
            .run_shadow_merge(ShadowMergeParams {
                publication_position: publication_position(2 << 42, Some(23), 41),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/ok".into(),
            })
            .await
            .expect("a bound merge of the tool's own shadow/ namespace must succeed");
        assert_eq!(out.nodes_merged, 1);
        let live_id = NodeIdBuilder::new(&artifact).segment("s").build();
        let promoted = server
            .storage()
            .get_node(&Scope::Artifact(artifact.clone()), &live_id)
            .await
            .expect("the bound merge must promote its shadow node onto live");
        assert_eq!(promoted.core.name.as_str(), "s");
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
                position: fixture_position(),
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
                publication_position: publication_position(1 << 42, Some(17), 37),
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
                position: fixture_position(),
                scope: shadow_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![new_in_shadow],
                edges: Vec::new(),
            })
            .await
            .expect("mutate shadow");

        let out = server
            .run_shadow_merge(ShadowMergeParams {
                publication_position: publication_position(2 << 42, Some(23), 41),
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
        let mut root = node(&artifact, "root", "file.Source");
        root.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        let server = live_server(vec![root.clone()], Vec::new(), live_scope.clone()).await;

        server
            .run_shadow_copy(ShadowCopyParams {
                publication_position: publication_position(1 << 42, Some(17), 37),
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
                position: fixture_position(),
                scope: shadow_scope,
                evict_file_paths: Vec::new(),
                nodes: vec![child],
                edges: vec![child_edge],
            })
            .await
            .expect("mutate shadow");

        let out = server
            .run_shadow_merge(ShadowMergeParams {
                publication_position: publication_position(2 << 42, Some(23), 41),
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
            merged_child.version.version_start.seq(),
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
            axes: None,
        });
        let mut edge_survived = false;
        while let Some(e) = edges.next().await {
            if e.expect("edge row").to == child_id {
                edge_survived = true;
            }
        }
        assert!(edge_survived, "merged edge survives reconcile");
    }

    // ---- hylla_shadow_delete ----

    fn delete_params(artifact: &ArtifactRef, shadow_branch: &str) -> ShadowDeleteParams {
        ShadowDeleteParams {
            publication_position: publication_position(3 << 42, Some(29), 43),
            scope_has_git: true,
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            shadow_branch: shadow_branch.into(),
        }
    }

    /// Every edge window open in `scope`.
    async fn open_edges(server: &HyllaServer, scope: &Scope) -> Vec<Edge> {
        let mut rows = server.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: None,
            to: None,
            snapshot: None,
            axes: None,
        });
        let mut out = Vec::new();
        while let Some(edge) = rows.next().await {
            out.push(edge.expect("edge row"));
        }
        out
    }

    /// Every node visible in `scope` at `at` — the temporal read a delete must
    /// leave answering.
    async fn nodes_at(server: &HyllaServer, scope: &Scope, at: Snapshot) -> Vec<Node> {
        let mut rows = server.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            file_path: None,
            snapshot: Some(hylla_model::SnapshotPredicate::At(at)),
            axes: None,
        });
        let mut out = Vec::new();
        while let Some(node) = rows.next().await {
            out.push(node.expect("node row"));
        }
        out
    }

    #[tokio::test]
    async fn shadow_delete_closes_every_open_shadow_row_and_leaves_live_untouched() {
        let artifact = artifact();
        let live_scope = Scope::Artifact(artifact.clone());
        let server = live_server(
            vec![
                node(&artifact, "parent", "file.Source"),
                node(&artifact, "child", "code.Function"),
            ],
            vec![edge(&artifact, "parent", "child")],
            live_scope.clone(),
        )
        .await;
        server
            .run_shadow_copy(ShadowCopyParams {
                publication_position: publication_position(1 << 42, Some(17), 37),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/d".into()),
            })
            .await
            .expect("shadow copy");
        let shadow_scope =
            Scope::Artifact(ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/d").unwrap());

        let out = server
            .run_shadow_delete(delete_params(&artifact, "shadow/d"))
            .await
            .expect("shadow delete");

        assert_eq!(out.shadow_branch, "shadow/d");
        assert_eq!(out.nodes_closed, 2);
        assert_eq!(out.edges_closed, 1);
        let closed_at = Snapshot::committed(2).unwrap();
        assert_eq!(out.closed_at, closed_at.value());
        assert!(
            scope_empty(&server, &shadow_scope).await,
            "no shadow node is open after the delete"
        );
        assert!(
            open_edges(&server, &shadow_scope).await.is_empty(),
            "no shadow edge is open after the delete"
        );
        // Closed, not erased: the copy is still readable at the snapshot it held.
        assert_eq!(
            nodes_at(&server, &shadow_scope, Snapshot::committed(1).unwrap())
                .await
                .len(),
            2,
            "the deleted shadow stays readable at its own snapshot"
        );
        assert!(
            nodes_at(&server, &shadow_scope, closed_at).await.is_empty(),
            "nothing of the shadow is visible from the close onward"
        );
        // The live parent is untouched.
        assert!(!scope_empty(&server, &live_scope).await);
        assert_eq!(open_edges(&server, &live_scope).await.len(), 1);
    }

    /// The tool closes a whole branch, so a live branch is never its target —
    /// bound or not.
    #[tokio::test]
    async fn shadow_delete_refuses_a_branch_outside_the_shadow_namespace() {
        let artifact = artifact();
        let live_scope = Scope::Artifact(artifact.clone());
        let server = live_server(
            vec![node(&artifact, "n", "code.Function")],
            vec![],
            live_scope.clone(),
        )
        .await;

        for target in ["main", "victim", "shadowed/x"] {
            let err = server
                .run_shadow_delete(delete_params(&artifact, target))
                .await
                .expect_err("a non-shadow branch must be refused");
            assert!(
                matches!(err, ShadowToolError::NotAShadowBranch { ref shadow_branch } if shadow_branch == target),
                "expected NotAShadowBranch for {target}, got {err}"
            );
        }
        assert!(
            !scope_empty(&server, &live_scope).await,
            "a refused delete closes nothing on the live branch"
        );
    }

    /// A name with nothing open under it is a typo or a second delete; saying
    /// "0 closed" would hide both.
    #[tokio::test]
    async fn shadow_delete_refuses_a_shadow_branch_with_nothing_open() {
        let artifact = artifact();
        let server = live_server(
            vec![node(&artifact, "n", "code.Function")],
            vec![],
            Scope::Artifact(artifact.clone()),
        )
        .await;

        let err = server
            .run_shadow_delete(delete_params(&artifact, "shadow/never-copied"))
            .await
            .expect_err("an empty shadow branch must be refused");
        assert!(
            matches!(err, ShadowToolError::ShadowBranchEmpty { ref shadow_branch } if shadow_branch == "shadow/never-copied"),
            "expected ShadowBranchEmpty, got {err}"
        );

        server
            .run_shadow_copy(ShadowCopyParams {
                publication_position: publication_position(1 << 42, Some(17), 37),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: Some("shadow/twice".into()),
            })
            .await
            .expect("shadow copy");
        server
            .run_shadow_delete(delete_params(&artifact, "shadow/twice"))
            .await
            .expect("first delete");
        let again = server
            .run_shadow_delete(delete_params(&artifact, "shadow/twice"))
            .await
            .expect_err("a second delete must be refused");
        assert!(
            matches!(again, ShadowToolError::ShadowBranchEmpty { .. }),
            "expected ShadowBranchEmpty on the second delete, got {again}"
        );
    }

    /// All or nothing: a kind the caller may not write keeps the whole shadow
    /// open rather than leaving part of it behind.
    #[tokio::test]
    async fn shadow_delete_refuses_when_a_kind_is_outside_the_scope_binding() {
        let artifact = artifact();
        let shadow = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/k").unwrap();
        let shadow_scope = Scope::Artifact(shadow.clone());
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: shadow_scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    node(&shadow, "allowed", "file.Source"),
                    node(&shadow, "denied", "code.Function"),
                ],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from("code.Function")]);
        let server = HyllaServer::new(binding, Arc::new(storage));

        let err = server
            .run_shadow_delete(delete_params(&artifact, "shadow/k"))
            .await
            .expect_err("a delete reaching a denied kind must be refused");
        assert!(
            matches!(
                err,
                ShadowToolError::Authority(McpError::OutOfScopeWrite { ref kind }) if kind == "code.Function"
            ),
            "expected OutOfScopeWrite, got {err}"
        );
        assert_eq!(
            nodes_at(&server, &shadow_scope, Snapshot::committed(9).unwrap())
                .await
                .len(),
            2,
            "a refused delete closes nothing"
        );
    }

    #[tokio::test]
    async fn shadow_delete_bound_to_other_artifact_refuses_and_closes_nothing() {
        let artifact = artifact();
        let shadow = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/b").unwrap();
        let other = ArtifactRef::new("github.com/evil/other", "main").unwrap();
        let server = bound_shadow_server(
            &other,
            Scope::Artifact(shadow.clone()),
            vec![node(&shadow, "s", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_delete(delete_params(&artifact, "shadow/b"))
            .await
            .expect_err("a bound-to-other delete must be refused");
        assert!(
            matches!(
                err,
                ShadowToolError::Authority(McpError::ArtifactOutOfScope { .. })
            ),
            "expected ArtifactOutOfScope, got {err}"
        );
        assert!(!scope_empty(&server, &Scope::Artifact(shadow)).await);
    }

    #[tokio::test]
    async fn shadow_delete_bound_to_other_branch_refuses_and_closes_nothing() {
        let artifact = artifact();
        let shadow = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/b").unwrap();
        let feature = ArtifactRef::new(artifact.artifact_id.as_str(), "feature").unwrap();
        let server = bound_shadow_server(
            &feature,
            Scope::Artifact(shadow.clone()),
            vec![node(&shadow, "s", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_delete(delete_params(&artifact, "shadow/b"))
            .await
            .expect_err("a feature-bound spawn must not delete main's shadow");
        assert!(
            matches!(
                err,
                ShadowToolError::Authority(McpError::BranchMismatch { .. })
            ),
            "expected BranchMismatch, got {err}"
        );
        assert!(!scope_empty(&server, &Scope::Artifact(shadow)).await);
    }

    /// A bound spawn may name its own pinned branch as the shadow on copy; it
    /// may never close that branch through delete.
    #[tokio::test]
    async fn shadow_delete_bound_refuses_its_own_live_branch() {
        let artifact = artifact();
        let live_scope = Scope::Artifact(artifact.clone());
        let server = bound_shadow_server(
            &artifact,
            live_scope.clone(),
            vec![node(&artifact, "n", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_delete(delete_params(&artifact, "main"))
            .await
            .expect_err("a bound delete of the pinned live branch must be refused");
        assert!(
            matches!(err, ShadowToolError::NotAShadowBranch { .. }),
            "expected NotAShadowBranch, got {err}"
        );
        assert!(!scope_empty(&server, &live_scope).await);
    }

    /// Nothing records which spawn made a shadow, so a bound spawn cannot be
    /// shown to own the one it names; it may delete none.
    #[tokio::test]
    async fn shadow_delete_bound_refuses_every_shadow_and_closes_nothing() {
        let artifact = artifact();
        let shadow = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/own").unwrap();
        let shadow_scope = Scope::Artifact(shadow.clone());
        let server = bound_shadow_server(
            &artifact,
            shadow_scope.clone(),
            vec![node(&shadow, "s", "code.Function")],
            vec![],
        )
        .await;

        let err = server
            .run_shadow_delete(delete_params(&artifact, "shadow/own"))
            .await
            .expect_err("a bound spawn cannot prove the shadow is its own");
        assert!(
            matches!(err, ShadowToolError::BoundCallerCannotDelete { ref shadow_branch } if shadow_branch == "shadow/own"),
            "expected BoundCallerCannotDelete, got {err}"
        );
        assert!(!scope_empty(&server, &shadow_scope).await);
    }

    /// A branch an ingest recorded is live data even when its name starts
    /// with `shadow/`; the delete refuses it and closes nothing.
    #[tokio::test]
    async fn shadow_delete_refuses_an_ingested_branch_named_like_a_shadow() {
        let artifact = artifact();
        let ingested = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/real").unwrap();
        let ingested_scope = Scope::Artifact(ingested.clone());
        let server = live_server(
            vec![node(&ingested, "n", "code.Function")],
            vec![],
            ingested_scope.clone(),
        )
        .await;
        server
            .storage()
            .upsert_artifact(
                &ingested,
                &hylla_storage::ArtifactMeta {
                    display_name: "a git branch called shadow/real".into(),
                    latest_version: Snapshot::committed(1).unwrap(),
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("record the ingest");

        let err = server
            .run_shadow_delete(delete_params(&artifact, "shadow/real"))
            .await
            .expect_err("an ingested branch must be refused");
        assert!(
            matches!(err, ShadowToolError::IngestedBranch { ref shadow_branch } if shadow_branch == "shadow/real"),
            "expected IngestedBranch, got {err}"
        );
        assert!(!scope_empty(&server, &ingested_scope).await);
    }

    /// The close lands past everything the shadow already recorded, closes
    /// included, so a read pinned between an earlier close and this delete
    /// keeps the answer it gave.
    #[tokio::test]
    async fn shadow_delete_closes_after_the_shadows_latest_close() {
        let artifact = artifact();
        let shadow = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/r").unwrap();
        let shadow_scope = Scope::Artifact(shadow.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let mut a = node(&shadow, "a", "code.Function");
        a.version = SnapshotWindow::open(c1);
        let mut b = node(&shadow, "b", "code.Function");
        b.version = SnapshotWindow::open(c1);
        let server = live_server(vec![a, b.clone()], vec![], shadow_scope.clone()).await;
        b.version = b.version.close(c3).unwrap();
        b.axes = fixture_closed_axes();
        server
            .storage()
            .apply(ChangeSet {
                position: fixture_position(),
                scope: shadow_scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![b],
                edges: Vec::new(),
            })
            .await
            .expect("close b at c3");
        let c2 = Snapshot::committed(2).unwrap();
        let before = nodes_at(&server, &shadow_scope, c2).await.len();
        assert_eq!(before, 2, "a read at c2 sees a and b");

        let out = server
            .run_shadow_delete(delete_params(&artifact, "shadow/r"))
            .await
            .expect("delete");

        assert_eq!(out.closed_at, Snapshot::committed(4).unwrap().value());
        assert_eq!(
            nodes_at(&server, &shadow_scope, c2).await.len(),
            2,
            "the read at c2 still answers a and b"
        );
    }

    /// A merge lands past everything the live branch already recorded, closes
    /// included.
    #[tokio::test]
    async fn shadow_merge_lands_after_the_live_branchs_latest_close() {
        let artifact = artifact();
        let live_scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        let mut kept = node(&artifact, "kept", "code.Function");
        kept.version = SnapshotWindow::open(c1);
        let mut gone = node(&artifact, "gone", "code.Function");
        gone.version = SnapshotWindow::open(c1);
        let server = live_server(vec![kept, gone.clone()], vec![], live_scope.clone()).await;
        gone.version = gone.version.close(c3).unwrap();
        gone.axes = fixture_closed_axes();
        server
            .storage()
            .apply(ChangeSet {
                position: fixture_position(),
                scope: live_scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![gone],
                edges: Vec::new(),
            })
            .await
            .expect("close gone at c3");
        let shadow = ArtifactRef::new(artifact.artifact_id.as_str(), "shadow/m2").unwrap();
        let mut fresh = node(&shadow, "fresh", "code.Function");
        fresh.version = SnapshotWindow::open(c1);
        server
            .storage()
            .apply(ChangeSet {
                position: fixture_position(),
                scope: Scope::Artifact(shadow),
                evict_file_paths: Vec::new(),
                nodes: vec![fresh],
                edges: Vec::new(),
            })
            .await
            .expect("seed the shadow");

        server
            .run_shadow_merge(ShadowMergeParams {
                publication_position: publication_position(2 << 42, Some(23), 41),
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                shadow_branch: "shadow/m2".into(),
            })
            .await
            .expect("merge");

        let merged = server
            .storage()
            .get_node(
                &live_scope,
                &NodeIdBuilder::new(&artifact).segment("fresh").build(),
            )
            .await
            .expect("merged live");
        assert_eq!(
            merged.version.version_start,
            Snapshot::committed(4).unwrap()
        );
    }

    #[test]
    fn delete_refusals_carry_a_stable_wire_tag() {
        for (err, tag) in [
            (
                ShadowToolError::NotAShadowBranch {
                    shadow_branch: "main".into(),
                },
                "not-a-shadow-branch",
            ),
            (
                ShadowToolError::ShadowBranchEmpty {
                    shadow_branch: "shadow/x".into(),
                },
                "shadow-branch-empty",
            ),
            (
                ShadowToolError::IngestedBranch {
                    shadow_branch: "shadow/x".into(),
                },
                "ingested-branch",
            ),
            (
                ShadowToolError::BoundCallerCannotDelete {
                    shadow_branch: "shadow/x".into(),
                },
                "bound-caller-cannot-delete",
            ),
            (
                ShadowToolError::ShadowChanged {
                    shadow_branch: "shadow/x".into(),
                },
                "shadow-changed",
            ),
        ] {
            let wire = rmcp::ErrorData::from(err);
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            assert_eq!(wire.data.expect("data")["hylla_error"], tag);
        }
    }

    /// A delete racing another writer on the same shadow: the rival commits
    /// after the delete read the shadow's rows and before it reads the mark
    /// it closes above, the one gap a real second caller can hit.
    mod delete_race {
        use std::sync::Mutex;

        use hylla_model::SnapshotPredicate;
        use pretty_assertions::assert_eq;

        use super::*;

        const SHADOW: &str = "shadow/raced";

        fn shadow() -> ArtifactRef {
            ArtifactRef::new(artifact().artifact_id.as_str(), SHADOW).unwrap()
        }

        /// A shadow of two nodes and the edge between them at c1, and a server
        /// whose next mark read first lands what `rival` builds from them.
        async fn raced(
            rival: impl FnOnce(&[Node], &[Edge]) -> Option<ChangeSet>,
        ) -> (HyllaServer, Vec<Node>, Vec<Edge>) {
            let shadow = shadow();
            let c1 = Snapshot::committed(1).unwrap();
            let mut nodes = vec![
                node(&shadow, "parent", "file.Source"),
                node(&shadow, "child", "code.Function"),
            ];
            let mut edges = vec![edge(&shadow, "parent", "child")];
            for n in &mut nodes {
                n.version = SnapshotWindow::open(c1);
            }
            for e in &mut edges {
                e.version = SnapshotWindow::open(c1);
            }
            let inner = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
                .await
                .expect("open");
            inner.ensure_schema().await.expect("ensure_schema");
            inner
                .apply(ChangeSet {
                    position: fixture_position(),
                    scope: Scope::Artifact(shadow),
                    evict_file_paths: Vec::new(),
                    nodes: nodes.clone(),
                    edges: edges.clone(),
                })
                .await
                .expect("seed the shadow");
            // The real store, with the rival landed in the gap between the
            // delete's row read and its mark read. The same delete with no
            // rival is `shadow_delete_closes_every_open_shadow_row_and_leaves_live_untouched`
            // on the bare adapter, and `with_no_rival_the_harness_deletes_the_shadow` here.
            let storage = crate::testing::Faulty {
                rival_at_high_water: Mutex::new(rival(&nodes, &edges)),
                ..crate::testing::Faulty::over(Arc::new(inner))
            };
            (
                HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)),
                nodes,
                edges,
            )
        }

        async fn open_ids(server: &HyllaServer) -> Vec<String> {
            let mut rows = server.storage().nodes(NodeQuery {
                scope: Some(Scope::Artifact(shadow())),
                kinds: Vec::new(),
                file_path: None,
                snapshot: None,
                axes: None,
            });
            let mut ids = Vec::new();
            while let Some(row) = rows.next().await {
                ids.push(row.expect("node").core.name.to_string());
            }
            ids.sort();
            ids
        }

        /// Another delete of the same shadow wins the race and closes it at
        /// c2. The loser's rows are stale: landing them would move every close
        /// past c2, so a read pinned at c2 would see the shadow again.
        #[tokio::test]
        async fn a_delete_that_loses_to_another_leaves_the_winners_closes_standing() {
            let c2 = Snapshot::committed(2).unwrap();
            let (server, _, _) = raced(|nodes, edges| {
                Some(ChangeSet {
                    position: fixture_position(),
                    scope: Scope::Artifact(shadow()),
                    evict_file_paths: Vec::new(),
                    nodes: nodes
                        .iter()
                        .map(|n| Node {
                            version: n.version.close(c2).unwrap(),
                            axes: fixture_closed_axes(),
                            ..n.clone()
                        })
                        .collect(),
                    edges: edges
                        .iter()
                        .map(|e| Edge {
                            version: e.version.close(c2).unwrap(),
                            axes: fixture_closed_axes(),
                            ..e.clone()
                        })
                        .collect(),
                })
            })
            .await;

            let lost = server
                .run_shadow_delete(delete_params(&artifact(), SHADOW))
                .await;

            let shadow_scope = Scope::Artifact(shadow());
            let mut history = server.storage().nodes(NodeQuery {
                scope: Some(shadow_scope.clone()),
                kinds: Vec::new(),
                file_path: None,
                snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
                axes: None,
            });
            let mut ends = Vec::new();
            while let Some(row) = history.next().await {
                ends.push(row.expect("node").version.version_end);
            }
            assert_eq!(ends, [Some(c2), Some(c2)], "the winner's closes stand");
            assert!(
                nodes_at(&server, &shadow_scope, c2).await.is_empty(),
                "a read at the winner's close still sees nothing"
            );
            assert!(
                matches!(lost, Err(ShadowToolError::ShadowChanged { ref shadow_branch }) if shadow_branch == SHADOW),
                "the loser is refused as a changed shadow, got {lost:?}"
            );
        }

        /// A node lands in the shadow after the delete read it. Closing only
        /// what was read would report the shadow deleted with that node still
        /// open, so the whole delete is refused and nothing closes.
        #[tokio::test]
        async fn a_node_added_after_the_read_refuses_the_delete_and_closes_nothing() {
            let (server, _, _) = raced(|nodes, _| {
                Some(ChangeSet {
                    position: fixture_position(),
                    scope: Scope::Artifact(shadow()),
                    evict_file_paths: Vec::new(),
                    nodes: vec![Node {
                        core: NodeCore {
                            id: NodeIdBuilder::new(&shadow()).segment("late").build(),
                            name: "late".into(),
                            ..nodes[0].core.clone()
                        },
                        ..nodes[0].clone()
                    }],
                    edges: Vec::new(),
                })
            })
            .await;

            let raced = server
                .run_shadow_delete(delete_params(&artifact(), SHADOW))
                .await;

            assert_eq!(
                open_ids(&server).await,
                ["child", "late", "parent"],
                "nothing closes when the shadow changed under the delete"
            );
            assert!(
                matches!(raced, Err(ShadowToolError::ShadowChanged { .. })),
                "got {raced:?}"
            );
        }

        /// The control: with no rival the same harness deletes the shadow, so
        /// the refusals above are the race, not the harness.
        #[tokio::test]
        async fn with_no_rival_the_harness_deletes_the_shadow() {
            let (server, _, _) = raced(|_, _| None).await;

            let out = server
                .run_shadow_delete(delete_params(&artifact(), SHADOW))
                .await
                .expect("an unraced delete lands");

            assert_eq!((out.nodes_closed, out.edges_closed), (2, 1));
            assert!(open_ids(&server).await.is_empty());
        }
    }
}
