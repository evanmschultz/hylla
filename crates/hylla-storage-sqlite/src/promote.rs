//! `SqliteStorage::promote_working` — the GDD commit primitive (F6/F7 ruling):
//! the THIRD write entrypoint that collapses a finished session's working band
//! `N` into durable committed band `N+1` in ONE atomic transaction.
//!
//! A GDD edit session accumulates its in-progress state in the working band via
//! [`crate::advance`] (open working rows at `working(N, seq)`, plus closed
//! residue from mid-session deletes). At `hylla_gdd_commit` time the whole band
//! is promoted at once:
//!
//! - OPEN working rows (`edit_start` strictly inside band `N`,
//!   `edit_end IS NULL`) RE-STAMP to `committed(N+1)` — the edits and
//!   session-created nodes become the new committed HEAD.
//! - CLOSED working residue (a `edit_start` inside band `N` whose window is
//!   closed) is DELETED — a create-then-delete / edit-then-delete node that
//!   never reached commit does not persist (SPEC: "uncommitted GDD-only states
//!   do not persist").
//! - PRE-SESSION CLOSES are RE-STAMPED FORWARD (DL-70 ruling 1, the HYLLA.md §1
//!   "pre-session rows close at (N+1)*SCALE" mandate): a committed row a
//!   first-edit closed INTO the band (`edit_start` on a committed boundary,
//!   `edit_end` a working snapshot in `(N*SCALE, (N+1)*SCALE)`) has its
//!   `edit_end` re-stamped to `committed(N+1)`. A legacy band-0 RAW committed
//!   original (`edit_start < SCALE`) is re-stamped too — the predicate is the
//!   COMPLEMENT of `is_gdd_working_band` on `edit_start` (`% SCALE == 0 OR
//!   < SCALE`, DL-72 ruling 1). The pre-edit node survives as durable history (so
//!   `as_of committed(N)` reads stay intact) but now closes at the committed
//!   boundary, NOT mid-band — otherwise reconcile/abandon's reopen predicate
//!   (the same complement + `edit_end` working) would match it and RESURRECT
//!   the pre-edit original after a clean promote.
//! - The write-once `snapshot_versions` mapping is recorded at `committed(N+1)`.
//!
//! All-or-nothing: every step runs under ONE `IMMEDIATE` transaction, so a
//! double-commit (the mapping key already exists) or any backend failure rolls
//! the whole thing back with ZERO writes. The write-once mapping IS the
//! double-commit guard — a second promote of the same band is a typed
//! [`SqliteError::SnapshotVersionConflict`], never a silent re-open of the
//! retired band.
//!
//! Both `nodes` AND `edges` carry a working band (D3s-1a wired mint-only
//! `EdgeOpen`/`EdgeClose` legs via [`crate::advance`]), so promotion re-stamps
//! and drops residue on BOTH tables in the SAME transaction. Edges are
//! mint-only (D3s-1a): an edge working row's `edit_start` is ALWAYS inside
//! band `N` (no committed edge is ever closed INTO the band, unlike a node's
//! first-edit), so the pre-session-close re-stamp matches ZERO edge rows today —
//! it is mirrored on the edge table for symmetry with the node leg (the DL-70
//! ruling-1 "nodes AND edges" mandate) and to close the class by construction if
//! edge first-edit closes ever land.
//! [`PromoteReport::rows_promoted`]/[`residue_deleted`](PromoteReport::residue_deleted)
//! count rows across BOTH tables (the port type is scope-shared and int-domain;
//! a per-table split would need a new field on that shared type).

use hylla_model::{ChangeSetError, NodeError, NodeId, Snapshot};
use hylla_storage::{PromoteReport, PromoteWorking};
use rusqlite::TransactionBehavior;

use crate::{
    SqliteError, SqliteStorage,
    artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint},
    conn::{returned_node_ids, returned_rows},
    scope_columns,
};

