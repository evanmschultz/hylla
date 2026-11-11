//! `SqliteStorage::reconcile_working_band` — a sweep that removes every GDD
//! working-band row and restores committed HEAD.
//!
//! **Ingest never calls it (SPEC INV-077).** No row records whether its
//! session is alive, so the sweep cannot tell a crashed session's residue from
//! an agent's open edit. Ingest refuses on working rows instead; an explicit
//! discard is [`SqliteStorage::abandon_working_band`].
//!
//! A GDD edit session accumulates in the working band (`crate::advance`): the
//! target's committed open row is CLOSED at `working(N,1)` and a successor
//! working row is opened; further edits advance that working row in place. A
//! clean end runs `promote_working` (commit) or an abandon (discard). If the
//! process instead crashes mid-session, the DB is left with:
//! - OPEN working rows (`edit_start % SCALE != 0`, `edit_end IS NULL`),
//! - CLOSED working residue (`edit_start % SCALE != 0`, closed), and
//! - a COMMITTED row closed INTO the working band — `edit_start` on a
//!   committed boundary (`% SCALE == 0`) OR a legacy band-0 RAW value
//!   (`< SCALE`), the COMPLEMENT of `is_gdd_working_band` (DL-72 ruling 1), with
//!   `edit_end` a band-`>= 1` working close — the pre-edit original, now
//!   invisible at HEAD.
//!
//! The sweep RESTORES committed HEAD by re-opening those committed rows, then
//! DELETES every working row, in ONE atomic transaction. It is the mirror of
//! `promote_working`'s residue-delete leg, except it discards the OPEN edits
//! too and reopens the closed committed originals rather than re-stamping the
//! working rows forward.
//!
//! Both `nodes` AND `edges` carry a working band (D3s-1a mint-only edge legs),
//! so the sweep also DELETES stranded working EDGE rows (open + closed). Edge
//! deletions are folded into [`ReconcileReport::working_rows_removed`] (the
//! shared port type is int-domain; a per-table split would need a new field on
//! it), and any edge-only band stranded AHEAD of head is unioned into
//! [`ReconcileReport::bands_ahead`] so no fail-loud signal is silently dropped.
//!
//! EDGES ALSO GET A COMMITTED-REOPEN ARM (DL-76 ruling 3): a Structural-CAS+evict
//! crash sweep can close a COMMITTED incident edge INTO the working band (its
//! `edit_end` stamped at the working `batch_version` when a node it anchors is
//! evicted mid-session). Such an edge is committed (its `edit_start` is a
//! committed boundary / band-0 raw), so the working-row DELETE never removes it —
//! pre-fix it stayed permanently closed, ERASED from HEAD, while the node leg
//! recovered. The sweep now RE-OPENS those committed edges too, guarded by the
//! SAME no-later-truth predicate as the node leg, folding the count into
//! [`ReconcileReport::committed_rows_reopened`] and any conflict identity (by
//! `from_id`) into [`ReconcileReport::reopen_anomalies`].
//!
//! [`SqliteStorage::abandon_working_band`] is the sibling EXPLICIT discard
//! (session abandon / `hylla_gdd` abort) — same row surgery, no band-ahead
//! detection, its own edges-named-separately [`AbandonReport`]. The GDD
//! coordinator wires git-restore alongside it at D7/D8 (out of scope here).
//!
//! `nodes_fts` and the vector index are kept in sync by the `AFTER UPDATE`/
//! `AFTER DELETE` triggers on `nodes` (`crate::search`), the same triggers
//! `promote_working`'s raw row surgery relies on — no manual FTS bookkeeping.

use hylla_model::{ArtifactRef, ChangeSetError, NodeError, Scope, Snapshot};
use hylla_storage::{AbandonReport, ReconcileReport};
use rusqlite::TransactionBehavior;

use crate::{
    SqliteError, SqliteStorage,
    artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint},
    conn::returned_rows,
    scope_columns,
};

// REOPEN-GUARD conflict predicate (DL-73 ruling 3), spelled identically inside
// the anomaly SELECT ([`REOPEN_ANOMALY_SQL`]) and the guarded reopen UPDATE
// ([`REOPEN_GUARDED_SQL`]) so the two can NEVER disagree about which candidates
// are safe. A candidate = a committed row a first-edit closed INTO a working band
// (`edit_start` on a committed boundary `% SCALE = 0` OR a band-0 RAW value
// `< SCALE`; `edit_end` a band-`>= 1` working close). It has CONFLICTING LATER
// TRUTH when its identity ALSO holds any of: an already-open COMMITTED HEAD
// (`edit_end IS NULL` on a committed / band-0 row — reopening would
// double-open); a COMMITTED `edit_start` STRICTLY AFTER the candidate's (a
// committed successor superseded it); or a COMMITTED `edit_end` boundary
// STRICTLY AFTER the candidate's (the identity was committed-CLOSED/deleted later
// — the executed P8 shape). "COMMITTED" on EVERY later-truth arm takes the SAME
// DL-72 r1 COMPLEMENT of `is_gdd_working_band` the candidate arm uses
// (`% SCALE = 0 OR < SCALE`, START and END) — a LATER RAW committed window
// (`Snapshot::new(5..7)`, both endpoints `< SCALE`, e.g. the MCP/fe-api delete
// path) is committed truth just as much as a scaled boundary is, so it must block
// reopen too. Pre-fix the later arms matched `% SCALE = 0`-only boundaries while
// the candidate arm accepted raw rows, so a later RAW deletion was INVISIBLE and
// reconcile silently RESURRECTED a committed-deleted identity (the executed
// PROBE-R shape, DL-76 ruling 1). The correlated `later` self-join excludes the
// candidate itself on every arm (its own `edit_end` is a mid-band working
// close, never a committed boundary; the successor arms use STRICT `>`), so a
// lone stranded first-edit close is always reopenable. Both consts take params
// `(scope_kind, artifact_id, branch, SCALE)`.
//
// The EDGE reopen leg ([`REOPEN_EDGE_ANOMALY_SQL`]/[`REOPEN_EDGE_GUARDED_SQL`])
// mirrors this predicate arm-for-arm on the edge identity
// `(from_id, to_id, edge_family, relation_kind)` (DL-76 ruling 3): a committed
// incident edge a Structural-CAS+evict crash sweep closed INTO the working band
// (`edit_end` at `batch_version`) is now reopened to HEAD too — before, the
// edge leg was assumed mint-only and a swept committed edge was ERASED from HEAD
// permanently while the node leg recovered.

/// Selects the DISTINCT `node_id`s of reopen candidates with conflicting later
/// committed truth — the fail-loud anomaly set reconcile/abandon report instead
/// of resurrecting. Ordered for a deterministic report.
const REOPEN_ANOMALY_SQL: &str = "SELECT DISTINCT c.node_id FROM nodes AS c
     WHERE c.scope_kind = ?1 AND c.artifact_id = ?2 AND c.branch = ?3
       AND (c.edit_start % ?4 = 0 OR c.edit_start < ?4)
       AND c.edit_end IS NOT NULL AND c.edit_end >= ?4 AND c.edit_end % ?4 != 0
       AND EXISTS (
           SELECT 1 FROM nodes AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.node_id = c.node_id
              AND (
                  (later.edit_end IS NULL AND (later.edit_start % ?4 = 0 OR later.edit_start < ?4))
                  OR ((later.edit_start % ?4 = 0 OR later.edit_start < ?4) AND later.edit_start > c.edit_start)
                  OR (later.edit_end IS NOT NULL AND (later.edit_end % ?4 = 0 OR later.edit_end < ?4) AND later.edit_end > c.edit_start)
              )
       )
     ORDER BY c.node_id";

/// Re-opens first-edit-closed committed originals to HEAD, guarded by `NOT
/// EXISTS` of the conflict predicate so a candidate with conflicting later
/// committed truth is LEFT CLOSED (reported as an anomaly, never silently
/// resurrected — the executed P8 fix). The UPDATE target is UNALIASED (SQLite
/// does not reliably support aliasing an UPDATE target); the correlated `later`
/// subquery references the outer row by the bare table name `nodes`, matching
/// [`REOPEN_ANOMALY_SQL`]'s `c`-aliased predicate arm-for-arm.
const REOPEN_GUARDED_SQL: &str = "UPDATE nodes SET edit_end = NULL
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND (edit_start % ?4 = 0 OR edit_start < ?4)
       AND edit_end IS NOT NULL AND edit_end >= ?4 AND edit_end % ?4 != 0
       AND NOT EXISTS (
           SELECT 1 FROM nodes AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.node_id = nodes.node_id
              AND (
                  (later.edit_end IS NULL AND (later.edit_start % ?4 = 0 OR later.edit_start < ?4))
                  OR ((later.edit_start % ?4 = 0 OR later.edit_start < ?4) AND later.edit_start > nodes.edit_start)
                  OR (later.edit_end IS NOT NULL AND (later.edit_end % ?4 = 0 OR later.edit_end < ?4) AND later.edit_end > nodes.edit_start)
              )
       )
     RETURNING 1";

