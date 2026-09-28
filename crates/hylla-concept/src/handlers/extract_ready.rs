//! Store-backed `hylla_concept_extract_ready` + `hylla_concept_extract_mark_done`
//! — the per-artifact gate + close-the-loop marker for the concept EXTRACT
//! phase (SPEC §4.11.1 phase 1: "Phases 1–2 fire per-artifact once ALL that
//! artifact's summaries are done").
//!
//! An artifact is READY for the extract phase when BOTH:
//!   1. its summary FRONTIER is EMPTY — every eligible node is summarized, using
//!      the SAME containment/eligibility predicate `hylla-enrich` gates
//!      enrichment on ([`hylla_enrich::enrichment_ready`]); LEVEL is never
//!      consulted (per that crate's own frontier contract), and
//!   2. no extract-done MARKER has been written yet.
//!
//! [`mark_extract_done`] writes that durable marker through a plain `apply()`
//! [`ChangeSet`] (no libsql schema change — the marker is an ordinary graph
//! node) so a restarted process re-emits ONLY unmarked artifacts: presence of
//! the marker, not any in-memory flag, is the durable "extraction complete"
//! record.
//!
//! **Why the marker is a CORPUS node, not an artifact node.** The marker MUST
//! NOT enter the per-artifact ENRICHMENT frontier: no declaration classes
//! `concept.ExtractDone`, so an artifact-scoped marker would stop that
//! artifact's frontier with an undeclared-kind error. Living at [`Scope::Corpus`] (like the concept nodes
//! themselves) keeps it structurally invisible to every artifact-scoped
//! enrichment read, and its id encodes the artifact so it stays per-artifact.

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_enrich::{EligibilityPolicy, EnrichmentStore, HandlerError, enrichment_ready};
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Edge, EdgeQuery, Node, NodeCore, NodeId, NodeIdBuilder,
    NodeQuery, Scope, SnapshotPredicate, SnapshotWindow, corpus_concept_namespace,
};
use hylla_storage::{Storage, StorageError};
use smol_str::SmolStr;
use thiserror::Error;

use crate::handlers::submit::CONCEPT_VERSION;

/// The structural kind of an extract-done marker node. A dedicated
/// `concept.*` kind (distinct from `concept.Concept`) so a kind-filtered
/// concept query never mistakes a marker for a real concept node.
pub const EXTRACT_DONE_KIND: &str = "concept.ExtractDone";

/// The fixed first id segment every extract-done marker sits under, keeping
/// markers namespaced away from concept slugs within the corpus id space.
const EXTRACT_DONE_SEGMENT: &str = "__extract_done__";

/// The deterministic corpus-scope [`NodeId`] of `artifact`'s extract-done
/// marker: `__corpus__@concepts/__extract_done__/<artifact_id>@<branch>`. Built
/// under [`corpus_concept_namespace`] so [`hylla_model::NodeCore::validate`]'s
/// AF8 id↔scope check passes for the [`Scope::Corpus`] marker, with the
/// artifact ref rendered as a trailing segment to keep the marker per-artifact.
#[must_use]
pub fn extract_done_marker_id(artifact: &ArtifactRef) -> NodeId {
    NodeIdBuilder::new(&corpus_concept_namespace())
        .segment(EXTRACT_DONE_SEGMENT)
        .segment(artifact.to_string())
        .build()
}

