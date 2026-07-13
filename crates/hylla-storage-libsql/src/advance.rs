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

use hylla_model::{ChangeSetError, Locator, Node, Snapshot, SnapshotWindow, Validate};
use hylla_storage::{WorkingAdvance, WorkingAdvanceConflict, WorkingAdvanceReport};
use libsql::TransactionBehavior;

use crate::{LibsqlError, LibsqlStorage, scope_columns};

/// Builds a [`LibsqlError::WorkingAdvance`] for `node`'s identity with the
/// typed `conflict` discriminant — the one place the CAS rejects are minted so
/// the `id` is never forgotten.
fn advance_conflict(node: &Node, conflict: WorkingAdvanceConflict) -> LibsqlError {
    LibsqlError::WorkingAdvance {
        id: node.core.id.clone(),
        conflict,
    }
}

impl LibsqlStorage {
    /// Advances a GDD working-band edit for one node in place. See the module
    /// doc for the first-edit-vs-in-place inference and the compare-and-set
    /// contract; see [`hylla_storage::Storage::advance_working`] for the
    /// port-level guarantees this satisfies.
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
        // Validate the NEW node before opening a transaction: a bad edit is a
        // zero-write reject, never a half-written working row.
        req.node
            .validate()
            .map_err(ChangeSetError::from)
            .map_err(LibsqlError::Validation)?;

        let node = &req.node;
        let (scope_kind, artifact_id, branch) = scope_columns(&node.core.scope);
        let node_id = node.core.id.as_str();
        let expected = req.expected_snapshot;

        // Derive the new working snapshot up front so seq exhaustion fails LOUD
        // (`WorkingSeqOutOfRange`) before any row is touched — never a silent
        // wrap into band N+1. First edit (committed expectation) opens seq 1;
        // an in-place advance bumps seq by one within the same band.
        let (new_snapshot, first_edit) = if expected.is_working() {
            let seq = expected.value() % Snapshot::SCALE;
            (Snapshot::working(expected.band(), seq + 1)?, false)
        } else {
            (Snapshot::working(expected.band(), 1)?, true)
        };

        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;

        // CAS gate: read the single open row under the transaction's write
        // lock so the compare-then-write is race-free.
        let mut rows = tx
            .query(
                "SELECT version_start, locator_json, enrichment_json FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                   AND version_end IS NULL",
                (scope_kind, artifact_id, branch, node_id),
            )
            .await?;

        let Some(row) = rows.next().await? else {
            return Err(advance_conflict(node, WorkingAdvanceConflict::NoOpenRow));
        };
        let open_start: i64 = row.get(0)?;
        let locator_json: Option<String> = row.get(1)?;
        let carried_enrichment: Option<String> = row.get(2)?;

        // Exactly-one-open-row is the crate's identity invariant; a second open
        // row is corrupt lineage, surfaced loudly rather than advancing an
        // arbitrary one.
        if rows.next().await?.is_some() {
            return Err(advance_conflict(
                node,
                WorkingAdvanceConflict::MultipleOpenRows,
            ));
        }

        if open_start != expected.value() {
            return Err(advance_conflict(
                node,
                WorkingAdvanceConflict::StaleSeq {
                    expected: expected.value(),
                    actual: open_start,
                },
            ));
        }

        let Some(json) = &locator_json else {
            return Err(advance_conflict(node, WorkingAdvanceConflict::NoLocator));
        };
        let open_locator: Locator = serde_json::from_str(json)?;
        if open_locator.region_hash != req.expected_region_hash {
            return Err(advance_conflict(
                node,
                WorkingAdvanceConflict::RegionHash {
                    expected: req.expected_region_hash.as_str().to_string(),
                    actual: open_locator.region_hash.as_str().to_string(),
                },
            ));
        }

        // New-row content from the caller's NEW node (mirrors `apply_node`'s
        // projection of the optional locator into `file_path`/`locator_json`).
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
        let new_content = node.core.content.clone();
        let kind = node.core.kind.as_str();
        let name = node.core.name.as_str();

        let windows_closed = if first_edit {
            // FIRST edit: close the committed row at working(N,1) (forward
            // guard via the domain model, never a raw `<`), then insert ONE new
            // working row carrying the committed row's enrichment forward
            // (structural edit never mints or drops enrichment). The promoted
            // enrichment columns are projected from the SAME carried blob via
            // `json_extract`, byte-identical to `apply`'s projection (proven by
            // `schema`'s backfill test), so they can never disagree with it.
            SnapshotWindow::open(expected).close(new_snapshot)?;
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
                    open_start,
                ),
            )
            .await?;
            tx.execute(
                "INSERT INTO nodes
                    (scope_kind, artifact_id, branch, node_id, kind, name, file_path,
                     locator_json, version_start, version_end, enrichment_json,
                     enrichment_status, review_due, review_pass, content)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL, ?10,
                     json_extract(?10, '$.status'),
                     json_extract(?10, '$.review_due'),
                     json_extract(?10, '$.review_pass'),
                     ?11)",
                (
                    scope_kind,
                    artifact_id,
                    branch,
                    node_id,
                    kind,
                    name,
                    new_file_path,
                    new_locator_json,
                    new_snapshot.value(),
                    carried_enrichment,
                    new_content,
                ),
            )
            .await?;
            1
        } else {
            // IN-PLACE advance: UPDATE the open working row's snapshot + content
            // fields; NO new row (the identity's row count is unchanged) and
            // the enrichment columns are left intact (a working edit never
            // rewrites enrichment). The `version_start = ?` guard makes the
            // UPDATE a no-op only if the CAS above already rejected — which it
            // cannot reach here — so a 0-row update is impossible, not silent.
            tx.execute(
                "UPDATE nodes
                    SET version_start = ?1, kind = ?2, name = ?3, file_path = ?4,
                        locator_json = ?5, content = ?6
                 WHERE scope_kind = ?7 AND artifact_id = ?8 AND branch = ?9 AND node_id = ?10
                   AND version_start = ?11 AND version_end IS NULL",
                (
                    new_snapshot.value(),
                    kind,
                    name,
                    new_file_path,
                    new_locator_json,
                    new_content,
                    scope_kind,
                    artifact_id,
                    branch,
                    node_id,
                    open_start,
                ),
            )
            .await?;
            0
        };

        tx.commit().await?;
        Ok(WorkingAdvanceReport {
            new_snapshot,
            first_edit,
            windows_closed,
        })
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ChangeSet, Enrichment, EnrichmentStatus, HashHex, Locator, Node, NodeCore,
        NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotWindow,
    };
    use hylla_storage::{WorkingAdvance, WorkingAdvanceConflict};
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
            .apply(changeset(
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
            .apply(changeset(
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
            .apply(changeset(&a, located_node(&a, "n", seed, "seed", REGION_A)))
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
            .apply(changeset(&a, located_node(&a, "n", seed, "seed", REGION_A)))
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
            .apply(changeset(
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
            as_of_version: Some(Snapshot::committed(2).unwrap()),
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
            .apply(changeset(&a, located_node(&a, "n", top, "seed", REGION_A)))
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
            .apply(changeset(&a, seed))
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
}