impl SqliteStorage {
    /// Promotes GDD working band `N` (`req.band`) to committed band `N+1`
    /// atomically. See the module doc and
    /// [`hylla_storage::Storage::promote_working`] for the re-stamp / delete /
    /// record contract this satisfies.
    ///
    /// `committed(N+1)` is derived through the domain model
    /// ([`Snapshot::committed`] on `band + 1`, both `checked_`), so a top-band
    /// overflow is a typed [`SqliteError::Snapshot`], never a wrapped `i64`.
    /// The working-band open interval is `(N*SCALE, (N+1)*SCALE)` exclusive at
    /// both ends: it excludes `committed(N)` itself (so a closed committed-band
    /// history row is untouched) and every committed band `≠ N`.
    ///
    /// # Errors
    /// - [`SqliteError::SnapshotVersionConflict`] if band `N+1`'s mapping row
    ///   already exists (double-commit) — the `ON CONFLICT DO NOTHING` insert
    ///   affects zero rows and the transaction drops with zero writes — OR if
    ///   committed(N+1) is not STRICTLY forward of the artifact's committed HEAD
    ///   band (DL-72 ruling 2 forward guard: a non-forward promote would rewrite
    ///   existing committed truth; zero writes, same typed variant).
    /// - [`SqliteError::PromoteBandLeapfrog`] if `req.band` is AHEAD of the
    ///   current session band `max(head_band, 1)` (DL-73 ruling 2, session-band
    ///   authority on the promote door): a band above the session mints no rows
    ///   yet would record a phantom `committed(N+1)` mapping that bricks head.
    ///   Zero writes (rejected before the mapping insert).
    /// - [`SqliteError::PromoteBandInvalid`] if `req.band < 1` (not a real GDD
    ///   working band; DL-70 ruling 2).
    /// - [`SqliteError::Snapshot`] on `committed(N+1)` band overflow.
    /// - [`SqliteError::Backend`] on a SQLite driver failure — the transaction
    ///   drops uncommitted.
    pub async fn promote_working(&self, req: PromoteWorking) -> Result<PromoteReport, SqliteError> {
        // F1 (close-the-class): a durable ArtifactRef-keyed write that NEVER
        // crosses `ChangeSet::validate`. An empty-field `req.artifact` (pub-field /
        // serde bypass of `ArtifactRef::new`) would mint a phantom
        // `snapshot_versions` mapping + re-stamp keyed on `("", branch)`. Validate
        // the key FIRST through the SAME typed validation path the ChangeSet write
        // boundary uses (carries the `ModelError` `new` returns), ZERO writes —
        // never a string-matched reject.
        req.artifact.validate().map_err(|e| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;

        req.position.validate()?;

        // DL-70 ruling 2: only a real GDD working band (N >= 1) can be promoted.
        // Band 0 addresses the legacy RAW committed content (values `1..SCALE`),
        // band < 0 is nonsense; either would make the `(N*SCALE, (N+1)*SCALE)`
        // re-stamp interval below select COMMITTED rows and re-stamp them as if
        // they were working edits (executed band-0/band=-1 probes). Reuse the
        // DL-69 single-source working-band predicate on the band's FIRST working
        // value so this guard and apply/advance/reconcile share ONE definition
        // of a working band — a value in band N is working iff N >= 1.
        if !Snapshot::working(req.band, 1).is_ok_and(crate::apply::is_gdd_working_band) {
            return Err(SqliteError::PromoteBandInvalid { band: req.band });
        }

        // Derive the target committed band through the domain model so a
        // top-band overflow is a typed error, never a silent i64 wrap. `band`
        // is the WORKING band N; the commit lands at committed(N+1).
        let next_band = req
            .band
            .checked_add(1)
            .ok_or(hylla_model::ModelError::SnapshotBandOverflow { band: req.band })?;
        let committed_snapshot = Snapshot::committed(next_band)?;
        let band_scale = req
            .band
            .checked_mul(Snapshot::SCALE)
            .ok_or(hylla_model::ModelError::SnapshotBandOverflow { band: req.band })?;
        let next_scale = committed_snapshot.value();

        self.conn
            .with_conn(move |conn| {
                let scope = hylla_model::Scope::Artifact(req.artifact.clone());
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);

                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                reject_applied_checkpoint(&tx, &req.artifact, "promote_working")?;
                validate_publication_position(&tx, &req)?;

                // FORWARD GUARD (DL-72 ruling 2): the resulting committed(N+1) MUST be
                // STRICTLY forward of the artifact's committed HEAD band. Promoting band
                // `N` when HEAD already sits at `>= N+1` (a foreign/earlier ingest at
                // committed(N+1), or a mis-sequenced second promote) would RETROACTIVELY
                // REWRITE existing committed truth at `At(committed(N+1))` — the executed
                // MIXED-BAND rewrite (the write-once mapping guards only promote-created
                // mappings, so an ingested committed(N+1) with no mapping row slips past
                // it). Read HEAD from the SAME session-band source `advance` uses so the
                // two never diverge. A non-forward promote is a typed zero-write reject;
                // reusing [`SqliteError::SnapshotVersionConflict`] at committed(N+1) (the
                // promote-level typed variant, mapping to the port's same variant) rather
                // than minting a new error variant — committed(N+1) is already occupied
                // committed truth, the exact shape that variant names (DL-70/71 reuse
                // discipline, no sibling-lane error.rs churn).
                let head_band = crate::advance::artifact_head_committed_band(
                    &tx,
                    scope_kind,
                    artifact_id,
                    branch,
                )?;
                if next_band <= head_band {
                    return Err(SqliteError::SnapshotVersionConflict {
                        artifact: req.artifact.clone(),
                        snapshot: committed_snapshot.value(),
                    });
                }

                // LEAPFROG GUARD (DL-73 ruling 2 session-band authority, extended to the
                // promote door): the promoted working band `req.band` MUST equal the
                // CURRENT session band `max(head_band, 1)` — the ONLY band advance/
                // apply_cas mint working rows into (mint-door authority). The backward
                // guard above rejects `req.band < session_band` (target committed truth
                // occupied → SnapshotVersionConflict); THIS rejects `req.band >
                // session_band`: a band AHEAD of the session (e.g. `promote(100)` over
                // head `1`, or `promote(head+1)` before head advances) whose working
                // rows can NEVER legally exist. Such a promote re-stamps/deletes ZERO
                // rows yet its `snapshot_versions` INSERT below would record a phantom
                // mapping at `committed(N+1)`, advancing head to a band no session ever
                // filled and permanently BRICKING the artifact — every subsequent
                // `max(head,1)+1` promote then lands at/below the phantom head and
                // conflicts forever (executed sol-d3s-1 shape: promote(band=100) over
                // head 1 committed empty, head becomes 101). Typed zero-write reject
                // BEFORE the mapping insert; distinct variant (NOT SnapshotVersion
                // conflict — nothing is occupied here, the band is simply un-mintable).
                // `band < 1` is already dead at the working-band guard above, so the
                // legal band is EXACTLY `session_band`.
                let session_band = head_band.max(1);
                if req.band > session_band {
                    return Err(SqliteError::PromoteBandLeapfrog {
                        band: req.band,
                        session_band,
                    });
                }

                // INJECTIVE hash->ordinal INVARIANT (structural, DL-82(3) write-once): a
                // git commit hash maps to AT MOST ONE committed snapshot per (artifact,
                // branch). The trigger class this guards: a net-no-op GDD session
                // (edit-then-revert) whose git leg REUSED HEAD's already-mapped hash —
                // the `(artifact, branch, snapshot)` ON CONFLICT below would NOT catch it
                // (its target band N+1 is fresh), so ONE commit would silently map to TWO
                // ordinals, masking `as_of git_hash` first-match resolution. Reject LOUD
                // BEFORE the INSERT (the first write in this txn ⇒ zero writes); the
                // storage boundary owns this for EVERY caller, distinct from the orphan-
                // RETRY path whose reused hash is NOT yet mapped. Never string-matches a
                // driver constraint — an explicit typed pre-read.
                if let Some(hash) = req.git_hash.as_deref() {
                    let mut existing_stmt = tx.prepare(
                        "SELECT snapshot FROM snapshot_versions
                      WHERE artifact_id = ?1 AND branch = ?2 AND git_hash = ?3 LIMIT 1",
                    )?;
                    let mut existing = existing_stmt.query((artifact_id, branch, hash))?;
                    if let Some(row) = existing.next()? {
                        let existing_snapshot: i64 = row.get(0)?;
                        return Err(SqliteError::DuplicateGitHash {
                            artifact: req.artifact.clone(),
                            git_hash: hash.to_string(),
                            existing_snapshot,
                        });
                    }
                }

                validate_publication_windows(
                    &tx,
                    scope_kind,
                    artifact_id,
                    branch,
                    band_scale,
                    next_scale,
                    req.position,
                )?;

                // Write-once mapping FIRST (fail-fast on double-commit): an
                // `ON CONFLICT DO NOTHING` insert affecting zero rows means band N+1
                // was already committed ⇒ typed conflict, and returning here drops the
                // transaction so the re-stamp/delete below never run (zero writes).
                // Never string-matches a driver constraint error — the exact
                // substring-detection anti-pattern this adapter family kills.
                // One Option drives both `version` + `scheme` (DL-25 NULL-pairing by
                // construction): the scheme-bearing stamp's value + scheme are bound
                // together, so a value-without-scheme promote row is unrepresentable.
                let version = req.version.as_ref().map(|s| s.value);
                let scheme = req.version.as_ref().map(|s| s.scheme.as_str());
                let recorded = returned_rows(
                    &tx,
                    "INSERT INTO snapshot_versions
                    (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(artifact_id, branch, snapshot) DO NOTHING
                 RETURNING snapshot",
                    (
                        artifact_id,
                        branch,
                        committed_snapshot.value(),
                        version,
                        scheme,
                        req.label.as_deref(),
                        req.git_hash.as_deref(),
                    ),
                )?;
                if recorded == 0 {
                    return Err(SqliteError::SnapshotVersionConflict {
                        artifact: req.artifact.clone(),
                        snapshot: committed_snapshot.value(),
                    });
                }

                // DL-70 ruling 7: a promote commits exactly ONE band, so any OTHER live
                // working band co-resident in the graph is a concurrent/abandoned GDD
                // session's residue. Surface it (never silently promote or sweep it) so
                // a multi-band situation is a LOUD signal, not a silent partial commit.
                // Distinct working bands (from EITHER endpoint, nodes AND edges) other
                // than `req.band`, collected in-txn before the re-stamp mutates band N.
                // Band N's own rows all key on band N (`edit_start`/`edit_end /
                // SCALE == req.band`) and are excluded by `band != ?5`.
                let mut other_working_bands = Vec::new();
                {
                    let mut stmt = tx.prepare(
                        "SELECT DISTINCT band FROM (
                         SELECT edit_start / ?1 AS band FROM nodes
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND edit_start >= ?1 AND edit_start % ?1 != 0
                         UNION
                         SELECT edit_start / ?1 AS band FROM edges
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND edit_start >= ?1 AND edit_start % ?1 != 0
                         UNION
                         SELECT edit_end / ?1 AS band FROM nodes
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND edit_end IS NOT NULL
                            AND edit_end >= ?1 AND edit_end % ?1 != 0
                         UNION
                         SELECT edit_end / ?1 AS band FROM edges
                          WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                            AND edit_end IS NOT NULL
                            AND edit_end >= ?1 AND edit_end % ?1 != 0
                     )
                     WHERE band != ?5
                     ORDER BY band",
                    )?;
                    let mut rows =
                        stmt.query((Snapshot::SCALE, scope_kind, artifact_id, branch, req.band))?;
                    while let Some(row) = rows.next()? {
                        other_working_bands.push(row.get::<_, i64>(0)?);
                    }
                }

                // RE-STAMP open working rows of band N to committed(N+1). The
                // `edit_start > band_scale AND < next_scale` interval selects exactly
                // the working seqs `1..SCALE` and excludes committed(N) (= band_scale),
                // so a closed committed history row is never touched. No PK collision:
                // band N+1 is a fresh committed band with no prior row.
                let promoted_ids = returned_node_ids(
                    &tx,
                    "UPDATE nodes SET edit_start = ?1, temporal_domain = ?10,
                     version_start = ?7, version_end = 9223372036854775807,
                     git_start = ?8, git_end = 9223372036854775807,
                     snapshot_start = ?9, snapshot_end = 9223372036854775807
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND edit_start > ?5 AND edit_start < ?6
                   AND edit_end IS NULL
                 RETURNING node_id",
                    (
                        next_scale,
                        scope_kind,
                        artifact_id,
                        branch,
                        band_scale,
                        next_scale,
                        req.position.release.value,
                        req.position.git.unwrap_or(0),
                        req.position.snapshot.value(),
                        crate::temporal::domain(req.position.into()),
                    ),
                )?;
                let rows_promoted = promoted_ids.len() as u64;

                // RE-STAMP pre-session CLOSES forward (DL-70 ruling 1 — THE mandate;
                // DL-72 ruling 1 band-0 extension): a committed row a first-edit closed
                // INTO band N has `edit_start` on a committed boundary (`% SCALE == 0`)
                // OR is a legacy band-0 RAW committed value (`< SCALE`, e.g. `new(7)`) —
                // the COMPLEMENT of `is_gdd_working_band` on `edit_start`, so a band-0
                // original's close is re-stamped too (pre-fix the `% SCALE = 0`-only
                // predicate left it mid-band and reconcile/abandon RESURRECTED it, the
                // executed B1 BLOCKER). Its `edit_end` is a working snapshot strictly
                // inside `(band_scale, next_scale)` — the `> band_scale` guard keeps
                // legacy raw sub-`SCALE` window closes (`edit_end < SCALE`) safe.
                // HYLLA.md §1: on
                // commit those pre-session rows "close at (N+1)*SCALE". Re-stamping
                // `edit_end` forward to `next_scale` (committed(N+1)) is load-bearing:
                // otherwise the row stays closed MID-BAND and reconcile/abandon's reopen
                // predicate (`edit_start % SCALE = 0 AND edit_end` working) matches
                // it and RESURRECTS the pre-edit original (executed clean-promote ->
                // abandon reopened=1 BLOCKER). After this a clean promote leaves ZERO
                // rows matching that predicate, so the reopen leg is decidable. The
                // interval is exclusive at both ends: `edit_end = band_scale`
                // (committed(N) history) and `= next_scale` (already forward) are
                // untouched; no committed boundary lies strictly inside, so only working
                // closes match. Distinct from the open re-stamp (those are HEAD, counted
                // in `rows_promoted`); these stay closed history, not re-counted there —
                // instead the rowcount is surfaced as `restamped_closes` (DL-71 ruling 3)
                // so the mandate mutation is auditable, never silent.
                let restamped_ids = returned_node_ids(
                    &tx,
                    "UPDATE nodes SET edit_end = ?1,
                     version_end = ?7, git_end = ?8, snapshot_end = ?9
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND (edit_start % ?6 = 0 OR edit_start < ?6)
                   AND edit_end > ?5 AND edit_end < ?1
                 RETURNING node_id",
                    (
                        next_scale,
                        scope_kind,
                        artifact_id,
                        branch,
                        band_scale,
                        Snapshot::SCALE,
                        req.position.release.value,
                        req.position.git.unwrap_or(0),
                        req.position.snapshot.value(),
                    ),
                )?;
                let restamped_node_closes = restamped_ids.len() as u64;

                // DELETE closed working residue of band N (mid-session create/edit-
                // then-delete states that never commit). The re-stamped rows are now at
                // `edit_start = next_scale` (NOT < next_scale) and open, so they can
                // never match this closed-row delete.
                let residue_ids = returned_node_ids(
                    &tx,
                    "DELETE FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND edit_start > ?4 AND edit_start < ?5
                   AND edit_end IS NOT NULL
                 RETURNING node_id",
                    (scope_kind, artifact_id, branch, band_scale, next_scale),
                )?;
                let residue_deleted = residue_ids.len() as u64;

                // Retirement is an invariant of the committed transaction, and this is
                // the SECOND wiring of the single sweep — never a promote-local copy.
                // A session DELETE leaves the identity with no open `nodes` row while
                // `top_k` filters the EMBEDDING window, so without this the vector
                // survives at HEAD.
                //
                // Placed AFTER every node leg deliberately: the sweep reads each
                // orphan's endpoint off the node window that bounds it, and the
                // pre-session close re-stamp above is what moves that endpoint from a
                // GDD working value to `committed(N+1)`. Run earlier, the bounding close
                // is still working-band and the sweep DEFERS the row to the overlay
                // lifecycle instead of retiring it. Same txn, so the retirement rolls
                // back with the promotion.
                //
                // Reads every identity the three node legs above moved: the
                // re-stamped closes are the windows this promotion closes, and the
                // re-stamped opens and deleted residue are the rest of what it
                // changed, so no row of the band escapes the sweep's refusals.
                let changed_ids: Vec<NodeId> = promoted_ids
                    .into_iter()
                    .chain(restamped_ids)
                    .chain(residue_ids)
                    .collect();
                crate::vector::sweep_orphan_embedding_windows(
                    &tx,
                    scope_kind,
                    artifact_id,
                    branch,
                    &changed_ids,
                )?;

                // EDGE leg, SAME txn (D3s-2): re-stamp OPEN working edge rows of band N
                // to committed(N+1) — mint-only, so an edge working row's edit_start
                // is always inside `(band_scale, next_scale)` and never a committed
                // boundary; no PK collision (band N+1 is fresh). The re-stamped rows
                // then sit at `next_scale` (open), never matching the closed-residue
                // delete below.
                let edge_rows_promoted = returned_rows(
                    &tx,
                    "UPDATE edges SET edit_start = ?1, temporal_domain = ?10,
                     version_start = ?7, version_end = 9223372036854775807,
                     git_start = ?8, git_end = 9223372036854775807,
                     snapshot_start = ?9, snapshot_end = 9223372036854775807
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND edit_start > ?5 AND edit_start < ?6
                   AND edit_end IS NULL
                 RETURNING 1",
                    (
                        next_scale,
                        scope_kind,
                        artifact_id,
                        branch,
                        band_scale,
                        next_scale,
                        req.position.release.value,
                        req.position.git.unwrap_or(0),
                        req.position.snapshot.value(),
                        crate::temporal::domain(req.position.into()),
                    ),
                )?;

                // RE-STAMP pre-session edge CLOSES forward, mirroring the node leg (the
                // DL-70 ruling 1 mandate is "nodes AND edges"). Edges are mint-only
                // TODAY (D3s-1a): no committed edge is ever closed INTO the band, so
                // this matches ZERO rows now. It is retained for symmetry with the node
                // leg and to close the class by construction when edge first-edit closes
                // land — the reopen predicate must never find a mid-band edge close. Its
                // rowcount (0 today) folds into `restamped_closes` alongside the node leg.
                let restamped_edge_closes = returned_rows(
                    &tx,
                    "UPDATE edges SET edit_end = ?1,
                     version_end = ?7, git_end = ?8, snapshot_end = ?9
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND (edit_start % ?6 = 0 OR edit_start < ?6)
                   AND edit_end > ?5 AND edit_end < ?1
                 RETURNING 1",
                    (
                        next_scale,
                        scope_kind,
                        artifact_id,
                        branch,
                        band_scale,
                        Snapshot::SCALE,
                        req.position.release.value,
                        req.position.git.unwrap_or(0),
                        req.position.snapshot.value(),
                    ),
                )?;

                // DELETE CLOSED working edge residue of band N (a mid-session
                // create-then-delete relationship that never commits).
                let edge_residue_deleted = returned_rows(
                    &tx,
                    "DELETE FROM edges
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND edit_start > ?4 AND edit_start < ?5
                   AND edit_end IS NOT NULL
                 RETURNING 1",
                    (scope_kind, artifact_id, branch, band_scale, next_scale),
                )?;

                // After every window leg: no row names band N's working snapshots
                // now, while committed(N+1) was dated by the re-stamp itself.
                crate::snapshot_time::forget_unnamed_working_snapshots(
                    &tx,
                    scope_kind,
                    artifact_id,
                    branch,
                )?;

                // HEAD-BAND UNIFY (DL-79, ratified fork A = column-advance-in-promote-txn):
                // advance the `artifacts.latest_version` bookkeeping column to
                // `committed(N+1)` INSIDE this SAME promote transaction. There are TWO
                // head-band signals and pre-fix a promote moved only ONE of them:
                // - `latest_version` (this column) = MCP `next_working`'s band-PREDICTION
                //   source (`gdd.rs::artifact_head_band` → `latest_version.band()`);
                // - the DERIVED `artifact_head_committed_band` (nodes/edges/mapping arms,
                //   [`crate::advance`]) = storage's band-ENFORCEMENT source (the
                //   `advance_working` session-band guard, advance.rs).
                // Promote already moves the DERIVED head (mapping arm + open re-stamps)
                // but NEVER touched this column, so post-promote the two DIVERGED: the
                // next session's `next_working` predicted the RETIRED band `N` while
                // `advance_working` enforced `N+1` → `SessionBandMismatch` brick. Advancing
                // the column here re-unifies them by construction — no post-promote read
                // can see a stale band.
                //
                // Monotone-safe as a SECOND writer (mirrors
                // [`SqliteStorage::advance_artifact_latest_version`]'s band-`CASE`,
                // artifact.rs): the `ON CONFLICT` takes `committed(N+1)` ONLY when its
                // committed BAND strictly exceeds the stored head's band (division by
                // `SCALE`, not a raw-value `MAX`), so a concurrent structural ingest that
                // already raised the column to a HIGHER committed band is NEVER regressed.
                // `committed(N+1)` is strictly forward of `head_band` (the forward guard
                // above), so this is always a real advance for the promote's own head; and
                // it is a committed `SCALE` boundary, so it can never seed a phantom
                // working-band column value (the residue `reconcile_working_band` sweeps).
                // The `INSERT` seeds the row (`display_name = artifact_id`) when the promote
                // is the FIRST write to the `artifacts` table (a GDD-only corpus with no
                // prior ingest upsert). Same-txn: a rolled-back promote (double-commit /
                // non-forward reject, both BEFORE this line) leaves the column UNADVANCED.
                tx.execute(
                    "INSERT INTO artifacts (artifact_id, branch, display_name, latest_version)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(artifact_id, branch) DO UPDATE SET
                 latest_version = CASE
                     WHEN excluded.latest_version / ?5 > latest_version / ?5
                     THEN excluded.latest_version
                     ELSE latest_version
                 END",
                    (
                        artifact_id,
                        branch,
                        artifact_id,
                        next_scale,
                        Snapshot::SCALE,
                    ),
                )?;

                crate::temporal::record_committed_head_position(
                    &tx,
                    &req.artifact,
                    committed_snapshot,
                    req.position,
                )?;
                bump_mutation_epoch(&tx, &req.artifact)?;
                tx.commit()?;
                Ok(PromoteReport {
                    committed_snapshot,
                    // NO SILENT CAP: node + edge counts are folded into the shared,
                    // int-domain [`PromoteReport`] fields (a per-table split would need
                    // a new field on that cross-crate port type); both tables' rows are
                    // reported, never dropped.
                    rows_promoted: rows_promoted + edge_rows_promoted,
                    residue_deleted: residue_deleted + edge_residue_deleted,
                    // DL-70 ruling 7: any OTHER live working band co-resident at commit
                    // time, ascending + deduped — never silently promoted/swept.
                    other_working_bands,
                    // DL-71 ruling 3: node + edge pre-session close re-stamps (the W11-1
                    // BLOCKER-fix mandate mutation) surfaced so it is auditable, never
                    // silent. Edge leg is 0 today (edges mint-only, D3s-1a).
                    restamped_closes: restamped_node_closes + restamped_edge_closes,
                })
            })
            .await
    }
}

