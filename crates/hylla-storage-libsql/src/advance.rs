//! `LibsqlStorage::advance_working` — the GDD working-band in-place advance
//! primitive (F5 substrate, DL-5 ruling).
//!
//! This is the write path a GDD edit session drives BETWEEN commits: it keeps
//! an in-progress edit from minting a new committed snapshot — or any history
//! row — per keystroke (the Go G3/G5 "one integer per edit" tar pit). Session
//! identity is INFERRED FROM THE OPEN ROW'S BAND, never a session handle:
//!
//! - open row COMMITTED (`version_start` on a band boundary, `is_working() ==
//!   false`) ⇒ the session's FIRST edit: the committed row is closed at
//!   `working(N,1)` and ONE new working row is inserted at `working(N,1)`,
//!   carrying the committed row's enrichment forward. This is the ONLY history
//!   row a session ever creates (DL-5(a)/(b)).
//! - open row WORKING ⇒ an IN-PLACE advance: the open row is `UPDATE`d to
//!   `working(N, seq+1)` with the new fields; NO new row, enrichment untouched
//!   (the band-wide "no per-edit history rows" invariant, DL-5(c)).
//!
//! The compare-and-set (BOTH working snapshot AND `region_hash`, read inside
//! one `IMMEDIATE` transaction so the check-then-write is race-free) mirrors
//! [`crate::apply::LibsqlStorage::apply_cas`]'s gate, but the mutation is an
//! in-place `UPDATE` of `version_start`, deliberately NOT the close+insert of
//! `apply` (which would create the history row this primitive exists to avoid).
//!
//! [`advance_working_set`](LibsqlStorage::advance_working_set) also folds in a
//! CLOSE op (DL-11 — a mid-session deletion): the target's single open row is
//! window-closed at `working(N, next seq)` with NO successor row, so the node
//! goes INVISIBLE at HEAD yet stays resolvable at a prior committed `as_of`
//! (its committed history is untouched — the delete lives in the working band
//! until `hylla_gdd_commit` re-stamps it). Close shares the exact same CAS
//! (expected snapshot + `region_hash`) as an advance; only the write leg
//! differs (a bare window-close, no insert/UPDATE-of-content). Advances and
//! closes mix freely in ONE all-or-nothing fold.
//!
//! [`advance_working_set`](LibsqlStorage::advance_working_set) also folds in an
//! OPEN op (DL-9 — a mid-session file CREATE / `move` DESTINATION): it INSERTs
//! the FIRST working row for an identity that has NO open row yet, at the
//! caller-derived `working(N, seq)`. It is the create/move-dest write path that
//! keeps a whole-file leg off `apply`'s committed-only guard (which typed-rejects
//! any working-band `version_start` once the artifact has committed history).
//! Unlike an advance/close it runs no prior-row CAS — its gate is open-row
//! ABSENCE (an existing open row is a LOUD [`WorkingAdvanceConflict::AlreadyOpen`]
//! reject). Opens, advances, and closes mix freely in ONE all-or-nothing fold
//! (a `move` is one Open for the destination + one Close per source row).

use std::collections::HashSet;

use hylla_model::{ChangeSetError, Locator, NodeId, Snapshot, SnapshotWindow, Validate};
use hylla_storage::{
    WorkingAdvance, WorkingAdvanceConflict, WorkingAdvanceReport, WorkingOpen, WorkingSetOp,
};
use libsql::{Transaction, TransactionBehavior};

use crate::{LibsqlError, LibsqlStorage, scope_columns};

/// Builds a [`LibsqlError::WorkingAdvance`] for `id`'s identity with the typed
/// `conflict` discriminant — the one place the CAS rejects are minted so the
/// `id` is never forgotten. Keyed on `NodeId` (not the whole op) so an advance
/// and a close mint an identically-shaped, node-named reject.
fn advance_conflict(id: &NodeId, conflict: WorkingAdvanceConflict) -> LibsqlError {
    LibsqlError::WorkingAdvance {
        id: id.clone(),
        conflict,
    }
}

