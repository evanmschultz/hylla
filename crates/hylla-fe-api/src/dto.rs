//! Typed wire shapes for [`crate::api::FeApi`].
//!
//! Per `docs/MVP_BUILD_PLAN.md` U7.1, the FE contract is a set of typed
//! DTOs, not a stringly JSON blob. Where `hylla-model`/`hylla-search`
//! already carry a real domain shape with `Serialize`/`Deserialize` (`Node`,
//! `Edge`, `SearchQuery`, `SearchHit`, `Page<T>`,
//! `hylla_search::analytics::{GraphStats, Community}`), this module reuses
//! that type directly rather than inventing a parallel look-alike DTO — the
//! rule this workspace holds every crate to. What's defined here is only
//! the FE-specific COMPOSITE shapes those crates have no reason to know
//! about: an artifact-picker summary, a graph-view request/response
//! envelope (decl-level filtering + folding + concept-community info), a
//! node-detail envelope, and the ingest run bookkeeping shapes.

use camino::Utf8PathBuf;
use hylla_model::{ArtifactRef, Edge, ModelError, Node, NodeId, Scope};
use hylla_search::analytics::Community;
use hylla_storage::{ArtifactMeta, StorageError};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Every way an [`crate::api::FeApi`] call can fail.
///
/// A thin typed wrapper over the two failure sources this crate's methods
/// actually hit (`hylla_storage`/`hylla_search`) plus the FE-facing lookup
/// failures this crate itself introduces — never string-matched by callers,
/// per the workspace error policy.
#[derive(Debug, Error)]
pub enum FeError {
    /// A storage-port call failed; branch on the wrapped variant.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// A `hylla-search` projection call failed.
    #[error(transparent)]
    Search(#[from] hylla_search::SearchError),
    /// An `ArtifactRef`/other domain-value construction failed on FE input.
    #[error(transparent)]
    InvalidInput(#[from] ModelError),
    /// `ingest_status` was asked for a run id this process never started
    /// (or that has since been forgotten) — never a fabricated `Queued`.
    #[error("no ingest run with id {0}")]
    IngestRunNotFound(String),
}

/// One row of [`crate::api::FeApi::list_artifacts`]: an artifact's identity
/// plus the storage-tracked bookkeeping about it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactSummary {
    /// The artifact's identity-triple key.
    pub artifact: ArtifactRef,
    /// What storage knows about it (display name, latest ingested version).
    pub meta: ArtifactMeta,
}

/// Structural kinds excluded from the DEFAULT decl-level [`GraphView`] when
/// a caller passes no explicit `kinds` allow-list: `registry.SlotAnchor` is
/// pure rename-tracking bookkeeping (SPEC §6.9) and `code.ImportTarget` is a
/// synthetic placeholder for an unresolved import target — neither is a
/// declaration a human/agent viewing the graph wants to see by default (see
/// `hylla-ingest/src/builder/code.rs` for where both kinds are minted).
pub const DECL_LEVEL_EXCLUDED_KINDS: &[&str] = &["registry.SlotAnchor", "code.ImportTarget"];

/// Returns whether `kind` should appear in a [`GraphView`] under `allow`
/// (the caller's explicit kind filter).
///
/// An empty `allow` list means "decl-level default": everything except
/// [`DECL_LEVEL_EXCLUDED_KINDS`]. A non-empty `allow` list is an exact
/// allow-list — `kind` must be one of the named kinds. Matches the
/// "empty filter = permissive" convention `hylla_model::NodeQuery::kinds`
/// itself already documents.
pub fn passes_decl_level_filter(kind: &str, allow: &[String]) -> bool {
    if allow.is_empty() {
        !DECL_LEVEL_EXCLUDED_KINDS.contains(&kind)
    } else {
        allow.iter().any(|k| k == kind)
    }
}

/// A [`crate::api::FeApi::graph_view`] request.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct GraphViewQuery {
    /// The scope to view (one artifact, or the corpus).
    pub scope: Scope,
    /// Explicit kind allow-list, or empty for the decl-level default (see
    /// [`passes_decl_level_filter`]).
    #[serde(default)]
    pub kinds: Vec<String>,
    /// Whether to populate [`GraphView::communities`] (SPEC §1.1.18 concept
    /// groups) — left off by default since it drains a second full scan.
    #[serde(default)]
    pub include_communities: bool,
}

