//! A write to a board file reads the file's stamp again under its own write
//! lock. A handle kept open while a newer build stamps the file writes nothing:
//! the writer refuses with the stamp it found and the newest stamp the work
//! role reads, and every row of the file stays as it was. Each writer runs
//! twice on a fresh file: once on the stamp this build wrote, where it must
//! succeed, and once after a second connection stamps the file newer. A file
//! stamped Lean under the handle is refused the same way, as no Lean write is
//! built yet.

use std::cell::RefCell;
use std::path::Path;

use crate::board_embed_support::*;
use hylla_model::ChangeSet;
use hylla_storage::{
    ArtifactMeta, CasExpectation, CasIntent, EmbeddingFacet, ExternalFact, SnapshotVersion,
    WORK_FORMAT_LEAN, WorkEmbeddingAcceptedBatch, WorkEmbeddingCoverageKey,
    WorkEmbeddingDeclarationId, WorkEmbeddingJobFence, WorkEmbeddingJobLease, WorkReceiptStage,
    WorkReceiptStamp, traits::InitializeContentExpected,
};
use hylla_storage_sqlite::{
    BoardEmbedFence, BoardEmbedResult, BoardEmbedSetAside, SqliteError, SqliteStorage,
    WorkNoticeRow,
};
use hylla_test_support::board_format::{BOARD_FORMATS, BoardFormat};
use hylla_test_support::fixtures::make_node;
use rusqlite::Connection;

/// A stamp no build has written yet.
const NEWER: i64 = WORK_FORMAT_LEAN + 1;
const LEGACY: &[BoardFormat] = &[BoardFormat::Legacy];
const COMPACT: &[BoardFormat] = &[BoardFormat::Compact];

const OWNER: &str = "11111111-1111-4111-8111-111111111111";
const ATTEMPT: &str = "33333333-3333-4333-8333-333333333333";

#[derive(Debug, Clone, Copy)]
enum Writer {
    BoardEmbedClaim,
    BoardEmbedRenew,
    BoardEmbedRelease,
    BoardEmbedReleaseOwner,
    BoardEmbedProviderFailed,
    BoardEmbedProviderRecovered,
    BoardEmbedBeginGeneration,
    BoardEmbedClosePage,
    BoardEmbedFillPage,
    BoardEmbedPublish,
    BoardEmbedPieceFailed,
    BoardEmbedSetAside,
    BoardEmbedDefer,
    BoardEmbedUnpark,
    BoardEmbedRetryFailedKeys,
    BoardEmbedRetryStale,
    WorkNoticeInsert,
    WorkNoticesMarkRead,
    WorkNoticesDelete,
    StampWorkReceipts,
    PublishWorkAddressedRoutes,
    PublishWorkReceiptRoutes,
    AdmitWorkEmbeddingJob,
    ClaimWorkEmbeddingJob,
    RenewWorkEmbeddingJob,
    ReleaseWorkEmbeddingJob,
    ValidateWorkEmbeddingJobFence,
    CheckpointWorkEmbeddingResult,
    WorkEmbeddingResult,
    AcceptedWorkEmbeddingResults,
    WorkEmbeddingCoverage,
    PublishWorkEmbeddingAcceptedAttempt,
    Apply,
    ApplyForward,
    ApplyForwardAtEpoch,
    ApplyCas,
    ApplyCasForward,
    UpsertArtifact,
    AdvanceArtifactLatestVersion,
    DeleteArtifact,
    RecordDoiBinding,
    RecordExternalFacts,
    RecordActivation,
    RecordSnapshotVersion,
}

