//! Structural-only incremental re-ingest from a bage `EditResult`.
//!
//! A GDD edit that lands through [`crate::coordinator::Coordinator`] returns
//! a `bage::region::EditResult` describing exactly what changed (byte range,
//! recomputed region/file hashes, new line range) for ONE region. This
//! module folds that back into the graph's own [`Node`] representation —
//! CST/byte-range/hash fields update, nothing else does.
//!
//! Two fold shapes: [`reingest_changeset`] rebuilds the ONE edited node;
//! [`reingest_intersection_changeset`] rebuilds EVERY open node of the file
//! from the LIVE post-edit bytes — the edited node fully
//! from the `EditResult`, disjoint siblings by verified offset-shift, an
//! enclosing ancestor by end-shift + region_hash recompute (its bytes DID
//! change: they contain the edit), a contained child by re-parse of the
//! post-edit file (intersecting nodes are re-ingested, never rejected) — so
//! every node's next edit resolves `Exact`, not
//! `Shifted`/`Conflict`, off a stale hash. The coordinator uses the
//! intersection form; the single form stays a valid primitive. In particular
//! this fold never touches `enrichment`: an edit's structural re-ingest must
//! never fire the LLM summary/embedding/concept-extraction pipeline (that is a
//! separate, explicit, batch-level call gated behind all consumer-configured
//! checks passing), so this module has no seam that could even touch it.
//! Storage carries the summary onto the new version and marks it
//! `review_due` when the node's own `region_hash` changed: the edited node,
//! an enclosing node, and a contained child whose bytes changed. A sibling
//! that only slid keeps its `region_hash` and its summary unmarked.

use std::collections::BTreeMap;

use bage::inspect::{Block, OpenedFile};
use bage::parser::{Adapter, Lang, ParseError, ParserPort as _};
use bage::region::{EditResult, hash_region};
use hylla_ingest::builder::MARKDOWN_SECTION_KIND;
use hylla_ingest::parser::{Attaching, item_blocks};
use hylla_model::{
    ChangeSet, HashHex, HashHexError, LocatorError, ModelError, Node, Scope, Snapshot,
    SnapshotWindow,
};
use hylla_storage::{CasExpectation, CasIntent, WorkingAdvance, WorkingClose, WorkingSetOp};
use thiserror::Error;

/// Errors folding an [`EditResult`] into a [`Node`]'s locator.
#[derive(Debug, Error)]
pub enum ReingestError {
    /// `existing` has no [`hylla_model::Locator`] — it is not
    /// byte-addressable (e.g. a PDF page), so there is no region
    /// to update from a file-leg edit.
    #[error("node {0} has no locator to structurally reingest (not byte-addressable)")]
    NotByteAddressable(hylla_model::NodeId),
    /// `edit` was resolved against a different file than the one
    /// `existing`'s locator points at — the caller matched the wrong edit to
    /// the wrong node.
    #[error("edit path {edit_path:?} does not match node locator path {node_path:?}")]
    PathMismatch {
        edit_path: String,
        node_path: String,
    },
    /// One of `edit`'s hash strings was not a well-formed xxHash64 digest.
    #[error("edit hash: {0}")]
    Hash(#[from] HashHexError),
    /// The updated locator's byte/line ranges came back inverted.
    #[error("updated locator: {0}")]
    Locator(#[from] LocatorError),
    /// The `edited_id` handed to [`reingest_intersection_changeset`] was not
    /// among the file's nodes — the caller's file-node set and its named edit
    /// target disagree (a caller bug, never a data condition).
    #[error("edited node {0} is not among the file's nodes")]
    EditedNodeAbsent(hylla_model::NodeId),
    /// A same-file node carries no locator despite being selected by the
    /// `file_path` read that only the denormalized locator column populates —
    /// the caller passed a set that did not come from a `file_path`
    /// `NodeQuery`.
    #[error("same-file node {0} has no locator")]
    SiblingNotByteAddressable(hylla_model::NodeId),
    /// A same-file node's span partially overlaps the changed range without
    /// enclosing it or being contained by it — CST-derived spans nest or are
    /// disjoint, so a genuine straddler means the stored span never came from
    /// a parse. Fail loud rather than guess: a full re-derive is always the
    /// ultimate safety net.
    #[error(
        "node {id} span [{s}, {e}) partially overlaps changed range [{cs}, {ce}) — cannot \
         structurally fold from a single-region EditResult"
    )]
    AmbiguousOverlap {
        /// The offending node.
        id: hylla_model::NodeId,
        /// Node span start byte.
        s: u64,
        /// Node span end byte.
        e: u64,
        /// Changed-range start byte (graph coords).
        cs: u64,
        /// Changed-range end byte (graph coords).
        ce: u64,
    },
    /// Shifting a node's offset by the edit's byte/line delta drove it below
    /// zero — only reachable if the passed file-node set predates a still
    /// earlier un-re-ingested edit (stale graph), which a full re-derive
    /// fixes; never silently wrapped to a garbage `u64`.
    #[error("shifting node {id} by {delta} underflowed offset/line {value}")]
    ShiftUnderflow {
        /// The offending node.
        id: hylla_model::NodeId,
        /// The signed delta applied.
        delta: i64,
        /// The pre-shift value that underflowed.
        value: u64,
    },
    /// bage resolved the edit `Shifted`: it landed at a live offset DIFFERENT
    /// from the edited node's stored span, so the graph's coordinates predate
    /// an un-re-ingested external change and the shift math below would stamp
    /// fresh `file_raw_hash` over corrupt sibling ranges (breaking the
    /// "file_raw_hash matches ⟺ every stored byte range valid" gate). Hard
    /// loud reject — a full re-derive is the safety net; the landed file edit
    /// itself is intact.
    #[error(
        "edit on node {id} resolved Shifted (stored start {stored_start}, live start \
         {resolved_start}) — graph coordinates are stale; full re-derive required"
    )]
    StaleGraphShift {
        /// The edited node whose stored span the resolve disagreed with.
        id: hylla_model::NodeId,
        /// The span start the graph holds.
        stored_start: u64,
        /// The span start the edit actually landed at.
        resolved_start: u64,
    },
    /// A disjoint sibling's stored `region_hash` does not match the live
    /// post-edit bytes at its (shift-adjusted) span — the graph is stale in a
    /// way one edit's delta cannot repair. Refusing to stamp a fresh
    /// `file_raw_hash` over an unverified range is what keeps "file_raw_hash
    /// matches ⟺ every stored byte range valid" honest.
    #[error(
        "sibling {id} span [{s}, {e}) does not hash to its stored region_hash against live \
         post-edit bytes — stale graph; full re-derive required"
    )]
    StaleSiblingRange {
        /// The offending sibling.
        id: hylla_model::NodeId,
        /// Post-shift span start byte.
        s: u64,
        /// Post-shift span end byte.
        e: u64,
    },
    /// A folded span falls outside the live post-edit file — stale graph
    /// coordinates, surfaced instead of panicking in `hash_region`.
    #[error("node {id} span [{s}, {e}) exceeds live post-edit file length {len}")]
    SpanOutOfBounds {
        /// The offending node.
        id: hylla_model::NodeId,
        /// Span start byte.
        s: u64,
        /// Span end byte.
        e: u64,
        /// Live file length.
        len: u64,
    },
    /// Re-parsing the live post-edit file (needed to re-ingest a contained
    /// child) failed — bage already parse-gated the commit, so
    /// this indicates an external mutation between commit and fold.
    #[error("re-parsing post-edit {path:?}: {source}")]
    Parse {
        /// The file that failed to parse.
        path: String,
        /// bage's parse failure.
        #[source]
        source: ParseError,
    },
    /// A contained child's identity cannot be pinned to exactly one
    /// fully-qualified declaration inside the edited span: either several
    /// (scope-chain, name, kind)-matched declarations remain, or the node's
    /// stored `kind` is not one the re-parse carries (legacy, e.g.
    /// `code.Function`) so the kind filter cannot run and neither a same-named
    /// survivor nor the absence of one is verifiable (`count` may be 0).
    /// Refuse to guess — silent wrong refresh (or silent wrong close) breaks
    /// identity-triple integrity; mirrors bage's own Ambiguous hard-reject.
    #[error(
        "contained node {id} matches {count} fully-qualified declarations in the post-edit \
         region without a single verified winner — refusing to guess"
    )]
    AmbiguousContained {
        /// The contained node whose identity could not be pinned.
        id: hylla_model::NodeId,
        /// How many qualified declarations matched.
        count: usize,
    },
    /// One post-edit declaration is claimed as a candidate by SEVERAL
    /// contained nodes and content-hash evidence does not name a unique
    /// owner. Letting more than one identity refresh onto (or contest) the
    /// same span is exactly the duplicate-span-open-rows corruption the
    /// scope-aware key exists to prevent — fail loud, full re-derive is the
    /// safety net.
    #[error(
        "post-edit declaration [{s}, {e}) is claimed by {count} contained nodes without a \
         unique content-hash owner — refusing to guess"
    )]
    ContestedContained {
        /// Claimed block's start byte (post-edit coords).
        s: u64,
        /// Claimed block's end byte (post-edit coords).
        e: u64,
        /// How many contained nodes claimed it.
        count: usize,
    },
    /// The named scope edit target re-anchors to TWO OR MORE post-edit blocks
    /// that share an IDENTICAL fully-qualified (scope-chain, kind, name)
    /// identity in the changed span — e.g. an edit that rewrote `mod a { .. }`
    /// into `mod a {} mod a { .. }` (bage parses the duplicate-`mod` outline).
    /// A silent outermost `min_by` pick here anchored children onto the wrong
    /// twin and SILENTLY CLOSED the live child nesting in the other (V5-round5
    /// D1). Genuine outer/inner nesting (`mod a { mod a {} }`) carries DISTINCT
    /// chains and is not ambiguous — only true identity collision fails loud.
    #[error(
        "edit target ({kind}, {name}) re-anchors to {count} identically-qualified re-parsed \
         blocks in the changed span — refusing to fold onto an ambiguous scope"
    )]
    AmbiguousEditTarget {
        /// Edited node's stored kind.
        kind: String,
        /// Edited node's stored name.
        name: String,
        /// How many identically-qualified blocks matched.
        count: usize,
    },
    /// Closing a deleted contained child's version window violated the
    /// forward-only invariant — caller passed a non-forward `next_version`.
    #[error(transparent)]
    Model(#[from] ModelError),
}

/// Folds `edit` into `existing`, producing the updated [`Node`] that should
/// replace it at `next_version` — same identity, same `kind`/`name`/
/// `enrichment`, only the locator's byte range/lines/hashes and the version
/// window change.
///
/// Start/end COLUMN fields are NOT updated: `EditResult` carries only the
/// new LINE range, and byte range is authoritative per
/// `hylla_model::Locator`'s own doc — the stale columns are a derived
/// convenience only, never relied on for correctness.
///
/// An edit that deleted the region to an EMPTY byte range CLOSES the node's
/// version window forward-only (V5-round5 D2) rather than refresh it onto a
/// zero-length span — a deleted declaration has no live bytes to address.
///
/// # Errors
/// See [`ReingestError`].
pub fn reingest_node(
    existing: &Node,
    edit: &EditResult,
    next_version: Snapshot,
) -> Result<Node, ReingestError> {
    let mut node = existing.clone();
    let locator = node
        .core
        .locator
        .as_mut()
        .ok_or_else(|| ReingestError::NotByteAddressable(existing.core.id.clone()))?;

    if locator.file_path.as_str() != edit.path {
        return Err(ReingestError::PathMismatch {
            edit_path: edit.path.clone(),
            node_path: locator.file_path.to_string(),
        });
    }

    // Edit-target deleted: the coordinator rewrote the region to an EMPTY byte
    // range (nothing left to address). Refreshing here would leave a phantom
    // node open at a zero-length `[changed_start, changed_start)` span whose
    // bytes no longer exist — CLOSE forward-only instead (V5-round5 D2).
    // Whitespace-only deletions carry live bytes the single primitive cannot
    // classify; the intersection fold detects those from the post-edit bytes.
    if edit.changed_start >= edit.changed_end {
        return close_deleted(existing, next_version);
    }

    locator.start_byte = edit.changed_start as u64;
    locator.end_byte = edit.changed_end as u64;
    locator.start_line = edit.new_start_line as u32;
    locator.end_line = edit.new_end_line as u32;
    locator.region_hash = HashHex::parse(edit.new_region_hash.as_str())?;
    locator.file_raw_hash = HashHex::parse(edit.new_file_raw_hash.as_str())?;
    locator.file_norm_hash = HashHex::parse(edit.new_file_norm_hash.as_str())?;
    locator.validate()?;

    node.version = SnapshotWindow::open(next_version);
    Ok(node)
}

/// Wraps [`reingest_node`]'s result into the single-node [`ChangeSet`] a
/// `Storage::apply` call needs — structural re-ingest is one atomic write,
/// same as every other GDD graph-leg transition.
///
/// # Errors
/// See [`ReingestError`].
pub fn reingest_changeset(
    scope: Scope,
    existing: &Node,
    edit: &EditResult,
    next_version: Snapshot,
) -> Result<ChangeSet, ReingestError> {
    let node = reingest_node(existing, edit, next_version)?;
    Ok(ChangeSet {
        scope,
        evict_file_paths: Vec::new(),
        nodes: vec![node],
        edges: Vec::new(),
    })
}

