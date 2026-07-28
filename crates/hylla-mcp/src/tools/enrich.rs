//! `hylla_enrichment_context` / `hylla_submit_summary` / `hylla_enrichment_ready`
//! — the agent-driven enrichment tool trio (SPEC §1.1.21/§6.3).
//!
//! Every wire method here is a thin translation layer over `hylla-enrich`'s
//! already-tested store-backed handlers
//! ([`hylla_enrich::enrichment_context`], [`hylla_enrich::submit_summaries`],
//! [`hylla_enrich::enrichment_ready`]) — this module owns exactly the
//! wire-shape conversion, the [`StorageAdapter`] that lets those handlers run
//! against this crate's `Arc<dyn hylla_storage::Storage>` (they're generic
//! over [`hylla_enrich::EnrichmentStore`], not `dyn Storage`, so they stay
//! decoupled from the storage crate's full surface), and the SPEC §1.1.16
//! write-side scope gate `hylla_submit_summary` applies BEFORE handing a
//! submission to the containment gate — a write targeting a `kind` this
//! server's [`crate::ScopeBinding`] denies is rejected as
//! `out-of-scope-write` per-item, independent of whether the containment
//! gate itself would have accepted it, matching this crate's other mutating
//! tools' "symmetrically scope-gated" contract.

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_model::{ApplyReport, ChangeSet, Edge, EdgeQuery, Node, NodeId, NodeQuery, Scope};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Every tool method in this module ultimately fails with one of these.
///
/// Declared locally (rather than reusing `tools::search::ToolError`) because
/// this crate's build-unit split keeps `tools/search.rs` out of this file's
/// edit scope — adding the `HandlerError`/gate-rejection variants this
/// module needs there would require editing a sibling file. A small amount
/// of local duplication (the `InvalidArtifactRef`/`Scope` shape mirrors
/// `search::ToolError`'s own) is the smaller cost.
#[derive(Debug, thiserror::Error)]
pub(crate) enum EnrichToolError {
    /// A direct `hylla-storage` call (outside the `hylla-enrich` handler
    /// itself, e.g. the pre-write scope-gate read) failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// Authority resolution (`resolve_authority`) rejected the call's
    /// artifact/branch/pin tuple — a partial/absent tuple, an unresolvable pin,
    /// or a bound-spawn identity/ceiling violation. Carries the shared
    /// [`super::search::ToolError`] so the typed [`crate::McpError`] tag
    /// (`authority-missing`/`artifact-out-of-scope`/`branch-mismatch`/…)
    /// survives to the wire unflattened.
    #[error(transparent)]
    Authority(#[from] super::search::ToolError),
    /// The underlying `hylla-enrich` store-backed handler failed (a
    /// containment-gate rejection, a plan-construction error, or a
    /// propagated store error).
    #[error(transparent)]
    Handler(#[from] hylla_enrich::HandlerError<hylla_storage::StorageError>),
    /// `ArtifactRef::new` rejected an empty `artifact_id`/`branch`.
    #[error(transparent)]
    InvalidArtifactRef(#[from] hylla_model::ModelError),
    /// The target node exists but is not visible under the caller's scope
    /// binding — SPEC §1.1.16 requires this to look like "not found".
    #[error("node `{id}` is not visible under the current scope binding")]
    NodeNotVisible {
        /// The id that was looked up.
        id: String,
    },
}

impl From<EnrichToolError> for rmcp::ErrorData {
    fn from(err: EnrichToolError) -> Self {
        match err {
            // Reuse `ToolError`'s own conversion so scope/authority typed tags
            // (`out-of-scope`/`authority-missing`/`branch-mismatch`) reach the
            // client exactly as `McpError` defines them, not flattened to a
            // generic internal error.
            EnrichToolError::Authority(inner) => inner.into(),
            other => rmcp::ErrorData::internal_error(other.to_string(), None),
        }
    }
}

/// Adapts `&dyn hylla_storage::Storage` to [`hylla_enrich::EnrichmentStore`].
///
/// `hylla-enrich`'s handlers are generic over `EnrichmentStore` (an
/// associated-`Error`-typed, narrow port — see that crate's own module doc
/// for why) rather than `dyn hylla_storage::Storage` directly, so this
/// server needs exactly this one-line forwarding impl to run them against
/// its real storage backend. `LibsqlStorage`'s inherent methods already match
/// this port's shape byte-for-byte (per `hylla-enrich`'s own doc), and so
/// does `hylla_storage::Storage`'s trait signature — this wrapper exists
/// only because `dyn Storage` cannot itself carry an associated `Error`
/// type ( `Storage::apply`/`get_node` already return the concrete
/// `hylla_storage::StorageError`, which is exactly what `Self::Error` is set
/// to here).
struct StorageAdapter<'a>(&'a dyn hylla_storage::Storage);

#[async_trait]
impl hylla_enrich::EnrichmentStore for StorageAdapter<'_> {
    type Error = hylla_storage::StorageError;

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, Self::Error> {
        self.0.get_node(scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, Self::Error>> {
        self.0.nodes(q)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, Self::Error>> {
        self.0.edges(q)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, Self::Error> {
        self.0.apply(cs).await
    }
}

/// Maps an [`hylla_enrich::IneligibleReason`] to its stable wire tag.
fn ineligible_reason_str(reason: hylla_enrich::IneligibleReason) -> &'static str {
    match reason {
        hylla_enrich::IneligibleReason::AnonymousBlock => "anonymous_block",
        hylla_enrich::IneligibleReason::ExternalStub => "external_stub",
        hylla_enrich::IneligibleReason::NoContent => "no_content",
        hylla_enrich::IneligibleReason::AnalysisSubstrate => "analysis_substrate",
        // DL-124 bookkeeping (`registry.SlotAnchor`). Exhaustive by design —
        // NO wildcard arm: a new reason must be given its own wire tag here,
        // never silently collapse into a neighbouring one.
        hylla_enrich::IneligibleReason::Bookkeeping => "bookkeeping",
    }
}

/// Wire params for `hylla_enrichment_context`.
///
/// `deny_unknown_fields`: a misspelled/extra param is a loud deserialization
/// error, never a silently-dropped no-op (SPEC §1.1.22 NO SILENT CAPS).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnrichmentContextParams {
    /// The node being asked about (typically a candidate for
    /// `hylla_submit_summary`).
    pub node_id: String,
    /// The node's artifact — MANDATORY authority (SPEC §3.1.3/§14.1); the read
    /// is artifact/branch/snapshot-pinned before storage.
    pub artifact_id: String,
    /// The artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot the node + its children are read AS OF, in canonical wire
    /// spelling (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` |
    /// `git_hash:<hash>`) — the whole context view is one pinned snapshot.
    pub version_pin: String,
    /// Optional fixed diff window (`<lower>..<upper>`); its resolved upper may
    /// never exceed the pin (AC3).
    #[serde(default)]
    pub version_range: Option<String>,
}

/// One containment child's resolved status, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ChildStatusDto {
    /// The child's id.
    pub id: String,
    /// The child's display name.
    pub name: String,
    /// The child's structural kind.
    pub kind: String,
    /// Whether the child is a valid enrichment target at all.
    pub eligible: bool,
    /// Why the child is ineligible, if it is (`None` when `eligible`).
    pub ineligible_reason: Option<String>,
    /// The child's current `enrichment_status`, if it has reached the
    /// pipeline at all.
    pub enrichment_status: Option<String>,
    /// The child's grounded summary prose, once `enrichment_status` is
    /// `enriched` — the actual grounding text a parent's own summary is
    /// built from, not just the boolean fact that summarization happened.
    pub summary: Option<String>,
}

/// `hylla_enrichment_context` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EnrichmentContextOutput {
    /// The node this context was requested for.
    pub node_id: String,
    /// The target node's own raw content (Layer2 page text for `doc.Page`
    /// nodes; `None` for `code.*`/`doc.Section` nodes, whose text lives in
    /// the source file at their locator's range instead) — the grounding
    /// text an agent reads before writing this node's own summary, distinct
    /// from `children`'s already-summarized text.
    pub content: Option<String>,
    /// Its direct CONTAINMENT children, each with resolved eligibility and
    /// enrichment state — everything the containment-completeness gate
    /// [`hylla_submit_summary`](HyllaServer::hylla_submit_summary_tool)
    /// re-checks needs to ground a summary of `node_id`.
    pub children: Vec<ChildStatusDto>,
}

/// One summary submission, wire-shaped.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SummarySubmissionParam {
    /// The node being summarized.
    pub node_id: String,
    /// The grounded summary prose itself — the text an agent wrote after
    /// reading this node's content and its containment children's
    /// summaries via `hylla_enrichment_context`.
    pub summary: String,
    /// `<algo-name>@<semver>` (or `human-curated`) identifying what produced
    /// this summary.
    pub algo_provenance: String,
    /// The prompt/algorithm version used.
    pub algo_version: String,
}

