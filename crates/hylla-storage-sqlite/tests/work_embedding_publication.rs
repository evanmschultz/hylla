//! Atomic publication on the real Work adapter, with durable recovery anchors.

use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::{
    EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, Storage, StorageError,
    WorkEmbeddingAcceptedBatch, WorkEmbeddingDeclarationId, WorkEmbeddingJobError,
    WorkEmbeddingJobFence, WorkEmbeddingJobLease, WorkEmbeddingResultState,
};
use hylla_storage_sqlite::SqliteStorage;

const OWNER: &str = "11111111-1111-4111-8111-111111111111";
const OTHER: &str = "22222222-2222-4222-8222-222222222222";
const ATTEMPT: &str = "33333333-3333-4333-8333-333333333333";

fn scope() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").unwrap()
}
fn declaration() -> WorkEmbeddingDeclarationId {
    WorkEmbeddingDeclarationId::parse("a".repeat(64)).unwrap()
}
async fn open(path: &std::path::Path) -> SqliteStorage {
    let store = SqliteStorage::open_local(path).await.unwrap();
    store
        .configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap())
        .unwrap();
    store.ensure_schema().await.unwrap();
    store.ensure_vector_schema().await.unwrap();
    store.ensure_work_receipt_schema().await.unwrap();
    store
}
fn node(segment: &str) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&scope()).segment(segment).build(),
            scope: Scope::Artifact(scope()),
            kind: "work.Card".into(),
            name: segment.into(),
            content: Some(format!("real content for {segment}")),
            locator: Some(hylla_model::Locator {
                file_path: format!("{segment}.md").into(),
                start_byte: 0,
                end_byte: 10,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 10,
                region_hash: hylla_model::HashHex::parse("aaaaaaaaaaaaaaaa").unwrap(),
                file_raw_hash: hylla_model::HashHex::parse("bbbbbbbbbbbbbbbb").unwrap(),
                file_norm_hash: hylla_model::HashHex::parse("cccccccccccccccc").unwrap(),
            }),
            ..Default::default()
        },
        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        enrichment: None,
    }
}
fn changes(nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        scope: Scope::Artifact(scope()),
        nodes,
        edges: vec![],
        evict_file_paths: vec![],
    }
}
async fn accepted(store: &SqliteStorage) -> (WorkEmbeddingJobFence, String) {
    let nodes = vec![node("first"), node("second")];
    Storage::apply(store, changes(nodes.clone())).await.unwrap();
    let job = Storage::admit_work_embedding_job(store, &scope(), &declaration())
        .await
        .unwrap();
    let fence = Storage::claim_work_embedding_job(
        store,
        &job.uuid,
        OWNER,
        WorkEmbeddingJobLease {
            now_ms: 10,
            lease_until_ms: 20,
        },
    )
    .await
    .unwrap();
    let batch = WorkEmbeddingAcceptedBatch {
        job_uuid: job.uuid,
        attempt_uuid: ATTEMPT.into(),
        writes: nodes
            .iter()
            .map(|node| EmbeddingWrite {
                node_id: node.core.id.clone(),
                facet: EmbeddingFacet::Content,
                expected_version_start: node.version.version_start,
                expected_content_fingerprint: node.core.content_fingerprint(),
                outcome: EmbeddingOutcome::Embedded(vec![0.25, 0.0, 0.75]),
            })
            .collect(),
    };
    let result = Storage::checkpoint_work_embedding_result(store, &fence, batch, 11)
        .await
        .unwrap();
    assert_eq!(result.state, WorkEmbeddingResultState::Accepted);
    (fence, result.uuid)
}
#[tokio::test]
async fn accepted_attempt_pages_drain_without_payload_hydration_and_reject_stale_fences() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("work.db")).await;
    let (fence, _) = accepted(&store).await;
    let original = store
        .accepted_work_embedding_results(&fence, 12)
        .await
        .unwrap()
        .remove(0);
    for attempt in [
        "44444444-4444-4444-8444-444444444444",
        "55555555-5555-4555-8555-555555555555",
    ] {
        let mut batch = original.batch.clone();
        batch.attempt_uuid = attempt.into();
        store
            .checkpoint_work_embedding_result(&fence, batch, 12)
            .await
            .unwrap();
    }
    let limit = std::num::NonZeroU32::new(1).unwrap();
    let mut after = None;
    let mut attempts = Vec::new();
    loop {
        let page = store
            .accepted_work_embedding_attempts_page(&fence, 13, limit, after)
            .await
            .unwrap();
        assert!(page.items.len() <= 1);
        assert_eq!(page.truncated, page.next_cursor.is_some());
        attempts.extend(page.items);
        after = page.next_cursor;
        if after.is_none() {
            break;
        }
    }
    assert_eq!(
        attempts,
        [
            ATTEMPT,
            "44444444-4444-4444-8444-444444444444",
            "55555555-5555-4555-8555-555555555555"
        ]
    );
    assert!(matches!(
        store
            .accepted_work_embedding_attempts_page(&fence, 20, limit, None)
            .await,
        Err(hylla_storage_sqlite::SqliteError::WorkEmbeddingJob(
            WorkEmbeddingJobError::StaleFence
        ))
    ));
    let preserved = store
        .accepted_work_embedding_results(&fence, 14)
        .await
        .unwrap();
    assert_eq!(
        preserved.len(),
        3,
        "paging does not consume a paid checkpoint"
    );
    assert_eq!(preserved[0].uuid, original.uuid);
    assert!(preserved[0].batch == original.batch);
}

