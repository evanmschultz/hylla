//! The `Storage` port — the single trait the embedded backend adapter
//! (`hylla-storage-sqlite`) implements. It stays a trait, not a concrete type,
//! so the planned storage seam remains a real dependency-inversion port.
//!
//! This collapses the Go MVP's five uncoordinated write methods into one atomic
//! [`Storage::apply`], and replaces its silent `first:100`-shaped reads with
//! cursor-drained streams (`nodes`/`edges`) as the default plus an explicit,
//! `NonZeroU32`-limited, `truncated`-reporting paged form
//! (`nodes_page`/`edges_page`) for callers that want bounded results (NO
//! SILENT CAPS). `#[async_trait]` is required to keep this trait
//! object-safe with `async fn`s — every consumer (`GraphCheck::run(&self,
//! store: &dyn Storage, ...)`, the FE API, the MCP tool handlers) needs
//! `&dyn Storage`, not a generic parameter.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::num::NonZeroU32;
use std::str::FromStr;
use std::sync::Arc;

use async_trait::async_trait;
use futures::stream::BoxStream;
use hylla_model::{
    ApplyReport, ArtifactRef, ChangeSet, ChangeSetError, ConfidenceTier, Cursor, DriftFinding,
    Edge, EdgeFamily, EdgeQuery, EmbeddingFacet, Enrichment, HashHex, Node, NodeError, NodeId,
    NodeQuery, Page, ReleaseStamp, Scope, SearchHit, SearchQuery, Snapshot, VectorSearchMode,
};
use serde::{Deserialize, Serialize};

use crate::error::{IngestDigestError, StorageError};

/// Compact stored card facts for pinned board ordering, without discussion payloads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkCardFacts {
    /// Stable card identity.
    pub id: NodeId,
    /// Caller-facing key.
    pub key: String,
    /// Explicit board column.
    pub column: Option<String>,
    /// Run-card column, only when a step edge supplies its meaning.
    pub step_column: Option<String>,
    /// Whether the card is archived.
    pub archived: bool,
    /// Whether the card is pinned.
    pub pinned: bool,
    /// Current row's opening snapshot.
    pub current_start: Snapshot,
    /// Earliest committed version of this identity through the pin.
    pub first_start: Snapshot,
    /// Latest current card or thread row's opening snapshot.
    pub thread_latest: Snapshot,
}

/// What a column's order needs of one of its cards and nothing more, so a board
/// page that shows a few cards of a column pays little for the rest of it.
///
/// Order puts pinned cards first, then cards active since the column's order row
/// was written, then the rest in that row's order. So each card costs its own row
/// and its thread's latest activity: an exact place cannot be read for less.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkCardOrder {
    /// Stable card identity.
    pub id: NodeId,
    /// Explicit board column.
    pub column: Option<String>,
    /// Run-card column, only when a step edge supplies its meaning.
    pub step_column: Option<String>,
    /// Whether the card is archived. A column's read holds no archived card, so
    /// it is `false` there; an archived card takes no place in a column's order.
    pub archived: bool,
    /// Whether the card is pinned.
    pub pinned: bool,
    /// The latest of the card's own open version and its thread's open rows: the
    /// same snapshot as [`WorkCardFacts::thread_latest`], which order compares
    /// with the column's order row.
    pub active: Snapshot,
}

impl From<&WorkCardFacts> for WorkCardOrder {
    fn from(facts: &WorkCardFacts) -> Self {
        Self {
            id: facts.id.clone(),
            column: facts.column.clone(),
            step_column: facts.step_column.clone(),
            archived: facts.archived,
            pinned: facts.pinned,
            active: facts.first_start.max(facts.thread_latest),
        }
    }
}

/// Where one card sits, and nothing else of it: what a board search's filters
/// and counts read of every card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkCardPlace {
    /// Stable card identity.
    pub id: NodeId,
    /// Caller-facing key.
    pub key: String,
    /// Explicit board column.
    pub column: Option<String>,
    /// Run-card column, only when a step edge supplies its meaning.
    pub step_column: Option<String>,
    /// Whether the card is archived.
    pub archived: bool,
    /// The card's title, from the same row its place is read from; `None` for
    /// a card with none, such as a run's card.
    pub title: Option<String>,
}

/// One thread entry the keyword index found, and the card it is on
/// ([`Storage::work_entry_hits`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkEntryHit {
    /// The entry: a comment, question, answer or outcome.
    pub id: NodeId,
    /// The card it is on at the pin, by its `on` edge, or an answer's through
    /// its question's.
    pub card: NodeId,
}

/// What one walk of the ranked entry hits found
/// ([`Storage::work_entry_hits`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkEntryWalk {
    /// The hits kept, best match first: each is on an offered card. A hit
    /// that no open edge ties to a card is on none, and is never kept.
    pub hits: Vec<WorkEntryHit>,
    /// How many hits the walk read after those it was told to skip, kept or
    /// not. The next walk skips these too.
    pub walked: u64,
    /// Whether the walk looked past the last hit of the ranking and found no
    /// more. `false` when it stopped because it held enough, even if the hit
    /// it stopped on was the last, and always `false` for a walk that wants
    /// none: a caller loops on what it still lacks, never on this alone.
    pub ended: bool,
}

/// One word the keyword index holds on one row, and where in the row
/// ([`Storage::keyword_terms_at`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KeywordTerm {
    /// The row that holds it.
    pub id: NodeId,
    /// The word, as the index folds it.
    pub term: String,
    /// In the row's key column; otherwise in its text column.
    pub in_key: bool,
}

/// The cards one compact facts read covers, so its cost follows those cards and
/// a bad row anywhere else neither costs it nor fails it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkCardSelection {
    /// The cards with these ids; an id with no card at the pin is left out.
    Ids(Vec<NodeId>),
    /// The cards whose id starts with this text.
    IdsStarting(String),
    /// The open cards each of these columns holds. A row that holds no such
    /// column as text is in none of them, and an archived card has no place in
    /// a column's order, so neither is read.
    Columns(Vec<String>),
}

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
    /// The label of the size-cut split the latest ingest used, when it split
    /// any file as plain text; `None` when every file was
    /// parsed or built by a declared file rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_label: Option<hylla_model::SplitLabel>,
    /// `true` when the latest ingest was a declared structural-only ingest:
    /// the graph it published holds no content embeddings and
    /// no summaries, so vector search cannot reach its nodes by meaning. Each
    /// node carries the same label on
    /// [`hylla_model::NodeCore::structural_only`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub structural_only: bool,
}

/// One persisted snapshot↔version mapping row (F4 ruling).
///
/// Links a committed [`Snapshot`] to the release identity it corresponds to,
/// so a later time-travel deps-context query (its named consumer) can turn
/// a release-version or git-hash range into snapshot bounds. Written write-once
/// at ingest (V6) and `hylla_gdd_commit` (V3); read back by the MCP range
/// resolver (V4). This unit lands the surface + contract lock only.
///
/// Storage stays snapshot/int-domain (F12): the release `value` inside
/// [`ReleaseStamp`] is carried opaquely — the storage layer never interprets
/// it, only its paired [`hylla_model::VersionScheme`] (persisted as the
/// `scheme` TEXT column) so V4 orders per-scheme. Every release-side
/// field is `Option`: an artifact with no release notion records a
/// `version: None` row (⇒ both `version` and `scheme` columns `NULL`), and a
/// non-git ingest records `git_hash: None`. Pairing `scheme` INSIDE the stamp
/// makes a value-without-scheme row unrepresentable at the type boundary
/// (Q2) — the NULL-pairing invariant holds by construction, not at runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotVersion {
    /// The committed snapshot this mapping is keyed at (packed `i64`).
    pub snapshot: Snapshot,
    /// The release identity + its [`hylla_model::VersionScheme`], or `None`
    /// when the artifact has no release notion — both the `version`
    /// and `scheme` columns store `NULL`, never coerced to `0`/`""`.
    pub version: Option<ReleaseStamp>,
    /// The display/prerelease label carried alongside the packed release
    /// value (never itself packed), or `None`.
    pub label: Option<String>,
    /// The source commit hash provenance for this snapshot, or `None` for a
    /// non-git ingest.
    pub git_hash: Option<String>,
}

/// When one snapshot was made. Node, edge and embedding rows
/// carry no time of their own; each dates itself through the snapshot at
/// either end of its window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotTime {
    /// The snapshot (packed `i64`).
    pub snapshot: Snapshot,
    /// When it was made, RFC 3339 UTC with milliseconds
    /// (`2026-10-09T23:12:40.503Z`), the one form every Hylla database stores.
    pub created_at: String,
    /// `true` for a snapshot made before snapshot times were kept: then
    /// `created_at` is when the store first saw it, so the snapshot was made
    /// at or before that instant, never after.
    pub backfilled: bool,
}

/// The table a versioned row lives in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionedRowKind {
    /// A `nodes` version row.
    Node,
    /// An `edges` version row.
    Edge,
    /// A `node_embeddings` version row: one facet's vector over one window.
    Embedding,
}

/// One version row, found by its uuid, with its window dated through the
/// snapshot at each end.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowWindowTimes {
    /// Which table the row lives in.
    pub kind: VersionedRowKind,
    /// The scope the row belongs to.
    pub scope: Scope,
    /// The row's own uuid: one per version row.
    pub uuid: String,
    /// When the window opened.
    pub start: SnapshotTime,
    /// When the window closed; `None` while it is open.
    pub end: Option<SnapshotTime>,
}

/// One append-only external-fact provenance row: the durable,
/// DOI-keyed evidence a node's `veracity` is derived FROM — never the veracity
/// number itself.
///
/// Veracity poisoning defense: `veracity` is only ever set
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

/// One DOI↔[`NodeId`] binding row: links a retraction-source DOI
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

/// One row of the NON-VERSIONED activation side-table: a node's cumulative
/// usage signal — the THIRD distinct weight axis, kept apart from `veracity` (durable external
/// fact, versioned via `apply()`) and `confidence` (provenance trust, on the edge).
///
/// Activation is the ONLY weight that is NOT time-travelled: it answers "how
/// often / how recently was this node ACTUALLY served to an agent", a live
/// usage statistic that would be meaningless to snapshot. It therefore lives
/// in its own side-table, UPSERTed IN PLACE (no history rows, no window
/// closing), and NEVER flows through [`Storage::apply`]/`ChangeSet` (the sole
/// `nodes`/`edges` write unit) — a reinforce must mint no graph snapshot and
/// must not perturb a temporal read (the acceptance: an `as_of` read is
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
/// write entrypoints).
///
/// Four writers share `apply_cas`; the structural/veracity pair need OPPOSITE
/// handling of two things:
/// - VERACITY GRAFT. `Structural` (the GDD graph-leg re-ingest) carries NO
///   external-fact weight, so [`Storage::apply_cas`] grafts the open row's
///   `veracity` forward — a structural batch built from a stale read never
///   NULLs a durable weight (lost update). `VeracityWrite` IS the veracity
///   authority (the retraction pipeline), so the caller's supplied `veracity`
///   is KEPT for EVERY id named in its `anchors` map — a multi-paper batch
///   preserves every authoritative root's caller veracity, not just the gated
///   one. An unnamed node in the batch grafts forward like a
///   `Structural` node.
/// - GATE ANCHOR. `Structural` anchors ONE node (`expect.node_id`) on BOTH
///   `snapshot_start` (`expect.expected_snapshot_start`) AND its own
///   `expected_region_hash` (a byte-addressable code node always has a locator).
///   `VeracityWrite` targets paper roots (`locator = None`, docload.rs) with NO
///   `region_hash`, and gates a PER-NODE anchor MAP: every entry
///   `{node_id → VeracityAnchor{expected_snapshot_start, expected_content_hash}}`
///   — the gated root AND every authoritative sibling — is checked IN THE SAME
///   transaction. An anchored node that drifted its `snapshot_start`, drifted its
///   content, or has NO open row (evicted / never ingested) is a LOUD
///   [`crate::StorageError::CasDrift`]. This closes both the stale-sibling
///   clobber and the evicted-node resurrection a single-node gate let through.
///   The content hash is the paper root's
///   [`hylla_model::content_fingerprint`] (its region-hash analog): gating on
///   `snapshot_start` ALONE let a same-snapshot in-place re-apply mutate content
///   and slip a stale CAS through.
///
/// `VeracityWrite` MUST ADVANCE: each anchored node's batch row must
/// carry a `snapshot_start` strictly greater than that node's
/// `expected_snapshot_start` — a same-`snapshot_start` in-place veracity CAS is a
/// LOUD reject, so two competing same-version writers collide on the version
/// anchor instead of one silently clobbering the other. Retry idempotency is a
/// caller read-check-skip: a writer that finds its target already at the
/// intended veracity re-reads and skips, it does not re-issue a same-version
/// write.
///
/// `VeracityWrite` also does NOT inherit the GDD working-band exemption: a
/// veracity write targets a COMMITTED paper root, so a working-band snapshot in
/// its batch is a caller bug that `reconcile` would destroy — [`Storage::apply_cas`]
/// fail-loud rejects it, unlike the legitimate working-band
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
/// `InitializeContent` is the generic create-or-heal CAS used when exactly one
/// caller-owned node must acquire its first non-blank content. The adapter gates
/// the target inside the write transaction against the caller's explicit
/// [`InitializeContentExpected`] state: `Missing` passes only when NO physical
/// row exists for the identity (closed history counts as present); `Blank`
/// passes only exactly one committed open row with `None`/trim-blank content at
/// `expect.expected_snapshot_start` (closed history may coexist). State or
/// lineage mismatch, non-blank content, duplicate open rows, or a working-band
/// open row drifts. Its batch is exactly one open, committed target node with
/// trim-nonblank content, eviction-free. A `Missing` batch may add the new
/// node's own outgoing edges — each open, sourced at the target, at the
/// target's `snapshot_start` — so creating a node with its links is ONE guarded
/// write. When such edges are present the `Missing` gate checks, in the write's
/// transaction, that the scope holds zero node rows for the target AND zero edge
/// rows sourced at the target, open or closed, of ANY identity; a rival's edge
/// from the not-yet-existing id therefore drifts rather than being rewritten.
/// Edges pointing AT the target are not checked: the batch never writes them.
/// Any other edge, and any edge on a `Blank` heal, drifts.
///
/// `CreateGroup` is `InitializeContent`'s `Missing` create for several new
/// nodes that only make sense together, such as a comment and the files sent
/// with it: every node of the batch is gated exactly as a `Missing` create is,
/// and every edge must be sourced at a batch node at its `snapshot_start`. An
/// edge target outside the batch must have an open row under the write lock;
/// one inside it is created by the same write. Any one gate failing writes
/// nothing, so a reader sees all of the group or none of it. `expect.node_id`
/// names the node whose drift reports a rival create of the group. A group may
/// also name existing nodes the create depends on in its `anchors`: each must
/// still be the open row the caller read, gated as a `VeracityWrite` anchor is,
/// and its batch row advances it, so a create and a rival write to one of them
/// cannot both land. An anchored node named in its `moves` may open and close
/// edges of the one relation kind named there in the same write, so an edit
/// and the edges it implies never land apart.
///
/// `ConceptMutation` is the cross-scope concept-coordination substrate. Its
/// anchors name exact live corpus `concept.Concept` identities and the precise
/// open lineage + live alias inventory the caller observed. An artifact-scoped
/// batch is strictly node-free/eviction-free and contains only
/// `depends_on/expresses` edges whose target is anchored. A corpus-scoped batch
/// may mutate only anchored concepts and their expected aliases. Alias-node
/// content is the exact anchored target id and is paired with its `alias-of`
/// projection: canonical replacement strictly advances the concept lineage;
/// retarget closes every old live projection and opens exactly one matching new
/// projection; close-only mutation closes the node and every projection at the
/// same version. Every retired concept must have ZERO live `expresses` edges
/// across ALL artifact scopes in the same transaction. Operations that opt into
/// this intent therefore serialize membership writes and zero-member retirement
/// on the adapter write lock. Wiring plain submission callers into this
/// substrate is separate caller work.
///
/// An artifact-scoped batch MAY additionally carry a [`ConceptMint`]: the
/// corpus-scope `concept.Concept` row the membership edges point at, written in
/// the SAME transaction. Two `apply_cas` calls cannot express that — a
/// [`hylla_model::ChangeSet`] is single-scope — so without it a failed membership
/// write leaves the sense minted and unreferenced, which is the partial
/// per-scope lowering the concept substrate forbids.
///
/// NOT `Default`/`Copy`: `Structural` carries a `HashHex` anchor (the GDD caller
/// always has the pre-edit `region_hash`) and `VeracityWrite` a `BTreeMap`.
/// NOT `Eq`: a [`ConceptMint`] carries a [`Node`], whose `confidence` is a float.
#[derive(Debug, Clone, PartialEq)]
pub enum CasIntent {
    /// Atomically initialize one node's first non-blank content, accepting only
    /// the explicitly expected missing/blank state.
    InitializeContent {
        /// State observed by the caller's sole pre-read. The in-transaction gate
        /// must match it exactly so a successful `Missing` CAS proves this caller
        /// physically created the row.
        expected: InitializeContentExpected,
        /// Nodes that must still have an open row when the transaction runs,
        /// read under its write lock, so a node is never created under one
        /// closed after the caller read it. Never the gated node.
        requires_open: BTreeSet<NodeId>,
    },
    /// Atomically create every node of the batch, each physically absent, with
    /// their own outgoing edges, while every anchored node is still the open
    /// row the caller read.
    CreateGroup {
        /// Existing nodes the create depends on, each with the open row it must
        /// still be; every one is in the batch and advances past its anchor.
        /// Never the gated node, which the group creates. Empty for a plain
        /// group create.
        anchors: BTreeMap<NodeId, VeracityAnchor>,
        /// The one relation kind of edge each named anchored node may move in
        /// this write, so an edit of a node and the edges its new content
        /// implies land together or not at all. Such an edge is opened at the
        /// group's `snapshot_start`, where no open row of its identity exists,
        /// or is that open row closed there. Every other edge sourced at an
        /// anchored node is refused. Empty for a plain group create.
        moves: BTreeMap<NodeId, String>,
    },
    /// GDD structural re-ingest: graft the open row's `veracity` forward; gate
    /// `expect.node_id` on `expect.expected_snapshot_start` + this
    /// `expected_region_hash` (the pre-edit region anchor the file leg resolved
    /// against).
    Structural {
        /// The `region_hash` the gated node's open-row locator must still carry —
        /// a concurrent in-place edit to THIS node changes it. Moved
        /// INTO the variant so it is UNREPRESENTABLE for the veracity
        /// path that has no region to anchor.
        expected_region_hash: HashHex,
    },
    /// External-fact veracity write: KEEP the caller's `veracity` for
    /// every id in `anchors`; gate each anchored node on `snapshot_start` +
    /// `content_hash` in one transaction (paper roots are locator-less, so no
    /// region anchor exists).
    VeracityWrite {
        /// Per-node CAS anchors: the gated root AND every authoritative
        /// sibling a multi-paper retraction batch writes, each mapped to the
        /// `snapshot_start` + `content_fingerprint` its currently-open row MUST
        /// still carry. `Storage::apply_cas` checks EVERY entry in-txn; any
        /// drifted/absent anchored node is a LOUD `CasDrift`. MUST contain
        /// `expect.node_id` (the gated root). Every key's caller `veracity` is
        /// KEPT (authoritative); an unnamed batch node grafts forward.
        anchors: BTreeMap<NodeId, VeracityAnchor>,
    },
    /// Exact concept membership/refinement write.
    ConceptMutation {
        /// Every exact canonical concept this mutation relies on, paired with
        /// its expected live lineage and alias inventory.
        anchors: BTreeMap<NodeId, ConceptMutationAnchor>,
        /// Anchored canonical concepts this call retires. Each must have zero
        /// live `expresses` membership globally when the transaction runs.
        retirements: BTreeSet<NodeId>,
        /// Corpus-scope sense initialization this artifact-scoped membership
        /// write performs in its own transaction. Boxed because a [`Node`]
        /// payload would otherwise set the size of every `CasIntent`.
        mint: Option<Box<ConceptMint>>,
    },
    /// Atomic bottom-up enrichment submit for ONE artifact-scoped target
    /// (E4C-1B1E unit A). Unlike every other intent this writes IN PLACE at the
    /// target's UNCHANGED `snapshot_start`, so lineage alone gates nothing: the
    /// anchors are the target's `content_fingerprint`, its EXACT prior
    /// enrichment, and the exact containment child frontier the grounding
    /// decision was made against. Two callers submitting from ONE stale read
    /// therefore collide on the prior-enrichment anchor instead of silently
    /// last-writing over each other, and a child re-ingested/added/removed after
    /// the caller's grounding read is a LOUD [`crate::StorageError::CasDrift`]
    /// rather than a summary grounded in a graph that no longer exists.
    EnrichmentSubmit {
        /// The [`hylla_model::content_fingerprint`] the target's open row (and
        /// the batch's own target payload) must still carry — an in-place
        /// content re-apply at the same `snapshot_start` is invisible to
        /// [`CasExpectation::expected_snapshot_start`], exactly the hole
        /// the `VeracityWrite` content anchor closes for paper roots.
        expected_content_fingerprint: HashHex,
        /// The EXACT enrichment the target's open row must still carry — `None`
        /// for a never-enriched node. Typed (not a hash/pass counter) so a
        /// competing submit that landed first is drift. An accepted
        /// (`Enriched`) prior is refused outright unless it is a carried
        /// summary marked `review_due`: a version holds one summary of its own.
        expected_prior_enrichment: Option<Enrichment>,
        /// The exact live `contains` child frontier the caller grounded this
        /// summary in, keyed by child [`NodeId`]. The gate requires the live
        /// child set to be SET-EQUAL to these keys — a missing, added, or
        /// replaced child is drift — and every anchored child to still match its
        /// own [`EnrichmentChildAnchor`].
        children: BTreeMap<NodeId, EnrichmentChildAnchor>,
        /// The `snapshot_start` each direct dependency-ordering target held at
        /// the pin the submit's context was read at, keyed by its [`NodeId`].
        /// Each one's open row must still start there. A re-ingest keeps the
        /// row of a target that holds no summary when only a dependency
        /// changed, so the target's own anchor cannot see that change; this
        /// one does, for a context read at a pin older than the change.
        dependencies: BTreeMap<NodeId, Snapshot>,
    },
    /// Closes a set of nodes together with every edge touching them, leaving
    /// no open edge that names a closed node. The dangling-edge check runs in
    /// the write transaction, AFTER the batch lands, so an edge a concurrent
    /// writer added between the caller's read and this write refuses the
    /// whole batch instead of surviving it.
    Retire {
        /// Every node the batch closes, each with the open row it must still
        /// be. MUST contain `expect.node_id`, and the batch's node rows must be
        /// exactly these ids, each closed at its anchored `snapshot_start`,
        /// plus one row per create.
        anchors: BTreeMap<NodeId, RetireAnchor>,
        /// Identities the caller read as having no row, which must still
        /// have none, open or closed, when the transaction runs. The batch
        /// writes nothing for them, so no read at any earlier snapshot
        /// changes; a row of one written since the caller read refuses the
        /// whole batch.
        absent: BTreeSet<NodeId>,
        /// Identities the batch opens beside its closes, so a record of the
        /// retirement lands or fails with it: each must have no row, open or
        /// closed, when the transaction runs, and its batch row is open at
        /// the snapshot the gated node closes at. No edge may name it, in the
        /// batch or already open.
        creates: BTreeSet<NodeId>,
    },
}