/// Derives the NEW working snapshot (+`first_edit`) an op moves to — for an
/// advance the row's new `version_start`, for a close the `working(N, next
/// seq)` its window is closed AT. Seq exhaustion (`seq == SCALE-1`) fails LOUD
/// via `Snapshot::working`'s range guard, never a silent wrap into band N+1. A
/// committed expectation opens seq 1 (`first_edit`); a working expectation
/// bumps the seq by one in the same band. PURE: no DB access — but invoked
/// inside [`validate_and_plan`] under the fold's IMMEDIATE write lock, so its
/// reject (like every CAS reject) still lands BEFORE any [`execute_plan`] write
/// across the whole fold (validate-all-before-any-write).
fn derive_new_snapshot(expected: Snapshot) -> Result<(Snapshot, bool), LibsqlError> {
    if expected.is_working() {
        let seq = expected.value() % Snapshot::SCALE;
        Ok((Snapshot::working(expected.band(), seq + 1)?, false))
    } else {
        Ok((Snapshot::working(expected.band(), 1)?, true))
    }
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
    /// The open row's current `version_start` — the UPDATE/close CAS guard.
    open_start: i64,
    /// The committed row's enrichment blob, carried forward on a first edit
    /// (structural edit never mints or drops enrichment). `None`/ignored for
    /// an in-place advance, which leaves enrichment columns untouched.
    carried_enrichment: Option<String>,
    /// The prior row's `veracity` (f64, as stored), carried forward onto a
    /// first-edit successor / OPEN row so a durable external-fact weight is
    /// never NULLed by a structural edit. `None`/ignored for an in-place
    /// advance, which leaves the `veracity` column untouched.
    carried_veracity: Option<f64>,
}