async fn publish(
    store: &SqliteStorage,
    fence: &WorkEmbeddingJobFence,
) -> hylla_storage::WorkEmbeddingJobResult {
    Storage::publish_work_embedding_accepted_attempt(
        store,
        fence,
        ATTEMPT,
        &scope(),
        &declaration(),
        12,
    )
    .await
    .unwrap()
}
#[tokio::test]
async fn accepted_replay_crosses_original_lease_only_with_live_renewal_and_keeps_checkpoint() {
    for renew_before_expiry in [false, true] {
        let dir = tempfile::tempdir().expect("fresh real adapter per control");
        let path = dir.path().join("work.db");
        let store = open(&path).await;
        let (original, result_uuid) = accepted(&store).await;
        let replay = SqliteStorage::accepted_work_embedding_results(&store, &original, 12)
            .await
            .expect("accepted checkpoint is recoverable before expiry");
        assert_eq!(replay.len(), 1);
        assert_eq!(replay[0].uuid, result_uuid);
        assert_eq!(replay[0].batch.attempt_uuid, ATTEMPT);
        assert_eq!(replay[0].batch.writes.len(), 2);
        assert!(
            vector_rows(&path).is_empty(),
            "accepted does not mean published"
        );

        let active = if renew_before_expiry {
            Storage::renew_work_embedding_job(
                &store,
                &original,
                WorkEmbeddingJobLease {
                    now_ms: 19,
                    lease_until_ms: 30,
                },
            )
            .await
            .expect("renew while the owner is live")
        } else {
            let error = Storage::renew_work_embedding_job(
                &store,
                &original,
                WorkEmbeddingJobLease {
                    now_ms: 21,
                    lease_until_ms: 30,
                },
            )
            .await
            .expect_err("discovery cannot repair an already expired lease");
            assert!(
                matches!(
                    error,
                    StorageError::WorkEmbeddingJob(WorkEmbeddingJobError::StaleFence)
                ),
                "{error:?}"
            );
            assert!(matches!(
                SqliteStorage::accepted_work_embedding_results(&store, &original, 21).await,
                Err(hylla_storage_sqlite::SqliteError::WorkEmbeddingJob(
                    WorkEmbeddingJobError::StaleFence
                ))
            ));
            assert!(vector_rows(&path).is_empty());
            Storage::claim_work_embedding_job(
                &store,
                &original.job_uuid,
                OTHER,
                WorkEmbeddingJobLease {
                    now_ms: 21,
                    lease_until_ms: 30,
                },
            )
            .await
            .expect("recovery owner claims expired job")
        };
        let recovered = SqliteStorage::accepted_work_embedding_results(&store, &active, 22)
            .await
            .expect("same accepted result survives beyond the original lease");
        assert_eq!(recovered.len(), 1);
        assert_eq!(recovered[0].uuid, result_uuid);
        assert_eq!(recovered[0].batch.attempt_uuid, ATTEMPT);
        assert_eq!(recovered[0].batch.writes, replay[0].batch.writes);
        let published = Storage::publish_work_embedding_accepted_attempt(
            &store,
            &active,
            ATTEMPT,
            &scope(),
            &declaration(),
            22,
        )
        .await
        .expect("publish checkpoint without another embedding result");
        assert_eq!(published.uuid, result_uuid);
        assert_eq!(published.state, WorkEmbeddingResultState::Published);
        let vectors = vector_rows(&path);
        assert_eq!(vectors.len(), 2);
        assert!(vectors.iter().all(|(_, _, bytes)| {
            *bytes
                == [0.25_f32, 0.0, 0.75]
                    .into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect::<Vec<_>>()
        }));
        assert!(
            SqliteStorage::accepted_work_embedding_results(&store, &active, 23)
                .await
                .expect("published checkpoint no longer needs replay")
                .is_empty()
        );
    }
}

