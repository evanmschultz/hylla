//! `LibsqlStorage::promote_working` — the GDD commit primitive (F6/F7 ruling):
//! the THIRD write entrypoint that collapses a finished session's working band
//! `N` into durable committed band `N+1` in ONE atomic transaction.
//!
//! A GDD edit session accumulates its in-progress state in the working band via
//! [`crate::advance`] (open working rows at `working(N, seq)`, plus closed
//! residue from mid-session deletes). At `hylla_gdd_commit` time the whole band
//! is promoted at once:
//!
//! - OPEN working rows (`version_start` strictly inside band `N`,
//!   `version_end IS NULL`) RE-STAMP to `committed(N+1)` — the edits and
//!   session-created nodes become the new committed HEAD.
//! - CLOSED working residue (a `version_start` inside band `N` whose window is
//!   closed) is DELETED — a create-then-delete / edit-then-delete node that
//!   never reached commit does not persist (SPEC: "uncommitted GDD-only states
//!   do not persist"). A CLOSED *committed*-band row (`version_start =
//!   committed(N)`, closed by a first-edit or a mid-session delete) is NOT
//!   inside the band's open interval, so it is neither re-stamped nor deleted —
//!   it survives as durable history, keeping `as_of committed(N)` reads intact.
//! - The write-once `snapshot_versions` mapping is recorded at `committed(N+1)`.
//!
//! All-or-nothing: every step runs under ONE `IMMEDIATE` transaction, so a
//! double-commit (the mapping key already exists) or any backend failure rolls
//! the whole thing back with ZERO writes. The write-once mapping IS the
//! double-commit guard — a second promote of the same band is a typed
//! [`LibsqlError::SnapshotVersionConflict`], never a silent re-open of the
//! retired band.
//!
//! Only the `nodes` table carries a working band; edges land committed through
//! [`crate::apply`] and have no working residue, so promotion touches `nodes`
//! only.

use hylla_model::Snapshot;
use hylla_storage::{PromoteReport, PromoteWorking};
use libsql::TransactionBehavior;

use crate::{LibsqlError, LibsqlStorage, scope_columns};