/// Errors from the extract-phase gate/marker handlers.
#[derive(Debug, Error)]
pub enum ExtractReadyError {
    /// A direct storage read/write (marker lookup or marker write) failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// Computing the summary frontier via `hylla-enrich` failed (a
    /// plan-construction error or a propagated store error).
    #[error(transparent)]
    Enrich(#[from] HandlerError<StorageError>),
    /// C4 (SOL MINOR): a node exists at the deterministic extract-done marker id
    /// but its `kind` is NOT [`EXTRACT_DONE_KIND`] — a drifted or foreign node
    /// squatting the marker id. Fail LOUD (never treat it as "extraction done":
    /// that would silently suppress the artifact's extraction forever) so the
    /// corruption surfaces instead of a silent skip.
    #[error("corrupt extract-done marker at `{id}`: expected kind `{expected}`, found `{found}`")]
    CorruptMarker {
        /// The marker node id whose occupant has the wrong kind.
        id: String,
        /// The kind a real marker must carry ([`EXTRACT_DONE_KIND`]).
        expected: &'static str,
        /// The kind actually found at the marker id.
        found: String,
    },
}

/// One artifact's extract-phase readiness, as reported by [`extract_ready`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractReadyStatus {
    /// `true` iff the artifact is ready to run the concept extract phase NOW:
    /// its summary frontier is empty AND it is not already marked done.
    pub ready: bool,
    /// How many dep-leveled ready units the summary frontier still holds
    /// (`0` = every eligible node summarized). Reported (never a silent bool)
    /// so a caller sees WHY an artifact is not ready.
    pub summary_frontier_remaining: u64,
    /// `true` iff an extract-done marker already exists for the artifact — the
    /// durable "extraction complete" record a restart re-reads.
    pub already_marked: bool,
}

/// The outcome of [`mark_extract_done`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkExtractDoneOutcome {
    /// The marker node's corpus id.
    pub marker_id: NodeId,
    /// `true` if this call minted the marker, `false` if it already existed
    /// (an idempotent re-mark — the write is an in-place upsert either way).
    pub newly_marked: bool,
}

/// Adapts `&dyn Storage` to [`hylla_enrich::EnrichmentStore`] so the
/// enrichment frontier logic runs against this crate's storage port without
/// coupling to the full `Storage` surface (mirrors `hylla-mcp`'s own adapter;
/// `dyn Storage` cannot itself carry the port's associated `Error`).
struct EnrichAdapter<'a>(&'a dyn Storage);

#[async_trait]
impl EnrichmentStore for EnrichAdapter<'_> {
    type Error = StorageError;

    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
        self.0.get_node(scope, id).await
    }

    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
        self.0.nodes(q)
    }

    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.0.edges(q)
    }

    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        self.0.apply(cs).await
    }
}