fn inspect(path: &std::path::Path) -> rusqlite::Connection {
    rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
}
fn vector_rows(path: &std::path::Path) -> Vec<(String, String, Vec<u8>)> {
    inspect(path)
        .prepare("SELECT node_id,uuid,embedding FROM node_embeddings ORDER BY node_id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn publication_rows(path: &std::path::Path) -> Vec<Vec<Vec<rusqlite::types::Value>>> {
    let conn = inspect(path);
    [
        "SELECT * FROM node_embeddings ORDER BY node_id,facet,version_start",
        "SELECT * FROM work_embedding_coverage ORDER BY node_id,facet,version_start",
        "SELECT node_id,version_start,version_end,embedding_rejected FROM nodes ORDER BY node_id,version_start",
    ]
    .into_iter()
    .map(|sql| {
        let mut statement = conn.prepare(sql).unwrap();
        let columns = statement.column_count();
        statement
            .query_map([], |row| {
                (0..columns)
                    .map(|column| row.get::<_, rusqlite::types::Value>(column))
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    })
    .collect()
}

#[tokio::test]
async fn late_result_state_fault_rolls_back_vectors_coverage_and_rejects_then_same_attempt_retries()
{
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (fence, _) = accepted(&store).await;
    let initial = publish(&store, &fence).await;
    let mut batch = initial.batch.clone();
    batch.attempt_uuid = OTHER.into();
    batch.writes[0].outcome = EmbeddingOutcome::Embedded(vec![0.5, 0.5, 0.0]);
    batch.writes[1].outcome = EmbeddingOutcome::RejectedOverCap;
    let accepted = Storage::checkpoint_work_embedding_result(&store, &fence, batch, 12)
        .await
        .unwrap();
    assert_eq!(accepted.state, WorkEmbeddingResultState::Accepted);
    let before = publication_rows(&path);
    assert_eq!(before[0].len(), 2);
    assert_eq!(before[1].len(), 2);

    // The diagnostic can fire only after all three publication surfaces changed.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch(&format!(
        "CREATE TRIGGER publication_owned_late_state_fault
         BEFORE UPDATE OF state ON work_embedding_job_results
         WHEN OLD.uuid = '{uuid}'
         BEGIN
             SELECT CASE WHEN NEW.state = 'published'
                 AND EXISTS(SELECT 1 FROM node_embeddings WHERE node_id = '{first}'
                     AND version_end IS NULL AND embedding = X'0000003F0000003F00000000')
                 AND NOT EXISTS(SELECT 1 FROM node_embeddings WHERE node_id = '{second}' AND version_end IS NULL)
                 AND EXISTS(SELECT 1 FROM work_embedding_coverage WHERE result_uuid = '{uuid}' AND node_id = '{first}')
                 AND EXISTS(SELECT 1 FROM work_embedding_coverage WHERE result_uuid = '{uuid}' AND node_id = '{second}')
                 AND (SELECT count(uuid) FROM work_embedding_coverage WHERE result_uuid = '{uuid}') = 2
                 AND EXISTS(SELECT 1 FROM nodes WHERE node_id = '{second}' AND version_end IS NULL AND embedding_rejected = 1)
             THEN RAISE(ABORT, 'publication_owned_late_writes_observed')
             ELSE RAISE(ABORT, 'publication_owned_late_writes_missing') END;
         END;",
        uuid = accepted.uuid,
        first = node("first").core.id.as_str(),
        second = node("second").core.id.as_str(),
    ))
    .unwrap();
    let error = match store
        .publish_work_embedding_accepted_attempt(&fence, OTHER, &scope(), &declaration(), 12)
        .await
    {
        Ok(_) => panic!("late terminal-write fault must refuse publication"),
        Err(error) => error,
    };
    assert!(
        matches!(&error, hylla_storage_sqlite::SqliteError::Backend(_)),
        "expected a SQLite trigger failure, got {error:?}"
    );
    let diagnostic = match &error {
        hylla_storage_sqlite::SqliteError::Backend(backend) => backend.to_string(),
        _ => unreachable!("backend variant checked above"),
    };
    assert_eq!(
        diagnostic, "publication_owned_late_writes_observed",
        "the fault must observe actual writes, not preflight failure",
    );
    assert_eq!(publication_rows(&path), before);
    let recovered = Storage::work_embedding_result(&store, &fence, OTHER, 12)
        .await
        .unwrap()
        .unwrap();
    assert!(recovered == accepted);
    conn.execute_batch("DROP TRIGGER publication_owned_late_state_fault")
        .unwrap();
    let published = Storage::publish_work_embedding_accepted_attempt(
        &store,
        &fence,
        OTHER,
        &scope(),
        &declaration(),
        12,
    )
    .await
    .unwrap();
    assert_eq!(published.uuid, accepted.uuid);
    assert_eq!(published.state, WorkEmbeddingResultState::Published);
    let after = publication_rows(&path);
    assert_ne!(after, before);
    assert_eq!(after[0].len(), 1);
    assert_eq!(
        after[1].len(),
        2,
        "embedded and terminal over-cap outcomes both retain coverage"
    );
    assert_eq!(
        inspect(&path)
            .query_row(
                "SELECT count(uuid) FROM work_embedding_coverage WHERE result_uuid = ?1",
                [&accepted.uuid],
                |row| row.get::<_, i64>(0),
            )
            .unwrap(),
        2,
        "both coverage anchors belong to the retried accepted result"
    );
    let repeated = Storage::publish_work_embedding_accepted_attempt(
        &store,
        &fence,
        OTHER,
        &scope(),
        &declaration(),
        12,
    )
    .await
    .unwrap();
    assert!(repeated == published);
    assert_eq!(publication_rows(&path), after);
}

#[tokio::test]
async fn same_version_content_reapply_refuses_accepted_fingerprint_without_publication() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (fence, uuid) = accepted(&store).await;
    let original = node("second");
    let mut changed = original.clone();
    changed.core.content = Some("different bytes at the same snapshot".into());
    Storage::apply(&store, changes(vec![changed.clone()]))
        .await
        .unwrap();
    let current = Storage::get_node(&store, &Scope::Artifact(scope()), &original.core.id)
        .await
        .unwrap();
    assert_eq!(
        current.version.version_start,
        original.version.version_start
    );
    assert_eq!(current.core.content, changed.core.content);
    assert_ne!(
        current.core.content_fingerprint(),
        original.core.content_fingerprint()
    );
    let before = publication_rows(&path);
    let refused = publish(&store, &fence).await;
    assert_eq!(refused.uuid, uuid);
    assert_eq!(refused.state, WorkEmbeddingResultState::CasRefused);
    assert!(before[0].is_empty());
    assert!(before[1].is_empty());
    assert_eq!(publication_rows(&path), before);
}