impl LibsqlStorage {
    /// Promotes GDD working band `N` (`req.band`) to committed band `N+1`
    /// atomically. See the module doc and
    /// [`hylla_storage::Storage::promote_working`] for the re-stamp / delete /
    /// record contract this satisfies.
    ///
    /// `committed(N+1)` is derived through the domain model
    /// ([`Snapshot::committed`] on `band + 1`, both `checked_`), so a top-band
    /// overflow is a typed [`LibsqlError::Snapshot`], never a wrapped `i64`.
    /// The working-band open interval is `(N*SCALE, (N+1)*SCALE)` exclusive at
    /// both ends: it excludes `committed(N)` itself (so a closed committed-band
    /// history row is untouched) and every committed band `≠ N`.
    ///
    /// # Errors
    /// - [`LibsqlError::SnapshotVersionConflict`] if band `N+1`'s mapping row
    ///   already exists (double-commit) — the `ON CONFLICT DO NOTHING` insert
    ///   affects zero rows and the transaction drops with zero writes.
    /// - [`LibsqlError::Snapshot`] on `committed(N+1)` band overflow.
    /// - [`LibsqlError::Backend`] on a libsql driver failure — the transaction
    ///   drops uncommitted.
    pub async fn promote_working(&self, req: PromoteWorking) -> Result<PromoteReport, LibsqlError> {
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

        let scope = hylla_model::Scope::Artifact(req.artifact.clone());
        let (scope_kind, artifact_id, branch) = scope_columns(&scope);

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;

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
        let recorded = tx
            .execute(
                "INSERT INTO snapshot_versions
                    (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(artifact_id, branch, snapshot) DO NOTHING",
                (
                    artifact_id,
                    branch,
                    committed_snapshot.value(),
                    version,
                    scheme,
                    req.label.as_deref(),
                    req.git_hash.as_deref(),
                ),
            )
            .await?;
        if recorded == 0 {
            return Err(LibsqlError::SnapshotVersionConflict {
                artifact: req.artifact,
                snapshot: committed_snapshot.value(),
            });
        }

        // RE-STAMP open working rows of band N to committed(N+1). The
        // `version_start > band_scale AND < next_scale` interval selects exactly
        // the working seqs `1..SCALE` and excludes committed(N) (= band_scale),
        // so a closed committed history row is never touched. No PK collision:
        // band N+1 is a fresh committed band with no prior row.
        let rows_promoted = tx
            .execute(
                "UPDATE nodes SET version_start = ?1
                 WHERE scope_kind = ?2 AND artifact_id = ?3 AND branch = ?4
                   AND version_start > ?5 AND version_start < ?6
                   AND version_end IS NULL",
                (
                    next_scale,
                    scope_kind,
                    artifact_id,
                    branch,
                    band_scale,
                    next_scale,
                ),
            )
            .await?;

        // DELETE closed working residue of band N (mid-session create/edit-
        // then-delete states that never commit). The re-stamped rows are now at
        // `version_start = next_scale` (NOT < next_scale) and open, so they can
        // never match this closed-row delete.
        let residue_deleted = tx
            .execute(
                "DELETE FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND version_start > ?4 AND version_start < ?5
                   AND version_end IS NOT NULL",
                (scope_kind, artifact_id, branch, band_scale, next_scale),
            )
            .await?;

        tx.commit().await?;
        Ok(PromoteReport {
            committed_snapshot,
            rows_promoted,
            residue_deleted,
        })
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
        // pre-existing GDD working-band rows the public `apply` now rejects.
        store
            .seed_raw(changeset(a, located_node(a, segment, snapshot, name)))
            .await
            .expect("seed row");
    }

    /// `(total rows, open rows)` for the identity, plus the single open row's
    /// `version_start` when present.
    async fn row_state(store: &LibsqlStorage, id: &str) -> (i64, i64, Option<i64>) {
        let mut rows = store
            .conn
            .query(
                "SELECT COUNT(*), COUNT(*) FILTER (WHERE version_end IS NULL) FROM nodes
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
                "SELECT version_start FROM nodes WHERE node_id = ?1 AND version_end IS NULL",
                [id],
            )
            .await
            .expect("open-row query");
        let open_start = ors
            .next()
            .await
            .expect("open fetch")
            .map(|r| r.get::<i64>(0).expect("version_start"));
        (total, open, open_start)
    }

    fn id_of(a: &ArtifactRef, segment: &str) -> NodeId {
        NodeIdBuilder::new(a).segment(segment).build()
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
            .promote_working(PromoteWorking {
                artifact: a.clone(),
                band: 2,
                version: Some(ReleaseStamp::semver_bitpack(42)),
                label: Some("v1.2.3".into()),
                git_hash: Some("deadbeef".into()),
            })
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
            Some(ReleaseStamp::semver_bitpack(42)),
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
            .promote_working(PromoteWorking {
                artifact: a.clone(),
                band: 2,
                version: None,
                label: None,
                git_hash: Some("cafef00d".into()),
            })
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
        assert!(matches!(err, LibsqlError::NodeNotFound { .. }));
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
            .promote_working(PromoteWorking {
                artifact: a.clone(),
                band: 2,
                version: Some(ReleaseStamp::semver_bitpack(1)),
                label: None,
                git_hash: None,
            })
            .await
            .expect("first promote");

        // A second promote at band 2 targets committed(3) — mapping exists.
        let err = store
            .promote_working(PromoteWorking {
                artifact: a.clone(),
                band: 2,
                version: Some(ReleaseStamp::semver_bitpack(99)),
                label: Some("WRONG".into()),
                git_hash: None,
            })
            .await
            .expect_err("second promote must conflict");
        assert!(matches!(
            err,
            LibsqlError::SnapshotVersionConflict { artifact, snapshot }
                if artifact == a && snapshot == Snapshot::committed(3).unwrap().value()
        ));

        // Zero writes: the mapping is byte-intact (version 1, not 99), and the
        // promoted edit row is untouched at committed(3).
        let rows = store.snapshot_versions(&a).await.expect("mapping read");
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].version,
            Some(ReleaseStamp::semver_bitpack(1)),
            "conflict never overwrote mapping"
        );
        let (_, _, open_start) = row_state(&store, id_of(&a, "edit").as_str()).await;
        assert_eq!(open_start, Some(Snapshot::committed(3).unwrap().value()));
    }

    /// Promotion is branch-scoped: a same-band working row on a DIFFERENT branch
    /// is untouched (the interval predicate is keyed by artifact+branch).
    #[tokio::test]
    async fn promote_does_not_touch_other_branch_working_rows() {
        let store = LibsqlStorage::open_in_memory().await.expect("open");
        store.ensure_schema().await.expect("schema");
        let main = ArtifactRef::new("github.com/me/x", "main").unwrap();
        let dev = ArtifactRef::new("github.com/me/x", "dev").unwrap();
        seed(
            &store,
            &main,
            "n",
            Snapshot::working(2, 1).unwrap().value(),
            "main-w",
        )
        .await;
        seed(
            &store,
            &dev,
            "n",
            Snapshot::working(2, 1).unwrap().value(),
            "dev-w",
        )
        .await;

        let report = store
            .promote_working(PromoteWorking {
                artifact: main.clone(),
                band: 2,
                version: None,
                label: None,
                git_hash: None,
            })
            .await
            .expect("promote main");
        assert_eq!(report.rows_promoted, 1);

        // dev's working row is untouched at working(2,1).
        let mut rows = store
            .conn
            .query(
                "SELECT version_start FROM nodes WHERE branch = 'dev' AND node_id = ?1",
                [id_of(&dev, "n").as_str()],
            )
            .await
            .expect("dev query");
        let vs: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(
            vs,
            Snapshot::working(2, 1).unwrap().value(),
            "dev branch untouched"
        );
    }
}