/// An edit publication cannot allocate or guess a full-ingest coordinate.
fn validate_publication_position(
    tx: &rusqlite::Connection,
    req: &PromoteWorking,
) -> Result<(), SqliteError> {
    let state = crate::temporal::producer_state(tx, &req.artifact)?;
    let hylla_storage::IngestProducerState::Published(prior) = &state else {
        return Err(hylla_storage::IngestPositionError::MissingRequired(
            "published full-ingest provenance",
        )
        .into());
    };
    if req.git_hash.is_some() && req.source_git_hash.is_some() {
        return Err(hylla_storage::IngestPositionError::CandidateConflict.into());
    }
    let git = match (
        req.git_hash.as_ref().or(req.source_git_hash.as_ref()),
        req.position.git,
    ) {
        (Some(hash), Some(ordinal)) => hylla_storage::IngestGit::Tip {
            hash: hash.clone(),
            ordinal,
        },
        (None, None) => hylla_storage::IngestGit::Gitless,
        _ => return Err(hylla_storage::IngestPositionError::GitAvailabilityChanged.into()),
    };
    if req.source_git_hash.is_some() {
        // A source tip is evidence, not a new mapping. Check its exact committed
        // ordinal; knowing only a hash or only the latest full-ingest clock is not enough.
        let mut proven = prior.git == git;
        if !proven {
            let mut stmt = tx.prepare(
                "SELECT snapshot FROM snapshot_versions
                 WHERE artifact_id = ?1 AND branch = ?2 AND git_hash = ?3",
            )?;
            let mut rows = stmt.query((
                req.artifact.artifact_id.as_str(),
                req.artifact.branch.as_str(),
                req.source_git_hash.as_deref(),
            ))?;
            while let Some(row) = rows.next()? {
                let head = Snapshot::new(row.get(0)?);
                let position = crate::temporal::committed_head_position(tx, &req.artifact, head)?;
                if position.git == req.position.git {
                    proven = true;
                    break;
                }
            }
        }
        if !proven {
            return Err(hylla_storage::IngestPositionError::CandidateConflict.into());
        }
    }
    let release = match &req.version {
        Some(stamp) if stamp.scheme == hylla_model::VersionScheme::GitOrdinal => {
            if req.position.git != Some(stamp.value) {
                return Err(hylla_storage::IngestPositionError::CandidateConflict.into());
            }
            None
        }
        Some(stamp) => {
            let expected_scheme = match prior.position.release.scheme {
                hylla_model::ReleaseAxisScheme::SemverBitpack => "semver_bitpack",
                hylla_model::ReleaseAxisScheme::ReleaseDraft => "release_draft",
            };
            if stamp.scheme.as_str() != expected_scheme {
                return Err(hylla_storage::IngestPositionError::SchemeMismatch.into());
            }
            Some(match prior.position.release.scheme {
                hylla_model::ReleaseAxisScheme::SemverBitpack => stamp.value,
                hylla_model::ReleaseAxisScheme::ReleaseDraft => {
                    let (release, minor, draft) =
                        hylla_model::Version::from_raw(stamp.value).components();
                    if minor != 0 || draft != 0 {
                        return Err(hylla_model::TemporalError::InvalidReleaseDraft.into());
                    }
                    i64::from(release)
                }
            })
        }
        None => None,
    };
    let expected = state.resolve_edit(&hylla_storage::IngestPositionRequest {
        scheme: prior.position.release.scheme,
        release,
        git,
    })?;
    if expected.position != req.position {
        return Err(hylla_storage::IngestPositionError::CandidateConflict.into());
    }
    Ok(())
}