/// Every writer a board file's handle can run, with the formats it writes.
const CASES: &[(Writer, &[BoardFormat])] = &[
    (Writer::BoardEmbedClaim, &BOARD_FORMATS),
    (Writer::BoardEmbedRenew, &BOARD_FORMATS),
    (Writer::BoardEmbedRelease, &BOARD_FORMATS),
    (Writer::BoardEmbedReleaseOwner, &BOARD_FORMATS),
    (Writer::BoardEmbedProviderFailed, &BOARD_FORMATS),
    (Writer::BoardEmbedProviderRecovered, &BOARD_FORMATS),
    (Writer::BoardEmbedBeginGeneration, &BOARD_FORMATS),
    (Writer::BoardEmbedClosePage, &BOARD_FORMATS),
    (Writer::BoardEmbedFillPage, &BOARD_FORMATS),
    (Writer::BoardEmbedPublish, &BOARD_FORMATS),
    (Writer::BoardEmbedPieceFailed, &BOARD_FORMATS),
    (Writer::BoardEmbedSetAside, &BOARD_FORMATS),
    (Writer::BoardEmbedDefer, &BOARD_FORMATS),
    (Writer::BoardEmbedUnpark, &BOARD_FORMATS),
    (Writer::BoardEmbedRetryFailedKeys, &BOARD_FORMATS),
    (Writer::BoardEmbedRetryStale, &BOARD_FORMATS),
    (Writer::WorkNoticeInsert, COMPACT),
    (Writer::WorkNoticesMarkRead, COMPACT),
    (Writer::WorkNoticesDelete, COMPACT),
    (Writer::StampWorkReceipts, COMPACT),
    (Writer::PublishWorkAddressedRoutes, LEGACY),
    (Writer::PublishWorkReceiptRoutes, LEGACY),
    (Writer::AdmitWorkEmbeddingJob, LEGACY),
    (Writer::ClaimWorkEmbeddingJob, LEGACY),
    (Writer::RenewWorkEmbeddingJob, LEGACY),
    (Writer::ReleaseWorkEmbeddingJob, LEGACY),
    (Writer::ValidateWorkEmbeddingJobFence, LEGACY),
    (Writer::CheckpointWorkEmbeddingResult, LEGACY),
    (Writer::WorkEmbeddingResult, LEGACY),
    (Writer::AcceptedWorkEmbeddingResults, LEGACY),
    (Writer::WorkEmbeddingCoverage, LEGACY),
    (Writer::PublishWorkEmbeddingAcceptedAttempt, LEGACY),
    (Writer::Apply, &BOARD_FORMATS),
    (Writer::ApplyForward, &BOARD_FORMATS),
    (Writer::ApplyForwardAtEpoch, &BOARD_FORMATS),
    (Writer::ApplyCas, &BOARD_FORMATS),
    (Writer::ApplyCasForward, &BOARD_FORMATS),
    (Writer::UpsertArtifact, LEGACY),
    (Writer::AdvanceArtifactLatestVersion, LEGACY),
    (Writer::DeleteArtifact, LEGACY),
    (Writer::RecordDoiBinding, LEGACY),
    (Writer::RecordExternalFacts, LEGACY),
    (Writer::RecordActivation, LEGACY),
    (Writer::RecordSnapshotVersion, LEGACY),
];

/// What one call came back with.
enum Outcome {
    Wrote,
    /// The writer's own refusal, which is not the one under test.
    Refused(String),
    Failed(SqliteError),
}

impl Outcome {
    fn describe(&self) -> String {
        match self {
            Self::Wrote => "wrote".to_owned(),
            Self::Refused(why) => format!("the writer refused: {why}"),
            Self::Failed(error) => format!("failed: {error:?}"),
        }
    }
}

fn stored<T>(result: Result<T, SqliteError>) -> Outcome {
    match result {
        Ok(_) => Outcome::Wrote,
        Err(error) => Outcome::Failed(error),
    }
}

fn fenced<T: std::fmt::Debug>(result: Result<BoardEmbedResult<T>, SqliteError>) -> Outcome {
    match result {
        Ok(Ok(_)) => Outcome::Wrote,
        Ok(Err(refused)) => Outcome::Refused(format!("{refused:?}")),
        Err(error) => Outcome::Failed(error),
    }
}

