//! Durable two-transaction ingest checkpoint and atomic publication.
//!
//! Candidate application retains structural/vector results in `Applied`.
//! Finalization publishes the optional snapshot↔version mapping, exact receipt,
//! one mutation-epoch advance, and strict artifact HEAD in one transaction.

use std::str::FromStr;

use hylla_model::{ApplyReport, ArtifactRef, ReleaseStamp, Scope, Snapshot, VersionScheme};
use hylla_storage::{
    EmbeddingApplyReport, INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply,
    IngestCandidateOutcome, IngestCheckpoint, IngestCheckpointState, IngestDigest, IngestFinalize,
    IngestFinalizeOutcome, SnapshotVersion,
};
use rusqlite::types::Value;
use rusqlite::{Connection, Row, TransactionBehavior};

use crate::apply::{prevalidate_apply_batch_at, write_prevalidated_batch};
use crate::conn::returned_rows;
use crate::{
    SqliteError, SqliteStorage,
    artifact_mutation::{
        bump_mutation_epoch, reject_unpublished_committed_state, require_mutation_epoch,
    },
    mapping::{
        duplicate_git_hash_snapshot, record_snapshot_version_in_transaction,
        require_snapshot_version_in_transaction,
    },
};

const SELECT_CHECKPOINT: &str = "
    SELECT
        candidate_snapshot,
        base_snapshot,
        publication_mapping_present,
        publication_mapping_snapshot,
        publication_mapping_version,
        publication_mapping_scheme,
        publication_mapping_label,
        publication_mapping_git_hash,
        request_digest,
        write_digest,
        state,
        payload_version,
        receipt_seed,
        nodes_written,
        edges_written,
        windows_closed,
        files_evicted,
        embeddings_written,
        embeddings_rejected_over_cap,
        result_receipt,
        ingest_provenance
    FROM ingest_checkpoints
    WHERE artifact_id = ?1 AND branch = ?2
";

use hylla_storage::{
    IngestCheckpointPayload as CheckpointPayload, IngestDateIdentity as DateIdentity,
    IngestDateOutcome as DateOutcome, IngestDateOwnership as DateOwnership,
    IngestOwnedDate as OwnedDate,
};

fn date_table(namespace: hylla_storage::IngestDateNamespace) -> (&'static str, &'static str) {
    match namespace {
        hylla_storage::IngestDateNamespace::Edit => ("snapshots", "snapshot"),
        hylla_storage::IngestDateNamespace::Ingest => ("ingest_dates", "ingest_count"),
    }
}

fn date_identity(
    tx: &Connection,
    artifact: &ArtifactRef,
    namespace: hylla_storage::IngestDateNamespace,
    snapshot: i64,
) -> Result<Option<DateIdentity>, SqliteError> {
    use rusqlite::OptionalExtension;
    let (table, key) = date_table(namespace);
    Ok(tx
        .query_row(
            &format!(
                "SELECT uuid,created_at,backfilled FROM {table} WHERE scope_kind='artifact' \
         AND artifact_id=?1 AND branch=?2 AND {key}=?3"
            ),
            (
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                snapshot,
            ),
            |row| {
                Ok(DateIdentity {
                    uuid: row.get(0)?,
                    created_at: row.get(1)?,
                    backfilled: row.get(2)?,
                })
            },
        )
        .optional()?)
}

fn capture_date_ownership(
    tx: &Connection,
    request: &IngestCandidateApply,
    provenance: &hylla_storage::IngestProvenance,
) -> Result<DateOwnership, SqliteError> {
    use hylla_storage::IngestDateNamespace::{Edit, Ingest};
    let keys = std::collections::BTreeSet::from([
        (Ingest, provenance.position.snapshot.value()),
        (Edit, request.candidate.value()),
    ]);
    let dates = keys
        .into_iter()
        .map(|(namespace, snapshot)| {
            Ok(OwnedDate {
                namespace,
                snapshot,
                outcome: if date_identity(tx, &request.artifact, namespace, snapshot)?.is_some() {
                    DateOutcome::Preexisting
                } else {
                    DateOutcome::NotCreated
                },
            })
        })
        .collect::<Result<Vec<_>, SqliteError>>()?;
    Ok(DateOwnership {
        version: 2,
        artifact: request.artifact.clone(),
        candidate: request.candidate.value(),
        dates,
    })
}

fn record_created_dates(
    ownership: &mut DateOwnership,
    tx: &Connection,
    artifact: &ArtifactRef,
) -> Result<(), SqliteError> {
    for date in &mut ownership.dates {
        if matches!(&date.outcome, DateOutcome::NotCreated) {
            date.outcome = match date_identity(tx, artifact, date.namespace, date.snapshot)? {
                Some(created) => DateOutcome::Created { created },
                None => DateOutcome::NotCreated,
            };
        }
    }
    Ok(())
}

fn cleanup_owned_dates(
    ownership: &DateOwnership,
    tx: &Connection,
    artifact: &ArtifactRef,
) -> Result<(), SqliteError> {
    let embeddings = embedding_table_in_transaction(tx)?;
    for date in &ownership.dates {
        let DateOutcome::Created { created: identity } = &date.outcome else {
            continue;
        };
        let args = (
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            date.snapshot,
        );
        let (table, key) = date_table(date.namespace);
        let (start, end, extra) = match date.namespace {
            hylla_storage::IngestDateNamespace::Edit => (
                "edit_start", "edit_end",
                "UNION ALL SELECT 1 FROM snapshot_versions WHERE artifact_id=?1 AND branch=?2 AND snapshot=?3
                 UNION ALL SELECT 1 FROM artifacts WHERE artifact_id=?1 AND branch=?2 AND latest_version=?3",
            ),
            hylla_storage::IngestDateNamespace::Ingest => (
                "snapshot_start", "snapshot_end",
                "UNION ALL SELECT 1 FROM ingest_producer_state WHERE artifact_id=?1 AND branch=?2 AND ingest_count=?3",
            ),
        };
        let referenced: bool = tx.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM nodes WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2
                AND ({start}=?3 OR {end}=?3) UNION ALL
                SELECT 1 FROM edges WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2
                AND ({start}=?3 OR {end}=?3) {extra})"),
            args, |row| row.get(0),
        )?;
        let vector_reference = date.namespace == hylla_storage::IngestDateNamespace::Edit
            && embeddings
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM node_embeddings WHERE scope_kind='artifact' \
                 AND artifact_id=?1 AND branch=?2 AND (version_start=?3 OR version_end=?3))",
                args,
                |row| row.get::<_, bool>(0),
            )?;
        if !referenced && !vector_reference {
            tx.execute(
                    &format!("DELETE FROM {table} WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 \
                     AND {key}=?3 AND uuid=?4 AND created_at=?5 AND backfilled=?6"),
                    rusqlite::params![args.0, args.1, args.2, identity.uuid, identity.created_at, identity.backfilled],
                )?;
        }
    }
    Ok(())
}

fn decode_date_ownership(
    raw: &str,
    artifact: &ArtifactRef,
    candidate: i64,
    provenance: &hylla_storage::IngestProvenance,
) -> Result<Option<DateOwnership>, SqliteError> {
    let invalid = |detail: String| {
        corrupt(
            artifact,
            format!("checkpoint at candidate {candidate} has invalid date ownership: {detail}"),
        )
    };
    let payload: CheckpointPayload =
        serde_json::from_str(raw).map_err(|e| invalid(e.to_string()))?;
    let Some(ownership) = payload.date_ownership else {
        return Ok(None);
    };
    use hylla_storage::IngestDateNamespace::{Edit, Ingest};
    let expected = std::collections::BTreeSet::from([
        (Ingest, provenance.position.snapshot.value()),
        (Edit, candidate),
    ]);
    let actual: std::collections::BTreeSet<_> = ownership
        .dates
        .iter()
        .map(|date| (date.namespace, date.snapshot))
        .collect();
    if ownership.version != 2
        || ownership.artifact != *artifact
        || ownership.candidate != candidate
        || expected != actual
        || actual.len() != ownership.dates.len()
        || ownership.dates.iter().any(|date| match &date.outcome {
            DateOutcome::Created { created } => {
                created.uuid.is_empty() || created.created_at.len() != 24 || created.backfilled
            }
            DateOutcome::Preexisting | DateOutcome::NotCreated => false,
        })
    {
        return Err(invalid(
            "foreign, duplicate or inconsistent record".to_owned(),
        ));
    }
    Ok(Some(ownership))
}

impl SqliteStorage {
    /// Reads and validates the single retained checkpoint for `artifact`.
    ///
    /// Every schema invariant is rechecked during hydration rather than
    /// trusting DDL alone: `CREATE TABLE IF NOT EXISTS` can encounter a legacy
    /// or externally-created permissive table, and hand-corrupted databases
    /// must fail loudly instead of being coerced into a safe-looking state.
    ///
    /// # Errors
    /// - [`SqliteError::IngestCheckpointCorrupt`] for malformed digests,
    ///   snapshots, counts, state/result cardinality, empty payloads, or
    ///   multiple retained rows.
    /// - [`SqliteError::IngestPayloadVersionUnsupported`] for any payload
    ///   version other than this build's, in EVERY state
    ///   ([`require_readable_payload_version`]). The rendered message names a
    ///   pasteable `hylla ingest abandon` invocation as the door out — an
    ///   operator cannot run a trait method.
    /// - [`SqliteError::Backend`] on query/driver failure.
    pub async fn ingest_checkpoint(
        &self,
        artifact: &ArtifactRef,
    ) -> Result<Option<IngestCheckpoint>, SqliteError> {
        let artifact = artifact.clone();
        self.conn
            .with_read(move |conn| {
                let artifact = &artifact;
                let mut stmt = conn.prepare(SELECT_CHECKPOINT)?;
                let mut rows =
                    stmt.query((artifact.artifact_id.as_str(), artifact.branch.as_str()))?;

                let Some(row) = rows.next()? else {
                    return Ok(None);
                };
                let checkpoint = hydrate_checkpoint(row, artifact)?;
                require_readable_payload_version(
                    artifact,
                    checkpoint.candidate_snapshot.value(),
                    checkpoint.payload_version,
                )?;
                if rows.next()?.is_some() {
                    return Err(corrupt(
                        artifact,
                        "multiple rows retained for one artifact/branch",
                    ));
                }
                Ok(Some(checkpoint))
            })
            .await
    }

    /// Atomically applies candidate structure, terminal embedding outcomes,
    /// exact reports, and the retained `Applied` checkpoint.
    ///
    /// Validation is computed before opening the transaction but deliberately
    /// surfaced only after the in-transaction checkpoint check: a matching
    /// logical request replays the first winner regardless of a retry's
    /// offered write digest or provider outcomes. A genuinely new request must
    /// pass every ordinary apply/vector validation before the first mutation.
    pub async fn apply_ingest_candidate(
        &self,
        request: IngestCandidateApply,
    ) -> Result<IngestCandidateOutcome, SqliteError> {
        request.artifact.validate().map_err(|error| {
            SqliteError::CorruptRow(format!(
                "ingest candidate carries invalid artifact key: {error}"
            ))
        })?;
        let this = self.clone();
        self.conn
            .with_conn(move |conn| {
                let structural_validation = prevalidate_candidate_request(&request);
                let vector_validation =
                    this.prevalidate_embedding_outcomes(conn, &request.embeddings);

                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

                if let Some(existing) = checkpoint_in_transaction(&tx, &request.artifact)? {
                    require_readable_payload_version(
                        &request.artifact,
                        existing.candidate_snapshot.value(),
                        existing.payload_version,
                    )?;
                    if existing.candidate_snapshot == request.candidate {
                        if existing.provenance.position != request.changes.position
                            || existing.provenance.request != request.position_request
                        {
                            return Err(
                                hylla_storage::IngestPositionError::CandidateConflict.into()
                            );
                        }
                        if existing.request_digest != request.request_digest {
                            return Err(SqliteError::IngestDigestConflict {
                                artifact: request.artifact.clone(),
                                candidate: request.candidate.value(),
                                expected_digest: existing.request_digest,
                                actual_digest: request.request_digest.clone(),
                            });
                        }
                        if existing.publication_mapping != request.publication_mapping {
                            return Err(publication_intent_conflict(
                                &request.artifact,
                                request.candidate,
                                existing.request_digest,
                                request.request_digest.clone(),
                            ));
                        }
                        tx.commit()?;
                        return Ok(IngestCandidateOutcome {
                            checkpoint: existing,
                            newly_applied: false,
                        });
                    }
                    if existing.state == IngestCheckpointState::Applied {
                        return Err(SqliteError::IngestInProgress {
                            artifact: request.artifact.clone(),
                            active_candidate: existing.candidate_snapshot.value(),
                            requested_candidate: request.candidate.value(),
                        });
                    }
                    // A terminal older row is replaceable only after the exact-head
                    // check below proves `expected_base` names current published truth.
                }

                // Ahead of the epoch check: an edit that landed after the caller read
                // the epoch also moved it, and the caller must hear about the open edit
                // session, which it can act on, not an epoch number.
                if let Some(state) = Self::working_band_state_on(&tx, &request.artifact)? {
                    return Err(SqliteError::IngestWorkingStateDrift {
                        artifact: request.artifact.clone(),
                        rows: state.row_count,
                        band: state.band,
                    });
                }
                require_mutation_epoch(&tx, &request.artifact, request.expected_mutation_epoch)?;
                let actual_head = head_in_transaction(&tx, &request.artifact)?;
                let expected_head = request.expected_base.map(Snapshot::value);
                if actual_head != expected_head {
                    return Err(SqliteError::IngestHeadDrift {
                        artifact: request.artifact.clone(),
                        expected: expected_head,
                        actual: actual_head,
                    });
                }
                reject_unpublished_committed_state(&tx, &request.artifact, expected_head)?;

                // Finalize would refuse this hash after the candidate rows had landed;
                // refusing here rolls the whole candidate back instead.
                if let Some(mapping) = request.publication_mapping.as_ref()
                    && let Some(hash) = mapping.git_hash.as_deref()
                    && let Some(existing_snapshot) = duplicate_git_hash_snapshot(
                        &tx,
                        &request.artifact,
                        hash,
                        request.candidate,
                    )?
                {
                    return Err(SqliteError::DuplicateGitHash {
                        artifact: request.artifact.clone(),
                        git_hash: hash.to_owned(),
                        existing_snapshot,
                    });
                }

                let provenance = crate::temporal::producer_state(&tx, &request.artifact)?
                    .resolve(&request.position_request)?;
                if provenance.position != request.changes.position {
                    return Err(hylla_storage::IngestPositionError::CandidateConflict.into());
                }
                validate_mapping_provenance(request.publication_mapping.as_ref(), &provenance)?;
                let batch_version = structural_validation?;
                vector_validation?;
                let mut date_ownership = capture_date_ownership(&tx, &request, &provenance)?;
                let apply_report = write_prevalidated_batch(&tx, &request.changes, batch_version)?;
                record_retained_summary_replacements(&tx, &request)?;
                let embedding_report = this.write_prevalidated_embedding_outcomes(
                    &tx,
                    &request.changes.scope,
                    &request.embeddings,
                )?;

                record_created_dates(&mut date_ownership, &tx, &request.artifact)?;
                store_applied_checkpoint(
                    &tx,
                    &request,
                    &provenance,
                    &date_ownership,
                    apply_report,
                    embedding_report,
                )?;
                bump_mutation_epoch(&tx, &request.artifact)?;
                let checkpoint =
                    checkpoint_in_transaction(&tx, &request.artifact)?.ok_or_else(|| {
                        corrupt(
                            &request.artifact,
                            "applied checkpoint disappeared before commit",
                        )
                    })?;
                tx.commit()?;

                Ok(IngestCandidateOutcome {
                    checkpoint,
                    newly_applied: true,
                })
            })
            .await
    }

    /// Atomically stores the exact final receipt and publishes the strict
    /// recorded-base artifact head.
    ///
    /// The artifact INSERT/UPDATE is the final successful SQL statement before
    /// commit. A failed exact-base predicate rolls back the preceding
    /// checkpoint-finalization update, while a lost commit acknowledgement is
    /// recovered by replaying the matching retained `Finalized` row.
    pub async fn finalize_ingest_candidate(
        &self,
        request: IngestFinalize,
    ) -> Result<IngestFinalizeOutcome, SqliteError> {
        request.artifact.validate().map_err(|error| {
            SqliteError::CorruptRow(format!(
                "ingest finalize carries invalid artifact key: {error}"
            ))
        })?;
        validate_committed_snapshot(request.candidate.value(), "candidate", &request.artifact)?;
        validate_publication_mapping(
            request.publication_mapping.as_ref(),
            request.candidate,
            &request.artifact,
        )?;
        if request.payload_version != INGEST_RECEIPT_PAYLOAD_VERSION {
            return Err(SqliteError::IngestPayloadVersionUnsupported {
                artifact: request.artifact.clone(),
                candidate: request.candidate.value(),
                found: request.payload_version,
                expected: INGEST_RECEIPT_PAYLOAD_VERSION,
            });
        }
        if request.result_receipt.is_empty() {
            return Err(corrupt(
                &request.artifact,
                "finalize result_receipt must be non-empty",
            ));
        }

        self.conn
            .with_conn(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let Some(mut checkpoint) = checkpoint_in_transaction(&tx, &request.artifact)?
                else {
                    return Err(corrupt(
                        &request.artifact,
                        "finalize found no retained checkpoint",
                    ));
                };

                if checkpoint.candidate_snapshot != request.candidate {
                    return Err(SqliteError::IngestInProgress {
                        artifact: request.artifact.clone(),
                        active_candidate: checkpoint.candidate_snapshot.value(),
                        requested_candidate: request.candidate.value(),
                    });
                }
                if checkpoint.request_digest != request.request_digest {
                    return Err(SqliteError::IngestDigestConflict {
                        artifact: request.artifact.clone(),
                        candidate: request.candidate.value(),
                        expected_digest: checkpoint.request_digest,
                        actual_digest: request.request_digest.clone(),
                    });
                }
                if checkpoint.publication_mapping != request.publication_mapping {
                    return Err(publication_intent_conflict(
                        &request.artifact,
                        request.candidate,
                        checkpoint.request_digest,
                        request.request_digest.clone(),
                    ));
                }
                if checkpoint.payload_version != request.payload_version {
                    return Err(SqliteError::IngestPayloadVersionUnsupported {
                        artifact: request.artifact.clone(),
                        candidate: request.candidate.value(),
                        found: checkpoint.payload_version,
                        expected: INGEST_RECEIPT_PAYLOAD_VERSION,
                    });
                }
                if checkpoint.state == IngestCheckpointState::Finalized {
                    // A retry verifies publication evidence; it cannot backfill a head.
                    if crate::temporal::committed_head_position(
                        &tx,
                        &request.artifact,
                        request.candidate,
                    )? != checkpoint.provenance.position
                    {
                        return Err(hylla_storage::IngestPositionError::CommittedHeadConflict {
                            artifact: request.artifact.clone(),
                            head: request.candidate,
                        }
                        .into());
                    }
                    if crate::temporal::producer_state(&tx, &request.artifact)?
                        != hylla_storage::IngestProducerState::Published(
                            checkpoint.provenance.clone(),
                        )
                    {
                        return Err(hylla_storage::IngestPositionError::CandidateConflict.into());
                    }
                    if let Some(mapping) = checkpoint.publication_mapping.as_ref() {
                        require_snapshot_version_in_transaction(
                            &tx,
                            &request.artifact,
                            request.candidate,
                            mapping,
                        )?;
                    }
                    tx.commit()?;
                    return Ok(IngestFinalizeOutcome {
                        checkpoint,
                        newly_finalized: false,
                    });
                }

                let expected_head = checkpoint.base_snapshot.map(Snapshot::value);
                let actual_head = head_in_transaction(&tx, &request.artifact)?;
                if actual_head != expected_head {
                    return Err(SqliteError::IngestHeadDrift {
                        artifact: request.artifact.clone(),
                        expected: expected_head,
                        actual: actual_head,
                    });
                }

                // Publication intent was compared byte-for-byte above. Materialize or
                // exactly verify it before the checkpoint becomes terminal; the
                // transaction helper intentionally performs no gate/epoch/commit work.
                if let Some(mapping) = checkpoint.publication_mapping.as_ref() {
                    record_snapshot_version_in_transaction(
                        &tx,
                        &request.artifact,
                        request.candidate,
                        mapping,
                    )?;
                }

                crate::temporal::record_committed_head_position(
                    &tx,
                    &request.artifact,
                    request.candidate,
                    checkpoint.provenance.position,
                )?;
                crate::temporal::publish_provenance(
                    &tx,
                    &request.artifact,
                    &checkpoint.provenance,
                )?;

                let finalized = returned_rows(
                    &tx,
                    "UPDATE ingest_checkpoints
                 SET state = 'finalized', result_receipt = ?4
                 WHERE artifact_id = ?1 AND branch = ?2
                   AND candidate_snapshot = ?3 AND state = 'applied'
                 RETURNING 1",
                    (
                        request.artifact.artifact_id.as_str(),
                        request.artifact.branch.as_str(),
                        request.candidate.value(),
                        request.result_receipt.as_slice(),
                    ),
                )?;
                if finalized != 1 {
                    return Err(SqliteError::IngestStateConflict {
                        artifact: request.artifact.clone(),
                        candidate: request.candidate.value(),
                        expected: IngestCheckpointState::Applied,
                        actual: checkpoint.state,
                    });
                }

                // Advance the durable ABA token before HEAD publication. The strict
                // head write stays the final SQL statement before commit; a failed
                // head predicate rolls back receipt + epoch together. No MAX.
                bump_mutation_epoch(&tx, &request.artifact)?;

                // HEAD PUBLICATION: deliberately the final SQL statement before
                // commit, strict against the recorded absent/present base. Both labels
                // ride the same statement, so the head and the labels describing it
                // land or fail together.
                let split_label = crate::reads::split_label_json(request.split_label.as_ref())?;
                let structural_only = i64::from(request.structural_only);
                let head_changed = match checkpoint.base_snapshot {
                    Some(base) => returned_rows(
                        &tx,
                        "UPDATE artifacts
                     SET latest_version = ?4, split_label_json = ?5, structural_only = ?6
                     WHERE artifact_id = ?1 AND branch = ?2 AND latest_version = ?3
                     RETURNING 1",
                        (
                            request.artifact.artifact_id.as_str(),
                            request.artifact.branch.as_str(),
                            base.value(),
                            request.candidate.value(),
                            split_label,
                            structural_only,
                        ),
                    )?,
                    None => returned_rows(
                        &tx,
                        "INSERT INTO artifacts
                        (artifact_id, branch, display_name, latest_version, split_label_json,
                         structural_only)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(artifact_id, branch) DO NOTHING
                     RETURNING 1",
                        (
                            request.artifact.artifact_id.as_str(),
                            request.artifact.branch.as_str(),
                            request.artifact.artifact_id.as_str(),
                            request.candidate.value(),
                            split_label,
                            structural_only,
                        ),
                    )?,
                };
                if head_changed != 1 {
                    return Err(SqliteError::IngestHeadDrift {
                        artifact: request.artifact.clone(),
                        expected: expected_head,
                        actual: actual_head,
                    });
                }

                checkpoint.state = IngestCheckpointState::Finalized;
                checkpoint.result_receipt = Some(request.result_receipt.clone());
                tx.commit()?;
                Ok(IngestFinalizeOutcome {
                    checkpoint,
                    newly_finalized: true,
                })
            })
            .await
    }

    /// OPERATOR ESCAPE: atomically clears the retained checkpoint in ANY state
    /// and returns the checkpoint it destroyed. An `Applied` candidate also has
    /// every durable effect inverted; a `Finalized` candidate is PUBLISHED, so
    /// only its receipt row goes — retracting published history would break
    /// forward-only.
    ///
    /// Clearing a `Finalized` row is real destructive reach: the receipt is the
    /// lost-acknowledgement replay convenience, and it is gone. It is
    /// nonetheless the ONLY door out of a checkpoint this build cannot decode
    /// ([`SqliteError::IngestPayloadVersionUnsupported`]), and a refusal whose
    /// stated remedy does not exist claims a recoverability it cannot deliver.
    /// The exact `candidate` is an IDENTITY check, NOT a confirmation: a
    /// finalized candidate is the artifact's published head, so `get_artifact`
    /// supplies it without the caller ever reading the checkpoint. A real
    /// confirmation belongs above this adapter.
    ///
    /// A crash between the protocol's two transactions leaves an `Applied` row
    /// that [`crate::artifact_mutation::reject_applied_checkpoint`] uses to
    /// block every ordinary mutation door — `delete_artifact` included
    /// (`artifact.rs:224`) — so without this op the artifact is permanently
    /// unwritable. Its only non-test caller in this crate is the `Storage` port
    /// forward (`lib.rs`); no gate, retry, or recovery path reaches it, so an
    /// explicit request is the only way in.
    ///
    /// The inverse is exact for the effects TX1 can produce. While the
    /// checkpoint is `Applied` every write door is gated, TX1 itself required
    /// `candidate > base == head` (`prevalidate_candidate_request`), no
    /// committed state above head (`reject_unpublished_committed_state`), and
    /// zero working rows — therefore rows at `version_start = candidate` or
    /// `version_end = candidate` in this artifact scope were written by that TX1
    /// and only by it. `snapshot_versions` needs no inversion because mappings
    /// are written only in finalization.
    ///
    /// Residuals NOT handled here, enumerated:
    /// 1. The target's PRIOR terminal `ingest_checkpoints` row. That table keeps
    ///    one row per artifact/branch, so `store_applied_checkpoint`'s ON
    ///    CONFLICT already overwrote it inside TX1; no durable copy of the old
    ///    receipt/digests survives, so abandon deletes the `Applied` row rather
    ///    than restoring what TX1 discarded. Consequence is bounded: nothing in
    ///    this adapter requires a retained terminal row (a fresh candidate needs
    ///    only the exact head), and the lost-acknowledgement replay window for
    ///    that older finalize had already closed when TX1 ran.
    /// 2. Hand-written SQL outside this adapter — surfaced by hydration and
    ///    invalid-mapping rejects, never repaired here.
    /// 3. Content-addressed blobs written during ingest — inert, outside the DB,
    ///    reused by re-ingest.
    ///
    /// Exactness is locked by the dump equality in
    /// `abandon_unwedges_stranded_applied_checkpoint_exactly`, not by this
    /// argument.
    ///
    /// Forward-only survives in both states: an `Applied` candidate was never
    /// published (head publication happens only in finalization) so the head
    /// stays at the recorded base, and a `Finalized` candidate keeps every
    /// published row and its head. The mutation epoch is
    /// bumped FORWARD, never rewound, which invalidates any planning token the
    /// dead ingest minted; a stale finalize or apply retry from the crashed
    /// process therefore fails loud instead of resurrecting the candidate.
    ///
    /// # Errors
    /// - [`SqliteError::IngestNothingToAbandon`] when no checkpoint is retained.
    /// - [`SqliteError::IngestInProgress`] when the retained candidate differs
    ///   from `candidate` — the caller must name the row it inspected.
    /// - [`SqliteError::IngestHeadDrift`] when head moved while `Applied`, which
    ///   the gate makes impossible through this adapter — so it means external
    ///   corruption.
    /// - [`SqliteError::CorruptRow`] when the checkpoint delete does not affect
    ///   exactly one row, [`SqliteError::Validation`] on a phantom artifact key,
    ///   [`SqliteError::Backend`] on driver failure.
    ///
    /// Every refusal above precedes the first mutation statement: a refused
    /// abandon writes nothing and does not advance the epoch.
    pub async fn abandon_ingest_candidate(
        &self,
        artifact: &ArtifactRef,
        candidate: Snapshot,
    ) -> Result<IngestCheckpoint, SqliteError> {
        // F1 close-the-class, matching `delete_artifact`/`apply_ingest_candidate`:
        // a phantom key is rejected before any statement runs.
        artifact.validate().map_err(|error| {
            SqliteError::CorruptRow(format!(
                "ingest abandon carries invalid artifact key: {error}"
            ))
        })?;

        let artifact = artifact.clone();
        self.conn.with_conn(move |conn| {
        let artifact = &artifact;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let Some(checkpoint) = checkpoint_in_transaction(&tx, artifact)? else {
            return Err(SqliteError::IngestNothingToAbandon {
                artifact: artifact.clone(),
                requested_candidate: candidate.value(),
            });
        };
        if checkpoint.candidate_snapshot != candidate {
            return Err(SqliteError::IngestInProgress {
                artifact: artifact.clone(),
                active_candidate: checkpoint.candidate_snapshot.value(),
                requested_candidate: candidate.value(),
            });
        }
        // Every statement below carries the FULL artifact predicate: other
        // artifacts legitimately close windows at the same snapshot value, and a
        // bare `version_end = ?` would silently reopen their history. The
        // bystander artifact in
        // `abandon_unwedges_stranded_applied_checkpoint_exactly` locks this.
        let scoped = (
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            candidate.value(),
        );

        // History inversion belongs to the UNPUBLISHED candidate only. A
        // finalized candidate's rows are committed history.
        if checkpoint.state == IngestCheckpointState::Applied {
            // Belt check: an `Applied` checkpoint blocks every head writer in
            // this adapter, so a moved head is corruption rather than a lost
            // race.
            let expected_head = checkpoint.base_snapshot.map(Snapshot::value);
            let actual_head = head_in_transaction(&tx, artifact)?;
            if actual_head != expected_head {
                return Err(SqliteError::IngestHeadDrift {
                    artifact: artifact.clone(),
                    expected: expected_head,
                    actual: actual_head,
                });
            }
            let raw: String = tx.query_row(
                "SELECT ingest_provenance FROM ingest_checkpoints WHERE artifact_id=?1 AND branch=?2",
                (scoped.0, scoped.1), |row| row.get(0),
            )?;
            let ownership = decode_date_ownership(&raw, artifact, candidate.value(), &checkpoint.provenance)?
                .ok_or_else(|| corrupt(artifact, format!(
                    "checkpoint at candidate {} predates ownership tracking; abandon refused before mutation",
                    candidate.value()
                )))?;
            invert_applied_candidate(&tx, scoped)?;
            cleanup_owned_dates(&ownership, &tx, artifact)?;
        }

        let removed = returned_rows(
            &tx,
            "DELETE FROM ingest_checkpoints
                 WHERE artifact_id = ?1 AND branch = ?2
                   AND candidate_snapshot = ?3
                 RETURNING 1",
            scoped,
        )?;
        if removed != 1 {
            return Err(SqliteError::CorruptRow(format!(
                "ingest abandon for {artifact} at candidate {} removed {removed} checkpoint rows",
                candidate.value()
            )));
        }

        // Forward-only ABA token: the bump invalidates any planning token minted
        // against the destroyed row, so a stale retry cannot re-land it.
        bump_mutation_epoch(&tx, artifact)?;
        tx.commit()?;

        Ok(checkpoint)
        }).await
    }
}