/// One node's pre-write state for [`CasIntent::Retire`]: the open row the
/// caller read and means to close. Both halves are needed for the reason
/// [`VeracityAnchor`] gives, but a retire never advances the row, so none of
/// that type's advance rule applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetireAnchor {
    /// The `snapshot_start` the node's open row must still carry.
    pub expected_snapshot_start: Snapshot,
    /// The [`hylla_model::content_fingerprint`] that open row must still hash to.
    pub expected_content_hash: HashHex,
}

/// One containment child's transactional pre-write state for
/// [`CasIntent::EnrichmentSubmit`] — the grounding evidence a bottom-up summary
/// was derived from.
///
/// All three anchors are needed: `expected_snapshot_start` closes ABA/forward
/// re-ingest, `expected_content_hash` catches a same-version in-place content
/// rewrite, and `expected_prior_enrichment` catches a concurrent child
/// re-summary — the child text the parent's summary actually quoted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnrichmentChildAnchor {
    /// The `snapshot_start` this child's single committed open row must carry.
    pub expected_snapshot_start: Snapshot,
    /// The [`hylla_model::content_fingerprint`] that open row must still hash to.
    pub expected_content_hash: HashHex,
    /// The EXACT enrichment that open row must still carry (`None` = unenriched).
    pub expected_prior_enrichment: Option<Enrichment>,
}

/// The corpus-scope sense an artifact-scoped [`CasIntent::ConceptMutation`]
/// initializes inside its own transaction.
///
/// `expected` carries the same meaning it carries for
/// [`CasIntent::InitializeContent`], so a caller that read the identity as
/// absent cannot heal a row that appeared after its read. Under `Missing` no
/// live row exists to anchor, so the minted id's [`ConceptMutationAnchor`]
/// states the lineage the mint itself opens and an empty alias inventory.
#[derive(Debug, Clone, PartialEq)]
pub struct ConceptMint {
    /// The open, committed, trim-nonblank corpus `concept.Concept` row to
    /// write. Its id is the gated `expect.node_id` and appears in `anchors`.
    pub node: Node,
    /// Pre-write state the caller observed for that corpus identity.
    pub expected: InitializeContentExpected,
}

/// A whole refine lowering: the corpus concept/alias mutation plus every
/// artifact scope whose `expresses` membership it rewrites, as ONE transaction.
///
/// [`CasIntent::ConceptMutation`]'s `mint` carries exactly ONE corpus node
/// beside ONE artifact scope, which is the arity a submission needs and the
/// arity a refine does not: merging a sense closes `expresses` in EVERY artifact
/// that expressed it, and a [`hylla_model::ChangeSet`] is single-scope by
/// construction (`ChangeSet::scope`). Splitting the lowering across N
/// `apply_cas` calls is the partial per-scope lowering the concept substrate
/// forbids — a failure after call k leaves members repointed in k artifacts and
/// the concept still canonical.
///
/// The retirement gate is what forces one transaction rather than an ordering
/// convention: a retired concept must have ZERO live `expresses` membership, and
/// the closes that make that true are in the `memberships` batches. So the
/// zero-member predicate runs AFTER those writes, inside the same transaction —
/// the one ordering difference from [`Storage::apply_cas`], where nothing in the
/// batch can change the predicate.
#[derive(Debug, Clone, PartialEq)]
pub struct ConceptRefineWrite {
    /// Corpus-scope concept/alias mutation. `None` for a lowering that only
    /// moves membership (a split or a repoint retires nothing).
    pub corpus: Option<ChangeSet>,
    /// Artifact-scoped, node-free `expresses` batches, at most one per distinct
    /// artifact scope. Order does not affect the result: the transaction commits
    /// whole or not at all.
    pub memberships: Vec<ChangeSet>,
    /// Every exact canonical concept this lowering relies on, paired with the
    /// live lineage and alias inventory the caller observed. Same meaning as
    /// [`CasIntent::ConceptMutation`]'s.
    pub anchors: BTreeMap<NodeId, ConceptMutationAnchor>,
    /// Anchored canonical concepts this lowering retires.
    pub retirements: BTreeSet<NodeId>,
    /// The anchored concept the refine is gated on — the merge target, the split
    /// source, the pruned sense. Must be a key of `anchors`.
    pub gated: NodeId,
}

/// One exact canonical concept's transactional pre-write state for
/// [`CasIntent::ConceptMutation`].
///
/// Alias inventory is a [`BTreeSet`] so equality is deterministic and duplicate
/// caller entries are unrepresentable. It contains the exact source ids of all
/// live corpus `depends_on/alias-of` edges targeting this canonical concept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptMutationAnchor {
    /// The live corpus concept row's exact open `snapshot_start`.
    pub expected_snapshot_start: Snapshot,
    /// Exact live alias-source ids observed targeting the concept.
    pub expected_aliases: BTreeSet<NodeId>,
}

/// The precise pre-write state an [`CasIntent::InitializeContent`] caller
/// observed. Kept explicit so a missing caller cannot silently heal a row that
/// appeared after its read, and a blank-heal caller cannot silently mint a row
/// that disappeared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InitializeContentExpected {
    /// No physical row of any window state existed for this identity.
    Missing,
    /// Exactly one committed open row existed at
    /// [`CasExpectation::expected_snapshot_start`] with `None`/trim-blank content.
    /// Closed historical rows may coexist.
    Blank,
}

/// One node's compare-and-set anchor pair for a [`CasIntent::VeracityWrite`]:
/// the `snapshot_start` + `content_fingerprint` an authoritative
/// paper root's currently-open row MUST still match for the veracity batch to
/// land. Both are needed — `snapshot_start` closes ABA/forward-advance, the
/// content hash catches a same-`snapshot_start` in-place re-apply
/// a locator-less root has no `region_hash` to guard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeracityAnchor {
    /// The `snapshot_start` this node's open row must still carry (monotonic
    /// lineage). The batch's row for this node must ADVANCE strictly
    /// PAST it, so competing same-version writers collide here.
    pub expected_snapshot_start: Snapshot,
    /// The [`hylla_model::content_fingerprint`] this node's open row must still
    /// carry — the second anchor that catches an in-place content
    /// mutation at an unchanged `snapshot_start`.
    pub expected_content_hash: HashHex,
}

/// The graph-leg compare-and-set expectation for one GDD edit.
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
/// - `expected_snapshot_start` — the node's monotonic snapshot lineage
///   (forward-only). `Structural` uses it with `region_hash` to
///   close ABA; `InitializeContent { expected: Blank }` uses it to ensure the
///   caller heals the exact blank lineage it observed. Enrichment submits write
///   in place at the SAME `snapshot_start`; their intent therefore additionally
///   anchors exact target content/prior enrichment and the child frontier.
///   [`Storage::apply_cas`] keeps the caller's submitted enrichment for this
///   intent, while grafting every other target field from the open row inside
///   its own transaction.
///   `InitializeContent { expected: Missing }` ignores it, while
///   [`CasIntent::VeracityWrite`] carries each root's version PER-NODE inside
///   its `anchors` map.
/// - The content anchor lives in the [`CasIntent`]:
///   `Structural{expected_region_hash}` for a byte-addressable code node,
///   `VeracityWrite{anchors}` for the locator-less paper-root path, and
///   `EnrichmentSubmit{expected_content_fingerprint}` for the target summary.
#[derive(Debug, Clone, PartialEq)]
pub struct CasExpectation {
    /// Identity of the primary node the CAS gates. Under `VeracityWrite` and
    /// `ConceptMutation` this MUST appear in the intent's `anchors` map.
    pub node_id: NodeId,
    /// The `snapshot_start` the gated node's open row must still carry under
    /// `Structural`, `InitializeContent { expected: Blank }`, or
    /// `EnrichmentSubmit` — under the latter it stays the TARGET's lineage
    /// anchor (children carry their own in `children`), and the batch writes IN
    /// PLACE at exactly this value. Ignored under
    /// `InitializeContent { expected: Missing }`, `VeracityWrite`, and
    /// `ConceptMutation` (the latter two carry per-node versions in `anchors`).
    pub expected_snapshot_start: Snapshot,
    /// What KIND of CAS write this is ([`CasIntent`]) — selects the gate anchor
    /// (first-content state, `region_hash`, per-node `content_hash`, or exact
    /// concept-lineage/alias maps) and whether the open row's `veracity` is
    /// grafted forward or the caller's is kept.
    pub intent: CasIntent,
}

/// One in-progress GDD working-band edit to apply via
/// [`Storage::advance_working`] (F5 substrate).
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
    /// The content anchor the open row's CAS gates on; a concurrent
    /// edit changes it. DUAL-ROLE: for a LOCATED node it is the
    /// `region_hash` the open row's locator must still anchor; for a LOCATOR-LESS
    /// node (a paper root / metadata node with no byte span) it is the
    /// [`hylla_model::content_fingerprint`] the open row's content must still hash
    /// to — the adapter picks the compare by the open row's locator presence, so
    /// a locator-less node advances via a content-hash CAS rather than being
    /// un-advanceable.
    pub expected_region_hash: HashHex,
}

/// A window-CLOSE leg of a GDD working-band fold — a mid-session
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
    /// when closing an already-working row (close-of-committed and
    /// close-of-working both legal).
    pub expected_snapshot: Snapshot,
    /// The content anchor the open row's CAS gates on; a concurrent
    /// edit changes it. DUAL-ROLE, exactly as
    /// [`WorkingAdvance::expected_region_hash`]: the `region_hash` for a LOCATED
    /// node, the [`hylla_model::content_fingerprint`] for a LOCATOR-LESS one — the
    /// adapter selects the compare by the open row's locator presence.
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
/// The opened snapshot is TAKEN VERBATIM from `node.version.snapshot_start`
/// (never DERIVED as an advance's is): a create/move-dest has no prior row to
/// bump from, so the caller derives it via `next_working` — which consults the
/// identity's CLOSED history to land STRICTLY ABOVE a prior create→delete
/// (V2b-F1) and is already range-validated by [`Snapshot::working`]. It is a
/// working-band snapshot by that construction (a create is an uncommitted
/// mid-session mint; a committed mint is `apply`/`promote_working`'s job).
///
/// WORKING-BAND-ONLY + FORWARD + SESSION-BAND, ENFORCED (F-D3s-1a-2 rulings 1–3):
/// the adapter does NOT trust the caller's derivation — it
/// typed-rejects an open whose `snapshot_start` is not a working band
/// (committed/negative ⇒
/// [`crate::error::WorkingAdvanceConflict::NonWorkingOpenSnapshot`], killing the
/// probe-P2 committed-mint bypass), a `snapshot_end: Some(_)` (a closed window ⇒
/// `ClosedOpenWindow`, no silent open-coercion), a snapshot at/behind the
/// identity's latest existing window boundary (`BackwardOpen`, killing the probe-S1
/// overlap), OR a working-band value whose BAND is not the artifact's session band
/// `max(head_committed_band, 1)` (a RETIRED band ⇒ probe P3 / a FUTURE-leapfrog
/// band ⇒ probe P7, both ⇒
/// [`crate::error::WorkingAdvanceConflict::SessionBandMismatch`] — mint band must
/// EQUAL the in-txn head band). Zero writes on any reject.
// `Eq` not derived: embeds `Node` (see `WorkingAdvance`).
#[derive(Debug, Clone, PartialEq)]
pub struct WorkingOpen {
    /// The NEW node to insert. Its identity (`core.id` + `core.scope`) selects
    /// the must-be-ABSENT open row; its `core` fields become the new row's
    /// content; its `version.snapshot_start` is the working snapshot it opens at
    /// (honored verbatim, `snapshot_end` MUST be `None` — enforced, an open row).
    pub node: Node,
}

/// Deterministic content fingerprint of an EDGE row's drift-bearing fields —
/// the GDD working-band CAS anchor for edges (D3s-1a). Edges carry NO locator/
/// `region_hash` (the node OCC anchor), so their compare-and-set gates on this
/// hash instead: the `content_hash` idiom, computed over the
/// mutable content an in-place rewrite would change.
///
/// Covered: `edge_family` + `relation_kind` (the relation identity), plus the
/// drift-bearing `algo_provenance` / `confidence` / `confidence_tier`. DELIBERATELY
/// excludes `veracity` (a grafted external-fact weight carried forward, exactly
/// as [`hylla_model::content_fingerprint`] excludes a node's veracity) and the
/// `from`/`to` endpoints (the row KEY, matched by the CAS `WHERE` clause — never
/// content). `confidence` is folded by its raw `to_bits()` so float formatting can
/// never desync the two backends' hashes; a signed zero is FIRST canonicalized
/// (`-0.0 → +0.0`) so a `-0.0` caller hash matches the `+0.0` SQLite REAL
/// canonicalizes on store (executed false-drift dead, F-D3s-1a-2 ruling 3).
///
/// INJECTIVE PER-PART FRAMING (F-D3s-1a-2 ruling 3): each part is netstring-framed
/// (`{byte_len}\u{1f}{payload}`) before concatenation, reusing the node
/// primitive's length-prefix idiom (adapted to a UTF-8 `str`): the decoder
/// consumes EXACTLY `len` bytes after the separator, so a `\u{1f}` INSIDE a
/// payload can never be mistaken for a frame delimiter. The old bare-`\u{1f}`-join
/// collided (`("a\u{1f}b", Some("r"))` hashed identically to `("b",
/// Some("r\u{1f}a"))` — executed). `relation_kind` is presence-tagged (`0`/`1`)
/// so `None` never aliases `Some("")`. The framed blob maps onto
/// [`hylla_model::content_fingerprint`]'s single `content` slot with a fixed
/// `edge` `kind` sentinel keeping the edge hash domain disjoint from any node's,
/// so both backends compute byte-identical anchors from ONE primitive.
///
/// Takes the raw parts (never an [`Edge`]) so BOTH a caller holding an `Edge`
/// AND the adapter reading back stored `edges` columns feed the SAME inputs — a
/// single computation, no reconstruct-an-`Edge` round trip on the read leg.
#[must_use]
pub fn edge_content_fingerprint(
    edge_family: EdgeFamily,
    relation_kind: Option<&str>,
    algo_provenance: &str,
    confidence: f32,
    confidence_tier: ConfidenceTier,
) -> HashHex {
    let tier = match confidence_tier {
        ConfidenceTier::Extracted => "EXTRACTED",
        ConfidenceTier::Inferred => "INFERRED",
        ConfidenceTier::Ambiguous => "AMBIGUOUS",
    };
    // Netstring frame: byte-length (decimal) + US separator + payload. The reader
    // consumes exactly `len` bytes, so a US byte inside a payload is never a
    // delimiter — the length-prefix idiom of `content_fingerprint`, on a `str`.
    fn frame(out: &mut String, part: &str) {
        out.push_str(&part.len().to_string());
        out.push('\u{1f}');
        out.push_str(part);
    }
    // Canonicalize a signed zero BEFORE folding its bits: `-0.0 == 0.0` in Rust,
    // and SQLite REAL stores `-0.0` back as `+0.0`, so hashing the raw `-0.0`
    // bits (0x80000000) would drift against the stored `+0.0` re-hash.
    let canonical = if confidence == 0.0 {
        0.0_f32
    } else {
        confidence
    };
    let bits = format!("{:08x}", canonical.to_bits());
    let mut content = String::new();
    frame(&mut content, edge_family.as_str());
    // Presence tag keeps `None` distinct from `Some("")` (a family switch or a
    // relation appearing/disappearing must drift the hash).
    match relation_kind {
        Some(rk) => {
            content.push('1');
            frame(&mut content, rk);
        }
        None => content.push('0'),
    }
    frame(&mut content, algo_provenance);
    frame(&mut content, &bits);
    frame(&mut content, tier);
    hylla_model::content_fingerprint("edge", "", Some(&content), None)
}

/// An OPEN leg of a GDD working-band fold for an EDGE identity (D3s-1a,
/// mid-session relationship CREATE / `move`-dest re-link) — inserts the FIRST
/// working row for an edge `(from, to, edge_family, relation_kind)` that has NO
/// open row, at the caller-derived `working(N, seq)`.
///
/// The edge counterpart of [`WorkingOpen`]. Like it, an open ASSERTS the absence
/// of a prior open row: an existing open row for the identity is a typed
/// [`crate::error::WorkingEdgeConflict::AlreadyOpen`] reject, never a silent
/// second-open. It carries no snapshot/`content_hash` CAS — there is no prior row
/// to anchor against; open-row ABSENCE IS the anti-clobber gate.
///
/// The opened snapshot is TAKEN VERBATIM from `edge.version.snapshot_start` (a
/// working-band snapshot by construction — a mid-session mint; a committed mint is
/// `apply`'s job).
///
/// WORKING-BAND-ONLY + FORWARD + SESSION-BAND, ENFORCED (F-D3s-1a-2 rulings 1–3):
/// the adapter typed-rejects an edge open whose `snapshot_start`
/// is not a working band (committed/negative ⇒
/// [`crate::error::WorkingEdgeConflict::NonWorkingOpenSnapshot`], killing the
/// executed probe-P2 `committed(3)` edge-mint bypass), a `snapshot_end: Some(_)`
/// (`ClosedOpenWindow`), a snapshot at/behind the edge identity's latest existing
/// window boundary (`BackwardOpen`, killing probe S1), OR a working-band value
/// whose BAND is not the artifact's session band `max(head_committed_band, 1)`
/// (retired ⇒ P3 / future-leapfrog ⇒ P7 ⇒
/// [`crate::error::WorkingEdgeConflict::SessionBandMismatch`]). Zero writes on any
/// reject.
///
/// MINT-ONLY LIFECYCLE (D3s-1a): this inserts the working edge row; the
/// promote/reconcile/abandon legs that retire or commit it land in D3s-2. Until
/// then a working edge row can only be OPENED and CLOSED (below), never promoted
/// to committed — no false lifecycle is claimed here.
// `Eq` not derived: embeds `Edge` (its `veracity: Option<f32>` is `PartialEq`
// only), mirroring [`WorkingOpen`].
#[derive(Debug, Clone, PartialEq)]
pub struct WorkingEdgeOpen {
    /// The NEW edge to insert. Its identity (`from`/`to`/`edge_family`/
    /// `relation_kind` + `scope`) selects the must-be-ABSENT open row; its
    /// content fields become the row; its `version.snapshot_start` is the working
    /// snapshot it opens at (honored verbatim, `snapshot_end` MUST be `None`).
    pub edge: Edge,
}

/// A window-CLOSE leg of a GDD working-band fold for an EDGE identity (D3s-1a,
/// mid-session relationship DELETE / `move`-source unlink) — closes the
/// edge's single OPEN working row at `working(N, next seq)` with NO successor
/// row, so the relationship is invisible at HEAD yet still resolvable at a prior
/// committed `as_of`.
///
/// The edge counterpart of [`WorkingClose`]. Carries only the identity + CAS
/// expectation (no new `Edge`): a delete writes no content.
///
/// CAS (node idiom, adapted for the locator-less edge): the close proceeds ONLY
/// if the open row still carries `expected_snapshot` (the seq/ABA guard) AND its
/// content still hashes to `expected_content_hash` (the drift guard — edges have
/// no `region_hash`, so [`edge_content_fingerprint`] is the anchor). A stale
/// snapshot ⇒ [`crate::error::WorkingEdgeConflict::StaleSeq`]; a drifted hash ⇒
/// [`crate::error::WorkingEdgeConflict::ContentHash`]; an absent open row ⇒
/// [`crate::error::WorkingEdgeConflict::NoOpenRow`] — all LOUD, zero writes.
///
/// MINT-ONLY LIFECYCLE, ENFORCED (D3s-1a, F-D3s-1a-2 ruling 1): a close targets
/// ONLY a WORKING edge row this fold (or a prior fold) opened. Matching a
/// COMMITTED open edge row is a LOUD
/// [`crate::error::WorkingEdgeConflict::CommittedClose`] zero-write reject
/// (killed probe P1) — committed closes are `apply`/`promote`'s job, which makes
/// this mint-only claim TRUE rather than merely documented. The committed-history
/// retire/commit of working edge rows is D3s-2 (promote/reconcile/abandon).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingEdgeClose {
    /// The scope selecting the open row to close.
    pub scope: Scope,
    /// Source endpoint of the edge identity.
    pub from: NodeId,
    /// Target endpoint of the edge identity.
    pub to: NodeId,
    /// Structural family of the edge identity.
    pub edge_family: EdgeFamily,
    /// Dependency verb refining the identity (`Some` iff
    /// `edge_family == DependsOn`); the empty-string storage sentinel encodes
    /// `None` on the other families.
    pub relation_kind: Option<String>,
    /// The working snapshot the open row MUST still carry for the CAS to pass —
    /// the seq/ABA guard (mirrors [`WorkingClose::expected_snapshot`]).
    pub expected_snapshot: Snapshot,
    /// The [`edge_content_fingerprint`] the open row's content MUST still hash to
    /// — the locator-less drift guard replacing a node's `region_hash`.
    pub expected_content_hash: HashHex,
}

/// The typed identity of a [`WorkingSetOp`] target (D3s-1a accessor rework).
///
/// Node ops carry a single [`NodeId`]; edge ops carry the
/// `(from, to, edge_family, relation_kind)` edge identity — the SAME tuple the
/// dup-identity reject keys on. A typed enum, NEVER an `Option<&NodeId>` that
/// would smuggle a null-ish node id out of an edge op (the two identity SHAPES
/// are distinct and each op exposes exactly its own). `Copy` (all fields are
/// references / `Copy` scalars) so a caller cheaply destructures it for a dedup
/// key (`EdgeFamily` has no `Hash`, so the fold keys on the tuple's string
/// columns rather than hashing this enum directly).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingSetOpIdentity<'a> {
    /// A node op's identity — its [`NodeId`] (scope carried separately by
    /// [`WorkingSetOp::scope`]).
    Node(&'a NodeId),
    /// An edge op's identity — the `(from, to, edge_family, relation_kind)`
    /// tuple (scope carried separately by [`WorkingSetOp::scope`]).
    Edge {
        /// Source endpoint.
        from: &'a NodeId,
        /// Target endpoint.
        to: &'a NodeId,
        /// Structural family.
        edge_family: EdgeFamily,
        /// Dependency verb (`None` off `DependsOn`).
        relation_kind: Option<&'a str>,
    },
}

/// One entry in an [`Storage::advance_working_set`] fold — the op discriminant
/// distinguishing an in-band ADVANCE (edit), a window CLOSE
/// (mid-session delete), and an OPEN (mid-session create / move destination).
/// An enum, never a bool/flag, so each leg carries exactly its own inputs
/// ([`WorkingAdvance`]/[`WorkingOpen`] a full node, [`WorkingClose`] only an
/// identity + CAS) and a mixed fold is expressed by construction.
///
/// `large_enum_variant` is allowed deliberately: `Advance`/`Open`/`EdgeOpen` (a
/// full `Node`/`Edge`) are the HOT fold entries; boxing them to shrink the
/// smaller variants' padding would add a heap allocation per edit on the common
/// path to save bytes only on the rarer delete — the wrong trade for an
/// edit-loop primitive.
#[allow(clippy::large_enum_variant)]
// `Eq` not derived: `Advance`/`Open`/`EdgeOpen` embed `Node`/`Edge` (see
// `WorkingAdvance`).
#[derive(Debug, Clone, PartialEq)]
pub enum WorkingSetOp {
    /// Advance the node's working state in place / open its first working row
    /// off an EXISTING open row (existing [`Storage::advance_working`]
    /// semantics).
    Advance(WorkingAdvance),
    /// Close the node's open window at `working(N, next seq)` with NO successor
    /// row (a mid-session deletion).
    Close(WorkingClose),
    /// Open a working row for a mid-session create with no open row — see [`WorkingOpen`].
    Open(WorkingOpen),
    /// Open a move destination with the same checks as [`Self::Open`], without
    /// inheriting incident links from a previously closed node at that path.
    OpenMoveDestination(WorkingOpen),
    /// Open the FIRST working row for an EDGE identity that has NO open row (a
    /// mid-session relationship create / move-dest re-link, D3s-1a) — see
    /// [`WorkingEdgeOpen`]. D3s-2 wired the edge leg through
    /// [`Storage::promote_working`]/reconcile: an open working edge row
    /// re-stamps to `committed(N+1)` on promote alongside the node leg.
    EdgeOpen(WorkingEdgeOpen),
    /// Close an EDGE identity's open working window at `working(N, next seq)`
    /// with NO successor row (a mid-session relationship delete, D3s-1a) — see
    /// [`WorkingEdgeClose`].
    EdgeClose(WorkingEdgeClose),
}