/// Every row of every stored table of the file, each table's rows sorted.
/// Virtual tables are read through the tables that store them.
fn every_row(conn: &Connection) -> Vec<String> {
    let tables: Vec<String> = conn
        .prepare(
            "SELECT name FROM sqlite_master WHERE type = 'table'
             AND coalesce(sql, '') NOT LIKE 'CREATE VIRTUAL%' ORDER BY name",
        )
        .expect("tables")
        .query_map([], |row| row.get(0))
        .expect("tables")
        .collect::<Result<_, _>>()
        .expect("tables");
    let mut all = Vec::new();
    for table in tables {
        let mut statement = conn
            .prepare(&format!("SELECT * FROM \"{table}\""))
            .expect("read table");
        let columns = statement.column_count();
        let mut rows: Vec<String> = statement
            .query_map([], |row| {
                (0..columns)
                    .map(|column| row.get::<_, rusqlite::types::Value>(column))
                    .collect::<Result<Vec<_>, _>>()
            })
            .expect("rows")
            .map(|row| format!("{table}: {:?}", row.expect("row")))
            .collect();
        rows.sort();
        all.extend(rows);
    }
    all
}

fn stamp(path: &Path) -> i64 {
    raw(path)
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .expect("stamp")
}

fn declaration() -> WorkEmbeddingDeclarationId {
    WorkEmbeddingDeclarationId::parse("a".repeat(64)).expect("declaration")
}

fn lease(now_ms: i64, lease_until_ms: i64) -> WorkEmbeddingJobLease {
    WorkEmbeddingJobLease {
        now_ms,
        lease_until_ms,
    }
}

fn notice(key: u8) -> WorkNoticeRow {
    WorkNoticeRow {
        key: [key; 16],
        uuid: format!("00000000-0000-4000-8000-0000000000{key:02x}"),
        at: "2026-11-12T10:00:00Z".to_owned(),
        source: 0,
        kind: 4,
        agent: "orchestrator".to_owned(),
        tab_id: 3,
        leaf_id: 7,
        session: None,
        shell_pid: None,
        title: None,
        question_id: None,
        origin: None,
        read: false,
    }
}

/// One new node of the board's artifact with some text, in a batch of its
/// own.
fn one_node(key: &str) -> ChangeSet {
    let mut node = make_node(&artifact(), key, at(1).value());
    node.core.content = Some("some text".to_owned());
    ChangeSet {
        scope: scope(),
        nodes: vec![node],
        edges: vec![],
        evict_file_paths: vec![],
    }
}

fn create_missing(key: &str) -> CasExpectation {
    CasExpectation {
        node_id: node_id(key),
        expected_snapshot_start: at(1),
        intent: CasIntent::InitializeContent {
            expected: InitializeContentExpected::Missing,
            requires_open: std::collections::BTreeSet::new(),
        },
    }
}

fn meta() -> ArtifactMeta {
    ArtifactMeta {
        display_name: "the board".to_owned(),
        latest_version: at(1),
        split_label: None,
        structural_only: false,
    }
}

/// A board with the card "a" queued and the worker through the close and the
/// fill of MODEL, so every fenced write may run.
async fn ready_with_card(store: &SqliteStorage, path: &Path) -> BoardEmbedFence {
    insert(&raw(path), "a", "work.card", 1, CARD);
    ready(store, "w").await
}

/// A claimed job of the board's artifact with the card "a" written.
async fn claimed_job(store: &SqliteStorage, path: &Path) -> WorkEmbeddingJobFence {
    insert(&raw(path), "a", "work.card", 1, CARD);
    let job = store
        .admit_work_embedding_job(&artifact(), &declaration())
        .await
        .expect("admit");
    store
        .claim_work_embedding_job(&job.uuid, OWNER, lease(10, 20))
        .await
        .expect("claim job")
}

