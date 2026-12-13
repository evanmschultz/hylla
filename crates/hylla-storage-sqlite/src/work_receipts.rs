use hylla_model::{NodeId, Scope};
use hylla_storage::{
    BoardFormat, WorkReceiptProjectionState, WorkReceiptRoute, WorkReceiptStage, WorkReceiptStamp,
    WorkReceiptStamped,
};
use rusqlite::OptionalExtension;

use crate::window::{Layout, PerLayout, per_layout};
use crate::{SqliteError, SqliteStorage, scope_columns};

/// Records one stage time, keeping a time already recorded. The stage's time
/// is bound only into its own column, so the conflict `WHERE` writes the row
/// only when that stage is new; otherwise nothing changes, not even `seq`.
const STAMP_WORK_RECEIPT_SQL: &str = "INSERT INTO work_receipts
     (item, recipient, delivered_at, received_at, pushed_at, seq)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
     ON CONFLICT (item, recipient) DO UPDATE SET
       delivered_at = COALESCE(delivered_at, excluded.delivered_at),
       received_at = COALESCE(received_at, excluded.received_at),
       pushed_at = COALESCE(pushed_at, excluded.pushed_at),
       seq = excluded.seq
     WHERE (excluded.delivered_at IS NOT NULL AND delivered_at IS NULL)
        OR (excluded.received_at IS NOT NULL AND received_at IS NULL)
        OR (excluded.pushed_at IS NOT NULL AND pushed_at IS NULL)";

/// Deletes the rows of the items in one window (`?1`, a JSON array of ids)
/// that have no open node row in the scope (`?2`-`?4`). The table has no
/// scope column, because a Compact file is one board; the scope bounds only
/// the node rows that keep an item's rows.
pub(crate) const REMOVE_ROWS_OF_CLOSED_ITEMS_SQL: PerLayout = per_layout!(|w| concat!(
    "DELETE FROM work_receipts
     WHERE item IN (SELECT value FROM json_each(?1))
       AND NOT EXISTS (SELECT 1 FROM nodes
            WHERE nodes.scope_kind = ?2 AND nodes.artifact_id = ?3 AND nodes.branch = ?4
              AND nodes.node_id = work_receipts.item AND ",
    w::open!("nodes."),
    ")"
));

/// How many ids one delete binds, as one JSON array, so a batch of any size
/// stays under SQLite's variable limit.
const REMOVE_WINDOW: usize = 256;

/// Inside `tx`, deletes every receipt row of each item in `closed` that has
/// no open node row in the scope once the caller's batch is written; an id
/// that still has an open node row keeps its rows. The caller runs it after
/// its batch and before its commit, so the rows go in the same write as the
/// item, and a rollback keeps every row. Each removal raises the change floor through
/// `work_receipts_removed_raise_floor`, so the high-water mark never falls.
/// Returns how many rows went.
///
/// # Errors
/// [`SqliteError::Json`] or [`SqliteError::Backend`]; the caller's
/// transaction then rolls back.
pub(crate) fn remove_rows_of_closed_items<'a>(
    tx: &rusqlite::Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    closed: impl IntoIterator<Item = &'a NodeId>,
) -> Result<usize, SqliteError> {
    let mut items: Vec<&str> = closed.into_iter().map(NodeId::as_str).collect();
    if items.is_empty() {
        return Ok(0);
    }
    items.sort_unstable();
    items.dedup();
    let mut delete = tx.prepare_cached(REMOVE_ROWS_OF_CLOSED_ITEMS_SQL.get(layout))?;
    let mut removed = 0;
    for window in items.chunks(REMOVE_WINDOW) {
        let window = serde_json::to_string(window)?;
        removed += delete.execute((window.as_str(), scope_kind, artifact_id, branch))?;
    }
    Ok(removed)
}