impl WorkingSetOp {
    /// The scope selecting this op's target open row — shared by ALL legs (node
    /// AND edge) so the fold's dedup/CAS key is uniform across advances, closes,
    /// opens, and their edge counterparts.
    #[must_use]
    pub fn scope(&self) -> &Scope {
        match self {
            Self::Advance(a) => &a.node.core.scope,
            Self::Close(c) => &c.scope,
            Self::Open(o) | Self::OpenMoveDestination(o) => &o.node.core.scope,
            Self::EdgeOpen(o) => &o.edge.scope,
            Self::EdgeClose(c) => &c.scope,
        }
    }

    /// Identity of this op's target NODE — the shape-preserving node accessor
    /// (D3s-1a keeps node ops' original `&NodeId` return).
    ///
    /// # Panics
    /// Edge legs ([`WorkingSetOp::EdgeOpen`]/[`WorkingSetOp::EdgeClose`]) have
    /// NO single [`NodeId`] identity — they expose the
    /// `(from, to, edge_family, relation_kind)` tuple via [`Self::identity`].
    /// Calling this on an edge leg is a caller bug (fail-loud, NEVER an
    /// `Option<&NodeId>` smuggling a node id out of an edge op); node-op callers
    /// only ever hold node ops.
    #[must_use]
    pub fn id(&self) -> &NodeId {
        match self {
            Self::Advance(a) => &a.node.core.id,
            Self::Close(c) => &c.id,
            Self::Open(o) | Self::OpenMoveDestination(o) => &o.node.core.id,
            Self::EdgeOpen(_) | Self::EdgeClose(_) => {
                unreachable!("id() is node-only; edge legs expose their identity via identity()")
            }
        }
    }

    /// The typed identity of this op's target (D3s-1a): a [`NodeId`] for node
    /// legs, the `(from, to, edge_family, relation_kind)` tuple for edge legs.
    /// A typed [`WorkingSetOpIdentity`], never an `Option<&NodeId>` smuggling a
    /// node id out of an edge op — the fold's dedup + error-naming key.
    #[must_use]
    pub fn identity(&self) -> WorkingSetOpIdentity<'_> {
        match self {
            Self::Advance(a) => WorkingSetOpIdentity::Node(&a.node.core.id),
            Self::Close(c) => WorkingSetOpIdentity::Node(&c.id),
            Self::Open(o) | Self::OpenMoveDestination(o) => {
                WorkingSetOpIdentity::Node(&o.node.core.id)
            }
            Self::EdgeOpen(o) => WorkingSetOpIdentity::Edge {
                from: &o.edge.from,
                to: &o.edge.to,
                edge_family: o.edge.edge_family,
                relation_kind: o.edge.relation_kind.as_deref(),
            },
            Self::EdgeClose(c) => WorkingSetOpIdentity::Edge {
                from: &c.from,
                to: &c.to,
                edge_family: c.edge_family,
                relation_kind: c.relation_kind.as_deref(),
            },
        }
    }

    /// The snapshot the open row must still carry for this op's CAS to pass.
    /// For OPEN legs there is NO prior row to CAS — this returns the
    /// snapshot the fresh row OPENS at (`version.snapshot_start`); the open leg's
    /// gate is open-row ABSENCE, not this value.
    #[must_use]
    pub fn expected_snapshot(&self) -> Snapshot {
        match self {
            Self::Advance(a) => a.expected_snapshot,
            Self::Close(c) => c.expected_snapshot,
            Self::Open(o) | Self::OpenMoveDestination(o) => o.node.version.snapshot_start,
            Self::EdgeOpen(o) => o.edge.version.snapshot_start,
            Self::EdgeClose(c) => c.expected_snapshot,
        }
    }

    /// The `region_hash` the open row's locator must still anchor — a NODE-only
    /// anchor. A node open has no prior row to anchor — this returns the fresh
    /// node's own locator `region_hash`.
    ///
    /// # Panics
    /// Edge legs ([`WorkingSetOp::EdgeOpen`]/[`WorkingSetOp::EdgeClose`]) carry
    /// NO locator — their drift anchor is [`edge_content_fingerprint`], not a
    /// `region_hash`. Calling this on an edge leg is a caller bug (fail-loud,
    /// never a fabricated hash smuggled out): edge legs are dispatched through
    /// the content-hash CAS path and never route here, and the node-CAS callers
    /// only ever hold node ops.
    #[must_use]
    pub fn expected_region_hash(&self) -> &HashHex {
        match self {
            Self::Advance(a) => &a.expected_region_hash,
            Self::Close(c) => &c.expected_region_hash,
            Self::Open(o) | Self::OpenMoveDestination(o) => {
                &o.node
                    .core
                    .locator
                    .as_ref()
                    .expect("a WorkingSetOp::Open node is a located whole-file create/move-dest")
                    .region_hash
            }
            Self::EdgeOpen(_) | Self::EdgeClose(_) => {
                unreachable!(
                    "expected_region_hash is node-only; edge legs anchor on edge_content_fingerprint"
                )
            }
        }
    }

    /// `true` for a window-CLOSE leg ([`WorkingSetOp::Close`] or
    /// [`WorkingSetOp::EdgeClose`]) — the write leg mints no successor row and
    /// the report is flagged `closed`.
    #[must_use]
    pub fn is_close(&self) -> bool {
        matches!(self, Self::Close(_) | Self::EdgeClose(_))
    }

    /// `true` for a node or edge OPEN leg, including a move destination.
    /// These legs insert a fresh row and check open-row absence rather than running a CAS.
    #[must_use]
    pub fn is_open(&self) -> bool {
        matches!(
            self,
            Self::Open(_) | Self::OpenMoveDestination(_) | Self::EdgeOpen(_)
        )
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
    /// committed row) or a close, `0` for an in-place advance (the
    /// band-wide "no per-edit history rows" invariant).
    pub windows_closed: u64,
    /// `true` when this op was a window-CLOSE leg — a [`WorkingSetOp::Close`]
    /// (node, mid-session delete) OR a [`WorkingSetOp::EdgeClose`] (edge
    /// relationship delete, D3s-1a): the target's open window was closed with NO
    /// successor row. Distinguishes a close (`first_edit=false,
    /// windows_closed=1`) from a first-edit advance (`first_edit=true,
    /// windows_closed=1`) explicitly, never by inference on the other two fields.
    /// An edge close is never a `first_edit` (edges are mint-only in D3s-1a).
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
    /// (`snapshot_start ∈ (N*SCALE, (N+1)*SCALE)`, `snapshot_end IS NULL`)
    /// re-stamp to `committed(N+1)`; its CLOSED working rows (session residue)
    /// are DELETED. Fail-loud on a band whose `committed(N+1)` overflows.
    pub band: i64,
    /// The release identity + its [`hylla_model::VersionScheme`] recorded in
    /// the write-once `snapshot_versions` mapping at `committed(N+1)`, or `None`
    /// for an artifact with no release notion. Storage stays
    /// int-domain (F12) — the release `value` is carried opaquely, only its
    /// paired scheme is persisted for per-scheme ordering.
    pub version: Option<ReleaseStamp>,
    /// The display/prerelease label carried alongside the packed release value
    /// (never itself packed), or `None`.
    pub label: Option<String>,
    /// The source commit hash provenance for the promoted snapshot, or `None`
    /// for a non-git commit.
    pub git_hash: Option<String>,
}

/// Outcome of a [`Storage::promote_working`] commit.
///
/// NOT `Copy`: [`Self::other_working_bands`] owns a `Vec` (the multi-band signal
/// is unbounded), so the report moves rather than copies — a caller that needs
/// two owners clones explicitly.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromoteReport {
    /// The committed snapshot the band promoted to (`committed(N+1)`) — the key
    /// the `snapshot_versions` mapping was recorded at.
    pub committed_snapshot: Snapshot,
    /// Count of OPEN working rows re-stamped from the working band to
    /// `committed(N+1)` (the edits/creates that become the new committed state).
    pub rows_promoted: u64,
    /// Count of CLOSED working residue rows DELETED (mid-session
    /// create-then-delete / edit-then-delete states that never commit:
    /// uncommitted GDD-only states do not persist). A closed COMMITTED-band
    /// row (a pre-session committed row closed by a first-edit) is NOT residue
    /// and is never counted here — instead its working-band `snapshot_end` is
    /// RE-STAMPED forward to `committed(N+1)` (see [`Storage::promote_working`])
    /// so the durable history closes at the committed boundary, not mid-band.
    pub residue_deleted: u64,
    /// Distinct LIVE working bands OTHER than the promoted one found in the
    /// SAME atomic promote transaction: a promote commits ONE
    /// band, so any additional working band means a concurrent/abandoned GDD
    /// session's residue is co-resident. Reported (never silently promoted or
    /// swept) so a multi-band situation is a LOUD signal the caller acts on;
    /// ascending, deduped. Empty in the steady single-session case.
    pub other_working_bands: Vec<i64>,
    /// Count of pre-session CLOSED rows whose working-band `snapshot_end` was
    /// RE-STAMPED forward to `committed(N+1)` (nodes + edges) — the W11-1
    /// BLOCKER-fix mutation: a committed row a first-edit closed
    /// INTO the band closes at the committed boundary, not mid-band, so the
    /// reconcile/abandon reopen predicate can no longer resurrect the pre-edit
    /// original. Surfaced so that load-bearing re-stamp is
    /// AUDITABLE, never silent (NO SILENT CAPS). `0` for a clean
    /// session with no first-edits (nothing closed into the band); edges are
    /// mint-only today (D3s-1a), so this counts node re-stamps until edge
    /// first-edit closes land.
    pub restamped_closes: u64,
}

/// Outcome of a [`Storage::reconcile_working_band`] sweep.
///
/// Working-band rows (`snapshot_start`/`snapshot_end` OFF a committed `SCALE`
/// boundary) are a GDD edit session's rows. The sweep RESTORES committed HEAD
/// (re-opens any committed row a first-edit closed into the working band) and
/// DELETES every working row — reporting the EXACT counts so nothing is
/// silently discarded (NO SILENT CAPS).
///
/// An ingest report carries one too, and it is always empty there: ingest
/// refuses on working rows and never sweeps them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ReconcileReport {
    /// Working rows DELETED — open working edits AND closed mid-session residue
    /// (create-then-delete / edit-then-delete states that never committed).
    pub working_rows_removed: u64,
    /// Committed rows whose working-band close was UNDONE (`snapshot_end`
    /// re-opened to `NULL`): the first-edit-closed originals restored to
    /// committed HEAD, so the abandoned session leaves no gap where its
    /// pre-edit row used to be. Folds NODE + EDGE reopens into one int-domain
    /// count (the committed-EDGE reopen leg landed, mirroring the
    /// node leg — the Structural-CAS+evict crash sweep can close a committed
    /// incident edge into the band; both are reported, never dropped).
    pub committed_rows_reopened: u64,
    /// Working BANDS found strictly AHEAD of the `max(head_band, 1)` BASELINE —
    /// the band-ahead crash residual (an `apply`/`upsert_artifact` non-atomicity
    /// signature: content wrote a band the artifact head never advanced to). The
    /// baseline clamp exempts a ratified band-0-corpus session
    /// (working band 1 over committed head 0) from being a FALSE anomaly. Reported
    /// DISTINCTLY (never folded into the removal count) so this fail-loud signal
    /// survives the clean; ascending, deduped.
    pub bands_ahead: Vec<i64>,
    /// Node identities (by `node_id`) AND edge identities (by `from_id`)
    /// whose first-edit-closed committed original was NOT reopened
    /// because CONFLICTING LATER COMMITTED TRUTH exists: the
    /// identity already holds an open committed HEAD, a committed successor,
    /// or a later committed close (deletion). Blindly reopening the stale mid-band
    /// close would RESURRECT superseded / committed-deleted state (the executed P8
    /// shape: a committed deletion at c3 revived by a stranded close), so the
    /// candidate is LEFT CLOSED and surfaced here — a fail-loud anomaly the caller
    /// investigates, NEVER a silent repair (NO SILENT CAPS). Empty in
    /// every clean crash/abandon path; deduped.
    #[serde(default)]
    pub reopen_anomalies: Vec<String>,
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
    /// re-opens, no band-ahead residue, NO reopen anomaly) — the steady-state
    /// expectation for an ingest that follows a clean commit/abandon.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.working_rows_removed == 0
            && self.committed_rows_reopened == 0
            && self.bands_ahead.is_empty()
            && self.reopen_anomalies.is_empty()
    }
}

/// Outcome of a [`Storage::abandon_working_band`] explicit GDD session-discard
/// (D3s-2). Distinct from the crash-recovery [`ReconcileReport`]: an abandon is
/// a caller-initiated discard of the WHOLE live band a session holds (not a
/// stranded-residue scan), so it has NO band-ahead field, and it names the node
/// vs edge deletion counts SEPARATELY (the shared reconcile report is int-domain
/// and folds them). Promoted to the PORT: consumers hold
/// `Arc<dyn Storage>`, so an inherent-only abandon was unreachable for the
/// D7/D8 GDD coordinator that wires the file-side `git restore` alongside it.
///
/// NOT `Copy`: [`Self::reopen_anomalies`] owns a `Vec`, so the
/// report moves rather than copies — a caller needing two owners clones.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AbandonReport {
    /// Working-band NODE rows deleted (open edits + closed mid-session residue).
    pub nodes_removed: u64,
    /// Working-band EDGE rows deleted (open + closed) — named separately from
    /// [`Self::nodes_removed`] so a caller sees exactly what each table shed.
    pub edges_removed: u64,
    /// Committed rows whose first-edit close INTO the working band was UNDONE
    /// (`snapshot_end` re-opened to `NULL`), restoring committed HEAD so the
    /// abandoned session leaves no gap. Folds NODE + EDGE reopens into one
    /// int-domain count (the committed-EDGE reopen leg landed,
    /// mirroring the reconcile sweep, so an abandon no longer erases a committed
    /// incident edge a Structural-CAS+evict closed into the band).
    pub committed_rows_reopened: u64,
    /// Node identities (by `node_id`) AND edge identities (by `from_id`)
    /// whose first-edit-closed committed original was NOT reopened
    /// because CONFLICTING LATER COMMITTED TRUTH exists — same
    /// fail-loud anomaly as [`ReconcileReport::reopen_anomalies`]: a blind reopen
    /// would resurrect superseded / committed-deleted state, so the candidate is
    /// left closed and surfaced here rather than silently repaired.
    pub reopen_anomalies: Vec<String>,
}

impl AbandonReport {
    /// `true` when the discard touched nothing — no live band existed and no
    /// reopen anomaly surfaced.
    #[must_use]
    pub fn is_clean(&self) -> bool {
        self.nodes_removed == 0
            && self.edges_removed == 0
            && self.committed_rows_reopened == 0
            && self.reopen_anomalies.is_empty()
    }
}

/// A snapshot of an artifact's LIVE GDD working band — what a freshly-booted
/// server reads to tell a crashed session's stranded band apart from a genuinely
/// fresh one ([`Storage::working_band_state`]). The crash-recovery SESSION half
/// (the universal crash-recovery rule): the WAL/`recover_gdd` converges edit
/// INTENT, but the working GRAPH rows survive a crash untouched, and nothing at
/// the graph layer inspects them at boot — a restarted process would otherwise
/// SILENTLY continue the dead session's band. The MCP first-write gate reads this
/// to refuse (resume|abandon) instead.
///
/// A READ-ONLY projection, never a write unit: it reports the band a session is
/// mid-edit in, the highest working sub-sequence any row of it CONSUMED (so a
/// resume mints the next edit strictly above it — the same `max_seq + 1` the
/// StaleSeq CAS enforces), and the working row count (NO SILENT CAPS — the exact
/// stranded-row volume, never a bare boolean).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingBandState {
    /// The committed band index `N` the session's working rows scale within
    /// (`snapshot_start / SCALE` of the highest working row). A session edits ONE
    /// band; a band-ahead crash residual reports the highest observed band.
    pub band: i64,
    /// The greatest working sub-sequence CONSUMED in the band across BOTH
    /// endpoints of BOTH tables (`value % SCALE` of the max working `snapshot_start`
    /// OR `snapshot_end`) — a mid-session delete closes a row at a working seq too,
    /// so it counts. A resume's next edit lands at `max_seq + 1`.
    pub max_seq: i64,
    /// Working rows (nodes + edges, open edits + closed mid-session residue) the
    /// band holds — the stranded-state volume, reported verbatim.
    pub row_count: u64,
    /// Subset of `row_count` stored in edges, including links carried by node edits.
    pub edge_row_count: u64,
}

/// Live-head marker for one scope — the poll target of the FE
/// live-growth seam (F1).
///
/// Counts visible HEAD rows without draining `nodes` or `edges`. The maximum
/// comes from all stored-open rows, including edges hidden by closed endpoints.
/// The FE can refetch the expensive `graph_view` only when this value moves.
/// Reading the database rather than a process-local `ingest_status` signal
/// picks up writes from any writer sharing it — an MCP/CLI ingest or a
/// GDD promotion running in a separate process.
///
/// All three fields together form a GROWTH token, NOT a general change token: a
/// forward ingest raises `max_snapshot` and (usually) the counts; an eviction
/// drops a count while leaving `max_snapshot`; an edges-only relationship write
/// moves `edge_count`/`max_snapshot` without touching `node_count`; a GDD
/// promotion bumps `max_snapshot`. What it CANNOT see is an enrichment-in-place
/// update: `hylla_submit_summary` writes a summary via `apply`'s
/// `ON CONFLICT ... DO UPDATE` at the SAME `snapshot_start`, mutating a node's
/// CONTENT while its open-row identity, count, and `snapshot_start` all stay put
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
    /// Greatest open-window `snapshot_start` across open nodes AND edges in
    /// scope (Snapshot domain — the Track V packed `i64`), or `0` for an
    /// empty scope. Advances on any forward ingest / GDD promotion.
    pub max_snapshot: i64,
}

/// The rows of one node kind a count read selected, and how many of them
/// carry an enrichment. [`Storage::node_counts`] answers one per kind present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeKindCount {
    /// The structural kind (e.g. `code.Function`).
    pub kind: String,
    /// Rows of this kind.
    pub nodes: u64,
    /// Rows of this kind whose enrichment is present.
    pub enriched: u64,
}

/// The edge rows a count read selected that share one label and one
/// confidence tier. [`Storage::edge_counts`] answers one per pair present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeLabelCount {
    /// [`Edge::label`]: the relation verb when present, else the family token.
    pub label: String,
    /// The tier every counted edge carries.
    pub confidence_tier: ConfidenceTier,
    /// Rows with this label and tier.
    pub edges: u64,
}

/// What a graph drawing reads of one node row: its identity, its kind and
/// name, and whether it carries an enrichment, never the row's body.
/// [`Storage::graph_nodes`] streams one per row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphNodeRow {
    /// The node's identity.
    pub id: NodeId,
    /// The structural kind (e.g. `code.Function`).
    pub kind: String,
    /// The display name.
    pub name: String,
    /// Whether the row's enrichment is present.
    pub enriched: bool,
}

/// What a graph drawing reads of one edge row: its two ends, its family and
/// its verb, never its provenance. [`Storage::graph_edges`] streams one per
/// row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GraphEdgeRow {
    /// The source node's identity.
    pub from: NodeId,
    /// The target node's identity.
    pub to: NodeId,
    /// The structural family.
    pub edge_family: EdgeFamily,
    /// The dependency verb; `Some` iff the family is `depends_on`.
    pub relation_kind: Option<String>,
}

/// What a reader that names nodes shows of each one: its id, kind, name and
/// veracity, never its body or JSON columns. [`Storage::node_labels_by_ids`]
/// streams one per row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NodeLabelRow {
    /// The node's identity.
    pub id: NodeId,
    /// The structural kind.
    pub kind: String,
    /// The display name.
    pub name: String,
    /// The stored external-fact weight, `None` when none is asserted.
    pub veracity: Option<f32>,
}

/// Receipt encoding understood by this version of the ingest pipeline.
///
/// Storage carries receipt bytes opaquely, but records the version beside
/// them so a newer/older ingest layer never guesses how to decode an unknown
/// payload.
///
/// MUST advance whenever the receipt's omission/outcome vocabulary grows: the
/// receipt's wire enums carry `#[serde(other)] Unknown`, and an older reader
/// meeting an unrecognised variant degrades the WHOLE embedding report to
/// `Unknown`, silently voiding every EMBEDDINGS-REQUIRED receipt in it. The
/// version-equality gate is what turns that fail-soft into a fail-loud reject.
pub const INGEST_RECEIPT_PAYLOAD_VERSION: u32 = 2;

/// Canonical lowercase SHA-256 digest used by the durable ingest checkpoint.
///
/// Construction accepts exactly 64 lowercase hexadecimal characters. The
/// private representation prevents an invalid spelling from crossing the
/// storage port through a struct literal.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IngestDigest(Box<str>);

impl IngestDigest {
    /// Validates and owns one canonical lowercase SHA-256 token.
    ///
    /// # Errors
    /// [`IngestDigestError::Invalid`] unless `value` is exactly 64 ASCII
    /// characters from `0-9a-f`.
    pub fn new(value: impl Into<String>) -> Result<Self, IngestDigestError> {
        let value = value.into();
        if value.len() != 64
            || !value
                .as_bytes()
                .iter()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
        {
            return Err(IngestDigestError::Invalid { value });
        }
        Ok(Self(value.into_boxed_str()))
    }

    /// Returns the canonical lowercase hexadecimal spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for IngestDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for IngestDigest {
    type Err = IngestDigestError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::new(value)
    }
}

impl TryFrom<String> for IngestDigest {
    type Error = IngestDigestError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

/// Durable state of the retained checkpoint for one artifact/branch.
///
/// Absence is the implicit pre-application state. There is deliberately no
/// persisted `reserved` state: structural rows, vectors, reports, and the
/// `Applied` row land in one transaction, so a crash before that commit leaves
/// nothing to recover or abandon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IngestCheckpointState {
    /// Structural and embedding effects plus their exact reports committed;
    /// the artifact head remains at `base_snapshot`.
    Applied,
    /// The exact final receipt and artifact head committed atomically.
    Finalized,
}

impl IngestCheckpointState {
    /// Stable database token used by the SQLite adapter.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Applied => "applied",
            Self::Finalized => "finalized",
        }
    }
}

