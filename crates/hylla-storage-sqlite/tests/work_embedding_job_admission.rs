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
    let store = SqliteStorage::open_local(path)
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
    let store = SqliteStorage::open_in_memory().await.expect("open");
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

const OWNER_A: &str = "11111111-1111-4111-8111-111111111111";
const OWNER_B: &str = "22222222-2222-4222-8222-222222222222";

#[tokio::test]
async fn every_fence_operation_refuses_an_uninitialized_work_handle() {
    let store = SqliteStorage::open_in_memory().await.unwrap();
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
