//! Real adapter admission contracts; pending intent never proves coverage.

use hylla_model::ArtifactRef;
use hylla_storage::{Storage, StorageError, WorkEmbeddingDeclarationId, WorkEmbeddingJobState};
use hylla_storage_sqlite::{SqliteStorage, WriteContention};

fn declaration(byte: char) -> WorkEmbeddingDeclarationId {
    WorkEmbeddingDeclarationId::parse(byte.to_string().repeat(64)).expect("canonical identity")
}

fn scope() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").expect("scope")
}

async fn open(path: &std::path::Path) -> SqliteStorage {
    let store = SqliteStorage::open_local(
        path,
        hylla_model::GraphRole::Work,
        Some(WriteContention::from_millis(5_000, 8, 5, 200).expect("policy")),
    )
    .await
    .expect("open actual store");
    store
        .configure_write_contention(WriteContention::from_millis(5_000, 8, 5, 200).expect("policy"))
        .await
        .expect("declare contention");
    store.ensure_schema().await.expect("base schema");
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("Work schema");
    store
}

fn assert_v4_uuid(uuid: &str) {
    assert_eq!(uuid.len(), 36);
    assert_eq!(&uuid[14..15], "4");
    assert!(matches!(uuid.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    for position in [8, 13, 18, 23] {
        assert_eq!(uuid.as_bytes()[position], b'-');
    }
}

#[tokio::test]
async fn concurrent_admission_across_adapter_handles_coalesces_and_reopens() {
    let dir = tempfile::tempdir().expect("owned test directory");
    let path = dir.path().join("work.db");
    let first = open(&path).await;
    let second = open(&path).await;
    let scope = scope();
    let declaration = declaration('a');
    let (left, right) = tokio::join!(
        Storage::admit_work_embedding_job(&first, &scope, &declaration),
        Storage::admit_work_embedding_job(&second, &scope, &declaration),
    );
    let left = left.expect("first admission");
    let right = right.expect("concurrent admission");
    assert_eq!(
        left, right,
        "the unique key must win across distinct adapters"
    );
    assert_v4_uuid(&left.uuid);
    assert_eq!(left.state, WorkEmbeddingJobState::Pending);
    drop(first);
    drop(second);
    let reopened = open(&path).await;
    let persisted = Storage::admit_work_embedding_job(&reopened, &scope, &declaration)
        .await
        .expect("admit after reopen");
    assert_eq!(
        persisted, left,
        "reopen must read the durable UUID, not mint a new one"
    );
}

#[tokio::test]
async fn declaration_scope_and_actual_store_are_distinct_keys() {
    let dir = tempfile::tempdir().expect("owned test directory");
    let store = open(&dir.path().join("work.db")).await;
    let other_store = open(&dir.path().join("other-work.db")).await;
    let scope = scope();
    let declaration_a = declaration('a');
    let first = Storage::admit_work_embedding_job(&store, &scope, &declaration_a)
        .await
        .expect("first");
    let changed = Storage::admit_work_embedding_job(&store, &scope, &declaration('b'))
        .await
        .expect("changed resolved config");
    let branch = Storage::admit_work_embedding_job(
        &store,
        &ArtifactRef::new("hylla.work", "other").unwrap(),
        &declaration_a,
    )
    .await
    .expect("different branch");
    let artifact = Storage::admit_work_embedding_job(
        &store,
        &ArtifactRef::new("other.work", "main").unwrap(),
        &declaration_a,
    )
    .await
    .expect("different artifact");
    let other = Storage::admit_work_embedding_job(&other_store, &scope, &declaration_a)
        .await
        .expect("actual distinct store");
    let jobs = [first, changed, branch, artifact, other];
    for (index, job) in jobs.iter().enumerate() {
        assert_eq!(job.state, WorkEmbeddingJobState::Pending);
        for previous in &jobs[..index] {
            assert_ne!(job.uuid, previous.uuid);
        }
    }
}

#[tokio::test]
async fn admission_refuses_non_work_handle_then_accepts_initialized_control() {
    let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
        .await
        .expect("open");
    store.ensure_schema().await.expect("corpus-only schema");
    let scope = scope();
    let declaration = declaration('a');
    assert!(matches!(
        Storage::admit_work_embedding_job(&store, &scope, &declaration).await,
        Err(StorageError::WorkEmbeddingJobSchemaRequired)
    ));
    Storage::ensure_work_receipt_schema(&store)
        .await
        .expect("explicit Work initialization");
    let accepted = Storage::admit_work_embedding_job(&store, &scope, &declaration)
        .await
        .expect("accepted control");
    assert_eq!(accepted.state, WorkEmbeddingJobState::Pending);
    let mut invalid = scope;
    invalid.branch = "".into();
    assert!(matches!(
        Storage::admit_work_embedding_job(&store, &invalid, &declaration).await,
        Err(StorageError::Validation(_))
    ));
}

#[tokio::test]
async fn admitted_job_persists_an_unclaimed_owner_fence_before_worker_execution() {
    let dir = tempfile::tempdir().expect("owned test directory");
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let job = Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
        .await
        .expect("admission");
    let conn =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("inspect owned durable state");
    let mut statement = conn
        .prepare("PRAGMA table_info(work_embedding_jobs)")
        .unwrap();
    let columns: Vec<String> = statement
        .query_map([], |row| row.get(1))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for required in ["owner_uuid", "fence_epoch", "lease_until_ms"] {
        assert!(
            columns.iter().any(|column| column == required),
            "missing durable worker fence column {required}"
        );
    }
    let unclaimed: (Option<String>, i64, Option<i64>) = conn
        .query_row(
            "SELECT owner_uuid,fence_epoch,lease_until_ms FROM work_embedding_jobs WHERE uuid=?1",
            [&job.uuid],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .expect("durable initial fence");
    assert_eq!(unclaimed, (None, 0, None));
}

#[tokio::test]
async fn initialized_work_store_has_durable_accepted_result_checkpoints() {
    let dir = tempfile::tempdir().expect("owned checkpoint fixture");
    let path = dir.path().join("work.db");
    let _store = open(&path).await;
    let conn =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("inspect owned checkpoint schema");
    let exists: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='work_embedding_job_results')",
        [], |row| row.get(0),
    ).unwrap();
    assert!(
        exists,
        "accepted provider results need durable storage separate from published vectors"
    );
    let mut statement = conn
        .prepare("PRAGMA table_info(work_embedding_job_results)")
        .unwrap();
    let columns: Vec<String> = statement
        .query_map([], |row| row.get(1))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for required in ["uuid", "job_uuid", "attempt_uuid", "payload", "state"] {
        assert!(
            columns.iter().any(|column| column == required),
            "missing checkpoint column {required}"
        );
    }
}

#[tokio::test]
async fn initialized_work_store_can_record_published_or_cas_refused_results() {
    let dir = tempfile::tempdir().expect("owned publication fixture");
    let path = dir.path().join("work.db");
    let _store = open(&path).await;
    let conn =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("inspect owned publication schema");
    let definition: String = conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type='table' AND name='work_embedding_job_results'",
        [], |row| row.get(0),
    ).unwrap();
    for state in ["published", "cas_refused"] {
        assert!(
            definition.contains(&format!("'{state}'")),
            "durable publication needs a distinct {state} result state"
        );
    }
}