/// EDGE counterpart of [`REOPEN_ANOMALY_SQL`] (DL-76 ruling 3): the DISTINCT edge
/// identities whose committed original was closed INTO a working band yet hold
/// CONFLICTING LATER COMMITTED TRUTH — reported as an anomaly, never resurrected.
/// Same complement predicate as the node arms, keyed on the edge identity tuple
/// `(from_id, to_id, edge_family, relation_kind)`. The reported string is the
/// `from_id` (the edge leg's stand-in identity in the node-keyed
/// [`ReconcileReport::reopen_anomalies`] vec — see the fold note at the call
/// site). Params `(scope_kind, artifact_id, branch, SCALE)`.
const REOPEN_EDGE_ANOMALY_SQL: &str = "SELECT DISTINCT c.from_id FROM edges AS c
     WHERE c.scope_kind = ?1 AND c.artifact_id = ?2 AND c.branch = ?3
       AND (c.edit_start % ?4 = 0 OR c.edit_start < ?4)
       AND c.edit_end IS NOT NULL AND c.edit_end >= ?4 AND c.edit_end % ?4 != 0
       AND EXISTS (
           SELECT 1 FROM edges AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.from_id = c.from_id AND later.to_id = c.to_id
              AND later.edge_family = c.edge_family AND later.relation_kind = c.relation_kind
              AND (
                  (later.edit_end IS NULL AND (later.edit_start % ?4 = 0 OR later.edit_start < ?4))
                  OR ((later.edit_start % ?4 = 0 OR later.edit_start < ?4) AND later.edit_start > c.edit_start)
                  OR (later.edit_end IS NOT NULL AND (later.edit_end % ?4 = 0 OR later.edit_end < ?4) AND later.edit_end > c.edit_start)
              )
       )
     ORDER BY c.from_id";

/// EDGE counterpart of [`REOPEN_GUARDED_SQL`] (DL-76 ruling 3): re-opens a
/// committed incident edge a Structural-CAS+evict crash sweep closed into the
/// working band (`edit_end` at the working `batch_version`), guarded by the
/// SAME `NOT EXISTS` conflict predicate so a committed-DELETED edge is never
/// resurrected. UNALIASED UPDATE target (SQLite); the correlated `later` subquery
/// references the outer row by the bare table name `edges`. Params
/// `(scope_kind, artifact_id, branch, SCALE)`.
const REOPEN_EDGE_GUARDED_SQL: &str = "UPDATE edges SET edit_end = NULL
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND (edit_start % ?4 = 0 OR edit_start < ?4)
       AND edit_end IS NOT NULL AND edit_end >= ?4 AND edit_end % ?4 != 0
       AND NOT EXISTS (
           SELECT 1 FROM edges AS later
            WHERE later.scope_kind = ?1 AND later.artifact_id = ?2 AND later.branch = ?3
              AND later.from_id = edges.from_id AND later.to_id = edges.to_id
              AND later.edge_family = edges.edge_family AND later.relation_kind = edges.relation_kind
              AND (
                  (later.edit_end IS NULL AND (later.edit_start % ?4 = 0 OR later.edit_start < ?4))
                  OR ((later.edit_start % ?4 = 0 OR later.edit_start < ?4) AND later.edit_start > edges.edit_start)
                  OR (later.edit_end IS NOT NULL AND (later.edit_end % ?4 = 0 OR later.edit_end < ?4) AND later.edit_end > edges.edit_start)
              )
       )
     RETURNING 1";

/// Deletes every GDD working node row of one scope, open or closed. Params
/// `(scope_kind, artifact_id, branch, SCALE)`.
const DELETE_WORKING_NODES_SQL: &str = "DELETE FROM nodes
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND edit_start >= ?4 AND edit_start % ?4 != 0
     RETURNING 1";

/// EDGE counterpart of [`DELETE_WORKING_NODES_SQL`].
const DELETE_WORKING_EDGES_SQL: &str = "DELETE FROM edges
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
       AND edit_start >= ?4 AND edit_start % ?4 != 0
     RETURNING 1";

