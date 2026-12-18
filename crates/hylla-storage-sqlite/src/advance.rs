//! `SqliteStorage::advance_working` — the GDD working-band in-place advance
//! primitive (F5 substrate).
//!
//! This is the write path a GDD edit session drives BETWEEN commits: it keeps
//! an in-progress edit from minting a new committed snapshot — or any history
//! row — per keystroke (the Go G3/G5 "one integer per edit" tar pit). Session
//! identity is INFERRED FROM THE OPEN ROW'S BAND, never a session handle:
//!
//! - open row COMMITTED (`snapshot_start` on a band boundary, `is_working() ==
//!   false`) ⇒ the session's FIRST edit: the committed row is closed at
//!   `working(N,1)` and ONE new working row is inserted at `working(N,1)`,
//!   carrying the committed row's enrichment forward. This is the ONLY history
//!   row a session ever creates.
//! - open row WORKING ⇒ an IN-PLACE advance: the open row is `UPDATE`d to
//!   `working(N, seq+1)` with the new fields; NO new row (the band-wide "no
//!   per-edit history rows" invariant).
//!
//! An edit never writes a summary. When an edit changes the node's own bytes
//! (its `region_hash`, or its content fingerprint when it has no locator), a
//! carried accepted summary no longer describes the node, so the row's
//! enrichment is marked `review_due`: a placeholder the version takes exactly
//! one new summary for. A node that only moved keeps its bytes and its summary
//! unmarked. The closed committed row keeps the record written for it.
//!
//! The compare-and-set (BOTH working snapshot AND `region_hash`, read inside
//! one `IMMEDIATE` transaction so the check-then-write is race-free) mirrors
//! [`crate::SqliteStorage::apply_cas`]'s gate, but the mutation is an
//! in-place `UPDATE` of `snapshot_start`, deliberately NOT the close+insert of
//! `apply` (which would create the history row this primitive exists to avoid).
//!
//! [`advance_working_set`](SqliteStorage::advance_working_set) also folds in a
//! CLOSE op (a mid-session deletion): the target's single open row is
//! window-closed at `working(N, next seq)` with NO successor row, so the node
//! goes INVISIBLE at HEAD yet stays resolvable at a prior committed `as_of`
//! (its committed history is untouched — the delete lives in the working band
//! until `hylla_gdd_commit` re-stamps it). Close shares the exact same CAS
//! (expected snapshot + `region_hash`) as an advance; only the write leg
//! differs (a bare window-close, no insert/UPDATE-of-content). Advances and
//! closes mix freely in ONE all-or-nothing fold.
//!
//! [`advance_working_set`](SqliteStorage::advance_working_set) also folds in an
//! OPEN op (a mid-session file CREATE / `move` DESTINATION): it INSERTs
//! the FIRST working row for an identity that has NO open row yet, at the
//! caller-derived `working(N, seq)`. It is the create/move-dest write path that
//! keeps a whole-file leg off `apply`'s committed-only guard (which typed-rejects
//! any working-band `snapshot_start` once the artifact has committed history).
//! Unlike an advance/close it runs no prior-row CAS — its gate is open-row
//! ABSENCE (an existing open row is a LOUD [`WorkingAdvanceConflict::AlreadyOpen`]
//! reject). Opens, advances, and closes mix freely in ONE all-or-nothing fold
//! (a `move` is one Open for the destination + one Close per source row).

use std::collections::{BTreeMap, BTreeSet, HashSet};

use hylla_model::{
    ChangeSetError, ConfidenceTier, EdgeError, EdgeFamily, Locator, NodeError, NodeId, Scope,
    Snapshot, SnapshotWindow, Validate,
};
use hylla_storage::error::WorkingEdgeConflict;
use hylla_storage::traits::{
    WorkingEdgeClose, WorkingEdgeOpen, WorkingSetOpIdentity, edge_content_fingerprint,
};
use hylla_storage::{
    CasDriftCause, WorkingAdvance, WorkingAdvanceConflict, WorkingAdvanceReport, WorkingOpen,
    WorkingSetOp,
};
use rusqlite::{Connection, OptionalExtension};

use crate::apply::{IncidentWriter, LayoutScope, copy_incident_edges, is_gdd_working_band};
use crate::edge_rows;
use crate::node_rows;
use crate::window::{Layout, PerLayout, per_layout};
use crate::{
    SqliteError, SqliteStorage,
    artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint},
    scope_columns,
};

/// Storage token for an edge's `confidence_tier` — a local mirror of
/// `crate::apply::confidence_tier_str` (apply.rs, out of this unit's scope) so
/// the working-edge INSERT writes the SAME token the committed `apply_edge`
/// path does; the two must agree byte-for-byte or a later read/promote diverges.
fn edge_tier_token(tier: ConfidenceTier) -> &'static str {
    match tier {
        ConfidenceTier::Extracted => "EXTRACTED",
        ConfidenceTier::Inferred => "INFERRED",
        ConfidenceTier::Ambiguous => "AMBIGUOUS",
    }
}

/// Parses a stored `confidence_tier` token back into a [`ConfidenceTier`] — the
/// inverse of [`edge_tier_token`] (mirrors `crate::reads::confidence_tier_from_str`,
/// out of scope). An unknown token is a corrupt row surfaced LOUD, never coerced.
fn edge_tier_from_token(raw: &str) -> Result<ConfidenceTier, SqliteError> {
    match raw {
        "EXTRACTED" => Ok(ConfidenceTier::Extracted),
        "INFERRED" => Ok(ConfidenceTier::Inferred),
        "AMBIGUOUS" => Ok(ConfidenceTier::Ambiguous),
        other => Err(SqliteError::CorruptRow(format!(
            "unknown edge confidence_tier token: {other:?}"
        ))),
    }
}

/// Builds a [`SqliteError::WorkingEdgeAdvance`] naming the offending edge
/// identity with the typed `conflict` — the one place edge CAS rejects are
/// minted so the identity is never forgotten (edge counterpart of
/// [`advance_conflict`]).
fn edge_conflict(
    scope: &hylla_model::Scope,
    from: &NodeId,
    to: &NodeId,
    edge_family: EdgeFamily,
    relation_kind: Option<&str>,
    conflict: WorkingEdgeConflict,
) -> SqliteError {
    let _ = scope; // identity is fully named by (from,to,family,relation_kind); scope selects the row.
    SqliteError::WorkingEdgeAdvance {
        from: from.clone(),
        to: to.clone(),
        edge_family,
        relation_kind: relation_kind.map(str::to_string),
        conflict: Box::new(conflict),
    }
}

/// Rejects a working-band MINT (`Open`/`EdgeOpen`) whose scope is not
/// [`hylla_model::Scope::Artifact`]. The GDD working band is
/// keyed per-(artifact,branch) — `promote_working`/`reconcile_working_band`
/// resolve it against an artifact head band — so a `Scope::Corpus` open row is
/// structurally un-promotable, a typed zero-write reject. Corpus-scope mode-2
/// metadata is expected to ride the corpus-SENTINEL `ArtifactRef` (an artifact
/// scope) at the MCP layer (U2 idiom, D3), so a genuine corpus scope reaching
/// here is a caller bug. Surfaced as a [`SqliteError::CasDrift`] with
/// [`CasDriftCause::WorkingBandAuthority`], so a caller tells it from a genuine
/// compare-and-set drift by the typed cause, not the detail.
fn require_artifact_scope(scope: &hylla_model::Scope, id: &NodeId) -> Result<(), SqliteError> {
    if scope.is_corpus() {
        return Err(SqliteError::CasDrift {
            id: id.clone(),
            cause: CasDriftCause::WorkingBandAuthority,
            detail: "working-band mint requires an artifact-keyed scope, got Scope::Corpus \
                     (corpus-scope metadata rides the corpus-sentinel ArtifactRef at the MCP \
                     layer)"
                .to_string(),
        });
    }
    Ok(())
}

/// Builds a [`SqliteError::WorkingAdvance`] for `id`'s identity with the typed
/// `conflict` discriminant — the one place the CAS rejects are minted so the
/// `id` is never forgotten. Keyed on `NodeId` (not the whole op) so an advance
/// and a close mint an identically-shaped, node-named reject.
fn advance_conflict(id: &NodeId, conflict: WorkingAdvanceConflict) -> SqliteError {
    SqliteError::WorkingAdvance {
        id: id.clone(),
        conflict,
    }
}

/// Canonicalizes a signed-zero confidence (`-0.0 → +0.0`) before it is STORED, so
/// the persisted `edges.confidence` REAL matches the `+0.0` SQLite canonicalizes
/// a `-0.0` to on write and a later CAS re-hash never drifts (F-D3s-1a-2 ruling
/// 3). Mirrors [`hylla_storage::traits::edge_content_fingerprint`]'s own
/// canonicalization so the stored value and the anchor hash always agree.
fn canonical_confidence(confidence: f32) -> f32 {
    if confidence == 0.0 { 0.0 } else { confidence }
}

/// `true` for a primary-key / unique constraint failure (SQLite EXTENDED
/// codes `SQLITE_CONSTRAINT_PRIMARYKEY` 1555 / `SQLITE_CONSTRAINT_UNIQUE`
/// 2067). An OPEN INSERT that
/// hits one means the caller reused an existing row's `snapshot_start`; the
/// forward guard normally prevents it, but a raced re-open must map to a
/// branchable `SeqReused` conflict rather than an opaque `Backend` (ruling 3).
fn is_pk_unique_violation(err: &SqliteError) -> bool {
    matches!(
        err,
        SqliteError::Backend(source)
            if matches!(source.code().map(|code| code.extended), Some(1555 | 2067))
    )
}

/// Family-conditional validation of an EDGE identity `(edge_family,
/// relation_kind)` for a [`WorkingSetOp::EdgeClose`] leg (F-D3s-1a-2 ruling 3) —
/// the close carries raw identity fields (no [`hylla_model::Edge`] to `.validate()`),
/// so this applies the SAME `Some(non-empty) IFF DependsOn` rule
/// [`hylla_model::Edge::validate`] enforces. `Some("")` on ANY family is a typed
/// reject (it ALIASES the empty-string `None` storage sentinel — a close that
/// means `None` must pass `None`, never the sentinel), so a `''`-carrying close
/// can never false-match a `None` open row's identity.
fn validate_edge_identity(
    edge_family: EdgeFamily,
    relation_kind: Option<&str>,
) -> Result<(), EdgeError> {
    // SINGLE-SOURCE: delegate to the model-level family/relation_kind invariant
    // that `Edge::validate` and the `remove_edge` GDD leg also gate through — no
    // duplicated arm logic here.
    edge_family.validate_relation_kind(relation_kind)
}

/// Derives the NEW working snapshot (+`first_edit`) an op moves to — for an
/// advance the row's new `snapshot_start`, for a close the `working(N, next
/// seq)` its window is closed AT. Seq exhaustion (`seq == SCALE-1`) fails LOUD
/// via `Snapshot::working`'s range guard, never a silent wrap into band N+1.
///
/// The branch is the SINGLE-SOURCE [`is_gdd_working_band`] predicate, NOT
/// `Snapshot::is_working()` (M1 fix): `is_working` reports `true` for a
/// legacy band-0 COMMITTED value (`1..SCALE-1`, e.g. `Snapshot::new(7)` — raw
/// `7 % SCALE != 0`), so branching on it would treat a committed row as a live
/// working row and take the IN-PLACE UPDATE leg, DESTROYING committed content
/// with zero history (product-reachable: a GDD edit on a legacy band-0 corpus).
/// `is_gdd_working_band` excludes those (`v >= SCALE AND v % SCALE != 0`), so a
/// band-0/committed/negative expectation takes the FIRST-EDIT leg.
///
/// First-edit mints `working(max(head_band, 1), 1)` where `head_band` is the
/// ARTIFACT SESSION BAND — the artifact's committed HEAD band
/// read IN-TXN by the caller ([`artifact_head_committed_band`]), NOT the edited
/// row's OWN band (`expected.band()`, which is ONLY the CAS anchor). This is
/// load-bearing across sessions: after promote #1 advances HEAD to `N+1`, a
/// SECOND session's first edit of a not-yet-touched `committed(N)` row must mint
/// its working row at the CURRENT band `N+1`, never re-mint the retired band `N`
/// whose `committed(N+1)` mapping already exists — a re-mint makes the edit
/// un-promotable (promote's `committed(N+1)` mapping conflicts) and reconcile
/// then deletes it (the executed B2 dead-end). The `max(_, 1)` clamp
/// guarantees a REAL working row (`band >= 1`), so a
/// `committed(0)`/band-0 head can never mint a value-1 FAKE-committed row
/// (`working(0,1) == 1`, itself off the working band). A working expectation
/// bumps the seq by one in the SAME band (in-place) — `head_band` is ignored
/// there. PURE: no DB access — invoked inside [`validate_and_plan`] under the
/// fold's IMMEDIATE write lock (after the `head_band` read), so its reject (like
/// every CAS reject) still lands BEFORE any [`execute_plan`] write across the
/// whole fold (validate-all-before-any-write).
fn derive_new_snapshot(
    expected: Snapshot,
    head_band: i64,
) -> Result<(Snapshot, bool), SqliteError> {
    if is_gdd_working_band(expected) {
        let seq = expected.seq();
        Ok((Snapshot::working(expected.band(), seq + 1)?, false))
    } else {
        Ok((Snapshot::working(head_band.max(1), 1)?, true))
    }
}

/// The union-MAX over the committed signals [`artifact_head_committed_band`]
/// reads.
pub(crate) const HEAD_COMMITTED_BAND_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT MAX(band) FROM (
                 SELECT MAX(snapshot_start / ?1) AS band FROM nodes
                  WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                    AND snapshot_start % ?1 = 0
                 UNION ALL
                 SELECT MAX(snapshot_start / ?1) FROM edges
                  WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                    AND snapshot_start % ?1 = 0
                 UNION ALL
                 SELECT MAX(snapshot_end / ?1) FROM nodes
                  WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                    AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    " AND snapshot_end % ?1 = 0
                 UNION ALL
                 SELECT MAX(snapshot_end / ?1) FROM edges
                  WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                    AND ",
    w::closed!(),
    " AND ",
    w::not_open_end!(),
    " AND snapshot_end % ?1 = 0
                 UNION ALL
                 SELECT MAX(snapshot / ?1) FROM snapshot_versions
                  WHERE artifact_id = ?3 AND branch = ?4 AND snapshot % ?1 = 0
             )"
));

/// Reads the artifact's committed HEAD band IN-TXN — THE ONE AUTHORITATIVE
/// head-band source (W11-5 structural close). Returns `0` when
/// the artifact has no committed content yet.
///
/// The band is the `MAX` over FIVE committed signals, unioned so NO commit path
/// can advance committed truth without moving this value (the pre-fix
/// nodes-`snapshot_start`-only scan missed delete-only / edge-only / EMPTY
/// promotes, whose committed advance rides the mapping or a `snapshot_end`
/// boundary with no new `snapshot_start` — the executed P5/P6 dead-end where the
/// next session re-minted the RETIRED band into an uncommittable edit):
/// - (a) committed NODE `snapshot_start`s (`% SCALE == 0`);
/// - (b) committed EDGE `snapshot_start`s (edges are mint-only today but
///   `promote_working` re-stamps them to `committed(N+1)`, so a delete-only /
///   edge-only commit's head lives HERE);
/// - (c) committed `version_END` boundaries (`% SCALE == 0`), nodes AND edges —
///   a delete-only commit re-stamps its pre-session close to `committed(N+1)`
///   with NO new `snapshot_start`, so the closed boundary IS the head signal (P5);
/// - (d) the artifact's `snapshot_versions` mapping bands — an EMPTY promote
///   advances committed truth ONLY through the write-once mapping (no row moves
///   at all), so the mapping band is the sole head signal there (P6).
///
/// THE GDD SESSION-BAND source: [`derive_new_snapshot`] mints a
/// first edit at `max(head, 1)` so a second session (after promote #1 advanced
/// HEAD to `N+1`) edits at the CURRENT band, never re-mints a retired band.
/// Legacy band-0 RAW committed values (`< SCALE`, off a boundary — e.g.
/// `Snapshot::new(7)`) are EXCLUDED by every `% SCALE == 0` boundary filter, so
/// they contribute `0` (a band-0 corpus's first session correctly clamps to
/// band 1). Working rows (`% SCALE != 0`) are structurally excluded on every arm.
/// Shared by [`crate::SqliteStorage::promote_working`]'s forward guard ([`crate::promote`]) so the
/// session-band and the promote-forward definition of "head band" never diverge.
pub(crate) fn artifact_head_committed_band(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
) -> Result<i64, SqliteError> {
    // ONE union-MAX over the five committed signals. Each inner aggregate yields
    // exactly one (possibly NULL) row; the outer MAX ignores NULLs, so an
    // artifact with no committed content on any arm resolves to SQL NULL ⇒ head
    // band 0. `snapshot_versions` has no `scope_kind` column (it is artifact-
    // keyed), so its arm keys on `(artifact_id, branch)` alone.
    let mut stmt = tx.prepare(HEAD_COMMITTED_BAND_SQL.get(layout))?;
    let mut rows = stmt.query((Snapshot::SCALE, scope_kind, artifact_id, branch))?;
    let row = rows
        .next()?
        .expect("aggregate query returns exactly one row");
    // MAX over an all-empty union is SQL NULL ⇒ no committed content ⇒ head 0.
    let head: Option<i64> = row.get(0)?;
    Ok(head.unwrap_or(0))
}

/// One node's advance, VALIDATED and ready to WRITE — the output of the CAS
/// read leg ([`validate_and_plan`]), consumed by the write leg
/// ([`execute_plan`]). Splitting read-plan from write lets the set path run
/// ALL CAS checks first, so a late rejection leaves ZERO writes (all-or-nothing
/// across the whole fold), the same posture `apply` has.
struct AdvancePlan {
    /// The working snapshot the row will carry after the write.
    new_snapshot: Snapshot,
    /// First edit (close committed + insert one working row) vs in-place
    /// UPDATE of an already-open working row.
    first_edit: bool,
    /// The open row's current `snapshot_start` — the UPDATE/close CAS guard.
    open_start: i64,
    /// Start of the exact node row whose still-open edges follow this successor.
    incident_predecessor: Option<i64>,
    /// The open row's enrichment blob, carried forward on a first edit
    /// (structural edit never mints or drops enrichment) and marked
    /// `review_due` when the edit changed the node's own bytes. An in-place
    /// advance writes it only when [`Self::marks_review_due`] is set.
    carried_enrichment: Option<String>,
    /// The edit changed the node's own bytes and the carried enrichment is an
    /// accepted summary not yet marked: [`Self::carried_enrichment`] holds it
    /// marked `review_due`.
    marks_review_due: bool,
    /// The prior row's `veracity` (f64, as stored), carried forward onto a
    /// first-edit successor / OPEN row so a durable external-fact weight is
    /// never NULLed by a structural edit. `None`/ignored for an in-place
    /// advance, which leaves the `veracity` column untouched.
    carried_veracity: Option<f64>,
    /// The prior row's structural-only label, carried onto a first-edit
    /// successor: an edit embeds nothing, so a node a structural-only ingest
    /// wrote stays labelled. An OPEN carries the fresh node's own label, or its
    /// artifact's when the artifact is labelled.
    carried_structural_only: bool,
}

/// The open row [`validate_and_plan`] reads, every raw-text column cast to
/// BLOB.
pub(crate) const PLAN_OPEN_ROW_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start, locator_json, enrichment_json, veracity,
                    CAST(kind AS BLOB) AS kind,
                    CAST(name AS BLOB) AS name,
                    CAST(content AS BLOB) AS content,
                    structural_only
             FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND ",
    w::open!()
));