const OWNER_A: &str = "11111111-1111-4111-8111-111111111111";
const OWNER_B: &str = "22222222-2222-4222-8222-222222222222";

#[tokio::test]
async fn every_fence_operation_refuses_an_uninitialized_work_handle() {
    let store = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
        .await
        .unwrap();
    store.ensure_schema().await.unwrap();
    let fence = hylla_storage::WorkEmbeddingJobFence {
        job_uuid: OWNER_A.into(),
        owner_uuid: OWNER_B.into(),
        epoch: 1,
        lease_until_ms: 20,
    };
    assert!(matches!(
        Storage::claim_work_embedding_job(&store, OWNER_A, OWNER_B, lease(10, 20)).await,
        Err(StorageError::WorkEmbeddingJobSchemaRequired)
    ));
    assert!(matches!(
        Storage::renew_work_embedding_job(&store, &fence, lease(10, 30)).await,
        Err(StorageError::WorkEmbeddingJobSchemaRequired)
    ));
    assert!(matches!(
        Storage::validate_work_embedding_job_fence(&store, &fence, 10).await,
        Err(StorageError::WorkEmbeddingJobSchemaRequired)
    ));
    Storage::ensure_work_receipt_schema(&store).await.unwrap();
    let job = Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
        .await
        .unwrap();
    let claimed = Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_B, lease(10, 20))
        .await
        .unwrap();
    Storage::validate_work_embedding_job_fence(&store, &claimed, 10)
        .await
        .unwrap();
}

