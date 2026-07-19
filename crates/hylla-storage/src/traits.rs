//! The `Storage` port — the single trait the embedded backend adapter
//! (`hylla-storage-libsql`) implements. It stays a trait, not a concrete type,
//! so the SPEC-planned storage seam remains a real dependency-inversion port.
//!
//! Per `docs/RUST_REWRITE_EVALUATION.md` storage-model CHANGE item, this
//! collapses the Go MVP's five uncoordinated write methods into one atomic
//! [`Storage::apply`], and replaces its silent `first:100`-shaped reads with
//! cursor-drained streams (`nodes`/`edges`) as the default plus an explicit,
//! `NonZeroU32`-limited, `truncated`-reporting paged form
//! (`nodes_page`/`edges_page`) for callers that want bounded results (SPEC
//! §1.1.22 NO SILENT CAPS). `#[async_trait]` is required to keep this trait
//! object-safe with `async fn`s — every consumer (`GraphCheck::run(&self,
//! store: &dyn Storage, ...)`, the FE API, the MCP tool handlers) needs
//! `&dyn Storage`, not a generic parameter.

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU32;

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, Cursor, DriftFinding, Edge, EdgeQuery, HashHex, Node,
    NodeId, NodeQuery, Page, ReleaseStamp, Scope, SearchHit, SearchQuery, Snapshot,
};
use serde::{Deserialize, Serialize};

use crate::error::StorageError;

/// Metadata about an artifact tracked by storage, separate from the graph
/// content itself.
///
/// This lives in `hylla-storage` rather than `hylla-model` because it is a
/// storage-bookkeeping concept (what does the adapter know about this
/// artifact key), not a pure graph domain shape shared by every crate —
/// `hylla-model` stays IO/storage-concept-free per its own module doc.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactMeta {
    /// Human-readable label for the artifact (e.g. a repo's display name).
    pub display_name: String,
    /// The highest version this artifact has been ingested at.
    pub latest_version: hylla_model::Snapshot,
}

/// One persisted snapshot↔version mapping row (SPEC §3.1.2.2, F4 ruling).
///
/// Links a committed [`Snapshot`] to the release identity it corresponds to,
/// so a later time-travel deps-context query (§3.1.2 named consumer) can turn
/// a release-version or git-hash range into snapshot bounds. Written write-once
/// at ingest (V6) and `hylla_gdd_commit` (V3); read back by the MCP range
/// resolver (V4). This unit lands the surface + contract lock only.
///
/// Storage stays snapshot/int-domain (F12): the release `value` inside
/// [`ReleaseStamp`] is carried opaquely — the storage layer never interprets
/// it, only its paired [`hylla_model::VersionScheme`] (persisted as the
/// `scheme` TEXT column, DL-25) so V4 orders per-scheme. Every release-side
/// field is `Option`: an artifact with no release notion (§3.1.2.1) records a
/// `version: None` row (⇒ both `version` and `scheme` columns `NULL`), and a
/// non-git ingest records `git_hash: None`. Pairing `scheme` INSIDE the stamp
/// makes a value-without-scheme row unrepresentable at the type boundary (DL-25
/// Q2) — the NULL-pairing invariant holds by construction, not at runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotVersion {
    /// The committed snapshot this mapping is keyed at (packed `i64`).
    pub snapshot: Snapshot,
    /// The release identity + its [`hylla_model::VersionScheme`], or `None`
    /// when the artifact has no release notion (§3.1.2.1) — both the `version`
    /// and `scheme` columns store `NULL`, never coerced to `0`/`""`.
    pub version: Option<ReleaseStamp>,
    /// The display/prerelease label carried alongside the packed release
    /// value (never itself packed), or `None`.
    pub label: Option<String>,
    /// The source commit hash provenance for this snapshot, or `None` for a
    /// non-git ingest.
    pub git_hash: Option<String>,
}

/// One append-only external-fact provenance row (SPEC §14.4, weighted-graph
/// ruling): the durable, DOI-keyed evidence a node's `veracity` is derived
/// FROM — never the veracity number itself.
///
/// Veracity poisoning defense (SPEC.md:2496-2497): `veracity` is only ever set
/// from an external, source-attributed fact (a Retraction-Watch / Crossref /
/// OpenAlex record), so the provenance MUST outlive and ground the score. This
/// row is that ground truth: which `doi`, what the source asserted
/// (`fact_kind`), where it came from (`source`), the raw response
/// (`payload_json`, opaque to storage), and WHEN it was retrieved
/// (`retrieved_at`). Storage stays domain-neutral — it never interprets
/// `fact_kind`/`payload_json`; the retraction vocabulary + veracity mapping
/// live in the ingest/concept layer (Wt2c1/Wt2c2). Append-only: a later fetch
/// of the same DOI records a NEW row (history of what was seen when), never an
/// overwrite — so `list_external_facts` can replay the full evidence trail.
///
/// This is NOT a graph row: it never goes through [`Storage::apply`]/`ChangeSet`
/// (which is the ONLY write unit for `nodes`/`edges`). It lives in its own
/// side-store, exactly like the non-versioned activation side-table, so a fact
/// fetch never mints a graph snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExternalFact {
    /// The DOI the fact is keyed to (the join key `doi_bindings` maps to a
    /// [`NodeId`]). Stored verbatim; storage does no DOI normalization.
    pub doi: String,
    /// What the source asserted, as an OPAQUE token (e.g. `"retracted"` /
    /// `"concern"` / `"reinstated"`). Storage never interprets it — the
    /// retraction vocabulary is the ingest layer's (Wt2c1) concern.
    pub fact_kind: String,
    /// Provenance of the assertion (e.g. `"retraction-watch"` / `"crossref"` /
    /// `"openalex"`), so a later audit can attribute the veracity signal.
    pub source: String,
    /// The raw source payload as a JSON string, carried OPAQUELY (storage never
    /// parses it) — the lossless evidence the ingest layer re-reads.
    pub payload_json: String,
    /// Caller-supplied retrieval instant (epoch millis) — WHEN this evidence was
    /// observed, the append-only history axis. Storage never generates it (no
    /// hidden clock), so the provenance timestamp is always the fetcher's.
    pub retrieved_at: i64,
}

/// One DOI↔[`NodeId`] binding row (SPEC §14.4): links a retraction-source DOI
/// to the graph node it identifies (a paper root ingested with `--doi`, OQ5),
/// so Wt2c2 can match an incoming [`ExternalFact`] to the node whose `veracity`
/// it grounds.
///
/// Written at `--doi` doc ingest, read back by the veracity-matching pass. The
/// binding carries the node's [`Scope`] alongside its id because the id alone,
/// while globally unique, is reconstructed through `scope_kind` columns on the
/// storage side — keeping the round-trip symmetric with every other stored node
/// reference. A DOI MAY bind more than one node (idempotent per `(doi, scope,
/// node)`); re-binding the same pair is a no-op, never a conflict, so a paper
/// re-ingested at the same DOI never fails loud on a benign repeat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoiBinding {
    /// The DOI this node is bound to (verbatim; storage does no normalization).
    pub doi: String,
    /// The scope the bound node lives in (an artifact paper root, or corpus).
    pub scope: Scope,
    /// The bound node's id.
    pub node_id: NodeId,
}

/// One row of the NON-VERSIONED activation side-table (SPEC §14.4 layer 3,
/// §1.1.27 weight separation): a node's cumulative usage signal — the THIRD
/// distinct weight axis, kept apart from `veracity` (durable external fact,
/// versioned via `apply()`) and `confidence` (provenance trust, on the edge).
///
/// Activation is the ONLY weight that is NOT time-travelled: it answers "how
/// often / how recently was this node ACTUALLY served to an agent", a live
/// usage statistic that would be meaningless to snapshot. It therefore lives
/// in its own side-table, UPSERTed IN PLACE (no history rows, no window
/// closing), and NEVER flows through [`Storage::apply`]/`ChangeSet` (the sole
/// `nodes`/`edges` write unit) — a reinforce must mint no graph snapshot and
/// must not perturb a temporal read (the §14.4 acceptance: an `as_of` read is
/// byte-identical before/after any activation write). Storage persists only
/// the two raw counters; the decay + rerank-blend SEMANTICS are owned by
/// `hylla-search` (`activation::decayed`), never here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activation {
    /// Total reinforcements (serves) — the monotonically-growing UCB visit
    /// count. Each `record_activation` occurrence of the id bumps it by one;
    /// never negative (a corrupt negative row fails LOUD on read).
    pub usage_count: u64,
    /// The most recent [`Snapshot`] the node was reinforced at (the recency
    /// axis the decay fn measures distance FROM). The UPSERT takes the `MAX`,
    /// so a late reinforce carrying an older snapshot never rewinds recency.
    pub last_used_snapshot: Snapshot,
}