impl SqliteStorage {
    /// Backs [`hylla_storage::Storage::stamp_work_receipts`]. One `BEGIN
    /// IMMEDIATE` transaction reads the high-water mark under the write lock,
    /// takes the next committed band as the batch's number, records each new
    /// stage at it, and bumps the scope's mutation epoch when any row changed,
    /// as every other board write does. A call that records nothing commits
    /// nothing and uses no number.
    ///
    /// # Errors
    /// [`SqliteError::CompactOnly`], [`SqliteError::BoardFormatUnread`] or
    /// [`SqliteError::WorkReceiptsNeedArtifactScope`] before any statement;
    /// [`SqliteError::WorkReceiptStampInvalid`] for an empty recipient or time;
    /// [`SqliteError::Backend`] on a SQLite failure, the batch rolled back.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn stamp_work_receipts(
        &self,
        scope: &Scope,
        stamps: &[WorkReceiptStamp],
    ) -> Result<WorkReceiptStamped, SqliteError> {
        self.require_compact_receipts(scope)?;
        let Scope::Artifact(artifact) = scope else {
            return Err(SqliteError::WorkReceiptsNeedArtifactScope);
        };
        for (index, stamp) in stamps.iter().enumerate() {
            let field = if stamp.recipient.is_empty() {
                "recipient"
            } else if stamp.at.is_empty() {
                "at"
            } else {
                continue;
            };
            return Err(SqliteError::WorkReceiptStampInvalid { index, field });
        }
        if stamps.is_empty() {
            return Ok(WorkReceiptStamped {
                seq: None,
                written: Vec::new(),
            });
        }
        let artifact = artifact.clone();
        let scope = scope.clone();
        let stamps = stamps.to_vec();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                let (kind, artifact_id, branch) = scope_columns(&scope);
                let high = crate::reads::scope_high_water(
                    &tx,
                    kind,
                    artifact_id,
                    branch,
                    BoardFormat::Compact,
                    None,
                )?;
                let seq = high.next_committed()?;
                let mut written = Vec::with_capacity(stamps.len());
                {
                    let mut upsert = tx.prepare_cached(STAMP_WORK_RECEIPT_SQL)?;
                    for stamp in &stamps {
                        let at = |stage| (stamp.stage == stage).then_some(stamp.at.as_str());
                        let changed = upsert.execute((
                            stamp.item.as_str(),
                            stamp.recipient.as_str(),
                            at(WorkReceiptStage::Delivered),
                            at(WorkReceiptStage::Received),
                            at(WorkReceiptStage::Pushed),
                            seq.value(),
                        ))?;
                        written.push(changed == 1);
                    }
                }
                if !written.contains(&true) {
                    // Nothing changed: the transaction ends with no write.
                    tx.rollback()?;
                    return Ok(WorkReceiptStamped { seq: None, written });
                }
                crate::artifact_mutation::bump_mutation_epoch(&tx, &artifact)?;
                tx.commit()?;
                Ok(WorkReceiptStamped {
                    seq: Some(seq),
                    written,
                })
            })
            .await
    }

    pub async fn work_receipt_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<WorkReceiptProjectionState, SqliteError> {
        self.refuse_projection_on_compact()?;
        let scope = scope.clone();
        self.conn
            .with_read(move |conn| {
                let (kind, artifact, branch) = scope_columns(&scope);
                projection_state(conn, kind, artifact, branch)
            })
            .await
    }

    pub async fn work_addressed_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<WorkReceiptProjectionState, SqliteError> {
        self.refuse_projection_on_compact()?;
        let scope = scope.clone();
        self.conn
            .with_read(move |conn| {
                let (kind, artifact, branch) = scope_columns(&scope);
                addressed_state(conn, kind, artifact, branch)
            })
            .await
    }

    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn publish_work_addressed_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<bool, SqliteError> {
        self.refuse_projection_on_compact()?;
        let scope = scope.clone();
        let routes = routes.to_vec();
        let role = self.role;
        self.conn.with_conn(move |conn| {
            let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
            let (kind, artifact, branch) = scope_columns(&scope);
            if addressed_state(&tx, kind, artifact, branch)?.generation != generation { return Ok(false); }
            for table in ["work_addressed_routes", "work_addressed_versions"] {
                tx.execute(&format!("DELETE FROM {table} WHERE scope_kind=? AND artifact_id=? AND branch=?"), (kind, artifact, branch))?;
            }
            write_addressed_routes(&tx, kind, artifact, branch, &routes)?;
            tx.execute("INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation,validated_generation) VALUES(?,?,?,?,?) ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET validated_generation=excluded.validated_generation", (kind,artifact,branch,generation,generation))?;
            tx.commit()?;
            Ok(true)
        }).await
    }

    /// # Errors
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn publish_work_receipt_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[WorkReceiptRoute],
    ) -> Result<bool, SqliteError> {
        self.refuse_projection_on_compact()?;
        let scope = scope.clone();
        let routes = routes.to_vec();
        let role = self.role;
        self.conn.with_conn(move |conn| {
            let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
            let (kind, artifact, branch) = scope_columns(&scope);
            if projection_state(&tx, kind, artifact, branch)?.generation != generation {
                return Ok(false);
            }
            tx.execute("DELETE FROM work_receipt_routes WHERE scope_kind=? AND artifact_id=? AND branch=?", (kind, artifact, branch))?;
            write_routes(&tx, kind, artifact, branch, &routes)?;
            tx.execute(
                "INSERT INTO work_receipt_projection_state (scope_kind,artifact_id,branch,generation,validated_generation)
                 VALUES (?,?,?,?,?) ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET validated_generation=excluded.validated_generation",
                (kind, artifact, branch, generation, generation),
            )?;
            tx.commit()?;
            Ok(true)
        }).await
    }
}