fn lease(now_ms: i64, lease_until_ms: i64) -> hylla_storage::WorkEmbeddingJobLease {
    hylla_storage::WorkEmbeddingJobLease {
        now_ms,
        lease_until_ms,
    }
}

#[tokio::test]
async fn claim_renew_takeover_and_reopen_preserve_exact_fences() {
    use hylla_storage::WorkEmbeddingJobError as JobError;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let job = Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
        .await
        .unwrap();
    let first = Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_A, lease(10, 20))
        .await
        .unwrap();
    assert_eq!(first.epoch, 1);
    assert_eq!(first.owner_uuid, OWNER_A);
    assert_eq!(first.job_uuid, job.uuid);
    assert_eq!(first.lease_until_ms, 20);
    Storage::validate_work_embedding_job_fence(&store, &first, 10)
        .await
        .unwrap();
    for owner in [OWNER_A, OWNER_B] {
        assert!(matches!(
            Storage::claim_work_embedding_job(&store, &job.uuid, owner, lease(19, 30)).await,
            Err(StorageError::WorkEmbeddingJob(JobError::OwnerActive))
        ));
    }
    let renewed = Storage::renew_work_embedding_job(&store, &first, lease(15, 30))
        .await
        .unwrap();
    assert_eq!(renewed.epoch, 2);
    assert_eq!(renewed.lease_until_ms, 30);
    assert!(matches!(
        Storage::renew_work_embedding_job(&store, &first, lease(16, 40)).await,
        Err(StorageError::WorkEmbeddingJob(JobError::StaleFence))
    ));
    assert!(matches!(
        Storage::validate_work_embedding_job_fence(&store, &first, 16).await,
        Err(StorageError::WorkEmbeddingJob(JobError::StaleFence))
    ));
    assert_eq!(
        Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
            .await
            .unwrap(),
        job
    );
    drop(store);
    let store = open(&path).await;
    Storage::validate_work_embedding_job_fence(&store, &renewed, 29)
        .await
        .unwrap();
    assert!(matches!(
        Storage::validate_work_embedding_job_fence(&store, &renewed, 30).await,
        Err(StorageError::WorkEmbeddingJob(JobError::StaleFence))
    ));
    let takeover = Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_B, lease(30, 40))
        .await
        .unwrap();
    assert_eq!(takeover.epoch, 3);
    assert_eq!(takeover.owner_uuid, OWNER_B);
    assert!(matches!(
        Storage::renew_work_embedding_job(&store, &renewed, lease(31, 50)).await,
        Err(StorageError::WorkEmbeddingJob(JobError::StaleFence))
    ));
    assert!(matches!(
        Storage::validate_work_embedding_job_fence(&store, &renewed, 31).await,
        Err(StorageError::WorkEmbeddingJob(JobError::StaleFence))
    ));
    Storage::validate_work_embedding_job_fence(&store, &takeover, 31)
        .await
        .unwrap();
    let same_owner_reclaim =
        Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_B, lease(40, 50))
            .await
            .unwrap();
    assert_eq!(same_owner_reclaim.epoch, 4);
    assert_eq!(
        Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
            .await
            .unwrap(),
        job
    );
}