/// What KIND of write an [`Storage::apply_cas`] call performs — selects the CAS
/// gate anchor + veracity-graft semantics for the ONE shared entrypoint (no
/// fourth write primitive: `apply` + `apply_cas` + `promote_working` stay THE
/// write entrypoints, SPEC storage ruling).
///
/// Two writers share `apply_cas` but need OPPOSITE handling of two things:
/// - VERACITY GRAFT. `Structural` (the GDD graph-leg re-ingest) carries NO
///   external-fact weight, so [`Storage::apply_cas`] grafts the open row's
///   `veracity` forward — a structural batch built from a stale read never
///   NULLs a durable weight (lost update). `VeracityWrite` IS the veracity
///   authority (§14.4 retraction pipeline), so the caller's supplied `veracity`
///   is KEPT for EVERY id named in its `anchors` map — a multi-paper batch
///   preserves every authoritative root's caller veracity, not just the gated
///   one (DL-43 MAJOR-3). An unnamed node in the batch grafts forward like a
///   `Structural` node.
/// - GATE ANCHOR. `Structural` anchors ONE node (`expect.node_id`) on BOTH
///   `version_start` (`expect.expected_version_start`) AND its own
///   `expected_region_hash` (a byte-addressable code node always has a locator).
///   `VeracityWrite` targets paper roots (`locator = None`, docload.rs) with NO
///   `region_hash`, and gates a PER-NODE anchor MAP (DL-46.1): every entry
///   `{node_id → VeracityAnchor{expected_version_start, expected_content_hash}}`
///   — the gated root AND every authoritative sibling — is checked IN THE SAME
///   transaction. An anchored node that drifted its `version_start`, drifted its
///   content, or has NO open row (evicted / never ingested) is a LOUD
///   [`crate::StorageError::CasDrift`]. This closes both the stale-sibling
///   clobber and the evicted-node resurrection a single-node gate let through
///   (DL-46.1). The content hash is the paper root's
///   [`hylla_model::content_fingerprint`] (its region-hash analog): gating on
///   `version_start` ALONE let a same-snapshot in-place re-apply mutate content
///   and slip a stale CAS through (DL-43 MAJOR-1).
///
/// `VeracityWrite` MUST ADVANCE (DL-46.3): each anchored node's batch row must
/// carry a `version_start` strictly greater than that node's
/// `expected_version_start` — a same-`version_start` in-place veracity CAS is a
/// LOUD reject, so two competing same-version writers collide on the version
/// anchor instead of one silently clobbering the other. Retry idempotency is a
/// caller read-check-skip: a writer that finds its target already at the
/// intended veracity re-reads and skips, it does not re-issue a same-version
/// write.
///
/// `VeracityWrite` also does NOT inherit the GDD working-band exemption: a
/// veracity write targets a COMMITTED paper root, so a working-band snapshot in
/// its batch is a caller bug that `reconcile` would destroy — [`Storage::apply_cas`]
/// fail-loud rejects it (DL-43 MAJOR-2), unlike the legitimate working-band
/// `Structural` GDD edit.
///
/// CALLER OBLIGATION (G7): a `VeracityWrite` batch SHOULD carry only its
/// anchored (authoritative) roots — an UNNAMED structural node rides the
/// graft-forward path (its open-row `veracity` is carried, mirroring plain
/// `apply`), so bundling unrelated structural work into a veracity batch is a
/// silent-no-op for that node's caller-supplied weight, not a write. The same
/// obligation extends to EDGES (H6): a `VeracityWrite` batch SHOULD carry NO
/// `edges` — edge rows have no anchor and no graft, so `write_batch`'s ON CONFLICT
/// upserts them IN PLACE (overwriting `confidence`/`veracity`/window) with no
/// CAS protection, exactly the unguarded structural side-write the node obligation
/// forbids. Whether the wire layer ENFORCES anchored-only, edge-free batches or
/// merely ASSERTS the obligation is routed to `Wt2c2a-wire` (noted, not built
/// here). The unguarded edge `veracity` this upsert would carry is INERT today:
/// no live writer sets `Edge::veracity` (it stays `None`, apply.rs:922-924), so
/// the edge-veracity graft this clause anticipates becomes a real concern only at
/// EG1 (eval-gated TrustRank) — the `Wt2c2a-wire` routing stands until then.
///
/// NOT `Default`/`Copy`: `Structural` carries a `HashHex` anchor (the GDD caller
/// always has the pre-edit `region_hash`) and `VeracityWrite` a `BTreeMap`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CasIntent {
    /// GDD structural re-ingest: graft the open row's `veracity` forward; gate
    /// `expect.node_id` on `expect.expected_version_start` + this
    /// `expected_region_hash` (the pre-edit region anchor the file leg resolved
    /// against).
    Structural {
        /// The `region_hash` the gated node's open-row locator must still carry —
        /// a concurrent in-place edit to THIS node changes it (§6.7.6.1). Moved
        /// INTO the variant (DL-46.2) so it is UNREPRESENTABLE for the veracity
        /// path that has no region to anchor.
        expected_region_hash: HashHex,
    },
    /// External-fact veracity write (§14.4): KEEP the caller's `veracity` for
    /// every id in `anchors`; gate each anchored node on `version_start` +
    /// `content_hash` in one transaction (paper roots are locator-less, so no
    /// region anchor exists).
    VeracityWrite {
        /// Per-node CAS anchors (DL-46.1): the gated root AND every authoritative
        /// sibling a multi-paper retraction batch writes, each mapped to the
        /// `version_start` + `content_fingerprint` its currently-open row MUST
        /// still carry. `Storage::apply_cas` checks EVERY entry in-txn; any
        /// drifted/absent anchored node is a LOUD `CasDrift`. MUST contain
        /// `expect.node_id` (the gated root). Every key's caller `veracity` is
        /// KEPT (authoritative); an unnamed batch node grafts forward.
        anchors: BTreeMap<NodeId, VeracityAnchor>,
    },
}

/// One node's compare-and-set anchor pair for a [`CasIntent::VeracityWrite`]
/// (DL-46.1): the `version_start` + `content_fingerprint` an authoritative
/// paper root's currently-open row MUST still match for the veracity batch to
/// land. Both are needed — `version_start` closes ABA/forward-advance, the
/// content hash catches a same-`version_start` in-place re-apply (DL-43 MAJOR-1)
/// a locator-less root has no `region_hash` to guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeracityAnchor {
    /// The `version_start` this node's open row must still carry (monotonic
    /// lineage, §3.1.2). The batch's row for this node must ADVANCE strictly
    /// PAST it (DL-46.3), so competing same-version writers collide here.
    pub expected_version_start: Snapshot,
    /// The [`hylla_model::content_fingerprint`] this node's open row must still
    /// carry — the second anchor (DL-44) that catches an in-place content
    /// mutation at an unchanged `version_start`.
    pub expected_content_hash: HashHex,
}

/// The graph-leg compare-and-set expectation for one GDD edit (SPEC
/// §6.7.6.2).
///
/// A GDD file edit lands file-first; the graph leg then re-ingests the edited
/// node in a SEPARATE short transaction ([`Storage::apply_cas`]). Between the
/// `node_id → locator` resolve and that graph write, another writer could
/// have mutated the same node. This expectation is the compare-and-set
/// predicate that closes that window: the write proceeds ONLY if the node's
/// currently-open row still matches BOTH fields — otherwise the drift is a
/// LOUD [`crate::StorageError::CasDrift`], never a silent no-op that orphans
/// the already-landed file edit from its graph projection.
///
/// - `expected_version_start` — the node's monotonic snapshot lineage
///   (§3.1.2, forward-only §3.1.13). This is what closes ABA: content
///   A→B→A returns `region_hash` to its original value, but every STRUCTURAL
///   mutation bumps `version_start`, so a stale expectation can never match a
///   round-tripped row. (Enrichment submits write in place at the SAME
///   `version_start` and are invisible to this gate — which is why
///   [`Storage::apply_cas`] grafts the open row's enrichment inside its own
///   transaction instead of trusting the batch's.) Consulted ONLY under
///   [`CasIntent::Structural`]; a [`CasIntent::VeracityWrite`] carries the gated
///   root's `version_start` PER-NODE inside its `anchors` map instead.
/// - The content anchor lives in the [`CasIntent`] (DL-46.2):
///   `Structural{expected_region_hash}` for a byte-addressable code node,
///   `VeracityWrite{anchors}` for the locator-less paper-root path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CasExpectation {
    /// Identity of the node the CAS gates. Under `VeracityWrite` this is the
    /// gated root and MUST also appear as a key in the intent's `anchors` map.
    pub node_id: NodeId,
    /// The `version_start` the gated node's open row must still carry — the
    /// `Structural` version anchor. Ignored under `VeracityWrite` (per-node
    /// version lives in `anchors`).
    pub expected_version_start: Snapshot,
    /// What KIND of CAS write this is ([`CasIntent`]) — selects the gate anchor
    /// (`region_hash` vs per-node `content_hash` map) and whether the open row's
    /// `veracity` is grafted forward or the caller's is kept. `Structural` = the
    /// GDD CAS; `VeracityWrite` = the §14.4 external-fact path.
    pub intent: CasIntent,
}

/// One in-progress GDD working-band edit to apply via
/// [`Storage::advance_working`] (F5 substrate, DL-5 ruling).
///
/// The edit's SESSION IDENTITY is inferred from the target's open-row state,
/// not carried here: whether this is a session's first edit (committed open
/// row) or an in-place advance (working open row) is decided by the adapter
/// from `expected_snapshot`, so a caller cannot desync a session flag from the
/// actual row band.
// `Eq` not derived: embeds `Node`, now `PartialEq`-only (its `NodeCore`
// carries `veracity: Option<f32>`).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkingAdvance {
    /// The NEW state of the edited node. Its identity (`core.id` + `core.scope`)
    /// selects the open row to advance; its `core` fields (name/kind/locator/
    /// content) become the row's new content. `version` is IGNORED — the new
    /// working snapshot is DERIVED (see [`Storage::advance_working`]), never
    /// trusted from the caller, so a wrong band/seq is unspoofable.
    pub node: Node,
    /// The snapshot the currently-open row MUST still carry for the CAS to
    /// pass: `committed(N)` on a session's FIRST edit, `working(N, seq)` on
    /// every subsequent in-place advance.
    pub expected_snapshot: Snapshot,
    /// The `region_hash` the open row's locator MUST still anchor — the
    /// per-node content OCC gate (§6.7.6.1); a concurrent edit to this node
    /// changes it.
    pub expected_region_hash: HashHex,
}

