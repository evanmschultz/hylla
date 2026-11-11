use hylla_model::Scope;
use hylla_storage::{WorkReceiptProjectionState, WorkReceiptRoute};
use rusqlite::{OptionalExtension, TransactionBehavior};

use crate::{SqliteError, SqliteStorage, scope_columns};

impl SqliteStorage {
    pub async fn work_receipt_projection_state(
        &self,
        scope: &Scope,
    ) -> Result<WorkReceiptProjectionState, SqliteError> {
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
        let scope = scope.clone();
        self.conn
            .with_read(move |conn| {
                let (kind, artifact, branch) = scope_columns(&scope);
                addressed_state(conn, kind, artifact, branch)
            })
            .await
    }

    pub async fn publish_work_addressed_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[hylla_storage::WorkAddressedRoute],
    ) -> Result<bool, SqliteError> {
        let scope = scope.clone();
        let routes = routes.to_vec();
        self.conn.with_conn(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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

    pub async fn publish_work_receipt_routes(
        &self,
        scope: &Scope,
        generation: i64,
        routes: &[WorkReceiptRoute],
    ) -> Result<bool, SqliteError> {
        let scope = scope.clone();
        let routes = routes.to_vec();
        self.conn.with_conn(move |conn| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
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
            "INSERT INTO work_receipt_routes (scope_kind,artifact_id,branch,node_id,version_start,recipient)
             VALUES (?,?,?,?,?,?) ON CONFLICT(scope_kind,artifact_id,branch,node_id,version_start) DO UPDATE SET recipient=excluded.recipient",
            (kind, artifact, branch, route.node_id.as_str(), route.version_start.value(), &route.recipient),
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
        conn.execute("DELETE FROM work_addressed_routes WHERE scope_kind=? AND artifact_id=? AND branch=? AND node_id=? AND version_start=?", (kind,artifact,branch,route.node_id.as_str(),route.version_start.value()))?;
        conn.execute("INSERT INTO work_addressed_versions(scope_kind,artifact_id,branch,node_id,version_start,validation_content) VALUES(?,?,?,?,?,?) ON CONFLICT(scope_kind,artifact_id,branch,node_id,version_start) DO UPDATE SET validation_content=excluded.validation_content", (kind,artifact,branch,route.node_id.as_str(),route.version_start.value(),&route.validation_content))?;
        for recipient in &route.recipients {
            conn.execute("INSERT INTO work_addressed_routes(scope_kind,artifact_id,branch,node_id,version_start,recipient) VALUES(?,?,?,?,?,?)", (kind,artifact,branch,route.node_id.as_str(),route.version_start.value(),recipient))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hylla_model::{ArtifactRef, ChangeSet, Node, Snapshot, SnapshotWindow, WorkEditPosition};
    use hylla_test_support::fixtures::{make_changeset, make_node};

    fn make_work_node(artifact: &ArtifactRef, segment: &str, at: Snapshot, kind: &str) -> Node {
        let mut node = make_node(artifact, segment, at.value());
        node.core.kind = kind.into();
        node.axes = WorkEditPosition::windows(node.version).expect("WORK axes");
        node
    }

    fn make_work_changeset(
        scope: Scope,
        at: Snapshot,
        nodes: Vec<Node>,
    ) -> ChangeSet<WorkEditPosition> {
        ChangeSet {
            scope,
            position: WorkEditPosition { edit: at },
            evict_file_paths: Vec::new(),
            nodes,
            edges: Vec::new(),
        }
    }

    #[tokio::test]
    async fn corpus_position_refuses_work_rows() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let node = make_work_node(
            &artifact,
            "corpus-refused",
            Snapshot::committed(1).expect("pin"),
            "work.comment",
        );
        let id = node.core.id.clone();
        let error = storage
            .apply(make_changeset(scope.clone(), vec![node]))
            .await
            .expect_err("corpus position must not write WORK rows");
        assert!(
            matches!(
                error,
                SqliteError::Validation(hylla_model::ChangeSetError::Temporal(
                    hylla_model::TemporalError::BatchPositionMismatch
                ))
            ),
            "{error:?}"
        );
        assert!(matches!(
            storage.get_node(&scope, &id).await,
            Err(SqliteError::NodeNotFound { .. })
        ));
    }

    #[tokio::test]
    async fn addressed_publication_is_generation_checked_and_scope_complete() {
        use hylla_storage::WorkAddressedRoute;
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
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
        let at = Snapshot::committed(1).expect("pin");
        let node = make_work_node(&artifact, "addressed-publish", at, "work.comment");
        let route = WorkAddressedRoute {
            node_id: node.core.id.clone(),
            version_start: node.version.version_start,
            validation_content: "{}".into(),
            recipients: vec!["reader".into()],
        };
        storage
            .apply_work_edit(make_work_changeset(scope.clone(), at, vec![node]))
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
            let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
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
            let mut node = make_work_node(&artifact, "addressed-cas", at, "work.comment");
            node.core.content = Some("{}".into());
            let id = node.core.id.clone();
            let route = WorkAddressedRoute {
                node_id: id.clone(),
                version_start: at,
                validation_content: "{}".into(),
                recipients: vec!["reader".into()],
            };
            let changes = make_work_changeset(scope.clone(), at, vec![node]);
            let expect = CasExpectation {
                node_id: id.clone(),
                expected_version_start: at,
                intent: CasIntent::CreateGroup {
                    anchors: BTreeMap::new(),
                    moves: BTreeMap::new(),
                },
            };
            let error = storage
                .apply_work_edit_forward(changes.clone(), expect.clone(), None, Some(&[]))
                .await
                .expect_err("missing addressed route");
            assert!(
                matches!(
                    error,
                    SqliteError::CasDrift {
                        cause: hylla_storage::CasDriftCause::MalformedIntent,
                        ..
                    }
                ),
                "{error:?}"
            );
            let baseline = storage
                .work_addressed_projection_state(&scope)
                .await
                .expect("baseline");
            let mut evicting = changes.clone();
            evicting.evict_file_paths.push("unrelated".into());
            let mut wrong_id = route.clone();
            wrong_id.node_id = make_node(&artifact, "wrong-item", at.value()).core.id;
            let mut wrong_version = route.clone();
            wrong_version.version_start = Snapshot::committed(2).expect("wrong pin");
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
                    .apply_work_edit_forward(batch, expect.clone(), None, Some(&routes))
                    .await
                    .expect_err(case);
                let expected_error = if case == "eviction" {
                    matches!(
                        error,
                        SqliteError::Validation(hylla_model::ChangeSetError::Temporal(
                            hylla_model::TemporalError::BatchPositionMismatch
                        ))
                    )
                } else {
                    matches!(
                        error,
                        SqliteError::CasDrift {
                            cause: hylla_storage::CasDriftCause::MalformedIntent,
                            ..
                        }
                    )
                };
                assert!(expected_error, "{case}: {error:?}");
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
                .apply_work_edit_forward(
                    changes.clone(),
                    expect.clone(),
                    None,
                    Some(std::slice::from_ref(&route)),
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
                .apply_work_edit_forward(changes, expect, None, Some(&[route]))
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
        use hylla_model::{ConfidenceTier, Edge, EdgeFamily};
        use hylla_storage::{CasExpectation, CasIntent};
        use std::collections::BTreeMap;

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let initial_at = Snapshot::committed(1).expect("target pin");
        let target = make_work_node(&artifact, "item", initial_at, "work.card");
        let target_id = target.core.id.clone();
        storage
            .apply_work_edit(make_work_changeset(scope.clone(), initial_at, vec![target]))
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
        let mut node = make_work_node(&artifact, "receipt", at, "work.receipt");
        node.core.content = Some("{}".into());
        let id = node.core.id.clone();
        let route = WorkReceiptRoute {
            node_id: id.clone(),
            version_start: at,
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
            axes: WorkEditPosition::windows(SnapshotWindow::open(at)).expect("WORK edge axes"),
            span: None,
        };
        let mut changes = make_work_changeset(scope.clone(), at, vec![node]);
        changes.edges.push(edge);
        let expect = CasExpectation {
            node_id: id.clone(),
            expected_version_start: at,
            intent: CasIntent::CreateGroup {
                anchors: BTreeMap::new(),
                moves: BTreeMap::new(),
            },
        };
        let existing = make_work_node(&artifact, "existing-receipt", initial_at, "work.receipt");
        let existing_route = WorkReceiptRoute {
            node_id: existing.core.id.clone(),
            version_start: existing.version.version_start,
            recipient: "original-reader".into(),
        };
        storage
            .apply_work_edit(make_work_changeset(
                scope.clone(),
                initial_at,
                vec![existing],
            ))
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
        let mut wrong = route.clone();
        wrong.node_id = changes.edges[0].to.clone();
        invalid.push(("wrong route identity", changes.clone(), vec![wrong]));
        let mut wrong = route.clone();
        wrong.version_start = Snapshot::committed(1).expect("wrong version");
        invalid.push(("wrong route version", changes.clone(), vec![wrong]));
        let mut batch = changes.clone();
        batch.edges[0].from = make_node(&artifact, "other-source", at.value()).core.id;
        invalid.push(("wrong edge source", batch, vec![route.clone()]));
        let mut batch = changes.clone();
        batch.edges[0].relation_kind = Some("on".into());
        invalid.push(("wrong edge kind", batch, vec![route.clone()]));
        for (case, batch, routes) in invalid {
            let refused = storage
                .apply_work_edit_forward(batch, expect.clone(), Some(&routes), None)
                .await
                .expect_err(case);
            let expected_error = if case == "eviction" {
                matches!(
                    refused,
                    SqliteError::Validation(hylla_model::ChangeSetError::Temporal(
                        hylla_model::TemporalError::BatchPositionMismatch
                    ))
                )
            } else {
                matches!(
                    &refused,
                    SqliteError::CasDrift {
                        cause: hylla_storage::CasDriftCause::MalformedIntent,
                        detail,
                        ..
                    } if detail == &if case == "wrong edge source" {
                        format!(
                            "CreateGroup edge {} -> {} must be an open edge FROM a created node at its version_start, or a move its anchored source names",
                            make_node(&artifact, "other-source", at.value()).core.id.as_str(),
                            changes.edges[0].to.as_str(),
                        )
                    } else {
                        "receipt projection write must cover exactly the receipt node and edge batch".to_owned()
                    }
                )
            };
            assert!(expected_error, "{case}: {refused:?}");
            assert!(
                matches!(
                    storage.get_node(&scope, &id).await,
                    Err(SqliteError::NodeNotFound { .. })
                ),
                "{case}"
            );
            assert_eq!(
                storage
                    .work_receipt_projection_state(&scope)
                    .await
                    .expect("unchanged state"),
                baseline,
                "{case}"
            );
            storage
                .conn
                .with_read(|conn| {
                    let count: i64 =
                        conn.query_row("SELECT count(*) FROM edges", [], |row| row.get(0))?;
                    assert_eq!(count, 0);
                    Ok(())
                })
                .await
                .expect("no edge writes");
        }
        let existing_id = existing_route.node_id.as_str().to_owned();
        storage.conn.with_read(move |conn| {
            let recipients = conn.prepare("SELECT recipient FROM work_receipt_routes WHERE node_id=? ORDER BY recipient")?.query_map([existing_id.as_str()], |row| row.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            assert_eq!(recipients, if ready { vec!["original-reader".to_owned()] } else { vec![] });
            Ok(())
        }).await.expect("surplus route must not overwrite existing metadata");
        storage.conn.execute_batch("CREATE TRIGGER refuse_route BEFORE INSERT ON work_receipt_routes BEGIN SELECT RAISE(ABORT,'route refused'); END;").await.expect("failure injection");
        let refused = storage
            .apply_work_edit_forward(
                changes.clone(),
                expect.clone(),
                Some(std::slice::from_ref(&route)),
                None,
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
            .apply_work_edit_forward(changes, expect, Some(&[route]), None)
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
    async fn receipt_descriptor_temporal_guards_under_structural_cas() {
        use hylla_model::{ConfidenceTier, Edge, EdgeFamily};
        use hylla_storage::{CasExpectation, CasIntent};
        use hylla_test_support::fixtures::make_located_node;

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        let artifact = ArtifactRef::new("hylla.work", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let initial_at = Snapshot::committed(1).expect("initial pin");
        let at = Snapshot::committed(2).expect("edit pin");
        let mut original =
            make_located_node(&artifact, "receipt", initial_at.value(), "ea797be75ac87c05");
        original.core.kind = "work.receipt".into();
        original.axes = WorkEditPosition::windows(original.version).expect("WORK axes");
        let id = original.core.id.clone();
        let expect = CasExpectation {
            node_id: id.clone(),
            expected_version_start: initial_at,
            intent: CasIntent::Structural {
                expected_region_hash: original
                    .core
                    .locator
                    .as_ref()
                    .expect("locator")
                    .region_hash
                    .clone(),
            },
        };
        let target = make_work_node(&artifact, "item", initial_at, "work.card");
        let target_id = target.core.id.clone();
        storage
            .apply_work_edit(make_work_changeset(
                scope.clone(),
                initial_at,
                vec![original.clone(), target],
            ))
            .await
            .expect("existing located receipt and target");
        let baseline = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("baseline");
        let mut node = original.clone();
        node.version = SnapshotWindow::open(at);
        node.axes = WorkEditPosition::windows(node.version).expect("WORK axes");
        node.core.content = Some("updated receipt".into());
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
            version: node.version,
            axes: node.axes,
            span: None,
        };
        let route = WorkReceiptRoute {
            node_id: id.clone(),
            version_start: at,
            recipient: "reader".into(),
        };
        let mut changes = make_work_changeset(scope.clone(), at, vec![node]);
        changes.edges.push(edge);

        // CreateGroup rejects closed rows before descriptor validation; Structural
        // permits committed close legs and anchors the accepted control to a locator.
        let mut closed = changes.clone();
        let end = Snapshot::committed(3).expect("close pin");
        closed.position.edit = end;
        closed.nodes[0].version = closed.nodes[0].version.close(end).expect("close");
        closed.nodes[0].axes =
            WorkEditPosition::windows(closed.nodes[0].version).expect("closed axes");
        closed.edges[0].version = closed.nodes[0].version;
        closed.edges[0].axes = closed.nodes[0].axes;
        let mut wrong_edge = changes.clone();
        wrong_edge.edges[0].version = SnapshotWindow::open(initial_at)
            .close(at)
            .expect("edge close");
        wrong_edge.edges[0].axes =
            WorkEditPosition::windows(wrong_edge.edges[0].version).expect("edge axes");
        // An open row at another edit cannot reach the descriptor guard: every
        // WORK row's start (or close) must equal the batch edit position.
        let mut wrong_position = changes.clone();
        wrong_position.edges[0].version = SnapshotWindow::open(initial_at);
        wrong_position.edges[0].axes =
            WorkEditPosition::windows(wrong_position.edges[0].version).expect("edge axes");
        for (case, batch) in [
            ("closed receipt", closed),
            ("closed edge window", wrong_edge),
            ("open edge at another edit", wrong_position),
        ] {
            let error = storage
                .apply_work_edit_forward(
                    batch,
                    expect.clone(),
                    Some(std::slice::from_ref(&route)),
                    None,
                )
                .await
                .expect_err(case);
            if case == "open edge at another edit" {
                assert!(
                    matches!(
                        error,
                        SqliteError::Validation(hylla_model::ChangeSetError::Temporal(
                            hylla_model::TemporalError::BatchPositionMismatch
                        ))
                    ),
                    "{case}: {error:?}"
                );
            } else {
                assert!(
                    matches!(&error, SqliteError::CasDrift { cause: hylla_storage::CasDriftCause::MalformedIntent, detail, .. } if detail == "receipt projection write must cover exactly the receipt node and edge batch"),
                    "{case}: {error:?}"
                );
            }
            assert_eq!(
                storage
                    .work_receipt_projection_state(&scope)
                    .await
                    .expect("unchanged state"),
                baseline,
                "{case}"
            );
            assert_eq!(
                storage
                    .get_node(&scope, &id)
                    .await
                    .expect("unchanged receipt"),
                original,
                "{case}"
            );
            storage
                .conn
                .with_read(|conn| {
                    for (table, expected) in
                        [("nodes", 2_i64), ("edges", 0), ("work_receipt_routes", 0)]
                    {
                        let count: i64 =
                            conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                                row.get(0)
                            })?;
                        assert_eq!(count, expected, "{table}");
                    }
                    Ok(())
                })
                .await
                .expect("no row writes");
        }
        storage
            .apply_work_edit_forward(changes, expect, Some(std::slice::from_ref(&route)), None)
            .await
            .expect("valid Structural receipt control");
        let stored = storage
            .get_node(&scope, &id)
            .await
            .expect("updated receipt");
        assert_eq!(stored.version.version_start, at);
        assert_eq!(stored.core.content.as_deref(), Some("updated receipt"));
        storage
            .conn
            .with_read(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT count(*) FROM edges WHERE relation_kind='receipt_of'",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(count, 1);
                let recipient: String =
                    conn.query_row("SELECT recipient FROM work_receipt_routes", [], |row| {
                        row.get(0)
                    })?;
                assert_eq!(recipient, "reader");
                Ok(())
            })
            .await
            .expect("accepted graph and route");
    }

    #[tokio::test]
    async fn publication_refuses_stale_generation_and_preserves_scope() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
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
        let node = make_work_node(&artifact, "receipt", at, "work.receipt");
        let route = WorkReceiptRoute {
            node_id: node.core.id.clone(),
            version_start: at,
            recipient: "reader".into(),
        };
        let initial = storage
            .work_receipt_projection_state(&scope)
            .await
            .expect("initial");
        assert!(!initial.ready);
        storage
            .apply_work_edit(make_work_changeset(scope.clone(), at, vec![node]))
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
            version_start: at,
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