#[tokio::test]
async fn concurrent_claims_across_handles_have_one_owner() {
    use hylla_storage::WorkEmbeddingJobError;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let left = open(&path).await;
    let right = open(&path).await;
    let job = Storage::admit_work_embedding_job(&left, &scope(), &declaration('a'))
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        Storage::claim_work_embedding_job(&left, &job.uuid, OWNER_A, lease(10, 20)),
        Storage::claim_work_embedding_job(&right, &job.uuid, OWNER_B, lease(10, 20)),
    );
    let (winner, loser) = match (a, b) {
        (Ok(winner), Err(loser)) | (Err(loser), Ok(winner)) => (winner, loser),
        other => panic!("expected exactly one successful claim, got {other:?}"),
    };
    assert!(matches!(
        loser,
        StorageError::WorkEmbeddingJob(WorkEmbeddingJobError::OwnerActive)
    ));
    assert_eq!(winner.epoch, 1);
    Storage::validate_work_embedding_job_fence(&right, &winner, 19)
        .await
        .unwrap();
}

#[tokio::test]
async fn invalid_lease_and_forged_fences_cannot_change_owner() {
    use hylla_storage::WorkEmbeddingJobError as JobError;
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("work.db")).await;
    let job = Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
        .await
        .unwrap();
    for invalid in [lease(-1, 10), lease(10, 10), lease(11, 10)] {
        assert!(matches!(
            Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_A, invalid).await,
            Err(StorageError::WorkEmbeddingJob(JobError::InvalidLease))
        ));
    }
    assert!(matches!(
        Storage::claim_work_embedding_job(&store, &job.uuid, "bad", lease(10, 20)).await,
        Err(StorageError::WorkEmbeddingJob(JobError::InvalidUuid))
    ));
    assert!(matches!(
        Storage::claim_work_embedding_job(&store, OWNER_B, OWNER_A, lease(10, 20)).await,
        Err(StorageError::WorkEmbeddingJob(JobError::NotFound))
    ));
    let fence = Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_A, lease(10, 20))
        .await
        .unwrap();
    let mut forged = fence.clone();
    forged.owner_uuid = OWNER_B.into();
    assert!(matches!(
        Storage::renew_work_embedding_job(&store, &forged, lease(11, 30)).await,
        Err(StorageError::WorkEmbeddingJob(JobError::StaleFence))
    ));
    forged = fence.clone();
    forged.lease_until_ms += 1;
    assert!(matches!(
        Storage::validate_work_embedding_job_fence(&store, &forged, 11).await,
        Err(StorageError::WorkEmbeddingJob(JobError::StaleFence))
    ));
    assert!(matches!(
        Storage::renew_work_embedding_job(&store, &fence, lease(11, 20)).await,
        Err(StorageError::WorkEmbeddingJob(JobError::InvalidLease))
    ));
    Storage::validate_work_embedding_job_fence(&store, &fence, 19)
        .await
        .unwrap();
}

const ATTEMPT: &str = "33333333-3333-4333-8333-333333333333";

fn accepted_batch(job_uuid: &str) -> hylla_storage::WorkEmbeddingAcceptedBatch {
    hylla_storage::WorkEmbeddingAcceptedBatch {
        job_uuid: job_uuid.into(),
        attempt_uuid: ATTEMPT.into(),
        writes: vec![hylla_storage::EmbeddingWrite {
            node_id: hylla_model::NodeIdBuilder::new(&scope())
                .segment("card")
                .build(),
            facet: hylla_model::EmbeddingFacet::Content,
            expected_version_start: hylla_model::Snapshot::committed(1).unwrap(),
            expected_content_fingerprint: hylla_model::HashHex::parse("aaaaaaaaaaaaaaaa").unwrap(),
            outcome: hylla_storage::EmbeddingOutcome::Embedded(vec![0.25, -0.0, 0.75]),
        }],
    }
}

fn vector_rows(path: &std::path::Path) -> Vec<(String, Vec<u8>)> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let mut statement = conn
        .prepare(
            "SELECT node_id,embedding FROM node_embeddings ORDER BY node_id,facet,version_start",
        )
        .unwrap();
    statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[tokio::test]
