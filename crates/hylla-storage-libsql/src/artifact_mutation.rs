//! Durable artifact-scoped mutation authorization and epoch accounting.
//!
//! Every ordinary artifact mutation calls [`reject_applied_checkpoint`] as
//! its first in-transaction operation and [`bump_mutation_epoch`] as its last
//! write before commit. Ingest candidate application uses the same epoch
//! reader for its exact planning-token comparison, but handles checkpoint
//! replay before that comparison by contract.

use hylla_model::{ArtifactRef, ChangeSetError, NodeError, Snapshot};
use libsql::Transaction;

use crate::{LibsqlError, LibsqlStorage};

impl LibsqlStorage {
    /// Reads the committed mutation epoch for `artifact`; absence is epoch 0.
    ///
    /// The clone-shared connection gate is acquired even though this is a read:
    /// otherwise a clone could observe another task's uncommitted epoch inside
    /// its open transaction.
    pub async fn artifact_mutation_epoch(
        &self,
        artifact: &ArtifactRef,
    ) -> Result<u64, LibsqlError> {
        validate_artifact(artifact)?;
        let _write_guard = self.lock_write().await;
        let mut rows = self
            .conn
            .query(
                "SELECT epoch FROM artifact_mutation_epochs
                 WHERE artifact_id = ?1 AND branch = ?2",
                (artifact.artifact_id.as_str(), artifact.branch.as_str()),
            )
            .await?;
        let epoch = match rows.next().await? {
            Some(row) => decode_epoch(row.get(0)?, artifact)?,
            None => 0,
        };
        if rows.next().await?.is_some() {
            return Err(LibsqlError::CorruptRow(format!(
                "multiple artifact mutation epochs for {artifact}"
            )));
        }
        Ok(epoch)
    }
}

/// Rejects an ordinary mutation while an `Applied` ingest checkpoint owns the
/// artifact. This must be the first operation after `BEGIN IMMEDIATE`.
pub(crate) async fn reject_applied_checkpoint(
    tx: &Transaction,
    artifact: &ArtifactRef,
    operation: &'static str,
) -> Result<(), LibsqlError> {
    // A legacy permissive mapping write can leave a noncommitted snapshot in
    // durable state. Reject it before the aggregate below can misclassify the
    // row as ordinary unpublished-head drift. Nonnegative raw band-0 values
    // remain compatible mappings by contract.
    let mut invalid_mapping_rows = tx
        .query(
            "SELECT snapshot FROM snapshot_versions
             WHERE artifact_id = ?1 AND branch = ?2
               AND (snapshot < 0 OR (snapshot >= ?3 AND snapshot % ?3 != 0))
             LIMIT 1",
            (
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                Snapshot::SCALE,
            ),
        )
        .await?;
    if let Some(row) = invalid_mapping_rows.next().await? {
        let snapshot: i64 = row.get(0)?;
        return Err(LibsqlError::SnapshotVersionNotCommitted {
            artifact: artifact.clone(),
            snapshot,
        });
    }

    let mut rows = tx
        .query(
            "SELECT candidate_snapshot FROM ingest_checkpoints
             WHERE artifact_id = ?1 AND branch = ?2 AND state = 'applied'",
            (artifact.artifact_id.as_str(), artifact.branch.as_str()),
        )
        .await?;
    if let Some(row) = rows.next().await? {
        let active_candidate: i64 = row.get(0)?;
        return Err(LibsqlError::ArtifactMutationBlockedByIngest {
            artifact: artifact.clone(),
            active_candidate,
            operation: operation.to_owned(),
        });
    }
    Ok(())
}