/// A window-CLOSE leg of a GDD working-band fold (DL-11) — a mid-session
/// deletion. Unlike [`WorkingAdvance`] it mints NO successor row: the target's
/// single open row is closed at `working(N, next seq)` so the node is INVISIBLE
/// at HEAD yet still resolvable at a prior committed `as_of` (its committed
/// history stays intact — the deletion lives entirely in the working band until
/// `hylla_gdd_commit` re-stamps it).
///
/// Carries only the identity + CAS expectation (no new `Node`): a delete has no
/// new content to write, so requiring a well-formed successor node would be
/// dead weight and would force the caller to fabricate one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingClose {
    /// The scope selecting the open row to close (with `id`).
    pub scope: Scope,
    /// Identity of the node whose open row is closed.
    pub id: NodeId,
    /// The snapshot the currently-open row MUST still carry for the CAS to
    /// pass — `committed(N)` when closing a committed row, `working(N, seq)`
    /// when closing an already-working row (DL-11 close-of-committed and
    /// close-of-working both legal).
    pub expected_snapshot: Snapshot,
    /// The `region_hash` the open row's locator MUST still anchor — the
    /// per-node content OCC gate (§6.7.6.1); a concurrent edit changes it.
    pub expected_region_hash: HashHex,
}

/// An OPEN leg of a GDD working-band fold — inserts the FIRST working row for a
/// node identity that currently has NO open row (a mid-session file CREATE, or a
/// `move` DESTINATION), at the caller-derived `working(N, seq)`.
///
/// Unlike [`WorkingAdvance`]/[`WorkingClose`] (which CAS a node's EXISTING open
/// row) an open asserts the ABSENCE of one: an existing open row for the
/// identity is a typed [`crate::error::WorkingAdvanceConflict::AlreadyOpen`]
/// reject, never a silent second-open that would break the one-open-row-per-
/// identity invariant. It carries NO `expected_snapshot`/`region_hash` CAS —
/// there is no prior row to anchor against; the open-row-absence check IS the
/// anti-clobber gate.
///
/// The opened snapshot is TAKEN VERBATIM from `node.version.version_start`
/// (never DERIVED as an advance's is): a create/move-dest has no prior row to
/// bump from, so the caller derives it via `next_working` — which consults the
/// identity's CLOSED history to land STRICTLY ABOVE a prior create→delete
/// (V2b-F1) and is already range-validated by [`Snapshot::working`]. It is a
/// working-band snapshot by that construction (a create is an uncommitted
/// mid-session mint; a committed mint is `apply`/`promote_working`'s job).
// `Eq` not derived: embeds `Node` (see `WorkingAdvance`).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkingOpen {
    /// The NEW node to insert. Its identity (`core.id` + `core.scope`) selects
    /// the must-be-ABSENT open row; its `core` fields become the new row's
    /// content; its `version.version_start` is the working snapshot it opens at
    /// (honored verbatim, `version_end` MUST be `None` — an open row).
    pub node: Node,
}

/// One entry in an [`Storage::advance_working_set`] fold — the op discriminant
/// (DL-9/DL-11) distinguishing an in-band ADVANCE (edit), a window CLOSE
/// (mid-session delete), and an OPEN (mid-session create / move destination).
/// An enum, never a bool/flag, so each leg carries exactly its own inputs
/// ([`WorkingAdvance`]/[`WorkingOpen`] a full node, [`WorkingClose`] only an
/// identity + CAS) and a mixed fold is expressed by construction.
///
/// `large_enum_variant` is allowed deliberately: `Advance`/`Open` (a full
/// `Node`) are the HOT fold entries; boxing them to shrink `Close`'s padding
/// would add a heap allocation per edit on the common path to save bytes only on
/// the rarer delete — the wrong trade for an edit-loop primitive.
#[allow(clippy::large_enum_variant)]
// `Eq` not derived: `Advance`/`Open` embed `Node` (see `WorkingAdvance`).
#[derive(Debug, Clone, PartialEq)]
pub enum WorkingSetOp {
    /// Advance the node's working state in place / open its first working row
    /// off an EXISTING open row (existing [`Storage::advance_working`]
    /// semantics).
    Advance(WorkingAdvance),
    /// Close the node's open window at `working(N, next seq)` with NO successor
    /// row (a mid-session deletion, DL-11).
    Close(WorkingClose),
    /// Open the FIRST working row for a node identity that has NO open row (a
    /// mid-session create / move destination, DL-9) — see [`WorkingOpen`].
    Open(WorkingOpen),
}

impl WorkingSetOp {
    /// The scope selecting this op's target open row — shared by all legs so
    /// the fold's dedup/CAS key is uniform across advances, closes, and opens.
    #[must_use]
    pub fn scope(&self) -> &Scope {
        match self {
            Self::Advance(a) => &a.node.core.scope,
            Self::Close(c) => &c.scope,
            Self::Open(o) => &o.node.core.scope,
        }
    }

    /// Identity of this op's target node.
    #[must_use]
    pub fn id(&self) -> &NodeId {
        match self {
            Self::Advance(a) => &a.node.core.id,
            Self::Close(c) => &c.id,
            Self::Open(o) => &o.node.core.id,
        }
    }

    /// The snapshot the open row must still carry for this op's CAS to pass.
    /// For an [`WorkingSetOp::Open`] there is NO prior row to CAS — this returns
    /// the snapshot the fresh row OPENS at (`node.version.version_start`); the
    /// open leg's gate is open-row ABSENCE, not this value, and the CAS callers
    /// (advance/close) never route an open through it.
    #[must_use]
    pub fn expected_snapshot(&self) -> Snapshot {
        match self {
            Self::Advance(a) => a.expected_snapshot,
            Self::Close(c) => c.expected_snapshot,
            Self::Open(o) => o.node.version.version_start,
        }
    }

    /// The `region_hash` the open row's locator must still anchor. For an
    /// [`WorkingSetOp::Open`] there is no prior row to anchor — this returns the
    /// fresh node's OWN locator `region_hash` (whole-file create/move-dest nodes
    /// are always located); the open leg never runs a region CAS, so this is
    /// never consulted as a gate for an open.
    #[must_use]
    pub fn expected_region_hash(&self) -> &HashHex {
        match self {
            Self::Advance(a) => &a.expected_region_hash,
            Self::Close(c) => &c.expected_region_hash,
            Self::Open(o) => {
                &o.node
                    .core
                    .locator
                    .as_ref()
                    .expect("a WorkingSetOp::Open node is a located whole-file create/move-dest")
                    .region_hash
            }
        }
    }

    /// `true` for a [`WorkingSetOp::Close`] — the write leg mints no successor
    /// row and the report is flagged `closed`.
    #[must_use]
    pub fn is_close(&self) -> bool {
        matches!(self, Self::Close(_))
    }

    /// `true` for a [`WorkingSetOp::Open`] — the write leg INSERTs a fresh open
    /// row and asserts open-row absence rather than running a CAS.
    #[must_use]
    pub fn is_open(&self) -> bool {
        matches!(self, Self::Open(_))
    }
}

/// Outcome of one op in a [`Storage::advance_working`]/[`advance_working_set`]
/// fold.
///
/// [`advance_working_set`]: Storage::advance_working_set
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkingAdvanceReport {
    /// For an advance: the working snapshot the row now carries
    /// (`working(N,1)` first edit, `working(N, seq+1)` in place). For a
    /// CLOSE: the `working(N, next seq)` the window was closed AT (the row no
    /// longer exists at HEAD).
    pub new_snapshot: Snapshot,
    /// `true` only when an ADVANCE opened the session's FIRST edit (a committed
    /// row closed + ONE working row inserted); `false` for an in-place advance
    /// AND for every close (a close never inserts a row).
    pub first_edit: bool,
    /// Version windows this op closed: `1` on a first-edit advance (the
    /// committed row) or a close (DL-11), `0` for an in-place advance (the
    /// band-wide "no per-edit history rows" invariant, DL-5(c)).
    pub windows_closed: u64,
    /// `true` when this op was a [`WorkingSetOp::Close`] — the node's open
    /// window was closed with NO successor row (mid-session delete, DL-11).
    /// Distinguishes a close (`first_edit=false, windows_closed=1`) from a
    /// first-edit advance (`first_edit=true, windows_closed=1`) explicitly,
    /// never by inference on the other two fields.
    pub closed: bool,
}