/// CAS read leg for ONE op (advance OR close): reads its single open row under
/// `tx`'s write lock and checks BOTH the working snapshot AND the `region_hash`
/// (plus the exactly-one-open-row identity invariant), returning an
/// [`AdvancePlan`] on success or a typed [`LibsqlError::WorkingAdvance`] naming
/// the offending node on drift. Identical CAS for both ops — a close of a
/// committed row validates its committed state, a close of a working row
/// validates its seq, exactly as an advance does. Performs NO writes, so a
/// failure here (before any `execute_plan`) guarantees zero writes across the
/// fold.
async fn validate_and_plan(
    tx: &Transaction,
    op: &WorkingSetOp,
) -> Result<AdvancePlan, LibsqlError> {
    // OPEN (DL-9 create / move-dest): no prior-row CAS — assert open-row ABSENCE
    // and plan a fresh INSERT at the caller-derived working snapshot. Handled
    // first so the CAS read below never runs on an op with no row to anchor.
    if let WorkingSetOp::Open(o) = op {
        return validate_and_plan_open(tx, o).await;
    }

    let id = op.id();
    let (scope_kind, artifact_id, branch) = scope_columns(op.scope());
    let node_id = id.as_str();
    let expected = op.expected_snapshot();

    let (new_snapshot, first_edit) = derive_new_snapshot(expected)?;

    // CAS gate: read the single open row under the transaction's write lock so
    // the compare-then-write is race-free.
    let mut rows = tx
        .query(
            "SELECT version_start, locator_json, enrichment_json, veracity FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND version_end IS NULL",
            (scope_kind, artifact_id, branch, node_id),
        )
        .await?;

    let Some(row) = rows.next().await? else {
        return Err(advance_conflict(id, WorkingAdvanceConflict::NoOpenRow));
    };
    let open_start: i64 = row.get(0)?;
    let locator_json: Option<String> = row.get(1)?;
    let carried_enrichment: Option<String> = row.get(2)?;
    let carried_veracity: Option<f64> = row.get(3)?;

    // Exactly-one-open-row is the crate's identity invariant; a second open row
    // is corrupt lineage, surfaced loudly rather than advancing an arbitrary
    // one.
    if rows.next().await?.is_some() {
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

    let Some(json) = &locator_json else {
        return Err(advance_conflict(id, WorkingAdvanceConflict::NoLocator));
    };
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

    Ok(AdvancePlan {
        new_snapshot,
        first_edit,
        open_start,
        carried_enrichment,
        carried_veracity,
    })
}

/// CAS-less read leg for ONE [`WorkingSetOp::Open`] (DL-9 create / move-dest):
/// asserts the identity has NO open row under `tx`'s write lock — the
/// anti-clobber gate an open runs INSTEAD of a prior-row compare-and-set (there
/// is no prior row to anchor a snapshot/`region_hash` against). An existing open
/// row is a typed [`WorkingAdvanceConflict::AlreadyOpen`] reject naming the node;
/// otherwise it plans a fresh INSERT at the node's caller-derived
/// `version.version_start` (honored verbatim — see [`WorkingOpen`]), carrying the
/// node's OWN enrichment blob (a create's is normally `None`). Performs NO
/// writes, so a reject here (before any `execute_plan`) guarantees zero writes
/// across the fold.
async fn validate_and_plan_open(
    tx: &Transaction,
    o: &WorkingOpen,
) -> Result<AdvancePlan, LibsqlError> {
    let id = &o.node.core.id;
    let (scope_kind, artifact_id, branch) = scope_columns(&o.node.core.scope);

    // Anti-clobber gate: the identity must have NO open row (an open mints the
    // FIRST working row for a fresh/previously-closed identity). Read under the
    // transaction's write lock so the check-then-insert is race-free.
    let mut rows = tx
        .query(
            "SELECT 1 FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
               AND version_end IS NULL",
            (scope_kind, artifact_id, branch, id.as_str()),
        )
        .await?;
    if rows.next().await?.is_some() {
        return Err(advance_conflict(id, WorkingAdvanceConflict::AlreadyOpen));
    }

    Ok(AdvancePlan {
        new_snapshot: o.node.version.version_start,
        // An open closes no committed row and mints no history close — it is
        // neither a first-edit advance nor an in-place one.
        first_edit: false,
        // No prior open row to guard on; the write leg is a plain INSERT.
        open_start: 0,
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
    })
}

/// INSERTs one FRESH open working row for `node` at `new_snapshot`, projecting
/// its `enrichment_json` into the queryable `enrichment_status`/`review_due`/
/// `review_pass` columns via the SAME `json_extract` shape `apply` uses (so a
/// filter over those columns can never disagree with the blob) and writing the
/// caller-carried `veracity` verbatim. Shared by an
/// advance's first-edit close+insert and an OPEN's create/move-dest insert — the
/// two write legs that mint a brand-new working row. A plain INSERT (never an
/// upsert): the caller already proved the target `version_start` is free (a
/// first edit closed the committed row; an open asserted no open row and lands
/// strictly above closed history), so a PK collision here is a real invariant
/// break the backend surfaces LOUD rather than a silent `DO UPDATE` resurrection.
async fn insert_working_row(
    tx: &Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    node: &hylla_model::Node,
    plan: &AdvancePlan,
) -> Result<(), LibsqlError> {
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
    tx.execute(
        "INSERT INTO nodes
            (scope_kind, artifact_id, branch, node_id, kind, name, file_path,
             locator_json, version_start, version_end, enrichment_json,
             enrichment_status, review_due, review_pass, content, veracity)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10,
             json_extract(?10, '$.status'),
             json_extract(?10, '$.review_due'),
             json_extract(?10, '$.review_pass'),
             ?11, ?12)",
        (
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
            node.core.content.clone(),
            veracity,
        ),
    )
    .await?;
    Ok(())
}