/// Builds the graph-leg compare-and-set expectation for the
/// edited node, derived from the SAME pre-edit `existing` node the re-ingest
/// folds the edit into: its identity, its currently-open `snapshot_start`, and
/// its pre-edit `region_hash`. The graph write ([`hylla_storage::Storage::
/// apply_cas`]) must find this exact open row still in place; if the node was
/// concurrently mutated — or returned to a prior content value (ABA, caught by
/// `snapshot_start`) — between the file-edit resolve and the graph write, the
/// edit is rejected LOUD rather than silently orphaning the landed file edit
/// from its graph projection.
///
/// # Errors
/// [`ReingestError::NotByteAddressable`] if `existing` carries no locator (no
/// `region_hash` to anchor a CAS against).
pub fn cas_expectation(existing: &Node) -> Result<CasExpectation, ReingestError> {
    let locator = existing
        .core
        .locator
        .as_ref()
        .ok_or_else(|| ReingestError::NotByteAddressable(existing.core.id.clone()))?;
    Ok(CasExpectation {
        node_id: existing.core.id.clone(),
        expected_snapshot_start: existing.version.snapshot_start,
        // GDD structural re-ingest — the region+version anchored CAS; the region
        // anchor lives INSIDE the intent.
        intent: CasIntent::Structural {
            expected_region_hash: locator.region_hash.clone(),
        },
    })
}

/// Folds one file-leg `edit` into EVERY open node of the edited file, not just
/// the node bage rewrote — the intersection re-ingest the GDD coordinator owes
/// after every edit. `post_bytes` = the
/// verified live post-edit file bytes (the coordinator returns them with the
/// `EditResult`); every fold below is grounded in them, never in stale stored
/// hashes.
///
/// Walks `same_file_nodes` and rebuilds each at `next_version`:
///
/// - the `edited_id` node → full locator refresh from `edit` (via
///   [`reingest_node`]) when its stored `(kind, name)` identity still has a
///   surviving parsed declaration in the changed range; CLOSED forward-only when
///   it does NOT — rewritten to a comment/whitespace/empty, RENAMED, or
///   KIND-CHANGED ([`EditTarget::ScopeLost`], V5-round7 D1/D3) — never refreshed
///   onto bytes that no longer declare it. A duplicate-identity twin
///   ([`ReingestError::AmbiguousEditTarget`]) rejects the whole fold up front,
///   even with zero tracked children (D2). Legacy non-grammar kinds cannot be
///   verified against parsed kinds, so they always refresh.
/// - a node fully **after** the changed range → byte + line offsets shifted by
///   the edit's length delta, then VERIFIED: the shifted span of `post_bytes`
///   must still hash to the stored `region_hash` (content moved, did not
///   change) or the fold rejects [`ReingestError::StaleSiblingRange`] rather
///   than stamp a fresh `file_raw_hash` over an unverified range.
/// - a node fully **before** → offsets unchanged, same live-bytes hash
///   verification; both file hashes refreshed.
/// - a node **enclosing** the changed range (a parent block) → its end shifts
///   by the delta, its start does not, and its `region_hash` is RECOMPUTED
///   from `post_bytes` — the edit landed INSIDE its span, so its content
///   changed (region_hash = current per-node fingerprint; a
///   carried-over pre-edit hash would hard-conflict the ancestor's own next
///   edit).
/// - a node **contained** in the changed range (a child of the edited decl) →
///   RE-INGESTED from a re-parse of `post_bytes`, resolved as a
///   GROUP under the fully-qualified (scope-chain, name, kind) identity key
///   (see [`reingest_contained_group`]): the uniquely matching declaration
///   refreshes its locator; a child the edit deleted gets its version window
///   closed; ambiguity/contention fails loud, never a scope-blind refresh.
/// - a node **partially** overlapping (neither enclosing nor contained) →
///   [`ReingestError::AmbiguousOverlap`]: CST spans nest or are disjoint, a
///   straddler is a corrupt locator — fail loud.
///
/// The changed range is taken in GRAPH coordinates from `edited_id`'s CURRENT
/// stored span. If the edit landed at a DIFFERENT live offset (bage resolved
/// it `Shifted` — the graph was already stale), the whole fold rejects
/// [`ReingestError::StaleGraphShift`] up front: shift math against stale
/// coordinates would silently corrupt every sibling range; a full re-derive
/// is the ultimate safety net.
///
/// `next_version` MUST exceed every node's current `snapshot_start` (the caller
/// passes one past the max of the artifact HEAD and every node's own
/// `snapshot_start`) so `apply()`'s forward-only window-close accepts the whole
/// batch.
///
/// # Errors
/// See [`ReingestError`] — notably [`ReingestError::EditedNodeAbsent`] if
/// `edited_id` is not in `same_file_nodes`,
/// [`ReingestError::StaleGraphShift`]/[`ReingestError::StaleSiblingRange`] on
/// a stale graph, and [`ReingestError::AmbiguousOverlap`]/
/// [`ReingestError::ShiftUnderflow`] for spans the fold cannot honor.
pub fn reingest_intersection_changeset(
    scope: Scope,
    edited_id: &hylla_model::NodeId,
    same_file_nodes: &[Node],
    edit: &EditResult,
    post_bytes: &[u8],
    attaching: &Attaching,
    next_version: Snapshot,
) -> Result<ChangeSet, ReingestError> {
    // Changed range in GRAPH coordinates = the edited node's CURRENT span; the
    // delta is how much longer/shorter its region became.
    let edited = same_file_nodes
        .iter()
        .find(|n| &n.core.id == edited_id)
        .ok_or_else(|| ReingestError::EditedNodeAbsent(edited_id.clone()))?;
    let edited_loc = edited
        .core
        .locator
        .as_ref()
        .ok_or_else(|| ReingestError::SiblingNotByteAddressable(edited_id.clone()))?;
    let (old_start, old_end) = (edited_loc.start_byte, edited_loc.end_byte);

    // Shifted-resolve gate: bage lands a `Shifted` edit at the relocated live
    // offset (its no-lost-update contract), which only differs from the stored
    // span when the graph missed an external change. Folding siblings by
    // graph-coordinate delta would then be corrupt — reject the WHOLE fold
    // loud before any arithmetic.
    if edit.changed_start as u64 != old_start {
        return Err(ReingestError::StaleGraphShift {
            id: edited_id.clone(),
            stored_start: old_start,
            resolved_start: edit.changed_start as u64,
        });
    }

    #[allow(clippy::cast_possible_wrap)]
    let byte_delta =
        (edit.changed_end as i64 - edit.changed_start as i64) - (old_end as i64 - old_start as i64);
    #[allow(clippy::cast_possible_wrap)]
    let line_delta = edit.new_end_line as i64 - i64::from(edited_loc.end_line);

    // Parse the live post-edit file ONCE — reused to (a) classify the edited
    // node's own fate, (b) re-ingest contained children. Hoisted OUT of
    // `reingest_contained_group` (which early-returns on empty `contained`) so
    // the classification — notably the duplicate-identity twin reject — always
    // runs, even with ZERO tracked children (V5-round7 D2).
    let (blocks, own_starts) = parse_post_blocks(edit, post_bytes, attaching)?;
    // A block is in the changed range when its declaration starts at or after
    // the range's start: an item's span may reach back before it over the
    // comments and attaching nodes above the declaration, which a store cut
    // by an earlier rule, or an edit that adds a comment above the next item,
    // leaves outside the stored span.
    let in_span: Vec<usize> = blocks
        .iter()
        .zip(&own_starts)
        .enumerate()
        .filter(|(_, (b, own))| **own >= edit.changed_start && b.end_byte <= edit.changed_end)
        .map(|(i, _)| i)
        .collect();
    // Classify the coordinator's named edit target from its OWN stored identity
    // — explicit discriminator, NEVER inferred from a span match (V5-round3
    // None-overload). Two identically-qualified twins fail LOUD
    // ([`ReingestError::AmbiguousEditTarget`]) BEFORE any node folds.
    let edit_target = classify_edit_target(
        &blocks,
        &in_span,
        edited.core.kind.as_str(),
        edited.core.name.as_str(),
    )?;

    // Edit-target deleted: its stored (kind, name) identity has NO surviving
    // parsed declaration in the changed range ([`EditTarget::ScopeLost`]) — the
    // region was rewritten to a comment, whitespace, nothing, a DIFFERENT name
    // (rename), or a DIFFERENT kind (V5-round7 D1/D3). Refreshing would leave a
    // phantom node open over bytes that no longer declare it, so the edited node
    // CLOSES; its contained children close through the same `ScopeLost` anchor.
    // A non-grammar-shaped (legacy) kind cannot be verified against parsed block
    // kinds, so it is NEVER delete-closed here (would mis-read every real edit as
    // a deletion) — it refreshes, preserving pre-grammar-kind behavior.
    let edited_deleted =
        matches!(edit_target, EditTarget::ScopeLost) && has_grammar_kind(edited.core.kind.as_str());

    // Contained children resolve as a GROUP after every other node folds:
    // their identity key is fully-qualified (scope-chain, name, kind) and the
    // cross-node contention check needs all of them at once.
    let mut nodes = Vec::with_capacity(same_file_nodes.len());
    let mut contained: Vec<&Node> = Vec::new();
    for node in same_file_nodes {
        if &node.core.id == edited_id {
            if edited_deleted {
                nodes.push(close_deleted(node, next_version)?);
            } else {
                nodes.push(reingest_node(node, edit, next_version)?);
            }
        } else {
            match fold_sibling(
                node,
                edit,
                post_bytes,
                old_start,
                old_end,
                byte_delta,
                line_delta,
                next_version,
            )? {
                SiblingFold::Folded(folded) => nodes.push(*folded),
                SiblingFold::Contained => contained.push(node),
            }
        }
    }
    // The edited node's identity + span anchor children's container check: when
    // the edit target is itself a scope, its re-parsed block is the container a
    // direct child must still nest in (see [`reingest_contained_group`]).
    nodes.extend(reingest_contained_group(
        &contained,
        &blocks,
        &in_span,
        edit,
        post_bytes,
        edit_target,
        old_start,
        old_end,
        next_version,
    )?);

    Ok(ChangeSet {
        scope,
        evict_file_paths: Vec::new(),
        nodes,
        edges: Vec::new(),
    })
}

/// Folds one file-leg `edit` into EVERY open node of the edited file as a GDD
/// WORKING-BAND op set — the working-band twin of
/// [`reingest_intersection_changeset`], and the fold `edit_region` now drives
/// instead of a committed `apply_cas` mint. Where the changeset form mints fresh
/// rows through [`hylla_storage::Storage::apply`], this form emits
/// [`WorkingSetOp`]s for [`hylla_storage::Storage::advance_working_set`]: each
/// SURVIVING node becomes a [`WorkingSetOp::Advance`] carrying the refreshed
/// locator, each DELETED contained child becomes a [`WorkingSetOp::Close`]
/// (window closed at `working(N, next seq)`, no successor row). So a
/// mid-session edit advances the whole file's open rows IN PLACE — no per-edit
/// committed mint, no per-edit history row (the sibling band-wide invariant)
/// — and a contained-child deletion rides the SAME atomic fold.
///
/// Each op's CAS expectation is derived from the node's PRE-EDIT open row: its
/// current `snapshot_start` (the working/committed snapshot the adapter's CAS
/// must still find — first-edit-vs-in-place is INFERRED from its band,
/// so this fold never carries a session flag) and its pre-edit `region_hash`
/// (the per-node content OCC anchor).
///
/// The intersection CLASSIFICATION is delegated wholesale to
/// [`reingest_intersection_changeset`] — the single source of the five-case fold
/// plus contained-group identity resolution — then re-projected: an OPEN folded
/// node → advance, a CLOSED one → close. That changeset's `next_version`
/// argument is a THROWAWAY here: the advance path IGNORES [`Node::version`] (the
/// adapter derives `working(N, seq)`) and the close path re-derives its own
/// closing snapshot, so the value only satisfies the classification's internal
/// forward-only close guard and never reaches storage — zero committed mints on
/// the session path.
///
/// # Errors
/// Every [`ReingestError`] [`reingest_intersection_changeset`] can raise
/// (stale-graph shift/sibling, ambiguous overlap/contained/edit-target, parse),
/// plus [`ReingestError::SiblingNotByteAddressable`] if a folded node carries no
/// locator (no `region_hash` to anchor its CAS against).
pub fn reingest_intersection_working_set(
    scope: Scope,
    edited_id: &hylla_model::NodeId,
    same_file_nodes: &[Node],
    edit: &EditResult,
    post_bytes: &[u8],
    attaching: &Attaching,
) -> Result<Vec<WorkingSetOp>, ReingestError> {
    // Throwaway forward-only snapshot = one past every open row's snapshot_start.
    // Discarded (see the doc): it only satisfies the classification's internal
    // forward-only close guard; no committed value here reaches storage.
    //
    // BC1 EXEMPT (inventory-verified): this is the ONE `Snapshot::new`
    // prod site NOT converted to `Snapshot::committed`. The value is a bare
    // `max(snapshot_start) + 1` guard input, never a band; encoding it as a
    // committed band (`* SCALE`) would change the close-guard comparison, and
    // since the value never reaches `storage.apply()` there is no band-0
    // data-loss surface to close here. Mechanical conversion = WRONG here.
    let throwaway = Snapshot::new(
        same_file_nodes
            .iter()
            .map(|n| n.version.snapshot_start.value())
            .max()
            .unwrap_or(0)
            + 1,
    );
    let folded = reingest_intersection_changeset(
        scope,
        edited_id,
        same_file_nodes,
        edit,
        post_bytes,
        attaching,
        throwaway,
    )?;

    // Index the PRE-EDIT rows by identity for each op's CAS expectation. Every
    // folded output id came from `same_file_nodes` (the classification produces
    // exactly one output per input), so the lookup is total.
    let pre_edit: BTreeMap<&hylla_model::NodeId, &Node> =
        same_file_nodes.iter().map(|n| (&n.core.id, n)).collect();

    let mut ops = Vec::with_capacity(folded.nodes.len());
    for node in folded.nodes {
        let original = pre_edit
            .get(&node.core.id)
            .expect("folded node id is always one of same_file_nodes");
        let expected_snapshot = original.version.snapshot_start;
        let expected_region_hash = original
            .core
            .locator
            .as_ref()
            .ok_or_else(|| ReingestError::SiblingNotByteAddressable(original.core.id.clone()))?
            .region_hash
            .clone();
        // OPEN folded window ⇒ a surviving node refreshed its locator ⇒ ADVANCE;
        // CLOSED ⇒ the edit deleted it ⇒ CLOSE (a mid-session delete).
        if node.version.is_open() {
            ops.push(WorkingSetOp::Advance(WorkingAdvance {
                node,
                expected_snapshot,
                expected_region_hash,
            }));
        } else {
            ops.push(WorkingSetOp::Close(WorkingClose {
                scope: node.core.scope.clone(),
                id: node.core.id.clone(),
                expected_snapshot,
                expected_region_hash,
            }));
        }
    }
    Ok(ops)
}

