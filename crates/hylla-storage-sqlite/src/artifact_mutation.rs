//! Durable artifact-scoped mutation authorization and epoch accounting.
//!
//! Every ordinary artifact mutation calls [`reject_applied_checkpoint`] as
//! its first in-transaction operation and [`bump_mutation_epoch`] as its last
//! write before commit. Ingest candidate application uses the same epoch
//! reader for its exact planning-token comparison, but handles checkpoint
//! replay before that comparison by contract.

use hylla_model::{ArtifactRef, ChangeSetError, NodeError, Snapshot};
use rusqlite::Connection;

use crate::{SqliteError, SqliteStorage};

impl SqliteStorage {
    /// Reads the committed mutation epoch for `artifact`; absence is epoch 0.
    pub async fn artifact_mutation_epoch(
        &self,
        artifact: &ArtifactRef,
    ) -> Result<u64, SqliteError> {
        validate_artifact(artifact)?;
        let artifact = artifact.clone();
        self.conn
            .with_read(move |conn| mutation_epoch_in_transaction(conn, &artifact))
            .await
    }
}

/// Rejects an ordinary mutation while an `Applied` ingest checkpoint owns the
/// artifact. This must be the first operation after `BEGIN IMMEDIATE`.
pub(crate) fn reject_applied_checkpoint(
    tx: &Connection,
    artifact: &ArtifactRef,
    operation: &'static str,
) -> Result<(), SqliteError> {
    // A legacy permissive mapping write can leave a noncommitted snapshot in
    // durable state. Reject it before the aggregate below can misclassify the
    // row as ordinary unpublished-head drift. Nonnegative raw band-0 values
    // remain compatible mappings by contract.
    reject_noncommitted_mapping(tx, artifact)?;

    let mut stmt = tx.prepare(
        "SELECT candidate_snapshot FROM ingest_checkpoints
             WHERE artifact_id = ?1 AND branch = ?2 AND state = 'applied'",
    )?;
    let mut rows = stmt.query((artifact.artifact_id.as_str(), artifact.branch.as_str()))?;
    if let Some(row) = rows.next()? {
        let active_candidate: i64 = row.get(0)?;
        return Err(SqliteError::ArtifactMutationBlockedByIngest {
            artifact: artifact.clone(),
            active_candidate,
            operation: operation.to_owned(),
        });
    }
    Ok(())
}

/// Refuses an artifact whose snapshot mapping holds a snapshot no commit made.
fn reject_noncommitted_mapping(tx: &Connection, artifact: &ArtifactRef) -> Result<(), SqliteError> {
    let mut stmt = tx.prepare(
        "SELECT snapshot FROM snapshot_versions
             WHERE artifact_id = ?1 AND branch = ?2
               AND (snapshot < 0 OR (snapshot >= ?3 AND snapshot % ?3 != 0))
             LIMIT 1",
    )?;
    let mut rows = stmt.query((
        artifact.artifact_id.as_str(),
        artifact.branch.as_str(),
        Snapshot::SCALE,
    ))?;
    if let Some(row) = rows.next()? {
        let snapshot: i64 = row.get(0)?;
        return Err(SqliteError::SnapshotVersionNotCommitted {
            artifact: artifact.clone(),
            snapshot,
        });
    }
    Ok(())
}

/// Reads an artifact epoch on the caller's connection, inside its transaction
/// when it has one; absence is 0.
pub(crate) fn mutation_epoch_in_transaction(
    tx: &Connection,
    artifact: &ArtifactRef,
) -> Result<u64, SqliteError> {
    let mut stmt = tx.prepare(
        "SELECT epoch FROM artifact_mutation_epochs
             WHERE artifact_id = ?1 AND branch = ?2",
    )?;
    let mut rows = stmt.query((artifact.artifact_id.as_str(), artifact.branch.as_str()))?;
    let epoch = match rows.next()? {
        Some(row) => decode_epoch(row.get(0)?, artifact)?,
        None => 0,
    };
    if rows.next()?.is_some() {
        return Err(SqliteError::CorruptRow(format!(
            "multiple artifact mutation epochs for {artifact}"
        )));
    }
    Ok(epoch)
}