/// Write leg for ONE already-validated op: an advance's first-edit close+insert
/// or in-place UPDATE, a CLOSE's bare window-close (no successor row), or an
/// OPEN's fresh INSERT (no window closed). Returns the windows this op closed
/// (`1` first-edit or close, `0` in-place advance or open). MUST only run after
/// every op in the fold has passed [`validate_and_plan`].
async fn execute_plan(
    tx: &Transaction,
    op: &WorkingSetOp,
    plan: &AdvancePlan,
) -> Result<u64, LibsqlError> {
    let (scope_kind, artifact_id, branch) = scope_columns(op.scope());
    let node_id = op.id().as_str();
    let new_snapshot = plan.new_snapshot;

    match op {
        // OPEN (DL-9 create / move-dest): INSERT the FIRST working row for the
        // identity at its caller-derived snapshot. No window closed (there was
        // no prior open row — the anti-clobber gate proved it), so this cannot
        // collide with an existing row.
        WorkingSetOp::Open(o) => {
            insert_working_row(tx, scope_kind, artifact_id, branch, &o.node, plan).await?;
            Ok(0)
        }

        // CLOSE (DL-11 mid-session delete): close the open row's window at
        // `working(N, next seq)` with NO successor row — the node is invisible
        // at HEAD (`version_end IS NOT NULL`) yet still resolvable at a prior
        // committed `as_of`. The forward guard runs through the domain model
        // (never a raw `<`); the `version_start = open_start` guard makes a
        // 0-row close impossible (the CAS already proved the open row).
        WorkingSetOp::Close(_) => {
            SnapshotWindow::open(op.expected_snapshot()).close(new_snapshot)?;
            tx.execute(
                "UPDATE nodes SET version_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 AND node_id = ?5
                   AND version_start = ?6 AND version_end IS NULL",
                (
                    new_snapshot.value(),
                    scope_kind,
                    artifact_id,
                    branch,
                    node_id,
                    plan.open_start,
                ),
            )
            .await?;
            Ok(1)
        }

        WorkingSetOp::Advance(req) if plan.first_edit => {
            // FIRST edit: close the committed row at working(N,1) (forward guard
            // via the domain model, never a raw `<`), then insert ONE new
            // working row carrying the committed row's enrichment forward
            // (structural edit never mints or drops enrichment).
            SnapshotWindow::open(req.expected_snapshot).close(new_snapshot)?;
            tx.execute(
                "UPDATE nodes SET version_end = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4 AND node_id = ?5
                   AND version_start = ?6 AND version_end IS NULL",
                (
                    new_snapshot.value(),
                    scope_kind,
                    artifact_id,
                    branch,
                    node_id,
                    plan.open_start,
                ),
            )
            .await?;
            insert_working_row(tx, scope_kind, artifact_id, branch, &req.node, plan).await?;
            Ok(1)
        }

        WorkingSetOp::Advance(req) => {
            // IN-PLACE advance: UPDATE the open working row's snapshot + content
            // fields; NO new row (the identity's row count is unchanged) and the
            // enrichment columns are left intact (a working edit never rewrites
            // enrichment). The `version_start = ?` guard makes a 0-row update
            // impossible (the CAS already proved the open row), never silent.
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
                "UPDATE nodes
                    SET version_start = ?1, kind = ?2, name = ?3, file_path = ?4,
                        locator_json = ?5, content = ?6
                 WHERE scope_kind = ?7 AND artifact_id = ?8 AND branch = ?9 AND node_id = ?10
                   AND version_start = ?11 AND version_end IS NULL",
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
                ),
            )
            .await?;
            Ok(0)
        }
    }
}