/// Inverts every durable effect an unpublished candidate's TX1 can produce.
fn invert_applied_candidate(tx: &Connection, scoped: (&str, &str, i64)) -> Result<(), SqliteError> {
    tx.execute(
        "DELETE FROM summary_replacements_due WHERE scope_kind='artifact' \
         AND artifact_id=?1 AND branch=?2 AND invalidated_at=?3",
        scoped,
    )?;
    // Delete candidate-opened rows BEFORE reopening candidate-closed ones:
    // a same-start restatement can leave a row that is both, and the
    // deletion is the correct outcome for it.
    tx.execute(
        "DELETE FROM nodes
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND edit_start = ?3",
        scoped,
    )?;
    tx.execute(
        "DELETE FROM edges
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND edit_start = ?3",
        scoped,
    )?;
    tx.execute(
        "UPDATE nodes SET edit_end = NULL,
                 version_end = 9223372036854775807, git_end = 9223372036854775807,
                 snapshot_end = 9223372036854775807
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND edit_end = ?3",
        scoped,
    )?;
    tx.execute(
        "UPDATE edges SET edit_end = NULL,
                 version_end = 9223372036854775807, git_end = 9223372036854775807,
                 snapshot_end = 9223372036854775807
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND edit_end = ?3",
        scoped,
    )?;

    // Probed through `tx`, independent of this handle's configured vector
    // capability: an unconfigured recovery handle must still invert history
    // another configured handle wrote. Absent table = vectorless store.
    if embedding_table_in_transaction(tx)? {
        tx.execute(
            "DELETE FROM node_embeddings
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                   AND version_start = ?3",
            scoped,
        )?;
        tx.execute(
            "UPDATE node_embeddings SET version_end = NULL
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                   AND version_end = ?3",
            scoped,
        )?;
    }

    Ok(())
}

/// True iff `node_embeddings` physically exists, read through the caller's
/// transaction.
///
/// Mirrors the in-transaction probe `crate::vector` already performs inline
/// (`close_retired_embedding_windows`); the sibling helper in
/// `artifact_mutation` is module-private, and a `&self`-based probe would read
/// capability configured on THIS handle rather than the table the transaction
/// is about to write.
fn embedding_table_in_transaction(tx: &Connection) -> Result<bool, SqliteError> {
    let mut stmt = tx.prepare(
        "SELECT 1 FROM sqlite_master
             WHERE type = 'table' AND name = 'node_embeddings' LIMIT 1",
    )?;
    let mut rows = stmt.query(())?;
    Ok(rows.next()?.is_some())
}

fn record_retained_summary_replacements(
    tx: &Connection,
    request: &IngestCandidateApply,
) -> Result<(), SqliteError> {
    let mut seen = std::collections::HashSet::new();
    for target in &request.retained_summary_invalidations {
        if !seen.insert(&target.node_id)
            || request
                .expected_base
                .is_none_or(|base| target.expected_version_start > base)
            || target.expected_version_start >= request.candidate
            || request
                .changes
                .nodes
                .iter()
                .any(|node| node.core.id == target.node_id)
        {
            return Err(corrupt(
                &request.artifact,
                "invalid retained summary target",
            ));
        }
        let stored: (
            String,
            String,
            Option<String>,
            Option<String>,
            String,
            Option<String>,
        ) = tx.query_row(
            "SELECT kind, name, content, locator_json, uuid, enrichment_json FROM nodes \
             WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND node_id=?3 \
             AND edit_start=?4 AND edit_end IS NULL AND snapshot_end=9223372036854775807",
            rusqlite::params![
                request.artifact.artifact_id.as_str(),
                request.artifact.branch.as_str(),
                target.node_id.as_str(),
                target.expected_version_start.value()
            ],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )?;
        let locator = stored
            .3
            .map(|json| serde_json::from_str::<hylla_model::Locator>(&json))
            .transpose()?;
        if stored.4 != target.expected_uuid
            || stored.5.is_none()
            || hylla_model::content_fingerprint(
                &stored.0,
                &stored.1,
                stored.2.as_deref(),
                locator.as_ref(),
            ) != target.expected_content_fingerprint
        {
            return Err(corrupt(
                &request.artifact,
                "retained summary generation or content drifted",
            ));
        }
        tx.execute(
            "INSERT INTO summary_replacements_due \
             (scope_kind, artifact_id, branch, node_id, version_start, generation_uuid, invalidated_at) \
             VALUES ('artifact', ?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![request.artifact.artifact_id.as_str(), request.artifact.branch.as_str(),
                target.node_id.as_str(), target.expected_version_start.value(), target.expected_uuid,
                request.candidate.value()],
        )?;
    }
    Ok(())
}

fn prevalidate_candidate_request(
    request: &IngestCandidateApply,
) -> Result<Option<Snapshot>, SqliteError> {
    validate_committed_snapshot(request.candidate.value(), "candidate", &request.artifact)?;
    validate_publication_mapping(
        request.publication_mapping.as_ref(),
        request.candidate,
        &request.artifact,
    )?;
    if let Some(base) = request.expected_base {
        validate_committed_snapshot(base.value(), "expected_base", &request.artifact)?;
        if request.candidate <= base {
            return Err(corrupt(
                &request.artifact,
                format!(
                    "candidate {} is not strictly newer than expected_base {}",
                    request.candidate.value(),
                    base.value()
                ),
            ));
        }
    }
    if request.payload_version != INGEST_RECEIPT_PAYLOAD_VERSION {
        return Err(SqliteError::IngestPayloadVersionUnsupported {
            artifact: request.artifact.clone(),
            candidate: request.candidate.value(),
            found: request.payload_version,
            expected: INGEST_RECEIPT_PAYLOAD_VERSION,
        });
    }
    if request.receipt_seed.is_empty() {
        return Err(corrupt(
            &request.artifact,
            "candidate receipt_seed must be non-empty",
        ));
    }

    let expected_scope = Scope::Artifact(request.artifact.clone());
    if request.changes.scope != expected_scope {
        return Err(SqliteError::ScopeMismatch {
            expected: expected_scope,
            actual: request.changes.scope.clone(),
        });
    }
    for snapshot in request
        .changes
        .nodes
        .iter()
        .map(|node| node.version.version_start)
        .chain(
            request
                .changes
                .edges
                .iter()
                .map(|edge| edge.version.version_start),
        )
    {
        if snapshot != request.candidate {
            return Err(corrupt(
                &request.artifact,
                format!(
                    "candidate batch row starts at {}, expected {}",
                    snapshot.value(),
                    request.candidate.value()
                ),
            ));
        }
    }
    for write in &request.embeddings {
        if write.expected_version_start != request.candidate {
            return Err(corrupt(
                &request.artifact,
                format!(
                    "embedding {} anchors snapshot {}, expected candidate {}",
                    write.node_id,
                    write.expected_version_start.value(),
                    request.candidate.value()
                ),
            ));
        }
    }
    prevalidate_apply_batch_at(&request.changes, Some(request.candidate))
}

fn checkpoint_in_transaction(
    tx: &Connection,
    artifact: &ArtifactRef,
) -> Result<Option<IngestCheckpoint>, SqliteError> {
    let mut stmt = tx.prepare(SELECT_CHECKPOINT)?;
    let mut rows = stmt.query((artifact.artifact_id.as_str(), artifact.branch.as_str()))?;
    let Some(row) = rows.next()? else {
        return Ok(None);
    };
    let checkpoint = hydrate_checkpoint(row, artifact)?;
    if rows.next()?.is_some() {
        return Err(corrupt(
            artifact,
            "multiple rows retained for one artifact/branch",
        ));
    }
    Ok(Some(checkpoint))
}

fn head_in_transaction(
    tx: &Connection,
    artifact: &ArtifactRef,
) -> Result<Option<i64>, SqliteError> {
    let mut stmt = tx.prepare(
        "SELECT latest_version FROM artifacts
             WHERE artifact_id = ?1 AND branch = ?2",
    )?;
    let mut rows = stmt.query((artifact.artifact_id.as_str(), artifact.branch.as_str()))?;
    let head = match rows.next()? {
        Some(row) => Some(row.get::<_, i64>(0)?),
        None => None,
    };
    if rows.next()?.is_some() {
        return Err(corrupt(artifact, "multiple artifact head rows"));
    }
    Ok(head)
}

fn store_applied_checkpoint(
    tx: &Connection,
    request: &IngestCandidateApply,
    provenance: &hylla_storage::IngestProvenance,
    date_ownership: &DateOwnership,
    apply_report: ApplyReport,
    embedding_report: EmbeddingApplyReport,
) -> Result<(), SqliteError> {
    let counts = [
        apply_report.nodes_written,
        apply_report.edges_written,
        apply_report.windows_closed,
        apply_report.files_evicted,
        embedding_report.embedded,
        embedding_report.rejected_over_cap,
    ]
    .map(|count| {
        i64::try_from(count).map_err(|_| {
            corrupt(
                &request.artifact,
                format!("checkpoint report count exceeds i64: {count}"),
            )
        })
    });
    let [nodes, edges, windows, files, embedded, rejected] = counts;
    let params = vec![
        Value::Text(request.artifact.artifact_id.to_string()),
        Value::Text(request.artifact.branch.to_string()),
        Value::Integer(request.candidate.value()),
        request
            .expected_base
            .map_or(Value::Null, |snapshot| Value::Integer(snapshot.value())),
        Value::Integer(i64::from(request.publication_mapping.is_some())),
        request
            .publication_mapping
            .as_ref()
            .map_or(Value::Null, |mapping| {
                Value::Integer(mapping.snapshot.value())
            }),
        request
            .publication_mapping
            .as_ref()
            .and_then(|mapping| mapping.version)
            .map_or(Value::Null, |stamp| Value::Integer(stamp.value)),
        request
            .publication_mapping
            .as_ref()
            .and_then(|mapping| mapping.version)
            .map_or(Value::Null, |stamp| Value::Text(stamp.scheme.to_string())),
        request
            .publication_mapping
            .as_ref()
            .and_then(|mapping| mapping.label.clone())
            .map_or(Value::Null, Value::Text),
        request
            .publication_mapping
            .as_ref()
            .and_then(|mapping| mapping.git_hash.clone())
            .map_or(Value::Null, Value::Text),
        Value::Text(request.request_digest.as_str().to_owned()),
        Value::Text(request.write_digest.as_str().to_owned()),
        Value::Integer(i64::from(request.payload_version)),
        Value::Blob(request.receipt_seed.clone()),
        Value::Integer(nodes?),
        Value::Integer(edges?),
        Value::Integer(windows?),
        Value::Integer(files?),
        Value::Integer(embedded?),
        Value::Integer(rejected?),
        Value::Text(
            serde_json::to_string(&CheckpointPayload {
                provenance: provenance.clone(),
                date_ownership: Some(date_ownership.clone()),
            })
            .map_err(|error| corrupt(&request.artifact, error.to_string()))?,
        ),
    ];
    tx.execute(
        "INSERT INTO ingest_checkpoints (
            artifact_id, branch, candidate_snapshot, base_snapshot,
            publication_mapping_present, publication_mapping_snapshot,
            publication_mapping_version, publication_mapping_scheme,
            publication_mapping_label, publication_mapping_git_hash,
            request_digest, write_digest, state, payload_version,
            receipt_seed, nodes_written, edges_written, windows_closed,
            files_evicted, embeddings_written, embeddings_rejected_over_cap,
            result_receipt, ingest_provenance
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
            ?11, ?12, 'applied', ?13, ?14,
            ?15, ?16, ?17, ?18, ?19, ?20, NULL, ?21
        )
        ON CONFLICT(artifact_id, branch) DO UPDATE SET
            candidate_snapshot = excluded.candidate_snapshot,
            base_snapshot = excluded.base_snapshot,
            publication_mapping_present = excluded.publication_mapping_present,
            publication_mapping_snapshot = excluded.publication_mapping_snapshot,
            publication_mapping_version = excluded.publication_mapping_version,
            publication_mapping_scheme = excluded.publication_mapping_scheme,
            publication_mapping_label = excluded.publication_mapping_label,
            publication_mapping_git_hash = excluded.publication_mapping_git_hash,
            request_digest = excluded.request_digest,
            write_digest = excluded.write_digest,
            state = excluded.state,
            payload_version = excluded.payload_version,
            receipt_seed = excluded.receipt_seed,
            nodes_written = excluded.nodes_written,
            edges_written = excluded.edges_written,
            windows_closed = excluded.windows_closed,
            files_evicted = excluded.files_evicted,
            embeddings_written = excluded.embeddings_written,
            embeddings_rejected_over_cap = excluded.embeddings_rejected_over_cap,
            result_receipt = NULL,
            ingest_provenance = excluded.ingest_provenance",
        rusqlite::params_from_iter(params),
    )?;
    Ok(())
}

fn hydrate_checkpoint(
    row: &Row<'_>,
    artifact: &ArtifactRef,
) -> Result<IngestCheckpoint, SqliteError> {
    let candidate_raw = integer(row, 0, "candidate_snapshot", artifact)?;
    let base_raw = optional_integer(row, 1, "base_snapshot", artifact)?;
    let publication_mapping = hydrate_publication_mapping(row, artifact, candidate_raw)?;
    let request_raw = text(row, 8, "request_digest", artifact)?;
    let write_raw = text(row, 9, "write_digest", artifact)?;
    let state_raw = text(row, 10, "state", artifact)?;
    let payload_raw = integer(row, 11, "payload_version", artifact)?;
    let receipt_seed = blob(row, 12, "receipt_seed", artifact)?;
    let nodes_written = nonnegative_count(row, 13, "nodes_written", artifact)?;
    let edges_written = nonnegative_count(row, 14, "edges_written", artifact)?;
    let windows_closed = nonnegative_count(row, 15, "windows_closed", artifact)?;
    let files_evicted = nonnegative_count(row, 16, "files_evicted", artifact)?;
    let embedded = nonnegative_count(row, 17, "embeddings_written", artifact)?;
    let rejected_over_cap = nonnegative_count(row, 18, "embeddings_rejected_over_cap", artifact)?;
    let result_receipt = optional_blob(row, 19, "result_receipt", artifact)?;

    validate_committed_snapshot(candidate_raw, "candidate_snapshot", artifact)?;
    if let Some(base) = base_raw {
        validate_committed_snapshot(base, "base_snapshot", artifact)?;
        if candidate_raw <= base {
            return Err(corrupt(
                artifact,
                format!(
                    "candidate_snapshot {candidate_raw} is not strictly newer than base_snapshot {base}"
                ),
            ));
        }
    }

    let request_digest = IngestDigest::from_str(&request_raw).map_err(|error| {
        corrupt(
            artifact,
            format!("invalid request_digest {request_raw:?}: {error}"),
        )
    })?;
    let write_digest = IngestDigest::from_str(&write_raw).map_err(|error| {
        corrupt(
            artifact,
            format!("invalid write_digest {write_raw:?}: {error}"),
        )
    })?;

    let state = match state_raw.as_str() {
        "applied" => IngestCheckpointState::Applied,
        "finalized" => IngestCheckpointState::Finalized,
        other => {
            return Err(corrupt(artifact, format!("unknown state token {other:?}")));
        }
    };

    let payload_version = u32::try_from(payload_raw).map_err(|_| {
        corrupt(
            artifact,
            format!("payload_version {payload_raw} is outside the positive u32 domain"),
        )
    })?;
    if payload_version == 0 {
        return Err(corrupt(artifact, "payload_version must be positive"));
    }
    if receipt_seed.is_empty() {
        return Err(corrupt(artifact, "receipt_seed must be non-empty"));
    }
    match (state, result_receipt.as_ref()) {
        (IngestCheckpointState::Applied, None) => {}
        (IngestCheckpointState::Finalized, Some(receipt)) if !receipt.is_empty() => {}
        (IngestCheckpointState::Applied, Some(_)) => {
            return Err(corrupt(
                artifact,
                "applied checkpoint must not carry result_receipt",
            ));
        }
        (IngestCheckpointState::Finalized, None) => {
            return Err(corrupt(
                artifact,
                "finalized checkpoint must carry result_receipt",
            ));
        }
        (IngestCheckpointState::Finalized, Some(_)) => {
            return Err(corrupt(
                artifact,
                "finalized result_receipt must be non-empty",
            ));
        }
    }

    let raw_payload = text(row, 20, "ingest_provenance", artifact)?;
    let provenance = crate::temporal::decode_provenance(&raw_payload)?;
    decode_date_ownership(&raw_payload, artifact, candidate_raw, &provenance)?;
    validate_mapping_provenance(publication_mapping.as_ref(), &provenance)?;
    Ok(IngestCheckpoint {
        provenance,
        artifact: artifact.clone(),
        base_snapshot: base_raw.map(Snapshot::new),
        candidate_snapshot: Snapshot::new(candidate_raw),
        publication_mapping,
        request_digest,
        write_digest,
        state,
        payload_version,
        receipt_seed,
        apply_report: ApplyReport {
            nodes_written,
            edges_written,
            windows_closed,
            files_evicted,
        },
        embedding_report: EmbeddingApplyReport {
            embedded,
            rejected_over_cap,
        },
        result_receipt,
    })
}

/// Payload-version gate over a retained checkpoint, state-independent.
///
/// A checkpoint is a COMMITTED-band record of a run this build cannot
/// interpret at any other encoding, so silently replacing it — in either
/// state — is the silent-precedence class. Refuse, and point at the door that
/// clears the row.
///
/// Applied at the DOORS rather than inside `hydrate_checkpoint`, because
/// abandon is the remedy this error sends the operator to, and a gate inside
/// hydration would refuse the remedy itself. Abandon never decodes
/// `result_receipt`, so an unreadable encoding does not obstruct it.
fn require_readable_payload_version(
    artifact: &ArtifactRef,
    candidate_raw: i64,
    payload_version: u32,
) -> Result<(), SqliteError> {
    if payload_version == INGEST_RECEIPT_PAYLOAD_VERSION {
        return Ok(());
    }
    Err(SqliteError::IngestPayloadVersionUnsupported {
        artifact: artifact.clone(),
        candidate: candidate_raw,
        found: payload_version,
        expected: INGEST_RECEIPT_PAYLOAD_VERSION,
    })
}

fn hydrate_publication_mapping(
    row: &Row<'_>,
    artifact: &ArtifactRef,
    candidate_raw: i64,
) -> Result<Option<SnapshotVersion>, SqliteError> {
    let present = integer(row, 2, "publication_mapping_present", artifact)?;
    let snapshot = optional_integer(row, 3, "publication_mapping_snapshot", artifact)?;
    let version = optional_integer(row, 4, "publication_mapping_version", artifact)?;
    let scheme = optional_text(row, 5, "publication_mapping_scheme", artifact)?;
    let label = optional_text(row, 6, "publication_mapping_label", artifact)?;
    let git_hash = optional_text(row, 7, "publication_mapping_git_hash", artifact)?;

    if present == 0 {
        if snapshot.is_some()
            || version.is_some()
            || scheme.is_some()
            || label.is_some()
            || git_hash.is_some()
        {
            return Err(corrupt(
                artifact,
                "absent publication mapping must not carry payload columns",
            ));
        }
        return Ok(None);
    }
    if present != 1 {
        return Err(corrupt(
            artifact,
            format!("publication_mapping_present must be 0 or 1, got {present}"),
        ));
    }

    let snapshot = snapshot.ok_or_else(|| {
        corrupt(
            artifact,
            "present publication mapping must carry publication_mapping_snapshot",
        )
    })?;
    validate_committed_snapshot(snapshot, "publication_mapping_snapshot", artifact)?;
    if snapshot != candidate_raw {
        return Err(corrupt(
            artifact,
            format!(
                "publication_mapping_snapshot {snapshot} does not match candidate_snapshot \
                 {candidate_raw}"
            ),
        ));
    }
    let version = match (version, scheme) {
        (None, None) => None,
        (Some(value), Some(scheme)) => {
            if value < 0 {
                return Err(corrupt(
                    artifact,
                    format!("publication_mapping_version must be nonnegative, got {value}"),
                ));
            }
            let scheme = VersionScheme::from_str(&scheme).map_err(|error| {
                corrupt(
                    artifact,
                    format!("invalid publication_mapping_scheme: {error}"),
                )
            })?;
            Some(ReleaseStamp { scheme, value })
        }
        (Some(_), None) => {
            return Err(corrupt(
                artifact,
                "publication mapping has a version but no scheme",
            ));
        }
        (None, Some(_)) => {
            return Err(corrupt(
                artifact,
                "publication mapping has a scheme but no version",
            ));
        }
    };
    Ok(Some(SnapshotVersion {
        snapshot: Snapshot::new(snapshot),
        version,
        label,
        git_hash,
    }))
}