/// Wire params for `hylla_submit_summary`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SubmitSummaryParams {
    /// The artifact every submitted node lives in.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// The batch of submissions — each is independently gated, so one
    /// rejection never affects its siblings.
    pub items: Vec<SummarySubmissionParam>,
}

/// One batch item's outcome, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SubmitOutcomeDto {
    /// The node this outcome is for.
    pub node_id: String,
    /// Whether the gate accepted this submission and the write landed.
    pub accepted: bool,
    /// Why this item was rejected, if it was (`None` when `accepted`).
    pub error: Option<String>,
}

/// `hylla_submit_summary` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SubmitSummaryOutput {
    /// Per-item outcomes, in the same order as the request's `items`.
    pub outcomes: Vec<SubmitOutcomeDto>,
}

/// Wire params for `hylla_enrichment_ready`.
///
/// `deny_unknown_fields`: a misspelled/extra param is a loud deserialization
/// error, never a silently-dropped no-op (SPEC §1.1.22 NO SILENT CAPS).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnrichmentReadyParams {
    /// The artifact whose ready frontier to compute — MANDATORY authority
    /// (SPEC §3.1.3/§14.1); the frontier is artifact/branch/snapshot-pinned.
    pub artifact_id: String,
    /// The artifact's branch — MANDATORY; branch is an identity key.
    pub branch: String,
    /// The snapshot the frontier is computed AS OF, in canonical wire spelling
    /// (`@LATEST` | `snapshot:<i64>` | `release:<x.y.z>` | `git_hash:<hash>`).
    pub version_pin: String,
    /// Optional fixed diff window (`<lower>..<upper>`); its resolved upper may
    /// never exceed the pin (AC3).
    #[serde(default)]
    pub version_range: Option<String>,
}