impl LibsqlStorage {
    /// Advances a GDD working-band edit for one node in place — a
    /// one-element [`Self::advance_working_set`] fold, so the single- and
    /// set-node paths share ONE implementation (no SQL/CAS drift). See the
    /// module doc for the first-edit-vs-in-place inference and the
    /// compare-and-set contract; see
    /// [`hylla_storage::Storage::advance_working`] for the port-level
    /// guarantees this satisfies.
    ///
    /// # Errors
    /// - [`LibsqlError::Validation`] if `req.node` fails its own validation
    ///   (checked BEFORE any write — a failure guarantees zero writes).
    /// - [`LibsqlError::WorkingAdvance`] on CAS drift (stale seq, `region_hash`
    ///   mismatch, no-or-multiple open rows, or an open row with no locator).
    /// - [`LibsqlError::Snapshot`] if the derived new working snapshot would
    ///   exceed the band (`seq == SCALE-1` exhaustion) — fail-loud, never a
    ///   silent wrap into the next committed band.
    /// - [`LibsqlError::Backend`]/[`LibsqlError::Json`] on a libsql or
    ///   locator (de)serialization failure — the transaction drops uncommitted.
    pub async fn advance_working(
        &self,
        req: WorkingAdvance,
    ) -> Result<WorkingAdvanceReport, LibsqlError> {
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
    /// fold (DL-9/DL-11) — in ONE `IMMEDIATE` transaction, all-or-nothing. Each
    /// [`WorkingSetOp`] is an ADVANCE (per-node semantics exactly
    /// [`Self::advance_working`]) or a CLOSE (a mid-session delete: close the
    /// open row at `working(N, next seq)`, no successor row); advances and
    /// closes mix freely. See [`hylla_storage::Storage::advance_working_set`]
    /// for the port contract.
    ///
    /// Order is VALIDATE-ALL-BEFORE-ANY-WRITE: empty-set / duplicate-identity /
    /// node-field validation (advances only — a close has no new node) reject
    /// BEFORE the transaction opens; then every op's CAS
    /// ([`validate_and_plan`]) runs under the write lock, and only once the
    /// ENTIRE set validates does any [`execute_plan`] write fire — so a single
    /// late drift drops the transaction with ZERO writes across the whole fold.
    /// Reports align 1:1 with `ops` (input order); a close's report carries
    /// `closed=true`, `first_edit=false`, `windows_closed=1`.
    ///
    /// # Errors
    /// - [`LibsqlError::WorkingAdvanceEmptySet`] on an empty fold.
    /// - [`LibsqlError::WorkingAdvance`] with
    ///   [`WorkingAdvanceConflict::DuplicateNode`] if one identity appears
    ///   twice (across advances AND closes), or any per-op CAS drift
    ///   discriminant.
    /// - [`LibsqlError::Validation`] on any advance's invalid node fields;
    ///   [`LibsqlError::Snapshot`] on seq exhaustion;
    ///   [`LibsqlError::Backend`]/[`LibsqlError::Json`] on a backend failure.
    pub async fn advance_working_set(
        &self,
        ops: Vec<WorkingSetOp>,
    ) -> Result<Vec<WorkingAdvanceReport>, LibsqlError> {
        // An empty fold is a caller bug, not a silent zero-node success.
        if ops.is_empty() {
            return Err(LibsqlError::WorkingAdvanceEmptySet);
        }

        // Reject a fold that names one identity twice (advance OR close): a
        // double-op on one identity in one atomic call is ambiguous. Keyed on
        // the PHYSICAL identity columns (matching the row uniqueness the SQL
        // enforces), all BEFORE any write.
        let mut seen: HashSet<(&str, &str, &str, &str)> = HashSet::with_capacity(ops.len());
        for op in &ops {
            let (scope_kind, artifact_id, branch) = scope_columns(op.scope());
            if !seen.insert((scope_kind, artifact_id, branch, op.id().as_str())) {
                return Err(advance_conflict(
                    op.id(),
                    WorkingAdvanceConflict::DuplicateNode,
                ));
            }
        }

        // Validate every ADVANCE's / OPEN's NEW node before opening the
        // transaction: a bad edit/create is a zero-write reject for the whole
        // fold. A CLOSE carries no new node (nothing to validate — it only
        // closes an existing window).
        for op in &ops {
            let new_node = match op {
                WorkingSetOp::Advance(req) => Some(&req.node),
                WorkingSetOp::Open(o) => Some(&o.node),
                WorkingSetOp::Close(_) => None,
            };
            if let Some(node) = new_node {
                node.validate()
                    .map_err(ChangeSetError::from)
                    .map_err(LibsqlError::Validation)?;
            }
        }

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;

        // VALIDATE ALL (every op's CAS) BEFORE ANY write — a late failure
        // returns here and drops `tx`, leaving zero writes across the fold.
        let mut plans = Vec::with_capacity(ops.len());
        for op in &ops {
            plans.push(validate_and_plan(&tx, op).await?);
        }

        // Whole set validated → write every op, then commit atomically.
        let mut reports = Vec::with_capacity(ops.len());
        for (op, plan) in ops.iter().zip(&plans) {
            let windows_closed = execute_plan(&tx, op, plan).await?;
            let closed = op.is_close();
            reports.push(WorkingAdvanceReport {
                new_snapshot: plan.new_snapshot,
                // A close never inserts a row, so it is never a `first_edit`
                // even when it closes a committed row (plan.first_edit is set).
                first_edit: !closed && plan.first_edit,
                windows_closed,
                closed,
            });
        }

        tx.commit().await?;
        Ok(reports)
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, Enrichment, EnrichmentStatus, HashHex, Locator, Node, NodeCore,
        NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
    };
    use hylla_storage::{
        WorkingAdvance, WorkingAdvanceConflict, WorkingClose, WorkingOpen, WorkingSetOp,
    };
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
            },
            version: SnapshotWindow::open(Snapshot::new(snapshot)),
            enrichment: None,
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
    /// open row at `expected`, anchoring `region_hex` (DL-11 mid-session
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
    /// row at `open_at` (DL-9 create / move-dest). The node's `version_start` is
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