/// CAS read leg for ONE op (advance OR close): reads its single open row under
/// `tx`'s write lock and checks BOTH the working snapshot AND the `region_hash`
/// (plus the exactly-one-open-row identity invariant), returning an
/// [`AdvancePlan`] on success or a typed [`SqliteError::WorkingAdvance`] naming
/// the offending node on drift. Identical CAS for both ops — a close of a
/// committed row validates its committed state, a close of a working row
/// validates its seq, exactly as an advance does. Performs NO writes, so a
/// failure here (before any `execute_plan`) guarantees zero writes across the
/// fold.
fn validate_and_plan(
    tx: &Connection,
    layout: Layout,
    op: &WorkingSetOp,
) -> Result<AdvancePlan, SqliteError> {
    // OPEN (create / move-dest): no prior-row CAS — assert open-row ABSENCE
    // and plan a fresh INSERT at the caller-derived working snapshot. Handled
    // first so the CAS read below never runs on an op with no row to anchor.
    if let WorkingSetOp::Open(o) | WorkingSetOp::OpenMoveDestination(o) = op {
        return validate_and_plan_open(
            tx,
            layout,
            o,
            matches!(op, WorkingSetOp::OpenMoveDestination(_)),
        );
    }

    // Node-only path: the caller routes edge legs to `validate_and_plan_edge`
    // BEFORE reaching here, so only `Advance`/`Close` remain.
    let id = match op {
        WorkingSetOp::Advance(a) => &a.node.core.id,
        WorkingSetOp::Close(c) => &c.id,
        _ => unreachable!(
            "validate_and_plan is node-only; edge legs route to validate_and_plan_edge"
        ),
    };
    let (scope_kind, artifact_id, branch) = scope_columns(op.scope());
    let node_id = id.as_str();
    let expected = op.expected_snapshot();

    // Whether this op creates NEW working state off a committed row (a first-edit
    // Advance mint OR a first-edit Close of a committed row), decided by the
    // shared band predicate on the CAS anchor. Both need the session band and the
    // scope guard; an in-place advance/close on an already-working row needs
    // neither (its row was minted — and scope-checked — on its first edit).
    let will_first_edit = !is_gdd_working_band(expected);

    // Working-STATE scope guard (extends M2): a FIRST-EDIT
    // advance mints a NEW working row AND a FIRST-EDIT Close of a committed row
    // closes it INTO the working band — BOTH create working state resolved
    // per-(artifact,branch) by `promote`/`reconcile`/`abandon`, so a corpus-scoped
    // committed row would leave structurally un-promotable, artifact-unreachable
    // state (corpus HEAD loss via the CLOSE hole, M1). Rejected HERE in the CAS
    // read leg that does NO writes, so the reject lands BEFORE any close/mint
    // (zero mutation). An in-place advance/close mints/closes nothing new.
    if will_first_edit {
        require_artifact_scope(op.scope(), id)?;
    }

    // SESSION BAND: a first edit mints at the artifact's
    // committed HEAD band read IN-TXN, NOT the edited row's own band. Read only
    // when needed (an in-place advance/close reuses the row's own working band).
    let head_band = if will_first_edit {
        artifact_head_committed_band(tx, layout, scope_kind, artifact_id, branch)?
    } else {
        0 // unused: the working branch of `derive_new_snapshot` ignores it.
    };
    let (new_snapshot, first_edit) = derive_new_snapshot(expected, head_band)?;

    // CAS gate: read the single open row under the transaction's write lock so
    // the compare-then-write is race-free. `kind`/`name`/`content` are read for
    // the LOCATOR-LESS content-hash anchor — a node with no locator has
    // no `region_hash`, so its drift guard is `content_fingerprint` instead.
    let mut stmt = tx.prepare(
        // Every raw-text column the locator-less content-hash anchor covers
        // casts to BLOB so it sees the bytes that were written: `kind`,
        // `name` (a tier-2 node's is its whole source expression) and
        // `content` may each legally contain U+0000 (`crate::text`).
        PLAN_OPEN_ROW_SQL.get(layout),
    )?;
    let mut rows = stmt.query((scope_kind, artifact_id, branch, node_id))?;

    let Some(row) = rows.next()? else {
        return Err(advance_conflict(id, WorkingAdvanceConflict::NoOpenRow));
    };
    let open_start: i64 = row.get(0)?;
    let locator_json: Option<String> = row.get(1)?;
    let carried_enrichment: Option<String> = row.get(2)?;
    let carried_veracity: Option<f64> = row.get(3)?;
    // `kind`/`name` are NOT NULL in the schema, so a NULL here is corruption
    // rather than an absent value.
    let open_kind = crate::text::blob_text(row, 4, "kind")?
        .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".to_string()))?;
    let open_name = crate::text::blob_text(row, 5, "name")?
        .ok_or_else(|| SqliteError::CorruptRow("node name is NULL".to_string()))?;
    let open_content: Option<String> = crate::text::blob_text(row, 6, "content")?;
    let carried_structural_only = crate::reads::structural_only_from(row.get(7)?)?;

    // Exactly-one-open-row is the crate's identity invariant; a second open row
    // is corrupt lineage, surfaced loudly rather than advancing an arbitrary
    // one.
    if rows.next()?.is_some() {
        return Err(advance_conflict(
            id,
            WorkingAdvanceConflict::MultipleOpenRows,
        ));
    }

    if open_start != expected.value() {
        return Err(advance_conflict(
            id,
            WorkingAdvanceConflict::StaleSeq {
                expected: expected.value(),
                actual: open_start,
            },
        ));
    }

    // Content-drift CAS, split by locator presence: a LOCATED row keeps
    // the `region_hash` OCC unchanged; a LOCATOR-LESS row (a paper root / metadata
    // node with no byte span) has no `region_hash`, so it CAS-es on its
    // `content_fingerprint` instead — the same locator-less anchor idiom the
    // VeracityWrite path uses. The caller supplies the expected anchor in
    // `expected_region_hash` for BOTH cases (region hash when located, content
    // fingerprint when not); the NoLocator hard-reject is retired.
    match &locator_json {
        Some(json) => {
            let open_locator: Locator = serde_json::from_str(json)?;
            if &open_locator.region_hash != op.expected_region_hash() {
                return Err(advance_conflict(
                    id,
                    WorkingAdvanceConflict::RegionHash {
                        expected: op.expected_region_hash().as_str().to_string(),
                        actual: open_locator.region_hash.as_str().to_string(),
                    },
                ));
            }
        }
        None => {
            let open_hash = hylla_model::content_fingerprint(
                &open_kind,
                &open_name,
                open_content.as_deref(),
                None,
            );
            if &open_hash != op.expected_region_hash() {
                return Err(advance_conflict(
                    id,
                    WorkingAdvanceConflict::ContentHash {
                        expected: op.expected_region_hash().as_str().to_string(),
                        actual: open_hash.as_str().to_string(),
                    },
                ));
            }
        }
    }

    // The CAS above proved `op.expected_region_hash()` is the open row's own
    // anchor, so an advance whose new anchor differs changed the node's bytes.
    let bytes_changed = match op {
        WorkingSetOp::Advance(a) => &own_bytes_anchor(&a.node.core) != op.expected_region_hash(),
        _ => false,
    };
    let (carried_enrichment, marks_review_due) = if bytes_changed {
        mark_carried_summary_due(carried_enrichment)?
    } else {
        (carried_enrichment, false)
    };

    Ok(AdvancePlan {
        new_snapshot,
        first_edit,
        open_start,
        incident_predecessor: (first_edit && !op.is_close()).then_some(open_start),
        carried_enrichment,
        marks_review_due,
        carried_veracity,
        carried_structural_only,
    })
}

/// The anchor of a node's own bytes, as the advance CAS reads it off the open
/// row: the locator's `region_hash`, or the content fingerprint of a node with
/// no locator.
fn own_bytes_anchor(core: &hylla_model::NodeCore) -> hylla_model::HashHex {
    match &core.locator {
        Some(locator) => locator.region_hash.clone(),
        None => {
            hylla_model::content_fingerprint(&core.kind, &core.name, core.content.as_deref(), None)
        }
    }
}

/// Marks a carried accepted summary `review_due`: it was written for an
/// earlier version of bytes the edit changed. Returns the blob to write and
/// whether it changed. A record that is no accepted summary, or one already
/// marked, is returned as it was.
fn mark_carried_summary_due(blob: Option<String>) -> Result<(Option<String>, bool), SqliteError> {
    let Some(json) = blob else {
        return Ok((None, false));
    };
    let mut enrichment: hylla_model::Enrichment = serde_json::from_str(&json)?;
    if enrichment.status != hylla_model::EnrichmentStatus::Enriched || enrichment.review_due {
        return Ok((Some(json), false));
    }
    enrichment.review_due = true;
    Ok((Some(serde_json::to_string(&enrichment)?), true))
}

/// The open-row count and the last bounds of a node, as
/// [`validate_and_plan_open`] reads them.
pub(crate) const NODE_OPEN_GATE_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT
                 COUNT(*) FILTER (WHERE ",
    w::open!(),
    "),
                 MAX(snapshot_start),
                 MAX(snapshot_end)
             FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4"
));

/// CAS-less read leg for a node open (create or move destination):
/// asserts the identity has NO open row under `tx`'s write lock — the
/// anti-clobber gate an open runs INSTEAD of a prior-row compare-and-set (there
/// is no prior row to anchor a snapshot/`region_hash` against). An existing open
/// row is a typed [`WorkingAdvanceConflict::AlreadyOpen`] reject naming the node;
/// otherwise it plans a fresh INSERT at the node's caller-derived
/// `version.snapshot_start` (honored verbatim — see [`WorkingOpen`]), carrying the
/// node's OWN enrichment blob (a create's is normally `None`). Performs NO
/// writes, so a reject here (before any `execute_plan`) guarantees zero writes
/// across the fold.
fn validate_and_plan_open(
    tx: &Connection,
    layout: Layout,
    o: &WorkingOpen,
    is_move_destination: bool,
) -> Result<AdvancePlan, SqliteError> {
    let id = &o.node.core.id;
    let open_at = o.node.version.snapshot_start;

    // An open mints a fresh HEAD row (`snapshot_end` is written NULL): a caller
    // that supplied a CLOSED window would have it silently coerced open, so a
    // `Some(_)` end is a LOUD reject (F-D3s-1a-2 ruling 3).
    if o.node.version.is_closed() {
        return Err(advance_conflict(
            id,
            WorkingAdvanceConflict::ClosedOpenWindow,
        ));
    }
    // Working-band-only: an open mints WORKING-band content — a committed
    // (`SCALE`-boundary), a legacy band-0 (`1..SCALE-1`), or a negative snapshot
    // minted here would bypass `apply`'s committed-write guards (F-D3s-1a-2
    // ruling 1: `Snapshot::working(0,seq)`-shaped band-0 values
    // are committed content, NEVER working — the shared `is_gdd_working_band`
    // single-source is the sole arbiter, kills the probe-P2 node-leg mint bypass).
    if !is_gdd_working_band(open_at) {
        return Err(advance_conflict(
            id,
            WorkingAdvanceConflict::NonWorkingOpenSnapshot {
                snapshot: open_at.value(),
            },
        ));
    }

    let (scope_kind, artifact_id, branch) = scope_columns(&o.node.core.scope);

    // SESSION-BAND AUTHORITY (W11-5b): a working-band mint MUST
    // open at the artifact's CURRENT session band `max(head_committed_band, 1)`,
    // read IN-TXN from the ONE authoritative head source ([`artifact_head_committed_band`]).
    // A RETIRED band (below head — probe P3: a post-promote open
    // at `working(1,1)` over head 2, an un-promotable edit reconcile then deletes)
    // OR a FUTURE/leapfrog band (above head — probe P7: `working(100,1)` over head
    // 1) is a LOUD zero-write reject BEFORE the anti-clobber/forward read below, so
    // a mis-predicted band never mints stranded working state. `gdd next_working`
    // predicts the band caller-side; storage ENFORCES it here (strict equality).
    let session_band =
        artifact_head_committed_band(tx, layout, scope_kind, artifact_id, branch)?.max(1);
    if open_at.band() != session_band {
        return Err(advance_conflict(
            id,
            WorkingAdvanceConflict::SessionBandMismatch {
                expected_band: session_band,
                got_band: open_at.band(),
            },
        ));
    }

    // Anti-clobber gate (open-row ABSENCE) + FORWARD guard in ONE aggregate read
    // under the write lock (race-free check-then-insert): the identity must have
    // NO open row, and the fresh open must land STRICTLY forward of every prior
    // window boundary (max open `snapshot_start` or max closed `snapshot_end`) — a
    // backward re-open would put TWO rows in scope at one `as_of` (the ruled-out
    // overlap; runtime-proven probe S1). An all-rows aggregate always returns one
    // row (counts 0 / MAX NULL for a fresh identity).
    let mut stmt = tx.prepare(NODE_OPEN_GATE_SQL.get(layout))?;
    let mut rows = stmt.query((scope_kind, artifact_id, branch, id.as_str()))?;
    let row = rows
        .next()?
        .expect("aggregate query returns exactly one row");
    let open_count: i64 = row.get(0)?;
    let max_start: Option<i64> = row.get(1)?;
    let max_end: Option<i64> = row.get(2)?;
    if open_count > 0 {
        return Err(advance_conflict(id, WorkingAdvanceConflict::AlreadyOpen));
    }
    // Greatest existing boundary across the identity's (all-closed) lineage.
    if let Some(latest) = max_start.into_iter().chain(max_end).max()
        && open_at.value() <= latest
    {
        return Err(advance_conflict(
            id,
            WorkingAdvanceConflict::BackwardOpen {
                attempted: open_at.value(),
                latest,
            },
        ));
    }

    // A fresh row has no predecessor to inherit a label from, but it lands in an
    // artifact whose metadata may say it holds no embeddings.
    // An open embeds nothing, so it takes that label: otherwise a create or
    // move-dest would leave an unlabelled node inside a labelled artifact.
    let artifact_structural_only = if scope_kind == "artifact" {
        let mut stmt = tx.prepare(
            "SELECT structural_only FROM artifacts WHERE artifact_id = ?1 AND branch = ?2",
        )?;
        let mut rows = stmt.query((artifact_id, branch))?;
        match rows.next()? {
            Some(row) => crate::reads::structural_only_from(row.get(0)?)?,
            // No metadata yet: nothing labels the artifact.
            None => false,
        }
    } else {
        false
    };

    Ok(AdvancePlan {
        new_snapshot: open_at,
        // An open closes no committed row and mints no history close — it is
        // neither a first-edit advance nor an in-place one.
        first_edit: false,
        // No prior open row to guard on; the write leg is a plain INSERT.
        open_start: 0,
        // The gate proved all windows closed and the new start strictly forward.
        // A move into this path does not continue the closed node's links.
        // For ordinary opens, only a close in this session can bridge the gap.
        incident_predecessor: max_start.filter(|_| {
            !is_move_destination
                && max_end
                    .map(Snapshot::new)
                    .is_some_and(|end| is_gdd_working_band(end) && end.band() == session_band)
        }),
        // An open edits no prior row, so it marks nothing.
        marks_review_due: false,
        // The fresh node's OWN enrichment (projected via the shared json_extract
        // INSERT), not carried from a prior row — a create has no predecessor.
        carried_enrichment: o
            .node
            .enrichment
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?,
        // The fresh node's OWN veracity (f32→f64 widen), not carried — a create
        // has no predecessor row to inherit an external-fact weight from.
        carried_veracity: o.node.core.veracity.map(f64::from),
        carried_structural_only: o.node.core.structural_only || artifact_structural_only,
    })
}

/// INSERTs one FRESH open working row for `node` at `new_snapshot`, projecting
/// its `enrichment_json` into the queryable `enrichment_status`/`review_due`/
/// `review_pass` columns via the SAME `json_extract` shape `apply` uses (so a
/// filter over those columns can never disagree with the blob) and writing the
/// caller-carried `veracity` verbatim. Shared by an
/// advance's first-edit close+insert and an OPEN's create/move-dest insert — the
/// two write legs that mint a brand-new working row. A plain INSERT (never an
/// upsert): the caller already proved the target `snapshot_start` is free (a
/// first edit closed the committed row; an open asserted no open row and lands
/// strictly above closed history), so a PK collision here is a real invariant
/// break the backend surfaces LOUD rather than a silent `DO UPDATE` resurrection.
fn insert_working_row(
    tx: &Connection,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node: &hylla_model::Node,
    plan: &AdvancePlan,
) -> Result<(), SqliteError> {
    let file_path = node
        .core
        .locator
        .as_ref()
        .map(|l| l.file_path.as_str().to_string());
    let locator_json = node
        .core
        .locator
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    // Both carried columns come off the PLAN, not `node`: on a first edit
    // `node` is the structural-edit successor (`None` enrichment + `None`
    // veracity) and must inherit the closed committed row's blob AND its durable
    // external-fact weight; on an OPEN the plan already holds the fresh node's
    // OWN values. Reading `node.core.veracity` here would silently NULL the
    // committed weight on every first edit.
    let enrichment_json = plan.carried_enrichment.clone();
    let veracity = plan.carried_veracity;
    let split_label_json = crate::reads::split_label_json(node.core.split_label.as_ref())?;
    let structural_only = i64::from(plan.carried_structural_only || node.core.structural_only);
    tx.execute(
        node_rows::INSERT_WORKING_SQL,
        rusqlite::params![
            scope_kind,
            artifact_id,
            branch,
            node.core.id.as_str(),
            node.core.kind.as_str(),
            node.core.name.as_str(),
            file_path,
            locator_json,
            plan.new_snapshot.value(),
            enrichment_json,
            node.core.content,
            veracity,
            split_label_json,
            structural_only,
        ],
    )
    .map_err(|e| {
        // A PK/unique collision here = the caller reused an existing row's
        // `snapshot_start` (the forward guard normally rules this out): map to a
        // branchable `SeqReused` conflict, never an opaque `Backend` (ruling 3).
        let err = SqliteError::from(e);
        if is_pk_unique_violation(&err) {
            advance_conflict(
                &node.core.id,
                WorkingAdvanceConflict::SeqReused {
                    snapshot: plan.new_snapshot.value(),
                },
            )
        } else {
            err
        }
    })?;
    Ok(())
}

/// Write leg for ONE already-validated op: an advance's first-edit close+insert
/// or in-place UPDATE, a CLOSE's bare window-close (no successor row), or an
/// OPEN's fresh INSERT (no window closed). Returns the windows this op closed
/// (`1` first-edit or close, `0` in-place advance or open). MUST only run after
/// every op in the fold has passed [`validate_and_plan`].
fn execute_plan(
    tx: &Connection,
    layout: Layout,
    op: &WorkingSetOp,
    plan: &AdvancePlan,
) -> Result<u64, SqliteError> {
    let (scope_kind, artifact_id, branch) = scope_columns(op.scope());
    // Node-only write leg: the caller routes edge legs to `execute_edge_plan`.
    let node_id = match op {
        WorkingSetOp::Advance(a) => a.node.core.id.as_str(),
        WorkingSetOp::Close(c) => c.id.as_str(),
        WorkingSetOp::Open(o) | WorkingSetOp::OpenMoveDestination(o) => o.node.core.id.as_str(),
        _ => unreachable!("execute_plan is node-only; edge legs route to execute_edge_plan"),
    };
    let new_snapshot = plan.new_snapshot;

    match op {
        // OPEN (create / move-dest): INSERT the FIRST working row for the
        // identity at its caller-derived snapshot. No window closed (there was
        // no prior open row — the anti-clobber gate proved it), so this cannot
        // collide with an existing row.
        WorkingSetOp::Open(o) | WorkingSetOp::OpenMoveDestination(o) => {
            insert_working_row(tx, scope_kind, artifact_id, branch, &o.node, plan)?;
            Ok(0)
        }

        // CLOSE (mid-session delete): close the open row's window at
        // `working(N, next seq)` with NO successor row — the node is invisible
        // at HEAD (`snapshot_end IS NOT NULL`) yet still resolvable at a prior
        // committed `as_of`. The forward guard runs through the domain model
        // (never a raw `<`); the `snapshot_start = open_start` guard makes a
        // 0-row close impossible (the CAS already proved the open row).
        WorkingSetOp::Close(_) => {
            SnapshotWindow::open(op.expected_snapshot()).close(new_snapshot)?;
            tx.execute(
                node_rows::CLOSE_AT_ADVANCE_SQL.get(layout),
                (
                    new_snapshot.value(),
                    scope_kind,
                    artifact_id,
                    branch,
                    node_id,
                    plan.open_start,
                ),
            )?;
            Ok(1)
        }

        WorkingSetOp::Advance(req) if plan.first_edit => {
            // FIRST edit: close the committed row at working(N,1) (forward guard
            // via the domain model, never a raw `<`), then insert ONE new
            // working row carrying the committed row's enrichment forward
            // (structural edit never mints or drops enrichment; the plan marked
            // it `review_due` when the node's bytes changed).
            SnapshotWindow::open(req.expected_snapshot).close(new_snapshot)?;
            tx.execute(
                node_rows::CLOSE_AT_ADVANCE_SQL.get(layout),
                (
                    new_snapshot.value(),
                    scope_kind,
                    artifact_id,
                    branch,
                    node_id,
                    plan.open_start,
                ),
            )?;
            insert_working_row(tx, scope_kind, artifact_id, branch, &req.node, plan)?;
            Ok(1)
        }

        WorkingSetOp::Advance(req) => {
            // IN-PLACE advance: UPDATE the open working row's snapshot + content
            // fields; NO new row (the identity's row count is unchanged). The
            // enrichment columns are left intact unless the plan marked the
            // carried summary `review_due`. The `snapshot_start = ?` guard makes
            // a 0-row update impossible (the CAS already proved the open row),
            // never silent.
            let node = &req.node;
            let new_file_path = node
                .core
                .locator
                .as_ref()
                .map(|l| l.file_path.as_str().to_string());
            let new_locator_json = node
                .core
                .locator
                .as_ref()
                .map(serde_json::to_string)
                .transpose()?;
            // veracity is LEFT INTACT (not in the SET list), exactly like the
            // enrichment columns: a working edit is structural and carries no
            // external-fact weight, so re-setting it from the edit node (always
            // `None`) would silently clobber a durable value the open row holds
            // (e.g. one grafted forward on the first edit or written via
            // `apply`). It travels with the row untouched.
            tx.execute(
                node_rows::ADVANCE_IN_PLACE_SQL.get(layout),
                (
                    new_snapshot.value(),
                    node.core.kind.as_str(),
                    node.core.name.as_str(),
                    new_file_path,
                    new_locator_json,
                    node.core.content.clone(),
                    scope_kind,
                    artifact_id,
                    branch,
                    node_id,
                    plan.open_start,
                    plan.marks_review_due
                        .then(|| plan.carried_enrichment.clone())
                        .flatten(),
                ),
            )?;
            Ok(0)
        }

        WorkingSetOp::EdgeOpen(_) | WorkingSetOp::EdgeClose(_) => {
            unreachable!("execute_plan is node-only; edge legs route to execute_edge_plan")
        }
    }
}

/// A validated edge mutation. An explicit mint can end the window of a
/// published tuple bound to a displaced endpoint before inserting its new row.
struct EdgePlan {
    /// The working snapshot the row opens at (`EdgeOpen`) or is closed AT
    /// (`EdgeClose`).
    new_snapshot: Snapshot,
    /// (source start, close boundary), when this operation ends a window.
    close: Option<(i64, Snapshot)>,
}

/// A validated plan for one fold entry — node ([`AdvancePlan`]) or edge
/// ([`EdgePlan`]). Keeps the node and edge write legs distinct while letting the
/// fold hold ONE plans vector aligned 1:1 with `ops`.
enum OpPlan {
    /// A node op's plan (advance / close / open).
    Node(AdvancePlan),
    /// An edge op's plan (edge-open / edge-close).
    Edge(EdgePlan),
}

/// CAS read leg for ONE edge op (`EdgeOpen` OR `EdgeClose`) under `tx`'s write
/// lock — the edge counterpart of [`validate_and_plan`]. Performs NO writes, so
/// a reject here (before any [`execute_edge_plan`]) guarantees zero writes
/// across the fold.
fn validate_and_plan_edge(
    tx: &Connection,
    layout: Layout,
    op: &WorkingSetOp,
    allow_readd: bool,
) -> Result<EdgePlan, SqliteError> {
    match op {
        WorkingSetOp::EdgeOpen(o) => validate_and_plan_edge_open(tx, layout, o, allow_readd),
        WorkingSetOp::EdgeClose(c) => validate_and_plan_edge_close(tx, layout, c),
        _ => unreachable!(
            "validate_and_plan_edge is edge-only; node legs route to validate_and_plan"
        ),
    }
}

/// The open-row count and the last bounds of an edge, as
/// [`validate_and_plan_edge_open`] reads them.
pub(crate) const EDGE_OPEN_GATE_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT
                 COUNT(*) FILTER (WHERE ",
    w::open!(),
    "),
                 MAX(snapshot_start),
                 MAX(snapshot_end)
             FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7"
));