impl fmt::Display for IngestCheckpointState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Fully hydrated durable checkpoint for one artifact/branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestCheckpoint {
    /// Artifact+branch owning the single retained row.
    pub artifact: ArtifactRef,
    /// Exact artifact head observed before candidate preparation; `None`
    /// denotes an absent artifact row.
    pub base_snapshot: Option<Snapshot>,
    /// Committed snapshot this ingest applies and later publishes.
    pub candidate_snapshot: Snapshot,
    /// Exact optional snapshot↔version publication intent retained with the
    /// candidate; storage carries it through replay before a later finalize
    /// partition publishes the mapping atomically with the artifact head.
    pub publication_mapping: Option<SnapshotVersion>,
    /// Logical pre-provider identity used for idempotent replay/conflict.
    pub request_digest: IngestDigest,
    /// Audit digest of the exact winning structural/vector database bytes.
    pub write_digest: IngestDigest,
    /// Current durable transition state.
    pub state: IngestCheckpointState,
    /// Encoding version for both opaque receipt payloads.
    pub payload_version: u32,
    /// Ingest-owned stable first-attempt report seed; storage never decodes it.
    pub receipt_seed: Vec<u8>,
    /// Exact report observed by the structural transaction body.
    pub apply_report: ApplyReport,
    /// Exact report observed by the embedding transaction body.
    pub embedding_report: EmbeddingApplyReport,
    /// Final ingest-owned receipt, present exactly in `Finalized`.
    pub result_receipt: Option<Vec<u8>>,
}

/// Complete candidate payload for the atomic structural+embedding transaction.
#[derive(Debug, Clone, PartialEq)]
pub struct IngestCandidateApply {
    /// Artifact+branch whose candidate is being applied.
    pub artifact: ArtifactRef,
    /// Exact artifact head expected inside the transaction.
    pub expected_base: Option<Snapshot>,
    /// Exact artifact mutation epoch pinned before graph planning or provider
    /// execution.
    ///
    /// Storage checks this only for a first physical application. A matching
    /// retained checkpoint replays its first winner regardless of the retry's
    /// current epoch.
    pub expected_mutation_epoch: u64,
    /// Committed snapshot carried by every candidate write.
    pub candidate: Snapshot,
    /// Optional snapshot↔version row intended for atomic head publication.
    ///
    /// Candidate application retains this exact intent but does not publish
    /// it; finalization owns that later transaction leg.
    pub publication_mapping: Option<SnapshotVersion>,
    /// Stable logical request identity, computed before provider execution.
    pub request_digest: IngestDigest,
    /// Audit identity of the exact structural/vector bytes offered.
    pub write_digest: IngestDigest,
    /// Complete structural graph mutation.
    pub changes: ChangeSet,
    /// Complete terminal embedding fanout; empty is explicitly vectorless.
    pub embeddings: Vec<EmbeddingWrite>,
    /// Opaque receipt encoding version.
    pub payload_version: u32,
    /// Ingest-owned stable first-attempt report seed.
    pub receipt_seed: Vec<u8>,
}

/// Result of candidate application or idempotent checkpoint replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestCandidateOutcome {
    /// Stored winner checkpoint and exact stored reports.
    pub checkpoint: IngestCheckpoint,
    /// `true` only for the call that physically committed candidate effects.
    pub newly_applied: bool,
}

/// Request to atomically publish the artifact head and final receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestFinalize {
    /// Artifact+branch whose applied candidate is being finalized.
    pub artifact: ArtifactRef,
    /// Committed candidate snapshot to publish.
    pub candidate: Snapshot,
    /// Exact optional mapping intent retained by candidate application.
    ///
    /// `None` is meaningful and must replay as `None`, never as a fabricated
    /// all-NULL mapping row.
    pub publication_mapping: Option<SnapshotVersion>,
    /// Logical identity that must match the retained checkpoint.
    pub request_digest: IngestDigest,
    /// Encoding version of `result_receipt`.
    pub payload_version: u32,
    /// Exact ingest-owned final report bytes; storage carries them opaquely.
    pub result_receipt: Vec<u8>,
    /// The artifact metadata's split label, published with the head: the
    /// plain-text split this ingest used, or `None`, which clears a label an
    /// earlier ingest left.
    pub split_label: Option<hylla_model::SplitLabel>,
    /// Whether this ingest was a declared structural-only ingest, published
    /// with the head so the artifact's label always describes its latest
    /// graph.
    pub structural_only: bool,
}

/// Result of finalization or idempotent finalized-receipt replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestFinalizeOutcome {
    /// Stored finalized checkpoint and exact winner receipt.
    pub checkpoint: IngestCheckpoint,
    /// `true` only for the call that atomically published head+receipt.
    pub newly_finalized: bool,
}

/// A receipt version validated by the Work decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkReceiptRoute {
    /// Receipt node identity.
    pub node_id: NodeId,
    /// Exact stored version covered by validation.
    pub snapshot_start: Snapshot,
    /// Validated receipt owner.
    pub recipient: String,
}

/// One stage a recipient reaches on a board item, in the order they happen.
/// The board graph keeps its own stage type; this is the storage port's,
/// since the port cannot depend on the board crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WorkReceiptStage {
    /// The item reached the recipient's session.
    Delivered,
    /// The recipient read the item.
    Received,
    /// The item was pushed to the recipient's phone.
    Pushed,
}

/// One stage time to record for one (item, recipient) pair on a Compact board
/// file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkReceiptStamp {
    /// The board item the receipt is for.
    pub item: NodeId,
    /// Who reached the stage. Never empty.
    pub recipient: String,
    /// Which stage was reached.
    pub stage: WorkReceiptStage,
    /// When, as RFC 3339 text. Stored and returned verbatim, because the phone
    /// receives this text. Never empty.
    pub at: String,
}

/// What one [`Storage::stamp_work_receipts`] call wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkReceiptStamped {
    /// The change number every row this call wrote now carries, or `None` when
    /// every stage was already recorded and nothing changed.
    pub seq: Option<Snapshot>,
    /// Per input stamp, in order: `true` when this call recorded its stage.
    pub written: Vec<bool>,
}

/// One (item, recipient) receipt row of a Compact board file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkReceiptRow {
    /// The board item.
    pub item: NodeId,
    /// The recipient.
    pub recipient: String,
    /// The first time the item was delivered, if it was.
    pub delivered_at: Option<String>,
    /// The first time the item was received, if it was.
    pub received_at: Option<String>,
    /// The first time the item was pushed, if it was.
    pub pushed_at: Option<String>,
    /// The change number of the row's latest stage: a committed band, part of
    /// the same rising sequence node and edge writes take.
    pub seq: Snapshot,
}

/// What [`Storage::work_changes_since`] found on the board after a cursor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkChanges {
    /// The scope's high-water mark, read before any change. The reader's next
    /// cursor is this, never the greatest number among `changes`.
    pub upto: Snapshot,
    /// Every change above the cursor, in (number, variant, ids) order. Empty
    /// when `overflow` is set.
    pub changes: Vec<WorkChange>,
    /// More than the caller's limit changed: `changes` is left empty and the
    /// reader does its full read instead.
    pub overflow: bool,
}

/// One fact [`Storage::work_changes_since`] reports. A reader folds these as
/// facts that only grow: reading one twice is harmless.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkChange {
    /// A node row that is not a receipt opened (`closed` false) or closed at
    /// `seq`. Identity only, no payload.
    Node {
        /// The node.
        id: NodeId,
        /// Its stored kind.
        kind: String,
        /// Where the row opened or closed.
        seq: Snapshot,
        /// Whether this is the row's close.
        closed: bool,
        /// An opened card, comment, question or answer version that names a
        /// recipient the reader goes by, or whose routing the storage cannot
        /// validate. Always false for a close and for every other kind.
        addressed: bool,
    },
    /// An edge row that is not `receipt_of` opened or closed at `seq`.
    /// Endpoints only.
    Edge {
        /// The edge's source.
        from: NodeId,
        /// The edge's target.
        to: NodeId,
        /// Its relation, `None` for an edge stored without one.
        relation: Option<String>,
        /// Where the row opened or closed.
        seq: Snapshot,
        /// Whether this is the row's close.
        closed: bool,
    },
    /// One stage a recipient the reader goes by reached on `item`. A stage
    /// once recorded never goes away.
    Receipt {
        /// The board item.
        item: NodeId,
        /// The recipient.
        recipient: String,
        /// The stage.
        stage: WorkReceiptStage,
        /// The stage's time, verbatim.
        at: String,
        /// The change number that carries it.
        seq: Snapshot,
    },
    /// A receipt the storage could not read, whoever it is for. The reader
    /// does its full read, whose decoder raises it as before.
    Unreadable {
        /// The receipt node, or the source of a `receipt_of` edge that has no
        /// receipt node.
        id: NodeId,
        /// Where it opened.
        seq: Snapshot,
    },
}

/// An item version whose routing metadata was validated by the Work decoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkAddressedRoute {
    /// Exact item identity.
    pub node_id: NodeId,
    /// Exact stored version covered by validation.
    pub snapshot_start: Snapshot,
    /// Compact encoded Work payload with its valid body string removed.
    pub validation_content: String,
    /// Recipients and recipient-add provenance names, deduplicated.
    pub recipients: Vec<String>,
}