impl SqliteStorage {
    /// Sweeps stranded working-band rows for `r`, restoring committed HEAD and
    /// reporting exactly what was cleaned. See the module doc and
    /// [`hylla_storage::Storage::reconcile_working_band`] for the contract.
    ///
    /// `head_band` is the artifact's recorded committed head band (`0` on a
    /// first ingest) — used only to flag rows stranded in a band strictly ABOVE
    /// the `max(head_band, 1)` BASELINE ([`ReconcileReport::bands_ahead`], the
    /// `apply`/`upsert_artifact` non-atomicity signature). The baseline clamp
    /// (DL-72 ruling 4) keeps a ratified band-0-corpus session — working band 1
    /// over committed head 0 — from being a FALSE anomaly. A working row's band
    /// is `edit_start / SCALE`
    /// (integer division). A GDD working row is one OFF a committed `SCALE`
    /// boundary (`% SCALE != 0`) AND at or above band 1 (`>= SCALE`): the second
    /// guard protects legacy/other-path ingests that still key rows at RAW
    /// sub-`SCALE` snapshots (`Snapshot::new(1..)`, e.g. the MCP/fe-api ingest
    /// paths) — those are committed content, never GDD residue, so a bare modulo
    /// would wrongly delete them. GDD edits only ever open working rows on a
    /// committed band `N >= 1` (`advance_working` mints `N*SCALE+seq`), so the
    /// `>= SCALE` guard excludes nothing legitimate under the ratified model.
    ///
    /// All three effects run in ONE `BEGIN IMMEDIATE` transaction so a
    /// concurrent writer cannot observe a half-swept graph. Idempotent: with no
    /// interleaving edit a second call sweeps nothing.
    ///
    /// # Errors
    /// [`SqliteError::Validation`] (via [`ArtifactRef::validate`]) on an
    /// empty-field `r` — F1 close-the-class: an ArtifactRef-keyed durable sweep
    /// outside any `ChangeSet::validate` path rejects a phantom key BEFORE the
    /// transaction opens (zero writes), or [`SqliteError::Backend`] on a SQLite
    /// driver failure — the transaction drops uncommitted (zero writes).
    pub async fn reconcile_working_band(
        &self,
        r: &ArtifactRef,
        head_band: i64,
    ) -> Result<ReconcileReport, SqliteError> {
        r.validate().map_err(|e| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        let r = r.clone();
        self.conn
            .with_conn(move |conn| {
                let r = &r;
                let scale = Snapshot::SCALE;
                let scope = Scope::Artifact(r.clone());
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);

                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                reject_applied_checkpoint(&tx, r, "reconcile_working_band")?;

                // BAND-AHEAD BASELINE (DL-72 ruling 4 + DL-73 ruling 1 unified source):
                // compare against `max(head_committed, head_band, 1)`. The band-ahead
                // signal reads the SAME authoritative in-txn head source as first-edit
                // derive + promote's forward guard ([`artifact_head_committed_band`]) so
                // it never lags a delete-only/edge-only/EMPTY commit whose committed
                // truth moved via a `edit_end` boundary or the `snapshot_versions`
                // mapping alone. The caller-supplied `head_band` is kept as a conservative
                // FLOOR (a caller that knows of a higher head never lowers the baseline).
                // Clamped `>= 1` so a ratified band-0-corpus session (working band 1 over
                // committed head 0) is NOT a FALSE anomaly — a bare `> head_band` would
                // false-flag every band-0-corpus GDD session.
                let head_committed = crate::advance::artifact_head_committed_band(
                    &tx,
                    scope_kind,
                    artifact_id,
                    branch,
                )?;
                let baseline = head_committed.max(head_band).max(1);

                // Detect bands stranded AHEAD of the artifact head (band-ahead crash
                // residual): distinct working band exceeding the `baseline`. Collected
                // BEFORE the mutations so the fail-loud signal is captured even though
                // those rows are then removed / reopened. `?1` (SCALE) is reused; SQLite
                // numbered params allow reuse. The band derives from BOTH endpoints:
                // - `edit_start / SCALE` for working START rows (open edits + closed
                //   residue), nodes AND edges — so an edge-only band stranded ahead is
                //   still flagged;
                // - `edit_end / SCALE` for a COMMITTED row closed INTO a working band
                //   ahead of head (a "close-only" stranded band whose open successor was
                //   lost) — DL-70 ruling 4: the reopen leg below would SILENTLY REPAIR
                //   that band's HEAD, so it must surface here instead of vanishing.
                // NO SILENT CAP: the band-ahead signal is table- and endpoint-agnostic.
                // `SELECT DISTINCT` over the union dedups a band seen more than once.
                let mut bands_ahead = Vec::new();
                {
                    let mut stmt = tx.prepare(
                        "SELECT DISTINCT band FROM (
                         SELECT edit_start / ?1 AS band FROM nodes
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND edit_start >= ?1 AND edit_start % ?1 != 0
                            AND edit_start / ?1 > ?5
                         UNION
                         SELECT edit_start / ?1 AS band FROM edges
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND edit_start >= ?1 AND edit_start % ?1 != 0
                            AND edit_start / ?1 > ?5
                         UNION
                         SELECT edit_end / ?1 AS band FROM nodes
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND edit_end IS NOT NULL
                            AND edit_end >= ?1 AND edit_end % ?1 != 0
                            AND edit_end / ?1 > ?5
                         UNION
                         SELECT edit_end / ?1 AS band FROM edges
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND edit_end IS NOT NULL
                            AND edit_end >= ?1 AND edit_end % ?1 != 0
                            AND edit_end / ?1 > ?5
                     )
                     ORDER BY band",
                    )?;
                    let mut rows =
                        stmt.query((scale, scope_kind, artifact_id, branch, baseline))?;
                    while let Some(row) = rows.next()? {
                        bands_ahead.push(row.get::<_, i64>(0)?);
                    }
                }

                // REOPEN GUARD (DL-73 ruling 3): a first-edit-closed committed original is
                // reopened to HEAD ONLY when the identity has NO open row AND NO LATER
                // committed window. A conflicting later truth — a committed successor /
                // committed close AHEAD of the candidate, or an already-open committed
                // HEAD — means a blind reopen would RESURRECT a superseded / committed-
                // deleted node (the executed P8 shape: a committed deletion at c3
                // resurrected by a stale mid-band close). Collected BEFORE the mutation so
                // the fail-loud signal is captured; the reopen below skips these rows (via
                // the identical `NOT EXISTS` guard), NEVER silently repairing them.
                let mut reopen_anomalies = Vec::new();
                {
                    let mut stmt = tx.prepare(REOPEN_ANOMALY_SQL)?;
                    let mut rows = stmt.query((scope_kind, artifact_id, branch, scale))?;
                    while let Some(row) = rows.next()? {
                        reopen_anomalies.push(row.get::<_, String>(0)?);
                    }
                }
                // EDGE reopen anomalies (DL-76 ruling 3): committed edges closed into the
                // working band whose identity holds conflicting later committed truth —
                // reported (by `from_id`) in the SAME node-keyed vec, never resurrected.
                {
                    let mut stmt = tx.prepare(REOPEN_EDGE_ANOMALY_SQL)?;
                    let mut rows = stmt.query((scope_kind, artifact_id, branch, scale))?;
                    while let Some(row) = rows.next()? {
                        reopen_anomalies.push(row.get::<_, String>(0)?);
                    }
                }

                // RE-OPEN committed rows closed INTO a working band (DL-72 ruling 1
                // band-0 extension): `edit_start` on a committed boundary
                // (`% SCALE = 0`) OR a legacy band-0 RAW committed value (`< SCALE`) —
                // the COMPLEMENT of `is_gdd_working_band`, so a band-0 original a
                // first-edit closed into the band is reopened too (pre-fix the
                // `% SCALE = 0`-only predicate left it closed → committed HEAD LOST, the
                // executed B1 BLOCKER). `edit_end` must be a band-`>= 1` working
                // snapshot: the `>= SCALE` guard is load-bearing — it leaves legacy raw
                // sub-`SCALE` window closes (MCP/fe-api time-travel history, both
                // endpoints `< SCALE`) intact, so the band-0-`edit_start` arm reopens
                // ONLY rows closed INTO a real working band, never raw→raw history. The
                // `NOT EXISTS` clause (DL-73 ruling 3) skips a candidate whose identity has
                // conflicting later committed truth — those surface in `reopen_anomalies`
                // above instead of being silently resurrected.
                let committed_nodes_reopened = returned_rows(
                    &tx,
                    REOPEN_GUARDED_SQL,
                    (scope_kind, artifact_id, branch, scale),
                )?;
                // RE-OPEN committed EDGES closed INTO a working band (DL-76 ruling 3): the
                // Structural-CAS+evict crash sweep can close a committed incident edge at
                // the working `batch_version`; mirror the node reopen so the edge returns
                // to HEAD instead of being permanently erased. Same `NOT EXISTS` guard, so
                // a committed-deleted edge is not resurrected. Run BEFORE the working-edge
                // DELETE, though a reopened edge carries a committed `edit_start` and so
                // never matches that delete regardless of order.
                let committed_edges_reopened = returned_rows(
                    &tx,
                    REOPEN_EDGE_GUARDED_SQL,
                    (scope_kind, artifact_id, branch, scale),
                )?;

                // DELETE every GDD working row (band `>= 1`, off a committed boundary):
                // open edits AND closed residue. The `>= SCALE` guard spares legacy raw
                // sub-`SCALE` committed rows; the rows re-opened above have a committed
                // `edit_start`, so they can never match this delete.
                let working_nodes_removed = returned_rows(
                    &tx,
                    DELETE_WORKING_NODES_SQL,
                    (scope_kind, artifact_id, branch, scale),
                )?;

                // DELETE every stranded working EDGE row (open + closed). The committed
                // edges the reopen leg above restored carry a committed `edit_start`, so
                // they can never match this delete; the `>= SCALE` guard spares legacy raw
                // sub-`SCALE` committed edges exactly as it does for nodes.
                let working_edges_removed = returned_rows(
                    &tx,
                    DELETE_WORKING_EDGES_SQL,
                    (scope_kind, artifact_id, branch, scale),
                )?;
                crate::snapshot_time::forget_unnamed_working_snapshots(
                    &tx,
                    scope_kind,
                    artifact_id,
                    branch,
                )?;

                if committed_nodes_reopened != 0
                    || committed_edges_reopened != 0
                    || working_nodes_removed != 0
                    || working_edges_removed != 0
                {
                    bump_mutation_epoch(&tx, r)?;
                }
                tx.commit()?;
                Ok(ReconcileReport {
                    // NO SILENT CAP: node + edge deletions folded into the shared,
                    // int-domain field (a per-table split needs a new field on the
                    // cross-crate port type); both are reported, never dropped.
                    working_rows_removed: working_nodes_removed + working_edges_removed,
                    // NO SILENT CAP: node + edge reopens folded into the shared int-domain
                    // field (DL-76 ruling 3 adds the edge leg; a per-table split needs a new
                    // field on the cross-crate port type). Both are reported, never dropped.
                    committed_rows_reopened: committed_nodes_reopened + committed_edges_reopened,
                    bands_ahead,
                    // DL-73 ruling 3 + DL-76 ruling 3: node identities (by `node_id`) AND
                    // edge identities (by `from_id`) whose first-edit-closed original was
                    // NOT reopened because conflicting later committed truth exists — a
                    // fail-loud anomaly, never a silent repair.
                    reopen_anomalies,
                })
            })
            .await
    }

    /// Explicitly ABANDONS a GDD edit session for `r`: discards ALL working-band
    /// rows (nodes AND edges) and restores committed HEAD, atomically. The
    /// caller-initiated counterpart of [`Self::reconcile_working_band`] (which
    /// is the crash-recovery pre-ingest sweep) — same row surgery, but keyed
    /// purely on `(artifact, branch)` with NO band-ahead detection (an abandon
    /// discards the live band a session is holding, not stranded residue), and
    /// reporting node vs edge counts SEPARATELY via [`AbandonReport`].
    ///
    /// Three effects in ONE `BEGIN IMMEDIATE` transaction:
    /// - RE-OPEN committed NODE rows a first-edit closed INTO the working band
    ///   (`edit_start` on a committed boundary, `edit_end` a band-`>= 1`
    ///   working snapshot) — restores the pre-edit original to HEAD so the
    ///   discard leaves no gap. RE-OPEN committed EDGES closed into the band too
    ///   (DL-76 ruling 3 — a Structural-CAS+evict crash sweep can close a committed
    ///   incident edge at the working `batch_version`), same `NOT EXISTS` guard.
    /// - DELETE every working NODE row (open edits + closed residue).
    /// - DELETE every working EDGE row (open + closed).
    ///
    /// The `>= SCALE` band guard spares legacy raw sub-`SCALE` committed rows on
    /// both tables (never GDD residue), matching `reconcile_working_band`.
    /// Idempotent: a second abandon with no live band returns
    /// [`AbandonReport::is_clean`].
    ///
    /// # Errors
    /// [`SqliteError::Validation`] (via [`ArtifactRef::validate`]) on an
    /// empty-field `r` — F1 close-the-class: an ArtifactRef-keyed durable abandon
    /// outside any `ChangeSet::validate` path rejects a phantom key BEFORE the
    /// transaction opens (zero writes), or [`SqliteError::Backend`] on a SQLite
    /// driver failure — the transaction drops uncommitted (zero writes).
    pub async fn abandon_working_band(
        &self,
        r: &ArtifactRef,
    ) -> Result<AbandonReport, SqliteError> {
        r.validate().map_err(|e| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        let r = r.clone();
        self.conn
            .with_conn(move |conn| {
                let r = &r;
                let scale = Snapshot::SCALE;
                let scope = Scope::Artifact(r.clone());
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);

                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                reject_applied_checkpoint(&tx, r, "abandon_working_band")?;

                // Restore committed HEAD: re-open the first-edit-closed originals (same
                // predicate + REOPEN GUARD as reconcile's leg, DL-72 ruling 1 band-0
                // extension + DL-73 ruling 3 — `edit_start` on a committed boundary OR
                // a band-0 RAW value `< SCALE`, `edit_end` a band-`>= 1` working close
                // guarded by `>= SCALE`, AND no conflicting later committed truth). A
                // candidate with conflicting later truth is NOT reopened (would resurrect
                // committed-deleted state) but surfaced as a fail-loud anomaly, collected
                // BEFORE the mutation.
                let mut reopen_anomalies = Vec::new();
                {
                    let mut stmt = tx.prepare(REOPEN_ANOMALY_SQL)?;
                    let mut rows = stmt.query((scope_kind, artifact_id, branch, scale))?;
                    while let Some(row) = rows.next()? {
                        reopen_anomalies.push(row.get::<_, String>(0)?);
                    }
                }
                // EDGE reopen anomalies (DL-76 ruling 3): committed edges closed into the
                // working band with conflicting later truth — reported by `from_id` in the
                // shared vec, never resurrected.
                {
                    let mut stmt = tx.prepare(REOPEN_EDGE_ANOMALY_SQL)?;
                    let mut rows = stmt.query((scope_kind, artifact_id, branch, scale))?;
                    while let Some(row) = rows.next()? {
                        reopen_anomalies.push(row.get::<_, String>(0)?);
                    }
                }
                let committed_nodes_reopened = returned_rows(
                    &tx,
                    REOPEN_GUARDED_SQL,
                    (scope_kind, artifact_id, branch, scale),
                )?;
                // Mirror the reconcile edge-reopen leg (DL-76 ruling 3): restore a committed
                // edge a crash sweep closed into the working band, guarded so a
                // committed-deleted edge is never resurrected.
                let committed_edges_reopened = returned_rows(
                    &tx,
                    REOPEN_EDGE_GUARDED_SQL,
                    (scope_kind, artifact_id, branch, scale),
                )?;

                let nodes_removed = returned_rows(
                    &tx,
                    DELETE_WORKING_NODES_SQL,
                    (scope_kind, artifact_id, branch, scale),
                )?;

                let edges_removed = returned_rows(
                    &tx,
                    DELETE_WORKING_EDGES_SQL,
                    (scope_kind, artifact_id, branch, scale),
                )?;
                // The discarded session's working snapshots no row names now.
                crate::snapshot_time::forget_unnamed_working_snapshots(
                    &tx,
                    scope_kind,
                    artifact_id,
                    branch,
                )?;

                if committed_nodes_reopened != 0
                    || committed_edges_reopened != 0
                    || nodes_removed != 0
                    || edges_removed != 0
                {
                    bump_mutation_epoch(&tx, r)?;
                }
                tx.commit()?;
                Ok(AbandonReport {
                    nodes_removed,
                    edges_removed,
                    // NO SILENT CAP: node + edge reopens folded into the shared int-domain
                    // field (DL-76 ruling 3 adds the edge leg); both reported, never dropped.
                    committed_rows_reopened: committed_nodes_reopened + committed_edges_reopened,
                    // DL-73 ruling 3 + DL-76 ruling 3: node (by `node_id`) AND edge (by
                    // `from_id`) originals NOT reopened due to conflicting later committed
                    // truth — fail-loud, never silently resurrected.
                    reopen_anomalies,
                })
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, HashHex, Locator, Node, NodeCore,
        NodeId, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage::WorkingAdvance;
    use pretty_assertions::assert_eq;

    use crate::SqliteStorage;

    const REGION_A: &str = "ef46db3751d8e999";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/reconcile-fixture", "main").expect("non-empty ref")
    }

    /// A located node opened at packed snapshot `snapshot`, named `name`.
    fn located_node(a: &ArtifactRef, segment: &str, snapshot: i64, name: &str) -> Node {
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
                    region_hash: HashHex::parse(REGION_A).expect("valid hash"),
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
            axes: hylla_test_support::fixtures::fixture_axes(),
            enrichment: None,
        }
    }

    fn changeset(a: &ArtifactRef, node: Node) -> ChangeSet {
        ChangeSet {
            position: hylla_test_support::fixtures::fixture_position(),
            scope: Scope::Artifact(a.clone()),
            evict_file_paths: Vec::new(),
            nodes: vec![node],
            edges: Vec::new(),
        }
    }

    async fn fresh() -> (SqliteStorage, ArtifactRef) {
        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        (store, artifact())
    }

    async fn seed(
        store: &SqliteStorage,
        a: &ArtifactRef,
        segment: &str,
        snapshot: i64,
        name: &str,
    ) {
        // `seed_raw` (apply minus the working-band guard) so a fixture can place
        // pre-existing GDD working-band residue the public `apply` now rejects.
        store
            .seed_raw(changeset(a, located_node(a, segment, snapshot, name)))
            .await
            .expect("seed row");
    }

    fn id_of(a: &ArtifactRef, segment: &str) -> NodeId {
        NodeIdBuilder::new(a).segment(segment).build()
    }

    /// `(total rows, open rows)` for one identity.
    async fn row_counts(store: &SqliteStorage, id: &NodeId) -> (i64, i64) {
        let mut rows = store
            .conn
            .query(
                "SELECT COUNT(*), COUNT(*) FILTER (WHERE edit_end IS NULL) FROM nodes
                 WHERE node_id = ?1",
                [id.as_str()],
            )
            .await
            .expect("count query");
        let row = rows.next().await.expect("row").expect("one row");
        (row.get(0).expect("total"), row.get(1).expect("open"))
    }

    /// A first-edit stranded session: the committed original is closed into the
    /// working band and one open working successor exists. Reconcile deletes the
    /// working row, re-opens the committed original (restoring HEAD), and
    /// reports exact counts — then a second sweep is clean (idempotent).
    #[tokio::test]
    async fn stranded_first_edit_row_removed_and_committed_head_reopened() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "edit",
            Snapshot::committed(1).unwrap().value(),
            "v0",
        )
        .await;
        // Simulate a crashed session: committed(1) -> working(1,1) first edit,
        // never promoted/abandoned.
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "edit", 0, "v1"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");
        let id = id_of(&a, "edit");
        // Pre-sweep: two rows (closed committed original + open working), 1 open.
        assert_eq!(row_counts(&store, &id).await, (2, 1), "pre-sweep row state");

        let report = store
            .reconcile_working_band(&a, 1)
            .await
            .expect("reconcile");
        assert_eq!(
            report.working_rows_removed, 1,
            "one open working row deleted"
        );
        assert_eq!(
            report.committed_rows_reopened, 1,
            "committed original reopened"
        );
        assert!(report.bands_ahead.is_empty(), "band 1 == head, not ahead");

        // Post-sweep: the committed original is the SOLE row and OPEN again —
        // HEAD restored, no working residue.
        assert_eq!(
            row_counts(&store, &id).await,
            (1, 1),
            "committed HEAD restored"
        );
        let head = store
            .get_node(&Scope::Artifact(a.clone()), &id)
            .await
            .expect("committed head resolves");
        assert_eq!(head.core.name.as_str(), "v0", "pre-edit content is HEAD");
        assert_eq!(
            head.version.version_start,
            Snapshot::committed(1).unwrap(),
            "reopened at the committed band"
        );

        // Idempotent: nothing left to sweep.
        let again = store.reconcile_working_band(&a, 1).await.expect("resweep");
        assert!(again.is_clean(), "second sweep is clean: {again:?}");
    }

    /// A closed working-band residue row (create-then-delete inside a session)
    /// is deleted with no committed original to reopen.
    #[tokio::test]
    async fn closed_working_residue_removed_without_reopen() {
        let (store, a) = fresh().await;
        // A node that only ever existed as a working row (session-created), then
        // closed mid-session: seed it directly at working(1,1) and close it.
        seed(
            &store,
            &a,
            "ghost",
            Snapshot::working(1, 1).unwrap().value(),
            "ghost",
        )
        .await;
        store
            .advance_working_set(vec![hylla_storage::WorkingSetOp::Close(
                hylla_storage::WorkingClose {
                    scope: Scope::Artifact(a.clone()),
                    id: id_of(&a, "ghost"),
                    expected_snapshot: Snapshot::working(1, 1).unwrap(),
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                },
            )])
            .await
            .expect("close ghost");

        let report = store
            .reconcile_working_band(&a, 1)
            .await
            .expect("reconcile");
        assert_eq!(report.working_rows_removed, 1, "closed residue deleted");
        assert_eq!(report.committed_rows_reopened, 0, "no committed original");
        assert_eq!(
            row_counts(&store, &id_of(&a, "ghost")).await,
            (0, 0),
            "ghost gone"
        );
    }

    /// A working row stranded in a band ABOVE the artifact head (an
    /// `apply`/`upsert_artifact` non-atomicity residual) is detected, reported
    /// in `bands_ahead`, and cleaned.
    #[tokio::test]
    async fn band_ahead_working_row_detected_and_reported() {
        let (store, a) = fresh().await;
        // Head is band 1, but a working row exists in band 3 (seq 2): a crash
        // that wrote content ahead of where the artifact head advanced.
        seed(
            &store,
            &a,
            "ahead",
            Snapshot::working(3, 2).unwrap().value(),
            "ahead",
        )
        .await;

        let report = store
            .reconcile_working_band(&a, 1)
            .await
            .expect("reconcile");
        assert_eq!(
            report.bands_ahead,
            vec![3],
            "band 3 flagged as ahead of head 1"
        );
        assert_eq!(
            report.working_rows_removed, 1,
            "the band-ahead row is cleaned"
        );
        assert!(!report.is_clean(), "a band-ahead residual is not clean");
    }

    /// A `DependsOn`/`imports` edge `a`→`to_seg` over `window`. Raw-seeded so a
    /// fixture can place stranded GDD working-band EDGE residue (D3s-1a mint-only
    /// edge legs) the public `apply` rejects.
    fn located_edge(a: &ArtifactRef, to_seg: &str, window: SnapshotWindow) -> Edge {
        Edge {
            from: NodeIdBuilder::new(a).segment("from").build(),
            to: NodeIdBuilder::new(a).segment(to_seg).build(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(a.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: window,
            axes: hylla_test_support::fixtures::fixture_axes(),
        }
    }

    async fn seed_edges(store: &SqliteStorage, a: &ArtifactRef, edges: Vec<Edge>) {
        store
            .seed_raw(ChangeSet {
                position: hylla_test_support::fixtures::fixture_position(),
                scope: Scope::Artifact(a.clone()),
                evict_file_paths: Vec::new(),
                nodes: Vec::new(),
                edges,
            })
            .await
            .expect("seed edges");
    }

    /// W11-5c ruling 3: BOTH edge UNION arms of the band-ahead scan (edge
    /// `edit_start` AND edge `edit_end`) must flag an EDGE row stranded
    /// AHEAD of the artifact head. Head is band 1; a working edge OPEN at band 3
    /// exercises the `edit_start` arm (reconcile.rs edge-start UNION), and a
    /// committed edge CLOSED into band 5 exercises the `edit_end` arm (a
    /// "close-only" stranded band). Deleting EITHER edge arm drops its band from
    /// `bands_ahead` and fails this — the only edge-arm discriminator in the
    /// suite (M3: the fixture rework had lost it).
    #[tokio::test]
    async fn band_ahead_edge_rows_detected_on_both_endpoints() {
        let (store, a) = fresh().await;
        // Start arm: working edge minted at band 3, ahead of head 1.
        let open_ahead = located_edge(
            &a,
            "b",
            SnapshotWindow::open(Snapshot::working(3, 1).unwrap()),
        );
        // End arm: committed edge CLOSED into working band 5, ahead of head 1 —
        // distinct identity (a→c) so it never interacts with the open edge above.
        let closed_ahead = located_edge(
            &a,
            "c",
            SnapshotWindow::open(Snapshot::committed(1).unwrap())
                .close(Snapshot::working(5, 1).unwrap())
                .unwrap(),
        );
        seed_edges(&store, &a, vec![open_ahead, closed_ahead]).await;

        let report = store
            .reconcile_working_band(&a, 1)
            .await
            .expect("reconcile");
        assert_eq!(
            report.bands_ahead,
            vec![3, 5],
            "both edge endpoints flagged ahead of head 1"
        );
        assert!(
            !report.is_clean(),
            "band-ahead edge residue is not clean: {report:?}"
        );
    }

    /// MIGRATION-SAFETY LOCK: rows keyed at RAW sub-`SCALE` snapshots
    /// (`Snapshot::new(1..)`, still emitted by the MCP/fe-api ingest paths) are
    /// committed content, NOT GDD working residue — a bare `% SCALE != 0`
    /// modulo would wrongly delete/reopen them. The `>= SCALE` band guard must
    /// leave them fully untouched: an open raw row and a raw→raw history close
    /// both survive a sweep.
    #[tokio::test]
    async fn legacy_raw_sub_scale_rows_are_never_swept() {
        let (store, a) = fresh().await;
        // A raw open row at snapshot 1 (band 0, off-boundary), plus a raw
        // history row: seed at 1 then re-ingest same path at 2 → 1 closes at 2.
        seed(&store, &a, "raw", 1, "v0").await;
        store
            .apply(changeset(&a, located_node(&a, "raw", 2, "v1")))
            .await
            .expect("raw re-ingest closes v0 at 2");
        let id = id_of(&a, "raw");
        let before = row_counts(&store, &id).await;
        assert_eq!(
            before,
            (2, 1),
            "one closed raw history row + one open raw row"
        );

        let report = store
            .reconcile_working_band(&a, 0)
            .await
            .expect("reconcile");
        assert!(report.is_clean(), "raw rows must not be swept: {report:?}");
        assert_eq!(row_counts(&store, &id).await, before, "raw rows untouched");
    }

    /// A store with only committed rows sweeps nothing — the steady-state
    /// expectation, so reconcile never disturbs a clean graph.
    #[tokio::test]
    async fn clean_committed_graph_sweeps_nothing() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "keep",
            Snapshot::committed(1).unwrap().value(),
            "keep",
        )
        .await;

        let report = store
            .reconcile_working_band(&a, 1)
            .await
            .expect("reconcile");
        assert!(report.is_clean(), "clean graph: {report:?}");
        assert_eq!(
            row_counts(&store, &id_of(&a, "keep")).await,
            (1, 1),
            "row untouched"
        );
    }

    /// B0-FE-ABANDON (DL-72 ruling 1): a legacy band-0 RAW committed row
    /// (`Snapshot::new(7)`) first-edited then ABANDONED — the reopen predicate's
    /// complement arm (`edit_start < SCALE`) reopens the band-0 original, so
    /// committed HEAD is RESTORED (`committed_rows_reopened == 1`). Pre-fix the
    /// `% SCALE = 0`-only predicate never matched it → committed HEAD LOST.
    #[tokio::test]
    async fn b0_fe_abandon_reopens_band0_committed_head() {
        let (store, a) = fresh().await;
        seed(&store, &a, "n", 7, "legacy").await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "edited"),
                expected_snapshot: Snapshot::new(7),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("band-0 first edit");
        let id = id_of(&a, "n");
        assert_eq!(
            row_counts(&store, &id).await,
            (2, 1),
            "closed band-0 original + open working successor"
        );

        let ab = store.abandon_working_band(&a).await.expect("abandon");
        assert_eq!(
            ab.committed_rows_reopened, 1,
            "band-0 original reopened (pre-fix 0)"
        );
        assert_eq!(ab.nodes_removed, 1, "the working successor is discarded");

        // HEAD restored to the band-0 committed original.
        assert_eq!(
            row_counts(&store, &id).await,
            (1, 1),
            "band-0 committed HEAD restored"
        );
        let head = store
            .get_node(&Scope::Artifact(a.clone()), &id)
            .await
            .expect("head");
        assert_eq!(
            head.core.name.as_str(),
            "legacy",
            "pre-edit band-0 content is HEAD"
        );
        assert_eq!(
            head.version.version_start,
            Snapshot::new(7),
            "reopened at the band-0 snapshot"
        );
    }

    /// B0-FE-RECONCILE (DL-72 rulings 1 + 4): the same band-0 first-edit swept via
    /// reconcile at head band 0. The reopen complement restores committed HEAD,
    /// AND the band-ahead baseline `max(head, 1)` treats the successor's band 1 as
    /// NORMAL band-0-corpus session residue, NOT an anomaly (`bands_ahead` empty).
    #[tokio::test]
    async fn b0_fe_reconcile_reopens_band0_and_band1_is_not_ahead() {
        let (store, a) = fresh().await;
        seed(&store, &a, "n", 7, "legacy").await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "edited"),
                expected_snapshot: Snapshot::new(7),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("band-0 first edit");
        let id = id_of(&a, "n");

        let rc = store
            .reconcile_working_band(&a, 0)
            .await
            .expect("reconcile");
        assert_eq!(
            rc.committed_rows_reopened, 1,
            "band-0 original reopened (pre-fix 0)"
        );
        assert_eq!(rc.working_rows_removed, 1, "working successor swept");
        assert!(
            rc.bands_ahead.is_empty(),
            "band 1 over head 0 is normal band-0-corpus residue, not ahead: {rc:?}"
        );

        assert_eq!(
            row_counts(&store, &id).await,
            (1, 1),
            "band-0 committed HEAD restored"
        );
        let head = store
            .get_node(&Scope::Artifact(a.clone()), &id)
            .await
            .expect("head");
        assert_eq!(head.core.name.as_str(), "legacy");
    }

    /// DL-72 ruling 4 discriminator (item 4): a ratified band-0-corpus session (a
    /// plain `working(1,seq)` row over committed head band 0) is NOT a band-ahead
    /// anomaly — the baseline is `max(head_band, 1)`, so band 1 is not `>`
    /// baseline. Pre-fix (`> head_band` with head 0) flagged band 1, a FALSE
    /// anomaly on every band-0-corpus GDD session; a genuinely-ahead band 2 still
    /// flags.
    #[tokio::test]
    async fn band0_corpus_session_band1_is_not_flagged_ahead() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "w",
            Snapshot::working(1, 2).unwrap().value(),
            "session",
        )
        .await;

        let report = store
            .reconcile_working_band(&a, 0)
            .await
            .expect("reconcile");
        assert!(
            report.bands_ahead.is_empty(),
            "band 1 over head 0 is not ahead (pre-fix: [1]): {report:?}"
        );
        assert_eq!(report.working_rows_removed, 1, "the working row is swept");
        assert_eq!(
            report.committed_rows_reopened, 0,
            "no committed original to reopen"
        );
    }

    /// DL-70 ruling 4 discriminator (item 4): a committed row closed INTO a band
    /// AHEAD of head with NO open working successor (a "close-only" stranded
    /// band, e.g. the successor row was lost) is flagged via the `version_END`
    /// scan. Pre-fix `bands_ahead` scanned `edit_start` only, so this band
    /// had no `edit_start` residue and the reopen leg SILENTLY repaired its
    /// HEAD with an empty `bands_ahead`.
    #[tokio::test]
    async fn close_only_band_ahead_flagged_via_edit_end() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "c",
            Snapshot::committed(1).unwrap().value(),
            "v0",
        )
        .await;
        let id = id_of(&a, "c");
        // Construct a close-only crash residue: the committed(1) row closed INTO
        // band 3 (`working(3,1)`) with NO open working successor. Raw UPDATE — a
        // fixture of on-disk residue, not a behavioral mock.
        store
            .conn
            .execute(
                "UPDATE nodes SET edit_end = ?1 WHERE node_id = ?2",
                (Snapshot::working(3, 1).unwrap().value(), id.as_str()),
            )
            .await
            .expect("close into band 3");

        // Head is band 1; band 3 is stranded via version_END only.
        let report = store
            .reconcile_working_band(&a, 1)
            .await
            .expect("reconcile");
        assert_eq!(
            report.bands_ahead,
            vec![3],
            "close-only band 3 flagged via edit_end (pre-fix: empty)"
        );
        // The reopen leg still restores HEAD, but no longer SILENTLY: the
        // band-ahead signal surfaced it.
        assert_eq!(
            report.committed_rows_reopened, 1,
            "committed original reopened to HEAD"
        );
        assert!(!report.is_clean(), "a band-ahead residual is not clean");
        assert_eq!(
            row_counts(&store, &id).await,
            (1, 1),
            "committed HEAD restored, single open row"
        );
    }

    /// Builds the P8 crash-residue fixture for `id`: a stale mid-band first-edit
    /// close (`committed(1)` → `working(2,1)`, the reopen CANDIDATE) alongside
    /// LATER committed truth (`committed(2)` → `committed(3)`, i.e. the identity
    /// came back at c2 and was committed-DELETED at c3, absent at HEAD). Raw rows
    /// = a fixture of on-disk residue, never a behavioral mock.
    async fn seed_p8_residue(store: &SqliteStorage, a: &ArtifactRef, id: &NodeId) {
        let scope = Scope::Artifact(a.clone());
        let (sk, aid, br) = crate::scope_columns(&scope);
        for (vs, ve) in [
            (
                Snapshot::committed(1).unwrap().value(),
                Snapshot::working(2, 1).unwrap().value(),
            ),
            (
                Snapshot::committed(2).unwrap().value(),
                Snapshot::committed(3).unwrap().value(),
            ),
        ] {
            store
                .conn
                .execute(
                    "INSERT INTO nodes
                        (scope_kind, artifact_id, branch, node_id, kind, name,
                         edit_start, edit_end,
                         version_start, version_end, git_start, git_end, snapshot_start, snapshot_end, temporal_domain)
                     VALUES (?1, ?2, ?3, ?4, 'code.Function', 'del', ?5, ?6,
                             17, 9223372036854775807, 41, 9223372036854775807,
                             7, 9223372036854775807, 'corpus')",
                    (sk, aid, br, id.as_str(), vs, ve),
                )
                .await
                .expect("seed residue row");
        }
    }

    /// P8 (DL-73 ruling 3): reconcile must NOT resurrect a COMMITTED-DELETED
    /// identity. A stale mid-band first-edit close LOOKS reopenable, but the
    /// identity holds LATER committed truth (a committed close at c3), so the
    /// blanket reopen (pre-fix) would revive the deleted node at HEAD. The guard
    /// leaves the candidate CLOSED and surfaces it as a fail-loud anomaly.
    #[tokio::test]
    async fn p8_committed_deletion_not_resurrected_reconcile() {
        let (store, a) = fresh().await;
        let id = id_of(&a, "del");
        seed_p8_residue(&store, &a, &id).await;

        let rc = store
            .reconcile_working_band(&a, 1)
            .await
            .expect("reconcile");
        assert_eq!(
            rc.reopen_anomalies,
            vec![id.as_str().to_string()],
            "committed-deleted identity flagged, not resurrected"
        );
        assert_eq!(rc.committed_rows_reopened, 0, "no blind reopen (pre-fix 1)");
        assert_eq!(rc.working_rows_removed, 0, "no working rows to sweep");
        assert!(!rc.is_clean(), "an anomaly is not clean: {rc:?}");

        // `del` stays ABSENT at HEAD — both rows are still closed.
        let err = store
            .get_node(&Scope::Artifact(a.clone()), &id)
            .await
            .expect_err("still committed-deleted");
        assert!(matches!(err, crate::SqliteError::NodeNotFound { .. }));
        // The candidate row is UNCHANGED: still closed at working(2,1).
        let mut rows = store
            .conn
            .query(
                "SELECT edit_end FROM nodes WHERE node_id = ?1 AND edit_start = ?2",
                (id.as_str(), Snapshot::committed(1).unwrap().value()),
            )
            .await
            .expect("candidate query");
        let ve: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(
            ve,
            Snapshot::working(2, 1).unwrap().value(),
            "candidate left closed, never resurrected"
        );
    }

    /// P8 mirror for the explicit ABANDON path: the same guard + anomaly field
    /// (DL-73 ruling 3) — a committed-deleted identity is not resurrected on
    /// abandon either, and the anomaly surfaces in [`AbandonReport`].
    #[tokio::test]
    async fn p8_committed_deletion_not_resurrected_abandon() {
        let (store, a) = fresh().await;
        let id = id_of(&a, "del");
        seed_p8_residue(&store, &a, &id).await;

        let ab = store.abandon_working_band(&a).await.expect("abandon");
        assert_eq!(
            ab.reopen_anomalies,
            vec![id.as_str().to_string()],
            "committed-deleted identity flagged on abandon"
        );
        assert_eq!(ab.committed_rows_reopened, 0, "no blind reopen (pre-fix 1)");
        assert!(!ab.is_clean(), "an anomaly is not clean: {ab:?}");
        let err = store
            .get_node(&Scope::Artifact(a.clone()), &id)
            .await
            .expect_err("still committed-deleted");
        assert!(matches!(err, crate::SqliteError::NodeNotFound { .. }));
    }

    /// PROBE-R (DL-76 ruling 1, the executed silent-resurrection kill): a candidate
    /// closed into the working band off a RAW band-0 committed original, whose
    /// identity ALSO holds a LATER RAW committed deletion window (`[raw(5),raw(7))`,
    /// both endpoints `< SCALE`). Pre-fix the reopen-guard later-truth arms matched
    /// `% SCALE = 0` boundaries ONLY while the candidate arm accepted raw rows, so
    /// the later RAW deletion was INVISIBLE → reconcile silently RESURRECTED the
    /// committed-deleted identity (`reopened == 1`). The DL-72 r1 COMPLEMENT on the
    /// later arms (`% SCALE = 0 OR < SCALE`) makes the raw deletion block reopen and
    /// record the anomaly; the identity STAYS deleted. Public-API candidate (apply
    /// raw(1) → advance-Close first edit); the later window = a raw on-disk fixture.
    #[tokio::test]
    async fn probe_r_later_raw_deletion_blocks_reopen_reconcile() {
        let (store, a) = fresh().await;
        let id = id_of(&a, "del");
        // 1. apply raw(1) open — legit band-0 committed content (MCP/fe-api path).
        store
            .apply(changeset(&a, located_node(&a, "del", 1, "v0")))
            .await
            .expect("apply raw(1) open");
        // 2. advance-Close first edit: closes the raw(1) committed row into the
        //    working band at working(1,1) (session band max(head 0, 1) = 1), no
        //    successor — the reopen CANDIDATE `[1, working(1,1))`.
        store
            .advance_working_set(vec![hylla_storage::WorkingSetOp::Close(
                hylla_storage::WorkingClose {
                    scope: Scope::Artifact(a.clone()),
                    id: id.clone(),
                    expected_snapshot: Snapshot::new(1),
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                },
            )])
            .await
            .expect("first-edit close of the raw committed row");
        // 3. LATER RAW committed deletion `[raw(5), raw(7))` for the SAME identity
        //    (came back at raw(5), committed-deleted at raw(7)) — a raw on-disk
        //    fixture, never a behavioral mock.
        let scope = Scope::Artifact(a.clone());
        let (sk, aid, br) = crate::scope_columns(&scope);
        store
            .conn
            .execute(
                "INSERT INTO nodes
                    (scope_kind, artifact_id, branch, node_id, kind, name,
                     edit_start, edit_end,
                     version_start, version_end, git_start, git_end, snapshot_start, snapshot_end, temporal_domain)
                 VALUES (?1, ?2, ?3, ?4, 'code.Function', 'del', 5, 7,
                         17, 9223372036854775807, 41, 9223372036854775807,
                         7, 9223372036854775807, 'corpus')",
                (sk, aid, br, id.as_str()),
            )
            .await
            .expect("seed later raw deletion window");

        let rc = store
            .reconcile_working_band(&a, 1)
            .await
            .expect("reconcile");
        assert_eq!(
            rc.committed_rows_reopened, 0,
            "later raw deletion blocks reopen (pre-fix 1: silent resurrection)"
        );
        assert_eq!(
            rc.reopen_anomalies,
            vec![id.as_str().to_string()],
            "the blocked candidate is a fail-loud anomaly"
        );
        // Identity STAYS deleted: no open row at HEAD.
        let err = store
            .get_node(&scope, &id)
            .await
            .expect_err("still committed-deleted");
        assert!(matches!(err, crate::SqliteError::NodeNotFound { .. }));
        // The candidate row is UNCHANGED: still closed at working(1,1).
        let mut rows = store
            .conn
            .query(
                "SELECT edit_end FROM nodes WHERE node_id = ?1 AND edit_start = 1",
                [id.as_str()],
            )
            .await
            .expect("candidate query");
        let ve: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(
            ve,
            Snapshot::working(1, 1).unwrap().value(),
            "candidate left closed, never resurrected"
        );
    }

    /// `(total, open)` edge-row counts for the whole artifact scope.
    async fn edge_counts(store: &SqliteStorage, a: &ArtifactRef) -> (i64, i64) {
        let scope = Scope::Artifact(a.clone());
        let (sk, aid, br) = crate::scope_columns(&scope);
        let mut rows = store
            .conn
            .query(
                "SELECT COUNT(*), COUNT(*) FILTER (WHERE edit_end IS NULL) FROM edges
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
                (sk, aid, br),
            )
            .await
            .expect("edge count query");
        let row = rows.next().await.expect("row").expect("one row");
        (row.get(0).expect("total"), row.get(1).expect("open"))
    }

    /// DL-76 ruling 3 (reconcile leg): a committed incident EDGE a Structural-CAS+
    /// evict crash sweep closed INTO the working band (`edit_start` committed(1),
    /// `edit_end` working(1,1), no later truth) is REOPENED to HEAD, exactly like
    /// a node — the crash sweep no longer permanently ERASES edges. Pre-fix the edge
    /// leg had no reopen counterpart, so the edge stayed closed (absent at HEAD)
    /// while the node leg recovered (`committed_rows_reopened == 0`).
    #[tokio::test]
    async fn committed_edge_closed_into_working_band_is_reopened_reconcile() {
        let (store, a) = fresh().await;
        let edge = located_edge(
            &a,
            "b",
            SnapshotWindow::open(Snapshot::committed(1).unwrap())
                .close(Snapshot::working(1, 1).unwrap())
                .unwrap(),
        );
        seed_edges(&store, &a, vec![edge]).await;
        assert_eq!(
            edge_counts(&store, &a).await,
            (1, 0),
            "edge closed into the working band, absent at HEAD pre-sweep"
        );

        let report = store
            .reconcile_working_band(&a, 1)
            .await
            .expect("reconcile");
        assert_eq!(
            report.committed_rows_reopened, 1,
            "committed edge reopened (pre-fix 0: edge permanently erased)"
        );
        assert_eq!(
            report.working_rows_removed, 0,
            "the committed edge is not a working row — never deleted"
        );
        assert!(report.reopen_anomalies.is_empty(), "{report:?}");
        assert_eq!(
            edge_counts(&store, &a).await,
            (1, 1),
            "committed edge restored to HEAD (open again)"
        );
    }

    /// DL-76 ruling 3 (abandon mirror): the committed-EDGE reopen arm restores a
    /// crash-swept committed edge to HEAD on the explicit-discard path too.
    #[tokio::test]
    async fn committed_edge_closed_into_working_band_is_reopened_abandon() {
        let (store, a) = fresh().await;
        let edge = located_edge(
            &a,
            "b",
            SnapshotWindow::open(Snapshot::committed(1).unwrap())
                .close(Snapshot::working(1, 1).unwrap())
                .unwrap(),
        );
        seed_edges(&store, &a, vec![edge]).await;

        let ab = store.abandon_working_band(&a).await.expect("abandon");
        assert_eq!(
            ab.committed_rows_reopened, 1,
            "committed edge reopened on abandon (pre-fix 0)"
        );
        assert_eq!(
            ab.edges_removed, 0,
            "the committed edge is not a working row"
        );
        assert!(ab.reopen_anomalies.is_empty(), "{ab:?}");
        assert_eq!(
            edge_counts(&store, &a).await,
            (1, 1),
            "committed edge restored to HEAD (open again)"
        );
        crate::snapshot_time::assert_every_window_is_dated(&store).await;
    }

    /// F1 (close-the-class, adapter-local): `reconcile_working_band` is an
    /// ArtifactRef-keyed durable sweep outside any `ChangeSet::validate` path — an
    /// empty-field `r` must reject with the typed `SqliteError::Validation` BEFORE
    /// the `BEGIN IMMEDIATE` transaction opens, ZERO writes. The port double
    /// inherits the trait DEFAULT (empty report, no working band), so this key
    /// guard is exercised adapter-local, not through the shared contract suite.
    #[tokio::test]
    async fn reconcile_working_band_rejects_empty_scope_ref() {
        let (store, _a) = fresh().await;
        let bad = ArtifactRef {
            artifact_id: "".into(),
            branch: "main".into(),
        };
        let err = store
            .reconcile_working_band(&bad, 1)
            .await
            .expect_err("empty-field ref must reject before any transaction opens");
        assert!(
            matches!(
                err,
                crate::SqliteError::Validation(hylla_model::ChangeSetError::Node(
                    hylla_model::NodeError::InvalidScope(hylla_model::ModelError::EmptyArtifactId)
                ))
            ),
            "empty-key reconcile reject must be the typed InvalidScope(EmptyArtifactId), got {err:?}"
        );
    }

    /// F1 (close-the-class, adapter-local): `abandon_working_band` is an
    /// ArtifactRef-keyed durable discard outside any `ChangeSet::validate` path —
    /// an empty-field `r` must reject with the typed `SqliteError::Validation`
    /// BEFORE the `BEGIN IMMEDIATE` transaction opens, ZERO writes. The port double
    /// inherits the trait DEFAULT (`WorkingAdvanceUnsupported`), so this key guard
    /// is exercised adapter-local, not through the shared contract suite.
    #[tokio::test]
    async fn abandon_working_band_rejects_empty_scope_ref() {
        let (store, _a) = fresh().await;
        let bad = ArtifactRef {
            artifact_id: "".into(),
            branch: "main".into(),
        };
        let err = store
            .abandon_working_band(&bad)
            .await
            .expect_err("empty-field ref must reject before any transaction opens");
        assert!(
            matches!(
                err,
                crate::SqliteError::Validation(hylla_model::ChangeSetError::Node(
                    hylla_model::NodeError::InvalidScope(hylla_model::ModelError::EmptyArtifactId)
                ))
            ),
            "empty-key abandon reject must be the typed InvalidScope(EmptyArtifactId), got {err:?}"
        );
    }

    /// Every snapshot of the fixture scope with a `snapshots` row.
    async fn dated(store: &SqliteStorage) -> Vec<i64> {
        let mut rows = store
            .conn
            .query(
                "SELECT snapshot FROM snapshots WHERE artifact_id = ?1 ORDER BY snapshot",
                [artifact().artifact_id.as_str()],
            )
            .await
            .expect("dated");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push(row.get(0).expect("snapshot"));
        }
        out
    }

    /// Every snapshot a node or edge window of the fixture scope names, at
    /// either end.
    async fn named(store: &SqliteStorage) -> Vec<i64> {
        let mut rows = store
            .conn
            .query(
                "SELECT edit_start FROM nodes WHERE artifact_id = ?1
                 UNION SELECT edit_end FROM nodes
                     WHERE artifact_id = ?1 AND edit_end IS NOT NULL
                 UNION SELECT edit_start FROM edges WHERE artifact_id = ?1
                 UNION SELECT edit_end FROM edges
                     WHERE artifact_id = ?1 AND edit_end IS NOT NULL
                 ORDER BY 1",
                [artifact().artifact_id.as_str()],
            )
            .await
            .expect("named");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push(row.get(0).expect("snapshot"));
        }
        out
    }

    fn session_position_request() -> hylla_storage::IngestPositionRequest {
        hylla_storage::IngestPositionRequest {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            release: None,
            git: hylla_storage::IngestGit::Gitless,
        }
    }

    /// One published node and a two-edit GDD session over it; returns the
    /// session's working snapshots, each dated while the session is open.
    async fn session(store: &SqliteStorage, a: &ArtifactRef) -> Vec<i64> {
        let c1 = Snapshot::committed(1).unwrap();
        let position_request = session_position_request();
        let position = store
            .ingest_producer_state(a)
            .await
            .expect("initial producer state")
            .resolve(&position_request)
            .expect("initial ingest position")
            .position;
        let mut node = located_node(a, "edit", c1.value(), "v0");
        node.axes = hylla_model::AxisWindows::open(position).expect("initial ingest axes");
        let mut changes = changeset(a, node);
        changes.position = position;
        let request_digest = hylla_storage::IngestDigest::new("a".repeat(64)).unwrap();
        store
            .apply_ingest_candidate(hylla_storage::IngestCandidateApply {
                position_request,
                artifact: a.clone(),
                expected_base: None,
                expected_mutation_epoch: store
                    .artifact_mutation_epoch(a)
                    .await
                    .expect("initial mutation epoch"),
                candidate: c1,
                publication_mapping: None,
                request_digest: request_digest.clone(),
                write_digest: hylla_storage::IngestDigest::new("b".repeat(64)).unwrap(),
                changes,
                retained_summary_invalidations: Vec::new(),
                embeddings: Vec::new(),
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                receipt_seed: vec![1],
            })
            .await
            .expect("apply initial ingest");
        store
            .finalize_ingest_candidate(hylla_storage::IngestFinalize {
                artifact: a.clone(),
                candidate: c1,
                publication_mapping: None,
                request_digest,
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                result_receipt: vec![1],
                split_label: None,
                structural_only: false,
            })
            .await
            .expect("publish initial ingest");
        let first = store
            .advance_working(WorkingAdvance {
                node: located_node(a, "edit", 0, "v1"),
                expected_snapshot: c1,
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");
        let second = store
            .advance_working(WorkingAdvance {
                node: located_node(a, "edit", 0, "v2"),
                expected_snapshot: first.new_snapshot,
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("second edit");
        let working = vec![first.new_snapshot.value(), second.new_snapshot.value()];
        let scope = Scope::Artifact(a.clone());
        for snapshot in &working {
            assert!(
                store
                    .snapshot_time(&scope, Snapshot::new(*snapshot))
                    .await
                    .expect("read")
                    .is_some(),
                "working snapshot {snapshot} is dated while its session is open"
            );
        }
        working
    }

    /// Discarding a session, by abandon or by the crash sweep, leaves a time
    /// only for snapshots some window still names: the session's working
    /// snapshots answer "never made" again, and the committed one keeps its.
    #[tokio::test]
    async fn a_discarded_session_leaves_no_time_for_its_working_snapshots() {
        for sweep in ["abandon", "reconcile"] {
            let (store, a) = fresh().await;
            let working = session(&store, &a).await;
            if sweep == "abandon" {
                store.abandon_working_band(&a).await.expect("abandon");
            } else {
                store
                    .reconcile_working_band(&a, 1)
                    .await
                    .expect("reconcile");
            }
            let c1 = Snapshot::committed(1).unwrap().value();
            assert_eq!(named(&store).await, [c1], "{sweep}");
            assert_eq!(dated(&store).await, named(&store).await, "{sweep}");
            for snapshot in working {
                assert_eq!(
                    store
                        .snapshot_time(&Scope::Artifact(a.clone()), Snapshot::new(snapshot))
                        .await
                        .expect("read"),
                    None,
                    "{sweep}: {snapshot}"
                );
            }
        }
    }

    /// A promoted session leaves a time for the committed snapshot it became,
    /// dated when it was promoted, and none for the working snapshots no window
    /// names any more.
    #[tokio::test]
    async fn a_promoted_session_dates_its_committed_snapshot_and_drops_its_working_ones() {
        let (store, a) = fresh().await;
        let working = session(&store, &a).await;
        let report = store
            .promote_working(hylla_storage::PromoteWorking {
                position: store
                    .ingest_producer_state(&a)
                    .await
                    .expect("published producer state")
                    .resolve_edit(&session_position_request())
                    .expect("gitless edit publication position")
                    .position,
                artifact: a.clone(),
                band: 1,
                version: None,
                label: None,
                git_hash: None,
                source_git_hash: None,
            })
            .await
            .expect("promote");
        let (c1, c2) = (
            Snapshot::committed(1).unwrap().value(),
            report.committed_snapshot.value(),
        );
        assert_eq!(c2, Snapshot::committed(2).unwrap().value());
        assert_eq!(named(&store).await, [c1, c2]);
        assert_eq!(dated(&store).await, [c1, c2]);
        let scope = Scope::Artifact(a.clone());
        let promoted = store
            .snapshot_time(&scope, Snapshot::new(c2))
            .await
            .expect("read")
            .expect("the promoted snapshot is dated");
        assert!(!promoted.backfilled);
        for snapshot in working {
            assert_eq!(
                store
                    .snapshot_time(&scope, Snapshot::new(snapshot))
                    .await
                    .expect("read"),
                None,
                "{snapshot}"
            );
        }
        crate::snapshot_time::assert_every_window_is_dated(&store).await;
    }

    /// A promote commits one band: a working snapshot of another band that a
    /// window of the same scope still names keeps its time.
    #[tokio::test]
    async fn a_working_snapshot_still_named_keeps_its_time() {
        let (store, a) = fresh().await;
        let working = session(&store, &a).await;
        let stranded = Snapshot::working(3, 1).unwrap().value();
        seed(&store, &a, "stranded", stranded, "residue").await;
        let report = store
            .promote_working(hylla_storage::PromoteWorking {
                position: store
                    .ingest_producer_state(&a)
                    .await
                    .expect("published producer state")
                    .resolve_edit(&session_position_request())
                    .expect("gitless edit publication position")
                    .position,
                artifact: a.clone(),
                band: 1,
                version: None,
                label: None,
                git_hash: None,
                source_git_hash: None,
            })
            .await
            .expect("promote band 1");
        assert_eq!(report.other_working_bands, [3]);
        let scope = Scope::Artifact(a.clone());
        assert!(
            store
                .snapshot_time(&scope, Snapshot::new(stranded))
                .await
                .expect("read")
                .is_some(),
            "band 3's snapshot is still named, so it keeps its time"
        );
        for snapshot in working {
            assert_eq!(
                store
                    .snapshot_time(&scope, Snapshot::new(snapshot))
                    .await
                    .expect("read"),
                None,
                "{snapshot}"
            );
        }
        assert_eq!(dated(&store).await, named(&store).await);
    }
}
