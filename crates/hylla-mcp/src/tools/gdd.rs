//! `hylla_graph_edit` — the file-first, two-phase GDD edit-leg entrypoint
//! (SPEC §6.7.5/§6.7.6, CLAUDE.md "GDD edit leg ships IN SLICE ONE").
//!
//! This module is a thin wire-shape translation over the server-owned
//! `hylla_gdd::coordinator::Coordinator` (G2): every leg drives the ONE
//! long-lived, durable-WAL `Coordinator` living on [`crate::HyllaServer`],
//! reached via `self.gdd()`. For the `edit_region` leg it resolves the
//! caller's `node_id` to its current `Locator` (a single fresh
//! [`hylla_gdd::resolve::InMemoryLocatorResolver`] entry, since this tool
//! already knows exactly which node it is editing), drives prepare/commit
//! through the shared coordinator, then folds the returned `EditResult` back
//! into the graph as a working-band op set via
//! `hylla_gdd::reingest::reingest_intersection_working_set`, landed through one
//! atomic `advance_working_set` (DL-5/DL-9/DL-11 — mid-session in-place
//! advances + contained-child closes, no committed mint) so the graph reflects
//! the edit in the same call. Sharing one coordinator
//! is load-bearing: its `bage::session::Session` per-file lock map serializes
//! concurrent same-file edits (SPEC §6.7.6.1), which a fresh per-call session
//! could not.
//!
//! The three whole-file legs drive bage's self-contained file-lifecycle ops
//! through the same `Coordinator` seam and reflect each in the graph in the
//! same call: `create_file` mints one whole-file node (kind classified from
//! the path via bage's `Lang::for_path`); `delete_file` closes the version
//! window of every open node under the path (drift-gated — a stale
//! `expected_raw_hash` hard-rejects, touching neither disk nor graph);
//! `move_file` closes the source path's open nodes and mints a fresh
//! whole-file node at the destination (contained-node identity migration =
//! G10's rename composition). Sub-file structure of a created/moved file is a
//! separate structural-ingest concern (G3), not part of a bare whole-file leg.

use camino::{Utf8Path, Utf8PathBuf};
use futures::StreamExt as _;
use hylla_concept::handlers::corpus_concept_namespace;
use hylla_gdd::reingest::reingest_intersection_working_set;
use hylla_gdd::resolve::InMemoryLocatorResolver;
use hylla_gdd::{CoordinatorError, EditResult, Lang, ReingestError};
use hylla_model::{
    ArtifactRef, ConfidenceTier, Edge, EdgeError, EdgeFamily, EdgeQuery, HashHex, Locator, Node,
    NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotWindow, Validate,
};
use hylla_settings::{TrustBinding, TrustDecision};
use hylla_storage::{
    StorageError, WorkingAdvance, WorkingAdvanceConflict, WorkingClose, WorkingEdgeClose,
    WorkingEdgeConflict, WorkingEdgeOpen, WorkingOpen, WorkingSetOp, edge_content_fingerprint,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
use crate::authority::ShadowSessionIdentity;
use crate::authority_gate::enforce_write_authority;
use crate::error::McpError;

// S5 — the gated-write INVENTORY LOCK is now DERIVED from exhaustive no-wildcard
// enums, NOT a hand-maintained string array: every GDD WRITE leg MUST route
// through [`HyllaServer::enforce_write_binding`] BEFORE any trust/scope/disk/graph
// gate (D4b), and a leg added WITHOUT wiring the gate would let a lagom-BOUND
// spawn write OUTSIDE its pinned `(artifact, branch)` (the silent-authority-bypass
// class). The old `[&str; 8]` could be side-stepped by adding a 9th leg and
// simply not appending its string, leaving the matrix green. The two tag enums
// below + their no-wildcard bridges make that a COMPILE error instead.
//
// - FILE legs: [`GraphEditLeg::tag`] maps each data-bearing variant to a
//   [`GraphEditLegTag`] via a NO-WILDCARD match — a new [`GraphEditLeg`] variant
//   fails to compile until tagged, and the tag then rides
//   [`GraphEditLegTag::ALL`] through the matrix.
// - MODE-2 graph-only legs are separate `#[tool]` fns (no shared data enum), so
//   [`GraphMetaLegTag`] enumerates them as the single source the matrix iterates
//   and `drive_leg` dispatches over with a no-wildcard match — a new mode-2 tool
//   without a tag variant fails `drive_leg` to compile.
// These are a TEST-facing contract (consumed only by the matrix), hence
// `#[cfg(test)]` — no contrived prod reference forced.

/// Fieldless mirror of [`GraphEditLeg`]'s FILE-leg variants — the exhaustive
/// source the gated-write matrix derives the file half of its leg set from (S5).
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum GraphEditLegTag {
    /// `edit_region`.
    EditRegion,
    /// `create_file`.
    CreateFile,
    /// `delete_file`.
    DeleteFile,
    /// `move_file`.
    MoveFile,
}

#[cfg(test)]
impl GraphEditLegTag {
    /// Every file-leg tag — the matrix iterates this (a new variant lands here).
    pub(crate) const ALL: [Self; 4] = [
        Self::EditRegion,
        Self::CreateFile,
        Self::DeleteFile,
        Self::MoveFile,
    ];

    /// The wire `leg` discriminant string.
    pub(crate) const fn wire_tag(self) -> &'static str {
        match self {
            Self::EditRegion => "edit_region",
            Self::CreateFile => "create_file",
            Self::DeleteFile => "delete_file",
            Self::MoveFile => "move_file",
        }
    }
}

/// The 4 MODE-2 graph-only write legs (`add_node`/`add_edge`/`remove_edge`/
/// `update_metadata`) — separate `#[tool]` fns with no shared data enum, so
/// enumerated HERE as the single exhaustive source the matrix drives and
/// `drive_leg` dispatches over with a no-wildcard match (S5, mode-2 half).
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum GraphMetaLegTag {
    /// `add_node`.
    AddNode,
    /// `add_edge`.
    AddEdge,
    /// `remove_edge`.
    RemoveEdge,
    /// `update_metadata`.
    UpdateMetadata,
}

#[cfg(test)]
impl GraphMetaLegTag {
    /// Every mode-2 tag — the matrix iterates this (a new variant lands here).
    pub(crate) const ALL: [Self; 4] = [
        Self::AddNode,
        Self::AddEdge,
        Self::RemoveEdge,
        Self::UpdateMetadata,
    ];

    /// The wire `leg` discriminant string.
    pub(crate) const fn wire_tag(self) -> &'static str {
        match self {
            Self::AddNode => "add_node",
            Self::AddEdge => "add_edge",
            Self::RemoveEdge => "remove_edge",
            Self::UpdateMetadata => "update_metadata",
        }
    }
}

/// One gated GDD write leg — the union the matrix iterates and `drive_leg`
/// dispatches over. A no-wildcard match on either tag enum compile-forces a new
/// leg into the authority-gate matrix (S5).
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum GddWriteLeg {
    /// A file-lifecycle leg (`GraphEditLeg` variant).
    File(GraphEditLegTag),
    /// A mode-2 graph-only leg.
    Meta(GraphMetaLegTag),
}

#[cfg(test)]
impl GddWriteLeg {
    /// Every gated write leg — file legs then mode-2 legs, both enum-derived.
    pub(crate) fn all() -> impl Iterator<Item = GddWriteLeg> {
        GraphEditLegTag::ALL
            .into_iter()
            .map(GddWriteLeg::File)
            .chain(GraphMetaLegTag::ALL.into_iter().map(GddWriteLeg::Meta))
    }

    /// The wire `leg` discriminant string (for assertion messages).
    pub(crate) const fn wire_tag(self) -> &'static str {
        match self {
            Self::File(f) => f.wire_tag(),
            Self::Meta(m) => m.wire_tag(),
        }
    }
}

/// The DECISION [`HyllaServer::trust_gate`] returns (S1): the trust check +
/// binding-match run EARLY (before a leg's reads/validation, so a `Denied`/
/// `Unknown`/mismatched-artifact leg is rejected up front), but the first-write
/// CAS is DEFERRED to [`HyllaServer::reserve`], called immediately BEFORE the
/// leg's first write. Deferring the CAS to just-before-write is load-bearing: a
/// leg that fails on a READ/validation between the gate and the write (an absent
/// endpoint, a drift-gate reject, a scope deny) never took a reserve, so it never
/// leaves a stale pin — only a genuine WRITE failure holds one (released).
#[derive(Debug)]
pub(crate) enum TofuPlan {
    /// Nothing to reserve — already bound to this artifact, or the exempt corpus
    /// sentinel. [`HyllaServer::reserve`] is a no-op.
    NoBind,
    /// A TRUSTED-but-UNBOUND root: [`HyllaServer::reserve`] CAS-binds it
    /// first-write-wins just before the write.
    Reservable(Utf8PathBuf),
}

/// The outcome of a first-write TOFU RESERVE (F3/DL-82 + S1 reserve-before-write):
/// [`HyllaServer::reserve`] CAS-binds the trusted ROOT to the leg's artifact
/// immediately BEFORE its first disk/graph write, so a LOSING artifact is rejected
/// pre-mutation (the S1 committed-loser-mutation fix — never bind post-write).
/// Threaded to the leg's write path:
/// - [`TofuReservation::Held`] = THIS call won the fresh CAS reserve; on a FAILED
///   write the leg conditionally RELEASES it ([`HyllaServer::release_reservation`])
///   so no stale self-pin lingers (residue bounded to a crash between reserve and
///   release);
/// - [`TofuReservation::Nothing`] = no reserve to undo (already bound to this
///   artifact, the exempt corpus sentinel, or a lost race the winner idempotently
///   pinned to us).
#[derive(Debug)]
pub(crate) enum TofuReservation {
    /// No reserve was taken — nothing to release.
    Nothing,
    /// A fresh first-write CAS reserve was won on this root; release on failure.
    Held(Utf8PathBuf),
}

/// Every `hylla_graph_edit` failure mode.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GddToolError {
    /// A direct `hylla-storage` call (node lookup or the reingest write)
    /// failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    /// A `hylla-model` invariant rejected the request: `ArtifactRef::new` on
    /// an empty `artifact_id`/`branch`, or a non-forward
    /// [`hylla_model::SnapshotWindow::close`] when closing a whole-file leg's
    /// node windows.
    #[error(transparent)]
    Model(#[from] hylla_model::ModelError),
    /// The target node's `kind` is not writable under the caller's scope
    /// binding, OR the target repo path is not `Trusted` (DL-1/DL-10/DL-12) —
    /// both reuse [`McpError`]'s canonical typed shapes (`out-of-scope-write`,
    /// `trust_required`) rather than locally-duplicated variants, so their
    /// wire mapping stays single-sourced in `error.rs`.
    #[error(transparent)]
    Scope(#[from] McpError),
    /// The persisted trust lookup itself failed (settings.db driver error, or
    /// a canonicalized path that is somehow root/relative — both fail LOUD, an
    /// unverifiable trust answer is never coerced to `Trusted`).
    #[error(transparent)]
    Trust(#[from] hylla_settings::SettingsError),
    /// Canonicalizing a leg's target path (to close the symlink escape BEFORE
    /// the lexical trust check, DL-12) failed for a reason other than the leaf
    /// not yet existing (which the gate tolerates by anchoring on the existing
    /// parent). The path cannot be safely trust-checked, so the leg fails LOUD
    /// rather than proceeding against an unresolved path.
    #[error("cannot canonicalize target path {path:?} for the trust check: {source}")]
    TrustPath {
        /// The raw path that could not be canonicalized.
        path: String,
        /// The underlying IO failure.
        #[source]
        source: std::io::Error,
    },
    /// The target node has no [`hylla_model::Locator`] — it is not
    /// byte-addressable (e.g. a PDF page, SPEC §6.6), so there is no region
    /// a file-leg edit can anchor against.
    #[error("node `{0}` has no locator to edit (not byte-addressable)")]
    NotByteAddressable(String),
    /// `bage::session::Session` rejected the edit as a region_hash OCC
    /// conflict — the region's live content no longer matches what the
    /// locator anchored against.
    #[error("region_hash conflict for {path:?}: {reason}")]
    RegionConflict { path: String, reason: String },
    /// Any other `Coordinator`/`Session` failure (format/lint/parse/WAL/IO)
    /// the shared edit-session surfaced.
    #[error("gdd session error: {0}")]
    Session(String),
    /// Folding the landed `EditResult` back into the node's locator failed.
    #[error(transparent)]
    Reingest(#[from] ReingestError),
    /// DL-5/DL-11: the graph-leg WORKING-BAND compare-and-set rejected the
    /// intersection fold. Between the pre-edit graph read and the atomic
    /// [`hylla_storage::Storage::advance_working_set`], one of the edited file's
    /// open rows drifted its working snapshot / `region_hash`, was evicted, or
    /// broke the one-open-row invariant. Branched from the typed
    /// [`WorkingAdvanceConflict`] discriminant (never string-matched); the file
    /// edit already landed on disk, so the graph fold is refused LOUD rather
    /// than silently orphaning it — the caller re-resolves against current state
    /// and retries.
    #[error("graph-leg working-advance conflict on node {id}: {conflict}")]
    WorkingAdvance {
        /// The node whose open row failed the working-band compare-and-set.
        id: NodeId,
        /// The typed, branchable conflict discriminant.
        conflict: WorkingAdvanceConflict,
    },
    /// A `delete_file`/`move_file` `expected_raw_hash` no longer matched the
    /// live bytes — bage refused to discard/relocate content the caller did
    /// not see. Hard reject: neither disk nor graph is touched (SPEC §8.1).
    #[error("raw_hash drift for {path:?}: live bytes no longer match expected")]
    Drift { path: String },
    /// A `create_file` (or `move_file` destination) path already exists —
    /// bage never clobbers.
    #[error("target already exists: {path:?}")]
    Exists { path: String },
    /// A `delete_file`/`move_file` source path does not exist.
    #[error("target does not exist: {path:?}")]
    NotFound { path: String },
    /// F3: a whole-file leg encountered an OPEN node whose working band is
    /// AHEAD of the artifact's committed head band — a structurally impossible
    /// state (an open row can only live in the current committed band or a
    /// working sub-seq WITHIN it, never a band the artifact has not committed
    /// to). Fail LOUD naming the mismatch rather than the old
    /// `filter(band == head)` that SILENTLY dropped the row from the
    /// next-working seq computation and could mint a colliding snapshot.
    #[error("node {id} sits in working band {node_band}, ahead of artifact head band {head_band}")]
    BandAhead {
        /// The node whose band is ahead of head.
        id: NodeId,
        /// The offending node's committed band index.
        node_band: i64,
        /// The artifact's current committed head band.
        head_band: i64,
    },
    /// D3 mode-2 EDGE leg: the working-band compare-and-set rejected an
    /// `EdgeOpen`/`EdgeClose` fold — the edge identity drifted its working
    /// snapshot / `edge_content_fingerprint`, already had an open row an open
    /// refuses to clobber, OR (`remove_edge`) matched a COMMITTED open edge row
    /// (`CommittedClose`) the mint-only lifecycle cannot close this MVP phase.
    /// Branched from the typed [`WorkingEdgeConflict`] discriminant (never
    /// string-matched); the edge counterpart of [`Self::WorkingAdvance`]
    /// (edges anchor on `content_hash`, never a `region_hash`).
    #[error("graph-leg working-edge conflict on edge {from} -> {to} ({edge_family}): {conflict}")]
    WorkingEdge {
        /// Source endpoint of the edge identity that failed the CAS.
        from: NodeId,
        /// Target endpoint of the edge identity that failed the CAS.
        to: NodeId,
        /// Structural family of the edge identity.
        edge_family: EdgeFamily,
        /// Dependency verb of the edge identity (`None` off `DependsOn`).
        relation_kind: Option<String>,
        /// The typed, branchable conflict discriminant (`Box`ed to keep this
        /// error under the `result_large_err` budget, mirroring
        /// [`StorageError::WorkingEdgeAdvance`]).
        conflict: Box<WorkingEdgeConflict>,
    },
    /// A mode-2 `add_edge`/`remove_edge` named an `edge_family` token no
    /// [`EdgeFamily::from_token`] recognizes — a typed fail-loud reject rather
    /// than a silent default family.
    #[error("unknown edge_family token {token:?} (expected contains|depends_on|defines_value_of)")]
    UnknownEdgeFamily {
        /// The unrecognized wire token.
        token: String,
    },
    /// A mode-2 `add_edge` named a `confidence_tier` token no
    /// [`ConfidenceTier`] recognizes — typed fail-loud, never a silent bucket.
    #[error("unknown confidence_tier token {token:?} (expected EXTRACTED|INFERRED|AMBIGUOUS)")]
    UnknownConfidenceTier {
        /// The unrecognized wire token.
        token: String,
    },
    /// A mode-2 `add_edge` failed the family/relation_kind invariant
    /// ([`Edge::validate`]) — a `depends_on` with no verb, or a verb on a
    /// non-`depends_on` family.
    #[error(transparent)]
    Edge(#[from] EdgeError),
    /// A mode-2 `update_metadata` supplied neither `name` nor `content` — a
    /// no-op update is a caller bug, not a silent success.
    #[error("update_metadata requires at least one of name/content")]
    EmptyMetadataUpdate,
    /// A mode-2 leg passed `corpus: true` AND an `artifact_id`/`branch` — the
    /// two scope selectors conflict. Fail-loud (no silent precedence) per the
    /// DL-70 r5 shared resolution.
    #[error("corpus:true conflicts with an explicit artifact_id/branch")]
    CorpusScopeConflict,
    /// A mode-2 leg (`corpus: false`) omitted `artifact_id` or `branch` — an
    /// artifact-scoped leg requires both.
    #[error("artifact-scoped leg requires both artifact_id and branch")]
    MissingArtifactScope,
    /// D4c (AF22/sol MAJOR-3 fix): a GDD write named an `artifact_id` that does
    /// NOT match the artifact the (canonical, trusted) target root is BOUND to
    /// (TOFU or explicit `trust_bind`). Refused BEFORE any disk/graph mutation —
    /// a trusted `repo_path` no longer grants writing ANY artifact's rows, only
    /// the one that root is pinned to. Branch is deliberately OUT of the binding
    /// key (DL-82): the mismatch is on `artifact_id` alone. Names BOTH the bound
    /// and the requested artifact so the caller sees exactly which pin it
    /// violated. A trusted-but-UNBOUND root instead TOFU-records the requested
    /// artifact and proceeds (first-write-wins), never reaching this variant.
    #[error(
        "trust-binding-mismatch: trusted root {root:?} is bound to artifact {bound_artifact:?}, not the requested {requested_artifact:?}"
    )]
    TrustBindingMismatch {
        /// The canonical trusted root whose binding was violated.
        root: String,
        /// The `artifact_id` that root is pinned to.
        bound_artifact: String,
        /// The `artifact_id` the refused write named.
        requested_artifact: String,
    },
}

impl From<CoordinatorError> for GddToolError {
    /// Pulls the region_hash-conflict case out to its own variant (matching
    /// `hylla_gdd::CoordinatorError`'s own split) and flattens every other
    /// bage/session failure into [`GddToolError::Session`].
    fn from(err: CoordinatorError) -> Self {
        match err {
            CoordinatorError::RegionConflict { path, reason } => {
                GddToolError::RegionConflict { path, reason }
            }
            CoordinatorError::Drift { path } => GddToolError::Drift { path },
            CoordinatorError::Exists { path } => GddToolError::Exists { path },
            CoordinatorError::NotFound { path } => GddToolError::NotFound { path },
            other => GddToolError::Session(other.to_string()),
        }
    }
}

impl From<GddToolError> for rmcp::ErrorData {
    fn from(err: GddToolError) -> Self {
        match err {
            // Delegate to McpError's own mapping so `out-of-scope-write`
            // keeps its canonical JSON-RPC shape/tag everywhere in this
            // crate, not just here.
            GddToolError::Scope(e) => e.into(),
            // D4c: a caller-fault authority violation (wrong artifact for a
            // trusted root) → `invalid_params` with a stable machine tag, NOT
            // `internal_error` — mirrors the `trust_required` contract so a
            // bound client branches on the tag, never the message.
            e @ GddToolError::TrustBindingMismatch { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "trust_binding_mismatch" })),
            ),
            other => rmcp::ErrorData::internal_error(other.to_string(), None),
        }
    }
}

/// The file-leg operation `hylla_graph_edit` performs, tagged by `leg` on
/// the wire (`#[serde(tag = "leg")]`) so a client selects exactly one shape
/// per call.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "leg", rename_all = "snake_case")]
pub enum GraphEditLeg {
    /// Region-anchored edit of an existing byte-addressable node, driven
    /// through `Coordinator::apply_edit` (region_hash OCC, file-first
    /// two-phase prepare/commit).
    EditRegion {
        /// The node whose current locator anchors the edit.
        node_id: String,
        /// The replacement text for that node's span.
        new_text: String,
    },
    /// Whole-file create: lands a new file through the Coordinator and mints
    /// one whole-file graph node for it.
    CreateFile {
        /// The path to create.
        path: String,
        /// The full content of the new file.
        content: String,
    },
    /// Whole-file delete: drift-gated unlink; closes the version window of
    /// every open node under `path`.
    DeleteFile {
        /// The path to delete.
        path: String,
        /// The raw_hash the live bytes must still match.
        expected_raw_hash: String,
    },
    /// Whole-file move: drift-gated relocate; closes the source path's open
    /// nodes and mints a whole-file node at the destination.
    MoveFile {
        /// The source path.
        from: String,
        /// The destination path.
        to: String,
        /// The raw_hash the live source bytes must still match.
        expected_raw_hash: String,
    },
}

#[cfg(test)]
impl GraphEditLeg {
    /// The fieldless [`GraphEditLegTag`] of this leg — a NO-WILDCARD bridge (S5):
    /// a new [`GraphEditLeg`] variant fails to compile until it is tagged here, so
    /// it cannot be added without landing in [`GraphEditLegTag::ALL`] the
    /// authority-gate matrix drives.
    pub(crate) fn tag(&self) -> GraphEditLegTag {
        match self {
            GraphEditLeg::EditRegion { .. } => GraphEditLegTag::EditRegion,
            GraphEditLeg::CreateFile { .. } => GraphEditLegTag::CreateFile,
            GraphEditLeg::DeleteFile { .. } => GraphEditLegTag::DeleteFile,
            GraphEditLeg::MoveFile { .. } => GraphEditLegTag::MoveFile,
        }
    }
}

/// Wire params for `hylla_graph_edit`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditParams {
    /// The artifact the edit targets.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// Which leg to run and its operands.
    #[serde(flatten)]
    pub leg: GraphEditLeg,
}

/// `hylla_graph_edit` output for a landed edit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphEditOutput {
    /// The node that was edited.
    pub node_id: String,
    /// The file path the edit landed in.
    pub path: String,
    /// Inclusive starting byte offset of the changed range.
    pub changed_start: u64,
    /// Exclusive ending byte offset of the changed range.
    pub changed_end: u64,
    /// The region_hash of the post-edit region bytes.
    pub new_region_hash: String,
}

/// Provenance string every mode-2 agent-minted edge carries: agent-curated, NOT
/// `human-curated` (which is the confidence-`1.0` ceiling), so a downstream
/// rerank/filter can tell a graph-edit mint from a structural extraction.
const MODE2_EDGE_PROVENANCE: &str = "mcp.graph_edit@0";

/// Shared scope selector for the four mode-2 legs (DL-70 r5). `corpus == true`
/// rides the U2 corpus SENTINEL [`ArtifactRef`] (`artifact_id`/`branch` MUST be
/// absent — a supplied one is a LOUD [`GddToolError::CorpusScopeConflict`], never
/// silent precedence); otherwise BOTH `artifact_id` and `branch` are required.
/// ALWAYS returns [`Scope::Artifact`] — a literal [`Scope::Corpus`] never reaches
/// the working band (advance.rs `require_artifact_scope`), so corpus metadata is
/// addressed through the sentinel artifact, single-sourced via
/// [`corpus_concept_namespace`].
fn resolve_meta_scope(
    corpus: bool,
    artifact_id: Option<&str>,
    branch: Option<&str>,
) -> Result<(ArtifactRef, Scope), GddToolError> {
    let artifact = if corpus {
        if artifact_id.is_some() || branch.is_some() {
            return Err(GddToolError::CorpusScopeConflict);
        }
        corpus_concept_namespace()
    } else {
        let id = artifact_id.ok_or(GddToolError::MissingArtifactScope)?;
        let br = branch.ok_or(GddToolError::MissingArtifactScope)?;
        ArtifactRef::new(id, br)?
    };
    let scope = Scope::Artifact(artifact.clone());
    Ok((artifact, scope))
}