/// [`fold_sibling`]'s outcome: the folded node, or a marker that the node is
/// CONTAINED in the changed range and must resolve through the group-scoped
/// [`reingest_contained_group`] pass instead.
enum SiblingFold {
    /// Before/after/enclosing arm — folded in place (boxed: `Node` is large,
    /// the marker variant carries nothing — clippy `large_enum_variant`).
    Folded(Box<Node>),
    /// Contained arm — deferred to the group resolution.
    Contained,
}

/// Rebuilds one non-edited same-file node at `next_version` per its position
/// relative to the changed range `[old_start, old_end)` — or returns
/// [`SiblingFold::Contained`] so the caller resolves it in the group pass.
/// See [`reingest_intersection_changeset`] for the five cases.
#[allow(clippy::too_many_arguments)]
fn fold_sibling(
    sibling: &Node,
    edit: &EditResult,
    post_bytes: &[u8],
    old_start: u64,
    old_end: u64,
    byte_delta: i64,
    line_delta: i64,
    next_version: Snapshot,
) -> Result<SiblingFold, ReingestError> {
    let mut node = sibling.clone();
    let id = node.core.id.clone();
    let locator = node
        .core
        .locator
        .as_mut()
        .ok_or_else(|| ReingestError::SiblingNotByteAddressable(id.clone()))?;

    if locator.file_path.as_str() != edit.path {
        return Err(ReingestError::PathMismatch {
            edit_path: edit.path.clone(),
            node_path: locator.file_path.to_string(),
        });
    }

    let (s, e) = (locator.start_byte, locator.end_byte);
    if e <= old_start {
        // Fully before the edit — offsets valid as-is, content untouched;
        // verify against live bytes rather than trust it.
        verify_span_hash(&id, post_bytes, s, e, &locator.region_hash)?;
    } else if s >= old_end {
        // Fully after — the whole span slides by the length delta; the moved
        // content must still hash to the stored region_hash.
        locator.start_byte = shift(&id, s, byte_delta)?;
        locator.end_byte = shift(&id, e, byte_delta)?;
        locator.start_line = shift_line(&id, locator.start_line, line_delta)?;
        locator.end_line = shift_line(&id, locator.end_line, line_delta)?;
        verify_span_hash(
            &id,
            post_bytes,
            locator.start_byte,
            locator.end_byte,
            &locator.region_hash,
        )?;
    } else if s <= old_start && e >= old_end {
        // Enclosing (a parent block) — start fixed, end slides by the delta.
        // Its bytes CONTAIN the changed range, so its content changed: the
        // region_hash MUST be recomputed from the live post-edit bytes,
        // never carried over stale.
        locator.end_byte = shift(&id, e, byte_delta)?;
        locator.end_line = shift_line(&id, locator.end_line, line_delta)?;
        locator.region_hash = span_hash(&id, post_bytes, locator.start_byte, locator.end_byte)?;
    } else if s >= old_start && e <= old_end {
        // Contained (a child of the edited decl) — its bytes were rewritten
        // wholesale; re-ingest it from a re-parse of the post-edit file,
        // resolved in the group pass. A child the edit
        // deleted closes its window instead.
        return Ok(SiblingFold::Contained);
    } else {
        return Err(ReingestError::AmbiguousOverlap {
            id,
            s,
            e,
            cs: old_start,
            ce: old_end,
        });
    }

    // Denormalized file hashes are stale for EVERY node in the file once its
    // bytes change — refresh unconditionally, now that the
    // node's own range is verified/recomputed against the same live bytes.
    locator.file_raw_hash = HashHex::parse(edit.new_file_raw_hash.as_str())?;
    locator.file_norm_hash = HashHex::parse(edit.new_file_norm_hash.as_str())?;
    locator.validate()?;

    node.version = SnapshotWindow::open(next_version);
    Ok(SiblingFold::Folded(Box::new(node)))
}

/// How one contained node resolved when a DEEPER contained node asks for it as
/// its stored container anchor — the cross-node consistency channel a child
/// reads to keep its fully-qualified path honest (RB2).
#[derive(Clone, Copy)]
enum ContainerResolution {
    /// Uniquely refreshed onto `blocks[_]` — a child directly nesting in this
    /// block keeps its qualified path.
    Block(usize),
    /// Deleted (zero post-edit candidates) — the container's identity is dead,
    /// so every child whose deepest tracked scope is this node is dead too.
    Closed,
    /// Zero-different or ambiguous (>1 candidates) — no single anchor exists; it
    /// fails loud on its own output row, so a child refuses to guess through it.
    Ambiguous,
}

/// Re-ingests EVERY node whose span lies strictly inside the changed range:
/// the edit rewrote their bytes, so each new locator can only come from
/// re-parsing the live post-edit file (intersecting nodes are RE-INGESTED,
/// never rejected). Returns one output node per `contained`
/// entry, in original order.
///
/// ## Identity rule — the fully-qualified path key (G3-R2 final fix)
///
/// Candidate identity = **(container path, name, grammar kind)**, never a
/// scope-blind subset. The (name, kind) pair alone is NOT identity: an impl
/// method `m` and a free `fn m` are the SAME (name, kind) in DIFFERENT scopes.
/// A contained node survives iff exactly one post-edit declaration shares its
/// name, grammar kind, AND its DIRECT container. Per node:
///
/// 1. Candidates = in-span declarations matching stored `name` (ingest's
///    `"anonymous"` fallback for nameless blocks). Zero of ANY kind → deleted →
///    window CLOSE.
/// 2. Legacy gate: `kind` not grammar-shaped (see [`has_grammar_kind`]) →
///    unverifiable → [`ReingestError::AmbiguousContained`] fail-loud.
/// 3. Kind filter runs UNCONDITIONALLY (`struct S` vs `impl S`).
/// 4. Direct-container anchor — the F2/F13/RB2/RB3 core. A candidate block is
///    kept ONLY if it DIRECTLY nests (no interposed parsed scope,
///    [`innermost_parsed_container`]) in the SAME container the node did:
///    - node's deepest TRACKED stored container = a contained node C
///      ([`deepest_stored_container`]): the candidate's direct parsed container
///      must be the block C refreshed onto. C CLOSED (renamed/deleted) → the
///      node's path is dead → CLOSE (RB2 — a child never anchors through a
///      container whose tracked identity closed in this same fold).
///    - no tracked stored container, but the EDIT TARGET is a scope whose
///      re-parsed block re-anchored ([`EditTarget::ScopeAnchored`]): the
///      candidate must directly nest in that block — a NEW inner scope
///      (`a::m` → `a::a::m`, RB3/F1; `a::m` → `a::b::m`, PROBE5) deepens the
///      path → CLOSE.
///    - no tracked stored container, EDIT TARGET is a scope whose re-parsed
///      block could NOT be re-anchored — renamed, kind-changed, or trailing
///      content moved its end ([`EditTarget::ScopeLost`], V5-round3 A/B): the
///      scope's stored identity is gone, so its direct children CLOSE — NEVER
///      the file-root sparse arm. This is the None-overload fix: a lost scope
///      block is a dead named target, not a file-root edit, so it must not
///      fall through to sparse tolerance.
///    - no tracked stored container AND the edit target is the file/source-file
///      root ([`EditTarget::FileRoot`], no whole-file block emitted): sparse-
///      tolerant — a new OUTER scope is indistinguishable from a pre-existing
///      untracked ancestor (partial ingest), so refresh (PROBE5-outer).
///
///    Resolution runs OUTER→INNER (largest stored span first) so C is resolved
///    before any child consults it.
/// 5. Contention: one block claimed by SEVERAL contained nodes resolves to the
///    unique claimant whose stored `region_hash` equals the block's (content-
///    identical survivor); no unique content owner →
///    [`ReingestError::ContestedContained`].
/// 6. Verdict per node: zero qualified candidates → window CLOSE (deletion);
///    exactly one → locator refresh; several →
///    [`ReingestError::AmbiguousContained`]. NEVER a scope-blind refresh.
#[allow(clippy::too_many_arguments)]
fn reingest_contained_group(
    contained: &[&Node],
    blocks: &[Block],
    in_span: &[usize],
    edit: &EditResult,
    post_bytes: &[u8],
    edit_target: EditTarget,
    old_start: u64,
    old_end: u64,
    next_version: Snapshot,
) -> Result<Vec<Node>, ReingestError> {
    // `blocks`/`in_span`/`edit_target` are pre-computed by the caller from ONE
    // post-edit parse (so the twin-ambiguity reject fires even with zero
    // children); only in-span blocks discriminate — everything at/beyond the
    // changed range encloses EVERY candidate equally.
    if contained.is_empty() {
        return Ok(Vec::new());
    }

    // Resolve OUTER→INNER so each node's deepest tracked container is already
    // resolved when the node consults it (step 4 cross-node consistency). A
    // container encloses its children, so a larger stored span sorts first.
    let mut order: Vec<usize> = (0..contained.len()).collect();
    let span_of = |n: &Node| {
        n.core
            .locator
            .as_ref()
            .map_or((0u64, 0u64), |l| (l.start_byte, l.end_byte))
    };
    order.sort_by(|&i, &j| {
        let (ai, ei) = span_of(contained[i]);
        let (aj, ej) = span_of(contained[j]);
        ai.cmp(&aj).then(ej.cmp(&ei))
    });
    let mut candidates: Vec<Vec<usize>> = vec![Vec::new(); contained.len()];
    // Init sentinel `Ambiguous` is never read: outer→inner order guarantees a
    // container is resolved before any child reads its slot.
    let mut anchors: Vec<ContainerResolution> =
        vec![ContainerResolution::Ambiguous; contained.len()];
    for &ni in &order {
        let cand = qualified_candidates(
            contained[ni],
            blocks,
            in_span,
            contained,
            &anchors,
            edit_target,
            old_start,
            old_end,
        )?;
        anchors[ni] = match cand.len() {
            0 => ContainerResolution::Closed,
            1 => ContainerResolution::Block(cand[0]),
            _ => ContainerResolution::Ambiguous,
        };
        candidates[ni] = cand;
    }

    // Cross-node contention: a block may be won by AT MOST one identity —
    // two open rows sharing a span is the exact corruption this pass exists
    // to prevent. BTreeMap keeps the error (if any) deterministic.
    let mut claims: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (ni, cand) in candidates.iter().enumerate() {
        for &bi in cand {
            claims.entry(bi).or_default().push(ni);
        }
    }
    for (bi, contenders) in &claims {
        if contenders.len() < 2 {
            continue;
        }
        let winners: Vec<usize> = contenders
            .iter()
            .copied()
            .filter(|&ni| {
                contained[ni]
                    .core
                    .locator
                    .as_ref()
                    .is_some_and(|l| l.region_hash.as_str() == blocks[*bi].region_hash)
            })
            .collect();
        match winners.as_slice() {
            [winner] => {
                for &ni in contenders {
                    if ni != *winner {
                        candidates[ni].retain(|b| b != bi);
                    }
                }
            }
            _ => {
                return Err(ReingestError::ContestedContained {
                    s: blocks[*bi].start_byte as u64,
                    e: blocks[*bi].end_byte as u64,
                    count: contenders.len(),
                });
            }
        }
    }

    let mut out = Vec::with_capacity(contained.len());
    for (node, cand) in contained.iter().zip(&candidates) {
        out.push(match cand.as_slice() {
            // Fully-qualified identity has no post-edit match — deleted;
            // close forward-only (history row remains).
            [] => close_deleted(node, next_version)?,
            [bi] => refresh_from_block(node, &blocks[*bi], edit, post_bytes, next_version)?,
            many => {
                return Err(ReingestError::AmbiguousContained {
                    id: node.core.id.clone(),
                    count: many.len(),
                });
            }
        });
    }
    Ok(out)
}