/// Source generation and completeness of the derived receipt index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkReceiptProjectionState {
    /// Advances transactionally on graph mutations.
    pub generation: i64,
    /// True only when all receipt versions in this generation were validated.
    pub ready: bool,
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

    /// The board-file shape [`ensure_schema`](Self::ensure_schema) found, or
    /// `None` before it ran or for a store that decides none. The one answer
    /// every Legacy-or-Compact choice consults (see [`crate::board_format`]).
    ///
    /// A wrapper forwards this. The default `None` makes the board graph
    /// refuse to open over a wrapper that does not, rather than assume Legacy.
    fn board_format(&self) -> Option<crate::BoardFormat> {
        None
    }

    /// Inserts or updates the [`ArtifactMeta`] row for `r`.
    async fn upsert_artifact(&self, r: &ArtifactRef, m: &ArtifactMeta) -> Result<(), StorageError>;

    /// Reads the [`ArtifactMeta`] for `r`.
    ///
    /// # Errors
    /// Returns [`StorageError::ArtifactNotFound`] if no row exists — never a
    /// zero-value `ArtifactMeta`, matching the identity-triple round-trip
    /// contract this rebuild locks in.
    async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, StorageError>;

    /// Deletes the artifact's bookkeeping row and, in the same write, closes
    /// its open nodes, edges and vectors. The rows are closed, not erased: a
    /// read at an earlier snapshot still finds them.
    ///
    /// # Errors
    /// Returns [`StorageError::CasDrift`] with cause [`crate::CasDriftCause::WorkingBandClobber`]
    /// if deleting would overwrite a live edit. The artifact stays unchanged.
    async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError>;

    /// Lists every tracked artifact with its metadata in one call, so a
    /// caller (e.g. the FE artifact picker) never needs a
    /// list-then-N-lookups round trip.
    async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, StorageError>;

    /// Reads the single retained ingest checkpoint for `r`.
    ///
    /// Absence means no candidate effects are recoverable. Adapters that do
    /// not implement the durable protocol fail loudly rather than returning
    /// `None`, which would falsely authorize an unsafe fresh apply.
    async fn ingest_checkpoint(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<IngestCheckpoint>, StorageError> {
        let _ = r;
        Err(StorageError::IngestCheckpointUnsupported)
    }

    /// Whether unpublished ingest rows can affect the open vector index.
    /// Stores retaining older receipts should read the state without decoding them.
    async fn ingest_is_applied(&self, r: &ArtifactRef) -> Result<bool, StorageError> {
        Ok(self
            .ingest_checkpoint(r)
            .await?
            .is_some_and(|row| row.state == IngestCheckpointState::Applied))
    }

    /// Reads the durable artifact-scoped mutation epoch used to pin ingest
    /// planning against every ordinary graph/vector/working/head mutation.
    ///
    /// Adapters must implement this together with the complete checkpoint
    /// protocol. Returning a fabricated zero would silently reopen the
    /// pre-application planning race, so the default fails loudly.
    async fn artifact_mutation_epoch(&self, r: &ArtifactRef) -> Result<u64, StorageError> {
        let _ = r;
        Err(StorageError::IngestCheckpointUnsupported)
    }

    /// Atomically applies one candidate's structural rows, embedding outcomes,
    /// exact reports, and `Applied` checkpoint.
    ///
    /// A first application checks for GDD working rows inside its transaction,
    /// before any other check, and refuses with
    /// [`StorageError::IngestWorkingStateDrift`] when any exist, writing
    /// nothing and leaving the rows as found. The caller's
    /// earlier check holds no lock, so this is the one that cannot race.
    ///
    /// The default performs no writes and fails loudly.
    async fn apply_ingest_candidate(
        &self,
        request: IngestCandidateApply,
    ) -> Result<IngestCandidateOutcome, StorageError> {
        let _ = request;
        Err(StorageError::IngestCheckpointUnsupported)
    }

    /// Atomically publishes a matching applied candidate's final receipt and
    /// artifact head, or replays the exact retained finalized receipt.
    ///
    /// The default performs no writes and fails loudly until an adapter opts
    /// into the complete transaction.
    async fn finalize_ingest_candidate(
        &self,
        request: IngestFinalize,
    ) -> Result<IngestFinalizeOutcome, StorageError> {
        let _ = request;
        Err(StorageError::IngestCheckpointUnsupported)
    }

    /// OPERATOR ESCAPE: atomically destroys the retained checkpoint row for `r`
    /// at `candidate` in EITHER state, returning the destroyed checkpoint as the
    /// durable record of what was discarded. An `Applied` candidate's every
    /// never-published effect is inverted in the same transaction; a `Finalized`
    /// candidate keeps its published rows and head, so only the receipt slot
    /// goes.
    ///
    /// Exists because a stranded row blocks every ordinary artifact mutation —
    /// including `delete_artifact` — so the artifact would otherwise have no
    /// recovery path at all. `Finalized` is cleared rather than refused because a
    /// terminal row this build cannot decode
    /// ([`StorageError::IngestPayloadVersionUnsupported`]) wedges the artifact
    /// exactly the same way, and that refusal's remedy is this operation.
    ///
    /// EXPLICIT ONLY: no port operation calls this, and adapters must not run it
    /// as a fallback. `candidate` is an IDENTITY check, NOT a confirmation
    /// boundary — it must equal the retained candidate, and a `Finalized` one is
    /// the artifact's published head, readable from [`Storage::get_artifact`]
    /// without ever consulting the checkpoint. A caller wanting a genuine
    /// confirmation must build one ABOVE this port. Absence is refused so a
    /// no-op can never read as a successful rescue.
    ///
    /// Only NEVER-PUBLISHED work is discarded: head publication happens
    /// exclusively in finalization, so an `Applied` candidate is by construction
    /// invisible to every committed read. Callers that want an `Applied`
    /// candidate's work KEPT must finalize instead. Full artifact removal
    /// composes as abandon-then-`delete_artifact`; this op deliberately does not
    /// delete bookkeeping.
    ///
    /// The retained checkpoint slot itself does NOT survive: adapters keep one
    /// row per artifact/branch, so a candidate applied over an older terminal row
    /// already replaced it, and a successful abandon leaves
    /// [`Storage::ingest_checkpoint`] reporting `None`. Nothing in the protocol
    /// requires a retained terminal row afterwards — a fresh candidate is
    /// authorized by the exact head plus mutation epoch, which the escape bumps
    /// FORWARD so any planning token the dead ingest minted fails loud.
    ///
    /// # Errors
    /// - [`StorageError::IngestNothingToAbandon`] when no checkpoint is retained
    ///   (zero writes).
    /// - [`StorageError::IngestInProgress`] when the retained candidate differs
    ///   from `candidate` (zero writes).
    /// - [`StorageError::IngestCheckpointUnsupported`] from this DEFAULT.
    /// - Adapter-specific drift/corruption variants when durable state cannot be
    ///   inverted exactly; those roll the whole escape back.
    async fn abandon_ingest_candidate(
        &self,
        r: &ArtifactRef,
        candidate: Snapshot,
    ) -> Result<IngestCheckpoint, StorageError> {
        // Bind both args so the fail-loud default is a real signature match; an
        // adapter without the checkpoint protocol has nothing to abandon.
        let _ = (r, candidate);
        Err(StorageError::IngestCheckpointUnsupported)
    }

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
    /// A successful return is the adapter-confirmed current metadata at this
    /// operation's linearization point. Repeating the same candidate after losing
    /// a prior success acknowledgement is therefore idempotent; a concurrent
    /// higher advance may make the returned head higher than the caller's
    /// candidate. Conversely, a backend error after statement submission may
    /// leave the write outcome indeterminate. Callers must not infer zero effect
    /// from [`StorageError::Backend`]; they may safely retry the same candidate
    /// and inspect the successful result.
    ///
    /// A working-band `candidate` (`>= SCALE`, off a committed boundary) is a
    /// caller bug on EVERY impl — a head advance records committed identity only —
    /// and is rejected LOUD with [`StorageError::ArtifactAdvanceWorkingBand`], zero
    /// writes, so the backends can never diverge on it (F-D1 M1).
    ///
    /// # Errors
    /// - [`StorageError::ArtifactAdvanceWorkingBand`] on a working-band candidate.
    /// - [`StorageError::ArtifactAdvanceUnsupported`] from this DEFAULT (F-D1 M2).
    /// - [`StorageError::Backend`] on a backend failure (overriding adapters);
    ///   after submission, whether the monotonic advance landed may be
    ///   indeterminate.
    ///
    /// DEFAULT = a fail-loud [`StorageError::ArtifactAdvanceUnsupported`]. The old
    /// default INLINED a NON-ATOMIC `get`-check-`upsert` — which any inheriting
    /// wrapper (the hylla-mcp `StorageAdapter`/`CommittedOnlyReads`) silently
    /// shipped as a lost-update race under concurrency, the exact bug this op
    /// exists to close. Deleting the body forces every adapter to provide a REAL
    /// atomic monotonic advance (the embedded SQLite adapter's single-statement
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

    /// Records the first-owner-wins snapshot↔version mapping row for `r` (F4
    /// ruling). Written at ingest (V6) and `hylla_gdd_commit`
    /// (V3).
    ///
    /// An exact replay of every typed/byte field at the same
    /// `(artifact_id, branch, snapshot)` is idempotent: it succeeds with no
    /// write and no mutation-epoch advance. Any differing replay fails LOUD
    /// with [`StorageError::SnapshotVersionConflict`] and zero writes — never a
    /// silent overwrite, since a wrong version/hash silently replacing the
    /// durable mapping would poison the time-travel deps-context query that
    /// consumes it.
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

    /// When `snapshot` of `scope` was made; `None` when no row of `scope` has
    /// ever named it.
    ///
    /// # Errors
    /// [`StorageError::SnapshotTimesUnsupported`] from this DEFAULT, so an
    /// adapter keeping no times never answers "never made" for a snapshot
    /// that exists; [`StorageError::Backend`] on a backend failure.
    async fn snapshot_time(
        &self,
        scope: &Scope,
        snapshot: Snapshot,
    ) -> Result<Option<SnapshotTime>, StorageError> {
        let _ = (scope, snapshot);
        Err(StorageError::SnapshotTimesUnsupported)
    }

    /// The node, edge or embedding version row whose uuid is `uuid`, with when
    /// its window opened and closed; `None` when no row carries that uuid.
    ///
    /// # Errors
    /// [`StorageError::SnapshotTimesUnsupported`] from this DEFAULT;
    /// [`StorageError::Backend`] on a backend failure, including a row whose
    /// window names a snapshot with no time, which the store never writes.
    async fn row_window_times(&self, uuid: &str) -> Result<Option<RowWindowTimes>, StorageError> {
        let _ = uuid;
        Err(StorageError::SnapshotTimesUnsupported)
    }

    /// Every version row of node `id` in `scope`, oldest window first, each
    /// with its uuid and dated window. Empty when the node was never written.
    ///
    /// # Errors
    /// As [`Storage::row_window_times`].
    async fn node_windows(
        &self,
        scope: &Scope,
        id: &NodeId,
    ) -> Result<Vec<RowWindowTimes>, StorageError> {
        let _ = (scope, id);
        Err(StorageError::SnapshotTimesUnsupported)
    }

    /// Appends external-fact provenance rows — the DOI-keyed
    /// evidence `veracity` is derived FROM (the poisoning defense), NOT the
    /// score itself.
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
    ///   veracity score must ground on); the embedded SQLite adapter OVERRIDES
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
    /// NO implicit page cap (NO SILENT CAPS). Insertion order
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

    /// Records a DOI↔node binding — written at `--doi` doc ingest
    /// (OQ5), consumed by the Wt2c2 veracity match. Idempotent per `(doi,
    /// scope, node)`: re-binding the same pair is a no-op, never a conflict, so
    /// a paper re-ingested at the same DOI never fails on a benign repeat. A
    /// side-store write, never a graph write.
    ///
    /// # Errors
    /// - [`StorageError::ExternalFactsUnsupported`] from this DEFAULT — an
    ///   adapter that does not back the binding side-store inherits a fail-loud
    ///   reject; the embedded SQLite adapter OVERRIDES this with the real write.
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
    /// matching row, NO implicit cap). A DOI may bind multiple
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
    /// write. Per id an in-place UPSERT:
    /// `usage_count += 1`, `last_used_snapshot = max(existing, snapshot)`. NO
    /// version window opens/closes and NO history row is minted — activation
    /// is a live statistic, not time-travelled state — so this NEVER goes
    /// through [`Storage::apply`]/`ChangeSet` and NEVER perturbs a temporal
    /// read. A repeated id within one call counts once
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
    ///   a silent drop that would lose the usage signal; the embedded SQLite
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
    /// Order-independent; EVERY id in `ids` is read with NO implicit cap
    /// — the adapter drains all matches (batching internally as needed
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

    /// `Σ usage_count` over the WHOLE activation side-table — the UCB trial
    /// count `N` the rank blend explores against.
    ///
    /// A property of the CORPUS, never of a page. Summing the rows a query
    /// happened to return makes one node's exploration bonus differ between two
    /// queries that both returned it, and makes the served order of a shared
    /// pair a function of `k`.
    ///
    /// # Errors
    /// - [`StorageError::ActivationUnsupported`] from this DEFAULT — an adapter
    ///   with no side-table cannot answer, and a fabricated `0` would silently
    ///   zero every exploration bonus, so the read fails LOUD and the caller
    ///   ranks with no blend term missing rather than with one dropped.
    /// - [`StorageError::Backend`] on a backend failure, or a corrupt (negative)
    ///   stored sum.
    async fn total_retrievals(&self) -> Result<u64, StorageError> {
        Err(StorageError::ActivationUnsupported)
    }

    /// The SOLE write primitive: applies `cs` atomically — every node/edge
    /// upsert and every file eviction in the batch lands, or none of it
    /// does. Adapters validate the whole batch (see
    /// `ChangeSet::validate`/`StorageError::Validation`) before issuing any
    /// write.
    ///
    /// A batch carrying TWO+ rows for ONE node/edge identity is a deterministic
    /// caller bug: the ordered in-place upsert would clobber and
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
    /// close version: an identity the batch RE-OPENS (carries an
    /// OPEN window) is closed by its own upsert at the identity's new
    /// `snapshot_start`; an identity the batch RE-STATES with a PRE-CLOSED window
    /// `[c2,c3)` has its prior open window closed HERE at that restatement's OWN
    /// `snapshot_start` (c2) — ADJACENT (`[c1,c2)+[c2,c3)`), never the batch MAX
    /// (c5) that would overlap `[c1,c5)` with the upserted `[c2,c3)`; every other
    /// retired identity closes at the batch MAX. An eviction/restatement version
    /// not strictly forward of an open row is a LOUD reject, never a corrupt
    /// backward window.
    async fn apply(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError>;

    /// The compare-and-set variant of [`Storage::apply`],
    /// serving seven writers selected by [`CasExpectation::intent`]:
    ///
    /// - [`CasIntent::CreateGroup`] — the `Missing` create below, for every node
    ///   of the batch at once: each physically absent with no edge sourced at
    ///   it, every edge sourced at a batch node, and every target the batch does
    ///   not create open when the transaction runs (`TargetAbsent`). Each node
    ///   in its `anchors` must still match its anchor, as a `VeracityWrite`
    ///   anchor must, and its batch row advances it; an anchored node named in
    ///   its `moves` may also open or close edges of that one relation kind
    ///   (an open drifts when its identity is already open, a close when its
    ///   row is no longer open). All of the group lands or none of it.
    /// - [`CasIntent::InitializeContent`] — atomically initializes exactly one
    ///   target node's first non-blank content. The eviction-free one-node batch
    ///   must carry an open committed payload; under `Missing` it may also carry
    ///   open edges FROM the target at the target's `snapshot_start`, written in
    ///   the same transaction so the node and its links land together or not at
    ///   all, and drifting if any edge row (open or closed, any identity) is
    ///   already sourced at the target, or if an edge's `to` has no open row in
    ///   the batch scope when the transaction runs (`TargetAbsent`, naming that
    ///   `to`), so a link never lands on a node closed after the caller read it.
    ///   `Blank` stays edge-free. It lands
    ///   only when
    ///   its explicit [`InitializeContentExpected`] matches zero physical rows or
    ///   exactly one committed `None`/trim-blank open row at
    ///   `expect.expected_snapshot_start` (closed history may coexist only for
    ///   `Blank`). Existing enrichment, veracity, and `embedding_rejected` are
    ///   grafted when healing a blank row. State/lineage mismatch, existing
    ///   non-blank content, duplicate open rows, and working open rows fail with
    ///   `CasDrift`. Every `requires_open` node must have an open row in the
    ///   batch scope when the transaction runs (`TargetAbsent`, naming it).
    /// - [`CasIntent::Structural`] — the GDD graph-leg re-ingest. Applies `cs`
    ///   atomically ONLY if `expect.node_id`'s currently-open row still matches
    ///   `expect.expected_snapshot_start` AND the intent's `expected_region_hash`.
    ///   The open row's `veracity` is GRAFTED forward (a structural batch carries
    ///   no external-fact weight, so a stale-read batch never NULLs a durable
    ///   value). Working-band snapshots in `cs` are EXEMPT (the legitimate GDD
    ///   edit path).
    /// - [`CasIntent::VeracityWrite`] — the external-fact path. Gates a
    ///   PER-NODE anchor map: EVERY entry `{id → {snapshot_start,
    ///   content_hash}}` — the gated root AND every authoritative sibling — must
    ///   match its open row IN THE SAME transaction; any drifted OR absent
    ///   (evicted/never-ingested) anchored node fails LOUD. The caller's
    ///   `veracity` is KEPT for every anchored id (a multi-paper batch preserves
    ///   all named roots, MAJOR-3); an unnamed batch node grafts forward. Each
    ///   anchored node's batch row MUST ADVANCE its `snapshot_start` strictly past
    ///   the anchor — a same-version in-place veracity CAS is a reject.
    ///   A working-band snapshot in `cs` is REJECTED (a committed paper-root
    ///   write, MAJOR-2). Retry idempotency is a caller read-check-skip, never a
    ///   re-issued same-version write.
    /// - [`CasIntent::ConceptMutation`] — anchors exact live corpus
    ///   `concept.Concept` targets on open lineage + exact live alias inventory.
    ///   Artifact-scoped calls are eviction-free, node-free,
    ///   `depends_on/expresses`-edge-only, and every edge target must be
    ///   anchored. Corpus-scoped calls may touch only anchored concepts and
    ///   their expected aliases; no live/open alias may target a concept retiring
    ///   in the same mutation (closed alias rows may pair a coordinated close).
    ///   Every id in `retirements` must be anchored and have zero live
    ///   `expresses` edges across the entire database, not merely the
    ///   `ChangeSet.scope`. These guarantees apply to callers using this intent;
    ///   any caller choosing plain `apply` instead remains outside this CAS substrate.
    /// - [`CasIntent::EnrichmentSubmit`] — the atomic bottom-up summary submit.
    ///   The batch is artifact-scoped, eviction-free, edge-free, and carries
    ///   EXACTLY the one target node at `expect.expected_snapshot_start` with an
    ///   open committed window, so the write lands IN PLACE and advances no
    ///   window. The target's open row must still match that `snapshot_start`,
    ///   the intent's `expected_content_fingerprint`, and its
    ///   `expected_prior_enrichment` exactly; the live `contains` children of the
    ///   target in this scope must be SET-EQUAL to the `children` keys, each
    ///   still a single committed open row matching its own version, content
    ///   hash, and prior enrichment. The caller's enrichment must be
    ///   `Some(Enriched)` with `review_due == false` and `review_pass` exactly
    ///   one past the prior pass (overflow is a reject). A version holds one
    ///   summary of its own, so an accepted prior that is not `review_due` is a
    ///   reject whatever the pass. A `review_due` prior is a summary carried
    ///   onto the version, and one submit replaces it. The prior is therefore
    ///   none, an ineligible record or a carried summary, and a landed pass is
    ///   1, or one past that record's pass. ONLY that enrichment is
    ///   authoritative: every other field of the target is grafted from the
    ///   in-transaction open row, so a same-version structural/veracity/embed
    ///   change is never clobbered by the submitter's stale read.
    /// - [`CasIntent::Retire`] — closes exactly the anchored nodes, and edges
    ///   that touch them, in one write. Pre-transaction the batch must carry
    ///   one committed CLOSED row per anchor at its anchored `snapshot_start`,
    ///   one open row per create at the gated node's close, no row for an
    ///   absent identity, and nothing else; only closed edges each touching
    ///   an anchored node, none touching an absent or created identity; no
    ///   eviction, and no working-band snapshot. In the transaction every
    ///   anchor's open row must still match its `snapshot_start` and content
    ///   fingerprint, and every absent and created identity must have no row
    ///   at all; then, after the batch lands and before commit, no open edge
    ///   in the batch scope may still start or end at an anchored or created
    ///   node. Any failure is `AnchorDrift` naming the node, with zero writes.
    ///
    /// KNOWN WINDOWS (AF7 (f)/(g), trait-doc'd this unit — NOT
    /// closed here, no live caller hits them): a `Structural` CAS gates the SINGLE
    /// `expect.node_id` on `snapshot_start` + `region_hash`, so it is blind to
    /// (f) a SAME-`snapshot_start` locator drift that keeps `region_hash` but
    /// changes `file_hash`/offset (the `content_fingerprint` second anchor is wired
    /// to `VeracityWrite` only), and (g) writes every OTHER node in `cs`
    /// UNGATED — a re-ingest intersection batch grafts veracity/enrichment forward
    /// but overwrites a concurrently-applied committed sibling's STRUCTURAL fields
    /// with the batch's stale read. Both await a per-batch-node Structural anchor
    /// map (the `VeracityWrite` shape) or a documented single-anchor contract.
    ///
    /// The gate and the batch write run in ONE `BEGIN IMMEDIATE` transaction so
    /// no concurrent commit can slip between check and write (single-writer
    /// TOCTOU closure). Any drift fails LOUD with
    /// [`StorageError::CasDrift`] and writes nothing — never a silent no-op that
    /// would orphan an already-landed file edit. Adapters retry a bounded number
    /// of times on transient lock contention, each on a fresh transaction.
    ///
    /// Except for artifact-scoped `ConceptMutation` membership batches, `cs`
    /// must contain the node identified by `expect.node_id`.
    ///
    /// Enrichment channel: `hylla_submit_summary` production wiring follows in
    /// Unit B. Its `EnrichmentSubmit` CAS writes enrichment IN PLACE at an
    /// unchanged `snapshot_start`, onto a row with no summary of its own yet; it
    /// therefore carries exact target/content/prior and child-frontier anchors.
    /// The submitted enrichment is authoritative;
    /// every other target field is re-read from the currently-open row inside the
    /// SAME transaction, so stale state cannot revert a concurrent write.
    ///
    /// # Errors
    /// - [`StorageError::CasDrift`] — an anchored node has no open row, drifted
    ///   its `snapshot_start`/`region_hash`/`content_hash`, has multiple open rows
    ///   (corrupt lineage), a `VeracityWrite` batch row failed to ADVANCE past
    ///   its anchor, a concept target/alias inventory/membership
    ///   precondition drifted, an `EnrichmentSubmit` payload/frontier/target or
    ///   child drifted (including duplicate live containment identity), a
    ///   non-membership `cs` omits `expect.node_id`, or an `EnrichmentSubmit`
    ///   payload carries a GDD working-band snapshot on either window end. That
    ///   last case is a CLOBBER, not a mis-routed mint: a session moved the
    ///   target under a submit already in flight, and the submitter holds no
    ///   session authority — so the refusal carries the actionable
    ///   [`crate::REMEDY_MARKER`] tail rendering
    ///   [`crate::ClobberRemedy::EnrichmentSubmit`], which
    ///   [`StorageError::WorkingBandApply`] has no room for.
    /// - [`StorageError::WorkingBandApply`] — a `VeracityWrite` batch carries a
    ///   node/edge with a GDD working-band snapshot on either window end, or a
    ///   `Structural` batch carries a working-band EDGE. The two arms take
    ///   DIFFERENT rejectors, so `Structural` is not a carve-out inside the
    ///   `VeracityWrite` scan: on this door that whole-batch scan runs under
    ///   `VeracityWrite` and is not applied to `Structural` at all (plain
    ///   [`Storage::apply`] keeps it, which is why a working-band row has no
    ///   route in there). What `Structural` runs instead refuses a
    ///   working-band EDGE (an edge reaches the working band only through the
    ///   GDD edge leg, so one in a committed batch is a mis-routed write), and
    ///   refuses, as [`StorageError::CasDrift`], a caller NODE closed INTO the
    ///   band (`snapshot_end` working — minted only by the adapter's own close
    ///   legs or [`Storage::advance_working_set`]), a working-band node at
    ///   corpus scope (a band is artifact-keyed), and a band that is not the
    ///   artifact's session band. The NODE shape those four leave standing is the
    ///   legitimate in-session first-edit OPEN mint: a working-band node START,
    ///   `snapshot_end` `None`, artifact-scoped, at the session band. Its BATCH is
    ///   a separate question — the session-band rejector carries a further
    ///   self-advance arm that refuses a batch pairing such a mint with a
    ///   committed node or edge above the session band, since one atomic write
    ///   head-advancing past the mint would strand it un-promotable.
    ///   The variant carries the offending snapshot in its `snapshot_start`
    ///   field even when the END was the offender — the field names where the
    ///   value is reported, not which bound collided.
    /// - Every error [`Storage::apply`] can raise (validation, scope, forward-
    ///   only, backend).
    async fn apply_cas(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError>;

    /// [`CasIntent::EnrichmentSubmit`] together with the summary's own vector,
    /// in ONE transaction.
    ///
    /// A summary is ALWAYS embedded, which makes the text and
    /// its vector one decision rather than two calls: a submit that landed the
    /// summary and then lost the vector would leave the node permanently
    /// unsearchable by that summary, with no retry left — the ready frontier
    /// offers a summarized node no second time.
    ///
    /// The vector is anchored on the same `snapshot_start` and content
    /// fingerprint as the submit, which this intent writes IN PLACE, so the
    /// summary-facet gate sees the accepted summary within this transaction.
    ///
    /// DEFAULT REFUSES: an adapter that cannot do both atomically says so.
    ///
    /// # Errors
    /// [`StorageError::EnrichmentSubmitUnsupported`] from the default; from an
    /// override, every error [`Storage::apply_cas`] raises, plus the
    /// dimension/finiteness/vector-capability refusals of
    /// [`VectorIndex::apply_embedding_outcomes`].
    async fn apply_enrichment_submit(
        &self,
        changes: ChangeSet,
        expect: CasExpectation,
        summary_embedding: Vec<f32>,
    ) -> Result<ApplyReport, StorageError> {
        let _ = (changes, expect, summary_embedding);
        Err(StorageError::EnrichmentSubmitUnsupported)
    }

    /// A whole [`ConceptRefineWrite`] — corpus mutation plus N artifact
    /// membership scopes — in ONE transaction.
    ///
    /// [`Storage::apply_cas`] cannot express this: its batch is one
    /// [`hylla_model::ChangeSet`] and therefore one scope, and
    /// [`CasIntent::ConceptMutation`]'s `mint` widens that to exactly one extra
    /// corpus NODE, not to N artifact scopes. A refine lowered as N `apply_cas`
    /// calls can fail between them, which is the partial per-scope lowering the
    /// concept substrate forbids.
    ///
    /// Gating is [`CasIntent::ConceptMutation`]'s, with the retirement
    /// zero-member predicate moved AFTER the membership writes: the closes that
    /// empty the retiring concept are part of this same transaction.
    ///
    /// DEFAULT REFUSES: an adapter that cannot do all of it atomically says so
    /// rather than doing some of it.
    ///
    /// # Errors
    /// [`StorageError::ConceptRefineUnsupported`] from the default; from an
    /// override, every error [`Storage::apply_cas`] raises under
    /// [`CasIntent::ConceptMutation`], plus a refusal for a `memberships` entry
    /// that is corpus-scoped, a `corpus` batch that is artifact-scoped, or two
    /// entries naming the SAME artifact scope (one scope, one batch — a second
    /// batch would write twice at one scope with no defined order).
    async fn apply_concept_refine(
        &self,
        write: ConceptRefineWrite,
    ) -> Result<ApplyReport, StorageError> {
        let _ = write;
        Err(StorageError::ConceptRefineUnsupported)
    }

    /// [`Storage::apply_cas`] for a writer whose every write must land after
    /// everything its scope already recorded.
    ///
    /// Such a writer derives its snapshot from [`Storage::high_water`], read
    /// before the write. Two writers sharing one file can both read the same
    /// mark, and the slower one would then land below rows the faster one
    /// committed since, changing what a read pinned between them sees. So the
    /// write transaction reads the mark again, before the batch lands, and
    /// refuses unless every row the batch writes opens or closes strictly
    /// above it. The caller re-derives its snapshot and tries again.
    ///
    /// DEFAULT REFUSES: an adapter that cannot read the mark inside its write
    /// transaction cannot keep the promise.
    ///
    /// # Errors
    /// [`StorageError::ForwardWriteUnsupported`] from the default; from an
    /// override, every error [`Storage::apply_cas`] raises, plus
    /// [`StorageError::CasDrift`] with [`crate::CasDriftCause::StaleSnapshot`]
    /// naming the gated node when the batch lands at or below the mark.
    async fn apply_cas_forward(
        &self,
        cs: ChangeSet,
        expect: CasExpectation,
    ) -> Result<ApplyReport, StorageError> {
        let _ = (cs, expect);
        Err(StorageError::ForwardWriteUnsupported)
    }

    /// [`Storage::apply`] with the landing rule of
    /// [`Storage::apply_cas_forward`]: refused unless every row the batch
    /// writes opens or closes strictly above the scope's high-water mark as
    /// the write transaction reads it.
    ///
    /// DEFAULT REFUSES, for the same reason.
    ///
    /// # Errors
    /// [`StorageError::ForwardWriteUnsupported`] from the default; from an
    /// override, every error [`Storage::apply`] raises, plus
    /// [`StorageError::CasDrift`] with [`crate::CasDriftCause::StaleSnapshot`]
    /// naming the lowest-landing row (an edge by its source).
    async fn apply_forward(&self, cs: ChangeSet) -> Result<ApplyReport, StorageError> {
        let _ = cs;
        Err(StorageError::ForwardWriteUnsupported)
    }

    /// Advances a GDD working-band edit for one node IN PLACE (F5 substrate)
    /// — the primitive that keeps an in-progress edit session
    /// from minting a new committed snapshot (or ANY history row) per
    /// keystroke.
    ///
    /// Session identity is INFERRED FROM ROW STATE, never a session
    /// handle:
    /// - open row COMMITTED (`snapshot_start` on a band boundary) ⇒ FIRST edit:
    ///   the committed row is closed at `working(N,1)` and ONE new working row
    ///   is inserted at `working(N,1)` — the only history row an edit session
    ///   ever creates. Enrichment carries forward from the committed row.
    ///   `N` is the ARTIFACT SESSION BAND = `max(head, 1)` where `head` is the
    ///   artifact's committed HEAD band read IN-TXN
    ///   (authoritative source), NOT the edited row's OWN band — the row band is
    ///   ONLY the CAS anchor. After a prior commit advanced HEAD to `N+1`, a later
    ///   session's first edit of a not-yet-touched `committed(N)` row mints at the
    ///   CURRENT band, never re-minting the retired band into an uncommittable edit.
    /// - open row already WORKING ⇒ IN-PLACE advance: the open working row is
    ///   `UPDATE`d to `working(N, seq+1)` with the new fields; NO new row and
    ///   enrichment untouched (the band-wide "no per-edit history rows"
    ///   invariant).
    ///
    /// CAS (BOTH fields, never string-matched): the write proceeds ONLY if the
    /// open row still carries `expected_snapshot` AND its locator still anchors
    /// `expected_region_hash`. A stale snapshot or a drifted `region_hash` is a
    /// LOUD [`StorageError::WorkingAdvance`] carrying a typed
    /// [`crate::error::WorkingAdvanceConflict`] discriminant and ZERO writes —
    /// never the silent 0-row no-op an in-place `UPDATE ... WHERE
    /// snapshot_start = ?` would otherwise become.
    ///
    /// The new working snapshot is DERIVED (`working(N,1)` on first edit,
    /// `working(N, seq+1)` in place), not taken from `req.node.version`: the
    /// caller cannot supply a wrong band/seq, and seq exhaustion
    /// (`seq == SCALE-1`) fails LOUD via `Snapshot::working`'s range guard
    /// rather than silently wrapping into the next committed band.
    ///
    /// # Errors
    /// - [`StorageError::WorkingAdvance`] on CAS drift (stale seq / region_hash
    ///   mismatch on a located row / content_hash drift on a locator-less row /
    ///   no-or-multiple open rows).
    /// - [`StorageError::WorkingAdvanceUnsupported`] from this DEFAULT — an
    ///   adapter that does not back the GDD working band inherits a fail-loud
    ///   reject; the embedded SQLite adapter OVERRIDES this method with the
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
    /// (+ D3s-1a edges) — in ONE atomic transaction. Each
    /// [`WorkingSetOp`] is one of:
    /// - ADVANCE (per-node semantics exactly [`Storage::advance_working`] —
    ///   first edit closes committed + inserts one working row; in-place UPDATEs
    ///   the open working row);
    /// - CLOSE (a mid-session node deletion: the open row's window is closed at
    ///   `working(N, next seq)` with NO successor row, so the node is invisible
    ///   at HEAD but still resolvable at a prior committed `as_of`);
    /// - OPEN (a mid-session node create / move-dest);
    /// - EDGEOPEN (a mid-session relationship create / move-dest re-link,
    ///   D3s-1a — inserts the first working row for an edge identity with no
    ///   open row; MINT-ONLY, promote/reconcile land in D3s-2);
    /// - EDGECLOSE (a mid-session relationship delete, D3s-1a — closes an edge
    ///   identity's open working window with NO successor row).
    ///
    /// Edge legs anchor their CAS on [`edge_content_fingerprint`] (the
    /// locator-less `content_hash` idiom) rather than a node's
    /// `region_hash`. A mixed fold of node + edge legs commits together or not
    /// at all.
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
    ///   identity appears twice in `ops` (ambiguous double-op), or
    ///   [`StorageError::WorkingEdgeAdvance`] with
    ///   [`crate::error::WorkingEdgeConflict::DuplicateEdge`] for a repeated edge
    ///   identity.
    /// - [`StorageError::WorkingAdvance`]/[`StorageError::WorkingEdgeAdvance`]/
    ///   [`StorageError::Validation`] for any op's CAS drift or invalid fields —
    ///   zero writes for the whole set. An OPEN/EDGEOPEN whose band is not the
    ///   artifact's session band `max(head_committed_band, 1)` rejects with the
    ///   `SessionBandMismatch` discriminant (retired band P3 /
    ///   future-leapfrog band P7).
    /// - [`StorageError::WorkingAdvanceUnsupported`] from this DEFAULT — the
    ///   embedded SQLite adapter OVERRIDES this with the real batch primitive.
    async fn advance_working_set(
        &self,
        _ops: Vec<WorkingSetOp>,
    ) -> Result<Vec<WorkingAdvanceReport>, StorageError> {
        Err(StorageError::WorkingAdvanceUnsupported)
    }

    /// The highest WORKING sub-sequence any row of node `id` (OPEN **or**
    /// CLOSED, counting BOTH `snapshot_start` AND `snapshot_end`) already occupies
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
    /// reuses a `snapshot_start` a closed row already occupies via the
    /// `ON CONFLICT(...,snapshot_start) DO UPDATE` upsert. Both are the V2b-F1
    /// overlapping-window bug.
    ///
    /// Counts `snapshot_end` too: a mid-session delete/move CLOSES its row at
    /// `working(band, k)`, so seq `k` is consumed even though no row STARTS
    /// there — a recreate must land strictly above it.
    ///
    /// # Errors
    /// [`StorageError::WorkingAdvanceUnsupported`] from this DEFAULT — an
    /// adapter that does not back the GDD working band cannot answer; the
    /// embedded SQLite adapter OVERRIDES this with the real read.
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
    ///   (`snapshot_start ∈ (N*SCALE, (N+1)*SCALE)`, `snapshot_end IS NULL`) to
    ///   `committed(N+1)` — the edits and session-created nodes become the new
    ///   committed HEAD. No new PK collision: band `N+1` is a fresh, never-yet-
    ///   written committed band.
    /// - DELETE the band's CLOSED working residue
    ///   (`snapshot_start` in the band, `snapshot_end IS NOT NULL`) — a
    ///   create-then-delete / edit-then-delete node that never reached commit
    ///   does NOT persist.
    /// - RE-STAMP FORWARD every PRE-SESSION close
    ///   (band-0 extension): a committed row a first-edit closed INTO the band —
    ///   `snapshot_start` on a committed boundary (`committed(≤N)`) OR a legacy
    ///   BAND-0 RAW original (`< SCALE`, e.g. `Snapshot::new(7)`), i.e. the
    ///   COMPLEMENT of a working band; `snapshot_end` a working snapshot in the
    ///   band — has its `snapshot_end` re-stamped to `committed(N+1)`. It stays
    ///   durable history (an `as_of committed(N)` read still resolves the
    ///   pre-session node) but now closes at the committed boundary, NOT mid-band
    ///   — the "pre-session rows close at (N+1)*SCALE" mandate,
    ///   without which reconcile/abandon's reopen predicate would RESURRECT the
    ///   pre-edit row.
    /// - RECORD the write-once `snapshot_versions` mapping at `committed(N+1)`
    ///   (`version`/`label`/`git_hash`), the same fail-loud key
    ///   [`Storage::record_snapshot_version`] enforces.
    /// - ADVANCE the artifact's `latest_version` bookkeeping (via
    ///   [`Storage::get_artifact`]) to `committed(N+1)` in the SAME atomic step
    ///   (head-band unify): that column is the caller-side band-PREDICTION
    ///   source (e.g. MCP `next_working`), while the derived committed head this
    ///   promote already moves is storage's band-ENFORCEMENT source. Advancing
    ///   the column here keeps the two from DIVERGING — otherwise the next
    ///   session predicts the RETIRED band `N` while `advance_working` enforces
    ///   `N+1` (a session-band mismatch). Band-monotone (a concurrent structural
    ///   ingest that already raised the column to a higher committed band is
    ///   never regressed); a rolled-back promote leaves it UNADVANCED.
    ///
    /// [`PromoteReport::other_working_bands`] surfaces any OTHER live working
    /// band co-resident at commit time — a promote commits ONE
    /// band, so a second is never silently swept.
    ///
    /// The band MUST be a real GDD working band (`N >= 1`); `band < 1` is a typed
    /// reject (band 0 addresses legacy raw committed content).
    ///
    /// A SECOND promote of the same band is a typed
    /// [`StorageError::SnapshotVersionConflict`] with ZERO writes: after the
    /// first promote the band has no open working rows and no residue, but the
    /// mapping row already exists — the write-once mapping IS the double-commit
    /// guard (never a silent no-op that would re-open the retired band).
    ///
    /// EDGE legs (D3s-2, LANDED): edges carry a working band too — the GDD edge
    /// leg [`Storage::advance_working_set`] mints working edge rows (`EdgeOpen`)
    /// and closes them (`EdgeClose`), and this promote re-stamps open working
    /// edges to `committed(N+1)` and deletes closed working-edge residue in the
    /// SAME transaction. Edges are mint-only, so no committed edge is ever closed
    /// INTO the band; the pre-session-close re-stamp is a node-only reality (the
    /// edge leg mirrors it defensively, matching zero rows today).
    ///
    /// # Errors
    /// - [`StorageError::PromoteBandInvalid`] if `band < 1` (not a GDD working
    ///   band) — zero writes.
    /// - [`StorageError::SnapshotVersionConflict`] on EITHER (a) band `N+1`'s
    ///   mapping already recorded (double-commit), OR (b) the FORWARD-GUARD reject:
    ///   `committed(N+1)` is not STRICTLY forward of the
    ///   artifact's committed HEAD band (a foreign/earlier ingest or a
    ///   mis-sequenced promote already occupies `committed(N+1)`), which would
    ///   RETROACTIVELY REWRITE existing committed truth. Both carry
    ///   `committed(N+1)` and write ZERO rows. HEAD is read from the SAME
    ///   authoritative source first-edit derive uses, so the
    ///   session band and the forward definition never diverge.
    /// - [`StorageError::WorkingAdvanceUnsupported`] from this DEFAULT — an
    ///   adapter that does not back the GDD working band inherits a fail-loud
    ///   reject; the embedded SQLite adapter OVERRIDES this with the real
    ///   atomic primitive.
    /// - [`StorageError::Backend`] on a backend or `committed(N+1)` band
    ///   overflow (fail-loud, never a silent wrap).
    async fn promote_working(&self, _req: PromoteWorking) -> Result<PromoteReport, StorageError> {
        Err(StorageError::WorkingAdvanceUnsupported)
    }

    /// DESTROYS every GDD working-band row for `r`: re-opens any committed row
    /// a first-edit closed into the working band, deletes every working row,
    /// and REPORTS the exact counts (see [`ReconcileReport`] — NO SILENT CAP).
    ///
    /// **Ingest never calls this.** No row records whether its
    /// session is alive, so a sweep cannot tell a crashed session from an
    /// agent mid-edit; ingest refuses on working rows instead, up front and
    /// again inside [`Self::apply_ingest_candidate`]'s transaction. Discarding
    /// a live session is an explicit user act ([`Self::abandon_working_band`]).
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
    /// missing capability). The embedded SQLite adapter OVERRIDES this with the
    /// real row surgery.
    ///
    /// # Errors
    /// - [`StorageError::Validation`] (via [`ArtifactRef::validate`], typed
    ///   `InvalidScope(EmptyArtifactId/EmptyBranch)`) on an empty-field `r` —
    ///   checked HERE so the empty-key reject is UNIFORM at
    ///   the port for EVERY adapter (a phantom ArtifactRef never rides a
    ///   sweep as a silent no-op). The adapter's override repeats it
    ///   before its `BEGIN IMMEDIATE`; the port double inherits it here.
    async fn reconcile_working_band(
        &self,
        r: &ArtifactRef,
        _head_band: i64,
    ) -> Result<ReconcileReport, StorageError> {
        r.validate().map_err(|e| {
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        Ok(ReconcileReport::empty())
    }

    /// Explicitly ABANDONS a GDD edit session for `r`: discards ALL working-band
    /// rows (nodes AND edges) and restores committed HEAD, atomically — the
    /// caller-initiated counterpart of [`Self::reconcile_working_band`] (the
    /// crash-recovery pre-ingest sweep). Same row surgery, keyed purely on
    /// `(artifact, branch)` with NO band-ahead scan (an abandon discards the
    /// live band a session holds, not stranded residue), reporting node vs edge
    /// counts SEPARATELY via [`AbandonReport`]. What `hylla_gdd` abort drives.
    ///
    /// Three effects, atomic: re-open the first-edit-closed committed originals
    /// (restore HEAD), delete every working NODE row, delete every working EDGE
    /// row. Idempotent: a second abandon with no live band is
    /// [`AbandonReport::is_clean`].
    ///
    /// # Errors
    /// - [`StorageError::WorkingAdvanceUnsupported`] from this DEFAULT — an
    ///   adapter that does not back the GDD working band inherits a fail-loud
    ///   reject (mirrors [`Self::promote_working`]); the embedded SQLite adapter
    ///   OVERRIDES this with the real atomic row surgery.
    /// - [`StorageError::Backend`] on a backend failure — zero writes.
    async fn abandon_working_band(&self, _r: &ArtifactRef) -> Result<AbandonReport, StorageError> {
        Err(StorageError::WorkingAdvanceUnsupported)
    }

    /// Does `scope` have an open edge stored in this GDD working band, even if
    /// an endpoint is no longer visible? With a baseline, count only links whose
    /// identity or payload differs from the stored edge at that snapshot. A new
    /// row binding for the same logical link is not a file-revert delta.
    ///
    /// # Errors
    /// Returns [`StorageError::WorkingAdvanceUnsupported`] without working-band support.
    async fn has_open_working_edge(
        &self,
        _scope: &Scope,
        _band: i64,
        _baseline: Option<Snapshot>,
    ) -> Result<bool, StorageError> {
        Err(StorageError::WorkingAdvanceUnsupported)
    }

    /// Reads `r`'s LIVE GDD working-band state ([`WorkingBandState`]) — the cheap
    /// SELECT the MCP first-write gate consults to distinguish a crashed session's
    /// STRANDED band from a genuinely fresh one (the crash-recovery SESSION half,
    /// the universal crash-recovery rule). `Ok(None)` = no working rows exist for
    /// `(artifact, branch)` (a fresh band, or a cleanly committed/abandoned one).
    ///
    /// A pure READ, so — like [`Self::reconcile_working_band`] — the DEFAULT is
    /// `Ok(None)` (a working-band-less adapter has no working rows, so "none" is
    /// the truthful answer, NOT the fail-loud `Unsupported` the working-band WRITE
    /// methods return). The embedded SQLite adapter OVERRIDES this with the real
    /// aggregate read.
    ///
    /// # Errors
    /// - [`StorageError::Validation`] (via [`ArtifactRef::validate`]) on an
    ///   empty-field `r` — the same phantom-key reject the sibling ArtifactRef-keyed
    ///   band methods hoist to the port.
    async fn working_band_state(
        &self,
        r: &ArtifactRef,
    ) -> Result<Option<WorkingBandState>, StorageError> {
        r.validate().map_err(|e| {
            StorageError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        Ok(None)
    }

    /// Reads one node by id within `scope`.
    ///
    /// # Errors
    /// Returns [`StorageError::NodeNotFound`] if no row matches — never a
    /// default-constructed node.
    async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError>;

    /// Streams request question identities with no answer at the pin, without bodies.
    fn work_pending_request_ids(
        &self,
        _scope: Scope,
        _at: Snapshot,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        Box::pin(futures::stream::once(async {
            Err(StorageError::WorkBoardReadUnsupported)
        }))
    }

    /// Streams addressed identities and recipient-add provenance at a pin without bodies.
    fn work_addressed_ids(
        &self,
        _scope: Scope,
        _at: Snapshot,
        _recipients: Vec<String>,
    ) -> BoxStream<'_, Result<NodeId, StorageError>> {
        Box::pin(futures::stream::once(async {
            Err(StorageError::WorkBoardReadUnsupported)
        }))
    }

    /// Reads recipient-removal records on one card's pinned thread, without discussion bodies.
    ///
    /// # Errors
    /// Invalid stored records, storage failure or unsupported projection.
    async fn work_recipient_removals(
        &self,
        _scope: &Scope,
        _card: &NodeId,
        _at: Snapshot,
    ) -> Result<Vec<Vec<String>>, StorageError> {
        Err(StorageError::WorkBoardReadUnsupported)
    }

    /// Reads compact card ordering facts of the selected cards alone, at one pin, with
    /// activity grouped per card.
    ///
    /// # Errors
    /// A selected row that cannot be read, storage failure or an adapter without
    /// the compact projection.
    async fn work_card_facts_of(
        &self,
        _scope: &Scope,
        _cards: &WorkCardSelection,
        _at: Snapshot,
    ) -> Result<Vec<WorkCardFacts>, StorageError> {
        Err(StorageError::WorkBoardReadUnsupported)
    }

    /// What each open card of `columns` gives that column's order at one pin, in id
    /// order: the cards [`WorkCardSelection::Columns`] selects, with no key, no
    /// creation time and no check of a row that order does not read. An adapter that
    /// can read less than the whole facts overrides it; this body reads them.
    ///
    /// # Errors
    /// A card of these columns whose order fields cannot be read, a missing thread
    /// endpoint, storage failure or an adapter without the work board reads.
    async fn work_card_orders_in(
        &self,
        scope: &Scope,
        columns: &[String],
        at: Snapshot,
    ) -> Result<Vec<WorkCardOrder>, StorageError> {
        let facts = self
            .work_card_facts_of(scope, &WorkCardSelection::Columns(columns.to_vec()), at)
            .await?;
        Ok(facts.iter().map(WorkCardOrder::from).collect())
    }

    /// Where every card of `scope` sits at `at`, and its title, in id order, in
    /// one read of each card's own row that walks no thread.
    ///
    /// # Errors
    /// A card row whose place cannot be read, storage failure or an adapter
    /// without the work board reads.
    async fn work_card_places(
        &self,
        _scope: &Scope,
        _at: Snapshot,
    ) -> Result<Vec<WorkCardPlace>, StorageError> {
        Err(StorageError::WorkBoardReadUnsupported)
    }

    /// Reads one identity at a temporal pin without hydrating unrelated payloads.
    ///
    /// # Errors
    /// Missing identity at the pin, storage failure, or an unsupported adapter.
    async fn get_node_at(
        &self,
        _scope: &Scope,
        _id: &NodeId,
        _at: Snapshot,
    ) -> Result<Node, StorageError> {
        Err(StorageError::NodeIdentityReadUnsupported)
    }

    /// Reads exactly the requested identity/pin pairs, preserving input order and duplicates.
    /// Each pair retains its own read error; a failed batch never returns partial success.
    async fn get_node_pairs(
        &self,
        _scope: &Scope,
        _pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<Result<Node, StorageError>>, StorageError> {
        Err(StorageError::NodeIdentityReadUnsupported)
    }

    /// Streams pinned identities as a set; absent identities are omitted.
    fn nodes_by_ids_at(
        &self,
        _scope: &Scope,
        _ids: &[NodeId],
        _at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        Box::pin(futures::stream::once(async {
            Err(StorageError::NodeIdentityReadUnsupported)
        }))
    }

    /// Streams every committed version of `ids` opened at or before `at`, closed or
    /// open, in id then `snapshot_start` order; absent identities are omitted. This is
    /// the read for what became of a few named nodes, which never pays for the rest of
    /// the history.
    fn node_versions_by_ids_at(
        &self,
        _scope: &Scope,
        _ids: &[NodeId],
        _at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        Box::pin(futures::stream::once(async {
            Err(StorageError::NodeIdentityReadUnsupported)
        }))
    }

    /// Validation-only work rows may omit valid body/title text, never other metadata.
    /// These rows must not enter rendering views or decoded caches.
    fn work_validation_nodes_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        self.nodes_by_ids_at(scope, ids, at)
    }

    /// Streams pinned incident edges for an identity set. `incoming` selects targets.
    ///
    /// Order: outgoing edges (`incoming` false) stream by source, then target,
    /// edge family and relation kind; incoming edges by target, then source,
    /// edge family and relation kind. Identities compare as their bytes. A
    /// `kinds` filter keeps that order, so the first edge of a kind among one
    /// identity's edges of every kind is the first a read of that kind alone
    /// streams: a caller may take an identity's first edge of a kind as the one
    /// it names, and from either read.
    fn edges_by_ids_at(
        &self,
        _scope: &Scope,
        _ids: &[NodeId],
        _incoming: bool,
        _kinds: &[String],
        _at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        Box::pin(futures::stream::once(async {
            Err(StorageError::WorkBoardReadUnsupported)
        }))
    }

    /// Streams the label of each of `ids` that `snapshot` selects in `scope`: the
    /// rows [`Storage::nodes`] streams for that scope and snapshot, narrowed to
    /// `ids`, with only the id, kind, name and veracity of each. `None` is HEAD.
    /// An id with no such row is omitted; a repeated id is read once.
    ///
    /// The working band is the store's own rule, the one [`Storage::nodes`]
    /// applies, so a caller holds no copy of it.
    ///
    /// The DEFAULT fails loud with [`StorageError::NodeIdentityReadUnsupported`],
    /// never an empty answer, which would read as "none of these nodes exist".
    fn node_labels_by_ids(
        &self,
        _scope: &Scope,
        _ids: &[NodeId],
        _snapshot: Option<hylla_model::SnapshotPredicate>,
    ) -> BoxStream<'_, Result<NodeLabelRow, StorageError>> {
        Box::pin(futures::stream::once(async {
            Err(StorageError::NodeIdentityReadUnsupported)
        }))
    }

    /// Atomically admits durable pending work, coalesced by artifact, branch and
    /// resolved non-secret declaration identity within this adapter's store.
    /// Repeated and concurrent admissions return the same persisted job UUID.
    /// Requires Work schema initialization; never launches a worker or marks coverage ready.
    async fn admit_work_embedding_job(
        &self,
        _scope: &ArtifactRef,
        _declaration: &crate::WorkEmbeddingDeclarationId,
    ) -> Result<crate::WorkEmbeddingJob, StorageError> {
        Err(StorageError::WorkEmbeddingJobUnsupported)
    }

    /// Claims unowned or expired pending intent. Every claim advances the epoch,
    /// including an expired claim by the same owner. Active owners must renew with
    /// their current token instead of claiming again.
    async fn claim_work_embedding_job(
        &self,
        _job_uuid: &str,
        _owner_uuid: &str,
        _lease: crate::WorkEmbeddingJobLease,
    ) -> Result<crate::WorkEmbeddingJobFence, StorageError> {
        Err(StorageError::WorkEmbeddingJobUnsupported)
    }

    /// Renews a live exact token with a strictly later expiry and a new epoch.
    /// Old tokens cease to authorize work, even for the same owner.
    async fn renew_work_embedding_job(
        &self,
        _fence: &crate::WorkEmbeddingJobFence,
        _lease: crate::WorkEmbeddingJobLease,
    ) -> Result<crate::WorkEmbeddingJobFence, StorageError> {
        Err(StorageError::WorkEmbeddingJobUnsupported)
    }

    /// Checks an exact live ownership token at the adapter's write lock.
    /// This check alone cannot authorize a later write: a future checkpoint or
    /// publication operation must repeat it inside its own write transaction.
    async fn validate_work_embedding_job_fence(
        &self,
        _fence: &crate::WorkEmbeddingJobFence,
        _now_ms: i64,
    ) -> Result<(), StorageError> {
        Err(StorageError::WorkEmbeddingJobUnsupported)
    }

    /// Checkpoints accepted provider outcomes without publishing vectors. The exact live
    /// fence is checked inside the checkpoint transaction, including on retries.
    async fn checkpoint_work_embedding_result(
        &self,
        _fence: &crate::WorkEmbeddingJobFence,
        _batch: crate::WorkEmbeddingAcceptedBatch,
        _now_ms: i64,
    ) -> Result<crate::WorkEmbeddingJobResult, StorageError> {
        Err(StorageError::WorkEmbeddingJobUnsupported)
    }

    /// Publishes a durable accepted attempt atomically with its terminal state.
    /// The captured declaration must match admission; callers still owe a paired
    /// settings-freshness bridge. Content anchors do not authorize summary writes.
    async fn publish_work_embedding_accepted_attempt(
        &self,
        _fence: &crate::WorkEmbeddingJobFence,
        _attempt_uuid: &str,
        _scope: &ArtifactRef,
        _declaration: &crate::WorkEmbeddingDeclarationId,
        _now_ms: i64,
    ) -> Result<crate::WorkEmbeddingJobResult, StorageError> {
        Err(StorageError::WorkEmbeddingJobUnsupported)
    }

    /// Internal recovery only. Requires the job's current live fence, not the owner
    /// that originally accepted the batch. Never expose payloads in public status.
    async fn work_embedding_result(
        &self,
        _fence: &crate::WorkEmbeddingJobFence,
        _attempt_uuid: &str,
        _now_ms: i64,
    ) -> Result<Option<crate::WorkEmbeddingJobResult>, StorageError> {
        Err(StorageError::WorkEmbeddingJobUnsupported)
    }

    /// Initializes derived receipt storage only for a Work store.
    async fn ensure_work_receipt_schema(&self) -> Result<(), StorageError> {
        Err(StorageError::WorkReceiptProjectionUnsupported)
    }

    /// Reads the generation guarding Work's validated receipt projection.
    async fn work_receipt_projection_state(
        &self,
        _scope: &Scope,
    ) -> Result<WorkReceiptProjectionState, StorageError> {
        Err(StorageError::WorkReceiptProjectionUnsupported)
    }

    /// Publishes a complete validated index only if the source generation still matches.
    /// A stale generation returns false without changing the index or readiness.
    async fn publish_work_receipt_routes(
        &self,
        _scope: &Scope,
        _generation: i64,
        _routes: &[WorkReceiptRoute],
    ) -> Result<bool, StorageError> {
        Err(StorageError::WorkReceiptProjectionUnsupported)
    }

    /// Publishes complete addressed metadata against its source generation.
    async fn publish_work_addressed_routes(
        &self,
        _scope: &Scope,
        _generation: i64,
        _routes: &[WorkAddressedRoute],
    ) -> Result<bool, StorageError> {
        Err(StorageError::WorkReceiptProjectionUnsupported)
    }

    /// Commits a Work forward CAS and decoded addressed metadata atomically.
    async fn apply_work_addressed_forward(
        &self,
        _cs: ChangeSet,
        _expect: CasExpectation,
        _routes: &[WorkAddressedRoute],
    ) -> Result<ApplyReport, StorageError> {
        Err(StorageError::WorkReceiptProjectionUnsupported)
    }

    /// Reads the addressed-metadata source generation and readiness.
    async fn work_addressed_projection_state(
        &self,
        _scope: &Scope,
    ) -> Result<WorkReceiptProjectionState, StorageError> {
        Err(StorageError::WorkReceiptProjectionUnsupported)
    }

    /// Commits a forward CAS and its validated receipt routes in one transaction.
    /// Incomplete prior projections stay incomplete; this never blesses unrelated rows.
    async fn apply_work_receipts_forward(
        &self,
        _cs: ChangeSet,
        _expect: CasExpectation,
        _routes: &[WorkReceiptRoute],
    ) -> Result<ApplyReport, StorageError> {
        Err(StorageError::WorkReceiptProjectionUnsupported)
    }

    /// Recipient receipt edges retain ambiguous routing for validation at the pin.
    fn work_receipt_edges_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        _recipients: &[String],
        at: Snapshot,
    ) -> BoxStream<'_, Result<Edge, StorageError>> {
        self.edges_by_ids_at(scope, ids, true, &["receipt_of".into()], at)
    }

    /// Records each stamp's stage time on a Compact board file, keeping the
    /// first time each stage was recorded. Every row the call writes takes
    /// one new change number above the scope's high-water mark, so the mark
    /// moves and a waiting reader wakes. A call that writes nothing takes no
    /// number.
    ///
    /// # Errors
    /// [`StorageError::CompactOnly`] on a Legacy or corpus file, before any
    /// statement; [`StorageError::BoardFormatUnreported`] before a schema open
    /// read the format; [`StorageError::WorkReceiptsNeedArtifactScope`] for the
    /// corpus scope; [`StorageError::WorkReceiptStampInvalid`] for a stamp with
    /// an empty recipient or time. The default is
    /// [`StorageError::CompactReceiptsUnsupported`]: a wrapper forwards this.
    async fn stamp_work_receipts(
        &self,
        _scope: &Scope,
        _stamps: &[WorkReceiptStamp],
    ) -> Result<WorkReceiptStamped, StorageError> {
        Err(StorageError::CompactReceiptsUnsupported {
            method: "stamp_work_receipts",
        })
    }

    /// Streams every receipt row of `items` on a Compact board file, ordered
    /// by (item, recipient). Errors as
    /// [`stamp_work_receipts`](Self::stamp_work_receipts).
    fn work_receipts_of_items(
        &self,
        _scope: &Scope,
        _items: &[NodeId],
    ) -> BoxStream<'_, Result<WorkReceiptRow, StorageError>> {
        Box::pin(futures::stream::once(async {
            Err(StorageError::CompactReceiptsUnsupported {
                method: "work_receipts_of_items",
            })
        }))
    }

    /// Streams every receipt row of `recipients` on a Compact board file,
    /// ordered by (recipient, item). Errors as
    /// [`stamp_work_receipts`](Self::stamp_work_receipts).
    fn work_receipts_of_recipients(
        &self,
        _scope: &Scope,
        _recipients: &[String],
    ) -> BoxStream<'_, Result<WorkReceiptRow, StorageError>> {
        Box::pin(futures::stream::once(async {
            Err(StorageError::CompactReceiptsUnsupported {
                method: "work_receipts_of_recipients",
            })
        }))
    }

    /// Streams every receipt row whose change number is above `since`, ordered
    /// by (number, item, recipient). Errors as
    /// [`stamp_work_receipts`](Self::stamp_work_receipts).
    ///
    /// There is no upper bound. A row keeps one number, its latest stage's, so
    /// a reader pinned between two stages that kept only rows at or below its
    /// pin would lose the earlier stage and could deliver it twice. A reader
    /// folds rows as monotone facts instead: a stage once recorded never goes
    /// away.
    fn work_receipts_changed_since(
        &self,
        _scope: &Scope,
        _since: Snapshot,
    ) -> BoxStream<'_, Result<WorkReceiptRow, StorageError>> {
        Box::pin(futures::stream::once(async {
            Err(StorageError::CompactReceiptsUnsupported {
                method: "work_receipts_changed_since",
            })
        }))
    }

    /// What changed on the board in `scope` after `since`, for a reader going
    /// by `recipients`, on either board-file format.
    ///
    /// `upto` is the high-water mark, read first, in the same read snapshot as
    /// every change. Each change above `since` is returned, with no upper
    /// bound, and the reader's next cursor is `upto`. A row numbered at or
    /// below `upto` was committed before the read, because every board write
    /// lands above the mark it reads inside its own write transaction.
    ///
    /// Receipt nodes and `receipt_of` edges come only as
    /// [`WorkChange::Receipt`] or [`WorkChange::Unreadable`], never as a node
    /// or an edge. A receipt for another recipient is not returned.
    ///
    /// More than `limit` changes sets [`WorkChanges::overflow`] and returns
    /// none; there is no paging.
    ///
    /// # Errors
    /// The default is [`StorageError::WorkChangesUnsupported`]: a wrapper
    /// forwards this. A store whose format no schema open read refuses as
    /// [`StorageError::BoardFormatUnreported`]; a Compact file refuses the
    /// corpus scope as [`StorageError::WorkReceiptsNeedArtifactScope`].
    async fn work_changes_since(
        &self,
        _scope: &Scope,
        _recipients: &[String],
        _since: Snapshot,
        _limit: NonZeroU32,
    ) -> Result<WorkChanges, StorageError> {
        Err(StorageError::WorkChangesUnsupported {
            method: "work_changes_since",
        })
    }

    /// Writes one change to a Lean board file in one transaction. The write
    /// raises the board clock once, applies `write.ops` in order, stamps
    /// every row it touches with the new number, and appends each of
    /// `write.changes` under that number. Any refusal writes nothing.
    ///
    /// # Errors
    /// The default is [`StorageError::LeanWritesUnsupported`]: a wrapper
    /// forwards this. A Legacy or Compact file refuses as
    /// [`StorageError::LeanOnly`]; a store whose format no schema open read
    /// as [`StorageError::BoardFormatUnreported`]; an item other than the
    /// writer read as [`StorageError::LeanWriteDrift`], a link as
    /// [`StorageError::LeanLinkDrift`]; a write that breaks
    /// its own rules as [`StorageError::LeanWriteInvalid`].
    async fn lean_board_write(
        &self,
        _scope: &Scope,
        _write: &crate::LeanBoardWrite,
    ) -> Result<crate::LeanBoardWritten, StorageError> {
        Err(StorageError::LeanWritesUnsupported {
            method: "lean_board_write",
        })
    }

    /// Streams every node matching `q`, cursor-drained by the adapter
    /// internally — this is the DEFAULT read shape (NO SILENT CAPS): a caller
    /// iterating this stream to completion sees every
    /// matching row, full stop, with no implicit page-size cap.
    fn nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<Node, StorageError>>;

    /// Streams the ID ONLY of every node matching `q` — same rows as
    /// [`Storage::nodes`], same cursor-drained no-cap contract, no payload.
    ///
    /// A membership test (is this edge endpoint present at the pin?) needs the
    /// id and nothing else, so hydrating `content` and `enrichment` for a whole
    /// scope is memory spent to be discarded.
    ///
    /// The DEFAULT projects [`Storage::nodes`], so every adapter keeps
    /// answering truthfully by construction — the id set can never disagree
    /// with the row set. An adapter that can project the id COLUMN overrides
    /// this to skip the hydration; the override owes the same predicates, which
    /// the shared contract suite holds it to.
    fn node_ids(&self, q: NodeQuery) -> BoxStream<'_, Result<NodeId, StorageError>> {
        Box::pin(futures::StreamExt::map(self.nodes(q), |r| {
            r.map(|n| n.core.id)
        }))
    }

    /// Streams every open row of `scope` whose id starts with `prefix`, in id
    /// order, with the same cursor-drained no-cap contract as [`Storage::nodes`].
    ///
    /// An id can say what its row is, and no index leads with a row's kind, so
    /// asking by id is how a small kind is read on a large graph without paying
    /// for the graph.
    ///
    /// The DEFAULT filters a whole-scope drain, so every adapter answers
    /// truthfully by construction. An adapter that can seek the id range
    /// overrides this; the override owes the same rows, which the shared
    /// contract suite holds it to.
    fn open_nodes_with_id_prefix(
        &self,
        scope: &Scope,
        prefix: &str,
    ) -> BoxStream<'_, Result<Node, StorageError>> {
        let prefix = prefix.to_owned();
        Box::pin(futures::TryStreamExt::try_filter(
            self.nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..NodeQuery::default()
            }),
            move |node| std::future::ready(node.core.id.as_str().starts_with(prefix.as_str())),
        ))
    }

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
    /// current manifest/lockfile surface (a vuln cross-surface JOIN).
    async fn dep_drift(&self, r: &ArtifactRef) -> Result<Vec<DriftFinding>, StorageError>;

    /// The greatest open node or edge start in `scope`, with the same empty
    /// table value as [`GraphHead::max_snapshot`]. Readers that need no counts
    /// can seek directly to each table's newest open row.
    async fn latest_open_snapshot(&self, scope: &Scope) -> Result<i64, StorageError> {
        Ok(self.graph_head(Some(scope.clone())).await?.max_snapshot)
    }

    /// [`GraphHead`] live-head marker for `scope` (or the whole store when
    /// `None`): open node/edge counts and maximum open `snapshot_start`.
    /// Backs the FE live-growth poll (F1) — refetch this cheaply, refetch
    /// `graph_view` only when it moves, catching writes from ANY process
    /// sharing the db (which a process-lifetime `ingest_status` cannot).
    async fn graph_head(&self, scope: Option<Scope>) -> Result<GraphHead, StorageError>;

    /// Counts the node rows `q` selects, the same rows [`Storage::nodes`]
    /// streams, grouped by kind: one entry per kind present, in no promised
    /// order.
    ///
    /// A count needs no row body. The DEFAULT counts [`Storage::nodes`], so
    /// its answer cannot disagree with the rows; an adapter that can aggregate
    /// overrides it and owes the same rows.
    ///
    /// # Errors
    /// Whatever the read raises.
    async fn node_counts(&self, q: NodeQuery) -> Result<Vec<NodeKindCount>, StorageError> {
        use futures::TryStreamExt;
        let mut by_kind: BTreeMap<String, NodeKindCount> = BTreeMap::new();
        let mut nodes = self.nodes(q);
        while let Some(node) = nodes.try_next().await? {
            let kind = node.core.kind.to_string();
            let count = by_kind.entry(kind.clone()).or_insert(NodeKindCount {
                kind,
                nodes: 0,
                enriched: 0,
            });
            count.nodes += 1;
            if node.enrichment.is_some() {
                count.enriched += 1;
            }
        }
        Ok(by_kind.into_values().collect())
    }

    /// Counts the edge rows `q` selects, the same rows [`Storage::edges`]
    /// streams, grouped by label and confidence tier: one entry per pair
    /// present, in no promised order.
    ///
    /// The DEFAULT counts [`Storage::edges`]; an adapter that can aggregate
    /// overrides it and owes the same rows.
    ///
    /// # Errors
    /// Whatever the read raises.
    async fn edge_counts(&self, q: EdgeQuery) -> Result<Vec<EdgeLabelCount>, StorageError> {
        use futures::TryStreamExt;
        let mut counts: Vec<EdgeLabelCount> = Vec::new();
        let mut edges = self.edges(q);
        while let Some(edge) = edges.try_next().await? {
            match counts.iter_mut().find(|count| {
                count.label == edge.label() && count.confidence_tier == edge.confidence_tier
            }) {
                Some(count) => count.edges += 1,
                None => counts.push(EdgeLabelCount {
                    label: edge.label().to_owned(),
                    confidence_tier: edge.confidence_tier,
                    edges: 1,
                }),
            }
        }
        Ok(counts)
    }

    /// Streams, for every node row `q` selects, only what a graph drawing
    /// reads of it: the same rows in the same order as [`Storage::nodes`],
    /// with the same cursor-drained no-cap contract.
    ///
    /// A drawing of a whole scope keeps four fields of each row, so hydrating
    /// every row's source body and JSON columns is memory and time spent to be
    /// discarded. The DEFAULT projects [`Storage::nodes`], so its answer cannot
    /// disagree with the rows; an adapter that can select the columns overrides
    /// it and owes the same rows in the same order.
    ///
    /// An override reads four things of each row: its id, its kind, its name
    /// and whether an enrichment is stored. Nothing else of the row is decoded
    /// or checked: not the body, the locator, the enrichment, the version
    /// window or any other JSON column. So a row that [`Storage::nodes`]
    /// refuses as corrupt in a column this read does not take still answers
    /// here. That is on purpose: a drawing does not pay to check what it does
    /// not show, and a read of the full row still refuses that row.
    fn graph_nodes(&self, q: NodeQuery) -> BoxStream<'_, Result<GraphNodeRow, StorageError>> {
        Box::pin(futures::StreamExt::map(self.nodes(q), |row| {
            row.map(|node| GraphNodeRow {
                enriched: node.enrichment.is_some(),
                kind: node.core.kind.to_string(),
                name: node.core.name.to_string(),
                id: node.core.id,
            })
        }))
    }

    /// Streams, for every edge row `q` selects, only its ends, family and
    /// verb: the same rows in the same order as [`Storage::edges`], with the
    /// same cursor-drained no-cap contract.
    ///
    /// The DEFAULT projects [`Storage::edges`]; an adapter that can select the
    /// columns overrides it and owes the same rows in the same order.
    ///
    /// An override reads four things of each row: its two ends, its family and
    /// its verb, and checks the family and verb against each other. Nothing
    /// else of the row is decoded or checked: not the provenance, the
    /// confidence or its tier, the veracity, the span or the version window.
    /// So a row that [`Storage::edges`] refuses as corrupt in a column this
    /// read does not take still answers here, on purpose, as for
    /// [`Storage::graph_nodes`].
    fn graph_edges(&self, q: EdgeQuery) -> BoxStream<'_, Result<GraphEdgeRow, StorageError>> {
        Box::pin(futures::StreamExt::map(self.edges(q), |row| {
            row.map(|edge| GraphEdgeRow {
                from: edge.from,
                to: edge.to,
                edge_family: edge.edge_family,
                relation_kind: edge.relation_kind.map(|verb| verb.to_string()),
            })
        }))
    }

    /// The greatest snapshot any node or edge row in `scope` opened OR closed
    /// at, closed history included, or `0` for a scope with no rows.
    ///
    /// A write that must land after everything already recorded derives its
    /// snapshot from this, never from [`GraphHead::max_snapshot`]: that counts
    /// open windows only, so after a close that left no open row behind it
    /// sits below the close, and a write placed there would change what a
    /// read already pinned between the two reported.
    ///
    /// This default drains every historical row in `scope` through
    /// [`Storage::nodes`] and [`Storage::edges`], so it is right for any
    /// adapter whose history reads are; an adapter with an aggregate overrides
    /// it.
    ///
    /// # Errors
    /// Whatever the history reads raise.
    async fn high_water(&self, scope: &Scope) -> Result<Snapshot, StorageError> {
        use futures::TryStreamExt;
        let every_row = Some(hylla_model::SnapshotPredicate::AtOrAfter(Snapshot::new(0)));
        let reached = |window: hylla_model::SnapshotWindow| window.last_stamp().value();
        let mut high = 0_i64;
        let mut nodes = self.nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: every_row,
            ..NodeQuery::default()
        });
        while let Some(node) = nodes.try_next().await? {
            high = high.max(reached(node.version));
        }
        drop(nodes);
        let mut edges = self.edges(EdgeQuery {
            scope: Some(scope.clone()),
            snapshot: every_row,
            ..EdgeQuery::default()
        });
        while let Some(edge) = edges.try_next().await? {
            high = high.max(reached(edge.version));
        }
        Ok(Snapshot::new(high))
    }

    /// Runs `q` against the storage-backed search capability (keyword
    /// and/or vector, adapter-defined blend), returning one bounded page of
    /// hits with the same explicit-truncation contract as `nodes_page`.
    async fn search(&self, q: SearchQuery) -> Result<Page<SearchHit>, StorageError>;

    /// The ids of the rows of `scope` at `at` whose keyword index holds a word
    /// that begins with `prefix`, each once, in id order, with no row's
    /// content read. A word typed only in part stands for the words it
    /// begins; this finds the rows that can hold one.
    ///
    /// # Errors
    /// Storage failure, or an adapter with no keyword index of words.
    async fn keyword_prefix_ids(
        &self,
        _scope: &Scope,
        _prefix: &str,
        _at: Snapshot,
    ) -> Result<Vec<NodeId>, StorageError> {
        Err(StorageError::WorkBoardReadUnsupported)
    }

    /// Every word the keyword index holds on the rows of `scope` at `at` that
    /// is one of `words` or begins with `prefix`, with the row and the column
    /// it is in, each once, read from the index alone: no row's content.
    /// `None` when this file keeps no such list of its words, so the caller
    /// reads the rows themselves.
    ///
    /// # Errors
    /// Storage failure, a pin the index can no longer answer, or an adapter
    /// without the work board reads.
    async fn keyword_terms_at(
        &self,
        _scope: &Scope,
        _words: &[String],
        _prefix: Option<&str>,
        _at: Snapshot,
    ) -> Result<Option<Vec<KeywordTerm>>, StorageError> {
        Err(StorageError::WorkBoardReadUnsupported)
    }

    /// The hits `q` finds among `rows` alone, each scored as [`Self::search`]
    /// scores it for the same `q`, in no set order. A search that has read
    /// the best hits first asks this for the rest of a few rows only. `q`'s
    /// paging is ignored.
    ///
    /// # Errors
    /// Storage failure, or a pin the index can no longer answer. The default
    /// is [`StorageError::WorkBoardReadUnsupported`]: a wrapper forwards this.
    async fn keyword_hits_of(
        &self,
        _q: SearchQuery,
        _rows: &[NodeId],
    ) -> Result<Vec<SearchHit>, StorageError> {
        Err(StorageError::WorkBoardReadUnsupported)
    }

    /// What [`Self::keyword_terms_at`] answers for `words` and no beginning,
    /// for `rows` alone: each of `words` that the index holds on each of
    /// them, with the column it is in. `None` when this file keeps no such
    /// list of its words.
    ///
    /// # Errors
    /// Storage failure, a pin the index can no longer answer, or an adapter
    /// without the work board reads.
    async fn keyword_terms_of(
        &self,
        _scope: &Scope,
        _words: &[String],
        _rows: &[NodeId],
        _at: Snapshot,
    ) -> Result<Option<Vec<KeywordTerm>>, StorageError> {
        Err(StorageError::WorkBoardReadUnsupported)
    }

    /// The thread entries of `scope` open at `at` whose text, as the keyword
    /// index holds it, has every word of `whole` and a word that begins with
    /// `prefix`, best match first. The walk passes the first `skip` hits,
    /// then keeps each hit on a card in `offered` until it holds `want`; it
    /// says how many hits it read and whether the ranking ended. `offered`
    /// holds at most the board's cards, and the store only tests whether a
    /// card is in it. One walk ranks the hits once and goes as deep as its
    /// hits lie. No board-change line is a hit. An index that holds a row's
    /// stored metadata as well may find an entry by a word held only there;
    /// the caller checks the entry's own text.
    ///
    /// # Errors
    /// Storage failure, or a pin the index can no longer answer. The default
    /// is [`StorageError::WorkEntryHitsUnsupported`]: a wrapper forwards this.
    #[allow(clippy::too_many_arguments)]
    async fn work_entry_hits(
        &self,
        _scope: &Scope,
        _whole: &[String],
        _prefix: Option<&str>,
        _at: Snapshot,
        _offered: Arc<HashSet<NodeId>>,
        _want: u32,
        _skip: u64,
    ) -> Result<WorkEntryWalk, StorageError> {
        Err(StorageError::WorkEntryHitsUnsupported {
            method: "work_entry_hits",
        })
    }

    /// Capability probe: `Some` if this adapter backs a dedicated vector
    /// index, `None` if it does not (callers must not assume every adapter
    /// supports vector search — this is how they check before relying on
    /// it, rather than getting a runtime "unsupported" error).
    fn vector(&self) -> Option<&dyn VectorIndex>;

    /// Visits the graph at the caller's published pin in one read transaction.
    /// Nodes precede edges, each in the order of `graph_nodes` and `graph_edges`.
    /// Use the visitor's result only after this call succeeds.
    ///
    /// # Errors
    /// Returns an error for unsupported adapters, corrupt rows or a failed read.
    async fn visit_graph(
        &self,
        _artifact: &ArtifactRef,
        _at: Snapshot,
        _visitor: Arc<dyn GraphVisitor>,
    ) -> Result<(), StorageError> {
        Err(StorageError::Backend(
            "visit_graph is not supported by this storage adapter".into(),
        ))
    }
}