fn validate_publication_mapping(
    mapping: Option<&SnapshotVersion>,
    candidate: Snapshot,
    artifact: &ArtifactRef,
) -> Result<(), SqliteError> {
    let Some(mapping) = mapping else {
        return Ok(());
    };
    validate_committed_snapshot(
        mapping.snapshot.value(),
        "publication_mapping.snapshot",
        artifact,
    )?;
    if mapping.snapshot != candidate {
        return Err(corrupt(
            artifact,
            format!(
                "publication mapping snapshot {} does not match candidate {}",
                mapping.snapshot.value(),
                candidate.value()
            ),
        ));
    }
    if let Some(stamp) = mapping.version
        && stamp.value < 0
    {
        return Err(corrupt(
            artifact,
            format!(
                "publication mapping release value must be nonnegative, got {}",
                stamp.value
            ),
        ));
    }
    Ok(())
}

fn validate_mapping_provenance(
    mapping: Option<&SnapshotVersion>,
    provenance: &hylla_storage::IngestProvenance,
) -> Result<(), SqliteError> {
    let Some(mapping) = mapping else {
        return Ok(());
    };
    let hash = match &provenance.git {
        hylla_storage::IngestGit::Gitless => None,
        hylla_storage::IngestGit::Tip { hash, .. } => Some(hash.as_str()),
    };
    if mapping.git_hash.as_deref() != hash {
        return Err(hylla_storage::IngestPositionError::CandidateConflict.into());
    }
    // The legacy mapping names declared releases, never a draft's packed position.
    if mapping.version.is_none()
        && (provenance.request.scheme == hylla_model::ReleaseAxisScheme::SemverBitpack
            && provenance.request.release.is_some()
            || provenance.position.git.is_some())
    {
        return Err(hylla_storage::IngestPositionError::CandidateConflict.into());
    }
    if let Some(stamp) = mapping.version {
        let matches = match stamp.scheme {
            VersionScheme::SemverBitpack => {
                provenance.request.scheme == hylla_model::ReleaseAxisScheme::SemverBitpack
                    && provenance.request.release == Some(stamp.value)
                    && provenance.last_actual_release == Some(stamp.value)
            }
            VersionScheme::GitOrdinal => {
                provenance.request.release.is_none() && provenance.position.git == Some(stamp.value)
            }
        };
        if !matches {
            return Err(hylla_storage::IngestPositionError::CandidateConflict.into());
        }
    }
    Ok(())
}

fn publication_intent_conflict(
    artifact: &ArtifactRef,
    candidate: Snapshot,
    expected_digest: IngestDigest,
    actual_digest: IngestDigest,
) -> SqliteError {
    SqliteError::IngestDigestConflict {
        artifact: artifact.clone(),
        candidate: candidate.value(),
        expected_digest,
        actual_digest,
    }
}

fn validate_committed_snapshot(
    value: i64,
    column: &str,
    artifact: &ArtifactRef,
) -> Result<(), SqliteError> {
    if value < 0 || value % Snapshot::SCALE != 0 {
        return Err(corrupt(
            artifact,
            format!("{column} {value} is not a nonnegative committed snapshot"),
        ));
    }
    Ok(())
}

fn nonnegative_count(
    row: &Row<'_>,
    index: usize,
    column: &str,
    artifact: &ArtifactRef,
) -> Result<u64, SqliteError> {
    let raw = integer(row, index, column, artifact)?;
    u64::try_from(raw)
        .map_err(|_| corrupt(artifact, format!("{column} must be nonnegative, got {raw}")))
}

fn value(
    row: &Row<'_>,
    index: usize,
    column: &str,
    artifact: &ArtifactRef,
) -> Result<Value, SqliteError> {
    row.get::<_, Value>(index)
        .map_err(|error| corrupt(artifact, format!("{column} failed to hydrate: {error}")))
}

fn integer(
    row: &Row<'_>,
    index: usize,
    column: &str,
    artifact: &ArtifactRef,
) -> Result<i64, SqliteError> {
    match value(row, index, column, artifact)? {
        Value::Integer(value) => Ok(value),
        other => Err(type_mismatch(artifact, column, "INTEGER", &other)),
    }
}

fn optional_integer(
    row: &Row<'_>,
    index: usize,
    column: &str,
    artifact: &ArtifactRef,
) -> Result<Option<i64>, SqliteError> {
    match value(row, index, column, artifact)? {
        Value::Null => Ok(None),
        Value::Integer(value) => Ok(Some(value)),
        other => Err(type_mismatch(artifact, column, "INTEGER or NULL", &other)),
    }
}

fn text(
    row: &Row<'_>,
    index: usize,
    column: &str,
    artifact: &ArtifactRef,
) -> Result<String, SqliteError> {
    match value(row, index, column, artifact)? {
        Value::Text(value) => Ok(value),
        other => Err(type_mismatch(artifact, column, "TEXT", &other)),
    }
}

fn optional_text(
    row: &Row<'_>,
    index: usize,
    column: &str,
    artifact: &ArtifactRef,
) -> Result<Option<String>, SqliteError> {
    match value(row, index, column, artifact)? {
        Value::Null => Ok(None),
        Value::Text(value) => Ok(Some(value)),
        other => Err(type_mismatch(artifact, column, "TEXT or NULL", &other)),
    }
}

fn blob(
    row: &Row<'_>,
    index: usize,
    column: &str,
    artifact: &ArtifactRef,
) -> Result<Vec<u8>, SqliteError> {
    match value(row, index, column, artifact)? {
        Value::Blob(value) => Ok(value),
        other => Err(type_mismatch(artifact, column, "BLOB", &other)),
    }
}

fn optional_blob(
    row: &Row<'_>,
    index: usize,
    column: &str,
    artifact: &ArtifactRef,
) -> Result<Option<Vec<u8>>, SqliteError> {
    match value(row, index, column, artifact)? {
        Value::Null => Ok(None),
        Value::Blob(value) => Ok(Some(value)),
        other => Err(type_mismatch(artifact, column, "BLOB or NULL", &other)),
    }
}

fn type_mismatch(
    artifact: &ArtifactRef,
    column: &str,
    expected: &str,
    actual: &Value,
) -> SqliteError {
    corrupt(
        artifact,
        format!("{column} must be {expected}, observed {actual:?}"),
    )
}