/// Reads an artifact epoch inside a caller-owned transaction; absence is 0.
pub(crate) async fn mutation_epoch_in_transaction(
    tx: &Transaction,
    artifact: &ArtifactRef,
) -> Result<u64, LibsqlError> {
    let mut rows = tx
        .query(
            "SELECT epoch FROM artifact_mutation_epochs
             WHERE artifact_id = ?1 AND branch = ?2",
            (artifact.artifact_id.as_str(), artifact.branch.as_str()),
        )
        .await?;
    let epoch = match rows.next().await? {
        Some(row) => decode_epoch(row.get(0)?, artifact)?,
        None => 0,
    };
    if rows.next().await?.is_some() {
        return Err(LibsqlError::CorruptRow(format!(
            "multiple artifact mutation epochs for {artifact}"
        )));
    }
    Ok(epoch)
}

/// Requires the candidate's planning epoch to equal durable state exactly.
pub(crate) async fn require_mutation_epoch(
    tx: &Transaction,
    artifact: &ArtifactRef,
    expected: u64,
) -> Result<(), LibsqlError> {
    let actual = mutation_epoch_in_transaction(tx, artifact).await?;
    if actual != expected {
        return Err(LibsqlError::IngestMutationEpochDrift {
            artifact: artifact.clone(),
            expected,
            actual,
        });
    }
    Ok(())
}

/// Advances the durable epoch exactly once inside the caller's transaction.
///
/// libSQL INTEGER is a signed 64-bit domain. The nonnegative schema constraint
/// therefore makes `i64::MAX` the durable counter ceiling; reaching it fails
/// before arithmetic or a statement, with no mutation.
pub(crate) async fn bump_mutation_epoch(
    tx: &Transaction,
    artifact: &ArtifactRef,
) -> Result<u64, LibsqlError> {
    let current = mutation_epoch_in_transaction(tx, artifact).await?;
    let next = current
        .checked_add(1)
        .filter(|next| *next <= i64::MAX as u64)
        .ok_or_else(|| LibsqlError::ArtifactMutationEpochOverflow {
            artifact: artifact.clone(),
            current,
        })?;
    let affected = tx
        .execute(
            "INSERT INTO artifact_mutation_epochs (artifact_id, branch, epoch)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(artifact_id, branch) DO UPDATE SET epoch = excluded.epoch",
            (
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                next as i64,
            ),
        )
        .await?;
    if affected != 1 {
        return Err(LibsqlError::CorruptRow(format!(
            "artifact mutation epoch bump for {artifact} affected {affected} rows"
        )));
    }
    Ok(next)
}