    /// The single OPEN row's `(version_start, name, content)` for `id`, or
    /// `None` when the identity has no open row (e.g. after a close). Lets the
    /// zero-write assertions check field-level state, not just row counts.
    async fn open_row_fields(
        store: &LibsqlStorage,
        id: &str,
    ) -> Option<(i64, String, Option<String>)> {
        let mut rows = store
            .conn
            .query(
                "SELECT version_start, name, content FROM nodes
                 WHERE node_id = ?1 AND version_end IS NULL",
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

    async fn fresh() -> (LibsqlStorage, ArtifactRef) {
        let store = LibsqlStorage::open_in_memory().await.expect("open");
        store.ensure_schema().await.expect("schema");
        (store, artifact())
    }

    async fn row_counts(store: &LibsqlStorage, id: &str) -> (i64, i64, i64) {
        // (total rows, open rows, working-band rows) for the identity.
        let mut rows = store
            .conn
            .query(
                "SELECT
                     COUNT(*),
                     COUNT(*) FILTER (WHERE version_end IS NULL),
                     COUNT(*) FILTER (WHERE version_start % 1000000 != 0)
                 FROM nodes WHERE node_id = ?1",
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
                "SELECT version_end FROM nodes WHERE node_id = ?1 AND version_start = ?2",
                (id.as_str(), committed),
            )
            .await
            .expect("committed row query");
        let end: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(end, Snapshot::working(2, 1).unwrap().value());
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
            LibsqlError::WorkingAdvance {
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
            LibsqlError::WorkingAdvance {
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
        // working row (which sits at version_start = 2*SCALE+1 > 2*SCALE).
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
        assert_eq!(node.version.version_start, Snapshot::committed(2).unwrap());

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
            head_node.version.version_start,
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
                LibsqlError::Snapshot(hylla_model::ModelError::WorkingSeqOutOfRange {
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
            LibsqlError::WorkingAdvance {
                id,
                conflict: WorkingAdvanceConflict::StaleSeq { .. },
            } if id == bad_id
        ));

        // Field-level zero-write proof: every seed row is byte-intact — its
        // open `version_start` still at working(2,2), its `name`/`content` the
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
            LibsqlError::WorkingAdvance {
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
        assert!(matches!(err, LibsqlError::WorkingAdvanceEmptySet));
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
            LibsqlError::WorkingAdvance {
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

    /// Reads the `version_end` of the (single) row for `id`, or `None` when the
    /// row is still open — the close-point assertion for a DL-11 delete.
    async fn row_version_end(store: &LibsqlStorage, id: &str) -> Option<i64> {
        let mut rows = store
            .conn
            .query("SELECT version_end FROM nodes WHERE node_id = ?1", [id])
            .await
            .expect("version_end query");
        let row = rows.next().await.expect("row").expect("one row");
        row.get(0).expect("version_end")
    }

    /// A mixed fold — 2 in-place advances + 1 CLOSE (DL-11) — commits in ONE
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
        assert!(matches!(err, LibsqlError::NodeNotFound { .. }));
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
            LibsqlError::WorkingAdvance {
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

    /// Close-of-COMMITTED-row (DL-11): the committed row is closed at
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
        // `version_start` is committed(2), a SCALE multiple) — just closed.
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
        assert!(matches!(err, LibsqlError::NodeNotFound { .. }));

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
        assert_eq!(node.version.version_start, Snapshot::committed(2).unwrap());
    }

    /// Close-of-WORKING-row (DL-11): an already-working row is closed at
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
        assert!(matches!(err, LibsqlError::NodeNotFound { .. }));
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
            LibsqlError::WorkingAdvance {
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

    /// OPEN (DL-9 create / move-dest): inserts the FIRST working row for a fresh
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
            LibsqlError::WorkingAdvance {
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
}