/// Request to promote a finished GDD session's working band to a committed
/// snapshot (F6/F7 ruling) — the THIRD write entrypoint alongside
/// [`Storage::apply`]/[`Storage::apply_cas`], NOT a general write unit
/// (`ChangeSet` stays the only general one). A commit collapses the ephemeral
/// working band `N` into durable committed band `N+1` in ONE atomic step.
///
/// The band `N` is the session's working band (every in-progress edit rows at
/// `working(N, seq)`); the promotion re-stamps its OPEN working rows to
/// `committed(N+1)` and drops its CLOSED working residue — see
/// [`Storage::promote_working`] for the exact row semantics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromoteWorking {
    /// The artifact+branch whose working band is being committed. Selects the
    /// `scope_kind='artifact'` rows the promotion touches (GDD edits are always
    /// artifact-scoped code).
    pub artifact: ArtifactRef,
    /// The working band `N` being promoted. Its OPEN working rows
    /// (`version_start ∈ (N*SCALE, (N+1)*SCALE)`, `version_end IS NULL`)
    /// re-stamp to `committed(N+1)`; its CLOSED working rows (session residue)
    /// are DELETED. Fail-loud on a band whose `committed(N+1)` overflows.
    pub band: i64,
    /// The release identity + its [`hylla_model::VersionScheme`] recorded in
    /// the write-once `snapshot_versions` mapping at `committed(N+1)`, or `None`
    /// for an artifact with no release notion (§3.1.2.1). Storage stays
    /// int-domain (F12) — the release `value` is carried opaquely, only its
    /// paired scheme is persisted for per-scheme ordering (DL-25).
    pub version: Option<ReleaseStamp>,
    /// The display/prerelease label carried alongside the packed release value
    /// (never itself packed), or `None`.
    pub label: Option<String>,
    /// The source commit hash provenance for the promoted snapshot, or `None`
    /// for a non-git commit.
    pub git_hash: Option<String>,
}

/// Outcome of a [`Storage::promote_working`] commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromoteReport {
    /// The committed snapshot the band promoted to (`committed(N+1)`) — the key
    /// the `snapshot_versions` mapping was recorded at.
    pub committed_snapshot: Snapshot,
    /// Count of OPEN working rows re-stamped from the working band to
    /// `committed(N+1)` (the edits/creates that become the new committed state).
    pub rows_promoted: u64,
    /// Count of CLOSED working residue rows DELETED (mid-session
    /// create-then-delete / edit-then-delete states that never commit — SPEC:
    /// "uncommitted GDD-only states do not persist"). A closed COMMITTED-band
    /// row (a pre-session committed row closed by a first-edit or a delete)
    /// is NOT residue and is never counted here — it stays as durable history.
    pub residue_deleted: u64,
}

/// Outcome of a [`Storage::reconcile_working_band`] pre-ingest sweep (V7).
///
/// Working-band rows (`version_start`/`version_end` OFF a committed `SCALE`
/// boundary) are the on-disk residue of a GDD edit session that crashed or was
/// abandoned before `hylla_gdd_commit`/abandon ran. An ingest must never let
/// those partials survive into the new committed graph, so the sweep RESTORES
/// committed HEAD (re-opens any committed row a first-edit closed into the
/// working band) and DELETES every working row — reporting the EXACT counts so
/// nothing is silently discarded (SPEC §1.1.22 NO SILENT CAPS): the caller sees
/// precisely what stranded state was cleaned.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReconcileReport {
    /// Working rows DELETED — open working edits AND closed mid-session residue
    /// (create-then-delete / edit-then-delete states that never committed).
    pub working_rows_removed: u64,
    /// Committed rows whose working-band close was UNDONE (`version_end`
    /// re-opened to `NULL`): the first-edit-closed originals restored to
    /// committed HEAD, so the abandoned session leaves no gap where its
    /// pre-edit node used to be.
    pub committed_rows_reopened: u64,
    /// Working BANDS found strictly AHEAD of the artifact's recorded committed
    /// head band — the band-ahead crash residual (an `apply`/`upsert_artifact`
    /// non-atomicity signature: content wrote a band the artifact head never
    /// advanced to). Reported DISTINCTLY (never folded into the removal count)
    /// so this fail-loud signal survives the clean; ascending, deduped.
    pub bands_ahead: Vec<i64>,
}

impl ReconcileReport {
    /// The empty sweep — nothing stranded. The DEFAULT-trait return for a
    /// working-band-less adapter: it has no working rows BY CONSTRUCTION, so an
    /// empty report is truthful, not a swallowed capability.
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    /// `true` when the sweep found and cleaned nothing (no working rows, no
    /// re-opens, no band-ahead residue) — the steady-state expectation for an
    /// ingest that follows a clean commit/abandon.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.working_rows_removed == 0
            && self.committed_rows_reopened == 0
            && self.bands_ahead.is_empty()
    }
}

/// Cheap O(1) live-head marker for one scope — the poll target of the FE
/// live-growth seam (F1).
///
/// Computed by a single `COUNT`/`MAX` aggregate over the OPEN (HEAD) window
/// (`version_end IS NULL`), NEVER a cursor-drain of `nodes`/`edges`: a poll
/// marker must stay O(1) so the FE can hit it frequently and refetch the
/// expensive `graph_view` only when this value moves. Because it reads the
/// db itself (not a process-lifetime in-memory `ingest_status` signal), it
/// picks up writes from ANY writer sharing the db — an MCP/CLI ingest or a
/// GDD promotion running in a separate process.
///
/// All three fields together form a GROWTH token, NOT a general change token: a
/// forward ingest raises `max_snapshot` and (usually) the counts; an eviction
/// drops a count while leaving `max_snapshot`; an edges-only relationship write
/// moves `edge_count`/`max_snapshot` without touching `node_count`; a GDD
/// promotion bumps `max_snapshot`. What it CANNOT see is an enrichment-in-place
/// update: `hylla_submit_summary` writes a summary via `apply`'s
/// `ON CONFLICT ... DO UPDATE` at the SAME `version_start`, mutating a node's
/// CONTENT while its open-row identity, count, and `version_start` all stay put
/// — so two polls can return an identical `GraphHead` while node bodies changed
/// underneath. Identical `GraphHead` therefore ⇒ no GROWTH (no new nodes/edges,
/// no forward snapshot), NEVER ⇒ "nothing changed". The FE MUST NOT poll this to
/// detect enrichment landing; a later enrichment-aware signal (or a deliberate
/// forward-snapshot bump) covers that seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GraphHead {
    /// Open (HEAD) node count in scope.
    pub node_count: u64,
    /// Open (HEAD) edge count in scope.
    pub edge_count: u64,
    /// Greatest open-window `version_start` across open nodes AND edges in
    /// scope (Snapshot domain — the Track V packed `i64`), or `0` for an
    /// empty scope. Advances on any forward ingest / GDD promotion.
    pub max_snapshot: i64,
}

/// The storage port: schema lifecycle, artifact bookkeeping, the sole atomic
/// write primitive, cursor-drained + paged reads, dependency drift, and the
/// search/vector capability surface.
///
/// `Send + Sync` because adapters are shared across the async runtime's
/// worker threads (held behind an `Arc<dyn Storage>` by every consumer).
#[async_trait]
pub trait Storage: Send + Sync {
    /// Idempotently creates/migrates whatever schema this adapter needs
    /// (tables, FTS5 virtual tables, vector indexes). Safe to call on an
    /// already-initialized store.
    async fn ensure_schema(&self) -> Result<(), StorageError>;

    /// Inserts or updates the [`ArtifactMeta`] row for `r`.
    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError>;

    /// Reads the [`ArtifactMeta`] for `r`.
    ///
    /// # Errors
    /// Returns [`StorageError::ArtifactNotFound`] if no row exists — never a
    /// zero-value `ArtifactMeta`, matching the identity-triple round-trip
    /// contract this rebuild locks in.
    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError>;

    /// Deletes the artifact's bookkeeping row (not its graph content — that
    /// is evicted via `ChangeSet::evict_file_paths` through `apply`).
    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError>;

    /// Lists every tracked artifact with its metadata in one call, so a
    /// caller (e.g. the FE artifact picker) never needs a
    /// list-then-N-lookups round trip.
    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError>;

    /// Atomically raises `r`'s [`ArtifactMeta::latest_version`] to the greater
    /// band of `candidate` vs the current head, PRESERVING `display_name`, and
    /// returns the resulting meta (AF7(i)).
    ///
    /// This is the lost-update-free replacement for the
    /// `get_artifact`-check-then-`upsert_artifact` idiom a retraction/ingest
    /// band-advance otherwise races on: two concurrent structural writers both
    /// read the same `latest_version`, both decide to write forward, and the
    /// LOWER of the two lands LAST — silently REGRESSING the recorded head. Folding
    /// read+decision+write into ONE adapter call lets the backend make it atomic
    /// so the head is monotonic under concurrency.
    ///
    /// Semantics (band-, not raw-value-, compared, mirroring the caller's
    /// `snapshot.band() > meta.latest_version.band()` guard so a working-band
    /// candidate never advances a committed head): a missing artifact row is
    /// SEEDED with `r.artifact_id` as `display_name` at `candidate` (the caller's
    /// forward intent — a retraction may run before any structural ingest); an
    /// existing row keeps its `display_name` and takes `max(existing, candidate)`
    /// band.
    ///
    /// A working-band `candidate` (`>= SCALE`, off a committed boundary) is a
    /// caller bug on EVERY impl — a head advance records committed identity only —
    /// and is rejected LOUD with [`StorageError::ArtifactAdvanceWorkingBand`], zero
    /// writes, so the backends can never diverge on it (F-D1 M1).
    ///
    /// # Errors
    /// - [`StorageError::ArtifactAdvanceWorkingBand`] on a working-band candidate.
    /// - [`StorageError::ArtifactAdvanceUnsupported`] from this DEFAULT (F-D1 M2).
    /// - [`StorageError::Backend`] on a backend failure (overriding adapters).
    ///
    /// DEFAULT = a fail-loud [`StorageError::ArtifactAdvanceUnsupported`]. The old
    /// default INLINED a NON-ATOMIC `get`-check-`upsert` — which any inheriting
    /// wrapper (the hylla-mcp `StorageAdapter`/`CommittedOnlyReads`) silently
    /// shipped as a lost-update race under concurrency, the exact bug this op
    /// exists to close. Deleting the body forces every adapter to provide a REAL
    /// atomic monotonic advance (the embedded libsql adapter's single-statement
    /// band-aware upsert, the in-process port double's one-lock op, or an explicit
    /// forward to an inner store) rather than inherit a broken default. Mirrors the
    /// [`Storage::record_external_facts`] fail-loud-default precedent.
    async fn advance_artifact_latest_version(
        &self,
        r: &ArtifactRef,
        candidate: Snapshot,
    ) -> Result<ArtifactMeta, StorageError> {
        // Bind both args so the fail-loud default is a real signature match, not a
        // lint-suppressed stub; an unsupported adapter never advances a head.
        let _ = (r, candidate);
        Err(StorageError::ArtifactAdvanceUnsupported)
    }