/// One-shot re-parse of the live post-edit bytes into the items ingest cuts —
/// each with the block above it and the `attaching` blocks it takes in
/// ([`item_blocks`]), so a re-parsed span is the span ingest stores — beside
/// where each item's declaration starts inside its span. bage already
/// parse-gated the commit, so a failure here means an external mutation
/// between commit and fold.
///
/// bage's outline holds no Markdown sections, so a Markdown file's blocks are
/// ingest's own sections under the kind ingest stores them as. Without them
/// every section inside the changed range has no post-edit match, which reads
/// as "deleted" and closes it.
fn parse_post_blocks(
    edit: &EditResult,
    post_bytes: &[u8],
    attaching: &Attaching,
) -> Result<(Vec<Block>, Vec<usize>), ReingestError> {
    let lang = Lang::for_file(&edit.path, post_bytes);
    if lang == Lang::Markdown {
        let sections = hylla_ingest::builder::markdown_sections(post_bytes).map_err(|source| {
            ReingestError::Parse {
                path: edit.path.clone(),
                source,
            }
        })?;
        return Ok(sections
            .into_iter()
            .map(|s| {
                let block = Block {
                    kind: MARKDOWN_SECTION_KIND.to_owned(),
                    name: s.title,
                    start_line: s.start_line,
                    end_line: s.end_line,
                    start_byte: s.start_byte,
                    end_byte: s.end_byte,
                    region_hash: hash_region(post_bytes, s.start_byte, s.end_byte),
                    content: String::new(),
                };
                let start = block.start_byte;
                (block, start)
            })
            .unzip());
    }
    let tree = Adapter::new()
        .parse(lang, post_bytes)
        .map_err(|source| ReingestError::Parse {
            path: edit.path.clone(),
            source,
        })?;
    let opened = OpenedFile {
        path: edit.path.clone(),
        lang,
        tree,
    };
    Ok(item_blocks(&opened, attaching.kinds(lang.name()))
        .into_iter()
        .map(|item| (item.placed.block, item.own_start))
        .unzip())
}

/// One contained node's qualified candidate blocks (indices into `blocks`):
/// in-span + name + unconditional grammar-kind filter + DIRECT-container anchor
/// — steps 1-4 of [`reingest_contained_group`]'s identity rule. `anchors`
/// carries the already-resolved outer containers (outer→inner processing).
#[allow(clippy::too_many_arguments)]
fn qualified_candidates(
    node: &Node,
    blocks: &[Block],
    in_span: &[usize],
    contained: &[&Node],
    anchors: &[ContainerResolution],
    edit_target: EditTarget,
    old_start: u64,
    old_end: u64,
) -> Result<Vec<usize>, ReingestError> {
    let name = node.core.name.as_str();
    let name_matched: Vec<usize> = in_span
        .iter()
        .copied()
        .filter(|&i| block_name(&blocks[i]) == name)
        .collect();

    // A kind the re-parse cannot carry is unverifiable whatever the name
    // count: zero survivors may only mean the parse emits nothing of that
    // kind, so a close would delete a live node, and one survivor cannot be
    // kind-checked. Fail loud before reading either as an answer.
    let kind = node.core.kind.as_str();
    if !has_grammar_kind(kind) {
        return Err(ReingestError::AmbiguousContained {
            id: node.core.id.clone(),
            count: name_matched.len(),
        });
    }

    // No same-named declaration of ANY kind survives — identity deleted.
    if name_matched.is_empty() {
        return Ok(Vec::new());
    }
    let kind_matched: Vec<usize> = name_matched
        .into_iter()
        .filter(|&i| kind_matches(kind, &blocks[i].kind))
        .collect();
    if kind_matched.is_empty() {
        return Ok(Vec::new());
    }

    // Direct-container anchor: the parsed block a surviving candidate must
    // DIRECTLY nest in (no interposed new scope). See rule step 4.
    let required = match deepest_stored_container(node, contained, old_start, old_end) {
        // Deepest tracked scope = another contained node C: bind to the block C
        // refreshed onto. C deleted/ambiguous ⇒ this node's path is dead (RB2).
        Some(ci) => match anchors[ci] {
            ContainerResolution::Block(cb) => Some(cb),
            ContainerResolution::Closed | ContainerResolution::Ambiguous => {
                return Ok(Vec::new());
            }
        },
        None => match edit_target {
            // Edit target is a scope whose block re-anchored — its direct
            // children must remain direct (a new interposed scope deepens the
            // path, RB3/F1/PROBE5).
            EditTarget::ScopeAnchored(eb) => Some(eb),
            // Edit target is a scope that could NOT re-anchor (rename / kind
            // change / trailing content pushed its block end) — its stored
            // identity is gone, so its direct children CLOSE, never the
            // file-root sparse arm (V5-round3 A/B None-overload fix).
            EditTarget::ScopeLost => return Ok(Vec::new()),
            // File/source-file root — sparse-tolerant, no scope anchor to
            // enforce (a new OUTER scope is indistinguishable from an untracked
            // pre-existing ancestor, PROBE5-outer).
            EditTarget::FileRoot => return Ok(kind_matched),
        },
    };
    Ok(kind_matched
        .into_iter()
        .filter(|&i| innermost_parsed_container(blocks, in_span, i) == required)
        .collect())
}

/// The index (into `contained`) of `node`'s DEEPEST tracked stored container —
/// the innermost same-file node strictly enclosing it, in-range and grammar-
/// kinded — or `None` when `node`'s nearest tracked scope is the edit target
/// itself (root). Pre-edit spans, containment by proper byte-range enclosure
/// (the well-nested-CST property `hylla-ingest`'s `ids::nest` leans on).
/// Restricted to containers strictly inside the changed range: the edit target
/// and anything enclosing it contain EVERY contained node equally (zero
/// discriminating power) and are ABOVE the deepest tracked scope (sparse-
/// tolerated). Non-grammar-kind containers are skipped — an unverifiable
/// element is treated as absent, never guessed.
fn deepest_stored_container(
    node: &Node,
    contained: &[&Node],
    old_start: u64,
    old_end: u64,
) -> Option<usize> {
    let loc = node.core.locator.as_ref()?;
    let (ns, ne) = (loc.start_byte, loc.end_byte);
    contained
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let l = c.core.locator.as_ref()?;
            let (s, e) = (l.start_byte, l.end_byte);
            let in_range = s >= old_start && e <= old_end && !(s == old_start && e == old_end);
            let encloses = s <= ns && ne <= e && !(s == ns && e == ne);
            (in_range && encloses && has_grammar_kind(c.core.kind.as_str())).then_some((s, e, i))
        })
        // Well-nested: deepest = greatest start, then smallest end (tie-break).
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)))
        .map(|(_, _, i)| i)
}

/// The index (into `blocks`) of `target`'s INNERMOST in-span parsed container —
/// the smallest block strictly enclosing it — or `None` when `target` is a
/// direct child of the changed range (no interposed parsed scope). Unlike the
/// old span-blind exclusion, the edit target's own re-parsed block is NOT
/// dropped here: when the edit target is a scope, that block is the legitimate
/// direct container of its children, and dropping it wrongly promoted a child
/// past its own container (PROBE4/RB3). Well-nested spans → the max-by-start
/// enclosing block is unambiguously the innermost.
fn innermost_parsed_container(blocks: &[Block], in_span: &[usize], target: usize) -> Option<usize> {
    let t = &blocks[target];
    in_span
        .iter()
        .copied()
        .filter(|&i| i != target)
        .filter(|&i| {
            let b = &blocks[i];
            b.start_byte <= t.start_byte
                && t.end_byte <= b.end_byte
                && !(b.start_byte == t.start_byte && b.end_byte == t.end_byte)
        })
        .max_by(|&a, &b| {
            blocks[a]
                .start_byte
                .cmp(&blocks[b].start_byte)
                .then(blocks[b].end_byte.cmp(&blocks[a].end_byte))
        })
}

/// What the coordinator named as the edit target — the EXPLICIT discriminator a
/// direct child with no tracked stored container reads to decide its fate. It
/// is derived from the edited node's OWN stored identity ([`classify_edit_
/// target`]), NOT inferred from whether a re-parsed block matched the changed
/// span. That inference overloaded a single `None` (V5-round3): a scope whose
/// block was renamed, kind-changed, or pushed off the region end by trailing
/// content read identically to a genuine file-root edit and wrongly took the
/// sparse-tolerant child arm. Splitting the two apart is the fix.
#[derive(Clone, Copy)]
enum EditTarget {
    /// The whole-file / source-file node — bage emits no whole-file block, so a
    /// direct child with no tracked scope container is sparse-tolerant: a new
    /// OUTER scope is indistinguishable from an untracked pre-existing ancestor
    /// (PROBE5-outer).
    FileRoot,
    /// A named scope (mod/impl/fn) whose re-parsed block re-anchored at this
    /// index into `blocks`: its direct children must stay direct in that block.
    ScopeAnchored(usize),
    /// A named scope whose re-parsed block could NOT be re-anchored — renamed,
    /// kind-changed, or trailing content moved its end. Its stored identity is
    /// gone, so its direct children CLOSE — never the file-root sparse arm
    /// (V5-round3 A/B).
    ScopeLost,
}

/// Classifies the coordinator's named edit target from its stored `(kind,
/// name)`. A file/source-file root ([`is_file_root_kind`]) → [`EditTarget::
/// FileRoot`]; any named scope re-anchors via [`edited_scope_block`] →
/// [`EditTarget::ScopeAnchored`] when its block survives, else [`EditTarget::
/// ScopeLost`]. This replaces the former span-match inference so a lost scope
/// block can never masquerade as a file-root edit (V5-round3 None-overload).
fn classify_edit_target(
    blocks: &[Block],
    in_span: &[usize],
    edited_kind: &str,
    edited_name: &str,
) -> Result<EditTarget, ReingestError> {
    if is_file_root_kind(edited_kind) {
        return Ok(EditTarget::FileRoot);
    }
    Ok(
        match edited_scope_block(blocks, in_span, edited_kind, edited_name) {
            EditedScope::Block(i) => EditTarget::ScopeAnchored(i),
            EditedScope::Missing => EditTarget::ScopeLost,
            // Two blocks with an IDENTICAL fully-qualified identity — no outermost
            // pick can be trusted; a silent `min_by` here closed a live child in
            // the non-picked twin (V5-round5 D1). Fail loud.
            EditedScope::Ambiguous(count) => {
                return Err(ReingestError::AmbiguousEditTarget {
                    kind: edited_kind.to_string(),
                    name: edited_name.to_string(),
                    count,
                });
            }
        },
    )
}

/// How the named scope edit target re-anchors in the post-edit blocks — the
/// result of [`edited_scope_block`].
enum EditedScope {
    /// Exactly one outermost block carries the target's fully-qualified
    /// identity — the legitimate re-anchor (incl. genuine `mod a { mod a {} }`
    /// nesting, where only the outer shares the target's chain).
    Block(usize),
    /// No `(kind, name)` survivor — renamed / kind-changed ⇒ [`EditTarget::
    /// ScopeLost`].
    Missing,
    /// ≥2 in-span blocks share an IDENTICAL fully-qualified (scope-chain, kind,
    /// name) identity — genuinely ambiguous, fail loud (V5-round5 D1). Count.
    Ambiguous(usize),
}

/// Whether stored `kind` names the whole-file / source-file root — the ONLY
/// edit target for which a direct child with no tracked scope container is
/// sparse-tolerant. Matched by the grammar-kind suffix: tree-sitter roots parse
/// as `source_file`; ingest's own non-parsed file node is `file.Source`. A named
/// scope (mod/impl/fn) is NEVER a root, so its children re-anchor or CLOSE
/// rather than fall through to sparse tolerance (V5-round3 None-overload fix).
fn is_file_root_kind(kind: &str) -> bool {
    let suffix = kind.split_once('.').map_or(kind, |(_, rest)| rest);
    suffix == "source_file" || suffix == "File"
}

/// Re-anchors the named scope edit target among the in-span re-parsed blocks by
/// `(kind, name)`. Anchors by start/containment, NEVER `end_byte` equality —
/// trailing content inside the changed range (`mod a { .. } // tail`, V5-round3
/// B) legally pushes the block end short of `changed_end`, and the old exact-end
/// predicate mis-read that as "no such block" → file-root overload.
///
/// [`EditedScope::Missing`] ⇒ no `(kind, name)` survivor (renamed/kind-changed,
/// V5-round3 A) ⇒ [`EditTarget::ScopeLost`]. A file-root edit never reaches here
/// — [`classify_edit_target`] short-circuits on [`is_file_root_kind`], so a real
/// container spanning exactly the changed range (whole-file edit dropping the
/// trailing newline, PROBE4) is not mistaken for the edit target.
///
/// When several blocks match `(kind, name)`, the OUTERMOST (smallest start, then
/// largest end) is the re-anchor — UNLESS two of them carry an IDENTICAL parsed
/// scope-chain, i.e. the SAME fully-qualified identity (`mod a {} mod a { .. }`):
/// then no outermost pick can be trusted and it is [`EditedScope::Ambiguous`]
/// (V5-round5 D1). Genuine outer/inner nesting (`mod a { mod a {} }`) carries
/// DISTINCT chains (`[]` vs `[a]`) and stays unambiguous.
fn edited_scope_block(
    blocks: &[Block],
    in_span: &[usize],
    edited_kind: &str,
    edited_name: &str,
) -> EditedScope {
    let matched: Vec<usize> = in_span
        .iter()
        .copied()
        .filter(|&i| {
            kind_matches(edited_kind, &blocks[i].kind) && block_name(&blocks[i]) == edited_name
        })
        .collect();
    if matched.is_empty() {
        return EditedScope::Missing;
    }
    // Identity collision: two matched blocks sharing an identical parsed
    // scope-chain are the SAME fully-qualified declaration — a duplicate identity
    // the outermost pick would silently disambiguate wrong (closing a live child
    // in the non-picked twin). Distinct chains = genuine nesting, unambiguous.
    for (x, &i) in matched.iter().enumerate() {
        for &j in &matched[x + 1..] {
            if block_scope_chain(blocks, in_span, i) == block_scope_chain(blocks, in_span, j) {
                return EditedScope::Ambiguous(matched.len());
            }
        }
    }
    let outer = matched
        .into_iter()
        .min_by(|&a, &b| {
            blocks[a]
                .start_byte
                .cmp(&blocks[b].start_byte)
                .then(blocks[b].end_byte.cmp(&blocks[a].end_byte))
        })
        .expect("matched is non-empty");
    EditedScope::Block(outer)
}