/// Whether `artifact`'s extract-done marker already exists. A `NodeNotFound`
/// is the normal "not yet marked" answer (mapped to `false`), never an error.
///
/// C4 (SOL MINOR): a node found at the deterministic marker id is a real marker
/// ONLY if its `kind` is [`EXTRACT_DONE_KIND`]. A node of any OTHER kind squatting
/// that id (a drift/foreign write) is NOT completion — treating it as "done" would
/// silently suppress the artifact's extraction. The kind is verified here and a
/// mismatch is a fail-loud [`ExtractReadyError::CorruptMarker`], never a silent
/// `true`.
async fn marker_exists(
    store: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<bool, ExtractReadyError> {
    match store
        .get_node(&Scope::Corpus, &extract_done_marker_id(artifact))
        .await
    {
        Ok(node) if node.core.kind == EXTRACT_DONE_KIND => Ok(true),
        Ok(node) => Err(ExtractReadyError::CorruptMarker {
            id: node.core.id.to_string(),
            expected: EXTRACT_DONE_KIND,
            found: node.core.kind.to_string(),
        }),
        Err(StorageError::NodeNotFound { .. }) => Ok(false),
        Err(e) => Err(ExtractReadyError::Storage(e)),
    }
}

/// Reports whether `artifact` is ready for the concept extract phase AS OF `at`:
/// its summary frontier ([`hylla_enrich::enrichment_ready`] over the artifact
/// scope, at the pin) is empty AND it carries no extract-done marker.
///
/// An artifact with zero eligible nodes has a vacuously-empty frontier — it
/// reports ready (an extract pass over it simply finds no concepts, then marks
/// done), which is the fail-safe direction (never a stuck queue).
///
/// `policy` is the declared eligibility the summary frontier was built under,
/// so "every eligible node is summarized" means the same thing here as there.
///
/// # Errors
/// [`ExtractReadyError::Storage`] on a marker-lookup failure;
/// [`ExtractReadyError::Enrich`] if the frontier computation fails, including
/// a node kind the declaration does not class.
pub async fn extract_ready(
    store: &dyn Storage,
    policy: &dyn EligibilityPolicy,
    artifact: &ArtifactRef,
    at: SnapshotPredicate,
) -> Result<ExtractReadyStatus, ExtractReadyError> {
    let already_marked = marker_exists(store, artifact).await?;

    let adapter = EnrichAdapter(store);
    let scope = Scope::Artifact(artifact.clone());
    let batch = enrichment_ready(&adapter, policy, &scope, at).await?;
    let summary_frontier_remaining = batch.units.len() as u64;

    Ok(ExtractReadyStatus {
        ready: summary_frontier_remaining == 0 && !already_marked,
        summary_frontier_remaining,
        already_marked,
    })
}

/// Writes `artifact`'s durable extract-done marker through a plain `apply()`
/// [`ChangeSet`] — the close-the-loop primitive an extract agent calls once it
/// has processed the artifact, so [`extract_ready`] stops re-emitting it (and a
/// restarted process re-emits ONLY still-unmarked artifacts).
///
/// Idempotent: the marker is written at the fixed committed [`CONCEPT_VERSION`]
/// band under a deterministic id, so a re-mark is a byte-identical in-place
/// upsert, never a forward-only rejection or a duplicate history row (the same
/// BC1 committed-band contract every concept node uses — never a working-looking
/// band a GDD/reconcile sweep would treat as residue).
///
/// `newly_marked` reflects the marker's ABSENCE at the pre-write check: `true`
/// means no marker existed when this call looked, `false` means one already did.
/// C3 (SOL MINOR) honesty caveat: `apply` exposes no insert-vs-update signal for
/// an equal-band idempotent upsert, so under a CONCURRENT first-mark race both
/// callers can observe absence and both report `newly_marked=true`. This flag is
/// therefore ADVISORY under concurrency — the marker's idempotency means
/// suppression stays correct regardless of which flag each caller sees; only the
/// informational count races. After the write a post-apply re-read CONFIRMS the
/// marker is durably present (fail-loud on a silently-lost write), so a `false`
/// from a corrupt-kind occupant surfaces as [`ExtractReadyError::CorruptMarker`]
/// rather than a spurious success.
///
/// # Errors
/// [`ExtractReadyError::Storage`] on the marker read or write;
/// [`ExtractReadyError::CorruptMarker`] if a wrong-kind node squats the marker id.
pub async fn mark_extract_done(
    store: &dyn Storage,
    artifact: &ArtifactRef,
) -> Result<MarkExtractDoneOutcome, ExtractReadyError> {
    let marker_id = extract_done_marker_id(artifact);
    let newly_marked = !marker_exists(store, artifact).await?;

    let marker = Node {
        core: NodeCore {
            id: marker_id.clone(),
            scope: Scope::Corpus,
            kind: SmolStr::from(EXTRACT_DONE_KIND),
            name: SmolStr::from(artifact.to_string()),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(CONCEPT_VERSION),
        enrichment: None,
    };
    store
        .apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![marker],
            edges: Vec::new(),
        })
        .await?;

    // C3 (SOL MINOR) post-apply re-read: a successful `apply` MUST leave the
    // marker durably present. A `false` here would mean the write was silently
    // lost or a wrong-kind node squats the id — either way fail loud rather than
    // report a bogus success (the re-read also re-runs the C4 kind check).
    if !marker_exists(store, artifact).await? {
        return Err(ExtractReadyError::CorruptMarker {
            id: marker_id.to_string(),
            expected: EXTRACT_DONE_KIND,
            found: "<absent after write>".to_string(),
        });
    }

    Ok(MarkExtractDoneOutcome {
        marker_id,
        newly_marked,
    })
}