/// Receives borrowed drawing data from [`Storage::visit_graph`].
pub trait GraphVisitor: Send + Sync {
    /// Reset all accumulated data before each attempt, including retries.
    fn begin(&self);
    /// One visible node and whether it has stored enrichment.
    fn node(&self, id: &str, kind: &str, name: &str, enriched: bool);
    /// One visible edge and its optional verb.
    fn edge(&self, from: &str, to: &str, family: EdgeFamily, relation: Option<&str>);
}

/// One terminal result from the provider-authoritative embedding guard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum EmbeddingOutcome {
    /// Persist this exact provider-produced vector and clear a prior reject.
    Embedded(Vec<f32>),
    /// The configured model's authoritative length guard rejected this target.
    RejectedOverCap,
}

/// One exact node anchor plus its terminal embedding outcome.
///
/// `expected_snapshot_start` closes forward/ABA drift. The content fingerprint
/// additionally catches an in-place re-apply at the same snapshot, so a vector
/// computed from stale bytes can never be filed under a changed open row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmbeddingWrite {
    /// Caller-known target identity within the batch's single `scope`.
    pub node_id: NodeId,
    /// Which of the node's vectors this outcome targets; each facet keeps its
    /// own window, so a summary write never supersedes the content vector.
    pub facet: EmbeddingFacet,
    /// Exact committed open-row lineage the embed input came from.
    // The serialized key stays `expected_version_start`: saved and sent JSON
    // read that name.
    #[serde(rename = "expected_version_start")]
    pub expected_snapshot_start: Snapshot,
    /// Exact structural/content anchor the embed input came from.
    pub expected_content_fingerprint: HashHex,
    /// Terminal result to persist for this target.
    pub outcome: EmbeddingOutcome,
}