    /// Records the write-once snapshot↔version mapping row for `r` (SPEC
    /// §3.1.2.2, F4 ruling). Written at ingest (V6) and `hylla_gdd_commit`
    /// (V3).
    ///
    /// The mapping is WRITE-ONCE per `(artifact_id, branch, snapshot)`:
    /// re-recording the same key is a caller bug (double-ingest / double-commit
    /// at one snapshot) and fails LOUD with
    /// [`StorageError::SnapshotVersionConflict`], zero writes — never a silent
    /// overwrite, since a wrong version/hash silently replacing the durable
    /// mapping would poison the time-travel deps-context query §3.1.2 names as
    /// its consumer.
    async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), StorageError>;

    /// Reads every [`SnapshotVersion`] mapping row for `r`, ascending by
    /// snapshot (the natural time order the V4 range resolver walks). Empty
    /// `Vec` when the artifact has no mapping rows (e.g. only non-git ingests
    /// under the F11 no-record posture) — never an error.
    async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, StorageError>;

    /// Appends external-fact provenance rows (SPEC §14.4) — the DOI-keyed
    /// evidence `veracity` is derived FROM (poisoning defense
    /// SPEC.md:2496-2497), NOT the score itself.
    ///
    /// Append-only: every call adds rows, so a re-fetch of the same DOI records
    /// a fresh observation rather than overwriting — the full evidence history
    /// stays replayable via [`Storage::list_external_facts`]. This is a
    /// side-store write, NOT a graph write: it never touches `nodes`/`edges` and
    /// never goes through [`Storage::apply`]/`ChangeSet`, so recording a fact
    /// mints no graph snapshot.
    ///
    /// # Errors
    /// - [`StorageError::ExternalFactsUnsupported`] from this DEFAULT — an
    ///   adapter that does not back the external-fact side-store inherits a
    ///   fail-loud reject (never a silent drop that would lose the evidence a
    ///   veracity score must ground on); the embedded libsql adapter OVERRIDES
    ///   this with the real append. Mirrors the [`Storage::promote_working`]
    ///   default precedent.
    /// - [`StorageError::Backend`] on a backend failure.
    async fn record_external_facts(&self, facts: &[ExternalFact]) -> Result<(), StorageError> {
        // Bind the arg so the fail-loud default is a real signature match, not a
        // lint-suppressed stub; an unsupported adapter never stores evidence.
        let _ = facts;
        Err(StorageError::ExternalFactsUnsupported)
    }

    /// Reads every [`ExternalFact`] recorded for `doi`, cursor-drained by the
    /// adapter internally — every matching row, ascending by `retrieved_at`
    /// (the append/observation order the veracity-matching pass replays), with
    /// NO implicit page cap (SPEC §1.1.22 NO SILENT CAPS). Insertion order
    /// breaks `retrieved_at` ties so a same-instant batch stays stable.
    ///
    /// # Errors
    /// - [`StorageError::ExternalFactsUnsupported`] from this DEFAULT — an
    ///   adapter with no side-store cannot answer; returning an empty `Vec`
    ///   would be a silent no-op falsely asserting "no evidence exists", so the
    ///   read fails LOUD (unlike [`Storage::reconcile_working_band`], whose
    ///   empty default IS the truthful answer for a store with no working band).
    /// - [`StorageError::Backend`] on a backend failure.
    async fn list_external_facts(&self, doi: &str) -> Result<Vec<ExternalFact>, StorageError> {
        let _ = doi;
        Err(StorageError::ExternalFactsUnsupported)
    }

    /// Records a DOI↔node binding (SPEC §14.4) — written at `--doi` doc ingest
    /// (OQ5), consumed by the Wt2c2 veracity match. Idempotent per `(doi,
    /// scope, node)`: re-binding the same pair is a no-op, never a conflict, so
    /// a paper re-ingested at the same DOI never fails on a benign repeat. A
    /// side-store write, never a graph write.
    ///
    /// # Errors
    /// - [`StorageError::ExternalFactsUnsupported`] from this DEFAULT — an
    ///   adapter that does not back the binding side-store inherits a fail-loud
    ///   reject; the embedded libsql adapter OVERRIDES this with the real write.
    /// - [`StorageError::Backend`] on a backend failure.
    async fn record_doi_binding(
        &self,
        doi: &str,
        scope: &Scope,
        node_id: &NodeId,
    ) -> Result<(), StorageError> {
        let _ = (doi, scope, node_id);
        Err(StorageError::ExternalFactsUnsupported)
    }

    /// Reads every [`DoiBinding`] recorded for `doi`, cursor-drained (every
    /// matching row, NO implicit cap — SPEC §1.1.22). A DOI may bind multiple
    /// nodes; each is returned once (idempotent-dedup by the write side).
    ///
    /// # Errors
    /// - [`StorageError::ExternalFactsUnsupported`] from this DEFAULT — an
    ///   adapter with no side-store cannot answer; an empty `Vec` would be a
    ///   silent "no binding exists" lie, so the read fails LOUD.
    /// - [`StorageError::Backend`] on a backend failure, or a corrupt stored
    ///   `scope_kind`/`node_id` column (wrapped opaquely).
    async fn doi_bindings(&self, doi: &str) -> Result<Vec<DoiBinding>, StorageError> {
        let _ = doi;
        Err(StorageError::ExternalFactsUnsupported)
    }

    /// Reinforces each node in `ids` at `snapshot` — the NON-VERSIONED usage
    /// write (SPEC §14.4 layer 3, §1.1.27). Per id an in-place UPSERT:
    /// `usage_count += 1`, `last_used_snapshot = max(existing, snapshot)`. NO
    /// version window opens/closes and NO history row is minted — activation
    /// is a live statistic, not time-travelled state — so this NEVER goes
    /// through [`Storage::apply`]/`ChangeSet` and NEVER perturbs a temporal
    /// read (the §14.4 acceptance). A repeated id within one call counts once
    /// per occurrence; an empty `ids` slice is a no-op success.
    ///
    /// Called by `hylla-search`'s MCP search leg on the ids ACTUALLY SERVED to
    /// an agent (OQ8) — usage = co-retrieval the agent received, so ranking
    /// self-reinforcement stays honest (a hit elided by a budget was not
    /// served, so is not reinforced).
    ///
    /// # Errors
    /// - [`StorageError::ActivationUnsupported`] from this DEFAULT — an adapter
    ///   with no activation side-table inherits a fail-loud reject rather than
    ///   a silent drop that would lose the usage signal; the embedded libsql
    ///   adapter OVERRIDES this with the real UPSERT. Mirrors the
    ///   [`Storage::record_external_facts`] default precedent.
    /// - [`StorageError::Backend`] on a backend failure.
    async fn record_activation(
        &self,
        ids: &[NodeId],
        snapshot: Snapshot,
    ) -> Result<(), StorageError> {
        // Bind args so the fail-loud default is a real signature match, not a
        // lint-suppressed stub; an unsupported adapter never reinforces usage.
        let _ = (ids, snapshot);
        Err(StorageError::ActivationUnsupported)
    }

    /// Batch-reads the current [`Activation`] for each id in `ids`, keyed by
    /// [`NodeId`]. Entries are present ONLY for ids that have a recorded row —
    /// an unrecorded id is ABSENT from the map, never fabricated as a zero
    /// row (a "never served" node and a hypothetical "served then fully
    /// decayed" node are distinct, and the blend must tell them apart).
    /// Order-independent; EVERY id in `ids` is read with NO implicit cap (SPEC
    /// §1.1.22) — the adapter drains all matches (batching internally as needed
    /// to stay under any statement limit), never silently truncating the slice.
    ///
    /// # Errors
    /// - [`StorageError::ActivationUnsupported`] from this DEFAULT — an adapter
    ///   with no side-table cannot answer; an empty map would be a silent "no
    ///   node was ever used" lie, so the read fails LOUD (same posture as
    ///   [`Storage::list_external_facts`]).
    /// - [`StorageError::Backend`] on a backend failure, or a corrupt (negative)
    ///   stored `usage_count`.
    async fn activations(
        &self,
        ids: &[NodeId],
    ) -> Result<HashMap<NodeId, Activation>, StorageError> {
        let _ = ids;
        Err(StorageError::ActivationUnsupported)
    }

    /// The SOLE write primitive: applies `cs` atomically — every node/edge
    /// upsert and every file eviction in the batch lands, or none of it
    /// does. Adapters validate the whole batch (see
    /// `ChangeSet::validate`/`StorageError::Validation`) before issuing any
    /// write.
    ///
    /// A batch carrying TWO+ rows for ONE node/edge identity is a deterministic
    /// caller bug (DL-63 ruling 1): the ordered in-place upsert would clobber and
    /// its `[open, closed]` shape slips the eviction re-add filter (dangling open
    /// incident edge, PROBE-D). Rejected LOUD as
    /// [`StorageError::DuplicateBatchIdentity`] with ZERO writes — never a benign
    /// last-wins collapse — so per-identity outcome is well-defined (one row per
    /// identity), on BOTH backends.
    ///
    /// Eviction ruling (AF7(a)/(e)/WG1): each `evict_file_paths` entry closes
    /// the still-open NODE windows under that `file_path` AND the incident EDGE
    /// windows anchored to those retired nodes. This REDUCES dangling edges but
    /// does NOT guarantee their absence — endpoint existence at HEAD is
    /// READ-SIDE-DEFENDED (B3/B4d filter dangling edges at query time), never
    /// write-side-guaranteed (a batch may still add an edge to a never-present
    /// endpoint). Closes are PER-ROW, forward-only-guarded, with a PER-IDENTITY
    /// close version (DL-63 ruling 2): an identity the batch RE-OPENS (carries an
    /// OPEN window) is closed by its own upsert at the identity's new
    /// `version_start`; an identity the batch RE-STATES with a PRE-CLOSED window
    /// `[c2,c3)` has its prior open window closed HERE at that restatement's OWN
    /// `version_start` (c2) — ADJACENT (`[c1,c2)+[c2,c3)`), never the batch MAX
    /// (c5) that would overlap `[c1,c5)` with the upserted `[c2,c3)`; every other
    /// retired identity closes at the batch MAX. An eviction/restatement version
    /// not strictly forward of an open row is a LOUD reject, never a corrupt
    /// backward window.
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError>;

    /// The compare-and-set variant of [`Storage::apply`] (SPEC §6.7.6.2),
    /// serving TWO writers selected by [`CasExpectation::intent`]:
    ///
    /// - [`CasIntent::Structural`] — the GDD graph-leg re-ingest. Applies `cs`
    ///   atomically ONLY if `expect.node_id`'s currently-open row still matches
    ///   `expect.expected_version_start` AND the intent's `expected_region_hash`.
    ///   The open row's `veracity` is GRAFTED forward (a structural batch carries
    ///   no external-fact weight, so a stale-read batch never NULLs a durable
    ///   value). Working-band snapshots in `cs` are EXEMPT (the legitimate GDD
    ///   edit path).
    /// - [`CasIntent::VeracityWrite`] — the §14.4 external-fact path. Gates a
    ///   PER-NODE anchor map (DL-46.1): EVERY entry `{id → {version_start,
    ///   content_hash}}` — the gated root AND every authoritative sibling — must
    ///   match its open row IN THE SAME transaction; any drifted OR absent
    ///   (evicted/never-ingested) anchored node fails LOUD. The caller's
    ///   `veracity` is KEPT for every anchored id (a multi-paper batch preserves
    ///   all named roots, MAJOR-3); an unnamed batch node grafts forward. Each
    ///   anchored node's batch row MUST ADVANCE its `version_start` strictly past
    ///   the anchor (DL-46.3) — a same-version in-place veracity CAS is a reject.
    ///   A working-band snapshot in `cs` is REJECTED (a committed paper-root
    ///   write, MAJOR-2). Retry idempotency is a caller read-check-skip, never a
    ///   re-issued same-version write.
    ///
    /// KNOWN WINDOWS (AF7 (f)/(g), trait-doc'd this unit per DL-60 fork 5 — NOT
    /// closed here, no live caller hits them): a `Structural` CAS gates the SINGLE
    /// `expect.node_id` on `version_start` + `region_hash`, so it is blind to
    /// (f) a SAME-`version_start` locator drift that keeps `region_hash` but
    /// changes `file_hash`/offset (the `content_fingerprint` second anchor is wired
    /// to `VeracityWrite` only, DL-46.2), and (g) writes every OTHER node in `cs`
    /// UNGATED — a re-ingest intersection batch grafts veracity/enrichment forward
    /// but overwrites a concurrently-applied committed sibling's STRUCTURAL fields
    /// with the batch's stale read. Both await a per-batch-node Structural anchor
    /// map (the `VeracityWrite` shape) or a documented single-anchor contract.
    ///
    /// The gate and the batch write run in ONE `BEGIN IMMEDIATE` transaction so
    /// no concurrent commit can slip between check and write (single-writer
    /// TOCTOU closure, §6.7.6.2). Any drift fails LOUD with
    /// [`StorageError::CasDrift`] and writes nothing — never a silent no-op that
    /// would orphan an already-landed file edit. Adapters retry a bounded number
    /// of times on transient lock contention, each on a fresh transaction.
    ///
    /// `cs` must contain the node identified by `expect.node_id`.
    ///
    /// Enrichment channel: `hylla_submit_summary` writes enrichment IN PLACE at
    /// an unchanged `version_start`, invisible to the gate. Adapters therefore
    /// re-read each batch node's currently-open enrichment inside the SAME
    /// transaction and carry it into the write, so a concurrent summary submit is
    /// never silently reverted by a stale-read batch.
    ///
    /// # Errors
    /// - [`StorageError::CasDrift`] — an anchored node has no open row, drifted
    ///   its `version_start`/`region_hash`/`content_hash`, has multiple open rows
    ///   (corrupt lineage), a `VeracityWrite` batch row failed to ADVANCE past
    ///   its anchor (DL-46.3), or `cs` omits `expect.node_id`.
    /// - [`StorageError::WorkingBandApply`] — a `VeracityWrite` batch minted a
    ///   node/edge at a GDD working-band snapshot (MAJOR-2).
    /// - Every error [`Storage::apply`] can raise (validation, scope, forward-
    ///   only, backend).
    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError>;

    /// Advances a GDD working-band edit for one node IN PLACE (F5 substrate,
    /// DL-5 ruling) — the primitive that keeps an in-progress edit session
    /// from minting a new committed snapshot (or ANY history row) per
    /// keystroke.
    ///
    /// Session identity is INFERRED FROM ROW STATE (DL-5(a)), never a session
    /// handle:
    /// - open row COMMITTED (`version_start` on a band boundary) ⇒ FIRST edit:
    ///   the committed row is closed at `working(N,1)` and ONE new working row
    ///   is inserted at `working(N,1)` — the only history row an edit session
    ///   ever creates. Enrichment carries forward from the committed row.
    /// - open row already WORKING ⇒ IN-PLACE advance: the open working row is
    ///   `UPDATE`d to `working(N, seq+1)` with the new fields; NO new row and
    ///   enrichment untouched (the band-wide "no per-edit history rows"
    ///   invariant, DL-5(c)).
    ///
    /// CAS (BOTH fields, never string-matched): the write proceeds ONLY if the
    /// open row still carries `expected_snapshot` AND its locator still anchors
    /// `expected_region_hash`. A stale snapshot or a drifted `region_hash` is a
    /// LOUD [`StorageError::WorkingAdvance`] carrying a typed
    /// [`crate::error::WorkingAdvanceConflict`] discriminant and ZERO writes —
    /// never the silent 0-row no-op an in-place `UPDATE ... WHERE
    /// version_start = ?` would otherwise become.
    ///
    /// The new working snapshot is DERIVED (`working(N,1)` on first edit,
    /// `working(N, seq+1)` in place), not taken from `req.node.version`: the
    /// caller cannot supply a wrong band/seq, and seq exhaustion
    /// (`seq == SCALE-1`) fails LOUD via `Snapshot::working`'s range guard
    /// rather than silently wrapping into the next committed band.
    ///
    /// # Errors
    /// - [`StorageError::WorkingAdvance`] on CAS drift (stale seq / region_hash
    ///   mismatch / no-or-multiple open rows / open row has no locator).
    /// - [`StorageError::WorkingAdvanceUnsupported`] from this DEFAULT — an
    ///   adapter that does not back the GDD working band inherits a fail-loud
    ///   reject; the embedded libsql adapter OVERRIDES this method with the
    ///   real primitive.
    /// - [`StorageError::Validation`] on invalid new node fields;
    ///   [`StorageError::Backend`] on a backend or seq-overflow failure.
    async fn advance_working(
        &self,
        _req: WorkingAdvance,
    ) -> Result<WorkingAdvanceReport, StorageError> {
        Err(StorageError::WorkingAdvanceUnsupported)
    }

    /// Advances a WHOLE SET of GDD working-band ops — one intersection fold
    /// (DL-9/DL-11) — in ONE atomic transaction. Each [`WorkingSetOp`] is
    /// either an ADVANCE (per-node semantics exactly [`Storage::advance_working`]
    /// — first edit closes committed + inserts one working row; in-place UPDATEs
    /// the open working row) or a CLOSE (a mid-session deletion: the open row's
    /// window is closed at `working(N, next seq)` with NO successor row, so the
    /// node is invisible at HEAD but still resolvable at a prior committed
    /// `as_of`, DL-11). A mixed fold of advances + closes commits together or
    /// not at all.
    ///
    /// Order of operations is VALIDATE-ALL-BEFORE-ANY-WRITE: every op's CAS
    /// (expected snapshot + `region_hash` + open-row state) and — for an
    /// advance — node-field validation are checked FIRST; only if the entire
    /// set passes does any row get written. Any single failure aborts with a
    /// typed error naming the offending node ([`StorageError::WorkingAdvance`]
    /// carrying a [`crate::error::WorkingAdvanceConflict`], or
    /// [`StorageError::Validation`]) and ZERO writes across the whole set —
    /// the all-or-nothing contract `apply` has, extended to the working band.
    ///
    /// The returned reports align 1:1 with `ops` (input order); a close's
    /// report carries `closed=true`, `first_edit=false`, `windows_closed=1`.
    ///
    /// # Errors
    /// - [`StorageError::WorkingAdvanceEmptySet`] if `ops` is empty (a
    ///   no-op fold is a caller bug, never a silent success).
    /// - [`StorageError::WorkingAdvance`] with
    ///   [`crate::error::WorkingAdvanceConflict::DuplicateNode`] if one node
    ///   identity appears twice in `ops` (ambiguous double-op).
    /// - [`StorageError::WorkingAdvance`]/[`StorageError::Validation`] for any
    ///   op's CAS drift or invalid fields — zero writes for the whole set.
    /// - [`StorageError::WorkingAdvanceUnsupported`] from this DEFAULT — the
    ///   embedded libsql adapter OVERRIDES this with the real batch primitive.
    async fn advance_working_set(
        &self,
        _ops: Vec<WorkingSetOp>,
    ) -> Result<Vec<WorkingAdvanceReport>, StorageError> {
        Err(StorageError::WorkingAdvanceUnsupported)
    }

    /// The highest WORKING sub-sequence any row of node `id` (OPEN **or**
    /// CLOSED, counting BOTH `version_start` AND `version_end`) already occupies
    /// within committed `band`, or `None` when the identity has no row touching
    /// `band`. READ-ONLY — no write path (V2b-F1).
    ///
    /// The whole-file GDD legs (create / move-dest / delete-then-recreate) mint
    /// their fresh working snapshot at `working(band, this + 1)`. Consulting the
    /// identity's CLOSED rows here — not just the single OPEN row `apply()`'s
    /// upsert guard sees — is what stops a legal create→edit→delete→create
    /// session from either (a) opening a NEW window that OVERLAPS a closed
    /// delete row at a shared working `as_of` (two rows resolvable at one
    /// snapshot), or (b) RESURRECTING a closed delete row when the recreate
    /// reuses a `version_start` a closed row already occupies via the
    /// `ON CONFLICT(...,version_start) DO UPDATE` upsert. Both are the V2b-F1
    /// overlapping-window bug.
    ///
    /// Counts `version_end` too: a mid-session delete/move CLOSES its row at
    /// `working(band, k)`, so seq `k` is consumed even though no row STARTS
    /// there — a recreate must land strictly above it.
    ///
    /// # Errors
    /// [`StorageError::WorkingAdvanceUnsupported`] from this DEFAULT — an
    /// adapter that does not back the GDD working band cannot answer; the
    /// embedded libsql adapter OVERRIDES this with the real read.
    async fn max_working_seq_in_band(
        &self,
        scope: &Scope,
        id: &NodeId,
        band: i64,
    ) -> Result<Option<i64>, StorageError> {
        // Bind the args so the fail-loud default is a real signature match, not
        // a lint-suppressed stub; an unsupported adapter never answers.
        let _ = (scope, id, band);
        Err(StorageError::WorkingAdvanceUnsupported)
    }

    /// Promotes a finished GDD session's working band `N` to committed band
    /// `N+1` in ONE atomic transaction (F6/F7 ruling) — the THIRD write
    /// entrypoint (alongside [`Storage::apply`]/[`Storage::apply_cas`];
    /// `ChangeSet` stays the only GENERAL write unit). This is what
    /// `hylla_gdd_commit` (V3b) drives when a git commit lands: the ephemeral
    /// working states become the next durable version, all-or-nothing.
    ///
    /// Three effects, atomic:
    /// - RE-STAMP every OPEN working row of band `N`
    ///   (`version_start ∈ (N*SCALE, (N+1)*SCALE)`, `version_end IS NULL`) to
    ///   `committed(N+1)` — the edits and session-created nodes become the new
    ///   committed HEAD. No new PK collision: band `N+1` is a fresh, never-yet-
    ///   written committed band.
    /// - DELETE the band's CLOSED working residue
    ///   (`version_start` in the band, `version_end IS NOT NULL`) — a
    ///   create-then-delete / edit-then-delete node that never reached commit
    ///   does NOT persist (SPEC). A CLOSED *committed*-band row
    ///   (`version_start = committed(N)`, closed by a first-edit or a
    ///   mid-session delete) is NOT residue and is kept as durable history, so
    ///   an `as_of committed(N)` read still resolves the pre-session node.
    /// - RECORD the write-once `snapshot_versions` mapping at `committed(N+1)`
    ///   (`version`/`label`/`git_hash`), the same fail-loud key
    ///   [`Storage::record_snapshot_version`] enforces.
    ///
    /// A SECOND promote of the same band is a typed
    /// [`StorageError::SnapshotVersionConflict`] with ZERO writes: after the
    /// first promote the band has no open working rows and no residue, but the
    /// mapping row already exists — the write-once mapping IS the double-commit
    /// guard (never a silent no-op that would re-open the retired band).
    ///
    /// Only the `nodes` table carries a working band, so only `nodes` rows are
    /// promoted; edges land committed via [`Storage::apply`] and have no working
    /// residue.
    ///
    /// # Errors
    /// - [`StorageError::SnapshotVersionConflict`] if band `N+1`'s mapping was
    ///   already recorded (double-commit) — zero writes.
    /// - [`StorageError::WorkingAdvanceUnsupported`] from this DEFAULT — an
    ///   adapter that does not back the GDD working band inherits a fail-loud
    ///   reject; the embedded libsql adapter OVERRIDES this with the real
    ///   atomic primitive.
    /// - [`StorageError::Backend`] on a backend or `committed(N+1)` band
    ///   overflow (fail-loud, never a silent wrap).
    async fn promote_working(&self, _req: PromoteWorking) -> Result<PromoteReport, StorageError> {
        Err(StorageError::WorkingAdvanceUnsupported)
    }

    /// Sweeps stranded GDD working-band rows for `r` BEFORE an ingest applies
    /// (V7 reconcile — the ratified recovery path for a crashed/abandoned edit
    /// session, F2 disk/graph divergence, and band-ahead crash residual). A
    /// partial working state can never survive an ingest, so this runs at the
    /// ingest entry, re-opens any committed row a first-edit closed into the
    /// working band, deletes every working row, and REPORTS the exact counts
    /// (see [`ReconcileReport`] — NO SILENT CAP).
    ///
    /// `head_band` is the artifact's currently-recorded committed head band
    /// (`0` on a first ingest, no artifact row yet) — used ONLY to flag rows
    /// stranded in a band AHEAD of it ([`ReconcileReport::bands_ahead`]).
    ///
    /// Idempotent: a second call with no interleaving edit sweeps nothing and
    /// returns [`ReconcileReport::empty`].
    ///
    /// DEFAULT = `Ok(ReconcileReport::empty())`: an adapter that does not back
    /// the GDD working band has no stranded working rows to sweep, so an empty
    /// report is the truthful answer (NOT the fail-loud `Unsupported` the
    /// working-band WRITE methods return — a read-that-finds-nothing is not a
    /// missing capability). The embedded libsql adapter OVERRIDES this with the
    /// real row surgery.
    async fn reconcile_working_band(
        &self,
        _r: &ArtifactRef,
        _head_band: i64,
    ) -> Result<ReconcileReport, StorageError> {
        Ok(ReconcileReport::empty())
    }

    /// Reads one node by id within `scope`.
    ///
    /// # Errors
    /// Returns [`StorageError::NodeNotFound`] if no row matches — never a
    /// default-constructed node.
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError>;

    /// Streams every node matching `q`, cursor-drained by the adapter
    /// internally — this is the DEFAULT read shape (SPEC §1.1.22 NO SILENT
    /// CAPS): a caller iterating this stream to completion sees every
    /// matching row, full stop, with no implicit page-size cap.
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>>;

    /// Reads one bounded page of nodes matching `q`.
    ///
    /// `limit` is the ONLY way fewer-than-all rows are returned, and the
    /// resulting [`Page::truncated`] flag says so explicitly — there is no
    /// implicit cap this method can apply beyond what the caller asked for.
    async fn nodes_page(
        &self,
        q: NodeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Node>, StorageError>;

    /// Streams every edge matching `q` — see [`Storage::nodes`] for the
    /// cursor-drained-by-default contract this mirrors.
    fn edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>>;

    /// Reads one bounded page of edges matching `q` — see
    /// [`Storage::nodes_page`] for the explicit-limit/`truncated` contract
    /// this mirrors.
    async fn edges_page(
        &self,
        q: EdgeQuery,
        limit: NonZeroU32,
        after: Option<Cursor>,
    ) -> Result<Page<Edge>, StorageError>;

    /// Reports dependency drift (out-of-date/vulnerable/yanked) for `r`'s
    /// current manifest/lockfile surface (SPEC §6.12 vuln cross-surface
    /// JOIN).
    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError>;

    /// Cheap O(1) [`GraphHead`] live-head marker for `scope` (or the whole
    /// store when `None`): open node/edge counts + max open `version_start`,
    /// computed by a single aggregate query, NOT by draining `nodes`/`edges`.
    /// Backs the FE live-growth poll (F1) — refetch this cheaply, refetch
    /// `graph_view` only when it moves, catching writes from ANY process
    /// sharing the db (which a process-lifetime `ingest_status` cannot).
    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError>;

    /// Runs `q` against the storage-backed search capability (keyword
    /// and/or vector, adapter-defined blend), returning one bounded page of
    /// hits with the same explicit-truncation contract as `nodes_page`.
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError>;

    /// Capability probe: `Some` if this adapter backs a dedicated vector
    /// index, `None` if it does not (callers must not assume every adapter
    /// supports vector search — this is how they check before relying on
    /// it, rather than getting a runtime "unsupported" error).
    fn vector(&self) -> Option<&dyn VectorIndex>;
}