/// Parses a mode-2 `confidence_tier` wire token, defaulting `None` to
/// [`ConfidenceTier::Inferred`] (an agent-minted edge is a heuristic judgment,
/// not a tree-sitter extraction). An unknown token fails LOUD.
fn parse_confidence_tier(token: Option<&str>) -> Result<ConfidenceTier, GddToolError> {
    match token {
        None => Ok(ConfidenceTier::Inferred),
        Some("EXTRACTED") => Ok(ConfidenceTier::Extracted),
        Some("INFERRED") => Ok(ConfidenceTier::Inferred),
        Some("AMBIGUOUS") => Ok(ConfidenceTier::Ambiguous),
        Some(other) => Err(GddToolError::UnknownConfidenceTier {
            token: other.to_string(),
        }),
    }
}

/// Wire params for `hylla_graph_edit_add_node` (mode-2 graph-only node mint).
/// `repo_path` is a REQUIRED trust anchor on every mode-2 leg (§0/DL-1): a
/// path-less mode-2 mint still gates on an explicit trusted repo, keeping the
/// path-keyed trust store fail-closed and branch-free.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditAddNodeParams {
    /// The trusted repo this metadata edit belongs to (trust anchor).
    pub repo_path: String,
    /// Ride the corpus sentinel scope instead of an artifact (DL-70 r5).
    #[serde(default)]
    pub corpus: bool,
    /// The target artifact id (required unless `corpus`).
    pub artifact_id: Option<String>,
    /// The target branch (required unless `corpus`).
    pub branch: Option<String>,
    /// The node-id segment under the resolved artifact.
    pub segment: String,
    /// The node's structural kind (scope-gated).
    pub kind: String,
    /// The node's display name.
    pub name: String,
    /// Optional raw content for the graph-only node.
    pub content: Option<String>,
}

/// Wire params for `hylla_graph_edit_add_edge` (mode-2 graph-only edge mint).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditAddEdgeParams {
    /// The trusted repo this metadata edit belongs to (trust anchor).
    pub repo_path: String,
    /// Ride the corpus sentinel scope instead of an artifact (DL-70 r5).
    #[serde(default)]
    pub corpus: bool,
    /// The target artifact id (required unless `corpus`).
    pub artifact_id: Option<String>,
    /// The target branch (required unless `corpus`).
    pub branch: Option<String>,
    /// Source endpoint node id (must exist).
    pub from: String,
    /// Target endpoint node id (must exist).
    pub to: String,
    /// Structural family token (`contains`/`depends_on`/`defines_value_of`).
    pub edge_family: String,
    /// Dependency verb — required iff `edge_family == depends_on`.
    pub relation_kind: Option<String>,
    /// Confidence in `[0.0, 1.0]`.
    pub confidence: f32,
    /// Trust bucket token (`EXTRACTED`/`INFERRED`/`AMBIGUOUS`); default
    /// `INFERRED`.
    pub confidence_tier: Option<String>,
}

/// Wire params for `hylla_graph_edit_remove_edge` (mode-2 working-edge close).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditRemoveEdgeParams {
    /// The trusted repo this metadata edit belongs to (trust anchor).
    pub repo_path: String,
    /// Ride the corpus sentinel scope instead of an artifact (DL-70 r5).
    #[serde(default)]
    pub corpus: bool,
    /// The target artifact id (required unless `corpus`).
    pub artifact_id: Option<String>,
    /// The target branch (required unless `corpus`).
    pub branch: Option<String>,
    /// Source endpoint node id.
    pub from: String,
    /// Target endpoint node id.
    pub to: String,
    /// Structural family token of the edge to close.
    pub edge_family: String,
    /// Dependency verb refining the identity (`None` off `depends_on`).
    pub relation_kind: Option<String>,
}

/// Wire params for `hylla_graph_edit_update_metadata` (mode-2 in-place advance).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditUpdateMetadataParams {
    /// The trusted repo this metadata edit belongs to (trust anchor).
    pub repo_path: String,
    /// Ride the corpus sentinel scope instead of an artifact (DL-70 r5).
    #[serde(default)]
    pub corpus: bool,
    /// The target artifact id (required unless `corpus`).
    pub artifact_id: Option<String>,
    /// The target branch (required unless `corpus`).
    pub branch: Option<String>,
    /// The node id to update.
    pub node_id: String,
    /// New display name (at least one of name/content required).
    pub name: Option<String>,
    /// New content (at least one of name/content required).
    pub content: Option<String>,
}

/// `hylla_graph_edit_add_node`/`_update_metadata` output — a path-less mode-2
/// node op (never [`GraphEditOutput`], which is file-centric).
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphEditMetaOutput {
    /// The minted/updated node id.
    pub node_id: String,
    /// The packed working snapshot the op landed at.
    pub snapshot: i64,
}

/// `hylla_graph_edit_add_edge`/`_remove_edge` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphEditEdgeOutput {
    /// Source endpoint node id.
    pub from: String,
    /// Target endpoint node id.
    pub to: String,
    /// Structural family token.
    pub edge_family: String,
    /// Dependency verb (`None` off `depends_on`).
    pub relation_kind: Option<String>,
    /// The packed working snapshot the op landed/closed at.
    pub snapshot: i64,
}