/// Requires the candidate's planning epoch to equal durable state exactly.
pub(crate) fn require_mutation_epoch(
    tx: &Connection,
    artifact: &ArtifactRef,
    expected: u64,
) -> Result<(), SqliteError> {
    let actual = mutation_epoch_in_transaction(tx, artifact)?;
    if actual != expected {
        return Err(SqliteError::IngestMutationEpochDrift {
            artifact: artifact.clone(),
            expected,
            actual,
        });
    }
    Ok(())
}

/// Advances the durable epoch exactly once inside the caller's transaction.
///
/// SQLite INTEGER is a signed 64-bit domain. The nonnegative schema constraint
/// therefore makes `i64::MAX` the durable counter ceiling; reaching it fails
/// before arithmetic or a statement, with no mutation.
pub(crate) fn bump_mutation_epoch(
    tx: &Connection,
    artifact: &ArtifactRef,
) -> Result<u64, SqliteError> {
    let current = mutation_epoch_in_transaction(tx, artifact)?;
    let next = current
        .checked_add(1)
        .filter(|next| *next <= i64::MAX as u64)
        .ok_or_else(|| SqliteError::ArtifactMutationEpochOverflow {
            artifact: artifact.clone(),
            current,
        })?;
    let affected = crate::conn::returned_rows(
        tx,
        "INSERT INTO artifact_mutation_epochs (artifact_id, branch, epoch)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(artifact_id, branch) DO UPDATE SET epoch = excluded.epoch
             RETURNING epoch",
        (
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            next as i64,
        ),
    )?;
    if affected != 1 {
        return Err(SqliteError::CorruptRow(format!(
            "artifact mutation epoch bump for {artifact} affected {affected} rows"
        )));
    }
    Ok(next)
}

/// Rejects committed graph/vector/mapping state above the published artifact
/// head, or any committed state when the head is absent.
pub(crate) fn reject_unpublished_committed_state(
    tx: &Connection,
    artifact: &ArtifactRef,
    expected_head: Option<i64>,
) -> Result<(), SqliteError> {
    // A legacy permissive mapping write can leave a noncommitted snapshot in
    // durable state. Reject it before the aggregate below can misclassify the
    // row as ordinary unpublished-head drift. Nonnegative raw band-0 values
    // remain compatible mappings by contract.
    reject_noncommitted_mapping(tx, artifact)?;

    let mut stmt = tx.prepare(
        "SELECT MAX(snapshot) FROM (
                 SELECT MAX(edit_start) AS snapshot FROM nodes
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND (edit_start < ?3 OR edit_start % ?3 = 0)
                 UNION ALL
                 SELECT MAX(edit_end) FROM nodes
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND edit_end IS NOT NULL
                    AND (edit_end < ?3 OR edit_end % ?3 = 0)
                 UNION ALL
                 SELECT MAX(edit_start) FROM edges
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND (edit_start < ?3 OR edit_start % ?3 = 0)
                 UNION ALL
                 SELECT MAX(edit_end) FROM edges
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND edit_end IS NOT NULL
                    AND (edit_end < ?3 OR edit_end % ?3 = 0)
                 UNION ALL
                 SELECT MAX(snapshot) FROM snapshot_versions
                  WHERE artifact_id = ?1 AND branch = ?2
                    AND (snapshot < ?3 OR snapshot % ?3 = 0)
             )",
    )?;
    let mut rows = stmt.query((
        artifact.artifact_id.as_str(),
        artifact.branch.as_str(),
        Snapshot::SCALE,
    ))?;
    let mut actual_max: Option<i64> = rows
        .next()?
        .ok_or_else(|| {
            SqliteError::CorruptRow(format!(
                "unpublished-state aggregate yielded no row for {artifact}"
            ))
        })?
        .get(0)?;

    if vector_table_present(tx)? {
        let mut vector_stmt = tx.prepare(
            "SELECT MAX(snapshot) FROM (
                     SELECT MAX(version_start) AS snapshot FROM node_embeddings
                      WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                        AND (version_start < ?3 OR version_start % ?3 = 0)
                     UNION ALL
                     SELECT MAX(version_end) FROM node_embeddings
                      WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                        AND version_end IS NOT NULL
                        AND (version_end < ?3 OR version_end % ?3 = 0)
                 )",
        )?;
        let mut vector_rows = vector_stmt.query((
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            Snapshot::SCALE,
        ))?;
        let vector_max: Option<i64> = vector_rows
            .next()?
            .ok_or_else(|| {
                SqliteError::CorruptRow(format!(
                    "vector unpublished-state aggregate yielded no row for {artifact}"
                ))
            })?
            .get(0)?;
        actual_max = match (actual_max, vector_max) {
            (Some(left), Some(right)) => Some(left.max(right)),
            (left, right) => left.or(right),
        };
    }

    if let Some(actual_max) = actual_max
        && expected_head.is_none_or(|head| actual_max > head)
    {
        return Err(SqliteError::IngestUnpublishedStateDrift {
            artifact: artifact.clone(),
            expected_head,
            actual_max,
        });
    }
    Ok(())
}