/// CAS-less read leg for ONE [`WorkingSetOp::EdgeOpen`] (D3s-1a relationship
/// create / move-dest re-link): reject an open tuple unless a committed row
/// binds the displaced predecessor of a current endpoint. Insert at the edge's
/// own `version.snapshot_start` (see [`WorkingEdgeOpen`]).
///
/// KNOWN LIMITATION (add-edge-endpoint-TOCTOU, DEFERRED): the ordinary mint
/// does not verify endpoint existence under the lock, and the
/// schema has no endpoint foreign key. The caller (`run_add_edge`) grounds both
/// endpoints on a SEPARATE connection OUTSIDE this txn, so a concurrent
/// `Close(endpoint)` between that grounding and this INSERT can persist a
/// dangling edge. "Absent endpoints always fail loud" is sequential-only, not
/// concurrency-safe; a real fix needs in-txn endpoint existence here.
fn validate_and_plan_edge_open(
    tx: &Connection,
    layout: Layout,
    o: &WorkingEdgeOpen,
    allow_readd: bool,
) -> Result<EdgePlan, SqliteError> {
    let edge = &o.edge;
    let open_at = edge.version.snapshot_start;
    // One place to name this edge identity's reject (closure to avoid repeating
    // the 5-field spread on every early return).
    let mk_conflict = |conflict: WorkingEdgeConflict| {
        edge_conflict(
            &edge.scope,
            &edge.from,
            &edge.to,
            edge.edge_family,
            edge.relation_kind.as_deref(),
            conflict,
        )
    };

    // Closed-window reject (silent open-coercion, ruling 3) then working-band-only
    // reject (mint-only, ruling 1 — kills probe P2's executed committed(3) edge
    // mint), mirroring the node open leg.
    if edge.version.is_closed() {
        return Err(mk_conflict(WorkingEdgeConflict::ClosedOpenWindow));
    }
    // Working-band-only via the shared `is_gdd_working_band` single-source:
    // committed/negative AND legacy band-0 (`1..SCALE-1`) edge mints
    // are rejected — the edge working-band leg is mint-only.
    if !is_gdd_working_band(open_at) {
        return Err(mk_conflict(WorkingEdgeConflict::NonWorkingOpenSnapshot {
            snapshot: open_at.value(),
        }));
    }

    let (scope_kind, artifact_id, branch) = scope_columns(&edge.scope);
    let relation_kind = edge.relation_kind.as_deref().unwrap_or("");

    // SESSION-BAND AUTHORITY (W11-5b) — the edge counterpart of
    // the node open gate: an edge mint MUST open at `max(head_committed_band, 1)`,
    // read IN-TXN from the ONE authoritative head source. A retired band (P3) or a
    // future/leapfrog band (P7) is a LOUD zero-write reject BEFORE the anti-clobber
    // read below, so a mis-predicted `next_working` band never strands a working
    // edge in a band with no committed lineage.
    let session_band =
        artifact_head_committed_band(tx, layout, scope_kind, artifact_id, branch)?.max(1);
    if open_at.band() != session_band {
        return Err(mk_conflict(WorkingEdgeConflict::SessionBandMismatch {
            expected_band: session_band,
            got_band: open_at.band(),
        }));
    }

    // Anti-clobber gate (open-row ABSENCE) + FORWARD guard in ONE aggregate read
    // under the write lock: NO open row, and the fresh open lands STRICTLY forward
    // of every prior boundary (ruling 2, kills probe S1's edge overlap).
    let mut stmt = tx.prepare(EDGE_OPEN_GATE_SQL.get(layout))?;
    let mut rows = stmt.query((
        scope_kind,
        artifact_id,
        branch,
        edge.from.as_str(),
        edge.to.as_str(),
        edge.edge_family.as_str(),
        relation_kind,
    ))?;
    let row = rows
        .next()?
        .expect("aggregate query returns exactly one row");
    let open_count: i64 = row.get(0)?;
    let max_start: Option<i64> = row.get(1)?;
    let max_end: Option<i64> = row.get(2)?;
    let mut close = None;
    let mut endpoint_floor = None;
    if open_count > 0 {
        if open_count != 1 || !allow_readd {
            return Err(mk_conflict(WorkingEdgeConflict::AlreadyOpen));
        }
        // A missing UUID is not evidence of replacement. Require both stored
        // references, both current endpoints, and a closed, displaced endpoint.
        let displaced = tx.query_row(
            "SELECT e.snapshot_start, min(coalesce(f.snapshot_end,t.snapshot_end),
                                         coalesce(t.snapshot_end,f.snapshot_end)),
                    max(lf.snapshot_start,lt.snapshot_start)
             FROM edges e JOIN nodes f ON f.uuid=e.from_row JOIN nodes t ON t.uuid=e.to_row
             JOIN nodes lf ON lf.scope_kind=e.scope_kind AND lf.artifact_id=e.artifact_id
                 AND lf.branch=e.branch AND lf.node_id=e.from_id AND lf.snapshot_end IS NULL
             JOIN nodes lt ON lt.scope_kind=e.scope_kind AND lt.artifact_id=e.artifact_id
                 AND lt.branch=e.branch AND lt.node_id=e.to_id AND lt.snapshot_end IS NULL
             WHERE e.scope_kind=?1 AND e.artifact_id=?2 AND e.branch=?3 AND e.from_id=?4
                 AND e.to_id=?5 AND e.edge_family=?6 AND e.relation_kind=?7 AND e.snapshot_end IS NULL
                 AND f.scope_kind=e.scope_kind AND f.artifact_id=e.artifact_id AND f.branch=e.branch AND f.node_id=e.from_id
                 AND t.scope_kind=e.scope_kind AND t.artifact_id=e.artifact_id AND t.branch=e.branch AND t.node_id=e.to_id
                 AND (f.uuid=lf.uuid OR f.snapshot_end <= lf.snapshot_start)
                 AND (t.uuid=lt.uuid OR t.snapshot_end <= lt.snapshot_start)
                 AND (f.uuid<>lf.uuid OR t.uuid<>lt.uuid)",
            (scope_kind, artifact_id, branch, edge.from.as_str(), edge.to.as_str(),
             edge.edge_family.as_str(), relation_kind),
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)),
        ).optional()?;
        let Some((start, lost_endpoint, live_start)) = displaced else {
            return Err(mk_conflict(WorkingEdgeConflict::AlreadyOpen));
        };
        if is_gdd_working_band(Snapshot::new(start)) {
            return Err(mk_conflict(WorkingEdgeConflict::AlreadyOpen));
        }
        // Leave a gap before the explicit mint. Only incident-edge carries
        // close exactly at the successor start. A provisional close in this
        // band reopens on abandon and moves to the next committed pin on publish.
        let end = Snapshot::new(lost_endpoint.max(Snapshot::working(session_band, 1)?.value()));
        if end.band() != session_band || !is_gdd_working_band(end) || start >= end.value() {
            return Err(mk_conflict(WorkingEdgeConflict::AlreadyOpen));
        }
        close = Some((start, end));
        endpoint_floor = Some(end.value().max(live_start - 1));
    }
    if let Some(latest) = max_start
        .into_iter()
        .chain(max_end)
        .chain(endpoint_floor)
        .max()
        && open_at.value() <= latest
    {
        return Err(mk_conflict(WorkingEdgeConflict::BackwardOpen {
            attempted: open_at.value(),
            latest,
        }));
    }

    Ok(EdgePlan {
        new_snapshot: open_at,
        close,
    })
}

/// The open edge row [`validate_and_plan_edge_close`] reads.
pub(crate) const EDGE_CLOSE_OPEN_ROW_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start, algo_provenance, confidence, confidence_tier FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND ",
    w::open!()
));

/// CAS read leg for ONE [`WorkingSetOp::EdgeClose`] (D3s-1a relationship
/// delete): reads the edge identity's single open row under `tx`'s write lock
/// and checks BOTH the working snapshot (`StaleSeq`) AND the
/// [`edge_content_fingerprint`] (`ContentHash`) — the locator-less drift guard
/// replacing a node's `region_hash`. Missing ⇒ `NoOpenRow`, duplicated ⇒
/// `MultipleOpenRows`. Plans the window-close at `working(N, next seq)` derived
/// from the open row's actual `snapshot_start`.
fn validate_and_plan_edge_close(
    tx: &Connection,
    layout: Layout,
    c: &WorkingEdgeClose,
) -> Result<EdgePlan, SqliteError> {
    let (scope_kind, artifact_id, branch) = scope_columns(&c.scope);
    let relation_kind = c.relation_kind.as_deref().unwrap_or("");

    let mut stmt = tx.prepare(EDGE_CLOSE_OPEN_ROW_SQL.get(layout))?;
    let mut rows = stmt.query((
        scope_kind,
        artifact_id,
        branch,
        c.from.as_str(),
        c.to.as_str(),
        c.edge_family.as_str(),
        relation_kind,
    ))?;

    let Some(row) = rows.next()? else {
        return Err(edge_conflict(
            &c.scope,
            &c.from,
            &c.to,
            c.edge_family,
            c.relation_kind.as_deref(),
            WorkingEdgeConflict::NoOpenRow,
        ));
    };
    let open_start: i64 = row.get(0)?;
    let algo_provenance: String = row.get(1)?;
    // Stored f64; f32→f64→f32 round-trips exactly so the re-hash matches the
    // caller's f32-domain fingerprint.
    let confidence: f64 = row.get(2)?;
    let tier_token: String = row.get(3)?;

    // Exactly-one-open-row is the crate's identity invariant.
    if rows.next()?.is_some() {
        return Err(edge_conflict(
            &c.scope,
            &c.from,
            &c.to,
            c.edge_family,
            c.relation_kind.as_deref(),
            WorkingEdgeConflict::MultipleOpenRows,
        ));
    }

    // A carry closes its source exactly at its successor's start. An explicit
    // EdgeOpen must leave a gap after every prior window (the forward guard).
    let mut origin = Snapshot::new(open_start);
    let band = origin.band();
    if is_gdd_working_band(origin) {
        let mut history = tx.prepare(
            "SELECT snapshot_start, snapshot_end FROM edges
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND from_id = ?4 AND to_id = ?5 AND edge_family = ?6 AND relation_kind = ?7
               AND snapshot_start < ?8 ORDER BY snapshot_start DESC",
        )?;
        let mut prior = history.query((
            scope_kind,
            artifact_id,
            branch,
            c.from.as_str(),
            c.to.as_str(),
            c.edge_family.as_str(),
            relation_kind,
            open_start,
        ))?;
        while let Some(row) = prior.next()? {
            if row.get::<_, Option<i64>>(1)? != Some(origin.value()) {
                break;
            }
            origin = Snapshot::new(row.get(0)?);
            if !is_gdd_working_band(origin) || origin.band() != band {
                break;
            }
        }
    }
    if !is_gdd_working_band(origin) {
        return Err(edge_conflict(
            &c.scope,
            &c.from,
            &c.to,
            c.edge_family,
            c.relation_kind.as_deref(),
            WorkingEdgeConflict::CommittedClose {
                snapshot: origin.value(),
            },
        ));
    }

    // Seq/ABA guard (mirrors the node close's StaleSeq).
    if open_start != c.expected_snapshot.value() {
        return Err(edge_conflict(
            &c.scope,
            &c.from,
            &c.to,
            c.edge_family,
            c.relation_kind.as_deref(),
            WorkingEdgeConflict::StaleSeq {
                expected: c.expected_snapshot.value(),
                actual: open_start,
            },
        ));
    }

    // Content-hash drift guard: re-hash the open row's content (family +
    // relation come from the identity we matched on; algo/confidence/tier are
    // the row's live content) and compare to the caller's anchor.
    let tier = edge_tier_from_token(&tier_token)?;
    let open_hash = edge_content_fingerprint(
        c.edge_family,
        c.relation_kind.as_deref(),
        &algo_provenance,
        confidence as f32,
        tier,
    );
    if open_hash != c.expected_content_hash {
        return Err(edge_conflict(
            &c.scope,
            &c.from,
            &c.to,
            c.edge_family,
            c.relation_kind.as_deref(),
            WorkingEdgeConflict::ContentHash {
                expected: c.expected_content_hash.as_str().to_string(),
                actual: open_hash.as_str().to_string(),
            },
        ));
    }

    // Close AT working(band, next seq) derived from the open row's real
    // snapshot (a working row bumps its seq; the domain guard fails loud on
    // seq exhaustion, never a silent wrap). Edges are mint-only: `open_start` is
    // guaranteed a working-band value (the `CommittedClose` guard above), so this
    // always takes the seq-bump branch — `head_band` is unused (pass `0`).
    let (new_snapshot, _first_edit) = derive_new_snapshot(Snapshot::new(open_start), 0)?;

    Ok(EdgePlan {
        new_snapshot,
        close: Some((open_start, new_snapshot)),
    })
}

/// Write the planned window close, if any, before inserting a new edge row.
/// Returns the windows this op closed. MUST only run after every
/// op in the fold has passed its read-plan leg.
fn execute_edge_plan(
    tx: &Connection,
    role: crate::StoreRole,
    layout: Layout,
    op: &WorkingSetOp,
    plan: &EdgePlan,
) -> Result<u64, SqliteError> {
    let mut closed = 0;
    if let Some((start, end)) = plan.close {
        let WorkingSetOpIdentity::Edge {
            from,
            to,
            edge_family,
            relation_kind,
        } = op.identity()
        else {
            unreachable!("edge write plan requires an edge")
        };
        let (scope_kind, artifact_id, branch) = scope_columns(op.scope());
        SnapshotWindow::open(Snapshot::new(start)).close(end)?;
        closed = tx.execute(
            edge_rows::CLOSE_AT_ADVANCE_SQL.get(layout),
            (
                end.value(),
                scope_kind,
                artifact_id,
                branch,
                from.as_str(),
                to.as_str(),
                edge_family.as_str(),
                relation_kind.unwrap_or(""),
                start,
            ),
        )? as u64;
    }
    match op {
        WorkingSetOp::EdgeOpen(o) => {
            let edge = &o.edge;
            let (scope_kind, artifact_id, branch) = scope_columns(&edge.scope);
            let relation_kind = edge.relation_kind.as_deref().unwrap_or("");
            // Durable external-fact weight — `None` on every production edge
            // until EG1, round-tripped faithfully regardless (mirrors apply_edge).
            let veracity = edge.veracity.map(f64::from);
            let (span_ordinal, span_start, span_end) = crate::apply::span_columns(edge)?;
            tx.execute(
                edge_rows::working_edge_insert_sql(role),
                rusqlite::params![
                    scope_kind,
                    artifact_id,
                    branch,
                    edge.from.as_str(),
                    edge.to.as_str(),
                    edge.edge_family.as_str(),
                    relation_kind,
                    edge.algo_provenance.as_str(),
                    // Signed-zero canonicalized on store so a `-0.0` caller never
                    // drifts against the `+0.0` SQLite persists (ruling 3).
                    f64::from(canonical_confidence(edge.confidence)),
                    edge_tier_token(edge.confidence_tier),
                    veracity,
                    plan.new_snapshot.value(),
                    span_ordinal,
                    span_start,
                    span_end,
                ],
            )
            .map_err(|e| {
                // PK/unique collision ⇒ reused `snapshot_start` on this identity:
                // branchable `SeqReused`, never opaque `Backend` (ruling 3).
                let err = SqliteError::from(e);
                if is_pk_unique_violation(&err) {
                    edge_conflict(
                        &edge.scope,
                        &edge.from,
                        &edge.to,
                        edge.edge_family,
                        edge.relation_kind.as_deref(),
                        WorkingEdgeConflict::SeqReused {
                            snapshot: plan.new_snapshot.value(),
                        },
                    )
                } else {
                    err
                }
            })?;
            Ok(closed)
        }
        WorkingSetOp::EdgeClose(_) => Ok(closed),

        _ => unreachable!("execute_edge_plan is edge-only; node legs route to execute_plan"),
    }
}

impl SqliteStorage {
    /// Advances a GDD working-band edit for one node in place — a
    /// one-element [`Self::advance_working_set`] fold, so the single- and
    /// set-node paths share ONE implementation (no SQL/CAS drift). See the
    /// module doc for the first-edit-vs-in-place inference and the
    /// compare-and-set contract; see
    /// [`hylla_storage::Storage::advance_working`] for the port-level
    /// guarantees this satisfies.
    ///
    /// # Errors
    /// - [`SqliteError::Validation`] if `req.node` fails its own validation
    ///   (checked BEFORE any write — a failure guarantees zero writes).
    /// - [`SqliteError::WorkingAdvance`] on CAS drift (stale seq, `region_hash`
    ///   mismatch / content_hash drift on a locator-less row / no-or-multiple
    ///   open rows).
    /// - [`SqliteError::Snapshot`] if the derived new working snapshot would
    ///   exceed the band (`seq == SCALE-1` exhaustion) — fail-loud, never a
    ///   silent wrap into the next committed band.
    /// - [`SqliteError::Backend`]/[`SqliteError::Json`] on a SQLite or
    ///   locator (de)serialization failure — the transaction drops uncommitted.
    pub async fn advance_working(
        &self,
        req: WorkingAdvance,
    ) -> Result<WorkingAdvanceReport, SqliteError> {
        let mut reports = self
            .advance_working_set(vec![WorkingSetOp::Advance(req)])
            .await?;
        // A one-element fold yields exactly one report; anything else is an
        // internal contract break, never a silent empty/oversized result.
        Ok(reports
            .pop()
            .expect("advance_working_set returns exactly one report per one-element fold"))
    }