#[tool_router(router = gdd_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Runs one file-leg GDD edit op (SPEC §6.7.5/§6.7.6).
    #[tool(
        name = "hylla_graph_edit",
        description = "File-first GDD edit leg: edit_region lands a region-anchored edit; create_file/delete_file/move_file drive bage's whole-file lifecycle ops. Every leg reflects its change in the graph in the same call."
    )]
    async fn hylla_graph_edit_tool(
        &self,
        Parameters(params): Parameters<GraphEditParams>,
    ) -> Result<Json<GraphEditOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_edit")?;
        self.run_graph_edit(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Mode-2 graph-only node mint: opens a working-band node with NO file leg
    /// (shadow metadata), so it is VISIBLE at HEAD yet uncommitted until
    /// `hylla_gdd_commit` (SPEC §1.1.3, DL-9). `locator` is always absent.
    #[tool(
        name = "hylla_graph_edit_add_node",
        description = "Mode-2 metadata: mints a working-band node (graph-only, no file leg). locator is always absent; opens at working(head_band, seq), uncommitted until hylla_gdd_commit."
    )]
    async fn hylla_graph_edit_add_node_tool(
        &self,
        Parameters(params): Parameters<GraphEditAddNodeParams>,
    ) -> Result<Json<GraphEditMetaOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_edit_add_node")?;
        self.run_add_node(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Mode-2 graph-only edge mint: opens a working-band edge between two
    /// EXISTING nodes (endpoints fail-loud if absent), MINT-ONLY (D3s-1a) —
    /// uncommitted until `hylla_gdd_commit`.
    #[tool(
        name = "hylla_graph_edit_add_edge",
        description = "Mode-2 metadata: mints a working-band edge between two existing nodes (graph-only). Endpoints must exist. Opens at working(head_band, seq), uncommitted until hylla_gdd_commit."
    )]
    async fn hylla_graph_edit_add_edge_tool(
        &self,
        Parameters(params): Parameters<GraphEditAddEdgeParams>,
    ) -> Result<Json<GraphEditEdgeOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_edit_add_edge")?;
        self.run_add_edge(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Mode-2 graph-only edge removal: closes a working edge row staged THIS
    /// session. Committed-edge removal is out of scope this MVP phase (mint-only
    /// lifecycle) — it lands with promote/reconcile and hard-rejects here.
    #[tool(
        name = "hylla_graph_edit_remove_edge",
        description = "Mode-2 metadata: closes an edge staged this session (working-band). Committed-edge removal is not supported this phase (mint-only lifecycle); it lands with promote/reconcile."
    )]
    async fn hylla_graph_edit_remove_edge_tool(
        &self,
        Parameters(params): Parameters<GraphEditRemoveEdgeParams>,
    ) -> Result<Json<GraphEditEdgeOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_edit_remove_edge")?;
        self.run_remove_edge(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Mode-2 graph-only metadata update: in-place working-band advance of an
    /// existing node's `name`/`content` under a content-hash CAS (no new
    /// history row, DL-5(c)).
    #[tool(
        name = "hylla_graph_edit_update_metadata",
        description = "Mode-2 metadata: in-place update of a node's name/content (working-band advance, content-hash CAS). At least one of name/content required."
    )]
    async fn hylla_graph_edit_update_metadata_tool(
        &self,
        Parameters(params): Parameters<GraphEditUpdateMetadataParams>,
    ) -> Result<Json<GraphEditMetaOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_graph_edit_update_metadata")?;
        self.run_update_metadata(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    /// D4b: enforces this spawn's per-lagom AUTHORITY binding on a GDD write
    /// leg BEFORE its trust/scope/CAS gates and BEFORE any disk or graph
    /// mutation. UNBOUND serve → `Ok(None)` (nothing pinned to enforce). A
    /// BOUND serve REFUSES a write whose resolved `call` artifact/branch strays
    /// from the pinned identity ([`McpError::ArtifactOutOfScope`] /
    /// [`McpError::BranchMismatch`]) or that carries no fixed shadow identity to
    /// land in ([`McpError::WriteIdentityRequired`], DL-82 presence-gate) —
    /// LOUD, so a stray write never touches state. `Some(identity)` = the fixed
    /// [`ShadowSessionIdentity`] the leg MAY thread into a future fold/audit
    /// slot; today no output shape carries it (DL-82 presence-gate ONLY), so the
    /// callers discard it after the gate passes. Every gated GDD write leg (the
    /// file + mode-2 legs the S5 matrix iterates) calls this first.
    fn enforce_write_binding(
        &self,
        call: &ArtifactRef,
    ) -> Result<Option<ShadowSessionIdentity>, GddToolError> {
        Ok(enforce_write_authority(
            call,
            self.scope().authority.as_ref(),
        )?)
    }

    async fn run_graph_edit(
        &self,
        params: GraphEditParams,
    ) -> Result<GraphEditOutput, GddToolError> {
        let artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let scope = Scope::Artifact(artifact.clone());

        match params.leg {
            GraphEditLeg::EditRegion { node_id, new_text } => {
                self.run_edit_region(scope, node_id, new_text).await
            }
            GraphEditLeg::CreateFile { path, content } => {
                self.run_create_file(scope, artifact, path, content).await
            }
            GraphEditLeg::DeleteFile {
                path,
                expected_raw_hash,
            } => self.run_delete_file(scope, path, expected_raw_hash).await,
            GraphEditLeg::MoveFile {
                from,
                to,
                expected_raw_hash,
            } => {
                self.run_move_file(scope, artifact, from, to, expected_raw_hash)
                    .await
            }
        }
    }

    /// Drives the `edit_region` leg end to end: fetch the node, gate it by
    /// scope, resolve its locator, run `Coordinator::apply_edit`, then fold the
    /// result into the graph as a GDD WORKING-BAND op set
    /// (`reingest_intersection_working_set`) — every open node of the edited
    /// file, not just the one bage rewrote (§6.7.5:1623) — landed through ONE
    /// atomic `advance_working_set` (DL-5/DL-9/DL-11). A mid-session edit
    /// advances the file's open rows IN PLACE (no per-edit committed mint, no
    /// per-edit history row); a contained-child deletion closes in the SAME
    /// fold. Per-node CAS (working snapshot + `region_hash`) closes the TOCTOU
    /// between the pre-edit read and the write — drift is a LOUD typed
    /// [`GddToolError::WorkingAdvance`], never a silent orphan of the landed
    /// file edit. Per-artifact serialization is structural: the shared
    /// `Coordinator`'s bage per-file lock serializes same-file edits, and the
    /// adapter's single-connection `IMMEDIATE` `advance_working_set` transaction
    /// serializes the graph leg (F3, "single-conn storage") — a loser sees the
    /// winner's advanced seq and fails the CAS loud.
    async fn run_edit_region(
        &self,
        scope: Scope,
        node_id_raw: String,
        new_text: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // D4b: authority-bind gate FIRST — a bound spawn writing outside its
        // pinned artifact/branch is refused before ANY read/disk/graph op.
        // Identity presence-gated only (DL-82): no output slot threads it yet.
        let artifact = scope
            .artifact()
            .cloned()
            .ok_or(GddToolError::MissingArtifactScope)?;
        self.enforce_write_binding(&artifact)?;

        let node_id = super::search::parse_node_id(node_id_raw);
        let node = self.storage().get_node(&scope, &node_id).await?;

        // SPEC §1.1.16: writes are symmetrically scope-gated — a node whose
        // `kind` this server's binding denies is rejected BEFORE any file or
        // graph write is attempted.
        self.scope().check_write(node.core.kind.as_str())?;

        let locator = node
            .core
            .locator
            .clone()
            .ok_or_else(|| GddToolError::NotByteAddressable(node_id.to_string()))?;

        // DL-1/DL-10/DL-12 + D4c: refuse an untrusted repo BEFORE the coordinator
        // touches disk. Canonicalizes the node's real file path first, so a
        // symlinked path cannot escape the trusted subtree. S1: the trust DECISION
        // runs here; the first-write CAS is deferred to `reserve` just before the
        // disk write below (so a mid-flight read failure never leaves a pin).
        let plan = self
            .trust_gate(locator.file_path.as_str(), &artifact)
            .await?;

        let mut resolver = InMemoryLocatorResolver::new();
        resolver.insert(node_id.clone(), locator);

        // S1: RESERVE the trusted-root bind immediately before the write — a rival
        // artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;

        // S1: the whole post-reserve body runs inside one `async {…}` whose
        // `Result` routes through `settle_reservations`, so EVERY failure path —
        // the disk edit, the re-ingest node drain (`row?`), the locator
        // `ok_or_else`, the working-set fold — releases the held reserve, not
        // just the write arms (sol release-policy NIT).
        let outcome: Result<GraphEditOutput, GddToolError> = async {
            // Drive the edit through the server's ONE long-lived GDD coordinator
            // (G2). Its shared `bage::session::Session` holds the per-file lock
            // map that serializes a concurrent same-file edit behind this one —
            // the second either waits and re-resolves under the lock or, if this
            // one already rewrote the region, hard-rejects `RegionConflict`,
            // never a silent interleave (SPEC §6.7.6.1). The resolver is
            // request-scoped (this call already knows the exact node it edits);
            // the WAL-backed session is not, so it lives on `HyllaServer`.
            let applied = self.gdd().apply_edit(&resolver, &node_id, new_text)?;
            let edit_result = applied.result;

            // Intersection re-ingest (SPEC §6.7.5:1621-1623): one edit shifts the
            // byte offsets of every node AFTER it, changes the CONTENT of every
            // enclosing ancestor and contained child, and invalidates the
            // denormalized file_raw/norm_hash of EVERY node in the file. Pull the
            // whole file's open nodes (indexed `file_path` read) and re-ingest
            // them together against the verified post-edit bytes, so every node's
            // next edit resolves `Exact`, not `Shifted`/`Conflict` off stale data.
            let file_path = node
                .core
                .locator
                .as_ref()
                .ok_or_else(|| GddToolError::NotByteAddressable(node_id.to_string()))?
                .file_path
                .clone();
            let mut file_nodes = Vec::new();
            let mut stream = self.storage().nodes(NodeQuery {
                scope: Some(scope.clone()),
                file_path: Some(file_path),
                ..Default::default()
            });
            while let Some(row) = stream.next().await {
                file_nodes.push(row?);
            }
            drop(stream);

            // Fold the edit into a WORKING-BAND op set (DL-5/DL-9/DL-11) instead
            // of a committed `apply_cas` mint: each surviving node advances IN
            // PLACE (first-edit-vs-in-place inferred by the adapter from the open
            // row's band), each deleted contained child closes at
            // `working(N, next seq)`, all in ONE atomic `advance_working_set`.
            // Every op carries its own pre-edit CAS (working snapshot +
            // `region_hash`), so a drifted row rejects LOUD rather than silently
            // orphaning the landed file edit.
            let ops = reingest_intersection_working_set(
                scope,
                &node_id,
                &file_nodes,
                &edit_result,
                &applied.post_bytes,
            )?;
            self.storage()
                .advance_working_set(ops)
                .await
                .map_err(map_working_set_err)?;

            Ok(GraphEditOutput {
                node_id: node_id.to_string(),
                path: edit_result.path,
                changed_start: edit_result.changed_start as u64,
                changed_end: edit_result.changed_end as u64,
                new_region_hash: edit_result.new_region_hash,
            })
        }
        .await;
        self.settle_reservations(&[&reservation], &artifact, outcome)
            .await
    }

    /// The `create_file` leg: lands a new file through the Coordinator, then
    /// mints ONE whole-file graph node for it in the same call.
    ///
    /// The file node's `kind` is classified from the path
    /// ([`file_node_kind`]); scope-gated on that kind BEFORE any write
    /// (SPEC §1.1.16). A pre-existing path hard-rejects ([`GddToolError::Exists`],
    /// no clobber). Sub-file structure of the created file is a separate
    /// structural-ingest concern (G3), not part of a bare create.
    ///
    /// The node opens at `working(head_band, 1)` — a mid-session WORKING
    /// snapshot inside the artifact's CURRENT committed band, NEVER a fresh
    /// committed mint (DL-9/DL-11): a whole-file create is an uncommitted edit
    /// that `hylla_gdd_commit` re-stamps into band `head_band+1` later. Opening
    /// at the working band keeps the create VISIBLE at HEAD yet absent from any
    /// prior committed `as_of` read.
    async fn run_create_file(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        path: String,
        content: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // D4b: authority-bind gate BEFORE trust/scope and BEFORE bage writes
        // bytes — a bound spawn creating outside its pinned artifact/branch is
        // refused with nothing touched. Identity presence-gated only (DL-82).
        self.enforce_write_binding(&artifact)?;
        // DL-1/DL-10/DL-12 + D4c: refuse an untrusted repo BEFORE bage writes
        // bytes. S1: the trust DECISION runs here; the first-write CAS is deferred
        // to `reserve` just before the disk write (so the scope/Exists rejects
        // below never leave a pin).
        let plan = self.trust_gate(&path, &artifact).await?;
        let kind = file_node_kind(&path);
        self.scope().check_write(kind)?;

        let node_id = NodeIdBuilder::new(&artifact).segment(path.as_str()).build();

        // V7 divergence guard: reject a create over an identity that ALREADY has
        // an open row BEFORE bage touches disk, so a graph-leg conflict never
        // strands created bytes on disk with no graph node (the F2 disk/graph
        // divergence class). This moves the common conflict AHEAD of the disk
        // mutation; the atomic `Open` op below re-checks open-row absence under
        // the write lock, so a row appearing between this pre-check and the fold
        // is still caught LOUD (`AlreadyOpen`), leaving at most the same
        // file-first residual `edit_region` accepts.
        if self.storage().get_node(&scope, &node_id).await.is_ok() {
            return Err(GddToolError::Exists { path });
        }

        // S1: RESERVE the trusted-root bind immediately before the disk write — a
        // rival artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;

        // S1: post-reserve body in one `async {…}` → `settle_reservations`, so a
        // failed create, the `next_working` read, the locator build, OR the graph
        // open all release the held reserve identically (sol release-policy NIT).
        let outcome: Result<GraphEditOutput, GddToolError> = async {
            // Whole-file legs run through the same server-owned coordinator (G2):
            // one durable WAL home + one per-file lock map for every leg. Runs
            // AFTER the pre-check so the common reject never leaves created bytes
            // behind.
            let edit = self.gdd().create_file(&path, &content)?;

            // Open ABOVE any CLOSED history this identity already holds in the
            // band (a prior create→delete on the same path), not blindly at seq
            // 1: a fixed seq-1 open would overlap / resurrect a closed delete row
            // (V2b-F1).
            let start = self
                .next_working(&artifact, &scope, &[], std::slice::from_ref(&node_id))
                .await?;
            let locator = whole_file_locator_from(&edit)?;
            let node = Node {
                core: NodeCore {
                    id: node_id.clone(),
                    scope: scope.clone(),
                    kind: kind.into(),
                    name: file_node_name(&path).into(),
                    locator: Some(locator),
                    content: None,
                    veracity: None,
                },
                version: SnapshotWindow::open(start),
                enrichment: None,
            };

            // Graph leg: OPEN a fresh working-band row via `advance_working_set`,
            // NOT `apply`. `apply`'s V7 committed-only guard TYPED-REJECTS a
            // working-band `version_start` once the artifact has committed
            // history (head band >= 1) — the common post-ingest path — so a
            // create-after-ingest went through `apply` would fail structurally.
            // The `Open` op writes the working row directly (DL-9).
            self.storage()
                .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen { node })])
                .await
                .map_err(map_working_set_err)?;

            Ok(whole_file_output(node_id, &edit))
        }
        .await;
        self.settle_reservations(&[&reservation], &artifact, outcome)
            .await
    }

    /// The `delete_file` leg: closes the version window of every open node under
    /// the path via a WORKING-BAND fold, THEN drift-gated unlinks through the
    /// Coordinator — graph-close BEFORE the destructive disk op.
    ///
    /// Routed through `advance_working_set` [`WorkingSetOp::Close`], NEVER `apply`
    /// (mirrors `move`'s source-close): `apply`'s V7 committed-only guard
    /// TYPED-REJECTS a node whose open row carries a WORKING-band `version_start`
    /// — the created-or-edited-after-ingest class (`working(1, seq)`) — so a
    /// delete-after-ingest driven through `apply` would fail the graph write AFTER
    /// the disk unlink, unlinking the file then leaving the node open at HEAD
    /// (the F2 disk/graph divergence). Each node's `Close` CAS-anchors its OWN
    /// open row's snapshot + `region_hash` and closes at its OWN derived
    /// `working(N, seq+1)` (a committed open row closes at `working(N, 1)`; an
    /// already-working row — a create/edit this session — at `working(N, seq+1)`),
    /// so a created-this-session node closes cleanly too. NO successor row (DL-11):
    /// the deletion is VISIBLE at HEAD yet the node stays readable at any prior
    /// committed `as_of`; `hylla_gdd_commit` re-stamps the band later.
    ///
    /// Ordering is divergence-free (never `move`'s file-first residual): (1) an
    /// UNLOCATED node fails LOUD before ANY mutation; (2) [`Self::gdd`]'s
    /// non-destructive [`hylla_gdd::Coordinator::verify_raw_hash`] hard-rejects a
    /// stale `expected_raw_hash` touching NEITHER graph NOR disk; (3) the atomic
    /// working-band fold closes the graph — a rejected fold (CAS drift) leaves the
    /// file PRESENT and the node OPEN; (4) only then does bage unlink. Every open
    /// node's kind is scope-gated BEFORE any mutation (SPEC §1.1.16).
    async fn run_delete_file(
        &self,
        scope: Scope,
        path: String,
        expected_raw_hash: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // D4b: authority-bind gate FIRST — a bound spawn deleting outside its
        // pinned artifact/branch is refused before the drift gate / graph close
        // / disk unlink. Identity presence-gated only (DL-82).
        let artifact = scope
            .artifact()
            .cloned()
            .ok_or(GddToolError::MissingArtifactScope)?;
        self.enforce_write_binding(&artifact)?;
        // DL-1/DL-10/DL-12 + D4c: refuse an untrusted repo BEFORE the drift gate
        // / graph close / disk unlink — no state is read or mutated first. S1: the
        // trust DECISION runs here; the first-write CAS is deferred to `reserve`
        // just before the graph close (so the scope/drift rejects never leave a pin).
        let plan = self.trust_gate(&path, &artifact).await?;
        let nodes = self.open_nodes_at(&scope, &path).await?;
        // Scope-gate every kind before ANY mutation (SPEC §1.1.16).
        for n in &nodes {
            self.scope().check_write(n.core.kind.as_str())?;
        }

        // Build the working-band CLOSE fold BEFORE touching disk: an UNLOCATED
        // node (no `region_hash` to CAS) is a typed fail-loud HERE, ahead of the
        // unlink (mirrors `move`'s source-close). Each open row closes at its own
        // derived working snapshot via the CAS on its current snapshot + hash.
        let mut ops = Vec::with_capacity(nodes.len());
        for n in &nodes {
            let region_hash = n
                .core
                .locator
                .as_ref()
                .ok_or_else(|| GddToolError::NotByteAddressable(n.core.id.to_string()))?
                .region_hash
                .clone();
            ops.push(WorkingSetOp::Close(WorkingClose {
                scope: scope.clone(),
                id: n.core.id.clone(),
                expected_snapshot: n.version.version_start,
                expected_region_hash: region_hash,
            }));
        }

        // Drift gate WITHOUT unlinking, ahead of the graph close: a stale hash
        // rejects touching neither graph nor disk (keeps the graph node open on
        // drift), so the close below never fires on a drifted delete.
        self.gdd().verify_raw_hash(&path, &expected_raw_hash)?;

        // S1: RESERVE the trusted-root bind immediately before the first mutation
        // (the graph close) — a rival artifact loses the CAS, rejected pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;

        // Graph close BEFORE the disk unlink: a rejected working-band fold leaves
        // the file present AND the node open — never a stranded unlink. Empty when
        // no graph node exists under the path (a bare on-disk file); then only the
        // unlink runs and no graph reject is possible.
        if !ops.is_empty()
            && let Err(e) = self
                .storage()
                .advance_working_set(ops)
                .await
                .map_err(map_working_set_err)
        {
            // S1: release the pre-write reserve on the failed graph close.
            self.release_reservation(&reservation, &artifact).await;
            return Err(e);
        }

        // Disk unlink LAST — only after the graph close committed. bage re-checks
        // the drift gate under its per-file lock; an external writer racing the
        // tiny window since `verify_raw_hash` is the file-first residual every leg
        // tolerates (V7 reconcile backstop), never a single-writer divergence.
        let deleted = match self.gdd().delete_file(&path, &expected_raw_hash) {
            Ok(d) => d,
            Err(e) => {
                // S1: release the pre-write reserve on the failed unlink.
                self.release_reservation(&reservation, &artifact).await;
                return Err(e.into());
            }
        };

        Ok(GraphEditOutput {
            node_id: String::new(),
            path: deleted.path,
            changed_start: 0,
            changed_end: 0,
            new_region_hash: String::new(),
        })
    }

    /// The `move_file` leg: drift-gated relocate through the Coordinator, then a
    /// SINGLE atomic working-band fold (`advance_working_set`) that CLOSEs the
    /// source path's open nodes and OPENs a fresh whole-file node at the
    /// destination — never `apply` (whose V7 committed-only guard rejects a
    /// working-band open once the artifact has committed history, the create/
    /// move-after-ingest break this unit fixes).
    ///
    /// Migrating the identities of the source file's CONTAINED nodes (so their
    /// edges survive under the new path) is G10's rename composition; a bare
    /// move here reflects the file as a single whole-file node.
    ///
    /// The destination OPENs at [`Self::next_working`] (a WORKING snapshot in the
    /// current committed band, above the source seqs AND any closed dest history,
    /// V2b-F1); each source CLOSEs at its OWN `working(N, seq+1)` derived by the
    /// fold — for the common single-source relocate these coincide, so the source
    /// closes exactly where the destination opens. A mid-session relocate, NEVER a
    /// committed mint (DL-9); `hylla_gdd_commit` re-stamps the band later.
    async fn run_move_file(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        from: String,
        to: String,
        expected_raw_hash: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // D4b: authority-bind gate FIRST — a bound spawn moving outside its
        // pinned artifact/branch is refused before any trust/coordinator/disk
        // op. Identity presence-gated only (DL-82).
        self.enforce_write_binding(&artifact)?;
        // DL-1/DL-10/DL-12 + D4c: BOTH endpoints must be trusted — a relocate
        // reads the source AND writes bytes at the destination — checked BEFORE
        // any coordinator/disk op. S1: the trust DECISIONS run here; the first-write
        // CAS for each endpoint is deferred to `reserve` just before the disk move
        // (so the scope/Exists rejects below never leave a pin).
        let plan_from = self.trust_gate(&from, &artifact).await?;
        let plan_to = self.trust_gate(&to, &artifact).await?;
        let to_kind = file_node_kind(&to);
        self.scope().check_write(to_kind)?;
        let from_nodes = self.open_nodes_at(&scope, &from).await?;
        for n in &from_nodes {
            self.scope().check_write(n.core.kind.as_str())?;
        }

        let to_id = NodeIdBuilder::new(&artifact).segment(to.as_str()).build();

        // V7 divergence guard (as `create_file`): reject a move whose
        // DESTINATION identity already has an open row BEFORE bage relocates on
        // disk, so a graph-leg conflict never strands relocated bytes.
        if self.storage().get_node(&scope, &to_id).await.is_ok() {
            return Err(GddToolError::Exists { path: to });
        }

        // S1: RESERVE both endpoints' binds immediately before the disk move — a
        // rival loses the CAS, rejected pre-mutation. A failed SECOND reserve
        // releases the first (never leaks a partial reserve pair).
        let reservation_from = self.reserve(plan_from, &artifact).await?;
        let reservation_to = match self.reserve(plan_to, &artifact).await {
            Ok(r) => r,
            Err(e) => {
                self.release_reservation(&reservation_from, &artifact).await;
                return Err(e);
            }
        };

        // S1: post-reserve body (BOTH reserves won) in one `async {…}` →
        // `settle_reservations`, so the relocate, the `next_working` read, the
        // locator builds, the source `ok_or_else`, AND the fold each release BOTH
        // held reserves identically (sol release-policy NIT).
        let outcome: Result<GraphEditOutput, GddToolError> = async {
            // V7: the disk relocate precedes the uncommitted graph fold below; a
            // source-row drift between the `open_nodes_at` read and the atomic
            // fold is refused LOUD (`WorkingAdvance`) after the relocate landed —
            // the same file-first residual `edit_region` accepts. Full two-phase
            // rollback is routed to V7 (F2), out of scope here.
            let moved = self.gdd().move_file(&from, &to, &expected_raw_hash)?;

            // The destination identity may hold CLOSED history (a move INTO a
            // previously-deleted path): `to_id` rides as a `fresh_ids` consult so
            // its open lands ABOVE that closed window AND above the source seqs
            // (V2b-F1).
            let next = self
                .next_working(&artifact, &scope, &from_nodes, std::slice::from_ref(&to_id))
                .await?;
            let locator = whole_file_locator_from(&moved.dest)?;
            let dest = Node {
                core: NodeCore {
                    id: to_id.clone(),
                    scope: scope.clone(),
                    kind: to_kind.into(),
                    name: file_node_name(&to).into(),
                    locator: Some(locator),
                    content: None,
                    veracity: None,
                },
                version: SnapshotWindow::open(next),
                enrichment: None,
            };

            // ONE atomic working-band fold (DL-9/DL-11): CLOSE each source open
            // row + OPEN the destination, all-or-nothing. Routed through
            // `advance_working_set`, NOT `apply` — a source CREATED-then-moved
            // carries a working `version_start` `apply`'s V7 guard rejects, and
            // the destination is a working-band OPEN `apply` rejects once the
            // artifact has committed history. Each source Close CAS-anchors its
            // own open row's snapshot + `region_hash` (whole-file/contained
            // source nodes are always located); a lone unlocated source is a
            // typed fail-loud.
            let mut ops = Vec::with_capacity(from_nodes.len() + 1);
            for n in &from_nodes {
                let region_hash = n
                    .core
                    .locator
                    .as_ref()
                    .ok_or_else(|| GddToolError::NotByteAddressable(n.core.id.to_string()))?
                    .region_hash
                    .clone();
                ops.push(WorkingSetOp::Close(WorkingClose {
                    scope: scope.clone(),
                    id: n.core.id.clone(),
                    expected_snapshot: n.version.version_start,
                    expected_region_hash: region_hash,
                }));
            }
            ops.push(WorkingSetOp::Open(WorkingOpen { node: dest }));
            self.storage()
                .advance_working_set(ops)
                .await
                .map_err(map_working_set_err)?;

            Ok(whole_file_output(to_id, &moved.dest))
        }
        .await;
        self.settle_reservations(&[&reservation_from, &reservation_to], &artifact, outcome)
            .await
    }

    /// The `add_node` leg: mints ONE graph-only working-band node (no file leg,
    /// `locator: None` always — a located node comes from ingest / the file
    /// legs, never a shadow-metadata mint). Trust-gates `repo_path` (§0), scope-
    /// gates `kind`, V7-guards a pre-existing identity, then OPENs above any
    /// closed history the identity holds (V2b-F1, via `next_working`'s fresh-id
    /// consult) through the atomic working-band leg — NOT `apply` (whose V7
    /// committed-only guard rejects a working-band open once the artifact has
    /// committed history).
    async fn run_add_node(
        &self,
        params: GraphEditAddNodeParams,
    ) -> Result<GraphEditMetaOutput, GddToolError> {
        // D4b: resolve the pinned-scope target FIRST (pure validation, no IO),
        // then the authority-bind gate BEFORE trust/scope/graph — a bound spawn
        // minting outside its pinned artifact/branch is refused with nothing
        // touched. Identity presence-gated only (DL-82).
        let (artifact, scope) = resolve_meta_scope(
            params.corpus,
            params.artifact_id.as_deref(),
            params.branch.as_deref(),
        )?;
        self.enforce_write_binding(&artifact)?;
        // S1: the trust DECISION runs here; the first-write CAS is deferred to
        // `reserve` just before the advance (so the scope/Exists rejects below
        // never leave a pin).
        let plan = self.trust_gate(&params.repo_path, &artifact).await?;
        self.scope().check_write(&params.kind)?;

        let node_id = NodeIdBuilder::new(&artifact)
            .segment(params.segment.as_str())
            .build();
        // V7 divergence guard: an identity that already has an open row is a
        // LOUD `Exists`, never a silent clobber (the atomic Open re-checks under
        // the write lock).
        if self.storage().get_node(&scope, &node_id).await.is_ok() {
            return Err(GddToolError::Exists {
                path: node_id.to_string(),
            });
        }

        // OPEN above any CLOSED history this identity holds (a prior
        // add→remove), never blindly at seq 1 (V2b-F1).
        let start = self
            .next_working(&artifact, &scope, &[], std::slice::from_ref(&node_id))
            .await?;
        // S1: RESERVE the trusted-root bind immediately before the advance — a
        // rival artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;
        let node = Node {
            core: NodeCore {
                id: node_id.clone(),
                scope: scope.clone(),
                kind: params.kind.into(),
                name: params.name.into(),
                // Shadow metadata is graph-only: located nodes come from the
                // file legs / ingest, so a mode-2 mint is deliberately
                // byte-address-less.
                locator: None,
                content: params.content,
                veracity: None,
            },
            version: SnapshotWindow::open(start),
            enrichment: None,
        };
        let reports = match self
            .storage()
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen { node })])
            .await
            .map_err(map_working_set_err)
        {
            Ok(r) => r,
            Err(e) => {
                // S1: release the pre-write reserve on the failed mint.
                self.release_reservation(&reservation, &artifact).await;
                return Err(e);
            }
        };
        Ok(GraphEditMetaOutput {
            node_id: node_id.to_string(),
            snapshot: reports[0].new_snapshot.value(),
        })
    }

    /// The `add_edge` leg: mints ONE graph-only working-band edge between two
    /// EXISTING endpoints (both `get_node`-grounded and scope-gated — an
    /// ungrounded edge is a LOUD fail, never a dangling relationship).
    ///
    /// SAME-SCOPE ONLY (MVP; per-endpoint scope = DEFERRED AF24): BOTH endpoints
    /// are grounded under the ONE `resolve_meta_scope` result — this leg mints
    /// edges WITHIN a single resolved scope. The model (`edge.rs` AF8) permits
    /// cross-scope endpoint shapes (e.g. an `expresses` edge artifact→corpus),
    /// but those are NOT minted here: a corpus-scoped `to` (or `from`) is
    /// ABSENT under the resolved artifact scope, so `get_node` fails loud as
    /// [`StorageError::NodeNotFound`] whose Display NAMES the searched scope
    /// (so an "exists elsewhere" endpoint is diagnosable, never silently
    /// masqueraded as a dangling mint). Cross-scope concept shapes mint via the
    /// hylla-concept `submit` path, not this GDD leg.
    ///
    /// MINT-ONLY
    /// (D3s-1a): the edge opens at the caller-predicted `working(max(head,1), 1)`;
    /// a re-add-after-remove IN-BAND (seq 1 lands at/behind the closed window's
    /// boundary) is a single, bounded, deterministic retry one seq PAST that
    /// boundary (`BackwardOpen.latest`), matching the "caller re-resolves and
    /// retries" contract. A second failure propagates typed — never an unbounded
    /// spin.
    ///
    /// KNOWN LIMITATION (add-edge-endpoint-TOCTOU, DEFERRED): endpoint grounding
    /// (`get_node` on both `from`/`to`, below) runs on a SEPARATE connection
    /// OUTSIDE the `EdgeOpen` write txn, and the edge-open gate
    /// (`validate_and_plan_edge_open`) checks the EDGE identity's own history
    /// only — there is NO endpoint foreign key in the schema. So a concurrent
    /// `Close(endpoint)` landing BETWEEN this grounding and the `EdgeOpen` commit
    /// can persist a dangling working edge: the "absent endpoints always fail
    /// loud" guarantee holds under sequential use but is NOT concurrency-safe.
    /// Acceptable for MVP GDD (single-session, trusted repo); a real fix needs
    /// in-txn endpoint existence (endpoint FK or same-txn re-check).
    async fn run_add_edge(
        &self,
        params: GraphEditAddEdgeParams,
    ) -> Result<GraphEditEdgeOutput, GddToolError> {
        // D4b (closes the former MAJOR-3 target-binding gap): resolve the
        // pinned-scope target FIRST, then the authority-bind gate BEFORE
        // trust/scope/graph — a bound spawn's `(artifact_id, branch)` is now
        // constrained to its pinned identity, not just the `repo_path` trust
        // decision. A stray-artifact edge mint is refused with nothing touched.
        // Identity presence-gated only (DL-82).
        let (artifact, scope) = resolve_meta_scope(
            params.corpus,
            params.artifact_id.as_deref(),
            params.branch.as_deref(),
        )?;
        self.enforce_write_binding(&artifact)?;
        // S1: the trust DECISION runs here; the first-write CAS is deferred to
        // `reserve` just before the advance (so the endpoint-grounding/validate
        // failures below never leave a pin — the F3 `failed_write_does_not_pin`
        // guarantee).
        let plan = self.trust_gate(&params.repo_path, &artifact).await?;
        let edge_family = EdgeFamily::from_token(&params.edge_family).ok_or_else(|| {
            GddToolError::UnknownEdgeFamily {
                token: params.edge_family.clone(),
            }
        })?;
        let from = super::search::parse_node_id(params.from.as_str());
        let to = super::search::parse_node_id(params.to.as_str());

        // Endpoint grounding: both must exist, both kinds scope-gated, BEFORE
        // any write (fail-loud on a dangling endpoint).
        let from_node = self.storage().get_node(&scope, &from).await?;
        let to_node = self.storage().get_node(&scope, &to).await?;
        self.scope().check_write(from_node.core.kind.as_str())?;
        self.scope().check_write(to_node.core.kind.as_str())?;

        let tier = parse_confidence_tier(params.confidence_tier.as_deref())?;
        let relation_kind = params.relation_kind.clone();

        // Predict working(max(head,1), 1): no edge-history port to consult, so
        // the band is derived and the seq starts at 1 (a re-add's `BackwardOpen`
        // drives the single retry below).
        let next = self.next_working(&artifact, &scope, &[], &[]).await?;
        // Borrow-only builder (an `Fn`, so it is callable for BOTH the initial
        // mint and the single retry — a `move` async closure would be `FnOnce`).
        let build = |snap: Snapshot| -> Result<Edge, GddToolError> {
            let edge = Edge {
                from: from.clone(),
                to: to.clone(),
                edge_family,
                relation_kind: relation_kind.clone().map(Into::into),
                scope: scope.clone(),
                algo_provenance: MODE2_EDGE_PROVENANCE.into(),
                confidence: params.confidence,
                confidence_tier: tier,
                veracity: None,
                version: SnapshotWindow::open(snap),
            };
            edge.validate()?;
            Ok(edge)
        };

        // Build (and validate) the initial edge BEFORE the reserve, so a validate
        // failure never leaves a pin (S1 `failed_write_does_not_pin`).
        let first_edge = build(next)?;
        // S1: RESERVE the trusted-root bind immediately before the advance — a
        // rival artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;

        // Compute the mint outcome (with the single in-band re-add retry), then
        // release the pre-write reserve on ANY failure path (S1) before propagating.
        let outcome: Result<Vec<_>, GddToolError> = match self
            .storage()
            .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                edge: first_edge,
            })])
            .await
        {
            Ok(reports) => Ok(reports),
            Err(StorageError::WorkingEdgeAdvance { conflict, .. })
                if matches!(*conflict, WorkingEdgeConflict::BackwardOpen { .. }) =>
            {
                // Re-add-after-remove in-band: retry ONCE one seq past the closed
                // window's boundary (bounded, deterministic).
                let WorkingEdgeConflict::BackwardOpen { latest, .. } = *conflict else {
                    unreachable!("guarded by the matches! above")
                };
                match Snapshot::working(next.band(), (latest % Snapshot::SCALE) + 1)
                    .map_err(GddToolError::from)
                    .and_then(build)
                {
                    Ok(edge) => self
                        .storage()
                        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge })])
                        .await
                        .map_err(map_working_set_err),
                    Err(e) => Err(e),
                }
            }
            Err(e) => Err(map_working_set_err(e)),
        };
        let reports = match outcome {
            Ok(r) => r,
            Err(e) => {
                // S1: release the pre-write reserve on the failed edge mint.
                self.release_reservation(&reservation, &artifact).await;
                return Err(e);
            }
        };

        Ok(GraphEditEdgeOutput {
            from: from.to_string(),
            to: to.to_string(),
            edge_family: edge_family.as_str().to_string(),
            relation_kind: params.relation_kind,
            snapshot: reports[0].new_snapshot.value(),
        })
    }

    /// The `remove_edge` leg: closes a WORKING edge row staged this session
    /// (MINT-ONLY lifecycle, D3s-1a). Reads back the OPEN edge (HEAD default
    /// includes open working rows), recomputes its exact
    /// [`edge_content_fingerprint`] CAS anchor from the stored columns, and
    /// closes it. A COMMITTED open edge row is a substrate `CommittedClose` LOUD
    /// reject surfaced as [`GddToolError::WorkingEdge`] — committed removal lands
    /// with promote/reconcile, never faked here.
    async fn run_remove_edge(
        &self,
        params: GraphEditRemoveEdgeParams,
    ) -> Result<GraphEditEdgeOutput, GddToolError> {
        // D4b: resolve the pinned-scope target FIRST, then the authority-bind
        // gate BEFORE trust/scope/graph — a bound spawn closing an edge outside
        // its pinned artifact/branch is refused with nothing touched. Identity
        // presence-gated only (DL-82).
        let (artifact, scope) = resolve_meta_scope(
            params.corpus,
            params.artifact_id.as_deref(),
            params.branch.as_deref(),
        )?;
        self.enforce_write_binding(&artifact)?;
        // S1: the trust DECISION runs here; the first-write CAS is deferred to
        // `reserve` just before the advance (so the endpoint/NotFound reads below
        // never leave a pin).
        let plan = self.trust_gate(&params.repo_path, &artifact).await?;
        let edge_family = EdgeFamily::from_token(&params.edge_family).ok_or_else(|| {
            GddToolError::UnknownEdgeFamily {
                token: params.edge_family.clone(),
            }
        })?;
        // Gate the (edge_family, relation_kind) tuple BEFORE any storage read
        // (mirrors add_edge's `Edge::validate`, single-sourced): an invalid
        // tuple must fail loud as the typed [`EdgeError`], never be masked as a
        // downstream `NotFound` when the filter-and-match finds no row.
        edge_family.validate_relation_kind(params.relation_kind.as_deref())?;
        let from = super::search::parse_node_id(params.from.as_str());
        let to = super::search::parse_node_id(params.to.as_str());

        // Read endpoints for kind gating (fail-loud on a missing endpoint).
        let from_node = self.storage().get_node(&scope, &from).await?;
        let to_node = self.storage().get_node(&scope, &to).await?;
        self.scope().check_write(from_node.core.kind.as_str())?;
        self.scope().check_write(to_node.core.kind.as_str())?;

        // Read back the OPEN edge; filter family + relation_kind in-handler
        // (EdgeQuery pins endpoints/scope only).
        let mut stream = self.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: Some(from.clone()),
            to: Some(to.clone()),
            snapshot: None,
        });
        let mut matched: Option<Edge> = None;
        while let Some(row) = stream.next().await {
            let edge = row?;
            if edge.edge_family == edge_family
                && edge.relation_kind.as_deref() == params.relation_kind.as_deref()
            {
                matched = Some(edge);
                break;
            }
        }
        drop(stream);
        let edge = matched.ok_or_else(|| GddToolError::NotFound {
            path: format!("edge {from} -> {to} ({edge_family})"),
        })?;

        // Exact adapter recompute of the close CAS anchor from the stored edge.
        let expected_content_hash = edge_content_fingerprint(
            edge_family,
            edge.relation_kind.as_deref(),
            &edge.algo_provenance,
            edge.confidence,
            edge.confidence_tier,
        );
        let close = WorkingEdgeClose {
            scope: scope.clone(),
            from: from.clone(),
            to: to.clone(),
            edge_family,
            relation_kind: params.relation_kind.clone(),
            expected_snapshot: edge.version.version_start,
            expected_content_hash,
        };
        // S1: RESERVE the trusted-root bind immediately before the advance — a
        // rival artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;
        let reports = match self
            .storage()
            .advance_working_set(vec![WorkingSetOp::EdgeClose(close)])
            .await
            .map_err(map_working_set_err)
        {
            Ok(r) => r,
            Err(e) => {
                // S1: release the pre-write reserve on the failed edge close.
                self.release_reservation(&reservation, &artifact).await;
                return Err(e);
            }
        };

        Ok(GraphEditEdgeOutput {
            from: from.to_string(),
            to: to.to_string(),
            edge_family: edge_family.as_str().to_string(),
            relation_kind: params.relation_kind,
            snapshot: reports[0].new_snapshot.value(),
        })
    }

    /// The `update_metadata` leg: an IN-PLACE working-band advance of an
    /// existing node's `name`/`content` (no new history row, DL-5(c)). The CAS
    /// anchor is derived from the PRE-READ (TOCTOU-close, same posture as
    /// edit_region's fold): `region_hash` for a LOCATED node, its
    /// [`NodeCore::content_fingerprint`] for a locator-less one (the dual-role
    /// contract). A located node ALSO gates its `locator.file_path`. Both-None
    /// params are a typed [`GddToolError::EmptyMetadataUpdate`] reject.
    async fn run_update_metadata(
        &self,
        params: GraphEditUpdateMetadataParams,
    ) -> Result<GraphEditMetaOutput, GddToolError> {
        // D4b: resolve the pinned-scope target FIRST, then the authority-bind
        // gate BEFORE trust/scope/graph — a bound spawn advancing metadata
        // outside its pinned artifact/branch is refused with nothing touched.
        // Identity presence-gated only (DL-82).
        let (artifact, scope) = resolve_meta_scope(
            params.corpus,
            params.artifact_id.as_deref(),
            params.branch.as_deref(),
        )?;
        self.enforce_write_binding(&artifact)?;
        // Pure param validation BEFORE the reserve, so an empty update never takes
        // (and leaks) a pre-write CAS reserve.
        if params.name.is_none() && params.content.is_none() {
            return Err(GddToolError::EmptyMetadataUpdate);
        }
        // S1: the trust DECISION for `repo_path` runs here; both endpoints' CAS
        // reserves fire in `reserve` just before the advance (so the get_node/scope
        // reads below never leave a pin).
        let plan = self.trust_gate(&params.repo_path, &artifact).await?;
        let node_id = super::search::parse_node_id(params.node_id.as_str());
        let node = self.storage().get_node(&scope, &node_id).await?;
        self.scope().check_write(node.core.kind.as_str())?;

        // A located target ALSO gates its real file path (the :341 idiom); its
        // trust DECISION runs here alongside `repo_path`'s.
        let plan_loc = match node.core.locator.as_ref() {
            Some(loc) => self.trust_gate(loc.file_path.as_str(), &artifact).await?,
            None => TofuPlan::NoBind,
        };

        // Pre-read CAS anchor (dual-role): region_hash located, content
        // fingerprint locator-less.
        let expected_snapshot = node.version.version_start;
        let expected_region_hash = match node.core.locator.as_ref() {
            Some(loc) => loc.region_hash.clone(),
            None => node.core.content_fingerprint(),
        };

        // New state = clone with name/content overwritten; kind/locator/veracity
        // kept; `version` is IGNORED by the adapter (derived).
        let mut new_node = node.clone();
        if let Some(name) = params.name {
            new_node.core.name = name.into();
        }
        if let Some(content) = params.content {
            new_node.core.content = Some(content);
        }
        // S1: RESERVE both binds immediately before the advance — a rival loses the
        // CAS, rejected pre-mutation. A failed SECOND reserve releases the first.
        let reservation = self.reserve(plan, &artifact).await?;
        let reservation_loc = match self.reserve(plan_loc, &artifact).await {
            Ok(r) => r,
            Err(e) => {
                self.release_reservation(&reservation, &artifact).await;
                return Err(e);
            }
        };
        let reports = match self
            .storage()
            .advance_working_set(vec![WorkingSetOp::Advance(WorkingAdvance {
                node: new_node,
                expected_snapshot,
                expected_region_hash,
            })])
            .await
            .map_err(map_working_set_err)
        {
            Ok(r) => r,
            Err(e) => {
                // S1: release BOTH pre-write reserves on the failed advance.
                self.release_reservation(&reservation, &artifact).await;
                self.release_reservation(&reservation_loc, &artifact).await;
                return Err(e);
            }
        };
        Ok(GraphEditMetaOutput {
            node_id: node_id.to_string(),
            snapshot: reports[0].new_snapshot.value(),
        })
    }

    /// The artifact's current COMMITTED band — the version index a whole-file
    /// working leg mints its `working(band, seq)` snapshots WITHIN. Reads the
    /// recorded `latest_version`'s [`Snapshot::band`] (`0` when no artifact row
    /// exists yet — a first-ever whole-file write in tests), NEVER a raw scaled
    /// value: a working seq lives BELOW committed band `band+1`, so it must
    /// anchor on the band index, not `band*SCALE`. Absent-row is `0`, never a
    /// hard error.
    async fn artifact_head_band(&self, artifact: &ArtifactRef) -> Result<i64, GddToolError> {
        match self.storage().get_artifact(artifact).await {
            Ok(m) => Ok(m.latest_version.band()),
            Err(StorageError::ArtifactNotFound(_)) => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    /// The next WORKING snapshot a whole-file close/insert leg lands at:
    /// `working(band, seq)` in the artifact's current committed `band`, with
    /// `seq` one past the highest working sub-seq CONSUMED in `band` by either
    /// source (`1` when none is). Strictly forward of every touched row yet
    /// BELOW committed band `band+1` — a mid-session WORKING mutation, never a
    /// committed mint (DL-9/DL-11); `hylla_gdd_commit` promotes the band later.
    ///
    /// The band is CLAMPED to `>= 1` (DL-70 ruling 6 + DL-69 ruling 1): working
    /// bands start at N=1, so a fresh / band-0 corpus (`artifact_head_band == 0`,
    /// no committed ingest yet) mints `working(1, seq)`, never `working(0, seq)`
    /// — a `working(0, seq)` value (1..SCALE-1) is now LEGACY-COMMITTED content
    /// the single-source `is_gdd_working_band` predicate treats as committed, so
    /// the storage Open leg would typed-reject it (`NonWorkingOpenSnapshot`). An
    /// already-ingested artifact (head band `N >= 1`) is unaffected: `max(N, 1)
    /// == N`, so create/move/edit-after-ingest keep minting `working(N, seq)` in
    /// the committed head band (NOT `N+1` — a working edit lives WITHIN the
    /// current committed band; `promote_working` re-stamps it to `(N+1)*SCALE`
    /// at commit).
    /// Seq exhaustion (`seq >= SCALE`) fails LOUD through [`Snapshot::working`]'s
    /// range guard, never wraps.
    ///
    /// TWO consumed-seq sources, because `apply()`'s upsert guard only sees the
    /// single OPEN row per identity (apply.rs `close_open_node_window`) — a
    /// whole-file leg must additionally consult CLOSED history to avoid V2b-F1:
    /// - `nodes`: the OPEN rows this leg closes/relocates. An open row's
    ///   `version_start` IS its identity's max consumed seq (the open row is
    ///   always the latest row for its identity), so no closed-history read is
    ///   needed for these.
    /// - `fresh_ids`: identities being (re)OPENED at a path (a create, or a
    ///   move destination). These have NO open row but MAY carry CLOSED
    ///   history (a prior create→delete on the same path); [`Storage`]'s
    ///   `max_working_seq_in_band` reports the max seq those closed rows
    ///   already occupy so the fresh open lands strictly ABOVE them — never
    ///   overlapping a closed delete window nor resurrecting it through the
    ///   `ON CONFLICT(...,version_start)` upsert.
    ///
    /// F3: an OPEN `node` whose band is AHEAD of `band` is a
    /// [`GddToolError::BandAhead`] fail-loud reject, not the old silent
    /// `filter(band == head)` drop (which could omit a row from the max and
    /// mint a colliding seq). Bands strictly BELOW head are stale history and
    /// contribute nothing to the current band's seq.
    ///
    /// [`Storage`]: hylla_storage::Storage
    async fn next_working(
        &self,
        artifact: &ArtifactRef,
        scope: &Scope,
        nodes: &[Node],
        fresh_ids: &[NodeId],
    ) -> Result<Snapshot, GddToolError> {
        // Clamp to band >= 1 (DL-70 r6): a fresh/band-0 corpus mints working(1,
        // seq); an ingested artifact's head band N (>= 1) is unchanged.
        let band = self.artifact_head_band(artifact).await?.max(1);
        let mut max_seq = 0;
        for n in nodes {
            let s = n.version.version_start;
            if s.band() > band {
                return Err(GddToolError::BandAhead {
                    id: n.core.id.clone(),
                    node_band: s.band(),
                    head_band: band,
                });
            }
            if s.band() == band {
                max_seq = max_seq.max(s.seq());
            }
        }
        for id in fresh_ids {
            if let Some(seq) = self
                .storage()
                .max_working_seq_in_band(scope, id, band)
                .await?
            {
                max_seq = max_seq.max(seq);
            }
        }
        Ok(Snapshot::working(band, max_seq + 1)?)
    }

    /// Every open (HEAD) node under `path` in `scope`, cursor-drained — the
    /// whole-file legs close/relocate them as a set.
    async fn open_nodes_at(&self, scope: &Scope, path: &str) -> Result<Vec<Node>, GddToolError> {
        let mut out = Vec::new();
        let mut stream = self.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            file_path: Some(Utf8PathBuf::from(path)),
            ..Default::default()
        });
        while let Some(row) = stream.next().await {
            out.push(row?);
        }
        Ok(out)
    }

    /// DL-1/DL-10/DL-12 trust gate: REFUSES a GDD leg whose target filesystem
    /// path is not explicitly `Trusted`, BEFORE any coordinator/disk mutation.
    ///
    /// Order is load-bearing: `fs::canonicalize` FIRST (resolving symlinks +
    /// `..` to the real existing path), THEN [`TrustGate::decision`]. The trust
    /// table matches purely LEXICALLY (A4), so a raw `/trusted/link/evil.go`
    /// where `link` symlinks outside the tree would lexically resolve
    /// `Trusted`; canonicalizing first collapses that escape. A not-yet-existing
    /// leaf (create / move-destination) anchors on its existing PARENT so the
    /// prefix's symlinks are still resolved ([`canonicalize_for_trust`]).
    ///
    /// `Unknown` (no recorded consent) AND `Denied` BOTH refuse with the typed
    /// [`McpError::UntrustedRepo`] (`trust_required` wire tag) — a headless
    /// Hylla-spawned agent has no TTY and can never self-grant. An ABSENT gate
    /// (`self.trust() == None`) is treated as `Unknown`: GDD fails CLOSED until
    /// a trust store is wired, never open.
    ///
    /// TARGET-BINDING (D4c, AF22/sol MAJOR-3 fix; S1 reserve-before-write): a
    /// `Trusted` decision is NOT sufficient on its own — the trusted ROOT is bound
    /// to a single `artifact_id` (branch OUT of the key, DL-82), and `artifact`
    /// (the leg's resolved target) MUST match it. Trusted sub-cases:
    /// - bound to `artifact.artifact_id` → `Ok(NoBind)` (nothing to reserve);
    /// - bound to a DIFFERENT artifact → refuse with
    ///   [`GddToolError::TrustBindingMismatch`] naming BOTH (a trusted
    ///   `repo_path` can no longer write another artifact's rows);
    /// - UNBOUND → `Ok(Reservable(root))`: the DECISION passes, and the first-write
    ///   CAS is DEFERRED to [`HyllaServer::reserve`] just before the write (S1).
    ///   The gate itself takes NO reserve, so a leg failing on a read/validation
    ///   between here and the write never leaves a pin.
    /// - CORPUS SENTINEL (`__corpus__@concepts`, F3(c)): EXEMPT from binding — a
    ///   `corpus:true` leg trust-gates the `repo_path` (decision enforced) but
    ///   neither BINDS nor MATCHES the per-artifact binding, else corpus +
    ///   real-artifact edits under ONE root would be mutually exclusive. Any
    ///   `Trusted` decision passes with `Ok(NoBind)`.
    async fn trust_gate(
        &self,
        path: &str,
        artifact: &ArtifactRef,
    ) -> Result<TofuPlan, GddToolError> {
        let canonical = canonicalize_for_trust(path)?;
        let requested = artifact.artifact_id.as_str();
        // ABSENT gate = fail-closed (`Unknown`); a wired gate answers the binding.
        let Some(gate) = self.trust() else {
            return Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: canonical.into_string(),
                decision: TrustDecision::Unknown,
            }));
        };
        // F3(c): corpus sentinel is binding-exempt (single-sourced vs the U2 ns).
        let is_corpus = artifact == &corpus_concept_namespace();
        match gate.binding(&canonical).await? {
            // Corpus: any Trusted decision passes, bound or not, never binds.
            TrustBinding::Trusted { .. } if is_corpus => Ok(TofuPlan::NoBind),
            TrustBinding::Trusted {
                bound_artifact: Some(bound),
                ..
            } if bound == requested => Ok(TofuPlan::NoBind),
            TrustBinding::Trusted {
                root,
                bound_artifact: Some(bound),
            } => Err(GddToolError::TrustBindingMismatch {
                root: root.into_string(),
                bound_artifact: bound,
                requested_artifact: requested.to_string(),
            }),
            // Trusted but UNBOUND → plan a reserve; the CAS fires in `reserve`
            // just before the write (S1), never here.
            TrustBinding::Trusted {
                root,
                bound_artifact: None,
            } => Ok(TofuPlan::Reservable(root)),
            TrustBinding::Denied => Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: canonical.into_string(),
                decision: TrustDecision::Denied,
            })),
            TrustBinding::Unknown => Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: canonical.into_string(),
                decision: TrustDecision::Unknown,
            })),
        }
    }

    /// S1 — executes a planned first-write TOFU RESERVE immediately BEFORE a leg's
    /// write. A [`TofuPlan::Reservable`] root is CAS-bound first-write-wins
    /// ([`TrustGate::bind_first_write`]): winning yields [`TofuReservation::Held`]
    /// (release on a failed write); LOSING the CAS re-reads and, if the winner
    /// pinned a DIFFERENT artifact, rejects LOUD PRE-mutation
    /// ([`GddToolError::TrustBindingMismatch`]) — the S1 committed-loser-mutation
    /// fix, a rival is refused before touching disk/graph. A same-artifact winner
    /// is idempotently fine. [`TofuPlan::NoBind`] → [`TofuReservation::Nothing`].
    async fn reserve(
        &self,
        plan: TofuPlan,
        artifact: &ArtifactRef,
    ) -> Result<TofuReservation, GddToolError> {
        let TofuPlan::Reservable(root) = plan else {
            return Ok(TofuReservation::Nothing);
        };
        // `Reservable` is returned only when trust_gate saw a wired gate.
        let Some(gate) = self.trust() else {
            return Ok(TofuReservation::Nothing);
        };
        let requested = artifact.artifact_id.as_str();
        if gate.bind_first_write(&root, requested).await? {
            return Ok(TofuReservation::Held(root)); // won the pre-write CAS
        }
        // Lost the CAS: the winner already pinned this root. A SAME-artifact winner
        // is idempotently fine; a DIFFERENT one is rejected LOUD HERE — before any
        // disk/graph mutation (the S1 counterexample fix).
        match gate.binding(&root).await? {
            TrustBinding::Trusted {
                bound_artifact: Some(bound),
                ..
            } if bound == requested => Ok(TofuReservation::Nothing),
            TrustBinding::Trusted {
                root,
                bound_artifact: Some(bound),
            } => Err(GddToolError::TrustBindingMismatch {
                root: root.into_string(),
                bound_artifact: bound,
                requested_artifact: requested.to_string(),
            }),
            // Root concurrently vanished/denied — nothing to enforce.
            _ => Ok(TofuReservation::Nothing),
        }
    }

    /// S1 — releases a HELD first-write reserve after a FAILED leg (best-effort):
    /// a clobber-safe conditional unbind ([`TrustGate::release_first_write`]) keyed
    /// on OUR artifact, so it clears the pre-write CAS pin ONLY if still ours,
    /// never clobbering a concurrent manual re-bind. Called on a leg's terminal
    /// write-failure path so the reserve does not linger; a
    /// [`TofuReservation::Nothing`] is a no-op. Best-effort by design: any driver
    /// error is DELIBERATELY swallowed — the leg's own error already propagates,
    /// and the un-released pin is to our OWN artifact (benign, reconcilable via
    /// explicit `trust_bind`), so surfacing a release error would only mask the
    /// real failure.
    async fn release_reservation(&self, reservation: &TofuReservation, artifact: &ArtifactRef) {
        let TofuReservation::Held(root) = reservation else {
            return;
        };
        let Some(gate) = self.trust() else {
            return;
        };
        // Swallow: best-effort residue cleanup on an already-failing path (see doc).
        let _ = gate
            .release_first_write(root, artifact.artifact_id.as_str())
            .await;
    }

    /// S1 — the UNIFIED post-reserve settle: on ANY failure of a leg's
    /// post-reserve body, best-effort releases EVERY held reserve then returns
    /// the outcome unchanged. Closes the release-policy asymmetry (sol NIT): the
    /// per-write explicit-match releases covered only the disk/graph-write arms,
    /// so a `?`-propagated READ failure (re-ingest `nodes` drain, `next_working`,
    /// a locator `ok_or_else`) between the reserve and success STRANDED the pin.
    /// Wrapping a leg's body in one `async {…}` and routing its `Result` through
    /// here makes every failure path — read or write — release identically.
    /// Best-effort by construction ([`Self::release_reservation`] swallows driver
    /// errors so a settle never masks the leg's own error).
    async fn settle_reservations<T>(
        &self,
        reservations: &[&TofuReservation],
        artifact: &ArtifactRef,
        outcome: Result<T, GddToolError>,
    ) -> Result<T, GddToolError> {
        if outcome.is_err() {
            for reservation in reservations {
                self.release_reservation(reservation, artifact).await;
            }
        }
        outcome
    }
}