/// The vector-search capability, exposed only by adapters that back one
/// (probed via [`Storage::vector`]).
///
/// Kept as its own trait rather than folded into `Storage::search` because
/// not every adapter backs a vector index (SPEC-open: "vector-index home"),
/// and a capability probe returning `Option<&dyn VectorIndex>` is how a
/// caller finds out without a runtime "unsupported" error path.
#[async_trait]
pub trait VectorIndex: Send + Sync {
    /// Returns the `k` nearest hits to `embedding`, optionally restricted to
    /// `scope`. `k` is `NonZeroU32` for the same no-silent-cap reason as
    /// every other bounded read in this crate — there is no default k.
    async fn top_k(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
    ) -> Result<Vec<SearchHit>, StorageError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trait-object-safety proof: if `Storage` were not object-safe (e.g. an
    /// async fn without `#[async_trait]`, or a method with a generic type
    /// parameter), this function signature would fail to compile.
    fn _assert_storage_is_object_safe(_storage: &dyn Storage) {}

    /// Same proof for the vector-index capability trait.
    fn _assert_vector_index_is_object_safe(_index: &dyn VectorIndex) {}

    /// `Arc<dyn Storage>` is the shape every real consumer (FE API, MCP tool
    /// handlers, `GraphCheck::run`) actually holds — proves `Send + Sync`
    /// held together with object-safety, not just object-safety alone.
    fn _assert_arc_dyn_storage_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<std::sync::Arc<dyn Storage>>();
    }