pub(crate) fn projection_state(
    conn: &rusqlite::Connection,
    kind: &str,
    artifact: &str,
    branch: &str,
) -> Result<WorkReceiptProjectionState, SqliteError> {
    let state: Option<(i64, Option<i64>)> = conn.query_row(
        "SELECT generation,validated_generation FROM work_receipt_projection_state WHERE scope_kind=? AND artifact_id=? AND branch=?",
        (kind, artifact, branch), |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    let (generation, validated) = state.unwrap_or((0, None));
    Ok(WorkReceiptProjectionState {
        generation,
        ready: validated == Some(generation),
    })
}

pub(crate) fn write_routes(
    conn: &rusqlite::Connection,
    kind: &str,
    artifact: &str,
    branch: &str,
    routes: &[WorkReceiptRoute],
) -> Result<(), SqliteError> {
    for route in routes {
        conn.execute(
            "INSERT INTO work_receipt_routes (scope_kind,artifact_id,branch,node_id,snapshot_start,recipient)
             VALUES (?,?,?,?,?,?) ON CONFLICT(scope_kind,artifact_id,branch,node_id,snapshot_start) DO UPDATE SET recipient=excluded.recipient",
            (kind, artifact, branch, route.node_id.as_str(), route.snapshot_start.value(), &route.recipient),
        )?;
    }
    Ok(())
}

pub(crate) fn addressed_state(
    conn: &rusqlite::Connection,
    kind: &str,
    artifact: &str,
    branch: &str,
) -> Result<WorkReceiptProjectionState, SqliteError> {
    let state: Option<(i64, Option<i64>)> = conn.query_row("SELECT generation,validated_generation FROM work_addressed_projection_state WHERE scope_kind=? AND artifact_id=? AND branch=?", (kind,artifact,branch), |row| Ok((row.get(0)?,row.get(1)?))).optional()?;
    let (generation, validated) = state.unwrap_or((0, None));
    Ok(WorkReceiptProjectionState {
        generation,
        ready: validated == Some(generation),
    })
}

pub(crate) fn write_addressed_routes(
    conn: &rusqlite::Connection,
    kind: &str,
    artifact: &str,
    branch: &str,
    routes: &[hylla_storage::WorkAddressedRoute],
) -> Result<(), SqliteError> {
    for route in routes {
        conn.execute("DELETE FROM work_addressed_routes WHERE scope_kind=? AND artifact_id=? AND branch=? AND node_id=? AND snapshot_start=?", (kind,artifact,branch,route.node_id.as_str(),route.snapshot_start.value()))?;
        conn.execute("INSERT INTO work_addressed_versions(scope_kind,artifact_id,branch,node_id,snapshot_start,validation_content) VALUES(?,?,?,?,?,?) ON CONFLICT(scope_kind,artifact_id,branch,node_id,snapshot_start) DO UPDATE SET validation_content=excluded.validation_content", (kind,artifact,branch,route.node_id.as_str(),route.snapshot_start.value(),&route.validation_content))?;
        for recipient in &route.recipients {
            conn.execute("INSERT INTO work_addressed_routes(scope_kind,artifact_id,branch,node_id,snapshot_start,recipient) VALUES(?,?,?,?,?,?)", (kind,artifact,branch,route.node_id.as_str(),route.snapshot_start.value(),recipient))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod remove_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::{ArtifactRef, Snapshot};
    use hylla_test_support::fixtures::{make_changeset, make_node};

    #[tokio::test]
    async fn addressed_publication_is_generation_checked_and_scope_complete() {
        use hylla_storage::WorkAddressedRoute;
        let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let other = Scope::Artifact(ArtifactRef::new("hylla.work", "other").expect("other"));
        let mut node = make_node(
            &artifact,
            "addressed-publish",
            Snapshot::committed(1).expect("pin").value(),
        );
        node.core.kind = "work.comment".into();
        let route = WorkAddressedRoute {
            node_id: node.core.id.clone(),
            snapshot_start: node.version.snapshot_start,
            validation_content: "{}".into(),
            recipients: vec!["reader".into()],
        };
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("source");
        assert!(
            !storage
                .publish_work_addressed_routes(&scope, 0, std::slice::from_ref(&route))
                .await
                .expect("stale")
        );
        assert!(
            !storage
                .work_addressed_projection_state(&scope)
                .await
                .expect("incomplete")
                .ready
        );
        let generation = storage
            .work_addressed_projection_state(&scope)
            .await
            .expect("state")
            .generation;
        assert!(
            storage
                .publish_work_addressed_routes(&scope, generation, std::slice::from_ref(&route))
                .await
                .expect("current")
        );
        assert!(
            storage
                .publish_work_addressed_routes(&other, 0, &[route])
                .await
                .expect("other")
        );
        assert!(
            storage
                .publish_work_addressed_routes(&scope, generation, &[])
                .await
                .expect("replace")
        );
        storage
            .conn
            .with_read(|conn| {
                for table in ["work_addressed_routes", "work_addressed_versions"] {
                    let branches = conn
                        .prepare(&format!("SELECT branch FROM {table}"))?
                        .query_map([], |row| row.get::<_, String>(0))?
                        .collect::<Result<Vec<_>, _>>()?;
                    assert_eq!(branches, vec!["other"], "{table}");
                }
                Ok(())
            })
            .await
            .expect("scope replacement");
    }

    #[tokio::test]
    async fn addressed_cas_preserves_readiness_and_rolls_back_route_failure() {
        use hylla_storage::{CasExpectation, CasIntent, WorkAddressedRoute};
        use std::collections::BTreeMap;
        for ready in [false, true] {
            let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
                .await
                .expect("open");
            storage.ensure_schema().await.expect("schema");
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
            let scope = Scope::Artifact(artifact.clone());
            if ready {
                assert!(
                    storage
                        .publish_work_addressed_routes(&scope, 0, &[])
                        .await
                        .expect("initial")
                );
            }
            let at = Snapshot::committed(1).expect("pin");
            let mut node = make_node(&artifact, "addressed-cas", at.value());
            node.core.kind = "work.comment".into();
            node.core.content = Some("{}".into());
            let id = node.core.id.clone();
            let route = WorkAddressedRoute {
                node_id: id.clone(),
                snapshot_start: at,
                validation_content: "{}".into(),
                recipients: vec!["reader".into()],
            };
            let changes = make_changeset(scope.clone(), vec![node]);
            let expect = CasExpectation {
                node_id: id.clone(),
                expected_snapshot_start: at,
                intent: CasIntent::CreateGroup {
                    anchors: BTreeMap::new(),
                    moves: BTreeMap::new(),
                },
            };
            assert!(matches!(
                storage
                    .apply_work_addressed_forward(changes.clone(), expect.clone(), &[])
                    .await,
                Err(SqliteError::CasDrift {
                    cause: hylla_storage::CasDriftCause::MalformedIntent,
                    ..
                })
            ));
            let baseline = storage
                .work_addressed_projection_state(&scope)
                .await
                .expect("baseline");
            let mut evicting = changes.clone();
            evicting.evict_file_paths.push("unrelated".into());
            let mut wrong_id = route.clone();
            wrong_id.node_id = make_node(&artifact, "wrong-item", at.value()).core.id;
            let mut wrong_version = route.clone();
            wrong_version.snapshot_start = Snapshot::committed(2).expect("wrong pin");
            for (case, batch, routes) in [
                ("eviction", evicting, vec![route.clone()]),
                (
                    "surplus descriptor with complete coverage",
                    changes.clone(),
                    vec![route.clone(), wrong_id.clone()],
                ),
                ("wrong identity", changes.clone(), vec![wrong_id]),
                ("wrong version", changes.clone(), vec![wrong_version]),
                (
                    "duplicate descriptor",
                    changes.clone(),
                    vec![route.clone(), route.clone()],
                ),
            ] {
                let error = storage
                    .apply_work_addressed_forward(batch, expect.clone(), &routes)
                    .await
                    .expect_err(case);
                assert!(
                    matches!(
                        error,
                        SqliteError::CasDrift {
                            cause: hylla_storage::CasDriftCause::MalformedIntent,
                            ..
                        }
                    ),
                    "{case}: {error:?}"
                );
                assert_eq!(
                    storage
                        .work_addressed_projection_state(&scope)
                        .await
                        .expect("unchanged"),
                    baseline,
                    "{case}"
                );
                assert!(
                    matches!(
                        storage.get_node(&scope, &id).await,
                        Err(SqliteError::NodeNotFound { .. })
                    ),
                    "{case}"
                );
            }
            storage.conn.execute_batch("CREATE TRIGGER refuse_addressed BEFORE INSERT ON work_addressed_routes BEGIN SELECT RAISE(ABORT,'route refused'); END;").await.expect("inject");
            let error = storage
                .apply_work_addressed_forward(
                    changes.clone(),
                    expect.clone(),
                    std::slice::from_ref(&route),
                )
                .await
                .expect_err("route abort");
            assert!(matches!(error, SqliteError::Backend(_)), "{error:?}");
            assert!(matches!(
                storage.get_node(&scope, &id).await,
                Err(SqliteError::NodeNotFound { .. })
            ));
            assert_eq!(
                storage
                    .work_addressed_projection_state(&scope)
                    .await
                    .expect("rollback")
                    .ready,
                ready
            );
            storage
                .conn
                .execute_batch("DROP TRIGGER refuse_addressed")
                .await
                .expect("restore");
            let foreign =
                Scope::Artifact(ArtifactRef::new("hylla.work", "other").expect("foreign"));
            storage.conn.execute_batch("INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation,validated_generation) VALUES('artifact','hylla.work','other',17,NULL);").await.expect("incomplete foreign projection");
            let foreign_before = storage
                .work_addressed_projection_state(&foreign)
                .await
                .expect("foreign before");
            storage
                .apply_work_addressed_forward(changes, expect, &[route])
                .await
                .expect("accepted");
            assert_eq!(
                storage
                    .work_addressed_projection_state(&scope)
                    .await
                    .expect("maintained")
                    .ready,
                ready
            );
            let foreign_after = storage
                .work_addressed_projection_state(&foreign)
                .await
                .expect("foreign after");
            assert_eq!(foreign_after.generation, foreign_before.generation);
            assert!(
                !foreign_after.ready,
                "local CAS must not validate another scope"
            );
        }
    }

    #[tokio::test]
    async fn receipt_route_failure_rolls_back_graph_and_readiness() {
        for ready in [false, true] {
            receipt_cas_preserves_readiness(ready).await;
        }
    }

    async fn receipt_cas_preserves_readiness(ready: bool) {
        use hylla_model::{ConfidenceTier, Edge, EdgeFamily, SnapshotWindow};
        use hylla_storage::{CasExpectation, CasIntent};
        use std::collections::BTreeMap;

        let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let target = make_node(
            &artifact,
            "item",
            Snapshot::committed(1).expect("target pin").value(),
        );
        let target_id = target.core.id.clone();
        storage
            .apply(make_changeset(scope.clone(), vec![target]))
            .await
            .expect("existing target");
        let baseline = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("source generation");
        if ready {
            assert!(
                storage
                    .publish_work_receipt_routes(&scope, baseline.generation, &[])
                    .await
                    .expect("empty projection")
            );
        }
        let at = Snapshot::committed(2).expect("pin");
        let mut node = make_node(&artifact, "receipt", at.value());
        node.core.kind = "work.receipt".into();
        node.core.content = Some("{}".into());
        let id = node.core.id.clone();
        let route = WorkReceiptRoute {
            node_id: id.clone(),
            snapshot_start: at,
            recipient: "reader".into(),
        };
        let edge = Edge {
            from: id.clone(),
            to: target_id,
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("receipt_of".into()),
            scope: scope.clone(),
            algo_provenance: "fixture".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(at),
            span: None,
        };
        let mut changes = make_changeset(scope.clone(), vec![node]);
        changes.edges.push(edge);
        let expect = CasExpectation {
            node_id: id.clone(),
            expected_snapshot_start: at,
            intent: CasIntent::CreateGroup {
                anchors: BTreeMap::new(),
                moves: BTreeMap::new(),
            },
        };
        let mut existing = make_node(
            &artifact,
            "existing-receipt",
            Snapshot::committed(1).expect("existing pin").value(),
        );
        existing.core.kind = "work.receipt".into();
        let existing_route = WorkReceiptRoute {
            node_id: existing.core.id.clone(),
            snapshot_start: existing.version.snapshot_start,
            recipient: "original-reader".into(),
        };
        storage
            .apply(make_changeset(scope.clone(), vec![existing]))
            .await
            .expect("existing receipt");
        let existing_state = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("existing state");
        if ready {
            assert!(
                storage
                    .publish_work_receipt_routes(
                        &scope,
                        existing_state.generation,
                        std::slice::from_ref(&existing_route)
                    )
                    .await
                    .expect("existing projection")
            );
        }
        let baseline = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("baseline after existing receipt");
        let mut invalid = Vec::new();
        let mut surplus = existing_route.clone();
        surplus.recipient = "replacement-reader".into();
        invalid.push((
            "surplus existing receipt route",
            changes.clone(),
            vec![route.clone(), surplus],
        ));
        let mut batch = changes.clone();
        batch.evict_file_paths.push("unrelated".into());
        invalid.push(("eviction", batch, vec![route.clone()]));
        invalid.push(("missing route", changes.clone(), vec![]));
        let mut batch = changes.clone();
        batch.edges.clear();
        invalid.push(("missing edge", batch, vec![route.clone()]));
        let mut batch = changes.clone();
        let mut extra = batch.edges[0].clone();
        extra.to = make_node(&artifact, "extra-target", at.value()).core.id;
        batch.edges.push(extra);
        invalid.push(("extra edge", batch, vec![route.clone()]));
        let mut batch = changes.clone();
        batch.nodes[0].core.kind = "work.comment".into();
        invalid.push(("wrong kind", batch, vec![route.clone()]));
        let mut batch = changes.clone();
        batch.nodes[0].version = batch.nodes[0]
            .version
            .close(Snapshot::committed(3).expect("close"))
            .expect("window");
        batch.edges[0].version = batch.nodes[0].version;
        invalid.push(("closed receipt", batch, vec![route.clone()]));
        let mut wrong = route.clone();
        wrong.node_id = changes.edges[0].to.clone();
        invalid.push(("wrong route identity", changes.clone(), vec![wrong]));
        let mut wrong = route.clone();
        wrong.snapshot_start = Snapshot::committed(1).expect("wrong version");
        invalid.push(("wrong route version", changes.clone(), vec![wrong]));
        let mut batch = changes.clone();
        batch.edges[0].from = make_node(&artifact, "other-source", at.value()).core.id;
        invalid.push(("wrong edge source", batch, vec![route.clone()]));
        let mut batch = changes.clone();
        batch.edges[0].relation_kind = Some("on".into());
        invalid.push(("wrong edge kind", batch, vec![route.clone()]));
        let mut batch = changes.clone();
        batch.edges[0].version =
            SnapshotWindow::open(Snapshot::committed(3).expect("wrong edge version"));
        invalid.push(("wrong edge window", batch, vec![route.clone()]));
        for (case, batch, routes) in invalid {
            let refused = storage
                .apply_work_receipts_forward(batch, expect.clone(), &routes)
                .await
                .expect_err(case);
            assert!(
                matches!(
                    refused,
                    SqliteError::CasDrift {
                        cause: hylla_storage::CasDriftCause::MalformedIntent,
                        ..
                    }
                ),
                "{case}: {refused:?}"
            );
            assert_eq!(
                storage
                    .work_receipt_projection_state(&scope)
                    .await
                    .expect("unchanged state")
                    .generation,
                baseline.generation,
                "{case}"
            );
        }
        let existing_id = existing_route.node_id.as_str().to_owned();
        storage.conn.with_read(move |conn| {
            let recipients = conn.prepare("SELECT recipient FROM work_receipt_routes WHERE node_id=? ORDER BY recipient")?.query_map([existing_id.as_str()], |row| row.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            assert_eq!(recipients, if ready { vec!["original-reader".to_owned()] } else { vec![] });
            Ok(())
        }).await.expect("surplus route must not overwrite existing metadata");
        storage.conn.execute_batch("CREATE TRIGGER refuse_route BEFORE INSERT ON work_receipt_routes BEGIN SELECT RAISE(ABORT,'route refused'); END;").await.expect("failure injection");
        let refused = storage
            .apply_work_receipts_forward(
                changes.clone(),
                expect.clone(),
                std::slice::from_ref(&route),
            )
            .await
            .expect_err("route insert must abort");
        assert!(matches!(refused, SqliteError::Backend(_)), "{refused:?}");
        let state = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("rolled back state");
        assert_eq!(state.generation, baseline.generation);
        assert_eq!(state.ready, ready);
        assert!(matches!(
            storage.get_node(&scope, &id).await,
            Err(SqliteError::NodeNotFound { .. })
        ));
        storage
            .conn
            .execute_batch("DROP TRIGGER refuse_route;")
            .await
            .expect("restore");
        let foreign = Scope::Artifact(ArtifactRef::new("hylla.work", "other").expect("foreign"));
        storage.conn.execute_batch("INSERT INTO work_receipt_projection_state(scope_kind,artifact_id,branch,generation,validated_generation) VALUES('artifact','hylla.work','other',17,NULL);").await.expect("incomplete foreign projection");
        let foreign_before = storage
            .work_receipt_projection_state(&foreign)
            .await
            .expect("foreign before");
        storage
            .apply_work_receipts_forward(changes, expect, &[route])
            .await
            .expect("atomic receipt");
        assert_eq!(
            storage
                .work_receipt_projection_state(&scope)
                .await
                .expect("maintained")
                .ready,
            ready,
            "receipt CAS must not validate an incomplete projection"
        );
        let foreign_after = storage
            .work_receipt_projection_state(&foreign)
            .await
            .expect("foreign after");
        assert_eq!(foreign_after.generation, foreign_before.generation);
        assert!(
            !foreign_after.ready,
            "local CAS must not validate another scope"
        );
        assert_eq!(
            storage.get_node(&scope, &id).await.expect("node").core.id,
            id
        );
    }

    #[tokio::test]
    async fn publication_refuses_stale_generation_and_preserves_scope() {
        let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let foreign = Scope::Artifact(ArtifactRef::new("hylla.work", "other").expect("foreign"));
        let at = Snapshot::committed(1).expect("pin");
        let mut node = make_node(&artifact, "receipt", at.value());
        node.core.kind = "work.receipt".into();
        let route = WorkReceiptRoute {
            node_id: node.core.id.clone(),
            snapshot_start: at,
            recipient: "reader".into(),
        };
        let initial = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("initial");
        assert!(!initial.ready);
        storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect("write");
        assert!(
            !storage
                .publish_work_receipt_routes(
                    &scope,
                    initial.generation,
                    std::slice::from_ref(&route)
                )
                .await
                .expect("stale publication")
        );
        let current = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("current");
        assert!(!current.ready);
        assert!(
            storage
                .publish_work_receipt_routes(
                    &scope,
                    current.generation,
                    std::slice::from_ref(&route)
                )
                .await
                .expect("publication")
        );
        assert!(
            storage
                .work_receipt_projection_state(&scope)
                .await
                .expect("ready")
                .ready
        );
        assert!(
            !storage
                .work_receipt_projection_state(&foreign)
                .await
                .expect("isolated")
                .ready
        );
        assert!(
            storage
                .publish_work_receipt_routes(&scope, current.generation, &[route])
                .await
                .expect("repeat publication")
        );
        let stored = storage
            .conn
            .with_read(|conn| {
                conn.query_row("SELECT count(*) FROM work_receipt_routes", [], |row| {
                    row.get::<_, i64>(0)
                })
                .map_err(SqliteError::from)
            })
            .await
            .expect("route rows");
        assert_eq!(stored, 1);
        let foreign_route = WorkReceiptRoute {
            node_id: make_node(&artifact, "foreign-route", at.value()).core.id,
            snapshot_start: at,
            recipient: "other-reader".into(),
        };
        assert!(
            storage
                .publish_work_receipt_routes(&foreign, 0, std::slice::from_ref(&foreign_route))
                .await
                .expect("foreign publication")
        );
        assert!(
            storage
                .publish_work_receipt_routes(&scope, current.generation, &[])
                .await
                .expect("replace with empty")
        );
        let rows = storage.conn.with_read(|conn| {
            let mut statement = conn.prepare("SELECT branch,node_id,recipient FROM work_receipt_routes ORDER BY branch,node_id")?;
            let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?)))?;
            rows.collect::<Result<Vec<_>, _>>().map_err(SqliteError::from)
        }).await.expect("remaining routes");
        assert_eq!(
            rows,
            vec![(
                "other".into(),
                foreign_route.node_id.to_string(),
                "other-reader".into()
            )],
            "replace removes stale local routes but preserves the other branch"
        );
    }
}