fn vector_table_present(tx: &Connection) -> Result<bool, SqliteError> {
    let mut stmt = tx.prepare(
        "SELECT 1 FROM sqlite_master
             WHERE type = 'table' AND name = 'node_embeddings' LIMIT 1",
    )?;
    let mut rows = stmt.query(())?;
    Ok(rows.next()?.is_some())
}

fn decode_epoch(raw: i64, artifact: &ArtifactRef) -> Result<u64, SqliteError> {
    u64::try_from(raw).map_err(|_| {
        SqliteError::CorruptRow(format!(
            "negative artifact mutation epoch {raw} for {artifact}"
        ))
    })
}

fn validate_artifact(artifact: &ArtifactRef) -> Result<(), SqliteError> {
    artifact.validate().map_err(|error| {
        SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(error)))
    })
}

#[cfg(test)]
mod tests {
    use hylla_model::{Node, Scope};
    use hylla_storage::{
        ArtifactMeta, INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest,
        IngestFinalize, Storage, StorageError,
    };
    use tempfile::tempdir;

    use super::*;

    fn artifact(name: &str) -> ArtifactRef {
        ArtifactRef::new(format!("github.com/hylla-io/{name}"), "main").expect("artifact")
    }

    fn digest(token: char) -> IngestDigest {
        IngestDigest::new(token.to_string().repeat(64)).expect("digest")
    }

    fn node(artifact: &ArtifactRef, segment: &str, snapshot: Snapshot) -> Node {
        let mut node = hylla_test_support::fixtures::make_node(artifact, segment, snapshot.value());
        node.core.content = Some(format!("content for {segment}"));
        node
    }