/// One [`GraphView`] node, with the folding affordance the FE graph view
/// needs (SPEC "graph view fixes ... block folding"): whether this node has
/// any `contains` children IN THE RETURNED edge set, so the FE can render a
/// fold/expand affordance without a second round trip.
#[derive(Debug, Clone, Serialize)]
pub struct GraphNode {
    /// The node itself — every `hylla_model::Node` field, flattened.
    #[serde(flatten)]
    pub node: Node,
    /// True if some returned edge is a `contains` edge originating at this
    /// node (i.e. it has at least one containment child in this view).
    pub has_children: bool,
}

/// A [`crate::api::FeApi::graph_view`] result.
///
/// `node_total`/`edge_total` are the TRUE counts of what this call's
/// underlying scan found (both `nodes`/`edges` storage reads are
/// cursor-drained to completion, never a bounded page) — `truncated` stays
/// `false` unconditionally because this method never bounds its own read,
/// closing the exact "`GraphForArtifact` silently truncates AND lies about
/// totals" gap the v1 postmortem calls out (SPEC §1.1.22 NO SILENT CAPS).
#[derive(Debug, Clone, Serialize)]
pub struct GraphView {
    /// Every node passing the kind filter.
    pub nodes: Vec<GraphNode>,
    /// Every edge in `scope`.
    pub edges: Vec<Edge>,
    /// `nodes.len()` — named explicitly (rather than left implicit) so a
    /// caller has one field to compare against `nodes.len()` as a
    /// self-consistency check.
    pub node_total: u64,
    /// `edges.len()`, same rationale as `node_total`.
    pub edge_total: u64,
    /// Always `false` — see the struct doc.
    pub truncated: bool,
    /// Populated only when the request set `include_communities: true`.
    pub communities: Vec<Community>,
}

/// A [`crate::api::FeApi::node_detail`] result: one node plus its full
/// incoming/outgoing edge set (both drained to completion, no silent cap).
#[derive(Debug, Clone, Serialize)]
pub struct NodeDetail {
    /// The requested node.
    pub node: Node,
    /// Every edge with `to == node.core.id`.
    pub incoming: Vec<Edge>,
    /// Every edge with `from == node.core.id`.
    pub outgoing: Vec<Edge>,
}

/// A [`crate::api::FeApi::ingest_start`] request.
#[derive(Debug, Clone, Deserialize)]
pub struct IngestRequest {
    /// Filesystem path to the repo root to walk (see
    /// `crate::api::run_code_ingest`'s doc for the code-only-route
    /// limitation this covers).
    pub repo: Utf8PathBuf,
    /// The artifact identity to ingest this repo state under.
    pub artifact: ArtifactRef,
    /// The version to ingest at (must be forward of the artifact's current
    /// `latest_version`, if any — same forward-only guard
    /// `hylla_ingest::IngestPipeline::ingest` enforces).
    pub version: i64,
}

/// A stable handle to one [`crate::api::FeApi::ingest_start`] run, used to
/// poll/stream [`IngestStatus`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct IngestRunId(pub String);

impl std::fmt::Display for IngestRunId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Counts from one completed ingest run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IngestSummary {
    /// Every file the walk surfaced (before route/skip filtering).
    pub files_walked: u64,
    /// Files successfully parsed and built into graph content.
    pub files_ingested: u64,
    /// Files skipped (non-byte-addressable doc route, or a per-file parse
    /// failure) — never silently dropped, always counted here.
    pub files_skipped: u64,
    /// Nodes written by the batch `apply`.
    pub nodes_written: u64,
    /// Edges written by the batch `apply`.
    pub edges_written: u64,
    /// Version windows closed by the batch `apply` (re-ingest churn).
    pub windows_closed: u64,
}

