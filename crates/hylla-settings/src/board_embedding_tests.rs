use super::*;
use hylla_model::{ArtifactRef, Snapshot};
use hylla_storage::{
    WorkEmbeddingDeclarationId, WorkEmbeddingJobFence, WorkEmbeddingJobLease,
    WorkEmbeddingResultState,
};
use hylla_storage_sqlite::SqliteStorage;

const ATTEMPT: &str = "33333333-3333-4333-8333-333333333333";

async fn declare(db: &SettingsDb) {
    db.setting_set(
        "models.embed_board",
        &serde_json::json!({
            "model":"local/embed", "embedding_dim":3, "max_input_tokens":8192,
            "max_batch_tokens":8192, "max_batch_items":8, "max_batch_bytes":8192,
            "tokenizer":"cl100k_base", "fallback_policy":"reject"
        }),
    )
    .await
    .unwrap();
    db.setting_set(
        "providers.local",
        &serde_json::json!({
            "base_url":"http://127.0.0.1:1234/v1", "auth_mode":"none",
            "timeout_ms":100, "connect_timeout_ms":100
        }),
    )
    .await
    .unwrap();
    db.board_search_set(&BoardSearchSettings {
        embeddings: true,
        embedding_model: Some("embed_board".into()),
        similarity_threshold: Some(0.3),
        keyword_weight: 1.0,
        vector_weight: 1.0,
        search_deadline_ms: Some(250),
        embed_comments: false,
    })
    .await
    .unwrap();
}

async fn fixture() -> (SqliteStorage, WorkEmbeddingJobFence) {
    let store = SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
        .await
        .unwrap();
    fixture_on(store).await
}

async fn fixture_on(store: SqliteStorage) -> (SqliteStorage, WorkEmbeddingJobFence) {
    fixture_on_declaration(store, declaration()).await
}

