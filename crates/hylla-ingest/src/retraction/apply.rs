//! Retraction APPLY pipeline (Wt2c2a) — the WRITE side that turns parsed
//! [`RetractionEvent`]s into durable graph state, the counterpart to this
//! module's read side (`mod.rs` clients + parsers).
//!
//! For every event whose normalized DOI resolves to a bound paper node
//! (`doi_bindings`, seeded at `--doi` doc ingest by Wt2c2b) UNDER THE RUN TARGET
//! artifact (DL-46 scoping, W2), one sync run:
//! - mints an `external.RetractionNotice` node + a `depends_on` verb edge
//!   (`retracts|corrects|concern|reinstates`, [`super::RetractionKind::verb`]) FROM the
//!   notice TO the paper node — the graph-visible provenance link — via plain
//!   [`Storage::apply`] (STRUCTURAL leg);
//! - sets the paper node's `veracity` ([`veracity_for`]) via
//!   [`Storage::apply_cas`] under [`CasIntent::VeracityWrite`] (VERACITY leg),
//!   so the flip is lost-update-free (anchored on `version_start` +
//!   content-fingerprint) AND versioned (window-closed — a pre-retraction
//!   `as_of` read still sees the old value, INV-118);
//! - records the raw evidence via [`Storage::record_external_facts`] (the
//!   append-only, DOI-keyed poisoning-defense trail, NOT a graph write).
//!
//! # Split write shape (W3 / G7 / H6)
//! The two legs are SEPARATE storage calls by contract: a `VeracityWrite` batch
//! carries ONLY its anchored paper root (a stowaway notice/edge would ride an
//! unguarded in-place upsert), and structural mints carry ONLY the notice/edge
//! (no ungated veracity). Each structural scope lands in its own atomic `apply`;
//! each paper root's veracity lands in its own single-root `apply_cas` (one CAS
//! per root so a contended paper never blocks another DOI). The single-scope
//! [`ChangeSet`] invariant still holds per batch (a cross-scope batch is
//! unrepresentable, never silently coerced).
//!
//! # Idempotency
//! Notice-node id + edge identity are DETERMINISTIC in `(artifact, doi)`, so a
//! re-run upserts the same identity-triple rows (window-close + re-open, never a
//! duplicate at HEAD) — SPEC identity-triple upsert semantics. External-fact
//! rows are append-only BY DESIGN (evidence history), not duplicates.
//!
//! # Unmatched DOIs
//! An event whose DOI has no binding is COUNTED + REPORTED
//! ([`RetractionApplyReport::unmatched`]) with ZERO writes — never silently
//! dropped (SPEC §1.1.22 NO SILENT CAPS).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use futures::TryStreamExt;
use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Node, NodeCore, NodeId,
    NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::{
    CasDriftCause, CasExpectation, CasIntent, ExternalFact, Storage, StorageError, VeracityAnchor,
};
use smol_str::SmolStr;
use thiserror::Error;

use super::{RetractionError, RetractionEvent, RetractionSource, normalize_doi};

/// `<algo-name>@<semver>` provenance stamped on every retraction edge — the
/// authority-sourced weight write, distinct from a tree-sitter/LLM edge.
const RETRACTION_ALGO: &str = "retraction-ingest@0.1.0";

/// Bounded fresh-read CAS retry cap for one paper root's veracity flip (W1).
/// A [`StorageError::CasDrift`] means a concurrent writer advanced the paper
/// between this pipeline's read and its [`Storage::apply_cas`]; the fix is to
/// RE-READ, rebuild the anchor off the new open row, and re-issue — NOT to
/// clobber. The cap makes a pathologically contended paper (a writer winning
/// every race) surface as a typed [`RetractionExhaustion`] in the report rather
/// than spin forever. Distinct from the adapter's INTERNAL lock-contention
/// retry (`CAS_BUSY_MAX_ATTEMPTS`): this counts genuine DRIFT rebuilds, that
/// counts transient `BUSY`/`LOCKED`.
const MAX_CAS_ATTEMPTS: u32 = 8;

/// The `veracity` a retraction lifecycle state asserts on the paper node
/// (INV-217's fixed three-value map over retraction kinds).
///
/// - [`super::RetractionKind::Retracted`] → `Some(0.0)` — withdrawn from the record.
/// - [`super::RetractionKind::Concern`] → `Some(0.5)` — flagged, not withdrawn.
/// - [`super::RetractionKind::Corrected`] → `Some(0.5)` — SPEC unlists a distinct
///   correction value; `mod.rs` documents "Correction≈concern-tier", so it maps
///   to the concern midpoint (never a fabricated third constant).
/// - [`super::RetractionKind::Reinstated`] → `None` — a reversal RESTORES the node to
///   "no external fact asserted" (the only truthful legacy value, DL-33 OQ1),
///   NOT a fabricated `1.0` measurement.
///
/// `f32` in `[0.0, 1.0]` — validated fail-loud by [`NodeCore::validate`](hylla_model::Validate::validate) inside
/// `apply`, so a future out-of-band value cannot land silently.
#[must_use]
pub fn veracity_for(kind: super::RetractionKind) -> Option<f32> {
    use super::RetractionKind::{Concern, Corrected, Reinstated, Retracted};
    match kind {
        Retracted => Some(0.0),
        Concern | Corrected => Some(0.5),
        Reinstated => None,
    }
}

/// What one [`apply_retractions`] sync run did — every count is REAL (observed
/// while writing), never a placeholder, so a caller can positively confirm the
/// run's effect and surface unmatched DOIs.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RetractionApplyReport {
    /// Events that resolved to at least one bound paper node (a write happened).
    pub events_matched: u64,
    /// `external.RetractionNotice` nodes minted (one per binding match).
    pub notices_minted: u64,
    /// Verb edges minted FROM notice TO paper (one per binding match).
    pub edges_minted: u64,
    /// Paper nodes whose `veracity` was (re)written (one per binding match).
    pub veracity_writes: u64,
    /// Previously-open version windows closed by the STRUCTURAL leg's atomic
    /// `apply` (notice/edge identity-triple re-open) — the real-time-travel
    /// proof for the provenance graft (L6: split from the veracity axis so a
    /// caller can attribute each closed window to the leg that closed it).
    pub structural_windows_closed: u64,
    /// Previously-open version windows closed by the VERACITY CAS leg (a paper
    /// root's prior `veracity` row window-closed as the flip lands) — the
    /// real-time-travel proof for the veracity axis (L6: split from the
    /// structural axis; a pre-flip `as_of` read still sees the old value).
    pub veracity_windows_closed: u64,
    /// External-fact evidence rows appended (one per matched event).
    pub facts_recorded: u64,
    /// Distinct scopes that took an atomic `apply` (see module scope-batching).
    pub scopes_applied: u64,
    /// Normalized DOIs of events with NO binding — reported, never dropped.
    pub unmatched: Vec<String>,
    /// DOIs with NO in-scope binding whose bindings ALL resolved to a DIFFERENT
    /// artifact than the run's target (DL-46 artifact scoping, W2/L5): pushed
    /// ONLY when `in_scope` is EMPTY — a DOI with even one in-scope binding is
    /// PROCESSED, so it never appears here (L5 truth: a processed DOI is never a
    /// skipped DOI). Counted + surfaced (NO SILENT CAPS) rather than silently
    /// rewritten at the wrong artifact's band. Ascending, deduped.
    pub skipped_out_of_scope: Vec<String>,
    /// DOIs FULLY idempotent for a given paper root (DL-51.2 / M2): the root
    /// already carried the winner's target `veracity` AND the winner's verb edge
    /// (notice→paper, `relation_kind`) was already present at HEAD — only THEN is
    /// a re-run a true no-op (both legs skipped, no CAS, no notice re-upsert),
    /// which preserves a real `hylla_submit_summary` enrichment on the notice and
    /// keeps a crash-redo cost-free. Veracity-equality ALONE is NOT idempotent (a
    /// Concern→Corrected transition shares veracity 0.5 but must still mint the
    /// `corrects` edge). PER-PAPER-ROOT: a DOI whose bindings split (one root
    /// idempotent, another writes) appears here ONCE for the skipped root AND
    /// still records the other root's write. Deduped per DOI, ascending (BTreeMap
    /// group iteration).
    pub skipped_idempotent: Vec<String>,
    /// Paper roots whose veracity CAS observed a CONCURRENT writer advance HEAD
    /// to/beyond the run's derived band mid-flight (DL-51.1): head-aware band
    /// derivation makes a COMMITTED head never block on the common path, so this
    /// is populated ONLY by a genuine concurrent race in [`write_veracity_cas`] —
    /// the flip is reported, NEVER a backward clobber. Empty on an uncontended
    /// run.
    pub forward_blocked: Vec<RetractionForwardConflict>,
    /// Matched paper roots whose HEAD sits at a NON-committed (working-band) GDD
    /// snapshot (DL-51.3 / M3): a retraction veracity write derives a COMMITTED
    /// band, and clobbering an in-progress working row would corrupt a live GDD
    /// session — so the DOI is reported here and BOTH legs are skipped, never
    /// written. Deterministic order (ascending by DOI group).
    pub working_band_blocked: Vec<RetractionWorkingBandConflict>,
    /// DOIs whose deterministic notice id collided with a PRE-EXISTING node of a
    /// FOREIGN kind (not `external.RetractionNotice`) at HEAD (DL-51.4 / M4): the
    /// foreign node is NEVER closed/overwritten (that would be an unguarded
    /// side-write of someone else's node) — the DOI is reported here and skipped
    /// entirely, siblings unaffected. Empty unless a node-id segment collision
    /// exists (the escaping class itself stays routed to AF8).
    pub notice_collisions: Vec<RetractionNoticeCollision>,
    /// Paper roots whose veracity CAS lost [`MAX_CAS_ATTEMPTS`] drift races in a
    /// row (W1): a persistently-contended root, surfaced typed so the run
    /// continues to every other DOI while the loser is auditable — never a
    /// silent drop and never a whole-run abort.
    pub retry_exhausted: Vec<RetractionExhaustion>,
    /// Paper roots the adapter REFUSED mid-flight because their open row had
    /// moved into a live GDD working band. Separate axis from both siblings:
    /// [`Self::working_band_blocked`] is observed BEFORE any write, and
    /// [`Self::retry_exhausted`] is a lost RACE — this is a STANDING condition
    /// that no re-read clears, so it is recorded on the first attempt with the
    /// adapter's remedy intact rather than reduced to an attempt count.
    pub working_band_refused: Vec<RetractionWorkingBandRefusal>,
    /// Total genuine-DRIFT CAS rebuilds across the whole run (W1) — a re-read +
    /// re-anchor + re-issue after a [`StorageError::CasDrift`]. `0` on an
    /// uncontended run (the idempotent re-run proof: read-check-skip issues NO
    /// CAS, so this stays `0` — no churn).
    pub cas_retries: u64,
    /// Per-DOI DISAGREEMENTS this run resolved (SPEC §1.1.22 NO SILENT CAPS,
    /// orch ruling 2026-07-14): every matched DOI whose events carried MORE
    /// THAN ONE distinct [`super::RetractionKind`]. The winner was chosen
    /// deterministically ([`select_winner`]) and EVERY event still recorded as
    /// evidence, but the disagreement is surfaced here — count = `.len()`, never
    /// a silent last-write-wins. Deterministic order (ascending by DOI); a
    /// single-kind DOI is NOT a conflict and never appears.
    pub conflicts: Vec<RetractionConflict>,
}

/// One same-DOI retraction DISAGREEMENT resolved in a sync run: >1 distinct
/// lifecycle [`super::RetractionKind`] asserted for the same paper across the
/// three sources (orch ruling 2026-07-14). Recorded so a caller can audit WHY a
/// paper's veracity took a particular value when sources disagreed — the losing
/// assertions are still in `external_facts`, this is the resolved summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetractionConflict {
    /// The normalized DOI the sources disagreed on.
    pub doi: String,
    /// Every DISTINCT kind asserted for this DOI as opaque `fact_kind` tokens
    /// ([`super::RetractionKind::fact_token`]), ascending + deduped — the full
    /// disagreement set (always `len >= 2`), deterministic regardless of input
    /// order.
    pub kinds: Vec<&'static str>,
    /// The winning kind's `fact_token` — the assertion that set the paper's
    /// veracity ([`select_winner`]: latest date, then source priority RW >
    /// Crossref > OpenAlex).
    pub winner: &'static str,
    /// The winning event's source token ([`super::RetractionSource::token`]) —
    /// the authority whose assertion prevailed.
    pub winner_source: &'static str,
}

/// One paper root whose HEAD was advanced to/beyond the run's derived band by a
/// CONCURRENT writer between the pipeline's fresh read and its CAS (DL-51.1).
/// Head-aware band derivation makes a committed head never block on the common
/// path; this records the residual concurrent-race case so an operator sees WHY
/// a matched retraction did not flip veracity — writing at/behind the newer HEAD
/// would be a lost-update clobber, not an advance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetractionForwardConflict {
    /// The normalized DOI whose paper root could not advance.
    pub doi: String,
    /// The paper root node whose HEAD blocked the write (its `NodeId` as text).
    pub node_id: String,
    /// The paper root's current open-row `version_start` (packed `i64`).
    pub head_snapshot: i64,
    /// The run's derived veracity-write snapshot (packed `i64`) — `<=` head after
    /// a concurrent advance, hence the block.
    pub target_snapshot: i64,
}

/// One matched paper root whose HEAD sits at a NON-committed working-band GDD
/// snapshot (DL-51.3 / M3). Recorded so an operator sees WHY the retraction was
/// held: a committed veracity band cannot be derived forward of an in-progress
/// working row without corrupting a live GDD session, so the write is refused
/// (never a clobber, never a silent skip).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetractionWorkingBandConflict {
    /// The normalized DOI whose paper root is at a working band.
    pub doi: String,
    /// The working-band paper root node (its `NodeId` as text).
    pub node_id: String,
    /// The paper root's working-band open-row `version_start` (packed `i64`;
    /// `value % SCALE != 0`).
    pub head_snapshot: i64,
}

/// One DOI whose deterministic notice id collided with a pre-existing FOREIGN
/// node at HEAD (DL-51.4 / M4). Recorded so an operator sees WHY the DOI was
/// skipped: minting the notice would ON CONFLICT overwrite a node of a different
/// kind (e.g. a `file.Source`) — an unguarded destructive side-write — so the
/// notice/edge/veracity legs are all refused for this DOI while siblings run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetractionNoticeCollision {
    /// The normalized DOI whose notice id collided.
    pub doi: String,
    /// The colliding node id (its `NodeId` as text).
    pub node_id: String,
    /// The FOREIGN kind found at that id (not `external.RetractionNotice`).
    pub found_kind: String,
}

/// One paper root whose veracity CAS exhausted [`MAX_CAS_ATTEMPTS`] drift
/// rebuilds (W1). A persistently-contended root, surfaced typed + non-fatal so
/// the run finishes every other DOI and the loser is auditable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetractionExhaustion {
    /// The normalized DOI whose paper root kept losing the race.
    pub doi: String,
    /// The contended paper root node (its `NodeId` as text).
    pub node_id: String,
    /// How many drift rebuilds were attempted before giving up (=
    /// [`MAX_CAS_ATTEMPTS`]).
    pub attempts: u32,
}

/// One paper root whose veracity CAS the adapter refused because the row sits in
/// a live GDD working band — a session edit landed between this run's fresh read
/// and the adapter's in-transaction gate. Carries the refusal DETAIL because the
/// adapter's `To proceed:` remedy is the operator's only actionable output, and
/// a count-only entry would discard it (NO SILENT CAPS).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetractionWorkingBandRefusal {
    /// The normalized DOI whose paper root was refused.
    pub doi: String,
    /// The refused paper root node (its `NodeId` as text).
    pub node_id: String,
    /// The adapter's verbatim refusal detail, remedy tail included.
    pub detail: String,
}