/// The current state of one ingest run — the shape
/// `crate::api::FeApi::ingest_status` returns and the devserver's SSE
/// endpoint streams until it reaches a terminal (`Completed`/`Failed`)
/// state.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum IngestStatus {
    /// Accepted, not yet running.
    Queued,
    /// Walking/parsing/building is in progress.
    Running,
    /// Finished successfully.
    Completed(IngestSummary),
    /// Finished with an error; the message is this run's terminal
    /// [`FeError`]'s `Display` text (never a swallowed failure — a failed
    /// run is always visible via this variant, not a silently-stuck
    /// `Running`).
    Failed(String),
}

/// Enrichment (bottom-up summary) coverage for one artifact.
///
/// A simplified projection: `total_nodes`/`summarized_nodes` count every
/// node in the artifact's scope and how many carry
/// `hylla_model::Node::enrichment.is_some()`, rather than first narrowing to
/// only the nodes `hylla_enrich`'s eligibility policy would classify as
/// summary targets — the FE coverage view wants "how much of this graph is
/// summarized" at a glance, not the eligibility-policy-filtered subset a
/// deeper enrichment-ops view would need.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct EnrichmentCoverage {
    /// Every node in the artifact's scope.
    pub total_nodes: u64,
    /// Nodes with `enrichment.is_some()`.
    pub summarized_nodes: u64,
    /// `summarized_nodes / total_nodes`, or `0.0` for an empty scope
    /// (never a division-by-zero panic).
    pub coverage_ratio: f32,
}

/// Parses a raw FE-supplied string into a [`NodeId`].
///
/// `NodeId` is a single-field tuple struct, so serde treats it as a
/// "newtype" and deserializes transparently from the inner `SmolStr`'s own
/// representation (a JSON string) — this is the one supported construction
/// path for FE input, since `hylla_model` deliberately exposes no public
/// `NodeId::new` (production code always composes ids via
/// `NodeIdBuilder`, never parses a caller-supplied string as a peer
/// construction route).
///
/// # Errors
/// Never actually fails for a plain string input — `serde_json`'s
/// `Value::String -> NodeId` newtype path has no fallible step — but keeps
/// a `Result` so a future non-string-shaped id representation cannot become
/// a silent panic.
pub fn parse_node_id(raw: &str) -> Result<NodeId, serde_json::Error> {
    serde_json::from_value(serde_json::Value::String(raw.to_owned()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn empty_kind_filter_excludes_decl_level_bookkeeping_kinds() {
        assert!(!passes_decl_level_filter("registry.SlotAnchor", &[]));
        assert!(!passes_decl_level_filter("code.ImportTarget", &[]));
        assert!(passes_decl_level_filter("code.Function", &[]));
    }

    #[test]
    fn explicit_kind_filter_is_an_exact_allow_list() {
        let allow = vec!["code.Function".to_string()];
        assert!(passes_decl_level_filter("code.Function", &allow));
        assert!(!passes_decl_level_filter("code.File", &allow));
        // Even a normally-excluded bookkeeping kind is allowed if the
        // caller explicitly asked for it.
        assert!(!passes_decl_level_filter("registry.SlotAnchor", &allow));
    }

    #[test]
    fn parse_node_id_round_trips_a_plain_string() {
        let id = parse_node_id("github.com/me/foo@main/lib.rs").expect("parses");
        assert_eq!(id.as_str(), "github.com/me/foo@main/lib.rs");
    }

    #[test]
    fn ingest_run_id_displays_its_raw_string() {
        let id = IngestRunId("ingest-1".to_string());
        assert_eq!(id.to_string(), "ingest-1");
    }
}
