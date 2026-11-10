//! Recovery contracts use owned file stores and the public adapter boundary.

use hylla_model::{
    ArtifactRef, ChangeSet, Node, NodeCore, NodeIdBuilder, Scope, Snapshot, SnapshotWindow,
};
use hylla_storage::{
    EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, Storage, WorkEmbeddingAcceptedBatch,
    WorkEmbeddingCoverageKey, WorkEmbeddingDeclarationId, WorkEmbeddingJobError,
    WorkEmbeddingJobFence, WorkEmbeddingJobLease, WorkEmbeddingJobResult, WorkEmbeddingResultState,
};
use hylla_storage_sqlite::{SqliteError, SqliteStorage};

const OWNER: &str = "11111111-1111-4111-8111-111111111111";
const NEXT_OWNER: &str = "22222222-2222-4222-8222-222222222222";
const ATTEMPT: &str = "33333333-3333-4333-8333-333333333333";
const NEXT_ATTEMPT: &str = "44444444-4444-4444-8444-444444444444";

fn scope() -> ArtifactRef {
    ArtifactRef::new("hylla.work", "main").unwrap()
}

fn declaration(byte: char) -> WorkEmbeddingDeclarationId {
    WorkEmbeddingDeclarationId::parse(byte.to_string().repeat(64)).unwrap()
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

fn node() -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(&scope())
                .segment("recovery-card")
                .build(),
            scope: Scope::Artifact(scope()),
            kind: "work.Card".into(),
            name: "recovery-card".into(),
            content: Some("owned recovery card content".into()),
            ..Default::default()
        },
        version: SnapshotWindow::open(Snapshot::committed(1).unwrap()),
        enrichment: None,
    }
}

fn coverage_key(node: &Node) -> WorkEmbeddingCoverageKey {
    WorkEmbeddingCoverageKey {
        node_id: node.core.id.clone(),
        facet: EmbeddingFacet::Content,
        version_start: node.version.version_start,
        content_fingerprint: node.core.content_fingerprint(),
    }
}

async fn claim(
    store: &SqliteStorage,
    job_uuid: &str,
    owner: &str,
    now_ms: i64,
    lease_until_ms: i64,
) -> WorkEmbeddingJobFence {
    store
        .claim_work_embedding_job(
            job_uuid,
            owner,
            WorkEmbeddingJobLease {
                now_ms,
                lease_until_ms,
            },
        )
        .await
        .unwrap()
}

async fn accepted(store: &SqliteStorage) -> (WorkEmbeddingJobFence, WorkEmbeddingJobResult) {
    let node = node();
    Storage::apply(
        store,
        ChangeSet {
            scope: Scope::Artifact(scope()),
            nodes: vec![node.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        },
    )
    .await
    .unwrap();
    let job = store
        .admit_work_embedding_job(&scope(), &declaration('a'))
        .await
        .unwrap();
    let fence = claim(store, &job.uuid, OWNER, 10, 20).await;
    let batch = WorkEmbeddingAcceptedBatch {
        job_uuid: job.uuid,
        attempt_uuid: ATTEMPT.into(),
        writes: vec![EmbeddingWrite {
            node_id: node.core.id.clone(),
            facet: EmbeddingFacet::Content,
            expected_version_start: node.version.version_start,
            expected_content_fingerprint: node.core.content_fingerprint(),
            outcome: EmbeddingOutcome::Embedded(vec![0.25, 0.0, 0.75]),
        }],
    };
    let saved = store
        .checkpoint_work_embedding_result(&fence, batch, 11)
        .await
        .unwrap();
    assert_eq!(saved.state, WorkEmbeddingResultState::Accepted);
    (fence, saved)
}

fn assert_stale<T>(result: Result<T, SqliteError>) {
    assert!(matches!(
        result,
        Err(SqliteError::WorkEmbeddingJob(
            WorkEmbeddingJobError::StaleFence
        ))
    ));
}

#[tokio::test]
async fn known_attempt_reopens_and_publishes_under_takeover_without_provider() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (old, saved) = accepted(&store).await;
    drop(store);

    let reopened = open(&path).await;
    let current = claim(&reopened, &old.job_uuid, NEXT_OWNER, 20, 40).await;
    assert_stale(reopened.work_embedding_result(&old, ATTEMPT, 21).await);
    let recovered = reopened
        .work_embedding_result(&current, ATTEMPT, 21)
        .await
        .unwrap()
        .unwrap();
    assert!(recovered == saved);
    let published = reopened
        .publish_work_embedding_accepted_attempt(&current, ATTEMPT, &scope(), &declaration('a'), 21)
        .await
        .unwrap();
    assert_eq!(published.uuid, saved.uuid);
    assert!(published.batch == saved.batch);
    assert_eq!(published.state, WorkEmbeddingResultState::Published);
}