    fn candidate(
        artifact: &ArtifactRef,
        expected_base: Option<Snapshot>,
        expected_mutation_epoch: u64,
        candidate: Snapshot,
        segment: &str,
        token: char,
    ) -> IngestCandidateApply {
        let position_request = hylla_storage::IngestPositionRequest {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            release: None,
            git: hylla_storage::IngestGit::Gitless,
        };
        // Every artifact these tests ingest holds no full ingest yet, so its first
        // candidate takes the first count the producer state resolves.
        let position = hylla_storage::IngestProducerState::FreshScope
            .resolve(&position_request)
            .expect("first ingest position")
            .position;
        let mut written = node(artifact, segment, candidate);
        written.axes = hylla_model::AxisWindows::open(position).expect("newborn axes");
        let mut changes = hylla_test_support::fixtures::make_changeset(
            Scope::Artifact(artifact.clone()),
            vec![written],
        );
        changes.position = position;
        IngestCandidateApply {
            position_request,
            artifact: artifact.clone(),
            expected_base,
            expected_mutation_epoch,
            candidate,
            publication_mapping: None,
            request_digest: digest(token),
            write_digest: digest(char::from_u32(token as u32 + 1).expect("next token")),
            changes,
            retained_summary_invalidations: Vec::new(),
            embeddings: Vec::new(),
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1, 2, 3],
        }
    }

    /// Publishes the artifact's first full ingest, so its head has the provenance
    /// a later candidate is resolved from.
    async fn publish_first_ingest(storage: &SqliteStorage, artifact: &ArtifactRef) {
        let request = candidate(artifact, None, 0, Snapshot::new(0), "unused", '8');
        let provenance = hylla_storage::IngestProducerState::FreshScope
            .resolve(&request.position_request)
            .expect("first ingest provenance");
        let artifact = artifact.clone();
        storage
            .conn
            .with_conn(move |conn| {
                crate::temporal::publish_provenance(conn, &artifact, &provenance)
            })
            .await
            .expect("publish the first ingest");
    }

    /// `request` at the next position the artifact's producer state resolves.
    async fn resolved(
        storage: &SqliteStorage,
        mut request: IngestCandidateApply,
    ) -> IngestCandidateApply {
        let position = storage
            .ingest_producer_state(&request.artifact)
            .await
            .expect("producer state")
            .resolve(&request.position_request)
            .expect("next ingest position")
            .position;
        request.changes.position = position;
        for node in &mut request.changes.nodes {
            node.axes = hylla_model::AxisWindows::open(position).expect("newborn axes");
        }
        request
    }

    async fn independent_handles() -> (tempfile::TempDir, SqliteStorage, SqliteStorage) {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("artifact-mutation.db");
        let first = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("first");
        let second = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("second");
        first.ensure_schema().await.expect("schema");
        (dir, first, second)
    }

    async fn scoped_node_count(storage: &SqliteStorage, artifact: &ArtifactRef) -> i64 {
        let mut rows = storage
            .conn
            .query(
                "SELECT COUNT(*) FROM nodes
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2",
                (artifact.artifact_id.as_str(), artifact.branch.as_str()),
            )
            .await
            .expect("count query");
        rows.next()
            .await
            .expect("count row")
            .expect("count exists")
            .get(0)
            .expect("count")
    }

    #[tokio::test]
    async fn applied_blocks_independent_handle_isolates_artifacts_and_finalized_allows() {
        let (_dir, first, second) = independent_handles().await;
        let protected = artifact("protected");
        let unrelated = artifact("unrelated");
        let c1 = Snapshot::committed(1).expect("c1");
        let request = candidate(&protected, None, 0, c1, "protected-node", 'a');

        first
            .apply_ingest_candidate(request.clone())
            .await
            .expect("apply candidate");
        let checkpoint_before = first
            .ingest_checkpoint(&protected)
            .await
            .expect("checkpoint")
            .expect("applied checkpoint");
        assert_eq!(first.artifact_mutation_epoch(&protected).await.unwrap(), 1);
        assert_eq!(scoped_node_count(&first, &protected).await, 1);

        let rejected = Storage::upsert_artifact(
            &second,
            &protected,
            &ArtifactMeta {
                display_name: "must not land".to_owned(),
                latest_version: c1,
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect_err("applied checkpoint blocks ordinary mutation");
        assert!(matches!(
            rejected,
            StorageError::ArtifactMutationBlockedByIngest {
                ref artifact,
                active_candidate,
                ref operation,
            } if artifact == &protected
                && active_candidate == c1.value()
                && operation == "upsert_artifact"
        ));
        assert!(matches!(
            second.get_artifact(&protected).await,
            Err(SqliteError::ArtifactNotFound(_))
        ));
        assert_eq!(second.artifact_mutation_epoch(&protected).await.unwrap(), 1);
        assert_eq!(
            second
                .ingest_checkpoint(&protected)
                .await
                .expect("checkpoint")
                .expect("retained checkpoint"),
            checkpoint_before
        );
        assert_eq!(scoped_node_count(&second, &protected).await, 1);

        second
            .upsert_artifact(
                &unrelated,
                &ArtifactMeta {
                    display_name: "unrelated".to_owned(),
                    latest_version: c1,
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("other artifact remains writable");
        assert_eq!(second.artifact_mutation_epoch(&unrelated).await.unwrap(), 1);
        assert_eq!(second.artifact_mutation_epoch(&protected).await.unwrap(), 1);

        let finalized = first
            .finalize_ingest_candidate(IngestFinalize {
                artifact: protected.clone(),
                candidate: c1,
                publication_mapping: None,
                request_digest: request.request_digest,
                payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
                result_receipt: vec![9, 8, 7],
                split_label: None,
                structural_only: false,
            })
            .await
            .expect("finalize");
        assert!(finalized.newly_finalized);
        assert_eq!(first.artifact_mutation_epoch(&protected).await.unwrap(), 2);

        second
            .upsert_artifact(
                &protected,
                &ArtifactMeta {
                    display_name: "allowed after finalize".to_owned(),
                    latest_version: c1,
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("finalized checkpoint permits ordinary mutation");
        assert_eq!(second.artifact_mutation_epoch(&protected).await.unwrap(), 3);
        let retained = second
            .ingest_checkpoint(&protected)
            .await
            .expect("checkpoint")
            .expect("finalized checkpoint");
        assert_eq!(
            retained.state,
            hylla_storage::IngestCheckpointState::Finalized
        );
        assert_eq!(retained.result_receipt, Some(vec![9, 8, 7]));
    }

    #[tokio::test]
    async fn same_base_epoch_drift_rejects_candidate_with_zero_effect() {
        let (_dir, first, second) = independent_handles().await;
        let target = artifact("epoch-drift");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");

        first
            .upsert_artifact(
                &target,
                &ArtifactMeta {
                    display_name: "epoch drift".to_owned(),
                    latest_version: c1,
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("seed published head");
        assert_eq!(first.artifact_mutation_epoch(&target).await.unwrap(), 1);

        // The planning token is pinned at epoch 1. A same-snapshot structural
        // rewrite is invisible to both the published head and a high-water
        // predicate, so only the durable epoch can detect it.
        second
            .apply(hylla_test_support::fixtures::make_changeset(
                Scope::Artifact(target.clone()),
                vec![node(&target, "same-base-writer", c1)],
            ))
            .await
            .expect("same-base structural write");
        assert_eq!(first.artifact_mutation_epoch(&target).await.unwrap(), 2);

        let error = Storage::apply_ingest_candidate(
            &first,
            candidate(&target, Some(c1), 1, c2, "candidate", 'c'),
        )
        .await
        .expect_err("stale planning epoch rejects");
        assert!(matches!(
            error,
            StorageError::IngestMutationEpochDrift {
                ref artifact,
                expected: 1,
                actual: 2,
            } if artifact == &target
        ));
        assert_eq!(first.artifact_mutation_epoch(&target).await.unwrap(), 2);
        assert_eq!(scoped_node_count(&first, &target).await, 1);
        assert!(
            first
                .ingest_checkpoint(&target)
                .await
                .expect("checkpoint read")
                .is_none()
        );
        assert_eq!(
            first
                .get_artifact(&target)
                .await
                .expect("published head remains")
                .latest_version,
            c1
        );
    }

    #[tokio::test]
    async fn clean_reconcile_and_abandon_do_not_advance_the_epoch() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("store");
        storage.ensure_schema().await.expect("schema");
        let target = artifact("clean-recovery");

        let reconcile = storage
            .reconcile_working_band(&target, 0)
            .await
            .expect("clean reconcile");
        assert!(reconcile.is_clean());
        assert_eq!(storage.artifact_mutation_epoch(&target).await.unwrap(), 0);

        let abandon = storage
            .abandon_working_band(&target)
            .await
            .expect("clean abandon");
        assert!(abandon.is_clean());
        assert_eq!(storage.artifact_mutation_epoch(&target).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn unpublished_committed_high_water_rejects_above_and_without_head() {
        let (_dir, first, second) = independent_handles().await;
        let headed = artifact("unpublished-above");
        let headless = artifact("unpublished-headless");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");

        first
            .upsert_artifact(
                &headed,
                &ArtifactMeta {
                    display_name: "headed".to_owned(),
                    latest_version: c1,
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("seed published head");
        assert_eq!(first.artifact_mutation_epoch(&headed).await.unwrap(), 1);
        let unpublished = node(&headed, "unpublished", c2);
        second
            .conn
            .execute(
                "INSERT INTO nodes
                    (scope_kind, artifact_id, branch, node_id, kind, name,
                     content, version_start, git_start, snapshot_start, edit_start,
                     embedding_rejected, temporal_domain)
                 VALUES ('artifact', ?1, ?2, ?3, ?4, ?5, ?6, 0, 0, 1, ?7, 0, 'corpus')",
                (
                    headed.artifact_id.as_str(),
                    headed.branch.as_str(),
                    unpublished.core.id.as_str(),
                    unpublished.core.kind.as_str(),
                    unpublished.core.name.as_str(),
                    unpublished.core.content.as_deref(),
                    c2.value(),
                ),
            )
            .await
            .expect("simulate unpublished committed graph state");

        publish_first_ingest(&first, &headed).await;
        let request = resolved(
            &first,
            candidate(&headed, Some(c1), 1, c3, "candidate", 'e'),
        )
        .await;
        let error = Storage::apply_ingest_candidate(&first, request)
            .await
            .expect_err("committed state above head rejects");
        assert!(
            matches!(
                error,
                StorageError::IngestUnpublishedStateDrift {
                    ref artifact,
                    expected_head: Some(head),
                    actual_max,
                } if artifact == &headed && head == c1.value() && actual_max == c2.value()
            ),
            "{error:?}"
        );
        assert_eq!(first.artifact_mutation_epoch(&headed).await.unwrap(), 1);
        assert_eq!(scoped_node_count(&first, &headed).await, 1);
        assert!(first.ingest_checkpoint(&headed).await.unwrap().is_none());

        second
            .conn
            .execute(
                "INSERT INTO snapshot_versions
                    (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                 VALUES (?1, ?2, ?3, NULL, NULL, NULL, NULL)",
                (
                    headless.artifact_id.as_str(),
                    headless.branch.as_str(),
                    c1.value(),
                ),
            )
            .await
            .expect("simulate committed mapping without published head");
        let error = Storage::apply_ingest_candidate(
            &first,
            candidate(&headless, None, 0, c2, "candidate", '1'),
        )
        .await
        .expect_err("committed state without head rejects");
        assert!(matches!(
            error,
            StorageError::IngestUnpublishedStateDrift {
                ref artifact,
                expected_head: None,
                actual_max,
            } if artifact == &headless && actual_max == c1.value()
        ));
        assert_eq!(first.artifact_mutation_epoch(&headless).await.unwrap(), 0);
        assert_eq!(scoped_node_count(&first, &headless).await, 0);
        assert!(first.ingest_checkpoint(&headless).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn exhausted_epoch_is_typed_and_rolls_back_the_ordinary_mutation() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let target = artifact("epoch-overflow");
        let c1 = Snapshot::committed(1).expect("c1");
        storage
            .conn
            .execute(
                "INSERT INTO artifact_mutation_epochs (artifact_id, branch, epoch)
                 VALUES (?1, ?2, ?3)",
                (
                    target.artifact_id.as_str(),
                    target.branch.as_str(),
                    i64::MAX,
                ),
            )
            .await
            .expect("seed exhausted epoch");

        let error = Storage::upsert_artifact(
            &storage,
            &target,
            &ArtifactMeta {
                display_name: "must roll back".to_owned(),
                latest_version: c1,
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect_err("epoch overflow rejects");
        assert!(matches!(
            error,
            StorageError::ArtifactMutationEpochOverflow {
                ref artifact,
                current,
            } if artifact == &target && current == i64::MAX as u64
        ));
        assert_eq!(
            storage.artifact_mutation_epoch(&target).await.unwrap(),
            i64::MAX as u64
        );
        assert!(matches!(
            storage.get_artifact(&target).await,
            Err(SqliteError::ArtifactNotFound(_))
        ));
        assert!(storage.ingest_checkpoint(&target).await.unwrap().is_none());
    }
}