#[tokio::test]
async fn content_aba_at_later_snapshot_refuses_accepted_version_without_publication() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (fence, uuid) = accepted(&store).await;
    let original = node("second");
    let mut middle = original.clone();
    middle.core.content = Some("intermediate B bytes".into());
    middle.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
    Storage::apply(&store, changes(vec![middle.clone()]))
        .await
        .unwrap();
    let observed_middle = Storage::get_node(&store, &Scope::Artifact(scope()), &original.core.id)
        .await
        .unwrap();
    assert_eq!(
        observed_middle.version.version_start,
        middle.version.version_start
    );
    assert_ne!(
        observed_middle.core.content_fingerprint(),
        original.core.content_fingerprint()
    );
    let mut restored = original.clone();
    restored.version = SnapshotWindow::open(Snapshot::committed(3).unwrap());
    Storage::apply(&store, changes(vec![restored.clone()]))
        .await
        .unwrap();
    let current = Storage::get_node(&store, &Scope::Artifact(scope()), &original.core.id)
        .await
        .unwrap();
    assert_eq!(
        current.core.content_fingerprint(),
        original.core.content_fingerprint()
    );
    assert_eq!(
        current.version.version_start,
        restored.version.version_start
    );
    assert_ne!(
        current.version.version_start,
        original.version.version_start
    );
    let before = publication_rows(&path);
    let refused = publish(&store, &fence).await;
    assert_eq!(refused.uuid, uuid);
    assert_eq!(refused.state, WorkEmbeddingResultState::CasRefused);
    assert!(before[0].is_empty());
    assert!(before[1].is_empty());
    assert_eq!(publication_rows(&path), before);
}