/// Rejects committed graph/vector/mapping state above the published artifact
/// head, or any committed state when the head is absent.
pub(crate) async fn reject_unpublished_committed_state(
    tx: &Transaction,
    artifact: &ArtifactRef,
    expected_head: Option<i64>,
) -> Result<(), LibsqlError> {
    // A legacy permissive mapping write can leave a noncommitted snapshot in
    // durable state. Reject it before the aggregate below can misclassify the
    // row as ordinary unpublished-head drift. Nonnegative raw band-0 values
    // remain compatible mappings by contract.
    let mut invalid_mapping_rows = tx
        .query(
            "SELECT snapshot FROM snapshot_versions
             WHERE artifact_id = ?1 AND branch = ?2
               AND (snapshot < 0 OR (snapshot >= ?3 AND snapshot % ?3 != 0))
             LIMIT 1",
            (
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                Snapshot::SCALE,
            ),
        )
        .await?;
    if let Some(row) = invalid_mapping_rows.next().await? {
        let snapshot: i64 = row.get(0)?;
        return Err(LibsqlError::SnapshotVersionNotCommitted {
            artifact: artifact.clone(),
            snapshot,
        });
    }

    let mut rows = tx
        .query(
            "SELECT MAX(snapshot) FROM (
                 SELECT MAX(version_start) AS snapshot FROM nodes
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND (version_start < ?3 OR version_start % ?3 = 0)
                 UNION ALL
                 SELECT MAX(version_end) FROM nodes
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND version_end IS NOT NULL
                    AND (version_end < ?3 OR version_end % ?3 = 0)
                 UNION ALL
                 SELECT MAX(version_start) FROM edges
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND (version_start < ?3 OR version_start % ?3 = 0)
                 UNION ALL
                 SELECT MAX(version_end) FROM edges
                  WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                    AND version_end IS NOT NULL
                    AND (version_end < ?3 OR version_end % ?3 = 0)
                 UNION ALL
                 SELECT MAX(snapshot) FROM snapshot_versions
                  WHERE artifact_id = ?1 AND branch = ?2
                    AND (snapshot < ?3 OR snapshot % ?3 = 0)
             )",
            (
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                Snapshot::SCALE,
            ),
        )
        .await?;
    let mut actual_max: Option<i64> = rows
        .next()
        .await?
        .ok_or_else(|| {
            LibsqlError::CorruptRow(format!(
                "unpublished-state aggregate yielded no row for {artifact}"
            ))
        })?
        .get(0)?;

    if vector_table_present(tx).await? {
        let mut vector_rows = tx
            .query(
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
                (
                    artifact.artifact_id.as_str(),
                    artifact.branch.as_str(),
                    Snapshot::SCALE,
                ),
            )
            .await?;
        let vector_max: Option<i64> = vector_rows
            .next()
            .await?
            .ok_or_else(|| {
                LibsqlError::CorruptRow(format!(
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
        return Err(LibsqlError::IngestUnpublishedStateDrift {
            artifact: artifact.clone(),
            expected_head,
            actual_max,
        });
    }
    Ok(())
}

async fn vector_table_present(tx: &Transaction) -> Result<bool, LibsqlError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM sqlite_master
             WHERE type = 'table' AND name = 'node_embeddings' LIMIT 1",
            (),
        )
        .await?;
    Ok(rows.next().await?.is_some())
}

fn decode_epoch(raw: i64, artifact: &ArtifactRef) -> Result<u64, LibsqlError> {
    u64::try_from(raw).map_err(|_| {
        LibsqlError::CorruptRow(format!(
            "negative artifact mutation epoch {raw} for {artifact}"
        ))
    })
}

fn validate_artifact(artifact: &ArtifactRef) -> Result<(), LibsqlError> {
    artifact.validate().map_err(|error| {
        LibsqlError::Validation(ChangeSetError::Node(NodeError::InvalidScope(error)))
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
        IngestCandidateApply {
            artifact: artifact.clone(),
            expected_base,
            expected_mutation_epoch,
            candidate,
            publication_mapping: None,
            request_digest: digest(token),
            write_digest: digest(char::from_u32(token as u32 + 1).expect("next token")),
            changes: hylla_test_support::fixtures::make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![node(artifact, segment, candidate)],
            ),
            embeddings: Vec::new(),
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1, 2, 3],
        }
    }

    async fn independent_handles() -> (tempfile::TempDir, LibsqlStorage, LibsqlStorage) {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("artifact-mutation.db");
        let first = LibsqlStorage::open_local(&path).await.expect("first");
        let second = LibsqlStorage::open_local(&path).await.expect("second");
        first.ensure_schema().await.expect("schema");
        (dir, first, second)
    }

    async fn scoped_node_count(storage: &LibsqlStorage, artifact: &ArtifactRef) -> i64 {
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
            Err(LibsqlError::ArtifactNotFound(_))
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
        let storage = LibsqlStorage::open_in_memory().await.expect("store");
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
                     content, version_start, embedding_rejected)
                 VALUES ('artifact', ?1, ?2, ?3, ?4, ?5, ?6, ?7, 0)",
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

        let error = Storage::apply_ingest_candidate(
            &first,
            candidate(&headed, Some(c1), 1, c3, "candidate", 'e'),
        )
        .await
        .expect_err("committed state above head rejects");
        assert!(matches!(
            error,
            StorageError::IngestUnpublishedStateDrift {
                ref artifact,
                expected_head: Some(head),
                actual_max,
            } if artifact == &headed && head == c1.value() && actual_max == c2.value()
        ));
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
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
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
            Err(LibsqlError::ArtifactNotFound(_))
        ));
        assert!(storage.ingest_checkpoint(&target).await.unwrap().is_none());
    }
}