async fn accepted_checkpoint_is_idempotent_and_survives_reopen_and_takeover() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    store
        .configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap())
        .unwrap();
    store.ensure_vector_schema().await.unwrap();
    let before = vector_rows(&path);
    let job = Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
        .await
        .unwrap();
    let fence = Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_A, lease(10, 20))
        .await
        .unwrap();
    let batch = accepted_batch(&job.uuid);
    let saved = Storage::checkpoint_work_embedding_result(&store, &fence, batch.clone(), 11)
        .await
        .unwrap();
    assert_v4_uuid(&saved.uuid);
    assert!(saved.batch == batch);
    assert_eq!(
        saved.state,
        hylla_storage::WorkEmbeddingResultState::Accepted
    );
    let retry = Storage::checkpoint_work_embedding_result(&store, &fence, batch.clone(), 12)
        .await
        .unwrap();
    assert!(retry == saved);
    let mut conflict = batch.clone();
    conflict.writes[0].expected_content_fingerprint =
        hylla_model::HashHex::parse("bbbbbbbbbbbbbbbb").unwrap();
    assert!(matches!(
        Storage::checkpoint_work_embedding_result(&store, &fence, conflict, 12).await,
        Err(StorageError::WorkEmbeddingJob(
            hylla_storage::WorkEmbeddingJobError::AttemptConflict
        ))
    ));
    assert_eq!(vector_rows(&path), before);
    drop(store);
    let store = open(&path).await;
    let takeover = Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_B, lease(20, 30))
        .await
        .unwrap();
    let recovered = Storage::work_embedding_result(&store, &takeover, ATTEMPT, 21)
        .await
        .unwrap()
        .unwrap();
    assert!(recovered == saved);
    assert!(matches!(
        Storage::checkpoint_work_embedding_result(&store, &fence, batch, 21).await,
        Err(StorageError::WorkEmbeddingJob(
            hylla_storage::WorkEmbeddingJobError::StaleFence
        ))
    ));
    assert_eq!(vector_rows(&path), before);
    assert_eq!(
        Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
            .await
            .unwrap()
            .state,
        WorkEmbeddingJobState::Pending
    );
}

#[tokio::test]
async fn checkpoint_refuses_expired_forged_cross_job_and_invalid_vectors_without_writes() {
    use hylla_storage::WorkEmbeddingJobError as JobError;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    store
        .configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap())
        .unwrap();
    store.ensure_vector_schema().await.unwrap();
    let before = vector_rows(&path);
    let job = Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
        .await
        .unwrap();
    let other = Storage::admit_work_embedding_job(&store, &scope(), &declaration('b'))
        .await
        .unwrap();
    let fence = Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_A, lease(10, 20))
        .await
        .unwrap();
    let batch = accepted_batch(&job.uuid);
    assert!(matches!(
        Storage::checkpoint_work_embedding_result(&store, &fence, batch.clone(), 20).await,
        Err(StorageError::WorkEmbeddingJob(JobError::StaleFence))
    ));
    for forged in [
        hylla_storage::WorkEmbeddingJobFence {
            owner_uuid: OWNER_B.into(),
            ..fence.clone()
        },
        hylla_storage::WorkEmbeddingJobFence {
            epoch: 2,
            ..fence.clone()
        },
        hylla_storage::WorkEmbeddingJobFence {
            lease_until_ms: 21,
            ..fence.clone()
        },
    ] {
        assert!(matches!(
            Storage::checkpoint_work_embedding_result(&store, &forged, batch.clone(), 11).await,
            Err(StorageError::WorkEmbeddingJob(JobError::StaleFence))
        ));
    }
    assert!(matches!(
        Storage::checkpoint_work_embedding_result(&store, &fence, accepted_batch(&other.uuid), 11)
            .await,
        Err(StorageError::WorkEmbeddingJob(JobError::CrossJob))
    ));
    for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut invalid = batch.clone();
        invalid.writes[0].outcome =
            hylla_storage::EmbeddingOutcome::Embedded(vec![value, 0.0, 1.0]);
        assert!(matches!(
            Storage::checkpoint_work_embedding_result(&store, &fence, invalid, 11).await,
            Err(StorageError::EmbeddingNonFinite { .. })
        ));
    }
    assert!(
        Storage::work_embedding_result(&store, &fence, ATTEMPT, 11)
            .await
            .unwrap()
            .is_none()
    );
    Storage::checkpoint_work_embedding_result(&store, &fence, batch, 11)
        .await
        .unwrap();
    let other_fence =
        Storage::claim_work_embedding_job(&store, &other.uuid, OWNER_A, lease(10, 20))
            .await
            .unwrap();
    assert!(matches!(
        Storage::checkpoint_work_embedding_result(
            &store,
            &other_fence,
            accepted_batch(&other.uuid),
            11
        )
        .await,
        Err(StorageError::WorkEmbeddingJob(JobError::CrossJob))
    ));
    assert!(matches!(
        Storage::work_embedding_result(&store, &other_fence, ATTEMPT, 11).await,
        Err(StorageError::WorkEmbeddingJob(JobError::CrossJob))
    ));
    assert_eq!(vector_rows(&path), before);
}

