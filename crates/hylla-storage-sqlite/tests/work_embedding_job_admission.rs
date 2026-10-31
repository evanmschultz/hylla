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