#[tokio::test]
async fn accepted_attempt_discovery_reopens_under_current_fence_and_excludes_other_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (old, saved) = accepted(&store).await;
    let replacement = replace_node(&store).await;
    let refused = store
        .publish_work_embedding_accepted_attempt(&old, ATTEMPT, &scope(), &declaration('a'), 12)
        .await
        .unwrap();
    assert_eq!(refused.state, WorkEmbeddingResultState::CasRefused);

    let mut batch = saved.batch.clone();
    batch.writes[0].expected_version_start = replacement.version.version_start;
    batch.writes[0].expected_content_fingerprint = replacement.core.content_fingerprint();
    batch.attempt_uuid = "55555555-5555-4555-8555-555555555555".into();
    store
        .checkpoint_work_embedding_result(&old, batch.clone(), 13)
        .await
        .unwrap();
    let published = store
        .publish_work_embedding_accepted_attempt(
            &old,
            &batch.attempt_uuid,
            &scope(),
            &declaration('a'),
            14,
        )
        .await
        .unwrap();
    assert_eq!(published.state, WorkEmbeddingResultState::Published);

    batch.attempt_uuid = "66666666-6666-4666-8666-666666666666".into();
    let first = store
        .checkpoint_work_embedding_result(&old, batch.clone(), 15)
        .await
        .unwrap();
    batch.attempt_uuid = "77777777-7777-4777-8777-777777777777".into();
    let second = store
        .checkpoint_work_embedding_result(&old, batch.clone(), 16)
        .await
        .unwrap();
    assert_eq!(first.state, WorkEmbeddingResultState::Accepted);
    assert_eq!(second.state, WorkEmbeddingResultState::Accepted);

    let other_job = store
        .admit_work_embedding_job(&scope(), &declaration('b'))
        .await
        .unwrap();
    let other = claim(&store, &other_job.uuid, OWNER, 16, 40).await;
    batch.job_uuid = other_job.uuid;
    batch.attempt_uuid = NEXT_ATTEMPT.into();
    let unrelated_saved = store
        .checkpoint_work_embedding_result(&other, batch, 17)
        .await
        .unwrap();
    drop(store);

    let reopened = open(&path).await;
    let current = claim(&reopened, &old.job_uuid, NEXT_OWNER, 20, 40).await;
    assert_stale(reopened.accepted_work_embedding_results(&old, 21).await);
    // Exact membership rejects truncation as well as unrelated or terminal results.
    let discovered = reopened
        .accepted_work_embedding_results(&current, 21)
        .await
        .unwrap();
    assert_eq!(discovered.len(), 2);
    assert!(discovered.contains(&first));
    assert!(discovered.contains(&second));
    for result in &discovered {
        reopened
            .publish_work_embedding_accepted_attempt(
                &current,
                &result.batch.attempt_uuid,
                &scope(),
                &declaration('a'),
                21,
            )
            .await
            .unwrap();
    }
    assert!(
        reopened
            .accepted_work_embedding_results(&current, 22)
            .await
            .unwrap()
            .is_empty()
    );
    let unrelated = reopened
        .accepted_work_embedding_results(&other, 22)
        .await
        .unwrap();
    assert_eq!(unrelated.len(), 1);
    assert!(unrelated[0] == unrelated_saved);
}