    /// Advances/closes a WHOLE SET of GDD working-band ops — one intersection
    /// fold (node ops + D3s-1a edges) — in ONE `IMMEDIATE` transaction,
    /// all-or-nothing. Each [`WorkingSetOp`] is a node ADVANCE/CLOSE/OPEN or an
    /// edge EDGEOPEN/EDGECLOSE; node and edge legs mix freely. See
    /// [`hylla_storage::Storage::advance_working_set`] for the port contract.
    ///
    /// Order is VALIDATE-ALL-BEFORE-ANY-WRITE: empty-set / duplicate-identity
    /// (nodes AND edges, keyed independently) / node-and-edge field validation
    /// reject BEFORE the transaction opens; then every op's CAS
    /// ([`validate_and_plan`] for nodes, [`validate_and_plan_edge`] for edges)
    /// runs under the write lock, and only once the ENTIRE set validates does
    /// any write fire — so a single late drift drops the transaction with ZERO
    /// writes across the whole fold. Reports align 1:1 with `ops` (input order);
    /// a close's report carries `closed=true`, `first_edit=false`,
    /// `windows_closed=1`; an edge-open's carries `closed=false`,
    /// `first_edit=false`, `windows_closed=0`.
    ///
    /// # Errors
    /// - [`SqliteError::WorkingAdvanceEmptySet`] on an empty fold.
    /// - [`SqliteError::WorkingAdvance`] with
    ///   [`WorkingAdvanceConflict::DuplicateNode`] / [`SqliteError::WorkingEdgeAdvance`]
    ///   with [`WorkingEdgeConflict::DuplicateEdge`] if one identity appears
    ///   twice, or any per-op CAS drift discriminant.
    /// - [`SqliteError::Validation`] on any advance's/open's invalid node or
    ///   edge fields; [`SqliteError::Snapshot`] on seq exhaustion;
    ///   [`SqliteError::Backend`]/[`SqliteError::Json`] on a backend failure.
    /// - [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported
    ///   stamp, read again under the write lock; nothing is written.
    pub async fn advance_working_set(
        &self,
        ops: Vec<WorkingSetOp>,
    ) -> Result<Vec<WorkingAdvanceReport>, SqliteError> {
        let layout = self.layout();
        // An empty fold is a caller bug, not a silent zero-node success.
        if ops.is_empty() {
            return Err(SqliteError::WorkingAdvanceEmptySet);
        }

        // Validate every NEW node/edge BEFORE the dedup pass (validation
        // precedes dedup so the validated identity is the one deduped). Without this
        // order a `Contains/None` + `Contains/Some("")` fold would collide on the
        // `relation_kind.unwrap_or("")` dedup key and mint a `DuplicateEdge` for what
        // is really a `RelationKindForbidden` VALIDATION fault (`Some("")` on a
        // family that carries no relation aliases the empty-string `None` sentinel).
        // Field/identity validation first ⇒ the true `Validation` variant wins. A bad
        // edit/create is a zero-write reject for the whole fold; a close carries no
        // new content (nothing to validate — it only closes a window), but an
        // EdgeClose's raw identity fields MUST still obey the family-conditional
        // relation_kind rule.
        for op in &ops {
            match op {
                WorkingSetOp::Advance(req) => req
                    .node
                    .validate()
                    .map_err(ChangeSetError::from)
                    .map_err(SqliteError::Validation)?,
                WorkingSetOp::Open(o) | WorkingSetOp::OpenMoveDestination(o) => {
                    // A working-band MINT requires an artifact-keyed scope:
                    // the working band is per-(artifact,branch), so a
                    // corpus-scoped open row would be un-promotable/un-reconcilable
                    // (no artifact head band to advance). Corpus-scope mode-2
                    // metadata rides the corpus-SENTINEL ArtifactRef at the MCP
                    // layer (U2 idiom, D3), which IS artifact-scoped — a genuine
                    // `Scope::Corpus` open is a typed zero-write reject.
                    require_artifact_scope(&o.node.core.scope, &o.node.core.id)?;
                    o.node
                        .validate()
                        .map_err(ChangeSetError::from)
                        .map_err(SqliteError::Validation)?;
                }
                WorkingSetOp::EdgeOpen(o) => {
                    // Edge working-band mint: same artifact-keyed-scope requirement
                    // as the node open; `from` names the reject.
                    require_artifact_scope(&o.edge.scope, &o.edge.from)?;
                    o.edge
                        .validate()
                        .map_err(ChangeSetError::from)
                        .map_err(SqliteError::Validation)?;
                }
                // An EdgeClose carries no `Edge` to `.validate()`, but its raw
                // identity fields MUST still obey the family-conditional
                // relation_kind rule — `Some("")` aliasing the `None` sentinel is a
                // typed reject (F-D3s-1a-2 ruling 3), so a `''`-carrying close can
                // never false-match a `None` open row.
                WorkingSetOp::EdgeClose(c) => {
                    validate_edge_identity(c.edge_family, c.relation_kind.as_deref())
                        .map_err(ChangeSetError::from)
                        .map_err(SqliteError::Validation)?;
                }
                WorkingSetOp::Close(c) => {
                    // FULL symmetry with Open/EdgeOpen: a close targets a working
                    // band that is keyed per-(artifact,branch), so a `Scope::Corpus`
                    // close names no artifact head band to advance — a typed
                    // zero-write reject, exactly as the mint legs.
                    // Route the SAME `require_artifact_scope` gate FIRST, then the
                    // ArtifactRef field check: an empty-field ref is inert TODAY
                    // (empty-key SQL matches zero rows → `NoOpenRow`), but that lets
                    // a phantom scope MASQUERADE as a benign no-op — reject LOUD
                    // before the read, the same typed `InvalidScope(EmptyArtifactId)`
                    // `reconcile_working_band` mints on a phantom key.
                    require_artifact_scope(&c.scope, &c.id)?;
                    if let Scope::Artifact(a) = &c.scope {
                        a.validate().map_err(|e| {
                            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(
                                e,
                            )))
                        })?;
                    }
                }
            }
        }

        // Reject a fold naming one identity twice — NODES and EDGES keyed
        // INDEPENDENTLY (distinct tables/identity shapes) so a node_id can never
        // false-collide with an edge endpoint. Keyed on the PHYSICAL identity
        // columns (matching the row uniqueness the SQL enforces) over the ALREADY-
        // VALIDATED identities, all BEFORE any write.
        {
            let mut seen_nodes: HashSet<(&str, &str, &str, &str)> = HashSet::new();
            let mut seen_edges: HashSet<(&str, &str, &str, &str, &str, &str, &str)> =
                HashSet::new();
            for op in &ops {
                let (scope_kind, artifact_id, branch) = scope_columns(op.scope());
                match op.identity() {
                    WorkingSetOpIdentity::Node(id) => {
                        if !seen_nodes.insert((scope_kind, artifact_id, branch, id.as_str())) {
                            return Err(advance_conflict(
                                id,
                                WorkingAdvanceConflict::DuplicateNode,
                            ));
                        }
                    }
                    WorkingSetOpIdentity::Edge {
                        from,
                        to,
                        edge_family,
                        relation_kind,
                    } => {
                        if !seen_edges.insert((
                            scope_kind,
                            artifact_id,
                            branch,
                            from.as_str(),
                            to.as_str(),
                            edge_family.as_str(),
                            relation_kind.unwrap_or(""),
                        )) {
                            return Err(edge_conflict(
                                op.scope(),
                                from,
                                to,
                                edge_family,
                                relation_kind,
                                WorkingEdgeConflict::DuplicateEdge,
                            ));
                        }
                    }
                }
            }
        }

        let artifacts: BTreeSet<_> = ops
            .iter()
            .filter_map(|op| match op.scope() {
                Scope::Artifact(artifact) => Some(artifact.clone()),
                Scope::Corpus => None,
            })
            .collect();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                for artifact in &artifacts {
                    reject_applied_checkpoint(&tx, artifact, "advance_working_set")?;
                }

                // VALIDATE ALL (every op's CAS) BEFORE ANY write — a late failure
                // returns here and drops `tx`, leaving zero writes across the fold.
                let mut plans = Vec::with_capacity(ops.len());
                // A mixed node/edge fold can replace an endpoint after planning.
                let stable_endpoints = role == crate::StoreRole::Corpus
                    && ops
                        .iter()
                        .all(|op| matches!(op.identity(), WorkingSetOpIdentity::Edge { .. }));
                for op in &ops {
                    let plan = match op {
                        WorkingSetOp::EdgeOpen(_) | WorkingSetOp::EdgeClose(_) => {
                            OpPlan::Edge(validate_and_plan_edge(&tx, layout, op, stable_endpoints)?)
                        }
                        _ => OpPlan::Node(validate_and_plan(&tx, layout, op)?),
                    };
                    plans.push(plan);
                }

                // Whole set validated → write every op, then commit atomically.
                let mut successors = BTreeMap::new();
                let mut reports = Vec::with_capacity(ops.len());
                for (op, plan) in ops.iter().zip(&plans) {
                    let closed = op.is_close();
                    let report = match plan {
                        OpPlan::Node(node_plan) => {
                            let windows_closed = execute_plan(&tx, layout, op, node_plan)?;
                            if role == crate::StoreRole::Corpus
                                && let Some(prior) = node_plan.incident_predecessor
                                && let WorkingSetOpIdentity::Node(id) = op.identity()
                            {
                                successors
                                    .entry(scope_columns(op.scope()))
                                    .or_insert_with(Vec::new)
                                    .push((id.as_str(), node_plan.new_snapshot.value(), prior));
                            }
                            WorkingAdvanceReport {
                                new_snapshot: node_plan.new_snapshot,
                                // A close never inserts a row, so it is never a
                                // `first_edit` even when it closes a committed row.
                                first_edit: !closed && node_plan.first_edit,
                                windows_closed,
                                closed,
                            }
                        }
                        OpPlan::Edge(edge_plan) => {
                            let windows_closed =
                                execute_edge_plan(&tx, role, layout, op, edge_plan)?;
                            WorkingAdvanceReport {
                                new_snapshot: edge_plan.new_snapshot,
                                // Edge legs never carry a node first-edit (no committed→
                                // working promotion in D3s-1a — mint-only).
                                first_edit: false,
                                windows_closed,
                                closed,
                            }
                        }
                    };
                    reports.push(report);
                }

                // Carry after explicit edge writes: a closed edge stays closed, and
                // two replaced endpoints produce one edge generation per snapshot.
                for ((scope_kind, artifact_id, branch), nodes) in successors {
                    let scope = LayoutScope {
                        layout,
                        scope_kind,
                        artifact_id,
                        branch,
                    };
                    copy_incident_edges(&tx, &scope, IncidentWriter::Working(&nodes))?;
                }
                for artifact in &artifacts {
                    bump_mutation_epoch(&tx, artifact)?;
                }
                tx.commit()?;
                Ok(reports)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, Enrichment,
        EnrichmentStatus, HashHex, Locator, Node, NodeCore, NodeIdBuilder, NodeQuery, Scope,
        Snapshot, SnapshotPredicate, SnapshotWindow, corpus_concept_namespace,
    };
    use hylla_storage::error::WorkingEdgeConflict;
    use hylla_storage::traits::{WorkingEdgeClose, WorkingEdgeOpen, edge_content_fingerprint};
    use hylla_storage::{
        WorkingAdvance, WorkingAdvanceConflict, WorkingClose, WorkingOpen, WorkingSetOp,
    };
    use hylla_test_support::rows::{end_from_stored, open_sql};
    use pretty_assertions::assert_eq;

    use super::*;

    const REGION_A: &str = "ef46db3751d8e999";
    const REGION_B: &str = "1111111111111111";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/advance-fixture", "main").expect("non-empty ref")
    }

    /// A byte-addressable node (with a locator anchoring `region_hex`) opened
    /// at packed snapshot `snapshot`, named `name`.
    fn located_node(
        a: &ArtifactRef,
        segment: &str,
        snapshot: i64,
        name: &str,
        region_hex: &str,
    ) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(a).segment(segment).build(),
                scope: Scope::Artifact(a.clone()),
                kind: "code.Function".into(),
                name: name.into(),
                locator: Some(Locator {
                    file_path: String::from("src/lib.rs").into(),
                    start_byte: 0,
                    end_byte: 10,
                    start_line: 1,
                    start_col: 0,
                    end_line: 1,
                    end_col: 10,
                    region_hash: HashHex::parse(region_hex).expect("valid hash"),
                    file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("valid hash"),
                    file_norm_hash: HashHex::parse("eff696b098387009").expect("valid hash"),
                }),
                content: Some(name.to_string()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(snapshot)),
            enrichment: None,
            position: None,
        }
    }

    fn changeset(a: &ArtifactRef, node: Node) -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![node],
            edges: Vec::new(),
        }
    }

    /// Builds a [`WorkingAdvance`] request for `segment` expecting the open row
    /// at `expected`, anchoring `region_hex`.
    fn adv(a: &ArtifactRef, segment: &str, expected: Snapshot, region_hex: &str) -> WorkingAdvance {
        WorkingAdvance {
            node: located_node(a, segment, 0, &format!("{segment}-edit"), region_hex),
            expected_snapshot: expected,
            expected_region_hash: HashHex::parse(region_hex).unwrap(),
        }
    }

    /// [`adv`] wrapped as a [`WorkingSetOp::Advance`] fold entry.
    fn adv_op(
        a: &ArtifactRef,
        segment: &str,
        expected: Snapshot,
        region_hex: &str,
    ) -> WorkingSetOp {
        WorkingSetOp::Advance(adv(a, segment, expected, region_hex))
    }

    /// Builds a [`WorkingSetOp::Close`] fold entry for `segment` expecting the
    /// open row at `expected`, anchoring `region_hex` (mid-session
    /// delete).
    fn close_op(
        a: &ArtifactRef,
        segment: &str,
        expected: Snapshot,
        region_hex: &str,
    ) -> WorkingSetOp {
        WorkingSetOp::Close(WorkingClose {
            scope: Scope::Artifact(a.clone()),
            id: NodeIdBuilder::new(a).segment(segment).build(),
            expected_snapshot: expected,
            expected_region_hash: HashHex::parse(region_hex).unwrap(),
        })
    }

    /// Builds a [`WorkingSetOp::Open`] fold entry for `segment` opening a fresh
    /// row at `open_at` (create / move-dest). The node's `snapshot_start` is
    /// the snapshot it opens at, honored verbatim by the adapter.
    fn open_op(
        a: &ArtifactRef,
        segment: &str,
        open_at: Snapshot,
        region_hex: &str,
    ) -> WorkingSetOp {
        WorkingSetOp::Open(WorkingOpen {
            node: located_node(
                a,
                segment,
                open_at.value(),
                &format!("{segment}-new"),
                region_hex,
            ),
        })
    }

    /// The single OPEN row's `(snapshot_start, name, content)` for `id`, or
    /// `None` when the identity has no open row (e.g. after a close). Lets the
    /// zero-write assertions check field-level state, not just row counts.
    async fn open_row_fields(
        store: &SqliteStorage,
        id: &str,
    ) -> Option<(i64, String, Option<String>)> {
        let mut rows = store
            .conn
            .query(
                &format!(
                    "SELECT snapshot_start, name, content FROM nodes
                 WHERE node_id = ?1 AND {open}",
                    open = open_sql("")
                ),
                [id],
            )
            .await
            .expect("open-row query");
        let row = rows.next().await.expect("row")?;
        Some((
            row.get(0).expect("version_start"),
            row.get(1).expect("name"),
            row.get(2).expect("content"),
        ))
    }

    async fn fresh() -> (SqliteStorage, ArtifactRef) {
        let store = SqliteStorage::open_in_memory().await.expect("open");
        store.ensure_schema().await.expect("schema");
        (store, artifact())
    }

    /// Seeds a COMMITTED anchor node at `committed(band)` so the artifact's
    /// in-txn session head lands at `band` — the minimal committed
    /// content a working-band `Open`/`EdgeOpen` at `band` now requires (mint band
    /// == `max(head, 1)`, W11-5b). A DISTINCT identity ("anchor") so it never
    /// collides with the node/edge the test drives, nor appears in `edge_rows` /
    /// per-id `row_counts` assertions. Real `apply` (never `seed_raw`): the anchor
    /// is genuine committed content, `committed(band)` off the working band.
    async fn seed_committed_head(store: &SqliteStorage, a: &ArtifactRef, band: i64) {
        store
            .apply(changeset(
                a,
                located_node(
                    a,
                    "anchor",
                    Snapshot::committed(band).unwrap().value(),
                    "anchor",
                    REGION_A,
                ),
            ))
            .await
            .expect("seed committed anchor head");
    }

    async fn row_counts(store: &SqliteStorage, id: &str) -> (i64, i64, i64) {
        // (total rows, open rows, working-band rows) for the identity.
        let mut rows = store
            .conn
            .query(
                &format!(
                    "SELECT
                     COUNT(*),
                     COUNT(*) FILTER (WHERE {open}),
                     COUNT(*) FILTER (WHERE snapshot_start % 1000000 != 0)
                 FROM nodes WHERE node_id = ?1",
                    open = open_sql("")
                ),
                [id],
            )
            .await
            .expect("count query");
        let row = rows.next().await.expect("row").expect("one row");
        (
            row.get(0).expect("total"),
            row.get(1).expect("open"),
            row.get(2).expect("working"),
        )
    }

    /// In-place advance NEVER grows the row set: 5 advances over a working row
    /// leave exactly ONE row (the band-wide no-history-row invariant).
    #[tokio::test]
    async fn row_count_stays_one_across_five_in_place_advances() {
        let (store, a) = fresh().await;
        // Seed an already-open WORKING row at working(2,1) so every advance is
        // the in-place path.
        let seed_snap = Snapshot::working(2, 1).unwrap().value();
        store
            .seed_raw(changeset(
                &a,
                located_node(&a, "n", seed_snap, "seed", REGION_A),
            ))
            .await
            .expect("seed working row");
        let id = NodeIdBuilder::new(&a).segment("n").build();

        let mut expected = Snapshot::working(2, 1).unwrap();
        for i in 2..=6 {
            // The edited node re-anchors REGION_A each time (its NEW locator is
            // what the NEXT advance must expect).
            let node = located_node(&a, "n", 0, &format!("edit{i}"), REGION_A);
            let report = store
                .advance_working(WorkingAdvance {
                    node,
                    expected_snapshot: expected,
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                })
                .await
                .expect("in-place advance");
            assert!(
                !report.first_edit,
                "working expectation ⇒ in-place, not first edit"
            );
            assert_eq!(
                report.windows_closed, 0,
                "in-place advance closes no window"
            );
            assert_eq!(report.new_snapshot, Snapshot::working(2, i).unwrap());

            let (total, open, working) = row_counts(&store, id.as_str()).await;
            assert_eq!(
                total, 1,
                "advance {i}: exactly one row, no history row minted"
            );
            assert_eq!(open, 1, "advance {i}: exactly one open row");
            assert_eq!(working, 1, "advance {i}: exactly one working-band row");
            expected = report.new_snapshot;
        }
    }

    /// First edit off a COMMITTED open row closes it at working(N,1) and
    /// inserts exactly ONE working row — the only history row a session makes.
    #[tokio::test]
    async fn first_edit_closes_committed_and_inserts_one_working() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        store
            .seed_raw(changeset(
                &a,
                located_node(&a, "n", committed, "committed", REGION_A),
            ))
            .await
            .expect("seed committed row");
        let id = NodeIdBuilder::new(&a).segment("n").build();

        let report = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "working-edit", REGION_A),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");

        assert!(report.first_edit, "committed expectation ⇒ first edit");
        assert_eq!(
            report.windows_closed, 1,
            "first edit closes the committed row"
        );
        assert_eq!(report.new_snapshot, Snapshot::working(2, 1).unwrap());

        // Two physical rows: the closed committed row + one open working row.
        let (total, open, working) = row_counts(&store, id.as_str()).await;
        assert_eq!(total, 2, "closed committed row + one open working row");
        assert_eq!(open, 1, "exactly one open row after first edit");
        assert_eq!(working, 1, "exactly one working-band row after first edit");

        // The committed row is now closed at working(2,1).
        let mut rows = store
            .conn
            .query(
                "SELECT snapshot_end FROM nodes WHERE node_id = ?1 AND snapshot_start = ?2",
                (id.as_str(), committed),
            )
            .await
            .expect("committed row query");
        let end: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(end, Snapshot::working(2, 1).unwrap().value());
    }

    /// A corpus-scoped located node opened at raw `snapshot`, named `name` — the
    /// [`located_node`] twin for the [`Scope::Corpus`] mint-scope-reject probe.
    fn corpus_node(a: &ArtifactRef, segment: &str, snapshot: i64, name: &str) -> Node {
        let mut node = located_node(a, segment, snapshot, name, REGION_A);
        node.core.scope = Scope::Corpus;
        // AF8 (D2): a Corpus-scoped node's id must live under the corpus-concept
        // namespace (id↔scope coherence), so build the id there — these probes
        // exercise the advance SCOPE reject (`require_artifact_scope`, scope-keyed,
        // not id-keyed), NOT a NodeCore field-validation fault. `a` still seeds the
        // locator base via `located_node`.
        node.core.id = NodeIdBuilder::new(&corpus_concept_namespace())
            .segment(segment)
            .build();
        node
    }

    /// The corpus-namespace id `corpus_node(_, seg, …)` builds — the seed, the
    /// advance/close target, and the `row_counts` key must all agree on it.
    fn corpus_id(segment: &str) -> hylla_model::NodeId {
        NodeIdBuilder::new(&corpus_concept_namespace())
            .segment(segment)
            .build()
    }

    /// B0-ADV (M1): a LEGACY band-0 COMMITTED open row (`Snapshot::new(7)`,
    /// raw `7 % SCALE != 0` so `is_working()` lies `true`) must take the
    /// FIRST-EDIT leg, NOT the in-place UPDATE that would DESTROY committed
    /// content. The committed row closes, a working successor is minted at
    /// `working(1,1)` (head band 0 clamped to 1), and `At(new(7))` still resolves
    /// the ORIGINAL — history preserved. Pre-fix (branch on `is_working`) this row
    /// was updated in place, `At(7)` returning the edit and zero history rows.
    #[tokio::test]
    async fn b0_adv_legacy_band0_committed_first_edits_not_in_place() {
        let (store, a) = fresh().await;
        // Legacy band-0 committed content: raw value 7, off any SCALE boundary.
        store
            .seed_raw(changeset(
                &a,
                located_node(&a, "n", 7, "legacy-committed", REGION_A),
            ))
            .await
            .expect("seed legacy band-0 committed row");
        let id = NodeIdBuilder::new(&a).segment("n").build();

        let report = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "band0-edit", REGION_A),
                expected_snapshot: Snapshot::new(7),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("legacy band-0 first edit");

        assert!(report.first_edit, "band-0 committed value ⇒ FIRST edit");
        assert_eq!(
            report.windows_closed, 1,
            "first edit closes the committed row"
        );
        assert_eq!(
            report.new_snapshot,
            Snapshot::working(1, 1).unwrap(),
            "head band 0 clamped to a REAL working band 1"
        );

        // Two physical rows: the original (now closed) + one open working row —
        // NEVER one in-place-updated row. (The `working` count is the naive
        // `% SCALE != 0` modulo, which also counts the legacy band-0 original at
        // raw value 7 — so it is NOT asserted here; the row IDENTITIES are pinned
        // by the At/HEAD reads below.)
        let (total, open, _working) = row_counts(&store, id.as_str()).await;
        assert_eq!(total, 2, "closed original + minted working successor");
        assert_eq!(open, 1, "exactly one open row");

        // The original row closed at working(1,1), so it is STILL resolvable at
        // its committed snapshot — history was preserved, not destroyed.
        let seen: Vec<_> = futures::StreamExt::collect::<Vec<_>>(futures::StreamExt::map(
            store.nodes(NodeQuery {
                scope: Some(Scope::Artifact(a.clone())),
                snapshot: Some(SnapshotPredicate::at(Snapshot::new(7))),
                ..Default::default()
            }),
            |r| r.expect("row"),
        ))
        .await;
        let orig = seen
            .iter()
            .find(|n| n.core.id == id)
            .expect("original still resolves at At(7)");
        assert_eq!(orig.core.name.as_str(), "legacy-committed");
        assert_eq!(orig.version.snapshot_start, Snapshot::new(7));
    }

    /// C0-FE (M1 clamp): a `committed(0)` open row (value 0, head band 0)
    /// first-edits to a REAL working row (`working(1,1)`, `is_gdd_working_band`),
    /// NEVER a value-1 FAKE-committed row (`working(0,1) == 1`, itself off the
    /// working band, which reconcile/promote would mis-classify).
    #[tokio::test]
    async fn c0_fe_committed_zero_first_edit_mints_real_working_row() {
        let (store, a) = fresh().await;
        store
            .seed_raw(changeset(&a, located_node(&a, "n", 0, "head0", REGION_A)))
            .await
            .expect("seed committed(0) head row");

        let report = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "edit", REGION_A),
                expected_snapshot: Snapshot::committed(0).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("committed(0) first edit");

        assert!(report.first_edit, "committed(0) ⇒ first edit");
        assert_eq!(
            report.new_snapshot,
            Snapshot::working(1, 1).unwrap(),
            "band 0 clamped to a REAL working band, not working(0,1)==1"
        );
        assert!(
            is_gdd_working_band(report.new_snapshot),
            "minted successor is a REAL working-band row, not a value-1 fake-committed"
        );
        assert_ne!(
            report.new_snapshot,
            Snapshot::new(1),
            "the clamp precludes the value-1 fake-committed successor"
        );
    }

    /// A working row a GDD edit mints keeps the `plain-text` label its node
    /// carries, on the first-edit successor and on a fresh
    /// open alike: without it a size-cut node would read as structural until
    /// the next ingest.
    #[tokio::test]
    async fn a_working_row_keeps_its_split_label() {
        let (store, a) = fresh().await;
        let label = hylla_model::SplitLabel {
            label: "plain-text".into(),
            splitter_version: 1,
            size_chars: 40,
        };
        let labelled = |segment: &str, snapshot: i64, name: &str| {
            let mut node = located_node(&a, segment, snapshot, name, REGION_A);
            node.core.split_label = Some(label.clone());
            node
        };
        store
            .apply(changeset(
                &a,
                labelled("n", Snapshot::committed(1).unwrap().value(), "committed"),
            ))
            .await
            .expect("seed a labelled committed row");

        let report = store
            .advance_working(WorkingAdvance {
                node: labelled("n", 0, "edit"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");
        assert!(report.first_edit);
        store
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen {
                node: labelled("fresh", Snapshot::working(1, 1).unwrap().value(), "fresh"),
            })])
            .await
            .expect("open a fresh working row");

        let scope = Scope::Artifact(a.clone());
        for segment in ["n", "fresh"] {
            let id = NodeIdBuilder::new(&a).segment(segment).build();
            let got = store.get_node(&scope, &id).await.expect("open row");
            assert!(got.version.snapshot_start.is_working(), "{segment}");
            assert_eq!(got.core.split_label.as_ref(), Some(&label), "{segment}");
        }
    }

    /// CORPUS-ADV (M2): a FIRST-EDIT advance MINTS a working row, so a
    /// corpus-scoped committed row is a typed [`SqliteError::CasDrift`] reject
    /// (structurally un-promotable) BEFORE any close/mint — zero mutation. Closes
    /// the gap where `require_artifact_scope` covered only `Open`/`EdgeOpen`.
    #[tokio::test]
    async fn corpus_adv_first_edit_rejects_and_writes_nothing() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        store
            .seed_raw(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![corpus_node(&a, "n", committed, "corpus-committed")],
                edges: Vec::new(),
            })
            .await
            .expect("seed corpus committed row");
        let id = corpus_id("n");

        let err = store
            .advance_working(WorkingAdvance {
                node: corpus_node(&a, "n", 0, "corpus-edit"),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect_err("corpus first-edit advance must reject");
        assert!(
            matches!(&err, SqliteError::CasDrift { id: rid, .. } if *rid == id),
            "expected a CasDrift naming the node, got {err:?}"
        );

        // Zero mutation: the committed corpus row is untouched (still one open row
        // at the committed snapshot — no close, no minted working successor).
        let (total, open, working) = row_counts(&store, id.as_str()).await;
        assert_eq!(
            (total, open, working),
            (1, 1, 0),
            "rejected advance wrote nothing"
        );
    }

    /// CORPUS-CLOSE (M1): a FIRST-EDIT Close of a corpus-scoped
    /// COMMITTED row is a typed [`SqliteError::CasDrift`] reject with ZERO writes.
    /// The working-STATE scope guard now covers first-edit CLOSES (closing a
    /// committed row INTO the working band), not just mints — pre-fix the guard
    /// fired on `Open`/`EdgeOpen`/first-edit-Advance only, so a corpus Close
    /// closed the committed row into an artifact-unreachable working band
    /// (corpus HEAD loss). Because the state is refused up front, abandon/reconcile
    /// are never needed.
    #[tokio::test]
    async fn corpus_close_of_committed_rejects_and_writes_nothing() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        store
            .seed_raw(ChangeSet {
                scope: Scope::Corpus,
                evict_file_paths: Vec::new(),
                nodes: vec![corpus_node(&a, "n", committed, "corpus-committed")],
                edges: Vec::new(),
            })
            .await
            .expect("seed corpus committed row");
        let id = corpus_id("n");

        let err = store
            .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
                scope: Scope::Corpus,
                id: id.clone(),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })])
            .await
            .expect_err("corpus first-edit close must reject");
        assert!(
            matches!(&err, SqliteError::CasDrift { id: rid, .. } if *rid == id),
            "expected a CasDrift naming the node, got {err:?}"
        );

        // Zero mutation: the committed corpus row is untouched (one open row, not
        // closed into the working band).
        let (total, open, _working) = row_counts(&store, id.as_str()).await;
        assert_eq!((total, open), (1, 1), "rejected close wrote nothing");
    }

    /// CORPUS-CLOSE-WORKING (up-front-loop symmetry): a `WorkingSetOp::Close`
    /// naming a `Scope::Corpus` row at a WORKING-band `expected_snapshot` is a
    /// LOUD typed [`SqliteError::CasDrift`] reject via the pre-fold
    /// `require_artifact_scope` gate — the SAME reject `Open`/`EdgeOpen` mint.
    /// Pre-fix, the up-front loop's Close arm ran only the ArtifactRef field
    /// check (a no-op on `Scope::Corpus`), and the downstream working-STATE guard
    /// SKIPS the working band (`will_first_edit == false`), so the close fell
    /// through to an inert `NoOpenRow` (a corpus scope masquerading as a benign
    /// no-op) instead of the loud corpus reject.
    #[tokio::test]
    async fn corpus_close_of_working_row_rejects_via_scope_gate() {
        let (store, _a) = fresh().await;
        let id = corpus_id("n");

        // No seeded row: an artifact-scoped close here would be a NoOpenRow;
        // the corpus scope must be rejected FIRST, before that read.
        let err = store
            .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
                scope: Scope::Corpus,
                id: id.clone(),
                // WORKING-band snapshot ⇒ downstream `will_first_edit == false`,
                // so ONLY the up-front loop can catch the corpus scope.
                expected_snapshot: Snapshot::working(1, 1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })])
            .await
            .expect_err("corpus working-band close must reject via scope gate");
        assert!(
            matches!(&err, SqliteError::CasDrift { id: rid, .. } if *rid == id),
            "expected a CasDrift naming the node (not NoOpenRow), got {err:?}"
        );

        // Zero mutation: no row existed and none was minted.
        let (total, open, working) = row_counts(&store, id.as_str()).await;
        assert_eq!(
            (total, open, working),
            (0, 0, 0),
            "rejected close wrote nothing"
        );
    }

    /// H3 (empty-key close symmetry): a `WorkingSetOp::Close` whose scope
    /// ArtifactRef carries an empty field is a LOUD typed
    /// `InvalidScope(EmptyArtifactId)` reject BEFORE the read — never the inert
    /// `NoOpenRow` an empty-key SQL match would otherwise mint (a phantom scope
    /// masquerading as a benign no-op). Mirrors the Open/EdgeOpen scope gates.
    #[tokio::test]
    async fn empty_field_close_scope_rejects_invalid_scope_not_no_open_row() {
        let (store, a) = fresh().await;
        let bad = Scope::Artifact(ArtifactRef {
            artifact_id: "".into(),
            branch: "main".into(),
        });
        let id = NodeIdBuilder::new(&a).segment("n").build();
        let err = store
            .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
                scope: bad,
                id,
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })])
            .await
            .expect_err("empty-field close scope must reject before the read");
        assert!(
            matches!(
                err,
                SqliteError::Validation(hylla_model::ChangeSetError::Node(
                    hylla_model::NodeError::InvalidScope(hylla_model::ModelError::EmptyArtifactId)
                ))
            ),
            "expected typed InvalidScope(EmptyArtifactId), got {err:?}"
        );
    }

    /// A stale expected snapshot is a typed `StaleSeq` reject with zero writes.
    #[tokio::test]
    async fn stale_seq_is_typed_reject_and_writes_nothing() {
        let (store, a) = fresh().await;
        let seed = Snapshot::working(2, 2).unwrap().value();
        store
            .seed_raw(changeset(&a, located_node(&a, "n", seed, "seed", REGION_A)))
            .await
            .expect("seed");
        let id = NodeIdBuilder::new(&a).segment("n").build();

        // Caller expects an EARLIER seq than the open row carries.
        let err = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "edit", REGION_A),
                expected_snapshot: Snapshot::working(2, 1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect_err("stale seq must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                conflict: WorkingAdvanceConflict::StaleSeq { expected, actual },
                ..
            } if expected == Snapshot::working(2, 1).unwrap().value()
                && actual == seed
        ));

        // Zero writes: the open row is untouched at seq 2.
        let (total, open, _) = row_counts(&store, id.as_str()).await;
        assert_eq!((total, open), (1, 1), "rejected advance wrote nothing");
    }

    /// A drifted `region_hash` is a typed `RegionHash` reject with zero writes.
    #[tokio::test]
    async fn region_hash_mismatch_is_typed_reject_and_writes_nothing() {
        let (store, a) = fresh().await;
        let seed = Snapshot::working(2, 1).unwrap().value();
        store
            .seed_raw(changeset(&a, located_node(&a, "n", seed, "seed", REGION_A)))
            .await
            .expect("seed");
        let id = NodeIdBuilder::new(&a).segment("n").build();

        let err = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "edit", REGION_A),
                expected_snapshot: Snapshot::working(2, 1).unwrap(),
                // The open row anchors REGION_A; the caller resolved REGION_B.
                expected_region_hash: HashHex::parse(REGION_B).unwrap(),
            })
            .await
            .expect_err("region_hash drift must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                conflict: WorkingAdvanceConflict::RegionHash { .. },
                ..
            }
        ));

        let (total, open, _) = row_counts(&store, id.as_str()).await;
        assert_eq!((total, open), (1, 1), "rejected advance wrote nothing");
    }

    /// A working edit must be INVISIBLE to a committed-snapshot time-travel
    /// read: `as_of committed(N)` sees the pre-edit committed row, never the
    /// working row sitting in band N.
    #[tokio::test]
    async fn working_row_is_invisible_at_committed_as_of() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        store
            .seed_raw(changeset(
                &a,
                located_node(&a, "n", committed, "at-committed", REGION_A),
            ))
            .await
            .expect("seed committed");
        let id = NodeIdBuilder::new(&a).segment("n").build();

        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "at-working", REGION_A),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");

        // as_of committed(2): must resolve the closed committed row, not the
        // working row (which sits at snapshot_start = 2*SCALE+1 > 2*SCALE).
        let scope = Scope::Artifact(a.clone());
        let as_of = NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap())),
            ..Default::default()
        };
        let seen: Vec<_> = futures::StreamExt::collect::<Vec<_>>(futures::StreamExt::map(
            store.nodes(as_of),
            |r| r.expect("row"),
        ))
        .await;
        let node = seen
            .iter()
            .find(|n| n.core.id == id)
            .expect("committed row visible at as_of committed(2)");
        assert_eq!(node.core.name.as_str(), "at-committed");
        assert_eq!(node.version.snapshot_start, Snapshot::committed(2).unwrap());

        // HEAD still sees the working edit.
        let head = NodeQuery {
            scope: Some(scope),
            ..Default::default()
        };
        let head_seen: Vec<_> = futures::StreamExt::collect::<Vec<_>>(futures::StreamExt::map(
            store.nodes(head),
            |r| r.expect("row"),
        ))
        .await;
        let head_node = head_seen
            .iter()
            .find(|n| n.core.id == id)
            .expect("HEAD row");
        assert_eq!(head_node.core.name.as_str(), "at-working");
        assert_eq!(
            head_node.version.snapshot_start,
            Snapshot::working(2, 1).unwrap()
        );
    }

    /// Seq exhaustion (`working(N, SCALE-1)` → next) fails LOUD via the domain
    /// model's range guard, never wrapping into band N+1.
    #[tokio::test]
    async fn seq_overflow_at_scale_minus_one_fails_loud() {
        let (store, a) = fresh().await;
        let top = Snapshot::working(2, Snapshot::SCALE - 1).unwrap().value();
        store
            .seed_raw(changeset(&a, located_node(&a, "n", top, "seed", REGION_A)))
            .await
            .expect("seed top-of-band working row");

        let err = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "edit", REGION_A),
                expected_snapshot: Snapshot::working(2, Snapshot::SCALE - 1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect_err("seq at SCALE-1 must fail loud on the next advance");
        assert!(
            matches!(
                err,
                SqliteError::Snapshot(hylla_model::ModelError::WorkingSeqOutOfRange {
                    seq
                }) if seq == Snapshot::SCALE
            ),
            "expected a typed WorkingSeqOutOfRange overflow, got {err:?}"
        );
    }

    /// Carried enrichment: a committed row's enrichment survives the first
    /// edit into the new working row (structural edit never drops enrichment).
    #[tokio::test]
    async fn first_edit_carries_committed_enrichment_forward() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        let mut seed = located_node(&a, "n", committed, "committed", REGION_A);
        seed.enrichment = Some(Enrichment {
            algo_provenance: "llm-summary@v1".into(),
            algo_version: "v1".into(),
            review_due: true,
            last_reviewed_at: None,
            review_pass: 7,
            status: EnrichmentStatus::Enriched,
            summary: "grounded".into(),
        });
        store
            .seed_raw(changeset(&a, seed))
            .await
            .expect("seed enriched committed");
        let id = NodeIdBuilder::new(&a).segment("n").build();

        store
            .advance_working(WorkingAdvance {
                // The caller's NEW node carries NO enrichment; it must be
                // grafted from the committed row, not dropped.
                node: located_node(&a, "n", 0, "working-edit", REGION_A),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");

        let scope = Scope::Artifact(a.clone());
        let head = store.get_node(&scope, &id).await.expect("head node");
        let enr = head.enrichment.expect("enrichment carried forward");
        assert_eq!(enr.status, EnrichmentStatus::Enriched);
        assert_eq!(enr.review_pass, 7);
        assert!(enr.review_due);
    }

    /// An enrichment record of `status` as a submit writes it: not due.
    fn summary_record(status: EnrichmentStatus) -> Enrichment {
        Enrichment {
            algo_provenance: "llm-summary@v1".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status,
            summary: "grounded".into(),
        }
    }

    /// The `review_due` column of `id`'s open row, as a filter over the
    /// column reads it.
    async fn open_review_due_column(store: &SqliteStorage, id: &str) -> Option<i64> {
        let mut rows = store
            .conn
            .query(
                &format!(
                    "SELECT review_due FROM nodes WHERE node_id = ?1 AND {open}",
                    open = open_sql("")
                ),
                [id],
            )
            .await
            .expect("review_due query");
        let row = rows.next().await.expect("row").expect("one open row");
        row.get(0).expect("review_due")
    }

    /// A first edit carries the committed summary onto the new version. When
    /// the edit changed the node's own bytes (its `region_hash`), the carried
    /// summary no longer describes it: the new row is marked `review_due`, in
    /// the blob and in the column alike. A node that only moved keeps its
    /// `region_hash` and is not marked; a record that is no summary is never
    /// marked. The old version keeps the record written for it.
    #[tokio::test]
    async fn a_first_edit_marks_the_carried_summary_due_only_when_the_nodes_bytes_changed() {
        let committed = Snapshot::committed(2).unwrap();
        let cases = [
            (
                "edited",
                Some(EnrichmentStatus::Enriched),
                REGION_B,
                Some(true),
            ),
            (
                "moved",
                Some(EnrichmentStatus::Enriched),
                REGION_A,
                Some(false),
            ),
            (
                "ineligible",
                Some(EnrichmentStatus::EnrichmentIneligible),
                REGION_B,
                Some(false),
            ),
            ("bare", None, REGION_B, None),
        ];
        for (segment, status, new_region, due) in cases {
            let (store, a) = fresh().await;
            let scope = Scope::Artifact(a.clone());
            let mut seed = located_node(&a, segment, committed.value(), "committed", REGION_A);
            seed.enrichment = status.map(summary_record);
            store
                .apply(changeset(&a, seed.clone()))
                .await
                .expect("apply the committed node");
            let id = seed.core.id.clone();

            store
                .advance_working(WorkingAdvance {
                    node: located_node(&a, segment, 0, "edit", new_region),
                    expected_snapshot: committed,
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                })
                .await
                .expect("first edit");

            let head = store.get_node(&scope, &id).await.expect("head node");
            assert_eq!(
                head.enrichment.as_ref().map(|e| e.review_due),
                due,
                "{segment}: the carried record's mark"
            );
            assert_eq!(
                head.enrichment.map(|e| Enrichment {
                    review_due: false,
                    ..e
                }),
                seed.enrichment,
                "{segment}: the record is otherwise carried as it was"
            );
            assert_eq!(
                open_review_due_column(&store, id.as_str()).await,
                due.map(i64::from),
                "{segment}: the review_due column agrees with the blob"
            );
            let old = hylla_storage::Storage::get_node_at(&store, &scope, &id, committed)
                .await
                .expect("the old version");
            assert_eq!(
                old.enrichment, seed.enrichment,
                "{segment}: the old version keeps the record written for it"
            );
        }
    }

    /// A first edit that only moved a node leaves its summary unmarked; a later
    /// edit in the same session that changes its bytes marks it then. Once
    /// marked, a further edit keeps the mark.
    #[tokio::test]
    async fn an_in_place_edit_marks_the_carried_summary_due_when_the_nodes_bytes_change() {
        let (store, a) = fresh().await;
        let scope = Scope::Artifact(a.clone());
        let committed = Snapshot::committed(2).unwrap();
        let mut seed = located_node(&a, "n", committed.value(), "committed", REGION_A);
        seed.enrichment = Some(summary_record(EnrichmentStatus::Enriched));
        store
            .apply(changeset(&a, seed.clone()))
            .await
            .expect("apply the committed node");
        let id = seed.core.id.clone();

        let mut expected = (committed, REGION_A);
        for (step, new_region, due) in [
            ("moved on the first edit", REGION_A, false),
            ("its bytes changed in place", REGION_B, true),
            ("edited back in place", REGION_A, true),
        ] {
            let report = store
                .advance_working(WorkingAdvance {
                    node: located_node(&a, "n", 0, "edit", new_region),
                    expected_snapshot: expected.0,
                    expected_region_hash: HashHex::parse(expected.1).unwrap(),
                })
                .await
                .expect("advance");
            let head = store.get_node(&scope, &id).await.expect("head node");
            assert_eq!(
                head.enrichment.as_ref().map(|e| e.review_due),
                Some(due),
                "{step}: the carried summary's mark"
            );
            assert_eq!(
                open_review_due_column(&store, id.as_str()).await,
                Some(i64::from(due)),
                "{step}: the review_due column agrees with the blob"
            );
            expected = (report.new_snapshot, new_region);
        }
    }

    /// A locator-less node has no `region_hash`: its own bytes are its content
    /// fingerprint, so a changed content marks its carried summary and an
    /// unchanged one does not.
    #[tokio::test]
    async fn a_locator_less_edit_marks_the_carried_summary_due_when_its_content_changed() {
        let committed = Snapshot::committed(1).unwrap();
        for (new_content, due) in [("paper-v2", true), ("paper-v1", false)] {
            let (store, a) = fresh().await;
            let scope = Scope::Artifact(a.clone());
            let mut seed = unlocated_node(&a, "paper", committed.value(), "paper-v1");
            seed.enrichment = Some(summary_record(EnrichmentStatus::Enriched));
            store
                .apply(changeset(&a, seed.clone()))
                .await
                .expect("apply the committed node");
            store
                .advance_working(WorkingAdvance {
                    node: unlocated_node(&a, "paper", 0, new_content),
                    expected_snapshot: committed,
                    expected_region_hash: seed.core.content_fingerprint(),
                })
                .await
                .expect("first edit");
            let head = store
                .get_node(&scope, &seed.core.id)
                .await
                .expect("head node");
            assert_eq!(
                head.enrichment.as_ref().map(|e| e.review_due),
                Some(due),
                "{new_content}: the carried summary's mark"
            );
        }
    }

    /// Wt1 fix-round: a node COMMITTED with `veracity = Some(0.5)` via `apply`
    /// must keep that durable external-fact weight through the GDD write legs.
    /// The first edit (close committed + INSERT successor) inherits it even
    /// though the structural edit node carries `None`; a following in-place
    /// advance leaves it intact (never re-set from the always-`None` edit node).
    #[tokio::test]
    async fn committed_veracity_survives_first_edit_then_in_place_advance() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        let mut seed = located_node(&a, "n", committed, "committed", REGION_A);
        seed.core.veracity = Some(0.5);
        // Through the REAL public write path (`apply`), not `seed_raw`.
        store
            .apply(changeset(&a, seed))
            .await
            .expect("apply committed node with veracity");
        let id = NodeIdBuilder::new(&a).segment("n").build();
        let scope = Scope::Artifact(a.clone());

        // FIRST edit: successor working row inherits committed Some(0.5).
        let r1 = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "edit1", REGION_A),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");
        let head1 = store
            .get_node(&scope, &id)
            .await
            .expect("head after first edit");
        assert_eq!(
            head1.core.veracity,
            Some(0.5),
            "first-edit successor carries committed veracity forward"
        );

        // IN-PLACE advance: veracity column untouched, still Some(0.5).
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "edit2", REGION_A),
                expected_snapshot: r1.new_snapshot,
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("in-place advance");
        let head2 = store
            .get_node(&scope, &id)
            .await
            .expect("head after in-place");
        assert_eq!(
            head2.core.veracity,
            Some(0.5),
            "in-place advance leaves veracity intact"
        );
    }

    /// An edit embeds nothing, so a node a structural-only
    /// ingest wrote stays labelled through the first edit and an in-place
    /// advance, although the edit node itself carries no label. The control is
    /// an unlabelled sibling edited the same way, which stays unlabelled.
    #[tokio::test]
    async fn a_structural_only_label_survives_first_edit_then_in_place_advance() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        let scope = Scope::Artifact(a.clone());
        for (segment, labelled) in [("labelled", true), ("plain", false)] {
            let mut seed = located_node(&a, segment, committed, "committed", REGION_A);
            seed.core.structural_only = labelled;
            store
                .apply(changeset(&a, seed))
                .await
                .expect("apply committed node");
            let id = NodeIdBuilder::new(&a).segment(segment).build();

            let first = store
                .advance_working(WorkingAdvance {
                    node: located_node(&a, segment, 0, "edit1", REGION_A),
                    expected_snapshot: Snapshot::committed(2).unwrap(),
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                })
                .await
                .expect("first edit");
            let head = store.get_node(&scope, &id).await.expect("head");
            assert_eq!(head.core.structural_only, labelled, "{segment} first edit");

            store
                .advance_working(WorkingAdvance {
                    node: located_node(&a, segment, 0, "edit2", REGION_A),
                    expected_snapshot: first.new_snapshot,
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                })
                .await
                .expect("in-place advance");
            let head = store.get_node(&scope, &id).await.expect("head");
            assert_eq!(head.core.structural_only, labelled, "{segment} in place");
        }
    }

    /// A mixed fold — 1 committed first-touch + 2 already-working siblings —
    /// commits in ONE txn: the first-touch grows to 2 rows (closed committed +
    /// working), each sibling stays 1 row, and every node advances. Reports
    /// align 1:1 with input order.
    #[tokio::test]
    async fn set_mixed_first_touch_and_in_place_all_advance_atomically() {
        let (store, a) = fresh().await;
        // Seed: committed "c", already-working "w1"@(2,1), "w2"@(2,3).
        store
            .seed_raw(changeset(
                &a,
                located_node(
                    &a,
                    "c",
                    Snapshot::committed(2).unwrap().value(),
                    "c",
                    REGION_A,
                ),
            ))
            .await
            .expect("seed committed");
        for (seg, snap) in [("w1", (2, 1)), ("w2", (2, 3))] {
            let v = Snapshot::working(snap.0, snap.1).unwrap().value();
            store
                .seed_raw(changeset(&a, located_node(&a, seg, v, seg, REGION_A)))
                .await
                .expect("seed working");
        }

        let reports = store
            .advance_working_set(vec![
                adv_op(&a, "c", Snapshot::committed(2).unwrap(), REGION_A),
                adv_op(&a, "w1", Snapshot::working(2, 1).unwrap(), REGION_A),
                adv_op(&a, "w2", Snapshot::working(2, 3).unwrap(), REGION_A),
            ])
            .await
            .expect("mixed fold commits atomically");

        assert_eq!(reports.len(), 3, "one report per node, input-aligned");
        assert!(reports[0].first_edit, "c: committed ⇒ first edit");
        assert_eq!(reports[0].new_snapshot, Snapshot::working(2, 1).unwrap());
        assert_eq!(reports[0].windows_closed, 1);
        assert!(
            !reports[1].first_edit && !reports[2].first_edit,
            "siblings in-place"
        );
        assert_eq!(reports[1].new_snapshot, Snapshot::working(2, 2).unwrap());
        assert_eq!(reports[2].new_snapshot, Snapshot::working(2, 4).unwrap());

        let c_id = NodeIdBuilder::new(&a).segment("c").build();
        assert_eq!(
            row_counts(&store, c_id.as_str()).await,
            (2, 1, 1),
            "first-touch: closed committed + one open working row"
        );
        for seg in ["w1", "w2"] {
            let id = NodeIdBuilder::new(&a).segment(seg).build();
            assert_eq!(
                row_counts(&store, id.as_str()).await,
                (1, 1, 1),
                "{seg}: in-place advance mints no history row"
            );
        }
    }

    /// One stale seq in a set of 3 → typed error NAMING the offending node and
    /// ZERO writes on all three (all-or-nothing across the fold).
    #[tokio::test]
    async fn set_one_stale_seq_names_node_and_writes_nothing() {
        let (store, a) = fresh().await;
        for seg in ["s0", "s1", "s2"] {
            let v = Snapshot::working(2, 2).unwrap().value();
            store
                .seed_raw(changeset(&a, located_node(&a, seg, v, seg, REGION_A)))
                .await
                .expect("seed working");
        }

        let bad_id = NodeIdBuilder::new(&a).segment("s1").build();
        let err = store
            .advance_working_set(vec![
                adv_op(&a, "s0", Snapshot::working(2, 2).unwrap(), REGION_A),
                // s1 expects an EARLIER seq than the open row → StaleSeq.
                adv_op(&a, "s1", Snapshot::working(2, 1).unwrap(), REGION_A),
                adv_op(&a, "s2", Snapshot::working(2, 2).unwrap(), REGION_A),
            ])
            .await
            .expect_err("a stale seq must reject the whole fold");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                id,
                conflict: WorkingAdvanceConflict::StaleSeq { .. },
            } if id == bad_id
        ));

        // Field-level zero-write proof: every seed row is byte-intact — its
        // open `snapshot_start` still at working(2,2), its `name`/`content` the
        // pre-fold seed values (an advance would have bumped the seq AND
        // rewritten name→"{seg}-edit"/content).
        let seed_start = Snapshot::working(2, 2).unwrap().value();
        for seg in ["s0", "s1", "s2"] {
            let id = NodeIdBuilder::new(&a).segment(seg).build();
            assert_eq!(
                row_counts(&store, id.as_str()).await,
                (1, 1, 1),
                "{seg}: rejected fold wrote nothing"
            );
            assert_eq!(
                open_row_fields(&store, id.as_str()).await,
                Some((seed_start, seg.to_string(), Some(seg.to_string()))),
                "{seg}: open row byte-intact (version_start/name/content unchanged)"
            );
        }
    }

    /// One drifted `region_hash` in a set of 3 → typed error naming the node
    /// and ZERO writes across the fold.
    #[tokio::test]
    async fn set_one_region_mismatch_names_node_and_writes_nothing() {
        let (store, a) = fresh().await;
        for seg in ["r0", "r1", "r2"] {
            let v = Snapshot::working(2, 1).unwrap().value();
            store
                .seed_raw(changeset(&a, located_node(&a, seg, v, seg, REGION_A)))
                .await
                .expect("seed working");
        }

        let bad_id = NodeIdBuilder::new(&a).segment("r2").build();
        let err = store
            .advance_working_set(vec![
                adv_op(&a, "r0", Snapshot::working(2, 1).unwrap(), REGION_A),
                adv_op(&a, "r1", Snapshot::working(2, 1).unwrap(), REGION_A),
                // r2 resolved REGION_B but the open row anchors REGION_A.
                adv_op(&a, "r2", Snapshot::working(2, 1).unwrap(), REGION_B),
            ])
            .await
            .expect_err("a region_hash drift must reject the whole fold");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                id,
                conflict: WorkingAdvanceConflict::RegionHash { .. },
            } if id == bad_id
        ));

        // Field-level zero-write proof: each seed row untouched at working(2,1)
        // with its seed name/content (an advance would bump seq + rewrite them).
        let seed_start = Snapshot::working(2, 1).unwrap().value();
        for seg in ["r0", "r1", "r2"] {
            let id = NodeIdBuilder::new(&a).segment(seg).build();
            assert_eq!(
                row_counts(&store, id.as_str()).await,
                (1, 1, 1),
                "{seg}: rejected fold wrote nothing"
            );
            assert_eq!(
                open_row_fields(&store, id.as_str()).await,
                Some((seed_start, seg.to_string(), Some(seg.to_string()))),
                "{seg}: open row byte-intact (version_start/name/content unchanged)"
            );
        }
    }

    /// An empty fold fails LOUD (never a silent zero-node success).
    #[tokio::test]
    async fn set_empty_is_typed_reject() {
        let (store, _a) = fresh().await;
        let err = store
            .advance_working_set(Vec::new())
            .await
            .expect_err("an empty fold must reject");
        assert!(matches!(err, SqliteError::WorkingAdvanceEmptySet));
    }

    /// A fold naming the same identity twice is a typed `DuplicateNode` reject
    /// with zero writes — no double-advance in one call.
    #[tokio::test]
    async fn set_duplicate_identity_is_typed_reject_and_writes_nothing() {
        let (store, a) = fresh().await;
        let v = Snapshot::working(2, 1).unwrap().value();
        store
            .seed_raw(changeset(&a, located_node(&a, "d", v, "d", REGION_A)))
            .await
            .expect("seed working");
        let id = NodeIdBuilder::new(&a).segment("d").build();

        let err = store
            .advance_working_set(vec![
                adv_op(&a, "d", Snapshot::working(2, 1).unwrap(), REGION_A),
                adv_op(&a, "d", Snapshot::working(2, 1).unwrap(), REGION_A),
            ])
            .await
            .expect_err("a duplicate identity must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                id: got,
                conflict: WorkingAdvanceConflict::DuplicateNode,
            } if got == id
        ));
        assert_eq!(
            row_counts(&store, id.as_str()).await,
            (1, 1, 1),
            "duplicate reject wrote nothing"
        );
    }

    /// Reads the `snapshot_end` of the (single) row for `id`, or `None` when the
    /// row is still open — the close-point assertion for a mid-session delete.
    async fn row_version_end(store: &SqliteStorage, id: &str) -> Option<i64> {
        let mut rows = store
            .conn
            .query("SELECT snapshot_end FROM nodes WHERE node_id = ?1", [id])
            .await
            .expect("version_end query");
        let row = rows.next().await.expect("row").expect("one row");
        end_from_stored(row.get(0).expect("version_end"))
    }

    /// A mixed fold — 2 in-place advances + 1 CLOSE — commits in ONE
    /// txn: the advances bump their seq, the close window-closes its target at
    /// `working(N, next seq)` with NO successor row, and reports align 1:1.
    #[tokio::test]
    async fn set_two_advances_and_one_close_commit_atomically() {
        let (store, a) = fresh().await;
        for (seg, snap) in [("w1", (2, 1)), ("w2", (2, 2)), ("cw", (2, 1))] {
            let v = Snapshot::working(snap.0, snap.1).unwrap().value();
            store
                .seed_raw(changeset(&a, located_node(&a, seg, v, seg, REGION_A)))
                .await
                .expect("seed working");
        }

        let reports = store
            .advance_working_set(vec![
                adv_op(&a, "w1", Snapshot::working(2, 1).unwrap(), REGION_A),
                adv_op(&a, "w2", Snapshot::working(2, 2).unwrap(), REGION_A),
                close_op(&a, "cw", Snapshot::working(2, 1).unwrap(), REGION_A),
            ])
            .await
            .expect("mixed advance+close fold commits atomically");

        assert_eq!(reports.len(), 3, "one report per op, input-aligned");
        // Advances: in-place, no window closed.
        assert!(!reports[0].closed && !reports[0].first_edit && reports[0].windows_closed == 0);
        assert_eq!(reports[0].new_snapshot, Snapshot::working(2, 2).unwrap());
        assert!(!reports[1].closed && reports[1].windows_closed == 0);
        assert_eq!(reports[1].new_snapshot, Snapshot::working(2, 3).unwrap());
        // Close: closed flag set, one window closed, NEVER a first_edit.
        assert!(
            reports[2].closed && !reports[2].first_edit && reports[2].windows_closed == 1,
            "close: closed=true, first_edit=false, windows_closed=1"
        );
        assert_eq!(
            reports[2].new_snapshot,
            Snapshot::working(2, 2).unwrap(),
            "close of working(2,1) closes AT working(2,2)"
        );

        // Advances unchanged in row count; the close leaves ONE closed row.
        for seg in ["w1", "w2"] {
            let id = NodeIdBuilder::new(&a).segment(seg).build();
            assert_eq!(row_counts(&store, id.as_str()).await, (1, 1, 1));
        }
        let cw_id = NodeIdBuilder::new(&a).segment("cw").build();
        assert_eq!(
            row_counts(&store, cw_id.as_str()).await,
            (1, 0, 1),
            "close mints no successor row: one row, zero open"
        );
        assert_eq!(open_row_fields(&store, cw_id.as_str()).await, None);
        assert_eq!(
            row_version_end(&store, cw_id.as_str()).await,
            Some(Snapshot::working(2, 2).unwrap().value()),
            "closed AT working(2,2)"
        );
        // Invisible at HEAD.
        let err = store
            .get_node(&Scope::Artifact(a.clone()), &cw_id)
            .await
            .expect_err("closed node must be invisible at HEAD");
        assert!(matches!(err, SqliteError::NodeNotFound { .. }));
    }

    /// One STALE close in a fold of 3 → typed `StaleSeq` naming the close's
    /// node and ZERO writes across the fold (advances AND the close untouched).
    #[tokio::test]
    async fn set_one_stale_close_names_node_and_writes_nothing() {
        let (store, a) = fresh().await;
        for seg in ["a0", "cw", "a2"] {
            let v = Snapshot::working(2, 2).unwrap().value();
            store
                .seed_raw(changeset(&a, located_node(&a, seg, v, seg, REGION_A)))
                .await
                .expect("seed working");
        }

        let bad_id = NodeIdBuilder::new(&a).segment("cw").build();
        let err = store
            .advance_working_set(vec![
                adv_op(&a, "a0", Snapshot::working(2, 2).unwrap(), REGION_A),
                // cw expects an EARLIER seq than the open row → StaleSeq.
                close_op(&a, "cw", Snapshot::working(2, 1).unwrap(), REGION_A),
                adv_op(&a, "a2", Snapshot::working(2, 2).unwrap(), REGION_A),
            ])
            .await
            .expect_err("a stale close must reject the whole fold");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                id,
                conflict: WorkingAdvanceConflict::StaleSeq { .. },
            } if id == bad_id
        ));

        // Zero writes: every row still open at working(2,2), field-intact — the
        // close in particular did NOT close its window.
        let seed_start = Snapshot::working(2, 2).unwrap().value();
        for seg in ["a0", "cw", "a2"] {
            let id = NodeIdBuilder::new(&a).segment(seg).build();
            assert_eq!(row_counts(&store, id.as_str()).await, (1, 1, 1));
            assert_eq!(
                open_row_fields(&store, id.as_str()).await,
                Some((seed_start, seg.to_string(), Some(seg.to_string()))),
                "{seg}: rejected fold left the row byte-intact"
            );
        }
    }

    /// Close-of-COMMITTED-row: the committed row is closed at
    /// `working(N,1)` with NO successor — invisible at HEAD, yet still resolved
    /// by `as_of committed(N)` (its committed history is intact).
    #[tokio::test]
    async fn close_of_committed_row_invisible_at_head_visible_at_committed_as_of() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        store
            .seed_raw(changeset(
                &a,
                located_node(&a, "n", committed, "at-committed", REGION_A),
            ))
            .await
            .expect("seed committed");
        let id = NodeIdBuilder::new(&a).segment("n").build();

        let mut reports = store
            .advance_working_set(vec![close_op(
                &a,
                "n",
                Snapshot::committed(2).unwrap(),
                REGION_A,
            )])
            .await
            .expect("close of committed row");
        let report = reports.pop().expect("one report");
        assert!(
            report.closed && !report.first_edit && report.windows_closed == 1,
            "close of committed: closed=true, first_edit=false, windows_closed=1"
        );
        assert_eq!(report.new_snapshot, Snapshot::working(2, 1).unwrap());

        // One row, zero open, and it is a COMMITTED-band row (its
        // `snapshot_start` is committed(2), a SCALE multiple) — just closed.
        assert_eq!(row_counts(&store, id.as_str()).await, (1, 0, 0));
        assert_eq!(
            row_version_end(&store, id.as_str()).await,
            Some(Snapshot::working(2, 1).unwrap().value()),
        );

        // Invisible at HEAD.
        let err = store
            .get_node(&Scope::Artifact(a.clone()), &id)
            .await
            .expect_err("closed node invisible at HEAD");
        assert!(matches!(err, SqliteError::NodeNotFound { .. }));

        // Still resolved at as_of committed(2): window [committed(2),
        // working(2,1)) contains committed(2).
        let as_of = NodeQuery {
            scope: Some(Scope::Artifact(a.clone())),
            snapshot: Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap())),
            ..Default::default()
        };
        let seen: Vec<_> = futures::StreamExt::collect::<Vec<_>>(futures::StreamExt::map(
            store.nodes(as_of),
            |r| r.expect("row"),
        ))
        .await;
        let node = seen
            .iter()
            .find(|n| n.core.id == id)
            .expect("committed row visible at as_of committed(2)");
        assert_eq!(node.core.name.as_str(), "at-committed");
        assert_eq!(node.version.snapshot_start, Snapshot::committed(2).unwrap());
    }

    /// Close-of-WORKING-row: an already-working row is closed at
    /// `working(N, seq+1)` with no successor — invisible at HEAD.
    #[tokio::test]
    async fn close_of_working_row_invisible_at_head() {
        let (store, a) = fresh().await;
        let seed = Snapshot::working(2, 3).unwrap().value();
        store
            .seed_raw(changeset(&a, located_node(&a, "w", seed, "w", REGION_A)))
            .await
            .expect("seed working");
        let id = NodeIdBuilder::new(&a).segment("w").build();

        let mut reports = store
            .advance_working_set(vec![close_op(
                &a,
                "w",
                Snapshot::working(2, 3).unwrap(),
                REGION_A,
            )])
            .await
            .expect("close of working row");
        let report = reports.pop().expect("one report");
        assert!(report.closed && !report.first_edit && report.windows_closed == 1);
        assert_eq!(
            report.new_snapshot,
            Snapshot::working(2, 4).unwrap(),
            "close of working(2,3) closes AT working(2,4)"
        );

        assert_eq!(row_counts(&store, id.as_str()).await, (1, 0, 1));
        assert_eq!(
            row_version_end(&store, id.as_str()).await,
            Some(Snapshot::working(2, 4).unwrap().value()),
        );
        let err = store
            .get_node(&Scope::Artifact(a.clone()), &id)
            .await
            .expect_err("closed working node invisible at HEAD");
        assert!(matches!(err, SqliteError::NodeNotFound { .. }));
    }

    /// A fold naming one identity as BOTH an advance and a close is a typed
    /// `DuplicateNode` reject with zero writes — no ambiguous double-op.
    #[tokio::test]
    async fn set_duplicate_identity_across_advance_and_close_rejected() {
        let (store, a) = fresh().await;
        let v = Snapshot::working(2, 1).unwrap().value();
        store
            .seed_raw(changeset(&a, located_node(&a, "d", v, "d", REGION_A)))
            .await
            .expect("seed working");
        let id = NodeIdBuilder::new(&a).segment("d").build();

        let err = store
            .advance_working_set(vec![
                adv_op(&a, "d", Snapshot::working(2, 1).unwrap(), REGION_A),
                close_op(&a, "d", Snapshot::working(2, 1).unwrap(), REGION_A),
            ])
            .await
            .expect_err("advance+close on one identity must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                id: got,
                conflict: WorkingAdvanceConflict::DuplicateNode,
            } if got == id
        ));
        // Zero writes: the row is byte-intact at its seed state.
        assert_eq!(row_counts(&store, id.as_str()).await, (1, 1, 1));
        assert_eq!(
            open_row_fields(&store, id.as_str()).await,
            Some((v, "d".to_string(), Some("d".to_string()))),
        );
    }

    /// OPEN (create / move-dest): inserts the FIRST working row for a fresh
    /// identity at the caller-derived snapshot, honored verbatim — one open row,
    /// no window closed, `first_edit`/`closed` false.
    #[tokio::test]
    async fn open_inserts_a_fresh_working_row() {
        let (store, a) = fresh().await;
        let id = NodeIdBuilder::new(&a).segment("n").build();

        let mut reports = store
            .advance_working_set(vec![open_op(
                &a,
                "n",
                Snapshot::working(1, 1).unwrap(),
                REGION_A,
            )])
            .await
            .expect("open a fresh working row");
        let r = reports.pop().expect("one report");
        assert!(
            !r.closed && !r.first_edit && r.windows_closed == 0,
            "open: closed=false, first_edit=false, windows_closed=0"
        );
        assert_eq!(r.new_snapshot, Snapshot::working(1, 1).unwrap());

        // Exactly one open working row carrying the caller's snapshot + fields.
        assert_eq!(row_counts(&store, id.as_str()).await, (1, 1, 1));
        assert_eq!(
            open_row_fields(&store, id.as_str()).await,
            Some((
                Snapshot::working(1, 1).unwrap().value(),
                "n-new".to_string(),
                Some("n-new".to_string()),
            )),
        );
    }

    /// A GDD create or move-dest inside an artifact
    /// labelled structural-only embeds nothing either, so the fresh row takes
    /// the artifact's label even though the caller's node carries none. The
    /// control is an unlabelled artifact, whose fresh row stays unlabelled.
    #[tokio::test]
    async fn an_open_inside_a_structural_only_artifact_is_labelled() {
        for labelled in [true, false] {
            let (store, a) = fresh().await;
            store
                .upsert_artifact(
                    &a,
                    &hylla_storage::traits::ArtifactMeta {
                        display_name: "fixture".into(),
                        latest_version: Snapshot::committed(1).unwrap(),
                        split_label: None,
                        structural_only: labelled,
                    },
                )
                .await
                .expect("artifact metadata");
            store
                .advance_working_set(vec![open_op(
                    &a,
                    "n",
                    Snapshot::working(1, 1).unwrap(),
                    REGION_A,
                )])
                .await
                .expect("open a fresh working row");
            let id = NodeIdBuilder::new(&a).segment("n").build();
            let head = store
                .get_node(&Scope::Artifact(a.clone()), &id)
                .await
                .expect("head");
            assert_eq!(
                head.core.structural_only, labelled,
                "artifact label {labelled}"
            );
        }
    }

    /// OPEN over an identity that ALREADY has an open row is a typed
    /// `AlreadyOpen` reject (the anti-clobber gate) with ZERO writes — the seed
    /// row is byte-intact.
    #[tokio::test]
    async fn open_over_existing_open_row_is_typed_reject_and_writes_nothing() {
        let (store, a) = fresh().await;
        let seed = Snapshot::working(1, 1).unwrap().value();
        store
            .seed_raw(changeset(&a, located_node(&a, "n", seed, "seed", REGION_A)))
            .await
            .expect("seed an open working row");
        let id = NodeIdBuilder::new(&a).segment("n").build();

        let err = store
            .advance_working_set(vec![open_op(
                &a,
                "n",
                Snapshot::working(1, 2).unwrap(),
                REGION_A,
            )])
            .await
            .expect_err("opening over an existing open row must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                id: got,
                conflict: WorkingAdvanceConflict::AlreadyOpen,
            } if got == id
        ));

        assert_eq!(row_counts(&store, id.as_str()).await, (1, 1, 1));
        assert_eq!(
            open_row_fields(&store, id.as_str()).await,
            Some((seed, "seed".to_string(), Some("seed".to_string()))),
            "rejected open wrote nothing",
        );
    }

    /// A working-band MINT (`Open` / `EdgeOpen`) REQUIRES an
    /// artifact-keyed scope. A `Scope::Corpus` open is a typed zero-write reject
    /// (the working band is per-(artifact,branch); a corpus-scoped working row is
    /// structurally un-promotable/un-reconcilable). Corpus-scope metadata rides
    /// the corpus-SENTINEL `ArtifactRef` (an artifact scope) at the MCP layer, so
    /// a genuine `Scope::Corpus` reaching the port is a caller bug. Nodes AND
    /// edges; the reject fires in the pre-txn validation pass, so zero writes.
    #[tokio::test]
    async fn working_open_requires_artifact_scope_corpus_is_typed_reject() {
        let (store, a) = fresh().await;

        // Node open carrying `Scope::Corpus`.
        let mut node = located_node(
            &a,
            "n",
            Snapshot::working(1, 1).unwrap().value(),
            "seed",
            REGION_A,
        );
        node.core.scope = Scope::Corpus;
        let node_id = node.core.id.clone();
        let err = store
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen { node })])
            .await
            .expect_err("a corpus-scoped node open must reject");
        assert!(
            matches!(
                err,
                SqliteError::CasDrift { id, cause: CasDriftCause::WorkingBandAuthority, .. }
                    if id == node_id
            ),
            "node open reject must be a WorkingBandAuthority CasDrift naming the node"
        );

        // Edge open carrying `Scope::Corpus`.
        let mut edge = dep_edge(&a, "f", "t", Snapshot::working(1, 1).unwrap().value());
        edge.scope = Scope::Corpus;
        let from = edge.from.clone();
        let err = store
            .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge })])
            .await
            .expect_err("a corpus-scoped edge open must reject");
        assert!(
            matches!(
                err,
                SqliteError::CasDrift { id, cause: CasDriftCause::WorkingBandAuthority, .. }
                    if id == from
            ),
            "edge open reject must be a WorkingBandAuthority CasDrift naming the edge's from"
        );

        // Pre-txn reject ⇒ zero rows for the identity.
        assert_eq!(row_counts(&store, node_id.as_str()).await, (0, 0, 0));
    }

    /// A move-shaped fold — CLOSE the source open row + OPEN a fresh destination
    /// — commits in ONE atomic txn: the source goes to zero open rows (closed),
    /// the destination gains one fresh open working row, reports align 1:1.
    #[tokio::test]
    async fn set_close_source_and_open_dest_commit_atomically() {
        let (store, a) = fresh().await;
        store
            .seed_raw(changeset(
                &a,
                located_node(
                    &a,
                    "src",
                    Snapshot::working(1, 1).unwrap().value(),
                    "src",
                    REGION_A,
                ),
            ))
            .await
            .expect("seed source open row");

        let reports = store
            .advance_working_set(vec![
                close_op(&a, "src", Snapshot::working(1, 1).unwrap(), REGION_A),
                open_op(&a, "dst", Snapshot::working(1, 2).unwrap(), REGION_A),
            ])
            .await
            .expect("close-source + open-dest fold commits atomically");

        assert_eq!(reports.len(), 2, "one report per op, input-aligned");
        assert!(
            reports[0].closed && reports[0].windows_closed == 1,
            "source closed"
        );
        assert!(
            !reports[1].closed && !reports[1].first_edit && reports[1].windows_closed == 0,
            "dest opened, no window closed"
        );
        assert_eq!(reports[1].new_snapshot, Snapshot::working(1, 2).unwrap());

        let src_id = NodeIdBuilder::new(&a).segment("src").build();
        let dst_id = NodeIdBuilder::new(&a).segment("dst").build();
        assert_eq!(
            row_counts(&store, src_id.as_str()).await,
            (1, 0, 1),
            "source: one closed working row, zero open"
        );
        assert_eq!(
            row_counts(&store, dst_id.as_str()).await,
            (1, 1, 1),
            "dest: one fresh open working row"
        );
    }

    // ---- D3s-1a: edge working-band substrate ----

    /// A `depends_on/calls` edge between `from_seg`→`to_seg` opened at packed
    /// `snapshot`. Shared shape for the edge working-band tests.
    fn dep_edge(a: &ArtifactRef, from_seg: &str, to_seg: &str, snapshot: i64) -> Edge {
        Edge {
            from: NodeIdBuilder::new(a).segment(from_seg).build(),
            to: NodeIdBuilder::new(a).segment(to_seg).build(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: Scope::Artifact(a.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(snapshot)),
        }
    }

    /// The caller-side [`edge_content_fingerprint`] of `e` — the anchor an
    /// `EdgeClose` must carry (byte-identical to what the adapter re-hashes off
    /// the stored row).
    fn edge_hash(e: &Edge) -> HashHex {
        edge_content_fingerprint(
            e.edge_family,
            e.relation_kind.as_deref(),
            &e.algo_provenance,
            e.confidence,
            e.confidence_tier,
        )
    }

    /// An [`WorkingSetOp::EdgeOpen`] fold entry opening a fresh working edge row.
    fn edge_open_op(
        a: &ArtifactRef,
        from_seg: &str,
        to_seg: &str,
        open_at: Snapshot,
    ) -> WorkingSetOp {
        WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
            edge: dep_edge(a, from_seg, to_seg, open_at.value()),
        })
    }

    /// An [`WorkingSetOp::EdgeClose`] fold entry for `from_seg`→`to_seg`.
    fn edge_close_op(
        a: &ArtifactRef,
        from_seg: &str,
        to_seg: &str,
        expected: Snapshot,
        expected_content_hash: HashHex,
    ) -> WorkingSetOp {
        WorkingSetOp::EdgeClose(WorkingEdgeClose {
            scope: Scope::Artifact(a.clone()),
            from: NodeIdBuilder::new(a).segment(from_seg).build(),
            to: NodeIdBuilder::new(a).segment(to_seg).build(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".to_string()),
            expected_snapshot: expected,
            expected_content_hash,
        })
    }

    /// Raw `(snapshot_start, snapshot_end)` rows for an edge identity, ordered by
    /// `snapshot_start` — the field-level state a zero-write/round-trip assertion
    /// checks (avoids depending on the reader's dangling/snapshot semantics).
    async fn edge_rows(
        store: &SqliteStorage,
        from_seg: &str,
        to_seg: &str,
    ) -> Vec<(i64, Option<i64>)> {
        let mut rows = store
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end FROM edges
                 WHERE from_id LIKE ?1 AND to_id LIKE ?2 ORDER BY snapshot_start ASC",
                (format!("%{from_seg}"), format!("%{to_seg}")),
            )
            .await
            .expect("edge-row query");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push((
                row.get(0).expect("version_start"),
                end_from_stored(row.get(1).expect("version_end")),
            ));
        }
        out
    }

    /// EDGE OPEN round-trip: a fresh working edge row is visible at HEAD (open,
    /// at its working snapshot) yet invisible at a committed `as_of` — the
    /// mint-only substrate's core guarantee.
    #[tokio::test]
    async fn edge_open_round_trip_visible_at_head_invisible_at_committed() {
        let (store, a) = fresh().await;
        // Seed committed endpoint nodes so the edge is not dangling-filtered by
        // the reader at HEAD.
        let committed = Snapshot::committed(2).unwrap().value();
        for seg in ["f", "t"] {
            store
                .apply(changeset(
                    &a,
                    located_node(&a, seg, committed, seg, REGION_A),
                ))
                .await
                .expect("seed endpoint node");
        }
        let working = Snapshot::working(2, 1).unwrap();

        let reports = store
            .advance_working_set(vec![edge_open_op(&a, "f", "t", working)])
            .await
            .expect("edge open commits");
        assert_eq!(reports.len(), 1);
        assert!(
            !reports[0].closed && !reports[0].first_edit && reports[0].windows_closed == 0,
            "edge open: closed=false, first_edit=false, windows_closed=0"
        );
        assert_eq!(
            reports[0].new_snapshot, working,
            "opened at its working snapshot"
        );

        // Raw row state: exactly one OPEN working row at working(2,1).
        assert_eq!(
            edge_rows(&store, "f", "t").await,
            vec![(working.value(), None)],
            "one open working edge row at working(2,1)"
        );

        // Reader HEAD sees it.
        let scope = Scope::Artifact(a.clone());
        let head: Vec<Edge> = futures::StreamExt::collect::<Vec<_>>(futures::StreamExt::map(
            store.edges(EdgeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            }),
            |r| r.expect("edge"),
        ))
        .await;
        assert_eq!(head.len(), 1, "working edge visible at HEAD");
        assert_eq!(head[0].version.snapshot_start, working);

        // Reader as_of committed(2) does NOT — the working row sits above the band.
        let as_of: Vec<Edge> = futures::StreamExt::collect::<Vec<_>>(futures::StreamExt::map(
            store.edges(EdgeQuery {
                scope: Some(scope),
                snapshot: Some(SnapshotPredicate::at(Snapshot::committed(2).unwrap())),
                ..Default::default()
            }),
            |r| r.expect("edge"),
        ))
        .await;
        assert!(
            as_of.is_empty(),
            "working edge invisible at committed(2) as_of"
        );
    }

    /// EDGE CLOSE: closes the open working edge window at `working(N, next seq)`
    /// with NO successor row, so the relationship is gone at HEAD.
    #[tokio::test]
    async fn edge_close_removes_open_window() {
        let (store, a) = fresh().await;
        // Seed committed head band 2 so the working(2,x) edge open is session-band
        // legal; the test still discriminates that an EdgeClose retires
        // the OPEN working window at working(2,2) with no successor row.
        seed_committed_head(&store, &a, 2).await;
        let working = Snapshot::working(2, 1).unwrap();
        let e = dep_edge(&a, "f", "t", working.value());
        store
            .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                edge: e.clone(),
            })])
            .await
            .expect("edge open");

        let reports = store
            .advance_working_set(vec![edge_close_op(&a, "f", "t", working, edge_hash(&e))])
            .await
            .expect("edge close commits");
        assert_eq!(reports.len(), 1);
        assert!(
            reports[0].closed && !reports[0].first_edit && reports[0].windows_closed == 1,
            "edge close: closed=true, first_edit=false, windows_closed=1"
        );
        assert_eq!(
            reports[0].new_snapshot,
            Snapshot::working(2, 2).unwrap(),
            "closed AT working(2,2)"
        );

        // The single row is now CLOSED at working(2,2); zero open rows.
        assert_eq!(
            edge_rows(&store, "f", "t").await,
            vec![(
                working.value(),
                Some(Snapshot::working(2, 2).unwrap().value())
            )],
            "the working edge row is closed, no successor"
        );
    }

    /// EDGE OPEN over an identity that ALREADY has an open row is the typed
    /// `AlreadyOpen` reject with ZERO writes (anti-clobber gate).
    #[tokio::test]
    async fn edge_open_conflict_when_open_row_exists() {
        let (store, a) = fresh().await;
        // Seed a COMMITTED open edge row via apply.
        let committed = Snapshot::committed(2).unwrap().value();
        store
            .apply(ChangeSet {
                scope: Scope::Artifact(a.clone()),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![dep_edge(&a, "f", "t", committed)],
            })
            .await
            .expect("seed committed edge");

        let err = store
            .advance_working_set(vec![edge_open_op(
                &a,
                "f",
                "t",
                Snapshot::working(2, 1).unwrap(),
            )])
            .await
            .expect_err("open over an existing open row must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::AlreadyOpen)
        ));
        // Zero writes: still exactly the committed open row.
        assert_eq!(
            edge_rows(&store, "f", "t").await,
            vec![(committed, None)],
            "rejected open wrote nothing"
        );
    }

    /// EDGE CLOSE of an identity with NO open row is the typed `NoOpenRow`
    /// reject with zero writes.
    #[tokio::test]
    async fn edge_close_absent_is_no_open_row() {
        let (store, a) = fresh().await;
        let e = dep_edge(&a, "f", "t", Snapshot::working(2, 1).unwrap().value());
        let err = store
            .advance_working_set(vec![edge_close_op(
                &a,
                "f",
                "t",
                Snapshot::working(2, 1).unwrap(),
                edge_hash(&e),
            )])
            .await
            .expect_err("close of an absent edge must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::NoOpenRow)
        ));
        assert!(
            edge_rows(&store, "f", "t").await.is_empty(),
            "no rows created"
        );
    }

    /// EDGE CLOSE with a drifted content hash is the typed `ContentHash` reject
    /// with zero writes (the locator-less drift guard).
    #[tokio::test]
    async fn edge_close_hash_mismatch_is_content_hash_conflict() {
        let (store, a) = fresh().await;
        // Committed head band 2 ⇒ working(2,1) edge open is session-band legal;
        // the test still discriminates the ContentHash drift reject.
        seed_committed_head(&store, &a, 2).await;
        let working = Snapshot::working(2, 1).unwrap();
        store
            .advance_working_set(vec![edge_open_op(&a, "f", "t", working)])
            .await
            .expect("edge open");

        let err = store
            .advance_working_set(vec![edge_close_op(
                &a,
                "f",
                "t",
                working,
                HashHex::parse("0000000000000000").unwrap(),
            )])
            .await
            .expect_err("a content-hash drift must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::ContentHash { .. })
        ));
        // Zero writes: the open working row is byte-intact.
        assert_eq!(
            edge_rows(&store, "f", "t").await,
            vec![(working.value(), None)],
            "rejected close wrote nothing"
        );
    }

    /// EDGE CLOSE with a stale expected snapshot is the typed `StaleSeq` reject.
    #[tokio::test]
    async fn edge_close_stale_seq_is_typed_reject() {
        let (store, a) = fresh().await;
        // Committed head band 2 ⇒ the working(2,2) edge open is session-band legal;
        // the test still discriminates the StaleSeq reject.
        seed_committed_head(&store, &a, 2).await;
        // Open at working(2,2) so an expectation of (2,1) is stale.
        let open_at = Snapshot::working(2, 2).unwrap();
        let e = dep_edge(&a, "f", "t", open_at.value());
        store
            .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                edge: e.clone(),
            })])
            .await
            .expect("edge open");

        let err = store
            .advance_working_set(vec![edge_close_op(
                &a,
                "f",
                "t",
                Snapshot::working(2, 1).unwrap(),
                edge_hash(&e),
            )])
            .await
            .expect_err("a stale seq must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::StaleSeq { expected, actual }
                    if expected == Snapshot::working(2, 1).unwrap().value()
                        && actual == open_at.value())
        ));
    }

    /// A fold naming the same EDGE identity twice is a typed `DuplicateEdge`
    /// reject with zero writes (keyed independently of node identities).
    #[tokio::test]
    async fn edge_duplicate_in_fold_is_typed_reject() {
        let (store, a) = fresh().await;
        let err = store
            .advance_working_set(vec![
                edge_open_op(&a, "f", "t", Snapshot::working(2, 1).unwrap()),
                edge_open_op(&a, "f", "t", Snapshot::working(2, 1).unwrap()),
            ])
            .await
            .expect_err("a duplicate edge identity must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::DuplicateEdge)
        ));
        assert!(
            edge_rows(&store, "f", "t").await.is_empty(),
            "duplicate reject wrote nothing"
        );
    }

    /// A MIXED node + edge fold commits atomically: a node first-edit advance and
    /// an edge open land together in ONE transaction, reports input-aligned.
    #[tokio::test]
    async fn mixed_node_and_edge_fold_commits_atomically() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        // Seed a committed node "n" (first-edit target) and endpoint "t".
        for seg in ["n", "t"] {
            store
                .apply(changeset(
                    &a,
                    located_node(&a, seg, committed, seg, REGION_A),
                ))
                .await
                .expect("seed committed node");
        }

        let reports = store
            .advance_working_set(vec![
                adv_op(&a, "n", Snapshot::committed(2).unwrap(), REGION_A),
                edge_open_op(&a, "n", "t", Snapshot::working(2, 1).unwrap()),
            ])
            .await
            .expect("mixed fold commits");
        assert_eq!(reports.len(), 2, "one report per op, input-aligned");
        assert!(reports[0].first_edit, "node c: committed ⇒ first edit");
        assert!(
            !reports[1].closed && !reports[1].first_edit && reports[1].windows_closed == 0,
            "edge open leg"
        );
        assert_eq!(
            edge_rows(&store, "n", "t").await,
            vec![(Snapshot::working(2, 1).unwrap().value(), None)],
            "the edge opened in the same fold"
        );
    }

    // ---- F-D3s-1a-2: working-band-only + forward + framing fixes ----

    /// Ruling 1 (node Open leg, probe P2 shape): a node OPEN at a COMMITTED
    /// snapshot is a typed `NonWorkingOpenSnapshot` reject with zero writes — an
    /// open mints WORKING-band content only, never committed content through the
    /// working-band leg (which would bypass `apply`'s committed-write guards).
    #[tokio::test]
    async fn node_open_at_committed_snapshot_is_non_working_reject() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(3).unwrap();
        let err = store
            .advance_working_set(vec![open_op(&a, "n", committed, REGION_A)])
            .await
            .expect_err("a committed open snapshot must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                conflict: WorkingAdvanceConflict::NonWorkingOpenSnapshot { snapshot },
                ..
            } if snapshot == committed.value()
        ));
        let (total, ..) =
            row_counts(&store, NodeIdBuilder::new(&a).segment("n").build().as_str()).await;
        assert_eq!(total, 0, "rejected open wrote nothing");
    }

    /// Ruling 1 (node Open leg): a NEGATIVE open snapshot is rejected with ZERO
    /// writes. The reject now fires at ITEM-LEVEL — `Node::validate`'s window
    /// guard (`SnapshotWindow::validate`) rejects a negative `snapshot_start`
    /// BEFORE the working-band backend gate runs (validate-all-before-any-write,
    /// item validation precedes backend gates by design). The semantic ("a
    /// negative snapshot is not a mintable working band, zero writes") is
    /// preserved; the reachable backend `NonWorkingOpenSnapshot` gate is still
    /// locked by `node_open_at_committed_snapshot_is_non_working_reject` (a
    /// positive, item-valid, non-working snapshot).
    #[tokio::test]
    async fn node_open_at_negative_snapshot_is_non_working_reject() {
        let (store, a) = fresh().await;
        let neg = Snapshot::new(-5);
        let err = store
            .advance_working_set(vec![open_op(&a, "n", neg, REGION_A)])
            .await
            .expect_err("a negative open snapshot must reject");
        assert!(
            matches!(
                err,
                SqliteError::Validation(ChangeSetError::Node(
                    hylla_model::NodeError::InvalidWindow(
                        hylla_model::ModelError::NegativeSnapshot { value: -5 }
                    )
                ))
            ),
            "negative open snapshot rejects at item-level window validation, got {err:?}"
        );
    }

    /// Ruling 3 (node Open leg): an open carrying a CLOSED window
    /// (`snapshot_end: Some`) is a typed `ClosedOpenWindow` reject — never a
    /// silent coercion of the caller's end to an open HEAD row.
    #[tokio::test]
    async fn node_open_with_closed_window_is_rejected() {
        let (store, a) = fresh().await;
        let mut node = located_node(
            &a,
            "n",
            Snapshot::working(2, 1).unwrap().value(),
            "new",
            REGION_A,
        );
        node.version.snapshot_end = Some(Snapshot::working(2, 2).unwrap());
        let err = store
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen { node })])
            .await
            .expect_err("a closed-window open must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                conflict: WorkingAdvanceConflict::ClosedOpenWindow,
                ..
            }
        ));
    }

    /// Ruling 2 (node Open leg, probe S1 shape): open working(2,5) → close (2,6)
    /// → re-open working(2,4). The backward re-open lands AT/BEHIND the closed
    /// history's max boundary, so it is a typed `BackwardOpen` reject — never the
    /// TWO-rows-at-one-`as_of` overlap S1 produced.
    #[tokio::test]
    async fn node_backward_reopen_after_close_is_rejected() {
        let (store, a) = fresh().await;
        // Committed head band 2 ⇒ the working(2,x) opens are session-band legal;
        // the test still discriminates the BackwardOpen forward-guard
        // reject (a re-open at/behind the closed history boundary).
        seed_committed_head(&store, &a, 2).await;
        let id = NodeIdBuilder::new(&a).segment("n").build();
        // Open at working(2,5), then close it (→ closed at working(2,6)).
        store
            .advance_working_set(vec![open_op(
                &a,
                "n",
                Snapshot::working(2, 5).unwrap(),
                REGION_A,
            )])
            .await
            .expect("open working(2,5)");
        store
            .advance_working_set(vec![close_op(
                &a,
                "n",
                Snapshot::working(2, 5).unwrap(),
                REGION_A,
            )])
            .await
            .expect("close at working(2,6)");
        // Re-open BEHIND the closed boundary.
        let err = store
            .advance_working_set(vec![open_op(
                &a,
                "n",
                Snapshot::working(2, 4).unwrap(),
                REGION_A,
            )])
            .await
            .expect_err("a backward re-open must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                conflict: WorkingAdvanceConflict::BackwardOpen { attempted, latest },
                ..
            } if attempted == Snapshot::working(2, 4).unwrap().value()
                && latest == Snapshot::working(2, 6).unwrap().value()
        ));
        // Only the original closed row exists — the backward re-open wrote nothing.
        let (total, open, _) = row_counts(&store, id.as_str()).await;
        assert_eq!((total, open), (1, 0), "backward re-open wrote nothing");
    }

    /// Ruling 1 (edge EdgeOpen leg, probe P2 exact shape): an edge OPEN at a
    /// COMMITTED snapshot is a typed `NonWorkingOpenSnapshot` reject, zero writes
    /// — the executed `committed(3)` edge-mint-through-advance bypass, now dead.
    #[tokio::test]
    async fn edge_open_at_committed_snapshot_is_non_working_reject() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(3).unwrap();
        let err = store
            .advance_working_set(vec![edge_open_op(&a, "f", "t", committed)])
            .await
            .expect_err("a committed edge open must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::NonWorkingOpenSnapshot { snapshot } if snapshot == committed.value())
        ));
        assert!(
            edge_rows(&store, "f", "t").await.is_empty(),
            "rejected edge open wrote nothing"
        );
    }

    /// Ruling 3 (edge EdgeOpen leg): a CLOSED-window edge open is a typed
    /// `ClosedOpenWindow` reject.
    #[tokio::test]
    async fn edge_open_with_closed_window_is_rejected() {
        let (store, a) = fresh().await;
        let mut edge = dep_edge(&a, "f", "t", Snapshot::working(2, 1).unwrap().value());
        edge.version.snapshot_end = Some(Snapshot::working(2, 2).unwrap());
        let err = store
            .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge })])
            .await
            .expect_err("a closed-window edge open must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::ClosedOpenWindow)
        ));
    }

    /// Ruling 2 (edge EdgeOpen leg, probe S1): backward edge re-open after a
    /// close is a typed `BackwardOpen` reject.
    #[tokio::test]
    async fn edge_backward_reopen_after_close_is_rejected() {
        let (store, a) = fresh().await;
        // Committed head band 2 ⇒ the working(2,x) edge opens are session-band
        // legal; the test still discriminates the edge BackwardOpen.
        seed_committed_head(&store, &a, 2).await;
        store
            .advance_working_set(vec![edge_open_op(
                &a,
                "f",
                "t",
                Snapshot::working(2, 5).unwrap(),
            )])
            .await
            .expect("open edge working(2,5)");
        store
            .advance_working_set(vec![edge_close_op(
                &a,
                "f",
                "t",
                Snapshot::working(2, 5).unwrap(),
                edge_hash(&dep_edge(
                    &a,
                    "f",
                    "t",
                    Snapshot::working(2, 5).unwrap().value(),
                )),
            )])
            .await
            .expect("close edge at working(2,6)");
        let err = store
            .advance_working_set(vec![edge_open_op(
                &a,
                "f",
                "t",
                Snapshot::working(2, 4).unwrap(),
            )])
            .await
            .expect_err("a backward edge re-open must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::BackwardOpen { attempted, latest }
                    if attempted == Snapshot::working(2, 4).unwrap().value()
                        && latest == Snapshot::working(2, 6).unwrap().value())
        ));
    }

    /// Ruling 1 (edge EdgeClose leg, probe P1): closing a COMMITTED open edge row
    /// is a typed `CommittedClose` reject with zero writes — committed closes are
    /// `apply`/`promote`'s job (D3s-1a edges are mint-only). The committed edge
    /// (seeded via the real `apply` path) is left untouched.
    #[tokio::test]
    async fn edge_close_of_committed_row_is_rejected() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap();
        let edge = dep_edge(&a, "f", "t", committed.value());
        store
            .apply(ChangeSet {
                scope: Scope::Artifact(a.clone()),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![edge.clone()],
            })
            .await
            .expect("seed committed edge via apply");
        let err = store
            .advance_working_set(vec![edge_close_op(
                &a,
                "f",
                "t",
                committed,
                edge_hash(&edge),
            )])
            .await
            .expect_err("closing a committed edge row must reject");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::CommittedClose { snapshot } if snapshot == committed.value())
        ));
        assert_eq!(
            edge_rows(&store, "f", "t").await,
            vec![(committed.value(), None)],
            "the committed edge row is untouched (zero writes)"
        );
    }

    /// Ruling 3 (edge EdgeClose identity): `relation_kind: Some("")` ALIASES the
    /// empty-string `None` storage sentinel, so it is a typed `Validation` reject
    /// BEFORE any write — a `''`-carrying close can never false-match a `None`
    /// open row's identity.
    #[tokio::test]
    async fn edge_close_with_empty_relation_kind_is_typed_reject() {
        let (store, a) = fresh().await;
        let op = WorkingSetOp::EdgeClose(WorkingEdgeClose {
            scope: Scope::Artifact(a.clone()),
            from: NodeIdBuilder::new(&a).segment("f").build(),
            to: NodeIdBuilder::new(&a).segment("t").build(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(String::new()),
            expected_snapshot: Snapshot::working(2, 1).unwrap(),
            expected_content_hash: HashHex::parse(REGION_A).unwrap(),
        });
        let err = store
            .advance_working_set(vec![op])
            .await
            .expect_err("Some(\"\") relation_kind must reject");
        assert!(matches!(err, SqliteError::Validation(_)));
    }

    /// Ruling 3 (edge confidence -0.0): an edge opened with `-0.0` confidence is
    /// stored as `+0.0` (SQLite REAL canonicalization), yet a close carrying the
    /// `-0.0`-derived anchor still matches — no phantom `ContentHash` drift,
    /// because both the store and the fingerprint canonicalize the signed zero.
    #[tokio::test]
    async fn edge_negative_zero_confidence_closes_without_content_drift() {
        let (store, a) = fresh().await;
        // Committed head band 2 ⇒ working(2,1) edge open is session-band legal;
        // the test still discriminates the -0.0/+0.0 no-phantom-drift.
        seed_committed_head(&store, &a, 2).await;
        let working = Snapshot::working(2, 1).unwrap();
        let mut edge = dep_edge(&a, "f", "t", working.value());
        edge.confidence = -0.0;
        let anchor = edge_content_fingerprint(
            edge.edge_family,
            edge.relation_kind.as_deref(),
            &edge.algo_provenance,
            edge.confidence,
            edge.confidence_tier,
        );
        store
            .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen { edge })])
            .await
            .expect("open edge with -0.0 confidence");
        let closed = store
            .advance_working_set(vec![edge_close_op(&a, "f", "t", working, anchor)])
            .await
            .expect("close must not read a phantom content drift");
        assert!(closed[0].closed, "the -0.0 edge closed cleanly");
    }

    /// Ruling 3 (mixed fold, failing edge leg): a VALID node advance folded with
    /// a failing EdgeClose (absent edge ⇒ `NoOpenRow`) rejects the WHOLE fold —
    /// the node leg writes NOTHING (validate-all-before-any-write, both legs).
    #[tokio::test]
    async fn mixed_fold_failing_edge_leaves_node_leg_zero_write() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(2).unwrap().value();
        store
            .seed_raw(changeset(
                &a,
                located_node(&a, "n", committed, "committed", REGION_A),
            ))
            .await
            .expect("seed committed node");
        let err = store
            .advance_working_set(vec![
                adv_op(&a, "n", Snapshot::committed(2).unwrap(), REGION_A),
                edge_close_op(
                    &a,
                    "f",
                    "t",
                    Snapshot::working(2, 1).unwrap(),
                    HashHex::parse(REGION_A).unwrap(),
                ),
            ])
            .await
            .expect_err("a failing edge leg rejects the whole fold");
        assert!(matches!(
            err,
            SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(*conflict, WorkingEdgeConflict::NoOpenRow)
        ));
        let (total, open, working) =
            row_counts(&store, NodeIdBuilder::new(&a).segment("n").build().as_str()).await;
        assert_eq!(
            (total, open, working),
            (1, 1, 0),
            "node advance rolled back: only the untouched committed row remains"
        );
    }

    /// Ruling 3 (mixed fold, failing node leg): a VALID edge open folded with a
    /// stale-seq node advance rejects the WHOLE fold — the edge leg writes
    /// NOTHING.
    #[tokio::test]
    async fn mixed_fold_failing_node_leaves_edge_leg_zero_write() {
        let (store, a) = fresh().await;
        // Committed head band 2 ⇒ the VALID edge open at working(2,1) is
        // session-band legal, so the discriminated fault stays the NODE
        // leg's StaleSeq — the whole-fold zero-write is what this test locks.
        seed_committed_head(&store, &a, 2).await;
        let seed = Snapshot::working(2, 2).unwrap().value();
        store
            .seed_raw(changeset(&a, located_node(&a, "n", seed, "seed", REGION_A)))
            .await
            .expect("seed working node at seq 2");
        let err = store
            .advance_working_set(vec![
                edge_open_op(&a, "f", "t", Snapshot::working(2, 1).unwrap()),
                // Expects seq 1 but the open row carries seq 2 ⇒ StaleSeq.
                adv_op(&a, "n", Snapshot::working(2, 1).unwrap(), REGION_A),
            ])
            .await
            .expect_err("a failing node leg rejects the whole fold");
        assert!(matches!(
            err,
            SqliteError::WorkingAdvance {
                conflict: WorkingAdvanceConflict::StaleSeq { .. },
                ..
            }
        ));
        assert!(
            edge_rows(&store, "f", "t").await.is_empty(),
            "edge open rolled back: no edge row written"
        );
    }

    /// Ruling 3 (reuse-seq mapping): the PK/unique-violation predicate maps ONLY
    /// the SQLite extended constraint codes (1555 primary-key / 2067 unique) to a
    /// typed `SeqReused`, leaving every other backend error opaque. The forward
    /// guard makes a real collision unreachable through the public fold (a
    /// re-open behind closed history is `BackwardOpen` FIRST), so this locks the
    /// mapping logic the raced-path fallback relies on.
    #[test]
    fn pk_unique_violation_predicate_matches_only_constraint_codes() {
        let failure = |code: i32| {
            SqliteError::from(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(code),
                None,
            ))
        };
        assert!(is_pk_unique_violation(&failure(1555)));
        assert!(is_pk_unique_violation(&failure(2067)));
        assert!(!is_pk_unique_violation(&failure(5)));
        assert!(!is_pk_unique_violation(
            &SqliteError::WorkingAdvanceEmptySet
        ));
    }

    // ---- single-source band-0 predicate ----

    /// A locator-less node with `doc.Paper` kind/content, opened at `snapshot` —
    /// the metadata-node shape that takes the content-hash CAS.
    fn unlocated_node(a: &ArtifactRef, segment: &str, snapshot: i64, name: &str) -> Node {
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(a).segment(segment).build(),
                scope: Scope::Artifact(a.clone()),
                kind: "doc.Paper".into(),
                name: name.into(),
                locator: None,
                content: Some(name.to_string()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(snapshot)),
            enrichment: None,
            position: None,
        }
    }

    /// B0-MINT (node): a `Snapshot::new(7)`-shaped band-0 value (`1..SCALE-1`) is
    /// legacy COMMITTED content, NEVER a working band — the shared
    /// `is_gdd_working_band` single-source rejects a node open there
    /// (`NonWorkingOpenSnapshot`), killing the `Snapshot::working(0,seq)` mint hole.
    #[tokio::test]
    async fn b0_mint_node_open_at_band0_rejects_non_working() {
        let (store, a) = fresh().await;
        let err = store
            .advance_working_set(vec![open_op(&a, "n", Snapshot::new(7), REGION_A)])
            .await
            .expect_err("band-0 node open must reject");
        assert!(
            matches!(
                err,
                SqliteError::WorkingAdvance {
                    conflict: WorkingAdvanceConflict::NonWorkingOpenSnapshot { snapshot: 7 },
                    ..
                }
            ),
            "band-0 node open rejects NonWorkingOpenSnapshot(7), got {err:?}"
        );
    }

    /// B0-MINT (edge): the same band-0 reject on the edge open leg
    /// (`NonWorkingOpenSnapshot`) — the single-source predicate governs both.
    #[tokio::test]
    async fn b0_mint_edge_open_at_band0_rejects_non_working() {
        let (store, a) = fresh().await;
        let err = store
            .advance_working_set(vec![edge_open_op(&a, "f", "t", Snapshot::new(7))])
            .await
            .expect_err("band-0 edge open must reject");
        assert!(
            matches!(&err, SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(**conflict, WorkingEdgeConflict::NonWorkingOpenSnapshot { snapshot: 7 })),
            "band-0 edge open rejects NonWorkingOpenSnapshot(7), got {err:?}"
        );
    }

    /// B0-CLOSE: an edge whose open row lands at a band-0 `snapshot_start` (7) is
    /// COMMITTED content under the single-source predicate, so an `EdgeClose`
    /// targeting it is a mint-only `CommittedClose` reject — a band-0 open row can
    /// never be closed through the working-band leg (`apply`/`promote`'s job).
    #[tokio::test]
    async fn b0_close_edge_at_band0_is_committed_close_reject() {
        let (store, a) = fresh().await;
        // Seed a committed band-0 edge (snapshot_start 7): `apply` accepts it — 7 is
        // NOT a working band under `is_gdd_working_band`, so `reject_working_band`
        // passes it as legacy committed content.
        let edge = dep_edge(&a, "f", "t", 7);
        let cs = ChangeSet {
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![edge.clone()],
        };
        store.apply(cs).await.expect("seed band-0 committed edge");

        let err = store
            .advance_working_set(vec![edge_close_op(
                &a,
                "f",
                "t",
                Snapshot::new(7),
                edge_hash(&edge),
            )])
            .await
            .expect_err("band-0 edge close must reject");
        assert!(
            matches!(&err, SqliteError::WorkingEdgeAdvance { conflict, .. }
                if matches!(**conflict, WorkingEdgeConflict::CommittedClose { snapshot: 7 })),
            "band-0 edge close rejects CommittedClose(7), got {err:?}"
        );
        // Zero writes: the open band-0 row is untouched (still open at 7).
        assert_eq!(
            edge_rows(&store, "f", "t").await,
            vec![(7, None)],
            "band-0 edge row untouched by the rejected close"
        );
    }

    // ---- validation precedes dedup ----

    /// A `Contains` `EdgeClose` leg carrying `relation_kind`, keyed on the
    /// physical `relation_kind.unwrap_or("")` dedup column.
    fn contains_close_op(a: &ArtifactRef, rel: Option<&str>) -> WorkingSetOp {
        WorkingSetOp::EdgeClose(WorkingEdgeClose {
            scope: Scope::Artifact(a.clone()),
            from: NodeIdBuilder::new(a).segment("f").build(),
            to: NodeIdBuilder::new(a).segment("t").build(),
            edge_family: EdgeFamily::Contains,
            relation_kind: rel.map(str::to_string),
            expected_snapshot: Snapshot::working(1, 1).unwrap(),
            expected_content_hash: HashHex::parse(REGION_A).unwrap(),
        })
    }

    /// A `Contains/None` + `Contains/Some("")` fold collides on the
    /// `relation_kind.unwrap_or("")` dedup key, but `Some("")` on a family that
    /// carries no relation is a VALIDATION fault (`RelationKindForbidden`). With
    /// validation running BEFORE dedup, the fold yields `Validation`, NOT the
    /// mis-attributed `DuplicateEdge` the old order produced (reverting to dedup-
    /// first must fail this).
    #[tokio::test]
    async fn contains_none_and_empty_string_fold_yields_validation_not_duplicate() {
        let (store, a) = fresh().await;
        let err = store
            .advance_working_set(vec![
                contains_close_op(&a, None),
                contains_close_op(&a, Some("")),
            ])
            .await
            .expect_err("empty-string relation on Contains must reject");
        assert!(
            matches!(err, SqliteError::Validation(_)),
            "empty-string relation on a Contains fold is a Validation fault, never DuplicateEdge, got {err:?}"
        );
    }

    // ---- locator-less node content-hash CAS ----

    /// A locator-less committed node advances via a `content_fingerprint` CAS:
    /// the open row has no `region_hash`, so the advance gates on the
    /// content hash instead — first-edit close+insert succeeds when the caller's
    /// `expected_region_hash` carries the open row's content fingerprint.
    #[tokio::test]
    async fn locator_less_node_advances_via_content_hash_cas() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(1).unwrap();
        let seed = unlocated_node(&a, "paper", committed.value(), "paper-v1");
        store
            .apply(changeset(&a, seed.clone()))
            .await
            .expect("seed committed locator-less node");

        let req = WorkingAdvance {
            node: unlocated_node(&a, "paper", 0, "paper-v2"),
            expected_snapshot: committed,
            // The content anchor doubles as the "region hash" field for a
            // locator-less node: the open row's content fingerprint.
            expected_region_hash: seed.core.content_fingerprint(),
        };
        let report = store
            .advance_working(req)
            .await
            .expect("locator-less advance succeeds via content-hash CAS");
        assert!(
            report.first_edit && report.new_snapshot == Snapshot::working(1, 1).unwrap(),
            "first edit close+insert at working(1,1), got {report:?}"
        );
        let id = NodeIdBuilder::new(&a).segment("paper").build();
        assert_eq!(
            row_counts(&store, id.as_str()).await,
            (2, 1, 1),
            "one closed committed row + one open working row"
        );
    }

    /// The locator-less advance's content-hash CAS DRIFTS: a wrong
    /// `expected_region_hash` (a different node's content fingerprint) is a typed
    /// `ContentHash` reject with zero writes — the locator-less analog of the
    /// located `RegionHash` drift, replacing the retired `NoLocator` hard-reject.
    #[tokio::test]
    async fn locator_less_node_advance_content_hash_drift_rejects() {
        let (store, a) = fresh().await;
        let committed = Snapshot::committed(1).unwrap();
        let seed = unlocated_node(&a, "paper", committed.value(), "paper-v1");
        store
            .apply(changeset(&a, seed))
            .await
            .expect("seed committed locator-less node");

        let wrong = unlocated_node(&a, "paper", committed.value(), "not-the-open-content")
            .core
            .content_fingerprint();
        let req = WorkingAdvance {
            node: unlocated_node(&a, "paper", 0, "paper-v2"),
            expected_snapshot: committed,
            expected_region_hash: wrong,
        };
        let err = store
            .advance_working(req)
            .await
            .expect_err("content-hash drift must reject");
        assert!(
            matches!(
                err,
                SqliteError::WorkingAdvance {
                    conflict: WorkingAdvanceConflict::ContentHash { .. },
                    ..
                }
            ),
            "locator-less drift rejects ContentHash, got {err:?}"
        );
        let id = NodeIdBuilder::new(&a).segment("paper").build();
        assert_eq!(
            row_counts(&store, id.as_str()).await,
            (1, 1, 0),
            "zero writes: only the committed seed row remains open"
        );
    }

    // ---- session-band authority on Open / EdgeOpen ----

    /// P3 (node, RETIRED band): with committed head band 2, a node OPEN at
    /// `working(1,1)` (a real working band, but the RETIRED band 1) is a typed
    /// `SessionBandMismatch` reject with ZERO writes — the executed post-promote
    /// re-mint shape (a second session opening the retired band, an edit reconcile
    /// would then silently delete). Discriminates the mint-band authority: the
    /// value IS a working band (so NOT `NonWorkingOpenSnapshot`), just the WRONG
    /// one. Pre-fix (caller-trusted mint band) this open silently landed band 1.
    #[tokio::test]
    async fn node_open_at_retired_band_is_session_band_mismatch() {
        let (store, a) = fresh().await;
        seed_committed_head(&store, &a, 2).await; // in-txn head band 2
        let err = store
            .advance_working_set(vec![open_op(
                &a,
                "n",
                Snapshot::working(1, 1).unwrap(),
                REGION_A,
            )])
            .await
            .expect_err("a retired-band open must reject");
        assert!(
            matches!(
                err,
                SqliteError::WorkingAdvance {
                    conflict: WorkingAdvanceConflict::SessionBandMismatch {
                        expected_band: 2,
                        got_band: 1,
                    },
                    ..
                }
            ),
            "retired-band open rejects SessionBandMismatch{{expected 2, got 1}}, got {err:?}"
        );
        let (total, ..) =
            row_counts(&store, NodeIdBuilder::new(&a).segment("n").build().as_str()).await;
        assert_eq!(total, 0, "rejected retired-band open wrote nothing");
    }

    /// P7 (node, FUTURE/leapfrog band): with committed head band 1, a node OPEN at
    /// `working(100,1)` (a real working band, far AHEAD of head) is a typed
    /// `SessionBandMismatch` reject with ZERO writes — the executed leapfrog shape
    /// (an open that would commit into a band with no committed lineage). Pre-fix
    /// this leapfrog committed into `committed(101)`.
    #[tokio::test]
    async fn node_open_at_future_band_is_session_band_mismatch() {
        let (store, a) = fresh().await;
        seed_committed_head(&store, &a, 1).await; // in-txn head band 1
        let err = store
            .advance_working_set(vec![open_op(
                &a,
                "n",
                Snapshot::working(100, 1).unwrap(),
                REGION_A,
            )])
            .await
            .expect_err("a future-band open must reject");
        assert!(
            matches!(
                err,
                SqliteError::WorkingAdvance {
                    conflict: WorkingAdvanceConflict::SessionBandMismatch {
                        expected_band: 1,
                        got_band: 100,
                    },
                    ..
                }
            ),
            "future-band open rejects SessionBandMismatch{{expected 1, got 100}}, got {err:?}"
        );
        let (total, ..) =
            row_counts(&store, NodeIdBuilder::new(&a).segment("n").build().as_str()).await;
        assert_eq!(total, 0, "rejected future-band open wrote nothing");
    }

    /// P3 (edge, RETIRED band): the edge counterpart — committed head band 2, an
    /// `EdgeOpen` at `working(1,1)` is a typed `SessionBandMismatch` zero-write
    /// reject. The seeded committed anchor node establishes head 2 WITHOUT a
    /// committed edge, so the edge identity is genuinely fresh (no `AlreadyOpen`).
    #[tokio::test]
    async fn edge_open_at_retired_band_is_session_band_mismatch() {
        let (store, a) = fresh().await;
        seed_committed_head(&store, &a, 2).await; // in-txn head band 2
        let err = store
            .advance_working_set(vec![edge_open_op(
                &a,
                "f",
                "t",
                Snapshot::working(1, 1).unwrap(),
            )])
            .await
            .expect_err("a retired-band edge open must reject");
        assert!(
            matches!(&err, SqliteError::WorkingEdgeAdvance { conflict, .. }
            if matches!(**conflict, WorkingEdgeConflict::SessionBandMismatch {
                expected_band: 2,
                got_band: 1,
            })),
            "retired-band edge open rejects SessionBandMismatch{{2,1}}, got {err:?}"
        );
        assert!(
            edge_rows(&store, "f", "t").await.is_empty(),
            "rejected retired-band edge open wrote nothing"
        );
    }

    /// P7 (edge, FUTURE/leapfrog band): committed head band 1, an `EdgeOpen` at
    /// `working(100,1)` is a typed `SessionBandMismatch` zero-write reject.
    #[tokio::test]
    async fn edge_open_at_future_band_is_session_band_mismatch() {
        let (store, a) = fresh().await;
        seed_committed_head(&store, &a, 1).await; // in-txn head band 1
        let err = store
            .advance_working_set(vec![edge_open_op(
                &a,
                "f",
                "t",
                Snapshot::working(100, 1).unwrap(),
            )])
            .await
            .expect_err("a future-band edge open must reject");
        assert!(
            matches!(&err, SqliteError::WorkingEdgeAdvance { conflict, .. }
            if matches!(**conflict, WorkingEdgeConflict::SessionBandMismatch {
                expected_band: 1,
                got_band: 100,
            })),
            "future-band edge open rejects SessionBandMismatch{{1,100}}, got {err:?}"
        );
        assert!(
            edge_rows(&store, "f", "t").await.is_empty(),
            "rejected future-band edge open wrote nothing"
        );
    }

    /// `working_band_state` (the crash-recovery first-write gate's read): a
    /// committed-only artifact reports `None`; a live band reports its index, the
    /// folded max working seq, and the working START-row count — never mistaking a
    /// committed row for GDD residue.
    #[tokio::test]
    async fn working_band_state_reports_live_band_and_ignores_committed_rows() {
        let (store, a) = fresh().await;

        // A committed row alone is NOT a working band.
        store
            .seed_raw(changeset(
                &a,
                located_node(
                    &a,
                    "c",
                    Snapshot::committed(2).unwrap().value(),
                    "c",
                    REGION_A,
                ),
            ))
            .await
            .expect("seed committed row");
        assert!(
            store.working_band_state(&a).await.unwrap().is_none(),
            "committed-only artifact has no working band"
        );

        // Two OPEN working rows in band 2 at seq 1 and seq 4.
        store
            .seed_raw(changeset(
                &a,
                located_node(
                    &a,
                    "w1",
                    Snapshot::working(2, 1).unwrap().value(),
                    "w1",
                    REGION_A,
                ),
            ))
            .await
            .expect("seed working row 1");
        store
            .seed_raw(changeset(
                &a,
                located_node(
                    &a,
                    "w2",
                    Snapshot::working(2, 4).unwrap().value(),
                    "w2",
                    REGION_A,
                ),
            ))
            .await
            .expect("seed working row 2");

        let st = store
            .working_band_state(&a)
            .await
            .unwrap()
            .expect("a live working band");
        assert_eq!(st.band, 2, "reports the working band index");
        assert_eq!(st.max_seq, 4, "folds the highest consumed working seq");
        assert_eq!(st.row_count, 2, "counts both working start rows");
    }

    /// A DELETE-only / EDGE-REMOVE-only crashed session leaves NO working start
    /// row — only a committed row closed at a WORKING end-stamp with no successor.
    /// Counting working starts alone would report `row_count == 0` and adopt the
    /// band as FRESH, silently continuing a dead session. `working_band_state`
    /// must FLAG it (both endpoints of both tables participate in the count).
    #[tokio::test]
    async fn working_band_state_flags_delete_only_and_edge_remove_only_crash() {
        let (store, a) = fresh().await;

        // DELETE-only node residue: committed(1) start closed at working(2,3),
        // no successor row — a mid-session delete that crashed before promotion.
        let mut del = located_node(
            &a,
            "d",
            Snapshot::committed(1).unwrap().value(),
            "d",
            REGION_A,
        );
        del.version.snapshot_end = Some(Snapshot::working(2, 3).unwrap());
        store
            .seed_raw(changeset(&a, del))
            .await
            .expect("seed delete-only residue");

        // EDGE-REMOVE-only residue: same shape on the edge stream, higher seq.
        let mut del_e = dep_edge(&a, "f", "t", Snapshot::committed(1).unwrap().value());
        del_e.version.snapshot_end = Some(Snapshot::working(2, 5).unwrap());
        store
            .seed_raw(ChangeSet {
                scope: Scope::Artifact(a.clone()),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges: vec![del_e],
            })
            .await
            .expect("seed edge-remove residue");

        let st = store
            .working_band_state(&a)
            .await
            .unwrap()
            .expect("delete/edge-remove-only crashed band must be flagged, not fresh");
        assert_eq!(st.band, 2, "band folds from the working end-stamp");
        assert_eq!(
            st.max_seq, 5,
            "max_seq folds the highest working close seq (edge seq 5)"
        );
        assert_eq!(
            st.row_count, 2,
            "counts the node close residue + the edge close residue"
        );
    }
}