/// Publication validates durable windows before any edit-clock restamp can hide them.
fn validate_publication_windows(
    tx: &rusqlite::Connection,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    band_scale: i64,
    next_scale: i64,
    position: hylla_model::IngestPosition,
) -> Result<(), SqliteError> {
    for table in ["nodes", "edges"] {
        let prior: Option<i64> = tx.query_row(
            &format!(
                "SELECT MAX(snapshot_start) FROM {table}
                      WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                        AND (edit_start % ?4 = 0 OR edit_start < ?4)"
            ),
            (scope_kind, artifact_id, branch, Snapshot::SCALE),
            |row| row.get(0),
        )?;
        if let Some(prior) = prior
            && position.snapshot.value() < prior
        {
            return Err(hylla_model::TemporalError::Backward {
                axis: hylla_model::TemporalAxis::Snapshot,
                prior,
                next: position.snapshot.value(),
            }
            .into());
        }
        let mut stmt = tx.prepare(&format!(
            "SELECT version_start, version_end, git_start, git_end,
                    snapshot_start, snapshot_end FROM {table}
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
               AND ((edit_start > ?4 AND edit_start < ?5 AND edit_end IS NULL)
                 OR ((edit_start % ?6 = 0 OR edit_start < ?6)
                   AND edit_end > ?4 AND edit_end < ?5))"
        ))?;
        let mut rows = stmt.query((
            scope_kind,
            artifact_id,
            branch,
            band_scale,
            next_scale,
            Snapshot::SCALE,
        ))?;
        while let Some(row) = rows.next()? {
            crate::temporal::row_windows(row, 0)?.close(position, position.git.is_some())?;
        }
    }
    Ok(())
}

/// A GDD publication edits a published full ingest. Fixture rows carry
/// [`hylla_test_support::fixtures::fixture_position`]'s axes, so its provenance is
/// what these tests publish, and every promotion's coordinates are resolved from
/// it the way [`validate_publication_position`] resolves them.
#[cfg(test)]
pub(crate) mod fixture {
    use std::sync::atomic::{AtomicI64, Ordering};

    use hylla_model::ArtifactRef;
    use hylla_storage::{
        IngestGit, IngestPositionRequest, IngestProducerState, IngestProvenance, PromoteWorking,
    };

    use crate::SqliteStorage;

    /// The git tip the fixture's full ingest read.
    pub(crate) const FIXTURE_TIP: &str = "fixture-ingest-tip";

    pub(crate) async fn publish_fixture_ingest(store: &SqliteStorage, artifact: &ArtifactRef) {
        let position = hylla_test_support::fixtures::fixture_position();
        let git = IngestGit::Tip {
            hash: FIXTURE_TIP.into(),
            ordinal: position.git.expect("the fixture image has git"),
        };
        let provenance = IngestProvenance {
            request: IngestPositionRequest {
                scheme: position.release.scheme,
                release: Some(position.release.value),
                git: git.clone(),
            },
            position,
            last_actual_release: Some(position.release.value),
            git,
        };
        let artifact = artifact.clone();
        store
            .conn
            .with_conn(move |conn| {
                crate::temporal::publish_provenance(conn, &artifact, &provenance)
            })
            .await
            .expect("publish the fixture's full ingest");
    }

    /// `request` with the coordinates its scope's producer state resolves. A scope
    /// with git publishes every edit at a git tip, so a request naming none gets a
    /// fresh one, each later than the last.
    pub(crate) async fn promotion(
        store: &SqliteStorage,
        mut request: PromoteWorking,
    ) -> PromoteWorking {
        static NEXT_ORDINAL: AtomicI64 = AtomicI64::new(1_000);
        let state = store
            .ingest_producer_state(&request.artifact)
            .await
            .expect("producer state");
        let IngestProducerState::Published(prior) = &state else {
            panic!("promotion fixtures need a published full ingest");
        };
        let hash = request
            .git_hash
            .get_or_insert_with(|| format!("fixture-edit-{}", NEXT_ORDINAL.load(Ordering::Relaxed)))
            .clone();
        let release = request
            .version
            .as_ref()
            .filter(|stamp| stamp.scheme != hylla_model::VersionScheme::GitOrdinal)
            .map(|stamp| stamp.value);
        let resolved = state
            .resolve_edit(&IngestPositionRequest {
                scheme: prior.position.release.scheme,
                release,
                git: IngestGit::Tip {
                    hash,
                    ordinal: NEXT_ORDINAL.fetch_add(1, Ordering::Relaxed),
                },
            })
            .expect("resolvable edit publication");
        request.position = resolved.position;
        request
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery,
        ReleaseStamp, Scope, Snapshot, SnapshotPredicate, SnapshotWindow,
    };
    use hylla_storage::{PromoteWorking, WorkingAdvance};
    use pretty_assertions::assert_eq;

    use super::*;

    const REGION_A: &str = "ef46db3751d8e999";

    /// The fixture ingest's release; an edit's declared release never precedes it.
    const RELEASE: i64 = 1 << 42;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/promote-fixture", "main").expect("non-empty ref")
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

    async fn unpublished() -> (SqliteStorage, ArtifactRef) {
        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        (store, artifact())
    }

    /// A store whose artifact holds the fixture's published full ingest.
    async fn fresh() -> (SqliteStorage, ArtifactRef) {
        let (store, a) = unpublished().await;
        fixture::publish_fixture_ingest(&store, &a).await;
        (store, a)
    }

    async fn seed(
        store: &SqliteStorage,
        a: &ArtifactRef,
        segment: &str,
        snapshot: i64,
        name: &str,
    ) {
        // `seed_raw` (apply minus the working-band guard) so a fixture can place
        // pre-existing GDD working-band rows the public `apply` now rejects.
        store
            .seed_raw(changeset(a, located_node(a, segment, snapshot, name)))
            .await
            .expect("seed row");
    }

    /// `(total rows, open rows)` for the identity, plus the single open row's
    /// `edit_start` when present.
    async fn row_state(store: &SqliteStorage, id: &str) -> (i64, i64, Option<i64>) {
        let mut rows = store
            .conn
            .query(
                "SELECT COUNT(*), COUNT(*) FILTER (WHERE edit_end IS NULL) FROM nodes
                 WHERE node_id = ?1",
                [id],
            )
            .await
            .expect("count query");
        let row = rows.next().await.expect("row").expect("one row");
        let total: i64 = row.get(0).expect("total");
        let open: i64 = row.get(1).expect("open");
        let mut ors = store
            .conn
            .query(
                "SELECT edit_start FROM nodes WHERE node_id = ?1 AND edit_end IS NULL",
                [id],
            )
            .await
            .expect("open-row query");
        let open_start = ors
            .next()
            .await
            .expect("open fetch")
            .map(|r| r.get::<i64>(0).expect("edit_start"));
        (total, open, open_start)
    }

    fn id_of(a: &ArtifactRef, segment: &str) -> NodeId {
        NodeIdBuilder::new(a).segment(segment).build()
    }

    #[tokio::test]
    async fn publication_axes_close_history_and_open_successors_independently_of_edit_band() {
        let (store, a) = fresh().await;
        let base = Snapshot::committed(2).unwrap();
        seed(&store, &a, "axis-edit", base.value(), "before").await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "axis-edit", 0, "after"),
                expected_snapshot: base,
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .unwrap();
        let request = fixture::promotion(
            &store,
            PromoteWorking {
                position: hylla_test_support::fixtures::fixture_position(),
                artifact: a,
                band: 2,
                version: None,
                label: None,
                git_hash: None,
                source_git_hash: None,
            },
        )
        .await;
        let position = request.position;
        let fixture = hylla_test_support::fixtures::fixture_position();
        assert_eq!(
            position.snapshot, fixture.snapshot,
            "an edit keeps its ingest count"
        );
        assert!(position.git > fixture.git, "the edit's own tip");
        store.promote_working(request).await.unwrap();
        store
            .conn
            .with_conn(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT version_start, version_end, git_start, git_end,
                        snapshot_start, snapshot_end, edit_start, edit_end
                 FROM nodes ORDER BY edit_start",
                )?;
                let mut rows = stmt.query(())?;
                let prior = rows.next()?.expect("durable history");
                let prior_axes = crate::temporal::row_windows(prior, 0)?.endpoints();
                assert_eq!(prior_axes.version_end, position.release.value);
                assert_eq!(Some(prior_axes.git_end), position.git);
                assert_eq!(prior_axes.snapshot_end, position.snapshot.value());
                assert_eq!(
                    prior.get::<_, i64>(7)?,
                    Snapshot::committed(3).unwrap().value()
                );
                let next = rows.next()?.expect("published successor");
                assert_eq!(
                    crate::temporal::row_windows(next, 0)?,
                    hylla_model::AxisWindows::open(position)?
                );
                assert_eq!(
                    next.get::<_, i64>(6)?,
                    Snapshot::committed(3).unwrap().value()
                );
                assert!(rows.next()?.is_none());
                Ok(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn metadata_publication_keeps_source_tip_without_duplicate_mapping() {
        let (store, a) = fresh().await;
        let base = Snapshot::committed(2).unwrap();
        seed(&store, &a, "metadata", base.value(), "before").await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "metadata", 0, "after"),
                expected_snapshot: base,
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .unwrap();
        let state = store.ingest_producer_state(&a).await.unwrap();
        let hylla_storage::IngestProducerState::Published(prior) = &state else {
            panic!("published fixture");
        };
        let position = state
            .resolve_edit(&hylla_storage::IngestPositionRequest {
                scheme: prior.position.release.scheme,
                release: None,
                git: prior.git.clone(),
            })
            .unwrap()
            .position;
        let request = PromoteWorking {
            position,
            artifact: a.clone(),
            band: 2,
            version: None,
            label: None,
            git_hash: None,
            source_git_hash: Some(fixture::FIXTURE_TIP.into()),
        };
        let mut invalid = request.clone();
        invalid.source_git_hash = Some("unproven-tip".into());
        assert!(matches!(
            store.promote_working(invalid).await.unwrap_err(),
            SqliteError::IngestPosition(hylla_storage::IngestPositionError::CandidateConflict)
        ));
        let mut invalid = request.clone();
        invalid.position.git = position.git.map(|ordinal| ordinal + 1);
        assert!(matches!(
            store.promote_working(invalid).await.unwrap_err(),
            SqliteError::IngestPosition(hylla_storage::IngestPositionError::CandidateConflict)
        ));
        let mut invalid = request.clone();
        invalid.git_hash = Some("new-tip".into());
        assert!(matches!(
            store.promote_working(invalid).await.unwrap_err(),
            SqliteError::IngestPosition(hylla_storage::IngestPositionError::CandidateConflict)
        ));
        assert!(store.snapshot_versions(&a).await.unwrap().is_empty());
        assert_eq!(
            row_state(&store, id_of(&a, "metadata").as_str()).await,
            (2, 1, Some(Snapshot::working(2, 1).unwrap().value()))
        );
        let report = store.promote_working(request).await.unwrap();
        let mapping = store.snapshot_versions(&a).await.unwrap();
        assert_eq!(mapping.len(), 1);
        assert_eq!(mapping[0].git_hash, None, "no new commit identity");
        assert_eq!(
            store
                .committed_head_position(&a, report.committed_snapshot)
                .await
                .unwrap(),
            position,
            "the exact source git ordinal remains committed"
        );
        assert_eq!(store.ingest_producer_state(&a).await.unwrap(), state);
        let node = store
            .get_node(&Scope::Artifact(a.clone()), &id_of(&a, "metadata"))
            .await
            .unwrap();
        assert_eq!(node.axes, hylla_model::AxisWindows::open(position).unwrap());
    }