/// Canonicalizes `path` to its real on-disk form (resolving symlinks + `..`)
/// for the DL-12 trust check. A create / move-destination leaf need not exist
/// yet: on `NotFound`, canonicalize the existing PARENT (which resolves every
/// symlink in the prefix — the escape vector) and re-attach the not-yet-present
/// final component. Any other IO failure — or a non-UTF-8 canonical path — is a
/// LOUD [`GddToolError::TrustPath`]; an unresolvable path is never trust-checked
/// against its raw (potentially symlinked) form.
fn canonicalize_for_trust(path: &str) -> Result<Utf8PathBuf, GddToolError> {
    let raw = std::path::Path::new(path);
    let real = match std::fs::canonicalize(raw) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = raw.parent().ok_or_else(|| GddToolError::TrustPath {
                path: path.to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no parent directory to anchor the trust check on",
                ),
            })?;
            let file = raw.file_name().ok_or_else(|| GddToolError::TrustPath {
                path: path.to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "path has no final component",
                ),
            })?;
            std::fs::canonicalize(parent)
                .map_err(|source| GddToolError::TrustPath {
                    path: path.to_string(),
                    source,
                })?
                .join(file)
        }
        Err(source) => {
            return Err(GddToolError::TrustPath {
                path: path.to_string(),
                source,
            });
        }
    };
    Utf8PathBuf::from_path_buf(real).map_err(|bad| GddToolError::TrustPath {
        path: bad.to_string_lossy().into_owned(),
        source: std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "canonical path is not valid UTF-8",
        ),
    })
}

/// Classifies a path to the graph file-node `kind` a whole-file leg mints:
/// Markdown/plain-text → `doc.File`, everything with a code/config grammar →
/// `code.File`. Uses bage's own total [`Lang::for_path`] so the split matches
/// the parse floor that will reingest the file's structure later (G3).
fn file_node_kind(path: &str) -> &'static str {
    if matches!(Lang::for_path(path), Lang::Markdown | Lang::Text) {
        "doc.File"
    } else {
        "code.File"
    }
}

/// The file node's `name`: the path's final component, or the whole path when
/// it has none.
fn file_node_name(path: &str) -> String {
    Utf8Path::new(path)
        .file_name()
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string())
}

/// Builds a whole-file [`Locator`] from a whole-file [`EditResult`] (the shape
/// bage returns for create / move-destination: `changed_start == 0`,
/// `changed_end == len`). Hash strings route their parse failure through
/// [`ReingestError`] so this crate keeps one hash-error path.
fn whole_file_locator_from(edit: &EditResult) -> Result<Locator, GddToolError> {
    let hh = |s: &str| HashHex::parse(s).map_err(|e| GddToolError::Reingest(e.into()));
    let locator = Locator {
        file_path: Utf8PathBuf::from(edit.path.as_str()),
        start_byte: edit.changed_start as u64,
        end_byte: edit.changed_end as u64,
        start_line: edit.new_start_line as u32,
        start_col: 0,
        end_line: edit.new_end_line as u32,
        end_col: 0,
        region_hash: hh(edit.new_region_hash.as_str())?,
        file_raw_hash: hh(edit.new_file_raw_hash.as_str())?,
        file_norm_hash: hh(edit.new_file_norm_hash.as_str())?,
    };
    locator
        .validate()
        .map_err(|e| GddToolError::Reingest(e.into()))?;
    Ok(locator)
}

/// Maps an [`Storage::advance_working_set`] failure into the tool's typed error:
/// a working-band CAS drift keeps its branchable [`GddToolError::WorkingAdvance`]
/// (`id` + `conflict` — incl. `AlreadyOpen` for an open-leg clobber the caller
/// re-resolves against), every other storage failure stays opaque
/// [`GddToolError::Storage`]. One place so the three legs that drive
/// `advance_working_set` (edit_region fold, create, move) branch identically.
///
/// [`Storage::advance_working_set`]: hylla_storage::Storage::advance_working_set
fn map_working_set_err(e: StorageError) -> GddToolError {
    match e {
        StorageError::WorkingAdvance { id, conflict } => {
            GddToolError::WorkingAdvance { id, conflict }
        }
        StorageError::WorkingEdgeAdvance {
            from,
            to,
            edge_family,
            relation_kind,
            conflict,
        } => GddToolError::WorkingEdge {
            from,
            to,
            edge_family,
            relation_kind,
            conflict,
        },
        other => GddToolError::Storage(other),
    }
}