#[tokio::test]
async fn coverage_requires_published_exact_declaration_node_facet_version_and_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (old, _) = accepted(&store).await;
    let key = coverage_key(&node());
    assert!(
        !store.work_embedding_coverage(&old, &key, 12).await.unwrap(),
        "accepted is not coverage"
    );
    store
        .publish_work_embedding_accepted_attempt(&old, ATTEMPT, &scope(), &declaration('a'), 12)
        .await
        .unwrap();
    drop(store);

    let reopened = open(&path).await;
    let current = claim(&reopened, &old.job_uuid, NEXT_OWNER, 20, 40).await;
    assert_stale(reopened.work_embedding_coverage(&old, &key, 21).await);
    assert!(
        reopened
            .work_embedding_coverage(&current, &key, 21)
            .await
            .unwrap()
    );

    let mut wrong_node = key.clone();
    wrong_node.node_id = NodeIdBuilder::new(&scope())
        .segment("different-card")
        .build();
    let mut wrong_facet = key.clone();
    wrong_facet.facet = EmbeddingFacet::Summary;
    let mut wrong_version = key.clone();
    wrong_version.version_start = Snapshot::committed(2).unwrap();
    let mut changed_content = node();
    changed_content.core.content = Some("different content at the same version".into());
    let wrong_fingerprint = coverage_key(&changed_content);
    assert_ne!(
        wrong_fingerprint.content_fingerprint,
        key.content_fingerprint
    );
    for mismatch in [wrong_node, wrong_facet, wrong_version, wrong_fingerprint] {
        assert!(
            !reopened
                .work_embedding_coverage(&current, &mismatch, 21)
                .await
                .unwrap()
        );
    }
    let other_job = reopened
        .admit_work_embedding_job(&scope(), &declaration('b'))
        .await
        .unwrap();
    let other = claim(&reopened, &other_job.uuid, OWNER, 21, 40).await;
    assert!(
        !reopened
            .work_embedding_coverage(&other, &key, 22)
            .await
            .unwrap()
    );
    assert!(
        reopened
            .work_embedding_coverage(&current, &key, 22)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn exact_current_coverage_excludes_unrelated_payload_before_hydration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (fence, _) = accepted(&store).await;
    let target = node();
    assert!(
        !store
            .current_work_embedding_node(&scope(), &declaration('a'), &target.core.id)
            .await
            .unwrap(),
        "accepted is not current coverage"
    );
    store
        .publish_work_embedding_accepted_attempt(&fence, ATTEMPT, &scope(), &declaration('a'), 12)
        .await
        .unwrap();

    let mut unrelated = node();
    unrelated.core.id = NodeIdBuilder::new(&scope())
        .segment("unrelated-card")
        .build();
    unrelated.core.name = "unrelated-card".into();
    unrelated.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
    Storage::apply(
        &store,
        ChangeSet {
            scope: Scope::Artifact(scope()),
            nodes: vec![unrelated.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        },
    )
    .await
    .unwrap();
    store
        .checkpoint_work_embedding_result(
            &fence,
            WorkEmbeddingAcceptedBatch {
                job_uuid: fence.job_uuid.clone(),
                attempt_uuid: NEXT_ATTEMPT.into(),
                writes: vec![EmbeddingWrite {
                    node_id: unrelated.core.id.clone(),
                    facet: EmbeddingFacet::Content,
                    expected_version_start: unrelated.version.version_start,
                    expected_content_fingerprint: unrelated.core.content_fingerprint(),
                    outcome: EmbeddingOutcome::Embedded(vec![0.25, 0.0, 0.75]),
                }],
            },
            13,
        )
        .await
        .unwrap();
    store
        .publish_work_embedding_accepted_attempt(
            &fence,
            NEXT_ATTEMPT,
            &scope(),
            &declaration('a'),
            14,
        )
        .await
        .unwrap();
    assert_eq!(
        store
            .current_work_embedding_nodes(&scope(), &declaration('a'))
            .await
            .unwrap()
            .len(),
        2,
        "both payloads must enter the unfiltered control"
    );

    // An unrelated decoding failure distinguishes SQL filtering from fetch-and-filter.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE nodes SET locator_json='not-json' WHERE node_id=?1 AND version_end IS NULL",
            [unrelated.core.id.as_str()],
        )
        .unwrap();
    assert!(
        store
            .current_work_embedding_node(&scope(), &declaration('a'), &target.core.id)
            .await
            .unwrap()
    );
    assert!(
        !store
            .current_work_embedding_node(&scope(), &declaration('b'), &target.core.id)
            .await
            .unwrap()
    );
    let missing = NodeIdBuilder::new(&scope()).segment("missing-card").build();
    assert!(
        !store
            .current_work_embedding_node(&scope(), &declaration('a'), &missing)
            .await
            .unwrap()
    );
    assert!(
        store
            .current_work_embedding_node(&scope(), &declaration('a'), &unrelated.core.id)
            .await
            .is_err(),
        "exact lookup must still validate its own payload"
    );
    assert!(
        store
            .current_work_embedding_nodes(&scope(), &declaration('a'))
            .await
            .is_err(),
        "the broad control must encounter the unrelated payload"
    );

    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        "UPDATE nodes SET embedding_rejected=1 WHERE node_id=?1 AND version_end IS NULL",
        [target.core.id.as_str()],
    )
    .unwrap();
    assert!(
        !store
            .current_work_embedding_node(&scope(), &declaration('a'), &target.core.id)
            .await
            .unwrap(),
        "a rejected node is not ready"
    );
    conn.execute(
        "UPDATE nodes SET embedding_rejected=0 WHERE node_id=?1 AND version_end IS NULL",
        [target.core.id.as_str()],
    )
    .unwrap();
    assert!(
        store
            .current_work_embedding_node(&scope(), &declaration('a'), &target.core.id)
            .await
            .unwrap(),
        "restoring the guard restores coverage"
    );
    drop(conn);
    replace_node(&store).await;
    assert!(
        !store
            .current_work_embedding_node(&scope(), &declaration('a'), &target.core.id)
            .await
            .unwrap(),
        "historical coverage cannot cover a new current window"
    );
}