/// Errors from [`apply_retractions`]. Typed variants (branched, never
/// string-matched): a storage/backend failure, a malformed DOI, a binding
/// pointing at a corpus scope no paper root can legitimately occupy, or a
/// mis-shaped veracity CAS batch (a wire construction bug).
#[derive(Debug, Error)]
pub enum RetractionApplyError {
    /// A storage read/write failed (binding lookup, `get_node`, `apply`, fact
    /// record) — propagated fail-loud, including a binding whose `node_id` has
    /// no row ([`StorageError::NodeNotFound`], a corrupt binding).
    #[error("retraction apply storage: {0}")]
    Storage(#[from] StorageError),
    /// A retraction event carried a DOI that normalizes to empty — a producer
    /// bug surfaced loud rather than joined against an empty key.
    #[error("retraction apply DOI: {0}")]
    Doi(#[from] RetractionError),
    /// Head-aware run-band derivation overflowed `i64` at [`Snapshot::SCALE`]
    /// (DL-51.1): a pathological matched-head band near `i64::MAX / SCALE`.
    /// Fail-loud rather than wrap into a negative band.
    #[error("retraction run-band derivation: {0}")]
    BandDerivation(#[from] hylla_model::ModelError),
    /// A `doi_bindings` row pointed at [`Scope::Corpus`]; paper roots are
    /// artifact-scoped (`--doi` binds a `doc.Doc` root), so a corpus binding is
    /// a corrupt registry entry, not a silently-skippable one.
    #[error("retraction binding for DOI {doi:?} is corpus-scoped; paper roots are artifact-scoped")]
    CorpusScopedBinding {
        /// The offending DOI.
        doi: String,
    },
    /// M-D1b ruling 6 (up-front committedness, NIT consistency w/ the ingest
    /// entry): the run's meta-derived FLOOR `snapshot` is NOT COMMITTED — a
    /// working sub-sequence (`value % SCALE != 0`) or a negative multiple of
    /// [`Snapshot::SCALE`]. The head-aware band derivation floors on
    /// `snapshot.band()`, which SILENTLY TRUNCATES a working floor's
    /// sub-sequence (e.g. `working(5,7).band() == 5`) — so an accidental
    /// working floor would band-truncate instead of failing loud. Validated
    /// UP FRONT (before any group read/write) so a non-committed floor is a
    /// pure no-op typed reject. Production callers always pass a committed
    /// meta floor, so this never fires on the real path.
    #[error(
        "retraction rejected: run floor snapshot {attempted} is not committed (not a NON-NEGATIVE integer multiple of {scale}; a working/negative floor would silently band-truncate, M-D1b)"
    )]
    NonCommittedFloor {
        /// The non-committed floor snapshot value the run was invoked with.
        attempted: i64,
        /// The scale factor: a committed snapshot is a non-negative multiple.
        scale: i64,
    },
    /// A veracity `apply_cas` batch was built carrying a row that is NOT its
    /// anchored paper root — an extra node, an edge, or an eviction (W3/G7/H6).
    /// A `VeracityWrite` batch must carry EXACTLY its anchored, `veracity`-KEPT
    /// roots (structural mints ride plain `apply`), because `write_batch` upserts
    /// any unanchored node/edge IN PLACE with NO CAS protection — the silent
    /// side-write the caller obligation forbids. This pipeline SPLITS the writes
    /// so it never happens; the guard is fail-loud on a construction regression
    /// (a typed error, never a `debug_assert` that vanishes in release).
    #[error(
        "veracity CAS batch for node {node_id} carries an unanchored row/edge/eviction \
         (veracity batches must contain only their anchored paper roots)"
    )]
    UnanchoredVeracityBatch {
        /// The gated paper root of the mis-shaped batch (its `NodeId` as text).
        node_id: String,
    },
}

/// One matched paper root's pending veracity flip (W1/W3), collected while the
/// DOI groups are walked and drained AFTER the structural mints land. Carries
/// only identity + intent, never a pre-read row: the CAS reads the paper FRESH
/// per attempt ([`write_veracity_cas`]) so a stale read can never anchor the
/// write.
struct VeracityIntent {
    /// The paper root's scope (always `Scope::Artifact` = the run target).
    scope: Scope,
    /// The paper root node the veracity flip anchors + writes.
    node_id: NodeId,
    /// The DOI whose winner drove this flip — for report attribution.
    doi: String,
    /// The winner's target veracity ([`veracity_for`]); `None` = reinstate.
    target: Option<f32>,
}

/// A resolved DOI group's WRITE PLAN, built in phase 1 (evidence + idempotency
/// decided) and emitted in phase 2 at the head-aware run band (M1). Separating
/// planning from stamping is what lets the band derive off the MAX matched HEAD
/// (unknown until every group is read) without re-walking storage.
struct PlannedGroup {
    /// The run-target artifact scope (all in-scope bindings share it).
    scope: Scope,
    /// The normalized DOI — report attribution + veracity-intent tagging.
    doi: String,
    /// Deterministic notice id in `(target, doi)`.
    notice_id: NodeId,
    /// Notice display name (`Retraction notice: <doi>`).
    notice_name: String,
    /// The winner's target veracity ([`veracity_for`]); `None` = reinstate.
    target_v: Option<f32>,
    /// The winner's `depends_on` verb ([`super::RetractionKind::verb`]).
    verb: &'static str,
    /// An identical notice already exists at HEAD ⇒ NOT re-minted (L3: preserves
    /// a real `hylla_submit_summary` enrichment).
    notice_exists: bool,
    /// Per-paper-root actions to emit.
    bindings: Vec<PlannedBinding>,
}

/// One planned paper-root action within a [`PlannedGroup`]: which legs still
/// need to run after the M2 idempotency split (veracity write vs verb edge are
/// independently skippable).
struct PlannedBinding {
    /// The paper root node the edge points at + veracity flips.
    node_id: NodeId,
    /// Mint the verb edge (absent at HEAD) — false when only veracity differs.
    needs_edge: bool,
    /// Issue the veracity CAS (differs from HEAD) — false when only the edge is
    /// missing (Concern→Corrected shares veracity 0.5).
    needs_veracity: bool,
}