async fn fixture_on_declaration(
    store: SqliteStorage,
    declaration: WorkEmbeddingDeclarationId,
) -> (SqliteStorage, WorkEmbeddingJobFence) {
    store.ensure_schema().await.unwrap();
    store.ensure_work_receipt_schema().await.unwrap();
    store
        .configure_embedding_dim(std::num::NonZeroU32::new(3).unwrap())
        .unwrap();
    store.ensure_vector_schema().await.unwrap();
    let scope = ArtifactRef::new("hylla.work", "main").unwrap();
    let job = store
        .admit_work_embedding_job(&scope, &declaration)
        .await
        .unwrap();
    let fence = store
        .claim_work_embedding_job(
            &job.uuid,
            "11111111-1111-4111-8111-111111111111",
            WorkEmbeddingJobLease {
                now_ms: 10,
                lease_until_ms: 20,
            },
        )
        .await
        .unwrap();
    let node = hylla_model::Node {
        core: hylla_model::NodeCore {
            id: hylla_model::NodeIdBuilder::new(&scope)
                .segment("card")
                .build(),
            scope: hylla_model::Scope::Artifact(scope.clone()),
            kind: "work.Card".into(),
            name: "card".into(),
            content: Some("real card content".into()),
            ..Default::default()
        },
        version: hylla_model::SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        enrichment: None,
        position: None,
    };
    hylla_storage::Storage::apply(
        &store,
        hylla_model::ChangeSet {
            scope: hylla_model::Scope::Artifact(scope),
            nodes: vec![node.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        },
    )
    .await
    .unwrap();
    store
        .checkpoint_work_embedding_result(
            &fence,
            hylla_storage::WorkEmbeddingAcceptedBatch {
                job_uuid: job.uuid,
                attempt_uuid: ATTEMPT.into(),
                writes: vec![hylla_storage::EmbeddingWrite {
                    node_id: node.core.id.clone(),
                    facet: hylla_model::EmbeddingFacet::Content,
                    expected_snapshot_start: Snapshot::committed(1).unwrap(),
                    expected_content_fingerprint: node.core.content_fingerprint(),
                    outcome: hylla_storage::EmbeddingOutcome::Embedded(vec![0.25, 0.0, 0.75]),
                }],
            },
            11,
        )
        .await
        .unwrap();
    (store, fence)
}

fn declaration() -> WorkEmbeddingDeclarationId {
    let cascade = hylla_config::cascade_over_rows(vec![
        (
            "models.embed_board".into(),
            serde_json::json!({
                "model":"local/embed", "embedding_dim":3, "max_input_tokens":8192,
                "max_batch_tokens":8192, "max_batch_items":8, "max_batch_bytes":8192,
                "tokenizer":"cl100k_base", "fallback_policy":"reject"
            }),
        ),
        (
            "providers.local".into(),
            serde_json::json!({
                "base_url":"http://127.0.0.1:1234/v1", "auth_mode":"none",
                "timeout_ms":100, "connect_timeout_ms":100
            }),
        ),
    ])
    .unwrap();
    let identity = hylla_config::resolve_board_embedding_identity(&cascade, "embed_board").unwrap();
    WorkEmbeddingDeclarationId::parse(identity.declaration_digest()).unwrap()
}

fn publication(store: &SqliteStorage, fence: &WorkEmbeddingJobFence) -> BoardEmbeddingPublication {
    store
        .board_embedding_publication(
            fence.clone(),
            ATTEMPT.into(),
            ArtifactRef::new("hylla.work", "main").unwrap(),
            declaration(),
            12,
        )
        .unwrap()
}

#[tokio::test]
async fn matching_identity_publishes_without_changing_settings() {
    let db = SettingsDb::open_in_memory().await.unwrap();
    declare(&db).await;
    let captured = db.board_embedding_identity().await.unwrap();
    let mut ranking = db.board_search().await.unwrap().unwrap();
    ranking.search_deadline_ms = Some(500);
    ranking.similarity_threshold = Some(0.6);
    ranking.keyword_weight = 0.5;
    db.board_search_set(&ranking).await.unwrap();
    assert_eq!(captured, db.board_embedding_identity().await.unwrap());
    let before = db.setting_list(None).await.unwrap().items;
    let (store, fence) = fixture().await;
    let result = db
        .publish_board_embedding_attempt(captured, publication(&store, &fence))
        .await
        .unwrap();
    assert_eq!(result.value.state, WorkEmbeddingResultState::Published);
    assert!(result.cleanup.into_iter().all(|item| item.is_ok()));
    let after = db.setting_list(None).await.unwrap().items;
    assert_eq!(before, after);
}

#[tokio::test]
async fn unrelated_job_declaration_refuses_before_publication() {
    let db = SettingsDb::open_in_memory().await.unwrap();
    declare(&db).await;
    let captured = db.board_embedding_identity().await.unwrap();
    // This job's arbitrary digest does not identify the captured declaration.
    let unrelated = WorkEmbeddingDeclarationId::parse("a".repeat(64)).unwrap();
    let (store, fence) = fixture_on_declaration(
        SqliteStorage::open_in_memory_as(hylla_storage_sqlite::StoreRole::Work)
            .await
            .unwrap(),
        unrelated.clone(),
    )
    .await;
    let publication = store
        .board_embedding_publication(
            fence.clone(),
            ATTEMPT.into(),
            ArtifactRef::new("hylla.work", "main").unwrap(),
            unrelated,
            12,
        )
        .unwrap();
    assert!(
        db.publish_board_embedding_attempt(captured, publication)
            .await
            .is_err(),
        "an unrelated job declaration must not publish under current settings"
    );
    assert_eq!(
        store
            .work_embedding_result(&fence, ATTEMPT, 12)
            .await
            .unwrap()
            .unwrap()
            .state,
        WorkEmbeddingResultState::Accepted
    );
}

#[tokio::test]
async fn changed_disabled_and_malformed_settings_leave_attempt_accepted() {
    for mutation in [
        "changed",
        "disabled",
        "malformed",
        "provider",
        "tokenizer",
        "batch",
        "width",
    ] {
        let db = SettingsDb::open_in_memory().await.unwrap();
        declare(&db).await;
        let captured = db.board_embedding_identity().await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let work_path = dir.path().join("work.db");
        let (store, fence) = fixture_on(
            SqliteStorage::open_local_as(&work_path, hylla_storage_sqlite::StoreRole::Work)
                .await
                .unwrap(),
        )
        .await;
        match mutation {
            "changed" => db
                .setting_set(
                    "models.embed_board",
                    &serde_json::json!({
                        "model":"local/other", "embedding_dim":3, "max_input_tokens":8192,
                        "tokenizer":"cl100k_base"
                    }),
                )
                .await
                .unwrap(),
            "disabled" => {
                let mut board = db.board_search().await.unwrap().unwrap();
                board.embeddings = false;
                db.board_search_set(&board).await.unwrap();
            }
            "provider" => {
                let key = "providers.local";
                let mut value = db.setting_get(key).await.unwrap().unwrap().value;
                value["base_url"] = serde_json::json!("http://127.0.0.1:4321/v1");
                db.setting_set(key, &value).await.unwrap();
            }
            "tokenizer" | "batch" | "width" => {
                let key = "models.embed_board";
                let mut value = db.setting_get(key).await.unwrap().unwrap().value;
                let (field, changed) = match mutation {
                    "tokenizer" => ("tokenizer", serde_json::json!("o200k_base")),
                    "batch" => ("max_batch_items", serde_json::json!(4)),
                    _ => ("embedding_dim", serde_json::json!(4)),
                };
                value[field] = changed;
                db.setting_set(key, &value).await.unwrap();
            }
            _ => db
                .setting_set(BOARD_SEARCH_KEY, &serde_json::json!("malformed"))
                .await
                .unwrap(),
        }
        let observer = rusqlite::Connection::open(work_path).unwrap();
        let before: i64 = observer
            .pragma_query_value(None, "data_version", |row| row.get(0))
            .unwrap();
        assert!(
            db.publish_board_embedding_attempt(captured, publication(&store, &fence))
                .await
                .is_err()
        );
        let after: i64 = observer
            .pragma_query_value(None, "data_version", |row| row.get(0))
            .unwrap();
        assert_eq!(before, after, "refused settings must cause no work commit");
        assert_eq!(
            store
                .work_embedding_result(&fence, ATTEMPT, 12)
                .await
                .unwrap()
                .unwrap()
                .state,
            WorkEmbeddingResultState::Accepted
        );
    }
}

mod real_wait {
    use super::*;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn independent_settings_writer_is_excluded_until_work_publication_releases() {
        let dir = tempfile::tempdir().unwrap();
        let settings_path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).unwrap();
        let db = SettingsDb::open_with_lock_budget(
            &settings_path,
            crate::OpenLockBudget::new(
                std::num::NonZeroU32::new(1).unwrap(),
                std::time::Duration::ZERO,
                std::time::Duration::ZERO,
            )
            .with_busy_timeout(std::time::Duration::from_secs(2)),
        )
        .await
        .unwrap();
        let writer = SettingsDb::open(&settings_path).await.unwrap();
        declare(&db).await;
        let captured = db.board_embedding_identity().await.unwrap();
        let work_path = dir.path().join("work.db");
        let (store, fence) = fixture_on(
            SqliteStorage::open_local_as(&work_path, hylla_storage_sqlite::StoreRole::Work)
                .await
                .unwrap(),
        )
        .await;
        store
            .configure_write_contention(
                hylla_storage_sqlite::contention::WriteContention::from_millis(2000, 1, 0, 0)
                    .unwrap(),
            )
            .await
            .unwrap();
        let work_lock = rusqlite::Connection::open(&work_path).unwrap();
        work_lock.busy_timeout(std::time::Duration::ZERO).unwrap();
        work_lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        let settings_probe = rusqlite::Connection::open(settings_path.as_std_path()).unwrap();
        settings_probe
            .busy_timeout(std::time::Duration::ZERO)
            .unwrap();
        let db_task = db.clone();
        let participant = publication(&store, &fence);
        let task = tokio::spawn(async move {
            db_task
                .publish_board_embedding_attempt(captured, participant)
                .await
        });
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            loop {
                match settings_probe.execute_batch("BEGIN IMMEDIATE") {
                    Ok(()) => settings_probe.execute_batch("ROLLBACK").unwrap(),
                    Err(error) => {
                        assert!(hylla_sqlite::contention::is_lock_refusal(&error));
                        break;
                    }
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("publisher must acquire settings before waiting on work");
        assert!(!task.is_finished());
        let mut disabled = writer.board_search().await.unwrap().unwrap();
        disabled.embeddings = false;
        assert!(matches!(
            writer.board_search_set(&disabled).await,
            Err(SettingsError::LockRetryExhausted { .. })
        ));
        work_lock.execute_batch("ROLLBACK").unwrap();
        let outcome = task.await.unwrap().unwrap();
        assert_eq!(outcome.value.state, WorkEmbeddingResultState::Published);
        writer
            .board_search_set(&disabled)
            .await
            .expect("writer proceeds after publication");
        assert_eq!(db.board_search().await.unwrap(), Some(disabled));
    }

    #[tokio::test]
    async fn cancellation_after_turn_start_keeps_owned_publication_authoritative() {
        let dir = tempfile::tempdir().unwrap();
        let settings_path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).unwrap();
        let db = SettingsDb::open_with_lock_budget(
            &settings_path,
            crate::OpenLockBudget::new(
                std::num::NonZeroU32::new(1).unwrap(),
                std::time::Duration::ZERO,
                std::time::Duration::ZERO,
            )
            .with_busy_timeout(std::time::Duration::from_secs(2)),
        )
        .await
        .unwrap();
        declare(&db).await;
        let captured = db.board_embedding_identity().await.unwrap();
        let path = dir.path().join("work.db");
        let (store, fence) = fixture_on(
            SqliteStorage::open_local_as(&path, hylla_storage_sqlite::StoreRole::Work)
                .await
                .unwrap(),
        )
        .await;
        store
            .configure_write_contention(
                hylla_storage_sqlite::contention::WriteContention::from_millis(2000, 1, 0, 0)
                    .unwrap(),
            )
            .await
            .unwrap();
        let lock = rusqlite::Connection::open(path).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        let participant = publication(&store, &fence);
        let mut pending = Box::pin(db.publish_board_embedding_attempt(captured, participant));
        let probe = rusqlite::Connection::open(settings_path.as_std_path()).unwrap();
        probe.busy_timeout(std::time::Duration::ZERO).unwrap();
        let started = async {
            loop {
                match probe.execute_batch("BEGIN IMMEDIATE") {
                    Ok(()) => probe.execute_batch("ROLLBACK").unwrap(),
                    Err(error) => {
                        assert!(hylla_sqlite::contention::is_lock_refusal(&error));
                        break;
                    }
                }
                tokio::task::yield_now().await;
            }
        };
        tokio::select! {
            result = &mut pending => match result {
                Ok(outcome) => panic!(
                    "work lock must hold publication; completed early: state={:?}, cleanup={:?}",
                    outcome.value.state, outcome.cleanup
                ),
                Err(error) => panic!("work lock must hold publication; completed early: {error:?}"),
            },
            result = tokio::time::timeout(std::time::Duration::from_secs(2), started) => {
                result.expect("settings lock proves blocking turn started");
            }
        }
        drop(pending);
        lock.execute_batch("ROLLBACK").unwrap();
        // The next work turn waits for the owned blocking completion, not caller cancellation.
        assert_eq!(
            store
                .work_embedding_result(&fence, ATTEMPT, 12)
                .await
                .unwrap()
                .unwrap()
                .state,
            WorkEmbeddingResultState::Published
        );
    }
}

#[tokio::test]
async fn work_lock_refusal_honors_declared_attempt_budget_without_publication() {
    for declared in [false, true] {
        let db = SettingsDb::open_in_memory().await.unwrap();
        declare(&db).await;
        let captured = db.board_embedding_identity().await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work.db");
        let (store, fence) = fixture_on(
            SqliteStorage::open_local_as(&path, hylla_storage_sqlite::StoreRole::Work)
                .await
                .unwrap(),
        )
        .await;
        if declared {
            store
                .configure_write_contention(
                    hylla_storage_sqlite::WriteContention::from_millis(0, 3, 0, 0).unwrap(),
                )
                .await
                .unwrap();
        }
        let lock = rusqlite::Connection::open(path).unwrap();
        lock.execute_batch("BEGIN IMMEDIATE").unwrap();
        let before = store.lock_retry_snapshot();
        let result = db
            .publish_board_embedding_attempt(captured, publication(&store, &fence))
            .await;
        match result {
            Err(hylla_sqlite::PairError::Operation(BoardEmbeddingPublicationError::Storage(
                hylla_storage_sqlite::SqliteError::WriteContention { attempts: 3, .. },
            ))) if declared => {}
            Err(hylla_sqlite::PairError::Operation(BoardEmbeddingPublicationError::Storage(
                hylla_storage_sqlite::SqliteError::WriteContentionUndeclared { .. },
            ))) if !declared => {}
            _ => panic!("work acquisition must expose the declared contention outcome"),
        }
        let after = store.lock_retry_snapshot();
        assert_eq!(
            after.lock_retries - before.lock_retries,
            if declared { 2 } else { 0 }
        );
        lock.execute_batch("ROLLBACK").unwrap();
        assert_eq!(
            store
                .work_embedding_result(&fence, ATTEMPT, 12)
                .await
                .unwrap()
                .unwrap()
                .state,
            WorkEmbeddingResultState::Accepted
        );
        db.board_search_set(&db.board_search().await.unwrap().unwrap())
            .await
            .expect("settings exclusion released after refusal");
    }
}

#[test]
fn typed_bridge_completes_with_one_blocking_worker() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        let db = SettingsDb::open_in_memory().await.unwrap();
        declare(&db).await;
        let captured = db.board_embedding_identity().await.unwrap();
        let (store, fence) = fixture().await;
        let outcome = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            db.publish_board_embedding_attempt(captured, publication(&store, &fence)),
        )
        .await
        .expect("one blocking turn must not wait for a second worker")
        .unwrap();
        assert_eq!(outcome.value.state, WorkEmbeddingResultState::Published);
    });
}