async fn replace_node(store: &SqliteStorage) -> Node {
    let mut replacement = node();
    replacement.core.content = Some("replacement card content".into());
    replacement.version = SnapshotWindow::open(Snapshot::committed(2).unwrap());
    Storage::apply(
        store,
        ChangeSet {
            scope: Scope::Artifact(scope()),
            nodes: vec![replacement.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        },
    )
    .await
    .unwrap();
    replacement
}

#[tokio::test]
async fn published_coverage_does_not_cover_a_replaced_current_node_or_its_historical_key() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("work.db")).await;
    let (fence, _) = accepted(&store).await;
    let historical_key = coverage_key(&node());
    store
        .publish_work_embedding_accepted_attempt(&fence, ATTEMPT, &scope(), &declaration('a'), 12)
        .await
        .unwrap();
    assert!(
        store
            .work_embedding_coverage(&fence, &historical_key, 12)
            .await
            .unwrap()
    );
    let replacement = replace_node(&store).await;
    let current = Storage::get_node(&store, &Scope::Artifact(scope()), &replacement.core.id)
        .await
        .unwrap();
    assert_eq!(
        current.version.version_start,
        replacement.version.version_start
    );
    assert_eq!(
        current.core.content_fingerprint(),
        replacement.core.content_fingerprint()
    );
    assert!(
        !store
            .work_embedding_coverage(&fence, &historical_key, 13)
            .await
            .unwrap()
    );
    assert!(
        !store
            .work_embedding_coverage(&fence, &coverage_key(&current), 13)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn published_coverage_rejects_changed_current_fingerprint_at_the_same_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("work.db")).await;
    let (fence, _) = accepted(&store).await;
    let original = node();
    let historical_key = coverage_key(&original);
    store
        .publish_work_embedding_accepted_attempt(&fence, ATTEMPT, &scope(), &declaration('a'), 12)
        .await
        .unwrap();
    assert!(
        store
            .work_embedding_coverage(&fence, &historical_key, 12)
            .await
            .unwrap()
    );

    let mut changed = original;
    changed.core.content = Some("different current content at the same snapshot".into());
    Storage::apply(
        &store,
        ChangeSet {
            scope: Scope::Artifact(scope()),
            nodes: vec![changed.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        },
    )
    .await
    .unwrap();
    let current = Storage::get_node(&store, &Scope::Artifact(scope()), &changed.core.id)
        .await
        .unwrap();
    assert_eq!(current.version.version_start, historical_key.version_start);
    assert_eq!(
        current.core.content_fingerprint(),
        changed.core.content_fingerprint()
    );
    assert_ne!(
        current.core.content_fingerprint(),
        historical_key.content_fingerprint
    );
    assert!(
        !store
            .work_embedding_coverage(&fence, &historical_key, 13)
            .await
            .unwrap()
    );
    assert!(
        !store
            .work_embedding_coverage(&fence, &coverage_key(&current), 13)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn published_coverage_rejects_aba_content_at_a_later_current_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("work.db")).await;
    let (fence, _) = accepted(&store).await;
    let historical_key = coverage_key(&node());
    store
        .publish_work_embedding_accepted_attempt(&fence, ATTEMPT, &scope(), &declaration('a'), 12)
        .await
        .unwrap();
    assert!(
        store
            .work_embedding_coverage(&fence, &historical_key, 12)
            .await
            .unwrap()
    );
    replace_node(&store).await;

    let mut restored = node();
    restored.version = SnapshotWindow::open(Snapshot::committed(3).unwrap());
    Storage::apply(
        &store,
        ChangeSet {
            scope: Scope::Artifact(scope()),
            nodes: vec![restored.clone()],
            edges: vec![],
            evict_file_paths: vec![],
        },
    )
    .await
    .unwrap();
    let current = Storage::get_node(&store, &Scope::Artifact(scope()), &restored.core.id)
        .await
        .unwrap();
    assert_eq!(
        current.version.version_start,
        restored.version.version_start
    );
    assert_ne!(current.version.version_start, historical_key.version_start);
    assert_eq!(
        current.core.content_fingerprint(),
        historical_key.content_fingerprint
    );
    assert!(
        !store
            .work_embedding_coverage(&fence, &historical_key, 13)
            .await
            .unwrap()
    );
    assert!(
        !store
            .work_embedding_coverage(&fence, &coverage_key(&current), 13)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn cas_refused_attempt_is_terminal_and_not_discovered_as_accepted_or_covered() {
    let dir = tempfile::tempdir().unwrap();
    let store = open(&dir.path().join("work.db")).await;
    let (fence, saved) = accepted(&store).await;
    let replacement = replace_node(&store).await;
    let refused = store
        .publish_work_embedding_accepted_attempt(&fence, ATTEMPT, &scope(), &declaration('a'), 12)
        .await
        .unwrap();
    assert_eq!(refused.state, WorkEmbeddingResultState::CasRefused);
    assert_eq!(refused.uuid, saved.uuid);
    assert!(
        store
            .accepted_work_embedding_results(&fence, 13)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        !store
            .work_embedding_coverage(&fence, &coverage_key(&node()), 13)
            .await
            .unwrap()
    );
    assert!(
        !store
            .work_embedding_coverage(&fence, &coverage_key(&replacement), 13)
            .await
            .unwrap()
    );

    let mut next_batch = saved.batch;
    next_batch.attempt_uuid = NEXT_ATTEMPT.into();
    next_batch.writes[0].expected_version_start = replacement.version.version_start;
    next_batch.writes[0].expected_content_fingerprint = replacement.core.content_fingerprint();
    let accepted = store
        .checkpoint_work_embedding_result(&fence, next_batch, 13)
        .await
        .unwrap();
    let discovered = store
        .accepted_work_embedding_results(&fence, 14)
        .await
        .unwrap();
    assert_eq!(discovered.len(), 1);
    assert!(discovered[0] == accepted);
}

#[tokio::test]
async fn owner_fenced_release_allows_immediate_claim_but_stale_release_preserves_new_owner() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("work.db");
    let store = open(&path).await;
    let (old, saved) = accepted(&store).await;
    let unrelated_job = store
        .admit_work_embedding_job(&scope(), &declaration('b'))
        .await
        .unwrap();
    let unrelated = claim(&store, &unrelated_job.uuid, NEXT_OWNER, 10, 100).await;
    store.release_work_embedding_job(&old, 12).await.unwrap();
    store
        .validate_work_embedding_job_fence(&unrelated, 12)
        .await
        .unwrap();
    assert_stale(store.validate_work_embedding_job_fence(&old, 12).await);
    let current = claim(&store, &old.job_uuid, NEXT_OWNER, 12, 40).await;
    assert_eq!(current.epoch, old.epoch + 1);
    assert_stale(store.release_work_embedding_job(&old, 13).await);
    store
        .validate_work_embedding_job_fence(&current, 13)
        .await
        .unwrap();
    assert!(matches!(
        store
            .claim_work_embedding_job(
                &current.job_uuid,
                OWNER,
                WorkEmbeddingJobLease {
                    now_ms: 13,
                    lease_until_ms: 50
                },
            )
            .await,
        Err(SqliteError::WorkEmbeddingJob(
            WorkEmbeddingJobError::OwnerActive
        ))
    ));
    drop(store);

    let reopened = open(&path).await;
    reopened
        .validate_work_embedding_job_fence(&current, 14)
        .await
        .unwrap();
    let recovered = reopened
        .work_embedding_result(&current, ATTEMPT, 14)
        .await
        .unwrap()
        .unwrap();
    assert!(
        recovered == saved,
        "release must preserve accepted recovery data"
    );
    reopened
        .release_work_embedding_job(&current, 14)
        .await
        .unwrap();
    let next = claim(&reopened, &current.job_uuid, OWNER, 14, 50).await;
    assert_eq!(next.epoch, current.epoch + 1);
    assert_stale(reopened.release_work_embedding_job(&current, 15).await);
    reopened
        .validate_work_embedding_job_fence(&next, 15)
        .await
        .unwrap();

    reopened
        .release_work_embedding_job(&next, 16)
        .await
        .unwrap();
    let same_owner = claim(&reopened, &next.job_uuid, OWNER, 16, 60).await;
    assert_eq!(same_owner.epoch, next.epoch + 1);
    assert_stale(reopened.release_work_embedding_job(&next, 17).await);
    reopened
        .validate_work_embedding_job_fence(&same_owner, 17)
        .await
        .unwrap();
    reopened
        .validate_work_embedding_job_fence(&unrelated, 17)
        .await
        .unwrap();
}