/// One open vector of one facet, as [`VectorIndex::open_vectors_at`] reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct OpenVector {
    /// The node the vector belongs to.
    pub node_id: NodeId,
    /// The start of the vector's window: the start of the node row it was
    /// made for.
    pub snapshot_start: Snapshot,
    /// The stored components, in order; `None` when the stored bytes are not
    /// whole `f32` components, so the vector cannot be read.
    pub embedding: Option<Vec<f32>>,
}

/// Counted result of one atomic embedding-completion batch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddingApplyReport {
    /// Exact number of vectors written or advanced.
    pub embedded: u64,
    /// Exact number of over-cap rejects persisted.
    pub rejected_over_cap: u64,
}

/// The vector-search capability, exposed only by adapters that back one
/// (probed via [`Storage::vector`]).
///
/// Kept separate from [`Storage::search`] because not every adapter backs a
/// vector index. Embedding writes are batched because one ingest fanout is one
/// completion decision: either every exact target receives its terminal
/// vector/reject outcome, or none do.
#[async_trait]
pub trait VectorIndex: Send + Sync {
    /// The fixed dimensionality this index was CONFIGURED for — the adapter's
    /// vector column width, supplied as a parameter (never a hardcoded
    /// constant; dim-as-parameter ruling). Callers building a probe
    /// vector read this instead of assuming a width, so an `embedding.len() !=
    /// dim()` mismatch is caught before it corrupts distance semantics. `dim`
    /// is `NonZeroU32`: an index of width 0 is nonsensical, so the type forbids
    /// it rather than a runtime guard. A capability probe only yields a
    /// `VectorIndex` once a dimension is set, so this always answers a
    /// concrete, configured width.
    fn dim(&self) -> NonZeroU32;

    /// Returns the `k` nearest hits to `embedding`, optionally restricted to
    /// `scope`. `k` is `NonZeroU32` for the same no-silent-cap reason as
    /// every other bounded read in this crate — there is no default k.
    ///
    /// HEAD-only: an adapter that window-stamps embeddings (WG6) returns solely
    /// the currently-open (HEAD) vector per identity, so a superseded embedding
    /// never surfaces here — snapshot-predicate vector search stays deferred.
    ///
    /// A node is returned ONCE, at its nearest open facet, with
    /// [`SearchHit::matched_facet`] naming that facet: two facets of one node
    /// must not spend two of the caller's `k` slots.
    ///
    /// Every hit carries its open node row's `kind`, `name` and `veracity`, as
    /// keyword hits do, so kind filters and the rank blend read the same
    /// projection on every path. An open vector with no open node row is an
    /// error, never a hit with an empty kind.
    ///
    /// No mode argument = EXACT; the approximate index is
    /// reachable only through [`VectorIndex::top_k_in`] with a declared mode.
    async fn top_k(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
    ) -> Result<Vec<SearchHit>, StorageError> {
        self.top_k_in(embedding, k, scope, VectorSearchMode::Exact)
            .await
    }

    /// [`VectorIndex::top_k`] under a declared [`VectorSearchMode`]. Every hit
    /// sets [`SearchHit::approximate`] to what `mode` delivered, so an
    /// approximate answer can never be read as complete.
    async fn top_k_in(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
        mode: VectorSearchMode,
    ) -> Result<Vec<SearchHit>, StorageError>;

    /// Returns the open node count only if no open vector exists in the selected
    /// scope (or anywhere for `None`). A scope with a vector needs no node count.
    async fn vectorless_node_count(
        &self,
        scope: Option<&Scope>,
    ) -> Result<Option<u64>, StorageError>;

    /// Which of `ids` held an open vector of any facet in `scope` at snapshot
    /// `at`, in no set order.
    ///
    /// Reads only the rows of the ids named, one key lookup each, so its cost
    /// follows `ids`, never how many vectors the scope holds. A store with no
    /// vector table holds none.
    ///
    /// # Errors
    /// [`StorageError::Backend`] on a backend failure.
    async fn vectors_open_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<NodeId>, StorageError>;

    /// The `facet` vector each of `ids` held open in `scope` at snapshot
    /// `at`, with its window's start, in no set order. An id with none is
    /// left out; one whose stored vector cannot be read comes back with no
    /// components, and the read goes on.
    ///
    /// Reads only the rows of the ids named, one key lookup each, as
    /// [`VectorIndex::vectors_open_at`] does. A store with no vector table
    /// holds none.
    ///
    /// # Errors
    /// [`StorageError::Backend`] on a backend failure.
    async fn open_vectors_at(
        &self,
        scope: &Scope,
        facet: EmbeddingFacet,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<OpenVector>, StorageError>;

    /// Atomically persists one ingest fanout's exact terminal outcomes.
    ///
    /// The target identity is `(node_id, facet)`: facets advance independently.
    /// A content outcome requires content-eligibility and owns the node's
    /// `embedding_rejected` flag; a summary outcome requires an accepted
    /// non-empty summary on the open row, and an over-cap summary is refused
    /// (it is split, never flagged).
    ///
    /// The adapter rejects duplicate ids, wrong vector dimensions, ineligible
    /// targets, non-committed/missing/duplicate open node rows, and any
    /// `snapshot_start`/content-fingerprint drift before writing a sibling.
    /// Embedded outcomes close an older vector window (or replace the same
    /// snapshot) and clear `embedding_rejected`. Rejected outcomes close an
    /// older vector, delete a same-snapshot vector, and set the flag. One call
    /// is atomic. Competing calls through independent database connections
    /// serialize at the adapter's write transaction or one fails loudly; every
    /// successfully committed terminal state is XOR-coherent.
    ///
    /// This contract does not close AF17: concurrent multiwriter calls through
    /// clones that share one underlying SQLite connection remain outside the
    /// supported proof surface.
    ///
    /// An empty batch is a valid, explicit zero-count completion. This is how an
    /// ingest containing no eligible nodes reports its exact work volume.
    ///
    /// # Errors
    /// [`StorageError::CasDrift`] for any exact-target/vector-head drift or
    /// duplicate id; [`StorageError::Backend`] for dimension/schema/driver
    /// failures. Every error leaves all siblings unchanged.
    async fn apply_embedding_outcomes(
        &self,
        scope: &Scope,
        writes: Vec<EmbeddingWrite>,
    ) -> Result<EmbeddingApplyReport, StorageError>;

    /// Admits an atomic batch only if `deadline` has not passed after the
    /// adapter acquires its actual write lock. `None` means no writes were
    /// admitted. Once admitted, callers must await the authoritative outcome,
    /// even if the commit finishes after the deadline.
    async fn apply_embedding_outcomes_before(
        &self,
        scope: &Scope,
        writes: Vec<EmbeddingWrite>,
        deadline: std::time::Instant,
    ) -> Result<Option<EmbeddingApplyReport>, StorageError> {
        let _ = (scope, writes, deadline); // Unsupported adapters must not publish unguarded.
        Err(StorageError::EmbeddingDeadlineUnsupported)
    }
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

    #[test]
    fn embedding_write_keeps_its_expected_version_start_key() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/embedding-write", "main").expect("ref");
        let write = EmbeddingWrite {
            node_id: hylla_model::NodeIdBuilder::new(&artifact)
                .segment("f")
                .build(),
            facet: EmbeddingFacet::Content,
            expected_snapshot_start: Snapshot::new(7),
            expected_content_fingerprint: HashHex::parse("ef46db3751d8e999").expect("hash"),
            outcome: EmbeddingOutcome::RejectedOverCap,
        };
        let value = serde_json::to_value(&write).expect("serialize");
        let object = value.as_object().expect("object");
        assert_eq!(object["expected_version_start"], 7);
        assert!(!object.contains_key("expected_snapshot_start"));

        let back: EmbeddingWrite = serde_json::from_value(value).expect("deserialize");
        assert_eq!(back, write);
    }