/// A whole-file leg's [`GraphEditOutput`] over the minted/relocated node and
/// its whole-file [`EditResult`].
fn whole_file_output(node_id: NodeId, edit: &EditResult) -> GraphEditOutput {
    GraphEditOutput {
        node_id: node_id.to_string(),
        path: edit.path.clone(),
        changed_start: edit.changed_start as u64,
        changed_end: edit.changed_end as u64,
        new_region_hash: edit.new_region_hash.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ChangeSet, HashHex, Locator, Node as ModelNode, NodeCore, NodeId, NodeIdBuilder,
        SnapshotPredicate, SnapshotWindow,
    };
    use hylla_settings::{SettingsDb, TrustKind};
    use hylla_storage_libsql::LibsqlStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{ScopeBinding, TrustGate};

    /// A [`TrustGate`] that trusts the CANONICALIZED system temp dir, so every
    /// gdd test's `tempfile::tempdir()` path resolves `Trusted` through the T2
    /// gate (the trusted-repo pass-through, DL-1). Canonicalized on the STORED
    /// side too so the macOS `/var`→`/private/var` symlink matches the tool's
    /// own canonicalized query.
    async fn temp_trust() -> TrustGate {
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        let canon = std::fs::canonicalize(std::env::temp_dir()).expect("canonicalize temp dir");
        let utf8 = Utf8PathBuf::from_path_buf(canon).expect("utf8 temp dir");
        db.trust_set(&utf8, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("trust temp dir");
        TrustGate::new(db)
    }

    /// A [`TrustGate`] over an EMPTY trust table: every path resolves `Unknown`
    /// — the headless-agent refusal path (DL-1/DL-10).
    async fn empty_trust() -> TrustGate {
        TrustGate::new(SettingsDb::open_in_memory().await.expect("settings db"))
    }

    // A real bage-parity fixture: these hash literals were computed by
    // running bage's own `hashing::raw_hash`/`hashing::norm_hash` and
    // `region::hash_region` against SRC (see the scratch calc this build
    // unit ran) — not invented — so `Coordinator::apply_edit`'s live
    // region-resolution actually sees an `Exact` match, not a manufactured
    // pass.
    const SRC: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n";
    const REGION_HASH: &str = "b8319f66293ccfe6";
    const RAW_HASH: &str = "94efd0ddfbb3e95f";
    const NORM_HASH: &str = "94efd0ddfbb3e95f";
    const START_BYTE: u64 = 14;
    const END_BYTE: u64 = 25;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-gdd-fixture", "main").unwrap()
    }

    fn locator(path: &str) -> Locator {
        Locator {
            file_path: path.into(),
            start_byte: START_BYTE,
            end_byte: END_BYTE,
            start_line: 3,
            start_col: 0,
            end_line: 3,
            end_col: 0,
            region_hash: HashHex::parse(REGION_HASH).unwrap(),
            file_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
            file_norm_hash: HashHex::parse(NORM_HASH).unwrap(),
        }
    }

    fn node(id: NodeId, scope: Scope, path: &str, kind: &str) -> ModelNode {
        ModelNode {
            core: NodeCore {
                id,
                scope,
                kind: kind.into(),
                name: "a".into(),
                locator: Some(locator(path)),
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    async fn server_with(node: ModelNode, scope: Scope, binding: ScopeBinding) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![node],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        HyllaServer::new(binding, Arc::new(storage)).with_trust(temp_trust().await)
    }

    /// The load-bearing acceptance behavior: an `edit_region` edit
    /// prepares/commits through the tool AND the graph reflects it in the
    /// same call — the live file's bytes change, and the reingested node's
    /// locator carries the new region_hash.
    //
    // Every test in this module is prefixed `tools_gdd_` (a real, applies-
    // to-the-whole-module naming convention, not a per-test dodge): this
    // build unit's acceptance command is `cargo nextest run -p hylla-mcp
    // tools_gdd`, and the prefix is how that substring filter actually
    // selects EVERY test this module owns — including the out-of-scope
    // reject below — since nextest matches against `tools::gdd::tests::<fn>`
    // and the module path's `::` separators never spell the literal string
    // on their own.
    #[tokio::test]
    async fn tools_gdd_edit_region_prepares_commits_and_the_graph_reflects_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Seeded committed (band-0, `Snapshot::new(1)`); `apply` rejects a true
        // working row, so the row starts committed and the FIRST edit close+mints
        // its working successor (DL-71 first-edit leg).
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        let out = server
            .run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            })
            .await
            .expect("graph edit");

        assert_eq!(out.node_id, id.to_string());
        let live = std::fs::read_to_string(&path).unwrap();
        assert!(live.contains("func a() { return }"), "{live}");
        assert_ne!(
            out.new_region_hash, REGION_HASH,
            "region_hash actually changed"
        );

        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.core.locator.as_ref().unwrap().region_hash.as_str(),
            out.new_region_hash,
            "the graph's own locator reflects the landed edit"
        );
        // The committed row (band 0) takes the FIRST-EDIT leg: it closes at the
        // working band and mints its working successor working(1, 1) — never an
        // in-place mutation of committed content, never a committed mint.
        assert_eq!(
            updated.version.version_start,
            Snapshot::working(1, 1).unwrap()
        );
        assert!(updated.version.version_start.is_working());
    }

    /// DL-79 head-band unify (fork A) at the MCP LAYER: after `promote_working`
    /// advances committed HEAD to `committed(N+1)`, the NEXT GDD leg's
    /// `next_working` band PREDICTION (reads `artifacts.latest_version`) and
    /// storage's `advance_working` session-band ENFORCEMENT (reads the derived
    /// `artifact_head_committed_band`) MUST agree. Pre-fix promote moved only the
    /// derived head, leaving the column at band `N`, so the post-promote create
    /// below predicted `working(N, 1)` while storage enforced `N+1` →
    /// `SessionBandMismatch` BRICK. Storage-only green is insufficient — the brick
    /// surfaces through `next_working`, so this locks the fix at the MCP boundary.
    #[tokio::test]
    async fn tools_gdd_next_working_after_promote_mints_next_band_no_session_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Committed (band-0) seed; the first edit closes+mints working(1, 1).
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        // Session 1: first edit → working(1, 1).
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("first edit");

        // Commit band 1 → committed(2). DL-79: promote advances the artifacts
        // `latest_version` column (MCP next_working's band source) to committed(2)
        // IN-TXN, unifying it with the derived head promote already moves.
        let report = server
            .storage()
            .promote_working(hylla_storage::PromoteWorking {
                artifact: artifact.clone(),
                band: 1,
                version: None,
                label: None,
                git_hash: None,
            })
            .await
            .expect("promote band 1");
        assert_eq!(report.committed_snapshot, Snapshot::committed(2).unwrap());

        // Session 2: create a NEW file. next_working reads the column (now band 2)
        // and predicts working(2, 1); storage enforces the derived head band 2 —
        // they MATCH, so the create lands with NO SessionBandMismatch (pre-fix:
        // column band 1 → predicted working(1, 1) → typed SessionBandMismatch).
        let new_path = dir.path().join("new.go");
        let new_path_str = new_path.to_str().unwrap().to_string();
        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: new_path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect("post-promote create must not brick on SessionBandMismatch");

        let new_id = NodeIdBuilder::new(&artifact)
            .segment(new_path_str.as_str())
            .build();
        assert_eq!(out.node_id, new_id.to_string());
        let minted = server
            .storage()
            .get_node(&scope, &new_id)
            .await
            .expect("minted node");
        assert_eq!(
            minted.version.version_start,
            Snapshot::working(2, 1).unwrap(),
            "post-promote create mints the CURRENT band working(2, 1), never the retired band 1"
        );
    }

    /// G2 same-file cross-call serialization (SPEC §6.7.6.1): two edit_region
    /// calls racing the SAME node/file through ONE server (cloned handles
    /// share the one long-lived `Coordinator`) never interleave. bage's
    /// per-file lock (in the shared session) serializes their commits;
    /// whichever commits first lands, the loser re-resolves under the lock,
    /// finds its anchored region already rewritten, and hard-rejects — so
    /// EXACTLY one edit lands, the file is never a corrupt splice of both, and
    /// the graph advances exactly one version.
    ///
    /// The distinction G2 buys: a FRESH per-call session (the retired design)
    /// carries its own empty lock map, so both writers could splice against
    /// the same original bytes and clobber each other — the interleave this
    /// test forbids.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tools_gdd_concurrent_same_file_edit_regions_serialize_never_interleave() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Seeded committed (band 0); the winning edit close+mints the working
        // successor working(1, 1) via the DL-71 first-edit leg (`apply` rejects a
        // true working seed).
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        let edit = |text: &'static str| {
            let server = server.clone();
            let artifact = artifact.clone();
            let id = id.clone();
            tokio::spawn(async move {
                server
                    .run_graph_edit(GraphEditParams {
                        artifact_id: artifact.artifact_id.to_string(),
                        branch: artifact.branch.to_string(),
                        leg: GraphEditLeg::EditRegion {
                            node_id: id.to_string(),
                            new_text: text.into(),
                        },
                    })
                    .await
            })
        };

        let (ra, rb) = tokio::join!(edit("func a() { return 1 }"), edit("func a() { return 2 }"));
        let ra = ra.expect("task a joins");
        let rb = rb.expect("task b joins");

        let wins = [ra.is_ok(), rb.is_ok()]
            .into_iter()
            .filter(|ok| *ok)
            .count();
        assert_eq!(wins, 1, "exactly one edit lands; the other hard-rejects");

        // The loser is a TYPED hard reject: bage's per-file lock rejects the
        // re-resolve (`RegionConflict`) after the winner rewrote the region, or
        // — if it slipped past the file leg — the graph-leg WORKING-BAND CAS
        // catches the winner's advanced seq (`WorkingAdvance`). Never a silent
        // success that interleaved.
        let loser = if ra.is_err() { ra } else { rb };
        let err = loser.unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::RegionConflict { .. } | GddToolError::WorkingAdvance { .. }
            ),
            "loser is a typed serialization reject, got {err}"
        );

        // The file is exactly ONE winner's text, never a corrupt splice.
        let live = std::fs::read_to_string(&path).unwrap();
        let landed_one =
            live.contains("func a() { return 1 }") ^ live.contains("func a() { return 2 }");
        assert!(landed_one, "file holds exactly one winner's bytes: {live}");

        // The graph advanced exactly one version — a single winning commit
        // close+minted the committed row's working successor working(1, 1).
        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.version.version_start,
            Snapshot::working(1, 1).unwrap()
        );
    }

    /// SPEC §1.1.16: a write targeting a `kind` outside the caller's scope
    /// binding is rejected as `out-of-scope-write`, and neither the file nor
    /// the graph is touched.
    #[tokio::test]
    async fn tools_gdd_edit_region_rejects_an_out_of_scope_kind_and_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from("code.Function")]);
        let server = server_with(n, scope.clone(), binding).await;

        let err = server
            .run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            })
            .await
            .expect_err("out-of-scope write must be rejected");

        assert!(
            matches!(err, GddToolError::Scope(McpError::OutOfScopeWrite { .. })),
            "{err}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            SRC,
            "the untouched live file is preserved"
        );
        let unchanged = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            unchanged.version.version_start,
            Snapshot::new(1),
            "no reingest happened"
        );
    }

    /// A graph-empty server (no seeded node) for the whole-file legs, which
    /// mint / query their own nodes.
    async fn empty_server(binding: ScopeBinding) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(binding, Arc::new(storage)).with_trust(temp_trust().await)
    }

    fn params(artifact: &ArtifactRef, leg: GraphEditLeg) -> GraphEditParams {
        GraphEditParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            leg,
        }
    }

    /// Runs a `create_file` leg and returns the minted node id, so the
    /// delete/move tests can start from a real graphed-and-on-disk file
    /// instead of a hand-built fixture.
    async fn create(server: &HyllaServer, artifact: &ArtifactRef, path: &str, content: &str) {
        server
            .run_graph_edit(params(
                artifact,
                GraphEditLeg::CreateFile {
                    path: path.to_string(),
                    content: content.to_string(),
                },
            ))
            .await
            .expect("create leg");
    }

    /// `create_file` lands the new bytes on disk AND mints a whole-file graph
    /// node (kind classified from the path) in the same call — opened at the
    /// mid-session WORKING band `working(head_band, 1)` (DL-9/DL-11), so it is
    /// VISIBLE at HEAD yet is NOT a committed mint.
    #[tokio::test]
    async fn tools_gdd_create_file_lands_bytes_and_mints_a_file_node() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect("create leg");

        assert_eq!(std::fs::read_to_string(&path).unwrap(), SRC, "bytes landed");

        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert_eq!(out.node_id, id.to_string());
        let minted = server
            .storage()
            .get_node(&scope, &id)
            .await
            .expect("minted node");
        assert_eq!(minted.core.kind.as_str(), "code.File");
        assert_eq!(minted.core.name.as_str(), "new.go");
        assert_eq!(
            minted.core.locator.as_ref().unwrap().file_path.as_str(),
            path_str,
            "the minted file node points at the created file"
        );
        // No artifact row exists → head_band 0, CLAMPED to band 1 (DL-70 r6) →
        // the create opens at the mid-session WORKING band `working(1, 1)`, NOT
        // a committed mint (DL-9/DL-11) and NOT band-0 legacy-committed content.
        assert_eq!(
            minted.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "fresh-corpus create opens at working(1, 1)"
        );
        assert!(
            minted.version.version_start.is_working(),
            "the create is a WORKING-band snapshot, never a committed mint"
        );
        assert!(minted.version.is_open(), "the created node is open at HEAD");
    }

    /// `create_file` is scope-gated on the minted kind BEFORE any write: a
    /// denied kind rejects `out-of-scope-write` and the file is never created.
    #[tokio::test]
    async fn tools_gdd_create_file_rejects_an_out_of_scope_kind_and_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from("code.File")]);
        let server = empty_server(binding).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str,
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect_err("out-of-scope create must reject");

        assert!(
            matches!(err, GddToolError::Scope(McpError::OutOfScopeWrite { .. })),
            "{err}"
        );
        assert!(!path.exists(), "no file was created");
    }

    /// A server whose artifact HEAD sits at `committed(1)` (an ingest ran), so
    /// `head_band == 1` — the common post-ingest state where `apply`'s V7
    /// committed-only guard TYPED-REJECTS a working-band mint. Whole-file
    /// create/move legs must route their working-band writes through
    /// `advance_working_set` (the `Open` op), never `apply`, to survive here.
    async fn server_after_ingest(binding: ScopeBinding) -> (HyllaServer, LibsqlStorage) {
        use hylla_storage::ArtifactMeta;
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .upsert_artifact(
                &artifact(),
                &ArtifactMeta {
                    display_name: "fixture".into(),
                    latest_version: Snapshot::committed(1).unwrap(),
                },
            )
            .await
            .expect("artifact HEAD at committed(1)");
        let server =
            HyllaServer::new(binding, Arc::new(storage.clone())).with_trust(temp_trust().await);
        (server, storage)
    }

    /// THE core fix: `create_file` AFTER an ingest (artifact head band 1) is NOT
    /// structurally rejected. The node OPENs at `working(1, 1)` — a working-band
    /// mint `apply`'s V7 guard would reject — via the `Open` op, and disk + graph
    /// stay consistent (bytes on disk, an open HEAD node pointing at them).
    #[tokio::test]
    async fn tools_gdd_create_file_after_ingest_opens_working_band_not_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect("create-after-ingest must NOT be structurally rejected");

        assert_eq!(std::fs::read_to_string(&path).unwrap(), SRC, "bytes landed");
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert_eq!(out.node_id, id.to_string());
        let minted = server
            .storage()
            .get_node(&scope, &id)
            .await
            .expect("minted node open at HEAD");
        // Opens at working(head_band=1, 1) — the working-band mint apply() rejects.
        assert_eq!(
            minted.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "create-after-ingest opens working(1, 1)"
        );
        assert!(
            minted.version.version_start.is_working() && minted.version.is_open(),
            "an OPEN working-band node, never a committed mint"
        );
        assert_eq!(
            minted.core.locator.as_ref().unwrap().file_path.as_str(),
            path_str,
            "the minted node points at the created file"
        );
    }

    /// `move_file` AFTER an ingest: the source (an ingested committed node) is
    /// relocated and the DESTINATION OPENs at `working(1, 1)` in the current
    /// committed band via the `Open` op — the whole fold (source Close + dest
    /// Open) rides `advance_working_set`, never `apply`'s committed-only path.
    #[tokio::test]
    async fn tools_gdd_move_file_after_ingest_dest_opens_working_band() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("old.go");
        let to = dir.path().join("new.go");
        std::fs::write(&from, SRC).unwrap();
        let from_str = from.to_str().unwrap().to_string();
        let to_str = to.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from_id = NodeIdBuilder::new(&artifact)
            .segment(from_str.as_str())
            .build();

        // Seed the source as a COMMITTED (ingested) file node at committed(1)
        // whose locator anchors SRC's real hashes (RAW_HASH), + head band 1.
        let (server, storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        let mut seeded = node(from_id.clone(), scope.clone(), &from_str, "code.File");
        seeded.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![seeded],
                edges: Vec::new(),
            })
            .await
            .expect("seed committed source node");

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: from_str,
                    to: to_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("move-after-ingest must NOT be structurally rejected");

        assert!(!from.exists(), "source unlinked");
        assert_eq!(
            std::fs::read_to_string(&to).unwrap(),
            SRC,
            "bytes relocated"
        );
        let to_id = NodeIdBuilder::new(&artifact)
            .segment(to_str.as_str())
            .build();
        assert_eq!(out.node_id, to_id.to_string());
        let dest = server
            .storage()
            .get_node(&scope, &to_id)
            .await
            .expect("destination node open at HEAD");
        assert_eq!(
            dest.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "dest opens working(1, 1) in the committed head band"
        );
        assert!(dest.version.version_start.is_working() && dest.version.is_open());
        // Source window closed — invisible at HEAD.
        assert!(
            matches!(
                server.storage().get_node(&scope, &from_id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "source node window closed"
        );
    }

    /// `create_file` then `edit_region` AFTER an ingest keeps the file in the
    /// WORKING band throughout: the create OPENs at `working(1, 1)`, the edit
    /// advances it IN PLACE to `working(1, 2)` — never a committed mint mid
    /// session (`hylla_gdd_commit` re-stamps the band later).
    #[tokio::test]
    async fn tools_gdd_create_then_edit_after_ingest_stays_in_working_band() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        let created = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            created.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "create opens working(1, 1) after ingest"
        );

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit the created whole-file node");

        let edited = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            edited.version.version_start.is_working(),
            "the file stays in the working band after the edit"
        );
        assert_eq!(
            edited.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "edit advances the created node IN PLACE to working(1, 2)"
        );
    }

    /// V7 divergence safety: a `create_file` whose graph identity ALREADY has an
    /// open row (a divergent state — an open node with no file on disk) is
    /// rejected BEFORE bage writes any bytes, so the reject leaves NO stranded
    /// disk bytes. The pre-check forecloses the F2 disk/graph divergence the old
    /// disk-first-then-`apply`-reject path created.
    #[tokio::test]
    async fn tools_gdd_create_over_open_identity_rejects_leaving_no_stranded_disk_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        // A graph node is already OPEN at this identity, yet no file exists on
        // disk — the exact divergence a graph-write reject must not deepen.
        let existing = node(id.clone(), scope.clone(), &path_str, "code.File");
        let server = server_with(existing, scope.clone(), ScopeBinding::unrestricted()).await;
        assert!(!path.exists(), "precondition: no file on disk");

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect_err("create over an open identity must reject");
        assert!(matches!(err, GddToolError::Exists { .. }), "{err}");
        // No stranded disk bytes: the reject aborted before the disk mutation.
        assert!(!path.exists(), "no file written before the graph reject");
        // The pre-existing node is byte-intact.
        let unchanged = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(unchanged.version.version_start, Snapshot::new(1));
    }

    /// `delete_file` with a raw_hash the live bytes do NOT match is a hard
    /// drift reject: neither the file nor its graph node is touched.
    #[tokio::test]
    async fn tools_gdd_delete_file_with_stale_hash_hard_rejects_touching_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        create(&server, &artifact, &path_str, SRC).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    // A well-formed 16-hex digest the live bytes cannot hash to.
                    expected_raw_hash: "0000000000000000".into(),
                },
            ))
            .await
            .expect_err("stale-hash delete must reject");

        assert!(matches!(err, GddToolError::Drift { .. }), "{err}");
        assert!(path.exists(), "the file was NOT unlinked");
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert!(
            server.storage().get_node(&scope, &id).await.is_ok(),
            "the graph node is still open"
        );
    }

    /// THE G-sweep fix: `delete_file` AFTER an ingest of a node CREATED THIS
    /// SESSION (open row at `working(1, 1)`, the class `apply`'s V7 committed-only
    /// guard REJECTS) closes cleanly via the working-band `Close` fold — the file
    /// is unlinked and the node's window closes at `working(1, 2)` with no
    /// successor row. Before the fix this delete drove `apply`, which typed-
    /// rejected the working-band close AFTER the disk unlink → file gone, node
    /// left open at HEAD (F2 disk/graph divergence).
    #[tokio::test]
    async fn tools_gdd_delete_after_ingest_of_created_node_closes_via_working_band() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        assert_eq!(
            server
                .storage()
                .get_node(&scope, &id)
                .await
                .unwrap()
                .version
                .version_start,
            Snapshot::working(1, 1).unwrap(),
            "created-after-ingest node opens working(1, 1)"
        );

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete of a created-this-session working-band node must close cleanly");

        assert!(!path.exists(), "file unlinked on graph success");
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "node gone at HEAD"
        );
        // Closed at working(1, 2) — resolvable at its create as_of working(1, 1).
        let at: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed = at
            .iter()
            .find(|n| n.core.id == id)
            .expect("deleted created node still resolvable at its create as_of");
        assert_eq!(
            closed.version.version_end,
            Some(Snapshot::working(1, 2).unwrap()),
            "window closed at working(1, 2), no successor row (DL-11)"
        );
    }

    /// The falsifier's create→edit→delete-after-ingest e2e: EVERY leg stays in
    /// the WORKING band and NONE is rejected by `apply`'s V7 committed-only guard.
    /// create opens `working(1, 1)`; edit advances it IN PLACE to `working(1, 2)`;
    /// delete closes that working row at `working(1, 3)` (file unlinked). The
    /// whole chain lives in the working band until `hylla_gdd_commit` re-stamps it.
    #[tokio::test]
    async fn tools_gdd_create_edit_delete_after_ingest_all_working_band() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit the created node after ingest, working band");

        let edited = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            edited.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "edit advances the created node IN PLACE to working(1, 2)"
        );
        // Delete drift-gates on the CURRENT live hash the edit rewrote.
        let raw = edited
            .core
            .locator
            .as_ref()
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("delete after edit, working band, NO apply-guard reject");

        assert!(!path.exists(), "file unlinked");
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "node gone at HEAD after the working-band delete"
        );
        // Closed at working(1, 3), resolvable at its post-edit as_of working(1, 2).
        let at: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 2).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed = at
            .iter()
            .find(|n| n.core.id == id)
            .expect("deleted node resolvable at its post-edit as_of");
        assert_eq!(
            closed.version.version_end,
            Some(Snapshot::working(1, 3).unwrap()),
            "edited-then-deleted node closes at working(1, 3)"
        );
    }

    /// Full mid-session lifecycle AFTER an ingest — create→edit→delete then a
    /// fresh create→move — every leg a WORKING-band write through the primitive,
    /// none rejected by `apply`'s V7 guard. Proves the whole GDD file-op surface
    /// (not just delete) is guard-safe once the artifact has committed history.
    #[tokio::test]
    async fn tools_gdd_full_session_create_edit_delete_move_after_ingest_no_apply_reject() {
        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("f1.go");
        let f2 = dir.path().join("f2.go");
        let f3 = dir.path().join("f3.go");
        let f1_str = f1.to_str().unwrap().to_string();
        let f2_str = f2.to_str().unwrap().to_string();
        let f3_str = f3.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;

        let f1_id = NodeIdBuilder::new(&artifact)
            .segment(f1_str.as_str())
            .build();
        let f3_id = NodeIdBuilder::new(&artifact)
            .segment(f3_str.as_str())
            .build();

        // create f1 → working(1, 1); edit f1 → working(1, 2); delete f1.
        create(&server, &artifact, &f1_str, SRC).await;
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: f1_id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit f1");
        let raw_f1 = server
            .storage()
            .get_node(&scope, &f1_id)
            .await
            .unwrap()
            .core
            .locator
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: f1_str.clone(),
                    expected_raw_hash: raw_f1,
                },
            ))
            .await
            .expect("delete f1 (working band)");
        assert!(!f1.exists());
        assert!(matches!(
            server.storage().get_node(&scope, &f1_id).await,
            Err(StorageError::NodeNotFound { .. })
        ));

        // create f2 → working(1, 1); move f2 → f3 (dest opens working(1, 2)).
        create(&server, &artifact, &f2_str, SRC).await;
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: f2_str.clone(),
                    to: f3_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("move f2 → f3 (working band)");

        assert!(!f2.exists(), "move source unlinked");
        assert_eq!(
            std::fs::read_to_string(&f3).unwrap(),
            SRC,
            "bytes relocated"
        );
        let dest = server.storage().get_node(&scope, &f3_id).await.unwrap();
        assert_eq!(
            dest.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "move destination opens working(1, 2) in the committed head band"
        );
        assert!(dest.version.version_start.is_working() && dest.version.is_open());
    }

    /// Divergence invariant under a delete racing a same-file edit: whatever the
    /// outcome, the file's on-disk presence EQUALS the node's open-at-HEAD state —
    /// never a stranded unlink with an orphaned open node, and never a closed node
    /// with the bytes still on disk. The graph close runs BEFORE the disk unlink,
    /// so a rejected delete graph-write (the edit won the working-band CAS, or the
    /// edit changed the bytes so the drift gate rejects) leaves the file PRESENT
    /// and the node OPEN; a winning delete closes the node THEN unlinks. The
    /// invariant holds regardless of which leg wins, so the assertion is
    /// race-outcome-independent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tools_gdd_delete_racing_edit_never_diverges() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // node open working(0, 1)

        let del = {
            let server = server.clone();
            let artifact = artifact.clone();
            let path_str = path_str.clone();
            tokio::spawn(async move {
                server
                    .run_graph_edit(params(
                        &artifact,
                        GraphEditLeg::DeleteFile {
                            path: path_str,
                            expected_raw_hash: RAW_HASH.to_string(),
                        },
                    ))
                    .await
            })
        };
        let edt = {
            let server = server.clone();
            let artifact = artifact.clone();
            let id = id.clone();
            tokio::spawn(async move {
                server
                    .run_graph_edit(params(
                        &artifact,
                        GraphEditLeg::EditRegion {
                            node_id: id.to_string(),
                            new_text: "package main\n\nfunc a() { _ = 1 }\n\nfunc b() {}\n".into(),
                        },
                    ))
                    .await
            })
        };
        let (_d, _e) = tokio::join!(del, edt);

        // The anti-divergence invariant: bytes-present iff node-open. No stranded
        // state on either the winning or the rejected path.
        let file_present = path.exists();
        let node_open = server.storage().get_node(&scope, &id).await.is_ok();
        assert_eq!(
            file_present, node_open,
            "delete/edit race left divergence: file_present={file_present} node_open={node_open}"
        );
    }

    /// `delete_file` with the matching raw_hash unlinks the file AND closes its
    /// graph node's version window at a WORKING snapshot with NO successor row
    /// (DL-11): the deletion is VISIBLE at HEAD (no open HEAD row survives) yet
    /// the node stays readable at the prior COMMITTED `as_of` it was ingested
    /// at — a mid-session working deletion, NEVER a committed mint.
    ///
    /// Seeds a COMMITTED (ingested) node at `committed(1)` — bytes on disk hash
    /// to [`RAW_HASH`], the drift gate's expected value — so the close is
    /// forward off a real committed row, the case the working-band ruling
    /// targets (a created-then-deleted working node never had a committed span).
    #[tokio::test]
    async fn tools_gdd_delete_file_unlinks_and_closes_the_node_window() {
        use futures::StreamExt as _;
        use hylla_storage::ArtifactMeta;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();

        // Seed as a committed(1) ingested node + artifact HEAD at committed(1),
        // so head_band == 1 and the delete closes forward at working(1, 1).
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let mut seeded = node(id.clone(), scope.clone(), &path_str, "code.File");
        seeded.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![seeded],
                edges: Vec::new(),
            })
            .await
            .expect("seed committed node");
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".into(),
                    latest_version: Snapshot::committed(1).unwrap(),
                },
            )
            .await
            .expect("artifact HEAD at committed(1)");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete leg");

        assert!(!path.exists(), "the file was unlinked");
        // Gone at HEAD: the closed working window leaves no open HEAD row.
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "the file node's window is closed — no open HEAD row (DL-11)"
        );
        // Still present at the prior committed as_of: the window closed at
        // working(1, 1) so it still CONTAINS committed(1).
        let as_of: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let historical = as_of
            .iter()
            .find(|n| n.core.id == id)
            .expect("deleted node still visible at prior committed as_of");
        assert_eq!(
            historical.version.version_start,
            Snapshot::committed(1).unwrap()
        );
        assert_eq!(
            historical.version.version_end,
            Some(Snapshot::working(1, 1).unwrap()),
            "window closed at the WORKING band with no successor row (DL-11)"
        );
    }

    /// `move_file` relocates the bytes unchanged AND reflects the move in the
    /// graph in the same call: the source node's window CLOSES at a WORKING
    /// snapshot and a fresh whole-file node OPENS at the destination at that
    /// SAME working snapshot (DL-9) — a mid-session relocate, never a committed
    /// mint. Source created at `working(1, 1)`, so the move lands at
    /// `working(1, 2)`.
    #[tokio::test]
    async fn tools_gdd_move_file_relocates_bytes_and_reflects_in_graph() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("old.go");
        let to = dir.path().join("new.go");
        let from_str = from.to_str().unwrap().to_string();
        let to_str = to.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        create(&server, &artifact, &from_str, SRC).await;

        let from_id = NodeIdBuilder::new(&artifact)
            .segment(from_str.as_str())
            .build();
        let raw = server
            .storage()
            .get_node(&scope, &from_id)
            .await
            .unwrap()
            .core
            .locator
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: from_str,
                    to: to_str.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("move leg");

        assert!(!from.exists(), "source unlinked");
        assert_eq!(
            std::fs::read_to_string(&to).unwrap(),
            SRC,
            "bytes relocated"
        );

        let to_id = NodeIdBuilder::new(&artifact)
            .segment(to_str.as_str())
            .build();
        assert_eq!(out.node_id, to_id.to_string());
        assert!(
            matches!(
                server.storage().get_node(&scope, &from_id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "source node window closed — no open HEAD row"
        );
        let dest = server
            .storage()
            .get_node(&scope, &to_id)
            .await
            .expect("destination node opened");
        assert_eq!(dest.core.locator.unwrap().file_path.as_str(), to_str);
        // Old id CLOSED working, new id OPEN working — one shared working
        // snapshot working(1, 2) (source created at working(1, 1)), never a
        // committed mint (DL-9).
        assert_eq!(
            dest.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "destination opens at the shared working snapshot"
        );
        assert!(
            dest.version.version_start.is_working() && dest.version.is_open(),
            "destination is an OPEN working-band node"
        );
        // The source's closed window still resolves at its working as_of, ending
        // exactly at the shared move snapshot.
        let as_of: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed_src = as_of
            .iter()
            .find(|n| n.core.id == from_id)
            .expect("source visible at its working as_of");
        assert_eq!(
            closed_src.version.version_end,
            Some(Snapshot::working(1, 2).unwrap()),
            "source closed at the shared working snapshot"
        );
    }

    /// Committed-HEAD-axis invariant (V2b-2, supersedes the G3-R3 "past the
    /// artifact HEAD" mint): `edit_region` never consults the committed ARTIFACT
    /// HEAD. The new working snapshot's band comes from the EDITED ROW's own band
    /// (clamped `>= 1`, DL-71 `derive_new_snapshot`), NOT the artifact head — so a
    /// committed row seeded at `working(0, 10)` (a legacy band-0 committed value,
    /// seq irrelevant) first-edits to `working(1, 1)`, band 1, regardless of the
    /// committed HEAD sitting at `committed(11)` on the orthogonal band axis. The
    /// old forward-only-past-HEAD mint is dead: working seqs live BELOW committed
    /// band+1 by construction, so a later ingest run's `as_of` is never leaked
    /// into.
    #[tokio::test]
    async fn tools_gdd_edit_region_advances_working_band_ignoring_committed_head() {
        use hylla_storage::ArtifactMeta;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Committed row seeded at working(0, 10) (legacy band-0 committed value 10
        // — `apply` accepts it; the single-source predicate reads it as committed).
        // A later committed HEAD sits at committed(11) on the ORTHOGONAL band axis
        // — it must NOT be consulted for the working successor's band.
        let mut n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        n.version = SnapshotWindow::open(Snapshot::working(0, 10).unwrap());
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;
        server
            .storage()
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".into(),
                    latest_version: Snapshot::committed(11).unwrap(),
                },
            )
            .await
            .expect("committed HEAD at band 11");

        server
            .run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            })
            .await
            .expect("edit lands");

        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "first-edit successor in the row's OWN band (0 -> clamp 1), committed HEAD ignored"
        );
    }

    /// G3-R1 + G3-R2 regression at the TOOL level, on a REAL nested-decl
    /// fixture (Rust impl containing a method, locators minted by the same
    /// `hylla-ingest` parser ingest uses):
    ///
    /// 1. editing the INNER method must succeed (the enclosing impl node used
    ///    to hard-reject the fold is gone) and recompute the ENCLOSING node's
    ///    `region_hash`, so
    /// 2. a SECOND `edit_region` on the ENCLOSING impl node resolves `Exact`
    ///    and lands (used to `RegionConflict`), with its CONTAINED method
    ///    node RE-INGESTED (not `AmbiguousOverlap`-rejected) and every file
    ///    node's `file_raw_hash` consistent with the live bytes.
    #[tokio::test]
    async fn tools_gdd_edit_region_handles_enclosing_and_contained_nested_decls() {
        const RS_SRC: &str =
            "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib.rs");
        std::fs::write(&path, RS_SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        // Mint nodes from the SAME parse ingest would produce — real bage
        // blocks with real locators, not hand-typed hashes.
        let parsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("parse fixture");
        let impl_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "impl_item")
            .expect("impl block");
        let m_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "function_item")
            .expect("method block");

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let impl_id = NodeIdBuilder::new(&artifact).segment("lib.rs/impl").build();
        let m_id = NodeIdBuilder::new(&artifact).segment("lib.rs/m").build();
        let mk = |id: &NodeId, block: &hylla_ingest::ParsedBlock| ModelNode {
            core: NodeCore {
                id: id.clone(),
                scope: scope.clone(),
                kind: format!("code.{}", block.kind).into(),
                name: if block.name.is_empty() {
                    "anonymous".into()
                } else {
                    block.name.as_str().into()
                },
                locator: Some(block.locator.clone()),
                content: None,
                veracity: None,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        };

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![mk(&impl_id, impl_block), mk(&m_id, m_block)],
                edges: Vec::new(),
            })
            .await
            .expect("seed impl + method nodes");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        let edit = |node_id: String, new_text: &str| {
            server.run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id,
                    new_text: new_text.into(),
                },
            })
        };

        // (1) Inner edit: the enclosing impl node no longer breaks the fold.
        edit(m_id.to_string(), "fn m(&self) -> i32 {\n        2\n    }")
            .await
            .expect("inner edit folds with an enclosing ancestor present");

        // (2) THE regression: editing the ENCLOSING impl now resolves Exact
        // (recomputed hash), and its CONTAINED method is re-ingested.
        edit(
            impl_id.to_string(),
            "impl S {\n    fn m(&self) -> i32 {\n        3\n    }\n}",
        )
        .await
        .expect("enclosing edit resolves Exact; contained child re-ingested");

        // Contained method node was REFRESHED against the live bytes...
        let live = std::fs::read_to_string(&path).unwrap();
        assert!(live.contains("        3"), "{live}");
        let reparsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("re-parse live file");
        let m_after = server.storage().get_node(&scope, &m_id).await.unwrap();
        let m_loc = m_after.core.locator.unwrap();
        let live_m = reparsed
            .blocks
            .iter()
            .find(|b| b.kind == "function_item")
            .unwrap();
        assert_eq!(m_loc.start_byte, live_m.locator.start_byte, "live span");
        assert_eq!(m_loc.region_hash, live_m.locator.region_hash, "live hash");

        // ...and file_raw_hash is consistent across ALL file nodes post-edit.
        let impl_after = server.storage().get_node(&scope, &impl_id).await.unwrap();
        let impl_loc = impl_after.core.locator.unwrap();
        assert_eq!(impl_loc.file_raw_hash, reparsed.file_raw_hash);
        assert_eq!(m_loc.file_raw_hash, reparsed.file_raw_hash);
        assert_eq!(
            impl_after.version.version_start, m_after.version.version_start,
            "one atomic intersection batch"
        );
    }

    /// DL-5(c) at the tool level: THREE sequential `edit_region` calls on the
    /// SAME region. The seeded committed row (band 0) close+mints its working
    /// successor working(1,1) on the FIRST edit (DL-71 first-edit leg), then the
    /// two later edits advance that OPEN working row IN PLACE working(1,1)→(1,2)→
    /// (1,3). The open-row count stays 1 throughout; the later edits mint NO
    /// history — an `as_of` read at each in-place-passed working seq ((1,1),(1,2))
    /// finds the node ABSENT, proving those advances never closed+inserted.
    #[tokio::test]
    async fn tools_gdd_three_sequential_edits_advance_in_place_row_count_one() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Seeded committed (band-0 `Snapshot::new(1)`); `apply` rejects a true
        // working seed, so the row starts committed and the first edit close+mints
        // its working successor working(1, 1) (DL-71 first-edit leg).
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        for (i, text) in [
            "func a() { return 1 }",
            "func a() { return 2 }",
            "func a() { return 3 }",
        ]
        .into_iter()
        .enumerate()
        {
            server
                .run_graph_edit(params(
                    &artifact,
                    GraphEditLeg::EditRegion {
                        node_id: id.to_string(),
                        new_text: text.into(),
                    },
                ))
                .await
                .expect("edit lands");

            let updated = server.storage().get_node(&scope, &id).await.unwrap();
            // Edit 0 (i=0) first-edits committed -> working(1,1); edits 1,2 advance
            // that working row in place -> working(1,2), working(1,3).
            assert_eq!(
                updated.version.version_start,
                Snapshot::working(1, i as i64 + 1).unwrap(),
                "first edit close+mints working(1,1); later edits advance in place"
            );
            // Exactly ONE open row for the file — no per-edit history growth.
            let open: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    file_path: Some(Utf8PathBuf::from(path_str.clone())),
                    ..Default::default()
                })
                .map(|r| r.expect("row"))
                .collect()
                .await;
            assert_eq!(open.len(), 1, "row count stays 1 across edits");
        }

        // Each working seq the OPEN row passed THROUGH in place ((1,1),(1,2) — it
        // now sits at (1,3)) left NO persisted row: had an in-place edit instead
        // done a close+insert, an `as_of` at that seq would resolve the node.
        for seq in 1..=2 {
            let at: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, seq).unwrap())),
                    ..Default::default()
                })
                .map(|r| r.expect("row"))
                .collect()
                .await;
            assert!(
                at.iter().all(|node| node.core.id != id),
                "no history row persisted at working(1, {seq}) — in-place UPDATE"
            );
        }
    }

    /// A file of FIVE committed sibling decls edited 3× keeps each sibling at ONE
    /// open row — the "one open row per identity" invariant is band-wide, not just
    /// the edited node (DL-5(c)). Editing `a` shifts `b`..`e` each time; on the
    /// FIRST edit every sibling first-edits its committed row to working(1,1)
    /// (DL-71), then the two later edits advance each in place, so after three
    /// edits every node sits at a single open working row at working(1, 3), five
    /// open rows total.
    #[tokio::test]
    async fn tools_gdd_editing_one_of_five_siblings_thrice_keeps_each_at_one_row() {
        use futures::StreamExt as _;

        const SRC5: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n\nfunc c() {}\n\nfunc d() {}\n\nfunc e() {}\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC5).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        // Mint one node per parsed function decl — real bage blocks/locators.
        let parsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("parse fixture");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let funcs: Vec<(NodeId, &hylla_ingest::ParsedBlock)> = parsed
            .blocks
            .iter()
            .filter(|b| b.kind == "function_declaration")
            .map(|b| {
                (
                    NodeIdBuilder::new(&artifact)
                        .segment(format!("main.go/{}", b.name))
                        .build(),
                    b,
                )
            })
            .collect();
        assert_eq!(funcs.len(), 5, "five sibling decls seeded");
        let a_id = funcs
            .iter()
            .find(|(_, b)| b.name == "a")
            .map(|(id, _)| id.clone())
            .expect("func a");

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let seed: Vec<ModelNode> = funcs
            .iter()
            .map(|(id, b)| ModelNode {
                core: NodeCore {
                    id: id.clone(),
                    scope: scope.clone(),
                    kind: format!("code.{}", b.kind).into(),
                    name: b.name.as_str().into(),
                    locator: Some(b.locator.clone()),
                    content: None,
                    veracity: None,
                },
                // Committed seed (band-0 legacy value 1 == `Snapshot::new(1)`);
                // `apply` accepts it, and the first edit close+mints working(1,1).
                version: SnapshotWindow::open(Snapshot::working(0, 1).unwrap()),
                enrichment: None,
            })
            .collect();
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: seed,
                edges: Vec::new(),
            })
            .await
            .expect("seed five siblings");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        for text in ["func a() { return 1 }", "func a() { _ = 2 }", "func a() {}"] {
            server
                .run_graph_edit(params(
                    &artifact,
                    GraphEditLeg::EditRegion {
                        node_id: a_id.to_string(),
                        new_text: text.into(),
                    },
                ))
                .await
                .expect("edit lands");
        }

        // Every sibling ends at a SINGLE open working row at working(1, 3) (a
        // first-edit to working(1,1) + two in-place advances); five open rows total.
        let open: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                file_path: Some(Utf8PathBuf::from(path_str.clone())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        assert_eq!(
            open.len(),
            5,
            "one open row per sibling — no history growth"
        );
        for (id, _) in &funcs {
            let n = server.storage().get_node(&scope, id).await.unwrap();
            assert_eq!(
                n.version.version_start,
                Snapshot::working(1, 3).unwrap(),
                "sibling {id} first-edited then advanced in place to working(1, 3)"
            );
        }
    }

    /// Edit + contained-child delete in ONE intersection fold, applied
    /// ATOMICALLY (DL-11): emptying `impl S {}` deletes method `m`, so `m`'s
    /// window CLOSES at the working band (invisible at HEAD, still resolvable at
    /// its prior `as_of`) while the enclosing `impl` advances IN PLACE — both in
    /// one `advance_working_set` transaction, so either both land or neither.
    #[tokio::test]
    async fn tools_gdd_edit_deleting_a_child_closes_it_at_working_atomically() {
        use futures::StreamExt as _;

        const RS_SRC: &str =
            "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib.rs");
        std::fs::write(&path, RS_SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let parsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("parse fixture");
        let impl_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "impl_item")
            .expect("impl block");
        let m_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "function_item")
            .expect("method block");

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let impl_id = NodeIdBuilder::new(&artifact).segment("lib.rs/impl").build();
        let m_id = NodeIdBuilder::new(&artifact).segment("lib.rs/m").build();
        let mk = |id: &NodeId, block: &hylla_ingest::ParsedBlock| ModelNode {
            core: NodeCore {
                id: id.clone(),
                scope: scope.clone(),
                kind: format!("code.{}", block.kind).into(),
                name: block.name.as_str().into(),
                locator: Some(block.locator.clone()),
                content: None,
                veracity: None,
            },
            // Committed seed (band-0 legacy value 1 == `Snapshot::new(1)`); `apply`
            // accepts it. The fold first-edits the impl to working(1,1) and closes
            // the deleted child at that same working snapshot.
            version: SnapshotWindow::open(Snapshot::working(0, 1).unwrap()),
            enrichment: None,
        };
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![mk(&impl_id, impl_block), mk(&m_id, m_block)],
                edges: Vec::new(),
            })
            .await
            .expect("seed impl + method");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: impl_id.to_string(),
                    new_text: "impl S {}".into(),
                },
            ))
            .await
            .expect("edit+delete fold lands");

        // The enclosing impl first-edited its committed row (open, working(1, 1)).
        let impl_after = server.storage().get_node(&scope, &impl_id).await.unwrap();
        assert_eq!(
            impl_after.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "impl first-edited to the working band"
        );

        // The contained method is CLOSED — invisible at HEAD (no open row).
        assert!(
            matches!(
                server.storage().get_node(&scope, &m_id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "deleted child has no open HEAD row"
        );

        // ...yet still resolvable at its pre-edit working `as_of`, its window
        // closed exactly at the working snapshot the fold advanced to (DL-11).
        let as_of: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(0, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed_m = as_of
            .iter()
            .find(|n| n.core.id == m_id)
            .expect("deleted child visible at prior working as_of");
        assert_eq!(
            closed_m.version.version_end,
            Some(Snapshot::working(1, 1).unwrap()),
            "child window closed at the working band, no successor row (DL-11)"
        );
    }

    /// The V2b-F1 core invariant: no working `as_of` in band 0 resolves more
    /// than ONE row for `id` under `path`. Scans every working seq `1..=max_seq`
    /// and counts the identity's rows a time-travel read surfaces — the direct
    /// encoding of "no two overlapping windows".
    async fn assert_no_overlap_for(
        server: &HyllaServer,
        scope: &Scope,
        id: &NodeId,
        path: &str,
        max_seq: i64,
    ) {
        for seq in 1..=max_seq {
            let rows: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    file_path: Some(Utf8PathBuf::from(path)),
                    snapshot: Some(SnapshotPredicate::at(Snapshot::working(0, seq).unwrap())),
                    ..Default::default()
                })
                .map(|r| r.expect("row"))
                .collect()
                .await;
            let n = rows.iter().filter(|n| &n.core.id == id).count();
            assert!(
                n <= 1,
                "V2b-F1: {n} rows of {id} resolvable at one working as_of working(0, {seq})"
            );
        }
    }

    /// V2b-F1 overlap case: a legal create→edit→delete→create on ONE path never
    /// leaves two rows resolvable at a single working `as_of`. The edit bumps
    /// the working seq (working(0,1)→working(0,2)) so the delete closes ABOVE
    /// the create (at working(0,3)); the recreate consults that CLOSED delete
    /// row — not just the absent OPEN row `apply()`'s upsert guard sees — and
    /// opens strictly above it at working(0,4). BEFORE the fix the recreate
    /// minted a fixed working(0,1), whose open window straddled the closed
    /// [w2,w3) delete row → two rows at as_of working(0,2).
    #[tokio::test]
    async fn tools_gdd_create_edit_delete_recreate_never_overlaps_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit leg"); // advances IN PLACE to working(1, 2)

        // The delete drift gate needs the CURRENT live raw hash — read it off
        // the node's own locator, which the edit rewrote to the new file hash.
        let after_edit = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            after_edit.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "edit advanced the working seq in place"
        );
        let raw = after_edit
            .core
            .locator
            .as_ref()
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("delete leg"); // closes working(1,2) at working(1, 3)

        create(&server, &artifact, &path_str, SRC).await; // reopens above closed

        let reopened = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            reopened.version.version_start,
            Snapshot::working(1, 4).unwrap(),
            "recreate opens strictly above the closed delete row (working(1,3))"
        );
        assert_no_overlap_for(&server, &scope, &id, &path_str, 5).await;
    }

    /// V2b-F1 resurrection case: create→delete→create at an IDENTICAL path does
    /// NOT flip the closed delete row back open through the
    /// `ON CONFLICT(...,version_start) DO UPDATE` upsert. Consulting the closed
    /// row's consumed seq, the recreate lands at a DISTINCT, higher
    /// version_start (working(1,3)); the delete row stays closed at [w1,w2).
    /// BEFORE the fix the recreate reused version_start working(1,1), the exact
    /// key the closed row occupies, and the upsert cleared its `version_end`.
    #[tokio::test]
    async fn tools_gdd_create_delete_recreate_does_not_resurrect_the_closed_row() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete leg"); // closes working(1,1) at working(1, 2)
        create(&server, &artifact, &path_str, SRC).await; // reopens working(1, 3)

        let reopened = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            reopened.version.version_start,
            Snapshot::working(1, 3).unwrap(),
            "recreate lands at a fresh version_start, never reusing the closed key"
        );

        // The closed delete row still resolves at its prior working as_of and is
        // STILL closed — never resurrected to an open HEAD row by the upsert.
        let at1: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                file_path: Some(Utf8PathBuf::from(path_str.clone())),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed = at1
            .iter()
            .find(|n| n.core.id == id)
            .expect("closed delete row still resolvable at working(1,1)");
        assert_eq!(
            closed.version.version_start,
            Snapshot::working(1, 1).unwrap()
        );
        assert_eq!(
            closed.version.version_end,
            Some(Snapshot::working(1, 2).unwrap()),
            "delete row stays closed — the ON CONFLICT upsert never reopened it"
        );
        assert_no_overlap_for(&server, &scope, &id, &path_str, 3).await;
    }

    /// V2b-F1 move-dest case: moving a file INTO a previously-deleted path opens
    /// the destination node ABOVE its OWN closed history. The dest path lives
    /// (create working(1,1)) then dies (delete closes at working(1,2)); a later
    /// move onto it must clear that closed [w1,w2) row, opening the dest at
    /// working(1,3) — never a fixed seq that would overlap the closed row.
    #[tokio::test]
    async fn tools_gdd_move_into_previously_deleted_path_opens_above_closed_history() {
        let dir = tempfile::tempdir().unwrap();
        let dst = dir.path().join("dst.go");
        let src = dir.path().join("src.go");
        let dst_str = dst.to_str().unwrap().to_string();
        let src_str = src.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let dst_id = NodeIdBuilder::new(&artifact)
            .segment(dst_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;

        // Dst path lives then dies — leaves a CLOSED row at dst_id.
        create(&server, &artifact, &dst_str, SRC).await; // dst working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: dst_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete dst"); // dst closed [w1, w2)

        // A fresh source, then move it ONTO the dead dst path.
        create(&server, &artifact, &src_str, SRC).await; // src working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: src_str.clone(),
                    to: dst_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("move leg");

        let reopened = server.storage().get_node(&scope, &dst_id).await.unwrap();
        assert_eq!(
            reopened.version.version_start,
            Snapshot::working(1, 3).unwrap(),
            "dest opens above its own closed delete row (working(1,2)), not at seq 1"
        );
        assert_no_overlap_for(&server, &scope, &dst_id, &dst_str, 4).await;
    }

    // ---- T2 trust gate (DL-1/DL-10/DL-12) ----

    /// The load-bearing refusal: with a trust gate that trusts NOTHING (empty
    /// table → `Unknown`), EVERY gdd leg — edit_region, create_file,
    /// delete_file, move_file — refuses with the typed
    /// `McpError::UntrustedRepo{decision: Unknown}` and writes NOTHING to disk.
    /// A headless agent cannot self-grant, so `Unknown` is a hard refuse.
    #[tokio::test]
    async fn tools_gdd_untrusted_repo_refuses_every_leg_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("main.go");
        std::fs::write(&existing, SRC).unwrap();
        let existing_str = existing.to_str().unwrap().to_string();
        let new_path = dir.path().join("new.go");
        let new_str = new_path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &existing_str, "code.Function");

        // Storage seeded so edit_region can RESOLVE the node (a storage read is
        // fine); the trust gate over an empty table refuses before any fs write.
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(empty_trust().await);

        // edit_region — file bytes untouched.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect_err("edit_region on untrusted repo must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    decision: TrustDecision::Unknown,
                    ..
                })
            ),
            "{err}"
        );
        assert_eq!(
            std::fs::read_to_string(&existing).unwrap(),
            SRC,
            "edit_region wrote nothing"
        );

        // create_file — nothing created.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: new_str.clone(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("create_file on untrusted repo must refuse");
        assert!(
            matches!(err, GddToolError::Scope(McpError::UntrustedRepo { .. })),
            "{err}"
        );
        assert!(!new_path.exists(), "create_file wrote nothing");

        // delete_file — nothing unlinked.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: existing_str.clone(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ))
            .await
            .expect_err("delete_file on untrusted repo must refuse");
        assert!(
            matches!(err, GddToolError::Scope(McpError::UntrustedRepo { .. })),
            "{err}"
        );
        assert!(existing.exists(), "delete_file unlinked nothing");

        // move_file — nothing relocated.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: existing_str.clone(),
                    to: new_str.clone(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ))
            .await
            .expect_err("move_file on untrusted repo must refuse");
        assert!(
            matches!(err, GddToolError::Scope(McpError::UntrustedRepo { .. })),
            "{err}"
        );
        assert!(
            existing.exists() && !new_path.exists(),
            "move_file relocated nothing"
        );
    }

    /// A DEEPER `Denied` decision (not merely absent) also refuses, carrying
    /// `decision: Denied` — a carved-out untrusted hole is honored even if a
    /// shallower trust exists (deepest-ancestor-wins from T1).
    #[tokio::test]
    async fn tools_gdd_denied_repo_refuses_with_denied_decision() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();

        let canon = std::fs::canonicalize(dir.path()).unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.trust_set(
            Utf8PathBuf::from_path_buf(canon).unwrap(),
            TrustKind::Dir,
            TrustDecision::Denied,
        )
        .await
        .unwrap();

        let storage = LibsqlStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db));

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str,
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("create on a denied repo must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    decision: TrustDecision::Denied,
                    ..
                })
            ),
            "{err}"
        );
        assert!(!path.exists(), "denied create wrote nothing");
    }

    /// DL-12: the gate CANONICALIZES before the (lexical) trust check. Only the
    /// REAL canonical repo root is trusted; the leg is driven through a SYMLINK
    /// path that is NOT lexically under the trusted root. Canonicalization
    /// resolves the symlink FIRST, so the create resolves `Trusted` and lands —
    /// proving the symlink-escape is closed (had the raw lexical path been
    /// checked, it would have been `Unknown` and refused).
    #[tokio::test]
    async fn tools_gdd_trust_gate_canonicalizes_symlinked_repo_root_before_check() {
        let real = tempfile::tempdir().unwrap();
        let link_parent = tempfile::tempdir().unwrap();
        let link = link_parent.path().join("link");
        std::os::unix::fs::symlink(real.path(), &link).unwrap();

        // Trust ONLY the real canonical root — never the symlink path.
        let canon_real = std::fs::canonicalize(real.path()).unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.trust_set(
            Utf8PathBuf::from_path_buf(canon_real).unwrap(),
            TrustKind::Dir,
            TrustDecision::Trusted,
        )
        .await
        .unwrap();

        let artifact = artifact();
        let storage = LibsqlStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db));

        // The leaf does not exist yet, so the gate anchors on the (symlinked)
        // parent, canonicalizes IT to the real root, and finds it trusted.
        let via_link = link.join("new.go");
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: via_link.to_str().unwrap().to_string(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("symlinked path canonicalizes to the trusted real root");

        // Bytes landed at the REAL location the symlink resolves to.
        assert_eq!(
            std::fs::read_to_string(real.path().join("new.go")).unwrap(),
            SRC,
            "create landed under the real canonical root"
        );
    }

    // ---- D4c: trust TARGET-BINDING (AF22/sol MAJOR-3) ----

    /// Builds a server whose trust table trusts `root` (canonicalized) and,
    /// optionally, pre-binds it to `bound` — the D4c fixture. Storage is a fresh
    /// in-memory graph.
    async fn server_trusting(root: &std::path::Path, bound: Option<&str>) -> HyllaServer {
        let db = SettingsDb::open_in_memory().await.unwrap();
        let canon = Utf8PathBuf::from_path_buf(std::fs::canonicalize(root).unwrap()).unwrap();
        db.trust_set(&canon, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        if let Some(art) = bound {
            assert!(db.trust_bind(&canon, art).await.unwrap(), "pre-bind");
        }
        let storage = LibsqlStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db))
    }

    /// THE sol MAJOR-3 counterexample: a repo whose canonical root is TRUSTED and
    /// bound to artifact "A"; a create leg claiming a DIFFERENT `artifact_id`
    /// ("untrusted/B") is refused with the typed `TrustBindingMismatch` naming
    /// BOTH artifacts, and writes NOTHING to disk. A trusted `repo_path` no
    /// longer grants writing another artifact's rows.
    #[tokio::test]
    async fn tools_gdd_trusted_root_bound_to_a_refuses_artifact_b_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = path.to_str().unwrap().to_string();
        let server = server_trusting(dir.path(), Some("github.com/me/A")).await;

        let artifact_b = ArtifactRef::new("untrusted/B", "main").unwrap();
        let err = server
            .run_graph_edit(params(
                &artifact_b,
                GraphEditLeg::CreateFile {
                    path: path_str,
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("write for artifact B under a root bound to A must refuse");
        match err {
            GddToolError::TrustBindingMismatch {
                ref bound_artifact,
                ref requested_artifact,
                ..
            } => {
                assert_eq!(bound_artifact, "github.com/me/A");
                assert_eq!(requested_artifact, "untrusted/B");
            }
            other => panic!("expected TrustBindingMismatch, got {other}"),
        }
        assert!(!path.exists(), "mismatched-artifact write created nothing");
    }

    /// TOFU: a trusted-but-UNBOUND root records the FIRST artifact that writes
    /// under it (first-write-wins) and passes; a LATER write claiming a
    /// different artifact then mismatches — the binding persisted from the first
    /// write, without any explicit `trust_bind`.
    #[tokio::test]
    async fn tools_gdd_tofu_binds_first_writer_then_rejects_second_artifact() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("a.go");
        let second = dir.path().join("b.go");
        // UNBOUND trusted root.
        let server = server_trusting(dir.path(), None).await;

        let art_a = ArtifactRef::new("github.com/me/A", "main").unwrap();
        // First write TOFU-binds the root to A.
        server
            .run_graph_edit(params(
                &art_a,
                GraphEditLeg::CreateFile {
                    path: first.to_str().unwrap().to_string(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("first write TOFU-binds and lands");
        assert!(first.exists(), "first write landed");

        // Second write, DIFFERENT artifact, same trusted root → mismatch.
        let art_c = ArtifactRef::new("github.com/me/C", "main").unwrap();
        let err = server
            .run_graph_edit(params(
                &art_c,
                GraphEditLeg::CreateFile {
                    path: second.to_str().unwrap().to_string(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("second artifact under a TOFU-bound root must refuse");
        assert!(
            matches!(err, GddToolError::TrustBindingMismatch { .. }),
            "{err}"
        );
        assert!(!second.exists(), "mismatched second write created nothing");

        // The SAME (bound) artifact still writes fine.
        server
            .run_graph_edit(params(
                &art_a,
                GraphEditLeg::CreateFile {
                    path: second.to_str().unwrap().to_string(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("matching artifact still writes");
        assert!(second.exists(), "matching-artifact write landed");
    }

    /// F3(a)/DL-82: a call that PASSES the trust gate but FAILS afterward must
    /// NOT pin the root — the TOFU bind is a POST-WRITE receipt, never the
    /// pre-validation intent. An `add_edge` for artifact A with ABSENT endpoints
    /// fails after the gate; the root stays UNBOUND, so a later SUCCESSFUL write
    /// for a DIFFERENT artifact B binds it (would MISMATCH had the failed A call
    /// pinned the root pre-disk, the old behaviour).
    #[tokio::test]
    async fn tools_gdd_failed_write_does_not_pin_the_root() {
        let (server, dir) = mode2_server().await;
        let rp = repo(&dir);

        let err = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some("github.com/me/A".into()),
                branch: Some("main".into()),
                from: "absent-a".into(),
                to: "absent-b".into(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect_err("absent endpoints fail AFTER the trust gate");
        assert!(
            matches!(err, GddToolError::Storage(_)),
            "expected a post-gate endpoint failure, got {err}"
        );

        // Root left UNBOUND by the failed A call → a create for a DIFFERENT
        // artifact B now binds it and lands.
        let art_b = ArtifactRef::new("github.com/me/B", "main").unwrap();
        let path = dir.path().join("b.go").to_str().unwrap().to_string();
        server
            .run_create_file(
                Scope::Artifact(art_b.clone()),
                art_b,
                path.clone(),
                SRC.into(),
            )
            .await
            .expect("failed A write left the root unbound, so B binds and lands");
        assert!(
            std::path::Path::new(&path).exists(),
            "B create landed under the (now B-bound) root"
        );
    }

    /// S1 (sol MAJOR): the first-write TOFU CAS is RESERVED just BEFORE the write,
    /// so two artifacts racing ONE trusted-unbound root can no longer BOTH commit a
    /// mutation — the loser is rejected PRE-mutation, and a failed winner RELEASES
    /// the reserve so the root is reusable. Deterministic model of the race: both
    /// legs pass the DECISION (`trust_gate` → `Reservable`) while the root is still
    /// unbound; A `reserve`s first and WINS the CAS; B `reserve`s and LOSES →
    /// `TrustBindingMismatch` before it ever writes (the counterexample fix); A then
    /// `release`s (its write failed) and B binds cleanly.
    #[tokio::test]
    async fn tools_gdd_reserve_rejects_racing_rival_pre_mutation_then_release_frees_root() {
        let dir = tempfile::tempdir().unwrap();
        let server = server_trusting(dir.path(), None).await; // trusted, UNBOUND
        let art_a = ArtifactRef::new("github.com/me/A", "main").unwrap();
        let art_b = ArtifactRef::new("github.com/me/B", "main").unwrap();
        let path = dir.path().join("x.go").to_str().unwrap().to_string();

        // Both legs see the root UNBOUND at DECISION time (the race window): each
        // gets a `Reservable` plan, NO bind taken yet.
        let plan_a = server.trust_gate(&path, &art_a).await.unwrap();
        let plan_b = server.trust_gate(&path, &art_b).await.unwrap();
        assert!(
            matches!(plan_a, TofuPlan::Reservable(_)),
            "A plan reservable"
        );
        assert!(
            matches!(plan_b, TofuPlan::Reservable(_)),
            "B plan reservable"
        );

        // A reserves FIRST — wins the pre-write CAS, root pinned to A.
        let res_a = server.reserve(plan_a, &art_a).await.unwrap();
        assert!(
            matches!(res_a, TofuReservation::Held(_)),
            "A won the reserve"
        );

        // B reserves and LOSES the CAS → rejected PRE-mutation (no disk/graph touch),
        // the S1 committed-loser-mutation fix.
        let err = server.reserve(plan_b, &art_b).await.unwrap_err();
        assert!(
            matches!(err, GddToolError::TrustBindingMismatch { .. }),
            "racing rival rejected pre-mutation, got {err}"
        );

        // A's write failed → RELEASE the reserve; the root is unbound again, so a
        // DIFFERENT artifact now binds cleanly (best-effort residue cleanup).
        server.release_reservation(&res_a, &art_a).await;
        let plan_b2 = server.trust_gate(&path, &art_b).await.unwrap();
        let res_b = server.reserve(plan_b2, &art_b).await.unwrap();
        assert!(
            matches!(res_b, TofuReservation::Held(_)),
            "B binds after A released its failed reserve"
        );
    }

    /// F3(c)/DL-82: the corpus SENTINEL is binding-EXEMPT. A `corpus:true` edit
    /// under a trusted root neither BINDS nor MATCHES the artifact binding, so a
    /// real-artifact edit under the SAME root still binds normally — corpus + a
    /// real artifact COEXIST under one root (not mutually exclusive). The binding
    /// is the REAL artifact: a different artifact then mismatches, and a further
    /// corpus edit still passes.
    #[tokio::test]
    async fn tools_gdd_corpus_edit_is_binding_exempt_real_artifact_binds() {
        let (server, dir) = mode2_server().await;
        let rp = repo(&dir);

        // (1) corpus edit — trusted, exempt from binding (no pin).
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp.clone(),
                corpus: true,
                artifact_id: None,
                branch: None,
                segment: "concept/x".into(),
                kind: "concept.Concept".into(),
                name: "x".into(),
                content: None,
            })
            .await
            .expect("corpus edit under a trusted root is binding-exempt");

        // (2) a real artifact A edit under the SAME root binds A — corpus did NOT
        // pre-empt the binding.
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some("github.com/me/A".into()),
                branch: Some("main".into()),
                segment: "meta/a".into(),
                kind: "doc.Note".into(),
                name: "n".into(),
                content: None,
            })
            .await
            .expect("artifact A edit binds the root (corpus did not)");

        // (3) the binding IS A: a DIFFERENT artifact B under the same root
        // mismatches (proving the corpus edit never claimed the binding).
        let err = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some("github.com/me/B".into()),
                branch: Some("main".into()),
                segment: "meta/b".into(),
                kind: "doc.Note".into(),
                name: "n".into(),
                content: None,
            })
            .await
            .expect_err("root bound to A, B must mismatch");
        assert!(
            matches!(err, GddToolError::TrustBindingMismatch { .. }),
            "expected TrustBindingMismatch, got {err}"
        );

        // (4) a corpus edit STILL passes alongside the now-bound artifact.
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp,
                corpus: true,
                artifact_id: None,
                branch: None,
                segment: "concept/y".into(),
                kind: "concept.Concept".into(),
                name: "y".into(),
                content: None,
            })
            .await
            .expect("corpus edit coexists with a bound artifact under one root");
    }

    /// D4c wire contract: `TrustBindingMismatch` converts to rmcp
    /// `invalid_params` carrying the machine tag `trust_binding_mismatch` — a
    /// caller-fault authority violation, never an opaque `internal_error`.
    #[test]
    fn trust_binding_mismatch_carries_the_machine_tag() {
        let err = GddToolError::TrustBindingMismatch {
            root: "/repos/A".into(),
            bound_artifact: "A".into(),
            requested_artifact: "B".into(),
        };
        let data = rmcp::ErrorData::from(err);
        let payload = data.data.expect("data payload");
        assert_eq!(payload["hylla_error"], "trust_binding_mismatch");
    }

    /// D4c regression re-run of the DL-12 symlink escape UNDER binding: the
    /// gate still canonicalizes the symlinked path to the real trusted root
    /// BEFORE the binding check, so a create via a symlink whose real target is
    /// the trusted (unbound) root TOFU-binds and lands — the symlink cannot dodge
    /// the binding by presenting an un-canonical path.
    #[tokio::test]
    async fn tools_gdd_binding_check_runs_on_canonicalized_symlink_path() {
        let real = tempfile::tempdir().unwrap();
        let link_parent = tempfile::tempdir().unwrap();
        let link = link_parent.path().join("link");
        std::os::unix::fs::symlink(real.path(), &link).unwrap();
        // Trust ONLY the real root, UNBOUND.
        let server = server_trusting(real.path(), None).await;

        let artifact = artifact();
        let via_link = link.join("new.go");
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: via_link.to_str().unwrap().to_string(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("symlinked path canonicalizes to the trusted root and TOFU-binds");
        assert_eq!(
            std::fs::read_to_string(real.path().join("new.go")).unwrap(),
            SRC
        );
        // A different artifact via the symlink now mismatches the TOFU binding
        // recorded against the REAL root (proving the bind keyed on the canonical
        // root, not the symlink string).
        let other = ArtifactRef::new("github.com/me/other", "main").unwrap();
        let err = server
            .run_graph_edit(params(
                &other,
                GraphEditLeg::CreateFile {
                    path: link.join("z.go").to_str().unwrap().to_string(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("different artifact via symlink must hit the canonical-root binding");
        assert!(
            matches!(err, GddToolError::TrustBindingMismatch { .. }),
            "{err}"
        );
    }

    // ---- D3: mode-2 graph-only `hylla_graph_edit_*` legs ----

    /// A mode-2-ready server (empty graph, trusted temp dir) + a TempDir whose
    /// path is a trusted mode-2 `repo_path` anchor (temp_trust trusts the
    /// canonical system temp root, of which this dir is a subtree).
    async fn mode2_server() -> (HyllaServer, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);
        (server, dir)
    }

    /// Seeds one COMMITTED (band-0 legacy) locator-less node so an edge leg has a
    /// grounded endpoint / an update target.
    async fn seed_committed_node(server: &HyllaServer, scope: &Scope, id: &NodeId, kind: &str) {
        server
            .storage()
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![ModelNode {
                    core: NodeCore {
                        id: id.clone(),
                        scope: scope.clone(),
                        kind: kind.into(),
                        name: "n".into(),
                        locator: None,
                        content: None,
                        veracity: None,
                    },
                    version: SnapshotWindow::open(Snapshot::new(1)),
                    enrichment: None,
                }],
                edges: Vec::new(),
            })
            .await
            .expect("seed node");
    }

    fn repo(dir: &tempfile::TempDir) -> String {
        dir.path().to_str().unwrap().to_string()
    }

    /// AC2 + F(planned-ghost/apply-bypass): `add_node` mints a LOCATOR-LESS
    /// working-band row through the Open leg (not a committed `apply` mint), the
    /// content persists, and it opens at `working(1, 1)` — VISIBLE at HEAD yet
    /// uncommitted.
    #[tokio::test]
    async fn tools_gdd_add_node_mints_locatorless_working_row() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let out = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                segment: "meta/note".into(),
                kind: "doc.Note".into(),
                name: "a note".into(),
                content: Some("body".into()),
            })
            .await
            .expect("add_node");

        let id = NodeIdBuilder::new(&artifact).segment("meta/note").build();
        assert_eq!(out.node_id, id.to_string());
        assert_eq!(out.snapshot, Snapshot::working(1, 1).unwrap().value());

        let node = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            node.core.locator.is_none(),
            "graph-only mint is locator-less"
        );
        assert_eq!(node.core.content.as_deref(), Some("body"));
        assert_eq!(node.version.version_start, Snapshot::working(1, 1).unwrap());
        assert!(node.version.version_start.is_working());
    }

    /// F(V2b-F1): a re-add after a mid-session close must NOT resurrect / overlap
    /// the closed delete window — the recreate lands STRICTLY above the closed
    /// history's consumed seq (via `next_working`'s fresh-id closed-history
    /// consult), never blindly at seq 1.
    #[tokio::test]
    async fn tools_gdd_add_node_recreate_lands_above_closed_history() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mk = || GraphEditAddNodeParams {
            repo_path: repo(&dir),
            corpus: false,
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            segment: "meta/x".into(),
            kind: "doc.Note".into(),
            name: "x".into(),
            content: None,
        };

        server.run_add_node(mk()).await.expect("first add");
        let id = NodeIdBuilder::new(&artifact).segment("meta/x").build();

        // Close the open row directly (a working-band delete), leaving CLOSED
        // history at working(1, 2).
        let node = server.storage().get_node(&scope, &id).await.unwrap();
        server
            .storage()
            .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
                scope: scope.clone(),
                id: id.clone(),
                expected_snapshot: node.version.version_start,
                expected_region_hash: node.core.content_fingerprint(),
            })])
            .await
            .expect("close");

        let out = server.run_add_node(mk()).await.expect("re-add");
        assert!(
            out.snapshot > Snapshot::working(1, 1).unwrap().value(),
            "recreate lands above closed history, got {}",
            out.snapshot
        );
        let reopened = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(reopened.version.version_start.is_working());
    }

    /// AC3: `add_edge` between two grounded endpoints mints an open working edge
    /// row at `working(1, 1)`, and an `edges()` read-back returns it.
    #[tokio::test]
    async fn tools_gdd_add_edge_mints_open_working_edge() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        seed_committed_node(&server, &scope, &to, "code.Function").await;

        let out = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect("add_edge");
        assert_eq!(out.snapshot, Snapshot::working(1, 1).unwrap().value());

        let mut stream = server.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: Some(from.clone()),
            to: Some(to.clone()),
            snapshot: None,
        });
        let edge = stream.next().await.expect("edge row").expect("ok");
        assert_eq!(edge.edge_family, EdgeFamily::DependsOn);
        assert_eq!(edge.relation_kind.as_deref(), Some("calls"));
        assert_eq!(edge.version.version_start, Snapshot::working(1, 1).unwrap());
        assert_eq!(edge.confidence_tier, ConfidenceTier::Inferred);
    }

    /// F: an ungrounded edge (a nonexistent endpoint) is a LOUD fail before any
    /// write — never a dangling relationship.
    #[tokio::test]
    async fn tools_gdd_add_edge_endpoint_missing_fails_loud() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        let to = NodeIdBuilder::new(&artifact).segment("ghost").build();

        let err = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect_err("ungrounded edge must fail");
        assert!(
            matches!(
                err,
                GddToolError::Storage(StorageError::NodeNotFound { .. })
            ),
            "got {err}"
        );

        let mut stream = server.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: Some(from.clone()),
            to: Some(to.clone()),
            snapshot: None,
        });
        assert!(stream.next().await.is_none(), "no edge landed");
    }

    /// AC4 + F(BackwardOpen dead-end): add → remove → re-add. The re-add's
    /// seq-1 prediction lands behind the closed window's boundary; the single
    /// bounded retry past `BackwardOpen.latest` lets it succeed instead of
    /// dead-ending.
    #[tokio::test]
    async fn tools_gdd_add_edge_readd_after_remove_retries_past_backward_open() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        seed_committed_node(&server, &scope, &to, "code.Function").await;
        let add = || GraphEditAddEdgeParams {
            repo_path: repo(&dir),
            corpus: false,
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            from: from.to_string(),
            to: to.to_string(),
            edge_family: "depends_on".into(),
            relation_kind: Some("calls".into()),
            confidence: 0.5,
            confidence_tier: None,
        };

        server.run_add_edge(add()).await.expect("first add");
        server
            .run_remove_edge(GraphEditRemoveEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
            })
            .await
            .expect("remove");

        // Re-add: seq-1 prediction hits BackwardOpen (closed window at
        // working(1,2)); the retry lands strictly above it.
        let out = server.run_add_edge(add()).await.expect("re-add retries");
        assert!(
            out.snapshot > Snapshot::working(1, 2).unwrap().value(),
            "re-add landed past the closed window, got {}",
            out.snapshot
        );
    }

    /// AC4: `remove_edge` on a freshly-staged edge closes it (HEAD read-back
    /// empty; report `snapshot` is the close seq).
    #[tokio::test]
    async fn tools_gdd_remove_edge_closes_staged_edge() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        seed_committed_node(&server, &scope, &to, "code.Function").await;
        server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "contains".into(),
                relation_kind: None,
                confidence: 1.0,
                confidence_tier: Some("EXTRACTED".into()),
            })
            .await
            .expect("add");

        server
            .run_remove_edge(GraphEditRemoveEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "contains".into(),
                relation_kind: None,
            })
            .await
            .expect("remove");

        let mut stream = server.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: Some(from.clone()),
            to: Some(to.clone()),
            snapshot: None,
        });
        assert!(
            stream.next().await.is_none(),
            "closed edge is gone from HEAD"
        );
    }

    /// H1 (same-scope-only, AF24): an `expresses`-shape attempt whose `to`
    /// endpoint lives OUTSIDE the resolved artifact scope is a LOUD
    /// `NodeNotFound` whose `scope` NAMES the searched artifact scope — so an
    /// "exists elsewhere" (e.g. corpus) endpoint is diagnosable, never silently
    /// masqueraded as a dangling mint. Cross-scope shapes mint via concept
    /// submit, not this GDD leg.
    #[tokio::test]
    async fn tools_gdd_add_edge_cross_scope_endpoint_names_searched_scope() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        // A corpus-style target id — absent under the resolved artifact scope
        // ("exists elsewhere" per the same-scope-only constraint).
        let to = "concept/cross-domain-slug";

        let err = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("expresses".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect_err("cross-scope endpoint must fail loud");
        match err {
            GddToolError::Storage(StorageError::NodeNotFound { scope: named, .. }) => {
                assert_eq!(named, scope, "NodeNotFound must name the searched scope");
            }
            other => panic!("expected NodeNotFound naming scope, got {other}"),
        }
    }

    /// H2 (remove path): the `(edge_family, relation_kind)` tuple is gated
    /// BEFORE the storage read (single-sourced with `Edge::validate`), so an
    /// invalid tuple fails loud as the typed [`EdgeError`] — never masked as a
    /// `NotFound`. Endpoints are DELIBERATELY unseeded: were the gate after the
    /// read, these would surface `NodeNotFound` instead.
    #[tokio::test]
    async fn tools_gdd_remove_edge_invalid_tuple_typed_before_read() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        let params = |family: &str, rk: Option<&str>| GraphEditRemoveEdgeParams {
            repo_path: repo(&dir),
            corpus: false,
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            from: from.to_string(),
            to: to.to_string(),
            edge_family: family.into(),
            relation_kind: rk.map(str::to_string),
        };

        // contains + Some("calls") → RelationKindForbidden
        let err = server
            .run_remove_edge(params("contains", Some("calls")))
            .await
            .expect_err("contains carrying a verb rejects");
        assert!(
            matches!(
                err,
                GddToolError::Edge(EdgeError::RelationKindForbidden { .. })
            ),
            "got {err}"
        );

        // depends_on + None → RelationKindRequired
        let err = server
            .run_remove_edge(params("depends_on", None))
            .await
            .expect_err("depends_on without a verb rejects");
        assert!(
            matches!(err, GddToolError::Edge(EdgeError::RelationKindRequired)),
            "got {err}"
        );

        // depends_on + Some("") → EmptyRelationKind
        let err = server
            .run_remove_edge(params("depends_on", Some("")))
            .await
            .expect_err("depends_on with an empty verb rejects");
        assert!(
            matches!(err, GddToolError::Edge(EdgeError::EmptyRelationKind)),
            "got {err}"
        );
    }

    /// F(probe-P1): a mode-2 `remove_edge` on a COMMITTED (apply-seeded) edge is
    /// a LOUD typed `WorkingEdge{CommittedClose}` — mint-only lifecycle surfaced,
    /// never a silent close of committed truth.
    #[tokio::test]
    async fn tools_gdd_remove_edge_committed_row_typed_reject() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();

        // Seed BOTH endpoints AND a committed edge in one apply (band-0 legacy
        // committed content — is_gdd_working_band treats it as committed).
        server
            .storage()
            .apply(ChangeSet {
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    ModelNode {
                        core: NodeCore {
                            id: from.clone(),
                            scope: scope.clone(),
                            kind: "code.Function".into(),
                            name: "a".into(),
                            locator: None,
                            content: None,
                            veracity: None,
                        },
                        version: SnapshotWindow::open(Snapshot::new(1)),
                        enrichment: None,
                    },
                    ModelNode {
                        core: NodeCore {
                            id: to.clone(),
                            scope: scope.clone(),
                            kind: "code.Function".into(),
                            name: "b".into(),
                            locator: None,
                            content: None,
                            veracity: None,
                        },
                        version: SnapshotWindow::open(Snapshot::new(1)),
                        enrichment: None,
                    },
                ],
                edges: vec![Edge {
                    from: from.clone(),
                    to: to.clone(),
                    edge_family: EdgeFamily::DependsOn,
                    relation_kind: Some("calls".into()),
                    scope: scope.clone(),
                    algo_provenance: "seed@0".into(),
                    confidence: 0.9,
                    confidence_tier: ConfidenceTier::Extracted,
                    veracity: None,
                    version: SnapshotWindow::open(Snapshot::new(1)),
                }],
            })
            .await
            .expect("seed committed edge");

        let err = server
            .run_remove_edge(GraphEditRemoveEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
            })
            .await
            .expect_err("committed-edge removal must reject");
        assert!(
            matches!(
                err,
                GddToolError::WorkingEdge { ref conflict, .. }
                    if matches!(**conflict, WorkingEdgeConflict::CommittedClose { .. })
            ),
            "got {err}"
        );
    }

    /// AC5 + F: `update_metadata` on a LOCATOR-LESS node advances in place under
    /// the content-fingerprint CAS (never a region_hash unwrap panic); a SECOND
    /// update succeeds at the bumped seq (in-place, no new history row).
    #[tokio::test]
    async fn tools_gdd_update_metadata_locatorless_uses_content_fingerprint_anchor() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                segment: "meta/n".into(),
                kind: "doc.Note".into(),
                name: "old".into(),
                content: Some("v1".into()),
            })
            .await
            .expect("add");
        let id = NodeIdBuilder::new(&artifact).segment("meta/n").build();
        let upd = |name: &str, content: &str| GraphEditUpdateMetadataParams {
            repo_path: repo(&dir),
            corpus: false,
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            node_id: id.to_string(),
            name: Some(name.to_string()),
            content: Some(content.to_string()),
        };

        server
            .run_update_metadata(upd("new", "v2"))
            .await
            .expect("first update");
        let after1 = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(after1.core.name.as_str(), "new");
        assert_eq!(after1.core.content.as_deref(), Some("v2"));
        let seq1 = after1.version.version_start;

        server
            .run_update_metadata(upd("newer", "v3"))
            .await
            .expect("second update succeeds in place");
        let after2 = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(after2.core.content.as_deref(), Some("v3"));
        assert!(
            after2.version.version_start.value() > seq1.value(),
            "in-place advance bumps the working seq"
        );
    }

    /// AC5: `update_metadata` on a LOCATED node advances under the region_hash
    /// anchor and persists the new content.
    #[tokio::test]
    async fn tools_gdd_update_metadata_located_uses_region_hash_anchor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        server
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: dir.path().to_str().unwrap().to_string(),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                node_id: id.to_string(),
                name: None,
                content: Some("renamed doc".into()),
            })
            .await
            .expect("located update");
        let after = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(after.core.content.as_deref(), Some("renamed doc"));
        assert!(after.core.locator.is_some(), "locator preserved");
    }

    /// F: a STALE pre-update anchor (a second writer holding the pre-first-update
    /// snapshot/hash) is rejected zero-write by the substrate CAS — locking that
    /// the tool passes FRESH anchors and the substrate rejects drift.
    #[tokio::test]
    async fn tools_gdd_update_metadata_stale_anchor_rejected_zero_writes() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                segment: "meta/n".into(),
                kind: "doc.Note".into(),
                name: "old".into(),
                content: Some("v1".into()),
            })
            .await
            .expect("add");
        let id = NodeIdBuilder::new(&artifact).segment("meta/n").build();

        // Capture a STALE anchor from the pre-update state.
        let pre = server.storage().get_node(&scope, &id).await.unwrap();
        let stale_snapshot = pre.version.version_start;
        let stale_hash = pre.core.content_fingerprint();

        // Tool update advances the row (fresh anchor).
        server
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                node_id: id.to_string(),
                name: None,
                content: Some("v2".into()),
            })
            .await
            .expect("tool update");

        // A direct advance with the STALE anchor must reject with zero writes.
        let mut stale_node = pre.clone();
        stale_node.core.content = Some("v-stale".into());
        let err = server
            .storage()
            .advance_working_set(vec![WorkingSetOp::Advance(WorkingAdvance {
                node: stale_node,
                expected_snapshot: stale_snapshot,
                expected_region_hash: stale_hash,
            })])
            .await
            .expect_err("stale anchor must be rejected");
        assert!(
            matches!(
                err,
                StorageError::WorkingAdvance {
                    conflict: WorkingAdvanceConflict::ContentHash { .. }
                        | WorkingAdvanceConflict::StaleSeq { .. },
                    ..
                }
            ),
            "got {err}"
        );
        // The v2 content stands — the stale write never landed.
        let now = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(now.core.content.as_deref(), Some("v2"));
    }

    /// AC7 + F(DL-1/DL-10): every mode-2 leg REFUSES an untrusted `repo_path`
    /// before any storage write (headless agent has no TTY to self-grant).
    #[tokio::test]
    async fn tools_gdd_every_leg_refuses_untrusted_repo_before_any_write() {
        let dir = tempfile::tempdir().unwrap();
        let storage = LibsqlStorage::open_in_memory().await.unwrap();
        storage.ensure_schema().await.unwrap();
        // EMPTY trust store → every path resolves Unknown → refuse.
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(empty_trust().await);
        let artifact = artifact();
        let a = artifact.artifact_id.to_string();
        let b = artifact.branch.to_string();
        let rp = repo(&dir);

        let is_untrusted =
            |e: &GddToolError| matches!(e, GddToolError::Scope(McpError::UntrustedRepo { .. }));

        let e = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some(a.clone()),
                branch: Some(b.clone()),
                segment: "x".into(),
                kind: "doc.Note".into(),
                name: "x".into(),
                content: None,
            })
            .await
            .expect_err("add_node refuses");
        assert!(is_untrusted(&e), "add_node: {e}");

        let e = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some(a.clone()),
                branch: Some(b.clone()),
                from: "x".into(),
                to: "y".into(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect_err("add_edge refuses");
        assert!(is_untrusted(&e), "add_edge: {e}");

        let e = server
            .run_remove_edge(GraphEditRemoveEdgeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some(a.clone()),
                branch: Some(b.clone()),
                from: "x".into(),
                to: "y".into(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
            })
            .await
            .expect_err("remove_edge refuses");
        assert!(is_untrusted(&e), "remove_edge: {e}");

        let e = server
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some(a.clone()),
                branch: Some(b.clone()),
                node_id: "x".into(),
                name: Some("x".into()),
                content: None,
            })
            .await
            .expect_err("update_metadata refuses");
        assert!(is_untrusted(&e), "update_metadata: {e}");
    }

    /// AC8 + F(CORPUS-ADV / U2 drift): `corpus:true` rides the U2 sentinel
    /// artifact (never a literal Scope::Corpus at the working band; never a
    /// hardcoded segment), and `corpus:true` + an explicit artifact_id is a LOUD
    /// typed reject.
    #[tokio::test]
    async fn tools_gdd_corpus_flag_rides_sentinel_artifact() {
        let (server, dir) = mode2_server().await;

        let out = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: true,
                artifact_id: None,
                branch: None,
                segment: "concept/x".into(),
                kind: "concept.Concept".into(),
                name: "x".into(),
                content: Some("summary".into()),
            })
            .await
            .expect("corpus add_node");

        let sentinel = corpus_concept_namespace();
        let scope = Scope::Artifact(sentinel.clone());
        let id = NodeIdBuilder::new(&sentinel).segment("concept/x").build();
        let node = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(out.node_id, id.to_string());
        match &node.core.scope {
            Scope::Artifact(a) => assert_eq!(a.artifact_id, sentinel.artifact_id),
            other => panic!("expected sentinel artifact scope, got {other:?}"),
        }

        // corpus:true + explicit artifact_id ⇒ typed conflict, no silent
        // precedence.
        let err = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: true,
                artifact_id: Some("github.com/x/y".into()),
                branch: Some("main".into()),
                segment: "concept/z".into(),
                kind: "concept.Concept".into(),
                name: "z".into(),
                content: None,
            })
            .await
            .expect_err("corpus + artifact_id must conflict");
        assert!(
            matches!(err, GddToolError::CorpusScopeConflict),
            "got {err}"
        );
    }

    /// F: `update_metadata` with neither name nor content is a typed
    /// EmptyMetadataUpdate reject, never a silent no-op.
    #[tokio::test]
    async fn tools_gdd_update_metadata_empty_is_typed_reject() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let err = server
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                node_id: "meta/x".into(),
                name: None,
                content: None,
            })
            .await
            .expect_err("empty update must reject");
        assert!(
            matches!(err, GddToolError::EmptyMetadataUpdate),
            "got {err}"
        );
    }

    // ---- D4b: authority-bind WRITE gate across all 8 GDD write legs ----

    use crate::authority::{AuthorityBinding, VersionPin};

    /// A fixed shadow/session identity a bound WgS spawn pins — the presence of
    /// which the gate REQUIRES (DL-82) but whose value threads to no output slot
    /// yet.
    fn shadow() -> ShadowSessionIdentity {
        ShadowSessionIdentity {
            session_id: Some("sess-1".into()),
            shadow_id: None,
        }
    }

    /// A server whose `ScopeBinding` is AUTHORITY-BOUND to `pinned`
    /// (artifact+branch) with optional shadow `identity`, over a fresh in-memory
    /// libsql + the trusted-temp gate. Mirrors `mode2_server` but adds the D4b
    /// authority pin the gate enforces.
    async fn bound_server(
        pinned: &ArtifactRef,
        identity: Option<ShadowSessionIdentity>,
    ) -> (HyllaServer, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let binding = ScopeBinding::unrestricted().with_authority(Some(AuthorityBinding {
            artifact: pinned.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity,
        }));
        let server = HyllaServer::new(binding, Arc::new(storage)).with_trust(temp_trust().await);
        (server, dir)
    }

    /// Drives GDD write leg `leg` against `target` on `server`, discarding the
    /// typed output — so every leg is exercised through ONE call site. Reject
    /// scenarios fire at the D4b gate (leg entry) BEFORE any endpoint/node
    /// grounding, so no on-disk file or seeded row is required. S5: `leg` is an
    /// enum-derived [`GddWriteLeg`] dispatched via a NO-WILDCARD match — a new leg
    /// variant fails THIS match to compile, forcing the author to wire the leg
    /// (and its `enforce_write_binding` gate) into the matrix before shipping.
    async fn drive_leg(
        server: &HyllaServer,
        target: &ArtifactRef,
        dir: &tempfile::TempDir,
        leg: GddWriteLeg,
    ) -> Result<(), GddToolError> {
        let scope = Scope::Artifact(target.clone());
        let repo_path = repo(dir);
        let file = dir.path().join("f.go").to_str().unwrap().to_string();
        let aid = || Some(target.artifact_id.to_string());
        let br = || Some(target.branch.to_string());
        match leg {
            GddWriteLeg::File(GraphEditLegTag::EditRegion) => server
                .run_edit_region(scope, "seg".into(), "x".into())
                .await
                .map(|_| ()),
            GddWriteLeg::File(GraphEditLegTag::CreateFile) => server
                .run_create_file(scope, target.clone(), file, "body".into())
                .await
                .map(|_| ()),
            GddWriteLeg::File(GraphEditLegTag::DeleteFile) => server
                .run_delete_file(scope, file, RAW_HASH.into())
                .await
                .map(|_| ()),
            GddWriteLeg::File(GraphEditLegTag::MoveFile) => server
                .run_move_file(
                    scope,
                    target.clone(),
                    file.clone(),
                    format!("{file}.moved"),
                    RAW_HASH.into(),
                )
                .await
                .map(|_| ()),
            GddWriteLeg::Meta(GraphMetaLegTag::AddNode) => server
                .run_add_node(GraphEditAddNodeParams {
                    repo_path,
                    corpus: false,
                    artifact_id: aid(),
                    branch: br(),
                    segment: "meta/n".into(),
                    kind: "doc.Note".into(),
                    name: "n".into(),
                    content: None,
                })
                .await
                .map(|_| ()),
            GddWriteLeg::Meta(GraphMetaLegTag::AddEdge) => server
                .run_add_edge(GraphEditAddEdgeParams {
                    repo_path,
                    corpus: false,
                    artifact_id: aid(),
                    branch: br(),
                    from: "a".into(),
                    to: "b".into(),
                    edge_family: "depends_on".into(),
                    relation_kind: Some("calls".into()),
                    confidence: 0.5,
                    confidence_tier: None,
                })
                .await
                .map(|_| ()),
            GddWriteLeg::Meta(GraphMetaLegTag::RemoveEdge) => server
                .run_remove_edge(GraphEditRemoveEdgeParams {
                    repo_path,
                    corpus: false,
                    artifact_id: aid(),
                    branch: br(),
                    from: "a".into(),
                    to: "b".into(),
                    edge_family: "depends_on".into(),
                    relation_kind: Some("calls".into()),
                })
                .await
                .map(|_| ()),
            GddWriteLeg::Meta(GraphMetaLegTag::UpdateMetadata) => server
                .run_update_metadata(GraphEditUpdateMetadataParams {
                    repo_path,
                    corpus: false,
                    artifact_id: aid(),
                    branch: br(),
                    node_id: "meta/n".into(),
                    name: Some("x".into()),
                    content: None,
                })
                .await
                .map(|_| ()),
        }
    }

    /// True iff `scope` holds NO open node rows — the refusal-before-mutation
    /// witness (a gate reject must not have staged a graph row).
    async fn scope_is_empty(server: &HyllaServer, scope: &Scope) -> bool {
        let mut rows = server.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        rows.next().await.is_none()
    }

    /// MATRIX: a BOUND spawn writing to a DIFFERENT `artifact_id` is refused
    /// [`McpError::ArtifactOutOfScope`], and to the SAME artifact on a DIFFERENT
    /// `branch` is refused [`McpError::BranchMismatch`], on EVERY one of the 8
    /// write legs — and the reject fires BEFORE any mutation (no file on disk,
    /// no graph row).
    #[tokio::test]
    async fn tools_gdd_gated_write_leg_matrix_rejects_out_of_artifact_and_branch() {
        let target = artifact();
        let scope = Scope::Artifact(target.clone());
        let other_id = ArtifactRef::new("github.com/evil/other", "main").unwrap();
        let other_branch = ArtifactRef::new(target.artifact_id.as_str(), "feature").unwrap();

        for leg in GddWriteLeg::all() {
            let tag = leg.wire_tag();
            // (1) bound to another artifact_id → ArtifactOutOfScope.
            let (server, dir) = bound_server(&other_id, Some(shadow())).await;
            let err = drive_leg(&server, &target, &dir, leg).await.unwrap_err();
            assert!(
                matches!(
                    err,
                    GddToolError::Scope(McpError::ArtifactOutOfScope { .. })
                ),
                "leg {tag}: expected ArtifactOutOfScope, got {err}"
            );
            // Refusal BEFORE any mutation: no file landed, no graph row staged.
            assert!(
                !dir.path().join("f.go").exists(),
                "leg {tag}: no file may be written on an authority reject"
            );
            assert!(
                scope_is_empty(&server, &scope).await,
                "leg {tag}: no graph row may be staged on an authority reject"
            );

            // (2) same artifact_id, different branch → BranchMismatch.
            let (server2, dir2) = bound_server(&other_branch, Some(shadow())).await;
            let err2 = drive_leg(&server2, &target, &dir2, leg).await.unwrap_err();
            assert!(
                matches!(err2, GddToolError::Scope(McpError::BranchMismatch { .. })),
                "leg {tag}: expected BranchMismatch, got {err2}"
            );
            assert!(
                scope_is_empty(&server2, &scope).await,
                "leg {tag}: branch reject must stage no row"
            );
        }
    }

    /// S5 gate-lock parity: the enum-DERIVED gated-write set matches the wire
    /// `leg` discriminants exactly (all 8, no dupes), and [`GraphEditLeg::tag`]
    /// maps each FILE variant to the SAME wire tag serde emits — so a `wire_tag`
    /// typo or a mis-tagged bridge fails HERE, not silently. The compile-time half
    /// (a new leg forcing a `drive_leg`/`tag` arm) is enforced by the no-wildcard
    /// matches; this locks the string values those arms carry.
    #[test]
    fn tools_gdd_gated_write_leg_set_matches_wire_tags() {
        let tags: Vec<&str> = GddWriteLeg::all().map(|l| l.wire_tag()).collect();
        assert_eq!(
            tags,
            [
                "edit_region",
                "create_file",
                "delete_file",
                "move_file",
                "add_node",
                "add_edge",
                "remove_edge",
                "update_metadata",
            ],
            "enum-derived gated-write set drifted from the wire leg discriminants"
        );

        // Bridge parity: each GraphEditLeg variant's tag() emits the SAME string
        // serde tags it with (`#[serde(tag = \"leg\")]`).
        for (leg, want) in [
            (
                GraphEditLeg::EditRegion {
                    node_id: String::new(),
                    new_text: String::new(),
                },
                "edit_region",
            ),
            (
                GraphEditLeg::CreateFile {
                    path: String::new(),
                    content: String::new(),
                },
                "create_file",
            ),
            (
                GraphEditLeg::DeleteFile {
                    path: String::new(),
                    expected_raw_hash: String::new(),
                },
                "delete_file",
            ),
            (
                GraphEditLeg::MoveFile {
                    from: String::new(),
                    to: String::new(),
                    expected_raw_hash: String::new(),
                },
                "move_file",
            ),
        ] {
            assert_eq!(leg.tag().wire_tag(), want, "GraphEditLeg::tag drifted");
        }
    }

    /// MATRIX: a BOUND spawn matching artifact+branch but carrying NO fixed
    /// shadow identity is refused [`McpError::WriteIdentityRequired`] (DL-82
    /// presence-gate) on EVERY one of the 8 write legs — a bound write has
    /// nowhere legitimate to land without its pinned identity.
    #[tokio::test]
    async fn tools_gdd_gated_write_leg_matrix_requires_identity_when_bound() {
        let target = artifact();
        let scope = Scope::Artifact(target.clone());
        for leg in GddWriteLeg::all() {
            let tag = leg.wire_tag();
            let (server, dir) = bound_server(&target, None).await;
            let err = drive_leg(&server, &target, &dir, leg).await.unwrap_err();
            assert!(
                matches!(err, GddToolError::Scope(McpError::WriteIdentityRequired)),
                "leg {tag}: expected WriteIdentityRequired, got {err}"
            );
            // Zero-mutation witness (F2): the identity-required reject fires at the
            // gate BEFORE any disk/graph write, so no file lands and no row stages.
            assert!(
                !dir.path().join("f.go").exists(),
                "leg {tag}: identity reject must write no file"
            );
            assert!(
                scope_is_empty(&server, &scope).await,
                "leg {tag}: identity reject must stage no graph row"
            );
        }
    }

    /// A BOUND spawn writing to its OWN pinned target WITH a fixed identity
    /// SUCCEEDS: the graph-only `add_node` leg lands a working-band row, proving
    /// the gate passes the legitimate pinned write through (not a blanket deny).
    #[tokio::test]
    async fn tools_gdd_bound_own_target_add_node_succeeds_into_working_band() {
        let target = artifact();
        let scope = Scope::Artifact(target.clone());
        let (server, dir) = bound_server(&target, Some(shadow())).await;

        let out = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(target.artifact_id.to_string()),
                branch: Some(target.branch.to_string()),
                segment: "meta/ok".into(),
                kind: "doc.Note".into(),
                name: "n".into(),
                content: Some("body".into()),
            })
            .await
            .expect("bound own-target add_node must succeed");
        assert_eq!(out.snapshot, Snapshot::working(1, 1).unwrap().value());

        let id = NodeIdBuilder::new(&target).segment("meta/ok").build();
        let node = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            node.version.version_start.is_working(),
            "bound own-target write lands in the working band"
        );
    }

    /// A BOUND spawn writing to its OWN pinned target WITH a fixed identity
    /// SUCCEEDS on a FILE leg too: `create_file` lands bytes on disk and mints
    /// the whole-file node — the authority gate is transparent to a legitimate
    /// pinned write.
    #[tokio::test]
    async fn tools_gdd_bound_own_target_create_file_succeeds() {
        let target = artifact();
        let scope = Scope::Artifact(target.clone());
        let (server, dir) = bound_server(&target, Some(shadow())).await;
        let path = dir.path().join("new.go").to_str().unwrap().to_string();

        server
            .run_create_file(scope, target.clone(), path.clone(), SRC.into())
            .await
            .expect("bound own-target create_file must succeed");
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            SRC,
            "bound own-target create landed bytes on disk"
        );
    }
}