/// True when a `from → to` edge with `relation_kind == verb` is OPEN at HEAD —
/// the second half of the M2 idempotency key (veracity equality ALONE is not a
/// no-op; the winner's verb edge must also already exist). Endpoint-filtered so
/// the scan is bounded to edges between exactly this notice + paper.
async fn edge_present_at_head<S>(
    storage: &S,
    scope: &Scope,
    from: &NodeId,
    to: &NodeId,
    verb: &str,
) -> Result<bool, StorageError>
where
    S: Storage + ?Sized,
{
    let mut stream = storage.edges(EdgeQuery {
        scope: Some(scope.clone()),
        from: Some(from.clone()),
        to: Some(to.clone()),
        ..Default::default()
    });
    while let Some(edge) = stream.try_next().await? {
        if edge.relation_kind.as_deref() == Some(verb) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Applies `events` against the DOI bindings in `storage` that belong to the run
/// `target` artifact (DL-46 scoping, W2), writing provenance + veracity at
/// `snapshot` (strictly forward of every touched paper node's window).
///
/// `retrieved_at` = the caller's observation instant (epoch millis) stamped on
/// every [`ExternalFact`]; storage mints no hidden clock, so provenance time is
/// always the fetcher's.
///
/// # Artifact scoping (W2 / DL-46)
/// `target` restricts which bindings PARTICIPATE: a DOI bound under a DIFFERENT
/// artifact is NOT rewritten at this run's band — it is counted in
/// [`RetractionApplyReport::skipped_out_of_scope`] (NO SILENT CAPS), never
/// silently touched. A DOI with no binding at all stays `unmatched`. A
/// corpus-scoped binding is a corrupt registry row (paper roots are
/// artifact-scoped) and fails loud.
///
/// # Split write shape (W3 / G7 / H6)
/// Structural mints — the `external.RetractionNotice` node + the verb edge —
/// ride plain [`Storage::apply`] per scope (identity-triple upsert, idempotent
/// re-run). The veracity flip rides [`Storage::apply_cas`] under
/// [`CasIntent::VeracityWrite`] with a batch carrying ONLY its anchored paper
/// root (no notice node, no edge, no eviction — enforced by
/// [`guard_veracity_batch`], typed-error on a construction regression). ONE CAS
/// per paper root (not a multi-node batch) so a single contended root never
/// blocks another DOI's write.
///
/// # Lost-update-free veracity (W1)
/// Each flip reads the paper's open row, anchors on `version_start` +
/// [`NodeCore::content_fingerprint`], and CAS-writes forward. A concurrent
/// writer that advanced the paper between read and write drifts the CAS
/// ([`StorageError::CasDrift`]); the fix is a bounded RE-READ + re-anchor +
/// re-issue ([`MAX_CAS_ATTEMPTS`]), never a clobber — `cas_retries` counts them.
/// Idempotency (DL-51.2 / M2): a re-run is a true no-op for a paper root ONLY
/// when it already carries the winner's target veracity AND the winner's verb
/// edge — then both legs skip (`skipped_idempotent`, zero CAS). Veracity-equal
/// but edge-absent (Concern→Corrected) still mints the edge; the CAS then
/// read-check-skips on veracity alone. Persistent drift past the cap is a typed
/// `retry_exhausted` entry (the run continues to every other DOI).
///
/// # Head-aware run band (DL-51.1 / M1)
/// The run's write band is DERIVED, not fixed: `max(snapshot.band()+? floor,
/// max in-scope matched paper/notice HEAD band + 1)`. `snapshot` is the
/// meta-derived FLOOR; deriving forward of every matched head makes a crash-redo
/// with a changed winner CONVERGE structurally (a crashed write left HEAD at
/// band N → the rerun derives N+1 and lands), so a committed head never
/// forward-blocks. `forward_blocked` now records ONLY a residual concurrent-race
/// advance in the CAS. A matched head at a NON-committed working band is
/// `working_band_blocked` (M3) — refused, never clobbered.
///
/// # Same-DOI conflict resolution (orch ruling 2026-07-14)
/// Events are GROUPED by normalized DOI FIRST, so multiple assertions for one
/// paper never race to a silent order-dependent last-write-wins. Per DOI: EVERY
/// event is recorded in `external_facts` (provenance complete), but exactly ONE
/// veracity/notice/edge write lands, driven by the deterministic WINNER
/// ([`select_winner`]). A DOI whose events carry >1 distinct kind is counted +
/// listed in [`RetractionApplyReport::conflicts`], never silently collapsed.
///
/// # Errors
/// [`RetractionApplyError`] — a storage failure, a malformed DOI, a
/// corpus-scoped binding, or a mis-shaped veracity CAS batch. On error the run
/// stops; already-applied structural scopes + veracity writes stay (each is an
/// independently atomic transaction). Note a `CasDrift`/exhaustion is NOT an
/// error — it is reported and the run continues.
pub async fn apply_retractions<S>(
    storage: &S,
    events: &[RetractionEvent],
    snapshot: Snapshot,
    retrieved_at: i64,
    target: &ArtifactRef,
) -> Result<RetractionApplyReport, RetractionApplyError>
where
    S: Storage + ?Sized,
{
    // M-D1b ruling 6: validate the meta-derived FLOOR is COMMITTED UP FRONT —
    // before any group read/write — so a working/negative floor is a pure
    // no-op typed reject rather than a silent band-truncate at derivation. The
    // NIT-consistency mirror of the ingest entry's committedness guard.
    if snapshot.is_working() || snapshot.value() < 0 {
        return Err(RetractionApplyError::NonCommittedFloor {
            attempted: snapshot.value(),
            scale: Snapshot::SCALE,
        });
    }

    let mut report = RetractionApplyReport::default();
    let mut facts: Vec<ExternalFact> = Vec::new();

    // Group events by normalized DOI FIRST so a same-DOI multi-event
    // disagreement is resolved by one deterministic winner — never a silent
    // order-dependent last-write-wins. BTreeMap ⇒ ascending DOI iteration, so
    // every report vector is input-order-independent.
    let mut groups: BTreeMap<String, Vec<&RetractionEvent>> = BTreeMap::new();
    for event in events {
        // Single-sourced normalization on the MATCHING side (mirrors the binding
        // side): re-normalize is idempotent + fails loud on an empty DOI.
        let doi = normalize_doi(&event.doi)?;
        groups.entry(doi).or_default().push(event);
    }

    // ---- PHASE 1: resolve every DOI group, record evidence, decide idempotency
    // and PLAN the writes — WITHOUT stamping a band. Head-aware band derivation
    // (M1) needs the max matched-HEAD band, known only after every group is read.
    let mut planned: Vec<PlannedGroup> = Vec::new();
    let mut max_head_band: Option<i64> = None;

    for (doi, evs) in &groups {
        let bindings = storage.doi_bindings(doi).await?;
        if bindings.is_empty() {
            report.unmatched.push(doi.clone());
            continue;
        }

        // Partition bindings by the run target (W2): only a binding under
        // `target` participates; a corpus binding is corrupt (fail-loud); an
        // artifact binding for a DIFFERENT artifact is out-of-scope (reported,
        // never written at the wrong band).
        let mut in_scope: Vec<&hylla_storage::DoiBinding> = Vec::new();
        let mut saw_out_of_scope = false;
        for binding in &bindings {
            match &binding.scope {
                Scope::Corpus => {
                    return Err(RetractionApplyError::CorpusScopedBinding { doi: doi.clone() });
                }
                Scope::Artifact(a) if a == target => in_scope.push(binding),
                Scope::Artifact(_) => saw_out_of_scope = true,
            }
        }
        if in_scope.is_empty() {
            // L5: a DOI with NO in-scope binding does not participate — no
            // facts, no writes. Reported `skipped_out_of_scope` ONLY because it
            // was bound under OTHER artifact(s) (a truly unbound DOI already
            // `continue`d as `unmatched` above). A DOI with even ONE in-scope
            // binding is PROCESSED and never reaches here — so a processed DOI
            // never appears in a skipped vector (the L5 truth).
            if saw_out_of_scope {
                report.skipped_out_of_scope.push(doi.clone());
            }
            continue;
        }

        // Provenance-complete: record EVERY event as evidence (winner AND
        // losers) for a PARTICIPATING DOI, so the full disagreement trail
        // replays from external_facts.
        report.events_matched += evs.len() as u64;
        for event in evs {
            facts.push(ExternalFact {
                doi: doi.clone(),
                fact_kind: event.kind.fact_token().to_string(),
                source: event.source.token().to_string(),
                // RetractionEvent is not Serialize; build the opaque payload by
                // hand (storage never parses it — lossless capture is enough).
                payload_json: serde_json::json!({
                    "doi": doi,
                    "kind": event.kind.fact_token(),
                    "source": event.source.token(),
                    "date": event.date,
                })
                .to_string(),
                retrieved_at,
            });
        }

        // Deterministic winner drives the SINGLE veracity/notice/edge write.
        let winner = select_winner(evs);
        // Distinct kinds (ascending, deduped) → >1 is a reported conflict.
        let distinct: BTreeSet<super::RetractionKind> = evs.iter().map(|e| e.kind).collect();
        if distinct.len() > 1 {
            report.conflicts.push(RetractionConflict {
                doi: doi.clone(),
                kinds: distinct.iter().map(|k| k.fact_token()).collect(),
                winner: winner.kind.fact_token(),
                winner_source: winner.source.token(),
            });
        }

        // L7: ONE physical notice per DOI group (deterministic id in
        // (target, doi)); N edges (one per bound paper root). The verb rides the
        // EDGE, so the notice is verb-independent.
        let scope = Scope::Artifact(target.clone());
        let notice_id: NodeId = NodeIdBuilder::new(target)
            .segment("_retraction")
            .segment(doi)
            .build();
        let notice_name = format!("Retraction notice: {doi}");
        let target_v = veracity_for(winner.kind);
        let verb = winner.kind.verb();

        // M4: notice-id existence probe. A FOREIGN-kind node at the deterministic
        // id is a COLLISION — report + skip the whole DOI, NEVER close/overwrite
        // it (minting would ON CONFLICT clobber someone else's node with no CAS).
        // An existing notice of the right kind is re-used (L3: no enrichment-
        // nulling re-upsert). Probed ONCE per DOI here (not per binding).
        let notice_head = match storage.get_node(&scope, &notice_id).await {
            Ok(existing) => Some(existing),
            Err(StorageError::NodeNotFound { .. }) => None,
            Err(e) => return Err(e.into()),
        };
        if let Some(existing) = &notice_head
            && existing.core.kind != "external.RetractionNotice"
        {
            report.notice_collisions.push(RetractionNoticeCollision {
                doi: doi.clone(),
                node_id: notice_id.to_string(),
                found_kind: existing.core.kind.to_string(),
            });
            continue;
        }
        let notice_exists = notice_head
            .as_ref()
            .is_some_and(|n| n.core.name == notice_name);
        let notice_band = notice_head.map(|n| n.version.version_start.band());

        // Per-paper-root planning: decide idempotency + which legs each root
        // still needs, and fold each processed HEAD's band into the run-band max.
        let mut group_bindings: Vec<PlannedBinding> = Vec::new();
        let mut pushed_idempotent = false;
        for binding in in_scope {
            let paper_head = storage.get_node(&binding.scope, &binding.node_id).await?;

            // M3: a matched HEAD at a NON-committed working band cannot take a
            // committed veracity band without corrupting a live GDD session —
            // report + skip this root (both legs), siblings unaffected.
            if paper_head.version.version_start.is_working() {
                report
                    .working_band_blocked
                    .push(RetractionWorkingBandConflict {
                        doi: doi.clone(),
                        node_id: binding.node_id.to_string(),
                        head_snapshot: paper_head.version.version_start.value(),
                    });
                continue;
            }

            let veracity_matches = paper_head.core.veracity == target_v;
            let edge_present =
                edge_present_at_head(storage, &binding.scope, &notice_id, &binding.node_id, verb)
                    .await?;

            // M2 idempotency key: FULLY idempotent ONLY when veracity AND the
            // winner's verb edge already exist at HEAD. Veracity-equal-but-edge-
            // absent (Concern→Corrected) is NOT idempotent — the edge still mints.
            // Deduped per DOI; a mixed-binding DOI reports here for its skipped
            // root AND still plans the other root's write (per-paper-root truth).
            if veracity_matches && edge_present {
                if !pushed_idempotent {
                    report.skipped_idempotent.push(doi.clone());
                    pushed_idempotent = true;
                }
                continue;
            }

            let head_band = paper_head.version.version_start.band();
            max_head_band = Some(max_head_band.map_or(head_band, |m| m.max(head_band)));
            group_bindings.push(PlannedBinding {
                node_id: binding.node_id.clone(),
                needs_edge: !edge_present,
                needs_veracity: !veracity_matches,
            });
        }

        if !group_bindings.is_empty() {
            // M1: a RE-USED notice's HEAD band also floors the derived band so a
            // fresh edge from it never predates its own source node.
            if notice_exists && let Some(nb) = notice_band {
                max_head_band = Some(max_head_band.map_or(nb, |m| m.max(nb)));
            }
            planned.push(PlannedGroup {
                scope,
                doi: doi.clone(),
                notice_id,
                notice_name,
                target_v,
                verb,
                notice_exists,
                bindings: group_bindings,
            });
        }
    }

    // ---- PHASE 2: derive the head-aware run band (M1), then stamp + emit. The
    // caller's `snapshot` is the meta-derived FLOOR; the effective band is
    // forward of every matched HEAD, so a crashed-then-changed-winner rerun
    // CONVERGES (derives HEAD+1) instead of forward-blocking. No matched head ⇒
    // nothing planned ⇒ the floor is unused.
    let effective = match max_head_band {
        Some(head) => Snapshot::committed(snapshot.band().max(head + 1))?,
        None => snapshot,
    };

    // Structural mints (notice node + verb edge) per scope — plain `apply`.
    let mut structural: HashMap<Scope, (Vec<Node>, Vec<Edge>)> = HashMap::new();
    // Veracity flips drained AFTER structural lands so each CAS reads a settled
    // graph (structural touches only notice/edge identities, never the paper).
    let mut veracity_intents: Vec<VeracityIntent> = Vec::new();
    for pg in &planned {
        let position = crate::position::published_position(storage, &pg.scope).await?;
        let axes = hylla_model::AxisWindows::open(position)
            .map_err(hylla_storage::IngestPositionError::from)
            .map_err(StorageError::from)?;
        if !pg.notice_exists {
            structural
                .entry(pg.scope.clone())
                .or_default()
                .0
                .push(Node {
                    core: NodeCore {
                        id: pg.notice_id.clone(),
                        scope: pg.scope.clone(),
                        kind: SmolStr::from("external.RetractionNotice"),
                        name: SmolStr::from(pg.notice_name.clone()),
                        locator: None,
                        content: None,
                        veracity: None,
                        embedding_rejected: false,
                        external_calls: Vec::new(),
                        split_label: None,
                        structural_only: false,
                    },
                    axes,
                    version: SnapshotWindow::open(effective),
                    enrichment: None,
                });
            report.notices_minted += 1;
        }
        for b in &pg.bindings {
            if b.needs_edge {
                structural
                    .entry(pg.scope.clone())
                    .or_default()
                    .1
                    .push(Edge {
                        from: pg.notice_id.clone(),
                        to: b.node_id.clone(),
                        edge_family: EdgeFamily::DependsOn,
                        relation_kind: Some(SmolStr::from(pg.verb)),
                        scope: pg.scope.clone(),
                        algo_provenance: SmolStr::from(RETRACTION_ALGO),
                        confidence: 1.0,
                        confidence_tier: ConfidenceTier::Extracted,
                        veracity: None,
                        span: None,
                        axes,
                        version: SnapshotWindow::open(effective),
                    });
                report.edges_minted += 1;
            }
            if b.needs_veracity {
                veracity_intents.push(VeracityIntent {
                    scope: pg.scope.clone(),
                    node_id: b.node_id.clone(),
                    doi: pg.doi.clone(),
                    target: pg.target_v,
                });
            }
        }
    }

    // Structural mints: one atomic plain `apply` per distinct scope (the notice
    // + edge identities; the paper root is NEVER here — it rides the CAS leg).
    for (scope, (nodes, edges)) in structural {
        if nodes.is_empty() && edges.is_empty() {
            continue;
        }
        let position = crate::position::published_position(storage, &scope).await?;
        let cs = ChangeSet {
            position,
            scope,
            evict_file_paths: Vec::new(),
            nodes,
            edges,
        };
        let applied = storage.apply(cs).await?;
        report.structural_windows_closed += applied.windows_closed;
        report.scopes_applied += 1;
    }

    // Veracity flips: one CAS per paper root (W1 lost-update-free), reading the
    // paper fresh + retrying on drift. A drift/exhaustion/concurrent-forward is
    // REPORTED, never fatal, so every remaining DOI still runs.
    for intent in &veracity_intents {
        write_veracity_cas(storage, intent, effective, &mut report).await?;
    }

    if !facts.is_empty() {
        storage.record_external_facts(&facts).await?;
        report.facts_recorded = facts.len() as u64;
    }

    // M1: persist the band advance ONLY when a write actually landed. No
    // `settled_idempotent` heuristic — head-aware derivation makes a later event
    // converge off the paper HEAD even when meta stays stale, so an all-skip
    // rerun advances NOTHING (zero phantom bands). Ordered LAST, after every
    // structural + veracity write.
    let performed_write = report.veracity_writes > 0 || report.scopes_applied > 0;
    if performed_write {
        persist_band_advance(storage, target, effective).await?;
    }

    Ok(report)
}

/// Persists the run's band advance into `target`'s
/// [`hylla_storage::ArtifactMeta::latest_version`] — the SAME meta
/// `cmd::ingest::next_committed_snapshot` reads to pick the NEXT committed band,
/// mirroring [`crate::IngestPipeline`]'s post-apply advance (`pipeline.rs`). It raises
/// the meta FLOOR so a later lifecycle event derives past this run without
/// re-reading history.
///
/// # Why the ATOMIC op (D1b / AF7(i))
/// The head-aware derivation (phase 2) stays exactly as-is — `snapshot` is
/// already forward-of-every-matched-HEAD; ONLY the persist leg swaps. The old
/// `get_artifact`-check-then-`upsert_artifact` idiom was a read-check-then-write
/// LOST UPDATE: a concurrent structural ingest advancing the same
/// `(artifact, branch)` between our read and our write clobbered it with our
/// lower band landing last (AF7(i)). [`Storage::advance_artifact_latest_version`]
/// folds read+band-compare+write into ONE atomic backend op, so the head is
/// monotonic under concurrency. It band-compares (`> latest_version.band()`),
/// PRESERVES an existing `display_name`, and SEEDS a missing row with
/// `artifact_id` as display_name (retraction before any structural ingest).
///
/// # Behavior DRIFT vs the superseded body (honest, DL-66 ruling 3 / M-D1b 4)
/// The old `get_artifact`-check-then-`upsert_artifact` body drifts from the
/// atomic op in THREE observable ways (not one — the earlier "only observable
/// change" note was wrong):
/// - MISSING-row band 0: the old body synthesized a band-0 meta and upserted
///   ONLY when the candidate band exceeded 0 (`snapshot.band() > 0`), so a
///   band-0 advance against a missing row was a silent NO-OP (row stayed
///   absent). The atomic op SEEDS the row unconditionally (band 0 included) —
///   a deliberate convergence with the ingest head-advance leg (missing row +
///   committed candidate always records the head).
/// - WORKING-band candidate: the old body band-compared the working band and
///   silently UPSERTED a working-band `latest_version` into the committed head;
///   the atomic op typed-REJECTS it ([`StorageError::ArtifactAdvanceWorkingBand`],
///   surfaced via [`RetractionApplyError::Storage`]) — a head records committed
///   identity only, never a swallowed working write.
/// - CONCURRENT regression: the old read-check-then-write LOST an update when a
///   concurrent advance landed between read and write and the LOWER band wrote
///   last; the atomic band-compare CONVERGES on the MAX band under contention
///   (see `concurrent_band_advances_never_regress_head`).
///
/// # Crash-safety ordering (why LAST)
/// Called AFTER every structural + veracity write lands, and ONLY on a real
/// write (M1: no settled-idempotent advance). A crash BETWEEN the writes and this
/// persist leaves `latest_version` stale — but head-aware band derivation reads
/// the paper HEAD directly, so a rerun still derives a forward band and CONVERGES
/// even with a stale meta; no phantom band is needed. The reverse order (band
/// first) would advance past a band whose writes never landed — a lost update.
/// Hence writes-then-band, never band-then-writes.
///
/// # Errors
/// [`RetractionApplyError::Storage`] on an advance failure — including a
/// [`StorageError::ArtifactAdvanceWorkingBand`] if a working-band `snapshot` ever
/// reached here (a head advance records committed identity only; the reject
/// surfaces LOUD, never a swallowed advance that would re-introduce the deadlock
/// silently).
async fn persist_band_advance<S>(
    storage: &S,
    target: &ArtifactRef,
    snapshot: Snapshot,
) -> Result<(), RetractionApplyError>
where
    S: Storage + ?Sized,
{
    storage
        .advance_artifact_latest_version(target, snapshot)
        .await?;
    Ok(())
}

/// Flips ONE paper root's `veracity` via a lost-update-free CAS (W1). Reads the
/// paper's open row FRESH, returns cleanly on an already-target row (a concurrent
/// satisfy — phase 1 owns idempotency accounting), reports a concurrent-forward
/// advance (DL-51.1), else anchors on `version_start` +
/// [`NodeCore::content_fingerprint`] and writes forward under
/// [`CasIntent::VeracityWrite`]. A [`StorageError::CasDrift`] splits two ways: a
/// working-band refusal ([`CasDriftCause::WorkingBandClobber`]) is a live GDD session
/// holding the row, so it is recorded ONCE in `working_band_refused` with its
/// remedy and never re-issued; any other drift is a concurrent writer winning the
/// race and triggers a bounded RE-READ + re-anchor + re-issue up to
/// [`MAX_CAS_ATTEMPTS`]; the re-read re-evaluates skip/forward each time (a
/// concurrent writer may have set the target OR advanced past the band), so a
/// rebuild that no longer needs a write exits cleanly. Persistent drift past the
/// cap is a typed `retry_exhausted` entry, NOT an error — the caller loop
/// continues to the next paper.
///
/// Every write/retry/exhaust/forward outcome mutates `report`; the ONLY `Err`
/// returned is a genuine storage failure (a missing paper row, a backend error,
/// or a mis-shaped batch) — a lost race never is.
async fn write_veracity_cas<S>(
    storage: &S,
    intent: &VeracityIntent,
    snapshot: Snapshot,
    report: &mut RetractionApplyReport,
) -> Result<(), RetractionApplyError>
where
    S: Storage + ?Sized,
{
    let mut attempt: u32 = 0;
    loop {
        attempt += 1;
        // Fresh read every attempt: a stale read can never anchor the write, so
        // a retry after drift rebuilds against the CURRENT open row.
        let head = storage.get_node(&intent.scope, &intent.node_id).await?;

        // Read-check-skip: already at target ⇒ no CAS. The pre-check (phase 1)
        // already owns `skipped_idempotent` accounting via the M2 key (veracity
        // AND verb edge); a veracity match observed HERE is a CONCURRENT satisfy
        // between phases — return cleanly WITHOUT a second report entry (the
        // edge leg, if it was needed, has already been minted structurally).
        if head.core.veracity == intent.target {
            return Ok(());
        }

        // Concurrent-forward guard (DL-51.1): the effective band is derived
        // forward of every matched HEAD, so a committed head never blocks on the
        // common path. This fires ONLY when a concurrent writer advanced HEAD
        // to/beyond the derived band between phase 1 and this CAS — writing here
        // would be a backward clobber of that newer state, so report + leave it.
        if snapshot.value() <= head.version.version_start.value() {
            report.forward_blocked.push(RetractionForwardConflict {
                doi: intent.doi.clone(),
                node_id: intent.node_id.to_string(),
                head_snapshot: head.version.version_start.value(),
                target_snapshot: snapshot.value(),
            });
            return Ok(());
        }

        // Anchor on the CURRENT open row (version_start + content fingerprint):
        // a concurrent advance drifts one or both, catching a lost update.
        let mut anchors = BTreeMap::new();
        anchors.insert(
            intent.node_id.clone(),
            VeracityAnchor {
                expected_version_start: head.version.version_start,
                expected_content_hash: head.core.content_fingerprint(),
            },
        );
        // Carry the whole open row forward, flipping ONLY veracity + window — so
        // a concurrent structural update the re-read observed is preserved.
        let position = crate::position::published_position(storage, &intent.scope).await?;
        let mut updated = head.clone();
        updated.core.veracity = intent.target;
        updated.version = SnapshotWindow::open(snapshot);

        let cs = ChangeSet {
            position,
            scope: intent.scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![updated],
            edges: Vec::new(),
        };
        // W3 wire guard: the batch must be EXACTLY its anchored root, no
        // stowaway node/edge/eviction (fail-loud on a construction regression).
        guard_veracity_batch(&cs, &anchors, &intent.node_id)?;

        let expect = CasExpectation {
            node_id: intent.node_id.clone(),
            expected_version_start: head.version.version_start,
            intent: CasIntent::VeracityWrite { anchors },
        };

        match storage.apply_cas(cs, expect).await {
            Ok(applied) => {
                report.veracity_writes += 1;
                report.veracity_windows_closed += applied.windows_closed;
                return Ok(());
            }
            // A live GDD session took the row: NOT a race, so re-reading cannot
            // win it. Record once, with the adapter's remedy intact — a retry
            // here burns MAX_CAS_ATTEMPTS re-reads, ends in a remedy-less
            // report entry, and tells the operator nothing they can act on.
            Err(StorageError::CasDrift {
                cause: CasDriftCause::WorkingBandClobber { .. },
                detail,
                ..
            }) => {
                report
                    .working_band_refused
                    .push(RetractionWorkingBandRefusal {
                        doi: intent.doi.clone(),
                        node_id: intent.node_id.to_string(),
                        detail,
                    });
                return Ok(());
            }
            // A drift = a concurrent writer advanced the paper between our read
            // and our write. Re-read + re-anchor + re-issue, bounded; on
            // exhaustion surface a typed report entry and let the run continue.
            Err(StorageError::CasDrift { .. }) => {
                if attempt >= MAX_CAS_ATTEMPTS {
                    report.retry_exhausted.push(RetractionExhaustion {
                        doi: intent.doi.clone(),
                        node_id: intent.node_id.to_string(),
                        attempts: attempt,
                    });
                    return Ok(());
                }
                report.cas_retries += 1;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Fail-loud guard for the W3/G7/H6 batch-shape obligation: a
/// [`CasIntent::VeracityWrite`] batch must carry EXACTLY its anchored paper
/// root(s) — no unanchored node, no edge, no eviction. `write_batch` upserts any
/// stowaway IN PLACE with NO CAS protection (the silent side-write the contract
/// forbids), so a construction regression is a typed
/// [`RetractionApplyError::UnanchoredVeracityBatch`], never a `debug_assert`
/// that evaporates in release. This pipeline builds single-root batches so the
/// guard never fires in practice — it locks the invariant against future edits.
fn guard_veracity_batch(
    cs: &ChangeSet,
    anchors: &BTreeMap<NodeId, VeracityAnchor>,
    gated: &NodeId,
) -> Result<(), RetractionApplyError> {
    if !cs.edges.is_empty() || !cs.evict_file_paths.is_empty() {
        return Err(RetractionApplyError::UnanchoredVeracityBatch {
            node_id: gated.to_string(),
        });
    }
    // L8: a DUPLICATE node id in the batch is a deterministic CONSTRUCTION bug
    // (the same paper root added twice) — it must fail LOUD here, not burn
    // MAX_CAS_ATTEMPTS drift rebuilds and masquerade as `retry_exhausted`. The
    // second copy would ON CONFLICT clobber the first with NO CAS protection,
    // the exact unanchored side-write this guard forbids.
    let mut seen: BTreeSet<&NodeId> = BTreeSet::new();
    for node in &cs.nodes {
        if !anchors.contains_key(&node.core.id) || !seen.insert(&node.core.id) {
            return Err(RetractionApplyError::UnanchoredVeracityBatch {
                node_id: node.core.id.to_string(),
            });
        }
    }
    Ok(())
}

/// Picks the WINNING event of a same-DOI group (orch ruling 2026-07-14) by a
/// TOTAL order, so a shuffled input always yields the same winner: (1) latest
/// event date ([`parse_event_date`]; an absent/unparseable date sorts BELOW any
/// real date via `Option`'s `None < Some`), then (2) source priority
/// ([`source_priority`]: RW > Crossref > OpenAlex), then (3) the kind's
/// declaration order as a final deterministic tiebreak for the pathological
/// same-date-same-source-different-kind case.
///
/// `evs` is never empty (a group exists only because ≥1 event created it), so
/// the `max_by` result is always `Some`.
fn select_winner<'a>(evs: &[&'a RetractionEvent]) -> &'a RetractionEvent {
    evs.iter()
        .copied()
        .max_by(|a, b| {
            parse_event_date(a)
                .cmp(&parse_event_date(b))
                .then_with(|| source_priority(a.source).cmp(&source_priority(b.source)))
                .then_with(|| a.kind.cmp(&b.kind))
        })
        .expect("a DOI group is created only by a non-empty event slice")
}

/// Source authority priority for winner tiebreaking (orch ruling): Retraction
/// Watch (broadest, PRIMARY) beats Crossref beats OpenAlex (SECONDARY backfill).
/// Higher = preferred. A distinct value per source, so the priority tiebreak is
/// a strict total order across the three sources (never an ambiguous tie).
fn source_priority(source: RetractionSource) -> u8 {
    match source {
        RetractionSource::RetractionWatch => 2,
        RetractionSource::Crossref => 1,
        RetractionSource::OpenAlex => 0,
    }
}

/// Parses an event's raw source date into a COMPARABLE `(year, month, day)`,
/// tolerant of the three sources' incompatible formats (the read side keeps
/// them raw — [`RetractionEvent::date`]): US `M/D/YYYY[ time]` (Retraction
/// Watch) and ISO `YYYY[-MM[-DD]]` (Crossref renders partial parts; OpenAlex is
/// full ISO). The `0` month/day sentinel (a partial date orders before a full one
/// in the same year) is ISO-ONLY and comes ONLY from a MISSING component: the US
/// format has no partial form, so its month/day must be real calendar values, and
/// an EXPLICIT ISO `00`/`0` is garbage, never a stealth partial. `None` (absent
/// date OR any parse failure OR an OUT-OF-RANGE / bogus-zero component, M6) sorts
/// BELOW every real date in [`select_winner`] — an undatable/garbage assertion can
/// never be "latest" (e.g. `0/0/2200`). Parsing never errors the run: a date is
/// provenance, not a veracity key (mirrors the parsers' best-effort date capture).
fn parse_event_date(ev: &RetractionEvent) -> Option<(i32, u32, u32)> {
    let raw = ev.date.as_deref()?.trim();
    if raw.is_empty() {
        return None;
    }
    let (y, m, d) = if raw.contains('/') {
        // US Retraction-Watch `M/D/YYYY`, optional trailing ` H:MM` time. A full
        // calendar date is REQUIRED (no partial form exists in this format), so
        // month/day must be real values — `0` is NOT a sentinel here, meaning
        // `0/0/2200` is garbage and can never win "latest" (M6/N1).
        let head = raw.split_whitespace().next()?;
        let mut parts = head.split('/');
        let m: u32 = parts.next()?.parse().ok()?;
        let d: u32 = parts.next()?.parse().ok()?;
        let y: i32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() {
            return None;
        }
        if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
            return None;
        }
        (y, m, d)
    } else {
        // ISO `YYYY` / `YYYY-MM` / `YYYY-MM-DD`. A MISSING component becomes the
        // `0` partial sentinel (orders before a full date in the same year); an
        // EXPLICIT `00`/`0` is out-of-range garbage → `None`, never a stealth
        // partial (`2200-00-00` is undatable, not year-2200-partial) (M6/N1).
        let mut parts = raw.split('-');
        let y: i32 = parts.next()?.parse().ok()?;
        let m: u32 = match parts.next() {
            Some(p) => match p.parse().ok()? {
                v @ 1..=12 => v,
                _ => return None,
            },
            None => 0,
        };
        let d: u32 = match parts.next() {
            Some(p) => match p.parse().ok()? {
                v @ 1..=31 => v,
                _ => return None,
            },
            None => 0,
        };
        if parts.next().is_some() {
            return None;
        }
        (y, m, d)
    };
    // Month/day already validated per branch above (US = full date, ISO =
    // partial-sentinel-or-real). Year bounded to a sane publishing window so a
    // nonsense year can never win "latest".
    if !(1500..=2200).contains(&y) {
        return None;
    }
    Some((y, m, d))
}

#[cfg(test)]
mod tests {
    use futures::TryStreamExt;
    use hylla_model::{
        ArtifactRef, Edge, EdgeQuery, Enrichment, EnrichmentStatus, Node, NodeCore, NodeId,
        NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
    };
    use hylla_storage::Storage;
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;
    use smol_str::SmolStr;

    use super::super::{RetractionEvent, RetractionKind, RetractionSource};
    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/paper", "main").unwrap()
    }

    fn paper_id() -> NodeId {
        NodeIdBuilder::new(&artifact()).segment("paper.pdf").build()
    }

    /// Seeds a `doc.Doc` paper root at `committed(1)` with no veracity, binds
    /// `doi` to it, and returns the store.
    async fn seed(doi: &str) -> SqliteStorage {
        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("ensure_schema");
        let scope = Scope::Artifact(artifact());
        let node = Node {
            core: NodeCore {
                id: paper_id(),
                scope: scope.clone(),
                kind: SmolStr::from("doc.Doc"),
                name: SmolStr::from("A Paper"),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_model::AxisWindows::open(crate::testing::first_gitless_position()).unwrap(),
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
        };
        let cs = ChangeSet {
            position: crate::testing::first_gitless_position(),
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![node],
            edges: Vec::new(),
        };
        let candidate = Snapshot::committed(1).unwrap();
        let request_digest = hylla_storage::IngestDigest::new("a".repeat(64)).unwrap();
        store
            .apply_ingest_candidate(hylla_storage::IngestCandidateApply {
                position_request: crate::testing::gitless_position_request(),
                artifact: artifact(),
                expected_base: None,
                expected_mutation_epoch: store.artifact_mutation_epoch(&artifact()).await.unwrap(),
                candidate,
                publication_mapping: None,
                request_digest: request_digest.clone(),
                write_digest: hylla_storage::IngestDigest::new("b".repeat(64)).unwrap(),
                changes: cs,
                retained_summary_invalidations: Vec::new(),
                embeddings: Vec::new(),
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                receipt_seed: vec![1],
            })
            .await
            .expect("seed apply");
        store
            .finalize_ingest_candidate(hylla_storage::IngestFinalize {
                artifact: artifact(),
                candidate,
                publication_mapping: None,
                request_digest,
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                result_receipt: vec![1],
                split_label: None,
                structural_only: false,
            })
            .await
            .expect("seed publish");
        Storage::record_doi_binding(&store, doi, &scope, &paper_id())
            .await
            .expect("bind");
        store
    }

    /// Publishes provenance for raw graph fixtures before the retraction writer reads it.
    async fn publish_fixture(store: &SqliteStorage, candidate: Snapshot) {
        let request_digest = hylla_storage::IngestDigest::new("c".repeat(64)).unwrap();
        store
            .apply_ingest_candidate(hylla_storage::IngestCandidateApply {
                position_request: crate::testing::gitless_position_request(),
                artifact: artifact(),
                expected_base: None,
                expected_mutation_epoch: store.artifact_mutation_epoch(&artifact()).await.unwrap(),
                candidate,
                publication_mapping: None,
                request_digest: request_digest.clone(),
                write_digest: hylla_storage::IngestDigest::new("d".repeat(64)).unwrap(),
                changes: ChangeSet {
                    position: crate::testing::first_gitless_position(),
                    scope: Scope::Artifact(artifact()),
                    evict_file_paths: Vec::new(),
                    nodes: Vec::new(),
                    edges: Vec::new(),
                },
                retained_summary_invalidations: Vec::new(),
                embeddings: Vec::new(),
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                receipt_seed: vec![1],
            })
            .await
            .expect("apply fixture publication");
        store
            .finalize_ingest_candidate(hylla_storage::IngestFinalize {
                artifact: artifact(),
                candidate,
                publication_mapping: None,
                request_digest,
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                result_receipt: vec![1],
                split_label: None,
                structural_only: false,
            })
            .await
            .expect("publish fixture provenance");
    }

    fn event(doi: &str, kind: RetractionKind) -> RetractionEvent {
        RetractionEvent {
            doi: doi.to_string(),
            kind,
            source: RetractionSource::RetractionWatch,
            date: Some("2024-01-02".to_string()),
        }
    }

    fn ev_full(
        doi: &str,
        kind: RetractionKind,
        source: RetractionSource,
        date: Option<&str>,
    ) -> RetractionEvent {
        RetractionEvent {
            doi: doi.to_string(),
            kind,
            source,
            date: date.map(str::to_string),
        }
    }

    async fn edges_of(store: &SqliteStorage) -> Vec<Edge> {
        Storage::edges(
            store,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("edges")
    }

    async fn head_paper(store: &SqliteStorage) -> Node {
        Storage::get_node(store, &Scope::Artifact(artifact()), &paper_id())
            .await
            .expect("head paper")
    }

    async fn nodes_at(store: &SqliteStorage, pred: Option<SnapshotPredicate>) -> Vec<Node> {
        Storage::nodes(
            store,
            NodeQuery {
                scope: Some(Scope::Artifact(artifact())),
                snapshot: pred,
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("drain nodes")
    }

    #[test]
    fn veracity_and_verb_mapping_is_exact() {
        assert_eq!(veracity_for(RetractionKind::Retracted), Some(0.0));
        assert_eq!(veracity_for(RetractionKind::Concern), Some(0.5));
        assert_eq!(veracity_for(RetractionKind::Corrected), Some(0.5));
        assert_eq!(veracity_for(RetractionKind::Reinstated), None);
        assert_eq!(RetractionKind::Retracted.verb(), "retracts");
        assert_eq!(RetractionKind::Corrected.verb(), "corrects");
        assert_eq!(RetractionKind::Concern.verb(), "concern");
        assert_eq!(RetractionKind::Reinstated.verb(), "reinstates");
    }

    #[tokio::test]
    async fn retracted_event_writes_veracity_notice_edge_and_fact() {
        let store = seed("10.1/x").await;
        let report = apply_retractions(
            &store,
            &[event("https://doi.org/10.1/X", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1_700_000_000_000,
            &artifact(),
        )
        .await
        .expect("apply");

        assert_eq!(report.events_matched, 1);
        assert_eq!(report.notices_minted, 1);
        assert_eq!(report.edges_minted, 1);
        assert_eq!(report.veracity_writes, 1);
        assert_eq!(
            report.veracity_windows_closed, 1,
            "paper's committed(1) window closed by the veracity CAS leg"
        );
        assert_eq!(
            report.structural_windows_closed, 0,
            "a fresh notice mint closes no prior structural window"
        );
        assert_eq!(report.facts_recorded, 1);
        assert_eq!(report.scopes_applied, 1);
        assert!(report.unmatched.is_empty());

        // Paper HEAD veracity = 0.0.
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));

        // A retracts edge notice->paper exists.
        let edges: Vec<_> = Storage::edges(
            &store,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("edges");
        let retracts = edges
            .iter()
            .find(|e| e.relation_kind.as_deref() == Some("retracts"))
            .expect("retracts edge");
        assert_eq!(retracts.to, paper_id());

        // Raw fact row landed.
        let facts = Storage::list_external_facts(&store, "10.1/x")
            .await
            .expect("facts");
        assert_eq!(facts.len(), 1);
        assert_eq!(facts[0].fact_kind, "retracted");
        assert_eq!(facts[0].source, "retraction-watch");
    }

    /// M-D1b ruling 6: a WORKING-band run floor is a typed reject BEFORE any
    /// read/write — never a silent `band()` truncation of its sub-sequence.
    /// DISCRIMINATING: `working(5,7).band() == 5` would silently derive a band-5
    /// floor; the up-front guard refuses it, and the run is a pure no-op (the
    /// paper HEAD veracity stays `None`, no facts recorded).
    #[tokio::test]
    async fn working_band_run_floor_is_typed_reject_before_any_write() {
        let store = seed("10.1/x").await;
        let working = Snapshot::working(5, 7).unwrap();
        let err = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            working,
            1_700_000_000_000,
            &artifact(),
        )
        .await
        .expect_err("a working-band run floor must be rejected");
        match err {
            RetractionApplyError::NonCommittedFloor { attempted, scale } => {
                assert_eq!(attempted, working.value());
                assert_eq!(scale, Snapshot::SCALE);
            }
            other => panic!("expected NonCommittedFloor, got {other:?}"),
        }

        // Pure no-op: the paper HEAD veracity is untouched and no fact landed.
        assert_eq!(head_paper(&store).await.core.veracity, None);
        let facts = Storage::list_external_facts(&store, "10.1/x")
            .await
            .expect("facts");
        assert!(
            facts.is_empty(),
            "rejected run recorded no facts: {facts:?}"
        );
    }

    #[tokio::test]
    async fn veracity_write_is_versioned_prior_snapshot_reads_none() {
        let store = seed("10.1/x").await;
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("apply");

        // as_of committed(1): the pre-retraction row, veracity still None.
        let before = nodes_at(
            &store,
            Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
        )
        .await;
        let paper_before = before
            .iter()
            .find(|n| n.core.id == paper_id())
            .expect("paper at snap 1");
        assert_eq!(paper_before.core.veracity, None, "time-travel intact");

        // HEAD: veracity 0.0.
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));
    }

    #[tokio::test]
    async fn concern_maps_to_half() {
        let store = seed("10.1/x").await;
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Concern)],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("apply");
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.5));
    }

    #[tokio::test]
    async fn unbound_doi_is_reported_with_zero_writes() {
        let store = seed("10.1/bound").await;
        let report = apply_retractions(
            &store,
            &[event("10.1/UNBOUND", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("apply");

        assert_eq!(report.events_matched, 0);
        assert_eq!(report.notices_minted, 0);
        assert_eq!(report.scopes_applied, 0);
        assert_eq!(report.facts_recorded, 0);
        assert_eq!(report.unmatched, vec!["10.1/unbound".to_string()]);

        // Zero graph writes: paper untouched (veracity None), no notice node.
        let head = nodes_at(&store, None).await;
        assert_eq!(head.len(), 1, "only the seeded paper, no notice");
        assert_eq!(head[0].core.veracity, None);
        // No fact recorded for the unbound DOI.
        let facts = Storage::list_external_facts(&store, "10.1/unbound")
            .await
            .expect("facts");
        assert!(facts.is_empty());
    }

    #[tokio::test]
    async fn reinstate_after_retract_restores_veracity_and_orders_windows() {
        let store = seed("10.1/x").await;
        // Sync run 1: retract at committed(2).
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("retract");
        // Sync run 2: reinstate at committed(3).
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Reinstated)],
            Snapshot::committed(3).unwrap(),
            2,
            &artifact(),
        )
        .await
        .expect("reinstate");

        // HEAD restored to None.
        assert_eq!(head_paper(&store).await.core.veracity, None);
        // as_of committed(2): still retracted (0.0) — ordering intact.
        let at2 = nodes_at(
            &store,
            Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap())),
        )
        .await;
        let paper2 = at2
            .iter()
            .find(|n| n.core.id == paper_id())
            .expect("paper@2");
        assert_eq!(paper2.core.veracity, Some(0.0));
        // Both verb edges landed (distinct relation_kind identities).
        let edges: Vec<_> = Storage::edges(
            &store,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("edges");
        assert!(
            edges
                .iter()
                .any(|e| e.relation_kind.as_deref() == Some("retracts"))
        );
        assert!(
            edges
                .iter()
                .any(|e| e.relation_kind.as_deref() == Some("reinstates"))
        );
    }

    #[tokio::test]
    async fn rerun_same_event_mints_no_duplicate_notice_or_edge() {
        let store = seed("10.1/x").await;
        let ev = [event("10.1/x", RetractionKind::Retracted)];
        // Run twice at the SAME snapshot — idempotent identity-triple upsert.
        apply_retractions(&store, &ev, Snapshot::committed(2).unwrap(), 1, &artifact())
            .await
            .expect("run 1");
        apply_retractions(&store, &ev, Snapshot::committed(2).unwrap(), 2, &artifact())
            .await
            .expect("run 2");

        // HEAD: exactly one paper + one notice node (no duplicate).
        let head = nodes_at(&store, None).await;
        assert_eq!(head.len(), 2, "one paper + one notice at HEAD");
        let notices = head
            .iter()
            .filter(|n| n.core.kind == "external.RetractionNotice")
            .count();
        assert_eq!(notices, 1);

        // HEAD: exactly one retracts edge.
        let edges: Vec<_> = Storage::edges(
            &store,
            EdgeQuery {
                scope: Some(Scope::Artifact(artifact())),
                ..Default::default()
            },
        )
        .try_collect()
        .await
        .expect("edges");
        let retracts = edges
            .iter()
            .filter(|e| e.relation_kind.as_deref() == Some("retracts"))
            .count();
        assert_eq!(retracts, 1);
    }

    #[test]
    fn parse_event_date_handles_all_source_formats() {
        let d = |s: Option<&str>| {
            parse_event_date(&ev_full(
                "d",
                RetractionKind::Retracted,
                RetractionSource::Crossref,
                s,
            ))
        };
        // ISO (Crossref/OpenAlex): full, partial, year-only.
        assert_eq!(d(Some("2020-06-15")), Some((2020, 6, 15)));
        assert_eq!(d(Some("2020-06")), Some((2020, 6, 0)));
        assert_eq!(d(Some("2020")), Some((2020, 0, 0)));
        // US Retraction-Watch, with + without trailing time.
        assert_eq!(d(Some("2/15/2021")), Some((2021, 2, 15)));
        assert_eq!(d(Some("1/5/2020 0:00")), Some((2020, 1, 5)));
        // Undatable = None (absent, empty, or unparseable) — never errors.
        assert_eq!(d(None), None);
        assert_eq!(d(Some("  ")), None);
        assert_eq!(d(Some("not-a-date")), None);
        // N1: `0` sentinel is ISO-MISSING-only. US M/D/YYYY has no partial form,
        // so a zero month/day is garbage → None (not a year-2200 partial).
        assert_eq!(d(Some("0/0/2200")), None);
        assert_eq!(d(Some("0/5/2020")), None);
        assert_eq!(d(Some("2/0/2020")), None);
        // N1: an EXPLICIT ISO `00`/`0` is out-of-range garbage → None, never a
        // stealth partial that would order ahead of a real same-year date.
        assert_eq!(d(Some("2200-00-00")), None);
        assert_eq!(d(Some("2020-00")), None);
        assert_eq!(d(Some("2020-06-00")), None);
        // N1: legit partial ISO still parses to the `0` sentinel.
        assert_eq!(d(Some("2024")), Some((2024, 0, 0)));
        assert_eq!(d(Some("2024-06")), Some((2024, 6, 0)));
    }

    #[test]
    fn select_winner_rejects_bogus_zero_us_date_as_undatable() {
        // N1: a Reinstated event dated `0/0/2200` (garbage US date) must LOSE to
        // a real Retracted@`2025-06-01` — the bogus far-future year can never
        // outrank a real date because it parses as undatable (None).
        let reinstated_bogus = ev_full(
            "d",
            RetractionKind::Reinstated,
            RetractionSource::RetractionWatch,
            Some("0/0/2200"),
        );
        let retracted_real = ev_full(
            "d",
            RetractionKind::Retracted,
            RetractionSource::Crossref,
            Some("2025-06-01"),
        );
        assert_eq!(
            select_winner(&[&reinstated_bogus, &retracted_real]).kind,
            RetractionKind::Retracted
        );
        assert_eq!(
            select_winner(&[&retracted_real, &reinstated_bogus]).kind,
            RetractionKind::Retracted
        );
    }

    #[test]
    fn select_winner_is_total_order_and_order_independent() {
        // Dated beats undated regardless of position.
        let dated = ev_full(
            "d",
            RetractionKind::Retracted,
            RetractionSource::Crossref,
            Some("2020-01-01"),
        );
        let undated = ev_full(
            "d",
            RetractionKind::Concern,
            RetractionSource::OpenAlex,
            None,
        );
        assert_eq!(
            select_winner(&[&dated, &undated]).kind,
            RetractionKind::Retracted
        );
        assert_eq!(
            select_winner(&[&undated, &dated]).kind,
            RetractionKind::Retracted
        );

        // Latest date wins over source priority.
        let old_rw = ev_full(
            "d",
            RetractionKind::Concern,
            RetractionSource::RetractionWatch,
            Some("2019-01-01"),
        );
        let new_oa = ev_full(
            "d",
            RetractionKind::Retracted,
            RetractionSource::OpenAlex,
            Some("2022-01-01"),
        );
        assert_eq!(
            select_winner(&[&old_rw, &new_oa]).kind,
            RetractionKind::Retracted
        );
        assert_eq!(
            select_winner(&[&new_oa, &old_rw]).kind,
            RetractionKind::Retracted
        );

        // Same date → source priority RW > Crossref > OpenAlex.
        let rw = ev_full(
            "d",
            RetractionKind::Corrected,
            RetractionSource::RetractionWatch,
            Some("2020-01-01"),
        );
        let cr = ev_full(
            "d",
            RetractionKind::Retracted,
            RetractionSource::Crossref,
            Some("2020-01-01"),
        );
        assert_eq!(
            select_winner(&[&cr, &rw]).source,
            RetractionSource::RetractionWatch
        );
        assert_eq!(
            select_winner(&[&rw, &cr]).source,
            RetractionSource::RetractionWatch
        );
    }

    /// Three sources DISAGREE on one DOI: latest date wins (RW 2021 Retracted),
    /// every event is recorded as evidence, ONE veracity/edge lands, and the
    /// disagreement is reported — never a silent last-write-wins.
    #[tokio::test]
    async fn same_doi_conflict_resolved_by_winner_and_reported() {
        let store = seed("10.1/x").await;
        let events = [
            ev_full(
                "10.1/x",
                RetractionKind::Concern,
                RetractionSource::OpenAlex,
                Some("2020-01-01"),
            ),
            ev_full(
                "10.1/x",
                RetractionKind::Retracted,
                RetractionSource::RetractionWatch,
                Some("2/15/2021"),
            ),
            ev_full(
                "10.1/x",
                RetractionKind::Corrected,
                RetractionSource::Crossref,
                Some("2020-06"),
            ),
        ];
        let report = apply_retractions(
            &store,
            &events,
            Snapshot::committed(2).unwrap(),
            42,
            &artifact(),
        )
        .await
        .expect("apply");

        // All three matched + recorded; ONE resolved graph write.
        assert_eq!(report.events_matched, 3);
        assert_eq!(report.facts_recorded, 3);
        assert_eq!(report.veracity_writes, 1);
        assert_eq!(report.notices_minted, 1);
        assert_eq!(report.edges_minted, 1);

        // Winner = Retracted (latest 2021) → veracity 0.0.
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));

        // Exactly one edge, the winner's `retracts` — no loser edges.
        let edges = edges_of(&store).await;
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].relation_kind.as_deref(), Some("retracts"));

        // Conflict reported: 3 distinct kinds (enum order), winner attributed.
        assert_eq!(report.conflicts.len(), 1);
        let c = &report.conflicts[0];
        assert_eq!(c.doi, "10.1/x");
        assert_eq!(c.kinds, vec!["retracted", "corrected", "concern"]);
        assert_eq!(c.winner, "retracted");
        assert_eq!(c.winner_source, "retraction-watch");

        // All three assertions durable as evidence (provenance complete).
        let facts = Storage::list_external_facts(&store, "10.1/x")
            .await
            .expect("facts");
        assert_eq!(facts.len(), 3);
    }

    /// The SAME event set in TWO orders yields byte-identical reports + head
    /// veracity — the deterministic-resolution guarantee (no input-order
    /// dependence).
    #[tokio::test]
    async fn same_doi_resolution_is_order_independent() {
        let mk = || {
            [
                ev_full(
                    "10.1/x",
                    RetractionKind::Concern,
                    RetractionSource::OpenAlex,
                    Some("2020-01-01"),
                ),
                ev_full(
                    "10.1/x",
                    RetractionKind::Retracted,
                    RetractionSource::RetractionWatch,
                    Some("2/15/2021"),
                ),
                ev_full(
                    "10.1/x",
                    RetractionKind::Corrected,
                    RetractionSource::Crossref,
                    Some("2020-06"),
                ),
            ]
        };
        let forward = mk();
        let mut reversed = mk();
        reversed.reverse();

        let store_a = seed("10.1/x").await;
        let report_a = apply_retractions(
            &store_a,
            &forward,
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("a");
        let store_b = seed("10.1/x").await;
        let report_b = apply_retractions(
            &store_b,
            &reversed,
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("b");

        assert_eq!(report_a, report_b, "resolution is order-independent");
        assert_eq!(
            head_paper(&store_a).await.core.veracity,
            head_paper(&store_b).await.core.veracity
        );
    }

    /// A same-date disagreement is broken by source priority (RW wins), and a
    /// single-kind DOI is NOT flagged as a conflict.
    #[tokio::test]
    async fn same_date_tie_uses_source_priority_and_single_kind_is_no_conflict() {
        let store = seed("10.1/x").await;
        let events = [
            ev_full(
                "10.1/x",
                RetractionKind::Concern,
                RetractionSource::OpenAlex,
                Some("2020-01-01"),
            ),
            ev_full(
                "10.1/x",
                RetractionKind::Corrected,
                RetractionSource::RetractionWatch,
                Some("2020-01-01"),
            ),
        ];
        let report = apply_retractions(
            &store,
            &events,
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("apply");
        // RW Corrected wins → veracity 0.5.
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.5));
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].winner, "corrected");
        assert_eq!(report.conflicts[0].winner_source, "retraction-watch");

        // Two SAME-kind events on another DOI → resolved, but NOT a conflict.
        let store2 = seed("10.2/y").await;
        let same = [
            ev_full(
                "10.2/y",
                RetractionKind::Retracted,
                RetractionSource::Crossref,
                Some("2020-01-01"),
            ),
            ev_full(
                "10.2/y",
                RetractionKind::Retracted,
                RetractionSource::OpenAlex,
                Some("2021-01-01"),
            ),
        ];
        let report2 = apply_retractions(
            &store2,
            &same,
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("apply2");
        assert_eq!(report2.events_matched, 2);
        assert_eq!(report2.veracity_writes, 1);
        assert!(
            report2.conflicts.is_empty(),
            "one distinct kind = no conflict"
        );
    }

    // ---- W1/W3/W4 wire tests ---------------------------------------------

    use std::num::NonZeroU32;
    use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

    use async_trait::async_trait;
    use futures::stream::BoxStream;
    use hylla_model::{ApplyReport, Cursor, DriftFinding, Page, SearchHit};
    use hylla_storage::{
        ArtifactMeta, CasExpectation, DoiBinding, ExternalFact, GraphHead, SnapshotVersion,
        StorageError, VectorIndex,
    };

    fn other_artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/other-paper", "main").unwrap()
    }

    /// How a [`DriftInjector`] perturbs its target paper right before delegating
    /// `apply_cas` — the two real concurrent-writer shapes the CAS must survive.
    #[derive(Clone, Copy)]
    enum DriftMode {
        /// A concurrent structural re-ingest ADVANCING the paper to `committed(2)`
        /// with new content — drifts `version_start`, so the retraction's stale
        /// anchor is rejected and the retry must carry the new content forward.
        Advance,
        /// An in-place content mutation at the SAME `version_start` (DL-43
        /// MAJOR-1): drifts only the content-fingerprint anchor, so the veracity
        /// CAS keeps drifting WITHOUT ever forward-blocking — the persistent-loss
        /// shape that must surface as `retry_exhausted`, not a clobber.
        InPlace,
        /// A concurrent GDD session first-edits the paper into its working band
        /// via `advance_working` — the AF7(h) TOCTOU shape the adapter's
        /// `reject_working_clobber` gate exists for. Unlike the two drift modes
        /// this is PERMANENT: no re-read clears it while the session is live.
        WorkingBand,
        /// The same standing refusal, typed by its cause but worded in prose
        /// sharing nothing with any producer's sentence — so classification can
        /// only have come from the typed field.
        RewordedClobber,
    }

    /// A REAL-SQLite [`Storage`] decorator that injects a concurrent write into
    /// the exact TOCTOU window of one paper's veracity CAS. NOT a behavioral mock
    /// (every op runs against the wrapped embedded adapter); it is an observation-
    /// point that races a genuine writer between the pipeline's read and its
    /// `apply_cas`, so the drift + retry are exercised deterministically. Delegates
    /// the five methods `apply_retractions` uses; every other trait method is
    /// `unimplemented!()` (never reached by the pipeline).
    struct DriftInjector<'a> {
        inner: &'a SqliteStorage,
        scope: Scope,
        /// Only THIS paper is perturbed — a sibling paper's CAS runs undisturbed
        /// (proves "other DOIs unaffected").
        target: NodeId,
        mode: DriftMode,
        /// Drifts remaining; each `apply_cas` for `target` consumes one. `1` =
        /// drift-once-then-succeed; `i64::MAX` = perpetual.
        budget: AtomicI64,
        counter: AtomicU64,
        /// Every `apply_cas` the pipeline issues for `target`, drifted or not —
        /// the attempt observer. A refusal that must not be retried is visible
        /// ONLY as a call count; `cas_retries` alone cannot distinguish "not
        /// retried" from "retried and the counter was not bumped".
        cas_calls: AtomicU64,
    }

    impl<'a> DriftInjector<'a> {
        fn new(
            inner: &'a SqliteStorage,
            scope: Scope,
            target: NodeId,
            mode: DriftMode,
            budget: i64,
        ) -> Self {
            Self {
                inner,
                scope,
                target,
                mode,
                budget: AtomicI64::new(budget),
                counter: AtomicU64::new(0),
                cas_calls: AtomicU64::new(0),
            }
        }

        fn cas_calls(&self) -> u64 {
            self.cas_calls.load(Ordering::SeqCst)
        }

        /// The concurrent write: mutate the target paper's content (and, for
        /// [`DriftMode::Advance`], its band) through the REAL adapter, so the
        /// retraction's already-built anchor is now genuinely stale.
        async fn drift(&self) -> Result<(), StorageError> {
            let n = self.counter.fetch_add(1, Ordering::SeqCst);
            let head = Storage::get_node(self.inner, &self.scope, &self.target).await?;
            let mut mutated = head.clone();
            mutated.core.content = Some(format!("concurrent-ingest-{n}"));
            match self.mode {
                DriftMode::Advance => {
                    mutated.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
                }
                DriftMode::InPlace => {
                    mutated.version = head.version;
                }
                DriftMode::WorkingBand => {
                    // A plain `apply` of a working band is rejected by the
                    // adapter, so a genuine GDD first-edit is the only faithful
                    // way to move the row into the band under the pipeline.
                    self.inner
                        .advance_working(hylla_storage::WorkingAdvance {
                            node: mutated,
                            expected_snapshot: head.version.version_start,
                            expected_region_hash: head.core.content_fingerprint(),
                        })
                        .await?;
                    return Ok(());
                }
                DriftMode::RewordedClobber => {
                    unreachable!("a reworded clobber is answered by apply_cas, never drifted")
                }
            }
            Storage::apply(
                self.inner,
                ChangeSet {
                    position: crate::testing::first_gitless_position(),
                    scope: self.scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![mutated],
                    edges: Vec::new(),
                },
            )
            .await?;
            Ok(())
        }
    }

    #[async_trait]
    impl Storage for DriftInjector<'_> {
        fn graph_role(&self) -> hylla_model::GraphRole {
            self.inner.graph_role()
        }

        async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
            Storage::apply(self.inner, cs).await
        }
        async fn apply_cas(
            &self,
            cs: ChangeSet,
            expect: CasExpectation,
        ) -> Result<ApplyReport, StorageError> {
            // Race a concurrent writer into the CAS's TOCTOU window: drift the
            // target paper AFTER the pipeline built its anchor, BEFORE the real
            // gate runs — so the real adapter rejects the stale token.
            if expect.node_id == self.target {
                self.cas_calls.fetch_add(1, Ordering::SeqCst);
                if self.budget.fetch_sub(1, Ordering::SeqCst) > 0 {
                    if matches!(self.mode, DriftMode::RewordedClobber) {
                        return Err(StorageError::CasDrift {
                            id: expect.node_id,
                            cause: hylla_storage::CasDriftCause::WorkingBandClobber {
                                remedy: hylla_storage::ClobberRemedy::Ingest,
                            },
                            detail: "session holds this row. To proceed: wait".to_string(),
                        });
                    }
                    self.drift().await?;
                }
            }
            Storage::apply_cas(self.inner, cs, expect).await
        }
        async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
            Storage::get_node(self.inner, scope, id).await
        }
        async fn doi_bindings(&self, doi: &str) -> Result<Vec<DoiBinding>, StorageError> {
            Storage::doi_bindings(self.inner, doi).await
        }
        async fn record_external_facts(&self, facts: &[ExternalFact]) -> Result<(), StorageError> {
            Storage::record_external_facts(self.inner, facts).await
        }
        // ---- unused by apply_retractions (never reached) -----------------
        async fn ensure_schema(&self) -> Result<(), StorageError> {
            unimplemented!()
        }
        // Delegated (not unimplemented): `apply_retractions` now persists the
        // band advance (D1b) via the atomic `advance_artifact_latest_version`, so
        // the injector MUST proxy it to the real adapter for the CAS/drift tests
        // to reach that step (the trait default fails loud with
        // `ArtifactAdvanceUnsupported`). `upsert_artifact`/`get_artifact` stay
        // proxied for the test-support seeding helpers.
        async fn advance_artifact_latest_version(
            &self,
            r: &ArtifactRef,
            candidate: Snapshot,
        ) -> Result<ArtifactMeta, StorageError> {
            Storage::advance_artifact_latest_version(self.inner, r, candidate).await
        }
        async fn upsert_artifact(
            &self,
            r: &ArtifactRef,
            m: &ArtifactMeta,
        ) -> Result<(), StorageError> {
            Storage::upsert_artifact(self.inner, r, m).await
        }
        async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
            Storage::get_artifact(self.inner, r).await
        }
        async fn ingest_producer_state(
            &self,
            r: &ArtifactRef,
        ) -> Result<hylla_storage::IngestProducerState, StorageError> {
            Storage::ingest_producer_state(self.inner, r).await
        }
        async fn delete_artifact(&self, _r: &ArtifactRef) -> Result<(), StorageError> {
            unimplemented!()
        }
        async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError> {
            unimplemented!()
        }
        async fn record_snapshot_version(
            &self,
            _r: &ArtifactRef,
            _mapping: &SnapshotVersion,
        ) -> Result<(), StorageError> {
            unimplemented!()
        }
        async fn snapshot_versions(
            &self,
            _r: &ArtifactRef,
        ) -> Result<Vec<SnapshotVersion>, StorageError> {
            unimplemented!()
        }
        fn nodes(&self, _q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>> {
            unimplemented!()
        }
        async fn nodes_page(
            &self,
            _q: NodeQuery,
            _limit: NonZeroU32,
            _after: Option<Cursor>,
        ) -> Result<Page<Node>, StorageError> {
            unimplemented!()
        }
        // Delegated (not unimplemented): phase 1's M2 idempotency key probes the
        // verb edge at HEAD via `edges()`, so the injector must proxy it.
        fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
            Storage::edges(self.inner, q)
        }
        async fn edges_page(
            &self,
            _q: EdgeQuery,
            _limit: NonZeroU32,
            _after: Option<Cursor>,
        ) -> Result<Page<Edge>, StorageError> {
            unimplemented!()
        }
        async fn dep_drift(&self, _r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError> {
            unimplemented!()
        }
        async fn graph_head(&self, _scope: Option<Scope>) -> Result<GraphHead, StorageError> {
            unimplemented!()
        }
        async fn search(
            &self,
            _q: hylla_model::SearchQuery,
        ) -> Result<Page<SearchHit>, StorageError> {
            unimplemented!()
        }
        fn vector(&self) -> Option<&dyn VectorIndex> {
            unimplemented!()
        }
    }

    /// W1 concurrency: a retraction races a concurrent ingest that advances the
    /// matched paper between read and CAS. The CAS drifts ONCE, the bounded retry
    /// rebuilds its anchor off the ingest's new row, and the veracity lands
    /// FORWARD of it — final HEAD carries BOTH the ingest's structural content
    /// AND the retraction veracity (zero lost updates).
    #[tokio::test]
    async fn racing_ingest_drifts_cas_then_retry_preserves_both_writes() {
        let store = seed("10.1/x").await;
        let injector = DriftInjector::new(
            &store,
            Scope::Artifact(artifact()),
            paper_id(),
            DriftMode::Advance,
            1,
        );
        // Target band committed(3): strictly forward of the concurrent ingest's
        // committed(2) advance, so the retry can land.
        let report = apply_retractions(
            &injector,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(3).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("apply survives one drift");

        assert_eq!(report.veracity_writes, 1, "the flip landed after retry");
        assert_eq!(report.cas_retries, 1, "exactly one drift rebuild");
        assert!(report.retry_exhausted.is_empty());
        assert!(report.forward_blocked.is_empty());

        // HEAD: the ingest's content survived (no lost update) AND veracity 0.0.
        let head = head_paper(&store).await;
        assert_eq!(head.core.content.as_deref(), Some("concurrent-ingest-0"));
        assert_eq!(head.core.veracity, Some(0.0));
    }

    /// A live GDD session moves the matched paper into its working band inside
    /// the CAS's TOCTOU window. The adapter refuses (it will not clobber an
    /// in-flight edit), and that refusal is a STANDING condition — retrying it
    /// burns [`MAX_CAS_ATTEMPTS`] re-reads, misreports a session as a lost race,
    /// and drops the one sentence telling the operator what to do. So: exactly
    /// ONE `apply_cas`, no drift accounting, and the remedy carried verbatim.
    /// The genuine-drift control is
    /// `racing_ingest_drifts_cas_then_retry_preserves_both_writes` (unchanged).
    #[tokio::test]
    async fn working_band_refusal_is_reported_once_never_retried() {
        let store = seed("10.1/x").await;
        let injector = DriftInjector::new(
            &store,
            Scope::Artifact(artifact()),
            paper_id(),
            DriftMode::WorkingBand,
            1,
        );
        let report = apply_retractions(
            &injector,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(3).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("run Ok: a refused root never aborts the run");

        assert_eq!(
            injector.cas_calls(),
            1,
            "the working-band refusal was re-issued instead of classified"
        );
        assert_eq!(report.cas_retries, 0, "a refusal is not a drift rebuild");
        assert!(
            report.retry_exhausted.is_empty(),
            "a standing refusal must not masquerade as a lost race"
        );
        // The re-issue this classification replaces re-reads a row the session
        // just minted FORWARD of the run band, so a retried refusal lands here
        // instead — the misclassification, remedy-less, that must not survive.
        assert!(
            report.forward_blocked.is_empty(),
            "the refusal was retried and re-labelled a concurrent advance: {:?}",
            report.forward_blocked
        );
        assert_eq!(report.veracity_writes, 0, "nothing was written");

        assert_eq!(report.working_band_refused.len(), 1);
        let refused = &report.working_band_refused[0];
        assert_eq!(refused.doi, "10.1/x");
        assert_eq!(refused.node_id, paper_id().to_string());
        assert!(
            refused.detail.contains("To proceed:"),
            "the operator's remedy was discarded: {}",
            refused.detail
        );

        // The live working row is untouched: the refusal is a refusal, not a
        // partial write the report happens to describe.
        let head = head_paper(&store).await;
        assert!(head.version.version_start.is_working());
        assert_eq!(head.core.veracity, None);
    }

    /// The classification rests on the TYPED cause, never the producer's prose:
    /// a working-band clobber worded in text sharing no clause with the adapter's
    /// sentence is still recorded once and never retried. A text match would
    /// read it as a race and burn the retry budget.
    #[tokio::test]
    async fn working_band_refusal_is_classified_by_its_typed_cause_not_its_prose() {
        let store = seed("10.1/x").await;
        let injector = DriftInjector::new(
            &store,
            Scope::Artifact(artifact()),
            paper_id(),
            DriftMode::RewordedClobber,
            i64::MAX,
        );
        let report = apply_retractions(
            &injector,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(3).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("run Ok: a refused root never aborts the run");

        assert_eq!(injector.cas_calls(), 1, "a typed refusal was retried");
        assert_eq!(report.cas_retries, 0);
        assert!(report.retry_exhausted.is_empty());
        assert_eq!(report.working_band_refused.len(), 1);
        assert_eq!(
            report.working_band_refused[0].detail,
            "session holds this row. To proceed: wait"
        );
    }

    /// W1 exhaustion: a persistently-drifting paper loses every bounded retry →
    /// a typed `retry_exhausted` entry, while a SIBLING paper in the same run
    /// writes normally (other DOIs unaffected; the loser never clobbers).
    #[tokio::test]
    async fn persistent_drift_exhausts_retries_and_reports_without_blocking_siblings() {
        // Seed two bound papers under the target artifact.
        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        publish_fixture(&store, Snapshot::committed(1).unwrap()).await;
        let scope = Scope::Artifact(artifact());
        let paper_a = NodeIdBuilder::new(&artifact())
            .segment("paperA.pdf")
            .build();
        let paper_b = NodeIdBuilder::new(&artifact())
            .segment("paperB.pdf")
            .build();
        for id in [&paper_a, &paper_b] {
            let node = Node {
                core: NodeCore {
                    id: id.clone(),
                    scope: scope.clone(),
                    kind: SmolStr::from("doc.Doc"),
                    name: SmolStr::from("A Paper"),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                axes: hylla_model::AxisWindows::open(crate::testing::first_gitless_position())
                    .unwrap(),
                version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                enrichment: None,
            };
            Storage::apply(
                &store,
                ChangeSet {
                    position: crate::testing::first_gitless_position(),
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![node],
                    edges: Vec::new(),
                },
            )
            .await
            .expect("seed");
        }
        Storage::record_doi_binding(&store, "10.1/a", &scope, &paper_a)
            .await
            .expect("bind a");
        Storage::record_doi_binding(&store, "10.1/b", &scope, &paper_b)
            .await
            .expect("bind b");

        let injector = DriftInjector::new(
            &store,
            scope.clone(),
            paper_a.clone(),
            DriftMode::InPlace,
            i64::MAX,
        );
        let report = apply_retractions(
            &injector,
            &[
                event("10.1/a", RetractionKind::Retracted),
                event("10.1/b", RetractionKind::Retracted),
            ],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("run continues past the exhausted paper");

        // A exhausted (typed, non-fatal); B wrote.
        assert_eq!(report.retry_exhausted.len(), 1);
        assert_eq!(report.retry_exhausted[0].doi, "10.1/a");
        assert_eq!(report.retry_exhausted[0].node_id, paper_a.to_string());
        assert_eq!(report.retry_exhausted[0].attempts, MAX_CAS_ATTEMPTS);
        assert_eq!(report.cas_retries, u64::from(MAX_CAS_ATTEMPTS - 1));
        assert_eq!(report.veracity_writes, 1, "sibling B still wrote");

        // B flipped; A never clobbered (veracity untouched).
        let head_b = Storage::get_node(&store, &scope, &paper_b)
            .await
            .expect("b");
        assert_eq!(head_b.core.veracity, Some(0.0));
        let head_a = Storage::get_node(&store, &scope, &paper_a)
            .await
            .expect("a");
        assert_eq!(
            head_a.core.veracity, None,
            "exhausted paper never clobbered"
        );
    }

    /// W2 scoping: a DOI bound under artifact Y does NOT participate in a run
    /// targeting artifact X — it is reported `skipped_out_of_scope` and Y's paper
    /// is left untouched (no write at the wrong band).
    #[tokio::test]
    async fn out_of_scope_binding_is_skipped_and_reported() {
        let store = seed("10.1/x").await; // bound under artifact() (= "Y")
        let report = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &other_artifact(), // target "X" ≠ binding's artifact
        )
        .await
        .expect("apply");

        assert_eq!(report.skipped_out_of_scope, vec!["10.1/x".to_string()]);
        assert_eq!(report.events_matched, 0);
        assert_eq!(report.veracity_writes, 0);
        assert_eq!(report.scopes_applied, 0);
        assert_eq!(report.facts_recorded, 0);
        assert!(
            report.unmatched.is_empty(),
            "bound (elsewhere), not unmatched"
        );
        // Y's paper untouched.
        assert_eq!(head_paper(&store).await.core.veracity, None);
    }

    /// W3 batch-shape guard: [`guard_veracity_batch`] fail-loud rejects a batch
    /// carrying an edge OR an unanchored node, and accepts the well-formed
    /// single-root batch — the typed error path the pipeline's split prevents in
    /// practice but must lock against regressions.
    #[test]
    fn guard_veracity_batch_rejects_unanchored_rows_and_edges() {
        let scope = Scope::Artifact(artifact());
        let root = paper_id();
        let mut anchors = BTreeMap::new();
        anchors.insert(
            root.clone(),
            VeracityAnchor {
                expected_version_start: Snapshot::committed(1).unwrap(),
                expected_content_hash: hylla_model::content_fingerprint(
                    "doc.Doc", "A Paper", None, None,
                ),
            },
        );
        let anchored_node = Node {
            core: NodeCore {
                id: root.clone(),
                scope: scope.clone(),
                kind: SmolStr::from("doc.Doc"),
                name: SmolStr::from("A Paper"),
                locator: None,
                content: None,
                veracity: Some(0.0),
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_model::AxisWindows::open(crate::testing::first_gitless_position()).unwrap(),
            version: SnapshotWindow::open(Snapshot::committed(2).unwrap()),
            enrichment: None,
        };

        // Well-formed: exactly the anchored root, no edges/eviction.
        let ok = ChangeSet {
            position: crate::testing::first_gitless_position(),
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![anchored_node.clone()],
            edges: Vec::new(),
        };
        assert!(guard_veracity_batch(&ok, &anchors, &root).is_ok());

        // Carries an edge → reject.
        let with_edge = ChangeSet {
            position: crate::testing::first_gitless_position(),
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![anchored_node.clone()],
            edges: vec![Edge {
                from: root.clone(),
                to: root.clone(),
                edge_family: EdgeFamily::DependsOn,
                relation_kind: Some(SmolStr::from("retracts")),
                scope: scope.clone(),
                algo_provenance: SmolStr::from(RETRACTION_ALGO),
                confidence: 1.0,
                confidence_tier: ConfidenceTier::Extracted,
                veracity: None,
                span: None,
                axes: hylla_model::AxisWindows::open(crate::testing::first_gitless_position())
                    .unwrap(),
                version: SnapshotWindow::open(Snapshot::committed(2).unwrap()),
            }],
        };
        assert!(matches!(
            guard_veracity_batch(&with_edge, &anchors, &root),
            Err(RetractionApplyError::UnanchoredVeracityBatch { .. })
        ));

        // Carries a node NOT in the anchor map → reject.
        let stowaway = NodeIdBuilder::new(&artifact()).segment("stowaway").build();
        let mut with_extra_node = ok.clone();
        with_extra_node.nodes.push(Node {
            core: NodeCore {
                id: stowaway,
                scope,
                kind: SmolStr::from("external.RetractionNotice"),
                name: SmolStr::from("n"),
                locator: None,
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_model::AxisWindows::open(crate::testing::first_gitless_position()).unwrap(),
            version: SnapshotWindow::open(Snapshot::committed(2).unwrap()),
            enrichment: None,
        });
        assert!(matches!(
            guard_veracity_batch(&with_extra_node, &anchors, &root),
            Err(RetractionApplyError::UnanchoredVeracityBatch { .. })
        ));

        // L8: a DUPLICATE anchored node id (same root twice) → reject. Both
        // copies ARE in the anchor map, so the old `contains_key`-only guard
        // would pass it; the second copy would ON CONFLICT clobber the first
        // unanchored. Must fail LOUD here, never burn CAS retries as
        // `retry_exhausted`.
        let mut with_dup = ok.clone();
        with_dup.nodes.push(anchored_node.clone());
        assert!(matches!(
            guard_veracity_batch(&with_dup, &anchors, &root),
            Err(RetractionApplyError::UnanchoredVeracityBatch { .. })
        ));

        // L10: a batch carrying an EVICTION → reject (a veracity CAS batch must
        // carry ONLY its anchored root; an eviction is an unguarded side-write).
        let with_evict = ChangeSet {
            position: crate::testing::first_gitless_position(),
            scope: Scope::Artifact(artifact()),
            evict_file_paths: vec![camino::Utf8PathBuf::from("src/paper.rs")],
            nodes: vec![anchored_node.clone()],
            edges: Vec::new(),
        };
        assert!(matches!(
            guard_veracity_batch(&with_evict, &anchors, &root),
            Err(RetractionApplyError::UnanchoredVeracityBatch { .. })
        ));
    }

    /// W1 idempotency: a crash-redo re-run (same events, same band) read-check-
    /// skips the already-flipped paper — zero CAS churn (`cas_retries == 0`), the
    /// skip surfaced in the report.
    #[tokio::test]
    async fn idempotent_rerun_read_check_skips_with_no_cas_churn() {
        let store = seed("10.1/x").await;
        let ev = [event("10.1/x", RetractionKind::Retracted)];
        let first = apply_retractions(&store, &ev, Snapshot::committed(2).unwrap(), 1, &artifact())
            .await
            .expect("run 1");
        assert_eq!(first.veracity_writes, 1);
        assert!(first.skipped_idempotent.is_empty());
        assert_eq!(first.cas_retries, 0);

        // Crash-redo: re-run at the SAME band. The paper is already at 0.0.
        let second =
            apply_retractions(&store, &ev, Snapshot::committed(2).unwrap(), 2, &artifact())
                .await
                .expect("run 2");
        assert_eq!(second.veracity_writes, 0, "no re-flip");
        assert_eq!(second.skipped_idempotent, vec!["10.1/x".to_string()]);
        assert_eq!(second.cas_retries, 0, "no wasted CAS");
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));
    }

    // ---- L1-L10 wire-fix probes ------------------------------------------

    /// Derives the next committed band the SAME way the CLI's
    /// `next_committed_snapshot` does — band `latest_version+1`, or band 1 with
    /// no artifact row — so a lifecycle test proves the P4 deadlock is killed by
    /// deriving (never hardcoding) the band each run.
    async fn derive_band(store: &SqliteStorage, art: &ArtifactRef) -> Snapshot {
        match Storage::get_artifact(store, art).await {
            Ok(m) => Snapshot::committed(m.latest_version.band() + 1).unwrap(),
            Err(StorageError::ArtifactNotFound(_)) => Snapshot::committed(1).unwrap(),
            Err(e) => panic!("get_artifact: {e}"),
        }
    }

    /// Seeds like [`seed`] but ALSO records the artifact meta at
    /// `latest_version = committed(1)`, so [`derive_band`] yields band 2 for the
    /// first run (mirrors a real `ingest repo` that leaves both the paper AND
    /// the meta at band 1).
    async fn seed_with_meta(doi: &str) -> SqliteStorage {
        let store = seed(doi).await;
        Storage::upsert_artifact(
            &store,
            &artifact(),
            &ArtifactMeta {
                display_name: "A Paper".to_string(),
                latest_version: Snapshot::committed(1).unwrap(),
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("seed meta");
        store
    }

    /// L1 / P4: the full lifecycle — retract → reinstate → correction — with the
    /// band DERIVED from the artifact meta each run (as the CLI does). Each run
    /// PERSISTS its band advance, so the next event derives a strictly-forward
    /// band and lands with ZERO forward blocks. Without the L1 persist, run 2
    /// would re-derive band 2, find the paper HEAD already there, and forward-
    /// block forever (the deadlock).
    #[tokio::test]
    async fn full_lifecycle_advances_bands_and_never_forward_blocks() {
        let store = seed_with_meta("10.1/x").await;
        let art = artifact();

        // Run 1: retract → veracity 0.0 at band 2, meta advances to 2.
        let b1 = derive_band(&store, &art).await;
        assert_eq!(b1, Snapshot::committed(2).unwrap(), "first derived band");
        let r1 = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            b1,
            1,
            &art,
        )
        .await
        .expect("retract");
        assert_eq!(r1.veracity_writes, 1);
        assert!(r1.forward_blocked.is_empty(), "retract not blocked");
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));

        // Run 2: reinstate → derives band 3 (meta persisted at 2), veracity None.
        let b2 = derive_band(&store, &art).await;
        assert_eq!(b2, Snapshot::committed(3).unwrap(), "band advanced past 2");
        let r2 = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Reinstated)],
            b2,
            2,
            &art,
        )
        .await
        .expect("reinstate");
        assert_eq!(r2.veracity_writes, 1);
        assert!(
            r2.forward_blocked.is_empty(),
            "reinstate lands forward, not blocked (P4 killed)"
        );
        assert_eq!(head_paper(&store).await.core.veracity, None);

        // Run 3: correction → derives band 4, veracity 0.5.
        let b3 = derive_band(&store, &art).await;
        assert_eq!(b3, Snapshot::committed(4).unwrap());
        let r3 = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Corrected)],
            b3,
            3,
            &art,
        )
        .await
        .expect("correct");
        assert_eq!(r3.veracity_writes, 1);
        assert!(r3.forward_blocked.is_empty());
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.5));

        // Meta persisted at band 4 (the correction band), display_name kept.
        let meta = Storage::get_artifact(&store, &art).await.expect("meta");
        assert_eq!(meta.latest_version, Snapshot::committed(4).unwrap());
        assert_eq!(meta.display_name, "A Paper", "display_name preserved");
        // Time-travel intact: as_of band 2 still retracted (0.0).
        let at2 = nodes_at(
            &store,
            Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap())),
        )
        .await;
        let p2 = at2.iter().find(|n| n.core.id == paper_id()).expect("p@2");
        assert_eq!(p2.core.veracity, Some(0.0));
    }

    /// DL-51.1 / M1: crash-safety WITHOUT the settled-idempotent heuristic. A
    /// rerun after a crash BETWEEN the writes and the band persist re-derives the
    /// same floor, finds the DOI FULLY idempotent (veracity + verb edge already
    /// at HEAD), and does NOTHING — the meta is NOT phantom-advanced. Convergence
    /// still holds: a later reinstate derives its band off the paper HEAD
    /// (band 2 + 1 = 3), not the stale meta, so it lands and is never blocked.
    #[tokio::test]
    async fn crash_rerun_is_idempotent_and_later_event_converges_off_head() {
        let store = seed_with_meta("10.1/x").await;
        let art = artifact();
        // Simulate the crashed attempt's landed writes: retract at band 2, then
        // ROLL BACK the meta to band 1 (as if the band persist never ran).
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &art,
        )
        .await
        .expect("retract");
        Storage::upsert_artifact(
            &store,
            &art,
            &ArtifactMeta {
                display_name: "A Paper".to_string(),
                latest_version: Snapshot::committed(1).unwrap(),
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("simulate lost band persist");

        // Rerun re-derives floor band 2, finds the DOI fully idempotent (0.0 +
        // retracts edge), performs NO write, and does NOT touch the meta.
        let b = derive_band(&store, &art).await;
        assert_eq!(b, Snapshot::committed(2).unwrap());
        let rerun = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            b,
            2,
            &art,
        )
        .await
        .expect("crash rerun");
        assert_eq!(rerun.veracity_writes, 0, "fully idempotent, no re-flip");
        assert_eq!(rerun.edges_minted, 0, "verb edge already present");
        assert_eq!(rerun.notices_minted, 0);
        assert_eq!(rerun.skipped_idempotent, vec!["10.1/x".to_string()]);
        let meta = Storage::get_artifact(&store, &art).await.expect("meta");
        assert_eq!(
            meta.latest_version,
            Snapshot::committed(1).unwrap(),
            "M1: an all-idempotent rerun advances NO phantom band"
        );

        // A later reinstate derives its band OFF THE PAPER HEAD (band 2 + 1 = 3),
        // not the stale meta, so it lands and is never blocked (deadlock killed).
        let b2 = derive_band(&store, &art).await; // floor = stale-meta 1 + 1 = 2
        assert_eq!(b2, Snapshot::committed(2).unwrap());
        let r = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Reinstated)],
            b2,
            3,
            &art,
        )
        .await
        .expect("reinstate");
        assert_eq!(r.veracity_writes, 1);
        assert!(r.forward_blocked.is_empty());
        assert_eq!(
            head_paper(&store).await.version.version_start,
            Snapshot::committed(3).unwrap(),
            "reinstate lands at HEAD+1, converging past the stale meta floor"
        );
        assert_eq!(head_paper(&store).await.core.veracity, None);
    }

    /// D1b / AF7(i): the persist leg now typed-REJECTS a working-band candidate
    /// LOUD instead of silently writing the residue. DISCRIMINATING vs the old
    /// `get_artifact`-check-then-`upsert_artifact` idiom: that idiom band-compared
    /// `2` (working band of `2*SCALE+7`) `> 1` and upserted `latest_version =
    /// 2*SCALE+7` — a working-band value stamped into the committed head; the
    /// atomic `advance_artifact_latest_version` refuses it before any write. A head
    /// advance records committed identity ONLY.
    #[tokio::test]
    async fn persist_band_advance_rejects_working_band_candidate_loud() {
        let store = seed_with_meta("10.1/x").await;
        let art = artifact();
        // A working-band snapshot: band 2 boundary + seq 7 residue (off-boundary).
        let working = Snapshot::new(Snapshot::committed(2).unwrap().value() + 7);

        let err = persist_band_advance(&store, &art, working)
            .await
            .expect_err("working-band candidate must be rejected LOUD");
        assert!(
            matches!(
                err,
                RetractionApplyError::Storage(StorageError::ArtifactAdvanceWorkingBand { .. })
            ),
            "expected typed ArtifactAdvanceWorkingBand, got {err:?}"
        );
        // No write landed: meta stays at the seeded committed band 1.
        let meta = Storage::get_artifact(&store, &art).await.expect("meta");
        assert_eq!(
            meta.latest_version,
            Snapshot::committed(1).unwrap(),
            "reject wrote nothing"
        );
    }

    /// D1b / AF7(i) race-shape (M1 probe): concurrent band persists on ONE
    /// `(artifact, branch)` converge on the MAX band, NEVER a lost update. `N`
    /// tasks race SHUFFLED committed bands through [`persist_band_advance`] (the
    /// live retraction/ingest persist leg) against one shared SQLite connection;
    /// the atomic advance keeps the head monotonic. The old
    /// `get_artifact`-check-then-`upsert_artifact` idiom could not: two writers
    /// read the same head, both wrote forward, and the LOWER band landing last
    /// regressed the recorded head below `N`. Real SQLite, real concurrency.
    ///
    /// LIMIT (honest): this is a NON-DETERMINISTIC race probe — a mutant that
    /// breaks the atomicity may still pass here on a run where the scheduler
    /// happens not to interleave the writers. The atomicity itself is locked
    /// DETERMINISTICALLY at the storage adapter's single-statement
    /// `INSERT ... ON CONFLICT` band-`CASE`
    /// (`hylla-storage-sqlite` `advance_latest_version_is_atomic_under_concurrent_band_race`,
    /// artifact.rs); this probe pins the LIVE persist leg wires through to it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_band_advances_never_regress_head() {
        use tokio::task::JoinSet;

        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        let art = artifact();

        // Stride-7 walk mod N (gcd(7,32)=1) visits every band once, SHUFFLED —
        // a lost update surfaces as a final head below N.
        const N: i64 = 32;
        let bands: Vec<i64> = (0..N).map(|i| ((i * 7) % N) + 1).collect();

        let mut set = JoinSet::new();
        for band in bands {
            let store = store.clone();
            let art = art.clone();
            set.spawn(async move {
                persist_band_advance(&store, &art, Snapshot::committed(band).unwrap()).await
            });
        }
        while let Some(joined) = set.join_next().await {
            joined
                .expect("persist task must not panic")
                .expect("every concurrent persist must succeed");
        }

        let meta = Storage::get_artifact(&store, &art)
            .await
            .expect("final head");
        assert_eq!(
            meta.latest_version,
            Snapshot::committed(N).unwrap(),
            "concurrent mixed-band persists must converge on MAX, never a lost update"
        );
        // Fresh-row seed path: display_name defaulted to the artifact_id.
        assert_eq!(meta.display_name, art.artifact_id.as_str());
    }

    /// DL-51.1 / M1: paper A at band 5, a fresh paper B at band 1, one run with
    /// floor band 3. Head-aware derivation lifts the WHOLE run to band 6 (max
    /// HEAD 5 + 1), so BOTH papers process forward — no forward-block, no sibling
    /// aborted, and each prior state stays readable `as_of` its own band.
    #[tokio::test]
    async fn heads_at_mixed_bands_all_derive_forward() {
        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        publish_fixture(&store, Snapshot::committed(1).unwrap()).await;
        let scope = Scope::Artifact(artifact());
        let paper_a = NodeIdBuilder::new(&artifact()).segment("A.pdf").build();
        let paper_b = NodeIdBuilder::new(&artifact()).segment("B.pdf").build();
        // A seeded AHEAD at band 5; B fresh at band 1.
        for (id, band) in [(&paper_a, 5_i64), (&paper_b, 1_i64)] {
            Storage::apply(
                &store,
                ChangeSet {
                    position: crate::testing::first_gitless_position(),
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![Node {
                        core: NodeCore {
                            id: id.clone(),
                            scope: scope.clone(),
                            kind: SmolStr::from("doc.Doc"),
                            name: SmolStr::from("A Paper"),
                            locator: None,
                            content: None,
                            veracity: None,
                            embedding_rejected: false,
                            external_calls: Vec::new(),
                            split_label: None,
                            structural_only: false,
                        },
                        axes: hylla_model::AxisWindows::open(
                            crate::testing::first_gitless_position(),
                        )
                        .unwrap(),
                        version: SnapshotWindow::open(Snapshot::committed(band).unwrap()),
                        enrichment: None,
                    }],
                    edges: Vec::new(),
                },
            )
            .await
            .expect("seed");
        }
        Storage::record_doi_binding(&store, "10.1/a", &scope, &paper_a)
            .await
            .expect("bind a");
        Storage::record_doi_binding(&store, "10.1/b", &scope, &paper_b)
            .await
            .expect("bind b");

        let report = apply_retractions(
            &store,
            &[
                event("10.1/a", RetractionKind::Retracted),
                event("10.1/b", RetractionKind::Retracted),
            ],
            Snapshot::committed(3).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("run Ok, both derive forward");

        // NO forward-block: head-aware derivation lifts the run to band 6.
        assert!(report.forward_blocked.is_empty());
        assert_eq!(report.veracity_writes, 2, "both A and B wrote");
        assert_eq!(report.notices_minted, 2, "one notice per DOI");
        assert_eq!(report.edges_minted, 2);

        // Both flipped to 0.0 at the derived band 6 (max HEAD 5 + 1).
        let head_a = Storage::get_node(&store, &scope, &paper_a)
            .await
            .expect("a");
        assert_eq!(head_a.core.veracity, Some(0.0));
        assert_eq!(
            head_a.version.version_start,
            Snapshot::committed(6).unwrap()
        );
        let head_b = Storage::get_node(&store, &scope, &paper_b)
            .await
            .expect("b");
        assert_eq!(head_b.core.veracity, Some(0.0));
        assert_eq!(
            head_b.version.version_start,
            Snapshot::committed(6).unwrap()
        );

        // Time-travel intact: as_of band 5 A is still its prior (None) state.
        let at5 = nodes_at(
            &store,
            Some(SnapshotPredicate::at(Snapshot::committed(5).unwrap())),
        )
        .await;
        let a5 = at5.iter().find(|n| n.core.id == paper_a).expect("a@5");
        assert_eq!(a5.core.veracity, None);

        // Two notices at HEAD (one per DOI).
        let head = nodes_at(&store, None).await;
        let notices = head
            .iter()
            .filter(|n| n.core.kind == "external.RetractionNotice")
            .count();
        assert_eq!(notices, 2);
    }

    /// DL-51.1 / M1: a paper HEAD BEYOND the meta-derived floor band does NOT
    /// forward-block — head-aware derivation lands the write at `HEAD+1` (never
    /// backward), flips veracity forward, and preserves time-travel (the prior
    /// state stays readable `as_of` its own band). This is the behavior that
    /// REPLACES the old committed-head forward-block.
    #[tokio::test]
    async fn head_beyond_floor_derives_forward_and_flips() {
        let store = seed("10.1/x").await;
        // Advance the paper to band 4 with a real veracity already set (0.5).
        let mut head = head_paper(&store).await;
        head.core.veracity = Some(0.5);
        head.version = SnapshotWindow::open(Snapshot::committed(4).unwrap());
        Storage::apply(
            &store,
            ChangeSet {
                position: crate::testing::first_gitless_position(),
                scope: Scope::Artifact(artifact()),
                evict_file_paths: Vec::new(),
                nodes: vec![head],
                edges: Vec::new(),
            },
        )
        .await
        .expect("advance paper to band 4");

        // Run with floor band 3 — BEHIND the paper's band-4 HEAD. Head-aware
        // derivation lifts the write to band 5 (HEAD 4 + 1), not band 3.
        let report = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(3).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("run Ok");

        assert!(
            report.forward_blocked.is_empty(),
            "a committed head never forward-blocks under head-aware derivation"
        );
        assert_eq!(report.veracity_writes, 1, "flip lands forward at band 5");
        assert_eq!(report.notices_minted, 1);
        // HEAD flipped to 0.0 at the derived band 5.
        let after = head_paper(&store).await;
        assert_eq!(after.core.veracity, Some(0.0));
        assert_eq!(after.version.version_start, Snapshot::committed(5).unwrap());
        // Time-travel intact: as_of band 4 still the prior 0.5 state.
        let at4 = nodes_at(
            &store,
            Some(SnapshotPredicate::at(Snapshot::committed(4).unwrap())),
        )
        .await;
        let p4 = at4.iter().find(|n| n.core.id == paper_id()).expect("p@4");
        assert_eq!(p4.core.veracity, Some(0.5));
    }

    /// L3: a real notice enrichment SURVIVES a later lifecycle event (reinstate)
    /// whose winner is non-idempotent — the notice identity already exists at
    /// HEAD, so its structural re-upsert (which would carry `enrichment: None`)
    /// is skipped, while the new `reinstates` edge is still minted.
    #[tokio::test]
    async fn notice_enrichment_survives_reinstate() {
        let store = seed("10.1/x").await;
        let scope = Scope::Artifact(artifact());
        // Retract at band 2 → notice minted.
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("retract");

        // Enrich the notice at band 3 (a real `hylla_submit_summary` graft).
        let notice_id = NodeIdBuilder::new(&artifact())
            .segment("_retraction")
            .segment("10.1/x")
            .build();
        let mut notice = Storage::get_node(&store, &scope, &notice_id)
            .await
            .expect("notice");
        notice.core.veracity = None;
        notice.version = SnapshotWindow::open(Snapshot::committed(3).unwrap());
        notice.enrichment = Some(Enrichment {
            algo_provenance: SmolStr::from("human-curated"),
            algo_version: SmolStr::from("v1"),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "Curated retraction context.".to_string(),
        });
        Storage::apply(
            &store,
            ChangeSet {
                position: crate::testing::first_gitless_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![notice],
                edges: Vec::new(),
            },
        )
        .await
        .expect("enrich notice");

        // Reinstate at band 4 — non-idempotent veracity flip, same notice id.
        let report = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Reinstated)],
            Snapshot::committed(4).unwrap(),
            2,
            &artifact(),
        )
        .await
        .expect("reinstate");
        assert_eq!(report.veracity_writes, 1);
        assert_eq!(
            report.notices_minted, 0,
            "notice not re-minted (L3 read-check-skip)"
        );
        assert_eq!(report.edges_minted, 1, "reinstates edge still minted");

        // Enrichment SURVIVED the reinstate (never nulled by a re-upsert).
        let after = Storage::get_node(&store, &scope, &notice_id)
            .await
            .expect("notice after");
        let enr = after.enrichment.expect("enrichment survives");
        assert_eq!(enr.summary, "Curated retraction context.");
        assert_eq!(head_paper(&store).await.core.veracity, None);
    }

    /// L5 / P3: a DOI bound to the target artifact AND another artifact is
    /// PROCESSED (its in-scope binding writes veracity) and is NEVER listed in
    /// `skipped_out_of_scope` — a processed DOI is never a skipped DOI.
    #[tokio::test]
    async fn mixed_binding_doi_is_processed_not_skipped() {
        let store = seed("10.1/x").await; // bound under artifact() at band 1
        // ALSO bind the same DOI under another artifact (out-of-scope leg).
        let other_scope = Scope::Artifact(other_artifact());
        let other_paper = NodeIdBuilder::new(&other_artifact())
            .segment("other.pdf")
            .build();
        Storage::apply(
            &store,
            ChangeSet {
                position: crate::testing::first_gitless_position(),
                scope: other_scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![Node {
                    core: NodeCore {
                        id: other_paper.clone(),
                        scope: other_scope.clone(),
                        kind: SmolStr::from("doc.Doc"),
                        name: SmolStr::from("Other"),
                        locator: None,
                        content: None,
                        veracity: None,
                        embedding_rejected: false,
                        external_calls: Vec::new(),
                        split_label: None,
                        structural_only: false,
                    },
                    axes: hylla_model::AxisWindows::open(crate::testing::first_gitless_position())
                        .unwrap(),
                    version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                    enrichment: None,
                }],
                edges: Vec::new(),
            },
        )
        .await
        .expect("seed other");
        Storage::record_doi_binding(&store, "10.1/x", &other_scope, &other_paper)
            .await
            .expect("bind other");

        let report = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(), // target = artifact() (the in-scope leg)
        )
        .await
        .expect("run");

        assert_eq!(report.events_matched, 1, "the in-scope DOI is processed");
        assert_eq!(report.veracity_writes, 1);
        assert!(
            report.skipped_out_of_scope.is_empty(),
            "a processed DOI is never skipped_out_of_scope (L5)"
        );
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));
        // The other-artifact paper was NOT touched (its band is not this run's).
        assert_eq!(
            Storage::get_node(&store, &other_scope, &other_paper)
                .await
                .expect("other")
                .core
                .veracity,
            None
        );
    }

    /// L7 / P5: a DOI bound to TWO paper roots under the target mints exactly
    /// ONE notice (physical count) and TWO edges — one per bound paper — and
    /// flips both papers' veracity.
    #[tokio::test]
    async fn two_binding_doi_mints_one_notice_two_edges() {
        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        publish_fixture(&store, Snapshot::committed(1).unwrap()).await;
        let scope = Scope::Artifact(artifact());
        let p1 = NodeIdBuilder::new(&artifact()).segment("one.pdf").build();
        let p2 = NodeIdBuilder::new(&artifact()).segment("two.pdf").build();
        for id in [&p1, &p2] {
            Storage::apply(
                &store,
                ChangeSet {
                    position: crate::testing::first_gitless_position(),
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![Node {
                        core: NodeCore {
                            id: id.clone(),
                            scope: scope.clone(),
                            kind: SmolStr::from("doc.Doc"),
                            name: SmolStr::from("A Paper"),
                            locator: None,
                            content: None,
                            veracity: None,
                            embedding_rejected: false,
                            external_calls: Vec::new(),
                            split_label: None,
                            structural_only: false,
                        },
                        axes: hylla_model::AxisWindows::open(
                            crate::testing::first_gitless_position(),
                        )
                        .unwrap(),
                        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                        enrichment: None,
                    }],
                    edges: Vec::new(),
                },
            )
            .await
            .expect("seed");
            Storage::record_doi_binding(&store, "10.1/dup", &scope, id)
                .await
                .expect("bind");
        }

        let report = apply_retractions(
            &store,
            &[event("10.1/dup", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("run");

        assert_eq!(report.notices_minted, 1, "ONE physical notice for the DOI");
        assert_eq!(report.edges_minted, 2, "one edge per bound paper root");
        assert_eq!(report.veracity_writes, 2, "both papers flipped");
        // Exactly one notice node at HEAD, two verb edges from it.
        let head = nodes_at(&store, None).await;
        assert_eq!(
            head.iter()
                .filter(|n| n.core.kind == "external.RetractionNotice")
                .count(),
            1
        );
        let edges = edges_of(&store).await;
        assert_eq!(
            edges
                .iter()
                .filter(|e| e.relation_kind.as_deref() == Some("retracts"))
                .count(),
            2
        );
    }

    // ---- DL-51 (M1-M7) falsifier-probe reproductions ----------------------

    /// Reads a scope's HEAD verb edges (helper for the DL-51 edge-presence
    /// probes).
    async fn verb_edges(store: &SqliteStorage) -> Vec<String> {
        edges_of(store)
            .await
            .into_iter()
            .filter_map(|e| e.relation_kind.map(|k| k.to_string()))
            .collect()
    }

    /// M1(a) + M7: the crash + WINNER-CHANGE probe. A crashed retract left the
    /// paper HEAD at band 2 but the meta stale at band 1; the rerun's winner has
    /// FLIPPED to Reinstated. Head-aware derivation lands the reinstate at
    /// band 3 (HEAD 2 + 1), meta advances to 3, veracity → None — no forward
    /// block. The window split is asserted (M7): the veracity leg closes the
    /// paper's band-2 window; the structural leg (new reinstates edge, reused
    /// notice) closes none.
    #[tokio::test]
    async fn crash_rerun_with_winner_change_lands_forward() {
        let store = seed_with_meta("10.1/x").await;
        let art = artifact();
        // Crashed attempt: retract at band 2 (HEAD now band 2), then lose the
        // band persist (meta rolled back to 1).
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &art,
        )
        .await
        .expect("retract");
        Storage::upsert_artifact(
            &store,
            &art,
            &ArtifactMeta {
                display_name: "A Paper".to_string(),
                latest_version: Snapshot::committed(1).unwrap(),
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("simulate lost band persist");

        // Rerun with a CHANGED winner (Reinstated). Floor = stale meta 1 + 1 = 2,
        // but the paper HEAD is at band 2, so derivation lifts to band 3.
        let floor = derive_band(&store, &art).await;
        assert_eq!(floor, Snapshot::committed(2).unwrap());
        let r = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Reinstated)],
            floor,
            2,
            &art,
        )
        .await
        .expect("winner-change rerun");

        assert_eq!(r.veracity_writes, 1, "reinstate lands");
        assert!(r.forward_blocked.is_empty(), "converges, never blocks");
        // M7 window split: veracity leg closes the band-2 row; structural adds a
        // new reinstates edge + reuses the existing notice ⇒ no structural close.
        assert_eq!(r.veracity_windows_closed, 1);
        assert_eq!(r.structural_windows_closed, 0);
        assert_eq!(r.notices_minted, 0, "notice reused (L3)");
        assert_eq!(r.edges_minted, 1, "reinstates edge minted");

        let head = head_paper(&store).await;
        assert_eq!(head.core.veracity, None, "restored");
        assert_eq!(head.version.version_start, Snapshot::committed(3).unwrap());
        let meta = Storage::get_artifact(&store, &art).await.expect("meta");
        assert_eq!(meta.latest_version, Snapshot::committed(3).unwrap());
        // Both verb edges exist at HEAD (retracts from the crashed run, reinstates now).
        let verbs = verb_edges(&store).await;
        assert!(verbs.contains(&"retracts".to_string()));
        assert!(verbs.contains(&"reinstates".to_string()));
    }

    /// M1(b): the no-op-resync band-inflation probe. After ONE retract, FIVE
    /// identical resyncs each find the DOI fully idempotent (veracity + verb edge
    /// at HEAD) → zero writes, zero CAS, and the meta band NEVER inflates (no
    /// phantom bands).
    #[tokio::test]
    async fn noop_resyncs_do_not_inflate_bands() {
        let store = seed_with_meta("10.1/x").await;
        let art = artifact();
        let b = derive_band(&store, &art).await;
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            b,
            1,
            &art,
        )
        .await
        .expect("retract");
        let meta_after_first = Storage::get_artifact(&store, &art).await.expect("meta");
        assert_eq!(
            meta_after_first.latest_version,
            Snapshot::committed(2).unwrap()
        );

        for i in 0..5 {
            let floor = derive_band(&store, &art).await;
            let r = apply_retractions(
                &store,
                &[event("10.1/x", RetractionKind::Retracted)],
                floor,
                10 + i,
                &art,
            )
            .await
            .expect("resync");
            assert_eq!(r.veracity_writes, 0, "resync writes nothing");
            assert_eq!(r.edges_minted, 0);
            assert_eq!(r.notices_minted, 0);
            assert_eq!(r.cas_retries, 0);
            assert_eq!(r.skipped_idempotent, vec!["10.1/x".to_string()]);
        }
        // Meta NEVER moved past the single real write's band 2.
        let meta = Storage::get_artifact(&store, &art).await.expect("meta");
        assert_eq!(
            meta.latest_version,
            Snapshot::committed(2).unwrap(),
            "five no-op resyncs = zero phantom bands"
        );
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.0));
    }

    /// M2: Concern@N then Corrected@N+1. Both map veracity to 0.5, so the OLD
    /// veracity-only idempotency key would (wrongly) skip and report
    /// `skipped_idempotent` while the `corrects` edge never landed. The M2 key
    /// (veracity AND verb edge) correctly mints the `corrects` edge, issues NO
    /// veracity CAS (already 0.5), and the report is truthful (not skipped).
    #[tokio::test]
    async fn concern_then_corrected_mints_edge_not_skipped() {
        let store = seed_with_meta("10.1/x").await;
        let art = artifact();
        // Concern → veracity 0.5, concern edge, meta → 2.
        apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Concern)],
            derive_band(&store, &art).await,
            1,
            &art,
        )
        .await
        .expect("concern");
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.5));

        // Corrected: veracity still 0.5 (matches) but the corrects edge is ABSENT.
        let floor = derive_band(&store, &art).await;
        let r = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Corrected)],
            floor,
            2,
            &art,
        )
        .await
        .expect("corrected");

        assert!(
            r.skipped_idempotent.is_empty(),
            "veracity-equal + edge-absent is NOT idempotent (M2)"
        );
        assert_eq!(r.edges_minted, 1, "corrects edge minted");
        assert_eq!(r.veracity_writes, 0, "veracity already 0.5, no CAS");
        assert_eq!(r.notices_minted, 0, "notice reused");
        // Both verb edges live at HEAD.
        let verbs = verb_edges(&store).await;
        assert!(verbs.contains(&"concern".to_string()));
        assert!(verbs.contains(&"corrects".to_string()));
        assert_eq!(head_paper(&store).await.core.veracity, Some(0.5));
    }

    /// M2: a FIRST Reinstated against a legacy `None` veracity. Target None ==
    /// HEAD None (veracity matches) but the reinstates edge is absent ⇒ NOT
    /// idempotent: the notice + reinstates edge mint, no veracity CAS fires, and
    /// the DOI is NOT reported as skipped.
    #[tokio::test]
    async fn first_reinstated_against_legacy_none_mints_notice_and_edge() {
        let store = seed("10.1/x").await;
        let r = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Reinstated)],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("reinstate");

        assert!(
            r.skipped_idempotent.is_empty(),
            "edge absent ⇒ not idempotent"
        );
        assert_eq!(r.notices_minted, 1);
        assert_eq!(r.edges_minted, 1);
        assert_eq!(r.veracity_writes, 0, "None == None, no veracity CAS");
        let verbs = verb_edges(&store).await;
        assert!(verbs.contains(&"reinstates".to_string()));
        assert_eq!(head_paper(&store).await.core.veracity, None);
    }

    /// M3: a matched bound node whose HEAD sits at a NON-committed WORKING band
    /// (a live GDD edit) is reported `working_band_blocked` and NEVER written —
    /// a committed veracity band cannot be derived over an in-progress working
    /// row. Reproduced against a REAL working-band HEAD minted via
    /// `advance_working` (a plain `apply` of a working band is rejected by the
    /// adapter, so a genuine GDD advance is the only faithful way to reach it).
    #[tokio::test]
    async fn working_band_head_is_blocked_not_written() {
        use hylla_model::{HashHex, Locator};
        use hylla_storage::WorkingAdvance;

        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        publish_fixture(&store, Snapshot::committed(1).unwrap()).await;
        let scope = Scope::Artifact(artifact());
        let region = HashHex::parse("ef46db3751d8e999").unwrap();
        let locator = Locator {
            file_path: "paper.md".into(),
            start_byte: 0,
            end_byte: 2,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 2,
            region_hash: region.clone(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        };
        let located = |content: &str| Node {
            core: NodeCore {
                id: paper_id(),
                scope: scope.clone(),
                kind: SmolStr::from("doc.Doc"),
                name: SmolStr::from("A Paper"),
                locator: Some(locator.clone()),
                content: Some(content.to_string()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_model::AxisWindows::open(crate::testing::first_gitless_position()).unwrap(),
            version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
            enrichment: None,
        };
        // Seed committed(1) WITH a locator, then first-edit it into working(1,1).
        Storage::apply(
            &store,
            ChangeSet {
                position: crate::testing::first_gitless_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![located("v0")],
                edges: Vec::new(),
            },
        )
        .await
        .expect("seed committed located node");
        store
            .advance_working(WorkingAdvance {
                node: located("v1"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: region,
            })
            .await
            .expect("first GDD edit → working(1,1)");
        Storage::record_doi_binding(&store, "10.1/x", &scope, &paper_id())
            .await
            .expect("bind");

        let working = Snapshot::working(1, 1).unwrap();
        let head_before = head_paper(&store).await;
        assert!(
            head_before.version.version_start.is_working(),
            "precondition: HEAD is a working band"
        );

        let r = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(3).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("run Ok");

        assert_eq!(r.working_band_blocked.len(), 1);
        assert_eq!(r.working_band_blocked[0].doi, "10.1/x");
        assert_eq!(r.working_band_blocked[0].node_id, paper_id().to_string());
        assert_eq!(r.working_band_blocked[0].head_snapshot, working.value());
        assert_eq!(r.veracity_writes, 0);
        assert_eq!(r.notices_minted, 0);
        assert_eq!(r.edges_minted, 0);
        // Node untouched (still the working-band edit, veracity None).
        let head = head_paper(&store).await;
        assert_eq!(head.core.veracity, None);
        assert_eq!(head.version.version_start, working);
    }

    /// M4: a FOREIGN node (a `file.Source`) squatting on the deterministic notice
    /// id is a collision — reported per-DOI + skipped, the foreign node NEVER
    /// closed/overwritten, siblings unaffected.
    #[tokio::test]
    async fn notice_id_collision_with_foreign_node_is_reported_not_overwritten() {
        let store = seed("10.1/x").await;
        let scope = Scope::Artifact(artifact());
        let notice_id = NodeIdBuilder::new(&artifact())
            .segment("_retraction")
            .segment("10.1/x")
            .build();
        // Squat a file.Source on the notice id.
        Storage::apply(
            &store,
            ChangeSet {
                position: crate::testing::first_gitless_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![Node {
                    core: NodeCore {
                        id: notice_id.clone(),
                        scope: scope.clone(),
                        kind: SmolStr::from("file.Source"),
                        name: SmolStr::from("squatter.rs"),
                        locator: None,
                        content: Some("fn main() {}".to_string()),
                        veracity: None,
                        embedding_rejected: false,
                        external_calls: Vec::new(),
                        split_label: None,
                        structural_only: false,
                    },
                    axes: hylla_model::AxisWindows::open(crate::testing::first_gitless_position())
                        .unwrap(),
                    version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                    enrichment: None,
                }],
                edges: Vec::new(),
            },
        )
        .await
        .expect("seed foreign node");

        let r = apply_retractions(
            &store,
            &[event("10.1/x", RetractionKind::Retracted)],
            Snapshot::committed(2).unwrap(),
            1,
            &artifact(),
        )
        .await
        .expect("run Ok");

        assert_eq!(r.notice_collisions.len(), 1);
        assert_eq!(r.notice_collisions[0].doi, "10.1/x");
        assert_eq!(r.notice_collisions[0].node_id, notice_id.to_string());
        assert_eq!(r.notice_collisions[0].found_kind, "file.Source");
        assert_eq!(r.veracity_writes, 0, "DOI skipped entirely");
        assert_eq!(r.notices_minted, 0);
        assert_eq!(r.edges_minted, 0);
        // The foreign node is UNTOUCHED (same kind, content, open at band 1).
        let foreign = Storage::get_node(&store, &scope, &notice_id)
            .await
            .expect("foreign");
        assert_eq!(foreign.core.kind, "file.Source");
        assert_eq!(foreign.core.content.as_deref(), Some("fn main() {}"));
        assert_eq!(
            foreign.version.version_start,
            Snapshot::committed(1).unwrap()
        );
        // The paper never flipped.
        assert_eq!(head_paper(&store).await.core.veracity, None);
    }

    /// M6: a garbage date (`99/99/9999`) is range-rejected to `None`, so it can
    /// never win "latest" — a real dated event beats it.
    #[test]
    fn garbage_date_loses_to_real_date() {
        assert_eq!(
            parse_event_date(&ev_full(
                "d",
                RetractionKind::Reinstated,
                RetractionSource::RetractionWatch,
                Some("99/99/9999"),
            )),
            None,
            "out-of-range M/D/Y is rejected"
        );
        let garbage = ev_full(
            "d",
            RetractionKind::Reinstated,
            RetractionSource::RetractionWatch,
            Some("99/99/9999"),
        );
        let real = ev_full(
            "d",
            RetractionKind::Retracted,
            RetractionSource::OpenAlex,
            Some("2025-06-01"),
        );
        assert_eq!(
            select_winner(&[&garbage, &real]).kind,
            RetractionKind::Retracted
        );
        assert_eq!(
            select_winner(&[&real, &garbage]).kind,
            RetractionKind::Retracted
        );
    }

    /// M7: a DOI bound to TWO roots where ONE is already fully idempotent and the
    /// OTHER needs a write. The idempotent root reports the DOI ONCE in
    /// `skipped_idempotent`, the other root writes forward — per-paper-root truth
    /// (a DOI can be both skipped for one root and written for another).
    #[tokio::test]
    async fn mixed_binding_one_root_idempotent_other_writes() {
        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        publish_fixture(&store, Snapshot::committed(1).unwrap()).await;
        let art = artifact();
        let scope = Scope::Artifact(art.clone());
        let p1 = NodeIdBuilder::new(&art).segment("one.pdf").build();
        let p2 = NodeIdBuilder::new(&art).segment("two.pdf").build();
        for id in [&p1, &p2] {
            Storage::apply(
                &store,
                ChangeSet {
                    position: crate::testing::first_gitless_position(),
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![Node {
                        core: NodeCore {
                            id: id.clone(),
                            scope: scope.clone(),
                            kind: SmolStr::from("doc.Doc"),
                            name: SmolStr::from("A Paper"),
                            locator: None,
                            content: None,
                            veracity: None,
                            embedding_rejected: false,
                            external_calls: Vec::new(),
                            split_label: None,
                            structural_only: false,
                        },
                        axes: hylla_model::AxisWindows::open(
                            crate::testing::first_gitless_position(),
                        )
                        .unwrap(),
                        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
                        enrichment: None,
                    }],
                    edges: Vec::new(),
                },
            )
            .await
            .expect("seed");
        }
        Storage::upsert_artifact(
            &store,
            &art,
            &ArtifactMeta {
                display_name: "A Paper".to_string(),
                latest_version: Snapshot::committed(1).unwrap(),
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("meta");
        // Bind ONLY p1 first, retract → p1 flips + retracts edge, meta → 2.
        Storage::record_doi_binding(&store, "10.1/dup", &scope, &p1)
            .await
            .expect("bind p1");
        apply_retractions(
            &store,
            &[event("10.1/dup", RetractionKind::Retracted)],
            derive_band(&store, &art).await,
            1,
            &art,
        )
        .await
        .expect("retract p1");
        // Now bind p2 (fresh, veracity None) to the same DOI.
        Storage::record_doi_binding(&store, "10.1/dup", &scope, &p2)
            .await
            .expect("bind p2");

        let r = apply_retractions(
            &store,
            &[event("10.1/dup", RetractionKind::Retracted)],
            derive_band(&store, &art).await,
            2,
            &art,
        )
        .await
        .expect("mixed run");

        // DOI reported ONCE (p1 idempotent) AND p2 wrote.
        assert_eq!(r.skipped_idempotent, vec!["10.1/dup".to_string()]);
        assert_eq!(r.veracity_writes, 1, "p2 flipped");
        assert_eq!(r.edges_minted, 1, "p2's retracts edge");
        assert_eq!(r.notices_minted, 0, "notice reused");
        assert_eq!(
            Storage::get_node(&store, &scope, &p2)
                .await
                .expect("p2")
                .core
                .veracity,
            Some(0.0)
        );
        assert_eq!(
            Storage::get_node(&store, &scope, &p1)
                .await
                .expect("p1")
                .core
                .veracity,
            Some(0.0),
            "p1 unchanged (was already retracted)"
        );
    }
}