    /// A zero-behavior [`Storage`] double that implements ONLY the non-default
    /// methods (every one `unimplemented!()`) so the four external-fact methods
    /// fall through to their trait DEFAULT bodies. It exists solely to invoke
    /// those defaults — it is NOT a behavioral storage mock (it stores nothing
    /// and answers nothing), so it does not violate the "real libsql, no mocks"
    /// rule; the OVERRIDE is proven against real libsql in the adapter's
    /// contract suite.
    struct DefaultOnlyStore;

    #[async_trait]
    impl Storage for DefaultOnlyStore {
        async fn ensure_schema(&self) -> Result<(), StorageError> {
            unimplemented!()
        }
        async fn upsert_artifact(
            &self,
            _r: &ArtifactRef,
            _m: &ArtifactMeta,
        ) -> Result<(), StorageError> {
            unimplemented!()
        }
        async fn get_artifact(&self, _r: &ArtifactRef) -> Result<ArtifactMeta, StorageError> {
            unimplemented!()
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
        async fn apply(&self, _cs: ChangeSet) -> Result<ApplyReport, StorageError> {
            unimplemented!()
        }
        async fn apply_cas(
            &self,
            _cs: ChangeSet,
            _expect: CasExpectation,
        ) -> Result<ApplyReport, StorageError> {
            unimplemented!()
        }
        async fn get_node(&self, _scope: &Scope, _id: &NodeId) -> Result<Node, StorageError> {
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
        fn edges(&self, _q: EdgeQuery) -> BoxStream<'_, Result<Edge, StorageError>> {
            unimplemented!()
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
        async fn search(&self, _q: SearchQuery) -> Result<Page<SearchHit>, StorageError> {
            unimplemented!()
        }
        fn vector(&self) -> Option<&dyn VectorIndex> {
            unimplemented!()
        }
    }

    /// Every external-fact method's DEFAULT body fails LOUD with
    /// [`StorageError::ExternalFactsUnsupported`] — never a silent success
    /// (write legs) or a silent empty `Vec` (read legs, which would falsely
    /// assert "no evidence/binding exists"). Locks the promote_working-style
    /// fail-loud default for an adapter with no external-fact side-store.
    #[tokio::test]
    async fn external_fact_methods_default_to_unsupported() {
        let store = DefaultOnlyStore;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let node_id = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("p")
            .build();
        let fact = ExternalFact {
            doi: "10.1/a".into(),
            fact_kind: "retracted".into(),
            source: "retraction-watch".into(),
            payload_json: "{}".into(),
            retrieved_at: 1,
        };

        assert!(matches!(
            store.record_external_facts(&[fact]).await,
            Err(StorageError::ExternalFactsUnsupported)
        ));
        assert!(matches!(
            store.list_external_facts("10.1/a").await,
            Err(StorageError::ExternalFactsUnsupported)
        ));
        assert!(matches!(
            store
                .record_doi_binding("10.1/a", &Scope::Corpus, &node_id)
                .await,
            Err(StorageError::ExternalFactsUnsupported)
        ));
        assert!(matches!(
            store.doi_bindings("10.1/a").await,
            Err(StorageError::ExternalFactsUnsupported)
        ));
    }

    /// F-D1 M2: `advance_artifact_latest_version`'s DEFAULT fails LOUD with
    /// [`StorageError::ArtifactAdvanceUnsupported`] — the old default INLINED a
    /// NON-atomic `get`-check-`upsert` any inheriting wrapper silently shipped as
    /// a lost-update race. FAILS on the pre-fix trait (which returned an `Ok`
    /// meta from the racy default) — proves the body was deleted, forcing every
    /// adapter/wrapper to provide a real atomic advance or an explicit forward.
    #[tokio::test]
    async fn advance_artifact_latest_version_defaults_to_unsupported() {
        use hylla_model::Snapshot;
        let store = DefaultOnlyStore;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        assert!(matches!(
            store
                .advance_artifact_latest_version(&artifact, Snapshot::committed(1).unwrap())
                .await,
            Err(StorageError::ArtifactAdvanceUnsupported)
        ));
    }

    /// Both activation methods' DEFAULT bodies fail LOUD with
    /// [`StorageError::ActivationUnsupported`] — never a silent success (write
    /// leg) or a silent empty map (read leg, which would falsely assert "no
    /// node was ever used"). Locks the fail-loud default for an adapter with no
    /// activation side-table.
    #[tokio::test]
    async fn activation_methods_default_to_unsupported() {
        use hylla_model::Snapshot;

        let store = DefaultOnlyStore;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let node_id = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("p")
            .build();

        assert!(matches!(
            store
                .record_activation(std::slice::from_ref(&node_id), Snapshot::new(1))
                .await,
            Err(StorageError::ActivationUnsupported)
        ));
        assert!(matches!(
            store.activations(std::slice::from_ref(&node_id)).await,
            Err(StorageError::ActivationUnsupported)
        ));
    }

    #[test]
    fn artifact_meta_serde_round_trips() {
        use hylla_model::Snapshot;
        use pretty_assertions::assert_eq;

        let m = ArtifactMeta {
            display_name: "foo".to_string(),
            latest_version: Snapshot::new(3),
        };
        let json = serde_json::to_string(&m).unwrap();
        let back: ArtifactMeta = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);
    }

