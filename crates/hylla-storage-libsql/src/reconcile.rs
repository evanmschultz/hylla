//! `LibsqlStorage::reconcile_working_band` — the V7 pre-ingest sweep that
//! removes stranded GDD working-band residue so a crashed/abandoned edit
//! session can never leak partial state into the next committed ingest.
//!
//! A GDD edit session accumulates in the working band (`crate::advance`): the
//! target's committed open row is CLOSED at `working(N,1)` and a successor
//! working row is opened; further edits advance that working row in place. A
//! clean end runs `promote_working` (commit) or an abandon (discard). If the
//! process instead crashes mid-session, the DB is left with:
//! - OPEN working rows (`version_start % SCALE != 0`, `version_end IS NULL`),
//! - CLOSED working residue (`version_start % SCALE != 0`, closed), and
//! - a COMMITTED row closed INTO the working band (`version_start % SCALE == 0`,
//!   `version_end % SCALE != 0`) — the pre-edit original, now invisible at HEAD.
//!
//! The sweep RESTORES committed HEAD by re-opening those committed rows, then
//! DELETES every working row, in ONE atomic transaction. It is the mirror of
//! `promote_working`'s residue-delete leg, except it discards the OPEN edits
//! too and reopens the closed committed originals rather than re-stamping the
//! working rows forward. Only the `nodes` table carries a working band; edges
//! land committed through `crate::apply` and have no working residue.
//!
//! `nodes_fts` and the vector index are kept in sync by the `AFTER UPDATE`/
//! `AFTER DELETE` triggers on `nodes` (`crate::search`), the same triggers
//! `promote_working`'s raw row surgery relies on — no manual FTS bookkeeping.

use hylla_model::{ArtifactRef, Scope, Snapshot};
use hylla_storage::ReconcileReport;
use libsql::TransactionBehavior;

use crate::{LibsqlError, LibsqlStorage, scope_columns};

impl LibsqlStorage {
    /// Sweeps stranded working-band rows for `r`, restoring committed HEAD and
    /// reporting exactly what was cleaned. See the module doc and
    /// [`hylla_storage::Storage::reconcile_working_band`] for the contract.
    ///
    /// `head_band` is the artifact's recorded committed head band (`0` on a
    /// first ingest) — used only to flag rows stranded in a band strictly ABOVE
    /// it ([`ReconcileReport::bands_ahead`], the `apply`/`upsert_artifact`
    /// non-atomicity signature). A working row's band is `version_start / SCALE`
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
    /// [`LibsqlError::Backend`] on a libsql driver failure — the transaction
    /// drops uncommitted (zero writes).
    pub async fn reconcile_working_band(
        &self,
        r: &ArtifactRef,
        head_band: i64,
    ) -> Result<ReconcileReport, LibsqlError> {
        let scale = Snapshot::SCALE;
        let scope = Scope::Artifact(r.clone());
        let (scope_kind, artifact_id, branch) = scope_columns(&scope);

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;

        // Detect bands stranded AHEAD of the artifact head (band-ahead crash
        // residual): distinct `version_start / SCALE` among working rows whose
        // band exceeds `head_band`. Collected BEFORE the delete so the
        // fail-loud signal is captured even though the same rows are then
        // removed. `?1` (SCALE) is reused; SQLite numbered params allow reuse.
        let mut bands_ahead = Vec::new();
        {
            let mut rows = tx
                .query(
                    "SELECT DISTINCT version_start / ?1 AS band FROM nodes
                     WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                       AND version_start >= ?1 AND version_start % ?1 != 0
                       AND version_start / ?1 > ?5
                     ORDER BY band",
                    (scale, scope_kind, artifact_id, branch, head_band),
                )
                .await?;
            while let Some(row) = rows.next().await? {
                bands_ahead.push(row.get::<i64>(0)?);
            }
        }

        // RE-OPEN committed rows closed INTO a working band: `version_start` on
        // a committed boundary, `version_end` a band-`>= 1` working snapshot.
        // This restores the pre-edit original to committed HEAD. A row closed at
        // a COMMITTED boundary (superseded by a later committed ingest) is
        // untouched, and the `version_end >= SCALE` guard leaves legacy raw
        // sub-`SCALE` window closes (MCP/fe-api time-travel history) intact.
        let committed_rows_reopened = tx
            .execute(
                "UPDATE nodes SET version_end = NULL
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND version_start % ?4 = 0
                   AND version_end IS NOT NULL
                   AND version_end >= ?4 AND version_end % ?4 != 0",
                (scope_kind, artifact_id, branch, scale),
            )
            .await?;

        // DELETE every GDD working row (band `>= 1`, off a committed boundary):
        // open edits AND closed residue. The `>= SCALE` guard spares legacy raw
        // sub-`SCALE` committed rows; the rows re-opened above have a committed
        // `version_start`, so they can never match this delete.
        let working_rows_removed = tx
            .execute(
                "DELETE FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND version_start >= ?4 AND version_start % ?4 != 0",
                (scope_kind, artifact_id, branch, scale),
            )
            .await?;

        tx.commit().await?;
        Ok(ReconcileReport {
            working_rows_removed,
            committed_rows_reopened,
            bands_ahead,
        })
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeId, NodeIdBuilder, Scope,
        Snapshot, SnapshotWindow,
    };
    use hylla_storage::WorkingAdvance;
    use pretty_assertions::assert_eq;

    use crate::LibsqlStorage;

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

    async fn fresh() -> (LibsqlStorage, ArtifactRef) {
        let store = LibsqlStorage::open_in_memory().await.expect("open");
        store.ensure_schema().await.expect("schema");
        (store, artifact())
    }

    async fn seed(
        store: &LibsqlStorage,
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
    async fn row_counts(store: &LibsqlStorage, id: &NodeId) -> (i64, i64) {
        let mut rows = store
            .conn
            .query(
                "SELECT COUNT(*), COUNT(*) FILTER (WHERE version_end IS NULL) FROM nodes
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
}