#[tokio::test]
async fn publication_reopens_with_exact_vectors_coverage_and_idempotent_terminal_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (fence, uuid) = accepted(&store).await;
    drop(store);
    let store = open(&path).await;
    let published = publish(&store, &fence).await;
    assert_eq!(published.uuid, uuid);
    assert_eq!(published.state, WorkEmbeddingResultState::Published);
    let vectors = vector_rows(&path);
    assert_eq!(vectors.len(), 2);
    for (_, uuid, bytes) in &vectors {
        assert_eq!(uuid.len(), 36);
        assert_eq!(
            bytes,
            &vec![0.25_f32, 0.0, 0.75]
                .into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        );
    }
    let conn = inspect(&path);
    let rows: Vec<(String,String,String,i64,String,String)> = conn.prepare(
        "SELECT uuid,result_uuid,declaration_id,version_start,content_fingerprint,node_id FROM work_embedding_coverage ORDER BY node_id")
        .unwrap().query_map([], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)))
        .unwrap().collect::<Result<_,_>>().unwrap();
    assert_eq!(rows.len(), 2);
    for (row, node) in rows.iter().zip([node("first"), node("second")]) {
        assert_eq!(row.0.len(), 36);
        assert_eq!(row.1, uuid);
        assert_eq!(row.2, declaration().as_str());
        assert_eq!(row.3, Snapshot::committed(1).unwrap().value());
        assert_eq!(row.4, node.core.content_fingerprint().as_str());
        assert_eq!(row.5, node.core.id.as_str());
    }
    drop(conn);
    drop(store);
    let store = open(&path).await;
    let repeated = publish(&store, &fence).await;
    assert!(repeated == published);
    assert_eq!(vector_rows(&path), vectors);
    assert!(
        Storage::checkpoint_work_embedding_result(&store, &fence, repeated.batch.clone(), 12)
            .await
            .unwrap()
            == published
    );
}