    #[test]
    fn ingest_digest_accepts_only_canonical_lower_hex_sha256() {
        let valid = "0123456789abcdef".repeat(4);
        let digest = IngestDigest::new(valid.clone()).expect("canonical digest");
        assert_eq!(digest.as_str(), valid);
        assert_eq!(digest.to_string(), valid);

        for invalid in [
            "a".repeat(63),
            "a".repeat(65),
            "A".repeat(64),
            "g".repeat(64),
            "é".repeat(32),
        ] {
            assert!(
                matches!(
                    IngestDigest::new(invalid),
                    Err(IngestDigestError::Invalid { .. })
                ),
                "invalid digest accepted"
            );
        }
    }

    /// A `depends_on/calls` edge fixture for the edge working-band accessor +
    /// fingerprint tests.
    fn edge_fixture() -> Edge {
        use hylla_model::{NodeIdBuilder, SnapshotWindow};
        let a = ArtifactRef::new("github.com/hylla-io/edge-fixture", "main").expect("ref");
        Edge {
            from: NodeIdBuilder::new(&a).segment("f").build(),
            to: NodeIdBuilder::new(&a).segment("t").build(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: Scope::Artifact(a.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::working(2, 1).expect("working(2,1)")),
        }
    }

    fn edge_hash(e: &Edge) -> HashHex {
        edge_content_fingerprint(
            e.edge_family,
            e.relation_kind.as_deref(),
            &e.algo_provenance,
            e.confidence,
            e.confidence_tier,
        )
    }

    /// [`edge_content_fingerprint`] is deterministic (16 lowercase hex),
    /// content-sensitive (algo/confidence/tier/family/relation all drift it),
    /// and veracity-INSENSITIVE (a grafted weight, excluded like the node
    /// fingerprint excludes it).
    #[test]
    fn edge_content_fingerprint_is_deterministic_and_field_sensitive() {
        let base = edge_fixture();
        let h = edge_hash(&base);
        assert_eq!(h, edge_hash(&base), "deterministic");
        assert_eq!(h.as_str().len(), 16, "xxh64 renders 16 hex chars");

        // veracity is excluded — a durable weight must not read as content drift.
        let mut vary = base.clone();
        vary.veracity = Some(0.5);
        assert_eq!(
            edge_hash(&vary),
            h,
            "veracity excluded from the fingerprint"
        );

        // Every content/identity field drifts it.
        let mut algo = base.clone();
        algo.algo_provenance = "human-curated".into();
        assert_ne!(edge_hash(&algo), h, "algo_provenance drifts the hash");

        let mut conf = base.clone();
        conf.confidence = 0.8;
        assert_ne!(edge_hash(&conf), h, "confidence drifts the hash");

        let mut tier = base.clone();
        tier.confidence_tier = ConfidenceTier::Inferred;
        assert_ne!(edge_hash(&tier), h, "confidence_tier drifts the hash");

        let mut fam = base.clone();
        fam.edge_family = EdgeFamily::Contains;
        fam.relation_kind = None;
        assert_ne!(edge_hash(&fam), h, "family drifts the hash");

        let mut rel = base.clone();
        rel.relation_kind = Some("imports".into());
        assert_ne!(edge_hash(&rel), h, "relation_kind drifts the hash");
    }

    /// F-D3s-1a-2 ruling 3 (executed collision dead): the OLD bare-`\u{1f}`-join
    /// made two distinct field tuples hash identically because a separator byte
    /// could appear INSIDE a payload. Length-prefixed per-part framing is
    /// INJECTIVE, so `("a\u{1f}b", Some("r"))` and `("b", Some("r\u{1f}a"))` (the
    /// runtime counterexample, here as `algo_provenance` × `relation_kind`) now
    /// hash DIFFERENTLY.
    #[test]
    fn edge_content_fingerprint_is_injective_across_separator_shifts() {
        let case1 = edge_content_fingerprint(
            EdgeFamily::DependsOn,
            Some("r"),
            "a\u{1f}b",
            0.9,
            ConfidenceTier::Extracted,
        );
        let case2 = edge_content_fingerprint(
            EdgeFamily::DependsOn,
            Some("r\u{1f}a"),
            "b",
            0.9,
            ConfidenceTier::Extracted,
        );
        assert_ne!(
            case1, case2,
            "length-framed parts must not collide by separator shift"
        );

        // Presence tag keeps None distinct from Some("") — but a DependsOn None is
        // invalid upstream, so exercise it on a family that permits None vs the
        // (rejected-upstream) Some("") only as a hash-domain distinctness proof.
        let none = edge_content_fingerprint(
            EdgeFamily::Contains,
            None,
            "algo",
            0.9,
            ConfidenceTier::Extracted,
        );
        let empty = edge_content_fingerprint(
            EdgeFamily::Contains,
            Some(""),
            "algo",
            0.9,
            ConfidenceTier::Extracted,
        );
        assert_ne!(none, empty, "None must not alias Some(\"\") in the hash");
    }

    /// F-D3s-1a-2 ruling 3 (executed false-drift dead): `-0.0` is canonicalized to
    /// `+0.0` before its bits are folded, so a `-0.0` caller anchor matches the
    /// `+0.0` SQLite REAL canonicalizes a stored `-0.0` to — no phantom
    /// `ContentHash` drift. The raw `to_bits()` of `-0.0` (`0x80000000`) differs
    /// from `+0.0` (`0x00000000`), so without canonicalization these would drift.
    #[test]
    fn edge_content_fingerprint_canonicalizes_signed_zero_confidence() {
        let pos = edge_content_fingerprint(
            EdgeFamily::DependsOn,
            Some("calls"),
            "algo",
            0.0_f32,
            ConfidenceTier::Extracted,
        );
        let neg = edge_content_fingerprint(
            EdgeFamily::DependsOn,
            Some("calls"),
            "algo",
            -0.0_f32,
            ConfidenceTier::Extracted,
        );
        assert_eq!(pos, neg, "-0.0 must hash identically to +0.0");
        // Sanity: the raw bits genuinely differ (proves the test isn't vacuous).
        assert_ne!((-0.0_f32).to_bits(), 0.0_f32.to_bits());
    }

    /// The reworked accessors: node ops keep `id()`/`expected_region_hash()`;
    /// edge ops expose the typed [`WorkingSetOpIdentity::Edge`] and a real
    /// `expected_snapshot`, with `is_open`/`is_close` covering the edge legs.
    #[test]
    fn working_set_op_accessors_cover_edge_legs() {
        let e = edge_fixture();
        let open = WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge: e.clone() });
        assert!(open.is_open() && !open.is_close());
        assert_eq!(open.scope(), &e.scope);
        assert_eq!(open.expected_snapshot(), e.version.snapshot_start);
        match open.identity() {
            WorkingSetOpIdentity::Edge {
                from,
                to,
                edge_family,
                relation_kind,
            } => {
                assert_eq!(from, &e.from);
                assert_eq!(to, &e.to);
                assert_eq!(edge_family, EdgeFamily::DependsOn);
                assert_eq!(relation_kind, Some("calls"));
            }
            WorkingSetOpIdentity::Node(_) => panic!("edge op must expose an edge identity"),
        }

        let snap = Snapshot::working(2, 1).expect("working(2,1)");
        let close = WorkingSetOp::EdgeClose(WorkingEdgeClose {
            scope: e.scope.clone(),
            from: e.from.clone(),
            to: e.to.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".to_string()),
            expected_snapshot: snap,
            expected_content_hash: edge_hash(&e),
        });
        assert!(close.is_close() && !close.is_open());
        assert_eq!(close.expected_snapshot(), snap);
    }

    /// `id()`/`expected_region_hash()` stay node-only and fail LOUD on an edge
    /// leg — never a fabricated `NodeId`/hash smuggled out (D3s-1a rule).
    #[test]
    #[should_panic(expected = "id() is node-only")]
    fn id_panics_on_edge_leg() {
        let op = WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: edge_fixture(),
        });
        let _ = op.id();
    }

    /// A zero-behavior [`Storage`] double that implements ONLY the non-default
    /// methods (every one `unimplemented!()`) so the four external-fact methods
    /// fall through to their trait DEFAULT bodies. It exists solely to invoke
    /// those defaults — it is NOT a behavioral storage mock (it stores nothing
    /// and answers nothing), so it does not violate the "real SQLite, no mocks"
    /// rule; the OVERRIDE is proven against real SQLite in the adapter's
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

    /// A store that does not override the label read refuses it, never an
    /// empty answer that reads as "none of these nodes exist".
    #[tokio::test]
    async fn the_node_label_read_default_is_unsupported() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("p")
            .build();
        for (case, snapshot) in [
            ("HEAD", None),
            (
                "a pin",
                Some(hylla_model::SnapshotPredicate::At(
                    Snapshot::committed(1).unwrap(),
                )),
            ),
        ] {
            let rows: Vec<_> = futures::StreamExt::collect(DefaultOnlyStore.node_labels_by_ids(
                &Scope::Artifact(artifact.clone()),
                std::slice::from_ref(&id),
                snapshot,
            ))
            .await;
            assert_eq!(rows.len(), 1, "{case}: one refusal, no rows");
            assert!(
                matches!(rows[0], Err(StorageError::NodeIdentityReadUnsupported)),
                "{case}: {rows:?}"
            );
        }
    }

    /// A store or wrapper that does not answer the entry search says which
    /// method it left unforwarded, never an empty list of hits.
    #[tokio::test]
    async fn the_entry_search_default_names_the_unforwarded_method() {
        let artifact = ArtifactRef::new("hylla.work", "main").unwrap();
        let found = DefaultOnlyStore
            .work_entry_hits(
                &Scope::Artifact(artifact),
                &["plan".to_owned()],
                None,
                Snapshot::committed(1).unwrap(),
                Arc::default(),
                50,
                0,
            )
            .await;
        assert!(
            matches!(
                found,
                Err(StorageError::WorkEntryHitsUnsupported {
                    method: "work_entry_hits"
                })
            ),
            "{found:?}"
        );
    }

    /// A partial adapter must never silently opt into only one checkpoint leg:
    /// inspect/epoch/apply/finalize all fail loudly until the complete protocol
    /// is implemented.
    #[tokio::test]
    async fn ingest_checkpoint_and_epoch_methods_default_to_unsupported() {
        let store = DefaultOnlyStore;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let digest =
            IngestDigest::new("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
                .unwrap();
        let changes = ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
        };

        assert!(matches!(
            store.ingest_checkpoint(&artifact).await,
            Err(StorageError::IngestCheckpointUnsupported)
        ));
        assert!(matches!(
            store.artifact_mutation_epoch(&artifact).await,
            Err(StorageError::IngestCheckpointUnsupported)
        ));
        assert!(matches!(
            store
                .apply_ingest_candidate(IngestCandidateApply {
                    artifact: artifact.clone(),
                    expected_base: None,
                    expected_mutation_epoch: 0,
                    candidate: Snapshot::committed(1).unwrap(),
                    publication_mapping: None,
                    request_digest: digest.clone(),
                    write_digest: digest.clone(),
                    changes,
                    embeddings: Vec::new(),
                    payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
                    receipt_seed: vec![1],
                })
                .await,
            Err(StorageError::IngestCheckpointUnsupported)
        ));
        assert!(matches!(
            store
                .finalize_ingest_candidate(IngestFinalize {
                    artifact: artifact.clone(),
                    candidate: Snapshot::committed(1).unwrap(),
                    publication_mapping: None,
                    request_digest: digest,
                    payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
                    result_receipt: vec![1],
                    split_label: None,
                    structural_only: false,
                })
                .await,
            Err(StorageError::IngestCheckpointUnsupported)
        ));
        // The operator escape is part of the same all-or-nothing protocol: a
        // partial adapter must not silently report "nothing was stranded".
        assert!(matches!(
            store
                .abandon_ingest_candidate(&artifact, Snapshot::committed(1).unwrap())
                .await,
            Err(StorageError::IngestCheckpointUnsupported)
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
        // A `0` here reads as "nothing has ever been retrieved" and silently
        // zeroes every exploration bonus, so the trial count refuses too.
        assert!(matches!(
            store.total_retrievals().await,
            Err(StorageError::ActivationUnsupported)
        ));
    }

    /// An adapter that does not back the working band inherits defaults that
    /// fail LOUD with [`StorageError::WorkingAdvanceUnsupported`], for the
    /// single-node advance and for every leg of the set — node and edge alike —
    /// never a silent success.
    #[tokio::test]
    async fn working_advance_methods_default_to_unsupported() {
        use hylla_model::{
            ConfidenceTier, EdgeFamily, HashHex, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow,
        };

        let store = DefaultOnlyStore;
        let artifact = ArtifactRef::new("github.com/hylla-io/working-default", "main").unwrap();
        let region = HashHex::parse("ef46db3751d8e999").unwrap();
        let req = || WorkingAdvance {
            node: Node {
                core: NodeCore {
                    id: NodeIdBuilder::new(&artifact).segment("n").build(),
                    scope: Scope::Artifact(artifact.clone()),
                    kind: "code.Function".into(),
                    name: "n".into(),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(Snapshot::committed(2).unwrap()),
                enrichment: None,
                position: None,
            },
            expected_snapshot: Snapshot::committed(2).unwrap(),
            expected_region_hash: region.clone(),
        };
        let from = NodeIdBuilder::new(&artifact).segment("f").build();
        let to = NodeIdBuilder::new(&artifact).segment("t").build();
        let edge = Edge {
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::working(2, 1).unwrap()),
        };

        let refused = [
            store.advance_working(req()).await.err(),
            store
                .advance_working_set(vec![WorkingSetOp::Advance(req())])
                .await
                .err(),
            store
                .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge })])
                .await
                .err(),
            store
                .advance_working_set(vec![WorkingSetOp::EdgeClose(WorkingEdgeClose {
                    scope: Scope::Artifact(artifact.clone()),
                    from,
                    to,
                    edge_family: EdgeFamily::DependsOn,
                    relation_kind: Some("calls".to_string()),
                    expected_snapshot: Snapshot::working(2, 1).unwrap(),
                    expected_content_hash: region,
                })])
                .await
                .err(),
        ];
        for err in refused {
            assert!(
                matches!(err, Some(StorageError::WorkingAdvanceUnsupported)),
                "{err:?}"
            );
        }
    }

    /// Both atomic-or-nothing defaults fail LOUD rather than landing part of
    /// what they were handed.
    ///
    /// `apply_concept_refine` spans the corpus scope and N artifact scopes and
    /// partial per-scope lowering is FORBIDDEN; `apply_enrichment_submit` spans
    /// a summary and its vector, and a summary is always embedded. An adapter
    /// that cannot do either atomically says so here — the alternative is
    /// silently doing some of it, which is the state neither caller can detect
    /// or retry.
    #[tokio::test]
    async fn atomic_multi_part_writes_default_to_unsupported() {
        use hylla_model::Snapshot;

        let store = DefaultOnlyStore;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let gated = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("concept")
            .build();
        let changes = ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: Vec::new(),
        };

        assert!(matches!(
            store
                .apply_concept_refine(ConceptRefineWrite {
                    corpus: Some(changes.clone()),
                    memberships: Vec::new(),
                    anchors: BTreeMap::from([(
                        gated.clone(),
                        ConceptMutationAnchor {
                            expected_snapshot_start: Snapshot::committed(1).unwrap(),
                            expected_aliases: BTreeSet::new(),
                        },
                    )]),
                    retirements: BTreeSet::new(),
                    gated: gated.clone(),
                })
                .await,
            Err(StorageError::ConceptRefineUnsupported)
        ));
        assert!(matches!(
            store
                .apply_cas_forward(
                    changes.clone(),
                    CasExpectation {
                        node_id: gated.clone(),
                        expected_snapshot_start: Snapshot::committed(1).unwrap(),
                        intent: CasIntent::InitializeContent {
                            expected: InitializeContentExpected::Missing,
                            requires_open: BTreeSet::new(),
                        },
                    },
                )
                .await,
            Err(StorageError::ForwardWriteUnsupported)
        ));
        assert!(matches!(
            store.apply_forward(changes.clone()).await,
            Err(StorageError::ForwardWriteUnsupported)
        ));
        assert!(matches!(
            store
                .apply_enrichment_submit(
                    changes,
                    CasExpectation {
                        node_id: gated,
                        expected_snapshot_start: Snapshot::committed(1).unwrap(),
                        intent: CasIntent::EnrichmentSubmit {
                            expected_content_fingerprint: HashHex::parse("0123456789abcdef")
                                .unwrap(),
                            expected_prior_enrichment: None,
                            children: BTreeMap::new(),
                            dependencies: BTreeMap::new(),
                        },
                    },
                    vec![0.0; 8],
                )
                .await,
            Err(StorageError::EnrichmentSubmitUnsupported)
        ));
    }

    #[test]
    fn artifact_meta_serde_round_trips() {
        use hylla_model::Snapshot;
        use pretty_assertions::assert_eq;

        let m = ArtifactMeta {
            display_name: "foo".to_string(),
            latest_version: Snapshot::new(3),
            split_label: None,
            structural_only: false,
        };
        let json = serde_json::to_string(&m).unwrap();
        assert!(
            !json.contains("structural_only"),
            "an embedded artifact's metadata keeps its old shape: {json}"
        );
        let back: ArtifactMeta = serde_json::from_str(&json).unwrap();
        assert_eq!(back, m);

        let labelled = ArtifactMeta {
            structural_only: true,
            ..m
        };
        let json = serde_json::to_string(&labelled).unwrap();
        assert!(json.contains("\"structural_only\":true"), "{json}");
        let back: ArtifactMeta = serde_json::from_str(&json).unwrap();
        assert_eq!(back, labelled);
    }

    #[test]
    fn snapshot_version_serde_round_trips_incl_null_version() {
        use hylla_model::Snapshot;
        use pretty_assertions::assert_eq;

        // A version-NULL row must round-trip its `None`s as JSON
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

        // A scheme-bearing row: the paired ReleaseStamp must survive the
        // JSON round-trip so scheme never decouples from its value.
        for stamp in [
            ReleaseStamp::semver_decimal(42),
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

    /// A [`Storage`] double whose history reads answer with the rows it holds
    /// and whose other required methods are never called, so
    /// [`Storage::high_water`] runs its trait DEFAULT body over known windows.
    struct HistoryStore {
        nodes: Vec<Node>,
        edges: Vec<Edge>,
    }

    #[async_trait]
    impl Storage for HistoryStore {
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
            let rows = self.nodes.clone().into_iter();
            Box::pin(futures::stream::iter(rows.map(Ok::<Node, StorageError>)))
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
            let rows = self.edges.clone().into_iter();
            Box::pin(futures::stream::iter(rows.map(Ok::<Edge, StorageError>)))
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

    /// The window a row holds from `start`, closed at `end` when one is given.
    /// A struct literal, so an end below its start can be built. A stored end
    /// of [`hylla_model::axes::OPEN`] decodes as no end, as the adapter reads it.
    fn window(start: i64, end: Option<i64>) -> hylla_model::SnapshotWindow {
        hylla_model::SnapshotWindow {
            snapshot_start: Snapshot::new(start),
            snapshot_end: end
                .filter(|&end| end != hylla_model::axes::OPEN)
                .map(Snapshot::new),
        }
    }

    fn history_artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/edge-fixture", "main").expect("ref")
    }

    fn node_with(version: hylla_model::SnapshotWindow) -> Node {
        Node {
            core: hylla_model::NodeCore {
                id: hylla_model::NodeIdBuilder::new(&history_artifact())
                    .segment("f")
                    .build(),
                scope: Scope::Artifact(history_artifact()),
                kind: "code.Function".into(),
                name: "f".into(),
                ..hylla_model::NodeCore::default()
            },
            version,
            enrichment: None,
            position: None,
        }
    }

    fn edge_with(version: hylla_model::SnapshotWindow) -> Edge {
        Edge {
            version,
            ..edge_fixture()
        }
    }

    async fn default_high_water(nodes: Vec<Node>, edges: Vec<Edge>) -> i64 {
        let store = HistoryStore { nodes, edges };
        let high = store.high_water(&Scope::Artifact(history_artifact())).await;
        high.expect("the default high water reads the held rows")
            .value()
    }

    /// The default high water counts a closed row at its END, node or edge,
    /// above every start.
    #[tokio::test]
    async fn the_default_high_water_counts_a_closed_row_at_its_end() {
        let closed_node = default_high_water(
            vec![node_with(window(3, Some(7)))],
            vec![edge_with(window(5, None))],
        )
        .await;
        assert_eq!(closed_node, 7, "a closed node reaches its end");

        let closed_edge = default_high_water(
            vec![node_with(window(5, None))],
            vec![edge_with(window(3, Some(7)))],
        )
        .await;
        assert_eq!(closed_edge, 7, "a closed edge reaches its end");
    }

    /// The default high water counts an open row at its START, node or edge,
    /// whether its stored end is NULL or the open end, and the greatest row
    /// wins across both kinds.
    #[tokio::test]
    async fn the_default_high_water_counts_an_open_row_at_its_start() {
        let open = hylla_model::axes::OPEN;
        let cases = [
            ("an open node", (9, None), (2, Some(4))),
            (
                "a node stored with the open end",
                (9, Some(open)),
                (2, Some(4)),
            ),
            ("an open edge", (2, Some(4)), (9, None)),
            (
                "an edge stored with the open end",
                (2, Some(4)),
                (9, Some(open)),
            ),
        ];
        for (name, (node_start, node_end), (edge_start, edge_end)) in cases {
            let high = default_high_water(
                vec![node_with(window(node_start, node_end))],
                vec![edge_with(window(edge_start, edge_end))],
            )
            .await;
            assert_eq!(high, 9, "{name} reaches its start");
        }
    }

    /// A row whose end sits BELOW its start counts at its end, never at the
    /// larger of the two.
    #[tokio::test]
    async fn the_default_high_water_counts_an_end_below_its_start_at_the_end() {
        let node_row = default_high_water(
            vec![node_with(window(8, Some(3)))],
            vec![edge_with(window(1, Some(2)))],
        )
        .await;
        assert_eq!(node_row, 3, "the node's end, not its start of 8");

        let edge_row = default_high_water(
            vec![node_with(window(1, Some(2)))],
            vec![edge_with(window(8, Some(3)))],
        )
        .await;
        assert_eq!(edge_row, 3, "the edge's end, not its start of 8");
    }

    /// A scope with no rows has a default high water of zero.
    #[tokio::test]
    async fn the_default_high_water_of_no_rows_is_zero() {
        assert_eq!(default_high_water(Vec::new(), Vec::new()).await, 0);
    }
}