    #[tokio::test]
    async fn metadata_publication_reuses_mapped_commit_provenance_not_its_identity() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "metadata",
            Snapshot::committed(2).unwrap().value(),
            "before",
        )
        .await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "metadata", 0, "first"),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .unwrap();
        let request = fixture::promotion(
            &store,
            PromoteWorking {
                position: hylla_test_support::fixtures::fixture_position(),
                artifact: a.clone(),
                band: 2,
                version: None,
                label: None,
                git_hash: Some("mapped-source-tip".into()),
                source_git_hash: None,
            },
        )
        .await;
        let position = request.position;
        store.promote_working(request).await.unwrap();
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "metadata", 0, "second"),
                expected_snapshot: Snapshot::committed(3).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .unwrap();
        let report = store
            .promote_working(PromoteWorking {
                position,
                artifact: a.clone(),
                band: 3,
                version: None,
                label: None,
                git_hash: None,
                source_git_hash: Some("mapped-source-tip".into()),
            })
            .await
            .unwrap();
        let mappings = store.snapshot_versions(&a).await.unwrap();
        assert_eq!(mappings.len(), 2);
        assert_eq!(
            mappings
                .iter()
                .filter(|mapping| mapping.git_hash.is_some())
                .count(),
            1,
            "only the original commit owns the unique hash mapping"
        );
        assert_eq!(
            store
                .committed_head_position(&a, report.committed_snapshot)
                .await
                .unwrap(),
            position
        );
    }

    #[tokio::test]
    async fn publication_without_full_ingest_provenance_rolls_back() {
        let (store, a) = unpublished().await;
        let base = Snapshot::committed(2).unwrap();
        seed(&store, &a, "axis-edit", base.value(), "before").await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "axis-edit", 0, "after"),
                expected_snapshot: base,
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .unwrap();
        let error = store
            .promote_working(PromoteWorking {
                position: hylla_test_support::fixtures::fixture_position(),
                artifact: a.clone(),
                band: 2,
                version: None,
                label: None,
                git_hash: None,
                source_git_hash: None,
            })
            .await
            .unwrap_err();
        assert!(matches!(
            error,
            SqliteError::IngestPosition(hylla_storage::IngestPositionError::MissingRequired(
                "published full-ingest provenance"
            ))
        ));
        let id = id_of(&a, "axis-edit");
        assert_eq!(
            row_state(&store, id.as_str()).await,
            (2, 1, Some(Snapshot::working(2, 1).unwrap().value()))
        );
        assert!(store.snapshot_versions(&a).await.unwrap().is_empty());
    }

    /// A session's open working edit promotes to committed(N+1), and its closed
    /// working residue (a create-then-delete node) is gone — mapping recorded.
    #[tokio::test]
    async fn promote_restamps_open_working_and_deletes_residue_records_mapping() {
        let (store, a) = fresh().await;
        // "edit": committed(2) row, first-edited to working(2,1).
        seed(
            &store,
            &a,
            "edit",
            Snapshot::committed(2).unwrap().value(),
            "v0",
        )
        .await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "edit", 0, "v1"),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");
        // "ghost": created this session as a working row, then deleted mid-
        // session → a CLOSED working-band residue row (seed a working row, then
        // close it via a working-band close).
        seed(
            &store,
            &a,
            "ghost",
            Snapshot::working(2, 1).unwrap().value(),
            "ghost",
        )
        .await;
        store
            .advance_working_set(vec![hylla_storage::WorkingSetOp::Close(
                hylla_storage::WorkingClose {
                    scope: Scope::Artifact(a.clone()),
                    id: id_of(&a, "ghost"),
                    expected_snapshot: Snapshot::working(2, 1).unwrap(),
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                },
            )])
            .await
            .expect("close ghost");

        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: Some(ReleaseStamp::semver_bitpack(RELEASE + 42)),
                        label: Some("v1.2.3".into()),
                        git_hash: Some("deadbeef".into()),
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote");

        assert_eq!(report.committed_snapshot, Snapshot::committed(3).unwrap());
        assert_eq!(report.rows_promoted, 1, "one open working edit re-stamped");
        assert_eq!(report.residue_deleted, 1, "one closed residue row deleted");

        // "edit": open row now at committed(3); the closed committed(2) history
        // row survives (total 2 rows).
        let (total, open, open_start) = row_state(&store, id_of(&a, "edit").as_str()).await;
        assert_eq!((total, open), (2, 1));
        assert_eq!(open_start, Some(Snapshot::committed(3).unwrap().value()));

        // "ghost": residue gone entirely — no rows.
        let (g_total, g_open, _) = row_state(&store, id_of(&a, "ghost").as_str()).await;
        assert_eq!(
            (g_total, g_open),
            (0, 0),
            "create-then-delete never persists"
        );

        // Mapping recorded write-once at committed(3).
        let rows = store.snapshot_versions(&a).await.expect("mapping read");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].snapshot, Snapshot::committed(3).unwrap());
        assert_eq!(
            rows[0].version,
            Some(ReleaseStamp::semver_bitpack(RELEASE + 42)),
            "promote stamped the scheme-bearing release value"
        );

        // HEAD sees the edited value; as_of committed(2) still sees v0.
        let head = store
            .get_node(&Scope::Artifact(a.clone()), &id_of(&a, "edit"))
            .await
            .expect("head");
        assert_eq!(head.core.name.as_str(), "v1");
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
        let pre = seen
            .iter()
            .find(|n| n.core.id == id_of(&a, "edit"))
            .expect("committed(2) history resolvable");
        assert_eq!(pre.core.name.as_str(), "v0");
    }

    /// INJECTIVE hash->ordinal invariant (DL-82(3) write-once): a `git_hash`
    /// already recorded at a committed snapshot cannot be re-recorded at a
    /// DIFFERENT one — the net-no-op GDD-session class. The second promote (legal
    /// band-wise) is a LOUD `DuplicateGitHash` reject with ZERO writes: the
    /// band-3 working row stays open and the mapping still carries the hash
    /// exactly once (no phantom committed(4)). The storage boundary owns this for
    /// EVERY caller, independent of the MCP `NoOpSession` pre-check.
    #[tokio::test]
    async fn promote_rejects_duplicate_git_hash_zero_writes() {
        let (store, a) = fresh().await;
        // Session A: committed(2) row edited to working(2,1), promoted band 2 with
        // hash H → committed(3).
        seed(
            &store,
            &a,
            "n1",
            Snapshot::committed(2).unwrap().value(),
            "v0",
        )
        .await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n1", 0, "v1"),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("edit n1");
        store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: None,
                        label: None,
                        git_hash: Some("cafef00d".into()),
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote band 2");

        // Session B: a band-3 working row; promote band 3 REUSING hash H.
        seed(
            &store,
            &a,
            "n2",
            Snapshot::working(3, 1).unwrap().value(),
            "n2",
        )
        .await;
        let err = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 3,
                        version: None,
                        label: None,
                        git_hash: Some("cafef00d".into()),
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .unwrap_err();
        match err {
            SqliteError::DuplicateGitHash {
                git_hash,
                existing_snapshot,
                ..
            } => {
                assert_eq!(git_hash, "cafef00d");
                assert_eq!(existing_snapshot, Snapshot::committed(3).unwrap().value());
            }
            other => panic!("expected DuplicateGitHash, got {other:?}"),
        }

        // ZERO writes: the band-3 working row is still OPEN at working(3,1)...
        let (_total, open, open_start) = row_state(&store, id_of(&a, "n2").as_str()).await;
        assert_eq!(open, 1);
        assert_eq!(open_start, Some(Snapshot::working(3, 1).unwrap().value()));
        // ...and the mapping still carries the hash exactly once (no committed(4)).
        let rows = store.snapshot_versions(&a).await.expect("mapping read");
        assert_eq!(
            rows.iter()
                .filter(|m| m.git_hash.as_deref() == Some("cafef00d"))
                .count(),
            1,
            "the hash maps to exactly ONE committed ordinal"
        );
        assert!(
            !rows
                .iter()
                .any(|m| m.snapshot == Snapshot::committed(4).unwrap()),
            "no phantom committed(4) mapping on the reject"
        );
    }

    /// A mid-session delete of a COMMITTED node: its closed committed-band row
    /// is NOT residue — it survives promotion as history (node absent at the
    /// new HEAD, still resolvable at as_of committed(N)).
    #[tokio::test]
    async fn promote_keeps_closed_committed_history_row() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "del",
            Snapshot::committed(2).unwrap().value(),
            "gone",
        )
        .await;
        // Close the committed row (DL-11 delete of a committed node).
        store
            .advance_working_set(vec![hylla_storage::WorkingSetOp::Close(
                hylla_storage::WorkingClose {
                    scope: Scope::Artifact(a.clone()),
                    id: id_of(&a, "del"),
                    expected_snapshot: Snapshot::committed(2).unwrap(),
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                },
            )])
            .await
            .expect("close committed");

        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: None,
                        label: None,
                        git_hash: Some("cafef00d".into()),
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote");
        assert_eq!(report.rows_promoted, 0, "no open working rows to promote");
        assert_eq!(
            report.residue_deleted, 0,
            "the closed committed row is history, not working residue"
        );

        // The closed committed(2) row survives (1 row, 0 open).
        let (total, open, _) = row_state(&store, id_of(&a, "del").as_str()).await;
        assert_eq!((total, open), (1, 0), "committed history row kept");

        // Absent at HEAD; resolvable at as_of committed(2).
        let err = store
            .get_node(&Scope::Artifact(a.clone()), &id_of(&a, "del"))
            .await
            .expect_err("deleted node absent at HEAD");
        assert!(matches!(err, SqliteError::NodeNotFound { .. }));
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
        assert!(
            seen.iter().any(|n| n.core.id == id_of(&a, "del")),
            "committed history resolvable at as_of"
        );
    }

    /// A second promote of the same band is a typed conflict with ZERO writes —
    /// the write-once mapping is the double-commit guard.
    #[tokio::test]
    async fn double_promote_is_typed_conflict_and_writes_nothing() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "edit",
            Snapshot::committed(2).unwrap().value(),
            "v0",
        )
        .await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "edit", 0, "v1"),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");
        store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: Some(ReleaseStamp::semver_bitpack(RELEASE + 1)),
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("first promote");

        // A second promote at band 2 targets committed(3) — mapping exists.
        let err = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: Some(ReleaseStamp::semver_bitpack(RELEASE + 99)),
                        label: Some("WRONG".into()),
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect_err("second promote must conflict");
        assert!(matches!(
            err,
            SqliteError::SnapshotVersionConflict { artifact, snapshot }
                if artifact == a && snapshot == Snapshot::committed(3).unwrap().value()
        ));

        // Zero writes: the mapping is byte-intact (version 1, not 99), and the
        // promoted edit row is untouched at committed(3).
        let rows = store.snapshot_versions(&a).await.expect("mapping read");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].version,
            Some(ReleaseStamp::semver_bitpack(RELEASE + 1)),
            "conflict never overwrote mapping"
        );
        let (_, _, open_start) = row_state(&store, id_of(&a, "edit").as_str()).await;
        assert_eq!(open_start, Some(Snapshot::committed(3).unwrap().value()));
    }

    /// Promotion is branch-scoped: a same-band working row on a DIFFERENT branch
    /// is untouched (the interval predicate is keyed by artifact+branch). The
    /// fixture opens at BAND 1 over an empty head (session band `max(0,1) = 1`,
    /// the ratified band-0-corpus session) — DL-74: a band-2 open over head 0 is
    /// the illegal leapfrog shape the session-band promote guard now rejects.
    #[tokio::test]
    async fn promote_does_not_touch_other_branch_working_rows() {
        let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        store.ensure_schema().await.expect("schema");
        let main = ArtifactRef::new("github.com/me/x", "main").unwrap();
        let dev = ArtifactRef::new("github.com/me/x", "dev").unwrap();
        fixture::publish_fixture_ingest(&store, &main).await;
        seed(
            &store,
            &main,
            "n",
            Snapshot::working(1, 1).unwrap().value(),
            "main-w",
        )
        .await;
        seed(
            &store,
            &dev,
            "n",
            Snapshot::working(1, 1).unwrap().value(),
            "dev-w",
        )
        .await;

        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: main.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote main");
        assert_eq!(report.rows_promoted, 1);

        // dev's working row is untouched at working(1,1).
        let mut rows = store
            .conn
            .query(
                "SELECT edit_start FROM nodes WHERE branch = 'dev' AND node_id = ?1",
                [id_of(&dev, "n").as_str()],
            )
            .await
            .expect("dev query");
        let vs: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(
            vs,
            Snapshot::working(1, 1).unwrap().value(),
            "dev branch untouched"
        );
    }

    /// DL-70 BLOCKER discriminator (item 1): after a CLEAN promote, ZERO rows
    /// match reconcile/abandon's reopen predicate — the pre-session close was
    /// re-stamped to `committed(N+1)`. Pre-fix the close stayed at
    /// `working(1,1)`, so a following abandon AND reconcile each reported
    /// `committed_rows_reopened = 1`, RESURRECTING the pre-edit row and leaving
    /// the identity double-opened. This is the executed resurrection shape.
    #[tokio::test]
    async fn clean_promote_leaves_no_reopenable_rows() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "edit",
            Snapshot::committed(1).unwrap().value(),
            "v0",
        )
        .await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "edit", 0, "v1"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");
        store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote");

        // The pre-session close now ends at committed(2), NOT working(1,1).
        let (total, open, open_start) = row_state(&store, id_of(&a, "edit").as_str()).await;
        assert_eq!((total, open), (2, 1), "one closed history + one open HEAD");
        assert_eq!(open_start, Some(Snapshot::committed(2).unwrap().value()));

        // abandon: nothing left to discard, NOTHING to reopen (pre-fix: 1).
        let ab = store.abandon_working_band(&a).await.expect("abandon");
        assert_eq!(
            ab.committed_rows_reopened, 0,
            "clean promote → abandon resurrects nothing (pre-fix 1)"
        );
        assert!(ab.is_clean(), "abandon clean: {ab:?}");

        // reconcile: same — a clean promote leaves zero reopenable rows.
        let rc = store
            .reconcile_working_band(&a, 2)
            .await
            .expect("reconcile");
        assert_eq!(
            rc.committed_rows_reopened, 0,
            "clean promote → reconcile resurrects nothing (pre-fix 1)"
        );
        assert!(rc.is_clean(), "reconcile clean: {rc:?}");

        // Identity never double-opened: still exactly one open HEAD at
        // committed(2) with the edited content.
        let (total, open, open_start) = row_state(&store, id_of(&a, "edit").as_str()).await;
        assert_eq!((total, open), (2, 1), "still single open HEAD post-sweep");
        assert_eq!(open_start, Some(Snapshot::committed(2).unwrap().value()));
        let head = store
            .get_node(&Scope::Artifact(a.clone()), &id_of(&a, "edit"))
            .await
            .expect("head");
        assert_eq!(head.core.name.as_str(), "v1", "edited content is HEAD");
    }

    /// DL-71 ruling 3: [`PromoteReport::restamped_closes`] AUDITS the W11-1
    /// mandate mutation — the count of pre-session closes re-stamped from
    /// mid-band to `committed(N+1)`. TWO committed rows first-edited (2 closes
    /// re-stamped) alongside a pure create-then-delete residue (NOT a re-stamp)
    /// discriminates the count from `residue_deleted`/`rows_promoted`.
    #[tokio::test]
    async fn promote_reports_restamped_close_count() {
        let (store, a) = fresh().await;
        // Two committed(2) rows, each first-edited → two pre-session closes.
        for seg in ["e1", "e2"] {
            seed(
                &store,
                &a,
                seg,
                Snapshot::committed(2).unwrap().value(),
                "v0",
            )
            .await;
            store
                .advance_working(WorkingAdvance {
                    node: located_node(&a, seg, 0, "v1"),
                    expected_snapshot: Snapshot::committed(2).unwrap(),
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                })
                .await
                .expect("first edit");
        }
        // Pure create-then-delete residue: a working row closed mid-session —
        // NOT a pre-session close, so it must NOT count toward restamped_closes.
        seed(
            &store,
            &a,
            "ghost",
            Snapshot::working(2, 1).unwrap().value(),
            "ghost",
        )
        .await;
        store
            .advance_working_set(vec![hylla_storage::WorkingSetOp::Close(
                hylla_storage::WorkingClose {
                    scope: Scope::Artifact(a.clone()),
                    id: id_of(&a, "ghost"),
                    expected_snapshot: Snapshot::working(2, 1).unwrap(),
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                },
            )])
            .await
            .expect("close ghost");

        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote");

        assert_eq!(
            report.restamped_closes, 2,
            "two pre-session closes re-stamped; residue close excluded"
        );
        assert_eq!(report.rows_promoted, 2, "two open edits re-stamped to HEAD");
        assert_eq!(
            report.residue_deleted, 1,
            "one create-then-delete residue deleted"
        );
    }

    /// A promote with NO first-edit (only a fresh create promoted) re-stamps zero
    /// pre-session closes — [`PromoteReport::restamped_closes`] is `0`, never a
    /// silent non-zero.
    #[tokio::test]
    async fn promote_with_no_first_edit_reports_zero_restamped() {
        let (store, a) = fresh().await;
        // A brand-new working create (no committed predecessor to close). Band 1
        // over an empty head (session band max(0,1) = 1) — DL-74: a band-2 open
        // over head 0 is the illegal leapfrog shape the promote guard rejects.
        seed(
            &store,
            &a,
            "new",
            Snapshot::working(1, 1).unwrap().value(),
            "created",
        )
        .await;

        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote");

        assert_eq!(
            report.restamped_closes, 0,
            "no pre-session close ⇒ zero re-stamps"
        );
        assert_eq!(report.rows_promoted, 1, "the create promotes to HEAD");
    }

    /// DL-70 ruling 2 discriminator (item 2): `band < 1` is a typed reject with
    /// zero writes — band 0 addresses the legacy RAW committed content
    /// (`1..SCALE`), band `-1` is nonsense. Pre-fix a band-0 promote's
    /// `(0, SCALE)` interval re-stamped the raw committed row to committed(1).
    #[tokio::test]
    async fn promote_rejects_non_working_band() {
        let (store, a) = fresh().await;
        // A legacy RAW committed row in band 0 (value in `1..SCALE`).
        seed(&store, &a, "raw", 7, "legacy").await;
        for band in [0_i64, -1] {
            let err = store
                .promote_working(
                    fixture::promotion(
                        &store,
                        PromoteWorking {
                            position: hylla_test_support::fixtures::fixture_publication_position(),
                            artifact: a.clone(),
                            band,
                            version: None,
                            label: None,
                            git_hash: None,
                            source_git_hash: None,
                        },
                    )
                    .await,
                )
                .await
                .expect_err("band < 1 must reject");
            assert!(
                matches!(err, SqliteError::PromoteBandInvalid { band: b } if b == band),
                "band {band} → PromoteBandInvalid, got {err:?}"
            );
        }
        // The raw committed row is byte-untouched (never re-stamped, no mapping).
        let (total, open, open_start) = row_state(&store, id_of(&a, "raw").as_str()).await;
        assert_eq!((total, open, open_start), (1, 1, Some(7)), "raw row intact");
        assert!(
            store
                .snapshot_versions(&a)
                .await
                .expect("mapping")
                .is_empty(),
            "no mapping recorded for a rejected band"
        );
    }

    /// SECOND-SESSION (DL-72 ruling 2): the core GDD loop across TWO commits.
    /// Ingest commits A,B at committed(1); session 1 edits A → promote →
    /// committed(2); session 2 then edits B (a still-committed(1) row). B's first
    /// edit MUST mint at the CURRENT session band (2 = HEAD after promote #1), so
    /// promote(2) → committed(3) and B's edit commits. Pre-fix B minted band 1
    /// (its OWN band) whose committed(2) mapping already existed → promote(1)
    /// typed-rejected and the edit was UNCOMMITTABLE (the executed B2 dead-end).
    #[tokio::test]
    async fn second_session_edit_mints_current_band_and_commits() {
        let (store, a) = fresh().await;
        for seg in ["a", "b"] {
            seed(
                &store,
                &a,
                seg,
                Snapshot::committed(1).unwrap().value(),
                "v0",
            )
            .await;
        }
        // Session 1: edit A → working(1,1) (head band 1) → promote → committed(2).
        let r = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "a", 0, "a-v1"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("edit a");
        assert_eq!(
            r.new_snapshot,
            Snapshot::working(1, 1).unwrap(),
            "A mints session band 1 (head 1)"
        );
        store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote 1");

        // Session 2: edit B (still committed(1)). MUST mint the CURRENT session
        // band 2 (HEAD after promote #1), not B's OWN band 1.
        let r = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "b", 0, "b-v1"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("edit b");
        assert_eq!(
            r.new_snapshot,
            Snapshot::working(2, 1).unwrap(),
            "B mints the CURRENT session band 2, not its own band 1 (pre-fix band 1)"
        );

        // promote(2) → committed(3): B's edit commits (pre-fix promote(1) conflicts).
        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote 2");
        assert_eq!(report.committed_snapshot, Snapshot::committed(3).unwrap());

        // B's edit is durable HEAD at committed(3).
        let head = store
            .get_node(&Scope::Artifact(a.clone()), &id_of(&a, "b"))
            .await
            .expect("head b");
        assert_eq!(
            head.core.name.as_str(),
            "b-v1",
            "B's edit committed at HEAD"
        );
        let (_, _, open_start) = row_state(&store, id_of(&a, "b").as_str()).await;
        assert_eq!(
            open_start,
            Some(Snapshot::committed(3).unwrap().value()),
            "B open at committed(3)"
        );
    }

    /// MIXED-BAND (DL-72 ruling 2 forward guard): promoting band `N` when the
    /// artifact HEAD already sits at committed(N+1) — a foreign/earlier ingest —
    /// is a typed reject with ZERO writes; it would RETROACTIVELY REWRITE
    /// `At(committed(2))` truth. Pre-fix the write-once mapping guarded only
    /// promote-created mappings, so an ingested committed(2) with no mapping row
    /// slipped past and the re-stamp rewrote it.
    #[tokio::test]
    async fn promote_rejects_non_forward_band_leaving_committed_truth() {
        let (store, a) = fresh().await;
        // Pre-existing committed(2) truth (a foreign ingest ahead of any session).
        seed(
            &store,
            &a,
            "x",
            Snapshot::committed(2).unwrap().value(),
            "ingested-v2",
        )
        .await;
        // A band-1 working session co-resident (a mis-sequenced promote(1)).
        seed(
            &store,
            &a,
            "y",
            Snapshot::working(1, 1).unwrap().value(),
            "session-w",
        )
        .await;

        let err = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect_err("promote(1) below head committed(2) must reject");
        assert!(
            matches!(
                err,
                SqliteError::SnapshotVersionConflict { artifact, snapshot }
                    if artifact == a && snapshot == Snapshot::committed(2).unwrap().value()
            ),
            "non-forward promote → typed conflict at committed(2)"
        );

        // At(committed(2)) truth intact: x still open at committed(2), no mapping.
        let (total, open, open_start) = row_state(&store, id_of(&a, "x").as_str()).await;
        assert_eq!(
            (total, open, open_start),
            (1, 1, Some(Snapshot::committed(2).unwrap().value())),
            "committed(2) truth untouched"
        );
        assert!(
            store
                .snapshot_versions(&a)
                .await
                .expect("mapping")
                .is_empty(),
            "no mapping recorded for a rejected non-forward promote"
        );
    }

    /// B0-FE-PROMOTE (DL-72 ruling 1): a legacy band-0 RAW committed row
    /// (`Snapshot::new(7)`) first-edited then promoted — the pre-session close of
    /// the band-0 original is RE-STAMPED forward (`restamped_closes == 1`, the
    /// complement predicate reaches `edit_start < SCALE`), so `At(committed(2))`
    /// resolves the SINGLE edited HEAD row. Pre-fix the `% SCALE = 0`-only
    /// predicate left the band-0 close mid-band (restamped_closes 0, immortal dup).
    #[tokio::test]
    async fn b0_fe_promote_restamps_band0_close() {
        let (store, a) = fresh().await;
        seed(&store, &a, "n", 7, "legacy").await;
        let r = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "edited"),
                expected_snapshot: Snapshot::new(7),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("band-0 first edit");
        assert_eq!(
            r.new_snapshot,
            Snapshot::working(1, 1).unwrap(),
            "band-0 head clamped to band 1"
        );

        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote band 1");
        assert_eq!(report.committed_snapshot, Snapshot::committed(2).unwrap());
        assert_eq!(
            report.restamped_closes, 1,
            "the band-0 pre-session close is re-stamped forward (pre-fix 0)"
        );

        // At(committed(2)): exactly ONE row — the edited HEAD. The re-stamped
        // original closes AT committed(2) (exclusive end), so no immortal dup.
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
        let matches: Vec<_> = seen
            .iter()
            .filter(|n| n.core.id == id_of(&a, "n"))
            .collect();
        assert_eq!(matches.len(), 1, "single row at committed(2) — no dup");
        assert_eq!(matches[0].core.name.as_str(), "edited", "edited HEAD row");
    }

    /// DL-70 ruling 7 discriminator (item 7): a promote commits ONE band, so a
    /// co-resident OTHER live working band (a concurrent/abandoned session) is
    /// surfaced in [`PromoteReport::other_working_bands`] — never silently
    /// promoted or swept.
    #[tokio::test]
    async fn promote_reports_other_live_working_bands() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "b2",
            Snapshot::committed(2).unwrap().value(),
            "v0",
        )
        .await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "b2", 0, "v1"),
                expected_snapshot: Snapshot::committed(2).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("edit b2");
        // A stranded working row in band 4 (a different, live/abandoned band).
        seed(
            &store,
            &a,
            "b4",
            Snapshot::working(4, 1).unwrap().value(),
            "ghost",
        )
        .await;

        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote");
        assert_eq!(
            report.other_working_bands,
            vec![4],
            "the co-resident band-4 session is surfaced, not silently promoted"
        );
    }

    /// P5 (DL-73 ruling 1): a DELETE-ONLY commit advances committed truth with NO
    /// new `edit_start` — the pre-session close re-stamps to `committed(N+1)`
    /// (head-source arm c) and the mapping records `committed(N+1)` (arm d). The
    /// next session's first edit of a still-`committed(1)` sibling MUST mint the
    /// CURRENT band 2, then `promote(2)` commits. Pre-fix
    /// `artifact_head_committed_band` scanned committed NODE `edit_start`s
    /// only, so head read 1, the edit RE-MINTED the retired band 1 (whose
    /// `committed(2)` mapping already existed) → `promote(1)` typed-rejected and
    /// the edit was UNCOMMITTABLE (the executed delete-flow dead-end at commit #2).
    #[tokio::test]
    async fn p5_delete_only_commit_next_edit_mints_current_band_and_commits() {
        let (store, a) = fresh().await;
        for seg in ["a", "b"] {
            seed(
                &store,
                &a,
                seg,
                Snapshot::committed(1).unwrap().value(),
                "v0",
            )
            .await;
        }
        // Session 1: DELETE `a` (close its committed(1) row into the working
        // band) → promote(1). A pure delete mints NO open working successor.
        store
            .advance_working_set(vec![hylla_storage::WorkingSetOp::Close(
                hylla_storage::WorkingClose {
                    scope: Scope::Artifact(a.clone()),
                    id: id_of(&a, "a"),
                    expected_snapshot: Snapshot::committed(1).unwrap(),
                    expected_region_hash: HashHex::parse(REGION_A).unwrap(),
                },
            )])
            .await
            .expect("delete a");
        store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote 1 (delete-only)");

        // Session 2: edit `b` (still committed(1)). MUST mint the CURRENT band 2 —
        // head advanced via `a`'s re-stamped close (arm c) + the committed(2)
        // mapping (arm d), with NO new committed edit_start anywhere.
        let r = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "b", 0, "b-v1"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("edit b");
        assert_eq!(
            r.new_snapshot,
            Snapshot::working(2, 1).unwrap(),
            "b mints the CURRENT band 2 after a delete-only commit (pre-fix band 1)"
        );

        // promote(2) → committed(3): b's edit commits (pre-fix promote(1) conflicts).
        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote 2");
        assert_eq!(report.committed_snapshot, Snapshot::committed(3).unwrap());
        let (_, _, open_start) = row_state(&store, id_of(&a, "b").as_str()).await;
        assert_eq!(
            open_start,
            Some(Snapshot::committed(3).unwrap().value()),
            "b committed at committed(3)"
        );
    }

    /// P6 (DL-73 ruling 1 arm d): an EMPTY promote advances committed truth ONLY
    /// through the write-once `snapshot_versions` mapping — NO row moves at all —
    /// so the mapping band is the SOLE head signal. After `promote(1)` records
    /// `committed(2)`, the next edit of a still-`committed(1)` row MUST mint band
    /// 2. Pre-fix head read 1 (the mapping was ignored) → retired-band re-mint,
    /// uncommittable at commit #2.
    #[tokio::test]
    async fn p6_empty_promote_mapping_advances_head_for_next_edit() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "x",
            Snapshot::committed(1).unwrap().value(),
            "v0",
        )
        .await;
        // EMPTY promote(1): band 1 holds no working rows; only the mapping records
        // committed(2). Head at promote time = 1 (x committed(1)); next 2 > 1 ✓.
        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("empty promote 1");
        assert_eq!(report.rows_promoted, 0, "nothing to promote");
        assert_eq!(report.restamped_closes, 0, "nothing closed");

        // Edit x (still committed(1)): head advanced to band 2 via the MAPPING
        // alone — no edit_start/edit_end boundary moved.
        let r = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "x", 0, "x-v1"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("edit x");
        assert_eq!(
            r.new_snapshot,
            Snapshot::working(2, 1).unwrap(),
            "x mints band 2 — the mapping is the only head signal (pre-fix band 1)"
        );
        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: {
                            let mut position =
                                hylla_test_support::fixtures::fixture_publication_position();
                            position.snapshot = hylla_model::IngestCount::try_from(39).unwrap();
                            position
                        },
                        artifact: a.clone(),
                        band: 2,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote 2");
        assert_eq!(report.committed_snapshot, Snapshot::committed(3).unwrap());
    }

    /// LEAPFROG (DL-73 ruling 2 session-band authority on the promote door): a
    /// band AHEAD of the current session band `max(head, 1)` is a typed reject
    /// with ZERO writes. Over a committed(1) HEAD the session band is `1`, so
    /// `head+1` (2), `head+2` (3), and the executed sol-d3s-1 `promote(100)`
    /// shape are ALL leapfrogs. Pre-fix the sole `next_band <= head_band` guard
    /// only bounded the LOWER side, so `promote(100)` over head 1 passed, empty-
    /// re-stamped, recorded a phantom `committed(101)` mapping, and BRICKED the
    /// artifact (head → 101, every later promote conflicts forever).
    #[tokio::test]
    async fn promote_rejects_leapfrog_band_zero_write() {
        let (store, a) = fresh().await;
        // A single committed(1) row → head band 1, session band max(1,1) = 1.
        seed(
            &store,
            &a,
            "keep",
            Snapshot::committed(1).unwrap().value(),
            "v0",
        )
        .await;

        for band in [2_i64, 3, 100] {
            let err = store
                .promote_working(
                    fixture::promotion(
                        &store,
                        PromoteWorking {
                            position: hylla_test_support::fixtures::fixture_publication_position(),
                            artifact: a.clone(),
                            band,
                            version: Some(ReleaseStamp::semver_bitpack(RELEASE + band)),
                            label: Some("PHANTOM".into()),
                            git_hash: None,
                            source_git_hash: None,
                        },
                    )
                    .await,
                )
                .await
                .expect_err("band ahead of session must reject");
            assert!(
                matches!(
                    err,
                    SqliteError::PromoteBandLeapfrog { band: b, session_band }
                        if b == band && session_band == 1
                ),
                "band {band} over head 1 → PromoteBandLeapfrog{{session_band:1}}, got {err:?}"
            );
        }

        // ZERO writes across every rejected leapfrog: the committed(1) row is
        // byte-intact (still open at committed(1)) and NO phantom mapping exists.
        let (total, open, open_start) = row_state(&store, id_of(&a, "keep").as_str()).await;
        assert_eq!(
            (total, open, open_start),
            (1, 1, Some(Snapshot::committed(1).unwrap().value())),
            "committed(1) HEAD untouched"
        );
        assert!(
            store
                .snapshot_versions(&a)
                .await
                .expect("mapping")
                .is_empty(),
            "no phantom mapping recorded for a leapfrog band"
        );
    }

    /// EXACT session band passes at an arbitrary head (not just band 2): the
    /// leapfrog guard rejects `> session_band`, never `== session_band`. Over a
    /// committed(5) HEAD the session band is 5, so a first edit mints
    /// working(5,1) and `promote(5)` commits committed(6) — proving the guard
    /// does not over-reject the legal exact band.
    #[tokio::test]
    async fn promote_accepts_exact_session_band_at_higher_head() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "n",
            Snapshot::committed(5).unwrap().value(),
            "v0",
        )
        .await;
        let r = store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "n", 0, "v1"),
                expected_snapshot: Snapshot::committed(5).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");
        assert_eq!(
            r.new_snapshot,
            Snapshot::working(5, 1).unwrap(),
            "first edit mints the session band 5 (== head)"
        );

        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 5,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("exact session band promotes");
        assert_eq!(report.committed_snapshot, Snapshot::committed(6).unwrap());
        assert_eq!(report.rows_promoted, 1, "the open working edit re-stamped");
        let (_, _, open_start) = row_state(&store, id_of(&a, "n").as_str()).await;
        assert_eq!(open_start, Some(Snapshot::committed(6).unwrap().value()));
    }

    /// F1 (close-the-class): `promote_working` is a durable ArtifactRef-keyed
    /// write outside any `ChangeSet::validate` path. An empty-field
    /// `req.artifact` (pub-field / serde bypass of `ArtifactRef::new`) is
    /// rejected FIRST with the typed `Validation(InvalidScope(EmptyArtifactId))`,
    /// ZERO writes — no phantom `snapshot_versions` mapping recorded.
    #[tokio::test]
    async fn promote_rejects_empty_scope_ref() {
        let (store, _a) = fresh().await;
        let bad_ref = ArtifactRef {
            artifact_id: "".into(),
            branch: "main".into(),
        };
        let err = store
            .promote_working(PromoteWorking {
                position: hylla_test_support::fixtures::fixture_publication_position(),
                artifact: bad_ref.clone(),
                band: 1,
                version: Some(ReleaseStamp::semver_bitpack(1)),
                label: Some("PHANTOM".into()),
                git_hash: None,
                source_git_hash: None,
            })
            .await
            .expect_err("an empty-artifact promote must reject before any durable write");
        assert!(
            matches!(
                err,
                SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(
                    hylla_model::ModelError::EmptyArtifactId
                )))
            ),
            "empty-artifact promote reject must be InvalidScope(EmptyArtifactId), got {err:?}"
        );
        assert!(
            store
                .snapshot_versions(&bad_ref)
                .await
                .expect("mapping read")
                .is_empty(),
            "a rejected empty-artifact promote records no phantom mapping"
        );
    }

    /// DL-79 head-band unify (fork A): a clean `promote(N)` advances the
    /// `artifacts.latest_version` COLUMN to `committed(N+1)` IN-TXN, and that
    /// column band EQUALS the derived committed head (`artifact_head_committed_band`)
    /// — divergence designed out. Pre-fix promote moved only the derived head and
    /// the column was never written (here: `get_artifact` would be `ArtifactNotFound`
    /// since neither the seed nor the promote touched the bookkeeping row).
    #[tokio::test]
    async fn promote_advances_latest_version_column_to_committed_head() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "edit",
            Snapshot::committed(1).unwrap().value(),
            "v0",
        )
        .await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "edit", 0, "v1"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");

        let report = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("promote 1");
        assert_eq!(report.committed_snapshot, Snapshot::committed(2).unwrap());

        // The COLUMN advanced to committed(2) (was never written pre-fix).
        let meta = store.get_artifact(&a).await.expect("artifact row seeded");
        assert_eq!(
            meta.latest_version,
            Snapshot::committed(2).unwrap(),
            "promote advances the latest_version column to committed(N+1)"
        );

        // The column band EQUALS the DERIVED committed head: a same-band tx read
        // of `artifact_head_committed_band` resolves committed(2)'s band.
        let derived_scope = hylla_model::Scope::Artifact(a.clone());
        let derived = store
            .conn
            .with_conn(move |conn| {
                let (scope_kind, artifact_id, branch) = crate::scope_columns(&derived_scope);
                crate::advance::artifact_head_committed_band(conn, scope_kind, artifact_id, branch)
            })
            .await
            .expect("derived head");
        assert_eq!(
            derived,
            meta.latest_version.band(),
            "column band == derived committed head band (no divergence)"
        );
        // The working edit and its promotion both moved windows: every end
        // they name is dated.
        crate::snapshot_time::assert_every_window_is_dated(&store).await;
    }

    /// DL-79 head-band unify (fork A): a FAILED promote leaves the column
    /// UNADVANCED — the in-txn column advance is the LAST write before commit, so
    /// any earlier reject drops the whole transaction with ZERO writes.
    ///
    /// DISCRIMINATOR (F4): the failing promote's target band must DIFFER from the
    /// current column, else the assertion is vacuous — a monotone no-op column
    /// write (target == column) can't be told apart from a real rollback. Here the
    /// column sits at committed(2) (after a clean first promote) and the FAILING
    /// promote is a leapfrog `band=3` targeting committed(4): a leaked/out-of-txn
    /// advance would push the column to committed(4), so asserting it stays
    /// committed(2) is a REAL rollback witness (pre-fix the second promote reused
    /// `band=1`, whose committed(2) target equalled the column — undetectable).
    #[tokio::test]
    async fn failed_promote_leaves_latest_version_column_unadvanced() {
        let (store, a) = fresh().await;
        seed(
            &store,
            &a,
            "edit",
            Snapshot::committed(1).unwrap().value(),
            "v0",
        )
        .await;
        store
            .advance_working(WorkingAdvance {
                node: located_node(&a, "edit", 0, "v1"),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: HashHex::parse(REGION_A).unwrap(),
            })
            .await
            .expect("first edit");
        store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 1,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect("first promote");
        // Column now at committed(2) from the first promote; session band = 2.
        assert_eq!(
            store.get_artifact(&a).await.unwrap().latest_version,
            Snapshot::committed(2).unwrap()
        );

        // FAILING promote whose target band WOULD advance the column: `band=3` is
        // a leapfrog over the session band 2, targeting committed(4) — committed(4)
        // != the current column committed(2). The leapfrog guard rejects it BEFORE
        // the mapping insert / column write.
        let err = store
            .promote_working(
                fixture::promotion(
                    &store,
                    PromoteWorking {
                        position: hylla_test_support::fixtures::fixture_publication_position(),
                        artifact: a.clone(),
                        band: 3,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: None,
                    },
                )
                .await,
            )
            .await
            .expect_err("leapfrog promote must reject");
        assert!(matches!(err, SqliteError::PromoteBandLeapfrog { .. }));

        // Column UNADVANCED (rollback, zero writes) — still committed(2), NOT the
        // committed(4) the failing promote's target would have advanced it to.
        assert_eq!(
            store.get_artifact(&a).await.unwrap().latest_version,
            Snapshot::committed(2).unwrap(),
            "a failed promote never advances the latest_version column"
        );
    }
}