fn corrupt(artifact: &ArtifactRef, detail: impl Into<String>) -> SqliteError {
    SqliteError::IngestCheckpointCorrupt {
        artifact: artifact.clone(),
        detail: detail.into(),
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use hylla_model::{ConfidenceTier, Edge, EdgeFamily, IngestCount, Node, SnapshotWindow};
    use hylla_storage::{
        ArtifactMeta, EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, IngestCandidateApply,
        IngestFinalize, Storage, StorageError,
    };
    use rusqlite::types::Value;

    use super::*;

    const DIGEST_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DIGEST_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/checkpoint", "main").expect("artifact")
    }

    fn digest(token: char) -> IngestDigest {
        IngestDigest::new(token.to_string().repeat(64)).expect("test digest")
    }

    fn eligible_node(segment: &str, snapshot: Snapshot) -> Node {
        let mut node =
            hylla_test_support::fixtures::make_node(&artifact(), segment, snapshot.value());
        node.core.content = Some(format!("eligible content for {segment}"));
        node
    }

    fn embedding_write(node: &Node, vector: Vec<f32>) -> EmbeddingWrite {
        EmbeddingWrite {
            node_id: node.core.id.clone(),
            facet: EmbeddingFacet::Content,
            expected_version_start: node.version.version_start,
            expected_content_fingerprint: node.core.content_fingerprint(),
            outcome: EmbeddingOutcome::Embedded(vector),
        }
    }

    fn candidate_request(
        expected_base: Option<Snapshot>,
        candidate: Snapshot,
        nodes: Vec<Node>,
        embeddings: Vec<EmbeddingWrite>,
        request_digest: IngestDigest,
        write_digest: IngestDigest,
    ) -> IngestCandidateApply {
        IngestCandidateApply {
            position_request: hylla_storage::IngestPositionRequest {
                scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                release: None,
                git: hylla_storage::IngestGit::Gitless,
            },
            artifact: artifact(),
            expected_base,
            expected_mutation_epoch: 0,
            candidate,
            publication_mapping: None,
            request_digest,
            write_digest,
            changes: hylla_test_support::fixtures::make_changeset(
                Scope::Artifact(artifact()),
                nodes,
            ),
            retained_summary_invalidations: Vec::new(),
            embeddings,
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1, 2, 3],
        }
    }

    async fn resolve_candidate(
        storage: &SqliteStorage,
        mut request: IngestCandidateApply,
    ) -> IngestCandidateApply {
        let provenance = storage
            .ingest_producer_state(&request.artifact)
            .await
            .expect("producer state")
            .resolve(&request.position_request)
            .expect("resolve declared ingest position");
        request.changes.position = provenance.position;
        let axes = hylla_model::AxisWindows::open(provenance.position).expect("newborn axes");
        for node in &mut request.changes.nodes {
            if node.version.version_start == request.candidate {
                node.axes = axes;
            }
        }
        for edge in &mut request.changes.edges {
            if edge.version.version_start == request.candidate {
                edge.axes = axes;
            }
        }
        request
    }

    async fn assert_candidate_axes(storage: &SqliteStorage, request: &IngestCandidateApply) {
        let expected = hylla_model::AxisWindows::open(request.changes.position).unwrap();
        assert_ne!(
            request.candidate.value(),
            request.changes.position.snapshot.value()
        );
        for node in &request.changes.nodes {
            let persisted = storage
                .get_node(&Scope::Artifact(request.artifact.clone()), &node.core.id)
                .await
                .expect("persisted candidate node");
            assert_eq!(persisted.axes, expected);
            assert_eq!(persisted.version.version_start, request.candidate);
        }
        let page = storage
            .edges_page(
                hylla_model::EdgeQuery {
                    scope: Some(Scope::Artifact(request.artifact.clone())),
                    ..Default::default()
                },
                NonZeroU32::new(2).unwrap(),
                None,
            )
            .await
            .expect("persisted candidate edges");
        assert!(!page.truncated);
        assert_eq!(page.items.len(), request.changes.edges.len());
        assert!(!page.items.is_empty());
        for edge in &page.items {
            assert_eq!(edge.axes, expected);
            assert_eq!(edge.version.version_start, request.candidate);
        }
    }

    fn finalize_request(
        candidate: Snapshot,
        request_digest: IngestDigest,
        receipt: Vec<u8>,
    ) -> IngestFinalize {
        IngestFinalize {
            artifact: artifact(),
            candidate,
            publication_mapping: None,
            request_digest,
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: receipt,
            split_label: None,
            structural_only: false,
        }
    }

    fn at_epoch(mut request: IngestCandidateApply, epoch: u64) -> IngestCandidateApply {
        request.expected_mutation_epoch = epoch;
        request
    }

    /// Rows in `table`. The vector table is counted on a named column: the
    /// crate-wide rule for it, so no reader has to judge which counts are safe.
    async fn row_count(storage: &SqliteStorage, table: &str) -> i64 {
        let counted = if table == "node_embeddings" {
            "node_id"
        } else {
            "*"
        };
        let mut rows = storage
            .conn
            .query(&format!("SELECT COUNT({counted}) FROM {table}"), ())
            .await
            .expect("count query");
        rows.next()
            .await
            .expect("count row")
            .expect("count exists")
            .get(0)
            .expect("count")
    }

    async fn edit_windows(storage: &SqliteStorage, node_id: &str) -> Vec<(i64, Option<i64>)> {
        generation_windows(storage, "nodes", "edit_start", "edit_end", node_id).await
    }

    async fn vector_windows(storage: &SqliteStorage, node_id: &str) -> Vec<(i64, Option<i64>)> {
        generation_windows(
            storage,
            "node_embeddings",
            "version_start",
            "version_end",
            node_id,
        )
        .await
    }

    async fn generation_windows(
        storage: &SqliteStorage,
        table: &str,
        start: &str,
        end: &str,
        node_id: &str,
    ) -> Vec<(i64, Option<i64>)> {
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT {start}, {end} FROM {table}
                     WHERE scope_kind = 'artifact' AND artifact_id = ?1
                       AND branch = ?2 AND node_id = ?3
                     ORDER BY {start}"
                ),
                (
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    node_id,
                ),
            )
            .await
            .expect("window query");
        let mut windows = Vec::new();
        while let Some(row) = rows.next().await.expect("window row") {
            windows.push((
                row.get(0).expect("version_start"),
                row.get(1).expect("version_end"),
            ));
        }
        windows
    }

    async fn assert_node_axes(
        storage: &SqliteStorage,
        node_id: &str,
        expected: &[hylla_model::AxisWindows],
    ) {
        let mut rows = storage
            .conn
            .query(
                "SELECT version_start, version_end, git_start, git_end, snapshot_start, snapshot_end
                 FROM nodes WHERE scope_kind = 'artifact' AND artifact_id = ?1
                   AND branch = ?2 AND node_id = ?3 ORDER BY edit_start",
                (artifact().artifact_id.as_str(), artifact().branch.as_str(), node_id),
            )
            .await
            .expect("six-axis query");
        for axes in expected {
            let row = rows.next().await.unwrap().expect("expected generation");
            let endpoints = axes.endpoints();
            for (column, value) in [
                endpoints.version_start,
                endpoints.version_end,
                endpoints.git_start,
                endpoints.git_end,
                endpoints.snapshot_start,
                endpoints.snapshot_end,
            ]
            .into_iter()
            .enumerate()
            {
                assert_eq!(
                    row.get::<i64>(column).unwrap(),
                    value,
                    "axis column {column}"
                );
            }
        }
        assert!(
            rows.next().await.unwrap().is_none(),
            "unexpected generation"
        );
    }

    async fn insert_row(
        storage: &SqliteStorage,
        state: &str,
        payload_version: i64,
        receipt_seed: Vec<u8>,
        result_receipt: Option<Vec<u8>>,
    ) {
        let artifact = artifact();
        let provenance = hylla_storage::IngestProducerState::FreshScope
            .resolve(&hylla_storage::IngestPositionRequest {
                scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                release: None,
                git: hylla_storage::IngestGit::Gitless,
            })
            .expect("resolve hydration fixture provenance");
        // Read-only legacy hydration permits absent cleanup ownership.
        let payload = serde_json::to_string(&CheckpointPayload {
            provenance,
            date_ownership: None,
        })
        .expect("serialize hydration fixture provenance");
        storage
            .conn
            .execute(
                "INSERT INTO ingest_checkpoints (
                    artifact_id, branch, candidate_snapshot, base_snapshot,
                    request_digest, write_digest, state, payload_version,
                    receipt_seed, nodes_written, edges_written, windows_closed,
                    files_evicted, embeddings_written,
                    embeddings_rejected_over_cap, result_receipt, ingest_provenance
                ) VALUES (
                    ?1, ?2, 2000000, 1000000, ?3, ?4, ?5, ?6, ?7,
                    3, 4, 5, 6, 7, 8, ?8, ?9
                )",
                rusqlite::params_from_iter(vec![
                    Value::Text(artifact.artifact_id.to_string()),
                    Value::Text(artifact.branch.to_string()),
                    Value::Text(DIGEST_A.to_owned()),
                    Value::Text(DIGEST_B.to_owned()),
                    Value::Text(state.to_owned()),
                    Value::Integer(payload_version),
                    Value::Blob(receipt_seed),
                    result_receipt.map_or(Value::Null, Value::Blob),
                    Value::Text(payload),
                ]),
            )
            .await
            .expect("insert checkpoint");
    }

    /// A current store whose checkpoint table was since replaced by one that
    /// declares no constraint, so a test can store the malformed rows the
    /// declared table refuses and prove hydration refuses them too. Created
    /// after the schema step on purpose: that step rebuilds any table it finds
    /// to the declared shape, so a permissive table only survives one written
    /// behind its back.
    #[tokio::test]
    async fn replacement_due_schema_exists_on_fresh_and_reopened_store() {
        let dir = tempfile::tempdir().expect("fixture");
        let path = dir.path().join("corpus.db");
        for _ in 0..2 {
            let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
                .await
                .expect("open");
            storage.ensure_schema().await.expect("schema");
            storage.conn.with_conn(|conn| {
                let present: i64 = conn.query_row(
                    "SELECT count(name) FROM sqlite_master WHERE type='table' AND name='summary_replacements_due'",
                    [], |row| row.get(0),
                )?;
                assert_eq!(present, 1, "replacement obligations need durable storage");
                Ok(())
            }).await.expect("read schema");
        }
    }

    async fn permissive_storage() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch(
                "DROP TABLE ingest_checkpoints;
                 CREATE TABLE ingest_checkpoints (
                    artifact_id TEXT,
                    branch TEXT,
                    candidate_snapshot INTEGER,
                    base_snapshot INTEGER,
                    request_digest TEXT,
                    write_digest TEXT,
                    state TEXT,
                    payload_version INTEGER,
                    receipt_seed BLOB,
                    nodes_written INTEGER,
                    edges_written INTEGER,
                    windows_closed INTEGER,
                    files_evicted INTEGER,
                    embeddings_written INTEGER,
                    embeddings_rejected_over_cap INTEGER,
                    publication_mapping_present INTEGER DEFAULT 0,
                    publication_mapping_snapshot INTEGER,
                    publication_mapping_version INTEGER,
                    publication_mapping_scheme TEXT,
                    publication_mapping_label TEXT,
                    publication_mapping_git_hash TEXT,
                    result_receipt BLOB,
                    ingest_provenance TEXT,
                    uuid TEXT
                );",
            )
            .await
            .expect("permissive table");
        storage
    }

    async fn independent_vector_handles() -> (tempfile::TempDir, SqliteStorage, SqliteStorage) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("candidate-mapping-guard.db");
        let first = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("first handle");
        first
            .configure_embedding_dim(NonZeroU32::new(3).expect("dim"))
            .expect("configure first handle");
        first.ensure_schema().await.expect("schema");
        let second = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("second handle");
        (dir, first, second)
    }

    #[tokio::test]
    async fn replacement_due_apply_replay_and_abandon_preserve_accepted_summary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("replacement.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let c1 = Snapshot::committed(1).unwrap();
        let c2 = Snapshot::committed(2).unwrap();
        let mut node = eligible_node("retained", c1);
        node.enrichment = Some(hylla_model::Enrichment {
            summary: "accepted predecessor".into(),
            algo_provenance: "fixture@0.1.0".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
        });
        let content_vector = embedding_write(&node, vec![0.2, 0.3, 0.4]);
        let mut summary_vector = embedding_write(&node, vec![0.4, 0.3, 0.2]);
        summary_vector.facet = EmbeddingFacet::Summary;
        let baseline = resolve_candidate(
            &storage,
            candidate_request(
                None,
                c1,
                vec![node.clone()],
                vec![content_vector, summary_vector],
                digest('a'),
                digest('b'),
            ),
        )
        .await;
        node = baseline.changes.nodes[0].clone();
        storage.apply_ingest_candidate(baseline).await.unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c1, digest('a'), vec![1]))
            .await
            .unwrap();
        let node_id = node.core.id.clone();
        let uuid: String = storage
            .conn
            .with_conn(move |conn| {
                Ok(conn.query_row(
                    "SELECT uuid FROM nodes WHERE node_id=?1 AND edit_end IS NULL",
                    [node_id.as_str()],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap();
        let accepted_rows = database_dump(&storage).await;
        let mut request = candidate_request(Some(c1), c2, vec![], vec![], digest('c'), digest('d'));
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        request
            .retained_summary_invalidations
            .push(hylla_storage::RetainedSummaryInvalidation {
                node_id: node.core.id.clone(),
                expected_uuid: uuid,
                expected_version_start: c1,
                expected_content_fingerprint: node.core.content_fingerprint(),
            });
        let mut request = resolve_candidate(&storage, request).await;
        for fault in ["uuid", "fingerprint", "duplicate", "future", "rewritten"] {
            let mut invalid = request.clone();
            match fault {
                "uuid" => invalid.retained_summary_invalidations[0].expected_uuid = "wrong".into(),
                "fingerprint" => {
                    invalid.retained_summary_invalidations[0].expected_content_fingerprint =
                        eligible_node("other", c1).core.content_fingerprint()
                }
                "duplicate" => invalid
                    .retained_summary_invalidations
                    .push(invalid.retained_summary_invalidations[0].clone()),
                "future" => invalid.retained_summary_invalidations[0].expected_version_start = c2,
                "rewritten" => {
                    let mut rewritten = node.clone();
                    rewritten.version = SnapshotWindow::open(c2);
                    rewritten.axes =
                        hylla_model::AxisWindows::open(request.changes.position).unwrap();
                    invalid.changes.nodes.push(rewritten);
                }
                _ => unreachable!(),
            }
            let before = database_dump(&storage).await;
            let refused = storage.apply_ingest_candidate(invalid).await;
            assert!(
                matches!(&refused, Err(SqliteError::IngestCheckpointCorrupt { .. })),
                "expected retained-summary guard for {fault}, got {refused:?}"
            );
            assert_eq!(database_dump(&storage).await, before, "{fault}");
            storage
                .conn
                .with_conn(|conn| {
                    let due: i64 = conn.query_row(
                        "SELECT count(uuid) FROM summary_replacements_due",
                        [],
                        |row| row.get(0),
                    )?;
                    assert_eq!(due, 0, "refused candidate must roll back all due rows");
                    Ok(())
                })
                .await
                .unwrap();
            assert_eq!(
                storage
                    .get_node(&Scope::Artifact(artifact()), &node.core.id)
                    .await
                    .unwrap(),
                node
            );
        }
        storage.conn.execute_batch("CREATE TRIGGER refuse_due_checkpoint BEFORE INSERT ON ingest_checkpoints BEGIN SELECT RAISE(ABORT, 'due rollback control'); END;").await.unwrap();
        assert!(
            storage
                .apply_ingest_candidate(request.clone())
                .await
                .is_err()
        );
        storage
            .conn
            .with_conn(|conn| {
                let due: i64 = conn.query_row(
                    "SELECT count(uuid) FROM summary_replacements_due",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(due, 0, "checkpoint failure rolls back due insertion");
                Ok(())
            })
            .await
            .unwrap();
        storage
            .conn
            .execute_batch("DROP TRIGGER refuse_due_checkpoint")
            .await
            .unwrap();
        let applied = storage
            .apply_ingest_candidate(request.clone())
            .await
            .unwrap();
        assert!(applied.newly_applied);
        drop(storage);
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let replay = storage
            .apply_ingest_candidate(request.clone())
            .await
            .unwrap();
        assert!(!replay.newly_applied);
        let due_rows = database_dump(&storage).await;
        for table in ["nodes", "node_embeddings"] {
            assert_eq!(
                table_rows(&accepted_rows, table),
                table_rows(&due_rows, table),
                "{table}"
            );
        }
        storage
            .conn
            .with_conn(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT count(uuid) FROM summary_replacements_due",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(count, 1);
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_node(&Scope::Artifact(artifact()), &node.core.id)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        storage
            .abandon_ingest_candidate(&artifact(), c2)
            .await
            .unwrap();
        storage
            .conn
            .with_conn(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT count(uuid) FROM summary_replacements_due",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(count, 0);
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(
            storage
                .get_node(&Scope::Artifact(artifact()), &node.core.id)
                .await
                .unwrap()
                .enrichment,
            node.enrichment
        );
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        storage
            .apply_ingest_candidate(request.clone())
            .await
            .unwrap();
        storage
            .finalize_ingest_candidate(finalize_request(c2, digest('c'), vec![2]))
            .await
            .unwrap();
        let c3 = Snapshot::committed(3).unwrap();
        request.expected_base = Some(c2);
        request.candidate = c3;
        request.request_digest = digest('e');
        request.expected_mutation_epoch =
            storage.artifact_mutation_epoch(&artifact()).await.unwrap();
        let request = resolve_candidate(&storage, request).await;
        storage.apply_ingest_candidate(request).await.unwrap();
        storage
            .abandon_ingest_candidate(&artifact(), c3)
            .await
            .unwrap();
        storage.conn.with_conn(move |conn| {
            let due: Vec<i64> = conn.prepare("SELECT invalidated_at FROM summary_replacements_due ORDER BY invalidated_at")?
                .query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
            assert_eq!(due, vec![c2.value()], "abandon preserves earlier published obligations");
            Ok(())
        }).await.unwrap();
    }

    #[tokio::test]
    async fn vectorless_apply_is_head_last_and_finalize_replays_lost_ack() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(7).expect("candidate edit ordinal");
        let request_digest = digest('a');
        let node = eligible_node("vectorless", candidate);
        let child = eligible_node("vectorless-child", candidate);
        let mut request = candidate_request(
            None,
            candidate,
            vec![node.clone(), child.clone()],
            Vec::new(),
            request_digest.clone(),
            digest('b'),
        );
        request
            .changes
            .edges
            .push(contains_edge(&node, &child, candidate));
        let request = resolve_candidate(&storage, request).await;
        let position = request.changes.position;
        let provenance = storage
            .ingest_producer_state(&artifact())
            .await
            .expect("fresh producer state")
            .resolve(&request.position_request)
            .expect("first allocation");

        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .expect("apply candidate");
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.state, IngestCheckpointState::Applied);
        assert_eq!(applied.checkpoint.provenance, provenance);
        assert_candidate_axes(&storage, &request).await;
        assert_eq!(position.snapshot.value(), 1);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            hylla_storage::IngestProducerState::FreshScope
        );
        assert_eq!(
            storage
                .get_node(&Scope::Artifact(artifact()), &node.core.id)
                .await
                .expect("persisted candidate axes")
                .axes,
            hylla_model::AxisWindows::open(position).unwrap()
        );
        assert_eq!(
            applied.checkpoint.embedding_report,
            EmbeddingApplyReport::default()
        );
        assert!(matches!(
            storage.get_artifact(&artifact()).await,
            Err(SqliteError::ArtifactNotFound(_))
        ));
        assert_eq!(
            storage
                .get_node(&Scope::Artifact(artifact()), &node.core.id)
                .await
                .expect("candidate node")
                .version
                .version_start,
            candidate
        );

        let exact_replay = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .expect("exact request replay");
        assert!(!exact_replay.newly_applied);
        assert_eq!(exact_replay.checkpoint.provenance, provenance);

        // The retained winner owns the write digest, not the retry.
        let mut retry = request.clone();
        retry.write_digest = digest('c');
        let replay = Storage::apply_ingest_candidate(&storage, retry)
            .await
            .expect("replay applied");
        assert!(!replay.newly_applied);
        assert_eq!(replay.checkpoint.write_digest, digest('b'));

        let finalized = Storage::finalize_ingest_candidate(
            &storage,
            finalize_request(candidate, request_digest.clone(), vec![9, 8, 7]),
        )
        .await
        .expect("finalize");
        assert!(finalized.newly_finalized);
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .expect("published head")
                .latest_version,
            candidate
        );
        assert_eq!(row_count(&storage, "snapshot_versions").await, 0);
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2
        );

        // Simulate a lost success acknowledgement: a retry supplies different
        // local bytes but receives the exact retained first receipt.
        let lost_ack = Storage::finalize_ingest_candidate(
            &storage,
            finalize_request(candidate, request_digest, vec![4]),
        )
        .await
        .expect("lost-ack replay");
        assert!(!lost_ack.newly_finalized);
        assert_eq!(lost_ack.checkpoint.result_receipt, Some(vec![9, 8, 7]));
        assert_eq!(lost_ack.checkpoint.provenance, provenance);
        let published = storage.ingest_producer_state(&artifact()).await.unwrap();
        assert_eq!(
            published,
            hylla_storage::IngestProducerState::Published(provenance)
        );
        assert_eq!(
            published
                .resolve(&request.position_request)
                .unwrap()
                .position
                .snapshot
                .value(),
            2
        );
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2
        );
    }

    #[tokio::test]
    async fn publication_mapping_is_hydrated_and_exact_across_apply_and_finalize_replay() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(7).expect("candidate edit ordinal");
        let mapping = SnapshotVersion {
            snapshot: candidate,
            version: Some(ReleaseStamp::semver_bitpack(42)),
            label: Some("v1.2.3-rc.1".into()),
            git_hash: Some("deadbeef".into()),
        };
        let request_digest = digest('d');
        let mut request = candidate_request(
            None,
            candidate,
            vec![eligible_node("mapped", candidate)],
            Vec::new(),
            request_digest.clone(),
            digest('e'),
        );
        let child = eligible_node("mapped-child", candidate);
        let edge = contains_edge(&request.changes.nodes[0], &child, candidate);
        request.changes.edges.push(edge);
        request.changes.nodes.push(child);
        request.position_request.release = Some(42);
        request.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "deadbeef".into(),
            ordinal: 17,
        };
        request.publication_mapping = Some(mapping.clone());
        let request = resolve_candidate(&storage, request).await;
        let expected_axes = hylla_model::AxisWindows::open(request.changes.position).unwrap();
        let expected_provenance = storage
            .ingest_producer_state(&artifact())
            .await
            .unwrap()
            .resolve(&request.position_request)
            .unwrap();

        let applied = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("apply mapped candidate");
        assert_eq!(applied.checkpoint.provenance, expected_provenance);
        assert_candidate_axes(&storage, &request).await;
        assert_eq!(
            storage
                .get_node(
                    &Scope::Artifact(artifact()),
                    &request.changes.nodes[0].core.id
                )
                .await
                .unwrap()
                .axes,
            expected_axes
        );
        assert_eq!(
            applied.checkpoint.publication_mapping,
            Some(mapping.clone())
        );
        assert_eq!(
            storage
                .ingest_checkpoint(&artifact())
                .await
                .expect("hydrate")
                .expect("checkpoint")
                .publication_mapping,
            Some(mapping.clone())
        );
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            1
        );
        assert_eq!(row_count(&storage, "snapshot_versions").await, 0);

        let mut changed_apply_intent = request.clone();
        changed_apply_intent.publication_mapping = None;
        assert!(matches!(
            Storage::apply_ingest_candidate(&storage, changed_apply_intent).await,
            Err(StorageError::IngestDigestConflict { .. })
        ));
        let exact_replay = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("exact apply replay");
        assert!(!exact_replay.newly_applied);

        let mut changed_finalize =
            finalize_request(candidate, request_digest.clone(), vec![9, 8, 7]);
        changed_finalize.publication_mapping = None;
        assert!(matches!(
            Storage::finalize_ingest_candidate(&storage, changed_finalize).await,
            Err(StorageError::IngestDigestConflict { .. })
        ));

        let mut finalize = finalize_request(candidate, request_digest.clone(), vec![9, 8, 7]);
        finalize.publication_mapping = Some(mapping.clone());
        let finalized = storage
            .finalize_ingest_candidate(finalize)
            .await
            .expect("finalize mapped candidate");
        assert!(finalized.newly_finalized);
        assert_eq!(
            finalized.checkpoint.publication_mapping,
            Some(mapping.clone())
        );
        assert_eq!(row_count(&storage, "snapshot_versions").await, 1);
        assert_eq!(
            storage.snapshot_versions(&artifact()).await.unwrap(),
            vec![mapping.clone()]
        );
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2
        );

        let mut lost_ack = finalize_request(candidate, request_digest, vec![4]);
        lost_ack.publication_mapping = Some(mapping.clone());
        let replay = storage
            .finalize_ingest_candidate(lost_ack)
            .await
            .expect("exact finalized replay");
        assert!(!replay.newly_finalized);
        assert_eq!(replay.checkpoint.publication_mapping, Some(mapping));
        assert_eq!(replay.checkpoint.result_receipt, Some(vec![9, 8, 7]));
        assert_eq!(row_count(&storage, "snapshot_versions").await, 1);
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2,
            "finalized replay is read-only"
        );
        assert_eq!(replay.checkpoint.provenance, expected_provenance);
        let published = storage.ingest_producer_state(&artifact()).await.unwrap();
        assert_eq!(
            published,
            hylla_storage::IngestProducerState::Published(expected_provenance)
        );
        assert_eq!(
            published
                .resolve(&request.position_request)
                .unwrap()
                .position
                .snapshot
                .value(),
            2
        );
    }

    /// A candidate whose commit hash an earlier snapshot already holds rolls
    /// back whole: no node, no checkpoint change, no epoch advance. Left to
    /// finalize, the rows would land first and the checkpoint stick `Applied`.
    #[tokio::test]
    async fn candidate_reusing_a_published_commit_hash_writes_nothing() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let mapping = |snapshot, hash: &str| SnapshotVersion {
            snapshot,
            version: Some(ReleaseStamp::git_ordinal(1)),
            label: None,
            git_hash: Some(hash.into()),
        };
        let mut first = candidate_request(
            None,
            c1,
            vec![eligible_node("first", c1)],
            Vec::new(),
            digest('1'),
            digest('2'),
        );
        first.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "deadbeef".into(),
            ordinal: 1,
        };
        first.publication_mapping = Some(mapping(c1, "deadbeef"));
        let first = resolve_candidate(&storage, first).await;
        storage
            .apply_ingest_candidate(first)
            .await
            .expect("apply c1");
        let mut finalize = finalize_request(c1, digest('1'), vec![9]);
        finalize.publication_mapping = Some(mapping(c1, "deadbeef"));
        storage
            .finalize_ingest_candidate(finalize)
            .await
            .expect("finalize c1");
        let nodes_before = row_count(&storage, "nodes").await;
        let checkpoint_before = storage.ingest_checkpoint(&artifact()).await.unwrap();

        let mut second = at_epoch(
            candidate_request(
                Some(c1),
                c2,
                vec![eligible_node("second", c2)],
                Vec::new(),
                digest('3'),
                digest('4'),
            ),
            2,
        );
        second.expected_mutation_epoch = epoch_of(&storage, &artifact()).await;
        second.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "deadbeef".into(),
            ordinal: 1,
        };
        second.publication_mapping = Some(mapping(c2, "deadbeef"));
        let mut second = resolve_candidate(&storage, second).await;
        let before = database_dump(&storage).await;
        let refused = Storage::apply_ingest_candidate(&storage, second.clone()).await;
        assert!(
            matches!(
                &refused,
                Err(StorageError::DuplicateGitHash {
                    git_hash,
                    existing_snapshot,
                    ..
                }) if git_hash == "deadbeef" && *existing_snapshot == c1.value()
            ),
            "expected reused-hash refusal, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(row_count(&storage, "nodes").await, nodes_before);
        assert_eq!(
            storage.ingest_checkpoint(&artifact()).await.unwrap(),
            checkpoint_before
        );
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2
        );

        // Control: a hash no snapshot holds applies.
        second.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "cafef00d".into(),
            ordinal: 2,
        };
        second.publication_mapping = Some(SnapshotVersion {
            version: Some(ReleaseStamp::git_ordinal(2)),
            ..mapping(c2, "cafef00d")
        });
        let second = resolve_candidate(&storage, second).await;
        storage
            .apply_ingest_candidate(second)
            .await
            .expect("a new commit applies");
    }

    #[tokio::test]
    async fn differing_mapping_conflict_leaves_applied_checkpoint_epoch_and_head_unchanged() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(1).expect("c1");
        let mapping = SnapshotVersion {
            snapshot: candidate,
            version: Some(ReleaseStamp::semver_bitpack(42)),
            label: Some("expected".into()),
            git_hash: Some("expected-hash".into()),
        };
        let request_digest = digest('1');
        let mut request = candidate_request(
            None,
            candidate,
            vec![eligible_node("mapping-conflict", candidate)],
            Vec::new(),
            request_digest.clone(),
            digest('2'),
        );
        request.position_request.release = Some(42);
        request.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "expected-hash".into(),
            ordinal: 1,
        };
        request.publication_mapping = Some(mapping.clone());
        let request = resolve_candidate(&storage, request).await;
        storage
            .apply_ingest_candidate(request)
            .await
            .expect("apply mapped candidate");

        storage
            .conn
            .execute(
                "INSERT INTO snapshot_versions
                    (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                 VALUES (?1, ?2, ?3, 99, 'semver_bitpack', 'different', 'other-hash')",
                (
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    candidate.value(),
                ),
            )
            .await
            .expect("seed conflicting retained mapping");

        let mut finalize = finalize_request(candidate, request_digest, vec![9]);
        finalize.publication_mapping = Some(mapping);
        let before = database_dump(&storage).await;
        let refused = Storage::finalize_ingest_candidate(&storage, finalize).await;
        assert!(
            matches!(
                &refused,
                Err(StorageError::SnapshotVersionConflict {
                    snapshot,
                    ..
                }) if *snapshot == candidate.value()
            ),
            "expected conflicting mapping refusal, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, before);
        let checkpoint = storage
            .ingest_checkpoint(&artifact())
            .await
            .unwrap()
            .expect("applied checkpoint retained");
        assert_eq!(checkpoint.state, IngestCheckpointState::Applied);
        assert_eq!(checkpoint.result_receipt, None);
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            1
        );
        assert_eq!(row_count(&storage, "snapshot_versions").await, 1);
        assert!(matches!(
            storage.get_artifact(&artifact()).await,
            Err(SqliteError::ArtifactNotFound(_))
        ));
    }

    #[tokio::test]
    async fn strict_head_drift_rolls_mapping_receipt_and_epoch_back_together() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let base = Snapshot::committed(1).expect("base");
        let candidate = Snapshot::committed(2).expect("candidate");
        let drift = Snapshot::committed(3).expect("drift");
        let baseline_mapping = SnapshotVersion {
            snapshot: base,
            version: Some(ReleaseStamp::git_ordinal(1)),
            label: Some("baseline".into()),
            git_hash: Some("baseline-hash".into()),
        };
        let baseline_digest = digest('1');
        let mut baseline_request = candidate_request(
            None,
            base,
            vec![eligible_node("baseline", base)],
            Vec::new(),
            baseline_digest.clone(),
            digest('2'),
        );
        baseline_request.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "baseline-hash".into(),
            ordinal: 1,
        };
        baseline_request.publication_mapping = Some(baseline_mapping.clone());
        let baseline_request = resolve_candidate(&storage, baseline_request).await;
        storage
            .apply_ingest_candidate(baseline_request)
            .await
            .expect("apply git-bearing baseline");
        let mut baseline_finalize = finalize_request(base, baseline_digest, vec![1]);
        baseline_finalize.publication_mapping = Some(baseline_mapping);
        storage
            .finalize_ingest_candidate(baseline_finalize)
            .await
            .expect("publish git-bearing baseline");
        let baseline_epoch = epoch_of(&storage, &artifact()).await;
        let published = storage.ingest_producer_state(&artifact()).await.unwrap();
        assert!(matches!(
            &published,
            hylla_storage::IngestProducerState::Published(_)
        ));
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            base
        );
        let mapping = SnapshotVersion {
            snapshot: candidate,
            version: Some(ReleaseStamp::git_ordinal(2)),
            label: Some("candidate".into()),
            git_hash: Some("candidate-hash".into()),
        };
        let request_digest = digest('3');
        let mut request = at_epoch(
            candidate_request(
                Some(base),
                candidate,
                vec![eligible_node("strict-head", candidate)],
                Vec::new(),
                request_digest.clone(),
                digest('4'),
            ),
            baseline_epoch,
        );
        request.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "candidate-hash".into(),
            ordinal: 2,
        };
        request.publication_mapping = Some(mapping.clone());
        let request = resolve_candidate(&storage, request).await;
        let applied = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("accepted candidate before injected late head drift");
        assert!(applied.newly_applied);
        assert_eq!(
            applied.checkpoint.provenance.position,
            request.changes.position
        );
        assert_eq!(
            applied.checkpoint.publication_mapping,
            Some(mapping.clone())
        );
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            published
        );
        let applied_epoch = epoch_of(&storage, &artifact()).await;
        assert_eq!(applied_epoch, baseline_epoch + 1);
        let applied_rows = database_dump(&storage).await;
        let mappings = storage.snapshot_versions(&artifact()).await.unwrap();

        storage
            .conn
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER drift_head_after_mapping
                 AFTER INSERT ON snapshot_versions
                 BEGIN
                     UPDATE artifacts SET latest_version = {}
                     WHERE artifact_id = '{}' AND branch = '{}';
                 END",
                drift.value(),
                artifact().artifact_id.as_str(),
                artifact().branch.as_str(),
            ))
            .await
            .expect("install deterministic late head drift");

        let mut finalize = finalize_request(candidate, request_digest, vec![9, 8, 7]);
        finalize.publication_mapping = Some(mapping);
        let refused = Storage::finalize_ingest_candidate(&storage, finalize).await;
        assert!(
            matches!(
                &refused,
                Err(StorageError::IngestHeadDrift {
                    expected: Some(expected),
                    actual: Some(actual),
                    ..
                }) if *expected == base.value() && *actual == base.value()
            ),
            "expected late head CAS refusal, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, applied_rows);
        assert_eq!(
            storage.snapshot_versions(&artifact()).await.unwrap(),
            mappings
        );
        assert_eq!(epoch_of(&storage, &artifact()).await, applied_epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            published
        );
        assert_eq!(
            storage.ingest_checkpoint(&artifact()).await.unwrap(),
            Some(applied.checkpoint)
        );
        let checkpoint = storage
            .ingest_checkpoint(&artifact())
            .await
            .unwrap()
            .expect("applied checkpoint retained");
        assert_eq!(checkpoint.state, IngestCheckpointState::Applied);
        assert_eq!(checkpoint.result_receipt, None);
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            base,
            "triggered drift belongs to the rolled-back finalize transaction"
        );
    }

    #[tokio::test]
    async fn next_candidate_cannot_begin_until_publication_mapping_precedes_finalized_state() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let first = Snapshot::committed(1).expect("c1");
        let second = Snapshot::committed(2).expect("c2");
        let first_digest = digest('5');
        let mapping = SnapshotVersion {
            snapshot: first,
            version: Some(ReleaseStamp::semver_bitpack(1)),
            label: Some("first".into()),
            git_hash: Some("first-hash".into()),
        };
        let mut first_request = candidate_request(
            None,
            first,
            vec![eligible_node("first", first)],
            Vec::new(),
            first_digest.clone(),
            digest('6'),
        );
        first_request.position_request.release = Some(1);
        first_request.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "first-hash".into(),
            ordinal: 1,
        };
        first_request.publication_mapping = Some(mapping.clone());
        let first_request = resolve_candidate(&storage, first_request).await;
        storage
            .apply_ingest_candidate(first_request)
            .await
            .expect("apply first");

        let mut early = at_epoch(
            candidate_request(
                Some(first),
                second,
                vec![eligible_node("too-early", second)],
                Vec::new(),
                digest('7'),
                digest('8'),
            ),
            epoch_of(&storage, &artifact()).await,
        );
        early.position_request.release = Some(2);
        early.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "second-hash".into(),
            ordinal: 2,
        };
        let early = resolve_candidate(&storage, early).await;
        let before = database_dump(&storage).await;
        let refused = Storage::apply_ingest_candidate(&storage, early).await;
        assert!(
            matches!(&refused, Err(StorageError::IngestInProgress { .. })),
            "expected unpublished candidate refusal, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(row_count(&storage, "snapshot_versions").await, 0);

        storage
            .conn
            .execute_batch(
                "CREATE TEMP TRIGGER require_mapping_before_finalized
                 BEFORE UPDATE OF state ON ingest_checkpoints
                 WHEN NEW.state = 'finalized' AND NOT EXISTS (
                     SELECT 1 FROM snapshot_versions
                     WHERE artifact_id = NEW.artifact_id
                       AND branch = NEW.branch
                       AND snapshot = NEW.candidate_snapshot
                 )
                 BEGIN
                     SELECT RAISE(ABORT, 'mapping must precede finalized checkpoint');
                 END",
            )
            .await
            .expect("install ordering assertion");
        let mut finalize = finalize_request(first, first_digest, vec![1]);
        finalize.publication_mapping = Some(mapping.clone());
        storage
            .finalize_ingest_candidate(finalize)
            .await
            .expect("mapping exists before terminal state");
        assert_eq!(
            storage.snapshot_versions(&artifact()).await.unwrap(),
            vec![mapping]
        );

        let mut next_request = at_epoch(
            candidate_request(
                Some(first),
                second,
                vec![eligible_node("second", second)],
                Vec::new(),
                digest('9'),
                digest('a'),
            ),
            epoch_of(&storage, &artifact()).await,
        );
        next_request.position_request.release = Some(2);
        next_request.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "second-hash".into(),
            ordinal: 2,
        };
        let next_request = resolve_candidate(&storage, next_request).await;
        let next = storage
            .apply_ingest_candidate(next_request)
            .await
            .expect("next candidate begins only after atomic publication");
        assert!(next.newly_applied);
    }

    #[tokio::test]
    async fn finalized_mapping_replay_fails_loud_when_mapping_is_missing_or_corrupt() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(1).expect("candidate");
        let request_digest = digest('b');
        let mapping = SnapshotVersion {
            snapshot: candidate,
            version: Some(ReleaseStamp::semver_bitpack(42)),
            label: Some("v1".into()),
            git_hash: Some("final-hash".into()),
        };
        let mut request = candidate_request(
            None,
            candidate,
            vec![eligible_node("finalized-integrity", candidate)],
            Vec::new(),
            request_digest.clone(),
            digest('c'),
        );
        request.position_request.release = Some(42);
        request.position_request.git = hylla_storage::IngestGit::Tip {
            hash: "final-hash".into(),
            ordinal: 1,
        };
        request.publication_mapping = Some(mapping.clone());
        let request = resolve_candidate(&storage, request).await;
        storage
            .apply_ingest_candidate(request)
            .await
            .expect("apply");
        let mut finalize = finalize_request(candidate, request_digest.clone(), vec![9]);
        finalize.publication_mapping = Some(mapping.clone());
        storage
            .finalize_ingest_candidate(finalize)
            .await
            .expect("finalize");
        let epoch = storage.artifact_mutation_epoch(&artifact()).await.unwrap();

        storage
            .conn
            .execute(
                "DELETE FROM snapshot_versions
                 WHERE artifact_id = ?1 AND branch = ?2 AND snapshot = ?3",
                (
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    candidate.value(),
                ),
            )
            .await
            .expect("remove finalized mapping");
        let mut replay = finalize_request(candidate, request_digest.clone(), vec![1]);
        replay.publication_mapping = Some(mapping.clone());
        let before = database_dump(&storage).await;
        let refused = Storage::finalize_ingest_candidate(&storage, replay).await;
        assert!(
            matches!(&refused, Err(StorageError::SnapshotVersionConflict { .. })),
            "expected missing mapping refusal, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(row_count(&storage, "snapshot_versions").await, 0);
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            epoch
        );

        storage
            .conn
            .execute(
                "INSERT INTO snapshot_versions
                    (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                 VALUES (?1, ?2, ?3, 42, NULL, 'v1', 'final-hash')",
                (
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    candidate.value(),
                ),
            )
            .await
            .expect("seed corrupt finalized mapping");
        let mut corrupt_replay = finalize_request(candidate, request_digest, vec![2]);
        corrupt_replay.publication_mapping = Some(mapping);
        let before = database_dump(&storage).await;
        let refused = Storage::finalize_ingest_candidate(&storage, corrupt_replay).await;
        assert!(
            matches!(
                &refused,
                Err(StorageError::SnapshotVersionSchemeMissing { .. })
            ),
            "expected corrupt mapping refusal, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            epoch
        );
        assert_eq!(
            storage
                .ingest_checkpoint(&artifact())
                .await
                .unwrap()
                .expect("finalized checkpoint")
                .result_receipt,
            Some(vec![9])
        );
    }

    #[tokio::test]
    async fn configured_vector_candidate_commits_structure_vector_and_checkpoint_atomically() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(3).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(7).expect("candidate edit ordinal");
        let node = eligible_node("embedded", candidate);
        let child = eligible_node("embedded-child", candidate);
        let request_digest = digest('d');
        let mut request = candidate_request(
            None,
            candidate,
            vec![node.clone(), child.clone()],
            vec![embedding_write(&node, vec![1.0, 0.0, 0.0])],
            request_digest.clone(),
            digest('e'),
        );
        request
            .changes
            .edges
            .push(contains_edge(&node, &child, candidate));
        let request = resolve_candidate(&storage, request).await;
        let expected_axes = hylla_model::AxisWindows::open(request.changes.position).unwrap();

        let applied = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("apply");
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.apply_report.nodes_written, 2);
        assert_eq!(applied.checkpoint.apply_report.edges_written, 1);
        assert_candidate_axes(&storage, &request).await;
        assert_eq!(applied.checkpoint.embedding_report.embedded, 1);
        assert_eq!(
            storage
                .get_node(&Scope::Artifact(artifact()), &node.core.id)
                .await
                .unwrap()
                .axes,
            expected_axes
        );
        let provenance = storage
            .ingest_producer_state(&artifact())
            .await
            .unwrap()
            .resolve(&request.position_request)
            .unwrap();
        assert_eq!(applied.checkpoint.provenance, provenance);
        assert_eq!(row_count(&storage, "nodes").await, 2);
        assert_eq!(row_count(&storage, "node_embeddings").await, 1);
        assert!(matches!(
            storage.get_artifact(&artifact()).await,
            Err(SqliteError::ArtifactNotFound(_))
        ));

        let exact_replay = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("exact vector request replay");
        assert!(!exact_replay.newly_applied);
        assert_eq!(exact_replay.checkpoint.provenance, provenance);

        // The retained winner takes precedence over invalid new provider output.
        let mut retry = request.clone();
        retry.write_digest = digest('f');
        retry.embeddings[0].outcome = EmbeddingOutcome::Embedded(vec![1.0]);
        let replay = storage
            .apply_ingest_candidate(retry)
            .await
            .expect("first-winner replay");
        assert!(!replay.newly_applied);
        assert_eq!(replay.checkpoint.write_digest, digest('e'));
        assert_eq!(row_count(&storage, "node_embeddings").await, 1);
        storage
            .finalize_ingest_candidate(finalize_request(candidate, request_digest, vec![9]))
            .await
            .expect("publish vector candidate");
        let published = storage.ingest_producer_state(&artifact()).await.unwrap();
        assert_eq!(
            published,
            hylla_storage::IngestProducerState::Published(provenance)
        );
        assert_eq!(
            published
                .resolve(&request.position_request)
                .unwrap()
                .position
                .snapshot
                .value(),
            2
        );
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2
        );
    }

    #[tokio::test]
    async fn legacy_mapping_rows_guard_candidate_apply_without_effects() {
        let working = Snapshot::working(1, 1).expect("working snapshot").value();
        let committed = Snapshot::committed(1).expect("committed snapshot").value();
        for (snapshot, rejects) in [
            (-1, true),
            (working, true),
            (0, false),
            (Snapshot::SCALE - 1, false),
            (committed, false),
        ] {
            let (_dir, first, second) = independent_vector_handles().await;
            second
                .conn
                .execute(
                    "INSERT INTO snapshot_versions
                        (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                     VALUES (?1, ?2, ?3, NULL, NULL, NULL, NULL)",
                    (
                        artifact().artifact_id.as_str(),
                        artifact().branch.as_str(),
                        snapshot,
                    ),
                )
                .await
                .expect("seed legacy mapping row through independent handle");

            let candidate = Snapshot::committed(2).expect("candidate");
            let node = eligible_node("candidate", candidate);
            let request = candidate_request(
                None,
                candidate,
                vec![node.clone()],
                vec![embedding_write(&node, vec![1.0, 0.0, 0.0])],
                digest('a'),
                digest('b'),
            );
            let result = Storage::apply_ingest_candidate(&first, request).await;

            if rejects {
                assert!(matches!(
                    result,
                    Err(StorageError::SnapshotVersionNotCommitted {
                        artifact: ref rejected_artifact,
                        snapshot: rejected_snapshot,
                    }) if rejected_artifact == &artifact() && rejected_snapshot == snapshot
                ));
                assert_eq!(row_count(&first, "nodes").await, 0);
                assert_eq!(row_count(&first, "node_embeddings").await, 0);
                assert_eq!(row_count(&first, "ingest_checkpoints").await, 0);
                assert_eq!(first.artifact_mutation_epoch(&artifact()).await.unwrap(), 0);
                assert_eq!(row_count(&first, "snapshot_versions").await, 1);
            } else {
                assert!(matches!(
                    result,
                    Err(StorageError::IngestUnpublishedStateDrift { actual_max, .. })
                        if actual_max == snapshot
                ));
                assert_eq!(row_count(&first, "nodes").await, 0);
                assert_eq!(row_count(&first, "node_embeddings").await, 0);
                assert_eq!(row_count(&first, "ingest_checkpoints").await, 0);
                assert_eq!(first.artifact_mutation_epoch(&artifact()).await.unwrap(), 0);
            }
        }
    }

    #[tokio::test]
    async fn older_finalized_checkpoint_replaces_only_from_exact_current_base() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let first_digest = digest('0');
        let first_request = resolve_candidate(
            &storage,
            candidate_request(
                None,
                c1,
                vec![eligible_node("first", c1)],
                Vec::new(),
                first_digest.clone(),
                digest('1'),
            ),
        )
        .await;
        storage
            .apply_ingest_candidate(first_request)
            .await
            .expect("apply c1");
        storage
            .finalize_ingest_candidate(finalize_request(c1, first_digest, vec![1]))
            .await
            .expect("finalize c1");

        let second_digest = digest('2');
        let baseline_epoch = epoch_of(&storage, &artifact()).await;
        let wrong_base = resolve_candidate(
            &storage,
            at_epoch(
                candidate_request(
                    None,
                    c2,
                    vec![eligible_node("wrong-base", c2)],
                    Vec::new(),
                    second_digest.clone(),
                    digest('3'),
                ),
                baseline_epoch,
            ),
        )
        .await;
        let before = database_dump(&storage).await;
        let refused = Storage::apply_ingest_candidate(&storage, wrong_base).await;
        assert!(
            matches!(
                &refused,
                Err(StorageError::IngestHeadDrift {
                    expected: None,
                    actual: Some(actual),
                    ..
                }) if *actual == c1.value()
            ),
            "expected exact-base refusal, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, before);
        let retained = storage
            .ingest_checkpoint(&artifact())
            .await
            .expect("checkpoint")
            .expect("retained c1");
        assert_eq!(retained.candidate_snapshot, c1);
        assert_eq!(retained.state, IngestCheckpointState::Finalized);

        let second_request = resolve_candidate(
            &storage,
            at_epoch(
                candidate_request(
                    Some(c1),
                    c2,
                    vec![eligible_node("second", c2)],
                    Vec::new(),
                    second_digest,
                    digest('4'),
                ),
                epoch_of(&storage, &artifact()).await,
            ),
        )
        .await;
        let applied = storage
            .apply_ingest_candidate(second_request)
            .await
            .expect("replace from exact base");
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.candidate_snapshot, c2);
        assert_eq!(applied.checkpoint.base_snapshot, Some(c1));
        assert_eq!(applied.checkpoint.state, IngestCheckpointState::Applied);
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .expect("head remains c1 until c2 finalize")
                .latest_version,
            c1
        );
    }

    #[tokio::test]
    async fn late_vector_failure_rolls_back_structure_vector_and_checkpoint() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(2).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(1).expect("c1");
        let first = eligible_node("first", candidate);
        let second = eligible_node("second", candidate);
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER fail_second_candidate_vector
                 BEFORE INSERT ON node_embeddings
                 WHEN NEW.node_id = '{}' AND EXISTS (
                     SELECT 1 FROM node_embeddings WHERE node_id = '{}'
                 )
                 BEGIN
                     SELECT RAISE(ABORT, 'late candidate vector failure');
                 END",
                second.core.id.as_str(),
                first.core.id.as_str(),
            ))
            .await
            .expect("install trigger");

        let request = resolve_candidate(
            &storage,
            candidate_request(
                None,
                candidate,
                vec![first.clone(), second.clone()],
                vec![
                    embedding_write(&first, vec![1.0, 0.0]),
                    embedding_write(&second, vec![0.0, 1.0]),
                ],
                digest('1'),
                digest('2'),
            ),
        )
        .await;
        let before = database_dump(&storage).await;
        assert_eq!(before.len(), 10, "all rollback tables must be present");
        let producer = storage.ingest_producer_state(&artifact()).await.unwrap();
        let epoch = epoch_of(&storage, &artifact()).await;
        let error = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect_err("late vector failure");
        assert!(
            error.to_string().contains("late candidate vector failure"),
            "unexpected candidate failure: {error:#}"
        );
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
        assert_eq!(row_count(&storage, "nodes").await, 0);
        assert_eq!(row_count(&storage, "node_embeddings").await, 0);
        assert!(
            storage
                .ingest_checkpoint(&artifact())
                .await
                .expect("checkpoint read")
                .is_none()
        );
        storage
            .conn
            .execute_batch("DROP TRIGGER fail_second_candidate_vector")
            .await
            .expect("remove vector failure");
        let accepted = storage
            .apply_ingest_candidate(request.clone())
            .await
            .unwrap();
        assert!(accepted.newly_applied);
        assert_eq!(row_count(&storage, "nodes").await, 2);
        assert_eq!(row_count(&storage, "node_embeddings").await, 2);
        assert_eq!(
            accepted.checkpoint.provenance.position,
            request.changes.position
        );
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch + 1);
    }

    /// A re-ingest whose only change is a file that left the ingest writes no
    /// row, yet must still close that file's rows and vectors at its own
    /// candidate snapshot.
    #[tokio::test]
    async fn an_eviction_only_candidate_closes_the_file_at_its_candidate() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(2).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(7).expect("c1");
        let c2 = Snapshot::committed(19).expect("c2");
        let mut prior = eligible_node("gone", c1);
        prior.core.locator = Some(hylla_model::Locator {
            file_path: "src/gone.rs".into(),
            start_byte: 0,
            end_byte: 1,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 1,
            region_hash: hylla_model::HashHex::parse("1111111111111111").unwrap(),
            file_raw_hash: hylla_model::HashHex::parse("2222222222222222").unwrap(),
            file_norm_hash: hylla_model::HashHex::parse("3333333333333333").unwrap(),
        });
        let first = digest('a');
        let baseline = resolve_candidate(
            &storage,
            candidate_request(
                None,
                c1,
                vec![prior.clone()],
                vec![embedding_write(&prior, vec![1.0, 0.0])],
                first.clone(),
                digest('b'),
            ),
        )
        .await;
        assert_eq!(baseline.changes.position.snapshot.value(), 1);
        assert_ne!(baseline.changes.position.snapshot.value(), c1.value());
        let retained_axes = baseline.changes.nodes[0].axes;
        storage
            .apply_ingest_candidate(baseline)
            .await
            .expect("apply c1");
        storage
            .finalize_ingest_candidate(finalize_request(c1, first, vec![1]))
            .await
            .expect("publish c1");

        let mut eviction = at_epoch(
            candidate_request(
                Some(c1),
                c2,
                Vec::new(),
                Vec::new(),
                digest('c'),
                digest('d'),
            ),
            2,
        );
        eviction = resolve_candidate(&storage, eviction).await;
        assert_eq!(eviction.changes.position.snapshot.value(), 2);
        assert_ne!(eviction.changes.position.snapshot.value(), c2.value());
        assert!(eviction.changes.nodes.is_empty());
        let closed_axes = retained_axes
            .close(eviction.changes.position, false)
            .unwrap();
        eviction
            .changes
            .evict_file_paths
            .push(prior.core.locator.as_ref().unwrap().file_path.clone());
        storage
            .apply_ingest_candidate(eviction)
            .await
            .expect("an eviction-only candidate applies");
        assert_eq!(
            edit_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value()))],
            "structural edit window closes at the candidate"
        );
        assert_eq!(
            vector_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value()))],
            "vector generation closes at the candidate"
        );
        assert_node_axes(&storage, prior.core.id.as_str(), &[closed_axes]).await;
    }

    /// The candidate route's re-version close: a candidate restating a node
    /// with new content closes its prior window, and the candidate's sweep
    /// closes that window's vector at the candidate. No eviction plan covers
    /// this close, so only the sweep can retire the vector.
    #[tokio::test]
    async fn a_reversioning_candidate_closes_the_prior_generation_vector() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(2).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(7).expect("c1");
        let c2 = Snapshot::committed(19).expect("c2");
        let prior = eligible_node("changed", c1);
        let first = digest('a');
        let baseline = resolve_candidate(
            &storage,
            candidate_request(
                None,
                c1,
                vec![prior.clone()],
                vec![embedding_write(&prior, vec![1.0, 0.0])],
                first.clone(),
                digest('b'),
            ),
        )
        .await;
        assert_eq!(baseline.changes.position.snapshot.value(), 1);
        assert_ne!(baseline.changes.position.snapshot.value(), c1.value());
        let retained_axes = baseline.changes.nodes[0].axes;
        storage
            .apply_ingest_candidate(baseline)
            .await
            .expect("apply c1");
        storage
            .finalize_ingest_candidate(finalize_request(c1, first, vec![1]))
            .await
            .expect("publish c1");

        let mut next = eligible_node("changed", c2);
        next.core.content = Some("changed content for c2".into());
        let request = resolve_candidate(
            &storage,
            at_epoch(
                candidate_request(
                    Some(c1),
                    c2,
                    vec![next],
                    Vec::new(),
                    digest('c'),
                    digest('d'),
                ),
                2,
            ),
        )
        .await;
        assert_eq!(request.changes.position.snapshot.value(), 2);
        assert_ne!(request.changes.position.snapshot.value(), c2.value());
        assert_eq!(request.changes.nodes.len(), 1);
        let closed_axes = retained_axes
            .close(request.changes.position, false)
            .unwrap();
        let newborn_axes = request.changes.nodes[0].axes;
        storage
            .apply_ingest_candidate(request)
            .await
            .expect("a re-versioning candidate applies");
        assert_eq!(
            edit_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value())), (c2.value(), None)],
            "nodes: the candidate re-versioned the node"
        );
        assert_eq!(
            vector_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value()))],
            "node_embeddings: the candidate that closed the window closed its vector"
        );
        assert_node_axes(
            &storage,
            prior.core.id.as_str(),
            &[closed_axes, newborn_axes],
        )
        .await;
    }

    #[tokio::test]
    async fn candidate_file_eviction_rolls_back_with_checkpoint_failure_then_closes_vector_head() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(2).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(7).expect("c1");
        let c2 = Snapshot::committed(19).expect("c2");
        let evicted_path = "src/evicted.rs";
        let mut prior = eligible_node("evicted", c1);
        prior.core.locator = Some(hylla_model::Locator {
            file_path: evicted_path.into(),
            start_byte: 0,
            end_byte: 1,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 1,
            region_hash: hylla_model::HashHex::parse("1111111111111111").unwrap(),
            file_raw_hash: hylla_model::HashHex::parse("2222222222222222").unwrap(),
            file_norm_hash: hylla_model::HashHex::parse("3333333333333333").unwrap(),
        });
        let first_digest = digest('d');
        let baseline = resolve_candidate(
            &storage,
            candidate_request(
                None,
                c1,
                vec![prior.clone()],
                vec![embedding_write(&prior, vec![1.0, 0.0])],
                first_digest.clone(),
                digest('e'),
            ),
        )
        .await;
        assert_eq!(baseline.changes.position.snapshot.value(), 1);
        assert_ne!(baseline.changes.position.snapshot.value(), c1.value());
        let retained_axes = baseline.changes.nodes[0].axes;
        storage
            .apply_ingest_candidate(baseline)
            .await
            .expect("apply c1");
        storage
            .finalize_ingest_candidate(finalize_request(c1, first_digest, vec![1]))
            .await
            .expect("publish c1");
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2
        );
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            c1
        );
        assert_eq!(
            edit_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), None)]
        );
        assert_eq!(
            vector_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), None)]
        );

        let mut eviction = at_epoch(
            candidate_request(
                Some(c1),
                c2,
                vec![eligible_node("candidate-anchor", c2)],
                Vec::new(),
                digest('f'),
                digest('0'),
            ),
            2,
        );
        eviction = resolve_candidate(&storage, eviction).await;
        assert_eq!(eviction.changes.position.snapshot.value(), 2);
        assert_ne!(eviction.changes.position.snapshot.value(), c2.value());
        let closed_axes = retained_axes
            .close(eviction.changes.position, false)
            .unwrap();
        assert_eq!(
            prior.core.locator.as_ref().unwrap().file_path.as_str(),
            evicted_path
        );
        eviction.changes.evict_file_paths.push(evicted_path.into());
        assert_node_axes(&storage, prior.core.id.as_str(), &[retained_axes]).await;
        let before = database_dump(&storage).await;
        assert_eq!(before.len(), 10, "all rollback tables must be present");
        let producer = storage.ingest_producer_state(&artifact()).await.unwrap();
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER fail_eviction_checkpoint
                 BEFORE INSERT ON ingest_checkpoints
                 WHEN NEW.candidate_snapshot = {}
                 BEGIN
                     SELECT RAISE(ABORT, 'post-eviction checkpoint failure');
                 END",
                c2.value(),
            ))
            .await
            .expect("install deterministic checkpoint failure");

        let error = storage
            .apply_ingest_candidate(eviction.clone())
            .await
            .expect_err("checkpoint failure rolls candidate transaction back");
        assert!(
            error
                .to_string()
                .contains("post-eviction checkpoint failure"),
            "unexpected candidate failure: {error:#}"
        );
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
        assert_eq!(row_count(&storage, "nodes").await, 1);
        assert_eq!(row_count(&storage, "node_embeddings").await, 1);
        assert_eq!(
            edit_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), None)],
            "structural eviction closure rolled back"
        );
        assert_node_axes(&storage, prior.core.id.as_str(), &[retained_axes]).await;
        assert_eq!(
            vector_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), None)],
            "vector eviction closure rolled back"
        );
        let retained = storage
            .ingest_checkpoint(&artifact())
            .await
            .unwrap()
            .expect("c1 checkpoint retained");
        assert_eq!(retained.candidate_snapshot, c1);
        assert_eq!(retained.state, IngestCheckpointState::Finalized);
        assert_eq!(
            storage.artifact_mutation_epoch(&artifact()).await.unwrap(),
            2
        );
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            c1
        );

        storage
            .conn
            .execute_batch("DROP TRIGGER fail_eviction_checkpoint")
            .await
            .expect("remove deterministic failure");
        let applied = storage
            .apply_ingest_candidate(eviction)
            .await
            .expect("successful candidate eviction");
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.apply_report.files_evicted, 1);
        assert_eq!(applied.checkpoint.provenance.position.snapshot.value(), 2);
        assert_eq!(epoch_of(&storage, &artifact()).await, 3);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
        assert_node_axes(&storage, prior.core.id.as_str(), &[closed_axes]).await;
        assert_eq!(
            edit_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value()))]
        );
        assert_eq!(
            vector_windows(&storage, prior.core.id.as_str()).await,
            vec![(c1.value(), Some(c2.value()))]
        );
        assert_eq!(
            row_count(&storage, "node_embeddings").await,
            1,
            "history is retained"
        );
        let open_embeddings = storage
            .conn
            .query(
                "SELECT COUNT(node_id) FROM node_embeddings
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1
                   AND branch = ?2 AND node_id = ?3 AND version_end IS NULL",
                (
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    prior.core.id.as_str(),
                ),
            )
            .await
            .expect("open embedding query")
            .next()
            .await
            .expect("open embedding row")
            .expect("open embedding count")
            .get::<i64>(0)
            .expect("open embedding count value");
        assert_eq!(
            open_embeddings, 0,
            "HEAD/top_k cannot disclose the evicted vector"
        );
    }

    #[tokio::test]
    async fn same_candidate_digest_conflict_and_different_applied_candidate_block() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let request = resolve_candidate(
            &storage,
            candidate_request(
                None,
                c1,
                vec![eligible_node("one", c1)],
                Vec::new(),
                digest('3'),
                digest('4'),
            ),
        )
        .await;
        storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("first candidate");
        let before = database_dump(&storage).await;
        let mut conflicting = request.clone();
        conflicting.request_digest = digest('5');
        conflicting.write_digest = digest('6');
        let refused = Storage::apply_ingest_candidate(&storage, conflicting).await;
        assert!(
            matches!(&refused, Err(StorageError::IngestDigestConflict { .. })),
            "expected same-allocation digest conflict, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, before);
        let replay = storage
            .apply_ingest_candidate(request)
            .await
            .expect("exact winner replay");
        assert!(!replay.newly_applied);
        assert_eq!(database_dump(&storage).await, before);
        let other = resolve_candidate(
            &storage,
            at_epoch(
                candidate_request(
                    Some(c1),
                    c2,
                    vec![eligible_node("two", c2)],
                    Vec::new(),
                    digest('7'),
                    digest('8'),
                ),
                epoch_of(&storage, &artifact()).await,
            ),
        )
        .await;
        let refused = Storage::apply_ingest_candidate(&storage, other).await;
        assert!(
            matches!(
                &refused,
                Err(StorageError::IngestInProgress {
                    active_candidate,
                    requested_candidate,
                    ..
                }) if *active_candidate == c1.value() && *requested_candidate == c2.value()
            ),
            "expected active-candidate refusal, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(row_count(&storage, "nodes").await, 1);
    }

    async fn candidate_over_working_overlay(storage: &SqliteStorage) -> IngestCandidateApply {
        let base = Snapshot::committed(1).expect("base");
        let candidate = Snapshot::committed(2).expect("candidate");
        let working = Snapshot::working(1, 3).expect("working");
        let prior = eligible_node("prior", base);
        publish_round(
            storage,
            &artifact(),
            None,
            base,
            vec![prior.clone()],
            Vec::new(),
            Vec::new(),
            '4',
        )
        .await;

        // The overlay inherits real published axes; only its edit clock opens
        // a working band. A packed edit stamp is not a release or ingest count.
        storage
            .conn
            .execute(
                "INSERT INTO nodes (
                    scope_kind, artifact_id, branch, node_id, kind, name, content,
                    version_start, version_end, git_start, git_end,
                    snapshot_start, snapshot_end, edit_start, edit_end,
                    embedding_rejected, temporal_domain
                 ) SELECT scope_kind, artifact_id, branch, 'open-edit', kind,
                          'open-edit', content, version_start, version_end,
                          git_start, git_end, snapshot_start, snapshot_end,
                          ?4, NULL, 0, temporal_domain
                   FROM nodes WHERE scope_kind = 'artifact' AND artifact_id = ?1
                     AND branch = ?2 AND node_id = ?3 AND edit_start = ?5",
                (
                    artifact().artifact_id.to_string(),
                    artifact().branch.to_string(),
                    prior.core.id.to_string(),
                    working.value(),
                    base.value(),
                ),
            )
            .await
            .expect("open working overlay");
        let inserted = storage
            .conn
            .query(
                "SELECT COUNT(node_id) FROM nodes
                 WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                   AND node_id = 'open-edit' AND edit_start = ?3 AND edit_end IS NULL",
                (
                    artifact().artifact_id.to_string(),
                    artifact().branch.to_string(),
                    working.value(),
                ),
            )
            .await
            .expect("overlay count query")
            .next()
            .await
            .expect("overlay count row")
            .expect("overlay count")
            .get::<i64>(0)
            .expect("overlay count value");
        assert_eq!(
            inserted, 1_i64,
            "the published source must seed one overlay"
        );
        assert_eq!(row_count(storage, "nodes").await, 2);
        let mut rows = storage
            .conn
            .query(
                "SELECT w.version_start = p.version_start,
                        w.version_end = p.version_end,
                        w.git_start = p.git_start, w.git_end = p.git_end,
                        w.snapshot_start = p.snapshot_start,
                        w.snapshot_end = p.snapshot_end, w.edit_start, w.edit_end
                 FROM nodes w JOIN nodes p
                   ON p.scope_kind = w.scope_kind AND p.artifact_id = w.artifact_id
                  AND p.branch = w.branch
                 WHERE w.node_id = 'open-edit' AND p.node_id = ?1",
                [prior.core.id.as_str()],
            )
            .await
            .expect("overlay fields");
        let row = rows.next().await.unwrap().expect("accepted overlay");
        for index in 0..6 {
            assert!(row.get::<bool>(index).unwrap(), "axis endpoint {index}");
        }
        assert_eq!(row.get::<i64>(6).unwrap(), working.value());
        assert_eq!(row.get::<Option<i64>>(7).unwrap(), None);
        assert!(rows.next().await.unwrap().is_none());
        drop(rows);
        let state = storage
            .working_band_state(&artifact())
            .await
            .expect("working state")
            .expect("overlay opens a session");
        assert_eq!((state.row_count, state.band, state.max_seq), (1, 1, 3));

        resolve_candidate(
            storage,
            at_epoch(
                candidate_request(
                    Some(base),
                    candidate,
                    vec![eligible_node("candidate", candidate)],
                    Vec::new(),
                    digest('5'),
                    digest('6'),
                ),
                epoch_of(storage, &artifact()).await,
            ),
        )
        .await
    }

    /// An open session takes precedence over a stale caller epoch.
    #[tokio::test]
    async fn working_rows_refuse_candidate_ahead_of_a_stale_epoch() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let request = candidate_over_working_overlay(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let epoch_rows = row_count(&storage, "artifact_mutation_epochs").await;
        let before = database_dump(&storage).await;
        let stale_epoch = epoch
            .checked_sub(1)
            .expect("publication advances the epoch");
        assert_ne!(stale_epoch, epoch);

        let refused =
            Storage::apply_ingest_candidate(&storage, at_epoch(request, stale_epoch)).await;
        assert!(
            matches!(
                refused,
                Err(StorageError::IngestWorkingStateDrift {
                    rows: 1,
                    band: 1,
                    ..
                })
            ),
            "expected the open session before stale epoch, got {refused:?}"
        );
        assert_eq!(
            database_dump(&storage).await,
            before,
            "no candidate residue"
        );
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch);
        assert_eq!(
            row_count(&storage, "artifact_mutation_epochs").await,
            epoch_rows
        );
    }

    #[tokio::test]
    async fn working_rows_block_candidate_without_writes() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let request = candidate_over_working_overlay(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        assert_eq!(request.expected_mutation_epoch, epoch);
        let epoch_rows = row_count(&storage, "artifact_mutation_epochs").await;
        let before = database_dump(&storage).await;

        let refused = Storage::apply_ingest_candidate(&storage, request).await;
        assert!(
            matches!(
                refused,
                Err(StorageError::IngestWorkingStateDrift {
                    rows: 1,
                    band: 1,
                    ..
                })
            ),
            "expected the open session, got {refused:?}"
        );
        assert_eq!(
            database_dump(&storage).await,
            before,
            "no candidate residue"
        );
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch);
        assert_eq!(
            row_count(&storage, "artifact_mutation_epochs").await,
            epoch_rows
        );
    }

    #[tokio::test]
    async fn candidate_and_finalize_head_drift_leave_checkpoint_consistent() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");
        publish_round(
            &storage,
            &artifact(),
            None,
            c1,
            vec![eligible_node("baseline", c1)],
            Vec::new(),
            Vec::new(),
            '7',
        )
        .await;
        let baseline_epoch = epoch_of(&storage, &artifact()).await;
        let published = storage.ingest_producer_state(&artifact()).await.unwrap();
        assert!(matches!(
            &published,
            hylla_storage::IngestProducerState::Published(_)
        ));
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .unwrap()
                .latest_version,
            c1
        );
        let baseline_rows = database_dump(&storage).await;
        let request_digest = digest('b');
        let request = resolve_candidate(
            &storage,
            at_epoch(
                candidate_request(
                    Some(c1),
                    c2,
                    vec![eligible_node("valid", c2)],
                    Vec::new(),
                    request_digest.clone(),
                    digest('c'),
                ),
                baseline_epoch,
            ),
        )
        .await;
        let mut wrong_base = request.clone();
        wrong_base.expected_base = None;
        let refused = Storage::apply_ingest_candidate(&storage, wrong_base).await;
        assert!(
            matches!(
                &refused,
                Err(StorageError::IngestHeadDrift {
                    expected: None,
                    actual: Some(actual),
                    ..
                }) if *actual == c1.value()
            ),
            "expected candidate head drift, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, baseline_rows);
        assert_eq!(epoch_of(&storage, &artifact()).await, baseline_epoch);

        let applied = storage
            .apply_ingest_candidate(request.clone())
            .await
            .expect("accepted control at exact base before injected head drift");
        assert!(applied.newly_applied);
        assert_eq!(
            applied.checkpoint.provenance.position,
            request.changes.position
        );
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            published
        );
        let applied_epoch = epoch_of(&storage, &artifact()).await;
        assert_eq!(applied_epoch, baseline_epoch + 1);
        storage
            .conn
            .execute(
                "UPDATE artifacts SET latest_version = ?3
                 WHERE artifact_id = ?1 AND branch = ?2",
                (
                    artifact().artifact_id.to_string(),
                    artifact().branch.to_string(),
                    c3.value(),
                ),
            )
            .await
            .expect("simulate head drift outside ordinary mutation door");

        let drifted_rows = database_dump(&storage).await;
        let refused = Storage::finalize_ingest_candidate(
            &storage,
            finalize_request(c2, request_digest, vec![1]),
        )
        .await;
        assert!(
            matches!(
                &refused,
                Err(StorageError::IngestHeadDrift {
                    expected: Some(expected),
                    actual: Some(actual),
                    ..
                }) if *expected == c1.value() && *actual == c3.value()
            ),
            "expected finalize head drift, got {refused:?}"
        );
        assert_eq!(database_dump(&storage).await, drifted_rows);
        assert_eq!(epoch_of(&storage, &artifact()).await, applied_epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            published
        );
        assert_eq!(
            storage.ingest_checkpoint(&artifact()).await.unwrap(),
            Some(applied.checkpoint)
        );
        let checkpoint = storage
            .ingest_checkpoint(&artifact())
            .await
            .expect("checkpoint")
            .expect("retained");
        assert_eq!(checkpoint.state, IngestCheckpointState::Applied);
        assert_eq!(checkpoint.result_receipt, None);
        assert_eq!(
            storage
                .get_artifact(&artifact())
                .await
                .expect("drifted head retained")
                .latest_version,
            c3
        );
    }

    #[tokio::test]
    async fn hydrates_applied_checkpoint_through_storage_port() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        insert_row(
            &storage,
            "applied",
            i64::from(INGEST_RECEIPT_PAYLOAD_VERSION),
            vec![1, 2, 3],
            None,
        )
        .await;

        let checkpoint = Storage::ingest_checkpoint(&storage, &artifact())
            .await
            .expect("read")
            .expect("checkpoint");
        assert_eq!(checkpoint.state, IngestCheckpointState::Applied);
        assert_eq!(checkpoint.base_snapshot, Some(Snapshot::new(1_000_000)));
        assert_eq!(checkpoint.candidate_snapshot, Snapshot::new(2_000_000));
        assert_eq!(checkpoint.publication_mapping, None);
        assert_eq!(checkpoint.request_digest.as_str(), DIGEST_A);
        assert_eq!(checkpoint.write_digest.as_str(), DIGEST_B);
        assert_eq!(checkpoint.receipt_seed, vec![1, 2, 3]);
        assert_eq!(
            checkpoint.apply_report,
            ApplyReport {
                nodes_written: 3,
                edges_written: 4,
                windows_closed: 5,
                files_evicted: 6,
            }
        );
        assert_eq!(
            checkpoint.embedding_report,
            EmbeddingApplyReport {
                embedded: 7,
                rejected_over_cap: 8,
            }
        );
        assert_eq!(checkpoint.result_receipt, None);
    }

    #[tokio::test]
    async fn hydrates_finalized_checkpoint_with_exact_receipt() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        insert_row(
            &storage,
            "finalized",
            i64::from(INGEST_RECEIPT_PAYLOAD_VERSION),
            vec![1],
            Some(vec![9, 8, 7]),
        )
        .await;

        let checkpoint = storage
            .ingest_checkpoint(&artifact())
            .await
            .expect("read")
            .expect("checkpoint");
        assert_eq!(checkpoint.state, IngestCheckpointState::Finalized);
        assert_eq!(checkpoint.result_receipt, Some(vec![9, 8, 7]));
    }

    #[tokio::test]
    async fn malformed_publication_mapping_pairing_and_domain_fail_loud() {
        let corruptions = [
            (
                vec![
                    Value::Integer(2),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
                "publication_mapping_present",
            ),
            (
                vec![
                    Value::Integer(0),
                    Value::Integer(2_000_000),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
                "absent publication mapping",
            ),
            (
                vec![
                    Value::Integer(1),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
                "must carry publication_mapping_snapshot",
            ),
            (
                vec![
                    Value::Integer(1),
                    Value::Integer(1_000_001),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
                "not a nonnegative committed snapshot",
            ),
            (
                vec![
                    Value::Integer(1),
                    Value::Integer(3_000_000),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
                "does not match candidate_snapshot",
            ),
            (
                vec![
                    Value::Integer(1),
                    Value::Integer(2_000_000),
                    Value::Integer(42),
                    Value::Null,
                    Value::Null,
                    Value::Null,
                ],
                "version but no scheme",
            ),
            (
                vec![
                    Value::Integer(1),
                    Value::Integer(2_000_000),
                    Value::Null,
                    Value::Text("semver_bitpack".into()),
                    Value::Null,
                    Value::Null,
                ],
                "scheme but no version",
            ),
            (
                vec![
                    Value::Integer(1),
                    Value::Integer(2_000_000),
                    Value::Integer(-1),
                    Value::Text("semver_bitpack".into()),
                    Value::Null,
                    Value::Null,
                ],
                "must be nonnegative",
            ),
            (
                vec![
                    Value::Integer(1),
                    Value::Integer(2_000_000),
                    Value::Integer(42),
                    Value::Text("future_scheme".into()),
                    Value::Null,
                    Value::Null,
                ],
                "invalid publication_mapping_scheme",
            ),
        ];

        for (values, needle) in corruptions {
            let storage = permissive_storage().await;
            insert_row(
                &storage,
                "applied",
                i64::from(INGEST_RECEIPT_PAYLOAD_VERSION),
                vec![1],
                None,
            )
            .await;
            storage
                .conn
                .execute(
                    "UPDATE ingest_checkpoints SET
                        publication_mapping_present = ?1,
                        publication_mapping_snapshot = ?2,
                        publication_mapping_version = ?3,
                        publication_mapping_scheme = ?4,
                        publication_mapping_label = ?5,
                        publication_mapping_git_hash = ?6
                     WHERE artifact_id = ?7 AND branch = ?8",
                    rusqlite::params_from_iter(values.into_iter().chain([
                        Value::Text(artifact().artifact_id.to_string()),
                        Value::Text(artifact().branch.to_string()),
                    ])),
                )
                .await
                .expect("corrupt publication intent");
            let error = Storage::ingest_checkpoint(&storage, &artifact())
                .await
                .expect_err("corrupt mapping");
            assert!(
                matches!(
                    &error,
                    StorageError::IngestCheckpointCorrupt { detail, .. }
                        if detail.contains(needle)
                ),
                "expected corruption containing {needle:?}, got {error:?}"
            );
        }
    }

    #[tokio::test]
    async fn corrupt_state_and_result_cardinality_fail_loud() {
        for (state, result, needle) in [
            ("unknown", None, "unknown state"),
            (
                "applied",
                Some(vec![1]),
                "applied checkpoint must not carry",
            ),
            ("finalized", None, "finalized checkpoint must carry"),
            (
                "finalized",
                Some(Vec::new()),
                "finalized result_receipt must be non-empty",
            ),
        ] {
            let storage = permissive_storage().await;
            insert_row(
                &storage,
                state,
                i64::from(INGEST_RECEIPT_PAYLOAD_VERSION),
                vec![1],
                result,
            )
            .await;
            let error = Storage::ingest_checkpoint(&storage, &artifact())
                .await
                .expect_err("corrupt checkpoint");
            match error {
                StorageError::IngestCheckpointCorrupt { detail, .. } => {
                    assert!(detail.contains(needle), "{detail:?}");
                }
                other => panic!("wrong error: {other}"),
            }
        }
    }

    #[tokio::test]
    async fn unsupported_payload_version_is_typed() {
        let storage = permissive_storage().await;
        // Subject is a version the binary does NOT support, so it must track the
        // constant rather than pin a literal that a bump turns into the current one.
        let unsupported = INGEST_RECEIPT_PAYLOAD_VERSION + 1;
        insert_row(&storage, "applied", i64::from(unsupported), vec![1], None).await;

        let error = Storage::ingest_checkpoint(&storage, &artifact())
            .await
            .expect_err("unsupported payload version");
        assert!(
            matches!(
                &error,
                StorageError::IngestPayloadVersionUnsupported { found, .. } if *found == unsupported
            ),
            "expected unsupported payload version {unsupported}, got {error:?}"
        );
    }

    /// THE OPERATOR LOOP over a previous binary's retained FINALIZED receipt:
    /// refuse with zero mutation, clear through `abandon`, ingest again. A
    /// refusal test and a clear test passing apart never prove the loop closes.
    #[tokio::test]
    async fn superseded_finalized_receipt_refuses_then_abandon_reopens_ingest() {
        // Subject is the LEGACY version, derived from the constant: a literal
        // stops naming the legacy case at the next bump.
        let superseded = INGEST_RECEIPT_PAYLOAD_VERSION - 1;
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let first_digest = digest('0');
        let first_request = resolve_candidate(
            &storage,
            candidate_request(
                None,
                c1,
                vec![eligible_node("first", c1)],
                Vec::new(),
                first_digest.clone(),
                digest('1'),
            ),
        )
        .await;
        storage
            .apply_ingest_candidate(first_request)
            .await
            .expect("apply c1");
        storage
            .finalize_ingest_candidate(finalize_request(c1, first_digest, vec![1]))
            .await
            .expect("finalize c1");
        storage
            .conn
            .execute(
                "UPDATE ingest_checkpoints SET payload_version = ?1
                 WHERE artifact_id = ?2 AND branch = ?3",
                rusqlite::params_from_iter(vec![
                    Value::Integer(i64::from(superseded)),
                    Value::Text(artifact().artifact_id.to_string()),
                    Value::Text(artifact().branch.to_string()),
                ]),
            )
            .await
            .expect("restate receipt at the previous binary's encoding");

        let before = database_dump(&storage).await;
        let epoch_before = epoch_of(&storage, &artifact()).await;

        let error = Storage::ingest_checkpoint(&storage, &artifact())
            .await
            .expect_err("superseded finalized receipt refuses");
        assert!(matches!(
            error,
            StorageError::IngestPayloadVersionUnsupported {
                artifact: ref target,
                candidate,
                found,
                expected,
            } if target == &artifact()
                && candidate == c1.value()
                && found == superseded
                && expected == INGEST_RECEIPT_PAYLOAD_VERSION
        ));
        // The variant alone is not the contract; the operator reads the message.
        // WHOLE-STRING equality against a message rebuilt from the fixture: a
        // fragment oracle passes on a digit belonging to some other number in
        // the same sentence, so dropping a clause from the renderer stays green.
        // The remedy is spelled out here rather than called, because the port's
        // helper cannot be both the subject and the oracle.
        let subject = artifact();
        let candidate = c1.value();
        let expected_message = format!(
            "unsupported ingest checkpoint payload version for {subject} at candidate \
             {candidate}: found {superseded}, this build reads \
             {INGEST_RECEIPT_PAYLOAD_VERSION}; remedy: hylla ingest abandon --artifact-id {} \
             --branch {} --candidate {candidate}",
            subject.artifact_id, subject.branch,
        );
        let rendered = error.to_string();
        assert_eq!(rendered, expected_message);
        // TWO crates render this refusal — the port above, the adapter here.
        // Equality, not overlap: the two drifting apart is what left an
        // unrunnable remedy standing after the readable one was fixed.
        let adapter_rendered = SqliteStorage::ingest_checkpoint(&storage, &artifact())
            .await
            .expect_err("the adapter refuses the same superseded receipt")
            .to_string();
        assert_eq!(rendered, adapter_rendered);
        // ZERO corpus mutation on the refused path, read back rather than assumed.
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch_before);

        let cleared = Storage::abandon_ingest_candidate(&storage, &artifact(), c1)
            .await
            .expect("abandon clears the unreadable finalized receipt");
        assert_eq!(cleared.state, IngestCheckpointState::Finalized);
        assert_eq!(cleared.payload_version, superseded);
        assert!(
            Storage::ingest_checkpoint(&storage, &artifact())
                .await
                .expect("cleared artifact hydrates")
                .is_none()
        );
        // Published history and head survive the clear: only the receipt goes.
        assert_eq!(
            Storage::get_artifact(&storage, &artifact())
                .await
                .expect("published head survives")
                .latest_version,
            c1
        );

        let second_request = resolve_candidate(
            &storage,
            at_epoch(
                candidate_request(
                    Some(c1),
                    c2,
                    vec![eligible_node("second", c2)],
                    Vec::new(),
                    digest('2'),
                    digest('4'),
                ),
                epoch_of(&storage, &artifact()).await,
            ),
        )
        .await;
        let applied = storage
            .apply_ingest_candidate(second_request)
            .await
            .expect("ingest reopens after the operator cleared the receipt");
        assert!(applied.newly_applied);
        assert_eq!(
            applied.checkpoint.payload_version,
            INGEST_RECEIPT_PAYLOAD_VERSION
        );
        assert_eq!(applied.checkpoint.candidate_snapshot, c2);
    }

    /// The in-flight half of the same upgrade: no silent resume, no silent drop.
    #[tokio::test]
    async fn superseded_applied_checkpoint_still_fails_loud() {
        let superseded = INGEST_RECEIPT_PAYLOAD_VERSION - 1;
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        insert_row(&storage, "applied", i64::from(superseded), vec![1], None).await;

        let error = Storage::ingest_checkpoint(&storage, &artifact())
            .await
            .expect_err("superseded applied payload version");
        assert!(
            matches!(
                &error,
                StorageError::IngestPayloadVersionUnsupported { found, .. } if *found == superseded
            ),
            "expected superseded payload version {superseded}, got {error:?}"
        );
    }

    /// A non-positive version is a MALFORMED row, not an encoding this build
    /// merely cannot read: hydration rejects it before the version gate, so the
    /// operator is never told to abandon a row whose real defect is corruption.
    #[tokio::test]
    async fn nonpositive_payload_version_is_corrupt_before_the_version_gate() {
        for raw in [0_i64, -1] {
            let storage = permissive_storage().await;
            insert_row(&storage, "applied", raw, vec![1], None).await;

            let error = Storage::ingest_checkpoint(&storage, &artifact())
                .await
                .expect_err("non-positive payload version");
            match error {
                StorageError::IngestCheckpointCorrupt { detail, .. } => {
                    assert!(detail.contains("payload_version"), "{detail:?}");
                }
                other => panic!("wrong error for raw {raw}: {other}"),
            }
        }
    }

    #[tokio::test]
    async fn malformed_digest_and_negative_count_are_typed_corrupt_rows() {
        for (column, value, needle) in [
            (
                "request_digest",
                Value::Text("ABC".into()),
                "request_digest",
            ),
            ("nodes_written", Value::Integer(-1), "nodes_written"),
        ] {
            let storage = permissive_storage().await;
            insert_row(
                &storage,
                "applied",
                i64::from(INGEST_RECEIPT_PAYLOAD_VERSION),
                vec![1],
                None,
            )
            .await;
            storage
                .conn
                .execute(
                    &format!(
                        "UPDATE ingest_checkpoints SET {column} = ?1
                         WHERE artifact_id = ?2 AND branch = ?3"
                    ),
                    rusqlite::params_from_iter(vec![
                        value,
                        Value::Text(artifact().artifact_id.to_string()),
                        Value::Text(artifact().branch.to_string()),
                    ]),
                )
                .await
                .expect("corrupt retained row");

            let error = Storage::ingest_checkpoint(&storage, &artifact())
                .await
                .expect_err("corrupt checkpoint");
            assert!(
                matches!(
                    &error,
                    StorageError::IngestCheckpointCorrupt { detail, .. }
                        if detail.contains(needle)
                ),
                "expected corruption containing {needle:?}, got {error:?}"
            );
        }
    }

    #[tokio::test]
    async fn multiple_legacy_rows_fail_cardinality_check() {
        let storage = permissive_storage().await;
        insert_row(
            &storage,
            "applied",
            i64::from(INGEST_RECEIPT_PAYLOAD_VERSION),
            vec![1],
            None,
        )
        .await;
        insert_row(
            &storage,
            "applied",
            i64::from(INGEST_RECEIPT_PAYLOAD_VERSION),
            vec![2],
            None,
        )
        .await;

        let error = Storage::ingest_checkpoint(&storage, &artifact())
            .await
            .expect_err("multiple rows");
        assert!(
            matches!(
                &error,
                StorageError::IngestCheckpointCorrupt { detail, .. }
                    if detail.contains("multiple rows")
            ),
            "expected multiple-row corruption, got {error:?}"
        );
    }

    /// A SECOND artifact on the same branch and the same snapshot values. It is
    /// the cross-artifact lock: abandon's predicates must never touch it.
    fn bystander() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/bystander", "main").expect("bystander artifact")
    }

    fn bystander_node(segment: &str, snapshot: Snapshot) -> Node {
        let mut node =
            hylla_test_support::fixtures::make_node(&bystander(), segment, snapshot.value());
        node.core.content = Some(format!("bystander content for {segment}"));
        node
    }

    fn contains_edge(from: &Node, to: &Node, snapshot: Snapshot) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: Scope::Artifact(artifact()),
            algo_provenance: "hylla-ingest.structural@0.2.0".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(snapshot),
            axes: from.axes,
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one test builder mirroring IngestCandidateApply's own field set"
    )]
    fn request_for(
        target: &ArtifactRef,
        expected_base: Option<Snapshot>,
        expected_mutation_epoch: u64,
        candidate: Snapshot,
        nodes: Vec<Node>,
        edges: Vec<Edge>,
        embeddings: Vec<EmbeddingWrite>,
        request_digest: IngestDigest,
    ) -> IngestCandidateApply {
        let mut changes =
            hylla_test_support::fixtures::make_changeset(Scope::Artifact(target.clone()), nodes);
        changes.edges = edges;
        IngestCandidateApply {
            position_request: hylla_storage::IngestPositionRequest {
                scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                release: None,
                git: hylla_storage::IngestGit::Gitless,
            },
            artifact: target.clone(),
            expected_base,
            expected_mutation_epoch,
            candidate,
            publication_mapping: None,
            request_digest,
            write_digest: digest('f'),
            changes,
            retained_summary_invalidations: Vec::new(),
            embeddings,
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1, 2, 3],
        }
    }

    fn finalize_for(
        target: &ArtifactRef,
        candidate: Snapshot,
        request_digest: IngestDigest,
        receipt: Vec<u8>,
    ) -> IngestFinalize {
        IngestFinalize {
            artifact: target.clone(),
            candidate,
            publication_mapping: None,
            request_digest,
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: receipt,
            split_label: None,
            structural_only: false,
        }
    }

    /// One COMPLETE protocol round through the production port: apply, then
    /// finalize. The epoch is read live so callers never hard-code a count.
    #[allow(
        clippy::too_many_arguments,
        reason = "forwards request_for's field set to the two production calls"
    )]
    async fn publish_round(
        storage: &SqliteStorage,
        target: &ArtifactRef,
        expected_base: Option<Snapshot>,
        candidate: Snapshot,
        nodes: Vec<Node>,
        edges: Vec<Edge>,
        embeddings: Vec<EmbeddingWrite>,
        token: char,
    ) {
        let epoch = Storage::artifact_mutation_epoch(storage, target)
            .await
            .expect("planning epoch");
        let request = request_for(
            target,
            expected_base,
            epoch,
            candidate,
            nodes,
            edges,
            embeddings,
            digest(token),
        );
        let request = resolve_candidate(storage, request).await;
        let provenance = storage
            .ingest_producer_state(target)
            .await
            .expect("round producer state")
            .resolve(&request.position_request)
            .expect("round allocation");
        let applied = Storage::apply_ingest_candidate(storage, request.clone())
            .await
            .expect("apply published round");
        assert_eq!(applied.checkpoint.provenance, provenance);
        Storage::finalize_ingest_candidate(
            storage,
            finalize_for(target, candidate, digest(token), vec![token as u8]),
        )
        .await
        .expect("finalize published round");
        let published = storage.ingest_producer_state(target).await.unwrap();
        let next_count = provenance.position.snapshot.value() + 1;
        assert_eq!(
            published,
            hylla_storage::IngestProducerState::Published(provenance)
        );
        assert_eq!(
            published
                .resolve(&request.position_request)
                .unwrap()
                .position
                .snapshot
                .value(),
            next_count
        );
    }

    /// Every table an ingest candidate can write, in a deterministic order so two
    /// dumps compare exactly. `SELECT *` deliberately: a column added later joins
    /// the residue lock without touching this list.
    const DUMPED_TABLES: [(&str, &str); 10] = [
        (
            "summary_replacements_due",
            "SELECT * FROM summary_replacements_due ORDER BY artifact_id, branch, node_id, version_start, invalidated_at",
        ),
        (
            "snapshots",
            "SELECT * FROM snapshots ORDER BY scope_kind, artifact_id, branch, snapshot",
        ),
        (
            "ingest_dates",
            "SELECT * FROM ingest_dates ORDER BY scope_kind, artifact_id, branch, ingest_count",
        ),
        (
            "artifacts",
            "SELECT * FROM artifacts ORDER BY artifact_id, branch",
        ),
        (
            "nodes",
            "SELECT * FROM nodes ORDER BY artifact_id, branch, node_id, version_start",
        ),
        (
            "edges",
            "SELECT * FROM edges
             ORDER BY artifact_id, branch, from_id, to_id, edge_family, relation_kind,
                      version_start",
        ),
        (
            "node_embeddings",
            "SELECT * FROM node_embeddings
             ORDER BY artifact_id, branch, node_id, version_start",
        ),
        (
            "snapshot_versions",
            "SELECT * FROM snapshot_versions ORDER BY artifact_id, branch, snapshot",
        ),
        (
            "ingest_checkpoints",
            "SELECT * FROM ingest_checkpoints ORDER BY artifact_id, branch",
        ),
        (
            "ingest_producer_state",
            "SELECT * FROM ingest_producer_state ORDER BY artifact_id, branch",
        ),
    ];

    /// Whole-database row dump across EVERY artifact — the authoritative
    /// no-residue lock. Absent tables are skipped so a vectorless store dumps
    /// too.
    async fn database_dump(storage: &SqliteStorage) -> Vec<(String, Vec<Vec<String>>)> {
        let mut dump = Vec::new();
        for (table, query) in DUMPED_TABLES {
            let mut present = storage
                .conn
                .query(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [table],
                )
                .await
                .expect("table presence probe");
            let exists = present.next().await.expect("presence row").is_some();
            drop(present);
            if !exists {
                continue;
            }
            let mut rows = storage.conn.query(query, ()).await.expect("dump query");
            let columns = rows.column_count();
            let mut table_rows = Vec::new();
            while let Some(row) = rows.next().await.expect("dump row") {
                let mut cells = Vec::new();
                for index in 0..columns {
                    cells.push(format!("{:?}", row.get_value(index).expect("dump cell")));
                }
                table_rows.push(cells);
            }
            dump.push((table.to_owned(), table_rows));
        }
        dump
    }

    fn without_table(
        dump: &[(String, Vec<Vec<String>>)],
        table: &str,
    ) -> Vec<(String, Vec<Vec<String>>)> {
        dump.iter()
            .filter(|(name, _)| name != table)
            .cloned()
            .collect()
    }

    fn table_rows<'a>(dump: &'a [(String, Vec<Vec<String>>)], table: &str) -> &'a [Vec<String>] {
        dump.iter()
            .find(|(name, _)| name == table)
            .map(|(_, rows)| rows.as_slice())
            .expect("dumped table")
    }

    async fn epoch_of(storage: &SqliteStorage, target: &ArtifactRef) -> u64 {
        Storage::artifact_mutation_epoch(storage, target)
            .await
            .expect("mutation epoch")
    }

    #[tokio::test]
    async fn finalized_apply_replay_after_reopen_retains_original_provenance() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("finalized-apply-replay.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let candidate = Snapshot::committed(7).expect("edit ordinal");
        let original = resolve_candidate(
            &storage,
            request_for(
                &artifact(),
                None,
                epoch_of(&storage, &artifact()).await,
                candidate,
                vec![eligible_node("replay", candidate)],
                Vec::new(),
                Vec::new(),
                digest('a'),
            ),
        )
        .await;
        assert_eq!(original.changes.position.snapshot.value(), 1);
        assert_ne!(
            candidate.value(),
            original.changes.position.snapshot.value()
        );
        let applied = Storage::apply_ingest_candidate(&storage, original.clone())
            .await
            .expect("accepted original apply");
        assert!(applied.newly_applied);
        let winner = applied.checkpoint.provenance;
        assert_eq!(winner.position, original.changes.position);
        let finalized = Storage::finalize_ingest_candidate(
            &storage,
            finalize_for(&artifact(), candidate, digest('a'), vec![9, 8, 7]),
        )
        .await
        .expect("accepted original finalize");
        assert!(finalized.newly_finalized);
        let published = storage.ingest_producer_state(&artifact()).await.unwrap();
        assert_eq!(
            published,
            hylla_storage::IngestProducerState::Published(winner.clone())
        );
        assert_eq!(
            published
                .resolve(&original.position_request)
                .unwrap()
                .position
                .snapshot
                .value(),
            2
        );
        let before = database_dump(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        drop(storage);

        let recovery = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        assert_eq!(database_dump(&recovery).await, before);
        // A lost acknowledgement retries the saved request, not a new allocation.
        let replay = Storage::apply_ingest_candidate(&recovery, original.clone())
            .await
            .expect("finalized APPLY replay returns the retained winner");
        assert!(!replay.newly_applied);
        assert_eq!(replay.checkpoint, finalized.checkpoint);
        assert_eq!(replay.checkpoint.provenance, winner);
        assert_eq!(replay.checkpoint.provenance.position.snapshot.value(), 1);
        assert_eq!(database_dump(&recovery).await, before);
        assert_eq!(epoch_of(&recovery, &artifact()).await, epoch);
        assert_eq!(
            recovery.ingest_producer_state(&artifact()).await.unwrap(),
            published
        );
    }

    #[tokio::test]
    async fn abandon_preserves_published_provenance_and_bystander_exactly() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).unwrap();
        publish_round(
            &storage,
            &bystander(),
            None,
            c1,
            vec![bystander_node("control", c1)],
            Vec::new(),
            Vec::new(),
            'b',
        )
        .await;
        publish_round(
            &storage,
            &artifact(),
            None,
            c1,
            vec![eligible_node("alpha", c1)],
            Vec::new(),
            Vec::new(),
            'a',
        )
        .await;
        let before = database_dump(&storage).await;
        let target_state = storage.ingest_producer_state(&artifact()).await.unwrap();
        let bystander_state = storage.ingest_producer_state(&bystander()).await.unwrap();
        assert_eq!(table_rows(&before, "ingest_producer_state").len(), 2);
        let c2 = Snapshot::committed(2).unwrap();
        let request = resolve_candidate(
            &storage,
            request_for(
                &artifact(),
                Some(c1),
                epoch_of(&storage, &artifact()).await,
                c2,
                vec![eligible_node("alpha", c2)],
                Vec::new(),
                Vec::new(),
                digest('d'),
            ),
        )
        .await;
        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .expect("accepted unpublished candidate");
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.provenance.position.snapshot.value(), 2);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            target_state
        );
        Storage::abandon_ingest_candidate(&storage, &artifact(), request.candidate)
            .await
            .expect("abandon unpublished candidate");
        let after = database_dump(&storage).await;
        assert_eq!(
            table_rows(&after, "ingest_producer_state"),
            table_rows(&before, "ingest_producer_state")
        );
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            target_state
        );
        assert_eq!(
            storage.ingest_producer_state(&bystander()).await.unwrap(),
            bystander_state
        );
        assert_eq!(
            target_state
                .resolve(&request.position_request)
                .unwrap()
                .position
                .snapshot
                .value(),
            2
        );
    }

    #[tokio::test]
    async fn abandon_removes_ingest_count_date_without_redating_bystander() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).unwrap();
        publish_round(
            &storage,
            &bystander(),
            None,
            c1,
            vec![bystander_node("control", c1)],
            Vec::new(),
            Vec::new(),
            'b',
        )
        .await;
        publish_round(
            &storage,
            &artifact(),
            None,
            c1,
            vec![eligible_node("alpha", c1)],
            Vec::new(),
            Vec::new(),
            'a',
        )
        .await;
        let before = database_dump(&storage).await;
        let c2 = Snapshot::committed(2).unwrap();
        let request = resolve_candidate(
            &storage,
            request_for(
                &artifact(),
                Some(c1),
                epoch_of(&storage, &artifact()).await,
                c2,
                vec![eligible_node("alpha", c2)],
                Vec::new(),
                Vec::new(),
                digest('d'),
            ),
        )
        .await;
        assert_eq!(request.changes.position.snapshot.value(), 2);
        assert_ne!(
            request.candidate.value(),
            request.changes.position.snapshot.value()
        );
        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .expect("accepted candidate creates its date");
        assert!(applied.newly_applied);
        let during = database_dump(&storage).await;
        assert_ne!(
            table_rows(&during, "snapshots"),
            table_rows(&before, "snapshots")
        );
        Storage::abandon_ingest_candidate(&storage, &artifact(), request.candidate)
            .await
            .expect("abandon candidate");
        let after = database_dump(&storage).await;
        assert_eq!(
            table_rows(&after, "snapshots"),
            table_rows(&before, "snapshots"),
            "abandon must remove the unpublished ingest-count date and preserve all prior dates"
        );
    }

    async fn seed_unreferenced_date(storage: &SqliteStorage, target: &ArtifactRef, date: i64) {
        storage
            .conn
            .execute(
                "INSERT INTO snapshots
                    (scope_kind, artifact_id, branch, snapshot, created_at, backfilled)
                 VALUES ('artifact', ?1, ?2, ?3, '2001-02-03T04:05:06.007Z', 1)
                 ON CONFLICT(scope_kind,artifact_id,branch,snapshot)
                 DO UPDATE SET created_at=excluded.created_at, backfilled=excluded.backfilled",
                (target.artifact_id.as_str(), target.branch.as_str(), date),
            )
            .await
            .expect("preexisting date with distinguishable metadata");
    }

    async fn date_ownership_fixture(storage: &SqliteStorage) -> IngestCandidateApply {
        let base = Snapshot::committed(7).unwrap();
        let candidate = Snapshot::committed(9).unwrap();
        for target in [artifact(), bystander()] {
            let node = hylla_test_support::fixtures::make_node(&target, "retained", base.value());
            publish_round(
                storage,
                &target,
                None,
                base,
                vec![node],
                Vec::new(),
                Vec::new(),
                'a',
            )
            .await;
        }
        let request = resolve_candidate(
            storage,
            request_for(
                &artifact(),
                Some(base),
                epoch_of(storage, &artifact()).await,
                candidate,
                vec![eligible_node("new", candidate)],
                Vec::new(),
                Vec::new(),
                digest('d'),
            ),
        )
        .await;
        assert_eq!(
            request.changes.position.snapshot,
            IngestCount::try_from(2).unwrap()
        );
        assert_eq!(request.candidate, candidate);
        assert_eq!(
            request.candidate.value(),
            Snapshot::committed(9).unwrap().value()
        );
        assert_ne!(
            request.candidate.value(),
            request.changes.position.snapshot.value()
        );
        request
    }

    async fn assert_abandon_preserves_preexisting_date(
        namespace: hylla_storage::IngestDateNamespace,
        date: i64,
    ) {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let request = date_ownership_fixture(&storage).await;
        for target in [artifact(), bystander()] {
            let (table, key) = date_table(namespace);
            storage.conn.execute(
                &format!("INSERT INTO {table} (scope_kind,artifact_id,branch,{key},created_at,backfilled)
                    VALUES ('artifact',?1,?2,?3,'2001-02-03T04:05:06.007Z',1)"),
                (target.artifact_id.as_str(), target.branch.as_str(), date),
            ).await.expect("preexisting date in its own namespace");
        }
        let before = database_dump(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let bystander_epoch = epoch_of(&storage, &bystander()).await;
        let producer = storage.ingest_producer_state(&artifact()).await.unwrap();
        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .expect("preexisting date does not prevent accepted apply");
        assert!(applied.newly_applied);
        assert_eq!(
            applied.checkpoint.provenance.position,
            request.changes.position
        );
        Storage::abandon_ingest_candidate(&storage, &artifact(), request.candidate)
            .await
            .expect("modern candidate abandon");
        let after = database_dump(&storage).await;
        assert_eq!(
            table_rows(&after, "snapshots"),
            table_rows(&before, "snapshots"),
            "preserve preexisting date UUID, timestamp and backfilled flag; remove only candidate-owned dates"
        );
        assert_eq!(
            without_table(&after, "ingest_checkpoints"),
            without_table(&before, "ingest_checkpoints")
        );
        let bystander_receipt: Vec<_> = table_rows(&before, "ingest_checkpoints")
            .iter()
            .filter(|row| row[0].contains("bystander"))
            .cloned()
            .collect();
        assert_eq!(table_rows(&after, "ingest_checkpoints"), bystander_receipt);
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch + 2);
        assert_eq!(epoch_of(&storage, &bystander()).await, bystander_epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
    }

    #[tokio::test]
    async fn abandon_preserves_preexisting_unreferenced_edit_date_exactly() {
        assert_abandon_preserves_preexisting_date(
            hylla_storage::IngestDateNamespace::Edit,
            Snapshot::committed(9).unwrap().value(),
        )
        .await;
    }

    #[tokio::test]
    async fn abandon_preserves_preexisting_unreferenced_count_date_exactly() {
        assert_abandon_preserves_preexisting_date(
            hylla_storage::IngestDateNamespace::Ingest,
            IngestCount::try_from(2).unwrap().value(),
        )
        .await;
    }

    #[tokio::test]
    async fn abandon_preserves_count_date_still_referenced_by_retained_edit() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let first = Snapshot::committed(2).unwrap();
        publish_round(
            &storage,
            &artifact(),
            None,
            first,
            vec![eligible_node("first", first)],
            Vec::new(),
            Vec::new(),
            'a',
        )
        .await;
        let base = Snapshot::committed(7).unwrap();
        let retained = eligible_node("retained", base);
        publish_round(
            &storage,
            &artifact(),
            Some(first),
            base,
            vec![retained.clone()],
            Vec::new(),
            Vec::new(),
            'b',
        )
        .await;
        let persisted = storage
            .get_node(&Scope::Artifact(artifact()), &retained.core.id)
            .await
            .unwrap();
        assert_eq!(persisted.version.version_start, base);
        let retained_count = IngestCount::try_from(2).unwrap();
        assert_eq!(
            persisted.axes.endpoints().snapshot_start,
            retained_count.value()
        );
        storage
            .conn
            .with_conn(move |conn| {
                let date: i64 = conn.query_row(
                    "SELECT ingest_count FROM ingest_dates WHERE scope_kind='artifact' \
                 AND artifact_id=?1 AND branch=?2 AND ingest_count=?3",
                    (
                        artifact().artifact_id.as_str(),
                        artifact().branch.as_str(),
                        retained_count.value(),
                    ),
                    |row| row.get(0),
                )?;
                assert_eq!(
                    date,
                    retained_count.value(),
                    "retained node's real ingest-axis date exists before apply"
                );
                Ok(())
            })
            .await
            .unwrap();
        let before = database_dump(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let producer = storage.ingest_producer_state(&artifact()).await.unwrap();
        let candidate = Snapshot::committed(9).unwrap();
        let request = resolve_candidate(
            &storage,
            request_for(
                &artifact(),
                Some(base),
                epoch,
                candidate,
                vec![eligible_node("new", candidate)],
                Vec::new(),
                Vec::new(),
                digest('d'),
            ),
        )
        .await;
        let candidate_count = IngestCount::try_from(3).unwrap();
        assert_eq!(request.changes.position.snapshot, candidate_count);
        assert_eq!(request.candidate, candidate);
        assert_ne!(request.candidate.value(), candidate_count.value());
        assert_ne!(request.changes.position.snapshot, retained_count);
        let applied = Storage::apply_ingest_candidate(&storage, request)
            .await
            .unwrap();
        assert!(applied.newly_applied);
        Storage::abandon_ingest_candidate(&storage, &artifact(), candidate)
            .await
            .unwrap();
        let after = database_dump(&storage).await;
        assert_eq!(table_rows(&after, "nodes"), table_rows(&before, "nodes"));
        assert_eq!(
            table_rows(&after, "snapshots"),
            table_rows(&before, "snapshots")
        );
        assert_eq!(
            without_table(&after, "ingest_checkpoints"),
            without_table(&before, "ingest_checkpoints")
        );
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch + 2);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
    }

    #[tokio::test]
    async fn apply_checkpoint_failure_rolls_back_dates_and_provenance_exactly() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let request = date_ownership_fixture(&storage).await;
        seed_unreferenced_date(&storage, &artifact(), request.candidate.value()).await;
        storage
            .conn
            .execute_batch(
                "CREATE TRIGGER refuse_date_checkpoint BEFORE INSERT ON ingest_checkpoints
             WHEN NEW.artifact_id = 'github.com/hylla-io/checkpoint' AND NEW.branch = 'main'
             BEGIN SELECT RAISE(ABORT, 'date checkpoint rollback control'); END;",
            )
            .await
            .unwrap();
        let before = database_dump(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let bystander_epoch = epoch_of(&storage, &bystander()).await;
        let producer = storage.ingest_producer_state(&artifact()).await.unwrap();
        let error = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .expect_err("checkpoint persistence fails after candidate writes");
        assert!(
            error
                .to_string()
                .contains("date checkpoint rollback control"),
            "{error}"
        );
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch);
        assert_eq!(epoch_of(&storage, &bystander()).await, bystander_epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
        storage
            .conn
            .execute_batch("DROP TRIGGER refuse_date_checkpoint;")
            .await
            .unwrap();
        let accepted = Storage::apply_ingest_candidate(&storage, request)
            .await
            .unwrap();
        assert!(accepted.newly_applied);
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch + 1);
    }

    #[tokio::test]
    async fn modern_date_ownership_survives_reopen_and_replay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ownership.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let request = date_ownership_fixture(&storage).await;
        let before = database_dump(&storage).await;
        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .unwrap();
        drop(storage);
        let recovery = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .unwrap();
        let replay = Storage::apply_ingest_candidate(&recovery, request.clone())
            .await
            .unwrap();
        assert!(!replay.newly_applied);
        assert_eq!(replay.checkpoint, applied.checkpoint);
        Storage::abandon_ingest_candidate(&recovery, &artifact(), request.candidate)
            .await
            .unwrap();
        let after = database_dump(&recovery).await;
        for table in ["snapshots", "ingest_dates"] {
            assert_eq!(table_rows(&after, table), table_rows(&before, table));
        }
    }

    #[tokio::test]
    async fn absent_malformed_foreign_and_duplicate_ownership_refuse_without_mutation() {
        for case in [
            "absent",
            "null",
            "foreign",
            "candidate",
            "duplicate",
            "malformed",
            "missing_outcome",
            "null_outcome",
            "unknown_outcome",
            "conflicting_outcome",
            "conflicting_preexisting_outcome",
            "duplicate_state",
            "duplicate_outcome",
            "duplicate_ownership",
            "legacy_version",
            "missing_namespace",
            "unknown_namespace",
        ] {
            let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
                .await
                .unwrap();
            storage.ensure_schema().await.unwrap();
            let request = date_ownership_fixture(&storage).await;
            Storage::apply_ingest_candidate(&storage, request.clone())
                .await
                .unwrap();
            storage.conn.with_conn(move |conn| {
                let raw: String = conn.query_row(
                    "SELECT ingest_provenance FROM ingest_checkpoints WHERE artifact_id=?1 AND branch=?2",
                    (artifact().artifact_id.as_str(), artifact().branch.as_str()), |row| row.get(0),
                )?;
                let mut payload: serde_json::Value = serde_json::from_str(&raw)?;
                match case {
                    "absent" => { payload.as_object_mut().unwrap().remove("date_ownership"); }
                    "null" => payload["date_ownership"] = serde_json::Value::Null,
                    "foreign" => payload["date_ownership"]["artifact"] = serde_json::to_value(bystander())?,
                    "candidate" => payload["date_ownership"]["candidate"] = serde_json::json!(17),
                    "duplicate" => {
                        let dates = payload["date_ownership"]["dates"].as_array_mut().unwrap();
                        dates.push(dates[0].clone());
                    }
                    "malformed" => payload["date_ownership"] = serde_json::json!({"version": "bad"}),
                    "legacy_version" => payload["date_ownership"]["version"] = serde_json::json!(1),
                    "missing_namespace" => {
                        payload["date_ownership"]["dates"][0].as_object_mut().unwrap().remove("namespace");
                    }
                    "unknown_namespace" => payload["date_ownership"]["dates"][0]["namespace"] = serde_json::json!("Unknown"),
                    "missing_outcome" => {
                        payload["date_ownership"]["dates"][0].as_object_mut().unwrap().remove("outcome");
                    }
                    "null_outcome" => payload["date_ownership"]["dates"][0]["outcome"] = serde_json::Value::Null,
                    "unknown_outcome" => payload["date_ownership"]["dates"][0]["outcome"] = serde_json::json!({"state":"Unknown"}),
                    "conflicting_outcome" => payload["date_ownership"]["dates"][0]["outcome"] = serde_json::json!({"state":"NotCreated","created":null}),
                    "conflicting_preexisting_outcome" => payload["date_ownership"]["dates"][0]["outcome"] = serde_json::json!({"state":"Preexisting","created":null}),
                    "duplicate_state" | "duplicate_outcome" | "duplicate_ownership" => {},
                    _ => unreachable!(),
                }
                let serialized = match case {
                    "duplicate_state" => serde_json::to_string(&payload)?.replacen(
                        "\"state\":", "\"state\":\"NotCreated\",\"state\":", 1,
                    ),
                    "duplicate_outcome" => serde_json::to_string(&payload)?.replacen(
                        "\"outcome\":", "\"outcome\":null,\"outcome\":", 1,
                    ),
                    "duplicate_ownership" => serde_json::to_string(&payload)?.replacen(
                        "\"date_ownership\":", "\"date_ownership\":null,\"date_ownership\":", 1,
                    ),
                    _ => serde_json::to_string(&payload)?,
                };
                conn.execute(
                    "UPDATE ingest_checkpoints SET ingest_provenance=?1 WHERE artifact_id=?2 AND branch=?3",
                    (serialized, artifact().artifact_id.as_str(), artifact().branch.as_str()),
                )?;
                Ok(())
            }).await.unwrap();
            let before = database_dump(&storage).await;
            let epoch = epoch_of(&storage, &artifact()).await;
            if case != "absent" {
                let result = storage.ingest_checkpoint(&artifact()).await;
                assert!(
                    matches!(&result, Err(SqliteError::IngestCheckpointCorrupt { .. })),
                    "hydrate {case}: expected corrupt checkpoint, actual error: {:?}",
                    result.err().map(|error| error.to_string())
                );
                let result = storage.apply_ingest_candidate(request.clone()).await;
                assert!(
                    matches!(&result, Err(SqliteError::IngestCheckpointCorrupt { .. })),
                    "replay {case}: expected corrupt checkpoint, actual error: {:?}",
                    result.err().map(|error| error.to_string())
                );
                let result = storage
                    .finalize_ingest_candidate(finalize_request(
                        request.candidate,
                        request.request_digest.clone(),
                        vec![1],
                    ))
                    .await;
                assert!(
                    matches!(&result, Err(SqliteError::IngestCheckpointCorrupt { .. })),
                    "finalize {case}: expected corrupt checkpoint, actual error: {:?}",
                    result.err().map(|error| error.to_string())
                );
            }
            let error = storage
                .abandon_ingest_candidate(&artifact(), request.candidate)
                .await
                .expect_err(&format!("abandon {case}: expected corrupt checkpoint"));
            assert!(
                matches!(error, SqliteError::IngestCheckpointCorrupt { .. }),
                "abandon {case}: {error}"
            );
            let message = error.to_string();
            assert!(
                message.contains(&request.candidate.value().to_string()),
                "{message}"
            );
            assert!(
                message.contains(artifact().artifact_id.as_str()),
                "{message}"
            );
            if case == "absent" {
                assert!(message.contains("predates ownership tracking"), "{message}");
            }
            assert_eq!(database_dump(&storage).await, before, "{case}");
            assert_eq!(epoch_of(&storage, &artifact()).await, epoch, "{case}");
        }
    }

    async fn assert_missing_created_date_identity_refuses_abandon(omit: bool) {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let request = date_ownership_fixture(&storage).await;
        let count = request.changes.position.snapshot.value();
        let target = artifact();
        storage
            .conn
            .with_conn(move |conn| {
                assert!(
                    date_identity(
                        conn,
                        &target,
                        hylla_storage::IngestDateNamespace::Ingest,
                        count
                    )?
                    .is_none()
                );
                Ok(())
            })
            .await
            .unwrap();
        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .unwrap();
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.state, IngestCheckpointState::Applied);
        storage.conn.with_conn(move |conn| {
            let raw: String = conn.query_row(
                "SELECT ingest_provenance FROM ingest_checkpoints WHERE artifact_id=?1 AND branch=?2",
                (artifact().artifact_id.as_str(), artifact().branch.as_str()), |row| row.get(0),
            )?;
            let payload: CheckpointPayload = serde_json::from_str(&raw)?;
            let ownership = payload.date_ownership.as_ref().expect("modern ownership");
            let index = ownership.dates.iter().position(|date| {
                date.namespace == hylla_storage::IngestDateNamespace::Ingest && date.snapshot == count
            })
                .expect("ingest-count date ownership");
            let date = &ownership.dates[index];
            let DateOutcome::Created { created } = &date.outcome else {
                panic!("real apply created the scoped date");
            };
            let durable = date_identity(conn, &artifact(), hylla_storage::IngestDateNamespace::Ingest, count)?.expect("created date exists");
            assert_eq!(created.uuid, durable.uuid);
            assert_eq!(created.created_at, durable.created_at);
            assert_eq!(created.backfilled, durable.backfilled);
            let mut serialized = serde_json::to_value(&payload)?;
            let entry = serialized.get_mut("date_ownership").unwrap()
                .get_mut("dates").unwrap().as_array_mut().unwrap()[index]
                .get_mut("outcome").unwrap().as_object_mut().unwrap();
            assert_eq!(entry.get("state"), Some(&serde_json::json!("Created")));
            assert!(entry.insert("created".into(), serde_json::Value::Null).unwrap().is_object());
            assert_eq!(entry.get("created"), Some(&serde_json::Value::Null));
            if omit {
                assert_eq!(entry.remove("created"), Some(serde_json::Value::Null));
                assert!(!entry.contains_key("created"));
            }
            assert_eq!(conn.execute(
                "UPDATE ingest_checkpoints SET ingest_provenance=?1 WHERE artifact_id=?2 AND branch=?3",
                (serde_json::to_string(&serialized)?, artifact().artifact_id.as_str(), artifact().branch.as_str()),
            )?, 1);
            Ok(())
        }).await.unwrap();
        let before = database_dump(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let bystander_epoch = epoch_of(&storage, &bystander()).await;
        let producer = storage.ingest_producer_state(&artifact()).await.unwrap();
        assert!(matches!(
            storage.ingest_checkpoint(&artifact()).await,
            Err(SqliteError::IngestCheckpointCorrupt { .. })
        ));
        assert!(matches!(
            storage.apply_ingest_candidate(request.clone()).await,
            Err(SqliteError::IngestCheckpointCorrupt { .. })
        ));
        assert!(matches!(
            storage
                .finalize_ingest_candidate(finalize_request(
                    request.candidate,
                    request.request_digest.clone(),
                    vec![1],
                ))
                .await,
            Err(SqliteError::IngestCheckpointCorrupt { .. })
        ));
        let result = storage
            .abandon_ingest_candidate(&artifact(), request.candidate)
            .await;
        assert_eq!(
            database_dump(&storage).await,
            before,
            "no graph, date or checkpoint mutation"
        );
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch);
        assert_eq!(epoch_of(&storage, &bystander()).await, bystander_epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
        let error = result.expect_err("missing evidence for a created date must refuse abandon");
        assert!(
            matches!(error, SqliteError::IngestCheckpointCorrupt { .. }),
            "{error}"
        );
    }

    #[tokio::test]
    async fn null_created_date_identity_refuses_abandon_without_mutation() {
        assert_missing_created_date_identity_refuses_abandon(false).await;
    }

    #[tokio::test]
    async fn omitted_created_date_identity_refuses_abandon_without_mutation() {
        assert_missing_created_date_identity_refuses_abandon(true).await;
    }

    #[tokio::test]
    async fn empty_candidate_without_created_dates_accepts_abandon() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let mut request = date_ownership_fixture(&storage).await;
        request.changes.nodes.clear();
        let before = database_dump(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let bystander_epoch = epoch_of(&storage, &bystander()).await;
        let producer = storage.ingest_producer_state(&artifact()).await.unwrap();
        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .expect("empty candidate is legitimate");
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.state, IngestCheckpointState::Applied);
        storage.conn.with_conn(move |conn| {
            let raw: String = conn.query_row(
                "SELECT ingest_provenance FROM ingest_checkpoints WHERE artifact_id=?1 AND branch=?2",
                (artifact().artifact_id.as_str(), artifact().branch.as_str()), |row| row.get(0),
            )?;
            let payload: CheckpointPayload = serde_json::from_str(&raw)?;
            let ownership = payload.date_ownership.expect("modern ownership");
            assert!(!ownership.dates.is_empty());
            for date in ownership.dates {
                assert!(matches!(date.outcome, DateOutcome::NotCreated));
                assert!(date_identity(conn, &artifact(), date.namespace, date.snapshot)?.is_none());
            }
            Ok(())
        }).await.unwrap();
        Storage::abandon_ingest_candidate(&storage, &artifact(), request.candidate)
            .await
            .expect("no date was created, so no cleanup identity is needed");
        let after = database_dump(&storage).await;
        assert_eq!(
            without_table(&after, "ingest_checkpoints"),
            without_table(&before, "ingest_checkpoints")
        );
        let bystander_receipt: Vec<_> = table_rows(&before, "ingest_checkpoints")
            .iter()
            .filter(|row| row[0].contains("bystander"))
            .cloned()
            .collect();
        assert_eq!(table_rows(&after, "ingest_checkpoints"), bystander_receipt);
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch + 2);
        assert_eq!(epoch_of(&storage, &bystander()).await, bystander_epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
    }

    #[tokio::test]
    async fn replacement_and_mapping_referenced_dates_survive_abandon() {
        for replacement in [false, true] {
            let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
                .await
                .unwrap();
            storage.ensure_schema().await.unwrap();
            let request = date_ownership_fixture(&storage).await;
            let count = request.candidate.value();
            Storage::apply_ingest_candidate(&storage, request.clone())
                .await
                .unwrap();
            storage.conn.with_conn(move |conn| {
                if replacement {
                    conn.execute("UPDATE snapshots SET uuid='replacement-date',created_at='2001-02-03T04:05:06.007Z',backfilled=1 \
                        WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND snapshot=?3",
                        (artifact().artifact_id.as_str(), artifact().branch.as_str(), count))?;
                } else {
                    conn.execute("INSERT INTO snapshot_versions(artifact_id,branch,snapshot) VALUES(?1,?2,?3)",
                        (artifact().artifact_id.as_str(), artifact().branch.as_str(), count))?;
                }
                Ok(())
            }).await.unwrap();
            let before = database_dump(&storage).await;
            Storage::abandon_ingest_candidate(&storage, &artifact(), request.candidate)
                .await
                .unwrap();
            let after = database_dump(&storage).await;
            assert_eq!(
                table_rows(&after, "snapshots"),
                table_rows(&before, "snapshots")
            );
        }
    }

    #[tokio::test]
    async fn replacement_ingest_date_survives_abandon_without_preserving_owned_edit_date() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let request = date_ownership_fixture(&storage).await;
        let count = request.changes.position.snapshot;
        let candidate = request.candidate;
        Storage::apply_ingest_candidate(&storage, request)
            .await
            .unwrap();
        storage
            .conn
            .execute(
                "UPDATE ingest_dates SET uuid='replacement-ingest-date',
                created_at='2001-02-03T04:05:06.007Z',backfilled=1
             WHERE scope_kind='artifact' AND artifact_id=?1 AND branch=?2 AND ingest_count=?3",
                (
                    artifact().artifact_id.as_str(),
                    artifact().branch.as_str(),
                    count.value(),
                ),
            )
            .await
            .unwrap();
        let before = database_dump(&storage).await;
        Storage::abandon_ingest_candidate(&storage, &artifact(), candidate)
            .await
            .unwrap();
        let after = database_dump(&storage).await;
        assert_eq!(
            table_rows(&after, "ingest_dates"),
            table_rows(&before, "ingest_dates")
        );
        let target = artifact();
        storage
            .conn
            .with_conn(move |conn| {
                let replacement = date_identity(
                    conn,
                    &target,
                    hylla_storage::IngestDateNamespace::Ingest,
                    count.value(),
                )?
                .unwrap();
                assert_eq!(replacement.uuid, "replacement-ingest-date");
                assert_eq!(replacement.created_at, "2001-02-03T04:05:06.007Z");
                assert!(replacement.backfilled);
                assert!(
                    date_identity(
                        conn,
                        &target,
                        hylla_storage::IngestDateNamespace::Edit,
                        candidate.value()
                    )?
                    .is_none()
                );
                Ok(())
            })
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn opaque_receipt_seed_replay_baseline_pending_ownership_discriminator() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let request = date_ownership_fixture(&storage).await;
        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .unwrap();
        assert!(applied.newly_applied);
        // Opaque caller receipt bytes cannot distinguish modern ownership from legacy state.
        assert_eq!(applied.checkpoint.receipt_seed, request.receipt_seed);
        let before = database_dump(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let bystander_epoch = epoch_of(&storage, &bystander()).await;
        let producer = storage.ingest_producer_state(&artifact()).await.unwrap();
        let replay = Storage::apply_ingest_candidate(&storage, request)
            .await
            .unwrap();
        assert!(!replay.newly_applied);
        assert_eq!(replay.checkpoint, applied.checkpoint);
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch);
        assert_eq!(epoch_of(&storage, &bystander()).await, bystander_epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
    }

    #[tokio::test]
    async fn abandon_date_cleanup_failure_rolls_back_candidate_and_checkpoint_exactly() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let base = Snapshot::committed(1).unwrap();
        for target in [artifact(), bystander()] {
            let node = hylla_test_support::fixtures::make_node(&target, "retained", base.value());
            publish_round(
                &storage,
                &target,
                None,
                base,
                vec![node],
                Vec::new(),
                Vec::new(),
                'a',
            )
            .await;
        }
        for target in [artifact(), bystander()] {
            seed_unreferenced_date(&storage, &target, base.value()).await;
        }
        let candidate = Snapshot::committed(2).unwrap();
        let new_node = eligible_node("new", candidate);
        let request = resolve_candidate(
            &storage,
            request_for(
                &artifact(),
                Some(base),
                epoch_of(&storage, &artifact()).await,
                candidate,
                vec![new_node.clone()],
                Vec::new(),
                vec![embedding_write(&new_node, vec![1.0, 0.0, 0.0])],
                digest('d'),
            ),
        )
        .await;
        assert_eq!(
            request.changes.position.snapshot,
            IngestCount::try_from(2).unwrap()
        );
        assert_eq!(request.candidate, candidate);
        assert_ne!(request.changes.position.snapshot.value(), candidate.value());
        let prior = database_dump(&storage).await;
        let applied = Storage::apply_ingest_candidate(&storage, request.clone())
            .await
            .unwrap();
        assert!(applied.newly_applied);
        assert_ne!(
            table_rows(&database_dump(&storage).await, "snapshots"),
            table_rows(&prior, "snapshots")
        );
        storage
            .conn
            .with_conn(move |conn| {
                let date: i64 = conn.query_row(
                    "SELECT snapshot FROM snapshots WHERE scope_kind='artifact' \
                 AND artifact_id=?1 AND branch=?2 AND snapshot=?3",
                    (
                        artifact().artifact_id.as_str(),
                        artifact().branch.as_str(),
                        candidate.value(),
                    ),
                    |row| row.get(0),
                )?;
                assert_eq!(
                    date,
                    candidate.value(),
                    "candidate vector creates the actual cleanup key"
                );
                Ok(())
            })
            .await
            .unwrap();
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TRIGGER refuse_owned_date_delete BEFORE DELETE ON snapshots
             WHEN OLD.scope_kind = 'artifact'
                  AND OLD.artifact_id = 'github.com/hylla-io/checkpoint' AND OLD.branch = 'main'
                  AND OLD.snapshot = {}
             BEGIN SELECT RAISE(ABORT, 'owned date rollback control'); END;",
                candidate.value(),
            ))
            .await
            .unwrap();
        let before = database_dump(&storage).await;
        let epoch = epoch_of(&storage, &artifact()).await;
        let bystander_epoch = epoch_of(&storage, &bystander()).await;
        let producer = storage.ingest_producer_state(&artifact()).await.unwrap();
        let error = Storage::abandon_ingest_candidate(&storage, &artifact(), request.candidate)
            .await
            .expect_err("injected date cleanup failure");
        assert!(
            error.to_string().contains("owned date rollback control"),
            "{error}"
        );
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch);
        assert_eq!(epoch_of(&storage, &bystander()).await, bystander_epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
        assert_eq!(
            Storage::ingest_checkpoint(&storage, &artifact())
                .await
                .unwrap(),
            Some(applied.checkpoint)
        );
        storage
            .conn
            .execute_batch("DROP TRIGGER refuse_owned_date_delete;")
            .await
            .unwrap();
        Storage::abandon_ingest_candidate(&storage, &artifact(), request.candidate)
            .await
            .expect("accepted abandon after removing the injected failure");
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch + 1);
        let after = database_dump(&storage).await;
        assert_eq!(
            table_rows(&after, "snapshots"),
            table_rows(&prior, "snapshots")
        );
        assert_eq!(
            without_table(&after, "ingest_checkpoints"),
            without_table(&prior, "ingest_checkpoints")
        );
        assert!(
            Storage::ingest_checkpoint(&storage, &artifact())
                .await
                .unwrap()
                .is_none()
        );
        assert_eq!(epoch_of(&storage, &bystander()).await, bystander_epoch);
        assert_eq!(
            storage.ingest_producer_state(&artifact()).await.unwrap(),
            producer
        );
    }

    /// Reproduces the defect on a vectorless store: head published at c1, then a
    /// candidate applied at c2 whose finalization never ran. Returns the exact
    /// stranded request so a caller can replay the crashed process's retry.
    async fn stranded_at_c2(storage: &SqliteStorage) -> IngestCandidateApply {
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        publish_round(
            storage,
            &artifact(),
            None,
            c1,
            vec![eligible_node("alpha", c1)],
            Vec::new(),
            Vec::new(),
            'a',
        )
        .await;
        let epoch = epoch_of(storage, &artifact()).await;
        let request = request_for(
            &artifact(),
            Some(c1),
            epoch,
            c2,
            vec![eligible_node("alpha", c2), eligible_node("gamma", c2)],
            Vec::new(),
            Vec::new(),
            digest('d'),
        );
        let request = resolve_candidate(storage, request).await;
        Storage::apply_ingest_candidate(storage, request.clone())
            .await
            .expect("strand a candidate");
        request
    }

    /// THE OPERATOR ESCAPE, end to end. A candidate applied but never finalized
    /// (exactly the two-transaction crash window) wedges the artifact against
    /// every mutation door including `delete_artifact`;
    /// `abandon_ingest_candidate` frees it and leaves graph, vector, head, and
    /// mapping tables byte-identical to the pre-candidate state. Two documented
    /// exceptions are asserted explicitly: the forward-only mutation epoch, and
    /// the target's own `ingest_checkpoints` row, whose prior finalized bytes
    /// TX1's ON CONFLICT upsert had already overwritten.
    ///
    /// The bystander artifact holds rows CLOSED at exactly c2 in `nodes` and
    /// `node_embeddings` plus its own retained checkpoint whose
    /// `candidate_snapshot` is c2: it locks the full artifact predicate on every
    /// abandon statement. Dropping the predicate reopens its history and fails
    /// here.
    ///
    /// Recovery runs from a brand-new handle that never configured a vector
    /// width, mirroring an operator attaching to a crashed database.
    #[tokio::test]
    async fn abandon_unwedges_stranded_applied_checkpoint_exactly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("abandon-escape.db");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");

        let ingesting = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("ingest handle");
        ingesting
            .configure_embedding_dim(NonZeroU32::new(3).expect("dim"))
            .expect("configure vector width");
        ingesting.ensure_schema().await.expect("schema");

        let alpha_c1 = eligible_node("alpha", c1);
        let beta_c1 = eligible_node("beta", c1);
        publish_round(
            &ingesting,
            &artifact(),
            None,
            c1,
            vec![alpha_c1.clone(), beta_c1.clone()],
            vec![contains_edge(&alpha_c1, &beta_c1, c1)],
            vec![embedding_write(&alpha_c1, vec![1.0, 0.0, 0.0])],
            'a',
        )
        .await;

        let bystander_c1 = bystander_node("b-alpha", c1);
        publish_round(
            &ingesting,
            &bystander(),
            None,
            c1,
            vec![bystander_c1.clone()],
            Vec::new(),
            vec![embedding_write(&bystander_c1, vec![0.0, 1.0, 0.0])],
            'b',
        )
        .await;
        let bystander_c2 = bystander_node("b-alpha", c2);
        publish_round(
            &ingesting,
            &bystander(),
            Some(c1),
            c2,
            vec![bystander_c2.clone()],
            Vec::new(),
            vec![embedding_write(&bystander_c2, vec![0.0, 0.0, 1.0])],
            'c',
        )
        .await;

        let before = database_dump(&ingesting).await;
        let target_epoch_before = epoch_of(&ingesting, &artifact()).await;
        let bystander_epoch_before = epoch_of(&ingesting, &bystander()).await;

        // Candidate c2: a restated identity (closes alpha's c1 node window AND
        // its c1 embedding window at c2), a restated edge (closes the c1 edge
        // window at c2), a brand-new node, and an over-cap rejection that flags
        // that new node's row.
        let alpha_c2 = eligible_node("alpha", c2);
        let gamma_c2 = eligible_node("gamma", c2);
        let stranded = request_for(
            &artifact(),
            Some(c1),
            target_epoch_before,
            c2,
            vec![alpha_c2.clone(), gamma_c2.clone()],
            vec![contains_edge(&alpha_c2, &beta_c1, c2)],
            vec![
                embedding_write(&alpha_c2, vec![0.5, 0.5, 0.0]),
                EmbeddingWrite {
                    node_id: gamma_c2.core.id.clone(),
                    facet: EmbeddingFacet::Content,
                    expected_version_start: c2,
                    expected_content_fingerprint: gamma_c2.core.content_fingerprint(),
                    outcome: EmbeddingOutcome::RejectedOverCap,
                },
            ],
            digest('d'),
        );
        let stranded = resolve_candidate(&ingesting, stranded).await;
        let applied = Storage::apply_ingest_candidate(&ingesting, stranded)
            .await
            .expect("strand a candidate");
        assert!(applied.newly_applied);
        assert_ne!(database_dump(&ingesting).await, before);
        // THE CRASH: finalization never runs and the process dies.
        drop(ingesting);

        let recovery = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("recovery handle");

        let blocked = Storage::delete_artifact(&recovery, &artifact())
            .await
            .expect_err("stranded applied checkpoint wedges delete_artifact");
        assert!(matches!(
            blocked,
            StorageError::ArtifactMutationBlockedByIngest {
                artifact: ref wedged,
                active_candidate,
                ref operation,
            } if wedged == &artifact()
                && active_candidate == c2.value()
                && operation == "delete_artifact"
        ));
        assert!(matches!(
            Storage::upsert_artifact(
                &recovery,
                &artifact(),
                &ArtifactMeta {
                    display_name: "must not land".to_owned(),
                    latest_version: c1,
                    split_label: None,
                    structural_only: false,
                },
            )
            .await,
            Err(StorageError::ArtifactMutationBlockedByIngest { .. })
        ));

        let destroyed = Storage::abandon_ingest_candidate(&recovery, &artifact(), c2)
            .await
            .expect("abandon the stranded candidate");
        assert_eq!(destroyed.state, IngestCheckpointState::Applied);
        assert_eq!(destroyed.candidate_snapshot, c2);
        assert_eq!(destroyed.base_snapshot, Some(c1));
        assert_eq!(destroyed.apply_report.nodes_written, 2);
        assert_eq!(destroyed.apply_report.edges_written, 1);
        assert_eq!(destroyed.embedding_report.embedded, 1);
        assert_eq!(destroyed.embedding_report.rejected_over_cap, 1);

        // NO RESIDUE in graph, vector, head, and mapping state: candidate rows
        // gone, closed windows reopened, bystander untouched, mapping still empty.
        let after = database_dump(&recovery).await;
        assert_eq!(
            without_table(&after, "ingest_checkpoints"),
            without_table(&before, "ingest_checkpoints")
        );
        // `ingest_checkpoints` holds ONE row per artifact/branch, so TX1's
        // `store_applied_checkpoint` ON CONFLICT had ALREADY overwritten the
        // target's prior finalized row before the crash. Abandon removes the
        // `Applied` row it can see; the overwritten bytes were discarded by TX1
        // itself and no durable copy exists to restore (named residual on the op).
        // The bystander's row at the SAME candidate_snapshot value must survive.
        let surviving: Vec<Vec<String>> = table_rows(&before, "ingest_checkpoints")
            .iter()
            .filter(|row| row[0].contains("bystander"))
            .cloned()
            .collect();
        assert_eq!(
            table_rows(&after, "ingest_checkpoints"),
            surviving.as_slice()
        );
        assert!(
            Storage::ingest_checkpoint(&recovery, &artifact())
                .await
                .expect("checkpoint read")
                .is_none()
        );
        // The epoch is the ONE thing that must move: forward-only ABA token,
        // advanced by the candidate apply and again by the abandon.
        assert_eq!(
            epoch_of(&recovery, &artifact()).await,
            target_epoch_before + 2
        );
        assert_eq!(
            epoch_of(&recovery, &bystander()).await,
            bystander_epoch_before
        );

        // UNWEDGED: ordinary doors, then a FRESH candidate at the same snapshot
        // with different content, then bookkeeping deletion.
        Storage::upsert_artifact(
            &recovery,
            &artifact(),
            &ArtifactMeta {
                display_name: "recovered".to_owned(),
                latest_version: c1,
                split_label: None,
                structural_only: false,
            },
        )
        .await
        .expect("upsert_artifact after abandon");
        Storage::apply(
            &recovery,
            hylla_test_support::fixtures::make_changeset(
                Scope::Artifact(artifact()),
                vec![eligible_node("delta", c1)],
            ),
        )
        .await
        .expect("apply after abandon");
        publish_round(
            &recovery,
            &artifact(),
            Some(c1),
            c2,
            vec![eligible_node("alpha", c2)],
            Vec::new(),
            Vec::new(),
            'e',
        )
        .await;
        assert_eq!(
            Storage::get_artifact(&recovery, &artifact())
                .await
                .expect("republished head")
                .latest_version,
            c2
        );
        Storage::delete_artifact(&recovery, &artifact())
            .await
            .expect("delete_artifact after abandon");
    }

    /// A no-op must never read as a rescue: with nothing retained the escape
    /// refuses with a typed error, writes nothing, and does not advance the ABA
    /// token — so a mistyped artifact/branch cannot look like a completed
    /// recovery while the genuinely wedged artifact stays wedged.
    #[tokio::test]
    async fn abandon_with_nothing_stranded_fails_typed_with_zero_effect() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        publish_round(
            &storage,
            &artifact(),
            None,
            c1,
            vec![eligible_node("alpha", c1)],
            Vec::new(),
            Vec::new(),
            'a',
        )
        .await;

        let empty = bystander();
        let before = database_dump(&storage).await;
        let epoch_before = epoch_of(&storage, &empty).await;

        let error = Storage::abandon_ingest_candidate(&storage, &empty, c2)
            .await
            .expect_err("nothing stranded");
        assert!(matches!(
            error,
            StorageError::IngestNothingToAbandon {
                artifact: ref target,
                requested_candidate,
            } if target == &empty && requested_candidate == c2.value()
        ));
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(epoch_of(&storage, &empty).await, epoch_before);
    }

    /// A `Finalized` row means head is PUBLISHED, so `abandon` removes the
    /// receipt and NOTHING else: retracting the candidate would break
    /// forward-only. The receipt is the only thing an operator can be wedged on.
    #[tokio::test]
    async fn abandon_clears_finalized_receipt_without_retracting_history() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c1 = Snapshot::committed(1).expect("c1");
        publish_round(
            &storage,
            &artifact(),
            None,
            c1,
            vec![eligible_node("alpha", c1)],
            Vec::new(),
            Vec::new(),
            'a',
        )
        .await;
        let before = database_dump(&storage).await;
        let epoch_before = epoch_of(&storage, &artifact()).await;

        let cleared = Storage::abandon_ingest_candidate(&storage, &artifact(), c1)
            .await
            .expect("finalized receipt is clearable");
        assert_eq!(cleared.state, IngestCheckpointState::Finalized);
        assert_eq!(cleared.candidate_snapshot, c1);
        // Committed history is byte-identical; only the receipt row is gone and
        // the ABA token advanced.
        assert_eq!(
            without_table(&database_dump(&storage).await, "ingest_checkpoints"),
            without_table(&before, "ingest_checkpoints")
        );
        assert!(
            table_rows(&database_dump(&storage).await, "ingest_checkpoints").is_empty(),
            "receipt row survived the clear"
        );
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch_before + 1);
        assert_eq!(
            Storage::get_artifact(&storage, &artifact())
                .await
                .expect("published head survives")
                .latest_version,
            c1
        );
    }

    /// The caller must name the exact checkpoint it inspected. A different
    /// candidate is refused rather than widened into a sweep, and the wedge is
    /// deliberately left in place for the operator to re-inspect.
    #[tokio::test]
    async fn abandon_candidate_mismatch_refuses_and_leaves_the_wedge() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");
        stranded_at_c2(&storage).await;
        let before = database_dump(&storage).await;
        let epoch_before = epoch_of(&storage, &artifact()).await;

        let error = Storage::abandon_ingest_candidate(&storage, &artifact(), c3)
            .await
            .expect_err("mismatched candidate");
        assert!(matches!(
            error,
            StorageError::IngestInProgress {
                artifact: ref target,
                active_candidate,
                requested_candidate,
            } if target == &artifact()
                && active_candidate == c2.value()
                && requested_candidate == c3.value()
        ));
        assert_eq!(database_dump(&storage).await, before);
        assert_eq!(epoch_of(&storage, &artifact()).await, epoch_before);
        assert!(matches!(
            Storage::delete_artifact(&storage, &artifact()).await,
            Err(StorageError::ArtifactMutationBlockedByIngest { .. })
        ));
    }

    /// The abandoned process is not assumed dead: if it wakes and tries to
    /// publish, finalization finds no retained row and fails loud instead of
    /// re-publishing destroyed work.
    #[tokio::test]
    async fn abandon_then_stale_finalize_fails_loud() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c2 = Snapshot::committed(2).expect("c2");
        stranded_at_c2(&storage).await;
        Storage::abandon_ingest_candidate(&storage, &artifact(), c2)
            .await
            .expect("abandon");

        let error = Storage::finalize_ingest_candidate(
            &storage,
            finalize_for(&artifact(), c2, digest('d'), vec![1]),
        )
        .await
        .expect_err("stale finalize after abandon");
        assert!(matches!(
            error,
            StorageError::IngestCheckpointCorrupt {
                artifact: ref target,
                ref detail,
            } if target == &artifact() && detail == "finalize found no retained checkpoint"
        ));
        assert_eq!(
            Storage::get_artifact(&storage, &artifact())
                .await
                .expect("head still at the base")
                .latest_version,
            Snapshot::committed(1).expect("c1")
        );
    }

    /// The same crashed process retrying its APPLY cannot resurrect the
    /// candidate either: abandon advanced the mutation epoch, so its pinned
    /// planning token is stale.
    #[tokio::test]
    async fn abandon_then_stale_apply_retry_fails_epoch_drift() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let c2 = Snapshot::committed(2).expect("c2");
        let stranded = stranded_at_c2(&storage).await;
        let planned_epoch = stranded.expected_mutation_epoch;
        Storage::abandon_ingest_candidate(&storage, &artifact(), c2)
            .await
            .expect("abandon");

        let error = Storage::apply_ingest_candidate(&storage, stranded)
            .await
            .expect_err("stale apply retry after abandon");
        assert!(matches!(
            error,
            StorageError::IngestMutationEpochDrift {
                artifact: ref target,
                expected,
                actual,
            } if target == &artifact()
                && expected == planned_epoch
                && actual == planned_epoch + 2
        ));
        assert!(
            Storage::ingest_checkpoint(&storage, &artifact())
                .await
                .expect("checkpoint read")
                .is_none()
        );
    }
}