/// One dispatchable unit, wire-shaped.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReadyUnitDto {
    /// The node(s) to enrich together (an SCC-collapsed cycle dispatches as
    /// one unit).
    pub node_ids: Vec<String>,
    /// The unit's dep-level, for agent-facing presentation only — dispatch
    /// itself is per-unit-dependency, not a global level counter (see
    /// `hylla_enrich::ReadyUnit`'s own doc).
    pub level: u32,
}

/// `hylla_enrichment_ready` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EnrichmentReadyOutput {
    /// The current dep-leveled ready frontier, recomputed live from state on
    /// every call (never cached across writes).
    pub units: Vec<ReadyUnitDto>,
}

#[tool_router(router = enrich_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Returns a node's CONTAINMENT children plus their resolved
    /// eligibility/enrichment state (SPEC §1.1.21).
    #[tool(
        name = "hylla_enrichment_context",
        description = "Returns a node's CONTAINMENT children + their summaries as grounding."
    )]
    async fn hylla_enrichment_context_tool(
        &self,
        Parameters(params): Parameters<EnrichmentContextParams>,
    ) -> Result<Json<EnrichmentContextOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_enrichment_context")?;
        self.run_enrichment_context(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// The ONE gated write path: stamps `enrichment_*` predicates onto each
    /// batch item independently, rejecting any whose containment children
    /// are not all summarized (SPEC §1.1.21).
    #[tool(
        name = "hylla_submit_summary",
        description = "Writes a grounded summary; rejected if any CONTAINMENT child is unsummarized."
    )]
    async fn hylla_submit_summary_tool(
        &self,
        Parameters(params): Parameters<SubmitSummaryParams>,
    ) -> Result<Json<SubmitSummaryOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_submit_summary")?;
        self.run_submit_summary(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Returns the current dep-leveled ready-queue frontier — nodes whose
    /// containment children are all satisfied and may be summarized now
    /// (SPEC §7.1).
    #[tool(
        name = "hylla_enrichment_ready",
        description = "Returns the current dep-leveled ready-queue frontier for enrichment."
    )]
    async fn hylla_enrichment_ready_tool(
        &self,
        Parameters(params): Parameters<EnrichmentReadyParams>,
    ) -> Result<Json<EnrichmentReadyOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_enrichment_ready")?;
        self.run_enrichment_ready(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    async fn run_enrichment_context(
        &self,
        params: EnrichmentContextParams,
    ) -> Result<EnrichmentContextOutput, EnrichToolError> {
        // Authority mandatory: the node + its children are read AS OF the
        // resolved pin within the bound artifact scope (a HEAD read would leak a
        // later-band or working-band row / another branch's node). Funnels
        // through the ONE shared `resolve_authority` every bounded read uses.
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                &params.version_pin,
                params.version_range.as_deref(),
            )
            .await?;
        let scope = Scope::Artifact(bounded.artifact_ref.clone());
        let node_id = super::search::parse_node_id(params.node_id.clone());
        let adapter = StorageAdapter(self.storage());
        let policy = hylla_enrich::DefaultEligibilityPolicy;

        let ctx = hylla_enrich::enrichment_context(&adapter, &policy, &scope, &node_id, bounded.at)
            .await?;

        if !super::search::visible(self.scope(), ctx.node.core.kind.as_str(), None) {
            return Err(EnrichToolError::NodeNotVisible { id: params.node_id });
        }

        let children = ctx
            .children
            .into_iter()
            .map(|c| {
                let (eligible, ineligible_reason) = match c.eligibility {
                    hylla_enrich::Eligibility::Summarizable => (true, None),
                    hylla_enrich::Eligibility::Ineligible(reason) => {
                        (false, Some(ineligible_reason_str(reason).to_string()))
                    }
                };
                let summary = c
                    .enrichment
                    .as_ref()
                    .filter(|e| e.status == hylla_model::EnrichmentStatus::Enriched)
                    .map(|e| e.summary.clone());
                ChildStatusDto {
                    id: c.id.to_string(),
                    name: c.name.to_string(),
                    kind: c.kind.to_string(),
                    eligible,
                    ineligible_reason,
                    enrichment_status: c.enrichment.map(|e| match e.status {
                        hylla_model::EnrichmentStatus::Enriched => "enriched".to_string(),
                        hylla_model::EnrichmentStatus::EnrichmentIneligible => {
                            "enrichment_ineligible".to_string()
                        }
                    }),
                    summary,
                }
            })
            .collect();

        Ok(EnrichmentContextOutput {
            node_id: ctx.node.core.id.to_string(),
            content: ctx.node.core.content.clone(),
            children,
        })
    }

    async fn run_submit_summary(
        &self,
        params: SubmitSummaryParams,
    ) -> Result<SubmitSummaryOutput, EnrichToolError> {
        // C1-class (SOL): a `Wm` WRITE MUST funnel the SAME authority gate the
        // bounded reads do — a bare `ArtifactRef::new` let an artifact-A-bound
        // spawn pass artifact B and write B's node summaries with ZERO refusal.
        // `resolve_authority` makes the binding's pinned artifact+branch WIN: a
        // divergent B is a typed `ArtifactOutOfScope` / `BranchMismatch` refusal
        // BEFORE any read/write, while an UNBOUND orch call (binding None) is used
        // as-is. `hylla_submit_summary` has no `version_pin` param (summaries mint
        // in place on committed nodes), so `@LATEST` supplies the authority ceiling
        // only. The per-item `check_write(kind)` below stays the symmetric kind
        // half (SPEC §1.1.16), independent of this identity gate.
        let bounded = self
            .resolve_authority(params.artifact_id, params.branch, "@LATEST", None)
            .await?;
        // DL-92 (§1.1.30): capture the resolved authority ceiling (Copy) BEFORE the
        // artifact_ref move, so the per-item write-band gate below can hold every
        // summary's target band at/under it.
        let ceiling = bounded.at;
        let scope = Scope::Artifact(bounded.artifact_ref);
        let adapter = StorageAdapter(self.storage());
        let policy = hylla_enrich::DefaultEligibilityPolicy;

        // SPEC §1.1.16: writes are symmetrically scope-gated. A node whose
        // `kind` this server's binding denies is rejected here, BEFORE it
        // ever reaches the containment gate, so "out of scope" and
        // "containment incomplete" stay two distinct, independently
        // observable outcomes rather than the write-scope check silently
        // riding along inside the gate's own rejection.
        let mut submissions = Vec::with_capacity(params.items.len());
        let mut out_of_scope: Vec<SubmitOutcomeDto> = Vec::new();
        for item in params.items {
            let node_id = super::search::parse_node_id(item.node_id.clone());
            let node = self.storage().get_node(&scope, &node_id).await?;
            // DL-92 (§1.1.30 — lagom bounds gate WRITES too): a summary stamps at
            // the target node's OWN committed band, and `get_node` reads HEAD, so
            // route the SHARED write-band ceiling gate here too. Keeps the whole
            // `Wm` write-band class closed at one funnel: a band past the pin is a
            // per-item authority refusal (observable alongside the kind gate below),
            // so a future per-item version arg cannot silently reopen it. Unbound =
            // unchanged. (Today `resolve_authority`'s `@LATEST` ceiling already
            // bounds HEAD — thus every committed band — `<=` the pin, so this is the
            // belt to that suspenders.)
            if let Err(err) = crate::authority_gate::enforce_write_band_ceiling(
                node.version.version_start,
                ceiling,
                self.scope().authority.as_ref(),
            ) {
                out_of_scope.push(SubmitOutcomeDto {
                    node_id: node_id.to_string(),
                    accepted: false,
                    error: Some(err.to_string()),
                });
                continue;
            }
            if let Err(err) = self.scope().check_write(node.core.kind.as_str()) {
                out_of_scope.push(SubmitOutcomeDto {
                    node_id: node_id.to_string(),
                    accepted: false,
                    error: Some(err.to_string()),
                });
                continue;
            }
            submissions.push(hylla_enrich::SummarySubmission {
                node_id,
                enrichment: hylla_model::Enrichment {
                    algo_provenance: item.algo_provenance.into(),
                    algo_version: item.algo_version.into(),
                    review_due: false,
                    last_reviewed_at: None,
                    review_pass: 0,
                    status: hylla_model::EnrichmentStatus::Enriched,
                    summary: item.summary,
                },
            });
        }

        let gate_results =
            hylla_enrich::submit_summaries(&adapter, &policy, &scope, submissions).await;

        let mut outcomes: Vec<SubmitOutcomeDto> = gate_results
            .into_iter()
            .map(|outcome| match outcome {
                hylla_enrich::SubmitOutcome::Accepted { node_id } => SubmitOutcomeDto {
                    node_id: node_id.to_string(),
                    accepted: true,
                    error: None,
                },
                hylla_enrich::SubmitOutcome::Rejected { node_id, error } => SubmitOutcomeDto {
                    node_id: node_id.to_string(),
                    accepted: false,
                    error: Some(error.to_string()),
                },
            })
            .collect();
        outcomes.extend(out_of_scope);

        Ok(SubmitSummaryOutput { outcomes })
    }

    async fn run_enrichment_ready(
        &self,
        params: EnrichmentReadyParams,
    ) -> Result<EnrichmentReadyOutput, EnrichToolError> {
        // Authority mandatory: the frontier is computed over the pinned
        // committed view (a later ingest or another session's working edit
        // never widens a bound spawn's ready-queue).
        let bounded = self
            .resolve_authority(
                params.artifact_id,
                params.branch,
                &params.version_pin,
                params.version_range.as_deref(),
            )
            .await?;
        let scope = Scope::Artifact(bounded.artifact_ref.clone());
        let adapter = StorageAdapter(self.storage());
        let policy = hylla_enrich::DefaultEligibilityPolicy;

        let batch = hylla_enrich::enrichment_ready(&adapter, &policy, &scope, bounded.at).await?;
        let units = batch
            .units
            .into_iter()
            .map(|u| ReadyUnitDto {
                node_ids: u.node_ids.into_iter().map(|id| id.to_string()).collect(),
                level: u.level,
            })
            .collect();

        Ok(EnrichmentReadyOutput { units })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge as ModelEdge, EdgeFamily, Node as ModelNode, NodeCore,
        NodeIdBuilder, Snapshot, SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-enrich-fixture", "main").unwrap()
    }

    fn node(artifact: &ArtifactRef, segment: &str, kind: &str) -> ModelNode {
        node_at(artifact, segment, kind, 1)
    }

    /// A node at committed `band` — bounded reads require committed bands
    /// (`% SCALE == 0`); a raw `Snapshot::new(1)` reads as WORKING and is
    /// skipped by the snapshot-bounded read leg.
    fn node_at(artifact: &ArtifactRef, segment: &str, kind: &str, band: i64) -> ModelNode {
        ModelNode {
            core: NodeCore {
                id: NodeIdBuilder::new(artifact).segment(segment).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: segment.into(),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
            },
            version: SnapshotWindow::open(Snapshot::committed(band).unwrap()),
            enrichment: None,
        }
    }

    fn contains_edge(artifact: &ArtifactRef, from: &str, to: &str) -> ModelEdge {
        ModelEdge {
            from: NodeIdBuilder::new(artifact).segment(from).build(),
            to: NodeIdBuilder::new(artifact).segment(to).build(),
            // The ONE canonical containment family real ingest writes
            // (`EdgeFamily::Contains`, relation_kind None) — the containment
            // gate keys on the family, so this fixture must set it exactly.
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "structural-ingest@v1".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        }
    }

    /// `hylla_enrichment_context` params pinned to `pin` (canonical wire
    /// spelling, e.g. `@LATEST` / `snapshot:<i64>`).
    fn ctx_params(node_id: String, artifact: &ArtifactRef, pin: &str) -> EnrichmentContextParams {
        EnrichmentContextParams {
            node_id,
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: pin.into(),
            version_range: None,
        }
    }

    /// `hylla_enrichment_ready` params pinned to `pin`.
    fn ready_params(artifact: &ArtifactRef, pin: &str) -> EnrichmentReadyParams {
        EnrichmentReadyParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: pin.into(),
            version_range: None,
        }
    }

    async fn server_with(
        nodes: Vec<ModelNode>,
        edges: Vec<ModelEdge>,
        scope: Scope,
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
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    /// Applies each node in its OWN changeset (forward-only per artifact+branch)
    /// so a fixture can span multiple committed bands and branches, then returns
    /// an unrestricted server over the seeded store.
    async fn server_with_bands(nodes: Vec<ModelNode>) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        for n in nodes {
            let node_scope = n.core.scope.clone();
            storage
                .apply(ChangeSet {
                    scope: node_scope,
                    evict_file_paths: Vec::new(),
                    nodes: vec![n],
                    edges: Vec::new(),
                })
                .await
                .expect("apply band");
        }
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
    }

    #[tokio::test]
    async fn hylla_enrichment_context_reports_an_unsummarized_child() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let parent = node(&artifact, "parent", "code.File");
        let child = node(&artifact, "child", "code.Function");
        let server = server_with(
            vec![parent.clone(), child.clone()],
            vec![contains_edge(&artifact, "parent", "child")],
            scope,
        )
        .await;

        let out = server
            .run_enrichment_context(ctx_params(parent.core.id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("enrichment_context");

        assert_eq!(out.children.len(), 1);
        assert_eq!(out.children[0].id, child.core.id.to_string());
        assert!(out.children[0].eligible);
        assert_eq!(out.children[0].enrichment_status, None);
    }

    /// The load-bearing acceptance behavior: `hylla_submit_summary` REJECTS
    /// a parent whose child is unsummarized, then ACCEPTS the identical
    /// request once the child has been submitted — reject-then-accept
    /// through the tool layer, over a real libsql-backed store.
    #[tokio::test]
    async fn hylla_submit_summary_rejects_then_accepts_through_the_tool_layer() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let parent = node(&artifact, "parent", "code.File");
        let child = node(&artifact, "child", "code.Function");
        let server = server_with(
            vec![parent.clone(), child.clone()],
            vec![contains_edge(&artifact, "parent", "child")],
            scope,
        )
        .await;

        let submission = |node_id: String| SubmitSummaryParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            items: vec![SummarySubmissionParam {
                node_id,
                summary: "a grounded summary of this node".into(),
                algo_provenance: "summarize@0.1.0".into(),
                algo_version: "v1".into(),
            }],
        };

        let rejected = server
            .run_submit_summary(submission(parent.core.id.to_string()))
            .await
            .expect("submit_summary call");
        assert_eq!(rejected.outcomes.len(), 1);
        assert!(!rejected.outcomes[0].accepted);
        assert!(rejected.outcomes[0].error.is_some());

        let child_accepted = server
            .run_submit_summary(submission(child.core.id.to_string()))
            .await
            .expect("submit_summary call");
        assert!(child_accepted.outcomes[0].accepted);

        let now_accepted = server
            .run_submit_summary(submission(parent.core.id.to_string()))
            .await
            .expect("submit_summary call");
        assert!(
            now_accepted.outcomes[0].accepted,
            "parent must be accepted once its only child is summarized"
        );
    }

    #[tokio::test]
    async fn hylla_submit_summary_rejects_a_kind_outside_the_scope_binding_as_out_of_scope_write() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let leaf = node(&artifact, "leaf", "code.Function");
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![leaf.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from("code.Function")]);
        let server = HyllaServer::new(binding, Arc::new(storage));

        let out = server
            .run_submit_summary(SubmitSummaryParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                items: vec![SummarySubmissionParam {
                    node_id: leaf.core.id.to_string(),
                    summary: "a grounded summary of this node".into(),
                    algo_provenance: "summarize@0.1.0".into(),
                    algo_version: "v1".into(),
                }],
            })
            .await
            .expect("submit_summary call");

        assert!(!out.outcomes[0].accepted);
        assert!(
            out.outcomes[0]
                .error
                .as_ref()
                .unwrap()
                .contains("out-of-scope-write")
        );
    }

    #[tokio::test]
    async fn submit_summary_refuses_a_divergent_artifact_under_a_bound_spawn_and_writes_nothing() {
        use crate::authority::{AuthorityBinding, VersionPin};
        // C1-class (SOL): an artifact-A-bound spawn passing artifact B MUST be a
        // typed authority refusal BEFORE any read/write — a bare `ArtifactRef::new`
        // previously let it write B's node summaries under A's binding. The identity
        // gate runs pre-storage in `resolve_bounded_read`.
        let artifact_a = ArtifactRef::new("github.com/hylla-io/bound-enrich-a", "main").unwrap();
        let artifact_b = artifact();
        let leaf = node(&artifact_b, "leaf", "code.Function");
        let leaf_id = leaf.core.id.clone();
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact_b.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![leaf.clone()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        let binding = AuthorityBinding {
            artifact: artifact_a.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        let server = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            Arc::new(storage),
        );

        let err = server
            .run_submit_summary(SubmitSummaryParams {
                artifact_id: artifact_b.artifact_id.to_string(),
                branch: artifact_b.branch.to_string(),
                items: vec![SummarySubmissionParam {
                    node_id: leaf_id.to_string(),
                    summary: "a grounded summary of this node".into(),
                    algo_provenance: "summarize@0.1.0".into(),
                    algo_version: "v1".into(),
                }],
            })
            .await
            .expect_err("a bound spawn must not submit summaries for a divergent artifact");
        assert!(
            matches!(
                err,
                EnrichToolError::Authority(super::super::search::ToolError::Scope(
                    crate::McpError::ArtifactOutOfScope { .. }
                ))
            ),
            "got {err:?}"
        );

        // ZERO write: the node must still be unsummarized.
        let got = server
            .storage()
            .get_node(&Scope::Artifact(artifact_b.clone()), &leaf_id)
            .await
            .expect("node still present");
        assert!(
            got.enrichment.is_none(),
            "no summary may be written on a refused bound call"
        );
    }

    #[tokio::test]
    async fn submit_summary_bound_spawn_at_ceiling_band_is_accepted() {
        use crate::authority::{AuthorityBinding, VersionPin};
        // DL-92 (§1.1.30): the shared write-band ceiling gate is wired into
        // submit_summary too (Wm-class uniformity), so a future per-item version arg
        // cannot reopen the write-band class. A spawn bound at Snapshot(1) stamping a
        // summary on a committed band-1 leaf (== its ceiling) is ACCEPTED — the bound
        // happy path is preserved; the gate refuses only a band ABOVE the pin.
        let artifact = artifact();
        let leaf = node(&artifact, "leaf", "code.Function"); // committed band 1
        let leaf_id = leaf.core.id.clone();
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                evict_file_paths: Vec::new(),
                nodes: vec![leaf],
                edges: Vec::new(),
            })
            .await
            .expect("seed");
        let binding = AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: VersionPin::Snapshot(Snapshot::committed(1).unwrap()),
            version_range: None,
            identity: None,
        };
        let server = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(binding)),
            Arc::new(storage),
        );

        let out = server
            .run_submit_summary(SubmitSummaryParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                items: vec![SummarySubmissionParam {
                    node_id: leaf_id.to_string(),
                    summary: "a grounded summary of this node".into(),
                    algo_provenance: "summarize@0.1.0".into(),
                    algo_version: "v1".into(),
                }],
            })
            .await
            .expect("submit_summary call");
        assert!(
            out.outcomes[0].accepted,
            "a bound submit at the pinned ceiling band is accepted"
        );
    }

    /// The end-to-end proof for the summary-text bug this unit fixes: once a
    /// child is submitted with real prose via `hylla_submit_summary`, the
    /// PARENT's `hylla_enrichment_context` call surfaces that exact prose
    /// (not just a boolean "summarized" flag) — the wire-level shape of the
    /// live-proof step "hylla_enrichment_context on the doc root shows that
    /// child's summary text".
    #[tokio::test]
    async fn hylla_enrichment_context_surfaces_a_summarized_childs_summary_text() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let parent = node(&artifact, "parent", "code.File");
        let child = node(&artifact, "child", "code.Function");
        let server = server_with(
            vec![parent.clone(), child.clone()],
            vec![contains_edge(&artifact, "parent", "child")],
            scope,
        )
        .await;

        let prose = "This function validates the incoming request payload.";
        server
            .run_submit_summary(SubmitSummaryParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                items: vec![SummarySubmissionParam {
                    node_id: child.core.id.to_string(),
                    summary: prose.into(),
                    algo_provenance: "summarize@0.1.0".into(),
                    algo_version: "v1".into(),
                }],
            })
            .await
            .expect("submit_summary call")
            .outcomes[0]
            .accepted
            .then_some(())
            .expect("child submission must be accepted");

        let ctx = server
            .run_enrichment_context(ctx_params(parent.core.id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("enrichment_context");

        assert_eq!(ctx.children.len(), 1);
        assert_eq!(ctx.children[0].summary.as_deref(), Some(prose));
    }

    #[tokio::test]
    async fn hylla_enrichment_ready_offers_the_child_before_the_parent() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let parent = node(&artifact, "parent", "code.File");
        let child = node(&artifact, "child", "code.Function");
        let server = server_with(
            vec![parent.clone(), child.clone()],
            vec![contains_edge(&artifact, "parent", "child")],
            scope,
        )
        .await;

        let out = server
            .run_enrichment_ready(ready_params(&artifact, "@LATEST"))
            .await
            .expect("enrichment_ready");

        let ready_ids: Vec<String> = out.units.iter().flat_map(|u| u.node_ids.clone()).collect();
        assert_eq!(ready_ids, vec![child.core.id.to_string()]);
    }

    // --- G14-B4c bounded-read authority tests (context + ready) -------------

    /// pin-N-cannot-see-N+1 (context): a node minted at band 2 is invisible to
    /// a band-1-pinned `hylla_enrichment_context`, but resolves at HEAD.
    #[tokio::test]
    async fn context_pin_n_cannot_see_n_plus_1() {
        let artifact = artifact();
        let n1 = node_at(&artifact, "one", "code.Function", 1);
        let n2 = node_at(&artifact, "two", "code.Function", 2);
        let n2_id = n2.core.id.clone();
        let server = server_with_bands(vec![n1, n2]).await;

        let err = server
            .run_enrichment_context(ctx_params(n2_id.to_string(), &artifact, "snapshot:1000000"))
            .await
            .expect_err("band-2 node must not resolve at a band-1 pin");
        assert!(matches!(
            err,
            EnrichToolError::Handler(hylla_enrich::HandlerError::NotFound { .. })
        ));

        let ok = server
            .run_enrichment_context(ctx_params(n2_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("band-2 node resolves at HEAD");
        assert_eq!(ok.node_id, n2_id.to_string());
    }

    /// branch-A-cannot-see-B (context): a main-bound call cannot resolve a
    /// dev-branch node id.
    #[tokio::test]
    async fn context_branch_a_cannot_see_branch_b() {
        let main = artifact();
        let dev = ArtifactRef::new("github.com/hylla-io/mcp-enrich-fixture", "dev").unwrap();
        let on_main = node(&main, "m", "code.Function");
        let on_dev = node(&dev, "d", "code.Function");
        let dev_id = on_dev.core.id.clone();
        let server = server_with_bands(vec![on_main, on_dev]).await;

        let err = server
            .run_enrichment_context(ctx_params(dev_id.to_string(), &main, "@LATEST"))
            .await
            .expect_err("a main-bound call must not resolve a dev node");
        assert!(matches!(
            err,
            EnrichToolError::Handler(hylla_enrich::HandlerError::NotFound { .. })
        ));
    }

    /// working-row-never-surfaces (context): a committed-pinned call returns the
    /// committed row, never the in-flight `advance_working` edit's content.
    #[tokio::test]
    async fn context_working_row_never_surfaces() {
        use hylla_model::HashHex;
        use hylla_storage::WorkingAdvance;
        use hylla_test_support::fixtures::make_located_node;

        const REGION_HEX: &str = "ef46db3751d8e999";
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");

        let mut seed = make_located_node(
            &artifact,
            "wip.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        seed.core.name = "committedname".into();
        let seed_id = seed.core.id.clone();
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![seed],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed");

        let mut wip = make_located_node(&artifact, "wip.rs", 0, REGION_HEX);
        wip.core.name = "workingname".into();
        storage
            .advance_working(WorkingAdvance {
                node: wip,
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_HEX).unwrap(),
            })
            .await
            .expect("advance working");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        // A committed pin never surfaces the working-band edit — the target
        // resolves to the committed row (name unchanged).
        let out = server
            .run_enrichment_context(ctx_params(seed_id.to_string(), &artifact, "@LATEST"))
            .await
            .expect("enrichment_context");
        assert_eq!(out.node_id, seed_id.to_string());
    }

    /// partial-authority = authority-missing pre-storage (context): an empty
    /// `version_pin` fails to parse in `resolve_authority` BEFORE any storage
    /// touch — a typed authority error, never an unbounded read.
    #[tokio::test]
    async fn context_partial_authority_is_authority_missing_pre_storage() {
        let artifact = artifact();
        let child = node(&artifact, "child", "code.Function");
        let child_id = child.core.id.clone();
        let server = server_with(vec![child], Vec::new(), Scope::Artifact(artifact.clone())).await;

        let err = server
            .run_enrichment_context(ctx_params(child_id.to_string(), &artifact, ""))
            .await
            .expect_err("empty version_pin is authority-missing");
        assert!(matches!(
            err,
            EnrichToolError::Authority(super::super::search::ToolError::Scope(
                crate::McpError::AuthorityMissing { .. }
            ))
        ));
    }

    /// pin-N-cannot-see-N+1 (ready): a band-2 node is not offered by a
    /// band-1-pinned `hylla_enrichment_ready`; it appears at HEAD.
    #[tokio::test]
    async fn ready_pin_n_cannot_see_n_plus_1() {
        let artifact = artifact();
        let n1 = node_at(&artifact, "one", "code.Function", 1);
        let n2 = node_at(&artifact, "two", "code.Function", 2);
        let server = server_with_bands(vec![n1.clone(), n2.clone()]).await;

        let at_band1 = server
            .run_enrichment_ready(ready_params(&artifact, "snapshot:1000000"))
            .await
            .expect("ready at band 1");
        let ids1: std::collections::HashSet<String> = at_band1
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        assert_eq!(
            ids1,
            std::collections::HashSet::from([n1.core.id.to_string()]),
            "band-1 pin offers only the band-1 node"
        );

        let at_head = server
            .run_enrichment_ready(ready_params(&artifact, "@LATEST"))
            .await
            .expect("ready at head");
        let ids_head: std::collections::HashSet<String> = at_head
            .units
            .iter()
            .flat_map(|u| u.node_ids.clone())
            .collect();
        assert_eq!(
            ids_head,
            std::collections::HashSet::from([n1.core.id.to_string(), n2.core.id.to_string()]),
            "HEAD offers both bands"
        );
    }

    /// branch-A-cannot-see-B (ready): a main-bound frontier never contains a
    /// dev-branch node.
    #[tokio::test]
    async fn ready_branch_a_cannot_see_branch_b() {
        let main = artifact();
        let dev = ArtifactRef::new("github.com/hylla-io/mcp-enrich-fixture", "dev").unwrap();
        let on_main = node(&main, "m", "code.Function");
        let on_dev = node(&dev, "d", "code.Function");
        let server = server_with_bands(vec![on_main.clone(), on_dev.clone()]).await;

        let out = server
            .run_enrichment_ready(ready_params(&main, "@LATEST"))
            .await
            .expect("ready main");
        let ids: Vec<String> = out.units.iter().flat_map(|u| u.node_ids.clone()).collect();
        assert_eq!(ids, vec![on_main.core.id.to_string()]);
    }

    /// working-row-never-surfaces (ready): an `advance_working` edit never adds
    /// a phantom unit — the frontier holds exactly the one committed node.
    #[tokio::test]
    async fn ready_working_row_never_surfaces() {
        use hylla_model::HashHex;
        use hylla_storage::WorkingAdvance;
        use hylla_test_support::fixtures::make_located_node;

        const REGION_HEX: &str = "ef46db3751d8e999";
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");

        let seed = make_located_node(
            &artifact,
            "wip.rs",
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        let seed_id = seed.core.id.clone();
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![seed],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed");
        let wip = make_located_node(&artifact, "wip.rs", 0, REGION_HEX);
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
            .run_enrichment_ready(ready_params(&artifact, "@LATEST"))
            .await
            .expect("ready");
        let ids: Vec<String> = out.units.iter().flat_map(|u| u.node_ids.clone()).collect();
        assert_eq!(
            ids,
            vec![seed_id.to_string()],
            "the working-band edit never adds a phantom ready unit"
        );
    }

    /// partial-authority = authority-missing pre-storage (ready): an empty
    /// `version_pin` fails loud before any storage touch.
    #[tokio::test]
    async fn ready_partial_authority_is_authority_missing_pre_storage() {
        let artifact = artifact();
        let child = node(&artifact, "child", "code.Function");
        let server = server_with(vec![child], Vec::new(), Scope::Artifact(artifact.clone())).await;

        let err = server
            .run_enrichment_ready(ready_params(&artifact, ""))
            .await
            .expect_err("empty version_pin is authority-missing");
        assert!(matches!(
            err,
            EnrichToolError::Authority(super::super::search::ToolError::Scope(
                crate::McpError::AuthorityMissing { .. }
            ))
        ));
    }
}