fn accepted_batch(fence: &WorkEmbeddingJobFence) -> WorkEmbeddingAcceptedBatch {
    WorkEmbeddingAcceptedBatch {
        job_uuid: fence.job_uuid.clone(),
        attempt_uuid: ATTEMPT.to_owned(),
        writes: vec![embedded("a", "work.card", 1, CARD, 0)],
    }
}

/// Arranges the file for the writer, calls newer, then makes the one call.
async fn run(writer: Writer, store: &SqliteStorage, path: &Path, newer: &dyn Fn()) -> Outcome {
    let (s, clock) = (scope(), fixed(NOW));
    match writer {
        Writer::BoardEmbedClaim => {
            newer();
            match store.board_embed_claim(&s, "w", &clock, LEASE).await {
                Ok(Some(_)) => Outcome::Wrote,
                Ok(None) => Outcome::Refused("held".to_owned()),
                Err(error) => Outcome::Failed(error),
            }
        }
        Writer::BoardEmbedRenew => {
            let fence = claim(store, "w", NOW).await;
            newer();
            match store.board_embed_renew(&s, &fence, &clock, LEASE).await {
                Ok(Some(_)) => Outcome::Wrote,
                Ok(None) => Outcome::Refused("fence lost".to_owned()),
                Err(error) => Outcome::Failed(error),
            }
        }
        Writer::BoardEmbedRelease => {
            let fence = claim(store, "w", NOW).await;
            newer();
            match store.board_embed_release(&s, &fence).await {
                Ok(true) => Outcome::Wrote,
                Ok(false) => Outcome::Refused("not held".to_owned()),
                Err(error) => Outcome::Failed(error),
            }
        }
        Writer::BoardEmbedReleaseOwner => {
            claim(store, "w", NOW).await;
            newer();
            match store.board_embed_release_owner(&s, "w").await {
                Ok(true) => Outcome::Wrote,
                Ok(false) => Outcome::Refused("not held".to_owned()),
                Err(error) => Outcome::Failed(error),
            }
        }
        Writer::BoardEmbedProviderFailed => {
            let fence = ready_with_card(store, path).await;
            newer();
            fenced(
                store
                    .board_embed_provider_failed(&s, &fence, &clock, MODEL, "down", 10)
                    .await,
            )
        }
        Writer::BoardEmbedProviderRecovered => {
            let fence = ready_with_card(store, path).await;
            newer();
            fenced(
                store
                    .board_embed_provider_recovered(&s, &fence, &clock, MODEL)
                    .await,
            )
        }
        Writer::BoardEmbedBeginGeneration => {
            let fence = claim(store, "w", NOW).await;
            newer();
            fenced(
                store
                    .board_embed_begin_generation(&s, &fence, &clock, MODEL)
                    .await,
            )
        }
        Writer::BoardEmbedClosePage => {
            let fence = claim(store, "w", NOW).await;
            done(
                store
                    .board_embed_begin_generation(&s, &fence, &clock, MODEL)
                    .await
                    .expect("begin"),
            );
            newer();
            fenced(
                store
                    .board_embed_close_page(&s, &fence, &clock, MODEL, 10)
                    .await,
            )
        }
        Writer::BoardEmbedFillPage => {
            let fence = claim(store, "w", NOW).await;
            done(
                store
                    .board_embed_begin_generation(&s, &fence, &clock, MODEL)
                    .await
                    .expect("begin"),
            );
            loop {
                let page = done(
                    store
                        .board_embed_close_page(&s, &fence, &clock, MODEL, 1_000)
                        .await
                        .expect("close"),
                );
                if !page.more {
                    break;
                }
            }
            newer();
            fenced(
                store
                    .board_embed_fill_page(&s, &fence, &clock, MODEL, 10)
                    .await,
            )
        }
        Writer::BoardEmbedPublish => {
            let fence = ready_with_card(store, path).await;
            newer();
            fenced(
                store
                    .board_embed_publish(
                        &s,
                        &fence,
                        &clock,
                        MODEL,
                        vec![embedded("a", "work.card", 1, CARD, 0)],
                    )
                    .await,
            )
        }
        Writer::BoardEmbedPieceFailed => {
            let fence = ready_with_card(store, path).await;
            newer();
            fenced(
                store
                    .board_embed_piece_failed(
                        &s,
                        &fence,
                        &clock,
                        MODEL,
                        &failure("a", "work.card", 1, CARD, "bad", 3),
                    )
                    .await,
            )
        }
        Writer::BoardEmbedSetAside => {
            let fence = ready_with_card(store, path).await;
            let aside = BoardEmbedSetAside {
                held: vec![(node_id("a"), at(1))],
                retry_in_ms: 10,
                ..BoardEmbedSetAside::default()
            };
            newer();
            fenced(
                store
                    .board_embed_set_aside(&s, &fence, &clock, MODEL, &aside)
                    .await,
            )
        }
        Writer::BoardEmbedDefer => {
            let fence = ready_with_card(store, path).await;
            newer();
            fenced(
                store
                    .board_embed_defer(&s, &fence, &clock, MODEL, &node_id("a"), at(1), 10)
                    .await,
            )
        }
        Writer::BoardEmbedUnpark => {
            let fence = ready_with_card(store, path).await;
            let aside = BoardEmbedSetAside {
                parked: vec![(node_id("a"), at(1))],
                ..BoardEmbedSetAside::default()
            };
            done(
                store
                    .board_embed_set_aside(&s, &fence, &clock, MODEL, &aside)
                    .await
                    .expect("park"),
            );
            newer();
            fenced(store.board_embed_unpark(&s, &fence, &clock, MODEL).await)
        }
        Writer::BoardEmbedRetryFailedKeys => {
            let fence = ready_with_card(store, path).await;
            done(
                store
                    .board_embed_piece_failed(
                        &s,
                        &fence,
                        &clock,
                        MODEL,
                        &failure("a", "work.card", 1, CARD, "bad", 1),
                    )
                    .await
                    .expect("fail"),
            );
            newer();
            stored(
                store
                    .board_embed_retry_failed_keys(&s, &[(node_id("a"), at(1))])
                    .await,
            )
        }
        Writer::BoardEmbedRetryStale => {
            let fence = ready_with_card(store, path).await;
            done(
                store
                    .board_embed_piece_failed(
                        &s,
                        &fence,
                        &clock,
                        MODEL,
                        &failure("a", "work.card", 1, CARD, "bad", 1),
                    )
                    .await
                    .expect("fail"),
            );
            newer();
            fenced(
                store
                    .board_embed_retry_stale(&s, &fence, &clock, MODEL, 0)
                    .await,
            )
        }
        Writer::WorkNoticeInsert => {
            newer();
            stored(store.work_notice_insert(&notice(1)).await)
        }
        Writer::WorkNoticesMarkRead => {
            store.work_notice_insert(&notice(1)).await.expect("insert");
            newer();
            stored(
                store
                    .work_notices_mark_read(&[([1; 16], notice(2).uuid)])
                    .await,
            )
        }
        Writer::WorkNoticesDelete => {
            store.work_notice_insert(&notice(1)).await.expect("insert");
            newer();
            stored(store.work_notices_delete(&[[1; 16]]).await)
        }
        Writer::StampWorkReceipts => {
            let stamps = [WorkReceiptStamp {
                item: node_id("a"),
                recipient: "reader".to_owned(),
                stage: WorkReceiptStage::Delivered,
                at: "2026-11-12T10:00:00Z".to_owned(),
            }];
            newer();
            stored(store.stamp_work_receipts(&s, &stamps).await)
        }
        Writer::PublishWorkAddressedRoutes => {
            newer();
            stored(store.publish_work_addressed_routes(&s, 0, &[]).await)
        }
        Writer::PublishWorkReceiptRoutes => {
            newer();
            stored(store.publish_work_receipt_routes(&s, 0, &[]).await)
        }
        Writer::AdmitWorkEmbeddingJob => {
            newer();
            stored(
                store
                    .admit_work_embedding_job(&artifact(), &declaration())
                    .await,
            )
        }
        Writer::ClaimWorkEmbeddingJob => {
            let job = store
                .admit_work_embedding_job(&artifact(), &declaration())
                .await
                .expect("admit");
            newer();
            stored(
                store
                    .claim_work_embedding_job(&job.uuid, OWNER, lease(10, 20))
                    .await,
            )
        }
        Writer::RenewWorkEmbeddingJob => {
            let fence = claimed_job(store, path).await;
            newer();
            stored(store.renew_work_embedding_job(&fence, lease(11, 30)).await)
        }
        Writer::ReleaseWorkEmbeddingJob => {
            let fence = claimed_job(store, path).await;
            newer();
            stored(store.release_work_embedding_job(&fence, 11).await)
        }
        Writer::ValidateWorkEmbeddingJobFence => {
            let fence = claimed_job(store, path).await;
            newer();
            stored(store.validate_work_embedding_job_fence(&fence, 11).await)
        }
        Writer::CheckpointWorkEmbeddingResult => {
            let fence = claimed_job(store, path).await;
            newer();
            stored(
                store
                    .checkpoint_work_embedding_result(&fence, accepted_batch(&fence), 11)
                    .await,
            )
        }
        Writer::WorkEmbeddingResult => {
            let fence = claimed_job(store, path).await;
            newer();
            stored(store.work_embedding_result(&fence, ATTEMPT, 11).await)
        }
        Writer::AcceptedWorkEmbeddingResults => {
            let fence = claimed_job(store, path).await;
            newer();
            stored(store.accepted_work_embedding_results(&fence, 11).await)
        }
        Writer::WorkEmbeddingCoverage => {
            let fence = claimed_job(store, path).await;
            let key = WorkEmbeddingCoverageKey {
                node_id: node_id("a"),
                facet: EmbeddingFacet::Content,
                snapshot_start: at(1),
                content_fingerprint: hylla_model::content_fingerprint(
                    "work.card",
                    "a",
                    Some(CARD),
                    None,
                ),
            };
            newer();
            stored(store.work_embedding_coverage(&fence, &key, 11).await)
        }
        Writer::PublishWorkEmbeddingAcceptedAttempt => {
            let fence = claimed_job(store, path).await;
            store
                .checkpoint_work_embedding_result(&fence, accepted_batch(&fence), 11)
                .await
                .expect("checkpoint");
            newer();
            stored(
                store
                    .publish_work_embedding_accepted_attempt(
                        &fence,
                        ATTEMPT,
                        &artifact(),
                        &declaration(),
                        12,
                    )
                    .await,
            )
        }
        Writer::Apply => {
            newer();
            stored(store.apply(one_node("n")).await)
        }
        Writer::ApplyForward => {
            newer();
            stored(store.apply_forward(one_node("n")).await)
        }
        Writer::ApplyForwardAtEpoch => {
            let epoch = store
                .artifact_mutation_epoch(&artifact())
                .await
                .expect("epoch");
            newer();
            stored(store.apply_forward_at_epoch(one_node("n"), epoch).await)
        }
        Writer::ApplyCas => {
            newer();
            stored(store.apply_cas(one_node("n"), create_missing("n")).await)
        }
        Writer::ApplyCasForward => {
            newer();
            stored(
                store
                    .apply_cas_forward(one_node("n"), create_missing("n"))
                    .await,
            )
        }
        Writer::UpsertArtifact => {
            newer();
            stored(store.upsert_artifact(&artifact(), &meta()).await)
        }
        Writer::AdvanceArtifactLatestVersion => {
            store
                .upsert_artifact(&artifact(), &meta())
                .await
                .expect("artifact");
            newer();
            stored(
                store
                    .advance_artifact_latest_version(&artifact(), at(2))
                    .await,
            )
        }
        Writer::DeleteArtifact => {
            store
                .upsert_artifact(&artifact(), &meta())
                .await
                .expect("artifact");
            newer();
            stored(store.delete_artifact(&artifact()).await)
        }
        Writer::RecordDoiBinding => {
            newer();
            stored(
                store
                    .record_doi_binding("10.1000/x", &s, &node_id("a"))
                    .await,
            )
        }
        Writer::RecordExternalFacts => {
            let fact = ExternalFact {
                doi: "10.1000/x".to_owned(),
                fact_kind: "retracted".to_owned(),
                source: "crossref".to_owned(),
                payload_json: "{}".to_owned(),
                retrieved_at: 1,
            };
            newer();
            stored(store.record_external_facts(&[fact]).await)
        }
        Writer::RecordActivation => {
            newer();
            stored(store.record_activation(&[node_id("a")], at(1)).await)
        }
        Writer::RecordSnapshotVersion => {
            let mapping = SnapshotVersion {
                snapshot: at(1),
                version: None,
                label: None,
                git_hash: None,
            };
            newer();
            stored(store.record_snapshot_version(&artifact(), &mapping).await)
        }
    }
}