/// The outer→inner `(kind, name)` chain of `target`'s enclosing in-span parsed
/// containers — the parsed side of the fully-qualified identity. Two same-
/// `(kind, name)` blocks with EQUAL chains are the same qualified declaration
/// (ambiguous, V5-round5 D1); DISTINCT chains are genuine nesting. Walks
/// [`innermost_parsed_container`] to the changed-range root.
fn block_scope_chain<'a>(
    blocks: &'a [Block],
    in_span: &[usize],
    target: usize,
) -> Vec<(&'a str, &'a str)> {
    let mut chain = Vec::new();
    let mut cur = target;
    while let Some(parent) = innermost_parsed_container(blocks, in_span, cur) {
        chain.push((blocks[parent].kind.as_str(), block_name(&blocks[parent])));
        cur = parent;
    }
    chain.reverse();
    chain
}

/// Refreshes one surviving contained node's locator from its uniquely
/// matched post-edit block — same identity, new span/lines/cols/hashes, new
/// open window at `next_version`.
fn refresh_from_block(
    sibling: &Node,
    block: &Block,
    edit: &EditResult,
    post_bytes: &[u8],
    next_version: Snapshot,
) -> Result<Node, ReingestError> {
    let mut node = sibling.clone();
    let locator = node
        .core
        .locator
        .as_mut()
        .ok_or_else(|| ReingestError::SiblingNotByteAddressable(sibling.core.id.clone()))?;
    locator.start_byte = block.start_byte as u64;
    locator.end_byte = block.end_byte as u64;
    locator.start_line = block.start_line as u32;
    locator.end_line = block.end_line as u32;
    locator.start_col = byte_col(post_bytes, block.start_byte);
    locator.end_col = byte_col(post_bytes, block.end_byte);
    locator.region_hash = HashHex::parse(block.region_hash.as_str())?;
    locator.file_raw_hash = HashHex::parse(edit.new_file_raw_hash.as_str())?;
    locator.file_norm_hash = HashHex::parse(edit.new_file_norm_hash.as_str())?;
    locator.validate()?;
    node.version = SnapshotWindow::open(next_version);
    Ok(node)
}

/// Closes a contained node the edit deleted: version window closed
/// forward-only at `next_version` (history row remains), locator untouched.
fn close_deleted(sibling: &Node, next_version: Snapshot) -> Result<Node, ReingestError> {
    let mut closed = sibling.clone();
    closed.version = sibling.version.close(next_version)?;
    Ok(closed)
}