    #[test]
    fn snapshot_version_serde_round_trips_incl_null_version() {
        use hylla_model::Snapshot;
        use pretty_assertions::assert_eq;

        // A version-NULL row (§3.1.2.1) must round-trip its `None`s as JSON
        // `null`, never coercing to Some(0)/"".
        let rec = SnapshotVersion {
            snapshot: Snapshot::committed(3).unwrap(),
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
        };
        let json = serde_json::to_string(&rec).unwrap();
        let back: SnapshotVersion = serde_json::from_str(&json).unwrap();
        assert_eq!(back, rec);
    }

    #[test]
    fn snapshot_version_serde_round_trips_scheme_bearing_stamp() {
        use hylla_model::{ReleaseStamp, Snapshot};
        use pretty_assertions::assert_eq;

        // A scheme-bearing row (DL-25): the paired ReleaseStamp must survive the
        // JSON round-trip so scheme never decouples from its value.
        for stamp in [
            ReleaseStamp::semver_bitpack(42),
            ReleaseStamp::git_ordinal(3),
        ] {
            let rec = SnapshotVersion {
                snapshot: Snapshot::committed(2).unwrap(),
                version: Some(stamp),
                label: Some("v1.2.3".into()),
                git_hash: Some("deadbeef".into()),
            };
            let json = serde_json::to_string(&rec).unwrap();
            let back: SnapshotVersion = serde_json::from_str(&json).unwrap();
            assert_eq!(back, rec);
        }
    }
}