#[tokio::test]
async fn checkpoint_accepts_zero_snapshot_and_rejects_raw_negative_and_gdd_working() {
    use hylla_model::Snapshot;
    use hylla_storage::WorkEmbeddingJobError as JobError;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    store
        .configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap())
        .unwrap();
    store.ensure_vector_schema().await.unwrap();
    let before = vector_rows(&path);
    let job = Storage::admit_work_embedding_job(&store, &scope(), &declaration('a'))
        .await
        .unwrap();
    let fence = Storage::claim_work_embedding_job(&store, &job.uuid, OWNER_A, lease(10, 20))
        .await
        .unwrap();

    let raw_negative = Snapshot::new(-1);
    let wire_negative: Snapshot = serde_json::from_str("-1").unwrap();
    assert_eq!(wire_negative, raw_negative);
    assert_eq!(raw_negative.value(), -1);
    let working = Snapshot::working(1, 1).unwrap();
    assert_eq!(working.value(), Snapshot::SCALE + 1);
    for snapshot in [raw_negative, wire_negative, working] {
        let mut invalid = accepted_batch(&job.uuid);
        invalid.writes[0].expected_version_start = snapshot;
        assert!(
            matches!(
                Storage::checkpoint_work_embedding_result(&store, &fence, invalid, 11).await,
                Err(StorageError::WorkEmbeddingJob(JobError::InvalidResult))
            ),
            "snapshot {snapshot:?} must reach the checkpoint snapshot guard"
        );
        assert!(
            Storage::work_embedding_result(&store, &fence, ATTEMPT, 11)
                .await
                .unwrap()
                .is_none(),
            "a rejected snapshot must not persist a result"
        );
        assert_eq!(vector_rows(&path), before);
    }

    let mut control = accepted_batch(&job.uuid);
    control.writes[0].expected_version_start = Snapshot::committed(0).unwrap();
    assert_eq!(control.writes[0].expected_version_start.value(), 0);
    let saved = Storage::checkpoint_work_embedding_result(&store, &fence, control.clone(), 11)
        .await
        .expect("zero is a valid committed snapshot");
    assert!(saved.batch == control);
    assert!(
        Storage::work_embedding_result(&store, &fence, ATTEMPT, 11)
            .await
            .unwrap()
            .unwrap()
            == saved
    );
    assert_eq!(vector_rows(&path), before);
}

#[test]
fn declaration_identity_refuses_arbitrary_or_secret_bearing_input_without_echoing() {
    for value in ["", "api-key=private", &"A".repeat(64), &"a".repeat(63)] {
        let error = WorkEmbeddingDeclarationId::parse(value).expect_err("invalid identity");
        assert_eq!(
            error.to_string(),
            "work embedding declaration identity must be 64 lowercase hexadecimal characters"
        );
    }
    assert_eq!(declaration('a').as_str(), "a".repeat(64));
}