#[tokio::test]
async fn edit_or_delete_refuses_entire_batch_and_retry_cannot_publish_later() {
    for delete in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work.db");
        let store = open(&path).await;
        let (fence, uuid) = accepted(&store).await;
        if delete {
            let mut clock = node("clock");
            clock.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
            let mut eviction = changes(vec![clock]);
            eviction.evict_file_paths.push("second.md".into());
            Storage::apply(&store, eviction).await.unwrap();
        } else {
            let mut changed = node("second");
            changed.core.content = Some("changed target bytes".into());
            changed.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
            Storage::apply(&store, changes(vec![changed]))
                .await
                .unwrap();
        }
        let refused = publish(&store, &fence).await;
        assert_eq!(refused.uuid, uuid);
        assert_eq!(refused.state, WorkEmbeddingResultState::CasRefused);
        assert!(vector_rows(&path).is_empty());
        assert_eq!(
            inspect(&path)
                .query_row("SELECT count(uuid) FROM work_embedding_coverage", [], |r| r
                    .get::<_, i64>(0))
                .unwrap(),
            0
        );
        drop(store);
        let store = open(&path).await;
        assert!(publish(&store, &fence).await == refused);
        assert!(vector_rows(&path).is_empty());
    }
}

#[tokio::test]
async fn missing_vector_capability_leaves_accepted_recoverable_without_partial_publication() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (fence, uuid) = accepted(&store).await;
    drop(store);
    let unconfigured = SqliteStorage::open_local(&path).await.unwrap();
    unconfigured.ensure_work_receipt_schema().await.unwrap();
    assert!(
        Storage::publish_work_embedding_accepted_attempt(
            &unconfigured,
            &fence,
            ATTEMPT,
            &scope(),
            &declaration(),
            12,
        )
        .await
        .is_err()
    );
    let recovered = Storage::work_embedding_result(&unconfigured, &fence, ATTEMPT, 12)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recovered.uuid, uuid);
    assert_eq!(recovered.state, WorkEmbeddingResultState::Accepted);
    assert!(vector_rows(&path).is_empty());
    drop(unconfigured);
    let store = open(&path).await;
    assert_eq!(
        publish(&store, &fence).await.state,
        WorkEmbeddingResultState::Published
    );
}

#[tokio::test]
async fn stale_owner_and_wrong_captured_admission_cannot_publish_or_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (fence, _) = accepted(&store).await;
    let fresh = Storage::claim_work_embedding_job(
        &store,
        &fence.job_uuid,
        OTHER,
        WorkEmbeddingJobLease {
            now_ms: 20,
            lease_until_ms: 40,
        },
    )
    .await
    .unwrap();
    for result in [
        Storage::publish_work_embedding_accepted_attempt(
            &store,
            &fence,
            ATTEMPT,
            &scope(),
            &declaration(),
            21,
        )
        .await,
        Storage::work_embedding_result(&store, &fence, ATTEMPT, 21)
            .await
            .map(|r| r.unwrap()),
    ] {
        assert!(matches!(
            result,
            Err(StorageError::WorkEmbeddingJob(
                WorkEmbeddingJobError::StaleFence
            ))
        ));
    }
    for (scope, declaration) in [
        (
            scope(),
            WorkEmbeddingDeclarationId::parse("b".repeat(64)).unwrap(),
        ),
        (
            ArtifactRef::new("hylla.work", "other").unwrap(),
            declaration(),
        ),
    ] {
        assert!(matches!(
            Storage::publish_work_embedding_accepted_attempt(
                &store,
                &fresh,
                ATTEMPT,
                &scope,
                &declaration,
                21
            )
            .await,
            Err(StorageError::WorkEmbeddingJob(
                WorkEmbeddingJobError::AdmissionMismatch
            ))
        ));
    }
    assert!(vector_rows(&path).is_empty());
    let result = Storage::publish_work_embedding_accepted_attempt(
        &store,
        &fresh,
        ATTEMPT,
        &scope(),
        &declaration(),
        21,
    )
    .await
    .unwrap();
    assert_eq!(result.state, WorkEmbeddingResultState::Published);
}