/// Whether `node_kind` carries a bage grammar-kind suffix [`kind_matches`]
/// can meaningfully filter against parsed block kinds: `<domain>.<suffix>`
/// (or a bare kind) whose suffix is lowercase snake_case — tree-sitter
/// grammar kinds' shape (`struct_item`, `function_declaration`). Ingest
/// mints `code.<grammar_kind>` so real nodes pass; hand-minted/legacy kinds
/// (`code.Function`) fail and MUST NOT be kind-filtered — they would
/// zero-match every block and read as "deleted". A Markdown section passes
/// too: [`parse_post_blocks`] emits its blocks under that very kind.
fn has_grammar_kind(node_kind: &str) -> bool {
    if node_kind == MARKDOWN_SECTION_KIND {
        return true;
    }
    let suffix = node_kind
        .split_once('.')
        .map_or(node_kind, |(_, rest)| rest);
    !suffix.is_empty()
        && suffix
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A block's effective identity name — mirrors `hylla-ingest`'s
/// nameless-block fallback so re-ingest matching agrees with how the node was
/// minted.
fn block_name(block: &Block) -> &str {
    if block.name.is_empty() {
        "anonymous"
    } else {
        &block.name
    }
}

/// Whether a stored node `kind` names grammar kind `block_kind` — ingest
/// mints `code.<grammar_kind>` (`hylla-ingest` `decl_node`), so the suffix
/// after the first `.` is the grammar kind.
fn kind_matches(node_kind: &str, block_kind: &str) -> bool {
    node_kind == block_kind
        || node_kind
            .split_once('.')
            .is_some_and(|(_, rest)| rest == block_kind)
}

/// `hash_region` over `post[s..e)` with typed bounds errors instead of the
/// helper's caller-bug panic.
fn span_hash(
    id: &hylla_model::NodeId,
    post: &[u8],
    s: u64,
    e: u64,
) -> Result<HashHex, ReingestError> {
    let (su, eu) = span_bounds(id, post, s, e)?;
    Ok(HashHex::parse(hash_region(post, su, eu))?)
}

/// Verifies that `post[s..e)` still hashes to `expected` — the stale-graph
/// tripwire for disjoint siblings whose content must not have changed.
fn verify_span_hash(
    id: &hylla_model::NodeId,
    post: &[u8],
    s: u64,
    e: u64,
    expected: &HashHex,
) -> Result<(), ReingestError> {
    let (su, eu) = span_bounds(id, post, s, e)?;
    if hash_region(post, su, eu) != expected.as_str() {
        return Err(ReingestError::StaleSiblingRange {
            id: id.clone(),
            s,
            e,
        });
    }
    Ok(())
}

/// Converts a `u64` span to checked `usize` bounds within `post`.
fn span_bounds(
    id: &hylla_model::NodeId,
    post: &[u8],
    s: u64,
    e: u64,
) -> Result<(usize, usize), ReingestError> {
    let oob = || ReingestError::SpanOutOfBounds {
        id: id.clone(),
        s,
        e,
        len: post.len() as u64,
    };
    let su = usize::try_from(s).map_err(|_| oob())?;
    let eu = usize::try_from(e).map_err(|_| oob())?;
    if su > eu || eu > post.len() {
        return Err(oob());
    }
    Ok((su, eu))
}

/// The 0-based byte column of `byte_offset` within its line — same derivation
/// `hylla-ingest` uses when minting locators, so refreshed contained children
/// keep the convention.
fn byte_col(src: &[u8], byte_offset: usize) -> u32 {
    let bound = byte_offset.min(src.len());
    let line_start = src[..bound]
        .iter()
        .rposition(|&b| b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    (bound - line_start) as u32
}

/// Adds signed `delta` to a `u64` byte offset, erroring rather than wrapping
/// on underflow (SPEC fail-loud: a negative offset is a stale-graph signal, not
/// a valid position).
fn shift(id: &hylla_model::NodeId, value: u64, delta: i64) -> Result<u64, ReingestError> {
    #[allow(clippy::cast_possible_wrap)]
    let shifted = value as i64 + delta;
    u64::try_from(shifted).map_err(|_| ReingestError::ShiftUnderflow {
        id: id.clone(),
        delta,
        value,
    })
}

/// [`shift`] for a 1-indexed `u32` line number.
fn shift_line(id: &hylla_model::NodeId, value: u32, delta: i64) -> Result<u32, ReingestError> {
    let shifted = i64::from(value) + delta;
    u32::try_from(shifted).map_err(|_| ReingestError::ShiftUnderflow {
        id: id.clone(),
        delta,
        value: u64::from(value),
    })
}

#[cfg(test)]
mod tests {
    use bage::hashing::{XxHasher, norm_hash, raw_hash};
    use bage::region::hash_region;
    use camino::Utf8PathBuf;
    use hylla_model::{
        ArtifactRef, Enrichment, EnrichmentStatus, Locator, NodeCore, NodeIdBuilder, Scope,
    };
    use hylla_storage::WorkingSetOpIdentity;
    use pretty_assertions::assert_eq;

    use super::*;

    const SRC: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn locator_for(path: &str, src: &str, needle: &str) -> Locator {
        let start = src.find(needle).unwrap();
        let end = start + needle.len();
        Locator {
            file_path: Utf8PathBuf::from(path),
            start_byte: start as u64,
            end_byte: end as u64,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 0,
            region_hash: HashHex::parse(hash_region(src.as_bytes(), start, end)).unwrap(),
            file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
            file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
        }
    }

    fn enriched_node(path: &str) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment("main.go/a").build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: "a".into(),
                locator: Some(locator_for(path, SRC, "func a() {}")),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: Some(Enrichment {
                algo_provenance: "summarize@0.1.0".into(),
                algo_version: "v1".into(),
                review_due: false,
                last_reviewed_at: None,
                review_pass: 1,
                status: EnrichmentStatus::Enriched,
                summary: "a does the thing".to_string(),
            }),
            position: None,
        }
    }

    fn edit_result(path: &str, changed: &str) -> EditResult {
        edit_result_with_bytes(path, changed).0
    }

    /// Like [`edit_result`] but also returns the post-edit file bytes the
    /// intersection fold grounds itself in.
    fn edit_result_with_bytes(path: &str, changed: &str) -> (EditResult, String) {
        let start = SRC.find("func a() {}").unwrap();
        let new_src = SRC.replacen("func a() {}", changed, 1);
        let end = start + changed.len();
        let result = EditResult {
            path: path.to_string(),
            changed_start: start,
            changed_end: end,
            new_region_hash: hash_region(new_src.as_bytes(), start, end),
            new_file_raw_hash: raw_hash(&XxHasher, new_src.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, new_src.as_bytes()),
            new_start_line: 3,
            new_end_line: 3,
        };
        (result, new_src)
    }

    #[test]
    fn reingest_updates_locator_and_preserves_enrichment_and_identity() {
        let path = "main.go";
        let existing = enriched_node(path);
        let edit = edit_result(path, "func a() { return }");

        let updated = reingest_node(&existing, &edit, Snapshot::new(2)).unwrap();

        assert_eq!(updated.core.id, existing.core.id, "identity is unchanged");
        assert_eq!(updated.core.kind, existing.core.kind);
        assert_eq!(updated.core.name, existing.core.name);
        assert_eq!(
            updated.enrichment, existing.enrichment,
            "structural reingest must NOT touch enrichment — summaries untouched"
        );

        let locator = updated.core.locator.as_ref().unwrap();
        assert_eq!(locator.start_byte, edit.changed_start as u64);
        assert_eq!(locator.end_byte, edit.changed_end as u64);
        assert_eq!(locator.region_hash.as_str(), edit.new_region_hash);
        assert_eq!(locator.file_raw_hash.as_str(), edit.new_file_raw_hash);
        assert_ne!(
            locator.region_hash,
            existing.core.locator.unwrap().region_hash,
            "region_hash actually changed"
        );

        assert!(updated.version.is_open());
        assert_eq!(updated.version.snapshot_start, Snapshot::new(2));
    }

    /// The attaching kinds these folds re-parse by: a Rust outer attribute, a
    /// Python decorated definition and a TypeScript decorator are the item's.
    fn attaching() -> Attaching {
        let kinds = |kinds: &[&str]| {
            kinds
                .iter()
                .map(|&kind| kind.to_owned())
                .collect::<std::collections::BTreeSet<_>>()
        };
        Attaching::new([
            ("rust".to_owned(), kinds(&["attribute_item"])),
            ("python".to_owned(), kinds(&["decorated_definition"])),
            (
                "typescript".to_owned(),
                kinds(&["decorator", "export_statement"]),
            ),
        ])
    }

    /// A node of `kind` named `name` at `locator`.
    fn node_over(kind: &str, name: &str, locator: Locator) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact)
                    .segment(format!("lib.rs/{kind}/{name}"))
                    .build(),
                scope: Scope::Artifact(artifact),
                kind: format!("code.{kind}").into(),
                name: name.into(),
                locator: Some(locator),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        }
    }

    /// The (kind, name, locator) of every item ingest cuts from `src`.
    fn ingested(src: &str) -> Vec<(String, String, Locator)> {
        hylla_ingest::FileParser::with_attaching(attaching())
            .parse_bytes(camino::Utf8Path::new("lib.rs"), src.as_bytes())
            .unwrap()
            .blocks
            .into_iter()
            .map(|b| (b.kind, b.name, b.locator))
            .collect()
    }

    /// An edit of an impl re-derives the method inside it from the re-parse:
    /// the method keeps the doc comment and attribute above it, exactly the
    /// span a fresh ingest of the edited file stores.
    #[test]
    fn a_contained_item_refreshes_onto_the_span_ingest_cuts() {
        let before = "impl A {\n    /// m\n    #[inline]\n    fn m() {}\n}\n";
        let changed = "impl A {\n    /// m, changed\n    #[inline]\n    fn m() {}\n}";
        let after = format!("{changed}\n");
        let nodes: Vec<Node> = ingested(before)
            .into_iter()
            .map(|(kind, name, locator)| node_over(&kind, &name, locator))
            .collect();
        assert_eq!(nodes.len(), 2, "the impl and its method: {nodes:#?}");
        let edit = EditResult {
            path: "lib.rs".to_owned(),
            changed_start: 0,
            changed_end: changed.len(),
            new_region_hash: hash_region(after.as_bytes(), 0, changed.len()),
            new_file_raw_hash: raw_hash(&XxHasher, after.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, after.as_bytes()),
            new_start_line: 1,
            new_end_line: 5,
        };
        let cs = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &nodes[0].core.id,
            &nodes,
            &edit,
            after.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap();
        let method = cs
            .nodes
            .iter()
            .find(|n| n.core.id == nodes[1].core.id)
            .expect("the method folds");
        assert!(method.version.is_open(), "the method survives the edit");
        let fresh = ingested(&after)
            .into_iter()
            .find(|(kind, ..)| kind == "function_item")
            .expect("the method parses")
            .2;
        let refreshed = method.core.locator.as_ref().expect("locator");
        assert_eq!(
            (
                refreshed.start_byte,
                refreshed.end_byte,
                &refreshed.region_hash
            ),
            (fresh.start_byte, fresh.end_byte, &fresh.region_hash)
        );
        assert_eq!(
            refreshed.start_byte as usize,
            after.find("/// m, changed").unwrap(),
            "the method starts at its doc comment's first token"
        );
    }

    /// A Markdown file's text above its first heading is a plain-text chunk
    /// under the file. An edit of the section below it slides nothing and
    /// keeps the chunk open over its own bytes; an edit of the chunk itself
    /// refreshes it and slides the section after it.
    #[test]
    fn a_markdown_chunk_above_the_first_heading_folds_with_its_file() {
        let before = "Intro.\n\n# A\nBody.\n";
        let nodes: Vec<Node> = hylla_ingest::builder::DocBuilder::new(
            hylla_ingest::SplitSize::declared(std::num::NonZeroUsize::new(4000).expect("positive")),
        )
        .build_bytes(
            &artifact(),
            Snapshot::new(1),
            camino::Utf8Path::new("notes.md"),
            before.as_bytes(),
        )
        .expect("build markdown")
        .nodes
        .into_iter()
        .filter(|n| n.core.locator.is_some())
        .collect();
        let of_kind = |kind: &str| {
            nodes
                .iter()
                .find(|n| n.core.kind.as_str() == kind)
                .unwrap_or_else(|| panic!("a {kind} node"))
                .core
                .id
                .clone()
        };
        let (chunk, section) = (
            of_kind(hylla_ingest::builder::plain::PLAIN_TEXT_CHUNK_KIND),
            of_kind(MARKDOWN_SECTION_KIND),
        );
        let rows = [
            (
                "the section edited",
                &section,
                "Intro.\n\n# A\nOther body.\n",
                (0usize, "Intro.\n\n".len()),
                ("Intro.\n\n".len(), "Intro.\n\n# A\nOther body.\n".len()),
            ),
            (
                "the chunk edited",
                &chunk,
                "Changed intro.\n\n# A\nBody.\n",
                (0, "Changed intro.\n\n".len()),
                (
                    "Changed intro.\n\n".len(),
                    "Changed intro.\n\n# A\nBody.\n".len(),
                ),
            ),
        ];
        let mut wrong = Vec::new();
        for (case, edited, post, chunk_span, section_span) in rows {
            let (start, end) = if edited == &chunk {
                chunk_span
            } else {
                section_span
            };
            let cs = reingest_intersection_changeset(
                Scope::Artifact(artifact()),
                edited,
                &nodes,
                &edit_in("notes.md", post, start, end),
                post.as_bytes(),
                &attaching(),
                Snapshot::new(2),
            )
            .unwrap_or_else(|e| panic!("{case}: {e}"));
            for (id, (s, e)) in [(&chunk, chunk_span), (&section, section_span)] {
                let folded = cs.nodes.iter().find(|n| &n.core.id == id).expect("folded");
                let at = folded.core.locator.as_ref().expect("located");
                if !folded.version.is_open() || (at.start_byte, at.end_byte) != (s as u64, e as u64)
                {
                    wrong.push(format!(
                        "{case}: {id} open {} at {}..{}",
                        folded.version.is_open(),
                        at.start_byte,
                        at.end_byte
                    ));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// An edit result for `post`, whose bytes `start..end` the edit wrote.
    fn edit_over(post: &str, start: usize, end: usize) -> EditResult {
        edit_in("lib.rs", post, start, end)
    }

    /// An edit result for `post` at `path`, whose bytes `start..end` the
    /// edit wrote.
    fn edit_in(path: &str, post: &str, start: usize, end: usize) -> EditResult {
        let line = |at: usize| post[..at].matches('\n').count() + 1;
        EditResult {
            path: path.to_owned(),
            changed_start: start,
            changed_end: end,
            new_region_hash: hash_region(post.as_bytes(), start, end),
            new_file_raw_hash: raw_hash(&XxHasher, post.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, post.as_bytes()),
            new_start_line: line(start),
            new_end_line: line(end),
        }
    }

    /// The edit anchor tolerates what sits before a declaration. A store cut
    /// by an earlier rule holds an item over its declaration alone, below its
    /// doc comment, attribute or decorator, or from its line start, over its
    /// indentation. An edit of the item re-parses it with the block above it,
    /// from that block's first token, so its span starts before or after the
    /// stored one: the fold finds it by where its declaration starts, and the
    /// item keeps its node.
    #[test]
    fn an_edited_item_keeps_its_node_wherever_its_stored_span_starts() {
        type Case = (
            &'static str,
            &'static str,
            &'static str,
            (&'static str, &'static str),
            (&'static str, &'static str),
            &'static str,
            &'static str,
        );
        // (case, path, source, its container, the item, the item's stored
        // span, what the edit writes over it)
        let cases: [Case; 4] = [
            (
                "a Rust method below its doc comment and attribute",
                "lib.rs",
                "impl A {\n    /// m\n    #[inline]\n    fn m() {}\n}\n",
                ("impl_item", "A"),
                ("function_item", "m"),
                "fn m() {}",
                "fn m() { 1 }",
            ),
            (
                "a Rust method stored from its line start",
                "lib.rs",
                "impl A {\n    /// m\n    fn m() {}\n}\n",
                ("impl_item", "A"),
                ("function_item", "m"),
                "    /// m\n    fn m() {}",
                "    /// m\n    fn m() { 1 }",
            ),
            (
                "a Python method below its decorator",
                "m.py",
                "class A:\n    @staticmethod\n    def m():\n        pass\n",
                ("class_definition", "A"),
                ("function_definition", "m"),
                "def m():\n        pass",
                "def m():\n        return 1",
            ),
            (
                "a TypeScript method below its decorator",
                "m.ts",
                "class A {\n  @dec()\n  m() {}\n}\n",
                ("class_declaration", "A"),
                ("method_definition", "m"),
                "m() {}",
                "m() { 1 }",
            ),
        ];
        let mut lost = Vec::new();
        for (case, path, before, container, item, stored, changed) in cases {
            let at = |needle: &str| locator_for(path, before, needle);
            let nodes = [
                node_over(container.0, container.1, at(before.trim_end())),
                node_over(item.0, item.1, at(stored)),
            ];
            let from = before.find(stored).expect("the stored span");
            let after = before.replacen(stored, changed, 1);
            let mut edit = edit_in(path, &after, from, from + changed.len());
            // The stored locators place every node on line 1.
            (edit.new_start_line, edit.new_end_line) = (1, 1);
            let cs = reingest_intersection_changeset(
                Scope::Artifact(artifact()),
                &nodes[1].core.id,
                &nodes,
                &edit,
                after.as_bytes(),
                &attaching(),
                Snapshot::new(2),
            )
            .unwrap_or_else(|e| panic!("{case}: {e}"));
            let open = cs
                .nodes
                .iter()
                .find(|n| n.core.id == nodes[1].core.id)
                .is_some_and(|n| n.version.is_open());
            if !open {
                lost.push(case);
            }
        }
        assert!(lost.is_empty(), "the edited item lost its node: {lost:?}");
    }

    /// An edit whose new text ends in a comment directly above the next item
    /// gives that comment to the next item in a fresh parse, before the next
    /// item's stored span. The next item folds by its own bytes, and a later
    /// edit of it finds it by where its declaration starts: it keeps its node.
    #[test]
    fn an_item_stays_editable_after_an_edit_leaves_a_comment_above_it() {
        let src = "fn a() {}\nfn b() {}\n";
        let nodes: Vec<Node> = ingested(src)
            .into_iter()
            .map(|(kind, name, locator)| node_over(&kind, &name, locator))
            .collect();
        assert_eq!(nodes.len(), 2, "a and b: {nodes:#?}");

        let first = "fn a() { 1 }\n// about b";
        let after_a = src.replacen("fn a() {}", first, 1);
        let cs = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &nodes[0].core.id,
            &nodes,
            &edit_over(&after_a, 0, first.len()),
            after_a.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap();
        let b = cs
            .nodes
            .iter()
            .find(|n| n.core.id == nodes[1].core.id)
            .expect("b folds");
        assert!(b.version.is_open(), "b survives the edit of a");
        let at = b.core.locator.as_ref().expect("located");
        let (start, end) = (at.start_byte as usize, at.end_byte as usize);
        assert_eq!(&after_a[start..end], "fn b() {}", "b's stored span slid");

        let second = "fn b() { 2 }";
        let after_b = format!("{}{second}{}", &after_a[..start], &after_a[end..]);
        let cs = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &nodes[1].core.id,
            &cs.nodes,
            &edit_over(&after_b, start, start + second.len()),
            after_b.as_bytes(),
            &attaching(),
            Snapshot::new(3),
        )
        .unwrap();
        let b = cs
            .nodes
            .iter()
            .find(|n| n.core.id == nodes[1].core.id)
            .expect("b folds again");
        assert!(b.version.is_open(), "the edit of b keeps its node");
    }

    #[test]
    fn reingest_rejects_a_node_with_no_locator() {
        let mut existing = enriched_node("main.go");
        existing.core.locator = None;
        let edit = edit_result("main.go", "func a() { return }");

        let err = reingest_node(&existing, &edit, Snapshot::new(2)).unwrap_err();
        assert!(matches!(err, ReingestError::NotByteAddressable(_)));
    }

    #[test]
    fn reingest_rejects_a_mismatched_file_path() {
        let existing = enriched_node("main.go");
        let edit = edit_result("other.go", "func a() { return }");

        let err = reingest_node(&existing, &edit, Snapshot::new(2)).unwrap_err();
        assert!(matches!(err, ReingestError::PathMismatch { .. }));
    }

    /// A node addressing `needle` in SRC at version 1, on `path`.
    fn node_seg(path: &str, seg: &str, needle: &str) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(seg).build(),
                scope: Scope::Artifact(artifact),
                kind: "code.Function".into(),
                name: seg.into(),
                locator: Some(locator_for(path, SRC, needle)),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        }
    }

    /// The G3 acceptance shape (pure): editing `func a` (grows it +8 bytes)
    /// shifts sibling `func b`'s offsets by +8, refreshes BOTH file hashes on
    /// b, and leaves b's `region_hash` untouched — b's content did not change,
    /// only its position, so its next edit resolves `Exact` off the fresh
    /// file hash rather than `Shifted` off a stale one.
    #[test]
    fn intersection_shifts_after_sibling_and_refreshes_every_file_hash() {
        let path = "main.go";
        let a = enriched_node(path);
        let b = node_seg(path, "main.go/b", "func b() {}");
        let b_old = b.core.locator.clone().unwrap();
        let (edit, post) = edit_result_with_bytes(path, "func a() { return }");

        let cs = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &a.core.id,
            &[a.clone(), b.clone()],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap();

        assert_eq!(cs.nodes.len(), 2, "both nodes rewritten");
        let out_b = cs.nodes.iter().find(|n| n.core.id == b.core.id).unwrap();
        let lb = out_b.core.locator.as_ref().unwrap();
        assert_eq!(lb.start_byte, b_old.start_byte + 8, "b shifted by +8");
        assert_eq!(lb.end_byte, b_old.end_byte + 8);
        assert_eq!(
            lb.region_hash, b_old.region_hash,
            "sibling region_hash UNCHANGED — content did not move, position did"
        );
        assert_eq!(lb.file_raw_hash.as_str(), edit.new_file_raw_hash);
        assert_eq!(lb.file_norm_hash.as_str(), edit.new_file_norm_hash);
        assert_eq!(out_b.version.snapshot_start, Snapshot::new(2));

        let out_a = cs.nodes.iter().find(|n| n.core.id == a.core.id).unwrap();
        assert_eq!(
            out_a.core.locator.as_ref().unwrap().region_hash.as_str(),
            edit.new_region_hash,
            "edited node gets the fully-refreshed locator"
        );
    }

    #[test]
    fn intersection_before_sibling_keeps_offsets_but_refreshes_file_hashes() {
        let path = "main.go";
        let a = enriched_node(path);
        // `package main` decl — lives BEFORE `func a`, so its offsets are valid
        // as-is; only its denormalized file hashes go stale.
        let pkg = node_seg(path, "main.go/pkg", "package main");
        let pkg_old = pkg.core.locator.clone().unwrap();
        let a_id = a.core.id.clone();
        let (edit, post) = edit_result_with_bytes(path, "func a() { return }");

        let cs = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &a_id,
            &[a, pkg.clone()],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap();

        let out = cs.nodes.iter().find(|n| n.core.id == pkg.core.id).unwrap();
        let l = out.core.locator.as_ref().unwrap();
        assert_eq!(
            l.start_byte, pkg_old.start_byte,
            "before-node offsets fixed"
        );
        assert_eq!(l.end_byte, pkg_old.end_byte);
        assert_eq!(l.file_raw_hash.as_str(), edit.new_file_raw_hash);
        assert_eq!(l.region_hash, pkg_old.region_hash);
    }

    #[test]
    fn intersection_rejects_an_absent_edited_node() {
        let path = "main.go";
        let b = node_seg(path, "main.go/b", "func b() {}");
        let (edit, post) = edit_result_with_bytes(path, "func a() { return }");
        let missing = NodeIdBuilder::new(&artifact()).segment("main.go/a").build();

        let err = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &missing,
            &[b],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap_err();
        assert!(matches!(err, ReingestError::EditedNodeAbsent(_)));
    }

    /// A node straddling the changed range's END (starts inside, ends past it)
    /// without enclosing it cannot be folded from a single-region EditResult.
    #[test]
    fn intersection_rejects_a_partial_overlap() {
        let path = "main.go";
        let a = enriched_node(path); // span [14, 25)
        let mut straddler = node_seg(path, "main.go/x", "func b() {}");
        {
            let l = straddler.core.locator.as_mut().unwrap();
            l.start_byte = 20; // inside a's [14,25)
            l.end_byte = 30; // past a's end, not enclosing
        }
        let a_id = a.core.id.clone();
        let (edit, post) = edit_result_with_bytes(path, "func a() { return }");

        let err = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &a_id,
            &[a, straddler],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap_err();
        assert!(matches!(err, ReingestError::AmbiguousOverlap { .. }));
    }

    /// G3-R1/G5-2 regression (pure fold): an ENCLOSING ancestor's bytes
    /// contain the changed range, so its `region_hash` must be RECOMPUTED
    /// from the live post-edit bytes — never carried over stale — while its
    /// start stays fixed and its end slides by the delta.
    #[test]
    fn intersection_recomputes_the_enclosing_ancestors_region_hash() {
        let path = "main.go";
        let a = enriched_node(path); // edited inner span [14, 25)
        // A parent block spanning the whole file body, enclosing a's span.
        let mut outer = node_seg(path, "main.go/outer", "func b() {}");
        {
            let l = outer.core.locator.as_mut().unwrap();
            l.start_byte = 0;
            l.end_byte = SRC.len() as u64;
            l.region_hash = HashHex::parse(hash_region(SRC.as_bytes(), 0, SRC.len())).unwrap();
        }
        let outer_old = outer.core.locator.clone().unwrap();
        let a_id = a.core.id.clone();
        let (edit, post) = edit_result_with_bytes(path, "func a() { return }");

        let cs = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &a_id,
            &[a, outer.clone()],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap();

        let out = cs
            .nodes
            .iter()
            .find(|n| n.core.id == outer.core.id)
            .unwrap();
        let l = out.core.locator.as_ref().unwrap();
        assert_eq!(l.start_byte, 0, "enclosing start fixed");
        assert_eq!(l.end_byte, post.len() as u64, "enclosing end slid by delta");
        assert_ne!(
            l.region_hash, outer_old.region_hash,
            "enclosing region_hash RECOMPUTED — its bytes contain the edit"
        );
        assert_eq!(
            l.region_hash.as_str(),
            hash_region(post.as_bytes(), 0, post.len()),
            "recomputed from the live post-edit bytes"
        );
        assert_eq!(l.file_raw_hash.as_str(), edit.new_file_raw_hash);
    }

    /// G3-R2 regression (pure fold + real re-parse): a CONTAINED child of the
    /// edited declaration is re-ingested from the post-edit bytes — refreshed
    /// locator when the declaration survives, closed window when the edit
    /// deleted it. Fixture: a Rust impl block (edited) containing a method
    /// (contained).
    #[test]
    fn intersection_reingests_a_contained_child_from_the_post_edit_parse() {
        let path = "lib.rs";
        let src = "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let impl_start = src.find("impl S").unwrap();
        let impl_end = src.rfind('}').unwrap() + 1;
        let m_start = src.find("fn m").unwrap();
        let m_end = src.find("\n    }").unwrap() + "\n    }".len();

        let artifact = artifact();
        let mk = |seg: &str, kind: &str, name: &str, s: usize, e: usize| Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(seg).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: Some(Locator {
                    file_path: Utf8PathBuf::from(path),
                    start_byte: s as u64,
                    end_byte: e as u64,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 0,
                    region_hash: HashHex::parse(hash_region(src.as_bytes(), s, e)).unwrap(),
                    file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
                    file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
                }),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        };
        let imp = mk("lib.rs/impl", "code.impl_item", "S", impl_start, impl_end);
        let m = mk("lib.rs/m", "code.function_item", "m", m_start, m_end);

        // Edit the WHOLE impl block; the method survives with a new body.
        let new_impl = "impl S {\n    fn m(&self) -> i32 {\n        2\n    }\n}";
        let post = format!("{}{}{}", &src[..impl_start], new_impl, &src[impl_end..]);
        let edit = EditResult {
            path: path.to_string(),
            changed_start: impl_start,
            changed_end: impl_start + new_impl.len(),
            new_region_hash: hash_region(post.as_bytes(), impl_start, impl_start + new_impl.len()),
            new_file_raw_hash: raw_hash(&XxHasher, post.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, post.as_bytes()),
            new_start_line: 3,
            new_end_line: 7,
        };

        let cs = reingest_intersection_changeset(
            Scope::Artifact(artifact.clone()),
            &imp.core.id,
            &[imp.clone(), m.clone()],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .expect("contained child is re-ingested, not rejected");

        let out_m = cs.nodes.iter().find(|n| n.core.id == m.core.id).unwrap();
        assert!(out_m.version.is_open(), "surviving child stays open");
        assert_eq!(out_m.version.snapshot_start, Snapshot::new(2));
        let lm = out_m.core.locator.as_ref().unwrap();
        let live_m_start = post.find("fn m").unwrap();
        assert_eq!(lm.start_byte, live_m_start as u64, "re-parsed live span");
        assert_eq!(
            lm.region_hash.as_str(),
            hash_region(
                post.as_bytes(),
                lm.start_byte as usize,
                lm.end_byte as usize
            ),
            "region_hash grounded in the live post-edit bytes"
        );
        assert_eq!(
            lm.file_raw_hash.as_str(),
            edit.new_file_raw_hash,
            "file_raw_hash consistent across all file nodes post-edit"
        );

        // Deletion arm: rewrite the impl EMPTY — the contained method's
        // window closes instead of erroring.
        let new_impl2 = "impl S {}";
        let post2 = format!("{}{}{}", &src[..impl_start], new_impl2, &src[impl_end..]);
        let edit2 = EditResult {
            path: path.to_string(),
            changed_start: impl_start,
            changed_end: impl_start + new_impl2.len(),
            new_region_hash: hash_region(
                post2.as_bytes(),
                impl_start,
                impl_start + new_impl2.len(),
            ),
            new_file_raw_hash: raw_hash(&XxHasher, post2.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, post2.as_bytes()),
            new_start_line: 3,
            new_end_line: 3,
        };
        let imp_id = imp.core.id.clone();
        let cs2 = reingest_intersection_changeset(
            Scope::Artifact(artifact),
            &imp_id,
            &[imp, m.clone()],
            &edit2,
            post2.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .expect("deleted child closes, never errors");
        let out_m2 = cs2.nodes.iter().find(|n| n.core.id == m.core.id).unwrap();
        assert!(
            !out_m2.version.is_open(),
            "deleted child's window is CLOSED at next_version"
        );
        assert_eq!(out_m2.version.snapshot_end, Some(Snapshot::new(2)));
    }

    /// The WORKING-BAND fold: every SURVIVING file node projects to a
    /// [`WorkingSetOp::Advance`] whose CAS is anchored on that node's OWN
    /// pre-edit open snapshot + `region_hash` (first-edit-vs-in-place
    /// is the adapter's inference, so the fold only carries the expectation).
    /// The edited node's advance carries the fully-refreshed locator; NO op
    /// carries a committed mint — the throwaway `next_version` never escapes.
    #[test]
    fn working_set_emits_advances_for_survivors_with_pre_edit_cas() {
        let path = "main.go";
        let a = enriched_node(path);
        let b = node_seg(path, "main.go/b", "func b() {}");
        let a_region = a.core.locator.as_ref().unwrap().region_hash.clone();
        let b_region = b.core.locator.as_ref().unwrap().region_hash.clone();
        let (edit, post) = edit_result_with_bytes(path, "func a() { return }");

        let ops = reingest_intersection_working_set(
            Scope::Artifact(artifact()),
            &a.core.id,
            &[a.clone(), b.clone()],
            &edit,
            post.as_bytes(),
            &attaching(),
        )
        .unwrap();

        assert_eq!(ops.len(), 2, "one op per open file node");
        for op in &ops {
            assert!(matches!(op, WorkingSetOp::Advance(_)), "survivor ⇒ advance");
            assert_eq!(
                op.expected_snapshot(),
                Snapshot::new(1),
                "CAS anchored on the pre-edit open snapshot, never a committed mint"
            );
        }
        let a_op = ops
            .iter()
            .find(|o| o.identity() == WorkingSetOpIdentity::Node(&a.core.id))
            .unwrap();
        assert_eq!(a_op.expected_region_hash(), &a_region);
        let WorkingSetOp::Advance(a_adv) = a_op else {
            unreachable!("a survives as an advance")
        };
        assert_eq!(
            a_adv
                .node
                .core
                .locator
                .as_ref()
                .unwrap()
                .region_hash
                .as_str(),
            edit.new_region_hash,
            "edited node's advance carries the refreshed locator"
        );
        let b_op = ops
            .iter()
            .find(|o| o.identity() == WorkingSetOpIdentity::Node(&b.core.id))
            .unwrap();
        assert_eq!(b_op.expected_region_hash(), &b_region);
    }

    /// Delete + survive in ONE fold: an edit emptying `impl S {}` deletes the
    /// contained method `m`, so `m` projects to a [`WorkingSetOp::Close`] (a
    /// mid-session delete — window closed, no successor row) while the enclosing
    /// `impl` projects to a [`WorkingSetOp::Advance`]. Both CAS-anchored on their
    /// pre-edit open snapshot + `region_hash`; the mixed fold is expressed by
    /// construction.
    #[test]
    fn working_set_closes_a_deleted_child_and_advances_the_survivor() {
        let path = "lib.rs";
        let src = "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let impl_start = src.find("impl S").unwrap();
        let impl_end = src.rfind('}').unwrap() + 1;
        let m_start = src.find("fn m").unwrap();
        let m_end = src.find("\n    }").unwrap() + "\n    }".len();

        let artifact = artifact();
        let mk = |seg: &str, kind: &str, name: &str, s: usize, e: usize| Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(seg).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: Some(Locator {
                    file_path: Utf8PathBuf::from(path),
                    start_byte: s as u64,
                    end_byte: e as u64,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 0,
                    region_hash: HashHex::parse(hash_region(src.as_bytes(), s, e)).unwrap(),
                    file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
                    file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
                }),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        };
        let imp = mk("lib.rs/impl", "code.impl_item", "S", impl_start, impl_end);
        let m = mk("lib.rs/m", "code.function_item", "m", m_start, m_end);
        let m_region = m.core.locator.as_ref().unwrap().region_hash.clone();

        let new_impl = "impl S {}";
        let post = format!("{}{}{}", &src[..impl_start], new_impl, &src[impl_end..]);
        let edit = EditResult {
            path: path.to_string(),
            changed_start: impl_start,
            changed_end: impl_start + new_impl.len(),
            new_region_hash: hash_region(post.as_bytes(), impl_start, impl_start + new_impl.len()),
            new_file_raw_hash: raw_hash(&XxHasher, post.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, post.as_bytes()),
            new_start_line: 3,
            new_end_line: 3,
        };

        let ops = reingest_intersection_working_set(
            Scope::Artifact(artifact.clone()),
            &imp.core.id,
            &[imp.clone(), m.clone()],
            &edit,
            post.as_bytes(),
            &attaching(),
        )
        .unwrap();

        let m_op = ops
            .iter()
            .find(|o| o.identity() == WorkingSetOpIdentity::Node(&m.core.id))
            .unwrap();
        assert!(
            matches!(m_op, WorkingSetOp::Close(_)),
            "deleted child ⇒ close"
        );
        assert_eq!(m_op.expected_snapshot(), Snapshot::new(1));
        assert_eq!(m_op.expected_region_hash(), &m_region);

        let imp_op = ops
            .iter()
            .find(|o| o.identity() == WorkingSetOpIdentity::Node(&imp.core.id))
            .unwrap();
        assert!(
            matches!(imp_op, WorkingSetOp::Advance(_)),
            "surviving impl ⇒ advance"
        );
        assert_eq!(imp_op.expected_snapshot(), Snapshot::new(1));
    }

    /// G3-R2 residual regression (verifier repro): `struct S; impl S {..}`,
    /// edit deletes `struct S` while `impl S` survives. Name-only matching
    /// left exactly ONE same-named wrong-kind candidate (the impl block) and
    /// silently refreshed the dead struct node onto the impl's span —
    /// duplicate-span open rows + ghost decl at HEAD. The unconditional kind
    /// filter must CLOSE the struct node's window and leave the impl node's
    /// refresh intact, with no two open rows sharing a span.
    #[test]
    fn intersection_closes_a_deleted_struct_instead_of_refreshing_onto_the_impl() {
        let path = "lib.rs";
        let src = "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let struct_start = src.find("struct S;").unwrap();
        let struct_end = struct_start + "struct S;".len();
        let impl_start = src.find("impl S").unwrap();
        let impl_end = src.rfind('}').unwrap() + 1;

        let artifact = artifact();
        let mk = |seg: &str, kind: &str, name: &str, s: usize, e: usize| Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(seg).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: Some(Locator {
                    file_path: Utf8PathBuf::from(path),
                    start_byte: s as u64,
                    end_byte: e as u64,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 0,
                    region_hash: HashHex::parse(hash_region(src.as_bytes(), s, e)).unwrap(),
                    file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
                    file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
                }),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        };
        // Edited node spans the whole file, so both decls fold as CONTAINED.
        let outer = mk("lib.rs/outer", "code.source_file", "lib.rs", 0, src.len());
        let st = mk(
            "lib.rs/S",
            "code.struct_item",
            "S",
            struct_start,
            struct_end,
        );
        let imp = mk("lib.rs/impl", "code.impl_item", "S", impl_start, impl_end);

        // The edit DELETES `struct S;` — the impl block survives verbatim.
        let post = src.replacen("struct S;\n\n", "", 1);
        let edit = EditResult {
            path: path.to_string(),
            changed_start: 0,
            changed_end: post.len(),
            new_region_hash: hash_region(post.as_bytes(), 0, post.len()),
            new_file_raw_hash: raw_hash(&XxHasher, post.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, post.as_bytes()),
            new_start_line: 1,
            new_end_line: 5,
        };

        let cs = reingest_intersection_changeset(
            Scope::Artifact(artifact),
            &outer.core.id,
            &[outer.clone(), st.clone(), imp.clone()],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap();

        let out_st = cs.nodes.iter().find(|n| n.core.id == st.core.id).unwrap();
        assert!(
            !out_st.version.is_open(),
            "deleted struct node's window is CLOSED, not refreshed onto the impl span"
        );
        assert_eq!(out_st.version.snapshot_end, Some(Snapshot::new(2)));

        let out_imp = cs.nodes.iter().find(|n| n.core.id == imp.core.id).unwrap();
        assert!(out_imp.version.is_open(), "impl node untouched by deletion");
        let li = out_imp.core.locator.as_ref().unwrap();
        assert_eq!(li.start_byte, post.find("impl S").unwrap() as u64);
        assert_eq!(
            li.region_hash.as_str(),
            hash_region(
                post.as_bytes(),
                li.start_byte as usize,
                li.end_byte as usize
            ),
            "impl refreshed from live post-edit bytes"
        );

        // No duplicate-span open rows at HEAD: every open node's span is
        // distinct, one open row per identity.
        let open_spans: Vec<(u64, u64)> = cs
            .nodes
            .iter()
            .filter(|n| n.version.is_open())
            .map(|n| {
                let l = n.core.locator.as_ref().unwrap();
                (l.start_byte, l.end_byte)
            })
            .collect();
        let mut deduped = open_spans.clone();
        deduped.sort_unstable();
        deduped.dedup();
        assert_eq!(
            deduped.len(),
            open_spans.len(),
            "no two open rows share a span: {open_spans:?}"
        );
        let ids: Vec<_> = cs.nodes.iter().map(|n| &n.core.id).collect();
        let mut ids_dedup = ids.clone();
        ids_dedup.sort_unstable();
        ids_dedup.dedup();
        assert_eq!(ids_dedup.len(), ids.len(), "one row per identity");
    }

    /// G3-R2 residual regression (legacy-kind guard): a contained node whose
    /// stored kind is NOT grammar-shaped (`code.Function`) cannot be
    /// kind-filtered — an unconditional filter would zero-match every block
    /// and silently CLOSE a live declaration. Any same-named survivor is
    /// kind-unverifiable → typed [`ReingestError::AmbiguousContained`]
    /// fail-loud, never a silent close or silent refresh.
    #[test]
    fn intersection_fails_loud_on_a_legacy_kind_contained_node() {
        let path = "lib.rs";
        let src = "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let m_start = src.find("fn m").unwrap();
        let m_end = src.find("\n    }").unwrap() + "\n    }".len();

        let artifact = artifact();
        let mk = |seg: &str, kind: &str, name: &str, s: usize, e: usize| Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(seg).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: Some(Locator {
                    file_path: Utf8PathBuf::from(path),
                    start_byte: s as u64,
                    end_byte: e as u64,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 0,
                    region_hash: HashHex::parse(hash_region(src.as_bytes(), s, e)).unwrap(),
                    file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
                    file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
                }),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        };
        let outer = mk("lib.rs/outer", "code.source_file", "lib.rs", 0, src.len());
        // Legacy hand-minted kind — NOT `code.<grammar_kind>` shaped.
        let legacy = mk("lib.rs/m", "code.Function", "m", m_start, m_end);

        // Whole-file edit that keeps `fn m` alive: one same-named survivor
        // whose kind the legacy label cannot verify.
        let post = src.replacen("1\n", "2\n", 1);
        let edit = EditResult {
            path: path.to_string(),
            changed_start: 0,
            changed_end: post.len(),
            new_region_hash: hash_region(post.as_bytes(), 0, post.len()),
            new_file_raw_hash: raw_hash(&XxHasher, post.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, post.as_bytes()),
            new_start_line: 1,
            new_end_line: 7,
        };

        let outer_id = outer.core.id.clone();
        let err = reingest_intersection_changeset(
            Scope::Artifact(artifact.clone()),
            &outer_id,
            &[outer.clone(), legacy.clone()],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap_err();
        assert!(
            matches!(err, ReingestError::AmbiguousContained { count: 1, .. }),
            "{err}"
        );

        // NO same-named survivor: for a kind the re-parse cannot carry, that
        // is no evidence of a deletion either — fail loud, never a close.
        let renamed = src.replacen("fn m", "fn n", 1);
        let edit = EditResult {
            path: path.to_string(),
            changed_start: 0,
            changed_end: renamed.len(),
            new_region_hash: hash_region(renamed.as_bytes(), 0, renamed.len()),
            new_file_raw_hash: raw_hash(&XxHasher, renamed.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, renamed.as_bytes()),
            new_start_line: 1,
            new_end_line: 7,
        };
        let err = reingest_intersection_changeset(
            Scope::Artifact(artifact),
            &outer_id,
            &[outer, legacy],
            &edit,
            renamed.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap_err();
        assert!(
            matches!(err, ReingestError::AmbiguousContained { count: 0, .. }),
            "{err}"
        );
    }

    /// Terminal-key regression (pure fold, COMPLETE graph, hash tiebreak
    /// unavailable): impl method `m` + free `fn m` (same name, same kind,
    /// different scopes), the impl node IS stored, and the edit deletes the
    /// method while ALSO editing the free fn's body — so the free fn's
    /// stored `region_hash` no longer matches its surviving block and
    /// content-hash contention can decide nothing. The SCOPE-CHAIN component
    /// of the (scope-chain, name, kind) key alone must close the dead method
    /// (its stored chain `[impl S]` matches no post-edit candidate) and
    /// refresh the free fn (empty chain, unique survivor).
    #[test]
    fn intersection_closes_a_cross_scope_deletion_by_container_chain() {
        let path = "lib.rs";
        let src = "impl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n\nfn m() -> i32 {\n    2\n}\n";
        let impl_span = (src.find("impl S").unwrap(), src.find("}\n\n").unwrap() + 1);
        let method_span = (
            src.find("fn m(&self)").unwrap(),
            src.find("\n    }").unwrap() + "\n    }".len(),
        );
        let free_span = (src.find("fn m() -> i32").unwrap(), src.len() - 1);

        let artifact = artifact();
        let mk = |seg: &str, kind: &str, name: &str, (s, e): (usize, usize)| Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(seg).build(),
                scope: Scope::Artifact(artifact.clone()),
                kind: kind.into(),
                name: name.into(),
                locator: Some(Locator {
                    file_path: Utf8PathBuf::from(path),
                    start_byte: s as u64,
                    end_byte: e as u64,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 0,
                    region_hash: HashHex::parse(hash_region(src.as_bytes(), s, e)).unwrap(),
                    file_raw_hash: HashHex::parse(raw_hash(&XxHasher, src.as_bytes())).unwrap(),
                    file_norm_hash: HashHex::parse(norm_hash(&XxHasher, src.as_bytes())).unwrap(),
                }),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
            position: None,
        };
        let outer = mk("lib.rs/outer", "code.source_file", "lib.rs", (0, src.len()));
        let imp = mk("lib.rs/impl", "code.impl_item", "S", impl_span);
        let method = mk("lib.rs/impl/m", "code.function_item", "m", method_span);
        let free = mk("lib.rs/m", "code.function_item", "m", free_span);

        // Delete the method AND edit the free fn — no verbatim survivor.
        let post = src
            .replacen(
                "impl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}",
                "impl S {}",
                1,
            )
            .replacen("    2\n", "    3\n", 1);
        let edit = EditResult {
            path: path.to_string(),
            changed_start: 0,
            changed_end: post.len(),
            new_region_hash: hash_region(post.as_bytes(), 0, post.len()),
            new_file_raw_hash: raw_hash(&XxHasher, post.as_bytes()),
            new_file_norm_hash: norm_hash(&XxHasher, post.as_bytes()),
            new_start_line: 1,
            new_end_line: 5,
        };

        let cs = reingest_intersection_changeset(
            Scope::Artifact(artifact),
            &outer.core.id,
            &[outer.clone(), imp.clone(), method.clone(), free.clone()],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .expect("chain-qualified fold resolves without contention");

        let out_method = cs
            .nodes
            .iter()
            .find(|n| n.core.id == method.core.id)
            .unwrap();
        assert!(
            !out_method.version.is_open(),
            "dead method CLOSED by chain mismatch, not refreshed cross-scope"
        );
        let out_free = cs.nodes.iter().find(|n| n.core.id == free.core.id).unwrap();
        assert!(out_free.version.is_open(), "edited free fn refreshed");
        let lf = out_free.core.locator.as_ref().unwrap();
        assert_eq!(lf.start_byte, post.find("fn m() -> i32").unwrap() as u64);
        assert_eq!(
            lf.region_hash.as_str(),
            hash_region(
                post.as_bytes(),
                lf.start_byte as usize,
                lf.end_byte as usize
            ),
            "free fn's hash grounded in live post-edit bytes"
        );
        let out_imp = cs.nodes.iter().find(|n| n.core.id == imp.core.id).unwrap();
        assert!(out_imp.version.is_open(), "impl container refreshed");
        let open_spans: Vec<(u64, u64)> = cs
            .nodes
            .iter()
            .filter(|n| n.version.is_open())
            .map(|n| {
                let l = n.core.locator.as_ref().unwrap();
                (l.start_byte, l.end_byte)
            })
            .collect();
        let mut deduped = open_spans.clone();
        deduped.sort_unstable();
        deduped.dedup();
        assert_eq!(
            deduped.len(),
            open_spans.len(),
            "no two open rows share a span: {open_spans:?}"
        );
    }

    /// G3-R4 regression: an edit that bage resolved `Shifted` (live start ≠
    /// stored start — the graph missed an external change) rejects the WHOLE
    /// fold loud instead of stamping fresh file hashes over shift-corrupted
    /// sibling ranges.
    #[test]
    fn intersection_rejects_a_shifted_resolve_as_stale_graph() {
        let path = "main.go";
        let a = enriched_node(path);
        let b = node_seg(path, "main.go/b", "func b() {}");
        let a_id = a.core.id.clone();
        let (mut edit, post) = edit_result_with_bytes(path, "func a() { return }");
        // Simulate bage's Shifted landing: the live offset differs from the
        // stored span (e.g. an external prepend the graph never saw).
        edit.changed_start += 10;
        edit.changed_end += 10;

        let err = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &a_id,
            &[a, b],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap_err();
        assert!(
            matches!(err, ReingestError::StaleGraphShift { .. }),
            "{err}"
        );
    }

    /// G3-R4 regression (sibling tripwire): a disjoint sibling whose stored
    /// span no longer hashes to its stored `region_hash` against the live
    /// post-edit bytes is a stale graph — loud reject, never a fresh
    /// `file_raw_hash` stamped over an unverified range.
    #[test]
    fn intersection_rejects_a_sibling_whose_live_bytes_disagree() {
        let path = "main.go";
        let a = enriched_node(path);
        let mut b = node_seg(path, "main.go/b", "func b() {}");
        {
            // Corrupt b's stored hash so the live-bytes verification trips.
            let l = b.core.locator.as_mut().unwrap();
            l.region_hash = HashHex::parse("0000000000000000").unwrap();
        }
        let a_id = a.core.id.clone();
        let (edit, post) = edit_result_with_bytes(path, "func a() { return }");

        let err = reingest_intersection_changeset(
            Scope::Artifact(artifact()),
            &a_id,
            &[a, b],
            &edit,
            post.as_bytes(),
            &attaching(),
            Snapshot::new(2),
        )
        .unwrap_err();
        assert!(
            matches!(err, ReingestError::StaleSiblingRange { .. }),
            "{err}"
        );
    }

    #[test]
    fn reingest_changeset_wraps_the_updated_node_alone() {
        let path = "main.go";
        let existing = enriched_node(path);
        let edit = edit_result(path, "func a() { return }");
        let scope = existing.core.scope.clone();

        let cs = reingest_changeset(scope.clone(), &existing, &edit, Snapshot::new(2)).unwrap();

        assert_eq!(cs.scope, scope);
        assert_eq!(cs.nodes.len(), 1);
        assert!(cs.edges.is_empty());
        assert!(cs.evict_file_paths.is_empty());
        assert_eq!(cs.nodes[0].core.id, existing.core.id);
    }
}