/// Runs every writer on each format it writes: with `control`, once on the
/// stamp this build wrote, where it must succeed; then once after a second
/// connection stamps the file `restamp`, where it must fail as `refused`
/// says, keep that stamp and leave every row as it was.
async fn every_writer_refuses_a_restamp(
    restamp: i64,
    control: bool,
    refused: fn(&SqliteError) -> bool,
) {
    let mut wrong = Vec::new();
    for (writer, formats) in CASES {
        for format in formats.iter().copied() {
            let case = format!("{writer:?} on {format:?}");

            if control {
                let dir = tempfile::tempdir().expect("dir");
                let (store, path) = board(&dir, format).await;
                let control = run(*writer, &store, &path, &|| {}).await;
                if !matches!(control, Outcome::Wrote) {
                    wrong.push(format!(
                        "{case}, control on a known stamp: {}",
                        control.describe()
                    ));
                }
            }

            let dir = tempfile::tempdir().expect("dir");
            let (store, path) = board(&dir, format).await;
            let before = RefCell::new(None);
            let newer = || {
                let conn = raw(&path);
                *before.borrow_mut() = Some(every_row(&conn));
                conn.pragma_update(None, "user_version", restamp)
                    .expect("restamp");
            };
            let outcome = run(*writer, &store, &path, &newer).await;
            let as_stamped = before.borrow_mut().take().expect("the call was made");
            if !matches!(&outcome, Outcome::Failed(error) if refused(error)) {
                wrong.push(format!("{case}, stamp {restamp}: {}", outcome.describe()));
            }
            if every_row(&raw(&path)) != as_stamped {
                wrong.push(format!("{case}, stamp {restamp}: a row changed"));
            }
            assert_eq!(stamp(&path), restamp, "{case}: the stamp is kept");
        }
    }
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[tokio::test]
async fn every_board_writer_refuses_a_file_stamped_newer_while_its_handle_stays_open() {
    every_writer_refuses_a_restamp(NEWER, true, |error| {
        matches!(error, SqliteError::SchemaTooNew { found: NEWER, supported }
            if *supported == WORK_FORMAT_LEAN)
    })
    .await;
}

#[tokio::test]
async fn every_board_writer_refuses_a_file_stamped_lean_while_its_handle_stays_open() {
    every_writer_refuses_a_restamp(WORK_FORMAT_LEAN, false, |error| {
        matches!(error, SqliteError::NotBuiltForLean { .. })
    })
    .await;
}
